//! Connections straight to this server, without SSH. `docs/server.md` has the wire format.
//!
//! A stranger costs one small, short-lived slot, and learns nothing. Everything is nonblocking and
//! runs in the server's own loop, a bounded amount at a time.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::os::fd::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use snow::{HandshakeState, TransportState};

use crate::machine;
use crate::pairing::{Code, Identity, Key, Paired};
use crate::remote::{Opening, Reach, Resume};
use crate::serve::report;

const PORT: u16 = 47762;
/// How often to look for networks that came or went.
const LOOK_AGAIN: Duration = Duration::from_secs(10);
/// A computer with many container networks has an address on each.
const MOST_ADDRESSES: usize = 16;
const MOST_HANDSHAKES: usize = 8;
const MOST_FROM_ONE_ADDRESS: usize = 2;
const HANDSHAKE_TIME: Duration = Duration::from_secs(10);
const LONGEST_HANDSHAKE: usize = 256;
pub const MOST_CLIENTS: usize = 16;
/// A client that takes nothing for this long is gone, though its network never said so.
pub const SILENCE: Duration = Duration::from_secs(30);

const LONGEST_FRAME: usize = 65535;
const TAG: usize = 16;
pub const LONGEST_LINE: usize = 64 << 10;

/// The first byte of a connection.
const KNOWN: u8 = 1;
const PAIRING: u8 = 2;

/// Someone to hang up on without a word, whatever went wrong.
pub struct Stranger;

impl<E: std::error::Error> From<E> for Stranger {
    fn from(_: E) -> Self { Self }
}

fn responder(identity: &Identity, code: Option<&Code>) -> Result<HandshakeState, snow::Error> {
    let (first, protocol) = match code {
        None => (KNOWN, "Noise_XK_25519_ChaChaPoly_BLAKE2s"),
        Some(_) => (PAIRING, "Noise_XKpsk0_25519_ChaChaPoly_BLAKE2s"),
    };
    let prologue = [b"spo2 direct ", &[first][..]].concat();
    let mut builder = snow::Builder::new(protocol.parse()?).prologue(&prologue)?.local_private_key(&identity.secret)?;
    if let Some(code) = code {
        builder = builder.psk(0, &code.secret)?;
    }
    builder.build_responder()
}

/// Reads what has come until `into` holds `most` bytes. Returns whether the other side has closed.
fn fill(stream: &mut TcpStream, into: &mut Vec<u8>, most: usize) -> io::Result<bool> {
    let mut buffer = [0; 4096];
    while into.len() < most {
        let room = buffer.len().min(most - into.len());
        match stream.read(&mut buffer[..room]) {
            Ok(0) => return Ok(true),
            Ok(n) => into.extend_from_slice(&buffer[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

/// The frame that `raw` starts with, once all of it is there.
fn frame(raw: &[u8], longest: usize) -> Result<Option<&[u8]>, Stranger> {
    let Some((len, rest)) = raw.split_first_chunk() else { return Ok(None) };
    let len = usize::from(u16::from_be_bytes(*len));
    if len > longest { Err(Stranger) } else { Ok(rest.get(..len)) }
}

/// Has the system end a connection that nobody acknowledges, as when the client's lid closes.
fn end_unanswered(stream: &TcpStream) {
    #[cfg(target_os = "linux")]
    let (option, value) = (libc::TCP_USER_TIMEOUT, SILENCE.as_millis() as libc::c_int);
    // TCP_RXT_CONNDROPTIME in <netinet/tcp.h>, in seconds.
    #[cfg(target_os = "macos")]
    let (option, value) = (0x80, SILENCE.as_secs() as libc::c_int);
    // SAFETY: the descriptor is open, and `value` is as long as said.
    unsafe {
        let len = size_of_val(&value) as libc::socklen_t;
        libc::setsockopt(stream.as_raw_fd(), libc::IPPROTO_TCP, option, (&raw const value).cast(), len);
    }
}

/// An encrypted connection to a paired client. The lines of JSON run on from one frame to the next.
pub struct Channel {
    pub stream: TcpStream,
    pub key: Key,
    noise: TransportState,
    raw: Vec<u8>,
}

impl Channel {
    /// Adds `bytes` to `out` as frames.
    pub fn seal(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        for part in bytes.chunks(LONGEST_FRAME - TAG) {
            let len = part.len() + TAG;
            out.extend_from_slice(&(len as u16).to_be_bytes());
            let at = out.len();
            out.resize(at + len, 0);
            self.noise.write_message(part, &mut out[at..]).expect("it fits, and 2^64 frames never go out");
        }
    }

    /// Adds what has come to `plain`, a frame's worth at most, so that a flood gets no more than its turn.
    pub fn receive(&mut self, plain: &mut Vec<u8>) -> Result<(), Stranger> {
        let closed = fill(&mut self.stream, &mut self.raw, 2 + LONGEST_FRAME)?;
        self.decrypt(plain)?;
        if closed { Err(Stranger) } else { Ok(()) }
    }

    fn decrypt(&mut self, plain: &mut Vec<u8>) -> Result<(), Stranger> {
        let mut done = 0;
        while let Some(frame) = frame(&self.raw[done..], LONGEST_FRAME)? {
            let at = plain.len();
            plain.resize(at + frame.len(), 0);
            let len = self.noise.read_message(frame, &mut plain[at..])?;
            plain.truncate(at + len);
            done += 2 + frame.len();
        }
        self.raw.drain(..done);
        Ok(())
    }
}

enum Stage {
    /// Its first byte hasn't come.
    New,
    Noise(Box<HandshakeState>),
    /// Its key is good, and only `open` is missing.
    Proven(TransportState, Key),
}

/// A connection that isn't a client yet.
struct Handshake {
    stream: TcpStream,
    from: IpAddr,
    began: Instant,
    pairing: bool,
    stage: Stage,
    raw: Vec<u8>,
}

/// A client that just said `open`.
pub struct Newcomer {
    pub channel: Channel,
    pub resume: Resume,
    /// What it sent after `open`.
    pub unread: Vec<u8>,
    name: String,
    pairing: bool,
}

enum Progress {
    Waits(Handshake),
    Opens(Newcomer),
}

impl Handshake {
    /// Goes as far as what has come allows. Until message 3 proves who it is, message 2 is all it is
    /// sent, and that only if it knew this server's key, and for pairing the code.
    fn advance(mut self, identity: &Identity, paired: &Paired, code: Option<&Code>) -> Result<Progress, Stranger> {
        let most = if matches!(self.stage, Stage::Proven(..)) { LONGEST_FRAME } else { 1 + LONGEST_HANDSHAKE };
        if fill(&mut self.stream, &mut self.raw, 2 + most)? {
            return Err(Stranger);
        }
        loop {
            match self.stage {
                Stage::New => {
                    let Some(&first) = self.raw.first() else { break };
                    let code = match first {
                        KNOWN => None,
                        PAIRING => Some(code.filter(|c| c.is_live()).ok_or(Stranger)?),
                        _ => return Err(Stranger),
                    };
                    self.pairing = code.is_some();
                    self.raw.remove(0);
                    self.stage = Stage::Noise(Box::new(responder(identity, code)?));
                }
                Stage::Noise(mut noise) => {
                    let Some(message) = frame(&self.raw, LONGEST_HANDSHAKE)? else {
                        self.stage = Stage::Noise(noise);
                        break;
                    };
                    noise.read_message(message, &mut [0; LONGEST_HANDSHAKE])?;
                    let len = message.len();
                    self.raw.drain(..2 + len);
                    self.stage = after_message(noise, &mut self.stream)?;
                    if let Stage::Proven(_, key) = &self.stage {
                        let welcome = if self.pairing {
                            code.is_some_and(|c| c.is_live() && c.only.is_none_or(|only| only == *key))
                        } else {
                            paired.knows(key)
                        };
                        if !welcome {
                            return Err(Stranger);
                        }
                    }
                }
                Stage::Proven(noise, key) => {
                    if frame(&self.raw, LONGEST_FRAME)?.is_none() {
                        self.stage = Stage::Proven(noise, key);
                        break;
                    }
                    let mut channel = Channel { stream: self.stream, key, noise, raw: self.raw };
                    let mut unread = Vec::new();
                    channel.decrypt(&mut unread)?;
                    let end = unread.iter().position(|&b| b == b'\n').ok_or(Stranger)?;
                    let line: Vec<u8> = unread.drain(..=end).collect();
                    let Opening::Open { resume, name } = serde_json::from_slice(&line)?;
                    return Ok(Progress::Opens(Newcomer { channel, resume, unread, name, pairing: self.pairing }));
                }
            }
        }
        Ok(Progress::Waits(self))
    }
}

/// Answers message 1, or ends the handshake that message 3 finished.
fn after_message(mut noise: Box<HandshakeState>, stream: &mut TcpStream) -> Result<Stage, Stranger> {
    if noise.is_handshake_finished() {
        let key = Key(noise.get_remote_static().ok_or(Stranger)?.try_into()?);
        return Ok(Stage::Proven(noise.into_transport_mode()?, key));
    }
    let mut reply = [0; 2 + LONGEST_HANDSHAKE];
    let len = noise.write_message(&[], &mut reply[2..])?;
    reply[..2].copy_from_slice(&(len as u16).to_be_bytes());
    // A new connection has room for it, so if a part is left then something is wrong.
    if stream.write(&reply[..2 + len])? == 2 + len { Ok(Stage::Noise(noise)) } else { Err(Stranger) }
}

/// The addresses to listen on, Tailscale's first: never a public one, a link-local one or the loopback.
fn allowed(interfaces: &[(String, Vec<String>)], lan: bool) -> Vec<IpAddr> {
    let tailnet = |ip: &IpAddr| match ip {
        IpAddr::V4(ip) => ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64,
        IpAddr::V6(ip) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    };
    let private = |ip: &IpAddr| match ip {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => ip.is_unique_local(),
    };
    let (mut first, mut rest) = (Vec::new(), Vec::new());
    for (name, addresses) in interfaces {
        let addresses: Vec<IpAddr> = addresses.iter().filter_map(|a| a.parse().ok()).collect();
        // Internet providers use Tailscale's IPv4 range too, so the interface has to be its own.
        let tailscale = name.starts_with("tailscale") || addresses.iter().any(|ip| ip.is_ipv6() && tailnet(ip));
        for ip in addresses {
            if tailscale && tailnet(&ip) {
                first.push(ip);
            } else if lan && private(&ip) {
                rest.push(ip);
            }
        }
    }
    first.append(&mut rest);
    first.truncate(MOST_ADDRESSES);
    first
}

/// Listens while someone may connect, and knows who may.
pub struct Direct {
    folder: PathBuf,
    /// Whether history is on. Without it the server doesn't keep running, so nobody could rely on it.
    pub on: bool,
    identity: Option<Identity>,
    paired: Paired,
    code: Option<Code>,
    port: Option<u16>,
    listeners: Vec<(IpAddr, TcpListener)>,
    handshakes: Vec<Handshake>,
    looked: Option<Instant>,
    local_name: Option<String>,
    /// This computer's addresses to listen on, given whether its private network counts.
    pub addresses: fn(bool) -> Vec<IpAddr>,
}

impl Direct {
    pub fn load(folder: &Path, on: bool) -> io::Result<Self> {
        let paired = Paired::load(folder)?;
        let identity = if paired.clients.is_empty() { None } else { Some(Identity::load(folder)?) };
        Ok(Self { port: paired.port, paired, identity, ..Self::empty(folder, on) })
    }

    /// With nobody paired.
    pub fn empty(folder: &Path, on: bool) -> Self {
        Self {
            folder: folder.to_owned(),
            on,
            identity: None,
            paired: Paired::default(),
            code: None,
            port: None,
            listeners: Vec::new(),
            handshakes: Vec::new(),
            looked: None,
            local_name: None,
            addresses: |lan| allowed(&machine::active_interfaces(), lan),
        }
    }

    /// Where clients can reach this server, while it listens.
    pub fn reach(&self) -> Option<Reach> {
        let port = self.port.filter(|_| !self.listeners.is_empty())?;
        let addresses = self.listeners.iter().map(|(ip, _)| ip.to_string()).collect();
        Some(Reach { port, addresses, local_name: self.local_name.clone() })
    }

    /// Everything to wait on, in the order `serve` expects.
    pub fn fds(&self) -> impl Iterator<Item = RawFd> {
        let handshakes = self.handshakes.iter().map(|h| h.stream.as_raw_fd());
        handshakes.chain(self.listeners.iter().map(|(_, l)| l.as_raw_fd()))
    }

    pub fn next_wake(&self) -> Option<Instant> {
        let look = self.looked.map(|at| at + LOOK_AGAIN);
        let late = self.handshakes.iter().map(|h| h.began + HANDSHAKE_TIME).min();
        [look, late, self.code.as_ref().map(Code::ends)].into_iter().flatten().min()
    }

    /// Drops what has run out and follows the network. Returns whether a code ended unused.
    pub fn tend(&mut self) -> bool {
        self.handshakes.retain(|h| h.began.elapsed() < HANDSHAKE_TIME);
        let ended = self.code.as_ref().is_some_and(|c| !self.on || !c.is_live());
        if ended {
            self.drop_code();
        }
        if !self.on || self.code.is_none() && self.paired.clients.is_empty() {
            self.listeners.clear();
            self.handshakes.clear();
            self.looked = None;
        } else if self.looked.is_none_or(|at| at.elapsed() >= LOOK_AGAIN) {
            self.look();
        }
        ended
    }

    /// Listens on the addresses there are now, and on no other.
    fn look(&mut self) {
        self.looked = Some(Instant::now());
        self.local_name = machine::local_name().map(|name| name + ".local");
        let mut before = std::mem::take(&mut self.listeners);
        let lan = !machine::is_virtual() || self.paired.lan || self.code.as_ref().is_some_and(|c| c.lan);
        for ip in (self.addresses)(lan) {
            let kept = before.iter().position(|(at, _)| *at == ip).map(|i| before.swap_remove(i));
            // One that fails, as an address may that just came up, is tried again at the next look.
            let listener = kept.or_else(|| Some((ip, self.listen(ip).ok()?)));
            self.listeners.extend(listener);
        }
    }

    fn listen(&mut self, ip: IpAddr) -> io::Result<TcpListener> {
        let listener = match self.port {
            Some(port) => TcpListener::bind((ip, port)),
            None => TcpListener::bind((ip, PORT)).or_else(|_| TcpListener::bind((ip, 0))),
        }?;
        listener.set_nonblocking(true)?;
        self.port = Some(listener.local_addr()?.port());
        Ok(listener)
    }

    /// Serves what `poll` found ready, in the order of `fds`. Returns those that are through.
    pub fn serve(&mut self, ready: &[bool]) -> Vec<Newcomer> {
        let mut newcomers = Vec::new();
        let Some(identity) = &self.identity else { return newcomers };
        let (handshakes, listeners) = ready.split_at(self.handshakes.len());
        for (handshake, &ready) in std::mem::take(&mut self.handshakes).into_iter().zip(handshakes) {
            if !ready {
                self.handshakes.push(handshake);
                continue;
            }
            match handshake.advance(identity, &self.paired, self.code.as_ref()) {
                Ok(Progress::Waits(handshake)) => self.handshakes.push(handshake),
                Ok(Progress::Opens(newcomer)) => newcomers.push(newcomer),
                Err(Stranger) => {}
            }
        }
        for ((_, listener), _) in self.listeners.iter().zip(listeners).filter(|(_, ready)| **ready) {
            // One at a time, so that a flood of them can't hold up a sample.
            let Ok((stream, from)) = listener.accept() else { continue };
            let from = from.ip();
            if self.handshakes.iter().filter(|h| h.from == from).count() >= MOST_FROM_ONE_ADDRESS
                || stream.set_nonblocking(true).is_err()
            {
                continue;
            }
            stream.set_nodelay(true).ok();
            end_unanswered(&stream);
            if self.handshakes.len() >= MOST_HANDSHAKES {
                self.handshakes.remove(0);
            }
            let began = Instant::now();
            self.handshakes.push(Handshake { stream, from, began, pairing: false, stage: Stage::New, raw: Vec::new() });
        }
        newcomers
    }

    /// Whether a newcomer may stay, as much can change after its message 3. Pairing saves it first and
    /// then spends the code. Returns the name of a client that just paired.
    pub fn admit(&mut self, newcomer: &Newcomer) -> Result<Option<String>, Stranger> {
        let key = newcomer.channel.key;
        if !newcomer.pairing {
            return if self.paired.knows(&key) { Ok(None) } else { Err(Stranger) };
        }
        let code = self.code.as_ref().filter(|c| c.is_live()).ok_or(Stranger)?;
        let mut paired = self.paired.clone();
        let name = paired.add(&newcomer.name, key).to_owned();
        paired.lan |= code.lan;
        paired.port = self.port;
        paired.save(&self.folder).inspect_err(|e| report("save who paired", Err(e)))?;
        self.paired = paired;
        self.drop_code();
        Ok(Some(name))
    }

    /// Ends the code, and every pairing that was under way with it.
    fn drop_code(&mut self) {
        self.code = None;
        self.handshakes.retain(|h| !h.pairing);
    }

    pub fn has_code(&self) -> bool { self.code.is_some() }

    /// Makes a code in place of any earlier one. Returns it and when it expires, or why there is none.
    pub fn pair(&mut self, only: Option<Key>, lan: bool) -> Result<(String, u64), String> {
        self.drop_code();
        if !self.on {
            return Err("history is off".to_owned());
        }
        if self.identity.is_none() {
            self.identity = Some(Identity::load(&self.folder).map_err(|e| format!("can't use identity.key: {e}"))?);
        }
        self.code = Some(Code::new(only, lan).map_err(|e| format!("can't make a code: {e}"))?);
        self.look();
        let (Some(code), Some(identity), Some(reach)) = (&self.code, &self.identity, self.reach()) else {
            self.drop_code();
            let why = if machine::is_virtual() && !lan {
                "this is a virtual machine, where SpO2 listens only on Tailscale, and it has no Tailscale address. \
                 If you trust everyone on its private network, run: spo2 pair --lan"
            } else {
                "this computer has no private or Tailscale address to listen on"
            };
            return Err(why.to_owned());
        };
        Ok((code.text(identity, &machine::computer_name(), &reach), code.expires))
    }

    /// Forgets a client. Returns its key, whose connections are to end, and whether that was saved.
    pub fn unpair(&mut self, name: &str) -> Option<(Key, io::Result<()>)> {
        let at = self.paired.clients.iter().position(|c| c.name == name)?;
        let key = self.paired.clients.remove(at).key;
        // Allowing the private network was for those who were paired.
        self.paired.lan &= !self.paired.clients.is_empty();
        Some((key, self.paired.save(&self.folder)))
    }
}

#[cfg(test)]
#[path = "direct_tests.rs"]
mod tests;
