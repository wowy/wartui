//! The app driven through its intents and read through its models, over the simulated fleet on a
//! paused clock.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::Offset;
use tokio::sync::watch;
use tokio::time::timeout;
use wartui_app::capture::dated_path;
use wartui_app::disk::testing::FakeDisk;
use wartui_app::settings::form::Row;
use wartui_app::settings::testing::PhoneStore;
use wartui_app::settings::{Bridge, Config, Link, Settings};
use wartui_app::view::PairingShown;
use wartui_bridge::LinkHandle;
use wartui_bridge::pipe::{Radio, RadioError, RadioErrorKind};
use wartui_bridge::remember::BridgeMemory;
use wartui_core::feed::FixFeed;
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::space::{RESERVE, WARN};
use wartui_core::store::{EndedBy, ended_by, open_readonly};
use wartui_mobile::{
    App, AppModel, Deps, DeviceIntent, DevicePicker, Host, HostForm, HostPlatform, Intent,
    LinkOver, Problem, Rejected, Remedy, ScanIntent, SettingsIntent, Stage, StartLock, TextLine,
    Tone, wording,
};

use crate::common::forgetting::Forgetting;
use crate::common::usb::SERIAL;
use crate::common::{
    PHONE, Picking, Quiet, Recalling, Unlocated, WAIT, captures, deps, deps_kept, fleet, on,
    relayed, reported, unstopped, until, until_saved,
};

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

/// The local time `offset_s` from UTC at `at`, as a civil time.
fn local(at: SystemTime, offset_s: i32) -> DateTime {
    let at = Timestamp::try_from(at).expect("a time in range");
    Offset::from_seconds(offset_s).expect("a real offset").to_datetime(at)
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
    assert_eq!(model.scan.start_lock, StartLock::default(), "every node is ready");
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
async fn app_numbers_notice_anew_when_same_words_are_said_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(deps(dir.path(), None));
    app.send(start(false, 0)).expect("the app takes it");
    let first = until(&app, |model| model.notice.is_some()).await.value.notice.expect("a notice");
    assert_eq!(first.id, 1);

    // Said again within 8 s, so a phone that hid the first shows this one.
    app.send(start(false, 0)).expect("the app takes it");
    let again = until(&app, |model| model.notice.as_ref().is_some_and(|notice| notice.id == 2))
        .await
        .value
        .notice
        .expect("a notice");
    assert_eq!(again.line, first.line);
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
        model.stage == Stage::Scanning && model.scan.headline.text == "scan wifi + bt"
    })
    .await;

    assert!(model.value.wants.keep_alive);
    assert!(model.value.scan.scans_bluetooth);
    until(&app, |model| model.scan.bluetooth_sightings > 0).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_summarizes_bluetooth_when_capture_was_started_with_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;
    app.send(start(true, 0)).expect("the app takes it");
    until(&app, |model| model.scan.bluetooth_sightings > 0).await;

    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::Summary).await.value;

    let summary = model.scan.summary.expect("the summary is shown");
    let bluetooth = summary.bluetooth.expect("the capture was started with Bluetooth");
    assert!(bluetooth.unique > 0 && bluetooth.sightings > 0, "{bluetooth:?}");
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
    assert_eq!(summary.reason, None, "the operator stopped it");
    assert!(summary.unique_wifi > 0 && summary.wifi_sightings > 0, "{summary:?}");
    let bands = summary.unique_wifi_by_band;
    assert!(bands.ghz2_4 + bands.ghz5 > 0, "{summary:?}");
    assert_eq!(summary.bluetooth, None, "the capture was started on Wi-Fi alone");
    assert!(summary.sources.is_empty(), "only the nodes scanned: {summary:?}");
    assert!(!model.wants.keep_alive);
    // The watch runs again on the link the capture gave back.
    until(&app, |model| model.link.up && model.scan.nodes_ok == 3).await;

    app.send(Intent::Scan(ScanIntent::DismissSummary)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::Idle).await.value;
    assert_eq!(model.scan.summary, None);
    app.shutdown().await;
}

/// An app over `link`, a fleet of three, scanning, whose captures stop by `disk`.
async fn scanning_on(
    dir: &Path,
    disk: &FakeDisk,
    link: impl Fn(u8) -> LinkHandle + Send + Sync + 'static,
) -> App {
    let deps = Deps { space: on(disk), ..deps(dir, None) };
    let app = App::start_with_simulator(deps, move |nodes| Ok(link(nodes)));
    app.send(simulate(3)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    app.send(start(false, 0)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0).await;
    app
}

#[tokio::test(start_paused = true)]
async fn app_reaches_summary_with_link_kept_when_capture_stops_itself() {
    let dir = tempfile::tempdir().expect("temp dir");
    let disk = FakeDisk::with(WARN);
    let app = scanning_on(dir.path(), &disk, fleet).await;

    disk.set(RESERVE - 1);
    let model = until(&app, |model| model.stage == Stage::Summary).await.value;

    let summary = model.scan.summary.expect("the summary is shown");
    assert!(summary.written > 0, "{summary:?}");
    let why = TextLine::new("stopped: storage nearly full, 255 MB free", Tone::Warning);
    assert_eq!(summary.reason, Some(why));
    assert!(summary.unique_wifi > 0 && summary.wifi_sightings > 0, "{summary:?}");
    assert_eq!(model.notice, None, "the link did not close");
    assert!(!model.wants.keep_alive);
    let conn = open_readonly(&dir.path().join("captures").join(&summary.file)).expect("reopening");
    assert_eq!(ended_by(&conn).expect("reading it"), Some(EndedBy::LowSpace));
    // The watch runs on the link the capture gave back.
    until(&app, |model| model.link.up && model.scan.nodes_ok == 3).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_disconnects_when_asked_while_capture_stops_itself() {
    let dir = tempfile::tempdir().expect("temp dir");
    let disk = FakeDisk::with(WARN);
    // The device answers no stop, so the capture is still stopping itself at the disconnect.
    let (asked, mut stopping) = watch::channel(false);
    let link = move |nodes| unstopped(nodes, asked.clone());
    let app = scanning_on(dir.path(), &disk, link).await;

    disk.set(RESERVE - 1);
    timeout(WAIT, stopping.wait_for(|asked| *asked)).await.expect("in time").expect("the link");
    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::NoBridge).await.value;

    assert_eq!(model.link.kind, None);
    let names = captures(&dir.path().join("captures"));
    assert_eq!(names.len(), 1, "the capture was saved: {names:?}");
    let conn = open_readonly(&dir.path().join("captures").join(&names[0])).expect("reopening");
    assert_eq!(ended_by(&conn).expect("reading it"), Some(EndedBy::LowSpace));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_returns_to_watch_with_no_file_when_space_is_under_the_reserve() {
    let dir = tempfile::tempdir().expect("temp dir");
    let deps = Deps { space: on(&FakeDisk::with(96 << 20)), ..deps(dir.path(), None) };
    let app = App::start_with_simulator(deps, |nodes| Ok(fleet(nodes)));
    app.send(simulate(3)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;

    app.send(start(false, 0)).expect("the app takes it");
    let model = until(&app, |model| model.notice.is_some()).await.value;

    let said = model.notice.expect("a notice").line.text;
    assert_eq!(said, "not enough space: 96 MB free, a capture needs 256 MB to start");
    assert_eq!(model.stage, Stage::Idle);
    assert!(captures(&dir.path().join("captures")).is_empty(), "no file is left");
    until(&app, |model| model.link.up && model.scan.nodes_ok == 3).await;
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
    assert_eq!(dropped.link.line.text, "link down: the device disconnected");
    // The header is on every tab, so neither tab repeats it.
    let told = [&dropped.device.faults, &dropped.scan.faults];
    assert!(!told.into_iter().flatten().any(|line| *line == dropped.link.line), "{told:?}");
    let card = dropped.device.bridge.expect("the device's card");
    assert_eq!(card.link.text, wording::RECONNECTING);

    down.send_replace(false);
    let back = until(&app, |model| model.link.up).await.value;
    assert_eq!(back.device.bridge.expect("the device's card").link.text, "simulated");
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

#[tokio::test(start_paused = true)]
async fn app_stops_capture_and_closes_link_when_disconnected_while_scanning() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;
    app.send(start(false, 0)).expect("the app takes it");
    let scanning = until(&app, |model| model.stage == Stage::Scanning).await.value;
    let confirm = scanning.device.disconnect_confirm.map(|line| line.text);
    assert_eq!(confirm.as_deref(), Some("stop the capture and disconnect?"));
    until(&app, |model| model.scan.wifi_sightings > 0).await;

    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::NoBridge).await.value;

    assert_eq!(model.link.kind, None);
    assert!(!model.link.up);
    assert_eq!(model.device.bridge, None);
    assert!(model.device.nodes.is_empty(), "{:?}", model.device.nodes);
    let names = captures(&dir.path().join("captures"));
    assert_eq!(names.len(), 1, "the capture was stopped and kept: {names:?}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_refuses_power_cycle_when_link_is_down() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (down, link_down) = watch::channel(false);
    let app = App::start_with_simulator(deps(dir.path(), None), move |nodes| {
        Ok(relayed(nodes, link_down.clone()))
    });
    app.send(simulate(3)).expect("the app takes it");
    let idle = until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    let slot = idle.value.device.nodes[0].slot;

    down.send_replace(true);
    let dropped = until(&app, |model| !model.link.up).await.value;
    let lock = dropped.device.nodes[0].power_cycle_lock.as_ref().map(|line| line.text.as_str());
    assert_eq!(lock, Some("link down"));

    app.send(Intent::Device(DeviceIntent::PowerCycle { slot })).expect("the app takes it");
    let told = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(told.notice.map(|notice| notice.line.text).as_deref(), Some("link down"));
    assert_eq!(told.stage, Stage::Idle);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_opens_pairing_when_asked_while_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;
    let pairing = |model: &AppModel| model.device.bridge.as_ref().map(|bridge| bridge.pairing);
    assert_eq!(pairing(&app.model().value), Some(PairingShown::Closed));

    app.send(Intent::Device(DeviceIntent::OpenPairing)).expect("the app takes it");
    let opened =
        until(&app, |model| matches!(pairing(model), Some(PairingShown::Open { .. }))).await.value;
    let Some(PairingShown::Open { secs: first }) = pairing(&opened) else { unreachable!() };
    assert!((110..=120).contains(&first), "{first}");

    tokio::time::sleep(Duration::from_secs(30)).await;
    let Some(PairingShown::Open { secs }) = pairing(&app.model().value) else {
        panic!("the window closed early");
    };
    assert!((first - 31..=first - 29).contains(&secs), "{first} then {secs}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_says_every_pairing_forgotten_when_forget_pairings_runs_over_simulator() {
    // The simulator reports no bond, so the first status after the clear says it is done, and the
    // link stays.
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), 3, None).await;
    let card = app.model().value.device.bridge.expect("a device card");
    assert_eq!(card.forget_lock, None);

    app.send(Intent::Device(DeviceIntent::ForgetPairings)).expect("the app takes it");
    let told = until(&app, |model| model.notice.is_some()).await.value;
    let notice = told.notice.expect("a notice").line;
    assert_eq!(notice, TextLine::new(wording::FORGOTTEN_ALL, Tone::Ok));
    assert_eq!(told.stage, Stage::Idle);
    assert!(told.link.up);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_bluetooth_address_when_simulated_device_forgets_every_pairing() {
    // The device remembered is another, which keeps its pairings.
    let dir = tempfile::tempdir().expect("temp dir");
    let memory = BridgeMemory::holding(Some([0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0]))
        .on_bluetooth(Some(BLUETOOTH_ADDRESS.to_owned()));
    let settings = Settings::new(None, Config::default(), memory.clone());
    let deps = Deps { settings, ..deps(dir.path(), None) };
    let app = App::start_with_simulator(deps, |nodes| Ok(fleet(nodes)));
    app.send(simulate(3)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.link.up).await;

    app.send(Intent::Device(DeviceIntent::ForgetPairings)).expect("the app takes it");
    let told = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(told.notice.expect("a notice").line.text, wording::FORGOTTEN_ALL);
    assert_eq!(memory.recall_bluetooth().as_deref(), Some(BLUETOOTH_ADDRESS));
    app.shutdown().await;
}

/// An app linked over Bluetooth through `radio`, idle.
async fn linked(dir: &Path, radio: &Arc<Forgetting>) -> App {
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir, None) });
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.link.up).await;
    app
}

/// Asserts `model` is at no device, with the problem a forget-all leaves.
fn left_to_forget(model: &AppModel, radio: &Forgetting) {
    assert_eq!(model.stage, Stage::NoBridge);
    let problem = model.device.connect.problem.as_ref().expect("a problem");
    assert_eq!(problem.line, TextLine::new(wording::FORGOT, Tone::Fault));
    assert_eq!(problem.detail, [TextLine::new(wording::FORGOT_ALL_DETAIL, Tone::Hint)]);
    assert_eq!(problem.remedy, Remedy::ForgetInSystemSettings);
    assert_eq!(problem.bridge, Some(radio.key()));
    assert_eq!(problem.over, Some(LinkOver::Bluetooth));
}

#[tokio::test(start_paused = true)]
async fn app_closes_link_and_offers_forget_in_settings_when_device_drops_after_reporting_none() {
    // The simulated device reports no pairing in the status behind the clear, then drops this
    // phone. The transport would reconnect on the phone's stale key, so the app ends the link.
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    let app = linked(dir.path(), &radio).await;

    app.send(Intent::Device(DeviceIntent::ForgetPairings)).expect("the app takes it");
    // Past a status poll, so a status newer than the send has arrived.
    tokio::time::sleep(Duration::from_secs(6)).await;
    radio.drop_link();
    let model = until(&app, |model| model.stage == Stage::NoBridge).await.value;
    left_to_forget(&model, &radio);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_watch_when_link_drops_before_device_reports_pairings_cleared() {
    // Out of range: the clear never lands, and the link drops. Closing would send the operator to
    // forget a device that still keeps every pairing, so the transport reconnects.
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    let app = linked(dir.path(), &radio).await;
    reported(&app).await;

    radio.deafen();
    app.send(Intent::Device(DeviceIntent::ForgetPairings)).expect("the app takes it");
    tokio::time::sleep(Duration::from_secs(6)).await;
    radio.drop_link();
    until(&app, |model| !model.link.up).await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    let model = app.model().value;
    assert_eq!(model.stage, Stage::Idle);
    assert_eq!(model.device.connect.problem, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_closes_link_and_offers_forget_in_settings_when_reconnect_meets_stale_pairing() {
    // No status said the clear landed before the drop, but the reconnect meets the phone's stale
    // pairing: the device dropped it.
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    let app = linked(dir.path(), &radio).await;
    reported(&app).await;

    radio.deafen();
    app.send(Intent::Device(DeviceIntent::ForgetPairings)).expect("the app takes it");
    tokio::time::sleep(Duration::from_secs(6)).await;
    radio.peer_forgot();
    radio.drop_link();
    let model = until(&app, |model| model.stage == Stage::NoBridge).await.value;
    left_to_forget(&model, &radio);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_watch_when_bluetooth_link_drops_with_no_forget_sent() {
    // A drop with no clear behind it is range's, and the transport reconnects.
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    let app = linked(dir.path(), &radio).await;

    radio.drop_link();
    let model = until(&app, |model| !model.link.up).await.value;
    assert_eq!(model.stage, Stage::Idle);
    assert_eq!(model.device.connect.problem, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_names_none_heard_when_find_devices_hears_no_device() {
    // FIND DEVICES connects none, and the empty list alone would say nothing.
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(Deps { radio: Some(Arc::new(Quiet)), ..deps(dir.path(), None) });
    app.send(Intent::Device(DeviceIntent::FindBridges)).expect("the app takes it");
    let model = until(&app, |model| model.device.connect.searched).await.value;
    assert!(model.device.connect.nearby.is_empty());
    let problem = model.device.connect.problem.expect("a problem");
    assert_eq!(problem.line.text, wording::NONE_ADVERTISING);
    app.shutdown().await;
}

/// The model once `ask`'s survey ends, on a phone whose scan wants location as `kind` and that
/// lists devices ending in `listed`, and the connects the phone was then asked for.
async fn surveyed_unlocated(
    kind: RadioErrorKind,
    listed: &[[u8; 2]],
    ask: DeviceIntent,
) -> (AppModel, usize) {
    let dir = tempfile::tempdir().expect("temp dir");
    let radio =
        Arc::new(Unlocated { kind, listed: listed.to_vec(), connects: AtomicUsize::new(0) });
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) });
    app.send(Intent::Device(ask)).expect("the app takes it");
    until(&app, |model| model.device.connect.searched).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    let model = app.model().value;
    app.shutdown().await;
    (model, radio.connects.load(Ordering::Relaxed))
}

/// Each kind a scan that wants location fails as, with its line and remedy.
const WANT_LOCATION: [(RadioErrorKind, &str, Remedy); 2] = [
    (
        RadioErrorKind::LocationRefused,
        wording::SEARCH_NEEDS_PRECISE_LOCATION,
        Remedy::GrantLocation,
    ),
    (
        RadioErrorKind::LocationOff,
        "location is off, so this phone cannot find the device over Bluetooth",
        Remedy::TurnLocationOn,
    ),
];

#[tokio::test(start_paused = true)]
async fn app_shows_known_devices_and_location_problem_when_find_devices_wants_location() {
    for (kind, line, remedy) in WANT_LOCATION {
        // With none known, the problem alone.
        for listed in [vec![[0x02, 0xAA], [0x02, 0xBB]], vec![[0x02, 0xAA]], vec![]] {
            let (model, connects) =
                surveyed_unlocated(kind, &listed, DeviceIntent::FindBridges).await;
            let connect = model.device.connect;
            let keys: Vec<&str> = connect.nearby.iter().map(|device| device.key.as_str()).collect();
            assert_eq!(keys, ["02:AA", "02:BB"][..listed.len()], "{kind:?}");
            let problem = connect.problem.expect("a problem");
            assert_eq!((problem.line.text.as_str(), problem.remedy), (line, remedy));
            assert_eq!((problem.bridge, problem.over), (None, None), "{kind:?}");
            assert_eq!((model.stage, connects), (Stage::NoBridge, 0), "{kind:?}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn app_connects_no_listed_device_when_connects_survey_wants_location() {
    // The phone knows one device and heard none, so it may be anywhere.
    for (kind, _, remedy) in WANT_LOCATION {
        let ask = DeviceIntent::Connect { bridge: None };
        let (model, connects) = surveyed_unlocated(kind, &[[0x02, 0xAA]], ask).await;
        assert_eq!((model.stage, connects), (Stage::NoBridge, 0), "{kind:?}");
        assert_eq!(model.device.connect.nearby.len(), 1, "{kind:?}");
        assert!(model.device.connect.progress.is_empty(), "{kind:?}");
        assert_eq!(model.device.connect.problem.expect("a problem").remedy, remedy);
    }
}

#[tokio::test(start_paused = true)]
async fn app_offers_to_pair_again_when_phone_forgets_device_under_a_watch() {
    // The operator forgets the device in the phone's settings while the app watches it. The
    // reconnect may not pair, so the transport ends rather than show a pairing request.
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) });
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle).await;

    radio.forget();
    let model = until(&app, |model| model.stage == Stage::NoBridge).await.value;
    let problem = model.device.connect.problem.expect("a problem");
    assert_eq!(problem.line.text, wording::phone_forgot(PHONE));
    assert_eq!(problem.remedy, Remedy::Retry);
    assert_eq!(problem.bridge, Some(radio.key()));
    assert_eq!(problem.over, Some(LinkOver::Bluetooth));
    app.shutdown().await;
}

/// The problem the operator's Connect meets on `radio`, whose subscriptions fail with `error`.
async fn connect_problem(dir: &Path, error: RadioError) -> Problem {
    let radio = Forgetting::new(2);
    radio.fail_subscriptions(error);
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir, None) });
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    let model = until(&app, |model| model.device.connect.problem.is_some()).await.value;
    app.shutdown().await;
    model.device.connect.problem.expect("a problem")
}

#[tokio::test(start_paused = true)]
async fn app_says_device_may_have_refused_when_pairing_fails_as_phone_connects() {
    // The device's pairing window is closed: the phone pairs as it subscribes, and the device
    // drops it within a second. Android names only the failed pairing, which range also ends.
    let dir = tempfile::tempdir().expect("temp dir");
    let failed = RadioError::new(RadioErrorKind::PairingFailed, "GATT status 257");
    let problem = connect_problem(dir.path(), failed).await;
    assert_eq!(problem.line.text, wording::may_have_refused(PHONE));
    assert_eq!(problem.remedy, Remedy::PowerCycleBridge);
}

#[tokio::test(start_paused = true)]
async fn app_leaves_scan_start_for_try_again_when_device_refuses_phone() {
    // The device's pairing window is closed, so no retry pairs, and each scans. Their pace leaves
    // the operator's TRY AGAIN a scan start, so the button shows no countdown.
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    radio.fail_subscriptions(RadioError::new(RadioErrorKind::PairingFailed, "GATT status 257"));
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) });
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    let model = until(&app, |model| model.device.connect.problem.is_some()).await.value;
    let problem = model.device.connect.problem.expect("a problem");
    assert_eq!(problem.line.text, wording::may_have_refused(PHONE));

    for second in 1..=60 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let connect = app.model().value.device.connect;
        assert_eq!(connect.retry_in_s, None, "{second} s in");
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_waits_for_try_again_when_operator_declines_pairing() {
    // A retry would raise the request the operator just turned down.
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    radio.fail_subscriptions(RadioError::new(RadioErrorKind::PairingNotAccepted, POISON));
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) });
    let connect = |bridge| Intent::Device(DeviceIntent::Connect { bridge });
    app.send(connect(None)).expect("the app takes it");
    let not_accepted = |model: &AppModel| {
        let problem = model.device.connect.problem.as_ref();
        model.stage == Stage::NoBridge
            && problem.is_some_and(|problem| problem.line.text == wording::PAIRING_NOT_ACCEPTED)
    };
    let model = until(&app, not_accepted).await.value;
    let problem = model.device.connect.problem.expect("a problem");
    assert_eq!(problem.detail, []);
    assert_eq!(problem.remedy, Remedy::Retry);
    assert_eq!(problem.bridge, Some(radio.key()));
    assert_eq!(problem.over, Some(LinkOver::Bluetooth));

    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(not_accepted(&app.model().value), "{:?}", app.model().value.device.connect);
    assert_eq!(radio.connects(), [true]);

    // TRY AGAIN connects to the device the problem names, and may pair.
    app.send(connect(problem.bridge)).expect("the app takes it");
    until(&app, |_| radio.connects().len() == 2).await;
    assert_eq!(radio.connects(), [true, true]);
    until(&app, not_accepted).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_does_not_say_device_refused_when_bonded_link_drops_before_subscription() {
    let dir = tempfile::tempdir().expect("temp dir");
    let dropped = RadioError::new(RadioErrorKind::Disconnected, "GATT status 8");
    let problem = connect_problem(dir.path(), dropped).await;
    assert_ne!(problem.line.text, wording::refused(PHONE));
    assert_ne!(problem.line.text, wording::may_have_refused(PHONE));
}

#[tokio::test(start_paused = true)]
async fn app_clears_problem_when_device_announces_itself() {
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    radio.fail_subscriptions(RadioError::new(RadioErrorKind::Disconnected, POISON));
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) });
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    until(&app, |model| model.device.connect.problem.is_some()).await;

    // The transport retries, and gets through.
    radio.restore_subscriptions();
    let model = until(&app, |model| model.stage == Stage::Idle).await.value;
    assert_eq!(model.device.connect.problem, None);
    assert!(model.device.connect.progress.is_empty());
    app.shutdown().await;
}

/// An iPhone, whose OS pairs a device in a picker of its own.
const IPHONE: Host = Host { form: HostForm::Phone, platform: HostPlatform::Ios };

/// An iPhone's app over `radio`, whose OS finds devices in `picker`.
fn with_picker(dir: &Path, radio: Arc<dyn Radio>, picker: &Arc<Picking>) -> App {
    let picker = Some(picker.clone() as Arc<dyn DevicePicker>);
    App::start(Deps { radio: Some(radio), picker, host: IPHONE, ..deps(dir, None) })
}

fn connect(bridge: Option<&str>) -> Intent {
    Intent::Device(DeviceIntent::Connect { bridge: bridge.map(str::to_owned) })
}

/// The keys of the devices `model` lists.
fn listed(model: &AppModel) -> Vec<&str> {
    model.device.connect.nearby.iter().map(|device| device.key.as_str()).collect()
}

/// An app linked over Bluetooth through `radio`, idle, once the operator picked its device.
async fn picked(dir: &Path, radio: &Arc<Forgetting>, picker: &Arc<Picking>) -> App {
    let app = with_picker(dir, radio.clone(), picker);
    picker.close(Ok(Some(radio.picked())));
    app.send(connect(None)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.link.up).await;
    app
}

#[tokio::test(start_paused = true)]
async fn app_connects_picked_device_when_find_devices_runs_with_a_picker() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    let app = with_picker(dir.path(), radio.clone(), &picker);
    let hint = app.model().value.device.connect.find_hint.expect("a hint");
    assert_eq!(hint, TextLine::new("if your device isn't listed, power-cycle it", Tone::Hint));

    app.send(Intent::Device(DeviceIntent::FindBridges)).expect("the app takes it");
    until(&app, |model| model.device.connect.searching).await;
    // No time limit: the operator is in it. And it takes no scan start.
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert!(app.model().value.device.connect.searching);
    assert_eq!((picker.asked(), radio.scans()), (vec![None], 0));

    picker.close(Ok(Some(radio.picked())));
    let model = until(&app, |model| model.stage == Stage::Idle).await.value;
    assert_eq!(model.link.kind, Some(LinkOver::Bluetooth));
    assert_eq!(listed(&model), [radio.key()]);
    assert!(!model.device.connect.searching && model.device.connect.searched);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_lists_paired_devices_when_picker_closes_with_nothing_picked_or_fails() {
    // The picker hides the devices already set up, so the list is how the operator reaches them.
    let failed = RadioError::new(RadioErrorKind::Other, POISON);
    for ask in [DeviceIntent::FindBridges, DeviceIntent::Connect { bridge: None }] {
        for (outcome, line) in
            [(Ok(None), None), (Err(failed.clone()), Some(wording::SEARCH_FAILED))]
        {
            let dir = tempfile::tempdir().expect("temp dir");
            let radio = Arc::new(Unlocated {
                kind: RadioErrorKind::Other,
                listed: vec![[0x02, 0xBB], [0x02, 0xAA]],
                connects: AtomicUsize::new(0),
            });
            let picker = Arc::new(Picking::default());
            let app = with_picker(dir.path(), radio.clone(), &picker);
            picker.close(outcome);
            app.send(Intent::Device(ask.clone())).expect("the app takes it");
            let model = until(&app, |model| model.device.connect.searched).await.value;

            assert_eq!(listed(&model), ["02:AA", "02:BB"], "{ask:?}");
            let problem = model.device.connect.problem;
            assert_eq!(problem.map(|problem| problem.line.text).as_deref(), line, "{ask:?}");
            assert_eq!(model.stage, Stage::NoBridge, "{ask:?}");
            assert_eq!(radio.connects.load(Ordering::Relaxed), 0, "{ask:?}");
            app.shutdown().await;
        }
    }
}

/// Asserts TRY AGAIN on the problem `app` shows picks `radio`'s device again.
async fn assert_picks_again(app: &App, radio: &Forgetting, picker: &Picking) {
    let problem = app.model().value.device.connect.problem.expect("a problem");
    assert_eq!((problem.remedy, problem.bridge), (Remedy::Retry, Some(radio.key())));
    assert_eq!(problem.over, Some(LinkOver::Bluetooth));
    assert_connect_picks(app, Some(&radio.key()), radio, picker).await;
}

/// Asserts a Connect naming `bridge` picks `radio`'s device again.
async fn assert_connect_picks(
    app: &App,
    bridge: Option<&str>,
    radio: &Forgetting,
    picker: &Picking,
) {
    let before = picker.asked().len();
    app.send(connect(bridge)).expect("the app takes it");
    let model = until(app, |model| model.device.connect.searching).await.value;
    assert_eq!((model.stage, model.device.connect.problem), (Stage::NoBridge, None));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let again = [0, 3].map(|at| u8::from_str_radix(&radio.key()[at..at + 2], 16).expect("hex"));
    assert_eq!(picker.asked()[before..], [Some(again)]);
}

/// The problem `app` shows once its line reads `line`.
async fn until_problem(app: &App, line: &str) -> Problem {
    let told = |model: &AppModel| {
        model.device.connect.problem.as_ref().is_some_and(|problem| problem.line.text == line)
    };
    until(app, told).await.value.device.connect.problem.expect("a problem")
}

/// An app whose connect to `radio`'s device, set up on this phone, met a pairing the device
/// dropped, with the wait still retrying.
async fn dropped_by_device(dir: &Path, radio: &Arc<Forgetting>, picker: &Arc<Picking>) -> App {
    radio.picked();
    radio.peer_forgot();
    let app = with_picker(dir, radio.clone(), picker);
    app.send(connect(Some(&radio.key()))).expect("the app takes it");
    until_problem(&app, &wording::forgot(IPHONE)).await;
    assert_eq!(app.model().value.stage, Stage::Connecting);
    app
}

#[tokio::test(start_paused = true)]
async fn app_picks_device_again_when_power_cycle_ends_a_try_after_the_device_dropped_pairing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    let app = dropped_by_device(dir.path(), &radio, &picker).await;

    // The operator does as told. The reboot ends a try as a device not answering, which replaces
    // the problem.
    radio.power(false);
    let problem = until_problem(&app, wording::UNREACHED).await;
    assert_eq!(problem.bridge, Some(radio.key()));
    radio.power(true);
    assert_picks_again(&app, &radio, &picker).await;

    picker.close(Ok(Some(radio.picked())));
    let model = until(&app, |model| model.stage == Stage::Idle && model.link.up).await.value;
    assert_eq!(model.device.connect.problem, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_picks_device_again_when_its_pick_closed_with_nothing_picked() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    let app = dropped_by_device(dir.path(), &radio, &picker).await;
    // With none remembered, a Connect that names none means it too.
    let key = radio.key();
    for bridge in [Some(key.as_str()), None, Some(key.as_str())] {
        assert_connect_picks(&app, bridge, &radio, &picker).await;
        picker.close(Ok(None));
        let model = until(&app, |model| !model.device.connect.searching).await.value;
        assert_eq!(model.device.connect.problem, None);
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_names_device_and_picks_it_again_when_its_pick_failed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    let app = dropped_by_device(dir.path(), &radio, &picker).await;
    for _ in 0..2 {
        assert_connect_picks(&app, Some(&radio.key()), &radio, &picker).await;
        picker.close(Err(RadioError::new(RadioErrorKind::Other, POISON)));
        until_problem(&app, wording::SEARCH_FAILED).await;
        assert_picks_again(&app, &radio, &picker).await;
        picker.close(Ok(None));
        until(&app, |model| !model.device.connect.searching).await;
    }
    app.shutdown().await;
}

/// An iPhone's app over `radio` that remembers a device at `mac`.
fn remembering(dir: &Path, radio: &Arc<Forgetting>, picker: &Arc<Picking>, mac: [u8; 6]) -> App {
    let memory = BridgeMemory::holding(Some(mac)).on_bluetooth(Some(BLUETOOTH_ADDRESS.to_owned()));
    let settings = Settings::new(None, Config::default(), memory);
    App::start(Deps {
        radio: Some(radio.clone()),
        picker: Some(picker.clone()),
        settings,
        host: IPHONE,
        ..deps(dir, None)
    })
}

#[tokio::test(start_paused = true)]
async fn app_picks_device_again_when_launch_finds_it_forgotten_in_settings() {
    // iOS then tells the app of no such device: no scan hears it, and its recall says so.
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    let app = remembering(dir.path(), &radio, &picker, radio.mac());

    until_problem(&app, &wording::phone_forgot(IPHONE)).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(app.model().value.stage, Stage::NoBridge);
    assert_eq!(picker.asked(), [], "the launch opened the picker");
    assert_eq!((radio.scans(), radio.connects()), (0, vec![]));
    assert_picks_again(&app, &radio, &picker).await;
    // It is the device remembered, so a Connect that names none means it too.
    picker.close(Ok(None));
    until(&app, |model| !model.device.connect.searching).await;
    assert_connect_picks(&app, None, &radio, &picker).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_picks_device_again_when_connect_follows_forget_all_pairings() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    let app = picked(dir.path(), &radio, &picker).await;

    app.send(Intent::Device(DeviceIntent::ForgetPairings)).expect("the app takes it");
    // Past a status poll, so a status newer than the send has arrived.
    tokio::time::sleep(Duration::from_secs(6)).await;
    radio.drop_link();
    let model = until(&app, |model| model.stage == Stage::NoBridge).await.value;
    let problem = model.device.connect.problem.expect("a problem");
    assert_eq!(problem.line.text, wording::forgot(IPHONE));
    assert_eq!(problem.detail[0].text, wording::forgot_all_detail(IPHONE));
    assert_picks_again(&app, &radio, &picker).await;
    app.shutdown().await;
}

/// Drop `app`'s held link with the pairing gone from the device, as another computer's clear
/// leaves it, and wait for the link line to say so. The stage stays.
async fn lose_pairing(app: &App, radio: &Forgetting) {
    let stage = app.model().value.stage;
    radio.peer_forgot();
    radio.drop_link();
    // The device is near, and refuses the phone's pairing at each reconnect.
    until(app, |model| !model.link.up).await;
    radio.restore_link();
    let lost = |model: &AppModel| model.link.line.text.ends_with(wording::PAIRING_LOST);
    until(app, lost).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    let model = app.model().value;
    assert_eq!((model.stage, model.device.connect.problem), (stage, None));
}

#[tokio::test(start_paused = true)]
async fn app_shows_pairing_gone_and_picks_when_disconnected_after_held_link_lost_it() {
    for capturing in [false, true] {
        let dir = tempfile::tempdir().expect("temp dir");
        let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
        let app = picked(dir.path(), &radio, &picker).await;
        if capturing {
            until(&app, |model| model.scan.nodes_ok == 2).await;
            app.send(start(false, 0)).expect("the app takes it");
            until(&app, |model| model.stage == Stage::WaitingForFix).await;
            app.send(Intent::Scan(ScanIntent::StartWithoutFix)).expect("the app takes it");
            until(&app, |model| model.stage == Stage::Scanning).await;
        }
        lose_pairing(&app, &radio).await;

        // A capture is saved first, and the problem shows once its stop ends.
        app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
        let model = until(&app, |model| model.stage == Stage::NoBridge).await.value;
        let problem = model.device.connect.problem.expect("a problem");
        assert_eq!(problem.line.text, wording::forgot(IPHONE), "capturing {capturing}");
        assert_eq!(problem.detail[0].text, wording::stale_detail(IPHONE));
        assert_picks_again(&app, &radio, &picker).await;
        app.shutdown().await;
    }
}

#[tokio::test(start_paused = true)]
async fn app_names_no_problem_when_held_link_came_back_before_disconnect() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    let app = picked(dir.path(), &radio, &picker).await;
    lose_pairing(&app, &radio).await;
    // Two drops at range can read as a pairing gone, and the next reconnect shows it is not.
    radio.picked();
    until(&app, |model| model.link.up).await;

    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::NoBridge).await.value;
    assert_eq!(model.device.connect.problem, None);
    let asked = picker.asked().len();
    app.send(connect(Some(&radio.key()))).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle).await;
    assert_eq!(picker.asked().len(), asked, "an ordinary Connect");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_opens_link_when_connect_means_another_device_while_one_is_unpaired() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    radio.picked();
    radio.peer_forgot();
    // Another device is the one remembered, so a Connect that names none means that one.
    let app = remembering(dir.path(), &radio, &picker, [0x02, 0, 0x5E, 0x10, 0x02, 0xBB]);
    app.send(connect(Some(&radio.key()))).expect("the app takes it");
    until_problem(&app, &wording::forgot(IPHONE)).await;
    for bridge in [Some("02:BB"), None] {
        app.send(connect(bridge)).expect("the app takes it");
        let model = until(&app, |model| {
            let steps = &model.device.connect.progress;
            steps.last().is_some_and(|step| step.text == wording::connecting_to(Some("02:BB")))
        });
        assert_eq!(model.await.value.stage, Stage::Connecting, "{bridge:?}");
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(picker.asked(), [], "{bridge:?}");
    }
    // The unpaired one is held through it.
    assert_connect_picks(&app, Some(&radio.key()), &radio, &picker).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_opens_link_when_connect_failed_with_the_pairing_kept() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    radio.picked();
    radio.fail_subscriptions(RadioError::new(RadioErrorKind::Disconnected, POISON));
    let app = with_picker(dir.path(), radio.clone(), &picker);
    for _ in 0..2 {
        app.send(connect(Some(&radio.key()))).expect("the app takes it");
        until(&app, |model| model.device.connect.problem.is_some()).await;
    }
    assert_eq!(picker.asked(), []);
    app.shutdown().await;
}

/// The devices `model` lists, each with whether it is the one remembered.
fn marked(model: &AppModel) -> Vec<(&str, bool)> {
    let nearby = &model.device.connect.nearby;
    nearby.iter().map(|device| (device.key.as_str(), device.remembered)).collect()
}

/// Send `app` a Disconnect, and give the model once no link is open and `seen` holds.
async fn disconnected(app: &App, seen: impl Fn(&AppModel) -> bool) -> AppModel {
    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
    until(app, |model| model.stage == Stage::NoBridge && seen(model)).await.value
}

#[tokio::test(start_paused = true)]
async fn app_lists_device_set_up_when_it_starts_with_a_picker_and_none_remembered() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    radio.picked();
    let app = with_picker(dir.path(), radio.clone(), &picker);

    let model = until(&app, |model| !listed(model).is_empty()).await.value;
    assert_eq!(marked(&model), [(radio.key().as_str(), false)]);
    // The list is no search: the operator asked for nothing.
    let connect = &model.device.connect;
    assert!(!connect.searching && !connect.searched);
    assert_eq!((&connect.problem, connect.progress.len()), (&None, 0));
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(app.model().value.stage, Stage::NoBridge);
    assert_eq!((picker.asked(), radio.connects(), radio.scans()), (vec![], vec![], 0));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_drops_device_from_list_when_forgotten_in_settings_at_rest() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    radio.picked();
    radio.set_up_another([0x02, 0xBB]);
    let app = with_picker(dir.path(), radio.clone(), &picker);
    until(&app, |model| listed(model).len() == 2).await;

    radio.forget();
    picker.change();
    let model = until(&app, |model| listed(model).len() == 1).await.value;
    assert_eq!(listed(&model), ["02:BB"]);
    // It is no search, and no reason to show the picker.
    let connect = &model.device.connect;
    assert!(!connect.searching && !connect.searched && connect.problem.is_none());
    assert_eq!(picker.asked(), []);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_lists_nothing_when_devices_change_while_one_is_connected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    let app = picked(dir.path(), &radio, &picker).await;
    let (listings, before) = (radio.listings(), listed(&app.model().value).join(" "));

    radio.set_up_another([0x02, 0xBB]);
    picker.change();
    tokio::time::sleep(Duration::from_secs(60)).await;
    let model = app.model().value;
    assert_eq!((radio.listings(), listed(&model).join(" ")), (listings, before));
    assert_eq!(model.stage, Stage::Idle);

    // The end of the link lists them, the change included.
    let model = disconnected(&app, |model| listed(model).len() == 2).await;
    assert_eq!(listed(&model), ["02:BB", radio.key().as_str()]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_lists_remembered_device_when_disconnected_after_its_launch_connected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    radio.picked();
    let app = remembering(dir.path(), &radio, &picker, radio.mac());
    let model = until(&app, |model| model.stage == Stage::Idle).await.value;
    // The launch connected it, so nothing was listed.
    assert_eq!(listed(&model), [""; 0]);

    let model = disconnected(&app, |model| !listed(model).is_empty()).await;
    assert_eq!(marked(&model), [(radio.key().as_str(), true)]);
    assert!(!model.device.connect.searched);
    assert_eq!(picker.asked(), []);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_lists_device_set_up_when_a_connect_is_canceled() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    radio.picked();
    radio.power(false);
    let app = remembering(dir.path(), &radio, &picker, radio.mac());
    until_problem(&app, wording::UNREACHED).await;
    let model = app.model().value;
    assert_eq!((model.stage, listed(&model)), (Stage::Connecting, vec![]));

    let model = disconnected(&app, |model| !listed(model).is_empty()).await;
    assert_eq!(marked(&model), [(radio.key().as_str(), true)]);
    // Why the connect failed stays beside the list.
    let problem = model.device.connect.problem.expect("a problem");
    assert_eq!(problem.line.text, wording::UNREACHED);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_marks_last_device_connected_when_disconnected_with_two_set_up() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
    radio.picked();
    radio.set_up_another([0x02, 0xBB]);
    let app = remembering(dir.path(), &radio, &picker, [0x02, 0, 0x5E, 0x10, 0x02, 0xBB]);
    // The launch's connect to the other, which is out of range, is canceled.
    until(&app, |model| model.stage == Stage::Connecting).await;
    let key = radio.key();
    let marks = |model: &AppModel, last: &str| {
        let mut marked = marked(model);
        marked.sort_unstable();
        let mut expected = [("02:BB", last == "02:BB"), (key.as_str(), last == key)];
        expected.sort_unstable();
        marked == expected
    };
    disconnected(&app, |model| marks(model, "02:BB")).await;

    app.send(connect(Some(&key))).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle).await;
    disconnected(&app, |model| marks(model, &key)).await;
    assert_eq!(picker.asked(), []);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_drops_listing_when_it_answers_with_the_picker_on_screen() {
    // The list is the pick's own however it closed.
    for outcome in [Ok(None), Err(RadioError::new(RadioErrorKind::Other, POISON))] {
        let dir = tempfile::tempdir().expect("temp dir");
        let (radio, picker) = (Forgetting::iphone(2), Arc::new(Picking::default()));
        radio.picked();
        radio.hold_listings(true);
        let app = with_picker(dir.path(), radio.clone(), &picker);
        app.send(Intent::Device(DeviceIntent::FindBridges)).expect("the app takes it");
        until(&app, |model| model.device.connect.searching).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(radio.listings(), 1, "the start's list");
        let before = app.model().value.device;

        radio.hold_listings(false);
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(app.model().value.device, before);

        picker.close(outcome);
        let model = until(&app, |model| model.device.connect.searched).await.value;
        assert_eq!(listed(&model), [radio.key()]);
        assert_eq!(radio.listings(), 2, "the pick's own list");
        app.shutdown().await;
    }
}

#[tokio::test(start_paused = true)]
async fn app_lists_by_survey_alone_when_platform_has_no_picker() {
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    radio.set_up_another([0x02, 0xBB]);
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) });
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!((radio.listings(), listed(&app.model().value)), (0, vec![]));

    // A connect's own scan may list, so count from the device connected.
    app.send(connect(Some(&radio.key()))).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle).await;
    let before = radio.listings();
    disconnected(&app, |_| true).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!((radio.listings(), listed(&app.model().value)), (before, vec![]));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_surveys_when_platform_has_no_picker() {
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) });
    app.send(Intent::Device(DeviceIntent::FindBridges)).expect("the app takes it");
    let model = until(&app, |model| model.device.connect.searched).await.value;
    assert_eq!(radio.scans(), 1);
    assert_eq!(listed(&model), [radio.key()]);
    // FIND DEVICES connects none.
    assert_eq!(model.stage, Stage::NoBridge);
    assert_eq!(model.device.connect.find_hint, None);
    app.shutdown().await;
}

/// The Bluetooth address a phone holds for a device it has reached over Bluetooth.
const BLUETOOTH_ADDRESS: &str = "02:00:5E:10:44:C1";

/// An app opened over `radio` after a session over USB, holding `memory`.
fn launched_after_usb(dir: &Path, radio: &Arc<Forgetting>, memory: BridgeMemory) -> App {
    let bridge = Bridge { link: Some(Link::Usb), ..Bridge::default() };
    let config = Config { bridge, ..Config::default() };
    let settings = Settings::new(None, config, memory);
    App::start(Deps { radio: Some(radio.clone()), settings, ..deps(dir, None) })
}

#[tokio::test(start_paused = true)]
async fn app_connects_over_bluetooth_at_launch_when_last_link_was_usb() {
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    let memory = BridgeMemory::holding(Some(radio.mac()))
        .on_port(Some(SERIAL.to_owned()))
        .on_bluetooth(Some(BLUETOOTH_ADDRESS.to_owned()));
    let app = launched_after_usb(dir.path(), &radio, memory);

    let model = until(&app, |model| model.stage == Stage::Idle).await.value;
    assert_eq!(model.link.kind, Some(LinkOver::Bluetooth));
    // The operator asked for nothing, so no connect may raise a pairing request.
    let connects = radio.connects();
    assert!(!connects.is_empty());
    assert!(connects.iter().all(|may_pair| !may_pair), "{connects:?}");
    app.shutdown().await;
}

/// Asserts an app opened with `memory` connects to nothing in its first minute, and names no
/// problem.
async fn assert_launch_connects_nothing(radio: &Arc<Forgetting>, memory: BridgeMemory) {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = launched_after_usb(dir.path(), radio, memory);
    assert_connects_nothing(&app, radio).await;
    app.shutdown().await;
}

/// Asserts `app`, just started, connects to nothing in its first minute, and names no problem.
async fn assert_connects_nothing(app: &App, radio: &Forgetting) {
    tokio::time::sleep(Duration::from_secs(60)).await;
    let model = app.model().value;
    assert_eq!(model.stage, Stage::NoBridge);
    assert_eq!(model.device.connect.problem, None);
    assert!(radio.connects().is_empty(), "{:?}", radio.connects());
}

#[tokio::test(start_paused = true)]
async fn app_connects_nothing_at_launch_when_device_was_reached_only_over_usb() {
    // The phone may hold no pairing with it, and a connect that finds none would show a problem
    // nobody asked about.
    let radio = Forgetting::new(2);
    let memory = BridgeMemory::holding(Some(radio.mac())).on_port(Some(SERIAL.to_owned()));
    assert_launch_connects_nothing(&radio, memory).await;
}

#[tokio::test(start_paused = true)]
async fn app_connects_nothing_at_launch_when_remembering_is_off() {
    let radio = Forgetting::new(2);
    let memory = BridgeMemory::holding(Some(radio.mac()));
    memory.set_enabled(false);
    // Turning it off cleared the memory. The address goes back in, so only the switch hides it.
    let memory = memory.on_bluetooth(Some(BLUETOOTH_ADDRESS.to_owned()));
    assert_launch_connects_nothing(&radio, memory).await;
}

#[tokio::test(start_paused = true)]
async fn app_connects_nothing_at_launch_when_remembering_is_off_and_last_link_was_bluetooth() {
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    let bridge = Bridge { remember: Some(false), link: Some(Link::Bluetooth), ..Bridge::default() };
    let phone = PhoneStore::holding(&Config { bridge, ..Config::default() });
    let kept = deps_kept(dir.path(), &phone);
    let app = App::start(Deps { radio: Some(radio.clone()), ..kept });
    assert_connects_nothing(&app, &radio).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_connects_at_launch_when_remembering_went_off_and_on_over_bluetooth() {
    // Off forgets the device. On remembers the one connected by its address alone: its Bluetooth
    // address comes with the next connection.
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let radio = Forgetting::new(2);
    let kept = deps_kept(dir.path(), &phone);
    let app = App::start(Deps { radio: Some(radio.clone()), ..kept });
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle).await;
    until_saved(&phone, |saved| {
        saved.bluetooth_address.is_some() && saved.link == Some(Link::Bluetooth)
    })
    .await;
    let flip = || Intent::Settings(SettingsIntent::Step { row: Row::RememberBridge, delta: 1 });
    app.send(flip()).expect("the app takes it");
    until_saved(&phone, |saved| saved.remember == Some(false)).await;
    app.send(flip()).expect("the app takes it");
    until_saved(&phone, |saved| saved.mac.is_some()).await;
    app.shutdown().await;

    let saved = phone.config().bridge;
    assert_eq!(saved.mac, Some(radio.mac()));
    assert_eq!(saved.link, Some(Link::Bluetooth));
    assert_eq!(saved.bluetooth_address, None);

    // The app opens again, over a radio that has connected to nothing.
    let radio = Forgetting::new(2);
    assert_eq!(saved.mac, Some(radio.mac()), "the same device");
    let kept = deps_kept(dir.path(), &phone);
    let app = App::start(Deps { radio: Some(radio.clone()), ..kept });
    let model = until(&app, |model| model.stage == Stage::Idle).await.value;
    assert_eq!(model.link.kind, Some(LinkOver::Bluetooth));
    let connects = radio.connects();
    assert!(!connects.is_empty());
    assert!(connects.iter().all(|may_pair| !may_pair), "{connects:?}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_shows_one_unchanging_problem_at_launch_when_device_is_off() {
    // A silent round of the wait comes first, then the direct connect's timeout, then a scan that
    // hears nothing: one situation, so the box reads the same through all three.
    const DEVICE: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Arc::new(Recalling::default());
    let memory =
        BridgeMemory::holding(Some(DEVICE)).on_bluetooth(Some(BLUETOOTH_ADDRESS.to_owned()));
    let settings = Settings::new(None, Config::default(), memory);
    let app = App::start(Deps { radio: Some(radio.clone()), settings, ..deps(dir.path(), None) });
    let hint = |text: &str| TextLine::new(text, Tone::Hint);
    let off = Problem {
        line: TextLine::new("the device is not answering", Tone::Warning),
        detail: vec![
            hint("check it is powered and in range"),
            hint("if another phone or computer is using it, disconnect it there"),
        ],
        remedy: Remedy::Retry,
        bridge: Some("44:C0".to_owned()),
        over: Some(LinkOver::Bluetooth),
    };

    let mut model = until(&app, |model| model.device.connect.problem.is_some()).await;
    // The direct connect is still under way.
    assert_eq!(radio.connects.load(Ordering::Relaxed), 1);
    assert_eq!(radio.scans.load(Ordering::Relaxed), 0);
    // The transport scans only once the direct connect has failed, and scans again only once the
    // first scan has. Each model is looked at for a minute past the second failure.
    let began = tokio::time::Instant::now();
    let mut until_at = None;
    loop {
        assert!(began.elapsed() < 2 * WAIT, "the transport never scanned twice");
        assert_eq!(model.value.device.connect.problem.as_ref(), Some(&off));
        assert_eq!(model.value.link.line, hint(wording::CONNECTING));
        if until_at.is_none() && radio.scans.load(Ordering::Relaxed) >= 2 {
            until_at = Some(tokio::time::Instant::now() + Duration::from_secs(60));
        }
        if until_at.is_some_and(|at| tokio::time::Instant::now() >= at) {
            break;
        }
        // A model that changed, or the same one a second on.
        let next = timeout(Duration::from_secs(1), app.next_model(model.seq)).await;
        model = next.map_or_else(|_| app.model(), |next| next.expect("the app is running"));
    }
    assert_eq!(radio.connects.load(Ordering::Relaxed), 1, "every later try scanned");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_link_line_says_connecting_when_a_connect_fails_after_a_pairing_notice() {
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    // Past the transport's notice, 3 s in.
    let failed = RadioError::new(RadioErrorKind::PairingFailed, POISON);
    radio.fail_subscriptions_after(Duration::from_secs(5), failed);
    let app = App::start(Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) });
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    let told = |model: &AppModel, line: &str| {
        model.device.connect.problem.as_ref().is_some_and(|problem| problem.line.text == line)
    };

    let model = until(&app, |model| told(model, &wording::accept_pairing(PHONE))).await.value;
    let notice = wartui_bridge::reasons::pairing_notice(&radio.key(), false);
    assert_eq!(model.link.line, TextLine::new(notice, Tone::Hint));

    let model = until(&app, |model| told(model, &wording::may_have_refused(PHONE))).await.value;
    assert_eq!(model.link.line, TextLine::new(wording::CONNECTING, Tone::Hint));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_offers_to_pair_again_when_launch_finds_phone_forgot_device() {
    // The device is remembered, and the phone forgot it while the app was closed. The launch's
    // connect may not pair, so it shows no pairing request, and the no-device screen says why.
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    radio.forget();
    let bridge = Bridge { link: Some(Link::Bluetooth), ..Bridge::default() };
    let config = Config { bridge, ..Config::default() };
    let memory =
        BridgeMemory::holding(Some(radio.mac())).on_bluetooth(Some(BLUETOOTH_ADDRESS.to_owned()));
    let settings = Settings::new(None, config, memory);
    let deps = Deps { radio: Some(radio.clone()), settings, ..deps(dir.path(), None) };
    let app = App::start(deps);

    let model = until(&app, |model| model.device.connect.problem.is_some()).await.value;
    assert_eq!(model.stage, Stage::NoBridge);
    let problem = model.device.connect.problem.expect("a problem");
    assert_eq!(problem.line.text, wording::phone_forgot(PHONE));
    assert_eq!(problem.remedy, Remedy::Retry);
    assert_eq!(problem.bridge, Some(radio.key()));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_names_last_two_octets_when_launch_connection_drops_before_device_answers() {
    // The launch reaches the remembered address without a scan, so the app has heard no octets.
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Forgetting::new(2);
    radio.recall_unheard();
    radio.fail_subscriptions(RadioError::new(RadioErrorKind::Disconnected, POISON));
    let bridge = Bridge { link: Some(Link::Bluetooth), ..Bridge::default() };
    let config = Config { bridge, ..Config::default() };
    let memory =
        BridgeMemory::holding(Some(radio.mac())).on_bluetooth(Some(BLUETOOTH_ADDRESS.to_owned()));
    let settings = Settings::new(None, config, memory);
    let app = App::start(Deps { radio: Some(radio.clone()), settings, ..deps(dir.path(), None) });

    let model = until(&app, |model| model.device.connect.problem.is_some()).await.value;
    // A scan would have heard the octets.
    assert_eq!((radio.scans(), radio.connects()), (0, vec![false]));
    let line = model.device.connect.problem.expect("a problem").line.text;
    assert_eq!(line, wartui_bridge::reasons::dropped_before_answer(&radio.key()));
    plain(&line);
    app.shutdown().await;
}

/// A stack's words, which no line the phone shows may hold.
const POISON: &str = "GATT status 257 CCCD D-Bus os error 16";

/// Asserts `text` holds none of [`POISON`].
fn plain(text: &str) {
    for word in ["GATT", "257", "CCCD", "D-Bus", "os error"] {
        assert!(!text.contains(word), "{text}");
    }
}

#[tokio::test(start_paused = true)]
async fn app_says_simulator_did_not_start_when_simulator_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start_with_simulator(deps(dir.path(), None), |_| {
        Err(wartui_bridge::TransportError::Bluetooth(POISON.to_owned()))
    });
    app.send(simulate(3)).expect("the app takes it");
    let told = until(&app, |model| model.notice.is_some()).await.value;
    let notice = told.notice.expect("a notice").line;
    assert_eq!(notice.text, wording::NOT_SIMULATED);
    plain(&notice.text);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_says_capture_file_not_created_when_captures_directory_cannot_be_made() {
    let dir = tempfile::tempdir().expect("temp dir");
    // A file where the directory goes, so making it fails in the OS's words.
    std::fs::write(dir.path().join("captures"), POISON).expect("writing the file");
    let app = idle(dir.path(), 3, None).await;
    app.send(start(false, 0)).expect("the app takes it");
    let told = until(&app, |model| {
        model.notice.as_ref().is_some_and(|notice| notice.line.text == wording::CAPTURE_NOT_CREATED)
    })
    .await
    .value;
    plain(&told.notice.expect("a notice").line.text);
    assert_eq!(told.stage, Stage::Idle);
    app.shutdown().await;
}
