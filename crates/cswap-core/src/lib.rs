//! The account logic of the claude-swap desktop app: a Rust port of the
//! Python claude-swap's core. It reads and writes the same files, Keychain
//! items and locks as the Python tool and Claude Code, so all three can run
//! on one machine without damaging anyone's stored logins.

pub mod agents;
pub mod autoswitch;
pub mod core;
pub mod cred;
pub mod error;
pub mod fsutil;
pub mod keychain;
pub mod live;
pub mod lock;
pub mod oauth;
pub mod paths;
pub mod poll;
pub mod session;
pub mod settings;
pub mod signin;
pub mod store;
pub mod tray;

pub use crate::core::{AccountView, Api, Core, HttpApi, Snapshot, Status, SwitchOutcome};
pub use error::{Error, Result};
