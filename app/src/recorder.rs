//! What happened: trouble noticed on its own, and stretches the user chose to measure.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    Cpu,
    Heat,
    Memory,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Incident {
    pub trouble: Trouble,
    #[serde(deserialize_with = "unix")]
    pub began: SystemTime,
    #[serde(default)]
    pub secs: f32,
    /// The highest reading, in the unit of `Trouble::peak`.
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub peak: f32,
    /// The process that used the most while it lasted, if any could be ranked.
    #[serde(default)]
    pub culprit: Option<String>,
    #[serde(default)]
    pub ongoing: bool,
}

/// Totals over a stretch of time.
#[derive(Clone, Debug, Deserialize)]
pub struct Run {
    pub number: u32,
    #[serde(deserialize_with = "unix")]
    pub began: SystemTime,
    #[serde(default)]
    pub secs: f32,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub cpu_peak: f32,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub temp_peak: f32,
    /// Watt-hours. NaN when the Mac doesn't report its power.
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub energy: f32,
    /// Bytes.
    #[serde(default)]
    pub down: f64,
    #[serde(default)]
    pub up: f64,
    #[serde(default)]
    pub read: f64,
    #[serde(default)]
    pub written: f64,
    #[serde(default)]
    pub(crate) cpu_secs: f32,
    #[serde(default)]
    pub(crate) tally: HashMap<String, f32>,
}

/// What the recorder knows at one moment, newest first.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Record {
    pub incidents: Vec<Incident>,
    pub run: Option<Run>,
    pub runs: Vec<Run>,
}

impl Run {
    pub fn cpu_average(&self) -> f32 { self.cpu_secs / self.secs }

    /// The process that used the most CPU.
    pub fn busiest(&self) -> Option<String> {
        self.tally.iter().max_by(|a, b| a.1.total_cmp(b.1)).map(|(name, _)| name.clone())
    }
}

fn nan() -> f32 { f32::NAN }

fn unix<'de, D: Deserializer<'de>>(from: D) -> Result<SystemTime, D::Error> {
    u64::deserialize(from).map(|secs| UNIX_EPOCH.checked_add(Duration::from_secs(secs)).unwrap_or(UNIX_EPOCH))
}

/// JSON has no NaN, so a missing reading is written as null.
fn or_nan<'de, D: Deserializer<'de>>(from: D) -> Result<f32, D::Error> {
    Ok(Option::<f32>::deserialize(from)?.unwrap_or(f32::NAN))
}
