//! What the tray menu says, and changing one menu into the next.

use cswap_core::{
    agents::Agent,
    oauth::Window,
    settings::Settings,
    tray::{agent_lines, changes, lines, tip, title, Change, Line, AGENTS_MAX},
    AccountView, Snapshot, Status,
};

fn agent(pid: u32, status: &str) -> Agent {
    Agent {
        pid,
        id: None,
        session_id: Some(format!("s{pid}")),
        name: Some(format!("Agent {pid}")),
        folder: "/w/shop".into(),
        kind: "interactive".into(),
        started_at: None,
        status: Some(status.into()),
        waiting_for: None,
        profile: None,
        entrypoint: None,
        status_since: None,
        prompted_at: None,
        home: None,
    }
}

fn account(number: u32, active: bool) -> AccountView {
    let window = |used| Some(Window { key: String::new(), label: String::new(), utilization: Some(used), resets_at: None });
    AccountView {
        number,
        email: format!("{number}@example.com"),
        alias: None,
        plan: None,
        organization: None,
        active,
        disabled: false,
        status: Status::Ok,
        switchable: true,
        five_hour: window(12.4),
        seven_day: window(70.0),
        windows: Vec::new(),
        usage_error: None,
        usage_age_secs: None,
    }
}

fn snapshot(accounts: Vec<AccountView>) -> Snapshot {
    Snapshot {
        accounts,
        active: None,
        live_email: None,
        live_unsaved: false,
        settings: Settings { auto_enabled: true, ..Settings::default() },
        log: Vec::new(),
        data_dir: String::new(),
    }
}

/// A line in short: its id, its text and whether it can be clicked or is ticked.
fn short(line: &Line) -> (&str, &str, bool) {
    match line {
        Line::Item { id, text, enabled } => (id, text.trim_start(), *enabled),
        Line::Check { id, text, on } => (id, text, *on),
        Line::Separator => ("-", "", false),
    }
}

#[test]
fn the_menu_has_the_accounts_the_agents_and_what_can_be_done() {
    let dead = AccountView { status: Status::Dead, switchable: false, alias: Some("old".into()), ..account(2, false) };
    let paused = AccountView { disabled: true, five_hour: None, ..account(3, false) };
    let snap = snapshot(vec![account(1, true), dead, paused]);
    let menu = lines(&snap, &[agent(5, "busy")]);
    assert_eq!(
        menu.iter().map(short).collect::<Vec<_>>(),
        [
            ("switch:1", "●  1@example.com    5h 12% · 7d 70%", true),
            ("switch:2", "2@example.com (old)    sign in again", false),
            ("switch:3", "3@example.com    paused · 5h –", true),
            ("-", "", false),
            ("heading:busy", "Working (1)", false),
            ("agent:5-s5", "Agent 5    shop", true),
            ("-", "", false),
            ("best", "Switch to most quota left", true),
            ("auto", "Auto-switch", true),
            ("open", "Open claude-swap…", true),
            ("-", "", false),
            ("quit", "Quit claude-swap", true),
        ]
    );
    assert_eq!((tip(&snap).as_str(), title(&snap).as_deref()), ("claude-swap: 1@example.com · 5h 12%", Some("12%")));

    let empty = snapshot(Vec::new());
    let ids: Vec<_> = lines(&empty, &[]).iter().map(|l| short(l).0.to_string()).collect();
    assert_eq!(ids, ["none", "-", "best", "auto", "open", "-", "quit"]);
    assert_eq!((tip(&empty).as_str(), title(&empty)), ("claude-swap", None));
}

#[test]
fn agents_that_need_the_person_come_before_those_at_work() {
    assert_eq!(agent_lines(&[agent(1, "idle"), agent(2, "napping")]), []);
    let nameless = Agent { name: None, session_id: None, folder: r"C:\w\a&b\".into(), ..agent(3, "waiting") };
    let long = Agent { name: Some(format!("Fix\n{}", "é".repeat(60))), ..agent(4, "busy") };
    let cut = format!("Fix {}…    shop", "é".repeat(35));
    assert_eq!(
        agent_lines(&[long, nameless]).iter().map(short).collect::<Vec<_>>(),
        [
            ("heading:waiting", "Needs you (1)", false),
            ("agent:3-", "Unnamed session    a&&b", false), // without a session there is nothing to open
            ("heading:busy", "Working (1)", false),
            ("agent:4-s4", cut.as_str(), true),
        ]
    );
    let many: Vec<_> = (1..=AGENTS_MAX as u32 + 2).map(|pid| agent(pid, "busy")).collect();
    let menu = agent_lines(&many);
    assert_eq!(menu.len(), AGENTS_MAX + 2);
    assert_eq!(short(&menu[0]).1, "Working (10)");
    assert_eq!(short(menu.last().unwrap()), ("agent:", "2 more…", true));
}

/// A menu that does what it is told. Each line has a number for good, to see
/// which ones stayed.
#[derive(Default)]
struct FakeMenu {
    lines: Vec<(usize, Line)>,
    made: usize,
}

impl FakeMenu {
    fn change(&mut self, new: &[Line]) {
        let old: Vec<_> = self.lines.iter().map(|(_, l)| l.clone()).collect();
        self.follow(changes(&old, new));
    }

    fn follow(&mut self, changes: Vec<Change>) {
        for change in changes {
            match change {
                Change::Remove(at) => drop(self.lines.remove(at)),
                Change::Insert(at, line) => {
                    self.made += 1;
                    self.lines.insert(at, (self.made, line));
                }
                Change::Set(at, line) => {
                    assert_eq!(short(&self.lines[at].1).0, short(&line).0, "a line's id is for good");
                    self.lines[at].1 = line;
                }
            }
        }
    }

    fn shows(&self) -> Vec<Line> {
        self.lines.iter().map(|(_, l)| l.clone()).collect()
    }

    fn numbers(&self) -> Vec<usize> {
        self.lines.iter().map(|(n, _)| *n).collect()
    }
}

#[test]
fn any_menu_can_become_any_other() {
    let mut random = fastrand::Rng::with_seed(7);
    let mut line = move || {
        // Few ids, so that they repeat and move about.
        let (id, text) = (random.u8(0..5).to_string(), random.u8(0..3).to_string());
        match random.u8(0..6) {
            0 => Line::Separator,
            1 => Line::Check { id, text, on: random.bool() },
            _ => Line::Item { id, text, enabled: random.bool() },
        }
    };
    let mut random = fastrand::Rng::with_seed(8);
    let mut menu = FakeMenu::default();
    for _ in 0..20_000 {
        let new: Vec<_> = if random.bool() {
            (0..random.usize(0..9)).map(|_| line()).collect()
        } else {
            // One line more, less or different, as when an agent changes.
            let mut new = menu.shows();
            let at = random.usize(0..=new.len());
            if at < new.len() && random.bool() {
                new.remove(at);
            }
            if random.bool() {
                new.insert(at.min(new.len()), line());
            }
            new
        };
        menu.change(&new);
        assert_eq!(menu.shows(), new);
    }
}

#[test]
fn a_click_that_ticked_a_check_is_undone() {
    let check = |on| Line::Check { id: "auto".into(), text: "Auto-switch".into(), on };
    // The menu was drawn without a tick and the click set one, but the setting stayed off.
    assert_eq!(changes(&[check(false)], &[check(false)]), [Change::Set(0, check(false))]);
}

#[test]
fn lines_that_only_say_something_else_stay_in_the_menu() {
    let snap = snapshot(vec![account(1, true), account(2, false)]);
    let mut menu = FakeMenu::default();
    menu.change(&lines(&snap, &[agent(5, "busy")]));
    let before = menu.numbers();

    let used = AccountView { five_hour: None, ..account(1, true) };
    let renamed = Agent { name: Some("Another name".into()), ..agent(5, "busy") };
    menu.change(&lines(&snapshot(vec![used, account(2, false)]), &[renamed]));
    assert_eq!(menu.numbers(), before);

    // The accounts and the last lines also stay when the agents change.
    menu.change(&lines(&snap, &[agent(5, "waiting"), agent(6, "busy")]));
    let after = menu.numbers();
    assert_eq!((&after[..3], &after[after.len() - 6..]), (&before[..3], &before[before.len() - 6..]));
}
