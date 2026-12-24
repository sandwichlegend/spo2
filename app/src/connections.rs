//! Hourly per-app network connections, as sent by the server and summed for the Network page.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Deserializer};

use crate::frame::{hours, storage};

/// What one app exchanged with one server in one hour.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Connection {
    /// When the hour began, in seconds since 1970. A multiple of 3600.
    #[serde(deserialize_with = "or_default")]
    pub at: u64,
    #[serde(deserialize_with = "or_default")]
    pub app: String,
    /// IP address, or empty for traffic with no single peer.
    #[serde(deserialize_with = "or_default")]
    pub remote: String,
    #[serde(deserialize_with = "or_default")]
    pub port: u16,
    #[serde(deserialize_with = "or_default")]
    pub protocol: String,
    #[serde(deserialize_with = "or_default")]
    pub count: u64,
    /// Bytes, whole numbers.
    #[serde(deserialize_with = "or_default")]
    pub down: u64,
    #[serde(deserialize_with = "or_default")]
    pub up: u64,
    /// When the app first and last connected to it or exchanged bytes with it, in seconds since 1970.
    #[serde(deserialize_with = "or_default")]
    pub first: u64,
    #[serde(deserialize_with = "or_default")]
    pub last: u64,
}

fn or_default<'de, T: Default + Deserialize<'de>, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

/// How far back the Apps section looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    /// The current hour and the one before it.
    Hour,
    #[default]
    Day,
    /// Everything kept by `history_hours`.
    All,
}

impl Period {
    /// Choices that fit within `history_hours`, without duplicating `24 hours` and `All`.
    pub fn available(history_hours: u32) -> Vec<Period> {
        match history_hours {
            0..=2 => vec![Period::All],
            3..24 => vec![Period::Hour, Period::All],
            24 => vec![Period::Hour, Period::Day],
            _ => vec![Period::Hour, Period::Day, Period::All],
        }
    }

    /// Clamps `self` to a choice offered for `history_hours`.
    pub fn clamp(self, history_hours: u32) -> Period {
        let choices = Self::available(history_hours);
        if choices.contains(&self) {
            return self;
        }
        match self {
            Period::Day => Period::All,
            Period::All if history_hours == 24 => Period::Day,
            _ => *choices.last().unwrap_or(&Period::All),
        }
    }

    /// Short wording for a segmented control. Rows are hourly, so `Hour` is honest about spanning 1 to 2 hours.
    pub fn label(self) -> &'static str {
        match self {
            Period::Hour => "1–2 hours",
            Period::Day => "24 hours",
            Period::All => "All",
        }
    }

    /// Full accessible description for the choice.
    pub fn describe(self, history_hours: u32) -> String {
        match self {
            Period::Hour => "Current and previous hour".into(),
            Period::Day => "Last 24 hours".into(),
            Period::All => format!("All {}", hours(history_hours)),
        }
    }

    /// Start of the earliest hour included in this period, in seconds since 1970.
    pub fn since(self, now_secs: u64, history_hours: u32) -> u64 {
        let hour = now_secs / 3600 * 3600;
        let back = match self.clamp(history_hours) {
            Period::Hour => 1,
            Period::Day => 24,
            Period::All => u64::from(history_hours),
        };
        hour.saturating_sub(back * 3600)
    }
}

/// One server endpoint summed across the chosen period.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerSummary {
    pub remote: String,
    pub port: u16,
    pub protocol: String,
    pub count: u64,
    pub down: u64,
    pub up: u64,
    pub first: u64,
    pub last: u64,
}

impl ServerSummary {
    pub fn total(&self) -> u64 { self.down.saturating_add(self.up) }

    /// Address and port in words, with a common port name when helpful, or "Other traffic" when empty.
    pub fn address(&self) -> String {
        if self.remote.is_empty() {
            return "Other traffic".into();
        }
        let base = if self.port == 0 {
            self.remote.clone()
        } else if self.remote.contains(':') {
            format!("[{}]:{}", self.remote, self.port)
        } else {
            format!("{}:{}", self.remote, self.port)
        };
        match port_name(self.port) {
            Some(word) => format!("{base} {word}"),
            None => base,
        }
    }
}

/// One app's total traffic and servers across the chosen period.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSummary {
    pub name: String,
    /// Distinct non-empty server addresses contacted.
    pub server_count: usize,
    pub down: u64,
    pub up: u64,
    pub servers: Vec<ServerSummary>,
}

impl AppSummary {
    pub fn total(&self) -> u64 { self.down.saturating_add(self.up) }

    pub fn server_words(&self) -> String {
        match self.server_count {
            0 => "–".into(),
            1 => "1 server".into(),
            n => format!("{n} servers"),
        }
    }
}

/// Common ports named after their number where that helps a reader.
pub fn port_name(port: u16) -> Option<&'static str> {
    match port {
        22 => Some("SSH"),
        53 => Some("DNS"),
        80 => Some("HTTP"),
        443 => Some("HTTPS"),
        5223 => Some("Apple Push"),
        _ => None,
    }
}

/// Whole bytes in decimal units, showing exact bytes below 1 KB so small exchanges aren't read as zero.
pub fn traffic(bytes: u64) -> String {
    if bytes < 1000 { format!("{bytes} B") } else { storage(bytes) }
}

/// Sums hourly `rows` from `since` onwards into apps and their servers, most traffic first.
pub fn summarize(rows: &[Connection], since: u64) -> Vec<AppSummary> {
    type Key = (String, u16, String);
    struct AppAcc {
        down: u64,
        up: u64,
        remotes: HashSet<String>,
        servers: HashMap<Key, ServerSummary>,
    }

    let mut by_app: HashMap<String, AppAcc> = HashMap::new();
    for row in rows.iter().filter(|r| r.at >= since) {
        let app_name = if row.app.is_empty() { "Unknown".to_owned() } else { row.app.clone() };
        let acc = by_app.entry(app_name).or_insert_with(|| AppAcc {
            down: 0,
            up: 0,
            remotes: HashSet::new(),
            servers: HashMap::new(),
        });
        acc.down = acc.down.saturating_add(row.down);
        acc.up = acc.up.saturating_add(row.up);
        if !row.remote.is_empty() {
            acc.remotes.insert(row.remote.clone());
        }
        let key = (row.remote.clone(), row.port, row.protocol.clone());
        acc.servers
            .entry(key)
            .and_modify(|s| {
                s.count = s.count.saturating_add(row.count);
                s.down = s.down.saturating_add(row.down);
                s.up = s.up.saturating_add(row.up);
                s.first = match (s.first, row.first) {
                    (0, b) => b,
                    (a, 0) => a,
                    (a, b) => a.min(b),
                };
                s.last = s.last.max(row.last);
            })
            .or_insert_with(|| ServerSummary {
                remote: row.remote.clone(),
                port: row.port,
                protocol: row.protocol.clone(),
                count: row.count,
                down: row.down,
                up: row.up,
                first: row.first,
                last: row.last,
            });
    }

    let mut apps: Vec<AppSummary> = by_app
        .into_iter()
        .map(|(name, acc)| {
            let mut servers: Vec<ServerSummary> = acc.servers.into_values().collect();
            servers.sort_by(|a, b| {
                b.total()
                    .cmp(&a.total())
                    .then_with(|| a.remote.is_empty().cmp(&b.remote.is_empty()))
                    .then_with(|| a.remote.cmp(&b.remote))
                    .then_with(|| a.port.cmp(&b.port))
                    .then_with(|| a.protocol.cmp(&b.protocol))
            });
            AppSummary { name, server_count: acc.remotes.len(), down: acc.down, up: acc.up, servers }
        })
        .collect();
    apps.sort_by(|a, b| b.total().cmp(&a.total()).then_with(|| a.name.cmp(&b.name)));
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(at: u64, app: &str, remote: &str, port: u16, protocol: &str, down: u64, up: u64, first: u64, last: u64) -> Connection {
        Connection {
            at,
            app: app.into(),
            remote: remote.into(),
            port,
            protocol: protocol.into(),
            count: 1,
            down,
            up,
            first,
            last,
        }
    }

    #[test]
    fn sums_rows_across_hours_and_sorts_by_total_traffic() {
        let h = 1_800_000_000;
        let rows = vec![
            // Older than cutoff: must be excluded.
            row(h - 7200, "Xcode", "17.0.0.1", 443, "tcp", 999_999, 0, h - 7100, h - 7000),
            // Safari in two hours to the same server: summed, earliest first and latest last.
            row(h - 3600, "Safari", "1.1.1.1", 443, "tcp", 2_000, 500, h - 3500, h - 3000),
            row(h, "Safari", "1.1.1.1", 443, "tcp", 3_000, 1_000, h + 10, h + 90),
            // Same IP on a second port counts as 1 distinct server address, 2 endpoint rows.
            row(h, "Safari", "1.1.1.1", 80, "tcp", 500, 100, h + 20, h + 30),
            // Empty remote is Other traffic and does not add to server_count.
            row(h, "Safari", "", 0, "udp", 400, 100, h + 5, h + 60),
            // Dropbox moved more total bytes than Safari, mostly upload.
            row(h, "Dropbox", "162.125.6.1", 443, "tcp", 1_000, 8_000, h + 12, h + 40),
            row(h, "Dropbox", "162.125.6.2", 443, "tcp", 200, 100, h + 15, h + 25),
        ];

        let apps = summarize(&rows, h - 3600);
        assert_eq!(apps.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Dropbox", "Safari"]);

        let dropbox = &apps[0];
        assert_eq!((dropbox.server_count, dropbox.down, dropbox.up), (2, 1_200, 8_100));
        assert_eq!(dropbox.servers[0].remote, "162.125.6.1");
        assert_eq!(dropbox.servers[1].remote, "162.125.6.2");

        let safari = &apps[1];
        assert_eq!((safari.server_count, safari.down, safari.up), (1, 5_900, 1_700));
        assert_eq!(safari.servers.len(), 3);
        assert_eq!(safari.servers[0].remote, "1.1.1.1");
        assert_eq!(safari.servers[0].port, 443);
        assert_eq!((safari.servers[0].count, safari.servers[0].down, safari.servers[0].up), (2, 5_000, 1_500));
        assert_eq!((safari.servers[0].first, safari.servers[0].last), (h - 3500, h + 90));
        assert_eq!(safari.servers[1].port, 80);
        assert_eq!(safari.servers[2].address(), "Other traffic");
    }

    #[test]
    fn period_choices_hide_spans_longer_than_history_hours() {
        assert_eq!(Period::available(1), [Period::All]);
        assert_eq!(Period::available(6), [Period::Hour, Period::All]);
        assert_eq!(Period::available(24), [Period::Hour, Period::Day]);
        assert_eq!(Period::available(72), [Period::Hour, Period::Day, Period::All]);
        assert_eq!(Period::available(168), [Period::Hour, Period::Day, Period::All]);

        assert_eq!(Period::Day.clamp(6), Period::All);
        assert_eq!(Period::All.clamp(24), Period::Day);
        assert_eq!(Period::Hour.clamp(1), Period::All);
    }

    #[test]
    fn period_since_aligns_to_hours() {
        let hour = 1_800_000_000;
        let now = hour + 1_845;
        // Last 1-2 hours includes the current hour and the one before it.
        assert_eq!(Period::Hour.since(now, 24), hour - 3600);
        assert_eq!(Period::Day.since(now, 24), hour - 24 * 3600);
        assert_eq!(Period::All.since(now, 72), hour - 72 * 3600);
        assert_eq!(Period::Day.since(now, 6), hour - 6 * 3600);
    }

    #[test]
    fn formats_common_ports_ipv6_and_other_traffic() {
        let mk = |remote: &str, port| ServerSummary {
            remote: remote.into(),
            port,
            protocol: "tcp".into(),
            count: 1,
            down: 0,
            up: 0,
            first: 0,
            last: 0,
        };
        assert_eq!(mk("162.125.6.1", 443).address(), "162.125.6.1:443 HTTPS");
        assert_eq!(mk("93.184.216.34", 80).address(), "93.184.216.34:80 HTTP");
        assert_eq!(mk("1.1.1.1", 53).address(), "1.1.1.1:53 DNS");
        assert_eq!(mk("10.0.0.5", 22).address(), "10.0.0.5:22 SSH");
        assert_eq!(mk("17.57.144.2", 5223).address(), "17.57.144.2:5223 Apple Push");
        assert_eq!(mk("10.0.0.5", 8443).address(), "10.0.0.5:8443");
        assert_eq!(
            mk("2606:2800:0220:0001:0248:1893:25c8:1946", 443).address(),
            "[2606:2800:0220:0001:0248:1893:25c8:1946]:443 HTTPS"
        );
        assert_eq!(mk("", 0).address(), "Other traffic");
    }

    #[test]
    fn connection_decodes_with_missing_null_and_unknown_fields() {
        let full: Connection = serde_json::from_str(
            r#"{"at":1800000000,"app":"Dropbox","remote":"162.125.6.1","port":443,"protocol":"tcp","count":3,"down":18230,"up":4200,"first":1800000012,"last":1800003011,"future":true}"#,
        )
        .unwrap();
        assert_eq!(full.app, "Dropbox");
        assert_eq!((full.port, full.down, full.up), (443, 18230, 4200));

        let partial: Connection = serde_json::from_str(r#"{"app":null,"down":null,"extra":123}"#).unwrap();
        assert_eq!(partial, Connection::default());
    }
}
