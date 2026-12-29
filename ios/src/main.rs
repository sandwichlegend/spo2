//! SpO2 for iPhone: the readings of paired computers, live while the app is open. Most of it is the Mac
//! app's own files. Only what an iPhone does differently is here.

#![allow(dead_code, reason = "the shared files also hold what only the Mac app uses")]

#[path = "../../app/src/access.rs"]
mod access;
#[path = "../../app/src/config.rs"]
mod config;
#[path = "../../app/src/connections.rs"]
mod connections;
#[path = "../../engine/src/direct_client.rs"]
mod direct_client;
#[path = "../../app/src/engine.rs"]
mod engine;
#[path = "../../app/src/fleet.rs"]
mod fleet;
#[path = "../../app/src/frame.rs"]
mod frame;
#[path = "../../app/src/history.rs"]
mod history;
#[path = "../../engine/src/glance.rs"]
mod glance;
mod live;
#[path = "phone.rs"]
mod mac;
#[path = "../../app/src/monitor.rs"]
mod monitor;
#[path = "../../engine/src/pair_qr.rs"]
mod pair_qr;
mod paired;
mod reading;
#[path = "../../app/src/recorder.rs"]
mod recorder;
#[path = "../../engine/src/server_list.rs"]
mod server_list;
/// Where `glance` looks for it.
mod snapshot {
    pub use crate::engine::Snapshot;
}
#[path = "../../engine/src/ssh.rs"]
mod ssh;
#[path = "../../app/src/strip.rs"]
mod strip;
#[path = "../../app/src/times.rs"]
mod times;
#[path = "../../app/src/ui/mod.rs"]
mod ui;
mod watch;

use std::sync::mpsc::channel;

use rune::{App, AppSpec, Tx};

use config::Config;
use monitor::{Command, Surface};
use ui::{Ui, phone};

/// For `ssh`, which never runs here.
const CONNECT_SECS: u32 = 8;

const CHICAGO: &[&[u8]] = &[include_bytes!("../../app/assets/ChicagoFLF.ttf")];

fn blank() -> Ui { Ui::new(Config::default(), channel().0, |_, _| {}) }

fn main() {
    let path = Config::path();
    let config = Config::load(&path);
    let (commands, inbox) = channel();
    let (state, told) = (config.clone(), commands);
    let app = App::new(AppSpec { fonts: CHICAGO, ..AppSpec::new("SpO2", phone::SIZE, blank, phone::view) })
        .init(move || {
            let mut ui = Ui::new(state, told, |_, _| {}).for_surface(Surface::Phone);
            ui.zoom = mac::screen_width() / phone::ACROSS;
            ui
        })
        // From the QR code that a Mac or `spo2 pair` shows, or from a widget.
        .on_open_url(|ui: &mut Ui, link, _: &mut Tx| phone::opened(ui, link))
        .on_remote_notification_token(|_, token, _| match token {
            Ok(token) => live::token(&token),
            Err(e) => eprintln!("spo2: no address for alerts: {e}"),
        })
        // iOS stops the app soon after it leaves the screen, and the connections with it.
        .on_visibility(|ui: &mut Ui, visible, _: &mut Tx| {
            if !visible {
                live::linger();
            }
            ui.tell(if visible { Command::SystemWake } else { Command::SystemSleep });
        });
    let screen = app.handle();
    screen.set_color_scheme(config.theme.scheme());
    std::thread::Builder::new()
        .name("watch".into())
        .spawn(move || watch::run(config, &path, inbox, &screen))
        .expect("the system can start a thread");
    live::start();
    app.run();
}
