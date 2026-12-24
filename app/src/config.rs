//! What the user chose: the menu bar's components, the theme and the pace.

use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Item {
    pub metric: Metric,
    pub look: Look,
    /// Hidden until the metric needs attention.
    #[serde(default)]
    pub quiet: bool,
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
        let item = |metric, look| Item { metric, look, quiet: false };
        Self {
            items: vec![
                item(Metric::Cpu, Look::GraphValue),
                item(Metric::Memory, Look::Stacked),
                item(Metric::Temperature, Look::Stacked),
                item(Metric::Network, Look::Stacked),
            ],
            theme: Theme::Native,
            flavor: Flavor::default(),
            translucency: 45,
            interval_secs: 2,
            save_history: None,
            history_hours: a_day(),
            notify_trouble: false,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        let home = std::env::var_os("HOME").unwrap_or_default();
        Path::new(&home).join("Library/Application Support/SpO2/config.json")
    }

    /// The saved config. A missing file means defaults; an unreadable one is set aside, not lost.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else { return Self::default() };
        match serde_json::from_str::<Self>(&text) {
            Ok(config) => config.repaired(),
            Err(e) => {
                let aside = path.with_extension("json.bad");
                eprintln!("spo2: {} is not valid ({e}); moved to {}", path.display(), aside.display());
                fs::rename(path, aside).ok();
                Self::default()
            }
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let part = path.with_extension("json.part");
        fs::write(&part, serde_json::to_string_pretty(self)?)?;
        fs::rename(part, path)
    }

    /// A hand-edited file can pair a metric with a look it doesn't have.
    fn repaired(mut self) -> Self {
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
    fn missing_notify_trouble_defaults_to_off() {
        let config: Config = serde_json::from_str("{}").unwrap();
        assert!(!config.notify_trouble);
        let on: Config = serde_json::from_str(r#"{"notify_trouble":true}"#).unwrap();
        assert!(on.notify_trouble);
    }
}
