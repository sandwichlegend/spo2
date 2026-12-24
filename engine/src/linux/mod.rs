//! Linux: what `machine.rs` lists, from `/proc`, `/sys` and system calls.

// Pure, so it is tested on a Mac too.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod parse;
#[cfg(target_os = "linux")]
mod sample;
#[cfg(target_os = "linux")]
pub mod service;
#[cfg(target_os = "linux")]
pub mod system;
