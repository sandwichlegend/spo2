use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const DATA_REL: &str = if cfg!(target_os = "macos") {
    "Library/Application Support/SpO2"
} else {
    ".local/share/spo2"
};

/// The program on this side of the connection. `SPO2_CLIENT` puts another version there.
fn spo2_bin() -> PathBuf { program("SPO2_CLIENT") }

/// The program on the server. `SPO2_SERVER` puts another version there.
fn server_bin() -> PathBuf { program("SPO2_SERVER") }

fn program(var: &str) -> PathBuf {
    std::env::var_os(var).map_or_else(|| env!("CARGO_BIN_EXE_spo2").into(), PathBuf::from)
}

fn sshd_path() -> Option<&'static Path> {
    ["/usr/sbin/sshd", "/sbin/sshd", "/usr/bin/sshd"]
        .into_iter()
        .map(Path::new)
        .find(|p| p.is_file())
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Passes connections on to `port`, until the switch it returns is set. Then nothing gets through
/// either way, and nothing is closed.
fn relay(port: u16) -> (u16, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let own_port = listener.local_addr().unwrap().port();
    let silent = Arc::new(AtomicBool::new(false));
    let switch = Arc::clone(&silent);
    thread::spawn(move || {
        for near in listener.incoming().flatten() {
            let far = TcpStream::connect(("127.0.0.1", port)).unwrap();
            for (mut from, mut to) in [(near.try_clone().unwrap(), far.try_clone().unwrap()), (far, near)] {
                let silent = Arc::clone(&silent);
                thread::spawn(move || {
                    let mut data = [0; 65536];
                    while let Ok(len @ 1..) = from.read(&mut data) {
                        while silent.load(Ordering::Relaxed) {
                            thread::sleep(Duration::from_millis(100));
                        }
                        if to.write_all(&data[..len]).is_err() {
                            break;
                        }
                    }
                    to.shutdown(std::net::Shutdown::Both).ok();
                });
            }
        }
    });
    (own_port, switch)
}

/// The process ids a remote command wrote to `file`, once there are `count`.
fn wait_for_pids(file: &Path, count: usize) -> Vec<i32> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = fs::read_to_string(file).unwrap_or_default();
        let pids: Vec<i32> = text.split_whitespace().filter_map(|pid| pid.parse().ok()).collect();
        if pids.len() == count {
            return pids;
        }
        assert!(Instant::now() < deadline, "{}: remote children never started", file.display());
        thread::sleep(Duration::from_millis(50));
    }
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Whether all of them end in time. Kills them if not.
fn all_end(pids: &[i32], within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while pids.iter().any(|&pid| alive(pid)) {
        if Instant::now() >= deadline {
            for &pid in pids {
                // SAFETY: the test started these.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
    true
}

struct LocalSshFixture {
    root: PathBuf,
    client_home: PathBuf,
    remote_home: PathBuf,
    port: u16,
    sshd: Child,
}

impl LocalSshFixture {
    fn start(tag: &str, install_remote_spo2: bool) -> Option<Self> {
        let sshd = sshd_path()?;
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(format!("/tmp/spo2-fleet-{}-{tag}-{id}", std::process::id()));
        let client_home = root.join("client");
        let remote_home = root.join("remote");
        let sshd_dir = root.join("sshd");
        fs::create_dir_all(client_home.join(".ssh")).unwrap();
        fs::create_dir_all(remote_home.join(".local/bin")).unwrap();
        fs::create_dir_all(&sshd_dir).unwrap();
        fs::set_permissions(client_home.join(".ssh"), fs::Permissions::from_mode(0o700)).unwrap();

        if install_remote_spo2 {
            let link = remote_home.join(".local/bin/spo2");
            std::os::unix::fs::symlink(server_bin(), &link).unwrap();
        }

        let host_key = sshd_dir.join("host_key");
        let client_key = client_home.join(".ssh/id_ed25519");
        for key in [&host_key, &client_key] {
            let ok = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(key)
                .status()
                .unwrap()
                .success();
            assert!(ok, "ssh-keygen failed");
        }
        let pub_key = fs::read_to_string(client_key.with_extension("pub")).unwrap();
        let force_sh = sshd_dir.join("force.sh");
        fs::write(
            &force_sh,
            format!(
                "#!/bin/sh\nexport HOME={}\nexport SPO2_NO_APP_FALLBACK=1\nexport PATH=\"$HOME/.local/bin:/usr/bin:/bin\"\nexec /bin/sh -c \"$SSH_ORIGINAL_COMMAND\"\n",
                remote_home.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&force_sh, fs::Permissions::from_mode(0o755)).unwrap();
        let auth_keys = sshd_dir.join("authorized_keys");
        let forced = format!("command=\"{}\" {}", force_sh.display(), pub_key.trim());
        fs::write(&auth_keys, format!("{forced}\n")).unwrap();
        fs::set_permissions(&auth_keys, fs::Permissions::from_mode(0o600)).unwrap();

        let port = free_port();
        let sshd_cfg = sshd_dir.join("sshd_config");
        fs::write(
            &sshd_cfg,
            format!(
                "Port {port}\n\
ListenAddress 127.0.0.1\n\
HostKey {}\n\
AuthorizedKeysFile {}\n\
PidFile {}\n\
MaxStartups 100\n\
PasswordAuthentication no\n\
KbdInteractiveAuthentication no\n\
UsePAM no\n\
StrictModes no\n\
Subsystem sftp internal-sftp\n",
                host_key.display(),
                auth_keys.display(),
                sshd_dir.join("sshd.pid").display()
            ),
        )
        .unwrap();

        let mut sshd_child = Command::new(sshd)
            .arg("-f")
            .arg(&sshd_cfg)
            .args(["-D", "-e"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            if let Some(st) = sshd_child.try_wait().unwrap() {
                panic!("sshd exited early: {st}");
            }
            thread::sleep(Duration::from_millis(30));
        }

        let dead_port = free_port();
        fs::write(
            client_home.join(".ssh/config"),
            format!(
                "Host box\n\
  HostName 127.0.0.1\n\
  Port {port}\n\
  IdentityFile {}\n\
  IdentitiesOnly yes\n\
Host offline-box\n\
  HostName 127.0.0.1\n\
  Port {dead_port}\n\
  ConnectTimeout 2\n\
  IdentityFile {}\n\
  IdentitiesOnly yes\n",
                client_key.display(),
                client_key.display()
            ),
        )
        .unwrap();

        Some(Self { root, client_home, remote_home, port, sshd: sshd_child })
    }

    fn trust_box(&self) {
        let pub_key = fs::read_to_string(self.root.join("sshd/host_key.pub")).unwrap();
        let mut parts = pub_key.split_whitespace();
        let (ktype, kdata) = (parts.next().unwrap(), parts.next().unwrap());
        let kh = self.client_home.join(".ssh/known_hosts");
        fs::write(&kh, format!("[127.0.0.1]:{} {ktype} {kdata}\n", self.port)).unwrap();
        fs::set_permissions(&kh, fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn run_cli(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(spo2_bin())
            .args(args)
            .env("HOME", &self.client_home)
            .current_dir(&self.client_home)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn start_cli(&self, args: &[&str], input: impl Into<Stdio>) -> Child {
        Command::new(spo2_bin())
            .args(args)
            .env("HOME", &self.client_home)
            .current_dir(&self.client_home)
            .stdin(input)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// Every kind of byte, and more of them than the client, ssh and the server hold between them.
    fn big_input(&self) -> (File, Vec<u8>) {
        let bytes: Vec<u8> = (0..8_u32 << 20).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let file = self.root.join("input");
        fs::write(&file, &bytes).unwrap();
        (File::open(file).unwrap(), bytes)
    }

    fn run_cli_pty(&self, args: &[&str], input: &str) -> (i32, String) {
        let py = r#"
import os, pty, select, subprocess, sys, time
bin_path = sys.argv[1]
home = sys.argv[2]
feed = sys.argv[3].encode()
cmd = [bin_path] + sys.argv[4:]
master, slave = pty.openpty()
env = dict(os.environ, HOME=home)
proc = subprocess.Popen(cmd, stdin=slave, stdout=slave, stderr=slave, env=env, cwd=home, close_fds=True)
os.close(slave)
buf = bytearray()
lines = [l + b"\n" for l in feed.split(b"\n") if l]
sent = 0
deadline = time.monotonic() + 25.0
while time.monotonic() < deadline:
    r, _, _ = select.select([master], [], [], 0.1)
    if r:
        try:
            chunk = os.read(master, 4096)
        except OSError:
            break
        if not chunk:
            break
        buf.extend(chunk)
        if sent < len(lines) and b"[y/N]" in buf[max(0, len(buf)-120):]:
            os.write(master, lines[sent])
            sent += 1
    if proc.poll() is not None and not r:
        break
code = proc.wait(timeout=5)
os.close(master)
sys.stdout.buffer.write(buf)
sys.exit(code)
"#;
        let out = Command::new("python3")
            .args(["-c", py])
            .arg(spo2_bin())
            .arg(&self.client_home)
            .arg(input)
            .args(args)
            .output()
            .unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

impl Drop for LocalSshFixture {
    fn drop(&mut self) {
        self.sshd.kill().ok();
        self.sshd.wait().ok();
        fs::remove_dir_all(&self.root).ok();
    }
}

#[test]
fn first_contact_trust_prompt_and_changed_host_key_rejection() {
    let Some(fx) = LocalSshFixture::start("trust", true) else { return };

    let (code, _, err) = fx.run_cli(&["servers", "add", "box"]);
    assert_eq!(code, 1, "stderr: {err}");
    assert!(err.contains("SHA256:") && err.contains("isn't trusted"), "stderr: {err}");
    assert!(!fx.client_home.join(".ssh/known_hosts").exists());

    let (code, out) = fx.run_cli_pty(&["servers", "add", "box"], "n");
    assert_eq!(code, 1, "pty out: {out}");
    assert!(out.contains("SHA256:") && out.contains("Trust box?"), "pty out: {out}");
    assert!(!fx.client_home.join(".ssh/known_hosts").exists());

    let (code, out) = fx.run_cli_pty(&["servers", "add", "box", "--color", "blue"], "y");
    assert_eq!(code, 0, "pty out: {out}");
    assert!(out.contains("Added box"), "pty out: {out}");
    assert!(fx.client_home.join(".ssh/known_hosts").is_file());

    let (code, out, err) = fx.run_cli(&["servers", "--json"]);
    assert_eq!(code, 0, "stderr: {err}");
    let listed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(listed["servers"][0]["name"], "box");
    assert_eq!(listed["servers"][0]["marker"]["label"], "box");
    assert_eq!(listed["servers"][0]["marker"]["icon"], "server");
    assert_eq!(listed["servers"][0]["marker"]["color"], "blue");

    let fake_key = fx.root.join("other_key");
    Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&fake_key).status().unwrap();
    let other_pub = fs::read_to_string(fake_key.with_extension("pub")).unwrap();
    let mut parts = other_pub.split_whitespace();
    let (ktype, kdata) = (parts.next().unwrap(), parts.next().unwrap());
    fs::write(
        fx.client_home.join(".ssh/known_hosts"),
        format!("[127.0.0.1]:{} {ktype} {kdata}\n", fx.port),
    )
    .unwrap();
    let (code, _, err) = fx.run_cli(&["now", "--on", "box", "--for", "200ms"]);
    assert_eq!(code, 1);
    assert!(
        err.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") || err.contains("Offending"),
        "expected host key changed error, got: {err}"
    );
}

#[test]
fn missing_spo2_requires_yes_and_copies_binary_over_ssh() {
    let Some(fx) = LocalSshFixture::start("setup", false) else { return };
    fx.trust_box();

    let (code, _, err) = fx.run_cli(&["servers", "add", "box"]);
    assert_eq!(code, 1);
    assert!(err.contains("isn't installed on box"), "stderr: {err}");
    assert!(!fx.remote_home.join(".local/bin/spo2").exists());

    let (code, out) = fx.run_cli_pty(&["servers", "add", "box"], "y");
    assert_eq!(code, 0, "pty out: {out}");
    assert!(out.contains("Installed spo2") && out.contains("Added box"), "pty out: {out}");
    assert!(fx.remote_home.join(".local/bin/spo2").is_file());
}

#[test]
fn version_mismatch_names_which_side_to_update() {
    let Some(fx) = LocalSshFixture::start("version", false) else { return };
    fx.trust_box();
    let remote_spo2 = fx.remote_home.join(".local/bin/spo2");

    fs::write(
        &remote_spo2,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'spo2 9.0.0'; exit 0; fi\necho '{\"type\":\"hello\",\"protocol\":99,\"version\":\"9.0.0\"}'\n",
    )
    .unwrap();
    fs::set_permissions(&remote_spo2, fs::Permissions::from_mode(0o755)).unwrap();
    let (code, _, err) = fx.run_cli(&["servers", "add", "box"]);
    assert_eq!(code, 1);
    assert!(err.contains("Update SpO2 on this computer"), "stderr: {err}");

    fs::write(
        &remote_spo2,
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'spo2 0.0.1'; exit 0; fi\necho '{\"type\":\"hello\",\"protocol\":0,\"version\":\"0.0.1\"}'\n",
    )
    .unwrap();
    let (code, _, err) = fx.run_cli(&["servers", "add", "box"]);
    assert_eq!(code, 1);
    assert!(err.contains("Update spo2 on box"), "stderr: {err}");
}

#[test]
fn now_history_and_all_work_over_ssh_without_saving_remote_history_locally() {
    let Some(fx) = LocalSshFixture::start("queries", true) else { return };
    fx.trust_box();

    let (code, _, err) = fx.run_cli(&["servers", "add", "box"]);
    assert_eq!(code, 0, "add box stderr: {err}");

    let remote_data = fx.remote_home.join(DATA_REL);
    fs::create_dir_all(&remote_data).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let at = now / 60 * 60 - 60;
    fs::write(remote_data.join("config.json"), r#"{"save_history":true,"history_hours":24}"#).unwrap();
    fs::write(
        remote_data.join("history.jsonl"),
        format!("{{\"at\":{at},\"cpu\":42.5,\"cpu_peak\":60.0,\"memory\":55.0,\"busiest\":\"rustc\"}}\n"),
    )
    .unwrap();
    fs::write(remote_data.join("events.json"), r#"{"incidents":[],"runs":[]}"#).unwrap();

    let (code, out, err) = fx.run_cli(&["now", "--on", "box", "--for", "200ms", "--json"]);
    assert_eq!(code, 0, "stderr: {err}");
    let reading: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(reading["server"], "box");
    assert!(reading["cores"].as_u64().unwrap_or(0) > 0);

    let pid = std::process::id().to_string();
    let (code, out, err) = fx.run_cli(&["now", "--on", "box", "--pid", &pid, "--for", "200ms", "--json"]);
    assert_eq!(code, 0, "stderr: {err}");
    let proc_reading: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(proc_reading["server"], "box");
    assert_eq!(proc_reading["pid"], std::process::id());

    let (code, out, err) = fx.run_cli(&["history", "--on", "box", "--since", "1h", "--json"]);
    assert_eq!(code, 0, "stderr: {err}");
    let hist: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(hist["server"], "box");
    assert_eq!(hist["minutes_saved"], 1);
    let client_data = fx.client_home.join(DATA_REL);
    assert!(!client_data.join("history.jsonl").exists());
    assert!(!client_data.join("events.json").exists());
    assert!(!client_data.join("connections.jsonl").exists());

    let cfg_path = client_data.join("config.json");
    let mut cfg: Value = serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    cfg["servers"].as_array_mut().unwrap().push(json!({
        "name": "offline-box",
        "marker": {"label": "offline", "icon": "server"},
        "hide_when_offline": false
    }));
    fs::write(&cfg_path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();

    let (code, out, err) = fx.run_cli(&["now", "--all", "--for", "200ms", "--json"]);
    assert_eq!(code, 1, "expected exit 1 when one server fails; stderr: {err}");
    let all: Value = serde_json::from_str(&out).unwrap();
    let list = all["servers"].as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0]["local"], true);
    assert_eq!(list[0]["ok"], true);
    assert_eq!(list[1]["server"], "box");
    assert_eq!(list[1]["ok"], true);
    assert_eq!(list[2]["server"], "offline-box");
    assert_eq!(list[2]["ok"], false);
    assert!(list[2]["error"].as_str().is_some_and(|e| !e.is_empty()));

    let (code, _, err) = fx.run_cli(&["servers", "remove", "offline-box"]);
    assert_eq!(code, 0, "stderr: {err}");
    let (code, out, _) = fx.run_cli(&["servers", "--json"]);
    assert_eq!(code, 0);
    let after: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(after["servers"].as_array().unwrap().len(), 1);
}

#[test]
fn remote_run_handles_dir_quoting_report_and_compare() {
    let Some(fx) = LocalSshFixture::start("run", true) else { return };
    fx.trust_box();
    assert_eq!(fx.run_cli(&["servers", "add", "box"]).0, 0);

    let sub = fx.remote_home.join("my dir's");
    fs::create_dir_all(&sub).unwrap();
    let tricky = "a'b \"c\" $HOME $(echo nope) `id` ; echo pwn\nline2";
    let report_path = fx.client_home.join("remote-report.json");

    let mut child = Command::new(spo2_bin())
        .args([
            "run",
            "--on",
            "box",
            "--dir",
            "~/my dir's",
            "--runs",
            "3",
            "--report",
            report_path.to_str().unwrap(),
            "--",
            "sh",
            "-c",
            "pwd; printf '%s\\n' \"$1\"; cat",
            "_",
            tricky,
        ])
        .env("HOME", &fx.client_home)
        .current_dir(&fx.client_home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = "from-stdin\n".repeat(20_000);
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "stderr: {stderr}");
    let expected_dir = fs::canonicalize(&sub).unwrap();
    let first_line = stdout.lines().next().unwrap_or("");
    assert_eq!(fs::canonicalize(first_line).unwrap(), expected_dir, "stdout: {stdout}");
    assert!(stdout.contains(tricky), "quoting mangled! stdout: {stdout}");
    assert!(stdout.contains(&input), "stdin mangled! {} bytes of stdout", stdout.len());
    assert!(report_path.is_file());
    assert!(!fx.remote_home.join("remote-report.json").exists());
    let report: Value = serde_json::from_str(&fs::read_to_string(&report_path).unwrap()).unwrap();
    assert_eq!(report["server"], "box");
    assert_eq!(report["runs"].as_array().unwrap().len(), 3);

    let local_report = fx.client_home.join("local-report.json");
    let (code, _, err) = fx.run_cli(&["run", "--runs", "3", "--report", local_report.to_str().unwrap(), "--", "true"]);
    assert_eq!(code, 0, "stderr: {err}");
    let (code, out, err) = fx.run_cli(&["compare", report_path.to_str().unwrap(), local_report.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains("(box)"), "compare output: {out}");
    assert!(out.contains("different servers"), "compare output: {out}");
}

#[test]
fn remote_run_stops_command_and_children_on_sigint_and_lost_connection() {
    let Some(fx) = LocalSshFixture::start("cancel", true) else { return };
    fx.trust_box();
    assert_eq!(fx.run_cli(&["servers", "add", "box"]).0, 0);

    for (mode, sig) in [("sigint", libc::SIGINT), ("lost-conn", libc::SIGKILL)] {
        let pid_file = fx.remote_home.join(format!("pids-{mode}.txt"));
        let script = format!("sleep 30 & p1=$!; sleep 30 & echo $p1 $! > {}; wait", pid_file.display());
        let mut child = fx.start_cli(&["run", "--on", "box", "--", "sh", "-c", &script], Stdio::null());
        let pids = wait_for_pids(&pid_file, 2);
        assert!(pids.iter().all(|&pid| alive(pid)), "{mode}: {pids:?} not alive");

        if sig == libc::SIGINT {
            // SAFETY: sending signal to our spawned child process.
            unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
            let status = child.wait().unwrap();
            assert_eq!(status.code(), Some(130));
        } else {
            let ssh_pids = Command::new("pgrep")
                .args(["-P", &child.id().to_string()])
                .output()
                .unwrap();
            let list: Vec<i32> = String::from_utf8_lossy(&ssh_pids.stdout)
                .lines()
                .filter_map(|l| l.trim().parse().ok())
                .collect();
            assert!(!list.is_empty(), "expected ssh child under spo2 run");
            for spid in list {
                // SAFETY: terminating our test's ssh child process.
                unsafe { libc::kill(spid, libc::SIGKILL) };
            }
            let status = child.wait().unwrap();
            assert_ne!(status.code(), Some(0));
        }

        assert!(all_end(&pids, Duration::from_secs(4)), "{mode}: remote children {pids:?} survived cancellation!");
    }
}

#[test]
fn remote_run_stops_command_when_the_network_goes_silent() {
    let Some(fx) = LocalSshFixture::start("silent", true) else { return };
    fx.trust_box();
    let (port, silent) = relay(fx.port);
    let config = fx.client_home.join(".ssh/config");
    let direct = fs::read_to_string(&config).unwrap();
    let relayed = format!("Port {port}\nHostKeyAlias [127.0.0.1]:{}\n", fx.port);
    let relayed = direct.replace(&format!("Port {}\n", fx.port), &relayed);
    assert_ne!(relayed, direct);
    fs::write(&config, relayed).unwrap();
    assert_eq!(fx.run_cli(&["servers", "add", "box"]).0, 0);

    let (unread, _) = fx.big_input();
    let start = |name: &str, input: Stdio| {
        let pid_file = fx.remote_home.join(name);
        let script = format!("sleep 90 & echo $$ $! > {}; wait", pid_file.display());
        let child = fx.start_cli(&["run", "--on", "box", "--", "sh", "-c", &script], input);
        (name.to_owned(), child, wait_for_pids(&pid_file, 2))
    };
    let jobs = [start("no-input", Stdio::null()), start("unread-input", unread.into())];
    silent.store(true, Ordering::Relaxed);
    let ended = jobs.map(|(name, mut child, pids)| {
        let ended = all_end(&pids, Duration::from_secs(45));
        assert_eq!(child.wait().unwrap().code(), Some(125), "{name}");
        (name, ended)
    });
    assert!(ended.iter().all(|(_, ended)| *ended), "which jobs ended with the connection: {ended:?}");
}

#[test]
fn remote_run_passes_on_input_that_is_read_late() {
    let Some(fx) = LocalSshFixture::start("late", true) else { return };
    fx.trust_box();
    assert_eq!(fx.run_cli(&["servers", "add", "box"]).0, 0);

    let (file, input) = fx.big_input();
    let out = Command::new(spo2_bin())
        // Longer than a client may be silent.
        .args(["run", "--on", "box", "--", "sh", "-c", "sleep 35; tee /dev/stderr"])
        .env("HOME", &fx.client_home)
        .stdin(file)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout == input, "{} of {} bytes came back", out.stdout.len(), input.len());
    assert!(out.stderr.starts_with(&input), "stderr is not what the command wrote");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("__SPO2_"), "the client showed what was meant for it");
}

#[test]
fn remote_run_reports_a_command_that_exits_255() {
    let Some(fx) = LocalSshFixture::start("exit255", true) else { return };
    fx.trust_box();
    assert_eq!(fx.run_cli(&["servers", "add", "box"]).0, 0);

    let report_path = fx.client_home.join("report.json");
    let script = "yes noise | head -n 4000 >&2; exit 255";
    let (code, _, err) =
        fx.run_cli(&["run", "--on", "box", "--report", report_path.to_str().unwrap(), "--", "sh", "-c", script]);
    assert_eq!(code, 255);
    assert!(!err.contains("spo2: box: "), "blamed the connection: {}", err.lines().last().unwrap_or(""));
    let report: Value = serde_json::from_str(&fs::read_to_string(&report_path).unwrap()).unwrap();
    assert_eq!(report["runs"][0]["exit_code"], 255);
}

#[test]
fn an_interrupted_command_that_exits_0_does_not_run_again() {
    let Some(fx) = LocalSshFixture::start("again", true) else { return };
    fx.trust_box();
    assert_eq!(fx.run_cli(&["servers", "add", "box"]).0, 0);

    let command = r#"
import os, signal, sys, time
for s in (signal.SIGINT, signal.SIGTERM):
    signal.signal(s, lambda *_: sys.exit(0))
print(os.getpid(), file=open(sys.argv[1], "a"), flush=True)
time.sleep(5)
"#;
    for (on, code) in [(&["--on", "box"][..], 130), (&[], 0)] {
        let starts = fx.root.join(format!("starts-{code}"));
        let run = [&["run", "--runs", "3"], on, &["--", "python3", "-c", command, starts.to_str().unwrap()]].concat();
        let mut child = fx.start_cli(&run, Stdio::null());
        wait_for_pids(&starts, 1);
        // SAFETY: sending a signal to our own child.
        unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
        assert_eq!(child.wait().unwrap().code(), Some(code));
        thread::sleep(Duration::from_secs(1));
        assert_eq!(fs::read_to_string(&starts).unwrap().lines().count(), 1, "ran again with {on:?}");
    }
}

#[test]
fn remote_run_ends_a_background_child_only_if_it_holds_the_connection_open() {
    let Some(fx) = LocalSshFixture::start("background", true) else { return };
    fx.trust_box();
    assert_eq!(fx.run_cli(&["servers", "add", "box"]).0, 0);

    let pid_file = fx.remote_home.join("pids.txt");
    let script = format!("sleep 30 & held=$!; sleep 30 >/dev/null 2>&1 & echo $held $! > {}", pid_file.display());
    let began = Instant::now();
    let (code, _, err) = fx.run_cli(&["run", "--on", "box", "--", "sh", "-c", &script]);
    let took = began.elapsed();
    let pids = wait_for_pids(&pid_file, 2);
    let detached_lives = alive(pids[1]);
    all_end(&pids[1..], Duration::ZERO);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(took < Duration::from_secs(15), "the client waited {took:?}");
    assert!(all_end(&pids[..1], Duration::ZERO), "the child that held the connection open survived");
    assert!(err.contains(&format!("sleep ({})", pids[0])), "stderr: {err}");
    assert!(detached_lives, "a child that sent its output elsewhere was stopped");
}
