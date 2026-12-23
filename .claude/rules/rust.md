---
paths:
  - "**/*.rs"
---

# Rust standards

How Rust is written here. AGENTS.md § "Conventions" holds the rules for prose, names and commits,
which bind code comments too.

- Module-level `//!` docs explain *why* the design is the way it is, not what the code does; the
  reasoning in them is often the only record of a hardware constraint. Match that register, and
  update the reasoning when the decision changes.
- Rustfmt is configured with `max_width = 100` and `use_small_heuristics = "Max"`.
- Tests follow the Rust convention: unit tests live in a `#[cfg(test)]` module beside the code
  they test, and tests that exercise a crate through its public API live under
  `crates/*/tests/`. Most of the suite is the latter; `nmea`, `position` and `export` carry unit
  tests of their own.
- Test names follow the `component_action_when_condition` pattern
  (`engine_increments_reboot_counter_when_heartbeat_counter_decreases`):
  - `component` is the unit under test, named the same way across a file (`engine`, `store`,
    `planner`, `beacon_parser`, `fault_lines`), so a prefix filters to it.
  - `action` is what it does, in the present tense (`increments_reboot_counter`, `rejects_frame`).
  - `when_condition` is the input or state that triggers it
    (`when_heartbeat_counter_decreases`).

  The name says what failed without opening the body; the *why* belongs in a comment inside
  the test, not in the name.
- A test that captures the log with a scoped subscriber (`with_default`, `set_default`) registers
  an anchor dispatcher first. Without it, a thread with no subscriber can have tracing cache a line
  as unwanted, and the capture loses it. → `crates/wartui-bridge/src/log_capture.rs` `//!`
- `clippy::all` and `unsafe_code` are denied in every crate and firmware. AGENTS.md §
  "Invariants that are easy to break" lists the approved `unsafe` sites, and any further one is
  the user's decision.
