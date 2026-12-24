//! macOS: processes through libproc, and following a command through kqueue.

use std::collections::HashMap;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::decode::{Disk, Traffic};
use crate::machine::Ended;
use crate::processes::{Process, name_or_pid};

const RUSAGE_INFO_V6: i32 = 6;
const PROC_PIDT_SHORTBSDINFO: i32 = 13;

/// `struct rusage_info_v6`, all 64-bit words after a 16-byte id.
type Usage = [u64; 58];
const USER: usize = 2;
const SYSTEM: usize = 3;
const FOOTPRINT: usize = 9;
const START: usize = 10;
const DISK_READ: usize = 18;
const DISK_WRITTEN: usize = 19;
const ENERGY_NJ: usize = 42;

unsafe extern "C" {
    fn proc_pid_rusage(pid: i32, flavor: i32, out: *mut Usage) -> i32;
    fn mach_timebase_info(out: *mut [u32; 2]) -> i32;
}

/// What the kernel counts for one process.
pub struct Counted {
    pub start: u64,
    pub cpu_ns: u64,
    pub memory: u64,
    pub disk: Disk,
    energy_nj: u64,
}

/// `None` when it's gone or belongs to another user.
pub fn counted(pid: i32) -> Option<Counted> {
    let mut u: Usage = [0; 58];
    // SAFETY: `u` is as large as this version of the struct.
    if pid <= 0 || unsafe { proc_pid_rusage(pid, RUSAGE_INFO_V6, &mut u) } != 0 {
        return None;
    }
    Some(Counted {
        start: u[START],
        cpu_ns: nanoseconds(u[USER] + u[SYSTEM]),
        memory: u[FOOTPRINT],
        disk: Disk { read: u[DISK_READ], written: u[DISK_WRITTEN] },
        energy_nj: u[ENERGY_NJ],
    })
}

/// One-shot per-process socket totals from `/usr/bin/nettop`. `None` when missing or failing.
pub fn nettop() -> Option<HashMap<i32, Traffic>> {
    let out = Command::new("/usr/bin/nettop")
        .args(["-P", "-L", "1", "-n", "-x", "-J", "bytes_in,bytes_out"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| parse_nettop(&String::from_utf8_lossy(&out.stdout)))
}

/// Parses `nettop -P -L 1 -n -x -J bytes_in,bytes_out` output by pid.
pub fn parse_nettop(text: &str) -> HashMap<i32, Traffic> {
    let mut by_pid: HashMap<i32, Traffic> = HashMap::new();
    for line in text.lines() {
        let line = line.trim_end();
        let line = line.strip_suffix(',').unwrap_or(line);
        let mut fields = line.rsplitn(3, ',');
        let (Some(up), Some(down), Some(who)) = (fields.next(), fields.next(), fields.next()) else { continue };
        let Some((_, pid)) = who.rsplit_once('.') else { continue };
        let (Ok(pid), Ok(down), Ok(up)) = (pid.parse::<i32>(), down.parse::<u64>(), up.parse::<u64>()) else {
            continue;
        };
        if pid <= 0 {
            continue;
        }
        let entry = by_pid.entry(pid).or_default();
        entry.down += down;
        entry.up += up;
    }
    by_pid
}

/// Mach absolute time in nanoseconds: 125/3 ns a tick on Apple Silicon.
fn nanoseconds(ticks: u64) -> u64 {
    static BASE: OnceLock<(u64, u64)> = OnceLock::new();
    let (numer, denom) = *BASE.get_or_init(|| {
        let mut base = [1u32; 2];
        // SAFETY: writes the two numbers.
        unsafe { mach_timebase_info(&mut base) };
        (base[0].into(), base[1].max(1).into())
    });
    ticks / denom * numer + ticks % denom * numer / denom
}

pub fn name(pid: i32) -> String {
    let mut out = [0u8; 64];
    // SAFETY: at most `out.len()` bytes are written.
    let len = unsafe { libc::proc_name(pid, out.as_mut_ptr().cast(), out.len() as u32) };
    name_or_pid(&out[..usize::try_from(len).unwrap_or(0).min(out.len())], pid)
}

/// Every process, including those that can't be inspected.
pub fn pids() -> Vec<i32> {
    // SAFETY: with no buffer it only counts.
    let count = unsafe { libc::proc_listallpids(null_mut(), 0) };
    // Some more may start before the next call.
    let mut pids = vec![0i32; usize::try_from(count).unwrap_or(0) + 256];
    // SAFETY: the size given is that of the buffer.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size_of_val(&pids[..]) as i32) };
    pids.truncate(usize::try_from(count).unwrap_or(0));
    pids
}

/// One process, or nothing when it's gone or belongs to another user. An exited child still has its
/// totals, though no longer a parent or a name.
pub fn process(pid: i32) -> Option<Process> {
    let c = counted(pid)?;
    // `struct proc_bsdshortinfo`, whose second word is the parent.
    let mut info = [0u32; 16];
    let size = size_of_val(&info) as i32;
    // SAFETY: the size given is that of the buffer.
    let got = unsafe { libc::proc_pidinfo(pid, PROC_PIDT_SHORTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
    let parent = if got == size { info[1] as i32 } else { 0 };
    Some(Process { pid, parent, start: c.start, cpu_ns: c.cpu_ns, memory: c.memory, energy_nj: c.energy_nj, name: name(pid) })
}

pub fn processes() -> Vec<Process> { pids().into_iter().filter_map(process).collect() }

const FORWARDED: [i32; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

/// Follows a child just started, and passes on the signals this program receives.
pub struct Watch {
    pid: i32,
    /// Tells of its exit, the signals it receives, and the ones this program receives.
    queue: Option<OwnedFd>,
    signalled: bool,
}

/// What one look at the queue found.
#[derive(Default)]
struct Events {
    exited: bool,
    /// The child received a signal: from a terminal's Ctrl-C, that reaches both.
    child_signalled: bool,
    own: Vec<i32>,
}

fn change(ident: i32, filter: i16, flags: u16, fflags: u32) -> libc::kevent {
    libc::kevent { ident: ident as usize, filter, flags, fflags, data: 0, udata: null_mut() }
}

impl Watch {
    pub fn new(pid: i32) -> Self {
        let mut changes =
            vec![change(pid, libc::EVFILT_PROC, libc::EV_ADD | libc::EV_CLEAR, libc::NOTE_EXIT | libc::NOTE_SIGNAL)];
        changes.extend(FORWARDED.map(|signal| change(signal, libc::EVFILT_SIGNAL, libc::EV_ADD, 0)));
        // SAFETY: the new descriptor is ours, and the call reads `changes.len()` changes.
        let queue = unsafe {
            let fd = libc::kqueue();
            let queue = (fd >= 0).then(|| OwnedFd::from_raw_fd(fd));
            queue.filter(|_| libc::kevent(fd, changes.as_ptr(), changes.len() as i32, null_mut(), 0, null()) >= 0)
        };
        if queue.is_some() {
            // Only once the queue records them, or they'd be lost.
            for signal in FORWARDED {
                // SAFETY: ignores a signal nothing here handles.
                unsafe { libc::signal(signal, libc::SIG_IGN) };
            }
        }
        Self { pid, queue, signalled: false }
    }

    /// Waits up to `timeout` for it to exit. True once it has, and it can still be measured.
    pub fn exited(&mut self, timeout: Duration) -> bool {
        if self.queue.is_none() {
            self.await_exit();
            return true;
        }
        let until = Instant::now() + timeout;
        loop {
            if self.has_exited() {
                return true;
            }
            let mut events = Events::default();
            self.take_events(until.saturating_duration_since(Instant::now()), &mut events);
            let exited = events.exited;
            self.forward(events);
            if exited {
                // The exit is told a moment before it can be collected.
                self.await_exit();
                return true;
            }
            if Instant::now() >= until {
                return self.has_exited();
            }
        }
    }

    /// Collects it, and says whether this program was sent a signal meanwhile.
    pub fn reap(mut self) -> (Ended, bool) {
        let mut events = Events::default();
        self.take_events(Duration::ZERO, &mut events);
        self.forward(events);
        (Ended::reap(self.pid), self.signalled)
    }

    /// Exited and not yet reaped, so it can still be measured.
    fn has_exited(&self) -> bool { self.wait(libc::WNOHANG).is_ok_and(|pid| pid == self.pid) }

    fn await_exit(&self) { while self.wait(0).is_err_and(|e| e.kind() == io::ErrorKind::Interrupted) {} }

    fn wait(&self, options: i32) -> io::Result<i32> {
        // SAFETY: zeroes are a valid `siginfo_t`, and the child isn't reaped.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let done = libc::waitid(libc::P_PID, self.pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT | options);
            if done == 0 { Ok(info.si_pid) } else { Err(io::Error::last_os_error()) }
        }
    }

    fn take_events(&self, timeout: Duration, events: &mut Events) {
        let Some(queue) = &self.queue else { return };
        let mut out = [change(0, 0, 0, 0); 8];
        let timeout = libc::timespec { tv_sec: timeout.as_secs() as i64, tv_nsec: timeout.subsec_nanos().into() };
        // SAFETY: the call writes at most `out.len()` events.
        let count = unsafe { libc::kevent(queue.as_raw_fd(), null(), 0, out.as_mut_ptr(), out.len() as i32, &timeout) };
        for e in &out[..usize::try_from(count).unwrap_or(0)] {
            if e.filter == libc::EVFILT_SIGNAL {
                events.own.push(e.ident as i32);
            } else {
                events.exited |= e.fflags & libc::NOTE_EXIT != 0;
                events.child_signalled |= e.fflags & libc::NOTE_SIGNAL != 0;
            }
        }
    }

    /// Passes on what this program received. A Ctrl-C reached the command as well, since both are in
    /// the terminal's foreground group, and twice makes many tools quit hard. The kernel tells of the
    /// child's copy in the same look, or the next, though not which signal it was: a direct interrupt
    /// that lands just as the child gets another signal is held back too.
    fn forward(&mut self, mut events: Events) {
        if events.own.is_empty() {
            return;
        }
        if !events.child_signalled {
            self.take_events(Duration::ZERO, &mut events);
        }
        // SAFETY: these take and return numbers, and a process that has gone is an error.
        unsafe {
            let group = libc::getpgrp();
            let foreground = (0..3).any(|fd| libc::tcgetpgrp(fd) == group);
            let together = events.child_signalled && foreground && libc::getpgid(self.pid) == group;
            for signal in events.own {
                self.signalled = true;
                if !(together && matches!(signal, libc::SIGINT | libc::SIGQUIT)) {
                    libc::kill(self.pid, signal);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nettop_matches_by_pid_with_dots_spaces_and_commas_in_names() {
        let out = "\
,bytes_in,bytes_out,
launchd.1,0,0,
Browser Helper .2702,64465843,541458,
io.tailscale.ip.42384,4865365,83962276,
a,b.900,12,34,
badline,10,20,
zero.0,5,6,
cut.77,10,
";
        let got = parse_nettop(out);
        assert_eq!(got.get(&1), Some(&Traffic { down: 0, up: 0 }));
        assert_eq!(got.get(&2702), Some(&Traffic { down: 64_465_843, up: 541_458 }));
        assert_eq!(got.get(&42384), Some(&Traffic { down: 4_865_365, up: 83_962_276 }));
        assert_eq!(got.get(&900), Some(&Traffic { down: 12, up: 34 }));
        assert_eq!(got.len(), 4);
    }
}
