//! Holds this program against another build of `spo2`, such as the one on the `blood` branch. Both
//! get the same inputs and must print, save and send the same things.
//!
//! ```sh
//! SPO2_OTHER=/path/to/other/spo2 cargo test --test parity -- --ignored
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const FOLDER: &str = if cfg!(target_os = "macos") { "Library/Application Support/SpO2" } else { ".local/share/spo2" };

fn programs() -> [PathBuf; 2] {
    let other = std::env::var_os("SPO2_OTHER").expect("set SPO2_OTHER to the other program");
    let ours = std::env::var_os("CARGO_BIN_EXE_spo2").expect("cargo names this program");
    [ours.into(), fs::canonicalize(other).expect("SPO2_OTHER exists")]
}

/// A home folder of its own for one program in one test.
struct Home(PathBuf);

impl Home {
    fn new(test: &str, side: usize) -> Self {
        // Short, as a socket's path has to fit in 104 bytes.
        let path = PathBuf::from(format!("/tmp/spo2-{}-{test}-{side}", std::process::id()));
        fs::create_dir_all(path.join(FOLDER)).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }

    fn data(&self, name: &str) -> PathBuf { self.0.join(FOLDER).join(name) }
    fn write(&self, name: &str, text: impl AsRef<[u8]>) { fs::write(self.data(name), text).unwrap(); }
}

impl Drop for Home {
    fn drop(&mut self) { fs::remove_dir_all(&self.0).ok(); }
}

#[derive(Debug, PartialEq)]
struct Said {
    code: Option<i32>,
    out: String,
    err: String,
}

fn ask(program: &Path, home: &Home, args: &[&str]) -> Said {
    let mut command = Command::new(program);
    command.args(args).env("HOME", &home.0).current_dir(&home.0);
    let ssh = home.0.join("ssh");
    if ssh.is_file() {
        command.env("SPO2_SSH", ssh).env("SPO2_NO_APP_FALLBACK", "1");
    }
    let done = command.output().unwrap();
    // Each program and home has a name of its own.
    let words = |bytes: &[u8]| {
        let mut text = String::from_utf8(bytes.to_vec()).unwrap();
        // What a JSON library says is wrong comes in its own words.
        if matches!(args, ["servers", "add" | "remove", ..])
            && let Some(at) = text.find("config.json is not valid (")
        {
            text.truncate(at + "config.json is not valid".len());
        }
        text.replace(program.to_str().unwrap(), "PROGRAM").replace(home.0.to_str().unwrap(), "HOME")
    };
    Said { code: done.status.code(), out: words(&done.stdout), err: words(&done.stderr) }
}

/// Runs each list of arguments in both programs, after `setup` has filled their homes.
fn same(test: &str, setup: impl Fn(&Home), cases: &[&[&str]]) {
    let sides = programs();
    let homes = [0, 1].map(|side| Home::new(test, side));
    homes.iter().for_each(&setup);
    for args in cases {
        let [mut ours, mut theirs] = [0, 1].map(|i| ask(&sides[i], &homes[i], args));
        if args.contains(&"--json") && ours.code == Some(0) {
            // The order of keys and the way whole numbers are written may differ.
            let [a, b] = [&ours, &theirs].map(|s| numbers(serde_json::from_str(&s.out).expect("valid JSON")));
            assert_eq!(a, b, "{args:?}");
            (ours.out, theirs.out) = (String::new(), String::new());
        }
        assert_eq!(ours, theirs, "{args:?}");
    }
    assert_eq!(tree(&homes[0].0, &sides[0], &homes[0]), tree(&homes[1].0, &sides[1], &homes[1]));
}

/// Every number as a float, so that 1 equals 1.0.
fn numbers(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64()),
        Value::Array(all) => all.into_iter().map(numbers).collect(),
        Value::Object(all) => all.into_iter().map(|(k, v)| (k, numbers(v))).collect(),
        other => other,
    }
}

/// Every file with its contents, or where it links to. The user's data has its mode too.
fn tree(folder: &Path, program: &Path, home: &Home) -> BTreeMap<String, String> {
    let plain = |s: String| s.replace(program.to_str().unwrap(), "PROGRAM").replace(home.0.to_str().unwrap(), "HOME");
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let about = fs::symlink_metadata(&path).unwrap();
        let name = plain(path.to_string_lossy().into_owned());
        if about.is_symlink() {
            all.insert(name, plain(format!("-> {}", fs::read_link(&path).unwrap().display())));
        } else if about.is_dir() {
            all.extend(tree(&path, program, home));
        } else {
            let text = String::from_utf8_lossy(&fs::read(&path).unwrap_or_default()).into_owned();
            let mode = if name.contains(FOLDER) { about.permissions().mode() & 0o777 } else { 0 };
            all.insert(name, plain(format!("{mode:o} {text}")));
        }
    }
    all
}

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() }

#[test]
#[ignore = "needs SPO2_OTHER"]
fn saved_servers() {
    same(
        "fleet",
        |home| home.write("config.json", json!({
            "history_hours": 48,
            "servers": [
                {"name": "build", "marker": {"label": "CI", "icon": "terminal", "color": "blue"}, "hide_when_offline": true},
                {"name": "dev@studio.local"}
            ]
        }).to_string()),
        &[
            &["servers"],
            &["servers", "--json"],
            &["servers", "remove", "dev@studio.local"],
            &["servers", "--json"],
        ],
    );
}

#[test]
#[ignore = "needs SPO2_OTHER"]
fn words_and_misuse() {
    same(
        "words",
        |_| {},
        &[
            &[],
            &["help"],
            &["--help"],
            &["now", "--help"],
            &["run", "-h"],
            &["--version"],
            &["-V"],
            &["skill"],
            &["skill", "remove"],
            &["frob"],
            &["--frob"],
            &["now", "--frob"],
            &["now", "--for"],
            &["now", "--for", "30"],
            &["now", "--for", "-5s"],
            &["now", "--pid", "x"],
            &["now", "--pid", "99999999999"],
            &["now", "--pid", "0"],
            &["run"],
            &["run", "true"],
            &["run", "--runs", "0", "--", "true"],
            &["run", "--runs", "-1", "--", "true"],
            &["run", "--frob", "--", "true"],
            &["run", "--timeout", "soon", "--", "true"],
            &["run", "--"],
            &["compare"],
            &["compare", "a.json"],
            &["compare", "a.json", "--frob"],
            &["history"],
            &["history", "--since", "0s"],
            &["install", "now"],
            &["servers", "--help"],
            &["servers", "--frob"],
            &["servers", "frob"],
            &["servers", "add"],
            &["servers", "add", "a", "b"],
            &["servers", "add", "a b"],
            &["servers", "add", ""],
            &["servers", "add", "-oProxyCommand=id"],
            &["servers", "add", "a", "--label"],
            &["servers", "add", "a", "--icon", "Toaster"],
            &["servers", "add", "a", "--color", "mauve"],
            &["servers", "remove"],
            &["servers", "remove", "a"],
            &["servers", "remove", "a", "b"],
            &["servers", "remove", "-a"],
            &["now", "--on"],
            &["now", "--on", "a"],
            &["now", "--on", "a\u{a0}b"],
            &["now", "--on", "a", "--all"],
            &["now", "--all", "--pid", "1"],
            &["history", "--on", "a"],
            &["history", "on", "--on", "a"],
            &["run", "--on", "a", "--", "true"],
            &["run", "--on", "-a", "--", "true"],
            &["run", "--on", "a"],
            &["run", "--dir", "--", "true"],
            &["stream", "-h"],
            &["stream", "--frob"],
            &["stream", "--interval", "x"],
        ],
    );
}

#[test]
#[ignore = "needs SPO2_OTHER"]
fn installing() {
    let setup = |home: &Home| {
        fs::create_dir(home.0.join(".claude")).unwrap();
    };
    // The second time it finds its own links.
    let cases: &[&[&str]] = &[&["install"], &["install"], &["skill", "install"], &["skill", "install"], &["skill", "install", "--project"]];
    same("install", setup, cases);
    let blocked = |home: &Home| {
        fs::create_dir_all(home.0.join(".local/bin")).unwrap();
        fs::write(home.0.join(".local/bin/spo2"), "a real file").unwrap();
    };
    same("blocked", blocked, &[&["install"]]);
}

#[test]
#[ignore = "needs SPO2_OTHER"]
fn comparing() {
    let run = |wall: f64, code: i32, others: f64, joules: Value, seen: f64| {
        json!({
            "exit_code": code, "cut_short": null, "wall_seconds": wall, "cpu_seconds": wall * 3.3, "average_cores": 3.3,
            "peak_memory_bytes": (wall * 1.7e8) as u64, "largest_process_bytes": 1_048_576, "cpu_joules": joules, "seen": seen,
            "samples": 9, "still_running": [], "extra": 1,
            "mac": {"cores": 12, "joules": null, "start_celsius": 42.0, "peak_celsius": null, "memory_was_short": false,
                    "other_cores": others, "other_top": null},
        })
    };
    let report = |runs: Vec<Value>, command: &str| json!({"schema": 1, "command": [command], "began": 1, "runs": runs}).to_string();
    let setup = |home: &Home| {
        let write = |name: &str, text: String| fs::write(home.0.join(name), text).unwrap();
        write("slow.json", report([1.265, 1.31, 1.295].map(|w| run(w, 0, 0.1, json!(w * 9.05), 0.97)).into(), "make"));
        write("fast.json", report([0.965, 1.005, 0.91].map(|w| run(w, 0, 0.1, json!(w * 8.95), 0.99)).into(), "make"));
        write("noisy.json", report(vec![run(120.5, 0, 4.0, json!(2.0), 0.5), run(1.1, 2, 0.0, json!(2.0), 1.0)], "make all"));
        write("failed.json", report(vec![run(1.0, 1, 0.0, Value::Null, 1.0)], "make"));
        write("odd.json", "{\"schema\":1}".to_owned());
        for name in ["prod", "lab"] {
            let there = json!({"schema": 1, "server": name, "command": ["make"], "began": 1, "runs": [run(1.0, 0, 0.1, json!(9.0), 1.0)]});
            write(&format!("{name}.json"), there.to_string());
        }
    };
    same(
        "compare",
        setup,
        &[
            &["compare", "slow.json", "fast.json"],
            &["compare", "fast.json", "slow.json", "--json"],
            &["compare", "--json", "slow.json", "slow.json"],
            &["compare", "slow.json", "noisy.json"],
            &["compare", "noisy.json", "slow.json", "--json"],
            &["compare", "slow.json", "failed.json"],
            &["compare", "slow.json", "odd.json"],
            &["compare", "prod.json", "lab.json"],
            &["compare", "prod.json", "lab.json", "--json"],
            &["compare", "prod.json", "prod.json"],
            &["compare", "slow.json", "lab.json", "--json"],
        ],
    );
}

/// Stands in for `ssh`: runs the script here, with a home of its own for each server.
const SSH: &str = r#"#!/bin/sh
while [ "$1" != "--" ]; do shift; done
case "$2" in
  offline) echo 'ssh: connect to host 10.0.0.9 port 22: Connection refused' >&2; exit 255 ;;
  denied) echo 'deploy@denied: Permission denied (publickey).' >&2; exit 255 ;;
  changed) printf '@@@@@@@@\n@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\n@@@@@@@@\nHost key verification failed.\n' >&2; exit 255 ;;
esac
HOME="$(dirname "$0")/hosts/$2"; export HOME; cd "$HOME" || exit 255
exec /bin/sh -c "$3"
"#;

/// Stands in for a server's `spo2`. `HELLO` is what `stream` says first.
const REMOTE: &str = r#"#!/bin/sh
case "$1" in
  --version) echo 'spo2 VERSION' ;;
  stream) echo 'HELLO'; echo '{"type":"sample","cpu_usage":12.4,"memory_total":1000,"memory_used":505,"cpu_temp":51.5,"extra":1}' ;;
  now) case "$*" in
    *--pid*) echo 'spo2: no process 7 that this user may inspect' >&2; exit 1 ;;
    *--json*) echo '{"schema":1,"cores":8,"args":"'"$*"'"}' ;;
    *) echo "busy    $*"; echo 'free    lots' ;;
    esac ;;
  history) case "$*" in *--json*) echo '{"schema":2}' ;; *) echo "last $*" ;; esac ;;
  run)
    while [ "$1" != "--" ]; do [ "$1" = "--report-tag" ] && tag="$2"; shift; done; shift
    [ "$1" = "flags" ] && { echo 'spo2: "--stdio-v1" isn'"'"'t understood here. Try: spo2 help' >&2; exit 125; }
    pwd | sed 's|.*/hosts/|in |'; "$@"; code=$?
    printf 'spo2: exit %s · 1.00 s · 0.50 s of CPU\n' $code >&2
    [ -n "$tag" ] && echo "$tag:"'{"schema":1,"server":"its-own-name","command":["x"],"began":1,"runs":[],"extra":1}' >&2
    exit $code ;;
esac
"#;

fn servers(home: &Home) {
    let version = env!("CARGO_PKG_VERSION");
    let remote = REMOTE.replace("VERSION", version);
    let hello = |protocol: u32, more: &str| format!("{{\"type\":\"hello\",\"protocol\":{protocol},\"version\":\"{version}\"{more}}}");
    let program = |path: PathBuf, text: &str| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    program(home.0.join("ssh"), SSH);
    let spo2 = |name: &str| home.0.join("hosts").join(name).join(".local/bin/spo2");
    program(spo2("deploy@box.example.com"), &remote.replace("HELLO", &hello(1, "")));
    program(spo2("step"), &remote.replace("HELLO", &hello(1, ",\"power_step\":\"  sudo it\"")));
    program(spo2("older"), &remote.replace("HELLO", &hello(0, "")));
    program(spo2("newer"), &remote.replace("HELLO", &hello(9, "")));
    program(spo2("silent"), "#!/bin/sh\necho 'spo2: no command \"stream\"'\n");
    fs::create_dir_all(home.0.join("hosts/deploy@box.example.com/my dir's")).unwrap();
    fs::create_dir_all(home.0.join("hosts/bare")).unwrap();
}

/// Written by hand, with what the app keeps there and what neither program knows.
const CONFIG: &str = r#"{"theme":"bondi","interval_secs":5,"zoom":1.5,"odd":"é \"q\" \\ /\u0007\n","none":null,"empty":[],"nothing":{},
 "items":[{"metric":"cpu","look":"value"},{"server":"lab","metric":"cpu"},{"metric":"memory","server":"prod","deep":{"b":1,"a":[{"d":1,"c":2}]}}],
 "servers":[{"name":"prod","marker":{"label":" ","icon":"cpu","color":"red"},"hide_when_offline":true},{"name":"lab"},
            {"name":"has space"},{"name":"very-long-hostname.example.com","marker":{"label":"db"},"extra":1}]}"#;

#[test]
#[ignore = "needs SPO2_OTHER"]
fn listing_and_saving_servers() {
    let setup = |home: &Home| {
        servers(home);
        fs::create_dir_all(home.0.join(".ssh/more")).unwrap();
        let write = |name: &str, text: &str| fs::write(home.0.join(".ssh").join(name), text).unwrap();
        write("config", "Include more/*.conf\nHOST * !no prod staging # not this\nHost *.lan web-? prod one two\nInclude ~/.ssh/config\n");
        write("more/b.conf", "Host three four five six\n");
        write("more/a.conf", "Host first\n");
    };
    let add = |name| ["servers", "add", name];
    let cases: &[&[&str]] = &[
        &["servers"],
        &["servers", "--json"],
        &add("deploy@box.example.com"),
        &["servers", "add", "step", "--label", "Build box", "--icon", "CLOUD", "--color", "Teal"],
        &["servers", "add", "step", "--color", "none"],
        &add("older"),
        &add("newer"),
        &add("silent"),
        &add("bare"),
        &add("offline"),
        &add("denied"),
        &add("changed"),
        &["servers"],
        &["servers", "--json"],
        &["servers", "remove", "step"],
        &["servers", "remove", "step"],
    ];
    same("servers", setup, cases);

    let kept = |home: &Home| {
        servers(home);
        home.write("config.json", CONFIG);
    };
    same("kept", kept, &[&["servers"], &["servers", "--json"], &["servers", "remove", "prod"], &["servers"], &add("step"), &["servers", "remove", "lab"]]);
    for odd in [
        r#"{"servers":[{"name":"a","marker":{"icon":"toaster"}},{"name":"b","marker":{"label":"B","color":"beige"},"new":1},{"name":"c","marker":7},"d"]}"#,
        r#"{"servers":null,"theme":"bondi"}"#,
        "[1]",
        "{broken",
        "",
    ] {
        let setup = |home: &Home| {
            servers(home);
            home.write("config.json", odd);
        };
        same("odd", setup, &[&["servers", "--json"], &add("step"), &["servers", "remove", "a"], &["servers", "--json"]]);
    }
}

#[test]
#[ignore = "needs SPO2_OTHER"]
fn asking_servers() {
    let setup = |home: &Home| {
        servers(home);
        let list = ["deploy@box.example.com", "bare", "offline", "denied", "changed"].map(|name| json!({"name": name}));
        home.write("config.json", json!({ "servers": list }).to_string());
    };
    let to = "deploy@box.example.com";
    let cases: &[&[&str]] = &[
        &["now", "--on", to],
        &["now", "--on", to, "--for", "1500ms", "--json"],
        &["now", "--on", to, "--pid", "7"],
        &["now", "--on", "bare"],
        &["now", "--on", "offline", "--json"],
        &["now", "--on", "denied"],
        &["now", "--on", "changed"],
        &["history", "--on", to, "--since", "90s", "--minutes"],
        &["history", "--on", to, "--json"],
        &["history", "--on", "bare"],
        &["run", "--on", to, "--", "echo", "a b", "$HOME", "it's"],
        &["run", "--on", to, "--dir", "~/my dir's", "--report", "a.json", "--", "sh", "-c", "echo out; echo err >&2; exit 3"],
        &["run", "--on", to, "--dir", "/no/such", "--", "true"],
        &["run", "--on", to, "--", "flags"],
        &["run", "--on", "bare", "--", "true"],
        &["run", "--on", "bare", "--report", "b.json", "--", "true"],
        &["run", "--on", "offline", "--", "true"],
        &["run", "--on", "changed", "--", "true"],
    ];
    same("asking", setup, cases);

    // This computer's own reading differs from one moment to the next.
    let answers = [0, 1].map(|side| {
        let home = Home::new("all", side);
        setup(&home);
        let said = ask(&programs()[side], &home, &["now", "--all", "--for", "200ms", "--json"]);
        let mut all: Value = serde_json::from_str(&said.out).unwrap();
        all["servers"][0]["reading"] = shape(&all["servers"][0]["reading"]);
        let words = ask(&programs()[side], &home, &["now", "--all", "--for", "200ms"]);
        let (own, others) = words.out.split_once("\n\n").unwrap();
        (said.code, all, words.code, own.lines().next().unwrap().to_owned(), others.to_owned())
    });
    assert_eq!(answers[0], answers[1]);
}

#[test]
#[ignore = "needs SPO2_OTHER"]
fn streaming() {
    let lines = [0, 1].map(|side| {
        let home = Home::new("stream", side);
        let said = ask(&programs()[side], &home, &["stream", "--once"]);
        assert_eq!((said.code, said.err.as_str()), (Some(0), ""));
        let all: Vec<Value> = said.out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(all.len(), 2);
        (all[0].clone(), shape(&all[1]))
    });
    assert_eq!(lines[0], lines[1]);
}

const LONG_AGO: u64 = 5 * 3600;

/// Three hours of made-up minutes that ended a while ago, with runs and incidents.
fn write_history(home: &Home, end: u64) {
    home.write("config.json", r#"{"save_history":true,"history_hours":24,"theme":"bondi"}"#);
    let mut lines = String::new();
    for i in 0..180u64 {
        let v = (i * 37 % 100) as f64;
        let busiest = ["cc", "ld", "node", "rustc", "Web Content"][(i * i % 5) as usize];
        let heat = if i % 7 == 0 { Value::Null } else { json!(40.0 + v / 4.0) };
        let mut minute = json!({
            "at": end / 60 * 60 - (180 - i) * 60, "cpu": v * 0.83, "cpu_peak": v, "gpu": null, "memory": 61.3, "temperature": heat,
            "watts": v / 9.0, "net_down": 1234.5, "net_up": 0.0, "disk_read": 1.0, "disk_write": 2.0, "busiest": busiest,
        });
        if i % 3 == 0 {
            minute["apps"] = json!([{"name": "Dropbox", "down": 1200.0, "up": 80.0}, {"name": "git", "down": v, "up": 0.0}]);
        }
        lines += &format!("{minute}\n");
    }
    home.write("history.jsonl", lines + "{\"at\":18000");
    let run = |number: u32, began: u64| {
        json!({"number": number, "began": began, "secs": 184.6, "cpu_peak": 97.4, "temp_peak": 71.0, "energy": null, "down": 1.5e6,
               "up": 2.0, "read": 3.0, "written": 4.0, "cpu_secs": 9001.5, "tally": {"cc": 4.5}})
    };
    let events = json!({
        "incidents": [
            {"trouble": "cpu", "began": end - 600, "secs": 42.0, "peak": 97.5, "culprit": "cc"},
            {"trouble": "heat", "began": end - 900, "secs": 3725.0, "peak": 91.6, "culprit": null},
            {"trouble": "memory", "began": end - 90_000, "secs": 12.0, "peak": null, "culprit": "node"},
        ],
        "runs": [run(4, end - 1000), run(2, end - 90_000)],
    });
    home.write("events.json", events.to_string());
    // Two parts of one row, out of order, and a torn line.
    let row = |app: &str, remote: &str, port: u16, protocol: &str, count: u64, first: u64| {
        let at = connections_hour(end);
        json!({"at": at, "app": app, "remote": remote, "port": port, "protocol": protocol, "count": count, "down": 9000 + first, "up": 70,
               "first": at + first, "last": at + first + 5})
    };
    let rows = [
        row("git", "", 0, "", 0, 40),
        row("git", "140.82.112.3", 22, "tcp", 1, 40),
        row("Dropbox", "162.125.6.1", 443, "tcp", 2, 900),
        row("Dropbox", "162.125.6.1", 443, "quic", 1, 10),
        row("Dropbox", "162.125.6.1", 443, "tcp", 1, 12),
        row("Dropbox", "2620:149:a41::3", 53, "udp", 1, 12),
    ];
    home.write("connections.jsonl", rows.map(|r| format!("{r}\n")).concat() + "{\"at\":18000");
}

/// The hour of the made-up connections, before anything the server sees itself.
fn connections_hour(end: u64) -> u64 { end / 3600 * 3600 - 2 * 3600 }

#[test]
#[ignore = "needs SPO2_OTHER"]
fn reading_history() {
    let at = now();
    let recent: &[&[&str]] = &[&["history"], &["history", "--since", "30m", "--minutes"], &["history", "--since", "3h", "--json", "--minutes"]];
    same("recent", |home| write_history(home, at), recent);
    let old: &[&[&str]] = &[&["history"], &["history", "--since", "6h"], &["history", "--since", "2d", "--json"]];
    same("old", |home| write_history(home, at - LONG_AGO), old);
    same("damaged", |home| home.write("config.json", "{not json"), &[&["history"]]);
    if cfg!(target_os = "macos") {
        same("switch", |_| {}, &[&["history", "on"]]);
    }
}

#[test]
#[ignore = "needs SPO2_OTHER"]
fn a_measured_command() {
    let sides = programs();
    let cases: &[(&[&str], i32)] = &[
        (&["run", "--", "true"], 0),
        (&["run", "--", "sh", "-c", "cat; echo out; echo err >&2; exit 7"], 7),
        (&["run", "--runs", "3", "--", "false"], 1),
        (&["run", "--", "./missing"], 127),
        (&["run", "--", "no-such-program"], 127),
        (&["run", "--", "./plain"], 126),
        (&["run", "--", "/tmp"], 126),
        (&["run", "--", "sh", "-c", "kill -TERM $$"], 143),
        (&["run", "--timeout", "300ms", "--", "sleep", "20"], 124),
        (&["run", "--warmup", "1", "--runs", "2", "--report", "r.json", "--", "sh", "-c", "sleep 0.3; sleep 0.8 & sleep 0.1"], 0),
    ];
    for (i, program) in sides.iter().enumerate() {
        let home = Home::new("run", i);
        fs::write(home.0.join("plain"), "not a program").unwrap();
        for (args, code) in cases {
            let said = ask(program, &home, args);
            assert_eq!(said.code, Some(*code), "{} {args:?}: {}", program.display(), said.err);
            assert_eq!(said.out, if *code == 7 { "out\n" } else { "" });
        }
        let report: Value = serde_json::from_slice(&fs::read(home.0.join("r.json")).unwrap()).unwrap();
        let runs = report["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 2);
        for r in runs {
            let wall = r["wall_seconds"].as_f64().unwrap();
            assert!((0.4..0.75).contains(&wall), "{} took {wall}", program.display());
            assert_eq!(r["still_running"][0]["name"], "sleep");
            assert!(r["peak_memory_bytes"].as_u64() >= r["largest_process_bytes"].as_u64());
        }
    }
}

/// One server and a client of it.
struct Server {
    child: Child,
    lines: BufReader<UnixStream>,
}

impl Server {
    fn start(program: &Path, home: &Home) -> Self {
        let mut child = Command::new(program).arg("serve").env("HOME", &home.0).stdin(Stdio::null()).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(stream) = UnixStream::connect(home.data("server.sock")) {
                stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                return Self { child, lines: BufReader::new(stream) };
            }
            if let Some(status) = child.try_wait().unwrap() {
                panic!("{} ended with {status}", program.display());
            }
            assert!(Instant::now() < until, "{} didn't listen", program.display());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn send(&mut self, line: &str) { self.lines.get_mut().write_all(format!("{line}\n").as_bytes()).unwrap(); }

    /// The next message of a type.
    fn next(&mut self, kind: &str) -> Value {
        loop {
            let mut line = String::new();
            assert!(self.lines.read_line(&mut line).unwrap() > 0, "the server hung up before {kind}");
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["type"] == kind {
                return v;
            }
        }
    }

    fn end(&mut self) -> Option<i32> {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the server didn't end");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

/// The keys of a message and the kind of value under each, in lists too.
fn shape(v: &Value) -> Value {
    match v {
        Value::Object(all) => all.iter().map(|(k, v)| (k.clone(), shape(v))).collect(),
        Value::Array(all) => json!([all.first().map(shape)]),
        Value::Number(_) => json!("number"),
        Value::String(_) => json!("string"),
        other => other.clone(),
    }
}

#[test]
#[ignore = "needs SPO2_OTHER"]
fn serving() {
    let at = now();
    let sides = programs();
    let seen: Vec<_> = sides.iter().enumerate().map(|(i, program)| {
        let home = Home::new("serve", i);
        write_history(&home, at);
        let mut s = Server::start(program, &home);
        let mode = fs::metadata(home.data("server.sock")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // A second server has nothing to do.
        assert_eq!(ask(program, &home, &["serve"]).code, Some(0));

        let mut messages = vec![s.next("hello")];
        assert_eq!(messages[0]["exe"], program.to_str().unwrap());
        messages.push(numbers(s.next("minutes")));
        messages.push(numbers(s.next("record")));
        let mut first = s.next("sample");
        // Empty when nothing used the disk or network in that half second.
        for list in ["top_disk", "top_network"] {
            assert!(first[list].is_array());
            first[list] = Value::Null;
        }
        let mut shapes = vec![shape(&first)];
        s.send(r#"{"type":"watch","on":true}"#);
        s.send("not json\n{\"type\":\"future\"}");
        s.send(r#"{"type":"measure","on":true}"#);
        let run = s.next("record")["run"].clone();
        assert_eq!((&run["number"], &run["secs"]), (&json!(5), &json!(0.0)));
        let sample = s.next("sample");
        assert!(sample["top_cpu"].as_array().is_some_and(|t| t.len() <= 12));
        s.next("sample");
        s.send(r#"{"type":"measure","on":false}"#);
        // One for the last sample of the run may come first.
        let record = loop {
            let record = s.next("record");
            if record["run"].is_null() {
                break record;
            }
        };
        assert_eq!(record["runs"].as_array().unwrap().len(), 3);
        shapes.push(shape(&record));
        let saved: Value = serde_json::from_slice(&fs::read(home.data("events.json")).unwrap()).unwrap();
        // What the busiest process was called is the only key that isn't fixed.
        let plain = |mut v: Value| {
            v["runs"].as_array_mut().unwrap().iter_mut().for_each(|r| r["tally"] = Value::Null);
            shape(&v)
        };
        shapes.push(plain(saved));
        shapes[1] = plain(record);

        let hour = connections_hour(at);
        s.send(&format!(r#"{{"type":"connections","since":{}}}"#, hour + 5));
        let mut reply = s.next("connections");
        reply["connections"].as_array_mut().unwrap().retain(|r| r["at"] == hour);
        assert_eq!(reply["connections"].as_array().unwrap().len(), 5);
        messages.push(reply);

        // Keeping less forgets what is older.
        home.write("config.json", r#"{"save_history":true,"history_hours":1,"interval_secs":1}"#);
        s.send(r#"{"type":"reload"}"#);
        let kept = s.next("minutes")["minutes"].as_array().unwrap().len();
        assert_eq!(fs::read_to_string(home.data("history.jsonl")).unwrap().lines().count(), kept);
        assert!(!fs::read_to_string(home.data("connections.jsonl")).unwrap().contains("140.82.112.3"));
        // Switching off keeps the files until the user asks.
        home.write("config.json", r#"{"save_history":false,"history_hours":1,"interval_secs":1}"#);
        s.send(r#"{"type":"reload"}"#);
        s.next("sample");
        assert!(home.data("history.jsonl").exists());
        s.send(r#"{"type":"forget"}"#);
        s.next("sample");
        assert!(!home.data("history.jsonl").exists() && !home.data("events.json").exists() && !home.data("connections.jsonl").exists());
        s.send(r#"{"type":"quit"}"#);
        assert_eq!(s.end(), Some(0));
        assert!(!home.data("server.sock").exists());

        messages[0].as_object_mut().unwrap().retain(|k, _| k != "exe" && k != "built");
        (messages, shapes, kept)
    }).collect();
    // A clock tick between the two may drop one more minute.
    assert!(seen[0].2.abs_diff(seen[1].2) <= 1);
    assert_eq!(seen[0].0, seen[1].0);
    assert_eq!(seen[0].1, seen[1].1);
}

#[test]
#[ignore = "needs SPO2_OTHER"]
fn ending() {
    let trees = [0, 1].map(|i| {
        let program = &programs()[i];
        let home = Home::new("end", i);
        home.write("config.json", r#"{"save_history":true}"#);
        let mut s = Server::start(program, &home);
        s.next("record");
        // With history on it outlives its client, and a signal ends it cleanly.
        let id = s.child.id().to_string();
        s.lines.get_ref().shutdown(std::net::Shutdown::Both).unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        assert!(s.child.try_wait().unwrap().is_none());
        assert!(Command::new("kill").args(["-TERM", &id]).status().unwrap().success());
        assert_eq!(s.end(), Some(0));
        assert!(!home.data("server.sock").exists());
        let left = tree(&home.0, program, &home);

        // Without history it leaves with its last client.
        home.write("config.json", r#"{"save_history":false}"#);
        let mut s = Server::start(program, &home);
        s.next("record");
        s.lines.get_ref().shutdown(std::net::Shutdown::Both).unwrap();
        assert_eq!(s.end(), Some(0));
        (left, tree(&home.0, program, &home))
    });
    assert_eq!(trees[0], trees[1]);
}
