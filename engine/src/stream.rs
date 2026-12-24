use std::io::{self, Write};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::command::{Args, Failure, unknown};
use crate::machine::Sampler;
use crate::message::{PROTOCOL, ServerMessage};

const PRIMING_DELAY: Duration = Duration::from_millis(500);
const DEFAULT_INTERVAL_SECS: u32 = 2;

static STREAM_WAKE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_stream_signal(_: libc::c_int) {
    // SAFETY: `write` is async-signal-safe and `STREAM_WAKE` stays open for the process.
    unsafe { libc::write(STREAM_WAKE.load(Ordering::Relaxed), [0u8].as_ptr().cast(), 1) };
}

#[derive(Serialize)]
struct StreamHello<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    protocol: u32,
    version: &'a str,
    os: &'a str,
    arch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    power_step: Option<&'a str>,
}

pub fn main(args: &[String]) -> Result<u8, Failure> {
    let (mut interval_secs, mut once) = (DEFAULT_INTERVAL_SECS, false);
    let mut args = Args::new(args);
    while let Some(flag) = args.next() {
        match flag {
            "--interval" => interval_secs = args.number::<u32>(flag)?.clamp(1, 60),
            "--once" => once = true,
            _ => return Err(unknown(flag)),
        }
    }

    let signals = stop_signals().map_err(|e| Failure::nothing(format!("can't watch signals: {e}")))?;
    // Ignore SIGPIPE so a closed SSH stdout returns EPIPE cleanly from write().
    // SAFETY: ignoring SIGPIPE is standard before handling write errors directly.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };

    let mut sampler = Sampler::new();
    let primed = sampler.sample(false);
    let power_step = missing_power_step(&primed);
    let hello = StreamHello {
        kind: "hello",
        protocol: PROTOCOL,
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        power_step,
    };
    let hello_line = serde_json::to_string(&hello).expect("hello has string keys") + "\n";
    let mut out = io::stdout().lock();
    if out.write_all(hello_line.as_bytes()).and_then(|()| out.flush()).is_err() {
        return Ok(0);
    }

    let interval = Duration::from_secs(u64::from(interval_secs));
    let mut due = Instant::now() + PRIMING_DELAY;
    loop {
        if !wait_until(due, &signals) {
            return Ok(0);
        }
        let sample = sampler.sample(false);
        let line = ServerMessage::Sample(&sample).line();
        if out.write_all(line.as_bytes()).and_then(|()| out.flush()).is_err() {
            return Ok(0);
        }
        if once {
            return Ok(0);
        }
        due = (due + interval).max(Instant::now() + interval / 2);
    }
}

#[cfg(target_os = "linux")]
fn missing_power_step(s: &crate::snapshot::Snapshot) -> Option<&'static str> {
    crate::linux::service::power_step_needed(s)
}

#[cfg(not(target_os = "linux"))]
fn missing_power_step(_: &crate::snapshot::Snapshot) -> Option<&'static str> {
    None
}

fn stop_signals() -> io::Result<UnixStream> {
    let (reader, writer) = UnixStream::pair()?;
    writer.set_nonblocking(true)?;
    STREAM_WAKE.store(writer.into_raw_fd(), Ordering::Relaxed);
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: the handler only writes one byte to a nonblocking descriptor.
        unsafe { libc::signal(signal, on_stream_signal as extern "C" fn(libc::c_int) as libc::sighandler_t) };
    }
    Ok(reader)
}

fn stdout_closed() -> bool {
    let mut pfd = libc::pollfd { fd: libc::STDOUT_FILENO, events: libc::POLLOUT, revents: 0 };
    // SAFETY: single valid pollfd entry.
    unsafe { libc::poll(&mut pfd, 1, 0) > 0 && (pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 }
}

fn wait_until(due: Instant, signals: &UnixStream) -> bool {
    loop {
        if stdout_closed() {
            return false;
        }
        let left = due.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        let wait_ms = left.as_micros().div_ceil(1000).min(200) as i32;
        let mut fd = libc::pollfd { fd: signals.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: `fd` is a single valid pollfd entry.
        if unsafe { libc::poll(&mut fd, 1, wait_ms) } > 0 && fd.revents != 0 {
            return false;
        }
    }
}
