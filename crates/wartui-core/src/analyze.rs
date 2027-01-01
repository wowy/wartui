//! What a capture lost on the way in, and how fast it arrived, read back from the tables the
//! store already writes.
//!
//! Heartbeats are counted per slot, in arrival order (`id`, since the store has one writer), not
//! by `rx_at`, which the wall clock can step back. A heartbeat carries no sequence of its own, so
//! a lost one is not counted: the node bus does not resend a heartbeat, and a newer one replaces
//! one the bridge has not yet clocked. A restart is `counter` (u32 sweeps) falling by half its
//! range or more, which assumes fewer than 2^31 sweeps between two rows.
//!
//! Refusals are reported beside the losses, not as one. A full pending buffer turns a sighting away
//! once per dwell or scan, and the address is usually reported on a later one. The count is
//! buffer pressure, not missing sightings.
//!
//! On the bridge side, each `bridge_status` row carries `host_frames`, the frames the host had read
//! when the reply arrived. `host_read` is the frames read between the first reply and the last.
//! `received` less the bridge's drops less `host_read` is the frames lost between the bridge's
//! queue and the host. It is approximate: a status reply is a priority frame and overtakes the
//! frames queued in the bulk ring, which `rx_count` counts and `host_frames` does not yet. So it is
//! off by the ring's backlog at each end: a few frames on a link that keeps up, and up to the
//! whole ring behind a burst. It saturates at 0 when a baseline taken mid-backlog shows the host
//! reading more than the bridge passed on.
//!
//! The figure also counts every frame the bridge received while it did not serve this host: a
//! link that was down, or, over Bluetooth, a USB host holding the bridge. Those frames went to the
//! other host or to nobody, and the link itself lost none of them. A gap in the status replies
//! marks such a stretch.
//!
//! Each status reply also carries the bridge's queues, one `bridge_queue` row each, and its radio
//! link's counters. A queue's `peak` is the largest `high_water` any row
//! carried. That figure is since the bridge booted, so the peak can predate the capture. Its drops
//! and the radio link counters are since-boot counts, rebased like the bridge's own: a restart
//! between two rows is the reply's uptime falling at any row between them. That uptime is the C6's.
//! The link's `packets`, `crc_fail`, `bad_magic`, `seq_gap` and `uart_errors` are the P4's and run on
//! through a C6 restart, so they rebase only when they fall, as `host_uart_errors` does, and the `radio_*` counters follow the
//! uptime. A P4 reboot whose counters regrow past the last row reads as no reboot, which is rare and
//! only undercounts. Queues follow the same split, by [`QueueId::on_p4`].
//!
//! The Bluetooth host link's fault counters, from `bridge_bluetooth`, are the C6's, so they rebase
//! as the `radio_*` counters do. They are reported for a capture over USB too: a Bluetooth host
//! waiting behind USB is still the C6's, and so are its failures. [`LossSummary::link`] is the
//! link the host used, so the report can say which link the figures were lost on.
//!
//! `dropped_tx` sums P4 and C6 queues into one number, so neither rule fits it: a C6 restart lowers
//! it by only part of its total. A capture whose rows carry those queues takes `dropped` from their
//! own deltas ([`QueueId::in_dropped_tx`]). Only rows without queues rebase `dropped_tx` itself.
//!
//! On the host side, [`HostLoss`] breaks down what the host read and did not store, from the
//! `host_status` rows. Their counts run from the engine's start and are read as the last row less
//! the first, which is written as the capture starts. Peaks are per row, so it takes the largest,
//! and counts the rows whose lag peak reached the line that makes a heartbeat too stale to answer.
//! That line is the capture link's (`engine::behind_us`), wider over Bluetooth than over USB.
//!
//! A disk that fills stops `host_status` rows with the rest, so their count of lost rows can end
//! short. [`LossSummary::store`] is the store's own count, written at the close when a write failed:
//! the rows lost to failed writes and those its full queue dropped, which together are every row
//! lost.
//!
//! Every since-boot count is rebased by the engine's `advance_since_boot`, and the first row is a
//! baseline only (per slot and board, for heartbeats): what was dropped before the capture is not
//! the capture's. Analyze infers restarts from `counter`. Live, the engine also reads a heartbeat's
//! epoch falling back to 0, so the two can disagree after a restart the counter misses.
//!
//! Arrival rate is [`peaks`]: the most of the fleet's sightings in any one second and any one
//! minute. It measures the device's link, which a host source's sightings never cross, and theirs
//! are stored at the time they were heard, so a late one among the fleet's would read as the clock
//! stepping back. Windows slide rather than fall on clock boundaries, since a burst astride a
//! second is one burst to the link. They are half-open, `(t - span, t]`, so a steady 1 Hz source reads 1 per second. Time is
//! the host's `rx_at`, so a backlog replayed after a reconnect counts as the burst it was on the
//! link. Rows are walked by `id`, like the heartbeats, and every window restarts where `rx_at`
//! steps back: sorting would merge two real intervals into one and invent a peak.
//!
//! Per-node figures are per slot, since every record a node sends carries its slot and only a
//! heartbeat carries its MAC, and they list slots in order, which on a carrier is `N1` up. A slot
//! means something to the operator only through `capture.node_board`, which [`slot_boards`] reads
//! beside each slot's latest board. A stored slot this build cannot read is left out of the
//! per-slot figures rather than failing the report.
//!
//! A node's rail reading has a per-chip offset, so `supply_drop` applies the engine's rule against
//! the first reading of the slot's board in the capture. That baseline belongs to one chip, so it
//! restarts when the slot's board changes, as does the refusal baseline. The live warning follows
//! the latest reading. This one stays set once tripped, because the report summarizes the whole
//! capture.

use std::collections::{BTreeMap, VecDeque};

use rusqlite::{Connection, OptionalExtension, Row};
use wartui_proto::bus::{NodeBoard, RecordKind, Slot};
use wartui_proto::link::QueueId;
use wartui_proto::mac::Mac;

use crate::engine::{advance_since_boot, behind_us, supply_dropped_from};
use crate::record::{HostLink, SourceId};
use crate::store::{ROWS_QUEUE_DROPPED, ROWS_WRITE_FAILED, capture_link, parse_kind};

/// What a capture lost.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LossSummary {
    /// The link the host reached the bridge over, [`HostLink::None`] for a capture with no device,
    /// or `None` under `--sim`.
    pub link: Option<HostLink>,
    /// The bridge's own counts, or `None` when the capture holds no status reply.
    pub bridge: Option<BridgeLoss>,
    /// One entry per slot that sent a heartbeat or lost a batch, in slot order.
    pub nodes: Vec<NodeLoss>,
    /// The host's own figures, or `None` when the capture holds no `host_status` row.
    pub host: Option<HostLoss>,
    /// What the store counted as lost at the close. `None` when the capture records no failed
    /// write: there was none, the capture was cut off, or the disk was full at the close.
    pub store: Option<StoreLoss>,
}

/// The rows a capture with failed writes lost, as its store counted them at the close.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreLoss {
    /// Rows lost to failed writes.
    pub write_failed: u64,
    /// Rows the full write queue dropped, or `None` when the capture does not say.
    pub queue_dropped: Option<u64>,
}

impl StoreLoss {
    /// Every row the capture records as lost. Short of the truth when `queue_dropped` is `None`.
    #[must_use]
    pub const fn lost(&self) -> u64 {
        match self.queue_dropped {
            Some(dropped) => self.write_failed.saturating_add(dropped),
            None => self.write_failed,
        }
    }
}

/// What the bridge received and dropped during the capture. Exact but for `link_lost`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BridgeLoss {
    /// Records the bridge received from its nodes.
    pub received: u64,
    /// Frames the bridge dropped on their way to the host: its queues' drops when rows carry them,
    /// else `dropped_tx`'s rise. The module documentation says why.
    pub dropped: u64,
    /// Times the bridge's uptime fell, which is a restart.
    pub reboots: u64,
    /// Frames the host read off the link between the first status reply and the last.
    pub host_read: u64,
    /// Frames lost between the bridge's queue and the host: `received` less `dropped` less
    /// `host_read`, saturating at 0. Approximate to the bulk ring's backlog at each end, which a
    /// status reply overtakes, and it includes what the bridge received while it did not serve
    /// this host. The module documentation has both.
    pub link_lost: u64,
    /// Frames the bridge dropped for being longer than any node sends: somebody else's
    /// traffic, and not in `received`.
    pub oversize: u64,
    /// The bridge's queues, in the order it first reported them; empty when it reports none.
    pub queues: Vec<QueueLoss>,
    /// The P4–C6 UART link's counters.
    pub radio_link: RadioLinkLoss,
    /// The P4's host receive polls that saw one or more line errors or overflows, plus that
    /// receive's restarts: host bytes lost or corrupted on the way in.
    pub host_uart_errors: u64,
    /// The C6's Bluetooth host link counters.
    pub bluetooth: BluetoothLoss,
}

impl BridgeLoss {
    /// Adds what one status row's own counters advanced from `before` to `now`. The uptime is the
    /// C6's, so its fall restarts only the counts that restart with the C6.
    fn advance(&mut self, now: &StatusRow, before: &StatusRow) {
        let restarted = now.uptime_ms < before.uptime_ms;
        let c6 = |now, before| advance_since_boot(now, Some(before), restarted);
        self.reboots += u64::from(restarted);
        self.received += c6(now.received, before.received);
        self.dropped += c6(now.dropped_tx, before.dropped_tx);
        self.oversize += c6(now.oversize, before.oversize);
        // The host's count runs from the engine's start, so it survives a bridge restart.
        self.host_read += now.host_frames.saturating_sub(before.host_frames);
        // The P4's count, which runs on through a C6 restart.
        self.host_uart_errors +=
            advance_since_boot(now.host_uart_errors, Some(before.host_uart_errors), false);
        self.radio_link.advance(&now.radio_link, &before.radio_link, restarted);
        self.bluetooth.advance(&now.bluetooth, &before.bluetooth, restarted);
    }
}

/// The C6's Bluetooth host link faults over the capture. Named as
/// [`BleCounters`](wartui_proto::radio_link::BleCounters) names them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BluetoothLoss {
    /// Host stream bytes lost between the P4 and the C6, each costing the frame it was in.
    pub resynced_bytes: u64,
    /// Bytes a central wrote that the C6 dropped.
    pub dropped_writes: u64,
    /// Centrals dropped for holding no bond.
    pub unbonded_kicks: u64,
    /// Pairings that failed.
    pub failed_pairings: u64,
}

impl BluetoothLoss {
    /// A status row's counters. The store writes one `bridge_bluetooth` row with every status row.
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let get = |name: &str| row.get::<_, i64>(name).map(count);
        Ok(Self {
            resynced_bytes: get("resynced_bytes")?,
            dropped_writes: get("dropped_writes")?,
            unbonded_kicks: get("unbonded_kicks")?,
            failed_pairings: get("failed_pairings")?,
        })
    }

    /// Adds what each counter advanced from `before` to `now`, restarting with the C6.
    fn advance(&mut self, now: &Self, before: &Self, restarted: bool) {
        let c6 = |now, before| advance_since_boot(now, Some(before), restarted);
        self.resynced_bytes += c6(now.resynced_bytes, before.resynced_bytes);
        self.dropped_writes += c6(now.dropped_writes, before.dropped_writes);
        self.unbonded_kicks += c6(now.unbonded_kicks, before.unbonded_kicks);
        self.failed_pairings += c6(now.failed_pairings, before.failed_pairings);
    }
}

/// How full one of the bridge's queues got, and what it dropped during the capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueLoss {
    /// Which queue. Every figure is bytes.
    pub queue: QueueId,
    /// Its size, as the last reply gave it.
    pub capacity: u64,
    /// The most it held at once since the bridge booted, which can predate the capture.
    pub peak: u64,
    /// What it evicted or refused during the capture.
    pub dropped: u64,
}

/// The P4–C6 UART link's counters over the capture. Named as
/// [`RadioLinkStats`](wartui_proto::link::RadioLinkStats) names them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RadioLinkLoss {
    /// Verified C6→P4 packets.
    pub packets: u64,
    /// C6→P4 packets whose CRC failed.
    pub crc_fail: u64,
    /// C6→P4 packets with the wrong magic.
    pub bad_magic: u64,
    /// C6→P4 packets whose sequence number skipped.
    pub seq_gap: u64,
    /// Line errors on the P4's UART.
    pub uart_errors: u64,
    /// P4→C6 packets the C6 saw fail their CRC.
    pub radio_crc_fail: u64,
    /// P4→C6 packets the C6 saw with the wrong magic.
    pub radio_bad_magic: u64,
    /// P4→C6 packets the C6 saw skip a sequence number.
    pub radio_seq_gap: u64,
    /// Line errors on the C6's UART.
    pub radio_uart_errors: u64,
}

impl RadioLinkLoss {
    /// A status row's counters.
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let get = |name: &str| row.get::<_, i64>(name).map(count);
        Ok(Self {
            packets: get("radio_link_packets")?,
            crc_fail: get("radio_link_crc_fail")?,
            bad_magic: get("radio_link_bad_magic")?,
            seq_gap: get("radio_link_seq_gap")?,
            uart_errors: get("radio_link_uart_errors")?,
            radio_crc_fail: get("radio_link_radio_crc_fail")?,
            radio_bad_magic: get("radio_link_radio_bad_magic")?,
            radio_seq_gap: get("radio_link_radio_seq_gap")?,
            radio_uart_errors: get("radio_link_radio_uart_errors")?,
        })
    }

    /// Adds what each counter advanced from `before` to `now`. `restarted` is the C6's uptime
    /// falling, which only the `radio_*` counters restart with; see the module documentation.
    fn advance(&mut self, now: &Self, before: &Self, restarted: bool) {
        let p4 = |now, before| advance_since_boot(now, Some(before), false);
        let c6 = |now, before| advance_since_boot(now, Some(before), restarted);
        self.packets += p4(now.packets, before.packets);
        self.crc_fail += p4(now.crc_fail, before.crc_fail);
        self.bad_magic += p4(now.bad_magic, before.bad_magic);
        self.seq_gap += p4(now.seq_gap, before.seq_gap);
        self.uart_errors += p4(now.uart_errors, before.uart_errors);
        self.radio_crc_fail += c6(now.radio_crc_fail, before.radio_crc_fail);
        self.radio_bad_magic += c6(now.radio_bad_magic, before.radio_bad_magic);
        self.radio_seq_gap += c6(now.radio_seq_gap, before.radio_seq_gap);
        self.radio_uart_errors += c6(now.radio_uart_errors, before.radio_uart_errors);
    }
}

/// What the host did with the frames it read, and how it held up, first `host_status` row to last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostLoss {
    /// Sighting batches dropped as node-bus resends.
    pub duplicates: u64,
    /// USB frames that failed their checksum while the link was up.
    pub garbled: u64,
    /// Frames of ours that would not parse.
    pub undecodable: u64,
    /// Frames from a build speaking another wire version or layout.
    pub incompatible: u64,
    /// Rows the store lost, to a full queue or a failed write. Read off the rows that did save, so
    /// what was lost after the last of them is not in it.
    pub store_dropped: u64,
    /// Rows whose lag peak reached the capture link's threshold (`engine::behind_us`): samples in
    /// which the host fell behind the bridge.
    pub lag_behind: u64,
    /// The furthest behind the bridge the host fell, in microseconds.
    pub lag_peak_us: u64,
    /// The slowest batch the store wrote, in microseconds.
    pub commit_peak_us: u64,
    /// The deepest the store's queue got.
    pub queue_peak: u64,
    /// Rows reporting under-voltage now (bit 0), or `None` when no row read the Pi's
    /// throttle word.
    pub under_voltage: Option<u64>,
    /// Rows reporting a capped frequency, throttling or the soft temperature limit now
    /// (bits 1–3), or `None` as for `under_voltage`.
    pub throttled: Option<u64>,
    /// The last throttle word's since-boot bits (16–19), shifted to 0–3 like the "now" bits, so
    /// trouble from before the capture shows too. `None` as for `under_voltage`.
    pub since_boot: Option<u32>,
    /// The highest host temperature, in milli-degrees Celsius, or `None` when no row read one.
    pub temp_max_mc: Option<i32>,
    /// The lowest battery voltage, in millivolts, or `None` when no row read one.
    pub battery_min_mv: Option<i32>,
}

/// What the node in one slot lost during the capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeLoss {
    /// The node-bus slot.
    pub slot: Slot,
    /// Sighting batches lost between the node and the host. Exact, from `batch_gap`.
    pub batches_lost: u64,
    /// Heartbeats the capture holds.
    pub heartbeats: u64,
    /// Access points the node's pending buffer refused. Most are reported on a later dwell.
    pub wifi_refused: u64,
    /// Advertisers the node's pending buffer refused.
    pub ble_refused: u64,
    /// A rail reading fell far enough below the first of its board in the capture to count as a
    /// drop, even if it later recovered.
    pub supply_drop: bool,
}

impl NodeLoss {
    /// A slot with nothing counted yet.
    const fn empty(slot: Slot) -> Self {
        Self {
            slot,
            batches_lost: 0,
            heartbeats: 0,
            wifi_refused: 0,
            ble_refused: 0,
            supply_drop: false,
        }
    }
}

/// How fast sightings arrived.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeakSummary {
    /// Rows walked: every Wi-Fi and BLE sighting the host stored from the fleet, including those an
    /// export leaves out.
    pub sightings: u64,
    /// Across every node and kind.
    pub total: Peak,
    /// Wi-Fi sightings alone.
    pub wifi: Peak,
    /// BLE sightings alone. A kind this build does not know counts in `total` and its slot only.
    pub ble: Peak,
    /// One entry per slot that stored a sighting, in slot order. A sighting whose stored slot this
    /// build cannot read counts in the totals only.
    pub nodes: Vec<NodePeak>,
    /// Times `rx_at` fell between consecutive rows. Every window restarts there, so a peak
    /// around a step is a lower bound.
    pub clock_reversals: u64,
}

/// The most sightings in one sliding window of each span.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Peak {
    /// In any one second: a sighting and one exactly 1,000 ms earlier share no window.
    pub per_second: u64,
    /// In any one minute, likewise half-open.
    pub per_minute: u64,
}

/// One slot's peak arrival rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodePeak {
    /// The node-bus slot.
    pub slot: Slot,
    /// Its sightings' peaks.
    pub peak: Peak,
}

/// What the capture lost. A lost heartbeat is not counted, since a heartbeat carries no sequence to
/// miss it by, and the bridge's `link_lost` is approximate.
pub fn losses(conn: &Connection) -> rusqlite::Result<LossSummary> {
    let link = capture_link(conn)?;
    let bridge = bridge(conn)?;
    let mut nodes: BTreeMap<Slot, NodeLoss> = BTreeMap::new();
    heartbeats(conn, &mut nodes)?;
    batches(conn, &mut nodes)?;
    let nodes = nodes.into_values().collect();
    let (host, store) = (host(conn, link)?, store(conn)?);
    Ok(LossSummary { link, bridge, nodes, host, store })
}

/// The rows the store recorded as lost, when it recorded a failed write.
fn store(conn: &Connection) -> rusqlite::Result<Option<StoreLoss>> {
    let rows = |key: &str| -> rusqlite::Result<Option<u64>> {
        let value: Option<String> =
            conn.query_row("SELECT v FROM kv WHERE k = ?1", [key], |row| row.get(0)).optional()?;
        Ok(value.and_then(|rows| rows.parse().ok()))
    };
    let Some(write_failed) = rows(ROWS_WRITE_FAILED)? else { return Ok(None) };
    Ok(Some(StoreLoss { write_failed, queue_dropped: rows(ROWS_QUEUE_DROPPED)? }))
}

/// What carried the capture's nodes, and the board each slot held last: its `node` row with the
/// highest `rowid`. A row whose slot or address this build cannot read is left out.
pub fn slot_boards(conn: &Connection) -> rusqlite::Result<(NodeBoard, BTreeMap<Slot, Mac>)> {
    let board = node_board(conn)?;
    // SQLite takes a bare column beside `MAX` from the row holding the maximum: the latest board.
    let mut stmt = conn.prepare("SELECT slot, mac, MAX(rowid) FROM node GROUP BY slot")?;
    let mut rows = stmt.query([])?;
    let mut boards = BTreeMap::new();
    while let Some(row) = rows.next()? {
        if let (Some(slot), Some(mac)) = (read_slot(row.get_ref(0)?), read_mac(row.get_ref(1)?)) {
            boards.insert(slot, mac);
        }
    }
    Ok((board, boards))
}

/// The slot a `slot` column names, or `None` for a name this build cannot read.
fn read_slot(column: rusqlite::types::ValueRef<'_>) -> Option<Slot> {
    column.as_str().ok().and_then(Slot::parse)
}

/// The address a `mac` column holds, or `None` for anything but a six-byte blob.
fn read_mac(column: rusqlite::types::ValueRef<'_>) -> Option<Mac> {
    <Mac as rusqlite::types::FromSql>::column_result(column).ok()
}

/// What carried the capture's nodes: no carrier for a capture whose bridge never announced itself
/// or named a board this build does not know.
fn node_board(conn: &Connection) -> rusqlite::Result<NodeBoard> {
    let name: Option<String> = conn
        .query_row("SELECT node_board FROM capture", [], |row| row.get(0))
        .optional()?
        .flatten();
    let known = name.and_then(|name| NodeBoard::ALL.into_iter().find(|b| b.name() == name));
    Ok(known.unwrap_or(NodeBoard::NoCarrier))
}

/// The most sightings that came over the link in any one second and any one minute, from every
/// `observation` row of the fleet's, in total and per slot. This measures the device's link, so it
/// leaves out what a receiver on the host heard, cells included. The module doc says how the windows
/// are counted.
pub fn peaks(conn: &Connection) -> rusqlite::Result<PeakSummary> {
    let mut stmt =
        conn.prepare("SELECT rx_at, slot, kind FROM observation WHERE source = ?1 ORDER BY id")?;
    let mut rows = stmt.query([SourceId::FLEET.0])?;
    let mut summary = PeakSummary::default();
    let (mut total, mut wifi, mut ble) = (Rate::new(), Rate::new(), Rate::new());
    let mut nodes: BTreeMap<Slot, Rate> = BTreeMap::new();
    let mut prev_at: Option<i64> = None;
    while let Some(row) = rows.next()? {
        let at_ms: i64 = row.get(0)?;
        let slot = read_slot(row.get_ref(1)?);
        let kind = parse_kind(row.get_ref(2)?.as_str()?);
        summary.sightings += 1;
        if prev_at.is_some_and(|prev| at_ms < prev) {
            summary.clock_reversals += 1;
            for rate in [&mut total, &mut wifi, &mut ble].into_iter().chain(nodes.values_mut()) {
                rate.clear();
            }
        }
        prev_at = Some(at_ms);
        total.push(at_ms);
        if let Some(slot) = slot {
            nodes.entry(slot).or_insert_with(Rate::new).push(at_ms);
        }
        match kind {
            Some(RecordKind::Wifi) => wifi.push(at_ms),
            Some(RecordKind::Ble) => ble.push(at_ms),
            None => {}
        }
    }
    summary.total = total.peak();
    summary.wifi = wifi.peak();
    summary.ble = ble.peak();
    summary.nodes =
        nodes.into_iter().map(|(slot, rate)| NodePeak { slot, peak: rate.peak() }).collect();
    Ok(summary)
}

/// A one-second and a one-minute window over the same sightings.
struct Rate {
    second: Sliding,
    minute: Sliding,
}

impl Rate {
    fn new() -> Self {
        Self { second: Sliding::new(1_000), minute: Sliding::new(60_000) }
    }

    fn push(&mut self, at_ms: i64) {
        self.second.push(at_ms);
        self.minute.push(at_ms);
    }

    fn clear(&mut self) {
        self.second.clear();
        self.minute.clear();
    }

    fn peak(&self) -> Peak {
        Peak { per_second: self.second.peak, per_minute: self.minute.peak }
    }
}

/// The arrivals within `span_ms` of the latest, and the most it has held.
struct Sliding {
    span_ms: i64,
    buf: VecDeque<i64>,
    peak: u64,
}

impl Sliding {
    fn new(span_ms: i64) -> Self {
        Self { span_ms, buf: VecDeque::new(), peak: 0 }
    }

    fn push(&mut self, at_ms: i64) {
        // Half-open (at - span, at]: a sighting exactly one span earlier has left.
        while self.buf.front().is_some_and(|&t| t <= at_ms - self.span_ms) {
            self.buf.pop_front();
        }
        self.buf.push_back(at_ms);
        self.peak = self.peak.max(self.buf.len() as u64);
    }

    /// Empties the window, keeping its peak.
    fn clear(&mut self) {
        self.buf.clear();
    }
}

/// An integer column as a count. Every count the store writes is unsigned.
fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// One `bridge_status` row's own counters, its queues aside, as [`bridge`] reads them.
struct StatusRow {
    received: u64,
    dropped_tx: u64,
    uptime_ms: u64,
    host_frames: u64,
    oversize: u64,
    host_uart_errors: u64,
    radio_link: RadioLinkLoss,
    bluetooth: BluetoothLoss,
}

impl StatusRow {
    /// Read a row of [`bridge`]'s query.
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let get = |name: &str| row.get::<_, i64>(name).map(count);
        Ok(Self {
            received: get("rx_count")?,
            dropped_tx: get("dropped_tx")?,
            uptime_ms: get("uptime_ms")?,
            host_frames: get("host_frames")?,
            oversize: get("rx_oversize")?,
            host_uart_errors: get("host_uart_errors")?,
            radio_link: RadioLinkLoss::read(row)?,
            bluetooth: BluetoothLoss::read(row)?,
        })
    }
}

/// One queue's figures so far, and where its drop count stood at the last row that named it.
///
/// A status row can leave a queue out, so a C6 restart may fall between two rows that name it. The
/// restarts seen by the earlier one tell, even when the count has regrown past its last value.
struct QueueWalk {
    loss: QueueLoss,
    dropped: u64,
    restarts: u64,
}

impl QueueWalk {
    /// Adds what the queue dropped since the last row that named it. `restarts` is the C6's so far,
    /// which a P4 queue runs on through.
    fn advance(&mut self, dropped: u64, restarts: u64) {
        let restarted = !self.loss.queue.on_p4() && restarts != self.restarts;
        self.loss.dropped += advance_since_boot(dropped, Some(self.dropped), restarted);
        (self.dropped, self.restarts) = (dropped, restarts);
    }
}

fn bridge(conn: &Connection) -> rusqlite::Result<Option<BridgeLoss>> {
    // One row per queue a reply reported, or one with NULL queue columns for a reply with none.
    let mut stmt = conn.prepare(
        "SELECT s.id, s.rx_count, s.dropped_tx, s.uptime_ms, s.host_frames, s.rx_oversize,
                s.radio_link_packets, s.radio_link_crc_fail, s.radio_link_bad_magic,
                s.radio_link_seq_gap, s.radio_link_uart_errors, s.radio_link_radio_crc_fail,
                s.radio_link_radio_bad_magic,
                s.radio_link_radio_seq_gap, s.radio_link_radio_uart_errors, s.host_uart_errors,
                b.resynced_bytes, b.dropped_writes, b.unbonded_kicks, b.failed_pairings,
                q.queue, q.capacity, q.high_water, q.dropped AS queue_dropped
         FROM bridge_status s JOIN bridge_bluetooth b ON b.status_id = s.id
         LEFT JOIN bridge_queue q ON q.status_id = s.id
         ORDER BY s.id, q.rowid",
    )?;
    let mut rows = stmt.query([])?;
    let mut loss = BridgeLoss::default();
    // In the order the bridge first reported them.
    let mut queues: Vec<QueueWalk> = Vec::new();
    // The status row the walk is on: its own counters are read once, on its first joined row.
    let mut status_id: Option<i64> = None;
    let mut prev: Option<StatusRow> = None;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get("id")?;
        if status_id != Some(id) {
            status_id = Some(id);
            let now = StatusRow::read(row)?;
            // The first row is only a baseline.
            if let Some(before) = &prev {
                loss.advance(&now, before);
            }
            prev = Some(now);
        }

        let Some(name) = row.get::<_, Option<String>>("queue")? else { continue };
        // A name this build does not know is skipped, so the rest of the report survives it.
        let Some(queue) = QueueId::from_name(&name) else { continue };
        let (capacity, high_water, dropped) = (
            count(row.get("capacity")?),
            count(row.get("high_water")?),
            count(row.get("queue_dropped")?),
        );
        if let Some(walk) = queues.iter_mut().find(|walk| walk.loss.queue == queue) {
            walk.loss.capacity = capacity;
            walk.loss.peak = walk.loss.peak.max(high_water);
            walk.advance(dropped, loss.reboots);
        } else {
            // The first row to name a queue is only a baseline.
            let first = QueueLoss { queue, capacity, peak: high_water, dropped: 0 };
            queues.push(QueueWalk { loss: first, dropped, restarts: loss.reboots });
        }
    }
    if prev.is_none() {
        return Ok(None);
    }
    loss.queues = queues.into_iter().map(|walk| walk.loss).collect();
    let in_dropped_tx = loss.queues.iter().filter(|q| q.queue.in_dropped_tx());
    if let Some(dropped) = in_dropped_tx.map(|q| q.dropped).reduce(|sum, dropped| sum + dropped) {
        loss.dropped = dropped;
    }
    loss.link_lost = loss.received.saturating_sub(loss.dropped).saturating_sub(loss.host_read);
    Ok(Some(loss))
}

/// One `host_status` row, as [`host`] reads it.
#[derive(Debug, Clone, Copy)]
struct HostRow {
    duplicate_batches: u64,
    garbled: u64,
    undecodable: u64,
    incompatible: u64,
    store_dropped: u64,
    lag_peak_us: u64,
    commit_peak_us: u64,
    queue_peak: u64,
    throttled: Option<u32>,
    soc_temp_mc: Option<i32>,
    battery_mv: Option<i32>,
}

impl HostRow {
    /// Read a row of [`host`]'s query.
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            duplicate_batches: count(row.get(0)?),
            garbled: count(row.get(1)?),
            undecodable: count(row.get(2)?),
            incompatible: count(row.get(3)?),
            store_dropped: count(row.get(4)?),
            lag_peak_us: count(row.get(5)?),
            commit_peak_us: count(row.get(6)?),
            queue_peak: count(row.get(7)?),
            throttled: row.get(8)?,
            soc_temp_mc: row.get(9)?,
            battery_mv: row.get(10)?,
        })
    }
}

fn host(conn: &Connection, link: Option<HostLink>) -> rusqlite::Result<Option<HostLoss>> {
    let behind = behind_us(link);
    let mut stmt = conn.prepare(
        "SELECT duplicate_batches, garbled, undecodable, incompatible, store_dropped, lag_peak_us,
                store_commit_peak_us, store_queue_peak, throttled, soc_temp_mc, battery_mv
         FROM host_status
         ORDER BY id",
    )?;
    let mut rows = stmt.query([])?;
    let mut loss: Option<HostLoss> = None;
    let mut first: Option<HostRow> = None;
    let mut last: Option<HostRow> = None;
    let mut last_throttled: Option<u32> = None;
    while let Some(row) = rows.next()? {
        let row = HostRow::read(row)?;
        first.get_or_insert(row);
        last = Some(row);

        let loss = loss.get_or_insert_default();
        let lag = row.lag_peak_us;
        loss.lag_behind += u64::from(lag >= behind);
        loss.lag_peak_us = loss.lag_peak_us.max(lag);
        loss.commit_peak_us = loss.commit_peak_us.max(row.commit_peak_us);
        loss.queue_peak = loss.queue_peak.max(row.queue_peak);
        if let Some(word) = row.throttled {
            *loss.under_voltage.get_or_insert(0) += u64::from(word & 0x1 != 0);
            *loss.throttled.get_or_insert(0) += u64::from(word & 0xE != 0);
            last_throttled = Some(word);
        }
        if let Some(temp) = row.soc_temp_mc {
            loss.temp_max_mc = Some(loss.temp_max_mc.map_or(temp, |max| max.max(temp)));
        }
        if let Some(mv) = row.battery_mv {
            loss.battery_min_mv = Some(loss.battery_min_mv.map_or(mv, |min| min.min(mv)));
        }
    }
    let (Some(mut loss), Some(first), Some(last)) = (loss, first, last) else { return Ok(None) };
    // The engine's counts run from its start, so what the capture saw is last less first.
    let delta = |count: fn(&HostRow) -> u64| count(&last).saturating_sub(count(&first));
    loss.duplicates = delta(|r| r.duplicate_batches);
    loss.garbled = delta(|r| r.garbled);
    loss.undecodable = delta(|r| r.undecodable);
    loss.incompatible = delta(|r| r.incompatible);
    loss.store_dropped = delta(|r| r.store_dropped);
    loss.since_boot = last_throttled.map(|word| (word >> 16) & 0xF);
    Ok(Some(loss))
}

/// One heartbeat row, as the walk needs it.
struct Beat {
    slot: Slot,
    mac: Mac,
    counter: u32,
    wifi: u64,
    ble: u64,
}

fn heartbeats(conn: &Connection, nodes: &mut BTreeMap<Slot, NodeLoss>) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(
        "SELECT slot, node_mac, counter, wifi_refused, ble_refused, vdd_mv
         FROM heartbeat
         ORDER BY slot, id",
    )?;
    let mut rows = stmt.query([])?;
    let mut prev: Option<Beat> = None;
    let mut vdd_baseline: Option<u16> = None;
    while let Some(row) = rows.next()? {
        let Some(slot) = read_slot(row.get_ref(0)?) else { continue };
        let beat = Beat {
            slot,
            mac: row.get(1)?,
            counter: row.get(2)?,
            wifi: count(row.get(3)?),
            ble: count(row.get(4)?),
        };
        // Rows are grouped by slot, so a new slot, or another board in one, starts new baselines:
        // the rail's offset is the chip's, and the board's first refusal counts are its boot's.
        let same_board = prev.as_ref().filter(|prev| prev.slot == slot && prev.mac == beat.mac);
        if same_board.is_none() {
            vdd_baseline = None;
        }
        let node = nodes.entry(slot).or_insert_with(|| NodeLoss::empty(slot));
        node.heartbeats += 1;
        // A reading this build cannot read is no reading.
        if let Some(mv) = row.get_ref(5)?.as_i64().ok().and_then(|mv| u16::try_from(mv).ok()) {
            let baseline = *vdd_baseline.get_or_insert(mv);
            node.supply_drop |= supply_dropped_from(baseline, mv);
        }
        // A board's first heartbeat is a baseline only, never a reboot.
        if let Some(prev) = same_board {
            let rebooted = beat.counter.wrapping_sub(prev.counter) >= 0x8000_0000;
            node.wifi_refused += advance_since_boot(beat.wifi, Some(prev.wifi), rebooted);
            node.ble_refused += advance_since_boot(beat.ble, Some(prev.ble), rebooted);
        }
        prev = Some(beat);
    }
    Ok(())
}

fn batches(conn: &Connection, nodes: &mut BTreeMap<Slot, NodeLoss>) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare("SELECT slot, SUM(lost) FROM batch_gap GROUP BY slot")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let Some(slot) = read_slot(row.get_ref(0)?) else { continue };
        let lost = count(row.get(1)?);
        nodes.entry(slot).or_insert_with(|| NodeLoss::empty(slot)).batches_lost += lost;
    }
    Ok(())
}
