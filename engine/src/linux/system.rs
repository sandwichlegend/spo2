//! What `machine.rs` lists, for Linux. Following a command goes through the kernel's own
//! descriptors.

use std::fs;
use std::io::{self, ErrorKind};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::parse;
pub use super::sample::Sampler;
use crate::connections::{Connections, Tracker};
use crate::machine::Ended;
use crate::processes::Process;
use crate::settings::wall_secs;

/// Linux does not follow per-socket connections.
pub struct Follower;

impl Follower {
    pub fn open() -> Option<Self> { None }
    pub fn fd(&self) -> Option<RawFd> { None }
    pub fn next_wake(&self) -> Option<Instant> { None }
    pub fn poll(&mut self, _: &mut Tracker, _: &mut Connections) {}
}

pub fn data_dir(home: &Path) -> PathBuf { home.join(".local/share/spo2") }

/// `spo2 history on` does this, as systemd starts the server there.
pub fn start_at_login(_: &Path, _: &Path, _: bool) {}

/// The host name, without its domain.
pub fn local_name() -> Option<String> {
    let name = fs::read_to_string("/proc/sys/kernel/hostname").ok()?;
    name.trim().split('.').next().filter(|name| !name.is_empty()).map(str::to_owned)
}

pub fn computer_name() -> String { local_name().unwrap_or_default() }

/// Every x86 hypervisor sets this flag for its guests.
pub fn is_virtual() -> bool {
    static VIRTUAL: OnceLock<bool> = OnceLock::new();
    *VIRTUAL.get_or_init(|| {
        let info = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        info.split_whitespace().any(|word| word == "hypervisor")
    })
}

/// One process, or nothing when it's gone. An exited child still has its totals.
pub fn process(pid: i32) -> Option<Process> {
    let stat = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let memory = parse::own_memory(&fs::read_to_string(format!("/proc/{pid}/statm")).unwrap_or_default());
    Some(Process { memory, ..parse::process(&String::from_utf8_lossy(&stat))? })
}

pub fn processes() -> Vec<Process> {
    let entries = fs::read_dir("/proc").into_iter().flatten().flatten();
    entries.filter_map(|e| process(e.file_name().to_str()?.parse().ok()?)).collect()
}

/// Sockets too, as some builds of sshd use those instead.
pub fn pipes(pid: i32) -> Vec<(i32, u64)> {
    let entries = fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten();
    let id = |link: &Path| {
        let (kind, id) = link.to_str()?.split_once(":[")?;
        matches!(kind, "pipe" | "socket").then(|| id.trim_end_matches(']').parse().ok())?
    };
    entries.filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, id(&fs::read_link(e.path()).ok()?)?))).collect()
}

/// "14:05", or "Dec 23 14:05" on another day.
pub fn short_time(unix_secs: u64) -> String {
    let local = |secs: u64| {
        // SAFETY: zeroes are a valid `tm`, and both pointers are to live values.
        unsafe {
            let mut out: libc::tm = std::mem::zeroed();
            libc::localtime_r(&(secs as i64), &mut out);
            out
        }
    };
    let (then, today) = (local(unix_secs), local(wall_secs()));
    let clock = format!("{:02}:{:02}", then.tm_hour, then.tm_min);
    if (then.tm_year, then.tm_yday) == (today.tm_year, today.tm_yday) {
        return clock;
    }
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{} {} {clock}", months[then.tm_mon as usize % 12], then.tm_mday)
}

/// Follows a child just started, and passes on the signals this program receives.
pub struct Watch {
    pid: i32,
    /// Readable once it has exited.
    exit: Option<OwnedFd>,
    /// Where the signals sent to this program arrive, from here until `reap`.
    signals: Option<OwnedFd>,
    signalled: bool,
}

/// Lets the signals to pass on through, or holds them back.
fn mask(how: i32) -> libc::sigset_t {
    // SAFETY: the set is made before it is used.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM] {
            libc::sigaddset(&mut set, signal);
        }
        libc::sigprocmask(how, &set, std::ptr::null_mut());
        set
    }
}

impl Watch {
    /// The child already runs, so it doesn't inherit the held signals.
    pub fn new(pid: i32) -> Self {
        let set = mask(libc::SIG_BLOCK);
        // SAFETY: a descriptor the kernel gives is ours.
        let own = |fd: i32| (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) });
        // SAFETY: both calls only make a descriptor.
        let (exit, signals) =
            unsafe { (libc::syscall(libc::SYS_pidfd_open, pid, 0) as i32, libc::signalfd(-1, &set, libc::SFD_NONBLOCK)) };
        Self { pid, exit: own(exit), signals: own(signals), signalled: false }
    }

    /// Waits up to `timeout` for it to exit. True once it has, and it can still be measured.
    pub fn exited(&mut self, timeout: Duration) -> bool {
        let until = Instant::now() + timeout;
        loop {
            if self.has_exited() {
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            // `poll` skips a descriptor of -1.
            let mut fds = [&self.signals, &self.exit].map(|fd| libc::pollfd {
                fd: fd.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            });
            // SAFETY: `fds` holds two entries.
            unsafe { libc::poll(fds.as_mut_ptr(), 2, left.as_micros().div_ceil(1000) as i32) };
            self.pass_on_signals();
            if left.is_zero() {
                return self.has_exited();
            }
        }
    }

    /// Collects it, and says whether this program was sent a signal meanwhile.
    pub fn reap(mut self) -> (Ended, bool) {
        // Before it is collected, as its number could then belong to another process. One left waiting
        // would end this program once let through.
        self.pass_on_signals();
        let ended = Ended::reap(self.pid);
        self.take_signals();
        mask(libc::SIG_UNBLOCK);
        (ended, self.signalled)
    }

    pub fn signalled(&self) -> bool { self.signalled }

    /// Exited and not yet reaped, so it can still be measured.
    fn has_exited(&self) -> bool {
        // SAFETY: zeroes are a valid `siginfo_t`, and the child isn't reaped.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOWAIT | libc::WNOHANG;
            libc::waitid(libc::P_PID, self.pid as libc::id_t, &mut info, options) == 0 && info.si_pid() == self.pid
        }
    }

    /// The signals that have arrived.
    fn take_signals(&mut self) -> Vec<libc::signalfd_siginfo> {
        let mut all = Vec::new();
        let Some(fd) = &self.signals else { return all };
        loop {
            // SAFETY: zeroes are valid, and the kernel fills in one whole record or nothing.
            let (got, info) = unsafe {
                let mut info: libc::signalfd_siginfo = std::mem::zeroed();
                (libc::read(fd.as_raw_fd(), (&raw mut info).cast(), size_of_val(&info)), info)
            };
            match got {
                0.. => all.push(info),
                _ if io::Error::last_os_error().kind() == ErrorKind::Interrupted => {}
                _ => break,
            }
        }
        self.signalled |= !all.is_empty();
        all
    }

    /// A Ctrl-C reached the command already, unless it left for a process group of its own as
    /// `timeout` does. Twice makes many tools quit hard.
    fn pass_on_signals(&mut self) {
        for info in self.take_signals() {
            let signal = info.ssi_signo as i32;
            // The kernel itself sent it, as it does for a Ctrl-C.
            let typed = info.ssi_code == libc::SI_KERNEL && matches!(signal, libc::SIGINT | libc::SIGQUIT);
            // SAFETY: these take and return numbers, and the child isn't reaped yet.
            unsafe {
                if !typed || libc::getpgid(self.pid) != libc::getpgid(0) {
                    libc::kill(self.pid, signal);
                }
            }
        }
    }
}
