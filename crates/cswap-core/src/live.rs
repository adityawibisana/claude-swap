//! The login Claude Code is using right now: its credential (the Keychain on
//! macOS, `.credentials.json` elsewhere) and the `oauthAccount` block of its
//! global config. Writing `oauthAccount` leaves every other key of that file
//! as it was, in the same order.

use crate::{
    error::{msg, Error, Result},
    fsutil::{atomic_write, read_optional},
    keychain,
    paths::Paths,
    store::Vault,
};
use serde_json::{Map, Value};

#[derive(Clone, Debug)]
pub struct Live {
    pub paths: Paths,
    pub vault: Vault,
}

impl Live {
    pub fn new(paths: Paths, vault: Vault) -> Self {
        Self { paths, vault }
    }

    pub fn read_credential(&self) -> Result<Option<String>> {
        match self.vault {
            Vault::Keychain => keychain::get(&self.paths.live_keychain_service(), &keychain::account_name()),
            Vault::Files => read_optional(&self.paths.credentials_file()),
        }
    }

    pub fn write_credential(&self, credential: &str) -> Result<()> {
        match self.vault {
            Vault::Keychain => keychain::set(
                &self.paths.live_keychain_service(),
                &keychain::account_name(),
                credential,
            ),
            Vault::Files => atomic_write(&self.paths.credentials_file(), credential.as_bytes(), true),
        }
    }

    pub fn delete_credential(&self) -> Result<()> {
        match self.vault {
            Vault::Keychain => keychain::delete(&self.paths.live_keychain_service(), &keychain::account_name()),
            Vault::Files => match std::fs::remove_file(self.paths.credentials_file()) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(msg(format!("could not remove the live sign-in file: {e}"))),
            },
        }
    }

    /// The raw text of the global config, `None` when there is none.
    pub fn read_config_text(&self) -> Result<Option<String>> {
        read_optional(&self.paths.global_config())
    }

    pub fn write_config_text(&self, text: &str) -> Result<()> {
        atomic_write(&self.paths.global_config(), text.as_bytes(), true)
    }

    pub fn read_oauth_account(&self) -> Result<Option<Value>> {
        let path = self.paths.global_config();
        let Some(text) = read_optional(&path)? else { return Ok(None) };
        let doc: Value = serde_json::from_str(&text).map_err(|source| Error::Json { path, source })?;
        Ok(doc.get("oauthAccount").filter(|v| v.is_object()).cloned())
    }

    /// Replace `oauthAccount` in the global config, keeping everything else.
    pub fn write_oauth_account(&self, account: &Value) -> Result<()> {
        let path = self.paths.global_config();
        let text = read_optional(&path)?.unwrap_or_else(|| "{}".to_string());
        let mut doc: Map<String, Value> =
            serde_json::from_str(&text).map_err(|source| Error::Json { path: path.clone(), source })?;
        doc.insert("oauthAccount".into(), account.clone());
        let out = serde_json::to_string_pretty(&doc).map_err(|e| msg(e.to_string()))?;
        atomic_write(&path, out.as_bytes(), true)
    }
}

/// The email in an `oauthAccount` block.
pub fn account_email(account: &Value) -> Option<String> {
    account
        .get("emailAddress")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn account_field(account: &Value, key: &str) -> Option<String> {
    account.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_oauth_account_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let live = Live::new(Paths::for_home(dir.path()), Vault::Files);
        std::fs::write(
            dir.path().join(".claude.json"),
            r#"{"numStartups":3,"oauthAccount":{"emailAddress":"a@x"},"theme":"dark"}"#,
        )
        .unwrap();
        live.write_oauth_account(&serde_json::json!({"emailAddress":"b@x"})).unwrap();
        let text = std::fs::read_to_string(dir.path().join(".claude.json")).unwrap();
        let keys: Vec<String> = serde_json::from_str::<Map<String, Value>>(&text).unwrap().keys().cloned().collect();
        assert_eq!(keys, ["numStartups", "oauthAccount", "theme"]);
        assert_eq!(account_email(&live.read_oauth_account().unwrap().unwrap()).as_deref(), Some("b@x"));
    }
}
