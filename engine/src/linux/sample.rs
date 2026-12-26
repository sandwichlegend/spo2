//! Takes one sample from the text files under `/proc` and `/sys`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::{Duration, Instant};

use super::parse::{self, is_numbered};
use super::system::processes;
use crate::decode::{Disk, Load, ProcessCounters, Traffic, advance, interface_rates, per_second, percent, process_rates};
use crate::machine::active_interfaces;
use crate::snapshot::{Core, Snapshot, Task, Temp};

/// Hardware is looked for again this often. A server that starts with the computer can be up before
/// a driver is, and a network card can come later.
const LOOK_AGAIN: Duration = Duration::from_secs(300);

fn text(path: impl AsRef<Path>) -> String { fs::read_to_string(path).unwrap_or_default() }

fn value<T: FromStr>(path: impl AsRef<Path>) -> Option<T> { text(path).trim().parse().ok() }

/// The names in a folder, sorted.
fn names(folder: impl AsRef<Path>) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries.filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort();
    names
}

/// Those that are real devices.
fn devices(folder: &str) -> HashSet<String> {
    names(folder).into_iter().filter(|name| Path::new(folder).join(name).join("device").exists()).collect()
}

/// Where this computer's readings are.
#[derive(Default)]
struct Hardware {
    efficiency_cores: HashSet<u32>,
    cards: HashSet<String>,
    disks: HashSet<String>,
    cpu_temps: Vec<PathBuf>,
    temps: Vec<(String, PathBuf)>,
    fans: Vec<PathBuf>,
    /// The device folder of the graphics card with the most memory, if its driver tells how busy it is.
    gpu: Option<PathBuf>,
    gpu_temp: Option<PathBuf>,
    /// The energy counter of each processor, and where it starts again from 0.
    energy: Vec<(PathBuf, u64)>,
    /// The power of an AMD chip with graphics built in.
    chip_power: Option<PathBuf>,
}

impl Hardware {
    fn find() -> Self {
        let mut hw = Self {
            efficiency_cores: parse::cpu_list(&text("/sys/devices/cpu_atom/cpus")),
            cards: devices("/sys/class/net"),
            disks: devices("/sys/block"),
            ..Self::default()
        };
        for name in names("/sys/class/hwmon") {
            hw.add_monitor(&Path::new("/sys/class/hwmon").join(name));
        }
        hw.find_gpu();
        for name in names("/sys/class/powercap").iter().filter(|n| is_numbered(n, "intel-rapl:", "")) {
            let folder = Path::new("/sys/class/powercap").join(name);
            let counter = folder.join("energy_uj");
            if text(folder.join("name")).starts_with("package") && value::<u64>(&counter).is_some() {
                hw.energy.push((counter, value(folder.join("max_energy_range_uj")).unwrap_or(0)));
            }
        }
        hw
    }

    fn add_monitor(&mut self, folder: &Path) {
        let files = names(folder);
        // The sensors whose label passes, or the first one.
        let sensors = |wanted: fn(&str) -> bool| {
            let labels = files.iter().filter(|f| f.starts_with("temp")).filter_map(|f| f.strip_suffix("_label"));
            let labelled = labels.filter(|f| wanted(text(folder.join(format!("{f}_label"))).trim()));
            let mut found: Vec<PathBuf> = labelled.map(|f| folder.join(format!("{f}_input"))).collect();
            found.retain(|path| value::<i64>(path).is_some());
            if found.is_empty() {
                found.extend(Some(folder.join("temp1_input")).filter(|path| value::<i64>(path).is_some()));
            }
            found
        };
        match text(folder.join("name")).trim() {
            "k10temp" => self.cpu_temps.extend(sensors(|label| label == "Tctl").into_iter().take(1)),
            "coretemp" => self.cpu_temps.extend(sensors(|label| label.starts_with("Package id"))),
            // Only a chip with graphics built in has this rail. A card's power is not the computer's.
            "amdgpu" if self.chip_power.is_none() && text(folder.join("in1_label")).trim() == "vddnb" => {
                let files = ["power1_average", "power1_input"].map(|f| folder.join(f));
                self.chip_power = files.into_iter().find(|path| value::<u64>(path).is_some());
            }
            _ => {}
        }
        let fans = files.iter().filter(|f| is_numbered(f, "fan", "_input")).map(|f| folder.join(f));
        self.fans.extend(fans.filter(|path| value::<u64>(path).is_some()));
        self.temps.extend(parse::hwmon_sensors(folder));
    }

    fn find_gpu(&mut self) {
        let cards = names("/sys/class/drm").into_iter().filter(|n| is_numbered(n, "card", ""));
        let folders = cards.map(|name| Path::new("/sys/class/drm").join(name).join("device"));
        let working = folders.filter(|f| value::<u64>(f.join("gpu_busy_percent")).is_some());
        // Of two alike, the first.
        let largest = working.min_by_key(|f| std::cmp::Reverse(value::<u64>(f.join("mem_info_vram_total")).unwrap_or(0)));
        let Some(gpu) = largest else { return };
        let monitors = gpu.join("hwmon");
        let monitor = names(&monitors).into_iter().find(|n| n.starts_with("hwmon"));
        self.gpu_temp = monitor.map(|n| monitors.join(n).join("temp1_input"));
        self.gpu = Some(gpu);
    }

    /// The energy counters now, in microjoules.
    fn read_energy(&self) -> HashMap<PathBuf, u64> {
        self.energy.iter().filter_map(|(path, _)| Some((path.clone(), value(path)?))).collect()
    }
}

/// The counters a rate is measured from.
struct Before {
    at: Instant,
    total: Option<Load>,
    cores: HashMap<u32, Load>,
    traffic: Traffic,
    interface_traffic: HashMap<String, Traffic>,
    disk: Disk,
    energy: HashMap<PathBuf, u64>,
}

pub struct Sampler {
    hardware: Hardware,
    looked: Instant,
    before: Option<Before>,
    tasks: Option<TasksBefore>,
}

/// Each process's counters, and when they were read.
struct TasksBefore {
    at: Instant,
    seen: HashMap<i32, ProcessCounters>,
}

fn load_between(now: Load, before: Load) -> Load {
    Load {
        user: advance(now.user, before.user),
        system: advance(now.system, before.system),
        idle: advance(now.idle, before.idle),
    }
}

impl Sampler {
    pub fn new() -> Self { Self { hardware: Hardware::find(), looked: Instant::now(), before: None, tasks: None } }

    #[cfg(target_os = "linux")]
    pub fn sample_with_net(&mut self, with_tasks: bool, _: Option<&HashMap<i32, Traffic>>) -> Snapshot {
        self.sample(with_tasks)
    }

    pub fn sample(&mut self, with_tasks: bool) -> Snapshot {
        if self.looked.elapsed() >= LOOK_AGAIN {
            (self.hardware, self.looked) = (Hardware::find(), Instant::now());
        }
        let hw = &self.hardware;
        let at = Instant::now();
        let (total, cores) = parse::cpu_loads(&text("/proc/stat"));
        let by_iface = parse::interface_traffic(&text("/proc/net/dev"));
        let traffic = parse::total_traffic(&by_iface, &hw.cards);
        let active = active_interfaces();
        let now = Before {
            at,
            total,
            cores: cores.iter().copied().collect(),
            traffic,
            interface_traffic: by_iface,
            disk: parse::disk(&text("/proc/diskstats"), &hw.disks),
            energy: hw.read_energy(),
        };
        let kind = |id| if hw.efficiency_cores.contains(id) { 'E' } else { 'P' };
        let memory = parse::memory(&text("/proc/meminfo"));
        let pressure = text("/proc/pressure/memory");
        let [disk_total, disk_free] = space();
        let celsius = |path: &PathBuf| value::<i64>(path).map(|v| v as f32 / 1000.0);
        let mut s = Snapshot {
            cores: cores.iter().map(|(id, _)| Core { kind: kind(id), usage: f32::NAN, mhz: f32::NAN }).collect(),
            load: parse::load_average(&text("/proc/loadavg")),
            uptime_secs: parse::uptime(&text("/proc/uptime")),
            memory_total: memory.total,
            memory_used: memory.used,
            memory_app: memory.app,
            memory_wired: memory.wired,
            memory_cached: memory.cached,
            memory_pressure: parse::memory_pressure(&pressure),
            memory_pressure_percent: parse::memory_pressure_percent(&pressure),
            swap_total: memory.swap_total,
            swap_used: memory.swap_used,
            disk_total,
            disk_free,
            cpu_temp: hw.cpu_temps.iter().filter_map(celsius).fold(f32::NAN, f32::max),
            temps: hw
                .temps
                .iter()
                .filter_map(|(name, path)| Some(Temp { name: name.clone(), celsius: celsius(path)? }))
                .collect(),
            fans: hw.fans.iter().filter_map(value).collect(),
            gpu_temp: hw.gpu_temp.as_ref().and_then(celsius).unwrap_or(f32::NAN),
            ..Snapshot::default()
        };
        if let Some(gpu) = &hw.gpu {
            s.gpu_usage = value(gpu.join("gpu_busy_percent")).unwrap_or(f32::NAN);
            s.gpu_memory = value(gpu.join("mem_info_vram_used")).unwrap_or(0);
        }
        s.interfaces = interface_rates(
            &active,
            &now.interface_traffic,
            self.before.as_ref().map(|b| (&b.interface_traffic, (now.at - b.at).as_nanos() as u64)),
        );
        if let Some(before) = &self.before {
            now.rates(before, hw, &cores, &mut s);
        }
        if hw.energy.is_empty()
            && let Some(microwatts) = hw.chip_power.as_ref().and_then(value::<u64>)
        {
            s.cpu_watts = (microwatts as f64 / 1e6) as f32;
        }
        s.system_watts = s.cpu_watts;
        self.before = Some(now);
        if with_tasks {
            self.rank(at, &mut s);
        }
        s
    }

    fn rank(&mut self, now: Instant, s: &mut Snapshot) {
        let all = processes();
        let span = self.tasks.as_ref().map_or(0, |b| (now - b.at).as_nanos() as u64);
        let mut seen = HashMap::with_capacity(all.len());
        let tasks: Vec<Task> = all
            .iter()
            .map(|p| {
                let disk = fs::read_to_string(format!("/proc/{}/io", p.pid)).ok().and_then(|t| parse::process_io(&t));
                let counters = ProcessCounters { start: p.start, cpu_ns: p.cpu_ns, disk, net: None };
                let before = self.tasks.as_ref().and_then(|b| b.seen.get(&p.pid).copied());
                let r = process_rates(counters, before, span);
                seen.insert(p.pid, counters);
                Task {
                    pid: p.pid,
                    cpu: r.cpu,
                    gpu: f32::NAN,
                    memory: p.memory,
                    disk_read: r.disk_read,
                    disk_write: r.disk_write,
                    net_down: r.net_down,
                    net_up: r.net_up,
                    name: p.name.clone(),
                }
            })
            .collect();
        s.task_total = all.len() as u64;
        s.rank(&tasks);
        self.tasks = Some(TasksBefore { at: now, seen });
    }
}

impl Before {
    /// Fills in what takes two samples to know.
    fn rates(&self, before: &Self, hw: &Hardware, cores: &[(u32, Load)], s: &mut Snapshot) {
        let span = (self.at - before.at).as_nanos() as u64;
        if let (Some(now), Some(before)) = (self.total, before.total) {
            let all = load_between(now, before);
            s.cpu_user = percent(all.user, all.total());
            s.cpu_system = percent(all.system, all.total());
            s.cpu_usage = s.cpu_user + s.cpu_system;
        }
        for (core, (id, now)) in s.cores.iter_mut().zip(cores) {
            if let Some(before) = before.cores.get(id) {
                core.usage = load_between(*now, *before).busy_percent();
            }
        }
        s.net_down = per_second(advance(self.traffic.down, before.traffic.down), span);
        s.net_up = per_second(advance(self.traffic.up, before.traffic.up), span);
        s.disk_read = per_second(advance(self.disk.read, before.disk.read), span);
        s.disk_write = per_second(advance(self.disk.written, before.disk.written), span);
        let used = hw.energy.iter().filter_map(|(path, range)| {
            Some(parse::energy_between(*self.energy.get(path)?, *before.energy.get(path)?, *range))
        });
        if let Some(microjoules) = used.reduce(|a, b| a + b) {
            s.cpu_watts = per_second(microjoules, span) / 1e6;
        }
    }
}

/// Total and free bytes of the main disk.
fn space() -> [u64; 2] {
    // SAFETY: the struct is only numbers, and the path is NUL-terminated.
    unsafe {
        let mut fs: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c"/".as_ptr(), &mut fs) != 0 {
            return [0; 2];
        }
        [fs.f_blocks * fs.f_frsize, fs.f_bavail * fs.f_frsize]
    }
}
