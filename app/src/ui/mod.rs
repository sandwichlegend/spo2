//! What the popover and the window share: their state, theme and building blocks.

mod aqua;
mod aqua_lcd;
mod aqua_pages;
mod charts;
mod general;
mod icons;
pub mod instrument;
mod memory;
mod menu;
mod menu_bar;
pub mod panel;
mod pages;
#[cfg(any(test, feature = "snapshots", target_os = "ios"))]
pub mod phone;
mod parts;
mod platinum;
mod platinum_pages;
mod readout;
mod recorder;
mod servers;
mod skin;
mod welcome;
pub mod window;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use rune::{ColorScheme, Cx, Pixels, TextEdit, Tx};
use rune_kit::SortableState;

use crate::config::{Config, Item, Look, MarkerShow, MemoryGraph, Metric, Theme};
use crate::connections::Period;
use crate::engine::{Snapshot, known};
use crate::fleet::{FleetSnapshot, ServerState};
use crate::ssh::{Hello, Trouble};
use crate::frame::{Frame, Series};
use crate::mac;
use crate::monitor::{Command, Surface};
use crate::server_list::{ServerEntry, check_name};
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
    /// In the order they are listed, and that Classic's icons are stored in.
    pub const ALL: [Page; 12] = [
        Page::Overview, Page::Cpu, Page::Gpu, Page::Memory, Page::Sensors, Page::Network, Page::Disk, Page::Battery,
        Page::Recorder, Page::Servers, Page::MenuBar, Page::General,
    ];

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

/// The channels shown on the display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Channel {
    #[default]
    Cpu,
    Memory,
    /// Stands in for `Memory` where the user chose so.
    Pressure,
    Gpu,
    Heat,
}

/// A strip rendered for the settings page, with its size in points.
struct Preview {
    pixels: Pixels,
    size: (f32, f32),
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
    surface: Surface,
    /// The server on show in this surface. `None` is this Mac.
    pub viewed: Option<String>,
    /// The enlarged channel on the display.
    pub lead: Channel,
    /// A past sample held on screen (by clicking the graph or reviewing an incident).
    pub held: Option<Arc<Snapshot>>,
    /// How many samples back the pointer is, while it is on a graph.
    back: Option<usize>,
    /// How many points back the pointer is, while it is on a graph of the saved history.
    day_back: Option<usize>,
    /// Whether the busiest processes are those that use the most memory, not CPU.
    by_memory: bool,
    /// Alternate face of the Instrument Memory page (A graph, B processes only, C list).
    pub(crate) memory_alt: bool,
    /// The window's size, and what it was before it was rolled up to its title bar.
    size: Cell<(f32, f32)>,
    rolled_up: Option<(f32, f32)>,
    /// How many of the screen's points one of ours takes on a phone, where the popover's small type is too small.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub zoom: f32,
    /// The server that a second press on the phone removes.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    removing: Option<String>,
    /// The menu that is let down on the phone.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub let_down: Option<phone::Down>,
    /// The last readings of each server on the phone, also once it is gone.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    last: HashMap<String, Arc<Frame>>,
    /// Why each server that is away from the phone is, also while it is tried again.
    gone: HashMap<String, Trouble>,
    /// The server in the iPhone's Live Activity.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub followed: std::collections::BTreeSet<String>,
    /// Why iOS just refused one, as the user can turn them off.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub follow_refused: Option<&'static str>,
    /// The theme whose icon the app has on the Home Screen.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub icon: Theme,
    /// Why alerts from a server don't work, by its name.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub alert_troubles: std::collections::BTreeMap<String, AlertTrouble>,
    /// When the user put this server on the Lock Screen, to tell them for a moment what to expect.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    follow_told: Option<std::time::Instant>,
    /// How far a finger has pulled the screen sideways, and which way it left.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pulled: f32,
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    slid: f32,
    /// Whether the steps to pair are those for Linux.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pair_linux: bool,
    /// The answer about saving history, until the welcome page is done with.
    save_choice: bool,
    order: SortableState,
    /// The menu bar component whose looks are on offer, by position.
    picked: usize,
    /// The server that new components read from. `None` is this Mac.
    add_target: Option<String>,
    /// Up to two runs set side by side, by number. Empty means the newest two.
    compared: Vec<u32>,
    /// Each menu bar component in its look, and every look of the picked one.
    items: Vec<Preview>,
    looks: Vec<(Look, Preview)>,
    /// The whole menu bar: each component by position, and whether it leads a group behind its marker.
    bar: Vec<(usize, bool, Preview)>,
    server_draft: TextEdit,
    server_error: Option<String>,
    /// When the pairing code that was last copied expires, which tells it from others.
    copied: Option<u64>,
    /// What the user has typed over the labels of servers.
    label_edits: HashMap<String, TextEdit>,
    /// The servers where installing `spo2` also turns history on.
    with_history: HashSet<String>,
    /// How far each of Aqua's scroll bars is down, how far it can go, and how much is in view.
    scrolls: HashMap<&'static str, [f32; 3]>,
    /// How far back the Network page's Apps section looks, and which apps are opened.
    pub connections_period: Period,
    pub open_apps: HashSet<String>,
    pub open_window: fn(Page, Option<String>),
    /// The menu an old theme has let down.
    pub menu: Option<menu::Menu>,
    /// The graph under the pointer.
    pointed: Option<&'static [crate::frame::Series]>,
}

/// Why alerts from a server don't work, and whether that is more than a moment's wait.
#[cfg(any(test, feature = "snapshots", target_os = "ios"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlertTrouble {
    pub words: &'static str,
    pub bad: bool,
}

impl Preview {
    fn new(strip: Strip) -> Self {
        let (w, h) = strip.pixels();
        // White, so the theme can tint it.
        let pixels = Pixels::from_rgba(w, h, strip.rgba([255; 3]));
        Self { pixels, size: strip.points() }
    }
}

impl Theme {
    /// How macOS should draw what it draws in the window. The old themes are always light, and white text
    /// needs dark glass behind it.
    pub fn scheme(self) -> ColorScheme {
        match self {
            Theme::Instrument => ColorScheme::System,
            Theme::Aqua | Theme::Classic => ColorScheme::Light,
        }
    }
}

impl Ui {
    pub fn new(config: Config, commands: Sender<Command>, open_window: fn(Page, Option<String>)) -> Self {
        Self {
            frame: None,
            fleet: Arc::default(),
            config,
            page: Page::Overview,
            login: rune::LoginItemStatus::Disabled,
            login_failed: false,
            notify_permission: mac::NotificationPermission::Unknown,
            request_notifications: || {},
            commands,
            surface: Surface::Window,
            viewed: None,
            lead: Channel::Cpu,
            held: None,
            back: None,
            day_back: None,
            by_memory: false,
            memory_alt: false,
            size: Cell::new(window::SIZE),
            rolled_up: None,
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            zoom: 1.0,
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            removing: None,
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            let_down: None,
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            last: HashMap::new(),
            gone: HashMap::new(),
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            followed: std::collections::BTreeSet::new(),
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            follow_refused: None,
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            icon: Theme::Instrument,
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            alert_troubles: std::collections::BTreeMap::new(),
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            follow_told: None,
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            pulled: 0.0,
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            slid: 0.0,
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            pair_linux: false,
            save_choice: true,
            order: SortableState::new(),
            picked: 0,
            add_target: None,
            compared: Vec::new(),
            items: Vec::new(),
            looks: Vec::new(),
            bar: Vec::new(),
            server_draft: TextEdit::new(""),
            server_error: None,
            copied: None,
            label_edits: HashMap::new(),
            with_history: HashSet::new(),
            scrolls: HashMap::new(),
            connections_period: Period::default(),
            open_apps: HashSet::new(),
            open_window,
            menu: None,
            pointed: None,
        }
    }

    pub fn for_surface(mut self, surface: Surface) -> Self {
        self.surface = surface;
        self
    }

    /// Whether it is worked with a finger.
    fn touch(&self) -> bool { self.surface == Surface::Phone }

    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub fn tell(&self, command: Command) { self.commands.send(command).ok(); }

    pub fn receive(&mut self, frame: Arc<Frame>) {
        self.frame = Some(frame);
        self.prune_held();
        self.refresh_previews();
    }

    pub fn receive_fleet(&mut self, fleet: Arc<FleetSnapshot>) {
        // Its first readings tell what a server has.
        let arrives = self.viewed.is_some() && self.source().is_none();
        self.fleet = fleet;
        #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
        if self.touch() {
            self.last.extend(self.fleet.servers.iter().filter_map(|(name, server)| Some((name.clone(), server.frame.clone()?))));
            self.last.retain(|name, _| self.fleet.servers.contains_key(name));
            for (name, server) in &self.fleet.servers {
                match &server.state {
                    ServerState::Down(trouble) => _ = self.gone.insert(name.clone(), trouble.clone()),
                    // While it tries again, the page stays as it is.
                    ServerState::Connecting => {}
                    _ => _ = self.gone.remove(name),
                }
            }
        }
        if arrives {
            self.leave_missing_page();
        }
        self.prune_held();
        self.refresh_previews();
    }

    fn skin(&self, cx: &Cx<Ui>) -> Skin { Skin::new(self.config.theme, cx.system_dark(), cx.accent()) }

    /// The frame of the computer currently on show: the viewed server while online, or this Mac. The phone also has
    /// the last one of a server that is gone, which it dims.
    pub fn source(&self) -> Option<&Arc<Frame>> {
        match &self.viewed {
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            Some(name) if self.touch() => self.last.get(name),
            Some(name) => self.fleet.servers.get(name).filter(|s| s.state == ServerState::Online)?.frame.as_ref(),
            None => self.frame.as_ref(),
        }
    }

    /// What the server on show said about itself.
    fn hello(&self) -> Option<&Hello> { Some(&self.fleet.servers.get(self.viewed.as_ref()?)?.hello) }

    pub fn interval_secs(&self) -> u32 { self.hello().and_then(|h| h.interval_secs).unwrap_or(self.config.interval_secs) }

    pub fn history_hours(&self) -> u32 { self.hello().and_then(|h| h.history_hours).unwrap_or(self.config.history_hours) }

    /// Whether the computer on show has more to tell than its latest readings.
    pub fn has_history(&self) -> bool { self.hello().is_none_or(|h| h.history == Some(true)) }

    /// Switches which computer is on show (`None` is this Mac).
    pub fn view(&mut self, server: Option<String>) {
        let server = server.filter(|name| self.config.server(name).is_some());
        if self.viewed != server {
            self.viewed = server;
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            {
                (self.follow_told, self.follow_refused) = (None, None);
                self.slid = 0.0;
            }
            self.back = None;
            self.held = None;
            self.day_back = None;
            self.open_apps.clear();
            self.commands.send(Command::View { surface: self.surface, server: self.viewed.clone() }).ok();
            self.leave_missing_page();
        }
    }

    /// Goes to the overview if the computer on show has no such page.
    fn leave_missing_page(&mut self) {
        let missing = self.source().is_some_and(|f| match self.page {
            Page::Gpu => known(f.now().gpu_usage).is_none(),
            page => !page.present(f.now()),
        });
        if missing {
            self.go(Page::Overview);
        }
    }

    /// Releases a held moment once it falls off the end of the source frame.
    fn prune_held(&mut self) {
        if let Some(held) = &self.held
            && self.source().and_then(|f| f.position(held)).is_none()
        {
            self.held = None;
        }
    }

    /// How many samples back from newest the reading on show is: pointer hover, else held sample.
    pub fn back_pos(&self) -> Option<usize> {
        if let Some(back) = self.back {
            return Some(back);
        }
        let held = self.held.as_ref()?;
        self.source()?.position(held)
    }

    /// Holds the sample `back` samples ago in the source frame. `None` returns to live.
    pub fn hold(&mut self, back: Option<usize>) {
        self.held = back.and_then(|b| Some(self.source()?.back_arc(b)));
    }

    /// Sets which channel leads the display and syncs process sorting.
    pub fn set_lead(&mut self, channel: Channel) {
        self.lead = if channel == Channel::Pressure { Channel::Memory } else { channel };
        self.by_memory = self.lead == Channel::Memory;
        if self.touch() {
            self.page = channel.page();
        }
    }

    /// Opens `page` in the desktop window, carrying the viewed computer along. A phone has no other window.
    pub fn open_in_window(&mut self, page: Page) {
        if self.touch() { self.page = page } else { (self.open_window)(page, self.viewed.clone()) }
    }

    /// The sample on show: the latest, or the one pointed at or held.
    fn shown(&self) -> Option<&Snapshot> { Some(self.source()?.back(self.back_pos().unwrap_or(0))) }

    /// Goes back `back` samples, as pointing at a graph does. `None` returns to live (or held).
    pub fn rewind(&mut self, back: Option<usize>) {
        let oldest = self.source().map_or(0, |f| f.samples() - 1);
        self.back = back.map(|b| b.min(oldest));
    }

    /// Points at a graph of `series`, or leaves it. The graph the pointer went to hears of it first.
    fn point(&mut self, series: &'static [Series], back: Option<usize>) {
        if back.is_some() {
            self.pointed = Some(series);
        } else if self.pointed != Some(series) {
            return;
        }
        self.rewind(back);
    }

    pub fn rewind_day(&mut self, back: Option<usize>) { self.day_back = back; }

    /// How long ago the sample on show was taken, when it isn't the latest.
    fn ago_secs(&self) -> Option<u32> {
        self.back_pos().filter(|&b| b > 0).map(|b| b as u32 * self.interval_secs())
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
        self.label_edits.retain(|name, edit| self.config.server(name).is_some_and(|s| edit.text != s.marker.label));
        if config.memory_view != self.config.memory_view {
            self.memory_alt = false;
        }
        self.config = config;
        self.menu = None;
        self.forget_servers();
        self.refresh_previews();
    }

    /// Drops what is kept for servers that are gone.
    fn forget_servers(&mut self) {
        let stays = |name: &String| self.config.server(name).is_some();
        self.label_edits.retain(|name, _| stays(name));
        self.with_history.retain(stays);
        self.add_target = self.add_target.take().filter(stays);
        if self.viewed.as_ref().is_some_and(|name| !stays(name)) {
            self.view(None);
        }
    }

    fn add_server(&mut self, name: &str) {
        self.server_error = if check_name(name).is_err() {
            Some("Enter an SSH alias or user@address without spaces or a leading '-'.".to_owned())
        } else {
            self.config.server(name).map(|_| format!("{name} is already in your servers."))
        };
        if self.server_error.is_none() && name.starts_with("spo2-pair/") {
            self.commands.send(Command::PairServer(name.to_owned())).ok();
        } else if self.server_error.is_none() {
            self.edit(|c| c.servers.push(ServerEntry::new(name)));
            self.commands.send(Command::TestServer(name.to_owned())).ok();
        }
    }

    fn add_drafted_server(&mut self) {
        let name = self.server_draft.text.trim().to_owned();
        self.add_server(&name);
        if self.server_error.is_none() {
            self.server_draft.clear();
        }
    }

    fn remove_server(&mut self, name: &str) {
        self.edit(|c| {
            c.servers.retain(|s| s.name != name);
            c.items.retain(|i| i.server.as_deref() != Some(name));
        });
    }

    fn edit_server(&mut self, name: &str, change: impl FnOnce(&mut ServerEntry)) {
        self.edit(|c| {
            if let Some(server) = c.server_mut(name) {
                change(server);
            }
        });
    }

    fn save_label(&mut self, name: &str) {
        if let Some(edit) = self.label_edits.remove(name) {
            self.edit_server(name, |s| {
                s.marker.label = edit.text.clone();
                *s = s.clone().repaired();
            });
        }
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

    /// Whether a text field currently has focus.
    pub fn typing(&self) -> bool {
        self.server_draft.focused || self.label_edits.values().any(|e| e.focused)
    }

    pub fn go(&mut self, page: Page) {
        let was_network = self.page == Page::Network;
        #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
        {
            self.slid = 0.0;
        }
        self.page = page;
        self.menu = None;
        self.back = None;
        self.day_back = None;
        self.memory_alt = false;
        self.by_memory = match page {
            Page::Overview => self.lead == Channel::Memory,
            Page::Memory => true,
            _ => false,
        };
        if page != Page::Network {
            self.open_apps.clear();
        }
        if page == Page::Servers {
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
        mac::roll_up_window(self.rolled_up.is_some());
    }

    /// Changes the config here at once, then hands it to the monitor to save and apply.
    fn edit(&mut self, change: impl FnOnce(&mut Config)) {
        let before = self.config.clone();
        change(&mut self.config);
        if self.config.memory_view != before.memory_view {
            self.memory_alt = false;
        }
        self.forget_servers();
        self.refresh_previews();
        self.commands.send(Command::Configure { before, after: self.config.clone() }).ok();
    }

    fn set_theme(&mut self, theme: Theme) {
        self.edit(|config| config.theme = theme);
        mac::square_window(theme.framed());
    }

    pub(crate) fn set_memory_graph(&mut self, graph: MemoryGraph) {
        if self.config.memory_graph != graph {
            self.edit(|config| config.memory_graph = graph);
        }
    }

    /// Draws what the settings page shows with the real menu bar renderer.
    fn refresh_previews(&mut self) {
        let Some(frame) = self.frame.clone().filter(|_| self.page == Page::MenuBar) else { return };
        self.picked = self.picked.min(self.config.items.len().saturating_sub(1));
        // A preview shows its item even when it is quiet, and leaves the pill to the page.
        let draw = |item: &Item, look: Look, marker: MarkerShow| {
            Preview::new(strip::render_item(&self.config, &Item { look, marker, ..item.clone() }, &frame, &self.fleet))
        };
        let (items, bare) = (&self.config.items, MarkerShow::default());
        self.bar.clear();
        for group in strip::group_items(&self.config, items.iter().enumerate()) {
            let marker = MarkerShow { color: false, ..strip::lead(group.iter().map(|&at| &items[at])) };
            for at in group.iter().copied() {
                let leads = at == group[0];
                self.bar.push((at, leads, draw(&items[at], items[at].look, if leads { marker } else { bare })));
            }
        }
        self.items = items.iter().map(|i| draw(i, i.look, bare)).collect();
        let picked = items.get(self.picked);
        self.looks = picked.map_or_else(Vec::new, |i| i.metric.looks().iter().map(|&l| (l, draw(i, l, bare))).collect());
    }
}
