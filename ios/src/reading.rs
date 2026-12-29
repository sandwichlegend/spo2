//! One look at a paired server, for the Swift that draws the widgets and the Live Activity. The app and the
//! widgets each have a copy of this, as iOS runs them apart.

use std::ffi::{CStr, CString, c_char};
use std::io::BufRead;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::direct_client::{Greeting, open};
use crate::engine::Snapshot;
use crate::glance::{Glance, metric, thinned};
use crate::server_list::Direct;

/// What iOS gives a widget to finish in is not much more.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long ago, in seconds, the last saved minute may have begun to pass for now.
const FRESH: u64 = 5 * 60;

impl Glance {
    /// The last of a server's saved minutes, and what `graph` names over the `hours` before it. None if they don't reach until now.
    fn saved(minutes: &[Minute], hours: usize, graph: &str) -> Option<Self> {
        let last = minutes.last().filter(|m| m.at + FRESH > now())?;
        let mut line = vec![f32::NAN; hours * 60];
        for m in minutes {
            // A server that was off or asleep has no minutes for that time.
            if let Some(i) = (line.len() - 1).checked_sub((last.at.saturating_sub(m.at) / 60) as usize) {
                line[i] = m.metric(graph);
            }
        }
        Some(Self {
            at: last.at + 60,
            cpu: or_nan(last.cpu),
            memory: or_nan(last.memory),
            gpu: or_nan(last.gpu),
            pressure: or_nan(last.pressure),
            temperature: or_nan(last.temperature),
            watts: or_nan(last.watts),
            fan: f32::NAN,
            battery: f32::NAN,
            down: or_nan(last.net_down),
            up: or_nan(last.net_up),
            disk: last.metric("disk"),
            line: thinned(&line),
            span: line.len() as u64 * 60,
        })
    }
}

pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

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
    pressure: Option<f32>,
    temperature: Option<f32>,
    watts: Option<f32>,
    net_down: Option<f32>,
    net_up: Option<f32>,
    disk_read: Option<f32>,
    disk_write: Option<f32>,
}

impl Minute {
    /// Like [`metric`], of what is saved.
    fn metric(&self, name: &str) -> f32 {
        let most = |a, b| or_nan(a).max(or_nan(b));
        match name {
            "cpu" => or_nan(self.cpu),
            "gpu" => or_nan(self.gpu),
            "memory" => or_nan(self.memory),
            "pressure" => or_nan(self.pressure),
            "temperature" => or_nan(self.temperature),
            "power" => or_nan(self.watts),
            "network" => most(self.net_down, self.net_up),
            "disk" => most(self.disk_read, self.disk_write),
            _ => f32::NAN,
        }
    }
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
fn read(server: &Direct, hours: usize, graph: &str) -> Option<Glance> {
    // Only a client that isn't paired yet needs a name.
    let said = open(server, &Greeting { name: String::new(), ..Greeting::default() }).ok()?;
    said.get_ref().stream().set_read_timeout(Some(PATIENCE)).ok()?;
    let mut recent = Vec::new();
    for text in said.split(b'\n') {
        match serde_json::from_slice(&text.ok()?) {
            Ok(Said::Minutes { minutes }) if hours > 0 => {
                if let Some(reading) = Glance::saved(&minutes, hours, graph) {
                    return Some(reading);
                }
            }
            Ok(Said::Recent { samples }) => recent = samples,
            Ok(Said::Sample(now)) => {
                let line: Vec<f32> = recent.iter().chain([&*now]).map(|s| metric(graph, s)).collect();
                let span = recent.first().map_or(0, |first| now.uptime_secs.saturating_sub(first.uptime_secs));
                return Some(Glance::new(self::now(), &now, &line, span));
            }
            _ => {}
        }
    }
    None
}

/// Takes a [`Direct`] and gives a [`Glance`], both as JSON, or null without an answer.
///
/// The graph is of what `graph` names.
///
/// # Safety
/// The two texts are C strings. What this returns is for `spo2_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spo2_read(server: *const c_char, hours: u32, graph: *const c_char) -> *mut c_char {
    // SAFETY: the caller gives C strings.
    let (server, graph) = unsafe { (CStr::from_ptr(server), CStr::from_ptr(graph)) };
    let reading = serde_json::from_slice(server.to_bytes()).ok().and_then(|server| read(&server, hours as usize, &graph.to_string_lossy()));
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

/// What `Answer` in swift/App.swift knows: 1 if the server heard, 2 if it keeps Live Activities up to date, 4 if it
/// sends alerts.
fn greet(server: &Direct, greeting: &Greeting) -> u8 {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Hello {
        follows: bool,
        alerts: bool,
    }
    let Ok(mut said) = open(server, greeting) else { return 0 };
    let mut hello = String::new();
    let hello = said.read_line(&mut hello).ok().and_then(|_| serde_json::from_str::<Hello>(&hello).ok());
    hello.map_or(0, |hello| 1 | u8::from(hello.follows) << 1 | u8::from(hello.alerts) << 2)
}

/// Takes a [`Direct`] and a [`Greeting`] as JSON.
///
/// # Safety
/// Both are C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spo2_ask(server: *const c_char, greeting: *const c_char) -> u8 {
    // SAFETY: the caller gives C strings.
    let (server, greeting) = unsafe { (CStr::from_ptr(server), CStr::from_ptr(greeting)) };
    match (serde_json::from_slice(server.to_bytes()), serde_json::from_slice(greeting.to_bytes())) {
        (Ok(server), Ok(greeting)) => greet(&server, &greeting),
        _ => 0,
    }
}
