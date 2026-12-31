#!/usr/bin/env bash
# A headless API 33 x86_64 emulator on an `ubuntu-latest` runner, for `connectedAndroidTest`.
#
#   emulator.sh start   install and boot it in the background, and return at once
#   emulator.sh wait    wait until it has booted, and fail if it ended first
#
# The two are apart so the job builds the binding in between: neither needs the other, and each
# takes over a minute. Both write to `$RUNNER_TEMP/emulator.log`, which the workflow shows when the
# job fails.
#
# API 33 is the app's and the AAR's minimum, and x86_64 is what the runner emulates.

set -euo pipefail

image="system-images;android-33;default;x86_64"
log=$RUNNER_TEMP/emulator.log
pid_file=$RUNNER_TEMP/emulator.pid
# One directory named for both, since `avdmanager` and the emulator do not agree on a default.
export ANDROID_AVD_HOME=$RUNNER_TEMP/avd

install_and_run() {
  local tools=$ANDROID_HOME/cmdline-tools/latest/bin
  mkdir -p "$ANDROID_AVD_HOME"
  # `yes` ends on a broken pipe, which `pipefail` would take for a failure.
  (yes || true) | "$tools/sdkmanager" --licenses > /dev/null
  # The download sometimes ends early ("Premature EOF"); a second try gets through. Its progress
  # bar is hundreds of lines, so only its errors are kept.
  for try in 1 2 3; do
    "$tools/sdkmanager" emulator platform-tools "$image" > /dev/null && break
    if [[ $try == 3 ]]; then
      echo "the emulator did not install in 3 tries"
      exit 1
    fi
    echo "the install failed; trying again in 15 s"
    sleep 15
  done
  echo no | "$tools/avdmanager" create avd --name api33 --package "$image"
  echo "[$(date -u +%H:%M:%S)] installed"
  exec "$ANDROID_HOME/emulator/emulator" -avd api33 -no-window -no-audio -no-boot-anim -no-snapshot
}

wait_for_boot() {
  local pid adb=$ANDROID_HOME/platform-tools/adb
  pid=$(< "$pid_file")
  for _ in $(seq 300); do
    if ! kill -0 "$pid" 2> /dev/null; then
      echo "the emulator ended before it booted; its log is below, in its own step" >&2
      exit 1
    fi
    # `adb` is part of the install, so it may not be there yet.
    if [[ $("$adb" shell getprop sys.boot_completed 2> /dev/null | tr -d '\r') == 1 ]]; then
      echo "booted"
      return
    fi
    sleep 2
  done
  echo "the emulator did not boot within 10 minutes" >&2
  exit 1
}

case ${1:-} in
  start)
    nohup "$0" run > "$log" 2>&1 < /dev/null &
    echo $! > "$pid_file"
    ;;
  run) install_and_run ;;
  wait) wait_for_boot ;;
  *)
    echo "usage: emulator.sh start|wait" >&2
    exit 2
    ;;
esac
