use std::fs;
use std::io::{BufRead, BufReader};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use base64ct::{Base64UrlUnpadded, Encoding};
use serde_json::{Value, json};

use super::*;
use crate::serve::tests::run_server;

const NOTHING: &[u8] = &[];

/// This computer, standing in for its networks.
fn loopback(_: bool) -> Vec<IpAddr> { vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()] }

/// A home folder that is gone afterwards. Short, as a socket's path has to fit in 104 bytes.
struct Home(PathBuf);

impl Home {
    fn new(test: &str) -> Self {
        let home = Self(format!("/tmp/spo2-{}-{test}", std::process::id()).into());
        fs::create_dir_all(home.folder()).unwrap();
        home
    }

    fn folder(&self) -> PathBuf { machine::data_dir(&self.0) }
}

impl Drop for Home {
    fn drop(&mut self) { fs::remove_dir_all(&self.0).ok(); }
}

/// A client on this computer.
struct Local(BufReader<UnixStream>);

impl Local {
    fn connect(home: &Home) -> Self {
        let stream = UnixStream::connect(home.folder().join("server.sock")).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        Self(BufReader::new(stream))
    }

    fn say(&mut self, message: &Value) { writeln!(self.0.get_mut(), "{message}").unwrap(); }

    fn next(&mut self, kind: &str) -> Value {
        loop {
            let mut line = String::new();
            assert!(self.0.read_line(&mut line).unwrap() > 0, "the server ended before {kind}");
            let message: Value = serde_json::from_str(&line).unwrap();
            if message["type"] == kind {
                return message;
            }
        }
    }

    fn code(&mut self, ask: Value) -> Offer {
        self.say(&ask);
        Offer::read(self.next("code")["code"].as_str().unwrap())
    }
}

/// What a pairing code says.
#[derive(Clone)]
struct Offer(Value);

impl Offer {
    fn read(code: &str) -> Self {
        let json = Base64UrlUnpadded::decode_vec(code.strip_prefix("spo2-pair:").unwrap()).unwrap();
        Self(serde_json::from_slice(&json).unwrap())
    }

    fn bytes(&self, field: &str) -> [u8; 32] {
        Base64UrlUnpadded::decode_vec(self.0[field].as_str().unwrap()).unwrap().try_into().unwrap()
    }

    fn at(&self) -> SocketAddr { (Ipv4Addr::LOCALHOST, self.0["port"].as_u64().unwrap() as u16).into() }
}

/// A client on another computer, written from `docs/server.md`.
struct Remote {
    stream: TcpStream,
    noise: TransportState,
    plain: Vec<u8>,
}

fn frame_of(bytes: &[u8]) -> Vec<u8> { [&(bytes.len() as u16).to_be_bytes()[..], bytes].concat() }

fn read_frame(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut len = [0; 2];
    stream.read_exact(&mut len)?;
    let mut bytes = vec![0; u16::from_be_bytes(len).into()];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn initiator(offer: &Offer, me: &[u8; 32], pairing: bool) -> HandshakeState {
    let (first, name) = if pairing { (2, "Noise_XKpsk0_25519_ChaChaPoly_BLAKE2s") } else { (1, "Noise_XK_25519_ChaChaPoly_BLAKE2s") };
    let (key, secret, prologue) = (offer.bytes("key"), offer.bytes("secret"), [&b"spo2 direct "[..], &[first]].concat());
    let mut builder = snow::Builder::new(name.parse().unwrap()).prologue(&prologue).unwrap();
    builder = builder.local_private_key(me).unwrap().remote_public_key(&key).unwrap();
    if pairing {
        builder = builder.psk(0, &secret).unwrap();
    }
    builder.build_initiator().unwrap()
}

fn connect(at: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect(at).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream
}

/// The first byte and message 1.
fn first_words(noise: &mut HandshakeState, pairing: bool) -> Vec<u8> {
    let mut message = [0; 256];
    let len = noise.write_message(&[], &mut message).unwrap();
    [&[if pairing { 2 } else { 1 }], &frame_of(&message[..len])[..]].concat()
}

/// Everything the server says to `words` before it hangs up.
fn answer(at: SocketAddr, words: &[u8]) -> Vec<u8> {
    let mut stream = connect(at);
    stream.write_all(words).unwrap();
    let mut said = Vec::new();
    match stream.read_to_end(&mut said) {
        Err(e) if e.kind() != ErrorKind::ConnectionReset => panic!("the server didn't hang up: {e}"),
        _ => said,
    }
}

impl Remote {
    /// Shakes hands and says `open`. The server may still hang up instead of its `hello`.
    fn open(offer: &Offer, me: &[u8; 32], pairing: bool, open: &Value) -> io::Result<Self> {
        let mut noise = initiator(offer, me, pairing);
        let mut stream = connect(offer.at());
        stream.write_all(&first_words(&mut noise, pairing))?;
        noise.read_message(&read_frame(&mut stream)?, &mut [0; 256]).unwrap();
        let mut message = [0; 256];
        let len = noise.write_message(&[], &mut message).unwrap();
        stream.write_all(&frame_of(&message[..len]))?;
        let mut remote = Self { stream, noise: noise.into_transport_mode().unwrap(), plain: Vec::new() };
        remote.say(format!("{open}\n").as_bytes())?;
        Ok(remote)
    }

    fn pair(offer: &Offer, me: &[u8; 32], name: &str) -> io::Result<Self> {
        Self::open(offer, me, true, &json!({"type": "open", "name": name}))
    }

    fn say(&mut self, plain: &[u8]) -> io::Result<()> {
        let mut frame = vec![0; plain.len() + 16];
        self.noise.write_message(plain, &mut frame).unwrap();
        self.stream.write_all(&frame_of(&frame))
    }

    fn next(&mut self, kind: &str) -> io::Result<Value> {
        loop {
            while let Some(end) = self.plain.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.plain.drain(..=end).collect();
                let message: Value = serde_json::from_slice(&line).unwrap();
                if message["type"] == kind {
                    return Ok(message);
                }
            }
            let frame = read_frame(&mut self.stream)?;
            let mut plain = vec![0; frame.len()];
            let len = self.noise.read_message(&frame, &mut plain).unwrap();
            self.plain.extend_from_slice(&plain[..len]);
        }
    }
}

#[test]
fn listens_only_on_tailscale_and_private_addresses() {
    let interfaces = [
        ("docker0", vec!["172.17.0.1"]),
        ("en0", vec!["192.168.1.5", "203.0.113.7", "2001:db8::1", "fd00::5", "fe80::1", "169.254.3.4"]),
        // A provider's shared range is not a tailnet.
        ("ppp0", vec!["100.64.0.9"]),
        ("lo0", vec!["127.0.0.1", "::1", "0.0.0.0", "::"]),
        ("tailscale0", vec!["100.100.1.2"]),
        ("utun4", vec!["100.101.1.2", "fd7a:115c:a1e0::2", "2001:db8::2"]),
    ];
    let interfaces = interfaces.map(|(name, ips)| (name.to_owned(), ips.into_iter().map(str::to_owned).collect()));
    let texts = |lan| allowed(&interfaces, lan).iter().map(IpAddr::to_string).collect::<Vec<_>>();
    let tailnet = ["100.100.1.2", "100.101.1.2", "fd7a:115c:a1e0::2"];
    assert_eq!(texts(false), tailnet);
    assert_eq!(texts(true), [&tailnet[..], &["172.17.0.1", "192.168.1.5", "fd00::5"]].concat());
}

#[test]
fn a_client_pairs_once_comes_back_by_key_and_is_cut_off_when_removed() {
    let home = Home::new("pair");
    let server = run_server(&home.0, loopback);
    let mut local = Local::connect(&home);
    let hello = local.next("hello");
    assert_eq!((&hello["pair"], hello.get("port")), (&json!(true), None));

    let offer = local.code(json!({"type": "pair"}));
    assert_eq!(offer.0["addresses"], json!(["127.0.0.1", "::1"]));
    let me = [7; 32];
    let mut remote = Remote::pair(&offer, &me, "Laptop").unwrap();
    let hello = remote.next("hello").unwrap();
    assert_eq!((&hello["port"], &hello["addresses"]), (&offer.0["port"], &offer.0["addresses"]));
    assert_eq!((&hello["history"], hello.get("exe")), (&json!(true), None));
    let minutes = remote.next("minutes").unwrap();
    assert_eq!((minutes["minutes"].as_array().unwrap().len(), minutes.get("since")), (2, None));
    remote.next("sample").unwrap();
    assert_eq!(local.next("paired")["name"], "Laptop");
    for file in ["identity.key", "paired.json"] {
        assert_eq!(fs::metadata(home.folder().join(file)).unwrap().permissions().mode() & 0o777, 0o600, "{file}");
    }

    // The code is spent, for its first user too.
    assert_eq!(answer(offer.at(), &first_words(&mut initiator(&offer, &me, true), true)), NOTHING);

    let last = &minutes["minutes"][1]["at"];
    let open = json!({"type": "open", "since": last, "history_id": hello["history_id"]});
    let mut again = Remote::open(&offer, &me, false, &open).unwrap();
    let resumed = again.next("minutes").unwrap();
    assert_eq!((&resumed["since"], resumed["minutes"].as_array().unwrap().len()), (last, 1));

    local.say(&json!({"type": "unpair", "name": "Laptop"}));
    assert_eq!(local.next("unpaired")["name"], "Laptop");
    let asked = Instant::now();
    for client in [&mut remote, &mut again] {
        while client.next("sample").is_ok() {
            assert!(asked.elapsed() < Duration::from_millis(500), "still connected");
        }
    }
    // Nobody is left to listen for.
    assert!(TcpStream::connect(offer.at()).is_err());
    local.say(&json!({"type": "quit"}));
    server.join().unwrap();
}

#[test]
fn strangers_learn_nothing() {
    let home = Home::new("strangers");
    let server = run_server(&home.0, loopback);
    let mut local = Local::connect(&home);
    let replaced = local.code(json!({"type": "pair"}));
    let friend = snow::Builder::new("Noise_XK_25519_ChaChaPoly_BLAKE2s".parse().unwrap()).generate_keypair().unwrap();
    let key = Base64UrlUnpadded::encode_string(&friend.public);
    let offer = local.code(json!({"type": "pair", "for": key}));
    let at = offer.at();
    let mut wrong = offer.clone();
    wrong.0["key"] = json!(Base64UrlUnpadded::encode_string(&[9; 32]));

    let me = [7; 32];
    assert_eq!(answer(at, &first_words(&mut initiator(&replaced, &me, true), true)), NOTHING, "a replaced code");
    assert_eq!(answer(at, &first_words(&mut initiator(&wrong, &me, true), true)), NOTHING, "another server's key");
    assert_eq!(answer(at, &first_words(&mut initiator(&wrong, &me, false), false)), NOTHING, "another server's key");
    // The first byte is part of what is signed, so one handshake can't be passed off as the other.
    let mut swapped = first_words(&mut initiator(&offer, &me, true), true);
    swapped[0] = 1;
    assert_eq!(answer(at, &swapped), NOTHING);
    assert_eq!(answer(at, b"GET / HTTP/1.1\r\n\r\n"), NOTHING);
    assert_eq!(answer(at, &[2, 0xff, 0xff]), NOTHING, "a message longer than any handshake's");

    // These know the server's key, so they get message 2, which tells them no more than that.
    for pairing in [false, true] {
        let mut stranger = Remote::open(&offer, &me, pairing, &json!({"type": "open"})).unwrap();
        assert!(stranger.next("hello").is_err());
    }
    // None of them used up the code.
    let friend: [u8; 32] = friend.private.try_into().unwrap();
    let recorded = first_words(&mut initiator(&offer, &friend, true), true);
    Remote::pair(&offer, &friend, "Laptop").unwrap().next("hello").unwrap();
    assert_eq!(answer(at, &recorded), NOTHING, "a replay");
    local.say(&json!({"type": "quit"}));
    server.join().unwrap();
}

#[test]
fn a_paired_client_can_only_watch() {
    let home = Home::new("only");
    let server = run_server(&home.0, loopback);
    let mut local = Local::connect(&home);
    let offer = local.code(json!({"type": "pair"}));
    let mut remote = Remote::pair(&offer, &[7; 32], "Laptop").unwrap();
    local.next("paired");
    for not_allowed in [
        r#"{"type":"measure","on":true}"#,
        r#"{"type":"pair"}"#,
        r#"{"type":"unpair","name":"Laptop"}"#,
        r#"{"type":"reload"}"#,
        r#"{"type":"forget"}"#,
        r#"{"type":"quit"}"#,
        "not json",
    ] {
        remote.say(format!("{not_allowed}\n").as_bytes()).unwrap();
    }
    // Lines don't have to match frames.
    remote.say(br#"{"type":"connections","#).unwrap();
    remote.say(b"\"since\":0}\n").unwrap();
    remote.next("connections").unwrap();
    // A run that started, or a code that was made, would show by the next sample. A reload would have
    // turned history off, as there is no config.json, and with that ended this connection.
    remote.next("sample").unwrap();
    let mut fresh = Local::connect(&home);
    assert_eq!(fresh.next("record")["run"], Value::Null);
    assert_eq!(Paired::load(&home.folder()).unwrap().clients.len(), 1);
    remote.next("sample").unwrap();
    local.say(&json!({"type": "quit"}));
    server.join().unwrap();
}

#[test]
fn silent_and_flooding_peers_dont_delay_samples() {
    let home = Home::new("flood");
    let server = run_server(&home.0, loopback);
    let mut local = Local::connect(&home);
    let offer = local.code(json!({"type": "pair"}));
    let at = offer.at();
    let mut remote = Remote::pair(&offer, &[7; 32], "Laptop").unwrap();
    local.next("sample");

    let done = std::sync::Arc::new(AtomicBool::new(false));
    let stop = std::sync::Arc::clone(&done);
    let flood = thread::spawn(move || {
        // A paired client that never reads, and asks for all it can.
        let requests = "{\"type\":\"connections\",\"since\":0}\n".repeat(512);
        let garbage = [&[1, 0, 48], &[0xa5; 48][..]].concat();
        remote.stream.set_write_timeout(Some(Duration::from_millis(50))).unwrap();
        let mut takes = true;
        while !stop.load(Ordering::Relaxed) {
            takes = takes && remote.say(requests.as_bytes()).is_ok();
            TcpStream::connect(at).and_then(|mut s| s.write_all(&garbage)).ok();
            // Any faster, and this computer runs out of ports for the other tests.
            thread::sleep(Duration::from_millis(5));
        }
    });
    let mut slowest = Duration::ZERO;
    for _ in 0..3 {
        let began = Instant::now();
        local.next("sample");
        slowest = slowest.max(began.elapsed());
    }
    done.store(true, Ordering::Relaxed);
    flood.join().unwrap();
    assert!(slowest < Duration::from_millis(1500), "{slowest:?} between samples a second apart");

    // Two silent ones from an address are all it gets, until their time is up.
    thread::sleep(Duration::from_millis(100));
    let silent = [connect(at), connect(at)];
    thread::sleep(Duration::from_millis(100));
    assert_eq!(answer(at, &[]), NOTHING);
    drop(silent);
    local.say(&json!({"type": "quit"}));
    server.join().unwrap();
}

/// Lets `direct` do what it can until `done`.
fn serve_until(direct: &mut Direct, mut done: impl FnMut(&Direct) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(direct) {
        assert!(Instant::now() < deadline, "nothing came of it");
        let ready = vec![true; direct.fds().count()];
        direct.serve(&ready);
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn an_expired_code_is_worth_nothing_and_nothing_listens_after_it() {
    let home = Home::new("expired");
    let mut direct = Direct::empty(&home.folder(), true);
    direct.addresses = loopback;
    let (code, _) = direct.pair(None, false).unwrap();
    let offer = Offer::read(&code);
    direct.code.as_mut().unwrap().expires = 0;
    let words = first_words(&mut initiator(&offer, &[7; 32], true), true);
    let stranger = thread::spawn(move || answer(offer.at(), &words));
    serve_until(&mut direct, |_| stranger.is_finished());
    assert_eq!(stranger.join().unwrap(), NOTHING);
    assert!(direct.tend(), "whoever waits is told");
    assert!(direct.reach().is_none() && direct.fds().next().is_none());
}

#[test]
fn listeners_follow_the_addresses() {
    static MOVED: AtomicBool = AtomicBool::new(false);
    let home = Home::new("moved");
    let mut direct = Direct::empty(&home.folder(), true);
    direct.addresses = |_| vec![if MOVED.load(Ordering::Relaxed) { Ipv6Addr::LOCALHOST.into() } else { Ipv4Addr::LOCALHOST.into() }];
    direct.pair(None, false).unwrap();
    let before = direct.reach().unwrap();
    MOVED.store(true, Ordering::Relaxed);
    direct.looked = Instant::now().checked_sub(LOOK_AGAIN);
    direct.tend();
    let after = direct.reach().unwrap();
    assert_eq!((&before.addresses[..], &after.addresses[..]), (&["127.0.0.1".to_owned()][..], &["::1".to_owned()][..]));
    assert_eq!(before.port, after.port);
    assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, before.port)).is_err());
    assert!(TcpStream::connect((Ipv6Addr::LOCALHOST, after.port)).is_ok());
}
