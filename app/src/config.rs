//! What the user chose: the menu bar's components, the theme, the pace, and added servers.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};

use crate::server_list::{MarkerColor, MarkerIcon, ServerEntry, check_name, lock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Cpu,
    Gpu,
    Memory,
    Pressure,
    Clock,
    Temperature,
    Power,
    Fan,
    Network,
    Disk,
    Battery,
}

/// How a component looks in the menu bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    Value,
    Labelled,
    /// Two short lines: a caption over the value, or up over down.
    Stacked,
    Bar,
    /// A bar that fills upwards.
    Column,
    Ring,
    RingValue,
    /// A dial open at the bottom.
    Gauge,
    Pie,
    /// A disc that grows.
    Disc,
    Graph,
    GraphValue,
    /// History as separate bars.
    Bars,
    Cores,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    // Saved as "native" because older versions set the config file aside on an unknown theme.
    #[serde(rename = "native", alias = "instrument", alias = "bondi", alias = "glass", alias = "mono")]
    Instrument,
    Aqua,
    Classic,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Instrument, Theme::Aqua, Theme::Classic];

    pub fn name(self) -> &'static str {
        match self {
            Theme::Instrument => "Instrument",
            Theme::Aqua => "Aqua",
            Theme::Classic => "Classic",
        }
    }

    /// The name of its app icon in `design`, which the iPhone app can have on the Home Screen, and of a picture of that.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub fn icon(self) -> [&'static str; 2] {
        match self {
            Theme::Instrument => ["SpO2", "Default.png"],
            Theme::Aqua => ["SpO2-Aqua", "Aqua.png"],
            Theme::Classic => ["SpO2-Classic", "Classic.png"],
        }
    }

    /// Whether it draws its own window frame, as the two old ones do.
    pub fn framed(self) -> bool { matches!(self, Theme::Aqua | Theme::Classic) }
}

/// Which view the Memory page draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryView {
    DisplayMap,
    ColorBlocks,
    #[default]
    ProcessTiles,
}

impl MemoryView {
    pub const ALL: [MemoryView; 3] = [MemoryView::DisplayMap, MemoryView::ColorBlocks, MemoryView::ProcessTiles];

    pub fn name(self) -> &'static str {
        match self {
            MemoryView::DisplayMap => "Display map",
            MemoryView::ColorBlocks => "Color blocks",
            MemoryView::ProcessTiles => "Process tiles",
        }
    }
}

/// Which reading of memory is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryGraph {
    #[default]
    Pressure,
    Memory,
}

impl MarkerIcon {
    pub fn name(self) -> &'static str {
        match self {
            MarkerIcon::Server => "Server",
            MarkerIcon::Desktop => "Desktop",
            MarkerIcon::Laptop => "Laptop",
            MarkerIcon::Terminal => "Terminal",
            MarkerIcon::Cpu => "Chip",
            MarkerIcon::Cloud => "Cloud",
            MarkerIcon::Globe => "Globe",
            MarkerIcon::Drive => "Drive",
        }
    }

    /// The SVG that draws it.
    pub fn glyph(self) -> &'static str {
        match self {
            MarkerIcon::Server => include_str!("../assets/lunicons/server.svg"),
            MarkerIcon::Desktop => include_str!("../assets/lunicons/monitor.svg"),
            MarkerIcon::Laptop => include_str!("../assets/lunicons/laptop-code.svg"),
            MarkerIcon::Terminal => include_str!("../assets/lunicons/terminal.svg"),
            MarkerIcon::Cpu => include_str!("../assets/lunicons/cpu.svg"),
            MarkerIcon::Cloud => include_str!("../assets/lunicons/cloud.svg"),
            MarkerIcon::Globe => include_str!("../assets/lunicons/globe.svg"),
            MarkerIcon::Drive => include_str!("../assets/lunicons/hard-drive.svg"),
        }
    }
}

impl MarkerColor {
    fn paint(self) -> (&'static str, u32) {
        match self {
            MarkerColor::Blue => ("Blue", 0x2e86ff),
            MarkerColor::Green => ("Green", 0x28b84a),
            MarkerColor::Orange => ("Orange", 0xf08524),
            MarkerColor::Red => ("Red", 0xe84545),
            MarkerColor::Purple => ("Purple", 0x9b5de5),
            MarkerColor::Teal => ("Teal", 0x18a8a8),
            MarkerColor::Yellow => ("Yellow", 0xdca510),
            MarkerColor::Pink => ("Pink", 0xe84d8a),
        }
    }

    pub fn name(self) -> &'static str { self.paint().0 }

    pub fn hex(self) -> u32 { self.paint().1 }

    pub fn rgb(self) -> [u8; 3] {
        let [_, r, g, b] = self.hex().to_be_bytes();
        [r, g, b]
    }

    /// What is written on a pill of this color: white, or black where white would be faint.
    pub fn ink(self) -> [u8; 3] {
        match self {
            MarkerColor::Blue | MarkerColor::Red | MarkerColor::Purple | MarkerColor::Pink => [255; 3],
            MarkerColor::Green | MarkerColor::Orange | MarkerColor::Teal | MarkerColor::Yellow => [0; 3],
        }
    }
}

/// What says which metric an item is, for looks that don't write it out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Naming {
    #[default]
    Icon,
    /// Three letters, one above another.
    Caption,
    Nothing,
}

impl Naming {
    pub const ALL: [Self; 3] = [Self::Icon, Self::Caption, Self::Nothing];

    pub fn name(self) -> &'static str {
        match self {
            Naming::Icon => "Icon",
            Naming::Caption => "Caption",
            Naming::Nothing => "Nothing",
        }
    }
}

/// Which parts of its server's marker an item shows. The color is a pill behind the item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct MarkerShow {
    pub icon: bool,
    pub label: bool,
    pub color: bool,
}

impl MarkerShow {
    pub const ALL: Self = Self { icon: true, label: true, color: true };

    pub fn is_none(&self) -> bool { *self == Self::default() }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Item {
    pub metric: Metric,
    pub look: Look,
    #[serde(default)]
    pub naming: Naming,
    /// Hidden until the metric needs attention.
    #[serde(default)]
    pub quiet: bool,
    /// The reading at which a quiet item shows itself, in the units of [`Metric::limits`]. `None` is the usual one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<u32>,
    /// The added server it reads from. `None` is this Mac.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(default, skip_serializing_if = "MarkerShow::is_none")]
    pub marker: MarkerShow,
}

impl Item {
    pub fn new(metric: Metric, look: Look, server: Option<String>) -> Self {
        let marker = if server.is_some() { MarkerShow::ALL } else { MarkerShow::default() };
        Self { metric, look, naming: Naming::default(), quiet: false, threshold: None, server, marker }
    }

    /// Whether its look leaves room for a [`Naming`], instead of writing out the metric itself.
    pub fn takes_naming(&self) -> bool {
        match self.look {
            Look::Labelled | Look::Bar => false,
            // These two show a pair of rates there, with no caption.
            Look::Stacked => matches!(self.metric, Metric::Network | Metric::Disk),
            _ => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub items: Vec<Item>,
    pub theme: Theme,
    pub memory_view: MemoryView,
    /// What the Memory page plots.
    pub memory_graph: MemoryGraph,
    /// What the popover and the overview show for memory.
    pub memory_glance: MemoryGraph,
    pub interval_secs: u32,
    /// Whether history is written to disk. `None` until the user has been asked, and then it isn't.
    #[serde(default)]
    pub save_history: Option<bool>,
    /// How far back the history goes.
    #[serde(default = "a_day")]
    pub history_hours: u32,
    /// Whether to post a macOS notification when an incident begins.
    #[serde(default)]
    pub notify_trouble: bool,
    /// What the iPhone's Live Activity shows.
    #[serde(default, skip_serializing_if = "Activity::is_usual")]
    pub activity: Activity,
    /// What the iPhone gets a notification of, by server.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub alerts: BTreeMap<String, Vec<Alert>>,
    /// Added SSH servers, shared with the `spo2` command line.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<ServerEntry>,
}

fn a_day() -> u32 { 24 }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Activity {
    /// The large reading, with the graph.
    pub main: Metric,
    /// The small ones under it.
    pub others: Vec<Metric>,
}

impl Default for Activity {
    fn default() -> Self { Self { main: Metric::Cpu, others: vec![Metric::Memory, Metric::Temperature, Metric::Power, Metric::Network] } }
}

impl Activity {
    /// What a graph from 0 to 100 can show.
    pub const MAINS: [Metric; 4] = [Metric::Cpu, Metric::Gpu, Metric::Memory, Metric::Temperature];
    /// More don't fit on a line.
    pub const MOST: usize = 4;

    fn is_usual(&self) -> bool { *self == Self::default() }

    /// All that can stand under the main one.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub fn choices(&self) -> impl Iterator<Item = Metric> { Metric::ALL.into_iter().filter(|&m| m != Metric::Clock && m != self.main) }

    /// Makes `metric` the main one. If it was a small one, the two change places.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub fn lead(&mut self, metric: Metric) {
        let old = std::mem::replace(&mut self.main, metric);
        self.others.iter_mut().filter(|m| **m == metric).for_each(|m| *m = old);
    }

    /// Puts `metric` in one of the small places, or empties it. One that was in another moves.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub fn put(&mut self, at: usize, metric: Option<Metric>) {
        let mut places: Vec<_> = self.others.iter().map(|&m| Some(m).filter(|m| Some(*m) != metric)).collect();
        places.resize(places.len().max(at + 1), None);
        places[at] = metric;
        self.others = places.into_iter().flatten().collect();
    }

    pub fn repair(&mut self) {
        if !Self::MAINS.contains(&self.main) {
            self.main = Metric::Cpu;
        }
        let mut seen = HashSet::new();
        self.others.retain(|&m| m != Metric::Clock && m != self.main && seen.insert(m));
        self.others.truncate(Self::MOST);
    }
}

/// A reading past its limit is worth a notification. The battery's limit is the least, the others' the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    pub metric: Metric,
    /// In the units of [`Metric::limits`].
    pub limit: u32,
}

pub const INTERVALS: [u32; 4] = [1, 2, 5, 10];
/// The lengths of history on offer. The file may ask for any up to [`LONGEST_HISTORY`].
pub const HISTORY_HOURS: [u32; 4] = [6, 24, 3 * 24, 7 * 24];
const LONGEST_HISTORY: u32 = 30 * 24;

impl Metric {
    pub const ALL: [Metric; 11] = [
        Metric::Cpu, Metric::Gpu, Metric::Memory, Metric::Pressure, Metric::Clock, Metric::Temperature,
        Metric::Power, Metric::Fan, Metric::Network, Metric::Disk, Metric::Battery,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Metric::Cpu => "CPU",
            Metric::Gpu => "GPU",
            Metric::Memory => "Memory",
            Metric::Pressure => "Memory pressure",
            Metric::Clock => "Clock",
            Metric::Temperature => "Temperature",
            Metric::Power => "Power",
            Metric::Fan => "Fan",
            Metric::Network => "Network",
            Metric::Disk => "Disk",
            Metric::Battery => "Battery",
        }
    }

    /// The caption used where space is short.
    pub fn short(self) -> &'static str {
        match self {
            Metric::Memory => "MEM",
            Metric::Pressure => "PRES",
            Metric::Clock => "CLK",
            Metric::Temperature => "TEMP",
            Metric::Power => "PWR",
            Metric::Fan => "FAN",
            Metric::Network => "NET",
            Metric::Disk => "DISK",
            Metric::Battery => "BAT",
            Metric::Cpu | Metric::Gpu => self.name(),
        }
    }

    /// The three letters of [`Naming::Caption`].
    pub fn letters(self) -> &'static str {
        match self {
            Metric::Pressure => "PRS",
            Metric::Temperature => "TMP",
            Metric::Disk => "DSK",
            _ => self.short(),
        }
    }

    /// The SVG that stands for it. The battery's is drawn instead, as full as it is.
    pub fn glyph(self) -> Option<&'static str> {
        Some(match self {
            Metric::Cpu => include_str!("../assets/lunicons/cpu.svg"),
            Metric::Gpu => include_str!("../assets/gpu.svg"),
            Metric::Memory => include_str!("../assets/lunicons/memory.svg"),
            Metric::Pressure => include_str!("../assets/lunicons/gauge.svg"),
            Metric::Clock => include_str!("../assets/lunicons/frequency.svg"),
            Metric::Temperature => include_str!("../assets/lunicons/thermometer.svg"),
            Metric::Power => include_str!("../assets/lunicons/flash.svg"),
            Metric::Fan => include_str!("../assets/lunicons/fan.svg"),
            Metric::Network => include_str!("../assets/lunicons/arrow-up-down.svg"),
            Metric::Disk => include_str!("../assets/lunicons/hard-drive.svg"),
            Metric::Battery => return None,
        })
    }

    pub fn looks(self) -> &'static [Look] {
        use Look::*;
        match self {
            Metric::Cpu => &[
                Value, Labelled, Stacked, Bar, Column, Ring, RingValue, Gauge, Pie, Disc, Graph, GraphValue, Bars, Cores,
            ],
            Metric::Gpu | Metric::Memory | Metric::Pressure | Metric::Temperature => &[
                Value, Labelled, Stacked, Bar, Column, Ring, RingValue, Gauge, Pie, Disc, Graph, GraphValue, Bars,
            ],
            Metric::Clock | Metric::Power => &[Value, Labelled, Stacked, Graph, GraphValue, Bars],
            Metric::Network | Metric::Disk => &[Stacked, Value, Graph, Bars],
            Metric::Fan => &[Value, Labelled, Stacked],
            Metric::Battery => &[Value, Labelled, Stacked, Bar, Column, Ring, RingValue, Gauge, Pie, Disc],
        }
    }
}

impl Look {
    pub fn name(self) -> &'static str {
        match self {
            Look::Value => "Value",
            Look::Labelled => "Label",
            Look::Stacked => "Stacked",
            Look::Bar => "Bar",
            Look::Column => "Column",
            Look::Ring => "Doughnut",
            Look::RingValue => "Doughnut + value",
            Look::Gauge => "Gauge",
            Look::Pie => "Pie",
            Look::Disc => "Circle",
            Look::Graph => "Graph",
            Look::Bars => "Bar chart",
            Look::GraphValue => "Graph + value",
            Look::Cores => "Cores",
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let item = |metric, look| Item::new(metric, look, None);
        Self {
            items: vec![
                item(Metric::Cpu, Look::GraphValue),
                item(Metric::Memory, Look::Stacked),
                item(Metric::Temperature, Look::Stacked),
                item(Metric::Network, Look::Stacked),
            ],
            theme: Theme::Instrument,
            memory_view: MemoryView::ProcessTiles,
            memory_graph: MemoryGraph::Pressure,
            memory_glance: MemoryGraph::Memory,
            interval_secs: 2,
            save_history: None,
            history_hours: a_day(),
            notify_trouble: false,
            activity: Activity::default(),
            alerts: BTreeMap::new(),
            servers: Vec::new(),
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        let home = std::env::var_os("HOME").unwrap_or_default();
        Path::new(&home).join("Library/Application Support/SpO2/config.json")
    }

    /// What the file says, or `None` without one.
    pub fn read(path: &Path) -> serde_json::Result<Option<Self>> {
        let Ok(text) = fs::read_to_string(path) else { return Ok(None) };
        serde_json::from_str::<Self>(&text).map(|config| Some(config.repaired()))
    }

    /// The saved config. A missing file means defaults; an unreadable one is set aside, not lost.
    pub fn load(path: &Path) -> Self { Self::read_or_set_aside(path).unwrap_or_default() }

    fn read_or_set_aside(path: &Path) -> Option<Self> {
        Self::read(path).unwrap_or_else(|e| {
            let aside = path.with_extension("json.bad");
            eprintln!("spo2: {} is not valid ({e}); moved to {}", path.display(), aside.display());
            fs::rename(path, aside).ok();
            None
        })
    }

    /// Saves the user's edit of `before`, keeping what `spo2 servers` did to the file meanwhile.
    /// Returns what it saved.
    pub fn commit(&self, before: &Self, path: &Path) -> io::Result<Self> {
        let _held = lock(path)?;
        let merged = Self::read_or_set_aside(path).map_or_else(|| self.clone(), |disk| self.onto(before, disk));
        merged.save(path)?;
        Ok(merged)
    }

    fn onto(&self, before: &Self, disk: Self) -> Self {
        fn change<T: Clone + PartialEq>(now: &mut T, old: &T, new: &T) {
            if new != old {
                *now = new.clone();
            }
        }
        let mut merged = Self { servers: disk.servers, ..self.clone() };
        merged.servers.retain(|s| self.server(&s.name).is_some() || before.server(&s.name).is_none());
        for new in &self.servers {
            match (before.server(&new.name), merged.server_mut(&new.name)) {
                (Some(old), Some(now)) => {
                    change(&mut now.marker.label, &old.marker.label, &new.marker.label);
                    change(&mut now.marker.icon, &old.marker.icon, &new.marker.icon);
                    change(&mut now.marker.color, &old.marker.color, &new.marker.color);
                    change(&mut now.hide_when_offline, &old.hide_when_offline, &new.hide_when_offline);
                }
                (None, None) => merged.servers.push(new.clone()),
                // Removed on the command line, or added in both places.
                _ => {}
            }
        }
        merged.repaired()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let part = path.with_extension("json.part");
        let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all((serde_json::to_string_pretty(self)? + "\n").as_bytes())?;
        fs::rename(part, path)
    }

    pub fn server(&self, name: &str) -> Option<&ServerEntry> { self.servers.iter().find(|s| s.name == name) }

    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    pub fn alerts_of(&self, server: &str) -> &[Alert] { self.alerts.get(server).map_or(&[], Vec::as_slice) }

    /// The server an item reads from. `None` is this Mac.
    pub fn server_of(&self, item: &Item) -> Option<&ServerEntry> { self.server(item.server.as_deref()?) }

    /// The color of the pill behind an item, if it has one.
    pub fn pill(&self, item: &Item) -> Option<MarkerColor> { self.server_of(item)?.marker.color.filter(|_| item.marker.color) }

    pub fn server_mut(&mut self, name: &str) -> Option<&mut ServerEntry> { self.servers.iter_mut().find(|s| s.name == name) }

    /// A hand-edited file can pair a metric with a look it doesn't have, or name a server that isn't there.
    fn repaired(mut self) -> Self {
        let mut names = HashSet::new();
        self.servers.retain(|s| check_name(&s.name).is_ok() && names.insert(s.name.clone()));
        self.servers = self.servers.into_iter().map(ServerEntry::repaired).collect();
        self.items.retain(|i| i.server.as_ref().is_none_or(|name| names.contains(name)));
        for item in &mut self.items {
            if !item.metric.looks().contains(&item.look) {
                item.look = item.metric.looks()[0];
            }
        }
        self.alerts.retain(|name, alerts| names.contains(name) && !alerts.is_empty());
        self.activity.repair();
        self.interval_secs = self.interval_secs.clamp(1, 60);
        self.history_hours = self.history_hours.clamp(1, LONGEST_HISTORY);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_list::Marker;

    #[test]
    fn a_file_that_names_a_removed_theme_keeps_its_other_settings() {
        for gone in ["glass", "mono", "bondi", "native", "instrument"] {
            let text = format!(
                r#"{{"theme":"{gone}","flavor":"grape","translucency":80,"interval_secs":5,"items":[{{"metric":"disk","look":"graph"}}]}}"#
            );
            let config: Config = serde_json::from_str(&text).unwrap();
            assert_eq!((config.theme, config.interval_secs, config.items[0].metric), (Theme::Instrument, 5, Metric::Disk));
        }
        let saved = serde_json::to_string(&Config::default()).unwrap();
        assert!(saved.contains(r#""theme":"native""#));
    }

    #[test]
    fn an_unknown_marker_icon_or_color_keeps_the_server_and_the_other_settings() {
        let text = r#"{"interval_secs":5,"servers":[{"name":"prod","marker":{"label":"p","icon":"gamepad","color":"beige"}}]}"#;
        let config: Config = serde_json::from_str(text).unwrap();
        let marker = Marker { label: "p".to_owned(), icon: MarkerIcon::Server, color: None };
        assert_eq!((config.interval_secs, &config.servers[0].marker), (5, &marker));
    }

    #[test]
    fn missing_notify_trouble_defaults_to_off() {
        let config: Config = serde_json::from_str("{}").unwrap();
        assert!(!config.notify_trouble);
        let on: Config = serde_json::from_str(r#"{"notify_trouble":true}"#).unwrap();
        assert!(on.notify_trouble);
    }

    #[test]
    fn memory_view_defaults_to_process_tiles_and_round_trips_snake_case() {
        let config: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(config.memory_view, MemoryView::ProcessTiles);
        for (view, raw) in [
            (MemoryView::DisplayMap, r#""memory_view":"display_map""#),
            (MemoryView::ColorBlocks, r#""memory_view":"color_blocks""#),
            (MemoryView::ProcessTiles, r#""memory_view":"process_tiles""#),
        ] {
            let saved = serde_json::to_string(&Config { memory_view: view, ..Config::default() }).unwrap();
            assert!(saved.contains(raw), "{saved}");
            let back: Config = serde_json::from_str(&saved).unwrap();
            assert_eq!(back.memory_view, view);
        }
    }

    #[test]
    fn memory_graph_defaults_to_pressure_and_round_trips_snake_case() {
        let config: Config = serde_json::from_str("{}").unwrap();
        assert_eq!((config.memory_graph, config.memory_glance), (MemoryGraph::Pressure, MemoryGraph::Memory));
        for (graph, raw) in [
            (MemoryGraph::Pressure, r#""memory_graph":"pressure""#),
            (MemoryGraph::Memory, r#""memory_graph":"memory""#),
        ] {
            let saved = serde_json::to_string(&Config { memory_graph: graph, ..Config::default() }).unwrap();
            assert!(saved.contains(raw), "{saved}");
            let back: Config = serde_json::from_str(&saved).unwrap();
            assert_eq!(back.memory_graph, graph);
        }
    }

    #[test]
    fn servers_and_remote_items_round_trip_and_prune_orphans() {
        let text = r#"{
            "servers": [
                {"name": "prod", "marker": {"label": "prod", "icon": "cloud", "color": "orange"}, "hide_when_offline": true},
                {"name": "-bad"}
            ],
            "items": [
                {"metric": "cpu", "look": "value"},
                {"metric": "cpu", "look": "value", "server": "prod", "marker": {"icon": true, "label": true, "color": true}},
                {"metric": "memory", "look": "stacked", "server": "gone"}
            ]
        }"#;
        let config = serde_json::from_str::<Config>(text).unwrap().repaired();
        assert_eq!(config.servers.len(), 1);
        assert_eq!(config.servers[0].marker.icon, MarkerIcon::Cloud);
        assert_eq!(config.servers[0].marker.color, Some(MarkerColor::Orange));
        assert!(config.servers[0].hide_when_offline);
        assert_eq!(config.items.len(), 2);
        assert_eq!(config.items[1].server.as_deref(), Some("prod"));
    }

    #[test]
    fn adding_and_removing_servers_counts_from_both_sides() {
        let dir = std::env::temp_dir().join(format!("s2-both-{}", std::process::id()));
        let path = dir.join("config.json");
        let of = |names: &[&str]| Config {
            servers: names.iter().map(|&n| ServerEntry::new(n)).collect(),
            items: names.iter().map(|&n| Item::new(Metric::Cpu, Look::Value, Some(n.into()))).collect(),
            ..Config::default()
        };
        // The command line removes `a` and adds `c`, while the user removes `b` and adds `d`.
        of(&["b", "c"]).save(&path).unwrap();
        let saved = of(&["a", "d"]).commit(&of(&["a", "b"]), &path).unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(saved.servers, of(&["c", "d"]).servers);
        assert_eq!(saved.items, of(&["d"]).items);
    }
}
