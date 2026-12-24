//! Readings received from the `spo2` server.

use serde::{Deserialize, Deserializer};

#[cfg(feature = "snapshots")]
pub mod demo;

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Core {
    /// The cluster's letter in Apple's device tree: `E`, `P` or `M`.
    #[serde(default = "default_kind", deserialize_with = "core_kind")]
    pub(crate) kind: char,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub usage: f32,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub mhz: f32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Task {
    #[serde(default)]
    pub pid: i32,
    /// Percent of one core.
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub cpu: f32,
    #[serde(default)]
    pub memory: u64,
    #[serde(default)]
    pub(crate) name: String,
}

/// One sample. An `f32` the Mac doesn't report is NaN; read it through [`known`].
#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    #[serde(deserialize_with = "or_nan")]
    pub cpu_usage: f32,
    #[serde(deserialize_with = "or_nan")]
    pub cpu_user: f32,
    #[serde(deserialize_with = "or_nan")]
    pub cpu_system: f32,
    #[serde(deserialize_with = "or_nan_load")]
    pub load: [f32; 3],
    #[serde(deserialize_with = "or_default")]
    pub(crate) cores: Vec<Core>,
    #[serde(deserialize_with = "or_nan")]
    pub gpu_usage: f32,
    #[serde(deserialize_with = "or_nan")]
    pub gpu_mhz: f32,
    #[serde(deserialize_with = "or_nan")]
    pub cpu_temp: f32,
    #[serde(deserialize_with = "or_nan")]
    pub gpu_temp: f32,
    #[serde(deserialize_with = "or_nan_vec")]
    pub(crate) fans: Vec<f32>,
    #[serde(deserialize_with = "or_nan")]
    pub system_watts: f32,
    #[serde(deserialize_with = "or_nan")]
    pub cpu_watts: f32,
    #[serde(deserialize_with = "or_nan")]
    pub gpu_watts: f32,
    #[serde(deserialize_with = "or_nan")]
    pub net_down: f32,
    #[serde(deserialize_with = "or_nan")]
    pub net_up: f32,
    #[serde(deserialize_with = "or_nan")]
    pub disk_read: f32,
    #[serde(deserialize_with = "or_nan")]
    pub disk_write: f32,
    pub battery_present: u32,
    #[serde(deserialize_with = "or_nan")]
    pub battery_percent: f32,
    #[serde(deserialize_with = "or_nan")]
    pub battery_health: f32,
    #[serde(deserialize_with = "or_nan")]
    pub battery_watts: f32,
    pub battery_cycles: u32,
    pub battery_charging: u32,
    pub battery_minutes: u32,
    pub memory_pressure: u32,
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
    #[serde(deserialize_with = "or_default")]
    pub(crate) top_cpu: Vec<Task>,
    #[serde(deserialize_with = "or_default")]
    pub(crate) top_memory: Vec<Task>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            cpu_usage: f32::NAN,
            cpu_user: f32::NAN,
            cpu_system: f32::NAN,
            load: [f32::NAN; 3],
            cores: Vec::new(),
            gpu_usage: f32::NAN,
            gpu_mhz: f32::NAN,
            cpu_temp: f32::NAN,
            gpu_temp: f32::NAN,
            fans: Vec::new(),
            system_watts: f32::NAN,
            cpu_watts: f32::NAN,
            gpu_watts: f32::NAN,
            net_down: f32::NAN,
            net_up: f32::NAN,
            disk_read: f32::NAN,
            disk_write: f32::NAN,
            battery_present: 0,
            battery_percent: f32::NAN,
            battery_health: f32::NAN,
            battery_watts: f32::NAN,
            battery_cycles: 0,
            battery_charging: 0,
            battery_minutes: 0,
            memory_pressure: 0,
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
            top_cpu: Vec::new(),
            top_memory: Vec::new(),
        }
    }
}

/// A reading, if this Mac has it.
pub fn known(v: f32) -> Option<f32> {
    v.is_finite().then_some(v)
}

impl Core {
    /// The cluster's letter in Apple's device tree. The M6 calls its fastest cores `P` ("Super" in
    /// System Settings) and the ones between those and the efficiency cores `M`.
    pub fn kind(&self) -> char { self.kind }
}

impl Task {
    pub fn name(&self) -> String {
        if self.name.is_empty() { format!("pid {}", self.pid) } else { self.name.clone() }
    }
}

impl Snapshot {
    pub fn cores(&self) -> &[Core] { &self.cores }
    pub fn fans(&self) -> &[f32] { &self.fans }
    pub fn top_cpu(&self) -> &[Task] { &self.top_cpu }
    pub fn top_memory(&self) -> &[Task] { &self.top_memory }

    /// The clock of the fastest awake core.
    pub fn cpu_mhz(&self) -> Option<f32> {
        self.cores.iter().filter_map(|c| known(c.mhz)).reduce(f32::max)
    }
}

fn nan() -> f32 { f32::NAN }
fn default_kind() -> char { 'P' }

fn or_nan<'de, D: Deserializer<'de>>(from: D) -> Result<f32, D::Error> {
    Ok(Option::<f32>::deserialize(from)?.unwrap_or(f32::NAN))
}

fn or_nan_load<'de, D: Deserializer<'de>>(from: D) -> Result<[f32; 3], D::Error> {
    Ok(Option::<[Option<f32>; 3]>::deserialize(from)?.map_or([f32::NAN; 3], |v| v.map(|x| x.unwrap_or(f32::NAN))))
}

fn or_nan_vec<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<f32>, D::Error> {
    Ok(Option::<Vec<Option<f32>>>::deserialize(from)?.unwrap_or_default().into_iter().map(|v| v.unwrap_or(f32::NAN)).collect())
}

fn or_default<'de, T: Default + Deserialize<'de>, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

fn core_kind<'de, D: Deserializer<'de>>(from: D) -> Result<char, D::Error> {
    let text = Option::<String>::deserialize(from)?;
    Ok(text.and_then(|s| s.chars().next()).filter(char::is_ascii_uppercase).unwrap_or('P'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_or_missing_is_never_a_zero() {
        let s: Snapshot = serde_json::from_str(
            r#"{"cpu_usage":null,"cpu_temp":52.5,"load":[1.0,null,3.0],"cores":[{"kind":"E","usage":null,"mhz":2700}],"fans":[null,1320],"top_cpu":[{"pid":7,"cpu":null,"memory":1024,"name":""}]}"#,
        )
        .unwrap();
        assert!(s.cpu_usage.is_nan());
        assert!(s.system_watts.is_nan());
        assert!(s.load[1].is_nan());
        assert_eq!(s.cpu_temp, 52.5);
        assert!(s.cores()[0].usage.is_nan());
        assert_eq!((s.cores()[0].kind(), s.cores()[0].mhz), ('E', 2700.0));
        assert!(s.fans()[0].is_nan() && s.fans()[1] == 1320.0);
        assert!(s.top_cpu()[0].cpu.is_nan());
        assert_eq!(s.top_cpu()[0].name(), "pid 7");
    }
}
