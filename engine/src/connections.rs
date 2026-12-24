//! Hourly connection rows and per-minute app traffic. See `docs/server.md`.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::decode::{Traffic, advance};
use crate::history::{minute_of, tenth};

/// Most distinct rows one app keeps in one hour before new destinations overflow to `("", 0)`.
pub const MAX_ROWS_PER_APP_HOUR: usize = 200;
/// Most rows kept in memory and on disk, dropping whole hours from the oldest.
pub const MAX_ROWS: usize = 50_000;
/// Most apps named in one minute's `apps` list.
const TOP_MINUTE_APPS: usize = 5;
/// An app that moved less than this in a minute is left out of `Minute.apps`.
const MIN_APP_BYTES: u64 = 1024;

/// Transport protocol of a connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Tcp,
    Udp,
}

/// One app's network rates over a minute, as stored in `Minute.apps`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AppTraffic {
    pub name: String,
    pub down: f32,
    pub up: f32,
}

/// One row of the `connections` message and `connections.jsonl`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ConnectionRow {
    pub at: u64,
    pub app: String,
    pub remote: String,
    pub port: u16,
    pub protocol: Protocol,
    pub count: u64,
    pub down: u64,
    pub up: u64,
    pub first: u64,
    pub last: u64,
}

/// Field order matches the sort order in `docs/server.md`: `at`, `app`, `remote`, `port`, `protocol`.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct RowKey {
    at: u64,
    app: String,
    remote: String,
    port: u16,
    protocol: Protocol,
}

impl RowKey {
    fn hour_start(at: u64) -> Self {
        Self { at, app: String::new(), remote: String::new(), port: 0, protocol: Protocol::Tcp }
    }

    fn app_start(at: u64, app: &str) -> Self {
        Self { at, app: app.to_owned(), remote: String::new(), port: 0, protocol: Protocol::Tcp }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RowCounts {
    count: u64,
    down: u64,
    up: u64,
    first: u64,
    last: u64,
}

impl RowCounts {
    fn merge(&mut self, other: Self) {
        self.count += other.count;
        self.down += other.down;
        self.up += other.up;
        self.first = self.first.min(other.first);
        self.last = self.last.max(other.last);
    }
}

fn to_row(key: &RowKey, c: RowCounts) -> ConnectionRow {
    ConnectionRow {
        at: key.at,
        app: key.app.clone(),
        remote: key.remote.clone(),
        port: key.port,
        protocol: key.protocol,
        count: c.count,
        down: c.down,
        up: c.up,
        first: c.first,
        last: c.last,
    }
}

pub fn hour_of(unix_secs: u64) -> u64 { unix_secs / 3600 * 3600 }

/// Hourly connection rows kept in memory, together with the deltas gained since the last append.
pub struct Connections {
    rows: BTreeMap<RowKey, RowCounts>,
    pending: BTreeMap<RowKey, RowCounts>,
    secs: u64,
}

impl Connections {
    pub fn new(hours: u32) -> Self {
        Self { rows: BTreeMap::new(), pending: BTreeMap::new(), secs: u64::from(hours) * 3600 }
    }

    pub fn is_empty(&self) -> bool { self.rows.is_empty() }

    pub fn has_pending(&self) -> bool { !self.pending.is_empty() }

    /// Changes how far back it goes, and forgets what is older.
    pub fn keep(&mut self, hours: u32, now: u64) {
        self.secs = u64::from(hours) * 3600;
        let last = hour_of(now);
        self.rows.retain(|k, _| k.at.saturating_add(self.secs) > last);
        self.pending.retain(|k, _| k.at.saturating_add(self.secs) > last);
    }

    /// Adds one connection update into the hour `now` falls in.
    #[allow(clippy::too_many_arguments)]
    pub fn record(&mut self, app: &str, remote: &str, port: u16, protocol: Protocol, count: u64, down: u64, up: u64, now: u64) {
        if count == 0 && down == 0 && up == 0 {
            return;
        }
        let at = hour_of(now);
        let port = if remote.is_empty() { 0 } else { port };
        if remote.is_empty() && down == 0 && up == 0 {
            return;
        }
        let mut key = RowKey { at, app: app.to_owned(), remote: remote.to_owned(), port, protocol };
        if !key.remote.is_empty() && !self.rows.contains_key(&key) {
            let count_for_app = self
                .rows
                .range(RowKey::app_start(at, app)..)
                .take_while(|(k, _)| k.at == at && k.app == app)
                .filter(|(k, _)| !k.remote.is_empty())
                .count();
            if count_for_app >= MAX_ROWS_PER_APP_HOUR {
                key.remote.clear();
                key.port = 0;
            }
        }
        let delta = RowCounts { count, down, up, first: now, last: now };
        self.rows.entry(key.clone()).and_modify(|c| c.merge(delta)).or_insert(delta);
        self.pending.entry(key).and_modify(|c| c.merge(delta)).or_insert(delta);
        self.enforce_cap();
    }

    /// Merges one row read from `connections.jsonl`. Caller invokes `finish_load` once done.
    pub fn load_row(&mut self, row: ConnectionRow, now: u64) {
        let last = hour_of(now);
        if row.at > last || row.at.saturating_add(self.secs) <= last {
            return;
        }
        if row.remote.is_empty() && row.down == 0 && row.up == 0 && row.count == 0 {
            return;
        }
        let port = if row.remote.is_empty() { 0 } else { row.port };
        let key = RowKey { at: row.at, app: row.app, remote: row.remote, port, protocol: row.protocol };
        let counts = RowCounts { count: row.count, down: row.down, up: row.up, first: row.first, last: row.last };
        self.rows.entry(key).and_modify(|c| c.merge(counts)).or_insert(counts);
    }

    pub fn finish_load(&mut self) { self.enforce_cap(); }

    /// Rows from the hour `since` falls in up to now, sorted as specified in `docs/server.md`.
    pub fn since(&self, since: u64) -> Vec<ConnectionRow> {
        let start = RowKey::hour_start(hour_of(since));
        self.rows.range(start..).map(|(k, &c)| to_row(k, c)).collect()
    }

    pub fn all(&self) -> Vec<ConnectionRow> { self.rows.iter().map(|(k, &c)| to_row(k, c)).collect() }

    pub fn pending(&self) -> Vec<ConnectionRow> { self.pending.iter().map(|(k, &c)| to_row(k, c)).collect() }

    pub fn clear_pending(&mut self) { self.pending.clear(); }

    fn enforce_cap(&mut self) {
        while self.rows.len() > MAX_ROWS {
            let Some(oldest) = self.rows.keys().next().map(|k| k.at) else { break };
            let next = RowKey::hour_start(oldest.saturating_add(1));
            self.rows = self.rows.split_off(&next);
            self.pending = self.pending.split_off(&next);
        }
    }
}

/// One update for a tracked connection, from the platform follower.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionUpdate {
    /// Opaque id unique to a live socket.
    pub id: u64,
    pub pid: i32,
    pub app: String,
    pub protocol: Protocol,
    /// Remote IP as text, or `""` when there is no single remote end (such as unconnected UDP).
    pub remote: String,
    pub port: u16,
    /// Cumulative bytes received and sent over the connection's whole life.
    pub down: u64,
    pub up: u64,
    /// Already open before the follower started: first update only sets the baseline.
    pub pre_existing: bool,
    /// Loopback traffic or a listening socket that must not count.
    pub ignored: bool,
    /// Wall clock seconds since 1970.
    pub now: u64,
}

/// What the platform follower hands to `Tracker`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Update(ConnectionUpdate),
    Removed { id: u64 },
}

struct Live {
    pid: i32,
    app: String,
    protocol: Protocol,
    remote: String,
    port: u16,
    down: u64,
    up: u64,
    counted: bool,
    pre_existing: bool,
    ignored: bool,
}

/// Turns raw connection events into per-process cumulative totals, per-minute app rankings, and
/// hourly connection rows.
#[derive(Default)]
pub struct Tracker {
    live: HashMap<u64, Live>,
    by_pid: HashMap<i32, Traffic>,
    by_minute: BTreeMap<u64, HashMap<String, Traffic>>,
}

impl Tracker {
    pub fn apply(&mut self, event: Event, connections: &mut Connections) {
        let u = match event {
            Event::Update(u) => u,
            Event::Removed { id } => {
                self.live.remove(&id);
                return;
            }
        };
        let first_time = !self.live.contains_key(&u.id);
        let live = self.live.entry(u.id).or_insert_with(|| Live {
            pid: u.pid,
            app: u.app.clone(),
            protocol: u.protocol,
            remote: u.remote.clone(),
            port: if u.remote.is_empty() { 0 } else { u.port },
            down: if u.pre_existing { u.down } else { 0 },
            up: if u.pre_existing { u.up } else { 0 },
            counted: u.pre_existing,
            pre_existing: u.pre_existing,
            ignored: u.ignored,
        });
        live.ignored |= u.ignored;
        if !u.app.is_empty() && live.app.is_empty() {
            live.app = u.app;
        }
        if !u.remote.is_empty() {
            live.remote = u.remote;
            live.port = u.port;
        }
        let drx = advance(u.down, live.down);
        let dtx = advance(u.up, live.up);
        live.down = live.down.max(u.down);
        live.up = live.up.max(u.up);
        if live.ignored || (first_time && live.pre_existing) {
            return;
        }
        let moved = drx > 0 || dtx > 0;
        if moved {
            let p = self.by_pid.entry(live.pid).or_default();
            p.down += drx;
            p.up += dtx;
            let m = self.by_minute.entry(minute_of(u.now)).or_default().entry(live.app.clone()).or_default();
            m.down += drx;
            m.up += dtx;
        }
        let count = if !live.counted && (!live.remote.is_empty() || moved) {
            live.counted = true;
            1
        } else {
            0
        };
        if count > 0 || moved {
            connections.record(&live.app, &live.remote, live.port, live.protocol, count, drx, dtx, u.now);
        }
    }

    /// Cumulative non-loopback bytes per pid since the tracker started, including closed sockets.
    pub fn by_pid(&self) -> &HashMap<i32, Traffic> { &self.by_pid }

    /// Drops cumulative totals for pids that have exited and have no open connections.
    pub fn prune_pids(&mut self, is_alive: impl Fn(i32) -> bool) {
        self.by_pid.retain(|&pid, _| is_alive(pid) || self.live.values().any(|l| l.pid == pid));
    }

    /// The five apps that moved the most in `minute_at`, dropping anything older.
    pub fn take_minute_apps(&mut self, minute_at: u64) -> Vec<AppTraffic> {
        let later = self.by_minute.split_off(&minute_at.saturating_add(1));
        let ended = self.by_minute.remove(&minute_at);
        self.by_minute = later;
        let Some(by_app) = ended else { return Vec::new() };
        let mut ranked: Vec<(&str, Traffic)> = by_app
            .iter()
            .filter(|(_, t)| t.down + t.up >= MIN_APP_BYTES)
            .map(|(name, &t)| (name.as_str(), t))
            .collect();
        ranked.sort_by(|a, b| (b.1.down + b.1.up).cmp(&(a.1.down + a.1.up)).then_with(|| a.0.cmp(b.0)));
        ranked.truncate(TOP_MINUTE_APPS);
        ranked
            .into_iter()
            .map(|(name, t)| AppTraffic {
                name: name.to_owned(),
                down: tenth((t.down as f64 / 60.0) as f32),
                up: tenth((t.up as f64 / 60.0) as f32),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 1_800_000_000;

    #[test]
    fn rows_past_200_per_app_per_hour_overflow_by_protocol() {
        let mut c = Connections::new(24);
        for i in 0..205u16 {
            let ip = format!("10.0.{}.{}", i / 256, i % 256);
            c.record("Chrome", &ip, 443, Protocol::Tcp, 1, 100, 10, HOUR + u64::from(i));
        }
        // Existing destination still goes to its own row.
        c.record("Chrome", "10.0.0.5", 443, Protocol::Tcp, 1, 50, 5, HOUR + 300);
        // New UDP destination also overflows into its own protocol row.
        c.record("Chrome", "8.8.8.8", 53, Protocol::Udp, 1, 200, 30, HOUR + 301);
        // Another app in the same hour has its own 200-row budget.
        c.record("Safari", "1.1.1.1", 443, Protocol::Tcp, 1, 500, 50, HOUR + 302);

        let all = c.all();
        let chrome: Vec<_> = all.iter().filter(|r| r.app == "Chrome").collect();
        // 200 specific + 1 tcp overflow + 1 udp overflow.
        assert_eq!(chrome.len(), 202);
        let tcp_over = chrome.iter().find(|r| r.remote.is_empty() && r.protocol == Protocol::Tcp).unwrap();
        assert_eq!((tcp_over.port, tcp_over.count, tcp_over.down, tcp_over.up), (0, 5, 500, 50));
        assert_eq!((tcp_over.first, tcp_over.last), (HOUR + 200, HOUR + 204));
        let udp_over = chrome.iter().find(|r| r.remote.is_empty() && r.protocol == Protocol::Udp).unwrap();
        assert_eq!((udp_over.port, udp_over.count, udp_over.down, udp_over.up), (0, 1, 200, 30));
        let kept = chrome.iter().find(|r| r.remote == "10.0.0.5").unwrap();
        assert_eq!((kept.count, kept.down, kept.up), (2, 150, 15));
        assert!(all.iter().any(|r| r.app == "Safari" && r.remote == "1.1.1.1"));
    }

    #[test]
    fn exceeding_50000_rows_drops_whole_oldest_hours() {
        let mut c = Connections::new(24);
        // Put 30,000 rows in hour 0 and 20,001 rows in hour 1 -> hour 0 must be dropped completely.
        for h in 0..2u64 {
            let need = if h == 0 { 30_000 } else { 20_001 };
            let at = HOUR + h * 3600;
            for i in 0..need {
                let app = format!("app{:03}", i / 200);
                let row = ConnectionRow {
                    at,
                    app,
                    remote: format!("10.0.0.{}", i % 200),
                    port: 443,
                    protocol: Protocol::Tcp,
                    count: 1,
                    down: 10,
                    up: 0,
                    first: at,
                    last: at,
                };
                c.load_row(row, at);
            }
        }
        c.finish_load();
        let all = c.all();
        assert_eq!(all.len(), 20_001);
        assert!(all.iter().all(|r| r.at == HOUR + 3600));
    }

    #[test]
    fn since_rounds_down_to_the_hour_and_preserves_sort_order() {
        let mut c = Connections::new(24);
        c.record("b", "2.2.2.2", 80, Protocol::Udp, 1, 10, 0, HOUR + 5);
        c.record("a", "1.1.1.1", 443, Protocol::Tcp, 1, 10, 0, HOUR + 3605);
        c.record("a", "1.1.1.1", 80, Protocol::Udp, 1, 10, 0, HOUR + 3605);
        c.record("a", "1.1.1.1", 80, Protocol::Tcp, 1, 10, 0, HOUR + 3605);

        // Asking mid-way through hour 1 includes all of hour 1, not hour 0.
        let rows = c.since(HOUR + 4500);
        let keys: Vec<_> = rows.iter().map(|r| (r.at, r.app.as_str(), r.remote.as_str(), r.port, r.protocol)).collect();
        assert_eq!(
            keys,
            [
                (HOUR + 3600, "a", "1.1.1.1", 80, Protocol::Tcp),
                (HOUR + 3600, "a", "1.1.1.1", 80, Protocol::Udp),
                (HOUR + 3600, "a", "1.1.1.1", 443, Protocol::Tcp),
            ]
        );
    }

    fn update(id: u64, app: &str, remote: &str, port: u16, down: u64, up: u64, now: u64) -> Event {
        Event::Update(ConnectionUpdate {
            id,
            pid: 42,
            app: app.into(),
            protocol: Protocol::Tcp,
            remote: remote.into(),
            port,
            down,
            up,
            pre_existing: false,
            ignored: false,
            now,
        })
    }

    #[test]
    fn connection_open_before_start_counts_only_later_bytes_and_no_open_count() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        t.apply(
            Event::Update(ConnectionUpdate {
                id: 1,
                pid: 10,
                app: "Safari".into(),
                protocol: Protocol::Tcp,
                remote: "93.184.216.34".into(),
                port: 443,
                down: 50_000,
                up: 10_000,
                pre_existing: true,
                ignored: false,
                now: HOUR + 1,
            }),
            &mut c,
        );
        assert!(c.is_empty());
        assert!(t.by_pid().is_empty());

        t.apply(
            Event::Update(ConnectionUpdate {
                id: 1,
                pid: 10,
                app: "Safari".into(),
                protocol: Protocol::Tcp,
                remote: "93.184.216.34".into(),
                port: 443,
                down: 56_000,
                up: 11_200,
                pre_existing: true,
                ignored: false,
                now: HOUR + 20,
            }),
            &mut c,
        );
        assert_eq!(t.by_pid().get(&10), Some(&Traffic { down: 6_000, up: 1_200 }));
        assert_eq!(
            c.all(),
            [ConnectionRow {
                at: HOUR,
                app: "Safari".into(),
                remote: "93.184.216.34".into(),
                port: 443,
                protocol: Protocol::Tcp,
                count: 0,
                down: 6_000,
                up: 1_200,
                first: HOUR + 20,
                last: HOUR + 20,
            }]
        );
    }

    #[test]
    fn short_lived_connections_count_in_pid_totals_minutes_and_hours() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        for i in 0..40u64 {
            t.apply(update(100 + i, "Python", "198.51.100.1", 8080, 200_000, 2, HOUR + 10), &mut c);
            t.apply(Event::Removed { id: 100 + i }, &mut c);
        }
        assert_eq!(t.by_pid().get(&42), Some(&Traffic { down: 8_000_000, up: 80 }));
        let rows = c.all();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].count, rows[0].down, rows[0].up), (40, 8_000_000, 80));
        let apps = t.take_minute_apps(HOUR);
        assert_eq!(apps, [AppTraffic { name: "Python".into(), down: 133_333.3, up: 1.3 }]);
    }

    #[test]
    fn connection_crossing_an_hour_adds_bytes_without_count_in_the_new_hour() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        t.apply(update(7, "Dropbox", "162.125.6.1", 443, 1_000, 200, HOUR + 3590), &mut c);
        t.apply(update(7, "Dropbox", "162.125.6.1", 443, 4_500, 700, HOUR + 3610), &mut c);
        // Idle in hour 2 adds no row.
        t.apply(update(7, "Dropbox", "162.125.6.1", 443, 4_500, 700, HOUR + 7210), &mut c);
        let rows = c.all();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].at, rows[0].count, rows[0].down, rows[0].up), (HOUR, 1, 1_000, 200));
        assert_eq!((rows[1].at, rows[1].count, rows[1].down, rows[1].up), (HOUR + 3600, 0, 3_500, 500));
    }

    #[test]
    fn backwards_counter_adds_zero_and_does_not_double_count() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        t.apply(update(9, "curl", "1.1.1.1", 443, 5_000, 500, HOUR + 1), &mut c);
        t.apply(update(9, "curl", "1.1.1.1", 443, 3_000, 600, HOUR + 2), &mut c);
        t.apply(update(9, "curl", "1.1.1.1", 443, 5_500, 600, HOUR + 3), &mut c);
        assert_eq!(t.by_pid().get(&42), Some(&Traffic { down: 5_500, up: 600 }));
        let rows = c.all();
        assert_eq!((rows[0].count, rows[0].down, rows[0].up), (1, 5_500, 600));
    }

    #[test]
    fn loopback_listening_and_idle_unconnected_sockets_are_ignored() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        // Listening socket, later closed with empty remote.
        t.apply(
            Event::Update(ConnectionUpdate {
                id: 1,
                pid: 1,
                app: "sshd".into(),
                protocol: Protocol::Tcp,
                remote: String::new(),
                port: 0,
                down: 0,
                up: 0,
                pre_existing: false,
                ignored: true,
                now: HOUR + 1,
            }),
            &mut c,
        );
        t.apply(update(1, "sshd", "", 0, 0, 0, HOUR + 2), &mut c);
        t.apply(Event::Removed { id: 1 }, &mut c);
        // Loopback socket.
        t.apply(
            Event::Update(ConnectionUpdate {
                id: 2,
                pid: 2,
                app: "t3".into(),
                protocol: Protocol::Tcp,
                remote: "127.0.0.1".into(),
                port: 3773,
                down: 100_000,
                up: 100_000,
                pre_existing: false,
                ignored: true,
                now: HOUR + 3,
            }),
            &mut c,
        );
        // Unconnected UDP with 0 bytes is omitted until bytes move.
        t.apply(
            Event::Update(ConnectionUpdate {
                id: 3,
                pid: 3,
                app: "mDNSResponder".into(),
                protocol: Protocol::Udp,
                remote: String::new(),
                port: 0,
                down: 0,
                up: 0,
                pre_existing: false,
                ignored: false,
                now: HOUR + 4,
            }),
            &mut c,
        );
        assert!(c.is_empty() && t.by_pid().is_empty());

        // Once the unconnected UDP socket sends bytes, it appears with remote "" and port 0.
        t.apply(
            Event::Update(ConnectionUpdate {
                id: 3,
                pid: 3,
                app: "mDNSResponder".into(),
                protocol: Protocol::Udp,
                remote: String::new(),
                port: 0,
                down: 0,
                up: 2_048,
                pre_existing: false,
                ignored: false,
                now: HOUR + 5,
            }),
            &mut c,
        );
        assert_eq!(
            c.all(),
            [ConnectionRow {
                at: HOUR,
                app: "mDNSResponder".into(),
                remote: String::new(),
                port: 0,
                protocol: Protocol::Udp,
                count: 1,
                down: 0,
                up: 2_048,
                first: HOUR + 5,
                last: HOUR + 5,
            }]
        );
    }

    #[test]
    fn minute_apps_keeps_top_five_over_one_kb() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        // Below 1 KB cutoff -> excluded.
        t.apply(update(1, "tiny", "1.1.1.1", 443, 1023, 0, HOUR + 1), &mut c);
        for i in 1..=6u64 {
            t.apply(update(10 + i, &format!("app{i}"), "1.1.1.1", 443, i * 6_000, 0, HOUR + 1), &mut c);
        }
        let apps = t.take_minute_apps(HOUR);
        assert_eq!(apps.len(), 5);
        let names: Vec<_> = apps.iter().map(|a| (a.name.as_str(), a.down)).collect();
        assert_eq!(names, [("app6", 600.0), ("app5", 500.0), ("app4", 400.0), ("app3", 300.0), ("app2", 200.0)]);
    }
}
