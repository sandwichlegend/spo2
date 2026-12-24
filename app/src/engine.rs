//! The Blood engine behind a safe interface. The structs mirror `engine/types.blood`.

use std::alloc::{Layout, alloc_zeroed, handle_alloc_error};
use std::ptr::NonNull;
use std::sync::{Mutex, PoisonError};

#[cfg(feature = "snapshots")]
pub mod demo;

pub const TOP_TASKS: usize = 12;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Core {
    kind: u32,
    pub usage: f32,
    pub mhz: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Task {
    pub pid: i32,
    /// Percent of one core.
    pub cpu: f32,
    pub memory: u64,
    name: [u8; 40],
}

/// One sample. An `f32` the Mac doesn't report is NaN; read it through [`known`].
#[repr(C)]
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub cpu_usage: f32,
    pub cpu_user: f32,
    pub cpu_system: f32,
    pub load: [f32; 3],
    core_count: u32,
    cores: [Core; 64],
    pub gpu_usage: f32,
    pub gpu_mhz: f32,
    pub cpu_temp: f32,
    pub gpu_temp: f32,
    fan_count: u32,
    fan_rpm: [f32; 8],
    pub system_watts: f32,
    pub cpu_watts: f32,
    pub gpu_watts: f32,
    pub net_down: f32,
    pub net_up: f32,
    pub disk_read: f32,
    pub disk_write: f32,
    pub battery_present: u32,
    pub battery_percent: f32,
    pub battery_health: f32,
    pub battery_watts: f32,
    pub battery_cycles: u32,
    pub battery_charging: u32,
    pub battery_minutes: u32,
    pub memory_pressure: u32,
    top_cpu_count: u32,
    top_memory_count: u32,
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
    top_cpu: [Task; TOP_TASKS],
    top_memory: [Task; TOP_TASKS],
}

unsafe extern "C" {
    fn spo2_state_size() -> u64;
    fn spo2_snapshot_size() -> u64;
    fn spo2_sample(state: *mut u8, states: usize, out: *mut Snapshot, outs: usize, tasks: bool) -> i32;
}

/// A reading, if this Mac has it.
pub fn known(v: f32) -> Option<f32> {
    v.is_finite().then_some(v)
}

impl Core {
    /// The cluster's letter in Apple's device tree. The M6 calls its fastest cores `P` ("Super" in
    /// System Settings) and the ones between those and the efficiency cores `M`.
    pub fn kind(&self) -> char {
        char::from_u32(self.kind).filter(char::is_ascii_uppercase).unwrap_or('P')
    }
}

impl Task {
    pub fn name(&self) -> String {
        let end = self.name.iter().position(|&b| b == 0).unwrap_or(self.name.len());
        if end == 0 { format!("pid {}", self.pid) } else { String::from_utf8_lossy(&self.name[..end]).into_owned() }
    }
}

impl Snapshot {
    pub fn cores(&self) -> &[Core] { &self.cores[..(self.core_count as usize).min(64)] }
    pub fn fans(&self) -> &[f32] { &self.fan_rpm[..(self.fan_count as usize).min(8)] }
    pub fn top_cpu(&self) -> &[Task] { &self.top_cpu[..(self.top_cpu_count as usize).min(TOP_TASKS)] }
    pub fn top_memory(&self) -> &[Task] { &self.top_memory[..(self.top_memory_count as usize).min(TOP_TASKS)] }

    /// Takes the process lists of `older` when this sample didn't rank them.
    pub fn keep_tasks(&mut self, older: &Snapshot) {
        (self.top_cpu, self.top_cpu_count) = (older.top_cpu, older.top_cpu_count);
        (self.top_memory, self.top_memory_count) = (older.top_memory, older.top_memory_count);
    }

    /// The clock of the fastest awake core.
    pub fn cpu_mhz(&self) -> Option<f32> {
        self.cores().iter().filter_map(|c| known(c.mhz)).reduce(f32::max)
    }
}

/// The C shim keeps its handles in one place for the whole process.
static SHIM: Mutex<()> = Mutex::new(());

/// The engine and what it remembers between samples.
pub struct Engine {
    state: NonNull<u8>,
}

// SAFETY: `state` is uniquely owned plain memory; `SHIM` guards the rest.
unsafe impl Send for Engine {}

impl Engine {
    pub fn new() -> Self {
        // SAFETY: both functions take nothing and return a constant.
        let (state, snapshot) = unsafe { (spo2_state_size(), spo2_snapshot_size()) };
        assert_eq!(snapshot as usize, size_of::<Snapshot>(), "engine.rs is out of step with engine/types.blood");
        let layout = Self::layout(state);
        // SAFETY: the layout's size is a non-zero constant.
        let state = NonNull::new(unsafe { alloc_zeroed(layout) }).unwrap_or_else(|| handle_alloc_error(layout));
        Self { state }
    }

    fn layout(size: u64) -> Layout {
        Layout::from_size_align(size as usize, 16).expect("the state's size is a small constant")
    }

    /// Reads the machine. Rates cover the time since the previous call, so the first sample has
    /// none. Ranking processes costs the most; `tasks` turns it off.
    pub fn sample(&mut self, tasks: bool) -> Box<Snapshot> {
        let _shim = SHIM.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = Box::<Snapshot>::new_uninit();
        // SAFETY: `state` is a zeroed-then-engine-owned block of the size the engine asked for,
        // `&mut self` makes the call exclusive, and the engine fills all of `out`.
        let code = unsafe {
            out.as_mut_ptr().write_bytes(0, 1);
            spo2_sample(self.state.as_ptr(), 1, out.as_mut_ptr(), 1, tasks)
        };
        assert_eq!(code, 0, "the engine refused its own records");
        // SAFETY: zeroed above and every field is valid for any bit pattern.
        unsafe { out.assume_init() }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: allocated in `new` with this layout.
        unsafe { std::alloc::dealloc(self.state.as_ptr(), Self::layout(spo2_state_size())) }
    }
}
