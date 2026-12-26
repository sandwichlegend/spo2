use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sshd::{Sshd, children, keygen};

mod sshd;

const DATA_REL: &str = if cfg!(target_os = "macos") {
    "Library/Application Support/SpO2"
} else {
    ".local/share/spo2"
};

/// `SPO2_CLIENT` puts another version on this side of the connection, and `SPO2_SERVER` on the other.
fn program(var: &str) -> PathBuf {
    std::env::var_os(var).map_or_else(|| env!("CARGO_BIN_EXE_spo2").into(), PathBuf::from)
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

/// A server with `spo2` that isn't trusted yet.
fn new_server(tag: &str) -> Option<Sshd> {
    let fx = Sshd::start(tag, "/bin/sh")?;
    std::os::unix::fs::symlink(program("SPO2_SERVER"), fx.remote.join(".local/bin/spo2")).unwrap();
    Some(fx)
}

/// A server that `spo2 servers` has as `box`.
fn added_server(tag: &str) -> Option<Sshd> {
    let fx = new_server(tag)?;
    fx.trust(None);
    let (code, _, err) = fx.run_cli(&["servers", "add", "box"]);
    assert_eq!(code, 0, "add box stderr: {err}");
    Some(fx)
}

impl Sshd {
    fn cli(&self, args: &[&str]) -> Command {
        let mut spo2 = Command::new(program("SPO2_CLIENT"));
        spo2.args(args).env("HOME", &self.client).current_dir(&self.client).stdin(Stdio::null());
        spo2
    }

    fn run_cli(&self, args: &[&str]) -> (i32, String, String) { texts(self.cli(args).output().unwrap()) }

    fn start_cli(&self, args: &[&str], input: impl Into<Stdio>) -> Child {
        self.cli(args).stdin(input).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    }

    /// Runs it in a terminal, where `typed` has been typed.
    fn run_cli_pty(&self, args: &[&str], typed: &str) -> (i32, String) {
        let python = r#"
import os, pty, sys
def read(terminal):
    said = os.read(terminal, 4096)
    if not said:
        raise OSError("ended")  # Python 3.9 would wait forever.
    return said
sys.exit(os.waitstatus_to_exitcode(pty.spawn(sys.argv[1:], read)))
"#;
        let mut terminal = Command::new("python3")
            .args(["-c", python, "env", &format!("HOME={}", self.client.display())])
            .arg(program("SPO2_CLIENT"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Another question than the test expects finds the end of the input.
        write!(terminal.stdin.take().unwrap(), "{typed}\n\x04").unwrap();
        let (code, out, _) = texts(terminal.wait_with_output().unwrap());
        (code, out)
    }

    /// Every kind of byte, and more of them than the client, ssh and the server hold between them.
    fn big_input(&self) -> (File, Vec<u8>) {
        let bytes: Vec<u8> = (0..8_u32 << 20).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let file = self.root.join("input");
        fs::write(&file, &bytes).unwrap();
        (File::open(file).unwrap(), bytes)
    }
}

fn texts(out: Output) -> (i32, String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
}

fn json_file(file: &Path) -> Value { serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap() }

#[test]
fn first_contact_trust_prompt_and_changed_host_key_rejection() {
    let Some(fx) = new_server("trust") else { return };

    let (code, _, err) = fx.run_cli(&["servers", "add", "box"]);
    assert_eq!(code, 1, "stderr: {err}");
    assert!(err.contains("SHA256:") && err.contains("isn't trusted"), "stderr: {err}");
    assert!(!fx.client.join(".ssh/known_hosts").exists());

    let (code, out) = fx.run_cli_pty(&["servers", "add", "box"], "n");
    assert_eq!(code, 1, "pty out: {out}");
    assert!(out.contains("SHA256:") && out.contains("Trust box?"), "pty out: {out}");
    assert!(!fx.client.join(".ssh/known_hosts").exists());

    let (code, out) = fx.run_cli_pty(&["servers", "add", "box", "--color", "blue"], "y");
    assert_eq!(code, 0, "pty out: {out}");
    assert!(out.contains("Added box"), "pty out: {out}");
    assert!(fx.client.join(".ssh/known_hosts").is_file());

    let (code, out, err) = fx.run_cli(&["servers", "--json"]);
    assert_eq!(code, 0, "stderr: {err}");
    let listed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(listed["servers"][0]["name"], "box");
    assert_eq!(listed["servers"][0]["marker"]["label"], "box");
    assert_eq!(listed["servers"][0]["marker"]["icon"], "server");
    assert_eq!(listed["servers"][0]["marker"]["color"], "blue");

    fx.trust(Some(&keygen(&fx.root.join("other_key"))));
    let (code, _, err) = fx.run_cli(&["now", "--on", "box", "--for", "200ms"]);
    assert_eq!(code, 1);
    assert!(
        err.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") || err.contains("Offending"),
        "expected host key changed error, got: {err}"
    );
}

#[test]
fn missing_spo2_requires_yes_and_copies_binary_over_ssh() {
    let Some(fx) = Sshd::start("setup", "/bin/sh") else { return };
    fx.trust(None);

    let (code, _, err) = fx.run_cli(&["servers", "add", "box"]);
    assert_eq!(code, 1);
    assert!(err.contains("isn't installed on box"), "stderr: {err}");
    assert!(!fx.remote.join(".local/bin/spo2").exists());

    let bin = fx.remote.join(".local/bin");
    fs::remove_dir(&bin).unwrap();
    fs::write(&bin, "occupied").unwrap();
    let (code, out) = fx.run_cli_pty(&["servers", "add", "box"], "y");
    assert_eq!(code, 1, "pty out: {out}");
    assert!(out.contains("couldn't install spo2 on box"), "pty out: {out}");
    fs::remove_file(bin).unwrap();

    let (code, out) = fx.run_cli_pty(&["servers", "add", "box"], "y");
    assert_eq!(code, 0, "pty out: {out}");
    assert!(out.contains("Installed spo2") && out.contains("Added box"), "pty out: {out}");
    assert!(fx.remote.join(".local/bin/spo2").is_file());
}

#[test]
fn version_mismatch_names_which_side_to_update() {
    let Some(fx) = Sshd::start("version", "/bin/sh") else { return };
    fx.trust(None);
    for (version, protocol, wanted) in
        [("9.0.0", 99, "Update SpO2 on this computer"), ("0.0.1", 0, "Update spo2 on box")]
    {
        let hello = json!({ "type": "hello", "protocol": protocol, "version": version });
        sshd::write(&fx.remote.join(".local/bin/spo2"), &format!("#!/bin/sh\necho '{hello}'\n"), 0o755);
        let (code, _, err) = fx.run_cli(&["servers", "add", "box"]);
        assert_eq!(code, 1);
        assert!(err.contains(wanted), "stderr: {err}");
    }
}

#[test]
fn now_history_and_all_work_over_ssh_without_saving_remote_history_locally() {
    let Some(fx) = added_server("queries") else { return };

    let remote_data = fx.remote.join(DATA_REL);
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
    let client_data = fx.client.join(DATA_REL);
    assert!(!client_data.join("history.jsonl").exists());
    assert!(!client_data.join("events.json").exists());
    assert!(!client_data.join("connections.jsonl").exists());

    let cfg_path = client_data.join("config.json");
    let mut cfg = json_file(&cfg_path);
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
    let Some(fx) = added_server("run") else { return };

    let sub = fx.remote.join("my dir's");
    fs::create_dir_all(&sub).unwrap();
    let tricky = "a'b \"c\" $HOME $(echo nope) `id` ; echo pwn\nline2";
    let report_path = fx.client.join("remote-report.json");

    let run = ["run", "--on", "box", "--dir", "~/my dir's", "--runs", "3", "--report", report_path.to_str().unwrap()];
    let command = ["--", "sh", "-c", "pwd; printf '%s\\n' \"$1\"; cat", "_", tricky];
    let mut child = fx.cli(&[&run[..], &command].concat());
    let mut child = child.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let input = "from-stdin\n".repeat(20_000);
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let (code, stdout, stderr) = texts(child.wait_with_output().unwrap());
    assert_eq!(code, 0, "stderr: {stderr}");
    let expected_dir = fs::canonicalize(&sub).unwrap();
    let first_line = stdout.lines().next().unwrap_or("");
    assert_eq!(fs::canonicalize(first_line).unwrap(), expected_dir, "stdout: {stdout}");
    assert!(stdout.contains(tricky), "quoting mangled! stdout: {stdout}");
    assert!(stdout.contains(&input), "stdin mangled! {} bytes of stdout", stdout.len());
    assert!(report_path.is_file());
    assert!(!fx.remote.join("remote-report.json").exists());
    let report = json_file(&report_path);
    assert_eq!(report["server"], "box");
    assert_eq!(report["runs"].as_array().unwrap().len(), 3);

    let local_report = fx.client.join("local-report.json");
    let (code, _, err) = fx.run_cli(&["run", "--runs", "3", "--report", local_report.to_str().unwrap(), "--", "true"]);
    assert_eq!(code, 0, "stderr: {err}");
    let (code, out, err) = fx.run_cli(&["compare", report_path.to_str().unwrap(), local_report.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains("(box)"), "compare output: {out}");
    assert!(out.contains("different servers"), "compare output: {out}");
}

#[test]
fn remote_run_stops_command_and_children_on_sigint_and_lost_connection() {
    let Some(fx) = added_server("cancel") else { return };

    for (mode, sig) in [("sigint", libc::SIGINT), ("lost-conn", libc::SIGKILL)] {
        let pid_file = fx.remote.join(format!("pids-{mode}.txt"));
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
            let ssh = children(child.id());
            assert!(!ssh.is_empty(), "expected ssh child under spo2 run");
            for pid in ssh {
                // SAFETY: terminating our test's ssh child process.
                unsafe { libc::kill(pid as i32, libc::SIGKILL) };
            }
            let status = child.wait().unwrap();
            assert_ne!(status.code(), Some(0));
        }

        assert!(all_end(&pids, Duration::from_secs(4)), "{mode}: remote children {pids:?} survived cancellation!");
    }
}

#[test]
fn remote_run_stops_command_when_the_network_goes_silent() {
    let Some(fx) = added_server("silent") else { return };
    let (port, silent) = relay(fx.port);
    let config = fx.client.join(".ssh/config");
    let direct = fs::read_to_string(&config).unwrap();
    let relayed = format!("Port {port}\nHostKeyAlias [127.0.0.1]:{}\n", fx.port);
    let relayed = direct.replace(&format!("Port {}\n", fx.port), &relayed);
    assert_ne!(relayed, direct);
    fs::write(&config, relayed).unwrap();

    let (unread, _) = fx.big_input();
    let start = |name: &str, input: Stdio| {
        let pid_file = fx.remote.join(name);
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
    let Some(fx) = added_server("late") else { return };

    let (file, input) = fx.big_input();
    // Longer than a client may be silent.
    let run = ["run", "--on", "box", "--", "sh", "-c", "sleep 35; tee /dev/stderr"];
    let out = fx.cli(&run).stdin(file).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout == input, "{} of {} bytes came back", out.stdout.len(), input.len());
    assert!(out.stderr.starts_with(&input), "stderr is not what the command wrote");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("__SPO2_"), "the client showed what was meant for it");
}

#[test]
fn remote_run_reports_a_command_that_exits_255() {
    let Some(fx) = added_server("exit255") else { return };

    let report_path = fx.client.join("report.json");
    let script = "yes noise | head -n 4000 >&2; exit 255";
    let (code, _, err) =
        fx.run_cli(&["run", "--on", "box", "--report", report_path.to_str().unwrap(), "--", "sh", "-c", script]);
    assert_eq!(code, 255);
    assert!(!err.contains("spo2: box: "), "blamed the connection: {}", err.lines().last().unwrap_or(""));
    let report = json_file(&report_path);
    assert_eq!(report["runs"][0]["exit_code"], 255);
}

#[test]
fn an_interrupted_command_that_exits_0_does_not_run_again() {
    let Some(fx) = added_server("again") else { return };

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
    let Some(fx) = added_server("background") else { return };

    let pid_file = fx.remote.join("pids.txt");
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

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

fn start_remote_serve(remote_home: &Path) -> KillOnDrop {
    let sock = remote_home.join(DATA_REL).join("server.sock");
    let child = Command::new(program("SPO2_SERVER"))
        .arg("serve")
        .env("HOME", remote_home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut guard = KillOnDrop(child);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !sock.exists() {
        assert!(guard.0.try_wait().unwrap().is_none(), "spo2 serve exited early");
        assert!(Instant::now() < deadline, "server.sock never appeared");
        thread::sleep(Duration::from_millis(25));
    }
    guard
}

fn ssh_stream(fx: &Sshd, args: &[&str]) -> (Child, std::process::ChildStdin, BufReader<std::process::ChildStdout>) {
    let mut cmd = Command::new("ssh");
    cmd.args([
        "-T",
        "-oBatchMode=yes",
        "-oStrictHostKeyChecking=yes",
        "-F",
        fx.client.join(".ssh/config").to_str().unwrap(),
        &format!("-oUserKnownHostsFile={}", fx.client.join(".ssh/known_hosts").display()),
        "-oGlobalKnownHostsFile=/dev/null",
        "--",
        "box",
        &format!("exec \"$HOME/.local/bin/spo2\" stream {}", args.join(" ")),
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    (child, stdin, stdout)
}

fn next_json(reader: &mut BufReader<std::process::ChildStdout>, kind: &str) -> Value {
    let mut line = String::new();
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0, "stream ended before {kind}");
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["type"] == kind {
            return v;
        }
    }
}

#[test]
fn history_stream_relays_serve_resumes_gap_filters_requests_and_cleans_up() {
    let Some(fx) = added_server("history-stream") else { return };

    let remote_data = fx.remote.join(DATA_REL);
    fs::create_dir_all(&remote_data).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() / 60 * 60;
    let m1 = now - 180;
    let m2 = now - 120;
    let m3 = now - 60;
    fs::write(remote_data.join("config.json"), r#"{"save_history":true,"history_hours":48,"interval_secs":1}"#).unwrap();
    fs::write(
        remote_data.join("history.jsonl"),
        format!(
            "{{\"at\":{m1},\"cpu\":11.0,\"busiest\":\"cc\"}}\n\
             {{\"at\":{m2},\"cpu\":22.0,\"busiest\":\"ld\"}}\n\
             {{\"at\":{m3},\"cpu\":33.0,\"busiest\":\"rustc\"}}\n"
        ),
    )
    .unwrap();
    fs::write(
        remote_data.join("events.json"),
        format!(r#"{{"incidents":[{{"trouble":"cpu","began":{m2},"secs":15.0,"peak":91.0,"culprit":"ld"}}],"runs":[]}}"#),
    )
    .unwrap();

    let mut serve = start_remote_serve(&fx.remote);

    // 1. Initial connect: receives remote hello (no exe/built), all 3 minutes, record, sample.
    let (mut ssh1, mut stdin1, mut out1) = ssh_stream(&fx, &["--history"]);
    let hello1 = next_json(&mut out1, "hello");
    assert_eq!(hello1["protocol"], 1);
    assert_eq!(hello1["interval_secs"], 1);
    assert_eq!(hello1["history"], true);
    assert_eq!(hello1["history_hours"], 48);
    assert!(hello1.get("exe").is_none() && hello1.get("built").is_none());
    let history_id = hello1["history_id"].as_str().expect("history_id").to_owned();
    assert!(!history_id.is_empty());

    let mins1 = next_json(&mut out1, "minutes");
    assert!(mins1.get("since").is_none());
    let ats1: Vec<u64> = mins1["minutes"].as_array().unwrap().iter().map(|m| m["at"].as_u64().unwrap()).collect();
    assert_eq!(ats1, [m1, m2, m3]);

    let rec1 = next_json(&mut out1, "record");
    assert_eq!(rec1["incidents"].as_array().unwrap().len(), 1);
    let _sample1 = next_json(&mut out1, "sample");

    // Allowed requests (`watch`, `connections`) work; forbidden ones (`measure`, `quit`, `forget`, `reload`) are ignored.
    writeln!(stdin1, r#"{{"type":"quit"}}"#).unwrap();
    writeln!(stdin1, r#"{{"type":"forget"}}"#).unwrap();
    writeln!(stdin1, r#"{{"type":"measure","on":true}}"#).unwrap();
    writeln!(stdin1, r#"{{"type":"watch","on":true}}"#).unwrap();
    writeln!(stdin1, r#"{{"type":"connections","since":0}}"#).unwrap();
    stdin1.flush().unwrap();
    let conns = next_json(&mut out1, "connections");
    assert_eq!(conns["since"], 0);
    // Wait for a watched sample carrying processes.
    let watched_sample = loop {
        let s = next_json(&mut out1, "sample");
        if s["top_cpu"].as_array().is_some_and(|t| !t.is_empty()) {
            break s;
        }
    };
    assert!(!watched_sample["top_cpu"].as_array().unwrap().is_empty());
    // Closing stdin ends `spo2 stream` promptly while `spo2 serve` stays alive.
    drop(stdin1);
    let deadline = Instant::now() + Duration::from_secs(5);
    while ssh1.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "ssh stream did not exit after stdin closed");
        thread::sleep(Duration::from_millis(25));
    }
    assert!(serve.0.try_wait().unwrap().is_none(), "forbidden quit stopped spo2 serve");
    // Killing ssh abruptly (like app disconnect) must also leave no stream process under sshd.
    let (mut ssh_kill, _stdin_kill, mut out_kill) = ssh_stream(&fx, &["--history"]);
    let _ = next_json(&mut out_kill, "hello");
    ssh_kill.kill().unwrap();
    ssh_kill.wait().unwrap();
    let clean_deadline = Instant::now() + Duration::from_secs(5);
    while !children(fx.process.id()).is_empty() {
        assert!(Instant::now() < clean_deadline, "remote stream process survived ssh kill: {:?}", children(fx.process.id()));
        thread::sleep(Duration::from_millis(25));
    }

    // 2. Resume with matching history_id and --since m2: only the gap [m2, m3] arrives, with `since`.
    let (mut ssh2, stdin2, mut out2) = ssh_stream(&fx, &["--history", "--since", &m2.to_string(), "--history-id", &history_id]);
    let hello2 = next_json(&mut out2, "hello");
    assert_eq!(hello2["history_id"], history_id);
    let mins2 = next_json(&mut out2, "minutes");
    assert_eq!(mins2["since"], m2);
    let ats2: Vec<u64> = mins2["minutes"].as_array().unwrap().iter().map(|m| m["at"].as_u64().unwrap()).collect();
    assert_eq!(ats2, [m2, m3]);
    drop(stdin2);
    assert!(ssh2.wait().unwrap().success());

    // 3. Restart serve (simulating server restart / cleared or replaced history -> new history_id).
    drop(serve);
    fs::write(remote_data.join("history.jsonl"), format!("{{\"at\":{m3},\"cpu\":99.0,\"busiest\":\"new\"}}\n")).unwrap();
    let _serve2 = start_remote_serve(&fx.remote);
    let (mut ssh3, stdin3, mut out3) = ssh_stream(&fx, &["--history", "--since", &m2.to_string(), "--history-id", &history_id]);
    let hello3 = next_json(&mut out3, "hello");
    assert_ne!(hello3["history_id"], history_id);
    let mins3 = next_json(&mut out3, "minutes");
    assert!(mins3.get("since").is_none());
    let ats3: Vec<u64> = mins3["minutes"].as_array().unwrap().iter().map(|m| m["at"].as_u64().unwrap()).collect();
    assert_eq!(ats3, [m3]);
    drop(stdin3);
    assert!(ssh3.wait().unwrap().success());
    drop(_serve2);

    // 4. Older `spo2 serve` without history_id behind newer `spo2 stream --history` relays in full.
    let sock_path = remote_data.join("server.sock");
    let _ = fs::remove_file(&sock_path);
    let listener = UnixListener::bind(&sock_path).unwrap();
    let old_serve = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .write_all(
                format!(
                    "{{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/old\",\"built\":1}}\n\
                     {{\"type\":\"minutes\",\"minutes\":[{{\"at\":{m1},\"cpu\":10.0}},{{\"at\":{m2},\"cpu\":20.0}}]}}\n\
                     {{\"type\":\"record\",\"incidents\":[],\"runs\":[],\"run\":null}}\n"
                )
                .as_bytes(),
            )
            .unwrap();
        let mut buf = [0u8; 64];
        while stream.read(&mut buf).unwrap_or(0) > 0 {}
    });
    let (mut ssh4, stdin4, mut out4) = ssh_stream(&fx, &["--history", "--since", &m2.to_string(), "--history-id", &history_id]);
    let hello4 = next_json(&mut out4, "hello");
    assert!(hello4.get("history_id").is_none());
    let mins4 = next_json(&mut out4, "minutes");
    assert!(mins4.get("since").is_none());
    assert_eq!(mins4["minutes"].as_array().unwrap().len(), 2);
    drop(stdin4);
    assert!(ssh4.wait().unwrap().success());
    old_serve.join().unwrap();
    let _ = fs::remove_file(&sock_path);

    // 5. No `spo2 serve` running: falls back to direct sampling with watch on stdin.
    let (mut ssh5, mut stdin5, mut out5) = ssh_stream(&fx, &["--history", "--interval", "1"]);
    let hello5 = next_json(&mut out5, "hello");
    assert_eq!(hello5["history"], false);
    assert!(hello5.get("history_id").is_none());
    let unwatched = next_json(&mut out5, "sample");
    assert!(unwatched["top_cpu"].as_array().unwrap().is_empty());
    writeln!(stdin5, r#"{{"type":"watch","on":true}}"#).unwrap();
    stdin5.flush().unwrap();
    let watched = loop {
        let s = next_json(&mut out5, "sample");
        if s["top_cpu"].as_array().is_some_and(|t| !t.is_empty()) {
            break s;
        }
    };
    assert!(!watched["top_cpu"].as_array().unwrap().is_empty());
    // Once `spo2 serve` starts, as after a reboot, the same stream sends its history and still ranks processes.
    let _serve5 = start_remote_serve(&fx.remote);
    let hello6 = next_json(&mut out5, "hello");
    assert_eq!(hello6["history"], true);
    assert!(hello6["history_id"].is_string());
    assert!(!next_json(&mut out5, "minutes")["minutes"].as_array().unwrap().is_empty());
    while next_json(&mut out5, "sample")["top_cpu"].as_array().unwrap().is_empty() {}
    drop(stdin5);
    assert!(ssh5.wait().unwrap().success());

    // Client never saved remote history to disk.
    let client_data = fx.client.join(DATA_REL);
    assert!(!client_data.join("history.jsonl").exists());
    assert!(!client_data.join("events.json").exists());
    assert!(!client_data.join("connections.jsonl").exists());
}

#[test]
fn history_stream_tells_changed_settings_and_outlives_a_server_that_hangs() {
    let Some(fx) = added_server("history-hang") else { return };
    let data = fx.remote.join(DATA_REL);
    fs::create_dir_all(&data).unwrap();
    let settings = |secs: u32| {
        let text = format!(r#"{{"save_history":true,"history_hours":48,"interval_secs":{secs}}}"#);
        fs::write(data.join("config.json"), text).unwrap();
    };
    settings(1);
    let serve = start_remote_serve(&fx.remote);
    // SAFETY: signals our own child.
    let signal = |signal| unsafe { libc::kill(serve.0.id() as i32, signal) };

    let (mut ssh, stdin, mut out) = ssh_stream(&fx, &["--history", "--once"]);
    next_json(&mut out, "sample");
    assert!(ssh.wait().unwrap().success());
    drop(stdin);

    let (mut ssh, stdin, mut out) = ssh_stream(&fx, &["--history"]);
    let first = next_json(&mut out, "hello");
    next_json(&mut out, "sample");
    settings(2);
    let second = next_json(&mut out, "hello");
    assert_eq!((&second["interval_secs"], &second["history_id"]), (&json!(2), &first["history_id"]));
    drop(stdin);
    assert!(ssh.wait().unwrap().success());

    signal(libc::SIGSTOP);
    let (mut ssh, stdin, mut out) = ssh_stream(&fx, &["--history", "--interval", "1"]);
    assert_eq!(next_json(&mut out, "hello")["history"], false);
    next_json(&mut out, "sample");
    signal(libc::SIGCONT);
    assert_eq!(next_json(&mut out, "hello")["history"], true);
    next_json(&mut out, "minutes");
    drop(stdin);
    assert!(ssh.wait().unwrap().success());
}
