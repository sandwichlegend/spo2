//! `spo2 run`: runs a command as if alone, and reports what it cost.

use std::io::{self, ErrorKind, Write};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::command::{Args, Failure, round, tops_text, unknown};
use crate::link::{self, Client};
use crate::machine::{self, KNOWS_PROCESS_ENERGY, Sampler, Watch};
use crate::processes::{Tree, busiest};
use crate::servers;
use crate::settings::{home_dir, wall_secs};
use crate::snapshot::Snapshot;
use crate::ssh;
use crate::words::{COMPUTER, degrees, memory, seconds, watts};

/// The computer's own power reading trails by seconds, so a shorter run would get its neighbours'
/// watts.
const STEADY_SECS: f64 = 10.0;

/// What `--report` writes and `spo2 compare` reads.
#[derive(Serialize, Deserialize)]
pub struct Report {
    pub schema: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    pub command: Vec<String>,
    /// Seconds since 1970.
    pub began: u64,
    pub runs: Vec<Cost>,
}

#[derive(Serialize, Deserialize)]
pub struct Cost {
    pub exit_code: i32,
    /// "timeout" or "signal" when the command didn't end by itself.
    pub cut_short: Option<String>,
    pub wall_seconds: f64,
    /// Exact, for the command and every process it started and waited for.
    pub cpu_seconds: f64,
    pub average_cores: Option<f64>,
    /// The most memory all its processes held at one time. Sampled, so a brief spike can be missed.
    pub peak_memory_bytes: Option<u64>,
    /// The most any one process held.
    pub largest_process_bytes: u64,
    /// What its CPU time used, as far as it was seen.
    pub cpu_joules: Option<f64>,
    /// The share of its CPU time that sampling saw. Energy covers only that share.
    pub seen: Option<f64>,
    /// How many times its processes were listed.
    pub samples: u32,
    pub still_running: Vec<Left>,
    pub mac: Mac,
}

/// A process the command left behind.
#[derive(Serialize, Deserialize)]
pub struct Left {
    pub pid: i32,
    pub name: String,
}

/// The whole computer meanwhile, whichever system it runs.
#[derive(Serialize, Deserialize)]
pub struct Mac {
    pub cores: usize,
    /// Missing for runs under ten seconds, as macOS reports power late.
    pub joules: Option<f64>,
    pub start_celsius: Option<f64>,
    pub peak_celsius: Option<f64>,
    pub memory_was_short: bool,
    /// Cores kept busy by everything else.
    pub other_cores: Option<f64>,
    pub other_top: Option<String>,
}

impl Cost {
    /// Whether other work took enough of the computer to blur the result.
    pub fn noisy(&self) -> bool {
        self.mac.memory_was_short || self.mac.other_cores.is_some_and(|c| c > self.mac.cores as f64 * 0.15)
    }
}

struct Options<'a> {
    on: Option<&'a str>,
    dir: Option<&'a str>,
    runs: u32,
    warmup: u32,
    timeout: Option<Duration>,
    timeout_raw: Option<&'a str>,
    report: Option<&'a str>,
    report_tag: Option<&'a str>,
    stop_on_disconnect: bool,
    command: &'a [String],
}

impl<'a> Options<'a> {
    fn read(list: &'a [String]) -> Result<Self, Failure> {
        let mut options = Self {
            on: None,
            dir: None,
            runs: 1,
            warmup: 0,
            timeout: None,
            timeout_raw: None,
            report: None,
            report_tag: None,
            stop_on_disconnect: false,
            command: &[],
        };
        let mut args = Args::new(list);
        while let Some(flag) = args.next() {
            match flag {
                "--on" => options.on = Some(args.value(flag)?),
                "--dir" => options.dir = Some(args.value(flag)?),
                "--runs" => options.runs = args.number(flag)?,
                "--warmup" => options.warmup = args.number(flag)?,
                "--timeout" => {
                    let (parsed, raw) = args.time_raw(flag)?;
                    options.timeout = Some(parsed);
                    options.timeout_raw = Some(raw);
                }
                "--report" => options.report = Some(args.value(flag)?),
                "--report-tag" => options.report_tag = Some(args.value(flag)?),
                "--stdio-v1" => options.stop_on_disconnect = true,
                "--" => {
                    options.command = args.rest();
                    break;
                }
                _ if flag.starts_with('-') => return Err(unknown(flag)),
                _ => return Err(Failure::misuse(format!("put -- before the command: spo2 run -- {flag}"))),
            }
        }
        if options.command.is_empty() {
            return Err(Failure::misuse("nothing to run. Try: spo2 run -- cargo build"));
        }
        if options.runs == 0 {
            return Err(Failure::misuse("--runs needs at least 1"));
        }
        Ok(options)
    }
}

/// A line on stderr, which may be mixed with the command's own. The other end may be gone.
pub fn note(words: impl AsRef<str>) { writeln!(io::stderr(), "spo2: {}", words.as_ref()).ok(); }

fn local_hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: `gethostname` writes at most `buf.len()` bytes.
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return None;
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let name = String::from_utf8_lossy(&buf[..end]).trim().to_owned();
    (!name.is_empty()).then_some(name)
}

pub fn main(args: &[String]) -> Result<u8, Failure> {
    // Here 2 could be the command's own exit code.
    let options = Options::read(args).map_err(|f| Failure { code: 125, ..f })?;
    if let Some(target) = options.on {
        return run_on(target, &options);
    }
    let client = options.stop_on_disconnect.then(|| Client::listen(options.report_tag)).transpose();
    let client = client.map_err(|e| Failure { code: 125, words: format!("can't listen to the client: {e}") })?;
    let mut report = Report {
        schema: 1,
        server: local_hostname(),
        command: options.command.to_vec(),
        began: wall_secs(),
        runs: Vec::new(),
    };
    let mut sampler = Sampler::new();
    sampler.sample(false);
    let mut code = 0;
    for turn in 0..options.warmup.saturating_add(options.runs) {
        let cost = measure(&options, client.as_ref(), &mut sampler)?;
        code = cost.exit_code;
        if let Some(client) = client.as_ref().filter(|c| c.gone()) {
            // Nobody is left to tell, and words could wait forever for a dead connection.
            client.end_output();
            return Ok(255);
        }
        // A command may answer an interrupt with 0, which is no reason to start it again.
        let last = code != 0 || cost.cut_short.is_some();
        match turn.checked_sub(options.warmup) {
            None => note(format!("warm-up {} of {}, not counted", turn + 1, options.warmup)),
            Some(n) if options.runs > 1 => note(format!("run {} of {}", n + 1, options.runs)),
            Some(_) => {}
        }
        tell(&cost);
        // A failed warm-up is kept, or the report would hide why it is empty.
        if turn >= options.warmup || last {
            report.runs.push(cost);
        }
        if last {
            break;
        }
    }
    if let Some(file) = options.report {
        write_report_file(file, &report);
    }
    if let Some(tag) = options.report_tag {
        let line = serde_json::to_string(&report).expect("reports have string keys");
        writeln!(io::stderr(), "{tag}:{line}").ok();
    }
    if let Some(client) = client {
        client.end_output();
    }
    Ok(u8::try_from(code).unwrap_or(255))
}

fn write_report_file(file: &str, report: &Report) {
    // Trouble here must not make a good build look failed.
    let text = serde_json::to_string_pretty(report).expect("reports have string keys") + "\n";
    match std::fs::write(file, text) {
        Ok(()) => note(format!("wrote {file}")),
        Err(e) => note(format!("can't write {file}: {e}")),
    }
}

static REMOTE_CANCEL_SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_remote_cancel(sig: libc::c_int) {
    REMOTE_CANCEL_SIGNAL.store(sig, Ordering::Relaxed);
}

fn run_on(target: &str, options: &Options) -> Result<u8, Failure> {
    let home = home_dir();
    servers::find_server(&home, target).map_err(|f| Failure { code: 125, ..f })?;
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tag = format!("__SPO2_REPORT_{}_{nanos}__", std::process::id());

    let mut remote_args = vec!["run".to_owned(), "--stdio-v1".to_owned()];
    if options.runs != 1 {
        remote_args.push("--runs".to_owned());
        remote_args.push(options.runs.to_string());
    }
    if options.warmup != 0 {
        remote_args.push("--warmup".to_owned());
        remote_args.push(options.warmup.to_string());
    }
    if let Some(timeout) = options.timeout_raw {
        remote_args.push("--timeout".to_owned());
        remote_args.push(timeout.to_owned());
    }
    remote_args.extend(["--report-tag".to_owned(), tag.clone(), "--".to_owned()]);
    remote_args.extend(options.command.iter().cloned());

    REMOTE_CANCEL_SIGNAL.store(0, Ordering::Relaxed);
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: `on_remote_cancel` only stores into an `AtomicI32`.
        unsafe { libc::signal(sig, on_remote_cancel as extern "C" fn(libc::c_int) as libc::sighandler_t) };
    }

    let mut child = ssh::spawn_remote_run(&home, target, &remote_args, options.dir)?;
    let (took, taken) = mpsc::channel();
    link::send_input(child.stdin.take().expect("stdin is piped"), taken);
    let stderr = child.stderr.take().expect("stderr is piped");
    let reader = thread::spawn(move || ssh::drain_tagged_stderr(stderr, &tag, &took));

    let mut cancel_started: Option<(i32, Instant)> = None;
    let status = loop {
        let sig = REMOTE_CANCEL_SIGNAL.load(Ordering::Relaxed);
        if sig != 0 {
            let (_, since) = *cancel_started.get_or_insert_with(|| {
                // SAFETY: terminating our own ssh child closes the SSH channel immediately.
                unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
                (sig, Instant::now())
            });
            if since.elapsed() > Duration::from_millis(500) {
                child.kill().ok();
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                restore_cancel_signals();
                return Err(Failure { code: 125, words: format!("can't wait for ssh: {e}") });
            }
        }
    };
    restore_cancel_signals();

    let (tagged, captured_err) = reader.join().unwrap_or((None, String::new()));
    if let Some((sig, _)) = cancel_started {
        return Ok(128u8.saturating_add(u8::try_from(sig).unwrap_or(2)));
    }
    let mut code = status.code().unwrap_or(255);
    if code == 127 && captured_err.contains("__SPO2_MISSING__") {
        return Err(Failure {
            code: 125,
            words: format!("spo2 isn't installed on {target}. Run: spo2 servers add {target}"),
        });
    }
    if code == 125 && tagged.is_none()
        && (captured_err.contains("\"--report-tag\"") || captured_err.contains("\"--stdio-v1\""))
    {
        return Err(Failure {
            code: 125,
            words: format!("{target} has an older spo2 that doesn't support this remote run protocol. Update spo2 on {target}."),
        });
    }
    if code == 255 {
        // The server's spo2 reports once the command has ended, so without that it was ssh that failed.
        let Some(raw) = &tagged else {
            let err = ssh::ssh_failure_to_error(target, &captured_err);
            return Err(Failure { code: 125, ..err });
        };
        // With it, ssh may still have failed afterwards.
        if let Ok(report) = serde_json::from_str::<Report>(raw) {
            code = report.runs.last().map_or(code, |run| run.exit_code);
        }
    }
    if let Some(file) = options.report {
        if let Some(raw) = tagged {
            match serde_json::from_str::<Report>(&raw) {
                Ok(mut report) => {
                    ssh::check_schema(report.schema, target).map_err(|f| Failure { code: 125, ..f })?;
                    report.server = Some(target.to_owned());
                    write_report_file(file, &report);
                }
                Err(e) => note(format!("can't read report from {target}: {e}")),
            }
        } else {
            note(format!("no report received from {target}"));
        }
    }
    Ok(u8::try_from(code).unwrap_or(255))
}

fn restore_cancel_signals() {
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: restores default signal disposition after ssh exits.
        unsafe { libc::signal(sig, libc::SIG_DFL) };
    }
}

/// Sums over the whole computer, a sample at a time.
struct Meanwhile {
    secs: f64,
    core_secs: f64,
    joules: f64,
    peak: f32,
    short: bool,
}

impl Meanwhile {
    fn add(&mut self, s: &Snapshot, secs: f64) {
        self.secs += secs;
        self.core_secs += f64::from(s.cpu_usage) / 100.0 * s.cores.len() as f64 * secs;
        self.joules += f64::from(s.system_watts) * secs;
        self.peak = self.peak.max(s.cpu_temp);
        self.short |= s.memory_pressure >= 2;
    }
}

fn spawn(command: &[String], dir: Option<&str>, client: Option<&Client>) -> Result<i32, Failure> {
    let mut cmd = Command::new(&command[0]);
    cmd.args(&command[1..]);
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    if let Some(client) = client {
        let input = client.input().map_err(|e| Failure { code: 125, words: format!("can't pass on the input: {e}") })?;
        cmd.stdin(input);
        // SAFETY: `setpgid(0, 0)` is async-signal-safe and isolates the child's process group for tree cleanup.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setpgid(0, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let child = cmd.spawn().map_err(|e| {
        let code = match e.kind() {
            ErrorKind::NotFound => 127,
            ErrorKind::PermissionDenied | ErrorKind::IsADirectory => 126,
            _ if e.raw_os_error() == Some(libc::ENOEXEC) => 126,
            _ => 125,
        };
        Failure { code, words: format!("can't run {}: {e}", command[0]) }
    })?;
    // `Watch` reaps it, for the CPU time that only comes with that.
    Ok(child.id() as i32)
}

fn measure(options: &Options, client: Option<&Client>, sampler: &mut Sampler) -> Result<Cost, Failure> {
    let before = machine::processes();
    let start = sampler.sample(false);
    let cores = start.cores.len();
    let mut mac = Meanwhile { secs: 0.0, core_secs: 0.0, joules: 0.0, peak: start.cpu_temp, short: false };
    let began = Instant::now();
    let pid = spawn(options.command, options.dir, client)?;
    let mut watch = Watch::new(pid);

    let mut tree = Tree::new(pid);
    let (mut samples, mut sampled, mut timed_out, mut stopped, mut killed) = (0, began, None::<Instant>, None::<Instant>, false);
    // Closest together at first, to catch what a script starts and lets go of.
    while !watch.exited(Duration::from_millis(match samples {
        0..10 => 5,
        10..50 => 50,
        _ => 200,
    })) {
        tree.update(&machine::processes());
        samples += 1;
        if sampled.elapsed() >= Duration::from_secs(1) {
            let secs = sampled.elapsed().as_secs_f64();
            mac.add(&sampler.sample(false), secs);
            sampled = Instant::now();
        }
        if client.is_some_and(|c| c.gone() || watch.signalled()) {
            let since = *stopped.get_or_insert_with(|| {
                end_tree(pid, &tree, libc::SIGTERM, true);
                Instant::now()
            });
            if !killed && since.elapsed() > Duration::from_secs(2) {
                killed = true;
                end_tree(pid, &tree, libc::SIGKILL, true);
            }
        }
        if options.timeout.is_some_and(|most| began.elapsed() > most) {
            let since = *timed_out.get_or_insert_with(|| {
                end_tree(pid, &tree, libc::SIGTERM, client.is_some());
                Instant::now()
            });
            if !killed && since.elapsed() > Duration::from_secs(5) {
                killed = true;
                end_tree(pid, &tree, libc::SIGKILL, client.is_some());
            }
        }
    }
    let wall = began.elapsed().as_secs_f64();
    tree.finish_root();
    if client.is_some_and(|c| stopped.is_some() || c.gone() || watch.signalled()) {
        tree.update(&machine::processes());
        end_tree(pid, &tree, libc::SIGTERM, true);
        thread::sleep(Duration::from_millis(100));
        tree.update(&machine::processes());
        end_tree(pid, &tree, libc::SIGKILL, true);
    }
    let after = machine::processes();
    // Too short a stretch says nothing about a rate.
    if sampled.elapsed() >= Duration::from_millis(200) {
        let secs = sampled.elapsed().as_secs_f64();
        mac.add(&sampler.sample(false), secs);
    }
    let (ended, signalled) = watch.reap();
    let cpu = ended.cpu_ns as f64 / 1e9;

    let still_running = leftovers(&mut tree, pid);
    // Those left behind are still going, so what they used isn't in the exact figure.
    let behind = tree.alive().filter(|p| p.pid != pid).map(|p| p.cpu_ns).sum::<u64>() as f64 / 1e9;
    let seen = (cpu > 0.02).then(|| ((tree.cpu_secs() - behind) / cpu).clamp(0.0, 1.0));
    let own = std::process::id() as i32;
    let others = busiest(&before, &after, wall, |other| other == pid || other == own || tree.ever(other));
    let measured = mac.secs > 0.0;
    let cut_short = if timed_out.is_some() {
        Some("timeout")
    } else if stopped.is_some() || signalled || ended.status > 128 {
        Some("signal")
    } else {
        None
    };
    Ok(Cost {
        exit_code: if timed_out.is_some() { 124 } else { ended.status },
        cut_short: cut_short.map(str::to_owned),
        wall_seconds: round(wall, 3).unwrap_or(0.0),
        cpu_seconds: round(cpu, 3).unwrap_or(0.0),
        average_cores: round(cpu / wall, 2),
        peak_memory_bytes: (tree.peak > 0).then_some(tree.peak.max(ended.largest)),
        largest_process_bytes: ended.largest,
        // An energy figure for a sliver of the work would mislead.
        cpu_joules: seen.filter(|&s| KNOWS_PROCESS_ENERGY && s >= 0.5).and_then(|_| round(tree.joules(), 2)),
        seen: seen.and_then(|s| round(s, 2)),
        samples,
        still_running,
        mac: Mac {
            cores,
            joules: if measured && wall >= STEADY_SECS { round(mac.joules / mac.secs * wall, 1) } else { None },
            start_celsius: round(start.cpu_temp, 0),
            peak_celsius: if measured { round(mac.peak, 0) } else { None },
            memory_was_short: mac.short,
            other_cores: if measured { round((mac.core_secs / mac.secs - (cpu + behind) / wall).max(0.0), 1) } else { None },
            other_top: (measured && others.first().is_some_and(|o| o.cores >= 0.1)).then(|| tops_text(&others, 1)),
        },
    })
}

fn end_tree(root: i32, tree: &Tree, signal: i32, own_group: bool) {
    if own_group {
        // SAFETY: `root` started in its own process group (`setpgid(0, 0)`).
        unsafe { libc::kill(-root, signal) };
    }
    for p in tree.alive() {
        // SAFETY: at worst the process is already gone.
        unsafe { libc::kill(p.pid, signal) };
    }
}

fn leftovers(tree: &mut Tree, root: i32) -> Vec<Left> {
    tree.update(&machine::processes());
    if tree.alive().any(|p| p.pid != root) {
        // Give those already on their way out a moment to go.
        std::thread::sleep(Duration::from_millis(100));
        tree.update(&machine::processes());
    }
    tree.alive().filter(|p| p.pid != root).map(|p| Left { pid: p.pid, name: p.name.clone() }).collect()
}

fn joules(v: f64) -> String { if v < 1000.0 { format!("{v:.1} J") } else { format!("{:.2} kJ", v / 1000.0) } }

/// The report in words.
fn tell(cost: &Cost) {
    let how = match cost.cut_short.as_deref() {
        Some("timeout") => "timed out · exit 124".to_owned(),
        Some(_) => format!("interrupted · exit {}", cost.exit_code),
        None => format!("exit {}", cost.exit_code),
    };
    let cores = cost.average_cores.map_or_else(String::new, |c| format!(" ({c:.1} cores on average)"));
    note(format!("{how} · {} · {} of CPU{cores}", seconds(cost.wall_seconds), seconds(cost.cpu_seconds)));
    let largest = memory(cost.largest_process_bytes);
    note(match cost.peak_memory_bytes {
        Some(peak) => format!("memory  {} at most, all processes together (sampled) · largest one {largest}", memory(peak)),
        None => format!("memory  largest process {largest} · too short to add them up"),
    });
    // Linux has no such figure, so there is nothing to say.
    if KNOWS_PROCESS_ENERGY {
        note(match (cost.cpu_joules, cost.seen) {
            (Some(v), Some(seen)) if seen < 0.95 => format!(
                "energy  at least {} of CPU energy, from the {:.0}% of its CPU time that was sampled",
                joules(v),
                seen * 100.0
            ),
            (Some(v), _) => format!("energy  {} of CPU energy", joules(v)),
            (None, None) => "energy  too little CPU time to measure".to_owned(),
            (None, Some(_)) => "energy  not measured, its processes were too short to sample".to_owned(),
        });
    }
    let mac = &cost.mac;
    if let Some(others) = mac.other_cores {
        let mut whole = Vec::new();
        whole.extend(
            mac.joules.map(|v| format!("{} in all, {} on average", joules(v), watts((v / cost.wall_seconds) as f32))),
        );
        if let (Some(a), Some(b)) = (mac.start_celsius, mac.peak_celsius) {
            whole.push(format!("CPU at {}, {} at most", degrees(a as f32), degrees(b as f32)));
        }
        if !whole.is_empty() {
            let name = if cfg!(target_os = "macos") { "mac    " } else { "machine" };
            note(format!("{name} {}", whole.join(" · ")));
        }
        let who = mac.other_top.as_ref().map_or_else(String::new, |top| format!(" (most: {top})"));
        note(format!("others  {others:.1} cores busy with other work{who}"));
    }
    if mac.memory_was_short {
        note(format!("warning: the {COMPUTER} ran short of memory, so times aren't typical"));
    } else if cost.noisy() {
        note(format!("warning: other work took over 15% of the {COMPUTER}, so times aren't typical"));
    }
    if !cost.still_running.is_empty() {
        let names: Vec<_> = cost.still_running.iter().take(5).map(|l| format!("{} ({})", l.name, l.pid)).collect();
        note(format!("note: {} still running, not counted: {}", cost.still_running.len(), names.join(", ")));
    }
}
