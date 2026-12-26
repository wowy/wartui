//! `App`, the app core behind the binding: driven by intents over the simulator and over a
//! loopback radio to a `WireSim`, its update run from a release on a local listener, and its map's
//! territories fetched and kept for offline use from a local listener, its streets kept for offline
//! use as the phone's download reports, its models read as a phone reads them.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::timeout;
use wartui_app::session::HostBuild;
use wartui_app::settings::form::Row;
use wartui_app::update::image::NodeImage;
use wartui_app::update::release::{NODE_APP_ASSET, SUMS};
use wartui_app::update::testing::fixture;
use wartui_app::upload::testing::serve_once;
use wartui_bridge::pipe::Ports as _;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_core::feed::{LocationFix, Pushed};
use wartui_core::store::open_readonly;
use wartui_core::trail::{TrailPoint, TrailSegment};
use wartui_ffi::{
    App, AppConfig, LocationFeed, Radio, Rejected, ReleaseServer, Settings, UploadEndpoints,
    UsbError, UsbPorts,
};
use wartui_mobile::{
    AppModel, DeviceIntent, Group, Intent, KeepRadius, LinkOver, MapCamera, MapIntent, MapPoint,
    RefreshAge, RowCard, ScanIntent, Stage, StreetsEnd, StreetsHeld, TerritoryPrefs,
    TerritoryState, Tone, TrailDelta, TrailState,
};
use wartui_proto::bus::{Board, NODE_VERSION};

use crate::common::{Loopback, Memory, PEER, WAIT, config, serve, until_model};

/// The longest an update over the simulator takes before the test fails rather than hangs.
const UPDATE_WAIT: Duration = Duration::from_secs(120);

/// An app with its files in `dir`, over `radio` and `location`, its settings saved nowhere.
fn app(dir: &Path, radio: Option<Arc<Radio>>, location: Option<Arc<LocationFeed>>) -> Arc<App> {
    started(dir, radio, Settings::unsaved(), location)
}

/// An app with its files in `dir`, over `radio`, with `settings`.
fn app_with(dir: &Path, radio: Option<Arc<Radio>>, settings: Arc<Settings>) -> Arc<App> {
    started(dir, radio, settings, None)
}

fn started(
    dir: &Path,
    radio: Option<Arc<Radio>>,
    settings: Arc<Settings>,
    location: Option<Arc<LocationFeed>>,
) -> Arc<App> {
    App::start(config(dir), radio, settings, location, None, None, None, None, None)
        .expect("the app starts")
}

/// An upload site and a release no test reaches.
const NOWHERE: &str = "http://127.0.0.1:9";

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
    assert!(summary.unique_wifi > 0 && summary.wifi_sightings > 0, "{summary:?}");
    let bands = summary.unique_wifi_by_band;
    assert!(bands.ghz2_4 + bands.ghz5 > 0, "{summary:?}");
    assert!(summary.bluetooth.is_some(), "the capture was started with Bluetooth");
    assert!(summary.sources.is_empty(), "only the nodes scanned: {summary:?}");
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
            && model.scan.position.text == "pos (phone) ±5 m"
            && model.scan.notice_position == "pos ±5 m"
            && model.scan.wifi_sightings > 0
    })
    .await;
    assert_eq!(placed.value.scan.position.tone, Tone::Ok);
    assert!(!placed.value.scan.scans_bluetooth, "the capture started without Bluetooth");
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

// Two workers, as the library's runtime has: the core runs on this one (`start_with_simulator`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_streams_trail_when_fixes_are_pushed_along_a_line() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = LocationFeed::new();
    // A fleet on the move: each network takes a new address after a few hearings, so Wi-Fi
    // sightings keep coming past the first sweep, as on a drive.
    let base = NOWHERE.to_owned();
    let app =
        App::start_with_simulator(config(dir.path()), Some(Arc::clone(&feed)), base, |nodes| {
            let sim = SimConfig {
                node_count: nodes,
                sightings_per_address: Some(2),
                ..Default::default()
            };
            SimTransport::new(sim).start()
        })
        .expect("the app starts");
    app.send(simulate(3)).expect("the app takes it");
    until_model(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    app.send(Intent::Map(MapIntent::Visible(true))).expect("the app takes it");
    app.send(start(false)).expect("the app takes it");
    let started =
        until_model(&app, |model| matches!(model.stage, Stage::WaitingForFix | Stage::Scanning))
            .await;
    if started.value.stage == Stage::WaitingForFix {
        app.send(Intent::Scan(ScanIntent::StartWithoutFix)).expect("the app takes it");
    }
    until_model(&app, |model| model.map.state == TrailState::Live).await;

    // North from near 0° N 0° E, 150 m a step: each step past the first closes a segment.
    let mut held = Trail::default();
    for step in 0..3 {
        let point = TrailPoint { lat: 0.001 + f64::from(step) * 150.0 / 111_195.0, lon: 0.001 };
        let closed = usize::try_from(step).expect("a count");
        let deadline = std::time::Instant::now() + WAIT;
        while !(held.reaches(point) && held.closed.len() >= closed) {
            assert!(
                std::time::Instant::now() < deadline,
                "the trail never reached {point:?}: {:?} {:?}",
                held.closed,
                held.open
            );
            let at_ms = wartui_core::runtime::now().unix_ms;
            let fix = LocationFix {
                lat: point.lat,
                lon: point.lon,
                alt_msl: None,
                accuracy_m: Some(3.0),
                at_ms,
                mock: false,
            };
            assert_eq!(feed.push(fix), Pushed::Taken);
            let next = app.next_trail(held.epoch, held.seq(), held.rev);
            if let Ok(delta) = timeout(Duration::from_millis(200), next).await {
                held.apply(delta.expect("the app is running"));
            }
        }
    }
    let model = app.model().value;
    app.shutdown().await;

    assert_eq!(held.epoch, model.map.epoch);
    let seqs: Vec<u32> = held.closed.iter().map(|segment| segment.seq).collect();
    assert_eq!(seqs, (1..=u32::try_from(seqs.len()).expect("a count")).collect::<Vec<_>>());
    assert!(seqs.len() >= 2, "{seqs:?}");
    assert!(held.closed.iter().all(|segment| segment.points.len() >= 2), "{:?}", held.closed);
    assert_eq!(model.map.title.map(|title| title.text).as_deref(), Some("running"));
}

/// A trail as a phone holds it, from the deltas `next_trail` gives.
#[derive(Default)]
struct Trail {
    epoch: u32,
    rev: u64,
    closed: Vec<TrailSegment>,
    open: Option<TrailSegment>,
}

impl Trail {
    fn apply(&mut self, delta: TrailDelta) {
        if delta.reset {
            self.closed.clear();
        }
        self.closed.extend(delta.closed);
        (self.epoch, self.rev, self.open) = (delta.epoch, delta.rev, delta.open);
    }

    fn seq(&self) -> u32 {
        self.closed.last().map_or(0, |segment| segment.seq)
    }

    fn reaches(&self, point: TrailPoint) -> bool {
        self.closed.iter().chain(&self.open).any(|segment| segment.points.contains(&point))
    }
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
async fn app_shows_node_cards_when_simulated_bridge_is_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), None).await;
    let model =
        until_model(&app, |model| model.device.nodes.len() == 3 && model.device.bridge.is_some())
            .await
            .value;

    let device = model.device;
    assert_eq!(device.slots, 14);
    let labels: Vec<&str> = device.nodes.iter().map(|node| node.label.as_str()).collect();
    assert_eq!(labels, ["N1", "N2", "N3"]);
    assert!(device.nodes.iter().all(|node| node.power_cycle_lock.is_none()), "{:?}", device.nodes);
    let bridge = device.bridge.expect("a device card");
    assert!(bridge.name.text.starts_with("device "), "{:?}", bridge.name);
    assert_eq!(bridge.link.text, "simulated");
    assert_eq!(device.disconnect_confirm, None);
    app.shutdown().await;
}

#[tokio::test]
async fn app_shows_settings_rows_when_simulated_bridge_is_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), None).await;
    let open = |card: &RowCard| card.lock.is_none() && !card.value.text.is_empty();
    let model = until_model(&app, |model| {
        model.settings.rows.iter().any(|card| card.row == Row::Pool && open(card))
    })
    .await
    .value;

    let settings = model.settings;
    let rows: Vec<(Row, Group)> = settings.rows.iter().map(|card| (card.row, card.group)).collect();
    assert_eq!(rows[..2], [(Row::WaitForFix, Group::Phone), (Row::RememberBridge, Group::Phone)]);
    assert!(rows[2..].iter().all(|&(_, group)| group == Group::Bridge), "{rows:?}");
    for row in [Row::Pool, Row::Planner, Row::Fan, Row::WardriveEsp] {
        let card = settings.rows.iter().find(|card| card.row == row).expect("shown");
        assert!(open(card), "{card:?}");
    }
    let title = settings.bridge_title.expect("a title");
    assert!(title.text.starts_with("device "), "{title:?}");
    assert!(!settings.dirty);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_connects_to_remembered_bridge_when_started_with_one_saved() {
    let dir = tempfile::tempdir().expect("temp dir");
    let saved = format!(
        "[device]\nmac = \"02:00:00:00:BB:01\"\nbluetooth-address = \"{PEER}\"\nlink = \"usb\"\n"
    );
    let settings = Settings::open(Memory::holding(&saved), None).expect("the settings load");
    let app = app_with(dir.path(), Some(Loopback::radio()), settings);

    // No intent is sent: the app connects to the device it has reached over Bluetooth before,
    // though the last link was USB.
    let model =
        until_model(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;

    assert_eq!(model.value.link.kind, Some(LinkOver::Bluetooth));
    let bridge = model.value.device.bridge.expect("a device card");
    assert_eq!(bridge.name.text, "device BB:01");
    assert_eq!(model.value.device.connect.problem, None);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_starts_no_bluetooth_connect_when_device_was_reached_only_over_usb() {
    let dir = tempfile::tempdir().expect("temp dir");
    let saved = "[device]\nmac = \"02:00:00:00:BB:01\"\nlink = \"usb\"\n";
    let settings = Settings::open(Memory::holding(saved), None).expect("the settings load");
    let (radio, driver) = Loopback::steered();
    let app = app_with(dir.path(), Some(radio), settings);

    tokio::time::sleep(Duration::from_secs(1)).await;

    let model = app.model().value;
    assert_eq!(model.stage, Stage::NoBridge);
    assert_eq!(model.link.kind, None);
    assert_eq!(driver.scans(), 0, "no scan started");
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_fills_the_picker_when_several_bridges_advertise() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, driver) = Loopback::several(&[[0x02, 0xAA]]);
    let app = app(dir.path(), Some(radio), None);

    // No device named and none remembered: the survey hears two.
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    let model =
        until_model(&app, |model| model.device.connect.searched && !model.device.connect.searching)
            .await
            .value;

    assert_eq!(model.stage, Stage::NoBridge);
    let mut keys: Vec<String> =
        model.device.connect.nearby.iter().map(|bridge| bridge.key.clone()).collect();
    keys.sort();
    assert_eq!(keys, ["02:AA".to_owned(), driver.tail()]);
    assert_eq!(model.device.connect.problem, None);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_holds_a_scan_when_it_would_be_the_fifth_in_thirty_seconds() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (radio, driver) = Loopback::steered();
    let app = app(dir.path(), Some(radio), None);
    let connect = || Intent::Device(DeviceIntent::Connect { bridge: Some(driver.tail()) });

    for started in 1..=4 {
        app.send(connect()).expect("the app takes it");
        timeout(WAIT, async {
            while driver.scans() < started {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("a scan in time");
        app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
        until_model(&app, |model| model.stage == Stage::NoBridge).await;
    }

    app.send(connect()).expect("the app takes it");
    let held = until_model(&app, |model| model.device.connect.retry_in_s.is_some()).await.value;
    assert!(held.device.connect.retry_in_s.is_some_and(|secs| secs <= 30), "{held:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(driver.scans(), 4, "the fifth start is held");
    app.shutdown().await;
}

#[tokio::test]
async fn app_fetches_territories_when_camera_rests_over_a_view() {
    let dir = tempfile::tempdir().expect("temp dir");
    // No held cell, on the site's grid, from a local listener.
    let answer = r#"{"ok":true,"grid_lat":0.02,"grid_lng":0.02,
        "grid_through":"2026-01-01 00:00:00","gangs":{},"cells":[]}"#;
    let (base, server) = serve_once("200 OK", answer);
    let saved = "[api-keys]\nwdgwars = \"AAAAAAAAAA\"\n";
    let settings = Settings::open(Memory::holding(saved), None).expect("the settings load");
    let nowhere = "http://127.0.0.1:9".to_owned();
    let endpoints = UploadEndpoints { wdgwars: base, wigle: nowhere.clone() };
    let app = App::start_with_endpoints(
        config(dir.path()),
        None,
        settings,
        None,
        None,
        endpoints,
        nowhere,
    )
    .expect("the app starts");

    let prefs = TerritoryPrefs { shown: true, refresh: RefreshAge::ThreeHours };
    let camera = MapCamera { south: 0.2, west: 0.2, north: 0.4, east: 0.4, zoom: 10.0 };
    for intent in
        [MapIntent::Visible(true), MapIntent::Territories(prefs), MapIntent::Camera(camera)]
    {
        app.send(Intent::Map(intent)).expect("the app takes it");
    }
    let model = until_model(&app, |model| model.map.territory.revision == 1).await.value;
    let request = tokio::task::spawn_blocking(move || server.join().expect("the listener"))
        .await
        .expect("the join");

    assert_eq!(model.map.territory.state, TerritoryState::Ready);
    let request = String::from_utf8_lossy(&request);
    assert!(request.contains("bbox=0,0,1,1"), "{request}");
    assert!(dir.path().join("data").join("territories.db").is_file());
    app.shutdown().await;
}

/// An app whose map's overlay is on over the tile at 0° N 0° E, once a local listener's answer
/// holding one synthetic cell of 3 APs at 0.5° N 0.5° E has committed.
async fn with_one_cell(dir: &Path) -> Arc<App> {
    let answer = r##"{"ok":true,"grid_lat":0.02,"grid_lng":0.02,
        "grid_through":"2026-01-01 00:00:00",
        "gangs":{"7":{"name":"Synthetic Gang","color":"#123456","logo":null}},
        "cells":[{"lat":0.5,"lng":0.5,"gang_id":7,"count":3}]}"##;
    let (base, server) = serve_once("200 OK", answer);
    let saved = "[api-keys]\nwdgwars = \"AAAAAAAAAA\"\n";
    let settings = Settings::open(Memory::holding(saved), None).expect("the settings load");
    let endpoints = UploadEndpoints { wdgwars: base, wigle: NOWHERE.to_owned() };
    let app = App::start_with_endpoints(
        config(dir),
        None,
        settings,
        None,
        None,
        endpoints,
        NOWHERE.into(),
    )
    .expect("the app starts");
    let prefs = TerritoryPrefs { shown: true, refresh: RefreshAge::ThreeHours };
    let camera = MapCamera { south: 0.2, west: 0.2, north: 0.8, east: 0.8, zoom: 10.0 };
    for intent in
        [MapIntent::Visible(true), MapIntent::Territories(prefs), MapIntent::Camera(camera)]
    {
        app.send(Intent::Map(intent)).expect("the app takes it");
    }
    until_model(&app, |model| model.map.territory.revision == 1).await;
    tokio::task::spawn_blocking(move || server.join().expect("the listener"))
        .await
        .expect("the join");
    app
}

#[tokio::test]
async fn app_returns_territory_tile_when_overlay_is_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = with_one_cell(dir.path()).await;
    let territory = app.model().value.map.territory;
    assert_eq!((territory.draw_zoom, territory.tile_max_zoom), (6.0, 14));

    // The zoom 7 tile north-east of 0° N 0° E, on a thread that holds no tokio context, as a map's
    // own. `wartui-mobile`'s tests decode the tiles.
    let asked = Arc::clone(&app);
    let tile = std::thread::spawn(move || asked.territory_tile(7, 64, 63)).join().expect("a read");

    let tile = tile.expect("the read succeeds");
    for text in ["cells", "color", "#123456", "grid"] {
        assert!(tile.windows(text.len()).any(|bytes| bytes == text.as_bytes()), "{text}");
    }
    assert_eq!(app.territory_tile(5, 16, 15), Some(Vec::new()), "a zoom below the first");
    app.shutdown().await;
}

#[tokio::test]
async fn app_selects_territory_cell_when_tapped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = with_one_cell(dir.path()).await;

    let tap = MapIntent::Tap(MapPoint { lat: 0.505, lon: 0.505 });
    app.send(Intent::Map(tap)).expect("the app takes it");
    let model = until_model(&app, |model| model.map.territory.selected.is_some()).await.value;

    let cell = model.map.territory.selected.expect("a cell");
    assert_eq!((cell.gang.as_str(), cell.count_line.as_str()), ("Synthetic Gang", "3 APs"));
    assert_eq!((cell.south, cell.west, cell.north, cell.east), (0.5, 0.5, 0.52, 0.52));
    app.shutdown().await;
}

#[tokio::test]
async fn app_keeps_territories_around_position_when_asked() {
    let dir = tempfile::tempdir().expect("temp dir");
    // One synthetic cell of 3 APs, in open ocean, from a local listener.
    let answer = r##"{"ok":true,"grid_lat":0.02,"grid_lng":0.02,
        "grid_through":"2026-01-01 00:00:00",
        "gangs":{"7":{"name":"Synthetic Gang","color":"#123456","logo":null}},
        "cells":[{"lat":0.5,"lng":-30.5,"gang_id":7,"count":3}]}"##;
    let (base, server) = serve_once("200 OK", answer);
    let saved = "[api-keys]\nwdgwars = \"AAAAAAAAAA\"\n";
    let settings = Settings::open(Memory::holding(saved), None).expect("the settings load");
    let feed = LocationFeed::new();
    let endpoints = UploadEndpoints { wdgwars: base, wigle: NOWHERE.to_owned() };
    let app = App::start_with_endpoints(
        config(dir.path()),
        None,
        settings,
        Some(Arc::clone(&feed)),
        None,
        endpoints,
        NOWHERE.into(),
    )
    .expect("the app starts");
    let stored = until_model(&app, |model| model.map.territory.stored.is_some()).await.value;
    let radii: Vec<String> =
        stored.map.territory.keep_radii.iter().map(|choice| choice.label.clone()).collect();
    assert_eq!(radii, ["80 km", "160 km", "400 km"]);

    let prefs = TerritoryPrefs { shown: true, refresh: RefreshAge::ThreeHours };
    app.send(Intent::Map(MapIntent::Territories(prefs))).expect("the app takes it");
    // Synthetic, mid-ocean, taken now.
    let fix = LocationFix {
        lat: 0.5,
        lon: -30.5,
        alt_msl: None,
        accuracy_m: Some(5.0),
        at_ms: wartui_core::runtime::now().unix_ms,
        mock: false,
    };
    assert_eq!(feed.push(fix), Pushed::Taken);
    app.send(Intent::Map(MapIntent::KeepOffline(KeepRadius::Small))).expect("the app takes it");
    let model = until_model(&app, |model| model.map.territory.keep_told.is_some()).await.value;
    let request = tokio::task::spawn_blocking(move || server.join().expect("the listener"))
        .await
        .expect("the join");

    let territory = model.map.territory;
    let told = territory.keep_told.expect("how it ended");
    assert_eq!((told.text.as_str(), told.tone), ("refreshed 1 cell within 80 km", Tone::Ok));
    let stored = territory.stored.expect("what is stored");
    assert_eq!(stored.text, "1 cell stored, the oldest under a minute old");
    assert_eq!((territory.revision, territory.keep_progress), (1, None));
    let request = String::from_utf8_lossy(&request);
    assert!(request.contains("bbox=-32,-1,-29,2"), "{request}");
    app.shutdown().await;
}

#[tokio::test]
async fn app_orders_streets_and_takes_reports_when_phone_keeps_them() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = LocationFeed::new();
    let app = app(dir.path(), None, Some(Arc::clone(&feed)));
    let map = |intent: MapIntent| app.send(Intent::Map(intent)).expect("the app takes it");
    map(MapIntent::StreetsKeepShown(true));
    until_model(&app, |model| model.wants.location).await;
    map(MapIntent::Streets(true));
    // Synthetic, taken now.
    let fix = LocationFix {
        lat: 37.0,
        lon: 0.0,
        alt_msl: None,
        accuracy_m: Some(5.0),
        at_ms: wartui_core::runtime::now().unix_ms,
        mock: false,
    };
    assert_eq!(feed.push(fix), Pushed::Taken);

    map(MapIntent::KeepStreets(KeepRadius::Small));
    let ordered = until_model(&app, |model| model.map.streets.order.is_some()).await.value;
    let order = ordered.map.streets.order.expect("an order");
    assert_eq!((order.id, order.top_zoom, order.tiles), (1, 13, 2_475));
    assert_eq!((order.max_bytes, order.parallel), (50_000_000, 4));
    assert_eq!((order.lat, order.lon, order.meters, order.replaces), (37.0, 0.0, 80_000.0, None));
    map(MapIntent::StreetsProgress { id: order.id, tiles: 1_200, bytes: 18_300_000 });
    let reported = until_model(&app, |model| {
        model.map.streets.progress.as_ref().is_some_and(|progress| progress.on == 1_200)
    })
    .await
    .value;
    let progress = reported.map.streets.progress.expect("running");
    assert_eq!(progress.line, "1,200 of 2,475 tiles, 18.3 MB");
    map(MapIntent::StreetsEnded { id: order.id, end: StreetsEnd::Kept });
    let kept = until_model(&app, |model| model.map.streets.told.is_some()).await.value;
    let told = kept.map.streets.told.expect("how it ended");
    assert_eq!(
        (told.text.as_str(), told.tone),
        ("saved 2,475 street tiles to zoom 13 within 80 km", Tone::Ok)
    );
    // The phone reports the region the order made, by its own id.
    let held = StreetsHeld {
        id: 41,
        tiles: 2_475,
        of: 2_475,
        top_zoom: 13,
        bytes: 31_200_000,
        lat: order.lat,
        lon: order.lon,
        meters: order.meters,
        kept_unix: order.kept_unix,
    };
    map(MapIntent::StreetsHeld(vec![held]));
    let holding = until_model(&app, |model| model.map.streets.total.is_some()).await.value;
    let streets = holding.map.streets;
    let total = streets.total.expect("what is held");
    assert_eq!(total.text, "1 of 5 offline areas saved, 31.2 MB");
    let [area] = &streets.areas[..] else { panic!("one area: {:?}", streets.areas) };
    assert_eq!(area.id, 41);
    assert_eq!(
        area.line.text,
        "saved under an hour ago, 80 km, 2,475 tiles to zoom 13, 31.2 MB, here"
    );
    let next = streets.next.expect("a position");
    assert_eq!(next.text, "saving here replaces the area saved under an hour ago");

    // A keep here replaces that region.
    map(MapIntent::KeepStreets(KeepRadius::Large));
    let again = until_model(&app, |model| model.map.streets.order.is_some()).await.value;
    let order = again.map.streets.order.expect("an order");
    assert_eq!((order.id, order.top_zoom, order.replaces), (2, 10, Some(41)));
    map(MapIntent::CancelKeepStreets);
    let canceled = until_model(&app, |model| model.map.streets.order.is_none()).await.value;
    let told = canceled.map.streets.told.expect("how it ended");
    assert_eq!(told.text, "the street download was canceled");
    map(MapIntent::Streets(false));
    until_model(&app, |model| model.map.streets.told.is_none()).await;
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

#[tokio::test]
async fn usb_ports_list_nothing_when_none_is_attached() {
    let usb = UsbPorts::new();
    assert_eq!(usb.list().expect("listing the ports").len(), 0);
    // A phone that hears the cable go before it attached anything.
    usb.detach();

    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(
        config(dir.path()),
        None,
        Settings::unsaved(),
        None,
        None,
        Some(usb),
        None,
        None,
        None,
    )
    .expect("the app starts");
    app.send(Intent::Device(DeviceIntent::ConnectUsb)).expect("the app takes it");
    let model = until_model(&app, |model| model.notice.is_some()).await.value;
    let notice = model.notice.expect("a notice").line.text;
    assert_eq!(notice, "no device is on the phone's USB port");
    assert_eq!(model.stage, Stage::NoBridge);
    app.shutdown().await;
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[tokio::test]
async fn usb_ports_refuse_descriptor_when_it_is_not_usb() {
    use std::io::{Read as _, Seek as _, Write as _};
    use std::os::fd::AsRawFd as _;

    let usb = UsbPorts::new();
    let mut file = tempfile::tempfile().expect("a temp file");
    file.write_all(b"still open").expect("writing the file");

    let refused = usb.attach(file.as_raw_fd()).await;
    assert!(matches!(refused, Err(UsbError::NotUsb)), "{refused:?}");
    // The library never took it, so it reads as before.
    let mut text = String::new();
    file.rewind().expect("the file is still open");
    file.read_to_string(&mut text).expect("the file is still open");
    assert_eq!(text, "still open");

    for (fd, what) in [(-1, "a negative number"), (2, "standard error")] {
        let refused = usb.attach(fd).await;
        assert!(matches!(refused, Err(UsbError::NotUsb)), "{what}: {refused:?}");
    }
    // Far past any descriptor this process opens.
    let refused = usb.attach(i32::MAX).await;
    assert!(matches!(refused, Err(UsbError::NotFound)), "{refused:?}");
    assert_eq!(usb.list().expect("listing the ports").len(), 0);
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
#[tokio::test]
async fn usb_ports_report_unsupported_when_platform_has_no_usb_link() {
    let usb = UsbPorts::new();
    let refused = usb.attach(3).await;
    assert!(matches!(refused, Err(UsbError::Unsupported)), "{refused:?}");
    assert_eq!(usb.list().expect("listing the ports").len(), 0);
}

/// The release the tests' builds name.
const TAG: &str = "v9.9.9";

/// An app's files in `dir`, its build naming [`TAG`].
fn tagged(dir: &Path) -> AppConfig {
    AppConfig {
        build: HostBuild { release_tag: Some(TAG.to_owned()), ..HostBuild::default() },
        ..config(dir)
    }
}

/// Upload sites no test reaches.
fn nowhere() -> UploadEndpoints {
    UploadEndpoints { wdgwars: NOWHERE.to_owned(), wigle: NOWHERE.to_owned() }
}

/// The model once UPDATE has run and ended, within [`UPDATE_WAIT`].
async fn updated(app: &App) -> AppModel {
    timeout(UPDATE_WAIT, async {
        let mut model = app.model();
        let mut ran = false;
        loop {
            ran |= model.value.device.update.running.is_some();
            if ran
                && model.value.stage == Stage::Idle
                && model.value.device.update.outcome.is_some()
            {
                return model.value;
            }
            model = app.next_model(model.seq).await.expect("the app is running");
        }
    })
    .await
    .expect("the update ends in time")
}

#[tokio::test(start_paused = true)]
async fn app_updates_behind_nodes_when_release_is_served_locally() {
    // Paused, so the seconds the update listens for the nodes pass at once.
    let dir = tempfile::tempdir().expect("temp dir");
    let release = ReleaseServer::start(TAG.to_owned());
    let app = App::start_with_fleet_behind(
        tagged(dir.path()),
        None,
        Settings::unsaved(),
        nowhere(),
        release.base(),
    )
    .expect("the app starts");
    app.send(simulate(3)).expect("the app takes it");
    let offered = until_model(&app, |model| {
        model.stage == Stage::Idle && model.device.update.offer.is_some()
    })
    .await;
    let offer = offered.value.device.update.offer.expect("an offer");
    assert_eq!(offer.lock, None);
    assert_eq!(offer.lines.len(), 1, "{offer:?}");

    app.send(Intent::Device(DeviceIntent::Update)).expect("the app takes it");
    let ended = updated(&app).await;

    let outcome = ended.device.update.outcome.expect("an outcome");
    assert_eq!(outcome.line.text, "3 nodes updated", "{outcome:?}");
    assert_eq!(outcome.line.tone, Tone::Ok);
    app.send(Intent::Device(DeviceIntent::DismissUpdate)).expect("the app takes it");
    until_model(&app, |model| model.device.update.outcome.is_none()).await;
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_updates_behind_nodes_when_link_is_bluetooth_to_the_only_device_heard() {
    let dir = tempfile::tempdir().expect("temp dir");
    let image = fixture(Board::Esp32c5, &NODE_VERSION.to_string(), 0x1000);
    let digest = NodeImage::parse(image.clone()).expect("a node image").sha256();
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let sums = format!("{digest}  {NODE_APP_ASSET}\n").into_bytes();
    let files = vec![(format!("/{TAG}/{SUMS}"), sums), (format!("/{TAG}/{NODE_APP_ASSET}"), image)];
    let (base, serving) = serve(files, 2);
    let app = App::start_with_endpoints(
        tagged(dir.path()),
        Some(Loopback::behind()),
        Settings::unsaved(),
        None,
        None,
        nowhere(),
        base,
    )
    .expect("the app starts");

    // No device named and none remembered: the link goes to the only one advertising, so the
    // update opens it again named by the address the device announced before it sends anything.
    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    let offered = until_model(&app, |model| {
        model.stage == Stage::Idle && model.device.update.offer.is_some()
    })
    .await;
    assert_eq!(offered.value.link.kind, Some(LinkOver::Bluetooth));
    app.send(Intent::Device(DeviceIntent::Update)).expect("the app takes it");
    let ended = updated(&app).await;

    let outcome = ended.device.update.outcome.expect("an outcome");
    assert_eq!(outcome.line.text, "3 nodes updated", "{outcome:?}");
    assert_eq!(outcome.line.tone, Tone::Ok);
    assert_eq!(ended.link.kind, Some(LinkOver::Bluetooth));
    serving.join().expect("the release was served");
    app.shutdown().await;
}

#[tokio::test]
async fn app_answers_power_cycle_when_slot_is_named() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), None).await;
    let model = until_model(&app, |model| !model.device.nodes.is_empty()).await.value;
    let node = &model.device.nodes[0];

    app.send(Intent::Device(DeviceIntent::PowerCycle { slot: node.slot }))
        .expect("the app takes it");
    let answered = until_model(&app, |model| {
        model.notice.as_ref().is_some_and(|notice| notice.line.text.contains("power-cycled"))
    })
    .await
    .value;

    let line = answered.notice.expect("a notice").line;
    assert_eq!(line.text, format!("{} power-cycled", node.label));
    assert_eq!(line.tone, Tone::Ok);
    app.shutdown().await;
}

#[tokio::test]
async fn app_scans_without_a_fix_when_asked() {
    let dir = tempfile::tempdir().expect("temp dir");
    // Never pushed: indoors, or location denied. The default settings wait for a fix.
    let feed = LocationFeed::new();
    let app = idle(dir.path(), Some(feed)).await;
    app.send(start(false)).expect("the app takes it");
    until_model(&app, |model| model.stage == Stage::WaitingForFix).await;

    app.send(Intent::Scan(ScanIntent::StartWithoutFix)).expect("the app takes it");
    let model = until_model(&app, |model| model.stage == Stage::Scanning).await.value;

    assert_eq!(model.scan.fix_wait, None);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_remembers_bridge_in_store_when_connected_over_bluetooth() {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Arc::new(Memory::default());
    // An empty store holds the defaults, which remember the device connected to.
    let settings = Settings::open(store.clone(), None).expect("an empty store opens");
    let (radio, driver) = Loopback::steered();
    let app = app_with(dir.path(), Some(radio), settings);

    app.send(Intent::Device(DeviceIntent::Connect { bridge: None })).expect("the app takes it");
    until_model(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    // Saved behind the announcement.
    let peer = format!("bluetooth-address = \"{PEER}\"");
    let saved = timeout(WAIT, async {
        loop {
            if let Some(text) = store.text().filter(|text| text.contains(&peer)) {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("saved in time");

    assert!(saved.contains(&format!("{}\"", driver.tail())), "{saved}");
    app.shutdown().await;
}
