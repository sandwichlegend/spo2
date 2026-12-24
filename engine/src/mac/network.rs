//! macOS connection follower driven by one long-lived `/usr/bin/nettop` on a pty.
//!
//! `nettop` holds the private `NetworkStatistics` entitlement, so it sees Apple user-space
//! networking (`URLSession`, `Network.framework`) as well as BSD sockets. Giving it a pty as its
//! controlling terminal (own session, with `SIGHUP` reset to `SIG_DFL`) both keeps stdout
//! line-buffered and ensures the kernel kills it immediately if this server dies by `SIGKILL`.

use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::process;
use crate::connections::{Connections, ProcessIdentity, ProcessReport, Protocol, SocketReport, Tracker};
use crate::settings::wall_secs;

const NETTOP: &str = "/usr/bin/nettop";
const NETTOP_ARGS: &[&str] = &["-n", "-x", "-t", "external", "-J", "bytes_in,bytes_out", "-L", "0", "-s", "2"];
const HEADER: &str = "time,,bytes_in,bytes_out,";
const RESTART_DELAY: Duration = Duration::from_secs(5);
/// Reports stream in ~2 ms with 2 s pauses between them; flush the last process after this quiet gap.
const QUIET_FLUSH: Duration = Duration::from_millis(150);

type ResponsibleFn = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;

fn responsible_pid(pid: i32) -> Option<i32> {
    static FN: OnceLock<Option<ResponsibleFn>> = OnceLock::new();
    let f = (*FN.get_or_init(|| {
        // SAFETY: `RTLD_DEFAULT` searches loaded system libraries for this optional symbol.
        let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_get_pid_responsible_for_pid".as_ptr()) };
        (!sym.is_null()).then(|| unsafe { std::mem::transmute::<*mut libc::c_void, ResponsibleFn>(sym) })
    }))?;
    // SAFETY: takes and returns a pid.
    let owner = unsafe { f(pid) };
    (owner > 0).then_some(owner)
}

/// Name of the outermost `.app` bundle in `path`, without the `.app` ending.
fn outermost_app(path: &str) -> Option<&str> {
    path.split('/').find_map(|part| part.strip_suffix(".app").filter(|s| !s.is_empty()))
}

fn name_from_path(path: &str) -> Option<&str> {
    // Xcode carries `git`, `python3` and compilers, which people run on their own.
    outermost_app(path).filter(|_| !path.contains(".app/Contents/Developer/")).or_else(|| Path::new(path).file_name().and_then(|s| s.to_str()).filter(|s| !s.is_empty()))
}

fn live_app_name(pid: i32) -> Option<String> {
    if let Some(path) = process::path(pid)
        && let Some(name) = name_from_path(&path)
    {
        return Some(name.to_owned());
    }
    process::live_name(pid)
}

fn resolve_process(pid: i32, fallback: &str) -> ProcessIdentity {
    let start = process::counted(pid).map(|c| c.start);
    if let Some(path) = process::path(pid) {
        let base = Path::new(&path).file_name().and_then(|s| s.to_str()).unwrap_or("");
        if base.starts_with("com.apple.WebKit.")
            && let Some(owner) = responsible_pid(pid).filter(|&o| o != pid)
            && let Some(app) = live_app_name(owner)
        {
            return ProcessIdentity { app, start };
        }
        if let Some(app) = name_from_path(&path) {
            return ProcessIdentity { app: app.to_owned(), start };
        }
    }
    if let Some(live) = process::live_name(pid) {
        return ProcessIdentity { app: live, start };
    }
    let app = if fallback.is_empty() { format!("pid {pid}") } else { fallback.to_owned() };
    ProcessIdentity { app, start }
}

#[derive(Debug, PartialEq, Eq)]
enum Line {
    Header,
    Process { pid: i32, name: String, down: u64, up: u64 },
    Socket(SocketReport),
    Skip,
}

fn parse_bytes(s: &str) -> Option<u64> {
    if s.is_empty() { Some(0) } else { s.parse().ok() }
}

/// Parses an IPv4 endpoint (`ip:port` or `*:*`) into `(ip, port, is_loopback)`.
fn parse_v4(ep: &str) -> Option<(String, u16, bool)> {
    let (host, port_s) = ep.rsplit_once(':')?;
    if host == "*" || port_s == "*" {
        return Some((String::new(), 0, false));
    }
    let ip: Ipv4Addr = host.parse().ok()?;
    let port: u16 = port_s.parse().ok()?;
    if ip.is_unspecified() {
        return Some((String::new(), 0, false));
    }
    Some((ip.to_string(), port, ip.is_loopback()))
}

/// Parses an IPv6 endpoint (`ip.port`, `ip%zone.port`, or `*.*`) into `(ip, port, is_loopback)`.
fn parse_v6(ep: &str) -> Option<(String, u16, bool)> {
    let (host, port_s) = ep.rsplit_once('.')?;
    if host == "*" || port_s == "*" {
        return Some((String::new(), 0, false));
    }
    let host = host.split_once('%').map_or(host, |(ip, _)| ip);
    let ip6: Ipv6Addr = host.parse().ok()?;
    let port: u16 = port_s.parse().ok()?;
    if let Some(v4) = ip6.to_ipv4_mapped() {
        if v4.is_unspecified() {
            return Some((String::new(), 0, false));
        }
        return Some((v4.to_string(), port, v4.is_loopback()));
    }
    if ip6.is_unspecified() {
        return Some((String::new(), 0, false));
    }
    Some((ip6.to_string(), port, ip6.is_loopback()))
}

fn parse_socket(field: &str, down: u64, up: u64) -> Option<Line> {
    let (proto_tag, rest) = field.split_once(' ')?;
    let (protocol, v6) = match proto_tag {
        "tcp4" => (Protocol::Tcp, false),
        "tcp6" => (Protocol::Tcp, true),
        "udp4" => (Protocol::Udp, false),
        "udp6" => (Protocol::Udp, true),
        "quic4" => (Protocol::Quic, false),
        "quic6" => (Protocol::Quic, true),
        _ => return None,
    };
    let (local_s, remote_s) = rest.split_once("<->")?;
    let (_, _, local_lo) = if v6 { parse_v6(local_s)? } else { parse_v4(local_s)? };
    let (remote, port, remote_lo) = if v6 { parse_v6(remote_s)? } else { parse_v4(remote_s)? };
    // Listening or unbound TCP sockets (`*:*` / `*.*` remote) don't count.
    if protocol == Protocol::Tcp && remote.is_empty() {
        return Some(Line::Skip);
    }
    Some(Line::Socket(SocketReport {
        protocol,
        key: field.to_owned(),
        remote,
        port,
        down,
        up,
        loopback: local_lo || remote_lo,
    }))
}

/// Parses one line of `nettop -n -x -t external -J bytes_in,bytes_out -L 0 -s 2` from the right so
/// process names containing spaces, dots, parentheses, or commas stay intact.
fn parse_line(raw: &str) -> Option<Line> {
    let line = raw.trim_end_matches('\r');
    if line.is_empty() {
        return Some(Line::Skip);
    }
    if line == HEADER {
        return Some(Line::Header);
    }
    let rest = line.strip_suffix(',')?;
    let (rest, up_s) = rest.rsplit_once(',')?;
    let (rest, down_s) = rest.rsplit_once(',')?;
    let (_, field) = rest.split_once(',')?;
    let down = parse_bytes(down_s)?;
    let up = parse_bytes(up_s)?;
    if let Some(socket) = parse_socket(field, down, up) {
        return Some(socket);
    }
    let (name, pid_s) = field.rsplit_once('.')?;
    let pid: i32 = pid_s.parse().ok()?;
    (pid >= 0).then(|| Line::Process { pid, name: name.to_owned(), down, up })
}

#[derive(Default)]
struct StreamParser {
    buf: Vec<u8>,
    in_report: bool,
    report_now: u64,
    current: Option<ProcessReport>,
    last_activity: Option<Instant>,
}

impl StreamParser {
    fn push(
        &mut self,
        bytes: &[u8],
        now: u64,
        at: Instant,
        tracker: &mut Tracker,
        connections: &mut Connections,
        resolve: &mut impl FnMut(i32, &str) -> ProcessIdentity,
    ) {
        if bytes.is_empty() {
            return;
        }
        self.buf.extend_from_slice(bytes);
        self.last_activity = Some(at);
        let mut start = 0;
        while let Some(rel) = self.buf[start..].iter().position(|&b| b == b'\n') {
            let end = start + rel;
            let parsed = parse_line(&String::from_utf8_lossy(&self.buf[start..end]));
            if let Some(parsed) = parsed {
                self.feed(parsed, now, tracker, connections, resolve);
            }
            start = end + 1;
        }
        if start > 0 {
            self.buf.drain(..start);
        }
    }

    fn feed(
        &mut self,
        parsed: Line,
        now: u64,
        tracker: &mut Tracker,
        connections: &mut Connections,
        resolve: &mut impl FnMut(i32, &str) -> ProcessIdentity,
    ) {
        match parsed {
            Line::Header => {
                if let Some(proc) = self.current.take() {
                    tracker.apply_process(&proc, self.report_now, connections, resolve);
                }
                tracker.begin_report();
                self.in_report = true;
                self.report_now = now;
            }
            Line::Process { pid, name, down, up } => {
                if !self.in_report {
                    return;
                }
                if let Some(proc) = self.current.take() {
                    tracker.apply_process(&proc, self.report_now, connections, resolve);
                }
                self.current = Some(ProcessReport { pid, fallback_name: name, down, up, sockets: Vec::new() });
            }
            Line::Socket(sock) => {
                if let Some(proc) = &mut self.current {
                    proc.sockets.push(sock);
                }
            }
            Line::Skip => {}
        }
    }

    fn flush_if_quiet(
        &mut self,
        at: Instant,
        tracker: &mut Tracker,
        connections: &mut Connections,
        resolve: &mut impl FnMut(i32, &str) -> ProcessIdentity,
    ) {
        if self.current.is_some()
            && self.buf.is_empty()
            && self.last_activity.is_some_and(|t| at.saturating_duration_since(t) >= QUIET_FLUSH)
        {
            if let Some(proc) = self.current.take() {
                tracker.apply_process(&proc, self.report_now, connections, resolve);
            }
            self.last_activity = None;
        }
    }

    fn flush_pending(
        &mut self,
        tracker: &mut Tracker,
        connections: &mut Connections,
        resolve: &mut impl FnMut(i32, &str) -> ProcessIdentity,
    ) {
        if self.buf.is_empty()
            && let Some(proc) = self.current.take()
        {
            tracker.apply_process(&proc, self.report_now, connections, resolve);
        }
        self.last_activity = None;
    }

    fn next_flush(&self) -> Option<Instant> {
        if self.current.is_some() && self.buf.is_empty() {
            self.last_activity.map(|t| t + QUIET_FLUSH)
        } else {
            None
        }
    }
}

struct Running {
    child: Child,
    master: OwnedFd,
}

impl Running {
    fn stop(mut self) {
        // Closing the pty master sends SIGHUP to nettop's session immediately.
        drop(self.master);
        // SAFETY: `id` is our live child pid, not yet reaped.
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => return,
                Ok(None) if Instant::now() >= deadline => break,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_nettop() -> io::Result<Running> {
    let (mut master_raw, mut slave_raw) = (-1, -1);
    // SAFETY: `openpty` writes two new file descriptors on success.
    if unsafe { libc::openpty(&mut master_raw, &mut slave_raw, null_mut(), null_mut(), null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both descriptors were just created by `openpty`.
    let master = unsafe { OwnedFd::from_raw_fd(master_raw) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave_raw) };

    // SAFETY: valid open descriptors; set close-on-exec on both and nonblocking on master.
    unsafe {
        libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC);
        let flags = libc::fcntl(master.as_raw_fd(), libc::F_GETFL);
        if flags < 0 || libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }

    let mut cmd = Command::new(NETTOP);
    cmd.args(NETTOP_ARGS).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let sfd = slave.as_raw_fd();
    // SAFETY: runs in the forked child before `exec` using only async-signal-safe POSIX calls.
    unsafe {
        cmd.pre_exec(move || {
            let mut empty: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut empty);
            libc::sigprocmask(libc::SIG_SETMASK, &empty, null_mut());
            for sig in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM, libc::SIGPIPE] {
                libc::signal(sig, libc::SIG_DFL);
            }
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::ioctl(sfd, libc::TIOCSCTTY as libc::c_ulong, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::dup2(sfd, 0) < 0 || libc::dup2(sfd, 1) < 0 {
                return Err(io::Error::last_os_error());
            }
            if sfd > 2 {
                libc::close(sfd);
            }
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    drop(slave);
    Ok(Running { child, master })
}

/// Long-lived `/usr/bin/nettop` follower. Never blocks the server loop and restarts `nettop` after
/// a delay if it exits. `Drop` tears down the pty and reaps the child.
pub struct Follower {
    running: Option<Running>,
    restart_at: Option<Instant>,
    parser: StreamParser,
}

impl Follower {
    /// Starts `/usr/bin/nettop`, or returns `None` if it cannot be started.
    pub fn open() -> Option<Self> {
        let running = spawn_nettop().ok()?;
        Some(Self { running: Some(running), restart_at: None, parser: StreamParser::default() })
    }

    /// Nonblocking pty descriptor for the server's `poll` loop.
    pub fn fd(&self) -> Option<RawFd> { self.running.as_ref().map(|r| r.master.as_raw_fd()) }

    /// Earliest time the server loop should wake to flush a quiet report or restart `nettop`.
    pub fn next_wake(&self) -> Option<Instant> { self.parser.next_flush().or(self.restart_at) }

    /// Drains any available output without blocking, flushes quiet reports, and restarts `nettop`
    /// once its backoff delay has elapsed.
    pub fn poll(&mut self, tracker: &mut Tracker, connections: &mut Connections) {
        let at = Instant::now();
        let now = wall_secs();
        let mut exited = false;

        if let Some(run) = &self.running {
            let mut buf = [0u8; 16_384];
            loop {
                // SAFETY: `buf` is valid for `buf.len()` bytes and `master` is open and nonblocking.
                let n = unsafe { libc::read(run.master.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                if n > 0 {
                    self.parser.push(&buf[..n as usize], now, at, tracker, connections, &mut resolve_process);
                } else if n == 0 {
                    exited = true;
                    break;
                } else {
                    let err = io::Error::last_os_error();
                    if err.kind() == ErrorKind::Interrupted {
                        continue;
                    }
                    if err.kind() == ErrorKind::WouldBlock {
                        break;
                    }
                    // macOS returns EIO on the pty master once the slave side closes.
                    exited = true;
                    break;
                }
            }
        }

        if exited {
            self.parser.flush_pending(tracker, connections, &mut resolve_process);
            if let Some(run) = self.running.take() {
                run.stop();
            }
            self.parser = StreamParser::default();
            self.restart_at = Some(at + RESTART_DELAY);
            return;
        }

        if self.running.is_some() {
            self.parser.flush_if_quiet(at, tracker, connections, &mut resolve_process);
        } else if self.restart_at.is_some_and(|due| at >= due) {
            match spawn_nettop() {
                Ok(run) => {
                    self.running = Some(run);
                    self.restart_at = None;
                    self.parser = StreamParser::default();
                    tracker.reset_baseline();
                }
                Err(_) => self.restart_at = Some(at + RESTART_DELAY),
            }
        }
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        if let Some(run) = self.running.take() {
            run.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::ConnectionRow;
    use crate::decode::Traffic;

    const HOUR: u64 = 1_800_000_000;

    #[test]
    fn outermost_app_and_path_names() {
        assert_eq!(
            name_from_path(
                "/Applications/Dia.app/Contents/Frameworks/ArcCore.framework/Versions/A/Helpers/Browser Helper (Aperitif).app/Contents/MacOS/Browser Helper (Aperitif)"
            ),
            Some("Dia")
        );
        assert_eq!(
            name_from_path("/Applications/Grok Bot.app/Contents/Frameworks/Grok Bot Helper.app/Contents/MacOS/Grok Bot Helper"),
            Some("Grok Bot")
        );
        assert_eq!(
            name_from_path("/Applications/1Password.app/Contents/Library/LoginItems/1Password Browser Helper.app/Contents/MacOS/1Password-BrowserSupport"),
            Some("1Password")
        );
        assert_eq!(name_from_path("/Applications/Xcode.app/Contents/Developer/usr/bin/git"), Some("git"));
        assert_eq!(name_from_path("/Applications/Xcode.app/Contents/MacOS/Xcode"), Some("Xcode"));
        assert_eq!(name_from_path("/usr/sbin/mDNSResponder"), Some("mDNSResponder"));
        assert_eq!(
            name_from_path(
                "/Library/SystemExtensions/uuid/io.tailscale.ipn.macsys.network-extension.systemextension/Contents/MacOS/io.tailscale.ipn.macsys.network-extension"
            ),
            Some("io.tailscale.ipn.macsys.network-extension")
        );
    }

    #[test]
    fn parses_real_nettop_lines_including_special_names_ipv6_zones_quic_and_listening() {
        assert_eq!(parse_line("time,,bytes_in,bytes_out,\r"), Some(Line::Header));
        assert_eq!(
            parse_line("11:34:44.104489,Browser Helper (Aperitif, v1.2).2702,68107941,7695,\r"),
            Some(Line::Process { pid: 2702, name: "Browser Helper (Aperitif, v1.2)".into(), down: 68_107_941, up: 7_695 })
        );
        // Listening TCP socket with empty byte counts is skipped.
        assert_eq!(parse_line("11:34:44.103419,tcp6 fd00::1.8944<->*.*,,,"), Some(Line::Skip));
        assert_eq!(parse_line("11:34:44.103400,tcp4 100.64.0.1:8944<->*:*,,,"), Some(Line::Skip));
        // IPv6 link-local with `%en0` zone strips zone and keeps canonical IP.
        assert_eq!(
            parse_line(
                "11:34:44.103953,tcp6 fe80::5:6:7:8%en0.49187<->fe80::1:2:3:4%en0.61922,4074,3959,"
            ),
            Some(Line::Socket(SocketReport {
                protocol: Protocol::Tcp,
                key: "tcp6 fe80::5:6:7:8%en0.49187<->fe80::1:2:3:4%en0.61922".into(),
                remote: "fe80::1:2:3:4".into(),
                port: 61922,
                down: 4074,
                up: 3959,
                loopback: false,
            }))
        );
        // QUIC over IPv6 and IPv4.
        assert_eq!(
            parse_line(
                "11:34:44.102772,quic6 2001:db8:1:2:3:4:5:6.52066<->2620:149:a41:880::2:3.443,20390,13427,"
            ),
            Some(Line::Socket(SocketReport {
                protocol: Protocol::Quic,
                key: "quic6 2001:db8:1:2:3:4:5:6.52066<->2620:149:a41:880::2:3.443".into(),
                remote: "2620:149:a41:880::2:3".into(),
                port: 443,
                down: 20_390,
                up: 13_427,
                loopback: false,
            }))
        );
        assert_eq!(
            parse_line("11:38:14.897089,quic4 192.168.1.24:63929<->1.1.1.1:443,10044,5641,"),
            Some(Line::Socket(SocketReport {
                protocol: Protocol::Quic,
                key: "quic4 192.168.1.24:63929<->1.1.1.1:443".into(),
                remote: "1.1.1.1".into(),
                port: 443,
                down: 10_044,
                up: 5_641,
                loopback: false,
            }))
        );
        // Unconnected UDP keeps empty remote and port 0.
        assert_eq!(
            parse_line("11:34:44.102827,udp6 *.5353<->*.*,212291024,18313289,"),
            Some(Line::Socket(SocketReport {
                protocol: Protocol::Udp,
                key: "udp6 *.5353<->*.*".into(),
                remote: String::new(),
                port: 0,
                down: 212_291_024,
                up: 18_313_289,
                loopback: false,
            }))
        );
        // Loopback sockets (v4 and v6) are flagged even if they ever slip past `-t external`.
        assert!(matches!(
            parse_line("11:34:44.102827,tcp4 127.0.0.1:50000<->127.0.0.1:8080,1000,500,"),
            Some(Line::Socket(SocketReport { loopback: true, .. }))
        ));
        assert!(matches!(
            parse_line("11:34:44.102827,tcp6 ::1.50000<->::1.8080,1000,500,"),
            Some(Line::Socket(SocketReport { loopback: true, .. }))
        ));
        // Truncated line is rejected.
        assert_eq!(parse_line("11:35:"), None);
    }

    #[test]
    fn streams_multi_report_sample_matching_real_nettop_output() {
        let sample = concat!(
            "time,,bytes_in,bytes_out,\r\n",
            "11:34:44.104456,mDNSResponder.681,434711171,49202046,\r\n",
            "11:34:44.102827,udp6 *.5353<->*.*,212291024,18313289,\r\n",
            "11:34:44.102814,udp4 *:5353<->*:*,222420147,30888757,\r\n",
            "11:34:44.104459,syspolicyd.727,20390,13427,\r\n",
            "11:34:44.102772,quic6 2001:db8:1:2:3:4:5:6.52066<->2620:149:a41:880::2:3.443,20390,13427,\r\n",
            "11:34:44.104489,Browser Helper .2702,68107941,7695,\r\n",
            "11:34:44.102939,udp4 *:5353<->*:*,23694787,0,\r\n",
            "11:34:44.102926,udp6 *.5353<->*.*,20709392,0,\r\n",
            "11:34:44.102913,udp4 *:5353<->*:*,23694787,0,\r\n",
            "time,,bytes_in,bytes_out,\r\n",
            "11:34:46.113582,mDNSResponder.681,434714409,49202116,\r\n",
            "11:34:46.106269,udp6 *.5353<->*.*,212292516,18313289,\r\n",
            "11:34:46.106207,udp4 *:5353<->*:*,222421723,30888757,\r\n",
            "11:34:46.113597,syspolicyd.727,21340,13954,\r\n",
            "11:34:46.105961,quic6 2001:db8:1:2:3:4:5:6.52066<->2620:149:a41:880::2:3.443,21340,13954,\r\n",
            "11:34:46.113726,Browser Helper .2702,68112585,7695,\r\n",
            "11:34:46.106817,udp4 *:5353<->*:*,23696363,0,\r\n",
            "11:34:46.106751,udp6 *.5353<->*.*,20710884,0,\r\n",
            "11:34:46.106684,udp4 *:5353<->*:*,23696363,0,\r\n",
            "11:34:46.113839,dlh2.9999,6015000,45000,\r\n",
        );
        let mut parser = StreamParser::default();
        let mut tracker = Tracker::default();
        let mut conns = Connections::new(24);
        let t0 = Instant::now();
        let mut resolve = |pid: i32, name: &str| ProcessIdentity {
            app: if pid == 2702 { "Dia".into() } else { name.to_owned() },
            start: Some(pid as u64),
        };
        // Feed in small irregular chunks to verify line buffering across PTY reads.
        for chunk in sample.as_bytes().chunks(37) {
            parser.push(chunk, HOUR + 10, t0, &mut tracker, &mut conns, &mut resolve);
        }
        parser.flush_if_quiet(t0 + QUIET_FLUSH, &mut tracker, &mut conns, &mut resolve);

        // mDNSResponder grew by 3238 in / 70 out: 3068 in on open UDP sockets + 170 in / 70 out unexplained.
        assert_eq!(tracker.by_pid().get(&681), Some(&Traffic { down: 3_238, up: 70 }));
        let mdns: Vec<_> = conns.all().into_iter().filter(|r| r.app == "mDNSResponder").collect();
        assert_eq!(
            mdns,
            [
                ConnectionRow {
                    at: HOUR,
                    app: "mDNSResponder".into(),
                    remote: String::new(),
                    port: 0,
                    protocol: Protocol::Unknown,
                    count: 0,
                    down: 170,
                    up: 70,
                    first: HOUR + 10,
                    last: HOUR + 10,
                },
                ConnectionRow {
                    at: HOUR,
                    app: "mDNSResponder".into(),
                    remote: String::new(),
                    port: 0,
                    protocol: Protocol::Udp,
                    count: 0,
                    down: 3_068,
                    up: 0,
                    first: HOUR + 10,
                    last: HOUR + 10,
                },
            ]
        );
        // syspolicyd pre-existing QUIC socket: count = 0, exact delta.
        let sysp: Vec<_> = conns.all().into_iter().filter(|r| r.app == "syspolicyd").collect();
        assert_eq!((sysp.len(), sysp[0].protocol, sysp[0].count, sysp[0].down, sysp[0].up), (1, Protocol::Quic, 0, 950, 527));
        // Dia (Browser Helper .2702) had two duplicate udp4 *:5353 + one udp6 *.5353 = 4644 total.
        assert_eq!(tracker.by_pid().get(&2702), Some(&Traffic { down: 4_644, up: 0 }));
        let dia: Vec<_> = conns.all().into_iter().filter(|r| r.app == "Dia").collect();
        assert_eq!((dia.len(), dia[0].protocol, dia[0].down), (1, Protocol::Udp, 4_644));
        // Short-lived dlh2 with no open sockets still recorded completely under unexplained.
        assert_eq!(tracker.by_pid().get(&9999), Some(&Traffic { down: 6_015_000, up: 45_000 }));
        let dlh2: Vec<_> = conns.all().into_iter().filter(|r| r.app == "dlh2").collect();
        assert_eq!((dlh2.len(), dlh2[0].remote.as_str(), dlh2[0].protocol, dlh2[0].count, dlh2[0].down), (1, "", Protocol::Unknown, 0, 6_015_000));
    }
}
