//! A host source's sightings and states, as the runtime drains them from its feed.
//!
//! `docs/sources.md` § "Through the engine" has the rules, and this is where they hold. A drain is
//! taken in the order its sightings were heard, since a platform hands a scan over in no order. Each
//! sighting then goes through the same steps, so none sees what an earlier one dropped:
//!
//! 1. **Only while the source should scan** ([`FleetEngine::source_scanning`]), so nothing is
//!    recorded after a stop, and a Wi-Fi run records no Bluetooth source.
//! 2. **Refused when older than [`MAX_AGE`](crate::source::MAX_AGE)** at the event's `Now`, so the
//!    wait in the feed counts. One stamped ahead is taken as heard now.
//! 3. **Dropped when its SSID is excluded**, before it counts or is recorded, as a node's is. Only
//!    a Wi-Fi sighting has one: a cell's operator name is never matched.
//! 4. **Placed** where the host was when it was heard (`history.rs`), then **deduplicated** in the
//!    source's own table (`dedup.rs`), which reads whether it was placed. The table runs on the
//!    monotonic clock, by when each was taken.
//! 5. **Counted and recorded**, at the moment it was heard, so a row's time and position are of one
//!    moment.
//!
//! A cell takes the same path, in a Wi-Fi run as in a Wi-Fi and Bluetooth one, and is recorded as a
//! [`Record::Cell`]. Its operator's name is no reason to record it sooner: the name belongs to the
//! network, not to what one frame happened to carry.
//!
//! Each source's `source` row is sent at its first event, state or sighting, so it goes ahead of
//! the source's first row, and again with every host sample, as the fleet's is at each connect: the
//! store may drop a record or lose a batch, and `INSERT OR IGNORE` keeps the first `first_seen`.
//! Every resend carries the time the first was sent.

use std::collections::BTreeMap;

use wartui_proto::bus::{RecordKind, Security};
use wartui_proto::dedup::{DEDUP_RSSI_GAIN_BLE_DB, DEDUP_RSSI_GAIN_WIFI_DB};

use super::dedup::{HOST_DEDUP_GAIN_CELL_DB, HostDedup, Key, Name};
use super::{ActionBatch, EngineConfig, FleetEngine, Now};
use crate::position::Fix;
use crate::record::{
    CellObservation, Observation, Origin, Record, SourceId, SourceRadio, SourceSeen,
};
use crate::source::{Sighting, SourceInfo, SourceState, is_stale};

/// What the engine keeps of one host source.
#[derive(Debug)]
pub(super) struct HostSource {
    pub(super) info: SourceInfo,
    /// When its first event arrived, in Unix milliseconds: its `source` row's `first_seen`. `None`
    /// until then.
    seen_at_ms: Option<i64>,
    /// What it last said it is doing, less an `Off` after the run's end.
    pub(super) state: SourceState,
    /// Sightings recorded.
    pub(super) recorded: u64,
    /// Sightings its table suppressed.
    pub(super) deduplicated: u64,
    /// Wi-Fi sightings of an excluded SSID.
    pub(super) excluded: u64,
    /// Sightings refused as too old when the engine took them.
    pub(super) refused: u64,
    /// The feed's running totals, as the last drain gave them.
    pub(super) feed_dropped: u64,
    pub(super) feed_refused: u64,
    dedup: HostDedup,
}

impl HostSource {
    fn new(info: SourceInfo) -> Self {
        Self {
            info,
            seen_at_ms: None,
            state: SourceState::Off,
            recorded: 0,
            deduplicated: 0,
            excluded: 0,
            refused: 0,
            feed_dropped: 0,
            feed_refused: 0,
            dedup: HostDedup::default(),
        }
    }
}

/// The engine's table of host sources, keyed by id.
pub(super) fn host_sources(infos: &[SourceInfo]) -> BTreeMap<SourceId, HostSource> {
    infos.iter().map(|info| (info.id, HostSource::new(info.clone()))).collect()
}

/// `source`'s row, once its first event has arrived.
fn source_row(source: &HostSource) -> Option<Record> {
    let info = &source.info;
    Some(Record::Source(SourceSeen {
        id: info.id,
        kind: info.kind,
        radio: Some(info.radio),
        name: info.name.clone(),
        capabilities: info.capabilities.clone(),
        at_ms: source.seen_at_ms?,
    }))
}

/// The host source that has the run's Bluetooth: the one [`EngineConfig::bluetooth_source`] names,
/// in a run started with Bluetooth. An id that is no configured Bluetooth source leaves it with the
/// fleet, since the run would otherwise scan none.
pub(super) fn bluetooth_source(config: &EngineConfig) -> Option<SourceId> {
    let id = config.bluetooth_source?;
    let named = config.sources.iter().find(|source| source.id == id);
    if named.is_none_or(|source| source.radio != SourceRadio::Bluetooth) {
        tracing::warn!(
            id = id.0,
            "the source named for the run's Bluetooth is not a configured Bluetooth source"
        );
        return None;
    }
    config.start_bluetooth.then_some(id)
}

impl FleetEngine {
    /// Whether the source `id` should be scanning: the run wants a scan, and for a Bluetooth source,
    /// the run was started with Bluetooth. The runtime sets each feed's flag from this after every
    /// event.
    #[must_use]
    pub fn source_scanning(&self, id: SourceId) -> bool {
        let Some(source) = self.sources.get(&id) else { return false };
        self.wanted.is_some()
            && (source.info.radio != SourceRadio::Bluetooth || self.config.start_bluetooth)
    }

    /// Send a source's row at its first event.
    fn note_source(&mut self, id: SourceId, now: Now, batch: &mut ActionBatch) {
        let Some(source) = self.sources.get_mut(&id).filter(|source| source.seen_at_ms.is_none())
        else {
            return;
        };
        source.seen_at_ms = Some(now.unix_ms);
        let info = &source.info;
        tracing::info!(id = id.0, kind = info.kind.as_str(), name = %info.name, "source joined");
        batch.records.extend(source_row(source));
    }

    /// Send every seen source's row again, as of its first event.
    pub(super) fn resend_source_rows(&self, batch: &mut ActionBatch) {
        batch.records.extend(self.sources.values().filter_map(source_row));
    }

    /// A source's new state, for the view. It changes nothing the fleet scans (`scan.rs`).
    ///
    /// The run's end turns every source off, so an `Off` after it ([`FleetEngine::end`]) says
    /// nothing of how the source fared. The view keeps the state it ended in, so the capture's
    /// stats can still say it was refused.
    pub(super) fn on_source_state(
        &mut self,
        id: SourceId,
        state: SourceState,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        if !self.sources.contains_key(&id) {
            tracing::debug!(id = id.0, "a state from a source this capture does not hold");
            return;
        }
        self.note_source(id, now, batch);
        let turned_off_by_end = self.ending && state == SourceState::Off;
        if let Some(source) = self.sources.get_mut(&id)
            && source.state != state
            && !turned_off_by_end
        {
            tracing::info!(id = id.0, from = ?source.state, to = ?state, "source state");
            source.state = state;
        }
    }

    /// One drain of a source's feed.
    pub(super) fn on_source(
        &mut self,
        id: SourceId,
        mut sightings: Vec<Sighting>,
        (dropped, refused): (u64, u64),
        now: Now,
        batch: &mut ActionBatch,
    ) {
        if !self.sources.contains_key(&id) {
            tracing::debug!(id = id.0, "sightings from a source this capture does not hold");
            return;
        }
        self.note_source(id, now, batch);
        let scanning = self.source_scanning(id);
        let Some(source) = self.sources.get_mut(&id) else { return };
        source.feed_dropped = dropped;
        source.feed_refused = refused;
        if !scanning {
            return;
        }
        // Stable, so those heard at one time keep the order they came in.
        sightings.sort_by_key(Sighting::heard_at_ms);
        let current = self.config.position.resolve_timed(now.unix_ms);
        for sighting in sightings {
            self.on_source_sighting(id, sighting, current, now, batch);
        }
    }

    /// One sighting, through the steps the module's `//!` gives. `current` is the chain's position
    /// now, and when it held on the host's clock.
    fn on_source_sighting(
        &mut self,
        id: SourceId,
        sighting: Sighting,
        current: (Fix, Option<i64>),
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let Some(source) = self.sources.get_mut(&id) else { return };
        if is_stale(&sighting, now.unix_ms) {
            source.refused += 1;
            return;
        }
        if let Sighting::Wifi { ssid, .. } = &sighting
            && self.config.excluded_ssids.contains(ssid)
        {
            source.excluded += 1;
            return;
        }
        let heard_at_ms = sighting.heard_at_ms().min(now.unix_ms);
        let fix = self.history.place(heard_at_ms, current, now, self.config.position.max_age());
        let (key, rssi, gain_db, names) = match &sighting {
            Sighting::Wifi { bssid, ssid, rssi, rcoi, .. } => {
                let mut names = Vec::new();
                if !ssid.is_empty() {
                    names.push(Name::Ssid(ssid.clone()));
                }
                if let Some(rcoi) = rcoi.as_ref().filter(|rcoi| !rcoi.is_empty()) {
                    names.push(Name::Rcoi(rcoi.clone()));
                }
                (Key::Address(*bssid), *rssi, DEDUP_RSSI_GAIN_WIFI_DB, names)
            }
            Sighting::Bluetooth { address, name, rssi, mfgr_id, .. } => {
                let mut names = Vec::new();
                if !name.is_empty() {
                    names.push(Name::Ssid(name.clone()));
                }
                if let Some(id) = mfgr_id {
                    names.push(Name::Mfgr(*id));
                }
                (Key::Address(*address), *rssi, DEDUP_RSSI_GAIN_BLE_DB, names)
            }
            Sighting::Cell { cell, dbm, .. } => {
                (Key::Cell(*cell), *dbm, HOST_DEDUP_GAIN_CELL_DB, Vec::new())
            }
        };
        let placed = fix.is_located();
        if !source.dedup.offer(key, rssi, i16::from(gain_db), &names, placed, now.mono) {
            source.deduplicated += 1;
            return;
        }
        source.recorded += 1;
        let observation = match sighting {
            Sighting::Wifi { bssid, ssid, security, channel, freq_mhz, rssi, rcoi, .. } => {
                Observation {
                    rx_at_ms: heard_at_ms,
                    origin: Origin::Host(id),
                    bssid,
                    ssid,
                    security,
                    channel,
                    freq_mhz: Some(freq_mhz),
                    rssi,
                    kind: RecordKind::Wifi,
                    rcoi,
                    mfgr_id: None,
                    fix,
                    raw_body: None,
                }
            }
            Sighting::Bluetooth { address, name, rssi, mfgr_id, .. } => {
                Observation {
                    rx_at_ms: heard_at_ms,
                    origin: Origin::Host(id),
                    bssid: address,
                    ssid: name,
                    // What a node reports for every advertiser.
                    security: Security::Ble,
                    channel: 0,
                    freq_mhz: None,
                    rssi,
                    kind: RecordKind::Ble,
                    rcoi: None,
                    mfgr_id,
                    fix,
                    raw_body: None,
                }
            }
            Sighting::Cell { cell, arfcn, operator, dbm, .. } => {
                self.count_cell(&cell);
                batch.records.push(Record::Cell(CellObservation {
                    rx_at_ms: heard_at_ms,
                    source: id,
                    cell,
                    arfcn,
                    operator,
                    dbm,
                    fix,
                }));
                return;
            }
        };
        self.count_sighting(observation.kind, &observation.bssid, observation.freq_mhz);
        batch.records.push(Record::Observation(observation));
    }

    /// Empty every source's table, as a stop empties every node's ring.
    pub(super) fn clear_source_tables(&mut self) {
        for source in self.sources.values_mut() {
            source.dedup.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::{Command, EngineConfig, Event};
    use super::*;
    use crate::record::SourceKind;

    #[test]
    fn engine_empties_dedup_tables_when_scan_stops() {
        // A stopped run records nothing again, so only the table itself shows it emptied.
        let info = SourceInfo::new(SourceId(2), SourceKind::Sim, SourceRadio::Wifi, "test", "");
        let config = EngineConfig { sources: vec![info], ..EngineConfig::default() };
        let now = Now { mono: Instant::now(), unix_ms: 1_000_000 };
        let mut engine = FleetEngine::new(config, now);
        // As a started scan leaves it.
        engine.wanted = Some(false);
        let sighting = Sighting::Wifi {
            heard_at_ms: now.unix_ms,
            bssid: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
            ssid: b"six".to_vec(),
            security: Security::Wpa3Psk,
            channel: 5,
            freq_mhz: 5975,
            rssi: -60,
            rcoi: None,
        };
        let event =
            Event::Source { id: SourceId(2), sightings: vec![sighting], dropped: 0, refused: 0 };
        engine.handle(event, now);
        assert_eq!(engine.sources[&SourceId(2)].dedup.len(), 1);

        engine.handle(Event::Command(Command::StopScan), now);

        assert_eq!(engine.sources[&SourceId(2)].dedup.len(), 0);
    }
}
