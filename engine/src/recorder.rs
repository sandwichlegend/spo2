//! What happened: trouble noticed on its own, and stretches the user chose to measure.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::snapshot::{Snapshot, Task};
use crate::words;

const KEPT: usize = 30;
/// How long a reading must stay high to count, and stay calm to be over.
const SETTLE_SECS: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Trouble {
    Cpu,
    Heat,
    Memory,
}

impl Trouble {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU high",
            Self::Heat => "hot",
            Self::Memory => "memory short",
        }
    }

    pub fn peak_words(self, v: Option<f32>) -> String {
        let v = v.unwrap_or(f32::NAN);
        if self == Self::Heat { words::degrees(v) } else { words::percent(v) }
    }

    fn reading(self, s: &Snapshot) -> f32 {
        match self {
            Self::Cpu => s.cpu_usage,
            Self::Heat => s.cpu_temp,
            Self::Memory => s.memory_percent(),
        }
    }

    /// Starting takes more than staying, so a reading near the line makes one incident, not many.
    fn high(self, s: &Snapshot, already: bool) -> bool {
        match self {
            Self::Cpu => s.cpu_usage >= if already { 65.0 } else { 80.0 },
            Self::Heat => s.cpu_temp >= if already { 85.0 } else { 90.0 },
            Self::Memory => s.memory_pressure >= 2,
        }
    }
}

/// How much each process used over a stretch, by name. Sorted, so equal tallies are equal JSON.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tally(BTreeMap<String, f32>);

impl Tally {
    fn add(&mut self, tasks: &[Task], amount: impl Fn(&Task) -> f32) {
        for t in tasks {
            match self.0.get_mut(&t.name) {
                Some(sum) => *sum += amount(t),
                None => drop(self.0.insert(t.name.clone(), amount(t))),
            }
        }
    }

    pub fn add_cpu(&mut self, s: &Snapshot, secs: f32) { self.add(&s.top_cpu, |t| t.cpu * secs); }
    fn add_memory(&mut self, s: &Snapshot) { self.add(&s.top_memory, |t| t.memory as f32); }

    pub fn top(&self) -> Option<String> {
        self.0.iter().max_by(|a, b| a.1.total_cmp(b.1)).map(|(name, _)| name.clone())
    }

    fn keep_winner(&mut self) {
        let winner = self.top();
        self.0.retain(|name, _| Some(name) == winner.as_ref());
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Incident {
    pub trouble: Trouble,
    pub began: u64,
    #[serde(default)]
    pub secs: f32,
    pub peak: Option<f32>,
    pub culprit: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WireIncident {
    #[serde(flatten)]
    pub incident: Incident,
    pub ongoing: bool,
}

/// Totals over a stretch of time.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Run {
    pub number: u32,
    pub began: u64,
    #[serde(default)]
    pub secs: f32,
    pub cpu_peak: Option<f32>,
    pub temp_peak: Option<f32>,
    /// Watt-hours. Missing when the computer doesn't report its power.
    pub energy: Option<f32>,
    /// Bytes, like the three after it.
    #[serde(default)]
    pub down: f64,
    #[serde(default)]
    pub up: f64,
    #[serde(default)]
    pub read: f64,
    #[serde(default)]
    pub written: f64,
    #[serde(default)]
    pub cpu_secs: f32,
    #[serde(default)]
    pub tally: Tally,
}

impl Run {
    fn add(&mut self, s: &Snapshot, secs: f32) {
        let known = |v: f32| if v.is_finite() { v } else { 0.0 };
        self.secs += secs;
        self.cpu_secs += known(s.cpu_usage) * secs;
        self.cpu_peak = highest(self.cpu_peak, s.cpu_usage);
        self.temp_peak = highest(self.temp_peak, s.cpu_temp);
        self.energy = self.energy.filter(|_| s.system_watts.is_finite()).map(|e| e + s.system_watts * secs / 3600.0);
        self.down += f64::from(known(s.net_down) * secs);
        self.up += f64::from(known(s.net_up) * secs);
        self.read += f64::from(known(s.disk_read) * secs);
        self.written += f64::from(known(s.disk_write) * secs);
        self.tally.add_cpu(s, secs);
    }

    pub fn cpu_average(&self) -> f32 { self.cpu_secs / self.secs }
}

fn highest(so_far: Option<f32>, v: f32) -> Option<f32> {
    if v.is_finite() { Some(so_far.map_or(v, |old| old.max(v))) } else { so_far }
}

struct Watch {
    trouble: Trouble,
    began: Option<u64>,
    high_secs: f32,
    calm_secs: f32,
    peak: f32,
    tally: Tally,
}

impl Watch {
    fn new(trouble: Trouble) -> Self {
        Self { trouble, began: None, high_secs: 0.0, calm_secs: 0.0, peak: 0.0, tally: Tally::default() }
    }

    /// What it saw, once that has lasted long enough to count.
    fn incident(&self) -> Option<Incident> {
        let began = self.began.filter(|_| self.high_secs >= SETTLE_SECS)?;
        let peak = Some(self.peak).filter(|p| p.is_finite());
        Some(Incident { trouble: self.trouble, began, secs: self.high_secs, peak, culprit: self.tally.top() })
    }

    /// Takes in a sample, and gives back an incident it ended.
    fn add(&mut self, s: &Snapshot, secs: f32, now: u64) -> Option<Incident> {
        if self.trouble.high(s, self.began.is_some()) {
            self.began.get_or_insert(now);
            // A dip that didn't last was part of it.
            self.high_secs += secs + std::mem::take(&mut self.calm_secs);
            self.peak = self.peak.max(self.trouble.reading(s));
            if self.trouble == Trouble::Memory { self.tally.add_memory(s) } else { self.tally.add_cpu(s, secs) }
            return None;
        }
        self.began?;
        self.calm_secs += secs;
        // Too short to matter ends at once; a real one gets time to come back.
        if self.calm_secs < SETTLE_SECS && self.high_secs >= SETTLE_SECS {
            return None;
        }
        std::mem::replace(self, Self::new(self.trouble)).incident()
    }
}

/// What `events.json` holds, newest first.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Events {
    pub incidents: Vec<Incident>,
    pub runs: Vec<Run>,
}

/// What a client is told.
pub struct Record<'a> {
    pub incidents: Vec<WireIncident>,
    pub run: Option<&'a Run>,
    pub runs: &'a [Run],
}

pub struct Recorder {
    watches: [Watch; 3],
    run: Option<Run>,
    pub events: Events,
    started: u32,
}

impl Recorder {
    pub fn new(events: Events) -> Self {
        Self {
            watches: [Trouble::Cpu, Trouble::Heat, Trouble::Memory].map(Watch::new),
            run: None,
            started: events.runs.iter().map(|r| r.number).max().unwrap_or(0),
            events,
        }
    }

    /// Whether each sample should rank processes, so blame lands on the right one.
    pub fn curious(&self) -> bool { self.run.is_some() || self.watches.iter().any(|w| w.began.is_some()) }

    /// Takes in a sample covering the last `secs` seconds. True when that ended an incident.
    pub fn add(&mut self, s: &Snapshot, secs: f32, now: u64) -> bool {
        if let Some(run) = &mut self.run {
            run.add(s, secs);
        }
        let mut ended = false;
        for incident in self.watches.iter_mut().filter_map(|w| w.add(s, secs, now)) {
            keep_newest(&mut self.events.incidents, incident);
            ended = true;
        }
        ended
    }

    pub fn start(&mut self, now: u64) {
        self.started += 1;
        self.run = Some(Run { number: self.started, began: now, energy: Some(0.0), ..Run::default() });
    }

    pub fn stop(&mut self) {
        if let Some(mut run) = self.run.take().filter(|r| r.secs > 0.0) {
            run.tally.keep_winner();
            keep_newest(&mut self.events.runs, run);
        }
    }

    pub fn record(&self) -> Record<'_> {
        let ongoing = self.watches.iter().filter_map(Watch::incident).map(|incident| WireIncident { incident, ongoing: true });
        let past = self.events.incidents.iter().map(|i| WireIncident { incident: i.clone(), ongoing: false });
        Record { incidents: ongoing.chain(past).collect(), run: self.run.as_ref(), runs: &self.events.runs }
    }
}

fn keep_newest<T>(list: &mut Vec<T>, item: T) {
    list.insert(0, item);
    list.truncate(KEPT);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(cpu: f32) -> Snapshot {
        Snapshot { cpu_usage: cpu, cpu_temp: 50.0, memory_pressure: 1, system_watts: 36.0, ..Snapshot::default() }
    }

    #[test]
    fn a_long_spike_is_one_incident_and_a_blip_is_none() {
        let mut rec = Recorder::new(Events::default());
        let mut feed = |cpu, count| {
            for _ in 0..count {
                rec.add(&sample(cpu), 2.0, 1_800_000_000);
            }
            rec.record().incidents
        };
        feed(95.0, 2);
        assert!(feed(10.0, 10).is_empty());
        assert!(feed(95.0, 6)[0].ongoing);
        // A short dip doesn't split it.
        feed(10.0, 2);
        feed(90.0, 4);
        let seen = feed(10.0, 10);
        assert_eq!(seen.len(), 1);
        assert_eq!((seen[0].incident.secs, seen[0].incident.peak, seen[0].ongoing), (24.0, Some(95.0), false));
    }

    #[test]
    fn a_run_adds_up_and_keeps_only_its_busiest_process() {
        let mut rec = Recorder::new(Events::default());
        rec.start(1_800_000_000);
        let task = |pid: i32, cpu| Task {
            pid,
            cpu,
            gpu: f32::NAN,
            memory: 0,
            disk_read: f32::NAN,
            disk_write: f32::NAN,
            net_down: f32::NAN,
            net_up: f32::NAN,
            name: format!("pid {pid}"),
        };
        for cpu in [20.0, 60.0] {
            let s = Snapshot { top_cpu: vec![task(1, 100.0), task(2, 10.0)], ..sample(cpu) };
            for _ in 0..50 {
                rec.add(&s, 2.0, 1_800_000_000);
            }
        }
        rec.stop();
        let runs = rec.record().runs;
        assert_eq!((runs.len(), runs[0].secs, runs[0].cpu_peak), (1, 200.0, Some(60.0)));
        assert!((runs[0].cpu_average() - 40.0).abs() < 0.01);
        assert!((runs[0].energy.unwrap() - 2.0).abs() < 0.01);
        assert_eq!((runs[0].tally.0.len(), runs[0].tally.top().as_deref()), (1, Some("pid 1")));
    }

    #[test]
    fn saved_events_leave_out_ongoing_and_the_wire_has_it() {
        let events: Events = serde_json::from_str(
            r#"{"incidents":[{"trouble":"heat","began":100,"secs":12.5,"peak":null,"extra":true}],
                "runs":[{"number":4,"began":100,"energy":null,"tally":{"cc":4.5}}]}"#,
        )
        .unwrap();
        assert!(events.incidents[0].peak.is_none() && events.runs[0].energy.is_none());
        assert!(!serde_json::to_string(&events).unwrap().contains("ongoing"));
        let mut rec = Recorder::new(events);
        let line = crate::message::ServerMessage::record(&rec.record()).line();
        assert!(line.contains(r#""trouble":"heat","began":100,"secs":12.5,"peak":null,"culprit":null,"ongoing":false"#));
        // Numbers go on from the highest one saved.
        rec.start(200);
        assert_eq!(rec.record().run.unwrap().number, 5);
    }
}
