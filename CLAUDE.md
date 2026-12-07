# CLAUDE.md

The guidance for this repository lives in [AGENTS.md](AGENTS.md). Read it.

## Delegating implementation

The main session plans, and an agent writes the code:
[`rust-developer`](.claude/agents/rust-developer.md) for Rust and
[`android-developer`](.claude/agents/android-developer.md) for Kotlin. Each starts without this
conversation's context, so hand it a self-contained plan: the files to change, the behavior
intended, and the tests to add. A change that crosses the binding gets a plan for each, Rust
first, since the Kotlin compiles against the generated binding. Review each diff before
committing.

The terminal app (`crates/wartui-ffi/android/wartui-terminal`) is a simple test that will be
deleted. Do not plan new Kotlin after its patterns.
