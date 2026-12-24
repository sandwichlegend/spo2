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

/// Ongoing incidents in `now` that weren't ongoing in `before`. Returns nothing on the first record
/// after launch, so incidents already under way don't alert.
pub fn began<'a>(before: Option<&Record>, now: &'a Record) -> Vec<&'a Incident> {
    let Some(before) = before else { return Vec::new() };
    now.incidents
        .iter()
        .filter(|i| {
            i.ongoing
                && !before
                    .incidents
                    .iter()
                    .any(|was| was.ongoing && (was.trouble, was.began) == (i.trouble, i.began))
        })
        .collect()
}

fn nan() -> f32 { f32::NAN }

fn unix<'de, D: Deserializer<'de>>(from: D) -> Result<SystemTime, D::Error> {
    u64::deserialize(from).map(|secs| UNIX_EPOCH.checked_add(Duration::from_secs(secs)).unwrap_or(UNIX_EPOCH))
}

/// JSON has no NaN, so a missing reading is written as null.
fn or_nan<'de, D: Deserializer<'de>>(from: D) -> Result<f32, D::Error> {
    Ok(Option::<f32>::deserialize(from)?.unwrap_or(f32::NAN))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> SystemTime { UNIX_EPOCH + Duration::from_secs(secs) }

    fn incident(trouble: Trouble, began: u64, ongoing: bool, culprit: Option<&str>) -> Incident {
        Incident {
            trouble,
            began: at(began),
            secs: 12.0,
            peak: 95.0,
            culprit: culprit.map(str::to_owned),
            ongoing,
        }
    }

    fn record(incidents: Vec<Incident>) -> Record { Record { incidents, ..Record::default() } }

    #[test]
    fn first_record_after_launch_never_notifies() {
        let now = record(vec![incident(Trouble::Cpu, 100, true, Some("clang"))]);
        assert!(began(None, &now).is_empty());
    }

    #[test]
    fn a_new_ongoing_incident_is_reported() {
        let before = record(vec![]);
        let now = record(vec![incident(Trouble::Cpu, 100, true, Some("clang"))]);
        let started = began(Some(&before), &now);
        assert_eq!(started.len(), 1);
        assert_eq!((started[0].trouble, started[0].began, started[0].culprit.as_deref()), (Trouble::Cpu, at(100), Some("clang")));
    }

    #[test]
    fn a_continuing_incident_is_not_reported_again() {
        let before = record(vec![incident(Trouble::Cpu, 100, true, None)]);
        let mut continuing = incident(Trouble::Cpu, 100, true, Some("clang"));
        continuing.secs = 24.0;
        continuing.peak = 99.0;
        let now = record(vec![continuing]);
        assert!(began(Some(&before), &now).is_empty());
    }

    #[test]
    fn an_ending_incident_is_not_reported() {
        let before = record(vec![incident(Trouble::Heat, 100, true, Some("ffmpeg"))]);
        let now = record(vec![incident(Trouble::Heat, 100, false, Some("ffmpeg"))]);
        assert!(began(Some(&before), &now).is_empty());
    }

    #[test]
    fn two_incidents_beginning_at_once_are_both_reported() {
        let before = record(vec![]);
        let now = record(vec![
            incident(Trouble::Cpu, 100, true, Some("clang")),
            incident(Trouble::Heat, 100, true, Some("clang")),
        ]);
        let started = began(Some(&before), &now);
        let kinds: Vec<Trouble> = started.iter().map(|i| i.trouble).collect();
        assert_eq!(kinds, [Trouble::Cpu, Trouble::Heat]);
    }

    #[test]
    fn a_later_incident_of_the_same_kind_is_reported() {
        let before = record(vec![incident(Trouble::Memory, 100, true, Some("Safari"))]);
        let now = record(vec![
            incident(Trouble::Memory, 200, true, Some("Xcode")),
            incident(Trouble::Memory, 100, false, Some("Safari")),
        ]);
        let started = began(Some(&before), &now);
        assert_eq!(started.len(), 1);
        assert_eq!((started[0].trouble, started[0].began, started[0].culprit.as_deref()), (Trouble::Memory, at(200), Some("Xcode")));
    }
}
