//! The phone's Wi-Fi as a capture's source, driven through the app's intents over the simulated
//! fleet on a paused clock.

use std::path::Path;
use std::time::Duration;

use tokio::time::timeout;
use wartui_core::runtime::now;
use wartui_core::source::SourceState;
use wartui_mobile::{
    App, Deps, DeviceIntent, Intent, PhoneWifi, ScanIntent, SettingsIntent, SourceTotal, Stage,
    TextLine, Tone, WifiResult,
};
use wartui_proto::bus::Security;

use crate::common::{WAIT, deps, fleet, until};

/// An app over a simulated fleet of three, idle with every node ready, and the phone's Wi-Fi.
async fn idle(dir: &Path) -> (App, PhoneWifi) {
    let wifi = PhoneWifi::new("Pixel 9", "2.4 5 6 GHz");
    let deps = Deps { wifi: Some(wifi.clone()), ..deps(dir, None) };
    let app = App::start_with_simulator(deps, |nodes| Ok(fleet(nodes)));
    app.send(Intent::Device(DeviceIntent::Simulate { nodes: 3 })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    (app, wifi)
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
