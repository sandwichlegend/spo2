//! `spo2 history`: what the app wrote down.

use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use serde_json::json;

use super::{Args, Failure, print, round, unknown};
use crate::config::Config;
use crate::frame::{Series, duration};
use crate::history::{Minute, Store, minute_of, time_of};
use crate::mac::short_time;

pub fn main(args: &[String]) -> Result<i32, Failure> {
    let (mut since, mut minutes, mut json) = (Duration::from_secs(3600), false, false);
    let mut args = Args::new(args);
    while let Some(flag) = args.next() {
        match flag {
            "--since" => since = args.time(flag)?.max(Duration::from_secs(60)),
            "--minutes" => minutes = true,
            "--json" => json = true,
            _ => return Err(unknown(flag)),
        }
    }
    let path = Config::path();
    let config = if path.exists() { Config::load(&path) } else { Config::default() };
    if config.save_history != Some(true) {
        return Err(Failure::nothing("SpO2 isn't saving history. Ask the user to switch it on in SpO2, under General."));
    }
    let now = SystemTime::now();
    let (history, recorder) = Store::new(path.parent().unwrap_or(&path)).load(config.history_hours, now);
    let from = now - since;
    let all = history.minutes();
    let shown: Vec<&Minute> = all.iter().filter(|m| time_of(m.at) >= from).collect();
    let Some(last) = shown.last() else {
        let end = all.last().map_or_else(String::new, |m| format!(" It ends at {}.", short_time(time_of(m.at))));
        return Err(Failure::nothing(format!("nothing was saved in that time.{end} Is the SpO2 app running?")));
    };
    let record = recorder.record();
    let ended = |began: SystemTime, secs: f32| began + Duration::from_secs_f32(secs) >= from;
    let incidents: Vec<_> = record.incidents.iter().filter(|i| ended(i.began, i.secs)).collect();
    let runs: Vec<_> = record.runs.iter().filter(|r| ended(r.began, r.secs)).collect();
    let asked = since.as_secs().div_ceil(60);
    // The minute under way isn't written yet.
    let stale = minute_of(now) > last.at + 120;
    let mut busiest: HashMap<&str, u32> = HashMap::new();
    for name in shown.iter().filter_map(|m| m.busiest.as_deref()) {
        *busiest.entry(name).or_default() += 1;
    }
    let mut busiest: Vec<_> = busiest.into_iter().collect();
    busiest.sort_by_key(|&(name, count)| (std::cmp::Reverse(count), name));
    busiest.truncate(4);
    // The average, the highest, and the minute that was in.
    let sum = |read: &dyn Fn(&Minute) -> f32, peak: &dyn Fn(&Minute) -> f32| {
        let known: Vec<(&Minute, f32)> = shown.iter().map(|m| (*m, read(m))).filter(|(_, v)| v.is_finite()).collect();
        let top = shown.iter().map(|m| (*m, peak(m))).filter(|(_, v)| v.is_finite()).max_by(|a, b| a.1.total_cmp(&b.1))?;
        (!known.is_empty()).then(|| (known.iter().map(|k| k.1).sum::<f32>() / known.len() as f32, top.1, top.0))
    };
    let readings = [
        ("cpu", "cpu_percent", Series::Cpu), ("gpu", "gpu_percent", Series::Gpu), ("memory", "memory_percent", Series::Memory),
        ("heat", "cpu_celsius", Series::Temperature), ("power", "mac_watts", Series::Power),
    ];
    let rows: Vec<_> = readings
        .into_iter()
        .filter_map(|(name, key, series)| {
            let peak = move |m: &Minute| if series == Series::Cpu { m.cpu_peak.unwrap_or(f32::NAN) } else { m.read(series) };
            sum(&|m| m.read(series), &peak).map(|found| (name, key, series, found))
        })
        .collect();
    if json {
        let summary: serde_json::Map<String, serde_json::Value> = rows
            .iter()
            .map(|(_, key, _, (average, peak, at))| {
                ((*key).to_owned(), json!({"average": round(*average, 1), "peak": round(*peak, 1), "peak_at": at.at, "busiest_then": at.busiest}))
            })
            .collect();
        let mut out = json!({
            "schema": 1, "from": minute_of(from), "last_saved": last.at, "stale": stale,
            "minutes_asked": asked, "minutes_saved": shown.len(), "summary": summary,
            "busiest": busiest.iter().map(|(name, count)| json!({"name": name, "minutes": count})).collect::<Vec<_>>(),
            "incidents": incidents, "runs": runs,
        });
        if minutes {
            out["minutes"] = json!(shown);
        }
        print(&out);
        return Ok(0);
    }
    println!("last {} · {} of {asked} minutes saved", duration(since.as_secs_f32()), shown.len());
    if stale {
        println!("note: nothing since {}. The app isn't running, or the Mac was asleep.", short_time(time_of(last.at)));
    }
    for (name, _, series, (average, peak, at)) in &rows {
        let who = at.busiest.as_ref().filter(|_| *series == Series::Cpu).map_or_else(String::new, |b| format!(" ({b})"));
        println!("{name:<8}{} on average · {} at {}{who}", series.words(*average), series.words(*peak), short_time(time_of(at.at)));
    }
    let words: Vec<_> = busiest.iter().map(|(name, count)| format!("{name} in {count}")).collect();
    println!("busiest {} minutes", words.join(", "));
    if incidents.is_empty() {
        println!("no incidents (CPU over 80%, chip over 90° or memory short, for ten seconds)");
    }
    for i in incidents {
        let who = i.culprit.as_ref().map_or_else(String::new, |c| format!(" · {c}"));
        println!("incident at {}: {} for {} · peak {}{who}", short_time(i.began), i.trouble.name(), duration(i.secs), i.trouble.peak(i.peak));
    }
    for r in runs {
        println!("run {} at {}: {} · CPU {:.0}% on average", r.number, short_time(r.began), duration(r.secs), r.cpu_average());
    }
    if minutes {
        println!("time  cpu%  peak%  gpu%  mem%  °C  W  busiest");
        for m in shown {
            let v = |v: Option<f32>| v.map_or_else(|| "–".into(), |v| format!("{v:.0}"));
            println!(
                "{}  {}  {}  {}  {}  {}  {}  {}", short_time(time_of(m.at)), v(m.cpu), v(m.cpu_peak), v(m.gpu), v(m.memory),
                v(m.temperature), v(m.watts), m.busiest.as_deref().unwrap_or("–"),
            );
        }
    }
    Ok(0)
}
