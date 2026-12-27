//! Builds what people install. Run it from the top of the repository.
//!
//! ```sh
//! cargo run --manifest-path bundle/Cargo.toml -- mac            # dist/SpO2.app
//! cargo run --manifest-path bundle/Cargo.toml -- mac --install  # and moves it to /Applications
//! cargo run --manifest-path bundle/Cargo.toml -- linux          # dist/spo2-linux-x86_64
//! cargo run --manifest-path bundle/Cargo.toml -- version 0.2.0  # sets the version to release next
//! cargo run --manifest-path bundle/Cargo.toml -- release        # tests, builds, signs, notarizes and drafts a release
//! ```
//!
//! docs/releasing.md has the whole process.
//!
//! Set `SIGN_IDENTITY` to choose a signing certificate. `mac` defaults to an ad-hoc signature,
//! which runs on this Mac only. `release` defaults to `Developer ID Application`.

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
/// Goes with both downloads, as some licenses ask for.
const NOTICES: &str = "bundle/third-party-notices.txt";
const DEVELOPER_ID: &str = "Developer ID Application";
/// Each crate's folder and package name.
const CRATES: [(&str, &str); 3] = [("app", "spo2"), ("engine", "spo2-engine"), ("bundle", "spo2-bundle")];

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

/// Builds a crate for others to run. Rust writes the paths of source files into a program, so this takes the
/// home folder, and with it a user name, out of them.
fn build(folder: &str, extra: &[&str]) -> Done {
    let home = env::var("HOME")?;
    let flags = format!("build.rustflags=['--remap-path-prefix={home}=~']");
    let mut args = vec!["build", "--release", "--locked", "--config", &flags];
    args.extend_from_slice(extra);
    run("cargo", &args, folder)
}

fn mac(sign: &str) -> Done {
    for folder in ["app", "engine"] {
        build(folder, &[])?;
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
    fs::copy(NOTICES, format!("{APP}/Contents/Resources/third-party-notices.txt"))?;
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
    build("engine", &["--target", LINUX])?;
    fs::create_dir_all("dist")?;
    fs::copy(format!("engine/target/{LINUX}/release/spo2"), LINUX_BIN)?;
    eprintln!("Built {LINUX_BIN}");
    Ok(())
}

/// Sets the version of every crate, in `Cargo.toml` and `Cargo.lock`.
fn set_version(new: &str) -> Done {
    if new.split('.').count() != 3 || !new.split('.').all(|part| part.parse::<u32>().is_ok()) {
        return Err(format!("{new} is not a version like 1.2.3.").into());
    }
    for (folder, package) in CRATES {
        for file in ["Cargo.toml", "Cargo.lock"] {
            let path = format!("{folder}/{file}");
            let text = fs::read_to_string(&path)?;
            let line = |version: &str| format!("name = \"{package}\"\nversion = \"{version}\"\n");
            if !text.contains(&line(VERSION)) {
                return Err(format!("{path} is not at version {VERSION} like bundle/Cargo.toml.").into());
            }
            fs::write(&path, text.replace(&line(VERSION), &line(new)))?;
        }
    }
    eprintln!("Version {VERSION} is now {new}");
    Ok(())
}

/// How `notarytool` signs in: with the App Store Connect key that the environment names, or the `spo2` keychain profile.
fn notary_login() -> Done<Vec<String>> {
    let Ok(key) = env::var("ASC_KEY_PATH") else { return Ok(vec!["--keychain-profile".into(), "spo2".into()]) };
    let key = match key.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", env::var("HOME")?),
        None => key,
    };
    let set = |name: &str| env::var(name).map_err(|_| format!("ASC_KEY_PATH is set but {name} is not."));
    Ok(vec!["--key".into(), key, "--key-id".into(), set("ASC_KEY_ID")?, "--issuer".into(), set("ASC_ISSUER_ID")?])
}

fn notarytool(args: &[&str], login: &[String]) -> Command {
    let mut command = Command::new("xcrun");
    command.arg("notarytool").args(args).args(login);
    command
}

/// Everything that would stop a release, checked before the builds. Returns the commit to release.
fn preflight(tag: &str, login: &[String]) -> Done<String> {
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
    let check = notarytool(&["history"], login).output()?;
    if !check.status.success() {
        let detail = String::from_utf8_lossy(&check.stderr);
        return Err(format!("Can't sign in to notarize. docs/releasing.md has the setup.\n{}", detail.trim()).into());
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
    let login = notary_login()?;
    let head = preflight(&tag, &login)?;
    for folder in ["engine", "app"] {
        run("cargo", &["test", "--locked"], folder)?;
    }
    linux()?;
    mac(&sign_identity(DEVELOPER_ID))?;
    run("bundle/leaks.sh", &["files", APP, LINUX_BIN], ".").map_err(|_| "The build holds private details, so nothing was uploaded.")?;
    zip_app()?;
    if !notarytool(&["submit", ZIP, "--wait"], &login).status()?.success() {
        return Err("notarytool failed".into());
    }
    run("xcrun", &["stapler", "staple", APP], ".")?;
    run("spctl", &["--assess", "--type", "execute", APP], ".")?;
    zip_app()?;
    let title = format!("SpO2 {VERSION}");
    run("gh", &["release", "create", &tag, ZIP, LINUX_BIN, NOTICES, "--target", &head, "--title", &title, "--generate-notes", "--draft"], ".")?;
    eprintln!("Drafted {tag}. Nobody else sees it yet. Check its notes and downloads, then publish it:\n  gh release edit {tag} --draft=false");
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
        ["version", new] => set_version(new),
        ["release"] => release(),
        _ => {
            eprintln!("usage: cargo run --manifest-path bundle/Cargo.toml -- mac [--install] | linux | version <x.y.z> | release");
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
