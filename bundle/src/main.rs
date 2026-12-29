//! Builds what people install. Run it from the top of the repository.
//!
//! ```sh
//! cargo run --manifest-path bundle/Cargo.toml -- mac            # dist/SpO2.app
//! cargo run --manifest-path bundle/Cargo.toml -- mac --install  # and moves it to /Applications
//! cargo run --manifest-path bundle/Cargo.toml -- linux          # dist/spo2-linux-x86_64
//! cargo run --manifest-path bundle/Cargo.toml -- ios            # dist/SpO2.ipa, for TestFlight
//! cargo run --manifest-path bundle/Cargo.toml -- ios --sim      # dist/ios/Payload/SpO2.app, for the simulator
//! cargo run --manifest-path bundle/Cargo.toml -- version 0.2.0  # sets the version to release next
//! cargo run --manifest-path bundle/Cargo.toml -- release        # tests, builds, signs, notarizes and drafts a release
//! ```
//!
//! docs/releasing.md has the whole process.
//!
//! Set `SIGN_IDENTITY` to choose a signing certificate. `mac` defaults to an ad-hoc signature,
//! which runs on this Mac only. `release` defaults to `Developer ID Application`.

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
const PHONE_APP: &str = "dist/ios/Payload/SpO2.app";
const WIDGETS: &str = "dist/ios/Payload/SpO2.app/PlugIns/SpO2Widgets.appex";
const ALERTS: &str = "dist/ios/Payload/SpO2.app/PlugIns/SpO2Alerts.appex";
const IPA: &str = "dist/SpO2.ipa";
/// The widgets and the alerts have this and a word more.
const PHONE_ID: &str = "com.sandwichlegend.spo2";
/// The oldest iOS that has all that the widgets use.
const IOS: &str = "17.0";
/// `bundle/Info.plist` has it too.
const MACOS: &str = "13.0";
/// Goes with both downloads, as some licenses ask for.
const NOTICES: &str = "bundle/third-party-notices.txt";
const DEVELOPER_ID: &str = "Developer ID Application";
/// Each crate's folder and package name.
const CRATES: [(&str, &str); 4] = [("app", "spo2"), ("engine", "spo2-engine"), ("ios", "spo2-ios"), ("bundle", "spo2-bundle")];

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

/// Puts `design/SpO2.icon` into an app, with all its looks, and `others` that the user can choose instead. `partial` is where to write what Info.plist says of it.
fn icon(folder: &str, platform: &str, oldest: &str, device: &str, others: &[&str], partial: &str) -> Done {
    // Whole paths, as actool leaves a helper running that takes others from where it was first started.
    let here = env::current_dir()?;
    let whole = |path: &str| here.join(path).display().to_string();
    let (main, folder, partial) = (whole("design/SpO2.icon"), whole(folder), whole(partial));
    let mut args = vec!["actool", &main, "--compile", &folder, "--app-icon", "SpO2", "--output-partial-info-plist", &partial];
    args.extend(["--platform", platform, "--minimum-deployment-target", oldest, "--target-device", device]);
    let files: Vec<String> = others.iter().map(|name| whole(&format!("design/{name}.icon"))).collect();
    args.extend(files.iter().zip(others).flat_map(|(file, name)| [file, "--alternate-app-icon", name]));
    output("xcrun", &args).map(drop)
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

    let resources = format!("{APP}/Contents/Resources");
    if output("xcrun", &["--find", "actool"]).is_ok() {
        icon(&resources, "macosx", MACOS, "mac", &[], "dist/icon.plist")?;
        fs::remove_file("dist/icon.plist")?;
    } else {
        // Only Xcode has it, not its command line tools. This is the same icon without its dark, tinted and clear looks.
        fs::copy("bundle/SpO2.icns", format!("{resources}/SpO2.icns"))?;
    }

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

/// The SDK that a build is for.
struct Sdk {
    platform: &'static str,
    /// As the App Intents tool calls it.
    triple: String,
    path: String,
}

/// Compiles some of `ios/swift` as one module, and writes what iOS reads about its App Intents beside the result.
/// `out` is the program, or a library if it ends in `.a`.
fn swift(sdk: &Sdk, module: &str, files: &[&str], out: &str, link: &[&str], app: &str) -> Done {
    let files: Vec<String> = files.iter().map(|file| format!("ios/swift/{file}.swift")).collect();
    let work = format!("dist/ios/{module}");
    fs::create_dir_all(&work)?;
    let (consts, protocols) = (format!("{work}/consts.json"), format!("{work}/protocols.json"));
    // The App Intents tool learns the values of these types' constants from the compiler, as in Xcode.
    let wanted = ["AppIntent", "EntityQuery", "AppEntity", "TransientAppEntity", "AppEnum", "AppShortcutProviding", "AppShortcutsProvider", "AnyResolverProviding", "AppIntentsPackage", "DynamicOptionsProvider"];
    fs::write(&protocols, format!("{wanted:?}"))?;
    let mut args = vec!["--sdk", sdk.platform, "swiftc", "-O", "-wmo", "-parse-as-library", "-swift-version", "5", "-target", &sdk.triple, "-module-name", module];
    args.extend(["-import-objc-header", "ios/swift/spo2.h", "-emit-const-values-path", &consts, "-Xfrontend", "-const-gather-protocols-file", "-Xfrontend", &protocols, "-o", out]);
    args.extend(link);
    args.extend(files.iter().map(String::as_str));
    run("xcrun", &args, ".")?;

    let here = env::current_dir()?;
    let list = |name: &str, paths: &[String]| -> Done<String> {
        let list = format!("{work}/{name}");
        fs::write(&list, paths.iter().map(|path| format!("{}\n", here.join(path).display())).collect::<String>())?;
        Ok(list)
    };
    let (sources, values) = (list("sources", &files)?, list("values", &[consts])?);
    let xcode = output("xcodebuild", &["-version"])?;
    let toolchain = output("xcode-select", &["-p"])?.trim().to_owned() + "/Toolchains/XcodeDefault.xctoolchain";
    output("xcrun", &["appintentsmetadataprocessor", "--toolchain-dir", &toolchain, "--module-name", module, "--sdk-root", &sdk.path, "--xcode-version", xcode.split_whitespace().last().unwrap_or_default(), "--platform-family", "iOS", "--deployment-target", IOS, "--target-triple", &sdk.triple, "--source-file-list", &sources, "--swift-const-vals-list", &values, "--output", app, "--force"])?;
    // Only the alerts have none.
    if app == ALERTS || Path::new(app).join("Metadata.appintents").is_dir() { Ok(()) } else { Err(format!("{module} has no App Intents metadata").into()) }
}

/// What a profile allows, for a program that shares the app's keychain items.
fn entitlements(profile: &str, name: &str) -> Done<String> {
    let (whole, allowed) = (format!("dist/ios/{name}-profile.plist"), format!("dist/ios/{name}-entitlements.plist"));
    run("security", &["cms", "-D", "-i", profile, "-o", &whole], ".")?;
    run("plutil", &["-extract", "Entitlements", "xml1", "-o", &allowed, &whole], ".")?;
    let team = output("plutil", &["-extract", "com\\.apple\\.developer\\.team-identifier", "raw", &allowed])?;
    // The profile allows every group of the team. The first is where the app's own items go, so both have it.
    run("plutil", &["-replace", "keychain-access-groups", "-json", &format!("[\"{}.{PHONE_ID}\"]", team.trim()), &allowed], ".")?;
    Ok(allowed)
}

/// The iPhone app, its widgets and what words its alerts. TestFlight takes ones signed for the App Store, so that needs
/// the profiles that `IOS_PROFILE`, `IOS_WIDGETS_PROFILE` and `IOS_ALERTS_PROFILE` name.
fn ios(simulator: bool) -> Done {
    let (target, platform, name) =
        if simulator { ("aarch64-apple-ios-sim", "iphonesimulator", "iPhoneSimulator") } else { ("aarch64-apple-ios", "iphoneos", "iPhoneOS") };
    let profile = |name: &str| env::var(name).map_err(|_| format!("Set {name} to an App Store provisioning profile."));
    let profiles = if simulator { None } else { Some([profile("IOS_ALERTS_PROFILE")?, profile("IOS_WIDGETS_PROFILE")?, profile("IOS_PROFILE")?]) };
    let sdk = |what: &str| output("xcrun", &["--sdk", platform, what]).map(|value| value.trim().to_owned());
    let (version, sdk_build) = (sdk("--show-sdk-version")?, sdk("--show-sdk-build-version")?);
    let kit = Sdk { platform, triple: format!("arm64-apple-ios{IOS}{}", if simulator { "-simulator" } else { "" }), path: sdk("--show-sdk-path")? };

    remove("dist/ios")?;
    fs::create_dir_all(WIDGETS)?;
    fs::create_dir_all(ALERTS)?;
    let (library, allowed) = ("dist/ios/libSpO2Swift.a", "dist/ios/simulated.plist");
    swift(&kit, "SpO2Swift", &["Shared", "Follow", "App"], library, &["-emit-library", "-static"], PHONE_APP)?;
    let here = env::current_dir()?;
    let (library, home) = (here.join(library), env::var("HOME")?);
    let flags = format!("build.rustflags=['--remap-path-prefix={home}=~']");
    let mut cargo = Command::new("cargo");
    cargo.args(["build", "--release", "--locked", "--config", &flags, "--target", target]).current_dir("ios");
    cargo.env("IPHONEOS_DEPLOYMENT_TARGET", IOS).env("SPO2_SWIFT", &library).env("SDKROOT", &kit.path);
    if simulator {
        fs::write(allowed, format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>aps-environment</key><string>development</string><key>keychain-access-groups</key><array><string>SIMULATED.{PHONE_ID}</string></array></dict></plist>"#))?;
        cargo.env("SPO2_ENTITLEMENTS", here.join(allowed));
    }
    if !cargo.status().map_err(|e| format!("can't run cargo: {e}"))?.success() {
        return Err("cargo failed".into());
    }
    let rust = format!("ios/target/{target}/release");
    fs::copy(format!("{rust}/spo2-ios"), format!("{PHONE_APP}/SpO2"))?;
    let engine = format!("{rust}/libspo2_widgets.a");
    // iOS starts an extension at `_NSExtensionMain`, not at a `main`. `-S` leaves out where the source files were.
    let mut link = vec!["-application-extension", "-Xlinker", "-e", "-Xlinker", "_NSExtensionMain", "-Xlinker", "-dead_strip", "-Xlinker", "-x", "-Xlinker", "-S"];
    if simulator {
        for word in ["-sectcreate", "__TEXT", "__entitlements", allowed] {
            link.extend(["-Xlinker", word]);
        }
    }
    swift(&kit, "SpO2Alerts", &["Shared", "Alerts"], &format!("{ALERTS}/SpO2Alerts"), &link, ALERTS)?;
    link.push(&engine);
    swift(&kit, "SpO2Widgets", &["Shared", "Follow", "Look", "Widget"], &format!("{WIDGETS}/SpO2Widgets"), &link, WIDGETS)?;

    fs::copy(NOTICES, format!("{PHONE_APP}/third-party-notices.txt"))?;
    fs::copy("app/assets/ChicagoFLF.ttf", format!("{WIDGETS}/ChicagoFLF.ttf"))?;
    let partial = "dist/ios/icon.plist";
    // `Theme::icon` in app/src/config.rs has the names too.
    icon(PHONE_APP, platform, IOS, "iphone", &["SpO2-Aqua", "SpO2-Classic"], partial)?;
    // To choose from in the app, as iOS doesn't give it its icons.
    for picture in ["Default.png", "Aqua.png", "Classic.png"] {
        fs::copy(format!("design/renders/{picture}"), format!("{PHONE_APP}/{picture}"))?;
    }

    // TestFlight wants each upload to have a higher build number, and to say what built it.
    let build = output("date", &["-u", "+%Y%m%d%H%M"])?;
    let xcode = output("xcodebuild", &["-version"])?;
    let mut words = xcode.split_whitespace();
    let mut number = words.nth(1).unwrap_or_default().split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    let mut part = || number.next().unwrap_or(0);
    let xcode_number = format!("{:02}{}{}", part(), part(), part());
    let (xcode_build, mac) = (words.last().unwrap_or_default(), output("sw_vers", &["-buildVersion"])?);
    for (from, bundle) in [("ios/Info.plist", PHONE_APP), ("ios/Widgets-Info.plist", WIDGETS), ("ios/Alerts-Info.plist", ALERTS)] {
        fs::copy("ios/PrivacyInfo.xcprivacy", format!("{bundle}/PrivacyInfo.xcprivacy"))?;
        let plist = format!("{bundle}/Info.plist");
        let text = fs::read_to_string(from)?;
        fs::write(&plist, text.replace("<string>VERSION</string>", &format!("<string>{VERSION}</string>")).replace("<string>BUILD</string>", &format!("<string>{}</string>", build.trim())))?;
        for (key, value) in [
            ("DTPlatformName", platform),
            ("DTPlatformVersion", &version),
            ("DTPlatformBuild", &sdk_build),
            ("DTSDKName", &format!("{platform}{version}")),
            ("DTSDKBuild", &sdk_build),
            ("DTXcode", &xcode_number),
            ("DTXcodeBuild", xcode_build),
            ("DTCompiler", "com.apple.compilers.llvm.clang.1_0"),
            ("BuildMachineOSBuild", mac.trim()),
        ] {
            run("plutil", &["-insert", key, "-string", value, &plist], ".")?;
        }
        run("plutil", &["-insert", "CFBundleSupportedPlatforms", "-json", &format!("[\"{name}\"]"), &plist], ".")?;
    }
    run("/usr/libexec/PlistBuddy", &["-c", &format!("Merge {partial}"), &format!("{PHONE_APP}/Info.plist")], ".")?;

    // The inner ones first, as the outer signature covers them.
    let bundles = [(ALERTS, "alerts"), (WIDGETS, "widgets"), (PHONE_APP, "app")];
    let Some(profiles) = profiles else {
        for (bundle, _) in bundles {
            run("codesign", &["--force", "--sign", "-", bundle], ".")?;
        }
        eprintln!("Built {PHONE_APP}");
        return Ok(());
    };
    for ((bundle, name), profile) in bundles.into_iter().zip(profiles) {
        fs::copy(&profile, format!("{bundle}/embedded.mobileprovision"))?;
        run("codesign", &["--force", "--entitlements", &entitlements(&profile, name)?, "--sign", &sign_identity("Apple Distribution"), bundle], ".")?;
    }
    run("codesign", &["--verify", "--strict", "--deep", PHONE_APP], ".")?;
    if Path::new(IPA).exists() {
        fs::remove_file(IPA)?;
    }
    run("zip", &["-qry", "../SpO2.ipa", "Payload"], "dist/ios")?;
    eprintln!("Built {IPA}");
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
        ["ios"] => ios(false),
        ["ios", "--sim"] => ios(true),
        ["version", new] => set_version(new),
        ["release"] => release(),
        _ => {
            eprintln!("usage: cargo run --manifest-path bundle/Cargo.toml -- mac [--install] | linux | ios [--sim] | version <x.y.z> | release");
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
