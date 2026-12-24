//! Arithmetic on kernel counters that both systems share.

/// How far a counter moved. A counter that went backwards (a device left, a 32-bit wrap) counts as
/// no movement rather than an enormous jump.
pub fn advance(now: u64, before: u64) -> u64 { now.saturating_sub(before) }

/// `amount` per second over `span_ns`, or NaN with no span to measure over.
pub fn per_second(amount: u64, span_ns: u64) -> f32 {
    if span_ns == 0 { f32::NAN } else { (amount as f64 * 1e9 / span_ns as f64) as f32 }
}

pub fn percent(part: u64, whole: u64) -> f32 {
    if whole == 0 { 0.0 } else { (part as f64 * 100.0 / whole as f64) as f32 }
}

/// CPU time in ticks: totals since boot, or between two readings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    pub user: u64,
    pub system: u64,
    pub idle: u64,
}

impl Load {
    pub fn total(self) -> u64 { self.user + self.system + self.idle }
    pub fn busy_percent(self) -> f32 { percent(self.user + self.system, self.total()) }
}

/// Bytes since boot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Traffic {
    pub down: u64,
    pub up: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Disk {
    pub read: u64,
    pub written: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counter_that_goes_backwards_counts_as_no_traffic() {
        assert_eq!((advance(10, 4), advance(4, 10)), (6, 0));
        assert_eq!(per_second(500, 500_000_000), 1000.0);
        assert!(per_second(500, 0).is_nan());
    }
}
