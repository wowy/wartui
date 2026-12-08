#!/usr/bin/env bash
# Render every Compose `@Preview` in the phone app to a PNG, with no device: the kit's gallery and
# each component's previews, for review. The PNGs are not golden files and are not committed.
#
#   tools/android/previews.sh OUT_DIR
#
# It needs the `android` CLI on `PATH` and an Android SDK (`ANDROID_HOME`, else the platform's
# default directory). The CLI builds the app through Gradle, then renders each preview into
# OUT_DIR, under its class's package path.
set -euo pipefail

fail() {
  echo "previews.sh: $*" >&2
  exit 1
}

[[ $# -eq 1 ]] || fail "usage: tools/android/previews.sh OUT_DIR"
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)

command -v android > /dev/null || fail "no android CLI on PATH"
case "$(uname -s)" in
  Darwin) export ANDROID_HOME=${ANDROID_HOME:-$HOME/Library/Android/sdk} ;;
  Linux) export ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk} ;;
  *) fail "the Android build runs on macOS and Linux" ;;
esac
[[ -d $ANDROID_HOME ]] || fail "no Android SDK at $ANDROID_HOME: set ANDROID_HOME"

cd "$root/android"
# `render` takes the previews by name, so list them first.
previews=()
while IFS= read -r preview; do
  previews+=(--fqn "$preview")
done < <(android preview list app --format json | sed -n 's/.*"methodFqn": *"\([^"]*\)".*/\1/p')
((${#previews[@]})) || fail "android preview list found no preview in :app"

android preview render app --output "$out" "${previews[@]}"
echo "rendered $((${#previews[@]} / 2)) previews into $out"
