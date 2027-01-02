#!/usr/bin/env bash
# Draw every fixture screen of the iOS app to a PNG, at the three widths a screen is designed at,
# for review. The PNGs are not golden files and are not committed.
#
#   tools/ios/previews.sh [--app PATH] OUT_DIR [FIXTURE...]
#
# With fixtures named it draws those alone. Each takes 10 seconds.
#
# Without `--app` it builds the Debug app for a simulator first, against the binding that
# `crates/wartui-ffi/package/build.sh ios` places. With it, it draws the `Wartui.app` named, which
# must be a Debug build: a Release one has no fixtures.
#
# Each PNG is `OUT_DIR/<device>/<fixture>.png`. The devices are an iPhone 17 (402 pt wide), an
# iPhone 13 mini (375 pt) and an iPad mini (744 pt), as simulators named `wartui-previews-<device>`
# on the newest iOS runtime. It creates the ones that are missing and keeps them for the next run.
# It shuts down the ones it booted.
set -euo pipefail

# A debug build's fixtures, by the names `Fixture` gives them
# (`ios/Wartui/Gallery/Fixture.swift`). `ios/WartuiTests/FixtureTests.swift` reads this list and
# fails when the two differ.
fixtures=(
  gallery-colors
  gallery-type
  gallery-styles
  gallery-chart-2d
  gallery-chart-3d
  shell-device
  shell-scan
  shell-map
  shell-captures
  shell-settings
  device-paired
  device-connecting
  device-problem
  device-notice
  device-simulated
  device-connected
  device-sky
  device-node
  device-settings
  device-settings-changed
  device-settings-forget
  scan-idle
  scan-waiting
  scan-running
  scan-running-wifi
  scan-link-down
  scan-stopping
  scan-summary
  scan-list-unreadable
  settings-list-unreadable
  settings-new-list
)

# Each device's short name, and its type under `com.apple.CoreSimulator.SimDeviceType`.
devices=(
  iphone-17:iPhone-17
  iphone-13-mini:iPhone-13-mini
  ipad-mini:iPad-mini-A20-Pro
)

fail() {
  echo "previews.sh: $*" >&2
  exit 1
}

usage="usage: tools/ios/previews.sh [--app PATH] OUT_DIR [FIXTURE...]"
app=
if [[ ${1:-} == --app ]]; then
  [[ $# -ge 2 ]] || fail "$usage"
  app=$2
  shift 2
fi
[[ $# -ge 1 && $1 != -* ]] || fail "$usage"
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
shift
for name in "$@"; do
  [[ " ${fixtures[*]} " == *" $name "* ]] || fail "no fixture $name"
done
if [[ $# -gt 0 ]]; then fixtures=("$@"); fi
command -v jq > /dev/null || fail "no jq on PATH"

work=$(mktemp -d)
booted=()
clean_up() {
  # `${booted[@]+…}`: macOS's bash 3.2 calls an empty array unset under `set -u`.
  for simulator in ${booted[@]+"${booted[@]}"}; do
    xcrun simctl shutdown "$simulator" || true
  done
  rm -rf "$work"
}
trap clean_up EXIT

# The newest regular iOS runtime. A device-specific one, such as `iOS-27-2-iPhone19-4`, holds no
# device drawn here.
runtimes=$(xcrun simctl list runtimes available -j)
runtime=$(jq -r --arg re '^com\.apple\.CoreSimulator\.SimRuntime\.iOS-[0-9]+(-[0-9]+)*$' \
  '[.runtimes[] | select(.identifier | test($re))]
    | sort_by(.version | split(".") | map(tonumber)) | last | .identifier // empty' \
  <<< "$runtimes")
[[ -n $runtime ]] || fail "no iOS simulator runtime is installed"

# Checked for every device before the build, which takes minutes.
for device in "${devices[@]}"; do
  type=com.apple.CoreSimulator.SimDeviceType.${device#*:}
  jq -e --arg runtime "$runtime" --arg type "$type" \
    '.runtimes[] | select(.identifier == $runtime) | .supportedDeviceTypes
      | any(.identifier == $type)' <<< "$runtimes" > /dev/null \
    || fail "${runtime##*.} has no device type $type: install a runtime that does, or change" \
      "the devices in this script"
done

if [[ -z $app ]]; then
  echo "building the app"
  # arm64 alone: the generic destination also builds for an Intel simulator, and the XCFramework
  # holds no library for one.
  xcodebuild build -quiet -project "$root/ios/Wartui.xcodeproj" -scheme Wartui \
    -configuration Debug -destination 'generic/platform=iOS Simulator' \
    -derivedDataPath "$work/derived" ARCHS=arm64
  app=$work/derived/Build/Products/Debug-iphonesimulator/Wartui.app
fi
[[ -d $app ]] || fail "no app at $app"
# Read from the app, since a developer's `Local.xcconfig` may give it another.
bundle=$(plutil -extract CFBundleIdentifier raw "$app/Info.plist")

# Draw every fixture wanted on the simulator `$2`, into `$out/$1`.
draw() {
  local name=$1 simulator=$2 fixture png launched
  mkdir -p "$out/$name"
  for fixture in "${fixtures[@]}"; do
    png=$out/$name/$fixture.png
    rm -f "$png"
    launched=$(xcrun simctl launch --terminate-running-process "$simulator" "$bundle" \
      -WartuiFixture "$fixture")
    # `simctl launch` returns once the process starts, and nothing says when its first screen is
    # drawn, so the wait is a fixed one. The first 3D chart after a boot takes the longest.
    sleep 10
    # `simctl launch` prints `<bundle>: <pid>`, a process of this Mac. An app that has stopped
    # leaves the home screen to be drawn.
    kill -0 "${launched##* }" 2> /dev/null || fail "the app stopped while it drew $fixture on $name"
    xcrun simctl io "$simulator" screenshot "$png" 2> /dev/null || true
    [[ -s $png ]] || fail "no PNG of $fixture on $name"
    echo "OK $png"
  done
  xcrun simctl terminate "$simulator" "$bundle"
  xcrun simctl status_bar "$simulator" clear
}

simulators=()
for device in "${devices[@]}"; do
  name=${device%%:*}
  type=com.apple.CoreSimulator.SimDeviceType.${device#*:}
  found=$(xcrun simctl list devices available -j | jq -r --arg runtime "$runtime" \
    --arg name "wartui-previews-$name" \
    '[.devices[$runtime][]? | select(.name == $name)] | first // empty | "\(.udid) \(.state)"')
  if [[ -z $found ]]; then
    found="$(xcrun simctl create "wartui-previews-$name" "$type" "$runtime") Shutdown"
  fi
  simulator=${found%% *}
  if [[ ${found#* } != Booted ]]; then
    booted+=("$simulator")
    xcrun simctl bootstatus "$simulator" -b > /dev/null
  fi

  xcrun simctl status_bar "$simulator" override --time 9:41 --batteryState discharging \
    --batteryLevel 100 --wifiBars 3 --cellularMode active --cellularBars 4
  xcrun simctl install "$simulator" "$app"
  simulators+=("$name $simulator")
done

# At once, since each mostly waits, and only when all have booted, which would slow a first screen.
drawing=()
for entry in "${simulators[@]}"; do
  draw "${entry% *}" "${entry#* }" &
  drawing+=($!)
done
failed=0
for job in "${drawing[@]}"; do wait "$job" || failed=1; done
[[ $failed -eq 0 ]]
