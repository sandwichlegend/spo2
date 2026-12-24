//! Builds what people install. Run it from the top of the repository.
//!
//! ```sh
//! cargo run --manifest-path bundle/Cargo.toml -- mac            # dist/SpO2.app
//! cargo run --manifest-path bundle/Cargo.toml -- mac --install  # and moves it to /Applications
//! cargo run --manifest-path bundle/Cargo.toml -- linux          # dist/spo2-linux-x86_64
//! cargo run --manifest-path bundle/Cargo.toml -- release        # builds, signs, notarizes and publishes
//! ```
//!
//! Set `SIGN_IDENTITY` to choose a signing certificate. `mac` defaults to an ad-hoc signature,
//! which runs on this Mac only. `release` defaults to `Developer ID Application` and notarizes
//! with the `spo2` keychain profile.

mod icon;

use std::error::Error;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::thread::sleep;
use std::time::Duration;
use std::{env, fs};

type Done<T = ()> = Result<T, Box<dyn Error>>;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const APP: &str = "dist/SpO2.app";
const ZIP: &str = "dist/SpO2.zip";
const INSTALLED: &str = "/Applications/SpO2.app";
const STAGED: &str = "/Applications/.SpO2-new.app";
const LINUX: &str = "x86_64-unknown-linux-musl";
const LINUX_BIN: &str = "dist/spo2-linux-x86_64";
const DEVELOPER_ID: &str = "Developer ID Application";

fn run(program: &str, args: &[&str], folder: &str) -> Done {
    let status = Command::new(program).args(args).current_dir(folder).status().map_err(|e| format!("can't run {program}: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{program} failed").into()) }
}

fn output(program: &str, args: &[&str]) -> Done<String> {
    let out = Command::new(program).args(args).output().map_err(|e| format!("can't run {program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8(out.stdout)?)
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        if err.is_empty() { Err(format!("{program} failed").into()) } else { Err(format!("{program} failed: {err}").into()) }
    }
}

fn remove(path: &str) -> Done {
    if Path::new(path).exists() { Ok(fs::remove_dir_all(path)?) } else { Ok(()) }
}

fn sign_identity(default: &str) -> String {
    env::var("SIGN_IDENTITY").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_owned())
}

fn codesign(sign: &str, extra: &[&str], target: &str) -> Done {
    let mut args = vec!["--force", "--options", "runtime"];
    if sign != "-" {
        args.push("--timestamp");
    }
    args.extend_from_slice(extra);
    args.extend(["--sign", sign, target]);
    run("codesign", &args, ".")
}

fn mac(sign: &str) -> Done {
    for folder in ["app", "engine"] {
        run("cargo", &["build", "--release", "--locked"], folder)?;
    }
    remove(APP)?;
    for folder in ["MacOS", "Helpers", "Resources"] {
        fs::create_dir_all(format!("{APP}/Contents/{folder}"))?;
    }
    let helper = format!("{APP}/Contents/Helpers/spo2");
    let plist = fs::read_to_string("bundle/Info.plist")?.replace("<string>VERSION</string>", &format!("<string>{VERSION}</string>"));
    fs::write(format!("{APP}/Contents/Info.plist"), plist)?;
    fs::copy("app/target/release/spo2", format!("{APP}/Contents/MacOS/SpO2"))?;
    fs::copy("engine/target/release/spo2", &helper)?;
    if Path::new(LINUX_BIN).is_file() {
        fs::copy(LINUX_BIN, format!("{APP}/Contents/Resources/spo2-linux-x86_64"))?;
    }

    let icons = "dist/SpO2.iconset";
    remove(icons)?;
    icon::write(Path::new(icons))?;
    run("iconutil", &["--convert", "icns", "--output", &format!("{APP}/Contents/Resources/SpO2.icns"), icons], ".")?;
    remove(icons)?;

    codesign(sign, &["--identifier", "dev.spo2.server"], &helper)?;
    codesign(sign, &[], APP)?;
    run("codesign", &["--verify", "--strict", APP], ".")?;
    eprintln!("Built {APP}");
    Ok(())
}

/// The processes running `path`, the full path of an executable.
fn running(path: &str) -> Done<Vec<i32>> {
    let done = Command::new("pgrep").args(["-f", &format!("^{path}( |$)")]).output().map_err(|e| format!("can't run pgrep: {e}"))?;
    match done.status.code() {
        Some(0) => Ok(String::from_utf8(done.stdout)?.lines().map(str::parse).collect::<Result<_, _>>()?),
        // Nothing matches.
        Some(1) => Ok(Vec::new()),
        _ => Err("pgrep failed".into()),
    }
}

fn signal(pid: i32, signal: i32) -> bool {
    // SAFETY: takes two numbers.
    unsafe { libc::kill(pid, signal) == 0 }
}

/// Quits SpO2, replaces the installed app with the build and reopens SpO2 if it was running.
/// Only the installed copy and this build quit. One running from anywhere else is somebody's test.
fn install() -> Done {
    let built = env::current_dir()?.join(APP);
    let mut pids = Vec::new();
    for app in [Path::new(INSTALLED), &built] {
        pids.extend(running(&format!("{}/Contents/MacOS/SpO2", app.display()))?);
    }
    let was_running = !pids.is_empty();
    // A copy that quit on its own meanwhile is fine.
    pids.iter().for_each(|pid| _ = signal(*pid, libc::SIGTERM));
    for _ in 0..50 {
        pids.retain(|pid| signal(*pid, 0));
        if pids.is_empty() {
            break;
        }
        sleep(Duration::from_millis(200));
    }
    if !pids.is_empty() {
        return Err(format!("SpO2 did not quit, so {INSTALLED} is unchanged").into());
    }
    // The old app goes only once the new one is whole beside it. mv, not rename, as the checkout may
    // be on another volume.
    remove(STAGED)?;
    run("mv", &[APP, STAGED], ".")?;
    remove(INSTALLED)?;
    fs::rename(STAGED, INSTALLED)?;
    eprintln!("Installed {INSTALLED}");
    if was_running { run("open", &["-g", INSTALLED], ".") } else { Ok(()) }
}

/// One static file for any x86-64 Linux. `engine/.cargo/config.toml` names the linker.
fn linux() -> Done {
    run("cargo", &["build", "--release", "--locked", "--target", LINUX], "engine")?;
    fs::create_dir_all("dist")?;
    fs::copy(format!("engine/target/{LINUX}/release/spo2"), LINUX_BIN)?;
    eprintln!("Built {LINUX_BIN}");
    Ok(())
}

/// Everything that would stop a release, checked before the builds. Returns the commit to release.
fn preflight(tag: &str) -> Done<String> {
    let version = format!("version = \"{VERSION}\"");
    for path in ["app/Cargo.toml", "engine/Cargo.toml"] {
        if !fs::read_to_string(path)?.lines().any(|line| line == version) {
            return Err(format!("{path} is not at version {VERSION} like bundle/Cargo.toml.").into());
        }
    }
    if !output("git", &["status", "--porcelain"])?.trim().is_empty() {
        return Err("Working tree is not clean. Commit or stash changes before releasing.".into());
    }
    run("git", &["fetch", "origin", "main"], ".").map_err(|_| "Could not fetch origin/main.")?;
    let head = output("git", &["rev-parse", "HEAD"])?.trim().to_owned();
    let origin_main = output("git", &["rev-parse", "origin/main"])?.trim().to_owned();
    if head != origin_main {
        return Err("HEAD does not match origin/main. Switch to an up-to-date main branch before releasing.".into());
    }
    let check = Command::new("gh").args(["release", "view", tag]).output().map_err(|e| format!("can't run gh: {e}"))?;
    if check.status.success() {
        return Err(format!("Release {tag} already exists on GitHub.").into());
    }
    let stderr = String::from_utf8_lossy(&check.stderr);
    if check.status.code() != Some(1) || stderr.trim() != "release not found" {
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("Could not check GitHub for release {tag}.").into()
        } else {
            format!("Could not check GitHub for release {tag}: {detail}").into()
        });
    }
    Ok(head)
}

fn zip_app() -> Done {
    if Path::new(ZIP).exists() {
        fs::remove_file(ZIP)?;
    }
    run("ditto", &["-c", "-k", "--keepParent", APP, ZIP], ".")
}

fn release() -> Done {
    let tag = format!("v{VERSION}");
    let head = preflight(&tag)?;
    linux()?;
    mac(&sign_identity(DEVELOPER_ID))?;
    zip_app()?;
    run("xcrun", &["notarytool", "submit", ZIP, "--keychain-profile", "spo2", "--wait"], ".")?;
    run("xcrun", &["stapler", "staple", APP], ".")?;
    run("spctl", &["--assess", "--type", "execute", APP], ".")?;
    zip_app()?;
    let title = format!("SpO2 {VERSION}");
    run("gh", &["release", "create", &tag, ZIP, LINUX_BIN, "--target", &head, "--title", &title, "--generate-notes"], ".")?;
    eprintln!("Published {tag}");
    Ok(())
}

fn main() -> ExitCode {
    if !Path::new("bundle/Info.plist").exists() {
        eprintln!("Run this from the top of the repository.");
        return ExitCode::from(2);
    }
    let args: Vec<String> = env::args().skip(1).collect();
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["mac"] => mac(&sign_identity("-")),
        ["mac", "--install"] => mac(&sign_identity("-")).and_then(|()| install()),
        ["linux"] => linux(),
        ["release"] => release(),
        _ => {
            eprintln!("usage: cargo run --manifest-path bundle/Cargo.toml -- mac [--install] | linux | release");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}
