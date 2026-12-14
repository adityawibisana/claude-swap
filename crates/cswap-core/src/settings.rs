//! The desktop app's own preferences and memory, kept beside the slots in
//! `desktop-settings.json` and `desktop-state.json`. They are separate from
//! the Python tool's `settings.json` and `autoswitch_state.json`, whose shapes
//! this app does not write.

use crate::{
    error::{msg, Result},
    fsutil::{atomic_write, read_optional},
    poll::{SavedPace, MAX_POLL_SECS, MIN_POLL_SECS},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Strategy {
    /// Move to the account with the most quota left.
    #[default]
    Best,
    /// Move to the account whose weekly window resets soonest.
    WeeklyFirst,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub auto_enabled: bool,
    pub strategy: Strategy,
    /// Switch away when the 5-hour window reaches this percentage.
    pub threshold: f64,
    /// Switch away when a weekly window reaches this percentage.
    pub weekly_threshold: f64,
    pub cooldown_secs: u64,
    /// How often the active account's usage is asked for (see `poll`).
    pub poll_secs: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_enabled: false,
            strategy: Strategy::Best,
            threshold: 90.0,
            weekly_threshold: 97.0,
            cooldown_secs: 300,
            poll_secs: MIN_POLL_SECS,
        }
    }
}

impl Settings {
    pub fn validated(mut self) -> Self {
        self.threshold = self.threshold.clamp(40.0, 99.9);
        self.weekly_threshold = self.weekly_threshold.clamp(40.0, 100.0);
        self.cooldown_secs = self.cooldown_secs.clamp(30, 3600);
        self.poll_secs = self.poll_secs.clamp(MIN_POLL_SECS, MAX_POLL_SECS);
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    /// Milliseconds since the Unix epoch.
    pub at: i64,
    pub text: String,
    pub by: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    /// Slots whose refresh token the server refused, as "n:email".
    pub dead: Vec<String>,
    pub last_switch_at: Option<i64>,
    pub log: Vec<LogEntry>,
    /// Each slot's usage polling plan, so a relaunch keeps to it.
    pub usage_pace: BTreeMap<u32, SavedPace>,
}

pub const LOG_KEEP: usize = 60;

pub fn load<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    read_optional(path)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(|e| msg(e.to_string()))?;
    atomic_write(path, text.as_bytes(), true)
}
