//! Where the app is, and what moves it: a stage and an event in, a stage and effects out.
//!
//! ```text
//! NoBridge -> Connecting -> Idle -> WaitingForFix -> Scanning -> Stopping -> Summary -> Idle
//! Idle | Summary -> Updating -> Idle
//! NoBridge (incompatible device) -> Updating -> Idle | NoBridge
//! NoBridge -> WaitingForFix -> Scanning -> Stopping -> Summary -> NoBridge   (no device)
//! ```
//!
//! **Pure.** [`step`] reads no clock, holds no link and spawns nothing, so every rule here is
//! tested as a function. `crate::app` runs the effects, and feeds back what they came to (a link
//! that did not open, a capture started or refused, a stop's end) as events of their own.
//!
//! **No capture file exists before `Start`.** `Idle` and `Summary` hold a watch, which has no
//! store; only [`Effect::StartCapture`] makes one.
//!
//! **`Start` at `NoBridge` starts a capture with no device**, from the phone's own radios. [`Rig`]
//! says which kind a capture is, from its start to its summary, and it never changes: a device is
//! never attached to a running capture, so the row of a file that says where its sightings come
//! from holds for all of it. Until the stop ends, anything that would open a link or survey for
//! one is refused with a notice, and the app's own connect at launch is ignored. `Disconnect` has
//! nothing to close, so it leaves the capture running. Its stop leads to a summary with no watch,
//! where every device intent acts as at `NoBridge`, and which is dismissed to `NoBridge`. `Start`
//! at `Connecting` is refused rather than started without the device: the operator asked for one,
//! and the link may be a moment away.
//!
//! **A stop says what came of the link** ([`LinkAfter`]). A capture with no device gives none
//! back, which is no failure; a capture task that panicked gives none back either, which is.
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
//! **Where the platform has a device picker, `crate::app` runs that for each survey**, and the
//! device picked connects as one a survey to connect heard. A `Connect` to a device whose pairing
//! is gone is then a pick too ([`Event::PairAgain`]), since no connect pairs there, and it drops a
//! link being opened as a survey does.
//!
//! **One link at a time.** With a device connected, another link is refused with a notice, so a
//! capture never changes link mid-run. One still being opened is dropped for the next.
//!
//! **Only the operator's Connect may pair.** `Connect`, and the survey it starts, open a Bluetooth
//! link that may let the phone pair. The app's own connect at launch ([`Event::Launch`]) opens one
//! that may not, so a phone that forgot the device shows no pairing request nobody asked for
//! (`wartui_bridge::ble`, § "Only the operator's Connect pairs"). It never opens a device picker.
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
//! pairing the device still keeps, its window closed. Android offers an app no public way to remove
//! its own pairing, so the operator forgets the device in Bluetooth settings, then connects and
//! pairs inside the window the clear left open, which stays open until a phone or computer pairs.
//! Where the platform has a device picker, the operator's Connect picks it again inside that window
//! instead.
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
    /// No link is open, and no capture runs.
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
    /// The stopped capture's report: over a watch again, or over nothing when the capture had no
    /// device.
    Summary,
    /// An update downloads its images, then runs over the link the watch held.
    Updating,
}

/// What a capture runs on, from its start to its summary (the module's `//!`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rig {
    /// A device, over the link held.
    Device,
    /// No device: the phone's own radios alone.
    PhoneOnly,
}

/// The flow's state: a [`Stage`], what its capture runs on, and while stopping, what follows the
/// stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum At {
    NoBridge,
    Connecting,
    Idle,
    WaitingForFix(Rig),
    Scanning(Rig),
    Stopping(Then),
    Summary(Rig),
    Updating,
}

impl At {
    /// The stage a phone is shown.
    pub(crate) const fn stage(self) -> Stage {
        match self {
            Self::NoBridge => Stage::NoBridge,
            Self::Connecting => Stage::Connecting,
            Self::Idle => Stage::Idle,
            Self::WaitingForFix(_) => Stage::WaitingForFix,
            Self::Scanning(_) => Stage::Scanning,
            Self::Stopping(_) => Stage::Stopping,
            Self::Summary(_) => Stage::Summary,
            Self::Updating => Stage::Updating,
        }
    }

    /// Whether nothing is linked and no capture runs, so a link may open or a survey run.
    pub(crate) const fn unlinked(self) -> bool {
        matches!(self, Self::NoBridge | Self::Summary(Rig::PhoneOnly))
    }

    /// Whether a capture with no device runs or stops, so nothing may open a link.
    pub(crate) const fn phone_only_runs(self) -> bool {
        matches!(
            self,
            Self::WaitingForFix(Rig::PhoneOnly)
                | Self::Scanning(Rig::PhoneOnly)
                | Self::Stopping(Then::Summary(Rig::PhoneOnly))
        )
    }
}

/// What follows a stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Then {
    /// The summary, over a watch when the capture had a device: the operator stopped the scan, or
    /// the capture ended itself.
    Summary(Rig),
    /// `NoBridge`: the operator disconnected.
    Disconnect,
    /// `NoBridge`: the transport ended.
    Ended,
}

/// What a capture's stop left of its link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkAfter {
    /// Given back, open.
    Open,
    /// Given back, but its transport has ended.
    Ended,
    /// There was none: the capture had no device.
    Never,
    /// Lost, since a capture task panicked. The capture may not have saved completely.
    Lost,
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
    /// The stop ended, with this left of the link.
    Stopped(LinkAfter),
    /// The watch failed to stop at Start, and its link went with it.
    WatchFailed,
    /// A `Connect` with no device named and none remembered.
    FindToConnect,
    /// A `Connect` to the device ending in `octets`, whose pairing is gone, where the platform has
    /// a device picker.
    PairAgain { octets: [u8; 2] },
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
    /// Start a capture on `rig`: on the watch's link, once the watch stops, or with no device,
    /// once any survey ends.
    StartCapture { rig: Rig, bluetooth: bool, utc_offset_s: i32 },
    /// End the capture's wait for a fix.
    SkipFixWait,
    /// Stop the capture, and report when it has.
    StopCapture,
    /// Survey for the devices nearby, and with `connect_one`, connect the only one heard.
    Survey { connect_one: bool },
    /// Pick the device ending in `octets` again, whose pairing is gone, in the platform's picker.
    PairAgain { octets: [u8; 2] },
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
    /// `OpenPairing`, `PowerCycle`, `ForgetPairings` or `Update`, with no bridge.
    NeedsBridge,
    /// Start, `OpenPairing`, `PowerCycle`, `ForgetPairings` or `Update`, before the bridge has
    /// answered.
    StillConnecting,
    /// `Connect`, `ConnectUsb`, `Simulate` or `FindBridges`, with a bridge already connected.
    BridgeConnected,
    /// `Connect`, `ConnectUsb`, `Simulate` or `FindBridges`, while a capture with no device runs or
    /// stops.
    StopScanFirst,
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
        Event::Started { waits_for_fix } => match starts(at) {
            Some(rig) if waits_for_fix => (At::WaitingForFix(rig), vec![]),
            Some(rig) => (At::Scanning(rig), vec![]),
            None => (at, vec![]),
        },
        Event::Refused(refusal) => match (starts(at), refusal) {
            (Some(Rig::Device), Refusal::Store) => (At::Idle, vec![Effect::Watch]),
            (Some(Rig::Device), Refusal::Incompatible) => (At::NoBridge, vec![Effect::Close]),
            // Nothing is held, so there is nothing to watch or close.
            (Some(Rig::PhoneOnly), Refusal::Store | Refusal::Incompatible) => {
                (At::NoBridge, vec![])
            }
            (None, Refusal::Store | Refusal::Incompatible) => (at, vec![]),
        },
        Event::FixHeld => match at {
            At::WaitingForFix(rig) => (At::Scanning(rig), vec![]),
            At::NoBridge
            | At::Connecting
            | At::Idle
            | At::Scanning(_)
            | At::Stopping(_)
            | At::Summary(_)
            | At::Updating => (at, vec![]),
        },
        Event::Ended => match at {
            At::WaitingForFix(Rig::Device) | At::Scanning(Rig::Device) => {
                (At::Stopping(Then::Ended), vec![Effect::StopCapture])
            }
            // No transport to end: the capture itself did, and its stop says whether it saved.
            At::WaitingForFix(Rig::PhoneOnly) | At::Scanning(Rig::PhoneOnly) => {
                (At::Stopping(Then::Summary(Rig::PhoneOnly)), vec![Effect::StopCapture])
            }
            // An update's download still has the watch, which ended. The task holds the link once
            // it runs, and reports its end itself.
            At::Connecting | At::Idle | At::Updating => {
                (At::NoBridge, vec![Effect::Close, Effect::Say(Said::LinkClosed)])
            }
            // The summary's capture was saved before the link ended.
            At::Summary(Rig::Device) => {
                (At::NoBridge, vec![Effect::Close, Effect::Say(Said::LinkClosedCaptureSaved)])
            }
            // A stop under way ends on its own, and there is nothing open to end.
            At::Stopping(_) | At::NoBridge | At::Summary(Rig::PhoneOnly) => (at, vec![]),
        },
        Event::StoppedItself => stop(at),
        Event::Stopped(link) => match at {
            At::Stopping(then) => stopped(then, link),
            At::NoBridge
            | At::Connecting
            | At::Idle
            | At::WaitingForFix(_)
            | At::Scanning(_)
            | At::Summary(_)
            | At::Updating => (at, vec![]),
        },
        Event::UpdateIncompatible if at.unlinked() => (At::Updating, vec![Effect::Download]),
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
        Event::WatchFailed if matches!(at, At::Idle | At::Summary(Rig::Device)) => {
            (At::NoBridge, vec![Effect::Close, Effect::Say(Said::CaptureNotStarted)])
        }
        // The transport reconnects, so the stage holds (the module's `//!`).
        Event::LinkDropped | Event::LinkBack => (at, vec![]),
        Event::FindToConnect => find(at, Effect::Survey { connect_one: true }),
        Event::PairAgain { octets } => find(at, Effect::PairAgain { octets }),
        Event::Surveyed { connect: Some(bridge) } if at.unlinked() => {
            let opening = Opening::Bluetooth { bridge: Some(bridge), may_pair: true };
            (At::Connecting, vec![Effect::Open(opening)])
        }
        Event::Launch if at.unlinked() => {
            let opening = Opening::Bluetooth { bridge: None, may_pair: false };
            (At::Connecting, vec![Effect::Open(opening)])
        }
        Event::SeveralAdvertising if at == At::Connecting => {
            (At::NoBridge, vec![Effect::Close, Effect::Survey { connect_one: false }])
        }
        // Nothing reconnects a link the device dropped for want of a pairing (the module's `//!`).
        Event::Forgot if matches!(at, At::Idle | At::Summary(Rig::Device)) => {
            (At::NoBridge, vec![Effect::Close])
        }
        // Each of these answers an effect of the stage it names, so it arrives nowhere else.
        Event::OpenFailed
        | Event::Announced
        | Event::GaveUp
        | Event::WatchFailed
        | Event::Surveyed { .. }
        | Event::SeveralAdvertising
        // A link is open or being opened, or a capture runs with no device, so the launch has
        // nothing to do.
        | Event::Launch
        | Event::Downloaded
        | Event::DownloadEnded
        | Event::UpdateEnded { .. }
        | Event::UpdateIncompatible
        | Event::UpdateLeftIncompatible
        | Event::Forgot => (at, vec![]),
    }
}

/// What a capture started at `at` runs on, or `None` where none starts.
const fn starts(at: At) -> Option<Rig> {
    match at {
        At::Idle => Some(Rig::Device),
        At::NoBridge => Some(Rig::PhoneOnly),
        At::Summary(rig) => Some(rig),
        At::Connecting
        | At::WaitingForFix(_)
        | At::Scanning(_)
        | At::Stopping(_)
        | At::Updating => None,
    }
}

/// Stop the capture running at `at` for its summary, or nothing where none runs. A stop under way
/// goes on as it began.
fn stop(at: At) -> (At, Vec<Effect>) {
    match at {
        At::WaitingForFix(rig) | At::Scanning(rig) => {
            (At::Stopping(Then::Summary(rig)), vec![Effect::StopCapture])
        }
        At::NoBridge
        | At::Connecting
        | At::Idle
        | At::Stopping(_)
        | At::Summary(_)
        | At::Updating => (at, vec![]),
    }
}

/// Where a stop that leads to `then` goes once it ends, with `link` left of its link.
fn stopped(then: Then, link: LinkAfter) -> (At, Vec<Effect>) {
    let closed = |said| (At::NoBridge, vec![Effect::Close, Effect::Say(said)]);
    match (then, link) {
        (_, LinkAfter::Lost) => closed(Said::StopFailed),
        // Nothing to watch, and nothing failed: the module's `//!`.
        (Then::Summary(Rig::PhoneOnly), _) => (At::Summary(Rig::PhoneOnly), vec![]),
        // The transport ended during the stop, so nothing can watch: the module's `//!`.
        (_, LinkAfter::Ended | LinkAfter::Never) | (Then::Ended, LinkAfter::Open) => {
            closed(Said::LinkClosedCaptureSaved)
        }
        (Then::Summary(Rig::Device), LinkAfter::Open) => {
            (At::Summary(Rig::Device), vec![Effect::Watch])
        }
        (Then::Disconnect, LinkAfter::Open) => closed(Said::CaptureSaved),
    }
}

/// The notice when a link or a survey is asked for at `at`, where neither may run: a capture with
/// no device is under way, or a device is connected.
const fn link_refused(at: At) -> Said {
    if at.phone_only_runs() { Said::StopScanFirst } else { Said::BridgeConnected }
}

/// What a Device intent does at `at`.
fn device(at: At, intent: DeviceIntent) -> (At, Vec<Effect>) {
    let opening = match intent {
        DeviceIntent::Connect { bridge } => Opening::Bluetooth { bridge, may_pair: true },
        DeviceIntent::ConnectUsb => Opening::Usb,
        DeviceIntent::Simulate { nodes } => Opening::Simulated { nodes },
        DeviceIntent::Disconnect => return disconnect(at),
        DeviceIntent::FindBridges => return find(at, Effect::Survey { connect_one: false }),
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
        At::NoBridge | At::Summary(Rig::PhoneOnly) => (At::Connecting, vec![Effect::Open(opening)]),
        // The link being opened is dropped, and the wait starts again.
        At::Connecting => (At::Connecting, vec![Effect::Close, Effect::Open(opening)]),
        At::Idle
        | At::WaitingForFix(_)
        | At::Scanning(_)
        | At::Stopping(_)
        | At::Summary(Rig::Device)
        | At::Updating => (at, vec![Effect::Say(link_refused(at))]),
    }
}

/// What `Update` does at `at`.
fn update(at: At) -> (At, Vec<Effect>) {
    match at {
        At::Idle | At::Summary(Rig::Device) => (At::Updating, vec![Effect::Download]),
        At::NoBridge | At::Summary(Rig::PhoneOnly) => (at, vec![Effect::Say(Said::NeedsBridge)]),
        At::Connecting => (at, vec![Effect::Say(Said::StillConnecting)]),
        At::WaitingForFix(_) | At::Scanning(_) => (at, vec![Effect::Say(Said::ScanRunning)]),
        At::Stopping(_) => (at, vec![Effect::Say(Said::ScanStopping)]),
        At::Updating => (at, vec![Effect::Say(Said::Updating)]),
    }
}

/// What `survey`, a survey or a pick, asked for at `at` does.
fn find(at: At, survey: Effect) -> (At, Vec<Effect>) {
    match at {
        At::NoBridge | At::Summary(Rig::PhoneOnly) => (at, vec![survey]),
        // The link being opened is dropped for the survey.
        At::Connecting => (At::NoBridge, vec![Effect::Close, survey]),
        At::Idle
        | At::WaitingForFix(_)
        | At::Scanning(_)
        | At::Stopping(_)
        | At::Summary(Rig::Device)
        | At::Updating => (at, vec![Effect::Say(link_refused(at))]),
    }
}

/// What an intent for the device held, `effect`, does at `at`.
fn on_device(at: At, effect: Effect) -> (At, Vec<Effect>) {
    match at {
        At::Idle
        | At::Summary(Rig::Device)
        | At::WaitingForFix(Rig::Device)
        | At::Scanning(Rig::Device) => (at, vec![effect]),
        At::NoBridge
        | At::Summary(Rig::PhoneOnly)
        | At::WaitingForFix(Rig::PhoneOnly)
        | At::Scanning(Rig::PhoneOnly)
        | At::Stopping(Then::Summary(Rig::PhoneOnly)) => (at, vec![Effect::Say(Said::NeedsBridge)]),
        At::Connecting => (at, vec![Effect::Say(Said::StillConnecting)]),
        At::Stopping(_) => (at, vec![Effect::Say(Said::ScanStopping)]),
        At::Updating => (at, vec![Effect::Say(Said::Updating)]),
    }
}

/// What `ForgetPairings` does at `at`: only between captures (the module's `//!`).
fn forget(at: At) -> (At, Vec<Effect>) {
    match at {
        At::Idle | At::Summary(Rig::Device) => (at, vec![Effect::ForgetPairings]),
        At::NoBridge
        | At::Summary(Rig::PhoneOnly)
        | At::WaitingForFix(Rig::PhoneOnly)
        | At::Scanning(Rig::PhoneOnly)
        | At::Stopping(Then::Summary(Rig::PhoneOnly)) => (at, vec![Effect::Say(Said::NeedsBridge)]),
        At::Connecting => (at, vec![Effect::Say(Said::StillConnecting)]),
        At::WaitingForFix(Rig::Device) | At::Scanning(Rig::Device) => {
            (at, vec![Effect::Say(Said::ScanRunning)])
        }
        At::Stopping(_) => (at, vec![Effect::Say(Said::ScanStopping)]),
        At::Updating => (at, vec![Effect::Say(Said::Updating)]),
    }
}

/// What `Disconnect` does at `at`.
fn disconnect(at: At) -> (At, Vec<Effect>) {
    match at {
        // Nothing to disconnect, so a capture with no device runs on: the module's `//!`.
        At::NoBridge
        | At::Summary(Rig::PhoneOnly)
        | At::WaitingForFix(Rig::PhoneOnly)
        | At::Scanning(Rig::PhoneOnly)
        | At::Stopping(Then::Summary(Rig::PhoneOnly)) => (at, vec![]),
        At::Connecting | At::Idle | At::Summary(Rig::Device) => (At::NoBridge, vec![Effect::Close]),
        At::WaitingForFix(Rig::Device) | At::Scanning(Rig::Device) => {
            (At::Stopping(Then::Disconnect), vec![Effect::StopCapture])
        }
        // Why the stop began holds, unless it was only for the summary.
        At::Stopping(then) => {
            let then = match then {
                Then::Summary(_) => Then::Disconnect,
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
            At::Idle | At::Summary(Rig::Device) => {
                let rig = Rig::Device;
                (at, vec![Effect::StartCapture { rig, bluetooth, utc_offset_s }])
            }
            At::NoBridge | At::Summary(Rig::PhoneOnly) => {
                let rig = Rig::PhoneOnly;
                (at, vec![Effect::StartCapture { rig, bluetooth, utc_offset_s }])
            }
            At::Connecting => (at, vec![Effect::Say(Said::StillConnecting)]),
            At::WaitingForFix(_) | At::Scanning(_) => (at, vec![Effect::Say(Said::ScanRunning)]),
            At::Stopping(_) => (at, vec![Effect::Say(Said::ScanStopping)]),
            At::Updating => (at, vec![Effect::Say(Said::Updating)]),
        },
        // The capture may refuse, so the stage waits for its view: the module's `//!`.
        ScanIntent::StartWithoutFix if matches!(at, At::WaitingForFix(_)) => {
            (at, vec![Effect::SkipFixWait])
        }
        ScanIntent::Stop => stop(at),
        ScanIntent::DismissSummary if at == At::Summary(Rig::Device) => (At::Idle, vec![]),
        ScanIntent::DismissSummary if at == At::Summary(Rig::PhoneOnly) => (At::NoBridge, vec![]),
        // Nothing to skip or dismiss.
        ScanIntent::StartWithoutFix | ScanIntent::DismissSummary => (at, vec![]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Event {
        Event::Intent(Intent::Scan(ScanIntent::Start { bluetooth: false, utc_offset_s: 0 }))
    }

    /// Every state a capture with no device passes through, from `Start` to the end of its stop.
    const PHONE_ONLY_RUNS: [At; 3] = [
        At::WaitingForFix(Rig::PhoneOnly),
        At::Scanning(Rig::PhoneOnly),
        At::Stopping(Then::Summary(Rig::PhoneOnly)),
    ];

    /// The states with nothing linked and no capture running.
    const UNLINKED: [At; 2] = [At::NoBridge, At::Summary(Rig::PhoneOnly)];

    fn intent(intent: ScanIntent) -> Event {
        Event::Intent(Intent::Scan(intent))
    }

    #[test]
    fn flow_runs_capture_with_no_device_when_start_comes_at_no_bridge() {
        let asked = Effect::StartCapture { rig: Rig::PhoneOnly, bluetooth: false, utc_offset_s: 0 };
        let stopping = At::Stopping(Then::Summary(Rig::PhoneOnly));

        assert_eq!(step(At::NoBridge, start()), (At::NoBridge, vec![asked.clone()]));
        let (at, effects) = step(At::NoBridge, Event::Started { waits_for_fix: true });
        assert_eq!((at, effects), (At::WaitingForFix(Rig::PhoneOnly), vec![]));
        let skip = step(at, intent(ScanIntent::StartWithoutFix));
        assert_eq!(skip, (at, vec![Effect::SkipFixWait]));
        let (at, effects) = step(at, Event::FixHeld);
        assert_eq!((at, effects), (At::Scanning(Rig::PhoneOnly), vec![]));
        let (at, effects) = step(at, intent(ScanIntent::Stop));
        assert_eq!((at, effects), (stopping, vec![Effect::StopCapture]));
        // No watch, and no notice: nothing failed, and there is no link to have closed.
        let (at, effects) = step(at, Event::Stopped(LinkAfter::Never));
        assert_eq!((at, effects), (At::Summary(Rig::PhoneOnly), vec![]));

        assert_eq!(step(at, intent(ScanIntent::DismissSummary)), (At::NoBridge, vec![]));
        // The next one starts from the summary the same way.
        assert_eq!(step(at, start()), (at, vec![asked]));
        let (at, effects) = step(at, Event::Started { waits_for_fix: false });
        assert_eq!((at, effects), (At::Scanning(Rig::PhoneOnly), vec![]));
    }

    #[test]
    fn flow_returns_to_no_bridge_without_a_watch_when_capture_with_no_device_is_refused() {
        for at in UNLINKED {
            for refusal in [Refusal::Store, Refusal::Incompatible] {
                assert_eq!(step(at, Event::Refused(refusal)), (At::NoBridge, vec![]), "{at:?}");
            }
        }
    }

    #[test]
    fn flow_reaches_summary_with_no_watch_when_capture_with_no_device_ends_itself() {
        let stopping = At::Stopping(Then::Summary(Rig::PhoneOnly));
        for at in [At::WaitingForFix(Rig::PhoneOnly), At::Scanning(Rig::PhoneOnly)] {
            let (at, effects) = step(at, Event::StoppedItself);
            assert_eq!((at, effects), (stopping, vec![Effect::StopCapture]));
            let (at, effects) = step(at, Event::Stopped(LinkAfter::Never));
            assert_eq!((at, effects), (At::Summary(Rig::PhoneOnly), vec![]));
        }
    }

    #[test]
    fn flow_says_stop_failed_when_capture_with_no_device_panicked() {
        for at in [At::WaitingForFix(Rig::PhoneOnly), At::Scanning(Rig::PhoneOnly)] {
            // The capture's view closed with no reason to stop.
            let (at, effects) = step(at, Event::Ended);
            assert_eq!(effects, vec![Effect::StopCapture]);
            let (at, effects) = step(at, Event::Stopped(LinkAfter::Lost));
            assert_eq!(at, At::NoBridge);
            assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::StopFailed)]);
        }
    }

    #[test]
    fn flow_refuses_a_link_when_a_capture_with_no_device_runs_or_stops() {
        let asked = [
            device(DeviceIntent::Connect { bridge: None }),
            device(DeviceIntent::ConnectUsb),
            device(DeviceIntent::Simulate { nodes: 3 }),
            device(DeviceIntent::FindBridges),
            Event::FindToConnect,
            Event::PairAgain { octets: [0x96, 0xC4] },
        ];
        for at in PHONE_ONLY_RUNS {
            for event in asked.clone() {
                let refused = (at, vec![Effect::Say(Said::StopScanFirst)]);
                assert_eq!(step(at, event.clone()), refused, "{at:?} {event:?}");
            }
            // The app's own, or a survey's late answer, which nobody waits on.
            let heard = Event::Surveyed { connect: Some("96:C4".to_owned()) };
            for event in [Event::Launch, heard, Event::UpdateIncompatible] {
                assert_eq!(step(at, event.clone()), (at, vec![]), "{at:?} {event:?}");
            }
        }
    }

    #[test]
    fn flow_keeps_capture_with_no_device_when_device_intents_come() {
        let needs = [
            DeviceIntent::OpenPairing,
            DeviceIntent::PowerCycle { slot: 3 },
            DeviceIntent::ForgetPairings,
        ];
        for at in PHONE_ONLY_RUNS {
            assert_eq!(step(at, device(DeviceIntent::Disconnect)), (at, vec![]), "{at:?}");
            for intent in needs.clone() {
                let refused = (at, vec![Effect::Say(Said::NeedsBridge)]);
                assert_eq!(step(at, device(intent)), refused, "{at:?}");
            }
            let said =
                if matches!(at, At::Stopping(_)) { Said::ScanStopping } else { Said::ScanRunning };
            assert_eq!(step(at, device(DeviceIntent::Update)), (at, vec![Effect::Say(said)]));
            assert_eq!(step(at, start()), (at, vec![Effect::Say(said)]));
        }
    }

    #[test]
    fn flow_treats_summary_with_no_device_as_no_bridge_when_device_events_come() {
        let summary = At::Summary(Rig::PhoneOnly);
        let moves = [
            device(DeviceIntent::Connect { bridge: None }),
            device(DeviceIntent::ConnectUsb),
            device(DeviceIntent::Simulate { nodes: 3 }),
            Event::Surveyed { connect: Some("96:C4".to_owned()) },
            Event::Launch,
            Event::UpdateIncompatible,
        ];
        for event in moves {
            let (at, effects) = step(summary, event.clone());
            assert_ne!(at, summary, "{event:?}");
            assert_eq!((at, effects), step(At::NoBridge, event));
        }
        let stays = [
            device(DeviceIntent::FindBridges),
            Event::FindToConnect,
            Event::Surveyed { connect: None },
            device(DeviceIntent::Disconnect),
            device(DeviceIntent::OpenPairing),
            device(DeviceIntent::PowerCycle { slot: 3 }),
            device(DeviceIntent::ForgetPairings),
            device(DeviceIntent::Update),
            Event::Ended,
            Event::Forgot,
        ];
        for event in stays {
            let (at, effects) = step(summary, event.clone());
            assert_eq!(at, summary, "{event:?}");
            assert_eq!(effects, step(At::NoBridge, event).1);
        }
    }

    #[test]
    fn flow_refuses_start_when_a_device_is_being_connected() {
        // Never a capture without the device the operator asked for.
        let refused = (At::Connecting, vec![Effect::Say(Said::StillConnecting)]);
        assert_eq!(step(At::Connecting, start()), refused);
    }

    #[test]
    fn flow_returns_to_no_bridge_when_ready_wait_fails() {
        let (at, effects) = step(At::Connecting, Event::GaveUp);
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close]);
    }

    #[test]
    fn flow_keeps_scanning_when_link_drops() {
        let (at, effects) = step(At::Scanning(Rig::Device), Event::LinkDropped);
        assert_eq!((at, effects), (At::Scanning(Rig::Device), vec![]));
        let (at, effects) = step(At::Scanning(Rig::Device), Event::LinkBack);
        assert_eq!((at, effects), (At::Scanning(Rig::Device), vec![]));
    }

    #[test]
    fn flow_starts_capture_when_start_comes_in_idle_or_summary() {
        for at in [At::Idle, At::Summary(Rig::Device)] {
            let (stays, effects) = step(at, start());
            assert_eq!(stays, at);
            let asked =
                Effect::StartCapture { rig: Rig::Device, bluetooth: false, utc_offset_s: 0 };
            assert_eq!(effects, vec![asked]);
        }
    }

    #[test]
    fn flow_stops_capture_then_disconnects_when_disconnect_comes_while_scanning() {
        let disconnect = Event::Intent(Intent::Device(DeviceIntent::Disconnect));
        let (at, effects) = step(At::Scanning(Rig::Device), disconnect);
        assert_eq!((at, effects), (At::Stopping(Then::Disconnect), vec![Effect::StopCapture]));
        let (at, effects) = step(at, Event::Stopped(LinkAfter::Open));
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::CaptureSaved)]);
    }

    #[test]
    fn flow_disconnects_after_stop_when_disconnect_comes_while_stopping() {
        let disconnect = Event::Intent(Intent::Device(DeviceIntent::Disconnect));
        let (at, effects) = step(At::Stopping(Then::Summary(Rig::Device)), disconnect);
        assert_eq!((at, effects), (At::Stopping(Then::Disconnect), vec![]));
    }

    #[test]
    fn flow_returns_to_watch_when_store_refuses_capture() {
        let (at, effects) = step(At::Summary(Rig::Device), Event::Refused(Refusal::Store));
        assert_eq!((at, effects), (At::Idle, vec![Effect::Watch]));
    }

    #[test]
    fn flow_stops_capture_when_transport_ends_while_scanning() {
        let (at, effects) = step(At::Scanning(Rig::Device), Event::Ended);
        assert_eq!((at, effects), (At::Stopping(Then::Ended), vec![Effect::StopCapture]));
        let (at, effects) = step(at, Event::Stopped(LinkAfter::Open));
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::LinkClosedCaptureSaved)]);
    }

    #[test]
    fn flow_reaches_summary_over_a_watch_when_capture_stops_itself() {
        for at in [At::WaitingForFix(Rig::Device), At::Scanning(Rig::Device)] {
            let (at, effects) = step(at, Event::StoppedItself);
            assert_eq!(
                (at, effects),
                (At::Stopping(Then::Summary(Rig::Device)), vec![Effect::StopCapture])
            );
            let (at, effects) = step(at, Event::Stopped(LinkAfter::Open));
            assert_eq!((at, effects), (At::Summary(Rig::Device), vec![Effect::Watch]));
        }
    }

    #[test]
    fn flow_disconnects_after_stop_when_disconnect_comes_while_capture_stops_itself() {
        let (at, _) = step(At::Scanning(Rig::Device), Event::StoppedItself);
        let (at, effects) = step(at, device(DeviceIntent::Disconnect));
        assert_eq!((at, effects), (At::Stopping(Then::Disconnect), vec![]));
        let (at, effects) = step(at, Event::Stopped(LinkAfter::Open));
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::CaptureSaved)]);
    }

    #[test]
    fn flow_says_capture_saved_when_link_ends_while_capture_stops_itself() {
        let (at, _) = step(At::Scanning(Rig::Device), Event::StoppedItself);
        let (at, effects) = step(at, Event::Stopped(LinkAfter::Ended));
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::LinkClosedCaptureSaved)]);
    }

    #[test]
    fn flow_ignores_capture_stopping_itself_when_a_stop_is_under_way() {
        for then in [Then::Summary(Rig::Device), Then::Disconnect, Then::Ended] {
            let (at, effects) = step(At::Stopping(then), Event::StoppedItself);
            assert_eq!((at, effects), (At::Stopping(then), vec![]));
        }
    }

    #[test]
    fn flow_holds_fix_wait_when_start_without_fix_is_asked() {
        let skip = Event::Intent(Intent::Scan(ScanIntent::StartWithoutFix));
        let (at, effects) = step(At::WaitingForFix(Rig::Device), skip);
        assert_eq!((at, effects), (At::WaitingForFix(Rig::Device), vec![Effect::SkipFixWait]));
        // The capture's view stopping its wait moves the stage.
        let (at, effects) = step(at, Event::FixHeld);
        assert_eq!((at, effects), (At::Scanning(Rig::Device), vec![]));
    }

    #[test]
    fn flow_says_capture_saved_when_link_ends_during_stop() {
        let ended = Event::Stopped(LinkAfter::Ended);
        let (at, effects) = step(At::Stopping(Then::Summary(Rig::Device)), ended);
        assert_eq!(at, At::NoBridge);
        assert_eq!(effects, vec![Effect::Close, Effect::Say(Said::LinkClosedCaptureSaved)]);
    }

    #[test]
    fn flow_says_capture_saved_when_link_ends_in_summary() {
        let (at, effects) = step(At::Summary(Rig::Device), Event::Ended);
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
        for at in [At::Idle, At::Summary(Rig::Device)] {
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
        for at in [
            At::Idle,
            At::Scanning(Rig::Device),
            At::Stopping(Then::Summary(Rig::Device)),
            At::Summary(Rig::Device),
        ] {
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
    fn flow_picks_device_again_when_connect_meets_a_pairing_gone() {
        let octets = [0x96, 0xC4];
        let pick = Effect::PairAgain { octets };
        let (at, effects) = step(At::NoBridge, Event::PairAgain { octets });
        assert_eq!((at, effects), (At::NoBridge, vec![pick.clone()]));
        // The transport still retries on the stale pairing, so its link is dropped first.
        let (at, effects) = step(At::Connecting, Event::PairAgain { octets });
        assert_eq!((at, effects), (At::NoBridge, vec![Effect::Close, pick]));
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
            At::WaitingForFix(Rig::Device),
            At::Scanning(Rig::Device),
            At::Stopping(Then::Summary(Rig::Device)),
            At::Summary(Rig::Device),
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
        for at in [
            At::Idle,
            At::Summary(Rig::Device),
            At::WaitingForFix(Rig::Device),
            At::Scanning(Rig::Device),
        ] {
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
            (At::Stopping(Then::Summary(Rig::Device)), Said::ScanStopping),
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
        for at in [At::Idle, At::Summary(Rig::Device)] {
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
            (At::WaitingForFix(Rig::Device), Said::ScanRunning),
            (At::Scanning(Rig::Device), Said::ScanRunning),
            (At::Stopping(Then::Summary(Rig::Device)), Said::ScanStopping),
            (At::Updating, Said::Updating),
        ];
        for (at, said) in cases {
            let (stays, effects) = step(at, device(DeviceIntent::ForgetPairings));
            assert_eq!((stays, effects), (at, vec![Effect::Say(said)]), "{at:?}");
        }
    }

    #[test]
    fn flow_forget_closes_to_no_bridge_when_device_drops_link_after_forget() {
        for at in [At::Idle, At::Summary(Rig::Device)] {
            let (at, effects) = step(at, Event::Forgot);
            assert_eq!((at, effects), (At::NoBridge, vec![Effect::Close]));
        }
    }

    #[test]
    fn flow_forget_ignores_drop_when_not_idle_or_summary() {
        let all = [
            At::NoBridge,
            At::Connecting,
            At::WaitingForFix(Rig::Device),
            At::Scanning(Rig::Device),
            At::Stopping(Then::Summary(Rig::Device)),
            At::Updating,
        ];
        for at in all {
            assert_eq!(step(at, Event::Forgot), (at, vec![]), "{at:?}");
        }
    }

    #[test]
    fn flow_shows_sky_when_asked_anywhere() {
        for at in [
            At::NoBridge,
            At::Connecting,
            At::Idle,
            At::Scanning(Rig::Device),
            At::Stopping(Then::Ended),
        ] {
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
        for at in [
            At::Idle,
            At::WaitingForFix(Rig::Device),
            At::Scanning(Rig::Device),
            At::Stopping(Then::Summary(Rig::Device)),
            At::Summary(Rig::Device),
        ] {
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
    const NOT_UPDATING: [At; 11] = [
        At::NoBridge,
        At::Connecting,
        At::Idle,
        At::WaitingForFix(Rig::Device),
        At::Scanning(Rig::Device),
        At::Stopping(Then::Summary(Rig::Device)),
        At::Summary(Rig::Device),
        At::WaitingForFix(Rig::PhoneOnly),
        At::Scanning(Rig::PhoneOnly),
        At::Stopping(Then::Summary(Rig::PhoneOnly)),
        At::Summary(Rig::PhoneOnly),
    ];

    #[test]
    fn flow_update_downloads_when_update_comes_in_idle_or_summary() {
        for at in [At::Idle, At::Summary(Rig::Device)] {
            let (at, effects) = step(at, device(DeviceIntent::Update));
            assert_eq!((at, effects), (At::Updating, vec![Effect::Download]));
        }
    }

    #[test]
    fn flow_update_refuses_with_a_notice_when_stage_allows_no_update() {
        let cases = [
            (At::NoBridge, Said::NeedsBridge),
            (At::Connecting, Said::StillConnecting),
            (At::WaitingForFix(Rig::Device), Said::ScanRunning),
            (At::Scanning(Rig::Device), Said::ScanRunning),
            (At::Stopping(Then::Summary(Rig::Device)), Said::ScanStopping),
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
            Event::PairAgain { octets: [0x96, 0xC4] },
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
            Event::Stopped(LinkAfter::Open),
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
        for at in NOT_UPDATING.into_iter().chain([At::Updating]).filter(|at| !UNLINKED.contains(at))
        {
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
