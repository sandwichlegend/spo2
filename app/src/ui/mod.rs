//! What the popover and the window share: their state, theme and building blocks.

mod aqua;
mod aqua_pages;
mod charts;
mod general;
mod icons;
mod menu_bar;
pub mod panel;
mod pages;
mod parts;
mod plastic;
mod platinum;
mod recorder;
mod skin;
mod welcome;
pub mod window;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use rune::{ColorScheme, Cx, Pixels, Tx};
use rune_kit::SortableState;

use crate::config::{Config, Item, Look, Metric, Theme};
use crate::connections::Period;
use crate::engine::Snapshot;
use crate::frame::Frame;
use crate::mac;
use crate::monitor::Command;
use crate::recorder::Run;
use crate::strip::{self, Strip};
use skin::Skin;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    Cpu,
    Gpu,
    Memory,
    Sensors,
    Network,
    Disk,
    Battery,
    Recorder,
    MenuBar,
    General,
}

impl Page {
    /// In the order they are listed, and that Classic's icons are stored in.
    pub const ALL: [Page; 11] = [
        Page::Overview, Page::Cpu, Page::Gpu, Page::Memory, Page::Sensors, Page::Network, Page::Disk, Page::Battery,
        Page::Recorder, Page::MenuBar, Page::General,
    ];
    /// Those that are about something this Mac measures.
    const METRICS: [Page; 7] =
        [Page::Cpu, Page::Gpu, Page::Memory, Page::Sensors, Page::Network, Page::Disk, Page::Battery];

    pub fn name(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Cpu => "CPU",
            Page::Gpu => "GPU",
            Page::Memory => "Memory",
            Page::Sensors => "Sensors",
            Page::Network => "Network",
            Page::Disk => "Disk",
            Page::Battery => "Battery",
            Page::Recorder => "Recorder",
            Page::MenuBar => "Menu Bar",
            Page::General => "General",
        }
    }

    /// The SF Symbol that stands for it.
    fn symbol(self) -> &'static str {
        match self {
            Page::Overview => "gauge.with.dots.needle.50percent",
            Page::Cpu => "cpu",
            Page::Gpu => "display",
            Page::Memory => "memorychip",
            Page::Sensors => "thermometer.medium",
            Page::Network => "network",
            Page::Disk => "internaldrive",
            Page::Battery => "battery.75percent",
            Page::Recorder => "record.circle",
            Page::MenuBar => "menubar.rectangle",
            Page::General => "gearshape",
        }
    }

    /// Whether this Mac has what the page is about.
    fn present(self, s: &Snapshot) -> bool { self != Page::Battery || Metric::Battery.present(s) }
}

/// A strip rendered for the settings page, with its size in points.
struct Preview {
    pixels: Pixels,
    size: (f32, f32),
}

pub struct Ui {
    pub frame: Option<Arc<Frame>>,
    pub config: Config,
    pub page: Page,
    pub login: rune::LoginItemStatus,
    login_failed: bool,
    pub notify_permission: mac::NotificationPermission,
    pub request_notifications: fn(),
    commands: Sender<Command>,
    /// How many samples back the pointer is, while it is on a graph.
    back: Option<usize>,
    /// How many points back the pointer is, while it is on a graph of the saved history.
    day_back: Option<usize>,
    /// Whether the busiest processes are those that use the most memory, not CPU.
    by_memory: bool,
    /// The window's size, and what it was before it was rolled up to its title bar.
    size: Cell<(f32, f32)>,
    rolled_up: Option<(f32, f32)>,
    /// The answer about saving history, until the welcome page is done with.
    save_choice: bool,
    order: SortableState,
    /// The menu bar component whose looks are on offer, by position.
    picked: usize,
    /// Up to two runs set side by side, by number. Empty means the newest two.
    compared: Vec<u32>,
    /// Each menu bar component in its look, and every look of the picked one.
    items: Vec<Preview>,
    looks: Vec<(Look, Preview)>,
    /// How far each of Aqua's scroll bars is down, how far it can go, and how much is in view.
    scrolls: HashMap<&'static str, [f32; 3]>,
    /// The tab in front on Aqua's overview, and whether the window's toolbar is put away.
    tab: Page,
    side_hidden: bool,
    /// How far back the Network page's Apps section looks, and which apps are opened.
    pub connections_period: Period,
    pub open_apps: HashSet<String>,
    pub open_window: fn(Page),
    /// The reading that is open in the popover, and the graph under the pointer.
    opened: Option<Page>,
    pointed: Option<&'static [crate::frame::Series]>,
    /// The item of Aqua's menu that is blinking.
    picked_item: Option<aqua_pages::Picked>,
}

impl Preview {
    fn new(strip: &Strip) -> Self {
        let (w, h) = strip.pixels();
        // White, so the theme can tint it.
        Self { pixels: Pixels::from_rgba(w, h, strip.rgba([255; 3])), size: strip.points() }
    }
}

impl Theme {
    /// How macOS should draw what it draws in the window. The old themes are always light, and white text
    /// needs dark glass behind it.
    pub fn scheme(self) -> ColorScheme {
        match self {
            Theme::Native => ColorScheme::System,
            Theme::Bondi => ColorScheme::Dark,
            Theme::Aqua | Theme::Classic => ColorScheme::Light,
        }
    }
}

impl Ui {
    pub fn new(config: Config, commands: Sender<Command>, open_window: fn(Page)) -> Self {
        Self {
            frame: None,
            config,
            page: Page::Overview,
            login: rune::LoginItemStatus::Disabled,
            login_failed: false,
            notify_permission: mac::NotificationPermission::Unknown,
            request_notifications: || {},
            commands,
            back: None,
            day_back: None,
            by_memory: false,
            size: Cell::new(window::SIZE),
            rolled_up: None,
            save_choice: true,
            order: SortableState::new(),
            picked: 0,
            compared: Vec::new(),
            items: Vec::new(),
            looks: Vec::new(),
            scrolls: HashMap::new(),
            tab: Page::Cpu,
            side_hidden: false,
            connections_period: Period::default(),
            open_apps: HashSet::new(),
            open_window,
            opened: None,
            pointed: None,
            picked_item: None,
        }
    }

    pub fn receive(&mut self, frame: Arc<Frame>) {
        self.frame = Some(frame);
        self.refresh_previews();
    }

    fn skin(&self, cx: &Cx<Ui>) -> Skin { Skin::new(self.config.theme, &self.config, cx.system_dark(), cx.accent()) }

    /// The sample on show: the latest, or the one the pointer has gone back to.
    fn shown(&self) -> Option<&Snapshot> { Some(self.frame.as_ref()?.back(self.back.unwrap_or(0))) }

    /// The CPU's load now, from 0 to 1.
    fn load(&self) -> f32 {
        let load = self.frame.as_ref().map_or(0.0, |f| f.now().cpu_usage / 100.0);
        if load.is_finite() { load.clamp(0.0, 1.0) } else { 0.0 }
    }

    /// Goes back `back` samples, as pointing at a graph does. `None` returns to now.
    pub fn rewind(&mut self, back: Option<usize>) {
        let oldest = self.frame.as_ref().map_or(0, |f| f.samples() - 1);
        self.back = back.map(|b| b.min(oldest));
    }

    pub fn rewind_day(&mut self, back: Option<usize>) { self.day_back = back; }

    /// How long ago the sample on show was taken, when it isn't the latest.
    fn ago_secs(&self) -> Option<u32> {
        self.back.filter(|&b| b > 0).map(|b| b as u32 * self.config.interval_secs)
    }

    fn measure(&self, on: bool) { self.commands.send(Command::Measure(on)).ok(); }

    /// Adds a run to the comparison or takes it out. A third pick replaces the oldest.
    fn compare(&mut self, number: u32) {
        match self.compared.iter().position(|&n| n == number) {
            Some(at) => drop(self.compared.remove(at)),
            None => {
                self.compared.push(number);
                if self.compared.len() > 2 {
                    self.compared.remove(0);
                }
            }
        }
    }

    /// The runs set side by side, newest first: the picked ones, or else the two newest.
    fn comparison<'a>(&self, runs: &[&'a Run]) -> Vec<&'a Run> {
        let picked: Vec<&Run> = runs.iter().copied().filter(|r| self.compared.contains(&r.number)).collect();
        if picked.is_empty() { runs.iter().copied().take(2).collect() } else { picked }
    }

    /// Puts a menu bar component's looks on offer.
    fn pick(&mut self, at: usize) {
        self.picked = at;
        self.refresh_previews();
    }

    pub fn configure(&mut self, config: Config) {
        // Not every theme can open the same readings.
        if config.theme != self.config.theme {
            self.opened = None;
        }
        self.config = config;
        self.refresh_previews();
    }

    /// Applies macOS's answer after asking to turn notifications on.
    pub fn finish_notify(&mut self, permission: mac::NotificationPermission) {
        self.notify_permission = permission;
        let on = permission == mac::NotificationPermission::Allowed;
        if self.config.notify_trouble != on {
            self.edit(|c| c.notify_trouble = on);
        }
    }

    /// Syncs with macOS's current notification permission without turning the switch on by itself.
    pub fn sync_notify(&mut self, permission: mac::NotificationPermission) {
        self.notify_permission = permission;
        if permission == mac::NotificationPermission::Denied && self.config.notify_trouble {
            self.edit(|c| c.notify_trouble = false);
        }
    }

    /// Brings one of the tabs on Aqua's overview to the front.
    pub fn show_tab(&mut self, page: Page) { self.tab = page; }

    pub fn go(&mut self, page: Page) {
        let was_network = self.page == Page::Network;
        self.page = page;
        self.back = None;
        self.day_back = None;
        self.by_memory = page == Page::Memory;
        if page != Page::Network {
            self.open_apps.clear();
        }
        if self.config.save_history.is_some() {
            if page == Page::Network {
                let period = self.connections_period.clamp(self.config.history_hours);
                self.connections_period = period;
                self.commands.send(Command::Connections(Some(period))).ok();
            } else if was_network {
                self.commands.send(Command::Connections(None)).ok();
            }
        }
        self.refresh_previews();
    }

    /// Picks the period for the Network page's Apps section and asks the server for it.
    pub fn set_connections_period(&mut self, period: Period) {
        let period = period.clamp(self.config.history_hours);
        if self.connections_period != period {
            self.connections_period = period;
            if self.page == Page::Network && self.config.save_history.is_some() {
                self.commands.send(Command::Connections(Some(period))).ok();
            }
        }
    }

    /// Opens or closes an app's servers in the Network page's Apps section.
    pub fn toggle_app(&mut self, name: impl Into<String>) {
        let name = name.into();
        if !self.open_apps.remove(&name) {
            self.open_apps.insert(name);
        }
    }

    /// Opens the page at `at` in the window's list, if there is one.
    pub fn go_to(&mut self, at: usize) {
        if let Some(&page) = window::pages(self).get(at) {
            self.go(page);
        }
    }

    /// Mac OS 8's WindowShade: up to the title bar, or back down.
    pub fn roll_up(&mut self, tx: &mut Tx) {
        let title_bar = platinum::TITLE + 2.0;
        match self.rolled_up.take() {
            Some(size) => {
                tx.set_window_size_limits(Some(window::MIN_SIZE), None);
                tx.resize_window_instant(size);
            }
            None => {
                let size = self.size.get();
                self.rolled_up = Some(size);
                tx.set_window_size_limits(Some((window::MIN_SIZE.0, title_bar)), None);
                tx.resize_window_instant((size.0, title_bar));
            }
        }
    }

    /// Changes the config here at once, then hands it to the monitor to save and apply.
    fn edit(&mut self, change: impl FnOnce(&mut Config)) {
        change(&mut self.config);
        self.refresh_previews();
        self.commands.send(Command::Configure(self.config.clone())).ok();
    }

    fn set_theme(&mut self, theme: Theme, tx: &mut Tx) {
        self.edit(|config| config.theme = theme);
        tx.set_color_scheme(theme.scheme());
        mac::square_window(theme.framed());
    }

    /// Draws what the settings page shows with the real menu bar renderer.
    fn refresh_previews(&mut self) {
        let Some(frame) = self.frame.clone().filter(|_| self.page == Page::MenuBar) else { return };
        self.picked = self.picked.min(self.config.items.len().saturating_sub(1));
        // A preview shows its item even when it is quiet.
        let draw = |metric: Metric, look: Look| {
            let one = Config { items: vec![Item { metric, look, quiet: false }], ..self.config.clone() };
            Preview::new(&strip::render(&one, &frame))
        };
        self.items = self.config.items.iter().map(|i| draw(i.metric, i.look)).collect();
        let picked = self.config.items.get(self.picked);
        self.looks = picked.map_or_else(Vec::new, |i| i.metric.looks().iter().map(|&l| (l, draw(i.metric, l))).collect());
    }
}
