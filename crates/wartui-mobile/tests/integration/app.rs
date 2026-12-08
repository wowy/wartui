//! The app driven through its intents and read through its models, over the simulated fleet on a
//! paused clock.

use std::path::Path;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, TimeDelta, Utc};
use tokio::sync::watch;
use tokio::time::timeout;
use wartui_app::capture::dated_path;
use wartui_core::feed::FixFeed;
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::store::open_readonly;
use wartui_mobile::{App, DeviceIntent, Intent, LinkOver, Rejected, ScanIntent, Stage};

use crate::common::{WAIT, captures, deps, fleet, relayed, until};

fn simulate(nodes: u8) -> Intent {
    Intent::Device(DeviceIntent::Simulate { nodes })
}

fn start(bluetooth: bool, utc_offset_s: i32) -> Intent {
    Intent::Scan(ScanIntent::Start { bluetooth, utc_offset_s })
}

/// An app over the simulated fleet of `nodes`, idle with every node ready.
async fn idle(dir: &Path, nodes: u8, location: Option<FixFeed>) -> App {
    let app = App::start_with_simulator(deps(dir, location), |nodes| Ok(fleet(nodes)));
    app.send(simulate(nodes)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == u32::from(nodes))
        .await;
    app
}

/// The local time `offset_s` from UTC at `at`, as a naive time.
fn local(at: SystemTime, offset_s: i32) -> chrono::NaiveDateTime {
    (DateTime::<Utc>::from(at) + TimeDelta::seconds(i64::from(offset_s))).naive_utc()
}

#[tokio::test(start_paused = true)]
async fn app_creates_no_capture_file_when_bridge_is_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    // The simulator a shipped app opens, in real time.
    let app = App::start(deps(dir.path(), None));
    app.send(simulate(3)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;

    // Let the watch run a while, its nodes heartbeating.
    tokio::time::sleep(Duration::from_secs(30)).await;
    let model = app.model().value;

    assert_eq!(model.stage, Stage::Idle);
    assert_eq!(model.link.kind, Some(LinkOver::Simulated));
    assert!(model.link.up, "{:?}", model.link);
    assert_eq!(model.link.line.text, "SIM up");
    assert_eq!(model.scan.can_start, None, "every node is ready");
    assert!(captures(&dir.path().join("captures")).is_empty(), "a watch has no store");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_clears_notice_when_eight_seconds_pass() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(deps(dir.path(), None));

    // A Start with no bridge is ignored, and the notice says why.
    app.send(start(false, 0)).expect("the app takes it");
    let told = until(&app, |model| model.notice.is_some()).await;
    assert_eq!(told.value.stage, Stage::NoBridge);
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(app.model().value.notice, told.value.notice, "still shown at 7 s");

    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(app.model().value.notice, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_names_capture_for_local_second_when_scan_starts() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;
    // Seven hours west of UTC.
    let offset_s = -7 * 3600;

    // The wall clock, which the paused clock leaves alone, either side of the start.
    let before = SystemTime::now();
    app.send(start(false, offset_s)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Scanning).await;
    let after = SystemTime::now();

    let names = captures(&dir.path().join("captures"));
    assert_eq!(names.len(), 1, "{names:?}");
    let earliest = dated_path(local(before, offset_s)).to_string_lossy().into_owned();
    let latest = dated_path(local(after, offset_s)).to_string_lossy().into_owned();
    // Zero-padded throughout, so the names sort as the times do.
    assert!(earliest <= names[0] && names[0] <= latest, "{earliest} <= {} <= {latest}", names[0]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_starts_bluetooth_scan_when_start_asks_for_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;

    app.send(start(true, 0)).expect("the app takes it");
    let model = until(&app, |model| {
        model.stage == Stage::Scanning && model.scan.headline.text.starts_with("scan wifi +bt N")
    })
    .await;

    assert!(model.value.wants.keep_alive);
    until(&app, |model| model.scan.bluetooth_sightings > 0).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_waits_for_fix_when_setting_asks_and_feed_has_none() {
    let dir = tempfile::tempdir().expect("temp dir");
    // The saved settings wait for a fix, and the phone's feed is the source that can give one.
    let app = idle(dir.path(), 3, Some(FixFeed::new(DEFAULT_MAX_AGE))).await;

    app.send(start(false, 0)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::WaitingForFix).await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    let model = app.model().value;

    assert_eq!(model.stage, Stage::WaitingForFix, "no fix came");
    let wait = model.scan.fix_wait.expect("the wait is shown");
    assert_eq!(wait.line.text, "waiting for the phone's location");
    assert_eq!(model.scan.wifi_sightings, 0, "the scan has not started");

    app.send(Intent::Scan(ScanIntent::StartWithoutFix)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_returns_to_watch_when_capture_stops() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;
    app.send(start(false, 0)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0).await;

    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::Summary).await.value;

    let summary = model.scan.summary.expect("the summary is shown");
    assert_eq!(captures(&dir.path().join("captures")), vec![summary.file.clone()]);
    assert!(summary.written > 0, "{summary:?}");
    assert!(!model.wants.keep_alive);
    // The watch runs again on the link the capture gave back.
    until(&app, |model| model.link.up && model.scan.nodes_ok == 3).await;

    app.send(Intent::Scan(ScanIntent::DismissSummary)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::Idle).await.value;
    assert_eq!(model.scan.summary, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_capture_when_link_drops_and_returns() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (down, link_down) = watch::channel(false);
    let app = App::start_with_simulator(deps(dir.path(), None), move |nodes| {
        Ok(relayed(nodes, link_down.clone()))
    });
    app.send(simulate(3)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    app.send(start(false, 0)).expect("the app takes it");
    let before =
        until(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0)
            .await
            .value;

    down.send_replace(true);
    let dropped = until(&app, |model| !model.link.up).await.value;
    assert_eq!(dropped.stage, Stage::Scanning, "the capture runs on");
    assert_eq!(dropped.link.line.text, "link down: the bridge disconnected");

    down.send_replace(false);
    until(&app, |model| model.link.up).await;
    let after = until(&app, |model| model.scan.wifi_sightings > before.scan.wifi_sightings + 100)
        .await
        .value;
    assert_eq!(after.stage, Stage::Scanning);
    let names = captures(&dir.path().join("captures"));
    assert_eq!(names.len(), 1, "one capture, kept through the drop: {names:?}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_skips_models_when_reader_is_slow() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;
    app.send(start(false, 0)).expect("the app takes it");
    let read = until(&app, |model| model.stage == Stage::Scanning).await;

    // A reader that looks away while the capture runs.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let latest = app.model();
    let next = app.next_model(read.seq).await.expect("the app is running");

    assert!(next.seq > read.seq + 1, "models were published meanwhile: {} {}", read.seq, next.seq);
    assert!(next.seq >= latest.seq, "the newest, not the next in line");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_ends_models_when_shut_down() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;
    app.send(start(false, 0)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0).await;

    timeout(WAIT, app.shutdown()).await.expect("shut down in time");

    let last = app.model();
    assert_eq!(last.value.stage, Stage::NoBridge, "the last model is the shut-down one");
    assert_eq!(app.next_model(last.seq).await, None);
    assert_eq!(app.send(start(false, 0)), Err(Rejected::ShutDown));
    // The capture closed out: its last batch committed and its end written.
    let names = captures(&dir.path().join("captures"));
    let conn = open_readonly(&dir.path().join("captures").join(&names[0])).expect("reopening");
    let ended: Option<i64> =
        conn.query_row("SELECT ended_at FROM capture", [], |r| r.get(0)).expect("capture row");
    assert!(ended.is_some(), "a shut-down capture closes its capture row out");
}

#[tokio::test(start_paused = true)]
async fn app_hands_over_last_model_when_shut_down_unread() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;
    app.send(start(false, 0)).expect("the app takes it");
    let read = until(&app, |model| model.stage == Stage::Scanning).await;
    assert!(read.value.wants.keep_alive);

    // The reader looks away while the app shuts down.
    timeout(WAIT, app.shutdown()).await.expect("shut down in time");
    let last = app.next_model(read.seq).await.expect("the shut-down model is unread");

    assert!(last.seq > read.seq, "{} after {}", last.seq, read.seq);
    assert_eq!(last.value.stage, Stage::NoBridge);
    assert!(!last.value.wants.keep_alive);
    assert_eq!(app.next_model(last.seq).await, None);
}
