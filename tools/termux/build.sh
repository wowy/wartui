#!/usr/bin/env bash
# Build the `wartui` binary for an Android phone, to run in a terminal there such as Termux:
# `target/aarch64-linux-android/release/wartui`, linked for Android 12 (API 31) or later.
#
#   tools/termux/build.sh
#
# Put it on the phone over adb, then install it from Termux (`termux-setup-storage` once, for
# `~/storage`):
#
#   adb push target/aarch64-linux-android/release/wartui /sdcard/Download/
#   cp ~/storage/downloads/wartui $PREFIX/bin/ && chmod +x $PREFIX/bin/wartui
#
# Install `tools/termux/wartui-usb` beside it the same way: it hands wartui the bridge's USB
# device (`crates/wartui/README.md` § "Android, in Termux").
#
# `tools/android/ndk.sh` finds the NDK and runs the build, as it does for the AAR and the terminal
# app. `WARTUI_RELEASE_TAG`, when set, reaches the build as it is.
set -euo pipefail

triple=aarch64-linux-android

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
# Cargo reads a relative `CARGO_TARGET_DIR` against the directory it runs in, the root.
target=${CARGO_TARGET_DIR:-target}
[[ $target == /* ]] || target=$root/$target

fail() {
  echo "$*" >&2
  exit 1
}

command -v cargo > /dev/null || fail "building for Android needs cargo on PATH"
command -v rustup > /dev/null || fail "building for Android needs rustup on PATH"

# shellcheck source=tools/android/ndk.sh
source "$root/tools/android/ndk.sh"
find_ndk

# SQLite keeps its temporary files under `TMPDIR`, which Termux sets.
cargo_android "$triple" build -p wartui --release

binary=$target/$triple/release/wartui
check_pages "$binary"

echo "OK: $binary"
