#!/usr/bin/env bash
# Package the binding for phones: the release AAR an Android app depends on, and the XCFramework
# and Swift an iOS app's Swift package builds on.
#
#   crates/wartui-ffi/package/build.sh [android|ios|all]    # default all
#   crates/wartui-ffi/package/build.sh android --abi arm64-v8a|x86_64
#   crates/wartui-ffi/package/build.sh ios --simulator
#
# The last two build one library, for a job or a bench that runs the app in one place: a phone or
# an emulator, or a simulator. `--abi` makes no AAR, which ships every ABI. An XCFramework made with
# `--simulator` builds no app for a device.
#
# Android: `libwartui_ffi.so` for arm64-v8a and x86_64, the generated Kotlin and the Rust crates'
# license notices, laid into `android/wartui-core/generated/`; the AAR, copied to
# `target/phone/android/wartui-core.aar`. iOS: `libwartui_ffi.a` for the device and the
# simulator, made into `swift/WartuiCoreFFI.xcframework`, then
# `swift/Sources/WartuiCore/WartuiCore.swift` and the notices, in
# `swift/Sources/WartuiCore/Resources/`, and `ios/Config/Build.xcconfig`, the version and commit
# the iOS app says it is (`tools/ios/build-info.sh`). Everything else it makes stays under
# `target/phone/`. Git ignores all of it.
set -euo pipefail

usage() {
  echo "usage: $0 [android|ios|all]" >&2
  echo "       $0 android --abi arm64-v8a|x86_64" >&2
  echo "       $0 ios --simulator" >&2
  exit 2
}

which=${1:-all}
shift $(($# > 0))
# What each platform builds: the Rust targets, and whether they are all that ships.
android_triples=(aarch64-linux-android x86_64-linux-android)
ios_triples=(aarch64-apple-ios aarch64-apple-ios-sim)
every_abi=true
case "$which $*" in
  "android " | "ios " | "all ") ;;
  "android --abi arm64-v8a") android_triples=(aarch64-linux-android) every_abi=false ;;
  "android --abi x86_64") android_triples=(x86_64-linux-android) every_abi=false ;;
  "ios --simulator") ios_triples=(aarch64-apple-ios-sim) ;;
  *) usage ;;
esac

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ffi=$(cd "$here/.." && pwd)
root=$(cd "$ffi/../.." && pwd)
# Cargo reads a relative `CARGO_TARGET_DIR` against the directory it runs in, the root.
target=${CARGO_TARGET_DIR:-target}
[[ $target == /* ]] || target=$root/$target
out=$target/phone

# The iOS release the static libraries and the Swift package both name as their minimum. Keep it
# equal to `platforms` in `swift/Package.swift`.
ios_minimum=27.0

fail() {
  echo "$*" >&2
  exit 1
}

# What a platform needs on PATH, named when missing.
need() {
  local missing=()
  for tool in "$@"; do
    command -v "$tool" > /dev/null || missing+=("$tool")
  done
  if ((${#missing[@]})); then
    fail "packaging for $which needs ${missing[*]} on PATH"
  fi
}

case "$which" in
  android) need cargo cargo-about rustup java ;;
  ios) need cargo cargo-about rustup xcodebuild ;;
  all) need cargo cargo-about rustup java xcodebuild ;;
esac

# The license notices of the crates the library links, one file for both phones. Made first, so
# a license nobody has accepted fails the build before anything compiles.
notices=$out/licenses/rust-crates.txt
mkdir -p "$(dirname "$notices")"
"$here/licenses.sh" "$notices"

# The bindings generator, built for the host on the binding's `uniffi`. It is all the host
# needs: the generator reads the phone library.
(cd "$root" && cargo build -p wartui-bindgen --locked)
bindgen=$target/debug/uniffi-bindgen

# The NDK, the Android cargo build and its page check, and `rust_target`, which iOS uses too.
# shellcheck source=tools/android/ndk.sh
source "$root/tools/android/ndk.sh"

# Fail when the generated `binding` carries anything from the `testing` feature.
check_shipped_api() {
  local binding=$1
  [[ -f $binding ]] || fail "the generator wrote no $binding"
  local testing='WireSim\|ReleaseServer\|UploadEndpoints\|startWithEndpoints\|start_with_endpoints'
  testing+='\|startWithFleetBehind\|start_with_fleet_behind\|startBehind\|start_behind'
  if grep -q "$testing" "$binding"; then
    fail "$binding exports the testing feature's API (WireSim, ReleaseServer," \
      "WartuiApp.startWithEndpoints or startWithFleetBehind), which no shipped build enables"
  fi
}

## Android

module=$android_project/wartui-core

# Fail a library whose SQLite is not built with `SQLITE_TEMP_STORE=1`, temporary storage in files
# unless a connection asks otherwise: an export would hold its whole sort in memory
# (`crates/wartui-core/src/export.rs`). SQLite keeps its compile options as strings.
check_temp_store() {
  local library=$1
  # Not `grep -q`, which stops reading early and fails the pipe.
  "$ndk_bin/llvm-strings" "$library" | grep -x 'TEMP_STORE=1' > /dev/null ||
    fail "$library's SQLite is not built with SQLITE_TEMP_STORE=1, so an export would hold" \
      "its whole sort in memory"
}

# Build `libwartui_ffi.so` for `triple`. The app names the directory SQLite's temporary files go
# to (`crates/wartui-ffi/src/temp.rs`).
build_android() {
  local triple=$1
  cargo_android "$triple" build -p wartui-ffi --release
  # Stripped here, with the NDK it was linked by, so the AAR ships it small; the Gradle build
  # leaves it as it is.
  local abi shipped
  abi=$(abi_of "$triple")
  shipped=$module/generated/jniLibs/$abi/libwartui_ffi.so
  mkdir -p "$(dirname "$shipped")"
  "$ndk_bin/llvm-strip" --strip-unneeded -o "$shipped" \
    "$target/$triple/release/libwartui_ffi.so"
  check_pages "$shipped"
  check_temp_store "$shipped"
}

android() {
  find_ndk
  [[ -d $android_sdk ]] || fail "no Android SDK at $android_sdk: set ANDROID_HOME"
  export ANDROID_HOME=$android_sdk

  rm -rf "$module/generated"
  # An asset of the AAR, which the app's merged assets carry.
  mkdir -p "$module/generated/assets/licenses"
  cp "$notices" "$module/generated/assets/licenses/rust-crates.txt"
  local triple
  for triple in "${android_triples[@]}"; do
    build_android "$triple"
  done

  # `android = true` gives the binding Android's object cleaner, from API 34, and imports
  # `android.os.Build`, so it is set in a config derived here rather than in `uniffi.toml`, which
  # the desktop smoke test reads too.
  mkdir -p "$out/android"
  local config=$out/android/uniffi.toml kotlin
  # Read here, not inside the heredoc, where a missing pin would not stop the build.
  kotlin=$(catalog_version kotlin)
  cat > "$config" << EOF
[crates.wartui_ffi.bindings.kotlin]
android = true
kotlin_target_version = "$kotlin"
EOF
  (cd "$root" && "$bindgen" generate \
    --library "$target/${android_triples[0]}/release/libwartui_ffi.so" \
    --language kotlin --out-dir "$module/generated/kotlin" --config "$config" --no-format)
  check_shipped_api "$module/generated/kotlin/racing/deadbear/wartui/core/wartui_ffi.kt"

  if [[ $every_abi == false ]]; then
    echo "OK android: $module/generated, for ${android_triples[*]} alone"
    return
  fi
  (cd "$android_project" && ./gradlew :wartui-core:assembleRelease)
  cp "$module/build/outputs/aar/wartui-core-release.aar" "$out/android/wartui-core.aar"
  echo "OK android: $out/android/wartui-core.aar"
}

## iOS

swift_package=$ffi/swift

ios() {
  [[ $(uname -s) == Darwin ]] || fail "the iOS build runs on macOS"
  local triple
  for triple in "${ios_triples[@]}"; do
    rust_target "$triple"
    (cd "$root" && IPHONEOS_DEPLOYMENT_TARGET=$ios_minimum \
      cargo build -p wartui-ffi --release --target "$triple" --locked)
  done

  local bindings=$out/ios/bindings
  rm -rf "$bindings"
  (cd "$root" && "$bindgen" generate --language swift \
    --library "$target/${ios_triples[0]}/release/libwartui_ffi.a" \
    --out-dir "$bindings" --no-format)
  check_shipped_api "$bindings/WartuiCore.swift"

  # Xcode reads a library's module map as `module.modulemap`. It sits in a directory of its own
  # inside `Headers`, because Xcode copies every XCFramework's headers into one directory, where
  # two `module.modulemap` files would collide.
  local headers=$out/ios/headers
  rm -rf "$headers"
  mkdir -p "$headers/WartuiCoreFFI"
  cp "$bindings/WartuiCoreFFI.h" "$headers/WartuiCoreFFI/"
  cp "$bindings/WartuiCoreFFI.modulemap" "$headers/WartuiCoreFFI/module.modulemap"

  local xcframework=$swift_package/WartuiCoreFFI.xcframework
  local libraries=()
  for triple in "${ios_triples[@]}"; do
    libraries+=(-library "$target/$triple/release/libwartui_ffi.a" -headers "$headers")
  done
  rm -rf "$xcframework"
  xcodebuild -create-xcframework "${libraries[@]}" -output "$xcframework"
  mkdir -p "$swift_package/Sources/WartuiCore/Resources"
  cp "$bindings/WartuiCore.swift" "$swift_package/Sources/WartuiCore/"
  # The package's resource, which `RustLicenses` reads.
  cp "$notices" "$swift_package/Sources/WartuiCore/Resources/rust-crates.txt"
  # The version and commit the app says it is, which Xcode reads before it builds.
  "$root/tools/ios/build-info.sh"
  echo "OK ios: $xcframework"
}

case "$which" in
  android) android ;;
  ios) ios ;;
  all)
    android
    ios
    ;;
esac
