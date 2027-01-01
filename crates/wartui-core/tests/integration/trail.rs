//! A capture's trail, read back from a store written through `Store`.
//!
//! Every place is meters north of a made-up origin at 0° 0°, and every address is a synthetic,
//! locally-administered one.

use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use wartui_core::position::{Fix, PositionSource};
use wartui_core::record::{Observation, Origin, Record, SourceId};
use wartui_core::store::{CaptureInfo, Store, StoreConfig, open_readonly};
use wartui_core::trail::{self, Heat, TrailBuilder, TrailPoint, TrailRules, TrailSegment};
use wartui_proto::bus::{RecordKind, Security, Slot};
use wartui_proto::mac::Mac;

const EPOCH_MS: i64 = 1_777_642_477_000;
const SLOT: Slot = Slot::new(0, 0).unwrap();
/// Degrees of latitude in a meter, on the trail's own sphere.
const DEG_PER_M: f64 = 1.0 / (6_371_000.0 * std::f64::consts::PI / 180.0);
const A: Mac = [0x02, 0x00, 0x00, 0x00, 0x00, 0x0A];
const B: Mac = [0x02, 0x00, 0x00, 0x00, 0x00, 0x0B];

/// A synthetic access point for `n`.
fn ap(n: u16) -> Mac {
    let [hi, lo] = n.to_be_bytes();
    [0x02, 0x00, 0x00, 0x01, hi, lo]
}

/// The place `north_m` meters north of the origin.
fn north(north_m: f64) -> TrailPoint {
    TrailPoint { lat: north_m * DEG_PER_M, lon: 0.0 }
}

fn sighting(kind: RecordKind, bssid: Mac, at_ms: i64, fix: Fix) -> Record {
    Record::Observation(Observation {
        rx_at_ms: EPOCH_MS + at_ms,
        origin: Origin::Node(SLOT),
        bssid,
        ssid: b"example".to_vec(),
        security: Security::Wpa2Psk,
        channel: if kind == RecordKind::Wifi { 6 } else { 0 },
        freq_mhz: (kind == RecordKind::Wifi).then_some(2437),
        rssi: -60,
        kind,
        rcoi: None,
        mfgr_id: None,
        fix,
        raw_body: Some(b"raw".to_vec()),
    })
}

/// A GPS fix `north_m` meters north of the origin, taken as the row arrived.
fn gps(at_ms: i64, north_m: f64) -> Fix {
    gps_within(at_ms, north_m, 3.0)
}

/// [`gps`], good to `accuracy_m` meters.
fn gps_within(at_ms: i64, north_m: f64, accuracy_m: f64) -> Fix {
    Fix {
        lat: Some(north(north_m).lat),
        lon: Some(0.0),
        alt: None,
        accuracy: Some(accuracy_m),
        source: PositionSource::Gps,
        at_ms: Some(EPOCH_MS + at_ms),
    }
}

/// A Wi-Fi sighting of `bssid`, `at_ms` into the capture, `north_m` meters north of the origin.
fn wifi(bssid: Mac, at_ms: i64, north_m: f64) -> Record {
    sighting(RecordKind::Wifi, bssid, at_ms, gps(at_ms, north_m))
}

/// A drive north at 10 m a second, one row a second, row `i` hearing `bssid(i)`. The first segment
/// is rows 0 to 10, which reach 100 m, and each after it ten rows.
fn drive(rows: i64, bssid: impl Fn(i64) -> Mac) -> Vec<Record> {
    (0..rows).map(|i| wifi(bssid(i), i * 1000, i as f64 * 10.0)).collect()
}

fn store_at(path: &Path) -> Store {
    let mut config = StoreConfig::new(path);
    config.batch_rows = 8;
    config.batch_interval = Duration::from_millis(10);
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    Store::create(&config, &info, EPOCH_MS).expect("creating the store")
}

/// The trail of a finished capture holding `records`, read in one go.
fn trail_of(records: Vec<Record>) -> TrailBuilder {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let store = store_at(&path);
    assert_eq!(store.submit(records), 0, "nothing should have been dropped");
    store.close();
    let conn = open_readonly(&path).expect("reopening read-only");
    let mut trail = TrailBuilder::new(TrailRules::default());
    trail::read(&conn, &mut trail).expect("reading the trail");
    trail
}

/// Block until the capture holds `rows` sightings, or fail.
fn wait_for_rows(conn: &Connection, rows: i64) {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let held: i64 = conn
            .query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0))
            .expect("counting rows");
        if held == rows {
            return;
        }
        assert!(Instant::now() < until, "waited for {rows} rows, have {held}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn open(trail: &TrailBuilder) -> TrailSegment {
    trail.open().expect("an open segment")
}

#[test]
fn trail_counts_an_ap_as_heard_on_each_segment_when_sighted_on_two() {
    // A on every row of two segments, B once on the first.
    let trail = trail_of(drive(15, |i| if i == 5 { B } else { A }));
    assert_eq!(trail.closed().len(), 1);
    assert_eq!(trail.closed()[0].heard_aps, 2);
    assert_eq!(open(&trail).heard_aps, 1);
}

#[test]
fn trail_estimates_total_aps_once_when_an_ap_is_heard_on_two_segments() {
    let trail = trail_of(drive(15, |i| if i == 5 { B } else { A }));
    assert_eq!(trail.closed()[0].heard_aps + open(&trail).heard_aps, 3);
    assert_eq!(trail.total_aps(), 2);
}

#[test]
fn trail_skips_a_row_when_it_has_no_position() {
    let trail = trail_of(vec![
        wifi(A, 0, 0.0),
        sighting(RecordKind::Wifi, B, 1000, Fix::none()),
        wifi(A, 2000, 10.0),
    ]);
    let segment = open(&trail);
    assert_eq!(segment.points, vec![north(0.0), north(10.0)]);
    assert_eq!(segment.heard_aps, 1);
    assert_eq!(trail.total_aps(), 1);
    assert_eq!(trail.last_id(), 3);
}

#[test]
fn trail_skips_a_row_when_it_is_bluetooth() {
    // The Bluetooth rows are placed elsewhere and would bridge the gap if they reset its clock.
    let trail = trail_of(vec![
        wifi(A, 0, 0.0),
        sighting(RecordKind::Ble, B, 5_000, gps(5_000, 50.0)),
        sighting(RecordKind::Ble, B, 12_000, gps(12_000, 50.0)),
        wifi(A, 20_000, 0.0),
    ]);
    assert_eq!(trail.closed().len(), 1);
    let first = &trail.closed()[0];
    assert_eq!(first.points, vec![north(0.0)]);
    assert_eq!(first.heard_aps, 1);
    assert_eq!(first.ended_ms, EPOCH_MS);
    assert!(!open(&trail).joins_previous);
    assert_eq!(trail.total_aps(), 1);
    assert_eq!(trail.last_id(), 4);
}

#[test]
fn trail_cuts_a_segment_when_the_path_passes_its_length() {
    let trail = trail_of(drive(12, |_| A));
    assert_eq!(trail.closed().len(), 1);
    let first = &trail.closed()[0];
    assert_eq!(first.points.len(), 11);
    assert_eq!(first.points.last(), Some(&north(100.0)));
    assert_eq!(first.ended_ms, EPOCH_MS + 10_000);
    assert_eq!(open(&trail).started_ms, EPOCH_MS + 11_000);
}

#[test]
fn trail_cuts_a_segment_when_the_fix_holds_still_past_its_time() {
    // A fix wandering a meter or two, one row every 5 s: the row at 30 s cuts.
    let wander = [0.0, 1.5, -1.0, 2.0, 0.5, -1.5, 1.0];
    let records = wander.iter().zip(0..).map(|(&m, i)| wifi(A, i * 5_000, m)).collect();
    let trail = trail_of(records);
    assert_eq!(trail.closed().len(), 1);
    let first = &trail.closed()[0];
    assert_eq!(first.points, vec![north(0.0)]);
    assert_eq!((first.started_ms, first.ended_ms), (EPOCH_MS, EPOCH_MS + 25_000));
    let rest = open(&trail);
    assert!(rest.joins_previous);
    assert_eq!(rest.started_ms, EPOCH_MS + 30_000);
}

#[test]
fn trail_breaks_the_line_when_fixes_are_a_gap_apart() {
    // 10 s exactly is no gap; 10.001 s after that is.
    let trail = trail_of(vec![wifi(A, 0, 0.0), wifi(A, 10_000, 0.0), wifi(A, 20_001, 0.0)]);
    assert_eq!(trail.closed().len(), 1);
    assert_eq!(trail.closed()[0].ended_ms, EPOCH_MS + 10_000);
    let rest = open(&trail);
    assert!(!rest.joins_previous);
    assert_eq!(rest.seq, 2);
    assert_eq!(rest.points, vec![north(0.0)]);
}

#[test]
fn trail_breaks_the_line_when_the_clock_steps_back_past_the_gap() {
    // 11 s back, as after an NTP step: a break, not a segment that never cuts by time.
    let trail = trail_of(vec![wifi(A, 0, 0.0), wifi(A, 1_000, 10.0), wifi(A, -10_000, 20.0)]);
    assert_eq!(trail.closed().len(), 1);
    assert_eq!(trail.closed()[0].ended_ms, EPOCH_MS + 1_000);
    let rest = open(&trail);
    assert!(!rest.joins_previous);
    assert_eq!((rest.started_ms, rest.ended_ms), (EPOCH_MS - 10_000, EPOCH_MS - 10_000));
    assert_eq!(rest.points, vec![north(20.0)]);
}

#[test]
fn trail_continues_a_segment_when_the_clock_steps_back_a_little() {
    // 10 s back exactly is no gap, and the segment's end stays at its latest row.
    let trail = trail_of(vec![wifi(A, 0, 0.0), wifi(A, 8_000, 10.0), wifi(A, -2_000, 20.0)]);
    assert!(trail.closed().is_empty());
    let segment = open(&trail);
    assert_eq!(segment.points, vec![north(0.0), north(10.0), north(20.0)]);
    assert_eq!((segment.started_ms, segment.ended_ms), (EPOCH_MS, EPOCH_MS + 8_000));
}

/// `record` as a phone heard it.
fn from_phone(record: Record) -> Record {
    let Record::Observation(seen) = record else { unreachable!() };
    Record::Observation(Observation { origin: Origin::Host(SourceId(2)), raw_body: None, ..seen })
}

#[test]
fn trail_resumes_at_once_when_the_clock_steps_back_under_nodes() {
    // A minute's drive whose clock goes back 25 s at its 30th second, less than a phone's row may
    // be late. Alone, then with a phone's rows 3 s late by the clock as it is at each.
    let at_ms = |secs: i64| secs * 1_000 - if secs >= 30 { 25_000 } else { 0 };
    let nodes: Vec<_> = (0..60).map(|secs| wifi(A, at_ms(secs), secs as f64 * 10.0)).collect();
    let late = |secs: i64| from_phone(wifi(B, at_ms(secs) - 3_000, secs as f64 * 10.0 - 30.0));
    let mixed = nodes.iter().cloned().zip(0i64..).flat_map(|(row, secs)| [row, late(secs)]);

    for records in [nodes.clone(), mixed.collect()] {
        let trail = trail_of(records);
        let segments: Vec<_> = trail.closed().iter().cloned().chain(trail.open()).collect();

        let breaks: Vec<_> = segments[1..].iter().filter(|s| !s.joins_previous).collect();
        assert_eq!(breaks.len(), 1);
        assert_eq!(breaks[0].started_ms, EPOCH_MS + 5_000, "at the first row after the step");
        assert_eq!(breaks[0].points[0], north(300.0));
        // Every row's place, each segment's carried point aside.
        let drawn: Vec<_> = segments
            .iter()
            .flat_map(|s| s.points.iter().skip(usize::from(s.joins_previous)).copied())
            .collect();
        assert_eq!(drawn, (0..60).map(|secs| north(f64::from(secs) * 10.0)).collect::<Vec<_>>());
    }
}

#[test]
fn trail_breaks_the_line_when_a_phones_row_is_further_back_than_a_late_one() {
    // 30.001 s back follows a clock stepped back, where a late row is at most 30 s back.
    let rows = [wifi(A, 0, 0.0), wifi(A, 1_000, 10.0), wifi(A, -29_001, 20.0)];
    let trail = trail_of(rows.map(from_phone).to_vec());
    assert_eq!(trail.closed().len(), 1);
    assert_eq!(trail.closed()[0].ended_ms, EPOCH_MS + 1_000);
    let rest = open(&trail);
    assert!(!rest.joins_previous);
    assert_eq!((rest.started_ms, rest.ended_ms), (EPOCH_MS - 29_001, EPOCH_MS - 29_001));
    assert_eq!(rest.points, vec![north(20.0)]);
}

#[test]
fn trail_holds_the_line_still_when_a_phones_row_is_late() {
    // 30 s back exactly is late. With no node, so is every row after a clock stepped back that far,
    // and the line goes on once it catches up. A row at the last one's own time is not behind it.
    let rows =
        [wifi(A, 0, 0.0), wifi(A, 8_000, 10.0), wifi(B, -22_000, 20.0), wifi(A, 8_000, 30.0)];
    let trail = trail_of(rows.map(from_phone).to_vec());
    assert!(trail.closed().is_empty());
    let segment = open(&trail);
    assert_eq!(segment.points, vec![north(0.0), north(10.0), north(30.0)]);
    assert_eq!((segment.started_ms, segment.ended_ms), (EPOCH_MS, EPOCH_MS + 8_000));
    assert_eq!(segment.heard_aps, 2);
}

#[test]
fn trail_draws_the_nodes_line_when_a_phones_late_rows_come_between() {
    // Three and a half minutes' drive, with a phone's scan handed over every 7 s: three results,
    // the first heard 30 s before, further back than any cut or gap.
    let nodes = drive(200, |_| A);
    let mut mixed = Vec::new();
    let mut phones = 0u16;
    for (row, secs) in nodes.iter().cloned().zip(0i64..) {
        mixed.push(row);
        if secs >= 30 && secs % 7 == 0 {
            for late_ms in [30_000, 6_400, 100] {
                phones += 1;
                let heard_ms = secs * 1_000 - late_ms;
                mixed.push(from_phone(wifi(ap(phones), heard_ms, heard_ms as f64 / 100.0)));
            }
        }
    }
    let (alone, mixed) = (trail_of(nodes), trail_of(mixed));

    let line = |trail: &TrailBuilder| -> Vec<_> {
        let segments = trail.closed().iter().cloned().chain(trail.open());
        segments.map(|s| (s.seq, s.points, s.started_ms, s.ended_ms, s.joins_previous)).collect()
    };
    assert!(alone.closed().len() > 10);
    assert_eq!(line(&mixed), line(&alone));
    // Each of the phone's networks is counted, once.
    let heard = |trail: &TrailBuilder| -> u32 {
        trail.closed().iter().chain(&trail.open()).map(|segment| segment.heard_aps).sum()
    };
    assert_eq!(heard(&mixed), heard(&alone) + u32::from(phones));
}

#[test]
fn trail_keeps_one_point_when_a_parked_fix_wanders_within_its_accuracy() {
    // A phone fix good to 20 m, wandering up to 15 m either way, one row a second for 25 s.
    let wander = [0.0, 15.0, -15.0, 10.0, -12.0, 6.0, -8.0, 14.0, -3.0];
    let records = (0..26)
        .map(|i| {
            let at_ms = i * 1_000;
            let fix = gps_within(at_ms, wander[i as usize % wander.len()], 20.0);
            sighting(RecordKind::Wifi, A, at_ms, fix)
        })
        .collect();
    let trail = trail_of(records);
    assert!(trail.closed().is_empty());
    let segment = open(&trail);
    assert_eq!(segment.points, vec![north(0.0)]);
    assert_eq!((segment.started_ms, segment.ended_ms), (EPOCH_MS, EPOCH_MS + 25_000));
}

#[test]
fn trail_breaks_the_line_when_a_fix_jumps() {
    let trail = trail_of(vec![wifi(A, 0, 0.0), wifi(A, 1_000, 10.0), wifi(A, 2_000, 310.0)]);
    assert_eq!(trail.closed().len(), 1);
    assert_eq!(trail.closed()[0].points, vec![north(0.0), north(10.0)]);
    let rest = open(&trail);
    assert!(!rest.joins_previous);
    assert_eq!(rest.points, vec![north(310.0)]);
}

#[test]
fn trail_counts_the_cutting_row_on_the_next_segment_when_a_cut_falls() {
    // Row 11 finds the first segment at 100 m.
    let trail = trail_of(drive(12, |i| if i == 11 { B } else { A }));
    assert_eq!(trail.closed()[0].heard_aps, 1);
    let rest = open(&trail);
    assert_eq!(rest.heard_aps, 1);
    assert_eq!(rest.points, vec![north(100.0), north(110.0)]);
}

#[test]
fn trail_cuts_by_time_when_position_is_static() {
    let fix = Fix {
        lat: Some(north(0.0).lat),
        lon: Some(0.0),
        alt: None,
        accuracy: None,
        source: PositionSource::Static,
        at_ms: None,
    };
    let records = (0..20).map(|i| sighting(RecordKind::Wifi, A, i * 5_000, fix)).collect();
    let trail = trail_of(records);
    // Segments open at 0, 30, 60 and 90 s.
    assert_eq!(trail.closed().len(), 3);
    for segment in trail.closed() {
        assert_eq!(segment.points, vec![north(0.0)]);
        assert_eq!(segment.ended_ms - segment.started_ms, 25_000);
    }
    let rest = open(&trail);
    assert_eq!(rest.seq, 4);
    assert_eq!(rest.points, vec![north(0.0)]);
}

#[test]
fn trail_counts_no_network_when_bssid_is_multicast() {
    let multicast = [0x03, 0x00, 0x00, 0x00, 0x00, 0x01];
    let trail = trail_of(vec![
        wifi(multicast, 0, 0.0),
        wifi([0; 6], 1_000, 10.0),
        wifi([0xFF; 6], 2_000, 20.0),
    ]);
    let segment = open(&trail);
    assert_eq!(segment.points, vec![north(0.0), north(10.0), north(20.0)]);
    assert_eq!(segment.heard_aps, 0);
    assert_eq!(segment.heat, Heat::Zero);
    assert_eq!(trail.total_aps(), 0);
}

#[test]
fn trail_joins_segments_when_the_drive_is_unbroken() {
    let trail = trail_of(drive(25, |_| A));
    let [first, second] = trail.closed() else { panic!("two closed: {:?}", trail.closed()) };
    let third = open(&trail);
    assert_eq!((first.seq, second.seq, third.seq), (1, 2, 3));
    assert!(!first.joins_previous);
    assert!(second.joins_previous && third.joins_previous);
    assert_eq!(second.points.first(), first.points.last());
    assert_eq!(third.points.first(), second.points.last());
}

#[test]
fn trail_buckets_heat_when_counts_cross_a_threshold() {
    use Heat::{Dense, Few, Many, Several, Zero};
    // A burst of `count` networks in one place each, 20 s apart, so each is its own segment.
    let counts = [0u16, 1, 9, 10, 29, 30, 79, 80];
    let mut records = Vec::new();
    for (k, &count) in (0i64..).zip(&counts) {
        let at_ms = k * 20_000;
        records.push(wifi([0; 6], at_ms, 0.0));
        records.extend((0..count).map(|n| wifi(ap(n), at_ms, 0.0)));
    }
    let trail = trail_of(records);
    let segments: Vec<TrailSegment> = trail.closed().iter().cloned().chain(trail.open()).collect();
    let heard: Vec<u32> = segments.iter().map(|s| s.heard_aps).collect();
    assert_eq!(heard, counts.map(u32::from));
    let heat: Vec<Heat> = segments.iter().map(|s| s.heat).collect();
    assert_eq!(heat, [Zero, Few, Few, Several, Several, Many, Many, Dense]);
    assert_eq!(trail::legend(&TrailRules::default()), [1, 10, 30, 80]);
}

#[test]
fn trail_reads_only_new_rows_when_read_again_during_a_capture() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let store = store_at(&path);
    let conn = open_readonly(&path).expect("read-only beside the writer");
    let mut trail = TrailBuilder::new(TrailRules::default());
    let records = drive(8, |_| A);

    assert_eq!(store.submit(records[..5].to_vec()), 0);
    wait_for_rows(&conn, 5);
    assert_eq!(trail::read(&conn, &mut trail).expect("first read"), 5);
    assert_eq!(trail.last_id(), 5);

    assert_eq!(store.submit(records[5..].to_vec()), 0);
    wait_for_rows(&conn, 8);
    assert_eq!(trail::read(&conn, &mut trail).expect("second read"), 3);
    assert_eq!(trail.last_id(), 8);
    assert_eq!(trail::read(&conn, &mut trail).expect("third read"), 0);
    assert_eq!(open(&trail).points.len(), 8);
    store.close();
}

#[test]
fn trail_equals_a_full_read_when_built_in_steps() {
    // A drive over several cuts, a break, and rows the trail skips, among them.
    let mut records = drive(40, |i| ap(u16::try_from(i % 7).expect("small")));
    records.push(sighting(RecordKind::Ble, B, 41_000, gps(41_000, 400.0)));
    records.push(sighting(RecordKind::Wifi, B, 42_000, Fix::none()));
    records.extend((0..30).map(|i| wifi(ap(i % 11), 60_000 + i64::from(i) * 1000, 900.0)));

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("wartui.db");
    let store = store_at(&path);
    let conn = open_readonly(&path).expect("read-only beside the writer");
    let mut stepped = TrailBuilder::new(TrailRules::default());
    let mut held = 0;
    for chunk in records.chunks(7) {
        assert_eq!(store.submit(chunk.to_vec()), 0);
        held += chunk.len() as i64;
        wait_for_rows(&conn, held);
        trail::read(&conn, &mut stepped).expect("a step");
    }
    store.close();

    let mut whole = TrailBuilder::new(TrailRules::default());
    let read = trail::read(&conn, &mut whole).expect("the whole capture");
    assert_eq!(read, records.len() as u64);
    assert_eq!(stepped.closed(), whole.closed());
    assert_eq!(stepped.open(), whole.open());
    assert_eq!(stepped.last_id(), whole.last_id());
    assert_eq!(stepped.total_aps(), whole.total_aps());
    assert!(whole.closed().len() >= 4, "{} closed", whole.closed().len());
}
