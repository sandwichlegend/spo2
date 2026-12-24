//! Hourly connection rows and per-minute app traffic. See `docs/server.md`.

use std::collections::{BTreeMap, HashMap, HashSet};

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

/// Transport protocol of a connection, ordered to match JSON string sorting (`""`, `quic`, `tcp`, `udp`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum Protocol {
    #[serde(rename = "")]
    Unknown,
    #[serde(rename = "quic")]
    Quic,
    #[serde(rename = "tcp")]
    Tcp,
    #[serde(rename = "udp")]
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
        Self { at, app: String::new(), remote: String::new(), port: 0, protocol: Protocol::Unknown }
    }

    fn app_start(at: u64, app: &str) -> Self {
        Self { at, app: app.to_owned(), remote: String::new(), port: 0, protocol: Protocol::Unknown }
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

/// Resolved app name and optional process start timestamp (for same-tick pid reuse detection).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub app: String,
    pub start: Option<u64>,
}

/// One open socket reported under a process by `nettop`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocketReport {
    pub protocol: Protocol,
    /// Raw socket description (protocol + endpoints) to match the same socket across reports.
    pub key: String,
    /// Remote IP as text, or `""` when there is no single other end (such as unconnected UDP).
    pub remote: String,
    pub port: u16,
    pub down: u64,
    pub up: u64,
    pub loopback: bool,
}

/// One process block from a `nettop` report: process cumulative totals and its open sockets.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessReport {
    pub pid: i32,
    pub fallback_name: String,
    pub down: u64,
    pub up: u64,
    pub sockets: Vec<SocketReport>,
}

struct ProcState {
    app: String,
    fallback_name: String,
    start: Option<u64>,
    /// High-water mark of `nettop`'s cumulative process total in the current run.
    proc_total: Traffic,
    /// Cumulative non-loopback process growth counted since the run's baseline.
    proc_moved: Traffic,
    /// Cumulative bytes already recorded across all rows (sockets + unexplained) for this process.
    emitted: Traffic,
    /// High-water marks of currently open non-loopback sockets, keyed by `(key, occurrence)`.
    sockets: HashMap<(String, usize), Traffic>,
    /// High-water marks of currently open loopback sockets, subtracted from process totals.
    loopback_sockets: HashMap<(String, usize), Traffic>,
}

/// Turns periodic `nettop` reports into per-process cumulative totals, per-minute app rankings,
/// and hourly connection rows.
pub struct Tracker {
    need_baseline: bool,
    in_report: bool,
    seen_in_report: HashSet<i32>,
    run: HashMap<i32, ProcState>,
    by_pid: HashMap<i32, Traffic>,
    by_minute: BTreeMap<u64, HashMap<String, Traffic>>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            need_baseline: true,
            in_report: false,
            seen_in_report: HashSet::new(),
            run: HashMap::new(),
            by_pid: HashMap::new(),
            by_minute: BTreeMap::new(),
        }
    }
}

impl Tracker {
    /// Clears current-run baselines so the next `nettop` report establishes fresh baselines without
    /// losing accumulated `by_pid`, `by_minute`, or hourly connection data.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn reset_baseline(&mut self) {
        self.need_baseline = true;
        self.in_report = false;
        self.seen_in_report.clear();
        self.run.clear();
    }

    /// Marks the start of a new `nettop` report, finalizing the previous one.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn begin_report(&mut self) {
        if self.in_report {
            if self.need_baseline {
                self.need_baseline = false;
            } else {
                self.run.retain(|pid, _| self.seen_in_report.contains(pid));
            }
        }
        self.seen_in_report.clear();
        self.in_report = true;
    }

    /// Applies one complete process block from the current report.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn apply_process(
        &mut self,
        proc: &ProcessReport,
        now: u64,
        connections: &mut Connections,
        resolve: &mut impl FnMut(i32, &str) -> ProcessIdentity,
    ) {
        self.seen_in_report.insert(proc.pid);

        if self.need_baseline {
            let id = resolve(proc.pid, &proc.fallback_name);
            let mut sockets = HashMap::new();
            let mut loopback_sockets = HashMap::new();
            let mut occ: HashMap<&str, usize> = HashMap::new();
            for s in &proc.sockets {
                let n = occ.entry(s.key.as_str()).or_insert(0);
                let k = (s.key.clone(), *n);
                *n += 1;
                let t = Traffic { down: s.down, up: s.up };
                if s.loopback {
                    loopback_sockets.insert(k, t);
                } else {
                    sockets.insert(k, t);
                }
            }
            self.run.insert(
                proc.pid,
                ProcState {
                    app: id.app,
                    fallback_name: proc.fallback_name.clone(),
                    start: id.start,
                    proc_total: Traffic { down: proc.down, up: proc.up },
                    proc_moved: Traffic::default(),
                    emitted: Traffic::default(),
                    sockets,
                    loopback_sockets,
                },
            );
            return;
        }

        let mut resolved = None;
        if let Some(prev) = self.run.get(&proc.pid) {
            if prev.fallback_name != proc.fallback_name {
                self.run.remove(&proc.pid);
            } else if proc.down < prev.proc_total.down || proc.up < prev.proc_total.up {
                let id = resolve(proc.pid, &proc.fallback_name);
                if id.start.is_some() && prev.start.is_some() && id.start != prev.start {
                    self.run.remove(&proc.pid);
                    resolved = Some(id);
                }
            }
        }

        let state = self.run.entry(proc.pid).or_insert_with(|| {
            let id = resolved.unwrap_or_else(|| resolve(proc.pid, &proc.fallback_name));
            ProcState {
                app: id.app,
                fallback_name: proc.fallback_name.clone(),
                start: id.start,
                proc_total: Traffic::default(),
                proc_moved: Traffic::default(),
                emitted: Traffic::default(),
                sockets: HashMap::new(),
                loopback_sockets: HashMap::new(),
            }
        });

        let mut occ: HashMap<&str, usize> = HashMap::new();
        let keyed: Vec<((String, usize), &SocketReport)> = proc
            .sockets
            .iter()
            .map(|s| {
                let n = occ.entry(s.key.as_str()).or_insert(0);
                let k = (s.key.clone(), *n);
                *n += 1;
                (k, s)
            })
            .collect();

        let mut d_lo = Traffic::default();
        let mut next_loopback = HashMap::new();
        for (k, s) in keyed.iter().filter(|(_, s)| s.loopback) {
            let prev = state.loopback_sockets.get(k).copied().unwrap_or_default();
            d_lo.down += advance(s.down, prev.down);
            d_lo.up += advance(s.up, prev.up);
            next_loopback.insert(k.clone(), Traffic { down: prev.down.max(s.down), up: prev.up.max(s.up) });
        }
        state.loopback_sockets = next_loopback;

        let d_down = advance(proc.down, state.proc_total.down).saturating_sub(d_lo.down);
        let d_up = advance(proc.up, state.proc_total.up).saturating_sub(d_lo.up);
        state.proc_total.down = state.proc_total.down.max(proc.down);
        state.proc_total.up = state.proc_total.up.max(proc.up);
        state.proc_moved.down += d_down;
        state.proc_moved.up += d_up;

        if d_down > 0 || d_up > 0 {
            let p = self.by_pid.entry(proc.pid).or_default();
            p.down += d_down;
            p.up += d_up;
            let m = self.by_minute.entry(minute_of(now)).or_default().entry(state.app.clone()).or_default();
            m.down += d_down;
            m.up += d_up;
        }

        let mut next_sockets = HashMap::new();
        for (k, s) in keyed.into_iter().filter(|(_, s)| !s.loopback) {
            let existed = state.sockets.get(&k).copied();
            let prev = existed.unwrap_or_default();
            let raw_down = advance(s.down, prev.down);
            let raw_up = advance(s.up, prev.up);
            next_sockets.insert(k, Traffic { down: prev.down.max(s.down), up: prev.up.max(s.up) });

            let sd = raw_down.min(state.proc_moved.down.saturating_sub(state.emitted.down));
            let su = raw_up.min(state.proc_moved.up.saturating_sub(state.emitted.up));
            state.emitted.down += sd;
            state.emitted.up += su;

            let count = if existed.is_none() && !s.remote.is_empty() { 1 } else { 0 };
            if count > 0 || sd > 0 || su > 0 {
                connections.record(&state.app, &s.remote, s.port, s.protocol, count, sd, su, now);
            }
        }
        state.sockets = next_sockets;

        let un_down = state.proc_moved.down.saturating_sub(state.emitted.down);
        let un_up = state.proc_moved.up.saturating_sub(state.emitted.up);
        if un_down > 0 || un_up > 0 {
            state.emitted.down += un_down;
            state.emitted.up += un_up;
            connections.record(&state.app, "", 0, Protocol::Unknown, 0, un_down, un_up, now);
        }
    }

    /// Cumulative non-loopback bytes per pid since the tracker started, including closed sockets.
    pub fn by_pid(&self) -> &HashMap<i32, Traffic> { &self.by_pid }

    /// Drops cumulative totals for pids that have exited and are no longer in the current run.
    pub fn prune_pids(&mut self, is_alive: impl Fn(i32) -> bool) {
        self.by_pid.retain(|&pid, _| is_alive(pid) || self.run.contains_key(&pid));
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

    fn resolve_plain(_: i32, name: &str) -> ProcessIdentity {
        ProcessIdentity { app: name.to_owned(), start: Some(100) }
    }

    fn apply_all(
        t: &mut Tracker,
        c: &mut Connections,
        now: u64,
        procs: &[ProcessReport],
        mut resolve: impl FnMut(i32, &str) -> ProcessIdentity,
    ) {
        t.begin_report();
        for p in procs {
            t.apply_process(p, now, c, &mut resolve);
        }
    }

    fn sock(protocol: Protocol, key: &str, remote: &str, port: u16, down: u64, up: u64) -> SocketReport {
        SocketReport { protocol, key: key.into(), remote: remote.into(), port, down, up, loopback: false }
    }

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
        c.record("a", "1.1.1.1", 80, Protocol::Quic, 1, 10, 0, HOUR + 3605);
        c.record("a", "", 0, Protocol::Unknown, 0, 10, 0, HOUR + 3605);

        // Asking mid-way through hour 1 includes all of hour 1, not hour 0.
        let rows = c.since(HOUR + 4500);
        let keys: Vec<_> = rows.iter().map(|r| (r.at, r.app.as_str(), r.remote.as_str(), r.port, r.protocol)).collect();
        assert_eq!(
            keys,
            [
                (HOUR + 3600, "a", "", 0, Protocol::Unknown),
                (HOUR + 3600, "a", "1.1.1.1", 80, Protocol::Quic),
                (HOUR + 3600, "a", "1.1.1.1", 80, Protocol::Tcp),
                (HOUR + 3600, "a", "1.1.1.1", 80, Protocol::Udp),
                (HOUR + 3600, "a", "1.1.1.1", 443, Protocol::Tcp),
            ]
        );
    }

    #[test]
    fn first_report_and_restart_set_baselines_without_counting_old_traffic() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        let base = [ProcessReport {
            pid: 10,
            fallback_name: "Safari".into(),
            down: 50_000,
            up: 10_000,
            sockets: vec![sock(Protocol::Tcp, "tcp4 192.168.1.5:50000<->93.184.216.34:443", "93.184.216.34", 443, 50_000, 10_000)],
        }];
        apply_all(&mut t, &mut c, HOUR + 1, &base, resolve_plain);
        assert!(c.is_empty() && t.by_pid().is_empty());

        let next = [ProcessReport {
            pid: 10,
            fallback_name: "Safari".into(),
            down: 56_000,
            up: 11_200,
            sockets: vec![sock(Protocol::Tcp, "tcp4 192.168.1.5:50000<->93.184.216.34:443", "93.184.216.34", 443, 56_000, 11_200)],
        }];
        apply_all(&mut t, &mut c, HOUR + 20, &next, resolve_plain);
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

        // After a nettop restart, the first report sets fresh baselines without re-counting.
        t.reset_baseline();
        let after_restart = [ProcessReport {
            pid: 10,
            fallback_name: "Safari".into(),
            down: 70_000,
            up: 15_000,
            sockets: vec![sock(Protocol::Tcp, "tcp4 192.168.1.5:50000<->93.184.216.34:443", "93.184.216.34", 443, 70_000, 15_000)],
        }];
        apply_all(&mut t, &mut c, HOUR + 30, &after_restart, resolve_plain);
        assert_eq!(t.by_pid().get(&10), Some(&Traffic { down: 6_000, up: 1_200 }));

        let after_restart_2 = [ProcessReport {
            pid: 10,
            fallback_name: "Safari".into(),
            down: 72_000,
            up: 15_500,
            sockets: vec![sock(Protocol::Tcp, "tcp4 192.168.1.5:50000<->93.184.216.34:443", "93.184.216.34", 443, 72_000, 15_500)],
        }];
        apply_all(&mut t, &mut c, HOUR + 32, &after_restart_2, resolve_plain);
        assert_eq!(t.by_pid().get(&10), Some(&Traffic { down: 8_000, up: 1_700 }));
        assert_eq!(c.all()[0].down, 8_000);
    }

    #[test]
    fn unexplained_bytes_capture_closed_sockets_and_stay_monotonic_under_jitter() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        // Empty baseline report.
        apply_all(&mut t, &mut c, HOUR, &[], resolve_plain);

        // New short-lived download: 6,036,647 total, 6,015,611 on open TCP, 21,036 unexplained.
        let r1 = [ProcessReport {
            pid: 20333,
            fallback_name: "dlslow".into(),
            down: 6_036_647,
            up: 65_443,
            sockets: vec![sock(
                Protocol::Tcp,
                "tcp6 2606::1.52720<->2606:4700:7::da.443",
                "2606:4700:7::da",
                443,
                6_015_611,
                48_131,
            )],
        }];
        apply_all(&mut t, &mut c, HOUR + 2, &r1, resolve_plain);

        // Connection closes while process total remains listed -> must add 0 unexplained bytes.
        let r2 = [ProcessReport { pid: 20333, fallback_name: "dlslow".into(), down: 6_036_647, up: 65_443, sockets: vec![] }];
        apply_all(&mut t, &mut c, HOUR + 4, &r2, resolve_plain);

        let rows = c.all();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].remote.as_str(), rows[0].protocol, rows[0].count, rows[0].down, rows[0].up), ("", Protocol::Unknown, 0, 21_036, 17_312));
        assert_eq!((rows[1].remote.as_str(), rows[1].protocol, rows[1].count, rows[1].down, rows[1].up), ("2606:4700:7::da", Protocol::Tcp, 1, 6_015_611, 48_131));
        assert_eq!(rows.iter().map(|r| r.down).sum::<u64>(), 6_036_647);
        assert_eq!(rows.iter().map(|r| r.up).sum::<u64>(), 65_443);

        // Jitter: process leads socket by 200 in one report, then socket catches up by 200 in the next.
        let j1 = [ProcessReport {
            pid: 99,
            fallback_name: "app".into(),
            down: 500,
            up: 0,
            sockets: vec![sock(Protocol::Tcp, "tcp4 a:1<->1.1.1.1:443", "1.1.1.1", 443, 300, 0)],
        }];
        let j2 = [ProcessReport {
            pid: 99,
            fallback_name: "app".into(),
            down: 500,
            up: 0,
            sockets: vec![sock(Protocol::Tcp, "tcp4 a:1<->1.1.1.1:443", "1.1.1.1", 443, 500, 0)],
        }];
        apply_all(&mut t, &mut c, HOUR + 6, &j1, resolve_plain);
        apply_all(&mut t, &mut c, HOUR + 8, &j2, resolve_plain);
        let app_down: u64 = c.all().iter().filter(|r| r.app == "app").map(|r| r.down).sum();
        assert_eq!(app_down, 500);
        assert_eq!(t.by_pid().get(&99), Some(&Traffic { down: 500, up: 0 }));
    }

    #[test]
    fn backwards_counters_and_reused_pids_are_distinguished() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        apply_all(&mut t, &mut c, HOUR, &[], resolve_plain);

        // Same process whose counter drops from 5000 to 3000 then rises to 5500 -> total 5500.
        let s1 = [ProcessReport {
            pid: 42,
            fallback_name: "curl".into(),
            down: 5_000,
            up: 500,
            sockets: vec![sock(Protocol::Tcp, "tcp4 a:1<->1.1.1.1:443", "1.1.1.1", 443, 5_000, 500)],
        }];
        let s2 = [ProcessReport {
            pid: 42,
            fallback_name: "curl".into(),
            down: 3_000,
            up: 600,
            sockets: vec![sock(Protocol::Tcp, "tcp4 a:1<->1.1.1.1:443", "1.1.1.1", 443, 3_000, 600)],
        }];
        let s3 = [ProcessReport {
            pid: 42,
            fallback_name: "curl".into(),
            down: 5_500,
            up: 600,
            sockets: vec![sock(Protocol::Tcp, "tcp4 a:1<->1.1.1.1:443", "1.1.1.1", 443, 5_500, 600)],
        }];
        apply_all(&mut t, &mut c, HOUR + 1, &s1, resolve_plain);
        apply_all(&mut t, &mut c, HOUR + 2, &s2, resolve_plain);
        apply_all(&mut t, &mut c, HOUR + 3, &s3, resolve_plain);
        assert_eq!(t.by_pid().get(&42), Some(&Traffic { down: 5_500, up: 600 }));

        // Pid 42 is reused immediately by a new process (different start time) with 2000 bytes -> counted from 0.
        let reused = [ProcessReport {
            pid: 42,
            fallback_name: "curl".into(),
            down: 2_000,
            up: 100,
            sockets: vec![sock(Protocol::Tcp, "tcp4 a:2<->1.1.1.1:443", "1.1.1.1", 443, 2_000, 100)],
        }];
        apply_all(&mut t, &mut c, HOUR + 4, &reused, |_, name| ProcessIdentity { app: name.into(), start: Some(200) });
        assert_eq!(t.by_pid().get(&42), Some(&Traffic { down: 7_500, up: 700 }));
        let row = c.all().into_iter().find(|r| r.remote == "1.1.1.1").unwrap();
        assert_eq!((row.count, row.down, row.up), (2, 7_500, 700));
    }

    #[test]
    fn duplicate_udp_sockets_and_unconnected_zero_byte_sockets() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        // Mirrors Browser Helper .2702 having two identical `udp4 *:5353<->*:*` rows.
        let r0 = [ProcessReport {
            pid: 2702,
            fallback_name: "Browser Helper ".into(),
            down: 20_000,
            up: 0,
            sockets: vec![
                sock(Protocol::Udp, "udp4 *:5353<->*:*", "", 0, 10_000, 0),
                sock(Protocol::Udp, "udp4 *:5353<->*:*", "", 0, 10_000, 0),
            ],
        }];
        let r1 = [ProcessReport {
            pid: 2702,
            fallback_name: "Browser Helper ".into(),
            down: 23_152,
            up: 0,
            sockets: vec![
                sock(Protocol::Udp, "udp4 *:5353<->*:*", "", 0, 11_576, 0),
                sock(Protocol::Udp, "udp4 *:5353<->*:*", "", 0, 11_576, 0),
            ],
        }];
        let resolve_dia = |_: i32, _: &str| ProcessIdentity { app: "Dia".into(), start: Some(1) };
        apply_all(&mut t, &mut c, HOUR + 1, &r0, resolve_dia);
        apply_all(&mut t, &mut c, HOUR + 3, &r1, resolve_dia);
        assert_eq!(
            c.all(),
            [ConnectionRow {
                at: HOUR,
                app: "Dia".into(),
                remote: String::new(),
                port: 0,
                protocol: Protocol::Udp,
                count: 0,
                down: 3_152,
                up: 0,
                first: HOUR + 3,
                last: HOUR + 3,
            }]
        );
    }

    #[test]
    fn minute_apps_keeps_top_five_over_one_kb() {
        let mut t = Tracker::default();
        let mut c = Connections::new(24);
        apply_all(&mut t, &mut c, HOUR, &[], resolve_plain);
        let mut procs = vec![ProcessReport { pid: 1, fallback_name: "tiny".into(), down: 1023, up: 0, sockets: vec![] }];
        for i in 1..=6u64 {
            procs.push(ProcessReport {
                pid: 10 + i as i32,
                fallback_name: format!("app{i}"),
                down: i * 6_000,
                up: 0,
                sockets: vec![],
            });
        }
        apply_all(&mut t, &mut c, HOUR + 1, &procs, resolve_plain);
        let apps = t.take_minute_apps(HOUR);
        assert_eq!(apps.len(), 5);
        let names: Vec<_> = apps.iter().map(|a| (a.name.as_str(), a.down)).collect();
        assert_eq!(names, [("app6", 600.0), ("app5", 500.0), ("app4", 400.0), ("app3", 300.0), ("app2", 200.0)]);
    }
}
