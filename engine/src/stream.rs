//! `spo2 stream`: this computer's readings as lines of JSON, for a client that comes over SSH.

use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::command::{Args, Failure, unknown};
use crate::link::{hold_stop_signals, pipe_closed, stopped_by};
use crate::machine::{self, Sampler};
use crate::message::ServerMessage;
use crate::remote::{Relay, RemoteHello, RemoteInfo, RemoteRequest, Resume};
use crate::settings::{Settings, config_path, home_dir};
use crate::ssh::PROTOCOL;

const PRIMING_DELAY: Duration = Duration::from_millis(500);
/// How long a server gets to say hello before this samples instead, as one that hangs would.
const HELLO_WAIT: Duration = Duration::from_secs(2);
const OUT_PAUSE: usize = 1 << 20;
const MAX_STDIN_LINE: usize = 64 << 10;
const MAX_SOCK_LINE: usize = 64 << 20;

#[derive(Serialize)]
#[serde(tag = "type", rename = "hello")]
struct Hello {
    protocol: u32,
    version: &'static str,
    os: &'static str,
    arch: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    power_step: Option<&'static str>,
}

/// Ends without complaint when the client goes or a signal asks it to.
pub fn main(args: &[String]) -> Result<u8, Failure> {
    let (mut interval, mut once, mut history) = (2u32, false, false);
    let (mut since, mut history_id) = (None, None);
    let mut args = Args::new(args);
    while let Some(flag) = args.next() {
        match flag {
            "--interval" => interval = args.number::<u32>(flag)?.clamp(1, 60),
            "--once" => once = true,
            "--history" => history = true,
            "--since" => since = Some(args.number::<u64>(flag)?),
            "--history-id" => history_id = Some(args.value(flag)?.to_owned()),
            _ => return Err(unknown(flag)),
        }
    }
    if !history && (since.is_some() || history_id.is_some()) {
        return Err(Failure::misuse("--since and --history-id require --history"));
    }
    hold_stop_signals(true);

    if !history {
        return plain_stream(interval, once);
    }

    let home = home_dir();
    let config = config_path(&home);
    let settings = Settings::load(&config);
    let socket = machine::data_dir(&home).join("server.sock");
    if let Ok(sock) = UnixStream::connect(&socket)
        && greets(&sock, HELLO_WAIT) == Some(true)
    {
        let info = relay_info(&settings, linux_power_step(None));
        relay_server(sock, Relay::new(info, Resume { since, history_id }), &config, info.power_step, once, false);
        return Ok(0);
    }

    let mut sampler = Sampler::new();
    let primed = sampler.sample(false);
    let info = RemoteInfo {
        power_step: linux_power_step(Some(&primed)),
        interval_secs: interval,
        history: false,
        history_hours: settings.history_hours,
    };
    if let Some((sock, watching)) = sample_with_stdin(sampler, interval, once, info, &socket) {
        let power_step = info.power_step;
        let info = relay_info(&Settings::load(&config), power_step);
        // The client dropped its minutes at the first hello, so it needs them all.
        relay_server(sock, Relay::new(info, Resume::default()), &config, power_step, false, watching);
    }
    Ok(0)
}

pub fn relay_info(settings: &Settings, power_step: Option<&'static str>) -> RemoteInfo {
    RemoteInfo {
        power_step,
        interval_secs: settings.interval_secs,
        history: settings.save_history,
        history_hours: settings.history_hours,
    }
}

pub fn linux_power_step(sample: Option<&crate::snapshot::Snapshot>) -> Option<&'static str> {
    #[cfg(target_os = "linux")]
    {
        if let Some(s) = sample {
            crate::linux::service::power_step_needed(s)
        } else {
            let mut sampler = Sampler::new();
            let s = sampler.sample(false);
            crate::linux::service::power_step_needed(&s)
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = sample;
        None
    }
}

fn plain_stream(interval: u32, once: bool) -> Result<u8, Failure> {
    let interval = Duration::from_secs(interval.into());
    let mut sampler = Sampler::new();
    let primed = sampler.sample(false);
    let power_step = linux_power_step(Some(&primed));
    let (version, os, arch) = (env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);
    let hello = Hello { protocol: PROTOCOL, version, os, arch, power_step };

    let send = |line: String| io::stdout().write_all(line.as_bytes()).is_ok();
    let mut going = send(serde_json::to_string(&hello).expect("hello has string keys") + "\n");
    let mut due = Instant::now() + PRIMING_DELAY;
    while going && wait_until(due) {
        going = send(ServerMessage::Sample(&sampler.sample(false)).line()) && !once;
        due = (due + interval).max(Instant::now() + interval / 2);
    }
    Ok(0)
}

fn set_nonblocking(fd: i32) -> bool {
    // SAFETY: `fcntl` operates on a valid open file descriptor.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) >= 0
    }
}

fn read_fd(fd: i32, buf: &mut [u8]) -> io::Result<usize> {
    // SAFETY: `buf` is valid for `buf.len()` writable bytes.
    let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 { Err(io::Error::last_os_error()) } else { Ok(n as usize) }
}

fn write_fd(fd: i32, buf: &[u8]) -> io::Result<usize> {
    // SAFETY: `buf` is valid for `buf.len()` readable bytes.
    let n = unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) };
    if n < 0 { Err(io::Error::last_os_error()) } else { Ok(n as usize) }
}

/// Whether a server sent something within `wait`. None when it hung up.
fn greets(sock: &UnixStream, wait: Duration) -> Option<bool> {
    let mut pfd = libc::pollfd { fd: sock.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: `pfd` holds one open descriptor.
    unsafe { libc::poll(&mut pfd, 1, wait.as_millis() as i32) };
    (pfd.revents & !libc::POLLIN == 0).then_some(pfd.revents != 0)
}

/// Passes on the whole lines in `buf`. What came before `new` was looked through already.
fn drain_lines(buf: &mut Vec<u8>, new: usize, mut each: impl FnMut(&str)) {
    let Some(whole) = buf[new..].iter().rposition(|&b| b == b'\n').map(|at| new + at + 1) else { return };
    let block: Vec<u8> = buf.drain(..whole).collect();
    for raw in block.split(|&b| b == b'\n') {
        if raw.is_empty() {
            continue;
        }
        if let Ok(line) = std::str::from_utf8(raw) {
            each(line.trim_end_matches('\r'));
        }
    }
}

fn flush_stdout(to_stdout: &mut Vec<u8>) -> bool {
    let mut sent = 0;
    while sent < to_stdout.len() {
        match write_fd(libc::STDOUT_FILENO, &to_stdout[sent..]) {
            Ok(0) => return false,
            Ok(n) => sent += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(_) => return false,
        }
    }
    to_stdout.drain(..sent);
    true
}

fn flush_sock(sock: &mut UnixStream, to_sock: &mut Vec<u8>) -> bool {
    let mut sent = 0;
    while sent < to_sock.len() {
        match sock.write(&to_sock[sent..]) {
            Ok(0) => return false,
            Ok(n) => sent += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(_) => return false,
        }
    }
    to_sock.drain(..sent);
    true
}

/// Relays `server.sock` to stdout and allowed client requests from stdin to `server.sock`.
/// Exits as soon as stdin closes, stdout closes, `server.sock` closes, or a stop signal arrives.
fn relay_server(
    mut sock: UnixStream,
    mut relay: Relay,
    config: &Path,
    power_step: Option<&'static str>,
    once: bool,
    watching: bool,
) {
    if sock.set_nonblocking(true).is_err()
        || !set_nonblocking(libc::STDIN_FILENO)
        || !set_nonblocking(libc::STDOUT_FILENO)
    {
        return;
    }
    let (mut from_stdin, mut from_sock) = (Vec::new(), Vec::new());
    let (mut to_sock, mut to_stdout) = (Vec::new(), Vec::new());
    if watching {
        to_sock.extend_from_slice(RemoteRequest::Watch { on: true }.line().as_bytes());
    }
    let mut chunk = [0u8; 8192];
    let mut done = false;

    while stopped_by() == 0 && !pipe_closed(libc::STDOUT_FILENO) {
        if done && to_stdout.is_empty() {
            return;
        }
        let read_sock = !done && to_stdout.len() < OUT_PAUSE;
        let sock_events = if read_sock { libc::POLLIN } else { 0 }
            | if !to_sock.is_empty() { libc::POLLOUT } else { 0 };
        let stdout_events = if !to_stdout.is_empty() { libc::POLLOUT } else { 0 };
        let mut fds = [
            libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 },
            // Left out when there is nothing to do, or a hang-up would keep waking this.
            libc::pollfd { fd: if sock_events == 0 { -1 } else { sock.as_raw_fd() }, events: sock_events, revents: 0 },
            libc::pollfd { fd: libc::STDOUT_FILENO, events: stdout_events, revents: 0 },
        ];
        // SAFETY: `fds` holds 3 open file descriptors.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 200) };
        if ready < 0 {
            if io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if ready == 0 {
            continue;
        }
        if fds[2].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            return;
        }
        if fds[2].revents & libc::POLLOUT != 0 && !flush_stdout(&mut to_stdout) {
            return;
        }
        if fds[0].revents != 0 {
            let new = from_stdin.len();
            loop {
                match read_fd(libc::STDIN_FILENO, &mut chunk) {
                    Ok(0) => return,
                    Ok(n) => {
                        from_stdin.extend_from_slice(&chunk[..n]);
                        if from_stdin.len() > MAX_STDIN_LINE {
                            return;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => return,
                }
            }
            drain_lines(&mut from_stdin, new, |line| {
                if let Some(req) = RemoteRequest::parse(line) {
                    to_sock.extend_from_slice(req.line().as_bytes());
                }
            });
            if !to_sock.is_empty() && !flush_sock(&mut sock, &mut to_sock) {
                return;
            }
        }
        if fds[1].revents & libc::POLLOUT != 0 && !flush_sock(&mut sock, &mut to_sock) {
            return;
        }
        if read_sock && fds[1].revents & !libc::POLLOUT != 0 {
            let mut sock_eof = false;
            let new = from_sock.len();
            while to_stdout.len() < OUT_PAUSE {
                match sock.read(&mut chunk) {
                    Ok(0) => {
                        sock_eof = true;
                        break;
                    }
                    Ok(n) => {
                        from_sock.extend_from_slice(&chunk[..n]);
                        if from_sock.len() > MAX_SOCK_LINE {
                            return;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => return,
                }
            }
            // Before the samples it applies to, as the client clears its readings when the pace changes.
            if from_sock[new..].contains(&b'\n')
                && let Some(hello) = relay.update(relay_info(&Settings::load(config), power_step))
            {
                to_stdout.extend_from_slice(hello.as_bytes());
            }
            drain_lines(&mut from_sock, new, |line| {
                if let Some(out) = relay.translate(line).filter(|_| !done) {
                    to_stdout.extend_from_slice(out.as_bytes());
                    done = once && out.starts_with(r#"{"type":"sample""#);
                }
            });
            if !to_stdout.is_empty() && !flush_stdout(&mut to_stdout) {
                return;
            }
            if sock_eof {
                return;
            }
        }
    }
}

/// Samples directly while no `spo2 serve` answers `server.sock`, honouring `watch` on stdin. Once one does,
/// as when it starts after a reboot, returns the connection to it and whether the client is watching.
fn sample_with_stdin(
    mut sampler: Sampler,
    interval: u32,
    once: bool,
    info: RemoteInfo,
    socket: &Path,
) -> Option<(UnixStream, bool)> {
    let interval = Duration::from_secs(interval.into());
    if io::stdout().write_all(RemoteHello::new(info, None, None).line().as_bytes()).is_err() {
        return None;
    }
    if !set_nonblocking(libc::STDIN_FILENO) {
        return None;
    }
    let mut watching = false;
    let mut from_stdin = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut last_sample: Option<Instant> = None;
    let mut server: Option<UnixStream> = None;
    let mut due = Instant::now() + PRIMING_DELAY;

    while stopped_by() == 0 && !pipe_closed(libc::STDOUT_FILENO) {
        let left = due.saturating_duration_since(Instant::now());
        let wait_ms = left.min(Duration::from_millis(200)).as_millis() as i32;
        let mut pfd = libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 };
        // SAFETY: `pfd` holds one valid descriptor (`STDIN_FILENO`).
        let ready = unsafe { libc::poll(&mut pfd, 1, wait_ms) };
        if ready < 0 {
            if io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        if ready > 0 && pfd.revents != 0 {
            let new = from_stdin.len();
            loop {
                match read_fd(libc::STDIN_FILENO, &mut chunk) {
                    Ok(0) => return None,
                    Ok(n) => {
                        from_stdin.extend_from_slice(&chunk[..n]);
                        if from_stdin.len() > MAX_STDIN_LINE {
                            return None;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => return None,
                }
            }
            let was_watching = watching;
            drain_lines(&mut from_stdin, new, |line| {
                if let Some(RemoteRequest::Watch { on }) = RemoteRequest::parse(line) {
                    watching = on;
                }
            });
            if watching && !was_watching && let Some(at) = last_sample {
                due = due.min(at + PRIMING_DELAY);
            }
        }
        if Instant::now() >= due {
            // One connection is kept to a server that hangs, as more would fill its queue.
            if !once {
                server = server.or_else(|| UnixStream::connect(socket).ok());
                match server.as_ref().map(|sock| greets(sock, Duration::from_millis(100))) {
                    Some(Some(true)) => return server.map(|sock| (sock, watching)),
                    Some(None) => server = None,
                    _ => {}
                }
            }
            let line = ServerMessage::Sample(&sampler.sample(watching)).line();
            if io::stdout().write_all(line.as_bytes()).is_err() || once {
                return None;
            }
            last_sample = Some(Instant::now());
            due = (due + interval).max(Instant::now() + interval / 2);
        }
    }
    None
}

/// Returns false if it is time to end instead.
fn wait_until(due: Instant) -> bool {
    while stopped_by() == 0 && !pipe_closed(libc::STDOUT_FILENO) {
        let left = due.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        sleep(left.min(Duration::from_millis(200)));
    }
    false
}
