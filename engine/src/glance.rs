//! The few readings that a widget or a Live Activity shows. The iPhone app compiles this file too.

use serde::Serialize;

use crate::snapshot::Snapshot;

/// As many as a small graph can show. A Live Activity may hold 4 KB in all.
const POINTS: usize = 60;

/// `Reading` in ios/swift/Shared.swift. What the server doesn't report is NaN, and `null` in JSON.
#[derive(Serialize)]
pub struct Glance {
    pub at: u64,
    pub cpu: f32,
    pub memory: f32,
    pub gpu: f32,
    pub pressure: f32,
    pub temperature: f32,
    pub watts: f32,
    pub fan: f32,
    pub battery: f32,
    pub down: f32,
    pub up: f32,
    pub disk: f32,
    /// CPU, or another [`metric`], until now, oldest first, and how many seconds that goes back.
    pub line: Vec<f32>,
    pub span: u64,
}

impl Glance {
    pub fn new(at: u64, s: &Snapshot, line: &[f32], span: u64) -> Self {
        Self {
            at,
            cpu: s.cpu_usage,
            memory: percent(s.memory_used, s.memory_total),
            gpu: s.gpu_usage,
            pressure: s.memory_pressure_percent,
            temperature: s.cpu_temp,
            watts: s.system_watts,
            fan: metric("fan", s),
            battery: metric("battery", s),
            down: s.net_down,
            up: s.net_up,
            disk: metric("disk", s),
            line: thinned(line),
            span,
        }
    }
}

/// By its name in the iPhone app, `Metric` in app/src/config.rs. NaN if there is none.
pub fn metric(name: &str, s: &Snapshot) -> f32 {
    match name {
        "cpu" => s.cpu_usage,
        "gpu" => s.gpu_usage,
        "memory" => percent(s.memory_used, s.memory_total),
        "pressure" => s.memory_pressure_percent,
        "temperature" => s.cpu_temp,
        "power" => s.system_watts,
        "fan" => s.fans.iter().copied().fold(f32::NAN, f32::max),
        "network" => s.net_down.max(s.net_up),
        "disk" => s.disk_read.max(s.disk_write),
        "battery" if s.battery_present != 0 => s.battery_percent,
        _ => f32::NAN,
    }
}

pub fn percent(used: u64, total: u64) -> f32 { if total == 0 { f32::NAN } else { used as f32 / total as f32 * 100.0 } }

/// No more than [`POINTS`]. Those that share one give their highest, so no spike is lost.
pub fn thinned(line: &[f32]) -> Vec<f32> {
    line.chunks(line.len().div_ceil(POINTS).max(1)).map(|few| few.iter().copied().fold(f32::NAN, f32::max).round()).collect()
}
