//! Bakes the host's git commit and release tag into a build, and the version line `--version`
//! prints from them. `wartui-pager` builds with this script too, so its captures and log record the
//! same commit and tag.
//!
//! The commit's rerun path is the reflog, which moves whenever HEAD does, including on a commit to
//! a packed ref.
//!
//! The crate version names the release, and moves with each tag. `wartui`'s `flash-nodes`,
//! `update-nodes` and `update-device` still fetch from the release the tag names, not the
//! version: a checkout build carries the same crate version and no tag, and builds its firmware
//! from source instead. An empty tag counts as none, as `flash::source` reads it.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim_end().to_owned())
}

/// `0.1.0 (v0.1.0, f96ddc5)`, dropping whichever of the tag and commit the build lacks.
fn version(crate_version: &str, tag: Option<&str>, commit: Option<&str>) -> String {
    let parts: Vec<&str> = [tag, commit].into_iter().flatten().collect();
    if parts.is_empty() {
        crate_version.to_owned()
    } else {
        format!("{crate_version} ({})", parts.join(", "))
    }
}

fn main() {
    if let Some(reflog) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        println!("cargo:rerun-if-changed={reflog}");
    }
    let commit = git(&["rev-parse", "--short", "HEAD"]);
    if let Some(commit) = &commit {
        println!("cargo:rustc-env=WARTUI_HOST_COMMIT={commit}");
    }
    println!("cargo:rerun-if-env-changed=WARTUI_RELEASE_TAG");
    let tag = std::env::var("WARTUI_RELEASE_TAG").ok().filter(|tag| !tag.is_empty());
    if let Some(tag) = &tag {
        println!("cargo:rustc-env=WARTUI_RELEASE_TAG={tag}");
    }
    let crate_version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let tag = tag.as_deref();
    println!("cargo:rustc-env=WARTUI_VERSION={}", version(&crate_version, tag, commit.as_deref()));
}
