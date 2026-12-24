//! Live SSH connections to added servers, on-demand probes, host key trust, and remote setup.
//! Remote readings stay in memory only and are never saved to disk.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::ffi::CStr;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::{null_mut, read_unaligned};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::config::Config;
use crate::engine::Snapshot;
use crate::frame::{Frame, HISTORY};
use crate::recorder::Record;
use crate::ssh_shared::{
    SYSTEM_SCRIPT, SshFailure, classify_ssh_error, install_script, login_command, probe_script, remote_spo2_script,
    short_reason,
};

pub const PROTOCOL: u32 = 1;
const CONNECT_TIMEOUT_SECS: &str = "8";
const SERVER_ALIVE_INTERVAL: &str = "5";
const SERVER_ALIVE_COUNT_MAX: &str = "3";
const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const AUTH_TIMEOUT: Duration = Duration::from_secs(25);
/// Enough to copy the 2 MB binary at 20 KB/s.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(120);
const PRIVATE: u32 = 0o600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerState {
    Idle,
    Connecting,
    Online,
    Offline { reason: String },
    /// Login was declined or timed out: stopped until the user clicks Reconnect.
    AuthStopped { reason: String },
    Untrusted {
        fingerprint: String,
        key_lines: Vec<String>,
        known_hosts: PathBuf,
    },
    HostKeyChanged { reason: String },
    MissingSpo2 { os: String, arch: String },
    VersionMismatch {
        os: String,
        arch: String,
        update_remote: bool,
        reason: String,
    },
    Installing,
}

impl ServerState {
    pub fn is_online(&self) -> bool { matches!(self, Self::Online) }

    pub fn is_user_blocked(&self) -> bool {
        matches!(
            self,
            Self::AuthStopped { .. }
                | Self::Untrusted { .. }
                | Self::HostKeyChanged { .. }
                | Self::MissingSpo2 { .. }
                | Self::VersionMismatch { .. }
                | Self::Installing
        )
    }
}

#[derive(Clone)]
pub struct ServerSnapshot {
    pub state: ServerState,
    /// Present only while `Online`, so no old number is ever shown as live.
    pub frame: Option<Arc<Frame>>,
    pub power_step: Option<String>,
    pub note: Option<String>,
}

#[derive(Clone, Default)]
pub struct FleetSnapshot {
    pub servers: BTreeMap<String, ServerSnapshot>,
    pub suggestions: Vec<String>,
}

impl FleetSnapshot {
    pub fn server(&self, name: &str) -> Option<&ServerSnapshot> { self.servers.get(name) }

    pub fn online_frame(&self, name: &str) -> Option<&Frame> {
        let s = self.servers.get(name)?;
        s.state.is_online().then_some(s.frame.as_deref()).flatten()
    }
}

pub enum FleetEvent {
    StreamSystem { name: String, epoch: u64, os: String, arch: String },
    StreamHello {
        name: String,
        epoch: u64,
        protocol: u32,
        version: String,
        os: String,
        arch: String,
        power_step: Option<String>,
    },
    StreamSample { name: String, epoch: u64, sample: Box<Snapshot> },
    StreamClosed { name: String, epoch: u64, code: Option<i32>, stderr: String },
    ProbeDone { name: String, epoch: u64, outcome: ProbeOutcome },
    HostScanDone { name: String, epoch: u64, result: Result<HostKeyScan, String> },
    InstallDone {
        name: String,
        epoch: u64,
        result: Result<InstallReport, String>,
    },
}

pub struct InstallReport {
    pub message: String,
    pub power_step: Option<String>,
}

pub enum ProbeOutcome {
    Ready {
        os: String,
        arch: String,
        version: String,
        outdated: bool,
        power_step: Option<String>,
        sample: Option<Box<Snapshot>>,
    },
    Untrusted {
        fingerprint: String,
        key_lines: Vec<String>,
        known_hosts: PathBuf,
    },
    HostKeyChanged(String),
    AuthFailed(String),
    Unreachable(String),
    MissingSpo2 { os: String, arch: String },
    VersionMismatch {
        os: String,
        arch: String,
        update_remote: bool,
        reason: String,
    },
}

pub struct HostKeyScan {
    pub fingerprint: String,
    pub key_lines: Vec<String>,
    pub known_hosts: PathBuf,
}

fn check_protocol(remote: u32, server: &str) -> Result<(), (bool, String)> {
    if remote == PROTOCOL {
        Ok(())
    } else if remote < PROTOCOL {
        Err((
            true,
            format!("{server} has an older spo2 (protocol {remote}, this client needs {PROTOCOL}). Update spo2 on {server}."),
        ))
    } else {
        Err((
            false,
            format!("{server} has a newer spo2 (protocol {remote}, this client knows {PROTOCOL}). Update SpO2 on this computer."),
        ))
    }
}

fn parse_semver(version: &str) -> Option<(u32, u32, u32)> {
    let clean = version.trim().strip_prefix("spo2 ").unwrap_or(version.trim());
    let clean = clean.split('-').next().unwrap_or(clean);
    let mut parts = clean.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn version_is_older(remote: &str, local: &str) -> bool {
    match (parse_semver(remote), parse_semver(local)) {
        (Some(r), Some(l)) => r < l,
        _ => false,
    }
}

fn ssh_program() -> String {
    std::env::var("SPO2_SSH").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "ssh".to_owned())
}

fn pw_home_dir() -> Option<PathBuf> {
    // SAFETY: `getpwuid` returns a pointer to static passwd data or null.
    let pw = unsafe { libc::getpwuid(libc::getuid()) };
    if pw.is_null() {
        return None;
    }
    // SAFETY: `pw` is non-null.
    let dir = unsafe { (*pw).pw_dir };
    if dir.is_null() {
        return None;
    }
    // SAFETY: `dir` is a NUL-terminated string from passwd.
    Some(PathBuf::from(String::from_utf8_lossy(unsafe { CStr::from_ptr(dir) }.to_bytes()).into_owned()))
}

fn isolated_home(home: &Path) -> bool {
    let real = pw_home_dir().and_then(|p| fs::canonicalize(&p).ok().or(Some(p)));
    let given = fs::canonicalize(home).ok().or_else(|| Some(home.to_path_buf()));
    real.is_some() && real != given
}

fn ssh_base_command(home: &Path) -> Command {
    let mut cmd = Command::new(ssh_program());
    cmd.args([
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        &format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"),
        "-o",
        &format!("ServerAliveInterval={SERVER_ALIVE_INTERVAL}"),
        "-o",
        &format!("ServerAliveCountMax={SERVER_ALIVE_COUNT_MAX}"),
    ]);
    if isolated_home(home) {
        let cfg = home.join(".ssh/config");
        if cfg.is_file() {
            cmd.arg("-F").arg(&cfg);
        } else {
            cmd.args(["-F", "/dev/null"]);
        }
        cmd.arg("-o").arg(format!("UserKnownHostsFile={}", home.join(".ssh/known_hosts").display()));
        cmd.args(["-o", "GlobalKnownHostsFile=/dev/null"]);
    }
    cmd
}

#[derive(Deserialize)]
struct StreamHello {
    #[serde(rename = "type")]
    kind: String,
    protocol: u32,
    #[serde(default)]
    version: String,
    #[serde(default)]
    os: String,
    #[serde(default)]
    arch: String,
    #[serde(default)]
    power_step: Option<String>,
}

fn resolve_ssh_target(home: &Path, target: &str) -> Result<(String, u16, Option<String>, PathBuf), String> {
    let mut cmd = ssh_base_command(home);
    cmd.arg("-G").arg("--").arg(target);
    let out = cmd.output().map_err(|e| format!("can't run ssh: {e}"))?;
    if !out.status.success() {
        return Err(short_reason(&String::from_utf8_lossy(&out.stderr), "can't resolve SSH server"));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (mut hostname, mut port, mut alias, mut known_hosts) = (target.to_owned(), 22u16, None, None);
    for line in text.lines() {
        let Some((key, val)) = line.split_once(' ') else { continue };
        let val = val.trim();
        match key {
            "hostname" if !val.is_empty() => hostname = val.to_owned(),
            "port" => port = val.parse().unwrap_or(22),
            "hostkeyalias" if !val.is_empty() && val != "none" => alias = Some(val.to_owned()),
            "userknownhostsfile" if known_hosts.is_none() => {
                if let Some(first) = val.split_whitespace().next() {
                    let path = if let Some(rest) = first.strip_prefix("~/") {
                        home.join(rest)
                    } else {
                        PathBuf::from(first)
                    };
                    known_hosts = Some(path);
                }
            }
            _ => {}
        }
    }
    let kh = if isolated_home(home) {
        home.join(".ssh/known_hosts")
    } else {
        known_hosts.unwrap_or_else(|| home.join(".ssh/known_hosts"))
    };
    Ok((hostname, port, alias, kh))
}

pub fn scan_host_key(home: &Path, target: &str) -> Result<HostKeyScan, String> {
    let (hostname, port, alias, known_hosts) = resolve_ssh_target(home, target)?;
    let keyscan = std::env::var("SPO2_SSH_KEYSCAN").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "ssh-keyscan".to_owned());
    let scan = Command::new(&keyscan)
        .args(["-T", "5", "-t", "ed25519,ecdsa,rsa", "-p", &port.to_string(), &hostname])
        .output()
        .map_err(|e| format!("can't run {keyscan}: {e}"))?;
    let mut key_lines: Vec<String> = String::from_utf8_lossy(&scan.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|line| match (&alias, line.split_once(char::is_whitespace)) {
            (Some(a), Some((_, rest))) => format!("{a} {}", rest.trim_start()),
            _ => line.to_owned(),
        })
        .collect();
    key_lines.sort();
    key_lines.dedup();
    if key_lines.is_empty() {
        return Err(format!("can't fetch host key fingerprint for {target} (run: ssh {target})"));
    }
    let payload = key_lines.join("\n") + "\n";
    let mut keygen = Command::new("ssh-keygen")
        .args(["-lf", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run ssh-keygen: {e}"))?;
    if let Some(mut stdin) = keygen.stdin.take() {
        stdin.write_all(payload.as_bytes()).ok();
    }
    let out = keygen.wait_with_output().map_err(|e| format!("ssh-keygen failed: {e}"))?;
    if !out.status.success() {
        return Err(short_reason(&String::from_utf8_lossy(&out.stderr), "can't fingerprint host key"));
    }
    let fingerprint = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if fingerprint.is_empty() {
        return Err(format!("can't fingerprint host key for {target}"));
    }
    Ok(HostKeyScan { fingerprint, key_lines, known_hosts })
}

pub fn trust_host_key(known_hosts: &Path, key_lines: &[String]) -> io::Result<()> {
    if let Some(parent) = known_hosts.parent() {
        fs::create_dir_all(parent)?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    }
    let existing = fs::read_to_string(known_hosts).unwrap_or_default();
    let existing_lines: Vec<&str> = existing.lines().map(str::trim).collect();
    let mut add = String::new();
    if !existing.is_empty() && !existing.ends_with('\n') {
        add.push('\n');
    }
    for line in key_lines {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !existing_lines.contains(&trimmed) {
            add.push_str(trimmed);
            add.push('\n');
        }
    }
    let mut file = OpenOptions::new().create(true).append(true).mode(PRIVATE).open(known_hosts)?;
    file.set_permissions(fs::Permissions::from_mode(PRIVATE))?;
    file.write_all(add.as_bytes())
}

fn spawn_probe(home: &Path, target: &str) -> io::Result<Child> {
    let mut cmd = ssh_base_command(home);
    cmd.arg("--").arg(target).arg(login_command(&probe_script()));
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
}

fn read_probe(home: &Path, target: &str, ssh: Child) -> ProbeOutcome {
    let out = match ssh.wait_with_output() {
        Ok(out) => out,
        Err(e) => return ProbeOutcome::Unreachable(format!("can't read from ssh: {e}")),
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.code() == Some(255) && !stdout.contains("__SPO2_SYS__") {
        return match classify_ssh_error(&stderr) {
            SshFailure::UntrustedHost => match scan_host_key(home, target) {
                Ok(scan) => ProbeOutcome::Untrusted {
                    fingerprint: scan.fingerprint,
                    key_lines: scan.key_lines,
                    known_hosts: scan.known_hosts,
                },
                Err(why) => ProbeOutcome::Unreachable(why),
            },
            SshFailure::HostKeyChanged(reason) => ProbeOutcome::HostKeyChanged(reason),
            SshFailure::AuthFailed(reason) => ProbeOutcome::AuthFailed(reason),
            SshFailure::Unreachable(reason) => ProbeOutcome::Unreachable(reason),
        };
    }

    let (mut os, mut arch, mut remote_version) = (String::new(), String::new(), String::new());
    let mut missing = false;
    let mut hello: Option<StreamHello> = None;
    let mut sample: Option<Box<Snapshot>> = None;
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("__SPO2_SYS__\t") {
            if let Some((o, a)) = rest.split_once('\t') {
                (os, arch) = (o.trim().to_owned(), a.trim().to_owned());
            }
        } else if line.trim() == "__SPO2_MISSING__" {
            missing = true;
        } else if let Some(rest) = line.strip_prefix("__SPO2_VER__\t") {
            remote_version = rest.trim().to_owned();
        } else if line.starts_with('{') {
            if hello.is_none()
                && let Ok(h) = serde_json::from_str::<StreamHello>(line)
                && h.kind == "hello"
            {
                hello = Some(h);
            } else if sample.is_none()
                && line.contains("\"type\":\"sample\"")
                && let Ok(s) = serde_json::from_str::<Snapshot>(line)
            {
                sample = Some(Box::new(s));
            }
        }
    }

    if os.is_empty() {
        return ProbeOutcome::Unreachable(short_reason(&stderr, "remote check failed"));
    }
    if missing {
        return ProbeOutcome::MissingSpo2 { os, arch };
    }
    let Some(hello) = hello else {
        return ProbeOutcome::VersionMismatch {
            os,
            arch,
            update_remote: true,
            reason: format!("{target} has an older spo2 that doesn't support streaming. Update spo2 on {target}."),
        };
    };
    if let Err((update_remote, reason)) = check_protocol(hello.protocol, target) {
        return ProbeOutcome::VersionMismatch { os, arch, update_remote, reason };
    }
    let version = if hello.version.is_empty() { remote_version } else { hello.version };
    let outdated = version_is_older(&version, env!("CARGO_PKG_VERSION"));
    ProbeOutcome::Ready { os, arch, version, outdated, power_step: hello.power_step, sample }
}

fn locate_binary(os: &str, arch: &str, helper: Option<&Path>, home: &Path) -> Result<PathBuf, String> {
    let os_norm = os.to_ascii_lowercase();
    let arch_norm = arch.to_ascii_lowercase();
    if (os_norm == "darwin" || os_norm == "macos") && (arch_norm == "arm64" || arch_norm == "aarch64") {
        if let Some(p) = std::env::var_os("SPO2_MAC_BIN").filter(|v| !v.is_empty()).map(PathBuf::from)
            && p.is_file()
        {
            return Ok(p);
        }
        if let Some(h) = helper.filter(|p| p.is_file()) {
            return Ok(h.to_path_buf());
        }
        return Err("can't find the Apple Silicon spo2 binary to copy".to_owned());
    }
    if os_norm == "linux" && (arch_norm == "x86_64" || arch_norm == "amd64") {
        if let Some(p) = std::env::var_os("SPO2_LINUX_BIN").filter(|v| !v.is_empty()).map(PathBuf::from)
            && p.is_file()
        {
            return Ok(p);
        }
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe().and_then(fs::canonicalize)
            && let Some(dir) = exe.parent()
        {
            candidates.push(dir.join("spo2-linux-x86_64"));
            if let Some(contents) = dir.parent() {
                candidates.push(contents.join("Resources/spo2-linux-x86_64"));
                candidates.push(contents.join("Helpers/spo2-linux-x86_64"));
            }
            for ancestor in dir.ancestors().take(5) {
                candidates.push(ancestor.join("dist/spo2-linux-x86_64"));
                candidates.push(ancestor.join("engine/target/x86_64-unknown-linux-musl/release/spo2"));
            }
        }
        if let Some(h) = helper.and_then(|p| p.parent()) {
            candidates.push(h.join("spo2-linux-x86_64"));
            if let Some(contents) = h.parent() {
                candidates.push(contents.join("Resources/spo2-linux-x86_64"));
            }
        }
        candidates.push(home.join("Library/Application Support/SpO2/spo2-linux-x86_64"));
        if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
            return Ok(found);
        }
        return Err(
            "no x86-64 Linux spo2 binary found locally. Build with: cargo run --manifest-path bundle/Cargo.toml -- linux"
                .to_owned(),
        );
    }
    Err(format!("this server runs {os} {arch}; v1 supports Apple Silicon Macs and x86-64 Linux"))
}

/// Starts `ssh`, which then reads the binary from stdin. Turning history on goes in the same
/// connection, so one process is all there is to stop.
fn spawn_install(home: &Path, target: &str, size: usize, enable_history: bool) -> io::Result<Child> {
    let mut script = install_script(size);
    if enable_history {
        script = format!("{script} && {{ {}; }}", remote_spo2_script(&["history".to_owned(), "on".to_owned()], None, false));
    }
    let mut cmd = ssh_base_command(home);
    cmd.arg("--").arg(target).arg(login_command(&script));
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
}

fn finish_install(mut ssh: Child, binary: &[u8]) -> Result<InstallReport, String> {
    if let Some(mut stdin) = ssh.stdin.take() {
        // When this fails, what `ssh` says tells why.
        stdin.write_all(binary).ok();
    }
    let out = ssh.wait_with_output().map_err(|e| format!("install failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    // The new `spo2` says its version once in place. What follows is from turning history on.
    let mut lines = stdout.lines().map(str::trim).skip_while(|l| !l.starts_with("spo2 "));
    let Some(version) = lines.next() else {
        return Err(short_reason(&stderr, "remote install failed"));
    };
    let mut message = format!("Installed {version}.");
    if !out.status.success() {
        message = format!("{message} History setup failed: {}", short_reason(&stderr, "systemctl failed"));
    } else if let Some(first) = lines.find(|l| !l.is_empty()) {
        message = format!("{message} {first}");
    }
    Ok(InstallReport { message, power_step: extract_sudo_lines(&stdout) })
}

fn extract_sudo_lines(text: &str) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("sudo ") && (l.contains("70-spo2.rules") || l.contains("udevadm")))
        .map(str::trim)
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub fn ssh_config_suggestions(home: &Path, existing: &[crate::config::ServerConfig]) -> Vec<String> {
    let ssh_dir = home.join(".ssh");
    let config = ssh_dir.join("config");
    let mut seen_files = HashSet::new();
    let mut seen_hosts: HashSet<String> = existing.iter().map(|s| s.name.clone()).collect();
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
                if !pattern.is_empty()
                    && !pattern.starts_with('!')
                    && !pattern.starts_with('-')
                    && !pattern.contains(['*', '?', '['])
                    && seen_hosts.insert(pattern.to_owned())
                {
                    out.push(pattern.to_owned());
                }
            }
        }
    }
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

/// Active non-loopback network interfaces and their non-link-local IP addresses, for change detection.
pub fn network_fingerprint() -> Vec<(String, Vec<String>)> {
    let mut head: *mut libc::ifaddrs = null_mut();
    // SAFETY: `getifaddrs` allocates a linked list freed with `freeifaddrs`.
    if unsafe { libc::getifaddrs(&mut head) } != 0 || head.is_null() {
        return Vec::new();
    }
    let up = libc::IFF_UP as u32;
    let running = libc::IFF_RUNNING as u32;
    let loopback = libc::IFF_LOOPBACK as u32;
    let mut by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut cur = head;
    while !cur.is_null() {
        // SAFETY: `cur` points into the list owned by `head`.
        let ifa = unsafe { &*cur };
        if !ifa.ifa_name.is_null()
            && !ifa.ifa_addr.is_null()
            && (ifa.ifa_flags & up) != 0
            && (ifa.ifa_flags & running) != 0
            && (ifa.ifa_flags & loopback) == 0
        {
            let name = unsafe { CStr::from_ptr(ifa.ifa_name) }.to_string_lossy().into_owned();
            if let Some(ip) = unsafe { sockaddr_ip(ifa.ifa_addr) }
                && !is_link_local(ip)
            {
                let entry = by_name.entry(name).or_default();
                let s = ip.to_string();
                if !entry.contains(&s) {
                    entry.push(s);
                }
            }
        }
        cur = ifa.ifa_next;
    }
    // SAFETY: `head` came from `getifaddrs`.
    unsafe { libc::freeifaddrs(head) };
    by_name
        .into_iter()
        .map(|(k, mut v)| {
            v.sort();
            (k, v)
        })
        .collect()
}

unsafe fn sockaddr_ip(addr: *const libc::sockaddr) -> Option<IpAddr> {
    let family = unsafe { i32::from((*addr).sa_family) };
    if family == libc::AF_INET {
        let sin = unsafe { read_unaligned(addr.cast::<libc::sockaddr_in>()) };
        Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr))))
    } else if family == libc::AF_INET6 {
        let sin6 = unsafe { read_unaligned(addr.cast::<libc::sockaddr_in6>()) };
        Some(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)))
    } else {
        None
    }
}

fn is_link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

struct ManagedServer {
    name: String,
    watched: bool,
    /// Which attempt's events count. 0 when none do.
    epoch: u64,
    /// The `ssh` of the open stream, or the running test or install.
    ssh_pid: Option<u32>,
    started_at: Option<Instant>,
    got_hello: bool,
    last_sample_at: Option<Instant>,
    retry_at: Option<Instant>,
    backoff: Duration,
    os: String,
    arch: String,
    state: ServerState,
    past: VecDeque<Arc<Snapshot>>,
    power_step: Option<String>,
    note: Option<String>,
}

impl ManagedServer {
    fn new(name: String, watched: bool) -> Self {
        Self {
            name,
            watched,
            epoch: 0,
            ssh_pid: None,
            started_at: None,
            got_hello: false,
            last_sample_at: None,
            retry_at: None,
            backoff: INITIAL_BACKOFF,
            os: String::new(),
            arch: String::new(),
            state: ServerState::Idle,
            past: VecDeque::new(),
            power_step: None,
            note: None,
        }
    }

    /// Ends the stream, test or install. Its `ssh` still reports that it closed, which is no news by then.
    fn disconnect(&mut self) {
        if let Some(pid) = self.ssh_pid.take() {
            // SAFETY: terminating our own spawned ssh child process.
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        }
        self.epoch = 0;
        self.started_at = None;
        self.got_hello = false;
        self.last_sample_at = None;
        self.past.clear();
    }

    fn snapshot(&self) -> ServerSnapshot {
        let frame = if self.state.is_online() && !self.past.is_empty() {
            Some(Arc::new(Frame::new(self.past.clone(), Record::default(), Arc::default(), None)))
        } else {
            None
        };
        ServerSnapshot {
            state: self.state.clone(),
            frame,
            power_step: self.power_step.clone(),
            note: self.note.clone(),
        }
    }
}

pub struct FleetManager {
    home: PathBuf,
    helper: Option<PathBuf>,
    events: Sender<FleetEvent>,
    servers: BTreeMap<String, ManagedServer>,
    interval_secs: u32,
    asleep: bool,
    network_up: bool,
    suggestions: Vec<String>,
    next_epoch: u64,
}

impl FleetManager {
    pub fn new(home: PathBuf, helper: Option<PathBuf>, events: Sender<FleetEvent>, config: &Config) -> Self {
        let suggestions = ssh_config_suggestions(&home, &config.servers);
        let mut mgr = Self {
            home,
            helper,
            events,
            servers: BTreeMap::new(),
            interval_secs: config.interval_secs,
            asleep: false,
            network_up: true,
            suggestions,
            next_epoch: 0,
        };
        mgr.reconcile(config);
        mgr
    }

    pub fn snapshot(&self) -> Arc<FleetSnapshot> {
        let servers = self.servers.iter().map(|(k, v)| (k.clone(), v.snapshot())).collect();
        Arc::new(FleetSnapshot { servers, suggestions: self.suggestions.clone() })
    }

    pub fn refresh_suggestions(&mut self, config: &Config) -> bool {
        let next = ssh_config_suggestions(&self.home, &config.servers);
        if next != self.suggestions {
            self.suggestions = next;
            true
        } else {
            false
        }
    }

    pub fn has_watched_servers(&self) -> bool { self.servers.values().any(|s| s.watched) }

    pub fn reconcile(&mut self, config: &Config) -> bool {
        let mut changed = false;
        let interval_changed = self.interval_secs != config.interval_secs;
        self.interval_secs = config.interval_secs;

        let desired_names: HashSet<&str> = config.servers.iter().map(|s| s.name.as_str()).collect();
        let watched_names: HashSet<&str> =
            config.items.iter().filter_map(|i| i.server.as_deref()).collect();

        let gone: Vec<String> = self
            .servers
            .keys()
            .filter(|name| !desired_names.contains(name.as_str()))
            .cloned()
            .collect();
        for name in gone {
            if let Some(mut s) = self.servers.remove(&name) {
                s.disconnect();
                changed = true;
            }
        }

        for cfg in &config.servers {
            let watched = watched_names.contains(cfg.name.as_str());
            if !self.servers.contains_key(&cfg.name) {
                self.servers.insert(cfg.name.clone(), ManagedServer::new(cfg.name.clone(), watched));
                changed = true;
            }
            let entry = self.servers.get_mut(&cfg.name).expect("inserted above");
            let was_watched = entry.watched;
            entry.watched = watched;

            if watched && !self.asleep {
                let should_start = !entry.state.is_user_blocked()
                    && (!was_watched
                        || (interval_changed && entry.ssh_pid.is_some())
                        || (entry.ssh_pid.is_none()
                            && entry.retry_at.is_none()
                            && matches!(entry.state, ServerState::Idle)));
                if should_start {
                    self.start_stream_for(&cfg.name);
                    changed = true;
                }
            } else if !watched && was_watched {
                entry.retry_at = None;
                if !entry.state.is_user_blocked() {
                    entry.disconnect();
                    entry.state = ServerState::Idle;
                }
                changed = true;
            }
        }
        changed |= self.refresh_suggestions(config);
        changed
    }

    pub fn test_or_reconnect(&mut self, name: &str) -> bool {
        let Some(entry) = self.servers.get_mut(name) else { return false };
        entry.note = None;
        entry.backoff = INITIAL_BACKOFF;
        entry.retry_at = None;
        if entry.watched {
            self.start_stream_for(name);
        } else {
            self.start_probe_for(name);
        }
        true
    }

    pub fn trust_and_connect(&mut self, name: &str) -> bool {
        let (key_lines, known_hosts) = match self.servers.get(name).map(|e| &e.state) {
            Some(ServerState::Untrusted { key_lines, known_hosts, .. }) => (key_lines.clone(), known_hosts.clone()),
            _ => return false,
        };
        match trust_host_key(&known_hosts, &key_lines) {
            Ok(()) => {
                if let Some(entry) = self.servers.get_mut(name) {
                    entry.note = Some("Trusted server host key.".to_owned());
                }
                self.test_or_reconnect(name)
            }
            Err(e) => {
                if let Some(entry) = self.servers.get_mut(name) {
                    entry.note = Some(format!("Can't save known_hosts: {e}"));
                }
                true
            }
        }
    }

    pub fn install_spo2(&mut self, name: &str, enable_history: bool) -> bool {
        let Some(entry) = self.servers.get_mut(name) else { return false };
        let (os, arch) = match &entry.state {
            ServerState::MissingSpo2 { os, arch } => (os.clone(), arch.clone()),
            ServerState::VersionMismatch { os, arch, update_remote: true, .. } => (os.clone(), arch.clone()),
            _ if !entry.os.is_empty() => (entry.os.clone(), entry.arch.clone()),
            _ => return false,
        };
        entry.disconnect();
        entry.note = None;
        let started = locate_binary(&os, &arch, self.helper.as_deref(), &self.home).and_then(|path| {
            let binary = fs::read(&path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
            let history = enable_history && os.eq_ignore_ascii_case("linux");
            let ssh = spawn_install(&self.home, name, binary.len(), history).map_err(|e| format!("can't run ssh: {e}"))?;
            Ok((ssh, binary))
        });
        let (ssh, binary) = match started {
            Ok(started) => started,
            Err(reason) => {
                entry.state = ServerState::Offline { reason };
                return true;
            }
        };
        self.next_epoch += 1;
        let epoch = self.next_epoch;
        entry.epoch = epoch;
        entry.ssh_pid = Some(ssh.id());
        entry.started_at = Some(Instant::now());
        entry.state = ServerState::Installing;
        let target = name.to_owned();
        let tx = self.events.clone();
        thread::spawn(move || {
            let result = finish_install(ssh, &binary);
            let _ = tx.send(FleetEvent::InstallDone { name: target, epoch, result });
        });
        true
    }

    pub fn on_sleep(&mut self) -> bool {
        self.asleep = true;
        let mut changed = false;
        for entry in self.servers.values_mut() {
            // An install may go on after a short sleep. A longer one ends its connection.
            if !entry.state.is_user_blocked() && (entry.ssh_pid.is_some() || !entry.past.is_empty()) {
                entry.disconnect();
                entry.retry_at = None;
                entry.state = if entry.watched {
                    ServerState::Offline { reason: "Asleep".to_owned() }
                } else {
                    ServerState::Idle
                };
                changed = true;
            }
        }
        changed
    }

    pub fn on_wake(&mut self) -> bool {
        self.asleep = false;
        let mut changed = false;
        let to_start: Vec<String> = self
            .servers
            .values_mut()
            .filter(|e| e.watched && !e.state.is_user_blocked())
            .map(|e| {
                e.disconnect();
                e.backoff = INITIAL_BACKOFF;
                e.retry_at = None;
                e.name.clone()
            })
            .collect();
        for name in to_start {
            self.start_stream_for(&name);
            changed = true;
        }
        changed
    }

    pub fn on_network_change(&mut self, up: bool) -> bool {
        self.network_up = up;
        if self.asleep {
            return false;
        }
        let mut changed = false;
        if !up {
            for entry in self.servers.values_mut() {
                if entry.watched && !entry.state.is_user_blocked() {
                    entry.disconnect();
                    entry.retry_at = None;
                    entry.state = ServerState::Offline { reason: "Network offline".to_owned() };
                    changed = true;
                }
            }
            return changed;
        }
        let to_start: Vec<String> = self
            .servers
            .values_mut()
            .filter(|e| {
                e.watched
                    && !e.state.is_user_blocked()
                    && (e.ssh_pid.is_none() || matches!(e.state, ServerState::Offline { .. } | ServerState::Idle))
            })
            .map(|e| {
                e.backoff = INITIAL_BACKOFF;
                e.retry_at = None;
                e.name.clone()
            })
            .collect();
        for name in to_start {
            self.start_stream_for(&name);
            changed = true;
        }
        changed
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        if self.asleep {
            return false;
        }
        let mut changed = false;
        let stale_limit = Duration::from_secs(u64::from(self.interval_secs.saturating_mul(3)).max(10));
        let mut retry_due = Vec::new();
        for entry in self.servers.values_mut() {
            let installing = entry.state == ServerState::Installing;
            let limit = if installing { INSTALL_TIMEOUT } else { AUTH_TIMEOUT };
            if entry.ssh_pid.is_some()
                && !entry.got_hello
                && entry.started_at.is_some_and(|at| now.saturating_duration_since(at) >= limit)
            {
                entry.disconnect();
                entry.retry_at = None;
                entry.state = if installing {
                    ServerState::Offline { reason: "Installing spo2 timed out".to_owned() }
                } else {
                    ServerState::AuthStopped { reason: "SSH login timed out".to_owned() }
                };
                changed = true;
                continue;
            }
            if entry.state.is_online()
                && entry.last_sample_at.is_some_and(|at| now.saturating_duration_since(at) >= stale_limit)
            {
                entry.disconnect();
                if entry.watched {
                    entry.state = ServerState::Offline { reason: "Connection stalled".to_owned() };
                    entry.retry_at = Some(now + entry.backoff);
                    entry.backoff = (entry.backoff * 2).min(MAX_BACKOFF);
                } else {
                    // A test reads once and leaves no connection to renew it.
                    entry.state = ServerState::Idle;
                }
                changed = true;
                continue;
            }
            if entry.watched
                && self.network_up
                && entry.ssh_pid.is_none()
                && !entry.state.is_user_blocked()
                && entry.retry_at.is_some_and(|at| now >= at)
            {
                retry_due.push(entry.name.clone());
            }
        }
        for name in retry_due {
            self.start_stream_for(&name);
            changed = true;
        }
        changed
    }

    pub fn handle(&mut self, event: FleetEvent) -> bool {
        match event {
            FleetEvent::StreamSystem { name, epoch, os, arch } => {
                if let Some(entry) = self.servers.get_mut(&name).filter(|e| e.epoch == epoch) {
                    (entry.os, entry.arch) = (os, arch);
                }
                false
            }
            FleetEvent::StreamHello { name, epoch, protocol, version, os, arch, power_step } => {
                let Some(entry) = self.servers.get_mut(&name).filter(|e| e.epoch == epoch) else { return false };
                if !os.is_empty() {
                    entry.os = os;
                }
                if !arch.is_empty() {
                    entry.arch = arch;
                }
                if let Err((update_remote, reason)) = check_protocol(protocol, &name) {
                    let (os, arch) = (entry.os.clone(), entry.arch.clone());
                    entry.disconnect();
                    entry.retry_at = None;
                    entry.state = ServerState::VersionMismatch { os, arch, update_remote, reason };
                    return true;
                }
                entry.got_hello = true;
                entry.backoff = INITIAL_BACKOFF;
                entry.power_step = power_step;
                if version_is_older(&version, env!("CARGO_PKG_VERSION")) {
                    entry.note = Some(format!("spo2 {version} on {name} is older than this app."));
                }
                false
            }
            FleetEvent::StreamSample { name, epoch, sample } => {
                let Some(entry) = self.servers.get_mut(&name).filter(|e| e.epoch == epoch) else { return false };
                if entry.past.len() == HISTORY {
                    entry.past.pop_front();
                }
                entry.past.push_back(Arc::from(sample));
                entry.last_sample_at = Some(Instant::now());
                entry.state = ServerState::Online;
                true
            }
            FleetEvent::StreamClosed { name, epoch, code, stderr } => {
                let Some(entry) = self.servers.get_mut(&name).filter(|e| e.epoch == epoch) else { return false };
                let was_hello = entry.got_hello;
                entry.ssh_pid = None;
                entry.started_at = None;
                entry.got_hello = false;
                entry.last_sample_at = None;
                entry.past.clear();
                if self.asleep {
                    return true;
                }
                if !was_hello && code == Some(127) && stderr.contains("__SPO2_MISSING__") {
                    entry.retry_at = None;
                    entry.state = ServerState::MissingSpo2 { os: entry.os.clone(), arch: entry.arch.clone() };
                    return true;
                }
                if !was_hello && stderr.contains("no command \"stream\"") {
                    entry.retry_at = None;
                    entry.state = ServerState::VersionMismatch {
                        os: entry.os.clone(),
                        arch: entry.arch.clone(),
                        update_remote: true,
                        reason: format!(
                            "{name} has an older spo2 that doesn't support streaming. Update spo2 on {name}."
                        ),
                    };
                    return true;
                }
                if !was_hello && code == Some(255) {
                    match classify_ssh_error(&stderr) {
                        SshFailure::UntrustedHost => {
                            entry.retry_at = None;
                            let home = self.home.clone();
                            let target = name.clone();
                            let tx = self.events.clone();
                            thread::spawn(move || {
                                let result = scan_host_key(&home, &target);
                                let _ = tx.send(FleetEvent::HostScanDone { name: target, epoch, result });
                            });
                            entry.state = ServerState::Offline { reason: "Checking server fingerprint…".to_owned() };
                            return true;
                        }
                        SshFailure::HostKeyChanged(reason) => {
                            entry.retry_at = None;
                            entry.state = ServerState::HostKeyChanged { reason };
                            return true;
                        }
                        SshFailure::AuthFailed(reason) => {
                            entry.retry_at = None;
                            entry.state = ServerState::AuthStopped { reason };
                            return true;
                        }
                        SshFailure::Unreachable(reason) => {
                            entry.state = ServerState::Offline { reason };
                            self.schedule_retry(&name);
                            return true;
                        }
                    }
                }
                let reason = short_reason(&stderr, "Disconnected");
                entry.state = ServerState::Offline { reason };
                self.schedule_retry(&name);
                true
            }
            FleetEvent::HostScanDone { name, epoch, result } => {
                let Some(entry) = self.servers.get_mut(&name).filter(|e| e.epoch == epoch) else { return false };
                entry.retry_at = None;
                match result {
                    Ok(scan) => {
                        entry.state = ServerState::Untrusted {
                            fingerprint: scan.fingerprint,
                            key_lines: scan.key_lines,
                            known_hosts: scan.known_hosts,
                        };
                    }
                    Err(reason) => {
                        entry.state = ServerState::Offline { reason };
                    }
                }
                true
            }
            FleetEvent::ProbeDone { name, epoch, outcome } => {
                let Some(entry) = self.servers.get_mut(&name).filter(|e| e.epoch == epoch) else { return false };
                entry.ssh_pid = None;
                entry.started_at = None;
                match outcome {
                    ProbeOutcome::Ready { os, arch, version, outdated, power_step, sample } => {
                        (entry.os, entry.arch) = (os, arch);
                        entry.power_step = power_step;
                        entry.note = outdated.then(|| format!("spo2 {version} on {name} is older than this app."));
                        if let Some(s) = sample {
                            entry.past.push_back(Arc::from(s));
                            entry.last_sample_at = Some(Instant::now());
                            entry.state = ServerState::Online;
                        } else {
                            entry.state = ServerState::Offline { reason: "No reading received".to_owned() };
                        }
                    }
                    ProbeOutcome::Untrusted { fingerprint, key_lines, known_hosts } => {
                        entry.state = ServerState::Untrusted { fingerprint, key_lines, known_hosts };
                    }
                    ProbeOutcome::HostKeyChanged(reason) => entry.state = ServerState::HostKeyChanged { reason },
                    ProbeOutcome::AuthFailed(reason) => entry.state = ServerState::AuthStopped { reason },
                    ProbeOutcome::Unreachable(reason) => entry.state = ServerState::Offline { reason },
                    ProbeOutcome::MissingSpo2 { os, arch } => {
                        (entry.os, entry.arch) = (os.clone(), arch.clone());
                        entry.state = ServerState::MissingSpo2 { os, arch };
                    }
                    ProbeOutcome::VersionMismatch { os, arch, update_remote, reason } => {
                        (entry.os, entry.arch) = (os.clone(), arch.clone());
                        entry.state = ServerState::VersionMismatch { os, arch, update_remote, reason };
                    }
                }
                true
            }
            FleetEvent::InstallDone { name, epoch, result } => {
                let Some(entry) = self.servers.get_mut(&name).filter(|e| e.epoch == epoch) else { return false };
                entry.ssh_pid = None;
                entry.started_at = None;
                match result {
                    Ok(report) => {
                        entry.note = Some(report.message);
                        if report.power_step.is_some() {
                            entry.power_step = report.power_step;
                        }
                        if entry.watched {
                            self.start_stream_for(&name);
                        } else {
                            self.start_probe_for(&name);
                        }
                    }
                    Err(reason) => {
                        entry.state = ServerState::Offline { reason };
                    }
                }
                true
            }
        }
    }

    pub fn shutdown(&mut self) {
        for entry in self.servers.values_mut() {
            entry.disconnect();
        }
    }

    fn schedule_retry(&mut self, name: &str) {
        let Some(entry) = self.servers.get_mut(name) else { return };
        if entry.watched && self.network_up && !self.asleep {
            entry.retry_at = Some(Instant::now() + entry.backoff);
            entry.backoff = (entry.backoff * 2).min(MAX_BACKOFF);
        }
    }

    fn start_probe_for(&mut self, name: &str) {
        let Some(entry) = self.servers.get_mut(name) else { return };
        entry.disconnect();
        self.next_epoch += 1;
        let epoch = self.next_epoch;
        entry.epoch = epoch;
        let ssh = match spawn_probe(&self.home, name) {
            Ok(ssh) => ssh,
            Err(e) => {
                entry.state = ServerState::Offline { reason: format!("can't run ssh: {e}") };
                return;
            }
        };
        entry.ssh_pid = Some(ssh.id());
        entry.started_at = Some(Instant::now());
        entry.state = ServerState::Connecting;
        let home = self.home.clone();
        let target = name.to_owned();
        let tx = self.events.clone();
        thread::spawn(move || {
            let outcome = read_probe(&home, &target, ssh);
            let _ = tx.send(FleetEvent::ProbeDone { name: target, epoch, outcome });
        });
    }

    fn start_stream_for(&mut self, name: &str) {
        let Some(entry) = self.servers.get_mut(name) else { return };
        entry.disconnect();
        self.next_epoch += 1;
        let epoch = self.next_epoch;
        entry.epoch = epoch;
        entry.retry_at = None;
        entry.state = ServerState::Connecting;
        entry.started_at = Some(Instant::now());

        let interval = self.interval_secs.clamp(1, 60);
        let script = SYSTEM_SCRIPT.to_owned()
            + &remote_spo2_script(&["stream".to_owned(), "--interval".to_owned(), interval.to_string()], None, false);
        let mut cmd = ssh_base_command(&self.home);
        cmd.arg("--")
            .arg(name)
            .arg(login_command(&script))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match cmd.spawn() {
            Ok(child) => {
                entry.ssh_pid = Some(child.id());
                spawn_stream_reader(name.to_owned(), epoch, child, self.events.clone());
            }
            Err(e) => {
                entry.state = ServerState::Offline { reason: format!("can't run ssh: {e}") };
                self.schedule_retry(name);
            }
        }
    }
}

fn spawn_stream_reader(name: String, epoch: u64, mut child: Child, tx: Sender<FleetEvent>) {
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    thread::spawn(move || {
        let err_reader = thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut s) = stderr {
                let mut buf = [0u8; 4096];
                while text.len() < 8192 {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => text.push_str(&String::from_utf8_lossy(&buf[..n])),
                    }
                }
            }
            text
        });
        if let Some(stdout) = stdout {
            let mut lines = BufReader::new(stdout);
            let mut buf = String::new();
            loop {
                buf.clear();
                match lines.read_line(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = buf.trim();
                        if let Some(rest) = line.strip_prefix("__SPO2_SYS__\t") {
                            if let Some((os, arch)) = rest.split_once('\t') {
                                let _ = tx.send(FleetEvent::StreamSystem {
                                    name: name.clone(),
                                    epoch,
                                    os: os.trim().to_owned(),
                                    arch: arch.trim().to_owned(),
                                });
                            }
                        } else if line.starts_with('{') {
                            if line.contains("\"type\":\"hello\"")
                                && let Ok(h) = serde_json::from_str::<StreamHello>(line)
                                && h.kind == "hello"
                            {
                                if tx
                                    .send(FleetEvent::StreamHello {
                                        name: name.clone(),
                                        epoch,
                                        protocol: h.protocol,
                                        version: h.version,
                                        os: h.os,
                                        arch: h.arch,
                                        power_step: h.power_step,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            } else if line.contains("\"type\":\"sample\"")
                                && let Ok(sample) = serde_json::from_str::<Snapshot>(line)
                                && tx
                                    .send(FleetEvent::StreamSample {
                                        name: name.clone(),
                                        epoch,
                                        sample: Box::new(sample),
                                    })
                                    .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            }
        }
        let code = child.wait().ok().and_then(|s| s.code());
        let stderr = err_reader.join().unwrap_or_default();
        let _ = tx.send(FleetEvent::StreamClosed { name, epoch, code, stderr });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_check_names_side_to_update() {
        assert!(check_protocol(PROTOCOL, "box").is_ok());
        let (remote, msg) = check_protocol(0, "box").unwrap_err();
        assert!(remote && msg.contains("Update spo2 on box"));
        let (remote, msg) = check_protocol(PROTOCOL + 1, "box").unwrap_err();
        assert!(!remote && msg.contains("Update SpO2 on this computer"));
    }

    #[test]
    fn auth_stopped_never_auto_retries_on_wake_or_network_change_until_reconnect() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut config = Config::default();
        config.servers.push(crate::config::ServerConfig::new("prod"));
        config.items.push(crate::config::Item::for_server(
            crate::config::Metric::Cpu,
            crate::config::Look::Value,
            Some("prod".into()),
        ));
        let mut mgr = FleetManager::new(std::env::temp_dir(), None, tx, &config);
        let epoch = mgr.servers["prod"].epoch;
        mgr.handle(FleetEvent::StreamClosed {
            name: "prod".into(),
            epoch,
            code: Some(255),
            stderr: "Permission denied (publickey).\n".into(),
        });
        assert!(matches!(mgr.servers["prod"].state, ServerState::AuthStopped { .. }));
        assert!(mgr.servers["prod"].retry_at.is_none());
        assert!(mgr.snapshot().online_frame("prod").is_none());

        assert!(!mgr.on_wake());
        assert!(!mgr.on_network_change(true));
        assert!(matches!(mgr.servers["prod"].state, ServerState::AuthStopped { .. }));
    }

    #[test]
    fn sleep_and_network_drop_immediately_clear_live_samples() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut config = Config::default();
        config.servers.push(crate::config::ServerConfig::new("prod"));
        config.items.push(crate::config::Item::for_server(
            crate::config::Metric::Cpu,
            crate::config::Look::Value,
            Some("prod".into()),
        ));
        let mut mgr = FleetManager::new(std::env::temp_dir(), None, tx, &config);
        let epoch = mgr.servers["prod"].epoch;
        mgr.handle(FleetEvent::StreamHello {
            name: "prod".into(),
            epoch,
            protocol: PROTOCOL,
            version: "0.1.0".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            power_step: None,
        });
        mgr.handle(FleetEvent::StreamSample {
            name: "prod".into(),
            epoch,
            sample: Box::new(Snapshot { cpu_usage: 55.0, ..Snapshot::default() }),
        });
        assert_eq!(mgr.snapshot().online_frame("prod").unwrap().now().cpu_usage, 55.0);

        assert!(mgr.on_sleep());
        assert!(mgr.snapshot().online_frame("prod").is_none());
        assert!(matches!(mgr.servers["prod"].state, ServerState::Offline { .. }));
    }

    /// A name that never resolves, with a menu bar item reading from it or not.
    fn one_server(watched: bool) -> (FleetManager, Config) {
        let mut config = Config::default();
        config.servers.push(crate::config::ServerConfig::new("box.invalid"));
        if watched {
            add_item(&mut config);
        }
        let mgr = FleetManager::new(std::env::temp_dir(), None, std::sync::mpsc::channel().0, &config);
        (mgr, config)
    }

    fn add_item(config: &mut Config) {
        let (metric, look) = (crate::config::Metric::Cpu, crate::config::Look::Value);
        config.items.push(crate::config::Item::for_server(metric, look, Some("box.invalid".into())));
    }

    fn state(mgr: &FleetManager) -> ServerState { mgr.snapshot().server("box.invalid").unwrap().state.clone() }

    /// Clicks Test, and has the server answer with one reading.
    fn test_answers(mgr: &mut FleetManager) {
        mgr.test_or_reconnect("box.invalid");
        mgr.handle(FleetEvent::ProbeDone {
            name: "box.invalid".into(),
            epoch: mgr.servers["box.invalid"].epoch,
            outcome: ProbeOutcome::Ready {
                os: "Linux".into(),
                arch: "x86_64".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                outdated: false,
                power_step: None,
                sample: Some(Box::new(Snapshot { cpu_usage: 18.0, ..Snapshot::default() })),
            },
        });
        assert!(mgr.snapshot().online_frame("box.invalid").is_some());
    }

    /// What a connection's `ssh` reports when it is stopped from here: no exit code, nothing said.
    fn closed(epoch: u64) -> FleetEvent {
        FleetEvent::StreamClosed { name: "box.invalid".into(), epoch, code: None, stderr: String::new() }
    }

    #[test]
    fn a_tested_server_connects_once_an_item_reads_from_it() {
        let (mut mgr, mut config) = one_server(false);
        test_answers(&mut mgr);
        add_item(&mut config);
        mgr.reconcile(&config);
        assert_eq!(state(&mgr), ServerState::Connecting);
        assert!(mgr.snapshot().online_frame("box.invalid").is_none());
    }

    #[test]
    fn a_tested_servers_reading_does_not_stay_on_as_live() {
        let (mut mgr, _) = one_server(false);
        test_answers(&mut mgr);
        mgr.tick(Instant::now() + Duration::from_secs(5));
        assert!(mgr.snapshot().online_frame("box.invalid").is_some());
        mgr.tick(Instant::now() + Duration::from_secs(11));
        assert!(mgr.snapshot().online_frame("box.invalid").is_none());
        assert_eq!(state(&mgr), ServerState::Idle);
    }

    #[test]
    fn a_login_nobody_answers_stops_until_reconnect() {
        for watched in [true, false] {
            let (mut mgr, _) = one_server(watched);
            if !watched {
                mgr.test_or_reconnect("box.invalid");
            }
            let epoch = mgr.servers["box.invalid"].epoch;
            mgr.tick(Instant::now() + AUTH_TIMEOUT);
            assert!(matches!(state(&mgr), ServerState::AuthStopped { .. }), "watched: {watched}");
            mgr.handle(closed(epoch));
            mgr.tick(Instant::now() + AUTH_TIMEOUT + MAX_BACKOFF);
            assert!(matches!(state(&mgr), ServerState::AuthStopped { .. }), "watched: {watched}");

            mgr.test_or_reconnect("box.invalid");
            assert_eq!(state(&mgr), ServerState::Connecting);
        }
    }

    #[test]
    fn an_install_ends_its_ssh_when_it_takes_too_long_or_the_server_or_app_goes() {
        type Stop = fn(&mut FleetManager);
        let ways: [(&str, Stop); 3] = [
            ("timeout", |mgr| {
                assert!(!mgr.tick(Instant::now() + AUTH_TIMEOUT));
                assert!(mgr.tick(Instant::now() + INSTALL_TIMEOUT));
                assert!(matches!(state(mgr), ServerState::Offline { .. }));
            }),
            ("removal", |mgr| assert!(mgr.reconcile(&Config::default()))),
            ("quit", |mgr| mgr.shutdown()),
        ];
        for (way, stop) in ways {
            let home = std::env::temp_dir().join(format!("spo2-install-{way}-{}", std::process::id()));
            let pid_file = home.join("pid");
            fs::create_dir_all(home.join(".ssh")).unwrap();
            // Its ssh waits for a login that never comes.
            let proxy = format!("ProxyCommand sh -c 'echo $PPID > \"{}\"; exec cat >/dev/null'\n", pid_file.display());
            fs::write(home.join(".ssh/config"), proxy).unwrap();
            let binary = home.join("spo2");
            fs::write(&binary, vec![0; 1 << 20]).unwrap();
            let mut config = Config::default();
            config.servers.push(crate::config::ServerConfig::new("box.invalid"));
            let (tx, events) = std::sync::mpsc::channel();
            let mut mgr = FleetManager::new(home.clone(), Some(binary), tx, &config);
            mgr.servers.get_mut("box.invalid").unwrap().state =
                ServerState::MissingSpo2 { os: "Darwin".into(), arch: "arm64".into() };
            assert!(mgr.install_spo2("box.invalid", false));
            let began = Instant::now();
            let ssh: i32 = loop {
                if let Ok(pid) = fs::read_to_string(&pid_file).unwrap_or_default().trim().parse() {
                    break pid;
                }
                assert!(began.elapsed() < Duration::from_secs(5), "{way}: ssh never started");
                thread::sleep(Duration::from_millis(20));
            };
            // An interval change restarts streams, and sleep ends them. Neither is about an install.
            mgr.servers.get_mut("box.invalid").unwrap().watched = true;
            add_item(&mut config);
            config.interval_secs += 1;
            mgr.reconcile(&config);
            mgr.on_sleep();
            mgr.on_wake();
            assert_eq!(state(&mgr), ServerState::Installing);

            stop(&mut mgr);
            // The install reports back only once its ssh is gone, sooner than ssh gives up by itself.
            assert!(events.recv_timeout(Duration::from_secs(3)).is_ok(), "{way}: ssh is still running");
            // SAFETY: signal 0 only checks that the process exists.
            assert_ne!(unsafe { libc::kill(ssh, 0) }, 0, "{way}");
            fs::remove_dir_all(&home).unwrap();
        }
    }

    #[test]
    fn stopping_a_connection_does_not_look_like_losing_it() {
        let (mut mgr, _) = one_server(true);
        let epoch = mgr.servers["box.invalid"].epoch;
        mgr.handle(FleetEvent::StreamHello {
            name: "box.invalid".into(),
            epoch,
            protocol: PROTOCOL + 1,
            version: "9.0.0".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            power_step: None,
        });
        mgr.handle(closed(epoch));
        assert!(matches!(state(&mgr), ServerState::VersionMismatch { update_remote: false, .. }));

        let (mut mgr, mut config) = one_server(true);
        let epoch = mgr.servers["box.invalid"].epoch;
        config.items.retain(|i| i.server.is_none());
        mgr.reconcile(&config);
        mgr.handle(closed(epoch));
        assert_eq!(state(&mgr), ServerState::Idle);
    }
}
