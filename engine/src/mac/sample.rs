//! macOS: takes one sample of the machine. `Reader` reads every counter. `Ledger` compares them with
//! the ones before, and is pure, so tests hand it counters of their own.

use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::ptr::null_mut;

use super::apple::Entry;
use super::process;
use super::report::{Clocks, Report, Reporter};
use super::smc::{self, Sensor, Smc, code, sensor_of};
use crate::decode::{Disk, Load, ProcessCounters, Traffic, advance, interface_rates, per_second, percent, process_rates};
use crate::machine::active_interfaces;
use crate::snapshot::{Core, Snapshot, Task, Temp, top};

/// What this Mac has.
#[derive(Clone, Default)]
struct Hardware {
    /// One core kind per logical CPU: `E`, `P` or `M`.
    kinds: Vec<u8>,
    clocks: Clocks,
}

struct RawTask {
    pid: i32,
    memory: u64,
    counters: ProcessCounters,
}

/// One of a process's connections to the GPU driver.
struct GpuClient {
    pid: i32,
    name: String,
    /// What the GPU has spent on its open command queues.
    busy_ns: u64,
}

/// Activity Monitor's breakdown.
struct Memory {
    app: u64,
    wired: u64,
    compressed: u64,
    cached: u64,
}

struct Battery {
    /// Current and most charge, whose ratio is the percentage macOS shows.
    charge: [i64; 2],
    /// What it held when new, and holds now, in mAh.
    capacity: [i64; 2],
    cycles: i64,
    millivolts: i64,
    milliamps: i64,
    charging: bool,
    plugged_in: bool,
    minutes: i64,
}

/// Every counter at one moment, as the Mac reports it: totals since boot, not rates.
struct Raw {
    /// The raw monotonic clock, which keeps running through sleep.
    now_ns: u64,
    /// User, system, idle and nice ticks of each CPU.
    ticks: Vec<[u32; 4]>,
    load: [f32; 3],
    report: Option<Report>,
    /// Every sensor's reading by group, unpowered ones included.
    temps: [Vec<f32>; 6],
    system_watts: f32,
    fans: Vec<f32>,
    memory: Option<Memory>,
    memory_total: u64,
    /// Total and used.
    swap: [u64; 2],
    pressure: u32,
    pressure_level: Option<i32>,
    traffic: Traffic,
    interface_traffic: HashMap<String, Traffic>,
    active_interfaces: Vec<(String, Vec<String>)>,
    disk: Disk,
    /// Total and free.
    space: [u64; 2],
    /// The driver's GPU utilization in percent, and the system memory it has in use.
    gpu: Option<[i64; 2]>,
    battery: Option<Battery>,
    /// `None` when processes weren't asked for.
    tasks: Option<Vec<RawTask>>,
    /// By registry id, and read only along with processes.
    gpu_clients: HashMap<u64, GpuClient>,
    /// Every process, including those of other users that can't be inspected.
    task_total: u64,
}

pub struct Sampler {
    reader: Reader,
    ledger: Ledger,
}

impl Sampler {
    pub fn new() -> Self {
        let (reader, hardware) = Reader::open();
        Self { reader, ledger: Ledger { hardware, before: None, tasks: None } }
    }

    pub fn sample(&mut self, with_tasks: bool) -> Snapshot { self.sample_with_net(with_tasks, None) }

    pub fn sample_with_net(&mut self, with_tasks: bool, net: Option<&HashMap<i32, Traffic>>) -> Snapshot {
        let raw = self.reader.read(&self.ledger.hardware.kinds, with_tasks, net);
        let mut s = self.ledger.take(raw);
        // A name costs a call, so only the ranked have theirs looked up. The GPU driver gave those of
        // other users, which macOS doesn't tell.
        let lists = [&mut s.top_cpu, &mut s.top_memory, &mut s.top_gpu, &mut s.top_disk, &mut s.top_network];
        for t in lists.into_iter().flatten().filter(|t| t.name.is_empty()) {
            t.name = process::name(t.pid);
        }
        s
    }
}

unsafe extern "C" {
    static mach_task_self_: u32;
    fn mach_host_self() -> u32;
    fn clock_gettime_nsec_np(clock: u32) -> u64;
}

/// The handles a sample reads through.
struct Reader {
    host: u32,
    reporter: Option<Reporter>,
    smc: Option<Smc>,
    sensors: [Vec<smc::Code>; 6],
    fans: u32,
}

impl Reader {
    fn open() -> (Self, Hardware) {
        // SAFETY: gives this process a right it keeps for good.
        let host = unsafe { mach_host_self() };
        let smc = Smc::open();
        let mut sensors: [Vec<smc::Code>; 6] = std::array::from_fn(|_| Vec::new());
        for key in smc.iter().flat_map(Smc::keys) {
            if let Some(kind) = sensor_of(key) {
                sensors[kind as usize].push(key);
            }
        }
        // One digit names a fan.
        let fans = smc.as_ref().map_or(0.0, |s| s.read(code(b"FNum"))) as u32;
        let hardware = Hardware { kinds: core_kinds(cpu_ticks(host).len()), clocks: Clocks::read() };
        (Self { host, reporter: Reporter::open(), smc, sensors, fans: fans.min(10) }, hardware)
    }

    fn read(&mut self, kinds: &[u8], with_tasks: bool, net: Option<&HashMap<i32, Traffic>>) -> Raw {
        let smc = |key| self.smc.as_ref().map_or(f32::NAN, |s| s.read(key));
        let pids = if with_tasks { process::pids() } else { Vec::new() };
        let task = |pid| {
            let c = process::counted(pid)?;
            let net = net.map(|by_pid| by_pid.get(&pid).copied().unwrap_or_default());
            Some(RawTask {
                pid,
                memory: c.memory,
                counters: ProcessCounters { start: c.start, cpu_ns: c.cpu_ns, disk: Some(c.disk), net },
            })
        };
        // SAFETY: the struct is only numbers.
        let swap = sysctl(c"vm.swapusage", unsafe { std::mem::zeroed::<libc::xsw_usage>() });
        let level = sysctl(c"kern.memorystatus_level", i32::MIN);
        let (traffic, interface_traffic) = traffic(&interfaces());
        Raw {
            // SAFETY: takes and returns a number.
            now_ns: unsafe { clock_gettime_nsec_np(libc::CLOCK_MONOTONIC_RAW) },
            ticks: cpu_ticks(self.host),
            load: load_average(),
            temps: std::array::from_fn(|i| self.sensors[i].iter().copied().map(smc).collect()),
            system_watts: smc(code(b"PSTR")),
            // "F0Ac": fan 0's actual speed.
            fans: (0..self.fans).map(|i| smc(code(b"F0Ac") + (i << 16))).collect(),
            report: self.reporter.as_mut().and_then(|r| r.read(kinds)),
            memory: memory(self.host),
            memory_total: sysctl(c"hw.memsize", 0),
            swap: [swap.xsu_total, swap.xsu_used],
            pressure: sysctl(c"kern.memorystatus_vm_pressure_level", 0),
            pressure_level: (level != i32::MIN).then_some(level),
            traffic,
            interface_traffic,
            active_interfaces: active_interfaces(),
            disk: disk(),
            space: space(),
            gpu: gpu(),
            battery: battery(),
            task_total: pids.len() as u64,
            tasks: with_tasks.then(|| pids.into_iter().filter_map(task).collect()),
            gpu_clients: if with_tasks { gpu_clients() } else { HashMap::new() },
        }
    }
}

/// A named kernel value, or `missing`. `T` is a number or a struct of them.
fn sysctl<T: Copy>(name: &CStr, missing: T) -> T {
    let (mut value, mut size) = (missing, size_of::<T>());
    // SAFETY: at most `size` bytes are written, over plain numbers.
    let failed = unsafe { libc::sysctlbyname(name.as_ptr(), (&raw mut value).cast(), &mut size, null_mut(), 0) };
    if failed == 0 && size == size_of::<T>() { value } else { missing }
}

fn cpu_ticks(host: u32) -> Vec<[u32; 4]> {
    let (mut cpus, mut info, mut count) = (0, null_mut(), 0);
    // SAFETY: the kernel gives `count` words, which are copied out and then freed.
    unsafe {
        if libc::host_processor_info(host, libc::PROCESSOR_CPU_LOAD_INFO, &mut cpus, &mut info, &mut count) != 0 {
            return Vec::new();
        }
        let words = std::slice::from_raw_parts(info.cast::<u32>(), count as usize);
        let ticks = words.as_chunks::<4>().0.to_vec();
        libc::vm_deallocate(mach_task_self_, info as libc::vm_address_t, size_of_val(words));
        ticks
    }
}

/// Core kinds by logical CPU, from the device tree's `cluster-type`.
fn core_kinds(cpus: usize) -> Vec<u8> {
    let mut kinds = vec![b'P'; cpus];
    for cpu in Entry::at(c"IODeviceTree:/cpus").iter().flat_map(|e| e.children(c"IODeviceTree")) {
        let Some(about) = cpu.properties() else { continue };
        let slot = about.number(c"logical-cpu-id").and_then(|id| kinds.get_mut(usize::try_from(id).ok()?));
        if let (Some(slot), Some(kind)) = (slot, about.data(c"cluster-type").first()) {
            *slot = *kind;
        }
    }
    kinds
}

fn load_average() -> [f32; 3] {
    let mut load = [0.0; 3];
    // SAFETY: writes at most three numbers.
    if unsafe { libc::getloadavg(load.as_mut_ptr(), 3) } == 3 { load.map(|v| v as f32) } else { [f32::NAN; 3] }
}

fn memory(host: u32) -> Option<Memory> {
    // SAFETY: the struct is only numbers, and `count` is its size in words.
    let vm = unsafe {
        let mut vm: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = (size_of_val(&vm) / 4) as u32;
        if libc::host_statistics64(host, libc::HOST_VM_INFO64, (&raw mut vm).cast(), &mut count) != 0 {
            return None;
        }
        vm
    };
    let page: u64 = sysctl(c"hw.pagesize", 0);
    let bytes = |pages: u32| u64::from(pages) * page;
    Some(Memory {
        app: advance(bytes(vm.internal_page_count), bytes(vm.purgeable_count)),
        wired: bytes(vm.wire_count),
        compressed: bytes(vm.compressor_page_count),
        cached: bytes(vm.external_page_count) + bytes(vm.purgeable_count),
    })
}

/// The kernel's list of network interfaces, each with its counters.
fn interfaces() -> Vec<u8> {
    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    // Interfaces can appear between a sizing call and the read, so start roomy and grow.
    for size in [32 << 10, 128 << 10, 512 << 10, 2 << 20] {
        let (mut dump, mut len) = (vec![0u8; size], size);
        let out = dump.as_mut_ptr().cast::<c_void>();
        // SAFETY: at most `len` bytes are written, which is the size of the buffer.
        if unsafe { libc::sysctl(mib.as_mut_ptr(), mib.len() as u32, out, &mut len, null_mut(), 0) } == 0 {
            dump.truncate(len);
            return dump;
        }
    }
    Vec::new()
}

/// Totals the physical (`en`) and cellular (`pdp_ip`) interfaces, and records every interface's
/// counters. Tunnels, bridges and AirDrop's links carry bytes those already counted.
fn traffic(dump: &[u8]) -> (Traffic, HashMap<String, Traffic>) {
    // Offsets into `struct if_msghdr2`, and into the `struct sockaddr_dl` that follows it.
    const BYTES_IN: usize = 96;
    const BYTES_OUT: usize = 104;
    const ADDRESS: usize = size_of::<libc::if_msghdr2>();
    const NAME_LEN: usize = ADDRESS + 5;
    const NAME: usize = ADDRESS + 8;
    let mut sum = Traffic::default();
    let mut by_name = HashMap::new();
    let mut rest = dump;
    while let [a, b, _, kind, ..] = *rest {
        let size = u16::from_le_bytes([a, b]).into();
        let Some(message) = rest.get(..size).filter(|m| m.len() >= 4) else { break };
        let word = |at: usize| u64::from_le_bytes(message[at..at + 8].try_into().expect("eight bytes"));
        let name = message.get(NAME..).filter(|_| i32::from(kind) == libc::RTM_IFINFO2);
        if let Some(name) = name.and_then(|n| n.get(..message[NAME_LEN].into())) {
            let link = Traffic { down: word(BYTES_IN), up: word(BYTES_OUT) };
            if name.starts_with(b"en") || name.starts_with(b"pd") {
                sum.down += link.down;
                sum.up += link.up;
            }
            by_name.insert(String::from_utf8_lossy(name).into_owned(), link);
        }
        rest = &rest[size..];
    }
    (sum, by_name)
}

/// Sums two statistics over every service of a class. `None` when no service has them.
fn sum_stats(class: &CStr, dictionary: &CStr, [a, b]: [&CStr; 2]) -> Option<[i64; 2]> {
    let stats = Entry::services(class).filter_map(|e| e.property(dictionary));
    stats.filter_map(|d| Some([d.number(a)?, d.number(b).unwrap_or(0)])).reduce(|x, y| [x[0] + y[0], x[1] + y[1]])
}

/// Bytes read and written by every block device since boot.
fn disk() -> Disk {
    let [read, written] =
        sum_stats(c"IOBlockStorageDriver", c"Statistics", [c"Bytes (Read)", c"Bytes (Write)"]).unwrap_or_default();
    Disk { read: read.max(0) as u64, written: written.max(0) as u64 }
}

fn gpu() -> Option<[i64; 2]> {
    sum_stats(c"IOAccelerator", c"PerformanceStatistics", [c"Device Utilization %", c"In use system memory"])
}

/// The driver tells who opened each client, such as "pid 622, WindowServer", for every user.
fn gpu_clients() -> HashMap<u64, GpuClient> {
    // Clients aren't registered services, so only their parent leads to them.
    let clients = Entry::services(c"IOAccelerator").flat_map(|e| e.children(c"IOService"));
    let read = |e: Entry| {
        let creator = e.property(c"IOUserClientCreator")?.text();
        let (pid, name) = creator.strip_prefix("pid ")?.split_once(", ")?;
        let queues = e.property(c"AppUsage")?.items();
        let busy_ns = queues.iter().filter_map(|q| q.number(c"accumulatedGPUTime")).map(|ns| ns.max(0) as u64).sum();
        Some((e.id(), GpuClient { pid: pid.parse().ok()?, name: name.to_owned(), busy_ns }))
    };
    clients.filter_map(read).collect()
}

fn space() -> [u64; 2] {
    // SAFETY: the struct is only numbers and bytes, and the path is NUL-terminated.
    unsafe {
        let mut fs: libc::statfs = std::mem::zeroed();
        if libc::statfs(c"/".as_ptr(), &mut fs) != 0 {
            return [0; 2];
        }
        [fs.f_blocks, fs.f_bavail].map(|blocks| blocks * u64::from(fs.f_bsize))
    }
}

fn battery() -> Option<Battery> {
    let about = Entry::services(c"AppleSmartBattery").next()?.properties()?;
    let number = |key| about.number(key).unwrap_or(0);
    if number(c"BatteryInstalled") == 0 {
        return None;
    }
    let holds = Some(number(c"NominalChargeCapacity")).filter(|&v| v > 0).unwrap_or_else(|| number(c"AppleRawMaxCapacity"));
    Some(Battery {
        charge: [number(c"CurrentCapacity"), number(c"MaxCapacity")],
        capacity: [number(c"DesignCapacity"), holds],
        cycles: number(c"CycleCount"),
        millivolts: number(c"Voltage"),
        milliamps: number(c"Amperage"),
        charging: number(c"IsCharging") != 0,
        plugged_in: number(c"ExternalConnected") != 0,
        minutes: number(c"TimeRemaining"),
    })
}

/// The mean of sensors, leaving out readings no working chip would give: unpowered ones answer 0.
fn mean_celsius(all: impl IntoIterator<Item = f32>) -> f32 {
    let (mut sum, mut count) = (0.0f64, 0usize);
    for c in all {
        if (5.0..130.0).contains(&c) {
            sum += f64::from(c);
            count += 1;
        }
    }
    if count == 0 { f32::NAN } else { (sum / count as f64) as f32 }
}

/// Kernel tick counters are 32-bit and wrap after about 497 days of uptime.
fn load_between(now: &[u32; 4], before: &[u32; 4]) -> Load {
    let [user, system, idle, nice] = std::array::from_fn(|i| u64::from(now[i].wrapping_sub(before[i])));
    Load { user: user + nice, system, idle }
}

/// The counters a rate is measured from.
struct Before {
    now_ns: u64,
    ticks: Vec<[u32; 4]>,
    traffic: Traffic,
    interface_traffic: HashMap<String, Traffic>,
    disk: Disk,
}

/// Each process's counters, and when they were read. Processes may be asked for less often than
/// everything else, so they keep their own clock.
struct TasksBefore {
    now_ns: u64,
    seen: HashMap<i32, ProcessCounters>,
    gpu_clients: HashMap<u64, GpuClient>,
}

struct Ledger {
    hardware: Hardware,
    before: Option<Before>,
    tasks: Option<TasksBefore>,
}

impl Ledger {
    fn take(&mut self, raw: Raw) -> Snapshot {
        let [swap_total, swap_used] = raw.swap;
        let [disk_total, disk_free] = raw.space;
        let cpu_temp = mean_celsius(
            raw.temps[Sensor::PCores as usize].iter().chain(&raw.temps[Sensor::ECores as usize]).copied(),
        );
        let gpu_temp = mean_celsius(raw.temps[Sensor::Gpu as usize].iter().copied());
        let temps = Sensor::ALL
            .into_iter()
            .filter_map(|kind| {
                let celsius = mean_celsius(raw.temps[kind as usize].iter().copied());
                celsius.is_finite().then(|| Temp { name: kind.name().to_owned(), celsius })
            })
            .collect();
        let mut s = Snapshot {
            load: raw.load,
            cpu_temp,
            gpu_temp,
            temps,
            system_watts: raw.system_watts,
            memory_total: raw.memory_total,
            memory_pressure: raw.pressure,
            memory_pressure_percent: raw.pressure_level.map_or(f32::NAN, |v| (100 - v).clamp(0, 100) as f32),
            swap_total,
            swap_used,
            disk_total,
            disk_free,
            uptime_secs: raw.now_ns / 1_000_000_000,
            task_total: raw.task_total,
            ..Snapshot::default()
        };
        let kinds = self.hardware.kinds.iter().copied().chain(std::iter::repeat(b'P'));
        s.cores = raw.ticks.iter().zip(kinds).map(|(_, kind)| Core { kind: kind.into(), usage: f32::NAN, mhz: f32::NAN }).collect();
        s.interfaces = interface_rates(
            &raw.active_interfaces,
            &raw.interface_traffic,
            self.before.as_ref().map(|b| (&b.interface_traffic, advance(raw.now_ns, b.now_ns))),
        );
        if let Some(before) = &self.before {
            before.rates(&raw, &self.hardware.clocks, &mut s);
        }
        s.fans = raw.fans;
        if let Some(m) = &raw.memory {
            s.memory_used = m.app + m.wired + m.compressed;
            (s.memory_app, s.memory_wired, s.memory_compressed, s.memory_cached) = (m.app, m.wired, m.compressed, m.cached);
        }
        if let Some([busy, memory]) = raw.gpu {
            // The driver counts only the time the GPU was powered, so an idle desktop can read 60%. It
            // stands in when IOReport has no residency.
            if s.gpu_usage.is_nan() {
                s.gpu_usage = busy as f32;
            }
            s.gpu_memory = memory.max(0) as u64;
        }
        if let Some(b) = &raw.battery {
            b.describe(&mut s);
        }
        if let Some(tasks) = raw.tasks {
            self.rank(raw.now_ns, tasks, raw.gpu_clients, &mut s);
        }
        self.before = Some(Before {
            now_ns: raw.now_ns,
            ticks: raw.ticks,
            traffic: raw.traffic,
            interface_traffic: raw.interface_traffic,
            disk: raw.disk,
        });
        s
    }

    /// Ranks processes by CPU, memory footprint, disk and network. macOS refuses the details of
    /// other users' processes, so those are counted in `task_total` and ranked only by GPU.
    fn rank(&mut self, now_ns: u64, tasks: Vec<RawTask>, gpu_clients: HashMap<u64, GpuClient>, s: &mut Snapshot) {
        let span = self.tasks.as_ref().map_or(0, |b| advance(now_ns, b.now_ns));
        let mut on_gpu: HashMap<i32, (u64, &str)> = HashMap::new();
        if let Some(before) = &self.tasks {
            for (id, client) in &gpu_clients {
                // One that wasn't there before did all its work since.
                let was = before.gpu_clients.get(id).map_or(0, |b| b.busy_ns);
                on_gpu.entry(client.pid).or_insert((0, &client.name)).0 += advance(client.busy_ns, was);
            }
        }
        let gpu = |pid| on_gpu.get(&pid).map_or(f32::NAN, |&(ns, _)| percent(ns, span));
        let mut ranked: Vec<Task> = tasks
            .iter()
            .map(|t| {
                let before = self.tasks.as_ref().and_then(|b| b.seen.get(&t.pid).copied());
                let r = process_rates(t.counters, before, span);
                Task {
                    pid: t.pid,
                    cpu: r.cpu,
                    gpu: gpu(t.pid),
                    memory: t.memory,
                    disk_read: r.disk_read,
                    disk_write: r.disk_write,
                    net_down: r.net_down,
                    net_up: r.net_up,
                    name: String::new(),
                }
            })
            .collect();
        s.rank(&ranked);
        let seen: HashMap<_, _> = tasks.into_iter().map(|t| (t.pid, t.counters)).collect();
        ranked.extend(on_gpu.iter().filter(|(pid, _)| !seen.contains_key(pid)).map(|(&pid, &(_, name))| Task {
            pid,
            cpu: f32::NAN,
            gpu: gpu(pid),
            memory: 0,
            disk_read: f32::NAN,
            disk_write: f32::NAN,
            net_down: f32::NAN,
            net_up: f32::NAN,
            name: name.to_owned(),
        }));
        s.top_gpu = top(&ranked, |t| f64::from(t.gpu));
        self.tasks = Some(TasksBefore { now_ns, seen, gpu_clients });
    }
}

impl Before {
    /// Fills in what takes two samples to know.
    fn rates(&self, raw: &Raw, clocks: &Clocks, s: &mut Snapshot) {
        let span = advance(raw.now_ns, self.now_ns);
        let mut all = Load::default();
        for ((core, now), before) in s.cores.iter_mut().zip(&raw.ticks).zip(&self.ticks) {
            let l = load_between(now, before);
            core.usage = l.busy_percent();
            all = Load { user: all.user + l.user, system: all.system + l.system, idle: all.idle + l.idle };
        }
        s.cpu_user = percent(all.user, all.total());
        s.cpu_system = percent(all.system, all.total());
        s.cpu_usage = s.cpu_user + s.cpu_system;
        s.net_down = per_second(advance(raw.traffic.down, self.traffic.down), span);
        s.net_up = per_second(advance(raw.traffic.up, self.traffic.up), span);
        s.disk_read = per_second(advance(raw.disk.read, self.disk.read), span);
        s.disk_write = per_second(advance(raw.disk.written, self.disk.written), span);

        let Some(report) = &raw.report else { return };
        for (core, states) in s.cores.iter_mut().zip(&report.cores) {
            core.mhz = states.average_mhz(if core.kind == 'E' { &clocks.efficiency } else { &clocks.performance });
        }
        let gpu = Load { user: report.gpu.busy(), system: 0, idle: report.gpu.idle };
        if gpu.total() > 0 {
            s.gpu_usage = gpu.busy_percent();
        }
        s.gpu_mhz = report.gpu.average_mhz(&clocks.gpu);
        let watts = |nanojoules: Option<u64>| nanojoules.map_or(f32::NAN, |nj| per_second(nj, span) / 1e9);
        (s.cpu_watts, s.gpu_watts) = (watts(report.cpu_energy), watts(report.gpu_energy));
    }
}

impl Battery {
    fn describe(&self, s: &mut Snapshot) {
        let ratio = |part: i64, whole: i64| if whole > 0 { (part as f64 * 100.0 / whole as f64) as f32 } else { f32::NAN };
        s.battery_present = 1;
        s.battery_percent = ratio(self.charge[0], self.charge[1]);
        let [design, holds] = self.capacity;
        if holds > 0 && design > 0 {
            s.battery_health = ratio(holds, design).min(100.0);
        }
        s.battery_cycles = u32::try_from(self.cycles).unwrap_or(0);
        s.battery_watts = (self.millivolts as f64 * self.milliamps as f64 / 1e6) as f32;
        s.battery_charging = if self.charging { 1 } else if self.plugged_in { 2 } else { 0 };
        // 65535 means "still estimating".
        s.battery_minutes = u32::try_from(self.minutes).ok().filter(|&m| m < 65535).unwrap_or(0);
    }
}

#[cfg(test)]
mod tests {
    use super::super::report::States;
    use super::*;

    fn seconds(n: u64) -> u64 { n * 1_000_000_000 }

    /// A Mac that reports next to nothing.
    fn raw(at: u64) -> Raw {
        Raw {
            now_ns: seconds(at),
            ticks: vec![[0; 4]; 2],
            load: [f32::NAN; 3],
            report: None,
            temps: std::array::from_fn(|_| Vec::new()),
            system_watts: f32::NAN,
            fans: Vec::new(),
            memory: None,
            memory_total: 0,
            swap: [0; 2],
            pressure: 0,
            pressure_level: None,
            traffic: Traffic::default(),
            interface_traffic: HashMap::new(),
            active_interfaces: Vec::new(),
            disk: Disk::default(),
            space: [0; 2],
            gpu: None,
            battery: None,
            tasks: None,
            gpu_clients: HashMap::new(),
            task_total: 0,
        }
    }

    /// One efficiency core and one performance core. E cores run at 1 and 2 GHz, P cores at 3 GHz and
    /// the GPU at 500 MHz.
    fn two_cores() -> Ledger {
        let clocks = Clocks { efficiency: vec![1_000_000, 2_000_000], performance: vec![3_000_000], gpu: vec![500_000] };
        Ledger { hardware: Hardware { kinds: b"EP".to_vec(), clocks }, before: None, tasks: None }
    }

    #[test]
    fn the_first_sample_has_no_rates_and_the_second_has_them() {
        let mut mac = two_cores();
        let first = mac.take(Raw {
            ticks: vec![[100, 100, 800, 0], [500, 0, 500, 0]],
            traffic: Traffic { down: 1000, up: 500 },
            interface_traffic: HashMap::from([("en0".into(), Traffic { down: 1000, up: 500 })]),
            active_interfaces: vec![("en0".into(), vec!["192.168.1.5".into()])],
            disk: Disk { read: 4096, written: 0 },
            // Joules since the subscription opened moments ago, but the span would run from boot.
            report: Some(Report { cpu_energy: Some(3_000_000), ..Report::default() }),
            ..raw(10)
        });
        assert_eq!(first.cores.iter().map(|c| c.kind).collect::<String>(), "EP");
        assert!(first.cpu_usage.is_nan() && first.cores[1].usage.is_nan() && first.cpu_watts.is_nan());
        assert!(first.net_down.is_nan() && first.disk_read.is_nan());
        assert_eq!((first.interfaces.len(), first.interfaces[0].name.as_str()), (1, "en0"));
        assert!(first.interfaces[0].down.is_nan() && first.interfaces[0].up.is_nan());
        let second = mac.take(Raw {
            // E core: 10 user, 10 system, 80 idle. P core: 50 user, 50 idle.
            ticks: vec![[110, 110, 880, 0], [550, 0, 550, 0]],
            traffic: Traffic { down: 5000, up: 500 },
            interface_traffic: HashMap::from([("en0".into(), Traffic { down: 5000, up: 500 })]),
            active_interfaces: vec![("en0".into(), vec!["192.168.1.5".into()])],
            disk: Disk { read: 8192, written: 0 },
            ..raw(12)
        });
        assert_eq!((second.cores[0].usage, second.cores[1].usage), (20.0, 50.0));
        assert_eq!((second.cpu_user, second.cpu_system, second.cpu_usage), (30.0, 5.0, 35.0));
        assert_eq!((second.net_down, second.net_up, second.disk_read, second.uptime_secs), (2000.0, 0.0, 2048.0, 12));
        assert_eq!((second.interfaces[0].down, second.interfaces[0].up), (2000.0, 0.0));
    }

    #[test]
    fn ticks_survive_the_32_bit_wrap() {
        let l = load_between(&[4, 110, 1080, 0], &[4_294_967_290, 100, 1000, 0]);
        assert_eq!(l, Load { user: 10, system: 10, idle: 80 });
    }

    #[test]
    fn a_reused_pid_does_not_show_as_a_cpu_spike() {
        let mut mac = two_cores();
        let task = |pid, start, cpu_ns| RawTask {
            pid,
            memory: 0,
            counters: ProcessCounters { start, cpu_ns, disk: None, net: None },
        };
        mac.take(Raw { tasks: Some(vec![task(7, 100, 1000), task(8, 50, 0)]), ..raw(1) });
        // Pid 7 is a new process that has run for a long time already. Pid 8 ran half of the second.
        let after = mac.take(Raw { tasks: Some(vec![task(7, 900, seconds(10)), task(8, 50, 500_000_000)]), ..raw(2) });
        let top: Vec<_> = after.top_cpu.iter().map(|t| (t.pid, t.cpu)).collect();
        assert_eq!(top, [(8, 50.0)]);
    }

    #[test]
    fn process_disk_and_network_rates_rank_and_handle_vanished_or_uncounted_pids() {
        let mut mac = two_cores();
        let task = |pid, start, disk, net| RawTask {
            pid,
            memory: 100,
            counters: ProcessCounters { start, cpu_ns: 0, disk, net },
        };
        let first = mac.take(Raw {
            tasks: Some(vec![
                task(10, 1, Some(Disk { read: 1000, written: 500 }), Some(Traffic { down: 200, up: 400 })),
                task(11, 2, Some(Disk { read: 0, written: 0 }), Some(Traffic { down: 5000, up: 100 })),
                task(12, 3, Some(Disk { read: 100, written: 100 }), Some(Traffic { down: 100, up: 100 })),
            ]),
            ..raw(10)
        });
        assert!(first.top_disk.is_empty() && first.top_network.is_empty());
        assert!(first.top_memory[0].disk_read.is_nan() && first.top_memory[0].net_down.is_nan());

        // Pid 12 vanished; pid 13 is new; pid 11 closed a connection so its net down dropped.
        let second = mac.take(Raw {
            tasks: Some(vec![
                task(10, 1, Some(Disk { read: 5000, written: 1500 }), Some(Traffic { down: 600, up: 400 })),
                task(11, 2, Some(Disk { read: 0, written: 1000 }), Some(Traffic { down: 1000, up: 1100 })),
                task(13, 4, Some(Disk { read: 9000, written: 9000 }), Some(Traffic { down: 9000, up: 9000 })),
            ]),
            ..raw(12)
        });
        assert_eq!(
            second.top_disk.iter().map(|t| (t.pid, t.disk_read, t.disk_write)).collect::<Vec<_>>(),
            [(10, 2000.0, 500.0), (11, 0.0, 500.0)]
        );
        assert_eq!(
            second.top_network.iter().map(|t| (t.pid, t.net_down, t.net_up)).collect::<Vec<_>>(),
            [(11, 0.0, 500.0), (10, 200.0, 0.0)]
        );
        let newbie = second.top_memory.iter().find(|t| t.pid == 13).unwrap();
        assert!(newbie.disk_read.is_nan() && newbie.net_down.is_nan());

        // Without nettop, every network rate is null and top_network is empty, while disk stays.
        let no_net = mac.take(Raw {
            tasks: Some(vec![task(10, 1, Some(Disk { read: 9000, written: 1500 }), None)]),
            ..raw(14)
        });
        assert!(no_net.top_network.is_empty());
        assert_eq!(no_net.top_disk[0].disk_read, 2000.0);
        assert!(no_net.top_disk[0].net_down.is_nan() && no_net.top_disk[0].net_up.is_nan());
    }

    #[test]
    fn gpu_time_adds_up_by_process_even_for_one_only_the_gpu_driver_knows() {
        let mut mac = two_cores();
        let sample = |at, clients: &[(u64, i32, u64)]| Raw {
            tasks: Some(vec![RawTask { pid: 7, memory: 100, counters: ProcessCounters::default() }]),
            gpu_clients: clients.iter().map(|&(id, pid, busy_ns)| (id, GpuClient { pid, name: format!("app {pid}"), busy_ns })).collect(),
            ..raw(at)
        };
        let first = mac.take(sample(1, &[(1, 7, seconds(50)), (2, 7, 0), (3, 90, seconds(9))]));
        assert!(first.top_gpu.is_empty() && first.top_memory[0].gpu.is_nan());

        // Pid 7 has two clients. Pid 90 belongs to another user. Pid 91's client is new, and pid 92 is idle.
        let half = seconds(1) / 2;
        let clients = [(1, 7, seconds(50) + half), (2, 7, half), (3, 90, seconds(9) + 3 * half), (4, 91, half / 2), (5, 92, 0)];
        let second = mac.take(sample(3, &clients));
        assert_eq!(second.top_gpu.iter().map(|t| (t.pid, t.gpu)).collect::<Vec<_>>(), [(90, 75.0), (7, 50.0), (91, 12.5)]);
        assert!(second.top_gpu[0].cpu.is_nan() && second.top_gpu[0].memory == 0 && second.top_gpu[0].name == "app 90");
        assert_eq!((second.top_memory.len(), second.top_memory[0].gpu, second.task_memory), (1, 50.0, 100));
    }

    #[test]
    fn missing_hardware_reads_as_missing_never_zero() {
        let mut mac = two_cores();
        mac.take(raw(1));
        let s = mac.take(raw(2));
        for v in [s.cpu_temp, s.gpu_temp, s.system_watts, s.gpu_usage, s.gpu_mhz, s.cpu_watts, s.cores[0].mhz, s.memory_pressure_percent] {
            assert!(v.is_nan());
        }
        assert!(s.fans.is_empty() && s.battery_present == 0);
    }

    #[test]
    fn memory_pressure_percent_inverts_and_clamps_memorystatus_level() {
        let mut mac = two_cores();
        assert_eq!(mac.take(Raw { pressure_level: Some(49), ..raw(1) }).memory_pressure_percent, 51.0);
        assert_eq!(mac.take(Raw { pressure_level: Some(120), ..raw(2) }).memory_pressure_percent, 0.0);
        assert_eq!(mac.take(Raw { pressure_level: Some(-5), ..raw(3) }).memory_pressure_percent, 100.0);
        assert!(mac.take(raw(4)).memory_pressure_percent.is_nan());
    }

    #[test]
    fn unpowered_sensors_are_left_out_of_the_temperature() {
        assert_eq!(mean_celsius([0.0, 40.0, 50.0, -20.0, f32::NAN]), 45.0);
        assert!(mean_celsius([0.0]).is_nan());
    }

    #[test]
    fn temps_group_in_order_skip_unpowered_and_keep_cpu_temp_combined() {
        let mut mac = two_cores();
        let mut temps: [Vec<f32>; 6] = std::array::from_fn(|_| Vec::new());
        temps[Sensor::PCores as usize] = vec![60.0, 60.0, 60.0, 0.0];
        temps[Sensor::ECores as usize] = vec![40.0];
        temps[Sensor::Gpu as usize] = vec![50.0, f32::NAN];
        temps[Sensor::Ssd as usize] = vec![35.0, 39.0];
        // Battery has only an unpowered reading and must be left out.
        temps[Sensor::Battery as usize] = vec![0.0];
        temps[Sensor::Wifi as usize] = vec![42.0];
        let s = mac.take(Raw { temps, ..raw(1) });
        assert_eq!(
            s.temps,
            [
                Temp { name: "P cores".into(), celsius: 60.0 },
                Temp { name: "E cores".into(), celsius: 40.0 },
                Temp { name: "GPU".into(), celsius: 50.0 },
                Temp { name: "SSD".into(), celsius: 37.0 },
                Temp { name: "Wi-Fi".into(), celsius: 42.0 },
            ]
        );
        // Three P-core sensors at 60 and one E-core at 40 average to 55, not (60 + 40) / 2.
        assert_eq!((s.cpu_temp, s.gpu_temp), (55.0, 50.0));
    }

    #[test]
    fn clocks_gpu_use_and_power_come_from_time_in_each_state() {
        let mut mac = two_cores();
        mac.take(raw(1));
        let states = |idle, active: &[u64]| States { idle, active: active.to_vec() };
        let report = Report {
            cores: vec![states(900, &[50, 50]), states(0, &[100])],
            gpu: states(300, &[100]),
            cpu_energy: Some(6_000_000_000),
            gpu_energy: Some(1_000_000_000),
        };
        let s = mac.take(Raw { report: Some(report), gpu: Some([60, 4096]), ..raw(3) });
        assert_eq!((s.cores[0].mhz, s.cores[1].mhz, s.gpu_mhz), (1500.0, 3000.0, 500.0));
        // Residency wins over the driver's 60%, which counts only powered time.
        assert_eq!((s.gpu_usage, s.cpu_watts, s.gpu_watts, s.gpu_memory), (25.0, 3.0, 0.5, 4096));
        // Without IOReport the driver's figure stands in.
        assert_eq!(mac.take(Raw { gpu: Some([60, 0]), ..raw(4) }).gpu_usage, 60.0);
    }

    #[test]
    fn network_traffic_counts_physical_links_once() {
        let interface = |name: &str, down: u8, up: u8| {
            let mut m = vec![0u8; 180];
            (m[0], m[3], m[96], m[104], m[165]) = (180, 18, down, up, name.len() as u8);
            m[168..168 + name.len()].copy_from_slice(name.as_bytes());
            m
        };
        let dump = [("lo0", 9, 9), ("en0", 100, 20), ("utun3", 90, 15), ("en7", 5, 1)].map(|(n, d, u)| interface(n, d, u)).concat();
        let (total, by_name) = traffic(&dump);
        assert_eq!(total, Traffic { down: 105, up: 21 });
        assert_eq!(by_name.get("utun3"), Some(&Traffic { down: 90, up: 15 }));
        assert_eq!(by_name.get("en0"), Some(&Traffic { down: 100, up: 20 }));
        // A record cut short ends the walk instead of reading past it.
        assert_eq!(traffic(&dump[..400]).0, Traffic { down: 100, up: 20 });
    }

    #[test]
    fn a_discharging_laptop_battery() {
        let mut b = Battery {
            charge: [80, 100],
            capacity: [6000, 5400],
            cycles: 212,
            millivolts: 12000,
            milliamps: -1500,
            charging: false,
            plugged_in: false,
            minutes: 245,
        };
        let mut s = Snapshot::default();
        b.describe(&mut s);
        assert_eq!((s.battery_percent, s.battery_health, s.battery_watts), (80.0, 90.0, -18.0));
        assert_eq!((s.battery_cycles, s.battery_minutes, s.battery_charging), (212, 245, 0));
        (b.plugged_in, b.minutes) = (true, 65535);
        b.describe(&mut s);
        assert_eq!((s.battery_minutes, s.battery_charging), (0, 2));
    }
}
