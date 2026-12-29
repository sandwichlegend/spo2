//! `spo2 stream`: this computer's readings as lines of JSON, for a client that comes over SSH.

use std::io::{self, BufRead, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::command::{Args, Failure, unknown};
use crate::direct_client::{Greeting, open};
use crate::link::{hold_stop_signals, pipe_closed, stopped_by};
use crate::machine::{Sampler, data_dir, host_name, power_step_needed};
use crate::message::ServerMessage;
use crate::servers::load_list;
use crate::settings::home_dir;
use crate::ssh::PROTOCOL;

const PRIMING_DELAY: Duration = Duration::from_millis(500);
const START_WAIT: Duration = Duration::from_secs(5);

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
    let (mut interval, mut once, mut from) = (2, false, None);
    let mut args = Args::new(args);
    while let Some(flag) = args.next() {
        match flag {
            "--interval" => interval = args.number::<u32>(flag)?.clamp(1, 60),
            "--once" => once = true,
            "--from" => from = Some(args.value(flag)?),
            "--history" => return relay(),
            _ => return Err(unknown(flag)),
        }
    }
    if let Some(name) = from {
        return read_paired(name, once);
    }
    let interval = Duration::from_secs(interval.into());
    hold_stop_signals(true);

    let mut sampler = Sampler::new();
    let power_step = power_step_needed(&sampler.sample(false));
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

/// Passes on all that a paired server says, or no more than its first reading.
fn read_paired(name: &str, once: bool) -> Result<u8, Failure> {
    let entry = load_list(&home_dir()).into_iter().find(|s| s.name == name);
    let server = entry.and_then(|s| s.direct).ok_or_else(|| Failure::nothing(format!("{name} isn't paired")))?;
    let lines = open(&server, &Greeting { name: host_name(), secret: None, follow: None }).map_err(Failure::nothing)?;
    for line in lines.split(b'\n').map_while(Result::ok) {
        let sent = io::stdout().write_all(&[&line[..], b"\n"].concat());
        if sent.is_err() || once && line.starts_with(br#"{"type":"sample""#) {
            break;
        }
    }
    Ok(0)
}

/// Passes on all that the server on this computer says, its history first. Starts it if none runs.
/// Fails with 2, as an older `spo2` does here, so that the app asks for readings only.
fn relay() -> Result<u8, Failure> {
    let path = data_dir(&home_dir()).join("server.sock");
    let mut server = UnixStream::connect(&path);
    if server.is_err() {
        // In its own group, so that it outlives this connection.
        let started = std::env::current_exe().and_then(|spo2| {
            Command::new(spo2).arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()
        });
        started.map_err(|e| Failure::misuse(format!("can't start the server: {e}")))?;
        let deadline = Instant::now() + START_WAIT;
        while server.is_err() && Instant::now() < deadline {
            sleep(Duration::from_millis(50));
            server = UnixStream::connect(&path);
        }
    }
    let mut server = server.map_err(|e| Failure::misuse(format!("can't reach the server: {e}")))?;
    io::copy(&mut server, &mut io::stdout()).ok();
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
