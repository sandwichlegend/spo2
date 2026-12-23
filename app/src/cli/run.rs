//! `spo2 run`: runs a command as if alone, and reports what it cost.

use std::io::{self, Write};
use std::process::Command;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::{Args, Failure, round, tops, unknown};
use crate::engine::{Engine, Snapshot};
use crate::frame::{degrees, memory, watts};
use crate::processes::{Process, Tree, busiest};

unsafe extern "C" {
    fn spo2_forward_signals(pid: i32);
    fn spo2_signalled() -> i32;
    fn spo2_await_exit(pid: i32);
    fn spo2_reap(pid: i32, cpu_ns: *mut u64, largest: *mut u64) -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
}

const TERM: i32 = 15;
const KILL: i32 = 9;
/// The Mac's own power reading trails by seconds, so a shorter run would get its neighbours' watts.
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

#[derive(Clone, Serialize, Deserialize)]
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
#[derive(Clone, Serialize, Deserialize)]
pub struct Left {
    pub pid: i32,
    pub name: String,
}

/// The whole Mac meanwhile.
#[derive(Clone, Serialize, Deserialize)]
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
    /// Whether other work took enough of the Mac to blur the result.
    pub fn noisy(&self) -> bool {
        self.mac.memory_was_short || self.mac.other_cores.is_some_and(|c| c > self.mac.cores as f64 * 0.15)
    }
}

pub fn main(args: &[String]) -> Result<i32, Failure> {
    // Here 2 could be the command's own exit code.
    let options = Options::read(args).map_err(|Failure(_, words)| Failure(125, words))?;
    let mut report = Report {
        schema: 1,
        command: options.command.clone(),
        began: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        runs: Vec::new(),
    };
    let mut engine = Engine::new();
    engine.sample(false);
    let mut code = 0;
    for turn in 0..options.warmup + options.runs {
        let cost = measure(&options, &mut engine).map_err(|e| {
            let code = match e.kind() {
                io::ErrorKind::NotFound => 127,
                io::ErrorKind::PermissionDenied => 126,
                _ => 125,
            };
            Failure(code, format!("can't run {}: {e}", options.command[0]))
        })?;
        code = cost.exit_code;
        let stop = code != 0;
        let title = match turn.checked_sub(options.warmup) {
            None => format!("warm-up {} of {}, not counted", turn + 1, options.warmup),
            Some(n) if options.runs > 1 => format!("run {} of {}", n + 1, options.runs),
            Some(_) => String::new(),
        };
        tell(&title, &cost);
        // A failed warm-up is kept, or the report would hide why it is empty.
        if turn >= options.warmup || stop {
            report.runs.push(cost);
        }
        if stop {
            break;
        }
    }
    if let Some(file) = &options.report {
        // Trouble here must not make a good build look failed.
        match serde_json::to_string_pretty(&report).map_err(io::Error::from).and_then(|text| std::fs::write(file, text + "\n")) {
            Ok(()) => drop(writeln!(io::stderr(), "spo2: wrote {file}")),
            Err(e) => drop(writeln!(io::stderr(), "spo2: can't write {file}: {e}")),
        }
    }
    Ok(code)
}

struct Options {
    runs: u32,
    warmup: u32,
    timeout: Option<Duration>,
    report: Option<String>,
    command: Vec<String>,
}

impl Options {
    fn read(list: &[String]) -> Result<Self, Failure> {
        let mut options = Self { runs: 1, warmup: 0, timeout: None, report: None, command: Vec::new() };
        let mut args = Args::new(list);
        while let Some(flag) = args.next() {
            match flag {
                "--runs" => options.runs = args.number(flag)?,
                "--warmup" => options.warmup = args.number(flag)?,
                "--timeout" => options.timeout = Some(args.time(flag)?),
                "--report" => options.report = Some(args.value(flag)?.to_owned()),
                "--" => {
                    options.command = args.0.cloned().collect();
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

/// Sums over the whole Mac, a sample at a time.
#[derive(Default)]
struct Meanwhile {
    secs: f64,
    core_secs: f64,
    joules: f64,
    peak: f32,
    short: bool,
    cores: usize,
}

impl Meanwhile {
    fn add(&mut self, s: &Snapshot, secs: f64) {
        self.cores = s.cores().len();
        self.secs += secs;
        self.core_secs += f64::from(s.cpu_usage) / 100.0 * self.cores as f64 * secs;
        self.joules += f64::from(s.system_watts) * secs;
        self.peak = self.peak.max(s.cpu_temp);
        self.short |= s.memory_pressure >= 2;
    }
}

fn measure(options: &Options, engine: &mut Engine) -> io::Result<Cost> {
    let before = Process::all();
    let start = engine.sample(false);
    let mut mac = Meanwhile { peak: start.cpu_temp, cores: start.cores().len(), ..Meanwhile::default() };
    let began = Instant::now();
    let pid = Command::new(&options.command[0]).args(&options.command[1..]).spawn()?.id() as i32;
    // SAFETY: `pid` is a child nobody else reaps. The thread only waits for it.
    unsafe { spo2_forward_signals(pid) };
    let (exited, exit) = channel();
    std::thread::spawn(move || {
        // SAFETY: as above.
        unsafe { spo2_await_exit(pid) };
        exited.send(Instant::now()).ok();
    });

    let mut tree = Tree::new(pid);
    let (mut samples, mut sampled, mut timed_out) = (0, began, None::<Instant>);
    let mut killed = false;
    let ended = loop {
        // Closest together at first, to catch what a script starts and lets go of.
        let pause = Duration::from_millis(match samples { 0..10 => 5, 10..50 => 50, _ => 200 });
        match exit.recv_timeout(pause) {
            Ok(at) => break at,
            Err(RecvTimeoutError::Disconnected) => break Instant::now(),
            Err(RecvTimeoutError::Timeout) => {}
        }
        tree.update(&Process::all());
        samples += 1;
        if sampled.elapsed() >= Duration::from_secs(1) {
            mac.add(&engine.sample(false), sampled.elapsed().as_secs_f64());
            sampled = Instant::now();
        }
        if options.timeout.is_some_and(|most| began.elapsed() > most) {
            let since = *timed_out.get_or_insert_with(|| {
                end(&tree, TERM);
                Instant::now()
            });
            if !killed && since.elapsed() > Duration::from_secs(5) {
                killed = true;
                end(&tree, KILL);
            }
        }
    };
    tree.finish_root();
    let after = Process::all();
    // Too short a stretch says nothing about a rate.
    if sampled.elapsed() >= Duration::from_millis(200) {
        mac.add(&engine.sample(false), sampled.elapsed().as_secs_f64());
    }
    let (mut cpu_ns, mut largest) = (0, 0);
    // SAFETY: the child has exited and is reaped only here. Both pointers are to live integers.
    let status = unsafe { spo2_reap(pid, &mut cpu_ns, &mut largest) };

    let (wall, cpu) = ((ended - began).as_secs_f64(), cpu_ns as f64 / 1e9);
    let left = leftovers(&mut tree, pid);
    // Those left behind are still going, so what they used isn't in the exact figure.
    let behind: f64 = tree.alive().filter(|p| p.pid != pid).map(|p| p.cpu_ns as f64 / 1e9).sum();
    let seen = (cpu > 0.02).then(|| ((tree.cpu_secs() - behind) / cpu).clamp(0.0, 1.0));
    let others = busiest(&before, &after, wall, |other| other == pid || other == std::process::id() as i32 || tree.ever(other));
    let measured = mac.secs > 0.0;
    // SAFETY: reads one integer.
    let signalled = unsafe { spo2_signalled() } != 0;
    Ok(Cost {
        exit_code: if timed_out.is_some() { 124 } else { status },
        cut_short: if timed_out.is_some() { Some("timeout".into()) } else { (signalled || status > 128).then(|| "signal".into()) },
        wall_seconds: round(wall, 3).unwrap_or(0.0),
        cpu_seconds: round(cpu, 3).unwrap_or(0.0),
        average_cores: round(cpu / wall, 2),
        peak_memory_bytes: (tree.peak > 0).then_some(tree.peak.max(largest)),
        largest_process_bytes: largest,
        // An energy figure for a sliver of the work would mislead.
        cpu_joules: seen.filter(|&s| s >= 0.5).and_then(|_| round(tree.joules(), 2)),
        seen: seen.and_then(|s| round(s, 2)),
        samples,
        still_running: left,
        mac: Mac {
            cores: mac.cores,
            joules: if measured && wall >= STEADY_SECS { round(mac.joules / mac.secs * wall, 1) } else { None },
            start_celsius: round(start.cpu_temp, 0),
            peak_celsius: if measured { round(mac.peak, 0) } else { None },
            memory_was_short: mac.short,
            other_cores: if measured { round((mac.core_secs / mac.secs - (cpu + behind) / wall).max(0.0), 1) } else { None },
            other_top: (measured && others.first().is_some_and(|o| o.2 >= 0.1)).then(|| tops(&others, 1)),
        },
    })
}

fn end(tree: &Tree, signal: i32) {
    for p in tree.alive() {
        // SAFETY: at worst the process is already gone.
        unsafe { kill(p.pid, signal) };
    }
}

fn leftovers(tree: &mut Tree, root: i32) -> Vec<Left> {
    tree.update(&Process::all());
    if tree.alive().any(|p| p.pid != root) {
        // Give those already on their way out a moment to go.
        std::thread::sleep(Duration::from_millis(100));
        tree.update(&Process::all());
    }
    tree.alive().filter(|p| p.pid != root).map(|p| Left { pid: p.pid, name: p.name() }).collect()
}

pub fn seconds(v: f64) -> String { if v < 100.0 { format!("{v:.2} s") } else { format!("{v:.0} s") } }

fn joules(v: f64) -> String { if v < 1000.0 { format!("{v:.1} J") } else { format!("{:.2} kJ", v / 1000.0) } }

/// The report in words. Every line is marked, as stderr may be mixed with the command's own.
fn tell(title: &str, cost: &Cost) {
    // The other end may be gone, which is no reason to stop.
    let say = |words: String| drop(writeln!(io::stderr(), "spo2: {words}"));
    if !title.is_empty() {
        say(title.to_owned());
    }
    let how = match cost.cut_short.as_deref() {
        Some("timeout") => "timed out · exit 124".to_owned(),
        Some(_) => format!("interrupted · exit {}", cost.exit_code),
        None => format!("exit {}", cost.exit_code),
    };
    let cores = cost.average_cores.map_or_else(String::new, |c| format!(" ({c:.1} cores on average)"));
    say(format!("{how} · {} · {} of CPU{cores}", seconds(cost.wall_seconds), seconds(cost.cpu_seconds)));
    let largest = memory(cost.largest_process_bytes);
    say(match cost.peak_memory_bytes {
        Some(peak) => format!("memory  {} at most, all processes together (sampled) · largest one {largest}", memory(peak)),
        None => format!("memory  largest process {largest} · too short to add them up"),
    });
    match (cost.cpu_joules, cost.seen) {
        (Some(v), Some(seen)) if seen < 0.95 => {
            say(format!("energy  at least {} of CPU energy, from the {:.0}% of its CPU time that was sampled", joules(v), seen * 100.0));
        }
        (Some(v), _) => say(format!("energy  {} of CPU energy", joules(v))),
        (None, None) => say("energy  too little CPU time to measure".into()),
        _ => say("energy  not measured, its processes were too short to sample".into()),
    }
    let mac = &cost.mac;
    if let Some(others) = mac.other_cores {
        let mut whole = Vec::new();
        whole.extend(mac.joules.map(|v| format!("{} in all, {} on average", joules(v), watts((v / cost.wall_seconds) as f32))));
        if let (Some(a), Some(b)) = (mac.start_celsius, mac.peak_celsius) {
            whole.push(format!("CPU at {}, {} at most", degrees(a as f32), degrees(b as f32)));
        }
        if !whole.is_empty() {
            say(format!("mac     {}", whole.join(" · ")));
        }
        let who = mac.other_top.as_ref().map_or_else(String::new, |top| format!(" (most: {top})"));
        say(format!("others  {others:.1} cores busy with other work{who}"));
    }
    if mac.memory_was_short {
        say("warning: the Mac ran short of memory, so times aren't typical".into());
    } else if cost.noisy() {
        say("warning: other work took over 15% of the Mac, so times aren't typical".into());
    }
    if !cost.still_running.is_empty() {
        let names: Vec<_> = cost.still_running.iter().take(5).map(|l| format!("{} ({})", l.name, l.pid)).collect();
        say(format!("note: {} still running, not counted: {}", cost.still_running.len(), names.join(", ")));
    }
}
