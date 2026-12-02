#!/usr/bin/env bash
# Remove every cargo `target/` directory: the host workspace's, then each firmware crate's, which
# keeps its own because the root workspace excludes `firmware/`. Other build outputs stay:
# firmware/p4-c6-loader's ESP-IDF build and the phone packaging under crates/wartui-ffi.
#
#   ./clean.sh
#
# A crate that fails to clean is reported and the rest still run; the exit status is non-zero if
# any failed.
set -uo pipefail

root=$(cd "$(dirname "$0")" && pwd)
failed=()

clean() {
    echo "cargo clean: $1"
    (cd "$root/$1" && cargo clean) || failed+=("$1")
}

clean .
for dir in "$root"/firmware/*/; do
    [[ -f "$dir/Cargo.toml" ]] || continue      # p4-c6-loader is ESP-IDF C
    clean "firmware/$(basename "$dir")"
done

if ((${#failed[@]})); then
    echo "cargo clean failed in: ${failed[*]}" >&2
    exit 1
fi
