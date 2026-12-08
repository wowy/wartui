//! `App`, the app core behind the binding: driven by intents over the simulator and over a
//! loopback radio to a `WireSim`, its models read as a phone reads them.

use std::path::Path;
use std::sync::Arc;

use tokio::time::timeout;
use wartui_app::session::HostBuild;
use wartui_core::feed::{LocationFix, Pushed};
use wartui_core::store::open_readonly;
use wartui_ffi::{App, AppConfig, LocationFeed, Radio, Rejected, Settings};
use wartui_mobile::{DeviceIntent, Intent, LinkOver, ScanIntent, Stage, Tone};

use crate::common::{Loopback, WAIT, until_model};

/// An app with its files in `dir`, over `radio` and `location`.
fn app(dir: &Path, radio: Option<Arc<Radio>>, location: Option<Arc<LocationFeed>>) -> Arc<App> {
    let config = AppConfig {
        captures_dir: dir.join("captures").to_str().expect("a UTF-8 path").to_owned(),
        temp_dir: dir.join("temp").to_str().expect("a UTF-8 path").to_owned(),
        build: HostBuild::default(),
    };
    App::start(config, radio, Settings::unsaved(), location, None).expect("the app starts")
}

fn simulate(nodes: u8) -> Intent {
    Intent::Device(DeviceIntent::Simulate { nodes })
}

fn start(bluetooth: bool) -> Intent {
    Intent::Scan(ScanIntent::Start { bluetooth, utc_offset_s: 0 })
}

/// An app over the simulator's three nodes, idle with every node ready.
async fn idle(dir: &Path, location: Option<Arc<LocationFeed>>) -> Arc<App> {
    let app = app(dir, None, location);
    app.send(simulate(3)).expect("the app takes it");
    until_model(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    app
}

#[tokio::test]
async fn app_streams_models_when_link_is_simulated() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = app(dir.path(), None, None);
    let first = app.model();
    assert_eq!((first.seq, first.value.stage), (1, Stage::NoBridge));

    app.send(simulate(3)).expect("the app takes it");
    let (mut stages, mut seq) = (vec![first.value.stage], first.seq);
    let following = async {
        loop {
            let model = app.next_model(seq).await.expect("the app is running");
            assert!(model.seq > seq, "{} after {seq}", model.seq);
            seq = model.seq;
            if stages.last() != Some(&model.value.stage) {
                stages.push(model.value.stage);
            }
            if model.value.stage == Stage::Idle && model.value.scan.nodes_ok == 3 {
                return model.value;
            }
        }
    };
    let idle = timeout(WAIT, following).await.expect("idle in time");

    // The core keeps only the newest model, so a reader that wakes late may skip `Connecting`.
    let order = [Stage::NoBridge, Stage::Connecting, Stage::Idle];
    assert_eq!((stages.first(), stages.last()), (Some(&Stage::NoBridge), Some(&Stage::Idle)));
    let mut rest = order.iter();
    assert!(
        stages.iter().all(|stage| rest.any(|next| next == stage)),
        "{stages:?} runs in the order of {order:?}"
    );
    assert_eq!(idle.link.kind, Some(LinkOver::Simulated));
    assert!(idle.link.up, "{:?}", idle.link);
    app.shutdown().await;
}

#[tokio::test]
async fn app_scans_and_stops_when_driven_by_intents() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), None).await;

    app.send(start(true)).expect("the app takes it");
    until_model(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0)
        .await;
    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    let model = until_model(&app, |model| model.stage == Stage::Summary).await.value;

    let summary = model.scan.summary.expect("the summary is shown");
    assert!(dir.path().join("captures").join(&summary.file).is_file(), "{summary:?}");
    assert!(summary.written > 0, "{summary:?}");
    app.shutdown().await;
}

#[tokio::test]
async fn app_lists_a_capture_when_a_simulated_scan_has_stopped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), None).await;

    app.send(start(false)).expect("the app takes it");
    until_model(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0)
        .await;
    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    let summary = until_model(&app, |model| model.stage == Stage::Summary).await.value;
    let file = summary.scan.summary.expect("the summary is shown").file;
    let model = until_model(&app, |model| {
        model.captures.rows.len() == 1 && !model.captures.rows[0].running
    })
    .await
    .value;

    let card = &model.captures.rows[0];
    assert_eq!(card.capture, file);
    assert!(card.test_data, "{card:?}");
    assert_eq!(card.can.upload.as_ref().map(|line| line.text.as_str()), Some("test data"));
    app.shutdown().await;
}

#[tokio::test]
async fn app_places_rows_by_platform_when_a_fix_is_pushed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = LocationFeed::new();
    let app = idle(dir.path(), Some(Arc::clone(&feed))).await;

    // The default settings wait for a fix, and the phone's feed is the source that can give one.
    app.send(start(false)).expect("the app takes it");
    until_model(&app, |model| model.stage == Stage::WaitingForFix).await;
    // Synthetic, mid-ocean, taken now.
    let fix = LocationFix {
        lat: 10.0,
        lon: -40.0,
        alt_msl: None,
        accuracy_m: Some(5.0),
        at_ms: wartui_core::runtime::now().unix_ms,
        mock: false,
    };
    assert_eq!(feed.push(fix), Pushed::Taken);
    let placed = until_model(&app, |model| {
        model.stage == Stage::Scanning
            && model.scan.position.text == "pos phone, 5 m"
            && model.scan.wifi_sightings > 0
    })
    .await;
    assert_eq!(placed.value.scan.position.tone, Tone::Ok);
    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    let model = until_model(&app, |model| model.stage == Stage::Summary).await.value;
    app.shutdown().await;

    let file = model.scan.summary.expect("the summary is shown").file;
    let conn = open_readonly(&dir.path().join("captures").join(file)).expect("reopening");
    let sources: Vec<String> = conn
        .prepare("SELECT DISTINCT pos_source FROM observation")
        .and_then(|mut q| q.query_map([], |r| r.get(0)).and_then(Iterator::collect))
        .expect("reading back the sources");
    // The fix ages out after five seconds, so later rows may hold none.
    assert!(sources.iter().any(|source| source == "platform"), "{sources:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_reaches_a_wire_sim_when_radio_loops_back() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = app(dir.path(), Some(Loopback::radio()), None);

    // No bridge named and none remembered: the only one nearby.
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    let model =
        until_model(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;

    assert_eq!(model.value.link.kind, Some(LinkOver::Bluetooth));
    assert!(model.value.link.up, "{:?}", model.value.link);
    app.shutdown().await;
}

#[tokio::test]
async fn app_ends_models_when_shut_down() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), None).await;
    app.send(start(false)).expect("the app takes it");
    until_model(&app, |model| model.stage == Stage::Scanning).await;

    timeout(WAIT, app.shutdown()).await.expect("shut down in time");

    let last = app.model();
    assert_eq!(last.value.stage, Stage::NoBridge, "the last model is the shut-down one");
    assert!(!last.value.wants.keep_alive);
    assert_eq!(timeout(WAIT, app.next_model(last.seq)).await.expect("at once"), None);
}

#[tokio::test]
async fn app_refuses_intent_when_shut_down() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = app(dir.path(), None, None);

    app.shutdown().await;

    assert!(matches!(app.send(simulate(3)), Err(Rejected::ShutDown)));
}
