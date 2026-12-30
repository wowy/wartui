#!/usr/bin/env bash
# Clean every build's output with that build's own clean command, then empty sccache's cache, the
# one step that reaches outside this tree:
#
# - `cargo clean` removes each `target/`: the host workspace's, then each firmware crate's, which
#   keeps its own because the root workspace excludes `firmware/`. A firmware crate cleans with
#   `CARGO_TARGET_DIR` and `RUSTUP_TOOLCHAIN` unset, so its own pins apply.
# - `idf.py fullclean` removes firmware/p4-c6-loader's `build/`, when it exists. It needs ESP-IDF
#   exported.
# - `./gradlew --no-daemon clean` removes each `build/` under android/ and each module's
#   `generated/`, which its clean task names. With neither `ANDROID_HOME` nor
#   `ANDROID_SDK_ROOT` set, `ANDROID_HOME` defaults to the SDK's usual directory.
# - `rm` removes crates/wartui-ffi/smoke/kotlin's `build/`, where Gradle reports a checksum that
#   fails. The rest of that build's output is under `target/`.
# - `swift package clean` empties crates/wartui-ffi/swift's `.build/`, the editor's `index-build/`
#   included, when it holds a directory. `.build/` itself stays with SwiftPM's `CACHEDIR.TAG` in it.
# - sccache's local disk cache is emptied, when sccache is on PATH. sccache has no command that
#   empties it, so its server is stopped and the entries in the directory that
#   `sccache --show-stats` names are deleted; the next build starts the server again. The cache
#   and its server are shared by every Rust project on the machine, so they all lose their cached
#   builds, and a build running elsewhere while this runs fails: run it with the machine idle.
#
# What stays, because no build tool's clean removes it: the loader's `sdkconfig` and the
# `main/c6-loader.bin` that espflash wrote, the xcframework, `Sources/WartuiCore/WartuiCore.swift`,
# `Sources/WartuiCore/Resources/` and ios/Config/Build.xcconfig that package/build.sh wrote, the
# iOS app's build, which Xcode keeps outside this tree, android/.gradle/,
# android/.kotlin/, the same two under crates/wartui-ffi/smoke/kotlin/, and
# crates/wartui-ffi/swift/.swiftpm/. The loader's `managed_components/` may stay too: whether
# fullclean removes it is unverified.
#
#   ./clean.sh
#
# A step that fails, or whose tool is missing, is reported and the rest still run; the exit status
# is non-zero if any failed.
set -uo pipefail

root=$(cd "$(dirname "$0")" && pwd)
failed=()

# step <label> <dir> <command...>: run the command in `$root/<dir>`, recording <label> on failure.
step() {
    local label=$1 dir=$2
    shift 2
    echo "clean: $label"
    if [[ $1 == ./gradlew ]]; then
        if [[ ! -x "$root/$dir/$1" ]]; then
            echo "$label: no $1 in $dir" >&2
            failed+=("$label")
            return
        fi
    elif ! command -v "$1" > /dev/null; then
        echo "$label: $1 is not on PATH" >&2
        failed+=("$label")
        return
    fi
    (cd "$root/$dir" && "$@") || failed+=("$label")
}

step . . cargo clean
for dir in "$root"/firmware/*/; do
    [[ -f "$dir/Cargo.toml" ]] || continue      # p4-c6-loader is ESP-IDF C
    name="firmware/$(basename "$dir")"
    step "$name" "$name" env -u CARGO_TARGET_DIR -u RUSTUP_TOOLCHAIN cargo clean
done

loader=firmware/p4-c6-loader
if [[ -d $root/$loader/build ]]; then
    step "$loader" "$loader" idf.py fullclean
fi

android=android
built=false
for out in build app/build wartui-core/build wartui-core/generated; do
    [[ -d $root/$android/$out ]] && built=true
done
if $built; then
    # AGP needs the SDK to configure the build; the same default as find_ndk in tools/android/ndk.sh.
    if [[ -z ${ANDROID_HOME:-} && -z ${ANDROID_SDK_ROOT:-} ]]; then
        case "$(uname -s)" in
            Darwin) export ANDROID_HOME=$HOME/Library/Android/sdk ;;
            Linux) export ANDROID_HOME=$HOME/Android/Sdk ;;
        esac
    fi
    step "$android" "$android" ./gradlew --no-daemon clean
fi

smoke=crates/wartui-ffi/smoke/kotlin
if [[ -d $root/$smoke/build ]]; then
    step "$smoke" "$smoke" rm -rf build
fi

swift=crates/wartui-ffi/swift
# A cleaned `.build/` holds only files, so a directory there means something to clean.
if find "$root/$swift/.build" -mindepth 1 -maxdepth 1 -type d 2> /dev/null | grep -q .; then
    step "$swift" "$swift" swift package clean
fi

# clean_sccache: empty the local disk cache that the stats name, which follows SCCACHE_DIR and
# sccache's config file. A cache elsewhere than local disk, such as a bucket, is left alone.
clean_sccache() {
    local dir out
    if ! dir=$(sccache --show-stats | sed -n 's/^Cache location *Local disk: "\(.*\)"$/\1/p'); then
        echo "sccache: --show-stats failed" >&2
        return 1
    fi
    if [[ -z $dir ]]; then
        echo "sccache: no local disk cache in its stats" >&2
        return 1
    fi
    [[ -d $dir ]] || return 0
    # sccache tags the directory it caches in. Without the tag, the path is not a cache to empty.
    if ! grep -q 'created by sccache' "$dir/CACHEDIR.TAG" 2> /dev/null; then
        echo "sccache: $dir has no sccache CACHEDIR.TAG, so it is left alone" >&2
        return 1
    fi
    # A server that isn't running can't be stopped, which is fine: nothing then holds the cache.
    # Any other failure leaves the server running over the cache, so nothing is deleted.
    if ! out=$(sccache --stop-server 2>&1) && [[ $out != *"couldn't connect to server"* ]]; then
        echo "$out" >&2
        return 1
    fi
    # Only sccache's own entries, the hash-prefix directories and the preprocessor cache, go: a
    # cache pointed at a shared directory such as ~/.cache leaves everything else there alone.
    rm -rf -- "$dir"/[0-9a-f] "$dir/preprocessor"
}

if command -v sccache > /dev/null; then
    step sccache . clean_sccache
fi

if ((${#failed[@]})); then
    echo "clean failed in: ${failed[*]}" >&2
    exit 1
fi
