//! The driver's finding, settling, connecting, serving and closing, run against [`FakeRadio`] on a
//! paused clock, so each test reads the exact time the driver took.

use std::time::Duration;

use tokio::time::Instant;
use wartui_proto::bus::Slot;
use wartui_proto::link::{BridgeToHost, HostToBridge, LogStr, ToNodeBody};
use wartui_proto::mac::Mac;

use super::fake::{
    Call, Connects, Did, Discovers, FakeBridge, FakeRadio, LINUX, MACOS, PHONE, Subscribes, Writes,
    frame,
};
use super::{
    ALIVE_EVERY, Advertiser, BleTransport, CONNECT_WITHIN, IDENTIFY_EVERY, LAPSED_AFTER,
    LIST_WITHIN, LISTEN_FOR, MAX_RETRY_DELAY, PAIRING_NOTICE_AFTER, RECALL_WITHIN,
    REFUSED_RETRY_FIRST, REFUSED_RETRY_MAX, SCAN_FOR, SCAN_START_WITHIN, WRITE_WITHIN, WriteKind,
    beside_listed, connect_timeout_text, find_advertiser, survey,
};
use crate::log_capture::Captured;
use crate::pipe::{RadioError, RadioErrorKind, Sighting};
use crate::reasons::{
    BLUETOOTH_DROPPED, RADIO_NOT_RESPONDING, STOPPED_ANSWERING, did_not_answer,
    dropped_before_answer, not_a_device, pairing_notice, ready_notice, stack_words_in,
};
use crate::remember::BridgeMemory;
use crate::spec::BridgeSpec;
use crate::{BridgeInfo, DisconnectCause, LinkEvent, LinkHandle, TransportError};

/// The reason a connect to bridge A that the OS failed gives, whatever the OS said.
const CONNECT_FAILED: &str =
    "could not connect to 44:C0 over Bluetooth; check the device is powered and in range";

/// The longest any test waits on one event, on the paused clock.
const WITHIN: Duration = Duration::from_secs(600);

const PEER_A: &str = "peer-a";
const PEER_B: &str = "peer-b";

/// A locally administered bridge address ending in `44:last`.
const fn bridge_mac(last: u8) -> Mac {
    [0x02, 0x00, 0x5E, 0x10, 0x44, last]
}

const MAC_A: Mac = bridge_mac(0xC0);
const MAC_B: Mac = bridge_mac(0xC1);

fn spec(text: &str) -> BridgeSpec {
    text.parse().unwrap_or_else(|never| match never {})
}

/// Bridge A, `44:C0`.
fn bridge_a() -> FakeBridge {
    FakeBridge::new(PEER_A, MAC_A)
}

/// Bridge B, `44:C1`.
fn bridge_b() -> FakeBridge {
    FakeBridge::new(PEER_B, MAC_B)
}

/// A radio on Linux with `bridges` in range.
fn radio(bridges: impl IntoIterator<Item = FakeBridge>) -> FakeRadio {
    radio_on(LINUX, bridges)
}

fn radio_on(
    traits: crate::pipe::RadioTraits,
    bridges: impl IntoIterator<Item = FakeBridge>,
) -> FakeRadio {
    let fake = FakeRadio::new(traits);
    for bridge in bridges {
        fake.add(bridge);
    }
    fake
}

/// The transport looking for bridge A by its octets.
fn named(fake: &FakeRadio) -> BleTransport {
    BleTransport::with_spec(fake.radio(), spec("44:C0"))
}

fn start(transport: BleTransport) -> LinkHandle {
    transport.start().expect("the supervisor starts")
}

/// The next event.
async fn next(handle: &mut LinkHandle) -> LinkEvent {
    let event = tokio::time::timeout(WITHIN, handle.recv()).await.expect("an event in time");
    event.expect("the link is up")
}

/// The next `Connected`, skipping everything else.
async fn connected(handle: &mut LinkHandle) -> BridgeInfo {
    loop {
        if let LinkEvent::Connected(info) = next(handle).await {
            return info;
        }
    }
}

/// The next `Disconnected`, skipping everything else.
async fn disconnected(handle: &mut LinkHandle) -> (String, DisconnectCause) {
    loop {
        if let LinkEvent::Disconnected { reason, cause } = next(handle).await {
            return (reason, cause);
        }
    }
}

/// The next `Disconnected`'s reason.
async fn reason(handle: &mut LinkHandle) -> String {
    disconnected(handle).await.0
}

/// Wait until `done` holds, on the paused clock.
async fn until(mut done: impl FnMut() -> bool) {
    let wait = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(WITHIN, wait).await.expect("in time");
}

fn count(fake: &FakeRadio, wanted: impl Fn(&Did) -> bool) -> usize {
    fake.did().iter().filter(|did| wanted(did)).count()
}

fn identifies(fake: &FakeRadio) -> usize {
    fake.frames().iter().filter(|frame| **frame == HostToBridge::Identify).count()
}

/// When each `Identify` reached a bridge, from `start`.
fn identifies_at(fake: &FakeRadio, start: Instant) -> Vec<Duration> {
    fake.did_at()
        .into_iter()
        .filter(|(_, did)| *did == Did::Frame(HostToBridge::Identify))
        .map(|(at, _)| at - start)
        .collect()
}

/// The writes to Down, in order.
fn writes(fake: &FakeRadio) -> Vec<(Vec<u8>, WriteKind)> {
    fake.did()
        .into_iter()
        .filter_map(|did| match did {
            Did::Write(bytes, kind) => Some((bytes, kind)),
            _ => None,
        })
        .collect()
}

/// A `ToNode` whose body is `len` bytes.
fn to_node(len: usize) -> HostToBridge {
    let body = ToNodeBody::from_slice(&vec![0x5A; len]).unwrap();
    HostToBridge::ToNode { slot: Slot::new(0, 0).unwrap(), id: 1, kind: 2, body }
}

// Finding.

#[tokio::test(start_paused = true)]
async fn ble_scan_takes_named_bridge_at_once_when_heard_advertising() {
    let fake = radio([bridge_a()]);
    let start_at = Instant::now();
    let mut handle = start(named(&fake));

    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(start_at.elapsed(), Duration::ZERO, "before {LISTEN_FOR:?}");
    assert_eq!(
        fake.did()[..3],
        [Did::ScanStarted, Did::ScanStopped, Did::Connect(PEER_A.into(), true)]
    );
}

#[tokio::test(start_paused = true)]
async fn ble_scan_listens_before_choosing_when_no_bridge_is_named() {
    // A second bridge advertising nearby has to be seen rather than passed over.
    let fake = radio([bridge_a()]);
    let start_at = Instant::now();
    let mut handle = start(BleTransport::new(fake.radio()));

    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(start_at.elapsed(), LISTEN_FOR);
    let found = [Did::ScanStarted, Did::Known, Did::ScanStopped, Did::Connect(PEER_A.into(), true)];
    assert_eq!(fake.did()[..4], found);
}

#[tokio::test(start_paused = true)]
async fn ble_scan_reports_several_advertising_when_two_bridges_answer_unnamed() {
    let fake = radio([bridge_b(), bridge_a()]);
    let mut handle = start(BleTransport::new(fake.radio()));

    let several = TransportError::SeveralAdvertising { bridges: "44:C0, 44:C1".to_owned() };
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason, cause), (several.to_string(), DisconnectCause::SeveralAdvertising));
    assert_eq!(count(&fake, |did| matches!(did, Did::Connect(..))), 0);
}

#[tokio::test(start_paused = true)]
async fn ble_scan_prefers_remembered_bridge_when_two_advertise() {
    let fake = radio([bridge_a(), bridge_b()]);
    let memory = BridgeMemory::holding(Some(MAC_B));
    let mut handle = start(BleTransport::new(fake.radio()).remember_in(memory));

    assert_eq!(connected(&mut handle).await.mac, MAC_B);
}

#[tokio::test(start_paused = true)]
async fn ble_scan_takes_listed_bridge_when_it_is_the_only_one_and_not_heard() {
    // One BlueZ still holds a connection to does not advertise.
    let fake = radio([FakeBridge { advertises: None, listed: true, ..bridge_a() }]);
    let start_at = Instant::now();
    let mut handle = start(BleTransport::new(fake.radio()));

    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(start_at.elapsed(), LISTEN_FOR);
}

#[tokio::test(start_paused = true)]
async fn ble_scan_passes_over_listed_bridge_when_another_advertises() {
    // A bonded bridge that is off is not taken while one that answers advertises.
    let listed = FakeBridge { advertises: None, listed: true, ..bridge_a() };
    let fake = radio([listed, bridge_b()]);
    let mut handle = start(BleTransport::new(fake.radio()));

    assert_eq!(connected(&mut handle).await.mac, MAC_B);
}

#[tokio::test(start_paused = true)]
async fn ble_scan_reports_not_found_when_nothing_advertises_in_time() {
    let fake = radio([]);
    let start_at = Instant::now();
    let mut handle = start(named(&fake));

    let not_found = TransportError::NotFound { bridge: Some("44:C0".to_owned()), secs: 12 };
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason, cause), (not_found.to_string(), DisconnectCause::NotAdvertising));
    assert_eq!(start_at.elapsed(), SCAN_FOR);
    assert_eq!(fake.did(), [Did::ScanStarted, Did::Known, Did::ScanStopped]);
}

#[tokio::test(start_paused = true)]
async fn ble_scan_reports_adapter_failure_when_sightings_end() {
    let fake = radio([]);
    let mut handle = start(named(&fake));
    tokio::time::sleep(Duration::from_millis(500)).await;

    fake.end_sightings();
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason.as_str(), cause), (RADIO_NOT_RESPONDING, DisconnectCause::RadioFailed));
    assert_eq!(fake.did(), [Did::ScanStarted, Did::ScanStopped]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_no_adapter_when_radio_has_none() {
    let fake = FakeRadio::without_adapter();
    let mut handle = start(named(&fake));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!(reason, TransportError::NoAdapter.to_string());
    assert_eq!(cause, DisconnectCause::RadioFailed);
}

#[tokio::test(start_paused = true)]
async fn ble_link_connects_without_scan_when_os_recalls_remembered_address() {
    let fake = radio([FakeBridge { advertises: None, recalled: true, ..bridge_a() }]);
    let memory = BridgeMemory::holding(Some(MAC_A)).on_bluetooth(Some(PEER_A.to_owned()));
    let mut handle = start(BleTransport::new(fake.radio()).remember_in(memory));

    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(fake.did()[..2], [Did::Recall(PEER_A.into()), Did::Connect(PEER_A.into(), true)]);
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 0);
}

#[tokio::test(start_paused = true)]
async fn ble_link_scans_every_later_try_when_direct_connection_failed() {
    let refused = Connects::Fails("refused".to_owned());
    let fake = radio([FakeBridge { recalled: true, connects: refused, ..bridge_a() }]);
    let memory = BridgeMemory::holding(Some(MAC_A)).on_bluetooth(Some(PEER_A.to_owned()));
    let mut handle = start(named(&fake).remember_in(memory));

    for _ in 0..3 {
        assert_eq!(reason(&mut handle).await, CONNECT_FAILED);
    }
    assert_eq!(count(&fake, |did| matches!(did, Did::Recall(_))), 1);
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 2);
}

/// A radio that knows remembered bridge A, off for now, and whose scans want location as `kind`,
/// beside the transport that remembers it.
fn off_without_location(kind: RadioErrorKind, off: Connects) -> (FakeRadio, BleTransport) {
    let fake = radio_on(PHONE, [FakeBridge { recalled: true, connects: off, ..bridge_a() }]);
    fake.fails(Call::Scan, RadioError::new(kind, POISON));
    let memory = BridgeMemory::holding(Some(MAC_A)).on_bluetooth(Some(PEER_A.to_owned()));
    let transport = BleTransport::new(fake.radio()).remember_in(memory);
    (fake, transport)
}

/// Each kind a scan that wants location fails as, with its cause.
const WANT_LOCATION: [(RadioErrorKind, DisconnectCause); 2] = [
    (RadioErrorKind::LocationRefused, DisconnectCause::LocationRefused),
    (RadioErrorKind::LocationOff, DisconnectCause::LocationOff),
];

#[tokio::test(start_paused = true)]
async fn ble_link_connects_directly_again_when_scan_wants_location() {
    for (kind, cause) in WANT_LOCATION {
        let (fake, transport) = off_without_location(kind, Connects::Fails("off".to_owned()));
        let mut handle = start(transport);

        assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::Other, "{kind:?}");
        for _ in 0..6 {
            assert_eq!(disconnected(&mut handle).await.1, cause, "{kind:?}");
        }
        // Tries at 0, 1, 3, 7, 15, 25 and 35 s, every other one a direct connect: the wait goes on
        // doubling to its ceiling across the two.
        let secs = Duration::from_secs;
        assert_eq!(gaps(&fake), [secs(3), secs(12), 2 * MAX_RETRY_DELAY], "{kind:?}");
        assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 3, "{kind:?}");

        // The device is powered on.
        fake.set_connects(PEER_A, Connects::Completes);
        assert_eq!(connected(&mut handle).await.mac, MAC_A, "{kind:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn ble_link_keeps_location_problem_when_direct_connect_fails_plainly_after_it() {
    for off in [Connects::Fails(POISON.to_owned()), Connects::Never] {
        for (kind, cause) in WANT_LOCATION {
            let log = Captured::start();
            let (fake, transport) = off_without_location(kind, off.clone());
            let mut handle = start(transport);

            assert_ne!(disconnected(&mut handle).await.1, cause, "{off:?}: the first is its own");
            for _ in 0..7 {
                assert_eq!(disconnected(&mut handle).await, wants_location(kind), "{off:?}");
            }
            assert_eq!(fake.connects_at().len(), 4, "{off:?}");
            // Each problem is logged once, at `info` and above.
            assert_eq!(log.lines_with("Bluetooth link down").len(), 2, "{off:?}");
            assert_eq!(log.lines_with("connecting to the device").len(), 1, "{off:?}");
        }
    }
}

/// What a scan that wants location as `kind` reports.
fn wants_location(kind: RadioErrorKind) -> (String, DisconnectCause) {
    let (_, cause) = WANT_LOCATION[usize::from(kind == RadioErrorKind::LocationOff)];
    (crate::reasons::radio_failed(kind).to_owned(), cause)
}

/// Each way a direct connect ends with a remedy of its own, with what it reports.
fn ends_with_remedy() -> [(RadioErrorKind, (String, DisconnectCause)); 4] {
    let named = |kind, cause| (kind, (crate::reasons::radio_failed(kind).to_owned(), cause));
    [
        named(RadioErrorKind::PeerForgotBond, DisconnectCause::StaleBond),
        named(RadioErrorKind::PoweredOff, DisconnectCause::RadioOff),
        named(RadioErrorKind::Unauthorized, DisconnectCause::NotAuthorized),
        (RadioErrorKind::PairingFailed, maybe_refused()),
    ]
}

#[tokio::test(start_paused = true)]
async fn ble_link_keeps_direct_connect_problem_when_scans_between_want_location() {
    for (off, problem) in ends_with_remedy() {
        for (kind, _) in WANT_LOCATION {
            let log = Captured::start();
            let failing = Connects::FailsAs(off, POISON.to_owned());
            let (fake, transport) = off_without_location(kind, failing);
            let mut handle = start(transport);

            for _ in 0..12 {
                assert_eq!(disconnected(&mut handle).await, problem, "{off:?}");
            }
            assert_eq!(fake.connects_at().len(), 6, "{off:?}");
            assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 6, "{off:?}");
            // The location failure no screen shows is in the log, once as the other is.
            let logged = log.lines_with("Bluetooth link down");
            assert_eq!(logged.len(), 2, "{off:?}: {logged:?}");
            assert_eq!(log.lines_with("connecting to the device").len(), 1, "{off:?}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn ble_link_keeps_refusal_when_subscription_is_refused_and_scans_want_location() {
    // The C6's own answer, past a direct connect that completed.
    let subscribes = Subscribes::NotBonded;
    let fake = radio_on(PHONE, [FakeBridge { recalled: true, subscribes, ..bridge_a() }]);
    fake.fails(Call::Scan, RadioError::new(RadioErrorKind::LocationRefused, POISON));
    let memory = BridgeMemory::holding(Some(MAC_A)).on_bluetooth(Some(PEER_A.to_owned()));
    let mut handle = start(BleTransport::new(fake.radio()).remember_in(memory));

    for _ in 0..6 {
        assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::NotBonded);
    }
    assert_eq!(fake.connects_at().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn ble_link_swaps_problem_when_direct_connect_ends_another_way() {
    let kind = RadioErrorKind::LocationOff;
    let (fake, transport) = off_without_location(kind, Connects::Fails("off".to_owned()));
    let log = Captured::start();
    let mut handle = start(transport);
    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::Other);
    for _ in 0..3 {
        assert_eq!(disconnected(&mut handle).await, wants_location(kind));
    }

    // The device comes back without this host's bond, and is then refused as unbonded.
    for (off, problem) in ends_with_remedy() {
        fake.set_connects(PEER_A, Connects::FailsAs(off, POISON.to_owned()));
        for _ in 0..4 {
            assert_eq!(disconnected(&mut handle).await, problem, "{off:?}");
        }
    }

    // It goes out of range.
    fake.set_connects(PEER_A, Connects::Fails("off".to_owned()));
    for _ in 0..4 {
        assert_eq!(disconnected(&mut handle).await, wants_location(kind));
    }
    // One line a change: off, location, the four, and off again.
    assert_eq!(log.lines_with("Bluetooth link down").len(), 7);
}

#[tokio::test(start_paused = true)]
async fn ble_link_drops_direct_connect_problem_when_scan_fails_otherwise() {
    let stale = Connects::FailsAs(RadioErrorKind::PeerForgotBond, POISON.to_owned());
    let (fake, transport) = off_without_location(RadioErrorKind::LocationOff, stale);
    let mut handle = start(transport);
    for _ in 0..3 {
        assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::StaleBond);
    }

    // Bluetooth is turned off, then on again with location still off.
    fake.answers_again(Call::Scan);
    fake.fails(Call::Scan, RadioError::new(RadioErrorKind::PoweredOff, POISON));
    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::RadioOff);
    fake.answers_again(Call::Scan);
    fake.fails(Call::Scan, RadioError::new(RadioErrorKind::LocationOff, POISON));
    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::LocationOff);
    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::StaleBond);
}

#[tokio::test(start_paused = true)]
async fn ble_link_goes_on_lengthening_refusal_wait_when_scans_between_want_location() {
    let refused = Connects::FailsAs(RadioErrorKind::PairingFailed, GATT_257.to_owned());
    let (fake, transport) = off_without_location(RadioErrorKind::LocationOff, refused);
    let mut handle = start(transport);
    for _ in 0..11 {
        disconnected(&mut handle).await;
    }
    // Each refusal's own wait, then the first ordinary one after the scan.
    let secs = Duration::from_secs;
    let scan = secs(1);
    let want = [
        REFUSED_RETRY_FIRST + scan,
        secs(20) + scan,
        secs(40) + scan,
        REFUSED_RETRY_MAX + scan,
        REFUSED_RETRY_MAX + scan,
    ];
    assert_eq!(gaps(&fake), want);
}

#[tokio::test(start_paused = true)]
async fn ble_link_logs_no_connect_as_news_when_location_problem_was_reported() {
    let log = Captured::start();
    let fake = radio_on(PHONE, [FakeBridge { connects: Connects::Never, ..bridge_a() }]);
    fake.fails(Call::Scan, RadioError::new(RadioErrorKind::LocationOff, POISON));
    let mut handle = start(named(&fake));
    assert_eq!(disconnected(&mut handle).await, wants_location(RadioErrorKind::LocationOff));

    fake.answers_again(Call::Scan);
    until(|| !fake.connects_at().is_empty()).await;
    assert_eq!(log.lines_with("connecting to the device").len(), 0);
}

#[tokio::test(start_paused = true)]
async fn ble_link_lengthens_wait_when_scans_want_location_after_refusal_and_no_device_is_known() {
    // A scan heard the device, which refused this host, so nothing is remembered to connect to.
    let refused = Connects::FailsAs(RadioErrorKind::PairingFailed, GATT_257.to_owned());
    let fake = radio_on(PHONE, [FakeBridge { connects: refused, ..bridge_a() }]);
    let mut handle = start(named(&fake));
    assert_eq!(disconnected(&mut handle).await, maybe_refused());

    fake.fails(Call::Scan, RadioError::new(RadioErrorKind::LocationOff, POISON));
    let mut at = Vec::new();
    for _ in 0..6 {
        assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::LocationOff);
        at.push(Instant::now());
    }
    let waits: Vec<Duration> = at.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let secs = Duration::from_secs;
    assert_eq!(waits, [secs(1), secs(2), secs(4), secs(8), MAX_RETRY_DELAY]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_connect_failure_when_scan_works_after_location_problem() {
    let (fake, transport) =
        off_without_location(RadioErrorKind::LocationRefused, Connects::Fails("off".to_owned()));
    let mut handle = start(transport);
    for _ in 0..3 {
        disconnected(&mut handle).await;
    }
    assert_eq!(fake.connects_at().len(), 2, "the direct connect failed again");

    // The operator allows precise location, and the scan hears the device.
    fake.answers_again(Call::Scan);
    for _ in 0..3 {
        let failed = (CONNECT_FAILED.to_owned(), DisconnectCause::Other);
        assert_eq!(disconnected(&mut handle).await, failed);
    }
    let recalls = count(&fake, |did| matches!(did, Did::Recall(_)));
    assert_eq!(recalls, 2, "scans again after the direct connect that failed");
}

#[tokio::test(start_paused = true)]
async fn ble_link_scans_every_later_try_when_scan_fails_otherwise() {
    for kind in [RadioErrorKind::Other, RadioErrorKind::Unauthorized, RadioErrorKind::PoweredOff] {
        let (fake, transport) = off_without_location(kind, Connects::Fails("off".to_owned()));
        let mut handle = start(transport);
        for _ in 0..5 {
            disconnected(&mut handle).await;
        }
        assert_eq!(fake.connects_at().len(), 1, "{kind:?}");
        assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 4, "{kind:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn ble_link_retries_when_scan_never_starts() {
    let fake = radio([bridge_a()]);
    fake.never_answers(Call::Scan);
    let start_at = Instant::now();
    let mut handle = start(named(&fake));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason.as_str(), cause), (RADIO_NOT_RESPONDING, DisconnectCause::RadioFailed));
    assert_eq!(start_at.elapsed(), SCAN_START_WITHIN);
    // The scan the OS may yet start is stopped.
    assert_eq!(fake.did()[..2], [Did::ScanStarted, Did::ScanStopped]);
    until(|| count(&fake, |did| *did == Did::ScanStarted) == 2).await;
}

#[tokio::test(start_paused = true)]
async fn ble_link_retries_when_recall_never_answers() {
    let fake = radio([FakeBridge { recalled: true, ..bridge_a() }]);
    fake.never_answers(Call::Recall);
    let memory = BridgeMemory::holding(Some(MAC_A)).on_bluetooth(Some(PEER_A.to_owned()));
    let start_at = Instant::now();
    let mut handle = start(named(&fake).remember_in(memory));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason.as_str(), cause), (RADIO_NOT_RESPONDING, DisconnectCause::RadioFailed));
    assert_eq!(start_at.elapsed(), RECALL_WITHIN);
    until(|| count(&fake, |did| matches!(did, Did::Recall(_))) == 2).await;
}

#[tokio::test(start_paused = true)]
async fn ble_link_ends_without_a_scan_when_recall_finds_no_pairing() {
    // The operator forgot the device in an iPhone's Settings, so no scan there could hear it.
    let fake = radio([FakeBridge { recalled: true, ..bridge_a() }]);
    fake.fails(Call::Recall, RadioError::new(RadioErrorKind::NoBond, POISON));
    let memory = BridgeMemory::holding(Some(MAC_A)).on_bluetooth(Some(PEER_A.to_owned()));
    let mut handle = start(BleTransport::new(fake.radio()).remember_in(memory));

    assert_eq!(disconnected(&mut handle).await, (NO_BOND.to_owned(), DisconnectCause::NoBond));
    assert!(ended(&mut handle).await);
    tokio::time::sleep(MAX_RETRY_DELAY * 3).await;
    assert_eq!(fake.did(), [Did::Recall(PEER_A.into())]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_retries_when_listing_never_answers() {
    // Heard only late, so the listen reads the OS's listing first.
    let late = FakeBridge { advertises: Some(Duration::from_secs(5)), ..bridge_a() };
    let fake = radio([late]);
    fake.never_answers(Call::Known);
    let start_at = Instant::now();
    let mut handle = start(BleTransport::new(fake.radio()));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason.as_str(), cause), (RADIO_NOT_RESPONDING, DisconnectCause::RadioFailed));
    assert_eq!(start_at.elapsed(), LISTEN_FOR + LIST_WITHIN);
    until(|| count(&fake, |did| *did == Did::Known) == 2).await;
}

#[tokio::test(start_paused = true)]
async fn ble_link_scans_when_remembered_bridge_is_not_the_one_named() {
    let fake = radio([bridge_a(), FakeBridge { recalled: true, ..bridge_b() }]);
    let memory = BridgeMemory::holding(Some(MAC_B)).on_bluetooth(Some(PEER_B.to_owned()));
    let mut handle = start(named(&fake).remember_in(memory));

    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(count(&fake, |did| matches!(did, Did::Recall(_))), 0);
}

#[tokio::test(start_paused = true)]
async fn ble_find_advertiser_names_bridge_when_it_advertises() {
    let fake = radio([FakeBridge { name: Some("wartui 44:C0".to_owned()), ..bridge_a() }]);

    let found = find_advertiser(&*fake.radio(), Some(&spec("44:C0")), None).await;
    let want = Advertiser {
        octets: [0x44, 0xC0],
        name: Some("wartui 44:C0".to_owned()),
        address: PEER_A.to_owned(),
    };
    assert_eq!(found.expect("found"), want);
    assert_eq!(fake.did(), [Did::ScanStarted, Did::ScanStopped]);
}

/// What a survey lists of `peer` at `mac`.
fn sighted(peer: &str, mac: Mac, live: bool) -> Sighting {
    Sighting { peer: peer.to_owned(), octets: [mac[4], mac[5]], name: None, live }
}

#[tokio::test(start_paused = true)]
async fn ble_survey_lists_every_bridge_heard_when_several_advertise() {
    // Added out of order, and listed by octets.
    let fake = radio([bridge_b(), bridge_a()]);

    let surveyed = survey(&*fake.radio(), LISTEN_FOR).await.expect("surveyed");
    assert_eq!(surveyed.found, [sighted(PEER_A, MAC_A, true), sighted(PEER_B, MAC_B, true)]);
    assert_eq!(surveyed.unheard, None);
}

#[tokio::test(start_paused = true)]
async fn ble_survey_lists_a_listed_bridge_when_it_does_not_advertise() {
    // One BlueZ still holds a connection to advertises nothing.
    let held = FakeBridge { advertises: None, listed: true, ..bridge_b() };
    let fake = radio([bridge_a(), held]);

    let surveyed = survey(&*fake.radio(), LISTEN_FOR).await.expect("surveyed");
    assert_eq!(surveyed.found, [sighted(PEER_A, MAC_A, true), sighted(PEER_B, MAC_B, false)]);
    assert_eq!(surveyed.unheard, None);
}

#[tokio::test(start_paused = true)]
async fn ble_survey_stops_the_scan_when_time_is_up() {
    let fake = radio([bridge_a()]);
    let start_at = Instant::now();

    survey(&*fake.radio(), Duration::from_secs(3)).await.expect("surveyed");
    assert_eq!(start_at.elapsed(), Duration::from_secs(3));
    assert_eq!(fake.did(), [Did::ScanStarted, Did::Known, Did::ScanStopped]);
}

#[tokio::test(start_paused = true)]
async fn ble_survey_fails_when_scan_cannot_start() {
    let fake = FakeRadio::without_adapter();
    let error = survey(&*fake.radio(), LISTEN_FOR).await.expect_err("no adapter");
    assert_eq!(error.kind, RadioErrorKind::NoAdapter);
    assert_eq!(fake.did(), [Did::ScanStopped]);

    // A start the OS never answers is timed, and the scan it may yet start is stopped.
    let fake = radio([bridge_a()]);
    fake.never_answers(Call::Scan);
    let start_at = Instant::now();
    let error = survey(&*fake.radio(), LISTEN_FOR).await.expect_err("never started");
    assert_eq!(error.kind, RadioErrorKind::Other);
    assert_eq!(start_at.elapsed(), SCAN_START_WITHIN);
    assert_eq!(fake.did(), [Did::ScanStarted, Did::ScanStopped]);
}

/// A radio that lists bridges B and A, whose scans fail as `kind`.
fn listing_without_scan(kind: RadioErrorKind) -> FakeRadio {
    let listed = |bridge| FakeBridge { advertises: None, listed: true, ..bridge };
    let fake = radio_on(PHONE, [listed(bridge_b()), listed(bridge_a())]);
    fake.fails(Call::Scan, RadioError::new(kind, POISON));
    fake
}

#[tokio::test(start_paused = true)]
async fn ble_survey_gives_known_bridges_and_failure_when_scan_wants_location() {
    for (kind, _) in WANT_LOCATION {
        let fake = listing_without_scan(kind);
        let surveyed = survey(&*fake.radio(), LISTEN_FOR).await.expect("surveyed");
        let known = [sighted(PEER_A, MAC_A, false), sighted(PEER_B, MAC_B, false)];
        assert_eq!(surveyed.found, known, "{kind:?}");
        assert_eq!(surveyed.unheard, Some(RadioError::new(kind, POISON)), "{kind:?}");
        assert_eq!(fake.did(), [Did::ScanStarted, Did::Known, Did::ScanStopped], "{kind:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn ble_survey_fails_for_location_when_os_lists_no_bridge() {
    for (kind, _) in WANT_LOCATION {
        let refused = RadioError::new(kind, POISON);
        let fake = radio_on(PHONE, [bridge_a()]);
        fake.fails(Call::Scan, refused.clone());
        assert_eq!(survey(&*fake.radio(), LISTEN_FOR).await, Err(refused.clone()), "none known");

        // The listing fails, or never answers.
        let fake = listing_without_scan(kind);
        fake.fails(Call::Known, RadioError::new(RadioErrorKind::Other, "no listing"));
        assert_eq!(survey(&*fake.radio(), LISTEN_FOR).await, Err(refused.clone()), "it fails");

        let fake = listing_without_scan(kind);
        fake.never_answers(Call::Known);
        let start_at = Instant::now();
        assert_eq!(survey(&*fake.radio(), LISTEN_FOR).await, Err(refused), "no answer");
        assert_eq!(start_at.elapsed(), LIST_WITHIN);
        assert_eq!(fake.did().last(), Some(&Did::ScanStopped));
    }
}

#[tokio::test(start_paused = true)]
async fn ble_beside_listed_adds_each_listed_bridge_once_when_a_device_was_picked() {
    let listed = |bridge| FakeBridge { advertises: None, listed: true, ..bridge };
    let fake = radio([listed(bridge_b()), listed(bridge_a())]);
    let picked = vec![sighted(PEER_B, MAC_B, true)];

    let both = [sighted(PEER_A, MAC_A, false), sighted(PEER_B, MAC_B, true)];
    assert_eq!(beside_listed(&*fake.radio(), picked).await, both);
    // No scan starts for it.
    assert_eq!(fake.did(), [Did::Known]);
}

#[tokio::test(start_paused = true)]
async fn ble_beside_listed_keeps_the_picked_bridge_alone_when_the_listing_fails() {
    let picked = vec![sighted(PEER_B, MAC_B, true)];
    let fake = radio([FakeBridge { listed: true, ..bridge_a() }]);
    fake.fails(Call::Known, RadioError::new(RadioErrorKind::Other, POISON));
    assert_eq!(beside_listed(&*fake.radio(), picked.clone()).await, picked);

    let fake = radio([FakeBridge { listed: true, ..bridge_a() }]);
    fake.never_answers(Call::Known);
    let start_at = Instant::now();
    assert_eq!(beside_listed(&*fake.radio(), picked.clone()).await, picked);
    assert_eq!(start_at.elapsed(), LIST_WITHIN);
}

#[tokio::test(start_paused = true)]
async fn ble_survey_does_not_list_when_scan_fails_otherwise() {
    for kind in [RadioErrorKind::Other, RadioErrorKind::Unauthorized, RadioErrorKind::PoweredOff] {
        let fake = listing_without_scan(kind);
        let failed = Err(RadioError::new(kind, POISON));
        assert_eq!(survey(&*fake.radio(), LISTEN_FOR).await, failed);
        assert_eq!(fake.did(), [Did::ScanStarted, Did::ScanStopped], "{kind:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn ble_link_waits_for_scan_slot_before_timing_scan_start() {
    // A phone's budget holds the start past `SCAN_START_WITHIN`, which is no failed start.
    let fake = radio([bridge_a()]);
    let start_at = Instant::now();
    let held = Duration::from_secs(20);
    fake.hold_scans_until(start_at + held);
    let mut handle = start(named(&fake));

    loop {
        match next(&mut handle).await {
            LinkEvent::Connected(info) => {
                assert_eq!(info.mac, MAC_A);
                break;
            }
            LinkEvent::Disconnected { reason, cause } => {
                panic!("a held start failed the try: {reason} ({cause:?})")
            }
            _ => {}
        }
    }
    assert_eq!(start_at.elapsed(), held);
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 1);
}

#[tokio::test(start_paused = true)]
async fn ble_survey_waits_for_scan_slot_before_timing_scan_start() {
    let fake = radio([bridge_a()]);
    let start_at = Instant::now();
    let held = Duration::from_secs(20);
    fake.hold_scans_until(start_at + held);

    let heard = survey(&*fake.radio(), LISTEN_FOR).await.expect("surveyed");
    assert_eq!(heard.found, [sighted(PEER_A, MAC_A, true)]);
    assert_eq!(start_at.elapsed(), held + LISTEN_FOR);
}

#[tokio::test(start_paused = true)]
async fn ble_scan_hears_bridge_when_it_advertises_after_listing_began() {
    // The listing at the end of the listen finds nothing, and the scan listens on.
    let late = FakeBridge { advertises: Some(Duration::from_secs(5)), ..bridge_a() };
    let fake = radio([late]);
    let start_at = Instant::now();
    let mut handle = start(BleTransport::new(fake.radio()));

    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(start_at.elapsed(), Duration::from_secs(5));
}

// Settling.

#[tokio::test(start_paused = true)]
async fn ble_link_reconnects_to_settled_peer_without_scan_when_link_drops() {
    let fake = radio([bridge_a()]);
    let mut handle = start(BleTransport::new(fake.radio()));
    connected(&mut handle).await;

    fake.drop_link(PEER_A);
    assert_eq!(reason(&mut handle).await, BLUETOOTH_DROPPED);
    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 1);
    assert_eq!(count(&fake, |did| matches!(did, Did::Connect(peer, _) if peer == PEER_A)), 2);
}

/// A run on the OS `traits` describe, settled on bridge A, whose link then drops with A's
/// connects never completing, as a bond only this host holds does on macOS. Read through the
/// settled try's timeout.
async fn settled_then_timed_out(traits: crate::pipe::RadioTraits) -> (FakeRadio, LinkHandle) {
    let fake = radio_on(traits, [bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    fake.set_connects(PEER_A, Connects::Never);
    fake.drop_link(PEER_A);
    assert_eq!(reason(&mut handle).await, BLUETOOTH_DROPPED);
    // Nothing has been heard yet, so the first timeout gives power and range.
    assert_eq!(reason(&mut handle).await, connect_timeout_text("44:C0", false, traits.macos));
    (fake, handle)
}

#[tokio::test(start_paused = true)]
async fn ble_link_scans_for_settled_bridge_when_settled_connect_times_out_on_macos() {
    let (fake, mut handle) = settled_then_timed_out(MACOS).await;

    assert_eq!(reason(&mut handle).await, connect_timeout_text("44:C0", true, true));
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 2);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reconnects_without_scan_again_when_rescanned_bridge_answers_ready_on_macos() {
    let (fake, mut handle) = settled_then_timed_out(MACOS).await;

    fake.set_connects(PEER_A, Connects::Completes);
    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    let scans = count(&fake, |did| *did == Did::ScanStarted);
    assert_eq!(scans, 2, "the try after the timeout scanned");

    fake.drop_link(PEER_A);
    assert_eq!(reason(&mut handle).await, BLUETOOTH_DROPPED);
    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), scans);
}

#[tokio::test(start_paused = true)]
async fn ble_link_scans_again_when_rescanned_connection_ends_before_ready_on_macos() {
    // A completed connect proves no bond; only a `Ready` ends the rescan.
    let (fake, mut handle) = settled_then_timed_out(MACOS).await;

    fake.set_connects(PEER_A, Connects::Completes);
    fake.set_subscribes(PEER_A, Subscribes::NotBonded);
    let not_bonded = TransportError::NotBonded { bridge: "44:C0".to_owned() }.to_string();
    assert_eq!(reason(&mut handle).await, not_bonded);
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 2);

    fake.set_subscribes(PEER_A, Subscribes::Answers);
    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 3, "the next try scanned again");
}

#[tokio::test(start_paused = true)]
async fn ble_link_announces_pairing_wait_when_rescanned_subscription_is_slow_on_macos() {
    // The timeout's text told the operator to pair again, so the rescanned connect waits on
    // macOS's Connect dialog. The operator clicks it 15 s in, past `CONNECT_WITHIN`.
    let (fake, mut handle) = settled_then_timed_out(MACOS).await;

    fake.set_connects(PEER_A, Connects::Completes);
    fake.set_subscribes(PEER_A, Subscribes::After(Duration::from_secs(15)));
    let waiting = (pairing_notice("44:C0", true), DisconnectCause::AwaitingPairing);
    assert_eq!(disconnected(&mut handle).await, waiting);
    let through = (ready_notice("44:C0"), DisconnectCause::AwaitingReady);
    assert_eq!(disconnected(&mut handle).await, through, "the subscription did not time out");
    assert!(matches!(next(&mut handle).await, LinkEvent::Connected(_)));
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_not_found_when_settled_bridge_stops_advertising_on_macos() {
    let (fake, mut handle) = settled_then_timed_out(MACOS).await;

    fake.set_advertises(PEER_A, None);
    let not_found = TransportError::NotFound { bridge: Some("44:C0".to_owned()), secs: 12 };
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason, cause), (not_found.to_string(), DisconnectCause::NotAdvertising));
}

#[tokio::test(start_paused = true)]
async fn ble_link_keeps_settled_reconnect_when_settled_connect_times_out_on_linux() {
    // BlueZ connects in this state, so a timeout there names no bond.
    let (fake, mut handle) = settled_then_timed_out(LINUX).await;

    assert_eq!(reason(&mut handle).await, connect_timeout_text("44:C0", false, false));
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 1);
}

#[tokio::test(start_paused = true)]
async fn ble_link_refuses_bridge_when_ready_names_another_address() {
    // It shares only the octets its id carries.
    let other: Mac = [0x02, 0x00, 0x5E, 0x77, 0x44, 0xC0];
    let fake = radio([FakeBridge { ready_mac: Some(other), ..bridge_a() }]);
    let named = spec("02:00:5E:10:44:C0");
    let mut handle = start(BleTransport::with_spec(fake.radio(), named.clone()));

    // Its last two octets alone, which the named address shares: never a full address.
    let wrong = "another device ending in 44:C0 answered, not the one named";
    assert_eq!(reason(&mut handle).await, wrong);
}

#[tokio::test(start_paused = true)]
async fn ble_link_remembers_address_when_ready_proves_bridge() {
    let fake = radio([bridge_a()]);
    let memory = BridgeMemory::none();
    let mut handle = start(named(&fake).remember_in(memory.clone()));

    connected(&mut handle).await;
    assert_eq!(memory.recall(), Some(MAC_A));
    assert_eq!(memory.recall_bluetooth().as_deref(), Some(PEER_A));
}

// Connecting and subscribing.

#[tokio::test(start_paused = true)]
async fn ble_link_abandons_connect_when_it_does_not_complete_in_time() {
    let fake = radio([FakeBridge { connects: Connects::Never, ..bridge_a() }]);
    let start_at = Instant::now();
    let mut handle = start(named(&fake));

    assert_eq!(reason(&mut handle).await, connect_timeout_text("44:C0", true, false));
    assert_eq!(start_at.elapsed(), CONNECT_WITHIN);
    let tail = [Did::Connect(PEER_A.into(), true), Did::Abandon(PEER_A.into())];
    assert_eq!(fake.did()[2..4], tail);
}

#[tokio::test(start_paused = true)]
async fn ble_link_names_stale_bond_when_heard_bridge_times_out_on_macos() {
    let fake = radio_on(MACOS, [FakeBridge { connects: Connects::Never, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(reason(&mut handle).await, connect_timeout_text("44:C0", true, true));
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_connect_failure_when_os_refuses() {
    let gone = Connects::Fails("Peripheral no longer available".to_owned());
    let fake = radio([FakeBridge { connects: gone, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason.as_str(), cause), (CONNECT_FAILED, DisconnectCause::Other));
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_radio_off_and_retries_when_connect_fails_powered_off() {
    let off = Connects::FailsAs(RadioErrorKind::PoweredOff, "Bluetooth is off".to_owned());
    let fake = radio([FakeBridge { connects: off, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    for _ in 0..2 {
        let (reason, cause) = disconnected(&mut handle).await;
        assert_eq!(reason, crate::reasons::RADIO_OFF);
        assert_eq!(cause, DisconnectCause::RadioOff);
    }
    assert_eq!(count(&fake, |did| matches!(did, Did::Connect(..))), 2, "tried again");
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_not_authorized_when_connect_fails_unauthorized() {
    let denied = Connects::FailsAs(RadioErrorKind::Unauthorized, "not allowed".to_owned());
    let fake = radio([FakeBridge { connects: denied, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!(reason, crate::reasons::NOT_ALLOWED);
    assert_eq!(cause, DisconnectCause::NotAuthorized);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_stale_bond_when_connect_fails_peer_forgot_bond() {
    let text = "Peer removed pairing information";
    let forgot = Connects::FailsAs(RadioErrorKind::PeerForgotBond, text.to_owned());
    let fake = radio([FakeBridge { connects: forgot, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!(reason, crate::reasons::DEVICE_FORGOT);
    assert_eq!(cause, DisconnectCause::StaleBond);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_no_link_service_when_bridge_offers_none() {
    let fake = radio([FakeBridge { discovers: Discovers::NoService, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(reason(&mut handle).await, "44:C0 did not answer as a wartui device over Bluetooth");
    assert_eq!(fake.did().last(), Some(&Did::Close { unsubscribe: false }));
}

/// The first reason given by a transport that `named` its device, `bridge`, and reaches it by its
/// remembered address, with none of its octets heard.
async fn unheard_down(named: &str, bridge: FakeBridge) -> String {
    let bridge = FakeBridge { advertises: None, recalled: true, recalls_octets: false, ..bridge };
    let fake = radio([bridge]);
    let memory = BridgeMemory::holding(Some(MAC_A)).on_bluetooth(Some(PEER_A.to_owned()));
    let transport = BleTransport::with_spec(fake.radio(), spec(named)).remember_in(memory);
    let reason = first_down(transport).await;
    // A scan would have heard the octets.
    assert_eq!(fake.did()[..2], [Did::Recall(PEER_A.into()), Did::Connect(PEER_A.into(), true)]);
    assert_eq!(count(&fake, |did| *did == Did::ScanStarted), 0);
    reason
}

/// Bridge A's whole address, as a phone names the device it remembers.
const WHOLE_A: &str = "02:00:5E:10:44:C0";

#[tokio::test(start_paused = true)]
async fn ble_link_names_last_two_octets_when_connect_to_unheard_device_times_out() {
    let bridge = FakeBridge { connects: Connects::Never, ..bridge_a() };
    assert_eq!(unheard_down(WHOLE_A, bridge).await, connect_timeout_text("44:C0", false, false));
}

#[tokio::test(start_paused = true)]
async fn ble_link_names_last_two_octets_when_unheard_device_drops_before_answer() {
    let dropped = Subscribes::FailsAs(RadioErrorKind::Disconnected, POISON);
    let bridge = FakeBridge { subscribes: dropped, ..bridge_a() };
    assert_eq!(unheard_down(WHOLE_A, bridge).await, dropped_before_answer("44:C0"));
}

#[tokio::test(start_paused = true)]
async fn ble_link_names_last_two_octets_when_unheard_device_stays_silent() {
    let bridge = FakeBridge { subscribes: Subscribes::Never, ..bridge_a() };
    assert_eq!(unheard_down(WHOLE_A, bridge).await, did_not_answer("44:C0"));
}

#[tokio::test(start_paused = true)]
async fn ble_link_names_last_two_octets_when_unheard_device_offers_no_link_service() {
    let bridge = FakeBridge { discovers: Discovers::NoService, ..bridge_a() };
    assert_eq!(unheard_down(WHOLE_A, bridge).await, not_a_device("44:C0"));
}

#[tokio::test(start_paused = true)]
async fn ble_link_names_last_two_octets_when_unheard_device_is_named_by_three() {
    let bridge = FakeBridge { discovers: Discovers::NoService, ..bridge_a() };
    assert_eq!(unheard_down("10:44:C0", bridge).await, not_a_device("44:C0"));
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_not_bonded_when_subscription_is_refused_for_bonding() {
    let fake = radio([FakeBridge { subscribes: Subscribes::NotBonded, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!(reason, TransportError::NotBonded { bridge: "44:C0".to_owned() }.to_string());
    assert_eq!(cause, DisconnectCause::NotBonded);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_maybe_not_bonded_when_link_drops_ten_seconds_after_connect_before_ready()
{
    // The C6 drops an unbonded central about 10 s after it connects.
    let fake = radio([FakeBridge { answers: None, ..bridge_a() }]);
    let mut handle = start(named(&fake));
    tokio::time::sleep(Duration::from_secs(10)).await;

    fake.drop_link(PEER_A);
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!(reason, TransportError::MaybeNotBonded { bridge: "44:C0".to_owned() }.to_string());
    assert_eq!(cause, DisconnectCause::MaybeNotBonded);
}

#[tokio::test(start_paused = true)]
async fn ble_link_logs_cause_when_device_refuses_phone() {
    // The reason names the terminal's remedy, so a phone's logcat goes by the cause beside it.
    let log = Captured::start();
    let refused = Connects::FailsAs(RadioErrorKind::PairingFailed, GATT_257.to_owned());
    let fake = radio_on(PHONE, [FakeBridge { connects: refused, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(disconnected(&mut handle).await, maybe_refused());
    let lines = log.lines_with("Bluetooth link down");
    assert_eq!(lines.len(), 1, "one line in {lines:?}");
    assert!(lines[0].contains("cause=MaybeNotBonded"), "no cause in {}", lines[0]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_logs_cause_when_subscription_is_refused_for_bonding() {
    let log = Captured::start();
    let fake = radio_on(PHONE, [FakeBridge { subscribes: Subscribes::NotBonded, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::NotBonded);
    let lines = log.lines_with("Bluetooth link down");
    assert_eq!(lines.len(), 1, "one line in {lines:?}");
    assert!(lines[0].contains("cause=NotBonded"), "no cause in {}", lines[0]);
}

/// Android 17's words for a link that ended as it paired.
const GATT_257: &str = "the link ended: Android gave no reason (GATT status 257)";

/// The reason and cause of a link that may have been refused for want of a bond.
fn maybe_refused() -> (String, DisconnectCause) {
    let reason = TransportError::MaybeNotBonded { bridge: "44:C0".to_owned() }.to_string();
    (reason, DisconnectCause::MaybeNotBonded)
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_maybe_not_bonded_when_pairing_fails_before_subscription() {
    // The C6 drops a central that pairs outside its window within a second, too soon for the
    // timing to name it: the adapter's kind does.
    let failed = Subscribes::FailsAs(RadioErrorKind::PairingFailed, GATT_257);
    let fake = radio_on(PHONE, [FakeBridge { subscribes: failed, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(disconnected(&mut handle).await, maybe_refused());
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_maybe_not_bonded_when_pairing_fails_at_connect() {
    let failed = Connects::FailsAs(RadioErrorKind::PairingFailed, GATT_257.to_owned());
    let fake = radio_on(PHONE, [FakeBridge { connects: failed, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(disconnected(&mut handle).await, maybe_refused());
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_maybe_not_bonded_when_link_drops_as_pairing_fails_before_ready() {
    // A second in: the timing alone would name nothing.
    let fake = radio_on(PHONE, [FakeBridge { answers: None, ..bridge_a() }]);
    let mut handle = start(named(&fake));
    tokio::time::sleep(Duration::from_secs(1)).await;

    fake.drop_link_as(PEER_A, RadioError::new(RadioErrorKind::PairingFailed, GATT_257));
    assert_eq!(disconnected(&mut handle).await, maybe_refused());
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_other_when_bonded_link_drops_before_subscription() {
    let dropped = Subscribes::FailsAs(RadioErrorKind::Disconnected, GATT_257);
    let fake = radio_on(PHONE, [FakeBridge { subscribes: dropped, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!(reason, "the Bluetooth connection to 44:C0 dropped before the device answered");
    assert_eq!(cause, DisconnectCause::Other);
}

#[tokio::test(start_paused = true)]
async fn ble_link_retries_when_pairing_fails() {
    let failed = Subscribes::FailsAs(RadioErrorKind::PairingFailed, GATT_257);
    let fake = radio_on(PHONE, [FakeBridge { subscribes: failed, ..bridge_a() }]);
    let mut handle = start(named(&fake));
    assert_eq!(disconnected(&mut handle).await, maybe_refused());

    // The operator power-cycles the device, which opens its pairing window.
    fake.set_subscribes(PEER_A, Subscribes::Answers);
    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    let tries = [Did::Connect(PEER_A.into(), true), Did::Connect(PEER_A.into(), true)];
    assert_eq!(connects(&fake), tries);
}

#[tokio::test(start_paused = true)]
async fn ble_link_keeps_radio_off_when_link_drops_powered_off_before_ready() {
    // Inside the unbonded drop's timing, but the OS named why.
    let fake = radio([FakeBridge { answers: None, ..bridge_a() }]);
    let mut handle = start(named(&fake));
    tokio::time::sleep(Duration::from_secs(10)).await;

    fake.drop_link_as(PEER_A, RadioError::new(RadioErrorKind::PoweredOff, "Bluetooth is off"));
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason.as_str(), cause), (crate::reasons::RADIO_OFF, DisconnectCause::RadioOff));
}

#[tokio::test(start_paused = true)]
async fn ble_link_does_not_guess_bonding_when_os_already_held_the_link() {
    // Nothing says when the C6's deadline started.
    let held = FakeBridge { answers: None, connects: Connects::AlreadyHeld, ..bridge_a() };
    let fake = radio([held]);
    let mut handle = start(named(&fake));
    tokio::time::sleep(Duration::from_secs(10)).await;

    fake.drop_link(PEER_A);
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!(reason, BLUETOOTH_DROPPED);
    assert_eq!(cause, DisconnectCause::Other);
}

#[tokio::test(start_paused = true)]
async fn ble_link_announces_pairing_wait_when_os_pairs_and_subscription_is_slow() {
    // The operator clicks Connect 10 s in.
    let slow = Subscribes::After(Duration::from_secs(10));
    let fake = radio_on(MACOS, [FakeBridge { subscribes: slow, ..bridge_a() }]);
    let start_at = Instant::now();
    let mut handle = start(named(&fake));

    let waiting = (pairing_notice("44:C0", true), DisconnectCause::AwaitingPairing);
    assert_eq!(disconnected(&mut handle).await, waiting);
    assert_eq!(start_at.elapsed(), PAIRING_NOTICE_AFTER);
    let through = (ready_notice("44:C0"), DisconnectCause::AwaitingReady);
    assert_eq!(disconnected(&mut handle).await, through);
    assert!(matches!(next(&mut handle).await, LinkEvent::Connected(_)));
    assert_eq!(start_at.elapsed(), Duration::from_secs(10));
}

#[tokio::test(start_paused = true)]
async fn ble_link_sends_no_pairing_notice_when_run_has_settled() {
    // A bridge that answered a `Ready` holds this host's bond.
    let fake = radio_on(MACOS, [bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    fake.set_subscribes(PEER_A, Subscribes::After(Duration::from_secs(5)));
    fake.drop_link(PEER_A);
    assert_eq!(reason(&mut handle).await, BLUETOOTH_DROPPED);
    assert!(matches!(next(&mut handle).await, LinkEvent::Connected(_)), "no notice between");
}

#[tokio::test(start_paused = true)]
async fn ble_link_sends_no_pairing_notice_when_try_may_not_pair() {
    // A run the library started by itself, as a phone's connect at launch.
    let slow = Subscribes::After(Duration::from_secs(5));
    let fake = radio_on(PHONE, [FakeBridge { subscribes: slow, ..bridge_a() }]);
    let mut handle = start(named(&fake).may_pair(false));

    assert!(matches!(next(&mut handle).await, LinkEvent::Connected(_)), "no notice before");
}

/// The connects the driver asked for, each with whether it may pair.
fn connects(fake: &FakeRadio) -> Vec<Did> {
    fake.did().into_iter().filter(|did| matches!(did, Did::Connect(..))).collect()
}

/// Whether the transport has ended: the handle's events end, and nothing else comes.
async fn ended(handle: &mut LinkHandle) -> bool {
    let event = tokio::time::timeout(WITHIN, handle.recv()).await.expect("in time");
    event.is_none()
}

/// The reason a connect gives when the fake OS holds no bond and may not pair.
const NO_BOND: &str = crate::reasons::HOST_FORGOT;

#[tokio::test(start_paused = true)]
async fn ble_link_ends_without_retry_when_settled_reconnect_finds_no_pairing() {
    // The operator forgot the device in the phone's settings while the link was up.
    let fake = radio_on(PHONE, [bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    fake.set_bonded_here(PEER_A, false);
    fake.drop_link(PEER_A);
    assert_eq!(reason(&mut handle).await, BLUETOOTH_DROPPED);
    assert_eq!(disconnected(&mut handle).await, (NO_BOND.to_owned(), DisconnectCause::NoBond));
    assert!(ended(&mut handle).await);

    tokio::time::sleep(MAX_RETRY_DELAY * 3).await;
    let want = [Did::Connect(PEER_A.into(), true), Did::Connect(PEER_A.into(), false)];
    assert_eq!(connects(&fake), want);
}

#[tokio::test(start_paused = true)]
async fn ble_link_pairs_when_operator_connect_finds_no_pairing() {
    let fake = radio_on(PHONE, [FakeBridge { bonded_here: false, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    assert_eq!(connects(&fake), [Did::Connect(PEER_A.into(), true)]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_ends_without_retry_when_launch_connect_finds_no_pairing() {
    let fake = radio_on(PHONE, [FakeBridge { bonded_here: false, ..bridge_a() }]);
    let mut handle = start(named(&fake).may_pair(false));

    assert_eq!(disconnected(&mut handle).await, (NO_BOND.to_owned(), DisconnectCause::NoBond));
    assert!(ended(&mut handle).await);
    tokio::time::sleep(MAX_RETRY_DELAY * 3).await;
    assert_eq!(connects(&fake), [Did::Connect(PEER_A.into(), false)]);
}

/// What a pairing request the operator did not accept reports.
fn not_accepted() -> (String, DisconnectCause) {
    let line = "the pairing request was not accepted; connect again to pair";
    (line.to_owned(), DisconnectCause::PairingNotAccepted)
}

#[tokio::test(start_paused = true)]
async fn ble_link_ends_without_retry_when_operator_declines_pairing() {
    // Android leaves the link up, so its adapter fails the waiting subscription.
    let log = Captured::start();
    let declined = Subscribes::FailsAs(RadioErrorKind::PairingNotAccepted, POISON);
    let fake = radio_on(PHONE, [FakeBridge { subscribes: declined, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(disconnected(&mut handle).await, not_accepted());
    assert!(ended(&mut handle).await);
    tokio::time::sleep(REFUSED_RETRY_MAX * 3).await;
    assert_eq!(connects(&fake), [Did::Connect(PEER_A.into(), true)]);
    let lines = log.lines_with("Bluetooth link down");
    assert_eq!(lines.len(), 1, "one line in {lines:?}");
    assert!(lines[0].contains("cause=PairingNotAccepted"), "no cause in {}", lines[0]);
    assert!(lines[0].contains(POISON), "the stack's words are for the log: {}", lines[0]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_ends_without_retry_when_pairing_request_lapses() {
    // Nobody answers, and the C6 ends the link at its deadline. The adapter names a failed
    // pairing, as it does for a refusal, which comes within a second.
    let log = Captured::start();
    let after = Duration::from_secs(29);
    let lapsed = Subscribes::FailsAfter(after, RadioErrorKind::PairingFailed, POISON);
    let fake = radio_on(PHONE, [FakeBridge { subscribes: lapsed, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    let waiting = (pairing_notice("44:C0", false), DisconnectCause::AwaitingPairing);
    assert_eq!(disconnected(&mut handle).await, waiting);
    assert_eq!(disconnected(&mut handle).await, not_accepted());
    assert!(ended(&mut handle).await);
    tokio::time::sleep(REFUSED_RETRY_MAX * 3).await;
    assert_eq!(connects(&fake), [Did::Connect(PEER_A.into(), true)]);
    let lines = log.lines_with("Bluetooth link down");
    assert_eq!(lines.len(), 1, "one line in {lines:?}");
    assert!(lines[0].contains(POISON), "the stack's words are for the log: {}", lines[0]);
}

/// What a phone reports, past the notice of its pairing wait, when its subscription fails as
/// `kind` after `after`, with the fake and the handle to go on with.
async fn after_pairing_notice(
    after: Duration,
    kind: RadioErrorKind,
) -> (FakeRadio, LinkHandle, (String, DisconnectCause)) {
    let subscribes = Subscribes::FailsAfter(after, kind, POISON);
    let fake = radio_on(PHONE, [FakeBridge { subscribes, ..bridge_a() }]);
    let mut handle = start(named(&fake));
    let waiting = (pairing_notice("44:C0", false), DisconnectCause::AwaitingPairing);
    assert_eq!(disconnected(&mut handle).await, waiting);
    let down = disconnected(&mut handle).await;
    (fake, handle, down)
}

#[tokio::test(start_paused = true)]
async fn ble_link_retries_when_pairing_fails_after_notice_and_before_deadline() {
    // The operator accepted, and range or a restart of the device then ended the link, which
    // Android 13 does not tell from a failed pairing.
    let after = Duration::from_secs(13);
    let (fake, mut handle, down) = after_pairing_notice(after, RadioErrorKind::PairingFailed).await;
    assert_eq!(down, maybe_refused());

    fake.set_subscribes(PEER_A, Subscribes::Answers);
    assert_eq!(connected(&mut handle).await.mac, MAC_A);
    let tries = [Did::Connect(PEER_A.into(), true), Did::Connect(PEER_A.into(), true)];
    assert_eq!(connects(&fake), tries);
    assert_eq!(gaps(&fake), [after + REFUSED_RETRY_FIRST]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reads_pairing_failure_as_lapse_only_when_lapse_is_due() {
    let short = LAPSED_AFTER - Duration::from_millis(1);
    let (_fake, _handle, down) = after_pairing_notice(short, RadioErrorKind::PairingFailed).await;
    assert_eq!(down, maybe_refused());

    let (_fake, mut handle, down) =
        after_pairing_notice(LAPSED_AFTER, RadioErrorKind::PairingFailed).await;
    assert_eq!(down, not_accepted());
    assert!(ended(&mut handle).await);
}

#[tokio::test(start_paused = true)]
async fn ble_link_ends_without_retry_when_operator_declines_pairing_after_notice() {
    let after = Duration::from_secs(5);
    let (fake, mut handle, down) =
        after_pairing_notice(after, RadioErrorKind::PairingNotAccepted).await;
    assert_eq!(down, not_accepted());
    assert!(ended(&mut handle).await);
    tokio::time::sleep(REFUSED_RETRY_MAX * 3).await;
    assert_eq!(connects(&fake), [Did::Connect(PEER_A.into(), true)]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_other_and_retries_when_link_drops_during_pairing_wait() {
    // The OS names a lost link, not a failed pairing, so nothing says the request lapsed.
    let after = PAIRING_NOTICE_AFTER + Duration::from_secs(2);
    let dropped = Subscribes::FailsAfter(after, RadioErrorKind::Disconnected, POISON);
    let fake = radio_on(PHONE, [FakeBridge { subscribes: dropped, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::AwaitingPairing);
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!(reason, "the Bluetooth connection to 44:C0 dropped before the device answered");
    assert_eq!(cause, DisconnectCause::Other);
    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::AwaitingPairing, "tried again");
    assert_eq!(connects(&fake).len(), 2);
}

// Serving.

#[tokio::test(start_paused = true)]
async fn ble_link_asks_identify_every_second_when_no_ready_answers() {
    let fake = radio([FakeBridge { answers: None, ..bridge_a() }]);
    let start_at = Instant::now();
    let _handle = start(named(&fake));
    tokio::time::sleep(Duration::from_millis(3500)).await;

    let at: Vec<Duration> = (0..4).map(|n| IDENTIFY_EVERY * n).collect();
    assert_eq!(identifies_at(&fake, start_at), at);
}

#[tokio::test(start_paused = true)]
async fn ble_link_leads_first_write_with_zero_when_connection_is_new() {
    // The `0x00` ends whatever partial frame the P4 held from an earlier attachment.
    let fake = radio([FakeBridge { answers: Some(1), ..bridge_a() }]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;
    let first = writes(&fake);
    assert_eq!(first.len(), 2, "{first:?}");
    assert_eq!(first[0].0[0], 0x00);
    assert_ne!(first[1].0[0], 0x00, "only the connection's first frame");

    fake.drop_link(PEER_A);
    connected(&mut handle).await;
    assert_eq!(writes(&fake)[2].0[0], 0x00, "and the next connection's");
}

#[tokio::test(start_paused = true)]
async fn ble_link_stops_asking_when_ready_answers() {
    let fake = radio([FakeBridge { answers: Some(2), ..bridge_a() }]);
    let start_at = Instant::now();
    let mut handle = start(named(&fake));

    connected(&mut handle).await;
    assert_eq!(start_at.elapsed(), IDENTIFY_EVERY * 2);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(identifies(&fake), 3);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_takeover_and_stays_subscribed_when_usb_host_takes_bridge() {
    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    fake.take_over(PEER_A);
    let took = (crate::USB_TOOK_DEVICE.to_owned(), DisconnectCause::UsbTookBridge);
    assert_eq!(disconnected(&mut handle).await, took);
    let taken_at = Instant::now();
    // The stream starts afresh at the handback, so its `Ready` is reported.
    assert!(matches!(next(&mut handle).await, LinkEvent::Connected(_)));
    assert_eq!(taken_at.elapsed(), IDENTIFY_EVERY, "asked a period later");
    assert_eq!(identifies(&fake), 2);
    assert_eq!(count(&fake, |did| matches!(did, Did::Connect(..))), 1);
    assert_eq!(count(&fake, |did| matches!(did, Did::Close { .. })), 0);
}

#[tokio::test(start_paused = true)]
async fn ble_link_drops_queued_commands_when_ready_arrives() {
    // A command queued before the `Ready` is stale by then.
    let fake = radio([FakeBridge { answers: Some(1), ..bridge_a() }]);
    let mut handle = start(named(&fake));
    tokio::time::sleep(Duration::from_millis(500)).await;
    handle.send_bulk(HostToBridge::GetStatus).expect("queued");

    connected(&mut handle).await;
    assert_eq!(handle.written_count(), 1, "counted done");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!fake.frames().contains(&HostToBridge::GetStatus), "{:?}", fake.frames());
}

#[tokio::test(start_paused = true)]
async fn ble_link_ends_group_with_request_when_commands_are_written() {
    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;
    let before = writes(&fake).len();

    let sent = [to_node(200), to_node(200), to_node(200)];
    for cmd in &sent {
        handle.send_bulk(cmd.clone()).expect("queued");
    }
    until(|| handle.written_count() == 3).await;
    let group: Vec<WriteKind> = writes(&fake)[before..].iter().map(|(_, kind)| *kind).collect();
    assert_eq!(group, [WriteKind::Command, WriteKind::Command, WriteKind::Request]);
    assert_eq!(fake.frames()[1..], sent);
}

#[tokio::test(start_paused = true)]
async fn ble_link_counts_commands_done_when_group_is_answered() {
    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    handle.send_bulk(HostToBridge::GetStatus).expect("queued");
    until(|| handle.written_count() == 1).await;
    assert_eq!(fake.frames(), [HostToBridge::Identify, HostToBridge::GetStatus]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_ends_connection_when_write_is_not_answered_in_time() {
    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    fake.set_writes(PEER_A, Writes::NeverAnswered);
    handle.send_bulk(HostToBridge::GetStatus).expect("queued");
    let sent_at = Instant::now();
    assert_eq!(reason(&mut handle).await, STOPPED_ANSWERING);
    assert_eq!(sent_at.elapsed(), WRITE_WITHIN);
    assert_eq!(handle.written_count(), 1, "lost with the connection, so done");
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_not_bonded_when_write_request_is_refused_for_bonding() {
    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    fake.set_writes(PEER_A, Writes::Refused);
    handle.send_bulk(HostToBridge::GetStatus).expect("queued");
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!(reason, TransportError::NotBonded { bridge: "44:C0".to_owned() }.to_string());
    assert_eq!(cause, DisconnectCause::NotBonded);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_disconnect_when_bridge_drops() {
    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    fake.drop_link(PEER_A);
    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason.as_str(), cause), (BLUETOOTH_DROPPED, DisconnectCause::Other));
    assert_eq!(fake.did().last(), Some(&Did::Close { unsubscribe: false }));
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_disconnect_when_os_says_link_is_gone() {
    // No disconnect event: only asking the OS says so.
    let fake = radio([bridge_a()]);
    let start_at = Instant::now();
    let mut handle = start(named(&fake));
    connected(&mut handle).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    fake.lose_link(PEER_A);
    assert_eq!(reason(&mut handle).await, BLUETOOTH_DROPPED);
    assert_eq!(start_at.elapsed(), ALIVE_EVERY);
}

#[tokio::test(start_paused = true)]
async fn ble_link_reassembles_frame_when_notifications_split_it() {
    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    let log = BridgeToHost::Log { message: LogStr::try_from("split across three").unwrap() };
    let bytes = frame(&log);
    let third = bytes.len() / 3;
    for piece in [&bytes[..third], &bytes[third..2 * third], &bytes[2 * third..]] {
        fake.notify(PEER_A, piece);
    }
    assert_eq!(next(&mut handle).await, LinkEvent::Message(log));
}

#[tokio::test(start_paused = true)]
async fn ble_link_doubles_retry_delay_when_failure_repeats() {
    let refused = Connects::Fails("refused".to_owned());
    let fake = radio([FakeBridge { connects: refused, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    for _ in 0..7 {
        reason(&mut handle).await;
    }
    let at = fake.connects_at();
    let gaps: Vec<Duration> = at.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let secs = Duration::from_secs;
    let want = [secs(1), secs(2), secs(4), secs(8), MAX_RETRY_DELAY, MAX_RETRY_DELAY];
    assert_eq!(gaps, want);
}

/// The waits between the tries `fake` saw start.
fn gaps(fake: &FakeRadio) -> Vec<Duration> {
    fake.connects_at().windows(2).map(|pair| pair[1] - pair[0]).collect()
}

#[tokio::test(start_paused = true)]
async fn ble_link_lengthens_wait_when_refusals_repeat() {
    // None of these can pair until a power-cycle opens the window, and on a phone each spends a
    // scan start the operator's TRY AGAIN needs.
    let refused = Connects::FailsAs(RadioErrorKind::PairingFailed, GATT_257.to_owned());
    let fake = radio_on(PHONE, [FakeBridge { connects: refused, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    for _ in 0..6 {
        assert_eq!(disconnected(&mut handle).await, maybe_refused());
    }
    let secs = Duration::from_secs;
    let want = [REFUSED_RETRY_FIRST, secs(20), secs(40), REFUSED_RETRY_MAX, REFUSED_RETRY_MAX];
    assert_eq!(gaps(&fake), want);
}

#[tokio::test(start_paused = true)]
async fn ble_link_returns_to_ordinary_wait_when_refusal_gives_way_to_other_failure() {
    let fails = || Connects::Fails("refused".to_owned());
    let fake = radio_on(PHONE, [FakeBridge { connects: fails(), ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::Other);
    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::Other);
    let refused = Connects::FailsAs(RadioErrorKind::PairingFailed, GATT_257.to_owned());
    fake.set_connects(PEER_A, refused);
    assert_eq!(disconnected(&mut handle).await, maybe_refused());
    fake.set_connects(PEER_A, fails());
    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::Other);
    assert_eq!(disconnected(&mut handle).await.1, DisconnectCause::Other);

    // The ordinary wait starts over after the refusal, rather than going on at 4 s.
    let secs = Duration::from_secs;
    assert_eq!(gaps(&fake), [secs(1), secs(2), REFUSED_RETRY_FIRST, secs(1)]);
}

// Closing.

#[tokio::test(start_paused = true)]
async fn ble_link_unsubscribes_and_closes_when_handle_is_dropped() {
    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    handle.close().await;
    assert_eq!(fake.did().last(), Some(&Did::Close { unsubscribe: true }));
}

#[tokio::test(start_paused = true)]
async fn ble_link_stops_scan_when_handle_is_dropped_while_scanning() {
    let fake = radio([]);
    let handle = start(named(&fake));
    tokio::time::sleep(Duration::from_secs(1)).await;

    handle.close().await;
    assert_eq!(fake.did(), [Did::ScanStarted, Did::ScanStopped]);
}

#[tokio::test(start_paused = true)]
async fn ble_link_abandons_connect_when_handle_is_dropped_while_connecting() {
    let fake = radio([FakeBridge { connects: Connects::Never, ..bridge_a() }]);
    let handle = start(named(&fake));
    tokio::time::sleep(Duration::from_secs(1)).await;

    handle.close().await;
    assert_eq!(fake.did().last(), Some(&Did::Abandon(PEER_A.into())));
    assert_eq!(count(&fake, |did| matches!(did, Did::Close { .. })), 0);
}

#[tokio::test(start_paused = true)]
async fn ble_link_closes_without_unsubscribe_when_handle_is_dropped_before_subscription() {
    let fake = radio([FakeBridge { subscribes: Subscribes::Never, ..bridge_a() }]);
    let handle = start(named(&fake));
    tokio::time::sleep(Duration::from_secs(1)).await;

    handle.close().await;
    assert_eq!(fake.did().last(), Some(&Did::Close { unsubscribe: false }));
}

// The stack's words.

/// A stack's words at their worst: a status, its jargon and a library's name.
const POISON: &str = "GATT status 257 CCCD D-Bus btleplug";

/// Every kind a radio call can fail as.
const KINDS: [RadioErrorKind; 13] = [
    RadioErrorKind::NoAdapter,
    RadioErrorKind::NotBonded,
    RadioErrorKind::Disconnected,
    RadioErrorKind::NoService,
    RadioErrorKind::PoweredOff,
    RadioErrorKind::Unauthorized,
    RadioErrorKind::LocationRefused,
    RadioErrorKind::LocationOff,
    RadioErrorKind::PeerForgotBond,
    RadioErrorKind::NoBond,
    RadioErrorKind::PairingFailed,
    RadioErrorKind::PairingNotAccepted,
    RadioErrorKind::Other,
];

/// That `text`, a line a screen shows, holds none of [`POISON`].
fn assert_plain(text: &str, what: &str) {
    assert_eq!(stack_words_in(text), None, "{what}: {text}");
    for word in ["257", "btleplug", "D-Bus", "CCCD"] {
        assert!(!text.contains(word), "{what}: {text}");
    }
}

/// The first `Disconnected` reason `transport` gives.
async fn first_down(transport: BleTransport) -> String {
    reason(&mut start(transport)).await
}

#[tokio::test(start_paused = true)]
async fn ble_link_keeps_stack_words_out_of_reason_when_search_call_fails() {
    for kind in KINDS {
        let error = || RadioError::new(kind, POISON);
        // The scan's start.
        let fake = radio([bridge_a()]);
        fake.fails(Call::Scan, error());
        assert_plain(&first_down(named(&fake)).await, &format!("scan, {kind:?}"));

        // The OS's listing, read once the listen is over.
        let late = FakeBridge { advertises: Some(Duration::from_secs(5)), ..bridge_a() };
        let fake = radio([late]);
        fake.fails(Call::Known, error());
        let unnamed = BleTransport::new(fake.radio());
        assert_plain(&first_down(unnamed).await, &format!("listing, {kind:?}"));

        // The recall of the remembered address.
        let fake = radio([FakeBridge { recalled: true, ..bridge_a() }]);
        fake.fails(Call::Recall, error());
        let memory = BridgeMemory::holding(Some(MAC_A)).on_bluetooth(Some(PEER_A.to_owned()));
        let transport = named(&fake).remember_in(memory);
        assert_plain(&first_down(transport).await, &format!("recall, {kind:?}"));
    }
}

#[tokio::test(start_paused = true)]
async fn ble_find_advertiser_keeps_stack_words_out_of_error_when_search_call_fails() {
    for kind in KINDS {
        for call in [Call::Scan, Call::Known] {
            let fake = radio([]);
            fake.fails(call, RadioError::new(kind, POISON));
            let failed = find_advertiser(&*fake.radio(), None, None).await;
            let error = failed.expect_err("the search failed");
            assert_plain(&error.to_string(), &format!("{call:?}, {kind:?}"));
            assert!(std::error::Error::source(&error).is_none(), "{call:?}, {kind:?}");
            if kind != RadioErrorKind::NoAdapter {
                assert_eq!(error.said(), Some(POISON), "kept for the log");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn ble_link_keeps_stack_words_out_of_reason_when_connection_call_fails() {
    for kind in KINDS {
        let connects = Connects::FailsAs(kind, POISON.to_owned());
        let fake = radio([FakeBridge { connects, ..bridge_a() }]);
        assert_plain(&first_down(named(&fake)).await, &format!("connect, {kind:?}"));

        let discovers = Discovers::FailsAs(kind, POISON);
        let fake = radio([FakeBridge { discovers, ..bridge_a() }]);
        assert_plain(&first_down(named(&fake)).await, &format!("discovery, {kind:?}"));

        let subscribes = Subscribes::FailsAs(kind, POISON);
        let fake = radio([FakeBridge { subscribes, ..bridge_a() }]);
        let what = format!("subscription, {kind:?}");
        assert_plain(&first_down(named(&fake)).await, &what);
    }
}

#[tokio::test(start_paused = true)]
async fn ble_link_keeps_stack_words_out_of_reason_when_link_fails_while_up() {
    for kind in KINDS {
        // A write.
        let fake = radio([bridge_a()]);
        let mut handle = start(named(&fake));
        connected(&mut handle).await;
        fake.set_writes(PEER_A, Writes::FailsAs(kind, POISON));
        handle.send_bulk(HostToBridge::GetStatus).expect("queued");
        assert_plain(&reason(&mut handle).await, &format!("write, {kind:?}"));

        // The stream's drop, after the `Ready` and before it.
        let fake = radio([bridge_a()]);
        let mut handle = start(named(&fake));
        connected(&mut handle).await;
        fake.drop_link_as(PEER_A, RadioError::new(kind, POISON));
        let (reason, cause) = disconnected(&mut handle).await;
        assert_plain(&reason, &format!("drop, {kind:?}"));
        // A failed pairing is worded as the device's refusal it may be, whatever call it ended,
        // and a kind the OS names says its cause's own line.
        let worded_apart = [
            RadioErrorKind::PairingFailed,
            RadioErrorKind::PoweredOff,
            RadioErrorKind::Unauthorized,
            RadioErrorKind::LocationRefused,
            RadioErrorKind::LocationOff,
            RadioErrorKind::PeerForgotBond,
            RadioErrorKind::NoBond,
            RadioErrorKind::PairingNotAccepted,
        ];
        if !worded_apart.contains(&kind) {
            assert_eq!(reason, BLUETOOTH_DROPPED, "{kind:?} ({cause:?})");
        }

        let fake = radio([FakeBridge { answers: None, ..bridge_a() }]);
        let mut handle = start(named(&fake));
        tokio::time::sleep(Duration::from_secs(1)).await;
        fake.drop_link_as(PEER_A, RadioError::new(kind, POISON));
        assert_plain(&disconnected(&mut handle).await.0, &format!("drop before Ready, {kind:?}"));
    }
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_radio_failed_when_search_radio_fails_as_other() {
    let fake = radio([bridge_a()]);
    fake.fails(Call::Scan, RadioError::new(RadioErrorKind::Other, POISON));
    let mut handle = start(named(&fake));

    let (reason, cause) = disconnected(&mut handle).await;
    assert_eq!((reason.as_str(), cause), (RADIO_NOT_RESPONDING, DisconnectCause::RadioFailed));
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_named_cause_when_search_radio_fails_as_a_kind_the_os_names() {
    let named_kinds = [
        (RadioErrorKind::PoweredOff, DisconnectCause::RadioOff, "Bluetooth is off; turn it on"),
        (
            RadioErrorKind::Unauthorized,
            DisconnectCause::NotAuthorized,
            "this app is not allowed to use Bluetooth; allow it in the system's settings",
        ),
        (
            RadioErrorKind::LocationRefused,
            DisconnectCause::LocationRefused,
            "the Bluetooth search needs precise location; allow it in the system's settings",
        ),
        (
            RadioErrorKind::LocationOff,
            DisconnectCause::LocationOff,
            "the Bluetooth search needs location, which is off; turn it on",
        ),
        (
            RadioErrorKind::PeerForgotBond,
            DisconnectCause::StaleBond,
            "the device has no pairing with this PC; remove the device in the system's \
             Bluetooth settings, then pair again",
        ),
        (
            RadioErrorKind::NoBond,
            DisconnectCause::NoBond,
            "this PC has no pairing with the device; connect again to pair",
        ),
        (
            RadioErrorKind::PairingNotAccepted,
            DisconnectCause::PairingNotAccepted,
            "the pairing request was not accepted; connect again to pair",
        ),
    ];
    for (kind, want, line) in named_kinds {
        let fake = radio([bridge_a()]);
        fake.fails(Call::Scan, RadioError::new(kind, POISON));
        let mut handle = start(named(&fake));
        let down = (line.to_owned(), want);
        assert_eq!(disconnected(&mut handle).await, down, "{kind:?}");
        // Each is retried, since its remedy needs no new link, but the two that only the
        // operator's Connect mends.
        if matches!(kind, RadioErrorKind::NoBond | RadioErrorKind::PairingNotAccepted) {
            assert!(ended(&mut handle).await, "{kind:?}");
        } else {
            assert_eq!(disconnected(&mut handle).await, down, "tried again, {kind:?}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn ble_link_reports_other_when_connect_radio_fails_as_other() {
    // The link's failure, not this host's radio's.
    let connects = Connects::FailsAs(RadioErrorKind::Other, POISON.to_owned());
    let fake = radio([FakeBridge { connects, ..bridge_a() }]);
    let mut handle = start(named(&fake));

    assert_eq!(
        disconnected(&mut handle).await,
        (CONNECT_FAILED.to_owned(), DisconnectCause::Other)
    );
}

#[tokio::test(start_paused = true)]
async fn ble_link_passes_drivers_own_line_through_when_it_fell_behind() {
    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;

    let behind = RadioError::new(RadioErrorKind::Other, crate::reasons::FELL_BEHIND);
    fake.drop_link_as(PEER_A, behind);
    let down = (crate::reasons::FELL_BEHIND.to_owned(), DisconnectCause::Other);
    assert_eq!(disconnected(&mut handle).await, down);
}

#[tokio::test(start_paused = true)]
async fn ble_link_says_causes_own_line_when_os_names_kind_past_the_search() {
    // The stage's line would tell the operator to check the device when Bluetooth is off.
    let connects = Connects::FailsAs(RadioErrorKind::PoweredOff, POISON.to_owned());
    let fake = radio([FakeBridge { connects, ..bridge_a() }]);
    let mut handle = start(named(&fake));
    let down = (crate::reasons::RADIO_OFF.to_owned(), DisconnectCause::RadioOff);
    assert_eq!(disconnected(&mut handle).await, down, "at connect");

    let fake = radio([bridge_a()]);
    let mut handle = start(named(&fake));
    connected(&mut handle).await;
    fake.drop_link_as(PEER_A, RadioError::new(RadioErrorKind::Unauthorized, POISON));
    let down = (crate::reasons::NOT_ALLOWED.to_owned(), DisconnectCause::NotAuthorized);
    assert_eq!(disconnected(&mut handle).await, down, "at a drop");
}
