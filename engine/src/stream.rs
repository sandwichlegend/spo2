//! `spo2 stream`: this computer's readings as lines of JSON, for a client that comes over SSH.

use std::io::{self, Write};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::command::{Args, Failure, unknown};
use crate::link::{hold_stop_signals, pipe_closed, stopped_by};
use crate::machine::Sampler;
use crate::message::ServerMessage;
use crate::ssh::PROTOCOL;

const PRIMING_DELAY: Duration = Duration::from_millis(500);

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
    let (mut interval, mut once) = (2, false);
    let mut args = Args::new(args);
    while let Some(flag) = args.next() {
        match flag {
            "--interval" => interval = args.number::<u32>(flag)?.clamp(1, 60),
            "--once" => once = true,
            _ => return Err(unknown(flag)),
        }
    }
    let interval = Duration::from_secs(interval.into());
    hold_stop_signals(true);

    let mut sampler = Sampler::new();
    let _primed = sampler.sample(false);
    #[cfg(target_os = "linux")]
    let power_step = crate::linux::service::power_step_needed(&_primed);
    #[cfg(not(target_os = "linux"))]
    let power_step = None;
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
