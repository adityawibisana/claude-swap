//! Listing running sessions, with canned `claude agents --json` output.

use cswap_core::{
    agents::{delivered, details_in, end_process, list_with, still_running},
    error::msg,
};
use std::fs;

const MAIN: &str = r#"[
  {"pid": 1, "cwd": "/w/a", "kind": "interactive", "startedAt": 100, "sessionId": "s1", "name": "Old idle", "status": "idle"},
  {"pid": 2, "cwd": "/w/b", "kind": "interactive", "startedAt": 200, "sessionId": "s2", "name": "Busy", "status": "busy"},
  {"pid": 3, "cwd": "/w/c", "kind": "interactive", "startedAt": 50, "sessionId": "s3", "name": "Asks", "status": "waiting", "waitingFor": "permission prompt"}
]"#;

#[test]
fn waiting_comes_first_and_idle_last() {
    let tmp = tempfile::tempdir().unwrap();
    let agents = list_with(tmp.path(), |_| Ok(MAIN.into())).unwrap();
    assert_eq!(agents.iter().map(|a| a.pid).collect::<Vec<_>>(), [3, 2, 1]);
    assert_eq!(agents[0].waiting_for.as_deref(), Some("permission prompt"));
    assert_eq!(agents[0].folder, "/w/c");
    assert!(agents.iter().all(|a| a.profile.is_none()));
}

#[test]
fn a_profiles_sessions_carry_its_account() {
    let tmp = tempfile::tempdir().unwrap();
    let sessions = tmp.path().join("desktop-sessions");
    fs::create_dir_all(sessions.join("2-some-one@example.com")).unwrap();
    fs::create_dir_all(sessions.join("not a profile")).unwrap();
    let agents = list_with(tmp.path(), |profile| {
        Ok(match profile {
            None => MAIN.into(),
            Some(dir) => {
                assert!(dir.ends_with("2-some-one@example.com"));
                r#"[{"pid": 9, "cwd": "/w/d", "kind": "interactive", "startedAt": 300, "status": "busy"}]"#.into()
            }
        })
    })
    .unwrap();
    assert_eq!(agents.len(), 4);
    let own = agents.iter().find(|a| a.pid == 9).unwrap();
    assert_eq!(own.profile.as_deref(), Some("some-one@example.com"));
}

#[test]
fn missing_and_unknown_fields_are_kept_as_they_are() {
    let tmp = tempfile::tempdir().unwrap();
    let text = r#"[{"pid": 1, "kind": "background", "status": "napping", "extra": {"x": 1}}, {"pid": 2, "name": " "}]"#;
    let agents = list_with(tmp.path(), |_| Ok(text.into())).unwrap();
    assert_eq!(agents[0].status.as_deref(), Some("napping"));
    assert_eq!(agents[0].kind, "background");
    assert_eq!((agents[1].status.as_deref(), agents[1].name.as_deref()), (None, None));
}

#[test]
fn output_that_is_no_list_is_an_error_and_none_running_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(list_with(tmp.path(), |_| Ok("Usage: claude [options]".into())).is_err());
    assert!(list_with(tmp.path(), |_| Err(msg("no"))).is_err());
    assert_eq!(list_with(tmp.path(), |_| Ok("[]\n".into())).unwrap(), []);
}

#[test]
fn details_tell_what_a_session_is_about() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("projects").join("-w-a");
    fs::create_dir_all(&dir).unwrap();
    let long = "é".repeat(700);
    let lines = [
        r#"{"type":"user","origin":{"kind":"human"},"gitBranch":"main","message":{"content":[{"type":"text","text":"<ide_opened_file>x</ide_opened_file>"},{"type":"text","text":"Fix <pasted_content id=\"1\">the login</pasted_content id=\"1\">"}]}}"#.to_string(),
        r#"{"type":"assistant","gitBranch":"fix","message":{"model":"claude-x","content":[{"type":"text","text":"Looking."},{"type":"tool_use","name":"Bash","input":{"command":"curl -H secret","description":"Fetch the page"}}]}}"#.into(),
        r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#.into(),
        r#"{"type":"user","origin":{"kind":"task-notification"},"message":{"content":"not the person"}}"#.into(),
        r#"{"type":"assistant","isSidechain":true,"message":{"model":"helper","content":[{"type":"text","text":"subagent"}]}}"#.into(),
        r#"{"type":"assistant","message":{"model":"<synthetic>","content":[{"type":"tool_use","name":"Edit","input":{"file_path":"/w/a/login.rs"}}]}}"#.into(),
        format!(r#"{{"type":"user","origin":{{"kind":"human"}},"message":{{"content":"{long}"}}}}"#),
        r#"{"type":"assistant","mess"#.into(),
    ];
    fs::write(dir.join("s-1.jsonl"), lines.join("\n")).unwrap();
    let homes = [tmp.path().join("missing"), tmp.path().to_path_buf()];

    let d = details_in(&homes, "s-1", None).unwrap().unwrap();
    assert_eq!(d.first_prompt.as_deref(), Some("Fix the login"));
    assert_eq!(d.last_prompt.unwrap().chars().count(), 601);
    assert_eq!(d.prompts, 2);
    assert_eq!(d.last_reply.as_deref(), Some("Looking."));
    assert_eq!(d.last_step.as_deref(), Some("Edit: login.rs"));
    assert_eq!((d.branch.as_deref(), d.model.as_deref()), (Some("fix"), Some("claude-x")));

    assert_eq!(details_in(&homes, "s-2", None).unwrap(), None);
    assert!(details_in(&homes, "../s-1", None).is_err());
}

#[test]
fn a_step_never_shows_the_command() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("projects").join("p");
    fs::create_dir_all(&dir).unwrap();
    let line = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"curl -H secret"}}]}}"#;
    fs::write(dir.join("s.jsonl"), line).unwrap();
    let d = details_in(&[tmp.path().to_path_buf()], "s", None).unwrap().unwrap();
    assert_eq!(d.last_step.as_deref(), Some("Bash"));
}

#[test]
fn subagents_are_listed_working_first_without_the_cut_off_ones() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("projects").join("p");
    let dir = project.join("s").join("subagents");
    fs::create_dir_all(&dir).unwrap();
    fs::write(project.join("s.jsonl"), "").unwrap();
    let add = |id: &str, meta: &str, wrote_secs: i64| {
        fs::write(dir.join(format!("agent-{id}.meta.json")), meta).unwrap();
        let log = dir.join(format!("agent-{id}.jsonl"));
        fs::write(&log, "").unwrap();
        filetime::set_file_mtime(&log, filetime::FileTime::from_unix_time(wrote_secs, 0)).unwrap();
    };
    add("a", r#"{"agentType":"Explore","description":"Old and done","finished":true}"#, 100);
    add("b", r#"{"agentType":"Explore","description":"Cut off"}"#, 100);
    add("c", r#"{"agentType":"web-fetch","description":"Newer and done","finished":true}"#, 300);
    add("d", r#"{"agentType":"fork"}"#, 250);
    let d = details_in(&[tmp.path().to_path_buf()], "s", Some(200_000)).unwrap().unwrap();
    let seen: Vec<_> = d.subagents.iter().map(|s| (s.about.as_str(), s.finished)).collect();
    assert_eq!(seen, [("fork", false), ("Newer and done", true), ("Old and done", true)]);
    assert_eq!(d.subagents[1].kind.as_deref(), Some("web-fetch"));
}

#[test]
fn only_the_session_that_was_shown_is_stopped() {
    let tmp = tempfile::tempdir().unwrap();
    let running = || list_with(tmp.path(), |_| Ok(MAIN.into())).unwrap();
    assert_eq!(still_running(running(), 2, "s2").unwrap().name.as_deref(), Some("Busy"));
    assert!(still_running(running(), 2, "s1").is_err());
    assert!(still_running(running(), 7, "s2").is_err());
}

#[test]
fn ending_a_process_waits_until_it_is_gone() {
    let mut child = if cfg!(windows) {
        std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn()
    } else {
        std::process::Command::new("sleep").arg("60").spawn()
    }
    .unwrap();
    let pid = child.id();
    let reaped = std::thread::spawn(move || child.wait().unwrap());
    end_process(pid).unwrap();
    assert!(!reaped.join().unwrap().success());
}

#[test]
fn a_message_counts_as_sent_only_when_it_was_accepted() {
    let call = |text: &str| {
        serde_json::json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "name": "SendMessage", "input": {"to": "uds:/s", "message": text}}]}})
        .to_string()
    };
    let answer = |text: &str| {
        serde_json::json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "content": [{"type": "text", "text": text}]}]}})
        .to_string()
    };
    let ok = answer(r#"{"success":true,"message":"in that session's inbox"}"#);
    assert!(delivered(&format!("{}\n{ok}", call("Hi \"you\"\nthere")), "Hi \"you\"\nthere").unwrap());
    assert!(!delivered(&format!("{}\n{ok}", call("Hello")), "Hi").unwrap());
    assert!(delivered(&format!("{}\n{}", call("Hi"), answer(r#"{"success":false}"#)), "Hi").is_err());
    assert!(delivered(&call("Hi"), "Hi").is_err());
    assert!(delivered("not signed in", "Hi").is_err());
}

#[test]
fn a_message_from_another_session_shows_as_the_latest_request() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("projects").join("p");
    fs::create_dir_all(&dir).unwrap();
    let lines = [
        serde_json::json!({"type": "user", "origin": {"kind": "human"}, "message": {"content": "Start"}}).to_string(),
        serde_json::json!({"type": "user", "origin": {"kind": "peer"}, "message": {"content":
            "Another Claude session sent a message:\n<cross-session-message from=\"uds:/s\">\nNow the tests\n\n(Sent from claude-swap. Answer here in this session: the sender can't receive a reply.)\n</cross-session-message>\n\nThis came from another Claude session."}})
        .to_string(),
    ];
    fs::write(dir.join("s.jsonl"), lines.join("\n")).unwrap();
    let d = details_in(&[tmp.path().to_path_buf()], "s", None).unwrap().unwrap();
    assert_eq!((d.first_prompt.as_deref(), d.last_prompt.as_deref()), (Some("Start"), Some("Now the tests")));
}
