//! The app over USB: the serial driver on a fake port whose other end is the simulated device. Its
//! threads run in real time, so no test here pauses the clock.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::time::timeout;
use wartui_app::settings::testing::PhoneStore;
use wartui_app::settings::{Bridge, Config, Link, Settings};
use wartui_app::update::release::Releases;
use wartui_bridge::pipe::{Ports, Radio};
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::sim::{SimBoot, SimBridgeUpdate, SimConfig, minor_behind};
use wartui_mobile::{
    App, AppModel, Deps, DeviceIntent, Intent, LinkOver, Remedy, ScanIntent, Stage, Tone, wording,
};
use wartui_proto::link::BRIDGE_VERSION;
use wartui_proto::mac;

use crate::common::forgetting::Forgetting;
use crate::common::release;
use crate::common::usb::{FakePorts, SERIAL};
use crate::common::{
    Quiet, Recalling, WAIT, captures, deps, deps_kept, fleet, reported, until, until_saved,
};

const CONNECT_USB: Intent = Intent::Device(DeviceIntent::ConnectUsb);

/// What an app is given: captures in `dir`, and `ports` as the phone's USB port.
fn over(dir: &Path, ports: &Arc<FakePorts>) -> Deps {
    Deps { ports: Some(Arc::clone(ports) as Arc<dyn Ports>), ..deps(dir, None) }
}

/// An app over `ports`, idle on its device with every node ready.
async fn idle(dir: &Path, ports: &Arc<FakePorts>) -> App {
    let app = App::start(over(dir, ports));
    app.send(CONNECT_USB).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    app
}

#[tokio::test]
async fn app_connects_over_usb_when_ports_offer_a_bridge() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(over(dir.path(), &FakePorts::bridge()));

    app.send(CONNECT_USB).expect("the app takes it");
    let model = until(&app, |model| model.stage == Stage::Idle && model.link.up).await.value;
    assert_eq!(model.link.kind, Some(LinkOver::Usb));
    assert_eq!(model.device.connect.problem, None);
    app.shutdown().await;
}

#[tokio::test]
async fn scan_model_names_usb_when_link_is_usb() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = idle(dir.path(), &FakePorts::bridge()).await;

    // The header over the Scan tab, and the Device tab's card.
    let model = app.model().value;
    assert_eq!(model.link.line.text, "USB BB:01 up");
    assert_eq!(model.device.bridge.map(|bridge| bridge.link.text).as_deref(), Some("usb"));
    app.shutdown().await;
}

#[tokio::test]
async fn app_saves_usb_link_when_device_answers_on_usb() {
    let dir = tempfile::tempdir().expect("temp dir");
    let bridge = Bridge { link: Some(Link::Bluetooth), ..Bridge::default() };
    let phone = PhoneStore::holding(&Config { bridge, ..Config::default() });
    let ports = FakePorts::bridge();
    let kept = deps_kept(dir.path(), &phone);
    let app = App::start(Deps { ports: Some(ports as Arc<dyn Ports>), ..kept });

    app.send(CONNECT_USB).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle).await;
    // Saved behind the announcement.
    timeout(WAIT, async {
        while phone.config().bridge.link != Some(Link::Usb) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the link saved in time");
    app.shutdown().await;
}

#[tokio::test]
async fn app_refuses_usb_when_another_link_is_up() {
    let dir = tempfile::tempdir().expect("temp dir");
    let ports = FakePorts::bridge();
    // The simulator stands in for Bluetooth.
    let app = App::start_with_simulator(over(dir.path(), &ports), |nodes| Ok(fleet(nodes)));
    app.send(Intent::Device(DeviceIntent::Simulate { nodes: 3 })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.link.up).await;

    app.send(CONNECT_USB).expect("the app takes it");
    let model = until(&app, |model| model.notice.is_some()).await.value;
    let notice = model.notice.expect("a notice").line;
    assert_eq!(notice.text, "a device is connected: disconnect it first");
    assert_eq!((model.stage, model.link.kind), (Stage::Idle, Some(LinkOver::Simulated)));
    assert_eq!(ports.opens(), 0);
    app.shutdown().await;
}

#[tokio::test]
async fn app_ignores_connect_usb_when_no_port_is_offered() {
    let dir = tempfile::tempdir().expect("temp dir");
    // A phone with nothing plugged in, and an app given no USB port at all.
    for deps in [over(dir.path(), &FakePorts::empty()), deps(dir.path(), None)] {
        let app = App::start(deps);
        app.send(CONNECT_USB).expect("the app takes it");
        let model = until(&app, |model| model.notice.is_some()).await.value;
        let notice = model.notice.expect("a notice").line;
        assert_eq!((notice.text.as_str(), notice.tone), (wording::NO_USB_PORT, Tone::Warning));
        assert_eq!((model.stage, model.link.kind), (Stage::NoBridge, None));
        assert_eq!(model.device.connect.problem, None);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn app_says_check_the_data_port_when_no_bridge_answers_on_usb() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(over(dir.path(), &FakePorts::other()));

    app.send(CONNECT_USB).expect("the app takes it");
    let model = until(&app, |model| model.device.connect.problem.is_some()).await.value;
    let connect = model.device.connect;
    let steps: Vec<_> = connect.progress.iter().map(|step| step.text.as_str()).collect();
    assert_eq!(steps, [wording::CONNECTING_USB]);
    let problem = connect.problem.expect("a problem");
    assert_eq!(problem.line.text, wording::NO_USB_DEVICE);
    assert_eq!((problem.remedy, problem.over), (Remedy::Retry, Some(LinkOver::Usb)));
    assert_eq!(model.stage, Stage::Connecting, "the link keeps looking");
    app.shutdown().await;
}

/// A device remembered, and its Bluetooth address.
const DEVICE: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
const BLUETOOTH: &str = "02:00:5E:10:44:C1";

/// An app opened with the cable in on a phone that has reached [`DEVICE`] over Bluetooth, where
/// the launch's Bluetooth connect never completes.
fn launched_with_cable(dir: &Path) -> App {
    let memory = BridgeMemory::holding(Some(DEVICE)).on_bluetooth(Some(BLUETOOTH.to_owned()));
    let settings = Settings::new(None, Config::default(), memory);
    let radio = Some(Arc::new(Quiet) as Arc<dyn Radio>);
    App::start(Deps { radio, settings, ..over(dir, &FakePorts::bridge()) })
}

/// Asserts `app` ends idle over USB, with no problem left from a Bluetooth connect.
async fn assert_idle_over_usb(app: &App) {
    let model = until(app, |model| model.stage == Stage::Idle && model.link.up).await.value;
    assert_eq!(model.link.kind, Some(LinkOver::Usb));
    assert_eq!(model.device.connect.problem, None);
}

#[tokio::test]
async fn app_connects_over_usb_when_connect_usb_comes_right_after_launch() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = launched_with_cable(dir.path());
    // Queued before the app's task runs, which launches before it takes an intent. No model is
    // sure to show the Bluetooth connect between the two, so the next test waits for one.
    app.send(CONNECT_USB).expect("the app takes it");
    assert_idle_over_usb(&app).await;
    app.shutdown().await;
}

#[tokio::test]
async fn app_replaces_launch_bluetooth_connect_when_connect_usb_comes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = launched_with_cable(dir.path());
    // The launch's connect is under way, and nothing but the cable ends it.
    let model = until(&app, |model| model.stage == Stage::Connecting).await.value;
    assert_eq!(model.link.kind, Some(LinkOver::Bluetooth));

    app.send(CONNECT_USB).expect("the app takes it");
    assert_idle_over_usb(&app).await;
    app.shutdown().await;
}

#[tokio::test]
async fn app_keeps_bluetooth_way_back_when_remembered_device_is_silent_on_usb() {
    let dir = tempfile::tempdir().expect("temp dir");
    let memory = BridgeMemory::holding(Some(DEVICE))
        .on_port(Some(SERIAL.to_owned()))
        .on_bluetooth(Some(BLUETOOTH.to_owned()));
    let settings = Settings::new(None, Config::default(), memory.clone());
    let app = App::start(Deps { settings, ..over(dir.path(), &FakePorts::silent()) });

    app.send(CONNECT_USB).expect("the app takes it");
    // The driver asks for 6 s before it gives up on a lone board. The model says sooner that the
    // device has not answered yet.
    until(&app, |model| {
        model
            .device
            .connect
            .problem
            .as_ref()
            .is_some_and(|problem| problem.line.text == wording::NO_ANSWER)
    })
    .await;
    assert_eq!(memory.recall_serial(), None, "the port goes");
    assert_eq!(memory.recall(), Some(DEVICE));
    assert_eq!(memory.recall_bluetooth().as_deref(), Some(BLUETOOTH));
    app.shutdown().await;
}

#[tokio::test]
async fn app_reconnects_over_usb_when_port_is_offered_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let ports = FakePorts::bridge();
    let app = idle(dir.path(), &ports).await;
    let start = ScanIntent::Start { bluetooth: false, utc_offset_s: 0 };
    app.send(Intent::Scan(start)).expect("the app takes it");
    // No location feed, so the capture would wait for a fix.
    until(&app, |model| model.stage == Stage::WaitingForFix).await;
    app.send(Intent::Scan(ScanIntent::StartWithoutFix)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Scanning && model.link.up).await;

    ports.unplug();
    let model = until(&app, |model| !model.link.up).await.value;
    assert_eq!(model.stage, Stage::Scanning, "the capture runs on");
    // The open port fails first, and then the port list is without it. Which one a model catches
    // is a matter of timing.
    let words = [wording::USB_DROPPED, wording::UNPLUGGED].map(|why| format!("link down: {why}"));
    assert!(words.contains(&model.link.line.text), "{}", model.link.line.text);

    let opened = ports.opens();
    ports.plug();
    let model = until(&app, |model| model.link.up).await.value;
    assert_eq!((model.stage, model.link.kind), (Stage::Scanning, Some(LinkOver::Usb)));
    assert!(ports.opens() > opened, "the port was opened again");
    app.shutdown().await;
    assert_eq!(captures(&dir.path().join("captures")).len(), 1, "one capture throughout");
}

#[tokio::test]
async fn app_update_device_completes_over_usb_when_link_drops_across_reboot() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (base, serving) = release::serve(release::whole_with_device(0x1000), 4);
    // A device a minor behind, on its own supply, under a fleet that is current.
    let update = SimBridgeUpdate { running: [0x22; 32], boots: SimBoot::Sent, aborts: None };
    let ports = FakePorts::bridge_with(SimConfig {
        node_count: 3,
        speed: 10.0,
        bridge_version: minor_behind(BRIDGE_VERSION),
        bridge_update: Some(update),
        ..SimConfig::default()
    });
    let releases = Releases { base };
    let app = App::start(Deps { build: release::build(), releases, ..over(dir.path(), &ports) });
    app.send(CONNECT_USB).expect("the app takes it");
    until(&app, |model| {
        let offer = model.device.update.offer.as_ref();
        model.stage == Stage::Idle && offer.is_some_and(|offer| offer.lock.is_none())
    })
    .await;

    app.send(Intent::Device(DeviceIntent::Update)).expect("the app takes it");
    until(&app, |model| {
        let running = model.device.update.running.as_ref();
        running.is_some_and(|running| running.stop_lock.is_some())
    })
    .await;
    // The cable comes out across the device's reboot, and goes back in.
    ports.unplug();
    tokio::time::sleep(Duration::from_millis(300)).await;
    ports.plug();

    let model = until(&app, |model| {
        model.stage != Stage::Updating && model.device.update.outcome.is_some()
    })
    .await
    .value;
    assert_eq!(model.stage, Stage::Idle);
    let outcome = model.device.update.outcome.expect("an outcome");
    let device = outcome.device.as_ref().map(|line| (line.text.as_str(), line.tone));
    let confirmed = format!("device {BRIDGE_VERSION}, confirmed");
    assert_eq!(device, Some((confirmed.as_str(), Tone::Ok)));
    assert_eq!(outcome.line.text, "every node heard is up to date", "{outcome:?}");
    assert!(ports.opens() >= 2, "the port was opened again");
    serving.join().expect("the release was served");
    app.shutdown().await;
}

/// The simulated device's address, as its `Ready` names it.
const SIMULATED: &str = "02:00:00:00:BB:01";

/// A phone's settings that remember the simulated device by its serial number and its Bluetooth
/// address, `link` the one used last.
fn remembering(link: Link) -> Arc<PhoneStore> {
    let bridge = Bridge {
        remember: None,
        mac: mac::parse(SIMULATED),
        serial: Some(SERIAL.to_owned()),
        bluetooth_address: Some(BLUETOOTH.to_owned()),
        link: Some(link),
    };
    PhoneStore::holding(&Config { bridge, ..Config::default() })
}

const FORGET_PAIRINGS: Intent = Intent::Device(DeviceIntent::ForgetPairings);

/// Forget every pairing over the USB link `app` holds, and wait for the settings in `phone` to
/// follow: the way back over Bluetooth goes, and the device stays remembered.
async fn forget_over_usb(app: &App, phone: &Arc<PhoneStore>) {
    reported(app).await;
    app.send(FORGET_PAIRINGS).expect("the app takes it");
    let told = |model: &AppModel| {
        model.notice.as_ref().is_some_and(|told| told.line.text == wording::FORGOTTEN_ALL)
    };
    until(app, told).await;
    let saved = until_saved(phone, |saved| saved.bluetooth_address.is_none()).await;
    assert!(app.model().value.link.up, "saved with the link still up");
    assert_eq!(saved.mac, mac::parse(SIMULATED));
    assert_eq!(saved.serial.as_deref(), Some(SERIAL));
    assert_ne!(saved.link, Some(Link::Bluetooth), "a launch would connect");
}

/// Asserts an app opened on the settings in `phone`, with Bluetooth and no cable, connects to
/// nothing.
async fn assert_launch_connects_nothing(dir: &Path, phone: &Arc<PhoneStore>) {
    let radio = Arc::new(Recalling::default());
    let ports = Some(FakePorts::empty() as Arc<dyn Ports>);
    let kept = deps_kept(dir, phone);
    let app = App::start(Deps { radio: Some(radio.clone()), ports, ..kept });
    // The launch comes before any intent, so an answered one says it is over.
    app.send(CONNECT_USB).expect("the app takes it");
    let model = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(model.notice.expect("a notice").line.text, wording::NO_USB_PORT);
    assert_eq!((model.stage, model.link.kind), (Stage::NoBridge, None));
    assert_eq!(model.device.connect.problem, None);
    app.shutdown().await;
    assert_eq!(radio.connects.load(Ordering::Relaxed), 0);
    assert_eq!(radio.scans.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn app_connects_nothing_at_launch_when_every_pairing_was_forgotten_over_usb() {
    let dir = tempfile::tempdir().expect("temp dir");
    for link in [Link::Usb, Link::Bluetooth] {
        let phone = remembering(link);
        let ports = Some(FakePorts::bridge() as Arc<dyn Ports>);
        let app = App::start(Deps { ports, ..deps_kept(dir.path(), &phone) });
        app.send(CONNECT_USB).expect("the app takes it");
        until(&app, |model| model.stage == Stage::Idle && model.link.up).await;
        forget_over_usb(&app, &phone).await;
        app.shutdown().await;
        assert_launch_connects_nothing(dir.path(), &phone).await;
    }
}

#[tokio::test]
async fn app_connects_nothing_at_launch_when_pairings_forgotten_over_usb_after_bluetooth() {
    // One run links over Bluetooth, which saves that link, and then over USB. The link is saved
    // again only beside another change, which forgetting the address is.
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = remembering(Link::Usb);
    let ports = Some(FakePorts::bridge() as Arc<dyn Ports>);
    let radio = Some(Forgetting::new(2) as Arc<dyn Radio>);
    let kept = deps_kept(dir.path(), &phone);
    let app = App::start(Deps { radio, ports, ..kept });
    until(&app, |model| model.stage == Stage::Idle && model.link.up).await;
    until_saved(&phone, |saved| saved.link == Some(Link::Bluetooth)).await;
    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::NoBridge).await;

    app.send(CONNECT_USB).expect("the app takes it");
    assert_idle_over_usb(&app).await;
    forget_over_usb(&app, &phone).await;
    app.shutdown().await;
    assert_launch_connects_nothing(dir.path(), &phone).await;
}

#[tokio::test]
async fn app_keeps_bluetooth_address_when_device_does_not_confirm_a_forget_over_usb() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = remembering(Link::Usb);
    let ports = FakePorts::bridge();
    let kept = deps_kept(dir.path(), &phone);
    let app = App::start(Deps { ports: Some(ports.clone() as Arc<dyn Ports>), ..kept });
    app.send(CONNECT_USB).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.link.up).await;
    reported(&app).await;

    ports.deafen();
    app.send(FORGET_PAIRINGS).expect("the app takes it");
    // A device that hears the clear confirms it within milliseconds.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(app.model().value.notice, None);
    app.shutdown().await;
    let saved = phone.config().bridge;
    assert_eq!(saved.bluetooth_address.as_deref(), Some(BLUETOOTH));
}
