//! Keeps a paired iPhone's Live Activity up to date once iOS has stopped the app. The readings go through SpO2's
//! relay, which has the login that Apple wants, and through Apple. Neither can read them. See `docs/server.md`.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use snow::params::CipherChoice;
use snow::resolvers::{CryptoResolver, DefaultResolver};

use crate::direct::Access;
use crate::direct_client::{Follow, hex, unhex};
use crate::glance::{Glance, percent, thinned};
use crate::serve::report;
use crate::settings::wall_secs;
use crate::snapshot::Snapshot;

const RELAY: &str = "https://relay.spo2.dev";
/// Apple holds back an activity that gets more.
const PACE: Duration = Duration::from_secs(15);
/// iOS ends every activity after eight hours.
const LIFE: u64 = 8 * 60 * 60;

/// An activity that a paired client asked for.
#[derive(Clone, Serialize, Deserialize)]
pub struct Followed {
    #[serde(flatten)]
    pub follow: Follow,
    until: u64,
}

impl Followed {
    /// None if Apple can't have given the token, or the key is no key.
    pub fn new(follow: Follow) -> Option<Self> {
        let is_hex = |text: &str| text.bytes().all(|b| b.is_ascii_hexdigit());
        let sound = (64..=512).contains(&follow.token.len()) && is_hex(&follow.token) && follow.key.len() == 64 && is_hex(&follow.key);
        (sound && follow.theme.len() < 32).then(|| Self { follow, until: wall_secs() + LIFE })
    }
}

/// Gives the nonce, the sealed text and its tag in hex, as Apple's `CryptoKit` wants them.
fn seal(key: &str, plain: &[u8]) -> Option<String> {
    let mut cipher = DefaultResolver.resolve_cipher(&CipherChoice::ChaChaPoly)?;
    cipher.set(&unhex(key).try_into().ok()?);
    let mut random = [0; 8];
    DefaultResolver.resolve_rng()?.try_fill_bytes(&mut random).ok()?;
    let mut sealed = vec![0; plain.len() + 16];
    cipher.encrypt(u64::from_le_bytes(random), &[], plain, &mut sealed);
    // Noise puts four zeros before the number.
    Some(format!("00000000{}{}", hex(&random), hex(&sealed)))
}

fn glance(recent: &VecDeque<Snapshot>, at: u64) -> Option<Glance> {
    let (first, s) = (recent.front()?, recent.back()?);
    Some(Glance {
        at,
        cpu: s.cpu_usage,
        memory: percent(s.memory_used, s.memory_total),
        gpu: s.gpu_usage,
        temperature: s.cpu_temp,
        watts: s.system_watts,
        down: s.net_down,
        up: s.net_up,
        line: thinned(&recent.iter().map(|s| s.cpu_usage).collect::<Vec<_>>()),
        span: s.uptime_secs.saturating_sub(first.uptime_secs),
    })
}

/// Sends on a thread of its own, as sampling can't wait for a network.
#[derive(Default)]
pub struct Pusher {
    last: Option<Instant>,
    under_way: Arc<()>,
}

impl Pusher {
    pub fn push(&mut self, folder: &Path, recent: &VecDeque<Snapshot>, at: u64) {
        if self.last.is_some_and(|last| last.elapsed() < PACE) || Arc::strong_count(&self.under_way) > 1 {
            return;
        }
        let Ok(access) = Access::load(folder) else { return };
        let followed: Vec<Followed> = access.clients.into_iter().filter_map(|c| c.followed).filter(|f| wall_secs() < f.until).collect();
        if followed.is_empty() {
            return;
        }
        let Some(glance) = glance(recent, at) else { return };
        self.last = Some(Instant::now());
        let (folder, under_way): (PathBuf, _) = (folder.to_owned(), Arc::clone(&self.under_way));
        thread::spawn(move || {
            let relay = std::env::var("SPO2_RELAY").unwrap_or_else(|_| RELAY.to_owned());
            for Followed { follow, .. } in followed {
                let Follow { token, key, theme, .. } = &follow;
                let Some(sealed) = seal(key, json!({"reading": glance, "theme": theme, "live": true}).to_string().as_bytes()) else { continue };
                let body = json!({"token": token, "sealed": sealed}).to_string();
                // It is tried again soon, and without a network there is nothing to say.
                if post(&relay, &body).is_ok_and(|status| status == "410") {
                    report("forget a Live Activity that ended", forget(&folder, token));
                }
            }
            drop(under_way);
        });
    }
}

pub fn forget(folder: &Path, token: &str) -> io::Result<()> {
    Access::change(folder, |access| {
        for client in &mut access.clients {
            client.followed.take_if(|f| f.follow.token == token);
        }
        Ok(())
    })
}

/// Gives the HTTP status. `curl` saves `spo2` from having TLS of its own.
fn post(url: &str, body: &str) -> io::Result<String> {
    let mut curl = Command::new("curl")
        .args(["--silent", "--max-time", "10", "--header", "content-type: application/json", "--data-binary", "@-"])
        .args(["--output", "/dev/null", "--write-out", "%{http_code}", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    // Not as an argument, which others on this computer could read.
    curl.stdin.take().expect("it is piped").write_all(body.as_bytes())?;
    Ok(String::from_utf8_lossy(&curl.wait_with_output()?.stdout).into_owned())
}
