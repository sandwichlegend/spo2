//! `spo2 compare`: two reports from `spo2 run --report`, side by side.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::command::{Args, Failure, round, say, say_json, unknown};
use crate::run::{Cost, Report};
use crate::words::{COMPUTER, MISSING, memory, seconds};

/// Fewer runs than this can't tell a change from luck.
const ENOUGH: usize = 3;

#[derive(Clone, Copy)]
struct Side {
    low: f64,
    median: f64,
    high: f64,
    count: usize,
}

impl Side {
    /// `None` unless every run has the reading, as some runs without it would compare different things.
    fn of(runs: &[&Cost], read: fn(&Cost) -> Option<f64>) -> Option<Self> {
        let mut all: Vec<f64> = runs.iter().map(|r| read(r)).collect::<Option<_>>()?;
        all.sort_by(f64::total_cmp);
        let middle = all.len() / 2;
        let median = if all.len() % 2 == 1 { all[middle] } else { (all[middle - 1] + all[middle]) / 2.0 };
        Some(Self { low: all[0], median, high: all[all.len() - 1], count: all.len() })
    }

    fn show(self, words: fn(f64) -> String) -> String {
        let median = words(self.median);
        if self.count > 1 { format!("{median} ({} to {})", words(self.low), words(self.high)) } else { median }
    }

    fn json(self) -> SideJson { SideJson { low: round(self.low, 3), median: round(self.median, 3), high: round(self.high, 3) } }
}

/// "less" or "more" only when every run on one side beats every run on the other.
fn verdict(a: Side, b: Side) -> &'static str {
    if a.count.min(b.count) < ENOUGH {
        "too few runs"
    } else if b.high < a.low {
        "less"
    } else if b.low > a.high {
        "more"
    } else {
        "no clear difference"
    }
}

struct Reading {
    name: &'static str,
    key: &'static str,
    read: fn(&Cost) -> Option<f64>,
    words: fn(f64) -> String,
}

const READINGS: [Reading; 4] = [
    Reading { name: "time", key: "wall_seconds", read: |c| Some(c.wall_seconds), words: seconds },
    Reading { name: "cpu", key: "cpu_seconds", read: |c| Some(c.cpu_seconds), words: seconds },
    Reading { name: "memory", key: "peak_memory_bytes", read: |c| c.peak_memory_bytes.map(|v| v as f64), words: |v| memory(v as u64) },
    // Only when all of the work was seen, or a busier sampler would look like a hungrier command.
    Reading {
        name: "energy",
        key: "cpu_joules",
        read: |c| c.cpu_joules.filter(|_| c.seen.is_some_and(|s| s >= 0.9)),
        words: |v| format!("{v:.1} J"),
    },
];

#[derive(Serialize)]
struct SideJson {
    low: Option<f64>,
    median: Option<f64>,
    high: Option<f64>,
}

#[derive(Serialize)]
struct ReadingJson {
    a: SideJson,
    b: SideJson,
    change_percent: Option<f64>,
    verdict: &'static str,
}

#[derive(Serialize)]
struct Comparison {
    schema: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    servers: Option<[Option<String>; 2]>,
    runs: [usize; 2],
    readings: BTreeMap<&'static str, ReadingJson>,
    notes: Vec<String>,
}

pub fn main(args: &[String]) -> Result<u8, Failure> {
    let (mut json, mut files) = (false, Vec::new());
    let mut args = Args::new(args);
    while let Some(arg) = args.next() {
        match arg {
            "--json" => json = true,
            _ if arg.starts_with('-') => return Err(unknown(arg)),
            _ => files.push(arg),
        }
    }
    let [a, b] = files[..] else {
        return Err(Failure::misuse("give two reports: spo2 compare before.json after.json"));
    };
    let (first, second) = (load(a)?, load(b)?);
    let (runs_a, runs_b) = (succeeded(&first), succeeded(&second));
    if runs_a.is_empty() || runs_b.is_empty() {
        return Err(Failure::nothing("one of the reports has no run that succeeded"));
    }

    let mut notes = Vec::new();
    if let (Some(sa), Some(sb)) = (&first.server, &second.server)
        && sa != sb
    {
        notes.push(format!("the two reports ran on different servers ({sa} and {sb})"));
    }
    if first.command != second.command {
        notes.push("the two reports ran different commands".to_owned());
    }
    let counted = runs_a.len() + runs_b.len();
    let failed = first.runs.len() + second.runs.len() - counted;
    if failed > 0 {
        notes.push(format!("left out {failed} that failed"));
    }
    let noisy = runs_a.iter().chain(&runs_b).filter(|c| c.noisy()).count();
    if noisy > 0 {
        notes.push(format!(
            "{noisy} of {counted} runs shared the {COMPUTER} with other work, so repeat them on a quiet {COMPUTER} to be sure"
        ));
    }
    if runs_a.len().min(runs_b.len()) < ENOUGH {
        notes.push(format!(
            "a verdict needs {ENOUGH} runs on each side: spo2 run --warmup 1 --runs 5 --report FILE -- COMMAND"
        ));
    }

    let servers = (first.server.is_some() || second.server.is_some())
        .then(|| [first.server.clone(), second.server.clone()]);
    let rows = READINGS.iter().filter_map(|r| Some((r, Side::of(&runs_a, r.read)?, Side::of(&runs_b, r.read)?)));
    let change = |a: Side, b: Side| (a.median > 0.0).then(|| (b.median / a.median - 1.0) * 100.0);
    if json {
        let readings = rows.map(|(r, a, b)| {
            let change_percent = change(a, b).and_then(|c| round(c, 1));
            (r.key, ReadingJson { a: a.json(), b: b.json(), change_percent, verdict: verdict(a, b) })
        });
        say_json(&Comparison { schema: 1, servers, runs: [runs_a.len(), runs_b.len()], readings: readings.collect(), notes });
        return Ok(0);
    }
    let label = |file: &str, server: &Option<String>, count: usize| match server {
        Some(s) => format!("{file} ({s}), {count} runs"),
        None => format!("{file}, {count} runs"),
    };
    say(format!("a  {}\nb  {}", label(a, &first.server, runs_a.len()), label(b, &second.server, runs_b.len())));
    say("median, with the lowest and highest run");
    for (r, a, b) in rows {
        let change = change(a, b).map_or_else(|| MISSING.to_owned(), |c| format!("{c:+.1}%"));
        say(format!("{:<7} a {}   b {}   {change}, {}", r.name, a.show(r.words), b.show(r.words), verdict(a, b)));
    }
    for note in notes {
        say(format!("note: {note}"));
    }
    Ok(0)
}

fn succeeded(r: &Report) -> Vec<&Cost> { r.runs.iter().filter(|c| c.exit_code == 0).collect() }

fn load(file: &str) -> Result<Report, Failure> {
    let text = std::fs::read_to_string(file).map_err(|e| Failure::nothing(format!("can't read {file}: {e}")))?;
    serde_json::from_str(&text).map_err(|_| Failure::nothing(format!("{file} isn't a report from spo2 run")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verdict_needs_enough_runs_that_do_not_overlap() {
        let side = |low, high, count| Side { low, median: low, high, count };
        assert_eq!(verdict(side(10.0, 11.0, 1), side(5.0, 5.1, 5)), "too few runs");
        assert_eq!(verdict(side(10.0, 11.0, 3), side(8.0, 9.9, 3)), "less");
        assert_eq!(verdict(side(10.0, 11.0, 3), side(8.0, 10.1, 3)), "no clear difference");
        assert_eq!(verdict(side(10.0, 11.0, 3), side(11.5, 12.0, 3)), "more");
    }
}
