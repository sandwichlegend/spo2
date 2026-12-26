//! The last day or so, a reading a minute, and the files that carry it past a restart.
//! `history.jsonl` holds one `Minute` per line, `connections.jsonl` holds hourly connection rows
//! and their deltas, and `events.json` holds the recorder's runs and incidents. All are mode 0600,
//! as they name processes.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::connections::{AppTraffic, ConnectionRow, Connections};
use crate::recorder::{Events, Recorder, Tally};
use crate::settings::{PRIVATE, remove_if_exists, replace};
use crate::snapshot::Snapshot;

/// Averages over one minute. A reading the computer doesn't report is `None`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Minute {
    /// When it began, in seconds since 1970. Always a multiple of 60.
    pub at: u64,
    pub cpu: Option<f32>,
    pub cpu_peak: Option<f32>,
    pub gpu: Option<f32>,
    pub memory: Option<f32>,
    pub pressure: Option<f32>,
    pub pressure_level: Option<u32>,
    pub temperature: Option<f32>,
    pub watts: Option<f32>,
    /// Bytes per second, like the three after it.
    pub net_down: Option<f32>,
    pub net_up: Option<f32>,
    pub disk_read: Option<f32>,
    pub disk_write: Option<f32>,
    /// The process that used the most CPU.
    pub busiest: Option<String>,
    /// The five apps that moved the most network bytes in this minute.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<AppTraffic>,
}

pub fn minute_of(unix_secs: u64) -> u64 { unix_secs / 60 * 60 }

pub fn tenth(v: f32) -> f32 { (v * 10.0).round() / 10.0 }

/// A time-weighted mean of the samples that had the reading.
#[derive(Clone, Copy, Default)]
struct Mean {
    sum: f32,
    secs: f32,
}

impl Mean {
    fn value(self) -> Option<f32> { (self.secs > 0.0).then(|| tenth(self.sum / self.secs)) }
}

struct OpenMinute {
    at: u64,
    means: [Mean; 10],
    pressure_level: u32,
    cpu_peak: f32,
    tally: Tally,
}

impl OpenMinute {
    fn new(at: u64) -> Self {
        Self { at, means: [Mean::default(); 10], pressure_level: 0, cpu_peak: f32::NAN, tally: Tally::default() }
    }

    fn add(&mut self, s: &Snapshot, secs: f32) {
        let readings = [
            s.cpu_usage, s.gpu_usage, s.memory_percent(), s.memory_pressure_percent, s.cpu_temp, s.system_watts, s.net_down, s.net_up,
            s.disk_read, s.disk_write,
        ];
        for (mean, v) in self.means.iter_mut().zip(readings).filter(|(_, v)| v.is_finite()) {
            mean.sum += v * secs;
            mean.secs += secs;
        }
        self.pressure_level = self.pressure_level.max(s.memory_pressure);
        self.cpu_peak = self.cpu_peak.max(s.cpu_usage);
        self.tally.add_cpu(s, secs);
    }

    fn close(self, apps: Vec<AppTraffic>) -> Minute {
        let [cpu, gpu, memory, pressure, temperature, watts, net_down, net_up, disk_read, disk_write] = self.means.map(Mean::value);
        let pressure_level = (self.pressure_level > 0).then_some(self.pressure_level);
        let cpu_peak = Some(self.cpu_peak).filter(|v| v.is_finite()).map(tenth);
        let busiest = self.tally.top();
        Minute {
            at: self.at, cpu, cpu_peak, gpu, memory, pressure, pressure_level, temperature, watts, net_down, net_up, disk_read,
            disk_write, busiest, apps,
        }
    }
}

/// What happened when a sample was added to [`History`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    /// Still inside the open minute.
    Open,
    /// Finished a minute newer than all previous ones.
    Appended,
    /// Finished a minute at or before an existing one (clock went back).
    Replaced,
}

impl Added {
    pub fn closed(self) -> bool { self != Self::Open }
}

pub struct History {
    /// Oldest first.
    pub minutes: Vec<Minute>,
    open: Option<OpenMinute>,
    secs: u64,
}

impl History {
    pub fn new(hours: u32) -> Self { Self { minutes: Vec::new(), open: None, secs: u64::from(hours) * 3600 } }

    /// Changes how far back it goes, and forgets what is older.
    pub fn keep(&mut self, hours: u32, now: u64) {
        self.secs = u64::from(hours) * 3600;
        self.minutes.retain(|m| m.at + self.secs > minute_of(now));
    }

    /// Takes in a sample covering the last `secs` seconds.
    pub fn add(&mut self, s: &Snapshot, secs: f32, now: u64, apps: impl FnOnce(u64) -> Vec<AppTraffic>) -> Added {
        let at = minute_of(now);
        let clock_back = self.open.as_ref().is_some_and(|o| at < o.at);
        let done = self.open.take_if(|o| o.at != at).map(|o| {
            let ended_at = o.at;
            o.close(apps(ended_at))
        });
        self.open.get_or_insert_with(|| OpenMinute::new(at)).add(s, secs);
        let Some(minute) = done else { return Added::Open };
        let replaced = clock_back || self.minutes.last().is_some_and(|m| m.at >= minute.at);
        // If the clock was set back, what it says now replaces what it said before.
        self.minutes.retain(|m| m.at < minute.at && m.at + self.secs > minute.at);
        self.minutes.push(minute);
        if replaced { Added::Replaced } else { Added::Appended }
    }
}

/// The saved files.
pub struct Store {
    minutes: PathBuf,
    events: PathBuf,
    connections: PathBuf,
    /// Lines added since the file was last written afresh.
    added: u32,
}

impl Store {
    pub fn new(folder: &Path) -> Self {
        Self {
            minutes: folder.join("history.jsonl"),
            events: folder.join("events.json"),
            connections: folder.join("connections.jsonl"),
            added: 0,
        }
    }

    pub fn load(&self, hours: u32, now: u64) -> (History, Recorder) {
        let mut history = History::new(hours);
        let last = minute_of(now);
        // A line cut short by a crash is no minute, and may not be text either.
        let lines = fs::read(&self.minutes).unwrap_or_default();
        history.minutes = lines
            .split(|&b| b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Minute>(line).ok())
            .filter(|m| m.at <= last && m.at + history.secs > last)
            .collect();
        history.minutes.sort_by_key(|m| m.at);
        let events = match fs::read(&self.events) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|e| {
                eprintln!("spo2: can't read {}: {e}", self.events.display());
                Events::default()
            }),
            Err(_) => Events::default(),
        };
        (history, Recorder::new(events))
    }

    /// Adds the newest minute. Once an hour the file is written afresh without what is too old.
    pub fn add_minute(&mut self, h: &History) -> io::Result<()> {
        let Some(minute) = h.minutes.last() else { return Ok(()) };
        self.added += 1;
        if self.added >= 60 {
            return self.save_minutes(h);
        }
        if let Some(folder) = self.minutes.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut file = OpenOptions::new().append(true).create(true).mode(PRIVATE).open(&self.minutes)?;
        file.set_permissions(fs::Permissions::from_mode(PRIVATE))?;
        file.write_all((serde_json::to_string(minute)? + "\n").as_bytes())
    }

    pub fn save_minutes(&mut self, h: &History) -> io::Result<()> {
        self.added = 0;
        let mut text = Vec::new();
        for m in &h.minutes {
            serde_json::to_writer(&mut text, m)?;
            text.push(b'\n');
        }
        replace(&self.minutes, &text, PRIVATE)
    }

    pub fn load_connections(&self, hours: u32, now: u64) -> Connections {
        let mut connections = Connections::new(hours);
        let lines = fs::read(&self.connections).unwrap_or_default();
        for line in lines.split(|&b| b == b'\n') {
            if let Ok(row) = serde_json::from_slice::<ConnectionRow>(line) {
                connections.load_row(row, now);
            }
        }
        connections.finish_load();
        connections
    }

    pub fn has_connections_file(&self) -> bool { self.connections.exists() }

    /// Appends what each row gained since the last append or rewrite.
    pub fn append_connections(&self, c: &mut Connections) -> io::Result<()> {
        if !c.has_pending() {
            return Ok(());
        }
        if let Some(folder) = self.connections.parent() {
            fs::create_dir_all(folder)?;
        }
        let mut text = Vec::new();
        for row in c.pending() {
            serde_json::to_writer(&mut text, &row)?;
            text.push(b'\n');
        }
        let mut file = OpenOptions::new().append(true).create(true).mode(PRIVATE).open(&self.connections)?;
        file.set_permissions(fs::Permissions::from_mode(PRIVATE))?;
        file.write_all(&text)?;
        c.clear_pending();
        Ok(())
    }

    /// Writes `connections.jsonl` afresh with whole rows.
    pub fn save_connections(&self, c: &mut Connections) -> io::Result<()> {
        let mut text = Vec::new();
        for row in c.all() {
            serde_json::to_writer(&mut text, &row)?;
            text.push(b'\n');
        }
        replace(&self.connections, &text, PRIVATE)?;
        c.clear_pending();
        Ok(())
    }

    pub fn save_events(&self, events: &Events) -> io::Result<()> {
        replace(&self.events, serde_json::to_string_pretty(events)?.as_bytes(), PRIVATE)
    }

    pub fn delete(&self) -> io::Result<()> {
        remove_if_exists(&self.minutes)?;
        remove_if_exists(&self.events)?;
        remove_if_exists(&self.connections)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 1_800_000_000;

    fn sample(cpu: f32) -> Snapshot { Snapshot { cpu_usage: cpu, memory_pressure: 1, ..Snapshot::default() } }

    #[test]
    fn a_day_survives_a_restart_and_a_torn_line() {
        let folder = std::env::temp_dir().join(format!("spo2-history-{}", std::process::id()));
        let mut store = Store::new(&folder);
        let (mut history, mut rec) = store.load(24, START);
        store.save_minutes(&history).unwrap();
        rec.start(START);
        for i in 0..90 {
            let s = sample(if i % 2 == 0 { 20.0 } else { 40.0 });
            rec.add(&s, 2.0, START + i * 2);
            if history.add(&s, 2.0, START + i * 2, |_| Vec::new()).closed() {
                store.add_minute(&history).unwrap();
            }
        }
        rec.stop();
        store.save_events(&rec.events).unwrap();
        for path in [&store.minutes, &store.events] {
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        OpenOptions::new().append(true).open(&store.minutes).unwrap().write_all(b"{\"at\":18000").unwrap();

        let (loaded, rec) = store.load(24, START + 180);
        assert_eq!(loaded.minutes.len(), 2);
        assert_eq!((loaded.minutes[0].cpu, loaded.minutes[0].cpu_peak, loaded.minutes[0].watts), (Some(30.0), Some(40.0), None));
        let run = &rec.events.runs[0];
        assert_eq!((run.secs, run.cpu_average().round(), run.energy, run.temp_peak), (180.0, 30.0, None, None));

        // A day later the first minute is too old.
        assert_eq!(store.load(24, START + 24 * 3600).0.minutes.len(), 1);
        store.delete().unwrap();
        assert!(store.load(24, START + 180).0.minutes.is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_clock_set_back_replaces_what_it_said_before() {
        let mut h = History::new(24);
        let mut results = Vec::new();
        for (cpu, at) in [(10.0, 0), (10.0, 60), (10.0, 120), (50.0, 60), (50.0, 120)] {
            results.push(h.add(&sample(cpu), 2.0, START + at, |_| Vec::new()));
        }
        assert_eq!(results, [Added::Open, Added::Appended, Added::Appended, Added::Replaced, Added::Replaced]);
        let seen: Vec<_> = h.minutes.iter().map(|m| (m.at - START, m.cpu)).collect();
        assert_eq!(seen, [(0, Some(10.0)), (60, Some(50.0))]);
    }

    #[test]
    fn old_history_without_apps_loads_and_empty_apps_is_omitted() {
        let folder = std::env::temp_dir().join(format!("spo2-old-hist-{}", std::process::id()));
        let mut store = Store::new(&folder);
        fs::create_dir_all(&folder).unwrap();
        let old_line = format!(r#"{{"at":{START},"cpu":12.5,"busiest":"cc"}}"#);
        fs::write(&store.minutes, format!("{old_line}\n")).unwrap();

        let (mut loaded, _) = store.load(24, START + 60);
        assert_eq!(loaded.minutes.len(), 1);
        assert!(loaded.minutes[0].apps.is_empty());
        assert_eq!((loaded.minutes[0].pressure, loaded.minutes[0].pressure_level), (None, None));
        // Empty `apps` is left out when serialized.
        assert!(!serde_json::to_string(&loaded.minutes[0]).unwrap().contains("\"apps\""));

        // A minute with apps round-trips cleanly.
        loaded.add(&sample(20.0), 2.0, START + 60, |_| Vec::new());
        loaded.add(&sample(20.0), 2.0, START + 120, |_| {
            vec![AppTraffic { name: "Dropbox".into(), down: 1200.0, up: 80.0 }]
        });
        store.save_minutes(&loaded).unwrap();
        let (reloaded, _) = store.load(24, START + 120);
        assert_eq!(reloaded.minutes.len(), 2);
        assert!(reloaded.minutes[0].apps.is_empty());
        assert_eq!(reloaded.minutes[1].apps, [AppTraffic { name: "Dropbox".into(), down: 1200.0, up: 80.0 }]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn minute_records_time_weighted_pressure_mean_and_worst_level() {
        let mut h = History::new(24);
        let with = |pct, level| Snapshot { memory_pressure_percent: pct, memory_pressure: level, ..Snapshot::default() };
        // Minute 0: weighted mean of (40 for 2s, 70 for 6s, NaN for 2s) = (80 + 420) / 8 = 62.5; worst level = 4.
        h.add(&with(40.0, 1), 2.0, START, |_| Vec::new());
        h.add(&with(70.0, 4), 6.0, START + 2, |_| Vec::new());
        h.add(&with(f32::NAN, 2), 2.0, START + 8, |_| Vec::new());
        // Minute 1: all unknown (0 / NaN).
        h.add(&with(f32::NAN, 0), 2.0, START + 60, |_| Vec::new());
        // Minute 2 triggers closing minute 1.
        h.add(&with(20.0, 1), 2.0, START + 120, |_| Vec::new());

        assert_eq!(h.minutes.len(), 2);
        assert_eq!((h.minutes[0].pressure, h.minutes[0].pressure_level), (Some(62.5), Some(4)));
        assert_eq!((h.minutes[1].pressure, h.minutes[1].pressure_level), (None, None));
        let json = serde_json::to_string(&h.minutes[1]).unwrap();
        assert!(json.contains(r#""pressure":null,"pressure_level":null"#), "{json}");
    }

    #[test]
    fn connections_deltas_merge_on_load_and_survive_a_torn_line() {
        use crate::connections::Protocol;

        let folder = std::env::temp_dir().join(format!("spo2-conns-{}", std::process::id()));
        let store = Store::new(&folder);
        let mut c = Connections::new(24);
        c.record("Dropbox", "162.125.6.1", 443, Protocol::Tcp, 2, 10_000, 1_000, START + 12);
        store.append_connections(&mut c).unwrap();
        assert!(!c.has_pending());
        assert_eq!(fs::metadata(&store.connections).unwrap().permissions().mode() & 0o777, 0o600);

        // Second delta for the same row, with an earlier `first` and a later `last` once merged.
        c.record("Dropbox", "162.125.6.1", 443, Protocol::Tcp, 1, 8_230, 3_200, START + 3011);
        store.append_connections(&mut c).unwrap();
        // Append a torn line at the end.
        OpenOptions::new().append(true).open(&store.connections).unwrap().write_all(b"{\"at\":18000").unwrap();

        let mut loaded = store.load_connections(24, START + 3011);
        assert_eq!(
            loaded.all(),
            [ConnectionRow {
                at: START,
                app: "Dropbox".into(),
                remote: "162.125.6.1".into(),
                port: 443,
                protocol: Protocol::Tcp,
                count: 3,
                down: 18_230,
                up: 4_200,
                first: START + 12,
                last: START + 3011,
            }]
        );

        // Rewriting afresh compacts the file to a single whole-row line.
        store.save_connections(&mut loaded).unwrap();
        assert_eq!(fs::read_to_string(&store.connections).unwrap().lines().count(), 1);
        // Too old a day later.
        assert!(store.load_connections(24, START + 24 * 3600).is_empty());
        // `delete` removes connections.jsonl too.
        store.delete().unwrap();
        assert!(!store.has_connections_file());
        fs::remove_dir_all(folder).unwrap();
    }
}
