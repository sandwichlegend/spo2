//! The few readings that a widget or a Live Activity shows. The iPhone app compiles this file too.

use serde::Serialize;

/// As many as a small graph can show. A Live Activity may hold 4 KB in all.
const POINTS: usize = 60;

/// `Reading` in ios/swift/Shared.swift. What the server doesn't report is NaN, and `null` in JSON.
#[derive(Serialize)]
pub struct Glance {
    pub at: u64,
    pub cpu: f32,
    pub memory: f32,
    pub gpu: f32,
    pub temperature: f32,
    pub watts: f32,
    pub down: f32,
    pub up: f32,
    /// CPU until now, oldest first, and how many seconds that goes back.
    pub line: Vec<f32>,
    pub span: u64,
}

pub fn percent(used: u64, total: u64) -> f32 { if total == 0 { f32::NAN } else { used as f32 / total as f32 * 100.0 } }

/// No more than [`POINTS`]. Those that share one give their highest, so no spike is lost.
pub fn thinned(line: &[f32]) -> Vec<f32> {
    line.chunks(line.len().div_ceil(POINTS).max(1)).map(|few| few.iter().copied().fold(f32::NAN, f32::max).round()).collect()
}
