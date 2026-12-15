# Changelog

## v0.3.0 - 2026-12-15

- Remove the Python tool; the repository is the desktop app only (af37236)

## v0.2.0 - 2026-12-14

- Desktop app logs when an account's usage checks are rate-limited (d33eaa2)
- Desktop app keeps its usage polling plan across a restart (3dfbf1a)
- Desktop app logs a switch to the account in use that only fixed its name as such (083f894)
- Desktop app sets Claude Code's account name back to the account it is signed in as (48cc828)
- Desktop app warns when a running Claude Code is still on the previous account (422dcdf)

## v0.1.0 - 2026-12-10

- Build and release the Windows desktop app every night it has changed (e83c92a)
- Desktop app paces usage checks to stay under the rate limit (99d2776)
- Desktop app builds and runs on macOS: pinned Rust version, the Dock icon reopens the window, VS Code sessions open for long emails (6033137)
- Desktop app asks for the folder before opening a session, and opens VS Code as an account (4beb773)
- Add a Rust desktop app: accounts, auto-switch, sign-in and sessions in one window (000ed10)
