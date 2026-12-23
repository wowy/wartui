//! Where the app is, and what moves it: a stage and an event in, a stage and effects out.
//!
//! ```text
//! NoBridge -> Connecting -> Idle -> WaitingForFix -> Scanning -> Stopping -> Summary -> Idle
//! Idle | Summary -> Updating -> Idle
//! NoBridge (incompatible device) -> Updating -> Idle | NoBridge
//! ```
//!
//! **Pure.** [`step`] reads no clock, holds no link and spawns nothing, so every rule here is
//! tested as a function. `crate::app` runs the effects, and feeds back what they came to (a link
//! that did not open, a capture started or refused, a stop's end) as events of their own.
//!
//! **No capture file exists before `Start`.** `Idle` and `Summary` hold a watch, which has no
//! store; only [`Effect::StartCapture`] makes one.
//!
//! **The engine moves the stage past a fix wait.** `StartWithoutFix` only asks the capture, which
//! can refuse; `Scanning` follows the capture's view, once it stops waiting ([`Event::FixHeld`]).
//!
//! **A link that drops keeps the stage.** The transport reconnects, as it does for the terminal,
//! so a capture keeps running and a watch keeps watching; the link's line says why it is down. A
//! transport that ends is another matter: nothing will reconnect it, so the flow stops any
//! capture, commits it and returns to `NoBridge`. A stop hears no [`Event::Ended`], so a stop
//! whose link comes back ended goes to `NoBridge` too, whatever the stop was for.
//!
//! **A stop runs to its end.** `Disconnect` while a capture runs stops it first and goes to
//! `NoBridge` once its last batch is committed, with no summary. `Disconnect` during `Stopping`
//! takes effect when the stop ends, unless the transport's end began it, which it keeps.
//!
//! **A capture that ends itself is stopped as the operator stops one** ([`Event::StoppedItself`]):
//! its storage ran short, and its link is as good as before. So it leads to the summary over a
//! watch, where a transport's end leads to `NoBridge`.
//!
//! **An intent the stage does not allow is ignored**, with a notice ([`Said`]) where the operator
//! should know why.
//!
//! **A survey runs with no link open**, so it keeps `NoBridge`. `FindBridges` surveys to fill the
//! picker; a `Connect` with no device named and none remembered surveys to connect the only one
//! heard ([`Event::FindToConnect`]), and `crate::app` feeds back what it heard
//! ([`Event::Surveyed`]). Either drops a link being opened first. A transport that hears several
//! devices and was named none is stopped, and the same survey fills the picker
//! ([`Event::SeveralAdvertising`]).
//!
//! **One link at a time.** With a device connected, another link is refused with a notice, so a
//! capture never changes link mid-run. One still being opened is dropped for the next.
//!
//! **Only the operator's Connect may pair.** `Connect`, and the survey it starts, open a Bluetooth
//! link that may let the phone pair. The app's own connect at launch ([`Event::Launch`]) opens one
//! that may not, so a phone that forgot the device shows no pairing request nobody asked for
//! (`wartui_bridge::ble`, § "Only the operator's Connect pairs").
//!
//! **`OpenPairing` and `PowerCycle` go to the device held**, from `Idle` to `Scanning`; with no
//! device, before it answers, while a capture stops or while an update runs, they are refused with
//! a notice.
//!
//! **`ForgetPairings` goes to the device held between captures only**, from `Idle` or `Summary`.
//! Over Bluetooth the clear ends this phone's link, which would end a capture's. When the device
//! has dropped this phone for its pairing ([`Event::Forgot`]), the flow closes the link rather than
//! let the transport reconnect: the phone would try its key, which the device no longer holds, and
//! wait on a stale pairing with nothing to tap. `crate::app` feeds it only on evidence that the
//! clear landed, never on a drop alone, which may be range: closing then would strand a phone whose
//! pairing the device still keeps, its window closed. Android offers an app no public way to remove its own pairing, so
//! the operator forgets the device in Bluetooth settings, then connects and pairs inside the
//! window the clear left open, which stays open until a phone or computer pairs.
//!
//! **An update runs between captures only.** `Update` from `Idle` or `Summary` moves to `Updating`
//! and asks for the download first ([`Effect::Download`]), while the watch still holds the link.
//! Only a download that succeeded runs the update ([`Event::Downloaded`]), and one that failed or
//! was stopped returns to `Idle` with the watch it never stopped ([`Event::DownloadEnded`]). The
//! update task's end comes back as [`Event::UpdateEnded`]: a watch again, or `NoBridge` when the
//! transport ended, or the task or the watch it took the link from panicked. Anywhere else `Update`
//! is refused with a notice.
//!
//! **An incompatible device is updated from its problem.** No watch holds a link at `NoBridge`, so
//! `crate::app` decides whether the problem offers an update and feeds
//! [`Event::UpdateIncompatible`], which downloads as `Update` does. The task opens its own link.
//! An update that leaves the device incompatible, or ends before it runs, returns to `NoBridge`
//! ([`Event::UpdateLeftIncompatible`]), where the outcome and the problem say why.
//!
//! **An update locks what would disturb it.** `Disconnect`, `Start`, `OpenPairing`, `PowerCycle`
//! and `ForgetPairings` are refused while `Updating`, saying an update runs: the operator stops it
//! first (`StopUpdate`). `DismissUpdate` is `crate::app`'s, as the Captures tab's intents are.

use crate::device::DeviceIntent;
use crate::intent::Intent;
use crate::scan::ScanIntent;

/// Where the flow is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// No link is open.
    NoBridge,
    /// A link is open, and the bridge has not announced itself.
    Connecting,
    /// A watch shows the bridge and its nodes, and no capture runs.
    Idle,
    /// A capture runs, holding its scan for a fix.
    WaitingForFix,
    /// A capture runs.
    Scanning,
    /// The capture is stopping and committing its last batch.
    Stopping,
    /// A watch again, with the stopped capture's report.
    Summary,
    /// An update downloads its images, then runs over the link the watch held.
    Updating,
}

/// The flow's state: a [`Stage`], and while stopping, what follows the stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum At {
    NoBridge,
    Connecting,
    Idle,
    WaitingForFix,
    Scanning,
    Stopping(Then),
    Summary,
    Updating,
}

impl At {
    /// The stage a phone is shown.
    pub(crate) const fn stage(self) -> Stage {
        match self {
            Self::NoBridge => Stage::NoBridge,
            Self::Connecting => Stage::Connecting,
            Self::Idle => Stage::Idle,
            Self::WaitingForFix => Stage::WaitingForFix,
            Self::Scanning => Stage::Scanning,
            Self::Stopping(_) => Stage::Stopping,
            Self::Summary => Stage::Summary,
            Self::Updating => Stage::Updating,
        }
    }
}

/// What follows a stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Then {
    /// The summary, over a watch: the operator stopped the scan, or the capture ended itself.
    Summary,
    /// `NoBridge`: the operator disconnected.
    Disconnect,
    /// `NoBridge`: the transport ended.
    Ended,
}

/// Something that happened.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Event {
    /// The operator asked for something.
    Intent(Intent),
    /// The link did not open.
    OpenFailed,
    /// The bridge announced itself.
    Announced,
    /// The wait for the bridge ended for good: the transport closed, or the bridge is
    /// incompatible.
    GaveUp,
    /// The capture started, waiting for a fix or not.
    Started { waits_for_fix: bool },
    /// The capture did not start.
    Refused(Refusal),
    /// The capture's wait for a fix is over.
    FixHeld,
    /// The link went down, and the transport reconnects.
    LinkDropped,
    /// The link came back.
    LinkBack,
    /// The transport ended.
    Ended,
    /// The capture ended itself, with the link still open.
    StoppedItself,
    /// The stop ended, with the link given back, or not when a capture task panicked. `ended`:
    /// the link given back has ended.
    Stopped { link_back: bool, ended: bool },
    /// The watch failed to stop at Start, and its link went with it.
    WatchFailed,
    /// A `Connect` with no device named and none remembered.
    FindToConnect,
    /// A survey ended. `connect`: the key of the one device a survey to connect heard.
    Surveyed { connect: Option<String> },
    /// The transport heard several devices and was named none.
    SeveralAdvertising,
    /// The app's own connect at launch, to the device remembered.
    Launch,
    /// The update's images are downloaded and checked, with the watch still running.
    Downloaded,
    /// The download failed or was stopped. Nothing was sent, and the watch never stopped.
    DownloadEnded,
    /// The update task ended, with the link given back, or not when the task, or the watch it took
    /// the link from, panicked. `ended`: the link given back has ended, or no link reopened.
    UpdateEnded { link_back: bool, ended: bool },
    /// `Update` at `NoBridge`, whose incompatible device's problem offers an update.
    UpdateIncompatible,
    /// The device dropped the Bluetooth link after this phone had it forget every pairing.
    Forgot,
    /// The update left the device incompatible, or ended before it ran on one.
    UpdateLeftIncompatible,
}

/// Why a capture did not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Its file could not be created, or too little storage is left for one. No file is left.
    Store,
    /// The bridge shares only the frozen core with this app.
    Incompatible,
}

/// What a step asks `crate::app` to do, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Open a link.
    Open(Opening),
    /// Let go of whatever is held: stop the watch, and close the link.
    Close,
    /// Start a watch on the link held.
    Watch,
    /// Stop the watch and start a capture on its link.
    StartCapture { bluetooth: bool, utc_offset_s: i32 },
    /// End the capture's wait for a fix.
    SkipFixWait,
    /// Stop the capture, and report when it has.
    StopCapture,
    /// Survey for the devices nearby, and with `connect_one`, connect the only one heard.
    Survey { connect_one: bool },
    /// Open the device's pairing window.
    OpenPairing,
    /// Power-cycle the node in `slot`.
    PowerCycle { slot: u8 },
    /// Clear every pairing the device keeps.
    ForgetPairings,
    /// Show the receiver's sky, or stop.
    ShowSky(bool),
    /// Download and check the update's images, with the watch still running.
    Download,
    /// Stop the watch and run the update on its link.
    RunUpdate,
    /// Stop the download, or ask the update task to stop.
    StopUpdate,
    /// Tell the operator.
    Say(Said),
}

/// Which link to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Opening {
    /// Bluetooth, to the bridge named, else the one remembered, else the only one nearby.
    /// `may_pair` when the operator asked for it, so the phone may pair.
    Bluetooth { bridge: Option<String>, may_pair: bool },
    /// USB, to the device on the phone's port.
    Usb,
    /// The simulator.
    Simulated { nodes: u8 },
}

/// A notice the flow raises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Said {
    /// Start, `OpenPairing`, `PowerCycle`, `ForgetPairings` or `Update`, with no bridge.
    NeedsBridge,
    /// Start, `OpenPairing`, `PowerCycle`, `ForgetPairings` or `Update`, before the bridge has
    /// answered.
    StillConnecting,
    /// `Connect`, `ConnectUsb`, `Simulate` or `FindBridges`, with a bridge already connected.
    BridgeConnected,
    /// Start, `ForgetPairings` or `Update`, while a capture runs.
    ScanRunning,
    /// Start, `OpenPairing`, `PowerCycle`, `ForgetPairings` or `Update`, while a capture stops.
    ScanStopping,
    /// `Disconnect`, Start, `OpenPairing`, `PowerCycle`, `ForgetPairings` or `Update`, while an
    /// update runs.
    Updating,
    /// The update task, or the watch it took the link from, panicked, so the link went with it.
    UpdateFailed,
    /// The operator disconnected, and the capture was saved.
    CaptureSaved,
    /// The transport ended.
    LinkClosed,
    /// The transport ended, and the capture was saved.
    LinkClosedCaptureSaved,
    /// A capture task panicked, so the capture may not have saved completely.
    StopFailed,
    /// The watch failed to stop at Start, so no capture started.
    CaptureNotStarted,
}

/// What `event` does at `at`.
pub(crate) fn step(at: At, event: Event) -> (At, Vec<Effect>) {
    match event {
        Event::Intent(Intent::Device(intent)) => device(at, intent),
        Event::Intent(Intent::Scan(intent)) => scan(at, intent),
        // The Captures and Settings tabs' intents are the app's, and the Map tab is not built yet.
        Event::Intent(Intent::Map(_) | Intent::Captures(_) | Intent::Settings(_)) => (at, vec![]),
        Event::OpenFailed if at == At::Connecting => (At::NoBridge, vec![]),
        Event::Announced if at == At::Connecting => (At::Idle, vec![Effect::Watch]),
        Event::GaveUp if at == At::Connecting => (At::NoBridge, vec![Effect::Close]),
        Event::Started { waits_for_fix } if matches!(at, At::Idle | At::Summary) => {
            (if waits_for_fix { At::WaitingForFix } else { At::Scanning }, vec![])
        }
        Event::Refused(Refusal::Store) if matches!(at, At::Idle | At::Summary) => {
            (At::Idle, vec![Effect::Watch])
        }
        Event::Refused(Refusal::Incompatible) if matches!(at, At::Idle | At::Summary) => {
            (At::NoBridge, vec![Effect::Close])
        }
        Event::FixHeld if at == At::WaitingForFix => (At::Scanning, vec![]),
        Event::Ended => match at {
            At::WaitingForFix | At::Scanning => {
                (At::Stopping(Then::Ended), vec![Effect::StopCapture])
            }
            // An update's download still has the watch, which ended. The task holds the link once
            // it runs, and reports its end itself.
            At::Connecting | At::Idle | At::Updating => {
                (At::NoBridge, vec![Effect::Close, Effect::Say(Said::LinkClosed)])
            }
            // The summary's capture was saved before the link ended.
            At::Summary => {
                (At::NoBridge, vec![Effect::Close, Effect::Say(Said::LinkClosedCaptureSaved)])
            }
            // A stop under way ends on its own, and there is nothing open to end.
            At::Stopping(_) | At::NoBridge => (at, vec![]),
        },
        Event::StoppedItself if matches!(at, At::WaitingForFix | At::Scanning) => {
            (At::Stopping(Then::Summary), vec![Effect::StopCapture])
        }
        Event::Stopped { link_back, ended } => match at {
            At::Stopping(then) => stopped(then, link_back, ended),
            At::NoBridge
            | At::Connecting
            | At::Idle
            | At::WaitingForFix
            | At::Scanning
            | At::Summary
            | At::Updating => (at, vec![]),
        },
        Event::UpdateIncompatible if at == At::NoBridge => (At::Updating, vec![Effect::Download]),
        Event::UpdateLeftIncompatible if at == At::Updating => (At::NoBridge, vec![Effect::Close]),
        Event::Downloaded if at == At::Updating => (at, vec![Effect::RunUpdate]),
        // The watch never stopped, so it shows the device again as it is.
        Event::DownloadEnded if at == At::Updating => (At::Idle, vec![]),
        Event::UpdateEnded { link_back, ended } if at == At::Updating => {
            let closed = |said| (At::NoBridge, vec![Effect::Close, Effect::Say(said)]);
            match (link_back, ended) {
                (false, _) => closed(Said::UpdateFailed),
                (true, true) => closed(Said::LinkClosed),
                (true, false) => (At::Idle, vec![Effect::Watch]),
            }
        }
        // The watch took its link with it, and nothing else is held.
        Event::WatchFailed if matches!(at, At::Idle | At::Summary) => {
            (At::NoBridge, vec![Effect::Close, Effect::Say(Said::CaptureNotStarted)])
        }
        // The transport reconnects, so the stage holds (the module's `//!`).
        Event::LinkDropped | Event::LinkBack => (at, vec![]),
        Event::FindToConnect => find(at, true),
        Event::Surveyed { connect: Some(bridge) } if at == At::NoBridge => {
            let opening = Opening::Bluetooth { bridge: Some(bridge), may_pair: true };
            (At::Connecting, vec![Effect::Open(opening)])
        }
        Event::Launch if at == At::NoBridge => {
            let opening = Opening::Bluetooth { bridge: None, may_pair: false };
            (At::Connecting, vec![Effect::Open(opening)])
        }
        Event::SeveralAdvertising if at == At::Connecting => {
            (At::NoBridge, vec![Effect::Close, Effect::Survey { connect_one: false }])
        }
        // Nothing reconnects a link the device dropped for want of a pairing (the module's `//!`).
        Event::Forgot if matches!(at, At::Idle | At::Summary) => {
            (At::NoBridge, vec![Effect::Close])
        }
        // Each of these answers an effect of the stage it names, so it arrives nowhere else.
        Event::OpenFailed
        | Event::Announced
        | Event::GaveUp
        | Event::Started { .. }
        | Event::Refused(_)
        | Event::FixHeld
        // A stop the operator began first goes on.
        | Event::StoppedItself
        | Event::WatchFailed
        | Event::Surveyed { .. }
        | Event::SeveralAdvertising
        // A link is open or being opened, so the launch has nothing to do.
        | Event::Launch
        | Event::Downloaded
        | Event::DownloadEnded
        | Event::UpdateEnded { .. }
        | Event::UpdateIncompatible
        | Event::UpdateLeftIncompatible
        | Event::Forgot => (at, vec![]),
    }
}

/// Where a stop that leads to `then` goes once it ends, the link given back or not, and ended or
/// not.
fn stopped(then: Then, link_back: bool, ended: bool) -> (At, Vec<Effect>) {
    let closed = |said| (At::NoBridge, vec![Effect::Close, Effect::Say(said)]);
    match (link_back, ended) {
        (false, _) => closed(Said::StopFailed),
        // The transport ended during the stop, so nothing can watch: the module's `//!`.
        (true, true) => closed(Said::LinkClosedCaptureSaved),
        (true, false) => match then {
            Then::Summary => (At::Summary, vec![Effect::Watch]),
            Then::Disconnect => closed(Said::CaptureSaved),
            Then::Ended => closed(Said::LinkClosedCaptureSaved),
        },
    }
}

/// What a Device intent does at `at`.
fn device(at: At, intent: DeviceIntent) -> (At, Vec<Effect>) {
    let opening = match intent {
        DeviceIntent::Connect { bridge } => Opening::Bluetooth { bridge, may_pair: true },
        DeviceIntent::ConnectUsb => Opening::Usb,
        DeviceIntent::Simulate { nodes } => Opening::Simulated { nodes },
        DeviceIntent::Disconnect => return disconnect(at),
        DeviceIntent::FindBridges => return find(at, false),
        DeviceIntent::OpenPairing => return on_device(at, Effect::OpenPairing),
        DeviceIntent::PowerCycle { slot } => return on_device(at, Effect::PowerCycle { slot }),
        DeviceIntent::ForgetPairings => return forget(at),
        DeviceIntent::ShowSky(on) => return (at, vec![Effect::ShowSky(on)]),
        DeviceIntent::Update => return update(at),
        DeviceIntent::StopUpdate if at == At::Updating => return (at, vec![Effect::StopUpdate]),
        // Nothing to stop, and the outcome is the app's to dismiss.
        DeviceIntent::StopUpdate | DeviceIntent::DismissUpdate => return (at, vec![]),
    };
    match at {
        At::NoBridge => (At::Connecting, vec![Effect::Open(opening)]),
        // The link being opened is dropped, and the wait starts again.
        At::Connecting => (At::Connecting, vec![Effect::Close, Effect::Open(opening)]),
        At::Idle
        | At::WaitingForFix
        | At::Scanning
        | At::Stopping(_)
        | At::Summary
        | At::Updating => (at, vec![Effect::Say(Said::BridgeConnected)]),
    }
}

/// What `Update` does at `at`.
fn update(at: At) -> (At, Vec<Effect>) {
    match at {
        At::Idle | At::Summary => (At::Updating, vec![Effect::Download]),
        At::NoBridge => (at, vec![Effect::Say(Said::NeedsBridge)]),
        At::Connecting => (at, vec![Effect::Say(Said::StillConnecting)]),
        At::WaitingForFix | At::Scanning => (at, vec![Effect::Say(Said::ScanRunning)]),
        At::Stopping(_) => (at, vec![Effect::Say(Said::ScanStopping)]),
        At::Updating => (at, vec![Effect::Say(Said::Updating)]),
    }
}

/// What a survey asked for at `at` does, connecting the only device heard when `connect_one`.
fn find(at: At, connect_one: bool) -> (At, Vec<Effect>) {
    let survey = Effect::Survey { connect_one };
    match at {
        At::NoBridge => (at, vec![survey]),
        // The link being opened is dropped for the survey.
        At::Connecting => (At::NoBridge, vec![Effect::Close, survey]),
        At::Idle
        | At::WaitingForFix
        | At::Scanning
        | At::Stopping(_)
        | At::Summary
        | At::Updating => (at, vec![Effect::Say(Said::BridgeConnected)]),
    }
}

/// What an intent for the device held, `effect`, does at `at`.
fn on_device(at: At, effect: Effect) -> (At, Vec<Effect>) {
    match at {
        At::Idle | At::Summary | At::WaitingForFix | At::Scanning => (at, vec![effect]),
        At::NoBridge => (at, vec![Effect::Say(Said::NeedsBridge)]),
        At::Connecting => (at, vec![Effect::Say(Said::StillConnecting)]),
        At::Stopping(_) => (at, vec![Effect::Say(Said::ScanStopping)]),
        At::Updating => (at, vec![Effect::Say(Said::Updating)]),
    }
}

/// What `ForgetPairings` does at `at`: only between captures (the module's `//!`).
fn forget(at: At) -> (At, Vec<Effect>) {
    match at {
        At::Idle | At::Summary => (at, vec![Effect::ForgetPairings]),
        At::NoBridge => (at, vec![Effect::Say(Said::NeedsBridge)]),
        At::Connecting => (at, vec![Effect::Say(Said::StillConnecting)]),
        At::WaitingForFix | At::Scanning => (at, vec![Effect::Say(Said::ScanRunning)]),
        At::Stopping(_) => (at, vec![Effect::Say(Said::ScanStopping)]),
        At::Updating => (at, vec![Effect::Say(Said::Updating)]),
    }
}

/// What `Disconnect` does at `at`.
fn disconnect(at: At) -> (At, Vec<Effect>) {
    match at {
        At::NoBridge => (at, vec![]),
        At::Connecting | At::Idle | At::Summary => (At::NoBridge, vec![Effect::Close]),
        At::WaitingForFix | At::Scanning => {
            (At::Stopping(Then::Disconnect), vec![Effect::StopCapture])
        }
        // Why the stop began holds, unless it was only for the summary.
        At::Stopping(then) => {
            let then = match then {
                Then::Summary => Then::Disconnect,
                Then::Disconnect | Then::Ended => then,
            };
            (At::Stopping(then), vec![])
        }
        // The operator stops the update first: the module's `//!`.
        At::Updating => (at, vec![Effect::Say(Said::Updating)]),
    }
}

/// What a Scan intent does at `at`.
fn scan(at: At, intent: ScanIntent) -> (At, Vec<Effect>) {
    match intent {
        ScanIntent::Start { bluetooth, utc_offset_s } => match at {
            At::Idle | At::Summary => (at, vec![Effect::StartCapture { bluetooth, utc_offset_s }]),
            At::NoBridge => (at, vec![Effect::Say(Said::NeedsBridge)]),
            At::Connecting => (at, vec![Effect::Say(Said::StillConnecting)]),
            At::WaitingForFix | At::Scanning => (at, vec![Effect::Say(Said::ScanRunning)]),
            At::Stopping(_) => (at, vec![Effect::Say(Said::ScanStopping)]),
            At::Updating => (at, vec![Effect::Say(Said::Updating)]),
        },
        // The capture may refuse, so the stage waits for its view: the module's `//!`.
        ScanIntent::StartWithoutFix if at == At::WaitingForFix => (at, vec![Effect::SkipFixWait]),
        ScanIntent::Stop if matches!(at, At::WaitingForFix | At::Scanning) => {
            (At::Stopping(Then::Summary), vec![Effect::StopCapture])
        }
        ScanIntent::DismissSummary if at == At::Summary => (At::Idle, vec![]),
        // Nothing to skip, stop or dismiss.
        ScanIntent::StartWithoutFix | ScanIntent::Stop | ScanIntent::DismissSummary => (at, vec![]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Event {
        Event::Intent(Intent::Scan(ScanIntent::Start { bluetooth: false, utc_offset_s: 0 }))
    }

    #[test]
    fn flow_ignores_start_when_no_bridge_is_connected() {
        let (at, effects) = step(At::NoBridge, start());
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Say(Said::NeedsBridge)]);
    }

    #[test]
    fn flow_returns_to_no_bridge_when_ready_wait_fails() {
        let (at, effects) = step(At::Connecting, Event::GaveUp);
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close]);
    }

    #[test]
    fn flow_keeps_scanning_when_link_drops() {
        let (at, effects) = step(At::Scanning, Event::LinkDropped);
        assert_eq!((at, effects), (At::Scanning, vec![]));
        let (at, effects) = step(At::Scanning, Event::LinkBack);
        assert_eq!((at, effects), (At::Scanning, vec![]));
    }

    #[test]
    fn flow_starts_capture_when_start_comes_in_idle_or_summary() {
        for at in [At::Idle, At::Summary] {
            let (stays, effects) = step(at, start());
            assert_eq!(stays, at);
            let asked = Effect::StartCapture { bluetooth: false, utc_offset_s: 0 };
            assert_eq!(effects, vec![asked]);
        }
    }

    #[test]
    fn flow_stops_capture_then_disconnects_when_disconnect_comes_while_scanning() {
        let disconnect = Event::Intent(Intent::Device(DeviceIntent::Disconnect));
        let (at, effects) = step(At::Scanning, disconnect);
        assert_eq!((at, effects), (At::Stopping(Then::Disconnect), vec![Effect::StopCapture]));
        let (at, effects) = step(at, Event::Stopped { link_back: true, ended: false });
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::CaptureSaved)]);
    }

    #[test]
    fn flow_disconnects_after_stop_when_disconnect_comes_while_stopping() {
        let disconnect = Event::Intent(Intent::Device(DeviceIntent::Disconnect));
        let (at, effects) = step(At::Stopping(Then::Summary), disconnect);
        assert_eq!((at, effects), (At::Stopping(Then::Disconnect), vec![]));
    }

    #[test]
    fn flow_returns_to_watch_when_store_refuses_capture() {
        let (at, effects) = step(At::Summary, Event::Refused(Refusal::Store));
        assert_eq!((at, effects), (At::Idle, vec![Effect::Watch]));
    }

    #[test]
    fn flow_stops_capture_when_transport_ends_while_scanning() {
        let (at, effects) = step(At::Scanning, Event::Ended);
        assert_eq!((at, effects), (At::Stopping(Then::Ended), vec![Effect::StopCapture]));
        let (at, effects) = step(at, Event::Stopped { link_back: true, ended: false });
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::LinkClosedCaptureSaved)]);
    }

    #[test]
    fn flow_reaches_summary_over_a_watch_when_capture_stops_itself() {
        for at in [At::WaitingForFix, At::Scanning] {
            let (at, effects) = step(at, Event::StoppedItself);
            assert_eq!((at, effects), (At::Stopping(Then::Summary), vec![Effect::StopCapture]));
            let (at, effects) = step(at, Event::Stopped { link_back: true, ended: false });
            assert_eq!((at, effects), (At::Summary, vec![Effect::Watch]));
        }
    }

    #[test]
    fn flow_disconnects_after_stop_when_disconnect_comes_while_capture_stops_itself() {
        let (at, _) = step(At::Scanning, Event::StoppedItself);
        let (at, effects) = step(at, device(DeviceIntent::Disconnect));
        assert_eq!((at, effects), (At::Stopping(Then::Disconnect), vec![]));
        let (at, effects) = step(at, Event::Stopped { link_back: true, ended: false });
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::CaptureSaved)]);
    }

    #[test]
    fn flow_says_capture_saved_when_link_ends_while_capture_stops_itself() {
        let (at, _) = step(At::Scanning, Event::StoppedItself);
        let (at, effects) = step(at, Event::Stopped { link_back: true, ended: true });
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::LinkClosedCaptureSaved)]);
    }

    #[test]
    fn flow_ignores_capture_stopping_itself_when_a_stop_is_under_way() {
        for then in [Then::Summary, Then::Disconnect, Then::Ended] {
            let (at, effects) = step(At::Stopping(then), Event::StoppedItself);
            assert_eq!((at, effects), (At::Stopping(then), vec![]));
        }
    }

    #[test]
    fn flow_holds_fix_wait_when_start_without_fix_is_asked() {
        let skip = Event::Intent(Intent::Scan(ScanIntent::StartWithoutFix));
        let (at, effects) = step(At::WaitingForFix, skip);
        assert_eq!((at, effects), (At::WaitingForFix, vec![Effect::SkipFixWait]));
        // The capture's view stopping its wait moves the stage.
        let (at, effects) = step(at, Event::FixHeld);
        assert_eq!((at, effects), (At::Scanning, vec![]));
    }

    #[test]
    fn flow_says_capture_saved_when_link_ends_during_stop() {
        let ended = Event::Stopped { link_back: true, ended: true };
        let (at, effects) = step(At::Stopping(Then::Summary), ended);
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::LinkClosedCaptureSaved)]);
    }

    #[test]
    fn flow_says_capture_saved_when_link_ends_in_summary() {
        let (at, effects) = step(At::Summary, Event::Ended);
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::LinkClosedCaptureSaved)]);
    }

    #[test]
    fn flow_keeps_link_closed_when_disconnect_comes_while_stop_for_end_runs() {
        let disconnect = Event::Intent(Intent::Device(DeviceIntent::Disconnect));
        let (at, effects) = step(At::Stopping(Then::Ended), disconnect);
        assert_eq!((at, effects), (At::Stopping(Then::Ended), vec![]));
    }

    #[test]
    fn flow_returns_to_no_bridge_when_watch_fails_at_start() {
        for at in [At::Idle, At::Summary] {
            let (at, effects) = step(at, Event::WatchFailed);
            assert_eq!(at, At::NoBridge);
            assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::CaptureNotStarted)]);
        }
    }

    fn device(intent: DeviceIntent) -> Event {
        Event::Intent(Intent::Device(intent))
    }

    #[test]
    fn flow_surveys_when_find_bridges_comes_with_no_bridge() {
        let (at, effects) = step(At::NoBridge, device(DeviceIntent::FindBridges));
        assert_eq!((at, effects), (At::NoBridge, vec![Effect::Survey { connect_one: false }]));
    }

    #[test]
    fn flow_drops_link_and_surveys_when_find_bridges_comes_while_connecting() {
        let (at, effects) = step(At::Connecting, device(DeviceIntent::FindBridges));
        let survey = Effect::Survey { connect_one: false };
        assert_eq!((at, effects), (At::NoBridge, vec![Effect::Close, survey]));
    }

    #[test]
    fn flow_says_bridge_connected_when_find_bridges_comes_later() {
        for at in [At::Idle, At::Scanning, At::Stopping(Then::Summary), At::Summary] {
            let (stays, effects) = step(at, device(DeviceIntent::FindBridges));
            assert_eq!((stays, effects), (at, vec![Effect::Say(Said::BridgeConnected)]));
        }
    }

    #[test]
    fn flow_surveys_to_connect_when_connect_names_nothing_and_nothing_is_remembered() {
        let (at, effects) = step(At::NoBridge, Event::FindToConnect);
        assert_eq!((at, effects), (At::NoBridge, vec![Effect::Survey { connect_one: true }]));
        let (at, effects) = step(At::Connecting, Event::FindToConnect);
        let survey = Effect::Survey { connect_one: true };
        assert_eq!((at, effects), (At::NoBridge, vec![Effect::Close, survey]));
        let (at, effects) = step(At::Idle, Event::FindToConnect);
        assert_eq!((at, effects), (At::Idle, vec![Effect::Say(Said::BridgeConnected)]));
    }

    #[test]
    fn flow_opens_bluetooth_that_may_pair_when_survey_connects_one() {
        let heard = Event::Surveyed { connect: Some("96:C4".to_owned()) };
        let (at, effects) = step(At::NoBridge, heard);
        let opening = Opening::Bluetooth { bridge: Some("96:C4".to_owned()), may_pair: true };
        assert_eq!((at, effects), (At::Connecting, vec![Effect::Open(opening)]));
    }

    #[test]
    fn flow_opens_bluetooth_that_may_pair_when_operator_connects() {
        for bridge in [None, Some("96:C4".to_owned())] {
            let connect = device(DeviceIntent::Connect { bridge: bridge.clone() });
            let (at, effects) = step(At::NoBridge, connect);
            let opening = Opening::Bluetooth { bridge, may_pair: true };
            assert_eq!((at, effects), (At::Connecting, vec![Effect::Open(opening)]));
        }
    }

    #[test]
    fn flow_opens_bluetooth_that_may_not_pair_when_launched() {
        // A phone that forgot the device shows no pairing request the operator did not ask for.
        let (at, effects) = step(At::NoBridge, Event::Launch);
        let opening = Opening::Bluetooth { bridge: None, may_pair: false };
        assert_eq!((at, effects), (At::Connecting, vec![Effect::Open(opening)]));
    }

    #[test]
    fn flow_ignores_launch_when_a_link_is_open() {
        let all = [
            At::Connecting,
            At::Idle,
            At::WaitingForFix,
            At::Scanning,
            At::Stopping(Then::Summary),
            At::Summary,
        ];
        for at in all {
            assert_eq!(step(at, Event::Launch), (at, vec![]), "{at:?}");
        }
    }

    #[test]
    fn flow_ignores_survey_when_it_names_no_bridge_or_the_stage_moved_on() {
        let (at, effects) = step(At::NoBridge, Event::Surveyed { connect: None });
        assert_eq!((at, effects), (At::NoBridge, vec![]));
        let heard = Event::Surveyed { connect: Some("96:C4".to_owned()) };
        let (at, effects) = step(At::Connecting, heard);
        assert_eq!((at, effects), (At::Connecting, vec![]));
    }

    #[test]
    fn flow_closes_and_fills_picker_when_several_bridges_advertise_while_connecting() {
        let (at, effects) = step(At::Connecting, Event::SeveralAdvertising);
        let survey = Effect::Survey { connect_one: false };
        assert_eq!((at, effects), (At::NoBridge, vec![Effect::Close, survey]));
        let (at, effects) = step(At::Idle, Event::SeveralAdvertising);
        assert_eq!((at, effects), (At::Idle, vec![]));
    }

    #[test]
    fn flow_sends_to_device_when_pairing_or_power_cycle_comes_with_a_device_held() {
        for at in [At::Idle, At::Summary, At::WaitingForFix, At::Scanning] {
            let (stays, effects) = step(at, device(DeviceIntent::OpenPairing));
            assert_eq!((stays, effects), (at, vec![Effect::OpenPairing]));
            let (stays, effects) = step(at, device(DeviceIntent::PowerCycle { slot: 7 }));
            assert_eq!((stays, effects), (at, vec![Effect::PowerCycle { slot: 7 }]));
        }
    }

    #[test]
    fn flow_refuses_pairing_and_power_cycle_when_no_device_is_held() {
        let cases = [
            (At::NoBridge, Said::NeedsBridge),
            (At::Connecting, Said::StillConnecting),
            (At::Stopping(Then::Summary), Said::ScanStopping),
        ];
        for (at, said) in cases {
            for intent in [DeviceIntent::OpenPairing, DeviceIntent::PowerCycle { slot: 0 }] {
                let (stays, effects) = step(at, device(intent));
                assert_eq!((stays, effects), (at, vec![Effect::Say(said)]));
            }
        }
    }

    #[test]
    fn flow_forget_sends_to_device_when_idle_or_summary() {
        for at in [At::Idle, At::Summary] {
            let (stays, effects) = step(at, device(DeviceIntent::ForgetPairings));
            assert_eq!((stays, effects), (at, vec![Effect::ForgetPairings]), "{at:?}");
        }
    }

    #[test]
    fn flow_forget_refuses_with_a_notice_when_stage_allows_no_forget() {
        let cases = [
            (At::NoBridge, Said::NeedsBridge),
            (At::Connecting, Said::StillConnecting),
            // Over Bluetooth the clear would end the capture's link.
            (At::WaitingForFix, Said::ScanRunning),
            (At::Scanning, Said::ScanRunning),
            (At::Stopping(Then::Summary), Said::ScanStopping),
            (At::Updating, Said::Updating),
        ];
        for (at, said) in cases {
            let (stays, effects) = step(at, device(DeviceIntent::ForgetPairings));
            assert_eq!((stays, effects), (at, vec![Effect::Say(said)]), "{at:?}");
        }
    }

    #[test]
    fn flow_forget_closes_to_no_bridge_when_device_drops_link_after_forget() {
        for at in [At::Idle, At::Summary] {
            let (at, effects) = step(at, Event::Forgot);
            assert_eq!((at, effects), (At::NoBridge, vec![Effect::Close]));
        }
    }

    #[test]
    fn flow_forget_ignores_drop_when_not_idle_or_summary() {
        let all = [
            At::NoBridge,
            At::Connecting,
            At::WaitingForFix,
            At::Scanning,
            At::Stopping(Then::Summary),
            At::Updating,
        ];
        for at in all {
            assert_eq!(step(at, Event::Forgot), (at, vec![]), "{at:?}");
        }
    }

    #[test]
    fn flow_shows_sky_when_asked_anywhere() {
        for at in [At::NoBridge, At::Connecting, At::Idle, At::Scanning, At::Stopping(Then::Ended)]
        {
            let (stays, effects) = step(at, device(DeviceIntent::ShowSky(true)));
            assert_eq!((stays, effects), (at, vec![Effect::ShowSky(true)]));
        }
    }

    #[test]
    fn flow_opens_usb_when_connect_usb_comes_with_no_device_connected() {
        let opening = Effect::Open(Opening::Usb);
        let (at, effects) = step(At::NoBridge, device(DeviceIntent::ConnectUsb));
        assert_eq!((at, effects), (At::Connecting, vec![opening.clone()]));
        let (at, effects) = step(At::Connecting, device(DeviceIntent::ConnectUsb));
        assert_eq!((at, effects), (At::Connecting, vec![Effect::Close, opening]));
    }

    #[test]
    fn flow_refuses_usb_when_a_device_is_connected() {
        for at in
            [At::Idle, At::WaitingForFix, At::Scanning, At::Stopping(Then::Summary), At::Summary]
        {
            let (stays, effects) = step(at, device(DeviceIntent::ConnectUsb));
            assert_eq!((stays, effects), (at, vec![Effect::Say(Said::BridgeConnected)]));
        }
    }

    #[test]
    fn flow_reopens_link_when_connect_comes_while_connecting() {
        let connect = Event::Intent(Intent::Device(DeviceIntent::Simulate { nodes: 3 }));
        let (at, effects) = step(At::Connecting, connect);
        assert_eq!(at, At::Connecting);
        let opening = Effect::Open(Opening::Simulated { nodes: 3 });
        assert_eq!(effects, vec![Effect::Close, opening]);
    }

    /// Every stage but `Updating`.
    const NOT_UPDATING: [At; 7] = [
        At::NoBridge,
        At::Connecting,
        At::Idle,
        At::WaitingForFix,
        At::Scanning,
        At::Stopping(Then::Summary),
        At::Summary,
    ];

    #[test]
    fn flow_update_downloads_when_update_comes_in_idle_or_summary() {
        for at in [At::Idle, At::Summary] {
            let (at, effects) = step(at, device(DeviceIntent::Update));
            assert_eq!((at, effects), (At::Updating, vec![Effect::Download]));
        }
    }

    #[test]
    fn flow_update_refuses_with_a_notice_when_stage_allows_no_update() {
        let cases = [
            (At::NoBridge, Said::NeedsBridge),
            (At::Connecting, Said::StillConnecting),
            (At::WaitingForFix, Said::ScanRunning),
            (At::Scanning, Said::ScanRunning),
            (At::Stopping(Then::Summary), Said::ScanStopping),
            (At::Updating, Said::Updating),
        ];
        for (at, said) in cases {
            let (stays, effects) = step(at, device(DeviceIntent::Update));
            assert_eq!((stays, effects), (at, vec![Effect::Say(said)]), "{at:?}");
        }
    }

    #[test]
    fn flow_update_runs_when_download_succeeds() {
        let (at, effects) = step(At::Updating, Event::Downloaded);
        assert_eq!((at, effects), (At::Updating, vec![Effect::RunUpdate]));
    }

    #[test]
    fn flow_update_returns_to_idle_without_a_new_watch_when_download_ends() {
        // The watch never stopped, so nothing starts one.
        let (at, effects) = step(At::Updating, Event::DownloadEnded);
        assert_eq!((at, effects), (At::Idle, vec![]));
    }

    #[test]
    fn flow_update_watches_again_when_update_ends_with_link_back() {
        let ended = Event::UpdateEnded { link_back: true, ended: false };
        assert_eq!(step(At::Updating, ended), (At::Idle, vec![Effect::Watch]));
    }

    #[test]
    fn flow_update_closes_when_link_given_back_has_ended() {
        let ended = Event::UpdateEnded { link_back: true, ended: true };
        let (at, effects) = step(At::Updating, ended);
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::LinkClosed)]);
    }

    #[test]
    fn flow_update_closes_and_says_it_failed_when_task_panicked() {
        for ended in [false, true] {
            let (at, effects) = step(At::Updating, Event::UpdateEnded { link_back: false, ended });
            assert_eq!(at, At::NoBridge);
            assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::UpdateFailed)]);
        }
    }

    #[test]
    fn flow_update_asks_task_to_stop_when_stop_update_comes_while_updating() {
        let (at, effects) = step(At::Updating, device(DeviceIntent::StopUpdate));
        assert_eq!((at, effects), (At::Updating, vec![Effect::StopUpdate]));
    }

    #[test]
    fn flow_update_ignores_stop_update_when_no_update_runs() {
        for at in NOT_UPDATING {
            assert_eq!(step(at, device(DeviceIntent::StopUpdate)), (at, vec![]), "{at:?}");
        }
    }

    #[test]
    fn flow_update_ignores_dismiss_update_when_anywhere() {
        for at in NOT_UPDATING.into_iter().chain([At::Updating]) {
            assert_eq!(step(at, device(DeviceIntent::DismissUpdate)), (at, vec![]), "{at:?}");
        }
    }

    #[test]
    fn flow_update_closes_when_transport_ends_during_download() {
        let (at, effects) = step(At::Updating, Event::Ended);
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::LinkClosed)]);
    }

    #[test]
    fn flow_update_refuses_what_would_disturb_it_when_updating() {
        let refused = [
            device(DeviceIntent::Disconnect),
            device(DeviceIntent::OpenPairing),
            device(DeviceIntent::PowerCycle { slot: 3 }),
            device(DeviceIntent::ForgetPairings),
            start(),
        ];
        for intent in refused {
            let (at, effects) = step(At::Updating, intent.clone());
            assert_eq!(
                (at, effects),
                (At::Updating, vec![Effect::Say(Said::Updating)]),
                "{intent:?}"
            );
        }
    }

    #[test]
    fn flow_update_says_bridge_connected_when_another_link_is_asked_for_while_updating() {
        let asked = [
            device(DeviceIntent::Connect { bridge: None }),
            device(DeviceIntent::ConnectUsb),
            device(DeviceIntent::Simulate { nodes: 3 }),
            device(DeviceIntent::FindBridges),
            Event::FindToConnect,
        ];
        for intent in asked {
            let (at, effects) = step(At::Updating, intent.clone());
            let said = vec![Effect::Say(Said::BridgeConnected)];
            assert_eq!((at, effects), (At::Updating, said), "{intent:?}");
        }
    }

    #[test]
    fn flow_update_keeps_updating_when_link_drops_or_scan_intents_come() {
        let events = [
            Event::LinkDropped,
            Event::LinkBack,
            Event::Launch,
            Event::Stopped { link_back: true, ended: false },
            Event::Intent(Intent::Scan(ScanIntent::Stop)),
            Event::Intent(Intent::Scan(ScanIntent::StartWithoutFix)),
            Event::Intent(Intent::Scan(ScanIntent::DismissSummary)),
        ];
        for event in events {
            assert_eq!(step(At::Updating, event.clone()), (At::Updating, vec![]), "{event:?}");
        }
    }

    #[test]
    fn flow_update_ignores_update_events_when_not_updating() {
        let events = [
            Event::Downloaded,
            Event::DownloadEnded,
            Event::UpdateEnded { link_back: true, ended: false },
            Event::UpdateEnded { link_back: false, ended: false },
            Event::UpdateLeftIncompatible,
        ];
        for at in NOT_UPDATING {
            for event in events.clone() {
                assert_eq!(step(at, event.clone()), (at, vec![]), "{at:?} {event:?}");
            }
        }
    }

    #[test]
    fn flow_update_starts_from_no_bridge_when_device_is_incompatible() {
        let (at, effects) = step(At::NoBridge, Event::UpdateIncompatible);
        assert_eq!((at, effects), (At::Updating, vec![Effect::Download]));
    }

    #[test]
    fn flow_update_ignores_incompatible_update_when_not_at_no_bridge() {
        for at in NOT_UPDATING.into_iter().chain([At::Updating]).filter(|at| *at != At::NoBridge) {
            assert_eq!(step(at, Event::UpdateIncompatible), (at, vec![]), "{at:?}");
        }
    }

    #[test]
    fn flow_update_closes_to_no_bridge_when_device_is_left_incompatible() {
        // No notice: the outcome and the problem say why.
        let (at, effects) = step(At::Updating, Event::UpdateLeftIncompatible);
        assert_eq!((at, effects), (At::NoBridge, vec![Effect::Close]));
    }
}
