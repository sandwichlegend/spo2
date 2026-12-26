//! `spo2 pair`: lets another computer connect to this one without SSH.

use std::io::{self, BufRead, BufReader, IsTerminal, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::command::{Args, Failure, say, say_json, unknown};
use crate::machine::{self, short_time};
use crate::pairing::{Key, Paired};
use crate::settings::home_dir;

/// What the server says that matters here.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Said {
    Hello { pair: Option<bool> },
    Code { code: String, expires: u64 },
    Refused { why: String },
    Paired { name: String },
    Unpaired { name: String },
    Expired,
    #[serde(other)]
    Other,
}

struct Server(BufReader<UnixStream>);

impl Server {
    /// Connects to the running server, if that can pair.
    fn connect(folder: &Path) -> Result<Self, Failure> {
        let start = if cfg!(target_os = "macos") { "Open SpO2." } else { "Start it with: spo2 history on" };
        let stream = UnixStream::connect(folder.join("server.sock"))
            .map_err(|_| Failure::nothing(format!("SpO2's server isn't running. {start}")))?;
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let mut server = Self(BufReader::new(stream));
        let Said::Hello { pair } = server.next()? else {
            return Err(Failure::nothing("the server that is running said something unexpected"));
        };
        match pair {
            Some(true) => Ok(server),
            Some(false) => {
                let how = if cfg!(target_os = "macos") { "in SpO2, under General" } else { "with: spo2 history on" };
                Err(Failure::nothing(format!("pairing needs history, so that the server keeps running. Switch it on {how}")))
            }
            None => {
                let how = if cfg!(target_os = "macos") { "Quit SpO2 and open it again." } else { "Restart it with: spo2 history on" };
                Err(Failure::nothing(format!("the server that is running is older than this spo2 and can't pair. {how}")))
            }
        }
    }

    fn next(&mut self) -> Result<Said, Failure> {
        let mut line = String::new();
        match self.0.read_line(&mut line) {
            Ok(0) => Err(Failure::nothing("the server stopped")),
            Ok(_) => Ok(serde_json::from_str(&line).unwrap_or(Said::Other)),
            Err(_) => Err(Failure::nothing("the server doesn't answer")),
        }
    }

    fn ask(&mut self, message: &impl Serialize) -> Result<(), Failure> {
        let line = serde_json::to_string(message).expect("messages have string keys") + "\n";
        self.0.get_mut().write_all(line.as_bytes()).map_err(|_| Failure::nothing("the server stopped"))
    }
}

pub fn main(args: &[String]) -> Result<u8, Failure> {
    let folder = machine::data_dir(&home_dir());
    match args.split_first().map(|(a, rest)| (a.as_str(), rest)) {
        Some(("list", rest)) => list(&folder, rest),
        Some(("remove", [name])) => remove(&folder, name),
        Some(("remove", _)) => Err(Failure::misuse("give one name from the list: spo2 pair remove NAME")),
        _ => pair(&folder, args),
    }
}

fn pair(folder: &Path, args: &[String]) -> Result<u8, Failure> {
    let (mut json, mut lan, mut only) = (false, false, None);
    let mut args = Args::new(args);
    while let Some(flag) = args.next() {
        match flag {
            "--json" => json = true,
            "--lan" => lan = true,
            "--for" => {
                let key = Key::parse(args.value(flag)?);
                only = Some(key.ok_or_else(|| Failure::misuse("--for needs the public key of a client"))?);
            }
            _ => return Err(unknown(flag)),
        }
    }
    let mut server = Server::connect(folder)?;
    server.ask(&json!({"type": "pair", "for": only, "lan": lan}))?;
    let (code, expires) = loop {
        match server.next()? {
            Said::Code { code, expires } => break (code, expires),
            Said::Refused { why } => return Err(Failure::nothing(why)),
            _ => {}
        }
    };
    if json {
        say_json(&json!({"schema": 1, "code": code, "expires": expires}));
        return Ok(0);
    }
    say(code);
    if !io::stdout().is_terminal() {
        return Ok(0);
    }
    say("Paste this line into SpO2 on the other computer. It works once, for ten minutes, for whoever has it.");
    server.0.get_ref().set_read_timeout(None).ok();
    loop {
        match server.next()? {
            Said::Paired { name } => {
                say(format!("Paired with {name}. If that isn't yours, run: spo2 pair remove \"{name}\""));
                return Ok(0);
            }
            Said::Expired => return Err(Failure::nothing("nobody used the code, and it no longer works")),
            _ => {}
        }
    }
}

fn list(folder: &Path, args: &[String]) -> Result<u8, Failure> {
    let json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        [other, ..] => return Err(unknown(other)),
    };
    let paired = Paired::load(folder).map_err(|e| Failure::nothing(format!("can't read paired.json: {e}")))?;
    if json {
        let clients: Vec<_> = paired.clients.iter().map(|c| json!({"name": c.name, "paired_at": c.paired_at})).collect();
        say_json(&json!({"schema": 1, "clients": clients}));
        return Ok(0);
    }
    if paired.clients.is_empty() {
        say("No computers paired. Pair one with: spo2 pair");
    }
    let wide = paired.clients.iter().map(|c| c.name.chars().count()).max().unwrap_or(0);
    for c in &paired.clients {
        say(format!("{:<wide$}  paired {}", c.name, short_time(c.paired_at)));
    }
    Ok(0)
}

fn remove(folder: &Path, name: &str) -> Result<u8, Failure> {
    let mut server = Server::connect(folder)?;
    server.ask(&json!({"type": "unpair", "name": name}))?;
    loop {
        match server.next()? {
            Said::Unpaired { name: gone } if gone == name => {
                say(format!("Removed {name}."));
                return Ok(0);
            }
            Said::Refused { why } => return Err(Failure::nothing(why)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::thread;
    use std::time::Instant;

    use super::*;

    #[test]
    fn an_older_server_is_refused_at_once() {
        let folder = PathBuf::from(format!("/tmp/spo2-{}-older", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let listener = UnixListener::bind(folder.join("server.sock")).unwrap();
        // It says hello and then nothing more.
        let older = thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client.write_all(b"{\"type\":\"hello\",\"protocol\":1,\"exe\":\"/x\",\"built\":1,\"history_id\":\"a\"}\n").unwrap();
            io::Read::read_to_end(&mut client, &mut Vec::new()).ok();
        });
        let asked = Instant::now();
        let refused = pair(&folder, &[]).unwrap_err();
        assert!(asked.elapsed() < Duration::from_secs(1));
        assert_eq!(refused.code, 1);
        assert!(refused.words.contains("older than this spo2"), "{}", refused.words);
        older.join().unwrap();
        fs::remove_dir_all(folder).unwrap();
    }
}
