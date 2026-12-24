use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::command::{Args, Failure, say, say_json, unknown};
use crate::settings::{home_dir, lock_config, read_config, save_config};
use crate::ssh::{self, ProbeOutcome, ProbeSample};
use crate::words::{degrees, percent};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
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
        Self::Server,
        Self::Desktop,
        Self::Laptop,
        Self::Terminal,
        Self::Cpu,
        Self::Cloud,
        Self::Globe,
        Self::Drive,
    ];

    pub fn parse(word: &str) -> Option<Self> {
        match word.to_ascii_lowercase().as_str() {
            "server" => Some(Self::Server),
            "desktop" => Some(Self::Desktop),
            "laptop" => Some(Self::Laptop),
            "terminal" => Some(Self::Terminal),
            "cpu" => Some(Self::Cpu),
            "cloud" => Some(Self::Cloud),
            "globe" => Some(Self::Globe),
            "drive" => Some(Self::Drive),
            _ => None,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Desktop => "desktop",
            Self::Laptop => "laptop",
            Self::Terminal => "terminal",
            Self::Cpu => "cpu",
            Self::Cloud => "cloud",
            Self::Globe => "globe",
            Self::Drive => "drive",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
        Self::Blue,
        Self::Green,
        Self::Orange,
        Self::Red,
        Self::Purple,
        Self::Teal,
        Self::Yellow,
        Self::Pink,
    ];

    pub fn parse(word: &str) -> Option<Self> {
        match word.to_ascii_lowercase().as_str() {
            "blue" => Some(Self::Blue),
            "green" => Some(Self::Green),
            "orange" => Some(Self::Orange),
            "red" => Some(Self::Red),
            "purple" => Some(Self::Purple),
            "teal" => Some(Self::Teal),
            "yellow" => Some(Self::Yellow),
            "pink" => Some(Self::Pink),
            _ => None,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Orange => "orange",
            Self::Red => "red",
            Self::Purple => "purple",
            Self::Teal => "teal",
            Self::Yellow => "yellow",
            Self::Pink => "pink",
        }
    }
}

/// A newer SpO2 may know icons and colors this one doesn't.
fn known_or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(from: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(from)?).unwrap_or_default())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marker {
    pub label: String,
    #[serde(deserialize_with = "known_or_default")]
    pub icon: MarkerIcon,
    #[serde(deserialize_with = "known_or_default", skip_serializing_if = "Option::is_none")]
    pub color: Option<MarkerColor>,
}

impl Default for Marker {
    fn default() -> Self {
        Self { label: String::new(), icon: MarkerIcon::Server, color: None }
    }
}

impl Marker {
    pub fn default_for(name: &str) -> Self {
        Self { label: default_label(name), icon: MarkerIcon::Server, color: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerEntry {
    pub name: String,
    #[serde(default)]
    pub marker: Marker,
    #[serde(default)]
    pub hide_when_offline: bool,
}

impl ServerEntry {
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        let marker = Marker::default_for(&name);
        Self { name, marker, hide_when_offline: false }
    }

    fn repaired(mut self) -> Self {
        let label = self.marker.label.trim().to_owned();
        self.marker.label = if label.is_empty() { default_label(&self.name) } else { label };
        self
    }
}

pub fn default_label(name: &str) -> String {
    let host = name.rsplit_once('@').map_or(name, |(_, h)| h);
    let short = host.split('.').next().filter(|s| !s.is_empty()).unwrap_or(host);
    let clipped: String = short.chars().take(10).collect();
    if clipped.is_empty() { name.chars().take(10).collect() } else { clipped }
}

pub fn validate_name(name: &str) -> Result<(), Failure> {
    if name.is_empty() {
        return Err(Failure::misuse("server name can't be empty"));
    }
    if name.starts_with('-') {
        return Err(Failure::misuse(format!("server name \"{name}\" can't start with '-'")));
    }
    if name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Failure::misuse(format!("server name \"{name}\" can't contain spaces or control characters")));
    }
    Ok(())
}

pub fn load_list(home: &Path) -> Vec<ServerEntry> {
    let config = read_config(home).unwrap_or_default();
    let Some(Value::Array(servers)) = config.get("servers") else { return Vec::new() };
    servers
        .iter()
        .filter_map(|raw| ServerEntry::deserialize(raw).ok())
        .filter(|s| validate_name(&s.name).is_ok())
        .map(ServerEntry::repaired)
        .collect()
}

pub fn find_server(home: &Path, name: &str) -> Result<ServerEntry, Failure> {
    validate_name(name)?;
    load_list(home)
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| Failure::nothing(format!("no server \"{name}\". Add it with: spo2 servers add {name}")))
}

fn is_named(raw: &Value, name: &str) -> bool { raw.get("name").and_then(Value::as_str) == Some(name) }

pub fn upsert_server(home: &Path, entry: ServerEntry) -> io::Result<bool> {
    let _held = lock_config(home)?;
    let entry = entry.repaired();
    let raw = serde_json::to_value(&entry)?;
    let mut config = read_config(home)?;
    let servers = config.entry("servers").or_insert_with(|| json!([]));
    let Value::Array(servers) = servers else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "\"servers\" in config.json is not a list"));
    };
    let existing = servers.iter_mut().find(|s| is_named(s, &entry.name));
    let existed = existing.is_some();
    match existing {
        Some(existing) => *existing = raw,
        None => servers.push(raw),
    }
    save_config(home, config)?;
    Ok(existed)
}

pub fn remove_server(home: &Path, name: &str) -> io::Result<bool> {
    let _held = lock_config(home)?;
    let mut config = read_config(home)?;
    let Some(Value::Array(servers)) = config.get_mut("servers") else { return Ok(false) };
    let before = servers.len();
    servers.retain(|s| !is_named(s, name));
    if servers.len() == before {
        return Ok(false);
    }
    if let Some(Value::Array(items)) = config.get_mut("items") {
        items.retain(|item| item.get("server").and_then(Value::as_str) != Some(name));
    }
    save_config(home, config)?;
    Ok(true)
}

pub fn ssh_config_suggestions(home: &Path) -> Vec<String> {
    let ssh_dir = home.join(".ssh");
    let config = ssh_dir.join("config");
    let mut seen_files = HashSet::new();
    let mut seen_hosts = HashSet::new();
    let mut out = Vec::new();
    collect_ssh_hosts(&config, &ssh_dir, &mut seen_files, &mut seen_hosts, &mut out);
    out
}

fn collect_ssh_hosts(
    file: &Path,
    ssh_dir: &Path,
    seen_files: &mut HashSet<PathBuf>,
    seen_hosts: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    let key = fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    if !seen_files.insert(key) {
        return;
    }
    let Ok(text) = fs::read_to_string(file) else { return };
    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(keyword) = parts.next() else { continue };
        if keyword.eq_ignore_ascii_case("include") {
            for pattern in parts {
                for included in expand_include(pattern, ssh_dir) {
                    collect_ssh_hosts(&included, ssh_dir, seen_files, seen_hosts, out);
                }
            }
        } else if keyword.eq_ignore_ascii_case("host") {
            for pattern in parts {
                if is_concrete_alias(pattern) && seen_hosts.insert(pattern.to_owned()) {
                    out.push(pattern.to_owned());
                }
            }
        }
    }
}

fn is_concrete_alias(pattern: &str) -> bool {
    !pattern.is_empty()
        && !pattern.starts_with('!')
        && !pattern.starts_with('-')
        && !pattern.contains(['*', '?', '['])
}

fn expand_include(pattern: &str, ssh_dir: &Path) -> Vec<PathBuf> {
    let path = if let Some(rest) = pattern.strip_prefix("~/") {
        ssh_dir.parent().unwrap_or(ssh_dir).join(rest)
    } else if Path::new(pattern).is_absolute() {
        PathBuf::from(pattern)
    } else {
        ssh_dir.join(pattern)
    };
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return Vec::new() };
    if !name.contains(['*', '?']) {
        return path.is_file().then_some(path).into_iter().collect();
    }
    let Some(dir) = path.parent() else { return Vec::new() };
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut matches: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.file_name().and_then(|s| s.to_str()).is_some_and(|n| wildcard_match(name, n)))
        .collect();
    matches.sort();
    matches
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.as_bytes(), text.as_bytes());
    let (mut pi, mut ti, mut star, mut match_ti) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            match_ti = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[derive(Serialize)]
struct ServersJson {
    schema: u32,
    servers: Vec<ServerEntry>,
}

fn is_terminal() -> bool {
    // SAFETY: `isatty` checks valid standard descriptors.
    unsafe { libc::isatty(libc::STDIN_FILENO) != 0 && libc::isatty(libc::STDOUT_FILENO) != 0 }
}

fn ask_yes(prompt: &str) -> Result<bool, Failure> {
    let mut out = io::stdout().lock();
    write!(out, "{prompt} [y/N] ").ok();
    out.flush().ok();
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .map_err(|e| Failure::nothing(format!("can't read answer: {e}")))?;
    let answer = line.trim().to_ascii_lowercase();
    Ok(answer == "y" || answer == "yes")
}

fn sample_words(sample: &ProbeSample) -> String {
    let mut parts = Vec::new();
    if let Some(cpu) = sample.cpu_usage {
        parts.push(format!("CPU {}", percent(cpu)));
    }
    if sample.memory_total > 0 {
        let mem = sample.memory_used as f32 / sample.memory_total as f32 * 100.0;
        parts.push(format!("memory {}", percent(mem)));
    }
    if let Some(temp) = sample.cpu_temp {
        parts.push(degrees(temp));
    }
    parts.join(" · ")
}

pub fn main(args: &[String]) -> Result<u8, Failure> {
    match args.split_first().map(|(a, rest)| (a.as_str(), rest)) {
        None => list(&[]),
        Some(("add", rest)) => add(rest),
        Some(("remove", rest)) => remove(rest),
        Some((flag, _)) if flag.starts_with('-') => list(args),
        Some((other, _)) => Err(Failure::misuse(format!(
            "unknown servers subcommand \"{other}\". Try: spo2 servers, spo2 servers add NAME, or spo2 servers remove NAME"
        ))),
    }
}

fn list(rest: &[String]) -> Result<u8, Failure> {
    let mut json = false;
    let mut args = Args::new(rest);
    while let Some(flag) = args.next() {
        match flag {
            "--json" => json = true,
            _ => return Err(unknown(flag)),
        }
    }
    let home = home_dir();
    let servers = load_list(&home);
    if json {
        say_json(&ServersJson { schema: 1, servers });
        return Ok(0);
    }
    if servers.is_empty() {
        say("No servers added. Add one with: spo2 servers add NAME");
        let suggested = ssh_config_suggestions(&home);
        if !suggested.is_empty() {
            let names: Vec<_> = suggested.into_iter().take(8).collect();
            say(format!("From ~/.ssh/config: {}", names.join(", ")));
        }
        return Ok(0);
    }
    let wide = servers.iter().map(|s| s.name.len()).max().unwrap_or(0).max(6);
    for s in &servers {
        let color = s.marker.color.map_or_else(String::new, |c| format!(", {}", c.slug()));
        let hide = if s.hide_when_offline { " · hide quiet when offline" } else { "" };
        say(format!("{:<wide$}  {} ({}{color}){hide}", s.name, s.marker.label, s.marker.icon.slug()));
    }
    Ok(0)
}

fn add(rest: &[String]) -> Result<u8, Failure> {
    let mut name: Option<&str> = None;
    let mut label: Option<String> = None;
    let mut icon: Option<MarkerIcon> = None;
    let mut color: Option<Option<MarkerColor>> = None;
    let mut args = Args::new(rest);
    while let Some(arg) = args.next() {
        match arg {
            "--label" => label = Some(args.value(arg)?.to_owned()),
            "--icon" => {
                let raw = args.value(arg)?;
                let all: Vec<_> = MarkerIcon::ALL.iter().map(|i| i.slug()).collect();
                icon = Some(MarkerIcon::parse(raw).ok_or_else(|| {
                    Failure::misuse(format!("unknown icon \"{raw}\". Try one of: {}", all.join(", ")))
                })?);
            }
            "--color" => {
                let raw = args.value(arg)?;
                if raw.eq_ignore_ascii_case("none") {
                    color = Some(None);
                } else {
                    let all: Vec<_> = MarkerColor::ALL.iter().map(|c| c.slug()).collect();
                    color = Some(Some(MarkerColor::parse(raw).ok_or_else(|| {
                        Failure::misuse(format!("unknown color \"{raw}\". Try none or one of: {}", all.join(", ")))
                    })?));
                }
            }
            _ if arg.starts_with('-') => return Err(unknown(arg)),
            _ if name.is_none() => name = Some(arg),
            _ => return Err(Failure::misuse("give one server name: spo2 servers add NAME")),
        }
    }
    let Some(name) = name else {
        return Err(Failure::misuse("give a server name: spo2 servers add NAME"));
    };
    validate_name(name)?;

    let home = home_dir();
    let interactive = is_terminal();
    let mut trusted_once = false;
    let mut installed_once = false;
    let mut setup_said = String::new();
    let ready = loop {
        match ssh::probe(&home, name) {
            ProbeOutcome::UntrustedHost { fingerprint, key_lines, known_hosts_path } => {
                if !interactive || trusted_once {
                    return Err(Failure::nothing(format!(
                        "{name} isn't trusted yet (unknown host key).\n{fingerprint}\nRun spo2 servers add {name} in a terminal to trust it."
                    )));
                }
                say(format!("First contact with {name}. Server fingerprint:"));
                for line in fingerprint.lines() {
                    say(format!("  {line}"));
                }
                if !ask_yes(&format!("Trust {name}?"))? {
                    return Err(Failure::nothing(format!("not trusted; {name} was not added")));
                }
                ssh::trust_host_key(&known_hosts_path, &key_lines)
                    .map_err(|e| Failure::nothing(format!("can't save {}: {e}", known_hosts_path.display())))?;
                trusted_once = true;
            }
            ProbeOutcome::HostKeyChanged(why) => return Err(Failure::nothing(format!("{name}: {why}"))),
            ProbeOutcome::AuthFailed(why) => return Err(Failure::nothing(format!("{name}: {why}"))),
            ProbeOutcome::Unreachable(why) => return Err(Failure::nothing(format!("{name}: {why}"))),
            ProbeOutcome::MissingSpo2 { os, arch } => {
                if !interactive || installed_once {
                    return Err(Failure::nothing(format!(
                        "spo2 isn't installed on {name} ({os} {arch}). Run spo2 servers add {name} in a terminal to copy and set it up."
                    )));
                }
                if !ask_yes(&format!("spo2 isn't installed on {name} ({os} {arch}). Copy it over SSH and set it up?"))? {
                    return Err(Failure::nothing(format!("spo2 was not installed; {name} was not added")));
                }
                let ver = ssh::install_remote_spo2(&home, name, &os, &arch)?;
                say(format!("Installed {ver} on {name}."));
                setup_said = offer_linux_history(&home, name, &os)?;
                installed_once = true;
            }
            ProbeOutcome::VersionMismatch { os, arch, update_remote, message } => {
                if !update_remote || !interactive || installed_once {
                    return Err(Failure::nothing(message));
                }
                say(message);
                if !ask_yes(&format!("Copy spo2 {} to {name} over SSH?", env!("CARGO_PKG_VERSION")))? {
                    return Err(Failure::nothing(format!("spo2 on {name} was left alone")));
                }
                let ver = ssh::install_remote_spo2(&home, name, &os, &arch)?;
                say(format!("Updated {name} to {ver}."));
                installed_once = true;
            }
            ProbeOutcome::Ready { os, arch, version, outdated, power_step, sample } => {
                if outdated
                    && interactive
                    && !installed_once
                    && ask_yes(&format!(
                        "{name} has spo2 {version} (this computer has {}). Update it over SSH?",
                        env!("CARGO_PKG_VERSION")
                    ))?
                {
                    let ver = ssh::install_remote_spo2(&home, name, &os, &arch)?;
                    say(format!("Updated {name} to {ver}."));
                    installed_once = true;
                    continue;
                }
                break (power_step, sample);
            }
        }
    };

    let mut entry = load_list(&home)
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| ServerEntry::new(name));
    if let Some(l) = label {
        entry.marker.label = l;
    }
    if let Some(i) = icon {
        entry.marker.icon = i;
    }
    if let Some(c) = color {
        entry.marker.color = c;
    }
    let existed = upsert_server(&home, entry.clone())
        .map_err(|e| Failure::nothing(format!("can't save server list: {e}")))?;
    let action = if existed { "Updated" } else { "Added" };
    let reading = ready.1.as_ref().map(sample_words).filter(|s| !s.is_empty());
    let summary = reading.map_or_else(String::new, |r| format!(" · {r}"));
    say(format!("{action} {name} (marker: {}, {}){summary}", entry.marker.label, entry.marker.icon.slug()));
    // Turning history on there says it too.
    if let Some(step) = ready.0.filter(|step| !setup_said.contains(step.as_str())) {
        say(format!("Power on {name} needs one more step. Run this on {name}:"));
        say(step);
    }
    Ok(0)
}

/// Returns what the server said when history went on.
fn offer_linux_history(home: &Path, name: &str, os: &str) -> Result<String, Failure> {
    if !os.eq_ignore_ascii_case("linux")
        || !ask_yes(&format!("Keep 24 hours of history on {name} as a background service?"))?
    {
        return Ok(String::new());
    }
    match ssh::enable_remote_history(home, name) {
        Ok(text) if !text.is_empty() => {
            say(&text);
            return Ok(text);
        }
        Ok(_) => say(format!("History enabled on {name}.")),
        Err(why) => say(format!("note: couldn't enable history on {name}: {}", why.words)),
    }
    Ok(String::new())
}

fn remove(rest: &[String]) -> Result<u8, Failure> {
    let mut args = Args::new(rest);
    let Some(name) = args.next() else {
        return Err(Failure::misuse("give a server name: spo2 servers remove NAME"));
    };
    if let Some(extra) = args.next() {
        return Err(unknown(extra));
    }
    validate_name(name)?;
    let home = home_dir();
    if !remove_server(&home, name).map_err(|e| Failure::nothing(format!("can't update server list: {e}")))? {
        return Err(Failure::nothing(format!("no server \"{name}\"")));
    }
    say(format!("Removed {name}."));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::settings::config_path;

    struct TempHome(PathBuf);

    impl TempHome {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "spo2-servers-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn default_label_strips_user_and_domain() {
        assert_eq!(default_label("prod"), "prod");
        assert_eq!(default_label("alice@build-01.internal"), "build-01");
        assert_eq!(default_label("bob@192.168.1.50"), "192");
        assert_eq!(default_label("very-long-hostname"), "very-long-");
    }

    #[test]
    fn validate_name_rejects_option_injection_and_spaces() {
        assert!(validate_name("prod").is_ok());
        assert!(validate_name("alice@10.0.0.2").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name("-oProxyCommand=id").is_err());
        assert!(validate_name("host with space").is_err());
        assert!(validate_name("host\nname").is_err());
    }

    #[test]
    fn config_roundtrip_preserves_app_settings_and_prunes_removed_items() {
        let home = TempHome::new();
        let cfg = config_path(&home.0);
        fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        fs::write(
            &cfg,
            r#"{
  "theme": "bondi",
  "interval_secs": 5,
  "items": [
    {"metric": "cpu", "look": "value"},
    {"metric": "cpu", "look": "value", "server": "prod"},
    {"metric": "memory", "look": "stacked", "server": "lab"}
  ]
}
"#,
        )
        .unwrap();

        let mut prod = ServerEntry::new("prod");
        prod.marker.color = Some(MarkerColor::Orange);
        assert!(!upsert_server(&home.0, prod.clone()).unwrap());
        assert!(!upsert_server(&home.0, ServerEntry::new("lab")).unwrap());
        assert!(upsert_server(&home.0, prod.clone()).unwrap());

        let loaded = load_list(&home.0);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0], prod);

        assert!(remove_server(&home.0, "prod").unwrap());
        assert!(!remove_server(&home.0, "prod").unwrap());

        let raw: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(raw["theme"], "bondi");
        assert_eq!(raw["interval_secs"], 5);
        assert_eq!(raw["servers"].as_array().unwrap().len(), 1);
        assert_eq!(raw["items"].as_array().unwrap().len(), 2);
        assert!(raw["items"].as_array().unwrap().iter().all(|i| i.get("server").and_then(Value::as_str) != Some("prod")));
    }

    #[test]
    fn servers_from_a_newer_version_survive_adding_and_removing_others() {
        let home = TempHome::new();
        let cfg = config_path(&home.0);
        fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        let newer = json!({"name": "lab", "marker": {"label": "lab", "icon": "gamepad", "color": "beige"}, "new": 1});
        fs::write(&cfg, json!({"servers": [newer]}).to_string()).unwrap();

        assert_eq!(load_list(&home.0), [ServerEntry::new("lab")]);
        assert!(!upsert_server(&home.0, ServerEntry::new("prod")).unwrap());
        assert!(remove_server(&home.0, "prod").unwrap());
        let raw: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(raw["servers"], json!([newer]));
    }

    #[test]
    fn switching_history_keeps_saved_servers() {
        use crate::settings::{Settings, save_history_settings};

        let home = TempHome::new();
        let server = ServerEntry::new("build");
        upsert_server(&home.0, server.clone()).unwrap();
        for save_history in [true, false] {
            let settings = Settings { interval_secs: 2, save_history, history_hours: 72 };
            save_history_settings(&home.0, save_history, save_history.then_some(72)).unwrap();
            assert_eq!(Settings::load(&config_path(&home.0)), settings);
            assert_eq!(load_list(&home.0), std::slice::from_ref(&server));
        }
    }

    #[test]
    fn switching_history_refuses_invalid_settings() {
        let home = TempHome::new();
        let path = config_path(&home.0);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let invalid = r#"{"history_hours":"forever","save_history":true}"#;
        fs::write(&path, invalid).unwrap();
        assert!(crate::settings::save_history_settings(&home.0, false, None).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), invalid);
    }

    #[test]
    fn a_config_that_cant_be_read_is_left_alone() {
        let home = TempHome::new();
        let cfg = config_path(&home.0);
        fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        for text in [r#"{"theme": "bondi", oops}"#, r#"{"servers": {"name": "prod"}}"#] {
            fs::write(&cfg, text).unwrap();
            assert!(upsert_server(&home.0, ServerEntry::new("lab")).is_err());
            assert_eq!(fs::read_to_string(&cfg).unwrap(), text);
        }
    }

    #[test]
    fn ssh_config_suggestions_handles_includes_wildcards_and_dedups() {
        let home = TempHome::new();
        let ssh = home.0.join(".ssh");
        fs::create_dir_all(ssh.join("config.d")).unwrap();
        fs::write(
            ssh.join("config"),
            "Include config.d/*.conf\nHost * !bastion prod staging # comment\n  User deploy\nHost *.internal web-? lab\nHost prod\n",
        )
        .unwrap();
        fs::write(ssh.join("config.d/extra.conf"), "Host gpu-box\n  HostName 10.0.0.9\n").unwrap();
        assert_eq!(ssh_config_suggestions(&home.0), vec!["gpu-box", "prod", "staging", "lab"]);
    }
}
