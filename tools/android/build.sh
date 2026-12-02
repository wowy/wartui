#!/usr/bin/env bash
# Build the terminal app: `wartui` for a phone and for an emulator, on a terminal widget, as
# `target/phone/android/wartui-terminal.apk`.
#
#   tools/android/build.sh [arm64-v8a|x86_64|all]    # default all
#
# Install it over adb:
#
#   adb install -r target/phone/android/wartui-terminal.apk
#
# The binary ships as `libwartui.so`, a native library by name only: Android runs a program from
# nowhere but the directory it extracts an app's libraries to. It is laid into
# `crates/wartui-ffi/android/wartui-terminal/generated/`, which git ignores. `WARTUI_RELEASE_TAG`,
# when set, reaches the build as it is (`crates/wartui/README.md` § "Android, in the terminal
# app").
set -euo pipefail

which=${1:-all}
case "$which" in
  arm64-v8a) triples=(aarch64-linux-android) ;;
  x86_64) triples=(x86_64-linux-android) ;;
  all) triples=(aarch64-linux-android x86_64-linux-android) ;;
  *)
    echo "usage: $0 [arm64-v8a|x86_64|all]" >&2
    exit 2
    ;;
esac

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
# Cargo reads a relative `CARGO_TARGET_DIR` against the directory it runs in, the root.
target=${CARGO_TARGET_DIR:-target}
[[ $target == /* ]] || target=$root/$target

fail() {
  echo "$*" >&2
  exit 1
}

for tool in cargo rustup java; do
  command -v "$tool" > /dev/null || fail "building the terminal app needs $tool on PATH"
done

# shellcheck source=tools/android/ndk.sh
source "$here/ndk.sh"
find_ndk
[[ -d $android_sdk ]] || fail "no Android SDK at $android_sdk: set ANDROID_HOME"
export ANDROID_HOME=$android_sdk

module=$android_project/wartui-terminal

# An ABI left out of this build must not ship from an earlier one.
rm -rf "$module/generated"
for triple in "${triples[@]}"; do
  # SQLite keeps its temporary files under `TMPDIR`, which the app sets.
  cargo_android "$triple" build -p wartui --release
  # Stripped here, with the NDK it was linked by; the Gradle build leaves it as it is.
  shipped=$module/generated/jniLibs/$(abi_of "$triple")/libwartui.so
  mkdir -p "$(dirname "$shipped")"
  "$ndk_bin/llvm-strip" --strip-unneeded -o "$shipped" "$target/$triple/release/wartui"
  check_pages "$shipped"
done

(cd "$android_project" && ./gradlew :wartui-terminal:assembleDebug)
mkdir -p "$target/phone/android"
cp "$module/build/outputs/apk/debug/wartui-terminal-debug.apk" \
  "$target/phone/android/wartui-terminal.apk"
echo "OK: $target/phone/android/wartui-terminal.apk"
