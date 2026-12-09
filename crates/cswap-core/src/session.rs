//! Run a second account side by side: open a terminal running Claude Code
//! with `CLAUDE_CONFIG_DIR` pointed at a profile folder of that account's own.
//! Everything else stays on the active account.
//!
//! Profiles live in `<backup root>/desktop-sessions/<n>-<email>/`, apart from
//! the Python tool's `sessions/`, whose layout this app doesn't manage.
//!
//! Two copies of one refresh token drift apart once either is renewed, so:
//!
//! - Before a profile is seeded, a newer credential already in it is adopted
//!   into the slot (through the same gate as a refresh), and only then is the
//!   slot's credential written back to the profile.
//! - The account Claude Code already uses by default gets a plain `claude`,
//!   never a second profile.

use crate::{
    core::Core,
    error::{msg, IoContext, Result},
    fsutil::{atomic_write, read_optional},
    keychain,
    paths::keychain_service_for,
    signin::{dropped_env, find_claude},
    store::Vault,
};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub fn profile_dir(core: &Core, n: u32, email: &str) -> PathBuf {
    core.store.root.join("desktop-sessions").join(format!("{n}-{email}"))
}

fn profile_key(dir: &Path) -> String {
    dir.to_string_lossy().into_owned()
}

fn read_profile_credential(core: &Core, dir: &Path) -> Option<String> {
    match core.live.vault {
        Vault::Keychain => keychain::get(&keychain_service_for(&profile_key(dir)), &keychain::account_name()).ok().flatten(),
        Vault::Files => read_optional(&dir.join(".credentials.json")).ok().flatten(),
    }
}

fn write_profile_credential(core: &Core, dir: &Path, credential: &str) -> Result<()> {
    match core.live.vault {
        Vault::Keychain => keychain::set(&keychain_service_for(&profile_key(dir)), &keychain::account_name(), credential),
        Vault::Files => atomic_write(&dir.join(".credentials.json"), credential.as_bytes(), true),
    }
}

/// Create or refresh the profile for slot `n`. Returns its folder.
pub fn prepare_profile(core: &Core, n: u32) -> Result<PathBuf> {
    let (email, _, _) = core.slot_login(n)?;
    let dir = profile_dir(core, n, &email);
    std::fs::create_dir_all(&dir).ctx(|| format!("could not create {}", dir.display()))?;
    if let Some(found) = read_profile_credential(core, &dir) {
        core.adopt_if_newer(n, &email, &found)?;
    }
    let (_, credential, account) = core.slot_login(n)?;
    write_profile_credential(core, &dir, &credential)?;

    let config_path = dir.join(".claude.json");
    let mut config: Map<String, Value> = read_optional(&config_path)?
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if let Ok(Some(text)) = core.live.read_config_text() {
        if let Ok(Value::Object(main)) = serde_json::from_str::<Value>(&text) {
            for key in ["hasCompletedOnboarding", "lastOnboardingVersion", "theme", "bypassPermissionsModeAccepted"] {
                if let (Some(v), false) = (main.get(key), config.contains_key(key)) {
                    config.insert(key.into(), v.clone());
                }
            }
        }
    }
    config.insert("oauthAccount".into(), account);
    let text = serde_json::to_string_pretty(&config).map_err(|e| msg(e.to_string()))?;
    atomic_write(&config_path, text.as_bytes(), true)?;

    // Bring the person's settings along once.
    let settings = core.paths.default_config_home().join("settings.json");
    let target = dir.join("settings.json");
    if settings.is_file() && !target.exists() {
        let _ = std::fs::copy(&settings, &target);
    }
    Ok(dir)
}

/// Open a terminal in `folder` running Claude Code as slot `n`.
pub fn open_terminal(core: &Core, n: u32, folder: Option<PathBuf>) -> Result<String> {
    let snap = core.snapshot(false)?;
    let account = snap
        .accounts
        .iter()
        .find(|a| a.number == n)
        .ok_or_else(|| msg(format!("There is no account {n}.")))?;
    let claude = find_claude(&core.paths.home)
        .ok_or_else(|| msg("Claude Code wasn't found. Install it and try again."))?;
    let cwd = folder.filter(|f| f.is_dir()).unwrap_or_else(|| core.paths.home.clone());
    let profile = if account.active {
        None
    } else {
        Some(prepare_profile(core, n)?)
    };
    launch_terminal(&claude, &cwd, profile.as_deref(), &account.email)?;
    let how = if account.active { "as the default login" } else { "in its own profile" };
    core.log(format!("Opened Claude Code for {} {how} in {}", account.email, cwd.display()), "You");
    Ok(account.email.clone())
}

#[cfg_attr(windows, allow(dead_code))]
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn launch_terminal(claude: &Path, cwd: &Path, profile: Option<&Path>, email: &str) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("cmd");
        // `start` opens a new console window that inherits this environment.
        cmd.raw_arg(format!(
            "/C start \"Claude Code - {}\" /D \"{}\" cmd /K \"\"{}\"\"",
            email.replace('"', ""),
            cwd.display(),
            claude.display()
        ));
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        set_env(&mut cmd, profile);
        cmd.spawn().ctx(|| "could not open a terminal".into())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = email;
        let dir = profile.map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir);
        let script = dir.join(".cswap-launch.command");
        let mut body = String::from("#!/bin/sh\n");
        body.push_str(&format!("cd {}\n", sh_quote(&cwd.to_string_lossy())));
        if profile.is_some() {
            for name in dropped_env() {
                body.push_str(&format!("unset {name}\n"));
            }
        } else {
            body.push_str("unset CLAUDE_CONFIG_DIR CLAUDE_SECURESTORAGE_CONFIG_DIR\n");
        }
        if let Some(p) = profile {
            body.push_str(&format!("export CLAUDE_CONFIG_DIR={}\n", sh_quote(&p.to_string_lossy())));
        }
        body.push_str(&format!("exec {}\n", sh_quote(&claude.to_string_lossy())));
        std::fs::write(&script, body).ctx(|| "could not write the launch script".into())?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700));
        }
        if cfg!(target_os = "macos") {
            std::process::Command::new("open")
                .args(["-a", "Terminal"])
                .arg(&script)
                .spawn()
                .ctx(|| "could not open Terminal".into())?;
            return Ok(());
        }
        let script_s = script.to_string_lossy().into_owned();
        let candidates: [(&str, Vec<&str>); 7] = [
            ("x-terminal-emulator", vec!["-e", &script_s]),
            ("gnome-terminal", vec!["--", &script_s]),
            ("konsole", vec!["-e", &script_s]),
            ("xfce4-terminal", vec!["-e", &script_s]),
            ("kitty", vec![&script_s]),
            ("alacritty", vec!["-e", &script_s]),
            ("xterm", vec!["-e", &script_s]),
        ];
        for (program, args) in candidates {
            if std::process::Command::new(program).args(&args).spawn().is_ok() {
                return Ok(());
            }
        }
        Err(msg("No terminal program was found to open."))
    }
}

#[cfg(windows)]
fn set_env(cmd: &mut std::process::Command, profile: Option<&Path>) {
    if let Some(p) = profile {
        for name in dropped_env() {
            cmd.env_remove(name);
        }
        cmd.env("CLAUDE_CONFIG_DIR", p);
    } else {
        cmd.env_remove("CLAUDE_CONFIG_DIR");
        cmd.env_remove("CLAUDE_SECURESTORAGE_CONFIG_DIR");
    }
}
