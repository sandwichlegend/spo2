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
mod servers;
mod skin;
mod welcome;
pub mod window;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use rune::{Color, ColorScheme, Cx, Pixels, TextEdit, Tx};
use rune_kit::SortableState;

use crate::config::{Config, Item, Look, Metric, ServerConfig, Theme, default_server_label, valid_server_name};
use crate::connections::Period;
use crate::engine::Snapshot;
use crate::fleet::FleetSnapshot;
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
    Servers,
    MenuBar,
    General,
}

impl Page {
    pub const ALL: [Page; 12] = [
        Page::Overview, Page::Cpu, Page::Gpu, Page::Memory, Page::Sensors, Page::Network, Page::Disk, Page::Battery,
        Page::Recorder, Page::Servers, Page::MenuBar, Page::General,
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
            Page::Servers => "Servers",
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
            Page::Servers => "server.rack",
            Page::MenuBar => "menubar.rectangle",
            Page::General => "gearshape",
        }
    }

    /// Whether this Mac has what the page is about.
    fn present(self, s: &Snapshot) -> bool { self != Page::Battery || Metric::Battery.present(s) }
}

/// A strip rendered for the Menu Bar settings page, preserving colored markers when present.
struct Preview {
    strip: Strip,
    mono: Pixels,
    size: (f32, f32),
}

impl Preview {
    fn new(strip: Strip) -> Self {
        let (w, h) = strip.pixels();
        let size = strip.points();
        let mono = Pixels::from_rgba(w, h, strip.rgba([255; 3]));
        Self { strip, mono, size }
    }

    fn pixels_for(&self, ink: Color) -> (Pixels, Option<Color>) {
        if !self.strip.has_color {
            return (self.mono.clone(), Some(ink));
        }
        let [r, g, b, _] = ink.premul_srgb(1.0);
        let rgb = [(r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8];
        let (w, h) = self.strip.pixels();
        (Pixels::from_rgba(w, h, self.strip.rgba(rgb)), None)
    }
}

pub struct Ui {
    pub frame: Option<Arc<Frame>>,
    pub fleet: Arc<FleetSnapshot>,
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
    /// Which server newly added menu bar items read from (`None` = this Mac).
    add_target: Option<String>,
    /// Up to two runs set side by side, by number. Empty means the newest two.
    compared: Vec<u32>,
    /// Each menu bar component in its look (with marker on group leaders), row previews, and look swatches.
    bar_previews: Vec<Preview>,
    items: Vec<Preview>,
    looks: Vec<(Look, Preview)>,
    /// Draft text for adding a server on the Servers page.
    pub server_draft: TextEdit,
    pub server_error: Option<String>,
    pub label_edits: HashMap<String, TextEdit>,
    pub linux_history_opt: HashMap<String, bool>,
    /// How far each of Aqua's scroll bars is down, how far it can go, and how much is in view.
    scrolls: HashMap<&'static str, [f32; 3]>,
    /// The tab in front on Aqua's overview, and whether the window's toolbar is put away.
    tab: Page,
    side_hidden: bool,
    /// How far back the Network page's Apps section looks, and which apps are opened.
    pub connections_period: Period,
    pub open_apps: HashSet<String>,
    pub open_window: fn(Page),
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
        let mut ui = Self {
            frame: None,
            fleet: Arc::default(),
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
            add_target: None,
            compared: Vec::new(),
            bar_previews: Vec::new(),
            items: Vec::new(),
            looks: Vec::new(),
            server_draft: TextEdit::new(""),
            server_error: None,
            label_edits: HashMap::new(),
            linux_history_opt: HashMap::new(),
            scrolls: HashMap::new(),
            tab: Page::Cpu,
            side_hidden: false,
            connections_period: Period::default(),
            open_apps: HashSet::new(),
            open_window,
        };
        ui.sync_label_edits();
        ui
    }

    pub fn receive(&mut self, frame: Arc<Frame>) {
        self.frame = Some(frame);
        self.refresh_previews();
    }

    pub fn receive_fleet(&mut self, fleet: Arc<FleetSnapshot>) {
        self.fleet = fleet;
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
        // A label field nobody has typed in follows its label.
        self.label_edits.retain(|name, edit| self.config.server(name).is_none_or(|s| edit.text != s.marker.label));
        self.config = config;
        if let Some(target) = &self.add_target
            && self.config.server(target).is_none()
        {
            self.add_target = None;
        }
        self.sync_label_edits();
        self.refresh_previews();
    }

    fn sync_label_edits(&mut self) {
        let names: HashSet<String> = self.config.servers.iter().map(|s| s.name.clone()).collect();
        self.label_edits.retain(|k, _| names.contains(k));
        for s in &self.config.servers {
            self.label_edits.entry(s.name.clone()).or_insert_with(|| TextEdit::new(&s.marker.label));
        }
    }

    pub fn add_server_from_draft(&mut self) {
        let target = self.server_draft.text.trim().to_owned();
        if self.add_server(&target) {
            self.server_draft.clear();
        }
    }

    pub fn add_server(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if !valid_server_name(trimmed) {
            self.server_error = Some("Enter an SSH alias or user@address without spaces or a leading '-'.".to_owned());
            return false;
        }
        if self.config.server(trimmed).is_some() {
            self.server_error = Some(format!("{trimmed} is already in your servers."));
            return false;
        }
        self.server_error = None;
        let entry = ServerConfig::new(trimmed);
        self.label_edits.insert(entry.name.clone(), TextEdit::new(&entry.marker.label));
        self.edit(|c| c.servers.push(entry));
        self.commands.send(Command::TestServer(trimmed.to_owned())).ok();
        true
    }

    pub fn remove_server(&mut self, name: &str) {
        self.label_edits.remove(name);
        self.linux_history_opt.remove(name);
        if self.add_target.as_deref() == Some(name) {
            self.add_target = None;
        }
        self.edit(|c| {
            c.remove_server(name);
        });
    }

    pub fn test_server(&self, name: &str) {
        self.commands.send(Command::TestServer(name.to_owned())).ok();
    }

    pub fn trust_server(&self, name: &str) {
        self.commands.send(Command::TrustServer(name.to_owned())).ok();
    }

    pub fn install_server(&self, name: &str) {
        let enable_history = self.linux_history_opt.get(name).copied().unwrap_or(false);
        self.commands.send(Command::InstallServer { name: name.to_owned(), enable_history }).ok();
    }

    pub fn commit_marker_label(&mut self, name: &str) {
        let next = self
            .label_edits
            .get(name)
            .map(|e| e.text.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| default_server_label(name));
        self.label_edits.insert(name.to_owned(), TextEdit::new(&next));
        self.edit(|c| {
            if let Some(s) = c.server_mut(name) {
                s.marker.label = next;
            }
        });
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
        if page == Page::Servers {
            self.sync_label_edits();
            self.commands.send(Command::RefreshSuggestions).ok();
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
        let before = self.config.clone();
        change(&mut self.config);
        self.sync_label_edits();
        self.refresh_previews();
        self.commands.send(Command::Configure { before, after: self.config.clone() }).ok();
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
        let draw = |item: &Item, look: Look, show_marker: bool| {
            let preview_item = Item { look, quiet: false, ..item.clone() };
            Preview::new(strip::render_item_preview(&self.config, &preview_item, &frame, &self.fleet, show_marker))
        };
        let leaders: HashSet<usize> =
            strip::group_items(&self.config, self.config.items.iter().enumerate()).iter().map(|g| g[0]).collect();
        self.bar_previews = self
            .config
            .items
            .iter()
            .enumerate()
            .map(|(idx, i)| draw(i, i.look, leaders.contains(&idx)))
            .collect();
        self.items = self.config.items.iter().map(|i| draw(i, i.look, false)).collect();
        let picked = self.config.items.get(self.picked);
        self.looks = picked.map_or_else(Vec::new, |i| {
            i.metric.looks().iter().map(|&l| (l, draw(i, l, false))).collect()
        });
    }
}
