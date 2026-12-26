//! Who may reach this server without SSH: its own key, the clients it knows, and the code that adds one.
//! Nothing here prints a key or a secret, apart from the code itself.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64ct::{Base64UrlUnpadded, Encoding};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use snow::params::DHChoice;
use snow::resolvers::{CryptoResolver, DefaultResolver};

use crate::remote::Reach;
use crate::settings::{PRIVATE, replace, wall_secs};

pub const CODE_LIFE: Duration = Duration::from_secs(10 * 60);
const CODE_PREFIX: &str = "spo2-pair:";
const LONGEST_NAME: usize = 64;

/// An X25519 public key. Text is base64url without padding.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key(pub [u8; 32]);

impl Key {
    pub fn parse(text: &str) -> Option<Self> {
        let mut key = [0; 32];
        let len = Base64UrlUnpadded::decode(text, &mut key).ok()?.len();
        (len == key.len()).then_some(Self(key))
    }

    fn text(&self) -> String { Base64UrlUnpadded::encode_string(&self.0) }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("Key") }
}

impl Serialize for Key {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> { to.serialize_str(&self.text()) }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(from)?).ok_or_else(|| de::Error::custom("not a key"))
    }
}

/// This computer's own key pair, in `identity.key`. It never leaves the computer.
pub struct Identity {
    pub secret: [u8; 32],
    public: Key,
}

impl Identity {
    /// Reads the key, or makes it on first use.
    pub fn load(folder: &Path) -> io::Result<Self> {
        let path = folder.join("identity.key");
        if !path.exists() {
            let mut secret = [0; 32];
            getrandom::fill(&mut secret)?;
            let new = folder.join(format!("identity.{}", std::process::id()));
            OpenOptions::new().write(true).create(true).truncate(true).mode(PRIVATE).open(&new)?.write_all(&secret)?;
            // Unlike a rename, this never replaces a key that another program made just now.
            let linked = fs::hard_link(&new, &path);
            fs::remove_file(&new)?;
            linked.or_else(|e| if e.kind() == ErrorKind::AlreadyExists { Ok(()) } else { Err(e) })?;
        }
        let damaged = |_| io::Error::new(ErrorKind::InvalidData, "it isn't a key");
        let secret: [u8; 32] = fs::read(&path)?.try_into().map_err(damaged)?;
        let mut pair = DefaultResolver.resolve_dh(&DHChoice::Curve25519).expect("built with X25519");
        pair.set(&secret);
        let public = Key(pair.pubkey().try_into().expect("X25519 keys have 32 bytes"));
        Ok(Self { secret, public })
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PairedClient {
    pub name: String,
    pub key: Key,
    pub paired_at: u64,
}

/// What `paired.json` holds. Only the server writes it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Paired {
    /// Picked once, as clients keep it.
    pub port: Option<u16>,
    /// Whether the user allowed the private network of a virtual machine.
    pub lan: bool,
    pub clients: Vec<PairedClient>,
}

impl Paired {
    fn path(folder: &Path) -> PathBuf { folder.join("paired.json") }

    pub fn load(folder: &Path) -> io::Result<Self> {
        match fs::read(Self::path(folder)) {
            Ok(text) => Ok(serde_json::from_slice(&text)?),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, folder: &Path) -> io::Result<()> {
        replace(&Self::path(folder), (serde_json::to_string_pretty(self)? + "\n").as_bytes(), PRIVATE)
    }

    pub fn knows(&self, key: &Key) -> bool { self.clients.iter().any(|c| c.key == *key) }

    /// Adds a client under a name no other has. One that pairs again replaces itself.
    pub fn add(&mut self, name: &str, key: Key) -> &str {
        self.clients.retain(|c| c.key != key);
        let name = Some(clean(name)).filter(|n| !n.is_empty()).unwrap_or_else(|| "client".to_owned());
        let taken = |name: &String| self.clients.iter().any(|c| c.name == *name);
        let numbered = (2..).map(|n| format!("{name} {n}"));
        let name = std::iter::once(name.clone()).chain(numbered).find(|n| !taken(n)).expect("numbers don't end");
        self.clients.push(PairedClient { name, key, paired_at: wall_secs() });
        &self.clients.last().expect("just added").name
    }
}

/// A name from another computer, fit to print.
fn clean(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(LONGEST_NAME).collect();
    name.trim().to_owned()
}

/// A name for the server's entry on a client, which `server_list::check_name` accepts.
fn entry_name(label: &str) -> String {
    let words: Vec<_> = label.split_whitespace().collect();
    let name = words.join("-").trim_start_matches('-').to_owned();
    if name.is_empty() { "server".to_owned() } else { name }
}

/// The one-time secret of a pairing under way. It is only ever in memory.
pub struct Code {
    pub secret: [u8; 32],
    /// The only client that may use it, if the user's app asked for it.
    pub only: Option<Key>,
    pub lan: bool,
    made: Instant,
    pub expires: u64,
}

#[derive(Serialize)]
struct CodeText<'a> {
    version: u32,
    key: Key,
    secret: String,
    name: String,
    label: String,
    #[serde(flatten)]
    reach: &'a Reach,
}

impl Code {
    pub fn new(only: Option<Key>, lan: bool) -> io::Result<Self> {
        let mut secret = [0; 32];
        getrandom::fill(&mut secret)?;
        Ok(Self { secret, only, lan, made: Instant::now(), expires: wall_secs() + CODE_LIFE.as_secs() })
    }

    /// Both clocks count: one stops while the computer sleeps, and the other can be set back.
    pub fn is_live(&self) -> bool { self.made.elapsed() < CODE_LIFE && wall_secs() < self.expires }

    pub fn ends(&self) -> Instant { self.made + CODE_LIFE }

    /// The line to paste into a client. `label` is what the computer calls itself.
    pub fn text(&self, identity: &Identity, label: &str, reach: &Reach) -> String {
        let label = clean(label);
        let secret = Base64UrlUnpadded::encode_string(&self.secret);
        let text = CodeText { version: 1, key: identity.public, secret, name: entry_name(&label), label, reach };
        let json = serde_json::to_vec(&text).expect("codes have string keys");
        CODE_PREFIX.to_owned() + &Base64UrlUnpadded::encode_string(&json)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::server_list::check_name;

    #[test]
    fn an_identity_is_made_once_and_only_its_user_can_read_it() {
        let folder = std::env::temp_dir().join(format!("spo2-identity-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let first = Identity::load(&folder).unwrap();
        assert_eq!(Identity::load(&folder).unwrap().secret, first.secret);
        let files: Vec<_> = fs::read_dir(&folder).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].metadata().unwrap().permissions().mode() & 0o777, 0o600);
        // One that can't be read is left for the user, as replacing it would lock every client out.
        fs::write(folder.join("identity.key"), "short").unwrap();
        assert!(Identity::load(&folder).is_err());
        assert_eq!(fs::read(folder.join("identity.key")).unwrap(), b"short");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn names_from_other_computers_are_safe_to_print_and_unique() {
        let mut paired = Paired::default();
        assert_eq!(paired.add("Ada\u{1b}[2J's Laptop\n", Key([1; 32])), "Ada[2J's Laptop");
        assert_eq!(paired.add("Ada[2J's Laptop", Key([2; 32])), "Ada[2J's Laptop 2");
        assert_eq!(paired.add(" ", Key([3; 32])), "client");
        assert_eq!(paired.add(&"x".repeat(500), Key([1; 32])).len(), LONGEST_NAME);
        assert_eq!(paired.clients.len(), 3);
    }

    #[test]
    fn a_server_with_spaces_in_its_name_gets_one_ssh_would_take() {
        for (label, name) in [("Ada's Mac Studio", "Ada's-Mac-Studio"), ("build-01", "build-01"), (" - ", "server"), ("", "server")] {
            assert_eq!(entry_name(label), name);
            assert!(check_name(name).is_ok());
        }
    }
}
