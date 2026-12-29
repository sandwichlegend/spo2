//! The client thread: connects to the `spo2` server, builds frames, draws the menu bar strip,
//! and writes `config.json`.

use std::collections::{HashSet, VecDeque};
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

use crate::access::Said;
use crate::config::Config;
#[cfg(any(test, feature = "snapshots", target_os = "ios"))]
use crate::config::Theme;
use crate::connections::{Connection, Period};
use crate::engine::Snapshot;
use crate::fleet::{Fleet, FleetEvent, FleetSnapshot};
use crate::frame::{Frame, HISTORY, recent};
use crate::history::{Minute, keep_minute, minute_of};
use crate::recorder::{self, Incident, Record};
use crate::strip::{self, Strip};

const INITIAL_BACKOFF: Duration = Duration::from_millis(200);
const MAX_BACKOFF: Duration = Duration::from_secs(3);
const START_POLL: Duration = Duration::from_millis(50);
const START_WAIT: Duration = Duration::from_secs(2);
const QUIT_WAIT: Duration = Duration::from_secs(2);
/// How often to look after the servers' connections, and for changes to `config.json`.
const TICK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Window,
    Popover,
    #[allow(dead_code, reason = "only the iPhone app makes one")]
    /// The iPhone app's one screen. `viewed` is `None` there while every server is on show.
    Phone,
}

#[allow(clippy::large_enum_variant, reason = "few are ever sent")]
pub enum Command {
    /// The user turned `before` into `after`.
    Configure { before: Config, after: Config },
    /// A window or the popover appeared and needs the latest frame.
    Shown,
    /// Which server a surface has on show (`None` is this Mac).
    View { surface: Surface, server: Option<String> },
    /// Starts or stops measuring a run.
    Measure(bool),
    /// The Network page is on screen for this period, or has left the screen.
    Connections(Option<Period>),
    TestServer(String),
    /// With the code that was made there.
    PairServer(String),
    /// Makes a code that lets another computer watch this Mac.
    MakeCode,
    /// Ends the access of the computer with this name.
    RemoveClient(String),
    TrustServer(String),
    InstallServer { name: String, enable_history: bool },
    /// The Servers page appeared.
    RefreshSuggestions,
    /// Gives this server a Live Activity on the iPhone, or ends it. Each server can have one.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    #[cfg_attr(not(target_os = "ios"), allow(dead_code, reason = "only the iPhone app can do it"))]
    Follow { server: String, on: bool },
    /// Puts this theme's icon on the Home Screen.
    #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
    #[cfg_attr(not(target_os = "ios"), allow(dead_code, reason = "only the iPhone app can do it"))]
    Icon(Theme),
    SystemSleep,
    SystemWake,
    SystemUnlock,
    MenuBarAppearance,
    /// The app is ending. The sender is dropped once every `ssh` has been stopped.
    Quit(Sender<()>),
}

/// Where frames go.
pub trait Surfaces: Send + 'static {
    /// Whether anything besides the menu bar is on screen.
    fn watched(&self) -> bool { self.window_visible() || self.popover_visible() }
    /// Whether the main window is on screen.
    fn window_visible(&self) -> bool { false }
    /// Whether the menu bar popover is open.
    fn popover_visible(&self) -> bool { false }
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
    /// The samples before the one that follows, oldest first.
    Recent {
        #[serde(default)]
        samples: Vec<Snapshot>,
    },
    Sample(Box<Snapshot>),
    #[serde(other)]
    Other,
}

pub enum Event {
    Command(Command),
    Message(u64, Message),
    Closed(u64),
    Fleet(FleetEvent),
    /// Pairing ended, for this reason if it failed.
    Paired(Option<String>),
    /// What the helper said about who may watch this Mac, or why it failed.
    Access(Result<Said, String>),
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
    let mut viewed_window: Option<String> = None;
    let mut viewed_popover: Option<String> = None;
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
    // A server stays on show for a tick after its surface closes, as the window that the popover opens shows up later.
    let mut lately = HashSet::new();
    let mut sync_viewed = |fleet: &mut Fleet, config: &Config, surfaces: &dyn Surfaces, win: &Option<String>, pop: &Option<String>, tick: bool| {
        let mut active = HashSet::new();
        if surfaces.window_visible() && let Some(name) = win {
            active.insert(name.clone());
        }
        if surfaces.popover_visible() && let Some(name) = pop {
            active.insert(name.clone());
        }
        let viewed: HashSet<String> = lately.union(&active).cloned().collect();
        lately = if tick { active } else { viewed.clone() };
        fleet.set_viewed(config, viewed);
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
            sync_viewed(&mut fleet, &config, &surfaces, &viewed_window, &viewed_popover, true);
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
                sync_viewed(&mut fleet, &config, &surfaces, &viewed_window, &viewed_popover, false);
                surfaces.show_fleet(&servers);
                sent_watch = sent_watch || link.watch(true);
            }
            Event::Command(Command::View { surface, server }) => {
                match surface {
                    Surface::Window => viewed_window = server,
                    Surface::Popover => viewed_popover = server,
                    Surface::Phone => {}
                }
                sync_viewed(&mut fleet, &config, &surfaces, &viewed_window, &viewed_popover, false);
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
            Event::Command(Command::PairServer(code)) => fleet.pair(&code),
            Event::Command(Command::MakeCode) => fleet.make_code(),
            Event::Command(Command::RemoveClient(name)) => fleet.remove_client(&name),
            Event::Command(Command::TrustServer(name)) => fleet.trust(&name),
            Event::Command(Command::InstallServer { name, enable_history }) => fleet.install(&name, enable_history),
            Event::Command(Command::RefreshSuggestions) => {
                fleet.refresh_suggestions(&config);
                fleet.show_clients();
            }
            #[cfg(any(test, feature = "snapshots", target_os = "ios"))]
            Event::Command(Command::Follow { .. } | Command::Icon(_)) => {}
            Event::Command(Command::SystemSleep) => fleet.on_sleep(),
            Event::Command(Command::SystemWake) => fleet.on_wake(),
            Event::Command(Command::SystemUnlock) => fleet.on_unlock(),
            Event::Command(Command::MenuBarAppearance) => (strip, redraw) = (None, true),
            Event::Fleet(event) => fleet.handle(event),
            Event::Paired(failure) => fleet.paired(failure),
            Event::Access(said) => fleet.hear_access(said),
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
                        keep_minute(&mut minutes, minute, config.history_hours);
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
                    // In place of what there was, as after a reconnect it holds the same samples.
                    Message::Recent { samples } => past = recent(samples),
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
    use crate::frame::Series;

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
        fn window_visible(&self) -> bool { self.watched.load(Ordering::Relaxed) }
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
            drop_rx.recv_timeout(WAIT).unwrap();
            drop(second);

            let (mut third, _) = listener.accept().unwrap();
            third
                .write_all(concat!(
                    "{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/fake\",\"built\":1}\n",
                    "{\"type\":\"recent\",\"samples\":[{\"cpu_usage\":11.0},{\"cpu_usage\":77.0},{\"cpu_usage\":80.0}]}\n",
                    "{\"type\":\"sample\",\"cpu_usage\":88.0}\n",
                ).as_bytes())
                .unwrap();
            let mut reader = BufReader::new(third);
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
        drop_tx.send(()).unwrap();

        let third = frames.recv_timeout(WAIT).expect("a frame with what was missed");
        assert_eq!(third.line(Series::Cpu, HISTORY), [11.0, 77.0, 80.0, 88.0]);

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
        use crate::config::{Item, Look, Metric};
        use crate::fleet::ServerState;
        use crate::server_list::ServerEntry;
        use crate::sshd::{self, Sshd};

        let Some(mut server) = Sshd::start("app", "/bin/tcsh") else { return };
        server.trust(None);
        let spo2 = server.remote.join(".local/bin/spo2");
        let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/target/debug/spo2");
        if built.is_file() {
            std::os::unix::fs::symlink(built, spo2).unwrap();
        } else {
            let hello = r#"{"type":"hello","protocol":1,"version":"0.1.0"}"#;
            let sample = r#"{"type":"sample","cpu_usage":42.0,"memory_total":1000,"memory_used":500}"#;
            let script = format!("#!/bin/sh\necho '{hello}'\nwhile echo '{sample}'; do [ \"$2\" = --once ] && exit; sleep 1; done\n");
            sshd::write(&spo2, &script, 0o755);
        }

        let data = server.client.join("Library/Application Support/SpO2");
        std::fs::create_dir_all(&data).unwrap();
        let path = data.join("config.json");
        let item = |metric, server: Option<&str>| Item::new(metric, Look::Value, server.map(Into::into));
        let config = Config {
            interval_secs: 1,
            servers: vec![ServerEntry::new("box"), ServerEntry::new("idle-box")],
            items: vec![item(Metric::Cpu, None), item(Metric::Cpu, Some("box")), item(Metric::Memory, Some("box"))],
            ..Config::default()
        };
        config.save(&path).unwrap();
        let (commands, inbox) = channel();
        let (spy, ..) = spy(true);
        let (spy, fleets, configs) = spy.with_fleet();
        let file = path.clone();
        let client = thread::spawn(move || run_with(config, file, None, inbox, spy));

        let wait_for = |wanted: &dyn Fn(&FleetSnapshot) -> bool| {
            let until = Instant::now() + Duration::from_secs(10);
            loop {
                let left = until.saturating_duration_since(Instant::now());
                let fleet = fleets.recv_timeout(left).expect("fleet snapshot before timeout");
                if wanted(&fleet) {
                    return fleet;
                }
            }
        };
        let live = |name: &'static str| move |fleet: &FleetSnapshot| fleet.online_frame(name).is_some();

        assert_eq!(wait_for(&live("box")).servers["idle-box"].state, ServerState::Idle);
        let logins = std::fs::read_to_string(server.root.join("logins")).unwrap().lines().count();
        assert_eq!(logins, 1, "two items on box share one connection");
        commands.send(Command::TestServer("idle-box".into())).unwrap();
        wait_for(&live("idle-box"));

        commands.send(Command::SystemSleep).unwrap();
        wait_for(&|fleet| !live("box")(fleet));
        commands.send(Command::SystemWake).unwrap();
        wait_for(&live("box"));

        server.stop();
        wait_for(&|fleet| !live("box")(fleet) && matches!(fleet.servers["box"].state, ServerState::Down(_)));
        server.process = sshd::serve(&server.root, server.port);
        wait_for(&live("box"));

        let mut external = Config::load(&path);
        external.servers.push(ServerEntry::new("cli-added"));
        external.save(&path).unwrap();
        let synced = configs.recv_timeout(Duration::from_secs(5)).expect("external config sync");
        assert!(synced.server("cli-added").is_some());

        drop(commands);
        client.join().unwrap();
        for saved in ["history.jsonl", "events.json", "connections.jsonl"] {
            assert!(!data.join(saved).exists(), "{saved}");
        }
    }
}
