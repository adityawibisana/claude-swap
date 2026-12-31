# Changelog

## v0.4.0 - 2026-12-31

- Agents: text typed after confirming Stop is offered as well (0dd9e8b)
- Agents: a double click doesn't discard a second unsent text (271f739)
- Agents: a message counts as unread until it is read, unsent text is safe (5fc2159)
- Agents: subagents open in view, unsent text is kept, tests catch more (fda0c25)
- Agents: menus make no sound, read messages are noticed, tray menu is tested (4ee953e)
- Tray icon shows a circling light while an agent works, and review fixes (0b3c8e1)
- Tray keeps its agents when they can't be listed for a moment (6c16f99)
- Agents tab plays a soft sound when an agent finishes (d1eb2d0)
- Agents icon in the sidebar no longer moves (ba0a457)
- Agents tab: fix what three reviews found (30465b9)
- Agents tab sits below Sessions in the sidebar (8514de2)
- Agents tab folds an agent's subagents until they are clicked (434f262)
- Agents tab can send a message to an agent (547424a)
- Agents icon looks around while an agent is working (300ef70)
- Agents tab can stop an agent (3fd252c)
- Agents tab shows the picked agent in a side panel, with its subagents (faa167e)
- Desktop app lists the running Claude Code agents (695f566)
- Nightly release also publishes a universal macOS disk image (b6a7234)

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
