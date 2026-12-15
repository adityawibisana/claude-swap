//! `Core` is everything the desktop app does with accounts: the snapshot the
//! window and tray draw, usage collection, switching, adding and removing.
//!
//! Rules carried over from the Python tool, which hold across this crate:
//!
//! - Lock order: claude-swap's `.lock`, Claude Code's credential locks, its
//!   config lock.
//! - No network under a lock. The one exception is refreshing the active
//!   account's expired token, done inside Claude Code's credential lock so a
//!   running Claude Code adopts the new token instead of colliding with it.
//! - A used refresh token's successor is never dropped: it is written to its
//!   slot, or stashed when that fails.
//! - A live credential enters a slot only when it is known to belong there.
//! - The active slot is read from the live login; `activeAccountNumber` is
//!   only the fallback.

use crate::{
    cred::{self, OAuth},
    error::{msg, Result},
    live::{account_email, account_field, Live},
    lock::{CredentialsLock, DirLock, FileLock, CONFIG_STALE, DEFAULT_TIMEOUT},
    oauth::{self, Profile, Refresh, UsageError, UsageReading, Window},
    paths::Paths,
    poll::{Pace, ERROR_BACKOFF},
    settings::{self, LogEntry, Settings, State, LOG_KEEP},
    store::{timestamp, AccountRecord, Sequence, Store, Vault},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

/// The network, behind a trait so tests never reach Anthropic.
pub trait Api: Send + Sync {
    fn refresh(&self, credential: &str) -> Refresh;
    fn usage(&self, access_token: &str) -> std::result::Result<UsageReading, UsageError>;
    fn profile(&self, access_token: &str) -> Option<Profile>;
}

pub struct HttpApi;

impl Api for HttpApi {
    fn refresh(&self, credential: &str) -> Refresh {
        oauth::refresh(credential)
    }
    fn usage(&self, access_token: &str) -> std::result::Result<UsageReading, UsageError> {
        oauth::fetch_usage(access_token)
    }
    fn profile(&self, access_token: &str) -> Option<Profile> {
        oauth::fetch_profile(access_token)
    }
}

#[derive(Default)]
struct UsageEntry {
    reading: Option<UsageReading>,
    error: Option<String>,
    pace: Pace,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Ok,
    /// The server refused the stored refresh token: sign in again.
    Dead,
    /// No stored sign-in for this slot.
    NoLogin,
    /// A setup token: it runs Claude Code but can't read usage.
    InferenceOnly,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    pub number: u32,
    pub email: String,
    pub alias: Option<String>,
    pub plan: Option<String>,
    pub organization: Option<String>,
    pub active: bool,
    pub disabled: bool,
    pub status: Status,
    pub switchable: bool,
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
    pub windows: Vec<Window>,
    pub usage_error: Option<String>,
    pub usage_age_secs: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub accounts: Vec<AccountView>,
    pub active: Option<u32>,
    /// The email Claude Code is signed in with, from its config.
    pub live_email: Option<String>,
    /// Claude Code is signed in to an account that has no slot yet.
    pub live_unsaved: bool,
    pub settings: Settings,
    pub log: Vec<LogEntry>,
    pub data_dir: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchOutcome {
    pub from: Option<u32>,
    pub to: u32,
    pub email: String,
    pub warning: Option<String>,
}

pub struct Core {
    pub paths: Paths,
    pub store: Store,
    pub live: Live,
    api: Box<dyn Api>,
    usage: Mutex<HashMap<u32, UsageEntry>>,
    collecting: AtomicBool,
    state: Mutex<State>,
    settings: Mutex<Settings>,
}

fn same_email(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Core {
    pub fn open_default() -> Result<Self> {
        let paths = Paths::from_env();
        let vault = Vault::for_platform();
        let store = Store::new(paths.backup_root(), vault);
        Ok(Self::with(paths, store, vault, Box::new(HttpApi)))
    }

    pub fn with(paths: Paths, store: Store, vault: Vault, api: Box<dyn Api>) -> Self {
        let state: State = settings::load(&store.root.join("desktop-state.json"));
        let prefs: Settings = settings::load::<Settings>(&store.root.join("desktop-settings.json")).validated();
        let (now, now_ms) = (Instant::now(), cred::now_ms());
        let usage = state
            .usage_pace
            .iter()
            .map(|(n, saved)| (*n, UsageEntry { pace: Pace::restore(saved, now, now_ms), ..Default::default() }))
            .collect();
        Self {
            live: Live::new(paths.clone(), vault),
            paths,
            store,
            api,
            usage: Mutex::new(usage),
            collecting: AtomicBool::new(false),
            state: Mutex::new(state),
            settings: Mutex::new(prefs),
        }
    }

    // ---- preferences and memory -------------------------------------------

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn set_settings(&self, new: Settings) -> Result<Settings> {
        let new = new.validated();
        settings::save(&self.store.root.join("desktop-settings.json"), &new)?;
        *self.settings.lock().unwrap() = new.clone();
        Ok(new)
    }

    fn save_state(&self, state: &State) {
        let _ = settings::save(&self.store.root.join("desktop-state.json"), state);
    }

    pub fn log(&self, text: impl Into<String>, by: &str) {
        let mut state = self.state.lock().unwrap();
        state.log.insert(
            0,
            LogEntry {
                at: cred::now_ms(),
                text: text.into(),
                by: by.to_string(),
            },
        );
        state.log.truncate(LOG_KEEP);
        self.save_state(&state);
    }

    fn dead_key(n: u32, email: &str) -> String {
        format!("{n}:{}", email.to_lowercase())
    }

    fn is_dead(&self, n: u32, email: &str) -> bool {
        self.state.lock().unwrap().dead.contains(&Self::dead_key(n, email))
    }

    fn set_dead(&self, n: u32, email: &str, dead: bool) {
        let key = Self::dead_key(n, email);
        let mut state = self.state.lock().unwrap();
        let had = state.dead.contains(&key);
        if dead && !had {
            state.dead.push(key);
        } else if !dead && had {
            state.dead.retain(|k| k != &key);
        } else {
            return;
        }
        self.save_state(&state);
    }

    pub fn last_switch_at(&self) -> Option<i64> {
        self.state.lock().unwrap().last_switch_at
    }

    // ---- who is active ----------------------------------------------------

    /// The slot Claude Code is using: the slot whose stored refresh token is
    /// the live one, else the slot named by the live config's email, else
    /// `activeAccountNumber`.
    fn active_slot(&self, seq: &Sequence, live_oauth: Option<&OAuth>, live_email: Option<&str>) -> Option<u32> {
        let live_rt = live_oauth.and_then(|o| o.refresh_token.as_deref());
        if let (Some(rt), Some(n)) = (live_rt, seq.active_account_number) {
            if let Some(rec) = seq.record(n) {
                if self.stored_oauth(n, &rec.email).and_then(|o| o.refresh_token).as_deref() == Some(rt) {
                    return Some(n);
                }
            }
        }
        if let Some(email) = live_email {
            let matches: Vec<u32> = seq
                .numbers()
                .into_iter()
                .filter(|n| same_email(&seq.record(*n).unwrap().email, email))
                .collect();
            if matches.len() == 1 {
                return Some(matches[0]);
            }
            if let Some(n) = seq.active_account_number.filter(|n| matches.contains(n)) {
                return Some(n);
            }
            if !matches.is_empty() {
                return Some(matches[0]);
            }
            return None;
        }
        seq.active_account_number.filter(|n| seq.record(*n).is_some())
    }

    /// The one slot whose stored refresh token is the live one.
    fn slot_of_live_token(&self, seq: &Sequence, live_oauth: Option<&OAuth>) -> Option<u32> {
        let rt = live_oauth?.refresh_token.as_deref()?;
        let mut owners = seq.numbers().into_iter().filter(|n| {
            let rec = seq.record(*n).unwrap();
            self.stored_oauth(*n, &rec.email).and_then(|o| o.refresh_token).as_deref() == Some(rt)
        });
        let n = owners.next()?;
        owners.next().is_none().then_some(n)
    }

    /// Put the account the live login belongs to back into the config's
    /// `oauthAccount` when that names another account. Returns the email
    /// written, `None` when nothing needed doing.
    ///
    /// Claude Code (2.1.341) shows the account `oauthAccount` names and does
    /// not correct it from its login: `claude auth status` then reports one
    /// account's email and `orgId` beside the other's
    /// `storedLoginOrganizationUuid`, and a newly started process keeps the
    /// wrong name.
    ///
    /// The owner is the one slot whose stored refresh token is the live one,
    /// checked again under the switch locks. Only that slot's saved
    /// `oauthAccount` is written, and nothing else in the config.
    pub fn repair_label(&self) -> Result<Option<String>> {
        if self.label_needs_repair(&self.store.load_or_default()?)?.is_none() {
            return Ok(None);
        }
        let _locks = self.take_switch_locks()?;
        let Some((n, email, label)) = self.label_needs_repair(&self.store.load_or_default()?)? else {
            return Ok(None);
        };
        let Some(account) = self.store.read_oauth_account(n, &email)? else {
            return Ok(None);
        };
        self.live.write_oauth_account(&account)?;
        let text = match label {
            Some(label) => format!("Claude Code's config named {label} while it uses {email}; corrected it"),
            None => format!("Claude Code's config named no account while it uses {email}; corrected it"),
        };
        // Something that keeps writing the old name back is reported once, not every pass.
        if self.state.lock().unwrap().log.first().is_none_or(|e| e.text != text) {
            self.log(text, "Account check");
        }
        Ok(Some(email))
    }

    /// The slot the live login belongs to, its email and the name the config
    /// gives instead, when the two differ.
    fn label_needs_repair(&self, seq: &Sequence) -> Result<Option<(u32, String, Option<String>)>> {
        let live_oauth = self.live.read_credential()?.as_deref().and_then(cred::parse);
        let Some(n) = self.slot_of_live_token(seq, live_oauth.as_ref()) else {
            return Ok(None);
        };
        let email = seq.record(n).unwrap().email.clone();
        let label = self.live.read_oauth_account()?.as_ref().and_then(account_email);
        if label.as_deref().is_some_and(|l| same_email(l, &email)) {
            return Ok(None);
        }
        Ok(Some((n, email, label)))
    }

    fn stored_oauth(&self, n: u32, email: &str) -> Option<OAuth> {
        self.store.read_credential(n, email).ok().flatten().as_deref().and_then(cred::parse)
    }

    // ---- snapshot ---------------------------------------------------------

    /// Everything the window and tray draw. With `collect`, usage that is due
    /// is fetched first; otherwise only what is already known is shown.
    pub fn snapshot(&self, collect: bool) -> Result<Snapshot> {
        if collect {
            self.collect_usage();
        }
        let seq = self.store.load_or_default()?;
        let live_cred = self.live.read_credential().ok().flatten();
        let live_oauth = live_cred.as_deref().and_then(cred::parse);
        let live_account = self.live.read_oauth_account().ok().flatten();
        let live_email = live_account.as_ref().and_then(account_email);
        let active = self.active_slot(&seq, live_oauth.as_ref(), live_email.as_deref());
        let usage = self.usage.lock().unwrap();
        let mut accounts = Vec::new();
        for n in seq.numbers() {
            let rec = seq.record(n).unwrap();
            let is_active = active == Some(n);
            let oauth = if is_active {
                live_oauth.clone()
            } else {
                self.stored_oauth(n, &rec.email)
            };
            let status = if self.is_dead(n, &rec.email) {
                Status::Dead
            } else {
                match &oauth {
                    None => Status::NoLogin,
                    Some(o) if cred::is_inference_only(o) => Status::InferenceOnly,
                    Some(_) => Status::Ok,
                }
            };
            let entry = usage.get(&n);
            let reading = entry.and_then(|e| e.reading.clone());
            let windows = reading.as_ref().map(|r| r.windows.clone()).unwrap_or_default();
            accounts.push(AccountView {
                number: n,
                email: rec.email.clone(),
                alias: rec.alias.clone(),
                plan: oauth.as_ref().and_then(cred::plan_label),
                organization: rec.organization_name.clone().filter(|s| !s.is_empty()),
                active: is_active,
                disabled: rec.disabled,
                switchable: !is_active && matches!(status, Status::Ok | Status::InferenceOnly),
                status,
                five_hour: reading.as_ref().and_then(|r| r.get("five_hour").cloned()),
                seven_day: reading.as_ref().and_then(|r| r.get("seven_day").cloned()),
                windows,
                usage_error: entry.and_then(|e| e.error.clone()),
                usage_age_secs: entry.and_then(|e| e.pace.fetched_at()).map(|t| t.elapsed().as_secs()),
            });
        }
        drop(usage);
        let live_unsaved = live_email
            .as_deref()
            .is_some_and(|e| seq.find(e, live_account.as_ref().and_then(|a| account_field(a, "organizationUuid")).as_deref()).is_none());
        let state = self.state.lock().unwrap();
        Ok(Snapshot {
            accounts,
            active,
            live_email,
            live_unsaved,
            settings: self.settings(),
            log: state.log.clone(),
            data_dir: self.store.root.display().to_string(),
        })
    }

    // ---- usage ------------------------------------------------------------

    fn due(&self, n: u32) -> bool {
        let usage = self.usage.lock().unwrap();
        usage.get(&n).is_none_or(|e| e.pace.due(Instant::now()))
    }

    fn record_usage(&self, n: u32, email: &str, result: std::result::Result<UsageReading, UsageError>, active: bool) {
        let settings = self.settings();
        let now = Instant::now();
        let mut usage = self.usage.lock().unwrap();
        let entry = usage.entry(n).or_default();
        // A 429 that starts a block is logged once, not every refused check.
        let mut blocked = None;
        match result {
            Ok(reading) => {
                entry.pace.succeeded(now, entry.reading.as_ref(), &reading, active, &settings);
                entry.reading = Some(reading);
                entry.error = None;
            }
            Err(e) => {
                let was_limited = entry.pace.limited(now);
                entry.pace.failed(now, &e);
                entry.error = Some(e.describe());
                if let UsageError::RateLimited(asked) = e {
                    if !was_limited {
                        blocked = Some((asked, entry.pace.due_in(now)));
                    }
                }
            }
        }
        let saved = entry.pace.save(now, cred::now_ms());
        drop(usage);
        {
            let mut state = self.state.lock().unwrap();
            state.usage_pace.insert(n, saved);
            self.save_state(&state);
        }
        if let Some((asked, wait)) = blocked {
            let asked = asked.map_or("named no wait".to_string(), |s| format!("asked for {s}s"));
            let minutes = wait.as_secs().div_ceil(60);
            self.log(
                format!("Usage checks for {email} were rate-limited (the server {asked}); next check in {minutes} min"),
                "Usage check",
            );
        }
    }

    fn note_usage_error(&self, n: u32, text: &str, retry: Duration) {
        let mut usage = self.usage.lock().unwrap();
        let entry = usage.entry(n).or_default();
        entry.error = Some(text.to_string());
        entry.pace.wait(Instant::now(), retry);
    }

    /// Ask for a fresh reading of these slots as soon as their request budget
    /// allows (`Pace::hurry`).
    pub fn invalidate_usage(&self, slots: &[u32]) {
        let mut usage = self.usage.lock().unwrap();
        for n in slots {
            if let Some(e) = usage.get_mut(n) {
                e.pace.hurry(Instant::now());
            }
        }
    }

    /// Fetch usage for every slot that is due. Never panics and never returns
    /// an error: a failure is shown on the account it belongs to. One
    /// collection runs at a time; a caller arriving meanwhile goes on with
    /// what is known.
    pub fn collect_usage(&self) {
        if self.collecting.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.collect_inner();
        self.collecting.store(false, Ordering::Release);
    }

    fn collect_inner(&self) -> Result<()> {
        let seq = self.store.load_or_default()?;
        let live_cred = self.live.read_credential().ok().flatten();
        let live_oauth = live_cred.as_deref().and_then(cred::parse);
        let live_email = self.live.read_oauth_account().ok().flatten().as_ref().and_then(account_email);
        let active = self.active_slot(&seq, live_oauth.as_ref(), live_email.as_deref());
        let mut network_ok = true;

        // The active account first: it decides whether the network works.
        if let Some(n) = active.filter(|n| self.due(*n)) {
            match live_oauth.clone() {
                Some(o) if cred::is_inference_only(&o) => {}
                Some(mut o) => {
                    if cred::is_expired(&o) {
                        match self.refresh_active() {
                            Ok(Some(fresh)) => o = fresh,
                            Ok(None) => {}
                            Err(e) => self.note_usage_error(n, &e.to_string(), ERROR_BACKOFF),
                        }
                    }
                    if let Some(token) = o.access_token.as_deref().filter(|_| !cred::is_expired(&o)) {
                        let result = self.api.usage(token);
                        network_ok = !matches!(result, Err(UsageError::Network));
                        let email = seq.record(n).map(|r| r.email.clone()).unwrap_or_default();
                        self.record_usage(n, &email, result, true);
                    } else {
                        self.note_usage_error(n, "waiting for Claude Code to renew its sign-in", ERROR_BACKOFF);
                    }
                }
                None => self.note_usage_error(n, "Claude Code is signed out", ERROR_BACKOFF),
            }
        }

        for n in seq.numbers() {
            if Some(n) == active || !self.due(n) || !network_ok {
                continue;
            }
            let email = seq.record(n).unwrap().email.clone();
            if self.is_dead(n, &email) {
                continue;
            }
            let Some(mut credential) = self.store.read_credential(n, &email).ok().flatten() else {
                continue;
            };
            let Some(mut o) = cred::parse(&credential) else { continue };
            if cred::is_inference_only(&o) {
                continue;
            }
            if cred::is_expired(&o) {
                match self.refresh_slot(n, &email) {
                    Ok(Some(fresh)) => {
                        credential = fresh;
                        o = cred::parse(&credential).unwrap_or_default();
                    }
                    Ok(None) => continue,
                    Err(e) => {
                        self.note_usage_error(n, &e.to_string(), ERROR_BACKOFF);
                        continue;
                    }
                }
            }
            let Some(token) = o.access_token.clone() else { continue };
            let mut result = self.api.usage(&token);
            if matches!(result, Err(UsageError::Unauthorized)) {
                // The stored access token was revoked early: renew it once.
                if let Ok(Some(fresh)) = self.refresh_slot_forced(n, &email, &token) {
                    if let Some(t) = cred::parse(&fresh).and_then(|o| o.access_token) {
                        result = self.api.usage(&t);
                    }
                }
            }
            if matches!(result, Err(UsageError::Network)) {
                network_ok = false;
            }
            self.record_usage(n, &email, result, false);
        }
        Ok(())
    }

    /// Renew the live credential inside Claude Code's credential lock, so a
    /// running Claude Code sees the new token instead of colliding with it.
    fn refresh_active(&self) -> Result<Option<OAuth>> {
        let _cc = CredentialsLock::acquire(&self.paths)?;
        let Some(credential) = self.live.read_credential()? else { return Ok(None) };
        let Some(o) = cred::parse(&credential) else { return Ok(None) };
        if !cred::is_expired(&o) {
            return Ok(Some(o)); // Claude Code renewed it meanwhile.
        }
        match self.api.refresh(&credential) {
            Refresh::Fresh(next) => {
                if let Err(e) = self.live.write_credential(&next) {
                    let kept = self.store.stash(&next, "live")?;
                    return Err(msg(format!(
                        "Renewed the active sign-in but could not save it ({e}); a copy is in {}",
                        kept.display()
                    )));
                }
                Ok(cred::parse(&next))
            }
            Refresh::Dead(code) => Err(msg(format!(
                "The active sign-in was refused ({code}). Sign in to Claude Code again."
            ))),
            Refresh::Transient | Refresh::NoRefreshToken => Ok(None),
        }
    }

    /// Renew a stored, idle slot's credential when it has expired.
    fn refresh_slot(&self, n: u32, email: &str) -> Result<Option<String>> {
        self.consume_grant(n, email, cred::is_expired)
    }

    /// Renew a stored slot whose access token was refused, unless another
    /// process already replaced that token.
    fn refresh_slot_forced(&self, n: u32, email: &str, refused_token: &str) -> Result<Option<String>> {
        let refused = refused_token.to_string();
        self.consume_grant(n, email, move |o| o.access_token.as_deref() == Some(refused.as_str()))
    }

    /// The one gate every refresh of a stored credential goes through: it
    /// serialises refreshes of a slot (with the Python tool too, through the
    /// same `.consume-{n}.lock`), re-reads the freshest copy, and always
    /// persists or stashes the successor.
    fn consume_grant(&self, n: u32, email: &str, still_needed: impl Fn(&OAuth) -> bool) -> Result<Option<String>> {
        let _gate = FileLock::acquire(&self.store.consume_lock_path(n), Duration::from_secs(40))?;
        let Some(credential) = self.store.read_credential(n, email)? else { return Ok(None) };
        let Some(o) = cred::parse(&credential) else { return Ok(None) };
        if !still_needed(&o) {
            return Ok(Some(credential));
        }
        match self.api.refresh(&credential) {
            Refresh::Fresh(next) => {
                if let Err(e) = self.store.write_credential(n, email, &next) {
                    let kept = self.store.stash(&next, &format!("slot{n}"))?;
                    return Err(msg(format!(
                        "Renewed account {n}'s sign-in but could not save it ({e}); a copy is in {}",
                        kept.display()
                    )));
                }
                self.set_dead(n, email, false);
                Ok(Some(next))
            }
            Refresh::Dead(_) => {
                self.set_dead(n, email, true);
                self.log(format!("{email} needs to sign in again: its saved sign-in was refused"), "Usage check");
                Ok(None)
            }
            Refresh::Transient | Refresh::NoRefreshToken => Ok(None),
        }
    }

    // ---- switching --------------------------------------------------------

    fn take_switch_locks(&self) -> Result<(FileLock, CredentialsLock, DirLock)> {
        let own = FileLock::acquire(&self.store.lock_path(), Duration::from_secs(10))?;
        let cc = CredentialsLock::acquire(&self.paths)?;
        let config = DirLock::acquire(self.paths.config_lock(), CONFIG_STALE, DEFAULT_TIMEOUT)?;
        Ok((own, cc, config))
    }

    /// Whose credential is live, asked of the profile endpoint while no lock
    /// is held. `None` when that can't be told (offline, expired token).
    fn live_identity(&self) -> (Option<String>, Option<Profile>) {
        let credential = self.live.read_credential().ok().flatten();
        let profile = credential
            .as_deref()
            .and_then(cred::parse)
            .filter(|o| !cred::is_expired(o))
            .and_then(|o| o.access_token)
            .and_then(|t| self.api.profile(&t));
        (credential, profile)
    }

    /// Decide which slot the live credential belongs to. Only a slot this
    /// returns may receive it.
    fn owner_of_live(
        &self,
        seq: &Sequence,
        live: &str,
        profile: Option<&Profile>,
        live_account: Option<&Value>,
    ) -> Option<u32> {
        if let Some(p) = profile {
            let email = p.email.as_deref()?;
            return seq.find(email, p.organization_uuid.as_deref());
        }
        let live_rt = cred::parse(live).and_then(|o| o.refresh_token)?;
        for n in seq.numbers() {
            let rec = seq.record(n).unwrap();
            if self.stored_oauth(n, &rec.email).and_then(|o| o.refresh_token).as_deref() == Some(live_rt.as_str()) {
                return Some(n);
            }
        }
        // Weaker evidence: the config names the recorded active account with
        // the same account id. Claude Code rewrites the two together.
        let account = live_account?;
        let email = account_email(account)?;
        let n = seq.active_account_number?;
        let rec = seq.record(n)?;
        let uuid_matches = match (account_field(account, "accountUuid"), rec.uuid.as_deref()) {
            (Some(a), Some(b)) if !b.is_empty() => a == b,
            _ => false,
        };
        (same_email(&rec.email, &email) && uuid_matches).then_some(n)
    }

    pub fn switch_to(&self, target: u32, by: &str) -> Result<SwitchOutcome> {
        let (live_before, profile) = self.live_identity();
        let (_own, _cc, _config) = self.take_switch_locks()?;

        let mut seq = self
            .store
            .load()?
            .ok_or_else(|| msg("No accounts are saved yet. Add one first."))?;
        let rec = seq
            .record(target)
            .cloned()
            .ok_or_else(|| msg(format!("There is no account {target}.")))?;
        if self.is_dead(target, &rec.email) {
            return Err(msg(format!("{} needs to sign in again before it can be used.", rec.email)));
        }

        let live_now = self.live.read_credential()?;
        let live_account = self.live.read_oauth_account()?;
        // The identity was looked up for the credential read before the locks.
        let profile = if live_now == live_before { profile } else { None };
        let mut warning = None;
        let mut undo: Vec<Undo> = Vec::new();
        let mut renamed = false;

        let result = (|| -> Result<SwitchOutcome> {
            // 1. Back up the outgoing login, only into the slot it belongs to.
            let mut from = None;
            if let Some(live) = live_now.as_deref() {
                match self.owner_of_live(&seq, live, profile.as_ref(), live_account.as_ref()) {
                    Some(owner) => {
                        let email = seq.record(owner).unwrap().email.clone();
                        let previous = self.store.read_credential(owner, &email)?;
                        let previous_account = self.store.read_oauth_account(owner, &email)?;
                        undo.push(Undo::Slot { n: owner, email: email.clone(), credential: previous, account: previous_account });
                        self.store.write_credential(owner, &email, live)?;
                        if let Some(acc) = live_account.as_ref().filter(|a| account_email(a).is_some_and(|e| same_email(&e, &email))) {
                            self.store.write_oauth_account(owner, &email, acc)?;
                        }
                        from = Some(owner);
                    }
                    None => {
                        let kept = self.store.stash(live, "unplaced")?;
                        warning = Some(format!(
                            "The sign-in Claude Code was using didn't match a saved account, so a copy was kept in {}.",
                            kept.display()
                        ));
                    }
                }
            }
            if from == Some(target) && seq.active_account_number == Some(target) {
                // Already active: only the name in the config may need setting.
                if !live_account.as_ref().and_then(account_email).is_some_and(|e| same_email(&e, &rec.email)) {
                    if let Some(account) = self.store.read_oauth_account(target, &rec.email)? {
                        undo.push(Undo::LiveConfig(self.live.read_config_text()?));
                        self.live.write_oauth_account(&account)?;
                        renamed = true;
                    }
                }
                return Ok(SwitchOutcome { from, to: target, email: rec.email.clone(), warning: warning.clone() });
            }

            // 2. The target's stored login.
            let credential = self
                .store
                .read_credential(target, &rec.email)?
                .ok_or_else(|| msg(format!("{} has no saved sign-in. Sign in again.", rec.email)))?;
            let account = self
                .store
                .read_oauth_account(target, &rec.email)?
                .ok_or_else(|| msg(format!("{} has no saved account details. Sign in again.", rec.email)))?;

            // 3. The live credential.
            undo.push(Undo::LiveCredential(live_now.clone()));
            self.live.write_credential(&credential)?;

            // 4. oauthAccount in the live config, nothing else.
            undo.push(Undo::LiveConfig(self.live.read_config_text()?));
            self.live.write_oauth_account(&account)?;

            // 5. The active slot.
            seq.active_account_number = Some(target);
            self.store.save(&mut seq)?;
            Ok(SwitchOutcome { from, to: target, email: rec.email.clone(), warning: warning.clone() })
        })();

        if result.is_err() {
            for step in undo.into_iter().rev() {
                let _ = match step {
                    Undo::LiveCredential(Some(c)) => self.live.write_credential(&c),
                    Undo::LiveCredential(None) => self.live.delete_credential(),
                    Undo::LiveConfig(Some(text)) => self.live.write_config_text(&text),
                    Undo::LiveConfig(None) => Ok(()),
                    Undo::Slot { n, email, credential, account } => {
                        let a = credential.map(|c| self.store.write_credential(n, &email, &c)).unwrap_or(Ok(()));
                        let b = account.map(|v| self.store.write_oauth_account(n, &email, &v)).unwrap_or(Ok(()));
                        a.and(b)
                    }
                };
            }
            return result;
        }
        let outcome = result?;
        {
            let mut state = self.state.lock().unwrap();
            state.last_switch_at = Some(cred::now_ms());
            self.save_state(&state);
        }
        let from_text = outcome
            .from
            .and_then(|n| seq.record(n).map(|r| r.email.clone()))
            .map(|e| format!("{e} → "))
            .unwrap_or_default();
        if renamed {
            self.log(format!("Set Claude Code's account name back to {}", outcome.email), by);
        } else {
            self.log(format!("Switched {from_text}{}", outcome.email), by);
        }
        let mut touched = vec![target];
        touched.extend(outcome.from);
        self.invalidate_usage(&touched);
        Ok(outcome)
    }

    // ---- adding and removing ---------------------------------------------

    /// Save the login Claude Code is using now. Returns its slot.
    pub fn add_current(&self, alias: Option<String>) -> Result<u32> {
        let alias = alias.map(|a| normalize_alias(&a)).transpose()?;
        let (live_before, profile) = self.live_identity();
        let live_cred = live_before.ok_or_else(|| msg("Claude Code isn't signed in on this computer."))?;
        let oauth = cred::parse(&live_cred).ok_or_else(|| msg("Claude Code's sign-in couldn't be read."))?;
        if oauth.refresh_token.is_none() {
            return Err(msg("Claude Code's sign-in has no refresh token, so it can't be saved."));
        }
        let account = self
            .live
            .read_oauth_account()?
            .ok_or_else(|| msg("Claude Code's config names no account. Open Claude Code once and try again."))?;
        let email = account_email(&account).ok_or_else(|| msg("Claude Code's config names no account."))?;
        if let Some(p_email) = profile.as_ref().and_then(|p| p.email.clone()) {
            if !same_email(&p_email, &email) {
                return Err(msg(format!(
                    "Claude Code's config says {email} but its sign-in belongs to {p_email}. Open Claude Code once so it settles, then try again."
                )));
            }
        }
        let (_own, _cc, _config) = self.take_switch_locks()?;
        if self.live.read_credential()?.as_deref() != Some(live_cred.as_str()) {
            return Err(msg("Claude Code changed its sign-in just now. Try again."));
        }
        let n = self.store_slot(&account, &email, &live_cred, alias, true)?;
        drop((_own, _cc, _config));
        self.log(format!("Saved {email} as account {n}"), "You");
        Ok(n)
    }

    /// Store a login that came back from a sign-in. Doesn't change which
    /// account is active, except to keep the live login in step when the
    /// account signed in is the active one.
    pub fn add_login(&self, credential: &str, account: &Value, alias: Option<String>) -> Result<u32> {
        let alias = alias.map(|a| normalize_alias(&a)).transpose()?;
        let email = account_email(account).ok_or_else(|| msg("The sign-in returned no account."))?;
        let (_own, _cc, _config) = self.take_switch_locks()?;
        let seq = self.store.load_or_default()?;
        let live_cred = self.live.read_credential()?;
        let live_account = self.live.read_oauth_account()?;
        let live_email = live_account.as_ref().and_then(account_email);
        let active = self.active_slot(&seq, live_cred.as_deref().and_then(cred::parse).as_ref(), live_email.as_deref());
        let n = self.store_slot(account, &email, credential, alias, false)?;
        if active == Some(n) {
            self.live.write_credential(credential)?;
            self.live.write_oauth_account(account)?;
        }
        drop((_own, _cc, _config));
        self.log(format!("Signed in {email} as account {n}"), "You");
        Ok(n)
    }

    fn store_slot(&self, account: &Value, email: &str, credential: &str, alias: Option<String>, activate: bool) -> Result<u32> {
        let mut seq = self.store.load_or_default()?;
        let org = account_field(account, "organizationUuid");
        let n = seq.find(email, org.as_deref()).unwrap_or_else(|| seq.next_number());
        if let Some(a) = alias.as_deref() {
            if let Some(other) = seq.numbers().into_iter().find(|m| *m != n && seq.record(*m).unwrap().alias.as_deref() == Some(a)) {
                return Err(msg(format!("Account {other} already uses the name {a}.")));
            }
        }
        let old = seq.record(n).cloned();
        if let Some(prev) = old.as_ref().filter(|r| r.email != email) {
            self.store.delete_slot_files(n, &prev.email)?;
        }
        self.store.write_credential(n, email, credential)?;
        self.store.write_oauth_account(n, email, account)?;
        let mut rec = old.unwrap_or_else(|| AccountRecord { added: Some(timestamp()), ..Default::default() });
        rec.email = email.to_string();
        rec.uuid = account_field(account, "accountUuid").or(rec.uuid);
        rec.organization_uuid = org.or(rec.organization_uuid);
        rec.organization_name = account_field(account, "organizationName").or(rec.organization_name);
        if alias.is_some() {
            rec.alias = alias;
        }
        seq.accounts.insert(n.to_string(), rec);
        if activate {
            seq.active_account_number = Some(n);
        }
        self.store.save(&mut seq)?;
        self.set_dead(n, email, false);
        self.invalidate_usage(&[n]);
        Ok(n)
    }

    pub fn remove(&self, n: u32) -> Result<()> {
        let snap = self.snapshot(false)?;
        if snap.active == Some(n) {
            return Err(msg("That account is in use. Switch to another one before removing it."));
        }
        let _own = FileLock::acquire(&self.store.lock_path(), Duration::from_secs(10))?;
        let mut seq = self.store.load()?.ok_or_else(|| msg("No accounts are saved."))?;
        let rec = seq.accounts.remove(&n.to_string()).ok_or_else(|| msg(format!("There is no account {n}.")))?;
        self.store.delete_slot_files(n, &rec.email)?;
        if seq.active_account_number == Some(n) {
            seq.active_account_number = None;
        }
        self.store.save(&mut seq)?;
        self.set_dead(n, &rec.email, false);
        self.usage.lock().unwrap().remove(&n);
        self.state.lock().unwrap().usage_pace.remove(&n); // saved by the log below
        self.log(format!("Removed {}", rec.email), "You");
        Ok(())
    }

    pub fn set_alias(&self, n: u32, alias: Option<String>) -> Result<()> {
        let alias = alias.filter(|a| !a.trim().is_empty()).map(|a| normalize_alias(&a)).transpose()?;
        self.edit_record(n, |seq, rec| {
            if let Some(a) = alias.as_deref() {
                if let Some(other) = seq.numbers().into_iter().find(|m| *m != n && seq.record(*m).unwrap().alias.as_deref() == Some(a)) {
                    return Err(msg(format!("Account {other} already uses the name {a}.")));
                }
            }
            rec.alias = alias.clone();
            Ok(())
        })
    }

    pub fn set_disabled(&self, n: u32, disabled: bool) -> Result<()> {
        self.edit_record(n, |_, rec| {
            rec.disabled = disabled;
            Ok(())
        })
    }

    fn edit_record(&self, n: u32, f: impl FnOnce(&Sequence, &mut AccountRecord) -> Result<()>) -> Result<()> {
        let _own = FileLock::acquire(&self.store.lock_path(), Duration::from_secs(10))?;
        let mut seq = self.store.load()?.ok_or_else(|| msg("No accounts are saved."))?;
        let mut rec = seq.record(n).cloned().ok_or_else(|| msg(format!("There is no account {n}.")))?;
        f(&seq, &mut rec)?;
        seq.accounts.insert(n.to_string(), rec);
        self.store.save(&mut seq)
    }

    /// The slot's stored credential, for seeding a session profile.
    pub fn slot_login(&self, n: u32) -> Result<(String, String, Value)> {
        let seq = self.store.load()?.ok_or_else(|| msg("No accounts are saved."))?;
        let rec = seq.record(n).ok_or_else(|| msg(format!("There is no account {n}.")))?;
        let credential = self
            .store
            .read_credential(n, &rec.email)?
            .ok_or_else(|| msg(format!("{} has no saved sign-in.", rec.email)))?;
        let account = self
            .store
            .read_oauth_account(n, &rec.email)?
            .ok_or_else(|| msg(format!("{} has no saved account details.", rec.email)))?;
        Ok((rec.email.clone(), credential, account))
    }

    /// Adopt a newer credential found elsewhere (a session profile) into the
    /// slot, through the same gate as a refresh.
    pub fn adopt_if_newer(&self, n: u32, email: &str, candidate: &str) -> Result<bool> {
        let Some(new) = cred::parse(candidate) else { return Ok(false) };
        let _gate = FileLock::acquire(&self.store.consume_lock_path(n), Duration::from_secs(40))?;
        let stored = self.store.read_credential(n, email)?;
        let old = stored.as_deref().and_then(cred::parse);
        let newer = match (&old, new.expires_at) {
            (None, _) => true,
            (Some(o), Some(at)) => o.refresh_token != new.refresh_token && o.expires_at.unwrap_or(0) < at,
            (Some(_), None) => false,
        };
        if newer {
            self.store.write_credential(n, email, candidate)?;
        }
        Ok(newer)
    }

    pub fn data_dir(&self) -> PathBuf {
        self.store.root.clone()
    }
}

enum Undo {
    LiveCredential(Option<String>),
    LiveConfig(Option<String>),
    Slot {
        n: u32,
        email: String,
        credential: Option<String>,
        account: Option<Value>,
    },
}

/// Lowercase and check a short name: letters, digits, `-`, `_` and `.`, not
/// all digits (that would read as a slot number) and not starting with `-`.
pub fn normalize_alias(name: &str) -> Result<String> {
    let a = name.trim().to_lowercase();
    if a.is_empty() {
        return Err(msg("A name can't be empty."));
    }
    if a.chars().all(|c| c.is_ascii_digit()) {
        return Err(msg("A name can't be only digits."));
    }
    if a.starts_with('-') {
        return Err(msg("A name can't start with '-'."));
    }
    if !a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c)) {
        return Err(msg("A name may only use letters, digits, '-', '_' and '.'."));
    }
    Ok(a)
}
