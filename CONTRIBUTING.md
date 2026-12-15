# Contributing to claude-swap

Thanks for wanting to help. I maintain claude-swap in my spare time, and a lot of what is good in it came from other people. Bug reports, ideas, documentation fixes and code are all welcome, whether this is your first contribution anywhere or your hundredth.

## Ways to help

- **Report a bug.** Use the [bug report form](https://github.com/adityawibisana/claude-swap/issues/new/choose). It asks for the few things needed to reproduce the problem and tells you what to redact.
- **Report a security problem.** Do it privately; [SECURITY.md](SECURITY.md) says how.
- **Suggest something.** Use the feature request form for a concrete proposal, or [Discussions](https://github.com/adityawibisana/claude-swap/discussions) for a question or a half-formed idea.
- **Improve the documentation.** Typos, unclear sentences and missing examples are all worth a pull request.
- **Send code.** The rest of this page is about that.

## Before you write code

For a bug fix, a test or a documentation fix, go ahead and open a pull request.

For a new feature, a new flag or a change to how something is meant to behave, please open an issue first. A short conversation up front saves you from building something that turns out not to fit, and I can usually point you at the right place in the code.

## Setting up

You need [Rust](https://rustup.rs). `rust-toolchain.toml` picks the version.

```bash
git clone https://github.com/adityawibisana/claude-swap.git
cd claude-swap
cargo run -p cswap-app
```

## Trying your change

The copy in your checkout works on your real accounts, so save a copy of them before you experiment. With the Python [claude-swap](https://github.com/realiti4/claude-swap) installed, export them to a file outside the checkout: it holds your logins in plain text.

```bash
cswap export ~/cswap-backup.cswap --full
```

Treat it as a safety net, not an undo button. Login tokens rotate, so an older export can hold a token that no longer works. If an account goes missing, `cswap import ~/cswap-backup.cswap` puts it back and leaves working accounts alone. If an account ends up needing a fresh login, remove it and add it again with **Add account**.

A few things that help when something misbehaves:

- The log file is `claude-swap.log` in the data directory (its location per platform is in the [README](README.md#data-locations)).
- For VS Code, `.vscode/launch.json` has debugger configurations ready for the desktop app.

## Tests

```bash
cargo test -p cswap-core               # everything
cargo test -p cswap-core --test core   # one file
```

The tests never touch your real accounts: they run in a temporary home.

A bug fix should come with a test that fails without it. CI runs on Linux, macOS and Windows; if you could only try one of them, say so in the pull request and that is fine.

There is no formatter or linter to run. Match the code around your change.

## Finding your way around

The "Under the hood" table in the [README](README.md#under-the-hood) says what each crate does, and each module's docstring says how it works. If you work with a coding agent, [AGENTS.md](AGENTS.md) holds the short rules for it.

## Opening a pull request

Using AI tools is welcome. What matters is that a person stands behind the change:

- Keep a pull request to one problem, together with its tests and documentation. Send unrelated fixes separately; focused pull requests are easier to review.
- Read your whole diff before you ask for review, and be ready to explain it.
- Say what you tested and how, and what you could not test.
- Keep README additions to a line or two. Detail belongs in the docstring of the module it is about.

## What happens next

Reviews can take me a while. I may ask for changes, or merge and tidy something up in a follow-up commit. Neither is a judgement of your work. If a pull request has been quiet for a while, a ping is welcome.

## Stuck?

Open a discussion, or a draft pull request with a question in it. Asking early is always fine.
