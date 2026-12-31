//! The Claude Code sessions running on this computer, and what each is doing.
//!
//! `claude agents --json` lists them (read and measured with Claude Code
//! 2.1.358 on macOS, about 0.06 s a call). Each entry has a `pid`, `cwd`,
//! `kind`, `startedAt`, `sessionId` and usually a `name` and a `status`:
//! `busy`, `idle`, or `waiting` with a `waitingFor` such as `permission
//! prompt`. A session can be listed without a `status`, so it is optional
//! here, and a value not named above is passed on as it is.
//!
//! The command sees only the config folder it runs with, so it is asked once
//! for the main login and once for each profile that `session` made. That also
//! tells which account a profile's session belongs to; the main login's follow
//! the active account.
//!
//! A background session also has a short `id`, which `claude stop` takes. That
//! command is for background sessions only, so any other one is stopped by
//! ending its process. On macOS a terminal session asked to terminate exits
//! within a second, leaves the list and keeps its transcript (measured with
//! 2.1.358).
//!
//! What a session is about comes from its transcript,
//! `<config folder>/projects/<folder>/<sessionId>.jsonl`, one JSON entry per
//! line (read in files of Claude Code 2.1.354 and 2.1.358). That format is
//! Claude Code's own, so every part of `Details` is optional. A prompt the
//! person sent is a `user` entry whose `origin.kind` is `human`; `isSidechain`
//! marks a subagent's entries. A step is described by the tool's own
//! description or file name, never by the command, which may hold a secret.
//!
//! Subagents are in the folder `<sessionId>/subagents` beside the transcript:
//! `agent-<id>.meta.json` with a `description`, an `agentType` and, once it is
//! done, `finished: true`, next to the subagent's own `agent-<id>.jsonl`. One
//! that was cut off never gets `finished`, so an unfinished one counts as
//! working only if it wrote something since the session's process started.

use crate::{
    core::Core,
    error::{msg, IoContext, Result},
    signin::{command_for, find_claude},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    pid: u32,
    id: Option<String>,
    session_id: Option<String>,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    kind: String,
    started_at: Option<i64>,
    name: Option<String>,
    status: Option<String>,
    waiting_for: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub pid: u32,
    /// What `claude stop` calls a background session.
    pub id: Option<String>,
    pub session_id: Option<String>,
    pub name: Option<String>,
    pub folder: String,
    pub kind: String,
    pub started_at: Option<i64>,
    pub status: Option<String>,
    pub waiting_for: Option<String>,
    /// The account whose own profile it runs in. `None` for the main login.
    pub profile: Option<String>,
}

/// Every running session, those that wait for the person first.
pub fn list(core: &Core) -> Result<Vec<Agent>> {
    let claude = find_claude(&core.paths.home)
        .ok_or_else(|| msg("Claude Code wasn't found. Install it and try again."))?;
    list_with(&core.store.root, |profile| ask(&claude, profile))
}

/// `list`, with the call to Claude Code behind `ask` so tests don't run it.
/// `ask` gets the profile folder, or `None` for the main login.
pub fn list_with(root: &Path, ask: impl Fn(Option<&Path>) -> Result<String>) -> Result<Vec<Agent>> {
    let mut agents = parse(&ask(None)?, None)?;
    for (dir, email) in profiles(root) {
        agents.extend(parse(&ask(Some(&dir))?, Some(&email))?);
    }
    let mut seen = HashSet::new();
    agents.retain(|a| seen.insert(a.pid));
    let rank = |a: &Agent| match a.status.as_deref() {
        Some("waiting") => 0,
        Some("idle") => 2,
        _ => 1,
    };
    agents.sort_by_key(|a| (rank(a), std::cmp::Reverse(a.started_at), a.pid));
    Ok(agents)
}

/// The profile folders `session::profile_dir` names `<n>-<email>`.
fn profiles(root: &Path) -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(root.join("desktop-sessions")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (n, email) = name.split_once('-')?;
            n.parse::<u32>().ok()?;
            Some((e.path(), email.to_string()))
        })
        .collect()
}

fn ask(claude: &Path, profile: Option<&Path>) -> Result<String> {
    let mut cmd = command_for(claude);
    cmd.args(["agents", "--json"]).stdin(Stdio::null());
    if let Some(dir) = profile {
        cmd.env("CLAUDE_CONFIG_DIR", dir);
    }
    let out = cmd.output().ctx(|| "could not ask Claude Code for its agents".into())?;
    if !out.status.success() {
        return Err(too_old());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn too_old() -> crate::Error {
    msg("Claude Code didn't list its agents. Update Claude Code and try again.")
}

fn parse(text: &str, profile: Option<&str>) -> Result<Vec<Agent>> {
    let listed: Vec<Listed> = serde_json::from_str(text.trim()).map_err(|_| too_old())?;
    Ok(listed
        .into_iter()
        .map(|l| Agent {
            pid: l.pid,
            id: l.id,
            session_id: l.session_id,
            name: l.name.filter(|n| !n.trim().is_empty()),
            folder: l.cwd,
            kind: l.kind,
            started_at: l.started_at,
            status: l.status,
            waiting_for: l.waiting_for,
            profile: profile.map(str::to_string),
        })
        .collect())
}

/// Stop session `session_id`, seen running as `pid`. Its conversation is kept.
pub fn stop(core: &Core, pid: u32, session_id: &str) -> Result<()> {
    // Look again: since the window drew it, the session may have ended and its
    // process id gone to another program.
    let agent = still_running(list(core)?, pid, session_id)?;
    match agent.id.as_deref().filter(|_| agent.kind == "background") {
        Some(id) => {
            let claude = find_claude(&core.paths.home)
                .ok_or_else(|| msg("Claude Code wasn't found. Install it and try again."))?;
            let mut cmd = command_for(&claude);
            cmd.args(["stop", id]).stdin(Stdio::null());
            if let Some(email) = &agent.profile {
                let dir = profiles(&core.store.root).into_iter().find(|(_, e)| e == email);
                cmd.env("CLAUDE_CONFIG_DIR", dir.ok_or_else(ended)?.0);
            }
            let out = cmd.output().ctx(|| "could not ask Claude Code to stop it".into())?;
            if !out.status.success() {
                return Err(msg("Claude Code couldn't stop this agent."));
            }
        }
        None => end_process(pid)?,
    }
    core.log(format!("Stopped the agent {}", agent.name.as_deref().unwrap_or("without a name")), "You");
    Ok(())
}

pub fn still_running(agents: Vec<Agent>, pid: u32, session_id: &str) -> Result<Agent> {
    agents
        .into_iter()
        .find(|a| a.pid == pid && a.session_id.as_deref() == Some(session_id))
        .ok_or_else(ended)
}

fn ended() -> crate::Error {
    msg("This agent has already ended.")
}

/// Ask a process to exit and wait until it has. Windows has no such request
/// for a console program, so there it is ended outright.
pub fn end_process(pid: u32) -> Result<()> {
    let pid = pid.to_string();
    let run = |program: &str, args: &[&str]| {
        let mut cmd = Command::new(program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.status().map(|s| s.success()).ctx(|| "could not stop the agent".into())
    };
    if cfg!(windows) {
        return if run("taskkill", &["/PID", &pid, "/F"])? { Ok(()) } else { Err(msg("The agent couldn't be stopped.")) };
    }
    if !run("kill", &["-TERM", &pid])? {
        return Err(msg("The agent couldn't be stopped."));
    }
    let asked = Instant::now();
    while run("kill", &["-0", &pid])? {
        if asked.elapsed() > Duration::from_secs(8) {
            return Err(msg("The agent was asked to stop but is still running."));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    pub first_prompt: Option<String>,
    /// The newest prompt, when there is more than one.
    pub last_prompt: Option<String>,
    pub prompts: usize,
    pub last_reply: Option<String>,
    pub last_step: Option<String>,
    pub branch: Option<String>,
    pub model: Option<String>,
    /// Working ones first, then the newest.
    pub subagents: Vec<Subagent>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Subagent {
    pub about: String,
    pub kind: Option<String>,
    pub finished: bool,
}

/// What session `id`, whose process started at `since`, is about. `None` when
/// it has no transcript yet.
pub fn details(core: &Core, id: &str, since: Option<i64>) -> Result<Option<Details>> {
    let mut homes = vec![core.paths.config_home()];
    homes.extend(profiles(&core.store.root).into_iter().map(|(dir, _)| dir));
    details_in(&homes, id, since)
}

/// `details`, looking in the given config folders.
pub fn details_in(homes: &[PathBuf], id: &str, since: Option<i64>) -> Result<Option<Details>> {
    // The id becomes a file name, so nothing that could leave the folder.
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(msg("That isn't a session."));
    }
    let file = format!("{id}.jsonl");
    let found = homes
        .iter()
        .filter_map(|h| std::fs::read_dir(h.join("projects")).ok())
        .flat_map(|entries| entries.flatten())
        .map(|e| e.path().join(&file))
        .find(|p| p.is_file());
    let Some(path) = found else { return Ok(None) };
    let transcript = std::fs::File::open(&path).ctx(|| "could not read the session".into())?;
    let mut d = Details::default();
    for line in BufReader::new(transcript).split(b'\n') {
        let line = line.ctx(|| "could not read the session".into())?;
        // The last line may still be being written; it counts next time.
        if let Ok(entry) = serde_json::from_slice::<Value>(&line) {
            d.read(&entry);
        }
    }
    d.subagents = subagents(&path.with_extension("").join("subagents"), since.unwrap_or(0));
    Ok(Some(d))
}

fn subagents(dir: &Path, since: i64) -> Vec<Subagent> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<(i64, Subagent)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let stem = path.file_name()?.to_str()?.strip_suffix(".meta.json")?.to_string();
            let meta: Value = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
            let wrote = modified_ms(&dir.join(format!("{stem}.jsonl"))).or_else(|| modified_ms(&path))?;
            let finished = meta["finished"] == true;
            if !finished && wrote < since {
                return None;
            }
            let kind = meta["agentType"].as_str().map(str::to_string);
            let about = meta["description"].as_str().map(str::trim).filter(|d| !d.is_empty());
            let about = clip(about.or(kind.as_deref()).unwrap_or("Subagent"), 160);
            Some((wrote, Subagent { about, kind, finished }))
        })
        .collect();
    found.sort_by_key(|(wrote, s)| (s.finished, std::cmp::Reverse(*wrote)));
    found.into_iter().map(|(_, s)| s).collect()
}

fn modified_ms(path: &Path) -> Option<i64> {
    let at = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64)
}

impl Details {
    fn read(&mut self, entry: &Value) {
        if entry["isSidechain"] == true {
            return;
        }
        let content = &entry["message"]["content"];
        match entry["type"].as_str() {
            Some("user") if entry["origin"]["kind"] == "human" => {
                let Some(text) = text_of(content) else { return };
                self.prompts += 1;
                if self.first_prompt.is_none() {
                    self.first_prompt = Some(text);
                } else {
                    self.last_prompt = Some(text);
                }
            }
            Some("assistant") => {
                if let Some(text) = text_of(content) {
                    self.last_reply = Some(text);
                }
                let tools = content.as_array().into_iter().flatten().filter(|b| b["type"] == "tool_use");
                if let Some(step) = tools.last().and_then(step_of) {
                    self.last_step = Some(step);
                }
                if let Some(model) = entry["message"]["model"].as_str().filter(|m| !m.starts_with('<')) {
                    self.model = Some(model.to_string());
                }
            }
            _ => return,
        }
        if let Some(branch) = entry["gitBranch"].as_str().filter(|b| !b.is_empty()) {
            self.branch = Some(branch.to_string());
        }
    }
}

/// The text of a message, without the context an editor adds, cut to a length
/// that fits a row.
fn text_of(content: &Value) -> Option<String> {
    let text = match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .filter(|t| !t.starts_with("<ide_") && !t.starts_with("<system-reminder>"))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    let text = without_paste_tags(&text);
    let text = text.trim();
    (!text.is_empty()).then(|| clip(text, 600))
}

/// Claude Code wraps what a person pasted in `<pasted_content …>` tags: keep
/// the text, drop the tags.
fn without_paste_tags(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = ["<pasted_content", "</pasted_content"].iter().filter_map(|t| rest.find(t)).min() {
        let Some(end) = rest[at..].find('>') else { break };
        out.push_str(&rest[..at]);
        rest = &rest[at + end + 1..];
    }
    out + rest
}

fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_string(),
    }
}

fn step_of(tool: &Value) -> Option<String> {
    let name = tool["name"].as_str()?;
    let name = name.rsplit("__").next().unwrap_or(name);
    let input = &tool["input"];
    let about = input["description"].as_str().map(str::to_string).or_else(|| {
        let path = input["file_path"].as_str()?;
        path.rsplit(['/', '\\']).next().map(str::to_string)
    });
    Some(match about {
        Some(about) => format!("{name}: {}", clip(about.trim(), 160)),
        None => name.to_string(),
    })
}
