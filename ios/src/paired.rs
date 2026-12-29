//! Reads paired servers from within the app, as iOS lets no app run another program.

use std::io::BufRead;
use std::net::{Shutdown, TcpStream};
use std::sync::{Mutex, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::direct_client::{CODE, Greeting, NO_ANSWER, name_taken, open, read_code};
use crate::engine::Snapshot;
use crate::monitor::Message;
use crate::server_list::{Direct, MarkerColor, ServerEntry, lock};
use crate::ssh::{StreamLine, Trouble, other_protocol};

/// What servers list this client as. iOS doesn't tell apps the name its owner gave it.
const NAME: &str = "iPhone";
/// How long to go on trying to pair while iOS asks about the local network. Until it has the answer, every try fails.
const ASKING: Duration = Duration::from_secs(20);

/// A connection that another thread may end, even before it is made.
#[derive(Default)]
pub struct Line(Mutex<(bool, Option<TcpStream>)>);

impl Line {
    pub fn hang_up(&self) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.0 = true;
        if let Some(stream) = held.1.take() {
            stream.shutdown(Shutdown::Both).ok();
        }
    }

    /// Returns false if it was ended already.
    fn hold(&self, stream: Option<TcpStream>) -> bool {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.1 = stream;
        !held.0
    }
}

/// Passes on all that a server says until the connection ends, then says why it did.
pub fn follow(name: &str, server: &Direct, line: &Line, mut each: impl FnMut(StreamLine<Box<Snapshot>, Message>)) -> Trouble {
    let lost = || Trouble::Unreachable("Disconnected".to_owned());
    let said = match open(server, &Greeting { name: NAME.to_owned(), ..Greeting::default() }) {
        Ok(said) => said,
        Err(why) => return Trouble::Unreachable(why.to_owned()),
    };
    if !line.hold(said.get_ref().stream().try_clone().ok()) {
        return lost();
    }
    for text in said.split(b'\n').map_while(Result::ok) {
        match serde_json::from_slice(&text) {
            Ok(StreamLine::Hello(hello)) => {
                if let Some(trouble) = other_protocol(name, &hello) {
                    return trouble;
                }
                each(StreamLine::Hello(hello));
            }
            Ok(other) => each(other),
            Err(_) => {}
        }
    }
    lost()
}

/// Uses a pairing code, and saves the server it is from.
pub fn pair(code: &str) -> Result<(), String> {
    let (name, server, secret) = read_code(code.strip_prefix(CODE).unwrap_or(code))?;
    let path = Config::path();
    let known = Config::load(&path).server(&name).and_then(|s| s.direct.clone());
    if let Some(why) = name_taken(&name, known.as_ref(), &server) {
        return Err(why);
    }
    let greeting = Greeting { name: NAME.to_owned(), secret: Some(secret), ..Greeting::default() };
    let until = Instant::now() + ASKING;
    while let Err(why) = open(&server, &greeting) {
        // Nobody was reached, so the code still works.
        if why != NO_ANSWER {
            return Err(format!("{name}: {why}"));
        }
        if Instant::now() > until {
            return Err(format!("{name}: {why} Also check that SpO2 may use your local network, in Settings under Apps."));
        }
        sleep(Duration::from_secs(1));
    }
    let save = || {
        let _held = lock(&path)?;
        let mut config = Config::load(&path);
        match config.server_mut(&name) {
            Some(entry) => entry.direct = Some(server),
            None => {
                let mut entry = ServerEntry { direct: Some(server), ..ServerEntry::new(&name) };
                // Tells it from the others on the screen, where the user can't choose one.
                entry.marker.color = Some(MarkerColor::ALL[config.servers.len() % MarkerColor::ALL.len()]);
                config.servers.push(entry);
            }
        }
        config.save(&path)
    };
    save().map_err(|e| format!("can't save {name}: {e}"))
}
