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

/// One process's cumulative counters at a single sample.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessCounters {
    /// Tells a reused pid from the process that had it.
    pub start: u64,
    pub cpu_ns: u64,
    pub disk: Option<Disk>,
    pub net: Option<Traffic>,
}

/// One process's rates between two samples.
pub struct ProcessRates {
    pub cpu: f32,
    pub disk_read: f32,
    pub disk_write: f32,
    pub net_down: f32,
    pub net_up: f32,
}

/// Rates for one process over `span_ns`. A process first seen in this sample, with a reused pid, or
/// whose counters weren't read gets `NaN` for its I/O rates and 0 for CPU.
pub fn process_rates(now: ProcessCounters, before: Option<ProcessCounters>, span_ns: u64) -> ProcessRates {
    let Some(before) = before.filter(|b| b.start == now.start && span_ns > 0) else {
        return ProcessRates {
            cpu: 0.0,
            disk_read: f32::NAN,
            disk_write: f32::NAN,
            net_down: f32::NAN,
            net_up: f32::NAN,
        };
    };
    let cpu = (advance(now.cpu_ns, before.cpu_ns) as f64 * 100.0 / span_ns as f64) as f32;
    let (disk_read, disk_write) = match (now.disk, before.disk) {
        (Some(n), Some(b)) => (per_second(advance(n.read, b.read), span_ns), per_second(advance(n.written, b.written), span_ns)),
        _ => (f32::NAN, f32::NAN),
    };
    let (net_down, net_up) = match (now.net, before.net) {
        (Some(n), Some(b)) => (per_second(advance(n.down, b.down), span_ns), per_second(advance(n.up, b.up), span_ns)),
        _ => (f32::NAN, f32::NAN),
    };
    ProcessRates { cpu, disk_read, disk_write, net_down, net_up }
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
    fn process_rates_require_a_matching_previous_sample() {
        let before = ProcessCounters {
            start: 10,
            cpu_ns: 1_000_000_000,
            disk: Some(Disk { read: 1000, written: 500 }),
            net: Some(Traffic { down: 2000, up: 1000 }),
        };
        let now = ProcessCounters {
            start: 10,
            cpu_ns: 2_000_000_000,
            disk: Some(Disk { read: 5000, written: 300 }),
            net: Some(Traffic { down: 1500, up: 3000 }),
        };
        let r = process_rates(now, Some(before), 2_000_000_000);
        assert_eq!((r.cpu, r.disk_read, r.disk_write, r.net_down, r.net_up), (50.0, 2000.0, 0.0, 0.0, 1000.0));

        for other in [None, Some(ProcessCounters { start: 99, ..before })] {
            let r = process_rates(now, other, 2_000_000_000);
            assert_eq!(r.cpu, 0.0);
            assert!(r.disk_read.is_nan() && r.disk_write.is_nan() && r.net_down.is_nan() && r.net_up.is_nan());
        }

        let r = process_rates(ProcessCounters { net: None, ..now }, Some(before), 2_000_000_000);
        assert_eq!((r.disk_read, r.disk_write), (2000.0, 0.0));
        assert!(r.net_down.is_nan() && r.net_up.is_nan());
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
