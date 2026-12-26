//! What the program needs from the system it runs on. `mac/` answers for macOS and `linux/` for
//! Linux; everything else is shared. Each provides:
//!
//! - `Sampler::new()`, and `sample(with_tasks)`, which compares with the sample before it and ranks
//!   processes if asked.
//! - `process(pid)` and `processes()`, for those this user may inspect.
//! - `pipes(pid)`: the pipes a process has open, each as its descriptor and what tells it from others.
//! - `Watch`, which follows a child and passes on the signals this program receives.
//! - `short_time(unix_secs)`: the time of day where the user is, with the date for other days.
//! - `data_dir(home)`: the folder for settings, history and the socket.
//! - `start_at_login(home, exe, on)`.

#[cfg(target_os = "linux")]
pub use crate::linux::system::*;
#[cfg(target_os = "macos")]
pub use crate::mac::*;

use std::collections::BTreeMap;
use std::ffi::CStr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr::{null_mut, read_unaligned};

/// Whether the system says how much energy each process used.
pub const KNOWS_PROCESS_ENERGY: bool = cfg!(target_os = "macos");

/// The first part of this computer's network name.
pub fn host_name() -> String {
    let mut name = [0u8; 256];
    // SAFETY: it writes at most the length given, which leaves a zero at the end.
    unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
    let text = String::from_utf8_lossy(&name);
    text.split(['.', '\0']).next().unwrap_or_default().to_owned()
}

/// Every up, non-loopback network interface that has an IP address, sorted by name. Link-local
/// addresses are left out and IPv4 comes first.
pub fn active_interfaces() -> Vec<(String, Vec<String>)> {
    let mut head: *mut libc::ifaddrs = null_mut();
    // SAFETY: `getifaddrs` writes a list we free with `freeifaddrs` before returning.
    if unsafe { libc::getifaddrs(&mut head) } != 0 || head.is_null() {
        return Vec::new();
    }
    let mut entries = Vec::new();
    let mut cur = head;
    while !cur.is_null() {
        // SAFETY: `cur` points to a node owned by `head`.
        let ifa = unsafe { &*cur };
        if !ifa.ifa_name.is_null() && !ifa.ifa_addr.is_null() {
            // SAFETY: `ifa_name` is a NUL-terminated string and `ifa_addr` is a valid `sockaddr`.
            let name = unsafe { CStr::from_ptr(ifa.ifa_name) }.to_string_lossy().into_owned();
            let ip = unsafe { sockaddr_ip(ifa.ifa_addr) };
            if ip.is_some() {
                entries.push((name, ifa.ifa_flags, ip));
            }
        }
        cur = ifa.ifa_next;
    }
    // SAFETY: `head` came from `getifaddrs` above.
    unsafe { libc::freeifaddrs(head) };
    group_addresses(entries)
}

/// SAFETY: `addr` must point to a valid `sockaddr` of the family indicated by `sa_family`.
unsafe fn sockaddr_ip(addr: *const libc::sockaddr) -> Option<IpAddr> {
    let family = unsafe { i32::from((*addr).sa_family) };
    if family == libc::AF_INET {
        let sin = unsafe { read_unaligned(addr.cast::<libc::sockaddr_in>()) };
        Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr))))
    } else if family == libc::AF_INET6 {
        let sin6 = unsafe { read_unaligned(addr.cast::<libc::sockaddr_in6>()) };
        Some(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)))
    } else {
        None
    }
}

fn is_link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

fn group_addresses(entries: impl IntoIterator<Item = (String, u32, Option<IpAddr>)>) -> Vec<(String, Vec<String>)> {
    let up = libc::IFF_UP as u32;
    let loopback = libc::IFF_LOOPBACK as u32;
    let mut by_name: BTreeMap<String, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for (name, flags, ip) in entries {
        let Some(ip) = ip else { continue };
        if flags & up == 0 || flags & loopback != 0 {
            continue;
        }
        let (v4, v6) = by_name.entry(name).or_default();
        if is_link_local(ip) {
            continue;
        }
        let target = if ip.is_ipv4() { v4 } else { v6 };
        let text = ip.to_string();
        if !target.contains(&text) {
            target.push(text);
        }
    }
    by_name
        .into_iter()
        .map(|(name, (mut v4, v6))| {
            v4.extend(v6);
            (name, v4)
        })
        // One with only link-local addresses reaches nothing beyond its own wire.
        .filter(|(_, addresses)| !addresses.is_empty())
        .collect()
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interfaces_keep_up_non_loopback_order_v4_first_and_drop_link_local() {
        let up = libc::IFF_UP as u32;
        let lo = up | libc::IFF_LOOPBACK as u32;
        let ip = |s: &str| Some(s.parse::<IpAddr>().unwrap());
        let entries = vec![
            ("lo0".into(), lo, ip("127.0.0.1")),
            ("down0".into(), 0, ip("10.0.0.1")),
            ("bare0".into(), up, None),
            ("utun0".into(), up, ip("fe80::1")),
            ("en0".into(), up, ip("2001:db8::1")),
            ("en0".into(), up, ip("fe80::25")),
            ("en0".into(), up, ip("169.254.1.2")),
            ("en0".into(), up, ip("192.168.1.5")),
            ("en0".into(), up, ip("192.168.1.5")),
        ];
        assert_eq!(
            group_addresses(entries),
            vec![("en0".into(), vec!["192.168.1.5".into(), "2001:db8::1".into()])]
        );
    }
}
