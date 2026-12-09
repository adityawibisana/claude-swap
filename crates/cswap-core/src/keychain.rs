//! macOS Keychain access through `/usr/bin/security`, as the Python tool and
//! Claude Code itself do. The secret is passed hex-encoded on the standard
//! input of `security -i`, so it never appears in a process listing; only a
//! value too long for its 4096-byte line buffer falls back to the argument
//! list. Exit code 44 means "no such item".
//!
//! Every call is bounded by a timeout, so a locked Keychain waiting for an
//! unlock that never comes cannot hang the app.

use crate::error::{msg, Result};
use std::{
    io::Write,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

const SECURITY: &str = "/usr/bin/security";
const TIMEOUT: Duration = Duration::from_secs(5);
const STDIN_LINE_LIMIT: usize = 4096 - 64;
const NOT_FOUND: i32 = 44;

/// The account name Claude Code gives its Keychain item: `$USER`, else a fixed fallback.
pub fn account_name() -> String {
    std::env::var("USER")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "claude-code-user".to_string())
}

fn run(args: &[&str], stdin: Option<&str>) -> Result<Output> {
    let mut child = Command::new(SECURITY)
        .args(args)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| msg(format!("could not run the security tool: {e}")))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
    }
    let start = Instant::now();
    loop {
        if child.try_wait().map_err(|e| msg(e.to_string()))?.is_some() {
            return child.wait_with_output().map_err(|e| msg(e.to_string()));
        }
        if start.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(msg("The Keychain did not answer in time. Is it locked?"));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn get(service: &str, account: &str) -> Result<Option<String>> {
    let out = run(&["find-generic-password", "-a", account, "-w", "-s", service], None)?;
    match out.status.code() {
        Some(0) => {
            let text = String::from_utf8_lossy(&out.stdout);
            Ok(Some(text.strip_suffix('\n').unwrap_or(&text).to_string()))
        }
        Some(NOT_FOUND) => Ok(None),
        code => Err(msg(format!("Reading the Keychain failed (exit {code:?})."))),
    }
}

pub fn set(service: &str, account: &str, secret: &str) -> Result<()> {
    let hex_value = hex::encode(secret.as_bytes());
    let line = format!(
        "add-generic-password -U -a {} -s {} -X {}\n",
        quote(account),
        quote(service),
        hex_value
    );
    let out = if line.len() <= STDIN_LINE_LIMIT {
        run(&["-i"], Some(&line))?
    } else {
        run(
            &["add-generic-password", "-U", "-a", account, "-s", service, "-X", &hex_value],
            None,
        )?
    };
    if out.status.success() {
        Ok(())
    } else {
        Err(msg(format!("Writing to the Keychain failed (exit {:?}).", out.status.code())))
    }
}

pub fn delete(service: &str, account: &str) -> Result<()> {
    let out = run(&["delete-generic-password", "-a", account, "-s", service], None)?;
    match out.status.code() {
        Some(0) | Some(NOT_FOUND) => Ok(()),
        code => Err(msg(format!("Deleting from the Keychain failed (exit {code:?})."))),
    }
}
