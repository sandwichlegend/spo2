//! Made-up readings for pictures of the app.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{Core, Interface, Snapshot, Task, Temp, known};
use crate::config::{Item, Look, Metric};
use crate::connections::Connection;
use crate::fleet::{FleetSnapshot, ServerSnapshot, ServerState};
use crate::frame::{Frame, HISTORY};
use crate::history::{AppRate, Minute, minute_of};
use crate::recorder::{Incident, Record, Run, Trouble};
use crate::server_list::{Marker, MarkerColor, MarkerIcon, ServerEntry};
use crate::ssh;

/// The minutes in Instrument's pictures: a build that keeps the CPU busy, seen just after.
pub fn build_frame() -> Arc<Frame> {
    let calm = frame();
    let past = (0..HISTORY).map(|t| Arc::new(during_build(calm.back(HISTORY - 1 - t), t))).collect();
    let mut record = calm.record.clone();
    let ago = |samples: u64| SystemTime::now() - Duration::from_secs(samples * 2);
    (record.incidents[0].began, record.incidents[0].peak) = (ago(60), 96.0);
    record.incidents[1].began = ago(52);
    Arc::new(Frame::new(past, record, calm.day.clone(), calm.connections.clone()))
}

fn during_build(calm: &Snapshot, at: usize) -> Snapshot {
    let (t, now, building) = (at as f32, at == HISTORY - 1, (59..96).contains(&at));
    let hills = |hills: &[(f32, f32, f32)]| hills.iter().map(|&(x, w, a)| a * (-((t - x) / w).powi(2)).exp()).sum::<f32>();
    let shake = |k: f32| ((t * 1.31 + k * 8.0).sin() + (t * 3.45 + k).sin() + (t * 0.42 - k).sin()) * 0.5;
    // The last sample is the one that gets read, so it has round figures.
    let or = |last: f32, reading: f32| if now { last } else { reading };
    let bytes = |last: f32, reading: f32| or(last, reading.max(0.1)) * 1e6;
    let mut s = calm.clone();
    let busy = if building { 91.0 + 4.0 * shake(0.0) } else { 17.0 + 4.0 * shake(0.0) + hills(&[(10.0, 4.0, 8.0), (26.0, 6.0, 24.0), (47.0, 3.0, 18.0), (58.0, 2.0, 34.0), (96.0, 2.0, 39.0), (108.0, 4.0, 13.0)]) };
    s.cpu_usage = or(22.0, busy);
    (s.cpu_user, s.cpu_system) = (s.cpu_usage * 0.72, s.cpu_usage * 0.28);
    for core in &mut s.cores {
        core.usage = (core.usage * s.cpu_usage / calm.cpu_usage).clamp(3.0, 98.0);
    }
    s.gpu_usage = or(16.0, 12.0 + 2.0 * shake(2.0) + hills(&[(14.0, 3.0, 23.0), (33.0, 6.0, 32.0), (67.0, 10.0, 27.0), (84.0, 6.0, 9.0), (105.0, 3.0, 21.0)]));
    let memory = or(55.0, 49.0 + t / 21.0 + hills(&[(63.0, 9.0, 4.0), (80.0, 13.0, 5.0)]) + shake(1.0) * 0.5);
    s.memory_used = (s.memory_total as f32 * memory / 100.0) as u64;
    s.memory_app = s.memory_used - s.memory_wired - s.memory_compressed;
    s.memory_pressure = 1;
    s.memory_pressure_percent = or(
        42.0,
        (35.0 + t / 28.0 + hills(&[(64.0, 10.0, 11.0), (83.0, 12.0, 10.0)]) + shake(2.0) * 0.7).clamp(15.0, 54.0),
    );
    s.net_down = bytes(1.6, 1.3 + shake(4.0) * 0.9 + hills(&[(14.0, 3.0, 8.0), (23.0, 4.0, 3.0), (45.0, 6.0, 9.0), (50.0, 3.0, 9.0), (79.0, 4.0, 5.0), (103.0, 7.0, 6.0)]));
    s.net_up = bytes(0.852, 0.65 + shake(9.0) * 0.4 + hills(&[(17.0, 4.0, 2.0), (58.0, 8.0, 4.0), (96.0, 2.0, 4.0)]));
    s.disk_read = bytes(1.7, 2.1 + shake(5.0) * 1.7 + hills(&[(24.0, 4.0, 17.0), (48.0, 3.0, 23.0), (61.0, 4.0, 32.0), (69.0, 5.0, 11.0), (88.0, 6.0, 17.0), (96.0, 3.0, 29.0), (111.0, 2.0, 12.0)]));
    s.disk_write = bytes(21.0, 4.0 + shake(10.0) * 2.0 + hills(&[(19.0, 2.0, 5.0), (33.0, 3.0, 12.0), (72.0, 7.0, 31.0), (87.0, 4.0, 14.0), (102.0, 4.0, 9.0), (117.0, 5.0, 19.0)]));
    (s.interfaces[0].down, s.interfaces[0].up) = (s.net_down, s.net_up);
    s.cpu_temp = or(53.0, 49.0 + 2.0 * (t * 0.16).sin() + hills(&[(32.0, 8.0, 6.0), (77.0, 14.0, 20.0), (94.0, 14.0, 17.0)]) + shake(3.0) * 0.7);
    let warmer = s.cpu_temp - calm.cpu_temp;
    s.gpu_temp += warmer;
    for temp in s.temps.iter_mut().filter(|temp| temp.name != "SSD") {
        temp.celsius += warmer;
    }
    (s.system_watts, s.fans) = if building { (35.0, vec![1550.0]) } else { (12.0, vec![1320.0]) };
    let clang = if building { 699.0 + 19.0 * t.sin() } else { 43.6 };
    for list in [&mut s.top_cpu, &mut s.top_memory, &mut s.top_disk, &mut s.top_network] {
        list.iter_mut().filter(|task| task.name() == "clang").for_each(|task| task.cpu = clang);
    }
    s.top_cpu.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    s
}

fn frame() -> Arc<Frame> {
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
    Arc::new(Frame::new(
        (0..HISTORY).map(|t| Arc::new(at(&base, t as f32))).collect(),
        record,
        Arc::new(day()),
        Some(Arc::new(connections())),
    ))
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
        let down_burst = burst(420.0, 9.0);
        let up_burst = burst(300.0, 7.0);
        let net_down = 4e5 * noise(5.0) + 9e6 * down_burst;
        let net_up = 1e5 * noise(6.0) + 2e6 * up_burst;
        let app = |name: &str, down: f32, up: f32| AppRate { name: name.into(), down, up };
        let apps = if down_burst > 0.1 {
            vec![
                app("Xcode", net_down * 0.68, net_up * 0.15),
                app("Safari", net_down * 0.18, net_up * 0.35),
                app("Dropbox", net_down * 0.08, net_up * 0.25),
                app("Mail", net_down * 0.04, net_up * 0.10),
                app("Music", net_down * 0.02, 0.0),
            ]
        } else if up_burst > 0.1 {
            vec![
                app("Photos", net_down * 0.12, net_up * 0.72),
                app("Dropbox", net_down * 0.22, net_up * 0.18),
                app("Safari", net_down * 0.48, net_up * 0.08),
            ]
        } else {
            vec![
                app("Safari", net_down * 0.52, net_up * 0.45),
                app("Music", net_down * 0.24, net_up * 0.05),
                app("Mail", net_down * 0.14, net_up * 0.30),
            ]
        };
        let pressure = (35.0
            + 4.0 * (t * 0.015).sin()
            + 56.0 * burst(360.0, 24.0)
            + 34.0 * burst(1200.0, 38.0)
            + 18.0 * burst(150.0, 14.0)
            + 3.0 * noise(3.5))
            .clamp(15.0, 94.0);
        let pressure = (pressure * 10.0).round() / 10.0;
        let pressure_level = if pressure >= 82.0 { 4 } else if pressure >= 58.0 { 2 } else { 1 };
        Minute {
            at: now - back as u64 * 60,
            cpu: Some(cpu), cpu_peak: Some((cpu * 1.3 + 6.0).min(100.0)), gpu: Some(6.0 + 8.0 * noise(2.0) + 30.0 * busy),
            memory: Some(48.0 + 4.0 * (t * 0.01).sin() + 18.0 * busy), pressure: Some(pressure), pressure_level: Some(pressure_level),
            temperature: Some(45.0 + 3.0 * noise(3.0) + 36.0 * busy),
            watts: Some(9.0 + 3.0 * noise(4.0) + 38.0 * busy), net_down: Some(net_down),
            net_up: Some(net_up), disk_read: Some(3e6 * noise(7.0) + 9e7 * busy),
            disk_write: Some(2e6 * noise(8.0) + 5e7 * busy), busiest: Some(if busy > 0.2 { "clang" } else { "Safari" }.into()),
            apps,
        }
    }).collect()
}

/// Hourly per-app connections over the last day, covering IPv6, common ports, long names and cuts.
fn connections() -> Vec<Connection> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let hour = now / 3600 * 3600;
    let mut rows = Vec::new();
    let mut add = |hours_back: u64, app: &str, remote: &str, port: u16, protocol: &str, count: u64, down: u64, up: u64, first_off: u64, last_off: u64| {
        let at = hour.saturating_sub(hours_back * 3600);
        rows.push(Connection {
            at,
            app: app.into(),
            remote: remote.into(),
            port,
            protocol: protocol.into(),
            count,
            down,
            up,
            first: at + first_off,
            last: at + last_off,
        });
    };

    // Safari: top app, 14 servers across multiple hours including a 39-char IPv6, common ports and Other traffic.
    add(0, "Safari", "17.253.144.10", 443, "tcp", 12, 48_200_000, 3_400_000, 120, 1840);
    add(4, "Safari", "17.253.144.10", 443, "tcp", 18, 62_800_000, 4_100_000, 300, 3200);
    add(1, "Safari", "2606:2800:0220:0001:0248:1893:25c8:1946", 443, "udp", 9, 34_600_000, 2_900_000, 60, 2900);
    add(16, "Safari", "2606:2800:0220:0001:0248:1893:25c8:1946", 443, "udp", 4, 12_100_000, 1_100_000, 900, 2400);
    add(0, "Safari", "104.18.32.7", 80, "tcp", 6, 8_400_000, 620_000, 210, 1600);
    add(2, "Safari", "198.51.100.42", 8443, "tcp", 3, 5_200_000, 480_000, 400, 1500);
    add(0, "Safari", "1.1.1.1", 53, "udp", 42, 2_400_000, 380_000, 15, 1920);
    add(0, "Safari", "", 0, "udp", 0, 2_100_000, 340_000, 30, 1890);
    for i in 1..=9 {
        add(3, "Safari", &format!("151.101.{i}.69"), 443, "tcp", 2, 1_900_000 - i * 140_000, 120_000, 500, 2200);
    }

    add(7, "Xcode", "17.253.144.20", 443, "tcp", 8, 94_000_000, 2_100_000, 600, 3100);
    add(1, "Xcode", "140.82.114.4", 22, "tcp", 3, 12_400_000, 4_800_000, 400, 2600);
    add(0, "Dropbox", "162.125.6.1", 443, "tcp", 14, 18_500_000, 24_200_000, 20, 1800);
    add(5, "Dropbox", "162.125.19.131", 443, "tcp", 6, 4_300_000, 9_600_000, 100, 3400);
    add(1, "com.apple.WebKit.Networking.VeryLongHelper", "23.215.0.138", 443, "tcp", 11, 28_400_000, 1_900_000, 80, 3100);
    add(2, "com.apple.WebKit.Networking.VeryLongHelper", "2001:db8:4a12::18", 443, "udp", 5, 6_200_000, 410_000, 240, 2100);
    add(5, "Photos", "17.248.192.44", 443, "tcp", 9, 4_100_000, 26_500_000, 120, 3300);
    add(0, "Music", "23.52.160.12", 443, "tcp", 4, 24_600_000, 320_000, 90, 1750);
    add(0, "Mail", "17.57.144.8", 443, "tcp", 7, 8_200_000, 1_400_000, 50, 1900);
    add(1, "Slack", "34.212.14.90", 443, "tcp", 5, 5_800_000, 1_100_000, 100, 3400);
    add(0, "apsd", "17.57.144.2", 5223, "tcp", 2, 1_400_000, 480_000, 10, 1950);
    add(1, "Terminal", "192.0.2.15", 22, "tcp", 2, 860_000, 420_000, 600, 2400);
    add(2, "Notes", "17.248.200.12", 443, "tcp", 3, 640_000, 280_000, 300, 1800);
    add(0, "mDNSResponder", "", 0, "udp", 0, 510_000, 240_000, 5, 1940);
    add(3, "Calendar", "17.248.201.4", 443, "tcp", 2, 320_000, 110_000, 400, 1200);
    add(2, "Finder", "192.168.1.50", 445, "tcp", 1, 210_000, 95_000, 500, 900);
    add(4, "bird", "17.248.198.11", 443, "tcp", 2, 160_000, 82_000, 200, 800);
    add(6, "cloudd", "17.248.199.7", 443, "tcp", 1, 92_000, 48_000, 100, 600);
    rows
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
    s.memory_pressure_percent = (38.0 + 4.0 * (t * 0.09).sin() + 7.0 * swell(60.0, 14.0)).clamp(0.0, 100.0);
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
    s.task_memory = s.top_memory.iter().map(|t| t.memory).sum::<u64>() + gb(3.4);
    s.top_disk = disk.into_iter().map(|(name, _, _)| task(name)).collect();
    s.top_network = network.into_iter().map(|(name, _, _)| task(name)).collect();
    s
}

/// Two made-up servers that answer, and one that doesn't.
pub fn apply_fleet(ui: &mut crate::ui::Ui) {
    let server = |name: &str, label: &str, icon, color| {
        let marker = Marker { label: label.into(), icon, color: Some(color) };
        ServerEntry { marker, ..ServerEntry::new(name) }
    };
    let mut config = ui.config.clone();
    config.servers = vec![
        server("prod-linux", "prod", MarkerIcon::Server, MarkerColor::Orange),
        server("mac-mini", "mini", MarkerIcon::Desktop, MarkerColor::Blue),
        server("staging", "stg", MarkerIcon::Cloud, MarkerColor::Purple),
    ];
    config.items.extend([
        Item::new(Metric::Cpu, Look::Value, Some("prod-linux".into())),
        Item::new(Metric::Memory, Look::Stacked, Some("prod-linux".into())),
        Item::new(Metric::Temperature, Look::Value, Some("staging".into())),
    ]);
    ui.configure(config);

    let refused = ServerState::Down(ssh::Trouble::Unreachable("Connection refused".into()));
    let stg = ServerSnapshot {
        state: refused,
        last_reading: Some(SystemTime::now() - Duration::from_secs(21 * 60)),
        ..ServerSnapshot::default()
    };
    let servers = BTreeMap::from([
        ("prod-linux".into(), demo_prod()),
        ("mac-mini".into(), demo_mini()),
        ("staging".into(), stg),
    ]);
    ui.receive_fleet(Arc::new(FleetSnapshot { servers, suggestions: vec!["gpu-box".into(), "nas".into()] }));
}

/// 120-sample history for `prod-linux` (Linux server: 64% CPU, 71°, 41 of 64 GB, no GPU, load 6.8, 43 days).
fn demo_prod() -> ServerSnapshot {
    const GB: u64 = 1 << 30;
    let peaks = |i: f32, pairs: &[(f32, f32, f32)]| -> f32 {
        pairs.iter().map(|&(x, w, a)| a * (-((i - x) / w).powi(2)).exp()).sum()
    };
    let jitter = |i: f32, k: f32| ((i * 1.31 + k * 8.0 + 3.0).sin() + (i * 3.45 + k * 3.0).sin() + (i * 0.21 - k + 3.0).sin()) * 0.4;
    let procs = [
        ("postgres", 212.4, 18 * GB),
        ("node", 96.1, 6 * GB),
        ("nginx", 31.0, 2 * GB),
        ("redis-server", 12.2, 11 * GB),
        ("sshd", 0.8, 128 << 20),
    ];
    let make_tasks = |scale: f32, by_mem: bool| {
        let mut list: Vec<Task> = procs
            .iter()
            .enumerate()
            .map(|(j, &(name, cpu, mem))| Task {
                pid: 400 + j as i32 * 17,
                cpu: (cpu * scale).max(0.1),
                memory: mem,
                disk_read: if j == 0 { 6_200_000.0 } else { 400_000.0 },
                disk_write: if j == 0 { 22_000_000.0 } else { 1_500_000.0 },
                net_down: if j == 2 { 8_400_000.0 } else { 1_200_000.0 },
                net_up: if j == 2 { 6_100_000.0 } else { 700_000.0 },
                name: name.into(),
            })
            .collect();
        if by_mem {
            list.sort_by(|a, b| b.memory.cmp(&a.memory));
        }
        list
    };
    let past: VecDeque<Arc<Snapshot>> = (0..HISTORY)
        .map(|idx| {
            let last = idx == HISTORY - 1;
            let i = idx as f32;
            let cpu = if last { 64.0 } else { (64.0 + jitter(i, 0.0) * 7.0 + peaks(i, &[(22.0, 7.0, 19.0), (70.0, 9.0, -22.0), (98.0, 5.0, 14.0)])).clamp(5.0, 99.0) };
            let temp = if last { 71.0 } else { (71.0 + jitter(i, 3.0) * 2.0 + peaks(i, &[(28.0, 12.0, 5.0), (74.0, 12.0, -6.0)])).clamp(40.0, 95.0) };
            let mem_used = if last { 41 * GB } else { ((41.0 + jitter(i, 1.0) * 0.6) * GB as f32) as u64 };
            let net_down = if last { 14_200_000.0 } else { ((14.2 + jitter(i, 4.0) * 2.4 + peaks(i, &[(40.0, 8.0, 3.0), (80.0, 5.0, -6.0)])).max(0.5)) * 1e6 };
            let net_up = if last { 9_800_000.0 } else { ((9.8 + jitter(i, 9.0) * 1.5).max(0.3)) * 1e6 };
            let disk_read = if last { 8_400_000.0 } else { ((8.4 + jitter(i, 5.0) * 1.6 + peaks(i, &[(55.0, 5.0, 6.0)])).max(0.3)) * 1e6 };
            let disk_write = if last { 30_000_000.0 } else { ((30.0 + jitter(i, 10.0) * 5.0 + peaks(i, &[(57.0, 6.0, 10.0)])).max(1.0)) * 1e6 };
            let scale = cpu / 64.0;
            Arc::new(Snapshot {
                cpu_usage: cpu,
                cpu_user: cpu * 0.78,
                cpu_system: cpu * 0.22,
                load: [6.8, 6.2, 5.9],
                cpu_temp: temp,
                temps: vec![Temp { name: "Package".into(), celsius: temp }, Temp { name: "NVMe".into(), celsius: 46.0 }],
                net_down,
                net_up,
                interfaces: vec![Interface { name: "eth0".into(), addresses: vec!["10.0.12.4".into()], down: net_down, up: net_up }],
                disk_read,
                disk_write,
                memory_total: 64 * GB,
                memory_used: mem_used,
                memory_app: 32 * GB,
                memory_wired: 6 * GB,
                memory_compressed: 3 * GB,
                memory_cached: 16 * GB,
                memory_pressure: 1,
                disk_total: 2_000_000_000_000,
                disk_free: 680_000_000_000,
                uptime_secs: 43 * 86400,
                task_total: 214,
                task_memory: 41 * GB,
                top_cpu: make_tasks(scale, false),
                top_memory: make_tasks(scale, true),
                top_disk: make_tasks(scale, false),
                top_network: make_tasks(scale, false),
                ..Snapshot::default()
            })
        })
        .collect();
    let now = minute_of(SystemTime::now());
    let prod_day: Vec<Minute> = (0..24 * 60)
        .rev()
        .map(|back| {
            let t = back as f32;
            let burst = |centre: f32, width: f32| (-((t - centre) / width).powi(2)).exp();
            let load = burst(180.0, 22.0) + 0.8 * burst(720.0, 35.0) + 0.6 * burst(1150.0, 18.0);
            let cpu = (38.0 + 10.0 * (t * 0.03).sin() + 48.0 * load).clamp(12.0, 96.0);
            Minute {
                at: now - back as u64 * 60,
                cpu: Some(cpu),
                cpu_peak: Some((cpu * 1.15).min(100.0)),
                memory: Some((58.0 + 4.0 * (t * 0.015).sin() + 12.0 * load).clamp(40.0, 88.0)),
                temperature: Some((60.0 + 4.0 * (t * 0.02).sin() + 18.0 * load).clamp(48.0, 88.0)),
                net_down: Some(9e6 + 1.4e7 * load),
                net_up: Some(6e6 + 8e6 * load),
                disk_read: Some(5e6 + 2.2e7 * load),
                disk_write: Some(1.6e7 + 4.5e7 * load),
                busiest: Some(if load > 0.25 { "postgres" } else { "node" }.into()),
                ..Minute::default()
            }
        })
        .collect();
    let prod_record = Record {
        incidents: vec![Incident {
            trouble: Trouble::Cpu,
            began: SystemTime::now() - Duration::from_secs(18 * 60),
            secs: 48.0,
            peak: 94.0,
            culprit: Some("postgres".into()),
            ongoing: false,
        }],
        ..Record::default()
    };
    let frame = Frame::new(past, prod_record, Arc::new(prod_day), None);
    ServerSnapshot {
        state: ServerState::Online,
        frame: Some(Arc::new(frame)),
        last_reading: Some(SystemTime::now()),
        interval_secs: 2,
        saves_history: Some(true),
        history_hours: 24,
        os: Some("linux".into()),
        ..ServerSnapshot::default()
    }
}

/// 120-sample history for `mac-mini` (Mac server: 14% CPU, 46% mem, 4% GPU, 44°, 7 W, 1000 rpm, 11 of 24 GB).
fn demo_mini() -> ServerSnapshot {
    const GB: u64 = 1 << 30;
    let peaks = |i: f32, pairs: &[(f32, f32, f32)]| -> f32 {
        pairs.iter().map(|&(x, w, a)| a * (-((i - x) / w).powi(2)).exp()).sum()
    };
    let jitter = |i: f32, k: f32| ((i * 1.31 + k * 8.0 + 5.0).sin() + (i * 3.45 + k * 5.0).sin() + (i * 0.21 - k + 5.0).sin()) * 0.4;
    let procs = [
        ("Plex Media Server", 6.2, 4 * GB),
        ("backupd", 4.1, 2 * GB),
        ("mds_stores", 2.0, 1400 << 20),
        ("WindowServer", 1.1, 900 << 20),
        ("Finder", 0.3, 420 << 20),
    ];
    let make_tasks = |by_mem: bool| {
        let mut list: Vec<Task> = procs
            .iter()
            .enumerate()
            .map(|(j, &(name, cpu, mem))| Task {
                pid: 500 + j as i32 * 13,
                cpu,
                memory: mem,
                disk_read: f32::NAN,
                disk_write: f32::NAN,
                net_down: f32::NAN,
                net_up: f32::NAN,
                name: name.into(),
            })
            .collect();
        if by_mem {
            list.sort_by(|a, b| b.memory.cmp(&a.memory));
        }
        list
    };
    let past: VecDeque<Arc<Snapshot>> = (0..HISTORY)
        .map(|idx| {
            let last = idx == HISTORY - 1;
            let i = idx as f32;
            let cpu = if last { 14.0 } else { (14.0 + jitter(i, 0.0) * 4.0 + peaks(i, &[(35.0, 5.0, 21.0), (88.0, 4.0, 12.0)])).clamp(2.0, 99.0) };
            let gpu = if last { 4.0 } else { (4.0 + jitter(i, 2.0) * 2.0 + peaks(i, &[(36.0, 5.0, 9.0)])).clamp(0.0, 99.0) };
            let temp = if last { 44.0 } else { (44.0 + jitter(i, 3.0)).clamp(30.0, 80.0) };
            let net_down = if last { 300_000.0 } else { ((0.3 + jitter(i, 4.0) * 0.15 + peaks(i, &[(60.0, 5.0, 4.0)])).max(0.05)) * 1e6 };
            let net_up = if last { 100_000.0 } else { ((0.1 + jitter(i, 9.0) * 0.05).max(0.02)) * 1e6 };
            let disk_read = if last { 400_000.0 } else { ((0.4 + jitter(i, 5.0) * 0.2 + peaks(i, &[(36.0, 6.0, 7.0)])).max(0.05)) * 1e6 };
            let disk_write = if last { 1_200_000.0 } else { ((1.2 + jitter(i, 10.0) * 0.6 + peaks(i, &[(90.0, 5.0, 6.0)])).max(0.1)) * 1e6 };
            Arc::new(Snapshot {
                cpu_usage: cpu,
                cpu_user: cpu * 0.7,
                cpu_system: cpu * 0.3,
                load: [1.4, 1.2, 1.1],
                gpu_usage: gpu,
                gpu_mhz: 650.0,
                gpu_memory: 420 << 20,
                gpu_watts: 0.9,
                cpu_temp: temp,
                gpu_temp: temp - 3.0,
                fans: vec![1000.0],
                system_watts: 7.0,
                net_down,
                net_up,
                disk_read,
                disk_write,
                memory_total: 24 * GB,
                memory_used: 11 * GB,
                memory_app: 7 * GB,
                memory_wired: 2 * GB,
                memory_compressed: 2 * GB,
                memory_pressure: 1,
                memory_pressure_percent: if last {
                    38.0
                } else {
                    (36.0 + jitter(i, 6.0) * 3.0 + peaks(i, &[(38.0, 9.0, 9.0), (88.0, 7.0, 6.0)])).clamp(20.0, 52.0)
                },
                disk_total: 1_000_000_000_000,
                disk_free: 490_000_000_000,
                uptime_secs: 12 * 86400,
                task_total: 318,
                task_memory: 11 * GB,
                top_cpu: make_tasks(false),
                top_memory: make_tasks(true),
                ..Snapshot::default()
            })
        })
        .collect();
    let mini_record = Record {
        incidents: vec![Incident {
            trouble: Trouble::Cpu,
            began: SystemTime::now() - Duration::from_secs(42 * 60),
            secs: 32.0,
            peak: 89.0,
            culprit: Some("backupd".into()),
            ongoing: false,
        }],
        ..Record::default()
    };
    let frame = Frame::new(past, mini_record, Arc::new(day()), Some(Arc::new(connections())));
    ServerSnapshot {
        state: ServerState::Online,
        frame: Some(Arc::new(frame)),
        last_reading: Some(SystemTime::now()),
        interval_secs: 2,
        saves_history: Some(true),
        history_hours: 24,
        os: Some("macos".into()),
        ..ServerSnapshot::default()
    }
}

/// Puts `prod-linux` into the Connecting state and views it.
pub fn apply_connecting(ui: &mut crate::ui::Ui) {
    apply_fleet(ui);
    let mut fleet = (*ui.fleet).clone();
    fleet.servers.insert("prod-linux".into(), ServerSnapshot { state: ServerState::Connecting, ..ServerSnapshot::default() });
    ui.receive_fleet(Arc::new(fleet));
    ui.view(Some("prod-linux".into()));
}

/// Puts `staging` into the Untrusted host key state and views it.
pub fn apply_untrusted(ui: &mut crate::ui::Ui) {
    apply_fleet(ui);
    let mut fleet = (*ui.fleet).clone();
    let key = ssh::HostKey {
        fingerprint: "256 SHA256:k4p9mN7vQ2xR8tL3wY6zB1cF5hJ0dE2aS9uK4gP8nM0 [10.0.0.12]:22 (ED25519)".into(),
        lines: Vec::new(),
        known_hosts: "/tmp/known_hosts".into(),
    };
    fleet.servers.insert("staging".into(), ServerSnapshot { state: ServerState::Down(ssh::Trouble::Untrusted(key)), ..ServerSnapshot::default() });
    ui.receive_fleet(Arc::new(fleet));
    ui.view(Some("staging".into()));
}

/// Six configured servers to exercise the switcher's overflow "More" menu.
pub fn apply_six_servers(ui: &mut crate::ui::Ui) {
    apply_fleet(ui);
    let extra = |name: &str, label: &str, icon, color| {
        let marker = Marker { label: label.into(), icon, color: Some(color) };
        ServerEntry { marker, ..ServerEntry::new(name) }
    };
    let mut config = ui.config.clone();
    config.servers.extend([
        extra("gpu-box", "gpu-box", MarkerIcon::Cpu, MarkerColor::Green),
        extra("nas", "nas", MarkerIcon::Drive, MarkerColor::Teal),
        extra("build-eu", "build-eu", MarkerIcon::Terminal, MarkerColor::Pink),
    ]);
    ui.configure(config);
    let mut fleet = (*ui.fleet).clone();
    fleet.servers.insert("gpu-box".into(), demo_mini());
    fleet.servers.insert("nas".into(), demo_prod());
    fleet.servers.insert("build-eu".into(), ServerSnapshot { state: ServerState::Connecting, ..ServerSnapshot::default() });
    ui.receive_fleet(Arc::new(fleet));
}

/// Adds battery readings to every sample on this Mac.
pub fn apply_battery(ui: &mut crate::ui::Ui) {
    let Some(frame) = &ui.frame else { return };
    let past: VecDeque<Arc<Snapshot>> = (0..frame.samples())
        .rev()
        .map(|b| {
            let mut s = frame.back(b).clone();
            s.battery_present = 1;
            s.battery_percent = 84.0;
            s.battery_charging = 0;
            s.battery_minutes = 260;
            s.battery_health = 96.0;
            s.battery_cycles = 142;
            s.battery_watts = 11.4;
            Arc::new(s)
        })
        .collect();
    ui.receive(Arc::new(Frame::new(past, frame.record.clone(), frame.day.clone(), frame.connections.clone())));
}

/// Strips GPU, temperatures, fans and power readings to verify missing-sensor fallbacks.
pub fn apply_missing_sensors(ui: &mut crate::ui::Ui) {
    let Some(frame) = &ui.frame else { return };
    let past: VecDeque<Arc<Snapshot>> = (0..frame.samples())
        .rev()
        .map(|b| {
            let mut s = frame.back(b).clone();
            s.gpu_usage = f32::NAN;
            s.gpu_mhz = f32::NAN;
            s.gpu_temp = f32::NAN;
            s.gpu_watts = f32::NAN;
            s.cpu_temp = f32::NAN;
            s.temps.clear();
            s.fans.clear();
            s.system_watts = f32::NAN;
            s.cpu_watts = f32::NAN;
            Arc::new(s)
        })
        .collect();
    ui.receive(Arc::new(Frame::new(past, frame.record.clone(), frame.day.clone(), frame.connections.clone())));
}

/// Fills memory to 86% with heavy swap and compressed memory for high/critical pressure snaps.
pub fn apply_memory_pressure(ui: &mut crate::ui::Ui, pressure: u32) {
    const GB: f32 = (1u64 << 30) as f32;
    let gb = |v: f32| (v * GB) as u64;
    let Some(frame) = &ui.frame else { return };
    let heavy = [
        ("Xcode", 8.1, 12.4), ("Safari", 4.2, 31.5), ("WindowServer", 2.6, 22.8), ("Photos", 2.1, 0.6),
        ("clang", 1.7, 96.6), ("Mail", 1.4, 0.4), ("Music", 1.2, 0.6), ("Finder", 0.9, 0.9),
        ("Notes", 0.8, 0.4), ("Calendar", 0.6, 0.8), ("Terminal", 0.5, 2.2), ("Dock", 0.3, 0.1),
    ];
    let tasks: Vec<Task> = heavy
        .into_iter()
        .map(|(name, mem, cpu)| {
            let pid = name.bytes().fold(7, |sum, b| (sum * 31 + i32::from(b)) % 1900);
            Task { pid, cpu, memory: gb(mem), disk_read: 0.0, disk_write: 0.0, net_down: 0.0, net_up: 0.0, name: name.into() }
        })
        .collect();
    let task_memory = tasks.iter().map(|t| t.memory).sum::<u64>() + gb(25.5);
    let past: VecDeque<Arc<Snapshot>> = (0..frame.samples())
        .rev()
        .map(|b| {
            let mut s = frame.back(b).clone();
            let t = (frame.samples() - 1 - b) as f32;
            let pct = if b == 0 { 86.25 } else { 82.0 + 4.0 * t / frame.samples() as f32 + 0.5 * (t * 1.7).sin() };
            s.memory_total = 32 << 30;
            s.memory_app = gb(12.0);
            s.memory_wired = gb(4.8);
            s.memory_compressed = gb(10.8);
            s.memory_cached = gb(3.6);
            s.memory_used = if b == 0 { s.memory_app + s.memory_wired + s.memory_compressed } else { (s.memory_total as f32 * pct / 100.0) as u64 };
            s.swap_used = gb(6.0);
            s.swap_total = gb(8.0);
            let frac = t / (frame.samples().saturating_sub(1).max(1)) as f32;
            let (p_pct, p_level) = match pressure {
                1 => (if b == 0 { 46.0 } else { (38.0 + 10.0 * frac + 2.0 * (t * 0.14).sin()).clamp(25.0, 54.0) }, 1),
                2 => {
                    let v = if b == 0 { 68.0 } else { (48.0 + 22.0 * frac + 2.5 * (t * 0.15).sin()).clamp(42.0, 75.0) };
                    (v, if b == 0 || v >= 58.0 { 2 } else { 1 })
                }
                4 => {
                    let v = if b == 0 { 89.0 } else { (50.0 + 41.0 * frac + 2.0 * (t * 0.16).sin()).clamp(45.0, 93.0) };
                    (v, if b == 0 || v >= 82.0 { 4 } else if v >= 58.0 { 2 } else { 1 })
                }
                other => (f32::NAN, other),
            };
            s.memory_pressure = p_level;
            s.memory_pressure_percent = p_pct;
            s.task_memory = task_memory;
            s.top_memory = tasks.clone();
            Arc::new(s)
        })
        .collect();
    ui.receive(Arc::new(Frame::new(past, frame.record.clone(), frame.day.clone(), frame.connections.clone())));
}
