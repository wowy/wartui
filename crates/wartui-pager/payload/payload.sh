#!/bin/bash
# Title: wartui
# Description: Wardrive with a wartui bridge and its fleet, on the Pager's screen and buttons.
# Author: wowy
# Version: @WARTUI_PAGER_VERSION@
# Category: reconnaissance
#
# Runs `wartui-pager` from its payload directory. `tools/pager/package.sh` stamps the version
# above; `crates/wartui-pager/README.md` is the manual.
#
# The firmware runs this under bash, from a copy in /tmp, in a process group of its own. Its stop
# sends SIGINT to the group, then SIGKILL about a second later (`docs/pager-findings.md`
# § "Payloads"). The app commits its last batch only when it exits, so it is stopped with a
# signal it catches and never with `kill -9`.

# A payload starts with neither.
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
export HOME=/root

dir=${_PAYLOAD_HOME:-}
if [ -z "$dir" ]; then
  for candidate in /root/payloads/user/reconnaissance/wartui \
    /mmc/root/payloads/user/reconnaissance/wartui; do
    if [ -f "$candidate/wartui-pager" ]; then
      dir=$candidate
      break
    fi
  done
fi
if [ -z "$dir" ] || ! cd "$dir" || [ ! -f wartui-pager ]; then
  ERROR_DIALOG "wartui-pager is missing from the payload's directory"
  exit 1
fi
# A zip install drops the bit.
chmod +x ./wartui-pager

# Two copies would fight over the screen and the bridge's port. The lock holds the app's PID, not
# this shell's: a stop that overruns the second kills the shell before its EXIT trap, and leaves
# the lock behind. A lock whose PID is gone is taken over.
lock=/tmp/wartui-pager.lock
if ! mkdir "$lock" 2>/dev/null; then
  held=$(cat "$lock/pid" 2>/dev/null)
  if [ -n "$held" ] && kill -0 "$held" 2>/dev/null; then
    ERROR_DIALOG "wartui is already running"
    exit 1
  fi
fi
echo $$ > "$lock/pid"

UI_TAKEOVER
# The app leaves the screen to this script.
export PAGERCTL_EXTERNAL_TAKEOVER=1

# `UI_RELEASE` and `LED` are bash scripts of about 0.35 s each. In a session of their own, the
# SIGKILL to this group does not cut them short (`docs/pager-findings.md` § "`wartui-pager` over
# USB"). The app sends no `LED FINISH` on a signal, leaving it to this; after an exit of its own
# the app has sent one already, and the repeat is harmless.
trap 'rm -rf "$lock"; setsid sh -c "UI_RELEASE; LED FINISH" >/dev/null 2>&1 </dev/null &' EXIT

./wartui-pager &
pid=$!
echo "$pid" > "$lock/pid"

# The group's SIGINT reaches the app too; TERM covers a stop sent to this shell alone.
trap 'kill -TERM "$pid" 2>/dev/null' INT TERM

# A trap ends the first `wait`, so the second waits for the app to stop. An app that exits on its
# own is reaped by the first, and a second `wait` on it returns 127.
wait "$pid"
status=$?
if kill -0 "$pid" 2>/dev/null; then
  wait "$pid"
  status=$?
fi
exit "$status"
