//! What only Swift can ask of iOS: the widgets and the Live Activity. The other side is `swift/App.swift`.

use std::ffi::{CString, c_char};

use serde::Serialize;

use crate::config::{Activity, Config, Metric, Theme};
use crate::fleet::FleetSnapshot;
use crate::frame::{HISTORY, Series};
use crate::glance::Glance;
use crate::server_list::Direct;

unsafe extern "C" {
    fn spo2_share(shared: *const c_char);
    fn spo2_follow(followed: *const c_char) -> bool;
    fn spo2_followed(name: *const c_char) -> bool;
    safe fn spo2_unfollow();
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

/// Tells the widgets which servers there are, and the theme.
pub fn share(config: &Config) {
    let computers = config.servers.iter().filter_map(|s| {
        Some(Computer { name: &s.name, color: s.marker.color.map(|c| c.hex()), server: s.direct.as_ref()? })
    });
    let shared = text(&Shared { look: Look::of(config), computers: computers.collect() });
    // SAFETY: it is a C string, which Swift copies.
    unsafe { spo2_share(shared.as_ptr()) }
}

/// Puts a server's latest reading in its Live Activity, which first `begins` if the user just asked for it. Returns
/// false if there is none.
pub fn follow(name: &str, begins: bool, config: &Config, fleet: &FleetSnapshot) -> bool {
    let Some(frame) = fleet.online_frame(name) else { return true };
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
    unsafe { spo2_follow(followed.as_ptr()) }
}

/// The server that has a Live Activity, which the user can also end on the Lock Screen.
pub fn followed(config: &Config) -> Option<String> {
    let is = |name: &str| CString::new(name).is_ok_and(|name| {
        // SAFETY: as above.
        unsafe { spo2_followed(name.as_ptr()) }
    });
    config.servers.iter().map(|s| &s.name).find(|name| is(name)).cloned()
}

pub fn unfollow() { spo2_unfollow() }

/// Asks iOS to let the app run a little longer off the screen. Only for the main thread, before iOS stops the app.
pub fn linger() { spo2_linger() }

/// Lets iOS stop the app, and has the widgets read once more.
pub fn rest() { spo2_rest() }
