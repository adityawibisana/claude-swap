//! Sign in to another account without touching the one in use.
//!
//! As in the Python tool (`signin.py`, read against Claude Code 2.1.332), the
//! app speaks no OAuth itself. It runs the installed `claude auth login` with
//! `CLAUDE_CONFIG_DIR` pointed at a scratch folder, shows the link Claude Code
//! prints, writes the code the person pastes into Claude Code's standard
//! input, and reads back what Claude Code stored in the scratch folder. Then
//! the folder (and on macOS its Keychain item) is deleted. It never logs out:
//! that would revoke the login it just read.
//!
//! The child's environment drops the variables that would send the login to
//! the live store or skip the sign-in, and sets `BROWSER=true` so Claude Code
//! doesn't open a browser that may already be signed in to another account.

use crate::{
    error::{msg, IoContext, Result},
    keychain,
    lock::FileLock,
    paths::keychain_service_for,
};
use serde_json::Value;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

const DROPPED_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
    "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR",
    "CLAUDE_SECURESTORAGE_CONFIG_DIR",
    "CLAUDE_CODE_OAUTH_REFRESH_TOKEN",
    "CLAUDE_CODE_OAUTH_SCOPES",
    "CLAUDE_CODE_FORCE_WINDOWS_CREDMAN",
];

/// Variables that make Claude Code skip account sign-in or use another store.
pub fn dropped_env() -> &'static [&'static str] {
    DROPPED_ENV
}

/// Find the `claude` program. Desktop apps on macOS start with a short PATH,
/// so the usual install folders are searched too.
pub fn find_claude(home: &Path) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd", "claude"]
    } else {
        &["claude"]
    };
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.extend([
        home.join(".local").join("bin"),
        home.join(".claude").join("local"),
        home.join(".npm-global").join("bin"),
        home.join("AppData").join("Roaming").join("npm"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    dirs.iter()
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

/// A command that runs `program`, through `cmd /C` for a Windows batch file.
pub fn command_for(program: &Path) -> Command {
    let is_batch = program
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = if is_batch {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(program);
        c
    } else {
        Command::new(program)
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else if chars.peek() == Some(&']') {
                // OSC: up to BEL or ESC \
                for d in chars.by_ref() {
                    if d == '\u{7}' || d == '\\' {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// The sign-in link in Claude Code's output.
pub fn find_link(output: &str) -> Option<String> {
    let clean = strip_ansi(output);
    let links: Vec<&str> = clean
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '<' || c == '>')
        .filter(|w| w.starts_with("https://"))
        .collect();
    links
        .iter()
        .find(|l| l.contains("oauth") || l.contains("authorize"))
        .or_else(|| links.first())
        .map(|l| l.trim_end_matches(['.', ',', ')']).to_string())
}

pub struct SignInResult {
    pub credential: String,
    pub account: Value,
}

pub struct SignIn {
    child: Mutex<Child>,
    stdin: Mutex<Option<ChildStdin>>,
    output: Arc<Mutex<String>>,
    scratch: PathBuf,
    _lock: FileLock,
}

fn remove_scratch(scratch: &Path) {
    if cfg!(target_os = "macos") {
        let _ = keychain::delete(&keychain_service_for(&scratch.to_string_lossy()), &keychain::account_name());
    }
    let _ = std::fs::remove_dir_all(scratch);
}

impl SignIn {
    pub fn start(backup_root: &Path, home: &Path) -> Result<Self> {
        let claude = find_claude(home).ok_or_else(|| {
            msg("Claude Code wasn't found. Install it (https://claude.com/claude-code) and try again.")
        })?;
        let lock = FileLock::acquire(&backup_root.join(".signin.lock"), Duration::from_millis(200))
            .map_err(|_| msg("Another sign-in is already running. Finish or cancel it first."))?;
        let scratch = backup_root.join("signin");
        remove_scratch(&scratch);
        std::fs::create_dir_all(&scratch).ctx(|| "could not create the sign-in folder".into())?;

        let mut cmd = command_for(&claude);
        cmd.args(["auth", "login"])
            .current_dir(&scratch)
            .env("CLAUDE_CONFIG_DIR", &scratch)
            .env("ANTHROPIC_CONFIG_DIR", scratch.join("anthropic"))
            .env("BROWSER", "true")
            .env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in DROPPED_ENV {
            cmd.env_remove(name);
        }
        let mut child = cmd.spawn().ctx(|| "could not start Claude Code".into())?;
        let output = Arc::new(Mutex::new(String::new()));
        for pipe in [
            child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
            child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let sink = output.clone();
            thread::spawn(move || {
                let mut pipe = pipe;
                let mut buf = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    sink.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            });
        }
        let stdin = child.stdin.take();
        Ok(Self {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            output,
            scratch,
            _lock: lock,
        })
    }

    pub fn link(&self) -> Option<String> {
        find_link(&self.output.lock().unwrap())
    }

    pub fn send_code(&self, code: &str) -> Result<()> {
        let code = code.trim();
        if code.is_empty() {
            return Err(msg("Paste the code the sign-in page shows."));
        }
        let mut stdin = self.stdin.lock().unwrap();
        let pipe = stdin.as_mut().ok_or_else(|| msg("The sign-in has already finished."))?;
        pipe.write_all(format!("{code}\n").as_bytes())
            .and_then(|_| pipe.flush())
            .ctx(|| "could not pass the code to Claude Code".into())
    }

    /// `Ok(None)` while Claude Code is still running.
    pub fn poll(&self) -> Result<Option<SignInResult>> {
        let status = self.child.lock().unwrap().try_wait().ctx(|| "lost track of Claude Code".into())?;
        let Some(status) = status else { return Ok(None) };
        if !status.success() {
            let tail: String = strip_ansi(&self.output.lock().unwrap())
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .chars()
                .take(200)
                .collect();
            return Err(msg(format!("The sign-in didn't complete. {tail}")));
        }
        self.read_back().map(Some)
    }

    fn read_back(&self) -> Result<SignInResult> {
        let config: Value = std::fs::read_to_string(self.scratch.join(".claude.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let account = config
            .get("oauthAccount")
            .filter(|a| a.get("emailAddress").and_then(Value::as_str).is_some_and(|e| !e.is_empty()))
            .cloned()
            .ok_or_else(|| msg("Claude Code finished without recording an account. Nothing was changed."))?;
        let credential = if cfg!(target_os = "macos") {
            keychain::get(&keychain_service_for(&self.scratch.to_string_lossy()), &keychain::account_name())?
        } else {
            None
        }
        .or_else(|| std::fs::read_to_string(self.scratch.join(".credentials.json")).ok())
        .ok_or_else(|| msg("Claude Code finished but stored no sign-in. Nothing was changed."))?;
        let usable = crate::cred::parse(&credential)
            .is_some_and(|o| o.access_token.is_some() && o.refresh_token.is_some());
        if !usable {
            return Err(msg(
                "That sign-in has no subscription login (a Console sign-in stores an API key instead). Nothing was changed.",
            ));
        }
        Ok(SignInResult { credential, account })
    }
}

impl Drop for SignIn {
    fn drop(&mut self) {
        self.stdin.lock().unwrap().take();
        let mut child = self.child.lock().unwrap();
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
        remove_scratch(&self.scratch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_link_wrapped_in_a_terminal_hyperlink() {
        // Claude Code 2.1.340 prints the link as an OSC 8 hyperlink ended by BEL.
        let url = "https://claude.ai/oauth/authorize?z-abcDEF123_xyz";
        let out = format!("Opening browser to sign in…\nIf the browser didn't open, visit:\n\u{1b}]8;;{url}\u{7}{url}\u{1b}]8;;\u{7}\nPaste code here if prompted > ");
        assert_eq!(find_link(&out).as_deref(), Some(url));
        let out = format!("\u{1b}]8;;{url}\u{1b}\\{url}\u{1b}]8;;\u{1b}\\\n");
        assert_eq!(find_link(&out).as_deref(), Some(url));
    }

    #[test]
    fn finds_the_link_in_noisy_output() {
        let out = "\u{1b}[1mBrowser didn't open?\u{1b}[0m Use the url below to sign in:\n\nhttps://claude.ai/oauth/authorize?code=true&client_id=x&state=y\n\nPaste code here if prompted > ";
        assert_eq!(
            find_link(out).as_deref(),
            Some("https://claude.ai/oauth/authorize?code=true&client_id=x&state=y")
        );
        assert_eq!(find_link("nothing here"), None);
    }
}
