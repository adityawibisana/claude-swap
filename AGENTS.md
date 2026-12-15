# Working on claude-swap

For coding agents and the people driving them.

claude-swap switches Claude Code between several accounts. It reads and writes people's login credentials, so a careless change can cost someone their stored logins.

Read the module docstring of `crates/cswap-core/src/core.rs` first. It states the rules that hold across the codebase: lock order, no network under a lock, what may be written into a slot. The "Under the hood" table in the README says what each crate does, and each module's own docstring says how it works.

## Commands

- `cargo build -p cswap-app` builds the desktop app.
- `cargo test -p cswap-core` runs the tests.
- `cargo test -p cswap-core --test core` runs one test file. Prefer this while you work.

No linter or formatter is configured. Match the style of the file you are in.

## Code

- Put a test beside the existing ones in `crates/cswap-core/tests/`. Tests run against a temporary home; do not work around that guard.
- CI runs on Linux, macOS and Windows. Credentials live in the Keychain on macOS and in files elsewhere, so go through the `cswap-core` modules that own them instead of assuming one platform.
- Never print or log a token or the contents of a credential file. Summarise its state instead.
- A claim about how Claude Code or Anthropic's endpoints behave needs evidence. Say which Claude Code version you read or what you measured, as the existing docstrings do. Do not guess.
- The files under the data directory are shared with the Python `cswap`. Keep them readable by it: add fields, never rename or remove one.
- Runtime dependencies are deliberately few. Do not add one without asking in an issue first.
- Comments and docstrings describe what the code does now and why. Leave out the history of how you got there: no investigation logs, round numbers or "previously".

## Documentation

Each topic has one home. Link to it; do not copy it.

- `README.md` shows what the app does and how to use each feature at a glance. Keep an addition to a line or two. When a change alters what a screenshot in `assets/` shows, retake it.
- How a mechanism works belongs in the docstring of the module that owns it.
- The rules that hold across the codebase live in the module docstring of `crates/cswap-core/src/core.rs`.

Do not add planning, investigation or handoff documents to the repository.

## Pull requests

Read [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request; it says what one should look like. Three things apply to you as an agent in particular:

- Stay on the one problem you were asked to solve. Mention unrelated things you notice instead of fixing them in the same change.
- Reading the whole diff is the job of the person you are working for. Do not say they have done it, and do not stop to ask them to confirm it.
- Report only the checks you actually ran, and say what you left unverified.

Opening an issue or a pull request from the command line skips the forms, so follow them yourself. `.github/ISSUE_TEMPLATE/bug_report.yml` lists what a bug report needs, and `.github/pull_request_template.md` gives the shape of a description. Keep the detail in proportion to the change.
