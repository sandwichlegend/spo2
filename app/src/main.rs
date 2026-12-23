//! SpO2: a system monitor for the menu bar and the desktop. The Blood engine reads the machine,
//! one thread samples it, and Rune draws the results.

mod cli;
mod config;
mod engine;
mod frame;
mod history;
mod mac;
mod monitor;
mod processes;
mod recorder;
mod strip;
mod ui;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rune::{
    App, AppHandle, AppSpec, Key, KeyEvent, KeyPolicy, OverlayHandle, OverlayOptions, OverlayPlacement, OverlaySpec,
    Titlebar, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx,
};

use config::{Config, Theme};
use frame::Frame;
use monitor::{Command, Surfaces};
use strip::Strip;
use ui::{Page, Ui, panel, window};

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
            self.panel.show();
            self.panel.request_keys();
            self.with_tray(|t| t.set_highlighted(true));
        }
    }
}

/// Where the popover goes: centred under the menu bar item, kept on its screen.
fn under(place: &mac::Place) -> OverlayPlacement {
    const MARGIN: f32 = 8.0;
    const TALLEST: f32 = 900.0;
    let y = place.item_bottom + 6.0;
    let centre = (place.item[0] + place.item[1]) / 2.0;
    let x = (centre - panel::WIDTH / 2.0).min(place.screen[1] - panel::WIDTH - MARGIN).max(place.screen[0] + MARGIN);
    OverlayPlacement::Rect { x, y, width: panel::WIDTH, height: (place.screen_bottom - y - MARGIN).min(TALLEST) }
}

struct Outputs;

impl Surfaces for Outputs {
    fn watched(&self) -> bool {
        LIVE.get().is_some_and(|l| l.app.is_visible() || l.panel_open.load(Ordering::Relaxed))
    }

    fn show(&self, frame: &Arc<Frame>) {
        let Some(live) = LIVE.get() else { return };
        let (a, b) = (frame.clone(), frame.clone());
        live.app.update(move |ui, _| ui.receive(a));
        live.panel.update(move |ui, _| ui.receive(b));
    }

    fn configure(&self, config: &Config) {
        let Some(live) = LIVE.get() else { return };
        // The window made the change, so only the popover hasn't heard.
        let config = config.clone();
        live.panel.update(move |ui, _| ui.configure(config));
    }

    fn set_strip(&self, strip: &Strip) {
        let Some(live) = LIVE.get() else { return };
        live.with_tray(|t| {
            if let Err(e) = t.set_icon(icon(strip)) {
                eprintln!("spo2: can't update the menu bar: {e}");
            }
        });
    }
}

fn icon(strip: &Strip) -> TrayIcon {
    let ((w, h), (wide, tall)) = (strip.pixels(), strip.points());
    TrayIcon::rgba(w, h, strip.rgba([0; 3])).point_size(wide, tall).template(true)
}

fn open_window(page: Page) {
    if let Some(live) = LIVE.get() {
        live.open_window(page);
    }
}

extern "C" fn clicked_outside() {
    if let Some(live) = LIVE.get() {
        live.hide_panel();
    }
}

fn on_window_key(ui: &mut Ui, event: &KeyEvent, tx: &mut Tx) -> bool {
    match event.key {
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
    }
}

/// Opened again from Finder or Spotlight. Rune leaves a hidden window to apps without a Dock icon.
fn on_reopen(_: &mut Ui, window_visible: bool, _: &mut Tx) -> bool {
    if !window_visible {
        open_window(Page::Overview);
    }
    !window_visible
}

/// Two seconds of real readings, for tests.
#[cfg(not(feature = "snapshots"))]
fn sample_frame() -> Arc<Frame> {
    let mut engine = engine::Engine::new();
    engine.sample(true);
    let past = (0..40).map(|_| {
        std::thread::sleep(Duration::from_millis(50));
        Arc::from(engine.sample(true))
    });
    Arc::new(Frame::new(past.collect(), recorder::Record::default(), Arc::default()))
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

/// Every page in every theme, and the states that have a look of their own. The window draws the
/// page; with `--panel` the same scene sets up the popover.
const SCENES: &[Scene] = &[
    ("overview", |_| {}),
    ("recorder", |ui| ui.go(Page::Recorder)),
    ("menu-bar", |ui| ui.go(Page::MenuBar)),
    ("general", |ui| ui.go(Page::General)),
    ("glass", |ui| theme(ui, Theme::Glass)),
    ("glass-recorder", |ui| { theme(ui, Theme::Glass); ui.go(Page::Recorder) }),
    ("glass-menu-bar", |ui| { theme(ui, Theme::Glass); ui.go(Page::MenuBar) }),
    ("glass-general", |ui| { theme(ui, Theme::Glass); ui.go(Page::General) }),
    ("classic", |ui| theme(ui, Theme::Classic)),
    ("classic-recorder", |ui| { theme(ui, Theme::Classic); ui.go(Page::Recorder) }),
    ("classic-menu-bar", |ui| { theme(ui, Theme::Classic); ui.go(Page::MenuBar) }),
    ("classic-general", |ui| { theme(ui, Theme::Classic); ui.go(Page::General) }),
    ("mono", |ui| theme(ui, Theme::Mono)),
    ("mono-recorder", |ui| { theme(ui, Theme::Mono); ui.go(Page::Recorder) }),
    ("mono-menu-bar", |ui| { theme(ui, Theme::Mono); ui.go(Page::MenuBar) }),
    ("mono-general", |ui| { theme(ui, Theme::Mono); ui.go(Page::General) }),
    ("welcome", |ui| ui.config.save_history = None),
    ("glass-welcome", |ui| { theme(ui, Theme::Glass); ui.config.save_history = None }),
    ("classic-welcome", |ui| { theme(ui, Theme::Classic); ui.config.save_history = None }),
    ("mono-welcome", |ui| { theme(ui, Theme::Mono); ui.config.save_history = None }),
    // The pointer on the day's graph, six hours back.
    ("recorder-day", |ui| { ui.go(Page::Recorder); ui.rewind_day(Some(360)) }),
    ("week", |ui| { ui.config.history_hours = 7 * 24; ui.go(Page::Recorder) }),
    // The pointer on a graph, 42 seconds back.
    ("time-travel", |ui| ui.rewind(Some(21))),
    ("glass-time-travel", |ui| { theme(ui, Theme::Glass); ui.rewind(Some(21)) }),
    ("classic-time-travel", |ui| { theme(ui, Theme::Classic); ui.rewind(Some(21)) }),
    ("mono-time-travel", |ui| { theme(ui, Theme::Mono); ui.rewind(Some(21)) }),
    ("trouble", |ui| record(ui, |r| r.incidents[0].ongoing = true)),
    ("idle", |ui| record(ui, |r| r.run = None)),
    ("idle-recorder", |ui| { record(ui, |r| r.run = None); ui.go(Page::Recorder) }),
    ("empty-recorder", |ui| { record(ui, |r| *r = recorder::Record::default()); ui.go(Page::Recorder) }),
    ("mono-empty-recorder", |ui| { theme(ui, Theme::Mono); record(ui, |r| *r = recorder::Record::default()); ui.go(Page::Recorder) }),
];

/// Built in, because few Macs have it installed. Licensed under `assets/OpenMono-OFL.txt`.
const OPENMONO: &[&[u8]] =
    &[include_bytes!("../assets/OpenMono-Regular.ttf"), include_bytes!("../assets/OpenMono-SemiBold.ttf")];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The installed link is `spo2` and the app is `SpO2`. A development build is no link.
    let called = std::env::args_os().next().is_some_and(|name| std::path::Path::new(&name).ends_with("spo2"));
    let named = called && std::env::current_exe().and_then(std::fs::canonicalize).is_ok_and(|exe| exe.ends_with("SpO2"));
    if let Some(code) = cli::main(&args, named) {
        std::process::exit(code);
    }
    for file in OPENMONO {
        mac::add_font(file);
    }
    rune::set_app_id("dev.spo2.SpO2");
    let has = |name: &str| args.iter().any(|a| a == name);
    // Rune's own headless commands. `--panel` draws the popover instead of the window.
    let headless = cfg!(feature = "snapshots") && ["--snap", "--tree", "--script", "--list-scenes"].into_iter().any(has);
    let window = AppSpec {
        min_size: Some(window::MIN_SIZE),
        scenes: SCENES,
        fonts: OPENMONO,
        on_key: Some(on_window_key),
        ..AppSpec::new("SpO2", window::SIZE, sample, window::view)
    };
    if headless {
        let popover = AppSpec { scenes: SCENES, fonts: OPENMONO, ..AppSpec::new("SpO2", (panel::WIDTH, 900.0), sample, panel::view) };
        if has("--panel") { App::new(popover).run() } else { App::new(window).titlebar(Titlebar::new(window::BAR)).run() }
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
        .transparent(config.theme.transparent())
        .color_scheme(config.theme.scheme())
        .init(move || {
            let mut ui = Ui::new(state, sender, open_window);
            ui.login = rune::login_item_status();
            ui
        })
        .keep_running()
        .release_gpu_when_closed()
        .on_close(on_window_close)
        .on_reopen(on_reopen);
    // The first run opens the window, or a new user might not notice anything started.
    if !first_run && !has("--window") {
        app = app.accessory().windowless();
    }
    let popover = OverlaySpec::new("spo2-panel", (panel::WIDTH, 900.0), panel::view)
        .interactive(true)
        .options(OverlayOptions { keys: KeyPolicy::OnDemand, ..OverlayOptions::default() })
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
    std::thread::Builder::new()
        .name("monitor".into())
        .spawn(move || monitor::run(config, path, inbox, Outputs))
        .expect("the system can start a thread");
    app.run();
}
