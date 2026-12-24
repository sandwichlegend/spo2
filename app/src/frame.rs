//! One moment as every surface sees it: the latest sample, recent history and the wording of values.

use std::collections::VecDeque;

use crate::config::Metric;
use crate::engine::{Snapshot, Task, known};

/// Samples kept per series.
pub const HISTORY: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Series {
    Cpu,
    Gpu,
    Memory,
    Clock,
    Temperature,
    Power,
    NetDown,
    NetUp,
    DiskRead,
    DiskWrite,
}

const SERIES: [Series; 10] = [
    Series::Cpu, Series::Gpu, Series::Memory, Series::Clock, Series::Temperature, Series::Power,
    Series::NetDown, Series::NetUp, Series::DiskRead, Series::DiskWrite,
];

/// The last [`HISTORY`] readings of each series, oldest first. A gap is NaN.
#[derive(Clone, Default)]
pub struct History([VecDeque<f32>; SERIES.len()]);

impl History {
    pub fn push(&mut self, s: &Snapshot) {
        for series in SERIES {
            let line = &mut self.0[series as usize];
            if line.len() == HISTORY {
                line.pop_front();
            }
            line.push_back(series.read(s));
        }
    }

    pub fn get(&self, series: Series) -> &VecDeque<f32> { &self.0[series as usize] }
}

/// The newest `count` readings, oldest first.
pub fn recent(line: &VecDeque<f32>, count: usize) -> Vec<f32> {
    line.iter().skip(line.len().saturating_sub(count)).copied().collect()
}

/// The range a graph of `series` covers: its usual one, stretched to fit the readings shown.
pub fn scale(series: &[Series], shown: impl Iterator<Item = f32>) -> (f32, f32) {
    let (low, least) = series.first().map_or((0.0, 1.0), |s| s.range());
    (low, shown.filter(|v| v.is_finite()).fold(least, f32::max))
}

impl Series {
    fn read(self, s: &Snapshot) -> f32 {
        match self {
            Series::Cpu => s.cpu_usage,
            Series::Gpu => s.gpu_usage,
            Series::Memory => memory_percent(s),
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
            Series::Cpu | Series::Gpu | Series::Memory => (0.0, 100.0),
            Series::Clock => (0.0, 4000.0),
            Series::Temperature => (20.0, 100.0),
            Series::Power => (0.0, 20.0),
            Series::NetDown | Series::NetUp => (0.0, 100_000.0),
            Series::DiskRead | Series::DiskWrite => (0.0, 1_000_000.0),
        }
    }

    pub fn words(self, v: f32) -> String {
        match self {
            Series::Cpu | Series::Gpu | Series::Memory => percent(v),
            Series::Clock => ghz(v),
            Series::Temperature => degrees(v),
            Series::Power => watts(v),
            Series::NetDown | Series::NetUp | Series::DiskRead | Series::DiskWrite => rate(v) + "/s",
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
            _ => true,
        }
    }

    /// The reading in words, and the widest it gets, which fixes its width in the menu bar.
    pub fn value(self, s: &Snapshot) -> (String, &'static str) {
        match self {
            Metric::Cpu => (percent(s.cpu_usage), "100%"),
            Metric::Gpu => (percent(s.gpu_usage), "100%"),
            Metric::Memory => (percent(memory_percent(s)), "100%"),
            Metric::Clock => (ghz(s.cpu_mhz().unwrap_or(f32::NAN)), "4.4 GHz"),
            Metric::Temperature => (degrees(s.cpu_temp), "100°"),
            Metric::Power => (watts(s.system_watts), "100 W"),
            Metric::Fan => (rpm(s.fans().iter().copied().reduce(f32::max).unwrap_or(f32::NAN)), "8888 rpm"),
            Metric::Battery => (percent(s.battery_percent), "100%"),
            Metric::Network => (format!("↓{} ↑{}", rate(s.net_down), rate(s.net_up)), "↓888 MB ↑888 MB"),
            Metric::Disk => (format!("R {} W {}", rate(s.disk_read), rate(s.disk_write)), "R 888 MB W 888 MB"),
        }
    }

    /// How full a bar of this metric is, from 0 to 1.
    pub fn fraction(self, s: &Snapshot) -> f32 {
        let percent = match self {
            Metric::Cpu => s.cpu_usage,
            Metric::Gpu => s.gpu_usage,
            Metric::Memory => memory_percent(s),
            Metric::Battery => s.battery_percent,
            _ => 0.0,
        };
        known(percent).unwrap_or(0.0).clamp(0.0, 100.0) / 100.0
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
pub fn watts(v: f32) -> String { or_missing(v, |v| if v < 9.95 { format!("{v:.1} W") } else { format!("{v:.0} W") }) }

/// Bytes per second, without the "per second". Decimal units, as in Activity Monitor.
pub fn rate(v: f32) -> String {
    or_missing(v, |v| scaled(f64::from(v), 1000.0, &["KB", "MB", "GB"]))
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

pub fn uptime(secs: u64) -> String {
    let (days, hours, minutes) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    if days > 0 { format!("{days}d {hours}h") } else { format!("{hours}h {minutes}m") }
}

/// A sample with the history that led to it.
pub struct Frame {
    pub now: Box<Snapshot>,
    pub history: History,
    /// Ranked less often than the rest is sampled, so these can be a few samples old.
    pub top_cpu: Vec<Task>,
    pub top_memory: Vec<Task>,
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
    }
}
