//! SSH to added servers: what to run there, and how to read what comes back. The app compiles this file too.

use std::ffi::{CStr, OsStr};
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::{fmt, thread};

use serde::Deserialize;
use serde::de::DeserializeOwned;

/// What `spo2 stream` speaks.
pub const PROTOCOL: u32 = 1;
/// What a script says when the server has no `spo2`.
pub const MISSING: &str = "__SPO2_MISSING__";
const SYSTEM: &str = "__SPO2_SYS__\t";

/// What `uname` calls a server's system and processor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct System {
    pub os: String,
    pub arch: String,
}

impl System {
    pub fn is_linux(&self) -> bool { self.os == "Linux" }
}

impl fmt::Display for System {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "{} {}", self.os, self.arch) }
}

/// Why a server gives no readings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Nobody has said yet that this key is the server's own.
    Untrusted(HostKey),
    HostKeyChanged(String),
    AuthFailed(String),
    #[allow(dead_code)]
    LoginTimedOut,
    Unreachable(String),
    MissingSpo2(System),
    VersionMismatch { system: System, update_remote: bool, reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKey {
    pub fingerprint: String,
    pub lines: Vec<String>,
    pub known_hosts: PathBuf,
}

impl HostKey {
    /// Saves it where `ssh` looks for it.
    pub fn trust(&self) -> io::Result<()> {
        if let Some(folder) = self.known_hosts.parent() {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
        }
        let before = fs::read_to_string(&self.known_hosts).unwrap_or_default();
        let mut add = String::new();
        if !before.is_empty() && !before.ends_with('\n') {
            add.push('\n');
        }
        for line in self.lines.iter().filter(|new| !before.lines().any(|l| l.trim() == *new)) {
            add.push_str(line);
            add.push('\n');
        }
        let mut file = OpenOptions::new().create(true).append(true).mode(0o600).open(&self.known_hosts)?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(add.as_bytes())
    }
}

/// Copies the new `spo2` of `size` bytes from stdin into place. A lost connection ends stdin just as
/// the end of the file does, so only the size tells that all of it came. Each copy has its own file,
/// as one cut off here may still be writing there when the next starts. A server that systemd runs
/// starts again, as it would otherwise go on as the old version.
pub fn install_script(size: usize) -> String {
    format!(r#"dir="$HOME/.local/bin"
part="$dir/spo2.part.$$"
mkdir -p "$dir" &&
cat > "$part" &&
[ $(wc -c < "$part") -eq {size} ] &&
chmod 0755 "$part" &&
version=$("$part" --version) &&
mv -f "$part" "$dir/spo2" || {{ rm -f "$part"; exit 1; }}
[ ! -e "$HOME/.config/systemd/user/spo2.service" ] || systemctl --user try-restart spo2.service >/dev/null 2>&1 || :
printf '%s\n' "$version""#)
}

/// What to pass to `ssh` so that `sh` runs `script`, whatever the login shell is. In single quotes,
/// csh still expands `!` and rejects newlines, and fish still unescapes `\\` and `\'`. So those go
/// as octal, for `printf` to undo. `exec` leaves no login shell between sshd and `spo2`.
pub fn login_command(script: &str) -> String {
    let mut out = String::from(r#"exec sh -c 'eval "$(printf %b "$1")"' sh '"#);
    for b in script.bytes() {
        if matches!(b, b' '..=b'~') && !matches!(b, b'\'' | b'\\' | b'!') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("\\0{b:03o}"));
        }
    }
    out.push('\'');
    out
}

pub fn shell_quote(arg: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_./:+,@%".contains(&b);
    if !arg.is_empty() && arg.bytes().all(plain) {
        return arg.to_owned();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

/// Does `first` on the server, then becomes its `spo2` with `args`.
pub fn spo2_script(first: &str, args: &[impl AsRef<str>]) -> String {
    let args: Vec<_> = args.iter().map(|a| shell_quote(a.as_ref())).collect();
    // All in one line, as the shell names the line when `first` fails.
    format!(
        "export PATH=\"$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; \
        SPO2=/Applications/SpO2.app/Contents/Helpers/spo2; \
        if command -v spo2 >/dev/null 2>&1; then SPO2=$(command -v spo2); \
        elif [ -n \"${{SPO2_NO_APP_FALLBACK:-}}\" ] || ! [ -x $SPO2 ]; then echo {MISSING} >&2; exit 127; fi; \
        {first}exec \"$SPO2\" {}",
        args.join(" ")
    )
}

/// Whether `home` is a stand-in, as in tests. `ssh` always takes the user's real one.
fn is_stand_in(home: &Path) -> bool {
    // SAFETY: what `getpwuid` points to lasts until the next call. It is null for an unknown user.
    let real = unsafe {
        let user = libc::getpwuid(libc::getuid());
        if user.is_null() || (*user).pw_dir.is_null() {
            return false;
        }
        PathBuf::from(OsStr::from_bytes(CStr::from_ptr((*user).pw_dir).to_bytes()))
    };
    let resolved = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    resolved(&real) != resolved(home)
}

fn program(variable: &str, default: &str) -> Command {
    let path = std::env::var_os(variable).filter(|v| !v.is_empty());
    Command::new(path.as_deref().unwrap_or(OsStr::new(default)))
}

fn ssh(home: &Path) -> Command {
    let mut ssh = program("SPO2_SSH", "ssh");
    ssh.args(["-T", "-oBatchMode=yes", "-oStrictHostKeyChecking=yes", "-oServerAliveInterval=5", "-oServerAliveCountMax=3"]);
    ssh.arg(format!("-oConnectTimeout={}", crate::CONNECT_SECS));
    if is_stand_in(home) {
        let config = Some(home.join(".ssh/config")).filter(|file| file.is_file());
        ssh.arg("-F").arg(config.unwrap_or_else(|| "/dev/null".into()));
        ssh.arg(format!("-oUserKnownHostsFile={}", home.join(".ssh/known_hosts").display()));
        ssh.arg("-oGlobalKnownHostsFile=/dev/null");
    }
    ssh
}

/// `ssh`, to run `script` on the server `target`.
pub fn remote(home: &Path, target: &str, script: &str) -> Command {
    let mut ssh = ssh(home);
    ssh.args(["--", target, &login_command(script)]);
    ssh.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    ssh
}

/// `ssh`, to run `spo2 stream` for [`follow`] or [`probe`].
pub fn stream(home: &Path, target: &str, args: &[&str]) -> Command {
    let spo2 = spo2_script("", &[&["stream"], args].concat());
    remote(home, target, &format!("printf '{SYSTEM}%s\\t%s\\n' \"$(uname -s)\" \"$(uname -m)\"; {spo2}"))
}

/// `ssh`, to run `spo2 stream --history` with stdin piped for `watch` and `connections`.
#[allow(dead_code)]
pub fn stream_history(home: &Path, target: &str, args: &[&str]) -> Command {
    let mut ssh = stream(home, target, args);
    ssh.stdin(Stdio::piped());
    ssh
}

/// One decoded message from a remote stream.
pub enum FollowItem<M> {
    Hello(Hello),
    Message(M),
}

/// Why a followed stream ended.
#[derive(Debug, PartialEq, Eq)]
pub enum FollowEnd {
    /// The server's key isn't trusted yet.
    Untrusted,
    /// An older `spo2 stream` rejected `--history`.
    UnsupportedHistory,
    /// Another error or disconnect.
    Trouble(Trouble),
}

/// A line that `spo2 stream` prints.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum StreamLine<S> {
    Hello(Hello),
    Sample(S),
}

#[derive(Clone, Debug, Deserialize)]
#[allow(dead_code)]
pub struct Hello {
    protocol: u32,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub os: String,
    pub power_step: Option<String>,
    #[serde(default)]
    pub interval_secs: Option<u32>,
    #[serde(default)]
    pub history: Option<bool>,
    #[serde(default)]
    pub history_hours: Option<u32>,
    #[serde(default)]
    pub history_id: Option<String>,
    #[serde(skip)]
    pub system: System,
}

impl Hello {
    /// Whether the server's `spo2` is older than this one.
    pub fn is_outdated(&self) -> bool { is_older(&self.version, env!("CARGO_PKG_VERSION")) }
}

fn is_older(version: &str, than: &str) -> bool {
    let numbers = |v: &str| v.split('-').next()?.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>();
    numbers(version).zip(numbers(than)).is_some_and(|(a, b)| a < b)
}

#[derive(Deserialize)]
struct Kind<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
}

/// Passes on each line of `spo2 stream` until `ssh` ends, then says why it did.
pub fn follow_messages<M: DeserializeOwned>(
    target: &str,
    mut ssh: Child,
    once: bool,
    history: bool,
    mut each: impl FnMut(FollowItem<M>),
) -> FollowEnd {
    let (stdout, stderr) = (ssh.stdout.take().expect("piped"), ssh.stderr.take().expect("piped"));
    let stderr = thread::spawn(move || {
        let mut said = Vec::new();
        stderr.take(1 << 16).read_to_end(&mut said).ok();
        String::from_utf8_lossy(&said).into_owned()
    });
    let (mut system, mut greeted, mut mismatch) = (None, false, None);
    for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        if let Some((os, arch)) = line.strip_prefix(SYSTEM).and_then(|names| names.split_once('\t')) {
            system = Some(System { os: os.trim().to_owned(), arch: arch.trim().to_owned() });
            continue;
        }
        if serde_json::from_str::<Kind<'_>>(&line).is_ok_and(|k| k.kind == "hello") {
            let Ok(mut hello) = serde_json::from_str::<Hello>(&line) else { continue };
            hello.system = system.clone().unwrap_or_default();
            let (protocol, update_remote) = (hello.protocol, hello.protocol < PROTOCOL);
            if protocol == PROTOCOL {
                greeted = true;
                each(FollowItem::Hello(hello));
                continue;
            }
            let reason = if update_remote {
                format!("{target} has an older spo2 (protocol {protocol}, this client needs {PROTOCOL}). Update spo2 on {target}.")
            } else {
                format!("{target} has a newer spo2 (protocol {protocol}, this client knows {PROTOCOL}). Update SpO2 on this computer.")
            };
            mismatch = Some(Trouble::VersionMismatch { system: hello.system, update_remote, reason });
            // SAFETY: it is our own child, not yet waited for.
            unsafe { libc::kill(ssh.id() as i32, libc::SIGTERM) };
            break;
        }
        if let Ok(message) = serde_json::from_str::<M>(&line) {
            each(FollowItem::Message(message));
        }
    }
    let code = ssh.wait().ok().and_then(|status| status.code());
    let said = stderr.join().unwrap_or_default();
    let lost = |fallback| FollowEnd::Trouble(Trouble::Unreachable(short_reason(&said, fallback)));
    match system {
        _ if let Some(trouble) = mismatch => FollowEnd::Trouble(trouble),
        _ if greeted => lost("Disconnected"),
        Some(system) if said.contains(MISSING) => FollowEnd::Trouble(Trouble::MissingSpo2(system)),
        _ if code == Some(255) => classify_ssh_error(&said).map_or(FollowEnd::Untrusted, FollowEnd::Trouble),
        Some(_) if history && code == Some(2) && said.contains("--history") => FollowEnd::UnsupportedHistory,
        Some(system) if once || said.contains("no command \"stream\"") => {
            let reason = format!("{target} has an older spo2 that doesn't support streaming. Update spo2 on {target}.");
            FollowEnd::Trouble(Trouble::VersionMismatch { system, update_remote: true, reason })
        }
        _ => lost(if once { "remote check failed" } else { "Disconnected" }),
    }
}

/// Passes on each line of `spo2 stream` until `ssh` ends, then says why it did. That is `None` when the
/// server's key isn't trusted yet. `once` is for a `spo2` that should stop after one reading.
pub fn follow<S: DeserializeOwned>(
    target: &str,
    ssh: Child,
    once: bool,
    mut each: impl FnMut(StreamLine<S>),
) -> Option<Trouble> {
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "lowercase")]
    enum SampleOnly<S> {
        Sample(S),
    }
    match follow_messages::<SampleOnly<S>>(target, ssh, once, false, |item| match item {
        FollowItem::Hello(hello) => each(StreamLine::Hello(hello)),
        FollowItem::Message(SampleOnly::Sample(sample)) => each(StreamLine::Sample(sample)),
    }) {
        FollowEnd::Untrusted => None,
        FollowEnd::UnsupportedHistory => Some(Trouble::Unreachable("Disconnected".into())),
        FollowEnd::Trouble(trouble) => Some(trouble),
    }
}

/// The server's one reading, from `spo2 stream --once`.
pub fn probe<S: DeserializeOwned>(home: &Path, target: &str, ssh: Child) -> Result<(Hello, Option<S>), Trouble> {
    let (mut hello, mut sample) = (None, None);
    let ended = follow(target, ssh, true, |line| match line {
        StreamLine::Hello(said) => hello = Some(said),
        StreamLine::Sample(taken) => sample = Some(taken),
    });
    match hello {
        Some(hello) => Ok((hello, sample)),
        None => Err(ended.unwrap_or_else(|| scan_host_key(home, target))),
    }
}

/// Fetches the key of a server that isn't trusted yet, for the user to check.
pub fn scan_host_key(home: &Path, target: &str) -> Trouble {
    host_key(home, target).map_or_else(Trouble::Unreachable, Trouble::Untrusted)
}

fn host_key(home: &Path, target: &str) -> Result<HostKey, String> {
    let out = ssh(home).args(["-G", "--", target]).output().map_err(|e| format!("can't run ssh: {e}"))?;
    if !out.status.success() {
        return Err(short_reason(&String::from_utf8_lossy(&out.stderr), "can't resolve SSH server"));
    }
    let settings = String::from_utf8_lossy(&out.stdout);
    let setting = |name: &str| settings.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' '));
    let (host, port) = (setting("hostname").unwrap_or(target), setting("port").unwrap_or("22"));
    let alias = setting("hostkeyalias").filter(|alias| *alias != "none");
    let known_hosts = setting("userknownhostsfile").and_then(|files| files.split_whitespace().next());
    let known_hosts = known_hosts.unwrap_or("~/.ssh/known_hosts");

    let scan = program("SPO2_SSH_KEYSCAN", "ssh-keyscan").args(["-T", "5", "-t", "ed25519,ecdsa,rsa", "-p", port, host]).output();
    let scan = scan.map_err(|e| format!("can't run ssh-keyscan: {e}"))?;
    let mut lines: Vec<String> = String::from_utf8_lossy(&scan.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| match (alias, line.split_once(' ')) {
            (Some(alias), Some((_, key))) => format!("{alias} {key}"),
            _ => line.to_owned(),
        })
        .collect();
    lines.sort();
    lines.dedup();
    if lines.is_empty() {
        return Err(format!("can't fetch host key fingerprint for {target} (run: ssh {target})"));
    }

    let mut keygen = Command::new("ssh-keygen");
    keygen.args(["-lf", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut keygen = keygen.spawn().map_err(|e| format!("can't run ssh-keygen: {e}"))?;
    keygen.stdin.take().expect("piped").write_all((lines.join("\n") + "\n").as_bytes()).ok();
    let out = keygen.wait_with_output().map_err(|e| format!("ssh-keygen failed: {e}"))?;
    let fingerprint = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if !out.status.success() || fingerprint.is_empty() {
        return Err(short_reason(&String::from_utf8_lossy(&out.stderr), "can't fingerprint host key"));
    }
    let known_hosts = known_hosts.strip_prefix("~/").map_or_else(|| known_hosts.into(), |rest| home.join(rest));
    Ok(HostKey { fingerprint, lines, known_hosts })
}

/// The `spo2` to copy to a server. `mac` is the one for Macs, and `data` is SpO2's folder.
pub fn binary_for(system: &System, mac: Option<PathBuf>, data: &Path) -> Result<Vec<u8>, String> {
    let given = |variable| std::env::var_os(variable).map(PathBuf::from);
    let mut places = Vec::new();
    let nowhere = match (&*system.os.to_ascii_lowercase(), &*system.arch.to_ascii_lowercase()) {
        ("darwin" | "macos", "arm64" | "aarch64") => {
            places.extend(given("SPO2_MAC_BIN").into_iter().chain(mac));
            "no Apple Silicon macOS spo2 binary is available here to copy"
        }
        ("linux", "x86_64" | "amd64") => {
            places.extend(given("SPO2_LINUX_BIN"));
            let exe = std::env::current_exe().and_then(fs::canonicalize).unwrap_or_default();
            for (i, folder) in exe.ancestors().skip(1).take(5).enumerate() {
                if i == 0 {
                    places.extend(["", "../Resources", "../Helpers"].map(|near| folder.join(near).join("spo2-linux-x86_64")));
                }
                places.push(folder.join("dist/spo2-linux-x86_64"));
                places.push(folder.join("target/x86_64-unknown-linux-musl/release/spo2"));
                places.push(folder.join("engine/target/x86_64-unknown-linux-musl/release/spo2"));
            }
            if let Some(dir) = mac.as_deref().and_then(Path::parent) {
                places.push(dir.join("spo2-linux-x86_64"));
                places.push(dir.join("../Resources/spo2-linux-x86_64"));
            }
            places.push(data.join("spo2-linux-x86_64"));
            "no x86-64 Linux spo2 binary found locally. Build it with: cargo run --manifest-path bundle/Cargo.toml -- linux"
        }
        _ => return Err(format!("this server runs {system}; v1 supports Apple Silicon Macs and x86-64 Linux")),
    };
    let path = places.into_iter().find(|path| path.is_file()).ok_or(nowhere)?;
    fs::read(&path).map_err(|e| format!("can't read {}: {e}", path.display()))
}

/// Without what ssh prints on connections that work.
fn telling_lines(stderr: &str) -> impl DoubleEndedIterator<Item = &str> {
    stderr.lines().map(|l| l.trim().trim_matches(['@', ' '])).filter(|l| {
        !l.is_empty()
            && !l.starts_with("** ")
            && !l.starts_with("Warning: Permanently added")
            && !l.starts_with("Pseudo-terminal")
    })
}

/// Why `ssh` couldn't connect. `None` when the server's key isn't trusted yet.
pub fn classify_ssh_error(stderr: &str) -> Option<Trouble> {
    let find = |tells: fn(&str) -> bool| {
        telling_lines(stderr).find(|l| tells(&l.to_ascii_lowercase())).map(str::to_owned)
    };
    if let Some(line) = find(|l| {
        l.contains("remote host identification has changed")
            || (l.starts_with("offending ") && l.contains(" key"))
            || (l.contains("host key for") && l.contains("has changed"))
    }) {
        return Some(Trouble::HostKeyChanged(line));
    }
    if find(|l| {
        l.contains("host key verification failed")
            || (l.contains("no ") && l.contains("host key is known for"))
            || l.contains("the authenticity of host")
    })
    .is_some()
    {
        return None;
    }
    if let Some(line) = find(|l| {
        l.contains("permission denied (")
            || l.contains("agent refused operation")
            || l.contains("signing failed")
            || l.contains("too many authentication failures")
            || l.contains("no more authentication methods")
            || l.contains("authentication failed")
    }) {
        return Some(Trouble::AuthFailed(line));
    }
    // These name the cause, and ssh prints vaguer lines after them.
    let cause = find(|l| {
        l.starts_with("ssh: ") || l.contains("open failed: ") || l.contains("bad configuration option")
    });
    let last = || telling_lines(stderr).next_back().unwrap_or("can't reach server over SSH").to_owned();
    Some(Trouble::Unreachable(cause.unwrap_or_else(last)))
}

/// Why a remote command failed: what `spo2` said there, or else the last line. A server's banner
/// and its shell's startup files may print before either.
pub fn short_reason(stderr: &str, fallback: &str) -> String {
    telling_lines(stderr)
        .rev()
        .find_map(|l| l.strip_prefix("spo2: "))
        .or_else(|| telling_lines(stderr).next_back())
        .unwrap_or(fallback)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};

    use super::*;

    const NOISE: &str = "** WARNING: connection is not using a post-quantum key exchange algorithm.\n\
** This session may be vulnerable to \"store now, decrypt later\" attacks.\n\
*** Authorized use only. Offending users lose access. ***\n";

    #[test]
    fn every_login_shell_passes_arguments_through_unchanged() {
        let long = "x".repeat(20_000);
        let args = [
            "a'b", "$HOME", "`id`", "", "=ls", "a=b", "*", "~", "!x", "it's !! 'q'", "back\\slash", "two\\\\", "end\\",
            "é", "l1\nl2\n", "tab\t", "{a,b}", "%s\\n", "\"", &long,
        ];
        let quoted: Vec<String> = args.iter().map(|a| shell_quote(a)).collect();
        let command = login_command(&format!("printf '%s\\0' {}", quoted.join(" ")));
        let wanted: String = args.iter().map(|a| format!("{a}\0")).collect();
        for shell in ["sh", "bash", "zsh", "dash", "ksh", "tcsh", "fish"] {
            let folders = ["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"];
            let Some(path) = folders.iter().map(|f| Path::new(f).join(shell)).find(|p| p.is_file()) else { continue };
            let out = Command::new(path).arg("-c").arg(&command).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), wanted, "{shell}: {}", String::from_utf8_lossy(&out.stderr));
        }
    }

    #[test]
    fn a_copy_that_is_cut_off_leaves_the_old_spo2_in_place() {
        let home = std::env::temp_dir().join(format!("spo2 install {}", std::process::id()));
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("spo2"), "old").unwrap();
        let tools = home.join("tools");
        fs::create_dir_all(&tools).unwrap();
        fs::write(tools.join("systemctl"), "#!/bin/sh\necho \"$@\" >> \"$HOME/asked\"\n").unwrap();
        fs::set_permissions(tools.join("systemctl"), fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("{}:{}", tools.display(), std::env::var("PATH").unwrap());
        let new = "#!/bin/sh\necho spo2 9.9.9\n";
        let copy = |sent: &str| {
            let mut sh = Command::new("sh")
                .args(["-c", &login_command(&install_script(new.len()))])
                .env("HOME", &home)
                .env("PATH", &path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            sh.stdin.take().unwrap().write_all(sent.as_bytes()).unwrap();
            let out = sh.wait_with_output().unwrap();
            let files = fs::read_dir(&bin).unwrap().count();
            (out.status.success(), String::from_utf8(out.stdout).unwrap(), fs::read_to_string(bin.join("spo2")).unwrap(), files)
        };
        assert_eq!(copy(&new[..20]), (false, String::new(), "old".to_owned(), 1));
        assert_eq!(copy(new), (true, "spo2 9.9.9\n".to_owned(), new.to_owned(), 1));
        assert!(!home.join("asked").exists());
        // Where history is on, the server that is running has to become the new one.
        fs::create_dir_all(home.join(".config/systemd/user")).unwrap();
        fs::write(home.join(".config/systemd/user/spo2.service"), "").unwrap();
        assert!(copy(new).0);
        assert_eq!(fs::read_to_string(home.join("asked")).unwrap(), "--user try-restart spo2.service\n");
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn ssh_failures_are_told_apart_and_name_their_cause_behind_a_banner() {
        let reached = |words: &str| Some(Trouble::Unreachable(words.to_owned()));
        let refused = "ssh: connect to host 10.0.0.9 port 22: Connection refused";
        for (said, wanted) in [
            (
                "No ED25519 host key is known for box and you have requested strict checking.\nHost key verification failed.\n",
                None,
            ),
            (
                "@@@@@@@@@@@@@\r\n@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\r\n@@@@@@@@@@@@@\r\nOffending ED25519 key in /home/u/.ssh/known_hosts:3\r\nHost key verification failed.\r\n",
                Some(Trouble::HostKeyChanged("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!".to_owned())),
            ),
            (
                "u@box: Permission denied (publickey).\r\n",
                Some(Trouble::AuthFailed("u@box: Permission denied (publickey).".to_owned())),
            ),
            (
                "spo2: warning: other work took over 15%\nTimeout, server box not responding.\r\n",
                reached("Timeout, server box not responding."),
            ),
            (
                "ssh: connect to host 10.0.0.9 port 22: Connection refused\r\nConnection closed by UNKNOWN port 65535\r\n",
                reached(refused),
            ),
            (
                "channel 0: open failed: connect failed: Connection refused\nstdio forwarding failed\nConnection closed by UNKNOWN port 65535\n",
                reached("channel 0: open failed: connect failed: Connection refused"),
            ),
            ("", reached("can't reach server over SSH")),
        ] {
            // Nothing is left to tell from when only the banner came.
            let before = if said.is_empty() { "" } else { NOISE };
            assert_eq!(classify_ssh_error(&format!("{before}{said}")), wanted);
        }
    }

    #[test]
    fn an_older_version_is_told_from_the_same_and_newer_ones() {
        assert!(is_older("0.0.9", "0.1.0"));
        assert!(!is_older("0.1.0", "0.1.0"));
        assert!(!is_older("0.2.0", "0.1.0"));
    }

    #[test]
    fn a_remote_error_is_found_behind_a_banner() {
        assert_eq!(short_reason(&format!("{NOISE}spo2: history is off\n"), "failed"), "history is off");
        assert_eq!(short_reason(&format!("{NOISE}mkdir: Read-only file system\n"), "failed"), "mkdir: Read-only file system");
        assert_eq!(short_reason("** WARNING: not post-quantum\n", "failed"), "failed");
    }
}
