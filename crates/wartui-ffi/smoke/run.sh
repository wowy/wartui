#!/usr/bin/env bash
# The binding's smoke tests: build the library, generate its Kotlin and Swift bindings, and run a
# program in each language that captures through it.
#
#   crates/wartui-ffi/smoke/run.sh [kotlin|all] [GRADLE_OPTION...]    # default all
#   crates/wartui-ffi/smoke/run.sh swift
#
# Prints `OK <language>` for each that passes, and exits non-zero on any failure, a Gradle option
# that keeps the Kotlin program from running included. Needs `java` for Kotlin, a JDK that Gradle
# runs on, and `swiftc` 6.4 or later for Swift. What it makes stays under `target/ffi-smoke/`, except
# Gradle's report of a checksum that fails, which goes in `smoke/kotlin/build/`.
set -euo pipefail

which=${1:-all}
shift $(($# > 0))
gradle_options=("$@")
usage() {
  echo "usage: $0 [kotlin|all] [GRADLE_OPTION...]" >&2
  echo "       $0 swift" >&2
  exit 2
}
case "$which" in
  kotlin | all) ;;
  swift) (($# == 0)) || usage ;;
  *) usage ;;
esac

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../../.." && pwd)
# Cargo reads a relative `CARGO_TARGET_DIR` against the directory it runs in, the root.
target=${CARGO_TARGET_DIR:-target}
[[ $target == /* ]] || target=$root/$target
out=$target/ffi-smoke

case "$(uname -s)" in
  Darwin) library=$target/debug/libwartui_ffi.dylib ;;
  Linux) library=$target/debug/libwartui_ffi.so ;;
  *)
    echo "the smoke tests run on macOS and Linux" >&2
    exit 1
    ;;
esac

# What each language needs on PATH, named when missing.
need() {
  local missing=()
  for tool in "$@"; do
    command -v "$tool" > /dev/null || missing+=("$tool")
  done
  if ((${#missing[@]})); then
    echo "the $which smoke test needs ${missing[*]} on PATH" >&2
    exit 1
  fi
}

case "$which" in
  kotlin) need cargo java ;;
  swift) need cargo swiftc ;;
  all) need cargo java swiftc ;;
esac

(cd "$root" && cargo build -p wartui-ffi --features testing --locked)
(cd "$root" && cargo build -p wartui-bindgen --locked)
bindgen=$target/debug/uniffi-bindgen

# Generate `language`'s binding from the built library into `target/ffi-smoke/<language>/`.
generate() {
  local language=$1
  rm -rf "$out/$language"
  (cd "$root" && "$bindgen" generate --library "$library" --language "$language" \
    --out-dir "$out/$language" --no-format)
}

# Gradle compiles the binding and the program with the Kotlin `android/` builds with, and runs them.
# Its caches for this build would otherwise land beside the source. Gradle also succeeds when an
# option such as `--dry-run` skips the program, so the `run` task leaves a file once it has passed.
kotlin() {
  local passed=$out/kotlin-passed
  rm -f "$passed"
  generate kotlin
  "$root/android/gradlew" --project-dir "$here/kotlin" --project-cache-dir "$out/gradle" \
    -Pkotlin.project.persistent.dir="$out/kotlin-state" \
    -Psmoke.out="$out" -Psmoke.library="$(dirname "$library")" \
    ${gradle_options[@]+"${gradle_options[@]}"} run
  if [[ ! -f $passed ]]; then
    echo "Gradle succeeded without running the Kotlin smoke test" >&2
    exit 1
  fi
  echo "OK kotlin"
}

# The Swift written here needs Swift 6.4 and compiles in the Swift 6 language mode. The generated
# binding compiles in that mode too, and keeps UniFFI's own checks for older compilers.
swift_is_new_enough() {
  local numbers='s/.*Swift version \([0-9][0-9]*\)\.\([0-9][0-9]*\).*/\1 \2/p'
  local major minor
  read -r major minor <<< "$(swiftc --version 2> /dev/null | sed -n "$numbers" | head -n 1)"
  if [[ -z ${major:-} || -z ${minor:-} ]]; then
    echo "could not read swiftc's version; the Swift smoke test needs Swift 6.4 or later" >&2
    exit 1
  fi
  if ((major < 6 || (major == 6 && minor < 4))); then
    echo "the Swift smoke test needs Swift 6.4 or later; swiftc is $major.$minor" >&2
    exit 1
  fi
}

swift() {
  swift_is_new_enough
  generate swift
  local dir
  dir=$(dirname "$library")
  swiftc -swift-version 6 -I "$out/swift" \
    -Xcc -fmodule-map-file="$out/swift/WartuiCoreFFI.modulemap" \
    -L "$dir" -lwartui_ffi -Xlinker -rpath -Xlinker "$dir" \
    -o "$out/swift/smoke" "$out/swift/WartuiCore.swift" "$here/swift/main.swift"
  "$out/swift/smoke"
  echo "OK swift"
}

case "$which" in
  kotlin) kotlin ;;
  swift) swift ;;
  all)
    kotlin
    swift
    ;;
esac
