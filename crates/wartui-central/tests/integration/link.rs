use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use futures_util::stream::BoxStream;
use wartui_bridge::LinkEvent;
use wartui_bridge::ble::BleTransport;
use wartui_bridge::pipe::{
    Connection, Incoming, QUEUE, Radio as _, RadioError, RadioErrorKind, Sighting, WriteKind,
};
use wartui_bridge::reasons::FELL_BEHIND;
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::spec::BridgeSpec;
use wartui_central::{BondStore, CentralRadio, PairError};
use wartui_proto::ble::{ATT_MTU, DOWN_VALUE_MAX};
use wartui_proto::bus::NodeBoard;
use wartui_proto::link::{
    BRIDGE_VERSION, BridgeToHost, FrameAccumulator, HostToBridge, LoopPhase, MAX_FRAME, Ready,
    ReadyCore, ReadyRest, ShortStr, Trial, decode_host_frame, encode_frame,
};
use wartui_proto::mac::Mac;
use wartui_proto::reset::ResetCause;

use crate::device::{Answers, Device};
use crate::vctrl::{self, Controller, REMOTE_USER};

pub const ADDRESS: Mac = [0xC2, 0x00, 0x5E, 0x10, 0x57, 0x84];
pub const PEER: &str = "C2:00:5E:10:57:84";

pub struct Rig {
    pub radio: CentralRadio,
    pub controller: Arc<Controller>,
    pub device: Device,
    bonds: BondStore,
}

impl Rig {
    fn new() -> Self {
        Self::answering(Box::new(|_| Vec::new()))
    }

    fn answering(answers: Answers) -> Self {
        let [controller, device] = vctrl::pair();
        let device = Device::start(ADDRESS, device, answers);
        let bonds = BondStore::in_memory();
        let radio = CentralRadio::start(Arc::clone(&controller), bonds.clone()).unwrap();
        Self { radio, controller, device, bonds }
    }

    pub async fn paired() -> Self {
        let rig = Self::new();
        within(rig.radio.pair(PEER)).await.unwrap();
        rig
    }

    /// A link with Up and Down found.
    pub async fn connect(&self) -> Box<dyn Connection> {
        let connected = within(self.radio.connect(PEER, true)).await.unwrap();
        assert!(connected.made);
        let mut connection = connected.connection;
        within(connection.discover()).await.unwrap();
        connection
    }
}

/// `future`, which a broken link would leave pending for good.
pub async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), future).await.expect("it finishes")
}

/// Wait for `reached`, which another thread brings about.
pub async fn until(reached: impl Fn() -> bool) {
    within(async {
        while !reached() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await;
}

pub async fn next(incoming: &mut BoxStream<'static, Incoming>) -> Option<Incoming> {
    within(incoming.next()).await
}

#[tokio::test]
async fn radio_encrypts_with_the_stored_bond_when_it_reconnects() {
    let rig = Rig::paired().await;
    assert_eq!(rig.bonds.peers(), [PEER]);
    until(|| rig.device.seen().encryptions == 1).await;

    for resumed in 1..=2 {
        let mut connection = rig.connect().await;
        assert_eq!(connection.mtu(), ATT_MTU);
        assert!(connection.is_connected().await);
        // The device takes neither on a link that is not encrypted.
        let incoming = within(connection.subscribe()).await.unwrap();
        within(connection.write(b"hello", WriteKind::Request)).await.unwrap();
        drop(incoming);
        within(connection.close(true)).await;
        assert!(!rig.controller.linked());
        assert_eq!(rig.device.seen().written.len(), resumed);
        assert_eq!(rig.device.seen().encryptions, 1 + resumed);
    }
    assert_eq!(rig.device.seen().pairings, 1, "it paired again");
}

#[tokio::test]
async fn radio_encrypts_with_the_saved_bond_when_another_process_made_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bonds.json");
    let [controller, device] = vctrl::pair();
    let device = Device::start(ADDRESS, device, Box::new(|_| Vec::new()));
    for _ in 0..2 {
        let radio = CentralRadio::start(Arc::clone(&controller), BondStore::open(&path)).unwrap();
        if device.seen().pairings == 0 {
            within(radio.pair(PEER)).await.unwrap();
        } else {
            let mut connection = within(radio.connect(PEER, true)).await.unwrap().connection;
            within(connection.discover()).await.unwrap();
            drop(within(connection.subscribe()).await.unwrap());
        }
        within(radio.stop()).await;
    }
    assert_eq!(device.seen().pairings, 1);
}

#[tokio::test]
async fn radio_subscribe_is_refused_as_not_bonded_when_no_bond_is_held() {
    let rig = Rig::new();
    let mut connection = rig.connect().await;
    let refused = within(connection.subscribe()).await.err().unwrap();
    assert_eq!(refused.kind, RadioErrorKind::NotBonded, "{refused}");
    let refused = within(connection.write(b"x", WriteKind::Request)).await.unwrap_err();
    assert_eq!(refused.kind, RadioErrorKind::NotBonded, "{refused}");
    within(connection.close(false)).await;
    assert_eq!(rig.device.seen().pairings, 0);
    assert_eq!(rig.device.seen().encryptions, 0);
}

#[tokio::test]
async fn radio_connect_says_the_bond_is_forgotten_when_the_device_lost_it() {
    let rig = Rig::paired().await;
    let held = rig.bonds.get(PEER);
    rig.device.forget_bonds().await;

    for _ in 0..2 {
        let failed = within(rig.radio.connect(PEER, true)).await.unwrap_err();
        assert_eq!(failed.kind, RadioErrorKind::PeerForgotBond, "{failed}");
        assert!(!rig.controller.linked());
    }
    assert_eq!(rig.device.seen().pairings, 1, "it paired by itself");
    assert!(rig.bonds.get(PEER) == held, "the bond was replaced");

    // A pairing asked for is what replaces it.
    within(rig.radio.pair(PEER)).await.unwrap();
    assert!(rig.bonds.get(PEER) != held);
    rig.connect().await;
    assert_eq!(rig.device.seen().pairings, 2);
}

#[tokio::test]
async fn radio_connect_never_pairs_when_the_encryption_is_refused() {
    let rig = Rig::paired().await;
    let held = rig.bonds.get(PEER);
    rig.controller.refuse_keys();
    let failed = within(rig.radio.connect(PEER, true)).await.unwrap_err();
    assert_eq!(failed.kind, RadioErrorKind::PeerForgotBond, "{failed}");
    assert!(!rig.controller.linked());
    assert_eq!(rig.device.seen().pairings, 1, "it paired by itself");
    assert!(rig.bonds.get(PEER) == held);
}

#[tokio::test]
async fn radio_pair_keeps_the_held_bond_when_the_pairing_fails() {
    let rig = Rig::paired().await;
    let held = rig.bonds.get(PEER);
    // Held, so the pairing cannot be done before the link is dropped.
    rig.controller.hold_encryption();
    let hung_up = async {
        until(|| rig.controller.encrypting()).await;
        rig.controller.drop_link(REMOTE_USER);
    };
    let (paired, ()) = tokio::join!(within(rig.radio.pair(PEER)), hung_up);
    assert!(matches!(paired, Err(PairError::Refused(_))), "{paired:?}");
    assert!(rig.bonds.get(PEER) == held);
}

#[tokio::test]
async fn radio_pair_keeps_the_held_bond_when_the_device_ends_the_link() {
    // Once the pairing is done, then at its start.
    for window in [true, false] {
        let rig = Rig::paired().await;
        let held = rig.bonds.get(PEER);
        rig.device.open_window(window).await;
        if window {
            rig.controller.kick_at_mtu();
        }
        let failed = within(rig.radio.pair(PEER)).await.unwrap_err();
        assert!(matches!(failed, PairError::Refused(_)), "{window}: {failed:?}");
        assert!(rig.bonds.get(PEER) == held, "{window}");
    }
}

#[tokio::test]
async fn transport_connects_when_the_device_answers_ready() {
    transport_connects_remembering(BridgeMemory::none()).await;
}

/// CoreBluetooth names a device by an identifier of its own, and a `wartui.toml` moves between
/// hosts.
#[tokio::test]
async fn transport_connects_by_its_scan_when_the_remembered_key_is_another_hosts() {
    let key = "00000000-0000-4000-8000-000000000001".to_owned();
    transport_connects_remembering(BridgeMemory::holding(Some(ADDRESS)).on_bluetooth(Some(key)))
        .await;
}

/// Run the link driver over a paired radio until it connects, then close it.
async fn transport_connects_remembering(memory: BridgeMemory) {
    let mut frames = FrameAccumulator::<MAX_FRAME>::new();
    let rig = Rig::answering(Box::new(move |written| {
        let mut answers = Vec::new();
        for &byte in written {
            if let Some(Ok(Some(HostToBridge::Identify))) = frames.push(byte).map(decode_host_frame)
            {
                answers.push(ready());
            }
        }
        answers
    }));
    within(rig.radio.pair(PEER)).await.unwrap();

    let radio = Arc::new(rig.radio);
    let transport = BleTransport::with_spec(Arc::clone(&radio) as _, BridgeSpec::Mac(ADDRESS));
    let mut link = transport.remember_in(memory).start().unwrap();
    let connecting = async {
        loop {
            match link.recv().await.expect("the transport runs") {
                LinkEvent::Connected(info) => break info,
                event => println!("{event:?}"),
            }
        }
    };
    let info = within(connecting).await;
    assert_eq!(info.mac, ADDRESS);
    assert!(rig.controller.linked());
    within(link.close()).await;
    assert!(!rig.controller.linked());
    assert_eq!(rig.device.seen().pairings, 1);
}

/// A device's `Ready`, framed.
fn ready() -> Vec<u8> {
    let ready = BridgeToHost::Ready(Ready {
        core: ReadyCore {
            mac: ADDRESS,
            image: [0; 32],
            version: BRIDGE_VERSION,
            trial: Trial::Settled,
            uptime_ms: 1_000,
        },
        rest: Some(ReadyRest {
            fw_version: ShortStr::new(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            node_board: NodeBoard::NoCarrier,
            radio: None,
        }),
    });
    let mut buf = [0; MAX_FRAME];
    let len = encode_frame(&ready, &mut buf).unwrap();
    buf[..len].to_vec()
}

#[tokio::test]
async fn subscription_carries_every_notification_in_order_when_a_burst_arrives() {
    let rig = Rig::paired().await;
    let mut connection = rig.connect().await;
    let mut incoming = within(connection.subscribe()).await.unwrap();
    let sent: Vec<Vec<u8>> = (0..600_u32)
        .map(|n| {
            let mut value = vec![n as u8; usize::from(ATT_MTU) - 3];
            value[..4].copy_from_slice(&n.to_le_bytes());
            value
        })
        .collect();
    rig.device.notify(sent.clone());
    for (n, sent) in sent.into_iter().enumerate() {
        assert!(next(&mut incoming).await == Some(Incoming::Notified(sent)), "notification {n}");
    }
    assert!(connection.is_connected().await);
}

#[tokio::test]
async fn subscription_ends_with_fell_behind_when_queue_fills() {
    let rig = Rig::paired().await;
    let mut connection = rig.connect().await;
    let incoming = within(connection.subscribe()).await.unwrap();
    let sent: Vec<Vec<u8>> = (0..=QUEUE).map(|n| n.to_le_bytes().to_vec()).collect();
    rig.device.notify(sent.clone());
    // The write's answer follows the burst on the link, and the radio forwards each notification
    // before it reads the next packet, so the queue has taken them all. Nothing read meanwhile.
    until(|| rig.device.seen().notified == sent.len()).await;
    within(connection.write(b"x", WriteKind::Request)).await.unwrap();
    let read: Vec<Incoming> = within(incoming.collect()).await;

    // The one that found the queue full is lost, and the reason comes behind the rest.
    let mut want: Vec<Incoming> = sent.into_iter().take(QUEUE).map(Incoming::Notified).collect();
    want.push(Incoming::Dropped(RadioError::new(RadioErrorKind::Other, FELL_BEHIND)));
    assert!(read == want, "{} items, ending {:?}", read.len(), read.last());
}

#[tokio::test]
async fn connection_writes_arrive_in_order_when_sent_in_groups() {
    let rig = Rig::paired().await;
    let mut connection = rig.connect().await;
    let mut sent = Vec::new();
    for group in 0..20_u8 {
        for piece in 0..7_u8 {
            let mut value = vec![piece; DOWN_VALUE_MAX];
            value[0] = group;
            let kind = if piece == 6 { WriteKind::Request } else { WriteKind::Command };
            within(connection.write(&value, kind)).await.unwrap();
            sent.push(value);
        }
    }
    until(|| rig.device.seen().written.len() >= sent.len()).await;
    assert!(rig.device.seen().written == sent);
}

#[tokio::test]
async fn subscription_ends_with_one_drop_when_the_device_drops_the_link() {
    let rig = Rig::paired().await;
    let mut connection = rig.connect().await;
    let mut incoming = within(connection.subscribe()).await.unwrap();
    rig.device.notify(vec![b"last".to_vec()]);
    until(|| rig.controller.linked()).await;
    assert_eq!(next(&mut incoming).await, Some(Incoming::Notified(b"last".to_vec())));
    rig.controller.drop_link(REMOTE_USER);
    let Some(Incoming::Dropped(error)) = next(&mut incoming).await else { panic!("no drop") };
    assert_eq!(error.kind, RadioErrorKind::Disconnected);
    assert_eq!(next(&mut incoming).await, None);
    assert!(!connection.is_connected().await);
    let failed = within(connection.write(b"x", WriteKind::Request)).await.unwrap_err();
    assert_eq!(failed.kind, RadioErrorKind::Disconnected);
    within(connection.close(true)).await;
    // And the radio serves the next link.
    rig.connect().await;
}

#[tokio::test]
async fn radio_serves_again_when_a_connect_is_given_up() {
    let rig = Rig::paired().await;
    rig.device.advertise(false).await;
    until(|| !rig.controller.hears()).await;

    // Abandoned by a call, then by its future's drop. The device is silent through both.
    let connecting = rig.radio.connect(PEER, true);
    let abandoning = async {
        until(|| rig.controller.connecting()).await;
        within(rig.radio.abandon(PEER)).await;
        assert!(!rig.controller.connecting());
    };
    let (connected, ()) = tokio::join!(within(connecting), abandoning);
    assert_eq!(connected.unwrap_err().kind, RadioErrorKind::Other);

    tokio::select! {
        _ = rig.radio.connect(PEER, true) => panic!("nothing advertises"),
        () = until(|| rig.controller.connecting()) => {}
    }
    until(|| !rig.controller.connecting()).await;

    rig.device.advertise(true).await;
    rig.connect().await;
    assert_eq!(rig.device.seen().pairings, 1);
}

#[tokio::test]
async fn radio_hangs_up_when_the_connection_is_dropped_unclosed() {
    let rig = Rig::paired().await;
    drop(rig.connect().await);
    until(|| !rig.controller.linked()).await;
    rig.connect().await;
}

#[tokio::test]
async fn radio_refuses_a_second_link_when_one_is_up() {
    let rig = Rig::paired().await;
    let connection = rig.connect().await;
    let refused = within(rig.radio.connect(PEER, true)).await.unwrap_err();
    assert_eq!(refused.kind, RadioErrorKind::Other);
    let refused = within(rig.radio.pair(PEER)).await.unwrap_err();
    assert!(matches!(refused, PairError::Radio(_)), "{refused}");
    assert!(connection.is_connected().await);
}

#[tokio::test]
async fn radio_stop_releases_the_transport_when_a_link_is_up() {
    let rig = Rig::paired().await;
    let mut connection = rig.connect().await;
    let mut incoming = within(connection.subscribe()).await.unwrap();
    within(rig.radio.stop()).await;
    assert_eq!(Arc::strong_count(&rig.controller), 1);
    assert!(!rig.controller.linked());
    assert!(matches!(next(&mut incoming).await, Some(Incoming::Dropped(_))));
    assert_eq!(next(&mut incoming).await, None);
    assert!(!connection.is_connected().await);
    within(connection.close(true)).await;
    assert!(within(rig.radio.connect(PEER, true)).await.is_err());
    assert!(within(rig.radio.scan()).await.is_err());
    assert!(within(rig.radio.known()).await.is_err());
    within(rig.radio.stop()).await;
}

#[tokio::test]
async fn radio_thread_ends_when_the_handle_is_dropped() {
    let Rig { radio, controller, device: _device, .. } = Rig::paired().await;
    drop(radio);
    until(|| Arc::strong_count(&controller) == 1).await;
}

#[tokio::test]
async fn radio_fails_every_call_in_the_adapters_words_when_it_is_gone() {
    let gone = RadioError::new(RadioErrorKind::Other, "the virtual adapter is gone");
    let rig = Rig::paired().await;
    let mut connection = rig.connect().await;
    let mut incoming = within(connection.subscribe()).await.unwrap();
    rig.controller.unplug();
    assert_eq!(next(&mut incoming).await, Some(Incoming::Dropped(gone.clone())));
    assert_eq!(next(&mut incoming).await, None);
    assert!(!connection.is_connected().await);
    assert_eq!(within(connection.write(b"x", WriteKind::Command)).await, Err(gone.clone()));
    within(connection.close(true)).await;
    assert_eq!(within(rig.radio.connect(PEER, true)).await.unwrap_err(), gone);
    assert_eq!(within(rig.radio.scan()).await.err(), Some(gone.clone()));
    assert_eq!(within(rig.radio.recall(PEER)).await, Err(gone.clone()));
    assert_eq!(within(rig.radio.pair(PEER)).await, Err(PairError::Radio(gone)));
}

#[tokio::test]
async fn radio_fails_the_pending_connect_when_the_adapter_goes() {
    let rig = Rig::new();
    rig.device.advertise(false).await;
    until(|| !rig.controller.hears()).await;
    let unplugging = async {
        until(|| rig.controller.connecting()).await;
        rig.controller.unplug();
    };
    let (connected, ()) = tokio::join!(within(rig.radio.connect(PEER, true)), unplugging);
    assert_eq!(connected.unwrap_err().text, "the virtual adapter is gone");
}

#[tokio::test]
async fn radio_scan_hears_the_device_until_it_ends() {
    let rig = Rig::paired().await;
    let listed = Sighting { peer: PEER.to_owned(), octets: [0x57, 0x84], name: None, live: false };
    let heard = Sighting { name: Some("w".to_owned()), live: true, ..listed.clone() };
    assert_eq!(within(rig.radio.known()).await, Ok(vec![listed]));
    let recalled = within(rig.radio.recall(PEER)).await.unwrap().unwrap();
    assert_eq!((recalled.peer.as_str(), recalled.octets), (PEER, Some([0x57, 0x84])));

    let mut sightings = within(rig.radio.scan()).await.unwrap();
    assert_eq!(within(sightings.next()).await, Some(heard.clone()));
    assert_eq!(within(rig.radio.known()).await, Ok(vec![heard.clone()]));
    within(rig.radio.stop_scan()).await;
    assert_eq!(within(sightings.next()).await, None);
    assert!(!rig.controller.scanning());

    // The stream's drop ends it too, and so does a connect.
    let sightings = within(rig.radio.scan()).await.unwrap();
    drop(sightings);
    until(|| !rig.controller.scanning()).await;
    let mut sightings = within(rig.radio.scan()).await.unwrap();
    assert_eq!(within(sightings.next()).await, Some(heard));
    rig.connect().await;
    assert_eq!(within(sightings.next()).await, None);
}

#[tokio::test]
async fn radio_lists_no_device_and_reaches_none_when_the_key_is_malformed() {
    let rig = Rig::new();
    let malformed = "not an address";
    // Another host's key is a device this one does not list, and the driver goes on to scan.
    assert_eq!(within(rig.radio.recall(malformed)).await, Ok(None));
    assert!(within(rig.radio.connect(malformed, true)).await.is_err());
    assert!(within(rig.radio.pair(malformed)).await.is_err());
    within(rig.radio.abandon(malformed)).await;
}

/// Fail unless the radio's task sleeps through half a second in which nothing happens.
///
/// It is polled a few times at rest, and tens of thousands when it wakes itself. A task does that
/// when its waker does not equal its own clones: embassy's wait slots and timer queue keep a clone
/// of the last poll's waker, and wake it when the next poll's differs. Wakers compare by the
/// address of their vtable, of which an optimized build may keep several copies, so only an
/// optimized build shows it. tokio's floor in `Cargo.toml` rules that waker out. To check another
/// tokio, run these with `--config profile.dev.package.tokio.opt-level=3`.
///
/// A slow host polls no more often. It has some tries: embassy's timer queue is one to a process,
/// and a host that runs many tests at once can fill it with their live tasks, which wakes them all
/// early. Those end and take their timers with them, and a task that wakes itself does not.
pub async fn rests(rig: &Rig) {
    assert!(rig.controller.polls() > 0, "nothing counts the polls");
    let mut busy = Vec::new();
    for _ in 0..10 {
        let (began, before) = (Instant::now(), rig.controller.polls());
        tokio::time::sleep(Duration::from_millis(500)).await;
        let polls = rig.controller.polls() - before;
        if (polls as f64) < 200.0 * began.elapsed().as_secs_f64() {
            return;
        }
        busy.push(polls);
    }
    panic!("polled this often in each half second with nothing to do: {busy:?}");
}

#[tokio::test]
async fn radio_sleeps_when_it_is_paired_and_idle() {
    rests(&Rig::paired().await).await;
}

#[tokio::test]
async fn radio_sleeps_when_its_link_is_idle() {
    let rig = Rig::paired().await;
    let mut connection = rig.connect().await;
    let _incoming = within(connection.subscribe()).await.unwrap();
    rests(&rig).await;
    assert!(connection.is_connected().await);
}

#[tokio::test]
async fn radio_sleeps_when_many_before_it_have_ended() {
    // A radio and its device hold an entry each in embassy's timer queue, which has room for 32.
    // Forty rigs fill it if either's outlives them.
    for _ in 0..40 {
        let rig = Rig::paired().await;
        within(rig.radio.stop()).await;
    }
    rests(&Rig::paired().await).await;
}
