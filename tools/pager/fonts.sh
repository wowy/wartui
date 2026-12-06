#!/usr/bin/env bash
# Build the Pager's font atlas, `crates/wartui-pager/fonts/JetBrainsMono-Bold.fatlas`, and copy
# the font's license beside it.
#
#   tools/pager/fonts.sh
#
# It downloads JetBrains Mono at a pinned release, checks the archive's SHA-256, and renders the
# Bold face with `pagerctl-assetgen` at the sizes `crates/wartui-pager/src/fonts.rs` names, for
# the landscape rotation only. Change the sizes here and there together. The atlas is committed,
# so a build needs neither this script nor FreeType.
#
# Needs curl, unzip, sha256sum, and `pagerctl-assetgen` on PATH, which needs FreeType 2.14 or
# later on the computer:
#
#   cargo install pagerctl-assetgen --version 0.1.3 --locked
set -euo pipefail

version=2.304
sha256=6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf
sizes=12,16,20,64

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
out=$root/crates/wartui-pager/fonts

fail() {
  echo "$*" >&2
  exit 1
}

for tool in curl unzip sha256sum pagerctl-assetgen; do
  command -v "$tool" > /dev/null || fail "tools/pager/fonts.sh needs $tool on PATH"
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

zip=$work/JetBrainsMono-$version.zip
curl -sSfL -o "$zip" \
  "https://github.com/JetBrains/JetBrainsMono/releases/download/v$version/JetBrainsMono-$version.zip"
echo "$sha256  $zip" | sha256sum -c --quiet - || fail "JetBrainsMono-$version.zip has another SHA-256"

# Only the face the Pager draws, and its license, so the generator sees one font.
mkdir "$work/font"
unzip -q -j "$zip" fonts/ttf/JetBrainsMono-Bold.ttf OFL.txt -d "$work/font"
pagerctl-assetgen --root "$work/font" fonts --rot 270 --sizes "$sizes"

mkdir -p "$out"
cp "$work/font/JetBrainsMono-Bold.fatlas" "$work/font/OFL.txt" "$out/"
echo "wrote $out/JetBrainsMono-Bold.fatlas and $out/OFL.txt"
