#!/usr/bin/env bash
# Write `ios/Config/Build.xcconfig`: what a build of the iOS app says it is.
#
#   tools/ios/build-info.sh
#
# Three settings, which `ios/Config/Wartui.xcconfig` includes:
#
#   WARTUI_VERSION      `[workspace.package] version` in the root `Cargo.toml`, so one bump moves
#                       every app (AGENTS.md § "Releasing"). A pre-release suffix is left off: it
#                       names a tag, not another release of the app.
#   WARTUI_COMMIT       the commit checked out, or `unknown` outside a checkout or without git.
#   WARTUI_RELEASE_TAG  the release this build is made for, from the environment, and empty for a
#                       build made for none.
#
# Xcode reads the file when it loads the project's settings, before any build phase runs, so no
# build phase can write it. Run this before a build: `crates/wartui-ffi/package/build.sh ios`
# does, and CI runs it by name, since it takes the binding from a cache and does not run
# `build.sh`. A build started in Xcode alone names the commit this last ran at. Git ignores the
# file.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
written=$root/ios/Config/Build.xcconfig

fail() {
  echo "$*" >&2
  exit 1
}

version=$(awk '
  /^\[/ { inside = ($0 == "[workspace.package]") }
  inside && /^version[[:space:]]*=/ {
    if (match($0, /[0-9]+\.[0-9]+\.[0-9]+/)) print substr($0, RSTART, RLENGTH)
    exit
  }
' "$root/Cargo.toml")
[[ -n $version ]] || fail "the root Cargo.toml names no [workspace.package] version"

commit=$(git -C "$root" rev-parse --short HEAD 2> /dev/null) || commit=unknown

# An xcconfig value ends at `//`, and the tag becomes part of a release's URL.
tag=${WARTUI_RELEASE_TAG:-}
if [[ -n $tag && ! $tag =~ ^[A-Za-z0-9._+-]+$ ]]; then
  fail "WARTUI_RELEASE_TAG is not a release tag: $tag"
fi

cat > "$written" << EOF
// Written by tools/ios/build-info.sh. Git ignores it.
WARTUI_VERSION = $version
WARTUI_COMMIT = $commit
WARTUI_RELEASE_TAG =${tag:+ $tag}
EOF
echo "OK $written: $version, $commit${tag:+, $tag}"
