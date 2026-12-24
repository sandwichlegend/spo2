//! Made-up readings for pictures of the app.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{Core, Interface, Snapshot, Task, Temp, known};
use crate::config::{Item, Look, MarkerColor, MarkerIcon, Metric, ServerConfig};
use crate::connections::Connection;
use crate::fleet::{FleetSnapshot, ServerSnapshot, ServerState};
use crate::frame::{Frame, HISTORY};
use crate::history::{AppRate, Minute, minute_of};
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
        Minute {
            at: now - back as u64 * 60,
            cpu: Some(cpu), cpu_peak: Some((cpu * 1.3 + 6.0).min(100.0)), gpu: Some(6.0 + 8.0 * noise(2.0) + 30.0 * busy),
            memory: Some(48.0 + 4.0 * (t * 0.01).sin() + 18.0 * busy), temperature: Some(45.0 + 3.0 * noise(3.0) + 36.0 * busy),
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

/// Sample fleet state for headless snapshots of the Servers and Menu Bar pages.
pub fn apply_fleet(ui: &mut crate::ui::Ui) {
    let mut prod = ServerConfig::new("prod-linux");
    prod.marker.label = "prod".into();
    prod.marker.icon = MarkerIcon::Server;
    prod.marker.color = Some(MarkerColor::Orange);

    let mut mini = ServerConfig::new("mac-mini");
    mini.marker.label = "mini".into();
    mini.marker.icon = MarkerIcon::Desktop;
    mini.marker.color = Some(MarkerColor::Blue);

    let mut staging = ServerConfig::new("staging");
    staging.marker.label = "stg".into();
    staging.marker.icon = MarkerIcon::Cloud;
    staging.marker.color = Some(MarkerColor::Purple);

    let mut cfg = ui.config.clone();
    cfg.servers = vec![prod, mini, staging];
    cfg.items.push(Item::for_server(Metric::Cpu, Look::Value, Some("prod-linux".into())));
    cfg.items.push(Item::for_server(Metric::Memory, Look::Stacked, Some("prod-linux".into())));
    cfg.items.push(Item::for_server(Metric::Temperature, Look::Value, Some("staging".into())));
    ui.configure(cfg);

    let prod_frame = Arc::new(Frame::new(
        VecDeque::from([Arc::new(Snapshot {
            cpu_usage: 64.0,
            cpu_temp: 71.0,
            memory_total: 64 << 30,
            memory_used: 41 << 30,
            ..Snapshot::default()
        })]),
        Record::default(),
        Arc::default(),
        None,
    ));
    let mini_frame = Arc::new(Frame::new(
        VecDeque::from([Arc::new(Snapshot {
            cpu_usage: 14.0,
            cpu_temp: 44.0,
            memory_total: 24 << 30,
            memory_used: 11 << 30,
            ..Snapshot::default()
        })]),
        Record::default(),
        Arc::default(),
        None,
    ));
    let servers = BTreeMap::from([
        (
            "prod-linux".into(),
            ServerSnapshot {
                state: ServerState::Online,
                frame: Some(prod_frame),
                power_step: None,
                note: None,
            },
        ),
        (
            "mac-mini".into(),
            ServerSnapshot {
                state: ServerState::Online,
                frame: Some(mini_frame),
                power_step: None,
                note: None,
            },
        ),
        (
            "staging".into(),
            ServerSnapshot {
                state: ServerState::Offline { reason: "Connection refused".into() },
                frame: None,
                power_step: None,
                note: None,
            },
        ),
    ]);
    ui.receive_fleet(Arc::new(FleetSnapshot {
        servers,
        suggestions: vec!["gpu-box".into(), "nas".into()],
    }));
}
