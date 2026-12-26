//! Remote server state fed by remote protocol messages, independent of what carried them
//! (SSH today, direct connections later). Never writes to disk.

use std::collections::VecDeque;
use std::sync::Arc;

use serde::{Deserialize, Deserializer};

use crate::connections::Connection;
use crate::engine::Snapshot;
use crate::frame::{Frame, HISTORY};
use crate::history::Minute;
use crate::recorder::Record;
use crate::ssh::Hello;

fn or_default<'de, T: Default + Deserialize<'de>, D: Deserializer<'de>>(from: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

/// One message received from a remote server.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RemoteMessage {
    Hello(Hello),
    Minutes {
        #[serde(default)]
        since: Option<u64>,
        #[serde(default)]
        minutes: Vec<Minute>,
    },
    Minute {
        minute: Minute,
    },
    Connections {
        #[serde(default, deserialize_with = "or_default")]
        since: u64,
        #[serde(default, deserialize_with = "or_default")]
        connections: Vec<Connection>,
    },
    Record(Record),
    Sample(Box<Snapshot>),
    #[serde(other)]
    Other,
}

/// What [`RemoteState::apply`] did.
pub enum Applied {
    Hello(Hello),
    Sample,
    Minute,
    Updated,
    Ignored,
}

/// A remote server's in-memory readings and history. Live samples clear on disconnect;
/// saved minutes and recorder events stay in memory so reconnects only fetch the gap.
pub struct RemoteState {
    past: VecDeque<Arc<Snapshot>>,
    minutes: Arc<Vec<Minute>>,
    record: Record,
    connections: Option<Arc<Vec<Connection>>>,
    asked_connections_since: Option<u64>,
    history_id: Option<String>,
    pub interval_secs: u32,
    pub saves_history: Option<bool>,
    pub history_hours: u32,
    pub os: Option<String>,
}

impl Default for RemoteState {
    fn default() -> Self {
        Self {
            past: VecDeque::new(),
            minutes: Arc::default(),
            record: Record::default(),
            connections: None,
            asked_connections_since: None,
            history_id: None,
            interval_secs: 2,
            saves_history: None,
            history_hours: 24,
            os: None,
        }
    }
}

impl RemoteState {
    /// Arguments `(since, history_id)` to ask for only the gap on reconnect, if we can resume.
    pub fn resume_args(&self) -> Option<(u64, &str)> {
        let id = self.history_id.as_deref()?;
        let last = self.minutes.last()?;
        Some((last.at.saturating_add(60), id))
    }

    /// Clears live samples on disconnect while keeping minutes and recorder events in memory.
    pub fn on_disconnect(&mut self) {
        self.past.clear();
        self.asked_connections_since = None;
    }

    pub fn mark_connections_asked(&mut self, since: u64) { self.asked_connections_since = Some(since); }

    pub fn apply(&mut self, msg: RemoteMessage) -> Applied {
        match msg {
            RemoteMessage::Hello(hello) => {
                if let Some(interval) = hello.interval_secs {
                    let clamped = interval.clamp(1, 60);
                    if clamped != self.interval_secs {
                        self.past.clear();
                    }
                    self.interval_secs = clamped;
                }
                if let Some(hours) = hello.history_hours {
                    self.history_hours = hours.clamp(1, 30 * 24);
                }
                self.saves_history = hello.history;
                if !hello.os.is_empty() {
                    self.os = Some(hello.os.clone());
                } else if !hello.system.os.is_empty() {
                    self.os = Some(hello.system.os.to_ascii_lowercase());
                }
                // Minutes from another history can't be added to, even if this stream ends before sending its own.
                if hello.history_id.is_none() || hello.history_id != self.history_id {
                    self.minutes = Arc::default();
                    self.record = Record::default();
                    self.connections = None;
                    self.history_id = hello.history_id.clone();
                }
                Applied::Hello(hello)
            }
            RemoteMessage::Minutes { since, minutes } => {
                match since {
                    Some(cutoff) => {
                        let list = Arc::make_mut(&mut self.minutes);
                        list.retain(|m| m.at < cutoff);
                        list.extend(minutes);
                        if let Some(last_at) = list.last().map(|m| m.at) {
                            let secs = u64::from(self.history_hours) * 3600;
                            list.retain(|m| m.at + secs > last_at);
                        }
                    }
                    None => self.minutes = Arc::new(minutes),
                }
                Applied::Updated
            }
            RemoteMessage::Minute { minute } => {
                let secs = u64::from(self.history_hours) * 3600;
                let list = Arc::make_mut(&mut self.minutes);
                // If the clock was set back, what it says now replaces what it said before.
                list.retain(|m| m.at < minute.at && m.at + secs > minute.at);
                list.push(minute);
                Applied::Minute
            }
            RemoteMessage::Record(record) => {
                self.record = record;
                Applied::Updated
            }
            RemoteMessage::Connections { since, connections } => {
                if self.asked_connections_since.is_none_or(|want| want == since) {
                    self.connections = Some(Arc::new(connections));
                    Applied::Updated
                } else {
                    Applied::Ignored
                }
            }
            RemoteMessage::Sample(sample) => {
                if self.past.len() == HISTORY {
                    self.past.pop_front();
                }
                self.past.push_back(Arc::from(sample));
                Applied::Sample
            }
            RemoteMessage::Other => Applied::Ignored,
        }
    }

    pub fn frame(&self) -> Option<Arc<Frame>> {
        (!self.past.is_empty()).then(|| {
            Arc::new(Frame::new(
                self.past.clone(),
                self.record.clone(),
                self.minutes.clone(),
                self.connections.clone(),
            ))
        })
    }

    #[cfg(test)]
    pub fn minutes(&self) -> &[Minute] { &self.minutes }
}

pub fn watch_line(on: bool) -> &'static str {
    if on { "{\"type\":\"watch\",\"on\":true}\n" } else { "{\"type\":\"watch\",\"on\":false}\n" }
}

pub fn connections_line(since: u64) -> String { format!("{{\"type\":\"connections\",\"since\":{since}}}\n") }

#[cfg(test)]
mod tests {
    use super::*;

    fn hello(json: &str) -> RemoteMessage { RemoteMessage::Hello(serde_json::from_str(json).unwrap()) }

    fn minute(at: u64, cpu: f32) -> Minute { Minute { at, cpu: Some(cpu), ..Minute::default() } }

    #[test]
    fn keeps_minutes_across_disconnect_and_resumes_only_the_gap_without_duplicates() {
        let mut state = RemoteState::default();
        assert!(matches!(
            state.apply(hello(r#"{"protocol":1,"version":"0.2.2","os":"linux","interval_secs":5,"history":true,"history_hours":72,"history_id":"h1"}"#)),
            Applied::Hello(_)
        ));
        assert_eq!((state.interval_secs, state.saves_history, state.history_hours), (5, Some(true), 72));
        assert_eq!(state.resume_args(), None);

        state.apply(RemoteMessage::Minutes { since: None, minutes: vec![minute(60, 10.0), minute(120, 20.0)] });
        state.apply(RemoteMessage::Sample(Box::default()));
        assert!(state.frame().is_some());
        assert_eq!(state.resume_args(), Some((180, "h1")));

        // Disconnect clears live samples, keeps minutes and resume info.
        state.on_disconnect();
        assert!(state.frame().is_none());
        assert_eq!(state.resume_args(), Some((180, "h1")));
        assert_eq!(state.minutes().len(), 2);

        // Resumed `minutes` with `since` drops from `since` on and appends the gap without duplicates.
        state.apply(RemoteMessage::Minutes { since: Some(120), minutes: vec![minute(120, 21.0), minute(180, 30.0)] });
        let seen: Vec<_> = state.minutes().iter().map(|m| (m.at, m.cpu)).collect();
        assert_eq!(seen, [(60, Some(10.0)), (120, Some(21.0)), (180, Some(30.0))]);

        // Full `minutes` without `since` replaces everything (e.g. history cleared or clock set back).
        state.apply(RemoteMessage::Minutes { since: None, minutes: vec![minute(180, 99.0)] });
        let seen: Vec<_> = state.minutes().iter().map(|m| (m.at, m.cpu)).collect();
        assert_eq!(seen, [(180, Some(99.0))]);
    }

    #[test]
    fn retains_minutes_by_servers_own_history_hours_and_clears_when_history_id_absent() {
        let mut state = RemoteState::default();
        state.apply(hello(r#"{"protocol":1,"interval_secs":2,"history":true,"history_hours":48,"history_id":"h1"}"#));
        let now = 1_800_000_000;
        // 30 hours old: beyond a Mac's default 24h, within this server's 48h.
        state.apply(RemoteMessage::Minutes { since: None, minutes: vec![minute(now - 30 * 3600, 15.0)] });
        state.apply(RemoteMessage::Minute { minute: minute(now, 25.0) });
        assert_eq!(state.minutes().len(), 2);

        // 49 hours old drops out when a newer minute arrives.
        state.apply(RemoteMessage::Minute { minute: minute(now + 19 * 3600, 35.0) });
        let ats: Vec<u64> = state.minutes().iter().map(|m| m.at).collect();
        assert_eq!(ats, [now, now + 19 * 3600]);

        // A stream that ends between another history's hello and its minutes must not resume from the old ones.
        state.apply(hello(r#"{"protocol":1,"interval_secs":2,"history":true,"history_hours":48,"history_id":"h2"}"#));
        assert_eq!(state.resume_args(), None);

        // Reconnecting to a server with no history_id (e.g. history turned off) clears stale history.
        state.apply(hello(r#"{"protocol":1,"interval_secs":2,"history":false,"history_hours":24}"#));
        assert!(state.minutes().is_empty());
        assert_eq!(state.resume_args(), None);
    }

    #[test]
    fn ignores_stale_connections_replies_and_keeps_matching_ones() {
        let mut state = RemoteState::default();
        state.mark_connections_asked(1000);
        assert!(matches!(
            state.apply(RemoteMessage::Connections { since: 500, connections: vec![Connection::default()] }),
            Applied::Ignored
        ));
        assert!(matches!(
            state.apply(RemoteMessage::Connections { since: 1000, connections: vec![Connection::default()] }),
            Applied::Updated
        ));
        state.apply(RemoteMessage::Sample(Box::default()));
        assert_eq!(state.frame().unwrap().connections.as_ref().unwrap().len(), 1);
    }
}
