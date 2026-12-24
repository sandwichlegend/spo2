//! Wire messages between `spo2 serve` and its clients. See `docs/server.md`.

use serde::{Deserialize, Serialize};

use crate::history::Minute;
use crate::recorder::{Record, Run, WireIncident};
use crate::snapshot::Snapshot;

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ClientMessage {
    Watch { on: bool },
    Measure { on: bool },
    Reload,
    Forget,
    Quit,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerMessage<'a> {
    Hello { protocol: u32, exe: &'a str, built: u64 },
    Minutes { minutes: &'a [Minute] },
    Minute { minute: &'a Minute },
    Record { incidents: &'a [WireIncident], runs: &'a [Run], run: Option<&'a Run> },
    Sample(&'a Snapshot),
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
        assert!(line.contains(r#""cpu_temp":null"#) && line.contains(r#"{"kind":"P","usage":25.3,"mhz":null}"#));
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
        assert_eq!(read(r#"{"type":"reload","extra":1}"#), Some(ClientMessage::Reload));
        assert_eq!(read(r#"{"type":"future"}"#), None);
    }
}
