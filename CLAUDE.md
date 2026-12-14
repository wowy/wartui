# CLAUDE.md

The guidance for this repository lives in AGENTS.md, imported here so it loads with every
session:

@AGENTS.md

## Delegating implementation

The main session plans, and an agent writes the code:
[`rust-developer`](.claude/agents/rust-developer.md) for Rust and
[`android-developer`](.claude/agents/android-developer.md) for Kotlin. Each starts without this
conversation's context, so hand it a self-contained plan: the files to change, the behavior
intended, the tests to add, and the `.claude/rules/` files that cover those files. A change that
crosses the binding gets a plan for each, Rust first, since the Kotlin compiles against the
generated binding. Review each diff before committing.
