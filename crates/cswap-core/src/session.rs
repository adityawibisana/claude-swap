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
//!
//! A VS Code window works the same way: the Claude Code extension reads
//! `CLAUDE_CONFIG_DIR` from its extension host's environment (read in
//! extension 2.1.337), and VS Code gives a window opened by its `code`
//! command that command's environment (read in VS Code b26542a094,
//! `userEnv` in `mainImpl.js` and `preload.js`). A VS Code that the command
//! starts keeps that environment for every later window, so a profile's
//! windows run in an instance of their own, on a `--user-data-dir` of the
//! profile's own. Extensions stay shared; settings and keybindings are copied
//! once.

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
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub fn profile_dir(core: &Core, n: u32, email: &str) -> PathBuf {
    core.store.root.join("desktop-sessions").join(format!("{n}-{email}"))
}

/// The `--user-data-dir` of a profile's VS Code: inside the profile, except on
/// macOS. There VS Code listens on a socket in that folder and exits with
/// `listen EINVAL` when the socket's path is longer than 103 characters
/// (measured with VS Code 1.149.0), which a profile named after an email
/// easily reaches. So macOS uses a short name derived from the profile's.
fn vscode_data_dir(root: &Path, profile: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        let name = profile.file_name().unwrap_or_default().to_string_lossy();
        let digest = hex::encode(Sha256::digest(name.as_bytes()));
        root.join("desktop-vscode").join(&digest[..8])
    } else {
        profile.join("vscode")
    }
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

/// Open a VS Code window on `folder` whose Claude Code extension runs as
/// slot `n`.
pub fn open_vscode(core: &Core, n: u32, folder: Option<PathBuf>) -> Result<String> {
    let snap = core.snapshot(false)?;
    let account = snap
        .accounts
        .iter()
        .find(|a| a.number == n)
        .ok_or_else(|| msg(format!("There is no account {n}.")))?;
    let code = find_code(&core.paths.home)
        .ok_or_else(|| msg("VS Code's `code` command wasn't found. Install VS Code and try again."))?;
    let cwd = folder.filter(|f| f.is_dir()).unwrap_or_else(|| core.paths.home.clone());
    let mut cmd = std::process::Command::new(&code);
    cmd.arg("--new-window");
    if account.active {
        cmd.env_remove("CLAUDE_CONFIG_DIR").env_remove("CLAUDE_SECURESTORAGE_CONFIG_DIR");
    } else {
        let profile = prepare_profile(core, n)?;
        let data = vscode_data_dir(&core.store.root, &profile);
        seed_vscode_user(&vscode_user_dir(&core.paths.home), &data.join("User"));
        for name in dropped_env() {
            cmd.env_remove(name);
        }
        cmd.env("CLAUDE_CONFIG_DIR", &profile).arg("--user-data-dir").arg(&data);
    }
    cmd.arg(&cwd).current_dir(&cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn().ctx(|| "could not start VS Code".into())?;
    let how = if account.active { "as the default login" } else { "in its own profile" };
    core.log(format!("Opened VS Code for {} {how} in {}", account.email, cwd.display()), "You");
    Ok(account.email.clone())
}

/// Find VS Code's `code` command. Desktop apps on macOS start with a short
/// PATH, so the usual install folders are searched too.
fn find_code(home: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "code.cmd" } else { "code" };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if cfg!(windows) {
        dirs.push(home.join("AppData").join("Local").join("Programs").join("Microsoft VS Code").join("bin"));
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            dirs.push(PathBuf::from(pf).join("Microsoft VS Code").join("bin"));
        }
    } else {
        let app = "Visual Studio Code.app/Contents/Resources/app/bin";
        dirs.extend([
            PathBuf::from("/Applications").join(app),
            home.join("Applications").join(app),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/snap/bin"),
        ]);
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// VS Code's own `User` folder, where its settings live.
fn vscode_user_dir(home: &Path) -> PathBuf {
    if cfg!(windows) {
        home.join("AppData").join("Roaming").join("Code").join("User")
    } else if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support").join("Code").join("User")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("Code")
            .join("User")
    }
}

/// Copy the person's VS Code settings and keybindings into a profile's own
/// `User` folder, once: a file already there is the profile's and is kept.
fn seed_vscode_user(from: &Path, to: &Path) {
    if std::fs::create_dir_all(to).is_err() {
        return;
    }
    for name in ["settings.json", "keybindings.json"] {
        let (src, dst) = (from.join(name), to.join(name));
        if src.is_file() && !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn vscode_socket_path_fits_whatever_the_email() {
        let root = Path::new("/Users/a-rather-long-user-name/.claude-swap-backup");
        let dir = |name: &str| vscode_data_dir(root, &root.join("desktop-sessions").join(name));
        let long = dir("12-someone.with.a.long.name@a-long-company-name.example.com");
        assert!(long.join("1.149-main.sock").as_os_str().len() <= 103);
        assert_eq!(long, dir("12-someone.with.a.long.name@a-long-company-name.example.com"));
        assert_ne!(long, dir("13-someone.with.a.long.name@a-long-company-name.example.com"));
    }

    #[test]
    fn seeding_copies_once_and_keeps_the_profiles_own_files() {
        let tmp = tempfile::tempdir().unwrap();
        let (from, to) = (tmp.path().join("main"), tmp.path().join("profile").join("User"));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("settings.json"), "{\"a\":1}").unwrap();
        std::fs::write(from.join("keybindings.json"), "[]").unwrap();

        seed_vscode_user(&from, &to);
        assert_eq!(std::fs::read_to_string(to.join("settings.json")).unwrap(), "{\"a\":1}");
        assert_eq!(std::fs::read_to_string(to.join("keybindings.json")).unwrap(), "[]");

        std::fs::write(to.join("settings.json"), "{\"mine\":true}").unwrap();
        std::fs::write(from.join("settings.json"), "{\"a\":2}").unwrap();
        seed_vscode_user(&from, &to);
        assert_eq!(std::fs::read_to_string(to.join("settings.json")).unwrap(), "{\"mine\":true}");
    }

    #[test]
    fn seeding_without_vscode_settings_leaves_an_empty_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let to = tmp.path().join("User");
        seed_vscode_user(&tmp.path().join("missing"), &to);
        assert!(to.is_dir());
        assert!(std::fs::read_dir(&to).unwrap().next().is_none());
    }
}
