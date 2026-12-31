//! What the tray menu says, and how one menu becomes the next.
//!
//! The app changes its menu in place. On macOS a menu that is replaced closes
//! while the person is reading it, because `muda` 0.22.2 ends the tracking of a
//! menu it drops; one whose lines change stays open (both seen with a menu held
//! open).

use crate::{agents::Agent, oauth::Window, Snapshot, Status};

/// One line of the menu. The app gets `id` when the person clicks it.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Item { id: String, text: String, enabled: bool },
    Check { id: String, text: String, on: bool },
    Separator,
}

impl Line {
    fn item(id: impl Into<String>, text: impl Into<String>, enabled: bool) -> Self {
        Line::Item { id: id.into(), text: text.into(), enabled }
    }

    /// Whether the line that shows `self` can be made to show `other`. Its id
    /// is for good.
    fn becomes(&self, other: &Line) -> bool {
        match (self, other) {
            (Line::Item { id: a, .. }, Line::Item { id: b, .. }) | (Line::Check { id: a, .. }, Line::Check { id: b, .. }) => a == b,
            (Line::Separator, Line::Separator) => true,
            _ => false,
        }
    }
}

/// The whole menu.
pub fn lines(snap: &Snapshot, agents: &[Agent]) -> Vec<Line> {
    let mut lines = Vec::new();
    for a in &snap.accounts {
        let mark = if a.active { "●  " } else { "     " };
        let name = a.alias.as_ref().map(|al| format!("{} ({al})", a.email)).unwrap_or_else(|| a.email.clone());
        let detail = match a.status {
            Status::Dead => "sign in again".to_string(),
            Status::NoLogin => "no saved sign-in".to_string(),
            _ if a.disabled => format!("paused · 5h {}", pct(a.five_hour.as_ref())),
            _ => format!("5h {} · 7d {}", pct(a.five_hour.as_ref()), pct(a.seven_day.as_ref())),
        };
        lines.push(Line::item(format!("switch:{}", a.number), format!("{mark}{name}    {detail}"), a.switchable));
    }
    if snap.accounts.is_empty() {
        lines.push(Line::item("none", "No accounts saved yet", false));
    }
    lines.push(Line::Separator);
    let about_agents = agent_lines(agents);
    if !about_agents.is_empty() {
        lines.extend(about_agents);
        lines.push(Line::Separator);
    }
    lines.push(Line::item("best", "Switch to most quota left", snap.accounts.len() > 1));
    lines.push(Line::Check { id: "auto".into(), text: "Auto-switch".into(), on: snap.settings.auto_enabled });
    lines.push(Line::item("open", "Open claude-swap…", true));
    lines.push(Line::Separator);
    lines.push(Line::item("quit", "Quit claude-swap", true));
    lines
}

/// The most agents listed under one heading.
pub const AGENTS_MAX: usize = 8;

/// The lines for the agents that need the person and those at work. The id of
/// an agent is `agent:` and its `<pid>-<sessionId>`, the same key as `agentKey`
/// in the window's app.js; `agent:` alone stands for the whole list. An agent
/// without a session id can't be clicked, as in the window.
pub fn agent_lines(agents: &[Agent]) -> Vec<Line> {
    let mut lines = Vec::new();
    for (status, heading) in [("waiting", "Needs you"), ("busy", "Working")] {
        let these: Vec<_> = agents.iter().filter(|a| a.status.as_deref() == Some(status)).collect();
        if these.is_empty() {
            continue;
        }
        lines.push(Line::item(format!("heading:{status}"), format!("{heading} ({})", these.len()), false));
        for a in these.iter().take(AGENTS_MAX) {
            let mut name = a.name.as_deref().unwrap_or("Unnamed session").split_whitespace().collect::<Vec<_>>().join(" ");
            if name.chars().count() > 40 {
                name = name.chars().take(39).collect::<String>() + "…";
            }
            let folder = a.folder.rsplit(['/', '\\']).find(|p| !p.is_empty()).unwrap_or_default();
            // A single `&` would mark a shortcut key.
            let text = format!("     {name}    {folder}").replace('&', "&&");
            let id = format!("agent:{}-{}", a.pid, a.session_id.as_deref().unwrap_or_default());
            lines.push(Line::item(id, text.trim_end(), a.session_id.is_some()));
        }
        if these.len() > AGENTS_MAX {
            lines.push(Line::item("agent:", format!("     {} more…", these.len() - AGENTS_MAX), true));
        }
    }
    lines
}

/// One change to a menu. The numbers are positions in the menu at that moment.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Remove(usize),
    Insert(usize, Line),
    /// Make the line that is there show this one, which has the same id.
    Set(usize, Line),
}

/// What to do, in this order, to a menu that shows `old` so that it shows
/// `new`. Lines before and after the stretch that differs stay in place.
pub fn changes(old: &[Line], new: &[Line]) -> Vec<Change> {
    let start = old.iter().zip(new).take_while(|(a, b)| a.becomes(b)).count();
    let most = old.len().min(new.len()) - start;
    let end = old.iter().rev().zip(new.iter().rev()).take(most).take_while(|(a, b)| a.becomes(b)).count();
    let (old_end, new_end) = (old.len() - end, new.len() - end);

    let mut changes: Vec<_> = (start..old_end).map(|_| Change::Remove(start)).collect();
    changes.extend((start..new_end).map(|i| Change::Insert(i, new[i].clone())));
    let stayed = (0..start).map(|i| (i, i)).chain((0..end).map(|i| (old_end + i, new_end + i)));
    for (was, is) in stayed {
        // A click ticks a check by itself, so what it showed doesn't tell.
        if old[was] != new[is] || matches!(new[is], Line::Check { .. }) {
            changes.push(Change::Set(is, new[is].clone()));
        }
    }
    changes
}

/// What the icon says when the pointer rests on it.
pub fn tip(snap: &Snapshot) -> String {
    match snap.accounts.iter().find(|a| a.active) {
        Some(a) => format!("claude-swap: {} · 5h {}", a.email, pct(a.five_hour.as_ref())),
        None => "claude-swap".to_string(),
    }
}

/// The text beside the icon, where the system shows one.
pub fn title(snap: &Snapshot) -> Option<String> {
    snap.accounts.iter().find(|a| a.active).map(|a| pct(a.five_hour.as_ref()))
}

fn pct(w: Option<&Window>) -> String {
    w.and_then(|w| w.utilization).map(|u| format!("{u:.0}%")).unwrap_or_else(|| "–".into())
}
