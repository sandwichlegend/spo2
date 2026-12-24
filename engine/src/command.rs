//! Every command but `serve`, written for scripts and coding agents. It needs neither root nor
//! the app running. Text is the default everywhere, so nothing changes shape behind a pipe.

use std::io::Write;
use std::str::FromStr;
use std::time::Duration;

use serde::Serialize;

use crate::processes::Busy;
use crate::{compare, history_command, install, now, run, servers, skill, stream};

const HELP: &str = r#"
spo2: what this computer is doing, and what a command costs. Needs no root and no running app.

  spo2 now                          Is it busy, with what, and how much is free?
  spo2 now --pid 4218 --for 30s     Watch a running process and its children.
  spo2 now --on NAME                Check an added server over SSH.
  spo2 now --all                    Check this computer and every added server.
  spo2 servers                      List added servers.
  spo2 servers add NAME             Add a server (SSH alias or user@address).
  spo2 servers remove NAME          Remove an added server.
  spo2 run -- cargo build           Run a command, then report its time, CPU, memory and energy.
  spo2 run --on NAME -- make test   Run a command on a server; --report writes on this computer.
  spo2 run --warmup 1 --runs 5 --report a.json -- make test
  spo2 compare a.json b.json        Did a change make it faster? Needs 3 runs or more on each side.
  spo2 history --since 30m          What happened earlier. Needs history on.
  spo2 history --on NAME            Read history from an added server without saving locally.
  spo2 history on --keep 7d         Start keeping history, on Linux. A Mac has a switch in the app.
  spo2 skill [install]              Print the skill that teaches agents all this, or install it.
  spo2 install                      Put spo2 on your PATH.

servers   [--json] | add NAME [--label TEXT] [--icon ICON] [--color COLOR] | remove NAME
now       --for TIME (1s)  --pid PID  --on NAME  --all  --json
run       --on NAME  --dir DIR  --runs N  --warmup N  --timeout TIME  --report FILE
compare   --json
history   --on NAME  --since TIME (1h)  --minutes  --json
          on [--keep TIME (24h)]  off, which deletes it
stream    --interval SECS (2)  --once
skill     install [--project]

TIME is 500ms, 30s, 5m, 2h or 7d.

run leaves the command's input, output and exit code alone. Its own report goes to stderr after the
command ends, every line starting with "spo2:". --report also writes it as JSON. Exit codes that are
spo2's: 124 timed out, 125 spo2 was misused, 126 can't execute, 127 not found, 128+N killed by
signal N. The other commands exit with 1 when there is nothing to report and 2 when misused.

CPU is in cores: 2.5 means two and a half cores busy. A command's own energy is what its CPU time
used, which Linux doesn't say. Energy and heat of the whole computer include everything else that was
running, and are under "mac" in JSON on every system. On Linux that energy is the processor's alone.
A reading that isn't available is null in JSON and left out of text.
"#;

/// What went wrong, and the exit code for it.
#[derive(Debug, PartialEq)]
pub struct Failure {
    pub code: u8,
    pub words: String,
}

impl Failure {
    pub fn misuse(words: impl Into<String>) -> Self { Self { code: 2, words: words.into() } }
    pub fn nothing(words: impl Into<String>) -> Self { Self { code: 1, words: words.into() } }
}

pub fn unknown(flag: &str) -> Failure { Failure::misuse(format!("\"{flag}\" isn't understood here. Try: spo2 help")) }

/// Prints a line. The reader may be gone, which is no reason to stop.
pub fn say(words: impl AsRef<str>) { writeln!(std::io::stdout(), "{}", words.as_ref()).ok(); }

pub fn say_json(value: &impl Serialize) { say(serde_json::to_string_pretty(value).expect("reports have string keys")); }

/// Runs the command in `args` and returns its exit code.
pub fn command(args: &[String]) -> u8 {
    let (command, rest) = args.split_first().map_or(("help", args), |(c, rest)| (c.as_str(), rest));
    if command != "run" {
        // Ends quietly when the reader has seen enough, as with `| head`.
        // SAFETY: restores the default for a signal nothing here handles.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    }
    let help = || {
        say(HELP.trim());
        Ok(0)
    };
    let done = match command {
        // Help on any command is the whole help. A command being measured keeps its own flags.
        "now" | "run" | "compare" | "history" | "servers" | "skill" | "install" | "stream"
            if rest.iter().take_while(|a| *a != "--").any(|a| a == "--help" || a == "-h") => help(),
        "now" => now::main(rest),
        "run" => run::main(rest),
        "compare" => compare::main(rest),
        "history" => history_command::main(rest),
        "servers" => servers::main(rest),
        "skill" => skill::main(rest),
        "install" => install::main(rest),
        "stream" => stream::main(rest),
        "help" | "--help" | "-h" => help(),
        "--version" | "-V" => {
            say(concat!("spo2 ", env!("CARGO_PKG_VERSION")));
            Ok(0)
        }
        _ if command.starts_with('-') => Err(unknown(command)),
        _ => Err(Failure::misuse(format!("no command \"{command}\". Try: spo2 help"))),
    };
    done.unwrap_or_else(|f| {
        writeln!(std::io::stderr(), "spo2: {}", f.words).ok();
        f.code
    })
}

/// Reads flags off the front of a list of arguments.
pub struct Args<'a>(std::slice::Iter<'a, String>);

impl<'a> Args<'a> {
    pub fn new(args: &'a [String]) -> Self { Self(args.iter()) }
    pub fn next(&mut self) -> Option<&'a str> { self.0.next().map(String::as_str) }
    pub fn rest(self) -> &'a [String] { self.0.as_slice() }

    pub fn value(&mut self, flag: &str) -> Result<&'a str, Failure> {
        self.next().ok_or_else(|| Failure::misuse(format!("{flag} needs a value")))
    }

    pub fn number<T: FromStr>(&mut self, flag: &str) -> Result<T, Failure> {
        let value = self.value(flag)?;
        value.parse().map_err(|_| Failure::misuse(format!("{flag} needs a whole number, not \"{value}\"")))
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn time(&mut self, flag: &str) -> Result<Duration, Failure> {
        Ok(self.time_raw(flag)?.0)
    }

    pub fn time_raw(&mut self, flag: &str) -> Result<(Duration, &'a str), Failure> {
        let value = self.value(flag)?;
        let parsed = parse_time(value)
            .ok_or_else(|| Failure::misuse(format!("{flag} needs a time such as 30s, 5m or 2h, not \"{value}\"")))?;
        Ok((parsed, value))
    }
}

pub fn parse_time(words: &str) -> Option<Duration> {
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
    // Any longer than a century is a slip, and would overflow a clock.
    Duration::try_from_secs_f64(secs).ok().filter(|t| !t.is_zero() && secs < 3.2e9)
}

/// For JSON: rounded to what the reading is good for, and null when missing.
pub fn round(v: impl Into<f64>, places: i32) -> Option<f64> {
    let (v, by) = (v.into(), 10f64.powi(places));
    // Adding 0 turns -0 into 0.
    v.is_finite().then(|| (v * by).round() / by + 0.0)
}

/// Names with their cores: "rustc ×6 5.9 · node 1.1".
pub fn tops_text(top: &[Busy], count: usize) -> String {
    let words = top.iter().take(count).filter(|b| b.cores >= 0.05).map(|Busy { name, count, cores }| {
        if *count > 1 { format!("{name} ×{count} {cores:.1}") } else { format!("{name} {cores:.1}") }
    });
    words.collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_need_a_unit_and_a_length() {
        for (words, ms) in [("500ms", 500), ("1.5s", 1500), ("5m", 300_000), ("2h", 7_200_000), ("1d", 86_400_000)] {
            assert_eq!(parse_time(words), Some(Duration::from_millis(ms)));
        }
        for words in ["0s", "-5s", "30", "30w", "s", "1e2s", "99999999999d"] {
            assert_eq!(parse_time(words), None, "{words}");
        }
    }

    #[test]
    fn json_numbers_are_rounded_or_null() {
        assert_eq!((round(1.234, 2), round(1.235, 2)), (Some(1.23), Some(1.24)));
        assert_eq!((round(f64::NAN, 2), round(f64::INFINITY, 1)), (None, None));
        assert!(round(-0.001, 1).unwrap().is_sign_positive());
    }
}
