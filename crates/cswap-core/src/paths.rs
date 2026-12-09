//! Where Claude Code keeps its login, resolved the way Claude Code resolves it,
//! and where claude-swap keeps its slots.
//!
//! The rules match the Python claude-swap (`paths.py`), which read them from
//! the Claude Code source:
//!
//! - Config home: `CLAUDE_CONFIG_DIR` when set and non-empty, else `~/.claude`.
//! - Global config: the legacy `<config_home>/.config.json` when it is a
//!   regular file that is non-empty, or empty and writable with no
//!   `.claude.json` beside it; otherwise `(CLAUDE_CONFIG_DIR || $HOME)/.claude.json`.
//!   `.claude.json` sits in the home directory by default, not in `.claude/`.
//! - Credentials: `.credentials.json` in `CLAUDE_SECURESTORAGE_CONFIG_DIR` when
//!   that is *defined* (empty selects `~/.claude`), else in the config home.
//! - Backup root: `$XDG_DATA_HOME/claude-swap` (default
//!   `~/.local/share/claude-swap`) on Linux, `~/.claude-swap-backup` elsewhere.
//!   This is the same tree the Python tool uses, so both see the same accounts.
//!
//! `CSWAP_HOME` replaces the home directory and `CSWAP_DATA_DIR` the backup
//! root. They exist for tests and demos, so a run can never touch a real login.

use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};
use unicode_normalization::UnicodeNormalization;

pub const KEYCHAIN_SERVICE: &str = "Claude Code-credentials";

#[derive(Clone, Debug)]
pub struct Paths {
    pub home: PathBuf,
    /// Raw `CLAUDE_CONFIG_DIR`, only when non-empty.
    pub config_dir_env: Option<String>,
    /// Raw `CLAUDE_SECURESTORAGE_CONFIG_DIR`; `Some("")` is meaningful.
    pub secure_dir_env: Option<String>,
    pub xdg_data_home: Option<String>,
    pub data_dir_override: Option<PathBuf>,
}

fn string(v: Option<OsString>) -> Option<String> {
    v.map(|s| s.to_string_lossy().into_owned())
}

impl Paths {
    /// Resolve from the process environment.
    pub fn from_env() -> Self {
        let home = env::var_os("CSWAP_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            home,
            config_dir_env: string(env::var_os("CLAUDE_CONFIG_DIR")).filter(|s| !s.is_empty()),
            secure_dir_env: string(env::var_os("CLAUDE_SECURESTORAGE_CONFIG_DIR")),
            xdg_data_home: string(env::var_os("XDG_DATA_HOME")).filter(|s| !s.is_empty()),
            data_dir_override: env::var_os("CSWAP_DATA_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        }
    }

    /// A home directory with no Claude-related variables set. For tests.
    pub fn for_home(home: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            config_dir_env: None,
            secure_dir_env: None,
            xdg_data_home: None,
            data_dir_override: None,
        }
    }

    pub fn default_config_home(&self) -> PathBuf {
        self.home.join(".claude")
    }

    pub fn config_home(&self) -> PathBuf {
        match &self.config_dir_env {
            Some(dir) => PathBuf::from(dir),
            None => self.default_config_home(),
        }
    }

    pub fn global_config(&self) -> PathBuf {
        let base = match &self.config_dir_env {
            Some(dir) => PathBuf::from(dir),
            None => self.home.clone(),
        };
        pick_global(
            &self.config_home().join(".config.json"),
            &base.join(".claude.json"),
        )
    }

    pub fn credentials_file(&self) -> PathBuf {
        match &self.secure_dir_env {
            None => self.config_home().join(".credentials.json"),
            Some(v) if v.is_empty() => self.default_config_home().join(".credentials.json"),
            Some(v) => PathBuf::from(v).join(".credentials.json"),
        }
    }

    /// The Keychain item Claude Code reads for this environment (macOS).
    pub fn live_keychain_service(&self) -> String {
        match (&self.secure_dir_env, &self.config_dir_env) {
            (Some(v), _) if v.is_empty() => KEYCHAIN_SERVICE.to_string(),
            (Some(v), _) => keychain_service_for(v),
            (None, Some(dir)) => keychain_service_for(dir),
            (None, None) => KEYCHAIN_SERVICE.to_string(),
        }
    }

    pub fn backup_root(&self) -> PathBuf {
        if let Some(dir) = &self.data_dir_override {
            return dir.clone();
        }
        let legacy = self.home.join(".claude-swap-backup");
        if cfg!(target_os = "linux") {
            let xdg = self
                .xdg_data_home
                .as_deref()
                .map(|x| expand_tilde(x, &self.home))
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| self.home.join(".local").join("share"));
            let target = xdg.join("claude-swap");
            // The Python tool moves the legacy folder here on its first run.
            // Until it has, read the accounts where they are.
            if !target.exists() && legacy.exists() {
                return legacy;
            }
            return target;
        }
        legacy
    }

    pub fn oauth_refresh_lock(&self) -> PathBuf {
        self.config_home().join(".oauth_refresh.lock")
    }

    pub fn legacy_credentials_lock(&self) -> PathBuf {
        with_suffix(&self.config_home(), ".lock")
    }

    pub fn config_lock(&self) -> PathBuf {
        with_suffix(&self.global_config(), ".lock")
    }
}

fn pick_global(legacy: &Path, global: &Path) -> PathBuf {
    let Ok(meta) = fs::metadata(legacy) else {
        return global.to_path_buf();
    };
    let writable = !meta.permissions().readonly();
    if meta.is_file() && (meta.len() > 0 || (writable && !global.exists())) {
        legacy.to_path_buf()
    } else {
        global.to_path_buf()
    }
}

fn expand_tilde(value: &str, home: &Path) -> PathBuf {
    if value == "~" {
        home.to_path_buf()
    } else if let Some(rest) = value.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(value)
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// The Keychain service Claude Code derives for a `CLAUDE_CONFIG_DIR` value.
/// It hashes the exported string exactly: NFC-normalised, never resolved.
pub fn keychain_service_for(config_dir: &str) -> String {
    let normalized: String = config_dir.nfc().collect();
    let digest = Sha256::digest(normalized.as_bytes());
    format!("{KEYCHAIN_SERVICE}-{}", &hex::encode(digest)[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout() {
        let p = Paths::for_home("/h");
        assert_eq!(p.config_home(), PathBuf::from("/h/.claude"));
        assert_eq!(p.global_config(), PathBuf::from("/h/.claude.json"));
        assert_eq!(p.credentials_file(), PathBuf::from("/h/.claude/.credentials.json"));
        assert_eq!(p.oauth_refresh_lock(), PathBuf::from("/h/.claude/.oauth_refresh.lock"));
        assert_eq!(p.legacy_credentials_lock(), PathBuf::from("/h/.claude.lock"));
        assert_eq!(p.config_lock(), PathBuf::from("/h/.claude.json.lock"));
        assert_eq!(p.live_keychain_service(), KEYCHAIN_SERVICE);
    }

    #[test]
    fn config_dir_moves_config_and_credentials() {
        let mut p = Paths::for_home("/h");
        p.config_dir_env = Some("/profiles/a".into());
        assert_eq!(p.global_config(), PathBuf::from("/profiles/a/.claude.json"));
        assert_eq!(p.credentials_file(), PathBuf::from("/profiles/a/.credentials.json"));
        assert_eq!(p.live_keychain_service(), keychain_service_for("/profiles/a"));
    }

    #[test]
    fn empty_secure_dir_selects_default_profile() {
        let mut p = Paths::for_home("/h");
        p.config_dir_env = Some("/profiles/a".into());
        p.secure_dir_env = Some(String::new());
        assert_eq!(p.credentials_file(), PathBuf::from("/h/.claude/.credentials.json"));
        assert_eq!(p.live_keychain_service(), KEYCHAIN_SERVICE);
    }

    #[test]
    fn keychain_name_is_nfc_hash_of_raw_string() {
        // "é" as e + combining accent must hash like the precomposed form.
        assert_eq!(keychain_service_for("/x/caf\u{65}\u{301}"), keychain_service_for("/x/caf\u{e9}"));
        // A trailing slash is a different string and a different item.
        assert_ne!(keychain_service_for("/x/a"), keychain_service_for("/x/a/"));
        let name = keychain_service_for("/x/a");
        assert!(name.starts_with("Claude Code-credentials-"));
        assert_eq!(name.len(), "Claude Code-credentials-".len() + 8);
    }

    #[test]
    fn legacy_config_wins_only_when_non_empty() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::for_home(dir.path());
        fs::create_dir_all(p.config_home()).unwrap();
        fs::write(dir.path().join(".claude.json"), "{}").unwrap();
        fs::write(p.config_home().join(".config.json"), "").unwrap();
        assert_eq!(p.global_config(), dir.path().join(".claude.json"));
        fs::write(p.config_home().join(".config.json"), "{}").unwrap();
        assert_eq!(p.global_config(), p.config_home().join(".config.json"));
    }
}
