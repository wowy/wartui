//! WiGLE CSV export, in the v1.6 file format.
//!
//! A network's sightings fold into recapture windows, one row each: the strongest positioned
//! sighting, with `FirstSeen` from the window's first sighting, positioned or not. Those can be
//! different sightings, so the fold carries both. A window opens at its first sighting and closes
//! on the first sighting more than [`ExportFilter::recapture_secs`] later. A network watched for
//! three hours yields a row an hour: one row in all would score one capture on a leaderboard that
//! counts re-captures, and that leaderboard skips a re-capture within the hour. `Some(0)` gives one
//! row per network for the whole capture.
//!
//! `None` folds nothing. Every positioned sighting is a row with its own time, signal, name and
//! identifiers, and every unpositioned one is left out and counted. It is for a site that places a
//! network from every observation it is sent, as WiGLE does: there a fold only discards
//! observations. It takes the same path, with a window opened at every sighting.
//!
//! A network is an address and a kind. One address can be both a Wi-Fi network and a BLE
//! advertiser, which WiGLE records as two things (the `Type` column), so each kind has its own
//! windows. A window lends its name and identifiers only to its own row. A sighting stored with
//! any other kind is left out, counted in [`ExportSummary::unknown_kind`] and warned about once.
//! Wi-Fi zero and group addresses cannot name an access point, so export leaves them out without
//! removing the stored evidence. The local-administration bit is not grounds for rejection, and
//! BLE addresses follow no Wi-Fi rule. Channel zero is reported, not filtered: the export does not
//! confuse an advertised channel with the planner's pool of channels to listen on.
//!
//! A cell tower is folded the same way, in a second walk of its own table (`export/cells.rs`): its
//! windows are keyed by its whole identity, and its rows go through the same sort, so the file is
//! in one order whatever the capture holds. An excluded SSID is never matched against the name of a
//! cell's operator.
//!
//! The fold is in Rust, not SQL, because the anchor rule is sequential: where one window ends
//! decides where the next begins, which no window function computes without recursion. It streams
//! sightings in address, kind, then time order, holding one window at a time.
//!
//! The file is ordered by window start, not network, and SQLite does that sort: submitted rows go
//! into a temporary table on the export's connection and come back in order. The store is not
//! written: a temporary table belongs to the connection.
//!
//! SQLite spills that table and its sorter past the page cache to temporary files, so a longer
//! capture costs temporary disk, not memory: about 170 MiB for a full drive of two million
//! sightings, where a `Vec` of its rows took 183 MiB (`docs/store-io-findings.md`). Where the
//! files go depends on the platform:
//!
//! - **Desktop and iOS:** `SQLITE_TMPDIR`, then `TMPDIR`, then `/var/tmp`, which on a Pi booting
//!   from its card is the card. iOS gives every app a `TMPDIR`.
//! - **Android:** libsqlite3-sys compiles the bundled SQLite to keep temporary storage in memory
//!   whatever the pragma says. The phone package builds it with files
//!   (`crates/wartui-ffi/package/build.sh`), and the app names their directory in
//!   `SQLITE_TMPDIR` (`crates/wartui-ffi/src/temp.rs`).
//!
//! Every source competes for a window's row: the fold has no source filter, so the strongest
//! positioned sighting wins whichever source heard it, a node or a receiver on the host, and a
//! network only a host source heard is exported like any other. Two sources never deduplicate each
//! other in the store (`docs/sources.md` § "Deduplication"), so the fold is where their sightings
//! of one network meet.
//!
//! The [`ExportSummary`] counts are exact, because the fold walks networks in order and knows where
//! each begins. Their cost is the slot, source and position-source columns riding through the sort
//! ([`SELECT_SIGHTINGS`]).
//!
//! WiGLE rejects files without two details: a zero-padded timestamp (`2026-05-01 13:34:37`, where
//! the node firmware emits `2026-5-1 13:34:37`), and RFC-4180 quoting of the SSID, which may hold a
//! comma or quote and need not be text. [`record::ssid_text`](crate::record::ssid_text) also strips
//! a cloaked network's NUL padding on the way out and replaces control characters, so no SSID
//! reaches the file padded or carrying one.
//! Coordinates are rounded to seven decimals, and `AltitudeMeters` and `AccuracyMeters` to
//! centimeters, because values derived from NMEA minutes and HDOP, and a phone's altitude, would
//! otherwise print float noise.
//!
//! [`ExportFilter::after`] and [`ExportFilter::through`] narrow the walk to an id range, which is
//! how an export too large for one file splits. Both sighting tables take their ids from one
//! sequence, so a range means the same in each: part `n` covers `(c[n-1], c[n]]`. The fold restarts
//! at each cut, so a network heard on both sides of one within the recapture width gets a row in
//! each part, and WDGWars skips the second when scoring. [`bounds`] reads the range a filter covers
//! in one snapshot, so a capture still being written splits at fixed ends.
//!
//! [`ExportFilter::excluded_ssids`] leaves out every Wi-Fi sighting of an excluded SSID, including
//! what a network sent before it was excluded mid-run. The rows stay in the store, so removing the
//! exclusion brings them back to the next export.
//!
//! `Channel` is the stored channel number within its band, and `Frequency` the stored `freq_mhz`,
//! as WiGLE's v1.6 format defines them ("Integer channel value for the observed signal", "Integer
//! center frequency value in MHz for the observed signal"). So a 6 GHz row carries its own channel
//! number, `37` beside `6135`. A band is read from the frequency, never the channel number, which a
//! 6 GHz channel shares with a 2.4 or 5 GHz one (`docs/sources.md` § "In the store"), so the
//! summary's bands read it too. A NULL frequency is no known band, and a blank `Frequency`.
//!
//! `RCOIs` and `MfgrId` carry a Passpoint access point's roaming consortium identifiers and a BLE
//! advertiser's manufacturer identifier. They are blank when the capture holds none: the store's
//! NULL becomes a blank without claiming the beacon carried nothing. A BLE row's `Frequency` is
//! blank on purpose: WiGLE wants a Bluetooth class-of-device code there, which only an active
//! inquiry produces, and a node never transmits while scanning.

mod cells;

use std::collections::HashSet;
use std::io::Write;

use jiff::Timestamp;
use rusqlite::{Connection, Row, Statement};
use wartui_proto::beacon::{rcoi_text, visible_ssid};
use wartui_proto::bus::{MAX_SLOTS, RecordKind, Slot};
use wartui_proto::mac::{self, Mac};

use crate::cell::CellTech;
use crate::record::{SourceId, SourceKind, SourceRadio, ssid_text};
use crate::store::{kind_name, parse_kind};
use crate::wifi_band::{WifiBand, wifi_band};

/// The pre-header WiGLE reads for provenance, then the column header.
const COLUMNS: &str = "MAC,SSID,AuthMode,FirstSeen,Channel,Frequency,RSSI,\
CurrentLatitude,CurrentLongitude,AltitudeMeters,AccuracyMeters,RCOIs,MfgrId,Type";

/// The default recapture window: exactly one hour.
///
/// WDGWars, the leaderboard this default is cut for, scores a network once per hour per user:
/// "re-scanning the same AP within 1h is silently skipped from scoring; GPS may still be refined".
/// This is that cooldown verbatim. The site is the authority on its rule, and the export's job is
/// to say when the AP was scanned. A re-hearing within the hour stays in the row already submitted,
/// where a stronger reading can still refine its position, as the rule allows. The hour is
/// inclusive like the rule's: only a sighting *past* the width opens the next window. Less would
/// write rows the site skips. More would fold away re-hearings it counts.
pub const DEFAULT_RECAPTURE_SECS: u64 = 3600;

/// Why an export failed.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The query failed.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// The output could not be written.
    #[error("could not write the export: {0}")]
    Io(#[from] std::io::Error),
}

/// What to export.
#[derive(Debug, Clone)]
pub struct ExportFilter {
    /// How long after a window opened a sighting still belongs to it, in seconds. `Some(0)` folds a
    /// network's whole capture into one row. `None` folds nothing: a row per positioned sighting.
    pub recapture_secs: Option<u64>,
    /// Leave out sightings stored at or before this id, networks' and cells' alike.
    pub after: Option<i64>,
    /// Leave out sightings stored after this id.
    pub through: Option<i64>,
    /// Wi-Fi SSIDs left out, matched on the stored bytes exactly like
    /// `EngineConfig::excluded_ssids`. BLE names are never matched. Empty by default.
    pub excluded_ssids: HashSet<Vec<u8>>,
}

impl Default for ExportFilter {
    /// Every sighting, folded into [`DEFAULT_RECAPTURE_SECS`] windows.
    fn default() -> Self {
        Self {
            recapture_secs: Some(DEFAULT_RECAPTURE_SECS),
            after: None,
            through: None,
            excluded_ssids: HashSet::new(),
        }
    }
}

/// What an export did.
///
/// Kind, position, source and time-span totals cover accepted Wi-Fi, BLE and cell sightings,
/// including unpositioned ones. Bands and slots cover the first two: a node hears no cell. Skipped
/// sightings count only in their diagnostic and `last_id`. Channel-zero diagnostics cover all Wi-Fi
/// sightings, including invalid addresses, so diagnostic counts can overlap. Neither diagnostic
/// counts CSV rows or distinct networks. Totaled over a split ([`Self::absorb`]), a network or cell
/// heard in two parts counts in each part's totals.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportSummary {
    /// Rows written, cells' included: one per network per window with a positioned sighting, or one
    /// per positioned sighting when nothing is folded.
    pub rows: u64,
    /// Rows left out because no sighting in their window had a position, or their one sighting when
    /// nothing is folded. Not an error, and not silent: the operator should know how much is
    /// waiting on a GPS.
    pub unpositioned: u64,
    /// Sightings left out because their stored kind is neither Wi-Fi nor BLE, or because a cell's
    /// stored identity is not one this build reads. They count towards nothing else here except
    /// [`Self::last_id`].
    pub unknown_kind: u64,
    /// Those of [`Self::unknown_kind`] that are cells whose stored identity did not read.
    pub unknown_cells: u64,
    /// Wi-Fi sightings left out for a zero, broadcast or multicast address. BLE is not checked.
    pub invalid_address: u64,
    /// Wi-Fi sightings left out because their SSID is excluded. They count only here and in
    /// [`Self::last_id`].
    pub excluded_ssid: u64,
    /// Wi-Fi sightings with channel zero, including those left out for an invalid address.
    /// Otherwise valid sightings remain eligible for export; BLE channel zero does not count.
    pub wifi_channel_zero: u64,
    /// Wi-Fi networks, sightings and rows.
    pub wifi: KindStats,
    /// Bluetooth devices, sightings and rows.
    pub ble: KindStats,
    /// Cell towers, sightings and rows.
    pub cells: KindStats,
    /// Wi-Fi networks per band.
    pub wifi_bands: Bands,
    /// Sightings by which tier of the position chain answered.
    pub positions: Positions,
    /// Sightings per slot, sorted by slot. A sighting whose stored slot does not read as one
    /// counts in every other total and in no slot's.
    pub nodes: Vec<NodeStats>,
    /// Sightings per source, sorted by id. A sighting counts in its source's total whether or not
    /// its slot reads as one, so the fleet's total covers every node's sightings.
    pub sources: Vec<SourceStats>,
    /// The earliest sighting's receive time, in unix milliseconds, or `None` with no sightings.
    pub first_rx: Option<i64>,
    /// The latest sighting's receive time, in unix milliseconds.
    pub last_rx: Option<i64>,
    /// The highest sighting id walked, whether or not it reached a row.
    pub last_id: Option<i64>,
}

impl ExportSummary {
    /// Add `other`, another part of a split export, to this one: counts sum, the time span widens
    /// to cover both, `last_id` is the higher, and each slot's and each source's sightings sum,
    /// kept in slot and id order. A source's kind and radio come from whichever part read its row.
    pub fn absorb(&mut self, other: &ExportSummary) {
        self.rows += other.rows;
        self.unpositioned += other.unpositioned;
        self.unknown_kind += other.unknown_kind;
        self.unknown_cells += other.unknown_cells;
        self.invalid_address += other.invalid_address;
        self.excluded_ssid += other.excluded_ssid;
        self.wifi_channel_zero += other.wifi_channel_zero;
        self.wifi.absorb(other.wifi);
        self.ble.absorb(other.ble);
        self.cells.absorb(other.cells);
        self.wifi_bands.ghz2_4 += other.wifi_bands.ghz2_4;
        self.wifi_bands.ghz5 += other.wifi_bands.ghz5;
        self.wifi_bands.ghz6 += other.wifi_bands.ghz6;
        self.wifi_bands.other += other.wifi_bands.other;
        self.positions.gps += other.positions.gps;
        self.positions.platform += other.positions.platform;
        self.positions.fixed += other.positions.fixed;
        self.positions.none += other.positions.none;
        for node in &other.nodes {
            match self.nodes.binary_search_by_key(&node.slot, |mine| mine.slot) {
                Ok(at) => {
                    self.nodes[at].wifi += node.wifi;
                    self.nodes[at].ble += node.ble;
                }
                Err(at) => self.nodes.insert(at, node.clone()),
            }
        }
        for source in &other.sources {
            match self.sources.binary_search_by_key(&source.id, |mine| mine.id) {
                Ok(at) => {
                    let mine = &mut self.sources[at];
                    mine.wifi += source.wifi;
                    mine.ble += source.ble;
                    mine.cells += source.cells;
                    mine.kind = mine.kind.or(source.kind);
                    mine.radio = mine.radio.or(source.radio);
                }
                Err(at) => self.sources.insert(at, source.clone()),
            }
        }
        self.first_rx = lowest(self.first_rx, other.first_rx);
        self.last_rx = self.last_rx.max(other.last_rx);
        self.last_id = self.last_id.max(other.last_id);
    }

    /// Every accepted sighting, Wi-Fi, BLE and cell, before the fold into rows.
    #[must_use]
    pub fn sightings(&self) -> u64 {
        self.wifi.sightings + self.ble.sightings + self.cells.sightings
    }
}

/// The lower of two optional values, either standing alone when the other is `None`.
fn lowest(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// One record kind's share of an export.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KindStats {
    /// Distinct addresses heard as this kind, or distinct cells. An address heard as both Wi-Fi and
    /// BLE counts once in each.
    pub networks: u64,
    /// Sightings of this kind.
    pub sightings: u64,
    /// Rows of this kind written to the CSV.
    pub rows: u64,
}

impl KindStats {
    fn absorb(&mut self, other: KindStats) {
        self.networks += other.networks;
        self.sightings += other.sightings;
        self.rows += other.rows;
    }
}

/// Wi-Fi networks per band, each counted once in every band it was heard on. A band is read from
/// the stored frequency, since a 6 GHz channel number is also a 2.4 or 5 GHz one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bands {
    /// 2.4 GHz: 2400 to 2500 MHz.
    pub ghz2_4: u64,
    /// 5 GHz: 4900 to 5900 MHz.
    pub ghz5: u64,
    /// 6 GHz: 5925 to 7125 MHz.
    pub ghz6: u64,
    /// No known band: no stored frequency, or one outside the three bands.
    pub other: u64,
}

/// Sightings by position source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Positions {
    /// Positioned by the GPS.
    pub gps: u64,
    /// Positioned by a phone's location services.
    pub platform: u64,
    /// Positioned by the static `--lat`/`--lon`.
    pub fixed: u64,
    /// With no position.
    pub none: u64,
}

/// One slot's sightings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeStats {
    /// The node-bus slot the sightings came from.
    pub slot: Slot,
    /// Wi-Fi sightings it reported.
    pub wifi: u64,
    /// Bluetooth sightings it reported.
    pub ble: u64,
}

/// One source's sightings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStats {
    /// The `source` row the sightings name.
    pub id: SourceId,
    /// Who the source is, or `None` when the capture holds no row for it: `observation.source`
    /// carries no foreign key, so a sighting outlives a lost batch that held its row.
    pub kind: Option<SourceKind>,
    /// What it hears with. `None` for the fleet, whose nodes do both, and for a source with no row.
    pub radio: Option<SourceRadio>,
    /// Wi-Fi sightings it heard.
    pub wifi: u64,
    /// Bluetooth sightings it heard.
    pub ble: u64,
    /// Cell sightings it heard.
    pub cells: u64,
}

/// Write a WiGLE v1.6 CSV.
///
/// # Errors
/// [`ExportError`] if the query or the write fails.
pub fn wigle_csv<W: Write>(
    conn: &Connection,
    filter: &ExportFilter,
    out: &mut W,
    app_version: &str,
) -> Result<ExportSummary, ExportError> {
    // `star=Sol,body=3,subBody=0` is Earth in the pre-header's notation: the third orbit, no
    // satellite.
    writeln!(
        out,
        "WigleWifi-1.6,appRelease={app_version},model=wartui,release={app_version},\
         device=wartui,display=,board=ESP32-C5,brand=wartui,star=Sol,body=3,subBody=0"
    )?;
    writeln!(out, "{COLUMNS}")?;

    // A window too wide for the millisecond clock never closes, as zero's never does.
    let recapture_ms = filter
        .recapture_secs
        .map(|secs| i64::try_from(secs.saturating_mul(1000)).unwrap_or(i64::MAX));

    // Set before the table exists, since changing it discards temporary tables. It makes the
    // table a file, and the memory bound rests on it (the module's `//!`).
    conn.pragma_update(None, "temp_store", "FILE")?;
    // One transaction, so the inserts are one commit and a failed export rolls back the table too.
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(CREATE_EXPORT_ROWS)?;

    let mut tally = Tally::default();
    {
        let mut insert = tx.prepare(INSERT_EXPORT_ROW)?;
        let mut stmt = tx.prepare(SELECT_SIGHTINGS)?;
        let mut rows = stmt.query(rusqlite::params![filter.after, filter.through])?;
        let mut window: Option<Window> = None;

        while let Some(row) = rows.next()? {
            let (slot, source, pos_source, id) = heard_by(row)?;
            let Some(mut candidate) = Candidate::of(row)? else {
                tally.skip(id);
                continue;
            };
            if candidate.kind == RecordKind::Wifi {
                if candidate.channel == 0 {
                    tally.summary.wifi_channel_zero += 1;
                }
                if !names_access_point(&candidate.bssid) {
                    tally.summary.invalid_address += 1;
                    tally.walked(id);
                    continue;
                }
                if filter.excluded_ssids.contains(candidate.ssid.as_deref().unwrap_or_default()) {
                    tally.summary.excluded_ssid += 1;
                    tally.walked(id);
                    continue;
                }
            }
            // The first sighting of the capture, or of the next network.
            let new_network = window
                .as_ref()
                .is_none_or(|w| w.best.bssid != candidate.bssid || w.best.kind != candidate.kind);
            tally.see(&candidate, new_network, slot, source, pos_source, id);
            let opens_window = new_network
                || window
                    .as_ref()
                    .is_some_and(|w| closes(recapture_ms, w.first_seen, candidate.rx_at));
            if opens_window {
                close(&mut window, &mut insert, &mut tally.summary)?;
                window = Some(Window { first_seen: candidate.rx_at, best: candidate });
            } else if let Some(w) = window.as_mut() {
                // Position and signal alone pick the submitted sighting. The identifiers are the
                // window's, so a loser still lends them.
                if candidate.submits_over(&w.best) {
                    candidate.inherit_identifiers(&mut w.best);
                    w.best = candidate;
                } else {
                    w.best.inherit_identifiers(&mut candidate);
                }
            }
        }
        close(&mut window, &mut insert, &mut tally.summary)?;
        cells::fold(&tx, filter, recapture_ms, &mut insert, &mut tally)?;
        if tally.summary.unknown_kind > 0 {
            tracing::warn!(
                sightings = tally.summary.unknown_kind,
                "left out sightings whose kind this build cannot export"
            );
        }

        // By window start, so a re-export after a decoder fix diffs cleanly. The network, then the
        // order the fold submitted them, breaks ties.
        let mut sorted = tx.prepare(SELECT_EXPORT_ROWS)?;
        let mut rows = sorted.query([])?;
        while let Some(row) = rows.next()? {
            if row.get_ref(10)?.as_str().is_ok_and(|kind| CellTech::parse(kind).is_some()) {
                cells::write_row(row, out)?;
                continue;
            }
            // Every other row was written by `close` with `kind_name`, so it parses.
            let Some(best) = Candidate::of(row)? else { continue };
            write_row(&Window { first_seen: row.get(14)?, best }, out)?;
        }
    }
    tx.execute_batch("DROP TABLE temp.export_row")?;
    // In the walk's transaction, so a source row is read from the snapshot its sightings came from.
    let known = sources(&tx)?;
    tx.commit()?;
    Ok(tally.finish(&known))
}

/// Each `source` row's id, kind and radio. A row whose id or kind does not read is left out, and
/// its sightings count under a source with neither.
fn sources(
    conn: &Connection,
) -> rusqlite::Result<Vec<(SourceId, SourceKind, Option<SourceRadio>)>> {
    let mut stmt = conn.prepare("SELECT id, kind, radio FROM source")?;
    let mut rows = stmt.query([])?;
    let mut known = Vec::new();
    while let Some(row) = rows.next()? {
        let id = row.get_ref(0)?.as_i64().ok().and_then(|id| u32::try_from(id).ok());
        let kind = row.get_ref(1)?.as_str().ok().and_then(SourceKind::parse);
        let radio = row.get_ref(2)?.as_str_or_null().ok().flatten().and_then(SourceRadio::parse);
        if let (Some(id), Some(kind)) = (id, kind) {
            known.push((SourceId(id), kind, radio));
        }
    }
    Ok(known)
}

/// Counts what the export walked over, for its [`ExportSummary`].
///
/// Exact, because the fold walks networks (address and kind), then cells, in order and says where
/// each begins. Memory is bounded by the bus and the capture's sources, not its sightings: one
/// count pair per slot, one set of counts per source, of which a capture holds a handful, and band
/// bits reset per network. Nothing allocates per sighting: a source's counts are pushed once, at
/// its first sighting.
#[derive(Default)]
struct Tally {
    summary: ExportSummary,
    /// Which bands this network has been heard on, one bit per [`Bands`] field.
    bands: u8,
    /// Wi-Fi and BLE sightings per slot, indexed by [`Slot::as_u8`].
    slots: [(u64, u64); MAX_SLOTS],
    /// Sightings per source, in the order each was first heard.
    sources: Vec<SourceCount>,
}

/// One source's sightings.
struct SourceCount {
    id: SourceId,
    wifi: u64,
    ble: u64,
    cells: u64,
}

impl Tally {
    /// Count one sighting, the first of its network when `new_network`, heard by `source` from
    /// `slot`, positioned by the `pos_source` code [`SELECT_SIGHTINGS`] gives it, stored as `id`.
    fn see(
        &mut self,
        c: &Candidate,
        new_network: bool,
        slot: Option<Slot>,
        source: Option<SourceId>,
        pos_source: i64,
        id: i64,
    ) {
        let ble = c.kind == RecordKind::Ble;
        let summary = &mut self.summary;
        let stats = if ble { &mut summary.ble } else { &mut summary.wifi };
        stats.sightings += 1;
        if new_network {
            self.bands = 0;
            stats.networks += 1;
        }
        if !ble {
            let (bit, count) = match wifi_band(c.freq_mhz) {
                Some(WifiBand::Ghz2_4) => (1, &mut summary.wifi_bands.ghz2_4),
                Some(WifiBand::Ghz5) => (2, &mut summary.wifi_bands.ghz5),
                Some(WifiBand::Ghz6) => (8, &mut summary.wifi_bands.ghz6),
                None => (4, &mut summary.wifi_bands.other),
            };
            if self.bands & bit == 0 {
                self.bands |= bit;
                *count += 1;
            }
        }
        if let Some(slot) = slot {
            let (wifi, ble_count) = &mut self.slots[usize::from(slot.as_u8())];
            if ble {
                *ble_count += 1;
            } else {
                *wifi += 1;
            }
        }
        if let Some(source) = source {
            let count = self.source(source);
            if ble {
                count.ble += 1;
            } else {
                count.wifi += 1;
            }
        }
        self.place(pos_source, c.rx_at, id);
    }

    /// Count one cell sighting, the first of its cell when `new_cell`, as [`Self::see`] counts a
    /// network's. No node hears a cell, so there is no slot.
    fn see_cell(
        &mut self,
        new_cell: bool,
        source: Option<SourceId>,
        pos_source: i64,
        rx_at: i64,
        id: i64,
    ) {
        let stats = &mut self.summary.cells;
        stats.sightings += 1;
        if new_cell {
            stats.networks += 1;
        }
        if let Some(source) = source {
            self.source(source).cells += 1;
        }
        self.place(pos_source, rx_at, id);
    }

    /// What `source` has heard so far, from none at its first sighting.
    fn source(&mut self, source: SourceId) -> &mut SourceCount {
        let at = self.sources.iter().position(|count| count.id == source).unwrap_or_else(|| {
            self.sources.push(SourceCount { id: source, wifi: 0, ble: 0, cells: 0 });
            self.sources.len() - 1
        });
        &mut self.sources[at]
    }

    /// Count an accepted sighting's position source, time and id, whatever its kind.
    fn place(&mut self, pos_source: i64, rx_at: i64, id: i64) {
        let summary = &mut self.summary;
        match pos_source {
            0 => summary.positions.gps += 1,
            1 => summary.positions.fixed += 1,
            3 => summary.positions.platform += 1,
            _ => summary.positions.none += 1,
        }
        summary.first_rx = Some(summary.first_rx.map_or(rx_at, |t| t.min(rx_at)));
        summary.last_rx = Some(summary.last_rx.map_or(rx_at, |t| t.max(rx_at)));
        self.walked(id);
    }

    /// Count a sighting stored as `id` whose kind did not parse. It still moves
    /// [`ExportSummary::last_id`], which says how far the walk went.
    fn skip(&mut self, id: i64) {
        self.summary.unknown_kind += 1;
        self.walked(id);
    }

    /// Count a cell sighting stored as `id` whose identity did not parse.
    fn skip_cell(&mut self, id: i64) {
        self.summary.unknown_cells += 1;
        self.skip(id);
    }

    /// Move [`ExportSummary::last_id`] up to a sighting stored as `id`, counted or left out.
    fn walked(&mut self, id: i64) {
        self.summary.last_id = self.summary.last_id.max(Some(id));
    }

    /// The summary, with a [`NodeStats`] for each slot that reported, in slot order, and a
    /// [`SourceStats`] for each source heard, in id order, named by its row in `known`.
    fn finish(self, known: &[(SourceId, SourceKind, Option<SourceRadio>)]) -> ExportSummary {
        let mut summary = self.summary;
        summary.nodes = (0..)
            .zip(self.slots)
            .filter(|(_, (wifi, ble))| wifi + ble > 0)
            .filter_map(|(byte, (wifi, ble))| {
                Slot::from_u8(byte).map(|slot| NodeStats { slot, wifi, ble })
            })
            .collect();
        summary.sources = self
            .sources
            .into_iter()
            .map(|SourceCount { id, wifi, ble, cells }| {
                let row = known.iter().find(|(known, ..)| *known == id);
                SourceStats {
                    id,
                    kind: row.map(|(_, kind, _)| *kind),
                    radio: row.and_then(|(.., radio)| *radio),
                    wifi,
                    ble,
                    cells,
                }
            })
            .collect();
        summary.sources.sort_unstable_by_key(|source| source.id);
        summary
    }
}

/// Whether a sighting at `rx_at` falls past the window opened at `first_seen`, so it opens the
/// next. `recapture_ms` of `None` folds nothing: each sighting is a window of its own.
fn closes(recapture_ms: Option<i64>, first_seen: i64, rx_at: i64) -> bool {
    recapture_ms.is_none_or(|width| width > 0 && rx_at - first_seen > width)
}

/// Retire the window in flight, submitting it to the table the rows are sorted in
/// if its best sighting is positioned and counting it if not.
fn close(
    window: &mut Option<Window>,
    insert: &mut Statement<'_>,
    summary: &mut ExportSummary,
) -> rusqlite::Result<()> {
    let Some(Window { first_seen, best }) = window.take() else { return Ok(()) };
    if best.positioned() {
        insert.execute(rusqlite::params![
            best.bssid,
            best.ssid,
            best.security,
            best.channel,
            best.freq_mhz,
            best.rssi,
            best.lat,
            best.lon,
            best.alt,
            best.accuracy,
            kind_name(best.kind),
            best.rcoi,
            best.mfgr_id,
            best.rx_at,
            first_seen,
        ])?;
        summary.rows += 1;
        match best.kind {
            RecordKind::Wifi => summary.wifi.rows += 1,
            RecordKind::Ble => summary.ble.rows += 1,
        }
    } else {
        summary.unpositioned += 1;
    }
    Ok(())
}

/// Every sighting in the filter, in fold order: address, kind, then time, with `id` breaking ties
/// so the submitted sighting is deterministic. Columns 0 to 13 are a [`Candidate`], and the last
/// four feed only the [`Tally`]. The position source arrives as `0` for `gps`, `1` for `static`,
/// `3` for `platform` and `2` otherwise: every column rides through the whole-table sort, and a
/// small integer is the narrowest a sort row carries. That measured a quarter of what the node and
/// source columns cost the export, with the node a six-byte address. The slot column is its
/// two-character text, left unconverted, and the source its row's integer id.
///
/// `?1` and `?2` are [`ExportFilter::after`] and [`ExportFilter::through`], or NULL for none. Every
/// stored id is above 0. No index on purpose: a scan and a sort beat one random lookup per sighting
/// (`docs/store-io-findings.md`).
const SELECT_SIGHTINGS: &str = r"
SELECT bssid, ssid, security, channel, freq_mhz, rssi, lat, lon, alt, accuracy, kind, rcoi,
       mfgr_id, rx_at,
       o.slot,
       CASE pos_source WHEN 'gps' THEN 0 WHEN 'static' THEN 1 WHEN 'platform' THEN 3 ELSE 2 END,
       o.source,
       o.id
FROM observation o
WHERE o.id > COALESCE(?1, 0)
  AND (?2 IS NULL OR o.id <= ?2)
ORDER BY o.bssid, o.kind, o.rx_at, o.id
";

/// [`bounds`]' query: the walk's start, then its end, `?2` else the highest id stored in either
/// table, so a capture whose last rows are cells still sends them. Each maximum is one seek.
const BOUNDS: &str = "SELECT COALESCE(?1, 0),
       COALESCE(?2, MAX(COALESCE((SELECT MAX(id) FROM observation), 0),
                        COALESCE((SELECT MAX(id) FROM cell_observation), 0)))";

/// The id range `filter` covers, `(after, through]`, read in one snapshot. `through` is
/// [`ExportFilter::through`] when given, else the highest id stored now, so a capture still being
/// written adds nothing to the range. An empty capture's range is empty.
///
/// # Errors
/// [`ExportError::Sqlite`] when the query fails.
pub fn bounds(conn: &Connection, filter: &ExportFilter) -> Result<(i64, i64), ExportError> {
    let params = rusqlite::params![filter.after, filter.through];
    Ok(conn.query_row(BOUNDS, params, |row| Ok((row.get(0)?, row.get(1)?)))?)
}

/// Rows waiting for the sort by window start: a submitted sighting in [`SELECT_SIGHTINGS`]'s column
/// order, for [`Candidate::of`] to read back, then its window's start. A cell's row goes in the
/// same columns (`export/cells.rs`), its technology as `kind`. Dropped first in case an earlier
/// export on this connection left one.
const CREATE_EXPORT_ROWS: &str = r"
DROP TABLE IF EXISTS temp.export_row;
CREATE TEMP TABLE export_row (
  bssid BLOB, ssid BLOB, security TEXT, channel INTEGER, freq_mhz INTEGER, rssi INTEGER,
  lat REAL, lon REAL, alt REAL, accuracy REAL, kind TEXT, rcoi BLOB, mfgr_id INTEGER,
  rx_at INTEGER, first_seen INTEGER
);
";

const INSERT_EXPORT_ROW: &str = "INSERT INTO temp.export_row VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, \
?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)";

/// One address's Wi-Fi and BLE windows can open at the same instant, so `kind` breaks that tie.
/// With nothing folded, two nodes can also hear one network in the same millisecond, a row each.
/// `rowid` breaks that one: rows are inserted in fold order, time then `id`, so the order is total.
/// A cell's key is text, which SQLite sorts ahead of an address's bytes, so a cell comes first.
const SELECT_EXPORT_ROWS: &str = r"
SELECT bssid, ssid, security, channel, freq_mhz, rssi, lat, lon, alt, accuracy, kind, rcoi,
       mfgr_id, rx_at, first_seen
FROM temp.export_row
ORDER BY first_seen, bssid, kind, rowid
";

/// Whether a Wi-Fi address can name an access point: a zero or group address cannot. Export and
/// [`crate::trail`] count by this one rule.
pub(crate) fn names_access_point(bssid: &Mac) -> bool {
    *bssid != [0; 6] && bssid[0] & 1 == 0
}

/// The slot that heard a [`SELECT_SIGHTINGS`] row, `None` when its text names none, then its
/// source, `None` when it reads as no id, its position source and its id.
fn heard_by(row: &Row<'_>) -> rusqlite::Result<(Option<Slot>, Option<SourceId>, i64, i64)> {
    let slot = row.get_ref(14)?.as_str().ok().and_then(Slot::parse);
    let source = row.get_ref(16)?.as_i64().ok().and_then(|id| u32::try_from(id).ok()).map(SourceId);
    Ok((slot, source, row.get_ref(15)?.as_i64()?, row.get_ref(17)?.as_i64()?))
}

/// One sighting in flight through the fold, carrying all a submitted row needs, so the winner is
/// written without another query.
struct Candidate {
    bssid: Mac,
    ssid: Option<Vec<u8>>,
    security: String,
    channel: i64,
    freq_mhz: Option<i64>,
    rssi: i64,
    lat: Option<f64>,
    lon: Option<f64>,
    alt: Option<f64>,
    accuracy: Option<f64>,
    kind: RecordKind,
    rcoi: Option<Vec<u8>>,
    mfgr_id: Option<u16>,
    rx_at: i64,
}

impl Candidate {
    /// Read one sighting off a query row, or `None` when its kind does not parse.
    fn of(row: &Row<'_>) -> rusqlite::Result<Option<Self>> {
        let Some(kind) = row.get_ref(10)?.as_str().ok().and_then(parse_kind) else {
            return Ok(None);
        };
        Ok(Some(Self {
            bssid: row.get(0)?,
            ssid: row.get(1)?,
            security: row.get(2)?,
            channel: row.get(3)?,
            freq_mhz: row.get(4)?,
            rssi: row.get(5)?,
            lat: row.get(6)?,
            lon: row.get(7)?,
            alt: row.get(8)?,
            accuracy: row.get(9)?,
            kind,
            rcoi: row.get(11)?,
            mfgr_id: row.get(12)?,
            rx_at: row.get(13)?,
        }))
    }

    /// Take `other`'s name, roaming consortium and manufacturer identifier where this sighting has
    /// none. The fold only pairs sightings of one kind.
    ///
    /// The winner is picked by position and signal, which say nothing about what a frame carried.
    /// A hidden network beacons a blank name, empty or NUL padding, and reveals it only in some
    /// probe responses. A BLE advertiser may carry its name in only some advertisements. A beacon
    /// or probe response may omit the roaming consortium element, and only some advertisements
    /// carry manufacturer data. Without this, a stronger sighting lacking them would blank a column
    /// the store can fill, the loss the node's BLE pending buffer already guards against by merging
    /// in a later report's identifier. A name that is not blank is kept.
    fn inherit_identifiers(&mut self, other: &mut Self) {
        let blank = |ssid: Option<&[u8]>| visible_ssid(ssid.unwrap_or_default()).is_empty();
        if blank(self.ssid.as_deref()) && !blank(other.ssid.as_deref()) {
            self.ssid = other.ssid.take();
        }
        if self.rcoi.is_none() {
            self.rcoi = other.rcoi.take();
        }
        if self.mfgr_id.is_none() {
            self.mfgr_id = other.mfgr_id;
        }
    }

    /// Whether this sighting has coordinates for a WiGLE row.
    const fn positioned(&self) -> bool {
        self.lat.is_some() && self.lon.is_some()
    }

    /// Whether to submit this sighting over `other`: positioned beats unpositioned, then stronger
    /// signal, then earlier. Position first keeps a network's one good weaker sighting from losing
    /// to a stronger unfixed one. The strongest signal is the closest to the transmitter.
    fn submits_over(&self, other: &Self) -> bool {
        self.standing().over(other.standing())
    }

    const fn standing(&self) -> Standing {
        Standing { positioned: self.positioned(), signal: self.rssi, rx_at: self.rx_at }
    }
}

/// What picks the sighting a window submits, a network's or a cell's.
#[derive(Clone, Copy)]
struct Standing {
    positioned: bool,
    signal: i64,
    rx_at: i64,
}

impl Standing {
    /// The rule [`Candidate::submits_over`] words.
    fn over(self, other: Self) -> bool {
        match (self.positioned, other.positioned) {
            (true, false) => true,
            (false, true) => false,
            _ => {
                self.signal > other.signal
                    || (self.signal == other.signal && self.rx_at < other.rx_at)
            }
        }
    }
}

/// The fold's state for one network's window: when it opened, and the sighting it would submit now.
struct Window {
    first_seen: i64,
    best: Candidate,
}

fn write_row<W: Write>(row: &Window, out: &mut W) -> Result<(), ExportError> {
    let best = &row.best;
    let channel = best.channel;
    let rssi = best.rssi;
    let lat = degrees(best.lat.unwrap_or(0.0));
    let lon = degrees(best.lon.unwrap_or(0.0));
    let frequency = frequency_column(best.freq_mhz, best.kind);
    // WiGLE's spellings: the roaming consortium body as hex identifiers, the company identifier as
    // a number. NULL in the store is a blank here.
    let rcois = best.rcoi.as_deref().map_or_else(String::new, |body| rcoi_text(body).to_string());
    let mfgr = best.mfgr_id.map_or_else(String::new, |id| id.to_string());

    writeln!(
        out,
        "{},{},{},{},{channel},{frequency},{rssi},{lat},{lon},{},{},{rcois},{mfgr},{}",
        // Uppercase and colon-separated, as WiGLE and the node firmware's SD logs write it.
        mac::full(&best.bssid),
        quote(&ssid_text(best.ssid.as_deref().unwrap_or_default())),
        quote(&best.security),
        timestamp(row.first_seen),
        meters(best.alt.unwrap_or(0.0)),
        meters(best.accuracy.unwrap_or(0.0)),
        match best.kind {
            RecordKind::Wifi => "WIFI",
            RecordKind::Ble => "BLE",
        },
    )?;
    Ok(())
}

/// The stored center frequency, for WiGLE's `Frequency` column.
///
/// A node's row whose channel is not in the scan table, such as channel 0, stores none and gets a
/// blank rather than a guess, as does every BLE row (see the module docs).
fn frequency_column(freq_mhz: Option<i64>, kind: RecordKind) -> String {
    if kind == RecordKind::Ble {
        return String::new();
    }
    freq_mhz.map_or_else(String::new, |mhz| mhz.to_string())
}

/// A coordinate to seven decimals, for WiGLE's `CurrentLatitude` and `CurrentLongitude` columns.
///
/// NMEA gives degrees and decimal minutes, and dividing the minutes by sixty prints with noise such
/// as `45.02772083333333`. A u-blox receiver gives minutes to five decimals, a step of about
/// 1.7e-7 degrees, so seven decimals (about a centimeter) keeps all of it. Rounded, the value
/// prints in its shortest form.
fn degrees(value: f64) -> f64 {
    (value * 1e7).round() / 1e7
}

/// A length to the centimeter, for WiGLE's `AccuracyMeters` and `AltitudeMeters` columns.
///
/// An accuracy estimated from HDOP is a float product, and prints with noise such as
/// `6.6000000000000005`. Hundredths is the receiver's own resolution: HDOP has two decimals, and
/// the factor of five adds none. A phone's location services give altitude as a double with noise
/// past the centimeter, such as `287.9978943966652`, and hundredths is finer than any receiver's
/// altitude. Rounded, the value prints in its shortest form.
fn meters(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Zero-padded UTC, to the second. Built from a real timestamp, not by reformatting the firmware's
/// `2026-5-1 13:34:37`, which WiGLE rejects. A time past the range of dates is the epoch.
fn timestamp(unix_ms: i64) -> String {
    let at = Timestamp::from_millisecond(unix_ms).unwrap_or_default();
    at.strftime("%Y-%m-%d %H:%M:%S").to_string()
}

/// RFC-4180: quote only when necessary, and double any embedded quote.
fn quote(field: &str) -> String {
    if field.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source's totals.
    fn source(
        id: SourceId,
        kind: Option<SourceKind>,
        radio: Option<SourceRadio>,
        wifi: u64,
        ble: u64,
    ) -> SourceStats {
        SourceStats { id, kind, radio, wifi, ble, cells: 0 }
    }

    #[test]
    fn export_summary_absorb_totals_parts_when_split() {
        let a1 = Slot::new(0, 0).expect("A1");
        let a2 = Slot::new(0, 1).expect("A2");
        let b1 = Slot::new(1, 0).expect("B1");
        let first = ExportSummary {
            rows: 3,
            unpositioned: 1,
            wifi: KindStats { networks: 2, sightings: 10, rows: 3 },
            wifi_bands: Bands { ghz2_4: 2, ghz5: 0, ghz6: 1, other: 0 },
            positions: Positions { gps: 9, none: 1, ..Positions::default() },
            nodes: vec![
                NodeStats { slot: a1, wifi: 4, ble: 0 },
                NodeStats { slot: b1, wifi: 6, ble: 0 },
            ],
            sources: vec![
                source(SourceId::FLEET, Some(SourceKind::Fleet), None, 10, 0),
                source(SourceId(3), None, None, 2, 0),
            ],
            first_rx: Some(2_000),
            last_rx: Some(5_000),
            last_id: Some(10),
            ..ExportSummary::default()
        };
        let second = ExportSummary {
            rows: 2,
            excluded_ssid: 1,
            ble: KindStats { networks: 1, sightings: 4, rows: 2 },
            cells: KindStats { networks: 2, sightings: 3, rows: 2 },
            positions: Positions { platform: 4, ..Positions::default() },
            wifi_bands: Bands { ghz2_4: 0, ghz5: 1, ghz6: 2, other: 1 },
            nodes: vec![
                NodeStats { slot: a2, wifi: 0, ble: 1 },
                NodeStats { slot: b1, wifi: 0, ble: 3 },
            ],
            sources: vec![
                source(SourceId::FLEET, Some(SourceKind::Fleet), None, 0, 4),
                source(SourceId(2), Some(SourceKind::Phone), Some(SourceRadio::Bluetooth), 0, 5),
                // The row the first part's walk did not find.
                source(SourceId(3), Some(SourceKind::Pager), Some(SourceRadio::Wifi), 1, 0),
            ],
            first_rx: Some(1_000),
            last_rx: Some(9_000),
            last_id: Some(20),
            ..ExportSummary::default()
        };

        let mut total = first.clone();
        total.absorb(&second);

        assert_eq!((total.rows, total.unpositioned, total.excluded_ssid), (5, 1, 1));
        assert_eq!(total.sightings(), 17);
        assert_eq!(total.cells, KindStats { networks: 2, sightings: 3, rows: 2 });
        assert_eq!(total.ble, KindStats { networks: 1, sightings: 4, rows: 2 });
        assert_eq!(total.positions, Positions { gps: 9, platform: 4, fixed: 0, none: 1 });
        assert_eq!(total.wifi_bands, Bands { ghz2_4: 2, ghz5: 1, ghz6: 3, other: 1 });
        assert_eq!(
            total.sources,
            [
                source(SourceId::FLEET, Some(SourceKind::Fleet), None, 10, 4),
                source(SourceId(2), Some(SourceKind::Phone), Some(SourceRadio::Bluetooth), 0, 5),
                source(SourceId(3), Some(SourceKind::Pager), Some(SourceRadio::Wifi), 3, 0),
            ]
        );
        assert_eq!(
            total.nodes,
            [
                NodeStats { slot: a1, wifi: 4, ble: 0 },
                NodeStats { slot: a2, wifi: 0, ble: 1 },
                NodeStats { slot: b1, wifi: 6, ble: 3 },
            ]
        );
        assert_eq!(
            (total.first_rx, total.last_rx, total.last_id),
            (Some(1_000), Some(9_000), Some(20))
        );
        // A part with no sightings leaves the span alone.
        let mut alone = first.clone();
        alone.absorb(&ExportSummary::default());
        assert_eq!(alone, first);
    }

    /// A positioned Wi-Fi sighting's window, at `alt` meters.
    fn window_at(alt: f64) -> Window {
        Window {
            first_seen: 0,
            best: Candidate {
                bssid: [0x02, 0x00, 0x5E, 0x10, 0x57, 0x84],
                ssid: None,
                security: "[ESS]".to_owned(),
                channel: 6,
                freq_mhz: Some(2437),
                rssi: -60,
                lat: Some(37.0),
                lon: Some(-122.0),
                alt: Some(alt),
                accuracy: Some(5.0),
                kind: RecordKind::Wifi,
                rcoi: None,
                mfgr_id: None,
                rx_at: 0,
            },
        }
    }

    fn written(row: &Window) -> String {
        let mut out = Vec::new();
        write_row(row, &mut out).expect("a row");
        String::from_utf8(out).expect("UTF-8")
    }

    #[test]
    fn write_row_rounds_altitude_to_centimeters_when_stored_with_noise() {
        // The form a phone's location services give altitude in.
        let row = written(&window_at(287.4578943966652));
        assert!(row.contains(",37,-122,287.46,5,"), "{row}");
        let row = written(&window_at(-12.3456));
        assert!(row.contains(",37,-122,-12.35,5,"), "{row}");
    }

    #[test]
    fn timestamp_zero_pads_fields_when_month_day_or_time_single_digit() {
        // The whole reason this function exists. The node firmware emits
        // `2026-5-1 13:34:37` for this instant, which WiGLE rejects.
        assert_eq!(timestamp(1_777_642_477_000), "2026-05-01 13:34:37");
        assert_eq!(timestamp(0), "1970-01-01 00:00:00");
    }

    #[test]
    fn quote_quotes_only_when_needed() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote("has,comma"), "\"has,comma\"");
        assert_eq!(quote("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(quote(""), "");
    }

    #[test]
    fn mac_full_writes_uppercase_colon_hex_when_formatting_bssid() {
        // The `MAC` column WiGLE reads. A change to `mac::full` must not change it.
        assert_eq!(
            mac::full(&[0x02, 0x00, 0x5E, 0x10, 0x57, 0x84]).to_string(),
            "02:00:5E:10:57:84"
        );
    }

    #[test]
    fn frequency_column_gives_stored_mhz_when_wifi_row_has_frequency() {
        assert_eq!(frequency_column(Some(2412), RecordKind::Wifi), "2412");
        // Channel 14 is the one 2.4 GHz channel that breaks the 5 MHz ladder.
        assert_eq!(frequency_column(Some(2484), RecordKind::Wifi), "2484");
        assert_eq!(frequency_column(Some(5180), RecordKind::Wifi), "5180");
        assert_eq!(frequency_column(Some(5885), RecordKind::Wifi), "5885");
        // 6 GHz channel 37.
        assert_eq!(frequency_column(Some(6135), RecordKind::Wifi), "6135");
    }

    #[test]
    fn frequency_column_is_blank_when_ble_or_frequency_unknown() {
        // A BLE row's frequency column means a "device type" code a passive scan
        // cannot produce, so it is blank whatever the store holds.
        assert_eq!(frequency_column(None, RecordKind::Ble), "");
        assert_eq!(frequency_column(Some(2402), RecordKind::Ble), "");
        // A node's channel outside the scan table stores no frequency, and gets no guess.
        assert_eq!(frequency_column(None, RecordKind::Wifi), "");
    }
}
