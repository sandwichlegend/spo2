# Main is Rust, and the Blood version lives on its own branch

Superseded by [0005](0005-rust-only.md).

This replaces [0002](0002-everything-but-the-ui-is-blood.md). The server, the `spo2` command and the build tools on `main` are written in Rust, and the version written in Blood stays on the `blood` branch. Blood is young and changes often, so Rust is the safer one to run every day, while the Blood version remains to experiment with and compare. The cost is two implementations that must agree. They share the socket protocol, the saved files and what the commands print, so either server works with the same app, and `engine/tests/parity.rs` holds one against the other.
