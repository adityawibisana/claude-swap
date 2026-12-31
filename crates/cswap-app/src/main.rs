//! The claude-swap desktop app: a window to see and switch accounts, and a
//! tray icon that does the same without opening it.
//!
//! All account logic lives in `cswap-core`. This file wires it to Tauri:
//! commands for the window, the tray menu, and background threads that keep
//! usage fresh and run auto-switch, keep the tray's agents current, and give
//! the window a beat. Blocking work never runs on the UI thread.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cswap_core::{
    agents::{self, Agent, Details},
    autoswitch::{self, Event as AutoEvent},
    session,
    settings::Settings,
    signin::SignIn,
    Core, Snapshot, SwitchOutcome,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_dialog::DialogExt;

struct App {
    core: Arc<Core>,
    signin: Mutex<Option<SignIn>>,
    /// What the tray lists, and when it was last asked for.
    agents: Mutex<(Vec<Agent>, Option<Instant>)>,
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

#[tauri::command]
async fn list_agents(app: AppHandle) -> Cmd<Vec<Agent>> {
    blocking(move || look_at_agents(&app)).await
}

#[tauri::command]
async fn agent_details(state: State<'_, App>, id: String, since: Option<i64>) -> Cmd<Option<Details>> {
    let core = state.core.clone();
    blocking(move || agents::details(&core, &id, since)).await
}

#[tauri::command]
async fn send_to_agent(app: AppHandle, state: State<'_, App>, pid: u32, id: String, text: String) -> Cmd<bool> {
    let core = state.core.clone();
    let exact = blocking(move || agents::send(&core, pid, &id, &text)).await?;
    after_change(&app);
    Ok(exact)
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

fn pct(w: Option<&cswap_core::oauth::Window>) -> String {
    w.and_then(|w| w.utilization)
        .map(|u| format!("{u:.0}%"))
        .unwrap_or_else(|| "–".into())
}

/// List the agents, and rebuild the tray if what it shows of them changed.
/// When they can't be listed, the tray keeps the last ones.
fn look_at_agents(app: &AppHandle) -> cswap_core::Result<Vec<Agent>> {
    let state = app.state::<App>();
    let found = agents::list(&state.core);
    let changed = {
        let mut known = state.agents.lock().unwrap();
        known.1 = Some(Instant::now());
        match &found {
            Ok(now) => {
                let changed = agent_rows(&known.0) != agent_rows(now);
                known.0 = now.clone();
                changed
            }
            Err(_) => false,
        }
    };
    if changed {
        if let Ok(snap) = state.core.snapshot(false) {
            refresh_tray(app, &snap);
        }
    }
    found
}

/// Keeps the tray's agents current while the window isn't asking for them.
fn watch_agents(app: AppHandle) {
    const EVERY: Duration = Duration::from_secs(5);
    loop {
        let asked = app.state::<App>().agents.lock().unwrap().1;
        if asked.is_none_or(|t| t.elapsed() >= EVERY) {
            let _ = look_at_agents(&app); // the Agents tab shows the error
        }
        thread::sleep(EVERY);
    }
}

/// The most agents the tray lists under one heading.
const TRAY_AGENTS: usize = 8;

/// The tray's rows for the agents that need the person and those at work:
/// the text, and the menu id of a row that can be clicked.
fn agent_rows(agents: &[Agent]) -> Vec<(String, Option<String>)> {
    let mut rows = Vec::new();
    for (status, heading) in [("waiting", "Needs you"), ("busy", "Working")] {
        let these: Vec<_> = agents.iter().filter(|a| a.status.as_deref() == Some(status)).collect();
        if these.is_empty() {
            continue;
        }
        rows.push((format!("{heading} ({})", these.len()), None));
        for a in these.iter().take(TRAY_AGENTS) {
            let mut name: String = a.name.as_deref().unwrap_or("Unnamed session").split_whitespace().collect::<Vec<_>>().join(" ");
            if name.chars().count() > 40 {
                name = name.chars().take(39).collect::<String>() + "…";
            }
            let folder = a.folder.rsplit(['/', '\\']).find(|p| !p.is_empty()).unwrap_or_default();
            // A single `&` would mark a shortcut key.
            let text = format!("     {name}    {folder}").replace('&', "&&");
            // The same key as `agentKey` in app.js.
            let key = format!("{}-{}", a.pid, a.session_id.as_deref().unwrap_or_default());
            rows.push((text.trim_end().to_string(), Some(format!("agent:{key}"))));
        }
        if these.len() > TRAY_AGENTS {
            rows.push((format!("     {} more…", these.len() - TRAY_AGENTS), Some("agent:".into())));
        }
    }
    rows
}

fn refresh_tray(app: &AppHandle, snap: &Snapshot) {
    let Some(tray) = app.tray_by_id("main") else { return };
    let build = || -> tauri::Result<Menu<tauri::Wry>> {
        let menu = Menu::new(app)?;
        for a in &snap.accounts {
            let mark = if a.active { "●  " } else { "     " };
            let name = a.alias.as_ref().map(|al| format!("{} ({al})", a.email)).unwrap_or_else(|| a.email.clone());
            let detail = match a.status {
                cswap_core::Status::Dead => "sign in again".to_string(),
                cswap_core::Status::NoLogin => "no saved sign-in".to_string(),
                _ if a.disabled => format!("paused · 5h {}", pct(a.five_hour.as_ref())),
                _ => format!("5h {} · 7d {}", pct(a.five_hour.as_ref()), pct(a.seven_day.as_ref())),
            };
            let item = MenuItem::with_id(
                app,
                format!("switch:{}", a.number),
                format!("{mark}{name}    {detail}"),
                a.switchable,
                None::<&str>,
            )?;
            menu.append(&item)?;
        }
        if snap.accounts.is_empty() {
            menu.append(&MenuItem::with_id(app, "none", "No accounts saved yet", false, None::<&str>)?)?;
        }
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        let rows = agent_rows(&app.state::<App>().agents.lock().unwrap().0);
        for (i, (text, id)) in rows.iter().enumerate() {
            let heading = format!("agents-heading:{i}");
            let id_or_heading = id.as_deref().unwrap_or(&heading);
            menu.append(&MenuItem::with_id(app, id_or_heading, text, id.is_some(), None::<&str>)?)?;
        }
        if !rows.is_empty() {
            menu.append(&PredefinedMenuItem::separator(app)?)?;
        }
        menu.append(&MenuItem::with_id(app, "best", "Switch to most quota left", snap.accounts.len() > 1, None::<&str>)?)?;
        menu.append(&CheckMenuItem::with_id(app, "auto", "Auto-switch", true, snap.settings.auto_enabled, None::<&str>)?)?;
        menu.append(&MenuItem::with_id(app, "open", "Open claude-swap…", true, None::<&str>)?)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        menu.append(&MenuItem::with_id(app, "quit", "Quit claude-swap", true, None::<&str>)?)?;
        Ok(menu)
    };
    if let Ok(menu) = build() {
        let _ = tray.set_menu(Some(menu));
    }
    let active = snap.accounts.iter().find(|a| a.active);
    let tip = match active {
        Some(a) => format!("claude-swap: {} · 5h {}", a.email, pct(a.five_hour.as_ref())),
        None => "claude-swap".to_string(),
    };
    let _ = tray.set_tooltip(Some(tip));
    #[cfg(target_os = "macos")]
    let _ = tray.set_title(active.map(|a| pct(a.five_hour.as_ref())));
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
            agents: Mutex::new((Vec::new(), None)),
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
            let watched = handle.clone();
            thread::spawn(move || watch_agents(watched));
            let beat = handle.clone();
            thread::spawn(move || background(handle));
            // A hidden window's own timers may be slowed down, so the app
            // tells it when to look at the agents again.
            thread::spawn(move || loop {
                thread::sleep(Duration::from_secs(5));
                let _ = beat.emit("tick", ());
            });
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
