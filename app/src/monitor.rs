//! The client thread: connects to the `spo2` server, builds frames, draws the menu bar strip,
//! and writes `config.json`.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::config::Config;
use crate::engine::Snapshot;
use crate::frame::{Frame, HISTORY};
use crate::history::{Minute, minute_of};
use crate::recorder::{self, Incident, Record};
use crate::strip::{self, Strip};

const INITIAL_BACKOFF: Duration = Duration::from_millis(200);
const MAX_BACKOFF: Duration = Duration::from_secs(3);
const START_POLL: Duration = Duration::from_millis(50);
const START_WAIT: Duration = Duration::from_secs(2);
const QUIT_WAIT: Duration = Duration::from_secs(2);

pub enum Command {
    Configure(Config),
    /// A window or the popover appeared and needs the latest frame.
    Shown,
    /// Starts or stops measuring a run.
    Measure(bool),
}

/// Where frames go.
pub trait Surfaces: Send + 'static {
    /// Whether anything besides the menu bar is on screen.
    fn watched(&self) -> bool;
    fn show(&self, frame: &Arc<Frame>);
    fn configure(&self, config: &Config);
    fn set_strip(&self, strip: &Strip);
    fn notify(&self, _incident: &Incident) {}
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Message {
    Hello {
        #[serde(default)]
        exe: String,
        #[serde(default)]
        built: u64,
    },
    Minutes {
        #[serde(default)]
        minutes: Vec<Minute>,
    },
    Minute {
        minute: Minute,
    },
    Record(Record),
    Sample(Box<Snapshot>),
    #[serde(other)]
    Other,
}

enum Event {
    Command(Command),
    Message(u64, Message),
    Closed(u64),
    Quit,
}

struct Conn {
    id: u64,
    writer: UnixStream,
    /// It was told to quit, and only its end matters now.
    replacing: bool,
}

/// The connection, or when to try for one.
struct Link {
    conn: Option<Conn>,
    retry_at: Option<Instant>,
    backoff: Duration,
}

impl Link {
    /// Sends one message. False when there is nobody to take it.
    fn send(&mut self, message: &str) -> bool {
        let Some(c) = self.conn.as_mut().filter(|c| !c.replacing) else { return false };
        if c.writer.write_all(message.as_bytes()).and_then(|()| c.writer.write_all(b"\n")).is_err() {
            self.close();
            self.retry_later();
            return false;
        }
        true
    }

    fn watch(&mut self, on: bool) -> bool {
        self.send(if on { r#"{"type":"watch","on":true}"# } else { r#"{"type":"watch","on":false}"# })
    }

    fn measure(&mut self, on: bool) -> bool {
        self.send(if on { r#"{"type":"measure","on":true}"# } else { r#"{"type":"measure","on":false}"# })
    }

    fn reload(&mut self) -> bool { self.send(r#"{"type":"reload"}"#) }

    fn forget(&mut self) -> bool { self.send(r#"{"type":"forget"}"#) }

    fn close(&mut self) {
        if let Some(c) = self.conn.take() {
            c.writer.shutdown(Shutdown::Both).ok();
        }
    }

    fn retry_now(&mut self) {
        self.backoff = INITIAL_BACKOFF;
        self.retry_at = Some(Instant::now());
    }

    fn retry_later(&mut self) {
        self.retry_at = Some(Instant::now() + self.backoff);
        self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
    }
}

/// Where the `spo2` helper sits: `SPO2_HELPER` in development, or `../Helpers/spo2` in the bundle.
pub fn helper() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SPO2_HELPER").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    Some(exe.parent()?.parent()?.join("Helpers/spo2"))
}

pub fn run(config: Config, path: PathBuf, commands: Receiver<Command>, surfaces: impl Surfaces) {
    run_with(config, path, helper(), commands, surfaces);
}

fn run_with(
    mut config: Config,
    path: PathBuf,
    helper: Option<PathBuf>,
    commands: Receiver<Command>,
    surfaces: impl Surfaces,
) {
    let sock = path.with_file_name("server.sock");
    let (events, inbox) = channel();
    let forward = events.clone();
    thread::spawn(move || {
        for cmd in commands {
            if forward.send(Event::Command(cmd)).is_err() {
                return;
            }
        }
        let _ = forward.send(Event::Quit);
    });

    let mut past: VecDeque<Arc<Snapshot>> = VecDeque::new();
    let mut minutes: Arc<Vec<Minute>> = Arc::default();
    let mut record: Option<Record> = None;
    let mut frame: Option<Arc<Frame>> = None;
    let mut strip: Option<Strip> = None;

    let mut next_id = 0u64;
    let mut checked_server = false;
    let mut sent_watch = false;
    let mut need_reload = false;
    let mut need_forget = false;
    let mut warned_start = false;
    let mut link = Link { conn: None, retry_at: Some(Instant::now()), backoff: INITIAL_BACKOFF };
    let mut starting_until: Option<Instant> = None;
    let mut children: Vec<Child> = Vec::new();

    loop {
        reap(&mut children);
        if link.conn.is_none() && link.retry_at.is_some_and(|at| Instant::now() >= at) {
            match connect(&sock, &mut next_id, &events) {
                Ok(c) => {
                    (link.conn, link.retry_at) = (Some(c), None);
                    starting_until = None;
                    sent_watch = surfaces.watched() && link.watch(true);
                    need_reload = need_reload && !link.reload();
                    need_forget = need_forget && !link.forget();
                }
                Err(_) if starting_until.is_some_and(|until| Instant::now() < until && !children.is_empty()) => {
                    link.retry_at = Some(Instant::now() + START_POLL);
                }
                Err(_) => {
                    let was_starting = starting_until.take().is_some();
                    if was_starting {
                        link.retry_later();
                    } else if let Some(child) = start_helper(helper.as_deref(), &mut warned_start) {
                        children.push(child);
                        starting_until = Some(Instant::now() + START_WAIT);
                        link.retry_at = Some(Instant::now() + START_POLL);
                    } else {
                        link.retry_later();
                    }
                }
            }
        }

        let event = match link.retry_at {
            Some(at) => match inbox.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => {
                    // Timed out waiting for an old server to close after `quit`.
                    if link.conn.as_ref().is_some_and(|c| c.replacing) {
                        link.close();
                        link.retry_now();
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match inbox.recv() {
                Ok(event) => event,
                Err(_) => break,
            },
        };

        let mut redraw = false;
        match event {
            Event::Quit => break,
            Event::Command(Command::Configure(new)) => {
                // A graph can't mix samples taken at two paces.
                if new.interval_secs != config.interval_secs {
                    past.clear();
                }
                if new.history_hours != config.history_hours {
                    let (now, secs) = (minute_of(SystemTime::now()), u64::from(new.history_hours) * 3600);
                    Arc::make_mut(&mut minutes).retain(|m| m.at + secs > now);
                }
                let (before, after) = (config.save_history == Some(true), new.save_history == Some(true));
                need_forget = !after && (before || need_forget);
                config = new;
                if let Err(e) = config.save(&path) {
                    eprintln!("spo2: can't save {}: {e}", path.display());
                }
                need_reload = !link.reload();
                need_forget = need_forget && !link.forget();
                surfaces.configure(&config);
                redraw = true;
            }
            Event::Command(Command::Shown) => {
                if let Some(frame) = &frame {
                    surfaces.show(frame);
                }
                sent_watch = sent_watch || link.watch(true);
            }
            Event::Command(Command::Measure(on)) => {
                link.measure(on);
            }
            Event::Closed(id) => {
                let Some(replacing) = link.conn.as_ref().filter(|c| c.id == id).map(|c| c.replacing) else { continue };
                link.close();
                sent_watch = false;
                if replacing { link.retry_now() } else { link.retry_later() }
            }
            Event::Message(id, msg) => {
                if !link.conn.as_ref().is_some_and(|c| c.id == id && !c.replacing) {
                    continue;
                }
                link.backoff = INITIAL_BACKOFF;
                match msg {
                    Message::Hello { exe, built, .. } => {
                        if !checked_server {
                            checked_server = true;
                            if let Some((ours, our_built)) = helper.as_deref().and_then(helper_identity)
                                && (exe != ours || built != our_built)
                            {
                                if link.send(r#"{"type":"quit"}"#) && let Some(c) = &mut link.conn {
                                    c.replacing = true;
                                    link.retry_at = Some(Instant::now() + QUIT_WAIT);
                                } else {
                                    link.retry_now();
                                }
                            }
                        }
                    }
                    Message::Minutes { minutes: all } => {
                        minutes = Arc::new(all);
                    }
                    Message::Minute { minute } => {
                        let secs = u64::from(config.history_hours) * 3600;
                        let list = Arc::make_mut(&mut minutes);
                        // If the clock was set back, what it says now replaces what it said before.
                        list.retain(|m| m.at < minute.at && m.at + secs > minute.at);
                        list.push(minute);
                    }
                    Message::Record(new) => {
                        if config.notify_trouble {
                            for incident in recorder::began(record.as_ref(), &new) {
                                surfaces.notify(incident);
                            }
                        }
                        record = Some(new);
                    }
                    Message::Sample(now) => {
                        if past.len() == HISTORY {
                            past.pop_front();
                        }
                        past.push_back(Arc::from(now));
                        let new = Arc::new(Frame::new(past.clone(), record.clone().unwrap_or_default(), minutes.clone(), None));
                        let watched = surfaces.watched();
                        if watched {
                            surfaces.show(&new);
                        }
                        if watched != sent_watch && link.watch(watched) {
                            sent_watch = watched;
                        }
                        frame = Some(new);
                        redraw = true;
                    }
                    Message::Other => {}
                }
            }
        }

        if redraw && let Some(frame) = &frame {
            let new = strip::render(&config, frame);
            if strip.as_ref() != Some(&new) {
                surfaces.set_strip(&new);
                strip = Some(new);
            }
        }
    }

    link.close();
    reap(&mut children);
}

fn connect(sock: &Path, next_id: &mut u64, events: &Sender<Event>) -> io::Result<Conn> {
    let stream = UnixStream::connect(sock)?;
    let reader = stream.try_clone()?;
    *next_id += 1;
    let id = *next_id;
    let tx = events.clone();
    thread::spawn(move || {
        let mut lines = BufReader::new(reader);
        let mut buf = String::new();
        loop {
            buf.clear();
            match lines.read_line(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = buf.trim();
                    if line.is_empty() {
                        continue;
                    }
                    if let Ok(msg) = serde_json::from_str::<Message>(line)
                        && tx.send(Event::Message(id, msg)).is_err()
                    {
                        return;
                    }
                }
            }
        }
        let _ = tx.send(Event::Closed(id));
    });
    Ok(Conn { id, writer: stream, replacing: false })
}

fn helper_identity(path: &Path) -> Option<(String, u64)> {
    let exe = std::fs::canonicalize(path).ok()?;
    let built = std::fs::metadata(&exe).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some((exe.to_str()?.to_owned(), built))
}

fn start_helper(path: Option<&Path>, warned: &mut bool) -> Option<Child> {
    let Some(path) = path else {
        if !*warned {
            eprintln!("spo2: can't find the spo2 helper");
            *warned = true;
        }
        return None;
    };
    unsafe extern "C" {
        fn setsid() -> i32;
    }
    let mut cmd = std::process::Command::new(path);
    cmd.arg("serve").stdin(Stdio::null()).stdout(Stdio::null());
    // SAFETY: `setsid` is async-signal-safe and puts the server in its own session so it outlives the app.
    unsafe {
        cmd.pre_exec(|| {
            if setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    match cmd.spawn() {
        Ok(child) => Some(child),
        Err(e) => {
            if !*warned {
                eprintln!("spo2: can't start {}: {e}", path.display());
                *warned = true;
            }
            None
        }
    }
}

fn reap(children: &mut Vec<Child>) {
    children.retain_mut(|c| matches!(c.try_wait(), Ok(None)));
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!("s2-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self, name: &str) -> PathBuf { self.0.join(name) }
    }

    impl Drop for TempDir {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    type Notice = (recorder::Trouble, Option<String>);

    struct Spy {
        watched: Arc<AtomicBool>,
        frames: Sender<Arc<Frame>>,
        strips: Sender<usize>,
        notices: Option<Sender<Notice>>,
    }

    impl Spy {
        fn with_notices(mut self) -> (Self, Receiver<Notice>) {
            let (tx, rx) = channel();
            self.notices = Some(tx);
            (self, rx)
        }
    }

    impl Surfaces for Spy {
        fn watched(&self) -> bool { self.watched.load(Ordering::Relaxed) }
        fn show(&self, frame: &Arc<Frame>) { let _ = self.frames.send(frame.clone()); }
        fn configure(&self, _: &Config) {}
        fn set_strip(&self, strip: &Strip) { let _ = self.strips.send(strip.width); }
        fn notify(&self, incident: &Incident) {
            if let Some(notices) = &self.notices {
                let _ = notices.send((incident.trouble, incident.culprit.clone()));
            }
        }
    }

    fn spy(watched: bool) -> (Spy, Arc<AtomicBool>, Receiver<Arc<Frame>>, Receiver<usize>) {
        let flag = Arc::new(AtomicBool::new(watched));
        let (ftx, frx) = channel();
        let (stx, srx) = channel();
        (Spy { watched: flag.clone(), frames: ftx, strips: stx, notices: None }, flag, frx, srx)
    }

    fn read_line(reader: &mut BufReader<UnixStream>) -> String {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        line
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn a_change_is_saved_and_redraws_the_menu_bar_at_once() {
        let dir = TempDir::new();
        let listener = UnixListener::bind(dir.path("server.sock")).unwrap();
        let (sent_tx, sent_rx) = channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .write_all(concat!(
                    "{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}\n",
                    "{\"type\":\"minutes\",\"minutes\":[]}\n",
                    "{\"type\":\"record\",\"incidents\":[],\"runs\":[],\"run\":null}\n",
                    "{\"type\":\"sample\",\"cpu_usage\":25.0,\"cpu_temp\":50.0,\"memory_total\":100,\"memory_used\":50,\"net_down\":1000.0,\"net_up\":500.0}\n",
                ).as_bytes())
                .unwrap();
            let mut lines = BufReader::new(stream);
            let mut buf = String::new();
            while lines.read_line(&mut buf).unwrap_or(0) > 0 {
                let _ = sent_tx.send(buf.trim().to_owned());
                buf.clear();
            }
        });

        let (commands, inbox) = channel();
        let (spy, _, _, drawn) = spy(false);
        let config = Config { interval_secs: 60, ..Config::default() };
        let path = dir.path("config.json");
        let (first, file) = (config.clone(), path.clone());
        let client = thread::spawn(move || run_with(first, file, None, inbox, spy));

        let before = drawn.recv_timeout(WAIT).expect("a first strip");
        let mut changed = config;
        changed.items.truncate(1);
        changed.save_history = Some(true);
        commands.send(Command::Configure(changed.clone())).unwrap();
        assert!(drawn.recv_timeout(WAIT).expect("a redraw") < before);
        assert_eq!(Config::load(&path), changed);
        let sent = || sent_rx.recv_timeout(WAIT).expect("a message");
        assert_eq!(sent(), r#"{"type":"reload"}"#);

        // Only switching history off deletes it, not every save that says it's off.
        changed.save_history = Some(false);
        commands.send(Command::Configure(changed.clone())).unwrap();
        assert_eq!([sent(), sent()], [r#"{"type":"reload"}"#, r#"{"type":"forget"}"#]);
        commands.send(Command::Configure(changed.clone())).unwrap();
        commands.send(Command::Measure(true)).unwrap();
        assert_eq!([sent(), sent()], [r#"{"type":"reload"}"#, r#"{"type":"measure","on":true}"#]);

        drop(commands);
        client.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn a_frame_is_built_from_real_messages() {
        let dir = TempDir::new();
        let listener = UnixListener::bind(dir.path("server.sock")).unwrap();
        let (watch_tx, watch_rx) = channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let _ = watch_tx.send(read_line(&mut reader).trim().to_owned());
            stream
                .write_all(concat!(
                    "{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}\n",
                    "{\"type\":\"future_kind\",\"extra\":42}\n",
                    "{\"type\":\"minutes\",\"minutes\":[{\"at\":1800000000,\"cpu\":22.5,\"busiest\":\"clang\"}]}\n",
                    "{\"type\":\"minute\",\"minute\":{\"at\":1800000060,\"cpu\":45.0,\"busiest\":\"rustc\"}}\n",
                    "{\"type\":\"record\",\"incidents\":[{\"trouble\":\"cpu\",\"began\":1800000000,\"secs\":20.0,\"peak\":92.0,\"culprit\":\"clang\",\"ongoing\":true}],\"run\":{\"number\":2,\"began\":1800000030,\"secs\":10.0,\"cpu_peak\":80.0,\"temp_peak\":null,\"energy\":null,\"down\":0,\"up\":0,\"read\":0,\"written\":0,\"cpu_secs\":400.0,\"tally\":{\"clang\":400.0}},\"runs\":[]}\n",
                    "{\"type\":\"sample\",\"cpu_usage\":37.5,\"cpu_temp\":null,\"cores\":[{\"kind\":\"E\",\"usage\":20.0,\"mhz\":2700.0},{\"kind\":\"P\",\"usage\":60.0,\"mhz\":4400.0}],\"fans\":[1320.0],\"top_cpu\":[{\"pid\":42,\"cpu\":150.0,\"memory\":1048576,\"name\":\"clang\"}],\"top_memory\":[],\"unknown_field\":true}\n",
                ).as_bytes())
                .unwrap();
            let mut discard = String::new();
            while reader.read_line(&mut discard).unwrap_or(0) > 0 {
                discard.clear();
            }
        });

        let (commands, inbox) = channel();
        let (spy, _, frames, _) = spy(true);
        let path = dir.path("config.json");
        let client = thread::spawn(move || run_with(Config::default(), path, None, inbox, spy));

        assert_eq!(watch_rx.recv_timeout(WAIT).expect("watch on connect"), r#"{"type":"watch","on":true}"#);
        let frame = frames.recv_timeout(WAIT).expect("a frame");
        let s = frame.now();
        assert_eq!(s.cpu_usage, 37.5);
        assert!(s.cpu_temp.is_nan());
        assert_eq!((s.cores().len(), s.cpu_mhz(), s.fans()), (2, Some(4400.0), &[1320.0][..]));
        assert_eq!(s.top_cpu()[0].name(), "clang");
        assert_eq!((frame.day.len(), frame.day[1].cpu), (2, Some(45.0)));
        assert_eq!(frame.record.incidents.len(), 1);
        assert!(frame.record.incidents[0].ongoing);
        assert_eq!(frame.record.incidents[0].culprit.as_deref(), Some("clang"));
        let run = frame.record.run.as_ref().expect("ongoing run");
        assert_eq!((run.cpu_average(), run.busiest().as_deref()), (40.0, Some("clang")));
        assert!(run.energy.is_nan() && run.temp_peak.is_nan());

        drop(commands);
        client.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn a_dropped_connection_reconnects() {
        let dir = TempDir::new();
        let listener = UnixListener::bind(dir.path("server.sock")).unwrap();
        let (drop_tx, drop_rx) = channel();
        let server = thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();
            first
                .write_all(concat!(
                    "{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}\n",
                    "{\"type\":\"minutes\",\"minutes\":[]}\n",
                    "{\"type\":\"record\",\"incidents\":[],\"runs\":[],\"run\":null}\n",
                    "{\"type\":\"sample\",\"cpu_usage\":11.0}\n",
                ).as_bytes())
                .unwrap();
            drop_rx.recv_timeout(WAIT).unwrap();
            drop(first);

            let (mut second, _) = listener.accept().unwrap();
            second
                .write_all(concat!(
                    "{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}\n",
                    "{\"type\":\"minutes\",\"minutes\":[]}\n",
                    "{\"type\":\"record\",\"incidents\":[],\"runs\":[],\"run\":null}\n",
                    "{\"type\":\"sample\",\"cpu_usage\":77.0}\n",
                ).as_bytes())
                .unwrap();
            let mut reader = BufReader::new(second);
            let mut discard = String::new();
            while reader.read_line(&mut discard).unwrap_or(0) > 0 {
                discard.clear();
            }
        });

        let (commands, inbox) = channel();
        let (spy, _, frames, _) = spy(true);
        let path = dir.path("config.json");
        let client = thread::spawn(move || run_with(Config::default(), path, None, inbox, spy));

        let first = frames.recv_timeout(WAIT).expect("first frame");
        assert_eq!(first.now().cpu_usage, 11.0);
        drop_tx.send(()).unwrap();

        let second = frames.recv_timeout(WAIT).expect("reconnected frame");
        assert_eq!((second.now().cpu_usage, second.samples()), (77.0, 2));

        drop(commands);
        client.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn a_server_from_another_build_is_replaced_once() {
        let dir = TempDir::new();
        let sock = dir.path("server.sock");
        let helper = dir.path("spo2");
        let log = dir.path("starts.log");
        let script = r#"#!/usr/bin/env python3
import os, socket, sys, time

here = os.path.dirname(os.path.realpath(__file__))
sock_path = os.path.join(here, "server.sock")
log_path = os.path.join(here, "starts.log")
with open(log_path, "a") as f:
    f.write(" ".join(sys.argv[1:]) + "\n")
try:
    os.unlink(sock_path)
except FileNotFoundError:
    pass
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.settimeout(5.0)
srv.bind(sock_path)
srv.listen(4)
for cpu in (88.0, 99.0):
    conn, _ = srv.accept()
    conn.sendall(
        b'{"type":"hello","protocol":1,"exe":"/different/build","built":2}\n'
        b'{"type":"minutes","minutes":[]}\n'
        b'{"type":"record","incidents":[],"runs":[],"run":null}\n'
        + f'{{"type":"sample","cpu_usage":{cpu}}}\n'.encode()
    )
    end = time.monotonic() + (0.15 if cpu == 88.0 else 5.0)
    while time.monotonic() < end:
        conn.settimeout(max(0.01, end - time.monotonic()))
        try:
            data = conn.recv(4096)
        except socket.timeout:
            continue
        except OSError:
            break
        if not data:
            break
        if b'"quit"' in data:
            with open(log_path, "a") as f:
                f.write("GOT_QUIT\n")
    conn.close()
srv.close()
try:
    os.unlink(sock_path)
except FileNotFoundError:
    pass
"#;
        std::fs::write(&helper, script).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();

        let listener = UnixListener::bind(&sock).unwrap();
        let old_sock = sock.clone();
        let (quit_tx, quit_rx) = channel();
        let old_server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .write_all(b"{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/old/build\",\"built\":1}\n")
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                let got = line.trim().to_owned();
                line.clear();
                if got == r#"{"type":"quit"}"# {
                    let _ = quit_tx.send(got);
                    break;
                }
            }
            drop(reader);
            drop(listener);
            let _ = std::fs::remove_file(&old_sock);
        });

        let (commands, inbox) = channel();
        let (spy, _, frames, _) = spy(true);
        let path = dir.path("config.json");
        let client = thread::spawn(move || run_with(Config::default(), path, Some(helper), inbox, spy));

        assert_eq!(quit_rx.recv_timeout(WAIT).expect("quit sent to old server"), r#"{"type":"quit"}"#);
        old_server.join().unwrap();

        let first = frames.recv_timeout(WAIT).expect("frame from our helper");
        assert_eq!(first.now().cpu_usage, 88.0);
        // After a reconnect, a different hello must not trigger a second quit.
        let second = frames.recv_timeout(WAIT).expect("frame after reconnect");
        assert_eq!(second.now().cpu_usage, 99.0);

        drop(commands);
        client.join().unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "serve\n");
    }

    #[test]
    fn notifications_fire_only_for_incidents_that_begin_after_launch() {
        let dir = TempDir::new();
        let listener = UnixListener::bind(dir.path("server.sock")).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .write_all(concat!(
                    "{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}\n",
                    "{\"type\":\"minutes\",\"minutes\":[]}\n",
                    // Already ongoing at launch: must not notify.
                    "{\"type\":\"record\",\"incidents\":[{\"trouble\":\"cpu\",\"began\":1800000000,\"secs\":14.0,\"peak\":92.0,\"culprit\":\"clang\",\"ongoing\":true}],\"runs\":[],\"run\":null}\n",
                    // Same incident continues, and a new heat incident begins: notify only for heat.
                    "{\"type\":\"record\",\"incidents\":[{\"trouble\":\"cpu\",\"began\":1800000000,\"secs\":20.0,\"peak\":95.0,\"culprit\":\"clang\",\"ongoing\":true},{\"trouble\":\"heat\",\"began\":1800000010,\"secs\":10.0,\"peak\":94.0,\"culprit\":\"ffmpeg\",\"ongoing\":true}],\"runs\":[],\"run\":null}\n",
                    // Both end: must not notify.
                    "{\"type\":\"record\",\"incidents\":[{\"trouble\":\"cpu\",\"began\":1800000000,\"secs\":24.0,\"peak\":95.0,\"culprit\":\"clang\",\"ongoing\":false},{\"trouble\":\"heat\",\"began\":1800000010,\"secs\":14.0,\"peak\":94.0,\"culprit\":\"ffmpeg\",\"ongoing\":false}],\"runs\":[],\"run\":null}\n",
                    "{\"type\":\"sample\",\"cpu_usage\":20.0}\n",
                ).as_bytes())
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut discard = String::new();
            while reader.read_line(&mut discard).unwrap_or(0) > 0 {
                discard.clear();
            }
        });

        let (commands, inbox) = channel();
        let (spy, _, frames, _) = spy(true);
        let (spy, notices) = spy.with_notices();
        let config = Config { notify_trouble: true, ..Config::default() };
        let path = dir.path("config.json");
        let client = thread::spawn(move || run_with(config, path, None, inbox, spy));

        let _ = frames.recv_timeout(WAIT).expect("final frame");
        assert_eq!(notices.recv_timeout(WAIT).expect("heat notice"), (recorder::Trouble::Heat, Some("ffmpeg".into())));
        assert!(notices.try_recv().is_err());

        drop(commands);
        client.join().unwrap();
        server.join().unwrap();
    }
}
