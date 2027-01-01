//! The app's wording, in the terminal's terms (the crate's `//!` has the table).
//! `wartui_app::view` decides what to say; this only words it.
//!
//! **Every `match` on a type the view carries names each variant, with no wildcard arm**, so a new
//! `Fault`, `WriteFailure`, `StopReason`, `Note`, `LinkFaultKind`, `NodeStatus`, `Planning`,
//! `ScanShown`, `FeedLoss`, `ShareShown`, `PowerCycle`, `SdShown`, `Constellation`,
//! `DisconnectCause`, `SourceKind` or `SourceState` fails to compile here until it is worded.
//!
//! **A source is named as the operator knows it**, "phone Wi-Fi", from its kind and radio alone:
//! the view carries no name of its own, which can be an interface or a platform's API.
//!
//! **A line that names the thing the app runs on takes its noun from [`Host`]**: "this phone",
//! "this iPad". A constant that says "phone" names other people's hardware, or belongs to USB or
//! the phone's own radios as sources, which only the Android app offers.
//!
//! The terminal's fixes name its commands. A phone's name the app and the device, and
//! `wartui update-device` only where a computer is the remedy.
//!
//! **A drop the transport names no cause for gives only its reason**, which is plain but may be
//! worded for a desktop. [`unnamed`] finds those a phone words its own way by the transport's own
//! constants, so the wordings cannot drift. Every `DisconnectCause::Other` goes through it, so the
//! link line, the fault and the Device tab's problem say the same.
//!
//! **No line holds a stack's own words** (`wartui_bridge::reasons`' rule): an error from a file,
//! the radio, the GPS port or a site is worded by what failed, and its text goes to the log where
//! the failure is reported.

use std::fmt::Write as _;

use wartui_app::ops::NotReady;
use wartui_app::session::MissingSource;
use wartui_app::view::{
    Augmentation, FanShown, Fault, FirmwareShown, FixShown, HostShown, LinkFault, LinkFaultKind,
    NodeStatus, Note, Planning, PowerAnswered, PowerCycle, ReceiverPort, ReceiverStatus,
    ReceiverSummary, RejectsFrom, ScanShown, SdShown, Severity, ShareShown, SkyView, SourceRow,
    View, channel_numbers, listed_channels,
};
use wartui_bridge::reasons::{self, ANSWERED, NOT_ATTACHED};
use wartui_bridge::{DisconnectCause, NOT_OPENED, PORT_FORBIDDEN, TransportError};
use wartui_core::engine::{StopReason, WriteFailure};
use wartui_core::feed::FeedLoss;
use wartui_core::nmea::Constellation;
use wartui_core::position::PositionSource;
use wartui_core::record::{SourceKind, SourceRadio};
use wartui_core::source::SourceState;
use wartui_core::space::{RESERVE, whole_mib};
use wartui_proto::bonds::MAX_BONDS;
use wartui_proto::bus::Version;
use wartui_proto::link::{
    BRIDGE_VERSION, End, HOST_SILENCE_SECS, PAIR_WINDOW_SECS, PowerOutcome, SdState, Standing,
};
use wartui_proto::plan::{SCAN_CHANNELS, index_of};
use wartui_proto::reset::ResetCause;

use crate::flow::Said;
use crate::host::{Host, HostPlatform};
use crate::model::{LinkOver, TextLine, Tone};
use crate::settings::{Distance, Temperature, Units};

pub mod captures;
pub mod map;
pub mod settings;
pub(crate) mod update;

/// The link line with no link open.
pub const NO_BRIDGE: &str = "no device";

/// The link line and the Scan tab's headline while a link is open and the bridge has not answered.
pub const CONNECTING: &str = "connecting to the device";

/// The notice for an intent that needs a device, with none connected, why FORGET ALL PAIRINGS is
/// locked then, and why Start is on a phone with no radio to scan with instead.
pub const CONNECT_FIRST: &str = "connect a device first";

/// The notice for a Connect or a search while a capture with no device runs or stops.
pub const STOP_SCAN_FIRST: &str = "stop the scan before you connect a device";

/// Why Start is locked before the bridge has announced itself, and a problem's line over USB while
/// the device has said nothing yet.
pub const NOT_ANSWERED: &str = "the device has not answered yet";

/// Why Start is locked with the link down.
pub const LINK_IS_DOWN: &str = "the link is down";

/// Why Start is locked with no node ready.
pub const NO_NODE_READY: &str = "no node is ready";

/// Why Start is locked while a capture runs.
pub const SCAN_RUNNING: &str = "a scan is running";

/// Why Start is locked while a capture stops.
pub const SCAN_STOPPING: &str = "the scan is stopping";

/// The Scan tab's line where a capture with no device could start.
pub const PHONE_ONLY_READY: &str = "no device connected: this phone's radios only";

/// The Scan tab's line while a capture with no device runs.
pub const PHONE_ONLY: &str = "no device: this phone's radios only";

/// Why Start is locked while a device is being connected, when the phone's radios could scan
/// without it.
pub const CANCEL_CONNECT_FIRST: &str = "the device has not answered yet: to scan with this phone's \
                                        radios only, tap CANCEL on the Device tab first";

/// The Scan tab's headline while the capture waits for a fix.
pub const WAITING_FOR_FIX: &str = "waiting for a fix before the scan starts";

/// The notice when the capture takes no command: its queue is full, or it has stopped.
pub const ENGINE_BUSY: &str = "the capture is not accepting commands";

/// Why the link is down while a USB host holds the device: the transport's own reason.
const USB_TOOK_DEVICE: &str = wartui_bridge::USB_TOOK_DEVICE;

/// The notice for Connect on a phone that gave the app no Bluetooth.
pub const NO_RADIO: &str = "Bluetooth is not available to the app";

/// The notice for `ConnectUsb` with nothing on the phone's USB port.
pub const NO_USB_PORT: &str = "no device is on the phone's USB port";

/// Why the USB link is down with no device's DATA port among what is plugged in.
pub const NO_USB_DEVICE: &str =
    "no device on the USB port: check its cable goes to the device's DATA port";

/// Why a link is down that opened and heard nothing back.
pub const NO_ANSWER: &str = "the device did not answer";

/// What [`NO_ANSWER`] asks of the operator.
pub const NO_ANSWER_DETAIL: &str = "if it stays silent, power-cycle the device";

/// Why a USB link is down whose port failed while it was open, as a pulled cable leaves it.
pub const USB_DROPPED: &str = "the USB connection dropped";

/// Why a USB link stays down while the device it was on is not plugged in.
pub const UNPLUGGED: &str = "the device is unplugged";

/// Why a USB link is down whose port the phone would not let the app open.
pub const USB_REFUSED: &str =
    "the phone refused the USB port: unplug the device and plug it back in";

/// Why a USB link is down whose port did not open, for any other reason.
pub const USB_NOT_OPENED: &str = "the USB port did not open: unplug the device and plug it back in";

/// Why a USB link is down whose port the phone would not list.
pub const USB_NOT_LISTED: &str =
    "the phone's USB port could not be read: unplug the device and plug it back in";

/// The notice for a link that did not open, and a drop whose reason names a desktop's remedy.
pub const NOT_CONNECTED: &str = "could not connect to the device";

/// The notice for a simulator that did not start.
pub const NOT_SIMULATED: &str = "could not start the simulator";

/// The notice for a capture whose file, or the directory it goes in, could not be made.
pub const CAPTURE_NOT_CREATED: &str = "could not create the capture file";

/// The line for an upload whose temporary folder could not be made.
pub const UPLOAD_FOLDER_NOT_CREATED: &str = "could not create the upload's temporary folder";

/// The fault for a GPS receiver the phone cannot read. Its reason goes to the log
/// (`wartui_core::gps`).
pub const GPS_UNREADABLE: &str = "gps unreadable";

/// A problem's line: a search for devices failed in a way the phone has no words for. The
/// radio's words go to the log.
pub const SEARCH_FAILED: &str = "the search for devices failed";

/// What to do about [`SEARCH_FAILED`] on iOS. Its picker can stop opening for good, and only a
/// restart of the phone brings it back (`docs/ios-bluetooth-findings.md`).
#[must_use]
pub fn search_failed_detail(host: Host) -> Option<String> {
    (host.platform == HostPlatform::Ios)
        .then(|| format!("if it fails again, restart this {}", host.noun()))
}

/// The detail of the USB box for a device that is not a wartui device's DATA port.
pub const NOT_DATA_PORT: &str = "this is not a wartui device's DATA port";

/// The detail of the USB box for a device the phone handed over and that did not open.
pub const USB_DEVICE_NOT_OPENED: &str =
    "the USB device did not open: unplug it and plug it back in";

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
        NodeStatus::HostBehind => "newer firmware".to_owned(),
        NodeStatus::Starting => "starting".to_owned(),
        NodeStatus::NoHeartbeat => "no heartbeat".to_owned(),
        NodeStatus::OffBus => "not found".to_owned(),
        NodeStatus::RadioOff => "radio off".to_owned(),
        NodeStatus::Stale => "stale".to_owned(),
        NodeStatus::Deaf { channels } => {
            format!("deaf on {}", listed_channels(&channel_numbers(channels)))
        }
        NodeStatus::Rebooted { times } => format!("rebooted x{times}"),
        NodeStatus::Alive => "alive".to_owned(),
    }
}

/// What the capture scans: `scan wifi`, `scan wifi + bt`. `scan` is the nodes' half, which is
/// Wi-Fi alone in a capture whose Bluetooth a source on the phone has (`source_has_bluetooth`),
/// and the capture still scans both.
#[must_use]
pub fn scan(scan: &ScanShown, source_has_bluetooth: bool) -> String {
    match scan {
        ScanShown::Wifi | ScanShown::WifiBluetooth { .. } if source_has_bluetooth => {
            "scan wifi + bt".to_owned()
        }
        ScanShown::Unknown => "scan —".to_owned(),
        ScanShown::Stopped => "scan stopped".to_owned(),
        ScanShown::Wifi => "scan wifi".to_owned(),
        ScanShown::WifiBluetooth { node: Some(_) } => "scan wifi + bt".to_owned(),
        // The bridge keeps a lone node on Wi-Fi, so Bluetooth waits for a second to join.
        ScanShown::WifiBluetooth { node: None } => {
            "scan wifi + bt waiting for a second node".into()
        }
    }
}

/// What a capture with no device scans with `sources`, the phone's, and with Bluetooth when it was
/// started with `bluetooth`: `scan wifi`, `scan wifi + bt`, `scan cell`. Cell towers beside Wi-Fi
/// go unsaid, as they do with a device: the sources' lines name them.
#[must_use]
pub fn scan_with_phone(sources: &[SourceRow], bluetooth: bool) -> String {
    let wifi = sources.iter().any(|source| source.radio == SourceRadio::Wifi);
    let hears = if wifi { "wifi" } else { "cell" };
    format!("scan {hears}{}", if bluetooth { " + bt" } else { "" })
}

/// How many nodes hold a share, or why none does.
#[must_use]
pub fn planning(planning: Planning) -> String {
    match planning {
        Planning::NoDevice => "no nodes".to_owned(),
        Planning::Shares { held, of } => format!("{held} of {of}"),
        Planning::NoneUsable { alive } => format!("{alive} alive, none usable"),
        Planning::WaitingForNodes => "waiting for nodes".to_owned(),
        Planning::NeedUpdate { nodes: 1 } => "1 needs update".to_owned(),
        Planning::NeedUpdate { nodes } => format!("{nodes} need update"),
        Planning::HostBehind { nodes } => format!("{nodes} newer firmware"),
        Planning::Undrivable { nodes } => format!("{nodes} undrivable"),
        Planning::AllSilent => "all nodes silent".to_owned(),
    }
}

/// Why the link is down: what the transport names, or its own account when it names nothing.
#[must_use]
pub fn link_fault(fault: &LinkFault, host: Host) -> String {
    let cause = match fault.kind {
        LinkFaultKind::NotAdvertising => DisconnectCause::NotAdvertising,
        LinkFaultKind::NotBonded => DisconnectCause::NotBonded,
        LinkFaultKind::MaybeNotBonded => DisconnectCause::MaybeNotBonded,
        LinkFaultKind::RadioFailed => DisconnectCause::RadioFailed,
        LinkFaultKind::RadioOff => DisconnectCause::RadioOff,
        LinkFaultKind::NotAuthorized => DisconnectCause::NotAuthorized,
        LinkFaultKind::LocationRefused => DisconnectCause::LocationRefused,
        LinkFaultKind::LocationOff => DisconnectCause::LocationOff,
        LinkFaultKind::StaleBond => DisconnectCause::StaleBond,
        LinkFaultKind::NoBond => DisconnectCause::NoBond,
        LinkFaultKind::PairingNotAccepted => DisconnectCause::PairingNotAccepted,
        LinkFaultKind::SeveralAdvertising => DisconnectCause::SeveralAdvertising,
        LinkFaultKind::Other => DisconnectCause::Other,
    };
    disconnect_cause(cause, &fault.detail, host)
}

/// Why the link went down, by its cause, so the connected screen's fault and the connect's link
/// line say the same. Only [`DisconnectCause::Other`] gives the transport's `reason`, as
/// [`unnamed`] words it: the rest is worded for a terminal.
#[must_use]
pub fn disconnect_cause(cause: DisconnectCause, reason: &str, host: Host) -> String {
    let named = match cause {
        DisconnectCause::RadioFailed => return radio_failed(host),
        DisconnectCause::RadioOff => "Bluetooth is off",
        DisconnectCause::NotAuthorized => "Bluetooth permission refused",
        DisconnectCause::LocationRefused => PRECISE_LOCATION_NEEDED,
        DisconnectCause::LocationOff => return location_off(host),
        DisconnectCause::NotAdvertising => "device out of range",
        DisconnectCause::SeveralAdvertising => "several devices nearby",
        DisconnectCause::NotBonded | DisconnectCause::StaleBond
            if host.platform == HostPlatform::Ios =>
        {
            PAIRING_LOST
        }
        // No connect pairs there, so the drop is no refusal.
        DisconnectCause::MaybeNotBonded if host.platform == HostPlatform::Ios => UNREACHED,
        DisconnectCause::NotBonded => "device not paired",
        DisconnectCause::MaybeNotBonded => "device may not be paired",
        DisconnectCause::StaleBond => return forgot(host),
        DisconnectCause::NoBond => return phone_forgot(host),
        DisconnectCause::PairingNotAccepted => PAIRING_NOT_ACCEPTED,
        DisconnectCause::AwaitingPairing => return accept_pairing(host),
        DisconnectCause::AwaitingReady => "waiting for the device to answer",
        DisconnectCause::UsbTookBridge => return usb_took(),
        DisconnectCause::Other => return unnamed(reason, host),
    };
    named.to_owned()
}

/// The transport's `reason` for a failure it names no cause for, in the phone's words, or as it is
/// when the phone has none. The transport's lines are plain (`wartui_bridge::reasons`), and some
/// are worded for a desktop:
///
/// - No device found is [`NO_USB_DEVICE`] and a silent one [`NO_ANSWER`]: the transport's text
///   names flags and commands a phone lacks.
/// - A port that failed a read or a write is [`USB_DROPPED`], found by the transport's own line.
/// - A device off the port list is [`UNPLUGGED`]: the transport's text gives its octets.
/// - A port the OS refused is [`USB_REFUSED`], and one that did not open otherwise, or opened and
///   could not be used, [`USB_NOT_OPENED`]: the transport's text names the port, and a desktop's
///   commands.
/// - A port that talks but not as a device is [`NO_USB_DEVICE`]: the transport's text names the
///   port.
/// - A port list the OS would not give is [`USB_NOT_LISTED`]: the transport's names the PC.
/// - A Bluetooth connect that did not reach the device is [`UNREACHED`], the line for a device that
///   gives no sign of itself: the transport's text says how the connect failed.
/// - The radio's lines are the phone's own for the same failure, since the transport's name this
///   PC or this host.
/// - Any other line that names a desktop's remedy is [`NOT_CONNECTED`]
///   (`reasons::desktop_words_in`).
///
/// A silent device is looked for first, since a sweep's reason joins several boards' reasons.
#[must_use]
pub fn unnamed(reason: &str, host: Host) -> String {
    let words = if reason == TransportError::NoBridgeFound.to_string() {
        NO_USB_DEVICE
    } else if reason.contains(ANSWERED) {
        NO_ANSWER
    } else if reason == reasons::USB_DROPPED {
        USB_DROPPED
    } else if reason.ends_with(NOT_ATTACHED) {
        UNPLUGGED
    } else if reason.starts_with(NOT_OPENED) {
        // Both start alike, so the refusal is told by its end.
        if reason.ends_with(PORT_FORBIDDEN) { USB_REFUSED } else { USB_NOT_OPENED }
    } else if reason.starts_with(reasons::NOT_USED) {
        USB_NOT_OPENED
    } else if reason.ends_with(reasons::TALKING) {
        NO_USB_DEVICE
    } else if reason.ends_with(reasons::CHECK_IN_REACH) {
        UNREACHED
    } else if let Some(words) = radio(reason, host) {
        return words;
    } else if reasons::desktop_words_in(reason).is_some() {
        NOT_CONNECTED
    } else {
        reason
    };
    words.to_owned()
}

/// The phone's words for one of the transport's radio and port-list lines, or `None`.
fn radio(reason: &str, host: Host) -> Option<String> {
    let words = [
        (reasons::LIST_FAILED, USB_NOT_LISTED.to_owned()),
        (reasons::RADIO_NOT_RESPONDING, radio_failed(host)),
        (reasons::NO_ADAPTER, no_bluetooth(host)),
        (reasons::RADIO_OFF, BLUETOOTH_OFF.to_owned()),
        (reasons::NOT_ALLOWED, BLUETOOTH_REFUSED.to_owned()),
        (reasons::LOCATION_REFUSED, SEARCH_NEEDS_PRECISE_LOCATION.to_owned()),
        (reasons::LOCATION_OFF, search_needs_location_on(host)),
        (reasons::DEVICE_FORGOT, forgot(host)),
        (reasons::HOST_FORGOT, phone_forgot(host)),
        (reasons::PAIRING_NOT_ACCEPTED, PAIRING_NOT_ACCEPTED.to_owned()),
    ];
    words.into_iter().find_map(|(line, words)| (reason == line).then_some(words))
}

/// Why the link is down while a USB host holds the device, and when it comes back.
fn usb_took() -> String {
    format!("{USB_TOOK_DEVICE}; Bluetooth returns {HOST_SILENCE_SECS} s after USB stops")
}

/// The phone gives the app no precise location, which places rows and which its search for the
/// device over Bluetooth needs.
const PRECISE_LOCATION_NEEDED: &str = "precise location needed";

/// The phone's location is off, which stops both too.
fn location_off(host: Host) -> String {
    format!("the {}'s location is off", host.noun())
}

/// Why the phone's location feed stopped.
#[must_use]
pub fn feed_loss(loss: FeedLoss, host: Host) -> String {
    match loss {
        FeedLoss::Denied => "location permission refused".to_owned(),
        FeedLoss::Approximate => PRECISE_LOCATION_NEEDED.to_owned(),
        FeedLoss::Disabled => location_off(host),
        FeedLoss::Unavailable => format!("the {} cannot find its location", host.noun()),
    }
}

/// What an operator calls a source beside the nodes: the receiver and its radio.
#[must_use]
pub const fn source_name(kind: SourceKind, radio: SourceRadio) -> &'static str {
    match (kind, radio) {
        (SourceKind::Fleet, _) => "nodes",
        (SourceKind::Pager, SourceRadio::Wifi) => "Pager Wi-Fi",
        (SourceKind::Pager, SourceRadio::Bluetooth) => "Pager Bluetooth",
        (SourceKind::Pager, SourceRadio::Cellular) => "Pager cell",
        (SourceKind::Phone, SourceRadio::Wifi) => "phone Wi-Fi",
        (SourceKind::Phone, SourceRadio::Bluetooth) => "phone Bluetooth",
        (SourceKind::Phone, SourceRadio::Cellular) => "phone cell",
        (SourceKind::Sim, SourceRadio::Wifi) => "simulated Wi-Fi",
        (SourceKind::Sim, SourceRadio::Bluetooth) => "simulated Bluetooth",
        (SourceKind::Sim, SourceRadio::Cellular) => "simulated cell",
    }
}

/// What the phone's settings hold back for a source over `radio`: every scan needs its location on
/// too, and airplane mode is what turns the cellular radio off.
const fn source_switched_off(radio: SourceRadio) -> &'static str {
    match radio {
        SourceRadio::Wifi => "Wi-Fi or location is off",
        SourceRadio::Bluetooth => "Bluetooth or location is off",
        SourceRadio::Cellular => "airplane mode is on or location is off",
    }
}

/// A source the platform denied.
const SOURCE_REFUSED: &str = "not allowed";

/// A source on a host with no such radio.
const SOURCE_NO_RADIO: &str = "no radio";

/// A source that records, and hears no 6 GHz.
const SOURCE_SIX_GHZ_OFF: &str = "6 GHz off";

/// A source beside the nodes: its name, then its sightings while it records, in `Ok`, or why it
/// does not, in `Warning`, or `off`, in `Hint`, when it is not turned on. `phone Wi-Fi 1,204`,
/// `phone Bluetooth not allowed`. One with its 6 GHz off says both, in `Warning`:
/// `Pager Wi-Fi 1,204, 6 GHz off`.
#[must_use]
pub fn source_line(source: &SourceRow) -> TextLine {
    let (state, tone) = match source.state {
        SourceState::Running => (thousands(source.recorded), Tone::Ok),
        SourceState::SixGhzOff => {
            (format!("{}, {SOURCE_SIX_GHZ_OFF}", thousands(source.recorded)), Tone::Warning)
        }
        SourceState::Waiting => ("waiting".to_owned(), Tone::Warning),
        SourceState::Silent => ("not answering".to_owned(), Tone::Warning),
        SourceState::RadioOff => {
            (format!("can't scan: {}", source_switched_off(source.radio)), Tone::Warning)
        }
        SourceState::Refused => (SOURCE_REFUSED.to_owned(), Tone::Warning),
        SourceState::Absent => (SOURCE_NO_RADIO.to_owned(), Tone::Warning),
        SourceState::Off => ("off".to_owned(), Tone::Hint),
    };
    TextLine::new(format!("{} {state}", source_name(source.kind, source.radio)), tone)
}

/// What a source beside the nodes recorded in a capture that has stopped, for a line that names it
/// already: `1,204 sightings`. One the capture ended with kept from scanning, or with its 6 GHz
/// off, says so, in `Warning`: `0 sightings, not allowed`.
#[must_use]
pub fn source_total(source: &SourceRow) -> TextLine {
    let plural = if source.recorded == 1 { "" } else { "s" };
    let count = format!("{} sighting{plural}", thousands(source.recorded));
    let why = match source.state {
        SourceState::RadioOff => source_switched_off(source.radio),
        SourceState::Refused => SOURCE_REFUSED,
        SourceState::Absent => SOURCE_NO_RADIO,
        SourceState::SixGhzOff => SOURCE_SIX_GHZ_OFF,
        SourceState::Running | SourceState::Waiting | SourceState::Silent | SourceState::Off => {
            return TextLine::new(count, Tone::Text);
        }
    };
    TextLine::new(format!("{count}, {why}"), Tone::Warning)
}

/// A fault, as the terminal's fault box words it, leading with what to do or what broke.
#[must_use]
pub fn fault(fault: &Fault, host: Host) -> String {
    match fault {
        Fault::BridgeIncompatible { bridge, host: app, standing } => {
            incompatible(*bridge, *app, *standing)
        }
        Fault::LinkDown(link) => format!("link down: {}", link_fault(link, host)),
        Fault::WriteFailed { rows, failure } => {
            let what = match failure {
                WriteFailure::Full => "storage full",
                WriteFailure::Other => "write failed",
            };
            let plural = if *rows == 1 { "" } else { "s" };
            format!("{what}: {} row{plural} not saved", thousands(*rows))
        }
        Fault::StoreDropped { rows } => format!("not saved {}", thousands(*rows)),
        Fault::Unswept { pool, channels } => {
            format!(
                "channels {pool}: {} not scanned, no node can tune to them",
                channel_list(channels)
            )
        }
        // `wartui_core::gps` logs the reason as it fails.
        Fault::GpsUnreadable { reason: _ } => GPS_UNREADABLE.to_owned(),
        Fault::GpsRejects { lines, from } => {
            let rejected = thousands(*lines);
            match from {
                RejectsFrom::Bridge => {
                    format!(
                        "gps: {rejected} unreadable lines and no fix from the device's receiver"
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
        Fault::BridgeDropped { frames } => format!("device dropped {}", thousands(*frames)),
        Fault::BridgeRestarted { cause } => restart(*cause).to_owned(),
        Fault::FanStopped { duty_pct } => {
            format!("fan stopped at {duty_pct}%: unplugged or stalled")
        }
        Fault::NodeRestarted { node, cause, times } => {
            let times = if *times > 1 { format!(" (×{times})") } else { String::new() };
            format!("{node} restarted: {cause}{times}")
        }
        Fault::StillDeaf { node, channels, recalibrated: true } => format!(
            "{node} still deaf on {} after recalibrating: tap {node} on the Device tab and \
             POWER-CYCLE",
            listed_channels(channels)
        ),
        Fault::StillDeaf { node, channels, recalibrated: false } => format!(
            "{node} deaf on {}: tap {node} on the Device tab and POWER-CYCLE",
            listed_channels(channels)
        ),
    }
}

/// A bridge restart's cause.
const fn restart(cause: ResetCause) -> &'static str {
    match cause {
        // Never a fault, so never asked for.
        ResetCause::PowerOn => "device powered on",
        ResetCause::Software => "device rebooted (firmware reset)",
        ResetCause::Watchdog => "device rebooted (watchdog)",
        ResetCause::Lockup => "device rebooted (CPU lockup)",
        ResetCause::Brownout => "device rebooted (brownout)",
        ResetCause::External => "device rebooted (reset over USB)",
        ResetCause::Unknown => "device rebooted (cause unknown)",
    }
}

/// A note, as the terminal's footer words it.
#[must_use]
pub fn note(note: &Note) -> String {
    match note {
        Note::LowSpace { free, reserve } => {
            format!("storage {} free: the capture stops at {}", space(*free), space(*reserve))
        }
        Note::BufferFull { wifi, bluetooth } => {
            let figures: Vec<String> = [("wifi", *wifi), ("ble", *bluetooth)]
                .into_iter()
                .filter(|(_, n)| *n > 0)
                .map(|(kind, n)| format!("{kind} {}", thousands(n)))
                .collect();
            format!("buffer full {}", figures.join("  "))
        }
        Note::UsbHoldsBridge => format!("link down: {}", usb_took()),
        Note::WaitingOnPairing { notice } | Note::WaitingOnReady { notice } => notice.clone(),
        Note::BridgeMinorApart { bridge, host, older: End::Bridge } => {
            format!("update the device: device firmware {bridge} is older than wartui {host}")
        }
        Note::BridgeMinorApart { bridge, host, older: End::Host } => {
            format!("update the app: device firmware {bridge} is newer than wartui {host}")
        }
        Note::DeafRecalibrated { node, channels } => {
            format!("{node} was deaf on {}; recalibrated", listed_channels(channels))
        }
    }
}

/// A bridge that shares only the frozen core with this build, and the fix, first.
#[must_use]
pub fn incompatible(bridge: Version, host: Version, standing: Standing) -> String {
    match standing {
        Standing::Apart { older: End::Bridge } => format!(
            "update the device: firmware {bridge} is older than wartui {host}, which only \
             updates or resets it"
        ),
        Standing::Apart { older: End::Host } => format!(
            "update the app: device firmware {bridge} is newer than wartui {host}, which only \
             updates or resets it"
        ),
        // The last two are never incompatible, and read as a build this one cannot read.
        Standing::OtherBuild | Standing::Same | Standing::Fewer { .. } => format!(
            "update the device to this app's firmware: device firmware {bridge} and wartui \
             {host} are different builds"
        ),
    }
}

/// Why the wait for the bridge's `Ready` ended without it: a drop by its cause
/// ([`disconnect_cause`]).
#[must_use]
pub fn not_ready(why: &NotReady, host: Host) -> String {
    match why {
        NotReady::Down { reason, cause } | NotReady::Retried { reason, cause } => {
            disconnect_cause(*cause, reason, host)
        }
        NotReady::Closed => "the link closed".to_owned(),
        NotReady::SilentAfterPairing => NO_ANSWER.to_owned(),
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
pub(crate) fn bridge_receiver(view: &View) -> Option<(FixShown, Option<u8>)> {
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

/// Feet in a meter.
const FEET_PER_METER: f64 = 3.280_84;

/// Kilometers in a mile.
const KM_PER_MILE: f64 = 1.609_344;

/// A length of `meters` in `units`, rounded: `4 m`, `13 ft`.
fn length(meters: f64, units: Units) -> String {
    match units.distance {
        Distance::Meters => format!("{meters:.0} m"),
        Distance::Feet => format!("{:.0} ft", meters * FEET_PER_METER),
    }
}

/// A speed of `kmh` in `units`, rounded: `42 km/h`, `26 mph`.
fn speed(kmh: f64, units: Units) -> String {
    match units.distance {
        Distance::Meters => format!("{kmh:.0} km/h"),
        Distance::Feet => format!("{:.0} mph", kmh / KM_PER_MILE),
    }
}

/// Where the rows are placed: `pos (phone) ±4 m`, `pos (device), 9 sats`, or `pos none` and why the
/// phone's feed stopped. A bridge with no receiver is never mentioned.
#[must_use]
pub fn position(view: &View, units: Units, host: Host) -> String {
    placed(view, units, true, host)
}

/// [`position`] as the capture's notification words it. The notification is the phone's own, so
/// the phone's fix does not name the phone: `pos ±4 m`, or `pos fix` with no accuracy.
#[must_use]
pub fn notice_position(view: &View, units: Units, host: Host) -> String {
    placed(view, units, false, host)
}

/// Where the rows are placed, the phone's fix named as the phone's when `names_phone`.
fn placed(view: &View, units: Units, names_phone: bool, host: Host) -> String {
    let at = &view.position;
    if at.located {
        match at.source {
            PositionSource::Platform => {
                let accuracy = at.accuracy_m.map(|meters| format!("±{}", length(meters, units)));
                return match (accuracy, names_phone) {
                    (Some(accuracy), true) => format!("pos ({}) {accuracy}", host.noun()),
                    (Some(accuracy), false) => format!("pos {accuracy}"),
                    (None, true) => format!("pos ({})", host.noun()),
                    (None, false) => "pos fix".to_owned(),
                };
            }
            PositionSource::Gps => {
                return match bridge_receiver(view) {
                    Some((_, Some(n))) => format!("pos (device), {n} sats"),
                    Some((_, None)) => "pos (device)".to_owned(),
                    None => "pos gps".to_owned(),
                };
            }
            PositionSource::Static => return "pos fixed".to_owned(),
            PositionSource::None => {}
        }
    }
    match view.platform.and_then(|platform| platform.loss) {
        Some(loss) => format!("pos none: {}", feed_loss(loss, host)),
        None => "pos none".to_owned(),
    }
}

/// What the wait for a fix is waiting on: the bridge's receiver while it talks, else the phone's
/// feed, else nothing at all.
#[must_use]
pub fn fix_wait(view: &View, host: Host) -> String {
    if let Some((shown, _)) = bridge_receiver(view) {
        return format!("device gps: {}", fix(shown));
    }
    match view.platform {
        Some(platform) => match platform.loss {
            Some(loss) => format!("{}: {}", host.noun(), feed_loss(loss, host)),
            None => format!("waiting for the {}'s location", host.noun()),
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

/// The header's link line: `BT 96:C4 up`, `SIM up`, `no device`, or `link down: {why}`. On iOS it
/// is `96:C4 up`, since Bluetooth is the one link to a device there. Until a view arrives it is
/// `waiting`, the wait's last notice, else [`CONNECTING`]. It names no failure then: the Device
/// tab's problem does. With the link down it says what [`in_header`] picks, which the tabs' lists
/// leave out.
///
/// A view has a device that answered, so one out of reach is a connection that dropped. It says so
/// through every reconnect that fails for that alone, where [`UNREACHED`] would read as news.
#[must_use]
pub fn link_line(
    over: Option<LinkOver>,
    view: Option<&View>,
    waiting: Option<&TextLine>,
    host: Host,
) -> TextLine {
    let Some(over) = over else { return TextLine::new(NO_BRIDGE, Tone::Hint) };
    let Some(view) = view else {
        return waiting.cloned().unwrap_or_else(|| TextLine::new(CONNECTING, Tone::Hint));
    };
    if view.link.up {
        let tail = view.bridge.as_ref().map(|bridge| format!(" {}", bridge.mac_tail));
        let tail = tail.as_deref().unwrap_or_default();
        let line = match over {
            LinkOver::Bluetooth if host.platform == HostPlatform::Ios => {
                let tail = view.bridge.as_ref().map_or("device", |bridge| &bridge.mac_tail);
                format!("{tail} up")
            }
            LinkOver::Bluetooth => format!("BT{tail} up"),
            LinkOver::Usb => format!("USB{tail} up"),
            LinkOver::Simulated => "SIM up".to_owned(),
        };
        return TextLine::new(line, Tone::Ok);
    }
    match in_header(view) {
        Some(InHeader::Fault(Fault::LinkDown(why))) if link_fault(why, host) == UNREACHED => {
            TextLine::new(format!("link down: {}", reasons::BLUETOOTH_DROPPED), Tone::Fault)
        }
        Some(InHeader::Fault(down)) => TextLine::new(fault(down, host), Tone::Fault),
        Some(InHeader::Note(held)) => TextLine::new(note(held), Tone::Warning),
        None => TextLine::new(LINK_DOWN, Tone::Fault),
    }
}

/// The view's own line that the header's link line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InHeader<'a> {
    Fault(&'a Fault),
    Note(&'a Note),
}

/// Which of the view's faults and notes the header says: why the link is down, or that USB holds
/// the device. `None` with the link up, and when the header says no more than [`LINK_DOWN`]. The
/// header is on every tab, so [`faults`] and [`notes`] leave this one out.
fn in_header(view: &View) -> Option<InHeader<'_>> {
    if view.link.up {
        return None;
    }
    let down = view.faults.iter().find(|fault| matches!(fault, Fault::LinkDown(_)));
    let held = || view.notes.iter().find(|note| matches!(note, Note::UsbHoldsBridge));
    down.map(InHeader::Fault).or_else(|| held().map(InHeader::Note))
}

/// The faults a tab lists, in the view's order: every one but the header's ([`in_header`]).
pub(crate) fn faults(view: &View, host: Host) -> Vec<TextLine> {
    let said = in_header(view);
    let listed = view.faults.iter().filter(|fault| said != Some(InHeader::Fault(fault)));
    listed.map(|one| TextLine::new(fault(one, host), Tone::Fault)).collect()
}

/// The notes a tab lists, in the view's order: every one but the header's ([`in_header`]).
pub(crate) fn notes(view: &View) -> Vec<TextLine> {
    let said = in_header(view);
    let listed = view.notes.iter().filter(|note| said != Some(InHeader::Note(note)));
    listed.map(|one| TextLine::new(note(one), Tone::Hint)).collect()
}

/// `bytes` of storage as `812 MB`, rounded down, so a figure just under the reserve never reads as
/// the reserve.
fn space(bytes: u64) -> String {
    format!("{} MB", whole_mib(bytes))
}

/// Why a capture ended itself.
#[must_use]
pub fn capture_stopped(reason: StopReason) -> String {
    match reason {
        StopReason::LowSpace { free } => {
            format!("stopped: storage nearly full, {} free", space(free))
        }
        StopReason::DiskFull => "stopped: storage full".to_owned(),
    }
}

/// The notice for a capture refused with `free` bytes of storage left.
#[must_use]
pub fn no_space(free: u64) -> String {
    format!("not enough space: {} free, a capture needs {} to start", space(free), space(RESERVE))
}

/// The notice for a capture with no device refused because it has nothing to hear `missing` with.
#[must_use]
pub const fn no_source(missing: MissingSource) -> &'static str {
    match missing {
        MissingSource::WifiOrCell => "no device, and no Wi-Fi or cell source to scan with",
        MissingSource::Bluetooth => "no device, and no Bluetooth source to scan with",
    }
}

/// Why a Start with no device is locked: what to turn on for `missing`, each switch as the Settings
/// tab labels it, of the Wi-Fi and cellular radios the phone has.
#[must_use]
pub fn turn_on_source(missing: MissingSource, has_wifi: bool, has_cell: bool) -> String {
    let named = |radio| source_name(SourceKind::Phone, radio);
    let (wifi, cell) = (named(SourceRadio::Wifi), named(SourceRadio::Cellular));
    let switches = match (missing, has_wifi, has_cell) {
        (MissingSource::Bluetooth, _, _) => named(SourceRadio::Bluetooth).to_owned(),
        (MissingSource::WifiOrCell, true, true) => format!("{wifi} or {cell}"),
        (MissingSource::WifiOrCell, true, false) => wifi.to_owned(),
        (MissingSource::WifiOrCell, false, true) => cell.to_owned(),
        (MissingSource::WifiOrCell, false, false) => return CONNECT_FIRST.to_owned(),
    };
    format!("turn on {switches} in Settings, or connect a device")
}

/// The notice for a Connect whose bridge name names no bridge.
#[must_use]
pub fn not_a_bridge(given: &str) -> String {
    format!("{given} is not a device's address")
}

/// A notice the flow raises, naming `file`, the capture's, where it says one was saved.
pub(crate) fn said(said: Said, file: Option<&str>) -> TextLine {
    let saved = |lead: &str| match file {
        Some(file) => format!("{lead}; {file} saved"),
        None => lead.to_owned(),
    };
    match said {
        Said::NeedsBridge => TextLine::new(CONNECT_FIRST, Tone::Warning),
        Said::StillConnecting => TextLine::new(NOT_ANSWERED, Tone::Warning),
        Said::BridgeConnected => {
            TextLine::new("a device is connected: disconnect it first", Tone::Warning)
        }
        Said::StopScanFirst => TextLine::new(STOP_SCAN_FIRST, Tone::Warning),
        Said::ScanRunning => TextLine::new(SCAN_RUNNING, Tone::Warning),
        Said::ScanStopping => TextLine::new(SCAN_STOPPING, Tone::Warning),
        Said::CaptureSaved => TextLine::new(saved("disconnected"), Tone::Ok),
        Said::LinkClosed => TextLine::new("the link closed", Tone::Warning),
        Said::LinkClosedCaptureSaved => TextLine::new(saved("the link closed"), Tone::Warning),
        Said::StopFailed => TextLine::new("the capture may not have saved completely", Tone::Fault),
        Said::CaptureNotStarted => TextLine::new(
            "the capture did not start: connect to the device and try again",
            Tone::Fault,
        ),
        Said::Updating => TextLine::new(update::STOP_IT_FIRST, Tone::Warning),
        Said::UpdateFailed => TextLine::new(update::STOPPED_UNEXPECTEDLY, Tone::Fault),
    }
}

// The Device tab.

/// The header's link line with the link down and no reason to give, the card's once the transport
/// has ended, and why `OpenPairing` and a node's power-cycle are locked with the link down.
pub const LINK_DOWN: &str = "link down";

/// The card's link line while the link is down and the transport tries for it by itself. The
/// header says why it is down.
pub const RECONNECTING: &str = "reconnecting";

/// Why a node's power-cycle is locked on a device with no carrier.
pub const NO_CARRIER: &str = "no node slots";

/// Why `OpenPairing` is locked while the device holds no bond: its pairing window is open
/// already, until a phone or computer pairs.
pub const OPEN_UNTIL_BONDED: &str = "open until a phone or computer pairs";

/// FORGET ALL PAIRINGS' confirm: the question.
pub const FORGET_CONFIRM: &str = "forget every pairing?";

/// What follows FORGET ALL PAIRINGS over `over`, for its confirm under [`FORGET_CONFIRM`]. Over
/// Bluetooth the device drops this phone's link, and the phone must forget the device before it
/// can pair again. On iOS TRY AGAIN has the app do that, on any iPhone or iPad.
#[must_use]
pub fn forget_follows(over: LinkOver, host: Host) -> Vec<String> {
    match over {
        LinkOver::Bluetooth if host.platform == HostPlatform::Ios => vec![
            format!(
                "the device will disconnect this {}. to reconnect, tap TRY AGAIN and pick the \
                 device again.",
                host.noun()
            ),
            "you must also pair every other phone and computer again. on all but an iPhone or \
             iPad, first forget the device in Bluetooth settings."
                .to_owned(),
        ],
        LinkOver::Bluetooth => vec![
            format!(
                "this {}'s link will end. to reconnect, forget the device in Bluetooth settings, \
                 then connect and accept the pairing request.",
                host.noun()
            ),
            "every other phone and computer must do the same.".to_owned(),
        ],
        LinkOver::Usb | LinkOver::Simulated if host.platform == HostPlatform::Ios => vec![format!(
            "you must pair every phone and computer with this device again, this {} included. on \
             all but an iPhone or iPad, first forget the device in Bluetooth settings.",
            host.noun()
        )],
        LinkOver::Usb | LinkOver::Simulated => vec![
            "every phone and computer paired with this device, this one included, must forget it \
             in its Bluetooth settings and pair again."
                .to_owned(),
        ],
    }
}

/// Why [`FORGOT`] is the fix once the device dropped this phone after FORGET ALL PAIRINGS.
pub const FORGOT_ALL_DETAIL: &str =
    "the device forgot every pairing, and takes a new one until a phone or computer pairs";

/// What the device dropping this phone after FORGET ALL PAIRINGS asks of the operator. The window
/// the clear left open stays open until something pairs, so on iOS TRY AGAIN alone pairs again.
#[must_use]
pub const fn forgot_all_detail(host: Host) -> &'static str {
    match host.platform {
        HostPlatform::Android => FORGOT_ALL_DETAIL,
        HostPlatform::Ios => "the device forgot every pairing: tap TRY AGAIN to pair again",
    }
}

/// The notice when a second status after FORGET ALL PAIRINGS, over USB or the simulator, still
/// reads a pairing.
pub const NOT_FORGOTTEN: &str = "the device still has a pairing: try again";

/// The notice once the device reports every pairing forgotten, over USB or the simulator.
pub const FORGOTTEN_ALL: &str = "the device forgot every pairing: each phone and computer must \
                                 forget the device in its Bluetooth settings and pair again";

/// [`FORGOTTEN_ALL`] for `host`: an iPhone or iPad pairs again with nothing to forget first.
#[must_use]
pub const fn forgotten_all(host: Host) -> &'static str {
    match host.platform {
        HostPlatform::Android => FORGOTTEN_ALL,
        HostPlatform::Ios => {
            "the device forgot every pairing: pair each phone and computer again, and on all but \
             an iPhone or iPad first forget the device in Bluetooth settings"
        }
    }
}

/// The notice for a `PowerCycle` of a slot that holds no node.
pub const NO_NODE_IN_SLOT: &str = "no node in that slot";

/// What `Disconnect` ends while a capture runs.
pub const DISCONNECT_CONFIRM: &str = "stop the capture and disconnect?";

/// The nodes line with no node heard.
pub const NO_NODES: &str = "no nodes";

/// A problem's line: Bluetooth is off.
pub const BLUETOOTH_OFF: &str = "Bluetooth is off";

/// A problem's line: the phone's own Bluetooth failed the search for the device.
#[must_use]
pub fn radio_failed(host: Host) -> String {
    format!("Bluetooth is not responding on this {}", host.noun())
}

/// What [`radio_failed`] asks of the operator.
pub const RADIO_FAILED_DETAIL: &str = "turn Bluetooth off and on, then TRY AGAIN";

/// A problem's line: the app may not use Bluetooth.
pub const BLUETOOTH_REFUSED: &str = "wartui needs Bluetooth permission to reach the device";

/// A problem's line: the phone searches for the device only for an app allowed precise location.
pub const SEARCH_NEEDS_PRECISE_LOCATION: &str =
    "wartui needs precise location to find the device over Bluetooth";

/// A problem's line: the phone searches for the device only with its location on.
#[must_use]
pub fn search_needs_location_on(host: Host) -> String {
    format!("location is off, so this {} cannot find the device over Bluetooth", host.noun())
}

/// A problem's line: the phone has no Bluetooth to use.
#[must_use]
pub fn no_bluetooth(host: Host) -> String {
    format!("this {} has no Bluetooth", host.noun())
}

/// A problem's line: the operator's own search heard no device.
pub const NONE_ADVERTISING: &str = "no wartui device is advertising";

/// What [`NONE_ADVERTISING`] asks of the operator, and what else it may mean.
pub const NONE_ADVERTISING_DETAIL: [&str; 2] =
    ["power it and come closer", "another phone or computer may already be connected to it"];

/// A problem's line: the phone's own pairing request waits on the operator.
#[must_use]
pub fn accept_pairing(host: Host) -> String {
    format!("accept the pairing request on this {}", host.noun())
}

/// Where [`accept_pairing`]'s request may be: Android can post it as a notification, which is
/// easy to miss, rather than a dialog. Shown on Android alone: iOS asks in an alert on screen.
pub const PAIRING_MAY_NOTIFY: &str = "Android may show it as a notification: pull down to find it";

/// A problem's line: the device looked for over Bluetooth has given no sign of itself, whether a
/// connect is under way, a connect failed or a scan did not hear it.
pub const UNREACHED: &str = "the device is not answering";

/// What [`UNREACHED`] asks of the operator, the likeliest cause first.
pub const UNREACHED_DETAIL: [&str; 2] = [
    "check it is powered and in range",
    "if another phone or computer is using it, disconnect it there",
];

/// A problem's line: the link is up and the device has not announced itself.
pub const NOT_ANSWERING: &str = "connected, but the device has not answered";

/// What [`NOT_ANSWERING`] asks of the operator: a USB host may hold the device, which answers over
/// Bluetooth once USB has been silent this long.
#[must_use]
pub fn usb_may_hold() -> String {
    format!("if it is in use over USB, disconnect USB and wait {HOST_SILENCE_SECS} s")
}

/// A problem's line: the device refused a phone it holds no bond for.
#[must_use]
pub fn refused(host: Host) -> String {
    format!("the device refused this {}", host.noun())
}

/// A problem's line when the link dropped as the phone paired, which a refusal and a loss of range
/// both do.
#[must_use]
pub fn may_have_refused(host: Host) -> String {
    format!("the device may have refused this {}", host.noun())
}

/// What [`refused`] and [`may_have_refused`] ask of Android's operator: a pairing window, and a
/// stale bond forgotten first. iOS's is [`pick_again_detail`].
#[must_use]
pub fn refused_detail(host: Host) -> [String; 2] {
    let minutes = PAIR_WINDOW_SECS / 60;
    [
        format!(
            "power-cycle the device and connect within {minutes} minutes, or open its pairing \
             window from a phone or computer on its DATA port"
        ),
        format!(
            "if this {} was paired before, forget the device in Bluetooth settings first",
            host.noun()
        ),
    ]
}

/// The link line on iOS while a held link is down because the device holds no pairing with this
/// phone. It carries the fix, since a capture under way is not stopped for it: Disconnect leads to
/// the no-device screen, whose TRY AGAIN and FIND DEVICES pair.
pub const PAIRING_LOST: &str = "pairing lost; disconnect, then connect to pair again";

/// A problem's line when the device dropped the bond this phone holds, and Android's link line too
/// (iOS's is [`PAIRING_LOST`]). Android's gives the fix first, [`FORGOT`]. iOS's says what
/// happened, since the fix is TRY AGAIN.
#[must_use]
pub fn forgot(host: Host) -> String {
    match host.platform {
        HostPlatform::Android => FORGOT.to_owned(),
        HostPlatform::Ios => forgot_detail(host),
    }
}

/// The fix on a phone whose operator forgets a device in the OS's settings ([`forgot`]).
pub const FORGOT: &str = "forget the device in Bluetooth settings, then pair again";

/// Why [`FORGOT`] is the fix.
#[must_use]
pub fn forgot_detail(host: Host) -> String {
    format!("the device forgot this {}", host.noun())
}

/// What [`forgot`] adds: on Android why, and on iOS the fix.
#[must_use]
pub fn stale_detail(host: Host) -> String {
    match host.platform {
        HostPlatform::Android => forgot_detail(host),
        HostPlatform::Ios => pick_again_detail(),
    }
}

/// How to pair again on iOS, where TRY AGAIN shows the picker, which lists only a device whose
/// pairing window is open.
#[must_use]
pub fn pick_again_detail() -> String {
    let minutes = PAIR_WINDOW_SECS / 60;
    format!("power-cycle the device, then tap TRY AGAIN within {minutes} minutes to pair again")
}

/// What to do about a device the platform's picker does not list, beside FIND DEVICES: it lists
/// only a device whose pairing window is open.
pub const NOT_LISTED: &str = "if your device isn't listed, power-cycle it";

/// A problem's line, and the link line's, when this phone holds no pairing with the device, as
/// after the operator forgot it in Bluetooth settings. The app ends the link rather than show a
/// pairing request nobody asked for.
#[must_use]
pub fn phone_forgot(host: Host) -> String {
    format!("this {} forgot the device", host.noun())
}

/// How to pair again after [`phone_forgot`]. The problem's TRY AGAIN button pairs, but the device
/// takes a new pairing only inside its pairing window, though it still holds this phone's old one.
#[must_use]
pub fn phone_forgot_detail(host: Host) -> String {
    if host.platform == HostPlatform::Ios {
        return pick_again_detail();
    }
    let minutes = PAIR_WINDOW_SECS / 60;
    format!(
        "power-cycle the device, then tap TRY AGAIN within {minutes} minutes and accept the \
         pairing request, or open its pairing window first from a phone or computer on its DATA \
         port"
    )
}

/// A problem's line, and the link line's: the operator declined the phone's pairing request, or
/// nobody answered it. TRY AGAIN raises it again.
pub const PAIRING_NOT_ACCEPTED: &str = "the pairing request was not accepted";

/// A problem's line: the transport ended.
pub const LINK_CLOSED: &str = "the link closed";

/// A problem's line for a device that shares only the frozen core with the app: both versions.
#[must_use]
pub fn both_versions(bridge: Version, host: Version) -> String {
    format!("the device runs firmware {bridge}, and this app {host}")
}

/// The fix for a device older than the app.
pub const UPDATE_DEVICE: &str = "tap UPDATE to bring the device to this app's firmware";

/// The fix for an app older than the device.
pub const UPDATE_APP: &str = "update the app";

/// The fix for a device on another build of the app's version.
pub const FLASH_THIS_BUILD: &str = "tap UPDATE to put this app's firmware on the device";

/// What a connect is doing: `connecting to 96:C4`, or `connecting to a device` with none named.
#[must_use]
pub fn connecting_to(key: Option<&str>) -> String {
    key.map_or_else(|| "connecting to a device".to_owned(), |key| format!("connecting to {key}"))
}

/// What a connect over USB is doing. The device's address is not known until it answers.
pub const CONNECTING_USB: &str = "connecting over USB";

/// A device heard nearby, by its two advertised octets: `wartui 96:C4`.
#[must_use]
pub fn nearby_name(key: &str) -> String {
    format!("wartui {key}")
}

/// The device card's name: `device 96:C4`.
#[must_use]
pub fn device_name(tail: &str) -> String {
    format!("device {tail}")
}

/// The device card's link with the link up: `bluetooth, MTU 182`, `usb` or `simulated`. On iOS it
/// is `MTU 182`, since Bluetooth is the one link to a device there.
#[must_use]
pub fn device_link(over: LinkOver, link: HostShown, host: Host) -> String {
    match over {
        LinkOver::Bluetooth if host.platform == HostPlatform::Ios => match link {
            HostShown::Bluetooth { mtu: Some(mtu) } => format!("MTU {mtu}"),
            HostShown::Bluetooth { mtu: None } | HostShown::Usb { .. } => "connected".to_owned(),
            HostShown::None => "no device".to_owned(),
        },
        LinkOver::Bluetooth => match link {
            HostShown::Bluetooth { mtu: Some(mtu) } => format!("bluetooth, MTU {mtu}"),
            HostShown::Bluetooth { mtu: None } | HostShown::Usb { .. } => "bluetooth".to_owned(),
            HostShown::None => "no device".to_owned(),
        },
        LinkOver::Usb => "usb".to_owned(),
        LinkOver::Simulated => "simulated".to_owned(),
    }
}

/// The device's firmware: `firmware 0.7.0`.
#[must_use]
pub fn device_firmware(firmware: &str) -> String {
    format!("firmware {firmware}")
}

/// How long the device has run: `up 45 s`, `up 14 min`, `up 2 h 14 min`, `up 3 d 2 h`.
#[must_use]
pub fn uptime(ms: u32) -> String {
    let secs = ms / 1000;
    let (days, hours, minutes) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    if days > 0 {
        format!("up {days} d {hours} h")
    } else if hours > 0 {
        format!("up {hours} h {minutes} min")
    } else if minutes > 0 {
        format!("up {minutes} min")
    } else {
        format!("up {secs} s")
    }
}

/// The uptime line before the device's first `Status`, or with the link down.
pub const UPTIME_UNKNOWN: &str = "uptime unknown";

/// The bonds the device holds, of the most it keeps: `2 of 4 pairings used`.
#[must_use]
pub fn bonds(held: u8) -> String {
    format!("{held} of {MAX_BONDS} pairings used")
}

/// The bonds line before the device's first `Status`, or with the link down.
pub const BONDS_UNKNOWN: &str = "pairings unknown";

/// A die temperature: `47 °C`, `117 °F`.
#[must_use]
pub fn temperature(c: i16, units: Units) -> String {
    match units.temperature {
        Temperature::Celsius => format!("{c} °C"),
        Temperature::Fahrenheit => format!("{:.0} °F", f64::from(c) * 9.0 / 5.0 + 32.0),
    }
}

/// The lid fan: `fan 60%, 3,200 rpm`, or `fan 60%` before a tach reading.
#[must_use]
pub fn fan(fan: FanShown) -> String {
    match fan.rpm {
        Some(rpm) => format!("fan {}%, {} rpm", fan.duty_pct, thousands(u64::from(rpm))),
        None => format!("fan {}%", fan.duty_pct),
    }
}

/// The SD card: `SD 29.7 GB, 29.6 GB free`, `SD: no card`. `None` with the link down, before the
/// first `Status`, and with no slot.
#[must_use]
pub fn sd(sd: &SdShown) -> Option<String> {
    let (state, card_mb, free_mb) = match *sd {
        SdShown::NoBridge | SdShown::Waiting | SdShown::NoSlot => return None,
        SdShown::Card { state, card_mb, free_mb, .. } => (state, card_mb, free_mb),
    };
    Some(match state {
        SdState::NoCard => "SD: no card".to_owned(),
        SdState::NoFat32 => format!("SD {}, not FAT32", size(card_mb)),
        SdState::Ready => match free_mb {
            Some(free) => format!("SD {}, {} free", size(card_mb), size(free)),
            None => format!("SD {}", size(card_mb)),
        },
        SdState::Formatting => "SD formatting".to_owned(),
        SdState::Failed => "SD failed".to_owned(),
    })
}

/// A size in MiB, as `29.7 GB` from 1 GiB up, else `512 MB`.
pub(crate) fn size(mb: u32) -> String {
    if mb >= 1024 { format!("{:.1} GB", f64::from(mb) / 1024.0) } else { format!("{mb} MB") }
}

/// How a phone colors a node of `severity`.
#[must_use]
pub const fn severity_tone(severity: Severity) -> Tone {
    match severity {
        Severity::Ok => Tone::Ok,
        Severity::Notice => Tone::Hint,
        Severity::Warning => Tone::Warning,
        Severity::Fault => Tone::Fault,
    }
}

/// A node's firmware: `v0.1.0`, or `v0.1.0 -> v0.2.0` when it needs an update.
#[must_use]
pub fn node_firmware(firmware: &FirmwareShown) -> String {
    match &firmware.update_to {
        Some(to) => format!("v{} -> v{to}", firmware.version),
        None => format!("v{}", firmware.version),
    }
}

/// A node's share: its channels, `bluetooth`, `idle` or `unassigned`, with `pending` while the
/// node has not taken it.
#[must_use]
pub fn share(share: &ShareShown) -> String {
    let pending =
        |text: String, pending: bool| if pending { format!("{text} pending") } else { text };
    match share {
        ShareShown::Channels { channels, pending: waits } => {
            pending(channel_list(channels), *waits)
        }
        ShareShown::Bluetooth { pending: waits } => pending("bluetooth".to_owned(), *waits),
        ShareShown::Idle => "idle".to_owned(),
        ShareShown::Unassigned => "unassigned".to_owned(),
    }
}

/// Why a node's power-cycle is locked, or `None` when it is not.
#[must_use]
pub const fn power_cycle_lock(power: PowerCycle) -> Option<&'static str> {
    match power {
        PowerCycle::Allowed => None,
        PowerCycle::NotConnected => Some(LINK_DOWN),
        PowerCycle::NoCarrier => Some(NO_CARRIER),
    }
}

/// The device's answer to a power-cycle.
#[must_use]
pub fn power_answered(answer: &PowerAnswered) -> TextLine {
    let node = &answer.slot.label;
    match answer.outcome {
        PowerOutcome::Done => TextLine::new(format!("{node} power-cycled"), Tone::Ok),
        PowerOutcome::NoCarrier => {
            TextLine::new(format!("{node} not power-cycled: {NO_CARRIER}"), Tone::Warning)
        }
        PowerOutcome::NotDriven => TextLine::new(
            format!("{node} not power-cycled: the device has no such slot"),
            Tone::Warning,
        ),
        PowerOutcome::Failed => TextLine::new(
            format!("{node} not power-cycled: the device did not answer"),
            Tone::Fault,
        ),
    }
}

/// What the nodes line counts a node of `status` as: `ok` for an alive one, and `rebooted` and
/// `deaf` whatever the count or the channels.
const fn counted_as(status: NodeStatus) -> &'static str {
    match status {
        NodeStatus::Alive => "ok",
        NodeStatus::Deaf { .. } => "deaf",
        NodeStatus::Rebooted { .. } => "rebooted",
        NodeStatus::Starting => "starting",
        NodeStatus::Stale => "stale",
        NodeStatus::OffBus => "not found",
        NodeStatus::RadioOff => "radio off",
        NodeStatus::NoHeartbeat => "no heartbeat",
        NodeStatus::NeedsUpdate => "needs update",
        NodeStatus::HostBehind => "newer firmware",
    }
}

/// The order the nodes line counts in.
const COUNTED: [&str; 10] = [
    "ok",
    "deaf",
    "rebooted",
    "starting",
    "stale",
    "not found",
    "radio off",
    "no heartbeat",
    "needs update",
    "newer firmware",
];

/// The nodes by status: `12 ok, 1 stale`, or [`NO_NODES`].
#[must_use]
pub fn status_counts(statuses: &[NodeStatus]) -> String {
    if statuses.is_empty() {
        return NO_NODES.to_owned();
    }
    let counted: Vec<String> = COUNTED
        .iter()
        .filter_map(|&kind| {
            let n = statuses.iter().filter(|&&status| counted_as(status) == kind).count();
            (n > 0).then(|| format!("{n} {kind}"))
        })
        .collect();
    counted.join(", ")
}

/// A constellation's name: `GPS`, `Galileo`.
#[must_use]
pub const fn constellation(system: Constellation) -> &'static str {
    match system {
        Constellation::Gps => "GPS",
        Constellation::Glonass => "GLONASS",
        Constellation::Galileo => "Galileo",
        Constellation::BeiDou => "BeiDou",
        Constellation::Qzss => "QZSS",
        Constellation::NavIc => "NavIC",
    }
}

/// The receiver's solution, one line each: satellites used, the UTC time, the altitude and the
/// speed, in `units`, skipping what it has not said.
#[must_use]
pub fn solution(sky: &SkyView, units: Units) -> Vec<String> {
    let mut lines = Vec::new();
    match sky.used {
        Some(1) => lines.push("1 satellite used".to_owned()),
        Some(n) => lines.push(format!("{n} satellites used")),
        None => {}
    }
    if let Some(secs) = sky.time_secs {
        lines.push(format!("{:02}:{:02}:{:02} UTC", secs / 3600, secs / 60 % 60, secs % 60));
    }
    if let Some(alt) = sky.alt_m {
        lines.push(format!("altitude {}", length(alt, units)));
    }
    if let Some(speed) = sky.speed_kmh {
        lines.push(format!("speed {}", self::speed(speed, units)));
    }
    lines
}

/// The first word an everyday screen never says found in `text`: the board's parts, the states
/// named for them, the chip `C5` as a word of its own, and a stack's own words
/// (`reasons::stack_words_in`). A `:` joins a word, so an address's octet is never read as the
/// chip.
#[cfg(test)]
pub(crate) fn jargon_in(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    let words = ["bridge", "ch343", "carrier", "host behind", "off bus", "store dropped"];
    if let Some(word) = words.into_iter().find(|word| lower.contains(word)) {
        return Some(word);
    }
    let joined = |c: char| c.is_alphanumeric() || c == ':' || c == '_';
    if text.split(|c: char| !joined(c)).any(|word| word == "C5") {
        return Some("C5");
    }
    reasons::stack_words_in(text)
}

/// Whether `text` says "phone" of the thing the app runs on: anywhere but in the phrases that name
/// other people's hardware.
#[cfg(test)]
pub(crate) fn names_own_phone(text: &str) -> bool {
    let others = ["phone or computer", "phone and computer", "any phone in range"];
    others.iter().fold(text.to_owned(), |text, phrase| text.replace(phrase, "")).contains("phone")
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;

    use wartui_app::view::SlotShown;
    use wartui_proto::plan::{ChannelPool, ChannelSet};

    use super::*;

    /// A version a minor or major apart from this build's.
    const APART: Version = Version::new(0, 1, 0);

    /// A link fault of `kind`, the transport's own account beside it.
    fn link(kind: LinkFaultKind) -> LinkFault {
        LinkFault { kind, detail: "the transport's account".to_owned() }
    }

    /// One fault of every kind.
    fn every_fault() -> Vec<Fault> {
        let version = APART;
        vec![
            Fault::BridgeIncompatible {
                bridge: version,
                host: BRIDGE_VERSION,
                standing: Standing::Apart { older: End::Bridge },
            },
            Fault::LinkDown(link(LinkFaultKind::Other)),
            Fault::WriteFailed { rows: 1_204, failure: WriteFailure::Full },
            Fault::WriteFailed { rows: 1_204, failure: WriteFailure::Other },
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
            Fault::StillDeaf { node: "N10".to_owned(), channels: vec![48, 64], recalibrated: true },
            Fault::StillDeaf { node: "N10".to_owned(), channels: vec![48], recalibrated: false },
        ]
    }

    /// One note of every kind.
    fn every_note() -> Vec<Note> {
        vec![
            Note::LowSpace { free: 812 << 20, reserve: RESERVE },
            Note::BufferFull { wifi: 10, bluetooth: 0 },
            Note::UsbHoldsBridge,
            Note::WaitingOnPairing { notice: "pairing".to_owned() },
            Note::WaitingOnReady { notice: "waiting".to_owned() },
            Note::BridgeMinorApart { bridge: APART, host: BRIDGE_VERSION, older: End::Host },
            Note::DeafRecalibrated { node: "N10".to_owned(), channels: vec![48] },
        ]
    }

    /// Channels 48 and 64, as a node deaf on them reports them.
    const DEAF_ON: ChannelSet = {
        let mut set = ChannelSet::empty();
        if let Some(idx) = index_of(48) {
            set.insert(idx);
        }
        if let Some(idx) = index_of(64) {
            set.insert(idx);
        }
        set
    };

    /// Every node status.
    const EVERY_STATUS: [NodeStatus; 10] = [
        NodeStatus::NeedsUpdate,
        NodeStatus::HostBehind,
        NodeStatus::Starting,
        NodeStatus::NoHeartbeat,
        NodeStatus::OffBus,
        NodeStatus::RadioOff,
        NodeStatus::Stale,
        NodeStatus::Deaf { channels: DEAF_ON },
        NodeStatus::Rebooted { times: 2 },
        NodeStatus::Alive,
    ];

    /// Every state a source reports.
    const EVERY_SOURCE_STATE: [SourceState; 8] = [
        SourceState::Off,
        SourceState::Running,
        SourceState::SixGhzOff,
        SourceState::Waiting,
        SourceState::RadioOff,
        SourceState::Refused,
        SourceState::Absent,
        SourceState::Silent,
    ];

    /// A source of `kind` hearing with `radio`, in `state`, 1,204 sightings recorded.
    fn source(kind: SourceKind, radio: SourceRadio, state: SourceState) -> SourceRow {
        SourceRow {
            id: wartui_core::record::SourceId(2),
            kind,
            radio,
            state,
            recorded: 1_204,
            lost: 0,
            has_bluetooth: false,
        }
    }

    #[test]
    fn wording_names_source_and_tones_its_state_when_any_source_is_worded() {
        let line = |radio, state| source_line(&source(SourceKind::Phone, radio, state));
        assert_eq!(
            line(SourceRadio::Wifi, SourceState::Running),
            TextLine::new("phone Wi-Fi 1,204", Tone::Ok)
        );
        assert_eq!(
            source_line(&source(SourceKind::Pager, SourceRadio::Wifi, SourceState::SixGhzOff)),
            TextLine::new("Pager Wi-Fi 1,204, 6 GHz off", Tone::Warning)
        );
        assert_eq!(
            line(SourceRadio::Bluetooth, SourceState::Refused),
            TextLine::new("phone Bluetooth not allowed", Tone::Warning)
        );
        assert_eq!(
            line(SourceRadio::Wifi, SourceState::Off),
            TextLine::new("phone Wi-Fi off", Tone::Hint)
        );
        assert_eq!(
            line(SourceRadio::Bluetooth, SourceState::RadioOff),
            TextLine::new(
                "phone Bluetooth can't scan: Bluetooth or location is off",
                Tone::Warning
            )
        );
        assert_eq!(
            line(SourceRadio::Wifi, SourceState::RadioOff),
            TextLine::new("phone Wi-Fi can't scan: Wi-Fi or location is off", Tone::Warning)
        );
        assert_eq!(
            line(SourceRadio::Cellular, SourceState::RadioOff),
            TextLine::new(
                "phone cell can't scan: airplane mode is on or location is off",
                Tone::Warning
            )
        );
    }

    #[test]
    fn wording_counts_source_sightings_and_says_why_none_when_capture_has_stopped() {
        let total = |state, recorded| {
            let source = source(SourceKind::Phone, SourceRadio::Wifi, state);
            source_total(&SourceRow { recorded, ..source })
        };
        for state in
            [SourceState::Running, SourceState::Waiting, SourceState::Silent, SourceState::Off]
        {
            let counted = TextLine::new("1,204 sightings", Tone::Text);
            assert_eq!(total(state, 1_204), counted, "{state:?}");
        }
        assert_eq!(total(SourceState::Running, 1), TextLine::new("1 sighting", Tone::Text));
        assert_eq!(total(SourceState::Running, 0), TextLine::new("0 sightings", Tone::Text));
        for (state, line) in [
            (SourceState::RadioOff, "0 sightings, Wi-Fi or location is off"),
            (SourceState::Refused, "0 sightings, not allowed"),
            (SourceState::Absent, "0 sightings, no radio"),
        ] {
            assert_eq!(total(state, 0), TextLine::new(line, Tone::Warning));
        }
        // One refused partway keeps what it recorded.
        let partway = TextLine::new("1,204 sightings, not allowed", Tone::Warning);
        assert_eq!(total(SourceState::Refused, 1_204), partway);
        let six_ghz_off = TextLine::new("1,204 sightings, 6 GHz off", Tone::Warning);
        assert_eq!(total(SourceState::SixGhzOff, 1_204), six_ghz_off);
    }

    /// A stack's words, which no line the phone shows may hold.
    const POISON: &str = "GATT status 257 CCCD D-Bus os error 16";

    /// Every `LinkFaultKind`.
    const EVERY_LINK_FAULT: [LinkFaultKind; 13] = [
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
        LinkFaultKind::NotAdvertising,
        LinkFaultKind::SeveralAdvertising,
        LinkFaultKind::Other,
    ];

    #[test]
    fn wording_covers_every_fault_and_note() {
        for shown in &every_fault() {
            assert!(!fault(shown, Host::ANDROID_PHONE).is_empty(), "{shown:?}");
        }
        for shown in &every_note() {
            assert!(!note(shown).is_empty(), "{shown:?}");
        }
        for kind in EVERY_LINK_FAULT {
            assert!(!link_fault(&link(kind), Host::ANDROID_PHONE).is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn wording_never_says_jargon_when_wording_any_fault_note_status_power_cycle_or_source() {
        let mut texts: Vec<String> =
            every_fault().iter().map(|shown| fault(shown, Host::ANDROID_PHONE)).collect();
        texts.extend(every_note().iter().map(note));
        for status in EVERY_STATUS {
            texts.push(super::status(status));
            texts.push(counted_as(status).to_owned());
        }
        texts.push(status_counts(&EVERY_STATUS));
        texts.extend(COUNTED.map(str::to_owned));
        texts.extend([refused(Host::ANDROID_PHONE), may_have_refused(Host::ANDROID_PHONE)]);
        texts.extend([OPEN_UNTIL_BONDED, LINK_DOWN].map(str::to_owned));
        let forget =
            [FORGET_CONFIRM, FORGOT_ALL_DETAIL, FORGOTTEN_ALL, NOT_FORGOTTEN, CONNECT_FIRST];
        texts.extend(forget.map(str::to_owned));
        for over in [LinkOver::Bluetooth, LinkOver::Usb, LinkOver::Simulated] {
            texts.extend(forget_follows(over, Host::ANDROID_PHONE));
        }
        texts.extend(refused_detail(Host::ANDROID_PHONE));
        let planning = [
            Planning::NoDevice,
            Planning::Shares { held: 2, of: 3 },
            Planning::NoneUsable { alive: 2 },
            Planning::WaitingForNodes,
            Planning::NeedUpdate { nodes: 2 },
            Planning::HostBehind { nodes: 3 },
            Planning::Undrivable { nodes: 3 },
            Planning::AllSilent,
        ];
        texts.extend(planning.map(super::planning));
        for power in [PowerCycle::Allowed, PowerCycle::NotConnected, PowerCycle::NoCarrier] {
            texts.extend(power_cycle_lock(power).map(str::to_owned));
        }
        let outcomes = [
            PowerOutcome::Done,
            PowerOutcome::NoCarrier,
            PowerOutcome::NotDriven,
            PowerOutcome::Failed,
        ];
        for outcome in outcomes {
            let slot = SlotShown { index: 0x86, label: "N14".to_owned() };
            texts.push(power_answered(&PowerAnswered { id: 1, slot, outcome }).text);
        }
        let kinds = [SourceKind::Fleet, SourceKind::Pager, SourceKind::Phone, SourceKind::Sim];
        for kind in kinds {
            for radio in [SourceRadio::Wifi, SourceRadio::Bluetooth, SourceRadio::Cellular] {
                for state in EVERY_SOURCE_STATE {
                    texts.push(source_line(&source(kind, radio, state)).text);
                    texts.push(source_total(&source(kind, radio, state)).text);
                }
            }
        }
        for text in &texts {
            assert_eq!(jargon_in(text), None, "{text}");
        }
        assert_eq!(status_counts(&[NodeStatus::HostBehind; 3]), "3 newer firmware");
        assert_eq!(status(NodeStatus::RadioOff), "radio off");
        assert_eq!(status_counts(&[NodeStatus::Alive, NodeStatus::RadioOff]), "1 ok, 1 radio off");
    }

    #[test]
    fn wording_names_node_channels_and_remedy_when_node_is_deaf() {
        assert_eq!(super::status(NodeStatus::Deaf { channels: DEAF_ON }), "deaf on 48, 64");
        let still =
            Fault::StillDeaf { node: "N10".to_owned(), channels: vec![48], recalibrated: true };
        assert_eq!(
            fault(&still, Host::ANDROID_PHONE),
            "N10 still deaf on 48 after recalibrating: tap N10 on the Device tab and POWER-CYCLE"
        );
        let kept = Fault::StillDeaf {
            node: "N12".to_owned(),
            channels: vec![48, 64],
            recalibrated: false,
        };
        assert_eq!(
            fault(&kept, Host::ANDROID_PHONE),
            "N12 deaf on 48, 64: tap N12 on the Device tab and POWER-CYCLE"
        );
        let was = Note::DeafRecalibrated { node: "N10".to_owned(), channels: vec![48] };
        assert_eq!(note(&was), "N10 was deaf on 48; recalibrated");
        let statuses = [NodeStatus::Alive, NodeStatus::Deaf { channels: DEAF_ON }];
        assert_eq!(status_counts(&statuses), "1 ok, 1 deaf");
    }

    #[test]
    fn wording_gives_figures_short_of_the_reserve_when_space_runs_out() {
        let low = note(&Note::LowSpace { free: 812 << 20, reserve: RESERVE });
        assert_eq!(low, "storage 812 MB free: the capture stops at 256 MB");
        let under = StopReason::LowSpace { free: RESERVE - 1 };
        assert_eq!(capture_stopped(under), "stopped: storage nearly full, 255 MB free");
        assert_eq!(capture_stopped(StopReason::DiskFull), "stopped: storage full");
        let refused = no_space(96 << 20);
        assert_eq!(refused, "not enough space: 96 MB free, a capture needs 256 MB to start");
        for missing in [MissingSource::WifiOrCell, MissingSource::Bluetooth] {
            let refused = no_source(missing);
            assert!(refused.starts_with("no device, and no "), "{refused}");
            assert_eq!(jargon_in(refused), None, "{refused}");
        }
        for said in [capture_stopped(under), capture_stopped(StopReason::DiskFull), refused] {
            assert_eq!(jargon_in(&said), None, "{said}");
        }
    }

    #[test]
    fn wording_names_switches_and_no_jargon_when_capture_has_no_device() {
        let mut lines = vec![
            PHONE_ONLY_READY.to_owned(),
            PHONE_ONLY.to_owned(),
            CANCEL_CONNECT_FIRST.to_owned(),
            said(Said::StopScanFirst, None).text,
        ];
        assert_eq!(PHONE_ONLY_READY, "no device connected: this phone's radios only");
        for missing in [MissingSource::WifiOrCell, MissingSource::Bluetooth] {
            for (wifi, cell) in [(true, true), (true, false), (false, true), (false, false)] {
                lines.push(turn_on_source(missing, wifi, cell));
            }
        }
        for line in lines {
            assert_eq!(jargon_in(&line), None, "{line}");
        }
        assert_eq!(
            turn_on_source(MissingSource::WifiOrCell, true, true),
            "turn on phone Wi-Fi or phone cell in Settings, or connect a device"
        );
    }

    #[test]
    fn wording_names_cause_and_rows_when_writes_fail() {
        let said =
            |rows, failure| fault(&Fault::WriteFailed { rows, failure }, Host::ANDROID_PHONE);
        assert_eq!(said(1_204, WriteFailure::Full), "storage full: 1,204 rows not saved");
        assert_eq!(said(1_204, WriteFailure::Other), "write failed: 1,204 rows not saved");
        assert_eq!(said(1, WriteFailure::Full), "storage full: 1 row not saved");
    }

    #[test]
    fn wording_says_what_failed_when_capture_does_not_start_or_stop() {
        // The link is closed by then (`flow::step`), so the remedy is to connect.
        let not_started = said(Said::CaptureNotStarted, None);
        assert_eq!(
            not_started.text,
            "the capture did not start: connect to the device and try again"
        );
        let stop_failed = said(Said::StopFailed, None);
        assert_eq!(stop_failed.text, "the capture may not have saved completely");
        for line in [not_started, stop_failed] {
            assert_eq!(line.tone, Tone::Fault);
            assert_eq!(jargon_in(&line.text), None, "{}", line.text);
        }
    }

    #[test]
    fn wording_names_link_fault_when_transport_names_its_kind() {
        let fault = LinkFault { kind: LinkFaultKind::NotAdvertising, detail: "x".to_owned() };
        assert_eq!(link_fault(&fault, Host::ANDROID_PHONE), "device out of range");
        let other = LinkFault { kind: LinkFaultKind::Other, detail: "the cable".to_owned() };
        assert_eq!(link_fault(&other, Host::ANDROID_PHONE), "the cable");
    }

    #[test]
    fn wording_words_the_cause_not_the_terminal_text_when_a_wait_ends_on_a_named_cause() {
        // The terminal's own text, which names its commands and the computer.
        let reason =
            "if this PC is not paired, pair once with `wartui bluetooth pair --device 9D:6C`";
        let usb = format!(
            "the device is in use over USB; Bluetooth returns {HOST_SILENCE_SECS} s after USB stops"
        );
        let radio = radio_failed(Host::ANDROID_PHONE);
        let named = [
            (DisconnectCause::RadioFailed, radio.as_str()),
            (DisconnectCause::RadioOff, "Bluetooth is off"),
            (DisconnectCause::NotAuthorized, "Bluetooth permission refused"),
            (DisconnectCause::LocationRefused, "precise location needed"),
            (DisconnectCause::LocationOff, "the phone's location is off"),
            (DisconnectCause::NotAdvertising, "device out of range"),
            (DisconnectCause::SeveralAdvertising, "several devices nearby"),
            (DisconnectCause::NotBonded, "device not paired"),
            (DisconnectCause::MaybeNotBonded, "device may not be paired"),
            (
                DisconnectCause::StaleBond,
                "forget the device in Bluetooth settings, then pair again",
            ),
            (DisconnectCause::NoBond, "this phone forgot the device"),
            (DisconnectCause::PairingNotAccepted, "the pairing request was not accepted"),
            (DisconnectCause::AwaitingPairing, "accept the pairing request on this phone"),
            (DisconnectCause::AwaitingReady, "waiting for the device to answer"),
            (DisconnectCause::UsbTookBridge, usb.as_str()),
        ];
        for (cause, words) in named {
            for why in [
                NotReady::Down { reason: reason.to_owned(), cause },
                NotReady::Retried { reason: reason.to_owned(), cause },
            ] {
                let text = not_ready(&why, Host::ANDROID_PHONE);
                assert_eq!(text, words, "{why:?}");
                assert!(!text.contains("PC"), "{text}");
                assert!(!text.contains("wartui bluetooth"), "{text}");
                assert_eq!(jargon_in(&text), None, "{text}");
            }
        }
        let other =
            NotReady::Retried { reason: "timed out".to_owned(), cause: DisconnectCause::Other };
        assert_eq!(
            not_ready(&other, Host::ANDROID_PHONE),
            "timed out",
            "the transport's text when it names nothing"
        );
    }

    #[test]
    fn words_spot_no_bridge_found_when_transport_says_so() {
        let reason = TransportError::NoBridgeFound.to_string();
        let fault = LinkFault { kind: LinkFaultKind::Other, detail: reason.clone() };
        let cause = DisconnectCause::Other;
        for text in [
            link_fault(&fault, Host::ANDROID_PHONE),
            not_ready(&NotReady::Down { reason, cause }, Host::ANDROID_PHONE),
        ] {
            assert_eq!(text, NO_USB_DEVICE);
            assert!(!text.contains("--device"), "{text}");
            assert_eq!(jargon_in(&text), None, "{text}");
        }
    }

    #[test]
    fn words_name_no_command_when_device_is_silent_on_usb() {
        // The transport's own account of a lone silent board, and of one passed over in a sweep.
        let reasons = [
            format!(
                "nothing on usb:1a86:55d3 {ANSWERED} in 6s; if it is the device, `wartui reset` \
                 reboots one that has stopped answering"
            ),
            wartui_bridge::reasons::swept(2),
        ];
        for reason in reasons {
            let fault = LinkFault { kind: LinkFaultKind::Other, detail: reason.clone() };
            let down = NotReady::Down { reason, cause: DisconnectCause::Other };
            assert_eq!(link_fault(&fault, Host::ANDROID_PHONE), NO_ANSWER);
            assert_eq!(not_ready(&down, Host::ANDROID_PHONE), NO_ANSWER);
        }
        for text in [NO_ANSWER, NO_ANSWER_DETAIL, NO_USB_PORT, NO_USB_DEVICE, CONNECTING_USB] {
            assert!(!text.contains("wartui") && !text.contains('`'), "{text}");
            assert_eq!(jargon_in(text), None, "{text}");
        }
    }

    #[test]
    fn words_say_dropped_or_unplugged_when_usb_cable_is_pulled() {
        let reasons = [
            (wartui_bridge::reasons::USB_DROPPED.to_owned(), USB_DROPPED),
            (format!("the device 44:C0 {NOT_ATTACHED}"), UNPLUGGED),
        ];
        for (reason, words) in reasons {
            let fault = LinkFault { kind: LinkFaultKind::Other, detail: reason.clone() };
            let cause = DisconnectCause::Other;
            let down = NotReady::Down { reason: reason.clone(), cause };
            let retried = NotReady::Retried { reason: reason.clone(), cause };
            for text in [
                link_fault(&fault, Host::ANDROID_PHONE),
                not_ready(&down, Host::ANDROID_PHONE),
                not_ready(&retried, Host::ANDROID_PHONE),
            ] {
                assert_eq!(text, words, "{reason}");
                assert!(!text.contains("44:C0"), "{text}");
                assert!(!text.contains("wartui") && !text.contains('`'), "{text}");
                assert_eq!(jargon_in(&text), None, "{text}");
            }
        }
    }

    #[test]
    fn words_say_replug_when_usb_port_does_not_open() {
        let port = "usb:1a86:55d3";
        let open = |kind, why: &str| TransportError::open(port, &std::io::Error::new(kind, why));
        let forbidden = TransportError::Forbidden { port: port.to_owned() }.to_string();
        let busy = open(ErrorKind::ResourceBusy, "the last connection's handles are still open");
        let swept = wartui_bridge::reasons::swept(2);
        let cases = [
            (forbidden, USB_REFUSED),
            (busy.to_string(), USB_NOT_OPENED),
            // The OS's own word for a refusal, without the desktop's fix after it.
            (open(ErrorKind::Other, "permission denied").to_string(), USB_NOT_OPENED),
            (open(ErrorKind::NotFound, "the device was unplugged").to_string(), USB_NOT_OPENED),
            (swept, NO_ANSWER),
        ];
        for (reason, words) in cases {
            let fault = LinkFault { kind: LinkFaultKind::Other, detail: reason.clone() };
            let down = NotReady::Down { reason: reason.clone(), cause: DisconnectCause::Other };
            for text in
                [link_fault(&fault, Host::ANDROID_PHONE), not_ready(&down, Host::ANDROID_PHONE)]
            {
                assert_eq!(text, words, "{reason}");
                for terminal in ["dialout", "sudo", "`", port] {
                    assert!(!text.contains(terminal), "{text}");
                }
                assert_eq!(jargon_in(&text), None, "{text}");
            }
        }
    }

    #[test]
    fn words_say_device_is_not_answering_when_a_connect_does_not_reach_it() {
        let label = "44:C0";
        for reason in
            [reasons::connect_failed(label), reasons::connect_timed_out(label, 10, false, false)]
        {
            let fault = LinkFault { kind: LinkFaultKind::Other, detail: reason.clone() };
            let cause = DisconnectCause::Other;
            let down = NotReady::Down { reason: reason.clone(), cause };
            let retried = NotReady::Retried { reason: reason.clone(), cause };
            for text in [
                link_fault(&fault, Host::ANDROID_PHONE),
                not_ready(&down, Host::ANDROID_PHONE),
                not_ready(&retried, Host::ANDROID_PHONE),
            ] {
                assert_eq!(text, "the device is not answering", "{reason}");
            }
        }
    }

    #[test]
    fn words_keep_transport_text_when_phone_has_none_of_its_own() {
        // The transport's lines are plain, so one the phone has no words for is shown as it is.
        let reason = reasons::dropped_before_answer("96:C4");
        assert_eq!(unnamed(&reason, Host::ANDROID_PHONE), reason);
        for line in reasons::samples() {
            if unnamed(&line, Host::ANDROID_PHONE) == line {
                assert_eq!(jargon_in(&line), None, "{line}");
                assert_eq!(reasons::desktop_words_in(&line), None, "{line}");
            }
        }
    }

    #[test]
    fn words_say_replug_or_no_device_when_usb_port_opened_and_did_not_serve() {
        let port = "usb:1a86:55d3";
        assert_eq!(unnamed(&reasons::unusable(port), Host::ANDROID_PHONE), USB_NOT_OPENED);
        assert_eq!(unnamed(&reasons::talking(port), Host::ANDROID_PHONE), NO_USB_DEVICE);
    }

    /// Whether `text` holds a phone's technical port name: `usb:` and a hex id.
    fn names_usb_port(text: &str) -> bool {
        text.match_indices("usb:").any(|(at, _)| {
            let id = &text[at + 4..];
            id.len() >= 4 && id[..4].chars().all(|c| c.is_ascii_hexdigit())
        })
    }

    #[test]
    fn words_show_no_technical_port_name_when_any_transport_line_names_the_port() {
        // The samples name a desktop's port; the phone's is `usb:` and its ids.
        for line in reasons::samples() {
            let line = line.replace("/dev/ttyACM0", "usb:1a86:55d3");
            let shown = unnamed(&line, Host::ANDROID_PHONE);
            assert!(!names_usb_port(&shown), "{line} shows as {shown}");
        }
        assert!(names_usb_port("could not use usb:1a86:55d3"));
    }

    #[test]
    fn words_give_phones_words_when_transport_line_names_this_pc() {
        let (failed, none) = (radio_failed(Host::ANDROID_PHONE), no_bluetooth(Host::ANDROID_PHONE));
        let cases = [
            (reasons::RADIO_NOT_RESPONDING.to_owned(), failed.as_str()),
            (reasons::NO_ADAPTER.to_owned(), none.as_str()),
            (reasons::LIST_FAILED.to_owned(), USB_NOT_LISTED),
            (TransportError::NotBonded { bridge: "96:C4".to_owned() }.to_string(), NOT_CONNECTED),
        ];
        for (reason, words) in cases {
            assert!(reasons::desktop_words_in(&reason).is_some(), "{reason}");
            assert_eq!(unnamed(&reason, Host::ANDROID_PHONE), words, "{reason}");
        }
    }

    #[test]
    fn wording_says_gps_unreadable_alone_when_receiver_fails_in_os_words() {
        let shown = fault(&Fault::GpsUnreadable { reason: POISON.to_owned() }, Host::ANDROID_PHONE);
        assert_eq!(shown, GPS_UNREADABLE);
        assert_eq!(jargon_in(&shown), None, "{shown}");
    }

    #[test]
    fn wording_names_no_stack_words_when_a_failure_is_worded() {
        let texts = [
            NOT_CONNECTED,
            NOT_SIMULATED,
            CAPTURE_NOT_CREATED,
            UPLOAD_FOLDER_NOT_CREATED,
            GPS_UNREADABLE,
            SEARCH_FAILED,
            NOT_DATA_PORT,
            USB_DEVICE_NOT_OPENED,
            USB_NOT_LISTED,
        ];
        for text in texts {
            assert_eq!(jargon_in(text), None, "{text}");
            assert_eq!(reasons::desktop_words_in(text), None, "{text}");
        }
    }

    #[test]
    fn wording_is_plain_when_device_is_not_heard_or_has_not_answered() {
        let held = usb_may_hold();
        let [power, taken] = NONE_ADVERTISING_DETAIL;
        let lines = [NONE_ADVERTISING, NOT_ANSWERED, UNREACHED, NOT_ANSWERING, RECONNECTING, &held];
        for text in lines.into_iter().chain([power, taken]).chain(UNREACHED_DETAIL) {
            assert_eq!(jargon_in(text), None, "{text}");
            assert_eq!(reasons::desktop_words_in(text), None, "{text}");
        }
    }

    #[test]
    fn words_say_phones_bluetooth_failed_when_search_radio_fails() {
        let fault = LinkFault { kind: LinkFaultKind::RadioFailed, detail: "this PC".to_owned() };
        assert_eq!(link_fault(&fault, Host::ANDROID_PHONE), radio_failed(Host::ANDROID_PHONE));
        for text in [radio_failed(Host::ANDROID_PHONE).as_str(), RADIO_FAILED_DETAIL] {
            assert!(!text.contains("PC"), "{text}");
            assert_eq!(jargon_in(text), None, "{text}");
        }
    }

    #[test]
    fn wording_says_the_same_when_link_fault_and_wait_name_one_cause() {
        let fault = LinkFault { kind: LinkFaultKind::StaleBond, detail: "stale".to_owned() };
        assert_eq!(link_fault(&fault, Host::ANDROID_PHONE), FORGOT);
        assert_eq!(
            link_fault(&fault, Host::ANDROID_PHONE),
            disconnect_cause(DisconnectCause::StaleBond, "stale", Host::ANDROID_PHONE)
        );
        let fault = LinkFault { kind: LinkFaultKind::NoBond, detail: "no bond".to_owned() };
        assert_eq!(link_fault(&fault, Host::ANDROID_PHONE), phone_forgot(Host::ANDROID_PHONE));
        assert_eq!(
            link_fault(&fault, Host::ANDROID_PHONE),
            disconnect_cause(DisconnectCause::NoBond, "no bond", Host::ANDROID_PHONE)
        );
        let kind = LinkFaultKind::PairingNotAccepted;
        let fault = LinkFault { kind, detail: POISON.to_owned() };
        assert_eq!(link_fault(&fault, Host::ANDROID_PHONE), "the pairing request was not accepted");
        let cause = DisconnectCause::PairingNotAccepted;
        assert_eq!(
            link_fault(&fault, Host::ANDROID_PHONE),
            disconnect_cause(cause, POISON, Host::ANDROID_PHONE)
        );
        for text in [phone_forgot(Host::ANDROID_PHONE), phone_forgot_detail(Host::ANDROID_PHONE)] {
            assert_eq!(jargon_in(&text), None, "{text}");
            assert!(!text.contains("bond"), "{text}");
        }
    }

    #[test]
    fn wording_names_the_device_when_a_connect_starts() {
        assert_eq!(connecting_to(Some("96:C4")), "connecting to 96:C4");
        assert_eq!(connecting_to(None), "connecting to a device");
        assert_eq!(
            link_line(Some(LinkOver::Bluetooth), None, None, Host::ANDROID_PHONE).text,
            CONNECTING
        );
    }

    #[test]
    fn wording_gives_feet_and_fahrenheit_when_units_ask() {
        let imperial = Units { distance: Distance::Feet, temperature: Temperature::Fahrenheit };
        assert_eq!(temperature(47, imperial), "117 °F");
        assert_eq!(temperature(-40, imperial), "-40 °F");
        assert_eq!(temperature(47, Units::default()), "47 °C", "Celsius by default");
        let sky = SkyView {
            used: None,
            date: None,
            time_secs: None,
            lat: None,
            lon: None,
            alt_m: Some(100.0),
            speed_kmh: Some(100.0),
            hdop: None,
            accuracy_m: None,
            satellites: Vec::new(),
        };
        assert_eq!(solution(&sky, imperial), ["altitude 328 ft", "speed 62 mph"]);
        assert_eq!(solution(&sky, Units::default()), ["altitude 100 m", "speed 100 km/h"]);
        assert_eq!(length(4.0, imperial), "13 ft");
    }

    #[test]
    fn wording_never_says_jargon_when_wording_territories() {
        use wartui_app::territory::{AnswerError, FetchError};
        use wartui_app::upload::SiteError;
        use wartui_core::territory::TerritoryError;

        let failures = [
            FetchError::Site(SiteError::Unreached {
                url: "http://127.0.0.1:9/api/member-territories".to_owned(),
                error: "connection refused".to_owned(),
            }),
            FetchError::Site(SiteError::CredentialsRejected { reason: None }),
            FetchError::Answer(AnswerError::Missing("cells")),
            FetchError::Store(TerritoryError::BadStep),
            FetchError::Canceled,
            FetchError::RegionTooLarge,
        ];
        let mut texts: Vec<String> = failures
            .iter()
            .map(|error| map::territory_failed(error, Host::ANDROID_PHONE))
            .collect();
        texts.extend(
            [
                map::TERRITORY_NEEDS_KEY,
                map::TERRITORY_ZOOM_IN,
                map::TERRITORY_FETCHING,
                map::TERRITORY_PART_MISSING,
                map::TERRITORY_STOPPED,
                map::KEEP_STARTING,
                map::KEEP_CANCELED,
                map::KEEP_NO_POSITION,
            ]
            .map(str::to_owned),
        );
        texts.push(map::keep_locating(None, Host::ANDROID_PHONE));
        texts.extend(
            [FeedLoss::Denied, FeedLoss::Approximate, FeedLoss::Disabled, FeedLoss::Unavailable]
                .map(|loss| map::keep_locating(Some(loss), Host::ANDROID_PHONE)),
        );
        texts.extend([30, 720, 10_800, 172_800].map(map::territory_age));
        texts.extend([0, 1, 12].map(map::territory_aps));
        for distance in [crate::settings::Distance::Feet, crate::settings::Distance::Meters] {
            for radius in crate::map::KeepRadius::ALL {
                let label = map::keep_radius(radius, distance);
                texts.push(map::keep_kept(12_345, &label));
                texts.push(map::keep_kept(1, &label));
                texts.push(label);
            }
        }
        texts.push(map::keep_progress(2, 5));
        texts.extend([None, Some(10_800)].map(|oldest| map::territory_stored(12_345, oldest)));
        texts.push(map::territory_stored(1, Some(30)));
        for text in texts {
            assert!(!text.is_empty());
            assert_eq!(jargon_in(&text), None, "{text}");
        }
    }

    #[test]
    fn wording_never_says_jargon_when_wording_streets() {
        use wartui_app::openfreemap::{Placement, Why};

        use crate::map::StreetsHeld;

        let mut texts: Vec<String> =
            [map::STREETS_CANCELED, map::STREETS_NO_POSITION].map(str::to_owned).to_vec();
        texts.push(map::streets_size_later(Host::ANDROID_PHONE));
        texts.push(map::streets_unfetched(Host::ANDROID_PHONE));
        texts.push(map::streets_unsaved(Host::ANDROID_PHONE));
        texts.extend([map::streets_estimate(13, 2_475), map::streets_estimate(0, 1)]);
        texts.push(map::streets_progress(1_200, 2_475, 18_300_000));
        texts.extend([map::streets_capped(1_900, 2_475), map::streets_capped(0, 1)]);
        for distance in [crate::settings::Distance::Feet, crate::settings::Distance::Meters] {
            for radius in crate::map::KeepRadius::ALL {
                let label = map::keep_radius(radius, distance);
                texts.push(map::streets_kept(2_475, 13, &label));
            }
        }
        // Synthetic places only: 0° N 0° E and 10° N 20° E.
        let area = |id, tiles, (lat, lon)| StreetsHeld {
            id,
            tiles,
            of: 2_475,
            top_zoom: 13,
            bytes: 31_200_000,
            lat,
            lon,
            meters: 80_467.0,
            kept_unix: 1_000_000 - 3 * 86_400,
        };
        let held = [area(1, 1_200, (0.0, 0.0)), area(2, 2_475, (10.0, 20.0))];
        for distance in [crate::settings::Distance::Feet, crate::settings::Distance::Meters] {
            for here in [None, Some((0.0, 0.0))] {
                for held in &held {
                    texts.push(map::streets_area(held, here, distance, 1_000_000));
                }
            }
        }
        texts.extend([map::streets_total(1, 31_200_000), map::streets_total(5, 250_000_000)]);
        for placed in [
            Placement::Add,
            Placement::Replace { id: 1, why: Why::Near },
            Placement::Replace { id: 2, why: Why::Oldest },
        ] {
            texts.push(map::streets_next(placed, &held, 1_000_000));
        }
        texts.extend([0, 3_600, 7_200, 3 * 86_400].map(map::kept_ago));
        for text in texts {
            assert!(!text.is_empty());
            assert_eq!(jargon_in(&text), None, "{text}");
        }
    }

    #[test]
    fn wording_shows_no_error_text_when_territories_cannot_be_saved() {
        use wartui_app::territory::FetchError;
        use wartui_core::territory::TerritoryError;

        let errors = [
            TerritoryError::Io(std::io::Error::other(POISON)),
            TerritoryError::NotTerritories(std::path::PathBuf::from(POISON)),
        ];
        for error in errors {
            let text = map::territory_failed(&FetchError::Store(error), Host::ANDROID_PHONE);
            assert_eq!(text, "the WDGWars territory data could not be saved");
        }
    }

    #[test]
    fn wording_sends_no_one_to_settings_when_pairing_is_gone_on_ios() {
        for host in [Host::IPHONE, Host::IPAD] {
            let mut lines = vec![
                forgot(host),
                stale_detail(host),
                phone_forgot(host),
                phone_forgot_detail(host),
                forgot_all_detail(host).to_owned(),
                NOT_LISTED.to_owned(),
                forget_follows(LinkOver::Bluetooth, host).remove(0),
            ];
            // Each kind a held link fails as, which every cause it words comes through.
            for kind in EVERY_LINK_FAULT {
                let fault = LinkFault { kind, detail: "x".to_owned() };
                lines.push(link_fault(&fault, host));
            }
            for cause in [
                DisconnectCause::AwaitingPairing,
                DisconnectCause::AwaitingReady,
                DisconnectCause::UsbTookBridge,
            ] {
                lines.push(disconnect_cause(cause, POISON, host));
            }
            for reason in [reasons::DEVICE_FORGOT, reasons::HOST_FORGOT] {
                lines.push(unnamed(reason, host));
            }
            for line in lines {
                assert!(!line.contains("ettings"), "{line}");
                assert_eq!(jargon_in(&line), None, "{line}");
                assert_eq!(reasons::desktop_words_in(&line), None, "{line}");
            }
            assert_eq!(unnamed(reasons::DEVICE_FORGOT, host), forgot_detail(host));
            let down = |kind| link_fault(&LinkFault { kind, detail: POISON.to_owned() }, host);
            let lost = "pairing lost; disconnect, then connect to pair again";
            assert_eq!(down(LinkFaultKind::StaleBond), lost);
            assert_eq!(down(LinkFaultKind::NotBonded), lost);
            assert_eq!(down(LinkFaultKind::MaybeNotBonded), "the device is not answering");
        }
    }

    #[test]
    fn wording_exempts_iphones_from_settings_when_forgetting_over_usb_or_simulator_from_ios() {
        for over in [LinkOver::Simulated, LinkOver::Usb] {
            assert_eq!(
                forget_follows(over, Host::IPHONE),
                ["you must pair every phone and computer with this device again, this iPhone \
                  included. on all but an iPhone or iPad, first forget the device in Bluetooth \
                  settings."]
            );
        }
        let notice = forgotten_all(Host::IPHONE);
        assert_eq!(
            notice,
            "the device forgot every pairing: pair each phone and computer again, and on all but \
             an iPhone or iPad first forget the device in Bluetooth settings"
        );
        assert_eq!(jargon_in(notice), None);
    }

    #[test]
    fn wording_sends_all_to_settings_when_every_pairing_is_forgotten_on_android() {
        assert_eq!(
            forgotten_all(Host::ANDROID_PHONE),
            "the device forgot every pairing: each phone and computer must forget the device in its \
             Bluetooth settings and pair again"
        );
    }

    #[test]
    fn wording_says_who_forgets_in_settings_when_forgetting_every_pairing_from_ios() {
        let lines = forget_follows(LinkOver::Bluetooth, Host::IPHONE);
        assert_eq!(
            lines,
            [
                "the device will disconnect this iPhone. to reconnect, tap TRY AGAIN and pick the \
                 device again.",
                "you must also pair every other phone and computer again. on all but an iPhone or \
                 iPad, first forget the device in Bluetooth settings.",
            ]
        );
        for line in lines {
            assert_eq!(jargon_in(&line), None, "{line}");
        }
    }

    #[test]
    fn wording_names_no_phone_of_its_own_when_host_is_an_iphone_or_ipad() {
        use wartui_app::territory::FetchError;
        use wartui_app::upload::SiteError;

        const LOSSES: [FeedLoss; 4] =
            [FeedLoss::Denied, FeedLoss::Approximate, FeedLoss::Disabled, FeedLoss::Unavailable];
        for host in [Host::IPHONE, Host::IPAD] {
            let mut texts: Vec<String> =
                every_fault().iter().map(|shown| fault(shown, host)).collect();
            texts.extend(every_note().iter().map(note));
            for over in [LinkOver::Bluetooth, LinkOver::Usb, LinkOver::Simulated] {
                texts.extend(forget_follows(over, host));
            }
            let all = forgot_all_detail(host);
            let forgotten = forgotten_all(host);
            texts.extend([OPEN_UNTIL_BONDED, all, forgotten].map(str::to_owned));
            texts.push(settings::WARDRIVE_ESP_OPEN.to_owned());
            texts.extend(LOSSES.map(|loss| feed_loss(loss, host)));
            texts.extend(LOSSES.map(|loss| map::keep_locating(Some(loss), host)));
            let unreached = FetchError::Site(SiteError::Unreached {
                url: "http://127.0.0.1:9/api/member-territories".to_owned(),
                error: POISON.to_owned(),
            });
            texts.push(map::territory_failed(&unreached, host));
            texts.push(map::streets_size_later(host));
            texts.push(map::streets_unfetched(host));
            texts.push(map::streets_unsaved(host));
            for text in texts {
                assert!(!names_own_phone(&text), "{text}");
                assert_eq!(jargon_in(&text), None, "{text}");
            }
        }
        // The check itself: it tells this phone from another.
        assert!(names_own_phone(&no_bluetooth(Host::ANDROID_PHONE)));
        assert!(!names_own_phone(OPEN_UNTIL_BONDED));
    }

    #[test]
    fn wording_says_ipad_when_host_is_an_ipad() {
        let ipad = Host::IPAD;
        for (text, line) in [
            (no_bluetooth(ipad), "this iPad has no Bluetooth"),
            (refused(ipad), "the device refused this iPad"),
            (may_have_refused(ipad), "the device may have refused this iPad"),
            (accept_pairing(ipad), "accept the pairing request on this iPad"),
            (radio_failed(ipad), "Bluetooth is not responding on this iPad"),
            (phone_forgot(ipad), "this iPad forgot the device"),
            (forgot_detail(ipad), "the device forgot this iPad"),
            (feed_loss(FeedLoss::Disabled, ipad), "the iPad's location is off"),
            (feed_loss(FeedLoss::Unavailable, ipad), "the iPad cannot find its location"),
            (
                search_needs_location_on(ipad),
                "location is off, so this iPad cannot find the device over Bluetooth",
            ),
            (map::streets_size_later(ipad), "the size shows once the iPad has a position"),
            (
                map::streets_unfetched(ipad),
                "the streets could not be fetched; check the iPad's connection and try again",
            ),
            (
                map::streets_unsaved(ipad),
                "the streets could not be saved on the iPad; free some space and try again",
            ),
        ] {
            assert_eq!(text, line);
        }
    }

    #[test]
    fn wording_lists_unready_nodes_when_some_are_not_ok() {
        let others = [("N4".to_owned(), NodeStatus::Stale)];
        assert_eq!(nodes_line(13, 14, &others), "13 of 14 ok   N4 stale");
        assert_eq!(nodes_line(3, 3, &[]), "3 of 3 ok");
    }
}
