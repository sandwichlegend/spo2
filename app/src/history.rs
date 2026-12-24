//! History by the minute, as sent by the server and plotted on graphs.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::frame::Series;

/// The most points a graph of the history has. Past that, each stands for several minutes.
const POINTS: usize = 24 * 60;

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

/// The start of the minute `at` falls in, in seconds since 1970.
pub fn minute_of(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 60 * 60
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
}
