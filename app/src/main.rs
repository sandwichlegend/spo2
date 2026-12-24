//! SpO2: a system monitor for the menu bar and the desktop. A client thread talks to the `spo2`
//! server, and Rune draws the results.

mod config;
mod connections;
mod engine;
mod fleet;
mod frame;
mod history;
mod mac;
mod monitor;
mod recorder;
#[path = "../../engine/src/ssh_shared.rs"]
mod ssh_shared;
mod strip;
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

use config::{Config, Theme};
use frame::Frame;
use monitor::{Command, Surfaces};
use recorder::Incident;
use strip::Strip;
use ui::{Page, Ui, panel, window};

/// Commands that older links to `SpO2` passed to the app directly.
const COMMANDS: &[&str] = &[
    "now", "run", "compare", "history", "servers", "stream", "skill", "install", "help", "--help", "-h", "--version", "-V",
];

/// The live app, for callbacks that carry no state of their own.
struct Live {
    app: AppHandle<Ui>,
    panel: OverlayHandle<Ui>,
    tray: Mutex<Option<Tray>>,
    panel_open: AtomicBool,
    hidden_at: Mutex<Option<Instant>>,
    commands: Sender<Command>,
}

static LIVE: OnceLock<Live> = OnceLock::new();

impl Live {
    fn with_tray<R>(&self, f: impl FnOnce(&Tray) -> R) -> Option<R> {
        self.tray.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(f)
    }

    fn open_window(&self, page: Page) {
        self.hide_panel();
        self.app.update(move |ui, _| ui.go(page));
        self.app.set_dock_icon(true);
        self.app.open();
        self.commands.send(Command::Shown).ok();
        refresh_notifications();
    }

    fn hide_panel(&self) {
        if self.panel_open.swap(false, Ordering::Relaxed) {
            self.panel.hide();
            self.with_tray(|t| t.set_highlighted(false));
            *self.hidden_at.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        }
    }

    fn toggle_panel(&self) {
        // The press that lands on the status item also counts as a press outside the popover, so
        // by now that press may already have closed it.
        let hidden_at = *self.hidden_at.lock().unwrap_or_else(PoisonError::into_inner);
        let just_hidden = hidden_at.is_some_and(|at| at.elapsed() < Duration::from_millis(400));
        if self.panel_open.load(Ordering::Relaxed) {
            self.hide_panel();
        } else if !just_hidden {
            if let Some(place) = mac::status_item_place() {
                self.panel.set_placement(Some(under(&place)));
            }
            self.panel_open.store(true, Ordering::Relaxed);
            self.commands.send(Command::Shown).ok();
            self.panel.update(|ui, _| mac::dark_popover(ui.config.theme.scheme() == rune::ColorScheme::Dark));
            self.panel.show();
            self.panel.request_keys();
            self.with_tray(|t| t.set_highlighted(true));
        }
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
    fn watched(&self) -> bool {
        LIVE.get().is_some_and(|l| l.app.is_visible() || l.panel_open.load(Ordering::Relaxed))
    }

    fn window_visible(&self) -> bool {
        LIVE.get().is_some_and(|l| l.app.is_visible())
    }

    fn show(&self, frame: &Arc<Frame>) {
        let Some(live) = LIVE.get() else { return };
        let (a, b) = (frame.clone(), frame.clone());
        live.app.update(move |ui, _| ui.receive(a));
        live.panel.update(move |ui, _| ui.receive(b));
    }

    fn show_fleet(&self, fleet: &Arc<fleet::FleetSnapshot>) {
        let Some(live) = LIVE.get() else { return };
        let (a, b) = (fleet.clone(), fleet.clone());
        live.app.update(move |ui, _| ui.receive_fleet(a));
        live.panel.update(move |ui, _| ui.receive_fleet(b));
    }

    fn configure(&self, config: &Config) {
        let Some(live) = LIVE.get() else { return };
        // The window made the change, so only the popover hasn't heard.
        let config = config.clone();
        live.panel.update(move |ui, _| ui.configure(config));
    }

    fn configure_all(&self, config: &Config) {
        let Some(live) = LIVE.get() else { return };
        let (a, b) = (config.clone(), config.clone());
        live.app.update(move |ui, _| ui.configure(a));
        live.panel.update(move |ui, _| ui.configure(b));
    }

    fn set_strip(&self, strip: &Strip) {
        let Some(live) = LIVE.get() else { return };
        let dark = mac::menu_bar_dark();
        if strip.has_color {
            mac::refresh_menu_bar_dark(on_menu_bar_appearance);
        }
        live.with_tray(|t| {
            if let Err(e) = t.set_icon(icon(strip, dark)) {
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

fn icon(strip: &Strip, dark_bar: bool) -> TrayIcon {
    let ((w, h), (wide, tall)) = (strip.pixels(), strip.points());
    if strip.has_color {
        let ink = if dark_bar { [255, 255, 255] } else { [0, 0, 0] };
        TrayIcon::rgba(w, h, strip.rgba(ink)).point_size(wide, tall).template(false)
    } else {
        TrayIcon::rgba(w, h, strip.rgba([0; 3])).point_size(wide, tall).template(true)
    }
}

/// Stops every `ssh`. One that waits at a login has nothing to tell it that the app is gone.
fn stop_connections() {
    let Some(live) = LIVE.get() else { return };
    let (stopping, stopped) = channel();
    live.commands.send(Command::Quit(stopping)).ok();
    stopped.recv_timeout(Duration::from_secs(1)).ok();
}

fn on_sigterm() {
    stop_connections();
    std::process::exit(0);
}

fn on_sleep() {
    if let Some(live) = LIVE.get() {
        live.commands.send(Command::SystemSleep).ok();
    }
}

fn on_wake() {
    if let Some(live) = LIVE.get() {
        live.commands.send(Command::SystemWake).ok();
    }
}

fn on_menu_bar_appearance(_dark: bool) {
    if let Some(live) = LIVE.get() {
        live.commands.send(Command::MenuBarAppearance).ok();
    }
}

fn open_window(page: Page) {
    if let Some(live) = LIVE.get() {
        live.open_window(page);
    }
}

fn open_recorder() { open_window(Page::Recorder); }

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

fn on_window_key(ui: &mut Ui, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
        Key::Command(digit @ '1'..='9') => ui.go_to(digit as usize - '1' as usize),
        Key::Command('w') => tx.close_window(),
        Key::Command('q') => tx.quit(),
        Key::Command(',') => ui.go(Page::MenuBar),
        _ => return false,
    }
    true
}

fn on_panel_key(_: &mut Ui, event: &KeyEvent, _: &mut Tx) -> bool {
    let escape = event.key == Key::Escape;
    if escape {
        clicked_outside();
    }
    escape
}

fn on_window_close(_: &mut Ui, _: &mut Tx) {
    if let Some(live) = LIVE.get() {
        live.app.set_dock_icon(false);
        live.commands.send(Command::Connections(None)).ok();
    }
}

/// Opened again from Finder or Spotlight. Rune leaves a hidden window to apps without a Dock icon.
fn on_reopen(_: &mut Ui, window_visible: bool, _: &mut Tx) -> bool {
    if !window_visible {
        open_window(Page::Overview);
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
fn sample_frame() -> Arc<Frame> { engine::demo::frame() }

/// State for headless snapshots. Nobody listens for its edits.
fn sample() -> Ui {
    let mut ui = Ui::new(Config { save_history: Some(true), ..Config::default() }, channel().0, |_| {});
    ui.receive(sample_frame());
    ui
}

type Scene = (&'static str, fn(&mut Ui));

fn theme(ui: &mut Ui, theme: Theme) { ui.configure(Config { theme, ..ui.config.clone() }) }

/// Changes what the recorder knows, in a scene.
fn record(ui: &mut Ui, change: impl FnOnce(&mut recorder::Record)) {
    let frame = ui.frame.as_mut().and_then(Arc::get_mut).expect("a scene starts with the only copy of its frame");
    change(&mut frame.record);
}

#[cfg(feature = "snapshots")]
fn demo_fleet(ui: &mut Ui) { engine::demo::apply_fleet(ui); }

#[cfg(not(feature = "snapshots"))]
fn demo_fleet(_: &mut Ui) {}

/// Every page in every theme, and the states that have a look of their own. The window draws the
/// page; with `--panel` the same scene sets up the popover.
const SCENES: &[Scene] = &[
    ("overview", |_| {}),
    ("cpu", |ui| ui.go(Page::Cpu)),
    ("gpu", |ui| ui.go(Page::Gpu)),
    ("memory", |ui| ui.go(Page::Memory)),
    ("sensors", |ui| ui.go(Page::Sensors)),
    ("network", |ui| ui.go(Page::Network)),
    ("disk", |ui| ui.go(Page::Disk)),
    ("recorder", |ui| ui.go(Page::Recorder)),
    ("servers", |ui| { demo_fleet(ui); ui.go(Page::Servers) }),
    ("menu-bar", |ui| ui.go(Page::MenuBar)),
    ("menu-bar-fleet", |ui| { demo_fleet(ui); ui.go(Page::MenuBar) }),
    ("general", |ui| ui.go(Page::General)),
    ("bondi", |ui| theme(ui, Theme::Bondi)),
    ("bondi-cpu", |ui| { theme(ui, Theme::Bondi); ui.go(Page::Cpu) }),
    ("bondi-recorder", |ui| { theme(ui, Theme::Bondi); ui.go(Page::Recorder) }),
    ("bondi-servers", |ui| { theme(ui, Theme::Bondi); demo_fleet(ui); ui.go(Page::Servers) }),
    ("bondi-menu-bar", |ui| { theme(ui, Theme::Bondi); ui.go(Page::MenuBar) }),
    ("bondi-memory", |ui| { theme(ui, Theme::Bondi); ui.go(Page::Memory) }),
    ("bondi-sensors", |ui| { theme(ui, Theme::Bondi); ui.go(Page::Sensors) }),
    ("bondi-network", |ui| { theme(ui, Theme::Bondi); ui.go(Page::Network) }),
    ("bondi-disk", |ui| { theme(ui, Theme::Bondi); ui.go(Page::Disk) }),
    ("bondi-grape", |ui| { ui.config.flavor = config::Flavor::Grape; theme(ui, Theme::Bondi) }),
    ("bondi-tangerine", |ui| { ui.config.flavor = config::Flavor::Tangerine; theme(ui, Theme::Bondi) }),
    ("bondi-welcome", |ui| { theme(ui, Theme::Bondi); ui.config.save_history = None }),
    ("bondi-time-travel", |ui| { theme(ui, Theme::Bondi); ui.rewind(Some(21)) }),
    ("bondi-general", |ui| { theme(ui, Theme::Bondi); ui.go(Page::General) }),
    ("aqua", |ui| theme(ui, Theme::Aqua)),
    ("aqua-cpu", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Cpu) }),
    ("aqua-gpu", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Gpu) }),
    ("aqua-sensors", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Sensors) }),
    ("aqua-disk", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Disk) }),
    ("aqua-tab-memory", |ui| { theme(ui, Theme::Aqua); ui.show_tab(Page::Memory) }),
    ("aqua-memory", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Memory) }),
    ("aqua-network", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Network) }),
    ("aqua-recorder", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Recorder) }),
    ("aqua-servers", |ui| { theme(ui, Theme::Aqua); demo_fleet(ui); ui.go(Page::Servers) }),
    ("aqua-menu-bar", |ui| { theme(ui, Theme::Aqua); ui.go(Page::MenuBar) }),
    ("aqua-general", |ui| { theme(ui, Theme::Aqua); ui.go(Page::General) }),
    ("aqua-welcome", |ui| { theme(ui, Theme::Aqua); ui.config.save_history = None }),
    ("aqua-time-travel", |ui| { theme(ui, Theme::Aqua); ui.rewind(Some(21)) }),
    ("classic", |ui| theme(ui, Theme::Classic)),
    ("classic-cpu", |ui| { theme(ui, Theme::Classic); ui.go(Page::Cpu) }),
    ("classic-gpu", |ui| { theme(ui, Theme::Classic); ui.go(Page::Gpu) }),
    ("classic-memory", |ui| { theme(ui, Theme::Classic); ui.go(Page::Memory) }),
    ("classic-sensors", |ui| { theme(ui, Theme::Classic); ui.go(Page::Sensors) }),
    ("classic-network", |ui| { theme(ui, Theme::Classic); ui.go(Page::Network) }),
    ("classic-disk", |ui| { theme(ui, Theme::Classic); ui.go(Page::Disk) }),
    ("classic-recorder", |ui| { theme(ui, Theme::Classic); ui.go(Page::Recorder) }),
    ("classic-servers", |ui| { theme(ui, Theme::Classic); demo_fleet(ui); ui.go(Page::Servers) }),
    ("classic-menu-bar", |ui| { theme(ui, Theme::Classic); ui.go(Page::MenuBar) }),
    ("classic-general", |ui| { theme(ui, Theme::Classic); ui.go(Page::General) }),
    ("welcome", |ui| ui.config.save_history = None),
    ("classic-welcome", |ui| { theme(ui, Theme::Classic); ui.config.save_history = None }),
    // The pointer on the saved history, six hours back.
    ("cpu-day", |ui| { ui.go(Page::Cpu); ui.rewind_day(Some(360)) }),
    ("network-open", |ui| { ui.go(Page::Network); ui.toggle_app("Safari") }),
    ("bondi-network-open", |ui| { theme(ui, Theme::Bondi); ui.go(Page::Network); ui.toggle_app("Safari") }),
    ("aqua-network-open", |ui| { theme(ui, Theme::Aqua); ui.go(Page::Network); ui.toggle_app("Safari") }),
    ("classic-network-open", |ui| { theme(ui, Theme::Classic); ui.go(Page::Network); ui.toggle_app("Safari") }),
    ("network-day", |ui| { ui.go(Page::Network); ui.rewind_day(Some(420)) }),
    ("bondi-network-day", |ui| { theme(ui, Theme::Bondi); ui.go(Page::Network); ui.rewind_day(Some(420)) }),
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
    ("classic-idle", |ui| { theme(ui, Theme::Classic); record(ui, |r| r.run = None) }),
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
    // Rune's own headless commands. `--panel` draws the popover instead of the window.
    let headless = cfg!(feature = "snapshots") && ["--snap", "--tree", "--script", "--list-scenes"].into_iter().any(has);
    let window = AppSpec {
        min_size: Some(window::MIN_SIZE),
        scenes: SCENES,
        fonts: CHICAGO,
        on_key: Some(on_window_key),
        ..AppSpec::new("SpO2", window::SIZE, sample, window::view)
    };
    if headless {
        let popover = AppSpec { scenes: SCENES, fonts: CHICAGO, ..AppSpec::new("SpO2", (panel::OUTER, 520.0), sample, panel::view) };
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
        .color_scheme(config.theme.scheme())
        .init(move || {
            let mut ui = Ui::new(state, sender, open_window);
            ui.login = rune::login_item_status();
            ui.request_notifications = request_notifications;
            ui
        })
        .keep_running()
        .release_gpu_when_closed()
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
    let panel = app.overlay(popover, Ui::new(config.clone(), commands.clone(), open_window));
    let live = Live {
        app: app.handle(),
        panel,
        tray: Mutex::new(None),
        panel_open: AtomicBool::new(false),
        hidden_at: Mutex::new(None),
        commands,
    };
    LIVE.set(live).ok().expect("main runs once");
    let live = LIVE.get().expect("set above");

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
                "open" => live.open_window(Page::Overview),
                "settings" => live.open_window(Page::MenuBar),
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
    mac::watch_system_events(on_sleep, on_wake, on_menu_bar_appearance);
    mac::catch_sigterm(on_sigterm);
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
