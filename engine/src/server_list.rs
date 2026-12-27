//! The servers listed in `config.json`, and those to suggest for it. The app compiles this file too.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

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
}

/// A newer SpO2 may know icons and colors this one doesn't.
fn known_or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(from: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(from)?).unwrap_or_default())
}

/// What tells a server's readings from others in the menu bar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Marker {
    pub label: String,
    #[serde(deserialize_with = "known_or_default")]
    pub icon: MarkerIcon,
    #[serde(deserialize_with = "known_or_default", skip_serializing_if = "Option::is_none")]
    pub color: Option<MarkerColor>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ServerEntry {
    pub name: String,
    #[serde(default)]
    pub marker: Marker,
    /// Whether the app hides this server's quiet menu bar items while it is offline.
    #[serde(default)]
    pub hide_when_offline: bool,
    /// For a paired server, which is read without SSH.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct: Option<Direct>,
}

/// This computer's private key for a paired server, and where to find that. Keys are in hex.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Direct {
    pub private: String,
    pub server: String,
    pub port: u16,
    pub addresses: Vec<String>,
}

impl ServerEntry {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_owned(), marker: Marker::default(), hide_when_offline: false, direct: None }.repaired()
    }

    /// With a label, which is the start of the host's name when the user gave none.
    pub fn repaired(mut self) -> Self {
        let label = self.marker.label.trim();
        self.marker.label = if label.is_empty() { default_label(&self.name) } else { label.to_owned() };
        self
    }
}

fn default_label(name: &str) -> String {
    let host = name.rsplit_once('@').map_or(name, |(_, host)| host);
    let short = host.split('.').next().filter(|s| !s.is_empty()).unwrap_or(host);
    let label = if short.is_empty() { name } else { short };
    label.chars().take(10).collect()
}

/// Whether `ssh` can be given this name. The error says why not.
pub fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("server name can't be empty".to_owned());
    }
    if name.starts_with('-') {
        return Err(format!("server name \"{name}\" can't start with '-'"));
    }
    if name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("server name \"{name}\" can't contain spaces or control characters"));
    }
    Ok(())
}

/// Held while `config.json` is read, changed and written, as the app and `spo2` both do that.
pub fn lock(config: &Path) -> io::Result<File> {
    if let Some(folder) = config.parent() {
        fs::create_dir_all(folder)?;
    }
    let file = OpenOptions::new().append(true).create(true).mode(0o600).open(config.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

/// The names in `~/.ssh/config` and the files it includes, but for patterns.
pub fn ssh_config_names(home: &Path) -> Vec<String> {
    let (mut files, mut names) = (Vec::new(), Vec::new());
    read_ssh_config(home, home.join(".ssh/config"), &mut files, &mut names);
    names
}

fn read_ssh_config(home: &Path, file: PathBuf, files: &mut Vec<PathBuf>, names: &mut Vec<String>) {
    if files.contains(&file) {
        return;
    }
    let text = fs::read_to_string(&file).unwrap_or_default();
    files.push(file);
    for line in text.lines() {
        let mut words = line.split('#').next().unwrap_or("").split_whitespace();
        let keyword = words.next().unwrap_or("").to_ascii_lowercase();
        for word in words {
            if keyword == "include" {
                for file in included(home, word) {
                    read_ssh_config(home, file, files, names);
                }
            } else if keyword == "host"
                && !word.starts_with(['!', '-'])
                && !word.contains(['*', '?', '['])
                && !names.iter().any(|n| n == word)
            {
                names.push(word.to_owned());
            }
        }
    }
}

/// The files an `Include` names. Only the last part of its path may have wildcards.
fn included(home: &Path, pattern: &str) -> Vec<PathBuf> {
    let path = match pattern.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => home.join(".ssh").join(pattern),
    };
    if path.is_file() {
        return vec![path];
    }
    let (Some(folder), Some(pattern)) = (path.parent(), path.file_name()) else { return Vec::new() };
    let fits = |name: &OsStr| matches(pattern.as_encoded_bytes(), name.as_encoded_bytes());
    let entries = fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| fits(&e.file_name()));
    let mut files: Vec<_> = entries.map(|e| e.path()).filter(|p| p.is_file()).collect();
    files.sort();
    files
}

fn matches(pattern: &[u8], name: &[u8]) -> bool {
    match (pattern, name) {
        ([b'*', rest @ ..], _) => (0..=name.len()).any(|skip| matches(rest, &name[skip..])),
        ([p, pattern @ ..], [n, name @ ..]) => (*p == b'?' || p == n) && matches(pattern, name),
        _ => pattern.is_empty() && name.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_label_strips_user_and_domain() {
        for (name, label) in [
            ("prod", "prod"),
            ("alice@build-01.internal", "build-01"),
            ("bob@192.168.1.50", "192"),
            ("very-long-hostname", "very-long-"),
        ] {
            assert_eq!(ServerEntry::new(name).marker.label, label);
        }
    }

    #[test]
    fn names_reject_option_injection_and_spaces() {
        for good in ["prod", "alice@10.0.0.2"] {
            assert!(check_name(good).is_ok());
        }
        for bad in ["", "-oProxyCommand=id", "host with space", "host\nname"] {
            assert!(check_name(bad).is_err());
        }
    }

    #[test]
    fn ssh_config_names_handles_includes_wildcards_and_dedups() {
        let home = std::env::temp_dir().join(format!("spo2-ssh-config-{}", std::process::id()));
        let ssh = home.join(".ssh");
        fs::create_dir_all(ssh.join("config.d")).unwrap();
        let config = "Include config.d/*.conf\nHost * !bastion prod staging # comment\n  User deploy\nHost *.internal web-? lab\nHost prod\n";
        fs::write(ssh.join("config"), config).unwrap();
        fs::write(ssh.join("config.d/extra.conf"), "Host gpu-box\n  HostName 10.0.0.9\n").unwrap();
        assert_eq!(ssh_config_names(&home), ["gpu-box", "prod", "staging", "lab"]);
        fs::remove_dir_all(home).unwrap();
    }
}
