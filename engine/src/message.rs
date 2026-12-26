//! Wire messages between `spo2 serve` and its clients. See `docs/server.md`.

use serde::{Deserialize, Serialize};

use crate::connections::ConnectionRow;
use crate::history::Minute;
use crate::pairing::Key;
use crate::recorder::{Record, Run, WireIncident};
use crate::remote::{Reach, RemoteRequest};
use crate::snapshot::Snapshot;

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ClientMessage {
    Watch { on: bool },
    Measure { on: bool },
    Reload,
    Connections { since: u64 },
    Forget,
    Quit,
    /// Asks for a pairing code.
    Pair {
        /// The only client that may use it.
        #[serde(rename = "for", default)]
        only: Option<Key>,
        #[serde(default)]
        lan: bool,
    },
    Unpair { name: String },
}

/// What a client that isn't on this computer may ask for. There is no other way from its words to a message.
impl From<RemoteRequest> for ClientMessage {
    fn from(request: RemoteRequest) -> Self {
        match request {
            RemoteRequest::Watch { on } => Self::Watch { on },
            RemoteRequest::Connections { since } => Self::Connections { since },
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerMessage<'a> {
    Hello {
        protocol: u32,
        exe: &'a str,
        built: u64,
        history_id: &'a str,
        /// Whether it would make a pairing code now. A server too old to pair doesn't say.
        pair: bool,
        #[serde(flatten, skip_serializing_if = "Option::is_none")]
        reach: Option<&'a Reach>,
    },
    Minutes {
        /// Set when older minutes were left out, as the client has them.
        #[serde(skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
        minutes: &'a [Minute],
    },
    Minute { minute: &'a Minute },
    Connections { since: u64, connections: &'a [ConnectionRow] },
    Record { incidents: &'a [WireIncident], runs: &'a [Run], run: Option<&'a Run> },
    Sample(&'a Snapshot),
    Code { code: &'a str, expires: u64 },
    Refused { why: &'a str },
    Paired { name: &'a str },
    Unpaired { name: &'a str },
    /// The code ended unused.
    Expired,
}

impl<'a> ServerMessage<'a> {
    pub fn record(r: &'a Record) -> Self { Self::Record { incidents: &r.incidents, runs: r.runs, run: r.run } }

    /// One line of JSON, its end included.
    pub fn line(&self) -> String { serde_json::to_string(self).expect("messages have string keys") + "\n" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::{Core, Interface, Task, Temp};

    #[test]
    fn a_sample_turns_nan_into_null_and_keeps_short_numbers() {
        let s = Snapshot {
            cpu_usage: 25.3,
            cores: vec![Core { kind: 'P', usage: 25.3, mhz: f32::NAN }],
            temps: vec![Temp { name: "P cores".into(), celsius: 44.5 }],
            interfaces: vec![Interface { name: "en0".into(), addresses: vec!["192.168.1.5".into()], down: f32::NAN, up: 80.0 }],
            top_disk: vec![Task {
                pid: 7,
                cpu: 1.5,
                memory: 1024,
                disk_read: 4096.0,
                disk_write: 0.0,
                net_down: f32::NAN,
                net_up: f32::NAN,
                name: "tar".into(),
            }],
            ..Snapshot::default()
        };
        let line = ServerMessage::Sample(&s).line();
        assert!(line.starts_with(r#"{"type":"sample","cpu_usage":25.3,"#) && line.ends_with("}\n"));
        assert!(line.contains(r#""cpu_temp":null"#) && line.contains(r#""memory_pressure_percent":null"#));
        assert!(line.contains(r#"{"kind":"P","usage":25.3,"mhz":null}"#));
        assert!(line.contains(r#""temps":[{"name":"P cores","celsius":44.5}]"#));
        assert!(line.contains(r#""interfaces":[{"name":"en0","addresses":["192.168.1.5"],"down":null,"up":80.0}]"#));
        assert!(line.contains(
            r#""top_disk":[{"pid":7,"cpu":1.5,"memory":1024,"disk_read":4096.0,"disk_write":0.0,"net_down":null,"net_up":null,"name":"tar"}]"#
        ));
    }

    #[test]
    fn unknown_fields_and_types_are_ignored() {
        let read = |line| serde_json::from_str::<ClientMessage>(line).ok();
        assert_eq!(read(r#"{"type":"watch","on":true,"extra":1}"#), Some(ClientMessage::Watch { on: true }));
        assert_eq!(read(r#"{"type":"connections","since":1800000000}"#), Some(ClientMessage::Connections { since: 1_800_000_000 }));
        assert_eq!(read(r#"{"type":"reload","extra":1}"#), Some(ClientMessage::Reload));
        assert_eq!(read(r#"{"type":"future"}"#), None);
    }

    #[test]
    fn connections_message_keeps_asked_since_and_row_shape() {
        use crate::connections::Protocol;
        let row = ConnectionRow {
            at: 1_800_000_000,
            app: "Dropbox".into(),
            remote: "162.125.6.1".into(),
            port: 443,
            protocol: Protocol::Tcp,
            count: 3,
            down: 18_230,
            up: 4_200,
            first: 1_800_000_012,
            last: 1_800_003_011,
        };
        let line = ServerMessage::Connections { since: 1_800_001_234, connections: &[row] }.line();
        assert_eq!(
            line,
            "{\"type\":\"connections\",\"since\":1800001234,\"connections\":[{\"at\":1800000000,\"app\":\"Dropbox\",\"remote\":\"162.125.6.1\",\"port\":443,\"protocol\":\"tcp\",\"count\":3,\"down\":18230,\"up\":4200,\"first\":1800000012,\"last\":1800003011}]}\n"
        );
    }
}
