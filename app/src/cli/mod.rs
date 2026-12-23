//! `spo2` on the command line, written for scripts and coding agents. It needs neither root nor
//! the app running. Text is the default everywhere, so nothing changes shape behind a pipe.

mod compare;
mod history;
mod now;
mod run;
mod setup;

use std::time::Duration;

unsafe extern "C" {
    fn signal(number: i32, handler: usize) -> usize;
}

const SIGPIPE: i32 = 13;

const HELP: &str = "\
spo2: what this Mac is doing, and what a command costs. Needs no root and no running app.

  spo2 now                          Is the Mac busy, with what, and how much is free?
  spo2 now --pid 4218 --for 30s     Watch a running process and its children.
  spo2 run -- cargo build           Run a command, then report its time, CPU, memory and energy.
  spo2 run --warmup 1 --runs 5 --report a.json -- make test
  spo2 compare a.json b.json        Did a change make it faster? Needs 3 runs or more on each side.
  spo2 history --since 30m          What happened earlier. Needs history switched on in the app.
  spo2 skill [install]              Print the skill that teaches agents all this, or install it.
  spo2 install                      Put spo2 on your PATH.

now       --for TIME (1s)  --pid PID  --json
run       --runs N  --warmup N  --timeout TIME  --report FILE
compare   --json
history   --since TIME (1h)  --minutes  --json
skill     install [--project]

TIME is 500ms, 30s, 5m or 2h.

run leaves the command's input, output and exit code alone. Its own report goes to stderr after the
command ends, every line starting with \"spo2:\". --report also writes it as JSON. Exit codes that are
spo2's: 124 timed out, 125 spo2 was misused, 126 can't execute, 127 not found, 128+N killed by
signal N. The other commands exit with 1 when there is nothing to report and 2 when misused.

CPU is in cores: 2.5 means two and a half cores busy. A command's own energy is what its CPU time
used. Whole-Mac energy and heat include everything else that was running. A reading that isn't
available is null in JSON and left out of text.";

/// What went wrong, and the exit code for it.
pub struct Failure(i32, String);

impl Failure {
    fn misuse(words: impl Into<String>) -> Self { Self(2, words.into()) }
    fn nothing(words: impl Into<String>) -> Self { Self(1, words.into()) }
}

/// Runs the command in `args`, if there is one, and returns its exit code. `named` says the
/// program was called `spo2`, as the installed link is, and not `SpO2`, as the app is.
pub fn main(args: &[String], named: bool) -> Option<i32> {
    let (command, rest) = match args.split_first() {
        Some((command, rest)) => (command.as_str(), rest),
        None if named => ("help", args),
        None => return None,
    };
    if command != "run" {
        // Ends quietly when the reader has seen enough, as with `| head`.
        // SAFETY: restores the default for a signal nothing here handles.
        unsafe { signal(SIGPIPE, 0) };
    }
    let done = match command {
        // Help on any command is the whole help. A command being measured keeps its own flags.
        "now" | "run" | "compare" | "history" | "skill" | "install"
            if rest.iter().take_while(|a| *a != "--").any(|a| a == "--help" || a == "-h") => help(),
        "now" => now::main(rest),
        "run" => run::main(rest),
        "compare" => compare::main(rest),
        "history" => history::main(rest),
        "skill" => setup::skill(rest),
        "install" => setup::install(rest),
        "help" | "--help" | "-h" => help(),
        "--version" | "-V" => {
            println!("spo2 {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        // The app's own flags, and the ones macOS adds.
        _ if command.starts_with('-') => return None,
        _ => Err(Failure::misuse(format!("no command \"{command}\". Try: spo2 help"))),
    };
    Some(done.unwrap_or_else(|Failure(code, words)| {
        eprintln!("spo2: {words}");
        code
    }))
}

fn help() -> Result<i32, Failure> {
    println!("{HELP}");
    Ok(0)
}

/// Reads flags off the front of a list of arguments.
struct Args<'a>(std::slice::Iter<'a, String>);

impl<'a> Args<'a> {
    fn new(args: &'a [String]) -> Self { Self(args.iter()) }
    fn next(&mut self) -> Option<&'a str> { self.0.next().map(String::as_str) }

    fn value(&mut self, flag: &str) -> Result<&'a str, Failure> {
        self.next().ok_or_else(|| Failure::misuse(format!("{flag} needs a value")))
    }

    fn number<T: std::str::FromStr>(&mut self, flag: &str) -> Result<T, Failure> {
        let value = self.value(flag)?;
        value.parse().map_err(|_| Failure::misuse(format!("{flag} needs a whole number, not \"{value}\"")))
    }

    fn time(&mut self, flag: &str) -> Result<Duration, Failure> {
        let value = self.value(flag)?;
        time(value).ok_or_else(|| Failure::misuse(format!("{flag} needs a time such as 30s, 5m or 2h, not \"{value}\"")))
    }
}

fn unknown(flag: &str) -> Failure { Failure::misuse(format!("\"{flag}\" isn't understood here. Try: spo2 help")) }

fn time(words: &str) -> Option<Duration> {
    let at = words.find(|c: char| c.is_ascii_alphabetic())?;
    let unit = match &words[at..] {
        "ms" => 0.001,
        "s" => 1.0,
        "m" => 60.0,
        "h" => 3600.0,
        "d" => 86400.0,
        _ => return None,
    };
    let secs = words[..at].parse::<f64>().ok()? * unit;
    (secs > 0.0).then(|| Duration::try_from_secs_f64(secs).ok()).flatten()
}

/// For JSON: rounded to what the reading is good for, and null when missing.
fn round(v: impl Into<f64>, places: i32) -> Option<f64> {
    let (v, by) = (v.into(), 10f64.powi(places));
    v.is_finite().then(|| (v * by).round() / by)
}

fn print(json: &serde_json::Value) { println!("{json:#}") }

/// Names with their cores: "rustc ×6 5.9 cores · node 1.1".
fn tops(top: &[(String, usize, f64)], count: usize) -> String {
    let words = top.iter().take(count).filter(|t| t.2 >= 0.05).map(|(name, many, cores)| {
        if *many > 1 { format!("{name} ×{many} {cores:.1}") } else { format!("{name} {cores:.1}") }
    });
    words.collect::<Vec<_>>().join(" · ")
}

fn tops_json(top: &[(String, usize, f64)], count: usize) -> serde_json::Value {
    let one = |(name, many, cores): &(String, usize, f64)| serde_json::json!({"name": name, "processes": many, "cores": round(*cores, 2)});
    top.iter().take(count).map(one).collect()
}

fn pressure(level: u32) -> &'static str {
    match level {
        4 => "critical",
        2 => "high",
        _ => "normal",
    }
}
