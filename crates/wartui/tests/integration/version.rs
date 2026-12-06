//! `--version` names the build: the crate version, then the tag and commit `build.rs` found. Only
//! the crate version is checked, since a build outside git has no commit.

use std::process::Command;

#[test]
fn wartui_prints_crate_version_when_given_version_flag() {
    let output = Command::new(env!("CARGO_BIN_EXE_wartui")).arg("--version").output().unwrap();
    assert!(output.status.success(), "wartui --version failed: {output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let expected = concat!("wartui ", env!("CARGO_PKG_VERSION"));
    // The version ends the line or is followed by the parenthesized tag and commit, so `0.1.0`
    // never passes for `0.1.01`.
    let rest = stdout.strip_prefix(expected);
    assert!(
        rest.is_some_and(|rest| rest.starts_with([' ', '\n'])),
        "expected a line starting {expected:?}, got {stdout:?}"
    );
}
