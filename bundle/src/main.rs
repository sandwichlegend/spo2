//! Builds what people install. Run it from the top of the repository.
//!
//! ```sh
//! cargo run --manifest-path bundle/Cargo.toml -- mac            # dist/SpO2.app
//! cargo run --manifest-path bundle/Cargo.toml -- mac --install  # and moves it to /Applications
//! cargo run --manifest-path bundle/Cargo.toml -- linux          # dist/spo2-linux-x86_64
//! ```
//!
//! Set `SIGN_IDENTITY` to sign the app with a certificate. The default is an ad-hoc signature, which
//! runs on this Mac but not past Gatekeeper on another one.

mod icon;

use std::error::Error;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::thread::sleep;
use std::time::Duration;
use std::{env, fs};

type Done<T = ()> = Result<T, Box<dyn Error>>;

const APP: &str = "dist/SpO2.app";
const INSTALLED: &str = "/Applications/SpO2.app";
const STAGED: &str = "/Applications/.SpO2-new.app";
const LINUX: &str = "x86_64-unknown-linux-musl";

fn run(program: &str, args: &[&str], folder: &str) -> Done {
    let status = Command::new(program).args(args).current_dir(folder).status().map_err(|e| format!("can't run {program}: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{program} failed").into()) }
}

fn remove(path: &str) -> Done {
    if Path::new(path).exists() { Ok(fs::remove_dir_all(path)?) } else { Ok(()) }
}

fn mac() -> Done {
    let sign = env::var("SIGN_IDENTITY").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "-".to_owned());
    for folder in ["app", "engine"] {
        run("cargo", &["build", "--release", "--locked"], folder)?;
    }
    remove(APP)?;
    for folder in ["MacOS", "Helpers", "Resources"] {
        fs::create_dir_all(format!("{APP}/Contents/{folder}"))?;
    }
    let helper = format!("{APP}/Contents/Helpers/spo2");
    fs::copy("bundle/Info.plist", format!("{APP}/Contents/Info.plist"))?;
    fs::copy("app/target/release/spo2", format!("{APP}/Contents/MacOS/SpO2"))?;
    fs::copy("engine/target/release/spo2", &helper)?;

    let icons = "dist/SpO2.iconset";
    remove(icons)?;
    icon::write(Path::new(icons))?;
    run("iconutil", &["--convert", "icns", "--output", &format!("{APP}/Contents/Resources/SpO2.icns"), icons], ".")?;
    remove(icons)?;

    run("codesign", &["--force", "--options", "runtime", "--identifier", "dev.spo2.server", "--sign", &sign, &helper], ".")?;
    run("codesign", &["--force", "--options", "runtime", "--sign", &sign, APP], ".")?;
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
    fs::copy(format!("engine/target/{LINUX}/release/spo2"), "dist/spo2-linux-x86_64")?;
    eprintln!("Built dist/spo2-linux-x86_64");
    Ok(())
}

fn main() -> ExitCode {
    if !Path::new("bundle/Info.plist").exists() {
        eprintln!("Run this from the top of the repository.");
        return ExitCode::from(2);
    }
    let args: Vec<String> = env::args().skip(1).collect();
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["mac"] => mac(),
        ["mac", "--install"] => mac().and_then(|()| install()),
        ["linux"] => linux(),
        _ => {
            eprintln!("usage: cargo run --manifest-path bundle/Cargo.toml -- mac [--install] | linux");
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
