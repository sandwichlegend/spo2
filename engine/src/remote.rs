//! The remote wire protocol shared by `spo2 stream --history` and direct connections:
//! what a remote client receives from a server, and which messages it may send.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ssh::PROTOCOL;

/// Static and settings metadata included in a remote `hello`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteInfo {
    pub power_step: Option<&'static str>,
    pub interval_secs: u32,
    pub history: bool,
    pub history_hours: u32,
}

/// Where a listening server can be reached without SSH.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reach {
    pub port: u16,
    pub addresses: Vec<String>,
    /// Stays the same when a network hands out new addresses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_name: Option<String>,
}

/// First message sent to a remote client. Never includes `exe` or `built`.
#[derive(Serialize)]
#[serde(tag = "type", rename = "hello")]
pub struct RemoteHello<'a> {
    pub protocol: u32,
    pub version: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power_step: Option<&'static str>,
    pub interval_secs: u32,
    pub history: bool,
    pub history_hours: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_id: Option<&'a str>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub reach: Option<&'a Reach>,
}

impl<'a> RemoteHello<'a> {
    pub fn new(info: RemoteInfo, history_id: Option<&'a str>, reach: Option<&'a Reach>) -> Self {
        Self {
            protocol: PROTOCOL,
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            power_step: info.power_step,
            interval_secs: info.interval_secs,
            history: info.history,
            history_hours: info.history_hours,
            history_id,
            reach,
        }
    }

    pub fn line(&self) -> String { serde_json::to_string(self).expect("hello has string keys") + "\n" }
}

/// The only messages a remote client may send to a server.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RemoteRequest {
    Watch { on: bool },
    Connections { since: u64 },
}

impl RemoteRequest {
    pub fn parse(line: &str) -> Option<Self> { serde_json::from_str(line).ok() }

    pub fn line(&self) -> String { serde_json::to_string(self).expect("requests have string keys") + "\n" }
}

/// The first line from a direct client.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Opening {
    Open {
        #[serde(flatten)]
        resume: Resume,
        /// What the client calls itself. Kept when it pairs.
        #[serde(default)]
        name: String,
    },
}

/// What a reconnecting client already holds, to ask for only the gap.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Resume {
    pub since: Option<u64>,
    pub history_id: Option<String>,
}

/// Turns lines from local `server.sock` into what a remote client receives.
pub struct Relay {
    info: RemoteInfo,
    resume: Resume,
    server_history_id: Option<String>,
    reach: Option<Reach>,
    greeted: bool,
    sent_first_minutes: bool,
}

#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(default)]
    history_id: Option<String>,
    #[serde(flatten)]
    reach: Option<Reach>,
}

#[derive(Deserialize)]
struct MinutesIn {
    #[serde(default)]
    minutes: Vec<Value>,
}

#[derive(Serialize)]
struct ResumedMinutes<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    since: u64,
    minutes: &'a [Value],
}

impl Relay {
    pub fn new(info: RemoteInfo, resume: Resume) -> Self {
        Self { info, resume, server_history_id: None, reach: None, greeted: false, sent_first_minutes: false }
    }

    fn hello(&self) -> String {
        RemoteHello::new(self.info, self.server_history_id.as_deref(), self.reach.as_ref()).line()
    }

    /// Takes in the server's current settings. The `hello` that tells the client, if they changed.
    pub fn update(&mut self, info: RemoteInfo) -> Option<String> {
        let changed = self.info != info;
        self.info = info;
        (changed && self.greeted).then(|| self.hello())
    }

    /// Translates one JSON line from `server.sock` into a line (ending with `\n`) for a remote client.
    pub fn translate(&mut self, line: &str) -> Option<String> {
        let env: Envelope<'_> = serde_json::from_str(line).ok()?;
        match env.kind {
            "hello" => {
                (self.greeted, self.server_history_id, self.reach) = (true, env.history_id, env.reach);
                Some(self.hello())
            }
            "minutes" => {
                let first = !self.sent_first_minutes;
                self.sent_first_minutes = true;
                if first
                    && let (Some(since), Some(want), Some(have)) = (
                        self.resume.since,
                        self.resume.history_id.as_deref(),
                        self.server_history_id.as_deref(),
                    )
                    && want == have
                {
                    let parsed: MinutesIn = serde_json::from_str(line).ok()?;
                    let kept: Vec<Value> = parsed
                        .minutes
                        .into_iter()
                        .filter(|m| m.get("at").and_then(Value::as_u64).is_some_and(|at| at >= since))
                        .collect();
                    let out = ResumedMinutes { kind: "minutes", since, minutes: &kept };
                    return Some(serde_json::to_string(&out).expect("minutes have string keys") + "\n");
                }
                Some(format!("{line}\n"))
            }
            "minute" | "record" | "connections" | "sample" => Some(format!("{line}\n")),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn info(history: bool) -> RemoteInfo {
        RemoteInfo { power_step: None, interval_secs: 5, history, history_hours: 72 }
    }

    #[test]
    fn remote_hello_omits_exe_and_built_and_carries_settings_and_history_id() {
        let mut relay = Relay::new(info(true), Resume::default());
        let out = relay
            .translate(r#"{"type":"hello","protocol":1,"exe":"/Users/secret/spo2","built":123,"history_id":"abc123","pair":true,"port":47762,"addresses":["192.168.1.5"],"local_name":"box.local"}"#)
            .unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["type"], "hello");
        assert_eq!(v["protocol"], PROTOCOL);
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(v["os"], std::env::consts::OS);
        assert_eq!(v["arch"], std::env::consts::ARCH);
        assert_eq!(v["interval_secs"], 5);
        assert_eq!(v["history"], true);
        assert_eq!(v["history_hours"], 72);
        assert_eq!(v["history_id"], "abc123");
        assert_eq!((&v["port"], &v["addresses"], &v["local_name"]), (&json!(47762), &json!(["192.168.1.5"]), &json!("box.local")));
        assert!(v.get("exe").is_none());
        assert!(v.get("built").is_none());
        assert!(v.get("power_step").is_none());
    }

    #[test]
    fn first_minutes_resumes_only_when_history_id_matches_and_subsequent_minutes_replace_all() {
        let minutes = json!({
            "type": "minutes",
            "minutes": [{"at": 60, "cpu": 10.0}, {"at": 120, "cpu": 20.0}, {"at": 180, "cpu": 30.0}]
        })
        .to_string();

        // Matching history_id: first minutes carries `since` and only minutes >= since.
        let mut relay = Relay::new(info(true), Resume { since: Some(120), history_id: Some("id-1".into()) });
        relay.translate(r#"{"type":"hello","protocol":1,"exe":"/x","built":1,"history_id":"id-1"}"#);
        let first: Value = serde_json::from_str(&relay.translate(&minutes).unwrap()).unwrap();
        assert_eq!(first["since"], 120);
        let ats: Vec<u64> = first["minutes"].as_array().unwrap().iter().map(|m| m["at"].as_u64().unwrap()).collect();
        assert_eq!(ats, [120, 180]);

        // A later `minutes` broadcast (from reload) has no `since` and sends all minutes.
        let later: Value = serde_json::from_str(&relay.translate(&minutes).unwrap()).unwrap();
        assert!(later.get("since").is_none());
        assert_eq!(later["minutes"].as_array().unwrap().len(), 3);

        // Mismatched history_id: sends all minutes without `since`.
        let mut mismatch = Relay::new(info(true), Resume { since: Some(120), history_id: Some("old-id".into()) });
        mismatch.translate(r#"{"type":"hello","protocol":1,"exe":"/x","built":1,"history_id":"new-id"}"#);
        let full: Value = serde_json::from_str(&mismatch.translate(&minutes).unwrap()).unwrap();
        assert!(full.get("since").is_none());
        assert_eq!(full["minutes"].as_array().unwrap().len(), 3);

        // Older `spo2 serve` without history_id: relays in full without `since`, and remote hello omits history_id.
        let mut older = Relay::new(info(true), Resume { since: Some(120), history_id: Some("old-id".into()) });
        let hello: Value = serde_json::from_str(
            &older.translate(r#"{"type":"hello","protocol":1,"exe":"/x","built":1}"#).unwrap(),
        )
        .unwrap();
        assert!(hello.get("history_id").is_none());
        let full: Value = serde_json::from_str(&older.translate(&minutes).unwrap()).unwrap();
        assert!(full.get("since").is_none());
        assert_eq!(full["minutes"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn remote_requests_allow_only_watch_and_connections() {
        assert_eq!(RemoteRequest::parse(r#"{"type":"watch","on":true}"#), Some(RemoteRequest::Watch { on: true }));
        assert_eq!(
            RemoteRequest::parse(r#"{"type":"connections","since":1800000000}"#),
            Some(RemoteRequest::Connections { since: 1_800_000_000 })
        );
        for blocked in [
            r#"{"type":"measure","on":true}"#,
            r#"{"type":"reload"}"#,
            r#"{"type":"forget"}"#,
            r#"{"type":"quit"}"#,
            r#"{"type":"pair"}"#,
            "not json",
        ] {
            assert_eq!(RemoteRequest::parse(blocked), None, "{blocked}");
        }
    }

    #[test]
    fn relay_passes_allowed_server_messages_and_drops_unknown_ones() {
        let mut relay = Relay::new(info(true), Resume::default());
        for line in [
            r#"{"type":"minute","minute":{"at":60}}"#,
            r#"{"type":"record","incidents":[],"runs":[],"run":null}"#,
            r#"{"type":"connections","since":0,"connections":[]}"#,
            r#"{"type":"sample","cpu_usage":12.0}"#,
        ] {
            assert_eq!(relay.translate(line).as_deref(), Some(format!("{line}\n").as_str()));
        }
        assert_eq!(relay.translate(r#"{"type":"internal_only"}"#), None);
        assert_eq!(relay.translate("not json"), None);
    }
}
