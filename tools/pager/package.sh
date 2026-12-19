#!/usr/bin/env bash
# Package `wartui-pager` as a Pager payload: `<out-dir>/wartui-pager-payload-<version>.tar.gz`,
# which unpacks to `wartui/`, holding `payload.sh`, the binary and `licenses.txt`. The fonts are in
# the binary.
#
#   tools/pager/package.sh <binary> <out-dir>
#
# <binary> is the 32-bit MIPS build (`crates/wartui-pager/README.md` § "Installing").
#
# `licenses.txt` is `crates/wartui-pager/licenses.txt`, kept by hand, then the notices of the Rust
# crates the binary links, which `crates/wartui-ffi/package/licenses.sh --pager` writes. So
# packaging needs cargo-about 0.9.3, and fails when the notices cannot be written.
#
# The version is `WARTUI_RELEASE_TAG` when it is set and not empty, as `crates/wartui/build.rs`
# reads it: `v1.2.3`. Otherwise it is `git describe`'s long form against the last final tag:
# `v1.2.3-14-gdeec97b`, the commits since it, then the commit `build.rs` bakes into the binary. A
# build on a tag that is not packaged as a release keeps its `-0-g<commit>`, so it never passes for
# one. The version is stamped into the packaged `payload.sh`, whose checked-in copy keeps the
# placeholder.
set -euo pipefail

placeholder=@WARTUI_PAGER_VERSION@

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
payload=$root/crates/wartui-pager/payload/payload.sh
licenses=$root/crates/wartui-pager/licenses.txt

fail() {
  echo "$*" >&2
  exit 1
}

[[ $# -eq 2 ]] || fail "usage: tools/pager/package.sh <binary> <out-dir>"
binary=$1
out=$2
[[ -f $binary && -x $binary ]] || fail "$binary is not an executable file"

if [[ -n ${WARTUI_RELEASE_TAG:-} ]]; then
  version=$WARTUI_RELEASE_TAG
else
  # `--exclude '*-*'` skips the rc tags, as `release.yml`'s `verify` does.
  version=$(git -C "$root" describe --tags --long --match 'v*' --exclude '*-*' 2> /dev/null) \
    || fail "no release tag in reach of HEAD; fetch the tags: git fetch --tags"
fi

# A version holds no `/`, `&` or `\`, so the substitution needs no escaping.
count=$(grep -c "$placeholder" "$payload" || true)
[[ $count == 1 ]] || fail "$payload holds $placeholder on $count lines, not one"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

mkdir "$stage/wartui"
install -m 755 "$binary" "$stage/wartui/wartui-pager"
sed "s/$placeholder/$version/" "$payload" > "$stage/wartui/payload.sh"
chmod 755 "$stage/wartui/payload.sh"
if grep -q "$placeholder" "$stage/wartui/payload.sh"; then
  fail "the packaged payload.sh still holds $placeholder"
fi

# The app shows it from Settings on Home. Each step stands alone, so a failure stops the package.
"$root/crates/wartui-ffi/package/licenses.sh" --pager "$stage/rust-crates.txt"
cp "$licenses" "$stage/wartui/licenses.txt"
echo >> "$stage/wartui/licenses.txt"
cat "$stage/rust-crates.txt" >> "$stage/wartui/licenses.txt"
chmod 644 "$stage/wartui/licenses.txt"

mkdir -p "$out"
tarball=$out/wartui-pager-payload-$version.tar.gz
tar -C "$stage" -czf "$tarball" wartui
echo "$tarball"
tar -tvzf "$tarball"
