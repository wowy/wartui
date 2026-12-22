//! A host source's feed and its path through the engine, checked against a clock the test
//! invents (`docs/sources.md`).

use std::sync::Arc;
use std::time::Duration;

use indexmap::IndexSet;
use tokio::sync::{oneshot, watch};
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_core::engine::{
    ActionBatch, Command, EngineConfig, Event, FleetEngine, HostSample, SourceView, StoreStats,
};
use wartui_core::feed::{FixFeed, LocationFix, Pushed as FixPushed};
use wartui_core::position::{DEFAULT_MAX_AGE, PositionChain, PositionSource, Tier};
use wartui_core::record::{
    Observation, Origin, Record, SourceId, SourceKind, SourceRadio, SourceSeen,
};
use wartui_core::runtime::{drive, now};
use wartui_core::source::sim::SimSources;
use wartui_core::source::{
    FEED_CAPACITY, Pushed, SILENT_AFTER, Sighting, SightingFeed, SourceInfo, SourceState, channel,
};
use wartui_core::store::{CaptureInfo, Store, StoreConfig, open_readonly};
use wartui_proto::bus::{RecordKind, Security};
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::HostToBridge;
use wartui_proto::mac::Mac;

use crate::engine::{Clock, connected, disconnected, scan_status, scans};

/// The Wi-Fi source every engine below holds.
const WIFI: SourceId = SourceId(2);
/// A second Wi-Fi source, for the tests across sources.
const WIFI_TOO: SourceId = SourceId(3);
/// The Bluetooth source, which may take a Wi-Fi + BT run's Bluetooth.
const BT: SourceId = SourceId(4);

const AP: Mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
const TAG: Mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC1];

fn info(id: SourceId, radio: SourceRadio) -> SourceInfo {
    SourceInfo::new(id, SourceKind::Sim, radio, format!("test {}", id.0), "test")
}

/// The sources every engine below holds.
fn sources() -> Vec<SourceInfo> {
    vec![
        info(WIFI, SourceRadio::Wifi),
        info(WIFI_TOO, SourceRadio::Wifi),
        info(BT, SourceRadio::Bluetooth),
    ]
}

/// An engine driving a capture in the scan type `bluetooth` picks, its scan started.
fn running_with(config: EngineConfig, clock: &Clock) -> FleetEngine {
    let config = EngineConfig { auto_start: true, sources: sources(), ..config };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));
    engine.handle(scan_status(ScanMode::Stopped), clock.at(0));
    engine
}

/// A Wi-Fi capture with its scan started.
fn running(clock: &Clock) -> FleetEngine {
    running_with(EngineConfig::default(), clock)
}

/// A 6 GHz sighting of `bssid` on channel 5, heard at `heard_at_ms`.
fn wifi(bssid: Mac, ssid: &[u8], rssi: i16, heard_at_ms: i64) -> Sighting {
    six_ghz(bssid, ssid, 5, rssi, heard_at_ms)
}

/// A 6 GHz sighting on `channel`.
fn six_ghz(bssid: Mac, ssid: &[u8], channel: u16, rssi: i16, heard_at_ms: i64) -> Sighting {
    Sighting::Wifi {
        heard_at_ms,
        bssid,
        ssid: ssid.to_vec(),
        security: Security::Wpa3Psk,
        channel,
        freq_mhz: 5950 + 5 * channel,
        rssi,
        rcoi: None,
    }
}

/// A sighting of `bssid` on `channel` at `freq_mhz`, heard at `heard_at_ms`.
fn wifi_at_frequency(
    bssid: Mac,
    ssid: &[u8],
    channel: u16,
    freq_mhz: u16,
    heard_at_ms: i64,
) -> Sighting {
    Sighting::Wifi {
        heard_at_ms,
        bssid,
        ssid: ssid.to_vec(),
        security: Security::Wpa3Psk,
        channel,
        freq_mhz,
        rssi: -60,
        rcoi: None,
    }
}

/// One drain of `id`'s feed, with nothing dropped or refused.
fn drained(id: SourceId, sightings: Vec<Sighting>) -> Event {
    Event::Source { id, sightings, dropped: 0, refused: 0 }
}

/// `sighting` from the Wi-Fi source, taken at `secs`, heard then.
fn take(engine: &mut FleetEngine, clock: &Clock, secs: u64, sighting: Sighting) -> ActionBatch {
    engine.handle(drained(WIFI, vec![sighting]), clock.at(secs))
}

/// The sightings `batch` records.
fn observations(batch: &ActionBatch) -> Vec<&Observation> {
    batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Observation(observation) => Some(observation),
            _ => None,
        })
        .collect()
}

/// What the engine shows of source `id`.
fn view(engine: &FleetEngine, clock: &Clock, id: SourceId) -> SourceView {
    let snapshot = engine.snapshot(clock.at(0), StoreStats::default());
    snapshot.sources.into_iter().find(|source| source.id == id).expect("the source is shown")
}

/// A state from source `id`.
fn state(id: SourceId, state: SourceState) -> Event {
    Event::SourceState { id, state }
}

#[test]
fn engine_records_observation_when_source_sighting_arrives() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    // Heard two seconds before the engine takes it: the row carries the moment it was taken.
    let heard = clock.at(1).unix_ms;

    let batch = take(&mut engine, &clock, 3, wifi(AP, b"six", -60, heard));

    let rows = observations(&batch);
    assert_eq!(rows.len(), 1);
    let row = rows[0];
    assert_eq!(row.origin, Origin::Host(WIFI));
    assert_eq!(row.origin.slot(), None);
    assert_eq!(row.rx_at_ms, clock.at(3).unix_ms, "the moment the engine took it");
    assert_eq!(row.bssid, AP);
    assert_eq!(row.ssid, b"six");
    assert_eq!(row.security, Security::Wpa3Psk);
    assert_eq!((row.channel, row.freq_mhz), (5, Some(5975)));
    assert_eq!(row.kind, RecordKind::Wifi);
    assert_eq!(row.raw_body, None);
    // The source's row goes with its first event.
    let source = batch.records.iter().find_map(|record| match record {
        Record::Source(source) => Some(source),
        _ => None,
    });
    let source = source.expect("the source's row");
    assert_eq!(
        (source.id, source.kind, source.radio),
        (WIFI, SourceKind::Sim, Some(SourceRadio::Wifi))
    );
    assert_eq!(engine.counters().wifi_observations, 1);
    assert_eq!(view(&engine, &clock, WIFI).recorded, 1);

    // A Bluetooth sighting is stored as the nodes store theirs.
    let config = EngineConfig { start_bluetooth: true, ..EngineConfig::default() };
    let mut engine = running_with(config, &clock);
    let tag = Sighting::Bluetooth {
        heard_at_ms: heard,
        address: TAG,
        name: b"tag".to_vec(),
        rssi: -70,
        mfgr_id: Some(76),
    };
    let batch = engine.handle(drained(BT, vec![tag]), clock.at(3));
    let rows = observations(&batch);
    assert_eq!(rows.len(), 1);
    let row = rows[0];
    assert_eq!(row.origin, Origin::Host(BT));
    assert_eq!((row.kind, row.channel, row.freq_mhz), (RecordKind::Ble, 0, None));
    assert_eq!((row.security, row.mfgr_id), (Security::Ble, Some(76)));
}

/// The `source` rows `batch` sends.
fn source_rows(batch: &ActionBatch) -> Vec<&SourceSeen> {
    batch
        .records
        .iter()
        .filter_map(|record| match record {
            Record::Source(source) => Some(source),
            _ => None,
        })
        .collect()
}

#[test]
fn engine_resends_source_row_when_host_sample_arrives() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    let sample = || Event::HostSample(HostSample::default());
    // No row before a source's first event: it has not been heard from.
    assert!(source_rows(&engine.handle(sample(), clock.at(1))).is_empty());

    let first = engine.handle(state(WIFI, SourceState::Running), clock.at(2));
    let again = engine.handle(sample(), clock.at(7));

    assert_eq!(source_rows(&first).len(), 1);
    // The store may have dropped the first; the resend keeps its `first_seen`.
    let rows = source_rows(&again);
    assert_eq!(rows.len(), 1, "only the source heard from");
    assert_eq!((rows[0].id, rows[0].at_ms), (WIFI, clock.at(2).unix_ms));
}

#[test]
fn engine_deduplicates_sighting_when_address_repeats_from_same_source_within_window() {
    let clock = Clock::new();
    let mut engine = running(&clock);

    let first = take(&mut engine, &clock, 1, wifi(AP, b"six", -60, clock.at(1).unix_ms));
    let again = take(&mut engine, &clock, 2, wifi(AP, b"six", -60, clock.at(2).unix_ms));

    assert_eq!(observations(&first).len(), 1);
    assert!(observations(&again).is_empty());
    let shown = view(&engine, &clock, WIFI);
    assert_eq!((shown.recorded, shown.deduplicated), (1, 1));
}

#[test]
fn engine_counts_wifi_band_when_host_sighting_is_recorded() {
    // A band counts the sightings the overall estimate counts: recorded ones, after
    // deduplication.
    let clock = Clock::new();
    let mut engine = running(&clock);

    let first =
        take(&mut engine, &clock, 1, wifi_at_frequency(AP, b"bands", 1, 2412, clock.at(1).unix_ms));
    // The same AP from the same source within the window, on another band.
    let deduplicated = take(
        &mut engine,
        &clock,
        2,
        wifi_at_frequency(AP, b"bands", 36, 5180, clock.at(2).unix_ms),
    );
    // Two sources never deduplicate each other, so the other one's sighting counts in its band.
    let other_source = engine.handle(
        drained(
            WIFI_TOO,
            vec![
                wifi_at_frequency(AP, b"bands", 37, 6135, clock.at(3).unix_ms),
                wifi_at_frequency(address(1), b"unknown", 0, 0, clock.at(3).unix_ms),
            ],
        ),
        clock.at(3),
    );

    assert_eq!(observations(&first).len(), 1);
    assert!(observations(&deduplicated).is_empty());
    assert_eq!(observations(&other_source).len(), 2);
    assert_eq!(view(&engine, &clock, WIFI).deduplicated, 1);
    let snapshot = engine.snapshot(clock.at(3), StoreStats::default());
    let bands = snapshot.unique_wifi_aps_by_band;
    assert_eq!((bands.ghz2_4, bands.ghz5, bands.ghz6), (1, 0, 1));
    assert_eq!(snapshot.unique_wifi_aps, 2, "the unknown-frequency AP counts only overall");
    assert_eq!(snapshot.counters.wifi_observations, 3);
}

#[test]
fn engine_keeps_sighting_when_repeat_is_stronger_within_window() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    take(&mut engine, &clock, 1, wifi(AP, b"six", -70, clock.at(1).unix_ms));

    // A dB short of the node's 5 dB margin.
    let short = take(&mut engine, &clock, 2, wifi(AP, b"six", -66, clock.at(2).unix_ms));
    let stronger = take(&mut engine, &clock, 3, wifi(AP, b"six", -65, clock.at(3).unix_ms));

    assert!(observations(&short).is_empty());
    assert_eq!(observations(&stronger).len(), 1);

    // Bluetooth's margin is 10 dB.
    let config = EngineConfig { start_bluetooth: true, ..EngineConfig::default() };
    let mut engine = running_with(config, &clock);
    let tag = |rssi: i16, secs: u64| Sighting::Bluetooth {
        heard_at_ms: clock.at(secs).unix_ms,
        address: TAG,
        name: Vec::new(),
        rssi,
        mfgr_id: None,
    };
    engine.handle(drained(BT, vec![tag(-80, 1)]), clock.at(1));
    let short = engine.handle(drained(BT, vec![tag(-71, 2)]), clock.at(2));
    let stronger = engine.handle(drained(BT, vec![tag(-70, 3)]), clock.at(3));
    assert!(observations(&short).is_empty());
    assert_eq!(observations(&stronger).len(), 1);
}

#[test]
fn engine_keeps_sighting_when_repeat_is_placed_and_kept_one_is_not() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let position = PositionChain::new(vec![Tier::fixes(feed.clone())], DEFAULT_MAX_AGE);
    let mut engine = running_with(EngineConfig { position, ..EngineConfig::default() }, &clock);
    let unplaced = take(&mut engine, &clock, 1, wifi(AP, b"six", -60, clock.at(1).unix_ms));
    assert!(!observations(&unplaced)[0].fix.is_located());

    let fix = LocationFix {
        lat: 37.7749,
        lon: -122.4194,
        alt_msl: None,
        accuracy_m: Some(5.0),
        at_ms: clock.at(2).unix_ms,
        mock: false,
    };
    assert_eq!(feed.push(fix, clock.at(2).unix_ms), FixPushed::Taken);
    let placed = take(&mut engine, &clock, 2, wifi(AP, b"six", -60, clock.at(2).unix_ms));
    let again = take(&mut engine, &clock, 3, wifi(AP, b"six", -60, clock.at(3).unix_ms));

    let rows = observations(&placed);
    assert_eq!(rows.len(), 1, "the first placed sighting of the window");
    assert!(rows[0].fix.is_located());
    assert!(observations(&again).is_empty(), "one placed sighting is kept already");
}

#[test]
fn engine_keeps_sighting_when_repeat_names_a_network_the_kept_one_does_not() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    // A hidden network names itself only in some frames.
    take(&mut engine, &clock, 1, wifi(AP, b"", -60, clock.at(1).unix_ms));

    let named = take(&mut engine, &clock, 2, wifi(AP, b"six", -60, clock.at(2).unix_ms));
    let again = take(&mut engine, &clock, 3, wifi(AP, b"six", -60, clock.at(3).unix_ms));
    let roaming = Sighting::Wifi {
        heard_at_ms: clock.at(4).unix_ms,
        bssid: AP,
        ssid: b"six".to_vec(),
        security: Security::Wpa3Psk,
        channel: 5,
        freq_mhz: 5975,
        rssi: -60,
        rcoi: Some(vec![0x5A, 0x03, 0xBA]),
    };
    let rcoi = take(&mut engine, &clock, 4, roaming);

    assert_eq!(observations(&named).len(), 1);
    assert!(observations(&again).is_empty());
    assert_eq!(observations(&rcoi).len(), 1, "a roaming consortium none recorded had");
}

#[test]
fn engine_records_sighting_again_when_60_s_have_passed() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    take(&mut engine, &clock, 1, wifi(AP, b"six", -60, clock.at(1).unix_ms));

    let inside = take(&mut engine, &clock, 60, wifi(AP, b"six", -60, clock.at(60).unix_ms));
    let after = take(&mut engine, &clock, 61, wifi(AP, b"six", -60, clock.at(61).unix_ms));

    assert!(observations(&inside).is_empty());
    assert_eq!(observations(&after).len(), 1);
}

/// The `i`th of many locally administered addresses.
fn address(i: usize) -> Mac {
    let [hi, lo] = u16::try_from(i).expect("a few thousand").to_be_bytes();
    [0x02, 0x00, 0x5E, 0x11, hi, lo]
}

#[test]
fn engine_evicts_oldest_inserted_address_when_table_holds_1024() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    let heard = clock.at(1).unix_ms;
    let many: Vec<Sighting> = (0..=1024).map(|i| wifi(address(i), b"", -60, heard)).collect();
    let batch = engine.handle(drained(WIFI, many), clock.at(1));
    assert_eq!(observations(&batch).len(), 1025);

    // The second inserted is still held; the first made room for the 1,025th.
    let second = take(&mut engine, &clock, 2, wifi(address(1), b"", -60, clock.at(2).unix_ms));
    let first = take(&mut engine, &clock, 2, wifi(address(0), b"", -60, clock.at(2).unix_ms));

    assert!(observations(&second).is_empty());
    assert_eq!(observations(&first).len(), 1);
}

#[test]
fn engine_keeps_sighting_when_address_repeats_from_another_source() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    take(&mut engine, &clock, 1, wifi(AP, b"six", -60, clock.at(1).unix_ms));

    let other = engine
        .handle(drained(WIFI_TOO, vec![wifi(AP, b"six", -60, clock.at(2).unix_ms)]), clock.at(2));

    let rows = observations(&other);
    assert_eq!(rows.len(), 1, "which source heard it is what the capture is asked");
    assert_eq!(rows[0].origin, Origin::Host(WIFI_TOO));
}

#[test]
fn engine_counts_no_scan_table_channel_when_sighting_is_6_ghz() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    let heard = clock.at(1).unix_ms;
    // 6 GHz channels 1 and 149 share their numbers with a 2.4 GHz and a 5 GHz channel.
    let sightings =
        vec![six_ghz(address(1), b"a", 1, -60, heard), six_ghz(address(2), b"b", 149, -60, heard)];

    let batch = engine.handle(drained(WIFI, sightings), clock.at(1));

    assert_eq!(observations(&batch).len(), 2);
    let snapshot = engine.snapshot(clock.at(1), StoreStats::default());
    assert_eq!(snapshot.counters.wifi_observations, 2);
    assert!(
        snapshot.wifi_by_channel.iter().all(|count| *count == 0),
        "{:?}",
        snapshot.wifi_by_channel
    );
}

#[test]
fn engine_drops_source_sighting_when_ssid_is_excluded() {
    let clock = Clock::new();
    let excluded_ssids: IndexSet<Vec<u8>> = [b"home".to_vec()].into_iter().collect();
    let mut engine =
        running_with(EngineConfig { excluded_ssids, ..EngineConfig::default() }, &clock);

    let batch = take(&mut engine, &clock, 1, wifi(AP, b"home", -60, clock.at(1).unix_ms));

    assert!(observations(&batch).is_empty());
    assert_eq!(engine.counters().observations, 0, "nor counted");
    assert_eq!(view(&engine, &clock, WIFI).excluded, 1);
    let bands = engine.snapshot(clock.at(1), StoreStats::default()).unique_wifi_aps_by_band;
    assert_eq!((bands.ghz2_4, bands.ghz5, bands.ghz6), (0, 0, 0));
}

#[test]
fn engine_orders_source_sighting_against_stop_scan() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    assert!(engine.source_scanning(WIFI));
    let before = take(&mut engine, &clock, 1, wifi(AP, b"six", -60, clock.at(1).unix_ms));

    engine.handle(Event::Command(Command::StopScan), clock.at(2));
    let after = take(&mut engine, &clock, 2, wifi(address(1), b"six", -60, clock.at(2).unix_ms));

    assert_eq!(observations(&before).len(), 1);
    assert!(observations(&after).is_empty(), "nothing is recorded after the stop");
    assert!(!engine.source_scanning(WIFI));
    let bands = engine.snapshot(clock.at(2), StoreStats::default()).unique_wifi_aps_by_band;
    assert_eq!((bands.ghz2_4, bands.ghz5, bands.ghz6), (0, 0, 1));
}

#[test]
fn engine_places_source_sighting_through_position_chain() {
    let clock = Clock::new();
    let position =
        PositionChain::new(vec![Tier::fixed(37.7749, -122.4194, Some(16.0))], DEFAULT_MAX_AGE);
    let mut engine = running_with(EngineConfig { position, ..EngineConfig::default() }, &clock);

    let batch = take(&mut engine, &clock, 1, wifi(AP, b"six", -60, clock.at(1).unix_ms));

    let fix = observations(&batch)[0].fix;
    assert_eq!((fix.lat, fix.lon), (Some(37.7749), Some(-122.4194)));
    assert_eq!(fix.source, PositionSource::Static);
}

#[test]
fn engine_refuses_source_sighting_when_older_than_limit_at_drain() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    // Fresh at its push, it waited in the feed past the 5 s limit.
    let heard = clock.at(1).unix_ms;

    let late = take(&mut engine, &clock, 7, wifi(AP, b"six", -60, heard));
    // One stamped ahead of the clock is taken as heard then.
    let ahead = take(&mut engine, &clock, 7, wifi(address(1), b"six", -60, clock.at(9).unix_ms));

    assert!(observations(&late).is_empty());
    assert_eq!(observations(&ahead).len(), 1);
    assert_eq!(view(&engine, &clock, WIFI).refused, 1);
    let bands = engine.snapshot(clock.at(7), StoreStats::default()).unique_wifi_aps_by_band;
    assert_eq!((bands.ghz2_4, bands.ghz5, bands.ghz6), (0, 0, 1));
}

#[test]
fn sighting_feed_drops_and_counts_when_full() {
    let feed = SightingFeed::new(info(WIFI, SourceRadio::Wifi));
    let now_ms = 1_000_000;
    for i in 0..FEED_CAPACITY {
        assert_eq!(feed.push(wifi(address(i), b"", -60, now_ms), now_ms), Pushed::Taken);
    }

    assert_eq!(feed.push(wifi(AP, b"", -60, now_ms), now_ms), Pushed::Full);

    let drained = feed.drain();
    assert_eq!(drained.sightings.len(), FEED_CAPACITY);
    assert_eq!(drained.dropped, 1);
    // Drained, it takes sightings again.
    assert_eq!(feed.push(wifi(AP, b"", -60, now_ms), now_ms), Pushed::Taken);
}

#[test]
fn sighting_feed_refuses_sighting_when_older_than_limit() {
    let feed = SightingFeed::new(info(WIFI, SourceRadio::Wifi));
    let now_ms = 1_000_000;

    assert_eq!(feed.push(wifi(AP, b"", -60, now_ms - 5_001), now_ms), Pushed::Stale);
    assert_eq!(feed.push(wifi(AP, b"", -60, now_ms - 5_000), now_ms), Pushed::Taken);
    assert_eq!(feed.push(wifi(AP, b"", -60, now_ms + 60_000), now_ms), Pushed::Taken, "ahead");

    let drained = feed.drain();
    assert_eq!((drained.sightings.len(), drained.refused), (2, 1));

    // A bench may widen the limit.
    let wide = info(WIFI, SourceRadio::Wifi).with_max_age(Duration::from_secs(8));
    let feed = SightingFeed::new(wide);
    assert_eq!(feed.push(wifi(AP, b"", -60, now_ms - 7_000), now_ms), Pushed::Taken);
}

/// A Wi-Fi + BT capture whose Bluetooth source may take the run's Bluetooth, its scan started.
fn bluetooth_run(clock: &Clock) -> FleetEngine {
    let config = EngineConfig {
        start_bluetooth: true,
        bluetooth_source: Some(BT),
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(
        EngineConfig { auto_start: true, sources: sources(), ..config },
        clock.at(0),
    );
    engine.handle(connected(), clock.at(0));
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(0));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
    engine.handle(scan_status(ScanMode::WifiBluetooth), clock.at(0));
    engine
}

/// The scan commands a tick at `secs` sends.
fn tick(engine: &mut FleetEngine, clock: &Clock, secs: u64) -> Vec<HostToBridge> {
    scans(&engine.handle(Event::Tick, clock.at(secs)))
}

#[test]
fn engine_asks_for_wifi_alone_when_bluetooth_source_reports_running() {
    let clock = Clock::new();
    let mut engine = bluetooth_run(&clock);
    assert!(engine.source_scanning(BT));

    let batch = engine.handle(state(BT, SourceState::Running), clock.at(1));

    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
    assert!(view(&engine, &clock, BT).has_bluetooth);
    // The P4 found stopped is restarted on Wi-Fi alone too.
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(2));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
}

#[test]
fn engine_asks_for_wifi_alone_when_reconnect_finds_bluetooth_and_host_source_has_it() {
    let clock = Clock::new();
    let mut engine = bluetooth_run(&clock);
    engine.handle(state(BT, SourceState::Running), clock.at(1));
    engine.handle(scan_status(ScanMode::Wifi), clock.at(1));

    engine.handle(disconnected("unplugged"), clock.at(2));
    engine.handle(connected(), clock.at(3));
    // Another host gave the fleet Bluetooth meanwhile: a reconnect would adopt it.
    let batch = engine.handle(scan_status(ScanMode::WifiBluetooth), clock.at(4));

    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: false }]);
    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(5));
    assert!(scans(&batch).is_empty(), "the run wants what the P4 now does");
}

#[test]
fn engine_asks_for_fleet_bluetooth_when_reconnect_finds_wifi_alone_after_source_gave_it_back() {
    let clock = Clock::new();
    let mut engine = bluetooth_run(&clock);
    engine.handle(state(BT, SourceState::Running), clock.at(1));
    engine.handle(scan_status(ScanMode::Wifi), clock.at(1));

    engine.handle(disconnected("unplugged"), clock.at(2));
    // The give-back's start goes out on a dead link and is lost.
    engine.handle(state(BT, SourceState::Off), clock.at(3));
    engine.handle(connected(), clock.at(4));
    let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(5));

    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
    let batch = engine.handle(scan_status(ScanMode::WifiBluetooth), clock.at(6));
    assert!(scans(&batch).is_empty(), "the fleet scans the run's Bluetooth again");
}

#[test]
fn engine_keeps_fleet_bluetooth_when_named_source_is_wifi() {
    let clock = Clock::new();
    let config = EngineConfig {
        start_bluetooth: true,
        bluetooth_source: Some(WIFI),
        ..EngineConfig::default()
    };
    let mut engine = running_with(config, &clock);

    let batch = engine.handle(state(WIFI, SourceState::Running), clock.at(1));

    // A Wi-Fi source that took the job would leave the run with no Bluetooth.
    assert!(scans(&batch).is_empty());
    assert!(tick(&mut engine, &clock, 120).is_empty());
    assert!(!view(&engine, &clock, WIFI).has_bluetooth);
}

#[test]
fn engine_keeps_fleet_bluetooth_when_bluetooth_source_is_refused() {
    let clock = Clock::new();
    let mut engine = bluetooth_run(&clock);

    let batch = engine.handle(state(BT, SourceState::Refused), clock.at(1));

    assert!(scans(&batch).is_empty());
    assert!(tick(&mut engine, &clock, 120).is_empty());
    assert!(!view(&engine, &clock, BT).has_bluetooth);
}

#[test]
fn engine_keeps_fleet_bluetooth_when_bluetooth_source_has_only_waited() {
    let clock = Clock::new();
    let mut engine = bluetooth_run(&clock);

    let batch = engine.handle(state(BT, SourceState::Waiting), clock.at(1));

    assert!(scans(&batch).is_empty());
    assert!(tick(&mut engine, &clock, 30).is_empty());
    assert!(tick(&mut engine, &clock, 120).is_empty());
}

#[test]
fn engine_gives_bluetooth_back_when_source_stops() {
    for stopped in
        [SourceState::Off, SourceState::RadioOff, SourceState::Refused, SourceState::Absent]
    {
        let clock = Clock::new();
        let mut engine = bluetooth_run(&clock);
        engine.handle(state(BT, SourceState::Running), clock.at(1));

        let batch = engine.handle(state(BT, stopped), clock.at(2));

        assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }], "{stopped:?}");
        assert!(!view(&engine, &clock, BT).has_bluetooth);
    }
}

#[test]
fn engine_shows_source_off_when_it_turns_off_during_a_run() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    engine.handle(state(WIFI, SourceState::Refused), clock.at(1));

    engine.handle(state(WIFI, SourceState::Off), clock.at(2));

    assert_eq!(view(&engine, &clock, WIFI).state, SourceState::Off);
}

#[test]
fn engine_keeps_the_state_a_source_ended_in_when_the_end_turns_it_off() {
    for ended_in in [
        SourceState::Running,
        SourceState::Refused,
        SourceState::RadioOff,
        SourceState::Absent,
        SourceState::Silent,
    ] {
        let clock = Clock::new();
        let mut engine = running(&clock);
        engine.handle(state(WIFI, ended_in), clock.at(1));
        engine.end();

        engine.handle(state(WIFI, SourceState::Off), clock.at(2));

        assert_eq!(view(&engine, &clock, WIFI).state, ended_in);
    }

    // Any other state after the end is news.
    let clock = Clock::new();
    let mut engine = running(&clock);
    engine.handle(state(WIFI, SourceState::Running), clock.at(1));
    engine.end();
    engine.handle(state(WIFI, SourceState::Refused), clock.at(2));
    assert_eq!(view(&engine, &clock, WIFI).state, SourceState::Refused);
}

#[test]
fn engine_takes_bluetooth_from_source_when_the_end_turns_it_off() {
    let clock = Clock::new();
    let mut engine = bluetooth_run(&clock);
    engine.handle(state(BT, SourceState::Running), clock.at(1));
    assert!(view(&engine, &clock, BT).has_bluetooth);
    engine.end();

    engine.handle(state(BT, SourceState::Off), clock.at(2));

    // The hand-over hears the `Off` the view does not show.
    let shown = view(&engine, &clock, BT);
    assert_eq!((shown.state, shown.has_bluetooth), (SourceState::Running, false));
}

#[test]
fn engine_says_run_scans_bluetooth_when_started_with_it() {
    let clock = Clock::new();
    let scans = |engine: &FleetEngine| {
        let snapshot = engine.snapshot(clock.at(0), StoreStats::default());
        (snapshot.scans_bluetooth, snapshot.scan)
    };
    let engine = running(&clock);
    assert!(!scans(&engine).0);

    // The planner's mode says otherwise while a host source has the job, and at the end.
    let mut engine = bluetooth_run(&clock);
    engine.handle(state(BT, SourceState::Running), clock.at(1));
    engine.handle(scan_status(ScanMode::Wifi), clock.at(1));
    assert_eq!(scans(&engine), (true, Some(ScanMode::Wifi)));
    engine.end();
    engine.handle(Event::Command(Command::StopScan), clock.at(2));
    engine.handle(scan_status(ScanMode::Stopped), clock.at(2));
    assert_eq!(scans(&engine), (true, Some(ScanMode::Stopped)));
}

#[test]
fn engine_gives_bluetooth_back_when_source_goes_silent() {
    let clock = Clock::new();
    let mut engine = bluetooth_run(&clock);
    engine.handle(state(BT, SourceState::Running), clock.at(1));

    let batch = engine.handle(state(BT, SourceState::Silent), clock.at(31));

    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
}

#[test]
fn engine_gives_bluetooth_back_when_source_waits_60_s() {
    let clock = Clock::new();
    let mut engine = bluetooth_run(&clock);
    engine.handle(state(BT, SourceState::Running), clock.at(1));
    let batch = engine.handle(state(BT, SourceState::Waiting), clock.at(2));
    assert!(scans(&batch).is_empty(), "a short hold keeps the job");

    assert!(tick(&mut engine, &clock, 61).is_empty());
    assert_eq!(tick(&mut engine, &clock, 62), [HostToBridge::StartScan { bluetooth: true }]);
}

#[test]
fn engine_holds_retake_for_60_s_after_giving_bluetooth_back() {
    let clock = Clock::new();
    let mut engine = bluetooth_run(&clock);
    engine.handle(state(BT, SourceState::Running), clock.at(1));
    engine.handle(state(BT, SourceState::Off), clock.at(2));

    let batch = engine.handle(state(BT, SourceState::Running), clock.at(3));

    assert!(scans(&batch).is_empty());
    assert!(tick(&mut engine, &clock, 62).is_empty());
    assert_eq!(tick(&mut engine, &clock, 63), [HostToBridge::StartScan { bluetooth: false }]);
    assert!(view(&engine, &clock, BT).has_bluetooth);
}

#[test]
fn engine_runs_no_bluetooth_source_when_run_is_wifi_only() {
    let clock = Clock::new();
    let config = EngineConfig { bluetooth_source: Some(BT), ..EngineConfig::default() };
    let mut engine = running_with(config, &clock);

    assert!(engine.source_scanning(WIFI));
    assert!(!engine.source_scanning(BT));
    let batch = engine.handle(state(BT, SourceState::Running), clock.at(1));
    assert!(scans(&batch).is_empty(), "nothing to hand over");
    let tag = Sighting::Bluetooth {
        heard_at_ms: clock.at(1).unix_ms,
        address: TAG,
        name: Vec::new(),
        rssi: -60,
        mfgr_id: None,
    };
    let batch = engine.handle(drained(BT, vec![tag]), clock.at(1));
    assert!(observations(&batch).is_empty());
}

/// A store in `dir`, and the engine and channels `drive` takes, for `config`.
fn capture(
    dir: &std::path::Path,
    config: EngineConfig,
) -> (
    Store,
    FleetEngine,
    watch::Sender<Arc<wartui_core::Snapshot>>,
    watch::Receiver<Arc<wartui_core::Snapshot>>,
) {
    let started = now();
    let store = Store::create(
        &StoreConfig::new(dir.join("wartui.db")),
        &CaptureInfo::default(),
        started.unix_ms,
    )
    .expect("creating the store");
    let engine = FleetEngine::new(config, started);
    let (snapshot_tx, snapshot_rx) =
        watch::channel(Arc::new(engine.snapshot(started, StoreStats::default())));
    (store, engine, snapshot_tx, snapshot_rx)
}

#[tokio::test(start_paused = true)]
async fn runtime_reports_source_silent_when_feed_says_nothing_for_30_s() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = SimTransport::new(SimConfig { node_count: 1, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let feed = SightingFeed::new(info(WIFI, SourceRadio::Wifi));
    let config = EngineConfig { sources: vec![feed.info()], ..EngineConfig::default() };
    let (store, engine, snapshot_tx, snapshot_rx) = capture(dir.path(), config);
    let (stop_tx, stop_rx) = oneshot::channel();
    let (_command_tx, command_rx) = tokio::sync::mpsc::channel(4);
    feed.report(SourceState::Running);
    let feeds = vec![feed.clone()];
    let capture = tokio::spawn(async move {
        let mut link = link;
        drive(&mut link, None, store, engine, snapshot_tx, command_rx, stop_rx, None, None, feeds)
            .await
    });
    let shown = || snapshot_rx.borrow().sources.first().map(|source| source.state);

    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(shown(), Some(SourceState::Running));
    tokio::time::sleep(SILENT_AFTER).await;
    assert_eq!(shown(), Some(SourceState::Silent), "an adapter whose thread died says nothing");
    // A report brings it back.
    feed.report(SourceState::Running);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(shown(), Some(SourceState::Running));

    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");
}

#[tokio::test(start_paused = true)]
async fn drive_stores_6_ghz_rows_when_sim_sources_attached() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = SimTransport::new(SimConfig { node_count: 3, ..Default::default() })
        .start()
        .expect("starting the simulator");
    let sim = SimSources::spawn(SourceId(2), SourceId(3), 7);
    let config = EngineConfig {
        auto_start: true,
        start_bluetooth: true,
        sources: sim.feeds().iter().map(SightingFeed::info).collect(),
        bluetooth_source: Some(sim.bluetooth.id()),
        ..EngineConfig::default()
    };
    let (store, engine, snapshot_tx, snapshot_rx) = capture(dir.path(), config);
    let (stop_tx, stop_rx) = oneshot::channel();
    let (_command_tx, command_rx) = tokio::sync::mpsc::channel(4);
    let feeds = sim.feeds();
    let capture = tokio::spawn(async move {
        let mut link = link;
        drive(&mut link, None, store, engine, snapshot_tx, command_rx, stop_rx, None, None, feeds)
            .await
    });

    tokio::time::sleep(Duration::from_secs(5)).await;
    let bluetooth =
        snapshot_rx.borrow().sources.iter().find(|source| source.id == SourceId(3)).cloned();
    assert!(bluetooth.expect("the Bluetooth source is shown").has_bluetooth, "it took the job");
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");
    assert!(!*sim.wifi.scanning().borrow(), "the sources stop with the capture");
    let ended_in: Vec<_> = snapshot_rx.borrow().sources.iter().map(|source| source.state).collect();
    assert_eq!(ended_in, [SourceState::Running; 2], "the last snapshot says how they fared");

    let conn = open_readonly(&dir.path().join("wartui.db")).expect("reopening the capture");
    let (rows, lowest, highest, slotted): (i64, i64, i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), MIN(freq_mhz), MAX(freq_mhz), COUNT(slot) FROM observation
             WHERE source = 2",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("the Wi-Fi source's rows");
    assert!(rows > 0, "the 6 GHz source's rows reached the disk");
    assert!(lowest >= 5955 && highest <= 7115, "{lowest}..{highest}");
    assert_eq!(slotted, 0, "a host source writes no slot");
    let advertisers: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM observation WHERE source = 3 AND freq_mhz IS NULL",
            [],
            |r| r.get(0),
        )
        .expect("the Bluetooth source's rows");
    assert!(advertisers > 0);
    let kinds: Vec<String> = conn
        .prepare("SELECT kind FROM source WHERE id IN (2, 3) ORDER BY id")
        .expect("the source rows")
        .query_map([], |r| r.get(0))
        .expect("the source rows")
        .collect::<Result<_, _>>()
        .expect("the source rows");
    assert_eq!(kinds, ["sim", "sim"]);
}

#[test]
fn channel_reads_number_when_frequency_is_in_each_band() {
    let cases = [
        (2412, 1),
        (2472, 13),
        (2484, 14),
        (4920, 184),
        (5180, 36),
        (5825, 165),
        (5935, 2),
        (5955, 1),
        (6135, 37),
        (7115, 233),
    ];
    for (freq_mhz, number) in cases {
        assert_eq!(channel(freq_mhz), Some(number), "{freq_mhz} MHz");
    }
}

#[test]
fn channel_is_none_when_frequency_is_outside_every_band() {
    for freq_mhz in [0, 2407, 2413, 2477, 2500, 4900, 5000, 5900, 5930, 5950, 7120, 60_480] {
        assert_eq!(channel(freq_mhz), None, "{freq_mhz} MHz");
    }
}
