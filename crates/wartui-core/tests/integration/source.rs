//! A host source's feed and its path through the engine, checked against a clock the test
//! invents (`docs/sources.md`).

use std::sync::Arc;
use std::time::Duration;

use indexmap::IndexSet;
use tokio::sync::{oneshot, watch};
use wartui_bridge::LinkHandle;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_core::cell::{CellId, CellTech, OperatorName};
use wartui_core::engine::{
    ActionBatch, Command, EngineConfig, Event, FIX_WAIT, FleetEngine, HostSample, Now, SourceView,
    StoreStats,
};
use wartui_core::feed::{FixFeed, LocationFix, Pushed as FixPushed};
use wartui_core::gps::Gps;
use wartui_core::position::{DEFAULT_MAX_AGE, Fix, PositionChain, PositionSource, Tier};
use wartui_core::record::{
    CellObservation, HostLink, Observation, Origin, Record, SourceId, SourceKind, SourceRadio,
    SourceSeen,
};
use wartui_core::runtime::{drive, now};
use wartui_core::source::sim::SimSources;
use wartui_core::source::{
    FEED_CAPACITY, Pushed, SILENT_AFTER, Sighting, SightingFeed, SourceInfo, SourceState, channel,
};
use wartui_core::store::{CaptureInfo, Store, StoreConfig, open_readonly};
use wartui_proto::bus::{NodeBoard, RecordKind, Security};
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::HostToBridge;
use wartui_proto::mac::Mac;
use wartui_proto::plan::ChannelPool;

use crate::engine::{Clock, connected, disconnected, scan_status, scans};

/// The Wi-Fi source every engine below holds.
const WIFI: SourceId = SourceId(2);
/// A second Wi-Fi source, for the tests across sources.
const WIFI_TOO: SourceId = SourceId(3);
/// The Bluetooth source, which a Wi-Fi + BT run may name for its Bluetooth.
const BT: SourceId = SourceId(4);
/// The cell source.
const CELL: SourceId = SourceId(5);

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
        info(CELL, SourceRadio::Cellular),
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
    // Heard two seconds before the engine takes it: the row carries the moment it was heard.
    let heard = clock.at(1).unix_ms;

    let batch = take(&mut engine, &clock, 3, wifi(AP, b"six", -60, heard));

    let rows = observations(&batch);
    assert_eq!(rows.len(), 1);
    let row = rows[0];
    assert_eq!(row.origin, Origin::Host(WIFI));
    assert_eq!(row.origin.slot(), None);
    assert_eq!(row.rx_at_ms, heard, "not the moment the engine took it");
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

    // A typed-in position holds for the whole run, however long ago the sighting was heard.
    for (i, secs_ago) in [0, 25].into_iter().enumerate() {
        let heard = clock.at(30 - secs_ago).unix_ms;
        let batch = take(&mut engine, &clock, 30, wifi(address(i), b"six", -60, heard));

        let fix = observations(&batch)[0].fix;
        assert_eq!((fix.lat, fix.lon), (Some(37.7749), Some(-122.4194)));
        assert_eq!(fix.source, PositionSource::Static);
    }
}

/// An engine placed by a platform's feed alone, and the feed.
fn placed_by_feed(clock: &Clock) -> (FleetEngine, FixFeed) {
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let position = PositionChain::new(vec![Tier::fixes(feed.clone())], DEFAULT_MAX_AGE);
    (running_with(EngineConfig { position, ..EngineConfig::default() }, clock), feed)
}

/// A platform's fix at `lat`, 10, taken at `now` and ticked into the engine then.
fn move_to(engine: &mut FleetEngine, feed: &FixFeed, lat: f64, now: Now) {
    let fix = LocationFix {
        lat,
        lon: 10.0,
        alt_msl: None,
        accuracy_m: Some(5.0),
        at_ms: now.unix_ms,
        mock: false,
    };
    assert_eq!(feed.push(fix, now.unix_ms), FixPushed::Taken);
    engine.handle(Event::Tick, now);
}

/// Where the host is at each of `secs`, a fix a second: as many degrees north as seconds have
/// passed, over ten.
fn drive_north(engine: &mut FleetEngine, feed: &FixFeed, clock: &Clock, secs: &[u64]) {
    for &at in secs {
        move_to(engine, feed, at as f64 / 10.0, clock.at(at));
    }
}

#[track_caller]
fn assert_lat(fix: &Fix, expected: f64) {
    assert!(fix.lat.is_some_and(|lat| (lat - expected).abs() < 1e-9), "{fix:?}, not {expected}");
}

#[test]
fn engine_places_sighting_where_heard_when_fixes_are_on_each_side() {
    let clock = Clock::new();
    let (mut engine, feed) = placed_by_feed(&clock);
    drive_north(&mut engine, &feed, &clock, &[1, 2, 3, 4, 5, 6, 7, 8]);

    // A scan's result, heard midway between two fixes and handed over 5.5 s later.
    let heard = clock.at_ms(2_500).unix_ms;
    let batch = take(&mut engine, &clock, 8, wifi(AP, b"six", -60, heard));

    let rows = observations(&batch);
    assert_eq!(rows.len(), 1);
    assert_lat(&rows[0].fix, 0.25);
    assert_eq!(rows[0].fix.source, PositionSource::Platform);
    assert_eq!((rows[0].rx_at_ms, rows[0].fix.at_ms), (heard, Some(heard)));
}

#[test]
fn engine_places_cell_where_heard_when_fixes_are_on_each_side() {
    let clock = Clock::new();
    let (mut engine, feed) = placed_by_feed(&clock);
    drive_north(&mut engine, &feed, &clock, &[1, 2, 3, 4, 5, 6, 7, 8]);

    let heard = clock.at_ms(2_500).unix_ms;
    let rows = take_cell(&mut engine, &clock, 8, cell_heard(tower(), -95, heard));

    assert_eq!(rows.len(), 1);
    assert_lat(&rows[0].fix, 0.25);
    assert_eq!(rows[0].rx_at_ms, heard);
}

#[test]
fn engine_places_sighting_at_fix_unmoved_when_one_is_on_one_side_alone() {
    let clock = Clock::new();
    let (mut engine, feed) = placed_by_feed(&clock);
    drive_north(&mut engine, &feed, &clock, &[10, 11]);

    // Before the first fix and after the last: neither is extended past its own place.
    let early = wifi(address(1), b"six", -60, clock.at(7).unix_ms);
    let late = wifi(address(2), b"six", -60, clock.at(13).unix_ms);
    let batch = engine.handle(drained(WIFI, vec![early, late]), clock.at(13));

    let rows = observations(&batch);
    assert_lat(&rows[0].fix, 1.0);
    assert_lat(&rows[1].fix, 1.1);
}

#[test]
fn engine_places_sighting_at_nearer_fix_when_sources_differ() {
    // The device's receiver takes over from the phone's location services, half a degree off.
    let clock = Clock::new();
    let (gps, feed) = (Gps::bridged(DEFAULT_MAX_AGE), FixFeed::new(DEFAULT_MAX_AGE));
    let tiers = vec![Tier::receiver(gps.clone()), Tier::fixes(feed.clone())];
    let position = PositionChain::new(tiers, DEFAULT_MAX_AGE);
    let mut engine = running_with(EngineConfig { position, ..EngineConfig::default() }, &clock);
    move_to(&mut engine, &feed, 47.5, clock.at(1));
    gps.feed(&gga("103441.00", 48), clock.at(5).unix_ms);
    engine.handle(Event::Tick, clock.at(5));

    let heard = [(1, 2_500), (2, 3_500)];
    let sightings = heard.map(|(i, ms)| wifi(address(i), b"six", -60, clock.at_ms(ms).unix_ms));
    let batch = engine.handle(drained(WIFI, sightings.to_vec()), clock.at(6));

    let rows = observations(&batch);
    assert_eq!(rows[0].fix.source, PositionSource::Platform);
    assert_lat(&rows[0].fix, 47.5);
    assert_eq!(rows[1].fix.source, PositionSource::Gps);
    assert_lat(&rows[1].fix, 48.0);
}

#[test]
fn engine_records_sighting_unplaced_when_heard_with_no_fix_near() {
    let clock = Clock::new();
    let (mut engine, feed) = placed_by_feed(&clock);
    // A tunnel between the two.
    drive_north(&mut engine, &feed, &clock, &[1, 21]);

    let heard = clock.at(11).unix_ms;
    let batch = take(&mut engine, &clock, 21, wifi(AP, b"six", -60, heard));

    let rows = observations(&batch);
    assert_eq!(rows.len(), 1, "recorded, though the fix it is taken at is no place it was heard");
    assert_eq!((rows[0].fix, rows[0].rx_at_ms), (Fix::none(), heard));
}

/// `body` as an NMEA sentence.
fn sentence(body: &str) -> Vec<u8> {
    let sum = body.bytes().fold(0u8, |sum, byte| sum ^ byte);
    format!("${body}*{sum:02X}").into_bytes()
}

/// A receiver's fix at `lat` whole degrees north, at `time` by the satellites.
fn gga(time: &str, lat: u8) -> Vec<u8> {
    sentence(&format!("GPGGA,{time},{lat:02}00.000,N,01000.000,E,1,08,0.9,545.4,M,46.9,M,,"))
}

#[test]
fn engine_places_sighting_where_heard_when_satellite_time_is_hours_from_host_time() {
    // The tests' clock starts at 13:34:37 on 2026-05-01. The satellites say three hours earlier,
    // as they do beside a host whose clock is that far wrong.
    let clock = Clock::new();
    let gps = Gps::bridged(DEFAULT_MAX_AGE);
    let position = PositionChain::new(vec![Tier::receiver(gps.clone())], DEFAULT_MAX_AGE);
    let mut engine = running_with(EngineConfig { position, ..EngineConfig::default() }, &clock);
    let rmc = sentence("GPRMC,103438.00,A,4800.000,N,01000.000,E,0.0,0.0,010526,,");
    for (secs, lines) in [(1, vec![rmc, gga("103438.00", 48)]), (3, vec![gga("103440.00", 49)])] {
        for line in lines {
            gps.feed(&line, clock.at(secs).unix_ms);
        }
        engine.handle(Event::Tick, clock.at(secs));
    }

    let heard = clock.at(2).unix_ms;
    let batch = take(&mut engine, &clock, 4, wifi(AP, b"six", -60, heard));

    let row = observations(&batch)[0];
    assert_lat(&row.fix, 48.5);
    assert_eq!(row.rx_at_ms, heard);
    let three_hours_ms = 3 * 60 * 60 * 1000;
    assert_eq!(row.fix.at_ms, Some(heard - three_hours_ms), "still by the satellites");
}

/// A steady drive north, a fix a second, in which the host's wall clock steps by `step_ms` half a
/// second after the fix at 40 s. Each sighting was heard 6 s before the engine takes it, and its
/// platform stamps it by the clock as it is then.
#[track_caller]
fn assert_placed_where_heard_across_a_step(step_ms: i64) {
    let clock = Clock::new();
    let (mut engine, feed) = placed_by_feed(&clock);
    let at = |ms: u64| {
        let now = clock.at_ms(ms);
        Now { unix_ms: now.unix_ms + if ms > 40_500 { step_ms } else { 0 }, ..now }
    };
    for secs in 1..=50 {
        move_to(&mut engine, &feed, secs as f64 / 10.0, at(secs * 1_000));
        // At 43.5 s, one heard before the step, and at 50.5 s, one heard after it.
        let (i, heard_at) = match secs {
            43 => (1, 3.75),
            50 => (2, 4.45),
            _ => continue,
        };
        let now = at(secs * 1_000 + 500);
        let heard = now.unix_ms - 6_000;
        let sighting = wifi(address(i), b"six", -60, heard);
        let batch = engine.handle(drained(WIFI, vec![sighting]), now);

        let rows = observations(&batch);
        assert_lat(&rows[0].fix, heard_at);
        assert_eq!(rows[0].rx_at_ms, heard, "by the clock as it is now");
    }
}

#[test]
fn engine_places_sighting_where_heard_when_host_clock_steps_back() {
    assert_placed_where_heard_across_a_step(-20_000);
}

#[test]
fn engine_places_sighting_where_heard_when_host_clock_steps_forward() {
    assert_placed_where_heard_across_a_step(20_000);
}

#[test]
fn engine_records_drain_in_heard_order_when_platform_gives_none() {
    let clock = Clock::new();
    let (mut engine, feed) = placed_by_feed(&clock);
    drive_north(&mut engine, &feed, &clock, &[1, 2, 3, 4, 5, 6]);

    let heard = [(1, 5_000), (2, 1_500), (3, 3_500), (4, 1_500)];
    let sightings = heard.map(|(i, ms)| wifi(address(i), b"six", -60, clock.at_ms(ms).unix_ms));
    let batch = engine.handle(drained(WIFI, sightings.to_vec()), clock.at(6));

    let rows = observations(&batch);
    let order: Vec<_> = rows.iter().map(|row| (row.bssid, row.rx_at_ms)).collect();
    let expected = [(2, 1_500), (4, 1_500), (3, 3_500), (1, 5_000)];
    assert_eq!(order, expected.map(|(i, ms)| (address(i), clock.at_ms(ms).unix_ms)));
}

#[test]
fn engine_refuses_source_sighting_when_older_than_limit_at_drain() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    // Fresh at its push, it waited in the feed past the 30 s limit.
    let heard = |ms| clock.at_ms(ms).unix_ms;

    let late = take(&mut engine, &clock, 40, wifi(AP, b"six", -60, heard(9_999)));
    let at_limit = take(&mut engine, &clock, 40, wifi(address(1), b"six", -60, heard(10_000)));
    // One stamped ahead of the clock is taken as heard then.
    let ahead = take(&mut engine, &clock, 40, wifi(address(2), b"six", -60, heard(42_000)));

    assert!(observations(&late).is_empty());
    assert_eq!(observations(&at_limit).len(), 1);
    assert_eq!(observations(&ahead)[0].rx_at_ms, clock.at(40).unix_ms);
    assert_eq!(view(&engine, &clock, WIFI).refused, 1);
    let bands = engine.snapshot(clock.at(40), StoreStats::default()).unique_wifi_aps_by_band;
    assert_eq!((bands.ghz2_4, bands.ghz5, bands.ghz6), (0, 0, 2));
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

    assert_eq!(feed.push(wifi(AP, b"", -60, now_ms - 30_001), now_ms), Pushed::Stale);
    assert_eq!(feed.push(wifi(AP, b"", -60, now_ms - 30_000), now_ms), Pushed::Taken);
    assert_eq!(feed.push(wifi(AP, b"", -60, now_ms + 60_000), now_ms), Pushed::Taken, "ahead");

    let drained = feed.drain();
    assert_eq!((drained.sightings.len(), drained.refused), (2, 1));
}

/// The configuration of a Wi-Fi + BT run whose Bluetooth the Bluetooth source has.
fn sourced_bluetooth() -> EngineConfig {
    EngineConfig { start_bluetooth: true, bluetooth_source: Some(BT), ..EngineConfig::default() }
}

/// The start every run with a Bluetooth source sends.
const WIFI_ALONE: HostToBridge = HostToBridge::StartScan { bluetooth: false };

/// A Wi-Fi + BT capture whose Bluetooth source has the run's Bluetooth, its scan started.
fn bluetooth_run(clock: &Clock) -> FleetEngine {
    let mut engine = running_with(sourced_bluetooth(), clock);
    engine.handle(scan_status(ScanMode::Wifi), clock.at(0));
    engine
}

#[test]
fn engine_asks_for_wifi_alone_when_run_starts_before_bluetooth_source_reports() {
    let clock = Clock::new();
    let config = EngineConfig { auto_start: true, sources: sources(), ..sourced_bluetooth() };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(0));

    assert_eq!(scans(&batch), [WIFI_ALONE]);
    assert!(engine.source_scanning(BT));
    let shown = view(&engine, &clock, BT);
    assert_eq!((shown.state, shown.has_bluetooth), (SourceState::Off, true));
    assert!(!view(&engine, &clock, WIFI).has_bluetooth);
}

#[test]
fn engine_asks_for_wifi_alone_when_fix_wait_ends_and_a_source_has_bluetooth() {
    let clock = Clock::new();
    let config = EngineConfig { wait_for_fix: true, ..sourced_bluetooth() };
    let mut engine = running_with(config, &clock);

    let batch = engine.handle(Event::Command(Command::StartWithoutFix), clock.at(1));

    assert_eq!(scans(&batch), [WIFI_ALONE]);
}

#[test]
fn engine_never_asks_for_fleet_bluetooth_when_bluetooth_source_has_a_problem() {
    for problem in [
        SourceState::Off,
        SourceState::Waiting,
        SourceState::RadioOff,
        SourceState::Refused,
        SourceState::Absent,
        SourceState::Silent,
    ] {
        // From the start, and after it ran.
        for ran in [false, true] {
            let clock = Clock::new();
            let mut engine = bluetooth_run(&clock);
            let mut sent = Vec::new();
            if ran {
                sent.extend(scans(&engine.handle(state(BT, SourceState::Running), clock.at(1))));
            }
            sent.extend(scans(&engine.handle(state(BT, problem), clock.at(2))));
            for secs in 3..=400 {
                sent.extend(scans(&engine.handle(Event::Tick, clock.at(secs))));
            }
            // It runs again.
            sent.extend(scans(&engine.handle(state(BT, SourceState::Running), clock.at(401))));
            sent.extend(scans(&engine.handle(state(BT, problem), clock.at(402))));

            assert!(sent.is_empty(), "{problem:?}: {sent:?}");
            assert!(engine.source_scanning(BT), "{problem:?}");
            let shown = view(&engine, &clock, BT);
            assert_eq!((shown.state, shown.has_bluetooth), (problem, true));
        }
    }
}

#[test]
fn engine_restarts_wifi_alone_when_bridge_resets_and_a_source_has_bluetooth() {
    for reported in [SourceState::Running, SourceState::Refused] {
        let clock = Clock::new();
        let mut engine = bluetooth_run(&clock);
        engine.handle(state(BT, reported), clock.at(1));

        let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(2));

        assert_eq!(scans(&batch), [WIFI_ALONE], "{reported:?}");
    }
}

#[test]
fn engine_asks_for_wifi_alone_when_reconnect_finds_bluetooth_and_a_source_has_it() {
    for reported in [SourceState::Running, SourceState::Refused] {
        let clock = Clock::new();
        let mut engine = bluetooth_run(&clock);
        engine.handle(state(BT, reported), clock.at(1));

        engine.handle(disconnected("unplugged"), clock.at(2));
        engine.handle(connected(), clock.at(3));
        // Another host gave the fleet Bluetooth meanwhile: a reconnect would adopt it.
        let batch = engine.handle(scan_status(ScanMode::WifiBluetooth), clock.at(4));

        assert_eq!(scans(&batch), [WIFI_ALONE], "{reported:?}");
        let batch = engine.handle(scan_status(ScanMode::Wifi), clock.at(5));
        assert!(scans(&batch).is_empty(), "the run wants what the P4 now does");
    }
}

#[test]
fn engine_asks_for_fleet_bluetooth_when_no_source_is_named_for_it() {
    let clock = Clock::new();
    // A Bluetooth source the capture holds, and none named for the run's Bluetooth.
    let config = EngineConfig {
        auto_start: true,
        start_bluetooth: true,
        sources: sources(),
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));

    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(0));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
    let batch = engine.handle(state(BT, SourceState::Running), clock.at(1));
    assert!(scans(&batch).is_empty());
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(2));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
    assert!(!view(&engine, &clock, BT).has_bluetooth);
}

#[test]
fn engine_keeps_fleet_bluetooth_when_named_source_is_wifi() {
    let clock = Clock::new();
    let config = EngineConfig {
        auto_start: true,
        start_bluetooth: true,
        sources: sources(),
        bluetooth_source: Some(WIFI),
        ..EngineConfig::default()
    };
    let mut engine = FleetEngine::new(config, clock.at(0));
    engine.handle(connected(), clock.at(0));

    // A Wi-Fi source with the job would leave the run with no Bluetooth.
    let batch = engine.handle(scan_status(ScanMode::Stopped), clock.at(0));
    assert_eq!(scans(&batch), [HostToBridge::StartScan { bluetooth: true }]);
    let batch = engine.handle(state(WIFI, SourceState::Running), clock.at(1));
    assert!(scans(&batch).is_empty());
    assert!(!view(&engine, &clock, WIFI).has_bluetooth);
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
fn engine_says_run_scans_bluetooth_when_started_with_it() {
    let clock = Clock::new();
    let scans = |engine: &FleetEngine| {
        let snapshot = engine.snapshot(clock.at(0), StoreStats::default());
        (snapshot.scans_bluetooth, snapshot.scan)
    };
    let engine = running(&clock);
    assert!(!scans(&engine).0);

    // The planner's mode says otherwise in a run whose Bluetooth a host source has, and at the end.
    let mut engine = bluetooth_run(&clock);
    assert_eq!(scans(&engine), (true, Some(ScanMode::Wifi)));
    engine.end();
    engine.handle(Event::Command(Command::StopScan), clock.at(2));
    engine.handle(scan_status(ScanMode::Stopped), clock.at(2));
    assert_eq!(scans(&engine), (true, Some(ScanMode::Stopped)));
}

#[test]
fn engine_runs_no_bluetooth_source_when_run_is_wifi_only() {
    let clock = Clock::new();
    let config = EngineConfig { bluetooth_source: Some(BT), ..EngineConfig::default() };
    let mut engine = running_with(config, &clock);

    assert!(engine.source_scanning(WIFI));
    assert!(!engine.source_scanning(BT));
    let batch = engine.handle(state(BT, SourceState::Running), clock.at(1));
    assert!(scans(&batch).is_empty());
    assert!(!view(&engine, &clock, BT).has_bluetooth);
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

// ---------------------------------------------------------------------------
// A capture with no device: the host's own sources scan by themselves, and nothing is sent.
// ---------------------------------------------------------------------------

/// An engine driving a capture with no device, before its first tick.
fn without_device(config: EngineConfig, clock: &Clock) -> FleetEngine {
    let link = Some(HostLink::None);
    let config = EngineConfig { auto_start: true, link, sources: sources(), ..config };
    FleetEngine::new(config, clock.at(0))
}

/// Handle `event`, whose batch sends no device anything.
fn unsent(engine: &mut FleetEngine, event: Event, at: Now) -> ActionBatch {
    let batch = engine.handle(event, at);
    assert!(batch.urgent.is_empty() && batch.bulk.is_empty(), "nothing is sent: {batch:?}");
    batch
}

/// A run with no device that waits for a fix from the feed it returns.
fn waiting_without_device(clock: &Clock) -> (FleetEngine, FixFeed) {
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let position = PositionChain::new(vec![Tier::fixes(feed.clone())], DEFAULT_MAX_AGE);
    let config = EngineConfig { wait_for_fix: true, position, ..EngineConfig::default() };
    (without_device(config, clock), feed)
}

/// Whether the run shows that it waits for a fix.
fn awaits_fix(engine: &FleetEngine, at: Now) -> bool {
    engine.snapshot(at, StoreStats::default()).awaiting_fix
}

#[test]
fn engine_scans_sources_from_first_tick_when_run_has_no_device() {
    let clock = Clock::new();
    let mut engine = without_device(EngineConfig::default(), &clock);
    assert!(!engine.source_scanning(WIFI), "nothing starts before the first tick");

    unsent(&mut engine, Event::Tick, clock.at(0));

    assert!(engine.source_scanning(WIFI));
    assert!(engine.source_scanning(CELL));
    let batch = take(&mut engine, &clock, 1, wifi(AP, b"six", -60, clock.at(1).unix_ms));
    assert_eq!(observations(&batch).len(), 1);
}

#[test]
fn engine_runs_bluetooth_source_when_run_with_no_device_is_wifi_and_bluetooth() {
    let clock = Clock::new();
    for start_bluetooth in [false, true] {
        let config =
            EngineConfig { start_bluetooth, bluetooth_source: Some(BT), ..EngineConfig::default() };
        let mut engine = without_device(config, &clock);
        unsent(&mut engine, Event::Tick, clock.at(0));
        assert!(engine.source_scanning(WIFI));
        assert_eq!(engine.source_scanning(BT), start_bluetooth);
        assert_eq!(view(&engine, &clock, BT).has_bluetooth, start_bluetooth);
    }
}

#[test]
fn engine_holds_sources_until_fix_held_when_run_has_no_device() {
    let clock = Clock::new();
    let (mut engine, feed) = waiting_without_device(&clock);
    for secs in 0..5 {
        unsent(&mut engine, Event::Tick, clock.at(secs));
    }
    assert!(!engine.source_scanning(WIFI), "no fix, no scan");
    assert!(awaits_fix(&engine, clock.at(5)));

    let from = 5;
    let held = from + FIX_WAIT.as_secs();
    for secs in from..=held {
        assert!(!engine.source_scanning(WIFI), "held for under the wait at {secs} s");
        let fix = LocationFix {
            lat: 37.7749,
            lon: -122.4194,
            alt_msl: None,
            accuracy_m: Some(5.0),
            at_ms: clock.at(secs).unix_ms,
            mock: false,
        };
        assert_eq!(feed.push(fix, clock.at(secs).unix_ms), FixPushed::Taken);
        unsent(&mut engine, Event::Tick, clock.at(secs));
    }

    assert!(engine.source_scanning(WIFI));
    assert!(!awaits_fix(&engine, clock.at(held)));
}

#[test]
fn engine_starts_sources_when_operator_starts_without_fix_and_run_has_no_device() {
    let clock = Clock::new();
    let start = || Event::Command(Command::StartWithoutFix);
    let (mut engine, _feed) = waiting_without_device(&clock);
    unsent(&mut engine, Event::Tick, clock.at(0));
    unsent(&mut engine, start(), clock.at(1));
    assert!(engine.source_scanning(WIFI), "at once");
    assert!(!awaits_fix(&engine, clock.at(1)));

    // The command can beat the first tick, which then starts the scan.
    let (mut engine, _feed) = waiting_without_device(&clock);
    unsent(&mut engine, start(), clock.at(0));
    unsent(&mut engine, Event::Tick, clock.at(0));
    assert!(engine.source_scanning(WIFI));
}

#[test]
fn engine_restarts_nothing_when_run_with_no_device_is_stopped() {
    let clock = Clock::new();
    // Stopped while scanning, and before the first tick.
    for ticked in [true, false] {
        let mut engine = without_device(EngineConfig::default(), &clock);
        if ticked {
            unsent(&mut engine, Event::Tick, clock.at(0));
        }
        unsent(&mut engine, Event::Command(Command::StopScan), clock.at(1));
        for secs in 2..60 {
            unsent(&mut engine, Event::Tick, clock.at(secs));
            assert!(!engine.source_scanning(WIFI));
        }
        unsent(&mut engine, Event::Command(Command::StartWithoutFix), clock.at(60));
        let late = take(&mut engine, &clock, 61, wifi(AP, b"six", -60, clock.at(61).unix_ms));
        assert!(observations(&late).is_empty());
    }
}

#[test]
fn engine_drops_excluded_ssid_when_run_has_no_device() {
    let clock = Clock::new();
    let excluded_ssids: IndexSet<Vec<u8>> = [b"home".to_vec()].into_iter().collect();
    let mut engine =
        without_device(EngineConfig { excluded_ssids, ..EngineConfig::default() }, &clock);
    unsent(&mut engine, Event::Tick, clock.at(0));

    let batch = take(&mut engine, &clock, 1, wifi(AP, b"home", -60, clock.at(1).unix_ms));

    assert!(observations(&batch).is_empty());
    assert_eq!(view(&engine, &clock, WIFI).excluded, 1);
}

#[test]
fn engine_sends_nothing_when_run_has_no_device() {
    // Every command a front end has, whether or not it offers it in such a run.
    let clock = Clock::new();
    let mut engine = without_device(EngineConfig::default(), &clock);
    unsent(&mut engine, Event::Tick, clock.at(0));
    for command in [
        Command::SetGpsRate(5),
        Command::SetGpsSky(true),
        Command::SetPool { pool: ChannelPool::All },
        Command::PowerCycle { slot: NodeBoard::Carrier14.slots().next().expect("a slot") },
        Command::SetWardriveEsp(true),
        Command::SetSdLog(true),
        Command::FormatSd,
        Command::OpenPairing,
        Command::ClearBonds,
        Command::StartWithoutFix,
        Command::StopScan,
    ] {
        unsent(&mut engine, Event::Command(command), clock.at(1));
    }
    // Past the status poll's interval.
    unsent(&mut engine, Event::Tick, clock.at(30));
}

#[test]
fn engine_writes_no_fleet_source_row_when_run_has_no_device() {
    let clock = Clock::new();
    let mut engine = without_device(EngineConfig::default(), &clock);
    let mut rows = Vec::new();
    for event in [
        Event::Tick,
        state(WIFI, SourceState::Running),
        drained(WIFI, vec![wifi(AP, b"six", -60, clock.at(1).unix_ms)]),
        Event::HostSample(HostSample::default()),
        Event::Command(Command::StopScan),
    ] {
        let batch = unsent(&mut engine, event, clock.at(1));
        rows.extend(source_rows(&batch).into_iter().map(|row| row.id));
    }
    assert_eq!(rows, [WIFI, WIFI], "its first event, and the host sample's resend");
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
    let sim = SimSources::spawn(SourceId(2), SourceId(3), SourceId(4), 7);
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
    assert!(bluetooth.expect("the Bluetooth source is shown").has_bluetooth);
    let snapshot = snapshot_rx.borrow().clone();
    assert_eq!((snapshot.scan, snapshot.ble_slot), (Some(ScanMode::Wifi), None));
    stop_tx.send(()).expect("the capture is still running");
    capture.await.expect("the capture task should not panic");
    assert!(!*sim.wifi.scanning().borrow(), "the sources stop with the capture");
    let ended_in: Vec<_> = snapshot_rx.borrow().sources.iter().map(|source| source.state).collect();
    assert_eq!(ended_in, [SourceState::Running; 3], "the last snapshot says how they fared");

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
    let (cells, techs, test_network): (i64, i64, bool) = conn
        .query_row(
            "SELECT COUNT(*), COUNT(DISTINCT tech), MIN(mcc = '001' AND mnc = '01')
             FROM cell_observation WHERE source = 4",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("the cell source's rows");
    assert!(cells > 0 && techs > 1, "{cells} sightings over {techs} technologies");
    assert!(test_network, "every simulated cell is on the test network");
    let kinds: Vec<String> = conn
        .prepare("SELECT kind FROM source WHERE id IN (2, 3, 4) ORDER BY id")
        .expect("the source rows")
        .query_map([], |r| r.get(0))
        .expect("the source rows")
        .collect::<Result<_, _>>()
        .expect("the source rows");
    assert_eq!(kinds, ["sim", "sim", "sim"]);
}

#[tokio::test(start_paused = true)]
async fn drive_ends_at_once_when_stopped_with_no_link() {
    // Nobody to tell, so none of the wait for a device's answer. The loop runs on its timers until
    // then: a link branch that completed would have ended the capture as a closed link does.
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = SightingFeed::new(info(WIFI, SourceRadio::Wifi));
    let config = EngineConfig {
        auto_start: true,
        link: Some(HostLink::None),
        sources: vec![feed.info()],
        ..EngineConfig::default()
    };
    let (store, engine, snapshot_tx, snapshot_rx) = capture(dir.path(), config);
    let (stop_tx, stop_rx) = oneshot::channel();
    let (_command_tx, command_rx) = tokio::sync::mpsc::channel(4);
    let feeds = vec![feed.clone()];
    let none = None::<&mut LinkHandle>;
    let capture = tokio::spawn(async move {
        drive(none, None, store, engine, snapshot_tx, command_rx, stop_rx, None, None, feeds).await
    });
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(!capture.is_finished(), "it runs until it is stopped");
    assert!(*feed.scanning().borrow());
    assert_eq!(snapshot_rx.borrow().link_error, None);

    let asked = tokio::time::Instant::now();
    stop_tx.send(()).expect("the capture is still running");
    let ended = capture.await.expect("the capture task should not panic");

    assert_eq!(asked.elapsed(), Duration::ZERO, "it waits for no answer");
    assert_eq!(ended.reason, None);
    assert!(!*feed.scanning().borrow(), "the source stops with the capture");
    let conn = open_readonly(&dir.path().join("wartui.db")).expect("reopening the capture");
    let ended: Option<i64> =
        conn.query_row("SELECT ended_at FROM capture", [], |r| r.get(0)).expect("capture row");
    assert!(ended.is_some());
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

/// The LTE cell most tests below hear.
fn tower() -> CellId {
    CellId::new(CellTech::Lte, "001", "01", 1_234, 56_789).expect("a full identity")
}

/// A sighting of `cell` at `dbm`, its operator unnamed.
fn cell_heard(cell: CellId, dbm: i16, heard_at_ms: i64) -> Sighting {
    Sighting::Cell { heard_at_ms, cell, arfcn: Some(5_110), operator: None, dbm }
}

/// `sighting` from the cell source, taken at `secs`: the cell rows it records.
fn take_cell(
    engine: &mut FleetEngine,
    clock: &Clock,
    secs: u64,
    sighting: Sighting,
) -> Vec<CellObservation> {
    let batch = engine.handle(drained(CELL, vec![sighting]), clock.at(secs));
    batch
        .records
        .into_iter()
        .filter_map(|record| match record {
            Record::Cell(cell) => Some(cell),
            _ => None,
        })
        .collect()
}

#[test]
fn engine_records_cell_once_when_heard_twice_within_a_minute() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    // Heard two seconds before the engine takes it: the row carries the moment it was heard.
    let sighting = Sighting::Cell {
        heard_at_ms: clock.at(1).unix_ms,
        cell: tower(),
        arfcn: Some(5_110),
        operator: OperatorName::new("Test Net"),
        dbm: -95,
    };
    let first = take_cell(&mut engine, &clock, 3, sighting);
    let [row] = first.as_slice() else { panic!("{first:?}") };
    assert_eq!((row.source, row.cell, row.rx_at_ms), (CELL, tower(), clock.at(1).unix_ms));
    assert_eq!((row.arfcn, row.dbm), (Some(5_110), -95));
    assert_eq!(row.operator.as_ref().map(OperatorName::as_str), Some("Test Net"));

    let again = take_cell(&mut engine, &clock, 62, cell_heard(tower(), -95, clock.at(62).unix_ms));
    assert_eq!(again, []);
    let shown = view(&engine, &clock, CELL);
    assert_eq!((shown.recorded, shown.deduplicated), (1, 1));
    let later = take_cell(&mut engine, &clock, 63, cell_heard(tower(), -95, clock.at(63).unix_ms));
    assert_eq!(later.len(), 1, "a minute after the last recorded");
}

#[test]
fn engine_records_no_cell_sooner_when_only_its_operator_is_new() {
    // The name is the network's, and the export takes one from anywhere in the window.
    let clock = Clock::new();
    let mut engine = running(&clock);
    take_cell(&mut engine, &clock, 1, cell_heard(tower(), -95, clock.at(1).unix_ms));
    let named = Sighting::Cell {
        heard_at_ms: clock.at(2).unix_ms,
        cell: tower(),
        arfcn: None,
        operator: OperatorName::new("Test Net"),
        dbm: -95,
    };
    assert_eq!(take_cell(&mut engine, &clock, 2, named), []);
}

#[test]
fn engine_records_cell_again_when_one_db_stronger() {
    let clock = Clock::new();
    let mut engine = running(&clock);
    let mut at = |secs, dbm| {
        let sighting = cell_heard(tower(), dbm, clock.at(secs).unix_ms);
        take_cell(&mut engine, &clock, secs, sighting).len()
    };
    assert_eq!(at(1, -95), 1);
    assert_eq!(at(2, -95), 0, "equal strength is a repeat");
    assert_eq!(at(3, -96), 0, "weaker");
    assert_eq!(at(4, -94), 1, "1 dB is the margin");
    assert_eq!(at(5, -94), 0, "the baseline rose with the row");
    assert_eq!(at(6, -95), 0, "back to an earlier strength");
    assert_eq!(at(7, -93), 1, "1 dB above the new baseline");
}

#[test]
fn engine_records_cell_again_when_first_placed_in_window() {
    let clock = Clock::new();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let position = PositionChain::new(vec![Tier::fixes(feed.clone())], DEFAULT_MAX_AGE);
    let mut engine = running_with(EngineConfig { position, ..EngineConfig::default() }, &clock);
    let mut at = |secs| {
        let sighting = cell_heard(tower(), -95, clock.at(secs).unix_ms);
        take_cell(&mut engine, &clock, secs, sighting)
    };
    assert!(!at(1)[0].fix.is_located());

    let fix = LocationFix {
        lat: 37.7749,
        lon: -122.4194,
        alt_msl: None,
        accuracy_m: Some(5.0),
        at_ms: clock.at(2).unix_ms,
        mock: false,
    };
    assert_eq!(feed.push(fix, clock.at(2).unix_ms), FixPushed::Taken);
    let placed = at(2);
    assert_eq!(placed.len(), 1, "the first placed sighting of the window");
    assert_eq!(placed[0].fix.source, PositionSource::Platform);
    assert_eq!(at(3), [], "one placed sighting is kept already");
}

#[test]
fn engine_keeps_cells_apart_when_only_technology_differs() {
    // And when only a leading zero of the MNC does.
    let clock = Clock::new();
    let mut engine = running(&clock);
    let cells = [
        (CellTech::Gsm, "01"),
        (CellTech::Wcdma, "01"),
        (CellTech::Lte, "01"),
        (CellTech::Nr, "01"),
        (CellTech::Lte, "001"),
    ];
    for (tech, mnc) in cells {
        let cell = CellId::new(tech, "001", mnc, 1_234, 567).expect("a full identity");
        let rows = take_cell(&mut engine, &clock, 1, cell_heard(cell, -95, clock.at(1).unix_ms));
        assert_eq!(rows.len(), 1, "{tech:?} {mnc}");
    }
    assert_eq!(engine.snapshot(clock.at(1), StoreStats::default()).unique_cells, 5);
}

#[test]
fn engine_records_cells_when_run_is_wifi_alone() {
    let clock = Clock::new();
    for start_bluetooth in [false, true] {
        let config = EngineConfig { start_bluetooth, ..EngineConfig::default() };
        let mut engine = running_with(config, &clock);
        assert!(engine.source_scanning(CELL), "Bluetooth {start_bluetooth}");
        let sighting = cell_heard(tower(), -95, clock.at(1).unix_ms);
        assert_eq!(take_cell(&mut engine, &clock, 1, sighting).len(), 1);

        engine.handle(Event::Command(Command::StopScan), clock.at(100));
        let sighting = cell_heard(tower(), -95, clock.at(100).unix_ms);
        assert_eq!(take_cell(&mut engine, &clock, 100, sighting), [], "nor after the stop");
    }
}

#[test]
fn engine_leaves_wifi_and_ble_counts_alone_when_cell_heard() {
    let clock = Clock::new();
    // An excluded SSID never matches an operator's name.
    let excluded_ssids: IndexSet<Vec<u8>> = [b"Test Net".to_vec()].into_iter().collect();
    let mut engine =
        running_with(EngineConfig { excluded_ssids, ..EngineConfig::default() }, &clock);
    let sighting = Sighting::Cell {
        heard_at_ms: clock.at(1).unix_ms,
        cell: tower(),
        arfcn: Some(1),
        operator: OperatorName::new("Test Net"),
        dbm: -95,
    };
    assert_eq!(take_cell(&mut engine, &clock, 1, sighting).len(), 1);

    let shown = engine.snapshot(clock.at(1), StoreStats::default());
    let counts = shown.counters;
    assert_eq!((counts.cell_observations, shown.unique_cells), (1, 1));
    assert_eq!((counts.observations, counts.wifi_observations, counts.ble_observations), (0, 0, 0));
    let bands = shown.unique_wifi_aps_by_band;
    assert_eq!((shown.unique_wifi_aps, shown.unique_ble_aps), (0, 0));
    assert_eq!((bands.ghz2_4, bands.ghz5, bands.ghz6), (0, 0, 0));
    assert!(shown.wifi_by_channel.iter().all(|&count| count == 0));
}

#[test]
fn sighting_prints_no_identity_when_debugged() {
    let sighting = Sighting::Cell {
        heard_at_ms: 0,
        cell: CellId::new(CellTech::Nr, "001", "01", 12_345, 6_789_012).expect("full"),
        arfcn: None,
        operator: OperatorName::new("Example Mobile"),
        dbm: -95,
    };
    let event = drained(CELL, vec![sighting.clone()]);
    for text in [format!("{sighting:?}"), format!("{sighting:#?}"), format!("{event:?}")] {
        for part in ["001", "01", "12345", "6789012", "Example"] {
            assert!(!text.contains(part), "{part} in {text}");
        }
    }
}
