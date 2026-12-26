//! One sample of the computer. Its fields are the `sample` message of `docs/server.md`.
//!
//! An `f32` the computer doesn't report is NaN, never 0, and `null` in JSON.

use serde::Serialize;

/// How many processes each ranking keeps.
const TOP_TASKS: usize = 12;

#[derive(Clone, Debug, Serialize)]
pub struct Core {
    /// The cluster's letter in Apple's device tree: `E`, `P` or `M`.
    pub kind: char,
    pub usage: f32,
    pub mhz: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Temp {
    pub name: String,
    pub celsius: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Interface {
    pub name: String,
    pub addresses: Vec<String>,
    pub down: f32,
    pub up: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Task {
    pub pid: i32,
    /// Percent of one core, so a busy two-threaded process reads 200.
    pub cpu: f32,
    /// Percent of the time that the GPU spent on it.
    pub gpu: f32,
    pub memory: u64,
    /// Bytes per second, like the three after it.
    pub disk_read: f32,
    pub disk_write: f32,
    pub net_down: f32,
    pub net_up: f32,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub cpu_usage: f32,
    pub cpu_user: f32,
    pub cpu_system: f32,
    pub load: [f32; 3],
    pub cores: Vec<Core>,
    pub gpu_usage: f32,
    pub gpu_mhz: f32,
    pub cpu_temp: f32,
    pub gpu_temp: f32,
    pub temps: Vec<Temp>,
    pub fans: Vec<f32>,
    pub system_watts: f32,
    pub cpu_watts: f32,
    pub gpu_watts: f32,
    pub net_down: f32,
    pub net_up: f32,
    pub interfaces: Vec<Interface>,
    pub disk_read: f32,
    pub disk_write: f32,
    pub battery_present: u32,
    pub battery_percent: f32,
    pub battery_health: f32,
    pub battery_watts: f32,
    pub battery_cycles: u32,
    /// 0 on battery, 1 charging, 2 plugged in but not charging.
    pub battery_charging: u32,
    /// Minutes to full or empty; 0 while macOS is still estimating.
    pub battery_minutes: u32,
    /// 1 normal, 2 warning, 4 critical; 0 when unknown.
    pub memory_pressure: u32,
    pub memory_pressure_percent: f32,
    pub gpu_memory: u64,
    pub memory_total: u64,
    pub memory_used: u64,
    pub memory_app: u64,
    pub memory_wired: u64,
    pub memory_compressed: u64,
    pub memory_cached: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub disk_total: u64,
    pub disk_free: u64,
    pub uptime_secs: u64,
    pub task_total: u64,
    pub task_memory: u64,
    pub top_cpu: Vec<Task>,
    pub top_memory: Vec<Task>,
    /// May hold processes that no other ranking counts.
    pub top_gpu: Vec<Task>,
    pub top_disk: Vec<Task>,
    pub top_network: Vec<Task>,
}

impl Default for Snapshot {
    /// Every reading missing.
    fn default() -> Self {
        const NONE: f32 = f32::NAN;
        Self {
            cpu_usage: NONE,
            cpu_user: NONE,
            cpu_system: NONE,
            load: [NONE; 3],
            cores: Vec::new(),
            gpu_usage: NONE,
            gpu_mhz: NONE,
            cpu_temp: NONE,
            gpu_temp: NONE,
            temps: Vec::new(),
            fans: Vec::new(),
            system_watts: NONE,
            cpu_watts: NONE,
            gpu_watts: NONE,
            net_down: NONE,
            net_up: NONE,
            interfaces: Vec::new(),
            disk_read: NONE,
            disk_write: NONE,
            battery_present: 0,
            battery_percent: NONE,
            battery_health: NONE,
            battery_watts: NONE,
            battery_cycles: 0,
            battery_charging: 0,
            battery_minutes: 0,
            memory_pressure: 0,
            memory_pressure_percent: NONE,
            gpu_memory: 0,
            memory_total: 0,
            memory_used: 0,
            memory_app: 0,
            memory_wired: 0,
            memory_compressed: 0,
            memory_cached: 0,
            swap_total: 0,
            swap_used: 0,
            disk_total: 0,
            disk_free: 0,
            uptime_secs: 0,
            task_total: 0,
            task_memory: 0,
            top_cpu: Vec::new(),
            top_memory: Vec::new(),
            top_gpu: Vec::new(),
            top_disk: Vec::new(),
            top_network: Vec::new(),
        }
    }
}

impl Snapshot {
    pub fn memory_percent(&self) -> f32 {
        if self.memory_total == 0 { f32::NAN } else { self.memory_used as f32 / self.memory_total as f32 * 100.0 }
    }

    /// Ranks `tasks` by CPU, memory, disk and network. One that used nothing isn't ranked.
    pub fn rank(&mut self, tasks: &[Task]) {
        self.task_memory = tasks.iter().fold(0u64, |sum, t| sum.saturating_add(t.memory));
        self.top_cpu = top(tasks, |t| f64::from(t.cpu));
        self.top_memory = top(tasks, |t| t.memory as f64);
        self.top_disk = top(tasks, |t| f64::from(t.disk_read) + f64::from(t.disk_write));
        self.top_network = top(tasks, |t| f64::from(t.net_down) + f64::from(t.net_up));
    }
}

pub fn top(tasks: &[Task], rank: impl Fn(&Task) -> f64) -> Vec<Task> {
    let mut list: Vec<&Task> = tasks.iter().filter(|t| rank(t) > 0.0).collect();
    list.sort_by(|a, b| rank(b).total_cmp(&rank(a)));
    list.into_iter().take(TOP_TASKS).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_top_list_is_sorted_and_keeps_the_largest() {
        let tasks: Vec<Task> = (0..20)
            .map(|pid| Task {
                pid,
                cpu: ((pid * 7) % 20) as f32,
                gpu: f32::NAN,
                memory: 0,
                disk_read: if pid % 2 == 0 { f32::NAN } else { pid as f32 * 10.0 },
                disk_write: if pid % 2 == 0 { f32::NAN } else { 5.0 },
                net_down: if pid == 3 { 100.0 } else { 0.0 },
                net_up: if pid == 3 { 50.0 } else if pid == 5 { 200.0 } else { 0.0 },
                name: String::new(),
            })
            .collect();
        let mut s = Snapshot::default();
        s.rank(&tasks);
        let cpu: Vec<f32> = s.top_cpu.iter().map(|t| t.cpu).collect();
        assert_eq!(cpu, (8..20).rev().map(|v| v as f32).collect::<Vec<_>>());
        assert!(s.top_memory.is_empty());
        let disk_pids: Vec<i32> = s.top_disk.iter().map(|t| t.pid).collect();
        assert_eq!(disk_pids, (1..20).step_by(2).rev().collect::<Vec<_>>());
        let net_pids: Vec<i32> = s.top_network.iter().map(|t| t.pid).collect();
        assert_eq!(net_pids, [5, 3]);
        assert_eq!(s.task_memory, 0);

        let sized: Vec<Task> = (1..=20)
            .map(|pid| Task {
                pid,
                cpu: 0.0,
                gpu: f32::NAN,
                memory: pid as u64 * 100,
                disk_read: f32::NAN,
                disk_write: f32::NAN,
                net_down: f32::NAN,
                net_up: f32::NAN,
                name: String::new(),
            })
            .collect();
        s.rank(&sized);
        assert_eq!(s.top_memory.len(), TOP_TASKS);
        assert_eq!(s.task_memory, (1..=20).sum::<u64>() * 100);
    }
}
