//! A capture with no device, from the phone's own radios, driven through the app's intents on a
//! paused clock: what each stage shows, what its file says, and what is refused while it runs.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use wartui_app::disk::testing::FakeDisk;
use wartui_app::settings::form::Row;
use wartui_app::settings::{ApiKeys, Settings};
use wartui_bridge::pipe::{Connected, Radio, RadioError, RadioTraits, Recalled, Sighting};
use wartui_core::feed::{FixFeed, LocationFix, Pushed};
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::record::HostLink;
use wartui_core::runtime::now;
use wartui_core::source::SourceState;
use wartui_core::space::{RESERVE, WARN};
use wartui_core::store::{capture_link, open_readonly};
use wartui_mobile::{
    App, AppModel, BluetoothResult, CellResult, Deps, DeviceIntent, Group, Intent, LinkOver,
    PhoneBluetooth, PhoneCell, PhoneWifi, ScanIntent, SettingsIntent, Stage, TextLine, Tone, Wants,
    WifiResult, wording,
};
use wartui_proto::bus::Security;

use crate::common::{
    Kept, Quiet, Recalling, WAIT, captures, deps, deps_kept, fleet, on, sightings_in, until,
};

/// The phone's radios, as an app holds them.
#[derive(Clone)]
struct Phone {
    wifi: PhoneWifi,
    bluetooth: PhoneBluetooth,
    cell: PhoneCell,
}

impl Phone {
    fn new() -> Self {
        Self {
            wifi: PhoneWifi::new("Pixel 9", "2.4 5 6 GHz"),
            bluetooth: PhoneBluetooth::new("Pixel 9", "Bluetooth LE"),
            cell: PhoneCell::new("Pixel 9", "LTE, NR"),
        }
    }

    /// `deps` with every radio.
    fn given_to(&self, deps: Deps) -> Deps {
        Deps {
            wifi: Some(self.wifi.clone()),
            bluetooth: Some(self.bluetooth.clone()),
            cell: Some(self.cell.clone()),
            ..deps
        }
    }
}

/// An app with no device over `deps` and every radio of a phone's, its Wi-Fi switched on.
fn wifi_on(deps: Deps) -> (App, Phone) {
    let phone = Phone::new();
    let app = App::start_with_simulator(phone.given_to(deps), |nodes| Ok(fleet(nodes)));
    send(&app, Intent::Settings(SettingsIntent::SetPhoneWifi(true)));
    (app, phone)
}

fn send(app: &App, intent: Intent) {
    app.send(intent).expect("the app takes it");
}

/// A Start, named an `hour` east, so a second capture's name differs from the first's within one
/// second.
fn start(bluetooth: bool, hour: i32) -> Intent {
    Intent::Scan(ScanIntent::Start { bluetooth, utc_offset_s: hour * 3600 })
}

fn heard() -> WifiResult {
    WifiResult {
        bssid: "02:00:5E:10:44:C0".to_owned(),
        ssid: b"lab".to_vec(),
        security: Security::Wpa3Psk,
        freq_mhz: 6135,
        rssi: -64,
        heard_at_ms: now().unix_ms,
        rcoi: None,
    }
}

/// Waits until the phone's Wi-Fi scans, then reports it running and hears one access point.
async fn hear_wifi(wifi: &PhoneWifi) {
    assert!(timeout(WAIT, wifi.next_scanning(false)).await.expect("in time"));
    wifi.report(SourceState::Running);
    assert_eq!(wifi.push([heard()], now().unix_ms).taken, 1);
}

/// The phone's location, near 0° N 0° E, fixed twice a second until it is dropped.
struct Located(JoinHandle<()>);

impl Located {
    fn feeding(feed: &FixFeed) -> Self {
        let feed = feed.clone();
        Self(tokio::spawn(async move {
            loop {
                let at_ms = now().unix_ms;
                let fix = LocationFix {
                    lat: 0.0012,
                    lon: 0.0034,
                    alt_msl: None,
                    accuracy_m: Some(4.0),
                    at_ms,
                    mock: false,
                };
                assert_eq!(feed.push(fix, at_ms), Pushed::Taken);
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }))
    }
}

impl Drop for Located {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Asserts `model`, of a capture with no device, names no device, no node and no fault.
fn shows_no_device(model: &AppModel) {
    let stage = model.stage;
    assert_eq!((model.link.kind, model.link.up), (None, false), "{stage:?}");
    assert_eq!(model.link.line, TextLine::new("no device", Tone::Hint), "{stage:?}");
    let line = TextLine::new(wording::PHONE_ONLY, Tone::Hint);
    assert_eq!(model.scan.no_device, Some(line), "{stage:?}");
    assert_eq!(model.scan.nodes_line, None, "{stage:?}");
    assert_eq!(model.scan.faults, [], "{stage:?}");
    assert_eq!(model.device.bridge, None, "{stage:?}");
    assert_eq!(model.device.disconnect_confirm, None, "{stage:?}");
    assert_eq!(model.settings.bridge_title, None, "{stage:?}");
    for card in &model.settings.rows {
        assert_eq!(card.lock.is_some(), card.group == Group::Bridge, "{stage:?} {:?}", card.row);
    }
}

/// Whether the capture at `db` is marked as test data, and the fleets, nodes and placed rows it
/// holds.
fn held_in(db: &Path) -> (bool, i64, i64, i64) {
    let conn = open_readonly(db).expect("opening the capture");
    let one = |sql: &str| conn.query_row(sql, [], |row| row.get::<_, i64>(0)).expect(sql);
    (
        one("SELECT simulated FROM capture") != 0,
        one("SELECT COUNT(*) FROM source WHERE kind = 'fleet'"),
        one("SELECT COUNT(*) FROM node"),
        one("SELECT COUNT(*) FROM observation WHERE lat IS NOT NULL"),
    )
}

#[tokio::test(start_paused = true)]
async fn app_records_the_phones_radios_when_started_with_no_device() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let (app, phone) = wifi_on(deps(dir.path(), Some(feed.clone())));
    let before = until(&app, |model| model.scan.no_device.is_some()).await.value;
    let ready = TextLine::new("no device connected: this phone's radios only", Tone::Hint);
    assert_eq!(before.scan.no_device, Some(ready));
    assert_eq!((before.stage, before.scan.start_lock.wifi), (Stage::NoBridge, None));

    send(&app, start(false, 0));
    let waiting =
        until(&app, |model| model.stage == Stage::WaitingForFix && model.scan.fix_wait.is_some())
            .await
            .value;
    shows_no_device(&waiting);
    assert_eq!(waiting.wants, Wants { location: true, keep_alive: true });

    // The scan starts by itself once the phone has held a fix.
    let _located = Located::feeding(&feed);
    let scanning = until(&app, |model| model.stage == Stage::Scanning).await.value;
    shows_no_device(&scanning);
    assert_eq!(scanning.scan.headline, TextLine::new("scan wifi", Tone::Ok));
    hear_wifi(&phone.wifi).await;
    let model = until(&app, |model| model.scan.wifi_sightings == 1).await.value;
    shows_no_device(&model);
    assert_eq!(model.scan.sources, [TextLine::new("phone Wi-Fi 1", Tone::Ok)]);
    assert_eq!(model.scan.position.text, "pos (phone) ±4 m");

    send(&app, Intent::Scan(ScanIntent::Stop));
    let done = until(&app, |model| model.stage == Stage::Summary).await.value;
    assert_eq!(done.notice, None, "nothing failed");
    let summary = done.scan.summary.expect("the summary is shown");
    assert_eq!((summary.wifi_sightings, summary.dropped, summary.reason), (1, 0, None));
    assert_eq!(done.scan.headline.text, "no device");
    assert_eq!((done.scan.nodes_line, done.scan.faults), (None, vec![]));
    assert!(!done.wants.keep_alive);

    let db = dir.path().join("captures").join(&summary.file);
    assert_eq!(
        capture_link(&open_readonly(&db).expect("opening")).ok().flatten(),
        Some(HostLink::None)
    );
    assert_eq!(held_in(&db), (false, 0, 0, 1), "real, with no fleet or node, and its row placed");

    // The next starts from the summary, and its own summary is dismissed to no device.
    send(&app, start(false, 1));
    until(&app, |model| model.stage == Stage::Scanning).await;
    send(&app, Intent::Scan(ScanIntent::Stop));
    until(&app, |model| model.stage == Stage::Summary).await;
    send(&app, Intent::Scan(ScanIntent::DismissSummary));
    let dismissed = until(&app, |model| model.stage == Stage::NoBridge).await.value;
    assert_eq!(dismissed.scan.summary, None);
    assert_eq!(captures(&dir.path().join("captures")).len(), 2);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_scans_bluetooth_and_cells_when_phone_has_both_and_no_device() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = Phone::new();
    let app = App::start(phone.given_to(deps(dir.path(), None)));
    send(&app, Intent::Settings(SettingsIntent::SetPhoneCell(true)));
    send(&app, Intent::Settings(SettingsIntent::SetPhoneBluetooth(true)));

    send(&app, start(true, 0));
    assert!(timeout(WAIT, phone.bluetooth.next_scanning(false)).await.expect("in time"));
    assert!(timeout(WAIT, phone.cell.next_scanning(false)).await.expect("in time"));
    phone.bluetooth.report(SourceState::Running);
    phone.cell.report(SourceState::Running);
    let at = now().unix_ms;
    let tag = BluetoothResult {
        address: "02:00:5E:10:44:C1".to_owned(),
        name: b"tag".to_vec(),
        mfgr_id: Some(0x004C),
        rssi: -70,
        heard_at_ms: at,
    };
    assert_eq!(phone.bluetooth.push([tag], at).taken, 1);
    let none: [CellResult; 0] = [];
    assert_eq!(phone.cell.push(none, at).taken, 0);

    let model = until(&app, |model| model.scan.bluetooth_sightings == 1).await.value;
    assert_eq!(model.scan.headline.text, "scan cell + bt");
    assert!(model.scan.scans_bluetooth);
    shows_no_device(&model);
    app.shutdown().await;
}

/// A phone's Bluetooth with one device in range: each scan hears it once.
#[derive(Debug, Default)]
struct HearsOne(Recalling);

impl Radio for HearsOne {
    fn traits(&self) -> RadioTraits {
        Quiet.traits()
    }

    fn recall<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        Box::pin(async { Ok(None) })
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        self.0.scans.fetch_add(1, Ordering::Relaxed);
        let one =
            Sighting { peer: "peer-c4".to_owned(), octets: [0x96, 0xC4], name: None, live: true };
        let heard = futures_util::stream::iter([one]);
        Box::pin(async { Ok(heard.chain(futures_util::stream::pending()).boxed()) })
    }

    fn stop_scan(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn connect<'a>(
        &'a self,
        peer: &'a str,
        may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>> {
        self.0.connect(peer, may_pair)
    }

    fn abandon<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

#[tokio::test(start_paused = true)]
async fn app_ends_survey_and_connects_nothing_when_started_with_no_device() {
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Arc::new(HearsOne::default());
    let given = Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) };
    let (app, _phone) = wifi_on(given);
    // With none remembered, it surveys to connect the only one it hears.
    send(&app, Intent::Device(DeviceIntent::Connect { bridge: None }));
    until(&app, |model| model.device.connect.searching).await;

    send(&app, start(false, 0));
    let model = until(&app, |model| model.stage == Stage::Scanning).await.value;
    assert!(!model.device.connect.searching, "the survey ended");
    // Past the survey's length, and any connect it would have made.
    tokio::time::sleep(Duration::from_secs(30)).await;
    let model = app.model().value;
    assert_eq!((model.stage, model.link.kind), (Stage::Scanning, None));
    assert_eq!(radio.0.scans.load(Ordering::Relaxed), 1);
    assert_eq!(radio.0.connects.load(Ordering::Relaxed), 0);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_refuses_a_device_and_keeps_scanning_when_capture_has_none() {
    let dir = tempfile::tempdir().expect("temp dir");
    let radio = Arc::new(HearsOne::default());
    let given = Deps { radio: Some(radio.clone()), ..deps(dir.path(), None) };
    let (app, phone) = wifi_on(given);
    send(&app, start(false, 0));
    hear_wifi(&phone.wifi).await;
    until(&app, |model| model.scan.wifi_sightings == 1).await;

    let needs = wording::CONNECT_FIRST;
    let refused = [
        (DeviceIntent::Connect { bridge: None }, wording::STOP_SCAN_FIRST),
        (DeviceIntent::Connect { bridge: Some("96:C4".to_owned()) }, wording::STOP_SCAN_FIRST),
        (DeviceIntent::ConnectUsb, wording::STOP_SCAN_FIRST),
        (DeviceIntent::Simulate { nodes: 3 }, wording::STOP_SCAN_FIRST),
        (DeviceIntent::FindBridges, wording::STOP_SCAN_FIRST),
        (DeviceIntent::OpenPairing, needs),
        (DeviceIntent::PowerCycle { slot: 0 }, needs),
        (DeviceIntent::ForgetPairings, needs),
        (DeviceIntent::Update, wording::SCAN_RUNNING),
    ];
    for (intent, why) in refused {
        let before = app.model().value.notice.map_or(0, |notice| notice.id);
        send(&app, Intent::Device(intent.clone()));
        let said = |model: &AppModel| model.notice.as_ref().is_some_and(|said| said.id > before);
        let model = until(&app, said).await.value;
        assert_eq!(model.notice.expect("a notice").line.text, why, "{intent:?}");
        assert_eq!(model.stage, Stage::Scanning, "{intent:?}");
    }
    send(&app, Intent::Device(DeviceIntent::Disconnect));
    tokio::time::sleep(Duration::from_secs(5)).await;
    let model = app.model().value;
    assert_eq!(model.stage, Stage::Scanning, "nothing to disconnect");
    shows_no_device(&model);
    assert_eq!(radio.0.scans.load(Ordering::Relaxed), 0);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_refuses_start_with_no_file_when_phone_has_no_source_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = Phone::new();
    let app = App::start(phone.given_to(deps(dir.path(), None)));

    let either = "turn on phone Wi-Fi or phone cell in Settings, or connect a device";
    send(&app, start(false, 0));
    let model = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(model.notice.expect("a notice").line, TextLine::new(either, Tone::Warning));
    assert_eq!((model.stage, model.scan.no_device), (Stage::NoBridge, None));
    assert_eq!(model.wants, Wants::default(), "no capture could start, so nothing is wanted");

    // Wi-Fi alone starts a Wi-Fi scan, and not one with Bluetooth.
    send(&app, Intent::Settings(SettingsIntent::SetPhoneWifi(true)));
    let model = until(&app, |model| model.scan.start_lock.wifi.is_none()).await.value;
    assert_eq!(model.wants, Wants { location: true, keep_alive: false });
    send(&app, start(true, 0));
    let lock = model.scan.start_lock.wifi_bluetooth.expect("a lock");
    assert_eq!(lock.text, "turn on phone Bluetooth in Settings, or connect a device");
    until(&app, |model| model.notice.as_ref().is_some_and(|notice| notice.line == lock)).await;
    assert_eq!(app.model().value.stage, Stage::NoBridge);
    assert!(captures(&dir.path().join("captures")).is_empty());

    send(&app, Intent::Settings(SettingsIntent::SetPhoneWifi(false)));
    until(&app, |model| model.wants == Wants::default()).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_refuses_start_and_says_to_cancel_when_a_device_is_being_connected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let given = Deps { radio: Some(Arc::new(Recalling::default())), ..deps(dir.path(), None) };
    let (app, _phone) = wifi_on(given);
    let connect = DeviceIntent::Connect { bridge: Some("96:C4".to_owned()) };
    send(&app, Intent::Device(connect));
    until(&app, |model| model.stage == Stage::Connecting).await;

    send(&app, start(false, 0));
    let model = until(&app, |model| model.notice.is_some()).await.value;
    let why = TextLine::new(wording::CANCEL_CONNECT_FIRST, Tone::Warning);
    assert_eq!(model.notice.expect("a notice").line, why);
    assert_eq!(model.stage, Stage::Connecting);

    // CANCEL is a Disconnect, and then the phone's radios can start.
    send(&app, Intent::Device(DeviceIntent::Disconnect));
    send(&app, start(false, 0));
    until(&app, |model| model.stage == Stage::Scanning).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_marks_no_test_data_when_a_simulated_device_came_first() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, phone) = wifi_on(deps(dir.path(), None));
    let simulate = Intent::Device(DeviceIntent::Simulate { nodes: 3 });
    send(&app, simulate.clone());
    until(&app, |model| model.stage == Stage::Idle).await;
    send(&app, Intent::Device(DeviceIntent::Disconnect));
    until(&app, |model| model.stage == Stage::NoBridge).await;

    send(&app, start(false, 0));
    hear_wifi(&phone.wifi).await;
    until(&app, |model| model.scan.wifi_sightings == 1).await;
    send(&app, Intent::Scan(ScanIntent::Stop));
    let done = until(&app, |model| model.stage == Stage::Summary).await.value;
    let file = done.scan.summary.expect("the summary is shown").file;
    assert!(!held_in(&dir.path().join("captures").join(file)).0, "the phone's radios are real");

    // A device connects from the summary as it does with none.
    send(&app, simulate);
    let idle = until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    assert_eq!(idle.value.link.kind, Some(LinkOver::Simulated));
    assert_eq!((idle.value.scan.no_device, idle.value.scan.summary), (None, None));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_reaches_summary_with_no_device_when_capture_with_none_stops_itself() {
    let dir = tempfile::tempdir().expect("temp dir");
    let disk = FakeDisk::with(WARN);
    let (app, phone) = wifi_on(Deps { space: on(&disk), ..deps(dir.path(), None) });
    send(&app, start(false, 0));
    hear_wifi(&phone.wifi).await;
    until(&app, |model| model.scan.wifi_sightings == 1).await;

    disk.set(RESERVE - 1);
    let done = until(&app, |model| model.stage == Stage::Summary).await.value;
    let reason = done.scan.summary.expect("the summary is shown").reason.expect("a reason");
    assert_eq!(reason.text, "stopped: storage nearly full, 255 MB free");
    assert_eq!(done.link.kind, None);

    // The next is refused for the same, back at no device with no file of its own.
    send(&app, start(false, 1));
    let model = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(model.stage, Stage::NoBridge);
    let line = model.notice.expect("a notice").line;
    assert_eq!(line.text, "not enough space: 255 MB free, a capture needs 256 MB to start");
    assert_eq!(captures(&dir.path().join("captures")).len(), 1);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_commits_capture_with_no_device_when_shut_down() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, phone) = wifi_on(deps(dir.path(), None));
    send(&app, start(false, 0));
    hear_wifi(&phone.wifi).await;
    until(&app, |model| model.scan.wifi_sightings == 1).await;

    app.shutdown().await;

    let last = app.model().value;
    assert_eq!((last.stage, last.wants), (Stage::NoBridge, Wants::default()));
    let names = captures(&dir.path().join("captures"));
    let [name] = names.as_slice() else { panic!("one capture: {names:?}") };
    assert_eq!(sightings_in(&dir.path().join("captures").join(name)), Some(1));
}

#[tokio::test(start_paused = true)]
async fn app_saves_settings_when_capture_with_no_device_runs_or_has_stopped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (file, keychain) = (Kept::holding(""), Kept::holding(""));
    let kept = deps_kept(dir.path(), &file, &keychain);
    let settings: Settings = kept.settings.clone();
    let (app, _phone) = wifi_on(kept);
    let add = |ssid: &str| Intent::Settings(SettingsIntent::AddExcluded(ssid.to_owned()));
    let excluded = |model: &AppModel, n: usize| model.settings.excluded.len() == n;

    send(&app, start(false, 0));
    until(&app, |model| model.stage == Stage::Scanning).await;
    send(&app, add("home"));
    until(&app, |model| excluded(model, 1)).await;
    // A device row steps nothing, so there is nothing to apply.
    send(&app, Intent::Settings(SettingsIntent::Step { row: Row::Pool, delta: 1 }));
    send(&app, Intent::Settings(SettingsIntent::Apply));
    let model = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(model.notice.expect("a notice").line.text, "settings applied; saved");
    assert!(!model.settings.dirty);

    send(&app, Intent::Scan(ScanIntent::Stop));
    until(&app, |model| model.stage == Stage::Summary).await;
    send(&app, add("office"));
    until(&app, |model| excluded(model, 2)).await;
    assert_eq!(settings.saved().excluded_ssids, ["home", "office"]);
    assert_eq!(settings.saved().api_keys, ApiKeys::default());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_offers_no_phone_radio_when_given_no_phone_feed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(deps(dir.path(), None));
    // Every switch on, and no scanner behind any of them.
    for switch in [
        SettingsIntent::SetPhoneWifi(true),
        SettingsIntent::SetPhoneBluetooth(true),
        SettingsIntent::SetPhoneCell(true),
    ] {
        send(&app, Intent::Settings(switch));
    }
    // The switches change no model, so the refused Start is what shows they were taken.
    send(&app, start(true, 0));

    let model = until(&app, |model| model.notice.is_some()).await.value;
    let why = TextLine::new(wording::CONNECT_FIRST, Tone::Warning);
    assert_eq!(model.notice.expect("a notice").line, why);
    assert_eq!(model.stage, Stage::NoBridge);
    assert_eq!(model.scan.start_lock.wifi, Some(why.clone()));
    assert_eq!(model.scan.start_lock.wifi_bluetooth, Some(why));
    assert_eq!(model.scan.no_device, None);
    assert_eq!(model.scan.sources, []);
    assert!(!model.wants.location, "no capture could start, so nothing wants the location");
    app.shutdown().await;
}
