#!/usr/bin/env python3
"""Read-only survey of a wartui capture database, and optionally its --log-file.

Prints facts, section by section, then a FLAGS list. Each flag carries the SQL that reproduces
it. It interprets nothing beyond thresholds: the reviewer reads the source to say why.

The file is opened read-only (`mode=ro`), so a capture that is still being written is safe to
survey. It reads the tables and columns this build writes (`SCHEMA` in
crates/wartui-core/src/store/schema.rs), and nothing else.

A node is its node-bus slot, and prints as the operator reads it: by the slot's label (`N7`), or
by its bus name (`A7`) with no carrier. A sighting from any other source has no slot, so per-node
figures leave it out, and the sources section counts every source's. The board in a slot prints by
its last two octets. Each flag's SQL queries the raw rows, so it stays on bus names (`A1`).

Usage: python3 -I survey.py CAPTURE.db [--log wartui.log] [--node N7]
       python3 -I survey.py A.db --compare B.db

With --compare it surveys neither capture: it compares two drives over one route, channel by
channel and board by board, to tell a plan's effect from the board that held a channel.
"""

import argparse
import bisect
import math
import re
import sqlite3
import statistics
import sys
from collections import Counter, defaultdict
from datetime import datetime, timezone

FLAGS = []  # (severity, area, text, sql)

# Reset causes that are the operator's own doing; every other stored cause is a fault.
# Mirrors `ResetCause::is_fault` in crates/wartui-proto/src/reset.rs.
NOT_FAULTS = ("power_on", "external")

# Mirrors store::SCHEMA_VERSION in crates/wartui-core/src/store/schema.rs. The survey reads this
# shape only, as the store does.
SCHEMA_VERSION = 20

# The fleet's `source` row. Mirrors SourceId::FLEET in crates/wartui-core/src/record.rs.
FLEET = 1

# Mirrors plan::MAX_NODES in crates/wartui-proto/src/plan/mod.rs.
MAX_NODES = 14

# Mirrors EngineConfig::topology_timeout in crates/wartui-core/src/engine/config.rs.
TOPOLOGY_TIMEOUT_MS = 20000

# Mirrors bus::PER_BUS and bus::MAX_SLOTS in crates/wartui-proto/src/bus/slot.rs.
PER_BUS = 7
MAX_SLOTS = 14

# Mirrors NodeBoard::per_bus in crates/wartui-proto/src/bus/node_board.rs. Any other value of
# capture.node_board has no labels.
BOARD_PER_BUS = {"carrier-6": 3, "carrier-10": 5, "carrier-14": 7}

# Mirrors EngineConfig::status_interval in crates/wartui-core/src/engine/config.rs.
STATUS_INTERVAL_MS = 5000

# How near a reported node supply loss a fleet-wide restart has to fall to be named its cause.
SUPPLY_NEAR_MS = 15_000

# The HCI disconnect reasons a C6 reports in `bridge_bluetooth.last_disconnect`, from the Bluetooth
# Core specification (Vol 1, Part F), as the C6 sees them: "local" is the C6, "remote" the central.
HCI_REASONS = {
    0x08: "supervision timeout",
    0x13: "remote terminated",
    0x16: "local terminated",
    0x3D: "MIC failure",
}

# Mirrors ble::ATT_MTU in crates/wartui-proto/src/ble.rs: the ATT MTU the C6 serves.
WANTED_MTU = 247

# The first device firmware whose C6 serves WANTED_MTU, and the MTU an earlier one serves.
WANTED_MTU_SINCE = (3, 1, 2)
EARLIER_MTU = 182

# Mirrors plan::SCAN_CHANNELS in crates/wartui-proto/src/plan/channels.rs.
SCAN_CHANNELS = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14,
    36, 40, 44, 48,
    52, 56, 60, 64,
    100, 104, 108, 112, 116, 120, 124, 128, 132, 136, 140, 144,
    149, 153, 157, 161, 165, 169, 173, 177,
]

# Mirrors plan::BUSY_FIVE_GHZ in crates/wartui-proto/src/plan/channels.rs: the 5 GHz channels the
# weighted planner deals with 2.4 GHz. Every other 5 GHz channel is quiet, and goes to the sparse
# nodes.
BUSY_FIVE_GHZ = [36, 44, 157, 100, 149, 153, 48, 40, 161, 112]

# The channel groups the yield section splits a capture by, in print order: the fleet's scan-table
# channels. A source beside the nodes may hear 6 GHz, which the yield section counts beside them.
GROUPS = ("2.4 GHz", "busy 5 GHz", "quiet 5 GHz")

# Mirrors export::wifi_band in crates/wartui-core/src/export.rs: each band's center frequencies, in
# MHz. A band is read from `freq_mhz`, since a 6 GHz channel number is also a 2.4 or 5 GHz one.
GHZ2_4_MHZ = (2400, 2500)
GHZ5_MHZ = (4900, 5900)
GHZ6_MHZ = (5925, 7125)

# The index into GROUPS of a row, read from its `freq_mhz`, as SQL.
GROUP_SQL = (f"CASE WHEN freq_mhz BETWEEN {GHZ2_4_MHZ[0]} AND {GHZ2_4_MHZ[1]} THEN 0 "
             f"WHEN freq_mhz IN ({','.join(str(5000 + 5 * c) for c in BUSY_FIVE_GHZ)}) THEN 1 "
             "ELSE 2 END")

# The rows a group counts, as SQL: Wi-Fi sightings on a scan-table channel at a 2.4 or 5 GHz
# frequency, so a 6 GHz row whose number the table shares is in none. A beacon naming any other
# number is in no group either; the observations section flags those.
GROUPED_SQL = (f"kind='wifi' AND channel IN ({','.join(map(str, SCAN_CHANNELS))}) "
               f"AND freq_mhz BETWEEN {GHZ2_4_MHZ[0]} AND {GHZ5_MHZ[1]}")

# The 6 GHz rows the yield section counts beside the groups, as SQL.
GHZ6_SQL = f"kind='wifi' AND freq_mhz BETWEEN {GHZ6_MHZ[0]} AND {GHZ6_MHZ[1]}"

# The floor section's line between a weak decode and a strong one, in dBm. A healthy C5 decodes
# down to about -92, so 30-70% of the networks it hears on a channel have their strongest
# sighting at or below this; a deaf one decodes nothing below about -78, and 0-2% do.
FLOOR_DBM = -82

# A node and channel get a floor line from this many networks, and a deaf flag from
# DEAF_MIN_NETWORKS with under DEAF_SHARE of them at or below FLOOR_DBM.
FLOOR_MIN_NETWORKS = 20
DEAF_MIN_NETWORKS = 50
DEAF_SHARE = 0.05

# A node and channel whose `listen` rows over one life (between two restarts) hold DEAF_MIN_DWELLS
# or more dwells and a weakest frame at or above DEAF_WEAKEST_DBM for its band are deaf, measured,
# however few networks it heard.
# Deaf pairs stop at -78 to -84 dBm on 5 GHz and -90 to -91 on 2.4 GHz; healthy ones reach -90 to
# -97 on 5 GHz and -96 to -101 on 2.4 GHz. The line is absolute, not the fleet's median: when most
# of a fleet's 5 GHz pairs are deaf, that median is itself near -84.
# No minimum frame count: a deaf quiet pair receives as few as 5 frames in 4,000 dwells, while a
# healthy one with 9 still reaches -92, so a flag on under FEW_FRAMES frames says so instead.
DEAF_WEAKEST_DBM = {"2.4 GHz": -92, "5 GHz": -85}
DEAF_MIN_DWELLS = 1000
FEW_FRAMES = 50

# Mirrors DEAF_FLOOR_2GHZ and DEAF_FLOOR_5GHZ in crates/wartui-core/src/engine/deaf.rs: the run
# judges a window deaf when its weakest frame is at or above this, in dBm.
JUDGED_DEAF_DBM = {"2.4 GHz": -91, "5 GHz": -85}

# A node and channel whose median noise floor, from the `listen` table, sits this many dB or more
# above the fleet's median for that band is flagged. A C5 reads about -95 to -97 dBm, steady to a
# dB for one node and channel.
NF_RAISED_DB = 6

# A restart this soon after a `power_cycle` row's `done` answer for its slot, in ms, is that cycle's.
# The answer comes once the node is powered again, and its first heartbeat follows within a beat.
CYCLE_RESTART_MS = 30_000

# Mirrors node::ASSIGNED_BEAT_MS in crates/wartui-proto/src/node.rs. A listen row covers the
# dwells since the node's previous heartbeat, so it spans the beat before its rx_at.
ASSIGNED_BEAT_MS = 5000

# In --compare, a holder that received under this share of the other drive's holder's frames per
# dwell on the same channel is flagged.
FRAMES_DROP = 0.5


def channel_group(channel):
    """The index into GROUPS of `channel`, a scan-table channel: from a node's assignment or listen
    rows, or from a row GROUPED_SQL keeps, none of them 6 GHz."""
    if channel <= 14:
        return 0
    return 1 if channel in BUSY_FIVE_GHZ else 2


def parse_settings(value):
    """A `capture.settings.*` value (`key=value;key=value`) as a dict."""
    return dict(p.split("=", 1) for p in (value or "").split(";") if "=" in p)


def is_fault(cause):
    return cause is not None and cause not in NOT_FAULTS


def flag(sev, area, text, sql=""):
    FLAGS.append((sev, area, text, sql.strip()))


# ---------------------------------------------------------------------------- helpers


def short(mac):
    """A MAC by its last two octets, as the docs name a bridge and the board in a slot."""
    if mac is None:
        return "?"
    if isinstance(mac, (bytes, bytearray)) and len(mac) == 6:
        return f"{mac[4]:02X}:{mac[5]:02X}"
    return str(mac)


def full(mac):
    if isinstance(mac, (bytes, bytearray)):
        return ":".join(f"{b:02X}" for b in mac)
    return str(mac)


def slot_name(k):
    """The bus name of the slot whose byte is `k`, as `heartbeat.slot` stores it."""
    return f"{'AB'[k // PER_BUS]}{k % PER_BUS + 1}"


BOARD = None  # capture.node_board, or None while it is NULL.
LATEST_BOARD = {}  # bus name -> the MAC of the slot's latest board, for a slot that heartbeated
BOARDS = defaultdict(list)  # bus name -> the MAC of every board the slot held, oldest first


def label(slot, board=None):
    """A bus name as the carrier's silk names it. Mirrors `NodeBoard::label`, so a slot the board
    does not drive stays as stored, as does every slot with no carrier or an unknown board.
    `board` is a capture's `node_board`, the surveyed capture's when left out."""
    per_bus = BOARD_PER_BUS.get(BOARD if board is None else board)
    if per_bus is None or not re.fullmatch("[AB][1-7]", str(slot)):
        return slot
    bus, index = "AB".index(slot[0]), int(slot[1]) - 1
    return f"N{bus * per_bus + index + 1}" if index < per_bus else slot


def load_boards(db):
    """Fill LATEST_BOARD and BOARDS from the `node` table, which pairs each slot with the boards
    whose heartbeats came from it. A slot's latest board is its row with the highest rowid."""
    for slot, mac, _ in db.q("SELECT slot, mac, MAX(rowid) FROM node GROUP BY slot"):
        LATEST_BOARD[slot] = mac
    for slot, mac in db.q("SELECT slot, mac FROM node ORDER BY rowid"):
        BOARDS[slot].append(mac)


def named(slot):
    """A node tied to its slot's latest board: `N7 (57:84)`, or `N7` for a slot that never
    heartbeated, whose board the capture does not know."""
    mac = LATEST_BOARD.get(slot)
    return label(slot) if mac is None else f"{label(slot)} ({short(mac)})"


def wanted(ctx, slot):
    """Whether --node leaves this node's detail in: no --node, its slot's label or bus name, or
    the last two octets of a board the slot held."""
    only = ctx["only"]
    if not only or only in (label(slot), slot):
        return True
    return any(only == short(mac) for mac in BOARDS.get(slot, ()))


def utc(ms):
    if ms is None:
        return "-"
    try:
        return datetime.fromtimestamp(ms / 1000, timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    except (OverflowError, OSError, ValueError):
        return f"{ms} ms"


START_MS = None


def rel(ms):
    """Time since the capture began, as +HhMMmSSs."""
    if ms is None or START_MS is None:
        return "?"
    s = (ms - START_MS) / 1000
    sign = "-" if s < 0 else "+"
    s = abs(int(s))
    return f"{sign}{s // 3600}h{s % 3600 // 60:02d}m{s % 60:02d}s"


def dur(ms):
    s = int(ms / 1000)
    if s < 120:
        return f"{s}s"
    if s < 7200:
        return f"{s // 60}m{s % 60:02d}s"
    return f"{s // 3600}h{s % 3600 // 60:02d}m"


def pct(part, whole):
    return f"{part * 100 / whole:.1f}%" if whole else "n/a"


def pctile(values, p):
    if not values:
        return None
    v = sorted(values)
    return v[min(len(v) - 1, int(round(p / 100 * (len(v) - 1))))]


def spread(values, unit=""):
    if not values:
        return "n/a"
    return (
        f"min {min(values)}{unit}  p50 {pctile(values, 50)}{unit}  "
        f"p95 {pctile(values, 95)}{unit}  max {max(values)}{unit}"
    )


def settings_rows(kv):
    """The stamped `capture.settings.N` rows of a capture's kv, as (key, value), in key order."""
    return sorted(
        (k, v) for k, v in kv.items() if k.startswith("capture.settings.") and k.endswith(
            tuple("0123456789")
        )
    )


def final_settings(kv):
    """The settings in force at a capture's end: the initial row overlaid with the last stamped
    one, as `provenance` reads them."""
    rows = settings_rows(kv)
    final = parse_settings(kv.get("capture.settings.initial"))
    if rows:
        final.update(parse_settings(rows[-1][1]))
    return final


def section(title):
    print(f"\n== {title} ==")


class Db:
    def __init__(self, path):
        uri = f"file:{path}?mode=ro"
        self.conn = sqlite3.connect(uri, uri=True)
        self.tables = {
            r[0] for r in self.conn.execute("SELECT name FROM sqlite_master WHERE type='table'")
        }

    def q(self, sql, args=()):
        return self.conn.execute(sql, args).fetchall()

    def one(self, sql, args=()):
        row = self.conn.execute(sql, args).fetchone()
        return row[0] if row else None


def since_boot_delta(cur, prev, rebooted):
    """The increase of a since-boot counter, as the engine's advance_since_boot takes it."""
    if prev is None:
        return 0
    if rebooted or cur < prev:
        return cur
    return cur - prev


# ---------------------------------------------------------------------------- sections


def provenance(db, ctx):
    global START_MS, BOARD
    section("capture")
    cols = ("started_at", "ended_at", "bridge_mac", "bridge_fw", "node_board", "link", "notes",
            "simulated")
    row = dict(zip(cols, db.q(f"SELECT {', '.join(cols)} FROM capture")[0]))
    START_MS = row.get("started_at")
    end = row.get("ended_at")
    ctx["start"], ctx["end"] = START_MS, end
    print(f"  started   {utc(START_MS)}")
    if end:
        print(f"  ended     {utc(end)}  ({dur(end - START_MS)})")
    else:
        print("  ended     NULL (still running, or the host died before shutdown)")
        flag(
            "INFO",
            "capture",
            "capture.ended_at is NULL: still running, or the host exited without a clean shutdown",
            "SELECT started_at, ended_at FROM capture",
        )
    link = row.get("link")
    ctx["link"] = link
    # A capture from the host's own sources alone: nothing about a device is missing from it.
    no_device = ctx["no_device"] = link == "none"
    if no_device:
        print("  bridge    no device: from the host's own sources alone")
    else:
        print(f"  bridge    {full(row.get('bridge_mac'))}  fw {row.get('bridge_fw')}")
    board = row.get("node_board")
    BOARD = board
    load_boards(db)
    per_bus = BOARD_PER_BUS.get(board)
    if per_bus:
        # The rows store bus names; the operator read the silk, and the survey prints it.
        print(f"  board     {board}  (slots below are labels; SQL and rows hold bus names: "
              f"A1 is N1, B1 is N{per_bus + 1})")
    elif not no_device:
        print(f"  board     {board}")
    if board == "no carrier":
        flag("WARN", "capture",
             "node_board='no carrier': the P4 found no wartui-carrier at boot and drove no node",
             "SELECT node_board FROM capture")
    ctx["bridge_fw"] = row.get("bridge_fw")
    print(f"  link      {link or 'NULL (--sim)'}")
    if link == "bluetooth":
        flag("INFO", "capture",
             "link=bluetooth: the host reached the bridge through its C6, so every host frame "
             "crossed the C6's UART and its Bluetooth link (see the bluetooth host lines)",
             "SELECT link FROM capture")
    print(f"  simulated {row.get('simulated')}")
    if row.get("notes"):
        print(f"  notes     {row['notes']}")
    if row.get("simulated"):
        flag("WARN", "capture", "simulated=1: test data (--sim or --lat/--lon); never uploaded")

    kv = dict(db.q("SELECT k, v FROM kv"))
    ctx["kv"] = kv
    for k in sorted(kv):
        if not k.startswith("capture.settings."):
            print(f"  kv        {k} = {kv[k]}")

    settings = settings_rows(kv)
    initial = kv.get("capture.settings.initial")
    if initial:
        ctx["settings"] = parse_settings(initial)
        print(f"  settings  {initial}")
    prev = initial
    for k, v in settings:
        if v != prev:
            before = parse_settings(prev)
            after = parse_settings(v)
            changed = {
                key: (before.get(key), after.get(key))
                for key in after
                if key != "at_ms" and before.get(key) != after.get(key)
            }
            at = int(after.get("at_ms", 0) or 0)
            if changed:
                print(f"  change    {rel(at)}  {changed}")
                ctx.setdefault("settings_changes", []).append((at, changed))
            prev = v
        ctx["settings_final"] = parse_settings(v)
    # Settings-driven thresholds (gps_max_age_ms) read ctx["settings"]: the initial row overlaid
    # with every later change, so a value changed mid-run is judged by what was in force at the
    # end. The changes are listed above. Fixed engine timings come from the module constants.
    # The pool is the bridge's: `none` until its first `Status`, then each change it reported.
    # A capture with no initial row starts from its first change.
    pools = [(None, ctx["settings"]["pool"])] if "pool" in ctx.get("settings", {}) else []
    pools += [(at, ch["pool"][1]) for at, ch in ctx.get("settings_changes", []) if "pool" in ch]
    if pools:
        later = "".join(f" -> {new} at {rel(at)}" for at, new in pools[1:])
        print(f"  pool      {pools[0][1]}{later}")
    # The planner and its sparse node count are the bridge's too, and decide how the pool was
    # dealt: compare two drives only when these match, or when they are what is being compared.
    for key, title in (("planner", "planner"), ("sparse_nodes", "sparse nodes")):
        values = [(None, ctx["settings"][key])] if key in ctx.get("settings", {}) else []
        values += [(at, ch[key][1]) for at, ch in ctx.get("settings_changes", []) if key in ch]
        if values:
            later = "".join(f" -> {new} at {rel(at)}" for at, new in values[1:])
            print(f"  {title:<9} {values[0][1]}{later}")
            # `none` is a capture whose bridge never reported one.
            if values[-1][1] != "none":
                ctx[key] = values[-1][1]
    # The scan mode is the bridge's too: `none` until its first report, then each change.
    modes = [(None, ctx["settings"]["mode"])] if "mode" in ctx.get("settings", {}) else []
    modes += [(at, ch["mode"][1]) for at, ch in ctx.get("settings_changes", []) if "mode" in ch]
    if modes and not no_device:
        later = "".join(f" -> {new} at {rel(at)}" for at, new in modes[1:])
        print(f"  mode      {modes[0][1]}{later}")
        if not any(m in ("wifi", "wifi+bluetooth") for _, m in modes):
            flag("WARN", "plan", "the scan mode never left stopped: no node was given a share",
                 "SELECT k, v FROM kv WHERE k LIKE 'capture.settings%'")
        elif ctx.get("end") and modes[-1][1] != "stopped":
            flag("INFO", "plan",
                 f"the capture ended with the scan mode {modes[-1][1]}: the bridge did not report "
                 "its scan stopped before the host quit, so the fleet was left scanning",
                 "SELECT k, v FROM kv WHERE k LIKE 'capture.settings%'")
    if "settings_final" in ctx:
        ctx["settings"] = {**ctx.get("settings", {}), **ctx["settings_final"]}
    raw_values = {c[1] for _, ch in ctx.get("settings_changes", []) for k, c in ch.items()
                  if k == "record_raw"}
    if raw_values:
        flag("INFO", "capture",
             "record_raw changed during the run, so raw_frame covers only part of it (see the "
             "settings changes above)")
    elif not no_device and ctx.get("settings", {}).get("record_raw") == "false":
        flag(
            "INFO",
            "capture",
            "record_raw=false: raw_frame is empty, so frame-level questions cannot be answered "
            "from this capture",
        )


def nodes(db, ctx):
    section("nodes")
    # One row per slot and board, written on each heartbeat. Rowid order is the order the boards
    # came in, which the sort by slot keeps within a slot.
    rows = db.q("SELECT slot, mac, first_seen, last_seen, capabilities FROM node ORDER BY rowid")
    for slot, mac, first, last, caps in sorted(rows, key=lambda r: r[0]):
        if not wanted(ctx, slot):
            continue
        print(
            f"  {label(slot)} ({short(mac)})  {full(mac)}  {caps}  "
            f"seen {rel(first)} .. {rel(last)}"
        )
    for slot, macs in sorted(BOARDS.items()):
        if len(macs) > 1 and wanted(ctx, slot):
            flag(
                "INFO",
                "nodes",
                f"{label(slot)}: slot held more than one board "
                f"({', '.join(short(m) for m in macs)}, oldest first), which takes a carrier "
                "power cycle; the slot starts afresh with each",
                f"SELECT rowid, hex(mac), first_seen, last_seen, capabilities FROM node "
                f"WHERE slot='{slot}' ORDER BY rowid",
            )
    ble_slot = ctx.get("settings", {}).get("ble_slot")
    if ble_slot and ble_slot != "none" and not ctx.get("ble_nodes"):
        flag(
            "INFO",
            "config",
            f"{label(ble_slot)} is the bridge's Bluetooth slot, but no share gave a node the "
            "Bluetooth job, so no node heartbeated from that slot and none scanned Bluetooth",
            "SELECT k, v FROM kv WHERE k LIKE 'capture.settings%'",
        )
    if len(rows) > MAX_NODES:
        print(f"  {len(rows)} boards: more than a bridge's {MAX_NODES} slots, so some slots held "
              "more than one")


# The fall in a node's free heap across one boot that reads as a leak rather than the Wi-Fi
# driver's own churn.
HEAP_FALL_BYTES = 2048

# The node's own bus counters a rise in which across its last boot's live beats is flagged. Each
# is a wrapping 16-bit since-boot count, read by difference.
BUS_COUNTERS = (("bus_undelivered", 15, "records undelivered"), ("bus_bad_crc", 16, "bad CRCs"))


def heartbeats(db, ctx):
    section("heartbeats")
    # Row layout, read by index here and in assignments() and observations().
    rows = db.q("SELECT node_mac, id, rx_at, counter, epoch, slot, reset_cause, live, "
                "wifi_refused, ble_refused, vdd_mv, die_temp_c, heap_free, heap_used, "
                "heap_high_water, bus_undelivered, bus_bad_crc FROM heartbeat "
                "ORDER BY slot, id")
    # A node is its slot: each slot's beats in arrival order, whichever board sent them.
    per = defaultdict(list)
    for r in rows:
        per[r[5]].append(r)
    ctx["hb"] = per
    # Each slot's shares in report order, for the epoch reboot rule: (rx_at, epoch), 0 withdrawn.
    plan = defaultdict(list)
    for at, slot, epoch in db.q("SELECT rx_at, slot, epoch FROM assignment ORDER BY id"):
        plan[slot].append((at, epoch))

    def current_share(slot, rx):
        """The epoch of the share the plan gave `slot` as of `rx`, None for none."""
        epoch = next((e for at, e in reversed(plan[slot]) if at <= rx), 0)
        return epoch or None

    ble_nodes = ctx.get("ble_nodes", set())
    total_reversals = 0
    for slot, hs in sorted(per.items()):
        reboots = replayed = 0
        wifi_ref = ble_ref = 0
        silences = []
        reversals = 0
        intervals = []
        boards = Counter()
        changes = []  # (rx_at, from board, to board, the new board's reset cause)
        # The reset cause of each boot seen: the first beat's, then each restart's.
        boots = [hs[0][6]] if hs else []
        prev = None
        # The engine's `held_epoch`: the last live beat's epoch, None until one and after a restart.
        held = None
        # Where the node's last boot in the capture starts, for its heap.
        boot_start = 0
        for i, r in enumerate(hs):
            (mac, _, rx, counter, epoch, _, cause, live, wr, br, *_) = r
            replayed += live == 0
            boards[mac] += 1
            if prev is not None and mac != prev[0]:
                # Another board in the slot, which takes a carrier power cycle. The slot starts
                # afresh: this beat is the baseline for its counters, its held epoch and its
                # boot, and nothing is read across the change, so it is not a restart.
                changes.append((rx, prev[0], mac, cause))
                boot_start = i
                held = None
                prev = None
            if prev is not None:
                p_rx, p_counter = prev[2], prev[3]
                # As the engine reads a restart: the counter fell, or a live beat reports no
                # epoch after a live beat reported the share the plan still gives its slot.
                # A node that turns its radio off drops its share without a restart. No column
                # says so, but it reads neither its rail nor its temperature, so both are NULL.
                share = current_share(slot, rx)
                radio_off = r[10] is None and r[11] is None
                rebooted = ((counter - p_counter) % 2**32 >= 2**31
                            or (live != 0 and epoch == 0 and not radio_off
                                and share is not None and held == share))
                if rebooted:
                    reboots += 1
                    boot_start = i
                    boots.append(cause)
                    ctx.setdefault("restarts", []).append((rx, slot, p_counter, counter, p_rx,
                                                           cause))
                    held = None
                wifi_ref += since_boot_delta(wr, prev[8], rebooted)
                ble_ref += since_boot_delta(br, prev[9], rebooted)
                dt = rx - p_rx
                if dt < 0:
                    reversals += 1
                elif prev[7] != 0:  # an interval after a replayed beat spans time no host read
                    intervals.append(dt)
                if dt > TOPOLOGY_TIMEOUT_MS:
                    silences.append((p_rx, rx))
            if live != 0:
                held = epoch
            prev = r
        total_reversals += reversals
        if not wanted(ctx, slot):
            continue  # walked anyway: its restarts feed the grouping and the adoption check
        job = "ble" if slot in ble_nodes else "wifi"
        held_by = "  ".join(f"{short(m)} {n}" for m, n in boards.most_common())
        print(f"  {label(slot)} [{job}]  rows {len(hs)}  board {held_by}  restarts {reboots}  "
              f"replayed {replayed}")
        if intervals:
            print(f"        interval ms  {spread(intervals)}")
            # An assigned node beats once a sweep, at most every 5 s, so its median interval is
            # its cadence. Twice that is a beat that did not arrive.
            usual = max(statistics.median(intervals), 5000)
            late = [i for i in intervals if i > 2 * usual]
            if late:
                print(f"        ~{len(late)} gaps over twice its median interval of "
                      f"{usual:.0f} ms (inferred from timing)")
        if wifi_ref or ble_ref:
            print(f"        buffer full wifi {wifi_ref}  ble {ble_ref}  "
                  "(pending-buffer pressure, not loss)")
        node_sql = f"slot='{slot}'"
        heaps = [r[12] for r in hs]
        if heaps:
            used = [r[13] for r in hs]
            print(f"        heap free    first {heaps[0]}  min {min(heaps)}  last {heaps[-1]}  "
                  f"used last {used[-1]}  peak {max(r[14] for r in hs)}")
            # Over the last boot alone, since a restart refills the heap. The driver's own churn
            # moves it a little, so only a fall from the boot's first fifth to its last counts.
            boot = heaps[boot_start:]
            fifth = len(boot) // 5
            if fifth >= 4:
                fell = min(boot[:fifth]) - min(boot[-fifth:])
                if fell > HEAP_FALL_BYTES:
                    flag("WARN", "node",
                         f"{label(slot)} free heap fell {fell} bytes across its last boot "
                         f"({min(boot[:fifth])} -> {min(boot[-fifth:])} at the low points): "
                         "a leak in the node firmware?",
                         f"SELECT id, rx_at, counter, heap_free FROM heartbeat WHERE {node_sql} "
                         "ORDER BY id")
        # Over the last boot's live beats alone: a restart zeroes the counts, and beats replayed
        # from the bridge's backlog can arrive out of order. A step that wraps past half the
        # range went backwards, so it counts nothing.
        for column, at, what in BUS_COUNTERS:
            boot = [r[at] for r in hs[boot_start:] if r[7] != 0]
            steps = ((b - a) % 2**16 for a, b in zip(boot, boot[1:]))
            rose = sum(step for step in steps if step <= 2**15)
            if rose:
                flag("WARN", "node",
                     f"{label(slot)} counted {rose} {what} on the bus across its last boot",
                     f"SELECT id, rx_at, counter, {column} FROM heartbeat WHERE {node_sql} "
                     "ORDER BY id")
        for at, a, b, cause in changes[:5]:
            print(f"        board        {short(a)} -> {short(b)} at {rel(at)}  reset {cause}")
        epochs = Counter(r[4] for r in hs)
        print(f"        epochs held  {dict(sorted(epochs.items()))}")
        if any(c is not None for c in boots):
            # The first beat names a boot that may predate the capture; the rest are restarts
            # this capture saw.
            before, during = boots[0], boots[1:]
            print(f"        boots        before capture: {before}"
                  + (f"; in capture: {', '.join(str(c) for c in during)}" if during else ""))
            if is_fault(before):
                flag("INFO", "node",
                     f"{label(slot)} last booted before the capture started, for {before}",
                     f"SELECT id, rx_at, counter, reset_cause FROM heartbeat WHERE "
                     f"{node_sql} ORDER BY id LIMIT 1")
            faults = [c for c in during if is_fault(c)]
            if faults:
                not_faults = ", ".join(f"'{c}'" for c in NOT_FAULTS)
                flag("WARN", "node",
                     f"{label(slot)} restarted {len(faults)} time(s) in the capture for a cause "
                     f"other than power-on or an external reset: {', '.join(faults)}",
                     f"SELECT id, rx_at, counter, reset_cause FROM (SELECT *, LAG(counter) "
                     f"OVER (PARTITION BY node_mac ORDER BY id) AS pc FROM heartbeat "
                     f"WHERE {node_sql}) WHERE counter < pc "
                     f"AND reset_cause NOT IN ({not_faults}) ORDER BY id")
        for a, b in silences[:5]:
            print(f"        silent       {rel(a)} -> {rel(b)}  ({dur(b - a)})")
        if silences:
            flag(
                "WARN",
                "node",
                f"{label(slot)} went {len(silences)} time(s) without a heartbeat for longer than "
                f"topology_timeout ({TOPOLOGY_TIMEOUT_MS} ms); "
                f"longest {dur(max(b - a for a, b in silences))}",
                f"SELECT id, rx_at, rx_at - LAG(rx_at) OVER (PARTITION BY node_mac ORDER BY id) "
                f"AS gap FROM heartbeat WHERE {node_sql} ORDER BY gap DESC LIMIT 10",
            )
    restarts = sorted(ctx.get("restarts", []))
    # A restart a power-cycle answered for is that cycle's, which the operator asked for: no fault.
    cycled = [r for r in restarts if power_cycled(ctx, r[1], r[0])]
    for r in cycled:
        print(f"  restart near {rel(r[0])}: {label(r[1])} power-cycled (the operator's)")
    restarts = [r for r in restarts if r not in cycled]
    groups = []
    for r in restarts:
        if groups and r[0] - groups[-1][-1][0] <= 30_000:
            groups[-1].append(r)
        else:
            groups.append([r])
    fleet = len(per)
    for g in groups:
        names = [label(s) for s in sorted({r[1] for r in g})]
        at = g[0][0]
        silent = max(r[0] - r[4] for r in g)
        detail = ", ".join(f"{named(r[1])} counter {r[2]}->{r[3]}"
                           + (f" reset {r[5]}" if r[5] is not None else "") for r in g)
        causes = sorted({f"{label(r[1])} {r[5]}" for r in g if r[5] is not None})
        print(f"  restart near {rel(at)}: {', '.join(names)}  (longest silence {dur(silent)})"
              + (f"  reset {', '.join(causes)}" if causes else ""))
        together = len(names) == fleet and fleet > 1
        who = (f"all {fleet} nodes restarted together" if together
               else f"{', '.join(names)} restarted")
        loss = supply_loss_near(ctx.get("supply_losses", []), at) if together else None
        if loss is not None:
            cause = (f"; the bridge reported the node supply lost at {rel(loss['lost'])}, "
                     "which is the cause")
        elif len(names) > 1:
            cause = "; a shared cause (power, bridge, host) is more likely than node firmware"
        else:
            cause = ""
        flag("WARN", "node",
             f"{who} near {rel(at)} ({utc(at)}); longest heartbeat silence {dur(silent)}{cause}",
             f"-- {detail}\nSELECT id, slot, rx_at, counter, epoch FROM heartbeat WHERE rx_at "
             f"BETWEEN {at - 60000} AND {at + 30000} ORDER BY id")
    end = ctx.get("end")
    lasts = [hs[-1][2] for hs in per.values() if hs]
    if end and len(lasts) > 1 and end - max(lasts) > 30_000 and max(lasts) - min(lasts) < 15_000:
        print(f"  every node fell silent within {dur(max(lasts) - min(lasts))} of each other, "
              f"{dur(end - max(lasts))} before the capture ended (fleet power off before quit?)")
    if total_reversals:
        flag("WARN", "clock",
             f"heartbeat rx_at stepped backwards {total_reversals} time(s) in arrival order: the "
             "host wall clock moved (NTP/GPS time set?)",
             "SELECT id, rx_at, rx_at - LAG(rx_at) OVER (ORDER BY id) d FROM heartbeat "
             "ORDER BY d LIMIT 10")


def share_rows(db):
    """Every assignment row, by id, as (id, rx_at, slot, epoch, channels, ble). A row's slot is
    its node."""
    return db.q("SELECT id, rx_at, slot, epoch, channels, ble FROM assignment ORDER BY id")


def assignments(db, ctx):
    section("assignments")
    # One row per slot whose share changed between two of the P4's `Fleet` reports. The host
    # sends nothing and sees no delivery: a heartbeat carrying the row's epoch is adoption.
    # A row's slot is its node.
    rows = share_rows(db)
    withdrawn = sum(r[3] == 0 for r in rows)
    print(f"  rows {len(rows)}  withdrawn {withdrawn}")
    ble = {r[2] for r in rows if r[5]}
    ctx["ble_nodes"] = ble
    if ble:
        print(f"  bluetooth job given to {', '.join(label(s) for s in sorted(ble))}")
    if ctx.get("start") and ctx.get("end") and rows:
        hours = (ctx["end"] - ctx["start"]) / 3_600_000
        if hours > 0:
            print(f"  {len(rows) / hours:.1f} assignment rows per hour")
    assigned = defaultdict(set)
    for _, at, slot, epoch, bits, is_ble in rows:
        chans = [c for i, c in enumerate(SCAN_CHANNELS) if bits >> i & 1]
        assigned[slot] |= set(chans)
        who = label(slot)
        what = "withdrawn" if epoch == 0 else f"epoch {epoch}  {'BLE' if is_ble else ''}  " \
                                                f"{len(chans)} channels"
        print(f"  {who}  {what}  at {rel(at)}")
    ctx["assigned"] = assigned
    print("  final share per slot:")
    last = {}
    for r in rows:
        last[r[2]] = r
    for slot, r in sorted(last.items()):
        chans = [c for i, c in enumerate(SCAN_CHANNELS) if r[4] >> i & 1]
        who = label(slot)
        if r[3] == 0:
            print(f"    {who}  withdrawn")
        else:
            print(f"    {who}  " + " ".join(str(c) for c in chans) + ("  BLE" if r[5] else ""))

    # Adoption: while a share stands (from its row to the slot's next row, or the capture's end),
    # a live heartbeat from its slot should carry its epoch. A node that kept heartbeating past
    # the grace and never did, never took the share.
    hb = ctx.get("hb", {})
    grace = 15_000
    never = defaultdict(list)
    for k, (_, at, slot, epoch, _, _) in enumerate(rows):
        if epoch == 0:
            continue
        until = next((r[1] for r in rows[k + 1:] if r[2] == slot), None)
        restarted_at = [r[0] for r in ctx.get("restarts", []) if r[1] == slot]
        live = [h for h in hb.get(slot, [])
                if h[7] != 0 and h[2] >= at and (until is None or h[2] < until)
                and not any(0 <= h[2] - t <= 30_000 for t in restarted_at)]
        if any(h[4] == epoch for h in live):
            continue
        if any(h[2] >= at + grace for h in live):
            never[slot].append((at, epoch))
    for slot, shares in sorted(never.items()):
        at, epoch = shares[0]
        flag("WARN", "plan",
             f"{label(slot)}: {len(shares)} share(s) never adopted: its live heartbeats >15 s "
             f"after the row never carried the epoch (first epoch {epoch} at {rel(at)})",
             f"SELECT id, rx_at, slot, epoch FROM heartbeat WHERE slot='{slot}' "
             f"AND rx_at >= {at} ORDER BY id LIMIT 20")


def batch_gaps(db, ctx):
    section("batch gaps")
    rows = db.q("SELECT slot, rx_at, lost FROM batch_gap ORDER BY id")
    if not rows:
        print("  none recorded")
        return
    per = defaultdict(list)
    for slot, rx, lost in rows:
        per[slot].append((rx, lost))
    for slot, gaps in sorted(per.items()):
        if not wanted(ctx, slot):
            continue
        total = sum(lost for _, lost in gaps)
        buckets = Counter((rx - (ctx.get("start") or 0)) // 300_000 for rx, _ in gaps)
        worst = buckets.most_common(3)
        print(
            f"  {label(slot)}  gaps {len(gaps)}  lost {total}  largest {max(l for _, l in gaps)}  "
            f"busiest 5-min windows "
            + ", ".join(f"+{b * 5}m:{n}" for b, n in worst)
        )
    total = sum(r[2] for r in rows)
    flag("INFO" if total < 50 else "WARN", "loss",
         f"{total} sighting batches lost between node and host across {len(per)} node(s)",
         "SELECT slot, COUNT(*), SUM(lost) FROM batch_gap GROUP BY 1")


def bridge(db, ctx):
    section("bridge status")
    rows = db.q(
        "SELECT id, rx_at, rx_oversize, rx_count, dropped_tx, uptime_ms, host_frames "
        "FROM bridge_status ORDER BY id"
    )
    if not rows:
        print("  no status replies")
        flag("WARN", "bridge", "no bridge_status rows: the bridge never answered a status poll")
        return
    reboots = []
    received = dropped = oversize = 0
    gaps = []
    # Each status row's count of restarts so far: two rows a restart apart differ.
    lives = {rows[0][0]: 0}
    for prev, cur in zip(rows, rows[1:]):
        lives[cur[0]] = lives[prev[0]] + (cur[5] < prev[5])
    queues = bridge_queue_drops(db, lives)
    for prev, cur in zip(rows, rows[1:]):
        restarted = cur[5] < prev[5]
        if restarted:
            reboots.append(cur[1])
        received += since_boot_delta(cur[3], prev[3], restarted)
        dropped += since_boot_delta(cur[4], prev[4], restarted)
        oversize += since_boot_delta(cur[2], prev[2], restarted)
        gaps.append(cur[1] - prev[1])
    # dropped_tx sums queues on both chips, so neither restart rule fits it: as analyze does, take
    # the total from the queues when rows carry them.
    in_dropped_tx = [q[2] for name, q in queues.items() if name in DROPPED_TX_QUEUES]
    if in_dropped_tx:
        dropped = sum(in_dropped_tx)
    host_read = rows[-1][6] - rows[0][6]
    print(f"  rows {len(rows)}  reboots {len(reboots)}  received {received}  dropped {dropped} "
          f"({pct(dropped, received)})  host read {host_read}")
    # The host's link, as analyze names it: USB in a capture that names none.
    on = "Bluetooth" if ctx.get("link") == "bluetooth" else "USB"
    print(f"  ~lost on {on} {max(0, received - dropped - host_read)} "
          "(inferred from counters; off by the host-bulk backlog at each end, and it counts "
          "what the bridge received during any gap in status replies)")
    if oversize:
        print(f"  oversize {oversize} (node records over 1024 bytes; not in received)")
        flag("WARN", "bridge",
             f"the P4 dropped {oversize} node record(s) over 1024 bytes, which no node of this "
             "build sends",
             "SELECT id, rx_at, uptime_ms, rx_oversize FROM bridge_status ORDER BY id")
    if gaps:
        print(f"  reply interval ms  {spread(gaps)}")
        long_gaps = [(rows[i][1], g) for i, g in enumerate(gaps) if g > 3 * STATUS_INTERVAL_MS]
        for at, g in long_gaps[:5]:
            print(f"  no reply for {dur(g)} after {rel(at)}")
        if long_gaps:
            flag("WARN", "bridge",
                 f"{len(long_gaps)} stretch(es) with no bridge status reply for over 3x the "
                 f"{STATUS_INTERVAL_MS} ms poll; longest {dur(max(g for _, g in long_gaps))}",
                 "SELECT id, rx_at, rx_at - LAG(rx_at) OVER (ORDER BY id) gap FROM bridge_status "
                 "ORDER BY gap DESC LIMIT 10")
    ctx["bridge_reboots"] = reboots
    for at in reboots:
        print(f"  reboot near {rel(at)} ({utc(at)})")
    if reboots:
        flag("WARN", "bridge", f"bridge restarted {len(reboots)} time(s) (uptime fell)",
             "SELECT id, rx_at, uptime_ms FROM bridge_status ORDER BY id")
    if dropped:
        flag("WARN", "bridge", f"bridge dropped {dropped} frames it could not hand the host",
             "SELECT id, rx_at, dropped_tx FROM bridge_status ORDER BY id")
    flat = 0
    longest_flat = (0, None)
    for prev, cur in zip(rows, rows[1:]):
        if cur[3] == prev[3] and cur[5] >= prev[5]:
            flat += cur[1] - prev[1]
            if flat > longest_flat[0]:
                longest_flat = (flat, cur[1] - flat)
        else:
            flat = 0
    if longest_flat[0] > 30_000:
        print(f"  bridge forwarded no node record for {dur(longest_flat[0])} from "
              f"{rel(longest_flat[1])} (rx_count flat, bridge up)")
    bridge_queues(queues)
    bridge_radio_link(db, lives)
    bridge_host_uart(db)
    bridge_fan(db)
    bridge_health(db)
    bridge_slots(db)
    bridge_supply(ctx)
    bridge_bluetooth(db, ctx, lives)


# Mirror QueueId::on_p4 and QueueId::in_dropped_tx.
P4_QUEUES = {"radio-down", "host-priority", "host-bulk", "node-down"}
DROPPED_TX_QUEUES = {"radio-up", "host-priority", "host-bulk"}


def bridge_queue_drops(db, lives):
    """Each queue's capacity, peak and drops over the capture, rebased as analyze does: the uptime
    that dates a restart is the C6's, so the P4's queues rebase only when they fall."""
    rows = db.q("SELECT q.status_id, q.queue, q.capacity, q.high_water, q.dropped "
                "FROM bridge_queue q JOIN bridge_status s ON s.id = q.status_id "
                "ORDER BY s.id, q.rowid")
    queues = {}  # name -> [capacity, peak, dropped, prev dropped, prev life]
    for status_id, name, capacity, high_water, dropped in rows:
        life = lives.get(status_id, 0)
        q = queues.get(name)
        if q is None:
            queues[name] = [capacity, high_water, 0, dropped, life]
            continue
        q[0] = capacity
        q[1] = max(q[1], high_water)
        q[2] += since_boot_delta(dropped, q[3], name not in P4_QUEUES and life != q[4])
        q[3], q[4] = dropped, life
    return queues


def bridge_queues(queues):
    """Each queue's since-boot peak against its size, and what it dropped during the capture."""
    if not queues:
        print("  no queues reported")
        return
    for name, (capacity, peak, dropped, _, _) in queues.items():
        print(f"  queue {name}  peak {peak}/{capacity} bytes ({pct(peak, capacity)})  "
              f"dropped {dropped}")
        sql = ("SELECT s.id, s.rx_at, s.uptime_ms, q.capacity, q.high_water, q.dropped "
               "FROM bridge_queue q JOIN bridge_status s ON s.id = q.status_id "
               f"WHERE q.queue = '{name}' ORDER BY s.id")
        if dropped:
            flag("WARN", "bridge", f"bridge queue {name} dropped {dropped} during the capture", sql)
        if capacity and peak >= 0.9 * capacity:
            flag("WARN", "bridge",
                 f"bridge queue {name} peaked at {pct(peak, capacity)} of its {capacity} bytes "
                 "since the bridge booted: near full, so its WARTUI_* size is the lever", sql)


RADIO_LINK_COUNTERS = ("packets", "crc_fail", "bad_magic", "seq_gap", "uart_errors",
                "radio_crc_fail", "radio_bad_magic", "radio_seq_gap", "radio_uart_errors")


def bridge_radio_link(db, lives):
    """The P4–C6 UART link's counters over the capture, rebased across restarts.

    The uptime that dates a restart is the C6's. The `radio_*` counters restart with it; the P4's
    five run on, so they rebase only when they fall, as `RadioLinkLoss::advance` does. A P4 reboot
    whose counters regrow past the last row reads as no reboot, which is rare and only undercounts.
    """
    cols = ", ".join(f"radio_link_{c}" for c in RADIO_LINK_COUNTERS)
    rows = db.q(f"SELECT id, {cols} FROM bridge_status ORDER BY id")
    if not rows:
        return
    sums = dict.fromkeys(RADIO_LINK_COUNTERS, 0)
    for prev, cur in zip(rows, rows[1:]):
        restarted = lives.get(cur[0], 0) != lives.get(prev[0], 0)
        for i, c in enumerate(RADIO_LINK_COUNTERS, start=1):
            sums[c] += since_boot_delta(cur[i], prev[i], restarted and c.startswith("radio_"))
    print("  radio link " + "  ".join(f"{c} {sums[c]}" for c in RADIO_LINK_COUNTERS))
    sql = f"SELECT id, rx_at, uptime_ms, {cols} FROM bridge_status ORDER BY id"
    # A C6 restart breaks the seq the P4 hears exactly once, which is expected.
    restarts = lives.get(rows[-1][0], 0) - lives.get(rows[0][0], 0)
    unexplained = {**sums, "seq_gap": max(sums["seq_gap"] - restarts, 0)}
    errors = {c: unexplained[c] for c in RADIO_LINK_COUNTERS
              if c != "packets" and unexplained[c]}
    if errors:
        beyond = f" (seq_gap past {restarts} restart(s))" if restarts and "seq_gap" in errors else ""
        flag("WARN", "bridge",
             "UART link errors between P4 and C6: "
             + ", ".join(f"{c} {n}" for c, n in errors.items()) + beyond, sql)


def bridge_host_uart(db):
    """P4 host receive polls that saw one or more line errors or overflows, plus that receive's
    restarts, over the capture: host bytes lost or corrupted.

    A P4 count, so it rebases only when it falls, as `BridgeLoss::host_uart_errors` does. Each
    restart also logs its reason, `host UART receive stopped (…)`, `host UART receive overflowed`
    or `host UART reader lost its place …`, and an `update-device` update rewinds over any loss it
    costs.
    """
    rows = db.q("SELECT host_uart_errors FROM bridge_status ORDER BY id")
    if not rows:
        return
    total = sum(since_boot_delta(cur[0], prev[0], False) for prev, cur in zip(rows, rows[1:]))
    print(f"  host link  host_uart_errors {total}")
    if total:
        flag("WARN", "bridge",
             f"{total} P4 host receive polls saw line errors or overflows, or restarted the "
             "receive: host frames were lost or corrupted on the way in; the log's `host UART` "
             "lines name each restart's reason",
             "SELECT id, rx_at, uptime_ms, host_uart_errors FROM bridge_status ORDER BY id")


def bridge_fan(db):
    """The carrier's lid fan over the capture: the duties it ran and the speeds it read.

    Both columns are NULL with no carrier, and `fan_rpm` before the bridge's first tach window
    and after a duty change, until the first window that began after it.
    """
    rows = db.q("SELECT fan_duty, fan_rpm FROM bridge_status WHERE fan_duty IS NOT NULL")
    if not rows:
        print("  fan  none reported (no carrier)")
        return
    duties = [r[0] for r in rows]
    rpms = [r[1] for r in rows if r[1] is not None]
    print(f"  fan  duty {min(duties)}..{max(duties)}% ({len(set(duties))} distinct)  "
          f"rpm {spread(rpms)}")
    # 20 % is `FanDuty::TURNS_FROM`: below it the fan may stop by design.
    stopped = sum(1 for duty, rpm in rows if duty >= 20 and rpm == 0)
    if stopped:
        flag("WARN", "bridge",
             f"fan stopped in {stopped} status row(s): no tach pulse at 20% or more, so it "
             "was unplugged or stalled",
             "SELECT id, rx_at, uptime_ms, fan_duty, fan_rpm FROM bridge_status "
             "WHERE fan_duty >= 20 AND fan_rpm = 0 ORDER BY id")


def bridge_health(db):
    """The bridge's own chips over the capture: the P4's and the C6's die temperatures, and the
    C6's heap.

    Each column is NULL when its read failed; the `c6_*` columns are NULL too until the C6 has sent
    its first health report since it booted.
    """
    rows = db.q(
        "SELECT p4_die_temp_c, c6_die_temp_c, c6_vdd_mv, c6_heap_free, c6_heap_high_water "
        "FROM bridge_status ORDER BY id"
    )
    if not rows:
        return
    p4 = [r[0] for r in rows if r[0] is not None]
    c6 = [r[1] for r in rows if r[1] is not None]
    vdd = [r[2] for r in rows if r[2] is not None]
    free = [r[3] for r in rows if r[3] is not None]
    high = [r[4] for r in rows if r[4] is not None]

    def temps(values):
        return f"{min(values)}..{max(values)} °C" if values else "no reading"

    print(f"  die temp  P4 {temps(p4)}  C6 {temps(c6)}")
    if vdd:
        print(f"  C6 rail   {min(vdd)}..{max(vdd)} mV")
    if free:
        print(f"  C6 heap   free min {min(free)}  last {free[-1]}  "
              f"high water {max(high) if high else 'n/a'}")
    else:
        print("  C6 heap   no health report")


def bridge_slots(db):
    """Each slot that went off the bus after it was first present: when, and for how long.

    `slots_present` is the P4's mask, bit n for the slot whose byte is n. A slot is absent after
    five failed transfers over at least a second, and the engine drops its node from the plan on
    that `Status` (`on_bus`). A bridge restart (`uptime_ms` falls) drops every slot at once, so an
    absence that begins on the first row after one is the bridge's, not its node's.
    """
    rows = db.q("SELECT rx_at, uptime_ms, slots_present FROM bridge_status ORDER BY id")
    if not rows:
        return
    first = [label(slot_name(k)) for k in range(MAX_SLOTS) if rows[0][2] >> k & 1]
    last = [label(slot_name(k)) for k in range(MAX_SLOTS) if rows[-1][2] >> k & 1]
    print(f"  slots  first {' '.join(first) or 'none'}  last {' '.join(last) or 'none'}")
    restarts = {i for i in range(1, len(rows)) if rows[i][1] < rows[i - 1][1]}
    restart_spells = set()  # row indices of restarts that some slot's absence began on
    for k in range(MAX_SLOTS):
        seen = False
        gone = None  # row index the current absence began on
        spells = []  # (row index it began on, ms or None while still absent at the end)
        for i, (at, _, mask) in enumerate(rows):
            present = bool(mask >> k & 1)
            if present and gone is not None:
                spells.append((gone, at - rows[gone][0]))
                gone = None
            elif not present and seen and gone is None:
                gone = i
            seen = seen or present
        if gone is not None:
            spells.append((gone, None))
        restart_spells |= {i for i, _ in spells if i in restarts}
        spells = [(i, ms) for i, ms in spells if i not in restarts]
        if not spells:
            continue
        slot = label(slot_name(k))
        for i, ms in spells[:5]:
            span = f"for {dur(ms)}" if ms is not None else "to the end"
            print(f"  slot {slot} off the bus at {rel(rows[i][0])} {span}")
        if len(spells) > 5:
            print(f"  slot {slot} off the bus {len(spells) - 5} more time(s)")
        flag("WARN", "bridge",
             f"slot {slot} dropped off the bus {len(spells)} time(s) mid-capture: its node lost "
             "power, crashed or was unplugged, or the operator power-cycled it",
             f"SELECT id, rx_at, uptime_ms, slots_present FROM bridge_status "
             f"WHERE (slots_present >> {k}) & 1 = 0 ORDER BY id")
    for i in sorted(restart_spells):
        print(f"  bridge restart at {rel(rows[i][0])}: all slots absent until their nodes "
              "answered")


def supply_losses(db):
    """Each node supply loss the bridge reported, in capture time, as a list of dicts.

    The `supply_*` columns are the P4's since its boot, NULL with no carrier. A loss is a row whose
    `supply_lost` rose over the row before, or one counted in the first row, before the capture
    (`before`). A fall is a P4 reboot restarting its count: a new baseline, not a loss. Its times
    are on `uptime_ms`'s clock, so a row dates one as `rx_at - (uptime_ms - supply_lost_at_ms)`,
    and a C6 restart re-dates them, reading 0 for a stamp from before its life. Its return is the
    first row from then on, while `supply_lost` holds, that no longer counts the supply out. That
    row's `supply_back_at_ms` dates the return when it is non-zero and on the row's clock (`back`);
    otherwise the return came by that row (`back_by`).
    `firmware/p4-bridge/src/carrier.rs` says when the P4 takes the supply as lost and back.
    """
    rows = db.q(
        "SELECT id, rx_at, uptime_ms, supply_lost, supply_lost_at_ms, supply_back_at_ms, "
        "supply_out FROM bridge_status WHERE supply_lost IS NOT NULL ORDER BY id"
    )
    losses = []
    for i, (row_id, at, up, lost, lost_at, _, _) in enumerate(rows):
        prev = rows[i - 1] if i else None
        if prev is None:
            count, before = lost, True
        else:
            # A C6 restart drops `uptime_ms` and keeps the P4's count, so only a fall says the P4
            # restarted, and it starts a new baseline.
            count, before = max(lost - prev[3], 0), False
        if not count or lost_at is None:
            continue
        loss = {"id": row_id, "prev_id": prev[0] if prev else row_id, "count": count,
                "before": before, "lost": at - (up - lost_at), "back": None, "back_by": None,
                "back_id": None, "ms": None}
        for later in rows[i:]:
            l_id, l_at, l_up, l_lost, l_lost_at, l_back, l_out = later
            if l_lost != lost:
                break  # another loss, or a P4 reboot, before a return
            if l_out:
                continue
            loss["back_id"] = l_id
            if l_back and l_back <= l_up and l_back >= (l_lost_at or 0):
                loss["back"] = l_at - (l_up - l_back)
                # The P4's stamps time it exactly while both are on one C6 life's clock.
                same = l_lost_at == lost_at and lost_at != 0
                loss["ms"] = l_back - l_lost_at if same else loss["back"] - loss["lost"]
            else:
                loss["back_by"] = l_at  # a C6 restart since the return cleared its stamp
            break
        losses.append(loss)
    return losses


def supply_loss_near(losses, at):
    """The reported loss whose outage `at` falls in or within SUPPLY_NEAR_MS of, or None."""
    for loss in losses:
        end = next((t for t in (loss["back"], loss["back_by"]) if t is not None), loss["lost"])
        if loss["lost"] - SUPPLY_NEAR_MS <= at <= end + SUPPLY_NEAR_MS:
            return loss
    return None


def bridge_supply(ctx):
    """The node supply losses the bridge reported: when each began, when it came back and how
    long it lasted. `main` reads them before the nodes section, which names a loss as the cause
    of a fleet-wide restart.
    """
    losses = ctx.get("supply_losses", [])
    if not ctx.get("supply_reported"):
        print("  node supply  none reported (no carrier, or node power out of reach)")
        return
    if not losses:
        print("  node supply  never lost")
        return
    for loss in losses:
        times = f"{loss['count']} losses, the last" if loss["count"] > 1 else "lost"
        when = "before the capture, " if loss["before"] else ""
        if loss["back"] is not None:
            span = f"back at {rel(loss['back'])} after {loss['ms'] / 1000:.1f} s"
        elif loss["back_by"] is not None:
            span = f"back by {rel(loss['back_by'])}"
        else:
            span = "not back by the end"
        print(f"  node supply  {times} {when}at {rel(loss['lost'])}, {span}")
        if loss["before"]:
            continue
        last = loss["back_id"] or loss["id"]
        if loss["ms"] is not None:
            length = f"for {loss['ms'] / 1000:.1f} s"
        elif loss["back_by"] is not None:
            length = f"until {rel(loss['back_by'])} at the latest"
        else:
            length = "until the end"
        flag("WARN", "bridge",
             f"node supply lost at {rel(loss['lost'])} {length} (reported by the bridge)"
             + (f", {loss['count']} times since the row before" if loss["count"] > 1 else ""),
             "SELECT id, rx_at, uptime_ms, supply_lost, supply_lost_at_ms, supply_back_at_ms, "
             f"supply_out FROM bridge_status WHERE id BETWEEN {loss['prev_id']} AND {last} "
             "ORDER BY id")


BLUETOOTH_COUNTERS = ("pairings", "failed_pairings", "unbonded_kicks", "resynced_bytes",
                      "dropped_writes")


def served_mtu(bridge_fw):
    """The ATT MTU the C6 serves on device firmware `bridge_fw`, `capture.bridge_fw`.

    WANTED_MTU for a capture that names no version.
    """
    version = re.match(r"(\d+)\.(\d+)\.(\d+)", bridge_fw or "")
    if version and tuple(map(int, version.groups())) < WANTED_MTU_SINCE:
        return EARLIER_MTU
    return WANTED_MTU


def bridge_bluetooth(db, ctx, lives):
    """The Bluetooth host link, from `bridge_bluetooth`: the central and the C6's counters over
    the capture.

    The counters are the C6's since its boot. The C6 restarts with the P4, and on its own when its
    Bluetooth host stops. A reply's uptime is the C6's, so either shows as a restart, and the
    counters rebase on one and whenever they fall, as analyze's `BluetoothLoss` does.

    A reply's owner is who held the host queue as it was sent, and the bridge sends replies only to
    that host. So every row names this capture's own link, and no row is written while another host
    holds the bridge: a takeover is a gap in the replies, not a row.
    """
    cols = ", ".join(f"b.{c}" for c in BLUETOOTH_COUNTERS)
    rows = db.q(
        "SELECT s.id, s.rx_at, b.owner, b.central_mtu, b.last_disconnect, "
        f"{cols} FROM bridge_status s JOIN bridge_bluetooth b ON b.status_id = s.id "
        "ORDER BY s.id"
    )
    if not rows:
        return
    link = ctx.get("link")
    owners = Counter(r[2] for r in rows)
    print("  bluetooth host  owner " + "  ".join(f"{o} ({owners[o]} rows)" for o in sorted(owners)))
    sums = dict.fromkeys(BLUETOOTH_COUNTERS, 0)
    for prev, cur in zip(rows, rows[1:]):
        restarted = lives.get(cur[0], 0) != lives.get(prev[0], 0)
        for i, c in enumerate(BLUETOOTH_COUNTERS, start=5):
            sums[c] += since_boot_delta(cur[i], prev[i], restarted)
    print("  bluetooth host  " + "  ".join(f"{c} {sums[c]}" for c in BLUETOOTH_COUNTERS))
    mtus = sorted({r[3] for r in rows if r[3] is not None})
    print(f"  bluetooth host  central MTU {', '.join(map(str, mtus)) or 'none connected'}")
    sql = (f"SELECT s.id, s.rx_at, s.uptime_ms, b.owner, b.central_mtu, b.last_disconnect, {cols} "
           "FROM bridge_status s JOIN bridge_bluetooth b ON b.status_id = s.id ORDER BY s.id")

    if sums["resynced_bytes"]:
        flag("WARN", "bluetooth",
             f"resynced_bytes {sums['resynced_bytes']}: P4 to C6 packets of the host stream were "
             "lost, and each loss cost the frame it was in", sql)
    if sums["dropped_writes"]:
        flag("WARN", "bluetooth",
             f"dropped_writes {sums['dropped_writes']}: bytes a host wrote were lost on the C6, "
             "whose queue to the P4 stayed full", sql)
    if sums["unbonded_kicks"] or sums["failed_pairings"]:
        flag("INFO", "bluetooth",
             f"unbonded_kicks {sums['unbonded_kicks']}, failed_pairings "
             f"{sums['failed_pairings']}: a host with no bond tried to connect or had its bond "
             "cleared while connected, or a pairing failed", sql)

    # The bridge answers only the host that holds it, so any other owner is a reply that reached
    # the wrong host. A simulated capture names no link.
    strays = {o: n for o, n in owners.items() if link and o != link}
    if strays:
        flag("WARN", "bluetooth",
             "status replies name "
             + ", ".join(f"{o} ({n} rows)" for o, n in sorted(strays.items()))
             + f" as the bridge's host in a {link} capture: the bridge answers only the host that "
             "holds it", sql)

    # Over Bluetooth a gap in the replies is a lost link or a USB host's takeover. The host stays
    # connected through a takeover, so the C6's latest disconnect reason tells them apart: it
    # changes across a lost link, unless the link drops twice running for one reason.
    if link == "bluetooth":
        gaps = [(prev, cur) for prev, cur in zip(rows, rows[1:])
                if cur[1] - prev[1] > 3 * STATUS_INTERVAL_MS]
        for prev, cur in gaps[:8]:
            if cur[4] == prev[4]:
                why = ("last disconnect unchanged: the host stayed connected, as through a USB "
                       "takeover, or the link dropped again for the same reason")
            else:
                why = (f"the link dropped: last disconnect 0x{cur[4]:02X} "
                       f"({HCI_REASONS.get(cur[4], 'unnamed')})")
            print(f"  bluetooth host  no reply for {dur(cur[1] - prev[1])} after {rel(prev[1])}; "
                  + why)

    # Where last_disconnect changed to a code other than none. The first row is only a baseline:
    # its code can predate the capture.
    codes = [(cur, cur[4]) for prev, cur in zip(rows, rows[1:]) if cur[4] and cur[4] != prev[4]]
    for r, code in codes[:8]:
        print(f"  bluetooth host  last disconnect 0x{code:02X} "
              f"({HCI_REASONS.get(code, 'unnamed')}) by {rel(r[1])}")
    if codes:
        seen = sorted({code for _, code in codes})
        worst = any(code in (0x08, 0x3D) for code in seen)
        flag("WARN" if worst else "INFO", "bluetooth",
             "last disconnect reason(s) "
             + ", ".join(f"0x{c:02X} {HCI_REASONS.get(c, 'unnamed')}" for c in seen), sql)

    served = served_mtu(ctx.get("bridge_fw"))
    slow = [m for m in mtus if m < served]
    if slow:
        flag("WARN", "bluetooth",
             f"a central at MTU {', '.join(map(str, slow))}, below the {served} the C6 "
             "serves: smaller writes and notifications, so a slower link",
             "SELECT s.id, s.rx_at, b.central_mtu FROM bridge_status s JOIN bridge_bluetooth b "
             f"ON b.status_id = s.id WHERE b.central_mtu < {served} ORDER BY s.id")


def host(db, ctx):
    section("host status")
    order = ["at", "frames", "duplicate_batches", "garbled", "undecodable", "incompatible",
             "lag_peak_us", "store_written", "store_dropped", "store_queue_peak",
             "store_commit_peak_us", "throttled", "soc_temp_mc", "battery_mv", "battery_ma",
             "battery_pct"]
    # Before the rows: a disk full from the start keeps none of them.
    kv = ctx.get("kv", {})
    failed = kv.get("capture.rows_write_failed")
    if failed:
        dropped = kv.get("capture.rows_queue_dropped")
        line = f"  rows lost to failed writes {failed}"
        if dropped is not None:
            line += f"  to a full queue {dropped}  in all {int(failed) + int(dropped)}"
        print(line)
        flag("WARN", "host", f"{failed} rows lost to failed writes, as on a full disk: the log's "
             "`dropping N rows` lines say why",
             "SELECT k, v FROM kv WHERE k LIKE 'capture.rows%'")
    ended = kv.get("capture.ended_by")
    if ended:
        why = {"low_space": "the disk was nearly full", "disk_full": "a write found the disk full"}
        why = why.get(ended, ended)
        print(f"  ended by wartui: {why}")
        flag("INFO", "host", f"wartui ended the capture itself: {why}",
             "SELECT v FROM kv WHERE k = 'capture.ended_by'")
    rows = [dict(zip(order, r)) for r in db.q(f"SELECT {', '.join(order)} FROM host_status "
                                               "ORDER BY id")]
    if not rows:
        print("  no rows")
        return
    first, last = rows[0], rows[-1]
    deltas = {}
    for c in ("frames", "duplicate_batches", "garbled", "undecodable", "incompatible",
              "store_written", "store_dropped"):
        deltas[c] = last[c] - first[c]
    print("  " + "  ".join(f"{k} {v}" for k, v in deltas.items()))
    for c in ("lag_peak_us", "store_queue_peak", "store_commit_peak_us"):
        print(f"  {c:<22}{spread([r[c] for r in rows])}")
    # The engine's `behind_us`: wider over Bluetooth, which delivers once per connection interval.
    line_us = 500_000 if ctx.get("link") == "bluetooth" else 100_000
    behind = sum(1 for r in rows if r["lag_peak_us"] >= line_us)
    if behind:
        flag("WARN" if behind > 5 else "INFO", "host",
             f"host read the link >={line_us // 1000} ms behind the bridge in {behind} of "
             f"{len(rows)} samples (heartbeats read then are history)",
             f"SELECT at, lag_peak_us FROM host_status WHERE lag_peak_us >= {line_us}")
    for c, sev in (("store_dropped", "WARN"), ("garbled", "WARN"), ("undecodable", "WARN"),
                   ("incompatible", "WARN")):
        if deltas.get(c):
            flag(sev, "host", f"host_status {c} rose by {deltas[c]} over the capture",
                 f"SELECT at, {c} FROM host_status ORDER BY id")
    gaps = [(a["at"], b["at"] - a["at"]) for a, b in zip(rows, rows[1:])]
    long_gaps = [(at, g) for at, g in gaps if g > 15_000]
    for at, g in long_gaps[:5]:
        print(f"  no host sample for {dur(g)} after {rel(at)}")
    if long_gaps:
        flag("WARN", "host",
             f"{len(long_gaps)} gap(s) over 15 s between 5 s host samples: the host stalled, "
             "slept or lost power",
             "SELECT at, at - LAG(at) OVER (ORDER BY id) gap FROM host_status ORDER BY gap DESC")
    words = [r["throttled"] for r in rows if r["throttled"] is not None]
    if words:
        under = sum(1 for w in words if w & 1)
        thr = sum(1 for w in words if w & 4)
        print(f"  pi throttle: under-voltage now in {under}, throttled now in {thr} of "
              f"{len(words)}; since-boot bits {words[-1] >> 16:#06b}")
        if under:
            flag("WARN", "power", f"Pi reported under-voltage in {under} samples",
                 "SELECT at, throttled FROM host_status WHERE throttled & 1")
    temps = [r["soc_temp_mc"] for r in rows if r["soc_temp_mc"] is not None]
    if temps:
        print(f"  host temp C  max {max(temps) / 1000:.1f}  p50 "
              f"{statistics.median(temps) / 1000:.1f}")
        if max(temps) > 80_000:
            flag("WARN", "power", f"host reached {max(temps) / 1000:.1f} C")
    mv = [r["battery_mv"] for r in rows if r["battery_mv"] is not None]
    if mv:
        print(f"  battery V  first {mv[0] / 1000:.2f}  last {mv[-1] / 1000:.2f}  "
              f"min {min(mv) / 1000:.2f}")
    charge = [r["battery_pct"] for r in rows if r["battery_pct"] is not None]
    if charge:
        print(f"  battery %  first {charge[0]}  last {charge[-1]}  min {min(charge)}")
    ma = [r["battery_ma"] for r in rows if r["battery_ma"] is not None]
    if ma:
        discharging = sum(1 for a in ma if a < 0)
        print(f"  battery mA  {spread(ma)}  discharging in {discharging} of {len(ma)} samples")
        if discharging > 0.9 * len(ma) and mv and mv[0] - mv[-1] > 200:
            flag("WARN", "power",
                 f"host ran on its battery the whole capture: {mv[0] / 1000:.2f} V -> "
                 f"{mv[-1] / 1000:.2f} V, current negative in {pct(discharging, len(ma))} "
                 "of samples (not charging)",
                 "SELECT at, battery_mv, battery_ma FROM host_status ORDER BY id")


def observations(db, ctx):
    section("observations")
    total = db.one("SELECT COUNT(*) FROM observation")
    print(f"  rows {total}")
    if not total:
        # With no device a capture may take cells alone, which have a table of their own.
        if not (ctx["no_device"] and db.one("SELECT COUNT(*) FROM cell_observation")):
            flag("WARN", "sightings", "no observations at all")
        return
    for k, n in db.q("SELECT kind, COUNT(*) FROM observation GROUP BY 1"):
        print(f"  kind {k}: {n}")
    kinds = dict(db.q("SELECT kind, COUNT(*) FROM observation GROUP BY 1"))
    if kinds.get("ble"):
        # A BLE row's ssid is the advertised name, empty when the advertiser sent none.
        named = db.one("SELECT COUNT(*) FROM observation WHERE kind='ble' AND LENGTH(ssid) > 0")
        print(f"  ble named: {named} ({pct(named, kinds['ble'])})")
    unknown = {k: n for k, n in kinds.items() if k not in ("wifi", "ble")}
    if unknown:
        flag("WARN", "sightings", f"observations of unknown kind {unknown}: the export skips them",
             "SELECT kind, COUNT(*) FROM observation GROUP BY 1")
    if ctx.get("ble_nodes") and not kinds.get("ble"):
        flag("WARN", "sightings",
             "a node held the Bluetooth job but no ble observation was stored",
             "SELECT * FROM assignment WHERE ble=1")
    sec = db.q("SELECT security, COUNT(*) FROM observation GROUP BY 1 ORDER BY 2 DESC")
    print("  security " + "  ".join(f"{s} {n}" for s, n in sec))
    und = dict(sec).get("[UNDEFINED]", 0)
    if und:
        flag("INFO", "decode", f"{und} observations with security [UNDEFINED] ({pct(und, total)})",
             "SELECT channel, kind, COUNT(*) FROM observation WHERE security='[UNDEFINED]' "
             "GROUP BY 1,2")

    print("  by node: rows / distinct bssid / channels")
    per_node = db.q("SELECT slot, COUNT(*), COUNT(DISTINCT bssid), MIN(rx_at), MAX(rx_at) "
                    "FROM observation WHERE slot IS NOT NULL GROUP BY 1 ORDER BY 1")
    for slot, n, distinct, lo, hi in per_node:
        if not wanted(ctx, slot):
            continue
        chans = [c for (c,) in db.q("SELECT DISTINCT channel FROM observation WHERE slot=? "
                                    "ORDER BY 1", (slot,))]
        print(f"    {label(slot)}  {n}  {distinct}  {rel(lo)}..{rel(hi)}  ch {chans}")
        assigned = ctx.get("assigned", {}).get(slot)
        if assigned:
            off5 = [c for c in chans if c > 14 and c not in assigned]
            if off5:
                cnt = db.one(
                    f"SELECT COUNT(*) FROM observation WHERE slot=? AND channel IN "
                    f"({','.join('?' * len(off5))})", (slot, *off5))
                print(f"           5 GHz rows on channels never assigned to it: {off5} ({cnt})")
    first_obs = db.one("SELECT MIN(rx_at) FROM observation")
    if ctx.get("start") and first_obs and first_obs - ctx["start"] > 120_000:
        first_hb = min((h[2] for hs in ctx.get("hb", {}).values() for h in hs), default=None)
        print(f"  first sighting {rel(first_obs)}; first heartbeat {rel(first_hb)}")
        flag("WARN", "startup",
             f"nothing was stored for {dur(first_obs - ctx['start'])} after the capture began "
             f"(first heartbeat {rel(first_hb)})",
             "SELECT MIN(rx_at) - (SELECT started_at FROM capture) FROM observation")
    heartbeating = set(ctx.get("hb", {}))
    sighting = {r[0] for r in per_node}
    for slot in sorted(heartbeating - sighting):
        if slot not in ctx.get("ble_nodes", set()):
            flag("WARN", "sightings",
                 f"{label(slot)} heartbeated but stored no observations")
    # A frame carries its slot and only a heartbeat names the board, so a slot can store
    # sightings before its first heartbeat: a short capture, or a node that never ended a sweep.
    for slot in sorted(sighting - heartbeating):
        flag("INFO", "sightings",
             f"{label(slot)} stored observations but no heartbeat, so the capture does not know "
             "the slot's board",
             f"SELECT COUNT(*), MIN(rx_at), MAX(rx_at) FROM observation WHERE slot='{slot}'")
    pool_seen = {c for (c,) in db.q("SELECT DISTINCT channel FROM observation WHERE kind='wifi'")}
    assigned_all = set().union(*ctx.get("assigned", {}).values()) if ctx.get("assigned") else set()
    never = sorted(assigned_all - pool_seen)
    if never:
        print(f"  assigned channels with no sighting at all: {never}")

    # Sighting silence while the node still heartbeats. A stretch in which the listen rows show
    # the node received frames is quiet air on its channels, not a node that stopped reporting.
    # Only listen rows whose whole beat lies inside the gap count: the first row after the last
    # sighting covers the beat before it, when the node was still reporting.
    # Frames decide, not beacons: a node reports a network again only after a 5 dB gain or five
    # minutes (crates/wartui-proto/src/dedup.rs), so beacons without sightings are normal here.
    gaps_sql = ("SELECT slot, rx_at, gap FROM (SELECT slot, rx_at, rx_at - LAG(rx_at) OVER "
                "(PARTITION BY slot ORDER BY id) gap FROM observation WHERE slot IS NOT NULL) "
                "WHERE gap > 120000")
    silent = db.q(gaps_sql + " ORDER BY gap DESC LIMIT 20")
    hb = ctx.get("hb", {})
    has_listen = "listen" in db.tables and db.one("SELECT COUNT(*) FROM listen")
    hits = []
    for slot, rx, gap in silent:
        beats = sum(1 for h in hb.get(slot, []) if rx - gap < h[2] < rx)
        if beats > 3:
            frames = (db.one("SELECT COALESCE(SUM(frames), 0) FROM listen WHERE slot=? AND "
                             "rx_at > ? AND rx_at <= ?", (slot, rx - gap + ASSIGNED_BEAT_MS, rx))
                      if has_listen else 0)
            hits.append((slot, rx, gap, beats, frames))
    for slot, rx, gap, beats, frames in hits[:8]:
        meanwhile = f"; it received {frames} frames meanwhile" if frames else ""
        print(f"  {label(slot)} stored no sighting for {dur(gap)} before {rel(rx)} while sending "
              f"{beats} heartbeats{meanwhile}")
    quiet = sum(1 for h in hits if h[4])
    if len(hits) - quiet:
        flag("WARN", "sightings",
             f"{len(hits) - quiet} stretch(es) over 2 min where a node heartbeated but stored no "
             "sighting", gaps_sql)
    if quiet:
        flag("INFO", "sightings",
             f"{quiet} stretch(es) over 2 min with no sighting while the node received frames: "
             "quiet air on its channels",
             "SELECT g.slot, g.rx_at, g.gap, (SELECT SUM(frames) FROM listen l WHERE "
             f"l.slot=g.slot AND l.rx_at > g.rx_at - g.gap + {ASSIGNED_BEAT_MS} AND "
             "l.rx_at <= g.rx_at) frames FROM "
             f"({gaps_sql}) g")

    odd = db.q(
        "SELECT SUM(bssid = zeroblob(6)), SUM(hex(bssid) = 'FFFFFFFFFFFF'), "
        "SUM(length(bssid) != 6), SUM(rssi >= 0 OR rssi < -110), SUM(ssid IS NULL), "
        "SUM(length(ssid) = 0) FROM observation WHERE kind='wifi'")[0]
    labels = ["zero bssid", "broadcast bssid", "bssid not 6 bytes", "rssi outside -110..-1",
              "ssid NULL", "ssid empty (hidden)"]
    print("  " + "  ".join(f"{l} {v or 0}" for l, v in zip(labels, odd)))
    for l, v in zip(labels[:4], odd[:4]):
        if v:
            flag("INFO" if l == "zero bssid" else "WARN", "decode",
                 f"{v} wifi observations with {l}"
                 + (" (export drops them; see whether several nodes heard them at once)"
                    if l == "zero bssid" else ""),
                 "SELECT * FROM observation WHERE kind='wifi' LIMIT 20")
    mcast = db.one("SELECT COUNT(*) FROM observation WHERE kind='wifi' AND "
                   "instr('13579BDF', substr(hex(bssid), 2, 1)) > 0")
    if mcast:
        print(f"  multicast-bit bssid {mcast}")
        flag("WARN", "decode", f"{mcast} wifi observations whose bssid has the multicast bit set",
             "SELECT hex(bssid), COUNT(*) FROM observation WHERE kind='wifi' AND "
             "instr('13579BDF', substr(hex(bssid), 2, 1)) > 0 GROUP BY 1")
    # A node's rows only: a node tunes only the scan table, so a channel outside it is a decode
    # to look at. A source beside the nodes hears what its radio hears, 6 GHz included.
    off = db.q(f"SELECT channel, COUNT(*) FROM observation WHERE kind='wifi' AND slot IS NOT NULL "
               f"AND channel NOT IN ({','.join(map(str, SCAN_CHANNELS))}) GROUP BY 1")
    if off:
        print("  channels outside the scan table: "
              + "  ".join(f"{c}:{n}" for c, n in off))
        flag("WARN", "decode",
             f"{sum(n for _, n in off)} node wifi observations on channels outside the scan table "
             f"{[c for c, _ in off]}",
             "SELECT channel, slot, COUNT(*) FROM observation WHERE slot IS NOT NULL "
             "AND channel NOT IN (...) "
             "GROUP BY 1, 2")

    # The fleet's rows alone: a host source's `rx_at` is when it heard the network, up to 30 s
    # before the row was stored, so it steps back with the clock right.
    rev = db.one("SELECT COUNT(*) FROM (SELECT rx_at - LAG(rx_at) OVER (ORDER BY id) d "
                 f"FROM observation WHERE source = {FLEET}) WHERE d < -2000")
    if rev:
        flag("WARN", "clock", f"node observation rx_at stepped back by >2 s {rev} time(s)",
             "SELECT id, rx_at, rx_at - LAG(rx_at) OVER (ORDER BY id) d FROM observation "
             f"WHERE source = {FLEET} ORDER BY d LIMIT 10")

    # Fleet-wide throughput over time, in 5-minute buckets.
    start = ctx.get("start") or db.one("SELECT MIN(rx_at) FROM observation")
    buckets = dict(db.q("SELECT (rx_at - ?) / 300000, COUNT(*) FROM observation GROUP BY 1",
                        (start,)))
    if buckets:
        lo, hi = min(buckets), max(buckets)
        series = [buckets.get(b, 0) for b in range(lo, hi + 1)]
        print(f"  rows per 5 min  {spread(series)}")
        empty = [b for b in range(lo, hi + 1) if not buckets.get(b)]
        if empty:
            print(f"  empty 5-min windows at +{', +'.join(str(b * 5) + 'm' for b in empty[:10])}")


# How far apart two fixes are before the survey counts the receiver as having moved: several
# times the accuracy a drive's fixes report, so a parked receiver's scatter is not distance.
MOVED_M = 25


def meters_between(lat0, lon0, lat1, lon1):
    """The great-circle distance between two positions, in meters."""
    p0, p1 = math.radians(lat0), math.radians(lat1)
    dl = math.radians(lon1 - lon0)
    h = (math.sin((p1 - p0) / 2) ** 2
         + math.cos(p0) * math.cos(p1) * math.sin(dl / 2) ** 2)
    return 2 * 6_371_000 * math.asin(min(1, math.sqrt(h)))


def fixes_of(db):
    """Every distinct fix the sightings carry, as (pos_at, lat, lon), oldest first."""
    return db.q("SELECT pos_at, lat, lon FROM observation WHERE pos_at IS NOT NULL AND lat IS NOT "
                "NULL GROUP BY pos_at ORDER BY pos_at")


def track(fixes):
    """Walk `fixes` as (meters, speeds, jumps): the ~distance driven, the speed in m/s between
    each pair of fixes, and each jump faster than 250 km/h as (pos_at, meters, seconds)."""
    jumps = []
    speeds = []
    for (t0, a0, o0), (t1, a1, o1) in zip(fixes, fixes[1:]):
        dt = (t1 - t0) / 1000
        if dt <= 0:
            continue
        d = meters_between(a0, o0, a1, o1)
        speeds.append(d / dt)
        if d / dt > 70 and d > 200:
            jumps.append((t1, d, dt))
    # Distance is summed between fixes at least MOVED_M apart, so the scatter of a parked
    # receiver adds nothing. Only sightings carry positions, so a stretch with none adds its
    # straight line, and a jump adds nothing.
    meters = 0.0
    anchor = fixes[0] if fixes else None
    for t1, a1, o1 in fixes[1:]:
        t0, a0, o0 = anchor
        d = meters_between(a0, o0, a1, o1)
        if d < MOVED_M:
            continue
        dt = (t1 - t0) / 1000
        if not (dt > 0 and d / dt > 70 and d > 200):
            meters += d
        anchor = (t1, a1, o1)
    return meters, speeds, jumps


def gps(db, ctx):
    section("positions")
    total = db.one("SELECT COUNT(*) FROM observation") or 0
    mix = dict(db.q("SELECT pos_source, COUNT(*) FROM observation GROUP BY 1"))
    print("  sources " + "  ".join(f"{k} {v} ({pct(v, total)})" for k, v in mix.items()))
    if mix.get("none", 0) > 0.05 * total:
        flag("WARN", "gps", f"{pct(mix['none'], total)} of observations have no position",
             "SELECT (rx_at - (SELECT started_at FROM capture))/60000 m, COUNT(*) FROM observation "
             "WHERE pos_source='none' GROUP BY 1")
    if mix.get("static"):
        flag("WARN", "gps", "static positions present: test data, never uploadable")
    ages = [a for (a,) in db.q("SELECT rx_at - pos_at FROM observation WHERE pos_at IS NOT NULL")]
    if ages:
        print(f"  fix age at sighting ms  {spread(ages)}")
        limit = int(ctx.get("settings", {}).get("gps_max_age_ms", 5000))
        stale = sum(1 for a in ages if a > limit)
        if stale:
            flag("WARN", "gps", f"{stale} observations carry a fix older than gps_max_age_ms "
                 f"({limit})", "SELECT * FROM observation WHERE rx_at - pos_at > " + str(limit))
        # The fleet's rows alone: a host source's sighting can be placed by a fix taken after it.
        neg = db.one("SELECT COUNT(*) FROM observation WHERE pos_at IS NOT NULL "
                     f"AND rx_at - pos_at < -1000 AND source = {FLEET}")
        if neg:
            flag("INFO", "clock", f"{neg} observations whose fix is >1 s newer than the sighting "
                 "(pos_at > rx_at): GPS time and host clock disagree")
    acc = [a for (a,) in db.q("SELECT accuracy FROM observation WHERE accuracy IS NOT NULL")]
    if acc:
        print(f"  accuracy m  p50 {pctile(acc, 50):.1f}  p95 {pctile(acc, 95):.1f}  "
              f"max {max(acc):.1f}")
    fixes = fixes_of(db)
    meters, speeds, jumps = track(fixes)
    if meters:
        ctx["km"] = meters / 1000
        print(f"  ~distance km  {meters / 1000:.1f}  (between fixes {MOVED_M} m apart or more, "
              "jumps left out)")
    if speeds:
        print(f"  ~speed km/h between fixes  p50 {pctile(speeds, 50) * 3.6:.0f}  "
              f"p95 {pctile(speeds, 95) * 3.6:.0f}  (inferred from fix spacing)")
        gaps = [(t1 - t0) for (t0, *_), (t1, *_) in zip(fixes, fixes[1:])]
        long = [g for g in gaps if g > 30_000]
        if long:
            print(f"  {len(long)} gaps over 30 s between distinct fixes; longest {dur(max(long))}")
    for t, d, dt in jumps[:5]:
        print(f"  jump {d:.0f} m in {dt:.1f} s at {rel(t)}")
    if jumps:
        flag("INFO", "gps", f"{len(jumps)} position jump(s) faster than 250 km/h",
             "SELECT DISTINCT pos_at, lat, lon FROM observation ORDER BY pos_at")


def radio_time(db, ctx):
    """Each channel group's share of the fleet's Wi-Fi radio time, from the assignment rows: a
    share stands from its row to its slot's next row, or the capture's end, and a node splits its
    time evenly over its share's channels."""
    rows = db.q("SELECT rx_at, slot, epoch, channels, ble FROM assignment ORDER BY id")
    end = ctx.get("end") or db.one("SELECT MAX(rx_at) FROM observation")
    time = [0.0, 0.0, 0.0]
    for k, (at, slot, epoch, bits, is_ble) in enumerate(rows):
        chans = [c for i, c in enumerate(SCAN_CHANNELS) if bits >> i & 1]
        if epoch == 0 or is_ble or not chans or end is None:
            continue
        until = next((r[0] for r in rows[k + 1:] if r[1] == slot), end)
        for c in chans:
            time[channel_group(c)] += max(0, until - at) / len(chans)
    return time


def channel_yield(db, ctx):
    section("yield")
    total = db.one("SELECT COUNT(DISTINCT bssid) FROM observation WHERE kind='wifi'") or 0
    if not total:
        print("  no wifi networks")
        return
    km = ctx.get("km")
    per_km = f"  over ~{km:.1f} km  {total / km:.1f} per km" if km else "  (no distance: no fixes)"
    print(f"  wifi networks {total}{per_km}")
    planner = ctx.get("planner")
    if planner:
        print(f"  dealt by      {planner}, sparse nodes {ctx.get('sparse_nodes', 'none')}")
    # A network counts in each group a sighting of it names a channel of, as the beacon gave it.
    networks = dict(db.q(f"SELECT {GROUP_SQL}, COUNT(DISTINCT bssid) FROM observation "
                         f"WHERE {GROUPED_SQL} GROUP BY 1"))
    # One stored row, and so one channel. A node reports a network again only after a 5 dB gain
    # or a minute, so one row is not proof of one visit.
    single = dict(db.q(f"SELECT {GROUP_SQL}, COUNT(*) FROM (SELECT bssid, MIN(freq_mhz) freq_mhz "
                       f"FROM observation WHERE {GROUPED_SQL} GROUP BY bssid "
                       "HAVING COUNT(*) = 1) GROUP BY 1"))
    time = radio_time(db, ctx)
    print(f"  {'group':<12} {'radio time':>10}  {'networks':>16}  {'single sighting':>16}")
    for g, title in enumerate(GROUPS):
        n = networks.get(g, 0)
        one = single.get(g, 0)
        print(f"  {title:<12} {pct(time[g], sum(time)):>10}  {n:>8} {pct(n, total):>7}  "
              f"{one:>8} {pct(one, n):>7}")
    # No node tunes 6 GHz, so it has no radio time: only a source beside the nodes hears it.
    six = db.one(f"SELECT COUNT(DISTINCT bssid) FROM observation WHERE {GHZ6_SQL}") or 0
    if six:
        print(f"  {'6 GHz':<12} {'-':>10}  {six:>8} {pct(six, total):>7}")
    per = db.q(f"SELECT channel, COUNT(DISTINCT bssid) FROM observation WHERE {GROUPED_SQL} "
               "GROUP BY 1 ORDER BY 2 DESC")
    for g, title in enumerate(GROUPS):
        mine = [(c, n) for c, n in per if c in SCAN_CHANNELS and channel_group(c) == g]
        if mine:
            print(f"  {title} by channel  " + "  ".join(f"{c}:{n}" for c, n in mine))


def sources(db, ctx):
    section("sources")
    # One `source` row per receiver: the fleet's, and one per source on the host. A sighting names
    # its row in `source`, which carries no foreign key, so a row may name none. A cell sighting is
    # in `cell_observation`, and only its count is printed: with a time, a cell says where the
    # operator was.
    print("  kind / radio / name: rows, wifi rows with no frequency, cell rows")
    rows = db.q("SELECT s.id, s.kind, s.radio, s.name, COUNT(o.id), "
                "COALESCE(SUM(o.kind = 'wifi' AND o.freq_mhz IS NULL), 0), "
                "(SELECT COUNT(*) FROM cell_observation c WHERE c.source = s.id) "
                "FROM source s LEFT JOIN observation o ON o.source = s.id "
                "GROUP BY s.id ORDER BY s.id")
    for sid, kind, radio, name, n, no_freq, cells in rows:
        print(f"    {kind} / {radio or '-'} / {name}: {n}, {no_freq}, {cells}")
        if kind != "fleet" and no_freq:
            flag("WARN", "sources", f"{kind} {name} stored {no_freq} wifi rows with no frequency: "
                 "a host source's wifi row always carries one",
                 "SELECT * FROM observation WHERE kind='wifi' AND freq_mhz IS NULL "
                 f"AND source={sid} LIMIT 20")
    stored = 0
    for table, what in (("observation", "observations"), ("cell_observation", "cell sightings")):
        orphans = db.q(f"SELECT source, COUNT(*) FROM {table} "
                       "WHERE source NOT IN (SELECT id FROM source) GROUP BY 1")
        for source, n in orphans:
            flag("WARN", "sources", f"{n} {what} name source {source}, which has no source row",
                 f"SELECT COUNT(*) FROM {table} WHERE source={source}")
        stored += db.one(f"SELECT COUNT(*) FROM {table}") or 0
    if not rows and stored:
        flag("WARN", "sources", "observations stored but no source row",
             "SELECT * FROM source")


def best_rssi(db):
    """(slot, channel) -> each network's strongest RSSI there, over the rows the yield section
    counts: what that node decoded of each network it heard on that channel."""
    out = defaultdict(list)
    for slot, channel, best in db.q(f"SELECT slot, channel, MAX(rssi) FROM observation "
                                    f"WHERE {GROUPED_SQL} AND bssid != X'000000000000' "
                                    "AND slot IS NOT NULL GROUP BY slot, channel, bssid"):
        out[(slot, channel)].append(best)
    return out


def low_share(values):
    """The share of `values` at or below FLOOR_DBM, or None for none."""
    return sum(1 for v in values if v <= FLOOR_DBM) / len(values) if values else None


def floor_sql(slot, channel):
    return (f"SELECT COUNT(*), SUM(best <= {FLOOR_DBM}) FROM (SELECT bssid, MAX(rssi) best "
            f"FROM observation WHERE kind='wifi' AND slot='{slot}' AND channel={channel} "
            "GROUP BY bssid)")


def listen_tally(db):
    """(slot, channel) -> what that node counted there over the capture, from the `listen`
    table: dwells, frames, beacons, the weakest RSSI of any frame, the median of each record's
    lowest noise floor and the highest noise floor. Empty when the table is missing or empty."""
    if "listen" not in db.tables:
        return {}
    floors = defaultdict(list)
    highest = {}
    for slot, channel, low, high in db.q("SELECT slot, channel, noise_floor_min, "
                                         "noise_floor_max FROM listen WHERE noise_floor_min "
                                         "IS NOT NULL"):
        floors[(slot, channel)].append(low)
        highest[(slot, channel)] = max(high, highest.get((slot, channel), high))
    out = {}
    for slot, channel, dwells, frames, beacons, weakest in db.q(
            "SELECT slot, channel, SUM(dwells), SUM(frames), SUM(beacons), MIN(weakest_rssi) "
            "FROM listen GROUP BY slot, channel"):
        if not dwells:
            continue
        nf = floors.get((slot, channel))
        out[(slot, channel)] = {
            "dwells": dwells, "frames": frames, "beacons": beacons, "weakest": weakest,
            "nf": statistics.median_low(nf) if nf else None, "nf_max": highest.get((slot, channel)),
        }
    return out


def power_cycles(db):
    """Each `done` answer to a power-cycle, as (rx_at, slot), oldest first."""
    if "power_cycle" not in db.tables:
        return []
    return db.q("SELECT rx_at, slot FROM power_cycle WHERE outcome = 'done' ORDER BY rx_at")


def power_cycled(ctx, slot, at):
    """Whether a power-cycle explains `slot`'s restart at `at`."""
    return any(s == slot and 0 <= at - rx <= CYCLE_RESTART_MS
               for rx, s in ctx.get("power_cycles", []))


def tiers_text(tiers):
    """The deaf judgement's tiers, as words: `frames` is 1,000 dwells and 50 frames, `few_frames`
    2,000 dwells and 5 frames on a quiet channel."""
    names = sorted({t.replace("_", " ") for t in tiers})
    return f"{' and '.join(names)} tier" if names else "no tier recorded"


def last_weak_frame(db, ctx, pair):
    """The latest `listen` row before the `deaf_pair` row `pair` that shows its node hearing a weak
    frame on its channel in the same life, as (rx_at, weakest), or None. One means the node heard
    well there first and went deaf mid-run: no window the run judged deaf holds a weak frame. The
    life began at the slot's last restart, power-cycle or calibration."""
    if "listen" not in db.tables:
        return None
    rx, slot, channel = pair[:3]
    began = [r[0] for r in ctx.get("restarts", []) if r[1] == slot]
    began += [at for at, s in ctx.get("power_cycles", []) if s == slot]
    began += [r[0] for r in db.q("SELECT rx_at FROM calibration WHERE slot = ? AND "
                                 "outcome = 'calibrated'", (slot,))]
    # A row sent with a restart's first heartbeat counts the new boot's dwells.
    start = max((at for at in began if at < rx), default=0)
    rows = db.q("SELECT rx_at, weakest_rssi FROM listen WHERE slot = ? AND channel = ? AND "
                "rx_at >= ? AND rx_at < ? AND weakest_rssi < ? ORDER BY rx_at DESC LIMIT 1",
                (slot, channel, start, rx, JUDGED_DEAF_DBM[band(channel)]))
    return rows[0] if rows else None


# The `calibration.outcome`s that are the run's word that no answer came, never a node's.
UNANSWERED = ("undelivered", "no_answer", "link_lost", "restarted")


def split_calibrations(ctx, pairs, answers):
    """`answers`, the `calibration` rows, as (the run's, the device's own). The device asks every
    node to calibrate after its boot, and the run asks one it judged deaf. A node's answer is the
    run's when a `deaf_pair` row of its slot with action `calibrate` came before it, no answer to
    that request came between, and the node did not restart between. One that came after the run
    gave up on it, in the same life, is the run's still."""
    events = [(r[0], 0, r[1], None) for r in ctx.get("restarts", [])]
    events += [(at, 0, slot, None) for at, slot in ctx.get("power_cycles", [])]
    events += [(p[0], 1, p[1], None) for p in pairs if p[6] == "calibrate"]
    events += [(a[0], 2, a[1], a) for a in answers]
    awaited = set()  # The slots whose next answer is the run's.
    asked, booted = [], []
    for _, kind, slot, answer in sorted(events, key=lambda e: e[:2]):
        if kind == 0:
            awaited.discard(slot)
        elif kind == 1:
            awaited.add(slot)
        elif answer[2] in UNANSWERED:
            asked.append(answer)
        elif slot in awaited:
            awaited.discard(slot)
            asked.append(answer)
        else:
            booted.append(answer)
    return asked, booted


def boot_calibrations(booted):
    """One line for the calibrations the device asked for after a boot, and one for each that came
    to nothing. A node asked again until it calibrated is no fault."""
    if not booted:
        return
    counts = Counter(outcome for _, _, outcome, _ in booted)
    slots = len({slot for _, slot, _, _ in booted})
    print(f"  after a boot, by the device: {', '.join(f'{n} {o}' for o, n in counts.most_common())} "
          f"on {slots} node(s)")
    failed = {}
    for rx, slot, outcome, took in booted:
        if outcome == "calibrated":
            failed.pop(slot, None)
            continue
        failed[slot] = (rx, outcome)
        took = "" if took is None else f" in {took} ms"
        print(f"  {rel(rx)}  {named(slot)} calibration after a boot {outcome}{took}")
    for slot, (rx, outcome) in sorted(failed.items()):
        flag("WARN", "floor",
             f"{named(slot)} did not calibrate after its boot, last tried at {rel(rx)}: {outcome}; "
             "it may be deaf to weak frames",
             f"SELECT * FROM calibration WHERE slot='{slot}'")


def deaf(db, ctx):
    """What the run judged deaf as it ran, what came of each calibration it asked for and of those
    the device asks for after a boot, and each power-cycle the operator asked for."""
    section("deaf pairs, calibrations and power-cycles")
    recover = db.one("SELECT v FROM kv WHERE k = 'capture.recover_deaf'")
    print(f"  recalibrate deaf nodes: {recover if recover is not None else 'not recorded'}")
    pairs = [p for p in db.q("SELECT rx_at, slot, channel, dwells, frames, weakest_rssi, action, "
                             "tier FROM deaf_pair ORDER BY id") if wanted(ctx, p[1])]
    answers = [c for c in db.q("SELECT rx_at, slot, outcome, took_ms FROM calibration ORDER BY id")
               if wanted(ctx, c[1])]
    cycles = [c for c in db.q("SELECT rx_at, slot, outcome FROM power_cycle ORDER BY id")
              if wanted(ctx, c[1])]
    answers, booted = split_calibrations(ctx, pairs, answers)
    boot_calibrations(booted)
    if not pairs and not answers and not cycles:
        print("  none judged deaf, none recalibrated for it and none power-cycled")
        return
    for pair in pairs:
        rx, slot, channel, dwells, frames, weakest, action, tier = pair
        weakest = "-" if weakest is None else f"{weakest} dBm"
        weak = last_weak_frame(db, ctx, pair)
        mid_run = "" if weak is None else (
            f"; went deaf mid-run: it last heard a weak frame there, {weak[1]} dBm, at "
            f"{rel(weak[0])}")
        print(f"  {rel(rx)}  {named(slot)} deaf on {channel} ({tiers_text([tier])}): weakest "
              f"{weakest} over {dwells:,} dwells, {frames:,} frames; asked {action}{mid_run}")
    for rx, slot, outcome, took in answers:
        took = "" if took is None else f" in {took} ms"
        print(f"  {rel(rx)}  {named(slot)} calibration {outcome}{took}")
    for rx, slot, outcome in cycles:
        print(f"  {rel(rx)}  {named(slot)} power-cycle {outcome}")
    # A late answer follows its request's `no_answer`, so one `calibrated` row settles the slot.
    calibrated = {}
    for rx, slot, outcome, _ in answers:
        if outcome == "calibrated":
            calibrated.setdefault(slot, rx)
    asked = {p[1] for p in pairs if p[6] == "calibrate"}
    for slot, at in sorted(calibrated.items()):
        before = [p for p in pairs if p[1] == slot and p[0] <= at]
        again = [p for p in pairs if p[1] == slot and p[0] > at]
        was = "judged deaf on nothing"
        if before:
            channels = ", ".join(str(p[2]) for p in before)
            was = f"deaf on {channels} ({tiers_text(p[7] for p in before)})"
        query = (f"SELECT * FROM deaf_pair WHERE slot='{slot}'; "
                 f"SELECT * FROM calibration WHERE slot='{slot}'")
        if again:
            channels = ", ".join(str(p[2]) for p in again)
            flag("WARN", "floor",
                 f"{named(slot)} deaf on {channels} ({tiers_text(p[7] for p in again)}) after it "
                 f"recalibrated at {rel(at)}; before, {was}", query)
        else:
            flag("INFO", "floor",
                 f"{named(slot)} recalibrated at {rel(at)}, {was}, and was not judged deaf after "
                 "it; check it had the dwells to be judged again", query)
    for rx, slot, outcome, _ in answers:
        if outcome != "calibrated" and slot not in calibrated:
            flag("WARN", "floor",
                 f"{named(slot)} did not recalibrate for its deaf channel at {rel(rx)}: {outcome}",
                 f"SELECT * FROM calibration WHERE slot='{slot}'")
    settled = {c[1] for c in answers}
    for slot in sorted(asked - settled):
        flag("WARN", "floor",
             f"{named(slot)} was to be asked to recalibrate and no answer or failure is recorded: "
             "the capture ended, or the node restarted, first",
             f"SELECT * FROM deaf_pair WHERE slot='{slot}'")
    for rx, slot, channel, *_, tier in (p for p in pairs if p[6] == "none"):
        if slot not in calibrated:
            flag("WARN", "floor",
                 f"{named(slot)} judged deaf on {channel} ({tiers_text([tier])}) at {rel(rx)} and "
                 "left deaf",
                 f"SELECT * FROM deaf_pair WHERE slot='{slot}' AND channel={channel}")


def listen_lives(db, ctx):
    """(slot, channel) -> that node's listen rows split at its restarts, oldest first: one
    (start, end, dwells, frames, weakest) per life, `start` the restart that began it and `end`
    the next, None at either edge of the capture. A node's deaf state is set at each power-on
    (#649), so a whole-capture tally hides one that came up deaf after a restart."""
    if "listen" not in db.tables:
        return {}
    cuts = defaultdict(list)
    for r in ctx.get("restarts", []):
        cuts[r[1]].append(r[0])
    for v in cuts.values():
        v.sort()
    lives = defaultdict(dict)
    for slot, channel, rx, dwells, frames, weakest in db.q(
            "SELECT slot, channel, rx_at, dwells, frames, weakest_rssi FROM listen"):
        # A row sent with a restart's first heartbeat counts the new boot's dwells.
        i = bisect.bisect_right(cuts[slot], rx)
        life = lives[(slot, channel)].setdefault(i, [0, 0, None])
        life[0] += dwells
        life[1] += frames
        if weakest is not None:
            life[2] = weakest if life[2] is None else min(life[2], weakest)
    out = {}
    for key, by_index in lives.items():
        edges = [None] + cuts[key[0]] + [None]
        out[key] = [(edges[i], edges[i + 1], *by_index[i]) for i in sorted(by_index)]
    return out


def band(channel):
    return "2.4 GHz" if channel <= 14 else "5 GHz"


def floor(db, ctx):
    """How far down each node decoded on each channel. Inferred from the networks it heard: a
    deaf receiver hears the strong networks and none of the weak ones, so it needs enough
    networks to say anything. Measured, when the capture has `listen` rows: what the node
    received per dwell, the weakest frame and the radio's own noise floor, on every channel it
    dwelt on, quiet ones included."""
    section("floor")
    best = best_rssi(db)
    tally = listen_tally(db)
    lives = listen_lives(db, ctx)
    keys = {k for k, v in best.items() if len(v) >= FLOOR_MIN_NETWORKS} | set(tally)
    if not keys:
        print(f"  no node heard {FLOOR_MIN_NETWORKS}+ networks on one channel, and no listen rows")
        return
    shown = sorted(keys, key=lambda k: (channel_group(k[1]), k[1], "AB".find(k[0][0]), k[0]))
    print(f"  per node and channel with {FLOOR_MIN_NETWORKS}+ networks: the weakest decode (p10 "
          f"of each network's strongest RSSI) and the share at or below {FLOOR_DBM} dBm")
    head = f"  {'node':<12} {'ch':>4}  {'networks':>8}  {'weakest':>7}  {'<=' + str(FLOOR_DBM):>7}"
    if tally:
        print("  measured, from the listen rows: frames and beacons per dwell, the weakest frame's "
              "RSSI, and the noise floor (median of each record's lowest, then the highest)")
        head += f"  {'dwells':>6} {'frames/dw':>9} {'beac/dw':>7} {'weakest':>7} {'nf':>9}"
    else:
        print("  no listen rows: the floor is inferred from the networks heard only")
    print(head)
    # The fleet's median noise floor per band, over every node and channel that has one.
    medians = {}
    for b in ("2.4 GHz", "5 GHz"):
        values = [t["nf"] for (_, c), t in tally.items() if band(c) == b and t["nf"] is not None]
        if values:
            medians[b] = statistics.median_low(values)
    group = None
    for slot, channel in shown:
        values = best.get((slot, channel), [])
        enough = len(values) >= FLOOR_MIN_NETWORKS
        share = low_share(values)
        inferred = len(values) >= DEAF_MIN_NETWORKS and share < DEAF_SHARE
        t = tally.get((slot, channel))
        segments = lives.get((slot, channel), [])
        deaf_lives = [g for g in segments if g[2] >= DEAF_MIN_DWELLS and g[4] is not None
                      and g[4] >= DEAF_WEAKEST_DBM[band(channel)]]
        measured = bool(deaf_lives)
        marks = []
        if inferred or measured:
            marks.append("deaf")
            heard = (f"{share:.1%} of {len(values)} networks at or below {FLOOR_DBM} dBm, "
                     f"weakest decode {pctile(values, 10)} dBm") if inferred else ""
            frames, bound = "", ""
            if measured:
                start, end, dwells, n, weakest = max(deaf_lives, key=lambda g: g[2])
                frames = (f"weakest frame {weakest} dBm over {dwells:,} dwells "
                          f"({n / dwells:.1f} frames a dwell)")
                if len(segments) > 1:
                    when = (f"before the restart at {rel(end)}" if start is None else
                            f"after the restart at {rel(start)}")
                    frames += f" {when}"
                    if len(deaf_lives) > 1:
                        frames += f", deaf in {len(deaf_lives)} of {len(segments)} lives"
                    bound = "".join([f" AND rx_at >= {start}" if start is not None else "",
                                     f" AND rx_at < {end}" if end is not None else ""])
                if n < FEW_FRAMES:
                    frames += f" (few frames: {n})"
            listen_sql = (f"SELECT rx_at, dwells, frames, beacons, weakest_rssi FROM listen "
                          f"WHERE slot='{slot}' AND channel={channel}{bound} ORDER BY rx_at")
            if inferred and measured:
                text = f"{heard}; {frames}: a deaf receiver, inferred and measured"
                sql = f"{floor_sql(slot, channel)}; {listen_sql}"
            elif inferred:
                text = f"{heard}: a deaf receiver on that channel"
                sql = floor_sql(slot, channel)
            else:
                text = f"{frames}: a deaf receiver, measured"
                sql = listen_sql
            flag("WARN", "floor", f"{named(slot)} on channel {channel}: {text}", sql)
        median = medians.get(band(channel))
        if t and t["nf"] is not None and median is not None and t["nf"] >= median + NF_RAISED_DB:
            marks.append("noisy")
            flag("WARN", "floor",
                 f"{named(slot)} on channel {channel}: noise floor {t['nf']} dBm, "
                 f"{t['nf'] - median} dB above the fleet's {median} dBm on {band(channel)}: a "
                 "raised receive floor, measured",
                 f"SELECT rx_at, noise_floor_min, noise_floor_max, frames, dwells FROM listen "
                 f"WHERE slot='{slot}' AND channel={channel} ORDER BY rx_at")
        if not wanted(ctx, slot):
            continue
        if channel_group(channel) != group:
            group = channel_group(channel)
            print(f"  {GROUPS[group]}")
        line = (f"  {named(slot):<12} {channel:>4}  {len(values):>8}  "
                f"{pctile(values, 10) if enough else '-':>7}  "
                f"{f'{share:.1%}' if enough else '-':>7}")
        if tally:
            if t:
                nf = "-" if t["nf"] is None else f"{t['nf']}/{t['nf_max']}"
                weakest = "-" if t["weakest"] is None else t["weakest"]
                line += (f"  {t['dwells']:>6} {t['frames'] / t['dwells']:>9.1f} "
                         f"{t['beacons'] / t['dwells']:>7.1f} {weakest:>7} {nf:>9}")
            else:
                line += f"  {'-':>6}"
        print(line + ("  " + " ".join(marks) if marks else ""))


def uploads(db, ctx):
    section("uploads")
    rows = db.q("SELECT site, uploaded_at, jobs, rows FROM upload ORDER BY id")
    if not rows:
        print("  none")
        return
    for site, at, jobs, n in rows:
        print(f"  {site} {jobs}  {utc(at)} ({rel(at)})  {n} rows")
    junk = db.one(
        "SELECT COUNT(DISTINCT bssid) FROM observation WHERE kind='wifi' AND "
        "(bssid = zeroblob(6) OR instr('13579BDF', substr(hex(bssid), 2, 1)) > 0)")
    if junk:
        print(f"  {junk} zero/group BSSIDs lie in the uploaded capture; the current export "
              "drops them, but compare the uploaded row count with `wartui export` to see whether "
              "the build that uploaded did")


# Mirrors bus::UpType in crates/wartui-proto/src/bus/msg.rs.
UP_TYPES = {1: "heartbeat", 2: "sightings", 3: "update status", 4: "panic", 5: "listen",
            6: "recalibrated"}


def raw_frames(db, ctx):
    section("raw frames")
    n = db.one("SELECT COUNT(*) FROM raw_frame")
    print(f"  rows {n}")
    if not n:
        return
    by_slot = db.q("SELECT slot, kind, COUNT(*) FROM raw_frame GROUP BY 1, 2 ORDER BY 1, 2")
    for slot, kind, c in by_slot:
        print(f"    {label(slot)}  {UP_TYPES.get(kind, f'type {kind}')}  {c}")
    # Equal counts mean any heartbeat loss happened before the host read the record.
    raw_hb = dict(db.q("SELECT slot, COUNT(*) FROM raw_frame WHERE kind = 1 GROUP BY 1"))
    stored = Counter(h[5] for hs in ctx.get("hb", {}).values() for h in hs)
    if raw_hb:
        slots = sorted(set(raw_hb) | set(stored))
        print("  heartbeat records raw/stored per slot: " + "  ".join(
            f"{label(s)} {raw_hb.get(s, 0)}/{stored.get(s, 0)}" for s in slots))


LOG_LINE = re.compile(
    r"^(?P<ts>\d{4}-\d\d-\d\dT[\d:.]+Z?)\s+(?P<level>TRACE|DEBUG|INFO|WARN|ERROR)\s+"
    r"(?P<target>[\w:]+):\s?(?P<msg>.*)$")
KEYWORDS = re.compile(r"reconnect|identify|stall|reset|reboot|disconnect|timed? ?out|panic|"
                      r"wedge|Ready|uptime|gps|nmea|dropped|refused|error", re.I)


def template(msg):
    msg = re.sub(r"\b[0-9A-Fa-f]{2}(:[0-9A-Fa-f]{2}){1,5}\b", "<mac>", msg)
    msg = re.sub(r"/dev/\S+", "<dev>", msg)
    return re.sub(r"\d+(\.\d+)?", "#", msg)[:160]


def parse_ts(ts):
    try:
        return int(datetime.fromisoformat(ts.replace("Z", "+00:00")).timestamp() * 1000)
    except ValueError:
        return None


def log(path, ctx):
    section(f"log {path}")
    try:
        lines = open(path, encoding="utf-8", errors="replace").read().splitlines()
    except OSError as e:
        print(f"  cannot read: {e}")
        return
    levels = Counter()
    targets = Counter()
    templates = Counter()
    first_at = {}
    unparsed = 0
    events = []
    start, end = ctx.get("start"), ctx.get("end")
    parsed = []
    for line in lines:
        m = LOG_LINE.match(line)
        if not m:
            unparsed += 1
            continue
        parsed.append((parse_ts(m["ts"]), m["level"], m["target"], m["msg"]))
    # A log file is appended to, so it may hold other runs. The capture is created as the process
    # starts, so this run's "wartui starting" line falls just before capture.started_at; keep from
    # it to the next run's start.
    run_starts = sorted(p[0] for p in parsed if "wartui starting" in p[3] and p[0])
    lo, hi = None, None
    if start and run_starts:
        mine = [t for t in run_starts if start - 300_000 <= t <= start + 5_000]
        if mine:
            lo = mine[-1]
            later = [t for t in run_starts if t > lo]
            hi = later[0] if later else None
        else:
            lo, hi = start - 60_000, (end or start) + 60_000
    elif start:
        lo, hi = start - 60_000, (end + 60_000) if end else None
    outside = 0
    for at, lv, tgt, msg in parsed:
        if lo is not None and at is not None and (at < lo or (hi is not None and at >= hi)):
            outside += 1
            continue
        levels[lv] += 1
        targets[tgt] += 1
        if lv in ("WARN", "ERROR") or KEYWORDS.search(msg):
            key = (lv, tgt, template(msg))
            templates[key] += 1
            first_at.setdefault(key, at)
            events.append((at, lv, tgt, msg))
    print(f"  lines {len(lines)}  unparsed {unparsed}  this run's levels {dict(levels)}")
    print(f"  targets {dict(targets.most_common(8))}")
    if len(run_starts) > 1:
        print(f"  {len(run_starts)} 'wartui starting' lines: the file spans several runs "
              f"({', '.join(utc(s) for s in run_starts)})")
    mine = [p[0] for p in parsed if p[0] and lo is not None and lo <= p[0] < (hi or 2**62)]
    if mine:
        print(f"  this run's lines: {rel(min(mine))} .. {rel(max(mine))}")
        if end and end - max(mine) > 600_000:
            print(f"  the log goes quiet {dur(end - max(mine))} before the capture ends "
                  "(at INFO, a healthy link logs little; nothing here covers the rest)")
    if outside:
        print(f"  {outside} lines from other runs or outside the capture are left out")
    if lo is not None and not any(lo <= (p[0] or 0) < (hi or 2**62) for p in parsed):
        print("  no line in the log belongs to this capture's run")
        flag("INFO", "log", "the log holds no lines from this capture's run: it is another run's")
    print("  notable messages (count, level, target, template, first seen):")
    for (lv, tgt, tpl), c in templates.most_common(25):
        print(f"    {c:>5}  {lv:<5} {tgt}  {tpl}   first {rel(first_at[(lv, tgt, tpl)])}")
    errors = sum(c for (lv, *_), c in templates.items() if lv == "ERROR")
    warns = sum(c for (lv, *_), c in templates.items() if lv == "WARN")
    if errors:
        flag("WARN", "log", f"{errors} ERROR lines in the log")
    if warns:
        flag("INFO", "log", f"{warns} WARN lines in the log")
    silent = sum(c for (_, _, tpl), c in templates.items()
                 if "the radio has stopped answering" in tpl)
    if silent:
        flag("WARN", "log", f"the bridge said its radio stopped answering {silent} time(s)")
    moments = [(at, "bridge reboot") for at in ctx.get("bridge_reboots", [])]
    moments += [(r[0], f"{label(r[1])} restart") for r in ctx.get("restarts", [])[:6]]
    for at, what in moments:
        near = [e for e in events if e[0] and abs(e[0] - at) <= 60_000]
        print(f"  within 60 s of {what} at {rel(at)}: {len(near)} notable lines")
        for e in near[:8]:
            print(f"    {rel(e[0])}  {e[1]}  {e[2]}: {e[3][:140]}")


# ---------------------------------------------------------------------------- compare

# The grid the route comparison lays both tracks on, in meters.
GRID_M = 100

# Below this share of either track's cells near the other's, two drives are not one route.
ROUTE_OVERLAP = 0.80

# Two drives of one route whose distances differ by more than this are not the same drive.
ROUTE_DISTANCE = 0.10

# Two fixes further apart than this leave the cells between them unfilled: the track between
# them is unknown, not a straight line.
FILL_MAX_M = 2000

# The best visit-order correlation over every start point of B's order, below which the route
# was driven another way. A loop driven in reverse reaches 0.5 at most; one driven the same way,
# from any start, near 1.
DIRECTION = 0.8

# Most start points of B's order the direction check tries; past this many cells it samples them.
ROTATIONS = 400

# A channel the other nodes, together, held for this share of its time or more is `mixed`: its
# yield is not one board's.
MIXED_SHARE = 0.10

# A board whose recall on the 5 GHz channels it held falls below this, over at least WEAK_UNION
# networks, is flagged weak. A channel whose recall moves by SWING or more over at least
# WEAK_UNION networks, with another board holding it, is flagged too.
WEAK_RECALL = 0.70
WEAK_UNION = 50
SWING = 0.30

# A channel whose holder read the networks both drives heard there this many dB weaker, at the
# median, over at least WEAK_UNION of them, is flagged, unless either holder reads deaf. A loss in
# front of the receiver (the antenna, its cable or its place) lowers every network's RSSI by the
# same dB and leaves the decode floor where it was, so neither the deaf flag nor recall alone
# names it. #788 found two slots 3 to 4 dB weak on 5 GHz that lost a fifth of their channels.
RSSI_SHIFT_DB = 3

ZERO_BSSID = b"\x00" * 6

# The settings that decide how a drive was dealt, as kv keys and as printed.
DEAL_SETTINGS = (("planner", "planner"), ("sparse_nodes", "sparse nodes"), ("pool", "pool"))


class Capture:
    """What --compare reads from one capture, without printing: the capture row, the dealing
    settings over the drive, the board in each slot, the track, the networks and the channel
    holders."""

    def __init__(self, path, name):
        self.path, self.name = path, name
        db = Db(path)
        cols = ("started_at", "ended_at", "bridge_mac", "node_board", "link")
        row = dict(zip(cols, db.q(f"SELECT {', '.join(cols)} FROM capture")[0]))
        self.start, self.end = row["started_at"], row["ended_at"]
        self.bridge, self.board = row["bridge_mac"], row["node_board"]
        self.no_device = row["link"] == "none"
        kv = dict(db.q("SELECT k, v FROM kv"))
        self.commit = kv.get("capture.host_commit", "?")
        # Each dealing setting's values over the drive, in order. `none` is a bridge that has
        # not reported one yet, so it is no value.
        steps = [parse_settings(kv.get("capture.settings.initial"))]
        steps += [parse_settings(v) for _, v in settings_rows(kv)]
        self.history = {}
        for key, _ in DEAL_SETTINGS:
            values = []
            for s in steps:
                v = s.get(key, "none")
                if v != "none" and (not values or values[-1] != v):
                    values.append(v)
            self.history[key] = values or ["none"]
        # A slot's latest board, as load_boards reads it.
        self.boards = {slot: mac for slot, mac, _ in
                       db.q("SELECT slot, mac, MAX(rowid) FROM node GROUP BY slot")}
        self.fixes = fixes_of(db)
        self.meters, self.speeds, _ = track(self.fixes)
        # Seconds between consecutive fixes under 1 m/s, over gaps of 5 s or less.
        self.stopped = 0.0
        for (t0, a0, o0), (t1, a1, o1) in zip(self.fixes, self.fixes[1:]):
            dt = (t1 - t0) / 1000
            if 0 < dt <= 5 and meters_between(a0, o0, a1, o1) / dt < 1.0:
                self.stopped += dt
        # Over the networks the yield section counts: bssid -> Counter(channel -> rows), and
        # (slot, channel) -> the networks that slot heard on that channel.
        # (slot, channel) -> bssid -> that slot's strongest RSSI of it there, for the floor and
        # the RSSI shift.
        self.rows = defaultdict(Counter)
        self.heard = defaultdict(set)
        self.best = defaultdict(dict)
        for bssid, channel, slot, n, best in db.q(f"SELECT bssid, channel, slot, COUNT(*), "
                                                  f"MAX(rssi) FROM observation WHERE "
                                                  f"{GROUPED_SQL} GROUP BY 1, 2, 3"):
            if bssid != ZERO_BSSID:
                self.rows[bssid][channel] += n
                # A host source's row has no slot, so it is in no node's figures.
                if slot is not None:
                    self.heard[(slot, channel)].add(bssid)
                    self.best[(slot, channel)][bssid] = best
        self.holders = self._holders(db)
        self.tally = listen_tally(db)

    def _holders(self, db):
        """channel -> (slot, share size, mixed): the slot whose shares held the channel longest,
        the size of the share that gave it most of that time, and whether the other slots,
        together, held it for MIXED_SHARE or more of the channel's time. Time is counted as
        radio_time counts it."""
        rows = db.q("SELECT rx_at, slot, epoch, channels, ble FROM assignment ORDER BY id")
        end = self.end or db.one("SELECT MAX(rx_at) FROM observation")
        held = defaultdict(Counter)  # channel -> slot -> ms
        sizes = defaultdict(Counter)  # (channel, slot) -> share size -> ms
        for k, (at, slot, epoch, bits, is_ble) in enumerate(rows):
            chans = [c for i, c in enumerate(SCAN_CHANNELS) if bits >> i & 1]
            if epoch == 0 or is_ble or not chans or end is None:
                continue
            until = next((r[0] for r in rows[k + 1:] if r[1] == slot), end)
            span = max(0, until - at)
            for c in chans:
                held[c][slot] += span
                sizes[(c, slot)][len(chans)] += span
        out = {}
        for c, slots in held.items():
            (slot, ms), = slots.most_common(1)
            total = sum(slots.values())
            if not total:
                continue
            size = sizes[(c, slot)].most_common(1)[0][0]
            out[c] = (slot, size, total - ms >= MIXED_SHARE * total)
        return out

    def label(self, slot):
        return label(slot, self.board)

    def found(self, bssid, channel):
        """Whether this drive heard `bssid` on `channel`, from any node."""
        return channel in self.rows.get(bssid, ())

    def holder(self, channel):
        """The holder of `channel` as (slot, board MAC, share size, mixed), or None."""
        h = self.holders.get(channel)
        if h is None:
            return None
        slot, size, mixed = h
        return slot, self.boards.get(slot), size, mixed

    def holder_text(self, channel):
        h = self.holder(channel)
        if h is None:
            return "-"
        slot, mac, size, mixed = h
        return f"{self.label(slot)} {short(mac)} 1/{size}{'*' if mixed else ''}"

    def low(self, slot, channels):
        """`slot`'s share of the networks it heard on `channels` whose strongest sighting there
        is at or below FLOOR_DBM, as (share or None, networks). None under FLOOR_MIN_NETWORKS,
        as in the floor section: a handful of strong networks says nothing of the floor."""
        values = [v for c in channels for v in self.best.get((slot, c), {}).values()]
        if len(values) < FLOOR_MIN_NETWORKS:
            return None, len(values)
        return low_share(values), len(values)

    def holder_best(self, channel):
        """bssid -> the strongest RSSI `channel`'s holder had of it there. The holder's own, not
        the fleet's: on 2.4 GHz a neighbor hears the channel too."""
        h = self.holder(channel)
        return {} if h is None else self.best.get((h[0], channel), {})

    def per_dwell(self, channel):
        """The holder of `channel`'s frames per dwell there, from the listen rows, or None."""
        h = self.holder(channel)
        t = None if h is None else self.tally.get((h[0], channel))
        return None if t is None else t["frames"] / t["dwells"]

    def low_text(self, channel):
        """The holder of `channel`'s share at or below FLOOR_DBM there, as printed."""
        h = self.holder(channel)
        share = None if h is None else self.low(h[0], [channel])[0]
        return "-" if share is None else f"{share:.0%}"

    def setting(self, key):
        """A dealing setting as printed: its value, or each value it took during the drive."""
        return " -> ".join(self.history[key])


def network_channels(a, b):
    """bssid -> channel over both captures: the channel most of its rows name, the lowest on a
    tie, so each network of the union sits on one channel. A drive finds a network only if it
    heard it on that channel."""
    out = {}
    for bssid in a.rows.keys() | b.rows.keys():
        counts = a.rows.get(bssid, Counter()) + b.rows.get(bssid, Counter())
        out[bssid] = min(counts, key=lambda c: (-counts[c], c))
    return out


def recall(found, union):
    return f"{found}/{union} {pct(found, union)}" if union else "-"


def rssi_shift(mine, theirs, networks):
    """The median of `mine` minus `theirs`, two bssid -> strongest RSSI maps, over the networks
    of `networks` both hold, as (median or None, how many). Each drive's strongest against the
    other's, so a drive that reports a network more often reads it a little stronger."""
    both = mine.keys() & theirs.keys() & networks
    if not both:
        return None, 0
    return statistics.median(mine[s] - theirs[s] for s in both), len(both)


def shift_text(shift, n):
    return "-" if shift is None or n < FLOOR_MIN_NETWORKS else f"{shift:+g}"


def reads_deaf(c, channel):
    """Whether `channel`'s holder on drive `c` reads deaf by the inferred floor share."""
    h = c.holder(channel)
    share = None if h is None else c.low(h[0], [channel])[0]
    return share is not None and share < DEAF_SHARE


def slot_text(a, b, slot):
    """A slot as both drives' silk names it: `N2`, or `B1 (A: N4, B: N6)` across carriers."""
    la, lb = a.label(slot), b.label(slot)
    return la if la == lb else f"{slot} ({a.name}: {la}, {b.name}: {lb})"


def compare_header(a, b):
    section("compare")
    for c in (a, b):
        span = f"{dur(c.end - c.start)}" if c.end else "still running"
        deal = "  ".join(f"{title} {c.setting(key)}" for key, title in DEAL_SETTINGS)
        print(f"  {c.name}  {c.path}")
        print(f"     started {utc(c.start)}  {span}  {deal}")
        what = "no device" if c.no_device else f"bridge {short(c.bridge)}  board {c.board}"
        print(f"     {what}  host {c.commit}")
        for key, title in DEAL_SETTINGS:
            if len(c.history[key]) > 1:
                flag("WARN", "compare",
                     f"{title} changed during drive {c.name} ({c.setting(key)}): its yield is not "
                     "one deal's, so credit neither value with it",
                     "SELECT k, v FROM kv WHERE k LIKE 'capture.settings%'")
    if a.history["pool"][-1] != b.history["pool"][-1]:
        flag("WARN", "compare", f"the pools differ ({a.setting('pool')} against "
             f"{b.setting('pool')}): the drives were not dealt the same channels",
             "SELECT k, v FROM kv WHERE k LIKE 'capture.settings%'")
    if a.board != b.board and not (a.no_device or b.no_device):
        flag("WARN", "compare", f"the drives used different carriers ({a.board} against "
             f"{b.board}): one slot has a different label on each, so compare boards, not slots",
             "SELECT node_board FROM capture")
    print("  board per slot:")
    moved, alone = [], []
    for slot in sorted(a.boards.keys() | b.boards.keys(), key=lambda s: ("AB".find(s[0]), s)):
        ma, mb = a.boards.get(slot), b.boards.get(slot)
        if ma is None or mb is None:
            alone.append(slot_text(a, b, slot))
            mark = "  on one drive only"
        elif ma != mb:
            moved.append(slot_text(a, b, slot))
            mark = "  differs"
        else:
            mark = ""
        print(f"    {slot_text(a, b, slot):<4} {a.name} {short(ma)}  {b.name} {short(mb)}{mark}")
    if moved:
        flag("INFO", "compare", f"{len(moved)} slot(s) held another board on the other drive "
             f"({', '.join(moved)}): compare boards, not slots", "SELECT slot, mac FROM node")
    if alone:
        flag("INFO", "compare", f"{len(alone)} slot(s) held a board on one drive only "
             f"({', '.join(alone)}): the other drive had no node there",
             "SELECT slot, mac FROM node")


def cells(c, lat0):
    """Each GRID_M cell a track crossed -> the time it first did. Only sightings carry fixes, so
    the cells between two fixes are filled along the straight line between them, unless the two
    are more than FILL_MAX_M apart or the step is a jump."""
    out = {}
    scale = math.cos(math.radians(lat0))

    def add(t, lat, lon):
        key = (int(lat * 111_320 // GRID_M), int(lon * 111_320 * scale // GRID_M))
        out.setdefault(key, t)

    for t, lat, lon in c.fixes[:1]:
        add(t, lat, lon)
    for (t0, a0, o0), (t1, a1, o1) in zip(c.fixes, c.fixes[1:]):
        d = meters_between(a0, o0, a1, o1)
        dt = (t1 - t0) / 1000
        jump = dt > 0 and d / dt > 70 and d > 200
        if d <= FILL_MAX_M and not jump:
            steps = int(d // (GRID_M / 2))
            for i in range(1, steps + 1):
                f = i / (steps + 1)
                add(t0 + f * (t1 - t0), a0 + f * (a1 - a0), o0 + f * (o1 - o0))
        add(t1, a1, o1)
    return out


def near(key, other):
    """The first time `other` reached `key`, else the first time it reached a cell next to it,
    or None: GPS scatter puts one road in neighbouring cells on two drives."""
    if key in other:
        return other[key]
    times = [other[(key[0] + i, key[1] + j)] for i in (-1, 0, 1) for j in (-1, 0, 1)
             if (key[0] + i, key[1] + j) in other]
    return min(times) if times else None


def ranks(values):
    """Each value's rank in `values`, 0 first; ties broken by position."""
    out = [0] * len(values)
    for r, i in enumerate(sorted(range(len(values)), key=lambda i: values[i])):
        out[i] = r
    return out


def loop_correlation(xs, ys):
    """The best rank correlation of `xs` and `ys` over every start point of `ys`'s order, as
    (rho, offset as a share of the order), or None under three. A loop driven the same way from
    another start correlates near 1 at its offset; one driven in reverse reaches 0.5 at most."""
    n = len(xs)
    if n < 3:
        return None
    rx, ry = ranks(xs), ranks(ys)
    denom = n * (n * n - 1)
    best = None
    for s in sorted({round(k * n / min(n, ROTATIONS)) % n for k in range(min(n, ROTATIONS))}):
        rho = 1 - 6 * sum((a - (b - s) % n) ** 2 for a, b in zip(rx, ry)) / denom
        if best is None or rho > best[0]:
            best = (rho, s / n)
    return best


def compare_route(a, b):
    section("route")
    for c in (a, b):
        speed = (f"p50 {pctile(c.speeds, 50) * 3.6:.0f}  p95 {pctile(c.speeds, 95) * 3.6:.0f}"
                 if c.speeds else "n/a")
        print(f"  {c.name}  ~km {c.meters / 1000:.1f}  speed km/h {speed}  stopped "
              f"{c.stopped:.0f} s  fixes {len(c.fixes)}")
    if not a.fixes or not b.fixes:
        print("  no fixes on one drive: the route cannot be compared")
        flag("WARN", "route", "a capture has no fixes, so the drives cannot be shown to share a "
             "route", "SELECT COUNT(*) FROM observation WHERE lat IS NOT NULL")
        return
    lat0 = (a.fixes[0][1] + b.fixes[0][1]) / 2
    ca, cb = cells(a, lat0), cells(b, lat0)
    # A's cells with B on or next to them, as (A's first time, B's first time).
    pairs = [(t, u) for k, t in ca.items() if (u := near(k, cb)) is not None]
    in_b = len(pairs) / len(ca)
    in_a = sum(1 for k in cb if near(k, ca) is not None) / len(cb)
    best = loop_correlation([t for t, _ in pairs], [u for _, u in pairs])
    order = ("n/a" if best is None else
             f"{best[0]:.2f} with B's start {best[1]:.0%} of the way round A's order")
    print(f"  {GRID_M} m cells  {a.name} {len(ca)}  {b.name} {len(cb)}  on or next to the other "
          f"track: {in_b:.0%} of {a.name}, {in_a:.0%} of {b.name}")
    print(f"  visit order correlation {order} (1 is the same direction)")
    gap = abs(a.meters - b.meters) / max(a.meters, b.meters) if max(a.meters, b.meters) else 0
    why = []
    if min(in_a, in_b) < ROUTE_OVERLAP:
        why.append(f"under {ROUTE_OVERLAP:.0%} of a track is shared")
    if gap > ROUTE_DISTANCE:
        why.append(f"the distances differ by {gap:.0%}")
    if best is not None and best[0] < DIRECTION:
        why.append(f"the visit order correlates at {best[0]:.2f} at best, so the route was "
                   "driven another way")
    if why:
        flag("WARN", "route", "the drives are not one route (" + "; ".join(why) + "): their "
             "yields differ by place as well as by plan")
    else:
        print("  one route: compare the yields below")


def compare_networks(a, b, chan):
    section("networks")
    for c in (a, b):
        n = len(c.rows)
        km = c.meters / 1000
        per_km = f"  {n / km:.1f} per km" if km else ""
        print(f"  {c.name}  {n}{per_km}")
    both = a.rows.keys() & b.rows.keys()
    print(f"  both {len(both)}  only {a.name} {len(a.rows.keys() - b.rows.keys())}  "
          f"only {b.name} {len(b.rows.keys() - a.rows.keys())}")
    print("  recall is a drive's share of the networks either drive heard, on the channel most "
          "rows name")
    print(f"  {'group':<12} {'union':>6}  {a.name + ' found':>18}  {b.name + ' found':>18}")
    for g, title in enumerate(GROUPS):
        union = [(s, c) for s, c in chan.items() if channel_group(c) == g]
        fa = sum(1 for s, c in union if a.found(s, c))
        fb = sum(1 for s, c in union if b.found(s, c))
        print(f"  {title:<12} {len(union):>6}  {recall(fa, len(union)):>18}  "
              f"{recall(fb, len(union)):>18}")


def per_channel(a, b, chan):
    """channel -> [union, found by a, found by b, the union's networks], for every channel with
    a network."""
    out = defaultdict(lambda: [0, 0, 0, set()])
    for bssid, c in chan.items():
        row = out[c]
        row[0] += 1
        row[1] += a.found(bssid, c)
        row[2] += b.found(bssid, c)
        row[3].add(bssid)
    return out


def same_board(a, b, channel):
    """Whether one board held `channel` on both drives, alone on each."""
    ha, hb = a.holder(channel), b.holder(channel)
    return (ha is not None and hb is not None and ha[1] is not None and ha[1] == hb[1]
            and not ha[3] and not hb[3])


def compare_channels(a, b, counts):
    section("channels")
    print("  holder: the node whose shares held the channel longest, its board and share size "
          f"(* other nodes together held it {MIXED_SHARE:.0%}+ of the time); = the same board, "
          f"alone, on both; <={FLOOR_DBM}: the share of the holder's networks there whose "
          f"strongest sighting is at or below {FLOOR_DBM} dBm, - under {FLOOR_MIN_NETWORKS} "
          f"networks, near 0% from a deaf receiver; dRSSI: the median of {a.name}'s holder's "
          f"strongest RSSI minus {b.name}'s holder's over the networks both heard there, - "
          f"under {FLOOR_MIN_NETWORKS}, below 0 when {a.name} heard them weaker")
    low = f"<={FLOOR_DBM}"
    print(f"  {'ch':>4} {'group':<11} {a.name + ' holder':<18} {b.name + ' holder':<18} "
          f"{'union':>5}  {a.name + ' found':>14}  {b.name + ' found':>14}  "
          f"{low + ' ' + a.name:>7} {low + ' ' + b.name:>7} {'dRSSI':>5}")
    order = sorted(counts, key=lambda c: (channel_group(c), -counts[c][0], c))
    for c in order:
        union, fa, fb, networks = counts[c]
        same = "=" if same_board(a, b, c) else " "
        shift, n = rssi_shift(a.holder_best(c), b.holder_best(c), networks)
        print(f"  {c:>4} {GROUPS[channel_group(c)]:<11} {a.holder_text(c):<18} "
              f"{b.holder_text(c):<18} {union:>5}  {recall(fa, union):>14}  "
              f"{recall(fb, union):>14}  {a.low_text(c):>7} {b.low_text(c):>7} "
              f"{shift_text(shift, n):>5} {same}")
        ha, hb = a.holder(c), b.holder(c)
        # A holder that hears every network weaker by the same few dB decodes as far down as
        # ever, so its floor share looks healthy while its channel loses the weak tail. A deaf
        # holder is left to the floor flags: the few networks it hears can read stronger.
        if (shift is not None and n >= WEAK_UNION and abs(shift) >= RSSI_SHIFT_DB and ha and hb
                and not ha[3] and not hb[3] and not reads_deaf(a, c) and not reads_deaf(b, c)):
            x, y = (a, b) if shift < 0 else (b, a)
            flag("WARN", "rssi",
                 f"channel {c}: {x.name}'s holder ({x.holder_text(c)}) read the {n} networks both "
                 f"drives heard there {abs(shift):g} dB weaker at the median than {y.name}'s "
                 f"({y.holder_text(c)}), and neither reads deaf: a loss in front of the receiver "
                 "(the antenna, its cable or its place in the enclosure), or the mount",
                 f"SELECT bssid, MAX(rssi) FROM observation WHERE channel={c} AND slot IS NOT "
                 "NULL GROUP BY 1 -- on each capture, then join on bssid")
        # Measured: a holder that received under half the frames per dwell the other drive's
        # holder did on the same channel heard less of the air, whatever the networks were.
        pa, pb = a.per_dwell(c), b.per_dwell(c)
        if pa is not None and pb is not None:
            for x, px, y, py in ((a, pa, b, pb), (b, pb, a, pa)):
                if px < FRAMES_DROP * py:
                    flag("WARN", "listen",
                         f"channel {c}: {x.name}'s holder ({x.holder_text(c)}) received "
                         f"{px:.1f} frames per dwell against {py:.1f} for {y.name}'s "
                         f"({y.holder_text(c)}): a deaf receiver, or a quieter drive on it",
                         f"SELECT slot, SUM(frames) * 1.0 / SUM(dwells) FROM listen WHERE "
                         f"channel={c} GROUP BY slot")
        # A mixed channel's yield is several boards', so no one board is named for it.
        if (union >= WEAK_UNION and abs(fa - fb) >= SWING * union and ha and hb
                and not ha[3] and not hb[3] and ha[1] != hb[1]):
            flag("INFO", "channel",
                 f"channel {c}: recall {pct(fa, union)} on {a.name} ({a.holder_text(c)}) against "
                 f"{pct(fb, union)} on {b.name} ({b.holder_text(c)}), over {union} networks, "
                 "with another board holding it: the board, not the plan, may explain this",
                 f"SELECT slot, COUNT(DISTINCT bssid) FROM observation WHERE channel={c} "
                 "GROUP BY 1")


def compare_same_board(a, b, counts):
    section("same board")
    same = [c for c in sorted(counts) if same_board(a, b, c)]
    if not same:
        print("  no channel had the same holder board, alone, on both drives")
        return
    print("  channels one board held, alone, on both drives: the plan's own effect, the board "
          "held constant")
    totals = [0, 0, 0]
    for c in same:
        union, fa, fb, _ = counts[c]
        for i, v in enumerate((union, fa, fb)):
            totals[i] += v
        ha, hb = a.holder(c), b.holder(c)
        print(f"  {c:>4}  {a.label(ha[0]):<4} {short(ha[1])}  {a.name} 1/{ha[2]}  {b.name} "
              f"1/{hb[2]}  union {union:>5}  {a.name} {recall(fa, union):>14}  {b.name} "
              f"{recall(fb, union):>14}")
    union, fa, fb = totals
    print(f"  total  union {union}  {a.name} {recall(fa, union)}  {b.name} {recall(fb, union)}")


def compare_boards(a, b, counts):
    section("boards")
    print("  a board's own recall over the channels it held, by band, per drive: only what its "
          "slot heard on each; dRSSI: the median of its slot's strongest RSSI minus the other "
          "drive's holder's, over the networks both heard on those channels")
    # In slot order, A's boards first, then any board only B held.
    boards = []
    for c in (a, b):
        for slot in sorted(c.boards, key=lambda s: ("AB".find(s[0]), s)):
            mac = c.boards[slot]
            if mac is not None and mac not in boards:
                boards.append(mac)
    for mac in boards:
        parts = []
        for c, other in ((a, b), (b, a)):
            slot = next((s for s, m in c.boards.items() if m == mac), None)
            if slot is None:
                parts.append(f"{c.name} -")
                continue
            held = sorted(ch for ch, h in c.holders.items() if h[0] == slot)
            bands = []
            for title, five in (("2.4", False), ("5", True)):
                mine = [ch for ch in held if (ch > 14) == five and ch in counts]
                union = sum(counts[ch][0] for ch in mine)
                found = sum(len(counts[ch][3] & c.heard.get((slot, ch), set())) for ch in mine)
                low, heard = c.low(slot, mine)
                if mine:
                    low_text = "" if low is None else f", {low:.0%} <={FLOOR_DBM}"
                    # As the rssi flag does, leave out a channel either holder held mixed or
                    # reads deaf on: a deaf holder's few networks read strong.
                    fair = [ch for ch in mine if not reads_deaf(c, ch) and not reads_deaf(other, ch)
                            and not c.holders[ch][2] and other.holder(ch) is not None
                            and not other.holder(ch)[3]]
                    diffs = [c.best[(slot, ch)][s] - other.holder_best(ch)[s] for ch in fair
                             for s in (c.best.get((slot, ch), {}).keys()
                                       & other.holder_best(ch).keys() & counts[ch][3])]
                    shift_part = ("" if len(diffs) < FLOOR_MIN_NETWORKS else
                                  f", dRSSI {statistics.median(diffs):+g}")
                    bands.append(f"{title} GHz {recall(found, union)}{low_text}{shift_part} "
                                 f"({' '.join(map(str, mine))})")
                if five and union >= WEAK_UNION and found < WEAK_RECALL * union:
                    # Few weak networks among the ones it did hear names the receiver's floor;
                    # a normal share leaves the cause open.
                    why = (f"a deaf receiver: {low:.1%} of the {heard} networks it heard there "
                           f"at or below {FLOOR_DBM} dBm"
                           if low is not None and heard >= DEAF_MIN_NETWORKS
                           and low < DEAF_SHARE else
                           "a weak 5 GHz receiver, or its place in the enclosure")
                    flag("INFO", "board",
                         f"board {short(mac)} ({c.label(slot)} on {c.name}) caught "
                         f"{pct(found, union)} of the {union} networks on the 5 GHz channels it "
                         f"held ({' '.join(map(str, mine))}): {why}",
                         f"SELECT channel, COUNT(DISTINCT bssid) FROM observation WHERE "
                         f"slot='{slot}' AND channel > 14 GROUP BY 1")
            parts.append(f"{c.name} {c.label(slot)}  " + ("  ".join(bands) or "held nothing"))
        print(f"  {short(mac)}  " + "   ".join(parts))


def compare(path_a, path_b):
    """Print the comparison of two drives, then the FLAGS."""
    a, b = Capture(path_a, "A"), Capture(path_b, "B")
    print(f"compare of {path_a} (A) and {path_b} (B) (read-only)")
    compare_header(a, b)
    compare_route(a, b)
    chan = network_channels(a, b)
    compare_networks(a, b, chan)
    counts = per_channel(a, b, chan)
    compare_channels(a, b, counts)
    compare_same_board(a, b, counts)
    compare_boards(a, b, counts)
    print_flags()


def check_version(path):
    found = Db(path).one("PRAGMA user_version")
    if found != SCHEMA_VERSION:
        sys.exit(f"{path} is schema version {found}, and this survey reads {SCHEMA_VERSION} "
                 "only: survey it with the wartui build that wrote it")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("db")
    ap.add_argument("--log", help="the --log-file from the same run")
    ap.add_argument("--node", help="limit per-node detail to one node, by slot label, bus name "
                                   "or the last two octets of a board its slot held")
    ap.add_argument("--compare", metavar="OTHER_DB",
                    help="compare this capture (A) with another drive of the same route (B), "
                         "channel by channel and board by board, in place of the survey")
    args = ap.parse_args()
    if args.compare:
        if args.log or args.node:
            ap.error("--compare takes no --log or --node: survey each capture for those")
        check_version(args.db)
        check_version(args.compare)
        compare(args.db, args.compare)
        return
    check_version(args.db)
    db = Db(args.db)
    ctx = {"only": args.node.upper() if args.node else None}
    print(f"survey of {args.db} (read-only)")
    print(f"tables: {', '.join(sorted(db.tables))}")
    provenance(db, ctx)
    # The Bluetooth node, read early so nodes() and heartbeats() can tell it from the sweepers.
    ctx["ble_nodes"] = {r[2] for r in share_rows(db) if r[5]}
    # The node supply's losses, read early so heartbeats() can name one as a restart's cause.
    ctx["supply_losses"] = supply_losses(db)
    ctx["supply_reported"] = bool(
        db.one("SELECT COUNT(*) FROM bridge_status WHERE supply_lost IS NOT NULL"))
    # The power-cycles answered, read early so heartbeats() can name one as a restart's cause.
    ctx["power_cycles"] = power_cycles(db)
    # With no device there is no bridge or node to survey, and none is missing.
    device = not ctx["no_device"]
    if device:
        nodes(db, ctx)
        heartbeats(db, ctx)
        assignments(db, ctx)
        batch_gaps(db, ctx)
        bridge(db, ctx)
    host(db, ctx)
    observations(db, ctx)
    sources(db, ctx)
    gps(db, ctx)
    channel_yield(db, ctx)
    if device:
        floor(db, ctx)
        deaf(db, ctx)
        raw_frames(db, ctx)
    uploads(db, ctx)
    if args.log:
        log(args.log, ctx)

    print_flags()


def print_flags():
    section("FLAGS")
    order = {"ERROR": 0, "WARN": 1, "INFO": 2}
    for sev, area, text, sql in sorted(FLAGS, key=lambda f: order[f[0]]):
        print(f"  [{sev}] {area}: {text}")
        if sql:
            print(f"         {sql}")
    if not FLAGS:
        print("  none")


if __name__ == "__main__":
    try:
        main()
    except sqlite3.Error as e:
        sys.exit(f"sqlite error: {e}")
