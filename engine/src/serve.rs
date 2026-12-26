//! `spo2 serve`: samples the machine, keeps its history, and answers clients. See `docs/server.md`.
//!
//! One thread does it all: it waits in `poll` for a client, a signal or the next sample.

use std::fmt::{Display, Write as _};
use std::fs::{self, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, IntoRawFd, RawFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::connections::{Connections, Tracker, hour_of};
use crate::direct::{Channel, Direct, LONGEST_LINE, MOST_CLIENTS, Newcomer, SILENCE};
use crate::history::{Added, History, Store};
use crate::machine::{self, Follower, Sampler};
use crate::message::{ClientMessage, ServerMessage};
use crate::pairing::Key;
use crate::recorder::{Events, Recorder};
use crate::remote::{RemoteHello, RemoteRequest};
use crate::settings::{PRIVATE, Settings, config_path, home_dir, remove_if_exists, secs_of, wall_secs};
use crate::snapshot::Snapshot;
use crate::stream::{linux_power_step, relay_info};

/// With nothing on screen, processes are ranked once in this many samples.
const IDLE_TASK_SAMPLES: u64 = 5;
/// Clients that stop reading are dropped once this many bytes wait for them.
const MOST_WAITING: usize = 64 << 20;
const LONGEST_MESSAGE: usize = 1 << 20;
const IDLE_EXIT: Duration = Duration::from_secs(10);
/// Rates need two samples, so the first one only starts the clocks.
const PRIMING_DELAY: Duration = Duration::from_millis(500);
const CONNECTIONS_APPEND: Duration = Duration::from_secs(5 * 60);
/// The least time between two `connections` answers to one client.
const CONNECTIONS_PAUSE: Duration = Duration::from_secs(1);
const CONNECTIONS_REWRITE: Duration = Duration::from_secs(60 * 60);

/// Says what went wrong, and goes on.
pub fn report(what: &str, result: Result<(), impl Display>) {
    if let Err(e) = result {
        writeln!(io::stderr(), "spo2: can't {what}: {e}").ok();
    }
}

/// Random in-memory id for the server's current history timeline.
fn new_history_id() -> String {
    let mut bytes = [0u8; 16];
    let filled = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).is_ok();
    if !filled {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        let seq = NEXT.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        bytes[..8].copy_from_slice(&(now ^ u64::from(std::process::id())).to_le_bytes());
        bytes[8..].copy_from_slice(&seq.to_le_bytes());
    }
    let mut id = String::with_capacity(32);
    for b in bytes {
        let _ = write!(&mut id, "{b:02x}");
    }
    id
}

/// How a client is connected, which decides what it may ask for: see `Link::message`.
enum Link {
    /// An app or command of this user, on this computer.
    Local(UnixStream),
    Direct {
        channel: Box<Channel>,
        /// The history this client has, as told in its first `hello`.
        history_id: String,
        /// The `hello` it has.
        hello: String,
    },
}

impl Link {
    fn fd(&self) -> RawFd {
        match self {
            Self::Local(stream) => stream.as_raw_fd(),
            Self::Direct { channel, .. } => channel.stream.as_raw_fd(),
        }
    }

    /// A message in the client's words. One that comes directly can say only what a `RemoteRequest` can.
    fn message(&self, line: &[u8]) -> Option<ClientMessage> {
        match self {
            Self::Local(_) => serde_json::from_slice(line).ok(),
            Self::Direct { .. } => serde_json::from_slice::<RemoteRequest>(line).ok().map(Into::into),
        }
    }
}

struct Client {
    link: Link,
    unread: Vec<u8>,
    unsent: Vec<u8>,
    /// When it last took something, or was first sent something after it had it all.
    took: Instant,
    watching: bool,
    gone: bool,
    /// Latest requested `connections` cutoff waiting to be answered.
    pending_connections: Option<u64>,
    /// When the last `connections` answer was queued.
    connections_sent_at: Option<Instant>,
    /// Bytes at the front of `unsent` that belong to an earlier `connections` answer.
    connections_unsent: usize,
}

impl Client {
    fn new(link: Link) -> Self {
        Self {
            link,
            unread: Vec::new(),
            unsent: Vec::new(),
            took: Instant::now(),
            watching: false,
            gone: false,
            pending_connections: None,
            connections_sent_at: None,
            connections_unsent: 0,
        }
    }

    /// Sends a line, or keeps what the client isn't ready for.
    fn send(&mut self, line: &str) {
        self.queue(line);
        self.flush();
    }

    fn queue(&mut self, line: &str) {
        if self.unsent.is_empty() {
            self.took = Instant::now();
        }
        match &mut self.link {
            Link::Local(_) => self.unsent.extend_from_slice(line.as_bytes()),
            Link::Direct { channel, .. } => channel.seal(line.as_bytes(), &mut self.unsent),
        }
    }

    /// Sends a `connections` answer and tracks how many bytes remain unsent.
    fn send_connections(&mut self, line: &str) {
        self.queue(line);
        self.connections_unsent = self.unsent.len();
        self.connections_sent_at = Some(Instant::now());
        self.flush();
    }

    /// When a waiting `connections` request may be answered. None while an earlier answer is unsent.
    fn connections_due(&self) -> Option<Instant> {
        self.pending_connections.filter(|_| !self.gone && self.connections_unsent == 0)?;
        Some(self.connections_sent_at.map_or_else(Instant::now, |at| at + CONNECTIONS_PAUSE))
    }

    fn flush(&mut self) {
        let mut sent = 0;
        while !self.gone && sent < self.unsent.len() {
            let unsent = &self.unsent[sent..];
            let wrote = match &mut self.link {
                Link::Local(stream) => stream.write(unsent),
                Link::Direct { channel, .. } => channel.stream.write(unsent),
            };
            match wrote {
                Ok(n) => sent += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                // It hung up. `receive` still reads what it said before that, then finds the end.
                Err(_) => sent = self.unsent.len(),
            }
        }
        self.unsent.drain(..sent);
        self.connections_unsent = self.connections_unsent.saturating_sub(sent);
        if sent > 0 {
            self.took = Instant::now();
        }
        self.gone |= self.unsent.len() >= MOST_WAITING;
    }

    fn is_direct(&self) -> bool { matches!(self.link, Link::Direct { .. }) }

    /// Whether it is a direct client that takes nothing. One on this computer may be stopped for a while.
    fn is_stuck(&self) -> bool { self.is_direct() && !self.unsent.is_empty() && self.took.elapsed() >= SILENCE }

    /// The whole lines that have come in, also from a client that hung up right after.
    fn receive(&mut self) -> Vec<ClientMessage> {
        let mut buffer = [0; 4096];
        match &mut self.link {
            Link::Direct { channel, .. } => self.gone |= channel.receive(&mut self.unread).is_err(),
            Link::Local(stream) => while !self.gone {
                match stream.read(&mut buffer) {
                    Ok(0) => self.gone = true,
                    Ok(n) => {
                        self.unread.extend_from_slice(&buffer[..n]);
                        self.gone |= self.unread.len() > LONGEST_MESSAGE;
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => self.gone = true,
                }
            },
        }
        self.messages()
    }

    /// Takes the whole lines out of what has come.
    fn messages(&mut self) -> Vec<ClientMessage> {
        let whole = self.unread.iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1);
        let lines: Vec<u8> = self.unread.drain(..whole).collect();
        self.gone |= self.is_direct() && self.unread.len() > LONGEST_LINE;
        lines.split(|&b| b == b'\n').filter_map(|line| self.link.message(line)).collect()
    }
}

struct Server {
    home: PathBuf,
    config: PathBuf,
    exe: PathBuf,
    built: u64,
    history_id: String,
    settings: Settings,
    store: Store,
    history: History,
    connections: Connections,
    tracker: Tracker,
    follower: Option<Follower>,
    recorder: Recorder,
    sampler: Sampler,
    started: Instant,
    sampled: Instant,
    due: Instant,
    connections_appended: Instant,
    connections_rewritten: Instant,
    last_hour: u64,
    samples: u64,
    latest: Option<Snapshot>,
    /// The `record` message clients have.
    record: String,
    /// What the next sample does to the run: starts it, or stops it.
    measure: Option<bool>,
    had_client: bool,
    clients: Vec<Client>,
    direct: Direct,
    quitting: bool,
}

impl Server {
    /// Without history to keep, there is no reason to stay once nobody listens.
    fn done(&self) -> bool {
        let unused = !self.settings.save_history && self.clients.is_empty();
        self.quitting || unused && (self.had_client || self.started.elapsed() >= IDLE_EXIT)
    }

    fn broadcast(&mut self, line: &str) {
        for c in &mut self.clients {
            c.send(line);
        }
    }

    fn tell_local(&mut self, message: &ServerMessage) {
        let line = message.line();
        for c in self.clients.iter_mut().filter(|c| !c.is_direct()) {
            c.send(&line);
        }
    }

    fn hello(&self) -> String {
        ServerMessage::Hello {
            protocol: 1,
            exe: &self.exe.to_string_lossy(),
            built: self.built,
            history_id: &self.history_id,
            pair: self.settings.save_history,
            reach: self.direct.reach().as_ref(),
        }
        .line()
    }

    fn remote_hello(&self, history_id: &str) -> String {
        let info = relay_info(&self.settings, linux_power_step(self.latest.as_ref()));
        RemoteHello::new(info, Some(history_id), self.direct.reach().as_ref()).line()
    }

    fn accept(&mut self, listener: &UnixListener) {
        while let Ok((stream, _)) = listener.accept() {
            if stream.set_nonblocking(true).is_err() {
                continue;
            }
            let c = Client::new(Link::Local(stream));
            self.greet(c, &self.hello(), None);
            self.had_client = true;
        }
    }

    /// Sends a new client everything it needs, with the minutes from `since` on.
    fn greet(&mut self, mut c: Client, hello: &str, since: Option<u64>) {
        let from = self.history.minutes.partition_point(|m| since.is_some_and(|since| m.at < since));
        c.send(hello);
        c.send(&ServerMessage::Minutes { since, minutes: &self.history.minutes[from..] }.line());
        c.send(&ServerMessage::record(&self.recorder.record()).line());
        if let Some(s) = &self.latest {
            c.send(&ServerMessage::Sample(s).line());
        }
        self.clients.push(c);
    }

    /// Takes in a direct client, unless its key or its code stopped counting just now.
    fn open(&mut self, newcomer: Newcomer) {
        if self.clients.iter().filter(|c| c.is_direct()).count() >= MOST_CLIENTS {
            return;
        }
        let Ok(paired) = self.direct.admit(&newcomer) else { return };
        if let Some(name) = paired {
            self.tell_local(&ServerMessage::Paired { name: &name });
        }
        let Newcomer { channel, resume, unread, .. } = newcomer;
        let history_id = self.history_id.clone();
        let hello = self.remote_hello(&history_id);
        let since = resume.since.filter(|_| resume.history_id.as_ref() == Some(&history_id));
        let mut c = Client::new(Link::Direct { channel: Box::new(channel), history_id, hello: hello.clone() });
        c.unread = unread;
        let messages = c.messages();
        self.greet(c, &hello, since);
        for message in messages {
            self.handle(self.clients.len() - 1, message);
        }
    }

    /// Ends codes, handshakes and clients that ran out of time, and listens where it should.
    fn tend_direct(&mut self) {
        if self.direct.tend() {
            self.tell_local(&ServerMessage::Expired);
        }
        let on = self.direct.on;
        self.clients.retain(|c| !c.gone && !c.is_stuck() && (on || !c.is_direct()));
    }

    /// Tells direct clients about new settings and addresses.
    fn refresh_hellos(&mut self) {
        for i in 0..self.clients.len() {
            let Link::Direct { history_id, hello, .. } = &self.clients[i].link else { continue };
            let new = self.remote_hello(history_id);
            if new != *hello {
                self.clients[i].send(&new);
                if let Link::Direct { hello, .. } = &mut self.clients[i].link {
                    *hello = new;
                }
            }
        }
    }

    fn pair(&mut self, client: usize, only: Option<Key>, lan: bool) {
        // Whoever waits for the code that this one replaces waits in vain.
        if self.direct.has_code() {
            self.tell_local(&ServerMessage::Expired);
        }
        let answer = self.direct.pair(only, lan);
        self.clients[client].send(&match &answer {
            Ok((code, expires)) => ServerMessage::Code { code, expires: *expires }.line(),
            Err(why) => ServerMessage::Refused { why }.line(),
        });
    }

    fn unpair(&mut self, client: usize, name: &str) {
        let why = match self.direct.unpair(name) {
            None => format!("no paired computer \"{name}\""),
            Some((key, saved)) => {
                for c in &mut self.clients {
                    c.gone |= matches!(&c.link, Link::Direct { channel, .. } if channel.key == key);
                }
                match saved {
                    Ok(()) => return self.tell_local(&ServerMessage::Unpaired { name }),
                    Err(e) => format!("{name} is disconnected, but can come back once the server restarts: can't write paired.json: {e}"),
                }
            }
        };
        self.clients[client].send(&ServerMessage::Refused { why: &why }.line());
    }

    fn sync_connections(&mut self) {
        if let Some(follower) = &mut self.follower {
            follower.poll(&mut self.tracker, &mut self.connections);
        }
    }

    fn answer_connections(&mut self) {
        let mut synced = false;
        for i in 0..self.clients.len() {
            if self.clients[i].connections_due().is_none_or(|due| due > Instant::now()) {
                continue;
            }
            let Some(since) = self.clients[i].pending_connections.take() else { continue };
            if !synced {
                self.sync_connections();
                self.connections.keep(self.settings.history_hours, wall_secs());
                synced = true;
            }
            let rows = self.connections.since(since);
            let line = ServerMessage::Connections { since, connections: &rows }.line();
            self.clients[i].send_connections(&line);
        }
    }

    fn handle(&mut self, client: usize, message: ClientMessage) {
        match message {
            ClientMessage::Watch { on } => self.clients[client].watching = on,
            ClientMessage::Measure { on } => {
                self.measure = Some(on);
                self.due = Instant::now();
            }
            ClientMessage::Reload => self.reload(),
            ClientMessage::Connections { since } => {
                self.clients[client].pending_connections = Some(since);
            }
            // Only a client knows that its user asked for that: `config.json` also says off when it was
            // damaged, or when a second copy of the app saved older settings.
            ClientMessage::Forget if !self.settings.save_history => report("delete the saved history", self.store.delete()),
            ClientMessage::Forget => {}
            ClientMessage::Quit => self.quitting = true,
            ClientMessage::Pair { only, lan } => self.pair(client, only, lan),
            ClientMessage::Unpair { name } => self.unpair(client, &name),
        }
    }

    fn reload(&mut self) {
        let old = std::mem::replace(&mut self.settings, Settings::load(&self.config));
        let new = self.settings;
        self.direct.on = new.save_history;
        if new.interval_secs != old.interval_secs {
            self.due = Instant::now();
        }
        let count = self.history.minutes.len();
        let now = wall_secs();
        if new.history_hours != old.history_hours {
            self.history.keep(new.history_hours, now);
            self.connections.keep(new.history_hours, now);
        }
        if new.save_history && (!old.save_history || new.history_hours != old.history_hours) {
            self.sync_connections();
            report("update the saved history", self.store.save_minutes(&self.history));
            if self.store.has_connections_file() || !self.connections.is_empty() {
                report("update the saved connections", self.store.save_connections(&mut self.connections));
            }
            let at = Instant::now();
            (self.connections_appended, self.connections_rewritten) = (at, at);
        }
        if new.save_history && !old.save_history {
            report("save runs and incidents", self.store.save_events(&self.recorder.events));
        }
        machine::start_at_login(&self.home, &self.exe, new.save_history);
        if new.history_hours != old.history_hours || self.history.minutes.len() != count {
            self.history_id = new_history_id();
        }
        if self.history.minutes.len() != count {
            self.broadcast(&ServerMessage::Minutes { since: None, minutes: &self.history.minutes }.line());
        }
    }

    fn tick(&mut self) {
        let with_tasks = self.clients.iter().any(|c| c.watching)
            || self.recorder.curious()
            || self.samples.is_multiple_of(IDLE_TASK_SAMPLES);
        self.samples += 1;
        self.sync_connections();
        let net = self.follower.is_some().then(|| self.tracker.by_pid());
        let mut s = self.sampler.sample_with_net(with_tasks, net);
        if let Some(latest) = self.latest.take().filter(|_| !with_tasks) {
            (s.task_memory, s.top_cpu, s.top_memory, s.top_disk, s.top_network) =
                (latest.task_memory, latest.top_cpu, latest.top_memory, latest.top_disk, latest.top_network);
        }

        let interval = Duration::from_secs(self.settings.interval_secs.into());
        let secs = self.sampled.elapsed().min(interval * 2).as_secs_f32();
        self.sampled = Instant::now();
        let now = wall_secs();
        let mut ended = self.recorder.add(&s, secs, now);
        let added = self.history.add(&s, secs, now, |at| self.tracker.take_minute_apps(at));
        let minute_done = added.closed();
        if added == Added::Replaced {
            self.history_id = new_history_id();
        }
        let hour = hour_of(now);
        if hour != self.last_hour {
            self.last_hour = hour;
            self.connections.keep(self.settings.history_hours, now);
            self.tracker.prune_pids(|pid| {
                // SAFETY: signal 0 only checks whether the process exists.
                pid > 0 && unsafe { libc::kill(pid, 0) == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
            });
        }
        match self.measure.take() {
            Some(true) => self.recorder.start(now),
            Some(false) => {
                self.recorder.stop();
                ended = true;
            }
            None => {}
        }
        if self.settings.save_history && minute_done {
            report("save history", self.store.add_minute(&self.history));
        }
        if self.settings.save_history && ended {
            report("save runs and incidents", self.store.save_events(&self.recorder.events));
        }
        if self.settings.save_history {
            if self.connections_rewritten.elapsed() >= CONNECTIONS_REWRITE {
                self.connections.keep(self.settings.history_hours, now);
                if self.store.has_connections_file() || !self.connections.is_empty() {
                    report("rewrite connections", self.store.save_connections(&mut self.connections));
                }
                let at = Instant::now();
                (self.connections_appended, self.connections_rewritten) = (at, at);
            } else if self.connections_appended.elapsed() >= CONNECTIONS_APPEND {
                report("save connections", self.store.append_connections(&mut self.connections));
                self.connections_appended = Instant::now();
            }
        }

        self.refresh_hellos();
        if !self.clients.is_empty() {
            let record = ServerMessage::record(&self.recorder.record()).line();
            if record != self.record {
                self.broadcast(&record);
                self.record = record;
            }
            if let Some(minute) = self.history.minutes.last().filter(|_| minute_done) {
                let line = ServerMessage::Minute { minute }.line();
                self.broadcast(&line);
            }
            // Always last, so a client that has the sample has everything.
            self.broadcast(&ServerMessage::Sample(&s).line());
        }
        self.latest = Some(s);
        // Time asleep or stalled is skipped, not caught up on.
        self.due = (self.due + interval).max(Instant::now() + interval / 2);
    }

    fn run(&mut self, listener: &UnixListener, signals: &UnixStream) {
        while !self.done() {
            self.tend_direct();
            let mut wake = self.due;
            if let Some(at) = self.direct.next_wake() {
                wake = wake.min(at);
            }
            if !self.settings.save_history && !self.had_client {
                wake = wake.min(self.started + IDLE_EXIT);
            }
            if let Some(net_wake) = self.follower.as_ref().and_then(Follower::next_wake) {
                wake = wake.min(net_wake);
            }
            if let Some(due) = self.clients.iter().filter_map(Client::connections_due).min() {
                wake = wake.min(due);
            }
            let ready = |fd: &dyn AsRawFd, events| libc::pollfd { fd: fd.as_raw_fd(), events, revents: 0 };
            let net_fd = self.follower.as_ref().and_then(Follower::fd).unwrap_or(-1);
            let mut fds = vec![
                ready(signals, libc::POLLIN),
                ready(listener, libc::POLLIN),
                libc::pollfd { fd: net_fd, events: libc::POLLIN, revents: 0 },
            ];
            fds.extend(self.clients.iter().map(|c| {
                ready(&c.link.fd(), if c.unsent.is_empty() { libc::POLLIN } else { libc::POLLIN | libc::POLLOUT })
            }));
            let direct = fds.len();
            fds.extend(self.direct.fds().map(|fd| ready(&fd, libc::POLLIN)));
            // Rounded up, or the last millisecond would spin.
            let wait = wake.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as i32;
            // SAFETY: `fds` holds `fds.len()` descriptors, all open (or -1, which `poll` skips).
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait) } > 0 {
                if fds[0].revents != 0 {
                    return;
                }
                // First, as what clients say can change what there is to wait on. Newcomers go to the end.
                let waiting: Vec<bool> = fds[direct..].iter().map(|fd| fd.revents != 0).collect();
                for newcomer in self.direct.serve(&waiting) {
                    self.open(newcomer);
                }
                for (i, fd) in fds[3..direct].iter().enumerate() {
                    if fd.revents & libc::POLLOUT != 0 {
                        self.clients[i].flush();
                    }
                    if fd.revents & !libc::POLLOUT != 0 {
                        for message in self.clients[i].receive() {
                            self.handle(i, message);
                        }
                    }
                }
                if fds[1].revents != 0 {
                    self.accept(listener);
                }
            }
            self.sync_connections();
            self.answer_connections();
            self.clients.retain(|c| !c.gone);
            if !self.done() && Instant::now() >= self.due {
                self.tick();
                self.clients.retain(|c| !c.gone);
            }
        }
    }
}

/// Where a signal handler writes.
static WAKE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_: libc::c_int) {
    // SAFETY: `write` may be called from a signal handler, and the descriptor is never closed.
    unsafe { libc::write(WAKE.load(Ordering::Relaxed), [0u8].as_ptr().cast(), 1) };
}

/// A stream that becomes readable once this program is asked to end.
fn end_signals() -> io::Result<UnixStream> {
    let (reader, writer) = UnixStream::pair()?;
    writer.set_nonblocking(true)?;
    WAKE.store(writer.into_raw_fd(), Ordering::Relaxed);
    for signal in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: the handler does only what a handler may.
        unsafe { libc::signal(signal, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t) };
    }
    Ok(reader)
}

/// Listens on a socket only this user can open. Whatever is at `path` was left by a server that
/// crashed, as this one holds the lock.
fn listen(path: &Path) -> io::Result<UnixListener> {
    remove_if_exists(path)?;
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, Permissions::from_mode(PRIVATE))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

pub fn serve() -> u8 {
    let home = home_dir();
    let folder = machine::data_dir(&home);
    let (lock_path, socket) = (folder.join("server.lock"), folder.join("server.sock"));
    let open = || {
        fs::create_dir_all(&folder)?;
        OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(PRIVATE).open(&lock_path)
    };
    // Held until this program ends.
    let lock = match open() {
        Ok(file) => file,
        Err(e) => {
            report(&format!("open {}", lock_path.display()), Err(e));
            return 1;
        }
    };
    match lock.try_lock() {
        Ok(()) => {}
        // Another server is running, which is all that was asked for.
        Err(TryLockError::WouldBlock) => return 0,
        Err(TryLockError::Error(e)) => {
            report(&format!("lock {}", lock_path.display()), Err(e));
            return 1;
        }
    }

    let exe = std::env::current_exe().and_then(fs::canonicalize).unwrap_or_default();
    let built = fs::metadata(&exe).and_then(|m| m.modified()).map_or(0, secs_of);
    let config = config_path(&home);
    let settings = Settings::load(&config);
    machine::start_at_login(&home, &exe, settings.save_history);
    let (signals, listener) = match end_signals().and_then(|s| Ok((s, listen(&socket)?))) {
        Ok(both) => both,
        Err(e) => {
            report(&format!("listen on {}", socket.display()), Err(e));
            return 1;
        }
    };

    let store = Store::new(&folder);
    let now = wall_secs();
    let (history, recorder, mut connections) = if settings.save_history {
        let (history, recorder) = store.load(settings.history_hours, now);
        let connections = store.load_connections(settings.history_hours, now);
        (history, recorder, connections)
    } else {
        (History::new(settings.history_hours), Recorder::new(Events::default()), Connections::new(settings.history_hours))
    };
    if settings.save_history && (store.has_connections_file() || !connections.is_empty()) {
        report("rewrite connections", store.save_connections(&mut connections));
    }
    let mut follower = Follower::open();
    let mut tracker = Tracker::default();
    if let Some(f) = &mut follower {
        f.poll(&mut tracker, &mut connections);
    }
    let mut sampler = Sampler::new();
    sampler.sample_with_net(true, follower.is_some().then(|| tracker.by_pid()));
    let started = Instant::now();
    let direct = Direct::load(&folder, settings.save_history).unwrap_or_else(|e| {
        report("let paired computers connect", Err(e));
        Direct::empty(&folder, settings.save_history)
    });
    let mut server = Server {
        history_id: new_history_id(),
        built,
        home,
        config,
        exe,
        settings,
        store,
        history,
        connections,
        tracker,
        follower,
        recorder,
        sampler,
        started,
        sampled: started,
        due: started + PRIMING_DELAY,
        connections_appended: started,
        connections_rewritten: started,
        last_hour: hour_of(now),
        samples: 0,
        latest: None,
        record: String::new(),
        measure: None,
        had_client: false,
        clients: Vec::new(),
        direct,
        quitting: false,
    };
    server.run(&listener, &signals);
    if server.settings.save_history {
        server.sync_connections();
        report("save connections", server.store.append_connections(&mut server.connections));
    }
    report("remove the socket", remove_if_exists(&socket));
    0
}

#[cfg(test)]
pub mod tests {
    use std::net::IpAddr;
    use std::thread::{self, JoinHandle};

    use serde_json::Value;

    use super::*;
    use crate::connections::Protocol;
    use crate::history::Minute;

    fn test_server(home: &Path, settings: Settings) -> Server {
        let folder = machine::data_dir(home);
        let started = Instant::now();
        Server {
            home: home.to_owned(),
            config: config_path(home),
            exe: PathBuf::from("/fake/spo2"),
            built: 1,
            history_id: new_history_id(),
            settings,
            store: Store::new(&folder),
            history: History::new(settings.history_hours),
            connections: Connections::new(settings.history_hours),
            tracker: Tracker::default(),
            follower: None,
            recorder: Recorder::new(Events::default()),
            sampler: Sampler::new(),
            started,
            sampled: started,
            due: started + PRIMING_DELAY,
            connections_appended: started,
            connections_rewritten: started,
            last_hour: hour_of(wall_secs()),
            samples: 0,
            latest: None,
            record: String::new(),
            measure: None,
            had_client: false,
            clients: Vec::new(),
            direct: Direct::empty(&folder, settings.save_history),
            quitting: false,
        }
    }

    /// Runs a server with history on in a thread, until a client tells it to quit.
    pub fn run_server(home: &Path, addresses: fn(bool) -> Vec<IpAddr>) -> JoinHandle<()> {
        let home = home.to_owned();
        let folder = machine::data_dir(&home);
        fs::create_dir_all(&folder).unwrap();
        let listener = listen(&folder.join("server.sock")).unwrap();
        thread::spawn(move || {
            let mut server = test_server(&home, Settings { interval_secs: 1, save_history: true, history_hours: 24 });
            server.direct = Direct::load(&folder, true).unwrap();
            server.direct.addresses = addresses;
            let now = wall_secs() / 60 * 60;
            server.history.minutes = [180, 120].map(|ago| Minute { at: now - ago, ..Minute::default() }).to_vec();
            let (signals, _writer) = UnixStream::pair().unwrap();
            server.run(&listener, &signals);
        })
    }

    #[test]
    fn history_id_is_unique_and_rotates_on_history_change() {
        let a = new_history_id();
        let b = new_history_id();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);

        let home = std::env::temp_dir().join(format!("spo2-serve-id-{}", std::process::id()));
        fs::create_dir_all(machine::data_dir(&home)).unwrap();
        let settings = Settings { interval_secs: 2, save_history: true, history_hours: 24 };
        let mut server = test_server(&home, settings);
        let first = server.history_id.clone();
        let now = wall_secs() / 60 * 60;
        server.history.minutes.push(Minute { at: now - 3 * 3600, ..Minute::default() });
        server.history.minutes.push(Minute { at: now - 60, ..Minute::default() });
        fs::write(&server.config, r#"{"save_history":true,"history_hours":1}"#).unwrap();
        server.reload();
        assert_ne!(server.history_id, first);
        assert!(server.hello().contains(&format!("\"history_id\":\"{}\"", server.history_id)));
        fs::remove_dir_all(home).ok();
    }

    #[test]
    fn connections_flood_answers_latest_at_most_once_a_second_and_respects_queue_limit() {
        let home = std::env::temp_dir().join(format!("spo2-serve-flood-{}", std::process::id()));
        fs::create_dir_all(machine::data_dir(&home)).unwrap();
        let settings = Settings { interval_secs: 1, save_history: false, history_hours: 24 };
        let mut server = test_server(&home, settings);
        let now = wall_secs();
        let hour = hour_of(now);
        // Seed enough rows so each answer is large (~150 KB); 512 answers would exceed MOST_WAITING (64 MB).
        for i in 0..1000u32 {
            server.connections.record(
                &format!("App{i}"),
                &format!("192.0.2.{}", i % 250),
                443 + (i % 100) as u16,
                Protocol::Tcp,
                1,
                1000,
                500,
                now,
            );
        }

        let (server_end, mut peer) = UnixStream::pair().unwrap();
        server_end.set_nonblocking(true).unwrap();
        peer.set_nonblocking(true).unwrap();
        server.clients.push(Client::new(Link::Local(server_end)));

        let drain_line = |server: &mut Server, peer: &mut UnixStream| -> String {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                server.clients[0].flush();
                match peer.read(&mut chunk) {
                    Ok(0) => panic!("peer EOF before newline"),
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if buf.ends_with(b"\n") {
                            return String::from_utf8(buf).unwrap();
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "timed out waiting for reply");
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(e) => panic!("read failed: {e}"),
                }
            }
        };

        // Flood 512 connections requests in one write.
        let mut flood = String::new();
        for i in 0..512u64 {
            let _ = writeln!(&mut flood, r#"{{"type":"connections","since":{}}}"#, hour.saturating_sub(i * 3600));
        }
        let latest_since = hour.saturating_sub(511 * 3600);
        let began = Instant::now();
        let mut written = 0;
        while written < flood.len() {
            match peer.write(&flood.as_bytes()[written..]) {
                Ok(n) => written += n,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    for msg in server.clients[0].receive() {
                        server.handle(0, msg);
                    }
                }
                Err(e) => panic!("write failed: {e}"),
            }
        }
        for msg in server.clients[0].receive() {
            server.handle(0, msg);
        }
        server.answer_connections();
        let elapsed = began.elapsed();
        assert!(elapsed < Duration::from_secs(1), "512 requests took {elapsed:?}");
        assert!(!server.clients[0].gone);
        assert!(server.clients[0].unsent.len() < MOST_WAITING);
        // Because the peer hasn't read yet, an unsent answer blocks further answers however long it takes.
        assert!(server.clients[0].connections_unsent > 0);
        server.clients[0].connections_sent_at = Some(Instant::now() - CONNECTIONS_PAUSE);
        server.handle(0, ClientMessage::Connections { since: hour });
        server.answer_connections();
        assert_eq!(server.clients[0].pending_connections, Some(hour));

        // Drain the first reply on the peer side and confirm it is the single latest answer.
        let line = drain_line(&mut server, &mut peer);
        let first: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(first["type"], "connections");
        assert_eq!(first["since"], latest_since);
        assert_eq!(first["connections"].as_array().unwrap().len(), 1000);

        // Once flushed and a second later, the pending request is answered.
        assert_eq!(server.clients[0].connections_unsent, 0);
        server.answer_connections();
        assert_eq!(server.clients[0].pending_connections, None);
        let line = drain_line(&mut server, &mut peer);
        let second: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(second["type"], "connections");
        assert_eq!(second["since"], hour);

        // A client may quit right after asking for something, such as to forget the saved history.
        peer.write_all(b"{\"type\":\"forget\"}\n").unwrap();
        drop(peer);
        server.clients[0].send("a sample it won't read\n");
        assert!(matches!(server.clients[0].receive()[..], [ClientMessage::Forget]));
        assert!(server.clients[0].gone);
        fs::remove_dir_all(home).ok();
    }
}
