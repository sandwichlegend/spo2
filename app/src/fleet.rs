//! The connections to added servers: a stream from each one the menu bar reads, and tests and installs.
//! What they read stays in memory and is never saved to disk.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::{CStr, CString};
use std::io::Write;
use std::mem;
use std::net::IpAddr;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::{Config, Item};
use crate::connections::Period;
use crate::engine::Snapshot;
use crate::frame::Frame;
use crate::monitor::Event;
use crate::remote::{self, Applied, RemoteMessage, RemoteState};
use crate::server_list::ssh_config_names;
use crate::ssh::{self, FollowEnd, FollowItem, Hello, Trouble};

const LONGEST_BACKOFF: u64 = 30;
const LOGIN_LIMIT: Duration = Duration::from_secs(25);
/// Enough to copy the 2 MB binary at 20 KB/s.
const INSTALL_LIMIT: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ServerState {
    #[default]
    Idle,
    Connecting,
    Installing,
    Online,
    Down(Trouble),
}

impl ServerState {
    pub fn install_target<'a>(&'a self, update: Option<&'a ssh::System>) -> Option<&'a ssh::System> {
        match self {
            Self::Down(Trouble::MissingSpo2(system) | Trouble::VersionMismatch { system, update_remote: true, .. }) => Some(system),
            Self::Online | Self::Idle => update,
            _ => None,
        }
    }
}

fn offline(why: impl Into<String>) -> ServerState { ServerState::Down(Trouble::Unreachable(why.into())) }

#[derive(Clone)]
pub struct ServerSnapshot {
    pub state: ServerState,
    /// Present only while `Online`, so no old number is ever shown as live.
    pub frame: Option<Arc<Frame>>,
    /// Wall-clock time of the last reading received from this server, if any.
    pub last_reading: Option<SystemTime>,
    pub power_step: Option<String>,
    pub note: Option<String>,
    pub update: Option<ssh::System>,
    pub interval_secs: u32,
    pub saves_history: Option<bool>,
    pub history_hours: u32,
    pub os: Option<String>,
    pub legacy: bool,
}

impl Default for ServerSnapshot {
    fn default() -> Self {
        Self {
            state: ServerState::default(),
            frame: None,
            last_reading: None,
            power_step: None,
            note: None,
            update: None,
            interval_secs: 2,
            saves_history: None,
            history_hours: 24,
            os: None,
            legacy: false,
        }
    }
}

#[derive(Clone, Default)]
pub struct FleetSnapshot {
    pub servers: BTreeMap<String, ServerSnapshot>,
    /// Names from the user's SSH config that aren't added yet.
    pub suggestions: Vec<String>,
}

impl FleetSnapshot {
    pub fn online_frame(&self, name: &str) -> Option<&Frame> { self.servers.get(name)?.frame.as_deref() }

    /// What an item reads: its server, or `mac` when it has none.
    pub fn frame_for<'a>(&'a self, item: &Item, mac: Option<&'a Frame>) -> Option<&'a Frame> {
        item.server.as_ref().map_or(mac, |name| self.online_frame(name))
    }
}

/// What the thread of a server's connection has to say.
pub struct FleetEvent {
    name: String,
    epoch: u64,
    news: News,
}

enum News {
    Message(RemoteMessage),
    /// An older `spo2 stream` rejected `--history`; fall back to a plain stream.
    UnsupportedHistory,
    /// The server isn't trusted yet, and its key is being fetched for the user to check.
    Untrusted,
    Ended(Trouble),
    Tested(Hello, Option<Box<Snapshot>>),
    /// What to tell the user, and the step that lets `spo2` read the server's power.
    Installed(Result<(String, Option<String>), String>),
}

#[derive(Default)]
struct Server {
    /// Whether the menu bar or a visible surface reads from it.
    watched: bool,
    /// Whether a visible window or popover currently has this server on show.
    viewed: bool,
    /// Whether `watch: true` has been sent on the current stream.
    sent_watch: bool,
    /// Whether the current stream has received its `hello`.
    greeted: bool,
    /// Older `spo2 stream` on this server rejected `--history`.
    plain_only: bool,
    state: ServerState,
    /// Which connection's events count. 0 when none do.
    epoch: u64,
    /// The `ssh` of the stream, test or install.
    ssh: Option<u32>,
    /// Pipe to `ssh`'s stdin for `watch` and `connections` requests.
    stdin: Option<ChildStdin>,
    /// Since when that `ssh` has had no answer.
    waiting: Option<Instant>,
    read_at: Option<Instant>,
    last_reading: Option<SystemTime>,
    retry_at: Option<Instant>,
    retries: u32,
    /// The screen was unlocked during this login, so it gets another try if it fails.
    unlocked: bool,
    remote: RemoteState,
    power_step: Option<String>,
    note: Option<String>,
    update: Option<(ssh::System, String)>,
}

/// What it takes to start a connection.
struct Starter {
    home: PathBuf,
    events: Sender<Event>,
    interval_secs: u32,
    last_epoch: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Recovery {
    Auto,
    LoginPaused,
    Blocked,
}

impl Server {
    fn recovery(&self) -> Recovery {
        match &self.state {
            ServerState::Installing => Recovery::Blocked,
            ServerState::Down(trouble) => match trouble {
                Trouble::Unreachable(_) => Recovery::Auto,
                Trouble::AuthFailed(_) | Trouble::LoginTimedOut => Recovery::LoginPaused,
                Trouble::Untrusted(_)
                | Trouble::HostKeyChanged(_)
                | Trouble::MissingSpo2(_)
                | Trouble::VersionMismatch { .. } => Recovery::Blocked,
            },
            ServerState::Idle | ServerState::Connecting | ServerState::Online => Recovery::Auto,
        }
    }

    /// Ends the stream, test or install. Its `ssh` still reports that it closed, which is no news by then.
    fn disconnect(&mut self) {
        self.stdin = None;
        if let Some(pid) = self.ssh.take() {
            // SAFETY: terminating our own spawned ssh child process.
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        }
        (self.epoch, self.waiting, self.retry_at) = (0, None, None);
        (self.unlocked, self.greeted, self.sent_watch) = (false, false, false);
        self.remote.on_disconnect();
    }

    /// Stops after a login that failed, unless the user may only just have unlocked its key.
    fn pause_login(&mut self, trouble: Trouble) {
        let again = mem::take(&mut self.unlocked) && self.watched;
        self.disconnect();
        self.state = ServerState::Down(trouble);
        self.retry_at = again.then(Instant::now);
    }

    /// Writes a client request line to the stream's non-blocking stdin pipe.
    fn send_line(&mut self, line: &str) -> bool {
        let Some(stdin) = self.stdin.as_mut() else { return false };
        stdin.write_all(line.as_bytes()).is_ok()
    }

    /// Keeps the server's `watch` state aligned with whether this server is currently on show.
    fn sync_watch(&mut self) {
        if self.greeted && self.stdin.is_some() && self.viewed != self.sent_watch && self.send_line(remote::watch_line(self.viewed)) {
            self.sent_watch = self.viewed;
        }
    }

    /// Runs `ssh` in place of the connection there was, and `work` on what it says.
    fn start(
        &mut self,
        name: &str,
        starter: &mut Starter,
        state: ServerState,
        mut ssh: Command,
        keep_stdin: bool,
        work: impl FnOnce(Child, &dyn Fn(News)) -> News + Send + 'static,
    ) {
        self.disconnect();
        let mut ssh = match ssh.spawn() {
            Ok(ssh) => ssh,
            Err(e) => {
                self.state = offline(format!("can't run ssh: {e}"));
                self.retry_later(Instant::now());
                return;
            }
        };
        if keep_stdin && let Some(stdin) = ssh.stdin.take() {
            // SAFETY: `stdin` is a valid pipe file descriptor owned by us.
            unsafe {
                let flags = libc::fcntl(stdin.as_raw_fd(), libc::F_GETFL);
                if flags >= 0 {
                    libc::fcntl(stdin.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
                }
            }
            self.stdin = Some(stdin);
        }
        starter.last_epoch += 1;
        self.epoch = starter.last_epoch;
        (self.state, self.ssh, self.waiting) = (state, Some(ssh.id()), Some(Instant::now()));
        let (name, epoch, events) = (name.to_owned(), self.epoch, starter.events.clone());
        thread::spawn(move || {
            let tell = |news| _ = events.send(Event::Fleet(FleetEvent { name: name.clone(), epoch, news }));
            tell(work(ssh, &tell));
        });
    }

    /// Opens the stream of a server that the menu bar or a visible surface reads, and tests any other.
    fn connect(&mut self, name: &str, starter: &mut Starter) {
        self.update = None;
        let (home, target) = (starter.home.clone(), name.to_owned());
        if self.watched {
            let interval = starter.interval_secs.to_string();
            let history = !self.plain_only;
            let ssh = if history {
                let mut args = vec!["--history".to_owned(), "--interval".to_owned(), interval];
                if let Some((since, id)) = self.remote.resume_args() {
                    args.extend(["--since".to_owned(), since.to_string(), "--history-id".to_owned(), id.to_owned()]);
                }
                let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                ssh::stream_history(&home, name, &refs)
            } else {
                ssh::stream(&home, name, &["--interval", &interval])
            };
            self.start(name, starter, ServerState::Connecting, ssh, history, move |ssh, tell| {
                let end = ssh::follow_messages::<RemoteMessage>(&target, ssh, false, history, |item| match item {
                    FollowItem::Hello(hello) => tell(News::Message(RemoteMessage::Hello(hello))),
                    FollowItem::Message(msg) => tell(News::Message(msg)),
                });
                match end {
                    FollowEnd::UnsupportedHistory => News::UnsupportedHistory,
                    FollowEnd::Untrusted => {
                        tell(News::Untrusted);
                        News::Ended(ssh::scan_host_key(&home, &target))
                    }
                    FollowEnd::Trouble(trouble) => News::Ended(trouble),
                }
            });
        } else {
            let ssh = ssh::stream(&home, name, &["--once"]);
            self.start(name, starter, ServerState::Connecting, ssh, false, move |ssh, _| {
                match ssh::probe(&home, &target, ssh) {
                    Ok((hello, sample)) => News::Tested(hello, sample),
                    Err(trouble) => News::Ended(trouble),
                }
            });
        }
    }

    fn retry_later(&mut self, now: Instant) {
        if self.watched {
            self.retry_at = Some(now + Duration::from_secs((1 << self.retries.min(5)).min(LONGEST_BACKOFF)));
            self.retries += 1;
        }
    }

    fn mark_online(&mut self) {
        self.read_at = Some(Instant::now());
        self.last_reading = Some(SystemTime::now());
        self.state = ServerState::Online;
    }

    fn snapshot(&self) -> ServerSnapshot {
        ServerSnapshot {
            state: self.state.clone(),
            frame: (self.state == ServerState::Online).then(|| self.remote.frame()).flatten(),
            last_reading: self.last_reading,
            power_step: self.power_step.clone(),
            note: self.note.clone().or_else(|| self.update.as_ref().map(|(_, note)| note.clone())),
            update: self.update.as_ref().map(|(system, _)| system.clone()),
            interval_secs: self.remote.interval_secs,
            saves_history: self.remote.saves_history,
            history_hours: self.remote.history_hours,
            os: self.remote.os.clone(),
            legacy: self.plain_only,
        }
    }
}

pub struct Fleet {
    servers: BTreeMap<String, Server>,
    /// Servers currently on show in a visible window or popover.
    viewed: HashSet<String>,
    /// Server whose Network page is open, and the chosen period.
    connections_target: Option<(String, Period)>,
    suggestions: Vec<String>,
    starter: Starter,
    /// The `spo2` that comes with the app.
    helper: Option<PathBuf>,
    networks: BTreeSet<(CString, IpAddr)>,
    asleep: bool,
    /// Whether there is anything new since [`Fleet::news`].
    changed: bool,
}

impl Fleet {
    pub fn new(home: PathBuf, helper: Option<PathBuf>, events: Sender<Event>, config: &Config) -> Self {
        let mut fleet = Self {
            servers: BTreeMap::new(),
            viewed: HashSet::new(),
            connections_target: None,
            suggestions: Vec::new(),
            starter: Starter { home, events, interval_secs: config.interval_secs, last_epoch: 0 },
            helper,
            networks: networks(),
            asleep: false,
            changed: true,
        };
        fleet.reconcile(config);
        fleet
    }

    /// The servers as they are now, if anything changed since this was last asked.
    pub fn news(&mut self) -> Option<Arc<FleetSnapshot>> {
        mem::take(&mut self.changed).then(|| {
            let servers = self.servers.iter().map(|(name, server)| (name.clone(), server.snapshot())).collect();
            Arc::new(FleetSnapshot { servers, suggestions: self.suggestions.clone() })
        })
    }

    pub fn refresh_suggestions(&mut self, config: &Config) {
        let mut names = ssh_config_names(&self.starter.home);
        names.retain(|name| config.server(name).is_none());
        self.changed |= names != self.suggestions;
        self.suggestions = names;
    }

    /// Updates which servers are currently viewed in a visible surface.
    pub fn set_viewed(&mut self, config: &Config, viewed: HashSet<String>) {
        if self.viewed != viewed {
            self.viewed = viewed;
            self.reconcile(config);
        }
    }

    /// Updates which server's Network page is open, requesting its connections when ready.
    pub fn set_connections(&mut self, target: Option<(String, Period)>) {
        if self.connections_target == target {
            return;
        }
        self.connections_target = target;
        if let Some((name, period)) = self.connections_target.clone() {
            self.request_connections(&name, period);
        }
    }

    fn request_connections(&mut self, name: &str, period: Period) {
        let Some(server) = self.servers.get_mut(name) else { return };
        if !server.greeted || server.stdin.is_none() {
            return;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let since = period.since(now, server.remote.history_hours);
        server.remote.mark_connections_asked(since);
        server.send_line(&remote::connections_line(since));
    }

    /// Connects to the servers that the menu bar or a visible surface reads now, and disconnects the others.
    pub fn reconcile(&mut self, config: &Config) {
        let new_interval = self.starter.interval_secs != config.interval_secs;
        self.starter.interval_secs = config.interval_secs;
        self.servers.retain(|name, server| {
            let stays = config.server(name).is_some();
            if !stays {
                server.disconnect();
                self.changed = true;
            }
            stays
        });
        let mut watched: HashSet<&str> = config.items.iter().filter_map(|i| i.server.as_deref()).collect();
        watched.extend(self.viewed.iter().map(String::as_str));
        for name in config.servers.iter().map(|s| &s.name) {
            self.changed |= !self.servers.contains_key(name);
            let server = self.servers.entry(name.clone()).or_default();
            let was_watched = mem::replace(&mut server.watched, watched.contains(&**name));
            server.viewed = self.viewed.contains(&**name);
            if server.recovery() != Recovery::Auto {
                continue;
            }
            if was_watched && !server.watched {
                server.disconnect();
                server.state = ServerState::Idle;
            } else if server.watched && !self.asleep && (!was_watched || new_interval && server.ssh.is_some()) {
                server.connect(name, &mut self.starter);
            } else {
                server.sync_watch();
                continue;
            }
            self.changed = true;
        }
        self.refresh_suggestions(config);
    }

    /// Tests the server, or connects to it again if the menu bar reads it.
    pub fn connect(&mut self, name: &str) {
        let Some(server) = self.servers.get_mut(name) else { return };
        (server.note, server.retries, server.plain_only) = (None, 0, false);
        server.connect(name, &mut self.starter);
        self.changed = true;
    }

    pub fn trust(&mut self, name: &str) {
        let Some(server) = self.servers.get_mut(name) else { return };
        let ServerState::Down(Trouble::Untrusted(key)) = &server.state else { return };
        if let Err(e) = key.trust() {
            server.note = Some(format!("Can't save known_hosts: {e}"));
            self.changed = true;
        } else {
            self.connect(name);
        }
    }

    pub fn install(&mut self, name: &str, enable_history: bool) {
        let Some(server) = self.servers.get_mut(name) else { return };
        let Some(system) = server.state.install_target(server.update.as_ref().map(|(system, _)| system)) else { return };
        let enable_history = enable_history && system.is_linux();
        let data = self.starter.home.join("Library/Application Support/SpO2");
        let binary = ssh::binary_for(system, self.helper.clone(), &data);
        server.note = None;
        self.changed = true;
        let binary = match binary {
            Ok(binary) => binary,
            Err(why) => {
                server.note = Some(why);
                return;
            }
        };
        let mut script = ssh::install_script(binary.len());
        if enable_history {
            // In the same connection, so that one process is all there is to stop.
            script = format!("{script} && {{ {}; }}", ssh::spo2_script("", &["history", "on"]));
        }
        let mut ssh = ssh::remote(&self.starter.home, name, &script);
        ssh.stdin(Stdio::piped());
        server.start(name, &mut self.starter, ServerState::Installing, ssh, false, move |ssh, _| {
            News::Installed(finish_install(ssh, &binary))
        });
    }

    pub fn on_sleep(&mut self) {
        self.asleep = true;
        for server in self.servers.values_mut() {
            // An install may go on after a short sleep. A longer one ends its connection.
            if matches!(server.state, ServerState::Connecting | ServerState::Online) {
                server.disconnect();
                server.state = if server.watched { offline("Asleep") } else { ServerState::Idle };
                self.changed = true;
            }
        }
    }

    pub fn on_wake(&mut self) {
        self.asleep = false;
        for server in self.servers.values_mut() {
            server.plain_only = false;
        }
        self.forget_unwatched_logins();
        self.reconnect(|server| server.recovery() != Recovery::Blocked);
    }

    pub fn on_unlock(&mut self) {
        if !self.asleep {
            self.forget_unwatched_logins();
            for server in self.servers.values_mut().filter(|s| s.state == ServerState::Connecting) {
                server.unlocked = true;
            }
            self.reconnect(|server| server.recovery() == Recovery::LoginPaused);
        }
    }

    /// Lets a server that nothing shows now connect once something does.
    fn forget_unwatched_logins(&mut self) {
        for server in self.servers.values_mut().filter(|s| !s.watched && s.recovery() == Recovery::LoginPaused) {
            server.state = ServerState::Idle;
            self.changed = true;
        }
    }

    pub fn on_clock_jump(&mut self) {
        if !self.asleep {
            self.on_sleep();
            self.on_wake();
        }
    }

    fn on_network_change(&mut self, up: bool) {
        if up {
            return self.reconnect(|server| server.recovery() == Recovery::Auto && server.ssh.is_none());
        }
        for server in self.servers.values_mut().filter(|s| s.watched && s.recovery() == Recovery::Auto) {
            server.disconnect();
            server.state = offline("Network offline");
            self.changed = true;
        }
    }

    fn reconnect(&mut self, which: fn(&Server) -> bool) {
        for (name, server) in &mut self.servers {
            if server.watched && which(server) {
                server.retries = 0;
                server.connect(name, &mut self.starter);
                self.changed = true;
            }
        }
    }

    /// Gives up on servers that don't answer, and tries again those that were lost.
    pub fn tick(&mut self, now: Instant) {
        if self.asleep {
            return;
        }
        let passed = |since: Option<Instant>, limit| since.is_some_and(|at| now >= at + limit);
        for (name, server) in &mut self.servers {
            let installing = server.state == ServerState::Installing;
            let stale = Duration::from_secs(u64::from(server.remote.interval_secs * 3).max(10));
            if passed(server.waiting, if installing { INSTALL_LIMIT } else { LOGIN_LIMIT }) {
                if installing {
                    server.disconnect();
                    server.state = offline("Installing spo2 timed out");
                } else {
                    server.pause_login(Trouble::LoginTimedOut);
                }
            } else if server.state == ServerState::Online && passed(server.read_at, stale) {
                server.disconnect();
                // A test reads once and leaves no connection to renew it.
                server.state = if server.watched { offline("Connection stalled") } else { ServerState::Idle };
                server.retry_later(now);
            } else if passed(server.retry_at, Duration::ZERO) {
                server.connect(name, &mut self.starter);
            } else {
                continue;
            }
            self.changed = true;
        }
        if self.servers.values().any(|s| s.watched) {
            let networks = networks();
            if networks != self.networks {
                self.on_network_change(!networks.is_empty());
                self.networks = networks;
            }
        }
    }

    pub fn handle(&mut self, FleetEvent { name, epoch, news }: FleetEvent) {
        let Some(server) = self.servers.get_mut(&name).filter(|s| s.epoch == epoch) else { return };
        self.changed = true;
        server.waiting = None;
        // Anything but a message comes after `ssh` ended.
        let lost = !matches!(news, News::Message(_)) && server.ssh.take().is_some();
        if lost {
            server.stdin = None;
            (server.greeted, server.sent_watch) = (false, false);
            server.remote.on_disconnect();
        }
        let greeting = |server: &mut Server, hello: Hello| {
            if hello.is_outdated() {
                let note = format!("spo2 {} on {name} is older than this app.", hello.version);
                server.update = Some((hello.system, note));
            } else if server.plain_only {
                let note = format!("spo2 on {name} needs an update for history and processes.");
                server.update = Some((hello.system, note));
            }
            server.power_step = hello.power_step;
        };
        let mut refresh_connections = false;
        match news {
            News::Message(msg) => match server.remote.apply(msg) {
                Applied::Hello(hello) => {
                    server.retries = 0;
                    server.greeted = true;
                    greeting(server, hello);
                    server.sync_watch();
                    refresh_connections = true;
                }
                Applied::Sample => server.mark_online(),
                Applied::Minute => refresh_connections = true,
                Applied::Updated => {}
                Applied::Ignored => self.changed = false,
            },
            News::UnsupportedHistory => {
                server.plain_only = true;
                server.retries = 0;
                server.connect(&name, &mut self.starter);
            }
            News::Untrusted => server.state = offline("Checking server fingerprint…"),
            News::Ended(trouble @ Trouble::AuthFailed(_)) => server.pause_login(trouble),
            News::Ended(trouble) => {
                // Fetching a key again finds no more than it did.
                if lost && matches!(trouble, Trouble::Unreachable(_)) {
                    server.retry_later(Instant::now());
                }
                server.state = ServerState::Down(trouble);
            }
            News::Tested(hello, sample) => {
                server.remote.apply(RemoteMessage::Hello(hello.clone()));
                greeting(server, hello);
                match sample {
                    Some(sample) => {
                        server.remote.apply(RemoteMessage::Sample(sample));
                        server.mark_online();
                    }
                    None => server.state = offline("No reading received"),
                }
            }
            News::Installed(Err(why)) if server.update.is_none() => server.state = offline(why),
            News::Installed(result) => {
                let (note, step) = result.unwrap_or_else(|why| (format!("Update failed: {why}"), None));
                server.note = Some(note);
                server.power_step = step.or(server.power_step.take());
                server.plain_only = false;
                server.connect(&name, &mut self.starter);
            }
        }
        if refresh_connections
            && let Some((target, period)) = self.connections_target.clone()
            && target == name
        {
            self.request_connections(&name, period);
        }
    }

    pub fn shutdown(&mut self) { self.servers.values_mut().for_each(Server::disconnect); }
}

fn finish_install(mut ssh: Child, binary: &[u8]) -> Result<(String, Option<String>), String> {
    // When this fails, what `ssh` says tells why.
    ssh.stdin.take().expect("piped").write_all(binary).ok();
    let out = ssh.wait_with_output().map_err(|e| format!("install failed: {e}"))?;
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    // The new `spo2` says its version once in place. What follows is from turning history on.
    let mut lines = stdout.lines().map(str::trim).skip_while(|l| !l.starts_with("spo2 "));
    let version = lines.next().ok_or_else(|| ssh::short_reason(&stderr, "remote install failed"))?;
    let mut said = format!("Installed {version}.");
    if !out.status.success() {
        said = format!("{said} History setup failed: {}", ssh::short_reason(&stderr, "systemctl failed"));
    } else if let Some(first) = lines.find(|l| !l.is_empty()) {
        said = format!("{said} {first}");
    }
    let is_power_step = |l: &&str| l.contains("sudo ") && (l.contains("70-spo2.rules") || l.contains("udevadm"));
    let power_step: Vec<&str> = stdout.lines().map(str::trim).filter(is_power_step).collect();
    Ok((said, (!power_step.is_empty()).then(|| power_step.join("\n"))))
}

/// The addresses this Mac has, which change when it moves between networks. A link-local one is no network.
fn networks() -> BTreeSet<(CString, IpAddr)> {
    let mut found = BTreeSet::new();
    let mut first = null_mut();
    // SAFETY: what `getifaddrs` lists lasts until `freeifaddrs`, and the family of an address tells its type.
    unsafe {
        if libc::getifaddrs(&mut first) != 0 {
            return found;
        }
        let mut next = first;
        while let Some(interface) = next.as_ref() {
            next = interface.ifa_next;
            let (address, flags) = (interface.ifa_addr, interface.ifa_flags as i32);
            let in_use = libc::IFF_UP | libc::IFF_RUNNING;
            if address.is_null() || flags & (in_use | libc::IFF_LOOPBACK) != in_use {
                continue;
            }
            let ip = match i32::from((*address).sa_family) {
                libc::AF_INET => {
                    IpAddr::from(address.cast::<libc::sockaddr_in>().read_unaligned().sin_addr.s_addr.to_ne_bytes())
                }
                libc::AF_INET6 => IpAddr::from(address.cast::<libc::sockaddr_in6>().read_unaligned().sin6_addr.s6_addr),
                _ => continue,
            };
            let is_local = match ip {
                IpAddr::V4(ip) => ip.is_link_local(),
                IpAddr::V6(ip) => ip.is_unicast_link_local(),
            };
            if !is_local {
                found.insert((CStr::from_ptr(interface.ifa_name).to_owned(), ip));
            }
        }
        libc::freeifaddrs(first);
    }
    found
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::mpsc::channel;

    use super::*;
    use crate::config::{Look, Metric};
    use crate::server_list::ServerEntry;
    use crate::ssh::System;

    /// A name that never resolves.
    const BOX: &str = "box.invalid";

    fn add_item(config: &mut Config) { config.items.push(Item::new(Metric::Cpu, Look::Value, Some(BOX.into()))); }

    fn one_server(watched: bool) -> (Fleet, Config) {
        let mut config = Config { servers: vec![ServerEntry::new(BOX)], ..Config::default() };
        if watched {
            add_item(&mut config);
        }
        (Fleet::new(std::env::temp_dir(), None, channel().0, &config), config)
    }

    fn state(fleet: &Fleet) -> &ServerState { &fleet.servers[BOX].state }

    fn is_live(fleet: &Fleet) -> bool { fleet.servers[BOX].snapshot().frame.is_some() }

    fn hear(fleet: &mut Fleet, epoch: u64, news: News) { fleet.handle(FleetEvent { name: BOX.into(), epoch, news }); }

    /// Has the connection that is open now say something.
    fn answer(fleet: &mut Fleet, news: News) { hear(fleet, fleet.servers[BOX].epoch, news); }

    /// Clicks Test, and has the server answer with one reading.
    fn test_answers(fleet: &mut Fleet) {
        fleet.connect(BOX);
        let hello = serde_json::from_str(r#"{"protocol":1}"#).unwrap();
        answer(fleet, News::Tested(hello, Some(Box::default())));
        assert!(is_live(fleet));
    }

    /// What is heard from a connection that was stopped from here.
    fn closed() -> News { News::Ended(Trouble::Unreachable("Disconnected".into())) }

    #[test]
    fn a_compatible_old_server_still_offers_an_update() {
        let (mut fleet, _) = one_server(false);
        let reading = || {
            let hello = serde_json::from_str(r#"{"protocol":1,"version":"0.0.1"}"#).unwrap();
            News::Tested(hello, Some(Box::default()))
        };
        answer(&mut fleet, reading());
        fleet.tick(Instant::now() + Duration::from_secs(11));
        let live = fleet.servers[BOX].snapshot();
        assert_eq!(live.state, ServerState::Idle);
        assert!(live.state.install_target(live.update.as_ref()).is_some());
        assert!(live.note.is_some());

        answer(&mut fleet, News::Installed(Err("permission denied".into())));
        assert_eq!(state(&fleet), &ServerState::Connecting);
        answer(&mut fleet, reading());
        assert!(is_live(&fleet));
        assert_eq!(fleet.servers[BOX].note.as_deref(), Some("Update failed: permission denied"));
    }

    #[test]
    fn reconnecting_after_an_external_update_clears_the_version_notice() {
        let (mut fleet, _) = one_server(true);
        let old = serde_json::from_str(r#"{"protocol":1,"version":"0.0.1"}"#).unwrap();
        answer(&mut fleet, News::Message(RemoteMessage::Hello(old)));
        assert!(fleet.servers[BOX].snapshot().note.is_some());
        fleet.on_sleep();
        fleet.on_wake();
        let current = serde_json::from_str(r#"{"protocol":1}"#).unwrap();
        answer(&mut fleet, News::Message(RemoteMessage::Hello(current)));
        assert!(fleet.servers[BOX].snapshot().note.is_none());
    }

    #[test]
    fn the_automatic_test_keeps_history_setup_errors() {
        let (mut fleet, _) = one_server(false);
        let message = "History setup failed";
        answer(&mut fleet, News::Installed(Ok((message.into(), None))));
        let hello = serde_json::from_str(r#"{"protocol":1}"#).unwrap();
        answer(&mut fleet, News::Tested(hello, Some(Box::default())));
        assert_eq!(fleet.servers[BOX].snapshot().note.as_deref(), Some(message));
    }

    #[test]
    fn a_refused_login_retries_once_on_wake_and_unlock_not_on_timer() {
        let (mut fleet, _) = one_server(true);
        let refused = Trouble::AuthFailed("Permission denied (publickey).".into());
        answer(&mut fleet, News::Ended(refused.clone()));
        fleet.on_network_change(false);
        fleet.on_network_change(true);
        fleet.tick(Instant::now() + LOGIN_LIMIT + Duration::from_secs(LONGEST_BACKOFF));
        assert_eq!(state(&fleet), &ServerState::Down(refused.clone()));

        fleet.on_wake();
        assert_eq!(state(&fleet), &ServerState::Connecting);
        answer(&mut fleet, News::Ended(refused.clone()));
        fleet.tick(Instant::now() + LOGIN_LIMIT + Duration::from_secs(LONGEST_BACKOFF));
        assert_eq!(state(&fleet), &ServerState::Down(refused.clone()));

        fleet.on_unlock();
        assert_eq!(state(&fleet), &ServerState::Connecting);
        answer(&mut fleet, News::Ended(refused.clone()));
        fleet.tick(Instant::now() + LOGIN_LIMIT + Duration::from_secs(LONGEST_BACKOFF));
        assert_eq!(state(&fleet), &ServerState::Down(refused));
    }

    #[test]
    fn sleep_and_network_drop_immediately_clear_live_samples() {
        let drops: [fn(&mut Fleet); 2] = [Fleet::on_sleep, |fleet| fleet.on_network_change(false)];
        for drop in drops {
            let (mut fleet, _) = one_server(true);
            answer(&mut fleet, News::Message(RemoteMessage::Sample(Box::default())));
            assert!(is_live(&fleet));
            drop(&mut fleet);
            assert!(!is_live(&fleet) && matches!(state(&fleet), ServerState::Down(_)));
        }
    }

    #[test]
    fn a_tested_server_connects_once_an_item_reads_from_it() {
        let (mut fleet, mut config) = one_server(false);
        test_answers(&mut fleet);
        add_item(&mut config);
        fleet.reconcile(&config);
        assert_eq!(state(&fleet), &ServerState::Connecting);
        assert!(!is_live(&fleet));
    }

    #[test]
    fn a_tested_servers_reading_does_not_stay_on_as_live() {
        let (mut fleet, _) = one_server(false);
        test_answers(&mut fleet);
        fleet.tick(Instant::now() + Duration::from_secs(5));
        assert!(is_live(&fleet));
        fleet.tick(Instant::now() + Duration::from_secs(11));
        assert_eq!(state(&fleet), &ServerState::Idle);
    }

    #[test]
    fn a_timed_out_login_retries_once_on_wake_and_unlock_not_on_timer() {
        for watched in [true, false] {
            let (mut fleet, _) = one_server(watched);
            if !watched {
                fleet.connect(BOX);
            }
            let epoch = fleet.servers[BOX].epoch;
            fleet.tick(Instant::now() + LOGIN_LIMIT);
            hear(&mut fleet, epoch, closed());
            fleet.on_network_change(true);
            fleet.tick(Instant::now() + LOGIN_LIMIT + Duration::from_secs(LONGEST_BACKOFF));
            assert_eq!(state(&fleet), &ServerState::Down(Trouble::LoginTimedOut), "watched: {watched}");

            fleet.on_wake();
            if watched {
                assert_eq!(state(&fleet), &ServerState::Connecting);
                let wake_epoch = fleet.servers[BOX].epoch;
                fleet.tick(Instant::now() + LOGIN_LIMIT);
                hear(&mut fleet, wake_epoch, closed());
                fleet.tick(Instant::now() + LOGIN_LIMIT + Duration::from_secs(LONGEST_BACKOFF));
                assert_eq!(state(&fleet), &ServerState::Down(Trouble::LoginTimedOut));

                fleet.on_unlock();
                assert_eq!(state(&fleet), &ServerState::Connecting);
                let unlock_epoch = fleet.servers[BOX].epoch;
                fleet.tick(Instant::now() + LOGIN_LIMIT);
                hear(&mut fleet, unlock_epoch, closed());
                fleet.tick(Instant::now() + LOGIN_LIMIT + Duration::from_secs(LONGEST_BACKOFF));
                assert_eq!(state(&fleet), &ServerState::Down(Trouble::LoginTimedOut));
            } else {
                assert_eq!(state(&fleet), &ServerState::Idle);
            }

            fleet.connect(BOX);
            assert_eq!(state(&fleet), &ServerState::Connecting);
        }
    }

    #[test]
    fn a_login_that_the_screen_was_unlocked_during_gets_one_more_try() {
        for refused in [true, false] {
            let (mut fleet, _) = one_server(true);
            fleet.on_sleep();
            fleet.on_wake();
            fleet.on_unlock();
            let fail = |fleet: &mut Fleet| {
                if refused {
                    answer(fleet, News::Ended(Trouble::AuthFailed("agent refused operation".into())));
                } else {
                    fleet.tick(Instant::now() + LOGIN_LIMIT);
                }
                assert!(matches!(state(fleet), ServerState::Down(_)));
                fleet.tick(Instant::now() + Duration::from_secs(1));
            };
            fail(&mut fleet);
            assert_eq!(state(&fleet), &ServerState::Connecting, "refused: {refused}");
            fail(&mut fleet);
            assert!(matches!(state(&fleet), ServerState::Down(_)), "refused: {refused}");
        }
    }

    #[test]
    fn a_paused_server_connects_when_shown_again_after_wake() {
        let (mut fleet, config) = one_server(false);
        let show = |on: bool| if on { HashSet::from([BOX.to_owned()]) } else { HashSet::new() };
        fleet.set_viewed(&config, show(true));
        fleet.tick(Instant::now() + LOGIN_LIMIT);
        fleet.set_viewed(&config, show(false));
        assert_eq!(state(&fleet), &ServerState::Down(Trouble::LoginTimedOut));
        fleet.on_sleep();
        fleet.on_wake();
        assert_eq!(state(&fleet), &ServerState::Idle);
        fleet.set_viewed(&config, show(true));
        assert_eq!(state(&fleet), &ServerState::Connecting);
    }

    #[test]
    fn host_key_and_setup_trouble_stay_blocked_on_wake_and_unlock() {
        let host_key = ssh::HostKey {
            fingerprint: "SHA256:test".into(),
            lines: vec![],
            known_hosts: PathBuf::from("/tmp/known_hosts"),
        };
        let system = System { os: "Linux".into(), arch: "x86_64".into() };
        let blocked = [
            Trouble::Untrusted(host_key),
            Trouble::HostKeyChanged("host key changed".into()),
            Trouble::MissingSpo2(system.clone()),
            Trouble::VersionMismatch { system, update_remote: true, reason: "old spo2".into() },
        ];
        for trouble in blocked {
            let (mut fleet, _) = one_server(true);
            answer(&mut fleet, News::Ended(trouble.clone()));
            fleet.on_sleep();
            fleet.on_wake();
            fleet.on_unlock();
            fleet.on_network_change(true);
            fleet.tick(Instant::now() + LOGIN_LIMIT);
            assert_eq!(state(&fleet), &ServerState::Down(trouble));
        }
    }

    #[test]
    fn unlock_leaves_live_and_connecting_streams_alone() {
        let (mut fleet, _) = one_server(true);
        let connecting_epoch = fleet.servers[BOX].epoch;
        fleet.on_unlock();
        assert_eq!(state(&fleet), &ServerState::Connecting);
        assert_eq!(fleet.servers[BOX].epoch, connecting_epoch);

        answer(&mut fleet, News::Message(RemoteMessage::Sample(Box::default())));
        assert!(is_live(&fleet));
        let live_epoch = fleet.servers[BOX].epoch;
        fleet.on_unlock();
        assert!(is_live(&fleet));
        assert_eq!(fleet.servers[BOX].epoch, live_epoch);

        let (mut fleet, _) = one_server(true);
        fleet.tick(Instant::now() + LOGIN_LIMIT);
        assert_eq!(state(&fleet), &ServerState::Down(Trouble::LoginTimedOut));
        fleet.on_sleep();
        fleet.on_unlock();
        assert_eq!(state(&fleet), &ServerState::Down(Trouble::LoginTimedOut));
    }

    #[test]
    fn clock_jump_reconnects_only_without_a_sleep_notification() {
        let (mut fleet, _) = one_server(true);
        answer(&mut fleet, News::Message(RemoteMessage::Sample(Box::default())));
        fleet.on_sleep();
        assert_eq!(state(&fleet), &offline("Asleep"));
        fleet.on_clock_jump();
        assert_eq!(state(&fleet), &offline("Asleep"));
        assert_eq!(fleet.servers[BOX].epoch, 0);
        fleet.on_wake();
        assert_eq!(state(&fleet), &ServerState::Connecting);

        let (mut fleet, _) = one_server(true);
        answer(&mut fleet, News::Message(RemoteMessage::Sample(Box::default())));
        let live_epoch = fleet.servers[BOX].epoch;
        fleet.on_clock_jump();
        assert_eq!(state(&fleet), &ServerState::Connecting);
        assert!(!is_live(&fleet));
        assert!(fleet.servers[BOX].epoch > live_epoch);

        let (mut fleet, _) = one_server(true);
        fleet.tick(Instant::now() + LOGIN_LIMIT);
        assert_eq!(state(&fleet), &ServerState::Down(Trouble::LoginTimedOut));
        fleet.on_clock_jump();
        assert_eq!(state(&fleet), &ServerState::Connecting);
    }

    #[test]
    fn stopping_a_connection_does_not_look_like_losing_it() {
        let (mut fleet, mut config) = one_server(true);
        let epoch = fleet.servers[BOX].epoch;
        config.items.retain(|i| i.server.is_none());
        fleet.reconcile(&config);
        hear(&mut fleet, epoch, closed());
        assert_eq!(state(&fleet), &ServerState::Idle);
    }

    #[test]
    fn an_install_ends_its_ssh_when_it_takes_too_long_or_the_server_or_app_goes() {
        type Stop = fn(&mut Fleet);
        let ways: [(&str, Stop); 3] = [
            ("timeout", |fleet| {
                fleet.tick(Instant::now() + LOGIN_LIMIT);
                assert_eq!(state(fleet), &ServerState::Installing);
                fleet.tick(Instant::now() + INSTALL_LIMIT);
                assert_eq!(state(fleet), &offline("Installing spo2 timed out"));
            }),
            ("removal", |fleet| fleet.reconcile(&Config::default())),
            ("quit", Fleet::shutdown),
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
            let mut config = Config { servers: vec![ServerEntry::new(BOX)], ..Config::default() };
            let (tx, events) = channel();
            let mut fleet = Fleet::new(home.clone(), Some(binary), tx, &config);
            let missing = Trouble::MissingSpo2(System { os: "Darwin".into(), arch: "arm64".into() });
            fleet.servers.get_mut(BOX).unwrap().state = ServerState::Down(missing);
            fleet.install(BOX, false);
            let began = Instant::now();
            let ssh: i32 = loop {
                if let Ok(pid) = fs::read_to_string(&pid_file).unwrap_or_default().trim().parse() {
                    break pid;
                }
                assert!(began.elapsed() < Duration::from_secs(5), "{way}: ssh never started");
                thread::sleep(Duration::from_millis(20));
            };
            // An interval change restarts streams, and sleep ends them. Neither is about an install.
            add_item(&mut config);
            fleet.reconcile(&config);
            config.interval_secs += 1;
            fleet.reconcile(&config);
            fleet.on_sleep();
            fleet.on_wake();
            assert_eq!(state(&fleet), &ServerState::Installing);

            stop(&mut fleet);
            // The install reports back only once its ssh is gone, sooner than ssh gives up by itself.
            assert!(events.recv_timeout(Duration::from_secs(3)).is_ok(), "{way}: ssh is still running");
            // SAFETY: signal 0 only checks that the process exists.
            assert_ne!(unsafe { libc::kill(ssh, 0) }, 0, "{way}");
            fs::remove_dir_all(&home).unwrap();
        }
    }

    #[test]
    fn a_viewed_server_streams_and_stops_when_unviewed() {
        let (mut fleet, config) = one_server(false);
        assert_eq!(state(&fleet), &ServerState::Idle);
        fleet.news();

        fleet.set_viewed(&config, HashSet::from([BOX.to_owned()]));
        assert_eq!(state(&fleet), &ServerState::Connecting);
        assert!(fleet.news().is_some());

        answer(&mut fleet, News::Message(RemoteMessage::Sample(Box::default())));
        assert!(is_live(&fleet));
        assert!(fleet.servers[BOX].snapshot().last_reading.is_some());

        fleet.set_viewed(&config, HashSet::new());
        assert_eq!(state(&fleet), &ServerState::Idle);
        assert!(!is_live(&fleet));
        assert!(fleet.servers[BOX].snapshot().last_reading.is_some());
    }

    #[test]
    fn viewing_a_menu_bar_server_leaves_its_stream_untouched() {
        let (mut fleet, config) = one_server(true);
        answer(&mut fleet, News::Message(RemoteMessage::Sample(Box::default())));
        assert!(is_live(&fleet));
        let epoch = fleet.servers[BOX].epoch;
        fleet.news();

        fleet.set_viewed(&config, HashSet::from([BOX.to_owned()]));
        assert_eq!(fleet.servers[BOX].epoch, epoch);
        assert!(is_live(&fleet));
        assert!(fleet.news().is_none());

        fleet.set_viewed(&config, HashSet::new());
        assert_eq!(fleet.servers[BOX].epoch, epoch);
        assert!(is_live(&fleet));
        assert!(fleet.news().is_none());
    }

    #[test]
    fn staleness_limit_uses_servers_own_interval_secs() {
        let (mut fleet, _) = one_server(true);
        let hello = serde_json::from_str(r#"{"protocol":1,"interval_secs":10,"history":true,"history_hours":24,"history_id":"id1"}"#).unwrap();
        answer(&mut fleet, News::Message(RemoteMessage::Hello(hello)));
        answer(&mut fleet, News::Message(RemoteMessage::Sample(Box::default())));
        assert_eq!(fleet.servers[BOX].snapshot().interval_secs, 10);

        // Local config interval is 2s (stale at 10s), but the server's 10s interval allows 30s.
        fleet.tick(Instant::now() + Duration::from_secs(15));
        assert!(is_live(&fleet));
        fleet.tick(Instant::now() + Duration::from_secs(31));
        assert_eq!(state(&fleet), &offline("Connection stalled"));
    }

    #[test]
    fn older_server_rejecting_history_falls_back_to_plain_stream_and_offers_update() {
        let (mut fleet, _) = one_server(true);
        let first_epoch = fleet.servers[BOX].epoch;
        answer(&mut fleet, News::UnsupportedHistory);
        assert!(fleet.servers[BOX].plain_only);
        assert!(fleet.servers[BOX].epoch > first_epoch);
        assert_eq!(state(&fleet), &ServerState::Connecting);

        let mut hello: Hello = serde_json::from_str(r#"{"protocol":1}"#).unwrap();
        hello.system = System { os: "Linux".into(), arch: "x86_64".into() };
        answer(&mut fleet, News::Message(RemoteMessage::Hello(hello)));
        answer(&mut fleet, News::Message(RemoteMessage::Sample(Box::default())));
        let snap = fleet.servers[BOX].snapshot();
        assert!(snap.legacy);
        assert!(snap.frame.is_some());
        assert!(snap.update.is_some());
        assert!(snap.note.as_deref().is_some_and(|n| n.contains("update")));
    }

    #[test]
    fn real_ssh_fleet_resumes_history_sends_watch_only_when_viewed_and_falls_back_for_old_spo2() {
        let Some(fx) = crate::sshd::Sshd::start("app-fleet-hist", "/bin/sh") else { return };
        fx.trust(None);

        let args_log = fx.root.join("args.log");
        let stdin_log = fx.root.join("stdin.log");
        let phase_file = fx.root.join("phase");
        fs::write(&phase_file, "1").unwrap();
        let script = format!(
            r#"#!/bin/sh
echo "$*" >> "{args}"
phase=$(cat "{phase}")
if [ "$phase" = "old" ]; then
  case "$*" in
    *--history*) echo 'spo2: "--history" isn'\''t understood here. Try: spo2 help' >&2; exit 2 ;;
  esac
  echo '{{"type":"hello","protocol":1,"version":"0.2.0","os":"linux","arch":"x86_64"}}'
  echo '{{"type":"sample","cpu_usage":15.0}}'
  sleep 10
  exit 0
fi
if [ "$phase" = "1" ]; then
  echo '{{"type":"hello","protocol":1,"version":"0.2.2","os":"linux","arch":"x86_64","interval_secs":3,"history":true,"history_hours":48,"history_id":"hid-1"}}'
  echo '{{"type":"minutes","minutes":[{{"at":1800000000,"cpu":10.0}},{{"at":1800000060,"cpu":20.0}}]}}'
  echo '{{"type":"record","incidents":[{{"trouble":"cpu","began":1800000060,"secs":12.0,"peak":91.0,"culprit":"cc","ongoing":false}}],"runs":[],"run":null}}'
  echo '{{"type":"sample","cpu_usage":25.0}}'
elif [ "$phase" = "2" ]; then
  echo '{{"type":"hello","protocol":1,"version":"0.2.2","os":"linux","arch":"x86_64","interval_secs":3,"history":true,"history_hours":48,"history_id":"hid-1"}}'
  echo '{{"type":"minutes","since":1800000120,"minutes":[{{"at":1800000120,"cpu":30.0}}]}}'
  echo '{{"type":"record","incidents":[],"runs":[],"run":null}}'
  echo '{{"type":"sample","cpu_usage":35.0}}'
else
  echo '{{"type":"hello","protocol":1,"version":"0.2.2","os":"linux","arch":"x86_64","interval_secs":3,"history":true,"history_hours":48,"history_id":"hid-2"}}'
  echo '{{"type":"minutes","minutes":[{{"at":1800000180,"cpu":40.0}}]}}'
  echo '{{"type":"record","incidents":[],"runs":[],"run":null}}'
  echo '{{"type":"sample","cpu_usage":45.0}}'
fi
while IFS= read -r line; do
  echo "$line" >> "{stdin}"
  case "$line" in
    *'"watch","on":true'*) echo '{{"type":"sample","cpu_usage":26.0,"top_cpu":[{{"pid":9,"cpu":50.0,"memory":1024,"name":"rustc"}}]}}' ;;
  esac
done
"#,
            args = args_log.display(),
            stdin = stdin_log.display(),
            phase = phase_file.display(),
        );
        crate::sshd::write(&fx.remote.join(".local/bin/spo2"), &script, 0o755);

        let mut config = Config { servers: vec![ServerEntry::new("box")], ..Config::default() };
        config.items.push(Item::new(Metric::Cpu, Look::Value, Some("box".into())));
        let (tx, rx) = channel();
        let mut fleet = Fleet::new(fx.client.clone(), None, tx, &config);

        let wait_until = |fleet: &mut Fleet, check: &dyn Fn(&Fleet) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !check(fleet) {
                assert!(Instant::now() < deadline, "timed out waiting for fleet state");
                if let Ok(Event::Fleet(ev)) = rx.recv_timeout(Duration::from_millis(50)) {
                    fleet.handle(ev);
                }
            }
        };

        // 1. Menu-bar-only connect: receives saved history + record, sends NO `watch`.
        wait_until(&mut fleet, &|f| f.servers["box"].snapshot().frame.is_some());
        let snap1 = fleet.servers["box"].snapshot();
        assert_eq!((snap1.interval_secs, snap1.saves_history, snap1.history_hours), (3, Some(true), 48));
        let frame1 = snap1.frame.as_ref().unwrap();
        assert_eq!(frame1.day.len(), 2);
        assert_eq!(frame1.record.incidents.len(), 1);
        assert!(frame1.now().top_cpu().is_empty());
        assert!(fs::read_to_string(&stdin_log).unwrap_or_default().is_empty());

        // 2. Viewing the server sends `watch: true` and brings back processes without restarting.
        let epoch1 = fleet.servers["box"].epoch;
        fleet.set_viewed(&config, HashSet::from(["box".to_owned()]));
        assert_eq!(fleet.servers["box"].epoch, epoch1);
        wait_until(&mut fleet, &|f| {
            f.servers["box"].snapshot().frame.as_ref().is_some_and(|fr| !fr.now().top_cpu().is_empty())
        });
        // Stopping view sends `watch: false`.
        fleet.set_viewed(&config, HashSet::new());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !fs::read_to_string(&stdin_log).unwrap_or_default().contains(r#""watch","on":false"#) {
            assert!(Instant::now() < deadline, "watch:false never reached server");
            thread::sleep(Duration::from_millis(25));
        }

        // 3. Sleep clears live samples while keeping minutes; wake resumes with --since & --history-id.
        fleet.on_sleep();
        assert!(fleet.servers["box"].snapshot().frame.is_none());
        fs::write(&phase_file, "2").unwrap();
        fleet.on_wake();
        wait_until(&mut fleet, &|f| f.servers["box"].snapshot().frame.is_some());
        let ats: Vec<u64> = fleet.servers["box"].snapshot().frame.unwrap().day.iter().map(|m| m.at).collect();
        assert_eq!(ats, [1_800_000_000, 1_800_000_060, 1_800_000_120]);
        let args = fs::read_to_string(&args_log).unwrap();
        assert!(args.contains("--since 1800000120 --history-id hid-1"), "args: {args}");

        // 4. Server restarts with new history_id: full minutes replaces local minutes.
        fleet.on_sleep();
        fs::write(&phase_file, "3").unwrap();
        fleet.on_wake();
        wait_until(&mut fleet, &|f| f.servers["box"].snapshot().frame.is_some());
        let ats: Vec<u64> = fleet.servers["box"].snapshot().frame.unwrap().day.iter().map(|m| m.at).collect();
        assert_eq!(ats, [1_800_000_180]);

        // 5. Older spo2 rejecting --history falls back to plain stream and offers update.
        fleet.on_sleep();
        fs::write(&phase_file, "old").unwrap();
        fleet.on_wake();
        wait_until(&mut fleet, &|f| f.servers["box"].snapshot().frame.is_some());
        let old_snap = fleet.servers["box"].snapshot();
        assert!(old_snap.legacy);
        assert!(old_snap.update.is_some());
        assert_eq!(old_snap.frame.unwrap().now().cpu_usage, 15.0);

        fleet.shutdown();
        // Client never writes remote readings or history to disk.
        let client_data = fx.client.join("Library/Application Support/SpO2");
        assert!(!client_data.join("history.jsonl").exists());
        assert!(!client_data.join("events.json").exists());
        assert!(!client_data.join("connections.jsonl").exists());
    }
}
