//! What the widgets need of SpO2, which is only to read a paired server. They have no room for the rest.

#![allow(dead_code, reason = "the shared files also hold what only the apps use")]

#[path = "../../engine/src/direct_client.rs"]
mod direct_client;
#[path = "../../app/src/engine.rs"]
mod engine;
#[path = "../../engine/src/glance.rs"]
mod glance;
mod reading;
#[path = "../../engine/src/server_list.rs"]
mod server_list;
/// Where `glance` looks for it.
mod snapshot {
    pub use crate::engine::Snapshot;
}
