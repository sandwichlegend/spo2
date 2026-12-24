//! Processes one by one, and a command together with everything it starts.

use std::collections::{HashMap, HashSet};

use crate::decode::advance;
use crate::machine;

#[derive(Clone, Debug, Default)]
pub struct Process {
    pub pid: i32,
    pub parent: i32,
    /// Tells a reused pid from the process that had it.
    pub start: u64,
    pub cpu_ns: u64,
    pub memory: u64,
    pub energy_nj: u64,
    pub name: String,
}

type Key = (i32, u64);

impl Process {
    fn key(&self) -> Key { (self.pid, self.start) }
}

/// What to call a process, which may have no name.
pub fn name_or_pid(name: &[u8], pid: i32) -> String {
    if name.is_empty() { format!("pid {pid}") } else { String::from_utf8_lossy(name).into_owned() }
}

/// CPU use of every process with one name.
#[derive(Debug, PartialEq)]
pub struct Busy {
    pub name: String,
    pub count: usize,
    pub cores: f64,
}

/// CPU use by name between two listings, highest first.
pub fn busiest(before: &[Process], after: &[Process], secs: f64, skip: impl Fn(i32) -> bool) -> Vec<Busy> {
    let old: HashMap<Key, u64> = before.iter().map(|p| (p.key(), p.cpu_ns)).collect();
    let mut by_name: HashMap<&str, (usize, f64)> = HashMap::new();
    for p in after.iter().filter(|p| !skip(p.pid)) {
        let spent = advance(p.cpu_ns, old.get(&p.key()).copied().unwrap_or(0));
        let cores = spent as f64 / 1e9 / secs;
        // Ones that did nothing to speak of would only pad the count.
        if cores >= 0.01 {
            let all = by_name.entry(&p.name).or_default();
            all.0 += 1;
            all.1 += cores;
        }
    }
    let mut all: Vec<Busy> =
        by_name.into_iter().map(|(name, (count, cores))| Busy { name: name.to_owned(), count, cores }).collect();
    all.sort_by(|a, b| b.cores.total_cmp(&a.cores).then_with(|| a.name.cmp(&b.name)));
    all
}

/// A process and its descendants, as seen by listing processes again and again. One that comes
/// and goes between two listings is missed.
pub struct Tree {
    root: i32,
    seen: HashMap<Key, Process>,
    alive: HashSet<i32>,
    /// The most memory they held at one time.
    pub peak: u64,
}

impl Tree {
    pub fn new(root: i32) -> Self { Self { root, seen: HashMap::new(), alive: HashSet::from([root]), peak: 0 } }

    pub fn update(&mut self, all: &[Process]) {
        // Once seen, a process stays in, even if its parent dies and launchd adopts it.
        let mut now: HashSet<i32> =
            all.iter().filter(|p| p.pid == self.root || self.seen.contains_key(&p.key())).map(|p| p.pid).collect();
        loop {
            let before = now.len();
            for p in all {
                if now.contains(&p.parent) {
                    now.insert(p.pid);
                }
            }
            if now.len() == before {
                break;
            }
        }
        self.seen.extend(all.iter().filter(|p| now.contains(&p.pid)).map(|p| (p.key(), p.clone())));
        self.alive = now;
        self.peak = self.peak.max(self.memory());
    }

    /// Takes the last word on the root, which can be read until it is reaped.
    pub fn finish_root(&mut self) {
        let Some(p) = machine::process(self.root) else { return };
        // Its name is gone by now.
        self.seen
            .entry(p.key())
            .and_modify(|old| (old.cpu_ns, old.energy_nj) = (p.cpu_ns, p.energy_nj))
            .or_insert(p);
    }

    /// Whether `pid` was ever one of them.
    pub fn ever(&self, pid: i32) -> bool { self.seen.keys().any(|k| k.0 == pid) }

    pub fn contains(&self, pid: i32) -> bool { self.alive.contains(&pid) }

    pub fn alive(&self) -> impl Iterator<Item = &Process> { self.seen.values().filter(|p| self.alive.contains(&p.pid)) }

    pub fn memory(&self) -> u64 { self.alive().map(|p| p.memory).sum() }

    pub fn cpu_secs(&self) -> f64 { self.seen.values().map(|p| p.cpu_ns).sum::<u64>() as f64 / 1e9 }

    pub fn joules(&self) -> f64 { self.seen.values().map(|p| p.energy_nj).sum::<u64>() as f64 / 1e9 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: i32, parent: i32, start: u64, cpu_ns: u64, memory: u64, name: &str) -> Process {
        Process { pid, parent, start, cpu_ns, memory, energy_nj: 0, name: name.to_owned() }
    }

    #[test]
    fn a_tree_keeps_orphans_and_its_peak_memory() {
        let mut t = Tree::new(10);
        t.update(&[
            process(10, 1, 100, 1000, 50, "sh"),
            process(20, 10, 101, 2000, 80, "worker"),
            process(99, 1, 102, 5000, 999, "other"),
        ]);
        assert!(t.contains(10) && t.contains(20) && !t.contains(99));
        assert_eq!((t.memory(), t.peak), (130, 130));
        // Process 10 exits and launchd adopts 20.
        t.update(&[process(20, 1, 101, 6000, 40, "worker"), process(30, 20, 103, 1000, 60, "grandchild")]);
        assert!(!t.contains(10) && t.contains(20) && t.contains(30));
        assert!(t.ever(10) && !t.ever(99));
        assert_eq!((t.memory(), t.peak), (100, 130));
    }

    #[test]
    fn busiest_groups_by_name_and_skips_the_idle() {
        let before = [process(1, 0, 10, 1_000_000_000, 0, "cc"), process(2, 0, 11, 0, 0, "idle")];
        let after = [
            process(1, 0, 10, 2_000_000_000, 0, "cc"),
            process(3, 0, 12, 500_000_000, 0, "cc"),
            process(4, 0, 13, 2_000_000_000, 0, "ld"),
            process(2, 0, 11, 1_000_000, 0, "idle"),
        ];
        assert_eq!(busiest(&before, &after, 1.0, |pid| pid == 4), [Busy { name: "cc".into(), count: 2, cores: 1.5 }]);
    }
}
