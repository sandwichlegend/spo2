//! What the popover and the window share: their state, theme and building blocks.

mod charts;
mod general;
mod menu_bar;
pub mod panel;
mod parts;
mod recorder;
mod sections;
mod skin;
mod welcome;
pub mod window;

use std::sync::Arc;
use std::sync::mpsc::Sender;

use rune::{ColorScheme, Cx, Pixels, Tx};
use rune_kit::SortableState;

use crate::config::{Config, Item, Look, Metric, Theme};
use crate::engine::Snapshot;
use crate::frame::Frame;
use crate::monitor::Command;
use crate::recorder::Run;
use crate::strip::{self, Strip};
use skin::Skin;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    Recorder,
    MenuBar,
    General,
}

impl Page {
    const ALL: [(Page, &'static str); 4] = [
        (Page::Overview, "Overview"),
        (Page::Recorder, "Recorder"),
        (Page::MenuBar, "Menu bar"),
        (Page::General, "General"),
    ];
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
    commands: Sender<Command>,
    /// How many samples back the pointer is, while it is on a graph.
    back: Option<usize>,
    /// What the day's graph plots, and how many of its points back the pointer is while it is on it.
    day_shows: Metric,
    day_back: Option<usize>,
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
    pub open_window: fn(Page),
}

impl Preview {
    fn new(strip: &Strip) -> Self {
        let (w, h) = strip.pixels();
        // White, so the theme can tint it.
        Self { pixels: Pixels::from_rgba(w, h, strip.rgba([255; 3])), size: strip.points() }
    }
}

impl Theme {
    /// Classic is always light and Terminal always dark, so the window's own frame should be too.
    pub fn scheme(self) -> ColorScheme {
        match self {
            Theme::Native | Theme::Glass => ColorScheme::System,
            Theme::Classic => ColorScheme::Light,
            Theme::Mono => ColorScheme::Dark,
        }
    }

    /// Glass shows the desktop through the window's toolbar, which only a see-through window can do.
    pub fn transparent(self) -> bool { self == Theme::Glass }
}

impl Ui {
    pub fn new(config: Config, commands: Sender<Command>, open_window: fn(Page)) -> Self {
        Self {
            frame: None,
            config,
            page: Page::Overview,
            login: rune::LoginItemStatus::Disabled,
            login_failed: false,
            commands,
            back: None,
            day_shows: Metric::Cpu,
            day_back: None,
            save_choice: true,
            order: SortableState::new(),
            picked: 0,
            compared: Vec::new(),
            items: Vec::new(),
            looks: Vec::new(),
            open_window,
        }
    }

    pub fn receive(&mut self, frame: Arc<Frame>) {
        self.frame = Some(frame);
        self.refresh_previews();
    }

    fn skin(&self, cx: &Cx<Ui>) -> Skin { Skin::new(self.config.theme, cx.system_dark(), cx.accent()) }

    /// The sample on show: the latest, or the one the pointer has gone back to.
    fn shown(&self) -> Option<&Snapshot> { Some(self.frame.as_ref()?.back(self.back.unwrap_or(0))) }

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
        self.config = config;
        self.refresh_previews();
    }

    pub fn go(&mut self, page: Page) {
        self.page = page;
        self.back = None;
        self.day_back = None;
        self.refresh_previews();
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
        tx.set_window_transparent(theme.transparent());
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
