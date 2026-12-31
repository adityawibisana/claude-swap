//! Listing running sessions, with canned `claude agents --json` output.

use cswap_core::{
    agents::{address, background_id, delivered, details_in, end_process, list_with, message, run, still_running, Agent, Known, Listing, KEEP, MESSAGE_MAX},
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
    let agents = list_with(tmp.path(), tmp.path(), |_| Ok(MAIN.into())).unwrap().agents;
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
    let agents = list_with(tmp.path(), tmp.path(), |profile| {
        Ok(match profile {
            None => MAIN.into(),
            Some(dir) => {
                assert!(dir.ends_with("2-some-one@example.com"));
                r#"[{"pid": 9, "cwd": "/w/d", "kind": "interactive", "startedAt": 300, "status": "busy"}]"#.into()
            }
        })
    })
    .unwrap()
    .agents;
    assert_eq!(agents.len(), 4);
    let own = agents.iter().find(|a| a.pid == 9).unwrap();
    assert_eq!(own.profile.as_deref(), Some("some-one@example.com"));
}

#[test]
fn missing_and_unknown_fields_are_kept_as_they_are() {
    let tmp = tempfile::tempdir().unwrap();
    let text = r#"[{"pid": 1, "kind": "background", "status": "napping", "extra": {"x": 1}}, {"pid": 2, "name": " "}]"#;
    let agents = list_with(tmp.path(), tmp.path(), |_| Ok(text.into())).unwrap().agents;
    assert_eq!(agents[0].status.as_deref(), Some("napping"));
    assert_eq!(agents[0].kind, "background");
    assert_eq!((agents[1].status.as_deref(), agents[1].name.as_deref()), (None, None));
}

#[test]
fn output_that_is_no_list_is_an_error_and_none_running_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(list_with(tmp.path(), tmp.path(), |_| Ok("Usage: claude [options]".into())).is_err());
    assert!(list_with(tmp.path(), tmp.path(), |_| Err(msg("no"))).is_err());
    assert_eq!(list_with(tmp.path(), tmp.path(), |_| Ok("[]\n".into())).unwrap().agents, []);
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
    assert_eq!(d.last_step.as_deref(), Some("A shell command"));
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
    let running = || list_with(tmp.path(), tmp.path(), |_| Ok(MAIN.into())).unwrap();
    assert_eq!(still_running(running(), 2, "s2").unwrap().name.as_deref(), Some("Busy"));
    assert!(still_running(running(), 2, "s1").is_err());
    assert!(still_running(running(), 7, "s2").is_err());
}

#[test]
fn ending_a_process_ends_it() {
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

#[cfg(unix)]
#[test]
fn ending_a_process_waits_until_it_is_gone() {
    use std::io::{BufRead, BufReader};
    let mut child = std::process::Command::new("sh")
        .args(["-c", "trap 'sleep 0.6; exit 3' TERM; echo ready; while :; do sleep 0.1; done"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    out.read_line(&mut String::new()).unwrap();
    let pid = child.id();
    let reaped = std::thread::spawn(move || child.wait().unwrap());
    let begun = std::time::Instant::now();
    end_process(pid).unwrap();
    assert!(begun.elapsed().as_millis() >= 600);
    assert_eq!(reaped.join().unwrap().code(), Some(3));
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
    assert!(delivered(&format!("{}\n{ok}", call("Hi \"you\"\nthere")), "uds:/s", "Hi \"you\"\nthere").unwrap());
    assert!(!delivered(&format!("{}\n{ok}", call("Hello")), "uds:/s", "Hi").unwrap());
    assert!(delivered(&format!("{}\n{}", call("Hi"), answer(r#"{"success":false}"#)), "uds:/s", "Hi").is_err());
    let failed = ok.replacen(r#""type":"tool_result""#, r#""is_error":true,"type":"tool_result""#, 1);
    assert_ne!(failed, ok);
    assert!(delivered(&format!("{}\n{failed}", call("Hi")), "uds:/s", "Hi").is_err());
    assert!(delivered(&call("Hi"), "uds:/s", "Hi").is_err());
    assert!(delivered(&format!("{}\n{ok}", call("Hi")), "uds:/other", "Hi").is_err());
    assert!(delivered("not signed in", "uds:/s", "Hi").is_err());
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

#[test]
fn a_profile_that_fails_or_an_odd_entry_hides_nothing_else() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["1-a@example.com", "2-b@example.com", "3-c@example.com"] {
        fs::create_dir_all(tmp.path().join("desktop-sessions").join(name)).unwrap();
    }
    let agents = list_with(tmp.path(), tmp.path(), |profile| match profile {
        None => Ok(r#"[{"pid": 1, "cwd": null, "status": "busy"}, {"cwd": "/w"}, 7]"#.into()),
        Some(dir) if dir.ends_with("1-a@example.com") => Err(msg("broken")),
        Some(dir) if dir.ends_with("2-b@example.com") => Ok("Usage: claude".into()),
        Some(_) => Ok(r#"[{"pid": 3}, {"pid": 1}]"#.into()),
    })
    .unwrap()
    .agents;
    assert_eq!(agents.iter().map(|a| (a.pid, a.profile.as_deref())).collect::<Vec<_>>(), [(1, None), (3, Some("c@example.com"))]);
}

#[test]
fn two_profiles_of_one_email_keep_their_own_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let sessions = tmp.path().join("desktop-sessions");
    for name in ["1-a@example.com", "4-a@example.com"] {
        fs::create_dir_all(sessions.join(name)).unwrap();
    }
    let agents = list_with(tmp.path(), tmp.path(), |profile| {
        Ok(match profile {
            None => "[]",
            Some(dir) if dir.ends_with("1-a@example.com") => r#"[{"pid": 1}]"#,
            Some(_) => r#"[{"pid": 4}]"#,
        }
        .into())
    })
    .unwrap()
    .agents;
    for a in agents {
        assert_eq!(a.home, Some(sessions.join(format!("{}-a@example.com", a.pid))));
    }
}

#[test]
fn the_helper_that_sends_messages_is_not_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let helper = tmp.path().join("agent-messages");
    fs::create_dir_all(&helper).unwrap();
    let text = serde_json::json!([{"pid": 1, "cwd": helper}, {"pid": 2, "cwd": tmp.path()}]).to_string();
    let agents = list_with(tmp.path(), tmp.path(), |_| Ok(text.clone())).unwrap().agents;
    assert_eq!(agents.iter().map(|a| a.pid).collect::<Vec<_>>(), [2]);
}

#[test]
fn a_sessions_own_file_adds_where_it_runs_and_its_address() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("sessions")).unwrap();
    let write = |pid: u32, v: serde_json::Value| fs::write(tmp.path().join("sessions").join(format!("{pid}.json")), v.to_string()).unwrap();
    write(1, serde_json::json!({"sessionId": "s1", "entrypoint": "claude-vscode", "status": "idle", "statusUpdatedAt": 5, "messagingSocketPath": "/s/1.sock"}));
    write(2, serde_json::json!({"sessionId": "someone else", "entrypoint": "cli", "messagingSocketPath": "/s/2.sock"}));
    write(3, serde_json::json!({"sessionId": "s3", "status": "busy", "statusUpdatedAt": 5, "messagingSocketPath": ""}));
    let agents = list_with(tmp.path(), tmp.path(), |_| Ok(MAIN.replace("waiting", "idle"))).unwrap().agents;
    let of = |pid| agents.iter().find(|a| a.pid == pid).unwrap();
    assert_eq!((of(1).entrypoint.as_deref(), of(1).status_since), (Some("claude-vscode"), Some(5)));
    assert_eq!((of(2).entrypoint.as_deref(), of(2).status_since), (None, None));
    assert_eq!(of(3).status_since, None); // its file tells of another status
    assert_eq!(address(tmp.path(), 1, "s1").as_deref(), Some("uds:/s/1.sock"));
    assert_eq!(address(tmp.path(), 2, "s2"), None);
    assert_eq!(address(tmp.path(), 3, "s3"), None);
    assert_eq!(address(tmp.path(), 4, "s4"), None);
}

#[test]
fn claude_stop_is_only_for_background_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let text = r#"[{"pid": 1, "id": "ab", "kind": "background"}, {"pid": 2, "id": "cd", "kind": "interactive"}, {"pid": 3, "kind": "background"}]"#;
    let agents = list_with(tmp.path(), tmp.path(), |_| Ok(text.into())).unwrap().agents;
    assert_eq!(agents.iter().map(background_id).collect::<Vec<_>>(), [Some("ab"), None, None]);
}

#[test]
fn a_message_is_checked_before_it_is_sent() {
    assert!(message(" \n ").is_err());
    assert!(message(&"é".repeat(MESSAGE_MAX + 1)).is_err());
    assert!(message(&"é".repeat(MESSAGE_MAX)).is_ok());
    assert!(message("  Go on ").unwrap().starts_with("Go on\n\n"));
}

#[test]
fn a_command_that_hangs_is_ended() {
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("ping");
        c.args(["-n", "60", "127.0.0.1"]);
        c
    } else {
        let mut c = std::process::Command::new("sleep");
        c.arg("60");
        c
    };
    let begun = std::time::Instant::now();
    assert!(run(&mut cmd, "", std::time::Duration::from_millis(300)).unwrap().is_none());
    assert!(begun.elapsed().as_secs() < 20);
}

#[test]
fn what_a_session_asks_for_is_its_one_step_without_a_result() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("projects").join("p");
    fs::create_dir_all(&dir).unwrap();
    let call = |id: &str, name: &str, about: &str| {
        serde_json::json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": name, "input": {"description": about}}]}}).to_string()
    };
    let result = |id: &str| serde_json::json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id}]}}).to_string();
    let prompt = serde_json::json!({"type": "user", "origin": {"kind": "human"}, "message": {"content": "Go"}}).to_string();
    let asking = |name: &str, lines: &[String]| {
        fs::write(dir.join(format!("{name}.jsonl")), lines.join("\n")).unwrap();
        details_in(&[tmp.path().to_path_buf()], name, None).unwrap().unwrap().asking
    };
    let (a, b) = (call("a", "Bash", "Run the tests"), call("b", "Bash", "Push"));
    assert_eq!(asking("one", &[a.clone(), result("a"), b.clone()]).as_deref(), Some("Push"));
    assert_eq!(asking("two", &[a.clone(), b.clone()]), None);
    assert_eq!(asking("none", &[a.clone(), result("a")]), None);
    assert_eq!(asking("cut", &[a, prompt, b]).as_deref(), Some("Push"));
    assert_eq!(asking("sub", &[call("c", "Agent", "Look around")]), None);
}

fn agent(pid: u32, status: &str, since: i64) -> Agent {
    Agent {
        pid,
        id: None,
        session_id: Some(format!("s{pid}")),
        name: Some(format!("Agent {pid}")),
        folder: "/w/shop".into(),
        kind: "interactive".into(),
        started_at: Some(1),
        status: Some(status.into()),
        waiting_for: None,
        profile: None,
        entrypoint: None,
        status_since: Some(since),
        prompted_at: None,
        home: None,
    }
}

fn found(agents: &[Agent]) -> cswap_core::Result<Listing> {
    Ok(Listing { agents: agents.to_vec(), missed: Vec::new() })
}

#[test]
fn an_agent_finishes_when_it_goes_idle() {
    let now = std::time::Instant::now();
    let finishes = |before: Agent, after: &[Agent]| {
        let mut known = Known::default();
        let look = known.begin();
        assert!(!known.take(look, &found(&[before]), now)); // the first look is no news
        let look = known.begin();
        known.take(look, &found(after), now)
    };
    assert!(finishes(agent(1, "busy", 5), &[agent(1, "idle", 9)]));
    assert!(finishes(agent(1, "waiting", 5), &[agent(1, "idle", 9)]));
    assert!(!finishes(agent(1, "busy", 5), &[agent(1, "waiting", 9)]));
    assert!(!finishes(agent(1, "busy", 5), &[])); // stopped
    assert!(!finishes(agent(1, "busy", 5), &[agent(2, "idle", 9)])); // another one, new
    let cleared = Agent { session_id: Some("new".into()), ..agent(1, "idle", 9) };
    assert!(!finishes(agent(1, "busy", 5), &[cleared])); // a new session in the same process
    let unknown = Agent { status: None, status_since: None, ..agent(1, "", 0) };
    assert!(!finishes(unknown, &[agent(1, "idle", 9)]));
}

#[test]
fn a_turn_between_two_looks_is_told_from_a_menu_by_its_prompt() {
    let now = std::time::Instant::now();
    let idle = |since, prompted| Agent { status_since: since, prompted_at: prompted, ..agent(1, "idle", 0) };
    let finishes = |before: Agent, after: Agent| {
        let mut known = Known::default();
        let look = known.begin();
        known.take(look, &found(&[before]), now);
        let look = known.begin();
        known.take(look, &found(&[after]), now)
    };
    assert!(finishes(idle(Some(5), Some(2)), idle(Some(9), Some(7))));
    assert!(finishes(idle(Some(5), None), idle(Some(9), Some(7)))); // its first turn
    assert!(!finishes(idle(Some(5), Some(2)), idle(Some(9), Some(2)))); // a menu
    assert!(!finishes(idle(Some(5), None), idle(Some(9), None))); // a menu, before any turn
    assert!(!finishes(idle(Some(5), Some(2)), idle(Some(5), Some(7)))); // the turn only starts
    assert!(!finishes(idle(Some(9), Some(7)), idle(Some(9), Some(7)))); // nothing new
    assert!(!finishes(idle(None, None), idle(Some(9), Some(7)))); // its file couldn't be read before
    assert!(!finishes(idle(Some(5), Some(2)), idle(None, Some(7))));
}

#[test]
fn a_message_from_this_app_counts_as_a_prompt() {
    let now = std::time::Instant::now();
    let mut known = Known::default();
    let take = |known: &mut Known, agents: &[Agent]| {
        let look = known.begin();
        known.take(look, &found(agents), now)
    };
    take(&mut known, &[agent(1, "idle", 5)]);
    known.messaged(1, Some(7));
    assert!(!take(&mut known, &[agent(1, "idle", 5)])); // on its way
    assert!(take(&mut known, &[agent(1, "idle", 9)]));
    assert!(!take(&mut known, &[agent(1, "idle", 9)])); // told once
    assert!(!take(&mut known, &[agent(1, "idle", 12)])); // a menu, later
    assert!(take(&mut known, &[Agent { prompted_at: Some(13), ..agent(1, "idle", 13) }])); // typed there since

    known.messaged(1, Some(14));
    known.messaged(1, None); // it wasn't delivered
    assert!(!take(&mut known, &[agent(1, "idle", 16)]));

    known.messaged(1, Some(18));
    take(&mut known, &[]); // it ended, and its process id is used again
    take(&mut known, &[agent(1, "idle", 17)]);
    assert!(!take(&mut known, &[agent(1, "idle", 19)]));
}

#[test]
fn a_menu_the_person_opened_asks_for_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("sessions")).unwrap();
    let file = serde_json::json!({"sessionId": "s1", "status": "waiting", "statusUpdatedAt": 5, "promptedAt": 3});
    fs::write(tmp.path().join("sessions").join("1.json"), file.to_string()).unwrap();
    let text = r#"[
      {"pid": 1, "sessionId": "s1", "status": "waiting", "waitingFor": "dialog open"},
      {"pid": 2, "sessionId": "s2", "status": "busy"},
      {"pid": 3, "sessionId": "s3", "status": "waiting", "waitingFor": "input needed"},
      {"pid": 4, "sessionId": "s4", "status": "waiting"}
    ]"#;
    let agents = list_with(tmp.path(), tmp.path(), |_| Ok(text.into())).unwrap().agents;
    let seen: Vec<_> = agents.iter().map(|a| (a.pid, a.status.as_deref().unwrap())).collect();
    assert_eq!(seen, [(3, "waiting"), (4, "waiting"), (2, "busy"), (1, "idle")]);
    assert_eq!(agents[3].waiting_for.as_deref(), Some("dialog open"));
    assert_eq!((agents[3].status_since, agents[3].prompted_at), (Some(5), Some(3)));
}

#[test]
fn a_profile_that_cannot_be_asked_keeps_its_agents_for_a_while() {
    let home = std::path::PathBuf::from("/profiles/1-a@example.com");
    let own = |status: &str, since| Agent { home: Some(home.clone()), ..agent(7, status, since) };
    let missed = || Ok(Listing { agents: vec![agent(1, "busy", 1)], missed: vec![home.clone()] });
    let mut known = Known::default();
    let begun = std::time::Instant::now();
    let mut take = |found: &cswap_core::Result<Listing>, at| {
        let look = known.begin();
        let finished = known.take(look, found, begun + at);
        (finished, known.agents().iter().map(|a| a.pid).collect::<Vec<_>>())
    };
    let second = std::time::Duration::from_secs(1);
    let both = || found(&[agent(1, "busy", 1), own("waiting", 1)]);
    assert_eq!(take(&both(), second * 0), (false, vec![7, 1]));
    assert_eq!(take(&missed(), second), (false, vec![7, 1]));
    // It finished while its profile couldn't be asked: still news.
    assert_eq!(take(&found(&[agent(1, "busy", 1), own("idle", 2)]), second * 2), (true, vec![1, 7]));
    // Only its own agents are kept, and a process id that is used again is one agent.
    let gone = Ok(Listing { agents: Vec::new(), missed: vec![home.clone()] });
    assert_eq!(take(&gone, second * 3), (false, vec![7]));
    let again = Ok(Listing { agents: vec![agent(7, "busy", 3)], missed: vec![home.clone()] });
    assert_eq!(take(&again, second * 4), (false, vec![7]));
    take(&found(&[agent(1, "busy", 1), own("idle", 2)]), second * 5);
    // The time starts again with each answer.
    assert_eq!(take(&missed(), second * 6), (false, vec![1, 7]));
    assert_eq!(take(&missed(), second * 5 + KEEP), (false, vec![1, 7]));
    assert_eq!(take(&missed(), second * 6 + KEEP), (false, vec![1]));
}

#[test]
fn agents_are_forgotten_when_claude_code_keeps_failing() {
    let mut known = Known::default();
    let begun = std::time::Instant::now();
    let mut take = |found: &cswap_core::Result<Listing>, at| {
        let look = known.begin();
        known.take(look, found, begun + at);
        known.agents().len()
    };
    let one = || found(&[agent(1, "busy", 1)]);
    let second = std::time::Duration::from_secs(1);
    assert_eq!(take(&one(), second * 0), 1);
    assert_eq!(take(&Err(msg("no")), second), 1);
    assert_eq!(take(&one(), second * 2), 1);
    assert_eq!(take(&Err(msg("no")), second * 3 + KEEP), 1);
    assert_eq!(take(&Err(msg("no")), second * 3 + KEEP * 2), 0);
}

#[test]
fn an_older_look_does_not_undo_a_newer_one() {
    let mut known = Known::default();
    let now = std::time::Instant::now();
    let (old, new) = (known.begin(), known.begin());
    known.take(new, &found(&[agent(1, "idle", 9)]), now);
    assert!(!known.take(old, &found(&[agent(1, "busy", 5)]), now));
    assert_eq!(known.agents()[0].status.as_deref(), Some("idle"));
}

#[test]
fn an_agent_of_a_profile_that_was_missed_is_not_called_ended() {
    let look = |missed| Listing { agents: Vec::new(), missed };
    assert!(still_running(look(Vec::new()), 1, "s1").unwrap_err().to_string().contains("already ended"));
    assert!(!still_running(look(vec!["/p".into()]), 1, "s1").unwrap_err().to_string().contains("ended"));
}

#[test]
fn a_prompt_taken_in_while_working_counts_like_any_other() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("projects").join("p");
    fs::create_dir_all(&dir).unwrap();
    let time = |second: u32| format!("1970-01-01T00:00:{second:02}.000Z");
    let direct = |second, kind: &str, text: &str| {
        serde_json::json!({"type": "user", "timestamp": time(second), "origin": {"kind": kind}, "message": {"content": text}})
    };
    let queued = |second, kind: &str, prompt: serde_json::Value| {
        serde_json::json!({"type": "attachment", "timestamp": time(second), "attachment": {"type": "queued_command", "origin": {"kind": kind}, "prompt": prompt}})
    };
    let step = serde_json::json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "a", "name": "Bash", "input": {"description": "Run the tests"}}]}});
    let mut lines = direct(1, "human", "Go on").to_string() + "\n" + &step.to_string() + "\n";
    let mut read = |entry: Option<serde_json::Value>| {
        lines.extend(entry.map(|e| e.to_string() + "\n"));
        fs::write(dir.join("queue.jsonl"), &lines).unwrap();
        let d = details_in(&[tmp.path().to_path_buf()], "queue", None).unwrap().unwrap();
        (d.last_prompt, d.last_message_at, d.asking)
    };
    let asking = Some("Run the tests".to_string());
    let says = |text: &str| Some(text.to_string());
    assert_eq!(read(None), (None, None, asking.clone()));
    // The step before it goes on.
    assert_eq!(read(Some(queued(2, "human", "Use tabs".into()))), (says("Use tabs"), None, asking.clone()));
    let blocks = serde_json::json!([{"type": "text", "text": "And the docs"}]);
    assert_eq!(read(Some(queued(3, "human", blocks))), (says("And the docs"), None, asking.clone()));
    // Only a message from another session moves the time of the last one.
    let peer = "<cross-session-message from=\"uds:/s\">\nThen push\n</cross-session-message>";
    assert_eq!(read(Some(queued(4, "peer", peer.into()))), (says("Then push"), Some(4000), asking.clone()));
    assert_eq!(read(Some(queued(5, "human", "Wait".into()))), (says("Wait"), Some(4000), asking.clone()));
    // Claude Code's own notes to the agent are not prompts.
    assert_eq!(read(Some(queued(6, "task-notification", "A task ended".into()))), (says("Wait"), Some(4000), asking.clone()));
    let other = serde_json::json!({"type": "attachment", "timestamp": time(7), "attachment": {"type": "file", "origin": {"kind": "peer"}, "prompt": "x"}});
    assert_eq!(read(Some(other)), (says("Wait"), Some(4000), asking));
    // The same words again, in a turn of their own.
    assert_eq!(read(Some(direct(8, "peer", peer))), (says("Then push"), Some(8000), None));
    // Read long after it was sent, as when a menu was open.
    let mut late = direct(30, "peer", peer);
    late["sentAtMs"] = 9500.into();
    assert_eq!(read(Some(late)).1, Some(9500));
}
