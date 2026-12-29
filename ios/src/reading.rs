//! One look at a paired server, for the Swift that draws the widgets and the Live Activity. The app and the
//! widgets each have a copy of this, as iOS runs them apart.

use std::ffi::{CStr, CString, c_char};
use std::io::BufRead;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::direct_client::{Follow, Greeting, open};
use crate::engine::Snapshot;
use crate::glance::{Glance, percent, thinned};
use crate::server_list::Direct;

/// What iOS gives a widget to finish in is not much more.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long ago, in seconds, the last saved minute may have begun to pass for now.
const FRESH: u64 = 5 * 60;

impl Glance {
    pub fn new(s: &Snapshot, line: &[f32], span: u64) -> Self {
        Self {
            at: now(),
            cpu: s.cpu_usage,
            memory: percent(s.memory_used, s.memory_total),
            gpu: s.gpu_usage,
            temperature: s.cpu_temp,
            watts: s.system_watts,
            down: s.net_down,
            up: s.net_up,
            line: thinned(line),
            span,
        }
    }

    /// The last of a server's saved minutes, and CPU over the `hours` before it. None if they don't reach until now.
    fn saved(minutes: &[Minute], hours: usize) -> Option<Self> {
        let last = minutes.last().filter(|m| m.at + FRESH > now())?;
        let mut line = vec![f32::NAN; hours * 60];
        for m in minutes {
            // A server that was off or asleep has no minutes for that time.
            if let Some(i) = (line.len() - 1).checked_sub((last.at.saturating_sub(m.at) / 60) as usize) {
                line[i] = or_nan(m.cpu);
            }
        }
        Some(Self {
            at: last.at + 60,
            cpu: or_nan(last.cpu),
            memory: or_nan(last.memory),
            gpu: or_nan(last.gpu),
            temperature: or_nan(last.temperature),
            watts: or_nan(last.watts),
            down: or_nan(last.net_down),
            up: or_nan(last.net_up),
            line: thinned(&line),
            span: line.len() as u64 * 60,
        })
    }
}

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

fn or_nan(v: Option<f32>) -> f32 { v.unwrap_or(f32::NAN) }

/// `Minute` in engine/src/history.rs.
#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct Minute {
    at: u64,
    cpu: Option<f32>,
    gpu: Option<f32>,
    memory: Option<f32>,
    temperature: Option<f32>,
    watts: Option<f32>,
    net_down: Option<f32>,
    net_up: Option<f32>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Said {
    Minutes { minutes: Vec<Minute> },
    Recent { samples: Vec<Snapshot> },
    Sample(Box<Snapshot>),
    #[serde(other)]
    Else,
}

/// Connects, and hangs up as soon as it can. The graph goes back `hours`, or with 0 only a few minutes.
///
/// With `hours` the saved minutes are enough, and come first. iOS stops widgets that take more than some 30 MB, and the
/// recent samples after them can take 7 MB a server.
fn read(server: &Direct, hours: usize) -> Option<Glance> {
    // Only a client that isn't paired yet needs a name.
    let said = open(server, &Greeting { name: String::new(), secret: None, follow: None }).ok()?;
    said.get_ref().stream().set_read_timeout(Some(PATIENCE)).ok()?;
    let mut recent = Vec::new();
    for text in said.split(b'\n') {
        match serde_json::from_slice(&text.ok()?) {
            Ok(Said::Minutes { minutes }) if hours > 0 => {
                if let Some(reading) = Glance::saved(&minutes, hours) {
                    return Some(reading);
                }
            }
            Ok(Said::Recent { samples }) => recent = samples,
            Ok(Said::Sample(now)) => {
                let line: Vec<f32> = recent.iter().chain([&*now]).map(|s| s.cpu_usage).collect();
                let span = recent.first().map_or(0, |first| now.uptime_secs.saturating_sub(first.uptime_secs));
                return Some(Glance::new(&now, &line, span));
            }
            _ => {}
        }
    }
    None
}

/// Takes a [`Direct`] and gives a [`Glance`], both as JSON, or null without an answer.
///
/// # Safety
/// `server` is a C string. What this returns is for `spo2_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spo2_read(server: *const c_char, hours: u32) -> *mut c_char {
    // SAFETY: the caller gives a C string.
    let server = unsafe { CStr::from_ptr(server) };
    let reading = serde_json::from_slice(server.to_bytes()).ok().and_then(|server| read(&server, hours as usize));
    let text = reading.and_then(|reading| CString::new(serde_json::to_vec(&reading).ok()?).ok());
    text.map_or(std::ptr::null_mut(), CString::into_raw)
}

/// # Safety
/// `text` came from `spo2_read` and isn't used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spo2_free(text: *mut c_char) {
    // SAFETY: `into_raw` made it.
    drop(unsafe { CString::from_raw(text) });
}

/// Asks a server to keep a Live Activity up to date. Returns whether it will, which older ones don't.
fn follow(server: &Direct, follow: Follow) -> bool {
    #[derive(Deserialize)]
    struct Hello {
        #[serde(default)]
        follows: bool,
    }
    let Ok(mut said) = open(server, &Greeting { name: String::new(), secret: None, follow: Some(follow) }) else { return false };
    let mut hello = String::new();
    said.read_line(&mut hello).is_ok() && serde_json::from_str::<Hello>(&hello).is_ok_and(|hello| hello.follows)
}

/// Takes a [`Direct`] and a [`Follow`] as JSON.
///
/// # Safety
/// Both are C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spo2_ask(server: *const c_char, asked: *const c_char) -> bool {
    // SAFETY: the caller gives C strings.
    let (server, asked) = unsafe { (CStr::from_ptr(server), CStr::from_ptr(asked)) };
    match (serde_json::from_slice(server.to_bytes()), serde_json::from_slice(asked.to_bytes())) {
        (Ok(server), Ok(asked)) => follow(&server, asked),
        _ => false,
    }
}
