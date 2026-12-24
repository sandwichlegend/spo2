use std::ffi::CStr;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;

use serde::Deserialize;

use crate::command::Failure;
use crate::message::PROTOCOL;
use crate::settings::{PRIVATE, home_dir};
pub use crate::ssh_shared::short_reason;
use crate::ssh_shared::{
    SshFailure, classify_ssh_error, install_script, login_command, probe_script, remote_spo2_script,
};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ProbeSample {
    pub cpu_usage: Option<f32>,
    pub memory_total: u64,
    pub memory_used: u64,
    pub cpu_temp: Option<f32>,
}

const CONNECT_TIMEOUT_SECS: &str = "10";
const SERVER_ALIVE_INTERVAL: &str = "5";
const SERVER_ALIVE_COUNT_MAX: &str = "3";

#[derive(Debug)]
pub enum ProbeOutcome {
    Ready {
        os: String,
        arch: String,
        version: String,
        outdated: bool,
        power_step: Option<String>,
        sample: Option<ProbeSample>,
    },
    UntrustedHost {
        fingerprint: String,
        key_lines: Vec<String>,
        known_hosts_path: PathBuf,
    },
    HostKeyChanged(String),
    AuthFailed(String),
    Unreachable(String),
    MissingSpo2 {
        os: String,
        arch: String,
    },
    VersionMismatch {
        os: String,
        arch: String,
        update_remote: bool,
        message: String,
    },
}

#[derive(Debug)]
pub struct HostKeyScan {
    pub fingerprint: String,
    pub key_lines: Vec<String>,
    pub known_hosts_path: PathBuf,
}

#[derive(Deserialize)]
struct StreamHello {
    #[serde(rename = "type")]
    kind: String,
    protocol: u32,
    #[serde(default)]
    version: String,
    #[serde(default)]
    power_step: Option<String>,
}

pub fn ssh_program() -> String {
    std::env::var("SPO2_SSH").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "ssh".to_owned())
}

pub fn pw_home_dir() -> Option<PathBuf> {
    // SAFETY: `getpwuid` returns a pointer to static passwd data or null for current uid.
    let pw = unsafe { libc::getpwuid(libc::getuid()) };
    if pw.is_null() {
        return None;
    }
    // SAFETY: `pw` is non-null and `pw_dir` is a NUL-terminated path when non-null.
    let dir = unsafe { (*pw).pw_dir };
    if dir.is_null() {
        return None;
    }
    // SAFETY: `dir` is a valid C string from passwd.
    let bytes = unsafe { CStr::from_ptr(dir) }.to_bytes();
    Some(PathBuf::from(String::from_utf8_lossy(bytes).into_owned()))
}

pub fn isolated_home(home: &Path) -> bool {
    let real = pw_home_dir().and_then(|p| fs::canonicalize(&p).ok().or(Some(p)));
    let given = fs::canonicalize(home).ok().or_else(|| Some(home.to_path_buf()));
    real.is_some() && real != given
}

pub fn ssh_base_command(home: &Path) -> Command {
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

pub fn check_protocol(remote: u32, server: &str) -> Result<(), (bool, String)> {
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

pub fn check_schema(remote_schema: u32, server: &str) -> Result<(), Failure> {
    if remote_schema == 1 {
        Ok(())
    } else if remote_schema < 1 {
        Err(Failure::nothing(format!(
            "{server} has an older spo2 (schema {remote_schema}). Update spo2 on {server}."
        )))
    } else {
        Err(Failure::nothing(format!(
            "{server} has a newer spo2 (schema {remote_schema}). Update SpO2 on this computer."
        )))
    }
}

pub fn parse_semver(version: &str) -> Option<(u32, u32, u32)> {
    let clean = version.trim().strip_prefix("spo2 ").unwrap_or(version.trim());
    let clean = clean.split('-').next().unwrap_or(clean);
    let mut parts = clean.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

pub fn version_is_older(remote: &str, local: &str) -> bool {
    match (parse_semver(remote), parse_semver(local)) {
        (Some(r), Some(l)) => r < l,
        _ => false,
    }
}

struct ResolvedSsh {
    hostname: String,
    port: u16,
    host_key_alias: Option<String>,
    known_hosts_path: PathBuf,
}

fn resolve_ssh_target(home: &Path, target: &str) -> Result<ResolvedSsh, String> {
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
                    known_hosts = Some(expand_tilde(first, home));
                }
            }
            _ => {}
        }
    }
    let known_hosts_path = if isolated_home(home) {
        home.join(".ssh/known_hosts")
    } else {
        known_hosts.unwrap_or_else(|| home.join(".ssh/known_hosts"))
    };
    Ok(ResolvedSsh { hostname, port, host_key_alias: alias, known_hosts_path })
}

fn expand_tilde(path: &str, home: &Path) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
}

pub fn scan_host_key(home: &Path, target: &str) -> Result<HostKeyScan, String> {
    let resolved = resolve_ssh_target(home, target)?;
    let keyscan = std::env::var("SPO2_SSH_KEYSCAN").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "ssh-keyscan".to_owned());
    let scan = Command::new(&keyscan)
        .args(["-T", "5", "-t", "ed25519,ecdsa,rsa", "-p", &resolved.port.to_string(), &resolved.hostname])
        .output()
        .map_err(|e| format!("can't run {keyscan}: {e}"))?;
    let mut key_lines: Vec<String> = String::from_utf8_lossy(&scan.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|line| rewrite_alias(line, resolved.host_key_alias.as_deref()))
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
    Ok(HostKeyScan { fingerprint, key_lines, known_hosts_path: resolved.known_hosts_path })
}

fn rewrite_alias(line: &str, alias: Option<&str>) -> String {
    let Some(alias) = alias else { return line.to_owned() };
    match line.split_once(char::is_whitespace) {
        Some((_, rest)) => format!("{alias} {}", rest.trim_start()),
        None => line.to_owned(),
    }
}

pub fn trust_host_key(known_hosts_path: &Path, key_lines: &[String]) -> io::Result<()> {
    if let Some(parent) = known_hosts_path.parent() {
        fs::create_dir_all(parent)?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    }
    let existing = fs::read_to_string(known_hosts_path).unwrap_or_default();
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
    let mut file = OpenOptions::new().create(true).append(true).mode(PRIVATE).open(known_hosts_path)?;
    file.set_permissions(fs::Permissions::from_mode(PRIVATE))?;
    file.write_all(add.as_bytes())
}

pub fn probe(home: &Path, target: &str) -> ProbeOutcome {
    let mut cmd = ssh_base_command(home);
    cmd.arg("--").arg(target).arg(login_command(&probe_script()));
    let out = match cmd.output() {
        Ok(out) => out,
        Err(e) => return ProbeOutcome::Unreachable(format!("can't run ssh: {e}")),
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.code() == Some(255) && !stdout.contains("__SPO2_SYS__") {
        return match classify_ssh_error(&stderr) {
            SshFailure::UntrustedHost => match scan_host_key(home, target) {
                Ok(scan) => ProbeOutcome::UntrustedHost {
                    fingerprint: scan.fingerprint,
                    key_lines: scan.key_lines,
                    known_hosts_path: scan.known_hosts_path,
                },
                Err(why) => ProbeOutcome::Unreachable(why),
            },
            SshFailure::HostKeyChanged(why) => ProbeOutcome::HostKeyChanged(why),
            SshFailure::AuthFailed(why) => ProbeOutcome::AuthFailed(why),
            SshFailure::Unreachable(why) => ProbeOutcome::Unreachable(why),
        };
    }

    let (mut os, mut arch, mut remote_version) = (String::new(), String::new(), String::new());
    let mut missing = false;
    let mut hello: Option<StreamHello> = None;
    let mut sample: Option<ProbeSample> = None;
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
                && let Ok(s) = serde_json::from_str::<ProbeSample>(line)
            {
                sample = Some(s);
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
            message: format!(
                "{target} has an older spo2 that doesn't support streaming. Update spo2 on {target}."
            ),
        };
    };
    if let Err((update_remote, message)) = check_protocol(hello.protocol, target) {
        return ProbeOutcome::VersionMismatch { os, arch, update_remote, message };
    }
    let version = if hello.version.is_empty() { remote_version } else { hello.version };
    let outdated = version_is_older(&version, env!("CARGO_PKG_VERSION"));
    ProbeOutcome::Ready { os, arch, version, outdated, power_step: hello.power_step, sample }
}

pub fn locate_binary(os: &str, arch: &str) -> Result<PathBuf, Failure> {
    let os_norm = os.to_ascii_lowercase();
    let arch_norm = arch.to_ascii_lowercase();
    if (os_norm == "darwin" || os_norm == "macos") && (arch_norm == "arm64" || arch_norm == "aarch64") {
        if let Some(path) = std::env::var_os("SPO2_MAC_BIN").filter(|v| !v.is_empty()).map(PathBuf::from)
            && path.is_file()
        {
            return Ok(path);
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Ok(path) = crate::install::own_path() {
            return Ok(path);
        }
        return Err(Failure::nothing("no Apple Silicon macOS spo2 binary is available here to copy"));
    }
    if os_norm == "linux" && (arch_norm == "x86_64" || arch_norm == "amd64") {
        if let Some(path) = std::env::var_os("SPO2_LINUX_BIN").filter(|v| !v.is_empty()).map(PathBuf::from)
            && path.is_file()
        {
            return Ok(path);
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
                candidates.push(ancestor.join("target/x86_64-unknown-linux-musl/release/spo2"));
                candidates.push(ancestor.join("engine/target/x86_64-unknown-linux-musl/release/spo2"));
            }
        }
        let data = crate::machine::data_dir(&home_dir());
        candidates.push(data.join("spo2-linux-x86_64"));
        if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
            return Ok(found);
        }
        return Err(Failure::nothing(
            "no x86-64 Linux spo2 binary found locally. Build it with: cargo run --manifest-path bundle/Cargo.toml -- linux",
        ));
    }
    Err(Failure::nothing(format!(
        "this server runs {os} {arch}; v1 supports Apple Silicon Macs and x86-64 Linux"
    )))
}

pub fn install_remote_spo2(home: &Path, target: &str, os: &str, arch: &str) -> Result<String, Failure> {
    let binary = locate_binary(os, arch)?;
    let bytes = fs::read(&binary)
        .map_err(|e| Failure::nothing(format!("can't read {}: {e}", binary.display())))?;
    let mut cmd = ssh_base_command(home);
    cmd.arg("--")
        .arg(target)
        .arg(login_command(&install_script(bytes.len())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| Failure::nothing(format!("can't run ssh: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&bytes)
            .map_err(|e| Failure::nothing(format!("can't send spo2 to {target}: {e}")))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| Failure::nothing(format!("installing spo2 on {target} failed: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(Failure::nothing(format!(
            "couldn't install spo2 on {target}: {}",
            short_reason(&stderr, "remote install failed")
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub fn enable_remote_history(home: &Path, target: &str) -> Result<String, Failure> {
    let script = remote_spo2_script(&["history".to_owned(), "on".to_owned()], None, false);
    let mut cmd = ssh_base_command(home);
    cmd.arg("--").arg(target).arg(login_command(&script));
    let out = cmd.output().map_err(|e| Failure::nothing(format!("can't run ssh: {e}")))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(Failure::nothing(short_reason(&stderr, "couldn't turn history on")));
    }
    Ok(stdout.trim().to_owned())
}

pub struct RemoteOutput {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

pub fn run_remote_spo2(home: &Path, target: &str, args: &[String]) -> Result<RemoteOutput, Failure> {
    let script = remote_spo2_script(args, None, false);
    let mut cmd = ssh_base_command(home);
    cmd.arg("--").arg(target).arg(login_command(&script));
    let out = cmd.output().map_err(|e| Failure::nothing(format!("can't run ssh: {e}")))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if out.status.code() == Some(255) {
        return Err(ssh_failure_to_error(target, &stderr));
    }
    if out.status.code() == Some(127) && stderr.contains("__SPO2_MISSING__") {
        return Err(Failure::nothing(format!(
            "spo2 isn't installed on {target}. Run: spo2 servers add {target}"
        )));
    }
    Ok(RemoteOutput { code: u8::try_from(out.status.code().unwrap_or(1)).unwrap_or(1), stdout, stderr })
}

pub fn ssh_failure_to_error(target: &str, stderr: &str) -> Failure {
    match classify_ssh_error(stderr) {
        SshFailure::UntrustedHost => Failure::nothing(format!(
            "{target} isn't trusted yet (host key unknown). Run in a terminal: spo2 servers add {target}"
        )),
        SshFailure::HostKeyChanged(why) => Failure::nothing(format!("{target}: {why}")),
        SshFailure::AuthFailed(why) => Failure::nothing(format!("{target}: {why}")),
        SshFailure::Unreachable(why) => Failure::nothing(format!("{target}: {why}")),
    }
}

pub fn spawn_remote_run(
    home: &Path,
    target: &str,
    args: &[String],
    dir: Option<&str>,
) -> Result<Child, Failure> {
    let script = remote_spo2_script(args, dir, true);
    let mut cmd = ssh_base_command(home);
    cmd.arg("--")
        .arg(target)
        .arg(login_command(&script))
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped());
    cmd.spawn().map_err(|e| Failure { code: 125, words: format!("can't run ssh: {e}") })
}

/// Shows what the server writes to stderr, but for the lines with the tag. Those are the report, which
/// this returns with the tail of the rest, and word that the command took some input, which goes to `took`.
pub fn drain_tagged_stderr(stderr: impl io::Read, tag: &str, took: &Sender<()>) -> (Option<String>, String) {
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::new();
    let mut tagged = None;
    let mut captured = String::new();
    let report = format!("{tag}:");
    let took_line = format!("{tag}+\n");
    let mut err_out = io::stderr().lock();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                // It may come after half a line of the command's.
                if buf.ends_with(took_line.as_bytes()) {
                    buf.truncate(buf.len() - took_line.len());
                    took.send(()).ok();
                }
                if let Ok(text) = std::str::from_utf8(&buf)
                    && let Some(payload) = text.strip_prefix(report.as_str())
                {
                    tagged = Some(payload.trim().to_owned());
                    continue;
                }
                let text = String::from_utf8_lossy(&buf);
                if text.trim() != "__SPO2_MISSING__" {
                    err_out.write_all(&buf).ok();
                    err_out.flush().ok();
                }
                captured.push_str(&text);
                if captured.len() > 16384 {
                    let start = captured.ceil_char_boundary(captured.len() - 8192);
                    captured.drain(..start);
                }
            }
        }
    }
    (tagged, captured)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_protocol_names_which_side_to_update() {
        assert!(check_protocol(PROTOCOL, "prod").is_ok());
        let (update_remote, msg) = check_protocol(0, "prod").unwrap_err();
        assert!(update_remote && msg.contains("Update spo2 on prod"));
        let (update_remote, msg) = check_protocol(PROTOCOL + 1, "prod").unwrap_err();
        assert!(!update_remote && msg.contains("Update SpO2 on this computer"));
    }

    #[test]
    fn semver_comparison_detects_outdated_remote() {
        assert!(version_is_older("spo2 0.0.9", "0.1.0"));
        assert!(!version_is_older("spo2 0.1.0", "0.1.0"));
        assert!(!version_is_older("0.2.0", "0.1.0"));
    }
}
