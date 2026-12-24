//! `spo2 run --on` between a client and the server that runs the command.
//!
//! A network can go away without closing anything, and sshd then waits for hours. So the client sends
//! a beat, and the server ends a command whose client has gone silent. ssh's input is the only way
//! in, so the beat shares it with the command's own input, as `docs/server.md` describes.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, ErrorKind, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::process::{ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::machine;
use crate::processes::Process;
use crate::run::note;

const BEAT: Duration = Duration::from_secs(5);
/// Longer than the client's ssh takes to give up, so that a command never ends under a client that is
/// still waiting for it.
const SILENCE: Duration = Duration::from_secs(30);
/// How long processes get to end by themselves, and again once asked to.
const GRACE: Duration = Duration::from_secs(2);

/// Passes this program's input to the server, with a beat until ssh ends.
pub fn send_input(ssh: ChildStdin) {
    let ssh = Arc::new(Mutex::new(ssh));
    let send = |ssh: &Mutex<ChildStdin>, frame: &[u8]| ssh.lock().unwrap().write_all(frame);
    let beating = Arc::clone(&ssh);
    thread::spawn(move || {
        while send(&beating, b".").is_ok() {
            thread::sleep(BEAT);
        }
    });
    thread::spawn(move || {
        let mut frame = vec![0; 3 + usize::from(u16::MAX)];
        loop {
            let sent = match io::stdin().read(&mut frame[3..]) {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Ok(0) | Err(_) => {
                    send(&ssh, b"-").ok();
                    return;
                }
                Ok(len) => {
                    let [high, low] = (len as u16).to_be_bytes();
                    frame[..3].copy_from_slice(&[b'+', high, low]);
                    send(&ssh, &frame[..3 + len])
                }
            };
            if sent.is_err() {
                return;
            }
        }
    });
}

/// The client that a command runs for, seen from the server.
pub struct Client {
    /// The command's input. Kept here, so that each of several runs goes on where the last one stopped.
    input: PipeReader,
    lost: Arc<AtomicBool>,
    /// What ran before the command did.
    before: HashSet<(i32, u64)>,
}

impl Client {
    /// Takes over this program's input.
    pub fn listen() -> io::Result<Self> {
        let (input, command) = io::pipe()?;
        let ssh = Listening(File::from(io::stdin().as_fd().try_clone_to_owned()?));
        let lost = Arc::new(AtomicBool::new(false));
        let tell = Arc::clone(&lost);
        thread::spawn(move || {
            // On Linux `Watch` holds signals back in its own thread only, and they'd end the program from here.
            // SAFETY: the set is filled before it is used.
            unsafe {
                let mut all: libc::sigset_t = std::mem::zeroed();
                libc::sigfillset(&mut all);
                libc::pthread_sigmask(libc::SIG_BLOCK, &all, std::ptr::null_mut());
            }
            receive(BufReader::new(ssh), command).ok();
            tell.store(true, Ordering::Relaxed);
        });
        Ok(Self { input, lost, before: machine::processes().iter().map(|p| (p.pid, p.start)).collect() })
    }

    pub fn input(&self) -> io::Result<Stdio> { Ok(self.input.try_clone()?.into()) }

    /// Whether it hung up or went silent.
    pub fn gone(&self) -> bool {
        self.lost.load(Ordering::Relaxed) || pipe_closed(libc::STDOUT_FILENO) || pipe_closed(libc::STDERR_FILENO)
    }

    /// sshd keeps the connection open while anything has its output open, so a process the command
    /// left behind would hold up the client, then outlive it. One that sends its output elsewhere is
    /// left alone, as it is without a client.
    pub fn end_output(&self) {
        let mut open = self.with_output(|| self.gone());
        if open.is_empty() {
            return;
        }
        // With nobody left to read them, words could wait forever.
        if !self.gone() {
            let names: Vec<_> = open.iter().map(|p| format!("{} ({})", p.name, p.pid)).collect();
            note(format!("note: stopped, as the command ended but its output was still open: {}", names.join(", ")));
        }
        for signal in [libc::SIGTERM, libc::SIGKILL] {
            for p in &open {
                // SAFETY: at worst the process is already gone.
                unsafe { libc::kill(p.pid, signal) };
            }
            open = self.with_output(|| false);
        }
    }

    /// New processes that have this program's output open, after giving them a moment to end.
    fn with_output(&self, hurry: impl Fn() -> bool) -> Vec<Process> {
        let own = machine::pipes(std::process::id() as i32);
        let output: Vec<u64> =
            own.iter().filter(|p| [libc::STDOUT_FILENO, libc::STDERR_FILENO].contains(&p.0)).map(|p| p.1).collect();
        let until = Instant::now() + GRACE;
        loop {
            let mut open = machine::processes();
            open.retain(|p| {
                !self.before.contains(&(p.pid, p.start)) && machine::pipes(p.pid).iter().any(|(_, id)| output.contains(id))
            });
            if open.is_empty() || hurry() || Instant::now() >= until {
                return open;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Passes the command its input, until the client is lost. While the command leaves its input unread
/// nothing more arrives, beats included, and that is no silence.
fn receive(mut ssh: impl Read, command: PipeWriter) -> io::Result<()> {
    let mut command = Some(command);
    let mut data = Vec::new();
    loop {
        let mut kind = [0];
        ssh.read_exact(&mut kind)?;
        match &kind {
            b"." => {}
            b"-" => command = None,
            b"+" => {
                let mut len = [0; 2];
                ssh.read_exact(&mut len)?;
                data.resize(u16::from_be_bytes(len).into(), 0);
                ssh.read_exact(&mut data)?;
                if let Some(command) = &mut command {
                    command.write_all(&data)?;
                }
            }
            _ => return Err(ErrorKind::InvalidData.into()),
        }
    }
}

/// Reads, and takes a long silence for an error.
struct Listening(File);

impl Read for Listening {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let mut fd = libc::pollfd { fd: self.0.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: `fd` is a single valid pollfd entry.
        match unsafe { libc::poll(&mut fd, 1, SILENCE.as_millis() as i32) } {
            0 => Err(ErrorKind::TimedOut.into()),
            1.. => self.0.read(into),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

fn pipe_closed(fd: i32) -> bool {
    let mut pfd = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
    // SAFETY: single valid pollfd entry.
    unsafe { libc::poll(&mut pfd, 1, 0) > 0 && (pfd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0 }
}
