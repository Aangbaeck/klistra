//! Shared parts of klistra: the history model and its storage, the secret
//! filter, paste formats, user rules, templates, configuration and the IPC
//! protocol between the daemon and the popup.

pub mod clip;
pub mod config;
pub mod formats;
pub mod ipc;
pub mod paths;
pub mod rules;
pub mod search;
pub mod secrets;
#[cfg(feature = "store")]
pub mod store;
pub mod templates;

pub use clip::{Clip, ClipData};
pub use config::Config;

/// Seconds since the Unix epoch.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Milliseconds since the Unix epoch. Clip timestamps use this.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
