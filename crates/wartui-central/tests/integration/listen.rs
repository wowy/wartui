//! Listening beside the link: what a capture hears through the radio while the device is connected.

use std::sync::{Arc, Mutex};

use futures_util::StreamExt as _;
use tokio::sync::watch;
use wartui_bridge::pipe::{Incoming, Radio as _, WriteKind};
use wartui_central::{Advert, ListenState, Listening};
use wartui_proto::mac::Mac;

use crate::link::{PEER, Rig, next, rests, until, within};
use crate::vctrl::REMOTE_USER;

/// An advertiser that is no device.
const ADVERTISER: Mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
/// The name `tag`, then company 0x004C.
const DATA: [u8; 10] = [4, 0x09, b't', b'a', b'g', 4, 0xFF, 0x4C, 0x00, 0x10];

type Heard = Arc<Mutex<Vec<Advert>>>;

fn heard(heard: &Heard) -> Vec<Advert> {
    heard.lock().unwrap().clone()
}

impl Rig {
    fn listen(&self) -> (Listening, Heard) {
        let heard = Heard::default();
        let into = Arc::clone(&heard);
        (self.radio.listen(move |advert| into.lock().unwrap().push(advert)), heard)
    }

    /// The advertiser is on the air once. Whether the adapter scanned.
    fn advertise(&self, rssi: i8) -> bool {
        self.controller.hear(1, ADVERTISER, &DATA, rssi)
    }
}

async fn state(listening: &Listening, wanted: ListenState) {
    let mut watch = listening.watch();
    let reached = watch.wait_for(|&state| state == wanted);
    within(reached).await.expect("the radio serves");
}

async fn closes(mut watch: watch::Receiver<ListenState>) {
    within(async { while watch.changed().await.is_ok() {} }).await;
}

#[tokio::test]
async fn listening_hears_every_advertisement_when_a_link_is_up() {
    let rig = Rig::paired().await;
    let (listening, adverts) = rig.listen();
    let _connection = rig.connect().await;
    state(&listening, ListenState::Running).await;
    // Each repeat too, so a later and stronger one is not lost.
    for rssi in [-80, -80, -61] {
        assert!(rig.advertise(rssi));
    }
    until(|| heard(&adverts).len() == 3).await;
    let expected =
        Advert { address: ADVERTISER, name: b"tag".to_vec(), mfgr_id: Some(0x004C), rssi: -61 };
    assert_eq!(heard(&adverts)[2], expected);
    // Passive, a 60 ms interval, a 30 ms window, any sender, and no duplicate left out.
    assert_eq!(rig.controller.scan_parameters(), [0, 96, 0, 48, 0, 0, 0, 0]);
}

#[tokio::test]
async fn listening_leaves_the_links_stream_whole_when_adverts_arrive_among_it() {
    let rig = Rig::paired().await;
    let (listening, adverts) = rig.listen();
    let mut connection = rig.connect().await;
    let mut incoming = within(connection.subscribe()).await.unwrap();
    state(&listening, ListenState::Running).await;
    let sent: Vec<Vec<u8>> = (0..400_u32).map(|n| n.to_le_bytes().to_vec()).collect();
    rig.device.notify(sent.clone());
    for (n, sent) in sent.into_iter().enumerate() {
        assert!(rig.advertise(-70));
        assert!(next(&mut incoming).await == Some(Incoming::Notified(sent)), "notification {n}");
    }
    within(connection.write(b"still here", WriteKind::Request)).await.unwrap();
    until(|| heard(&adverts).len() == 400).await;
}

#[tokio::test]
async fn listening_hears_nothing_when_no_link_is_up() {
    let rig = Rig::paired().await;
    let (listening, adverts) = rig.listen();
    // The radio answers this after it has seen the listener.
    within(rig.radio.stop_scan()).await;
    assert!(!rig.advertise(-61), "it scans with no link up");
    assert_eq!(*listening.watch().borrow(), ListenState::Waiting);

    // The driver's search hears for the driver alone.
    let mut sightings = within(rig.radio.scan()).await.unwrap();
    assert_eq!(within(sightings.next()).await.unwrap().peer, PEER);
    assert!(rig.advertise(-61));
    within(rig.radio.stop_scan()).await;
    assert!(heard(&adverts).is_empty());
}

#[tokio::test]
async fn listening_gives_way_when_the_driver_searches_beside_the_link() {
    let rig = Rig::paired().await;
    let (listening, adverts) = rig.listen();
    let _connection = rig.connect().await;
    state(&listening, ListenState::Running).await;

    let sightings = within(rig.radio.scan()).await.unwrap();
    assert_eq!(*listening.watch().borrow(), ListenState::Waiting);
    // Continuously, as the driver's search is.
    assert_eq!(rig.controller.scan_parameters()[1..5], [96, 0, 96, 0]);
    assert!(rig.advertise(-61));
    within(rig.radio.stop_scan()).await;
    assert!(heard(&adverts).is_empty());
    drop(sightings);

    state(&listening, ListenState::Running).await;
    // A stop with no search under way leaves the listener's scan alone.
    let scans = rig.controller.scans();
    within(rig.radio.stop_scan()).await;
    assert!(rig.advertise(-61));
    until(|| heard(&adverts).len() == 1).await;
    assert_eq!(rig.controller.scans(), scans);
}

#[tokio::test]
async fn listening_starts_again_when_the_radio_reconnects() {
    let rig = Rig::paired().await;
    let (listening, adverts) = rig.listen();
    for link in 1..=3 {
        let connection = rig.connect().await;
        state(&listening, ListenState::Running).await;
        assert!(rig.advertise(-61));
        until(|| heard(&adverts).len() == link).await;
        // Closed, then lost. The next connect finds the controller scanning no more.
        if link == 1 {
            within(connection.close(false)).await;
        } else {
            rig.controller.drop_link(REMOTE_USER);
        }
        state(&listening, ListenState::Waiting).await;
        until(|| !rig.controller.scanning()).await;
    }
}

#[tokio::test]
async fn listening_ends_its_scan_when_it_is_dropped() {
    let rig = Rig::paired().await;
    let (listening, adverts) = rig.listen();
    let connection = rig.connect().await;
    state(&listening, ListenState::Running).await;
    drop(listening);
    until(|| !rig.controller.scanning()).await;
    assert!(heard(&adverts).is_empty());
    assert!(connection.is_connected().await);
}

#[tokio::test]
async fn listening_watch_closes_when_another_takes_its_place() {
    let rig = Rig::paired().await;
    let (first, nothing) = rig.listen();
    let _connection = rig.connect().await;
    state(&first, ListenState::Running).await;
    let (second, adverts) = rig.listen();
    closes(first.watch()).await;
    // The one replaced takes nothing with it.
    drop(first);
    state(&second, ListenState::Running).await;
    assert!(rig.advertise(-61));
    until(|| heard(&adverts).len() == 1).await;
    assert!(heard(&nothing).is_empty());
}

#[tokio::test]
async fn listening_watch_closes_when_the_radio_is_over() {
    let rig = Rig::paired().await;
    let (listening, _) = rig.listen();
    let _connection = rig.connect().await;
    state(&listening, ListenState::Running).await;
    rig.controller.unplug();
    closes(listening.watch()).await;
    // Nor does one asked for later ever hear.
    closes(rig.listen().0.watch()).await;

    let rig = Rig::paired().await;
    let (listening, _) = rig.listen();
    let _connection = rig.connect().await;
    state(&listening, ListenState::Running).await;
    within(rig.radio.stop()).await;
    closes(listening.watch()).await;
    assert!(!rig.controller.scanning());
}

#[tokio::test]
async fn radio_sleeps_when_a_listener_is_held() {
    let rig = Rig::paired().await;
    let (listening, _) = rig.listen();
    rests(&rig).await;
    let _connection = rig.connect().await;
    state(&listening, ListenState::Running).await;
    rests(&rig).await;
}
