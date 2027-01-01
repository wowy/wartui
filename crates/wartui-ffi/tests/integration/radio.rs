//! `Radio`, the phone's Bluetooth stack as the link driver's radio, driven as the driver drives
//! it, against a driver whose every request the test answers by hand.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{FutureExt as _, StreamExt as _};
use tokio::sync::mpsc;
use tokio::time::timeout;
use wartui_bridge::pipe::{self, Incoming, RadioError, RadioErrorKind, Sighting, WriteKind};
use wartui_bridge::reasons::FELL_BEHIND;
use wartui_ffi::{App, Completion, DriverError, Heard, PickerDriver, Radio, RadioDriver, Settings};
use wartui_mobile::{DeviceIntent, Intent};

use crate::common::config;

/// The longest any wait takes before the test fails rather than hangs.
const WAIT: Duration = Duration::from_secs(5);

/// The bridge's octets, as its id carries them.
const OCTETS: [u8; 2] = [0x44, 0xC0];

/// A request the driver was asked, with its id.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    Recall(u64),
    Known(u64),
    StartScan(u64),
    /// A connect, and whether it may pair.
    Connect(u64, bool),
    Subscribe(u64),
    Write(u64),
    /// A pick, and the key of the device to offer again.
    Pick(u64, Option<String>),
}

/// A driver that hands each request to the test, and throws from `known`.
struct Scripted {
    asked: mpsc::UnboundedSender<Asked>,
}

impl Scripted {
    fn ask(&self, asked: Asked) -> Result<(), DriverError> {
        let _ = self.asked.send(asked);
        Ok(())
    }
}

impl RadioDriver for Scripted {
    fn pairs_on_connect(&self) -> Result<bool, DriverError> {
        Ok(true)
    }
    fn recall(&self, request: u64, _key: String) -> Result<(), DriverError> {
        self.ask(Asked::Recall(request))
    }
    fn known(&self, request: u64) -> Result<(), DriverError> {
        self.ask(Asked::Known(request))
    }
    fn start_scan(&self, request: u64) -> Result<(), DriverError> {
        self.ask(Asked::StartScan(request))
    }
    fn stop_scan(&self) -> Result<(), DriverError> {
        Ok(())
    }
    fn connect(&self, request: u64, _peer: String, may_pair: bool) -> Result<(), DriverError> {
        self.ask(Asked::Connect(request, may_pair))
    }
    fn abandon(&self, _peer: String) -> Result<(), DriverError> {
        Ok(())
    }
    fn discover(&self, _request: u64, _peer: String) -> Result<(), DriverError> {
        Err(DriverError::Failed { detail: "no GATT client".to_owned() })
    }
    fn subscribe(&self, request: u64, _peer: String) -> Result<(), DriverError> {
        self.ask(Asked::Subscribe(request))
    }
    fn mtu(&self, _peer: String) -> Result<u16, DriverError> {
        Ok(185)
    }
    fn write(&self, request: u64, _: String, _: Vec<u8>, _: bool) -> Result<(), DriverError> {
        self.ask(Asked::Write(request))
    }
    fn is_connected(&self, _peer: String) -> Result<bool, DriverError> {
        Ok(true)
    }
    fn close(&self, _peer: String, _unsubscribe: bool) -> Result<(), DriverError> {
        Ok(())
    }
}

impl PickerDriver for Scripted {
    fn pick(&self, request: u64, again: Option<String>) -> Result<(), DriverError> {
        self.ask(Asked::Pick(request, again))
    }
}

/// A picker that throws.
struct Throwing;

impl PickerDriver for Throwing {
    fn pick(&self, _request: u64, _again: Option<String>) -> Result<(), DriverError> {
        Err(DriverError::Failed { detail: "no picker session".to_owned() })
    }
}

/// A radio over a [`Scripted`] driver and picker, and what both are asked.
fn picking() -> (Arc<Radio>, mpsc::UnboundedReceiver<Asked>) {
    let (asked, requests) = mpsc::unbounded_channel();
    let picker = Scripted { asked: asked.clone() };
    (Radio::with_picker(Arc::new(Scripted { asked }), Arc::new(picker)), requests)
}

/// What a pick through `radio` gives, with `again` offered again, once answered with `outcome`,
/// and the key the picker was given.
async fn pick(
    (radio, requests): (&Arc<Radio>, &mut mpsc::UnboundedReceiver<Asked>),
    again: Option<[u8; 2]>,
    outcome: Completion,
) -> (Result<Option<Sighting>, RadioError>, Option<String>) {
    let picker = radio.picker().expect("a picker");
    let picking = tokio::spawn(async move { picker.pick(again).await });
    let Asked::Pick(id, key) = next(requests).await else { panic!("not a pick") };
    radio.completed(id, outcome);
    (picking.await.expect("no panic"), key)
}

/// A radio over a [`Scripted`] driver, and what the driver is asked.
fn scripted() -> (Arc<Radio>, mpsc::UnboundedReceiver<Asked>) {
    let (asked, requests) = mpsc::unbounded_channel();
    (Radio::new(Arc::new(Scripted { asked })), requests)
}

/// The next request the driver was asked.
async fn next(requests: &mut mpsc::UnboundedReceiver<Asked>) -> Asked {
    timeout(WAIT, requests.recv()).await.expect("a request in time").expect("the driver lives")
}

/// A bridge heard advertising its id.
fn advertising(peer: &str) -> Heard {
    Heard { peer: peer.to_owned(), id: Some(OCTETS.to_vec()), name: None, live: true }
}

/// A scan under way: its stream, once the driver has answered.
async fn scanning(
    radio: &Arc<Radio>,
    requests: &mut mpsc::UnboundedReceiver<Asked>,
) -> futures_util::stream::BoxStream<'static, Sighting> {
    let scanner = Arc::clone(radio);
    let scan = tokio::spawn(async move { pipe::Radio::scan(&*scanner).await });
    let Asked::StartScan(id) = next(requests).await else { panic!("not a scan") };
    radio.completed(id, Completion::Done);
    scan.await.expect("no panic").expect("scanning")
}

/// A subscription to `peer`'s Up: its stream, once the driver has answered.
async fn subscribed(
    radio: &Arc<Radio>,
    requests: &mut mpsc::UnboundedReceiver<Asked>,
) -> futures_util::stream::BoxStream<'static, Incoming> {
    let connector = Arc::clone(radio);
    let link = tokio::spawn(async move {
        let mut connected = pipe::Radio::connect(&*connector, "p", true).await?;
        connected.connection.subscribe().await
    });
    let Asked::Connect(id, _) = next(requests).await else { panic!("not a connect") };
    radio.completed(id, Completion::Connected { made: true });
    let Asked::Subscribe(id) = next(requests).await else { panic!("not a subscription") };
    radio.completed(id, Completion::Done);
    link.await.expect("no panic").expect("subscribed")
}

/// What the peer's link dropping looks like.
fn gone() -> RadioError {
    RadioError::new(RadioErrorKind::Disconnected, "the peer went away")
}

/// A link to `p`, once the driver has answered the connect.
async fn connected(
    radio: &Arc<Radio>,
    requests: &mut mpsc::UnboundedReceiver<Asked>,
) -> Box<dyn pipe::Connection> {
    let connector = Arc::clone(radio);
    let connecting =
        tokio::spawn(async move { pipe::Radio::connect(&*connector, "p", true).await });
    let Asked::Connect(id, _) = next(requests).await else { panic!("not a connect") };
    radio.completed(id, Completion::Connected { made: true });
    connecting.await.expect("no panic").expect("connected").connection
}

#[tokio::test]
async fn radio_passes_may_pair_to_driver_when_connecting() {
    let (radio, mut requests) = scripted();
    for may_pair in [true, false] {
        let connector = Arc::clone(&radio);
        let connecting =
            tokio::spawn(async move { pipe::Radio::connect(&*connector, "p", may_pair).await });
        let Asked::Connect(id, asked) = next(&mut requests).await else { panic!("not a connect") };
        assert_eq!(asked, may_pair);
        radio.completed(id, Completion::Connected { made: true });
        assert!(connecting.await.expect("no panic").is_ok());
    }
}

#[tokio::test]
async fn radio_fails_connect_as_no_bond_when_phone_holds_no_pairing() {
    let (radio, mut requests) = scripted();
    let connector = Arc::clone(&radio);
    let connecting =
        tokio::spawn(async move { pipe::Radio::connect(&*connector, "p", false).await });
    let Asked::Connect(id, false) = next(&mut requests).await else { panic!("not a connect") };
    let error = RadioError::new(RadioErrorKind::NoBond, "no bond for p");
    radio.completed(id, Completion::Failed { error: error.clone() });
    let failed = connecting.await.expect("no panic").map(|_| ()).unwrap_err();
    assert_eq!(failed, error);
}

#[tokio::test]
async fn radio_fails_subscription_as_pairing_failed_when_phone_pairing_fails() {
    let (radio, mut requests) = scripted();
    let mut connection = connected(&radio, &mut requests).await;
    let subscribing = tokio::spawn(async move { connection.subscribe().await.map(|_| ()) });
    let Asked::Subscribe(id) = next(&mut requests).await else { panic!("not a subscription") };
    let error = RadioError::new(RadioErrorKind::PairingFailed, "the link ended as it paired");
    radio.completed(id, Completion::Failed { error: error.clone() });
    let failed = subscribing.await.expect("no panic").unwrap_err();
    assert_eq!(failed, error);
}

#[tokio::test]
async fn radio_fails_subscription_as_pairing_not_accepted_when_operator_declines_pairing() {
    let (radio, mut requests) = scripted();
    let mut connection = connected(&radio, &mut requests).await;
    let subscribing = tokio::spawn(async move { connection.subscribe().await.map(|_| ()) });
    let Asked::Subscribe(id) = next(&mut requests).await else { panic!("not a subscription") };
    let error = RadioError::new(RadioErrorKind::PairingNotAccepted, "the bond fell to none");
    radio.completed(id, Completion::Failed { error: error.clone() });
    let failed = subscribing.await.expect("no panic").unwrap_err();
    assert_eq!(failed, error);
}

#[tokio::test]
async fn radio_fails_request_when_driver_method_errs() {
    let (radio, mut requests) = scripted();
    let mut connection = connected(&radio, &mut requests).await;
    // The scripted driver throws from `discover`.
    let error = timeout(WAIT, connection.discover()).await.expect("at once").unwrap_err();
    assert_eq!(error.kind, RadioErrorKind::Other);
    assert!(error.text.contains("no GATT client"), "{error}");
}

#[tokio::test]
async fn radio_ignores_completion_when_request_was_given_up() {
    let (radio, mut requests) = scripted();
    let asker = Arc::clone(&radio);
    let given_up = tokio::spawn(async move {
        timeout(Duration::from_millis(50), pipe::Radio::known(&*asker)).await
    });
    let Asked::Known(old) = next(&mut requests).await else { panic!("not a listing") };
    assert!(given_up.await.expect("no panic").is_err(), "the driver gave up");
    radio.completed(old, Completion::Known { bridges: vec![advertising("late")] });

    // The next request waits on its own answer, not the late one.
    let asker = Arc::clone(&radio);
    let recalling = tokio::spawn(async move { pipe::Radio::recall(&*asker, "p").await });
    let Asked::Recall(id) = next(&mut requests).await else { panic!("not a recall") };
    assert_ne!(id, old);
    radio.completed(old, Completion::Recalled { known: true });
    radio.completed(id, Completion::Recalled { known: false });
    let recalled = timeout(WAIT, recalling).await.expect("in time").expect("no panic");
    assert_eq!(recalled, Ok(None));
}

#[tokio::test]
async fn radio_fails_request_when_completion_has_the_wrong_shape() {
    let (radio, mut requests) = scripted();
    let mut connection = connected(&radio, &mut requests).await;
    let bytes = [0u8; 4];
    let writing = connection.write(&bytes, WriteKind::Request);
    let answering = async {
        let Asked::Write(id) = next(&mut requests).await else { panic!("not a write") };
        radio.completed(id, Completion::Connected { made: true });
    };
    let (written, ()) = tokio::join!(writing, answering);
    let error = written.unwrap_err();
    assert_eq!(error.kind, RadioErrorKind::Other);
    assert!(error.text.contains("write") && error.text.contains("Connected"), "{error}");
}

#[tokio::test]
async fn radio_drops_heard_device_when_it_carries_no_id_and_was_never_identified() {
    let (radio, mut requests) = scripted();
    let mut sightings = scanning(&radio, &mut requests).await;
    radio.heard(Heard { peer: "stranger".to_owned(), id: None, name: None, live: true });
    radio.heard(advertising("device"));
    let first = timeout(WAIT, sightings.next()).await.expect("in time").expect("scanning");
    assert_eq!(first.peer, "device");
    assert_eq!(first.octets, OCTETS);
}

#[tokio::test]
async fn radio_keeps_octets_when_identified_device_is_listed_without_an_id() {
    let (radio, mut requests) = scripted();
    let mut sightings = scanning(&radio, &mut requests).await;
    radio.heard(advertising("device"));
    timeout(WAIT, sightings.next()).await.expect("in time").expect("scanning");

    let asker = Arc::clone(&radio);
    let listing = tokio::spawn(async move { pipe::Radio::known(&*asker).await });
    let Asked::Known(id) = next(&mut requests).await else { panic!("not a listing") };
    let listed = Heard { peer: "device".to_owned(), id: None, name: None, live: false };
    let unknown = Heard { peer: "stranger".to_owned(), id: None, name: None, live: false };
    radio.completed(id, Completion::Known { bridges: vec![listed, unknown] });
    let known = listing.await.expect("no panic").expect("listed");
    let expected = Sighting { peer: "device".to_owned(), octets: OCTETS, name: None, live: false };
    assert_eq!(known, vec![expected]);
}

#[tokio::test]
async fn radio_gives_picked_device_when_picker_answers() {
    let (radio, mut requests) = picking();
    let device = Completion::Picked { device: Some(advertising("p")) };
    let (picked, key) = pick((&radio, &mut requests), Some(OCTETS), device).await;
    let expected = Sighting { peer: "p".to_owned(), octets: OCTETS, name: None, live: true };
    assert_eq!(picked, Ok(Some(expected)));
    assert_eq!(key.as_deref(), Some("44:C0"));

    let closed = Completion::Picked { device: None };
    assert_eq!(pick((&radio, &mut requests), None, closed).await, (Ok(None), None));

    // A radio made without one has none to give.
    assert!(scripted().0.picker().is_none());
}

#[tokio::test]
async fn radio_hands_its_picker_to_app_when_app_starts_with_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, mut requests) = picking();
    let app = App::start(
        config(dir.path()),
        Some(radio),
        Settings::unsaved(),
        None,
        None,
        None,
        None,
        None,
        None,
    )
    .expect("the app starts");
    assert!(app.model().value.device.connect.find_hint.is_some());

    // With none remembered, the start asks for the devices set up.
    assert!(matches!(next(&mut requests).await, Asked::Known(_)));
    app.send(Intent::Device(DeviceIntent::FindBridges)).expect("the app takes it");
    assert!(matches!(next(&mut requests).await, Asked::Pick(_, None)));
    app.shutdown().await;
}

#[tokio::test]
async fn radio_wakes_wait_when_devices_change_before_or_after_it_begins() {
    let (radio, _requests) = picking();
    let picker = radio.picker().expect("a picker");
    let mut waiting = picker.changed();
    assert_eq!(waiting.as_mut().now_or_never(), None, "nothing changed yet");
    radio.devices_changed();
    timeout(WAIT, waiting).await.expect("a wait begun before the change");

    // Two with nothing waiting count as one.
    radio.devices_changed();
    radio.devices_changed();
    timeout(WAIT, picker.changed()).await.expect("a wait begun after the change");
    assert_eq!(picker.changed().now_or_never(), None, "the next wait is for the next change");
}

#[tokio::test]
async fn radio_fails_pick_when_answer_is_no_device_it_can_name() {
    let (radio, mut requests) = picking();
    let error = RadioError::new(RadioErrorKind::Unauthorized, "not allowed");
    let failed = Completion::Failed { error: error.clone() };
    assert_eq!(pick((&radio, &mut requests), None, failed).await.0, Err(error));

    let nameless = Heard { peer: "stranger".to_owned(), id: None, name: None, live: true };
    let nameless = Completion::Picked { device: Some(nameless) };
    for (outcome, said) in [(nameless, "no id"), (Completion::Done, "Done")] {
        let error = pick((&radio, &mut requests), None, outcome).await.0.unwrap_err();
        assert_eq!(error.kind, RadioErrorKind::Other);
        assert!(error.text.contains("pick") && error.text.contains(said), "{error}");
    }
}

#[tokio::test]
async fn radio_fails_pick_when_picker_method_errs() {
    let (asked, _requests) = mpsc::unbounded_channel();
    let radio = Radio::with_picker(Arc::new(Scripted { asked }), Arc::new(Throwing));
    let picker = radio.picker().expect("a picker");
    let error = timeout(WAIT, picker.pick(None)).await.expect("at once").unwrap_err();
    assert_eq!(error.kind, RadioErrorKind::Other);
    assert!(error.text.contains("no picker session"), "{error}");
}

#[tokio::test]
async fn radio_yields_notification_before_drop_when_both_are_queued() {
    let (radio, mut requests) = scripted();
    let mut incoming = subscribed(&radio, &mut requests).await;
    radio.notified("p".to_owned(), vec![1, 2, 3]);
    radio.dropped("p".to_owned(), gone());
    let read = timeout(WAIT, incoming.by_ref().collect::<Vec<_>>()).await.expect("ended in time");
    assert_eq!(read, vec![Incoming::Notified(vec![1, 2, 3]), Incoming::Dropped(gone())]);
}

#[tokio::test]
async fn radio_yields_drop_once_when_dropped_twice() {
    let (radio, mut requests) = scripted();
    let incoming = subscribed(&radio, &mut requests).await;
    radio.dropped("p".to_owned(), gone());
    radio.dropped("p".to_owned(), gone());
    let read = timeout(WAIT, incoming.collect::<Vec<_>>()).await.expect("ended in time");
    assert_eq!(read, vec![Incoming::Dropped(gone())]);
}

#[tokio::test]
async fn radio_ends_stream_with_fell_behind_when_queue_fills() {
    let (radio, mut requests) = scripted();
    let incoming = subscribed(&radio, &mut requests).await;
    // The driver reads nothing meanwhile, as while a write waits for its answer.
    for n in 0..=pipe::QUEUE {
        radio.notified("p".to_owned(), n.to_le_bytes().to_vec());
    }
    // The subscription is over, so a late drop has nothing to end.
    radio.dropped("p".to_owned(), gone());
    let read = timeout(WAIT, incoming.collect::<Vec<_>>()).await.expect("ended in time");

    // The one that found the queue full is lost, and the reason comes behind the rest.
    let mut want: Vec<Incoming> =
        (0..pipe::QUEUE).map(|n| Incoming::Notified(n.to_le_bytes().to_vec())).collect();
    want.push(Incoming::Dropped(RadioError::new(RadioErrorKind::Other, FELL_BEHIND)));
    assert!(read == want, "{} items, ending {:?}", read.len(), read.last());
}
