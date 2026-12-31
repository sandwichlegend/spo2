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
pub struct Temp {
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub celsius: f32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Interface {
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default, deserialize_with = "or_default")]
    pub addresses: Vec<String>,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub down: f32,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub up: f32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Task {
    #[serde(default)]
    pub pid: i32,
    /// Percent of one core.
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub cpu: f32,
    /// Percent of the time that the GPU spent on it.
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub gpu: f32,
    #[serde(default)]
    pub memory: u64,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub disk_read: f32,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub disk_write: f32,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub net_down: f32,
    #[serde(default = "nan", deserialize_with = "or_nan")]
    pub net_up: f32,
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
    #[serde(deserialize_with = "or_default")]
    pub(crate) temps: Vec<Temp>,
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
    #[serde(deserialize_with = "or_default")]
    pub(crate) interfaces: Vec<Interface>,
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
    #[serde(deserialize_with = "or_nan")]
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
    #[serde(deserialize_with = "or_default")]
    pub(crate) top_cpu: Vec<Task>,
    #[serde(deserialize_with = "or_default")]
    pub(crate) top_memory: Vec<Task>,
    #[serde(deserialize_with = "or_default")]
    pub(crate) top_gpu: Vec<Task>,
    #[serde(deserialize_with = "or_default")]
    pub(crate) top_disk: Vec<Task>,
    #[serde(deserialize_with = "or_default")]
    pub(crate) top_network: Vec<Task>,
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
            temps: Vec::new(),
            fans: Vec::new(),
            system_watts: f32::NAN,
            cpu_watts: f32::NAN,
            gpu_watts: f32::NAN,
            net_down: f32::NAN,
            net_up: f32::NAN,
            interfaces: Vec::new(),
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
            memory_pressure_percent: f32::NAN,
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
    pub fn interfaces(&self) -> &[Interface] { &self.interfaces }
    pub fn top_cpu(&self) -> &[Task] { &self.top_cpu }
    pub fn top_memory(&self) -> &[Task] { &self.top_memory }
    pub fn top_gpu(&self) -> &[Task] { &self.top_gpu }
    pub fn top_disk(&self) -> &[Task] { &self.top_disk }
    pub fn top_network(&self) -> &[Task] { &self.top_network }

    /// Each temperature by name, falling back to CPU and GPU for an older server.
    pub fn temperatures(&self) -> Vec<(&str, f32)> {
        if self.temps.is_empty() {
            vec![("CPU", self.cpu_temp), ("GPU", self.gpu_temp)]
        } else {
            self.temps.iter().map(|t| (t.name.as_str(), t.celsius)).collect()
        }
    }

    /// Whether the battery is filling, not merely plugged in.
    pub fn charging(&self) -> bool { self.battery_charging == 1 }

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

    #[test]
    fn temps_interfaces_and_traffic_decode_and_default() {
        let older: Snapshot = serde_json::from_str(
            r#"{"cpu_temp":51.0,"gpu_temp":46.0,"top_cpu":[{"pid":4,"cpu":12.0,"memory":512,"name":"clang"}]}"#,
        )
        .unwrap();
        assert!(older.temps.is_empty());
        assert!(older.interfaces().is_empty());
        assert!(older.top_gpu().is_empty());
        assert!(older.top_disk().is_empty());
        assert!(older.top_network().is_empty());
        assert_eq!(older.task_memory, 0);
        assert!(older.memory_pressure_percent.is_nan());
        assert_eq!(older.temperatures(), vec![("CPU", 51.0), ("GPU", 46.0)]);
        let t = &older.top_cpu()[0];
        assert!(t.gpu.is_nan() && t.disk_read.is_nan() && t.disk_write.is_nan() && t.net_down.is_nan() && t.net_up.is_nan());

        let newer: Snapshot = serde_json::from_str(
            r#"{
                "memory_pressure":2,
                "memory_pressure_percent":64.0,
                "task_memory":14700000000,
                "temps":[{"name":"P cores","celsius":54.5},{"name":"SSD","celsius":null}],
                "interfaces":[
                    {"name":"en0","addresses":["192.168.1.5","2001:db8::5"],"down":1200.0,"up":80.0},
                    {"name":"en1","addresses":null,"down":null,"up":null}
                ],
                "top_disk":[{"pid":9,"cpu":1.0,"memory":0,"disk_read":4096.0,"disk_write":null,"name":"mds"}],
                "top_network":[{"pid":11,"cpu":2.0,"memory":0,"net_down":8000.0,"net_up":500.0,"name":"Safari"}]
            }"#,
        )
        .unwrap();
        assert_eq!(newer.temps.len(), 2);
        assert_eq!((newer.temps[0].name.as_str(), newer.temps[0].celsius), ("P cores", 54.5));
        assert!(newer.temps[1].celsius.is_nan());
        assert_eq!(newer.interfaces().len(), 2);
        assert_eq!(newer.interfaces()[0].name, "en0");
        assert_eq!(newer.interfaces()[0].addresses, ["192.168.1.5", "2001:db8::5"]);
        assert_eq!((newer.interfaces()[0].down, newer.interfaces()[0].up), (1200.0, 80.0));
        assert!(newer.interfaces()[1].addresses.is_empty());
        assert!(newer.interfaces()[1].down.is_nan() && newer.interfaces()[1].up.is_nan());
        assert_eq!(newer.top_disk()[0].disk_read, 4096.0);
        assert!(newer.top_disk()[0].disk_write.is_nan());
        assert_eq!((newer.top_network()[0].net_down, newer.top_network()[0].net_up), (8000.0, 500.0));
        assert_eq!(newer.task_memory, 14_700_000_000);
        assert_eq!((newer.memory_pressure, newer.memory_pressure_percent), (2, 64.0));
    }
}
