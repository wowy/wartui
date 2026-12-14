#!/usr/bin/env bash
# BENCH ONLY (issue #641): choose the ATT MTU the C6 serves, 182, 247 or 251.
#
#   tools/ble-bench/arm.sh 247
#
# Rewrites ATT_MTU in crates/wartui-proto/src/ble.rs and TrouBLE's packet pool, 4 bytes over it, in
# firmware/p4-radio/.cargo/config.toml. Without an argument, prints both. Build the host and the P4
# again after it.
set -euo pipefail
cd "$(dirname "$0")/../.."

proto=crates/wartui-proto/src/ble.rs
pool=firmware/p4-radio/.cargo/config.toml

show() {
    grep -E '^pub const ATT_MTU: u16 = [0-9]+;$' "$proto"
    grep -E '^TROUBLE_HOST_DEFAULT_PACKET_POOL_MTU = "[0-9]+"$' "$pool"
}

case "${1-}" in
"") ;;
182 | 247 | 251)
    show >/dev/null # Both lines are there to rewrite.
    sed -i -E "s/^(pub const ATT_MTU: u16 = )[0-9]+;$/\1$1;/" "$proto"
    sed -i -E "s/^(TROUBLE_HOST_DEFAULT_PACKET_POOL_MTU = )\"[0-9]+\"$/\1\"$(($1 + 4))\"/" "$pool"
    ;;
*)
    echo "usage: $0 [182|247|251]" >&2
    exit 2
    ;;
esac
show
