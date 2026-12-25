//! Remote commands against a stand-in for `ssh` that prints a banner, then hands the command to a
//! login shell as sshd does.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, process};

const SPO2: &str = env!("CARGO_BIN_EXE_spo2");
const FAKE_SSH: &str = r#"#!/bin/sh
echo '** WARNING: connection is not using a post-quantum key exchange algorithm.' >&2
echo '*** Authorized use only. ***' >&2
for command; do :; done
export HOME="$REMOTE_HOME"
exec "$LOGIN_SHELL" -c "$command"
"#;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) { fs::remove_dir_all(&self.0).ok(); }
}

#[test]
fn servers_work_whatever_their_login_shell_and_say_what_went_wrong() {
    for shell in ["/bin/sh", "/bin/zsh", "/bin/tcsh"].into_iter().filter(|s| Path::new(s).is_file()) {
        let name = shell.rsplit('/').next().unwrap();
        let root = Folder(env::temp_dir().join(format!("spo2-login-{}-{name}", process::id())));
        let (client, remote, ssh) = (root.0.join("client"), root.0.join("remote"), root.0.join("ssh"));
        fs::create_dir_all(&client).unwrap();
        fs::create_dir_all(remote.join(".local/bin")).unwrap();
        std::os::unix::fs::symlink(env::var_os("SPO2_SERVER").unwrap_or_else(|| SPO2.into()), remote.join(".local/bin/spo2")).unwrap();
        fs::write(&ssh, FAKE_SSH).unwrap();
        fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
        let spo2 = |args: &[&str]| {
            let out = Command::new(env::var_os("SPO2_CLIENT").unwrap_or_else(|| SPO2.into()))
                .args(args)
                .env("HOME", &client)
                .env("REMOTE_HOME", &remote)
                .env("SPO2_SSH", &ssh)
                .env("LOGIN_SHELL", shell)
                .output()
                .unwrap();
            let text = |bytes| String::from_utf8(bytes).unwrap();
            (out.status.code(), text(out.stdout), text(out.stderr))
        };

        let (code, _, err) = spo2(&["servers", "add", "box"]);
        assert_eq!(code, Some(0), "{shell}: {err}");
        let (code, out, err) = spo2(&["run", "--on", "box", "--", "printf", "%s|", "=ls", "!x", "a'b\\", "l1\nl2"]);
        assert_eq!((code, out.as_str()), (Some(0), "=ls|!x|a'b\\|l1\nl2|"), "{shell}: {err}");
        for ask in [&["now", "--on", "box", "--pid", "99999999"][..], &["history", "--on", "box"]] {
            let (code, _, err) = spo2(ask);
            let local = Command::new(SPO2).args([&ask[..1], &ask[3..]].concat()).env("HOME", &remote).output().unwrap();
            let wanted = String::from_utf8(local.stderr).unwrap().replacen("spo2: ", "spo2: box: ", 1);
            assert_eq!((code, err), (Some(1), wanted), "{shell}");
        }
    }
}
