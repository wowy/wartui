//! The device's two threads, on a kept `FakeBackend`: never `Pager::open`, which opens
//! `/dev/fb0` unless `PAGERCTL_FAKE` is set, and a test cannot set it without `unsafe`.

use std::io::{PipeWriter, Write as _};
use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::{Duration, Instant};

use pagerctl::{Buttons, Color, Config, Event, EventKind, FakeBackend, Pager};
use tokio::sync::mpsc;
use wartui_app::settings::Link;
use wartui_app::view::{Severity, View};
use wartui_core::engine::Snapshot;
use wartui_core::source::SourceState;
use wartui_pager::device::{Device, Request};
use wartui_pager::fonts::Fonts;
use wartui_pager::lights::Lights;
use wartui_pager::screen::{Frame, Item};
use wartui_proto::bus::NodeBoard;

use crate::common;

/// How long a test waits on a thread.
const WITHIN: Duration = Duration::from_secs(5);

/// `BTN_A`'s `EV_KEY` code.
const BTN_A: u16 = 305;

/// One 16-byte `EV_KEY` event: value 1 a press, 0 a release.
fn key(code: u16, value: i32) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[8..10].copy_from_slice(&1u16.to_le_bytes());
    b[10..12].copy_from_slice(&code.to_le_bytes());
    b[12..16].copy_from_slice(&value.to_le_bytes());
    b
}

/// A device on a kept fake backend reading buttons from a pipe: the backend, the device, the
/// pipe's write end and the presses and releases it forwards.
fn device(config: Config) -> (FakeBackend, Device, PipeWriter, mpsc::Receiver<Event>) {
    let fake = FakeBackend::new();
    let (read, write) = std::io::pipe().expect("a pipe");
    fake.set_input(read);
    let pager = Pager::with_backend(fake.clone(), config).expect("a fake pager");
    let (tx, rx) = mpsc::channel(4);
    let device = Device::spawn(pager, Fonts::load().expect("the atlas"), tx);
    (fake, device, write, rx)
}

/// A fake that is no one else's: the takeover is the launcher's.
const EXTERNAL: Config = Config { external_takeover: true, fake: true };

/// Wait until `done` holds.
fn wait_until(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + WITHIN;
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn device_shows_frame_when_one_is_sent() {
    let (fake, device, _write, _rx) = device(EXTERNAL);
    let red = Color::RED.0.to_le_bytes();
    let frame = Frame { items: vec![Item::Fill { x: 10, y: 10, w: 20, h: 20, color: Color::RED }] };
    device.send(Request::Frame(frame));
    wait_until(|| fake.surface().chunks(2).any(|px| px == red));
    let lit = fake.surface().chunks(2).filter(|&px| px == red).count();
    assert_eq!(lit, 400);
    device.stop();
}

#[test]
fn device_forwards_press_and_release_when_button_events_arrive() {
    let (_fake, device, mut write, mut rx) = device(EXTERNAL);
    write.write_all(&[key(BTN_A, 1), key(BTN_A, 0)].concat()).unwrap();
    let mut events = Vec::new();
    wait_until(|| {
        events.extend(rx.try_recv().ok());
        events.len() == 2
    });
    let kinds: Vec<_> = events.iter().map(|event| (event.button, event.kind)).collect();
    assert_eq!(kinds, [(Buttons::A, EventKind::Press), (Buttons::A, EventKind::Release)]);
    // Each on the input's clock, which the device reads too.
    assert!(events[0].ms <= events[1].ms);
    assert!(events[1].ms <= device.input_ms());
    device.stop();
}

#[test]
fn device_names_the_instant_of_an_input_time_when_asked() {
    let (_fake, device, _write, _rx) = device(EXTERNAL);
    let now = device.input_ms();
    let at = device.instant_at(now + 1_000);
    let ahead = at.saturating_duration_since(Instant::now());
    assert!(
        ahead > Duration::from_millis(900) && ahead <= Duration::from_millis(1_000),
        "{ahead:?}"
    );
    device.stop();
}

#[test]
fn device_runs_led_and_vibration_commands_when_asked() {
    let (fake, device, _write, _rx) = device(EXTERNAL);
    device.send(Request::Led { state: "R".to_owned(), pattern: Some("SOLID".to_owned()) });
    device.send(Request::Vibrate(200));
    // Stopping joins the paint thread, which serves the queue in order first.
    device.stop();
    let commands = fake.commands();
    assert!(commands.contains(&vec!["LED".to_owned(), "R".to_owned(), "SOLID".to_owned()]));
    assert!(commands.iter().any(|command| command.first().map(String::as_str) == Some("VIBRATE")));
}

#[test]
fn device_joins_both_threads_and_releases_screen_when_stopped() {
    // The Pager takes the screen itself here, so its drop gives it back.
    let (fake, device, write, _rx) = device(Config { external_takeover: false, fake: true });
    let (done_tx, done) = std_mpsc::channel();
    thread::spawn(move || {
        device.stop();
        let _ = done_tx.send(());
    });
    // The pipe stays open: only the Pager's drop can end the input thread.
    done.recv_timeout(WITHIN).expect("both threads joined");
    drop(write);
    let commands = fake.commands();
    assert_eq!(commands.first(), Some(&vec!["UI_TAKEOVER".to_owned()]));
    assert_eq!(commands.last(), Some(&vec!["UI_RELEASE".to_owned()]));
}

#[test]
fn device_ends_input_thread_when_no_one_reads_presses() {
    let (_fake, device, mut write, rx) = device(EXTERNAL);
    drop(rx);
    write.write_all(&key(BTN_A, 1)).unwrap();
    let (done_tx, done) = std_mpsc::channel();
    thread::spawn(move || {
        device.stop();
        let _ = done_tx.send(());
    });
    done.recv_timeout(WITHIN).expect("both threads joined");
}

/// `commands` that drive the LED or the motor, each joined by spaces.
fn lights(commands: &[Vec<String>]) -> Vec<String> {
    commands
        .iter()
        .filter(|command| matches!(command.first().map(String::as_str), Some("LED" | "VIBRATE")))
        .map(|command| command.join(" "))
        .collect()
}

#[test]
fn device_drives_led_and_vibrates_once_when_link_goes_down_and_comes_back() {
    let (fake, device, _write, _rx) = device(EXTERNAL);
    // The first node is alive, so the fleet's worst is nothing to do.
    let up = common::fleet_of(1, NodeBoard::Carrier14);
    let down = Snapshot { link_up: false, ..up.clone() };
    let mut state = Lights::new();
    for snapshot in [&up, &up, &down, &down, &up] {
        for request in state.on_view(&View::of(snapshot, Link::Usb)) {
            device.send(request);
        }
    }
    device.send(state.finish());
    // Stopping joins the paint thread, which serves the queue in order first.
    device.stop();
    let mut shown = lights(&fake.commands());
    // pagerctl writes the buzz as a tune, whose text is its own.
    let vibrated = shown.iter().filter(|command| command.starts_with("VIBRATE")).count();
    assert_eq!(vibrated, 1, "{shown:?}");
    shown.retain(|command| !command.starts_with("VIBRATE"));
    assert_eq!(shown, ["LED G SOLID", "LED R SLOW", "LED G SOLID", "LED FINISH"]);
}

#[test]
fn device_shows_worst_severity_and_never_vibrates_when_first_view_is_down() {
    let mut state = Lights::new();
    let down = Snapshot { link_up: false, ..common::fleet_of(1, NodeBoard::Carrier14) };
    let first = state.on_view(&View::of(&down, Link::Usb));
    assert_eq!(first, [Request::Led { state: "R".to_owned(), pattern: Some("SLOW".to_owned()) }]);
    // An empty fleet captures nothing: a warning.
    let empty = common::fleet_of(0, NodeBoard::Carrier14);
    let yellow = Request::Led { state: "Y".to_owned(), pattern: Some("SOLID".to_owned()) };
    assert_eq!(state.on_view(&View::of(&empty, Link::Usb)), [yellow]);
    // One node at fault is the fleet's worst.
    let mut faulted = View::of(&common::fleet_of(3, NodeBoard::Carrier14), Link::Usb);
    faulted.nodes[1].severity = Severity::Fault;
    let red = Request::Led { state: "R".to_owned(), pattern: Some("SOLID".to_owned()) };
    assert_eq!(state.on_view(&faulted), [red]);
}

#[test]
fn device_shows_no_fault_and_never_vibrates_when_capture_has_no_device() {
    let led =
        |state: &str| Request::Led { state: state.to_owned(), pattern: Some("SOLID".to_owned()) };
    let running = common::without_device(SourceState::Running, Some(SourceState::Running));
    let mut state = Lights::new();
    // Nothing is captured before the fix, which is a warning, then every source runs.
    let waiting = common::awaiting_fix(running.clone());
    assert_eq!(state.on_view(&common::no_device(&waiting)), [led("Y")]);
    assert_eq!(state.on_view(&common::no_device(&running)), [led("G")]);
    assert_eq!(state.on_view(&common::no_device(&running)), []);
    // Whatever a source says of itself, it is never red, and the motor rests.
    for source in [
        SourceState::SixGhzOff,
        SourceState::Waiting,
        SourceState::Silent,
        SourceState::RadioOff,
        SourceState::Refused,
        SourceState::Absent,
    ] {
        let mut state = Lights::new();
        let view = common::no_device(&common::without_device(SourceState::Running, Some(source)));
        assert_eq!(state.on_view(&view), [led("Y")], "{source:?}");
    }
    // The Pager's Wi-Fi alone still records with its 6 GHz off, and the LED says to look.
    let mut state = Lights::new();
    let six_ghz_off = common::no_device(&common::without_device(SourceState::SixGhzOff, None));
    assert_eq!(state.on_view(&six_ghz_off), [led("Y")]);
}
