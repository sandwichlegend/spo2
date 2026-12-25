//! `spo2 servers`: the servers that other commands can ask over SSH, and what they say.

use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::Stdio;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::command::{Args, Failure, say, say_json, unknown};
use crate::install::own_path;
use crate::server_list::{MarkerColor, MarkerIcon, ServerEntry, check_name, lock, ssh_config_names};
use crate::settings::{config_path, home_dir, read_config, save_config};
use crate::ssh::{self, System, Trouble, short_reason, spo2_script};
use crate::words::{degrees, percent};

pub fn load_list(home: &Path) -> Vec<ServerEntry> {
    let config = read_config(home).unwrap_or_default();
    let servers = config.get("servers").and_then(Value::as_array).into_iter().flatten();
    let servers = servers.filter_map(|raw| ServerEntry::deserialize(raw).ok());
    servers.filter(|s| check_name(&s.name).is_ok()).map(ServerEntry::repaired).collect()
}

/// Fails unless the user added the server.
pub fn check_added(home: &Path, name: &str) -> Result<(), Failure> {
    check_name(name).map_err(Failure::misuse)?;
    if load_list(home).iter().any(|s| s.name == name) {
        return Ok(());
    }
    Err(Failure::nothing(format!("no server \"{name}\". Add it with: spo2 servers add {name}")))
}

fn is_named(raw: &Value, name: &str) -> bool { raw["name"] == name }

/// Saves a server in place of the one with its name, if any. Returns whether there was one.
fn save_server(home: &Path, entry: ServerEntry) -> io::Result<bool> {
    let _held = lock(&config_path(home))?;
    let mut config = read_config(home)?;
    let Value::Array(servers) = config.entry("servers").or_insert_with(|| json!([])) else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "\"servers\" in config.json is not a list"));
    };
    let entry = entry.repaired();
    let at = servers.iter().position(|s| is_named(s, &entry.name));
    let raw = serde_json::to_value(entry)?;
    match at {
        Some(at) => servers[at] = raw,
        None => servers.push(raw),
    }
    save_config(home, config)?;
    Ok(at.is_some())
}

/// Removes a server and the menu bar items that read from it. Returns whether there was one.
fn remove_server(home: &Path, name: &str) -> io::Result<bool> {
    let _held = lock(&config_path(home))?;
    let mut config = read_config(home)?;
    let Some(Value::Array(servers)) = config.get_mut("servers") else { return Ok(false) };
    let before = servers.len();
    servers.retain(|s| !is_named(s, name));
    if servers.len() == before {
        return Ok(false);
    }
    if let Some(Value::Array(items)) = config.get_mut("items") {
        items.retain(|item| item["server"] != name);
    }
    save_config(home, config)?;
    Ok(true)
}

fn lossy(bytes: &[u8]) -> String { String::from_utf8_lossy(bytes).into_owned() }

pub fn no_ssh(e: io::Error) -> Failure { Failure::nothing(format!("can't run ssh: {e}")) }

pub fn not_installed(name: &str) -> Failure {
    Failure::nothing(format!("spo2 isn't installed on {name}. Run: spo2 servers add {name}"))
}

/// Why `ssh` failed, for a command that doesn't ask about keys.
pub fn no_connection(name: &str, stderr: &str) -> Failure {
    Failure::nothing(match ssh::classify_ssh_error(stderr) {
        Some(Trouble::HostKeyChanged(why) | Trouble::AuthFailed(why) | Trouble::Unreachable(why)) => format!("{name}: {why}"),
        _ => format!("{name} isn't trusted yet (host key unknown). Run in a terminal: spo2 servers add {name}"),
    })
}

/// Whether this program knows the JSON of the server's.
pub fn check_schema(schema: u64, name: &str) -> Result<(), Failure> {
    match schema {
        1 => Ok(()),
        0 => Err(Failure::nothing(format!("{name} has an older spo2 (schema 0). Update spo2 on {name}."))),
        _ => Err(Failure::nothing(format!("{name} has a newer spo2 (schema {schema}). Update SpO2 on this computer."))),
    }
}

/// Has the server's `spo2` do `command` with the user's `args`. Returns its JSON with the server's
/// name added, or else its words as they are.
pub fn ask(home: &Path, name: &str, command: &str, args: &[String], json: bool) -> Result<Value, Failure> {
    let mut there = vec![command];
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--on" => _ = args.next(),
            "--all" => {}
            arg => there.push(arg),
        }
    }
    let out = ssh::remote(home, name, &spo2_script("", &there)).output().map_err(no_ssh)?;
    let (said, stderr) = (lossy(&out.stdout), lossy(&out.stderr));
    match out.status.code() {
        Some(0) => {}
        Some(255) => return Err(no_connection(name, &stderr)),
        Some(127) if stderr.contains(ssh::MISSING) => return Err(not_installed(name)),
        code => {
            let fallback = if command == "history" { "remote history failed" } else { "remote command failed" };
            let code = code.and_then(|c| c.try_into().ok()).unwrap_or(1);
            return Err(Failure { code, words: format!("{name}: {}", short_reason(&stderr, fallback)) });
        }
    }
    if !json {
        return Ok(Value::String(said));
    }
    let mut reading: Value = serde_json::from_str(&said)
        .map_err(|_| Failure::nothing(format!("{name} sent unexpected output. Update spo2 on {name}.")))?;
    if let Some(schema) = reading["schema"].as_u64() {
        check_schema(schema, name)?;
    }
    if let Some(fields) = reading.as_object_mut() {
        fields.insert("server".to_owned(), json!(name));
    }
    Ok(reading)
}

/// `spo2 now --on` and `spo2 history --on`.
pub fn tell(name: &str, command: &str, args: &[String], json: bool) -> Result<u8, Failure> {
    let home = home_dir();
    check_added(&home, name)?;
    match ask(&home, name, command, args, json)? {
        Value::String(words) => print!("{words}"),
        reading => say_json(&reading),
    }
    Ok(0)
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

#[derive(Serialize)]
struct ServersJson {
    schema: u32,
    servers: Vec<ServerEntry>,
}

/// An icon or color as `config.json` and the flags spell it.
fn word(choice: impl Serialize) -> String {
    serde_json::to_value(choice).ok().and_then(|v| Some(v.as_str()?.to_owned())).expect("choices are words")
}

fn choose<T: DeserializeOwned + Serialize>(what: &str, given: &str, all: [T; 8], also: &str) -> Result<T, Failure> {
    serde_json::from_value(given.to_ascii_lowercase().into()).map_err(|_| {
        let all = all.map(word).join(", ");
        Failure::misuse(format!("unknown {what} \"{given}\". Try {also}one of: {all}"))
    })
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
        let mut suggested = ssh_config_names(&home);
        suggested.truncate(8);
        if !suggested.is_empty() {
            say(format!("From ~/.ssh/config: {}", suggested.join(", ")));
        }
        return Ok(0);
    }
    let wide = servers.iter().map(|s| s.name.len()).max().unwrap_or(0).max(6);
    for ServerEntry { name, marker, hide_when_offline } in servers {
        let color = marker.color.map_or_else(String::new, |c| format!(", {}", word(c)));
        let hide = if hide_when_offline { " · hide quiet when offline" } else { "" };
        say(format!("{name:<wide$}  {} ({}{color}){hide}", marker.label, word(marker.icon)));
    }
    Ok(0)
}

fn ask_yes(prompt: &str) -> Result<bool, Failure> {
    let mut out = io::stdout();
    write!(out, "{prompt} [y/N] ").and_then(|()| out.flush()).ok();
    let mut line = String::new();
    io::stdin().read_line(&mut line).map_err(|e| Failure::nothing(format!("can't read answer: {e}")))?;
    Ok(matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

fn sample_words(sample: &Value) -> String {
    let number = |key: &str| sample[key].as_f64().map(|v| v as f32);
    let memory = number("memory_used").zip(number("memory_total").filter(|&total| total > 0.0));
    let words = [
        number("cpu_usage").map(|v| format!(" · CPU {}", percent(v))),
        memory.map(|(used, total)| format!(" · memory {}", percent(used / total * 100.0))),
        number("cpu_temp").map(|v| format!(" · {}", degrees(v))),
    ];
    words.into_iter().flatten().collect()
}

fn add(rest: &[String]) -> Result<u8, Failure> {
    let (mut name, mut label, mut icon, mut color) = (None, None, None, None);
    let mut args = Args::new(rest);
    while let Some(arg) = args.next() {
        match arg {
            "--label" => label = Some(args.value(arg)?),
            "--icon" => icon = Some(choose("icon", args.value(arg)?, MarkerIcon::ALL, "")?),
            "--color" => {
                let given = args.value(arg)?;
                let none = given.eq_ignore_ascii_case("none");
                color = Some(if none { None } else { Some(choose("color", given, MarkerColor::ALL, "none or ")?) });
            }
            _ if arg.starts_with('-') => return Err(unknown(arg)),
            _ if name.is_none() => name = Some(arg),
            _ => return Err(Failure::misuse("give one server name: spo2 servers add NAME")),
        }
    }
    let name = name.ok_or_else(|| Failure::misuse("give a server name: spo2 servers add NAME"))?;
    check_name(name).map_err(Failure::misuse)?;

    let home = home_dir();
    let version = env!("CARGO_PKG_VERSION");
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    let (mut trusted, mut installed, mut setup_said) = (false, false, String::new());
    let (hello, sample) = loop {
        let may_install = interactive && !installed;
        let ssh = ssh::stream(&home, name, &["--once"]).spawn();
        let ssh = ssh.map_err(|e| Failure::nothing(format!("{name}: can't run ssh: {e}")))?;
        match ssh::probe::<Value>(&home, name, ssh) {
            Ok((hello, sample)) => {
                let theirs = &hello.version;
                let ask = format!("{name} has spo2 {theirs} (this computer has {version}). Update it over SSH?");
                if !may_install || !hello.is_outdated() || !ask_yes(&ask)? {
                    break (hello, sample);
                }
                say(format!("Updated {name} to {}.", install(&home, name, &hello.system)?));
                installed = true;
            }
            Err(Trouble::Untrusted(key)) => {
                if !interactive || trusted {
                    return Err(Failure::nothing(format!(
                        "{name} isn't trusted yet (unknown host key).\n{}\nRun spo2 servers add {name} in a terminal to trust it.",
                        key.fingerprint
                    )));
                }
                say(format!("First contact with {name}. Server fingerprint:"));
                for line in key.fingerprint.lines() {
                    say(format!("  {line}"));
                }
                if !ask_yes(&format!("Trust {name}?"))? {
                    return Err(Failure::nothing(format!("not trusted; {name} was not added")));
                }
                key.trust().map_err(|e| Failure::nothing(format!("can't save {}: {e}", key.known_hosts.display())))?;
                trusted = true;
            }
            Err(Trouble::HostKeyChanged(why) | Trouble::AuthFailed(why) | Trouble::Unreachable(why)) => {
                return Err(Failure::nothing(format!("{name}: {why}")));
            }
            Err(Trouble::MissingSpo2(system)) => {
                if !may_install {
                    return Err(Failure::nothing(format!(
                        "spo2 isn't installed on {name} ({system}). Run spo2 servers add {name} in a terminal to copy and set it up."
                    )));
                }
                if !ask_yes(&format!("spo2 isn't installed on {name} ({system}). Copy it over SSH and set it up?"))? {
                    return Err(Failure::nothing(format!("spo2 was not installed; {name} was not added")));
                }
                say(format!("Installed {} on {name}.", install(&home, name, &system)?));
                if system.is_linux() {
                    setup_said = offer_history(&home, name)?;
                }
                installed = true;
            }
            Err(Trouble::VersionMismatch { system, update_remote, reason }) => {
                if !update_remote || !may_install {
                    return Err(Failure::nothing(reason));
                }
                say(reason);
                if !ask_yes(&format!("Copy spo2 {version} to {name} over SSH?"))? {
                    return Err(Failure::nothing(format!("spo2 on {name} was left alone")));
                }
                say(format!("Updated {name} to {}.", install(&home, name, &system)?));
                installed = true;
            }
        }
    };

    let known = load_list(&home).into_iter().find(|s| s.name == name);
    let mut entry = known.unwrap_or_else(|| ServerEntry::new(name));
    let marker = &mut entry.marker;
    if let Some(label) = label {
        marker.label = label.to_owned();
    }
    marker.icon = icon.unwrap_or(marker.icon);
    marker.color = color.unwrap_or(marker.color);
    let about = format!("(marker: {}, {}){}", marker.label, word(marker.icon), sample.as_ref().map_or_else(String::new, sample_words));
    let existed = save_server(&home, entry).map_err(|e| Failure::nothing(format!("can't save server list: {e}")))?;
    say(format!("{} {name} {about}", if existed { "Updated" } else { "Added" }));
    // Turning history on there says it too.
    if let Some(step) = hello.power_step.filter(|step| !setup_said.contains(step.as_str())) {
        say(format!("Power on {name} needs one more step. Run this on {name}:"));
        say(step);
    }
    Ok(0)
}

/// Copies this version of `spo2` to a server. Returns what that calls itself.
fn install(home: &Path, name: &str, system: &System) -> Result<String, Failure> {
    let mac = if cfg!(all(target_os = "macos", target_arch = "aarch64")) { own_path().ok() } else { None };
    let binary = ssh::binary_for(system, mac).map_err(Failure::nothing)?;
    let mut ssh = ssh::remote(home, name, &ssh::install_script(binary.len()));
    let mut ssh = ssh.stdin(Stdio::piped()).spawn().map_err(no_ssh)?;
    let sent = ssh.stdin.take().expect("piped").write_all(&binary);
    sent.map_err(|e| Failure::nothing(format!("can't send spo2 to {name}: {e}")))?;
    let out = ssh.wait_with_output();
    let out = out.map_err(|e| Failure::nothing(format!("installing spo2 on {name} failed: {e}")))?;
    if !out.status.success() {
        let why = short_reason(&lossy(&out.stderr), "remote install failed");
        return Err(Failure::nothing(format!("couldn't install spo2 on {name}: {why}")));
    }
    Ok(lossy(&out.stdout).trim().to_owned())
}

/// Returns what the server said when history went on.
fn offer_history(home: &Path, name: &str) -> Result<String, Failure> {
    if !ask_yes(&format!("Keep 24 hours of history on {name} as a background service?"))? {
        return Ok(String::new());
    }
    let why = match ssh::remote(home, name, &spo2_script("", &["history", "on"])).output() {
        Ok(out) if out.status.success() => {
            let said = lossy(&out.stdout).trim().to_owned();
            say(Some(&said).filter(|said| !said.is_empty()).unwrap_or(&format!("History enabled on {name}.")));
            return Ok(said);
        }
        Ok(out) => short_reason(&lossy(&out.stderr), "couldn't turn history on"),
        Err(e) => format!("can't run ssh: {e}"),
    };
    say(format!("note: couldn't enable history on {name}: {why}"));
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
    check_name(name).map_err(Failure::misuse)?;
    let home = home_dir();
    if !remove_server(&home, name).map_err(|e| Failure::nothing(format!("can't update server list: {e}")))? {
        return Err(Failure::nothing(format!("no server \"{name}\"")));
    }
    say(format!("Removed {name}."));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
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
        assert!(!save_server(&home.0, prod.clone()).unwrap());
        assert!(!save_server(&home.0, ServerEntry::new("lab")).unwrap());
        assert!(save_server(&home.0, prod.clone()).unwrap());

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
        assert!(!save_server(&home.0, ServerEntry::new("prod")).unwrap());
        assert!(remove_server(&home.0, "prod").unwrap());
        let raw: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(raw["servers"], json!([newer]));
    }

    #[test]
    fn switching_history_keeps_saved_servers() {
        use crate::settings::{Settings, save_history_settings};

        let home = TempHome::new();
        let server = ServerEntry::new("build");
        save_server(&home.0, server.clone()).unwrap();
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
            assert!(save_server(&home.0, ServerEntry::new("lab")).is_err());
            assert_eq!(fs::read_to_string(&cfg).unwrap(), text);
        }
    }
}
