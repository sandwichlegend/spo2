//! `spo2 serve`: samples the machine, keeps its history, and answers clients. See `docs/server.md`.
//!
//! One thread does it all: it waits in `poll` for a client, a signal or the next sample.

use std::collections::VecDeque;
use std::fmt::Display;
use std::fs::{self, OpenOptions, Permissions, TryLockError};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use crate::connections::{Connections, Tracker, hour_of};
use crate::direct::{self, Access};
use crate::history::{History, Store};
use crate::machine::{self, Follower, Sampler};
use crate::message::{ClientMessage, ServerMessage};
use crate::push::Pusher;
use crate::recorder::{Events, Recorder};
use crate::settings::{PRIVATE, Settings, config_path, home_dir, remove_if_exists, secs_of, wall_secs};
use crate::snapshot::Snapshot;

/// With nothing on screen, processes are ranked once in this many samples.
const IDLE_TASK_SAMPLES: u64 = 5;
/// How many samples a client's live graph shows.
const RECENT: usize = 120;
/// Clients that stop reading are dropped once this many bytes wait for them.
const MOST_WAITING: usize = 64 << 20;
const LONGEST_MESSAGE: usize = 1 << 20;
const IDLE_EXIT: Duration = Duration::from_secs(10);
/// Rates need two samples, so the first one only starts the clocks.
const PRIMING_DELAY: Duration = Duration::from_millis(500);
const CONNECTIONS_APPEND: Duration = Duration::from_secs(5 * 60);
const CONNECTIONS_REWRITE: Duration = Duration::from_secs(60 * 60);

/// Says what went wrong, and goes on.
pub fn report(what: &str, result: Result<(), impl Display>) {
    if let Err(e) = result {
        writeln!(io::stderr(), "spo2: can't {what}: {e}").ok();
    }
}

struct Client {
    stream: UnixStream,
    unread: Vec<u8>,
    unsent: Vec<u8>,
    watching: bool,
    gone: bool,
}

impl Client {
    /// Sends a line, or keeps what the client isn't ready for.
    fn send(&mut self, line: &str) {
        self.unsent.extend_from_slice(line.as_bytes());
        self.flush();
        self.gone |= self.unsent.len() >= MOST_WAITING;
    }

    fn flush(&mut self) {
        let mut sent = 0;
        while !self.gone && sent < self.unsent.len() {
            match self.stream.write(&self.unsent[sent..]) {
                Ok(n) => sent += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => self.gone = true,
            }
        }
        self.unsent.drain(..sent);
    }

    /// The whole lines that have come in.
    fn receive(&mut self) -> Vec<ClientMessage> {
        let mut buffer = [0; 4096];
        while !self.gone {
            match self.stream.read(&mut buffer) {
                Ok(0) => self.gone = true,
                Ok(n) => {
                    self.unread.extend_from_slice(&buffer[..n]);
                    self.gone |= self.unread.len() > LONGEST_MESSAGE;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => self.gone = true,
            }
        }
        let whole = self.unread.iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1);
        let lines: Vec<u8> = self.unread.drain(..whole).collect();
        lines.split(|&b| b == b'\n').filter_map(|line| serde_json::from_slice(line).ok()).collect()
    }
}

struct Server {
    home: PathBuf,
    config: PathBuf,
    exe: PathBuf,
    built: u64,
    power_step: Option<&'static str>,
    settings: Settings,
    store: Store,
    history: History,
    connections: Connections,
    tracker: Tracker,
    follower: Option<Follower>,
    direct: Option<direct::Listener>,
    pusher: Pusher,
    recorder: Recorder,
    sampler: Sampler,
    started: Instant,
    sampled: Instant,
    /// By the clock on the wall, as `Instant` stands still while the computer sleeps.
    sampled_at: u64,
    due: Instant,
    connections_appended: Instant,
    connections_rewritten: Instant,
    last_hour: u64,
    samples: u64,
    /// The last few samples, oldest first and evenly spaced. Never saved.
    recent: VecDeque<Snapshot>,
    /// The `record` message clients have.
    record: String,
    /// What the next sample does to the run: starts it, or stops it.
    measure: Option<bool>,
    had_client: bool,
    clients: Vec<Client>,
    quitting: bool,
}

impl Server {
    /// Without history to keep, there is no reason to stay once nobody listens.
    fn done(&self) -> bool {
        let unused = !self.settings.save_history && self.clients.is_empty();
        self.quitting || unused && (self.had_client || self.started.elapsed() >= IDLE_EXIT)
    }

    fn hello(&self) -> String {
        ServerMessage::Hello {
            protocol: 1,
            exe: &self.exe.to_string_lossy(),
            built: self.built,
            version: env!("CARGO_PKG_VERSION"),
            interval_secs: self.settings.interval_secs,
            history: self.settings.save_history,
            history_hours: self.settings.history_hours,
            power_step: self.power_step,
            follows: true,
            alerts: true,
        }
        .line()
    }

    fn broadcast(&mut self, line: &str) {
        for c in &mut self.clients {
            c.send(line);
        }
    }

    fn accept(&mut self, listener: &UnixListener) {
        while let Ok((stream, _)) = listener.accept() {
            if stream.set_nonblocking(true).is_err() {
                continue;
            }
            let mut c = Client { stream, unread: Vec::new(), unsent: Vec::new(), watching: false, gone: false };
            c.send(&self.hello());
            c.send(&ServerMessage::Minutes { minutes: &self.history.minutes }.line());
            c.send(&ServerMessage::record(&self.recorder.record()).line());
            let mut samples: Vec<_> = self.recent.iter().collect();
            if let Some(latest) = samples.pop() {
                if !samples.is_empty() {
                    c.send(&ServerMessage::Recent { samples }.line());
                }
                c.send(&ServerMessage::Sample(latest).line());
            }
            self.had_client = true;
            self.clients.push(c);
        }
    }

    /// Drops the recent samples, for a graph that can't go on from them, and takes a new one at once.
    fn start_over(&mut self) {
        self.recent.clear();
        self.due = Instant::now();
    }

    /// Starts over after time asleep or stalled, if it was longer than the app waits for a silent server.
    fn check_gap(&mut self) {
        let longest = (u64::from(self.settings.interval_secs) * 3).max(10);
        if !self.recent.is_empty() && wall_secs().saturating_sub(self.sampled_at) > longest {
            self.start_over();
        }
    }

    /// Keeps the port for paired computers open only while there are any, or a code to pair with.
    fn listen_direct(&mut self) {
        if !Access::load(&machine::data_dir(&self.home)).is_ok_and(|access| access.expects_anyone()) {
            self.direct = None;
        } else if self.direct.is_none() {
            self.direct = direct::Listener::open();
        }
    }

    fn sync_connections(&mut self) {
        if let Some(follower) = &mut self.follower {
            follower.poll(&mut self.tracker, &mut self.connections);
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
                self.sync_connections();
                self.connections.keep(self.settings.history_hours, wall_secs());
                let rows = self.connections.since(since);
                self.clients[client].send(&ServerMessage::Connections { since, connections: &rows }.line());
            }
            // Only a client knows that its user asked for that: `config.json` also says off when it was
            // damaged, or when a second copy of the app saved older settings.
            ClientMessage::Forget if !self.settings.save_history => report("delete the saved history", self.store.delete()),
            ClientMessage::Forget => {}
            ClientMessage::Quit => self.quitting = true,
        }
    }

    fn reload(&mut self) {
        let old = std::mem::replace(&mut self.settings, Settings::load(&self.config));
        let new = self.settings;
        if new.interval_secs != old.interval_secs {
            self.start_over();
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
        self.listen_direct();
        self.broadcast(&self.hello());
        if self.history.minutes.len() != count {
            self.broadcast(&ServerMessage::Minutes { minutes: &self.history.minutes }.line());
        }
    }

    fn tick(&mut self) {
        let with_tasks = self.clients.iter().any(|c| c.watching)
            || self.recorder.curious()
            || self.recent.is_empty()
            || self.samples.is_multiple_of(IDLE_TASK_SAMPLES);
        self.samples += 1;
        self.sync_connections();
        let net = self.follower.is_some().then(|| self.tracker.by_pid());
        let mut s = self.sampler.sample_with_net(with_tasks, net);
        if let Some(latest) = self.recent.back().filter(|_| !with_tasks).cloned() {
            (s.task_memory, s.top_cpu, s.top_memory, s.top_gpu, s.top_disk, s.top_network) =
                (latest.task_memory, latest.top_cpu, latest.top_memory, latest.top_gpu, latest.top_disk, latest.top_network);
        }

        let interval = Duration::from_secs(self.settings.interval_secs.into());
        let secs = self.sampled.elapsed().min(interval * 2).as_secs_f32();
        self.sampled = Instant::now();
        let now = wall_secs();
        self.sampled_at = now;
        let mut ended = self.recorder.add(&s, secs, now);
        let minute_done = self.history.add(&s, secs, now, |at| self.tracker.take_minute_apps(at));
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
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(s);
        if self.direct.is_some() {
            self.pusher.push(&machine::data_dir(&self.home), &self.recent, now);
            // The code may have expired.
            self.listen_direct();
        }
        // Time asleep or stalled is skipped, not caught up on.
        self.due = (self.due + interval).max(Instant::now() + interval / 2);
    }

    fn run(&mut self, listener: &UnixListener, signals: &UnixStream) {
        while !self.done() {
            let mut wake = self.due;
            if !self.settings.save_history && !self.had_client {
                wake = wake.min(self.started + IDLE_EXIT);
            }
            if let Some(net_wake) = self.follower.as_ref().and_then(Follower::next_wake) {
                wake = wake.min(net_wake);
            }
            let ready = |fd: &dyn AsRawFd, events| libc::pollfd { fd: fd.as_raw_fd(), events, revents: 0 };
            let direct_fd = self.direct.as_ref().map_or(-1, |d| d.socket.as_raw_fd());
            let net_fd = self.follower.as_ref().and_then(Follower::fd).unwrap_or(-1);
            let mut fds = vec![
                ready(signals, libc::POLLIN),
                ready(listener, libc::POLLIN),
                libc::pollfd { fd: net_fd, events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: direct_fd, events: libc::POLLIN, revents: 0 },
            ];
            fds.extend(self.clients.iter().map(|c| {
                ready(&c.stream, if c.unsent.is_empty() { libc::POLLIN } else { libc::POLLIN | libc::POLLOUT })
            }));
            // Rounded up, or the last millisecond would spin.
            let wait = wake.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as i32;
            // SAFETY: `fds` holds `fds.len()` descriptors, all open (or -1, which `poll` skips).
            let any_ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait) } > 0;
            // First, so that a client that comes just after the computer woke gets nothing from before.
            self.check_gap();
            if any_ready {
                if fds[0].revents != 0 {
                    return;
                }
                for (i, fd) in fds[4..].iter().enumerate() {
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
                if fds[3].revents != 0 && let Some(direct) = &self.direct {
                    direct.accept(&machine::data_dir(&self.home), direct::is_near);
                }
            }
            self.sync_connections();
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
    let primed = sampler.sample_with_net(true, follower.is_some().then(|| tracker.by_pid()));
    let started = Instant::now();
    let mut server = Server {
        built,
        power_step: machine::power_step_needed(&primed),
        home,
        config,
        exe,
        settings,
        store,
        history,
        connections,
        tracker,
        follower,
        direct: None,
        pusher: Pusher::default(),
        recorder,
        sampler,
        started,
        sampled: started,
        sampled_at: now,
        due: started + PRIMING_DELAY,
        connections_appended: started,
        connections_rewritten: started,
        last_hour: hour_of(now),
        samples: 0,
        recent: VecDeque::new(),
        record: String::new(),
        measure: None,
        had_client: false,
        clients: Vec::new(),
        quitting: false,
    };
    server.listen_direct();
    server.run(&listener, &signals);
    if server.settings.save_history {
        server.sync_connections();
        report("save connections", server.store.append_connections(&mut server.connections));
    }
    report("remove the socket", remove_if_exists(&socket));
    0
}
