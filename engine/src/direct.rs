//! Lets paired computers read what this server says over the network, without SSH. See `docs/server.md`.
//! Nothing is read from them once the handshake is over, so watching is all they can do.
//! `open` is the client's side.

use std::error::Error;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use snow::{Builder, HandshakeState, Keypair, TransportState};

use crate::serve::report;
use crate::server_list::{Direct, lock};
use crate::settings::{PRIVATE, replace, wall_secs};

pub const PORT: u16 = 47762;
const PATTERN: &str = "Noise_XK_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"spo2 direct 1";
/// What a frame of 65,535 bytes holds.
const LONGEST_PLAIN: usize = 65535 - 16;
const MOST_CONNECTIONS: usize = 32;
const PATIENCE: Duration = Duration::from_secs(10);
/// For each address of a server, as some belong to networks this computer has left.
const REACH: Duration = Duration::from_secs(2);

/// Why [`open`] failed when no address could be reached.
pub const NO_ANSWER: &str = "no answer. Is it on, and on this network or tailnet?";

/// What `paired.json` holds: this server's own key, and who may connect. Keys are in hex.
#[derive(Default, Serialize, Deserialize)]
pub struct Access {
    private: String,
    pub public: String,
    pub code: Option<Code>,
    pub clients: Vec<PairedClient>,
}

/// The one-time secret of a pairing under way.
#[derive(Serialize, Deserialize)]
pub struct Code {
    pub secret: String,
    pub expires: u64,
}

#[derive(Serialize, Deserialize)]
pub struct PairedClient {
    pub name: String,
    pub key: String,
}

/// What a client sends with its key.
#[derive(Serialize, Deserialize)]
pub struct Greeting {
    pub name: String,
    pub secret: Option<String>,
}

impl Access {
    /// A missing file lets nobody in.
    pub fn load(folder: &Path) -> io::Result<Self> {
        match std::fs::read(folder.join("paired.json")) {
            Ok(text) => Ok(serde_json::from_slice(&text)?),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Reads the file, lets `change` at it, and saves it if that went well.
    pub fn change<T, E: From<io::Error>>(folder: &Path, change: impl FnOnce(&mut Self) -> Result<T, E>) -> Result<T, E> {
        let _held = lock(&folder.join("config.json"))?;
        let mut access = Self::load(folder)?;
        let done = change(&mut access)?;
        let text = serde_json::to_vec(&access).map_err(io::Error::from)?;
        replace(&folder.join("paired.json"), &text, PRIVATE)?;
        Ok(done)
    }

    /// Makes a code in place of any earlier one, and this server's key if it has none.
    pub fn make_code(&mut self, life: Duration) -> Result<&Code, snow::Error> {
        if self.private.is_empty() {
            let own = new_key()?;
            (self.private, self.public) = (hex(&own.private), hex(&own.public));
        }
        Ok(self.code.insert(Code { secret: hex(&new_key()?.private), expires: wall_secs() + life.as_secs() }))
    }

    /// Whether a client is paired, or may still pair.
    pub fn expects_anyone(&self) -> bool {
        !self.clients.is_empty() || self.code.as_ref().is_some_and(|c| wall_secs() < c.expires)
    }

    fn knows(&self, key: &str) -> bool { self.clients.iter().any(|c| c.key == key) }

    /// Adds a client that has the code, and so spends it.
    fn admit(&mut self, key: String, greeting: Greeting) -> io::Result<()> {
        let code = self.code.as_ref().filter(|c| wall_secs() < c.expires && greeting.secret.as_ref() == Some(&c.secret));
        code.ok_or(ErrorKind::PermissionDenied)?;
        self.code = None;
        let name: String = greeting.name.chars().filter(|c| c.is_alphanumeric() || " .-_".contains(*c)).take(64).collect();
        self.clients.retain(|c| c.key != key);
        self.clients.push(PairedClient { name, key });
        Ok(())
    }
}

pub fn new_key() -> Result<Keypair, snow::Error> { Builder::new(PATTERN.parse()?).generate_keypair() }

pub fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

fn unhex(text: &str) -> Vec<u8> {
    text.as_bytes().chunks(2).filter_map(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()).collect()
}

/// Whether an address is on a private network or a tailnet.
pub fn is_near(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_private() || ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64,
        IpAddr::V6(ip) => ip.is_unique_local(),
    }
}

/// The open port, and a slot for each connection.
pub struct Listener {
    pub socket: TcpListener,
    slots: Arc<()>,
}

impl Listener {
    pub fn open() -> Option<Self> {
        // The first takes IPv4 too. A computer without IPv6 needs the second.
        let bound = TcpListener::bind(("::", PORT)).or_else(|_| TcpListener::bind(("0.0.0.0", PORT)));
        match bound.and_then(|socket| socket.set_nonblocking(true).map(|()| socket)) {
            Ok(socket) => Some(Self { socket, slots: Arc::default() }),
            Err(e) => {
                report(&format!("listen on port {PORT}"), Err(e));
                None
            }
        }
    }

    pub fn accept(&self, folder: &Path, welcome: fn(IpAddr) -> bool) {
        let Ok((stream, from)) = self.socket.accept() else { return };
        if welcome(from.ip()) && Arc::strong_count(&self.slots) <= MOST_CONNECTIONS {
            let (folder, slot): (PathBuf, _) = (folder.to_owned(), Arc::clone(&self.slots));
            thread::spawn(move || {
                // Whatever went wrong, all there is to do is hang up.
                serve(stream, &folder).ok();
                drop(slot);
            });
        }
    }
}

/// Gets nowhere with someone who doesn't know this server's public key, which only the code tells.
fn serve(mut stream: TcpStream, folder: &Path) -> Result<(), Box<dyn Error>> {
    // On macOS it takes after the listener.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let own = unhex(&Access::load(folder)?.private);
    let mut noise = Builder::new(PATTERN.parse()?).prologue(PROLOGUE)?.local_private_key(&own)?.build_responder()?;
    let mut plain = vec![0; LONGEST_PLAIN];
    noise.read_message(&read_frame(&mut stream)?, &mut plain)?;
    let mut sealed = vec![0; 65535];
    let len = noise.write_message(&[], &mut sealed)?;
    write_frame(&mut stream, &sealed[..len])?;
    let len = noise.read_message(&read_frame(&mut stream)?, &mut plain)?;
    let key = hex(noise.get_remote_static().ok_or("no key")?);
    let greeting: Greeting = serde_json::from_slice(&plain[..len])?;
    if greeting.secret.is_some() || !Access::load(folder)?.knows(&key) {
        Access::change(folder, |access| access.admit(key.clone(), greeting))?;
    }
    let mut noise = noise.into_transport_mode()?;
    let mut server = UnixStream::connect(folder.join("server.sock"))?;
    loop {
        let len = server.read(&mut plain)?;
        // Removing a client ends its connection too.
        if len == 0 || !Access::load(folder)?.knows(&key) {
            return Ok(());
        }
        let len = noise.write_message(&plain[..len], &mut sealed)?;
        write_frame(&mut stream, &sealed[..len])?;
    }
}

fn read_frame(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut len = [0; 2];
    stream.read_exact(&mut len)?;
    let mut frame = vec![0; usize::from(u16::from_be_bytes(len))];
    stream.read_exact(&mut frame)?;
    Ok(frame)
}

fn write_frame(stream: &mut TcpStream, frame: &[u8]) -> io::Result<()> {
    stream.write_all(&[&(frame.len() as u16).to_be_bytes(), frame].concat())
}

/// What a paired server says, once decrypted.
pub struct Incoming {
    stream: TcpStream,
    noise: TransportState,
}

impl Read for Incoming {
    /// Needs room for a whole frame.
    fn read(&mut self, plain: &mut [u8]) -> io::Result<usize> {
        let frame = read_frame(&mut self.stream)?;
        self.noise.read_message(&frame, plain).map_err(io::Error::other)
    }
}

fn addresses(server: &Direct) -> impl Iterator<Item = SocketAddr> {
    server.addresses.iter().filter_map(|a| (a.as_str(), server.port).to_socket_addrs().ok()).flatten()
}

/// Whether something else answers at the server's addresses, and never the server.
pub fn is_taken(server: &Direct) -> bool {
    let mut answers = addresses(server).filter_map(|a| TcpStream::connect_timeout(&a, REACH).ok()).peekable();
    answers.peek().is_some() && !answers.any(|mut stream| meet(&mut stream, server).is_ok())
}

/// Connects to a server at the first of its addresses that lets this computer in.
pub fn open(server: &Direct, greeting: &Greeting) -> Result<BufReader<Incoming>, &'static str> {
    let mut why = NO_ANSWER;
    for address in addresses(server) {
        match TcpStream::connect_timeout(&address, REACH) {
            Ok(stream) => {
                if let Ok(incoming) = greet(stream, server, greeting) {
                    return Ok(incoming);
                }
            }
            // A server that has nobody paired closes its port.
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => {}
            Err(_) => continue,
        }
        why = "it didn't let this computer in. If that goes on, pair again with a new code: on a Mac from Servers in SpO2, on Linux from spo2 pair";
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

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    use super::*;

    /// The first thing the server says to a client.
    fn connect(port: u16, server: &str, own: &str, secret: Option<&str>) -> Result<Vec<u8>, &'static str> {
        let server = Direct { private: own.into(), server: server.into(), port, addresses: vec!["127.0.0.1".into()] };
        let greeting = Greeting { name: "$(rm) laptop".into(), secret: secret.map(Into::into) };
        open(&server, &greeting).map(|incoming| incoming.buffer().to_vec())
    }

    #[test]
    fn a_code_lets_one_client_in_until_it_is_removed() {
        let folder = PathBuf::from(format!("/tmp/spo2-direct-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let socket = UnixListener::bind(folder.join("server.sock")).unwrap();
        thread::spawn(move || {
            for mut client in socket.incoming().flatten() {
                client.write_all(b"hello\n").unwrap();
            }
        });
        let listener = Listener { socket: TcpListener::bind("127.0.0.1:0").unwrap(), slots: Arc::default() };
        let (port, at) = (listener.socket.local_addr().unwrap().port(), folder.clone());
        thread::spawn(move || loop { listener.accept(&at, |_| true) });
        let expects_anyone = || Access::load(&folder).unwrap().expects_anyone();
        let code = |life| {
            Access::change(&folder, |access| Ok::<_, io::Error>(access.make_code(life).unwrap().secret.clone())).unwrap()
        };
        let own = || hex(&new_key().unwrap().private);
        let (laptop, other) = (own(), own());

        let late = code(Duration::ZERO);
        let server = Access::load(&folder).unwrap().public;
        let taken = |server: &str, port| {
            is_taken(&Direct { private: own(), server: server.into(), port, addresses: vec!["127.0.0.1".into()] })
        };
        assert!(!taken(&server, port), "its own port");
        assert!(taken(&other, port), "another server's port");
        assert!(!taken(&server, 1), "nobody's port");
        assert!(connect(port, &server, &laptop, Some(&late)).is_err(), "expired");
        assert!(!expects_anyone(), "only an expired code");
        let secret = code(Duration::from_secs(60));
        assert!(expects_anyone(), "a code waits");
        assert!(connect(port, &server, &laptop, None).is_err(), "no code");
        assert!(connect(port, &server, &laptop, Some(&late)).is_err(), "an earlier code");
        assert_eq!(connect(port, &server, &laptop, Some(&secret)).unwrap(), b"hello\n");
        assert_eq!(connect(port, &server, &laptop, None).unwrap(), b"hello\n");
        assert!(connect(port, &server, &other, Some(&secret)).is_err(), "a used code");
        let again = code(Duration::from_secs(60));
        assert_eq!(connect(port, &server, &laptop, Some(&again)).unwrap(), b"hello\n");
        assert!(connect(port, &server, &other, Some(&again)).is_err(), "a code that a paired client used");
        assert!(connect(port, &other, &laptop, None).is_err(), "another server's key");

        assert_eq!(fs::metadata(folder.join("paired.json")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(Access::load(&folder).unwrap().clients[0].name, "rm laptop");
        assert!(expects_anyone(), "a client is paired");
        Access::change(&folder, |access| {
            access.clients.clear();
            Ok::<_, io::Error>(())
        })
        .unwrap();
        assert!(connect(port, &server, &laptop, None).is_err(), "removed");
        assert!(!expects_anyone(), "nobody is left");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_private_and_tailscale_addresses_are_near() {
        for near in ["192.168.1.5", "::ffff:10.0.0.4", "100.101.102.103", "fd7a:115c:a1e0::1"] {
            assert!(is_near(near.parse().unwrap()), "{near}");
        }
        for far in ["203.0.113.5", "::ffff:8.8.8.8", "100.128.0.1", "2001:db8::1", "127.0.0.1"] {
            assert!(!is_near(far.parse().unwrap()), "{far}");
        }
    }
}
