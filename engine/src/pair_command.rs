//! `spo2 pair`: lets another computer read this one's server without SSH.

use std::io::{self, IsTerminal, Write};
use std::net::{Shutdown, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde_json::json;

use crate::command::{Failure, say, say_json, unknown};
use crate::direct::{Access, Code, PORT, is_near};
use crate::direct_client::{CODE, Greeting, NO_ANSWER, hex, is_taken, name_taken, new_key, open, read_code};
use crate::machine;
use crate::pair_qr::{MARGIN, qr};
use crate::server_list::{Direct, ServerEntry};
use crate::settings::{Settings, config_path, home_dir};

const CODE_LIFE: Duration = Duration::from_secs(10 * 60);

pub fn main(args: &[String]) -> Result<u8, Failure> {
    let home = home_dir();
    let folder = machine::data_dir(&home);
    match &args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] | ["--json"] if Settings::load(&config_path(&home)).save_history => pair(&folder, !args.is_empty()),
        [] | ["--json"] => {
            let how = if cfg!(target_os = "macos") { "in SpO2, under General" } else { "with: spo2 history on" };
            Err(Failure::nothing(format!("pairing needs history, so that the server keeps running. Switch it on {how}")))
        }
        ["list"] => {
            let clients = Access::load(&folder).map_err(cant)?.clients;
            clients.iter().for_each(|c| say(&c.name));
            if clients.is_empty() { Err(Failure::nothing("no computer is paired")) } else { Ok(0) }
        }
        // For the app. `expires` tells which code is under way, and is null once a client has used it.
        ["list", "--json"] => {
            let access = Access::load(&folder).map_err(cant)?;
            let names: Vec<_> = access.clients.iter().map(|c| &c.name).collect();
            say_json(&json!({"clients": names, "expires": access.code.map(|c| c.expires)}));
            Ok(0)
        }
        ["remove", name] => {
            Access::change(&folder, |access| {
                let before = access.clients.len();
                access.clients.retain(|c| c.name != *name);
                if access.clients.len() == before {
                    return Err(Failure::nothing(format!("no computer named \"{name}\" is paired. Try: spo2 pair list")));
                }
                say(format!("Removed {name}."));
                Ok(())
            })?;
            // Without a server, no port is open either.
            tell_server(&folder).ok();
            Ok(0)
        }
        [other, ..] => Err(unknown(other)),
    }
}

fn cant(e: impl std::fmt::Display) -> Failure { Failure::nothing(format!("can't use paired.json: {e}")) }

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self { cant(e) }
}

/// Has the server open or close its port, and waits until it has.
fn tell_server(folder: &Path) -> io::Result<()> {
    let mut server = UnixStream::connect(folder.join("server.sock"))?;
    server.write_all(b"{\"type\":\"reload\"}\n")?;
    server.shutdown(Shutdown::Write)?;
    // It hangs up once it has done what it was told.
    io::copy(&mut server, &mut io::sink()).map(drop)
}

fn pair(folder: &Path, json: bool) -> Result<u8, Failure> {
    let (public, secret, expires) = Access::change(folder, |access| {
        let Code { secret, expires } = access.make_code(CODE_LIFE).map_err(cant)?;
        let (secret, expires) = (secret.clone(), *expires);
        Ok::<_, Failure>((access.public.clone(), secret, expires))
    })?;
    tell_server(folder).map_err(|_| Failure::nothing("SpO2's server isn't running, so nobody could connect"))?;
    if TcpStream::connect(("127.0.0.1", PORT)).is_err() {
        return Err(Failure::nothing(format!("SpO2's server doesn't listen on port {PORT}. Is it older than this spo2?")));
    }
    let addresses = machine::active_interfaces().into_iter().flat_map(|(_, all)| all);
    let near = addresses.filter(|a| a.parse().is_ok_and(is_near)).collect();
    let mut own = Direct { private: hex(&new_key().map_err(cant)?.private), server: public, port: PORT, addresses: near };
    if is_taken(&own) {
        return Err(Failure::nothing(format!("SpO2's server can't listen on port {PORT}, because another program does")));
    }
    let host = machine::host_name();
    own.addresses.push(format!("{host}.local"));
    let code = format!("{CODE}{}/{secret}/{PORT}/{}/{host}", own.server, own.addresses.join(","));
    if json {
        say_json(&json!({"code": code, "expires": expires}));
        return Ok(0);
    }
    if let Some(picture) = picture(&code) {
        say("Point an iPhone's camera at this to pair SpO2 there:\n");
        say(picture);
    }
    say("Paste this into SpO2 on the other computer within ten minutes. It works once:\n");
    say(code);
    say("\nThat computer can then see this one's readings and history, and nothing else.");
    Ok(0)
}

/// The QR code, two squares to a character, if the terminal has room for it.
fn picture(code: &str) -> Option<String> {
    let qr = qr(code)?;
    let across = -MARGIN..qr.size() + MARGIN;
    if !io::stdout().is_terminal() || columns() < across.len() {
        return None;
    }
    let line = |y: i32| {
        let squares: String = across.clone().map(|x| match (qr.get_module(x, y), qr.get_module(x, y + 1)) {
            (true, true) => '█',
            (true, false) => '▀',
            (false, true) => '▄',
            (false, false) => ' ',
        }).collect();
        // Black on white, whatever the terminal's colors are.
        format!("\x1b[38;5;16;48;5;231m{squares}\x1b[0m\n")
    };
    Some(across.clone().step_by(2).map(line).collect())
}

fn columns() -> usize {
    // SAFETY: all zeros is a valid `winsize`, and `ioctl` only fills it in.
    unsafe {
        let mut size: libc::winsize = std::mem::zeroed();
        libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size);
        size.ws_col.into()
    }
}

/// Pairs this computer with the server that a code, given here without its start, is from.
/// `known` finds a server that was added before.
pub fn join(code: &str, known: impl FnOnce(&str) -> Option<ServerEntry>) -> Result<(String, Direct), Failure> {
    let (name, direct, secret) = read_code(code).map_err(Failure::misuse)?;
    if let Some(why) = name_taken(&name, known(&name).and_then(|s| s.direct).as_ref(), &direct) {
        return Err(Failure::nothing(why));
    }
    let greeting = Greeting { name: machine::host_name(), secret: Some(secret), ..Greeting::default() };
    open(&direct, &greeting).map_err(|why| {
        // The attempt that makes macOS ask fails, whatever the answer.
        let asked = "If macOS asked about devices on your local network, click Allow and paste the same code again.";
        let hint = if cfg!(target_os = "macos") && why == NO_ANSWER { asked } else { "" };
        Failure::nothing(format!("{name}: {why} {hint}").trim_end().to_owned())
    })?;
    Ok((name, direct))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_never_replaces_another_paired_server() {
        let (code, added) = ("aa/00/1/127.0.0.1/raspberrypi", ServerEntry::new("raspberrypi"));
        let paired = |server: &str| {
            let direct = Direct { private: String::new(), server: server.into(), port: 1, addresses: Vec::new() };
            ServerEntry { direct: Some(direct), ..added.clone() }
        };
        let refused = |known| join(code, |_| known).err().unwrap().words.contains("already paired");
        assert!(refused(Some(paired("bb"))), "another server");
        assert!(!refused(Some(paired("aa"))), "the same server");
        assert!(!refused(Some(added.clone())), "one read over SSH");
    }
}
