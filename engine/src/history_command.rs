//! `spo2 history`: what the server wrote down.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{Value, json};

use crate::command::{Args, Failure, round, say, say_json, unknown};
use crate::history::{Minute, Store, minute_of};
use crate::machine::{self, short_time};
use crate::recorder::{Incident, Run};
use crate::servers;
use crate::settings::{Settings, config_path, home_dir};
use crate::ssh;
use crate::words::{COMPUTER, MISSING, degrees, duration, percent, watts};

struct Reading {
    name: &'static str,
    key: &'static str,
    average: fn(&Minute) -> Option<f32>,
    peak: fn(&Minute) -> Option<f32>,
    words: fn(f32) -> String,
}

const READINGS: [Reading; 5] = [
    Reading { name: "cpu", key: "cpu_percent", average: |m| m.cpu, peak: |m| m.cpu_peak, words: percent },
    Reading { name: "gpu", key: "gpu_percent", average: |m| m.gpu, peak: |m| m.gpu, words: percent },
    Reading { name: "memory", key: "memory_percent", average: |m| m.memory, peak: |m| m.memory, words: percent },
    Reading { name: "heat", key: "cpu_celsius", average: |m| m.temperature, peak: |m| m.temperature, words: degrees },
    Reading { name: "power", key: "mac_watts", average: |m| m.watts, peak: |m| m.watts, words: watts },
];

struct Summary<'a> {
    reading: &'static Reading,
    average: f32,
    peak: f32,
    peak_at: u64,
    busiest_then: Option<&'a str>,
}

/// One for each reading that any minute has.
fn summarize<'a>(shown: &[&'a Minute]) -> Vec<Summary<'a>> {
    let one = |reading: &'static Reading| {
        let all: Vec<f32> = shown.iter().filter_map(|m| (reading.average)(m)).collect();
        let (peak, then) = shown
            .iter()
            .filter_map(|m| Some(((reading.peak)(m)?, *m)))
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        let average = (!all.is_empty()).then(|| all.iter().sum::<f32>() / all.len() as f32)?;
        Some(Summary { reading, average, peak, peak_at: then.at, busiest_then: then.busiest.as_deref() })
    };
    READINGS.iter().filter_map(one).collect()
}

#[derive(Serialize)]
struct SummaryJson<'a> {
    average: Option<f64>,
    peak: Option<f64>,
    peak_at: u64,
    busiest_then: Option<&'a str>,
}

/// In how many minutes a process was the busiest.
#[derive(Serialize)]
struct Busiest<'a> {
    name: &'a str,
    minutes: u32,
}

#[derive(Serialize)]
struct HistoryJson<'a> {
    schema: u32,
    from: u64,
    last_saved: u64,
    stale: bool,
    minutes_asked: u64,
    minutes_saved: usize,
    summary: BTreeMap<&'static str, SummaryJson<'a>>,
    busiest: Vec<Busiest<'a>>,
    incidents: Vec<&'a Incident>,
    runs: Vec<&'a Run>,
    #[serde(skip_serializing_if = "Option::is_none")]
    minutes: Option<Vec<&'a Minute>>,
}

fn busiest<'a>(shown: &[&'a Minute]) -> Vec<Busiest<'a>> {
    let mut counts: HashMap<&str, u32> = HashMap::new();
    for name in shown.iter().filter_map(|m| m.busiest.as_deref()) {
        *counts.entry(name).or_default() += 1;
    }
    let mut all: Vec<_> = counts.into_iter().map(|(name, minutes)| Busiest { name, minutes }).collect();
    all.sort_by(|a, b| b.minutes.cmp(&a.minutes).then(a.name.cmp(b.name)));
    all.truncate(4);
    all
}

pub fn main(args: &[String]) -> Result<u8, Failure> {
    if let Some((switch @ ("on" | "off"), rest)) = args.split_first().map(|(a, rest)| (a.as_str(), rest)) {
        return history_switch(switch == "on", rest);
    }
    let (mut since, mut since_raw, mut show_minutes, mut json, mut on) =
        (Duration::from_secs(3600), None::<String>, false, false, None::<String>);
    let mut args = Args::new(args);
    while let Some(flag) = args.next() {
        match flag {
            "--since" => {
                let (parsed, raw) = args.time_raw(flag)?;
                since = parsed.max(Duration::from_secs(60));
                since_raw = Some(raw.to_owned());
            }
            "--minutes" => show_minutes = true,
            "--json" => json = true,
            "--on" => on = Some(args.value(flag)?.to_owned()),
            _ => return Err(unknown(flag)),
        }
    }

    if let Some(target) = on {
        return remote_history(&target, since_raw.as_deref(), show_minutes, json);
    }

    let home = home_dir();
    let settings = Settings::load(&config_path(&home));
    if !settings.save_history {
        let how = if cfg!(target_os = "macos") { "in SpO2, under General" } else { "with: spo2 history on" };
        return Err(Failure::nothing(format!("SpO2 isn't saving history. Ask the user to switch it on {how}.")));
    }

    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let from = now.saturating_sub(since);
    let (hist, rec) = Store::new(&machine::data_dir(&home)).load(settings.history_hours, now.as_secs());
    let shown: Vec<&Minute> = hist.minutes.iter().filter(|m| Duration::from_secs(m.at) >= from).collect();
    let Some(last) = shown.last() else {
        let end = hist.minutes.last().map_or_else(String::new, |m| format!(" It ends at {}.", short_time(m.at)));
        let check =
            if cfg!(target_os = "macos") { "Is the SpO2 app running?" } else { "Check it with: systemctl --user status spo2" };
        return Err(Failure::nothing(format!("nothing was saved in that time.{end} {check}")));
    };

    let recent = |began: u64, secs: f32| Duration::from_secs(began) + Duration::from_secs_f32(secs.max(0.0)) >= from;
    let incidents: Vec<&Incident> = rec.events.incidents.iter().filter(|i| recent(i.began, i.secs)).collect();
    let runs: Vec<&Run> = rec.events.runs.iter().filter(|r| recent(r.began, r.secs)).collect();
    let asked = since.as_secs().div_ceil(60);
    let stale = minute_of(now.as_secs()) > last.at + 120;
    let (summary, busiest) = (summarize(&shown), busiest(&shown));

    if json {
        let summary = summary.iter().map(|s| {
            let (average, peak) = (round(s.average, 1), round(s.peak, 1));
            (s.reading.key, SummaryJson { average, peak, peak_at: s.peak_at, busiest_then: s.busiest_then })
        });
        say_json(&HistoryJson {
            schema: 1,
            from: minute_of(from.as_secs()),
            last_saved: last.at,
            stale,
            minutes_asked: asked,
            minutes_saved: shown.len(),
            summary: summary.collect(),
            busiest,
            incidents,
            runs,
            minutes: show_minutes.then_some(shown),
        });
        return Ok(0);
    }

    say(format!("last {} · {} of {asked} minutes saved", duration(since.as_secs_f64()), shown.len()));
    if stale {
        let who = if cfg!(target_os = "macos") { "The app" } else { "The server" };
        say(format!("note: nothing since {}. {who} isn't running, or the {COMPUTER} was asleep.", short_time(last.at)));
    }
    for s in &summary {
        let who = s.busiest_then.filter(|_| s.reading.name == "cpu").map_or_else(String::new, |b| format!(" ({b})"));
        let (average, peak) = ((s.reading.words)(s.average), (s.reading.words)(s.peak));
        say(format!("{:<8}{average} on average · {peak} at {}{who}", s.reading.name, short_time(s.peak_at)));
    }
    if !busiest.is_empty() {
        let names: Vec<_> = busiest.iter().map(|b| format!("{} in {}", b.name, b.minutes)).collect();
        say(format!("busiest {} minutes", names.join(", ")));
    }
    if incidents.is_empty() {
        say("no incidents (CPU over 80%, chip over 90° or memory short, for ten seconds)");
    }
    for i in incidents {
        let who = i.culprit.as_ref().map_or_else(String::new, |c| format!(" · {c}"));
        let (what, long) = (i.trouble.label(), duration(i.secs.into()));
        say(format!("incident at {}: {what} for {long} · peak {}{who}", short_time(i.began), i.trouble.peak_words(i.peak)));
    }
    for r in runs {
        let long = duration(r.secs.into());
        say(format!("run {} at {}: {long} · CPU {:.0}% on average", r.number, short_time(r.began), r.cpu_average()));
    }
    if show_minutes {
        say("time  cpu%  peak%  gpu%  mem%  °C  W  busiest");
        let cell = |v: Option<f32>| v.map_or_else(|| MISSING.to_owned(), |v| format!("{v:.0}"));
        for m in shown {
            let cells = [m.cpu, m.cpu_peak, m.gpu, m.memory, m.temperature, m.watts].map(cell).join("  ");
            say(format!("{}  {cells}  {}", short_time(m.at), m.busiest.as_deref().unwrap_or(MISSING)));
        }
    }
    Ok(0)
}

#[cfg(target_os = "linux")]
use crate::linux::service::history_switch;

#[cfg(not(target_os = "linux"))]
fn history_switch(_: bool, _: &[String]) -> Result<u8, Failure> {
    Err(Failure::nothing("on a Mac, the switch is in the SpO2 app, under General"))
}

fn remote_history(target: &str, since_raw: Option<&str>, show_minutes: bool, json: bool) -> Result<u8, Failure> {
    let home = home_dir();
    servers::find_server(&home, target)?;
    let mut remote = vec!["history".to_owned()];
    if let Some(raw) = since_raw {
        remote.push("--since".to_owned());
        remote.push(raw.to_owned());
    }
    if show_minutes {
        remote.push("--minutes".to_owned());
    }
    if json {
        remote.push("--json".to_owned());
    }
    let out = ssh::run_remote_spo2(&home, target, &remote)?;
    if out.code != 0 {
        let msg = out
            .stderr
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| l.strip_prefix("spo2: ").unwrap_or(l))
            .unwrap_or("remote history failed");
        return Err(Failure { code: out.code, words: format!("{target}: {msg}") });
    }
    if json {
        let mut value: Value = serde_json::from_str(&out.stdout).map_err(|_| {
            Failure::nothing(format!("{target} sent unexpected output. Update spo2 on {target}."))
        })?;
        if let Some(schema) = value.get("schema").and_then(Value::as_u64) {
            ssh::check_schema(schema as u32, target)?;
        }
        if let Some(obj) = value.as_object_mut() {
            obj.insert("server".to_owned(), json!(target));
        }
        say_json(&value);
    } else {
        print!("{}", out.stdout);
    }
    Ok(0)
}
