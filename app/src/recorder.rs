//! What happened: trouble noticed on its own, and stretches the user chose to measure.

use std::collections::{HashMap, VecDeque};
use std::time::SystemTime;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::engine::{Snapshot, Task, known};

/// Incidents and runs kept, newest first.
const KEPT: usize = 30;
/// How long a reading must stay high to count, and stay calm to be over.
const SETTLE_SECS: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    Cpu,
    Heat,
    Memory,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Incident {
    pub trouble: Trouble,
    #[serde(with = "unix")]
    pub began: SystemTime,
    pub secs: f32,
    /// The highest reading, in the unit of `Trouble::reading`.
    #[serde(deserialize_with = "or_nan")]
    pub peak: f32,
    /// The process that used the most while it lasted, if any could be ranked.
    pub culprit: Option<String>,
    #[serde(skip)]
    pub ongoing: bool,
}

/// Totals over a stretch of time.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    pub number: u32,
    #[serde(with = "unix")]
    pub began: SystemTime,
    pub secs: f32,
    #[serde(deserialize_with = "or_nan")]
    pub cpu_peak: f32,
    #[serde(deserialize_with = "or_nan")]
    pub temp_peak: f32,
    /// Watt-hours. NaN when the Mac doesn't report its power.
    #[serde(deserialize_with = "or_nan")]
    pub energy: f32,
    /// Bytes.
    pub down: f64,
    pub up: f64,
    pub read: f64,
    pub written: f64,
    cpu_secs: f32,
    tally: Tally,
}

/// How much of something each process used, by name.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Tally(HashMap<String, f32>);

/// Times as whole seconds since 1970.
mod unix {
    use super::*;

    pub fn serialize<S: Serializer>(at: &SystemTime, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_u64(at.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<SystemTime, D::Error> {
        // Through 32 bits, which no sum can overflow.
        u32::deserialize(from).map(|secs| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs.into()))
    }
}

/// JSON has no NaN, so a missing reading is written as null.
fn or_nan<'de, D: Deserializer<'de>>(from: D) -> Result<f32, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or(f32::NAN))
}

impl Tally {
    pub fn add(&mut self, tasks: &[Task], weight: impl Fn(&Task) -> f32) {
        for task in tasks {
            *self.0.entry(task.name()).or_default() += weight(task);
        }
    }

    pub fn top(&self) -> Option<String> {
        self.0.iter().max_by(|a, b| a.1.total_cmp(b.1)).map(|(name, _)| name.clone())
    }
}

impl Trouble {
    const ALL: [Trouble; 3] = [Trouble::Cpu, Trouble::Heat, Trouble::Memory];

    pub fn name(self) -> &'static str {
        match self {
            Trouble::Cpu => "CPU high",
            Trouble::Heat => "hot",
            Trouble::Memory => "memory short",
        }
    }

    fn reading(self, s: &Snapshot) -> f32 {
        match self {
            Trouble::Cpu => s.cpu_usage,
            Trouble::Heat => s.cpu_temp,
            Trouble::Memory => crate::frame::memory_percent(s),
        }
    }

    /// Starting takes more than staying, so a reading near the line makes one incident, not many.
    fn high(self, s: &Snapshot, already: bool) -> bool {
        match self {
            Trouble::Cpu => s.cpu_usage >= if already { 65.0 } else { 80.0 },
            Trouble::Heat => s.cpu_temp >= if already { 85.0 } else { 90.0 },
            // macOS itself says when memory is short: 2 is a warning, 4 is critical.
            Trouble::Memory => s.memory_pressure >= 2,
        }
    }
}

#[derive(Clone, Default)]
struct Watch {
    began: Option<SystemTime>,
    high_secs: f32,
    calm_secs: f32,
    peak: f32,
    tally: Tally,
}

impl Watch {
    fn incident(&self, trouble: Trouble) -> Option<Incident> {
        let began = self.began.filter(|_| self.high_secs >= SETTLE_SECS)?;
        let (secs, peak, culprit) = (self.high_secs, self.peak, self.tally.top());
        Some(Incident { trouble, began, secs, peak, culprit, ongoing: true })
    }
}

#[derive(Default)]
pub struct Recorder {
    watches: [Watch; Trouble::ALL.len()],
    past: VecDeque<Incident>,
    run: Option<Run>,
    runs: VecDeque<Run>,
    started: u32,
}

/// What the recorder knows at one moment, newest first.
#[derive(Clone, Default)]
pub struct Record {
    pub incidents: Vec<Incident>,
    pub run: Option<Run>,
    pub runs: Vec<Run>,
}

/// What is worth keeping past a restart, newest first.
#[derive(Default, Serialize, Deserialize)]
pub struct Events {
    incidents: VecDeque<Incident>,
    runs: VecDeque<Run>,
}

impl From<Events> for Recorder {
    fn from(Events { incidents, runs }: Events) -> Self {
        let started = runs.iter().map(|r| r.number).max().unwrap_or(0);
        Self { past: incidents, runs, started, ..Self::default() }
    }
}

impl Recorder {
    /// Everything that is over.
    pub fn events(&self) -> Events { Events { incidents: self.past.clone(), runs: self.runs.clone() } }

    /// Whether each sample should rank processes, so blame lands on the right one.
    pub fn curious(&self) -> bool {
        self.run.is_some() || self.watches.iter().any(|w| w.began.is_some())
    }

    /// Takes in a sample that covers the last `secs` seconds. True when that ended an incident.
    pub fn add(&mut self, s: &Snapshot, secs: f32) -> bool {
        let mut ended = false;
        if let Some(run) = &mut self.run {
            run.add(s, secs);
        }
        for (trouble, watch) in Trouble::ALL.into_iter().zip(&mut self.watches) {
            if trouble.high(s, watch.began.is_some()) {
                watch.began.get_or_insert_with(SystemTime::now);
                // A dip that didn't last was part of it.
                watch.high_secs += secs + std::mem::take(&mut watch.calm_secs);
                watch.peak = watch.peak.max(trouble.reading(s));
                match trouble {
                    Trouble::Memory => watch.tally.add(s.top_memory(), |t| t.memory as f32),
                    _ => watch.tally.add(s.top_cpu(), |t| t.cpu * secs),
                }
            } else if watch.began.is_some() {
                watch.calm_secs += secs;
                // Too short to matter ends at once; a real one gets time to come back.
                if (watch.calm_secs >= SETTLE_SECS || watch.high_secs < SETTLE_SECS)
                    && let Some(incident) = std::mem::take(watch).incident(trouble)
                {
                    keep(&mut self.past, Incident { ongoing: false, ..incident });
                    ended = true;
                }
            }
        }
        ended
    }

    pub fn start(&mut self) {
        self.started += 1;
        self.run = Some(Run {
            number: self.started, began: SystemTime::now(), secs: 0.0, cpu_peak: f32::NAN, temp_peak: f32::NAN,
            energy: 0.0, down: 0.0, up: 0.0, read: 0.0, written: 0.0, cpu_secs: 0.0, tally: Tally::default(),
        });
    }

    pub fn stop(&mut self) {
        if let Some(mut run) = self.run.take().filter(|r| r.secs > 0.0) {
            // Only the winner is ever shown, and a long run can meet hundreds of processes.
            let top = run.tally.top();
            run.tally.0.retain(|name, _| Some(name) == top.as_ref());
            keep(&mut self.runs, run);
        }
    }

    pub fn record(&self) -> Record {
        let ongoing = Trouble::ALL.into_iter().zip(&self.watches).filter_map(|(t, w)| w.incident(t));
        Record {
            incidents: ongoing.chain(self.past.iter().cloned()).collect(),
            run: self.run.clone(),
            runs: self.runs.iter().cloned().collect(),
        }
    }
}

fn keep<T>(list: &mut VecDeque<T>, new: T) {
    list.push_front(new);
    list.truncate(KEPT);
}

impl Run {
    fn add(&mut self, s: &Snapshot, secs: f32) {
        let bytes = |rate: f32| f64::from(known(rate).unwrap_or(0.0) * secs);
        self.secs += secs;
        self.cpu_secs += known(s.cpu_usage).unwrap_or(0.0) * secs;
        // `max` ignores a NaN on either side.
        self.cpu_peak = self.cpu_peak.max(s.cpu_usage);
        self.temp_peak = self.temp_peak.max(s.cpu_temp);
        self.energy += s.system_watts * secs / 3600.0;
        self.down += bytes(s.net_down);
        self.up += bytes(s.net_up);
        self.read += bytes(s.disk_read);
        self.written += bytes(s.disk_write);
        self.tally.add(s.top_cpu(), |t| t.cpu * secs);
    }

    pub fn cpu_average(&self) -> f32 { self.cpu_secs / self.secs }

    /// The process that used the most CPU.
    pub fn busiest(&self) -> Option<String> { self.tally.top() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(recorder: &mut Recorder, cpu: f32, samples: usize) {
        let mut s = crate::engine::Engine::new().sample(false);
        (s.cpu_usage, s.cpu_temp, s.memory_pressure, s.system_watts) = (cpu, 50.0, 1, 36.0);
        for _ in 0..samples {
            recorder.add(&s, 2.0);
        }
    }

    #[test]
    fn a_long_spike_is_one_incident_and_a_blip_is_none() {
        let mut recorder = Recorder::default();
        feed(&mut recorder, 95.0, 2);
        feed(&mut recorder, 10.0, 10);
        assert!(recorder.record().incidents.is_empty());

        feed(&mut recorder, 95.0, 6);
        assert!(recorder.record().incidents[0].ongoing);
        // A short dip doesn't split it.
        feed(&mut recorder, 10.0, 2);
        feed(&mut recorder, 90.0, 4);
        feed(&mut recorder, 10.0, 10);
        let incidents = recorder.record().incidents;
        assert_eq!(incidents.len(), 1);
        assert_eq!((incidents[0].secs, incidents[0].peak, incidents[0].ongoing), (24.0, 95.0, false));
    }

    #[test]
    fn a_run_adds_up_energy_and_averages() {
        let mut recorder = Recorder::default();
        recorder.start();
        feed(&mut recorder, 20.0, 50);
        feed(&mut recorder, 60.0, 50);
        recorder.stop();
        let runs = recorder.record().runs;
        assert_eq!((runs.len(), runs[0].secs, runs[0].cpu_peak), (1, 200.0, 60.0));
        assert!((runs[0].cpu_average() - 40.0).abs() < 0.01 && (runs[0].energy - 2.0).abs() < 0.01);
    }
}
