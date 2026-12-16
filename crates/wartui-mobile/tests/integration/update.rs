//! UPDATE driven through its intents and read through the Device tab's model, over the simulated
//! fleet on a paused clock, with each release served on a local listener.

use std::io::Read;
use std::net::TcpListener;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use tokio::sync::mpsc as channel;
use wartui_app::settings::form::Row;
use wartui_app::update::release::Releases;
use wartui_bridge::sim::{SimConfig, SimTransport, minor_behind};
use wartui_bridge::{LinkHandle, link_pair};
use wartui_core::ubx::valset_rate;
use wartui_mobile::{
    App, AppModel, Deps, DeviceIntent, Intent, Numbered, ScanIntent, SettingsIntent, Stage,
    UpdateOutcome, wording,
};
use wartui_proto::bus::{NODE_VERSION, Version};
use wartui_proto::link::{BRIDGE_VERSION, HostToBridge};

use crate::common::release::{self, OTHER_SUM, TAG};
use crate::common::{NOWHERE, WAIT, deps, until};

/// The words the app says, for the notices and outcomes the tests read.
mod words {
    pub const NOTHING_TO_UPDATE: &str = "the device and its nodes are up to date";
    pub const NODES_UP_TO_DATE: &str =
        "the nodes are up to date; update the device from a computer";
    pub const STOP_IT_FIRST: &str = "an update is running: stop it first";
    pub const STOPPED_NOTHING_SENT: &str = "update stopped: nothing was sent";
    pub const NO_RELEASE: &str = "this build names no release";
    pub const CAPTURE: &str = "a capture runs";
}

fn update() -> Intent {
    Intent::Device(DeviceIntent::Update)
}

fn stop_update() -> Intent {
    Intent::Device(DeviceIntent::StopUpdate)
}

fn settings(intent: SettingsIntent) -> Intent {
    Intent::Settings(intent)
}

fn simulate(nodes: u8) -> Intent {
    Intent::Device(DeviceIntent::Simulate { nodes })
}

/// Past the 10 s a live Apply holds the form, so the model shows the device's reports.
const HOLD_PAST: Duration = Duration::from_secs(11);

fn notice(model: &AppModel) -> &str {
    model.notice.as_ref().map_or("", |notice| notice.line.text.as_str())
}

/// `row`'s value, or empty when it is locked or not shown.
fn value(model: &AppModel, row: Row) -> String {
    let card = model.settings.rows.iter().find(|card| card.row == row);
    card.filter(|card| card.lock.is_none()).map(|card| card.value.text.clone()).unwrap_or_default()
}

/// A fleet of `nodes` a minor behind this tree's nodes, fast-forwarded.
fn behind(nodes: u8) -> SimConfig {
    SimConfig {
        node_count: nodes,
        speed: 60.0,
        fleet_version: minor_behind(NODE_VERSION),
        ..SimConfig::default()
    }
}

/// An app whose build names [`TAG`], fetching from `base`, over the fleet `sim` configures.
fn app(dir: &Path, base: &str, sim: impl Fn(u8) -> SimConfig + Send + Sync + 'static) -> App {
    let deps = Deps {
        build: release::build(),
        releases: Releases { base: base.to_owned() },
        ..deps(dir, None)
    };
    App::start_with_simulator(deps, move |nodes| SimTransport::new(sim(nodes)).start())
}

/// The first idle model that offers UPDATE, unlocked.
async fn offered(app: &App) -> Numbered<AppModel> {
    until(app, |model| {
        let offer = model.device.update.offer.as_ref();
        model.stage == Stage::Idle && offer.is_some_and(|offer| offer.lock.is_none())
    })
    .await
}

/// An app over `nodes` nodes behind, idle and offering UPDATE.
async fn idle_behind(dir: &Path, base: &str, nodes: u8) -> App {
    let app = app(dir, base, behind);
    app.send(simulate(nodes)).expect("the app takes it");
    offered(&app).await;
    app
}

/// Why UPDATE is locked in `model`, if it is offered and locked.
fn locked(model: &AppModel) -> Option<&str> {
    let offer = model.device.update.offer.as_ref();
    offer.and_then(|offer| offer.lock.as_ref()).map(|lock| lock.text.as_str())
}

/// How the update ended, once it has.
async fn ended(app: &App) -> (Stage, UpdateOutcome) {
    let model =
        until(app, |model| model.stage != Stage::Updating && model.device.update.outcome.is_some())
            .await
            .value;
    (model.stage, model.device.update.outcome.expect("an outcome"))
}

/// A listener that takes one request and answers nothing until `release` is sent, so a download
/// waits on it. Returns the base URL and the sender.
fn stall() -> (String, mpsc::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let base = format!("http://{}", listener.local_addr().expect("its address"));
    let (release, released) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a request");
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf);
        let _ = released.recv();
        // The stream drops unanswered, so the download fails.
    });
    (base, release)
}

/// Send UPDATE to `app` and wait until its download is running.
async fn downloading(app: &App) {
    app.send(update()).expect("the app takes it");
    let model = until(app, |model| model.device.update.running.is_some()).await;
    assert_eq!(model.value.stage, Stage::Updating);
}

/// Send `intent` to `app`, and the first model with a notice said after it.
async fn refusal(app: &App, intent: Intent) -> AppModel {
    let id = |model: &AppModel| model.notice.as_ref().map_or(0, |notice| notice.id);
    let before = id(&app.model().value);
    app.send(intent).expect("the app takes it");
    until(app, |model| id(model) > before).await.value
}

/// Stop the update running on `app`, release the stalled listener and wait for the watch again.
async fn stop_download(app: &App, release: &mpsc::Sender<()>) -> Numbered<AppModel> {
    app.send(stop_update()).expect("the app takes it");
    ended(app).await;
    let _ = release.send(());
    offered(app).await
}

#[tokio::test(start_paused = true)]
async fn app_update_offers_each_behind_node_when_fleet_is_behind() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle_behind(dir.path(), NOWHERE, 3).await;

    let offer = app.model().value.device.update.offer.expect("an offer");
    let lines: Vec<String> = offer.lines.into_iter().map(|line| line.text).collect();
    let from = minor_behind(NODE_VERSION);
    assert_eq!(lines, [format!("3 nodes {from} -> {NODE_VERSION}")]);
    assert!(offer.warning.text.contains("restarts"), "{}", offer.warning.text);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_offers_nothing_when_fleet_is_current() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = app(dir.path(), NOWHERE, |nodes| SimConfig {
        fleet_version: NODE_VERSION,
        ..behind(nodes)
    });
    app.send(simulate(3)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    assert_eq!(model.value.device.update.offer, None);

    app.send(update()).expect("the app takes it");
    let model = until(&app, |model| {
        model.notice.as_ref().is_some_and(|n| n.line.text == words::NOTHING_TO_UPDATE)
    })
    .await;
    assert_eq!(model.value.stage, Stage::Idle);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_says_nodes_current_when_only_device_behind() {
    let dir = tempfile::tempdir().expect("temp dir");
    // A patch behind reads every message, and is behind all the same.
    let device = match BRIDGE_VERSION.patch.checked_sub(1) {
        Some(patch) => Version { patch, ..BRIDGE_VERSION },
        None => minor_behind(BRIDGE_VERSION),
    };
    let app = app(dir.path(), NOWHERE, move |nodes| SimConfig {
        fleet_version: NODE_VERSION,
        bridge_version: device,
        ..behind(nodes)
    });
    app.send(simulate(3)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    // UPDATE sends the nodes alone, so with none behind it offers nothing.
    assert_eq!(model.value.device.update.offer, None);

    app.send(update()).expect("the app takes it");
    let model = until(&app, |model| {
        model.notice.as_ref().is_some_and(|n| n.line.text == words::NODES_UP_TO_DATE)
    })
    .await;
    assert_eq!(model.value.stage, Stage::Idle);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_locks_offer_with_a_reason_when_build_names_no_release() {
    let dir = tempfile::tempdir().expect("temp dir");
    // The default build names no release.
    let app = App::start_with_simulator(deps(dir.path(), None), |nodes| {
        SimTransport::new(behind(nodes)).start()
    });
    app.send(simulate(3)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && locked(model) == Some(words::NO_RELEASE))
        .await;

    app.send(update()).expect("the app takes it");
    let model = until(&app, |model| {
        model.notice.as_ref().is_some_and(|n| n.line.text == words::NO_RELEASE)
    })
    .await;
    assert_eq!(model.value.stage, Stage::Idle, "nothing started");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_locks_offer_with_a_reason_when_a_capture_runs() {
    let dir = tempfile::tempdir().expect("temp dir");
    // One node behind, so the rest can scan.
    let app = app(dir.path(), NOWHERE, |nodes| SimConfig {
        fleet_version: NODE_VERSION,
        outdated_node: Some(0),
        ..behind(nodes)
    });
    app.send(simulate(3)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.can_start.is_none()).await;
    offered(&app).await;

    let start = ScanIntent::Start { bluetooth: false, utc_offset_s: 0 };
    app.send(Intent::Scan(start)).expect("the app takes it");
    let model = until(&app, |model| {
        let offer = model.device.update.offer.as_ref();
        matches!(model.stage, Stage::WaitingForFix | Stage::Scanning)
            && offer.and_then(|offer| offer.lock.as_ref()).is_some()
    })
    .await;
    let lock = model.value.device.update.offer.and_then(|offer| offer.lock).map(|lock| lock.text);
    assert_eq!(lock.as_deref(), Some(words::CAPTURE));

    app.send(update()).expect("the app takes it");
    let model = until(&app, |model| {
        model.notice.as_ref().is_some_and(|notice| notice.line.text == wording::SCAN_RUNNING)
    })
    .await;
    assert_ne!(model.value.stage, Stage::Updating);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_updates_every_behind_node_when_release_downloads() {
    let dir = tempfile::tempdir().expect("temp dir");
    // An earlier release's images, which the update prunes.
    let stale = dir.path().join("data").join("firmware").join("v0.0.1");
    std::fs::create_dir_all(&stale).expect("an earlier release's directory");
    std::fs::write(stale.join("SHA256SUMS"), b"").expect("an earlier release's sums");
    let (base, serving) = release::serve(release::whole(), 2);
    let app = idle_behind(dir.path(), &base, 3).await;

    app.send(update()).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Updating).await;
    let (stage, outcome) = ended(&app).await;

    assert_eq!(stage, Stage::Idle);
    assert_eq!(outcome.line.text, "3 nodes updated", "{outcome:?}");
    assert!(outcome.failed.is_empty(), "{outcome:?}");
    serving.join().expect("the release was served");
    assert!(!stale.exists(), "the earlier release was pruned");
    assert!(dir.path().join("data").join("firmware").join(TAG).is_dir());
    // A watch runs again, and reads every node current.
    let model = until(&app, |model| model.scan.nodes_ok == 3).await;
    assert_eq!(model.value.device.update.offer, None);
    assert!(model.value.device.update.outcome.is_some(), "the outcome stays until dismissed");

    app.send(Intent::Device(DeviceIntent::DismissUpdate)).expect("the app takes it");
    until(&app, |model| model.device.update.outcome.is_none()).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_reuses_cached_images_when_listener_is_down() {
    let dir = tempfile::tempdir().expect("temp dir");
    // Two requests: the first update's. The listener is gone after them.
    let (base, serving) = release::serve(release::whole(), 2);
    let app = idle_behind(dir.path(), &base, 3).await;
    app.send(update()).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Updating).await;
    let (_, outcome) = ended(&app).await;
    assert_eq!(outcome.line.text, "3 nodes updated", "{outcome:?}");
    serving.join().expect("the release was served");

    // A second device, behind as the first was.
    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::NoBridge).await;
    app.send(simulate(3)).expect("the app takes it");
    offered(&app).await;
    app.send(update()).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Updating).await;
    let (stage, outcome) = ended(&app).await;

    assert_eq!(stage, Stage::Idle);
    assert_eq!(outcome.line.text, "3 nodes updated", "{outcome:?}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_sends_nothing_when_download_fails() {
    let image = release::node_image();
    let digest = release::sum(&image);
    let cases = [
        (
            "mismatched sums",
            Some(release::files(Some(release::sums(OTHER_SUM)), Some(image.clone()))),
        ),
        ("missing image", Some(release::files(Some(release::sums(&digest)), None))),
        ("listener down", None),
    ];
    for (case, files) in cases {
        let dir = tempfile::tempdir().expect("temp dir");
        let (base, serving) = match files {
            Some(files) => {
                let (base, serving) = release::serve(files, 2);
                (base, Some(serving))
            }
            None => (NOWHERE.to_owned(), None),
        };
        let app = idle_behind(dir.path(), &base, 3).await;

        app.send(update()).expect("the app takes it");
        let (stage, outcome) = ended(&app).await;

        assert_eq!(stage, Stage::Idle, "{case}");
        assert!(
            outcome.line.text.starts_with("could not download the release: "),
            "{case}: {outcome:?}"
        );
        assert!(!outcome.line.text.contains(&base), "{case}: no URL on screen");
        // The watch never stopped, and every node is still behind.
        let model = offered(&app).await;
        let offer = model.value.device.update.offer.expect("an offer");
        assert_eq!(offer.lines.len(), 1, "{case}");
        if let Some(serving) = serving {
            serving.join().expect("the release was served");
        }
        app.shutdown().await;
    }
}

#[tokio::test(start_paused = true)]
async fn app_update_sends_nothing_when_stopped_during_download() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, release) = stall();
    let app = idle_behind(dir.path(), &base, 3).await;
    app.send(update()).expect("the app takes it");
    let model = until(&app, |model| model.device.update.running.is_some()).await;
    assert_eq!(model.value.stage, Stage::Updating);

    app.send(stop_update()).expect("the app takes it");
    let (stage, outcome) = ended(&app).await;
    // The download's answer comes after the stop, and is dropped.
    let _ = release.send(());

    assert_eq!(stage, Stage::Idle);
    assert_eq!(outcome.line.text, words::STOPPED_NOTHING_SENT);
    let model = offered(&app).await;
    assert!(model.value.device.update.running.is_none());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_refuses_disconnect_and_start_when_updating() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, release) = stall();
    let app = idle_behind(dir.path(), &base, 3).await;
    app.send(update()).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Updating).await;

    let said = |model: &AppModel| {
        model.notice.as_ref().map(|notice| (notice.id, notice.line.text.clone()))
    };
    let before = said(&app.model().value).map_or(0, |(id, _)| id);
    let start = ScanIntent::Start { bluetooth: false, utc_offset_s: 0 };
    for intent in [Intent::Device(DeviceIntent::Disconnect), Intent::Scan(start)] {
        app.send(intent).expect("the app takes it");
    }
    let model = until(&app, |model| said(model).is_some_and(|(id, _)| id >= before + 2)).await;
    assert_eq!(model.value.stage, Stage::Updating);
    assert_eq!(said(&model.value).map(|(_, text)| text).as_deref(), Some(words::STOP_IT_FIRST));
    let lock = model.value.scan.can_start.map(|line| line.text);
    assert_eq!(lock.as_deref(), Some("an update is running"));

    app.send(stop_update()).expect("the app takes it");
    ended(&app).await;
    let _ = release.send(());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_cancels_every_session_when_stopped_during_nodes_step() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, serving) = release::serve(release::whole(), 2);
    let app = idle_behind(dir.path(), &base, 3).await;
    app.send(update()).expect("the app takes it");
    // The nodes step runs. Progress coalesces on the paused clock, so a node's first line read
    // may be any phase.
    until(&app, |model| {
        let running = model.device.update.running.as_ref();
        running.is_some_and(|running| !running.nodes.is_empty())
    })
    .await;

    app.send(stop_update()).expect("the app takes it");
    let (stage, outcome) = ended(&app).await;

    assert_eq!(stage, Stage::Idle);
    assert_eq!(outcome.line.text, "update stopped: each node keeps a firmware that runs");
    assert!(!outcome.failed.is_empty(), "{outcome:?}");
    for line in &outcome.failed {
        assert!(line.text.ends_with("  stopped"), "{outcome:?}");
    }
    serving.join().expect("the release was served");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_fails_that_node_alone_when_one_never_confirms() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, serving) = release::serve(release::whole(), 2);
    let app =
        app(dir.path(), &base, |nodes| SimConfig { rejecting_node: Some(1), ..behind(nodes) });
    app.send(simulate(3)).expect("the app takes it");
    offered(&app).await;

    app.send(update()).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Updating).await;
    let (stage, outcome) = ended(&app).await;

    assert_eq!(stage, Stage::Idle);
    assert_eq!(outcome.line.text, "1 of 3 nodes failed to update", "{outcome:?}");
    let failed: Vec<&str> = outcome.failed.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(
        failed[0].ends_with(&format!("failed: rolled back to {}", minor_behind(NODE_VERSION))),
        "{failed:?}"
    );
    serving.join().expect("the release was served");
    app.shutdown().await;
}

/// A fleet of `nodes` behind whose link ends at the first image the update caches.
fn ending(nodes: u8) -> LinkHandle {
    let mut sim = SimTransport::new(behind(nodes)).start().expect("starting the simulator");
    let (handle, mut plumbing) = link_pair();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                event = sim.recv() => {
                    let Some(event) = event else { break };
                    if plumbing.events.send(event).await.is_err() {
                        break;
                    }
                }
                command = plumbing.commands.recv() => {
                    let Some(command) = command else { break };
                    plumbing.commands.done(1);
                    // The transport ends: the plumbing drops.
                    if matches!(command, HostToBridge::CacheImage { .. }) {
                        break;
                    }
                    let _ = sim.send_bulk(command);
                }
            }
        }
    });
    handle
}

#[tokio::test(start_paused = true)]
async fn app_update_closes_link_when_transport_ends_during_nodes_step() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, serving) = release::serve(release::whole(), 2);
    let deps = Deps {
        build: release::build(),
        releases: Releases { base: base.clone() },
        ..deps(dir.path(), None)
    };
    let app = App::start_with_simulator(deps, |nodes| Ok(ending(nodes)));
    app.send(simulate(3)).expect("the app takes it");
    offered(&app).await;

    app.send(update()).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Updating).await;
    let (stage, outcome) = ended(&app).await;

    assert_eq!(stage, Stage::NoBridge);
    assert!(!outcome.line.text.is_empty());
    serving.join().expect("the release was served");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_refuses_apply_when_download_runs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, release) = stall();
    let app = idle_behind(dir.path(), &base, 3).await;
    let idle = until(&app, |model| !value(model, Row::Pool).is_empty()).await.value;
    let before = value(&idle, Row::Pool);
    app.send(settings(SettingsIntent::Step { row: Row::Pool, delta: 1 }))
        .expect("the app takes it");
    let staged = until(&app, |model| model.settings.dirty).await.value;
    assert_ne!(value(&staged, Row::Pool), before);
    downloading(&app).await;

    // The watch still holds the link, and would send it.
    let refused = refusal(&app, settings(SettingsIntent::Apply)).await;
    assert_eq!(notice(&refused), words::STOP_IT_FIRST);
    assert!(refused.settings.dirty, "it stays staged");

    stop_download(&app, &release).await;
    // Past any hold, the device's pool shows once what is staged is discarded.
    tokio::time::sleep(HOLD_PAST).await;
    app.send(settings(SettingsIntent::Discard)).expect("the app takes it");
    let discarded = until(&app, |model| !model.settings.dirty).await.value;
    assert_eq!(value(&discarded, Row::Pool), before, "the device kept its pool");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_refuses_sd_format_when_download_runs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, release) = stall();
    let app = idle_behind(dir.path(), &base, 3).await;
    until(&app, |model| model.settings.can_format_sd).await;
    // A confirm asked for while idle, answered during the download.
    app.send(settings(SettingsIntent::FormatSd)).expect("the app takes it");
    let asked = until(&app, |model| model.settings.sd_format.is_some()).await.value;
    let confirm = asked.settings.sd_format.expect("a confirm");
    downloading(&app).await;
    assert!(!app.model().value.settings.can_format_sd);

    // Asked again, nothing replaces the confirm shown, so its ticket still answers it.
    app.send(settings(SettingsIntent::FormatSd)).expect("the app takes it");
    let yes = SettingsIntent::ConfirmFormatSd { ticket: confirm.ticket };
    let refused = refusal(&app, settings(yes)).await;
    assert_eq!(notice(&refused), words::STOP_IT_FIRST);
    assert_eq!(refused.settings.sd_format, None);

    stop_download(&app, &release).await;
    // Past the simulated card's format, it is as it was: nothing was sent.
    tokio::time::sleep(HOLD_PAST).await;
    let model = until(&app, |model| model.settings.sd.is_some()).await.value;
    let sd = model.settings.sd.map(|sd| sd.text).unwrap_or_default();
    assert!(sd.ends_with("not FAT32"), "{sd}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_update_refuses_excluded_edit_when_download_runs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, release) = stall();
    let app = idle_behind(dir.path(), &base, 3).await;
    downloading(&app).await;

    let add = SettingsIntent::AddExcluded("HomeNet".to_owned());
    let refused = refusal(&app, settings(add)).await;
    assert_eq!(notice(&refused), words::STOP_IT_FIRST);
    assert!(refused.settings.excluded.is_empty(), "{:?}", refused.settings.excluded);

    let model = stop_download(&app, &release).await;
    assert!(model.value.settings.excluded.is_empty(), "the engine holds none");
    app.shutdown().await;
}

/// A fleet of `nodes` behind whose link hands each write for the device's receiver to `writes`.
fn recording(nodes: u8, writes: channel::UnboundedSender<Vec<u8>>) -> LinkHandle {
    let mut sim = SimTransport::new(behind(nodes)).start().expect("starting the simulator");
    let (handle, mut plumbing) = link_pair();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                event = sim.recv() => {
                    let Some(event) = event else { break };
                    if plumbing.events.send(event).await.is_err() {
                        break;
                    }
                }
                command = plumbing.commands.recv() => {
                    let Some(command) = command else { break };
                    plumbing.commands.done(1);
                    if let HostToBridge::GpsWrite { bytes } = &command {
                        let _ = writes.send(bytes.to_vec());
                    }
                    let _ = sim.send_bulk(command);
                }
            }
        }
    });
    handle
}

/// Whether `bytes` sets the receiver's rate with its sky's sentences on, at any rate.
fn sky_on(bytes: &[u8]) -> bool {
    (1..=10).any(|hz| valset_rate(hz, true) == bytes)
}

#[tokio::test(start_paused = true)]
async fn app_update_keeps_sky_when_download_is_stopped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, release) = stall();
    let (writes, mut written) = channel::unbounded_channel();
    let deps =
        Deps { build: release::build(), releases: Releases { base }, ..deps(dir.path(), None) };
    let app = App::start_with_simulator(deps, move |nodes| Ok(recording(nodes, writes.clone())));
    app.send(simulate(3)).expect("the app takes it");
    offered(&app).await;
    downloading(&app).await;

    app.send(Intent::Device(DeviceIntent::ShowSky(true))).expect("the app takes it");
    stop_download(&app, &release).await;

    // The watch that runs on asks for the sky at its next status poll.
    while written.try_recv().is_ok() {}
    let asked = tokio::time::timeout(WAIT, async {
        while let Some(bytes) = written.recv().await {
            if sky_on(&bytes) {
                return true;
            }
        }
        false
    })
    .await;
    assert_eq!(asked, Ok(true), "the watch asks for the sky");
    app.shutdown().await;
}
