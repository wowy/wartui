//! What the radio does when a call is given up halfway, or the adapter stops answering, on a
//! paused clock: the radio, the device and the test are tasks of one runtime, so a wait of seconds
//! costs none, and nothing is early or late.

use std::future::{Future, poll_fn};
use std::task::Poll;

use futures_util::StreamExt as _;
use futures_util::future::join_all;
use tokio::task::{LocalSet, spawn_local};
use tokio::time::Instant;
use wartui_bridge::pipe::{Radio as _, RadioErrorKind};

use super::*;
use crate::device::Device;
use crate::vctrl::{self, Controller as Virtual};
use crate::{CentralRadio, ListenState};

const ADDRESS: Mac = [0xC2, 0x00, 0x5E, 0x10, 0x57, 0x84];
const PEER: &str = "C2:00:5E:10:57:84";
/// The disconnection reason of a supervision timeout.
const FADED: u8 = 0x08;
/// How long the link driver allows a scan to start.
const DRIVER_SCAN_START: Duration = Duration::from_secs(5);

struct Rig {
    radio: CentralRadio,
    controller: Arc<Virtual>,
    device: Device,
    bonds: BondStore,
}

impl Rig {
    fn new() -> Self {
        let [controller, device] = vctrl::pair();
        let device = Device::start_local(ADDRESS, device, Box::new(|_| Vec::new()));
        let bonds = BondStore::in_memory();
        let (radio, seat) = CentralRadio::new(bonds.clone());
        spawn_local(serve(seat, Arc::clone(&controller)));
        Self { radio, controller, device, bonds }
    }

    /// One whose stack has started. Until then TrouBLE polls without rest for the controller's
    /// first answers, so with a silent one the runtime is never idle and its clock stands still.
    async fn started() -> Self {
        let rig = Self::new();
        drop(within(rig.radio.scan()).await.unwrap());
        within(rig.radio.stop_scan()).await;
        rig
    }

    async fn paired() -> Self {
        let rig = Self::new();
        within(rig.radio.pair(PEER)).await.unwrap();
        rig
    }

    /// Whether the radio serves: it connects, encrypts and closes.
    async fn serves(&self) {
        let connection = within(self.radio.connect(PEER, true)).await.unwrap().connection;
        within(connection.close(false)).await;
    }

    /// `stop` resolves, within its bound and with the transport released.
    async fn stops(&self) {
        let asked = Instant::now();
        within(self.radio.stop()).await;
        assert!(asked.elapsed() <= STOP_WITHIN, "it took {:?}", asked.elapsed());
        assert_eq!(Arc::strong_count(&self.controller), 1);
    }
}

async fn local(test: impl Future<Output = ()>) {
    LocalSet::new().run_until(test).await;
}

/// `future`, within a minute of the paused clock.
async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), future).await.expect("it finishes")
}

async fn until(reached: impl Fn() -> bool) {
    within(async {
        while !reached() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await;
}

/// Run `call` until `reached`, then drop it.
async fn give_up<T>(call: impl Future<Output = T>, reached: impl Fn() -> bool) {
    tokio::select! {
        _ = call => panic!("it was answered"),
        () = until(reached) => {}
    }
}

/// The controller answers the encryption it holds once the radio has nothing left to do but wait.
async fn answer_later(controller: &Virtual) {
    tokio::time::sleep(Duration::from_secs(1)).await;
    controller.release_encryption();
}

#[tokio::test(start_paused = true)]
async fn radio_serves_again_when_a_connect_is_dropped_while_encrypting() {
    local(async {
        let rig = Rig::paired().await;
        rig.controller.hold_encryption();
        give_up(rig.radio.connect(PEER, true), || rig.controller.encrypting()).await;
        // Asked for while the one given up is still seen through.
        tokio::join!(rig.serves(), answer_later(&rig.controller));
        assert_eq!(rig.device.seen().pairings, 1);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_serves_again_when_a_connect_is_abandoned_while_encrypting() {
    local(async {
        let rig = Rig::paired().await;
        rig.controller.hold_encryption();
        let abandoning = async {
            until(|| rig.controller.encrypting()).await;
            tokio::join!(within(rig.radio.abandon(PEER)), answer_later(&rig.controller));
            assert!(!rig.controller.linked());
        };
        let (connected, ()) = tokio::join!(within(rig.radio.connect(PEER, true)), abandoning);
        assert_eq!(connected.unwrap_err().kind, RadioErrorKind::Other);
        rig.serves().await;
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_serves_again_when_the_link_fades_while_a_dropped_connect_encrypts() {
    local(async {
        let rig = Rig::paired().await;
        rig.controller.hold_encryption();
        give_up(rig.radio.connect(PEER, true), || rig.controller.encrypting()).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert!(rig.controller.encrypting(), "it hung up on an encryption under way");
        rig.controller.drop_link(FADED);
        rig.serves().await;
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_keeps_the_bond_when_a_pairing_is_dropped_while_encrypting() {
    local(async {
        let rig = Rig::new();
        rig.controller.hold_encryption();
        give_up(rig.radio.pair(PEER), || rig.controller.encrypting()).await;
        // The device keeps the bond as well, so the next connect needs no other pairing.
        tokio::join!(rig.serves(), answer_later(&rig.controller));
        assert_eq!(rig.bonds.peers(), [PEER]);
        assert_eq!(rig.device.seen().pairings, 1);
        assert_eq!(rig.device.seen().encryptions, 2);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_stops_when_a_connect_is_encrypting() {
    local(async {
        let rig = Rig::paired().await;
        rig.controller.hold_encryption();
        let stopping = async {
            until(|| rig.controller.encrypting()).await;
            tokio::join!(rig.stops(), answer_later(&rig.controller));
        };
        let (connected, ()) = tokio::join!(within(rig.radio.connect(PEER, true)), stopping);
        assert_eq!(connected.unwrap_err().text, "the Bluetooth radio stopped");
        assert!(!rig.controller.linked());
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_connects_again_when_the_link_ends_while_a_listeners_scan_starts() {
    local(async {
        let rig = Rig::paired().await;
        let listening = rig.radio.listen(|_| {});
        rig.controller.hold_scan();
        let connection = within(rig.radio.connect(PEER, true)).await.unwrap().connection;
        until(|| rig.controller.holds_scan()).await;
        // The controller scans, and the start that says so is never answered to whoever asked.
        rig.controller.drop_link(FADED);
        drop(connection);
        let answer = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert!(!rig.controller.connecting(), "it connects with the scan unsettled");
            rig.controller.release_scan();
        };
        tokio::join!(rig.serves(), answer);
        until(|| !rig.controller.scanning()).await;
        // And the next link is listened beside again.
        let _connection = within(rig.radio.connect(PEER, true)).await.unwrap().connection;
        let mut state = listening.watch();
        within(state.wait_for(|&state| state == ListenState::Running)).await.unwrap();
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn listening_tries_again_after_a_pause_when_the_scan_does_not_start() {
    local(async {
        let rig = Rig::paired().await;
        let listening = rig.radio.listen(|_| {});
        rig.controller.refuse_scans(true);
        let connection = within(rig.radio.connect(PEER, true)).await.unwrap().connection;
        let before = rig.controller.scans();
        tokio::time::sleep(4 * LISTEN_AGAIN + Duration::from_secs(1)).await;
        assert_eq!(rig.controller.scans() - before, 4, "one each pause");
        assert_eq!(*listening.watch().borrow(), ListenState::Waiting);
        assert!(connection.is_connected().await);

        rig.controller.refuse_scans(false);
        let mut state = listening.watch();
        within(state.wait_for(|&state| state == ListenState::Running)).await.unwrap();
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_scan_fails_when_the_adapter_does_not_answer() {
    local(async {
        let rig = Rig::paired().await;
        // With a scan under way, so the start waits for that one's stop as well.
        let _sightings = within(rig.radio.scan()).await.unwrap();
        rig.controller.silence();
        let asked = Instant::now();
        let failed = within(rig.radio.scan()).await.err().unwrap();
        assert!(asked.elapsed() < DRIVER_SCAN_START, "it took {:?}", asked.elapsed());
        assert_eq!(failed, error::other("the Bluetooth adapter did not answer"));
        rig.stops().await;
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_stop_scan_resolves_when_the_adapter_does_not_answer() {
    local(async {
        let rig = Rig::new();
        let mut sightings = within(rig.radio.scan()).await.unwrap();
        rig.controller.silence();
        within(rig.radio.stop_scan()).await;
        assert!(within(sightings.next()).await.is_some(), "the device was heard");
        assert_eq!(within(sightings.next()).await, None);
        // The bonds are still answered for, and the radio still stops.
        assert_eq!(within(rig.radio.recall(PEER)).await, Ok(None));
        rig.stops().await;
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_stops_when_the_adapter_does_not_answer() {
    local(async {
        // With a scan to stop.
        let rig = Rig::new();
        let _sightings = within(rig.radio.scan()).await.unwrap();
        rig.controller.silence();
        rig.stops().await;

        // With a connection it is making.
        let rig = Rig::started().await;
        rig.controller.silence();
        let stopping = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            rig.stops().await;
        };
        let (connected, ()) = tokio::join!(within(rig.radio.connect(PEER, true)), stopping);
        assert!(connected.is_err());

        // With a link up.
        let rig = Rig::paired().await;
        let connection = within(rig.radio.connect(PEER, true)).await.unwrap().connection;
        rig.controller.silence();
        rig.stops().await;
        assert!(!connection.is_connected().await);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_stops_within_its_bound_when_unanswered_calls_are_queued() {
    local(async {
        let rig = Rig::started().await;
        rig.controller.silence();
        let mut scans = Box::pin(join_all((0..20).map(|_| rig.radio.scan())));
        // Each is sent by its first poll, so all are ahead of the stop.
        poll_fn(|cx| {
            assert!(scans.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        rig.stops().await;
        assert!(within(scans).await.iter().all(Result::is_err));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn radio_ends_when_its_handle_is_dropped_and_the_adapter_does_not_answer() {
    local(async {
        let Rig { radio, controller, device: _device, .. } = Rig::started().await;
        controller.silence();
        let mut scans = Box::pin(join_all((0..20).map(|_| radio.scan())));
        poll_fn(|cx| {
            assert!(scans.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(scans);
        drop(radio);
        let dropped = Instant::now();
        until(|| Arc::strong_count(&controller) == 1).await;
        assert!(dropped.elapsed() <= STOP_WITHIN + Duration::from_millis(1));
    })
    .await;
}
