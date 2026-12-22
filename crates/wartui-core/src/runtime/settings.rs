//! The history of a capture's settings, one `kv` row per applied change.
//!
//! Apart from the loop so its retries and its one drop per lost change are tested against a queue
//! the test fills and empties, with no link and no engine loop.

use crate::engine::Now;
use crate::record::{CaptureSettings, Record};
use crate::store::Store;

/// Applied settings as `capture_settings` rows: applied rather than requested, because no-ops
/// belong to the engine.
///
/// A change takes its sequence number and time when first seen, and a full queue retries that same
/// row on later passes without blocking the engine. A refused retry is not a drop. A change is
/// counted as one store drop only once it is lost: replaced by a different change before it was
/// written, or still unwritten when the run ends. The sequence gap and that one drop expose the
/// missing transition; neither claims adoption.
#[derive(Debug, Default)]
pub(super) struct SettingsLog {
    /// The last settings written.
    written: Option<CaptureSettings>,
    /// A change seen but not yet accepted by the store: its sequence, time and settings.
    pending: Option<(u64, i64, CaptureSettings)>,
    /// The sequence number the next change takes.
    next_sequence: u64,
}

impl SettingsLog {
    /// Offer the current settings once per pass, if they differ from the last written.
    pub(super) fn record(&mut self, store: &Store, settings: CaptureSettings, now: Now) {
        if let Some((_, _, waiting)) = self.pending
            && waiting != settings
        {
            self.pending = None;
            store.count_dropped(1);
        }
        if self.pending.is_none() {
            if self.written == Some(settings) {
                return;
            }
            self.pending = Some((self.next_sequence, now.unix_ms, settings));
            self.next_sequence += 1;
        }
        let Some((sequence, at_ms, settings)) = self.pending else { return };
        if store.offer(Record::CaptureSettings { sequence, at_ms, settings }) {
            self.written = Some(settings);
            self.pending = None;
        }
    }

    /// Count a change still unwritten when the run ends as one drop.
    pub(super) fn finish(self, store: &Store) {
        if self.pending.is_some() {
            store.count_dropped(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::engine::{EngineConfig, Event, FleetEngine};
    use crate::store::{CaptureInfo, StoreConfig, open_readonly};
    use wartui_proto::link::BridgeToHost;
    use wartui_proto::plan::{ChannelPool, PlanSettings, Planner, SparseNodes};

    /// The even planner, which the bridge in these tests reports until a test changes it.
    const EVEN: PlanSettings =
        PlanSettings { planner: Planner::Even, sparse_nodes: SparseNodes::AUTO };

    /// A bridge `Status` reporting `pool`, which is how the engine's pool changes.
    fn pool_status(pool: ChannelPool) -> Event {
        status(pool, None, EVEN)
    }

    /// A bridge `Status` reporting `pool`, the Bluetooth slot `ble` its planner picked and the
    /// `planner` it deals with.
    fn status(
        pool: ChannelPool,
        ble: Option<wartui_proto::bus::Slot>,
        planner: PlanSettings,
    ) -> Event {
        Event::Link(wartui_bridge::LinkEvent::Message(BridgeToHost::Status {
            rx_count: 0,
            dropped_tx: 0,
            uptime_ms: 0,
            rx_oversize: 0,
            queues: wartui_proto::link::QueueStats::new(),
            radio_link: wartui_proto::link::RadioLinkStats::default(),
            host_uart_errors: 0,
            fan: None,
            supply: None,
            pool,
            planner,
            scan: wartui_proto::fleet::ScanMode::Stopped,
            ble,
            present: 0,
            sd: None,
            bluetooth: Default::default(),
            health: Default::default(),
        }))
    }

    #[test]
    fn runtime_records_settings_when_applied_values_change() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("settings.db");
        let clock = Now { mono: Instant::now(), unix_ms: 1000 };
        let mut engine = FleetEngine::new(EngineConfig::default(), clock);
        let store = Store::create(&StoreConfig::new(&path), &CaptureInfo::default(), clock.unix_ms)
            .expect("store");
        let mut log = SettingsLog::default();
        log.record(&store, engine.capture_settings(), clock);
        log.record(&store, engine.capture_settings(), clock);
        assert_eq!(log.next_sequence, 1, "unchanged settings are not per-tick records");

        engine.handle(pool_status(ChannelPool::Us), clock);
        log.record(&store, engine.capture_settings(), clock);
        // The same pool again changes nothing.
        engine.handle(pool_status(ChannelPool::Us), clock);
        log.record(&store, engine.capture_settings(), clock);
        assert_eq!(log.next_sequence, 2);

        let reversed = Now { unix_ms: 999, ..clock };
        engine.handle(pool_status(ChannelPool::Eu), reversed);
        log.record(&store, engine.capture_settings(), reversed);
        let a3 = wartui_proto::bus::Slot::new(0, 2);
        engine.handle(status(ChannelPool::Eu, a3, EVEN), reversed);
        log.record(&store, engine.capture_settings(), reversed);
        // A planner change is a settings change, as a pool change is.
        let weighted = PlanSettings {
            planner: Planner::Weighted,
            sparse_nodes: SparseNodes::fixed(2).unwrap(),
        };
        engine.handle(status(ChannelPool::Eu, a3, weighted), reversed);
        log.record(&store, engine.capture_settings(), reversed);
        assert_eq!(log.next_sequence, 5);
        log.finish(&store);
        assert_eq!(store.close().lost(), 0);
        let conn = open_readonly(&path).expect("read-only");
        let mut stmt = conn
            .prepare("SELECT v FROM kv WHERE k LIKE 'capture.settings.%' ORDER BY k")
            .expect("settings query");
        let values = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .expect("settings")
            .collect::<Result<Vec<_>, _>>()
            .expect("rows");
        assert_eq!(values.len(), 5);
        // No bridge has reported a pool or a planner yet.
        assert!(values[0].contains("pool=none;"));
        assert!(values[0].ends_with(";planner=none;sparse_nodes=none"), "{}", values[0]);
        assert!(values[1].contains("at_ms=1000;pool=us;"));
        assert!(values[1].ends_with(";planner=even;sparse_nodes=auto"), "{}", values[1]);
        assert!(values[2].contains("at_ms=999;pool=eu;"));
        assert!(values[3].contains("ble_slot=A3;"));
        assert!(values[4].ends_with(";planner=weighted;sparse_nodes=2"), "{}", values[4]);
    }

    /// A store whose one-slot queue is full, and the receiver that frees it.
    fn full_store(clock: Now) -> (Store, std::sync::mpsc::Receiver<Record>) {
        let (store, rx) = Store::detached(1);
        assert!(store.offer(Record::CaptureSettings {
            sequence: u64::MAX,
            at_ms: clock.unix_ms,
            settings: settings(clock),
        }));
        (store, rx)
    }

    fn settings(clock: Now) -> CaptureSettings {
        FleetEngine::new(EngineConfig::default(), clock).capture_settings()
    }

    /// Everything the store accepted after the filler, in order.
    fn written(rx: &std::sync::mpsc::Receiver<Record>) -> Vec<(u64, i64, CaptureSettings)> {
        rx.try_iter()
            .filter_map(|record| match record {
                Record::CaptureSettings { sequence, at_ms, settings } if sequence != u64::MAX => {
                    Some((sequence, at_ms, settings))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn runtime_writes_settings_once_without_drops_when_retry_succeeds() {
        let clock = Now { mono: Instant::now(), unix_ms: 1000 };
        let (store, rx) = full_store(clock);
        let applied = settings(clock);
        let mut log = SettingsLog::default();
        for pass in 0..5 {
            log.record(&store, applied, Now { unix_ms: 1000 + pass, ..clock });
        }
        assert_eq!(store.stats().dropped, 0, "a refused retry is not a drop");
        assert_eq!(log.next_sequence, 1, "retries reuse the sequence number");

        let _filler = rx.try_recv().expect("filler");
        log.record(&store, applied, Now { unix_ms: 2000, ..clock });
        log.record(&store, applied, Now { unix_ms: 2001, ..clock });
        log.finish(&store);
        assert_eq!(written(&rx), vec![(0, 1000, applied)], "first sighting's time is kept");
        assert_eq!(store.close().lost(), 0);
    }

    #[test]
    fn runtime_counts_one_drop_and_leaves_gap_when_unwritten_change_is_superseded() {
        let clock = Now { mono: Instant::now(), unix_ms: 1000 };
        let (store, rx) = full_store(clock);
        let first = settings(clock);
        let second = CaptureSettings { record_raw: !first.record_raw, ..first };
        let mut log = SettingsLog::default();
        for _ in 0..3 {
            log.record(&store, first, clock);
        }

        let _filler = rx.try_recv().expect("filler");
        let later = Now { unix_ms: 2000, ..clock };
        log.record(&store, second, later);
        log.record(&store, second, later);
        log.finish(&store);
        assert_eq!(written(&rx), vec![(1, 2000, second)], "sequence 0 is the gap");
        assert_eq!(store.close().dropped, 1);
    }

    #[test]
    fn runtime_counts_one_drop_when_change_is_unwritten_at_finish() {
        let clock = Now { mono: Instant::now(), unix_ms: 1000 };
        let (store, rx) = full_store(clock);
        let mut log = SettingsLog::default();
        for _ in 0..10 {
            log.record(&store, settings(clock), clock);
        }
        log.finish(&store);
        assert!(written(&rx).is_empty());
        assert_eq!(store.close().dropped, 1);
    }
}
