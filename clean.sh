#!/usr/bin/env bash
# Remove every cargo build directory: the host workspace's, then each firmware crate's, which
# keeps its own because the root workspace excludes `firmware/`.
#
#   ./clean.sh
set -euo pipefail

root=$(cd "$(dirname "$0")" && pwd)

echo "cargo clean: ."
(cd "$root" && cargo clean)

for dir in "$root"/firmware/*/; do
    [[ -f "$dir/Cargo.toml" ]] || continue      # p4-c6-loader is ESP-IDF C
    echo "cargo clean: firmware/$(basename "$dir")"
    (cd "$dir" && cargo clean)
done
