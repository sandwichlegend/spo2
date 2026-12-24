//! Arithmetic on kernel counters that both systems share.

use std::collections::HashMap;

use crate::snapshot::Interface;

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

/// Combines active interfaces and their addresses with per-interface byte counters.
pub fn interface_rates(
    active: &[(String, Vec<String>)],
    now: &HashMap<String, Traffic>,
    before: Option<(&HashMap<String, Traffic>, u64)>,
) -> Vec<Interface> {
    active
        .iter()
        .map(|(name, addresses)| {
            let (down, up) = before
                .and_then(|(prev, span)| {
                    let (n, p) = (now.get(name)?, prev.get(name)?);
                    Some((per_second(advance(n.down, p.down), span), per_second(advance(n.up, p.up), span)))
                })
                .unwrap_or((f32::NAN, f32::NAN));
            Interface { name: name.clone(), addresses: addresses.clone(), down, up }
        })
        .collect()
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

    #[test]
    fn interface_rates_are_null_without_a_prior_reading() {
        let active = vec![("en0".into(), vec!["192.168.1.5".into()]), ("utun0".into(), vec![])];
        let before = HashMap::from([("en0".into(), Traffic { down: 1000, up: 500 })]);
        let now = HashMap::from([
            ("en0".into(), Traffic { down: 5000, up: 400 }),
            ("utun0".into(), Traffic { down: 900, up: 100 }),
        ]);
        let first = interface_rates(&active, &now, None);
        assert!(first[0].down.is_nan() && first[0].up.is_nan());
        assert!(first[1].down.is_nan() && first[1].up.is_nan());

        let second = interface_rates(&active, &now, Some((&before, 2_000_000_000)));
        assert_eq!((second[0].down, second[0].up), (2000.0, 0.0));
        assert!(second[1].down.is_nan() && second[1].up.is_nan());
    }
}
