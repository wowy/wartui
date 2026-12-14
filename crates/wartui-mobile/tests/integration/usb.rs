//! The app over USB: the serial driver on a fake port whose other end is the simulated device. Its
//! threads run in real time, so no test here pauses the clock.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::timeout;
use wartui_app::settings::{Config, Settings};
use wartui_bridge::pipe::Ports;
use wartui_bridge::remember::BridgeMemory;
use wartui_mobile::{
    App, Deps, DeviceIntent, Intent, LinkOver, Remedy, ScanIntent, Stage, Tone, wording,
};

use crate::common::usb::{FakePorts, SERIAL};
use crate::common::{Kept, WAIT, captures, deps, deps_kept, fleet, until};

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
    let file = Kept::holding("[device]\nlink = \"bluetooth\"\n");
    let ports = FakePorts::bridge();
    let kept = deps_kept(dir.path(), &file, &Arc::default());
    let app = App::start(Deps { ports: Some(ports as Arc<dyn Ports>), ..kept });

    app.send(CONNECT_USB).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle).await;
    // Saved behind the announcement.
    timeout(WAIT, async {
        while !file.text().is_some_and(|text| text.contains("link = \"usb\"")) {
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

#[tokio::test]
async fn app_keeps_bluetooth_way_back_when_remembered_device_is_silent_on_usb() {
    const DEVICE: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
    const BLUETOOTH: &str = "02:00:5E:10:44:C1";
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
