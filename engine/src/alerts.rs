//! Decides when to tell a paired iPhone that a reading is past a limit that its user set. `push` sends it.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::direct_client::Alerts;
use crate::glance::metric;
use crate::snapshot::Snapshot;

/// Seconds that a reading is averaged over, so that a short spike is no alert.
const PAST: u64 = 30;
/// The same for whether it is back.
const BACK: u64 = 60;
/// A reading that hovers about its limit doesn't alert more often than this.
const QUIET: Duration = Duration::from_secs(10 * 60);

/// `Alert` in ios/swift/Shared.swift.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Alert {
    pub metric: String,
    pub value: f32,
    pub limit: u32,
}

/// An alert that a phone got.
pub struct Told {
    pub token: String,
    pub alert: Alert,
    pub at: Instant,
    /// Whether the reading was back since.
    pub is_back: bool,
}

/// The average over the last `secs`. None if there aren't that many yet, or no readings.
fn average(name: &str, recent: &VecDeque<Snapshot>, secs: u64) -> Option<f32> {
    let now = recent.back()?.uptime_secs;
    let ago = |s: &Snapshot| now.saturating_sub(s.uptime_secs);
    let readings = recent.iter().rev().take_while(|s| ago(s) < secs).map(|s| metric(name, s)).filter(|v| v.is_finite());
    let (sum, count) = readings.fold((0.0, 0.0), |(sum, count), v| (sum + v, count + 1.0));
    (count > 0.0 && ago(recent.front()?) >= secs).then_some(sum / count)
}

/// Compares what the phone will show, so that it never says "90%, over 90%".
fn is_past(name: &str, value: f32, limit: u32) -> bool {
    let (value, limit) = (value.round(), limit as f32);
    if name == "battery" { value < limit } else { value > limit }
}

/// Those that `phone` hasn't got yet. Forgets what is over.
pub fn due(phone: &Alerts, recent: &VecDeque<Snapshot>, told: &mut Vec<Told>, now: Instant) -> Vec<Alert> {
    told.retain_mut(|t| {
        let Alert { metric, limit, .. } = &t.alert;
        if t.token != phone.token {
            return true;
        }
        let since = now.duration_since(t.at);
        // Before that, the average has readings from before the alert.
        t.is_back |= since.as_secs() >= BACK && average(metric, recent, BACK).is_some_and(|v| !is_past(metric, v, *limit));
        let is_over = t.is_back && since >= QUIET;
        !is_over && phone.rules.iter().any(|r| r.metric == *metric && r.limit == *limit)
    });
    let is_new = |a: &Alert| !told.iter().any(|t| t.token == phone.token && t.alert.metric == a.metric);
    phone.rules.iter().filter_map(|rule| {
        let value = average(&rule.metric, recent, PAST).filter(|&v| is_past(&rule.metric, v, rule.limit))?;
        Some(Alert { metric: rule.metric.clone(), value, limit: rule.limit }).filter(is_new)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::direct_client::Rule;

    #[test]
    fn a_phone_hears_once_of_what_lasts() {
        let rule = |metric: &str, limit| Rule { metric: metric.into(), limit };
        let phone = Alerts { token: "ab".into(), key: String::new(), rules: vec![rule("temperature", 85), rule("battery", 20)] };
        let (mut recent, mut told, start) = (VecDeque::new(), Vec::new(), Instant::now());
        // The seconds at which a phone hears of something.
        let mut run = |temperatures: &[(u64, f32)], battery: f32| {
            let mut heard = Vec::new();
            for &(secs, cpu_temp) in temperatures {
                for _ in 0..secs / 2 {
                    let at = recent.back().map_or(0, |s: &Snapshot| s.uptime_secs) + 2;
                    recent.push_back(Snapshot { uptime_secs: at, cpu_temp, battery_present: 1, battery_percent: battery, ..Snapshot::default() });
                    let now = start + Duration::from_secs(at);
                    for alert in due(&phone, &recent, &mut told, now) {
                        heard.push((alert.metric.clone(), alert.value.round()));
                        told.push(Told { token: phone.token.clone(), alert, at: now, is_back: false });
                    }
                }
            }
            heard
        };
        let hot = |v| vec![("temperature".to_owned(), v)];
        assert_eq!(run(&[(120, 60.0), (10, 95.0), (60, 60.0)], 50.0), [], "a short spike");
        assert_eq!(run(&[(900, 95.0)], 50.0), hot(86.0), "once, however long it lasts");
        assert_eq!(run(&[(120, 60.0), (60, 95.0)], 50.0), hot(86.0), "again after it was back");
        assert_eq!(run(&[(120, 60.0), (60, 95.0)], 50.0), [], "too soon after the last");
        assert_eq!(run(&[(600, 95.0), (120, 60.0)], 50.0), hot(95.0), "but later if it is still past");
        assert_eq!(run(&[(60, 60.0)], 5.0), [("battery".to_owned(), 17.0)], "under its limit");
    }
}
