//! The scripts sent over SSH, and how to read what went wrong. The app compiles this file too.

/// Copies the new `spo2` of `size` bytes from stdin into place. A lost connection ends stdin just as
/// the end of the file does, so only the size tells that all of it came. Each copy has its own file,
/// as one cut off here may still be writing there when the next starts.
pub fn install_script(size: usize) -> String {
    format!(r#"dir="$HOME/.local/bin"
part="$dir/spo2.part.$$"
mkdir -p "$dir" &&
cat > "$part" &&
[ $(wc -c < "$part") -eq {size} ] &&
chmod 0755 "$part" &&
version=$("$part" --version) &&
mv -f "$part" "$dir/spo2" || {{ rm -f "$part"; exit 1; }}
printf '%s\n' "$version""#)
}

/// Prints the system and its processor, tab-separated.
pub const SYSTEM_SCRIPT: &str = "printf '__SPO2_SYS__\\t%s\\t%s\\n' \"$(uname -s)\" \"$(uname -m)\"; ";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshFailure {
    UntrustedHost,
    HostKeyChanged(String),
    AuthFailed(String),
    Unreachable(String),
}

/// What to pass to `ssh` so that `sh` runs `script`, whatever the login shell is. In single quotes,
/// csh still expands `!` and rejects newlines, and fish still unescapes `\\` and `\'`. So those go
/// as octal, for `printf` to undo. `exec` leaves no login shell between sshd and `spo2`.
pub fn login_command(script: &str) -> String {
    let mut out = String::from(r#"exec sh -c 'eval "$(printf %b "$1")"' sh '"#);
    for b in script.bytes() {
        if matches!(b, b' '..=b'~') && !matches!(b, b'\'' | b'\\' | b'!') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("\\0{b:03o}"));
        }
    }
    out.push('\'');
    out
}

fn shell_quote(arg: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_./:+,@%".contains(&b);
    if !arg.is_empty() && arg.bytes().all(plain) {
        return arg.to_owned();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

fn find_spo2(or_else: &str) -> String {
    format!(
        "export PATH=\"$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH\"; \
if [ -x \"$HOME/.local/bin/spo2\" ]; then SPO2=\"$HOME/.local/bin/spo2\"; \
elif command -v spo2 >/dev/null 2>&1; then SPO2=\"$(command -v spo2)\"; \
elif [ -z \"${{SPO2_NO_APP_FALLBACK:-}}\" ] && [ -x /Applications/SpO2.app/Contents/Helpers/spo2 ]; then SPO2=/Applications/SpO2.app/Contents/Helpers/spo2; \
else {or_else}; fi; "
    )
}

pub fn probe_script() -> String {
    format!(
        "{SYSTEM_SCRIPT}{}printf '__SPO2_VER__\\t'; \"$SPO2\" --version 2>&1 || true; \"$SPO2\" stream --once 2>&1",
        find_spo2("echo '__SPO2_MISSING__'; exit 0")
    )
}

pub fn remote_spo2_script(args: &[String], dir: Option<&str>, start_home: bool) -> String {
    let mut script = find_spo2("echo '__SPO2_MISSING__' >&2; exit 127");
    if let Some(dir) = dir {
        let target = if dir == "~" {
            "\"$HOME\"".to_owned()
        } else if let Some(rest) = dir.strip_prefix("~/") {
            format!("\"$HOME/\"{}", shell_quote(rest))
        } else {
            shell_quote(dir)
        };
        let shown = shell_quote(dir);
        script.push_str(&format!(
            "cd -- {target} || {{ printf 'spo2: can'\\''t enter %s\\n' {shown} >&2; exit 125; }}; "
        ));
    } else if start_home {
        script.push_str("cd \"$HOME\" || exit 125; ");
    }
    script.push_str("exec \"$SPO2\"");
    for arg in args {
        script.push(' ');
        script.push_str(&shell_quote(arg));
    }
    script
}

/// Without what ssh prints on connections that work.
fn telling_lines(stderr: &str) -> impl DoubleEndedIterator<Item = &str> {
    stderr.lines().map(|l| l.trim().trim_matches(['@', ' '])).filter(|l| {
        !l.is_empty()
            && !l.starts_with("** ")
            && !l.starts_with("Warning: Permanently added")
            && !l.starts_with("Pseudo-terminal")
    })
}

pub fn classify_ssh_error(stderr: &str) -> SshFailure {
    let find = |tells: fn(&str) -> bool| {
        telling_lines(stderr).find(|l| tells(&l.to_ascii_lowercase())).map(str::to_owned)
    };
    if let Some(line) = find(|l| {
        l.contains("remote host identification has changed")
            || (l.starts_with("offending ") && l.contains(" key"))
            || (l.contains("host key for") && l.contains("has changed"))
    }) {
        return SshFailure::HostKeyChanged(line);
    }
    if find(|l| {
        l.contains("host key verification failed")
            || (l.contains("no ") && l.contains("host key is known for"))
            || l.contains("the authenticity of host")
    })
    .is_some()
    {
        return SshFailure::UntrustedHost;
    }
    if let Some(line) = find(|l| {
        l.contains("permission denied (")
            || l.contains("agent refused operation")
            || l.contains("signing failed")
            || l.contains("too many authentication failures")
            || l.contains("no more authentication methods")
            || l.contains("authentication failed")
    }) {
        return SshFailure::AuthFailed(line);
    }
    // These name the cause, and ssh prints vaguer lines after them.
    let cause = find(|l| {
        l.starts_with("ssh: ") || l.contains("open failed: ") || l.contains("bad configuration option")
    });
    let last = || telling_lines(stderr).next_back().unwrap_or("can't reach server over SSH").to_owned();
    SshFailure::Unreachable(cause.unwrap_or_else(last))
}

/// Why a remote command failed: what `spo2` said there, or else the last line. A server's banner
/// and its shell's startup files may print before either.
pub fn short_reason(stderr: &str, fallback: &str) -> String {
    telling_lines(stderr)
        .rev()
        .find_map(|l| l.strip_prefix("spo2: "))
        .or_else(|| telling_lines(stderr).next_back())
        .unwrap_or(fallback)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};

    use super::*;

    const NOISE: &str = "** WARNING: connection is not using a post-quantum key exchange algorithm.\n\
** This session may be vulnerable to \"store now, decrypt later\" attacks.\n\
*** Authorized use only. Offending users lose access. ***\n";

    #[test]
    fn every_login_shell_passes_arguments_through_unchanged() {
        let long = "x".repeat(20_000);
        let args = [
            "a'b", "$HOME", "`id`", "", "=ls", "a=b", "*", "~", "!x", "it's !! 'q'", "back\\slash", "two\\\\", "end\\",
            "é", "l1\nl2\n", "tab\t", "{a,b}", "%s\\n", "\"", &long,
        ];
        let quoted: Vec<String> = args.iter().map(|a| shell_quote(a)).collect();
        let command = login_command(&format!("printf '%s\\0' {}", quoted.join(" ")));
        let wanted: String = args.iter().map(|a| format!("{a}\0")).collect();
        for shell in ["sh", "bash", "zsh", "dash", "ksh", "tcsh", "fish"] {
            let folders = ["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"];
            let Some(path) = folders.iter().map(|f| Path::new(f).join(shell)).find(|p| p.is_file()) else { continue };
            let out = Command::new(path).arg("-c").arg(&command).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), wanted, "{shell}: {}", String::from_utf8_lossy(&out.stderr));
        }
    }

    #[test]
    fn a_copy_that_is_cut_off_leaves_the_old_spo2_in_place() {
        let home = std::env::temp_dir().join(format!("spo2 install {}", std::process::id()));
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("spo2"), "old").unwrap();
        let new = "#!/bin/sh\necho spo2 9.9.9\n";
        let copy = |sent: &str| {
            let mut sh = Command::new("sh")
                .args(["-c", &login_command(&install_script(new.len()))])
                .env("HOME", &home)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            sh.stdin.take().unwrap().write_all(sent.as_bytes()).unwrap();
            let out = sh.wait_with_output().unwrap();
            let files = fs::read_dir(&bin).unwrap().count();
            (out.status.success(), String::from_utf8(out.stdout).unwrap(), fs::read_to_string(bin.join("spo2")).unwrap(), files)
        };
        assert_eq!(copy(&new[..20]), (false, String::new(), "old".to_owned(), 1));
        assert_eq!(copy(new), (true, "spo2 9.9.9\n".to_owned(), new.to_owned(), 1));
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn ssh_failures_are_told_apart_and_name_their_cause_behind_a_banner() {
        let reached = |words: &str| SshFailure::Unreachable(words.to_owned());
        let refused = "ssh: connect to host 10.0.0.9 port 22: Connection refused";
        for (said, wanted) in [
            (
                "No ED25519 host key is known for box and you have requested strict checking.\nHost key verification failed.\n",
                SshFailure::UntrustedHost,
            ),
            (
                "@@@@@@@@@@@@@\r\n@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\r\n@@@@@@@@@@@@@\r\nOffending ED25519 key in /home/u/.ssh/known_hosts:3\r\nHost key verification failed.\r\n",
                SshFailure::HostKeyChanged("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!".to_owned()),
            ),
            (
                "u@box: Permission denied (publickey).\r\n",
                SshFailure::AuthFailed("u@box: Permission denied (publickey).".to_owned()),
            ),
            (
                "spo2: warning: other work took over 15%\nTimeout, server box not responding.\r\n",
                reached("Timeout, server box not responding."),
            ),
            (
                "ssh: connect to host 10.0.0.9 port 22: Connection refused\r\nConnection closed by UNKNOWN port 65535\r\n",
                reached(refused),
            ),
            (
                "channel 0: open failed: connect failed: Connection refused\nstdio forwarding failed\nConnection closed by UNKNOWN port 65535\n",
                reached("channel 0: open failed: connect failed: Connection refused"),
            ),
            ("", reached("can't reach server over SSH")),
        ] {
            // Nothing is left to tell from when only the banner came.
            let before = if said.is_empty() { "" } else { NOISE };
            assert_eq!(classify_ssh_error(&format!("{before}{said}")), wanted);
        }
    }

    #[test]
    fn a_remote_error_is_found_behind_a_banner() {
        assert_eq!(short_reason(&format!("{NOISE}spo2: history is off\n"), "failed"), "history is off");
        assert_eq!(short_reason(&format!("{NOISE}mkdir: Read-only file system\n"), "failed"), "mkdir: Read-only file system");
        assert_eq!(short_reason("** WARNING: not post-quantum\n", "failed"), "failed");
    }
}
