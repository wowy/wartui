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
# The NDK is found as `crates/wartui-ffi/package/build.sh` finds it. `WARTUI_RELEASE_TAG`, when
# set, reaches the build as it is.
set -euo pipefail

triple=aarch64-linux-android
# The AAR's minimum too (`minSdk` in `crates/wartui-ffi/android/gradle/libs.versions.toml`).
min_sdk=31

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

android_sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}

# The NDK: `ANDROID_NDK_HOME`, else `ANDROID_NDK_LATEST_HOME`, else the newest under the SDK.
ndk=${ANDROID_NDK_HOME:-${ANDROID_NDK_LATEST_HOME:-}}
if [[ -z $ndk ]]; then
  ndk=$(find "$android_sdk/ndk" -mindepth 1 -maxdepth 1 -type d 2> /dev/null |
    sort -V | tail -n 1)
fi
[[ -n $ndk && -d $ndk ]] ||
  fail "no NDK: set ANDROID_NDK_HOME, or install one under $android_sdk/ndk"
echo "using the NDK at $ndk"

case "$(uname -s)" in
  Darwin) ndk_bin=$ndk/toolchains/llvm/prebuilt/darwin-x86_64/bin ;;
  Linux) ndk_bin=$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin ;;
  *) fail "the Android build runs on macOS and Linux" ;;
esac
clang=$ndk_bin/$triple$min_sdk-clang
[[ -x $clang ]] || fail "the NDK at $ndk has no $triple$min_sdk-clang"

rustup target list --installed | grep -x "$triple" > /dev/null || rustup target add "$triple"

# libsqlite3-sys builds SQLite for Android with temporary storage always in memory, and appends
# these flags after its own, so SQLite's default holds: files, which it puts under `TMPDIR`, and
# Termux sets `TMPDIR`. An export's sort then spills to disk rather than memory.
(cd "$root" && env \
  "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$clang" \
  "CC_aarch64_linux_android=$clang" \
  "AR_aarch64_linux_android=$ndk_bin/llvm-ar" \
  "LIBSQLITE3_FLAGS=-USQLITE_TEMP_STORE -DSQLITE_TEMP_STORE=1" \
  cargo build -p wartui --release --target "$triple" --locked)

echo "OK: $target/$triple/release/wartui"
