//! What the files under `/proc` and `/sys` say.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::decode::{Disk, Load, Traffic, advance};
use crate::processes::{Process, name_or_pid};

/// The kernel counts CPU time for programs in hundredths of a second, on every machine.
const TICK_NS: u64 = 10_000_000;
const PAGE: u64 = 4096;

/// 0 when it isn't a number.
fn number(word: Option<&str>) -> u64 { word.and_then(|w| w.parse().ok()).unwrap_or(0) }

/// `/proc/PID/stat`. The name sits in brackets and may itself hold spaces and brackets.
pub fn process(stat: &str) -> Option<Process> {
    let (pid, rest) = stat.split_once('(')?;
    let (name, rest) = rest.rsplit_once(')')?;
    let words: Vec<&str> = rest.split_whitespace().collect();
    let word = |at: usize| words.get(at).copied();
    let pid = pid.trim().parse().ok()?;
    Some(Process {
        pid,
        parent: word(1)?.parse().ok()?,
        start: word(19)?.parse().ok()?,
        cpu_ns: (number(word(11)) + number(word(12))) * TICK_NS,
        memory: 0,
        energy_nj: 0,
        name: name_or_pid(name.as_bytes(), pid),
    })
}

/// `/proc/PID/statm`: what the process holds alone. Files and memory it shares would be counted once
/// for every process that has them, as with a compiler's workers.
pub fn own_memory(statm: &str) -> u64 {
    let mut words = statm.split_whitespace().skip(1);
    let resident = number(words.next());
    advance(resident, number(words.next())) * PAGE
}

/// `/proc/PID/io`: bytes fetched from and sent to storage.
pub fn process_io(text: &str) -> Option<Disk> {
    let field = |name: &str| {
        text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?.trim().parse().ok()
    };
    Some(Disk { read: field("read_bytes")?, written: field("write_bytes")? })
}

/// A list of CPUs, such as "8-10,14".
pub fn cpu_list(text: &str) -> HashSet<u32> {
    let mut all = HashSet::new();
    for part in text.trim().split(',') {
        let (low, high) = part.split_once('-').unwrap_or((part, part));
        if let (Ok(low), Ok(high)) = (low.trim().parse::<u32>(), high.trim().parse()) {
            all.extend(low..=high);
        }
    }
    all
}

/// `/proc/stat`: the total, and each CPU by its number. Those that are offline aren't there.
pub fn cpu_loads(text: &str) -> (Option<Load>, Vec<(u32, Load)>) {
    let (mut total, mut cores) = (None, Vec::new());
    for line in text.lines().map_while(|l| l.strip_prefix("cpu")) {
        let (cpu, counts) = line.split_once(' ').unwrap_or((line, ""));
        let mut counts = counts.split_whitespace();
        // The two after these, for guests, are already in the first two.
        let [user, nice, system, idle, waiting, irq, softirq, steal] = std::array::from_fn(|_| number(counts.next()));
        let load = Load { user: user + nice, system: system + irq + softirq + steal, idle: idle + waiting };
        if cpu.is_empty() {
            total = Some(load);
        } else if let Ok(id) = cpu.parse() {
            cores.push((id, load));
        }
    }
    (total, cores)
}

pub fn load_average(text: &str) -> [f32; 3] {
    let mut words = text.split_whitespace();
    std::array::from_fn(|_| words.next().and_then(|w| w.parse().ok()).unwrap_or(f32::NAN))
}

/// Whole seconds since the computer started.
pub fn uptime(text: &str) -> u64 { number(text.split(['.', ' ']).next()) }

#[derive(Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub used: u64,
    pub app: u64,
    pub wired: u64,
    pub cached: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

/// `/proc/meminfo`, which counts in kilobytes.
pub fn memory(text: &str) -> Memory {
    let bytes = |name: &str| {
        let value = text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':'));
        number(value.and_then(|v| v.split_whitespace().next())) * 1024
    };
    let (total, swap_total) = (bytes("MemTotal"), bytes("SwapTotal"));
    Memory {
        total,
        used: advance(total, bytes("MemAvailable")),
        app: bytes("AnonPages"),
        wired: bytes("SUnreclaim") + bytes("KernelStack") + bytes("PageTables"),
        cached: advance(bytes("Buffers") + bytes("Cached") + bytes("SReclaimable"), bytes("Shmem")),
        swap_total,
        swap_used: advance(swap_total, bytes("SwapFree")),
    }
}

fn psi_avg10(text: &str, who: &str) -> Option<f64> {
    let mut words = text.lines().map(str::split_whitespace).find_map(|mut l| (l.next() == Some(who)).then_some(l))?;
    words.find_map(|w| w.strip_prefix("avg10="))?.parse().ok()
}

/// `/proc/pressure/memory`, on macOS's scale: 4 when all work waited for memory in 10% of the last
/// ten seconds, 2 when some did, 1 when neither, and 0 when it doesn't say.
pub fn memory_pressure(text: &str) -> u32 {
    let (some, full) = (psi_avg10(text, "some"), psi_avg10(text, "full"));
    match (some.unwrap_or(0.0), full.unwrap_or(0.0)) {
        _ if some.is_none() && full.is_none() => 0,
        (_, full) if full >= 10.0 => 4,
        (some, _) if some >= 10.0 => 2,
        _ => 1,
    }
}

/// The `avg10` percentage from the `some` line of `/proc/pressure/memory`, or NaN when absent.
pub fn memory_pressure_percent(text: &str) -> f32 {
    psi_avg10(text, "some").map_or(f32::NAN, |v| (v as f32).clamp(0.0, 100.0))
}

/// `/proc/net/dev`, by interface name.
pub fn interface_traffic(text: &str) -> HashMap<String, Traffic> {
    let mut by_name = HashMap::new();
    // A name may hold a colon, and a large counter touches the one after the name.
    for (name, counts) in text.lines().filter_map(|l| l.rsplit_once(':')) {
        let mut counts = counts.split_whitespace();
        let down = number(counts.next());
        let up = number(counts.nth(7));
        by_name.insert(name.trim().to_owned(), Traffic { down, up });
    }
    by_name
}

/// Totals the network cards from `/proc/net/dev`. Without any, totals everything but the loopback.
pub fn total_traffic(by_name: &HashMap<String, Traffic>, cards: &HashSet<String>) -> Traffic {
    let mut sum = Traffic::default();
    for (name, link) in by_name {
        if if cards.is_empty() { name == "lo" } else { !cards.contains(name) } {
            continue;
        }
        sum.down += link.down;
        sum.up += link.up;
    }
    sum
}

/// `/proc/diskstats`, over whole disks. It counts in sectors of 512 bytes.
pub fn disk(text: &str, disks: &HashSet<String>) -> Disk {
    let mut sum = Disk::default();
    for line in text.lines() {
        let mut words = line.split_whitespace().skip(2);
        if words.next().is_some_and(|name| disks.contains(name)) {
            sum.read += number(words.nth(2)) * 512;
            sum.written += number(words.nth(3)) * 512;
        }
    }
    sum
}

/// How far an energy counter moved. It starts again from 0 after `range`.
pub fn energy_between(now: u64, before: u64, range: u64) -> u64 {
    if now < before && before < range && now <= range { range - before + now } else { advance(now, before) }
}

/// Whether `name` is `prefix`, a number, and `suffix`.
pub fn is_numbered(name: &str, prefix: &str, suffix: &str) -> bool {
    let middle = name.strip_prefix(prefix).and_then(|n| n.strip_suffix(suffix));
    middle.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Every readable temperature sensor in one `/sys/class/hwmon/hwmonN` folder, named by its label or
/// by the chip's name when it has none.
pub fn hwmon_sensors(folder: &Path) -> Vec<(String, PathBuf)> {
    let chip = fs::read_to_string(folder.join("name")).unwrap_or_default();
    let chip = chip.trim();
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut numbered: Vec<(u32, String)> = entries
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let num = name.strip_prefix("temp")?.strip_suffix("_input")?.parse().ok()?;
            Some((num, name))
        })
        .collect();
    numbered.sort_by_key(|(num, _)| *num);
    numbered
        .into_iter()
        .filter_map(|(num, file)| {
            let input = folder.join(file);
            fs::read_to_string(&input).ok()?.trim().parse::<i64>().ok()?;
            let label = fs::read_to_string(folder.join(format!("temp{num}_label"))).unwrap_or_default();
            let label = label.trim();
            let name = if !label.is_empty() {
                label
            } else if !chip.is_empty() {
                chip
            } else {
                folder.file_name().and_then(|n| n.to_str()).unwrap_or("temp")
            };
            Some((name.to_owned(), input))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> HashSet<String> { names.iter().map(|&n| n.to_owned()).collect() }

    #[test]
    fn a_process_name_may_hold_brackets_and_spaces() {
        let p = process("42 (a (b) c) S 7 1 1 0 -1 0 0 0 0 0 30 12 0 0 20 0 1 0 999 1000 5 0 0").unwrap();
        assert_eq!((p.pid, p.parent, p.start, p.cpu_ns, p.name.as_str()), (42, 7, 999, 420_000_000, "a (b) c"));
        assert_eq!(own_memory("1000 50 20 1 0 5 0\n"), 30 * 4096);
        assert_eq!(
            process_io("rchar: 99\nwchar: 88\nread_bytes: 4096\nwrite_bytes: 8192\n"),
            Some(Disk { read: 4096, written: 8192 })
        );
        assert_eq!(process_io(""), None);
    }

    #[test]
    fn cpu_numbers_have_gaps_and_guests_are_not_counted_twice() {
        let (total, cores) = cpu_loads(
            "cpu  5000000010 5 20 100 30 4 6 10 999 888\ncpu0 5000000000 0 10 50 10 0 0 0 0 0\ncpu3 10 5 10 50 20 4 6 10\nintr 12345\n",
        );
        assert_eq!(total, Some(Load { user: 5_000_000_015, system: 40, idle: 130 }));
        assert_eq!(cores[0], (0, Load { user: 5_000_000_000, system: 10, idle: 60 }));
        assert_eq!(cores[1], (3, Load { user: 15, system: 30, idle: 70 }));
    }

    #[test]
    fn cpu_lists_have_ranges() {
        assert_eq!(cpu_list("8-10, 14, 20-18\n"), HashSet::from([8, 9, 10, 14]));
        assert!(cpu_list("").is_empty());
    }

    #[test]
    fn memory_never_underflows_and_lines_may_be_missing() {
        let m = memory(
            "MemTotal: 1000 kB\nMemAvailable: 1200 kB\nBuffers: 10 kB\nCached: 20 kB\nShmem: 50 kB\nAnonPages: 300 kB\nSUnreclaim: 5 kB\nKernelStack: 2 kB\nPageTables: 3 kB\n",
        );
        assert_eq!(m, Memory { total: 1000 * 1024, app: 300 * 1024, wired: 10 * 1024, ..Memory::default() });
    }

    #[test]
    fn memory_pressure_has_macos_levels() {
        assert_eq!(memory_pressure(""), 0);
        let level = |some, full| memory_pressure(&format!("some avg10={some} avg60=0.00\nfull avg10={full} avg60=0.00\n"));
        assert_eq!([level("1.50", "0.00"), level("10.00", "9.99"), level("50.00", "10.00")], [1, 2, 4]);
        assert_eq!(memory_pressure("some avg10=1.50 avg60=0.00\n"), 1);
    }

    #[test]
    fn memory_pressure_percent_reads_some_avg10() {
        assert!(memory_pressure_percent("").is_nan());
        assert!(memory_pressure_percent("full avg10=12.50 avg60=0.00\n").is_nan());
        assert_eq!(
            memory_pressure_percent("some avg10=14.25 avg60=8.00 avg300=2.00 total=12345\nfull avg10=1.00 avg60=0.00\n"),
            14.25
        );
        assert_eq!(memory_pressure_percent("some avg10=0.00 avg60=0.00\n"), 0.0);
        assert_eq!(memory_pressure_percent("some avg10=150.00 avg60=0.00\n"), 100.0);
    }

    #[test]
    fn interface_names_hold_colons_and_counters_touch_them() {
        let text = "Inter-|   Receive | Transmit\n face |bytes packets\n    lo: 999 1 0 0 0 0 0 0 888 1 0 0 0 0 0 0\neth0:0:12345 1 0 0 0 0 0 0 67890 1 0 0 0 0 0 0\ndocker0: 500 1 0 0 0 0 0 0 600 1 0 0 0 0 0 0\n";
        let all = interface_traffic(text);
        assert_eq!(total_traffic(&all, &set(&["eth0:0"])), Traffic { down: 12345, up: 67890 });
        assert_eq!(total_traffic(&all, &set(&[])), Traffic { down: 12845, up: 68490 });
        assert_eq!(all.get("docker0"), Some(&Traffic { down: 500, up: 600 }));
    }

    #[test]
    fn partitions_and_virtual_disks_are_not_counted_again() {
        let text = " 259 0 nvme0n1 1 0 100 0 2 0 200 0 0 0 0\n 259 1 nvme0n1p1 1 0 100 0 2 0 200 0 0 0 0\n 253 0 dm-0 1 0 100 0 2 0 200 0 0 0 0\n";
        assert_eq!(disk(text, &set(&["nvme0n1"])), Disk { read: 51200, written: 102_400 });
    }

    #[test]
    fn an_energy_counter_wraps_at_its_range() {
        assert_eq!([energy_between(500, 200, 1000), energy_between(100, 950, 1000), energy_between(100, 950, 0)], [300, 150, 0]);
    }

    #[test]
    fn numbered_names() {
        assert!(is_numbered("fan1_input", "fan", "_input") && is_numbered("intel-rapl:0", "intel-rapl:", ""));
        assert!(!is_numbered("intel-rapl:0:1", "intel-rapl:", "") && !is_numbered("card0-DP-1", "card", ""));
        assert_eq!(uptime("12345.67 99999.00\n"), 12345);
    }

    #[test]
    fn hwmon_uses_labels_falls_back_to_chip_and_skips_broken_inputs() {
        let folder = std::env::temp_dir().join(format!("spo2-hwmon-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("name"), "nvme\n").unwrap();
        fs::write(folder.join("temp1_input"), "38000\n").unwrap();
        fs::write(folder.join("temp1_label"), "Composite\n").unwrap();
        fs::write(folder.join("temp2_input"), "41000\n").unwrap();
        fs::write(folder.join("temp2_label"), "   \n").unwrap();
        fs::write(folder.join("temp10_input"), "45000\n").unwrap();
        fs::write(folder.join("temp3_input"), "bad\n").unwrap();
        fs::write(folder.join("fan1_input"), "1200\n").unwrap();

        let sensors = hwmon_sensors(&folder);
        let names: Vec<&str> = sensors.iter().map(|(n, _)| n.as_str()).collect();
        let files: Vec<&str> = sensors.iter().map(|(_, p)| p.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(names, ["Composite", "nvme", "nvme"]);
        assert_eq!(files, ["temp1_input", "temp2_input", "temp10_input"]);
        fs::remove_dir_all(&folder).unwrap();
    }
}
