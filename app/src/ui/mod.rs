//! What the popover and the window share: their state, theme and building blocks.

pub mod panel;
mod parts;
mod sections;
mod skin;
pub mod window;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::Sender;

use rune::Pixels;
use rune_kit::SortableState;

use crate::config::{Config, Item, Look, Metric, Theme};
use crate::engine::Snapshot;
use crate::frame::Frame;
use crate::monitor::Command;
use crate::strip::{self, Strip};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    MenuBar,
    General,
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
    order: SortableState,
    whole: Option<Preview>,
    looks: HashMap<(Metric, Look), Preview>,
    pub open_window: fn(Page),
}

impl Preview {
    fn new(strip: &Strip) -> Self {
        let (w, h) = strip.pixels();
        // White, so the theme can tint it.
        Self { pixels: Pixels::from_rgba(w, h, strip.rgba([255; 3])), size: strip.points() }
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
            commands,
            back: None,
            order: SortableState::new(),
            whole: None,
            looks: HashMap::new(),
            open_window,
        }
    }

    pub fn receive(&mut self, frame: Arc<Frame>) {
        self.frame = Some(frame);
        self.refresh_previews();
    }

    /// The sample on show: the latest, or the one the pointer has gone back to.
    fn shown(&self) -> Option<&Snapshot> { Some(self.frame.as_ref()?.back(self.back.unwrap_or(0))) }

    fn measuring(&self) -> bool { self.frame.as_ref().is_some_and(|f| f.record.run.is_some()) }

    fn measure(&self, on: bool) { self.commands.send(Command::Measure(on)).ok(); }

    pub fn configure(&mut self, config: Config) {
        self.config = config;
        self.refresh_previews();
    }

    pub fn go(&mut self, page: Page) {
        self.page = page;
        self.refresh_previews();
    }

    /// Changes the config here at once, then hands it to the monitor to save and apply.
    fn edit(&mut self, change: impl FnOnce(&mut Config)) {
        change(&mut self.config);
        self.refresh_previews();
        self.commands.send(Command::Configure(self.config.clone())).ok();
    }

    /// Draws every look the settings page offers with the real menu bar renderer.
    fn refresh_previews(&mut self) {
        let Some(frame) = self.frame.clone().filter(|_| self.page == Page::MenuBar) else { return };
        // The preview shows every item, the quiet ones too.
        let mut loud = self.config.clone();
        loud.items.iter_mut().for_each(|i| i.quiet = false);
        self.whole = Some(Preview::new(&strip::render(&loud, &frame)));
        self.looks.clear();
        for metric in self.config.items.iter().map(|i| i.metric) {
            for &look in metric.looks() {
                self.looks.entry((metric, look)).or_insert_with(|| {
                    let one = Config { items: vec![Item { metric, look, quiet: false }], ..self.config.clone() };
                    Preview::new(&strip::render(&one, &frame))
                });
            }
        }
    }

    fn mono(&self) -> bool { self.config.theme == Theme::Mono }
}
