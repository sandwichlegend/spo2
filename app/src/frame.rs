//! One moment as every surface sees it: the latest sample, recent history and the wording of values.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::config::{Item, Metric};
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

    /// Whether the item's metric needed attention within the last few samples.
    pub fn matters(&self, item: &Item) -> bool {
        // A few samples' grace, or an item near its limit would blink.
        self.past.iter().rev().take(5).any(|s| item.metric.matters(s, item.threshold))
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

    /// The reading in words, and the usual one whose room it keeps in the menu bar. A wider one takes more.
    pub fn value(self, s: &Snapshot) -> (String, &'static str) {
        match self {
            Metric::Cpu => (percent(s.cpu_usage), "88%"),
            Metric::Gpu => (percent(s.gpu_usage), "88%"),
            Metric::Memory => (percent(memory_percent(s)), "88%"),
            Metric::Pressure => (percent(s.memory_pressure_percent), "88%"),
            Metric::Clock => (ghz(s.cpu_mhz().unwrap_or(f32::NAN)), "4.4 GHz"),
            Metric::Temperature => (degrees(s.cpu_temp), "88°"),
            Metric::Power => (watts(s.system_watts), "8.8 W"),
            Metric::Fan => (rpm(s.fans().iter().copied().reduce(f32::max).unwrap_or(f32::NAN)), "0 rpm"),
            Metric::Battery => (percent(s.battery_percent), "88%"),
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

    /// The reading at which a quiet item shows itself unless the user chose another. Memory has
    /// none, as macOS says when it runs short.
    pub fn usual_limit(self) -> Option<u32> {
        match self {
            Metric::Cpu | Metric::Gpu => Some(60),
            Metric::Temperature => Some(80),
            Metric::Power => Some(40),
            Metric::Fan => Some(2500),
            Metric::Network => Some(1_000_000),
            Metric::Disk => Some(50_000_000),
            Metric::Battery => Some(20),
            Metric::Memory | Metric::Pressure | Metric::Clock => None,
        }
    }

    /// Where an alert starts, unlike [`Metric::usual_limit`] with nothing usual past it.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub fn alert_limit(self) -> u32 {
        match self {
            Metric::Cpu | Metric::Gpu | Metric::Memory | Metric::Temperature => 90,
            Metric::Pressure => 80,
            Metric::Power => 100,
            Metric::Fan => 4000,
            Metric::Network | Metric::Disk => 100_000_000,
            Metric::Battery | Metric::Clock => 20,
        }
    }

    /// The thresholds on offer, lowest first: percent, degrees, watts, rpm or bytes per second.
    fn limits(self) -> Vec<u32> {
        match self {
            Metric::Cpu | Metric::Gpu | Metric::Memory | Metric::Pressure | Metric::Battery => (5..=95).step_by(5).collect(),
            Metric::Temperature => (30..=110).step_by(5).collect(),
            Metric::Power => (5..=300).step_by(5).collect(),
            Metric::Fan => (500..=8000).step_by(500).collect(),
            Metric::Network | Metric::Disk => (5..9).flat_map(|zeros| [1, 2, 5].map(|n| n * 10_u32.pow(zeros))).collect(),
            Metric::Clock => Vec::new(),
        }
    }

    /// The threshold one step above or below `from`, as an item keeps it. `None` at the end of the range.
    pub fn step_limit(self, from: Option<u32>, up: bool) -> Option<Option<u32>> {
        let limits = self.limits();
        let to = match from.or(self.usual_limit()) {
            Some(from) if up => limits.into_iter().find(|&l| l > from)?,
            Some(from) => limits.into_iter().rfind(|&l| l < from)?,
            // Where memory starts, when the user takes over from macOS.
            None => 80,
        };
        Some((self.usual_limit() != Some(to)).then_some(to))
    }

    /// The threshold in words. `None` where macOS decides.
    pub fn limit_words(self, limit: Option<u32>) -> Option<String> {
        let v = limit.or(self.usual_limit())? as f32;
        Some(match self {
            Metric::Temperature => degrees(v),
            Metric::Power => format!("{v:.0} W"),
            Metric::Fan => rpm(v),
            Metric::Network | Metric::Disk => per_second(v),
            _ => percent(v),
        })
    }

    /// When a quiet item shows itself, in words. A clock is never news.
    pub fn quiet_until(self, limit: Option<u32>) -> Option<String> {
        let words = self.limit_words(limit);
        match self {
            Metric::Clock => None,
            Metric::Battery => words.map(|w| format!("under {w}")),
            _ => Some(words.map_or_else(|| "macOS runs short".to_owned(), |w| format!("over {w}"))),
        }
    }

    fn matters(self, s: &Snapshot, limit: Option<u32>) -> bool {
        let reading = match self {
            Metric::Cpu => s.cpu_usage,
            Metric::Gpu => s.gpu_usage,
            Metric::Memory => memory_percent(s),
            Metric::Pressure => s.memory_pressure_percent,
            Metric::Temperature => s.cpu_temp,
            Metric::Power => s.system_watts,
            Metric::Fan => s.fans().iter().copied().fold(f32::NAN, f32::max),
            Metric::Network => s.net_down.max(s.net_up),
            Metric::Disk => s.disk_read.max(s.disk_write),
            Metric::Battery => s.battery_percent,
            Metric::Clock => return true,
        };
        match limit.or(self.usual_limit()) {
            Some(limit) if self == Metric::Battery => reading < limit as f32,
            Some(limit) => reading > limit as f32,
            None => s.memory_pressure >= 2,
        }
    }
}

pub fn memory_percent(s: &Snapshot) -> f32 {
    if s.memory_total == 0 { f32::NAN } else { s.memory_used as f32 / s.memory_total as f32 * 100.0 }
}

pub const MISSING: &str = "–";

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
    fn a_threshold_steps_from_the_usual_one_and_back() {
        assert_eq!(Metric::Cpu.step_limit(None, false), Some(Some(55)));
        assert_eq!(Metric::Cpu.step_limit(Some(55), true), Some(None));
        assert_eq!(Metric::Cpu.step_limit(Some(95), true), None);
        assert_eq!(Metric::Memory.step_limit(None, true), Some(Some(80)));
        assert_eq!(Metric::Network.quiet_until(Some(200_000)).as_deref(), Some("over 200 KB/s"));
    }

    #[test]
    fn a_chosen_threshold_replaces_the_usual_one() {
        let s = Snapshot { cpu_usage: 45.0, memory_total: 100, memory_used: 50, memory_pressure: 2, battery_percent: 30.0, ..Snapshot::default() };
        for (metric, limit, shows) in [
            (Metric::Cpu, None, false),
            (Metric::Cpu, Some(40), true),
            (Metric::Memory, None, true),
            (Metric::Memory, Some(80), false),
            (Metric::Battery, None, false),
            (Metric::Battery, Some(40), true),
        ] {
            assert_eq!(metric.matters(&s, limit), shows, "{metric:?} {limit:?}");
        }
    }

    #[test]
    fn a_missing_reading_is_never_a_zero() {
        assert_eq!(percent(f32::NAN), MISSING);
        assert_eq!(rate(f32::NAN), MISSING);
        assert_eq!(per_second(f32::NAN), MISSING);
        assert_eq!(per_second(1_200_000.0), "1.2 MB/s");
    }
}
