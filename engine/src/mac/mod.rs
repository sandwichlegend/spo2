//! macOS: what `machine.rs` lists, and starting at login through launchd.

mod apple;
mod network;
mod process;
mod report;
mod sample;
mod smc;

use std::path::{Path, PathBuf};

pub use apple::short_time;
pub use network::Follower;
pub use process::{Watch, pipes, process, processes};
pub use sample::Sampler;

use crate::settings::{remove_if_exists, replace};
use crate::snapshot::Snapshot;

const LOGIN_LABEL: &str = "dev.spo2.server";
/// The app's `CFBundleIdentifier`. Without it, Login Items names the signing certificate's owner.
const APP_ID: &str = "dev.spo2.SpO2";

/// Reading the power takes no permission here.
pub fn power_step_needed(_: &Snapshot) -> Option<&'static str> { None }

pub fn data_dir(home: &Path) -> PathBuf { home.join("Library/Application Support/SpO2") }

/// Keeps the login agent in step with `on` and `exe`. Never calls `launchctl`, as the file only
/// matters at the next login.
pub fn start_at_login(home: &Path, exe: &Path, on: bool) {
    let path = home.join(format!("Library/LaunchAgents/{LOGIN_LABEL}.plist"));
    let done = if on {
        let want = login_agent(&exe.to_string_lossy());
        if std::fs::read_to_string(&path).is_ok_and(|text| text == want) {
            return;
        }
        replace(&path, want.as_bytes(), 0o644)
    } else {
        remove_if_exists(&path)
    };
    if let Err(e) = done {
        eprintln!("spo2: can't update {}: {e}", path.display());
    }
}

fn login_agent(exe: &str) -> String {
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LOGIN_LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{exe}</string>
		<string>serve</string>
	</array>
	<key>AssociatedBundleIdentifiers</key>
	<string>{APP_ID}</string>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
</dict>
</plist>
"#
    )
}
