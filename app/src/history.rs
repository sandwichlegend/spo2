//! The last day or so, a reading a minute, and the files that carry it past a restart.
//!
//! `history.jsonl` holds one [`Minute`] per line. `events.json` holds the recorder's runs and
//! incidents. Both are readable only by the user, as they name processes.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::engine::{Snapshot, known};
use crate::frame::Series;
use crate::recorder::{Events, Recorder, Tally};

/// The most points a graph of the history has. Past that, each stands for several minutes.
const POINTS: usize = 24 * 60;

/// Averages over one minute. A reading the Mac doesn't report is left out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Minute {
    /// When it began, in seconds since 1970. Always a multiple of 60.
    pub at: u64,
    pub cpu: Option<f32>,
    pub cpu_peak: Option<f32>,
    pub gpu: Option<f32>,
    pub memory: Option<f32>,
    pub temperature: Option<f32>,
    pub watts: Option<f32>,
    /// Bytes per second, like the three after it.
    pub net_down: Option<f32>,
    pub net_up: Option<f32>,
    pub disk_read: Option<f32>,
    pub disk_write: Option<f32>,
    /// The process that used the most CPU.
    pub busiest: Option<String>,
}

impl Minute {
    pub fn read(&self, series: Series) -> f32 {
        let v = match series {
            Series::Cpu => self.cpu,
            Series::Gpu => self.gpu,
            Series::Memory => self.memory,
            Series::Temperature => self.temperature,
            Series::Power => self.watts,
            Series::NetDown => self.net_down,
            Series::NetUp => self.net_up,
            Series::DiskRead => self.disk_read,
            Series::DiskWrite => self.disk_write,
            Series::Clock => None,
        };
        v.unwrap_or(f32::NAN)
    }
}

/// The minute under way.
#[derive(Default)]
struct Open {
    at: u64,
    /// Reading times seconds, and those seconds, for each of [`Open::SERIES`].
    sums: [(f32, f32); Open::SERIES.len()],
    cpu_peak: f32,
    tally: Tally,
}

impl Open {
    const SERIES: [Series; 9] = [
        Series::Cpu, Series::Gpu, Series::Memory, Series::Temperature, Series::Power,
        Series::NetDown, Series::NetUp, Series::DiskRead, Series::DiskWrite,
    ];

    fn new(at: u64) -> Self { Self { at, cpu_peak: f32::NAN, ..Self::default() } }

    fn add(&mut self, s: &Snapshot, secs: f32) {
        for (series, (sum, time)) in Self::SERIES.into_iter().zip(&mut self.sums) {
            if let Some(v) = known(series.read(s)) {
                *sum += v * secs;
                *time += secs;
            }
        }
        self.cpu_peak = self.cpu_peak.max(s.cpu_usage);
        self.tally.add(s.top_cpu(), |t| t.cpu * secs);
    }

    fn close(self) -> Minute {
        // A tenth is as fine as anything here is shown, and keeps the file small.
        let tenth = |v: f32| (v * 10.0).round() / 10.0;
        let [cpu, gpu, memory, temperature, watts, net_down, net_up, disk_read, disk_write] =
            self.sums.map(|(sum, time)| (time > 0.0).then(|| tenth(sum / time)));
        Minute {
            at: self.at, cpu, cpu_peak: known(self.cpu_peak).map(tenth), gpu, memory, temperature, watts,
            net_down, net_up, disk_read, disk_write, busiest: self.tally.top(),
        }
    }
}

/// The start of the minute `at` falls in, in seconds since 1970.
pub fn minute_of(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 60 * 60
}

pub fn time_of(minute: u64) -> SystemTime { UNIX_EPOCH + Duration::from_secs(minute) }

pub struct History {
    /// Oldest first. Minutes asleep or not running are missing.
    minutes: Arc<Vec<Minute>>,
    open: Option<Open>,
    /// How far back to keep them.
    secs: u64,
}

/// `minutes` as the points of a graph over the `hours` up to `end`, oldest first. A point that
/// stands for several minutes is the one highest in `series`, so no spike is lost.
pub fn points(minutes: &[Minute], end: u64, hours: u32, series: Series) -> Vec<Option<&Minute>> {
    let span = hours as usize * 60;
    let each = span.div_ceil(POINTS);
    let mut points = vec![None::<&Minute>; span.div_ceil(each)];
    let last = points.len() - 1;
    for minute in minutes {
        let back = end.checked_sub(minute.at).map(|secs| secs as usize / 60 / each).filter(|&back| back <= last);
        let Some(point) = back.map(|back| &mut points[last - back]) else { continue };
        // Written so that any reading beats a missing one.
        if !point.is_some_and(|best| best.read(series) >= minute.read(series) || minute.read(series).is_nan()) {
            *point = Some(minute);
        }
    }
    points
}

impl History {
    pub fn new(hours: u32) -> Self { Self { minutes: Arc::default(), open: None, secs: u64::from(hours) * 3600 } }

    /// Changes how far back it goes, and forgets what is older.
    pub fn keep(&mut self, hours: u32, now: SystemTime) {
        self.secs = u64::from(hours) * 3600;
        let (now, secs) = (minute_of(now), self.secs);
        Arc::make_mut(&mut self.minutes).retain(|m| m.at + secs > now);
    }

    pub fn minutes(&self) -> Arc<Vec<Minute>> { self.minutes.clone() }

    /// Takes in a sample that covers the last `secs` seconds. True when that finished a minute.
    pub fn add(&mut self, s: &Snapshot, secs: f32, now: SystemTime) -> bool {
        let at = minute_of(now);
        let done = self.open.take_if(|open| open.at != at).map(Open::close);
        self.open.get_or_insert_with(|| Open::new(at)).add(s, secs);
        let Some(minute) = done else { return false };
        let minutes = Arc::make_mut(&mut self.minutes);
        // If the clock was set back, what it says now replaces what it said before.
        let secs = self.secs;
        minutes.retain(|m| m.at < minute.at && m.at + secs > minute.at);
        minutes.push(minute);
        true
    }
}

/// The files, next to the settings.
pub struct Store {
    minutes: PathBuf,
    events: PathBuf,
    /// Lines added since the file was last written whole.
    added: usize,
}

impl Store {
    pub fn new(dir: &Path) -> Self {
        Self { minutes: dir.join("history.jsonl"), events: dir.join("events.json"), added: 0 }
    }

    /// What was saved. Anything unreadable, such as a line cut short by a crash, is skipped.
    pub fn load(&self, hours: u32, now: SystemTime) -> (History, Recorder) {
        let mut history = History::new(hours);
        let last = minute_of(now);
        let minutes = fs::read_to_string(&self.minutes).unwrap_or_default();
        let mut minutes: Vec<Minute> = minutes.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        minutes.retain(|m| m.at <= last && m.at + history.secs > last);
        minutes.sort_by_key(|m| m.at);
        let events = fs::read_to_string(&self.events).ok().and_then(|text| {
            serde_json::from_str::<Events>(&text).inspect_err(|e| eprintln!("spo2: can't read {}: {e}", self.events.display())).ok()
        });
        history.minutes = Arc::new(minutes);
        (history, Recorder::from(events.unwrap_or_default()))
    }

    /// Adds the newest minute. Once an hour the file is written afresh without what is too old.
    pub fn add_minute(&mut self, history: &History) -> io::Result<()> {
        let Some(minute) = history.minutes.last() else { return Ok(()) };
        self.added += 1;
        if self.added >= 60 {
            return self.save_minutes(history);
        }
        let mut file = private().append(true).open(&self.minutes)?;
        file.write_all(&line(minute)?)
    }

    pub fn save_minutes(&mut self, history: &History) -> io::Result<()> {
        self.added = 0;
        let lines = history.minutes.iter().map(line).collect::<io::Result<Vec<_>>>()?;
        replace(&self.minutes, &lines.concat())
    }

    pub fn save_events(&self, recorder: &Recorder) -> io::Result<()> {
        replace(&self.events, &serde_json::to_vec_pretty(&recorder.events())?)
    }

    pub fn delete(&self) -> io::Result<()> {
        for file in [&self.minutes, &self.events] {
            match fs::remove_file(file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
}

fn line(minute: &Minute) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(minute)?;
    line.push(b'\n');
    Ok(line)
}

fn private() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.create(true).mode(0o600);
    options
}

/// Writes the whole file, or on failure leaves the old one.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    private().write(true).truncate(true).open(&part)?.write_all(bytes)?;
    fs::rename(part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_survives_a_restart_and_a_torn_line() {
        let dir = std::env::temp_dir().join(format!("spo2-history-{}", std::process::id()));
        let mut store = Store::new(&dir);
        let start = time_of(1_800_000_000);
        let after = |secs: u64| start + Duration::from_secs(secs);
        let mut s = crate::engine::Engine::new().sample(false);
        (s.cpu_temp, s.memory_pressure, s.system_watts) = (f32::NAN, 1, f32::NAN);

        let (mut history, mut recorder) = store.load(24, start);
        store.save_minutes(&history).unwrap();
        recorder.start();
        for i in 0..90 {
            s.cpu_usage = if i % 2 == 0 { 20.0 } else { 40.0 };
            recorder.add(&s, 2.0);
            if history.add(&s, 2.0, after(i * 2)) {
                store.add_minute(&history).unwrap();
            }
        }
        recorder.stop();
        store.save_events(&recorder).unwrap();
        OpenOptions::new().append(true).open(&store.minutes).unwrap().write_all(b"{\"at\":18000").unwrap();

        let (loaded, recorder) = store.load(24, after(180));
        assert_eq!(loaded.minutes, history.minutes);
        assert_eq!(loaded.minutes.len(), 2);
        assert_eq!((loaded.minutes[0].cpu, loaded.minutes[0].cpu_peak, loaded.minutes[0].watts), (Some(30.0), Some(40.0), None));
        let runs = recorder.record().runs;
        assert_eq!((runs.len(), runs[0].secs, runs[0].cpu_average().round()), (1, 180.0, 30.0));
        assert!(runs[0].energy.is_nan() && runs[0].temp_peak.is_nan());

        // A day later the first minute is too old to show.
        assert_eq!(store.load(24, after(24 * 3600)).0.minutes.len(), 1);
        // Over a week a point stands for seven minutes, and shows the busier of these two.
        let mut minutes = loaded.minutes.to_vec();
        minutes[1].cpu = Some(90.0);
        let shown: Vec<&Minute> = points(&minutes, minutes[1].at, 7 * 24, Series::Cpu).into_iter().flatten().collect();
        assert_eq!(shown, [&minutes[1]]);
        store.delete().unwrap();
        assert!(store.load(24, after(180)).0.minutes.is_empty());
        fs::remove_dir_all(dir).ok();
    }
}
