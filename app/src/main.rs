//! SpO2: a system monitor for the menu bar and the desktop. A client thread talks to the `spo2`
//! server, and Rune draws the results.

mod access;
mod config;
mod connections;
mod engine;
mod fleet;
mod frame;
mod history;
mod mac;
mod monitor;
#[path = "../../engine/src/pair_qr.rs"]
mod pair_qr;
mod recorder;
#[path = "../../engine/src/server_list.rs"]
mod server_list;
#[path = "../../engine/src/ssh.rs"]
mod ssh;
#[cfg(test)]
#[path = "../../engine/tests/sshd/mod.rs"]
mod sshd;
mod strip;
mod times;
mod ui;

use std::os::unix::process::CommandExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rune::{
    App, AppHandle, AppSpec, Key, KeyEvent, KeyPolicy, MenuItem, OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec,
    Titlebar, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx,
};

use config::{Config, Item, Look, MemoryGraph, MemoryView, Metric, Naming, Theme};
use frame::Frame;
use monitor::{Command, Surface, Surfaces};
use recorder::Incident;
use strip::Strip;
use ui::{Page, Ui, panel, window};

/// Commands that older links to `SpO2` passed to the app directly.
const COMMANDS: &[&str] = &[
    "now", "run", "compare", "history", "servers", "stream", "skill", "install", "help", "--help", "-h", "--version", "-V",
];

/// How long `ssh` waits for a server. The app tries again by itself.
const CONNECT_SECS: u32 = 8;

/// The live app, for callbacks that carry no state of their own.
struct Live {
    app: AppHandle<Ui>,
    panel: OverlayHandle<Ui>,
    tray: Mutex<Option<Tray>>,
    panel_open: AtomicBool,
    hidden_at: Mutex<Option<Instant>>,
    /// What the menu bar shows.
    strip: Mutex<Option<Strip>>,
    commands: Sender<Command>,
}

static LIVE: OnceLock<Live> = OnceLock::new();

impl Live {
    fn with_tray<R>(&self, f: impl FnOnce(&Tray) -> R) -> Option<R> {
        self.tray.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(f)
    }

    fn open_window(&self, page: Page, viewed: Option<Option<String>>) {
        self.hide_panel();
        self.app.update(move |ui, _| {
            if let Some(server) = viewed {
                ui.view(server);
            }
            ui.go(page);
        });
        self.app.set_dock_icon(true);
        self.app.open();
        self.commands.send(Command::Shown).ok();
        refresh_notifications();
    }

    fn hide_panel(&self) {
        if self.panel_open.swap(false, Ordering::Relaxed) {
            self.panel.hide();
            self.panel.update(|ui, _| ui.menu = None);
            self.with_tray(|t| t.set_highlighted(false));
            *self.hidden_at.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        }
    }

    /// The popover shows the computer whose readings were pressed. If it already does, it closes.
    fn toggle_panel(&'static self) {
        // The press that lands on the status item also counts as a press outside the popover, so
        // by now that press may already have closed it.
        let hidden_at = *self.hidden_at.lock().unwrap_or_else(PoisonError::into_inner);
        let just_hidden = hidden_at.is_some_and(|at| at.elapsed() < Duration::from_millis(400));
        let place = mac::status_item_place();
        // VoiceOver presses the item without the pointer, so it can't tell which readings it means.
        let pressed = place.as_ref().and_then(|p| p.pointer).and_then(|x| {
            let strip = self.strip.lock().unwrap_or_else(PoisonError::into_inner);
            strip.as_ref().map(|s| s.server_at(x).map(str::to_owned))
        });
        self.panel.update(move |ui, _| {
            let before = ui.viewed.clone();
            if let Some(server) = pressed {
                ui.view(server);
            }
            let another = ui.viewed != before;
            let open = self.panel_open.load(Ordering::Relaxed);
            if open && !another {
                self.hide_panel();
            } else if !open && (another || !just_hidden) {
                if let Some(place) = place {
                    self.panel.set_placement(Some(under(&place)));
                }
                self.panel_open.store(true, Ordering::Relaxed);
                self.commands.send(Command::Shown).ok();
                self.panel.show();
                self.panel.request_keys();
                self.with_tray(|t| t.set_highlighted(true));
            }
        });
    }
}

/// Where the popover goes: centred under the menu bar item, kept on its screen.
fn under(place: &mac::Place) -> OverlayPlacement {
    const MARGIN: f32 = 8.0;
    let centre = (place.item[0] + place.item[1]) / 2.0;
    let x = (centre - panel::OUTER / 2.0).min(place.screen[1] - panel::OUTER + panel::ROOM - MARGIN).max(place.screen[0] - panel::ROOM + MARGIN);
    // The popover is as tall as its content, whatever height this says.
    OverlayPlacement::Rect { x, y: place.item_bottom, width: panel::OUTER, height: 0.0 }
}

struct Outputs;

impl Surfaces for Outputs {
    fn window_visible(&self) -> bool {
        LIVE.get().is_some_and(|l| l.app.is_visible())
    }

    fn popover_visible(&self) -> bool {
        LIVE.get().is_some_and(|l| l.panel_open.load(Ordering::Relaxed))
    }

    fn show(&self, frame: &Arc<Frame>) {
        let Some(live) = LIVE.get() else { return };
        let (a, b) = (frame.clone(), frame.clone());
        live.app.update(move |ui, tx| arrive(ui, tx, a));
        live.panel.update(move |ui, tx| arrive(ui, tx, b));
    }

    fn show_fleet(&self, fleet: &Arc<fleet::FleetSnapshot>) {
        let Some(live) = LIVE.get() else { return };
        let (a, b) = (fleet.clone(), fleet.clone());
        live.app.update(move |ui, _| ui.receive_fleet(a));
        live.panel.update(move |ui, _| ui.receive_fleet(b));
    }

    fn configure(&self, config: &Config, window: bool) {
        let Some(live) = LIVE.get() else { return };
        // The whole app's, as the popover's menus follow no window.
        live.app.set_color_scheme(config.theme.scheme());
        let (a, b) = (config.clone(), config.clone());
        if window {
            live.app.update(move |ui, _| ui.configure(a));
        }
        live.panel.update(move |ui, _| ui.configure(b));
    }

    fn set_strip(&self, strip: &Strip) {
        let Some(live) = LIVE.get() else { return };
        *live.strip.lock().unwrap_or_else(PoisonError::into_inner) = Some(strip.clone());
        if strip.has_color() {
            mac::check_menu_bar(on_menu_bar);
        }
        live.with_tray(|t| {
            if let Err(e) = t.set_icon(icon(strip)) {
                eprintln!("spo2: can't update the menu bar: {e}");
            }
        });
    }

    fn notify(&self, incident: &Incident) {
        let began = incident.began.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let id = format!("incident-{:?}-{began}", incident.trouble);
        mac::post_notification(&id, incident.trouble.words()[0], incident.culprit.as_deref());
    }
}

/// New readings land at once. Eased, a number that grew would spill out of its place for a moment.
fn arrive(ui: &mut Ui, tx: &mut Tx, frame: Arc<Frame>) {
    ui.receive(frame);
    tx.instant();
}

fn icon(strip: &Strip) -> TrayIcon {
    let ((w, h), (wide, tall)) = (strip.pixels(), strip.points());
    // macOS tints a template to suit the bar, but would take the color out of a server's marker too.
    let template = !strip.has_color();
    let ink = if !template && mac::dark_menu_bar() { [255; 3] } else { [0; 3] };
    TrayIcon::rgba(w, h, strip.rgba(ink)).point_size(wide, tall).template(template)
}

/// Stops every `ssh`. One that waits at a login has nothing to tell it that the app is gone.
fn stop_connections() {
    let (stopping, stopped) = channel();
    tell(Command::Quit(stopping));
    stopped.recv_timeout(Duration::from_secs(1)).ok();
}

fn tell(command: Command) {
    if let Some(live) = LIVE.get() {
        live.commands.send(command).ok();
    }
}

fn on_menu_bar() { tell(Command::MenuBarAppearance); }

fn open_window(page: Page, viewed: Option<String>) {
    if let Some(live) = LIVE.get() {
        live.open_window(page, Some(viewed));
    }
}

fn open_recorder() {
    if let Some(live) = LIVE.get() {
        live.open_window(Page::Recorder, Some(None));
    }
}

fn refresh_notifications() {
    mac::check_notifications(|permission| {
        if let Some(live) = LIVE.get() {
            live.app.update(move |ui, _| ui.sync_notify(permission));
        }
    });
}

fn request_notifications() {
    mac::request_notifications(|permission| {
        if let Some(live) = LIVE.get() {
            live.app.update(move |ui, _| ui.finish_notify(permission));
        }
    });
}

fn clicked_outside() {
    if let Some(live) = LIVE.get() {
        live.hide_panel();
    }
}

pub(crate) fn on_window_key(ui: &mut Ui, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Command(digit @ '1'..='9') => ui.go_to(digit as usize - '1' as usize),
        Key::Command('[') => ui.go(Page::Overview),
        Key::Escape => {
            if ui.typing() {
                return false;
            } else if ui.held.is_some() {
                ui.hold(None);
            } else if ui.config.theme != Theme::Classic && ui.page != Page::Overview {
                ui.go(Page::Overview);
            } else {
                return false;
            }
        }
        Key::Command('w') => tx.close_window(),
        Key::Command('q') => tx.quit(),
        Key::Command(',') => ui.go(Page::MenuBar),
        _ => return false,
    }
    true
}

fn on_panel_key(ui: &mut Ui, event: &KeyEvent, _: &mut Tx) -> bool {
    if event.key != Key::Escape {
        return false;
    }
    if ui.held.is_some() {
        ui.hold(None);
    } else {
        clicked_outside();
    }
    true
}

fn on_window_close(_: &mut Ui, _: &mut Tx) {
    if let Some(live) = LIVE.get() {
        live.app.set_dock_icon(false);
        live.commands.send(Command::Connections(None)).ok();
    }
}

/// Opened again from Finder or Spotlight. Rune leaves a hidden window to apps without a Dock icon.
fn on_reopen(_: &mut Ui, window_visible: bool, _: &mut Tx) -> bool {
    if !window_visible && let Some(live) = LIVE.get() {
        live.open_window(Page::Overview, None);
    }
    !window_visible
}

/// An empty frame for tests that don't build the snapshot scenes.
#[cfg(not(feature = "snapshots"))]
fn sample_frame() -> Arc<Frame> {
    Arc::new(Frame::new(
        std::collections::VecDeque::from([Arc::new(engine::Snapshot::default())]),
        recorder::Record::default(),
        Arc::default(),
        None,
    ))
}

/// Four made-up minutes, so pictures of the app show no one's processes.
#[cfg(feature = "snapshots")]
fn sample_frame() -> Arc<Frame> { engine::demo::build_frame() }

/// State for headless snapshots. Nobody listens for its edits.
fn sample() -> Ui {
    let mut ui = Ui::new(Config { save_history: Some(true), ..Config::default() }, channel().0, |_, _| {});
    ui.receive(sample_frame());
    ui
}

#[cfg(feature = "snapshots")]
fn sample_phone() -> Ui {
    let mut ui = sample().for_surface(Surface::Phone);
    ui.zoom = ui::phone::SIZE.0 / ui::phone::ACROSS;
    let given = |flag: &str| std::env::args().any(|arg| arg == flag);
    ui.let_down = given("--computers").then_some(ui::phone::Down::Computers);
    ui
}

type Scene = (&'static str, fn(&mut Ui));

fn theme(ui: &mut Ui, theme: Theme) { ui.configure(Config { theme, ..ui.config.clone() }); }

fn memory_view(ui: &mut Ui, memory_view: MemoryView) { ui.configure(Config { memory_view, ..ui.config.clone() }); }

fn memory_graph(ui: &mut Ui, memory_graph: MemoryGraph) { ui.configure(Config { memory_graph, ..ui.config.clone() }); }

/// The popover and the overview with memory pressure on their display.
fn pressure_lead(ui: &mut Ui, level: u32) {
    ui.configure(Config { memory_glance: MemoryGraph::Pressure, ..ui.config.clone() });
    if level > 1 {
        demo_memory_pressure(ui, level);
    }
    ui.set_lead(ui::Channel::Pressure);
}

/// Changes what the recorder knows, in a scene.
fn record(ui: &mut Ui, change: impl FnOnce(&mut recorder::Record)) {
    let frame = ui.frame.as_mut().and_then(Arc::get_mut).expect("a scene starts with the only copy of its frame");
    change(&mut frame.record);
}

/// Every metric, each called what it is by `naming`.
fn named(ui: &mut Ui, naming: Naming) {
    demo_battery(ui);
    let look = |metric| match metric {
        Metric::Cpu | Metric::Pressure => Look::Graph,
        Metric::Memory => Look::Ring,
        Metric::Network | Metric::Disk => Look::Stacked,
        _ => Look::Value,
    };
    let items = Metric::ALL.map(|metric| Item { naming, ..Item::new(metric, look(metric), None) }).into();
    ui.configure(Config { items, ..ui.config.clone() });
    ui.go(Page::MenuBar);
}

/// A quiet component with a threshold of its own.
fn quiet(ui: &mut Ui) {
    demo_fleet(ui);
    let mut config = ui.config.clone();
    (config.items[0].quiet, config.items[0].threshold) = (true, Some(75));
    ui.configure(config);
    ui.go(Page::MenuBar);
}

fn demo_fleet(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_fleet(_ui);
}

fn demo_connecting(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_connecting(_ui);
}

fn demo_untrusted(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_untrusted(_ui);
}

fn demo_six_servers(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_six_servers(_ui);
}

fn demo_code(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_access(_ui, engine::demo::fake_code());
}

fn demo_code_used(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_access(_ui, access::Code::Used("mac-mini".into()));
}

fn demo_code_failed(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_access(_ui, access::Code::Failed("SpO2's server isn't running, so nobody could connect".into()));
}

fn demo_battery(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_battery(_ui, false);
}

fn demo_charging(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_battery(_ui, true);
}

fn demo_missing_sensors(_ui: &mut Ui) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_missing_sensors(_ui);
}

fn demo_memory_pressure(_ui: &mut Ui, _pressure: u32) {
    #[cfg(feature = "snapshots")]
    engine::demo::apply_memory_pressure(_ui, _pressure);
}

/// Every page in every theme, and the states that have a look of their own. The window draws the
/// page; with `--panel` the same scene sets up the popover.
const SCENES: &[Scene] = &[
    ("overview", |ui| { demo_fleet(ui); record(ui, |r| r.run = None); }),
    ("no-servers", |ui| record(ui, |r| r.run = None)),
    ("six-servers", |ui| { demo_six_servers(ui); record(ui, |r| r.run = None); }),
    ("server-mini", |ui| { demo_fleet(ui); ui.view(Some("mac-mini".into())); record(ui, |r| r.run = None); }),
    ("server-prod", |ui| { demo_fleet(ui); ui.view(Some("prod-linux".into())); record(ui, |r| r.run = None); }),
    ("server-prod-cpu", |ui| { demo_fleet(ui); ui.view(Some("prod-linux".into())); ui.go(Page::Cpu); record(ui, |r| r.run = None); }),
    ("server-offline", |ui| { demo_fleet(ui); ui.view(Some("staging".into())); record(ui, |r| r.run = None); }),
    ("server-connecting", |ui| { demo_connecting(ui); record(ui, |r| r.run = None); }),
    ("server-untrusted", |ui| { demo_untrusted(ui); record(ui, |r| r.run = None); }),
    ("memory-lead", |ui| { demo_fleet(ui); ui.set_lead(ui::Channel::Memory); record(ui, |r| r.run = None); }),
    ("pressure-lead", |ui| pressure_lead(ui, 1)),
    ("pressure-lead-high", |ui| pressure_lead(ui, 2)),
    ("held", |ui| { demo_fleet(ui); ui.hold(Some(44)); record(ui, |r| r.run = None); }),
    ("battery", |ui| { demo_battery(ui); demo_fleet(ui); record(ui, |r| r.run = None); }),
    ("charging", |ui| { demo_charging(ui); demo_fleet(ui); }),
    ("missing-sensors", |ui| { demo_missing_sensors(ui); record(ui, |r| r.run = None); }),
    ("cpu", |ui| ui.go(Page::Cpu)),
    ("gpu", |ui| ui.go(Page::Gpu)),
    ("memory", |ui| ui.go(Page::Memory)),
    ("memory-display-map", |ui| { memory_view(ui, MemoryView::DisplayMap); ui.go(Page::Memory); }),
    ("memory-display-map-graph", |ui| { memory_view(ui, MemoryView::DisplayMap); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("memory-display-map-memory", |ui| { memory_view(ui, MemoryView::DisplayMap); memory_graph(ui, MemoryGraph::Memory); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("memory-display-map-map-memory", |ui| { memory_view(ui, MemoryView::DisplayMap); memory_graph(ui, MemoryGraph::Memory); ui.go(Page::Memory); }),
    ("memory-display-map-high", |ui| { memory_view(ui, MemoryView::DisplayMap); demo_memory_pressure(ui, 2); ui.go(Page::Memory); }),
    ("memory-color-blocks", |ui| { memory_view(ui, MemoryView::ColorBlocks); ui.go(Page::Memory); }),
    ("memory-color-blocks-memory", |ui| { memory_view(ui, MemoryView::ColorBlocks); memory_graph(ui, MemoryGraph::Memory); ui.go(Page::Memory); }),
    ("memory-color-blocks-open", |ui| { memory_view(ui, MemoryView::ColorBlocks); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("memory-color-blocks-high", |ui| { memory_view(ui, MemoryView::ColorBlocks); demo_memory_pressure(ui, 2); ui.go(Page::Memory); }),
    ("memory-process-tiles", |ui| { memory_view(ui, MemoryView::ProcessTiles); ui.go(Page::Memory); }),
    ("memory-process-tiles-memory", |ui| { memory_view(ui, MemoryView::ProcessTiles); memory_graph(ui, MemoryGraph::Memory); ui.go(Page::Memory); }),
    ("memory-process-tiles-list", |ui| { memory_view(ui, MemoryView::ProcessTiles); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("memory-critical", |ui| { memory_view(ui, MemoryView::ProcessTiles); demo_memory_pressure(ui, 4); ui.go(Page::Memory); }),
    ("memory-day", |ui| { memory_view(ui, MemoryView::ProcessTiles); ui.go(Page::Memory); ui.rewind_day(Some(360)); }),
    ("server-prod-memory", |ui| { demo_fleet(ui); memory_view(ui, MemoryView::DisplayMap); ui.view(Some("prod-linux".into())); ui.go(Page::Memory); }),
    ("server-prod-memory-tiles", |ui| { demo_fleet(ui); memory_view(ui, MemoryView::ProcessTiles); ui.view(Some("prod-linux".into())); ui.go(Page::Memory); }),
    ("server-mini-memory", |ui| { demo_fleet(ui); memory_view(ui, MemoryView::ProcessTiles); ui.view(Some("mac-mini".into())); ui.go(Page::Memory); }),
    ("sensors", |ui| ui.go(Page::Sensors)),
    ("network", |ui| ui.go(Page::Network)),
    ("disk", |ui| ui.go(Page::Disk)),
    ("recorder", |ui| ui.go(Page::Recorder)),
    ("servers", |ui| { demo_fleet(ui); ui.go(Page::Servers) }),
    ("servers-none", |ui| ui.go(Page::Servers)),
    ("servers-code", |ui| { demo_code(ui); ui.go(Page::Servers) }),
    ("servers-code-used", |ui| { demo_code_used(ui); ui.go(Page::Servers) }),
    ("servers-code-failed", |ui| { demo_code_failed(ui); ui.go(Page::Servers) }),
    ("servers-no-history", |ui| { ui.config.save_history = Some(false); ui.go(Page::Servers) }),
    ("menu-bar", |ui| ui.go(Page::MenuBar)),
    ("menu-bar-pressure", |ui| {
        let items = [Look::GraphValue, Look::Stacked, Look::Bar, Look::Ring, Look::Gauge, Look::Pie, Look::Bars];
        let items = items.map(|look| Item::new(Metric::Pressure, look, None)).into();
        ui.configure(Config { items, ..ui.config.clone() });
        ui.go(Page::MenuBar);
    }),
    ("menu-bar-icons", |ui| named(ui, Naming::Icon)),
    ("menu-bar-captions", |ui| named(ui, Naming::Caption)),
    ("menu-bar-fleet", |ui| { demo_fleet(ui); ui.go(Page::MenuBar) }),
    ("menu-bar-quiet", quiet),
    ("general", |ui| ui.go(Page::General)),
    ("aqua", |ui| { theme(ui, Theme::Aqua); demo_fleet(ui); record(ui, |r| r.run = None); }),
    ("aqua-no-servers", |ui| { theme(ui, Theme::Aqua); record(ui, |r| *r = recorder::Record::default()); }),
    ("aqua-six-servers", |ui| { theme(ui, Theme::Aqua); demo_six_servers(ui); }),
    ("aqua-server-prod", |ui| { theme(ui, Theme::Aqua); demo_fleet(ui); ui.view(Some("prod-linux".into())); }),
    ("aqua-server-prod-cpu", |ui| { theme(ui, Theme::Aqua); demo_fleet(ui); ui.view(Some("prod-linux".into())); ui.go(Page::Cpu) }),
    ("aqua-server-offline", |ui| { theme(ui, Theme::Aqua); demo_fleet(ui); ui.view(Some("staging".into())); }),
    ("aqua-server-connecting", |ui| { theme(ui, Theme::Aqua); demo_connecting(ui); }),
    ("aqua-server-untrusted", |ui| { theme(ui, Theme::Aqua); demo_untrusted(ui); }),
    ("aqua-memory-lead", |ui| { theme(ui, Theme::Aqua); demo_fleet(ui); ui.set_lead(ui::Channel::Memory); }),
    ("aqua-pressure-lead", |ui| { theme(ui, Theme::Aqua); pressure_lead(ui, 1); }),
    ("aqua-pressure-lead-critical", |ui| { theme(ui, Theme::Aqua); pressure_lead(ui, 4); }),
    ("aqua-memory-display-map", |ui| { theme(ui, Theme::Aqua); memory_view(ui, MemoryView::DisplayMap); ui.go(Page::Memory); }),
    ("aqua-memory-display-map-graph", |ui| { theme(ui, Theme::Aqua); memory_view(ui, MemoryView::DisplayMap); demo_memory_pressure(ui, 2); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("aqua-memory-display-map-critical", |ui| { theme(ui, Theme::Aqua); memory_view(ui, MemoryView::DisplayMap); demo_memory_pressure(ui, 4); ui.go(Page::Memory); }),
    ("aqua-memory-color-blocks", |ui| { theme(ui, Theme::Aqua); memory_view(ui, MemoryView::ColorBlocks); ui.go(Page::Memory); }),
    ("aqua-memory-color-blocks-open", |ui| { theme(ui, Theme::Aqua); memory_view(ui, MemoryView::ColorBlocks); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("aqua-memory-color-blocks-critical", |ui| { theme(ui, Theme::Aqua); memory_view(ui, MemoryView::ColorBlocks); demo_memory_pressure(ui, 4); ui.go(Page::Memory); }),
    ("aqua-memory-list", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("aqua-memory-critical", |ui| { theme(ui, Theme::Aqua); demo_memory_pressure(ui, 4); ui.go(Page::Memory); }),
    ("aqua-server-prod-memory", |ui| { theme(ui, Theme::Aqua); demo_fleet(ui); memory_view(ui, MemoryView::DisplayMap); ui.view(Some("prod-linux".into())); ui.go(Page::Memory); }),
    ("aqua-held", |ui| { theme(ui, Theme::Aqua); demo_fleet(ui); ui.hold(Some(44)); }),
    ("aqua-battery", |ui| { demo_battery(ui); theme(ui, Theme::Aqua); demo_fleet(ui); }),
    ("aqua-charging", |ui| { demo_charging(ui); theme(ui, Theme::Aqua); demo_fleet(ui); }),
    ("aqua-battery-page", |ui| { demo_battery(ui); theme(ui, Theme::Aqua); ui.go(Page::Battery) }),
    ("aqua-missing-sensors", |ui| { demo_missing_sensors(ui); theme(ui, Theme::Aqua); }),
    ("aqua-cpu", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Cpu) }),
    ("aqua-gpu", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Gpu) }),
    ("aqua-sensors", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Sensors) }),
    ("aqua-disk", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Disk) }),
    ("aqua-memory", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Memory) }),
    ("aqua-network", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Network) }),
    ("aqua-recorder", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Recorder) }),
    ("aqua-servers", |ui| { theme(ui, Theme::Aqua); demo_fleet(ui); ui.go(Page::Servers) }),
    ("aqua-servers-none", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Servers) }),
    ("aqua-servers-code", |ui| { theme(ui, Theme::Aqua); demo_code(ui); ui.go(Page::Servers) }),
    ("aqua-servers-code-used", |ui| { theme(ui, Theme::Aqua); demo_code_used(ui); ui.go(Page::Servers) }),
    ("aqua-servers-no-history", |ui| { theme(ui, Theme::Aqua); ui.config.save_history = Some(false); ui.go(Page::Servers) }),
    ("aqua-menu-bar", |ui| { theme(ui, Theme::Aqua); ui.go(Page::MenuBar) }),
    ("aqua-menu-bar-quiet", |ui| { theme(ui, Theme::Aqua); quiet(ui) }),
    ("aqua-general", |ui| { theme(ui, Theme::Aqua); ui.go(Page::General) }),
    ("aqua-welcome", |ui| { theme(ui, Theme::Aqua); ui.config.save_history = None }),
    ("aqua-time-travel", |ui| { theme(ui, Theme::Aqua); ui.rewind(Some(21)) }),
    ("classic", |ui| { theme(ui, Theme::Classic); demo_fleet(ui); record(ui, |r| r.run = None); }),
    ("classic-no-servers", |ui| { theme(ui, Theme::Classic); record(ui, |r| *r = recorder::Record::default()); }),
    ("classic-six-servers", |ui| { theme(ui, Theme::Classic); demo_six_servers(ui); }),
    ("classic-server-prod", |ui| { theme(ui, Theme::Classic); demo_fleet(ui); ui.view(Some("prod-linux".into())); }),
    ("classic-server-prod-cpu", |ui| { theme(ui, Theme::Classic); demo_fleet(ui); ui.view(Some("prod-linux".into())); ui.go(Page::Cpu) }),
    ("classic-server-offline", |ui| { theme(ui, Theme::Classic); demo_fleet(ui); ui.view(Some("staging".into())); }),
    ("classic-server-connecting", |ui| { theme(ui, Theme::Classic); demo_connecting(ui); }),
    ("classic-server-untrusted", |ui| { theme(ui, Theme::Classic); demo_untrusted(ui); }),
    ("classic-memory-lead", |ui| { theme(ui, Theme::Classic); demo_fleet(ui); ui.set_lead(ui::Channel::Memory); }),
    ("classic-pressure-lead", |ui| { theme(ui, Theme::Classic); pressure_lead(ui, 1); }),
    ("classic-pressure-lead-critical", |ui| { theme(ui, Theme::Classic); pressure_lead(ui, 4); }),
    ("classic-memory-display-map", |ui| { theme(ui, Theme::Classic); memory_view(ui, MemoryView::DisplayMap); ui.go(Page::Memory); }),
    ("classic-memory-display-map-graph", |ui| { theme(ui, Theme::Classic); memory_view(ui, MemoryView::DisplayMap); demo_memory_pressure(ui, 2); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("classic-memory-display-map-critical", |ui| { theme(ui, Theme::Classic); memory_view(ui, MemoryView::DisplayMap); demo_memory_pressure(ui, 4); ui.go(Page::Memory); }),
    ("classic-memory-color-blocks", |ui| { theme(ui, Theme::Classic); memory_view(ui, MemoryView::ColorBlocks); ui.go(Page::Memory); }),
    ("classic-memory-color-blocks-open", |ui| { theme(ui, Theme::Classic); memory_view(ui, MemoryView::ColorBlocks); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("classic-memory-color-blocks-critical", |ui| { theme(ui, Theme::Classic); memory_view(ui, MemoryView::ColorBlocks); demo_memory_pressure(ui, 4); ui.go(Page::Memory); }),
    ("classic-memory-list", |ui| { theme(ui, Theme::Classic); ui.go(Page::Memory); ui.memory_alt = true; }),
    ("classic-memory-critical", |ui| { theme(ui, Theme::Classic); demo_memory_pressure(ui, 4); ui.go(Page::Memory); }),
    ("classic-server-prod-memory", |ui| { theme(ui, Theme::Classic); demo_fleet(ui); memory_view(ui, MemoryView::DisplayMap); ui.view(Some("prod-linux".into())); ui.go(Page::Memory); }),
    ("classic-held", |ui| { theme(ui, Theme::Classic); demo_fleet(ui); ui.hold(Some(44)); }),
    ("classic-battery", |ui| { demo_battery(ui); theme(ui, Theme::Classic); demo_fleet(ui); }),
    ("classic-charging", |ui| { demo_charging(ui); theme(ui, Theme::Classic); demo_fleet(ui); }),
    ("classic-battery-page", |ui| { demo_battery(ui); theme(ui, Theme::Classic); ui.go(Page::Battery) }),
    ("classic-missing-sensors", |ui| { demo_missing_sensors(ui); theme(ui, Theme::Classic); }),
    ("classic-cpu", |ui| { theme(ui, Theme::Classic); ui.go(Page::Cpu) }),
    ("classic-gpu", |ui| { theme(ui, Theme::Classic); ui.go(Page::Gpu) }),
    ("classic-memory", |ui| { theme(ui, Theme::Classic); ui.go(Page::Memory) }),
    ("classic-sensors", |ui| { theme(ui, Theme::Classic); ui.go(Page::Sensors) }),
    ("classic-network", |ui| { theme(ui, Theme::Classic); ui.go(Page::Network) }),
    ("classic-disk", |ui| { theme(ui, Theme::Classic); ui.go(Page::Disk) }),
    ("classic-recorder", |ui| { theme(ui, Theme::Classic); ui.go(Page::Recorder) }),
    ("classic-servers", |ui| { theme(ui, Theme::Classic); demo_fleet(ui); ui.go(Page::Servers) }),
    ("classic-servers-none", |ui| { theme(ui, Theme::Classic); ui.go(Page::Servers) }),
    ("classic-servers-code", |ui| { theme(ui, Theme::Classic); demo_code(ui); ui.go(Page::Servers) }),
    ("classic-servers-code-used", |ui| { theme(ui, Theme::Classic); demo_code_used(ui); ui.go(Page::Servers) }),
    ("classic-servers-no-history", |ui| { theme(ui, Theme::Classic); ui.config.save_history = Some(false); ui.go(Page::Servers) }),
    ("classic-menu-bar", |ui| { theme(ui, Theme::Classic); ui.go(Page::MenuBar) }),
    ("classic-menu-bar-quiet", |ui| { theme(ui, Theme::Classic); quiet(ui) }),
    ("classic-general", |ui| { theme(ui, Theme::Classic); ui.go(Page::General) }),
    ("welcome", |ui| ui.config.save_history = None),
    ("classic-welcome", |ui| { theme(ui, Theme::Classic); ui.config.save_history = None }),
    // The pointer on the saved history, six hours back.
    ("cpu-day", |ui| { ui.go(Page::Cpu); ui.rewind_day(Some(360)) }),
    ("network-open", |ui| { ui.go(Page::Network); ui.toggle_app("Safari") }),
    ("aqua-network-open", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Network); ui.toggle_app("Safari") }),
    ("classic-network-open", |ui| { theme(ui, Theme::Classic); ui.go(Page::Network); ui.toggle_app("Safari") }),
    ("network-day", |ui| { ui.go(Page::Network); ui.rewind_day(Some(420)) }),
    ("aqua-network-day", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Network); ui.rewind_day(Some(420)) }),
    ("classic-network-day", |ui| { theme(ui, Theme::Classic); ui.go(Page::Network); ui.rewind_day(Some(420)) }),
    ("network-no-connections", |ui| {
        ui.go(Page::Network);
        if let Some(frame) = ui.frame.as_mut().and_then(Arc::get_mut) {
            frame.connections = None;
        }
    }),
    ("week", |ui| { ui.config.history_hours = 7 * 24; ui.go(Page::Cpu) }),
    // The pointer on a graph, 42 seconds back.
    ("time-travel", |ui| ui.rewind(Some(21))),
    ("network-time-travel", |ui| { ui.go(Page::Network); ui.rewind(Some(21)) }),
    ("classic-time-travel", |ui| { theme(ui, Theme::Classic); ui.rewind(Some(21)) }),
    ("trouble", |ui| record(ui, |r| r.incidents[0].ongoing = true)),
    ("idle", |ui| record(ui, |r| r.run = None)),
    ("idle-recorder", |ui| { record(ui, |r| r.run = None); ui.go(Page::Recorder) }),
    ("empty-recorder", |ui| { record(ui, |r| *r = recorder::Record::default()); ui.go(Page::Recorder) }),
];

/// Built in, because no Mac has it now. Its author put it in the public domain.
const CHICAGO: &[&[u8]] = &[include_bytes!("../assets/ChicagoFLF.ttf")];

/// Keeps links made by older versions working by handing CLI invocations to the `spo2` helper.
fn forward_to_helper(args: &[String]) {
    // The installed link is `spo2` and the app is `SpO2`. A development build is no link.
    let called = std::env::args_os().next().is_some_and(|name| std::path::Path::new(&name).ends_with("spo2"));
    let linked = called && std::env::current_exe().and_then(std::fs::canonicalize).is_ok_and(|exe| exe.ends_with("SpO2"));
    let command = args.first().is_some_and(|a| COMMANDS.contains(&a.as_str()));
    if !linked && !command {
        return;
    }
    let Some(helper) = monitor::helper() else {
        eprintln!("spo2: can't find the spo2 helper");
        std::process::exit(127);
    };
    let err = std::process::Command::new(&helper).args(std::env::args_os().skip(1)).exec();
    eprintln!("spo2: can't run {}: {err}", helper.display());
    std::process::exit(127);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    forward_to_helper(&args);
    rune::set_app_id("dev.spo2.SpO2");
    let has = |name: &str| args.iter().any(|a| a == name);
    // Rune's own headless commands. `--panel` draws the popover instead of the window, and `--phone` the iPhone app,
    // with its list of computers let down after `--computers`.
    let headless = cfg!(feature = "snapshots") && ["--snap", "--tree", "--script", "--list-scenes"].into_iter().any(has);
    let window = AppSpec {
        min_size: Some(window::MIN_SIZE),
        scenes: SCENES,
        fonts: CHICAGO,
        on_key: Some(on_window_key),
        ..AppSpec::new("SpO2", window::SIZE, sample, window::view)
    };
    if headless {
        let popover = AppSpec { scenes: SCENES, fonts: CHICAGO, ..AppSpec::new("SpO2", (panel::OUTER, 604.0), sample, panel::view) };
        #[cfg(feature = "snapshots")]
        if has("--phone") {
            use ui::phone;
            let spec = AppSpec { scenes: SCENES, fonts: CHICAGO, ..AppSpec::new("SpO2", phone::SIZE, sample_phone, phone::view) };
            return App::new(spec).run();
        }
        if has("--panel") { App::new(popover).fit_content_height().run() } else { App::new(window).titlebar(Titlebar::new(window::BAR)).run() }
        return;
    }

    let path = Config::path();
    let first_run = !path.exists();
    let config = Config::load(&path);
    if first_run && let Err(e) = config.save(&path) {
        eprintln!("spo2: can't save {}: {e}", path.display());
    }
    let (commands, inbox) = channel();
    let (state, sender) = (config.clone(), commands.clone());
    let mut app = App::new(window)
        .titlebar(Titlebar::new(window::BAR))
        // Or nothing behind the window can show through it.
        .transparent(true)
        .init(move || {
            let mut ui = Ui::new(state, sender, open_window);
            ui.login = rune::login_item_status();
            ui.request_notifications = request_notifications;
            ui
        })
        // Without `release_gpu_when_closed`: the window it reopens can panic (anomalyco/rune#11902).
        .keep_running()
        .on_close(on_window_close)
        .on_reopen(on_reopen);
    let has_battery = mac::has_battery();
    // Up to the ninth, as the keys run out there.
    for (at, page) in Page::ALL.into_iter().filter(|&p| p != Page::Battery || has_battery).enumerate() {
        let mut item = MenuItem::with_action(page.name(), move |ui: &mut Ui, _: &mut Tx| ui.go(page)).menu("View");
        if at < 9 {
            item = item.key_equivalent(format!("mod+{}", at + 1).parse().expect("a digit is a key"));
        }
        app = app.menu_item(item);
    }
    // The first run opens the window, or a new user might not notice anything started.
    if !first_run && !has("--window") {
        app = app.accessory().windowless();
    }
    let popover = OverlaySpec::new("spo2-panel", (panel::OUTER, 0.0), panel::view)
        .interactive(true)
        .options(OverlayOptions { keys: KeyPolicy::OnDemand, input: OverlayInput::Regions, ..OverlayOptions::default() })
        .fit_content_height()
        .on_key(on_panel_key);
    let panel = app.overlay(popover, Ui::new(config.clone(), commands.clone(), open_window).for_surface(Surface::Popover));
    let live = Live {
        app: app.handle(),
        panel,
        tray: Mutex::new(None),
        panel_open: AtomicBool::new(false),
        hidden_at: Mutex::new(None),
        strip: Mutex::new(None),
        commands,
    };
    LIVE.set(live).ok().expect("main runs once");
    let live = LIVE.get().expect("set above");
    live.app.set_color_scheme(config.theme.scheme());

    let blank = TrayIcon::rgba(2, 44, vec![0; 2 * 44 * 4]).point_size(1.0, strip::HEIGHT).template(true);
    let menu = vec![
        TrayItem::action("open", "Open SpO2"),
        TrayItem::action("settings", "Settings…"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit SpO2"),
    ];
    let tray = Tray::new(TraySpec::new("dev.spo2.SpO2", "SpO2", blank).menu(menu), |event| {
        let Some(live) = LIVE.get() else { return };
        match event {
            TrayEvent::Activate { .. } => live.toggle_panel(),
            TrayEvent::MenuOpened => live.hide_panel(),
            TrayEvent::Menu(id) => match id.as_str() {
                "open" => live.open_window(Page::Overview, None),
                "settings" => live.open_window(Page::MenuBar, None),
                "quit" => live.app.quit(),
                _ => {}
            },
            _ => {}
        }
    });
    match tray {
        Ok(tray) => *live.tray.lock().unwrap_or_else(PoisonError::into_inner) = Some(tray),
        Err(e) => eprintln!("spo2: no menu bar item: {e}"),
    }
    mac::on_outside_click(clicked_outside);
    let on_unlock = || tell(Command::SystemUnlock);
    mac::watch_system(|| tell(Command::SystemSleep), || tell(Command::SystemWake), on_unlock, on_menu_bar);
    mac::catch_sigterm(|| {
        stop_connections();
        std::process::exit(0);
    });
    rune::fast_exit(stop_connections);
    mac::square_window(config.theme.framed());
    mac::setup_notifications(open_recorder);
    refresh_notifications();
    std::thread::Builder::new()
        .name("monitor".into())
        .spawn(move || monitor::run(config, path, inbox, Outputs))
        .expect("the system can start a thread");
    app.run();
}
