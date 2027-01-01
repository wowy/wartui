//! The Device tab: finding and connecting a device, why a connection failed, and the device and
//! its nodes once it answers, as plain data.
//!
//! **Pure.** [`model`] builds the tab from the stage, the `View` and what the connect has said,
//! and reads no clock: `crate::app` counts the pairing window and the scan budget down and hands
//! the counts in, so a test states what a screen shows from a snapshot.
//!
//! **A nearby device is keyed by its two advertised octets** ([`NearbyBridge::key`], `96:C4`),
//! which parse as the name the transport takes. The radio's own key for the peer never reaches a
//! model or an intent.
//!
//! **One problem, named by its cause.** [`problem`] matches every `DisconnectCause`, `NotReady`,
//! `RadioErrorKind` and `Standing` with no wildcard arm, so a new cause fails to compile here until
//! it is worded and given a [`Remedy`]. A problem's lines are the phone's: a radio's own words
//! never reach one, and a transport's reason only as `wording::unnamed` words it.
//! `SeveralAdvertising` alone gives none: the survey that
//! follows fills the picker. The problem lasts until the next cause replaces it, a `FindBridges`,
//! `Connect` or `ConnectUsb` clears it, or the device announces itself.
//!
//! **A pairing that is gone is mended where the platform pairs.** Android's operator forgets the
//! device in Bluetooth settings, which no app may do for them. iOS pairs only in its accessory
//! picker, and drops its stale entry at the app's request, so there no line names Bluetooth
//! settings: the remedy is TRY AGAIN, which picks the device again (`crate::app`'s `//!`).
//! [`Cause::is_unpaired`] says which causes those are.
//!
//! **A problem names the link it was on** ([`Problem::over`]), so the phone tries the same one
//! again, and no USB problem blames a USB host: this phone is the one.
//!
//! **A node's `slot` is the link's byte and its `tile` its place on the board**, counted across
//! bus A and then bus B from 0, both from the carrier the device announced, so the phone derives
//! no layout.
//!
//! **UPDATE is offered whenever something is behind, and locked with a reason when it cannot
//! run** ([`UpdateModel::offer`]): a capture runs, the build names no release, the app is the
//! older end, or the link is down. Only a fleet with nothing behind, or no device held, offers
//! none, so the operator always learns why an update they expect is not there. The device's line
//! comes first, as its step runs first. With no link held, at `NoBridge` and at the summary of a
//! capture with no device, an offer exists only for an incompatible device's problem, so it is not
//! locked as down ([`reachable`]).
//!
//! **An update locks pairing and each node's power-cycle**, saying it runs, as the flow refuses
//! both while `Updating`.
//!
//! **FORGET ALL PAIRINGS is locked outside `Idle` and `Summary`** ([`BridgeCard::forget_lock`]),
//! as the flow refuses it: over Bluetooth the clear ends this phone's link, and a capture's with
//! it. It is offered over every link: over Bluetooth its confirm says the link ends and how to pair
//! again.
//!
//! **The pairing window is offered only over USB or the simulator**
//! ([`BridgeCard::pairing_offered`]). The device serves one Bluetooth central at a time and
//! advertises to nobody while one is connected, so a phone linked over Bluetooth would open a
//! window nobody else can find. Over Bluetooth the action is hidden, not locked: no wait unlocks
//! it.

use std::time::Duration;

use std::collections::HashMap;

use wartui_app::ops::NotReady;
use wartui_app::update::nodes::{CutShort, Ended, Failed};
use wartui_app::update::offer::{NodeStep, Offer, Step};
use wartui_app::view::{
    Fault, FixShown, LinkFault, LinkFaultKind, NodeRow, NodeStatus, PairingShown, ShareShown, View,
};
use wartui_bridge::DisconnectCause;
use wartui_bridge::ble::named_octets;
use wartui_bridge::pipe::{RadioError, RadioErrorKind};
use wartui_bridge::spec::BridgeSpec;
use wartui_core::ota::{Failure, Outcome};
use wartui_proto::bus::{Slot, Version};
use wartui_proto::link::{BRIDGE_VERSION, End, Standing};
use wartui_proto::mac::{self, Mac};

use crate::flow::Stage;
use crate::host::{Host, HostPlatform};
use crate::model::{LinkOver, TextLine, Tone};
use crate::settings::Units;
use crate::wording;
use crate::wording::update as update_words;

/// What the Device tab shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceModel {
    /// Finding and connecting a device.
    pub connect: ConnectModel,
    /// The device, from `Idle` on.
    pub bridge: Option<BridgeCard>,
    /// The carrier's slots: 6, 10 or 14, and 0 with no carrier.
    pub slots: u8,
    /// The nodes present, by slot.
    pub nodes: Vec<NodeCard>,
    /// The nodes by status: `12 ok, 1 stale`, `no nodes`.
    pub nodes_line: TextLine,
    /// The device's GPS receiver, only while it talks.
    pub receiver: Option<ReceiverCard>,
    /// Every fault, most urgent first, except why the link is down, which the header's line says.
    pub faults: Vec<TextLine>,
    /// What the operator should know that is no fault, except what the header's line says.
    pub notes: Vec<TextLine>,
    /// What `Disconnect` ends while a capture runs: `stop the capture and disconnect?`.
    pub disconnect_confirm: Option<TextLine>,
    /// UPDATE: what it offers, the update running, and how the last one ended.
    pub update: UpdateModel,
}

/// UPDATE, as the Device tab shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateModel {
    /// What UPDATE would bring up to date, and why it is locked when it is. `None` with nothing
    /// behind or no device held.
    pub offer: Option<UpdateOffer>,
    /// The update running, while one runs.
    pub running: Option<UpdateRunning>,
    /// How the last update ended, until `DismissUpdate` or the next `Update`.
    pub outcome: Option<UpdateOutcome>,
}

/// What UPDATE offers, as the confirm shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateOffer {
    /// One line a step: `7 nodes 0.1.0 -> 0.2.0`.
    pub lines: Vec<TextLine>,
    /// What the confirm warns of.
    pub warning: TextLine,
    /// Why UPDATE is locked, when it is: `a capture runs`, `this build names no release`.
    pub lock: Option<TextLine>,
}

/// The update running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRunning {
    /// The step under way: `downloading the release`, `updating 7 nodes`.
    pub step: TextLine,
    /// A line for each node heard, by slot.
    pub nodes: Vec<NodeUpdate>,
    /// Why STOP is locked, when it is. `None` while every step takes a stop.
    pub stop_lock: Option<TextLine>,
    /// The device's line, labeled `device`, once its step starts.
    pub device: Option<NodeUpdate>,
    /// The notification's line under the step. In the device step the device's line
    /// (`0.6.0 -> 0.7.0  41%`); in the nodes step how many of the chosen nodes are done and the
    /// lowest percent still being sent (`2 of 7 done, 41%`), or the count alone once no node is
    /// being sent anything (`2 of 7 done`). `None` in a step whose title says it all: downloading,
    /// reconnecting, listening. A `String`, as `ScanModel.notice_position` is: a notification has
    /// no tone.
    pub notice_line: Option<String>,
}

/// A node's line while an update runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeUpdate {
    /// `N2`, or the end of its address when it was heard in no slot.
    pub label: String,
    /// `0.1.0 -> 0.2.0  41%`, `0.2.0  skipped: already 0.2.0`.
    pub line: TextLine,
    /// How much of the firmware it holds, while it is sent.
    pub percent: Option<u8>,
}

/// How an update ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateOutcome {
    /// What happened: `7 nodes updated`, `could not download the release: …`.
    pub line: TextLine,
    /// A line for each node that did not update, or did and has its radio off:
    /// `N9  failed: no answer`.
    pub failed: Vec<TextLine>,
    /// How the device's step ended, when it ran: `device 3.1.2, confirmed`, or why it failed.
    pub device: Option<TextLine>,
}

impl UpdateOutcome {
    /// An update that ended saying only `line`.
    pub(crate) fn said(line: TextLine) -> Self {
        Self { line, failed: Vec::new(), device: None }
    }

    /// This outcome, with the device step's line `device`.
    #[must_use]
    pub(crate) fn with_device(self, device: Option<TextLine>) -> Self {
        Self { device, ..self }
    }
}

/// What the Device tab's UPDATE is built from: the offer the device and the view give now, or
/// `None` with no device held, the update running and how the last ended.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct UpdateShown<'a> {
    pub(crate) offer: Option<&'a Offer>,
    pub(crate) running: Option<&'a UpdateRunning>,
    pub(crate) outcome: Option<&'a UpdateOutcome>,
}

/// Finding and connecting a device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectModel {
    /// A survey is running, or the platform's device picker is on screen.
    pub searching: bool,
    /// A survey or a pick has finished since the app started.
    pub searched: bool,
    /// The devices the last survey found, by key: heard, or listed by the phone. Beside a location
    /// `problem` they are only listed, and may not be near. Where the platform has a device picker,
    /// the devices the phone has paired, which may not be near either: filled with no search, at a
    /// start that connects nothing, as a pick closes, and each time a connect or a link ends.
    pub nearby: Vec<NearbyBridge>,
    /// The connect's steps, newest last: `connecting to 96:C4`.
    pub progress: Vec<TextLine>,
    /// Why the last connect or survey failed, until the next cause, `FindBridges`, `Connect` or
    /// `ConnectUsb`.
    pub problem: Option<Problem>,
    /// Seconds until a scan start would not be held, while one would be: the buttons lock.
    pub retry_in_s: Option<u32>,
    /// What to do about a device the platform's picker does not list, to show beside FIND DEVICES
    /// at all times. `None` where the app surveys.
    pub find_hint: Option<TextLine>,
}

/// A device a survey found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NearbyBridge {
    /// What the picker shows: `wartui 96:C4`.
    pub name: String,
    /// Its two advertised octets, `96:C4`, which `Connect` takes.
    pub key: String,
    /// The device the settings remember.
    pub remembered: bool,
}

/// Why a connect or a survey failed, and what the phone can offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The headline: `the device refused this phone`.
    pub line: TextLine,
    /// The rest, one idea per line.
    pub detail: Vec<TextLine>,
    /// What the phone can offer.
    pub remedy: Remedy,
    /// The [`NearbyBridge::key`] it was connecting to, if one.
    pub bridge: Option<String>,
    /// The link a connect was on, which a retry opens again, or `None` for a survey.
    pub over: Option<LinkOver>,
}

/// What the phone can offer for a [`Problem`]: what to do, never an Android screen, so iOS reads
/// the same values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remedy {
    /// Nothing to tap: it comes right on its own, or cannot be fixed from the phone.
    Wait,
    /// Turn the phone's Bluetooth on.
    TurnBluetoothOn,
    /// Grant the app's Bluetooth permission.
    GrantBluetooth,
    /// Allow the app precise location, which the phone's search for the device needs.
    GrantLocation,
    /// Turn the phone's location on, which its search for the device needs.
    TurnLocationOn,
    /// Try again.
    Retry,
    /// Accept the phone's pairing request.
    AcceptPairing,
    /// Power-cycle the device, and connect inside its pairing window.
    PowerCycleBridge,
    /// Forget the device in the phone's Bluetooth settings, then pair again.
    ForgetInSystemSettings,
    /// Update the device's firmware.
    UpdateBridge,
    /// Update the app.
    UpdateApp,
}

/// The device, once it has announced itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeCard {
    /// `device 96:C4`: the last two octets only.
    pub name: TextLine,
    /// `bluetooth, MTU 182`, or `MTU 182` on iOS, or `reconnecting` with the link down. `link down` once only
    /// the operator can bring it back.
    pub link: TextLine,
    /// `firmware 0.7.0`.
    pub firmware: TextLine,
    /// `up 2 h 14 min`.
    pub uptime: TextLine,
    /// The P4's die: `47 °C`.
    pub temperature: Option<TextLine>,
    /// The lid fan: `fan 60%, 3,200 rpm`.
    pub fan: Option<TextLine>,
    /// The SD card: `SD 29.7 GB, 29.6 GB free`.
    pub sd: Option<TextLine>,
    /// The bonds the device holds, of the most it keeps: `bonds 2 of 4`. A new one past the most
    /// evicts the oldest. `bonds unknown` before the first status or with the link down.
    pub bonds: TextLine,
    /// Whether a phone that holds no bond may pair, counted down each second.
    pub pairing: PairingShown,
    /// Why `OpenPairing` is locked, when it is: `link down`, `an update is running`, `open until a
    /// phone or computer pairs`.
    pub pairing_lock: Option<TextLine>,
    /// Whether the phone may open the pairing window: only over USB or the simulator. Over
    /// Bluetooth the phone holds the device's one connection, and the device advertises to nobody
    /// else while it does, so the window would let nobody in.
    pub pairing_offered: bool,
    /// Why `ForgetPairings` is locked, when it is: `connect a device first`, `the device has not
    /// answered yet`, `an update is running`, `a scan is running`, `link down`. `None` only at
    /// `Idle` or `Summary` with the link up.
    pub forget_lock: Option<TextLine>,
    /// FORGET ALL PAIRINGS' confirm: the question, then what follows over the link held. Over
    /// Bluetooth the device ends this phone's link, and the phone must forget the device to pair
    /// again, or on iOS pick it again.
    pub forget_confirm: Vec<TextLine>,
}

/// A node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeCard {
    /// The link's slot byte, which `PowerCycle` takes.
    pub slot: u8,
    /// Its place on the board, from 0: the silk number less one.
    pub tile: u8,
    /// `N4`.
    pub label: String,
    /// `alive`, `stale`, toned by severity.
    pub status: TextLine,
    /// `57:84`.
    pub tail: String,
    /// `v0.1.0`, or `v0.1.0 -> v0.2.0` when it needs an update.
    pub firmware: TextLine,
    /// Its channels, `1-11,36-48`, or `bluetooth`, `idle`, `unassigned`.
    pub share: TextLine,
    /// Sightings it reported.
    pub sightings: u64,
    /// Its sighting batches lost on the way.
    pub batches_lost: u64,
    /// Its die: `52 °C`, `71 °C, hot`.
    pub temperature: Option<TextLine>,
    /// `supply dropped`.
    pub supply: Option<TextLine>,
    /// Why `PowerCycle` is locked: `link down`, `no node slots`. `None` when it is not.
    pub power_cycle_lock: Option<TextLine>,
}

/// The device's GPS receiver, while it talks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiverCard {
    /// What its sentences say of its fix: `3D fix (DGPS)`.
    pub status: TextLine,
    /// `9 satellites used`, `12:34:56 UTC`, `altitude 41 m`, `speed 12 km/h`: one line each.
    pub solution: Vec<TextLine>,
    /// Every satellite in view, while `ShowSky(true)`.
    pub sky: Vec<SkyRow>,
}

/// A satellite in view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkyRow {
    /// `GPS`, `Galileo`.
    pub system: String,
    /// Its PRN in that system.
    pub prn: u16,
    /// Signal to noise in dB-Hz, `None` when not tracked.
    pub snr: Option<u8>,
    /// The solution uses it.
    pub used: bool,
}

/// What the Device tab asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceIntent {
    /// Survey for the devices nearby, filling the picker, or show the platform's own device picker
    /// and connect the one picked.
    FindBridges,
    /// Open the Bluetooth link to `bridge`, a [`NearbyBridge::key`] (`96:C4`), or with `None`, to
    /// the device remembered, else the only one nearby. Where the platform has a device picker,
    /// it picks the device where none is remembered, and picks it again once its pairing is gone.
    Connect {
        /// The device's key.
        bridge: Option<String>,
    },
    /// Open the USB link to the device on the phone's port, which the phone has offered the app.
    /// With none there it changes nothing, and a notice says so.
    ConnectUsb,
    /// Stop any capture, close the link and go back to no device.
    Disconnect,
    /// Open the simulator with `nodes` nodes. Its captures are test data.
    Simulate {
        /// How many nodes it runs.
        nodes: u8,
    },
    /// Open the device's pairing window, so another phone or host can pair.
    OpenPairing,
    /// Forget every pairing the device keeps: every phone and computer paired with it must pair
    /// again.
    ForgetPairings,
    /// Switch the node in `slot`, a [`NodeCard::slot`], off and on.
    PowerCycle {
        /// The node's slot byte.
        slot: u8,
    },
    /// The receiver's sky is on screen, or not.
    ShowSky(bool),
    /// Bring every node behind to this app's release, as [`UpdateModel::offer`] offers it. A
    /// locked or absent offer refuses it, with the lock's reason.
    Update,
    /// Stop the update running. Nothing sent during the download, and each node told during the
    /// nodes step, so every node keeps a firmware that runs.
    StopUpdate,
    /// Put the last update's outcome away.
    DismissUpdate,
}

/// Why a connect or a survey failed.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Cause<'a> {
    /// The wait for the device's announcement ended without it.
    NotReady(&'a NotReady),
    /// A survey's radio failed.
    Survey(&'a RadioError),
    /// A survey heard no device.
    NoneHeard,
    /// A round of the wait ended with nothing to name. The transport names no step between
    /// starting a connect and its end, so the link may still be opening, or be up with the device
    /// silent, as one a USB host holds is.
    Silent,
    /// The phone's pairing request waits on the operator.
    Pairing,
    /// The subscription that waited on the pairing is through.
    Through,
    /// The device dropped this phone's Bluetooth link after this phone had it forget every
    /// pairing.
    ForgotAll,
}

impl Cause<'_> {
    /// Whether the pairing with the device is gone, on either side: only a new one reaches it.
    /// Read only where the platform pairs in a picker of its own. A drop as the phone may have
    /// been pairing is no sign of it there, since no connect pairs, and picking again would remove
    /// a pairing that is good.
    pub(crate) const fn is_unpaired(self) -> bool {
        match self {
            Self::ForgotAll => true,
            Self::NotReady(NotReady::Down { cause, .. } | NotReady::Retried { cause, .. }) => {
                matches!(
                    cause,
                    DisconnectCause::StaleBond
                        | DisconnectCause::NoBond
                        | DisconnectCause::NotBonded
                )
            }
            Self::NotReady(_)
            | Self::Survey(_)
            | Self::NoneHeard
            | Self::Silent
            | Self::Pairing
            | Self::Through => false,
        }
    }
}

/// The Device tab at `stage`, over `over`, from `view`, the watch's or the capture's latest.
/// `pairing` is the window counted down since the device reported it, `sky` whether the
/// receiver's sky is on screen, `units` how lengths, speeds and temperatures read, and `update`
/// what UPDATE is built from.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub(crate) fn model(
    stage: Stage,
    over: Option<LinkOver>,
    view: Option<&View>,
    connect: &ConnectModel,
    pairing: Option<PairingShown>,
    sky: bool,
    units: Units,
    update: UpdateShown<'_>,
    host: Host,
) -> DeviceModel {
    let updating = stage == Stage::Updating;
    let mut rows: Vec<&NodeRow> = view.map(|view| view.nodes.iter().collect()).unwrap_or_default();
    rows.sort_by_key(|row| row.slot.index);
    let slots = view.map_or(0, |view| view.slots);
    let statuses: Vec<_> = rows.iter().map(|row| row.status).collect();
    let all_ok = rows.iter().all(|row| matches!(row.status, NodeStatus::Alive));
    DeviceModel {
        connect: connect.clone(),
        bridge: view.and_then(|view| {
            card(view, over.unwrap_or(LinkOver::Simulated), pairing, units, stage, host)
        }),
        slots,
        nodes: rows.into_iter().map(|row| node(row, slots, units, updating)).collect(),
        nodes_line: TextLine::new(
            wording::status_counts(&statuses),
            match (statuses.is_empty(), all_ok) {
                (true, _) => Tone::Hint,
                (false, true) => Tone::Text,
                (false, false) => Tone::Warning,
            },
        ),
        receiver: view.and_then(|view| receiver(view, sky, units)),
        faults: view.map_or_else(Vec::new, |view| wording::faults(view, host)),
        notes: view.map_or_else(Vec::new, wording::notes),
        // A capture with no device has nothing to disconnect.
        disconnect_confirm: (over.is_some()
            && matches!(stage, Stage::WaitingForFix | Stage::Scanning | Stage::Stopping))
        .then(|| TextLine::new(wording::DISCONNECT_CONFIRM, Tone::Warning)),
        update: UpdateModel {
            offer: offer(stage, update.offer, reachable(over, view)),
            running: update.running.cloned(),
            outcome: update.outcome.cloned(),
        },
    }
}

/// Whether no link over `over` that `view` shows is down: it is up, or none is held, as for an
/// incompatible device's problem.
pub(crate) fn reachable(over: Option<LinkOver>, view: Option<&View>) -> bool {
    over.is_none() || view.is_some_and(|view| view.link.up)
}

/// What UPDATE offers at `stage` for `offer`, `up` as [`reachable`] has it (the module's `//!`).
pub(crate) fn offer(stage: Stage, offer: Option<&Offer>, up: bool) -> Option<UpdateOffer> {
    let (lines, device_step, lock) = match offer? {
        Offer::NothingBehind => return None,
        Offer::Update(steps) => {
            (offer_lines(steps.device.as_ref(), &steps.nodes), steps.device.is_some(), None)
        }
        Offer::NoRelease => (Vec::new(), false, Some(update_words::LOCK_NO_RELEASE)),
        Offer::UpdateApp => (Vec::new(), false, Some(update_words::LOCK_UPDATE_APP)),
    };
    let lock = lock.or(match stage {
        Stage::WaitingForFix | Stage::Scanning | Stage::Stopping => {
            Some(update_words::LOCK_CAPTURE)
        }
        Stage::Updating => Some(update_words::UPDATE_RUNNING),
        // The offer comes from an incompatible device's problem, with no link held.
        Stage::NoBridge => None,
        Stage::Connecting | Stage::Idle | Stage::Summary => (!up).then_some(wording::LINK_IS_DOWN),
    });
    Some(UpdateOffer {
        lines,
        warning: TextLine::new(update_words::warning(device_step), Tone::Warning),
        lock: lock.map(|why| TextLine::new(why, Tone::Hint)),
    })
}

/// The offer's lines: the device's `device` step first, then one for each version `nodes` run and
/// are updated to, in slot order of the first node on each.
fn offer_lines(device: Option<&Step>, nodes: &[NodeStep]) -> Vec<TextLine> {
    let device = device
        .map(|step| TextLine::new(update_words::device_offer(step.from, step.to), Tone::Text));
    let mut counted: Vec<((wartui_proto::bus::Version, wartui_proto::bus::Version), usize)> =
        Vec::new();
    for step in nodes {
        match counted.iter_mut().find(|(versions, _)| *versions == (step.from, step.to)) {
            Some((_, count)) => *count += 1,
            None => counted.push(((step.from, step.to), 1)),
        }
    }
    let nodes = counted.into_iter().map(|((from, to), count)| {
        TextLine::new(update_words::nodes_offer(count, from, to), Tone::Text)
    });
    device.into_iter().chain(nodes).collect()
}

/// How a nodes step that ran ended: `ended`, each node by its label in `labels`, and `device`, how
/// the device step before it ended if it ran.
pub(crate) fn outcome(
    ended: &Ended,
    labels: &HashMap<Mac, String>,
    device: Option<TextLine>,
) -> UpdateOutcome {
    let line = match (ended.cut_short, ended.verdict()) {
        (Some(CutShort::BeforeStart), _) => TextLine::new(
            update_words::cut_short(CutShort::BeforeStart, device.is_some()),
            Tone::Warning,
        ),
        (_, Ok(())) => {
            let done = ended.outcomes.iter().filter(|(_, o)| matches!(o, Outcome::Done(_)));
            TextLine::new(update_words::updated(done.count()), Tone::Ok)
        }
        (_, Err(Failed::Canceled)) => {
            TextLine::new(update_words::failed(Failed::Canceled), Tone::Warning)
        }
        (_, Err(failed)) => TextLine::new(update_words::failed(failed), Tone::Fault),
    };
    let failed = ended
        .outcomes
        .iter()
        .filter(|(_, outcome)| !matches!(outcome, Outcome::Done(_)))
        .map(|(node, outcome)| {
            let label = labels.get(node).cloned().unwrap_or_else(|| mac::short(node).to_string());
            let tone = match outcome {
                Outcome::Failed(Failure::Canceled) => Tone::Warning,
                Outcome::Done(_) | Outcome::RadioOff(_) | Outcome::Failed(_) => Tone::Fault,
            };
            TextLine::new(format!("{label}  {}", update_words::node_outcome(outcome)), tone)
        })
        .collect();
    UpdateOutcome { line, failed, device }
}

/// The devices a survey heard, by their advertised `octets`, each once, the one the settings
/// remember (`remembered`) marked.
pub(crate) fn nearby(octets: &[[u8; 2]], remembered: Option<Mac>) -> Vec<NearbyBridge> {
    let mut heard: Vec<NearbyBridge> = Vec::new();
    for pair in octets {
        let key = mac::octets(pair).to_string();
        if heard.iter().any(|kept| kept.key == key) {
            continue;
        }
        let remembered = remembered.is_some_and(|mac| [mac[4], mac[5]] == *pair);
        heard.push(NearbyBridge { name: wording::nearby_name(&key), key, remembered });
    }
    heard
}

/// The key a device at `mac` is known by: its last two octets.
pub(crate) fn key_of(mac: Mac) -> String {
    mac::octets(&[mac[4], mac[5]]).to_string()
}

/// The two octets `key` names, a [`NearbyBridge::key`].
pub(crate) fn octets_of(key: &str) -> Option<[u8; 2]> {
    let Ok(spec) = key.parse::<BridgeSpec>();
    named_octets(&spec)
}

/// FORGET ALL PAIRINGS sent, as the app follows it to its end (`crate::app`'s `//!`).
///
/// Over USB a pairing left is believed only from the second status newer than the send. The first
/// may answer a status poll already on its way, which the device ran before the clear, and the
/// `GetStatus` the engine sends behind the clear comes after it. No pairing is believed at once:
/// the device runs commands in order, so none after the send is the clear's result, or there was
/// nothing to clear.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Forgetting {
    /// The link it was sent over.
    over: LinkOver,
    /// The device's uptime in the last status counted: the one read before the send, then over
    /// USB the first newer one. `None` with none read.
    last_ms: Option<u32>,
    /// A status since the send read no pairing.
    cleared: bool,
    /// Over USB, a status newer than the send has read a pairing left.
    newer_seen: bool,
}

/// What a snapshot shows of a clear: the link `up`, `dropped` since the last, the device's
/// `status` as its uptime and pairings while up, and whether the link's fault is a stale pairing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) up: bool,
    pub(crate) dropped: bool,
    pub(crate) status: Option<(u32, u8)>,
    pub(crate) stale_bond: bool,
}

/// How a clear stands after a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Forgot {
    /// Nothing settles it yet.
    Waiting(Forgetting),
    /// The device dropped this phone for its pairing: the link closes.
    Dropped,
    /// Over USB or the simulator, a status since the send reads no pairing.
    Forgotten,
    /// Over USB or the simulator, a status since the send still reads one.
    NotForgotten,
}

impl Forgetting {
    /// A clear sent over `over`, the device's last status before it read at `uptime_ms`.
    pub(crate) const fn sent(over: LinkOver, uptime_ms: Option<u32>) -> Self {
        Self { over, last_ms: uptime_ms, cleared: false, newer_seen: false }
    }

    /// How the clear stands once `seen`. Only a status newer than the last counted counts. Over
    /// Bluetooth only evidence closes the link: a drop after such a status read no pairing, or a
    /// reconnect that met the phone's stale one. A drop alone may be range. Over USB a pairing left
    /// waits for a second newer status (the type's doc).
    pub(crate) fn heard(self, seen: Seen) -> Forgot {
        let newer = seen.status.filter(|(uptime, _)| self.last_ms.is_none_or(|at| *uptime > at));
        match self.over {
            LinkOver::Bluetooth => {
                let cleared = self.cleared || newer.is_some_and(|(_, bonds)| bonds == 0);
                if !seen.up && ((seen.dropped && cleared) || seen.stale_bond) {
                    Forgot::Dropped
                } else {
                    Forgot::Waiting(Self { cleared, ..self })
                }
            }
            LinkOver::Usb | LinkOver::Simulated => match newer {
                Some((_, 0)) => Forgot::Forgotten,
                Some(_) if self.newer_seen => Forgot::NotForgotten,
                Some((uptime, _)) => {
                    Forgot::Waiting(Self { last_ms: Some(uptime), newer_seen: true, ..self })
                }
                None => Forgot::Waiting(self),
            },
        }
    }
}

/// `anchored`, the window the device last reported, `elapsed` after the report.
#[must_use]
pub(crate) fn counted(anchored: PairingShown, elapsed: Duration) -> PairingShown {
    match anchored {
        PairingShown::Open { secs } => {
            let gone = u16::try_from(elapsed.as_secs()).unwrap_or(u16::MAX);
            PairingShown::Open { secs: secs.saturating_sub(gone) }
        }
        PairingShown::Closed | PairingShown::UntilBonded => anchored,
    }
}

/// Whole seconds until a held start would go, rounded up.
#[must_use]
pub(crate) fn retry_in_s(held_for: Option<Duration>) -> Option<u32> {
    held_for.map(|left| u32::try_from(left.as_millis().div_ceil(1000)).unwrap_or(u32::MAX))
}

/// The card's link line with the link down. The transport tries for it again by itself, one it
/// lost to USB included, except after the two causes it ends on: only the operator's Connect may
/// raise a pairing request (`wartui_bridge::ble`'s `//!`). A card shows those only while a capture
/// stops.
///
/// On iOS no retry mends a lost pairing either, since only the picker pairs there, so the card does
/// not promise one.
fn down_line(view: &View, host: Host) -> TextLine {
    let needs_operator = view.faults.iter().any(|fault| match fault {
        Fault::LinkDown(LinkFault { kind, .. }) => match kind {
            LinkFaultKind::NoBond | LinkFaultKind::PairingNotAccepted => true,
            LinkFaultKind::StaleBond | LinkFaultKind::NotBonded => {
                host.platform == HostPlatform::Ios
            }
            _ => false,
        },
        _ => false,
    });
    if needs_operator {
        TextLine::new(wording::LINK_DOWN, Tone::Fault)
    } else {
        TextLine::new(wording::RECONNECTING, Tone::Warning)
    }
}

/// The device card at `stage`, once the view has a device.
fn card(
    view: &View,
    over: LinkOver,
    pairing: Option<PairingShown>,
    units: Units,
    stage: Stage,
    host: Host,
) -> Option<BridgeCard> {
    let bridge = view.bridge.as_ref()?;
    let updating = stage == Stage::Updating;
    let status = view.bridge_status;
    let link = if view.link.up {
        TextLine::new(wording::device_link(over, view.link.host, host), Tone::Ok)
    } else {
        down_line(view, host)
    };
    let pairing = pairing.unwrap_or(PairingShown::Closed);
    let pairing_lock = if updating {
        Some(TextLine::new(update_words::UPDATE_RUNNING, Tone::Hint))
    } else if !view.link.up {
        Some(TextLine::new(wording::LINK_DOWN, Tone::Hint))
    } else if pairing == PairingShown::UntilBonded {
        Some(TextLine::new(wording::OPEN_UNTIL_BONDED, Tone::Hint))
    } else {
        None
    };
    let pairing_offered = match over {
        LinkOver::Usb | LinkOver::Simulated => true,
        LinkOver::Bluetooth => false,
    };
    // As the flow refuses it: a clear ends a Bluetooth link, a capture's with it.
    let forget_lock = match stage {
        Stage::NoBridge => Some(wording::CONNECT_FIRST),
        Stage::Connecting => Some(wording::NOT_ANSWERED),
        Stage::Updating => Some(update_words::UPDATE_RUNNING),
        Stage::WaitingForFix | Stage::Scanning | Stage::Stopping => Some(wording::SCAN_RUNNING),
        Stage::Idle | Stage::Summary => (!view.link.up).then_some(wording::LINK_DOWN),
    };
    let forget_confirm = std::iter::once(TextLine::new(wording::FORGET_CONFIRM, Tone::Text))
        .chain(
            wording::forget_follows(over, host)
                .into_iter()
                .map(|line| TextLine::new(line, Tone::Warning)),
        )
        .collect();
    Some(BridgeCard {
        name: TextLine::new(wording::device_name(&bridge.mac_tail), Tone::Text),
        link,
        firmware: TextLine::new(wording::device_firmware(&bridge.firmware), Tone::Text),
        uptime: status.map_or_else(
            || TextLine::new(wording::UPTIME_UNKNOWN, Tone::Hint),
            |status| TextLine::new(wording::uptime(status.uptime_ms), Tone::Text),
        ),
        temperature: status
            .and_then(|status| status.die_temp_c)
            .map(|c| TextLine::new(wording::temperature(c, units), Tone::Text)),
        fan: view.fan.map(|fan| TextLine::new(wording::fan(fan), Tone::Text)),
        sd: wording::sd(&view.settings.sd).map(|sd| TextLine::new(sd, Tone::Text)),
        bonds: status.map_or_else(
            || TextLine::new(wording::BONDS_UNKNOWN, Tone::Hint),
            |status| TextLine::new(wording::bonds(status.bonds), Tone::Text),
        ),
        pairing,
        pairing_lock,
        pairing_offered,
        forget_lock: forget_lock.map(|why| TextLine::new(why, Tone::Hint)),
        forget_confirm,
    })
}

/// A node's place on a carrier of `slots`, from 0: the silk number less one.
pub(crate) fn tile(row: &NodeRow, slots: u8) -> u8 {
    Slot::from_u8(row.slot.index)
        .map_or(row.slot.index, |slot| slot.bus() * (slots / 2) + slot.index())
}

/// A node's card, placed on a carrier of `slots`.
fn node(row: &NodeRow, slots: u8, units: Units, updating: bool) -> NodeCard {
    let firmware = row.firmware.as_ref().map_or_else(
        || TextLine::new("—", Tone::Hint),
        |firmware| {
            let tone = if firmware.update_to.is_some() { Tone::Warning } else { Tone::Text };
            TextLine::new(wording::node_firmware(firmware), tone)
        },
    );
    let share_tone = match &row.share {
        ShareShown::Channels { pending: true, .. }
        | ShareShown::Bluetooth { pending: true }
        | ShareShown::Idle => Tone::Hint,
        ShareShown::Channels { pending: false, .. } | ShareShown::Bluetooth { pending: false } => {
            Tone::Text
        }
        ShareShown::Unassigned => Tone::Warning,
    };
    NodeCard {
        slot: row.slot.index,
        tile: tile(row, slots),
        label: row.slot.label.clone(),
        status: TextLine::new(wording::status(row.status), wording::severity_tone(row.severity)),
        tail: row.mac_tail.clone().unwrap_or_else(|| "—".to_owned()),
        firmware,
        share: TextLine::new(wording::share(&row.share), share_tone),
        sightings: row.sightings,
        batches_lost: row.batches_lost,
        temperature: row.die_temp_c.map(|c| {
            if row.hot {
                TextLine::new(format!("{}, hot", wording::temperature(c, units)), Tone::Warning)
            } else {
                TextLine::new(wording::temperature(c, units), Tone::Text)
            }
        }),
        supply: row.supply_dropped.then(|| TextLine::new("supply dropped", Tone::Warning)),
        power_cycle_lock: updating
            .then_some(update_words::UPDATE_RUNNING)
            .or_else(|| wording::power_cycle_lock(row.power_cycle))
            .map(|why| TextLine::new(why, Tone::Hint)),
    }
}

/// The receiver card, while the device's receiver talks, with its sky while `sky`.
fn receiver(view: &View, sky: bool, units: Units) -> Option<ReceiverCard> {
    let (fix, _) = wording::bridge_receiver(view)?;
    let fixed = !matches!(fix, FixShown::Searching | FixShown::WaitingForSentences);
    let reported = view.receiver.as_ref().and_then(|receiver| receiver.sky.as_ref());
    Some(ReceiverCard {
        status: TextLine::new(wording::fix(fix), if fixed { Tone::Ok } else { Tone::Warning }),
        solution: reported.map_or_else(Vec::new, |reported| {
            wording::solution(reported, units)
                .into_iter()
                .map(|line| TextLine::new(line, Tone::Text))
                .collect()
        }),
        sky: reported.filter(|_| sky).map_or_else(Vec::new, |reported| {
            reported
                .satellites
                .iter()
                .map(|satellite| SkyRow {
                    system: wording::constellation(satellite.system).to_owned(),
                    prn: satellite.prn,
                    snr: satellite.snr,
                    used: satellite.used,
                })
                .collect()
        }),
    })
}

/// The problem `cause` names, connecting to `bridge` over `over`, or `None` for
/// `SeveralAdvertising`, which fills the picker instead.
pub(crate) fn problem(
    cause: Cause<'_>,
    bridge: Option<String>,
    over: Option<LinkOver>,
    host: Host,
) -> Option<Problem> {
    let (line, detail, remedy) = match cause {
        Cause::NotReady(why) => match why {
            NotReady::Down { reason, cause } | NotReady::Retried { reason, cause } => {
                return disconnect(*cause, reason, bridge, over, host);
            }
            NotReady::Closed => (fault(wording::LINK_CLOSED), vec![], Remedy::Retry),
            NotReady::SilentAfterPairing => not_answering(over),
            NotReady::PairingRanOut => {
                (fault(wording::PAIRING_NOT_ACCEPTED), vec![], Remedy::Retry)
            }
            NotReady::Incompatible(core) => incompatible(core.version, core.standing),
        },
        Cause::Survey(error) => match error.kind {
            RadioErrorKind::PoweredOff => {
                (fault(wording::BLUETOOTH_OFF), vec![], Remedy::TurnBluetoothOn)
            }
            RadioErrorKind::Unauthorized => {
                (fault(wording::BLUETOOTH_REFUSED), vec![], Remedy::GrantBluetooth)
            }
            RadioErrorKind::LocationRefused => location_refused(),
            RadioErrorKind::LocationOff => location_off(host),
            RadioErrorKind::NoAdapter => (fault(wording::no_bluetooth(host)), vec![], Remedy::Wait),
            // `crate::app` logs the radio's words.
            RadioErrorKind::NotBonded
            | RadioErrorKind::Disconnected
            | RadioErrorKind::NoService
            | RadioErrorKind::PeerForgotBond
            | RadioErrorKind::NoBond
            | RadioErrorKind::PairingFailed
            | RadioErrorKind::PairingNotAccepted
            | RadioErrorKind::Other => {
                let detail = wording::search_failed_detail(host).map(hint);
                (fault(wording::SEARCH_FAILED), detail.into_iter().collect(), Remedy::Retry)
            }
        },
        Cause::NoneHeard => none_advertising(),
        Cause::Silent => silent(over),
        Cause::Through => not_answering(over),
        Cause::Pairing => accept_pairing(host),
        Cause::ForgotAll => device_forgot(wording::forgot_all_detail(host), host),
    };
    Some(Problem { line, detail, remedy, bridge, over })
}

/// The problem a drop the transport named as `cause`, in its words `text`, gives.
fn disconnect(
    cause: DisconnectCause,
    text: &str,
    bridge: Option<String>,
    over: Option<LinkOver>,
    host: Host,
) -> Option<Problem> {
    let (line, detail, remedy) = match cause {
        DisconnectCause::RadioFailed => (
            fault(wording::radio_failed(host)),
            vec![hint(wording::RADIO_FAILED_DETAIL)],
            Remedy::Retry,
        ),
        DisconnectCause::RadioOff => {
            (fault(wording::BLUETOOTH_OFF), vec![], Remedy::TurnBluetoothOn)
        }
        DisconnectCause::NotAuthorized => {
            (fault(wording::BLUETOOTH_REFUSED), vec![], Remedy::GrantBluetooth)
        }
        DisconnectCause::LocationRefused => location_refused(),
        DisconnectCause::LocationOff => location_off(host),
        // The transport looked for the device it was told of.
        DisconnectCause::NotAdvertising => unreached(),
        DisconnectCause::SeveralAdvertising => return None,
        DisconnectCause::AwaitingPairing => accept_pairing(host),
        // A USB takeover comes only once the device has announced itself, never in the wait.
        DisconnectCause::AwaitingReady | DisconnectCause::UsbTookBridge => not_answering(over),
        DisconnectCause::NotBonded => refused(&wording::refused(host), host),
        DisconnectCause::MaybeNotBonded => match host.platform {
            // The link dropped as the phone paired, which range also does.
            HostPlatform::Android => refused(&wording::may_have_refused(host), host),
            // No connect pairs there, so it was range or the device's restart.
            HostPlatform::Ios => unreached(),
        },
        DisconnectCause::StaleBond => device_forgot(&wording::stale_detail(host), host),
        // The operator's TRY AGAIN connects as their Connect does, which may pair, and the device
        // takes the pairing inside its window.
        DisconnectCause::NoBond => (
            fault(wording::phone_forgot(host)),
            vec![hint(wording::phone_forgot_detail(host))],
            Remedy::Retry,
        ),
        // TRY AGAIN raises the request again.
        DisconnectCause::PairingNotAccepted => {
            (fault(wording::PAIRING_NOT_ACCEPTED), vec![], Remedy::Retry)
        }
        DisconnectCause::Other => {
            let line = wording::unnamed(text, host);
            if line == wording::UNREACHED {
                unreached()
            } else {
                let silent = line == wording::NO_ANSWER;
                let detail = silent.then(|| hint(wording::NO_ANSWER_DETAIL));
                (fault(line), detail.into_iter().collect(), Remedy::Retry)
            }
        }
    };
    Some(Problem { line, detail, remedy, bridge, over })
}

/// The phone searches for the device only for an app allowed its precise location.
fn location_refused() -> (TextLine, Vec<TextLine>, Remedy) {
    (fault(wording::SEARCH_NEEDS_PRECISE_LOCATION), vec![], Remedy::GrantLocation)
}

/// The phone searches for the device only with its location on.
fn location_off(host: Host) -> (TextLine, Vec<TextLine>, Remedy) {
    (fault(wording::search_needs_location_on(host)), vec![], Remedy::TurnLocationOn)
}

/// The operator's own search heard no device advertising ([`Cause::NoneHeard`]).
fn none_advertising() -> (TextLine, Vec<TextLine>, Remedy) {
    let detail = wording::NONE_ADVERTISING_DETAIL.into_iter().map(hint).collect();
    (fault(wording::NONE_ADVERTISING), detail, Remedy::Retry)
}

/// The device dropped its pairing with this phone, as `detail` goes on to say. Android's operator
/// forgets the device in Bluetooth settings, and iOS's picks it again (the module's `//!`).
fn device_forgot(detail: &str, host: Host) -> (TextLine, Vec<TextLine>, Remedy) {
    let remedy = match host.platform {
        HostPlatform::Android => Remedy::ForgetInSystemSettings,
        HostPlatform::Ios => Remedy::Retry,
    };
    (fault(wording::forgot(host)), vec![hint(detail)], remedy)
}

/// The device refused this phone, or may have, as `line` says: a pairing window asked for. On iOS
/// TRY AGAIN then picks the device again (the module's `//!`).
fn refused(line: &str, host: Host) -> (TextLine, Vec<TextLine>, Remedy) {
    match host.platform {
        HostPlatform::Android => {
            let detail = wording::refused_detail(host).into_iter().map(hint).collect();
            (fault(line), detail, Remedy::PowerCycleBridge)
        }
        HostPlatform::Ios => (fault(line), vec![hint(wording::pick_again_detail())], Remedy::Retry),
    }
}

/// The pairing request waits on the operator. Android may post it as a notification, and says so.
/// iOS asks in an alert on screen, which needs no hint.
fn accept_pairing(host: Host) -> (TextLine, Vec<TextLine>, Remedy) {
    let line = TextLine::new(wording::accept_pairing(host), Tone::Warning);
    let detail = match host.platform {
        HostPlatform::Android => vec![hint(wording::PAIRING_MAY_NOTIFY)],
        HostPlatform::Ios => Vec::new(),
    };
    (line, detail, Remedy::AcceptPairing)
}

/// The device looked for has given no sign of itself: a round that names nothing, a connect that
/// did not reach it, or a scan that did not hear it. One problem for all three, the same to a word,
/// so the box holds still while the transport retries. A warning, since the app keeps trying by
/// itself. TRY AGAIN is offered from the first, so no button comes partway.
fn unreached() -> (TextLine, Vec<TextLine>, Remedy) {
    let detail = wording::UNREACHED_DETAIL.into_iter().map(hint).collect();
    (TextLine::new(wording::UNREACHED, Tone::Warning), detail, Remedy::Retry)
}

/// Nothing heard yet, on a link that may still be opening ([`Cause::Silent`]). So over Bluetooth
/// the line does not say it is connected ([`unreached`]). Over USB it says what a link up does
/// ([`not_answering`]).
fn silent(over: Option<LinkOver>) -> (TextLine, Vec<TextLine>, Remedy) {
    match over {
        Some(LinkOver::Usb) => not_answering(over),
        Some(LinkOver::Bluetooth | LinkOver::Simulated) | None => unreached(),
    }
}

/// A link up and no announcement yet, so nothing to tap. Over Bluetooth a USB host may hold the
/// device. Over USB this phone is that host, and the transport says soon if the device is silent.
/// A round that names nothing does not know the link is up: it is [`silent`]'s.
fn not_answering(over: Option<LinkOver>) -> (TextLine, Vec<TextLine>, Remedy) {
    let warning = |text| TextLine::new(text, Tone::Warning);
    match over {
        Some(LinkOver::Usb) => (warning(wording::NOT_ANSWERED), vec![], Remedy::Wait),
        Some(LinkOver::Bluetooth | LinkOver::Simulated) | None => {
            (warning(wording::NOT_ANSWERING), vec![hint(wording::usb_may_hold())], Remedy::Wait)
        }
    }
}

/// A device on firmware `bridge`, standing as `standing` against this app.
fn incompatible(bridge: Version, standing: Standing) -> (TextLine, Vec<TextLine>, Remedy) {
    let line = fault(wording::both_versions(bridge, BRIDGE_VERSION));
    let (fix, remedy) = match standing {
        Standing::Apart { older: End::Bridge } => (wording::UPDATE_DEVICE, Remedy::UpdateBridge),
        Standing::Apart { older: End::Host } => (wording::UPDATE_APP, Remedy::UpdateApp),
        // The last two are never incompatible, and read as a build this one cannot read.
        Standing::OtherBuild | Standing::Same | Standing::Fewer { .. } => {
            (wording::FLASH_THIS_BUILD, Remedy::UpdateBridge)
        }
    };
    (line, vec![hint(fix)], remedy)
}

fn fault(text: impl Into<String>) -> TextLine {
    TextLine::new(text, Tone::Fault)
}

fn hint(text: impl Into<String>) -> TextLine {
    TextLine::new(text, Tone::Hint)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use wartui_app::settings::Link;
    use wartui_app::view::Note;
    use wartui_bridge::reasons::{ANSWERED, NOT_ATTACHED, USB_DROPPED};
    use wartui_bridge::{BridgeCore, BridgeInfo, TransportError};
    use wartui_core::engine::{
        BridgeStatus, EngineConfig, FleetEngine, NodeState, NodeView, Now, Snapshot, StoreStats,
    };
    use wartui_core::gps::{GpsCounters, GpsStatus, GpsView};
    use wartui_core::nmea::Sky;
    use wartui_core::record::HostLink;
    use wartui_proto::bus::{Board, Capabilities, NodeBoard};
    use wartui_proto::link::{BluetoothStatus, LoopPhase, PairWindow, Trial};
    use wartui_proto::reset::ResetCause;

    use super::*;
    use crate::host::HostForm;

    /// The device the snapshots announce.
    const DEVICE: Mac = [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24];

    /// A snapshot of `DEVICE` on `board`, announced and reporting, the link up, and `nodes`
    /// heartbeating in the slots those bytes name.
    fn snapshot(board: NodeBoard, nodes: &[u8]) -> Snapshot {
        let now = Now { mono: Instant::now(), unix_ms: 1_777_642_477_000 };
        let engine = FleetEngine::new(EngineConfig::default(), now);
        let mut snapshot = engine.snapshot(now, StoreStats::default());
        snapshot.bridge = Some(BridgeInfo {
            mac: DEVICE,
            fw_version: "0.7.0".to_owned(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            uptime_ms: 1_000,
            node_board: board,
            radio: None,
            image: None,
            version: BRIDGE_VERSION,
            trial: Trial::Settled,
        });
        snapshot.link_up = true;
        snapshot.bridge_status = Some(BridgeStatus {
            rx_count: 0,
            dropped_tx: 0,
            dropped_since_attach: 0,
            uptime_ms: 8_040_000,
            fan: None,
            sd: None,
            bluetooth: BluetoothStatus { bonds: 1, ..BluetoothStatus::default() },
            health: Default::default(),
        });
        snapshot.nodes = nodes.iter().map(|&byte| node(byte, now)).collect();
        snapshot.alive = snapshot.nodes.len();
        snapshot.assignable = snapshot.nodes.len();
        snapshot
    }

    /// A heartbeating C5 in the slot `byte` names.
    fn node(byte: u8, now: Now) -> NodeView {
        let slot = Slot::from_u8(byte).expect("a slot");
        let mut state = NodeState::new(slot, now);
        state.mac = Some([0x02, 0x00, 0x5E, 0x10, 0x57, byte]);
        state.last_heartbeat = Some(now.mono);
        state.capabilities = Some(Capabilities::here(Board::Esp32c5));
        NodeView {
            state,
            alive: true,
            on_bus: true,
            assignable: true,
            share: None,
            adopted: false,
            starting: false,
        }
    }

    fn view(snapshot: &Snapshot) -> View {
        View::of(snapshot, Link::Bluetooth)
    }

    /// The tab at `stage` over Bluetooth, with the window as given.
    fn shown(stage: Stage, view: &View, pairing: Option<PairingShown>) -> DeviceModel {
        let connect = ConnectModel::default();
        model(
            stage,
            Some(LinkOver::Bluetooth),
            Some(view),
            &connect,
            pairing,
            false,
            Units::default(),
            UpdateShown::default(),
            Host::ANDROID_PHONE,
        )
    }

    fn down(reason: &str, cause: DisconnectCause) -> NotReady {
        NotReady::Down { reason: reason.to_owned(), cause }
    }

    /// The problem `why` names on the way to `96:C4`.
    fn ended(why: &NotReady) -> Problem {
        problem(
            Cause::NotReady(why),
            Some("96:C4".to_owned()),
            Some(LinkOver::Bluetooth),
            Host::ANDROID_PHONE,
        )
        .expect("a problem")
    }

    fn incompatible(version: Version, standing: Standing) -> NotReady {
        NotReady::Incompatible(BridgeCore {
            mac: DEVICE,
            image: None,
            version,
            trial: Trial::Settled,
            uptime_ms: 1_000,
            standing,
        })
    }

    fn texts(lines: &[TextLine]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn device_model_lists_idle_nodes_when_no_capture_runs() {
        let view = view(&snapshot(NodeBoard::Carrier14, &[0, 1]));
        let shown = shown(Stage::Idle, &view, None);
        let labels: Vec<&str> = shown.nodes.iter().map(|node| node.label.as_str()).collect();
        assert_eq!(labels, ["N1", "N2"]);
        assert_eq!(shown.nodes[0].tail, "57:00");
        assert_eq!(shown.nodes_line.text, wording::status_counts(&[view.nodes[0].status; 2]));
        assert_eq!(shown.disconnect_confirm, None);
    }

    #[test]
    fn device_model_names_bridge_by_its_last_two_octets_when_one_is_heard() {
        let view = view(&snapshot(NodeBoard::Carrier14, &[]));
        let card = shown(Stage::Idle, &view, None).bridge.expect("a device card");
        assert_eq!(card.name.text, "device 9D:24");
        assert_eq!(card.link.text, "bluetooth");
        assert_eq!(card.firmware.text, "firmware 0.7.0");
        assert_eq!(card.uptime.text, "up 2 h 14 min");
        assert_eq!(card.bonds, TextLine::new("bonds 1 of 4", Tone::Text));
    }

    #[test]
    fn device_card_says_bonds_unknown_when_link_is_down() {
        let view = dropped(DisconnectCause::Other);
        let card = shown(Stage::Idle, &view, None).bridge.expect("a device card");
        assert_eq!(card.bonds, TextLine::new("bonds unknown", Tone::Hint));
    }

    #[test]
    fn device_card_says_bonds_unknown_when_no_status_has_come() {
        let mut snapshot = snapshot(NodeBoard::Carrier14, &[]);
        snapshot.bridge_status = None;
        let card = shown(Stage::Idle, &view(&snapshot), None).bridge.expect("a device card");
        assert_eq!(card.bonds, TextLine::new("bonds unknown", Tone::Hint));
    }

    #[test]
    fn device_card_counts_no_bonds_when_status_reads_none() {
        let mut snapshot = snapshot(NodeBoard::Carrier14, &[]);
        let status = snapshot.bridge_status.as_mut().expect("a status");
        status.bluetooth.bonds = 0;
        let card = shown(Stage::Idle, &view(&snapshot), None).bridge.expect("a device card");
        assert_eq!(card.bonds, TextLine::new("bonds 0 of 4", Tone::Text));
    }

    /// `DEVICE` announced, its link down as `cause` says, and rows lost beside it.
    fn dropped(cause: DisconnectCause) -> View {
        let mut snapshot = snapshot(NodeBoard::Carrier14, &[]);
        snapshot.link_up = false;
        snapshot.link_error = Some("the transport's account".to_owned());
        snapshot.link_cause = Some(cause);
        let mut view = view(&snapshot);
        view.faults.push(Fault::StoreDropped { rows: 3 });
        view.notes.push(Note::DeafRecalibrated { node: "N4".to_owned(), channels: vec![6] });
        view
    }

    fn header(view: &View) -> TextLine {
        wording::link_line(Some(LinkOver::Bluetooth), Some(view), None, Host::ANDROID_PHONE)
    }

    #[test]
    fn link_line_keeps_saying_the_connection_dropped_when_reconnects_fail() {
        let why = |host, reason: &str| {
            let mut view = dropped(DisconnectCause::Other);
            let link = LinkFault { kind: LinkFaultKind::Other, detail: reason.to_owned() };
            view.faults = vec![Fault::LinkDown(link)];
            wording::link_line(Some(LinkOver::Bluetooth), Some(&view), None, host).text
        };
        for host in [Host::ANDROID_PHONE, Host::IPHONE, Host::IPAD] {
            let first = why(host, "the Bluetooth connection dropped");
            assert_eq!(first, "link down: the Bluetooth connection dropped");
            let away =
                "could not connect to 44:C0 in 10s; check the device is powered and in range";
            assert_eq!(why(host, away), first, "{host:?}");
        }
        // A cause the operator has to act on still shows.
        let off = wording::link_line(
            Some(LinkOver::Bluetooth),
            Some(&dropped(DisconnectCause::RadioOff)),
            None,
            Host::IPHONE,
        );
        assert_eq!(off.text, "link down: Bluetooth is off");
    }

    #[test]
    fn device_card_names_bluetooth_when_up_on_android_alone() {
        let on = |host, mtu| {
            wording::device_link(
                LinkOver::Bluetooth,
                wartui_app::view::HostShown::Bluetooth { mtu },
                host,
            )
        };
        assert_eq!(on(Host::ANDROID_PHONE, Some(247)), "bluetooth, MTU 247");
        assert_eq!(on(Host::ANDROID_PHONE, None), "bluetooth");
        assert_eq!(on(Host::IPHONE, Some(247)), "MTU 247");
        assert_eq!(on(Host::IPHONE, None), "connected");
    }

    #[test]
    fn link_line_names_bluetooth_when_up_on_android_alone() {
        let view = view(&snapshot(NodeBoard::Carrier14, &[]));
        let tail = &view.bridge.as_ref().expect("a device").mac_tail;
        for (host, line) in [
            (Host::ANDROID_PHONE, format!("BT {tail} up")),
            (Host::IPHONE, format!("{tail} up")),
            (Host::IPAD, format!("{tail} up")),
        ] {
            let header = wording::link_line(Some(LinkOver::Bluetooth), Some(&view), None, host);
            assert_eq!(header, TextLine::new(line, Tone::Ok), "{host:?}");
        }
    }

    #[test]
    fn device_model_leaves_why_the_link_is_down_to_the_header_when_a_fault_names_it() {
        let view = dropped(DisconnectCause::StaleBond);
        let why = wording::fault(&view.faults[0], Host::ANDROID_PHONE);
        assert_eq!(header(&view), TextLine::new(why, Tone::Fault));

        let shown = shown(Stage::Idle, &view, None);
        assert_eq!(
            texts(&shown.faults),
            [wording::fault(&Fault::StoreDropped { rows: 3 }, Host::ANDROID_PHONE)]
        );
        assert_eq!(shown.notes.len(), view.notes.len(), "{:?}", shown.notes);
        let link = shown.bridge.expect("a device card").link;
        assert_eq!(link, TextLine::new(wording::RECONNECTING, Tone::Warning));
    }

    #[test]
    fn device_model_leaves_usb_holding_the_device_to_the_header_when_link_is_down() {
        let view = dropped(DisconnectCause::UsbTookBridge);
        let why = wording::note(&Note::UsbHoldsBridge);
        assert_eq!(header(&view), TextLine::new(why.clone(), Tone::Warning));

        let shown = shown(Stage::Idle, &view, None);
        let told = texts(&shown.notes);
        assert!(!told.contains(&why.as_str()), "{told:?}");
        assert_eq!(told.len(), view.notes.len() - 1, "{told:?}");
        assert_eq!(shown.faults.len(), view.faults.len());
        let link = shown.bridge.expect("a device card").link;
        assert_eq!(link, TextLine::new(wording::RECONNECTING, Tone::Warning));
    }

    #[test]
    fn device_model_keeps_what_the_header_does_not_say_when_link_is_down() {
        // The header says only `link down` for each.
        for cause in [DisconnectCause::AwaitingPairing, DisconnectCause::AwaitingReady] {
            let view = dropped(cause);
            assert_eq!(header(&view).text, wording::LINK_DOWN);
            let shown = shown(Stage::Idle, &view, None);
            assert_eq!(shown.notes.len(), view.notes.len(), "{cause:?}");
            assert_eq!(shown.faults.len(), view.faults.len(), "{cause:?}");
        }

        let mut snapshot = snapshot(NodeBoard::Carrier14, &[]);
        let NotReady::Incompatible(core) =
            incompatible(Version::new(0, 1, 0), Standing::Apart { older: End::Bridge })
        else {
            unreachable!("built incompatible")
        };
        (snapshot.link_up, snapshot.bridge, snapshot.incompatible) = (false, None, Some(core));
        let view = view(&snapshot);
        assert_eq!(header(&view).text, wording::LINK_DOWN);
        let shown = shown(Stage::Idle, &view, None);
        assert_eq!(texts(&shown.faults), [wording::fault(&view.faults[0], Host::ANDROID_PHONE)]);
        assert_eq!(shown.bridge, None, "a device this app cannot read has no card");
    }

    #[test]
    fn device_card_does_not_say_reconnecting_on_ios_when_the_pairing_is_lost() {
        for cause in [DisconnectCause::StaleBond, DisconnectCause::NotBonded] {
            let link = |host| down_line(&dropped(cause), host);
            let down = TextLine::new(wording::LINK_DOWN, Tone::Fault);
            assert_eq!(link(Host::IPHONE), down, "{cause:?}");
            let trying = TextLine::new(wording::RECONNECTING, Tone::Warning);
            assert_eq!(link(Host::ANDROID_PHONE), trying, "{cause:?}");
        }
        let away = down_line(&dropped(DisconnectCause::MaybeNotBonded), Host::IPHONE);
        assert_eq!(away.text, wording::RECONNECTING);
    }

    #[test]
    fn device_card_does_not_say_reconnecting_when_the_transport_has_ended() {
        for cause in [DisconnectCause::NoBond, DisconnectCause::PairingNotAccepted] {
            let shown = shown(Stage::Stopping, &dropped(cause), None);
            let link = shown.bridge.expect("a device card").link;
            assert_eq!(link, TextLine::new(wording::LINK_DOWN, Tone::Fault), "{cause:?}");
        }
    }

    #[test]
    fn device_model_keys_a_nearby_bridge_by_its_two_octets_when_surveyed() {
        let heard = nearby(&[[0x96, 0xC4], [0x9D, 0x24], [0x96, 0xC4]], Some(DEVICE));
        let keys: Vec<(&str, &str, bool)> = heard
            .iter()
            .map(|bridge| (bridge.name.as_str(), bridge.key.as_str(), bridge.remembered))
            .collect();
        assert_eq!(keys, [("wartui 96:C4", "96:C4", false), ("wartui 9D:24", "9D:24", true)]);
        assert_eq!(key_of(DEVICE), "9D:24");
    }

    #[test]
    fn device_model_offers_bluetooth_settings_when_bridge_forgot_this_phone() {
        let problem = ended(&down("the bond is stale", DisconnectCause::StaleBond));
        assert_eq!(problem.line.text, wording::FORGOT);
        assert_eq!(texts(&problem.detail), [wording::forgot_detail(Host::ANDROID_PHONE)]);
        assert_eq!(problem.remedy, Remedy::ForgetInSystemSettings);
        assert_eq!(problem.bridge.as_deref(), Some("96:C4"));
        assert_eq!(problem.over, Some(LinkOver::Bluetooth));
    }

    #[test]
    fn device_problem_offers_retry_when_phone_holds_no_pairing() {
        // TRY AGAIN connects to the device named, as the operator's Connect does, which may pair.
        let problem = ended(&down("no bond", DisconnectCause::NoBond));
        assert_eq!(problem.line.text, wording::phone_forgot(Host::ANDROID_PHONE));
        assert_eq!(texts(&problem.detail), [wording::phone_forgot_detail(Host::ANDROID_PHONE)]);
        assert_eq!(problem.remedy, Remedy::Retry);
        assert_eq!(problem.bridge.as_deref(), Some("96:C4"));
        assert_eq!(problem.over, Some(LinkOver::Bluetooth));
    }

    #[test]
    fn device_problem_offers_retry_and_never_settings_when_pairing_is_gone_on_ios() {
        const CYCLE: &str =
            "power-cycle the device, then tap TRY AGAIN within 2 minutes to pair again";
        let poison = "GATT status 257 CCCD D-Bus os error 16";
        let stale = down(poison, DisconnectCause::StaleBond);
        let retried =
            NotReady::Retried { reason: poison.to_owned(), cause: DisconnectCause::StaleBond };
        let none = down(poison, DisconnectCause::NoBond);
        let refused = down(poison, DisconnectCause::NotBonded);
        let cases = |noun: &str| {
            let dropped = format!("the device no longer has a pairing with this {noun}");
            let forgot = format!("this {noun} no longer has a pairing with the device");
            let all = "the device forgot every pairing: tap TRY AGAIN to pair again";
            [
                (Cause::NotReady(&stale), dropped.clone(), CYCLE),
                (Cause::NotReady(&retried), dropped.clone(), CYCLE),
                (Cause::NotReady(&none), forgot, CYCLE),
                (Cause::NotReady(&refused), format!("the device refused this {noun}"), CYCLE),
                (Cause::ForgotAll, dropped, all),
            ]
        };
        for (host, noun) in [(Host::IPHONE, "phone"), (Host::IPAD, "iPad")] {
            for (cause, line, detail) in cases(noun) {
                assert!(cause.is_unpaired(), "{cause:?}");
                let bridge = Some("96:C4".to_owned());
                let problem =
                    problem(cause, bridge, Some(LinkOver::Bluetooth), host).expect("a problem");
                assert_eq!(problem.line, fault(line), "{cause:?}");
                assert_eq!(problem.detail, [hint(detail)], "{cause:?}");
                assert_eq!(problem.remedy, Remedy::Retry, "{cause:?}");
                phone_plain(&problem.line.text);
                phone_plain(&problem.detail[0].text);
            }
        }
    }

    #[test]
    fn device_problem_says_not_answering_when_link_drops_as_if_unpaired_on_ios() {
        // No connect pairs there, so the drop is range's or a restart's.
        let why = down("dropped", DisconnectCause::MaybeNotBonded);
        for host in [Host::IPHONE, Host::IPAD] {
            let over = Some(LinkOver::Bluetooth);
            let problem = problem(Cause::NotReady(&why), None, over, host).expect("a problem");
            assert_eq!((problem.line, problem.detail, problem.remedy), unreached());
        }
    }

    #[test]
    fn device_problem_names_no_bluetooth_settings_when_any_cause_ends_link_on_ios() {
        for host in [Host::IPHONE, Host::IPAD] {
            for cause in EVERY_CAUSE {
                let why = down("x", cause);
                let over = Some(LinkOver::Bluetooth);
                let Some(problem) = problem(Cause::NotReady(&why), None, over, host) else {
                    assert_eq!(cause, DisconnectCause::SeveralAdvertising);
                    continue;
                };
                assert_ne!(problem.remedy, Remedy::ForgetInSystemSettings, "{cause:?}");
                for line in std::iter::once(&problem.line).chain(&problem.detail) {
                    assert!(!line.text.contains("Bluetooth settings"), "{cause:?} {}", line.text);
                }
            }
        }
    }

    #[test]
    fn device_cause_is_unpaired_only_when_a_pairing_is_gone() {
        for cause in EVERY_CAUSE {
            let gone = matches!(
                cause,
                DisconnectCause::StaleBond | DisconnectCause::NoBond | DisconnectCause::NotBonded
            );
            assert_eq!(Cause::NotReady(&down("x", cause)).is_unpaired(), gone, "{cause:?}");
        }
        for cause in [Cause::NoneHeard, Cause::Silent, Cause::Pairing, Cause::Through] {
            assert!(!cause.is_unpaired(), "{cause:?}");
        }
    }

    #[test]
    fn device_octets_are_the_keys_when_key_names_two() {
        assert_eq!(octets_of("96:C4"), Some([0x96, 0xC4]));
        assert_eq!(octets_of(&key_of(DEVICE)), Some([0x9D, 0x24]));
    }

    #[test]
    fn device_problem_offers_retry_when_pairing_request_is_not_accepted() {
        let poison = "GATT status 257 CCCD D-Bus os error 16";
        let problem = ended(&down(poison, DisconnectCause::PairingNotAccepted));
        assert_eq!(problem.line, fault("the pairing request was not accepted"));
        assert_eq!(problem.detail, []);
        assert_eq!(problem.remedy, Remedy::Retry);
        assert_eq!(problem.bridge.as_deref(), Some("96:C4"));
        assert_eq!(problem.over, Some(LinkOver::Bluetooth));
    }

    #[test]
    fn device_model_says_the_request_may_be_a_notification_when_pairing_waits() {
        let waiting = down("pairing", DisconnectCause::AwaitingPairing);
        for cause in [Cause::Pairing, Cause::NotReady(&waiting)] {
            let problem = problem(cause, None, Some(LinkOver::Bluetooth), Host::ANDROID_PHONE)
                .expect("a problem");
            assert_eq!(
                problem.line.text,
                wording::accept_pairing(Host::ANDROID_PHONE),
                "{cause:?}"
            );
            assert_eq!(problem.remedy, Remedy::AcceptPairing, "{cause:?}");
            assert_eq!(problem.detail, [hint(wording::PAIRING_MAY_NOTIFY)], "{cause:?}");
        }
    }

    #[test]
    fn device_problem_gives_no_notification_hint_when_pairing_waits_on_ios() {
        // iOS asks in an alert on screen.
        let waiting = down("pairing", DisconnectCause::AwaitingPairing);
        let iphone = Host { form: HostForm::Phone, platform: HostPlatform::Ios };
        for host in [iphone, Host::IPAD] {
            for cause in [Cause::Pairing, Cause::NotReady(&waiting)] {
                let problem =
                    problem(cause, None, Some(LinkOver::Bluetooth), host).expect("a problem");
                assert_eq!(problem.line.text, wording::accept_pairing(host), "{cause:?}");
                assert_eq!(problem.remedy, Remedy::AcceptPairing, "{cause:?}");
                assert_eq!(problem.detail, [], "{cause:?}");
            }
        }
    }

    #[test]
    fn device_model_says_power_cycle_the_bridge_when_it_refuses_an_unbonded_phone() {
        let causes = [
            (DisconnectCause::NotBonded, wording::refused(Host::ANDROID_PHONE)),
            (DisconnectCause::MaybeNotBonded, wording::may_have_refused(Host::ANDROID_PHONE)),
        ];
        for (cause, line) in causes {
            let problem = ended(&NotReady::Retried { reason: "refused".to_owned(), cause });
            assert_eq!(problem.line.text, line, "{cause:?}");
            assert_eq!(problem.remedy, Remedy::PowerCycleBridge, "{cause:?}");
            assert_eq!(
                texts(&problem.detail),
                wording::refused_detail(Host::ANDROID_PHONE),
                "{cause:?}"
            );
            assert!(problem.detail[0].text.contains("within 2 minutes"), "{:?}", problem.detail);
            assert!(problem.detail[1].text.contains("forget the device"), "{:?}", problem.detail);
        }
    }

    #[test]
    fn device_model_counts_down_window_when_pairing_is_opened() {
        let opened = PairingShown::from(PairWindow::Open { secs: 120 });
        assert_eq!(counted(opened, Duration::from_millis(5_900)), PairingShown::Open { secs: 115 });
        assert_eq!(counted(opened, Duration::from_secs(300)), PairingShown::Open { secs: 0 });
        let view = view(&snapshot(NodeBoard::Carrier14, &[]));
        let card = shown(Stage::Idle, &view, Some(PairingShown::Open { secs: 115 }))
            .bridge
            .expect("a device card");
        assert_eq!(card.pairing, PairingShown::Open { secs: 115 });
        assert_eq!(card.pairing_lock, None);
    }

    #[test]
    fn device_model_shows_window_open_with_no_countdown_when_bridge_holds_no_bond() {
        let unbonded = PairingShown::from(PairWindow::UntilBonded);
        assert_eq!(counted(unbonded, Duration::from_secs(300)), PairingShown::UntilBonded);
        let view = view(&snapshot(NodeBoard::Carrier14, &[]));
        let card = shown(Stage::Idle, &view, Some(unbonded)).bridge.expect("a device card");
        assert_eq!(card.pairing, PairingShown::UntilBonded);
        let lock = card.pairing_lock.map(|line| line.text);
        assert_eq!(lock.as_deref(), Some(wording::OPEN_UNTIL_BONDED));
    }

    /// The device card at `Idle` over `over`, the window closed.
    fn card_over(over: LinkOver) -> BridgeCard {
        let view = view(&snapshot(NodeBoard::Carrier14, &[]));
        model(
            Stage::Idle,
            Some(over),
            Some(&view),
            &ConnectModel::default(),
            None,
            false,
            Units::default(),
            UpdateShown::default(),
            Host::ANDROID_PHONE,
        )
        .bridge
        .expect("a device card")
    }

    #[test]
    fn device_model_offers_pairing_when_linked_over_usb() {
        assert!(card_over(LinkOver::Usb).pairing_offered);
    }

    #[test]
    fn device_model_hides_pairing_when_linked_over_bluetooth() {
        // The device advertises to nobody while this phone holds its one Bluetooth connection.
        let card = card_over(LinkOver::Bluetooth);
        assert!(!card.pairing_offered);
        assert_eq!(card.pairing_lock, None);
    }

    #[test]
    fn device_model_offers_pairing_when_simulated() {
        assert!(card_over(LinkOver::Simulated).pairing_offered);
    }

    #[test]
    fn device_model_gives_a_problem_when_asked_for_any_cause() {
        let causes = [
            DisconnectCause::Other,
            DisconnectCause::UsbTookBridge,
            DisconnectCause::AwaitingPairing,
            DisconnectCause::AwaitingReady,
            DisconnectCause::NotBonded,
            DisconnectCause::MaybeNotBonded,
            DisconnectCause::RadioFailed,
            DisconnectCause::RadioOff,
            DisconnectCause::NotAuthorized,
            DisconnectCause::LocationRefused,
            DisconnectCause::LocationOff,
            DisconnectCause::StaleBond,
            DisconnectCause::NoBond,
            DisconnectCause::PairingNotAccepted,
            DisconnectCause::NotAdvertising,
        ];
        let mut ends: Vec<NotReady> = causes.iter().map(|&cause| down("dropped", cause)).collect();
        ends.extend([NotReady::Closed, NotReady::SilentAfterPairing, NotReady::PairingRanOut]);
        let standings = [
            Standing::Same,
            Standing::Fewer { older: End::Bridge },
            Standing::Fewer { older: End::Host },
            Standing::Apart { older: End::Bridge },
            Standing::Apart { older: End::Host },
            Standing::OtherBuild,
        ];
        ends.extend(standings.map(|standing| incompatible(BRIDGE_VERSION, standing)));
        let errors: Vec<RadioError> = EVERY_RADIO_ERROR
            .iter()
            .map(|&kind| RadioError::new(kind, "the stack's words"))
            .collect();
        let mut all: Vec<Cause<'_>> = ends.iter().map(Cause::NotReady).collect();
        all.extend(errors.iter().map(Cause::Survey));
        all.extend([
            Cause::NoneHeard,
            Cause::Silent,
            Cause::Pairing,
            Cause::Through,
            Cause::ForgotAll,
        ]);
        for cause in all {
            let problem = problem(cause, None, None, Host::ANDROID_PHONE).expect("a problem");
            assert!(!problem.line.text.is_empty(), "{cause:?}");
            assert!(!problem.line.text.contains("bridge"), "{cause:?}: {}", problem.line.text);
        }
        let several = down("several", DisconnectCause::SeveralAdvertising);
        assert_eq!(
            problem(Cause::NotReady(&several), None, None, Host::ANDROID_PHONE),
            None,
            "the picker fills"
        );
    }

    #[test]
    fn device_model_says_a_usb_host_may_hold_the_bridge_when_it_does_not_answer() {
        let waiting = down("connected, waiting", DisconnectCause::AwaitingReady);
        let silent = NotReady::SilentAfterPairing;
        let taken = down("taken", DisconnectCause::UsbTookBridge);
        // The link is up in each.
        let causes = [
            Cause::Through,
            Cause::NotReady(&waiting),
            Cause::NotReady(&taken),
            Cause::NotReady(&silent),
        ];
        for cause in causes {
            let problem = problem(cause, None, Some(LinkOver::Bluetooth), Host::ANDROID_PHONE)
                .expect("a problem");
            assert_eq!(problem.line.text, wording::NOT_ANSWERING, "{cause:?}");
            assert_eq!(problem.remedy, Remedy::Wait, "{cause:?}");
            let detail = texts(&problem.detail);
            assert_eq!(detail, ["if it is in use over USB, disconnect USB and wait 15 s"]);
        }
    }

    #[test]
    fn device_model_does_not_say_connected_when_a_round_names_nothing() {
        // The link may still be opening, or be up with the device held over USB.
        for over in [Some(LinkOver::Bluetooth), Some(LinkOver::Simulated), None] {
            let problem =
                problem(Cause::Silent, None, over, Host::ANDROID_PHONE).expect("a problem");
            let line = TextLine::new("the device is not answering", Tone::Warning);
            assert_eq!(problem.line, line, "{over:?}");
            assert_eq!(problem.remedy, Remedy::Retry, "{over:?}");
            let detail = texts(&problem.detail);
            assert_eq!(
                detail,
                [
                    "check it is powered and in range",
                    "if another phone or computer is using it, disconnect it there",
                ]
            );
        }
    }

    #[test]
    fn device_model_gives_one_problem_when_device_is_not_reached() {
        let label = "44:C0";
        let failed = wartui_bridge::reasons::connect_failed(label);
        let timed_out = wartui_bridge::reasons::connect_timed_out(label, 10, false, false);
        let not_found = TransportError::NotFound { bridge: Some("44:C0".to_owned()), secs: 12 };
        let ends = [
            (failed, DisconnectCause::Other),
            (timed_out, DisconnectCause::Other),
            (not_found.to_string(), DisconnectCause::NotAdvertising),
        ];
        let over = Some(LinkOver::Bluetooth);
        let bridge = || Some("44:C0".to_owned());
        let silent =
            problem(Cause::Silent, bridge(), over, Host::ANDROID_PHONE).expect("a problem");
        for (reason, cause) in ends {
            for why in [
                NotReady::Down { reason: reason.clone(), cause },
                NotReady::Retried { reason: reason.clone(), cause },
            ] {
                let problem = problem(Cause::NotReady(&why), bridge(), over, Host::ANDROID_PHONE)
                    .expect("a problem");
                assert_eq!(problem, silent, "{why:?}");
            }
        }
    }

    #[test]
    fn device_model_says_none_advertising_when_operators_search_hears_no_device() {
        let problem =
            problem(Cause::NoneHeard, None, None, Host::ANDROID_PHONE).expect("a problem");
        assert_eq!(problem.line, fault("no wartui device is advertising"));
        assert_eq!(
            texts(&problem.detail),
            [
                "power it and come closer",
                "another phone or computer may already be connected to it"
            ]
        );
        assert_eq!(problem.remedy, Remedy::Retry);
    }

    #[test]
    fn device_model_never_blames_a_usb_host_when_link_is_usb() {
        let waiting = down("connected, waiting", DisconnectCause::AwaitingReady);
        let taken = down("taken", DisconnectCause::UsbTookBridge);
        let silent = NotReady::SilentAfterPairing;
        let causes = [
            Cause::Silent,
            Cause::Through,
            Cause::NotReady(&waiting),
            Cause::NotReady(&taken),
            Cause::NotReady(&silent),
        ];
        for cause in causes {
            let problem =
                problem(cause, None, Some(LinkOver::Usb), Host::ANDROID_PHONE).expect("a problem");
            assert_eq!(problem.line.text, wording::NOT_ANSWERED, "{cause:?}");
            assert_eq!(problem.detail, [], "{cause:?}");
            assert_eq!(problem.remedy, Remedy::Wait, "{cause:?}");
            assert_eq!(problem.over, Some(LinkOver::Usb), "{cause:?}");
        }
    }

    #[test]
    fn device_model_offers_retry_when_usb_transport_names_no_cause() {
        let silent = format!("nothing on usb:1a86:55d3 {ANSWERED} in 6s");
        let gone = format!("the device 44:C0 {NOT_ATTACHED}");
        let port = || "usb:1a86:55d3".to_owned();
        let refused = TransportError::Forbidden { port: port() };
        let source = std::io::Error::other("the last connection's handles are still open");
        let failed = TransportError::open(port(), &source);
        let unusable = wartui_bridge::reasons::unusable(&port());
        let talking = wartui_bridge::reasons::talking(&port());
        let cases = [
            (TransportError::NoBridgeFound.to_string(), wording::NO_USB_DEVICE, vec![]),
            (silent, wording::NO_ANSWER, vec![wording::NO_ANSWER_DETAIL]),
            (USB_DROPPED.to_owned(), wording::USB_DROPPED, vec![]),
            (gone, wording::UNPLUGGED, vec![]),
            (refused.to_string(), wording::USB_REFUSED, vec![]),
            (failed.to_string(), wording::USB_NOT_OPENED, vec![]),
            (unusable, wording::USB_NOT_OPENED, vec![]),
            (talking, wording::NO_USB_DEVICE, vec![]),
        ];
        for (reason, line, detail) in cases {
            let why = down(&reason, DisconnectCause::Other);
            let problem =
                problem(Cause::NotReady(&why), None, Some(LinkOver::Usb), Host::ANDROID_PHONE)
                    .expect("a problem");
            assert_eq!(problem.line, fault(line), "{reason}");
            assert_eq!(texts(&problem.detail), detail, "{reason}");
            assert_eq!(problem.remedy, Remedy::Retry, "{reason}");
            assert_eq!(problem.over, Some(LinkOver::Usb), "{reason}");
        }
    }

    /// Every `DisconnectCause`.
    const EVERY_CAUSE: [DisconnectCause; 16] = [
        DisconnectCause::Other,
        DisconnectCause::RadioFailed,
        DisconnectCause::UsbTookBridge,
        DisconnectCause::AwaitingPairing,
        DisconnectCause::AwaitingReady,
        DisconnectCause::NotBonded,
        DisconnectCause::MaybeNotBonded,
        DisconnectCause::RadioOff,
        DisconnectCause::NotAuthorized,
        DisconnectCause::LocationRefused,
        DisconnectCause::LocationOff,
        DisconnectCause::StaleBond,
        DisconnectCause::NoBond,
        DisconnectCause::PairingNotAccepted,
        DisconnectCause::NotAdvertising,
        DisconnectCause::SeveralAdvertising,
    ];

    /// Every `RadioErrorKind`.
    const EVERY_RADIO_ERROR: [RadioErrorKind; 13] = [
        RadioErrorKind::NoAdapter,
        RadioErrorKind::NotBonded,
        RadioErrorKind::Disconnected,
        RadioErrorKind::NoService,
        RadioErrorKind::PoweredOff,
        RadioErrorKind::Unauthorized,
        RadioErrorKind::LocationRefused,
        RadioErrorKind::LocationOff,
        RadioErrorKind::PeerForgotBond,
        RadioErrorKind::NoBond,
        RadioErrorKind::PairingFailed,
        RadioErrorKind::PairingNotAccepted,
        RadioErrorKind::Other,
    ];

    /// Every `LinkFaultKind`.
    const EVERY_KIND: [LinkFaultKind; 13] = [
        LinkFaultKind::Other,
        LinkFaultKind::NotAdvertising,
        LinkFaultKind::NotBonded,
        LinkFaultKind::MaybeNotBonded,
        LinkFaultKind::RadioFailed,
        LinkFaultKind::RadioOff,
        LinkFaultKind::NotAuthorized,
        LinkFaultKind::LocationRefused,
        LinkFaultKind::LocationOff,
        LinkFaultKind::StaleBond,
        LinkFaultKind::NoBond,
        LinkFaultKind::PairingNotAccepted,
        LinkFaultKind::SeveralAdvertising,
    ];

    /// Asserts `text` holds no stack's word, no jargon and nothing only a desktop has.
    fn phone_plain(text: &str) {
        assert_eq!(wording::jargon_in(text), None, "{text}");
        assert_eq!(wartui_bridge::reasons::desktop_words_in(text), None, "{text}");
    }

    #[test]
    fn device_wording_shows_phone_words_when_any_transport_line_ends_link_under_any_cause() {
        let base = view(&snapshot(NodeBoard::Carrier14, &[]));
        for reason in wartui_bridge::reasons::samples() {
            for cause in EVERY_CAUSE {
                for why in [
                    NotReady::Down { reason: reason.clone(), cause },
                    NotReady::Retried { reason: reason.clone(), cause },
                ] {
                    // The notice.
                    phone_plain(&wording::not_ready(&why, Host::ANDROID_PHONE));
                    for over in [LinkOver::Bluetooth, LinkOver::Usb] {
                        let Some(problem) =
                            problem(Cause::NotReady(&why), None, Some(over), Host::ANDROID_PHONE)
                        else {
                            assert_eq!(cause, DisconnectCause::SeveralAdvertising);
                            continue;
                        };
                        phone_plain(&problem.line.text);
                        problem.detail.iter().for_each(|line| phone_plain(&line.text));
                    }
                }
            }
            for kind in EVERY_KIND {
                let link = LinkFault { kind, detail: reason.clone() };
                // The fault, and the header's link line.
                phone_plain(&wording::fault(&Fault::LinkDown(link.clone()), Host::ANDROID_PHONE));
                let mut down = base.clone();
                down.link.up = false;
                down.faults = vec![Fault::LinkDown(link)];
                for over in [LinkOver::Bluetooth, LinkOver::Usb] {
                    phone_plain(
                        &wording::link_line(Some(over), Some(&down), None, Host::ANDROID_PHONE)
                            .text,
                    );
                }
            }
        }
    }

    /// Asserts nothing `problem` says names a phone of its own.
    fn names_no_phone(problem: &Problem) {
        for line in std::iter::once(&problem.line).chain(&problem.detail) {
            assert!(!wording::names_own_phone(&line.text), "{}", line.text);
        }
    }

    #[test]
    fn device_wording_names_no_phone_of_its_own_when_host_is_an_ipad() {
        let ipad = Host::IPAD;
        let over = Some(LinkOver::Bluetooth);
        // A USB port's own failures need `Deps::ports`, which only the Android app gives.
        let on_usb_port = |reason: &String| {
            let said = wording::unnamed(reason, ipad);
            [wording::USB_REFUSED, wording::USB_NOT_LISTED].contains(&said.as_str())
        };
        let base = view(&snapshot(NodeBoard::Carrier14, &[]));
        for reason in wartui_bridge::reasons::samples().into_iter().filter(|r| !on_usb_port(r)) {
            for cause in EVERY_CAUSE {
                let why = down(&reason, cause);
                let notice = wording::not_ready(&why, ipad);
                assert!(!wording::names_own_phone(&notice), "{notice}");
                if let Some(problem) = problem(Cause::NotReady(&why), None, over, ipad) {
                    names_no_phone(&problem);
                }
            }
            for kind in EVERY_KIND {
                let mut down = base.clone();
                down.link.up = false;
                down.faults = vec![Fault::LinkDown(LinkFault { kind, detail: reason.clone() })];
                let header = wording::link_line(over, Some(&down), None, ipad).text;
                assert!(!wording::names_own_phone(&header), "{header}");
            }
        }
        for kind in EVERY_RADIO_ERROR {
            let error = RadioError::new(kind, "the stack's words");
            names_no_phone(&problem(Cause::Survey(&error), None, None, ipad).expect("a problem"));
        }
        for cause in
            [Cause::NoneHeard, Cause::Silent, Cause::Pairing, Cause::Through, Cause::ForgotAll]
        {
            names_no_phone(&problem(cause, None, over, ipad).expect("a problem"));
        }
    }

    #[test]
    fn device_problem_says_the_device_refused_this_ipad_when_host_is_an_ipad() {
        let why = down("dropped", DisconnectCause::NotBonded);
        let over = Some(LinkOver::Bluetooth);
        let problem = problem(Cause::NotReady(&why), None, over, Host::IPAD).expect("a problem");
        assert_eq!(problem.line, fault("the device refused this iPad"));
        assert_eq!(
            texts(&problem.detail),
            ["power-cycle the device, then tap TRY AGAIN within 2 minutes to pair again"]
        );
        assert_eq!(problem.remedy, Remedy::Retry);
    }

    #[test]
    fn device_problem_says_search_failed_when_radio_fails_in_its_own_words() {
        let poison = "GATT status 257 CCCD D-Bus os error 16";
        let kinds = [
            RadioErrorKind::NotBonded,
            RadioErrorKind::Disconnected,
            RadioErrorKind::NoService,
            RadioErrorKind::PeerForgotBond,
            RadioErrorKind::NoBond,
            RadioErrorKind::PairingFailed,
            RadioErrorKind::PairingNotAccepted,
            RadioErrorKind::Other,
        ];
        for kind in kinds {
            let error = RadioError::new(kind, poison);
            let problem =
                problem(Cause::Survey(&error), None, None, Host::ANDROID_PHONE).expect("a problem");
            assert_eq!(problem.line, fault(wording::SEARCH_FAILED), "{kind:?}");
            assert!(problem.detail.is_empty(), "{kind:?}");
            // iOS's picker can stay stuck until the phone restarts.
            for (host, told) in [
                (Host::IPHONE, "if it fails again, restart this phone"),
                (Host::IPAD, "if it fails again, restart this iPad"),
            ] {
                let on_ios = super::problem(Cause::Survey(&error), None, None, host);
                let detail = on_ios.expect("a problem").detail;
                assert_eq!(texts(&detail), [told], "{kind:?}");
            }
            assert_eq!(problem.detail, [], "{kind:?}");
            assert_eq!(problem.remedy, Remedy::Retry, "{kind:?}");
        }
    }

    #[test]
    fn device_model_says_other_build_when_versions_match_and_builds_differ() {
        let problem = ended(&incompatible(BRIDGE_VERSION, Standing::OtherBuild));
        let both =
            format!("the device runs firmware {BRIDGE_VERSION}, and this app {BRIDGE_VERSION}");
        assert_eq!(problem.line.text, both);
        assert_eq!(texts(&problem.detail), [wording::FLASH_THIS_BUILD]);
        assert_eq!(problem.remedy, Remedy::UpdateBridge);
    }

    #[test]
    fn device_model_turns_bluetooth_on_when_a_survey_finds_the_radio_off() {
        let off = RadioError::new(RadioErrorKind::PoweredOff, "Bluetooth is off");
        let problem =
            problem(Cause::Survey(&off), None, None, Host::ANDROID_PHONE).expect("a problem");
        assert_eq!(problem.line.text, wording::BLUETOOTH_OFF);
        assert_eq!(problem.remedy, Remedy::TurnBluetoothOn);
        assert_eq!((problem.bridge, problem.over), (None, None));
    }

    #[test]
    fn device_problem_asks_for_location_when_phone_cannot_search_without_it() {
        let poison = "GATT status 257 CCCD D-Bus os error 16";
        let cases = [
            (
                RadioErrorKind::LocationRefused,
                DisconnectCause::LocationRefused,
                "wartui needs precise location to find the device over Bluetooth",
                Remedy::GrantLocation,
            ),
            (
                RadioErrorKind::LocationOff,
                DisconnectCause::LocationOff,
                "location is off, so this phone cannot find the device over Bluetooth",
                Remedy::TurnLocationOn,
            ),
        ];
        for (kind, cause, line, remedy) in cases {
            let error = RadioError::new(kind, poison);
            let ended = down(poison, cause);
            let retried = NotReady::Retried { reason: poison.to_owned(), cause };
            for why in [Cause::Survey(&error), Cause::NotReady(&ended), Cause::NotReady(&retried)] {
                let problem = problem(why, None, Some(LinkOver::Bluetooth), Host::ANDROID_PHONE)
                    .expect("a problem");
                assert_eq!(problem.line, fault(line), "{why:?}");
                assert_eq!(problem.detail, [], "{why:?}");
                assert_eq!(problem.remedy, remedy, "{why:?}");
                phone_plain(&problem.line.text);
            }
            // The connected screen's fault and link line, which give no transport's words either.
            let link = wording::link_fault(
                &LinkFault {
                    kind: match kind {
                        RadioErrorKind::LocationOff => LinkFaultKind::LocationOff,
                        _ => LinkFaultKind::LocationRefused,
                    },
                    detail: poison.to_owned(),
                },
                Host::ANDROID_PHONE,
            );
            phone_plain(&link);
            assert_eq!(link, wording::not_ready(&ended, Host::ANDROID_PHONE));
        }
    }

    #[test]
    fn device_model_places_a_node_by_its_tile_when_carrier_has_ten_slots() {
        // B1 is byte 7, the sixth place on a ten-slot carrier.
        let view = view(&snapshot(NodeBoard::Carrier10, &[0, 7]));
        let shown = shown(Stage::Idle, &view, None);
        let placed: Vec<(u8, u8, &str)> =
            shown.nodes.iter().map(|node| (node.slot, node.tile, node.label.as_str())).collect();
        assert_eq!(placed, [(0, 0, "N1"), (7, 5, "N6")]);
    }

    #[test]
    fn device_model_names_both_versions_when_bridge_is_incompatible() {
        let older = Version::new(0, 0, 1);
        let problem = ended(&incompatible(older, Standing::Apart { older: End::Bridge }));
        let both = format!("the device runs firmware 0.0.1, and this app {BRIDGE_VERSION}");
        assert_eq!(problem.line.text, both);
        assert_eq!(texts(&problem.detail), [wording::UPDATE_DEVICE]);
        assert_eq!(problem.remedy, Remedy::UpdateBridge);
    }

    #[test]
    fn device_model_says_update_the_app_when_the_app_is_the_older_end() {
        let newer = Version::new(BRIDGE_VERSION.major + 1, 0, 0);
        let problem = ended(&incompatible(newer, Standing::Apart { older: End::Host }));
        assert_eq!(texts(&problem.detail), [wording::UPDATE_APP]);
        assert_eq!(problem.remedy, Remedy::UpdateApp);
    }

    #[test]
    fn device_model_shows_no_receiver_card_when_bridge_has_none() {
        let mut snapshot = snapshot(NodeBoard::Carrier14, &[]);
        assert_eq!(shown(Stage::Idle, &view(&snapshot), None).receiver, None);
        snapshot.gps = Some(GpsView {
            status: GpsStatus::NoReceiver,
            counters: GpsCounters::default(),
            last_fix_ms: None,
            settled: None,
            pinned_baud: false,
            sky: Sky::default(),
            heard_ms: None,
            max_age: Duration::from_secs(5),
            via_bridge: true,
            rate_hz: None,
            written_rate_hz: None,
            rate_below_since_ms: None,
        });
        assert_eq!(shown(Stage::Idle, &view(&snapshot), None).receiver, None);
    }

    const FROM: Version = Version::new(0, 1, 0);
    const TO: Version = Version::new(0, 2, 0);

    /// An offer of the nodes in `slots` from [`FROM`] to [`TO`], and `odd` from `TO` to `TO`'s
    /// next patch.
    fn offered(slots: &[u8], odd: Option<u8>) -> Offer {
        offered_with(None, slots, odd)
    }

    /// [`offered`], with the device's step `device`.
    fn offered_with(device: Option<Step>, slots: &[u8], odd: Option<u8>) -> Offer {
        let step = |index: u8, from, to| NodeStep {
            slot: wartui_app::view::SlotShown { index, label: format!("N{}", index + 1) },
            from,
            to,
        };
        let mut nodes: Vec<NodeStep> = slots.iter().map(|&index| step(index, FROM, TO)).collect();
        nodes.extend(odd.map(|index| step(index, TO, Version::new(0, 2, 1))));
        Offer::Update(wartui_app::update::offer::Steps { tag: "v1.0.0".to_owned(), device, nodes })
    }

    /// The device's step from 3.0.0 to 3.1.2.
    const DEVICE_STEP: Step = Step { from: Version::new(3, 0, 0), to: Version::new(3, 1, 2) };

    fn lock_of(offer: Option<&UpdateOffer>) -> Option<&str> {
        offer.and_then(|offer| offer.lock.as_ref()).map(|lock| lock.text.as_str())
    }

    #[test]
    fn device_model_groups_offer_lines_by_versions_when_nodes_are_behind() {
        let offer = offered(&[0, 1, 2, 3, 4, 5, 6], Some(7));
        let shown = super::offer(Stage::Idle, Some(&offer), true).expect("an offer");
        let lines: Vec<&str> = shown.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(lines, ["7 nodes 0.1.0 -> 0.2.0", "1 node 0.2.0 -> 0.2.1"]);
        assert_eq!(shown.lock, None);
        assert_eq!(shown.warning.text, update_words::WARNING);
    }

    #[test]
    fn device_model_offers_nothing_when_nothing_is_behind_or_no_device_is_held() {
        assert_eq!(super::offer(Stage::Idle, Some(&Offer::NothingBehind), true), None);
        assert_eq!(super::offer(Stage::Idle, None, true), None);
    }

    #[test]
    fn device_model_offers_device_line_first_when_device_and_nodes_are_behind() {
        let offer = offered_with(Some(DEVICE_STEP), &[0, 1], None);
        let shown = super::offer(Stage::Idle, Some(&offer), true).expect("an offer");
        let lines: Vec<&str> = shown.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(lines, ["device 3.0.0 -> 3.1.2", "2 nodes 0.1.0 -> 0.2.0"]);
        assert_eq!(shown.warning.text, update_words::warning(true));
        assert!(shown.warning.text.contains("computer"));
    }

    #[test]
    fn device_model_offers_device_alone_when_only_device_is_behind() {
        let offer = offered_with(Some(DEVICE_STEP), &[], None);
        let shown = super::offer(Stage::Idle, Some(&offer), true).expect("an offer");
        let lines: Vec<&str> = shown.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(lines, ["device 3.0.0 -> 3.1.2"]);
        assert_eq!(shown.lock, None);
    }

    #[test]
    fn device_model_unlocks_offer_at_no_bridge_when_device_problem_offers_it() {
        // At `NoBridge` the offer comes from an incompatible device's problem: no link is held.
        let offer = offered_with(Some(DEVICE_STEP), &[], None);
        let shown = super::offer(Stage::NoBridge, Some(&offer), false).expect("an offer");
        assert_eq!(shown.lock, None);
        let locked = super::offer(Stage::NoBridge, Some(&Offer::NoRelease), false);
        assert_eq!(lock_of(locked.as_ref()), Some(update_words::LOCK_NO_RELEASE));
    }

    #[test]
    fn device_model_locks_offer_with_a_reason_when_update_cannot_run() {
        let offer = offered(&[0], None);
        let cases = [
            (Stage::Idle, Some(&Offer::NoRelease), true, update_words::LOCK_NO_RELEASE),
            (Stage::Idle, Some(&Offer::UpdateApp), true, update_words::LOCK_UPDATE_APP),
            (Stage::Scanning, Some(&offer), true, update_words::LOCK_CAPTURE),
            (Stage::WaitingForFix, Some(&offer), true, update_words::LOCK_CAPTURE),
            (Stage::Stopping, Some(&offer), true, update_words::LOCK_CAPTURE),
            (Stage::Updating, Some(&offer), true, update_words::UPDATE_RUNNING),
            (Stage::Summary, Some(&offer), false, wording::LINK_IS_DOWN),
        ];
        for (stage, offer, up, why) in cases {
            let shown = super::offer(stage, offer, up);
            assert_eq!(lock_of(shown.as_ref()), Some(why), "{stage:?} {offer:?}");
        }
    }

    #[test]
    fn device_model_locks_pairing_and_power_cycle_when_an_update_runs() {
        let view = view(&snapshot(NodeBoard::Carrier14, &[0, 1]));
        let shown = shown(Stage::Updating, &view, None);
        for node in &shown.nodes {
            let lock = node.power_cycle_lock.as_ref().map(|line| line.text.as_str());
            assert_eq!(lock, Some(update_words::UPDATE_RUNNING));
        }
        let card = shown.bridge.expect("a device card");
        let lock = card.pairing_lock.map(|line| line.text);
        assert_eq!(lock.as_deref(), Some(update_words::UPDATE_RUNNING));
    }

    #[test]
    fn device_model_carries_running_and_outcome_when_given() {
        let view = view(&snapshot(NodeBoard::Carrier14, &[0]));
        let running = UpdateRunning {
            step: TextLine::new(update_words::LISTENING, Tone::Hint),
            nodes: Vec::new(),
            stop_lock: None,
            device: Some(NodeUpdate {
                label: update_words::DEVICE.to_owned(),
                line: TextLine::new("3.0.0 -> 3.1.2  confirmed", Tone::Text),
                percent: None,
            }),
            notice_line: None,
        };
        let device = TextLine::new(update_words::device_confirmed(Version::new(3, 1, 2)), Tone::Ok);
        let outcome = UpdateOutcome::said(TextLine::new("7 nodes updated", Tone::Ok))
            .with_device(Some(device));
        let update = UpdateShown { offer: None, running: Some(&running), outcome: Some(&outcome) };
        let connect = ConnectModel::default();
        let shown = model(
            Stage::Updating,
            Some(LinkOver::Bluetooth),
            Some(&view),
            &connect,
            None,
            false,
            Units::default(),
            update,
            Host::ANDROID_PHONE,
        );
        assert_eq!(shown.update.running, Some(running));
        assert_eq!(shown.update.outcome, Some(outcome));
    }

    #[test]
    fn device_model_names_each_failed_node_when_some_failed() {
        let (done, failed) = ([0x02, 0, 0, 0, 0, 1], [0x02, 0, 0, 0, 0x9D, 0x24]);
        let ended = Ended {
            outcomes: vec![(done, Outcome::Done(TO)), (failed, Outcome::Failed(Failure::NoAnswer))],
            cut_short: None,
        };
        let labels = HashMap::from([(done, "N1".to_owned())]);
        let outcome = outcome(&ended, &labels, None);
        assert_eq!(outcome.line.text, "1 of 2 nodes failed to update");
        assert_eq!(outcome.line.tone, Tone::Fault);
        // A node with no label goes by the end of its address.
        let failed: Vec<&str> = outcome.failed.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(failed, ["9D:24  failed: no answer"]);
    }

    #[test]
    fn device_model_faults_updated_node_when_its_radio_is_off() {
        let (done, off) = ([0x02, 0, 0, 0, 0, 1], [0x02, 0, 0, 0, 0, 2]);
        let outcomes = vec![(done, Outcome::Done(TO)), (off, Outcome::RadioOff(TO))];
        let labels = HashMap::from([(done, "N1".to_owned()), (off, "N2".to_owned())]);
        let outcome = outcome(&Ended { outcomes, cut_short: None }, &labels, None);
        assert_eq!(outcome.line.text, "all 2 nodes updated, but 1 has its radio off");
        assert_eq!(outcome.line.tone, Tone::Fault);
        let line = format!("N2  updated to {TO}, but its radio is off: restart the device");
        assert_eq!(outcome.failed, [TextLine::new(line, Tone::Fault)]);
    }

    #[test]
    fn device_model_says_every_node_updated_when_all_did() {
        let ended =
            Ended { outcomes: vec![([0x02, 0, 0, 0, 0, 1], Outcome::Done(TO))], cut_short: None };
        let outcome = outcome(&ended, &HashMap::new(), None);
        assert_eq!((outcome.line.text.as_str(), outcome.line.tone), ("1 node updated", Tone::Ok));
        assert!(outcome.failed.is_empty());
        let stopped = Ended { outcomes: Vec::new(), cut_short: Some(CutShort::BeforeStart) };
        let outcome = super::outcome(&stopped, &HashMap::new(), None);
        assert_eq!(outcome.line.text, update_words::STOPPED_NOTHING_SENT);
    }

    #[test]
    fn device_model_carries_device_line_in_outcome_when_device_step_ran() {
        let device = TextLine::new(update_words::device_confirmed(Version::new(3, 1, 2)), Tone::Ok);
        let ended =
            Ended { outcomes: vec![([0x02, 0, 0, 0, 0, 1], Outcome::Done(TO))], cut_short: None };
        let outcome = outcome(&ended, &HashMap::new(), Some(device.clone()));
        assert_eq!(
            outcome.device.as_ref().map(|line| line.text.as_str()),
            Some("device 3.1.2, confirmed")
        );
        assert_eq!(outcome.line.text, "1 node updated");
        // A stop before any node was sent anything says the device step ran.
        let stopped = Ended { outcomes: Vec::new(), cut_short: Some(CutShort::BeforeStart) };
        let outcome = super::outcome(&stopped, &HashMap::new(), Some(device));
        assert_eq!(outcome.line.text, update_words::STOPPED_NO_NODE);
    }

    #[test]
    fn device_model_counts_down_retry_when_scans_were_recent() {
        assert_eq!(retry_in_s(None), None);
        assert_eq!(retry_in_s(Some(Duration::from_millis(1_500))), Some(2));
        assert_eq!(retry_in_s(Some(Duration::from_secs(22))), Some(22));
        let connect = ConnectModel { retry_in_s: Some(22), ..ConnectModel::default() };
        let none = UpdateShown::default();
        let shown = model(
            Stage::NoBridge,
            None,
            None,
            &connect,
            None,
            false,
            Units::default(),
            none,
            Host::ANDROID_PHONE,
        );
        assert_eq!(shown.connect.retry_in_s, Some(22));
    }

    #[test]
    fn device_model_gives_slot_count_when_carrier_is_known() {
        let boards =
            [(NodeBoard::Carrier6, 6), (NodeBoard::Carrier10, 10), (NodeBoard::Carrier14, 14)];
        for (board, slots) in boards {
            let view = view(&snapshot(board, &[]));
            assert_eq!(shown(Stage::Idle, &view, None).slots, slots);
        }
        let none = model(
            Stage::NoBridge,
            None,
            None,
            &ConnectModel::default(),
            None,
            false,
            Units::default(),
            UpdateShown::default(),
            Host::ANDROID_PHONE,
        );
        assert_eq!((none.slots, none.bridge, none.nodes), (0, None, vec![]));
    }

    #[test]
    fn device_model_locks_power_cycle_with_a_reason_when_link_is_down() {
        let mut snapshot = snapshot(NodeBoard::Carrier14, &[0]);
        let up = shown(Stage::Idle, &view(&snapshot), None);
        assert_eq!(up.nodes[0].power_cycle_lock, None);
        snapshot.link_up = false;
        let down = shown(Stage::Idle, &view(&snapshot), None);
        let lock = down.nodes[0].power_cycle_lock.as_ref().map(|line| line.text.as_str());
        assert_eq!(lock, Some(wording::LINK_DOWN));
        let card = down.bridge.expect("a device card");
        let lock = card.pairing_lock.map(|line| line.text);
        assert_eq!(lock.as_deref(), Some(wording::LINK_DOWN));
    }

    #[test]
    fn device_model_shows_no_device_and_no_disconnect_when_capture_has_none() {
        let now = Now { mono: Instant::now(), unix_ms: 1_777_642_477_000 };
        let engine = FleetEngine::new(EngineConfig::default(), now);
        let view = View::of(&engine.snapshot(now, StoreStats::default()), HostLink::None);
        let connect = ConnectModel::default();
        for stage in [Stage::WaitingForFix, Stage::Scanning, Stage::Stopping, Stage::Summary] {
            let update = UpdateShown::default();
            let shown = model(
                stage,
                None,
                Some(&view),
                &connect,
                None,
                false,
                Units::default(),
                update,
                Host::ANDROID_PHONE,
            );
            assert_eq!(shown.bridge, None, "{stage:?}");
            assert_eq!(shown.disconnect_confirm, None, "{stage:?}");
            assert_eq!((shown.nodes, shown.receiver), (vec![], None));
            assert_eq!((shown.faults, shown.notes), (vec![], vec![]));
        }
        // An incompatible device's problem offers its update at the summary, with no link down.
        let offer = offered(&[0], None);
        let shown = super::offer(Stage::Summary, Some(&offer), reachable(None, None));
        assert_eq!(lock_of(shown.as_ref()), None);
        assert!(shown.is_some());
        assert!(!reachable(Some(LinkOver::Usb), None), "a link held with no view is not up");
    }

    #[test]
    fn device_model_asks_to_confirm_disconnect_when_a_capture_runs() {
        let view = view(&snapshot(NodeBoard::Carrier14, &[]));
        for stage in [Stage::WaitingForFix, Stage::Scanning, Stage::Stopping] {
            let confirm = shown(stage, &view, None).disconnect_confirm.map(|line| line.text);
            assert_eq!(confirm.as_deref(), Some(wording::DISCONNECT_CONFIRM), "{stage:?}");
        }
        for stage in [Stage::NoBridge, Stage::Connecting, Stage::Idle, Stage::Summary] {
            assert_eq!(shown(stage, &view, None).disconnect_confirm, None, "{stage:?}");
        }
    }

    #[test]
    fn device_model_locks_forget_with_a_reason_when_stage_or_link_allows_none() {
        let mut snapshot = snapshot(NodeBoard::Carrier14, &[0]);
        let lock = |stage, snapshot: &Snapshot| {
            let card = shown(stage, &view(snapshot), None).bridge.expect("a device card");
            card.forget_lock.map(|line| line.text)
        };
        for stage in [Stage::Idle, Stage::Summary] {
            assert_eq!(lock(stage, &snapshot), None, "{stage:?}");
        }
        assert_eq!(lock(Stage::Updating, &snapshot).as_deref(), Some(update_words::UPDATE_RUNNING));
        for stage in [Stage::WaitingForFix, Stage::Scanning, Stage::Stopping] {
            assert_eq!(lock(stage, &snapshot).as_deref(), Some(wording::SCAN_RUNNING), "{stage:?}");
        }
        // The flow refuses it with no device answering, so the card says so with the link up.
        assert_eq!(lock(Stage::NoBridge, &snapshot).as_deref(), Some(wording::CONNECT_FIRST));
        assert_eq!(lock(Stage::Connecting, &snapshot).as_deref(), Some(wording::NOT_ANSWERED));
        snapshot.link_up = false;
        for stage in [Stage::Idle, Stage::Summary] {
            assert_eq!(lock(stage, &snapshot).as_deref(), Some(wording::LINK_DOWN), "{stage:?}");
        }
    }

    /// A snapshot with the link up, the device's status at `uptime_ms` reading `bonds`.
    fn status(uptime_ms: u32, bonds: u8) -> Seen {
        Seen { up: true, dropped: false, status: Some((uptime_ms, bonds)), stale_bond: false }
    }

    /// The snapshot the link dropped in, which carries no status.
    const DROPPED: Seen = Seen { up: false, dropped: true, status: None, stale_bond: false };

    /// `forgetting` after each of `seen` in turn, stopping at the first that settles it.
    fn after(mut forgetting: Forgetting, seen: &[Seen]) -> Forgot {
        for &seen in seen {
            match forgetting.heard(seen) {
                Forgot::Waiting(next) => forgetting = next,
                settled => return settled,
            }
        }
        Forgot::Waiting(forgetting)
    }

    #[test]
    fn device_forgetting_waits_over_bluetooth_when_link_drops_before_a_newer_status_reads_none() {
        // A drop alone may be range, with the clear never landed.
        let sent = Forgetting::sent(LinkOver::Bluetooth, Some(5_000));
        let waiting = |cleared| Forgot::Waiting(Forgetting { cleared, ..sent });
        assert_eq!(after(sent, &[DROPPED]), waiting(false));
        // The status read before the send, and one newer that still reads a pairing.
        assert_eq!(after(sent, &[status(5_000, 0), DROPPED]), waiting(false));
        assert_eq!(after(sent, &[status(6_000, 1), DROPPED]), waiting(false));
    }

    #[test]
    fn device_forgetting_ends_over_bluetooth_when_link_drops_after_a_newer_status_reads_none() {
        let sent = Forgetting::sent(LinkOver::Bluetooth, Some(5_000));
        assert_eq!(after(sent, &[status(6_000, 0), DROPPED]), Forgot::Dropped);
        // With no status before the send, any status counts.
        let unread = Forgetting::sent(LinkOver::Bluetooth, None);
        assert_eq!(after(unread, &[status(10, 0), DROPPED]), Forgot::Dropped);
        // A link that dropped and came back keeps the evidence for the next drop.
        let back = [DROPPED, status(6_000, 0), status(7_000, 0), DROPPED];
        assert_eq!(after(sent, &back), Forgot::Dropped);
    }

    #[test]
    fn device_forgetting_ends_over_bluetooth_when_reconnect_meets_a_stale_pairing() {
        let sent = Forgetting::sent(LinkOver::Bluetooth, Some(5_000));
        let stale = Seen { up: false, dropped: false, status: None, stale_bond: true };
        assert_eq!(after(sent, &[DROPPED, stale]), Forgot::Dropped);
    }

    #[test]
    fn device_forgetting_words_usb_outcome_when_statuses_newer_than_send_arrive() {
        for over in [LinkOver::Usb, LinkOver::Simulated] {
            let sent = Forgetting::sent(over, Some(5_000));
            let waits = |forgot| matches!(forgot, Forgot::Waiting(_));
            // The status read before the send says nothing of the clear.
            assert_eq!(after(sent, &[status(5_000, 0)]), Forgot::Waiting(sent), "{over:?}");
            assert_eq!(after(sent, &[status(6_000, 0)]), Forgot::Forgotten, "{over:?}");
            // The first newer status may answer a poll the device ran before the clear, and a
            // snapshot carries the same status again until the next.
            assert!(waits(after(sent, &[status(6_000, 2)])), "{over:?}");
            assert!(waits(after(sent, &[status(6_000, 2), status(6_000, 2)])), "{over:?}");
            let twice = [status(6_000, 2), status(11_000, 2)];
            assert_eq!(after(sent, &twice), Forgot::NotForgotten, "{over:?}");
            let then_none = [status(6_000, 2), status(11_000, 0)];
            assert_eq!(after(sent, &then_none), Forgot::Forgotten, "{over:?}");
            // A drop is no evidence over USB.
            assert_eq!(after(sent, &[DROPPED]), Forgot::Waiting(sent), "{over:?}");
        }
    }

    #[test]
    fn device_model_words_forget_confirm_by_link_when_linked() {
        // Over Bluetooth the device ends this phone's link, which says how to reconnect.
        let bluetooth = card_over(LinkOver::Bluetooth).forget_confirm;
        assert_eq!(
            texts(&bluetooth),
            [
                "forget every pairing?",
                "this phone's link will end. to reconnect, forget the device in Bluetooth \
                 settings, then connect and accept the pairing request.",
                "every other phone and computer must do the same.",
            ]
        );
        let usb = card_over(LinkOver::Usb).forget_confirm;
        assert_eq!(
            texts(&usb),
            [
                "forget every pairing?",
                "every phone and computer paired with this device, this one included, must \
                 forget it in its Bluetooth settings and pair again.",
            ]
        );
        assert_eq!(card_over(LinkOver::Simulated).forget_confirm, usb);
        assert_eq!(bluetooth[0].tone, Tone::Text);
        assert!(bluetooth[1..].iter().all(|line| line.tone == Tone::Warning));
    }

    #[test]
    fn device_problem_says_forget_in_settings_when_device_dropped_phone_after_forget() {
        let problem = problem(
            Cause::ForgotAll,
            Some("96:C4".to_owned()),
            Some(LinkOver::Bluetooth),
            Host::ANDROID_PHONE,
        )
        .expect("a problem");
        assert_eq!(problem.line, TextLine::new(wording::FORGOT, Tone::Fault));
        assert_eq!(texts(&problem.detail), [wording::FORGOT_ALL_DETAIL]);
        assert_eq!(problem.remedy, Remedy::ForgetInSystemSettings);
        assert_eq!(problem.bridge.as_deref(), Some("96:C4"));
        assert_eq!(problem.over, Some(LinkOver::Bluetooth));
    }
}
