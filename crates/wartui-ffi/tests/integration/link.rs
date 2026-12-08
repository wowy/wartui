//! `Link`, the link to a bridge held between captures.

use std::sync::Arc;
use std::time::Duration;

use wartui_core::store::open_readonly;
use wartui_ffi::{Link, LinkError, ReadyError, Session, Settings};

use crate::common::{Loopback, Memory, WAIT, capture, nowhere, start, three_nodes, until};

/// How long a test gives the bridge to announce itself, in milliseconds.
const READY_MS: u32 = 15_000;

#[tokio::test]
async fn link_refuses_a_path_when_asked_for_a_bluetooth_bridge() {
    let radio = Loopback::radio();
    let opened = Link::bluetooth(radio, Settings::unsaved(), Some("/dev/ttyACM0".to_owned()));
    let Err(LinkError::NotABridgeName { given }) = opened else {
        panic!("a path is no wartui device's name: {opened:?}");
    };
    assert_eq!(given, "/dev/ttyACM0");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn link_stays_caught_up_when_idle_between_captures() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = Link::simulated(3);
    let first = start(&dir.path().join("first.db"), &link).await;
    until(&first, three_nodes).await;
    first.stop().await.expect("stopped");
    // A stopped node heartbeats every second, so an unread link would back up 5 s of them.
    tokio::time::sleep(Duration::from_secs(5)).await;

    let db = dir.path().join("second.db");
    let second = start(&db, &link).await;
    // Each node's heartbeat read, and time for a backlog behind them to be read too.
    until(&second, |view| three_nodes(view) && view.nodes.iter().all(|n| n.firmware.is_some()))
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    second.stop().await.expect("stopped");
    // A node heartbeats at most once a second, so two of its heartbeats read closer together than
    // that came out of a backlog. A loaded host reading late bunches them by far less.
    let conn = open_readonly(&db).expect("reopening the capture");
    let mut rows =
        conn.prepare("SELECT node_mac, rx_at FROM heartbeat ORDER BY node_mac, rx_at").unwrap();
    let beats: Vec<(Vec<u8>, i64)> =
        rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().flatten().collect();
    assert!(!beats.is_empty(), "the nodes heartbeat");
    let bunched = beats.windows(2).filter(|w| w[0].0 == w[1].0 && w[1].1 - w[0].1 < 500).count();
    assert_eq!(bunched, 0, "a backlog was read: {beats:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn link_drops_the_announcement_when_bridge_goes_while_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    let settings = Settings::unsaved();
    let (radio, driver) = Loopback::steered();
    let link = Link::bluetooth(radio, Arc::clone(&settings), None).expect("opened");
    let first = Session::start(
        capture(&dir.path().join("first.db")),
        Arc::clone(&link),
        Arc::clone(&settings),
        nowhere(),
        None,
    )
    .await
    .expect("the capture starts");
    until(&first, |view| view.bridge.is_some()).await;
    first.stop().await.expect("stopped");

    driver.go();
    // The parked link reads the drop at once; this is room for it.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let second = Session::start(
        capture(&dir.path().join("second.db")),
        Arc::clone(&link),
        settings,
        nowhere(),
        None,
    )
    .await
    .expect("the capture starts");
    // A capture handed a bridge shows it, as the last one known, even once its link is down.
    let shown = tokio::time::timeout(Duration::from_secs(2), async {
        let mut after = 0;
        while let Some(viewed) = second.next_view(after).await {
            if viewed.view.bridge.is_some() {
                return true;
            }
            after = viewed.seq;
        }
        false
    })
    .await;
    assert!(!shown.unwrap_or(false), "a device gone while idle is not handed on");
    second.stop().await.expect("stopped");
    link.close().await.expect("closed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn link_refuses_another_bridge_when_settings_remember_one() {
    let (radio, driver) = Loopback::steered();
    let other = if driver.tail() == "00:01" { "00:02" } else { "00:01" };
    let remembered = format!("02:00:00:00:{other}");
    let text = format!("[device]\nmac = \"{remembered}\"\n");
    let settings = Settings::open(Memory::holding(&text), None).expect("the settings load");
    let link = Link::bluetooth(radio, Arc::clone(&settings), None).expect("opened");

    // The loopback's bridge is the only one heard, and not the one remembered. An unpinned link
    // takes it once a scan has listened its 2 s, so the wait outlasts that.
    let waited = tokio::time::timeout(WAIT, link.ready(4_000, None)).await.expect("in time");
    assert!(waited.is_err(), "another device announced: {waited:?}");
    let saved = settings.saved().bridge_mac.expect("still remembered");
    assert!(saved.eq_ignore_ascii_case(&remembered), "{saved}");
    link.close().await.expect("closed");
}

#[tokio::test]
async fn link_ready_announces_the_bridge_when_link_is_simulated() {
    let link = Link::simulated(3);
    let announced = link.ready(READY_MS, None).await.expect("announced");
    assert_eq!(announced.bridge.mac_tail.len(), "44:C0".len(), "{announced:?}");
    assert!(!announced.garbled);
    // Given back idle, with the announcement, which a second wait answers with at once.
    let again = tokio::time::timeout(Duration::from_millis(100), link.ready(READY_MS, None)).await;
    assert_eq!(again.expect("at once").expect("announced"), announced);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn link_ready_keeps_the_announcement_when_a_capture_follows() {
    let dir = tempfile::tempdir().expect("temp dir");
    let settings = Settings::unsaved();
    let link = Link::bluetooth(Loopback::radio(), Arc::clone(&settings), None).expect("opened");
    let announced = link.ready(READY_MS, None).await.expect("announced");

    // The transport announces a bridge once per life, so a capture shows it only when handed on.
    let session = Session::start(
        capture(&dir.path().join("capture.db")),
        Arc::clone(&link),
        settings,
        nowhere(),
        None,
    )
    .await
    .expect("the capture starts");
    let shown = until(&session, |view| view.bridge.is_some()).await;
    assert_eq!(shown.view.bridge, Some(announced.bridge));
    session.stop().await.expect("stopped");
    link.close().await.expect("closed");
}

#[tokio::test]
async fn link_ready_refuses_when_link_is_in_use() {
    let dir = tempfile::tempdir().expect("temp dir");
    let link = Link::simulated(3);
    let session = start(&dir.path().join("capture.db"), &link).await;
    let refused = tokio::time::timeout(WAIT, link.ready(READY_MS, None)).await.expect("at once");
    assert!(matches!(refused, Err(ReadyError::InUse)), "{refused:?}");
    session.stop().await.expect("stopped");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn link_ready_gives_the_link_back_idle_when_the_phone_stops_awaiting() {
    let link = Link::bluetooth(Loopback::deaf(), Settings::unsaved(), None).expect("opened");
    let waited = tokio::time::timeout(Duration::from_millis(200), link.ready(60_000, None)).await;
    assert!(waited.is_err(), "no wartui device answers: {waited:?}");

    // Idle again well before the minute the wait was given.
    let closed = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            match link.close().await {
                Err(LinkError::InUse) => tokio::time::sleep(Duration::from_millis(20)).await,
                closed => return closed,
            }
        }
    })
    .await;
    closed.expect("idle in time").expect("closed");
}
