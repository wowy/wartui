---
paths:
  - "crates/wartui-bridge/src/reasons.rs"
  - "crates/wartui-mobile/src/wording.rs"
  - "crates/wartui-mobile/src/wording/**"
  - "crates/wartui-pager/src/wording.rs"
  - "crates/wartui-pager/src/wording/**"
  - "crates/wartui/src/main.rs"
  - "crates/wartui/src/text.rs"
  - "crates/wartui/src/tui/footer.rs"
  - "crates/wartui/src/upload/text.rs"
  - "crates/wartui/tests/integration/operator_text.rs"
  - "android/app/src/main/res/values/strings.xml"
---

# Operator text

How a failure is worded on the phone, the terminal and the Pager, and where an error's own text
goes. Each rule is enforced in one place and explained there at length. The claim is here so an
edit stops; follow the pointer before changing the rule. AGENTS.md § "Conventions" holds the words
an operator reads: "the device", the ports' labels, no chip names.

## The rules

- **A line a screen shows never holds an error's own text.** An error's text is an Android GATT
  status, BlueZ's, btleplug's or TrouBLE's words, an `io::Error`'s, an HTTP client's, SQLite's,
  nusb's, an exception's message, or anything else wartui did not write. It names no remedy, it
  carries a stack's terms, and on a phone some give a device's full address. So no `{error}` goes
  into a line, and no `error.to_string()` becomes one. Match on the error and write the line.
  → `crates/wartui-bridge/src/reasons.rs` `//!`;
  `crates/wartui/tests/integration/operator_text.rs`, which fails on the pattern in the phone's and
  the Pager's wording
- **A line says what failed, then what to do.** `could not connect to 96:C4 over Bluetooth; check
  the device is powered and in range`. It gives a remedy only when one is known, and only one the
  front end has: a phone has no `sudo`, no `--device` and no `wartui` command
  (`reasons::desktop_words_in`).
- **A line says who does what, in the active voice.** `the device forgot this iPhone`, not `the
  pairing was lost`. A short state or label may stay (`not connected`), and so may a line whose
  actor wartui does not know.
- **A guess says "may".** `the device may have refused this phone` is read from timing or from the
  OS's account; `the device refused this phone` is the device's own answer. A line states a cause
  only when the code knows it.
- **A phone app's line that names the thing the app runs on takes its noun from the host, and never
  writes "phone".** The noun is `phone` or `tablet` on Android, and `iPhone` or `iPad` on iOS: `the
  device refused this iPhone`. "Another phone or computer" is other people's hardware, and stays.
  → `crates/wartui-mobile/src/host.rs`, `Host::noun`
- **The error's text goes to the log, at `warn`, once, where the failure is reported.** `warn`
  because a log's default filter is `info`. Once, because a transport retries
  every few seconds: a failure that repeats with the same line and the same words is not logged
  again (`reasons::LastDown`). Where it is reported, not where it is built, for the same reason.
  → `TransportError::said`; `crates/wartui-mobile/src/link.rs`, `not_opened`
- **Check an error against the no-log invariants before logging it** (AGENTS.md § "Invariants that
  are easy to break", `.claude/rules/bluetooth.md`). A toml error's `Display` quotes the offending
  line, which can hold an API key or an excluded SSID, so a settings parse or save error is never
  logged. A Keystore exception's message is not logged either: the phone's stores log the step
  and the exception's class. Log a request's error only when no form of its text can carry a key.
- **A transport's reason is plain at its source**, so every front end shows it whole for a cause it
  does not word itself. A new transport line is a constant or a function in `reasons`, with an
  instance in `reasons::samples()`, which each front end's wording tests walk.
- **The terminal keeps the OS's words for a file or a network failure**, less the error number:
  they name what to fix, and its reader has a shell. A link's failure prints as one plain line with
  no `Caused by:`. The phone and the Pager have no such exception.
  → `crates/wartui/src/main.rs`, `error_text` and `link_line`
- **Diagnostics keep their terms**: `sniff`, `status`, `sd-log`, first-time setup's progress lines,
  and every log line. A transport's `link down` line keeps its reason as the terminal words it and
  names its `cause` beside it, so a reader of a phone's or the Pager's log goes by the cause rather
  than the desktop's remedy. → `crates/wartui-bridge/src/ble.rs`, `supervise`

## Tests

- **A function that words an error has a test that feeds it a poisoned one.** Build each variant
  with a stack's words as its text (`"GATT status 257 CCCD D-Bus os error 16"`, each module's
  `POISON`), assert the exact line, and assert none of the poison reaches it. An error that cannot
  be built with a text is covered by the nearest one that can, and the gap is named in the PR.
- **Every operator line passes its front end's jargon check**: `crate::text::jargon_in` in wartui,
  `wording::jargon_in` in `wartui-mobile`, `assert_plain` in the Pager's
  `tests/integration/wording.rs`. Each refuses a stack's words through `reasons::stack_words_in`.
- **A new exception to the scan is approved in the PR that needs it**, with its reason, in
  `operator_text.rs`'s list. The scan sees only a binding or field under an error's name:
  interpolated, converted to a string, or pushed into one. It cannot see one bound under another
  name or returned bare, a `Display` that prints its source, or a `Debug` print of a type that
  holds one, so the poison test is the proof and the scan is the tripwire.

## Kotlin

Text the operator reads is a string resource (`.claude/rules/android.md`). No resource takes an
exception's message as an argument: a screen picks its line by the error's kind.
