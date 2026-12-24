//! IOReport: how long each core and the GPU spent in every performance state, and the energy they
//! used. It isn't documented, so a Mac that answers differently gives no readings.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use super::apple::{Entry, Object, Ref, text};

/// Time spent in each state of one core or the GPU, over the same span.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct States {
    pub idle: u64,
    /// By clock, slowest first.
    pub active: Vec<u64>,
}

/// What changed since the report before.
#[derive(Clone, Debug, Default)]
pub struct Report {
    /// By logical CPU.
    pub cores: Vec<States>,
    pub gpu: States,
    /// Nanojoules. `None` when the chip has no such channel.
    pub cpu_energy: Option<u64>,
    pub gpu_energy: Option<u64>,
}

#[link(name = "IOReport")]
unsafe extern "C" {
    fn IOReportCopyChannelsInGroup(group: Ref, subgroup: Ref, a: u64, b: u64, c: u64) -> Ref;
    fn IOReportMergeChannels(into: Ref, from: Ref, unused: Ref);
    fn IOReportCreateSubscription(unused: Ref, channels: Ref, subscribed: *mut Ref, a: u64, b: Ref) -> Ref;
    fn IOReportCreateSamples(subscription: Ref, channels: Ref, unused: Ref) -> Ref;
    fn IOReportCreateSamplesDelta(a: Ref, b: Ref, unused: Ref) -> Ref;
    fn IOReportChannelGetGroup(channel: Ref) -> Ref;
    fn IOReportChannelGetChannelName(channel: Ref) -> Ref;
    fn IOReportChannelGetUnitLabel(channel: Ref) -> Ref;
    fn IOReportSimpleGetIntegerValue(channel: Ref, index: *mut c_void) -> i64;
    fn IOReportStateGetCount(channel: Ref) -> i32;
    fn IOReportStateGetNameForIndex(channel: Ref, index: i32) -> Ref;
    fn IOReportStateGetResidency(channel: Ref, index: i32) -> i64;
}

unsafe extern "C" {
    fn CFDictionaryCreateMutableCopy(alloc: Ref, capacity: isize, d: Ref) -> Ref;
    fn CFDictionaryGetValue(d: Ref, key: Ref) -> Ref;
    fn CFArrayGetCount(a: Ref) -> isize;
    fn CFArrayGetValueAtIndex(a: Ref, i: isize) -> Ref;
}

pub struct Reporter {
    channels: Object,
    subscription: Object,
    last: Option<Object>,
}

impl Reporter {
    pub fn open() -> Option<Self> {
        let groups = [
            (c"Energy Model", None),
            (c"CPU Stats", Some(c"CPU Core Performance States")),
            (c"GPU Stats", Some(c"GPU Performance States")),
        ];
        // SAFETY: every object passed is live, and each "copy" or "create" is owned.
        unsafe {
            let mut channels: Option<Object> = None;
            for (group, subgroup) in groups {
                let (group, subgroup) = (Object::string(group), subgroup.map(Object::string));
                let subgroup = subgroup.as_ref().map_or(null(), Object::get);
                let Some(found) = Object::own(IOReportCopyChannelsInGroup(group.get(), subgroup, 0, 0, 0)) else { continue };
                match &channels {
                    Some(all) => IOReportMergeChannels(all.get(), found.get(), null()),
                    None => channels = Object::own(CFDictionaryCreateMutableCopy(null(), 0, found.get())),
                }
            }
            let channels = channels?;
            let mut subscribed = null();
            let subscription = Object::own(IOReportCreateSubscription(null(), channels.get(), &mut subscribed, 0, null()));
            drop(Object::own(subscribed));
            let mut reporter = Self { channels, subscription: subscription?, last: None };
            reporter.last = reporter.samples();
            Some(reporter)
        }
    }

    fn samples(&self) -> Option<Object> {
        // SAFETY: both are live, and the result is ours.
        unsafe { Object::own(IOReportCreateSamples(self.subscription.get(), self.channels.get(), null())) }
    }

    /// What happened since the last call. `kinds` has the cluster letter of every logical CPU.
    pub fn read(&mut self, kinds: &[u8]) -> Option<Report> {
        let now = self.samples()?;
        let last = self.last.replace(now)?;
        // SAFETY: both samples are live, and the channels live as long as `delta`.
        unsafe {
            let delta = Object::own(IOReportCreateSamplesDelta(last.get(), self.last.as_ref()?.get(), null()))?;
            let list = CFDictionaryGetValue(delta.get(), Object::string(c"IOReportChannels").get());
            let mut report = Report { cores: vec![States::default(); kinds.len()], ..Report::default() };
            let mut seen = vec![false; kinds.len()];
            for i in 0..if list.is_null() { 0 } else { CFArrayGetCount(list) } {
                let channel = CFArrayGetValueAtIndex(list, i);
                let name = text(IOReportChannelGetChannelName(channel));
                match text(IOReportChannelGetGroup(channel)).as_str() {
                    "Energy Model" if name == "CPU Energy" => report.cpu_energy = nanojoules(channel),
                    "Energy Model" if name == "GPU Energy" => report.gpu_energy = nanojoules(channel),
                    "CPU Stats" => {
                        if let Some(cpu) = channel_cpu(&name, kinds, &seen) {
                            seen[cpu] = true;
                            report.cores[cpu] = states(channel);
                        }
                    }
                    "GPU Stats" if name == "GPUPH" => report.gpu = states(channel),
                    _ => {}
                }
            }
            Some(report)
        }
    }
}

/// # Safety
/// `channel` is a live channel of the "Energy Model" group.
unsafe fn nanojoules(channel: Ref) -> Option<u64> {
    // SAFETY: as above.
    let (value, unit) = unsafe { (IOReportSimpleGetIntegerValue(channel, null_mut()), text(IOReportChannelGetUnitLabel(channel))) };
    let scale = match unit.trim_end() {
        "mJ" => 1_000_000,
        "uJ" => 1000,
        _ => 1,
    };
    Some(u64::try_from(value).ok()? * scale)
}

/// # Safety
/// `channel` is a live channel with states.
unsafe fn states(channel: Ref) -> States {
    let mut all = States::default();
    // SAFETY: as above, and every index is below the count.
    unsafe {
        for i in 0..IOReportStateGetCount(channel) {
            let time = IOReportStateGetResidency(channel, i).max(0) as u64;
            match text(IOReportStateGetNameForIndex(channel, i)).as_str() {
                "IDLE" | "DOWN" | "OFF" => all.idle += time,
                _ => all.active.push(time),
            }
        }
    }
    all
}

/// Which CPU a channel such as "PACC0_MCPU2" belongs to: the letter before "CPU" is the core kind,
/// and the nth channel of a kind is the nth logical CPU of that kind.
fn channel_cpu(name: &str, kinds: &[u8], seen: &[bool]) -> Option<usize> {
    let kind = name.as_bytes()[..name.find("CPU")?].last()?;
    (0..kinds.len()).find(|&c| !seen[c] && kinds[c] == *kind)
}

/// Clock tables, slowest first, in Hz or, for newer CPU clusters, kHz.
#[derive(Clone, Debug, Default)]
pub struct Clocks {
    pub efficiency: Vec<u32>,
    pub performance: Vec<u32>,
    pub gpu: Vec<u32>,
}

impl Clocks {
    pub fn read() -> Self {
        // The tables sit on the power manager node, or on its `pmgr-child` from the M6.
        let nodes: Vec<Entry> =
            [c"IODeviceTree:/arm-io/pmgr", c"IODeviceTree:/arm-io/pmgr-child"].into_iter().filter_map(Entry::at).collect();
        let table = |key| {
            let tables = nodes.iter().filter_map(|n| n.property(key)).map(|d| clocks_in(&d.bytes()));
            tables.into_iter().find(|t| !t.is_empty()).unwrap_or_default()
        };
        Self {
            efficiency: table(c"voltage-states1-sram"),
            performance: table(c"voltage-states5-sram"),
            gpu: table(c"voltage-states9-sram"),
        }
    }
}

/// Pairs of a clock and a voltage. Empty ones pad the table.
fn clocks_in(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks::<8>().0.iter().map(|&[a, b, c, d, ..]| u32::from_le_bytes([a, b, c, d])).filter(|&c| c != 0).collect()
}

/// A clock in MHz. No Apple clock is below 100 MHz or above 100 GHz, so the size tells Hz from kHz.
fn clock_mhz(raw: u32) -> f64 { f64::from(raw) / if raw >= 100_000_000 { 1e6 } else { 1e3 } }

impl States {
    pub fn busy(&self) -> u64 { self.active.iter().sum() }

    /// The average clock while awake. NaN when it slept throughout, or used a state the table
    /// doesn't cover.
    pub fn average_mhz(&self, clocks: &[u32]) -> f32 {
        let mut weighted = 0.0;
        for (k, &time) in self.active.iter().enumerate().filter(|(_, time)| **time > 0) {
            let Some(&clock) = clocks.get(k) else { return f32::NAN };
            weighted += time as f64 * clock_mhz(clock);
        }
        if self.busy() == 0 { f32::NAN } else { (weighted / self.busy() as f64) as f32 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_goes_to_the_next_free_core_of_its_kind() {
        let seen = [true, false, false, false];
        assert_eq!(channel_cpu("PACC0_ECPU1", b"EEPP", &seen), Some(1));
        assert_eq!(channel_cpu("PACC0_PCPU0", b"EEPP", &seen), Some(2));
        assert_eq!(channel_cpu("PACC0_MCPU0", b"EEPP", &seen), None);
        assert_eq!(channel_cpu("CPU0", b"EEPP", &seen), None);
    }

    #[test]
    fn clocks_read_the_same_in_hertz_and_kilohertz() {
        assert_eq!((clock_mhz(4_788_000), clock_mhz(1_734_999_000)), (4788.0, 1734.999));
    }

    #[test]
    fn the_average_clock_ignores_idle_time_and_refuses_unknown_states() {
        let mhz = |active: &[u64]| States { idle: 900, active: active.to_vec() }.average_mhz(&[1_000_000, 3_000_000]);
        assert_eq!(mhz(&[50, 50]), 2000.0);
        assert!(mhz(&[0, 0]).is_nan());
        assert!(mhz(&[50, 0, 50]).is_nan());
    }
}
