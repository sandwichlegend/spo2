//! Processes one by one, and a command together with everything it starts.

use std::collections::{HashMap, HashSet};

/// Mirrors `Spo2Process` in `native/proc.h`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Process {
    pub pid: i32,
    parent: i32,
    start: u64,
    pub cpu_ns: u64,
    pub memory: u64,
    pub energy_nj: u64,
    name: [u8; 32],
}

unsafe extern "C" {
    fn spo2_process(pid: i32, out: *mut Process) -> bool;
    fn spo2_processes(out: *mut Process, room: usize) -> usize;
}

const EMPTY: Process = Process { pid: 0, parent: 0, start: 0, cpu_ns: 0, memory: 0, energy_nj: 0, name: [0; 32] };

impl Process {
    pub fn find(pid: i32) -> Option<Self> {
        let mut out = EMPTY;
        // SAFETY: `out` is a writable record of the layout the function expects.
        unsafe { spo2_process(pid, &mut out) }.then_some(out)
    }

    /// Every process macOS lets this user inspect.
    pub fn all() -> Vec<Self> {
        let mut all = vec![EMPTY; 8192];
        // SAFETY: the function writes at most `all.len()` records and returns how many.
        let count = unsafe { spo2_processes(all.as_mut_ptr(), all.len()) };
        all.truncate(count);
        all
    }

    pub fn name(&self) -> String {
        let end = self.name.iter().position(|&b| b == 0).unwrap_or(self.name.len());
        if end == 0 { format!("pid {}", self.pid) } else { String::from_utf8_lossy(&self.name[..end]).into_owned() }
    }
}

/// CPU use by name between two listings, in cores, highest first, with how many share the name.
pub fn busiest(before: &[Process], after: &[Process], secs: f64, skip: impl Fn(i32) -> bool) -> Vec<(String, usize, f64)> {
    let old: HashMap<(i32, u64), u64> = before.iter().map(|p| ((p.pid, p.start), p.cpu_ns)).collect();
    let mut by_name: HashMap<String, (usize, f64)> = HashMap::new();
    for p in after.iter().filter(|p| !skip(p.pid)) {
        let spent = p.cpu_ns.saturating_sub(old.get(&(p.pid, p.start)).copied().unwrap_or(0));
        // Ones that did nothing to speak of would only pad the count.
        if spent as f64 / 1e9 / secs >= 0.01 {
            let entry = by_name.entry(p.name()).or_default();
            *entry = (entry.0 + 1, entry.1 + spent as f64 / 1e9 / secs);
        }
    }
    let mut all: Vec<_> = by_name.into_iter().map(|(name, (count, cores))| (name, count, cores)).collect();
    all.sort_by(|a, b| b.2.total_cmp(&a.2));
    all
}

/// A process and its descendants, as seen by listing processes again and again. One that comes
/// and goes between two listings is missed.
pub struct Tree {
    root: i32,
    seen: HashMap<(i32, u64), Process>,
    alive: HashSet<i32>,
    /// The most memory they held at one time.
    pub peak: u64,
}

impl Tree {
    pub fn new(root: i32) -> Self { Self { root, seen: HashMap::new(), alive: HashSet::from([root]), peak: 0 } }

    pub fn update(&mut self, all: &[Process]) {
        let known = |tree: &Self, p: &Process| p.pid == tree.root || tree.seen.contains_key(&(p.pid, p.start));
        // Once seen, a process stays in, even if its parent dies and launchd adopts it.
        let mut now: HashSet<i32> = all.iter().filter(|p| known(self, p)).map(|p| p.pid).collect();
        loop {
            let more: Vec<i32> = all.iter().filter(|p| now.contains(&p.parent) && !now.contains(&p.pid)).map(|p| p.pid).collect();
            if more.is_empty() {
                break;
            }
            now.extend(more);
        }
        let mut memory = 0;
        for p in all.iter().filter(|p| now.contains(&p.pid)) {
            memory += p.memory;
            self.seen.insert((p.pid, p.start), *p);
        }
        self.peak = self.peak.max(memory);
        self.alive = now;
    }

    /// Takes the last word on the root, which can be read until it is reaped.
    pub fn finish_root(&mut self) {
        if let Some(p) = Process::find(self.root) {
            // Its name is gone by now.
            self.seen.entry((p.pid, p.start)).and_modify(|old| (old.cpu_ns, old.energy_nj) = (p.cpu_ns, p.energy_nj)).or_insert(p);
        }
    }

    /// Whether `pid` was ever one of them.
    pub fn ever(&self, pid: i32) -> bool { self.seen.keys().any(|&(p, _)| p == pid) }
    pub fn contains(&self, pid: i32) -> bool { self.alive.contains(&pid) }
    pub fn alive(&self) -> impl Iterator<Item = &Process> { self.seen.values().filter(|p| self.alive.contains(&p.pid)) }
    pub fn memory(&self) -> u64 { self.alive().map(|p| p.memory).sum() }
    pub fn cpu_secs(&self) -> f64 { self.seen.values().map(|p| p.cpu_ns).sum::<u64>() as f64 / 1e9 }
    pub fn joules(&self) -> f64 { self.seen.values().map(|p| p.energy_nj).sum::<u64>() as f64 / 1e9 }
}
