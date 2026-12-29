//! The `spo2` program: the server, and every command. It samples the computer, keeps its history,
//! and answers the app and the command line.

mod alerts;
mod command;
mod compare;
mod connections;
mod decode;
mod direct;
mod direct_client;
mod glance;
mod history;
mod history_command;
mod install;
mod link;
#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
mod machine;
mod message;
mod now;
mod pair_command;
mod pair_qr;
mod processes;
mod push;
mod recorder;
mod run;
mod serve;
mod server_list;
mod servers;
mod settings;
mod skill;
mod snapshot;
mod ssh;
mod stream;
mod words;

use std::process::ExitCode;

/// How long `ssh` may take to connect to a server.
const CONNECT_SECS: u32 = 10;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    ExitCode::from(if args.first().is_some_and(|a| a == "serve") { serve::serve() } else { command::command(&args) })
}
