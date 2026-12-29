//! How a client reads a paired server, without SSH. The other side is in `direct`. The iPhone app compiles
//! this file too.

use std::error::Error;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use snow::{Builder, HandshakeState, Keypair, TransportState};

use crate::server_list::{Direct, check_name};

/// How a pairing code starts.
pub const CODE: &str = "spo2-pair/";
pub const PATTERN: &str = "Noise_XK_25519_ChaChaPoly_BLAKE2s";
pub const PROLOGUE: &[u8] = b"spo2 direct 1";
pub const PATIENCE: Duration = Duration::from_secs(10);
/// For each address of a server, as some belong to networks this computer has left.
const REACH: Duration = Duration::from_secs(2);

/// Why [`open`] failed when no address could be reached.
pub const NO_ANSWER: &str = "no answer. Is it on, and on this network or tailnet?";

/// What a client sends with its key.
#[derive(Default, Serialize, Deserialize)]
pub struct Greeting {
    pub name: String,
    pub secret: Option<String>,
    /// Asks the server to keep a Live Activity up to date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<Follow>,
    /// Says when to send a notification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alerts: Option<Alerts>,
}

/// Which readings an iPhone wants to hear of, and how to reach it. Without rules it wants none.
#[derive(Clone, Serialize, Deserialize)]
pub struct Alerts {
    pub token: String,
    /// Seals them, as with [`Follow`].
    pub key: String,
    pub rules: Vec<Rule>,
}

/// The battery's limit is the least, the others' the most.
#[derive(Clone, Serialize, Deserialize)]
pub struct Rule {
    pub metric: String,
    pub limit: u32,
}

/// How to reach a Live Activity. Whoever has the token can change what it shows.
#[derive(Clone, Serialize, Deserialize)]
pub struct Follow {
    pub token: String,
    /// Seals the readings, so that nobody on the way can read or fake one.
    pub key: String,
    /// What the graph is of.
    pub graph: String,
    /// How the activity looks, which only the app understands. It comes back with each reading.
    pub look: serde_json::Value,
    /// The user removed it, so the server can forget it.
    #[serde(default)]
    pub ended: bool,
}

/// What a pairing code holds, given here without its start: the server's name, how to reach it with a
/// new key, and the secret.
pub fn read_code(code: &str) -> Result<(String, Direct, String), String> {
    let parts: Vec<&str> = code.split('/').collect();
    let &[server, secret, port, addresses, name] = &parts[..] else {
        return Err("this pairing code isn't complete".to_owned());
    };
    check_name(name)?;
    let direct = Direct {
        private: hex(&new_key().map_err(|e| format!("can't make a key: {e}"))?.private),
        server: server.to_owned(),
        port: port.parse().map_err(|_| "this pairing code isn't valid")?,
        addresses: addresses.split(',').map(str::to_owned).collect(),
    };
    Ok((name.to_owned(), direct, secret.to_owned()))
}

/// Why a code from `server` can't be used, if another server is already paired under its name. To be
/// checked before connecting, which would spend the code.
pub fn name_taken(name: &str, known: Option<&Direct>, server: &Direct) -> Option<String> {
    let other = known.is_some_and(|paired| paired.server != server.server);
    other.then(|| format!("another server named {name} is already paired. To replace it, remove that one first"))
}

pub fn new_key() -> Result<Keypair, snow::Error> { Builder::new(PATTERN.parse()?).generate_keypair() }

pub fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

pub fn unhex(text: &str) -> Vec<u8> {
    text.as_bytes().chunks(2).filter_map(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()).collect()
}

pub fn read_frame(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut len = [0; 2];
    stream.read_exact(&mut len)?;
    let mut frame = vec![0; usize::from(u16::from_be_bytes(len))];
    stream.read_exact(&mut frame)?;
    Ok(frame)
}

pub fn write_frame(stream: &mut TcpStream, frame: &[u8]) -> io::Result<()> {
    stream.write_all(&[&(frame.len() as u16).to_be_bytes(), frame].concat())
}

/// What a paired server says, once decrypted.
pub struct Incoming {
    stream: TcpStream,
    noise: TransportState,
}

impl Incoming {
    /// The connection itself, for whoever may have to end it.
    #[cfg(target_os = "ios")]
    pub fn stream(&self) -> &TcpStream { &self.stream }
}

impl Read for Incoming {
    /// Needs room for a whole frame.
    fn read(&mut self, plain: &mut [u8]) -> io::Result<usize> {
        let frame = read_frame(&mut self.stream)?;
        self.noise.read_message(&frame, plain).map_err(io::Error::other)
    }
}

/// Tries all the server's addresses at once, and gives what came of each as soon as it is known. Many
/// may lead nowhere, such as Docker's own networks.
fn reach(server: &Direct) -> impl Iterator<Item = io::Result<TcpStream>> + use<> {
    let (found, all) = channel();
    for address in &server.addresses {
        let (found, address, port) = (found.clone(), address.clone(), server.port);
        thread::spawn(move || {
            for address in (address.as_str(), port).to_socket_addrs().into_iter().flatten() {
                // Nobody listens any more once one of them has let this computer in.
                if found.send(TcpStream::connect_timeout(&address, REACH)).is_err() {
                    return;
                }
            }
        });
    }
    all.into_iter()
}

/// Whether something else answers at the server's addresses, and never the server.
pub fn is_taken(server: &Direct) -> bool {
    let mut answers = reach(server).filter_map(Result::ok).peekable();
    answers.peek().is_some() && !answers.any(|mut stream| meet(&mut stream, server).is_ok())
}

/// Connects to a server at whichever of its addresses first lets this computer in.
pub fn open(server: &Direct, greeting: &Greeting) -> Result<BufReader<Incoming>, &'static str> {
    let mut why = NO_ANSWER;
    for answer in reach(server) {
        match answer {
            Ok(stream) => {
                if let Ok(incoming) = greet(stream, server, greeting) {
                    return Ok(incoming);
                }
            }
            // One that isn't running closes its port, as does one that has nobody paired.
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => {
                if why == NO_ANSWER {
                    why = "SpO2 may not be running there. If it is, pair again with a new code";
                }
                continue;
            }
            Err(_) => continue,
        }
        why = "it didn't let this device in. If that goes on, pair again with a new code: on a Mac from Servers in SpO2, on Linux from spo2 pair";
    }
    Err(why)
}

/// The first two messages. Only the server that has the key can answer.
fn meet(stream: &mut TcpStream, server: &Direct) -> Result<HandshakeState, Box<dyn Error>> {
    stream.set_read_timeout(Some(PATIENCE))?;
    let (own, theirs) = (unhex(&server.private), unhex(&server.server));
    let builder = Builder::new(PATTERN.parse()?).prologue(PROLOGUE)?.local_private_key(&own)?.remote_public_key(&theirs)?;
    let mut noise = builder.build_initiator()?;
    let mut buffer = [0; 1024];
    let len = noise.write_message(&[], &mut buffer)?;
    write_frame(stream, &buffer[..len])?;
    noise.read_message(&read_frame(stream)?, &mut buffer)?;
    Ok(noise)
}

fn greet(mut stream: TcpStream, server: &Direct, greeting: &Greeting) -> Result<BufReader<Incoming>, Box<dyn Error>> {
    let mut noise = meet(&mut stream, server)?;
    let mut buffer = [0; 1024];
    let len = noise.write_message(&serde_json::to_vec(greeting)?, &mut buffer)?;
    write_frame(&mut stream, &buffer[..len])?;
    let mut incoming = BufReader::with_capacity(65535, Incoming { stream, noise: noise.into_transport_mode()? });
    // Only a server that let this computer in says anything.
    incoming.fill_buf()?;
    incoming.get_ref().stream.set_read_timeout(None)?;
    Ok(incoming)
}
