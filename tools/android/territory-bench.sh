#!/usr/bin/env bash
# Measures the Map tab's territory overlay on a phone running the bench build
# (android/README.md § "A bench build"): it drives the camera, samples memory unless -M, and
# collects the app's `wartui-bench` lines and the library's territory timing lines.
#
# Run it over the grid basemap (`streets on the map` off), which loads no tiles, so a rendered
# frame waits on the territories alone. Run it with no WDGWars key set. The stored cells still draw, and nothing is fetched: a camera
# that rests over a tile never stored asks the site for it, whatever the refresh setting.
#
# It never takes or writes a coordinate. Place the camera first:
#   adb -s SERIAL shell am start -n racing.deadbear.wartui/.MainActivity \
#     --ef lat <lat> --ef lon <lon> --ef zoom <zoom> --ez overlay true
set -euo pipefail

readonly PKG=racing.deadbear.wartui
readonly ACTIVITY="$PKG/.MainActivity"

usage() {
    cat >&2 <<'EOF'
usage: territory-bench.sh -s SERIAL -o OUTDIR [-m pans|zoom|idle] [-n COUNT] [-d DURATION_MS] [-z OUT:IN] [-M]

  -s SERIAL       the phone, as `adb devices` lists it
  -o OUTDIR       where gfxinfo.txt, bench.log and, unless -M, meminfo.csv go; made if absent
  -m pans         COUNT swipes of 40% of the screen's short side, alternating left, right,
                  up and down, each followed by a pause long enough for the camera to idle
  -m zoom         COUNT sweeps from the camera's zoom in to IN and back out to OUT, each over
                  DURATION_MS
  -m idle         nothing for DURATION_MS while you pinch and pan by hand
  -n COUNT        swipes or sweeps (default 8)
  -d DURATION_MS  a sweep's length, or the idle run's (default 3000)
  -z OUT:IN       the zooms a sweep goes between (default 6:12)
  -M              sample no memory: `dumpsys meminfo` four times a second disturbs frame times,
                  so a frame run goes without it
EOF
    exit 2
}

serial=""
out=""
mode=pans
count=8
duration=3000
zooms=6:12
memory=1
while getopts "s:o:m:n:d:z:Mh" opt; do
    case "$opt" in
        s) serial=$OPTARG ;;
        o) out=$OPTARG ;;
        m) mode=$OPTARG ;;
        n) count=$OPTARG ;;
        d) duration=$OPTARG ;;
        z) zooms=$OPTARG ;;
        M) memory=0 ;;
        *) usage ;;
    esac
done
[[ -n "$serial" && -n "$out" ]] || usage
case "$mode" in pans | zoom | idle) ;; *) usage ;; esac
[[ "$count" =~ ^[0-9]+$ && "$duration" =~ ^[0-9]+$ ]] || usage
[[ "$zooms" =~ ^[0-9.]+:[0-9.]+$ ]] || usage
zoom_out=${zooms%%:*}
zoom_in=${zooms##*:}

mkdir -p "$out"

dev() { adb -s "$serial" "$@"; }

# Seconds, to a hundredth, from milliseconds.
seconds() { awk -v ms="$1" 'BEGIN { printf "%.2f", ms / 1000 }'; }

# Long enough after a gesture for the camera to idle and the rest's read to land.
readonly SETTLE_S=2

# The screen as it is held now: `wm size` gives the natural orientation.
size=$(dev shell wm size | tr -d '\r' | awk '{ print $NF }' | tail -n 1)
width=${size%x*}
height=${size#*x}
rotation=$(dev shell dumpsys input | tr -d '\r' | awk -F': ' '/SurfaceOrientation/ { print $2; exit }')
if [[ "${rotation:-0}" == 1 || "${rotation:-0}" == 3 ]]; then
    read -r width height <<<"$height $width"
fi
short=$((width < height ? width : height))
reach=$((short * 40 / 100))
cx=$((width / 2))
cy=$((height / 2))
half=$((reach / 2))

# The memory sampler runs until this file goes.
flag="$out/.sampling"
sampler=""
stop_sampler() {
    rm -f "$flag"
    if [[ -n "$sampler" ]]; then
        wait "$sampler" 2>/dev/null || true
        sampler=""
    fi
}
trap stop_sampler EXIT

# Each sample's time is the phone's uptime, read in the same shell as the sample.
sample_memory() {
    echo "uptime_s,total_pss_kb,graphics_kb,native_heap_kb" >"$out/meminfo.csv"
    while [[ -e "$flag" ]]; do
        dev shell "cat /proc/uptime; dumpsys meminfo $PKG" | tr -d '\r' | awk '
            NR == 1 { t = $1 }
            /^ *Graphics:/ { graphics = $2 }
            /^ *Native Heap:/ { native = $3 }
            /TOTAL PSS:/ { pss = $3 }
            END { if (pss != "") printf "%s,%s,%s,%s\n", t, pss, graphics, native }
        ' >>"$out/meminfo.csv" || true
        sleep 0.25
    done
}

sweep() {
    dev shell am start -n "$ACTIVITY" --ef to_zoom "$1" --el ms "$duration" >/dev/null
    sleep "$(seconds "$duration")"
    sleep "$SETTLE_S"
}

echo "bench: $mode on ${width}x${height}, count $count, ${duration} ms" >&2
# The library's territory lines are at debug, which a device that ships `log.tag=I` drops. The
# property is lost on reboot, so each run sets it.
dev shell setprop 'log.tag.wartui_mobile::map::territory' D
dev shell dumpsys gfxinfo "$PKG" reset >/dev/null
dev logcat -c
if ((memory)); then
    touch "$flag"
    sample_memory &
    sampler=$!
fi

case "$mode" in
    pans)
        for ((i = 0; i < count; i++)); do
            case $((i % 4)) in
                0) dev shell input swipe $((cx + half)) "$cy" $((cx - half)) "$cy" 500 ;;
                1) dev shell input swipe $((cx - half)) "$cy" $((cx + half)) "$cy" 500 ;;
                2) dev shell input swipe "$cx" $((cy + half)) "$cx" $((cy - half)) 500 ;;
                3) dev shell input swipe "$cx" $((cy - half)) "$cx" $((cy + half)) 500 ;;
            esac
            sleep "$SETTLE_S"
        done
        ;;
    zoom)
        for ((i = 0; i < count; i++)); do
            sweep "$zoom_in"
            sweep "$zoom_out"
        done
        ;;
    idle)
        echo "bench: pinch and pan by hand for $(seconds "$duration") s" >&2
        sleep "$(seconds "$duration")"
        sleep "$SETTLE_S"
        ;;
esac

stop_sampler
dev shell dumpsys gfxinfo "$PKG" | tr -d '\r' >"$out/gfxinfo.txt"
# The app's bench lines and the library's territory timing lines alone: the library's other
# debug lines are each intent and state change, which the summary does not read.
dev logcat -d -v time | tr -d '\r' | grep -E \
    ' I/wartui-bench\(| D/wartui_mobile::map::territory\(.*(fetched WDGWars territories|read (no )?WDGWars territory cells in view)' \
    >"$out/bench.log" || true

# Every `key=value` of a line as "event.key value", the library's lines under core_fetch and
# core_read.
pairs="$out/.pairs"
awk '
    {
        at = index($0, "): ")
        if (at == 0) next
        message = substr($0, at + 3)
        n = split(message, words, " ")
        if (message ~ /^fetched WDGWars territories/) event = "core_fetch"
        else if (message ~ /WDGWars territory cells in view/) event = "core_read"
        else event = words[1]
        # A set made while another still waited may count the parses of the earlier data.
        if (event == "shown" && message ~ / overlapped$/) next
        for (i = 1; i <= n; i++) {
            eq = index(words[i], "=")
            if (eq > 1) print event "." substr(words[i], 1, eq - 1), substr(words[i], eq + 1)
        }
    }
' "$out/bench.log" >"$pairs"

echo "== frames (MapLibre's CPU time per frame), by whether territories were drawn"
awk '
    $1 == "frames.territory" { t = $2 }
    $1 == "frames.n" { n[t] += $2 }
    $1 == "frames.over_16_7" { o16[t] += $2 }
    $1 == "frames.over_33_3" { o33[t] += $2 }
    $1 == "frames.p99_ms" { if ($2 + 0 > p99[t] + 0) p99[t] = $2 }
    $1 == "frames.max_ms" { if ($2 + 0 > max[t] + 0) max[t] = $2 }
    END {
        for (t in n) printf "territory=%s frames=%d over_16_7=%d over_33_3=%d worst_p99_ms=%s max_ms=%s\n", t, n[t], o16[t], o33[t], p99[t], max[t]
    }
' "$pairs"

echo "== times (ms): count, median, p90"
grep -E '^(read\.read_ms|build\.build_ms|drawn\.rest_to_drawn_ms|set\.set_ms|rendered\.set_to_frame_ms|rendered\.set_to_rendered_ms|rendered\.rest_to_frame_ms|rendered\.rest_to_rendered_ms|shown\.set_to_parsed_ms|shown\.set_to_shown_ms|shown\.rest_to_shown_ms|shown\.max_frame_ms|core_read\.read_ms|core_read\.geojson_ms|core_fetch\.waited_ms|core_fetch\.imported_ms|core_fetch\.rest_to_commit_ms|fetching\.span_ms) ' "$pairs" |
    sort -k1,1 -k2,2n |
    awk '
        function report() {
            if (key == "") return
            m = v[int((c + 1) / 2)]
            p = v[int((c * 9 + 9) / 10)]
            printf "%-32s n=%d median=%s p90=%s\n", key, c, m, p
        }
        $1 != key { report(); key = $1; c = 0 }
        { v[++c] = $2 }
        END { report() }
    '

echo "== counts"
grep -c ' I/wartui-bench(.*: kept' "$out/bench.log" | sed 's/^/rests kept by the padding: /' || true
grep -c ' I/wartui-bench(.*: refused' "$out/bench.log" | sed 's/^/reads refused past the cap: /' || true
grep -c ' I/wartui-bench(.*: shown superseded' "$out/bench.log" | sed 's/^/sets replaced before shown: /' || true
grep -c ' I/wartui-bench(.*: shown unparsed' "$out/bench.log" | sed 's/^/sets whose tiles never parsed: /' || true
grep -c ' I/wartui-bench(.*: shown .* overlapped$' "$out/bench.log" | sed 's/^/shown lines left out as overlapped: /' || true
awk '$1 == "fetching.rx_bytes" { printf "fetching rx_bytes=%s\n", $2 }' "$pairs"

echo "== memory"
if ((memory)); then
    awk -F, 'NR > 1 && $2 + 0 > peak { peak = $2 + 0 } END { printf "peak total PSS: %d kB over %d samples\n", peak, NR - 1 }' "$out/meminfo.csv"
else
    echo "not sampled (-M)"
fi

rm -f "$pairs"
if ((memory)); then
    echo "bench: wrote $out/gfxinfo.txt, $out/bench.log and $out/meminfo.csv" >&2
else
    echo "bench: wrote $out/gfxinfo.txt and $out/bench.log" >&2
fi
