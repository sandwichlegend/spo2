//! What only Swift can ask of iOS: the widgets, the Live Activity and the alerts. The other side is `swift/App.swift`.

use std::collections::BTreeSet;
use std::ffi::{CString, c_char};
use std::time::Duration;

use serde::Serialize;

use crate::config::{Activity, Alert, Config, Metric, Theme};
use crate::frame::{Frame, HISTORY, Series};
use crate::glance::Glance;
use crate::direct_client::hex;
use crate::server_list::Direct;
use crate::ui::AlertTrouble;

unsafe extern "C" {
    fn spo2_share(shared: *const c_char);
    fn spo2_follow(followed: *const c_char) -> u8;
    fn spo2_followed(name: *const c_char) -> bool;
    fn spo2_unfollow(name: *const c_char);
    safe fn spo2_start();
    fn spo2_token(token: *const c_char);
    fn spo2_alert_trouble(name: *const c_char) -> u8;
    safe fn spo2_linger();
    safe fn spo2_rest();
}

#[derive(Serialize)]
struct Shared<'a> {
    look: Look<'a>,
    computers: Vec<Computer<'a>>,
}

/// `Style` in swift/Shared.swift.
#[derive(Serialize)]
struct Look<'a> {
    theme: Theme,
    #[serde(flatten)]
    activity: &'a Activity,
}

impl<'a> Look<'a> {
    fn of(config: &'a Config) -> Self { Self { theme: config.theme, activity: &config.activity } }
}

#[derive(Serialize)]
struct Computer<'a> {
    name: &'a str,
    color: Option<u32>,
    server: &'a Direct,
    alerts: &'a [Alert],
}

#[derive(Serialize)]
struct Followed<'a> {
    name: &'a str,
    color: Option<u32>,
    look: Look<'a>,
    reading: Glance,
    begins: bool,
}

fn text(what: &impl Serialize) -> CString { CString::new(serde_json::to_vec(what).unwrap_or_default()).unwrap_or_default() }

/// Tells the widgets which servers there are, and the theme, and the servers which alerts to send.
pub fn share(config: &Config) {
    let computers = config.servers.iter().filter_map(|s| {
        Some(Computer { name: &s.name, color: s.marker.color.map(|c| c.hex()), server: s.direct.as_ref()?, alerts: config.alerts_of(&s.name) })
    });
    let shared = text(&Shared { look: Look::of(config), computers: computers.collect() });
    // SAFETY: it is a C string, which Swift copies.
    unsafe { spo2_share(shared.as_ptr()) }
}

/// Puts a server's latest reading in its Live Activity, which first `begins` if the user just asked for it. The
/// error is for when there is none, with why iOS refused it.
pub fn follow(name: &str, begins: bool, config: &Config, frame: &Frame) -> Result<(), Option<&'static str>> {
    let color = config.server(name).and_then(|s| s.marker.color).map(|c| c.hex());
    let (now, oldest) = (frame.now(), frame.back(HISTORY - 1));
    let graph = match config.activity.main {
        Metric::Gpu => Series::Gpu,
        Metric::Memory => Series::Memory,
        Metric::Temperature => Series::Temperature,
        _ => Series::Cpu,
    };
    let reading = Glance::new(crate::reading::now(), now, &frame.line(graph, HISTORY), now.uptime_secs.saturating_sub(oldest.uptime_secs));
    let followed = text(&Followed { name, color, look: Look::of(config), reading, begins });
    // SAFETY: as above.
    match unsafe { spo2_follow(followed.as_ptr()) } {
        0 => Ok(()),
        2 => Err(Some("Live Activities are off for SpO2. Turn them on in Settings, under Apps.")),
        3 => Err(Some("iOS allows no more Live Activities at once. Remove one first.")),
        4 => Err(Some("iOS didn’t start the Live Activity. Try again.")),
        _ => Err(None),
    }
}

/// The servers that have a Live Activity, which the user can also end on the Lock Screen.
pub fn followed(config: &Config) -> BTreeSet<String> {
    let is = |name: &str| CString::new(name).is_ok_and(|name| {
        // SAFETY: as above.
        unsafe { spo2_followed(name.as_ptr()) }
    });
    config.servers.iter().map(|s| &s.name).filter(|name| is(name)).cloned().collect()
}

/// To be called before the app runs.
pub fn start() { spo2_start() }

/// iOS gave the app its address for alerts.
pub fn token(token: &[u8]) {
    let token = CString::new(hex(token)).unwrap_or_default();
    // SAFETY: as above.
    unsafe { spo2_token(token.as_ptr()) }
}

/// How long setting alerts up may take before it counts as trouble.
const SETUP: Duration = Duration::from_secs(20);

/// Why alerts from a server don't work, `Trouble` in swift/App.swift. It has been so for `long`.
pub fn alert_trouble(name: &str, long: Duration) -> Option<AlertTrouble> {
    let name = CString::new(name).ok()?;
    // SAFETY: as above.
    let words = match unsafe { spo2_alert_trouble(name.as_ptr()) } {
        1 => Some("Notifications are off for SpO2. Turn them on in Settings, under Apps."),
        2 if long < SETUP => return Some(AlertTrouble { words: "Setting up…", bad: false }),
        2 => Some("Not set up yet. SpO2 keeps trying while it is open and this computer is on."),
        3 => Some("The spo2 on this computer is too old for alerts. Update it first."),
        _ => None,
    };
    words.map(|words| AlertTrouble { words, bad: true })
}

pub fn unfollow(name: &str) {
    let name = CString::new(name).unwrap_or_default();
    // SAFETY: as above.
    unsafe { spo2_unfollow(name.as_ptr()) }
}

/// Asks iOS to let the app run a little longer off the screen. Only for the main thread, before iOS stops the app.
pub fn linger() { spo2_linger() }

/// Lets iOS stop the app, and has the widgets read once more.
pub fn rest() { spo2_rest() }
