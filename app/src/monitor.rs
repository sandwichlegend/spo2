//! The client thread: connects to the `spo2` server, builds frames, draws the menu bar strip,
//! and writes `config.json`.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::mem;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer};

use crate::config::Config;
use crate::connections::{Connection, Period};
use crate::engine::Snapshot;
use crate::fleet::{Fleet, FleetEvent, FleetSnapshot};
use crate::frame::{Frame, HISTORY};
use crate::history::{Minute, minute_of};
use crate::recorder::{self, Incident, Record};
use crate::strip::{self, Strip};

const INITIAL_BACKOFF: Duration = Duration::from_millis(200);
const MAX_BACKOFF: Duration = Duration::from_secs(3);
const START_POLL: Duration = Duration::from_millis(50);
const START_WAIT: Duration = Duration::from_secs(2);
const QUIT_WAIT: Duration = Duration::from_secs(2);
/// How often to look after the servers' connections, and for changes to `config.json`.
const TICK: Duration = Duration::from_secs(1);

pub enum Command {
    /// The user turned `before` into `after`.
    Configure { before: Config, after: Config },
    /// A window or the popover appeared and needs the latest frame.
    Shown,
    /// Starts or stops measuring a run.
    Measure(bool),
    /// The Network page is on screen for this period, or has left the screen.
    Connections(Option<Period>),
    TestServer(String),
    TrustServer(String),
    InstallServer { name: String, enable_history: bool },
    RefreshSuggestions,
    SystemSleep,
    SystemWake,
    MenuBarAppearance,
    /// The app is ending. The sender is dropped once every `ssh` has been stopped.
    Quit(Sender<()>),
}

/// Where frames go.
pub trait Surfaces: Send + 'static {
    /// Whether anything besides the menu bar is on screen.
    fn watched(&self) -> bool;
    /// Whether the main window is on screen.
    fn window_visible(&self) -> bool { self.watched() }
    fn show(&self, frame: &Arc<Frame>);
    fn show_fleet(&self, _fleet: &Arc<FleetSnapshot>) {}
    /// Passes on new settings, to the window only if it doesn't have them yet.
    fn configure(&self, config: &Config, window: bool);
    fn set_strip(&self, strip: &Strip);
    fn notify(&self, _incident: &Incident) {}
}

fn or_default<'de, T: Default + Deserialize<'de>, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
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
    Connections {
        #[serde(default, deserialize_with = "or_default")]
        since: u64,
        #[serde(default, deserialize_with = "or_default")]
        connections: Vec<Connection>,
    },
    Record(Record),
    Sample(Box<Snapshot>),
    #[serde(other)]
    Other,
}

pub enum Event {
    Command(Command),
    Message(u64, Message),
    Closed(u64),
    Fleet(FleetEvent),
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

    fn connections(&mut self, since: u64) -> bool {
        self.send(&format!(r#"{{"type":"connections","since":{since}}}"#))
    }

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

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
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
    let mut connections: Option<Arc<Vec<Connection>>> = None;
    let mut record: Option<Record> = None;
    let mut frame: Option<Arc<Frame>> = None;
    let mut strip: Option<Strip> = None;
    let mut redraw = false;
    // `config.json` is in `Library/Application Support/SpO2` there.
    let home = path.ancestors().nth(4).map_or_else(PathBuf::new, Path::to_owned);
    let mut fleet = Fleet::new(home, helper.clone(), events.clone(), &config);
    let mut servers: Arc<FleetSnapshot> = Arc::default();
    let mut config_mtime = file_mtime(&path);
    let (mut last_loop, mut last_wall) = (Instant::now(), SystemTime::now());
    let mut next_tick = last_loop + TICK;

    let mut next_id = 0u64;
    let mut checked_server = false;
    let mut sent_watch = false;
    let mut need_reload = false;
    let mut need_forget = false;
    let mut network_period: Option<Period> = None;
    let mut was_network_visible = false;
    let mut need_connections = false;
    let mut asked_since: Option<u64> = None;
    let mut warned_start = false;
    let mut link = Link { conn: None, retry_at: Some(Instant::now()), backoff: INITIAL_BACKOFF };
    let mut starting_until: Option<Instant> = None;
    let mut children: Vec<Child> = Vec::new();

    let ask_connections = |link: &mut Link, period: Period, history_hours: u32, asked: &mut Option<u64>| -> bool {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let since = period.since(now, history_hours);
        if link.connections(since) {
            *asked = Some(since);
            true
        } else {
            false
        }
    };

    loop {
        reap(&mut children);
        let (now, wall) = (Instant::now(), SystemTime::now());
        // The clock ran on without this thread, so the Mac slept.
        if wall.duration_since(last_wall).unwrap_or_default() > now - last_loop + Duration::from_secs(15) {
            fleet.on_sleep();
            fleet.on_wake();
        }
        (last_loop, last_wall) = (now, wall);
        if now >= next_tick {
            next_tick = now + TICK;
            fleet.tick(now);
            let mtime = file_mtime(&path);
            if mtime.is_some() && mtime != config_mtime {
                config_mtime = mtime;
                match Config::read(&path) {
                    Ok(Some(disk)) if disk.servers != config.servers || disk.items != config.items => {
                        config = disk;
                        surfaces.configure(&config, true);
                        fleet.reconcile(&config);
                        redraw = true;
                    }
                    Ok(_) => {}
                    // Likely a typo in a hand edit, which the next save may correct.
                    Err(e) => eprintln!("spo2: {} is not valid ({e}); keeping the settings in use", path.display()),
                }
            }
        }
        if let Some(news) = fleet.news() {
            surfaces.show_fleet(&news);
            servers = news;
            redraw = true;
        }
        if mem::take(&mut redraw) && let Some(frame) = &frame {
            let new = strip::render(&config, frame, &servers);
            if strip.as_ref() != Some(&new) {
                surfaces.set_strip(&new);
                strip = Some(new);
            }
        }

        if link.conn.is_none() && link.retry_at.is_some_and(|at| Instant::now() >= at) {
            match connect(&sock, &mut next_id, &events) {
                Ok(c) => {
                    (link.conn, link.retry_at) = (Some(c), None);
                    starting_until = None;
                    sent_watch = surfaces.watched() && link.watch(true);
                    need_reload = need_reload && !link.reload();
                    need_forget = need_forget && !link.forget();
                    if let Some(period) = network_period.filter(|_| need_connections || surfaces.window_visible()) {
                        let sent = ask_connections(&mut link, period, config.history_hours, &mut asked_since);
                        need_connections = !sent;
                        was_network_visible = sent;
                    }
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

        let until = link.retry_at.map_or(next_tick, |at| at.min(next_tick));
        let event = match inbox.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => {
                // Timed out waiting for an old server to close after `quit`.
                if link.conn.as_ref().is_some_and(|c| c.replacing)
                    && link.retry_at.is_some_and(|at| Instant::now() >= at)
                {
                    link.close();
                    link.retry_now();
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };

        match event {
            Event::Quit => break,
            Event::Command(Command::Quit(_done)) => {
                fleet.shutdown();
                break;
            }
            Event::Command(Command::Configure { before, after }) => {
                let new = after.commit(&before, &path).unwrap_or_else(|e| {
                    eprintln!("spo2: can't save {}: {e}", path.display());
                    after.clone()
                });
                let window_knows = before == config && after == new;
                // A graph can't mix samples taken at two paces.
                if new.interval_secs != config.interval_secs {
                    past.clear();
                }
                let hours_changed = new.history_hours != config.history_hours;
                if hours_changed {
                    let (now, secs) = (minute_of(SystemTime::now()), u64::from(new.history_hours) * 3600);
                    Arc::make_mut(&mut minutes).retain(|m| m.at + secs > now);
                }
                let (before, after) = (config.save_history == Some(true), new.save_history == Some(true));
                need_forget = !after && (before || need_forget);
                if need_forget {
                    connections = None;
                }
                config = new;
                need_reload = !link.reload();
                need_forget = need_forget && !link.forget();
                if hours_changed
                    && let Some(period) = network_period
                    && surfaces.window_visible()
                {
                    need_connections = !ask_connections(&mut link, period, config.history_hours, &mut asked_since);
                }
                fleet.reconcile(&config);
                surfaces.configure(&config, !window_knows);
                redraw = true;
            }
            Event::Command(Command::Shown) => {
                if let Some(frame) = &frame {
                    surfaces.show(frame);
                }
                surfaces.show_fleet(&servers);
                sent_watch = sent_watch || link.watch(true);
            }
            Event::Command(Command::Measure(on)) => {
                link.measure(on);
            }
            Event::Command(Command::Connections(period)) => {
                network_period = period;
                match period {
                    Some(period) => {
                        let sent = ask_connections(&mut link, period, config.history_hours, &mut asked_since);
                        need_connections = !sent;
                        was_network_visible = sent;
                    }
                    None => {
                        need_connections = false;
                        was_network_visible = false;
                    }
                }
            }
            Event::Command(Command::TestServer(name)) => fleet.connect(&name),
            Event::Command(Command::TrustServer(name)) => fleet.trust(&name),
            Event::Command(Command::InstallServer { name, enable_history }) => fleet.install(&name, enable_history),
            Event::Command(Command::RefreshSuggestions) => fleet.refresh_suggestions(&config),
            Event::Command(Command::SystemSleep) => fleet.on_sleep(),
            Event::Command(Command::SystemWake) => fleet.on_wake(),
            Event::Command(Command::MenuBarAppearance) => (strip, redraw) = (None, true),
            Event::Fleet(event) => fleet.handle(event),
            Event::Closed(id) => {
                let Some(replacing) = link.conn.as_ref().filter(|c| c.id == id).map(|c| c.replacing) else { continue };
                link.close();
                sent_watch = false;
                was_network_visible = false;
                asked_since = None;
                if network_period.is_none() {
                    connections = None;
                }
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
                        if let Some(period) = network_period
                            && surfaces.window_visible()
                        {
                            need_connections = !ask_connections(&mut link, period, config.history_hours, &mut asked_since);
                        }
                    }
                    Message::Connections { since, connections: rows } => {
                        if asked_since.is_none_or(|want| want == since) {
                            connections = Some(Arc::new(rows));
                            if !past.is_empty() {
                                let new = Arc::new(Frame::new(
                                    past.clone(),
                                    record.clone().unwrap_or_default(),
                                    minutes.clone(),
                                    connections.clone(),
                                ));
                                if surfaces.watched() {
                                    surfaces.show(&new);
                                }
                                frame = Some(new);
                            }
                        }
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
                        let new = Arc::new(Frame::new(
                            past.clone(),
                            record.clone().unwrap_or_default(),
                            minutes.clone(),
                            connections.clone(),
                        ));
                        let watched = surfaces.watched();
                        if watched {
                            surfaces.show(&new);
                        }
                        if watched != sent_watch && link.watch(watched) {
                            sent_watch = watched;
                        }
                        let network_visible = network_period.is_some() && surfaces.window_visible();
                        if network_visible && !was_network_visible
                            && let Some(period) = network_period
                        {
                            need_connections = !ask_connections(&mut link, period, config.history_hours, &mut asked_since);
                        }
                        was_network_visible = network_visible;
                        frame = Some(new);
                        redraw = true;
                    }
                    Message::Other => {}
                }
            }
        }
    }

    fleet.shutdown();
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
        fleets: Option<Sender<Arc<FleetSnapshot>>>,
        configs: Option<Sender<Config>>,
        strips: Sender<usize>,
        notices: Option<Sender<Notice>>,
    }

    impl Spy {
        fn with_notices(mut self) -> (Self, Receiver<Notice>) {
            let (tx, rx) = channel();
            self.notices = Some(tx);
            (self, rx)
        }

        fn with_fleet(mut self) -> (Self, Receiver<Arc<FleetSnapshot>>, Receiver<Config>) {
            let (ftx, frx) = channel();
            let (ctx, crx) = channel();
            self.fleets = Some(ftx);
            self.configs = Some(ctx);
            (self, frx, crx)
        }
    }

    impl Surfaces for Spy {
        fn watched(&self) -> bool { self.watched.load(Ordering::Relaxed) }
        fn show(&self, frame: &Arc<Frame>) { let _ = self.frames.send(frame.clone()); }
        fn show_fleet(&self, fleet: &Arc<FleetSnapshot>) {
            if let Some(fleets) = &self.fleets {
                let _ = fleets.send(fleet.clone());
            }
        }
        fn configure(&self, config: &Config, window: bool) {
            if let Some(configs) = self.configs.as_ref().filter(|_| window) {
                let _ = configs.send(config.clone());
            }
        }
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
        (Spy { watched: flag.clone(), frames: ftx, fleets: None, configs: None, strips: stx, notices: None }, flag, frx, srx)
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
        let configure = |after: &Config| Command::Configure { before: after.clone(), after: after.clone() };
        commands.send(configure(&changed)).unwrap();
        assert!(drawn.recv_timeout(WAIT).expect("a redraw") < before);
        assert_eq!(Config::load(&path), changed);
        let sent = || sent_rx.recv_timeout(WAIT).expect("a message");
        assert_eq!(sent(), r#"{"type":"reload"}"#);

        // Only switching history off deletes it, not every save that says it's off.
        changed.save_history = Some(false);
        commands.send(configure(&changed)).unwrap();
        assert_eq!([sent(), sent()], [r#"{"type":"reload"}"#, r#"{"type":"forget"}"#]);
        commands.send(configure(&changed)).unwrap();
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

    #[test]
    fn connections_are_asked_only_while_network_page_is_on_screen() {
        let dir = TempDir::new();
        let listener = UnixListener::bind(dir.path("server.sock")).unwrap();
        let (asked_tx, asked_rx) = channel::<u64>();
        let (tick_tx, tick_rx) = channel::<&'static str>();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            assert_eq!(read_line(&mut reader).trim(), r#"{"type":"watch","on":true}"#);
            stream
                .write_all(concat!(
                    "{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}\n",
                    "{\"type\":\"minutes\",\"minutes\":[]}\n",
                    "{\"type\":\"record\",\"incidents\":[],\"runs\":[],\"run\":null}\n",
                    "{\"type\":\"sample\",\"cpu_usage\":20.0}\n",
                ).as_bytes())
                .unwrap();

            // Send a minute while away from the Network page: must not ask for connections.
            let _ = tick_rx.recv_timeout(WAIT).unwrap();
            stream
                .write_all(b"{\"type\":\"minute\",\"minute\":{\"at\":1800000060,\"net_down\":500.0,\"apps\":[{\"name\":\"Safari\",\"down\":400.0,\"up\":20.0}]}}\n")
                .unwrap();
            stream.write_all(b"{\"type\":\"sample\",\"cpu_usage\":21.0}\n").unwrap();

            // Wait for 3 requests: open Network (Hour), change period (Day), and minute tick while on Network.
            for expected in 0..3 {
                let line = read_line(&mut reader);
                let msg: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
                assert_eq!(msg["type"], "connections");
                let since = msg["since"].as_u64().unwrap();
                asked_tx.send(since).unwrap();
                let reply = format!(
                    "{{\"type\":\"connections\",\"since\":{since},\"connections\":[{{\"at\":{since},\"app\":\"App{expected}\",\"remote\":\"1.1.1.1\",\"port\":443,\"protocol\":\"tcp\",\"count\":1,\"down\":1024,\"up\":512,\"first\":{since},\"last\":{since},\"extra\":true}}],\"unknown\":1}}\n"
                );
                stream.write_all(reply.as_bytes()).unwrap();
                if expected == 1 {
                    // Wait for signal to emit a minute tick while on Network page.
                    let _ = tick_rx.recv_timeout(WAIT).unwrap();
                    stream
                        .write_all(b"{\"type\":\"minute\",\"minute\":{\"at\":1800000120,\"net_down\":600.0}}\n")
                        .unwrap();
                }
            }

            // Leave Network page, wait for the fence so Connections(None) has been handled,
            // then send another minute + sample and verify no further connections request arrives.
            assert_eq!(read_line(&mut reader).trim(), r#"{"type":"measure","on":false}"#);
            stream
                .write_all(b"{\"type\":\"minute\",\"minute\":{\"at\":1800000180,\"net_down\":700.0}}\n{\"type\":\"sample\",\"cpu_usage\":22.0}\n")
                .unwrap();
            let mut rest = String::new();
            while reader.read_line(&mut rest).unwrap_or(0) > 0 {
                if rest.contains("\"connections\"") {
                    let _ = asked_tx.send(0);
                }
                rest.clear();
            }
        });

        let (commands, inbox) = channel();
        let (spy, _, frames, _) = spy(true);
        let path = dir.path("config.json");
        let client = thread::spawn(move || run_with(Config::default(), path, None, inbox, spy));

        let first = frames.recv_timeout(WAIT).expect("initial frame");
        assert!(first.connections.is_none());

        // Minute arrives while away from Network page.
        tick_tx.send("away-minute").unwrap();
        let after_minute = frames.recv_timeout(WAIT).expect("frame after away minute");
        assert_eq!(after_minute.day[0].apps[0].name, "Safari");
        assert!(after_minute.connections.is_none());
        assert!(asked_rx.try_recv().is_err());

        // Open Network page for Period::Hour.
        commands.send(Command::Connections(Some(Period::Hour))).unwrap();
        let since_hour = asked_rx.recv_timeout(WAIT).expect("hour request");
        let f_hour = frames.recv_timeout(WAIT).expect("frame with hour connections");
        assert_eq!(f_hour.connections.as_ref().unwrap()[0].app, "App0");

        // Switch period to Period::Day: since moves back 23 hours.
        commands.send(Command::Connections(Some(Period::Day))).unwrap();
        let since_day = asked_rx.recv_timeout(WAIT).expect("day request");
        assert!(since_day < since_hour);
        let f_day = frames.recv_timeout(WAIT).expect("frame with day connections");
        assert_eq!(f_day.connections.as_ref().unwrap()[0].app, "App1");

        // Minute arrives while on Network page: asks again.
        tick_tx.send("on-network-minute").unwrap();
        let _ = asked_rx.recv_timeout(WAIT).expect("minute beat request");
        let f_tick = frames.recv_timeout(WAIT).expect("frame after minute beat");
        assert_eq!(f_tick.connections.as_ref().unwrap()[0].app, "App2");

        // Leave Network page: fence with Measure(false), then another minute must not ask.
        commands.send(Command::Connections(None)).unwrap();
        commands.send(Command::Measure(false)).unwrap();
        let f_left = frames.recv_timeout(WAIT).expect("frame after leaving");
        assert_eq!(f_left.now().cpu_usage, 22.0);

        drop(commands);
        client.join().unwrap();
        server.join().unwrap();
        assert!(asked_rx.try_recv().is_err());
    }

    #[test]
    fn connections_ask_again_after_reconnect_and_older_server_leaves_none() {
        let dir = TempDir::new();
        let listener = UnixListener::bind(dir.path("server.sock")).unwrap();
        let (drop_tx, drop_rx) = channel();
        let server = thread::spawn(move || {
            // Older server: never answers `connections`.
            let (mut first, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(first.try_clone().unwrap());
            assert_eq!(read_line(&mut reader).trim(), r#"{"type":"watch","on":true}"#);
            first
                .write_all(concat!(
                    "{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}\n",
                    "{\"type\":\"minutes\",\"minutes\":[]}\n",
                    "{\"type\":\"record\",\"incidents\":[],\"runs\":[],\"run\":null}\n",
                    "{\"type\":\"sample\",\"cpu_usage\":10.0}\n",
                ).as_bytes())
                .unwrap();
            let req = read_line(&mut reader);
            assert!(req.contains("\"type\":\"connections\""));
            first.write_all(b"{\"type\":\"sample\",\"cpu_usage\":12.0}\n").unwrap();
            drop_rx.recv_timeout(WAIT).unwrap();
            drop(reader);
            drop(first);

            // Newer server after reconnect: client must ask immediately and get fresh rows.
            let (mut second, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(second.try_clone().unwrap());
            assert_eq!(read_line(&mut reader).trim(), r#"{"type":"watch","on":true}"#);
            let req = read_line(&mut reader);
            let msg: serde_json::Value = serde_json::from_str(req.trim()).unwrap();
            assert_eq!(msg["type"], "connections");
            let since = msg["since"].as_u64().unwrap();
            second
                .write_all(format!(
                    concat!(
                        "{{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}}\n",
                        "{{\"type\":\"minutes\",\"minutes\":[]}}\n",
                        "{{\"type\":\"record\",\"incidents\":[],\"runs\":[],\"run\":null}}\n",
                        "{{\"type\":\"connections\",\"since\":{since},\"connections\":[{{\"at\":{since},\"app\":\"Dropbox\",\"remote\":\"162.125.6.1\",\"port\":443,\"protocol\":\"tcp\",\"count\":2,\"down\":5000,\"up\":1000,\"first\":{since},\"last\":{since}}}]}}\n",
                        "{{\"type\":\"sample\",\"cpu_usage\":30.0}}\n",
                    ),
                    since = since,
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

        let _ = frames.recv_timeout(WAIT).expect("first frame");
        commands.send(Command::Connections(Some(Period::Day))).unwrap();
        let older = frames.recv_timeout(WAIT).expect("second frame from older server");
        assert!(older.connections.is_none());

        drop_tx.send(()).unwrap();
        let reconnected = frames.recv_timeout(WAIT).expect("frame after reconnect");
        let rows = reconnected.connections.as_ref().expect("connections from new server");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].app, "Dropbox");

        drop(commands);
        client.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn a_save_keeps_what_the_command_line_wrote_and_a_typo_resets_nothing() {
        use crate::server_list::{MarkerIcon, ServerEntry};

        let dir = TempDir::new();
        let path = dir.path("config.json");
        let start = Config { servers: vec![ServerEntry::new("a.invalid")], ..Config::default() };
        start.save(&path).unwrap();
        let (commands, inbox) = channel();
        let (spy, ..) = spy(false);
        let (spy, _fleets, configs) = spy.with_fleet();
        let (first, file) = (start.clone(), path.clone());
        let client = thread::spawn(move || run_with(first, file, None, inbox, spy));

        // Both change the same server before the app looks at the file again.
        let mut theirs = start.clone();
        theirs.servers[0].marker.label = "renamed".into();
        theirs.servers.push(ServerEntry::new("b.invalid"));
        theirs.save(&path).unwrap();
        let mut mine = start.clone();
        mine.servers[0].marker.icon = MarkerIcon::Cloud;
        commands.send(Command::Configure { before: start, after: mine }).unwrap();
        let told = loop {
            let told = configs.recv_timeout(WAIT).expect("the window hears of the merge");
            if told.servers[0].marker.icon == MarkerIcon::Cloud {
                break told;
            }
        };
        assert_eq!((told.servers.len(), &*told.servers[0].marker.label), (2, "renamed"));
        assert_eq!(Config::read(&path).unwrap().unwrap(), told);

        let typo = "{\"interval_secs\": 5,}";
        std::fs::write(&path, typo).unwrap();
        thread::sleep(TICK * 2);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), typo);
        assert!(configs.try_recv().is_err());

        // Saving over it keeps a copy.
        let next = Config { interval_secs: 10, ..told.clone() };
        commands.send(Command::Configure { before: told, after: next.clone() }).unwrap();
        drop(commands);
        client.join().unwrap();
        assert_eq!(Config::read(&path).unwrap().unwrap(), next);
        assert_eq!(std::fs::read_to_string(dir.path("config.json.bad")).unwrap(), typo);
    }

    #[test]
    fn fleet_shares_one_ssh_stream_recovers_from_reboot_and_sleep_and_syncs_config() {
        use std::net::TcpListener;
        use std::process::Command as Proc;

        use crate::config::{Item, Look, Metric};
        use crate::fleet::ServerState;
        use crate::server_list::ServerEntry;

        let sshd = Path::new("/usr/sbin/sshd");
        if !sshd.is_file() {
            return;
        }
        let dir = TempDir(PathBuf::from(format!("/tmp/s2f-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let client_home = dir.path("h");
        let remote_home = dir.path("r");
        let sshd_dir = dir.path("s");
        let data_dir = client_home.join("Library/Application Support/SpO2");
        std::fs::create_dir_all(client_home.join(".ssh")).unwrap();
        std::fs::create_dir_all(remote_home.join(".local/bin")).unwrap();
        std::fs::create_dir_all(&sshd_dir).unwrap();
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::set_permissions(client_home.join(".ssh"), std::fs::Permissions::from_mode(0o700)).unwrap();

        let remote_bin = remote_home.join(".local/bin/spo2");
        let built_engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/target/debug/spo2");
        if built_engine.is_file() {
            std::os::unix::fs::symlink(std::fs::canonicalize(built_engine).unwrap(), &remote_bin).unwrap();
        } else {
            let fake = "#!/usr/bin/env python3\nimport sys, time\nif '--version' in sys.argv: print('spo2 0.1.0'); sys.exit(0)\nprint('{\"type\":\"hello\",\"protocol\":1,\"version\":\"0.1.0\",\"os\":\"macos\",\"arch\":\"aarch64\"}', flush=True)\nonce = '--once' in sys.argv\nwhile True:\n    print('{\"type\":\"sample\",\"cpu_usage\":42.0,\"cpu_temp\":55.0,\"memory_total\":1000,\"memory_used\":500}', flush=True)\n    if once: break\n    time.sleep(1)\n";
            std::fs::write(&remote_bin, fake).unwrap();
            std::fs::set_permissions(&remote_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let host_key = sshd_dir.join("host_key");
        let client_key = client_home.join(".ssh/id_ed25519");
        for k in [&host_key, &client_key] {
            assert!(Proc::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(k).status().unwrap().success());
        }
        let conn_log = sshd_dir.join("conns.log");
        let pid_log = sshd_dir.join("pids.log");
        let force_sh = sshd_dir.join("force.sh");
        std::fs::write(
            &force_sh,
            format!(
                "#!/bin/sh\necho CONNECT >> {}\necho $$ >> {}\nexport HOME={}\nexport SPO2_NO_APP_FALLBACK=1\nexport PATH=\"$HOME/.local/bin:/usr/bin:/bin\"\nexec /bin/tcsh -c \"$SSH_ORIGINAL_COMMAND\"\n",
                conn_log.display(),
                pid_log.display(),
                remote_home.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&force_sh, std::fs::Permissions::from_mode(0o755)).unwrap();

        let pub_key = std::fs::read_to_string(client_key.with_extension("pub")).unwrap();
        let auth_keys = sshd_dir.join("authorized_keys");
        std::fs::write(&auth_keys, format!("command=\"{}\" {}\n", force_sh.display(), pub_key.trim())).unwrap();
        std::fs::set_permissions(&auth_keys, std::fs::Permissions::from_mode(0o600)).unwrap();

        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let sshd_cfg = sshd_dir.join("sshd_config");
        std::fs::write(
            &sshd_cfg,
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nPidFile {}\nMaxStartups 100\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\n",
                host_key.display(),
                auth_keys.display(),
                sshd_dir.join("sshd.pid").display()
            ),
        )
        .unwrap();

        let start_sshd = || {
            let mut cmd = Proc::new(sshd);
            cmd.arg("-f")
                .arg(&sshd_cfg)
                .args(["-D", "-e"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // SAFETY: `setpgid(0, 0)` is async-signal-safe.
            unsafe {
                cmd.pre_exec(|| {
                    libc::setpgid(0, 0);
                    Ok(())
                });
            }
            let child = cmd.spawn().unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while Instant::now() < until && std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
                thread::sleep(Duration::from_millis(25));
            }
            child
        };
        let kill_sshd = |proc: &mut Child| {
            unsafe { libc::kill(-(proc.id() as i32), libc::SIGKILL) };
            if let Ok(text) = std::fs::read_to_string(&pid_log) {
                for pid in text.lines().filter_map(|l| l.trim().parse::<i32>().ok()) {
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
            proc.wait().ok();
        };
        let mut sshd_proc = start_sshd();

        let host_pub = std::fs::read_to_string(host_key.with_extension("pub")).unwrap();
        let mut hp = host_pub.split_whitespace();
        let (kt, kd) = (hp.next().unwrap(), hp.next().unwrap());
        let kh = client_home.join(".ssh/known_hosts");
        std::fs::write(&kh, format!("[127.0.0.1]:{port} {kt} {kd}\n")).unwrap();
        std::fs::set_permissions(&kh, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(
            client_home.join(".ssh/config"),
            format!(
                "Host box\n  HostName 127.0.0.1\n  Port {port}\n  IdentityFile {}\n  IdentitiesOnly yes\nHost idle-box\n  HostName 127.0.0.1\n  Port {port}\n  IdentityFile {}\n  IdentitiesOnly yes\n",
                client_key.display(),
                client_key.display()
            ),
        )
        .unwrap();

        let sock = data_dir.join("server.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let local_srv = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                stream
                    .write_all(concat!(
                        "{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}\n",
                        "{\"type\":\"minutes\",\"minutes\":[]}\n",
                        "{\"type\":\"record\",\"incidents\":[],\"runs\":[],\"run\":null}\n",
                        "{\"type\":\"sample\",\"cpu_usage\":15.0,\"memory_total\":100,\"memory_used\":50}\n",
                    ).as_bytes())
                    .ok();
                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    line.clear();
                }
            }
        });

        let cfg_path = data_dir.join("config.json");
        let config = Config {
            interval_secs: 1,
            servers: vec![ServerEntry::new("box"), ServerEntry::new("idle-box")],
            items: vec![
                Item::new(Metric::Cpu, Look::Value, None),
                Item::new(Metric::Cpu, Look::Value, Some("box".into())),
                Item::new(Metric::Memory, Look::Value, Some("box".into())),
            ],
            ..Config::default()
        };
        config.save(&cfg_path).unwrap();

        let (commands, inbox) = channel();
        let (spy, _, _, _) = spy(true);
        let (spy, fleets, configs) = spy.with_fleet();
        let path_clone = cfg_path.clone();
        let client = thread::spawn(move || run_with(config, path_clone, None, inbox, spy));

        let wait_for = |rx: &Receiver<Arc<FleetSnapshot>>, pred: &dyn Fn(&FleetSnapshot) -> bool| -> Arc<FleetSnapshot> {
            let until = Instant::now() + Duration::from_secs(10);
            loop {
                let left = until.saturating_duration_since(Instant::now());
                let snap = rx.recv_timeout(left).expect("fleet snapshot before timeout");
                if pred(&snap) {
                    return snap;
                }
            }
        };

        let snap = wait_for(&fleets, &|f| f.online_frame("box").is_some());
        assert_eq!(snap.servers["idle-box"].state, ServerState::Idle);
        let connects = std::fs::read_to_string(&conn_log).unwrap_or_default().lines().count();
        assert_eq!(connects, 1, "expected 1 shared SSH connection for 2 items on box, got {connects}");

        commands.send(Command::TestServer("idle-box".into())).unwrap();
        let _ = wait_for(&fleets, &|f| f.online_frame("idle-box").is_some());

        commands.send(Command::SystemSleep).unwrap();
        let _ = wait_for(&fleets, &|f| f.online_frame("box").is_none());
        commands.send(Command::SystemWake).unwrap();
        let _ = wait_for(&fleets, &|f| f.online_frame("box").is_some());

        kill_sshd(&mut sshd_proc);
        let _ = wait_for(&fleets, &|f| {
            f.online_frame("box").is_none() && matches!(f.servers["box"].state, ServerState::Down(_))
        });
        let mut sshd_proc = start_sshd();
        let _ = wait_for(&fleets, &|f| f.online_frame("box").is_some());

        let mut external = Config::load(&cfg_path);
        external.servers.push(ServerEntry::new("cli-added"));
        thread::sleep(Duration::from_millis(50));
        external.save(&cfg_path).unwrap();
        let synced = configs.recv_timeout(Duration::from_secs(5)).expect("external config sync");
        assert!(synced.server("cli-added").is_some());

        assert!(!data_dir.join("history.jsonl").exists());
        assert!(!data_dir.join("events.json").exists());
        assert!(!data_dir.join("connections.jsonl").exists());

        drop(commands);
        client.join().unwrap();
        kill_sshd(&mut sshd_proc);
        local_srv.join().unwrap();
    }
}
