<p align="center">
  <img src="assets/desktop-accounts.png" alt="claude-swap desktop: every Claude account, its usage and a one-click switch" width="900">
</p>

<h1 align="center">claude-swap for desktop</h1>

<p align="center">
  <b>All your Claude Code accounts in one window. One click to switch. Or let it switch for you before you hit a limit.</b>
</p>

<p align="center">
  <a href="#get-it-running">Get it running</a> ·
  <a href="#what-you-get">What you get</a> ·
  <a href="#safe-with-your-logins">Safety</a>
</p>

---

You have a work account, a personal one, maybe a team seat. One of them hits its 5-hour limit in the middle of a task, and the usual fix is logging out, logging in, and losing your flow.

claude-swap for desktop keeps every account signed in and shows how much each one has left. Switching takes a click, and Claude Code and the VS Code extension pick the new account up on their next request, without a restart. Turn on auto-switch and it moves you to the account with the most room before you run dry.

> **A port, rebuilt as an app.** This is a port of [claude-swap](https://github.com/realiti4/claude-swap) by Onur Cetinkol ([@realiti4](https://github.com/realiti4)), converted from a Python command-line tool into a native desktop app written in Rust with [Tauri](https://tauri.app). It reads and writes the same saved accounts, so anything you set up with `cswap` shows up here, and the other way round. For the original command-line tool, see [its repository](https://github.com/realiti4/claude-swap).

## What you get

### Every account at a glance

The account Claude Code uses now sits at the top with its 5-hour and 7-day windows in big numbers. Below it, each saved account shows its plan, its usage bars (per-model windows too), when they reset, and a **Switch** button. Accounts whose sign-in stopped working are flagged, so you find out before you need them.

### Auto-switch, with the rules on screen

<p align="center"><img src="assets/desktop-auto-switch.png" alt="Auto-switch settings: strategy, thresholds and the accounts in rotation" width="820"></p>

Pick where to go next (**most quota left**, or **weekly first** so weekly quota that is about to reset doesn't go to waste), drag the lines at which it should leave an account, and choose which accounts stay in rotation. A **Right now** box tells you exactly what would happen next, and every switch lands in the activity log with the reason.

### Adding an account takes a minute

<p align="center"><img src="assets/desktop-add-account.png" alt="Add an account: get a sign-in link, paste the code" width="820"></p>

Click **Add account**, open the link in a private window, sign in, paste the code. The account you are using stays active the whole time. Already signed in to Claude Code? **Save the current login** adds it in one step.

### Two accounts at once

**Sessions** opens Claude Code in a new terminal, or a VS Code window, as any saved account, in the folder you pick, while everything else keeps using the active one. Each session gets its own profile, so it never touches your main login. The terminal and VS Code buttons on each account card do the same.

### See what your agents are doing

**Agents** lists every Claude Code session running on this computer and whether it needs you, is working or is idle. Click one to see what it is about, send it a message or stop it. A soft sound tells you when one finishes.

### Lives in the tray

Close the window and claude-swap keeps running in the system tray (the menu bar on macOS). The tray menu shows each account's usage and switches with one click. It also lists the agents that need you or are working, and a light circles the icon while one works.

## Get it running

You need Claude Code installed (`claude` on your PATH) and signed in.

**Windows:** download [`claude-swap.exe`](https://github.com/adityawibisana/claude-swap/releases/latest/download/claude-swap.exe) from the [latest release](https://github.com/adityawibisana/claude-swap/releases/latest) and run it. It's a single file with nothing to install. A new release is built every night the app has changed.

**macOS:** download [`claude-swap.dmg`](https://github.com/adityawibisana/claude-swap/releases/latest/download/claude-swap.dmg) (Apple silicon and Intel) and drag the app to Applications. It is not notarized, so the first time, open it from System Settings › Privacy & Security › Open Anyway.

**Linux, or to build it yourself**, you need:

- [Rust](https://rustup.rs), installed with rustup: the first build fetches the version `rust-toolchain.toml` names
- On Linux: the WebKitGTK and tray libraries, for example on Ubuntu or Debian `sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`. Windows and macOS need nothing extra.

Then:

```bash
git clone https://github.com/adityawibisana/claude-swap
cd claude-swap
cargo run --release -p cswap-app
```

To build an installer (`.msi`, `.dmg`, `.deb`/`.AppImage`) instead:

```bash
cargo install tauri-cli --version "^2"
cd crates/cswap-app && cargo tauri build
```

The first time it opens, click **Save it** to keep the login Claude Code already has, then **Add account** for the rest.

Want to see the interface before building anything? Open `crates/cswap-app/ui/index.html` in a browser: without the app behind it, it runs on sample accounts.

## Safe with your logins

claude-swap handles your sign-ins, so the port keeps the original's safety rules:

- **It talks only to Anthropic**, with the same calls Claude Code makes: renewing a sign-in, reading usage and checking which account a login belongs to.
- **It waits its turn.** A switch takes the same locks Claude Code uses before it touches the login, so a switch in the middle of a running task doesn't corrupt anything.
- **A login is only filed under an account once it is proven to belong to it.** A login it can't identify is set aside, not saved over another account.
- **If a switch fails halfway, it is rolled back.**
- **Your other settings are left alone.** A switch replaces the login and the account entry in Claude Code's config, and keeps everything else as it was.

Saved accounts live where the CLI keeps them: `~/.claude-swap-backup` on macOS and Windows, `~/.local/share/claude-swap` on Linux. On macOS sign-ins are kept in the Keychain. The desktop app adds its own settings (`desktop-settings.json`) and session profiles (`desktop-sessions/`, and `desktop-vscode/` on macOS) next to them.

Run auto-switch in one place at a time: either the desktop app or `cswap auto`, not both.

## Under the hood

| Crate | What it does |
| --- | --- |
| `crates/cswap-core` | Accounts, locks, switching, usage, sign-in, sessions, the list of running agents and what the tray menu says, with no UI. Tested against a temporary home with a fake API (`cargo test`). |
| `crates/cswap-app` | The Tauri app: window, tray and background auto-switch. The interface is plain HTML, CSS and JavaScript in `ui/`, with no web build step. |

Ideas and bug reports are welcome in the [issues](https://github.com/adityawibisana/claude-swap/issues). To work on the code, start with [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT, like the original. See [LICENSE](LICENSE).
