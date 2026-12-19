#!/usr/bin/env bash
# Write the license notices of the crates `wartui-ffi` links into the phone apps, as plain text:
# an entry per license text, naming the crates it covers. `about.toml` says which crates and
# licenses count, and `about.hbs` lays the file out. `build.sh` runs it, and CI runs it on every
# push and PR.
#
#   crates/wartui-ffi/package/licenses.sh [--pager] OUT_FILE
#
# `--pager` writes the notices of the crates `wartui-pager` links instead, for its 32-bit MIPS
# target, laid out by `about-pager.hbs` under the same `about.toml`: the Pager links aws-lc-rs
# through rustls too. `tools/pager/package.sh` runs it.
#
# It fails when a crate's license is not in `about.toml`'s `accepted`, cannot be determined, or no
# longer matches its clarification. The same lockfile gives the same bytes. With
# `GITHUB_STEP_SUMMARY` set, it adds each license and its number of crates to the run's summary.
set -euo pipefail

# The cargo-about release this is written for. CI installs the same one in `wartui.yml` (twice),
# `bindings.yml`, `.github/actions/android-binding` and `release.yml`: change all six together.
cargo_about_version=0.9.3
install="cargo install --locked --features cli cargo-about@$cargo_about_version"

pager=false
if (($# == 2)) && [[ $1 == --pager ]]; then
  pager=true
  shift
fi
if (($# != 1)) || [[ $1 == --pager ]]; then
  echo "usage: $0 [--pager] OUT_FILE" >&2
  exit 2
fi
out=$1
[[ $out == /* ]] || out=$PWD/$out

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../../.." && pwd)

# What the notices cover: the crate whose graph is read, any target that overrides `about.toml`'s,
# the template, and how the run's summary names them.
if $pager; then
  manifest=crates/wartui-pager/Cargo.toml
  target=(--target mipsel-unknown-linux-musl)
  template=$here/about-pager.hbs
  links='`wartui-pager` links \(.) crates on the Pager.'
else
  manifest=crates/wartui-ffi/Cargo.toml
  target=()
  template=$here/about.hbs
  links='`wartui-ffi` links \(.) crates on the phones.'
fi

fail() {
  echo "$*" >&2
  exit 1
}

found=$(cargo about --version 2> /dev/null) ||
  fail "the license notices need cargo-about $cargo_about_version: $install"
[[ $found == "cargo-about $cargo_about_version" ]] ||
  fail "the license notices need cargo-about $cargo_about_version, not ${found#cargo-about }:" \
    "$install"

cd "$root"

# cargo-about runs frozen, so it reads only what each crate packages and asks no other host,
# such as a crate's git repository, for a license file. The crates are fetched first.
cargo fetch --locked

rendered=$(mktemp)
log=$(mktemp)
trap 'rm -f "$rendered" "$log"' EXIT

# A clarification in `about.toml` whose checksum no longer matches is only a warning to
# cargo-about, which then ships the harvested text without the copyright lines the clarification
# kept. So is configuration for a crate gone from the tree. Either fails the notices. Only
# cargo-about's own lines count, not cargo's: its logger writes `<UTC time> [WARN] …`, the level
# colored even into a file, and the second is a diagnostic of its own.
esc=$'\e'
own_warning="^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z \[(${esc}\[[0-9;]*m)?(WARN|ERROR)(${esc}\[[0-9;]*m)?\] "
own_warning+="|^warning: config found for a crate not present in the graph"
about() {
  local status=0
  cargo about generate --frozen --fail -c "$here/about.toml" \
    -m "$manifest" ${target[@]+"${target[@]}"} "$@" 2> "$log" || status=$?
  cat "$log" >&2
  ((status == 0)) || fail "cargo-about found a license it cannot ship (above)"
  if grep -Eq "$own_warning" "$log"; then
    fail "cargo-about warned (above): update about.toml before the notices ship"
  fi
}

about "$template" -o "$rendered"

# Crates package their files with CRLF line ends, trailing spaces and runs of blank lines. They
# are evened out here, so a blank line in the file is always one empty line: an app splits the
# file into blocks there.
LC_ALL=C tr -d '\r' < "$rendered" | LC_ALL=C sed 's/[[:space:]]*$//' | cat -s > "$out"

if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then
  # Each crate under each license it ships, counted once however many texts it ships.
  json=$(about --format json)
  {
    echo "### Rust crates' licenses"
    echo
    jq -r '[.licenses[].used_by[].crate | "\(.name) \(.version)"] | unique | length
      | "'"$links"'"' <<< "$json"
    echo
    echo "| License | Crates |"
    echo "|---|---|"
    jq -r '
      [.licenses[] | .id as $id | .used_by[] | {id: $id, crate: "\(.crate.name) \(.crate.version)"}]
      | group_by(.id)
      | map({id: .[0].id, crates: (map(.crate) | unique | length)})
      | sort_by(-.crates, .id)[]
      | "| \(.id) | \(.crates) |"' <<< "$json"
  } >> "$GITHUB_STEP_SUMMARY"
fi

echo "OK licenses: $out"
