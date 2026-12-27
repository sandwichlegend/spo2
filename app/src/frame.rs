//! One moment as every surface sees it: the latest sample, recent history and the wording of values.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::config::Metric;
use crate::connections::Connection;
use crate::engine::{Snapshot, known};
use crate::history::Minute;
use crate::recorder::Record;

/// Samples kept.
pub const HISTORY: usize = 120;

/// The samples a server took before a client came, as many as are kept.
pub fn recent(samples: Vec<Snapshot>) -> VecDeque<Arc<Snapshot>> {
    let extra = samples.len().saturating_sub(HISTORY);
    samples.into_iter().skip(extra).map(Arc::new).collect()
}

/// What every surface draws from: the recent samples, and what the recorder made of them.
pub struct Frame {
    /// Oldest first, never empty.
    past: VecDeque<Arc<Snapshot>>,
    pub record: Record,
    /// The last day by the minute, oldest first.
    pub day: Arc<Vec<Minute>>,
    /// Hourly per-app connections, once the server has answered a request for them.
    pub connections: Option<Arc<Vec<Connection>>>,
}

impl Frame {
    pub fn new(
        past: VecDeque<Arc<Snapshot>>,
        record: Record,
        day: Arc<Vec<Minute>>,
        connections: Option<Arc<Vec<Connection>>>,
    ) -> Self {
        assert!(!past.is_empty(), "a frame needs a sample");
        Self { past, record, day, connections }
    }

    pub fn now(&self) -> &Snapshot { self.back(0) }

    /// How many samples there are.
    pub fn samples(&self) -> usize { self.past.len() }

    /// The sample taken `back` samples ago, or the oldest there is.
    pub fn back(&self, back: usize) -> &Snapshot { &self.past[self.past.len().saturating_sub(back + 1)] }

    /// The shared handle to the sample taken `back` samples ago, or the oldest there is.
    pub fn back_arc(&self, back: usize) -> Arc<Snapshot> {
        self.past[self.past.len().saturating_sub(back + 1)].clone()
    }

    /// How many samples back `sample` is in this frame, by pointer identity.
    pub fn position(&self, sample: &Arc<Snapshot>) -> Option<usize> {
        self.past.iter().rev().position(|s| Arc::ptr_eq(s, sample))
    }

    /// The newest `count` readings, oldest first. A gap is NaN.
    pub fn line(&self, series: Series, count: usize) -> Vec<f32> {
        self.past.iter().skip(self.past.len().saturating_sub(count)).map(|s| series.read(s)).collect()
    }

    /// The newest `count` memory pressure levels, oldest first.
    pub fn pressure_levels(&self, count: usize) -> Vec<u32> {
        self.past.iter().skip(self.past.len().saturating_sub(count)).map(|s| s.memory_pressure).collect()
    }

    /// Whether any live sample has a numeric memory pressure reading.
    pub fn has_pressure_percent(&self) -> bool {
        self.past.iter().any(|s| known(s.memory_pressure_percent).is_some())
    }

    /// Whether `metric` needed attention within the last few samples.
    pub fn matters(&self, metric: Metric) -> bool {
        // A few samples' grace, or an item near its limit would blink.
        self.past.iter().rev().take(5).any(|s| metric.matters(s))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Series {
    Cpu,
    Gpu,
    Memory,
    Pressure,
    Clock,
    Temperature,
    Power,
    NetDown,
    NetUp,
    DiskRead,
    DiskWrite,
}

/// The range a graph of `series` covers: its usual one, stretched to fit the readings shown.
pub fn scale(series: &[Series], shown: impl Iterator<Item = f32>) -> (f32, f32) {
    let (low, least) = series.first().map_or((0.0, 1.0), |s| s.range());
    (low, shown.filter(|v| v.is_finite()).fold(least, f32::max))
}

impl Series {
    pub fn read(self, s: &Snapshot) -> f32 {
        match self {
            Series::Cpu => s.cpu_usage,
            Series::Gpu => s.gpu_usage,
            Series::Memory => memory_percent(s),
            Series::Pressure => s.memory_pressure_percent,
            Series::Clock => s.cpu_mhz().unwrap_or(f32::NAN),
            Series::Temperature => s.cpu_temp,
            Series::Power => s.system_watts,
            Series::NetDown => s.net_down,
            Series::NetUp => s.net_up,
            Series::DiskRead => s.disk_read,
            Series::DiskWrite => s.disk_write,
        }
    }

    /// The bottom of the scale and the least its top may be, so idle noise stays small.
    fn range(self) -> (f32, f32) {
        match self {
            Series::Cpu | Series::Gpu | Series::Memory | Series::Pressure => (0.0, 100.0),
            Series::Clock => (0.0, 4000.0),
            Series::Temperature => (20.0, 100.0),
            Series::Power => (0.0, 20.0),
            Series::NetDown | Series::NetUp => (0.0, 100_000.0),
            Series::DiskRead | Series::DiskWrite => (0.0, 1_000_000.0),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Series::Cpu => "CPU",
            Series::Gpu => "GPU",
            Series::Memory => "Memory",
            Series::Pressure => "Pressure",
            Series::Clock => "Clock",
            Series::Temperature => "Temperature",
            Series::Power => "Power",
            Series::NetDown => "Download",
            Series::NetUp => "Upload",
            Series::DiskRead => "Disk read",
            Series::DiskWrite => "Disk write",
        }
    }

    pub fn words(self, v: f32) -> String {
        match self {
            Series::Cpu | Series::Gpu | Series::Memory | Series::Pressure => percent(v),
            Series::Clock => ghz(v),
            Series::Temperature => degrees(v),
            Series::Power => watts(v),
            Series::NetDown | Series::NetUp | Series::DiskRead | Series::DiskWrite => per_second(v),
        }
    }
}

impl Metric {
    /// What a graph of this metric plots, on one shared scale.
    pub fn series(self) -> &'static [Series] {
        match self {
            Metric::Cpu => &[Series::Cpu],
            Metric::Gpu => &[Series::Gpu],
            Metric::Memory => &[Series::Memory],
            Metric::Pressure => &[Series::Pressure],
            Metric::Clock => &[Series::Clock],
            Metric::Temperature => &[Series::Temperature],
            Metric::Power => &[Series::Power],
            Metric::Network => &[Series::NetDown, Series::NetUp],
            Metric::Disk => &[Series::DiskRead, Series::DiskWrite],
            Metric::Fan | Metric::Battery => &[],
        }
    }

    /// Whether this Mac has the thing at all.
    pub fn present(self, s: &Snapshot) -> bool {
        match self {
            Metric::Battery => s.battery_present != 0,
            Metric::Fan => !s.fans().is_empty(),
            Metric::Pressure => known(s.memory_pressure_percent).is_some(),
            _ => true,
        }
    }

    /// The reading in words, and the widest it gets, which fixes its width in the menu bar.
    pub fn value(self, s: &Snapshot) -> (String, &'static str) {
        match self {
            Metric::Cpu => (percent(s.cpu_usage), "100%"),
            Metric::Gpu => (percent(s.gpu_usage), "100%"),
            Metric::Memory => (percent(memory_percent(s)), "100%"),
            Metric::Pressure => (percent(s.memory_pressure_percent), "100%"),
            Metric::Clock => (ghz(s.cpu_mhz().unwrap_or(f32::NAN)), "4.4 GHz"),
            Metric::Temperature => (degrees(s.cpu_temp), "100°"),
            Metric::Power => (watts(s.system_watts), "100 W"),
            Metric::Fan => (rpm(s.fans().iter().copied().reduce(f32::max).unwrap_or(f32::NAN)), "8888 rpm"),
            Metric::Battery => (percent(s.battery_percent), "100%"),
            Metric::Network => (format!("↓{} ↑{}", rate(s.net_down), rate(s.net_up)), "↓888 MB ↑888 MB"),
            Metric::Disk => (format!("R {} W {}", rate(s.disk_read), rate(s.disk_write)), "R 888 MB W 888 MB"),
        }
    }

    /// How full a bar or ring of this metric is, from 0 to 1.
    pub fn fraction(self, s: &Snapshot) -> f32 {
        let percent = match self {
            Metric::Cpu => s.cpu_usage,
            Metric::Gpu => s.gpu_usage,
            Metric::Memory => memory_percent(s),
            Metric::Pressure => s.memory_pressure_percent,
            Metric::Battery => s.battery_percent,
            // The same span its graph covers.
            Metric::Temperature => (s.cpu_temp - 20.0) / 80.0 * 100.0,
            _ => 0.0,
        };
        known(percent).unwrap_or(0.0).clamp(0.0, 100.0) / 100.0
    }

    /// When a quiet item shows itself, in words. A clock is never news.
    pub fn quiet_until(self) -> Option<&'static str> {
        Some(match self {
            Metric::Cpu | Metric::Gpu => "over 60%",
            Metric::Memory | Metric::Pressure => "macOS runs short",
            Metric::Temperature => "over 80°",
            Metric::Power => "over 40 W",
            Metric::Fan => "over 2500 rpm",
            Metric::Network => "over 1 MB/s",
            Metric::Disk => "over 50 MB/s",
            Metric::Battery => "under 20%",
            Metric::Clock => return None,
        })
    }

    fn matters(self, s: &Snapshot) -> bool {
        match self {
            Metric::Cpu => s.cpu_usage > 60.0,
            Metric::Gpu => s.gpu_usage > 60.0,
            Metric::Memory | Metric::Pressure => s.memory_pressure >= 2,
            Metric::Temperature => s.cpu_temp > 80.0,
            Metric::Power => s.system_watts > 40.0,
            Metric::Fan => s.fans().iter().any(|&v| v > 2500.0),
            Metric::Network => s.net_down.max(s.net_up) > 1e6,
            Metric::Disk => s.disk_read.max(s.disk_write) > 50e6,
            Metric::Battery => s.battery_percent < 20.0,
            Metric::Clock => true,
        }
    }
}

pub fn memory_percent(s: &Snapshot) -> f32 {
    if s.memory_total == 0 { f32::NAN } else { s.memory_used as f32 / s.memory_total as f32 * 100.0 }
}

const MISSING: &str = "–";

fn or_missing(v: f32, words: impl FnOnce(f32) -> String) -> String {
    known(v).map_or_else(|| MISSING.to_owned(), words)
}

pub fn percent(v: f32) -> String { or_missing(v, |v| format!("{v:.0}%")) }
pub fn degrees(v: f32) -> String { or_missing(v, |v| format!("{v:.0}°")) }
pub fn rpm(v: f32) -> String { or_missing(v, |v| format!("{v:.0} rpm")) }
pub fn ghz(mhz: f32) -> String { or_missing(mhz, |v| format!("{:.1} GHz", v / 1000.0)) }
pub fn watts(v: f32) -> String { or_missing(v, |v| if v > 0.0 && v < 9.95 { format!("{v:.1} W") } else { format!("{v:.0} W") }) }

/// Bytes per second, without the "per second". Decimal units, as in Activity Monitor.
pub fn rate(v: f32) -> String {
    or_missing(v, |v| scaled(f64::from(v), 1000.0, &["KB", "MB", "GB"]))
}

/// Bytes per second, with "/s".
pub fn per_second(v: f32) -> String {
    or_missing(v, |v| scaled(f64::from(v), 1000.0, &["KB", "MB", "GB"]) + "/s")
}

/// Memory, in the 1024-based units macOS uses for it.
pub fn memory(bytes: u64) -> String { scaled(bytes as f64, 1024.0, &["KB", "MB", "GB", "TB"]) }

/// Storage, in the decimal units macOS uses for it.
pub fn storage(bytes: u64) -> String { scaled(bytes as f64, 1000.0, &["KB", "MB", "GB", "TB"]) }

fn scaled(bytes: f64, step: f64, units: &[&str]) -> String {
    let mut v = bytes / step;
    let mut unit = 0;
    // 999.5 would print as 1000.
    while v >= 999.5 && unit + 1 < units.len() {
        v /= step;
        unit += 1;
    }
    if unit > 0 && v < 9.95 { format!("{v:.1} {}", units[unit]) } else { format!("{v:.0} {}", units[unit]) }
}

/// A length of time with its seconds.
pub fn duration(secs: f32) -> String {
    let secs = secs.round() as u64;
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s:02}s"),
        (h, m, _) => format!("{h}h {m:02}m"),
    }
}

/// A length of history: "24 hours", or "3 days".
pub fn hours(count: u32) -> String {
    match count {
        1 => "1 hour".into(),
        n if n > 24 && n % 24 == 0 => format!("{} days", n / 24),
        n => format!("{n} hours"),
    }
}

pub fn energy(watt_hours: f32) -> String {
    or_missing(watt_hours, |v| if v < 9.95 { format!("{v:.2} Wh") } else { format!("{v:.0} Wh") })
}

pub fn uptime(secs: u64) -> String {
    let (days, hours, minutes) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    let some = |n: u64, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    match (days, hours) {
        (0, 0) => some(minutes, "minute"),
        (0, _) => format!("{}, {minutes} min", some(hours, "hour")),
        _ => format!("{}, {}", some(days, "day"), some(hours, "hour")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_change_unit_before_they_print_four_digits() {
        assert_eq!(rate(999_400.0), "999 KB");
        assert_eq!(rate(999_600.0), "1.0 MB");
        assert_eq!(rate(0.0), "0 KB");
        assert_eq!(memory(32 << 30), "32 GB");
        assert_eq!(memory(1 << 30), "1.0 GB");
    }

    #[test]
    fn a_missing_reading_is_never_a_zero() {
        assert_eq!(percent(f32::NAN), MISSING);
        assert_eq!(rate(f32::NAN), MISSING);
        assert_eq!(per_second(f32::NAN), MISSING);
        assert_eq!(per_second(1_200_000.0), "1.2 MB/s");
    }
}
