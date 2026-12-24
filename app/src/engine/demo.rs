//! Made-up readings for pictures of the app.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::{Core, Interface, Snapshot, Task, Temp, known};
use crate::frame::{Frame, HISTORY};
use crate::history::{Minute, minute_of};
use crate::recorder::{Incident, Record, Run, Trouble};

pub fn frame() -> Arc<Frame> {
    let base = Snapshot {
        cores: ['E', 'E', 'E', 'E', 'E', 'E', 'P', 'P', 'M', 'M', 'M', 'M']
            .into_iter()
            .map(|kind| Core { kind, usage: 0.0, mhz: 0.0 })
            .collect(),
        fans: vec![1320.0],
        task_total: 482,
        ..Snapshot::default()
    };
    let incident = |trouble, minutes: u64, secs, peak, culprit: &str| Incident {
        trouble, began: SystemTime::now() - Duration::from_secs(minutes * 60), secs, peak,
        culprit: Some(culprit.into()), ongoing: false,
    };
    let record = Record {
        incidents: vec![
            incident(Trouble::Cpu, 6, 74.0, 97.0, "clang"),
            incident(Trouble::Heat, 7, 38.0, 94.0, "clang"),
            incident(Trouble::Memory, 96, 212.0, 91.0, "Xcode"),
            incident(Trouble::Cpu, 171, 26.0, 88.0, "mds_stores"),
        ],
        run: Some(measure(3, &base, 100..HISTORY)),
        runs: vec![measure(2, &base, 44..80), measure(1, &base, 40..90)],
    };
    Arc::new(Frame::new((0..HISTORY).map(|t| Arc::new(at(&base, t as f32))).collect(), record, Arc::new(day()), None))
}

fn measure(number: u32, base: &Snapshot, range: std::ops::Range<usize>) -> Run {
    const STEP: f32 = 2.0;
    let mut run = Run {
        number, began: SystemTime::now(), secs: 0.0, cpu_peak: f32::NAN, temp_peak: f32::NAN,
        energy: 0.0, down: 0.0, up: 0.0, read: 0.0, written: 0.0, cpu_secs: 0.0, tally: HashMap::new(),
    };
    for t in range {
        let s = at(base, t as f32);
        let bytes = |rate: f32| f64::from(known(rate).unwrap_or(0.0) * STEP);
        run.secs += STEP;
        run.cpu_secs += known(s.cpu_usage).unwrap_or(0.0) * STEP;
        run.cpu_peak = run.cpu_peak.max(s.cpu_usage);
        run.temp_peak = run.temp_peak.max(s.cpu_temp);
        run.energy += s.system_watts * STEP / 3600.0;
        run.down += bytes(s.net_down);
        run.up += bytes(s.net_up);
        run.read += bytes(s.disk_read);
        run.written += bytes(s.disk_write);
        for task in s.top_cpu() {
            *run.tally.entry(task.name()).or_default() += task.cpu * STEP;
        }
    }
    run
}

/// A working day, a night asleep and a morning.
fn day() -> Vec<Minute> {
    let now = minute_of(SystemTime::now());
    let awake = |back: usize| !(560..1010).contains(&back);
    (0..24 * 60).rev().filter(|&back| awake(back)).map(|back| {
        let t = back as f32;
        let noise = |k: f32| ((t * 12.9898 + k).sin() * 43758.547).fract().abs();
        let burst = |centre: f32, width: f32| (-((t - centre) / width).powi(2)).exp();
        let busy = burst(360.0, 26.0) + 0.7 * burst(150.0, 14.0) + 0.8 * burst(1200.0, 40.0) + 0.5 * burst(1330.0, 12.0);
        let cpu = 9.0 + 9.0 * noise(1.0) + 62.0 * busy;
        Minute {
            at: now - back as u64 * 60,
            cpu: Some(cpu), cpu_peak: Some((cpu * 1.3 + 6.0).min(100.0)), gpu: Some(6.0 + 8.0 * noise(2.0) + 30.0 * busy),
            memory: Some(48.0 + 4.0 * (t * 0.01).sin() + 18.0 * busy), temperature: Some(45.0 + 3.0 * noise(3.0) + 36.0 * busy),
            watts: Some(9.0 + 3.0 * noise(4.0) + 38.0 * busy), net_down: Some(4e5 * noise(5.0) + 9e6 * burst(420.0, 9.0)),
            net_up: Some(1e5 * noise(6.0) + 2e6 * burst(300.0, 7.0)), disk_read: Some(3e6 * noise(7.0) + 9e7 * busy),
            disk_write: Some(2e6 * noise(8.0) + 5e7 * busy), busiest: Some(if busy > 0.2 { "clang" } else { "Safari" }.into()),
            apps: Vec::new(),
        }
    }).collect()
}

fn at(base: &Snapshot, t: f32) -> Snapshot {
    const GB: f32 = (1u64 << 30) as f32;
    let swell = |centre: f32, width: f32| (-((t - centre) / width).powi(2)).exp();
    let noise = |k: f32| ((t * 12.9898 + k).sin() * 43758.547).fract().abs();
    let mut s = base.clone();
    s.cpu_usage = 17.0 + 6.0 * (t * 0.21).sin() + 7.0 * noise(1.0) + 46.0 * swell(58.0, 9.0) + 24.0 * swell(103.0, 7.0);
    (s.cpu_user, s.cpu_system, s.load) = (s.cpu_usage * 0.72, s.cpu_usage * 0.28, [4.1, 3.6, 3.2]);
    for (i, core) in s.cores.iter_mut().enumerate() {
        core.usage = (s.cpu_usage * (1.5 - 0.09 * i as f32) + 16.0 * noise(i as f32 * 3.1)).clamp(3.0, 98.0);
        core.mhz = match core.kind() { 'E' => 2700.0, 'M' => 3900.0, _ => 4400.0 };
    }
    s.gpu_usage = 14.0 + 4.0 * (t * 0.3 + 1.0).sin() + 5.0 * noise(2.0) + 52.0 * swell(66.0, 12.0) + 18.0 * swell(108.0, 9.0);
    (s.gpu_mhz, s.gpu_memory, s.gpu_watts) = (910.0, 1300 << 20, 2.4);
    s.cpu_temp = 47.0 + 2.0 * (t * 0.08).sin() + 19.0 * swell(68.0, 18.0) + 8.0 * swell(112.0, 12.0);
    s.gpu_temp = s.cpu_temp - 4.0;
    s.temps = vec![
        Temp { name: "P cores".into(), celsius: s.cpu_temp + 3.0 },
        Temp { name: "E cores".into(), celsius: s.cpu_temp - 3.0 },
        Temp { name: "GPU".into(), celsius: s.gpu_temp },
        Temp { name: "SSD".into(), celsius: 39.0 + 1.5 * swell(60.0, 16.0) + 0.5 * noise(9.0) },
    ];
    s.system_watts = 11.0 + 1.5 * noise(4.0) + 27.0 * swell(62.0, 11.0) + 13.0 * swell(105.0, 8.0);
    s.net_down = 1e6 * (0.5 + noise(5.0) + 21.0 * swell(40.0, 7.0) + 12.0 * swell(98.0, 10.0));
    s.net_up = 1e6 * (0.2 + 0.6 * noise(6.0) + 5.0 * swell(75.0, 8.0) + 1.5 * swell(110.0, 6.0));
    s.interfaces = vec![
        Interface {
            name: "en0".into(),
            addresses: vec!["192.168.1.24".into(), "2001:db8:4a12::18".into()],
            down: s.net_down,
            up: s.net_up,
        },
        Interface { name: "en1".into(), addresses: vec!["10.0.4.12".into()], down: 0.0, up: 0.0 },
    ];
    s.disk_read = 1e6 * (4.0 * noise(7.0) + 160.0 * swell(52.0, 5.0) + 45.0 * swell(100.0, 6.0));
    s.disk_write = 1e6 * (6.0 * noise(8.0) + 90.0 * swell(60.0, 7.0) + 38.0 * swell(113.0, 7.0));
    let gb = |v: f32| (v * GB) as u64;
    (s.memory_total, s.memory_used, s.memory_app) = (32 << 30, gb(17.7), gb(11.4));
    (s.memory_wired, s.memory_compressed, s.memory_cached) = (gb(3.6), gb(2.7), gb(9.1));
    (s.swap_used, s.memory_pressure) = (312 << 20, 1);
    (s.disk_total, s.disk_free) = (995_000_000_000, 412_000_000_000);
    s.uptime_secs = 3 * 86400 + 5 * 3600;
    let compiling = 0.2 + 3.0 * swell(58.0, 9.0) + 1.4 * swell(103.0, 7.0);
    let mut cpu = [
        ("clang", 210.0 * compiling), ("Xcode", 64.2), ("Safari", 31.5), ("WindowServer", 22.8), ("Music", 9.6),
        ("mds_stores", 7.1), ("Mail", 4.4), ("Finder", 2.9), ("Terminal", 2.2), ("Notes", 1.4), ("Calendar", 0.8), ("Photos", 0.6),
    ];
    cpu.sort_by(|a, b| b.1.total_cmp(&a.1));
    let memory = [
        ("Xcode", 3.4), ("Safari", 2.1), ("WindowServer", 1.2), ("Photos", 0.94), ("Music", 0.61), ("Mail", 0.52),
        ("clang", 0.48), ("Finder", 0.33), ("Notes", 0.27), ("Calendar", 0.21), ("Terminal", 0.14), ("Dock", 0.09),
    ];
    let burst_disk = swell(100.0, 6.0);
    let mut disk = [
        ("Xcode", s.disk_read * 0.28, s.disk_write * 0.38),
        ("clang", s.disk_read * (0.12 + 0.42 * burst_disk), s.disk_write * (0.16 + 0.35 * burst_disk)),
        ("mds_stores", s.disk_read * 0.14, s.disk_write * 0.11),
        ("Photos", s.disk_read * 0.09, s.disk_write * 0.06),
        ("Safari", s.disk_read * 0.05, s.disk_write * 0.05),
        ("Mail", s.disk_read * 0.03, s.disk_write * 0.03),
        ("Music", s.disk_read * 0.02, s.disk_write * 0.01),
        ("Notes", s.disk_read * 0.01, s.disk_write * 0.01),
        ("Finder", s.disk_read * 0.008, s.disk_write * 0.005),
        ("Terminal", s.disk_read * 0.005, s.disk_write * 0.004),
        ("Calendar", s.disk_read * 0.003, s.disk_write * 0.002),
        ("WindowServer", s.disk_read * 0.002, s.disk_write * 0.001),
    ];
    disk.sort_by(|a, b| (b.1 + b.2).total_cmp(&(a.1 + a.2)));
    let mut network = [
        ("Safari", s.net_down * 0.36, s.net_up * 0.28),
        ("Xcode", s.net_down * (0.14 + 0.55 * swell(98.0, 10.0)), s.net_up * 0.12),
        ("Music", s.net_down * 0.16, s.net_up * 0.04),
        ("Mail", s.net_down * 0.08, s.net_up * 0.18),
        ("Photos", s.net_down * 0.06, s.net_up * 0.22),
        ("Notes", s.net_down * 0.03, s.net_up * 0.05),
        ("Calendar", s.net_down * 0.02, s.net_up * 0.02),
        ("Finder", s.net_down * 0.01, s.net_up * 0.01),
        ("Terminal", s.net_down * 0.006, s.net_up * 0.008),
        ("clang", 0.0, 0.0),
        ("mds_stores", 0.0, 0.0),
        ("WindowServer", 0.0, 0.0),
    ];
    network.sort_by(|a, b| (b.1 + b.2).total_cmp(&(a.1 + a.2)));
    let of = |list: &[(&str, f32)], name: &str| list.iter().find(|(n, _)| *n == name).map_or(0.05, |(_, v)| *v);
    let pair_of = |list: &[(&str, f32, f32)], name: &str| list.iter().find(|(n, _, _)| *n == name).map_or((0.0, 0.0), |&(_, a, b)| (a, b));
    let task = |name: &str| {
        // Any number does, as long as it stays with the name.
        let pid = name.bytes().fold(7, |sum, b| (sum * 31 + i32::from(b)) % 1900);
        let (disk_read, disk_write) = pair_of(&disk, name);
        let (net_down, net_up) = pair_of(&network, name);
        Task { pid, cpu: of(&cpu, name), memory: gb(of(&memory, name)), disk_read, disk_write, net_down, net_up, name: name.into() }
    };
    s.top_cpu = cpu.into_iter().map(|(name, _)| task(name)).collect();
    s.top_memory = memory.into_iter().map(|(name, _)| task(name)).collect();
    s.top_disk = disk.into_iter().map(|(name, _, _)| task(name)).collect();
    s.top_network = network.into_iter().map(|(name, _, _)| task(name)).collect();
    s
}
