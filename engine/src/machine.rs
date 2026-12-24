//! What the program needs from the system it runs on. `mac/` answers for macOS and `linux/` for
//! Linux; everything else is shared. Each provides:
//!
//! - `Sampler::new()`, and `sample(with_tasks)`, which compares with the sample before it and ranks
//!   processes if asked.
//! - `process(pid)` and `processes()`, for those this user may inspect.
//! - `Watch`, which follows a child and passes on the signals this program receives.
//! - `short_time(unix_secs)`: the time of day where the user is, with the date for other days.
//! - `data_dir(home)`: the folder for settings, history and the socket.
//! - `start_at_login(home, exe, on)`.

#[cfg(target_os = "linux")]
pub use crate::linux::system::*;
#[cfg(target_os = "macos")]
pub use crate::mac::*;

/// Whether the system says how much energy each process used.
pub const KNOWS_PROCESS_ENERGY: bool = cfg!(target_os = "macos");

/// How a followed command ended.
pub struct Ended {
    /// Its exit code, or 128 and the signal that ended it.
    pub status: i32,
    /// CPU time of the child and everything it started and waited for.
    pub cpu_ns: u64,
    /// The most memory any one of those held.
    pub largest: u64,
}

impl Ended {
    /// Reaps `pid`, which has exited.
    pub fn reap(pid: i32) -> Self {
        let mut raw = 0;
        // SAFETY: zeroes are a valid `rusage`, and both pointers are to live values.
        let mut used: libc::rusage = unsafe { std::mem::zeroed() };
        while unsafe { libc::wait4(pid, &mut raw, 0, &mut used) } < 0
            && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
        {}
        let ns = |t: libc::timeval| t.tv_sec as u64 * 1_000_000_000 + t.tv_usec as u64 * 1000;
        // Linux gives it in kilobytes.
        let unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
        Self {
            status: if libc::WIFSIGNALED(raw) { 128 + libc::WTERMSIG(raw) } else { libc::WEXITSTATUS(raw) },
            cpu_ns: ns(used.ru_utime) + ns(used.ru_stime),
            largest: used.ru_maxrss as u64 * unit,
        }
    }
}
