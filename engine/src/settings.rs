//! The settings the server and `spo2 history` read from `config.json`, and small file helpers.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::machine;

pub const LONGEST_HISTORY: u32 = 30 * 24;
/// Only the user may read what names their processes.
pub const PRIVATE: u32 = 0o600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub interval_secs: u32,
    pub save_history: bool,
    pub history_hours: u32,
}

#[derive(Deserialize)]
#[serde(default)]
struct Raw {
    interval_secs: u32,
    save_history: Option<bool>,
    history_hours: u32,
}

impl Default for Raw {
    fn default() -> Self { Self { interval_secs: 2, save_history: None, history_hours: 24 } }
}

impl Settings {
    /// Reads `config.json` text, ignoring what the server doesn't use. Invalid JSON or wrong types
    /// give the defaults.
    fn parse(text: &str) -> Self {
        Self::from_raw(serde_json::from_str(text).unwrap_or_default())
    }

    fn from_raw(raw: Raw) -> Self {
        Self {
            interval_secs: raw.interval_secs.clamp(1, 60),
            save_history: raw.save_history.unwrap_or(false),
            history_hours: raw.history_hours.clamp(1, LONGEST_HISTORY),
        }
    }

    /// Missing or bad files give the defaults, and are never touched.
    pub fn load(path: &Path) -> Self { Self::parse(&fs::read_to_string(path).unwrap_or_default()) }
}

pub fn home_dir() -> PathBuf { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default() }

pub fn config_path(home: &Path) -> PathBuf { machine::data_dir(home).join("config.json") }

pub fn wall_secs() -> u64 { secs_of(SystemTime::now()) }

pub fn secs_of(at: SystemTime) -> u64 { at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

pub fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The whole file, with what this version doesn't know. Only a missing file counts as empty.
pub fn read_config(home: &Path) -> io::Result<Map<String, Value>> {
    let path = config_path(home);
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{} is not valid ({e})", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e),
    }
}

pub fn save_config(home: &Path, config: Map<String, Value>) -> io::Result<()> {
    let text = serde_json::to_string_pretty(&Value::Object(config))? + "\n";
    replace(&config_path(home), text.as_bytes(), PRIVATE)
}

#[cfg(any(target_os = "linux", test))]
pub fn save_history_settings(home: &Path, on: bool, keep: Option<u32>) -> io::Result<Settings> {
    let _held = lock_config(home)?;
    let mut config = read_config(home)?;
    let raw = serde_json::from_value(Value::Object(config.clone())).map_err(|_| {
        let path = config_path(home);
        io::Error::new(io::ErrorKind::InvalidData, format!(
            "{} is not valid (interval_secs, save_history or history_hours has a wrong value)", path.display()
        ))
    })?;
    let mut settings = Settings::from_raw(raw);
    settings.save_history = on;
    if let Some(hours) = keep {
        settings.history_hours = hours;
    }
    config.insert("interval_secs".into(), settings.interval_secs.into());
    config.insert("save_history".into(), settings.save_history.into());
    config.insert("history_hours".into(), settings.history_hours.into());
    save_config(home, config)?;
    Ok(settings)
}

/// Held while `config.json` is read, changed and written. The app holds the same lock.
pub fn lock_config(home: &Path) -> io::Result<File> {
    let path = config_path(home).with_extension("lock");
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let file = OpenOptions::new().append(true).create(true).mode(PRIVATE).open(path)?;
    file.lock()?;
    Ok(file)
}

/// Writes a file beside `path` and renames it into place, so a reader never sees half of one.
pub fn replace(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let part = path.with_extension("part");
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(mode).open(&part)?;
    // The mode above is only for a new file.
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    file.write_all(bytes)?;
    fs::rename(part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_clamp_and_ignore_unknown_fields() {
        let s = Settings::parse(r#"{"theme":"glass","interval_secs":0,"save_history":true,"history_hours":9999}"#);
        assert_eq!(s, Settings { interval_secs: 1, save_history: true, history_hours: 720 });
        let s = Settings::parse(r#"{"save_history":null,"interval_secs":100}"#);
        assert_eq!(s, Settings { interval_secs: 60, save_history: false, history_hours: 24 });
        let default = Settings { interval_secs: 2, save_history: false, history_hours: 24 };
        assert_eq!(Settings::parse("{not json"), default);
        assert_eq!(Settings::parse(r#"{"interval_secs":"two","save_history":true}"#), default);
    }
}
