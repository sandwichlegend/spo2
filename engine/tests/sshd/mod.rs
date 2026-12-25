//! A real sshd on this computer for the tests of the engine and the app. The server and its client
//! each have a home folder of their own.

use std::fs::{self, Permissions};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

const SSHD: &str = "/usr/sbin/sshd";

pub struct Sshd {
    /// The file `logins` in here gets a line for each connection.
    pub root: PathBuf,
    /// Its SSH config names `box` and `idle-box`, which are this server, and `offline-box`, where nothing answers.
    pub client: PathBuf,
    pub remote: PathBuf,
    pub port: u16,
    pub process: Child,
}

impl Sshd {
    /// `None` on a computer without sshd.
    pub fn start(tag: &str, login_shell: &str) -> Option<Self> {
        if !Path::new(SSHD).is_file() {
            return None;
        }
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        // A socket in here has room for no more than about 100 letters.
        let root = PathBuf::from(format!("/tmp/spo2-{}-{tag}-{id}", std::process::id()));
        let (client, remote) = (root.join("client"), root.join("remote"));
        fs::create_dir_all(client.join(".ssh")).unwrap();
        fs::create_dir_all(remote.join(".local/bin")).unwrap();

        keygen(&root.join("host_key"));
        let key = keygen(&root.join("client_key"));
        write(&root.join("authorized_keys"), &format!("command=\"{}/login\" {key}", root.display()), 0o600);
        let login = format!(
            "#!/bin/sh\necho >> {}/logins\nexport HOME={} SPO2_NO_APP_FALLBACK=1 PATH=/usr/bin:/bin\nexec {login_shell} -c \"$SSH_ORIGINAL_COMMAND\"\n",
            root.display(),
            remote.display(),
        );
        write(&root.join("login"), &login, 0o755);
        let (port, unused) = (free_port(), free_port());
        let config = format!(
            "ListenAddress 127.0.0.1:{port}\nHostKey {0}/host_key\nAuthorizedKeysFile {0}/authorized_keys\nPidFile none\n\
             MaxStartups 100\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nUsePAM no\nStrictModes no\n",
            root.display(),
        );
        write(&root.join("sshd_config"), &config, 0o600);
        let config = format!(
            "Host box idle-box offline-box\nHostName 127.0.0.1\nIdentityFile {}/client_key\nIdentitiesOnly yes\n\
             Host box idle-box\nPort {port}\nHost offline-box\nPort {unused}\n",
            root.display(),
        );
        write(&client.join(".ssh/config"), &config, 0o600);
        let process = serve(&root, port);
        Some(Self { root, client, remote, port, process })
    }

    /// Has the client trust `key`, or the server's own.
    pub fn trust(&self, key: Option<&str>) {
        let own = fs::read_to_string(self.root.join("host_key.pub")).unwrap();
        let line = format!("[127.0.0.1]:{} {}", self.port, key.unwrap_or(&own));
        write(&self.client.join(".ssh/known_hosts"), &line, 0o600);
    }

    /// Ends every connection with what it runs, and refuses new ones.
    pub fn stop(&mut self) {
        let mut started = children(self.process.id());
        let mut next = 0;
        while let Some(&pid) = started.get(next) {
            started.extend(children(pid));
            next += 1;
        }
        self.process.kill().ok();
        for pid in started {
            // SAFETY: our own sshd started it.
            unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        }
        self.process.wait().ok();
    }
}

impl Drop for Sshd {
    fn drop(&mut self) {
        self.stop();
        fs::remove_dir_all(&self.root).ok();
    }
}

pub fn serve(root: &Path, port: u16) -> Child {
    let mut sshd = Command::new(SSHD)
        .arg("-Def")
        .arg(root.join("sshd_config"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(sshd.try_wait().unwrap().is_none(), "sshd ended early");
        thread::sleep(Duration::from_millis(25));
    }
    sshd
}

/// Makes a key pair, and returns the public half.
pub fn keygen(file: &Path) -> String {
    let made = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(file).status().unwrap();
    assert!(made.success(), "ssh-keygen failed");
    fs::read_to_string(file.with_extension("pub")).unwrap()
}

/// The processes that `pid` started and that still run.
pub fn children(pid: u32) -> Vec<u32> {
    let listed = Command::new("pgrep").args(["-P", &pid.to_string()]).output().unwrap().stdout;
    String::from_utf8(listed).unwrap().lines().map(|pid| pid.parse().unwrap()).collect()
}

pub fn write(file: &Path, text: &str, mode: u32) {
    fs::write(file, text).unwrap();
    fs::set_permissions(file, Permissions::from_mode(mode)).unwrap();
}

fn free_port() -> u16 { TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() }
