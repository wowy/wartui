//! The shape of a capture file: its tables, the version that names them, and the check that refuses
//! any other version.
//!
//! The three sit together because an edit to one is an edit to another: a changed table moves
//! [`SCHEMA_VERSION`], and [`check_version`] is what makes a moved version refuse the files written
//! before it. The parent's `//!` says why there is no migration.

use rusqlite::Connection;

#[cfg(doc)]
use super::Store;
use super::StoreError;

/// The schema version this build writes and reads, and the only thing that names a file's shape.
/// Bump it for any change to a table, column or index, or to what a stored value wartui reads back
/// means. A comment or whitespace change does not bump it. Neither does a new optional `capture.*`
/// key in `kv`, because an absent key means unknown. Nor does a scan-table change:
/// `assignment.channels` holds the indices the bridge reported, read against the scan table of the
/// build that wrote the row, and no wartui code decodes the column against the scan table.
///
/// `store_keeps_schema_shape_when_schema_version_unchanged` compares the SQL of every table, index,
/// trigger and view, comments and whitespace aside, and fails on a difference without a bump. It
/// cannot see a change in meaning or a pragma, so the author bumps for a change in meaning by hand.
///
/// Captures stamped 1 span several shapes, so 1 names no shape and the count starts at 2.
pub const SCHEMA_VERSION: i32 = 20;

/// The schema, applied to every capture [`Store::create`] makes.
pub(super) const SCHEMA: &str = r"
-- The run this file holds, and the only one: `id` is always 1.
CREATE TABLE IF NOT EXISTS capture (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  started_at INTEGER NOT NULL,
  ended_at INTEGER,
  bridge_mac BLOB,
  bridge_fw TEXT,
  -- What carries the bridge's nodes: `no carrier`, `carrier-6`, `carrier-10` or `carrier-14`.
  -- It maps each stored slot to the name the operator read (`B1` is `N8` on the 14).
  node_board TEXT,
  -- The link the host reached the bridge over: `usb` or `bluetooth`, or `none` for a capture with
  -- no device, from the host's own sources alone. NULL under --sim, whose bridge is simulated.
  link TEXT,
  notes TEXT,
  -- 1 for test data: made with --sim (invented networks) or --lat/--lon (a fixed
  -- position). WDGWars and WiGLE ban both, so it is never uploaded.
  simulated INTEGER NOT NULL
);

-- One row per slot and the board its heartbeats named, written on each heartbeat. `slot` is the
-- bus name, as in `heartbeat`. `first_seen` is when the host first heard from the slot holding
-- this board, `last_seen` the board's latest heartbeat from it, and `capabilities` that
-- heartbeat's firmware version and flags (`0.1.0;5g`). A slot holds another board only after a
-- carrier power cycle; its latest board is its row with the highest `rowid`.
CREATE TABLE IF NOT EXISTS node (
  slot TEXT NOT NULL,
  mac BLOB NOT NULL,
  first_seen INTEGER NOT NULL,
  last_seen INTEGER NOT NULL,
  capabilities TEXT NOT NULL,
  PRIMARY KEY (slot, mac)
);

-- `slot` is the node-bus slot the heartbeat came from, by its bus name (`A1` to `B7`) on
-- every board. `capture.node_board` maps it to the carrier's silk name.
-- `wifi_refused` and `ble_refused` are the node's since-boot refusal counts as
-- the heartbeat carried them: raw, so a reboot shows as the value falling.
-- `reset_cause` is why the node is
-- running this boot (`power_on`, `brownout`, ...), the same on every row of a
-- boot. `vdd_mv` is the node chip's 3.3 V rail in millivolts and
-- `die_temp_c` its die temperature in whole degrees Celsius, calibrated, each NULL when
-- the node's read failed. `heap_free` is the node's free heap in bytes; a steady fall
-- across a capture is a leak in the node firmware. `heap_used` is the bytes in use, so
-- `heap_used + heap_free` is the heap's size, and `heap_high_water` the most in use since boot.
-- The `bus_` columns are the node's own view of the bus (`wartui_proto::bus::NodeBus`): each
-- count a raw wrapping 16-bit since-boot count, read as a difference between rows, so a reboot
-- shows as the value falling; `bus_handler_max_us` and `bus_settle_max_us` are since-boot
-- maxima in µs, saturating at 65535. `epoch` is the share the node holds, which
-- `assignment` says the bridge gave it.
CREATE TABLE IF NOT EXISTS heartbeat (
  id INTEGER PRIMARY KEY,
  node_mac BLOB NOT NULL,
  rx_at INTEGER NOT NULL,
  counter INTEGER NOT NULL,
  epoch INTEGER NOT NULL,
  slot TEXT NOT NULL,
  wifi_refused INTEGER NOT NULL,
  ble_refused INTEGER NOT NULL,
  reset_cause TEXT NOT NULL,
  vdd_mv INTEGER,
  die_temp_c INTEGER,
  heap_free INTEGER NOT NULL,
  heap_used INTEGER NOT NULL,
  heap_high_water INTEGER NOT NULL,
  bus_bad_magic INTEGER NOT NULL,
  bus_bad_crc INTEGER NOT NULL,
  bus_bad_len INTEGER NOT NULL,
  bus_gaps INTEGER NOT NULL,
  bus_early INTEGER NOT NULL,
  bus_arm_failed INTEGER NOT NULL,
  bus_inbox_full INTEGER NOT NULL,
  bus_out_of_order INTEGER NOT NULL,
  bus_repeats INTEGER NOT NULL,
  bus_replaced INTEGER NOT NULL,
  bus_resent INTEGER NOT NULL,
  bus_undelivered INTEGER NOT NULL,
  bus_handler_max_us INTEGER NOT NULL,
  bus_settle_max_us INTEGER NOT NULL,
  -- Whether the heartbeat arrived live or was replayed from the bridge's backlog.
  live INTEGER NOT NULL
);

-- The shares the bridge's planner reports in its `Fleet` frames: one row per slot whose share
-- differs from the one the previous report gave it, written as the report is read (`rx_at`).
-- The host sends no assignment and sees no delivery, so a row is what the P4 said it gave, and a
-- later `heartbeat` from `slot` carrying `epoch` is a node taking it: that row's `node_mac` names
-- the node. A row names no node itself, since the P4 reports a share before the host can know
-- who takes it. `slot` is the bus name, as in `heartbeat`. A slot whose share left the report
-- gets a row with `epoch` 0, `channels` 0 and `ble` 0: withdrawn. `channels` is the forty-two-bit SCAN_CHANNELS mask the share named, stored as the
-- integer it is: the indices are what the P4 reported, and which channels they name is the scan
-- table of the build that wrote the row. No wartui code decodes the column against the scan
-- table, and nothing rewrites it when the table changes -- a row records what was reported.
CREATE TABLE IF NOT EXISTS assignment (
  id INTEGER PRIMARY KEY,
  rx_at INTEGER NOT NULL,
  slot TEXT NOT NULL,
  epoch INTEGER NOT NULL,
  channels INTEGER NOT NULL,
  ble INTEGER NOT NULL
);

-- The capture's provenance (`capture.bus_version`, `capture.host_commit` and the like), whether
-- the run asks a deaf node to calibrate again (`capture.recover_deaf`, `true` or `false`), its
-- settings history (`capture.settings.*`), and, written together at the close and only when a write
-- failed, the rows lost to failed writes (`capture.rows_write_failed`) and to a full write queue
-- (`capture.rows_queue_dropped`, 0 included). Why wartui ended the capture itself
-- (`capture.ended_by`) is written after them, and only when it did.
CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);

-- One row per receiver the capture heard from: the fleet, and each source on the host
-- (`docs/sources.md` § In the store). `kind` is `fleet`, `pager`, `phone` or `sim`. `radio` is
-- `wifi`, `bluetooth` or `cellular`, NULL for the fleet, whose nodes do Wi-Fi and Bluetooth. `name`
-- is what the source calls itself, `capabilities` what it reported it can do, and `first_seen` when
-- the capture first heard from it.
CREATE TABLE IF NOT EXISTS source (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  radio TEXT,
  name TEXT NOT NULL,
  capabilities TEXT NOT NULL,
  first_seen INTEGER NOT NULL
);

-- One row per Wi-Fi or Bluetooth sighting. `id` is from the one sequence `cell_observation` shares,
-- so a range of ids covers both tables. `source` names its `source` row. It carries no foreign key:
-- the writer runs with `foreign_keys` on, and a sighting whose source row was not yet written would
-- fail its whole batch, which is lost. `rx_at` is when the engine took a node's sighting, and when
-- a host source heard its own, up to 30 s before the rows around it, so rows are not in `rx_at`
-- order by `id`. `lat` to `pos_at` say where the host was then. `slot` is the node's bus name for
-- the fleet's rows, NULL for any other source. `channel` is the number within its band, 0 for BLE,
-- and names no band;
-- `freq_mhz` is the center frequency a Wi-Fi sighting was heard on, NULL for BLE and for a node's
-- channel outside the scan table. `raw_body` is a node record's own bytes, NULL for any other
-- source.
CREATE TABLE IF NOT EXISTS observation (
  id INTEGER PRIMARY KEY,
  rx_at INTEGER NOT NULL,
  source INTEGER NOT NULL,
  slot TEXT,
  bssid BLOB NOT NULL,
  ssid BLOB,
  security TEXT NOT NULL,
  channel INTEGER NOT NULL,
  freq_mhz INTEGER,
  rssi INTEGER NOT NULL,
  kind TEXT NOT NULL,
  rcoi BLOB,
  mfgr_id INTEGER,
  lat REAL, lon REAL, alt REAL, accuracy REAL,
  pos_source TEXT NOT NULL,
  pos_at INTEGER,
  raw_body BLOB
);
-- Deliberately no unique constraint on bssid: every sighting is kept, with the source
-- that made it and the signal it saw. Deduplicating at ingest would throw away the
-- coverage data. Nor does the table have an index of any kind, though export groups by
-- bssid: `docs/store-io-findings.md` has the measurements that took both of them out.

-- One row per cell sighting, which only a source on the host makes. `id` is from the sequence
-- `observation.id` uses, so no id is in both tables and an export's id range covers the two.
-- `rx_at` is when the source heard it, as a host source's is on `observation`. `source` names its
-- `source` row and carries no foreign key, as there. `tech` is `gsm`, `wcdma`, `lte` or `nr`. `mcc`
-- and `mnc` are digits kept as text, since a leading zero is part of an MNC. `area` is the LAC of a
-- GSM or WCDMA cell and the TAC of an LTE or NR one. With `cell_id` they are the cell's whole
-- identity: a cell that lacks a part is never stored. `arfcn` is the channel number and `operator`
-- the network's name, each NULL when unknown. `dbm` is the signal, which each technology measures
-- its own way. The position columns are `observation`'s.
CREATE TABLE IF NOT EXISTS cell_observation (
  id INTEGER PRIMARY KEY,
  rx_at INTEGER NOT NULL,
  source INTEGER NOT NULL,
  tech TEXT NOT NULL,
  mcc TEXT NOT NULL,
  mnc TEXT NOT NULL,
  area INTEGER NOT NULL,
  cell_id INTEGER NOT NULL,
  arfcn INTEGER,
  operator TEXT,
  dbm INTEGER NOT NULL,
  lat REAL, lon REAL, alt REAL, accuracy REAL,
  pos_source TEXT NOT NULL,
  pos_at INTEGER
);

-- One row per bridge status reply, which the host polls for every few seconds.
-- `rx_count`, `dropped_tx`, `uptime_ms` and `rx_oversize` are the bridge's since-boot
-- counts as the reply carried them: raw, as `heartbeat` keeps its drop counts, so a
-- bridge reboot shows as the values falling. `rx_count` is the node records the bridge
-- forwarded; `rx_oversize` is those it dropped for being longer than any node sends, which
-- are not in `rx_count`. `host_frames` is how many node records this host had read off the
-- link when the reply arrived, taken with `rx_count` so the two pair closely but not exactly:
-- between two rows, the `rx_count` difference less the `host_frames` difference is records
-- lost on the host link plus the bridge's `dropped_tx`, give or take the records queued behind
-- the reply, which overtakes them.
-- The `radio_link_*` columns are the P4–C6 UART link's counters since boot, named as
-- `RadioLinkStats` names them. `host_uart_errors` counts
-- the P4's host receive polls since boot that saw one or more line errors or overflows on the
-- UART the host's frames arrive over, plus the restarts of that receive's DMA: host bytes lost or
-- corrupted. `fan_duty` is the carrier's lid fan duty in force, in percent, and `fan_rpm` its speed
-- over the bridge's last whole tach window: both NULL with no carrier, and `fan_rpm` NULL before
-- the bridge's first window since boot. The `supply_*` columns are the carrier's node supply as the
-- P4 takes it to be, all NULL with no carrier or with node power out of reach: `supply_lost` the
-- times since the P4 booted that it took the supply as out, `supply_lost_at_ms` the bridge uptime
-- at the last loss and `supply_back_at_ms` when a node last answered after one, each on
-- `uptime_ms`'s clock and NULL before any, and `supply_out` 1 while it takes the supply as out
-- now. `slots_present` is the slots the bridge counted holding a node, bit n set for the slot
-- whose byte is n (`A1` is 0, `B1` is 7). The rest are the bridge's
-- own chips: `p4_die_temp_c` is the P4's die temperature in whole degrees Celsius, calibrated,
-- read for the reply, NULL when the read failed. The `c6_*` columns are the C6's latest health
-- report, all NULL before this C6 life has sent one: its die temperature in whole degrees Celsius,
-- calibrated, and its 3.3 V rail in millivolts, each NULL when that read failed, and its heap in
-- use, free and most in use since it booted, in bytes.
CREATE TABLE IF NOT EXISTS bridge_status (
  id INTEGER PRIMARY KEY,
  rx_at INTEGER NOT NULL,
  rx_count INTEGER NOT NULL,
  dropped_tx INTEGER NOT NULL,
  uptime_ms INTEGER NOT NULL,
  host_frames INTEGER NOT NULL,
  rx_oversize INTEGER NOT NULL,
  radio_link_packets INTEGER NOT NULL,
  radio_link_crc_fail INTEGER NOT NULL,
  radio_link_bad_magic INTEGER NOT NULL,
  radio_link_seq_gap INTEGER NOT NULL,
  radio_link_uart_errors INTEGER NOT NULL,
  radio_link_radio_crc_fail INTEGER NOT NULL,
  radio_link_radio_bad_magic INTEGER NOT NULL,
  radio_link_radio_seq_gap INTEGER NOT NULL,
  radio_link_radio_uart_errors INTEGER NOT NULL,
  host_uart_errors INTEGER NOT NULL,
  fan_duty INTEGER,
  fan_rpm INTEGER,
  supply_lost INTEGER,
  supply_lost_at_ms INTEGER,
  supply_back_at_ms INTEGER,
  supply_out INTEGER,
  slots_present INTEGER NOT NULL,
  p4_die_temp_c INTEGER,
  c6_die_temp_c INTEGER,
  c6_vdd_mv INTEGER,
  c6_heap_used INTEGER,
  c6_heap_free INTEGER,
  c6_heap_high_water INTEGER
);

-- One row per queue a bridge status reply reported, with the reply's since-boot figures:
-- `high_water` is the most the queue has held since the bridge booted, `dropped` what it
-- has evicted or refused. `queue` names it as `wartui status` does. Every count is bytes.
CREATE TABLE IF NOT EXISTS bridge_queue (
  status_id INTEGER NOT NULL REFERENCES bridge_status(id),
  queue TEXT NOT NULL,
  capacity INTEGER NOT NULL,
  high_water INTEGER NOT NULL,
  dropped INTEGER NOT NULL
);

-- One row per bridge status reply, beside its `bridge_status` row: the Bluetooth host link as the
-- reply carried it. `owner` is who the P4's host queue served: `none`, `usb` or `bluetooth`.
-- `bonds` is the bonds the P4 keeps. `pair_window` is `closed`, `open` with `pair_window_secs`
-- left, or `until-bonded`, open until a host pairs because no bond is stored; `pair_window_secs`
-- is NULL unless `open`. The `central_*` columns are the central connected to the C6, all NULL
-- with none: whether its link is encrypted, whether it holds a stored bond, its ATT MTU, its PHY
-- (1 for 1M, 2 for 2M, 3 for Coded) and its connection interval in microseconds. The rest are the
-- C6's counters since it booted, named as `BleCounters` names them: raw, so a C6 restart shows as
-- the values falling. `last_disconnect` is the latest disconnection's HCI reason code, 0 before
-- the first; `resynced_bytes` is host stream bytes lost on the way from the P4 to the C6;
-- `dropped_writes` is bytes a central wrote that the C6 dropped; `phy` and `interval_us` are the
-- C6's own reading of its connection, 0 with none.
CREATE TABLE IF NOT EXISTS bridge_bluetooth (
  status_id INTEGER PRIMARY KEY REFERENCES bridge_status(id),
  owner TEXT NOT NULL,
  bonds INTEGER NOT NULL,
  pair_window TEXT NOT NULL,
  pair_window_secs INTEGER,
  central_encrypted INTEGER,
  central_bonded INTEGER,
  central_mtu INTEGER,
  central_phy INTEGER,
  central_interval_us INTEGER,
  pairings INTEGER NOT NULL,
  failed_pairings INTEGER NOT NULL,
  unbonded_kicks INTEGER NOT NULL,
  last_disconnect INTEGER NOT NULL,
  resynced_bytes INTEGER NOT NULL,
  dropped_writes INTEGER NOT NULL,
  phy INTEGER NOT NULL,
  interval_us INTEGER NOT NULL
);

-- One row at the start, every 5 s, and at shutdown: the host's own state, sampled on a timer of
-- its own so it carries on while the bridge is gone. `frames` through `incompatible`
-- and `store_written`/`store_dropped` are counts since the capture began, and `store_dropped` is
-- every row lost, to a full write queue or a failed write. `lag_peak_us`,
-- `store_queue_peak` and `store_commit_peak_us` are the largest since the previous row.
-- `throttled` is the Raspberry Pi firmware's `get_throttled` word, NULL off a Pi; `soc_temp_mc` is
-- the host's temperature in milli-degrees Celsius, thermal zone 0 or the battery gauge's on a host
-- with none (the Pager), NULL when unreadable. `battery_mv` and `battery_ma` are the battery fuel
-- gauge's voltage and current, current positive while charging, NULL on a host without one.
-- `battery_pct` is the battery's charge in percent, 0–100, NULL on a host without a gauge that
-- reports one.
CREATE TABLE IF NOT EXISTS host_status (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  frames INTEGER NOT NULL,
  duplicate_batches INTEGER NOT NULL,
  garbled INTEGER NOT NULL,
  undecodable INTEGER NOT NULL,
  incompatible INTEGER NOT NULL,
  lag_peak_us INTEGER NOT NULL,
  store_written INTEGER NOT NULL,
  store_dropped INTEGER NOT NULL,
  store_queue_peak INTEGER NOT NULL,
  store_commit_peak_us INTEGER NOT NULL,
  throttled INTEGER,
  soc_temp_mc INTEGER,
  battery_mv INTEGER,
  battery_ma INTEGER,
  battery_pct INTEGER
);

-- One row per gap in a slot's batch `seq`. `slot` is the bus name, as in `heartbeat`.
-- `rx_at` is when the batch after the gap
-- arrived, not when the lost batches were sent. `lost` is `seq - after_seq - 1`
-- modulo 2^16, and only gaps under 1024 are recorded, the rule the live count
-- follows. Summing `lost` gives the footer's `lost` total.
CREATE TABLE IF NOT EXISTS batch_gap (
  id INTEGER PRIMARY KEY,
  slot TEXT NOT NULL,
  rx_at INTEGER NOT NULL,
  after_seq INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  lost INTEGER NOT NULL
);

-- One row per panic a node reported, which it sends once in the boot after the panic. `slot` is
-- the bus name, as in `heartbeat`, and `message` the panic's `{file}:{line}:{column}: {message}`,
-- cut at 240 bytes. `reset_cause` is what the node's latest heartbeat said when the row arrived,
-- so that boot's cause, and NULL when no heartbeat had.
CREATE TABLE IF NOT EXISTS node_panic (
  id INTEGER PRIMARY KEY,
  node_mac BLOB NOT NULL,
  rx_at INTEGER NOT NULL,
  slot TEXT NOT NULL,
  reset_cause TEXT,
  message TEXT NOT NULL
);

-- One row per channel of each listen record a node sent with its heartbeat: what its radio
-- received on `channel` over `dwells` dwells since the last one, for its receive floor. `slot` is
-- the bus name, as in `heartbeat`. `frames` counts frames of any type, `beacons` the beacons and
-- probe responses among them; both saturate, as `dwells` does. `weakest_rssi` and the noise floor
-- pair are dBm, and NULL when `frames` is 0.
CREATE TABLE IF NOT EXISTS listen (
  id INTEGER PRIMARY KEY,
  node_mac BLOB NOT NULL,
  rx_at INTEGER NOT NULL,
  slot TEXT NOT NULL,
  channel INTEGER NOT NULL,
  dwells INTEGER NOT NULL,
  frames INTEGER NOT NULL,
  beacons INTEGER NOT NULL,
  weakest_rssi INTEGER,
  noise_floor_min INTEGER,
  noise_floor_max INTEGER
);

-- One row per channel a node was judged deaf on, once per pair in a node's life. `rx_at` is the
-- `Listen` that settled it, and `dwells`, `frames` and `weakest_rssi` (dBm, NULL with no frame) are
-- those of the window that settled it, not the life's: a node that went deaf mid-run heard weaker
-- frames before it. `dwells` and `frames` count only the records that arrived while the device
-- moved, so the window's `listen` rows can sum to more; `weakest_rssi` covers them all. `tier` is
-- the tier those counts reached: `frames` (1,000 dwells and 50 frames) or `few_frames` (2,000
-- dwells and 5 frames, short of 50). `action` is `calibrate` when the engine asked the node to
-- calibrate its receiver again, in that moment or once the request was clear of other nodes'
-- calibrations, and `none` when it asked for nothing: the node's one try of the run was used, the
-- run kept deaf nodes (`capture.recover_deaf`), or the scan or the link was not there. A request
-- not yet sent is dropped when the node calibrates for the bridge first, or restarts. A
-- `calibration` row says what came of it. A calibration ends a life's counts as a restart does.
CREATE TABLE IF NOT EXISTS deaf_pair (
  id INTEGER PRIMARY KEY,
  rx_at INTEGER NOT NULL,
  slot TEXT NOT NULL,
  node_mac BLOB NOT NULL,
  channel INTEGER NOT NULL,
  dwells INTEGER NOT NULL,
  frames INTEGER NOT NULL,
  weakest_rssi INTEGER,
  tier TEXT NOT NULL,
  action TEXT NOT NULL
);

-- One row per answer the bridge gave this capture to a power-cycle of one node. `outcome` is
-- `done`, `failed` (the carrier's switch did not answer), `not_driven` (no such slot) or
-- `no_carrier`. Only the operator asks. A restart after a `done` row is that cycle's.
CREATE TABLE IF NOT EXISTS power_cycle (
  id INTEGER PRIMARY KEY,
  rx_at INTEGER NOT NULL,
  slot TEXT NOT NULL,
  outcome TEXT NOT NULL
);

-- One row per answer from a node asked to calibrate its receiver again, by the bridge after a boot
-- or by the run when it was deaf, and one per request of the run's that got none. The run's answer
-- follows a `deaf_pair` row of its slot whose `action` is `calibrate`. `outcome` is the answer,
-- `calibrated`, `not_calibrated` (its receiver did not calibrate), `radio_off` or `updating` (it
-- was taking an update), or why none came: `undelivered`, `no_answer` within 5 s, `link_lost` or
-- `restarted`. `took_ms` is how long the calibration took, NULL unless the node attempted one.
CREATE TABLE IF NOT EXISTS calibration (
  id INTEGER PRIMARY KEY,
  rx_at INTEGER NOT NULL,
  slot TEXT NOT NULL,
  node_mac BLOB NOT NULL,
  outcome TEXT NOT NULL,
  took_ms INTEGER
);

-- One row per node record, kept only with `--record-raw`: the slot it came from, its type
-- byte (`bus::UpType`) and its body verbatim.
CREATE TABLE IF NOT EXISTS raw_frame (
  id INTEGER PRIMARY KEY,
  rx_at INTEGER NOT NULL,
  slot TEXT NOT NULL,
  kind INTEGER NOT NULL,
  bytes BLOB NOT NULL
);

-- One row per upload of the whole capture to a site, written once the site has queued every
-- part. `site` is `UploadSite::name`. `jobs` is the site's name for each part, in order, joined
-- with `, `: WDGWars' job numbers, or WiGLE's transaction ids. wartui does not follow the site's
-- import. `rows` is the rows sent, every part's. `--resend` adds another row, and the newest is
-- the one read.
CREATE TABLE IF NOT EXISTS upload (
  id INTEGER PRIMARY KEY,
  site TEXT NOT NULL,
  uploaded_at INTEGER NOT NULL,
  jobs TEXT NOT NULL,
  rows INTEGER NOT NULL
);
";

/// Refuse a database stamped with any marker but this build's. With no migration before 1.0, a
/// lower marker is as foreign as a higher one. A file reading 0 has not had [`Store::create`]
/// commit its schema yet.
///
/// A file with this build's marker must also have a `capture` table, or it is not a capture. The
/// marker commits in the same transaction as the tables, so a running capture never fails this.
pub(super) fn check_version(conn: &Connection) -> Result<(), StoreError> {
    let found: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    match found {
        0 => Ok(()),
        SCHEMA_VERSION => {
            let is_capture: bool = conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master \
                 WHERE type = 'table' AND name = 'capture')",
                [],
                |row| row.get(0),
            )?;
            if is_capture { Ok(()) } else { Err(StoreError::NotACapture) }
        }
        found => Err(StoreError::SchemaMismatch { found, ours: SCHEMA_VERSION }),
    }
}
