//! What the operator should know: notes, which are no fault, and faults, most urgent first.
//!
//! A Bluetooth link the bridge let go because a USB host took it is down, but nothing is broken:
//! the bridge serves one host, USB first, and hands the link back once USB goes quiet. So it is a
//! note. So is the transport waiting on the OS's pairing dialog, or past it on the bridge's
//! answer: the link is connected, and the operator has a dialog to answer or nothing to do.
//!
//! **Little disk space left is a note, and the first one** ([`Note::LowSpace`]): nothing is wrong
//! with the capture yet, and it is about to end itself. The latest figure alone decides it, so
//! freeing space takes it down.
//!
//! **A deaf node that calibrated its receiver again is a note while it is deaf on nothing**
//! ([`Note::DeafRecalibrated`]), held for the run so the operator learns it was. One still deaf after
//! it, or one the run leaves deaf, is a fault ([`Fault::StillDeaf`]): its channels lose every weak
//! network. One whose request is unanswered, or owed for under [`OWED_FAULT_AFTER_MS`], is neither.
//! One owed for longer is a fault until the request goes out: something keeps holding it back, such
//! as another node that restarts over and over.
//!
//! **A run with no device has nothing to say about one.** Its link is down for the whole run, and
//! no transport ever names a reason, so no link note or fault stands ([`link`]). Every other line
//! about the bridge or a node reads something a bridge reported.
//!
//! Counts a healthy capture also produces, such as refused sightings and duplicate batches, are
//! not faults either, so a clean run has none.
//!
//! **A bridge's version is read by semantic versioning** (`wartui_proto::link` `//!`). One on
//! another major, or another build of this major, shares only the frozen core with this host: it
//! is reached and cannot be captured over, so [`Fault::BridgeIncompatible`] stands first, in place
//! of a link fault, while it is reached. One on another minor is captured over, and one end lacks
//! the messages the other's minor added, so it is a note ([`Note::BridgeMinorApart`]). No message
//! has been added since 0.1, so nothing the capture does is gated by the bridge's minor yet.

use wartui_bridge::DisconnectCause;
use wartui_core::engine::{DeafTry, Snapshot, WriteFailure};
use wartui_core::gps::{GpsStatus, GpsView};
use wartui_core::space::{RESERVE, WARN};
use wartui_proto::bus::Version;
use wartui_proto::fan::FanDuty;
use wartui_proto::link::{BRIDGE_VERSION, End, Standing};
use wartui_proto::plan::{ChannelPool, SCAN_CHANNELS};
use wartui_proto::reset::ResetCause;

use super::NodeRow;
#[cfg(doc)]
use super::View;

/// How long a request to calibrate a deaf node may be owed before the node is a fault, in
/// milliseconds. The engine holds one back for 12 s after any node's start, so a minute is several
/// starts in a row.
pub const OWED_FAULT_AFTER_MS: i64 = 60_000;

/// Something an operator should know that is no fault. [`View::notes`] lists them in the order a
/// front end shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// The disk holding the capture has `free` bytes left. Below `reserve` the capture stops
    /// itself.
    LowSpace {
        /// The bytes free.
        free: u64,
        /// The bytes a capture leaves.
        reserve: u64,
    },
    /// Sightings a full pending buffer turned away. At least one count is non-zero. Most are
    /// reported on a later dwell or scan, so this measures how dense the area is.
    BufferFull {
        /// Wi-Fi sightings turned away.
        wifi: u64,
        /// Bluetooth sightings turned away.
        bluetooth: u64,
    },
    /// The link is down because a USB host took the bridge from this Bluetooth host.
    UsbHoldsBridge,
    /// The link waits on the OS's pairing. `notice` is the transport's.
    WaitingOnPairing {
        /// The transport's notice.
        notice: String,
    },
    /// The subscription is through and the bridge has not answered. `notice` is the transport's.
    WaitingOnReady {
        /// The transport's notice.
        notice: String,
    },
    /// The bridge runs another minor than this host's: every message both know works, and the
    /// `older` end lacks what the other's minor added until it is updated.
    BridgeMinorApart {
        /// The bridge firmware's version.
        bridge: Version,
        /// The bridge firmware this host builds (`BRIDGE_VERSION`).
        host: Version,
        /// The end on the lower minor.
        older: End,
    },
    /// A node deaf on `channels` calibrated its receiver again when the run asked, and has been
    /// judged deaf on none since. Held for the run.
    DeafRecalibrated {
        /// The node's name ([`NodeRow::name`]).
        node: String,
        /// The channels it was deaf on.
        channels: Vec<u8>,
    },
}

/// Something wrong with the capture, the bridge, the receiver or a node. [`View::faults`] lists
/// every one so far, most urgent first, and is empty on a clean run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The bridge is reached and shares only the frozen core with this host: `standing` is
    /// another major, or another build of this one. First, in place of [`Self::LinkDown`]: no
    /// capture runs over it, and an update is the fix.
    BridgeIncompatible {
        /// The bridge firmware's version.
        bridge: Version,
        /// The bridge firmware this host builds (`BRIDGE_VERSION`).
        host: Version,
        /// How the two stand: [`Standing::Apart`] or [`Standing::OtherBuild`].
        standing: Standing,
    },
    /// The link is down. First, because with the link down nothing else updates.
    LinkDown(LinkFault),
    /// Writes to the capture failed, and their rows are lost. Ahead of [`Self::StoreDropped`],
    /// since a full disk loses every row until it has room.
    WriteFailed {
        /// Rows lost.
        rows: u64,
        /// What stopped the writes.
        failure: WriteFailure,
    },
    /// The store fell behind and its full queue dropped rows.
    StoreDropped {
        /// Rows dropped.
        rows: u64,
    },
    /// Channels of the pool in no share of the bridge's plan: no node can tune them.
    Unswept {
        /// The pool.
        pool: ChannelPool,
        /// The channel numbers left out, in table order.
        channels: Vec<u8>,
    },
    /// The GPS receiver's port could not be opened or stopped reading.
    GpsUnreadable {
        /// The reader's account of it.
        reason: String,
    },
    /// The receiver sends lines that fail their checksum, and no fix.
    GpsRejects {
        /// Lines rejected.
        lines: u64,
        /// Where the lines come from, which says what to suspect.
        from: RejectsFrom,
    },
    /// Node records of an unknown type, or that would not parse.
    Undecodable {
        /// How many.
        frames: u64,
    },
    /// Link frames that failed their checksum while the link was up.
    Garbled {
        /// How many.
        frames: u64,
    },
    /// Node records in a layout this build does not read: a fleet half-way through a reflash.
    Incompatible {
        /// How many.
        frames: u64,
    },
    /// Frames the bridge dropped since this host attached: data this capture lost.
    BridgeDropped {
        /// How many.
        frames: u64,
    },
    /// The bridge restarted under the capture. Never `ResetCause::PowerOn`, which is how a capture
    /// starts.
    BridgeRestarted {
        /// Why.
        cause: ResetCause,
    },
    /// No tach pulses at a duty the fan turns at: unplugged or stalled.
    FanStopped {
        /// The duty in force, in percent.
        duty_pct: u8,
    },
    /// A node restarted from a fault.
    NodeRestarted {
        /// The node's name ([`NodeRow::name`]).
        node: String,
        /// Its latest fault restart's cause.
        cause: ResetCause,
        /// How many fault restarts the host saw.
        times: u32,
    },
    /// A node deaf on `channels` that the run is not about to ask to calibrate: deaf again after it
    /// did (`recalibrated`), or one still deaf, its request failed, turned off or held up for
    /// [`OWED_FAULT_AFTER_MS`].
    StillDeaf {
        /// The node's name ([`NodeRow::name`]).
        node: String,
        /// The channels it is deaf on in this life.
        channels: Vec<u8>,
        /// Whether it calibrated for the run already.
        recalibrated: bool,
    },
}

/// Why the link is down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkFault {
    /// What kind of failure the transport names.
    pub kind: LinkFaultKind,
    /// The transport's own account of it.
    pub detail: String,
}

/// What the transport tells apart of a link failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkFaultKind {
    /// The bridge refused this host: it holds no bond for it.
    NotBonded,
    /// The bridge dropped this host before serving it, as it drops a host it holds no bond for.
    MaybeNotBonded,
    /// This host's own Bluetooth failed the search, or it has no adapter.
    RadioFailed,
    /// The OS's Bluetooth is turned off.
    RadioOff,
    /// The OS does not let this app use Bluetooth.
    NotAuthorized,
    /// The OS does not let this app have the precise location its search for the bridge needs.
    LocationRefused,
    /// The host's location services, which its search for the bridge needs, are off.
    LocationOff,
    /// The OS holds a bond the bridge no longer does.
    StaleBond,
    /// This host's OS holds no bond for the bridge, so the link ended rather than let it pair. The
    /// operator's Connect pairs again.
    NoBond,
    /// The operator declined the OS's pairing request or left it unanswered, so the link ended
    /// rather than raise it again. The operator's Connect does.
    PairingNotAccepted,
    /// The search heard no bridge it could use.
    NotAdvertising,
    /// The search heard several bridges and none was named.
    SeveralAdvertising,
    /// Nothing the transport names.
    Other,
}

/// Where a receiver's rejected lines come from. Only a rate the operator set is worth blaming: a
/// rate the search settled on already decoded, so later rejects mean a changed receiver or a bad
/// cable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RejectsFrom {
    /// The bridge's receiver, which has no port or rate to name.
    Bridge,
    /// A host receiver at the rate the operator set.
    PinnedBaud,
    /// A host receiver at the port and rate the search settled on.
    Port {
        /// The port.
        port: String,
        /// The rate.
        baud: u32,
    },
    /// A host receiver the search has not settled on.
    Unknown,
}

/// Rejected lines with no fix past this suggest the wrong rate rather than joining a stream
/// mid-sentence.
const REJECTS_FAULT_PAST: u64 = 20;

/// The snapshot's notes and faults, naming nodes as `nodes` do.
pub(super) fn of(snapshot: &Snapshot, nodes: &[NodeRow]) -> (Vec<Note>, Vec<Fault>) {
    let c = &snapshot.counters;
    let mut notes = Vec::new();
    let mut faults = Vec::new();
    if let Some(free) = snapshot.free_bytes.filter(|free| *free < WARN) {
        notes.push(Note::LowSpace { free, reserve: RESERVE });
    }
    if c.wifi_refused > 0 || c.ble_refused > 0 {
        notes.push(Note::BufferFull { wifi: c.wifi_refused, bluetooth: c.ble_refused });
    }
    link(snapshot, &mut notes, &mut faults);
    if snapshot.link_up
        && let Some(bridge) = &snapshot.bridge
        && let Standing::Fewer { older } = bridge.standing()
    {
        notes.push(Note::BridgeMinorApart { bridge: bridge.version, host: BRIDGE_VERSION, older });
    }
    if snapshot.store.failed > 0 {
        // The store names a kind with every failed row. Without one the loss still shows.
        let failure = snapshot.store.failure.unwrap_or(WriteFailure::Other);
        faults.push(Fault::WriteFailed { rows: snapshot.store.failed, failure });
    }
    if snapshot.store.dropped > 0 {
        faults.push(Fault::StoreDropped { rows: snapshot.store.dropped });
    }
    if let Some(pool) = snapshot.pool
        && !snapshot.unreachable.is_empty()
    {
        let channels = snapshot
            .unreachable
            .indices()
            .filter_map(|idx| SCAN_CHANNELS.get(usize::from(idx)).copied())
            .collect();
        faults.push(Fault::Unswept { pool, channels });
    }
    if let Some(gps) = &snapshot.gps {
        gps_faults(gps, &mut faults);
    }
    if c.undecodable > 0 {
        faults.push(Fault::Undecodable { frames: c.undecodable });
    }
    if c.garbled > 0 {
        faults.push(Fault::Garbled { frames: c.garbled });
    }
    // A fleet half-way through a reflash is invisible to the node rows, so this is the only place
    // it shows.
    if c.incompatible > 0 {
        faults.push(Fault::Incompatible { frames: c.incompatible });
    }
    // Only this capture's loss. The bridge's own count runs from its boot, mostly frames dropped
    // before anyone was listening.
    if let Some(status) = snapshot.bridge_status
        && status.dropped_since_attach > 0
    {
        faults.push(Fault::BridgeDropped { frames: u64::from(status.dropped_since_attach) });
    }
    if let Some(bridge) = &snapshot.bridge
        && bridge.reset_cause != ResetCause::PowerOn
    {
        faults.push(Fault::BridgeRestarted { cause: bridge.reset_cause });
    }
    // Below the turning duty the fan may stop by design. With the link down the reading is stale.
    if snapshot.link_up
        && let Some(fan) = snapshot.bridge_status.and_then(|status| status.fan)
        && fan.duty >= FanDuty::TURNS_FROM
        && fan.rpm == Some(0)
    {
        faults.push(Fault::FanStopped { duty_pct: fan.duty.get() });
    }
    // After the bridge's: a bridge fault touches every node, and these touch one.
    for (view, row) in snapshot.nodes.iter().zip(nodes) {
        if let Some(cause) = view.state.fault_restart {
            let times = view.state.fault_restarts;
            faults.push(Fault::NodeRestarted { node: row.name().to_owned(), cause, times });
        }
    }
    for (view, row) in snapshot.nodes.iter().zip(nodes) {
        let held = held_up(view.state.deaf_try, snapshot.now_ms);
        deaf(view.state.deaf_try, held, &view.state.deaf_tried_on, row, &mut notes, &mut faults);
    }
    (notes, faults)
}

/// Whether a request is owed for [`OWED_FAULT_AFTER_MS`] or longer at `now_ms`. A clock stepped
/// back past the time it was owed counts too, so a step cannot hide a deaf node.
fn held_up(tried: DeafTry, now_ms: i64) -> bool {
    matches!(tried, DeafTry::Owed { since_ms }
        if !(0..OWED_FAULT_AFTER_MS).contains(&now_ms.saturating_sub(since_ms)))
}

/// A deaf node's part. A request owed or not yet answered is neither, since the run is acting on
/// it, unless it is `held` up.
fn deaf(
    tried: DeafTry,
    held: bool,
    tried_on: &[u8],
    row: &NodeRow,
    notes: &mut Vec<Note>,
    faults: &mut Vec<Fault>,
) {
    let node = row.name().to_owned();
    match (tried, row.deaf.is_empty()) {
        (DeafTry::Owed { .. }, _) if !held => {}
        (DeafTry::Asked { .. }, _) => {}
        (DeafTry::Done, true) => {
            notes.push(Note::DeafRecalibrated { node, channels: tried_on.to_vec() });
        }
        (_, true) => {}
        (tried, false) => faults.push(Fault::StillDeaf {
            node,
            channels: row.deaf.clone(),
            recalibrated: tried == DeafTry::Done,
        }),
    }
}

/// The link's part: a note or a fault, only with the link down, and an incompatible bridge in
/// place of either. Every cause is matched, so a cause the transport adds is decided here before
/// it builds.
fn link(snapshot: &Snapshot, notes: &mut Vec<Note>, faults: &mut Vec<Fault>) {
    if snapshot.link_up {
        return;
    }
    if let Some(core) = &snapshot.incompatible {
        let (bridge, host, standing) = (core.version, BRIDGE_VERSION, core.standing);
        faults.push(Fault::BridgeIncompatible { bridge, host, standing });
        return;
    }
    let reason = snapshot.link_error.clone();
    let fault = |kind| reason.clone().map(|detail| Fault::LinkDown(LinkFault { kind, detail }));
    match snapshot.link_cause {
        Some(DisconnectCause::UsbTookBridge) => notes.push(Note::UsbHoldsBridge),
        Some(DisconnectCause::AwaitingPairing) => {
            notes.extend(reason.map(|notice| Note::WaitingOnPairing { notice }));
        }
        Some(DisconnectCause::AwaitingReady) => {
            notes.extend(reason.map(|notice| Note::WaitingOnReady { notice }));
        }
        Some(DisconnectCause::NotBonded) => faults.extend(fault(LinkFaultKind::NotBonded)),
        Some(DisconnectCause::MaybeNotBonded) => {
            faults.extend(fault(LinkFaultKind::MaybeNotBonded));
        }
        Some(DisconnectCause::RadioFailed) => faults.extend(fault(LinkFaultKind::RadioFailed)),
        Some(DisconnectCause::RadioOff) => faults.extend(fault(LinkFaultKind::RadioOff)),
        Some(DisconnectCause::NotAuthorized) => faults.extend(fault(LinkFaultKind::NotAuthorized)),
        Some(DisconnectCause::LocationRefused) => {
            faults.extend(fault(LinkFaultKind::LocationRefused));
        }
        Some(DisconnectCause::LocationOff) => faults.extend(fault(LinkFaultKind::LocationOff)),
        Some(DisconnectCause::StaleBond) => faults.extend(fault(LinkFaultKind::StaleBond)),
        Some(DisconnectCause::NoBond) => faults.extend(fault(LinkFaultKind::NoBond)),
        Some(DisconnectCause::PairingNotAccepted) => {
            faults.extend(fault(LinkFaultKind::PairingNotAccepted));
        }
        Some(DisconnectCause::NotAdvertising) => {
            faults.extend(fault(LinkFaultKind::NotAdvertising));
        }
        Some(DisconnectCause::SeveralAdvertising) => {
            faults.extend(fault(LinkFaultKind::SeveralAdvertising));
        }
        Some(DisconnectCause::Other) | None => faults.extend(fault(LinkFaultKind::Other)),
    }
}

/// The receiver's faults. A missing receiver is none: the header names it.
fn gps_faults(gps: &GpsView, faults: &mut Vec<Fault>) {
    if let GpsStatus::Failed(reason) = &gps.status {
        faults.push(Fault::GpsUnreadable { reason: reason.clone() });
    }
    if gps.counters.fixes == 0 && gps.counters.rejected > REJECTS_FAULT_PAST {
        let from = if gps.via_bridge {
            RejectsFrom::Bridge
        } else if gps.pinned_baud {
            RejectsFrom::PinnedBaud
        } else {
            match &gps.settled {
                Some((port, baud)) => RejectsFrom::Port { port: port.clone(), baud: *baud },
                None => RejectsFrom::Unknown,
            }
        };
        faults.push(Fault::GpsRejects { lines: gps.counters.rejected, from });
    }
}
