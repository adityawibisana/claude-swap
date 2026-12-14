//! End-to-end checks of `Core` against a temporary home laid out the way the
//! Python tool and Claude Code lay it out. The network is a fake: nothing here
//! reaches Anthropic, and no real login is ever read or written.

use cswap_core::{
    autoswitch,
    core::{Api, Core},
    cred,
    oauth::{Profile, Refresh, UsageError, UsageReading, Window},
    paths::Paths,
    settings::Settings,
    store::{Store, Vault},
    Status,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct FakeState {
    /// access token -> 5h utilisation
    usage: HashMap<String, f64>,
    /// access token -> email
    profiles: HashMap<String, String>,
    refreshes: Vec<String>,
    dead_refresh: bool,
    offline: bool,
    rate_limited: bool,
    usage_calls: usize,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<FakeState>>);

impl Api for Fake {
    fn refresh(&self, credential: &str) -> Refresh {
        let mut s = self.0.lock().unwrap();
        let rt = cred::parse(credential).unwrap().refresh_token.unwrap();
        s.refreshes.push(rt.clone());
        if s.dead_refresh {
            return Refresh::Dead("invalid_grant".into());
        }
        let mut data: Value = serde_json::from_str(credential).unwrap();
        let next_access = format!("{rt}-access2");
        cswap_core::oauth::apply_refresh(
            &mut data,
            &json!({"access_token": next_access, "expires_in": 3600, "refresh_token": format!("{rt}-next")}),
        )
    }
    fn usage(&self, token: &str) -> Result<UsageReading, UsageError> {
        let mut s = self.0.lock().unwrap();
        s.usage_calls += 1;
        if s.offline {
            return Err(UsageError::Network);
        }
        if s.rate_limited {
            return Err(UsageError::RateLimited(Some(0)));
        }
        let u = s.usage.get(token).copied().ok_or(UsageError::Unauthorized)?;
        Ok(UsageReading {
            windows: vec![
                Window { key: "five_hour".into(), label: "5h".into(), utilization: Some(u), resets_at: None },
                Window { key: "seven_day".into(), label: "7d".into(), utilization: Some(u / 2.0), resets_at: None },
            ],
        })
    }
    fn profile(&self, token: &str) -> Option<Profile> {
        let s = self.0.lock().unwrap();
        if s.offline {
            return None;
        }
        s.profiles.get(token).map(|e| Profile { uuid: format!("uuid-{e}"), email: Some(e.clone()), organization_uuid: None })
    }
}

fn credential(name: &str, expires_in_ms: i64) -> String {
    json!({"claudeAiOauth": {
        "accessToken": format!("{name}-access"),
        "refreshToken": format!("{name}-refresh"),
        "expiresAt": cred::now_ms() + expires_in_ms,
        "scopes": ["user:inference", "user:profile"],
        "subscriptionType": "max",
        "rateLimitTier": "default_claude_max_5x"
    }})
    .to_string()
}

const HOUR: i64 = 3_600_000;

struct Home {
    _dir: tempfile::TempDir,
    root: PathBuf,
    paths: Paths,
    fake: Fake,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut paths = Paths::for_home(&root);
        paths.data_dir_override = Some(root.join("backup"));
        fs::create_dir_all(root.join(".claude")).unwrap();
        fs::write(
            root.join(".claude.json"),
            r#"{"numStartups": 7, "oauthAccount": null, "theme": "dark", "projects": {"x": {"allowedTools": []}}}"#,
        )
        .unwrap();
        Self { _dir: dir, root, paths, fake: Fake::default() }
    }

    fn core(&self) -> Core {
        let store = Store::new(self.paths.backup_root(), Vault::Files);
        Core::with(self.paths.clone(), store, Vault::Files, Box::new(self.fake.clone()))
    }

    /// An app started once every saved usage plan has come due.
    fn core_later(&self) -> Core {
        let path = self.paths.backup_root().join("desktop-state.json");
        let mut state: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        state["usagePace"] = json!({});
        fs::write(&path, state.to_string()).unwrap();
        self.core()
    }

    fn sign_in_live(&self, email: &str, cred: &str) {
        fs::write(self.root.join(".claude/.credentials.json"), cred).unwrap();
        let mut config: Value = serde_json::from_str(&fs::read_to_string(self.root.join(".claude.json")).unwrap()).unwrap();
        config["oauthAccount"] = json!({"emailAddress": email, "accountUuid": format!("uuid-{email}"), "organizationUuid": ""});
        fs::write(self.root.join(".claude.json"), serde_json::to_string_pretty(&config).unwrap()).unwrap();
    }

    fn live_cred(&self) -> String {
        fs::read_to_string(self.root.join(".claude/.credentials.json")).unwrap()
    }

    fn live_email(&self) -> String {
        let config: Value = serde_json::from_str(&fs::read_to_string(self.root.join(".claude.json")).unwrap()).unwrap();
        config["oauthAccount"]["emailAddress"].as_str().unwrap().to_string()
    }

    fn config(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.root.join(".claude.json")).unwrap()).unwrap()
    }

    fn knows(&self, token_owner: &str, email: &str, usage: f64) {
        let mut s = self.fake.0.lock().unwrap();
        s.profiles.insert(format!("{token_owner}-access"), email.into());
        s.usage.insert(format!("{token_owner}-access"), usage);
    }

    fn backup(&self) -> &Path {
        self.paths.data_dir_override.as_deref().unwrap()
    }
}

/// Two accounts saved the way a user would: sign in, add, sign in, add.
fn two_accounts(h: &Home) -> Core {
    h.knows("a", "a@example.com", 50.0);
    h.knows("b", "b@example.com", 10.0);
    let core = h.core();
    h.sign_in_live("a@example.com", &credential("a", HOUR));
    assert_eq!(core.add_current(Some("work".into())).unwrap(), 1);
    h.sign_in_live("b@example.com", &credential("b", HOUR));
    assert_eq!(core.add_current(None).unwrap(), 2);
    core
}

#[test]
fn add_writes_python_compatible_layout() {
    let h = Home::new();
    let _core = two_accounts(&h);
    let seq: Value = serde_json::from_str(&fs::read_to_string(h.backup().join("sequence.json")).unwrap()).unwrap();
    assert_eq!(seq["activeAccountNumber"], 2);
    assert_eq!(seq["sequence"], json!([1, 2]));
    assert_eq!(seq["accounts"]["1"]["email"], "a@example.com");
    assert_eq!(seq["accounts"]["1"]["alias"], "work");
    assert!(seq["accounts"]["1"]["added"].is_string());
    assert!(h.backup().join("credentials/.creds-1-a@example.com.enc").is_file());
    let cfg: Value = serde_json::from_str(
        &fs::read_to_string(h.backup().join("configs/.claude-config-2-b@example.com.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(cfg["oauthAccount"]["emailAddress"], "b@example.com");
}

#[test]
fn switch_moves_login_and_keeps_the_rest_of_the_config() {
    let h = Home::new();
    let core = two_accounts(&h);
    let before = h.config();
    let outcome = core.switch_to(1, "test").unwrap();
    assert_eq!(outcome.from, Some(2));
    assert_eq!(h.live_email(), "a@example.com");
    assert_eq!(cred::parse(&h.live_cred()).unwrap().refresh_token.as_deref(), Some("a-refresh"));
    let after = h.config();
    assert_eq!(after["projects"], before["projects"]);
    assert_eq!(after["numStartups"], 7);
    let keys: Vec<&String> = after.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["numStartups", "oauthAccount", "theme", "projects"]);
    assert_eq!(core.snapshot(false).unwrap().active, Some(1));
}

#[test]
fn config_naming_another_account_is_set_back_to_the_logins_owner() {
    let h = Home::new();
    let core = two_accounts(&h);
    assert_eq!(core.repair_label().unwrap(), None);

    // The config is renamed to a while the login stays b's.
    let b_cred = h.live_cred();
    h.sign_in_live("a@example.com", &b_cred);
    let before = h.config();
    assert_eq!(core.repair_label().unwrap().as_deref(), Some("b@example.com"));
    assert_eq!(h.live_email(), "b@example.com");
    assert_eq!(h.config()["oauthAccount"]["accountUuid"], "uuid-b@example.com");
    assert_eq!(h.config()["projects"], before["projects"]);
    assert_eq!(h.live_cred(), b_cred);
    assert_eq!(core.repair_label().unwrap(), None);

    // Renamed again and again: one log entry.
    h.sign_in_live("a@example.com", &b_cred);
    core.repair_label().unwrap();
    h.sign_in_live("a@example.com", &b_cred);
    core.repair_label().unwrap();
    let log = core.snapshot(false).unwrap().log;
    assert!(log[0].text.contains("named a@example.com while it uses b@example.com"));
    assert_ne!(log[1].text, log[0].text);
}

#[test]
fn a_login_no_slot_holds_is_never_relabelled() {
    let h = Home::new();
    let core = two_accounts(&h);
    h.sign_in_live("a@example.com", &credential("c", HOUR));
    assert_eq!(core.repair_label().unwrap(), None);
    assert_eq!(h.live_email(), "a@example.com");
}

#[test]
fn switching_to_the_active_account_sets_the_name_back() {
    let h = Home::new();
    let core = two_accounts(&h);
    h.sign_in_live("a@example.com", &h.live_cred());
    core.switch_to(2, "test").unwrap();
    assert_eq!(h.live_email(), "b@example.com");
    let log = core.snapshot(false).unwrap().log;
    assert_eq!(log[0].text, "Set Claude Code's account name back to b@example.com");
}

#[test]
fn outgoing_login_rotated_by_claude_code_is_saved_to_its_slot() {
    let h = Home::new();
    let core = two_accounts(&h);
    // Claude Code renewed b's token since it was saved.
    h.knows("b2", "b@example.com", 10.0);
    let renewed = credential("b2", HOUR);
    fs::write(h.root.join(".claude/.credentials.json"), &renewed).unwrap();
    core.switch_to(1, "test").unwrap();
    let store = Store::new(h.backup(), Vault::Files);
    assert_eq!(store.read_credential(2, "b@example.com").unwrap().as_deref(), Some(renewed.as_str()));
    // And switching back brings the renewed one, not the stale one.
    core.switch_to(2, "test").unwrap();
    assert_eq!(h.live_cred(), renewed);
}

#[test]
fn unknown_live_login_is_stashed_never_written_into_a_slot() {
    let h = Home::new();
    let core = two_accounts(&h);
    // Someone signed in to a third account inside Claude Code.
    h.knows("c", "c@example.com", 0.0);
    h.sign_in_live("c@example.com", &credential("c", HOUR));
    let outcome = core.switch_to(1, "test").unwrap();
    assert!(outcome.warning.unwrap().contains("kept"));
    let store = Store::new(h.backup(), Vault::Files);
    let b = store.read_credential(2, "b@example.com").unwrap().unwrap();
    assert_eq!(cred::parse(&b).unwrap().refresh_token.as_deref(), Some("b-refresh"));
    let stashed: Vec<_> = fs::read_dir(h.backup().join("credentials"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".stash-"))
        .collect();
    assert_eq!(stashed.len(), 1);
    assert!(fs::read_to_string(stashed[0].path()).unwrap().contains("c-refresh"));
}

#[test]
fn offline_switch_places_outgoing_login_by_refresh_token() {
    let h = Home::new();
    let core = two_accounts(&h);
    h.fake.0.lock().unwrap().offline = true;
    core.switch_to(1, "test").unwrap();
    assert_eq!(h.live_email(), "a@example.com");
}

#[test]
fn failed_switch_rolls_back() {
    let h = Home::new();
    let core = two_accounts(&h);
    // Break account 1's config backup so step 2 fails after step 1 ran.
    fs::write(h.backup().join("configs/.claude-config-1-a@example.com.json"), "{}").unwrap();
    let live_before = h.live_cred();
    let err = core.switch_to(1, "test").unwrap_err();
    assert!(err.to_string().contains("account details"));
    assert_eq!(h.live_cred(), live_before);
    assert_eq!(h.live_email(), "b@example.com");
}

#[test]
fn switch_waits_for_claude_codes_lock() {
    let h = Home::new();
    let core = two_accounts(&h);
    // A fresh lock directory: Claude Code is mid-refresh.
    fs::create_dir(h.paths.oauth_refresh_lock()).unwrap();
    let live_before = h.live_cred();
    let start = std::time::Instant::now();
    assert!(core.switch_to(1, "test").is_err());
    assert!(start.elapsed().as_secs() >= 8);
    assert_eq!(h.live_cred(), live_before);
    fs::remove_dir(h.paths.oauth_refresh_lock()).unwrap();
    core.switch_to(1, "test").unwrap();
}

#[test]
fn usage_is_collected_and_rationed() {
    let h = Home::new();
    let core = two_accounts(&h);
    let snap = core.snapshot(true).unwrap();
    let a = snap.accounts.iter().find(|a| a.number == 1).unwrap();
    let b = snap.accounts.iter().find(|a| a.number == 2).unwrap();
    assert!(b.active);
    assert_eq!(b.five_hour.as_ref().unwrap().utilization, Some(10.0));
    assert_eq!(a.five_hour.as_ref().unwrap().utilization, Some(50.0));
    assert_eq!(a.plan.as_deref(), Some("Max 5x"));
    // A second snapshot right away sends nothing: change the answers and see.
    h.knows("a", "a@example.com", 99.0);
    let snap = core.snapshot(true).unwrap();
    let a = snap.accounts.iter().find(|a| a.number == 1).unwrap();
    assert_eq!(a.five_hour.as_ref().unwrap().utilization, Some(50.0));
}

#[test]
fn a_relaunch_keeps_the_wait_after_a_rate_limit() {
    let h = Home::new();
    let core = two_accounts(&h);
    h.fake.0.lock().unwrap().rate_limited = true;
    // Both accounts are asked for once and refused.
    core.snapshot(true).unwrap();
    assert_eq!(h.fake.0.lock().unwrap().usage_calls, 2);
    drop(core);
    // A relaunch goes on with the plan instead of asking for every account.
    let core = h.core();
    core.snapshot(true).unwrap();
    assert_eq!(h.fake.0.lock().unwrap().usage_calls, 2);
    core.invalidate_usage(&[1, 2]);
    core.snapshot(true).unwrap();
    assert_eq!(h.fake.0.lock().unwrap().usage_calls, 2, "hurry keeps to the floor after a relaunch");
    // Each block is logged once, with the account it belongs to.
    let log = core.snapshot(false).unwrap().log;
    let blocks: Vec<_> = log.iter().filter(|e| e.text.contains("rate-limited")).collect();
    assert_eq!(blocks.len(), 2);
    assert!(blocks.iter().any(|e| e.text.starts_with("Usage checks for a@example.com") && e.by == "Usage check"));
    assert!(blocks[0].text.ends_with("next check in 5 min"), "{}", blocks[0].text);
}

#[test]
fn expired_idle_slot_is_refreshed_once_and_successor_saved() {
    let h = Home::new();
    h.knows("a", "a@example.com", 50.0);
    h.knows("b", "b@example.com", 10.0);
    let core = h.core();
    h.sign_in_live("a@example.com", &credential("a", -HOUR));
    core.add_current(None).unwrap();
    h.sign_in_live("b@example.com", &credential("b", HOUR));
    core.add_current(None).unwrap();
    // The refreshed token for "a-refresh" is "a-refresh-access2".
    h.fake.0.lock().unwrap().usage.insert("a-refresh-access2".into(), 33.0);
    let snap = core.snapshot(true).unwrap();
    let a = snap.accounts.iter().find(|x| x.number == 1).unwrap();
    assert_eq!(a.five_hour.as_ref().unwrap().utilization, Some(33.0));
    assert_eq!(h.fake.0.lock().unwrap().refreshes, vec!["a-refresh".to_string()]);
    let store = Store::new(h.backup(), Vault::Files);
    let saved = cred::parse(&store.read_credential(1, "a@example.com").unwrap().unwrap()).unwrap();
    assert_eq!(saved.refresh_token.as_deref(), Some("a-refresh-next"));
}

#[test]
fn refused_refresh_marks_account_and_blocks_switch() {
    let h = Home::new();
    h.knows("b", "b@example.com", 10.0);
    let core = h.core();
    h.sign_in_live("a@example.com", &credential("a", -HOUR));
    core.add_current(None).unwrap();
    h.sign_in_live("b@example.com", &credential("b", HOUR));
    core.add_current(None).unwrap();
    h.fake.0.lock().unwrap().dead_refresh = true;
    let snap = core.snapshot(true).unwrap();
    assert_eq!(snap.accounts[0].status, Status::Dead);
    assert!(!snap.accounts[0].switchable);
    assert!(core.switch_to(1, "test").is_err());
    // The stored login is untouched: nothing was overwritten.
    let store = Store::new(h.backup(), Vault::Files);
    let kept = cred::parse(&store.read_credential(1, "a@example.com").unwrap().unwrap()).unwrap();
    assert_eq!(kept.refresh_token.as_deref(), Some("a-refresh"));
}

#[test]
fn remove_refuses_active_and_deletes_files() {
    let h = Home::new();
    let core = two_accounts(&h);
    assert!(core.remove(2).is_err());
    core.remove(1).unwrap();
    assert!(!h.backup().join("credentials/.creds-1-a@example.com.enc").exists());
    assert!(!h.backup().join("configs/.claude-config-1-a@example.com.json").exists());
    assert_eq!(core.snapshot(false).unwrap().accounts.len(), 1);
}

#[test]
fn reads_a_roster_written_by_the_python_tool() {
    let h = Home::new();
    let backup = h.backup().to_path_buf();
    fs::create_dir_all(backup.join("configs")).unwrap();
    fs::create_dir_all(backup.join("credentials")).unwrap();
    fs::write(
        backup.join("sequence.json"),
        r#"{
  "activeAccountNumber": 1,
  "lastUpdated": "2026-12-01T10:00:00Z",
  "sequence": [1, 3],
  "accounts": {
    "1": {"email": "a@example.com", "uuid": "uuid-a@example.com", "organizationUuid": "", "organizationName": "", "added": "2026-11-01T00:00:00Z"},
    "3": {"email": "c@example.com", "uuid": "u3", "organizationUuid": "org", "organizationName": "Acme", "added": "2026-11-02T00:00:00Z", "disabled": true, "priority": 10}
  }
}"#,
    )
    .unwrap();
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    fs::write(backup.join("credentials/.creds-1-a@example.com.enc"), b64.encode(credential("a", HOUR))).unwrap();
    fs::write(backup.join("credentials/.creds-3-c@example.com.enc"), b64.encode(credential("c", HOUR))).unwrap();
    // The Python tool backs up the whole .claude.json text.
    fs::write(
        backup.join("configs/.claude-config-3-c@example.com.json"),
        r#"{"numStartups": 1, "oauthAccount": {"emailAddress": "c@example.com", "organizationUuid": "org"}}"#,
    )
    .unwrap();
    h.sign_in_live("a@example.com", &credential("a", HOUR));
    h.knows("a", "a@example.com", 1.0);
    let core = h.core();
    let snap = core.snapshot(false).unwrap();
    assert_eq!(snap.active, Some(1));
    assert!(snap.accounts[1].disabled);
    assert_eq!(snap.accounts[1].organization.as_deref(), Some("Acme"));
    core.switch_to(3, "test").unwrap();
    assert_eq!(h.live_email(), "c@example.com");
    let seq: Value = serde_json::from_str(&fs::read_to_string(backup.join("sequence.json")).unwrap()).unwrap();
    assert_eq!(seq["accounts"]["3"]["priority"], 10);
    assert_eq!(seq["accounts"]["3"]["disabled"], true);
}

#[test]
fn auto_switch_moves_off_a_hot_account() {
    let h = Home::new();
    let core = two_accounts(&h);
    core.set_settings(Settings { auto_enabled: true, ..Settings::default() }).unwrap();
    // b is active at 10%: hold.
    assert!(matches!(autoswitch::tick(&core), autoswitch::Event::Hold { .. }));
    // Now b runs hot; a has room.
    h.knows("b", "b@example.com", 95.0);
    let core = h.core_later(); // A restarted app has no readings, so it asks again.
    match autoswitch::tick(&core) {
        autoswitch::Event::Switched { to, .. } => assert_eq!(to, 1),
        other => panic!("expected a switch, got {other:?}"),
    }
    assert_eq!(h.live_email(), "a@example.com");
    // Cooldown: even if a is hot now, it holds.
    h.knows("a", "a@example.com", 96.0);
    let core = h.core_later();
    assert!(matches!(autoswitch::tick(&core), autoswitch::Event::Hold { .. } | autoswitch::Event::Blocked { .. }));
    assert_eq!(h.live_email(), "a@example.com");
}

#[test]
fn switching_does_not_ask_again_during_a_rate_limit() {
    let h = Home::new();
    let core = two_accounts(&h);
    h.fake.0.lock().unwrap().rate_limited = true;
    core.collect_usage();
    assert_eq!(h.fake.0.lock().unwrap().usage_calls, 2);
    core.switch_to(1, "test").unwrap();
    core.collect_usage();
    assert_eq!(h.fake.0.lock().unwrap().usage_calls, 2);
}

#[test]
fn a_saved_interval_below_the_floor_is_raised() {
    let h = Home::new();
    fs::create_dir_all(h.backup()).unwrap();
    fs::write(h.backup().join("desktop-settings.json"), r#"{"pollSecs": 30}"#).unwrap();
    let core = h.core();
    assert_eq!(core.settings().poll_secs, 180);
    assert_eq!(core.set_settings(Settings { poll_secs: 60, ..Settings::default() }).unwrap().poll_secs, 180);
}

#[test]
fn aliases_are_checked() {
    let h = Home::new();
    let core = two_accounts(&h);
    assert!(core.set_alias(2, Some("work".into())).is_err());
    assert!(core.set_alias(2, Some("123".into())).is_err());
    core.set_alias(2, Some("Home".into())).unwrap();
    assert_eq!(core.snapshot(false).unwrap().accounts[1].alias.as_deref(), Some("home"));
}
