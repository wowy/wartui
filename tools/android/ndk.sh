# Sourced, never run: what every Android build in this tree shares. It finds the NDK, builds a
# crate with the minimum API's clang for 16 KB pages, and checks that the pages came out so.
#
# The script that sources it sets `root`, the repository, and defines `fail`.
# shellcheck shell=bash

android_project=$root/android
catalog=$android_project/gradle/libs.versions.toml

# A version the Gradle build's catalog pins, so a cargo build and Gradle cannot disagree.
catalog_version() {
  local value
  value=$(sed -n "s/^$1 = \"\(.*\)\"$/\1/p" "$catalog")
  [[ -n $value ]] || fail "$catalog pins no $1"
  echo "$value"
}

# Find the NDK: `ANDROID_NDK_HOME`, else `ANDROID_NDK_LATEST_HOME`, else the newest under the SDK.
# Sets `android_sdk`, `ndk`, `ndk_bin` and `min_sdk`, and fails unless the NDK has tools for this
# host and they run. A missing SDK is no failure here, since a named NDK is enough to build a
# binary: a build that runs Gradle checks `android_sdk` itself.
find_ndk() {
  local default_sdk host
  # The SDK's default directory and the NDK's prebuilt tools differ by host.
  case "$(uname -s)" in
    # The macOS NDK's tools are universal binaries under this tag, so it holds on Apple silicon.
    Darwin) default_sdk=$HOME/Library/Android/sdk host=darwin-x86_64 ;;
    Linux)
      default_sdk=$HOME/Android/Sdk
      case "$(uname -m)" in
        x86_64) host=linux-x86_64 ;;
        aarch64) host=linux-arm64 ;;
        *) fail "no Android NDK runs on a $(uname -m) Linux host" ;;
      esac
      ;;
    *) fail "the Android build runs on macOS and Linux" ;;
  esac
  android_sdk=${ANDROID_HOME:-$default_sdk}
  ndk=${ANDROID_NDK_HOME:-${ANDROID_NDK_LATEST_HOME:-}}
  if [[ -z $ndk ]]; then
    # The newest NDK with tools for this host. sdkmanager installs only the x86-64 Linux NDK, so
    # an arm64 host may hold one newer than the NDK unpacked by hand. With none fit, the newest is
    # taken, and the check below names what it lacks. A missing SDK fails the `find`, which is
    # left to the message below.
    local candidate newest=
    while IFS= read -r candidate; do
      newest=${newest:-$candidate}
      if [[ -d $candidate/toolchains/llvm/prebuilt/$host/bin ]]; then
        ndk=$candidate
        break
      fi
    done < <(find "$android_sdk/ndk" -mindepth 1 -maxdepth 1 -type d 2> /dev/null | sort -rV)
    ndk=${ndk:-$newest}
  fi
  [[ -n $ndk && -d $ndk ]] ||
    fail "no NDK: set ANDROID_NDK_HOME, or install one under $android_sdk/ndk"
  echo "using the NDK at $ndk"
  ndk_bin=$ndk/toolchains/llvm/prebuilt/$host/bin
  if [[ ! -d $ndk_bin ]]; then
    local hint=
    [[ $host == linux-arm64 ]] && hint=": an arm64 Linux host needs NDK r31 or later"
    fail "the NDK at $ndk has no $host tools$hint"
  fi
  # NDK r31 beta 1's arm64 tools abort on a kernel with 16 KB pages (jemalloc). Without this probe
  # that surfaces as noise at the first clang call, deep in a cargo build. The group's own
  # redirection also hides the shell's report of the abort.
  if ! { "$ndk_bin/llvm-readelf" --version > /dev/null; } 2> /dev/null; then
    local page
    page=$(getconf PAGESIZE)
    if [[ $page != 4096 ]]; then
      fail "the NDK at $ndk cannot run its $host tools on this host's $page-byte pages:" \
        "build the AAR on another host"
    fi
    fail "the NDK at $ndk cannot run its $host tools"
  fi
  # The AAR's minimum, and so the clang every Android build here links with.
  min_sdk=$(catalog_version minSdk)
}

# Add a Rust target when rustup lacks it.
rust_target() {
  rustup target list --installed | grep -x "$1" > /dev/null || rustup target add "$1"
}

# The ABI directory Android loads a triple's library from.
abi_of() {
  case "$1" in
    aarch64-linux-android) echo arm64-v8a ;;
    x86_64-linux-android) echo x86_64 ;;
    *) fail "no Android ABI is built for $1" ;;
  esac
}

# Run `cargo <args>` for `triple`, linked by the minimum API's clang: `cargo_android <triple>
# build -p <crate> --release`.
cargo_android() {
  local triple=$1
  shift
  local upper lower clang
  upper=$(tr 'a-z-' 'A-Z_' <<< "$triple")
  lower=${triple//-/_}
  clang=$ndk_bin/$triple$min_sdk-clang
  [[ -x $clang ]] || fail "the NDK at $ndk has no $triple$min_sdk-clang"
  rust_target "$triple"
  # libsqlite3-sys builds SQLite for Android with `SQLITE_TEMP_STORE=3`, temporary storage always
  # in memory, and appends these flags after its own, so SQLite's default holds: files, under the
  # directory the process names. An export's sort then spills to disk rather than memory.
  (cd "$root" && env \
    "CARGO_TARGET_${upper}_LINKER=$clang" \
    "CARGO_TARGET_${upper}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384" \
    "CC_$lower=$clang" \
    "AR_$lower=$ndk_bin/llvm-ar" \
    "LIBSQLITE3_FLAGS=-USQLITE_TEMP_STORE -DSQLITE_TEMP_STORE=1" \
    cargo "$@" --target "$triple" --locked)
}

# A phone with 16 KB pages loads nothing whose `LOAD` segments are aligned to less, and Google
# Play requires the alignment.
check_pages() {
  local library=$1 align aligned=0
  while read -r align; do
    ((align >= 16384)) || fail "$library has a LOAD segment aligned to $align, not 16 KB"
    aligned=1
  done < <("$ndk_bin/llvm-readelf" -lW "$library" | awk '$1 == "LOAD" { print $NF }')
  ((aligned)) || fail "llvm-readelf found no LOAD segment in $library"
}
