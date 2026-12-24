//! What the user chose: the menu bar's components, the theme, the pace, and added servers.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Metric {
    Cpu,
    Gpu,
    Memory,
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
    // Two themes that are gone. A file that names one keeps the rest of its settings.
    #[serde(alias = "glass", alias = "mono")]
    Native,
    Bondi,
    Aqua,
    Classic,
}

impl Theme {
    pub const ALL: [Theme; 4] = [Theme::Native, Theme::Bondi, Theme::Aqua, Theme::Classic];

    pub fn name(self) -> &'static str {
        match self {
            Theme::Native => "macOS",
            Theme::Bondi => "Bondi",
            Theme::Aqua => "Aqua",
            Theme::Classic => "Classic",
        }
    }

    /// Whether it draws its own window frame, as the two old ones do.
    pub fn framed(self) -> bool { matches!(self, Theme::Aqua | Theme::Classic) }
}

/// The colours the Bondi theme's plastic comes in, named as Apple named the iMac's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flavor {
    #[default]
    Bondi,
    Blueberry,
    Grape,
    Strawberry,
    Tangerine,
    Lime,
    Graphite,
}

impl Flavor {
    pub const ALL: [Flavor; 7] = [
        Flavor::Bondi, Flavor::Blueberry, Flavor::Grape, Flavor::Strawberry, Flavor::Tangerine, Flavor::Lime, Flavor::Graphite,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Flavor::Bondi => "Bondi Blue",
            Flavor::Blueberry => "Blueberry",
            Flavor::Grape => "Grape",
            Flavor::Strawberry => "Strawberry",
            Flavor::Tangerine => "Tangerine",
            Flavor::Lime => "Lime",
            Flavor::Graphite => "Graphite",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerIcon {
    #[default]
    Server,
    Desktop,
    Laptop,
    Terminal,
    Cpu,
    Cloud,
    Globe,
    Drive,
}

impl MarkerIcon {
    pub const ALL: [Self; 8] = [
        Self::Server, Self::Desktop, Self::Laptop, Self::Terminal, Self::Cpu, Self::Cloud, Self::Globe, Self::Drive,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Server => "Server",
            Self::Desktop => "Desktop",
            Self::Laptop => "Laptop",
            Self::Terminal => "Terminal",
            Self::Cpu => "Chip",
            Self::Cloud => "Cloud",
            Self::Globe => "Globe",
            Self::Drive => "Drive",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Server => "server.rack",
            Self::Desktop => "desktopcomputer",
            Self::Laptop => "laptopcomputer",
            Self::Terminal => "terminal",
            Self::Cpu => "cpu",
            Self::Cloud => "cloud",
            Self::Globe => "globe",
            Self::Drive => "externaldrive",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerColor {
    Blue,
    Green,
    Orange,
    Red,
    Purple,
    Teal,
    Yellow,
    Pink,
}

impl MarkerColor {
    pub const ALL: [Self; 8] = [
        Self::Blue, Self::Green, Self::Orange, Self::Red, Self::Purple, Self::Teal, Self::Yellow, Self::Pink,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Green => "Green",
            Self::Orange => "Orange",
            Self::Red => "Red",
            Self::Purple => "Purple",
            Self::Teal => "Teal",
            Self::Yellow => "Yellow",
            Self::Pink => "Pink",
        }
    }

    pub fn hex(self) -> u32 {
        match self {
            Self::Blue => 0x2e86ff,
            Self::Green => 0x28b84a,
            Self::Orange => 0xf08524,
            Self::Red => 0xe84545,
            Self::Purple => 0x9b5de5,
            Self::Teal => 0x18a8a8,
            Self::Yellow => 0xdca510,
            Self::Pink => 0xe84d8a,
        }
    }

    pub fn rgb(self) -> [u8; 3] {
        let h = self.hex();
        [((h >> 16) & 0xff) as u8, ((h >> 8) & 0xff) as u8, (h & 0xff) as u8]
    }
}

/// The command line may be newer, and know icons and colors this app doesn't.
fn known_or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(from: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(from)?).unwrap_or_default())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Marker {
    pub label: String,
    #[serde(deserialize_with = "known_or_default")]
    pub icon: MarkerIcon,
    #[serde(deserialize_with = "known_or_default", skip_serializing_if = "Option::is_none")]
    pub color: Option<MarkerColor>,
}

impl Default for Marker {
    fn default() -> Self { Self { label: String::new(), icon: MarkerIcon::Server, color: None } }
}

impl Marker {
    pub fn default_for(name: &str) -> Self {
        Self { label: default_server_label(name), icon: MarkerIcon::Server, color: None }
    }

    pub fn local(laptop: bool) -> Self {
        Self {
            label: "Mac".to_owned(),
            icon: if laptop { MarkerIcon::Laptop } else { MarkerIcon::Desktop },
            color: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServerConfig {
    pub name: String,
    #[serde(default)]
    pub marker: Marker,
    /// When true, quiet menu bar items for this server stay hidden while it is offline.
    #[serde(default)]
    pub hide_when_offline: bool,
}

impl ServerConfig {
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        let marker = Marker::default_for(&name);
        Self { name, marker, hide_when_offline: false }
    }
}

pub fn default_server_label(name: &str) -> String {
    let host = name.rsplit_once('@').map_or(name, |(_, h)| h);
    let short = host.split('.').next().filter(|s| !s.is_empty()).unwrap_or(host);
    let clipped: String = short.chars().take(10).collect();
    if clipped.is_empty() { name.chars().take(10).collect() } else { clipped }
}

pub fn valid_server_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct MarkerShow {
    pub icon: bool,
    pub label: bool,
    pub color: bool,
}

impl MarkerShow {
    pub const fn none() -> Self { Self { icon: false, label: false, color: false } }
    pub const fn remote_default() -> Self { Self { icon: true, label: true, color: true } }
    pub fn is_none(&self) -> bool { !self.icon && !self.label && !self.color }
    pub fn shows_any(&self, label: &str) -> bool { self.icon || (self.label && !label.trim().is_empty()) }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Item {
    pub metric: Metric,
    pub look: Look,
    /// Hidden until the metric needs attention.
    #[serde(default)]
    pub quiet: bool,
    /// `None` reads from this Mac; `Some(name)` reads from that added server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// Which parts of the server's marker to show.
    #[serde(default, skip_serializing_if = "MarkerShow::is_none")]
    pub marker: MarkerShow,
}

impl Item {
    pub fn local(metric: Metric, look: Look) -> Self {
        Self { metric, look, quiet: false, server: None, marker: MarkerShow::none() }
    }

    pub fn for_server(metric: Metric, look: Look, server: Option<String>) -> Self {
        let marker = if server.is_some() { MarkerShow::remote_default() } else { MarkerShow::none() };
        Self { metric, look, quiet: false, server, marker }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub items: Vec<Item>,
    pub theme: Theme,
    /// The Bondi theme's colour, and how much shows through it, as a percentage.
    pub flavor: Flavor,
    pub translucency: u8,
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
    /// Added SSH servers, shared with the `spo2` command line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<ServerConfig>,
}

fn a_day() -> u32 { 24 }

pub const INTERVALS: [u32; 4] = [1, 2, 5, 10];
/// The lengths of history on offer. The file may ask for any up to [`LONGEST_HISTORY`].
pub const HISTORY_HOURS: [u32; 4] = [6, 24, 3 * 24, 7 * 24];
const LONGEST_HISTORY: u32 = 30 * 24;

impl Metric {
    pub const ALL: [Metric; 10] = [
        Metric::Cpu, Metric::Gpu, Metric::Memory, Metric::Clock, Metric::Temperature,
        Metric::Power, Metric::Fan, Metric::Network, Metric::Disk, Metric::Battery,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Metric::Cpu => "CPU",
            Metric::Gpu => "GPU",
            Metric::Memory => "Memory",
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

    pub fn looks(self) -> &'static [Look] {
        use Look::*;
        match self {
            Metric::Cpu => &[
                Value, Labelled, Stacked, Bar, Column, Ring, RingValue, Gauge, Pie, Disc, Graph, GraphValue, Bars, Cores,
            ],
            Metric::Gpu | Metric::Memory | Metric::Temperature => &[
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
        Self {
            items: vec![
                Item::local(Metric::Cpu, Look::GraphValue),
                Item::local(Metric::Memory, Look::Stacked),
                Item::local(Metric::Temperature, Look::Stacked),
                Item::local(Metric::Network, Look::Stacked),
            ],
            theme: Theme::Native,
            flavor: Flavor::default(),
            translucency: 45,
            interval_secs: 2,
            save_history: None,
            history_hours: a_day(),
            notify_trouble: false,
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
        let text = serde_json::to_string_pretty(self)? + "\n";
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(text.as_bytes())?;
        fs::rename(part, path)
    }

    pub fn server(&self, name: &str) -> Option<&ServerConfig> {
        self.servers.iter().find(|s| s.name == name)
    }

    pub fn server_mut(&mut self, name: &str) -> Option<&mut ServerConfig> {
        self.servers.iter_mut().find(|s| s.name == name)
    }

    /// Inserts an item at the end of its server's group, returning its new index.
    pub fn insert_item(&mut self, item: Item) -> usize {
        let at = self
            .items
            .iter()
            .rposition(|existing| existing.server == item.server)
            .map_or(self.items.len(), |pos| pos + 1);
        self.items.insert(at, item);
        at
    }

    /// Removes a server and any menu bar items reading from it.
    pub fn remove_server(&mut self, name: &str) -> bool {
        let before = self.servers.len();
        self.servers.retain(|s| s.name != name);
        self.items.retain(|i| i.server.as_deref() != Some(name));
        self.servers.len() != before
    }

    /// A hand-edited file can pair a metric with a look it doesn't have, or name a removed server.
    fn repaired(mut self) -> Self {
        let mut seen = HashSet::new();
        self.servers.retain(|s| valid_server_name(&s.name) && seen.insert(s.name.clone()));
        for server in &mut self.servers {
            let trimmed = server.marker.label.trim().to_owned();
            server.marker.label = if trimmed.is_empty() { default_server_label(&server.name) } else { trimmed };
        }
        self.items.retain(|i| i.server.as_deref().is_none_or(|name| seen.contains(name)));
        for item in &mut self.items {
            if !item.metric.looks().contains(&item.look) {
                item.look = item.metric.looks()[0];
            }
        }
        self.translucency = self.translucency.min(100);
        self.interval_secs = self.interval_secs.clamp(1, 60);
        self.history_hours = self.history_hours.clamp(1, LONGEST_HISTORY);
        self
    }
}

/// Held while `config.json` is read, changed and written. `spo2 servers` holds the same lock.
fn lock(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = OpenOptions::new().append(true).create(true).mode(0o600).open(path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_names_a_removed_theme_keeps_its_other_settings() {
        for gone in ["glass", "mono"] {
            let text = format!(r#"{{"theme":"{gone}","interval_secs":5,"items":[{{"metric":"disk","look":"graph"}}]}}"#);
            let config: Config = serde_json::from_str(&text).unwrap();
            assert_eq!((config.theme, config.interval_secs, config.items[0].metric), (Theme::Native, 5, Metric::Disk));
        }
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
            servers: names.iter().map(|&n| ServerConfig::new(n)).collect(),
            items: names.iter().map(|&n| Item::for_server(Metric::Cpu, Look::Value, Some(n.into()))).collect(),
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
