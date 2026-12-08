//! The app's wording, in the terminal's terms (the crate's `//!` has the table).
//! `wartui_app::view` decides what to say; this only words it.
//!
//! **Every `match` on a type the view carries names each variant, with no wildcard arm**, so a new
//! `Fault`, `Note`, `LinkFaultKind`, `NodeStatus`, `Planning`, `ScanShown` or `FeedLoss` fails to
//! compile here until it is worded.
//!
//! The terminal's fixes name its commands (`wartui flash-bridge`); a phone's name the app and the
//! bridge, which a phone updates itself.

use std::fmt::Write as _;
use std::path::Path;

use wartui_app::ops::NotReady;
use wartui_app::view::{
    Augmentation, Fault, FixShown, LinkFault, LinkFaultKind, NodeStatus, Note, Planning,
    ReceiverPort, ReceiverStatus, ReceiverSummary, RejectsFrom, ScanShown, View,
};
use wartui_core::feed::FeedLoss;
use wartui_core::position::PositionSource;
use wartui_proto::bus::Version;
use wartui_proto::link::{BRIDGE_VERSION, End, HOST_SILENCE_SECS, Standing, USB_TOOK_BRIDGE};
use wartui_proto::plan::{SCAN_CHANNELS, index_of};
use wartui_proto::reset::ResetCause;

use crate::flow::Said;
use crate::model::{LinkOver, TextLine, Tone};

pub mod captures;

/// The link line with no link open.
pub const NO_BRIDGE: &str = "no bridge";

/// The link line and the Scan tab's headline while a link is open and the bridge has not answered.
pub const LOOKING: &str = "looking for the bridge";

/// Why Start is locked before the bridge has announced itself.
pub const NOT_ANSWERED: &str = "the bridge has not answered yet";

/// Why Start is locked with the link down.
pub const LINK_IS_DOWN: &str = "the link is down";

/// Why Start is locked with no node ready.
pub const NO_NODE_READY: &str = "no node is ready";

/// Why Start is locked while a capture runs.
pub const SCAN_RUNNING: &str = "a scan is running";

/// Why Start is locked while a capture stops.
pub const SCAN_STOPPING: &str = "the scan is stopping";

/// The Scan tab's headline while the capture waits for a fix.
pub const WAITING_FOR_FIX: &str = "waiting for a fix before the scan starts";

/// The notice when the capture takes no command: its queue is full, or it has stopped.
pub const ENGINE_BUSY: &str = "the capture is not accepting commands";

/// The notice for Connect on a phone that gave the app no Bluetooth.
pub const NO_RADIO: &str = "Bluetooth is not available to the app";

/// `n` with a comma between each group of three digits.
#[must_use]
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Channel numbers in scan-table order as runs of the table, `1-11,36-48`, or `none`. A number the
/// table lacks is left out.
#[must_use]
pub fn channel_list(channels: &[u8]) -> String {
    let mut indices: Vec<u8> = channels.iter().filter_map(|&channel| index_of(channel)).collect();
    indices.sort_unstable();
    indices.dedup();
    let number = |idx: u8| SCAN_CHANNELS.get(usize::from(idx)).copied().unwrap_or(0);
    let mut out = String::new();
    let mut runs = indices.iter().peekable();
    while let Some(&start) = runs.next() {
        let mut end = start;
        while runs.peek().is_some_and(|&&next| next == end + 1) {
            end = *runs.next().unwrap_or(&end);
        }
        if !out.is_empty() {
            out.push(',');
        }
        // Writing into a `String` cannot fail.
        let _ = if start == end {
            write!(out, "{}", number(start))
        } else {
            write!(out, "{}-{}", number(start), number(end))
        };
    }
    if out.is_empty() { "none".to_owned() } else { out }
}

/// What the operator most needs to know about a node.
#[must_use]
pub fn status(status: NodeStatus) -> String {
    match status {
        NodeStatus::NeedsUpdate => "needs update".to_owned(),
        NodeStatus::HostBehind => "host behind".to_owned(),
        NodeStatus::Starting => "starting".to_owned(),
        NodeStatus::NoHeartbeat => "no heartbeat".to_owned(),
        NodeStatus::OffBus => "off bus".to_owned(),
        NodeStatus::Stale => "stale".to_owned(),
        NodeStatus::Rebooted { times } => format!("rebooted x{times}"),
        NodeStatus::Alive => "alive".to_owned(),
    }
}

/// What the bridge's planner scans: `scan wifi`, `scan wifi +bt N7`.
#[must_use]
pub fn scan(scan: &ScanShown) -> String {
    match scan {
        ScanShown::Unknown => "scan —".to_owned(),
        ScanShown::Stopped => "scan stopped".to_owned(),
        ScanShown::Wifi => "scan wifi".to_owned(),
        ScanShown::WifiBluetooth { node: Some(node) } => format!("scan wifi +bt {node}"),
        // The bridge keeps a lone node on Wi-Fi, so Bluetooth waits for a second to join.
        ScanShown::WifiBluetooth { node: None } => "scan wifi +bt waiting for a second node".into(),
    }
}

/// How many nodes hold a share, or why none does.
#[must_use]
pub fn planning(planning: Planning) -> String {
    match planning {
        Planning::Shares { held, of } => format!("{held} of {of}"),
        Planning::NoneUsable { alive } => format!("{alive} alive, none usable"),
        Planning::WaitingForNodes => "waiting for nodes".to_owned(),
        Planning::NeedUpdate { nodes: 1 } => "1 needs update".to_owned(),
        Planning::NeedUpdate { nodes } => format!("{nodes} need update"),
        Planning::HostBehind { nodes } => format!("{nodes} host behind"),
        Planning::Undrivable { nodes } => format!("{nodes} undrivable"),
        Planning::AllSilent => "all nodes silent".to_owned(),
    }
}

/// Why the link is down: what the transport names, or its own account when it names nothing.
#[must_use]
pub fn link_fault(fault: &LinkFault) -> String {
    let named = match fault.kind {
        LinkFaultKind::NotAdvertising => "bridge out of range",
        LinkFaultKind::NotBonded => "bridge not paired",
        LinkFaultKind::MaybeNotBonded => "bridge may not be paired",
        LinkFaultKind::RadioOff => "Bluetooth is off",
        LinkFaultKind::NotAuthorized => "Bluetooth permission refused",
        LinkFaultKind::StaleBond => "pairing is stale; forget and pair again",
        LinkFaultKind::SeveralAdvertising => "several bridges nearby",
        LinkFaultKind::Other => return fault.detail.clone(),
    };
    named.to_owned()
}

/// Why the phone's location feed stopped.
#[must_use]
pub const fn feed_loss(loss: FeedLoss) -> &'static str {
    match loss {
        FeedLoss::Denied => "location permission refused",
        FeedLoss::Disabled => "the phone's location is off",
        FeedLoss::Unavailable => "the phone cannot place itself",
    }
}

/// A fault, as the terminal's fault box words it, leading with what to do or what broke.
#[must_use]
pub fn fault(fault: &Fault) -> String {
    match fault {
        Fault::BridgeIncompatible { bridge, host, standing } => {
            incompatible(*bridge, *host, *standing)
        }
        Fault::LinkDown(link) => format!("link down: {}", link_fault(link)),
        Fault::StoreDropped { rows } => format!("store dropped {}", thousands(*rows)),
        Fault::Unswept { pool, channels } => {
            format!("pool {pool}: {} unswept, no node can tune them", channel_list(channels))
        }
        Fault::GpsUnreadable { reason } => format!("gps unreadable: {reason}"),
        Fault::GpsRejects { lines, from } => {
            let rejected = thousands(*lines);
            match from {
                RejectsFrom::Bridge => {
                    format!(
                        "gps: {rejected} unreadable lines and no fix from the bridge's receiver"
                    )
                }
                RejectsFrom::PinnedBaud => {
                    format!("gps: {rejected} unreadable lines and no fix — wrong baud rate?")
                }
                RejectsFrom::Port { port, baud } => {
                    format!("gps: {rejected} unreadable lines and no fix from {port} @{baud}")
                }
                RejectsFrom::Unknown => format!("gps: {rejected} unreadable lines and no fix"),
            }
        }
        Fault::Undecodable { frames } => format!("undecodable {}", thousands(*frames)),
        Fault::Garbled { frames } => format!("garbled {}", thousands(*frames)),
        Fault::Incompatible { frames } => {
            format!("{} frames from an older firmware — update", thousands(*frames))
        }
        Fault::BridgeDropped { frames } => format!("bridge dropped {}", thousands(*frames)),
        Fault::BridgeRestarted { cause } => restart(*cause).to_owned(),
        Fault::FanStopped { duty_pct } => {
            format!("fan stopped at {duty_pct}%: unplugged or stalled")
        }
        Fault::NodeRestarted { node, cause, times } => {
            let times = if *times > 1 { format!(" (×{times})") } else { String::new() };
            format!("{node} restarted: {cause}{times}")
        }
    }
}

/// A bridge restart's cause.
const fn restart(cause: ResetCause) -> &'static str {
    match cause {
        // Never a fault, so never asked for.
        ResetCause::PowerOn => "bridge powered on",
        ResetCause::Software => "bridge rebooted (firmware reset)",
        ResetCause::Watchdog => "bridge rebooted (watchdog)",
        ResetCause::Lockup => "bridge rebooted (CPU lockup)",
        ResetCause::Brownout => "bridge rebooted (brownout)",
        ResetCause::External => "bridge rebooted (reset over USB)",
        ResetCause::Unknown => "bridge rebooted (cause unknown)",
    }
}

/// A note, as the terminal's footer words it.
#[must_use]
pub fn note(note: &Note) -> String {
    match note {
        Note::BufferFull { wifi, bluetooth } => {
            let figures: Vec<String> = [("wifi", *wifi), ("ble", *bluetooth)]
                .into_iter()
                .filter(|(_, n)| *n > 0)
                .map(|(kind, n)| format!("{kind} {}", thousands(n)))
                .collect();
            format!("buffer full {}", figures.join("  "))
        }
        Note::UsbHoldsBridge => {
            format!("link down: {USB_TOOK_BRIDGE}; back {HOST_SILENCE_SECS} s after USB goes quiet")
        }
        Note::WaitingOnPairing { notice } | Note::WaitingOnReady { notice } => notice.clone(),
        Note::BridgeMinorApart { bridge, host, older: End::Bridge } => {
            format!("update the bridge: bridge {bridge} is older than wartui {host}")
        }
        Note::BridgeMinorApart { bridge, host, older: End::Host } => {
            format!("update the app: bridge {bridge} is newer than wartui {host}")
        }
    }
}

/// A bridge that shares only the frozen core with this build, and the fix, first.
#[must_use]
pub fn incompatible(bridge: Version, host: Version, standing: Standing) -> String {
    match standing {
        Standing::Apart { older: End::Bridge } => format!(
            "update the bridge: firmware {bridge} is older than wartui {host}, which only \
             updates or resets it"
        ),
        Standing::Apart { older: End::Host } => format!(
            "update the app: bridge firmware {bridge} is newer than wartui {host}, which only \
             updates or resets it"
        ),
        // The last two are never incompatible, and read as a build this one cannot read.
        Standing::OtherBuild | Standing::Same | Standing::Fewer { .. } => format!(
            "update the bridge to this app's firmware: bridge firmware {bridge} and wartui \
             {host} are different builds"
        ),
    }
}

/// Why the wait for the bridge's `Ready` ended without it.
#[must_use]
pub fn not_ready(why: &NotReady) -> String {
    match why {
        NotReady::Down(reason) | NotReady::Retried(reason) => reason.clone(),
        NotReady::Closed => "the link closed".to_owned(),
        NotReady::SilentAfterPairing => "the bridge did not answer".to_owned(),
        NotReady::PairingRanOut => "the pairing wait ran out".to_owned(),
        NotReady::Incompatible(core) => incompatible(core.version, BRIDGE_VERSION, core.standing),
    }
}

/// What the receiver's sentences say of its fix: `3D fix (DGPS)`.
#[must_use]
pub fn fix(fix: FixShown) -> String {
    let suffix = |augmented| match augmented {
        Augmentation::None => "",
        Augmentation::Dgps => " (DGPS)",
        Augmentation::RtkFixed => " (RTK fixed)",
        Augmentation::RtkFloat => " (RTK float)",
        Augmentation::DeadReckoning => " (dead reckoning)",
    };
    match fix {
        FixShown::Searching => "searching".to_owned(),
        FixShown::WaitingForSentences => "waiting for sentences".to_owned(),
        FixShown::ThreeD { augmented } => format!("3D fix{}", suffix(augmented)),
        FixShown::TwoD { augmented } => format!("2D fix{}", suffix(augmented)),
        FixShown::Unspecified { augmented } => format!("fix{}", suffix(augmented)),
    }
}

/// The bridge's receiver while it talks: what its sentences say of its fix, and the satellites in
/// its solution. `None` while it is silent, and with no receiver on the bridge.
fn bridge_receiver(view: &View) -> Option<(FixShown, Option<u8>)> {
    let receiver = view.receiver.as_ref().filter(|r| r.port == ReceiverPort::Bridge)?;
    let ReceiverStatus::Reading { fix, silent_secs: None } = receiver.status else {
        return None;
    };
    let satellites = match receiver.summary {
        ReceiverSummary::Positioning { satellites } => satellites,
        ReceiverSummary::Failed { .. }
        | ReceiverSummary::Connecting
        | ReceiverSummary::Scanning { .. }
        | ReceiverSummary::Searching
        | ReceiverSummary::StaleFix
        | ReceiverSummary::NoReceiver => receiver.sky.as_ref().and_then(|sky| sky.used),
    };
    Some((fix, satellites))
}

/// Where the rows are placed: `pos phone, 4 m`, `pos bridge, 9 sats`, or `pos none` and why the
/// phone's feed stopped. A bridge with no receiver is never mentioned.
#[must_use]
pub fn position(view: &View) -> String {
    let at = &view.position;
    if at.located {
        match at.source {
            PositionSource::Platform => {
                return at.accuracy_m.map_or_else(
                    || "pos phone".to_owned(),
                    |meters| format!("pos phone, {meters:.0} m"),
                );
            }
            PositionSource::Gps => {
                return match bridge_receiver(view) {
                    Some((_, Some(n))) => format!("pos bridge, {n} sats"),
                    Some((_, None)) => "pos bridge".to_owned(),
                    None => "pos gps".to_owned(),
                };
            }
            PositionSource::Static => return "pos fixed".to_owned(),
            PositionSource::None => {}
        }
    }
    match view.platform.and_then(|platform| platform.loss) {
        Some(loss) => format!("pos none: {}", feed_loss(loss)),
        None => "pos none".to_owned(),
    }
}

/// What the wait for a fix is waiting on: the bridge's receiver while it talks, else the phone's
/// feed, else nothing at all.
#[must_use]
pub fn fix_wait(view: &View) -> String {
    if let Some((shown, _)) = bridge_receiver(view) {
        return format!("bridge gps: {}", fix(shown));
    }
    match view.platform {
        Some(platform) => match platform.loss {
            Some(loss) => format!("phone: {}", feed_loss(loss)),
            None => "waiting for the phone's location".to_owned(),
        },
        None => "no source has a fix yet".to_owned(),
    }
}

/// The Scan tab's headline with no capture: how many nodes are ready.
#[must_use]
pub fn idle(ok: u32, total: u32) -> String {
    if total == 0 {
        "idle - waiting for nodes".to_owned()
    } else {
        format!("idle - {ok} of {total} nodes ready")
    }
}

/// How many nodes are fine, and each that is not: `13 of 14 ok   N4 stale`.
#[must_use]
pub fn nodes_line(ok: u32, total: u32, others: &[(String, NodeStatus)]) -> String {
    let mut line = format!("{ok} of {total} ok");
    if !others.is_empty() {
        let named: Vec<String> =
            others.iter().map(|(name, shown)| format!("{name} {}", status(*shown))).collect();
        line.push_str("   ");
        line.push_str(&named.join(", "));
    }
    line
}

/// The header's link line: `BT 96:C4 up`, `SIM up`, `no bridge`, or `link down: {why}`. `waiting`
/// is what the wait for the bridge last said, shown until a view arrives.
#[must_use]
pub fn link_line(
    over: Option<LinkOver>,
    view: Option<&View>,
    waiting: Option<&TextLine>,
) -> TextLine {
    let Some(over) = over else { return TextLine::new(NO_BRIDGE, Tone::Hint) };
    let Some(view) = view else {
        return waiting.cloned().unwrap_or_else(|| TextLine::new(LOOKING, Tone::Hint));
    };
    if view.link.up {
        let tail = view.bridge.as_ref().map(|bridge| format!(" {}", bridge.mac_tail));
        let tail = tail.as_deref().unwrap_or_default();
        let line = match over {
            LinkOver::Bluetooth => format!("BT{tail} up"),
            LinkOver::Usb => format!("USB{tail} up"),
            LinkOver::Simulated => "SIM up".to_owned(),
        };
        return TextLine::new(line, Tone::Ok);
    }
    let fault = view
        .faults
        .iter()
        .find_map(|fault| if let Fault::LinkDown(link) = fault { Some(link) } else { None });
    if let Some(link) = fault {
        return TextLine::new(format!("link down: {}", link_fault(link)), Tone::Fault);
    }
    if view.notes.contains(&Note::UsbHoldsBridge) {
        return TextLine::new(note(&Note::UsbHoldsBridge), Tone::Warning);
    }
    TextLine::new("link down", Tone::Fault)
}

/// The notice for a capture file that could not be made at `path`.
#[must_use]
pub fn creating(path: &Path, error: &dyn std::fmt::Display) -> String {
    format!("creating {}: {error}", path.display())
}

/// The notice for a link that did not open.
#[must_use]
pub fn not_opened(error: &dyn std::fmt::Display) -> String {
    format!("opening the link: {error}")
}

/// The notice for a simulator that did not start.
#[must_use]
pub fn not_simulated(error: &dyn std::fmt::Display) -> String {
    format!("starting the simulator: {error}")
}

/// The notice for a Connect whose bridge name names no bridge.
#[must_use]
pub fn not_a_bridge(given: &str) -> String {
    format!("{given} is not a bridge's address")
}

/// A notice the flow raises, naming `file`, the capture's, where it says one was saved.
pub(crate) fn said(said: Said, file: Option<&str>) -> TextLine {
    let saved = |lead: &str| match file {
        Some(file) => format!("{lead}; {file} saved"),
        None => lead.to_owned(),
    };
    match said {
        Said::NeedsBridge => TextLine::new("connect a bridge first", Tone::Warning),
        Said::StillConnecting => TextLine::new(NOT_ANSWERED, Tone::Warning),
        Said::BridgeConnected => {
            TextLine::new("a bridge is connected: disconnect it first", Tone::Warning)
        }
        Said::ScanRunning => TextLine::new(SCAN_RUNNING, Tone::Warning),
        Said::ScanStopping => TextLine::new(SCAN_STOPPING, Tone::Warning),
        Said::CaptureSaved => TextLine::new(saved("disconnected"), Tone::Ok),
        Said::LinkClosed => TextLine::new("the link closed", Tone::Warning),
        Said::LinkClosedCaptureSaved => TextLine::new(saved("the link closed"), Tone::Warning),
        Said::StopFailed => TextLine::new("the capture may not have closed out", Tone::Fault),
        Said::CaptureNotStarted => {
            TextLine::new("the capture did not start: the watch on the bridge failed", Tone::Fault)
        }
    }
}

#[cfg(test)]
mod tests {
    use wartui_proto::plan::ChannelPool;

    use super::*;

    #[test]
    fn wording_covers_every_fault_and_note() {
        let version = Version::new(0, 1, 0);
        let link = |kind| LinkFault { kind, detail: "the transport's account".to_owned() };
        let faults = [
            Fault::BridgeIncompatible {
                bridge: version,
                host: BRIDGE_VERSION,
                standing: Standing::Apart { older: End::Bridge },
            },
            Fault::LinkDown(link(LinkFaultKind::Other)),
            Fault::StoreDropped { rows: 1_200 },
            Fault::Unswept { pool: ChannelPool::All, channels: vec![165] },
            Fault::GpsUnreadable { reason: "unplugged".to_owned() },
            Fault::GpsRejects { lines: 40, from: RejectsFrom::Bridge },
            Fault::Undecodable { frames: 1 },
            Fault::Garbled { frames: 2 },
            Fault::Incompatible { frames: 3 },
            Fault::BridgeDropped { frames: 4 },
            Fault::BridgeRestarted { cause: ResetCause::Watchdog },
            Fault::FanStopped { duty_pct: 60 },
            Fault::NodeRestarted { node: "N3".to_owned(), cause: ResetCause::Brownout, times: 2 },
        ];
        for shown in &faults {
            assert!(!fault(shown).is_empty(), "{shown:?}");
        }
        let notes = [
            Note::BufferFull { wifi: 10, bluetooth: 0 },
            Note::UsbHoldsBridge,
            Note::WaitingOnPairing { notice: "pairing".to_owned() },
            Note::WaitingOnReady { notice: "waiting".to_owned() },
            Note::BridgeMinorApart { bridge: version, host: BRIDGE_VERSION, older: End::Host },
        ];
        for shown in &notes {
            assert!(!note(shown).is_empty(), "{shown:?}");
        }
        for kind in [
            LinkFaultKind::NotBonded,
            LinkFaultKind::MaybeNotBonded,
            LinkFaultKind::RadioOff,
            LinkFaultKind::NotAuthorized,
            LinkFaultKind::StaleBond,
            LinkFaultKind::NotAdvertising,
            LinkFaultKind::SeveralAdvertising,
            LinkFaultKind::Other,
        ] {
            assert!(!link_fault(&link(kind)).is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn wording_names_link_fault_when_transport_names_its_kind() {
        let fault = LinkFault { kind: LinkFaultKind::NotAdvertising, detail: "x".to_owned() };
        assert_eq!(link_fault(&fault), "bridge out of range");
        let other = LinkFault { kind: LinkFaultKind::Other, detail: "the cable".to_owned() };
        assert_eq!(link_fault(&other), "the cable");
    }

    #[test]
    fn wording_lists_unready_nodes_when_some_are_not_ok() {
        let others = [("N4".to_owned(), NodeStatus::Stale)];
        assert_eq!(nodes_line(13, 14, &others), "13 of 14 ok   N4 stale");
        assert_eq!(nodes_line(3, 3, &[]), "3 of 3 ok");
    }
}
