//! The connections to added servers: a stream from each one the menu bar reads, and tests and installs.
//! What they read stays in memory and is never saved to disk.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::ffi::{CStr, CString};
use std::io::{ErrorKind, Write};
use std::mem;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::null_mut;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::access::{Access, Code, Said};
use crate::config::{Config, Item};
use crate::engine::Snapshot;
use crate::frame::{Frame, HISTORY, recent};
use crate::history::{Minute, keep_minute};
use crate::monitor::{Event, Message};
use crate::recorder::Record;
#[cfg(target_os = "ios")]
use crate::paired;
use crate::server_list::{Direct, ServerEntry, ssh_config_names};
use crate::ssh::{self, Hello, StreamLine, Trouble};

const LONGEST_BACKOFF: u64 = 30;
const LOGIN_LIMIT: Duration = Duration::from_secs(25);
/// Asks for the history too. A `spo2` that can't exits with 2, and then sends readings only.
const WITH_HISTORY: &str = r#""$SPO2" stream --history; [ $? -eq 2 ] || exit 1; "#;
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
        // Unknown for a paired server, which there may be no SSH login for.
        .filter(|system| !system.os.is_empty())
    }
}

fn offline(why: impl Into<String>) -> ServerState { ServerState::Down(Trouble::Unreachable(why.into())) }

#[derive(Clone, Default)]
pub struct ServerSnapshot {
    pub state: ServerState,
    /// Present only while `Online`, so no old number is ever shown as live.
    pub frame: Option<Arc<Frame>>,
    /// Wall-clock time of the last reading received from this server, if any.
    pub last_reading: Option<SystemTime>,
    pub power_step: Option<String>,
    pub note: Option<String>,
    pub update: Option<ssh::System>,
    /// What it said when it last connected.
    pub hello: Hello,
}

#[derive(Clone, Default)]
pub struct FleetSnapshot {
    pub servers: BTreeMap<String, ServerSnapshot>,
    /// Names from the user's SSH config that aren't added yet.
    pub suggestions: Vec<String>,
    /// How the pairing under way goes, or why the last one failed.
    pub pairing: Option<String>,
    /// Who may watch this Mac.
    pub access: Access,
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
    Line(StreamLine<Box<Snapshot>, Message>),
    /// The server isn't trusted yet, and its key is being fetched for the user to check.
    Untrusted,
    Ended(Trouble),
    Tested(Hello, Option<Box<Snapshot>>),
    /// What to tell the user, and the step that lets `spo2` read the server's power.
    Installed(Result<(String, Option<String>), String>),
}

type Stop = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Server {
    /// Whether the menu bar reads from it.
    watched: bool,
    /// How to read it without SSH, if it is paired.
    paired: Option<Direct>,
    state: ServerState,
    /// Which connection's events count. 0 when none do.
    epoch: u64,
    /// Ends the `ssh` of the stream, test or install.
    ssh: Option<Stop>,
    /// Since when that `ssh` has had no answer.
    waiting: Option<Instant>,
    read_at: Option<Instant>,
    last_reading: Option<SystemTime>,
    retry_at: Option<Instant>,
    retries: u32,
    past: VecDeque<Arc<Snapshot>>,
    minutes: Arc<Vec<Minute>>,
    hello: Hello,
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
    /// The `spo2` that comes with the app.
    helper: Option<PathBuf>,
}

impl Starter {
    fn spo2(&self, args: &[&str]) -> Command {
        let mut spo2 = Command::new(self.helper.as_deref().unwrap_or(Path::new("spo2")));
        spo2.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        spo2
    }
}

impl Server {
    /// Whether only the user can get it out of its state, or an install that is still running. A login
    /// that failed isn't, as its key may have been locked, but no timer tries it again.
    fn is_blocked(&self) -> bool {
        match &self.state {
            ServerState::Installing => true,
            ServerState::Down(trouble) => !matches!(trouble, Trouble::Unreachable(_) | Trouble::AuthFailed(_)),
            _ => false,
        }
    }

    /// Ends the stream, test or install. Its `ssh` still reports that it closed, which is no news by then.
    fn disconnect(&mut self) {
        if let Some(stop) = self.ssh.take() {
            stop();
        }
        (self.epoch, self.waiting, self.retry_at) = (0, None, None);
        self.past.clear();
    }

    /// Runs `ssh` in place of the connection there was, and `work` on what it says.
    fn start(
        &mut self,
        name: &str,
        starter: &mut Starter,
        state: ServerState,
        mut ssh: Command,
        work: impl FnOnce(Child, &dyn Fn(News)) -> News + Send + 'static,
    ) {
        self.disconnect();
        let ssh = match ssh.spawn() {
            Ok(ssh) => ssh,
            Err(e) => {
                self.state = offline(format!("can't run ssh: {e}"));
                self.retry_later(Instant::now());
                return;
            }
        };
        let pid = ssh.id();
        // SAFETY: terminating our own spawned ssh child process.
        let stop = Box::new(move || _ = unsafe { libc::kill(pid as i32, libc::SIGTERM) });
        (self.state, self.waiting) = (state, Some(Instant::now()));
        self.listen(name, starter, stop, move |tell| work(ssh, tell));
    }

    /// Runs `work`, which `stop` ends, on a thread of its own. Only what it says from now on counts.
    fn listen(&mut self, name: &str, starter: &mut Starter, stop: Stop, work: impl FnOnce(&dyn Fn(News)) -> News + Send + 'static) {
        starter.last_epoch += 1;
        (self.epoch, self.ssh) = (starter.last_epoch, Some(stop));
        let (name, epoch, events) = (name.to_owned(), self.epoch, starter.events.clone());
        thread::spawn(move || {
            let tell = |news| _ = events.send(Event::Fleet(FleetEvent { name: name.clone(), epoch, news }));
            tell(work(&tell));
        });
    }

    /// Opens the stream of a paired server. An iPhone app can't run `spo2` for it.
    #[cfg(target_os = "ios")]
    fn connect(&mut self, name: &str, starter: &mut Starter) {
        self.update = None;
        self.disconnect();
        let Some(server) = self.paired.clone() else { return };
        let (line, target) = (Arc::new(paired::Line::default()), name.to_owned());
        let held = line.clone();
        self.state = ServerState::Connecting;
        self.listen(name, starter, Box::new(move || held.hang_up()), move |tell| {
            News::Ended(paired::follow(&target, &server, &line, |said| tell(News::Line(said))))
        });
    }

    /// Opens the stream of a server that the menu bar reads, and tests any other.
    #[cfg(not(target_os = "ios"))]
    fn connect(&mut self, name: &str, starter: &mut Starter) {
        self.update = None;
        let (home, target) = (starter.home.clone(), name.to_owned());
        if self.watched {
            let ssh = if self.paired.is_some() {
                starter.spo2(&["stream", "--from", name])
            } else {
                ssh::stream(&home, name, WITH_HISTORY, &["--interval", &starter.interval_secs.to_string()])
            };
            self.start(name, starter, ServerState::Connecting, ssh, move |ssh, tell| {
                let trouble = ssh::follow(&target, ssh, false, |line| tell(News::Line(line)));
                News::Ended(trouble.unwrap_or_else(|| {
                    tell(News::Untrusted);
                    ssh::scan_host_key(&home, &target)
                }))
            });
        } else {
            let ssh = if self.paired.is_some() {
                starter.spo2(&["stream", "--from", name, "--once"])
            } else {
                ssh::stream(&home, name, "", &["--once"])
            };
            self.start(name, starter, ServerState::Connecting, ssh, move |ssh, _| {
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

    fn read(&mut self, sample: Box<Snapshot>) {
        if self.past.len() == HISTORY {
            self.past.pop_front();
        }
        self.past.push_back(Arc::from(sample));
        self.read_at = Some(Instant::now());
        self.last_reading = Some(SystemTime::now());
        self.state = ServerState::Online;
    }

    fn snapshot(&self) -> ServerSnapshot {
        let frame = || Arc::new(Frame::new(self.past.clone(), Record::default(), self.minutes.clone(), None));
        ServerSnapshot {
            state: self.state.clone(),
            frame: (self.state == ServerState::Online && !self.past.is_empty()).then(frame),
            last_reading: self.last_reading,
            power_step: self.power_step.clone(),
            note: self.note.clone().or_else(|| self.update.as_ref().map(|(_, note)| note.clone())),
            update: self.update.as_ref().map(|(system, _)| system.clone()),
            hello: self.hello.clone(),
        }
    }
}

pub struct Fleet {
    servers: BTreeMap<String, Server>,
    /// Servers currently on show in a visible window or popover.
    viewed: HashSet<String>,
    suggestions: Vec<String>,
    pairing: Option<String>,
    access: Access,
    /// When `paired.json` had last changed, while a code can be used.
    access_changed: Option<SystemTime>,
    /// Held by the helper that is at work on `paired.json`, so that what each says comes in the order it happened.
    access_turn: Arc<Mutex<()>>,
    starter: Starter,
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
            suggestions: Vec::new(),
            starter: Starter { home, events, interval_secs: config.interval_secs, last_epoch: 0, helper },
            pairing: None,
            access: Access::default(),
            access_changed: None,
            access_turn: Arc::default(),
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
            Arc::new(FleetSnapshot {
                servers,
                suggestions: self.suggestions.clone(),
                pairing: self.pairing.clone(),
                access: self.access.clone(),
            })
        })
    }

    /// Has [`Self::news`] tell everything again.
    #[cfg(target_os = "ios")]
    pub fn repeat(&mut self) { self.changed = true; }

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
        for ServerEntry { name, direct, .. } in &config.servers {
            self.changed |= !self.servers.contains_key(name);
            let server = self.servers.entry(name.clone()).or_default();
            let newly_paired = server.paired != *direct && direct.is_some();
            server.paired.clone_from(direct);
            let was_watched = mem::replace(&mut server.watched, watched.contains(&**name));
            if newly_paired {
                server.connect(name, &mut self.starter);
            } else if server.is_blocked() {
                continue;
            } else if was_watched && !server.watched {
                server.disconnect();
                server.state = ServerState::Idle;
            } else if server.watched && !self.asleep && (!was_watched || new_interval && server.ssh.is_some()) {
                server.connect(name, &mut self.starter);
            } else {
                continue;
            }
            self.changed = true;
        }
        self.refresh_suggestions(config);
    }

    /// Tests the server, or connects to it again if the menu bar reads it.
    pub fn connect(&mut self, name: &str) {
        let Some(server) = self.servers.get_mut(name) else { return };
        (server.note, server.retries) = (None, 0);
        server.connect(name, &mut self.starter);
        self.changed = true;
    }

    /// Has `spo2` pair with a server and add it to `config.json`, where the app finds it.
    #[cfg(not(target_os = "ios"))]
    pub fn pair(&mut self, code: &str) {
        self.paired(Some("Pairing…".to_owned()));
        let (spo2, events) = (self.starter.spo2(&["servers", "add", code]), self.starter.events.clone());
        thread::spawn(move || _ = events.send(Event::Paired(output(spo2).err())));
    }

    /// Pairs with a server and adds it to `config.json`, as `spo2` does on a Mac.
    #[cfg(target_os = "ios")]
    pub fn pair(&mut self, code: &str) {
        self.paired(Some("Pairing…".to_owned()));
        let (code, events) = (code.to_owned(), self.starter.events.clone());
        thread::spawn(move || _ = events.send(Event::Paired(paired::pair(&code).err())));
    }

    pub fn paired(&mut self, news: Option<String>) { (self.pairing, self.changed) = (news, true); }

    /// Has `spo2` make a code that lets one more computer watch this Mac.
    pub fn make_code(&mut self) {
        (self.access.code, self.changed) = (Code::Making, true);
        self.ask_access(&[&["pair", "--json"]]);
    }

    pub fn remove_client(&mut self, name: &str) {
        self.forget_old_code();
        self.ask_access(&[&["pair", "remove", name], &["pair", "list", "--json"]]);
    }

    /// Finds out who may watch this Mac, for a page that is about to show it.
    pub fn show_clients(&mut self) {
        if matches!(self.access.code, Code::Failed(_)) {
            self.forget_old_code();
        }
        self.ask_access(&[&["pair", "list", "--json"]]);
    }

    /// Drops the news about a code that is done with.
    fn forget_old_code(&mut self) {
        if !matches!(self.access.code, Code::Making | Code::Ready { .. }) {
            (self.access.code, self.changed) = (Code::None, true);
        }
    }

    /// Runs `spo2` with each of `commands` until one fails. The last says what `Access` hears.
    fn ask_access(&self, commands: &[&[&str]]) {
        let commands: Vec<Command> = commands.iter().map(|args| self.starter.spo2(args)).collect();
        let (events, turn) = (self.starter.events.clone(), self.access_turn.clone());
        thread::spawn(move || {
            let _held = turn.lock().unwrap_or_else(PoisonError::into_inner);
            let said = commands.into_iter().try_fold(String::new(), |_, spo2| output(spo2));
            let unclear = |_| "SpO2 can't read what its helper says. Reinstall SpO2.".to_owned();
            events.send(Event::Access(said.and_then(|json| serde_json::from_str(&json).map_err(unclear)))).ok();
        });
    }

    pub fn hear_access(&mut self, said: Result<Said, String>) {
        if let Ok(Said::Made { .. }) = said {
            self.access_changed = None;
        }
        self.access.hear(said, wall_secs());
        self.changed = true;
    }

    /// Looks whether a code was used, which changes `paired.json`, or has expired.
    fn check_code(&mut self) {
        let Code::Ready { expires, .. } = self.access.code else { return };
        let file = self.starter.home.join("Library/Application Support/SpO2/paired.json");
        let changed = file.metadata().and_then(|m| m.modified()).ok();
        if mem::replace(&mut self.access_changed, changed) != changed || wall_secs() >= expires {
            self.ask_access(&[&["pair", "list", "--json"]]);
        }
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
        let binary = ssh::binary_for(system, self.starter.helper.clone(), &data);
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
        server.start(name, &mut self.starter, ServerState::Installing, ssh, move |ssh, _| {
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
        self.reconnect(|_| true);
    }

    /// A login that began before the screen was unlocked may wait for a key that was locked, so it starts over.
    pub fn on_unlock(&mut self) {
        if !self.asleep {
            self.reconnect(|server| server.state != ServerState::Online);
        }
    }

    fn on_network_change(&mut self, up: bool) {
        if up {
            return self.reconnect(|server| server.ssh.is_none());
        }
        for server in self.servers.values_mut().filter(|s| s.watched && !s.is_blocked()) {
            server.disconnect();
            server.state = offline("Network offline");
            self.changed = true;
        }
    }

    fn reconnect(&mut self, which: fn(&Server) -> bool) {
        for (name, server) in &mut self.servers {
            if server.watched && !server.is_blocked() && which(server) {
                server.retries = 0;
                server.connect(name, &mut self.starter);
                self.changed = true;
            }
        }
    }

    /// Gives up on servers that don't answer, and tries again those that were lost.
    pub fn tick(&mut self, now: Instant) {
        self.check_code();
        if self.asleep {
            return;
        }
        let passed = |since: Option<Instant>, limit| since.is_some_and(|at| now >= at + limit);
        for (name, server) in &mut self.servers {
            let interval = server.hello.interval_secs.unwrap_or(self.starter.interval_secs);
            let stale = Duration::from_secs((u64::from(interval) * 3).max(10));
            let installing = server.state == ServerState::Installing;
            if passed(server.waiting, if installing { INSTALL_LIMIT } else { LOGIN_LIMIT }) {
                server.disconnect();
                server.state = if installing {
                    offline("Installing spo2 timed out")
                } else {
                    ServerState::Down(Trouble::AuthFailed("SSH login timed out".to_owned()))
                };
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
        // Anything but a line comes after `ssh` ended.
        let lost = !matches!(news, News::Line(_)) && server.ssh.take().is_some();
        if lost {
            server.past.clear();
        }
        let greeting = |server: &mut Server, hello: Hello| {
            if hello.is_outdated() {
                let note = format!("spo2 {} on {name} is older than this app.", hello.version);
                server.update = Some((hello.system.clone(), note));
            }
            // A graph can't mix samples taken at two paces.
            if hello.interval_secs != server.hello.interval_secs {
                server.past.clear();
            }
            server.power_step = hello.power_step.clone();
            server.hello = hello;
        };
        match news {
            News::Line(StreamLine::Hello(hello)) => {
                server.retries = 0;
                greeting(server, hello);
            }
            News::Line(StreamLine::Sample(sample)) => server.read(sample),
            News::Line(StreamLine::Other(Message::Minutes { minutes })) => server.minutes = Arc::new(minutes),
            News::Line(StreamLine::Other(Message::Minute { minute })) => {
                keep_minute(&mut server.minutes, minute, server.hello.history_hours.unwrap_or(24));
            }
            News::Line(StreamLine::Other(Message::Recent { samples })) => server.past = recent(samples),
            News::Line(StreamLine::Other(_)) => {}
            News::Untrusted => server.state = offline("Checking server fingerprint…"),
            News::Ended(trouble) => {
                // Fetching a key again finds no more than it did.
                if lost && matches!(trouble, Trouble::Unreachable(_)) {
                    server.retry_later(Instant::now());
                }
                server.state = ServerState::Down(trouble);
            }
            News::Tested(hello, sample) => {
                greeting(server, hello);
                match sample {
                    Some(sample) => server.read(sample),
                    None => server.state = offline("No reading received"),
                }
            }
            News::Installed(Err(why)) if server.update.is_none() => server.state = offline(why),
            News::Installed(result) => {
                let (note, step) = result.unwrap_or_else(|why| (format!("Update failed: {why}"), None));
                server.note = Some(note);
                server.power_step = step.or(server.power_step.take());
                server.connect(&name, &mut self.starter);
            }
        }
    }

    pub fn shutdown(&mut self) { self.servers.values_mut().for_each(Server::disconnect); }
}

fn wall_secs() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

/// What the helper says, or why it failed.
fn output(mut spo2: Command) -> Result<String, String> {
    match spo2.output() {
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(out) => Err(ssh::short_reason(&String::from_utf8_lossy(&out.stderr), "Pairing failed")),
        Err(e) if e.kind() == ErrorKind::NotFound => Err("SpO2's helper is missing. Reinstall SpO2.".to_owned()),
        Err(e) => Err(format!("Can't run spo2: {e}")),
    }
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
    use std::sync::mpsc::{Receiver, channel};

    use super::*;
    use crate::config::{Look, Metric};
    use crate::frame::Series;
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
            let mut hello: Hello = serde_json::from_str(r#"{"protocol":1,"version":"0.0.1"}"#).unwrap();
            hello.system.os = "Linux".into();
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
        answer(&mut fleet, News::Line(StreamLine::Hello(old)));
        assert!(fleet.servers[BOX].snapshot().note.is_some());
        fleet.on_sleep();
        fleet.on_wake();
        let current = serde_json::from_str(r#"{"protocol":1}"#).unwrap();
        answer(&mut fleet, News::Line(StreamLine::Hello(current)));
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
    fn a_servers_saved_history_shows_and_grows() {
        let (mut fleet, _) = one_server(true);
        for line in [
            r#"{"type":"hello","protocol":1,"history":true,"history_hours":2,"interval_secs":5}"#,
            r#"{"type":"minutes","minutes":[{"at":0},{"at":3600}]}"#,
            r#"{"type":"recent","samples":[{"cpu_usage":1},{"cpu_usage":2}]}"#,
            r#"{"type":"minute","minute":{"at":7200}}"#,
        ] {
            answer(&mut fleet, News::Line(serde_json::from_str(line).unwrap()));
        }
        assert!(!is_live(&fleet), "only a sample says how the server is now");
        answer(&mut fleet, News::Line(serde_json::from_str(r#"{"type":"sample","cpu_usage":3}"#).unwrap()));
        let frame = fleet.servers[BOX].snapshot().frame.unwrap();
        assert_eq!(frame.day.iter().map(|m| m.at).collect::<Vec<_>>(), [3600, 7200]);
        assert_eq!(frame.line(Series::Cpu, HISTORY), [1.0, 2.0, 3.0]);
        fleet.tick(Instant::now() + Duration::from_secs(14));
        assert!(is_live(&fleet), "a server that samples slower than this Mac isn't stalled");
    }

    #[test]
    fn a_spo2_without_history_still_sends_readings() {
        let home = std::env::temp_dir().join(format!("spo2-old-{}", std::process::id()));
        fs::create_dir_all(home.join(".local/bin")).unwrap();
        let old = "#!/bin/sh\n[ \"$2\" = --history ] && exit 2\necho \"$@\"\n";
        crate::sshd::write(&home.join(".local/bin/spo2"), old, 0o755);
        let script = ssh::spo2_script(WITH_HISTORY, &["stream", "--interval", "5"]);
        let out = Command::new("sh").args(["-c", &script]).env("HOME", &home).output().unwrap();
        fs::remove_dir_all(&home).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "stream --interval 5\n");
    }

    /// A home with a helper that answers with what the files `made` and `listed` hold.
    fn home_with_helper(name: &str) -> (PathBuf, Fleet, Receiver<Event>) {
        let home = std::env::temp_dir().join(format!("spo2-pair-{name}-{}", std::process::id()));
        fs::create_dir_all(home.join("Library/Application Support/SpO2")).unwrap();
        let script = r#"#!/bin/sh
cd "${0%/*}"
case "$*" in
"pair --json") cat made || { echo "spo2: SpO2's server isn't running" >&2; exit 1; } ;;
"pair remove laptop") echo '{"clients":[],"expires":null}' > listed ;;
"pair list --json") cat listed ;;
*) exit 2 ;;
esac"#;
        crate::sshd::write(&home.join("spo2"), script, 0o755);
        let (tx, events) = channel();
        let fleet = Fleet::new(home.clone(), Some(home.join("spo2")), tx, &Config::default());
        (home, fleet, events)
    }

    /// Passes on what the helper says next, and returns what the page shows then.
    fn helper_answers(fleet: &mut Fleet, events: &Receiver<Event>) -> Access {
        let Ok(Event::Access(said)) = events.recv_timeout(Duration::from_secs(5)) else { panic!("the helper said nothing") };
        fleet.hear_access(said);
        fleet.news().expect("something new").access.clone()
    }

    #[test]
    fn a_pairing_code_shows_until_a_computer_uses_it() {
        let (home, mut fleet, events) = home_with_helper("used");
        let expires = wall_secs() + 600;
        fs::write(home.join("made"), format!(r#"{{"code":"spo2-pair/fake","expires":{expires}}}"#)).unwrap();
        fs::write(home.join("listed"), format!(r#"{{"clients":["mini"],"expires":{expires}}}"#)).unwrap();
        fleet.make_code();
        assert!(fleet.news().unwrap().access.code == Code::Making);
        let ready = Code::Ready { code: "spo2-pair/fake".into(), expires };
        assert!(helper_answers(&mut fleet, &events).code == ready);
        // The page asks too when it appears, which mustn't end the code.
        fleet.show_clients();
        assert!(helper_answers(&mut fleet, &events).code == ready);

        fs::write(home.join("listed"), r#"{"clients":["mini","laptop","laptop"],"expires":null}"#).unwrap();
        fs::write(home.join("Library/Application Support/SpO2/paired.json"), "").unwrap();
        fleet.tick(Instant::now());
        let used = helper_answers(&mut fleet, &events);
        assert!(used.code == Code::Used("laptop".into()));
        assert!(used.clients.iter().eq(["laptop", "mini"]));

        fleet.remove_client("laptop");
        let removed = helper_answers(&mut fleet, &events);
        assert!(removed.code == Code::None && removed.clients.is_empty());
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_helper_runs_for_a_pairing_code_only_when_its_file_changes_or_it_expires() {
        let (home, mut fleet, events) = home_with_helper("expired");
        let file = home.join("Library/Application Support/SpO2/paired.json");
        let live = |fleet: &mut Fleet, expires: u64| {
            fs::write(home.join("listed"), format!(r#"{{"clients":["mini"],"expires":{expires}}}"#)).unwrap();
            fleet.hear_access(Ok(Said::Made { code: "spo2-pair/fake".into(), expires }));
        };
        let silent = |events: &Receiver<Event>| events.recv_timeout(Duration::from_millis(300)).is_err();
        fs::write(&file, "").unwrap();
        fleet.tick(Instant::now());
        assert!(silent(&events), "no code");

        live(&mut fleet, wall_secs() + 600);
        fleet.tick(Instant::now());
        assert!(matches!(helper_answers(&mut fleet, &events).code, Code::Ready { .. }), "one that came before the first look counts");
        fleet.tick(Instant::now());
        assert!(silent(&events), "nothing changed");

        live(&mut fleet, wall_secs());
        fleet.tick(Instant::now());
        assert!(helper_answers(&mut fleet, &events).code == Code::Expired);
        fleet.tick(Instant::now());
        assert!(silent(&events), "it has expired");
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_pairing_code_that_cannot_be_made_says_why() {
        let (home, mut fleet, events) = home_with_helper("failed");
        fleet.make_code();
        assert!(helper_answers(&mut fleet, &events).code == Code::Failed("SpO2's server isn't running".into()));
        fs::remove_file(home.join("spo2")).unwrap();
        fleet.make_code();
        assert!(helper_answers(&mut fleet, &events).code == Code::Failed("SpO2's helper is missing. Reinstall SpO2.".into()));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_failed_login_is_tried_again_on_wake_and_unlock_but_not_on_a_timer() {
        for again in [Fleet::on_wake, Fleet::on_unlock] {
            let (mut fleet, _) = one_server(true);
            let refused = Trouble::AuthFailed("Permission denied (publickey).".into());
            answer(&mut fleet, News::Ended(refused.clone()));
            fleet.tick(Instant::now() + LOGIN_LIMIT + Duration::from_secs(LONGEST_BACKOFF));
            assert_eq!(state(&fleet), &ServerState::Down(refused));
            again(&mut fleet);
            assert_eq!(state(&fleet), &ServerState::Connecting);
        }
    }

    #[test]
    fn unlocking_restarts_a_login_under_way_but_not_a_live_stream() {
        let (mut fleet, _) = one_server(true);
        let waiting = fleet.servers[BOX].epoch;
        fleet.on_unlock();
        let live = fleet.servers[BOX].epoch;
        assert_ne!(live, waiting);
        answer(&mut fleet, News::Line(StreamLine::Sample(Box::default())));
        fleet.on_unlock();
        assert_eq!(fleet.servers[BOX].epoch, live);
    }

    #[test]
    fn sleep_and_network_drop_immediately_clear_live_samples() {
        let drops: [fn(&mut Fleet); 2] = [Fleet::on_sleep, |fleet| fleet.on_network_change(false)];
        for drop in drops {
            let (mut fleet, _) = one_server(true);
            answer(&mut fleet, News::Line(StreamLine::Sample(Box::default())));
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
    fn a_login_nobody_answers_stops() {
        for watched in [true, false] {
            let (mut fleet, _) = one_server(watched);
            if !watched {
                fleet.connect(BOX);
            }
            let epoch = fleet.servers[BOX].epoch;
            fleet.tick(Instant::now() + LOGIN_LIMIT);
            hear(&mut fleet, epoch, closed());
            fleet.tick(Instant::now() + LOGIN_LIMIT + Duration::from_secs(LONGEST_BACKOFF));
            assert!(matches!(state(&fleet), ServerState::Down(Trouble::AuthFailed(_))), "watched: {watched}");

            fleet.connect(BOX);
            assert_eq!(state(&fleet), &ServerState::Connecting);
        }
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

        answer(&mut fleet, News::Line(StreamLine::Sample(Box::default())));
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
        answer(&mut fleet, News::Line(StreamLine::Sample(Box::default())));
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
}
