//! `spo2 compare`: two reports from `spo2 run --report`, side by side.

use serde_json::json;

use super::run::{Cost, Report, seconds};
use super::{Failure, print, round, unknown};
use crate::frame::memory;

/// Fewer runs than this can't tell a change from luck.
const ENOUGH: usize = 3;

struct Side {
    low: f64,
    median: f64,
    high: f64,
    count: usize,
}

impl Side {
    fn new(runs: &[&Cost], read: impl Fn(&Cost) -> Option<f64>) -> Option<Self> {
        let mut all: Vec<f64> = runs.iter().filter_map(|r| read(r)).collect();
        // A reading only some runs have would compare different things.
        if all.is_empty() || all.len() < runs.len() {
            return None;
        }
        all.sort_by(f64::total_cmp);
        let middle = all.len() / 2;
        let median = if all.len() % 2 == 1 { all[middle] } else { (all[middle - 1] + all[middle]) / 2.0 };
        Some(Self { low: all[0], median, high: all[all.len() - 1], count: all.len() })
    }
}

/// "less" or "more" only when every run on one side beats every run on the other.
fn verdict(a: &Side, b: &Side) -> &'static str {
    match () {
        () if a.count < ENOUGH || b.count < ENOUGH => "too few runs",
        () if b.high < a.low => "less",
        () if b.low > a.high => "more",
        () => "no clear difference",
    }
}

type Reading = (&'static str, &'static str, fn(&Cost) -> Option<f64>, fn(f64) -> String);

const READINGS: [Reading; 4] = [
    ("time", "wall_seconds", |c| Some(c.wall_seconds), seconds),
    ("cpu", "cpu_seconds", |c| Some(c.cpu_seconds), seconds),
    ("memory", "peak_memory_bytes", |c| c.peak_memory_bytes.map(|v| v as f64), |v| memory(v as u64)),
    // Only when all of the work was seen, or a busier sampler would look like a hungrier command.
    ("energy", "cpu_joules", |c| c.cpu_joules.filter(|_| c.seen.is_some_and(|s| s >= 0.9)), |v| format!("{v:.1} J")),
];

pub fn main(args: &[String]) -> Result<i32, Failure> {
    let as_json = args.iter().any(|a| a == "--json");
    let files: Vec<&String> = args.iter().filter(|a| *a != "--json").collect();
    if let Some(flag) = files.iter().find(|f| f.starts_with('-')) {
        return Err(unknown(flag));
    }
    let [a, b] = files[..] else { return Err(Failure::misuse("give two reports: spo2 compare before.json after.json")) };
    let (first, second) = (read(a)?, read(b)?);
    let good = |report: &Report| -> Vec<Cost> { report.runs.iter().filter(|r| r.exit_code == 0).cloned().collect() };
    let (good_a, good_b) = (good(&first), good(&second));
    let (runs_a, runs_b): (Vec<&Cost>, Vec<&Cost>) = (good_a.iter().collect(), good_b.iter().collect());
    if runs_a.is_empty() || runs_b.is_empty() {
        return Err(Failure::nothing("one of the reports has no run that succeeded"));
    }
    let mut notes = Vec::new();
    if first.command != second.command {
        notes.push("the two reports ran different commands".to_owned());
    }
    let failed = first.runs.len() + second.runs.len() - runs_a.len() - runs_b.len();
    if failed > 0 {
        notes.push(format!("left out {failed} that failed"));
    }
    let noisy = runs_a.iter().chain(&runs_b).filter(|r| r.noisy()).count();
    if noisy > 0 {
        notes.push(format!("{noisy} of {} runs shared the Mac with other work, so repeat them on a quiet Mac to be sure", runs_a.len() + runs_b.len()));
    }
    if runs_a.len().min(runs_b.len()) < ENOUGH {
        notes.push(format!("a verdict needs {ENOUGH} runs on each side: spo2 run --warmup 1 --runs 5 --report FILE -- COMMAND"));
    }
    let rows = READINGS.iter().filter_map(|(name, key, read, words)| {
        Some((name, key, Side::new(&runs_a, read)?, Side::new(&runs_b, read)?, words))
    });
    if as_json {
        let side = |s: &Side| json!({"low": round(s.low, 3), "median": round(s.median, 3), "high": round(s.high, 3)});
        let readings: serde_json::Map<String, serde_json::Value> = rows
            .map(|(_, key, a, b, _)| {
                let change = (a.median > 0.0).then(|| round((b.median / a.median - 1.0) * 100.0, 1)).flatten();
                ((*key).to_owned(), json!({"a": side(&a), "b": side(&b), "change_percent": change, "verdict": verdict(&a, &b)}))
            })
            .collect();
        print(&json!({"schema": 1, "runs": [runs_a.len(), runs_b.len()], "readings": readings, "notes": notes}));
        return Ok(0);
    }
    println!("a  {a}, {} runs\nb  {b}, {} runs\nmedian, with the lowest and highest run", runs_a.len(), runs_b.len());
    for (name, _, a, b, words) in rows {
        let show = |s: &Side| if s.count > 1 { format!("{} ({} to {})", words(s.median), words(s.low), words(s.high)) } else { words(s.median) };
        let change = if a.median > 0.0 { format!("{:+.1}%", (b.median / a.median - 1.0) * 100.0) } else { "–".into() };
        println!("{name:<7} a {}   b {}   {change}, {}", show(&a), show(&b), verdict(&a, &b));
    }
    for note in notes {
        println!("note: {note}");
    }
    Ok(0)
}

fn read(file: &str) -> Result<Report, Failure> {
    let text = std::fs::read_to_string(file).map_err(|e| Failure::nothing(format!("can't read {file}: {e}")))?;
    serde_json::from_str(&text).map_err(|e| Failure::nothing(format!("{file} isn't a report from spo2 run: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verdict_needs_enough_runs_that_do_not_overlap() {
        let side = |low, high, count| Side { low, median: (low + high) / 2.0, high, count };
        assert_eq!(verdict(&side(10.0, 11.0, 1), &side(5.0, 5.1, 5)), "too few runs");
        assert_eq!(verdict(&side(10.0, 11.0, 3), &side(8.0, 9.9, 3)), "less");
        assert_eq!(verdict(&side(10.0, 11.0, 3), &side(8.0, 10.1, 3)), "no clear difference");
        assert_eq!(verdict(&side(10.0, 11.0, 3), &side(11.5, 12.0, 3)), "more");
    }
}
