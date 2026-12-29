//! Keeps a paired iPhone's Live Activity up to date once iOS has stopped the app, and sends its alerts. Both go through
//! SpO2's relay, which has the login that Apple wants, and through Apple. Neither can read them. See `docs/server.md`.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use snow::params::CipherChoice;
use snow::resolvers::{CryptoResolver, DefaultResolver};

use crate::alerts::{Told, due};
use crate::direct::Access;
use crate::direct_client::{Follow, hex, unhex};
use crate::glance::{Glance, metric};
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
        (is_address(&follow.token, &follow.key) && follow.graph.len() < 32 && follow.look.to_string().len() < 512).then(|| Self { follow, until: wall_secs() + LIFE })
    }
}

pub fn is_address(token: &str, key: &str) -> bool {
    let is_hex = |text: &str| text.bytes().all(|b| b.is_ascii_hexdigit());
    (64..=512).contains(&token.len()) && is_hex(token) && key.len() == 64 && is_hex(key)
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

/// Something for one iPhone. Unless it is an alert, it is for a Live Activity.
struct Post {
    token: String,
    key: String,
    plain: String,
    alert: Option<Told>,
}

/// Sends on a thread of its own, as sampling can't wait for a network.
#[derive(Default)]
pub struct Pusher {
    last: Option<Instant>,
    under_way: Arc<()>,
    told: Arc<Mutex<Vec<Told>>>,
}

impl Pusher {
    pub fn push(&mut self, folder: &Path, recent: &VecDeque<Snapshot>, at: u64) {
        if self.last.is_some_and(|last| last.elapsed() < PACE) || Arc::strong_count(&self.under_way) > 1 {
            return;
        }
        self.last = Some(Instant::now());
        let Ok(access) = Access::load(folder) else { return };
        let (Some(first), Some(now)) = (recent.front(), recent.back()) else { return };
        let mut posts = Vec::new();
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        for client in access.clients {
            if let Some(phone) = client.alerts {
                let started = Instant::now();
                posts.extend(due(&phone, recent, &mut told, started).into_iter().map(|alert| Post {
                    token: phone.token.clone(),
                    key: phone.key.clone(),
                    plain: json!(alert).to_string(),
                    alert: Some(Told { token: phone.token.clone(), alert, at: started, is_back: false }),
                }));
            }
            if let Some(Followed { follow, .. }) = client.followed.filter(|f| wall_secs() < f.until) {
                let line: Vec<f32> = recent.iter().map(|s| metric(&follow.graph, s)).collect();
                let reading = Glance::new(at, now, &line, now.uptime_secs.saturating_sub(first.uptime_secs));
                let plain = json!({"reading": reading, "look": follow.look, "live": true}).to_string();
                posts.push(Post { token: follow.token, key: follow.key, plain, alert: None });
            }
        }
        drop(told);
        if posts.is_empty() {
            return;
        }
        let (folder, under_way, told): (PathBuf, _, _) = (folder.to_owned(), Arc::clone(&self.under_way), Arc::clone(&self.told));
        thread::spawn(move || {
            let relay = std::env::var("SPO2_RELAY").unwrap_or_else(|_| RELAY.to_owned());
            for Post { token, key, plain, alert } in posts {
                let Some(sealed) = seal(&key, plain.as_bytes()) else { continue };
                let body = json!({"token": token, "sealed": sealed, "alert": alert.is_some()}).to_string();
                // It is tried again soon, and without a network there is nothing to say.
                match post(&relay, &body).as_deref() {
                    Ok("200") => told.lock().unwrap_or_else(PoisonError::into_inner).extend(alert),
                    Ok("410") => report("forget an iPhone that is gone", forget(&folder, &token)),
                    _ => {}
                }
            }
            drop(under_way);
        });
    }
}

/// Forgets a Live Activity that ended, or an app that was removed.
fn forget(folder: &Path, token: &str) -> io::Result<()> {
    Access::change(folder, |access| {
        for client in &mut access.clients {
            client.followed.take_if(|f| f.follow.token == token);
            client.alerts.take_if(|a| a.token == token);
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
