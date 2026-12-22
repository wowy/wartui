//! The observation store: SQLite, one writer thread, batched transactions.
//!
//! SQLite is the system of record and the WiGLE CSV an export from it. A CSV-only capture cannot be
//! re-exported after a decoder fix, queried mid-run, or asked which node saw a network.
//!
//! A sighting is filed by its source, a `source` row, and a node's also by the node-bus slot it
//! came from, since a node's frames carry their slot and only its heartbeat carries its MAC. Batch
//! gaps are filed by slot too. The `node` table pairs the two: one row per slot and the board
//! whose heartbeats came from it.
//!
//! One thread owns the connection: SQLite serializes writes anyway, so sharing one buys contention,
//! not throughput. Writes are batched to [`StoreConfig::batch_rows`] or
//! [`StoreConfig::batch_interval`], whichever comes first. A commit per row is an fsync per row, a
//! hundred inserts a second instead of a hundred thousand. The interval keeps a quiet fleet's rows
//! from sitting unwritten. The queue is bounded and drops rather than blocks, because a lost
//! observation is one row while a stalled engine misses everything. Drops are counted and shown.
//!
//! A batch that will not commit is lost whole, with no retry: behind a filling queue, retrying
//! would turn a full disk into a wedged capture. Its rows are counted apart from the queue's
//! drops, with what stopped them ([`WriteFailure`]), because the fixes differ: a full disk needs
//! room, and a full queue a faster card.
//!
//! A second thread with its own connection copies the WAL back into the file after each commit
//! ([`Checkpoint::Background`]), so no commit waits for the card. `docs/store-io-findings.md` has
//! the measurements behind the batching, the checkpoint and the lack of any index on sightings.
//!
//! A file holds one run. [`Store::create`] refuses a path that exists, so every export, analysis
//! and upload cutoff is about one file, with no run to pick. Each upload site keeps its own cutoff
//! ([`UploadSite`]), since what one site holds says nothing about the other.
//!
//! Each status reply's Bluetooth host link is a `bridge_bluetooth` row beside its `bridge_status`
//! row, as its queues are `bridge_queue` rows: its counters are the C6's, which restart with the C6
//! while the P4's run on, and its central columns are null whenever no central is connected. A
//! capture over USB keeps it too, since a Bluetooth host waiting behind USB shows only there. The
//! link the host used is a `capture` column, written once at [`Store::create`]: a run picks its
//! link before it opens it, and keeps it.
//!
//! A node judged deaf on a channel is a `deaf_pair` row naming the tier that judged it, and every
//! bridge answer to a power-cycle a `power_cycle` row with who asked, the engine for a deaf node or
//! the operator (`engine/deaf.rs`). A review then tells a restart the run caused from a supply
//! event, and a verdict on a few frames from one on many. Whether the run cycles deaf nodes at
//! all is `capture.recover_deaf`, written once at [`Store::create`].
//!
//! The version marker, [`SCHEMA_VERSION`], names a file's shape. [`check_version`] refuses any
//! other marker, because queries against another shape fail or misread. There is no migration to
//! offer, so the fix for a refused file is a new `--db` path.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use portable_atomic::{AtomicU8, AtomicU64, Ordering};
pub use rusqlite::Connection;
use rusqlite::{ErrorCode, OpenFlags, OptionalExtension, params};
use wartui_proto::bus::{BUS_VERSION, RecordKind, Security};
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{PairWindow, PowerOutcome};
use wartui_proto::plan::{ChannelPool, PlanSettings, Planner};
use wartui_proto::reset::ResetCause;

pub use crate::engine::WriteFailure;
use crate::engine::{StopReason, StorePeaks, StoreStats};
use crate::record::{CaptureSettings, HostLink, Record, SourceRadio};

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
pub const SCHEMA_VERSION: i32 = 15;

/// The `kv` key holding the count of rows lost to failed writes. Written at the close, and only
/// when there were any. A capture that was cut off, or whose disk was still full at the close, has
/// none whatever it lost.
pub(crate) const ROWS_WRITE_FAILED: &str = "capture.rows_write_failed";

/// The `kv` key holding the count of rows the full queue dropped, 0 included. Written with
/// [`ROWS_WRITE_FAILED`] and never without it: failed writes take `host_status` rows too, so only
/// the pair says what the capture lost in all. With no failed write, those rows say it.
pub(crate) const ROWS_QUEUE_DROPPED: &str = "capture.rows_queue_dropped";

/// The `kv` key holding why wartui ended the capture, an [`EndedBy::name`]. Written at the close, and
/// only when it did. Without it the reason is unknown: somebody stopped the capture, it was cut off,
/// or the key found no room.
const ENDED_BY: &str = "capture.ended_by";

/// Why wartui ended a capture, as the file keeps it: a [`StopReason`] without its figures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedBy {
    /// [`StopReason::LowSpace`].
    LowSpace,
    /// [`StopReason::DiskFull`].
    DiskFull,
}

impl EndedBy {
    /// The token stored for it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::LowSpace => "low_space",
            Self::DiskFull => "disk_full",
        }
    }

    /// The reason a stored token names, or `None` for one [`Self::name`] never writes.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "low_space" => Some(Self::LowSpace),
            "disk_full" => Some(Self::DiskFull),
            _ => None,
        }
    }
}

impl From<StopReason> for EndedBy {
    fn from(reason: StopReason) -> Self {
        match reason {
            StopReason::LowSpace { .. } => Self::LowSpace,
            StopReason::DiskFull => Self::DiskFull,
        }
    }
}

/// The schema, applied to every capture [`Store::create`] makes.
const SCHEMA: &str = r"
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
  -- The link the host reached the bridge over: `usb` or `bluetooth`. NULL under --sim, whose
  -- bridge is simulated.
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
-- the run power-cycles a node deaf on a channel (`capture.recover_deaf`, `true` or `false`), its
-- settings history (`capture.settings.*`), and, written together at the close and only when a write
-- failed, the rows lost to failed writes (`capture.rows_write_failed`) and to a full write queue
-- (`capture.rows_queue_dropped`, 0 included). Why wartui ended the capture itself
-- (`capture.ended_by`) is written after them, and only when it did.
CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT NOT NULL);

-- One row per receiver the capture heard from: the fleet, and each source on the host
-- (`docs/sources.md` § In the store). `kind` is `fleet`, `pager`, `phone` or `sim`. `radio` is
-- `wifi` or `bluetooth`, NULL for the fleet, whose nodes do both. `name` is what the source calls
-- itself, `capabilities` what it reported it can do, and `first_seen` when the capture first heard
-- from it.
CREATE TABLE IF NOT EXISTS source (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  radio TEXT,
  name TEXT NOT NULL,
  capabilities TEXT NOT NULL,
  first_seen INTEGER NOT NULL
);

-- One row per sighting. `source` names its `source` row. It carries no foreign key: the writer
-- runs with `foreign_keys` on, and a sighting whose source row was not yet written would fail its
-- whole batch, which is lost. `slot` is the node's bus name for the fleet's rows, NULL for any
-- other source. `channel` is the number within its band, 0 for BLE, and names no band;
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

-- One row per channel a node was judged deaf on, once per pair in a node's life: from the
-- `Listen` that settled it, its life's `dwells`, `frames` and `weakest_rssi` (dBm, NULL with no
-- frame) as judged. `tier` is the tier those counts reached: `frames` (1,000 dwells and 50
-- frames) or `few_frames` (2,000 dwells and 5 frames, short of 50). `action` is `power_cycle`
-- when the engine asked for the node's power-cycle in that moment, and `none` when it asked for
-- nothing: the node's one cycle of the run was used, the run kept deaf nodes
-- (`capture.recover_deaf`), or the scan, the link or the carrier was not there.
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
-- `no_carrier`. `reason` is `deaf` when the engine asked for a node deaf on a channel, and
-- `operator` when the operator did. A restart after a `done` row is that cycle's.
CREATE TABLE IF NOT EXISTS power_cycle (
  id INTEGER PRIMARY KEY,
  rx_at INTEGER NOT NULL,
  slot TEXT NOT NULL,
  outcome TEXT NOT NULL,
  reason TEXT NOT NULL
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

-- One row per upload a site queued. `site` is `UploadSite::name`, and each site keeps its own
-- cutoff. `through_id` is the last observation id the upload covered; the next upload to that
-- site sends only observations stored after it. Ids follow commit order, so the cutoff is exact
-- even when one frame's sightings span two commits. `job` is the site's name for the upload:
-- WDGWars' job number, or WiGLE's transaction id. `result` is NULL until it is written, then
-- 'queued' for either site: the site took the file, and wartui does not follow its import.
CREATE TABLE IF NOT EXISTS upload (
  id INTEGER PRIMARY KEY,
  site TEXT NOT NULL,
  through_id INTEGER NOT NULL,
  uploaded_at INTEGER NOT NULL,
  job TEXT NOT NULL,
  rows INTEGER NOT NULL,
  result TEXT
);
";

/// Why the store could not be opened or written.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// SQLite said no.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// The writer thread could not be started.
    #[error("could not start the store writer thread: {0}")]
    Spawn(#[source] std::io::Error),
    /// The path is taken. A capture holds one run, so it is never appended to.
    #[error("{} already exists; a capture holds one run, so name a new --db", .0.display())]
    Exists(PathBuf),
    /// The file is there but this user cannot write it.
    #[error("{} cannot be written", .0.display())]
    ReadOnly(PathBuf),
    /// The database file could not be created.
    #[error("could not create the database file: {0}")]
    Create(#[source] std::io::Error),
    /// The database carries another schema version's marker.
    #[error(
        "capture is schema v{found}, and this build handles only v{ours}: read it with the wartui \
         build that wrote it, or start a new capture at a different --db path to record"
    )]
    SchemaMismatch {
        /// What the file says.
        found: i32,
        /// What this build writes.
        ours: i32,
    },
    /// The file carries this build's marker and has no `capture` table.
    #[error("this file is not a wartui capture: it has no capture table")]
    NotACapture,
    /// [`fold_wal`]'s checkpoint left frames in the WAL: another connection held a lock, or the
    /// pass copied fewer frames than the log held.
    #[error("the WAL was not folded in: {copied} of {frames} frames copied, busy: {busy}")]
    Unfolded {
        /// Whether SQLite said it could not finish, for want of a lock.
        busy: bool,
        /// Frames in the WAL.
        frames: i64,
        /// Frames copied into the database file.
        copied: i64,
    },
}

/// How the store should behave.
#[derive(Debug, Clone)]
pub struct StoreConfig {
    /// Where the database lives.
    pub path: PathBuf,
    /// Commit once this many rows are pending.
    pub batch_rows: usize,
    /// Commit at least this often, so a quiet fleet's rows still land.
    pub batch_interval: Duration,
    /// Queue depth between the engine and the writer.
    pub queue_depth: usize,
    /// The writer's page cache, in KiB. `None` leaves SQLite's default, about 2 MiB.
    pub cache_kib: Option<u32>,
    /// WAL pages before a commit checkpoints it. `None` leaves SQLite's 1000.
    pub wal_autocheckpoint_pages: Option<u32>,
    /// Page size in bytes, taken only by a new file since WAL keeps its size. `None` leaves
    /// SQLite's 4096.
    pub page_size: Option<u32>,
    /// The most pages the writer may grow the database to, past which a batch fails as it does on
    /// a full disk. For tests, which cannot fill one. `None` leaves SQLite's limit. It holds for
    /// the writer's connection alone, since SQLite keeps it per connection and not in the file. It
    /// does not limit the WAL, so a write that adds no page still lands, where a full disk can
    /// refuse even that.
    pub max_pages: Option<u32>,
    /// Keep every batch's wall time for [`Store::close`]. Off unless `wartui bench` asks: it grows
    /// per commit.
    pub timings: bool,
    /// When the WAL is copied back into the database file.
    pub checkpoint: Checkpoint,
}

/// When the WAL is copied back into the database file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Checkpoint {
    /// SQLite's own, inside whichever commit takes the WAL past its limit
    /// ([`StoreConfig::wal_autocheckpoint_pages`]), so that commit waits for the card.
    #[default]
    Inline,
    /// A thread of its own with a connection of its own, so the writer does not wait.
    ///
    /// Woken by each commit, at most once every `every`, it copies the WAL back with a `PASSIVE`
    /// checkpoint that runs beside the writer. Timing matters: SQLite rewinds the WAL only when a
    /// writer starts a transaction and finds every frame copied. A pass that finishes before the
    /// next commit keeps the WAL one commit long. On a timer, passes straddle commits, never catch
    /// up, and the WAL only grows (`docs/store-io-findings.md`). If commits still outpace the card,
    /// the file grows anyway. Past `truncate_at` bytes, once a pass has caught up so nothing is
    /// left to copy under the writer's lock, a `TRUNCATE` rewinds it.
    Background {
        /// The least time between passes. Zero is a pass after every commit.
        every: Duration,
        /// The WAL file size in bytes past which to truncate it.
        truncate_at: u64,
    },
}

/// What the background checkpointer did. Empty under [`Checkpoint::Inline`], whose checkpoints sit
/// inside commit timings.
#[derive(Debug, Clone, Default)]
pub struct CheckpointReport {
    /// Every passive pass, in order.
    pub passes: Vec<CheckpointPass>,
    /// Every truncating checkpoint, in order.
    pub truncations: Vec<CheckpointPass>,
}

/// One checkpoint.
#[derive(Debug, Clone, Copy)]
pub struct CheckpointPass {
    /// When it returned, so a benchmark can leave out its warm-up.
    pub finished_at: Instant,
    /// How long it took.
    pub took: Duration,
    /// Frames in the WAL when it ran.
    pub frames: i64,
    /// Frames it had copied into the database file when it returned.
    pub copied: i64,
    /// Whether SQLite said it could not finish, for want of a lock.
    pub busy: bool,
}

impl StoreConfig {
    /// Defaults for a live capture on a microSD card: commit every second or 16,384 rows, queue up
    /// to 16,384 records, checkpoint from its own thread after each commit, and SQLite's cache and
    /// page size.
    ///
    /// Measured on a Raspberry Pi writing a full drive to a card (`docs/store-io-findings.md`). A
    /// commit a second rewrites each touched page once a second, not ten times, and checkpointing
    /// right after lets the writer rewind the WAL. Together they cut bytes written from 2.8× the
    /// database to 2.2×, and the slowest batch from 149 ms to 58 ms. The queue is about 1.4 s of a
    /// drive's rows for about 2 MiB, against that 58 ms. A crash loses at most the uncommitted
    /// second plus the queue. The checkpoint syncs the WAL once a second, so a power cut loses no
    /// more.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            batch_rows: 16_384,
            batch_interval: Duration::from_secs(1),
            queue_depth: 16_384,
            cache_kib: None,
            wal_autocheckpoint_pages: None,
            page_size: None,
            max_pages: None,
            timings: false,
            // A pass after every commit. Truncation is a valve a one-commit WAL never reaches.
            checkpoint: Checkpoint::Background { every: Duration::ZERO, truncate_at: 64 << 20 },
        }
    }
}

/// What the writer did over the store's life, from [`Store::close`]. For `wartui bench`, which
/// judges store changes on the slow cards they matter on. The view needs only [`StoreStats`].
#[derive(Debug, Clone, Default)]
pub struct StoreReport {
    /// Rows written.
    pub written: u64,
    /// Rows dropped by a full queue.
    pub dropped: u64,
    /// Rows lost to a batch that would not commit.
    pub failed: u64,
    /// What stopped the batches in `failed`, or `None` when it is 0.
    pub failure: Option<WriteFailure>,
    /// Every committed batch, in order, if [`StoreConfig::timings`] asked.
    pub batches: Vec<BatchTiming>,
    /// What the background checkpointer did, if there was one.
    pub checkpoints: CheckpointReport,
}

impl StoreReport {
    /// Every row lost, whether to a full queue or a failed batch.
    #[must_use]
    pub const fn lost(&self) -> u64 {
        self.dropped.saturating_add(self.failed)
    }
}

/// One committed batch, as [`StoreReport`] keeps it.
#[derive(Debug, Clone, Copy)]
pub struct BatchTiming {
    /// When the commit returned, so a benchmark can leave out its warm-up.
    pub committed_at: Instant,
    /// Rows in the batch.
    pub rows: usize,
    /// Statements and commit together.
    pub batch: Duration,
    /// The `COMMIT` alone, where the WAL is written and SQLite runs any automatic checkpoint.
    pub commit: Duration,
}

/// What to record about the capture being created. Not the bridge's identity: a capture is created
/// before any bridge announces itself, so that arrives later as a [`Record::Bridge`].
#[derive(Debug, Clone, Default)]
pub struct CaptureInfo {
    /// Anything the operator wants to remember about this run.
    pub notes: Option<String>,
    /// Whether it holds test data: made with `--sim` or `--lat`/`--lon`.
    pub simulated: bool,
    /// The link the host reaches the bridge over, or `None` under `--sim`.
    pub link: Option<HostLink>,
    /// Whether the run power-cycles a node deaf on a channel, kept as `capture.recover_deaf`.
    pub recover_deaf: bool,
}

/// The `kv` key holding whether the run power-cycles a node deaf on a channel, `true` or `false`.
/// Written at creation.
pub const RECOVER_DEAF: &str = "capture.recover_deaf";

/// The link this capture's host used, or `None` under `--sim`.
///
/// # Errors
/// If the query fails.
pub fn capture_link(conn: &Connection) -> rusqlite::Result<Option<HostLink>> {
    let name: Option<String> =
        conn.query_row("SELECT link FROM capture WHERE id = 1", [], |row| row.get(0))?;
    Ok(name.as_deref().and_then(HostLink::from_name))
}

/// Why wartui ended this capture itself, or `None` when it did not or the file does not say.
///
/// # Errors
/// If the query fails.
pub fn ended_by(conn: &Connection) -> rusqlite::Result<Option<EndedBy>> {
    let name: Option<String> =
        conn.query_row("SELECT v FROM kv WHERE k = ?1", [ENDED_BY], |row| row.get(0)).optional()?;
    Ok(name.as_deref().and_then(EndedBy::from_name))
}

/// Host identity and applied initial settings, supplied by the executable creating a capture.
///
/// Missing values are unknown, never inferred from a shared package or firmware version.
#[derive(Debug, Clone, Default)]
pub struct CaptureProvenance {
    /// Executable's package version.
    pub host_version: Option<String>,
    /// Short git hash of the build.
    pub host_commit: Option<String>,
    /// Release tag, if this is a tagged executable.
    pub release_tag: Option<String>,
    /// Applied settings before the runtime begins, committed atomically with capture metadata.
    pub initial_settings: Option<CaptureSettings>,
}

/// [`Stats::failure`]'s values, in rank order, so keeping the largest keeps a full disk.
const NO_FAILURE: u8 = 0;
const FAILURE_OTHER: u8 = 1;
const FAILURE_FULL: u8 = 2;

#[derive(Debug, Default)]
struct Stats {
    written: AtomicU64,
    dropped: AtomicU64,
    failed: AtomicU64,
    /// What stopped the batches in `failed`: [`NO_FAILURE`], [`FAILURE_OTHER`] or [`FAILURE_FULL`].
    failure: AtomicU8,
    /// Records in the queue, counted in by [`Store::offer`] and out by the writer.
    queued: AtomicU64,
    /// The largest `queued` since [`Store::take_peaks`].
    queue_peak: AtomicU64,
    /// The slowest batch since [`Store::take_peaks`], in microseconds.
    commit_peak_us: AtomicU64,
    /// Why the capture ended itself, set ahead of the close for the writer to record.
    ended_by: OnceLock<EndedBy>,
}

impl Stats {
    /// Count a batch of `rows` that would not commit. The kind goes first, so a reader that sees
    /// the rows sees what stopped them.
    fn count_failed(&self, rows: u64, failure: WriteFailure) {
        let rank = match failure {
            WriteFailure::Other => FAILURE_OTHER,
            WriteFailure::Full => FAILURE_FULL,
        };
        self.failure.fetch_max(rank, Ordering::Relaxed);
        self.failed.fetch_add(rows, Ordering::Release);
    }

    /// The running totals.
    fn read(&self) -> StoreStats {
        let failed = self.failed.load(Ordering::Acquire);
        StoreStats {
            written: self.written.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            failed,
            failure: match self.failure.load(Ordering::Relaxed) {
                NO_FAILURE => None,
                FAILURE_FULL => Some(WriteFailure::Full),
                _ => Some(WriteFailure::Other),
            },
        }
    }
}

/// A handle to the writer thread.
#[derive(Debug)]
pub struct Store {
    tx: Option<SyncSender<Record>>,
    stats: Arc<Stats>,
    join: Option<JoinHandle<StoreReport>>,
    /// The background checkpointer, under [`Checkpoint::Background`]. It stops with the writer,
    /// which holds the only thing that wakes it.
    checkpointer: Option<JoinHandle<CheckpointReport>>,
    /// Passes that caught up, counted live. Not a third field in [`Stats`], so the two threads
    /// writing them do not share a cache line.
    caught_up: Arc<AtomicU64>,
}

impl Store {
    /// Create the database at an unoccupied path and start the writer. `create_new` makes the file
    /// before SQLite sees it, so a taken path, even one another process takes first, is refused.
    ///
    /// # Errors
    /// [`StoreError::Exists`] if the path is taken, otherwise [`StoreError`] if creating the file,
    /// applying the schema or starting the writer fails.
    pub fn create(
        config: &StoreConfig,
        capture: &CaptureInfo,
        started_at_ms: i64,
    ) -> Result<Self, StoreError> {
        Self::create_with_provenance(config, capture, started_at_ms, &CaptureProvenance::default())
    }

    /// Create a capture with durable host provenance in the existing key/value table.
    ///
    /// # Errors
    /// Same as [`Self::create`]. No existing file is altered or migrated.
    pub fn create_with_provenance(
        config: &StoreConfig,
        capture: &CaptureInfo,
        started_at_ms: i64,
        provenance: &CaptureProvenance,
    ) -> Result<Self, StoreError> {
        std::fs::OpenOptions::new().write(true).create_new(true).open(&config.path).map_err(
            |e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => StoreError::Exists(config.path.clone()),
                _ => StoreError::Create(e),
            },
        )?;
        let mut conn = Connection::open(&config.path)?;
        prepare(&conn, config)?;
        // All or nothing. The marker says the tables exist, so a half-applied schema would pass
        // `check_version` and fail on a missing table.
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.execute(
            "INSERT INTO capture (id, started_at, link, notes, simulated) \
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                started_at_ms,
                capture.link.map(HostLink::name),
                capture.notes,
                capture.simulated
            ],
        )?;
        for (key, value) in [
            ("capture.bus_version", Some(BUS_VERSION.to_string())),
            (RECOVER_DEAF, Some(capture.recover_deaf.to_string())),
            ("capture.core_version", Some(env!("CARGO_PKG_VERSION").to_owned())),
            ("capture.host_version", provenance.host_version.clone()),
            ("capture.host_commit", provenance.host_commit.clone()),
            ("capture.release_tag", provenance.release_tag.clone()),
            (
                "capture.settings.initial",
                provenance.initial_settings.map(|settings| settings_text(started_at_ms, settings)),
            ),
        ] {
            if let Some(value) = value {
                tx.execute("INSERT INTO kv (k, v) VALUES (?1, ?2)", params![key, value])?;
            }
        }
        tx.commit()?;

        // One waiting wake-up stands for any number of commits, so the channel holds one.
        let (wake, woken) = match config.checkpoint {
            Checkpoint::Inline => (None, None),
            Checkpoint::Background { .. } => {
                let (wake, woken) = sync_channel(1);
                (Some(wake), Some(woken))
            }
        };

        let (tx, rx) = sync_channel(config.queue_depth);
        let stats = Arc::new(Stats::default());
        let join = std::thread::Builder::new()
            .name("wartui-store".to_owned())
            .spawn({
                let stats = Arc::clone(&stats);
                let config = config.clone();
                move || writer(conn, &rx, &config, &stats, wake.as_ref())
            })
            .map_err(StoreError::Spawn)?;

        let caught_up = Arc::new(AtomicU64::new(0));
        let checkpointer = match (config.checkpoint, woken) {
            (Checkpoint::Background { every, truncate_at }, Some(woken)) => {
                let conn = Connection::open(&config.path)?;
                // Waits out the writer's commit rather than failing a truncation on it.
                conn.busy_timeout(Duration::from_secs(5))?;
                let wal = wal_path(&config.path);
                let counted = Arc::clone(&caught_up);
                let join = std::thread::Builder::new()
                    .name("wartui-checkpoint".to_owned())
                    .spawn(move || checkpointer(&conn, &wal, &woken, every, truncate_at, &counted))
                    .map_err(StoreError::Spawn)?;
                Some(join)
            }
            _ => None,
        };

        Ok(Self { tx: Some(tx), stats, join: Some(join), checkpointer, caught_up })
    }

    /// Queue records, dropping what does not fit rather than waiting. Never blocks. Returns how
    /// many were dropped, also counted into [`Self::stats`].
    pub fn submit(&self, records: Vec<Record>) -> usize {
        let dropped =
            records.into_iter().map(|record| self.offer(record)).filter(|&ok| !ok).count();
        self.count_dropped(dropped as u64);
        dropped
    }

    /// Queue one record if it fits, without counting a refusal as a drop. Never blocks. For a
    /// caller that retries, and counts the record lost only once it gives up
    /// ([`Self::count_dropped`]).
    pub fn offer(&self, record: Record) -> bool {
        let Some(tx) = &self.tx else { return false };
        // Counted in before the send, so the writer's count out never runs ahead and wraps. A
        // record that does not fit is counted back out.
        let ahead = self.stats.queued.fetch_add(1, Ordering::Relaxed);
        if tx.try_send(record).is_ok() {
            self.stats.queue_peak.fetch_max(ahead + 1, Ordering::Relaxed);
            true
        } else {
            self.stats.queued.fetch_sub(1, Ordering::Relaxed);
            false
        }
    }

    /// Count records the caller gave up on into [`Self::stats`].
    pub fn count_dropped(&self, count: u64) {
        if count > 0 {
            self.stats.dropped.fetch_add(count, Ordering::Relaxed);
        }
    }

    /// Rows written and rows lost so far, and what stopped a batch that failed.
    #[must_use]
    pub fn stats(&self) -> StoreStats {
        self.stats.read()
    }

    /// The deepest queue and slowest batch since the last call, both then reset. Peaks, because a
    /// sample every few seconds would rarely land on the moment a slow commit backed the queue up.
    #[must_use]
    pub fn take_peaks(&self) -> StorePeaks {
        StorePeaks {
            queue: self.stats.queue_peak.swap(0, Ordering::Relaxed),
            commit_us: self.stats.commit_peak_us.swap(0, Ordering::Relaxed),
        }
    }

    /// Background checkpoints that have caught up so far, each letting the next commit rewind the
    /// WAL. Counted live because [`StoreReport::checkpoints`] arrives only at close. 0 under
    /// [`Checkpoint::Inline`].
    #[must_use]
    pub fn checkpoints_caught_up(&self) -> u64 {
        self.caught_up.load(Ordering::Relaxed)
    }

    /// Flush the queue, record the capture's end and stop the writer. Explicit, not `Drop`, so a
    /// failed last transaction is reported. Returns what the writer did, for the benchmark.
    pub fn close(self) -> StoreReport {
        self.close_for(None)
    }

    /// [`Self::close`], recording why the capture ended itself when it did.
    pub fn close_for(mut self, reason: Option<StopReason>) -> StoreReport {
        if let Some(reason) = reason {
            // `self` is consumed, so nothing has set it before.
            let _ = self.stats.ended_by.set(reason.into());
        }
        self.shutdown()
    }

    /// A store with no writer, whose queue only the test drains: a full queue on demand.
    #[cfg(test)]
    pub(crate) fn detached(queue_depth: usize) -> (Self, Receiver<Record>) {
        let (tx, rx) = sync_channel(queue_depth);
        let store = Self {
            tx: Some(tx),
            stats: Arc::new(Stats::default()),
            join: None,
            checkpointer: None,
            caught_up: Arc::new(AtomicU64::new(0)),
        };
        (store, rx)
    }

    fn shutdown(&mut self) -> StoreReport {
        drop(self.tx.take());
        let mut report = match self.join.take().map(JoinHandle::join) {
            Some(Ok(report)) => report,
            Some(Err(_)) => {
                tracing::error!("the store writer thread panicked; the last batch may be lost");
                StoreReport::default()
            }
            None => StoreReport::default(),
        };
        // After the writer, whose end stops it, so the last batch gets a checkpoint.
        if let Some(join) = self.checkpointer.take() {
            match join.join() {
                Ok(checkpoints) => report.checkpoints = checkpoints,
                Err(_) => tracing::error!("the store checkpoint thread panicked"),
            }
        }
        let StoreStats { written, dropped, failed, failure } = self.stats.read();
        StoreReport { written, dropped, failed, failure, ..report }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Open a second connection for reading, as export does. WAL makes this safe mid-capture: exporting
/// an hour of data cannot stall ingest.
///
/// # Errors
/// [`StoreError`] if the file cannot be opened, carries another schema version, or is not a capture.
pub fn open_readonly(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    check_version(&conn)?;
    Ok(conn)
}

/// Open a second connection that may write, as recording an upload does. Never creates the file.
/// WAL and the busy timeout let it write beside a running capture. SQLite silently opens an
/// unwritable file read-only, so that is checked here.
///
/// # Errors
/// [`StoreError`] if the file cannot be opened or written, carries another schema version, or is
/// not a capture.
pub fn open_readwrite(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI,
    )?;
    if conn.is_readonly(rusqlite::MAIN_DB)? {
        return Err(StoreError::ReadOnly(path.to_owned()));
    }
    conn.busy_timeout(Duration::from_secs(5))?;
    check_version(&conn)?;
    Ok(conn)
}

/// Copy the WAL beside the database at `path` into the file and truncate it, so the one file holds
/// every row. A capture a killed process left keeps its last rows in its `-wal`, and a file shared
/// alone would lose them. Never creates the file.
///
/// It opens as [`open_readwrite`] does but checks no schema version: a share carries a capture
/// whole, whichever build wrote it, and the checkpoint reads no table.
///
/// The file's header is read first, read-only. A read-write connection to a file SQLite cannot
/// read as a database deletes the `-wal` beside it as it closes, and a caller that cannot fold the
/// WAL in still has the `-wal` to keep.
///
/// # Errors
/// [`StoreError::Sqlite`] when the file cannot be opened or is not SQLite,
/// [`StoreError::ReadOnly`] when it cannot be written, and [`StoreError::Unfolded`] when the pass
/// was busy or left frames uncopied.
pub fn fold_wal(path: &Path) -> Result<(), StoreError> {
    let probe = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    probe.query_row("PRAGMA schema_version", [], |_| Ok(()))?;
    drop(probe);
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI,
    )?;
    if conn.is_readonly(rusqlite::MAIN_DB)? {
        return Err(StoreError::ReadOnly(path.to_owned()));
    }
    conn.busy_timeout(Duration::from_secs(5))?;
    let CheckpointPass { busy, frames, copied, .. } = checkpoint(&conn, "TRUNCATE")?;
    if busy || copied < frames {
        return Err(StoreError::Unfolded { busy, frames, copied });
    }
    Ok(())
}

/// A site a capture is uploaded to. Each keeps its own cutoff, so an upload to one never reads as
/// sent to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadSite {
    /// wdgwars.pl.
    Wdgwars,
    /// wigle.net.
    Wigle,
}

impl UploadSite {
    /// The text the capture stores in `upload.site`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Wdgwars => "wdgwars",
            Self::Wigle => "wigle",
        }
    }
}

/// An upload a site queued, as [`last_upload`] reads it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadRecord {
    /// The site's name for the upload: WDGWars' job number, or WiGLE's transaction id.
    pub job: String,
    /// When the site queued it, in unix milliseconds.
    pub uploaded_at_ms: i64,
    /// Rows the upload sent.
    pub rows: u64,
}

/// Record an upload `site` queued as `job`, covering observations through id `through_id`.
/// Returns the row's id, for [`mark_upload_queued`].
///
/// # Errors
/// If the insert fails.
pub fn record_upload(
    conn: &Connection,
    site: UploadSite,
    through_id: i64,
    uploaded_at_ms: i64,
    job: &str,
    rows: u64,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO upload (site, through_id, uploaded_at, job, rows) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![site.name(), through_id, uploaded_at_ms, job, rows as i64],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Record upload `id`'s result as `queued`: the site has taken the file.
///
/// # Errors
/// If the update fails.
pub fn mark_upload_queued(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE upload SET result = 'queued' WHERE id = ?1", [id])?;
    Ok(())
}

/// Whether this capture holds test data: made with `--sim` or `--lat`/`--lon`.
///
/// # Errors
/// If the query fails.
pub fn is_simulated(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT simulated FROM capture WHERE id = 1", [], |row| row.get(0))
}

/// The newest upload to `site` that is not marked `failed`, if any.
///
/// This build writes no `failed`, but a capture of this [`SCHEMA_VERSION`] can hold one, for an
/// upload whose import the site reported failed. The site has none of its rows, so it is no cutoff.
///
/// # Errors
/// If the query fails.
pub fn last_upload(conn: &Connection, site: UploadSite) -> rusqlite::Result<Option<UploadRecord>> {
    conn.query_row(
        "SELECT job, uploaded_at, rows FROM upload WHERE site = ?1 AND result IS NOT 'failed' \
         ORDER BY id DESC LIMIT 1",
        [site.name()],
        |row| {
            Ok(UploadRecord {
                job: row.get(0)?,
                uploaded_at_ms: row.get(1)?,
                rows: row.get::<_, i64>(2)? as u64,
            })
        },
    )
    .optional()
}

/// Refuse a database stamped with any marker but this build's. With no migration before 1.0, a
/// lower marker is as foreign as a higher one. A file reading 0 has not had [`Store::create`]
/// commit its schema yet.
///
/// A file with this build's marker must also have a `capture` table, or it is not a capture. The
/// marker commits in the same transaction as the tables, so a running capture never fails this.
fn check_version(conn: &Connection) -> Result<(), StoreError> {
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

/// The background checkpointer's loop, woken by commits until the writer is gone. It always makes
/// one last pass, so a stopped store leaves no WAL for the next open to replay.
fn checkpointer(
    conn: &Connection,
    wal: &Path,
    woken: &Receiver<()>,
    every: Duration,
    truncate_at: u64,
    caught_up_count: &AtomicU64,
) -> CheckpointReport {
    let mut report = CheckpointReport::default();
    let mut last_pass: Option<Instant> = None;
    // Too soon after the last pass, but still owed one, or the last commit before the fleet goes
    // quiet sits uncopied and unsynced, since the writer's own checkpoint is off.
    let mut owed = false;
    loop {
        let stopping = if owed {
            // A commit may wake it early again. The wait resumes for what is left.
            let left =
                last_pass.map_or(Duration::ZERO, |last| every.saturating_sub(last.elapsed()));
            matches!(woken.recv_timeout(left), Err(RecvTimeoutError::Disconnected))
        } else {
            woken.recv().is_err()
        };
        // Put off: a pass straight after the last would copy almost nothing and sync again for it.
        if !stopping && last_pass.is_some_and(|last| last.elapsed() < every) {
            owed = true;
            continue;
        }
        owed = false;
        last_pass = Some(Instant::now());
        let caught_up = match checkpoint(conn, "PASSIVE") {
            Ok(pass) => {
                let caught_up = !pass.busy && pass.copied >= pass.frames;
                report.passes.push(pass);
                caught_up
            }
            Err(e) => {
                tracing::warn!("a background checkpoint failed: {e}");
                false
            }
        };
        if caught_up {
            caught_up_count.fetch_add(1, Ordering::Relaxed);
        }
        // Only once a pass caught up, so the truncation holds the writer's lock only to rewind.
        if caught_up && std::fs::metadata(wal).is_ok_and(|m| m.len() > truncate_at) {
            match checkpoint(conn, "TRUNCATE") {
                Ok(pass) => report.truncations.push(pass),
                Err(e) => tracing::warn!("truncating the WAL failed: {e}"),
            }
        }
        if stopping {
            return report;
        }
    }
}

/// Run one checkpoint in `mode` and say what it did.
fn checkpoint(conn: &Connection, mode: &str) -> Result<CheckpointPass, rusqlite::Error> {
    let started = Instant::now();
    let (busy, frames, copied) =
        conn.query_row(&format!("PRAGMA wal_checkpoint({mode})"), [], |r| {
            Ok((r.get::<_, i64>(0)? != 0, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
        })?;
    let finished_at = Instant::now();
    Ok(CheckpointPass { finished_at, took: finished_at - started, frames, copied, busy })
}

/// SQLite's WAL for a database: the name with `-wal` on the end, not an extension.
fn wal_path(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}

fn prepare(conn: &Connection, config: &StoreConfig) -> Result<(), rusqlite::Error> {
    // First, because a new file's page size is fixed when its header is written, and
    // switching it to WAL writes the header.
    if let Some(bytes) = config.page_size {
        conn.pragma_update(None, "page_size", bytes)?;
    }
    // WAL so the export's reader and the ingest writer never wait on each other;
    // NORMAL because losing a capture's tail to a power cut beats fsyncing every
    // commit; a busy timeout so a concurrent export backs off instead of erroring.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    if let Some(kib) = config.cache_kib {
        // Negative means KiB, not pages, whatever the page size.
        conn.pragma_update(None, "cache_size", -i64::from(kib))?;
    }
    if let Some(pages) = config.max_pages {
        conn.pragma_update(None, "max_page_count", pages)?;
    }
    if matches!(config.checkpoint, Checkpoint::Background { .. }) {
        // The checkpointer's job now; a commit that ran one would wait for the card.
        conn.pragma_update(None, "wal_autocheckpoint", 0)?;
    } else if let Some(pages) = config.wal_autocheckpoint_pages {
        conn.pragma_update(None, "wal_autocheckpoint", pages)?;
    }
    Ok(())
}

/// The pool's name as stored, which is not its name on screen: `ChannelPool`'s `Display` says "US",
/// and a settings row says `pool=us`. `none` before the bridge has reported one.
const fn pool_name(pool: Option<ChannelPool>) -> &'static str {
    match pool {
        Some(ChannelPool::Us) => "us",
        Some(ChannelPool::Eu) => "eu",
        Some(ChannelPool::All) => "all",
        None => "none",
    }
}

/// The planner's name as a settings row stores it, `none` before the bridge has reported one.
const fn planner_name(planner: Option<PlanSettings>) -> &'static str {
    match planner {
        Some(PlanSettings { planner: Planner::Even, .. }) => "even",
        Some(PlanSettings { planner: Planner::Weighted, .. }) => "weighted",
        None => "none",
    }
}

/// The sparse node count as a settings row stores it, `auto` or `1` to `4`, and `none` before the
/// bridge has reported one.
const fn sparse_nodes_name(planner: Option<PlanSettings>) -> &'static str {
    match planner {
        Some(settings) => match settings.sparse_nodes.byte() {
            0 => "auto",
            1 => "1",
            2 => "2",
            3 => "3",
            // `SparseNodes` holds nothing over its `MAX`, 4.
            _ => "4",
        },
        None => "none",
    }
}

/// The scan mode's name as a settings row stores it, `none` before the bridge has reported one.
const fn mode_name(mode: Option<ScanMode>) -> &'static str {
    match mode {
        Some(ScanMode::Stopped) => "stopped",
        Some(ScanMode::Wifi) => "wifi",
        Some(ScanMode::WifiBluetooth) => "wifi+bluetooth",
        None => "none",
    }
}

/// Versioned key/value text, with no arbitrary strings needing escaping. Sequence lives in the
/// key so equal or reversed timestamps cannot overwrite a settings change.
fn settings_text(at_ms: i64, settings: CaptureSettings) -> String {
    let mac = |value: Option<wartui_proto::mac::Mac>| {
        value.map_or_else(|| "none".to_owned(), |mac| wartui_proto::mac::full(&mac).to_string())
    };
    format!(
        "version=2;at_ms={at_ms};pool={};mode={};record_raw={};gps={};gps_max_age_ms={};\
         ble_slot={};ble_node={};planner={};sparse_nodes={}",
        pool_name(settings.pool),
        mode_name(settings.mode),
        settings.record_raw,
        settings.gps,
        settings.gps_max_age.as_millis(),
        // The bus name, as the store keeps every slot.
        settings.ble_slot.map_or_else(|| "none".to_owned(), |slot| slot.to_string()),
        mac(settings.ble_node),
        planner_name(settings.planner),
        sparse_nodes_name(settings.planner),
    )
}

/// The `bridge_bluetooth.pair_window` token for `window`, and its seconds left when open.
const fn window_columns(window: PairWindow) -> (&'static str, Option<u16>) {
    match window {
        PairWindow::Closed => ("closed", None),
        PairWindow::Open { secs } => ("open", Some(secs)),
        PairWindow::UntilBonded => ("until-bonded", None),
    }
}

/// The `security` column's text for `security`: what its `Display` writes. Only
/// [`Security::Unknown`] allocates.
fn security_text(security: Security) -> Cow<'static, str> {
    security.token().map_or_else(|| Cow::Owned(security.to_string()), Cow::Borrowed)
}

/// The `kind` column's token for `kind`.
pub(crate) const fn kind_name(kind: RecordKind) -> &'static str {
    match kind {
        RecordKind::Wifi => "wifi",
        RecordKind::Ble => "ble",
    }
}

/// The kind a `kind` column token names, or `None` for a token [`kind_name`] never writes.
pub(crate) fn parse_kind(name: &str) -> Option<RecordKind> {
    match name {
        "wifi" => Some(RecordKind::Wifi),
        "ble" => Some(RecordKind::Ble),
        _ => None,
    }
}

fn writer(
    mut conn: Connection,
    rx: &Receiver<Record>,
    config: &StoreConfig,
    stats: &Stats,
    wake: Option<&SyncSender<()>>,
) -> StoreReport {
    let (batch_rows, batch_interval) = (config.batch_rows, config.batch_interval);
    let mut pending: Vec<Record> = Vec::with_capacity(batch_rows);
    let mut last_flush = Instant::now();
    let mut report = StoreReport::default();
    let mut flush = |conn: &mut Connection, pending: &mut Vec<Record>| {
        let committing = !pending.is_empty();
        flush(conn, pending, stats, config.timings.then_some(&mut report));
        // A full channel already has a wake-up waiting, and that one covers this commit.
        if committing && let Some(wake) = wake {
            let _ = wake.try_send(());
        }
    };

    loop {
        match rx.recv_timeout(batch_interval) {
            Ok(record) => {
                stats.queued.fetch_sub(1, Ordering::Relaxed);
                pending.push(record);
                // Without the row count a burst commits one enormous transaction. Without the
                // elapsed check a trickle below the count sits in memory forever, since the timeout
                // fires only when the queue goes quiet.
                if pending.len() >= batch_rows || last_flush.elapsed() >= batch_interval {
                    flush(&mut conn, &mut pending);
                    last_flush = Instant::now();
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                flush(&mut conn, &mut pending);
                last_flush = Instant::now();
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    flush(&mut conn, &mut pending);
    if let Err(e) = conn.execute(
        "UPDATE capture SET ended_at = ?1 WHERE id = 1",
        params![jiff::Timestamp::now().as_millisecond()],
    ) {
        tracing::warn!("could not close out the capture row: {e}");
    }
    // Apart from the end time, so a write that finds no room does not cost the capture that. One
    // statement for both counts, so neither is there without the other, and then one for the reason,
    // which is owed whether or not a write failed.
    let StoreStats { dropped, failed, .. } = stats.read();
    if failed > 0
        && let Err(e) = conn.execute(
            "INSERT INTO kv (k, v) VALUES (?1, ?2), (?3, ?4)",
            params![ROWS_WRITE_FAILED, failed.to_string(), ROWS_QUEUE_DROPPED, dropped.to_string()],
        )
    {
        tracing::warn!(
            "could not record the {failed} rows lost to failed writes and the {dropped} the full \
             queue dropped: {e}"
        );
    }
    if let Some(ended_by) = stats.ended_by.get()
        && let Err(e) = conn
            .execute("INSERT INTO kv (k, v) VALUES (?1, ?2)", params![ENDED_BY, ended_by.name()])
    {
        tracing::warn!(reason = ended_by.name(), "could not record why the capture ended: {e}");
    }
    report
}

fn flush(
    conn: &mut Connection,
    pending: &mut Vec<Record>,
    stats: &Stats,
    report: Option<&mut StoreReport>,
) {
    if pending.is_empty() {
        return;
    }
    let count = pending.len();
    let started = Instant::now();
    match write_batch(conn, pending) {
        Ok(commit) => {
            let batch_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
            stats.commit_peak_us.fetch_max(batch_us, Ordering::Relaxed);
            if let Some(report) = report {
                report.batches.push(BatchTiming {
                    committed_at: Instant::now(),
                    rows: count,
                    batch: started.elapsed(),
                    commit,
                });
            }
            stats.written.fetch_add(count as u64, Ordering::Relaxed);
        }
        Err(e) => {
            // Retrying forever behind a filling queue would turn a full disk into a wedged capture.
            stats.count_failed(count as u64, failure_of(&e));
            tracing::error!("dropping {count} rows: {e}");
        }
    }
    pending.clear();
}

/// What kind of failure `error` is. A spent quota is [`WriteFailure::Other`]: SQLite reports it as
/// an I/O error, and only a disk with no room left as full.
fn failure_of(error: &rusqlite::Error) -> WriteFailure {
    match error.sqlite_error_code() {
        Some(ErrorCode::DiskFull) => WriteFailure::Full,
        _ => WriteFailure::Other,
    }
}

/// The word the store keeps for a power-cycle's outcome.
const fn power_outcome_name(outcome: PowerOutcome) -> &'static str {
    match outcome {
        PowerOutcome::Done => "done",
        PowerOutcome::Failed => "failed",
        PowerOutcome::NotDriven => "not_driven",
        PowerOutcome::NoCarrier => "no_carrier",
    }
}

/// A count as SQLite's signed integer, saturating: no count here comes near the limit.
fn column(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// Write one batch in one transaction, returning how long the commit alone took.
fn write_batch(conn: &mut Connection, pending: &[Record]) -> Result<Duration, rusqlite::Error> {
    let tx = conn.transaction()?;
    for record in pending {
        match record {
            Record::Node(node) => {
                tx.prepare_cached(
                    "INSERT INTO node (slot, mac, first_seen, last_seen, capabilities)
                       VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(slot, mac) DO UPDATE SET
                       last_seen = excluded.last_seen,
                       capabilities = excluded.capabilities",
                )?
                .execute(params![
                    node.slot.to_string(),
                    &node.mac[..],
                    node.first_seen_ms,
                    node.last_seen_ms,
                    node.capabilities
                ])?;
            }
            Record::CaptureSettings { sequence, at_ms, settings } => {
                tx.prepare_cached("INSERT INTO kv (k, v) VALUES (?1, ?2)")?.execute(params![
                    format!("capture.settings.{sequence:020}"),
                    settings_text(*at_ms, *settings),
                ])?;
            }
            Record::Heartbeat(hb) => {
                tx.prepare_cached(
                    "INSERT INTO heartbeat
                       (node_mac, rx_at, counter, epoch, slot, wifi_refused, ble_refused,
                        reset_cause, vdd_mv, die_temp_c, heap_free, heap_used, heap_high_water,
                        bus_bad_magic, bus_bad_crc, bus_bad_len, bus_gaps, bus_early,
                        bus_arm_failed, bus_inbox_full, bus_out_of_order, bus_repeats,
                        bus_replaced, bus_resent, bus_undelivered, bus_handler_max_us,
                        bus_settle_max_us, live)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                             ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)",
                )?
                .execute(params![
                    &hb.node_mac[..],
                    hb.rx_at_ms,
                    hb.counter,
                    hb.epoch,
                    hb.slot.to_string(),
                    hb.wifi_refused,
                    hb.ble_refused,
                    hb.reset_cause.as_str(),
                    hb.vdd_mv,
                    hb.die_temp_c,
                    hb.heap_free,
                    hb.heap_used,
                    hb.heap_high_water,
                    hb.bus.bad_magic,
                    hb.bus.bad_crc,
                    hb.bus.bad_len,
                    hb.bus.gaps,
                    hb.bus.early,
                    hb.bus.arm_failed,
                    hb.bus.inbox_full,
                    hb.bus.out_of_order,
                    hb.bus.repeats,
                    hb.bus.replaced,
                    hb.bus.resent,
                    hb.bus.undelivered,
                    hb.bus.handler_max_us,
                    hb.bus.settle_max_us,
                    hb.live
                ])?;
            }
            Record::Observation(obs) => {
                tx.prepare_cached(
                    "INSERT INTO observation
                       (rx_at, source, slot, bssid, ssid, security, channel, freq_mhz, rssi,
                        kind, rcoi, mfgr_id, lat, lon, alt, accuracy, pos_source, pos_at,
                        raw_body)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,
                             ?19)",
                )?
                .execute(params![
                    obs.rx_at_ms,
                    obs.origin.source().0,
                    obs.origin.slot().map(|slot| slot.to_string()),
                    &obs.bssid[..],
                    obs.ssid,
                    security_text(obs.security),
                    obs.channel,
                    obs.freq_mhz,
                    obs.rssi,
                    kind_name(obs.kind),
                    obs.rcoi,
                    obs.mfgr_id,
                    obs.fix.lat,
                    obs.fix.lon,
                    obs.fix.alt,
                    obs.fix.accuracy,
                    obs.fix.source.as_str(),
                    obs.fix.at_ms,
                    obs.raw_body,
                ])?;
            }
            Record::Source(source) => {
                // The fleet's is sent at each connect; the row keeps the first per id.
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO source (id, kind, radio, name, capabilities, first_seen)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?
                .execute(params![
                    source.id.0,
                    source.kind.as_str(),
                    source.radio.map(SourceRadio::as_str),
                    source.name,
                    source.capabilities,
                    source.at_ms,
                ])?;
            }
            Record::Bridge(bridge) => {
                // Which dongle produced this capture. Written when the bridge announces itself,
                // always after the capture row exists, and again if it re-announces.
                tx.prepare_cached(
                    "UPDATE capture SET bridge_mac = ?1, bridge_fw = ?2, node_board = ?3
                     WHERE id = 1",
                )?
                .execute(params![
                    &bridge.mac[..],
                    bridge.fw_version.as_str(),
                    bridge.node_board.name()
                ])?;
            }
            Record::Share(share) => {
                tx.prepare_cached(
                    "INSERT INTO assignment (rx_at, slot, epoch, channels, ble)
                     VALUES (?1,?2,?3,?4,?5)",
                )?
                .execute(params![
                    share.rx_at_ms,
                    share.slot.to_string(),
                    share.epoch,
                    i64::try_from(share.channels.bits()).unwrap_or(0),
                    share.ble,
                ])?;
            }
            Record::BridgeStatus(status) => {
                let radio_link = status.radio_link;
                let radio = status.health.radio;
                tx.prepare_cached(
                    "INSERT INTO bridge_status
                       (rx_at, rx_count, dropped_tx, uptime_ms, host_frames,
                        rx_oversize, radio_link_packets, radio_link_crc_fail,
                        radio_link_bad_magic, radio_link_seq_gap, radio_link_uart_errors,
                        radio_link_radio_crc_fail, radio_link_radio_bad_magic,
                        radio_link_radio_seq_gap, radio_link_radio_uart_errors, host_uart_errors,
                        fan_duty, fan_rpm, supply_lost, supply_lost_at_ms, supply_back_at_ms,
                        supply_out, slots_present, p4_die_temp_c, c6_die_temp_c,
                        c6_vdd_mv, c6_heap_used, c6_heap_free, c6_heap_high_water)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,
                             ?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)",
                )?
                .execute(params![
                    status.rx_at_ms,
                    status.rx_count,
                    status.dropped_tx,
                    status.uptime_ms,
                    column(status.host_frames),
                    status.rx_oversize,
                    radio_link.packets,
                    radio_link.crc_fail,
                    radio_link.bad_magic,
                    radio_link.seq_gap,
                    radio_link.uart_errors,
                    radio_link.radio_crc_fail,
                    radio_link.radio_bad_magic,
                    radio_link.radio_seq_gap,
                    radio_link.radio_uart_errors,
                    status.host_uart_errors,
                    status.fan.map(|fan| fan.duty.get()),
                    status.fan.and_then(|fan| fan.rpm),
                    status.supply.map(|supply| supply.lost),
                    status.supply.and_then(|supply| supply.lost_at_ms),
                    status.supply.and_then(|supply| supply.back_at_ms),
                    status.supply.map(|supply| supply.out),
                    status.slots_present,
                    status.health.p4_die_temp.c(),
                    radio.and_then(|radio| radio.die_temp.c()),
                    radio.and_then(|radio| radio.vdd.mv()),
                    radio.map(|radio| radio.heap_used),
                    radio.map(|radio| radio.heap_free),
                    radio.map(|radio| radio.heap_high_water),
                ])?;
                let status_id = tx.last_insert_rowid();
                let mut insert = tx.prepare_cached(
                    "INSERT INTO bridge_queue (status_id, queue, capacity, high_water, dropped)
                     VALUES (?1,?2,?3,?4,?5)",
                )?;
                for q in &status.queues {
                    insert.execute(params![
                        status_id,
                        q.queue.name(),
                        q.capacity,
                        q.high_water,
                        q.dropped
                    ])?;
                }
                let bluetooth = &status.bluetooth;
                let central = bluetooth.central;
                let c = &bluetooth.counters;
                let (window, window_secs) = window_columns(bluetooth.window);
                tx.prepare_cached(
                    "INSERT INTO bridge_bluetooth
                       (status_id, owner, bonds, pair_window, pair_window_secs,
                        central_encrypted, central_bonded, central_mtu, central_phy,
                        central_interval_us, pairings, failed_pairings, unbonded_kicks,
                        last_disconnect, resynced_bytes, dropped_writes, phy, interval_us)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
                )?
                .execute(params![
                    status_id,
                    bluetooth.owner.name(),
                    bluetooth.bonds,
                    window,
                    window_secs,
                    central.map(|central| central.encrypted),
                    central.map(|central| central.bonded),
                    central.map(|central| central.mtu),
                    central.map(|central| central.phy),
                    central.map(|central| central.interval_us),
                    c.pairings,
                    c.failed_pairings,
                    c.unbonded_kicks,
                    c.last_disconnect,
                    c.resynced_bytes,
                    c.dropped_writes,
                    c.phy,
                    c.interval_us,
                ])?;
            }
            Record::HostStatus(host) => {
                tx.prepare_cached(
                    "INSERT INTO host_status
                       (at, frames, duplicate_batches, garbled, undecodable, incompatible,
                        lag_peak_us, store_written, store_dropped, store_queue_peak,
                        store_commit_peak_us, throttled, soc_temp_mc, battery_mv, battery_ma,
                        battery_pct)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
                )?
                .execute(params![
                    host.at_ms,
                    column(host.frames),
                    column(host.duplicate_batches),
                    column(host.garbled),
                    column(host.undecodable),
                    column(host.incompatible),
                    column(host.lag_peak_us),
                    column(host.store_written),
                    column(host.store_dropped),
                    column(host.store_queue_peak),
                    column(host.store_commit_peak_us),
                    host.throttled,
                    host.soc_temp_mc,
                    host.battery_mv,
                    host.battery_ma,
                    host.battery_pct,
                ])?;
            }
            Record::BatchGap(gap) => {
                tx.prepare_cached(
                    "INSERT INTO batch_gap (slot, rx_at, after_seq, seq, lost)
                     VALUES (?1,?2,?3,?4,?5)",
                )?
                .execute(params![
                    gap.slot.to_string(),
                    gap.rx_at_ms,
                    gap.after_seq,
                    gap.seq,
                    gap.lost,
                ])?;
            }
            Record::NodePanic(panic) => {
                tx.prepare_cached(
                    "INSERT INTO node_panic (node_mac, rx_at, slot, reset_cause, message)
                     VALUES (?1,?2,?3,?4,?5)",
                )?
                .execute(params![
                    &panic.node_mac[..],
                    panic.rx_at_ms,
                    panic.slot.to_string(),
                    panic.reset_cause.map(ResetCause::as_str),
                    panic.message,
                ])?;
            }
            Record::Listen(listen) => {
                let mut insert = tx.prepare_cached(
                    "INSERT INTO listen
                       (node_mac, rx_at, slot, channel, dwells, frames, beacons, weakest_rssi,
                        noise_floor_min, noise_floor_max)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                )?;
                let slot = listen.slot.to_string();
                for channel in &listen.channels {
                    insert.execute(params![
                        &listen.node_mac[..],
                        listen.rx_at_ms,
                        slot,
                        channel.channel,
                        channel.dwells,
                        channel.frames,
                        channel.beacons,
                        channel.weakest_rssi,
                        channel.noise_floor_min,
                        channel.noise_floor_max,
                    ])?;
                }
            }
            Record::DeafPair(pair) => {
                tx.prepare_cached(
                    "INSERT INTO deaf_pair
                       (rx_at, slot, node_mac, channel, dwells, frames, weakest_rssi, tier,
                        action)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                )?
                .execute(params![
                    pair.rx_at_ms,
                    pair.slot.to_string(),
                    &pair.node_mac[..],
                    pair.channel,
                    pair.dwells,
                    column(pair.frames),
                    pair.weakest_rssi,
                    pair.tier.as_str(),
                    pair.action.name(),
                ])?;
            }
            Record::PowerCycle(cycle) => {
                tx.prepare_cached(
                    "INSERT INTO power_cycle (rx_at, slot, outcome, reason) VALUES (?1,?2,?3,?4)",
                )?
                .execute(params![
                    cycle.rx_at_ms,
                    cycle.slot.to_string(),
                    power_outcome_name(cycle.outcome),
                    cycle.reason.name(),
                ])?;
            }
            Record::Raw(raw) => {
                tx.prepare_cached(
                    "INSERT INTO raw_frame (rx_at, slot, kind, bytes) VALUES (?1,?2,?3,?4)",
                )?
                .execute(params![
                    raw.rx_at_ms,
                    raw.slot.to_string(),
                    raw.kind,
                    raw.bytes
                ])?;
            }
        }
    }
    let committing = Instant::now();
    tx.commit()?;
    Ok(committing.elapsed())
}

#[cfg(test)]
mod tests {
    use super::Store;
    use crate::record::{BridgeStatusSeen, Record};

    fn status(rx_at_ms: i64) -> Record {
        Record::BridgeStatus(BridgeStatusSeen {
            rx_at_ms,
            rx_count: 0,
            dropped_tx: 0,
            uptime_ms: 0,
            host_frames: 0,
            rx_oversize: 0,
            queues: Default::default(),
            radio_link: Default::default(),
            host_uart_errors: 0,
            fan: None,
            supply: None,
            slots_present: 0,
            bluetooth: Default::default(),
            health: Default::default(),
        })
    }

    #[test]
    fn store_offer_leaves_drops_uncounted_when_queue_is_full() {
        let (store, _rx) = Store::detached(1);
        assert!(store.offer(status(0)));
        assert!(!store.offer(status(1)));
        assert_eq!(store.stats().dropped, 0);
        // `submit` still counts what it could not queue.
        assert_eq!(store.submit(vec![status(2)]), 1);
        assert_eq!(store.stats().dropped, 1);
    }
}
