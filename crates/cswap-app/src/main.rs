//! The claude-swap desktop app: a window to see and switch accounts, and a
//! tray icon that does the same without opening it.
//!
//! All account logic lives in `cswap-core`. This file wires it to Tauri:
//! commands for the window, the tray menu, and background threads that keep
//! usage fresh and run auto-switch, keep the list of agents current, and move
//! the tray icon. Blocking work never runs on the UI thread.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cswap_core::{
    agents::{self, Agent, Details, Known},
    autoswitch::{self, Event as AutoEvent},
    cred::now_ms,
    session,
    settings::Settings,
    signin::SignIn,
    tray::{self, Change, Line},
    Core, Snapshot, SwitchOutcome,
};
use std::{
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, MenuItemKind, PredefinedMenuItem},
    tray::{TrayIcon, TrayIconBuilder},
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_dialog::DialogExt;

struct App {
    core: Arc<Core>,
    signin: Mutex<Option<SignIn>>,
    agents: Mutex<Known>,
    /// When the agents were last looked at.
    looked: Mutex<Option<Instant>>,
    tray: Mutex<Tray>,
    light: Mutex<Light>,
    light_changed: Condvar,
}

/// What the tray menu shows. Only the UI thread draws it.
#[derive(Default)]
struct Tray {
    snap: Option<Snapshot>,
    drawn: Option<(Menu<tauri::Wry>, Vec<Line>)>,
    /// How many lines that menu was given so far.
    given: usize,
}

/// What decides how the tray icon looks.
#[derive(Default)]
struct Light {
    working: bool,
    /// The person asked their system for less motion.
    less_motion: bool,
}

type Cmd<T> = Result<T, String>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> cswap_core::Result<T> + Send + 'static) -> Cmd<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn snapshot(app: AppHandle, state: State<'_, App>, collect: bool) -> Cmd<Snapshot> {
    let core = state.core.clone();
    let snap = blocking(move || core.snapshot(collect)).await?;
    refresh_tray(&app, &snap);
    Ok(snap)
}

#[tauri::command]
async fn switch_to(app: AppHandle, state: State<'_, App>, number: u32) -> Cmd<SwitchOutcome> {
    let core = state.core.clone();
    let out = blocking(move || core.switch_to(number, "You")).await?;
    after_change(&app);
    Ok(out)
}

#[tauri::command]
async fn switch_best(app: AppHandle, state: State<'_, App>) -> Cmd<SwitchOutcome> {
    let core = state.core.clone();
    let out = blocking(move || {
        let snap = core.snapshot(true)?;
        let settings = Settings { threshold: 100.0, weekly_threshold: 101.0, ..core.settings() };
        let target = autoswitch::pick(&snap.accounts, &settings)
            .map(|a| a.number)
            .ok_or_else(|| cswap_core::error::msg("No other account has a usage reading to compare yet."))?;
        core.switch_to(target, "You")
    })
    .await?;
    after_change(&app);
    Ok(out)
}

#[tauri::command]
async fn add_current(app: AppHandle, state: State<'_, App>, alias: Option<String>) -> Cmd<u32> {
    let core = state.core.clone();
    let n = blocking(move || core.add_current(alias.filter(|a| !a.trim().is_empty()))).await?;
    after_change(&app);
    Ok(n)
}

#[tauri::command]
async fn remove_account(app: AppHandle, state: State<'_, App>, number: u32) -> Cmd<()> {
    let core = state.core.clone();
    blocking(move || core.remove(number)).await?;
    after_change(&app);
    Ok(())
}

#[tauri::command]
async fn set_alias(app: AppHandle, state: State<'_, App>, number: u32, alias: Option<String>) -> Cmd<()> {
    let core = state.core.clone();
    blocking(move || core.set_alias(number, alias)).await?;
    after_change(&app);
    Ok(())
}

#[tauri::command]
async fn set_disabled(app: AppHandle, state: State<'_, App>, number: u32, disabled: bool) -> Cmd<()> {
    let core = state.core.clone();
    blocking(move || core.set_disabled(number, disabled)).await?;
    after_change(&app);
    Ok(())
}

#[tauri::command]
async fn set_settings(app: AppHandle, state: State<'_, App>, settings: Settings) -> Cmd<Settings> {
    let core = state.core.clone();
    let saved = blocking(move || core.set_settings(settings)).await?;
    after_change(&app);
    Ok(saved)
}

/// The agents known now, and why the newest look failed, if it did.
#[derive(Clone, serde::Serialize)]
struct Seen {
    agents: Vec<Agent>,
    problem: Option<String>,
}

#[tauri::command]
async fn list_agents(app: AppHandle) -> Cmd<Seen> {
    blocking(move || Ok(look_at_agents(&app))).await
}

#[tauri::command]
async fn agent_details(state: State<'_, App>, id: String, since: Option<i64>) -> Cmd<Option<Details>> {
    let core = state.core.clone();
    blocking(move || agents::details(&core, &id, since)).await
}

#[tauri::command]
async fn send_to_agent(app: AppHandle, state: State<'_, App>, pid: u32, id: String, text: String) -> Cmd<bool> {
    let core = state.core.clone();
    // Before it is sent: the agent may have answered by the time that is done.
    state.agents.lock().unwrap().messaged(pid, Some(now_ms()));
    let sent = blocking(move || agents::send(&core, pid, &id, &text)).await;
    match &sent {
        Ok(_) => after_change(&app),
        Err(_) => state.agents.lock().unwrap().messaged(pid, None),
    }
    sent
}

#[tauri::command]
async fn stop_agent(app: AppHandle, state: State<'_, App>, pid: u32, id: String) -> Cmd<()> {
    let core = state.core.clone();
    blocking(move || agents::stop(&core, pid, &id)).await?;
    after_change(&app);
    Ok(())
}

#[tauri::command]
async fn open_terminal(state: State<'_, App>, number: u32, folder: Option<String>) -> Cmd<String> {
    let core = state.core.clone();
    let folder = folder.filter(|f| !f.trim().is_empty()).map(PathBuf::from);
    blocking(move || session::open_terminal(&core, number, folder)).await
}

#[tauri::command]
async fn open_vscode(state: State<'_, App>, number: u32, folder: Option<String>) -> Cmd<String> {
    let core = state.core.clone();
    let folder = folder.filter(|f| !f.trim().is_empty()).map(PathBuf::from);
    blocking(move || session::open_vscode(&core, number, folder)).await
}

/// Ask for a folder with the system's own picker, starting at `start`.
/// `None` when the person cancels.
#[tauri::command]
async fn pick_folder(app: AppHandle, start: Option<String>) -> Cmd<Option<String>> {
    let mut dialog = app.dialog().file().set_title("Choose the folder to open");
    if let Some(dir) = start.map(PathBuf::from).filter(|d| d.is_dir()) {
        dialog = dialog.set_directory(dir);
    }
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&window);
    }
    let picked = tauri::async_runtime::spawn_blocking(move || dialog.blocking_pick_folder())
        .await
        .map_err(|e| e.to_string())?;
    picked
        .map(|p| p.into_path().map(|p| p.to_string_lossy().into_owned()).map_err(|e| e.to_string()))
        .transpose()
}

/// Start `claude auth login` in a scratch profile and return its link.
#[tauri::command]
async fn signin_start(app: AppHandle) -> Cmd<String> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> Cmd<String> {
        let state = app2.state::<App>();
        let core = state.core.clone();
        let mut slot = state.signin.lock().unwrap();
        *slot = None; // a previous run is cancelled and cleaned up
        let started = SignIn::start(&core.data_dir(), &core.paths.home).map_err(|e| e.to_string())?;
        let begun = Instant::now();
        loop {
            if let Some(link) = started.link() {
                *slot = Some(started);
                return Ok(link);
            }
            if let Err(e) = started.poll() {
                return Err(e.to_string());
            }
            if begun.elapsed() > Duration::from_secs(30) {
                return Err("Claude Code didn't show a sign-in link. Is it up to date?".into());
            }
            thread::sleep(Duration::from_millis(150));
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn signin_code(app: AppHandle, code: String, alias: Option<String>) -> Cmd<u32> {
    let app2 = app.clone();
    let n = tauri::async_runtime::spawn_blocking(move || -> Cmd<u32> {
        let state = app2.state::<App>();
        let mut slot = state.signin.lock().unwrap();
        let run = slot.as_ref().ok_or("Start the sign-in first.")?;
        run.send_code(&code).map_err(|e| e.to_string())?;
        let begun = Instant::now();
        let result = loop {
            match run.poll() {
                Ok(Some(result)) => break result,
                Ok(None) if begun.elapsed() < Duration::from_secs(60) => thread::sleep(Duration::from_millis(200)),
                Ok(None) => return Err("Claude Code is still waiting. Check the code and try again.".into()),
                Err(e) => {
                    *slot = None;
                    return Err(e.to_string());
                }
            }
        };
        *slot = None;
        state
            .core
            .add_login(&result.credential, &result.account, alias.filter(|a| !a.trim().is_empty()))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    after_change(&app);
    Ok(n)
}

#[tauri::command]
fn signin_cancel(state: State<'_, App>) {
    *state.signin.lock().unwrap() = None;
}

#[tauri::command]
fn open_link(url: String) -> Cmd<()> {
    if !url.starts_with("https://") {
        return Err("Only https links are opened.".into());
    }
    #[cfg(windows)]
    let result = {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", &url])
            .creation_flags(0x0800_0000)
            .spawn()
    };
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(&url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(&url).spawn();
    result.map(|_| ()).map_err(|e| e.to_string())
}

/// Tell the window to redraw and the tray to rebuild, from known data.
fn after_change(app: &AppHandle) {
    let core = app.state::<App>().core.clone();
    if let Ok(snap) = core.snapshot(false) {
        refresh_tray(app, &snap);
    }
    let _ = app.emit("changed", ());
}

/// List the agents, for the window and the tray. Tells the window when one has
/// finished.
fn look_at_agents(app: &AppHandle) -> Seen {
    let state = app.state::<App>();
    let look = state.agents.lock().unwrap().begin();
    let found = agents::list(&state.core);
    let now = Instant::now();
    *state.looked.lock().unwrap() = Some(now);
    let (finished, changed, agents) = {
        let mut known = state.agents.lock().unwrap();
        let before = tray::agent_lines(known.agents());
        let finished = known.take(look, &found, now);
        (finished, before != tray::agent_lines(known.agents()), known.agents().to_vec())
    };
    if finished {
        let _ = app.emit("agent-finished", ());
    }
    if changed {
        redraw_tray(app);
        let mut light = state.light.lock().unwrap();
        light.working = state.agents.lock().unwrap().agents().iter().any(|a| a.status.as_deref() == Some("busy"));
        drop(light);
        state.light_changed.notify_all();
    }
    Seen { agents, problem: found.err().map(|e| e.to_string()) }
}

/// Looks at the agents whenever the window hasn't for a while, also when it is
/// closed, and passes on what it saw.
fn watch_agents(app: AppHandle) {
    const EVERY: Duration = Duration::from_secs(5);
    loop {
        let looked = *app.state::<App>().looked.lock().unwrap();
        let wait = looked.map_or(Duration::ZERO, |t| EVERY.saturating_sub(t.elapsed()));
        if !wait.is_zero() {
            thread::sleep(wait);
            continue;
        }
        let seen = look_at_agents(&app);
        let _ = app.emit("agents", seen);
    }
}

/// While an agent works, a light circles the edge of the tray icon. When the
/// person wants less motion it goes from side to side now and then, without
/// sliding. On Linux it stands still, because the tray library writes a file
/// for every new icon.
fn move_light(app: AppHandle) {
    let (Ok(rest), Ok(strip)) = (
        Image::from_bytes(include_bytes!("../icons/tray.png")),
        // One lap, the frames below each other.
        Image::from_bytes(include_bytes!("../icons/tray-working.png")),
    ) else {
        return;
    };
    let side = strip.width();
    let frames: Vec<_> = strip.rgba().chunks_exact((side * side * 4) as usize).map(|f| Image::new(f, side, side)).collect();
    let state = app.state::<App>();
    let mut shown = None; // the frame on the icon, `None` for the icon at rest
    loop {
        let next = {
            let mut light = state.light.lock().unwrap();
            loop {
                let (step, pace) = if light.less_motion { (frames.len() / 4, 1200) } else { (1, 90) };
                let next = match shown {
                    _ if !light.working => None,
                    Some(i) if !cfg!(target_os = "linux") => {
                        let (now, waited) = state.light_changed.wait_timeout(light, Duration::from_millis(pace)).unwrap();
                        light = now;
                        if !waited.timed_out() {
                            continue;
                        }
                        Some((i + step) % frames.len())
                    }
                    _ => Some(0),
                };
                if next != shown {
                    break next;
                }
                light = state.light_changed.wait(light).unwrap();
            }
        };
        if let Some(tray) = app.tray_by_id("main") {
            let _ = tray.set_icon(Some(next.map_or(&rest, |i| &frames[i]).clone()));
        }
        shown = next;
    }
}

#[tauri::command]
fn less_motion(state: State<'_, App>, on: bool) {
    state.light.lock().unwrap().less_motion = on;
    state.light_changed.notify_all();
}

fn insert(app: &AppHandle, menu: &Menu<tauri::Wry>, at: usize, line: &Line) -> tauri::Result<()> {
    match line {
        Line::Item { id, text, enabled } => menu.insert(&MenuItem::with_id(app, id, text, *enabled, None::<&str>)?, at),
        Line::Check { id, text, on } => menu.insert(&CheckMenuItem::with_id(app, id, text, true, *on, None::<&str>)?, at),
        Line::Separator => menu.insert(&PredefinedMenuItem::separator(app)?, at),
    }
}

/// Windows tells menu lines apart by a number. `muda` 0.22.2 hands out about
/// 60,000 and then starts over without looking which are in use, so a line
/// that stays could end up with the number of a new one. A new menu before
/// that gives every line a new number.
const NUMBERS: usize = 50_000;

/// Make the tray menu show `lines`, changing the one that is there. After an
/// error, the next call makes a new menu.
fn draw(app: &AppHandle, icon: &TrayIcon, shown: &mut Tray, lines: Vec<Line>) -> tauri::Result<()> {
    let kept = shown.drawn.take().filter(|_| !cfg!(windows) || shown.given < NUMBERS);
    let is_new = kept.is_none();
    let (menu, old) = match kept {
        Some(kept) => kept,
        None => (Menu::new(app)?, Vec::new()),
    };
    if is_new {
        shown.given = 0;
    }
    for change in tray::changes(&old, &lines) {
        match change {
            Change::Remove(at) => {
                menu.remove_at(at)?;
            }
            Change::Insert(at, line) => {
                insert(app, &menu, at, &line)?;
                shown.given += 1;
            }
            Change::Set(at, line) => match (menu.items()?.get(at), line) {
                (Some(MenuItemKind::MenuItem(item)), Line::Item { text, enabled, .. }) => {
                    item.set_text(text)?;
                    item.set_enabled(enabled)?;
                }
                (Some(MenuItemKind::Check(item)), Line::Check { text, on, .. }) => {
                    item.set_text(text)?;
                    item.set_checked(on)?;
                }
                _ => {}
            },
        }
    }
    if is_new {
        icon.set_menu(Some(menu.clone()))?;
    }
    shown.drawn = Some((menu, lines));
    Ok(())
}

/// Show `snap` in the tray.
fn refresh_tray(app: &AppHandle, snap: &Snapshot) {
    app.state::<App>().tray.lock().unwrap().snap = Some(snap.clone());
    redraw_tray(app);
}

/// Draw the tray from what is known now. The UI thread does it, so two redraws
/// can't mix.
fn redraw_tray(app: &AppHandle) {
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        let state = app.state::<App>();
        let (Some(icon), mut shown) = (app.tray_by_id("main"), state.tray.lock().unwrap()) else { return };
        let Some(snap) = shown.snap.clone() else { return };
        let lines = tray::lines(&snap, state.agents.lock().unwrap().agents());
        if draw(&app, &icon, &mut shown, lines.clone()).is_err() {
            let _ = draw(&app, &icon, &mut shown, lines);
        }
        let _ = icon.set_tooltip(Some(tray::tip(&snap)));
        #[cfg(target_os = "macos")]
        let _ = icon.set_title(tray::title(&snap));
    });
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn on_menu(app: &AppHandle, id: &str) {
    let core = app.state::<App>().core.clone();
    let app = app.clone();
    match id {
        "quit" => app.exit(0),
        "open" => show_window(&app),
        "auto" => {
            thread::spawn(move || {
                let s = core.settings();
                let _ = core.set_settings(Settings { auto_enabled: !s.auto_enabled, ..s });
                after_change(&app);
            });
        }
        "best" => {
            thread::spawn(move || {
                let result = core.snapshot(true).and_then(|snap| {
                    let s = Settings { threshold: 100.0, weekly_threshold: 101.0, ..core.settings() };
                    match autoswitch::pick(&snap.accounts, &s) {
                        Some(a) => core.switch_to(a.number, "Tray").map(|_| ()),
                        None => Ok(()),
                    }
                });
                if let Err(e) = result {
                    let _ = app.emit("notice", e.to_string());
                }
                after_change(&app);
            });
        }
        other => {
            if let Some(key) = other.strip_prefix("agent:") {
                show_window(&app);
                let _ = app.emit("open-agent", key);
            } else if let Some(n) = other.strip_prefix("switch:").and_then(|n| n.parse::<u32>().ok()) {
                thread::spawn(move || {
                    if let Err(e) = core.switch_to(n, "Tray") {
                        let _ = app.emit("notice", e.to_string());
                    }
                    after_change(&app);
                });
            }
        }
    }
}

/// Keeps usage fresh while the window is closed, and runs auto-switch. Each
/// pass only asks for the usage that `cswap_core::poll` says is due. After a
/// tick that could not switch, the next one waits for `poll_secs`.
fn background(app: AppHandle) {
    let core = app.state::<App>().core.clone();
    let mut stuck_since: Option<Instant> = None;
    loop {
        if let Err(e) = core.repair_label() {
            eprintln!("could not check Claude Code's account name: {e}");
        }
        let settings = core.settings();
        let due = stuck_since.is_none_or(|t| t.elapsed() >= Duration::from_secs(settings.poll_secs));
        if settings.auto_enabled && due {
            let event = autoswitch::tick(&core);
            let stuck = matches!(event, AutoEvent::Blocked { .. } | AutoEvent::Error { .. });
            stuck_since = stuck.then(Instant::now);
            match &event {
                AutoEvent::Switched { reason, .. } => {
                    let _ = app.emit("notice", format!("Auto-switch: {reason}"));
                }
                AutoEvent::Blocked { reason } | AutoEvent::Error { reason } => {
                    core.log(reason.clone(), "Auto-switch");
                }
                _ => {}
            }
            let _ = app.emit("auto", &event);
        } else {
            core.collect_usage();
        }
        if let Ok(snap) = core.snapshot(false) {
            refresh_tray(&app, &snap);
        }
        let _ = app.emit("changed", ());
        thread::sleep(Duration::from_secs(15));
    }
}

fn main() {
    let core = match Core::open_default() {
        Ok(core) => Arc::new(core),
        Err(e) => {
            eprintln!("claude-swap could not open its data folder: {e}");
            std::process::exit(1);
        }
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App {
            core,
            signin: Mutex::new(None),
            agents: Mutex::default(),
            looked: Mutex::default(),
            tray: Mutex::default(),
            light: Mutex::default(),
            light_changed: Condvar::new(),
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            switch_to,
            switch_best,
            add_current,
            remove_account,
            set_alias,
            set_disabled,
            set_settings,
            list_agents,
            agent_details,
            stop_agent,
            send_to_agent,
            less_motion,
            open_terminal,
            open_vscode,
            pick_folder,
            signin_start,
            signin_code,
            signin_cancel,
            open_link
        ])
        .on_window_event(|window, event| {
            // Closing the window keeps the app in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                let _ = window.hide();
                api.prevent_close();
            }
        })
        .setup(|app| {
            let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))?;
            TrayIconBuilder::with_id("main")
                .icon(icon)
                .tooltip("claude-swap")
                .show_menu_on_left_click(true)
                .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
                .build(app)?;
            let handle = app.handle().clone();
            if let Ok(snap) = app.state::<App>().core.snapshot(false) {
                refresh_tray(&handle, &snap);
            }
            let (watched, lit) = (handle.clone(), handle.clone());
            thread::spawn(move || watch_agents(watched));
            thread::spawn(move || move_light(lit));
            thread::spawn(move || background(handle));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("claude-swap failed to start")
        .run(|app, event| {
            // Clicking the Dock icon, or opening the app again, brings back a
            // window that was closed to the menu bar.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                show_window(app);
            }
            // Dropping an unfinished sign-in stops its `claude auth login`
            // and removes its scratch folder.
            if let tauri::RunEvent::Exit = event {
                if let Ok(mut signin) = app.state::<App>().signin.lock() {
                    signin.take();
                }
            }
        });
}
