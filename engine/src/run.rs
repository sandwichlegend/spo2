//! `spo2 run`: runs a command as if alone, and reports what it cost.

use std::io::{self, ErrorKind, Write};
use std::process::Command;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::command::{Args, Failure, round, tops_text, unknown};
use crate::machine::{self, KNOWS_PROCESS_ENERGY, Sampler, Watch};
use crate::processes::{Tree, busiest};
use crate::settings::wall_secs;
use crate::snapshot::Snapshot;
use crate::words::{COMPUTER, degrees, memory, seconds, watts};

/// The computer's own power reading trails by seconds, so a shorter run would get its neighbours'
/// watts.
const STEADY_SECS: f64 = 10.0;

/// What `--report` writes and `spo2 compare` reads.
#[derive(Serialize, Deserialize)]
pub struct Report {
    pub schema: u32,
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
    runs: u32,
    warmup: u32,
    timeout: Option<Duration>,
    report: Option<&'a str>,
    command: &'a [String],
}

impl<'a> Options<'a> {
    fn read(list: &'a [String]) -> Result<Self, Failure> {
        let mut options = Self { runs: 1, warmup: 0, timeout: None, report: None, command: &[] };
        let mut args = Args::new(list);
        while let Some(flag) = args.next() {
            match flag {
                "--runs" => options.runs = args.number(flag)?,
                "--warmup" => options.warmup = args.number(flag)?,
                "--timeout" => options.timeout = Some(args.time(flag)?),
                "--report" => options.report = Some(args.value(flag)?),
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
fn note(words: impl AsRef<str>) { writeln!(io::stderr(), "spo2: {}", words.as_ref()).ok(); }

pub fn main(args: &[String]) -> Result<u8, Failure> {
    // Here 2 could be the command's own exit code.
    let options = Options::read(args).map_err(|f| Failure { code: 125, ..f })?;
    let mut report = Report { schema: 1, command: options.command.to_vec(), began: wall_secs(), runs: Vec::new() };
    let mut sampler = Sampler::new();
    sampler.sample(false);
    let mut code = 0;
    for turn in 0..options.warmup.saturating_add(options.runs) {
        let cost = measure(&options, &mut sampler)?;
        code = cost.exit_code;
        match turn.checked_sub(options.warmup) {
            None => note(format!("warm-up {} of {}, not counted", turn + 1, options.warmup)),
            Some(n) if options.runs > 1 => note(format!("run {} of {}", n + 1, options.runs)),
            Some(_) => {}
        }
        tell(&cost);
        // A failed warm-up is kept, or the report would hide why it is empty.
        if turn >= options.warmup || code != 0 {
            report.runs.push(cost);
        }
        if code != 0 {
            break;
        }
    }
    if let Some(file) = options.report {
        // Trouble here must not make a good build look failed.
        let text = serde_json::to_string_pretty(&report).expect("reports have string keys") + "\n";
        match std::fs::write(file, text) {
            Ok(()) => note(format!("wrote {file}")),
            Err(e) => note(format!("can't write {file}: {e}")),
        }
    }
    Ok(u8::try_from(code).unwrap_or(255))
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

fn spawn(command: &[String]) -> Result<i32, Failure> {
    let child = Command::new(&command[0]).args(&command[1..]).spawn().map_err(|e| {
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

fn measure(options: &Options, sampler: &mut Sampler) -> Result<Cost, Failure> {
    let before = machine::processes();
    let start = sampler.sample(false);
    let cores = start.cores.len();
    let mut mac = Meanwhile { secs: 0.0, core_secs: 0.0, joules: 0.0, peak: start.cpu_temp, short: false };
    let began = Instant::now();
    let pid = spawn(options.command)?;
    let mut watch = Watch::new(pid);

    let mut tree = Tree::new(pid);
    let (mut samples, mut sampled, mut timed_out, mut killed) = (0, began, None::<Instant>, false);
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
        if options.timeout.is_some_and(|most| began.elapsed() > most) {
            let since = *timed_out.get_or_insert_with(|| {
                end(&tree, libc::SIGTERM);
                Instant::now()
            });
            if !killed && since.elapsed() > Duration::from_secs(5) {
                killed = true;
                end(&tree, libc::SIGKILL);
            }
        }
    }
    let wall = began.elapsed().as_secs_f64();
    tree.finish_root();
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
    } else if signalled || ended.status > 128 {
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

fn end(tree: &Tree, signal: i32) {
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
