//! The slots: `sequence.json`, each slot's credential backup and config backup.
//!
//! The layout is the Python tool's, byte for byte where it matters:
//!
//! - `sequence.json`: `activeAccountNumber`, `lastUpdated`, `sequence` (sorted
//!   slot numbers) and `accounts`, keyed by slot number as a string. Fields
//!   this app doesn't know are kept.
//! - `configs/.claude-config-{n}-{email}.json`: holds the slot's `oauthAccount`.
//! - Credentials: `credentials/.creds-{n}-{email}.enc` (base64 of the
//!   credential JSON) on Linux and Windows. On macOS the Keychain item
//!   `claude-swap` / `account-{n}-{email}`, where a `.enc` file, written while
//!   the Keychain was unusable, wins over the Keychain copy.

use crate::{
    error::{msg, Error, IoContext, Result},
    fsutil::{atomic_write, read_optional},
    keychain,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const KEYCHAIN_BACKUP_SERVICE: &str = "claude-swap";

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sequence {
    #[serde(default)]
    pub active_account_number: Option<u32>,
    #[serde(default)]
    pub last_updated: String,
    #[serde(default)]
    pub sequence: Vec<u32>,
    #[serde(default)]
    pub accounts: BTreeMap<String, AccountRecord>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRecord {
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_uuid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Sequence {
    pub fn record(&self, n: u32) -> Option<&AccountRecord> {
        self.accounts.get(&n.to_string())
    }

    pub fn numbers(&self) -> Vec<u32> {
        let mut ns: Vec<u32> = self.accounts.keys().filter_map(|k| k.parse().ok()).collect();
        ns.sort_unstable();
        ns
    }

    pub fn next_number(&self) -> u32 {
        self.numbers().last().copied().unwrap_or(0) + 1
    }

    /// The slot holding this email (and organisation, when both are known).
    pub fn find(&self, email: &str, org: Option<&str>) -> Option<u32> {
        self.numbers().into_iter().find(|n| {
            let r = &self.accounts[&n.to_string()];
            r.email.eq_ignore_ascii_case(email)
                && match (org, r.organization_uuid.as_deref()) {
                    (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => a == b,
                    _ => true,
                }
        })
    }
}

pub fn timestamp() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vault {
    Files,
    Keychain,
}

impl Vault {
    pub fn for_platform() -> Self {
        if cfg!(target_os = "macos") && std::env::var_os("CSWAP_DATA_DIR").is_none() {
            Vault::Keychain
        } else {
            Vault::Files
        }
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
    pub vault: Vault,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>, vault: Vault) -> Self {
        Self { root: root.into(), vault }
    }

    pub fn sequence_path(&self) -> PathBuf {
        self.root.join("sequence.json")
    }

    pub fn lock_path(&self) -> PathBuf {
        self.root.join(".lock")
    }

    pub fn credentials_dir(&self) -> PathBuf {
        self.root.join("credentials")
    }

    /// `None` only when no roster exists yet. A file that is there but can't
    /// be read is an error, never "no accounts": the next write would
    /// otherwise rebuild the roster from nothing.
    pub fn load(&self) -> Result<Option<Sequence>> {
        let path = self.sequence_path();
        match read_optional(&path)? {
            None => Ok(None),
            Some(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|source| Error::Json { path, source }),
        }
    }

    pub fn load_or_default(&self) -> Result<Sequence> {
        Ok(self.load()?.unwrap_or_default())
    }

    pub fn save(&self, seq: &mut Sequence) -> Result<()> {
        seq.last_updated = timestamp();
        seq.sequence = seq.numbers();
        let text = serde_json::to_string_pretty(seq).map_err(|e| msg(e.to_string()))?;
        atomic_write(&self.sequence_path(), text.as_bytes(), true)
    }

    pub fn config_backup_path(&self, n: u32, email: &str) -> PathBuf {
        self.root.join("configs").join(format!(".claude-config-{n}-{email}.json"))
    }

    fn enc_path(&self, n: u32, email: &str) -> PathBuf {
        self.credentials_dir().join(format!(".creds-{n}-{email}.enc"))
    }

    fn keychain_account(n: u32, email: &str) -> String {
        format!("account-{n}-{email}")
    }

    /// The slot's `oauthAccount`, from its config backup.
    pub fn read_oauth_account(&self, n: u32, email: &str) -> Result<Option<Value>> {
        let path = self.config_backup_path(n, email);
        let Some(text) = read_optional(&path)? else { return Ok(None) };
        let data: Value = serde_json::from_str(&text).map_err(|source| Error::Json { path, source })?;
        Ok(data.get("oauthAccount").filter(|v| v.is_object()).cloned())
    }

    pub fn write_oauth_account(&self, n: u32, email: &str, account: &Value) -> Result<()> {
        let mut doc = Map::new();
        doc.insert("oauthAccount".into(), account.clone());
        let text = serde_json::to_string_pretty(&doc).map_err(|e| msg(e.to_string()))?;
        atomic_write(&self.config_backup_path(n, email), text.as_bytes(), true)
    }

    pub fn read_credential(&self, n: u32, email: &str) -> Result<Option<String>> {
        if let Some(enc) = read_optional(&self.enc_path(n, email))? {
            let raw = B64
                .decode(enc.trim())
                .map_err(|_| msg(format!("The stored sign-in of account {n} is damaged.")))?;
            return String::from_utf8(raw)
                .map(Some)
                .map_err(|_| msg(format!("The stored sign-in of account {n} is damaged.")));
        }
        match self.vault {
            Vault::Keychain => keychain::get(KEYCHAIN_BACKUP_SERVICE, &Self::keychain_account(n, email)),
            Vault::Files => Ok(None),
        }
    }

    pub fn write_credential(&self, n: u32, email: &str, credential: &str) -> Result<()> {
        if self.vault == Vault::Keychain
            && keychain::set(KEYCHAIN_BACKUP_SERVICE, &Self::keychain_account(n, email), credential).is_ok()
        {
            // A leftover .enc would win over the newer Keychain copy.
            match fs::remove_file(self.enc_path(n, email)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).ctx(|| "could not remove an old sign-in file".into()),
            }
            return Ok(());
        }
        atomic_write(&self.enc_path(n, email), B64.encode(credential.as_bytes()).as_bytes(), true)
    }

    pub fn delete_slot_files(&self, n: u32, email: &str) -> Result<()> {
        for path in [self.enc_path(n, email), self.config_backup_path(n, email)] {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).ctx(|| format!("could not remove {}", path.display())),
            }
        }
        if self.vault == Vault::Keychain {
            keychain::delete(KEYCHAIN_BACKUP_SERVICE, &Self::keychain_account(n, email))?;
        }
        Ok(())
    }

    /// Keep a credential that has no known slot, so a used refresh token's
    /// successor is never lost. Returns the file it went to.
    pub fn stash(&self, credential: &str, why: &str) -> Result<PathBuf> {
        let name = format!(
            ".stash-{}-{}-{:04x}.json",
            chrono::Utc::now().format("%Y%m%dT%H%M%S"),
            why,
            fastrand::u16(..)
        );
        let path = self.credentials_dir().join(name);
        atomic_write(&path, credential.as_bytes(), true)?;
        Ok(path)
    }

    pub fn consume_lock_path(&self, n: u32) -> PathBuf {
        self.credentials_dir().join(format!(".consume-{n}.lock"))
    }

    pub fn exists(&self) -> bool {
        Path::new(&self.sequence_path()).exists()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_keeps_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path(), Vault::Files);
        fs::write(
            store.sequence_path(),
            r#"{"activeAccountNumber":1,"lastUpdated":"x","sequence":[1],"accounts":{"1":{"email":"a@x","priority":5,"threshold":80.0}},"future":true}"#,
        )
        .unwrap();
        let mut seq = store.load().unwrap().unwrap();
        assert_eq!(seq.record(1).unwrap().extra["priority"], 5);
        store.save(&mut seq).unwrap();
        let back: Value = serde_json::from_str(&fs::read_to_string(store.sequence_path()).unwrap()).unwrap();
        assert_eq!(back["future"], true);
        assert_eq!(back["accounts"]["1"]["threshold"], 80.0);
        assert!(back["accounts"]["1"].get("disabled").is_none());
    }

    #[test]
    fn torn_roster_is_an_error_not_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path(), Vault::Files);
        fs::write(store.sequence_path(), "{\"accounts\": {").unwrap();
        assert!(store.load().is_err());
    }

    #[test]
    fn credential_files_are_base64_and_python_named() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path(), Vault::Files);
        store.write_credential(2, "b@x", "{\"k\":1}").unwrap();
        let raw = fs::read_to_string(dir.path().join("credentials/.creds-2-b@x.enc")).unwrap();
        assert_eq!(B64.decode(raw).unwrap(), b"{\"k\":1}");
        assert_eq!(store.read_credential(2, "b@x").unwrap().as_deref(), Some("{\"k\":1}"));
        assert_eq!(store.read_credential(3, "c@x").unwrap(), None);
    }
}
