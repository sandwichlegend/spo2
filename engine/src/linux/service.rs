//! `spo2 history on` and `off`. With no app there, this writes the settings, and systemd runs the
//! server under the user's own account.

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::json;

use super::system::{Sampler, data_dir};
use crate::command::{Args, Failure, say, unknown};
use crate::history::Store;
use crate::install::own_path;
use crate::settings::{LONGEST_HISTORY, Settings, config_path, home_dir, remove_if_exists, replace};

const UNIT: &str = "spo2.service";

pub const POWER_STEP: &str = r#"  echo 'SUBSYSTEM=="powercap", KERNEL=="intel-rapl:*", ACTION=="add", RUN+="/bin/chown '"$(id -un)"' /sys%p/energy_uj"' | sudo tee /etc/udev/rules.d/70-spo2.rules
  sudo udevadm control --reload && sudo udevadm trigger --action=add --subsystem-match=powercap"#;

pub fn history_switch(on: bool, rest: &[String]) -> Result<u8, Failure> {
    let home = home_dir();
    let mut settings = Settings::load(&config_path(&home));
    let mut args = Args::new(rest);
    while let Some(flag) = args.next() {
        if !on || flag != "--keep" {
            return Err(unknown(flag));
        }
        let hours = args.time_raw(flag)?.0.as_secs_f64() / 3600.0;
        if hours > f64::from(LONGEST_HISTORY) {
            return Err(Failure::misuse(format!("--keep goes up to {}d", LONGEST_HISTORY / 24)));
        }
        settings.history_hours = hours.ceil() as u32;
    }
    settings.save_history = on;
    if on { switch_on(&home, settings)? } else { switch_off(&home, settings)? }
    Ok(0)
}

fn unit_path(home: &Path) -> PathBuf { home.join(".config/systemd/user").join(UNIT) }

/// systemd reads `%` and `$` in a command as its own, and quotes keep a path with spaces whole.
fn unit_text(exe: &str) -> String {
    let path = exe.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$");
    format!(
        "[Unit]\nDescription=SpO2 server\n\n[Service]\nExecStart=\"{path}\" serve\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n"
    )
}

fn write(path: &Path, text: &str) -> Result<(), Failure> {
    replace(path, text.as_bytes(), 0o644).map_err(|e| Failure::nothing(format!("can't write {}: {e}", path.display())))
}

fn save_settings(home: &Path, s: Settings) -> Result<(), Failure> {
    let config = json!({"interval_secs": s.interval_secs, "save_history": s.save_history, "history_hours": s.history_hours});
    write(&config_path(home), &format!("{config:#}\n"))
}

/// Runs a system tool. The error is what it said.
fn tool(program: &str, args: &[&str]) -> Result<(), String> {
    let done = Command::new(program).args(args).output().map_err(|e| format!("{program}: {e}"))?;
    if done.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&done.stderr).trim().to_owned()) }
}

/// Ends the server that runs now, whoever started it, and waits until its lock is free. Otherwise
/// one started by hand would keep its old settings, and systemd's would find the lock taken.
fn end_server(home: &Path) -> Result<(), Failure> {
    let folder = data_dir(home);
    // The server drops a client that hangs up, unread words and all, so stay until it has gone.
    let Ok(mut server) = UnixStream::connect(folder.join("server.sock")) else { return Ok(()) };
    server
        .write_all(b"{\"type\":\"quit\"}\n")
        .map_err(|_| Failure::nothing("can't reach the server that is running"))?;
    for _ in 0..50 {
        if File::open(folder.join("server.lock")).is_ok_and(|lock| lock.try_lock().is_ok()) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(Failure::nothing("a server is still running and didn't stop when asked"))
}

fn switch_on(home: &Path, settings: Settings) -> Result<(), Failure> {
    let exe = own_path()?.to_string_lossy().into_owned();
    save_settings(home, settings)?;
    write(&unit_path(home), &unit_text(&exe))?;
    end_server(home)?;
    // One whose program had moved may have failed too often for systemd to start it again.
    tool("systemctl", &["--user", "reset-failed", UNIT]).ok();
    for step in [&["daemon-reload"][..], &["enable", UNIT], &["restart", UNIT]] {
        tool("systemctl", &[&["--user"], step].concat()).map_err(|why| {
            Failure::nothing(format!(
                "history is on, but systemd didn't start the server: {why}\nTo record without systemd, keep this running: {exe} serve"
            ))
        })?;
    }
    let kept = match settings.history_hours {
        1 => "an hour".to_owned(),
        h if h > 24 && h % 24 == 0 => format!("{} days", h / 24),
        h => format!("{h} hours"),
    };
    say(format!("Recording. It keeps {kept} and starts with the computer."));
    if tool("loginctl", &["enable-linger"]).is_err() {
        say("It stops when you log out, though. To let it keep going:\n  sudo loginctl enable-linger \"$(id -un)\"");
    }
    tell_power_step();
    Ok(())
}

fn switch_off(home: &Path, settings: Settings) -> Result<(), Failure> {
    save_settings(home, settings)?;
    let unit = unit_path(home);
    if unit.exists() {
        tool("systemctl", &["--user", "disable", "--now", UNIT])
            .map_err(|why| Failure::nothing(format!("the server may still be running: {why}")))?;
        remove_if_exists(&unit).map_err(|e| Failure::nothing(format!("can't remove {}: {e}", unit.display())))?;
        tool("systemctl", &["--user", "daemon-reload"]).ok();
    }
    end_server(home)?;
    Store::new(&data_dir(home))
        .delete()
        .map_err(|e| Failure::nothing(format!("can't delete the saved history: {e}")))?;
    say("History is off, and nothing saved is left.");
    Ok(())
}

pub fn power_step_needed(sample: &crate::snapshot::Snapshot) -> Option<&'static str> {
    let counter = Path::new("/sys/class/powercap/intel-rapl:0/energy_uj");
    if !counter.exists() || fs::read(counter).is_ok() || sample.system_watts.is_finite() {
        return None;
    }
    Some(POWER_STEP)
}

/// Only root may read the processor's energy counter, unless told otherwise after every boot.
/// Says how, where nothing else gives the power.
pub fn tell_power_step() {
    if let Some(step) = power_step_needed(&Sampler::new().sample(false)) {
        say("Power needs one more step, as only root may read it. This lets your account, now and after each boot:");
        say(step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_survives_systemds_own_quoting() {
        assert!(unit_text("/home/a b/100%/spo2").contains("ExecStart=\"/home/a b/100%%/spo2\" serve\n"));
    }
}
