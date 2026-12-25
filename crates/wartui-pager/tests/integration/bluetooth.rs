//! The Pager's Bluetooth source over either link: what `blue5` hears against a fake daemon, stepped
//! on a clock the test invents, and the listening beside the link against a radio the test plays.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::watch;
use wartui_central::{Advert, ListenState};
use wartui_core::record::{SourceKind, SourceRadio};
use wartui_core::source::{DEFAULT_MAX_AGE, Sighting, SightingFeed, SourceState};
use wartui_pager::source::blue5::{Blue5, Heard, NAME_MAX, Page, Poller, STATUS, devices_path};
use wartui_pager::source::bluetooth::{Beside, Hear};
use wartui_pager::source::window::{FORGET_AFTER_S, MAX_PAGES};
use wartui_pager::source::{
    Answer, CHECK_EVERY, Daemon, PAGER_BLUETOOTH, PagerBluetooth, REPORT_EVERY,
};

use crate::common::streets::logged;
use crate::source::FakeDaemon;

/// The daemon's clock at the first page, in Unix seconds.
const T: i64 = 1_797_524_648;

/// Synthetic addresses.
const A: &str = "02:00:5E:10:44:C0";
const B: &str = "02:00:5E:10:44:C1";
const C: &str = "02:00:5E:10:44:C2";
const D: &str = "02:00:5E:10:44:C3";
const A_MAC: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
const B_MAC: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC1];

/// A device last heard at `last_seen`, with what the daemon gives every one.
fn device(mac: &str, kind: &str, packets: u64, last_seen: i64) -> Value {
    json!({
        "mac": mac,
        "type": kind,
        "rssi": -71,
        "packets": packets,
        "first_seen": T - 600,
        "last_seen": last_seen,
        "tx_power": null,
        "services": [],
    })
}

/// `device` with `key` set to `value`.
fn with(mut device: Value, key: &str, value: Value) -> Value {
    device[key] = value;
    device
}

fn page_json(page: u32, pages: u32, time: i64, devices: Vec<Value>) -> Value {
    json!({ "page": page, "pagesize": 100, "pages": pages, "total": 173, "time": time,
            "devices": devices })
}

fn page(page: u32, pages: u32, time: i64, devices: Vec<Value>) -> Page {
    serde_json::from_value(page_json(page, pages, time, devices)).expect("a page")
}

fn status(running: bool, adapter: &str, le_scan: bool) -> Value {
    json!({ "running": running, "adapter": adapter, "le_scan": le_scan, "hci": 0,
            "classic": true, "extended": false, "devices": 173 })
}

/// The address and name of each sighting.
fn heard(sightings: &[Sighting]) -> Vec<([u8; 6], Vec<u8>)> {
    sightings
        .iter()
        .map(|sighting| match sighting {
            Sighting::Bluetooth { address, name, .. } => (*address, name.clone()),
            Sighting::Wifi { .. } => panic!("a Bluetooth sighting"),
        })
        .collect()
}

#[test]
fn blue5_reads_name_company_and_signal_when_a_device_has_them() {
    let named = with(device(A, "LE-R", 3, T), "name", json!("tag"));
    let taken = Heard::new().take(&page(0, 1, T, vec![with(named, "company", json!(76))]));
    let expected = Sighting::Bluetooth {
        heard_at_ms: T * 1000,
        address: A_MAC,
        name: b"tag".to_vec(),
        rssi: -71,
        mfgr_id: Some(76),
    };
    assert_eq!(taken, [expected]);
}

#[test]
fn blue5_keeps_the_page_when_a_company_is_no_identifier() {
    let cases = [
        (json!(0), Some(0)),
        (json!(65_535), Some(65_535)),
        (json!(65_536), None),
        (json!(-1), None),
        (json!(1.5), None),
        (json!("Example Corp"), None),
        (Value::Null, None),
    ];
    for (company, id) in cases {
        let devices = vec![with(device(A, "LE-P", 1, T), "company", company.clone())];
        let taken = Heard::new().take(&page(0, 1, T, devices));
        let [Sighting::Bluetooth { mfgr_id, .. }] = taken[..] else { panic!("{company}") };
        assert_eq!(mfgr_id, id, "{company}");
    }
}

#[test]
fn blue5_drops_classic_and_dual_devices_when_a_page_mixes_them() {
    let kinds = ["BR", "DUAL", "", "LE", "LE-P", "LE-R"];
    for kind in kinds {
        let taken = Heard::new().take(&page(0, 1, T, vec![device(A, kind, 1, T)]));
        assert_eq!(taken.len(), usize::from(kind.starts_with("LE-")), "{kind:?}");
    }
}

#[test]
fn blue5_skips_a_device_when_its_address_or_signal_is_no_reading() {
    let mut unsaid = device(A, "LE-P", 1, T);
    unsaid.as_object_mut().expect("an object").remove("rssi");
    let devices = vec![
        device("02:00:5E:10:44", "LE-P", 1, T),
        unsaid,
        with(device(A, "LE-P", 1, T), "rssi", Value::Null),
        with(device(A, "LE-P", 1, T), "rssi", json!(127)),
        with(device(A, "LE-P", 1, T), "rssi", json!(-70_000)),
        device(B, "LE-P", 1, T),
    ];
    let taken = Heard::new().take(&page(0, 1, T, devices));
    assert_eq!(heard(&taken), [(B_MAC, Vec::new())]);
}

#[test]
fn blue5_empties_a_name_when_it_is_longer_than_bluetooth_allows() {
    for (len, kept) in [(NAME_MAX, NAME_MAX), (NAME_MAX + 1, 0)] {
        let named = with(device(A, "LE-P", 1, T), "name", json!("n".repeat(len)));
        let taken = Heard::new().take(&page(0, 1, T, vec![named]));
        assert_eq!(heard(&taken), [(A_MAC, vec![b'n'; kept])], "{len}");
    }
}

#[test]
fn blue5_pushes_a_device_again_when_its_packets_or_stamp_moved() {
    let mut reading = Heard::new();
    let mut take = |packets, last_seen, time| {
        reading.take(&page(0, 1, time, vec![device(A, "LE-P", packets, last_seen)])).len()
    };
    assert_eq!(take(1, T, T), 1);
    assert_eq!(take(1, T, T + 1), 0, "neither moved");
    assert_eq!(take(2, T, T + 1), 1, "another packet in the same second");
    assert_eq!(take(2, T + 2, T + 2), 1);
    // `blue5` restarted counts from nothing.
    assert_eq!(take(1, T + 3, T + 3), 1);
}

#[test]
fn blue5_skips_devices_heard_before_the_run_when_the_first_page_arrives() {
    let mut reading = Heard::new();
    let devices = vec![device(A, "LE-P", 9, T - 2), device(B, "LE-P", 9, T - 3)];
    assert_eq!(heard(&reading.take(&page(0, 1, T, devices))), [(A_MAC, Vec::new())]);
    assert_eq!(reading.watermark(), Some(T - 2));
}

#[test]
fn blue5_forgets_devices_when_they_are_older_than_30_s() {
    // The daemon lists a device long after it was last heard.
    let mut reading = Heard::new();
    let listed = |time| page(0, 1, time, vec![device(A, "LE-P", 1, T)]);
    assert_eq!(reading.take(&listed(T)).len(), 1);
    for later in 1..=2 * FORGET_AFTER_S {
        assert!(reading.take(&listed(T + later)).is_empty(), "pushed again {later} s later");
        assert_eq!(reading.remembered(), usize::from(later <= FORGET_AFTER_S), "{later}");
    }
}

#[test]
fn blue5_reads_on_only_when_the_page_ends_since_the_poll_before() {
    let mut reading = Heard::new();
    reading.begin();
    let full =
        |time, last| page(0, 3, time, vec![device(A, "LE-P", 1, time), device(B, "BR", 1, last)]);
    let first = full(T, T - 2);
    reading.take(&first);
    assert!(reading.next_page(&first));
    reading.begin();
    reading.take(&page(0, 1, T + 59, vec![]));
    reading.begin();
    // Since the run began, and before the poll before.
    let later = full(T + 60, T - 1);
    reading.take(&later);
    assert!(!reading.next_page(&later));
    reading.begin();
    let busy = full(T + 61, T + 58);
    reading.take(&busy);
    assert!(reading.next_page(&busy));
    let last = page(2, 3, T + 61, vec![device(A, "LE-P", 2, T + 61)]);
    assert!(!reading.next_page(&last), "there is no page 3");
}

/// How far the Pager's clock steps back in a time sync, in seconds.
const STEP: i64 = 600;

#[test]
fn blue5_pushes_a_device_when_it_is_heard_after_the_clock_stepped_back() {
    let mut reading = Heard::new();
    reading.begin();
    reading.take(&page(0, 1, T, vec![device(A, "LE-P", 1, T)]));
    reading.begin();
    // What the old clock stamped sorts first, so the device just heard is on the page after.
    let first = page(0, 2, T - STEP, vec![device(A, "LE-P", 1, T)]);
    reading.take(&first);
    assert!(reading.next_page(&first));
    let second = page(1, 2, T - STEP, vec![device(B, "LE-P", 1, T - STEP)]);
    // Either clock could have given that stamp, so the poll that finds the step pushes nothing.
    assert!(reading.take(&second).is_empty());
    // The poll after reads on past the old stamps too.
    reading.begin();
    let first = page(0, 2, T - STEP + 1, vec![device(A, "LE-P", 1, T)]);
    reading.take(&first);
    assert!(reading.next_page(&first));
    let second = page(1, 2, T - STEP + 1, vec![device(B, "LE-P", 2, T - STEP + 1)]);
    assert_eq!(heard(&reading.take(&second)), [(B_MAC, Vec::new())]);
}

#[test]
fn blue5_skips_a_device_when_its_stamp_is_from_before_the_clock_stepped_back() {
    let mut reading = Heard::new();
    let mut take = |packets, last_seen, time| {
        reading.begin();
        reading.take(&page(0, 1, time, vec![device(A, "LE-P", packets, last_seen)])).len()
    };
    assert_eq!(take(1, T, T), 1);
    for later in 0..3 {
        assert_eq!(take(1, T, T - STEP + later), 0, "{later}");
    }
    assert_eq!(take(2, T - STEP + 3, T - STEP + 3), 1, "heard again on the new clock");
}

#[test]
fn blue5_pushes_a_device_once_when_the_clock_catches_up_with_its_old_stamp() {
    let mut reading = Heard::new();
    let mut pushed = Vec::new();
    for time in std::iter::once(T).chain(T - STEP..=T + FORGET_AFTER_S + 1) {
        reading.begin();
        // Listed all along, and never heard again.
        let taken = reading.take(&page(0, 1, time, vec![device(A, "LE-P", 1, T)]));
        pushed.extend(taken.iter().map(|_| time - T));
    }
    assert_eq!(pushed, [0]);
    assert_eq!(reading.remembered(), 0);
}

#[test]
fn blue5_pushes_nothing_again_when_the_clock_steps_back_two_seconds_or_less() {
    for step in 1..=2 {
        let mut reading = Heard::new();
        let mut take = |time| {
            reading.begin();
            reading.take(&page(0, 1, time, vec![device(A, "LE-P", 1, T)])).len()
        };
        assert_eq!(take(T), 1);
        for time in T - step..=T + 1 {
            assert_eq!(take(time), 0, "{step}: {time}");
        }
    }
}

#[test]
fn blue5_pushes_a_device_at_once_when_it_is_stamped_a_second_ahead_with_no_step() {
    // The daemon read its time, a second began, and it read its list.
    let mut reading = Heard::new();
    let mut take = |devices, time| {
        reading.begin();
        reading.take(&page(0, 1, time, devices)).len()
    };
    assert_eq!(take(vec![], T), 0);
    assert_eq!(take(vec![device(A, "LE-P", 1, T + 2)], T + 1), 1);
    assert_eq!(take(vec![device(A, "LE-P", 1, T + 2)], T + 2), 0, "not heard since");
    // Nor is it the old clock's after a step.
    let new = T - STEP;
    assert_eq!(take(vec![], new), 0);
    assert_eq!(take(vec![device(A, "LE-P", 2, new + 2)], new + 1), 1);
    assert_eq!(take(vec![device(A, "LE-P", 2, new + 2)], new + 2), 0, "not heard since the step");
}

#[test]
fn blue5_pushes_nothing_again_when_a_later_page_finds_the_step() {
    let mut reading = Heard::new();
    let listed = || vec![device(A, "LE-P", 1, T), device(B, "LE-P", 1, T - 1)];
    reading.begin();
    assert_eq!(reading.take(&page(0, 2, T, listed())).len(), 2);
    assert!(reading.take(&page(1, 2, T - 3, vec![])).is_empty());
    for time in T - 2..=T + 1 {
        reading.begin();
        assert!(reading.take(&page(0, 1, time, listed())).is_empty(), "{time}");
    }
}

#[test]
fn blue5_skips_a_device_when_the_old_clock_stamped_it_near_the_new_time() {
    let new = T - STEP;
    // Whether the poll that finds the step lists it, or stops short of it.
    let listed = (-2..=2).map(|offset| (offset, true));
    let missed = (-2..=0).map(|offset| (offset, false));
    for (offset, on_the_first) in listed.chain(missed) {
        let mut reading = Heard::new();
        let mut take = |packets, last_seen, time, listed| {
            let devices = if listed { vec![device(A, "LE-P", packets, last_seen)] } else { vec![] };
            reading.begin();
            reading.take(&page(0, 1, time, devices)).len()
        };
        let stamp = new + offset;
        assert_eq!(take(1, stamp, T, true), 0, "{offset}: before the run");
        for later in 0..=5 {
            let listed = later > 0 || on_the_first;
            assert_eq!(take(1, stamp, new + later, listed), 0, "{offset}: {later}");
        }
        assert_eq!(take(2, new + 6, new + 6, true), 1, "{offset}: heard again");
    }
}

#[test]
fn blue5_skips_old_stamps_when_the_clock_stepped_back_before_the_run() {
    let mut reading = Heard::new();
    // The run's first page is on the new clock, so no page shows the step.
    for time in T - STEP..=T + FORGET_AFTER_S + 1 {
        let again = time - (T - STEP);
        let mut devices = vec![device(A, "LE-P", 1, T), device(B, "LE-P", 1, T - 1)];
        if again >= 5 {
            devices[1] = device(B, "LE-P", 2, T - STEP + 5);
        }
        reading.begin();
        let expected = if again == 5 { vec![(B_MAC, Vec::new())] } else { vec![] };
        assert_eq!(heard(&reading.take(&page(0, 1, time, devices))), expected, "{again}");
    }
}

#[test]
fn blue5_pushes_only_what_is_heard_again_when_the_clock_steps_back_twice() {
    let (second, third) = (T - STEP, T - 2 * STEP);
    let mut reading = Heard::new();
    let mut take = |devices, time| {
        reading.begin();
        heard(&reading.take(&page(0, 1, time, devices)))
    };
    let first_clock = || device(A, "LE-P", 1, T);
    let second_clock = || device(B, "LE-P", 1, second + 5);
    // Stamped by the first clock, and at the third's time when it starts.
    let near = || device(C, "LE-P", 1, third);
    // Stamped by the first clock too, and on no page read before the second step.
    let unread = || device(D, "LE-P", 1, T - 1);
    assert_eq!(take(vec![first_clock()], T).len(), 1);
    assert!(take(vec![near()], second).is_empty());
    assert_eq!(take(vec![second_clock(), near()], second + 5).len(), 1);
    assert!(take(vec![second_clock(), near()], third).is_empty());
    // The first clock's stamp is still known for one after the second step.
    for time in third + 1..=T + FORGET_AFTER_S + 1 {
        let listed = vec![first_clock(), unread(), second_clock(), near()];
        assert!(take(listed, time).is_empty(), "{time}");
    }
    let now = T + FORGET_AFTER_S + 2;
    assert_eq!(take(vec![device(A, "LE-P", 2, now)], now).len(), 1, "heard again");
}

/// The source over a daemon whose `blue5` scans LE, its run wanting it.
struct Bench {
    feed: SightingFeed,
    daemon: FakeDaemon,
    poller: Poller<FakeDaemon>,
    now: Instant,
}

impl Bench {
    fn new() -> Self {
        let daemon = FakeDaemon::default();
        daemon.answer(STATUS, status(true, "up", true));
        daemon.answer(&devices_path(0), page_json(0, 1, T, vec![]));
        let feed = SightingFeed::new(PagerBluetooth::info("blue5"));
        feed.set_scanning(true);
        let poller = Poller::new(feed.clone(), daemon.clone());
        Self { feed, daemon, poller, now: Instant::now() }
    }

    /// One step, `after` the last, the wall clock half a second past the daemon's `T`.
    fn step(&mut self, after: Duration) -> SourceState {
        self.now += after;
        self.poller.step(self.now, T * 1000 + 500)
    }
}

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn blue5_pushes_every_page_when_the_daemon_answers() {
    let mut bench = Bench::new();
    let paths = [devices_path(0), devices_path(1)];
    assert_eq!(paths[0], "/api/recon/bluetooth/devices?sort=last&pagesize=100&page=0");
    bench.daemon.answer(&paths[0], page_json(0, 2, T, vec![device(A, "LE-R", 1, T)]));
    bench.daemon.answer(&paths[1], page_json(1, 2, T, vec![device(B, "LE-P", 1, T - 2)]));
    assert_eq!(bench.step(Duration::ZERO), SourceState::Running);
    let drained = bench.feed.drain();
    assert_eq!((drained.state, drained.refused), (SourceState::Running, 0));
    assert_eq!(heard(&drained.sightings), [(A_MAC, Vec::new()), (B_MAC, Vec::new())]);
    // Neither moved, so a second poll pushes neither.
    bench.step(SECOND);
    assert!(bench.feed.drain().sightings.is_empty());
}

#[test]
fn blue5_stops_paging_when_every_page_is_new() {
    let mut bench = Bench::new();
    let pages = u32::try_from(MAX_PAGES).expect("a few") + 2;
    for number in 0..pages {
        let busy = vec![device(A, "LE-P", u64::from(number), T)];
        bench.daemon.answer(&devices_path(number), page_json(number, pages, T, busy));
    }
    bench.step(Duration::ZERO);
    assert_eq!(bench.daemon.asked(), 1 + MAX_PAGES, "the status, then the pages");
}

#[test]
fn blue5_reports_radio_off_when_it_does_not_scan_le() {
    let deaf = [status(false, "up", true), status(true, "up", false), status(true, "down", true)];
    for deaf in deaf.into_iter().chain([json!({})]) {
        let mut bench = Bench::new();
        bench.daemon.answer(STATUS, deaf.clone());
        assert_eq!(bench.step(Duration::ZERO), SourceState::RadioOff, "{deaf}");
        assert_eq!(bench.step(SECOND), SourceState::RadioOff);
        assert_eq!(bench.daemon.asked(), 1, "no poll, and no check before it is due");
        assert_eq!(bench.feed.drain().state, SourceState::RadioOff);
        // Scanning again, it is picked up at the next check.
        bench.daemon.answer(STATUS, status(true, "up", true));
        assert_eq!(bench.step(CHECK_EVERY), SourceState::Running);
    }
}

#[test]
fn blue5_reports_radio_off_when_three_polls_fail() {
    let mut bench = Bench::new();
    bench.daemon.down(true);
    let states: Vec<_> = (0..3).map(|_| bench.step(SECOND)).collect();
    assert_eq!(states, [SourceState::Running, SourceState::Running, SourceState::RadioOff]);
    bench.daemon.down(false);
    assert_eq!(bench.step(SECOND), SourceState::Running);
}

#[test]
fn blue5_reports_off_when_the_run_does_not_want_it() {
    let mut bench = Bench::new();
    bench.feed.set_scanning(false);
    assert_eq!(bench.step(Duration::ZERO), SourceState::Off);
    assert_eq!(bench.daemon.asked(), 0);
    assert_eq!(bench.feed.drain().reports, 1);
    bench.step(SECOND);
    assert_eq!(bench.feed.drain().reports, 1);
    bench.step(REPORT_EVERY);
    assert_eq!(bench.feed.drain().reports, 2);
}

#[test]
fn blue5_starts_a_new_watermark_when_a_run_starts_again() {
    let mut bench = Bench::new();
    bench.step(Duration::ZERO);
    bench.feed.set_scanning(false);
    bench.step(SECOND);
    let between = vec![device(A, "LE-P", 1, T + 5)];
    bench.daemon.answer(&devices_path(0), page_json(0, 1, T + 10, between));
    bench.feed.set_scanning(true);
    bench.step(SECOND);
    assert!(bench.feed.drain().sightings.is_empty(), "heard between the runs");
}

#[test]
fn blue5_logs_no_value_when_an_answer_cannot_be_read() {
    let mut bench = Bench::new();
    // Where a number belongs, so the parser's own words would quote it.
    let poisoned = with(device(A, "LE-P", 1, T), "last_seen", json!("Somebodys Tag"));
    bench.daemon.answer(&devices_path(0), page_json(0, 1, T, vec![poisoned]));
    let log = logged(|| {
        bench.step(Duration::ZERO);
        let named = with(device(A, "LE-P", 1, T), "name", json!("Somebodys Tag"));
        bench.daemon.answer(&devices_path(0), page_json(0, 1, T, vec![named]));
        bench.step(SECOND);
    });
    assert!(log.contains("reading the Pager's Bluetooth recon"), "{log}");
    assert!(log.contains("the Pager's Bluetooth recon answers again"), "{log}");
    assert!(log.contains("pushed=1"), "{log}");
    for value in ["Somebodys", A, "5E:10"] {
        assert!(!log.contains(value), "{value}: {log}");
    }
    let shown = format!("{:?}", page(0, 1, T, vec![device(A, "LE-P", 1, T)]).devices);
    assert!(!shown.contains("5E:10"), "{shown}");
}

#[test]
fn blue5_stops_its_thread_when_dropped() {
    struct Silent;
    impl Daemon for Silent {
        fn get(&mut self, _: &str) -> std::io::Result<Answer> {
            Err(std::io::ErrorKind::ConnectionRefused.into())
        }
    }
    let feed = SightingFeed::new(PagerBluetooth::info("blue5"));
    let source = Blue5::spawn(feed.clone(), Silent);
    assert_eq!(source.feed().id(), PAGER_BLUETOOTH);
    let dropping = Instant::now();
    drop(source);
    assert!(dropping.elapsed() < SECOND, "{:?}", dropping.elapsed());
}

#[test]
fn pager_bluetooth_names_itself_the_pagers_bluetooth_source_when_it_runs() {
    let info = PagerBluetooth::info("blue5");
    assert_eq!((info.id, info.kind), (PAGER_BLUETOOTH, SourceKind::Pager));
    assert_eq!((info.radio, info.max_age), (SourceRadio::Bluetooth, DEFAULT_MAX_AGE));
}

/// A radio the test plays: who listens on it, if anybody, and what it tells them.
#[derive(Default)]
struct Played {
    listener: Option<(Hear, watch::Sender<ListenState>)>,
    listens: usize,
}

type Radio = Arc<Mutex<Played>>;

/// What the radio hands its listener, which ends the listening as it drops.
struct Guard(Radio);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.lock().unwrap().listener = None;
    }
}

/// The source on a radio the test plays, its run wanting it.
fn beside() -> (Beside, SightingFeed, Radio) {
    let radio = Radio::default();
    let feed = SightingFeed::new(PagerBluetooth::info("adapter"));
    feed.set_scanning(true);
    let played = Arc::clone(&radio);
    let source = Beside::spawn(feed.clone(), move |hear| {
        let (state, watched) = watch::channel(ListenState::Waiting);
        let mut radio = played.lock().unwrap();
        radio.listens += 1;
        radio.listener = Some((hear, state));
        (Guard(Arc::clone(&played)), watched)
    });
    (source, feed, radio)
}

/// Let the source's task run, on a clock that is paused.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

fn say(radio: &Radio, state: ListenState) {
    let radio = radio.lock().unwrap();
    radio.listener.as_ref().expect("a listener").1.send_replace(state);
}

#[tokio::test(start_paused = true)]
async fn beside_pushes_each_advert_and_runs_when_the_radio_listens() {
    let (source, feed, radio) = beside();
    settle().await;
    assert_eq!(feed.drain().state, SourceState::Waiting);
    say(&radio, ListenState::Running);
    settle().await;
    let advert = Advert { address: A_MAC, name: b"tag".to_vec(), mfgr_id: Some(76), rssi: -61 };
    (radio.lock().unwrap().listener.as_ref().unwrap().0)(advert);
    let drained = source.feed().drain();
    assert_eq!(drained.state, SourceState::Running);
    let [Sighting::Bluetooth { heard_at_ms, address, name, rssi, mfgr_id }] =
        &drained.sightings[..]
    else {
        panic!("one sighting")
    };
    assert_eq!((address, &name[..], *rssi, *mfgr_id), (&A_MAC, &b"tag"[..], -61, Some(76)));
    let now_ms = jiff::Timestamp::now().as_millisecond();
    assert!((now_ms - 60_000..=now_ms).contains(heard_at_ms), "it is stamped as it is heard");
    // The link is lost, then found again.
    for state in [ListenState::Waiting, ListenState::Running] {
        say(&radio, state);
        settle().await;
    }
    assert_eq!(feed.drain().state, SourceState::Running);
    assert_eq!(radio.lock().unwrap().listens, 1);
}

#[tokio::test(start_paused = true)]
async fn beside_listens_only_when_the_run_wants_it() {
    let (_source, feed, radio) = beside();
    settle().await;
    feed.set_scanning(false);
    settle().await;
    assert!(radio.lock().unwrap().listener.is_none());
    assert_eq!(feed.drain().state, SourceState::Off);
    feed.set_scanning(true);
    settle().await;
    assert!(radio.lock().unwrap().listener.is_some());
    assert_eq!(feed.drain().state, SourceState::Waiting);
}

#[tokio::test(start_paused = true)]
async fn beside_reports_again_when_its_state_does_not_change() {
    let (_source, feed, radio) = beside();
    settle().await;
    assert_eq!(feed.drain().reports, 1);
    for reports in 2..=4 {
        tokio::time::sleep(REPORT_EVERY).await;
        assert_eq!(feed.drain().reports, reports);
    }
    // The radio is over, which it says once and then as often.
    radio.lock().unwrap().listener = None;
    settle().await;
    assert_eq!(feed.drain().state, SourceState::RadioOff);
    tokio::time::sleep(4 * REPORT_EVERY).await;
    let drained = feed.drain();
    assert_eq!((drained.state, drained.reports), (SourceState::RadioOff, 9));
    assert_eq!(radio.lock().unwrap().listens, 1, "it asked a radio that is over again");
}

#[tokio::test(start_paused = true)]
async fn beside_ends_its_listening_when_it_is_dropped() {
    let (source, _feed, radio) = beside();
    settle().await;
    drop(source);
    settle().await;
    assert!(radio.lock().unwrap().listener.is_none());
}
