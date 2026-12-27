//! History by the minute, as sent by the server and plotted on graphs.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer};

use crate::frame::Series;

/// The most points a graph of the history has. Past that, each stands for several minutes.
const POINTS: usize = 24 * 60;

/// One app's average network traffic over a minute, in bytes per second.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AppRate {
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    #[serde(deserialize_with = "or_default")]
    pub down: f32,
    #[serde(deserialize_with = "or_default")]
    pub up: f32,
}

/// Averages over one minute. A reading the Mac doesn't report is left out.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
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
    /// The apps that moved the most over the network, most first.
    #[serde(deserialize_with = "or_default")]
    pub apps: Vec<AppRate>,
}

fn or_default<'de, T: Default + Deserialize<'de>, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

impl Minute {
    pub fn read(&self, series: Series) -> f32 {
        let v = match series {
            Series::Cpu => self.cpu,
            Series::Gpu => self.gpu,
            Series::Memory => self.memory,
            Series::Pressure => self.pressure,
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

/// The start of the minute `at` falls in, in seconds since 1970.
pub fn minute_of(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 60 * 60
}

/// Adds the minute that just ended. If the clock was set back, it replaces what was said before.
pub fn keep_minute(minutes: &mut Arc<Vec<Minute>>, minute: Minute, hours: u32) {
    let list = Arc::make_mut(minutes);
    list.retain(|m| m.at < minute.at && m.at + u64::from(hours) * 3600 > minute.at);
    list.push(minute);
}

pub fn time_of(minute: u64) -> SystemTime { UNIX_EPOCH + Duration::from_secs(minute) }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_over_a_week_keep_the_busiest_minute_in_each_bucket() {
        let end = 1_800_000_060;
        let minutes = vec![
            Minute { at: end - 7 * 24 * 3600 - 60, cpu: Some(99.0), ..Minute::default() },
            Minute { at: end - 60, cpu: Some(30.0), ..Minute::default() },
            Minute { at: end, cpu: Some(90.0), ..Minute::default() },
        ];
        // Over a week a point stands for seven minutes, and shows the busier of the two in range.
        let shown: Vec<&Minute> = points(&minutes, end, 7 * 24, Series::Cpu).into_iter().flatten().collect();
        assert_eq!(shown, [&minutes[2]]);
    }

    #[test]
    fn points_keep_the_highest_pressure_minute_in_each_bucket() {
        let end = 1_800_000_060;
        let minutes = vec![
            Minute { at: end - 120, pressure: Some(42.0), pressure_level: Some(1), ..Minute::default() },
            Minute { at: end - 60, pressure: Some(88.5), pressure_level: Some(4), ..Minute::default() },
            Minute { at: end, pressure: Some(61.0), pressure_level: Some(2), ..Minute::default() },
        ];
        let shown: Vec<&Minute> = points(&minutes, end, 7 * 24, Series::Pressure).into_iter().flatten().collect();
        assert_eq!(shown, [&minutes[1]]);
    }

    #[test]
    fn minute_apps_decode_and_default_when_missing_or_null() {
        let older: Minute = serde_json::from_str(r#"{"at":1800000000,"net_down":1200.0,"unknown":true}"#).unwrap();
        assert!(older.apps.is_empty());
        assert_eq!((older.pressure, older.pressure_level), (None, None));

        let nulled: Minute = serde_json::from_str(r#"{"at":1800000000,"apps":null}"#).unwrap();
        assert!(nulled.apps.is_empty());

        let newer: Minute = serde_json::from_str(
            r#"{"at":1800000000,"pressure":63.5,"pressure_level":2,"apps":[{"name":"Dropbox","down":1200.0,"up":80.0,"extra":1},{"name":"Safari","down":null}]}"#,
        )
        .unwrap();
        assert_eq!((newer.pressure, newer.pressure_level), (Some(63.5), Some(2)));
        assert_eq!(
            newer.apps,
            [
                AppRate { name: "Dropbox".into(), down: 1200.0, up: 80.0 },
                AppRate { name: "Safari".into(), down: 0.0, up: 0.0 },
            ]
        );
    }
}
