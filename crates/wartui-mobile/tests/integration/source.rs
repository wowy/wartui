//! The phone's Wi-Fi, Bluetooth and cell towers as a capture's sources, driven through the app's
//! intents over the simulated fleet on a paused clock.

use std::path::Path;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use wartui_app::disk::testing::FakeDisk;
use wartui_app::settings::form::Row;
use wartui_core::cell::CellTech;
use wartui_core::runtime::now;
use wartui_core::source::{REPORT_EVERY, SourceState};
use wartui_mobile::{
    App, AppModel, BluetoothResult, CellResult, CellTotals, Deps, DeviceIntent, Intent,
    PhoneBluetooth, PhoneCell, PhoneWifi, ScanIntent, SettingsIntent, SourceTotal, Stage, TextLine,
    Tone, WifiResult,
};
use wartui_proto::bus::Security;

use crate::common::{WAIT, deps, fleet, on, until};

/// An app over a simulated fleet of three, idle with every node ready, and the phone's Wi-Fi.
async fn idle(dir: &Path) -> (App, PhoneWifi) {
    let (app, wifi, _bluetooth) = idle_with_both(dir).await;
    (app, wifi)
}

/// [`idle`], with the phone's Bluetooth instead.
async fn idle_with_bluetooth(dir: &Path) -> (App, PhoneBluetooth) {
    let (app, _wifi, bluetooth) = idle_with_both(dir).await;
    (app, bluetooth)
}

/// [`idle`], with both of the phone's scanners.
async fn idle_with_both(dir: &Path) -> (App, PhoneWifi, PhoneBluetooth) {
    let wifi = PhoneWifi::new("Pixel 9", "2.4 5 6 GHz");
    let bluetooth = PhoneBluetooth::new("Pixel 9", "Bluetooth LE");
    let deps =
        Deps { wifi: Some(wifi.clone()), bluetooth: Some(bluetooth.clone()), ..deps(dir, None) };
    (idle_app(deps).await, wifi, bluetooth)
}

/// [`idle`], with the phone's cellular radio instead.
async fn idle_with_cell(dir: &Path) -> (App, PhoneCell) {
    let cell = PhoneCell::new("Pixel 9", "GSM, WCDMA, LTE, NR");
    let deps = Deps { cell: Some(cell.clone()), ..deps(dir, None) };
    (idle_app(deps).await, cell)
}

/// An app given `deps` over a simulated fleet of three, idle with every node ready.
async fn idle_app(deps: Deps) -> App {
    let app = App::start_with_simulator(deps, |nodes| Ok(fleet(nodes)));
    app.send(Intent::Device(DeviceIntent::Simulate { nodes: 3 })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    app
}

fn switch(on: bool) -> Intent {
    Intent::Settings(SettingsIntent::SetPhoneWifi(on))
}

fn start() -> Intent {
    Intent::Scan(ScanIntent::Start { bluetooth: false, utc_offset_s: 0 })
}

/// A 6 GHz access point at a locally administered BSSID, heard at `heard_at_ms`.
fn heard(heard_at_ms: i64) -> WifiResult {
    WifiResult {
        bssid: "02:00:5E:10:44:C0".to_owned(),
        ssid: b"lab".to_vec(),
        security: Security::Wpa3Psk,
        freq_mhz: 6135,
        rssi: -64,
        heard_at_ms,
        rcoi: None,
    }
}

/// Waits until the phone's Wi-Fi reads `scanning`.
async fn until_scanning(wifi: &PhoneWifi, scanning: bool) {
    let now = timeout(WAIT, wifi.next_scanning(!scanning)).await.expect("in time");
    assert_eq!(now, scanning);
}

#[tokio::test(start_paused = true)]
async fn app_starts_capture_without_phone_wifi_when_setting_is_default() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, wifi) = idle(dir.path()).await;

    app.send(start()).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0).await;
    tokio::time::sleep(Duration::from_secs(5)).await;

    assert!(app.model().value.scan.sources.is_empty(), "the fleet alone");
    assert!(!wifi.scanning());
    assert_eq!(wifi.push([heard(now().unix_ms)], now().unix_ms).taken, 0, "no feed installed");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_starts_phone_wifi_when_capture_starts_with_setting_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, wifi) = idle(dir.path()).await;

    app.send(switch(true)).expect("the app takes it");
    app.send(start()).expect("the app takes it");
    until_scanning(&wifi, true).await;
    wifi.report(SourceState::Running);
    let at = now().unix_ms;
    assert_eq!(wifi.push([heard(at)], at).taken, 1);

    let model = until(&app, |model| {
        model.scan.sources.iter().any(|line| line.text == "phone Wi-Fi 1" && line.tone == Tone::Ok)
    })
    .await;
    assert_eq!(model.value.scan.sources.len(), 1, "{:?}", model.value.scan.sources);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_stops_phone_wifi_when_capture_stops() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, wifi) = idle(dir.path()).await;
    app.send(switch(true)).expect("the app takes it");
    app.send(start()).expect("the app takes it");
    until_scanning(&wifi, true).await;

    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    until_scanning(&wifi, false).await;
    until(&app, |model| model.stage == Stage::Summary).await;

    assert!(!wifi.scanning());
    assert_eq!(wifi.push([heard(now().unix_ms)], now().unix_ms).taken, 0, "no feed installed");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_uses_new_feed_when_second_capture_starts() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, wifi) = idle(dir.path()).await;
    app.send(switch(true)).expect("the app takes it");
    app.send(start()).expect("the app takes it");
    until_scanning(&wifi, true).await;
    // A minute old: refused, and counted against the first capture.
    let at = now().unix_ms;
    assert_eq!(wifi.push([heard(at - 60_000)], at).stale, 1);
    let first = wifi.installed().expect("a feed installed");
    assert_eq!(first.drain().refused, 1);

    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Summary).await;
    app.send(Intent::Scan(ScanIntent::DismissSummary)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    // An hour east, so the second capture's name differs from the first's within one second.
    let later = Intent::Scan(ScanIntent::Start { bluetooth: false, utc_offset_s: 3600 });
    app.send(later).expect("the app takes it");
    until_scanning(&wifi, true).await;

    let second = wifi.installed().expect("a feed installed");
    assert_eq!(second.drain().refused, 0, "the second capture's losses start at zero");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_shows_phone_wifi_not_allowed_when_source_reports_refused() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, wifi) = idle(dir.path()).await;
    app.send(switch(true)).expect("the app takes it");
    app.send(start()).expect("the app takes it");
    until_scanning(&wifi, true).await;

    wifi.report(SourceState::Refused);
    let line = TextLine::new("phone Wi-Fi not allowed", Tone::Warning);
    until(&app, |model| model.scan.sources == [line.clone()]).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_summarizes_phone_wifi_when_capture_stops() {
    for (reported, line) in [
        (SourceState::Running, TextLine::new("1 sighting", Tone::Text)),
        (SourceState::Refused, TextLine::new("1 sighting, not allowed", Tone::Warning)),
    ] {
        let dir = tempfile::tempdir().expect("temp dir");
        let (app, wifi) = idle(dir.path()).await;
        app.send(switch(true)).expect("the app takes it");
        app.send(start()).expect("the app takes it");
        until_scanning(&wifi, true).await;
        wifi.report(SourceState::Running);
        let at = now().unix_ms;
        assert_eq!(wifi.push([heard(at)], at).taken, 1);
        until(&app, |model| model.scan.sources.iter().any(|line| line.text == "phone Wi-Fi 1"))
            .await;
        wifi.report(reported);
        tokio::time::sleep(Duration::from_secs(1)).await;

        app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
        // The phone's scanner says it is off as the stop turns it off.
        until_scanning(&wifi, false).await;
        wifi.report(SourceState::Off);
        let model = until(&app, |model| model.stage == Stage::Summary).await.value;

        let summary = model.scan.summary.expect("the summary is shown");
        let name = "phone Wi-Fi".to_owned();
        assert_eq!(summary.sources, [SourceTotal { name, line }]);
        app.shutdown().await;
    }
}

fn switch_bluetooth(on: bool) -> Intent {
    Intent::Settings(SettingsIntent::SetPhoneBluetooth(on))
}

/// A start with Bluetooth, named an `hour` east, so a second capture's name differs from the
/// first's within one second.
fn start_with_bluetooth(hour: i32) -> Intent {
    Intent::Scan(ScanIntent::Start { bluetooth: true, utc_offset_s: hour * 3600 })
}

/// An advertiser at a locally administered address, heard at `heard_at_ms`.
fn advertised(heard_at_ms: i64) -> BluetoothResult {
    BluetoothResult {
        address: "02:00:5E:10:44:C1".to_owned(),
        name: b"tag".to_vec(),
        mfgr_id: Some(0x004C),
        rssi: -70,
        heard_at_ms,
    }
}

/// Waits until the phone's Bluetooth reads `scanning`.
async fn until_bluetooth_scanning(bluetooth: &PhoneBluetooth, scanning: bool) {
    let now = timeout(WAIT, bluetooth.next_scanning(!scanning)).await.expect("in time");
    assert_eq!(now, scanning);
}

/// The phone's adapter: it reports a state at each change and at the rate the feed asks, since a
/// source that says nothing is taken as stopped.
struct Adapter {
    state: watch::Sender<SourceState>,
    task: JoinHandle<()>,
}

impl Adapter {
    fn reporting(bluetooth: &PhoneBluetooth, state: SourceState) -> Self {
        let (state, mut told) = watch::channel(state);
        let bluetooth = bluetooth.clone();
        let task = tokio::spawn(async move {
            loop {
                bluetooth.report(*told.borrow_and_update());
                if let Ok(Err(_)) = timeout(REPORT_EVERY / 2, told.changed()).await {
                    return;
                }
            }
        });
        Self { state, task }
    }

    fn now(&self, state: SourceState) {
        self.state.send_replace(state);
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// How many nodes hold the Bluetooth scan, as the Device tab shows their shares. The headline
/// cannot say, since it names what the capture scans, whoever scans it.
fn nodes_on_bluetooth(model: &AppModel) -> usize {
    model.device.nodes.iter().filter(|node| node.share.text.starts_with("bluetooth")).count()
}

/// Whether every node ready holds a share and none the Bluetooth scan.
fn fleet_on_wifi_alone(model: &AppModel) -> bool {
    model.stage == Stage::Scanning
        && model.device.nodes.len() == 3
        && model.device.nodes.iter().all(|node| {
            node.share.text.starts_with(|c: char| c.is_ascii_digit())
                && !node.share.text.ends_with("pending")
        })
}

/// Whether the fleet scans Bluetooth beside Wi-Fi.
fn fleet_on_both(model: &AppModel) -> bool {
    model.stage == Stage::Scanning && nodes_on_bluetooth(model) == 1
}

/// The headline of a capture that scans both, whoever scans the Bluetooth.
const BOTH: &str = "scan wifi + bt";

/// Starts a capture with Bluetooth and the phone's switch on, its Bluetooth reporting `state`, and
/// waits for the fleet to scan Wi-Fi alone.
async fn phone_has_bluetooth(app: &App, bluetooth: &PhoneBluetooth, state: SourceState) -> Adapter {
    app.send(switch_bluetooth(true)).expect("the app takes it");
    app.send(start_with_bluetooth(0)).expect("the app takes it");
    until_bluetooth_scanning(bluetooth, true).await;
    let adapter = Adapter::reporting(bluetooth, state);
    until(app, |model| {
        assert_eq!(nodes_on_bluetooth(model), 0);
        fleet_on_wifi_alone(model)
    })
    .await;
    adapter
}

#[tokio::test(start_paused = true)]
async fn app_starts_capture_without_phone_bluetooth_when_setting_is_default() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, bluetooth) = idle_with_bluetooth(dir.path()).await;

    app.send(start_with_bluetooth(0)).expect("the app takes it");
    until(&app, |model| fleet_on_both(model) && model.scan.bluetooth_sightings > 0).await;
    // Nothing the phone's adapter says reaches the run.
    let _adapter = Adapter::reporting(&bluetooth, SourceState::Running);
    tokio::time::sleep(Duration::from_secs(5)).await;

    let model = app.model().value;
    assert!(model.scan.sources.is_empty(), "the fleet alone");
    assert!(fleet_on_both(&model));
    assert!(!bluetooth.scanning());
    assert!(bluetooth.installed().is_none());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_fleet_on_wifi_alone_when_phone_has_bluetooth() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, bluetooth) = idle_with_bluetooth(dir.path()).await;
    app.send(switch_bluetooth(true)).expect("the app takes it");
    app.send(start_with_bluetooth(0)).expect("the app takes it");
    until_bluetooth_scanning(&bluetooth, true).await;
    // Before the phone's scanner has said anything.
    let model = until(&app, fleet_on_wifi_alone).await.value;
    assert_eq!(model.scan.headline.text, BOTH);
    assert!(model.scan.scans_bluetooth);

    let _adapter = Adapter::reporting(&bluetooth, SourceState::Running);
    let at = now().unix_ms;
    assert_eq!(bluetooth.push([advertised(at)], at).taken, 1);
    let line = TextLine::new("phone Bluetooth 1", Tone::Ok);
    let model = until(&app, |model| {
        assert_eq!(nodes_on_bluetooth(model), 0);
        model.scan.sources == [line.clone()]
    })
    .await
    .value;
    assert_eq!(model.scan.headline.text, BOTH);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_shows_phone_bluetooth_problem_when_source_cannot_scan() {
    for (problem, said) in [
        (SourceState::Refused, "phone Bluetooth not allowed"),
        (SourceState::RadioOff, "phone Bluetooth can't scan: Bluetooth or location is off"),
    ] {
        // From the capture's start, and after it ran.
        for first in [problem, SourceState::Running] {
            let dir = tempfile::tempdir().expect("temp dir");
            let (app, bluetooth) = idle_with_bluetooth(dir.path()).await;
            let adapter = phone_has_bluetooth(&app, &bluetooth, first).await;

            adapter.now(problem);
            let line = TextLine::new(said, Tone::Warning);
            until(&app, |model| model.scan.sources == [line.clone()]).await;

            // It stays shown, and no node takes over.
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_secs(10)).await;
                let model = app.model().value;
                assert_eq!(model.scan.sources, std::slice::from_ref(&line));
                assert!(fleet_on_wifi_alone(&model), "{problem:?}");
                assert_eq!(model.scan.headline.text, BOTH);
            }
            app.shutdown().await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn app_leaves_fleet_bluetooth_off_when_settings_are_saved_while_phone_has_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, bluetooth) = idle_with_bluetooth(dir.path()).await;
    let _adapter = phone_has_bluetooth(&app, &bluetooth, SourceState::Running).await;
    let pool = |model: &AppModel| {
        let row = model.settings.rows.iter().find(|card| card.row == Row::Pool);
        row.map(|card| card.value.text.clone()).unwrap_or_default()
    };
    let before = pool(&app.model().value);

    // The pool replans the fleet, and the phone's switch holds from the next start alone.
    app.send(Intent::Settings(SettingsIntent::Step { row: Row::Pool, delta: 1 }))
        .expect("the app takes it");
    app.send(switch_bluetooth(false)).expect("the app takes it");
    let staged = until(&app, |model| model.settings.dirty).await.value;
    assert_ne!(pool(&staged), before);
    app.send(Intent::Settings(SettingsIntent::Apply)).expect("the app takes it");
    until(&app, |model| {
        assert_eq!(nodes_on_bluetooth(model), 0);
        !model.settings.dirty && pool(model) == pool(&staged)
    })
    .await;
    tokio::time::sleep(Duration::from_secs(30)).await;

    let model = until(&app, fleet_on_wifi_alone).await.value;
    assert_eq!(model.scan.headline.text, BOTH);
    assert!(bluetooth.scanning());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_installs_no_phone_bluetooth_when_capture_starts_on_wifi_alone() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, bluetooth) = idle_with_bluetooth(dir.path()).await;
    app.send(switch_bluetooth(true)).expect("the app takes it");
    app.send(start()).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0).await;
    let _adapter = Adapter::reporting(&bluetooth, SourceState::Running);
    tokio::time::sleep(Duration::from_secs(5)).await;

    let model = app.model().value;
    assert!(model.scan.sources.is_empty(), "{:?}", model.scan.sources);
    assert_eq!(model.scan.headline.text, "scan wifi");
    assert!(!model.scan.scans_bluetooth);
    assert!(bluetooth.installed().is_none());
    assert!(!bluetooth.scanning());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_uses_new_phone_bluetooth_feed_when_second_capture_starts() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, bluetooth) = idle_with_bluetooth(dir.path()).await;
    app.send(switch_bluetooth(true)).expect("the app takes it");
    app.send(start_with_bluetooth(0)).expect("the app takes it");
    until_bluetooth_scanning(&bluetooth, true).await;
    let at = now().unix_ms;
    assert_eq!(bluetooth.push([advertised(at - 60_000)], at).stale, 1);
    assert_eq!(bluetooth.installed().expect("a feed installed").drain().refused, 1);

    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    until_bluetooth_scanning(&bluetooth, false).await;
    until(&app, |model| model.stage == Stage::Summary).await;
    assert!(bluetooth.installed().is_none(), "a stop clears it");
    assert_eq!(bluetooth.push([advertised(at)], at).taken, 0);

    app.send(Intent::Scan(ScanIntent::DismissSummary)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    app.send(start_with_bluetooth(1)).expect("the app takes it");
    until_bluetooth_scanning(&bluetooth, true).await;
    let second = bluetooth.installed().expect("a feed installed");
    assert_eq!(second.drain().refused, 0, "the second capture's losses start at zero");

    app.shutdown().await;
    assert!(bluetooth.installed().is_none(), "a close clears it");
}

#[tokio::test(start_paused = true)]
async fn app_clears_phone_bluetooth_when_session_refuses_start() {
    let dir = tempfile::tempdir().expect("temp dir");
    let bluetooth = PhoneBluetooth::new("Pixel 9", "Bluetooth LE");
    // Too little room for a capture, so the session refuses it after the feed is installed.
    let deps = Deps {
        bluetooth: Some(bluetooth.clone()),
        space: on(&FakeDisk::with(96 << 20)),
        ..deps(dir.path(), None)
    };
    let app = App::start_with_simulator(deps, |nodes| Ok(fleet(nodes)));
    app.send(Intent::Device(DeviceIntent::Simulate { nodes: 3 })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;

    app.send(switch_bluetooth(true)).expect("the app takes it");
    app.send(start_with_bluetooth(0)).expect("the app takes it");
    let refused = |model: &AppModel| {
        let said = model.notice.as_ref().map_or("", |notice| notice.line.text.as_str());
        said.starts_with("not enough space") && model.stage == Stage::Idle
    };
    until(&app, refused).await;
    assert!(bluetooth.installed().is_none());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_runs_phone_wifi_and_bluetooth_when_both_switches_are_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, wifi, bluetooth) = idle_with_both(dir.path()).await;
    app.send(switch(true)).expect("the app takes it");
    let _adapter = phone_has_bluetooth(&app, &bluetooth, SourceState::Running).await;
    until_scanning(&wifi, true).await;
    wifi.report(SourceState::Running);

    let at = now().unix_ms;
    assert_eq!(wifi.push([heard(at)], at).taken, 1);
    assert_eq!(bluetooth.push([advertised(at)], at).taken, 1);
    let lines =
        [TextLine::new("phone Wi-Fi 1", Tone::Ok), TextLine::new("phone Bluetooth 1", Tone::Ok)];
    let model = until(&app, |model| model.scan.sources == lines).await.value;
    assert_eq!(model.scan.headline.text, BOTH);
    app.shutdown().await;
}

fn switch_cell(on: bool) -> Intent {
    Intent::Settings(SettingsIntent::SetPhoneCell(on))
}

/// A cell on the test network, heard at `heard_at_ms`.
fn tower(heard_at_ms: i64) -> CellResult {
    CellResult {
        tech: CellTech::Lte,
        mcc: "001".to_owned(),
        mnc: "01".to_owned(),
        area: 1_234,
        cell_id: 56_789,
        arfcn: Some(5_110),
        operator: None,
        dbm: Some(-95),
        heard_at_ms,
    }
}

/// Waits until the phone's cellular radio reads `scanning`.
async fn until_cell_scanning(cell: &PhoneCell, scanning: bool) {
    let now = timeout(WAIT, cell.next_scanning(!scanning)).await.expect("in time");
    assert_eq!(now, scanning);
}

#[tokio::test(start_paused = true)]
async fn app_starts_capture_without_phone_cell_when_setting_is_off() {
    // As it is until the phone says, and once it has said off.
    for said in [None, Some(false)] {
        let dir = tempfile::tempdir().expect("temp dir");
        let (app, cell) = idle_with_cell(dir.path()).await;
        if let Some(on) = said {
            app.send(switch_cell(on)).expect("the app takes it");
        }
        app.send(start()).expect("the app takes it");
        until(&app, |model| model.stage == Stage::Scanning && model.scan.wifi_sightings > 0).await;

        let model = app.model().value;
        assert!(model.scan.sources.is_empty(), "the fleet alone");
        assert_eq!(model.scan.cells, None);
        assert!(cell.installed().is_none());
        app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
        let model = until(&app, |model| model.stage == Stage::Summary).await.value;
        assert_eq!(model.scan.summary.expect("the summary is shown").cells, None);
        app.shutdown().await;
    }
}

#[tokio::test(start_paused = true)]
async fn app_counts_phone_cells_when_capture_of_either_scan_type_starts_with_setting_on() {
    for start in [start(), start_with_bluetooth(0)] {
        let dir = tempfile::tempdir().expect("temp dir");
        let (app, cell) = idle_with_cell(dir.path()).await;
        assert_eq!(app.model().value.scan.cells, None, "no capture runs");
        app.send(switch_cell(true)).expect("the app takes it");
        app.send(start).expect("the app takes it");
        until_cell_scanning(&cell, true).await;
        let none = Some(CellTotals { unique: 0, sightings: 0 });
        until(&app, |model| model.stage == Stage::Scanning && model.scan.cells == none).await;

        cell.report(SourceState::Running);
        let at = now().unix_ms;
        assert_eq!(cell.push([tower(at)], at).taken, 1);
        let one = Some(CellTotals { unique: 1, sightings: 1 });
        let line = TextLine::new("phone cell 1", Tone::Ok);
        until(&app, |model| model.scan.cells == one && model.scan.sources == [line.clone()]).await;

        app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
        until_cell_scanning(&cell, false).await;
        let model = until(&app, |model| model.stage == Stage::Summary).await.value;
        assert_eq!(model.scan.summary.expect("the summary is shown").cells, one);
        assert!(cell.installed().is_none(), "a stop clears it");
        assert_eq!(cell.push([tower(at)], at).taken, 0);
        app.shutdown().await;
    }
}

#[tokio::test(start_paused = true)]
async fn app_summarizes_zero_cells_when_phone_heard_none() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, cell) = idle_with_cell(dir.path()).await;
    app.send(switch_cell(true)).expect("the app takes it");
    app.send(start()).expect("the app takes it");
    until_cell_scanning(&cell, true).await;
    cell.report(SourceState::RadioOff);
    let said = "phone cell can't scan: airplane mode is on or location is off";
    let line = TextLine::new(said, Tone::Warning);
    until(&app, |model| model.scan.sources == [line.clone()]).await;

    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::Summary).await.value;
    let summary = model.scan.summary.expect("the summary is shown");
    assert_eq!(summary.cells, Some(CellTotals { unique: 0, sightings: 0 }));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_clears_phone_cell_when_session_refuses_start() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cell = PhoneCell::new("Pixel 9", "LTE, NR");
    // Too little room for a capture, so the session refuses it after the feed is installed.
    let app = idle_app(Deps {
        cell: Some(cell.clone()),
        space: on(&FakeDisk::with(96 << 20)),
        ..deps(dir.path(), None)
    })
    .await;

    app.send(switch_cell(true)).expect("the app takes it");
    app.send(start()).expect("the app takes it");
    let refused = |model: &AppModel| {
        let said = model.notice.as_ref().map_or("", |notice| notice.line.text.as_str());
        said.starts_with("not enough space") && model.stage == Stage::Idle
    };
    until(&app, refused).await;
    assert!(cell.installed().is_none());
    app.shutdown().await;
}
