//! The Pager's wording, in the terminal view's terms, so an operator who knows one reads the other.
//! `wartui_app::view` decides what to say; this only words it.
//!
//! | Term | Meaning |
//! |---|---|
//! | `alive` | a node heartbeats and holds its share |
//! | `starting` | a node first heard under two heartbeats ago |
//! | `stale` | heartbeats have stopped, or the node is not yet drivable: no share |
//! | `not found` | the device's `Status` shows the node's slot absent |
//! | `radio off` | the node could not be sure its radio was silent, so it scans nothing: no share |
//! | `no heartbeat` | sightings arrive and no heartbeat has |
//! | `needs update` | the node runs an older major or minor |
//! | `newer firmware` | the node runs a newer major or minor: update wartui |
//! | `rebooted xN` | the node restarted under the capture |
//! | `buffer full` | sightings a node's full pending buffer turned away |
//! | `pending` | a share in the device's plan that the node's heartbeat does not yet carry |
//! | `no device` | the capture runs on the Pager's own radios alone |
//! | `not answering` | a source on the Pager has said nothing for a while |
//! | `not allowed` | the Pager refused a source its radio |
//! | `6 GHz off` | a source on the Pager records, and nothing it reads hears 6 GHz |
//!
//! **ASCII and `°` only.** The atlas holds nothing else (`crate::fonts`), and pagerctl skips any
//! other character silently, so `…` would vanish and `→` leave a gap. These words write `...`,
//! `->`, `-` and `x`. Text that comes from elsewhere, a transport's account of a failure or a
//! `Display` from `wartui-proto`, goes through [`ascii`], which every text item on screen passes
//! (`crate::screen`).
//!
//! An upload's and an export's wording is in [`upload`], and the Bluetooth link's in [`bluetooth`],
//! both read from here. A delete's is below, beside the rest.
//!
//! **No line holds a stack's own words** (`wartui_bridge::reasons`' rule): an error from a file,
//! the radio, the GPS port or a site is worded by what failed, and its text goes to the log where
//! the failure is reported. A transport's line is plain, but some name a desktop's remedy, a flag,
//! a command or `this PC`, which an operator with six buttons has none of. [`unnamed`] words those
//! the Pager's way, matched against the transport's own constants so the wordings cannot drift.

use std::fmt::Write as _;
use std::path::Path;

use wartui_app::capture::{CaptureRow, Deleted};
use wartui_app::ops::NotReady;
use wartui_app::session::MissingSource;
use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::settings::{
    PagerKeepRadius, PagerMapRefresh, PagerSavedStreets, PagerScreen, PagerWifiMode,
};
use wartui_app::view::{
    Augmentation, Fault, FirmwareShown, FixShown, HostShown, NodeStatus, Note, Planning, RateShown,
    ReceiverPort, ReceiverStatus, ReceiverSummary, ReceiverView, RejectsFrom, ScanShown,
    ShareShown, SourceRow, View, approx, channel_numbers, listed_channels,
};
use wartui_bridge::reasons::{self, ANSWERED, NOT_OPENED, PORT_FORBIDDEN};
use wartui_bridge::{TransportError, USB_TOOK_DEVICE};
use wartui_core::engine::{StopReason, WriteFailure};
use wartui_core::nmea::Constellation;
use wartui_core::record::{SourceKind, SourceRadio};
use wartui_core::source::SourceState;
use wartui_core::space::{RESERVE, whole_mib};
use wartui_proto::bus::Version;
use wartui_proto::link::BRIDGE_VERSION;
use wartui_proto::link::{End, HOST_SILENCE_SECS, Standing};
use wartui_proto::plan::{SCAN_CHANNELS, index_of};
use wartui_proto::reset::ResetCause;

use crate::ui::{HomeItem, HomeLink};

pub mod bluetooth;
pub mod upload;
pub use bluetooth::{
    ADAPTER_ABSENT, ADAPTER_BUSY, ADAPTER_LEFT, ADAPTER_NOT_TAKEN, ADAPTER_READYING,
    ADAPTER_RETURNING, ADAPTER_SETTING_LEFT, ADAPTER_SLOW, ADAPTER_TITLE, CONNECTING_BLUETOOTH,
    LINK_UNSAVED, PAIR_AGAIN, PAIR_AGAIN_HINT, PAIR_ENDED_HINT, PAIR_HINT, PAIR_TITLE,
    PINEAPD_BANDS_LEFT, PINEAPD_LEFT, SETTINGS_BUSY, SETTINGS_NOT_READY, SETTINGS_READYING,
    SETTINGS_RETURNING, SETTINGS_SLOW, SETTINGS_TITLE, pair_failure, pair_step, paired,
};
pub use upload::*;

/// Shown for a value not known yet.
pub const NONE: &str = "-";

/// `text` with every character the atlas lacks spelled in one it has: `...` for `…`, `->` for
/// `→`, `-` for a dash, `x` for `×`, a space for a control character, and `?` for the rest.
#[must_use]
pub fn ascii(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            ' '..='~' | '°' => out.push(c),
            '…' => out.push_str("..."),
            '→' => out.push_str("->"),
            '←' => out.push_str("<-"),
            '↑' => out.push('^'),
            '—' | '–' | '‐' | '−' => out.push('-'),
            '×' => out.push('x'),
            '±' => out.push_str("+/-"),
            'µ' => out.push('u'),
            '·' => out.push('-'),
            '©' => out.push_str("(c)"),
            '‘' | '’' => out.push('\''),
            '“' | '”' => out.push('"'),
            c if c.is_control() => out.push(' '),
            _ => out.push('?'),
        }
    }
    out
}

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

/// A node's share: its channels in runs, `bluetooth`, `idle` while the scan is stopped, or
/// `unassigned`, then `pending` while its heartbeat does not yet carry it.
#[must_use]
pub fn share(share: &ShareShown) -> String {
    let pending = |pending: bool| if pending { " pending" } else { "" };
    match share {
        ShareShown::Channels { channels, pending: p } => {
            format!("channels {}{}", channel_list(channels), pending(*p))
        }
        ShareShown::Bluetooth { pending: p } => format!("bluetooth{}", pending(*p)),
        ShareShown::Idle => "idle".to_owned(),
        ShareShown::Unassigned => "unassigned".to_owned(),
    }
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

/// A node's firmware, `v0.1.2`, with this build's after an arrow when the node's is older:
/// `v0.1.2 -> v0.1.3`.
#[must_use]
pub fn firmware(firmware: Option<&FirmwareShown>) -> String {
    match firmware {
        Some(FirmwareShown { version, update_to: Some(here) }) => format!("v{version} -> v{here}"),
        Some(FirmwareShown { version, update_to: None }) => format!("v{version}"),
        None => NONE.to_owned(),
    }
}

/// A die reading, `41 °C`.
#[must_use]
pub fn die_temp(celsius: Option<i16>) -> String {
    celsius.map_or_else(|| NONE.to_owned(), |c| format!("{c} °C"))
}

/// The host link, `usb` or `bluetooth`, and what the device says of it while the link is up, or
/// `no device`.
#[must_use]
pub fn host(host: HostShown) -> String {
    match host {
        HostShown::Usb { bluetooth_waits: true } => "usb; bluetooth waits".to_owned(),
        HostShown::Usb { bluetooth_waits: false } => "usb".to_owned(),
        HostShown::Bluetooth { mtu: None } => "bluetooth".to_owned(),
        HostShown::Bluetooth { mtu: Some(mtu) } => format!("bluetooth, MTU {mtu}"),
        HostShown::None => "no device".to_owned(),
    }
}

/// The link, the device's last two octets and whether it is up: `usb 96:C4`, `usb 96:C4 down`,
/// or `usb, waiting for device`. `no device` when the capture has none to wait for.
#[must_use]
pub fn link(view: &View) -> String {
    let host = host(view.link.host);
    if view.link.host == HostShown::None {
        return host;
    }
    match &view.bridge {
        Some(bridge) if view.link.up => format!("{host} {}", bridge.mac_tail),
        Some(bridge) => format!("{host} {} down", bridge.mac_tail),
        None => format!("{host}, waiting for device"),
    }
}

/// The link and whether it is up, for the fleet header: `bluetooth`, `usb down`, or `usb, waiting
/// for device`. The device's address and the MTU are [`link`]'s: the header has no room for them.
#[must_use]
pub fn header_link(view: &View) -> String {
    let host = match view.link.host {
        HostShown::Bluetooth { .. } => "bluetooth".to_owned(),
        usb @ HostShown::Usb { .. } => host(usb),
        none @ HostShown::None => return host(none),
    };
    match &view.bridge {
        Some(_) if view.link.up => host,
        Some(_) => format!("{host} down"),
        None => format!("{host}, waiting for device"),
    }
}

/// The host's temperature in whole degrees, `56 °C`, from thousandths of a degree. Truncated
/// toward zero, as the Pager's About menu drops the tenths.
#[must_use]
pub fn host_temp(mc: i32) -> String {
    format!("{} °C", mc / 1000)
}

/// The host battery's charge, `56%`.
#[must_use]
pub fn battery(pct: u8) -> String {
    format!("{pct}%")
}

/// What the device's planner scans: `scan wifi`, `scan wifi + bt`.
#[must_use]
pub fn scan(scan: &ScanShown) -> String {
    match scan {
        ScanShown::Unknown => format!("scan {NONE}"),
        ScanShown::Stopped => "scan stopped".to_owned(),
        ScanShown::Wifi => "scan wifi".to_owned(),
        ScanShown::WifiBluetooth { node: Some(_) } => "scan wifi + bt".to_owned(),
        // The device keeps a lone node on Wi-Fi, so Bluetooth waits for a second to join.
        ScanShown::WifiBluetooth { node: None } => {
            "scan wifi + bt waiting for a second node".into()
        }
    }
}

/// What the capture scans: what the device's planner says ([`scan`]), or with no device what it was
/// started with, `scan wifi` or `scan wifi + bt`, once the wait for a fix is over.
#[must_use]
pub fn scan_shown(view: &View) -> String {
    match view.link.host {
        HostShown::None if view.awaiting_fix => "scan waits for a GPS fix".to_owned(),
        HostShown::None if view.scans_bluetooth => "scan wifi + bt".to_owned(),
        HostShown::None => "scan wifi".to_owned(),
        HostShown::Usb { .. } | HostShown::Bluetooth { .. } => scan(&view.fleet.scan),
    }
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

/// What an operator calls a source beside the nodes: the receiver and its radio, never the
/// interface it names itself by.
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

/// A source whose radio is switched off.
const SOURCE_RADIO_OFF: &str = "radio off";
/// A source that was denied.
const SOURCE_REFUSED: &str = "not allowed";
/// A source on a host with no such radio.
const SOURCE_NO_RADIO: &str = "no radio";
/// A source that records, and hears no 6 GHz.
const SOURCE_SIX_GHZ_OFF: &str = "6 GHz off";

/// A source on the Pager: its name, then its sightings while it runs, else why it has none:
/// `Pager Wi-Fi 1,204`, `Pager Bluetooth not allowed`. One with its 6 GHz off says both:
/// `Pager Wi-Fi 1,204, 6 GHz off`.
#[must_use]
pub fn source_line(source: &SourceRow) -> String {
    let name = source_name(source.kind, source.radio);
    let state = match source.state {
        SourceState::Running => thousands(source.recorded),
        SourceState::SixGhzOff => {
            format!("{}, {SOURCE_SIX_GHZ_OFF}", thousands(source.recorded))
        }
        SourceState::Waiting => "waiting".to_owned(),
        SourceState::Silent => "not answering".to_owned(),
        SourceState::RadioOff => SOURCE_RADIO_OFF.to_owned(),
        SourceState::Refused => SOURCE_REFUSED.to_owned(),
        SourceState::Absent => SOURCE_NO_RADIO.to_owned(),
        SourceState::Off => "off".to_owned(),
    };
    format!("{name} {state}")
}

/// What a source beside the nodes recorded in a capture that has stopped, and whether the capture
/// ended with it kept from scanning, or with its 6 GHz off, which the line then says:
/// `Pager Wi-Fi 1,204 sightings`, `Pager Wi-Fi 0 sightings, not allowed`.
#[must_use]
pub fn source_total(source: &SourceRow) -> (String, bool) {
    let plural = if source.recorded == 1 { "" } else { "s" };
    let name = source_name(source.kind, source.radio);
    let count = format!("{name} {} sighting{plural}", thousands(source.recorded));
    let why = match source.state {
        SourceState::RadioOff => SOURCE_RADIO_OFF,
        SourceState::Refused => SOURCE_REFUSED,
        SourceState::Absent => SOURCE_NO_RADIO,
        SourceState::SixGhzOff => SOURCE_SIX_GHZ_OFF,
        SourceState::Running | SourceState::Waiting | SourceState::Silent | SourceState::Off => {
            return (count, false);
        }
    };
    (format!("{count}, {why}"), true)
}

/// How long a capture ran, `seconds`, as `h:mm:ss`: `0:42:17`, `100:00:00`.
#[must_use]
pub fn elapsed(seconds: u64) -> String {
    format!("{}:{:02}:{:02}", seconds / 3_600, seconds / 60 % 60, seconds % 60)
}

/// Which receiver it is, after what it does: ` on device`, ` on /dev/ttyUSB0`, or nothing before a
/// search settles.
fn on(port: &ReceiverPort) -> String {
    match port {
        ReceiverPort::Bridge => " on device".to_owned(),
        ReceiverPort::Host { port, .. } => format!(" on {port}"),
        ReceiverPort::Unsettled => String::new(),
    }
}

/// What the receiver does for the capture's positions: `gps ok, 9 sats on device`, or why not.
#[must_use]
pub fn receiver_summary(receiver: &ReceiverView) -> String {
    let on = on(&receiver.port);
    match &receiver.summary {
        // `wartui_core::gps` logs the reason as it fails.
        ReceiverSummary::Failed { reason: _ } => GPS_UNREADABLE.to_owned(),
        ReceiverSummary::Positioning { satellites: Some(n) } => format!("gps ok, {n} sats{on}"),
        ReceiverSummary::Positioning { satellites: None } => format!("gps ok{on}"),
        ReceiverSummary::Connecting => "gps connecting".to_owned(),
        ReceiverSummary::Scanning { port, baud } => format!("gps scanning {port} @{baud}"),
        ReceiverSummary::Searching => format!("gps searching{on}"),
        ReceiverSummary::StaleFix => "gps fix is stale".to_owned(),
        ReceiverSummary::NoReceiver => "gps no receiver".to_owned(),
    }
}

/// What the receiver reports, or `off` with none read.
#[must_use]
pub fn receiver_status(receiver: Option<&ReceiverView>) -> String {
    receiver.map_or_else(|| "off".to_owned(), |receiver| status_of(receiver, ""))
}

/// [`receiver_status`] with the receiver named where it reports a fix or looks for one: `3D fix on
/// /dev/ttyUSB0`.
#[must_use]
pub fn receiver_status_on(receiver: Option<&ReceiverView>) -> String {
    receiver.map_or_else(|| "off".to_owned(), |receiver| status_of(receiver, &on(&receiver.port)))
}

/// Where the receiver is read: `port device`, or `port /dev/ttyUSB0 @ 115200`.
#[must_use]
pub fn receiver_port(receiver: Option<&ReceiverView>) -> String {
    match receiver.map(|receiver| &receiver.port) {
        Some(ReceiverPort::Bridge) => "port device".to_owned(),
        Some(ReceiverPort::Host { port, baud }) => format!("port {port} @ {baud}"),
        Some(ReceiverPort::Unsettled) | None => format!("port {NONE}"),
    }
}

/// The receiver's fix rate: `rate 5 Hz`, `rate 1 Hz, asked 5 Hz` once it has run short of the
/// rate it was set to, or `rate -` before two fixes and with no receiver read.
#[must_use]
pub fn receiver_rate(rate: Option<RateShown>) -> String {
    match rate {
        Some(RateShown { measured: Some(hz), asked: Some(asked) }) => {
            format!("rate {hz} Hz, asked {asked} Hz")
        }
        Some(RateShown { measured: Some(hz), asked: None }) => format!("rate {hz} Hz"),
        Some(RateShown { measured: None, .. }) | None => format!("rate {NONE}"),
    }
}

/// What `receiver` reports, with `on` after its fix.
fn status_of(receiver: &ReceiverView, on: &str) -> String {
    match &receiver.status {
        ReceiverStatus::Connecting => "connecting".to_owned(),
        ReceiverStatus::Scanning { port, baud } => format!("looking on {port} @{baud}"),
        ReceiverStatus::NoReceiver => "no receiver found".to_owned(),
        ReceiverStatus::Failed { reason: _ } => "failed".to_owned(),
        ReceiverStatus::Reading { fix: shown, silent_secs: Some(secs) } => {
            format!("{}{on}, silent {secs} s", fix(*shown))
        }
        ReceiverStatus::Reading { fix: shown, silent_secs: None } => format!("{}{on}", fix(*shown)),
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

/// A constellation in three letters.
#[must_use]
pub const fn system(system: Constellation) -> &'static str {
    match system {
        Constellation::Gps => "GPS",
        Constellation::Glonass => "GLO",
        Constellation::Galileo => "GAL",
        Constellation::BeiDou => "BDS",
        Constellation::Qzss => "QZS",
        Constellation::NavIc => "IRN",
    }
}

/// A fault, most of it as the terminal's fault box words it. Each leads with what to do or what
/// broke, so a line cut at the screen's edge keeps that.
#[must_use]
pub fn fault(fault: &Fault) -> String {
    let text = match fault {
        Fault::BridgeIncompatible { bridge, host, standing } => {
            incompatible(*bridge, *host, *standing)
        }
        Fault::LinkDown(link) => {
            let named = bluetooth::link_fault(link.kind, &link.detail);
            format!("link down: {}", named.as_deref().unwrap_or_else(|| unnamed(&link.detail)))
        }
        Fault::WriteFailed { rows, failure } => {
            let what = match failure {
                WriteFailure::Full => "disk full",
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
                    format!("gps: {rejected} unreadable lines and no fix - wrong baud rate?")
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
            format!("{} frames from an older firmware - update", thousands(*frames))
        }
        Fault::BridgeDropped { frames } => format!("device dropped {}", thousands(*frames)),
        Fault::BridgeRestarted { cause } => restart(*cause).to_owned(),
        Fault::FanStopped { duty_pct } => {
            format!("fan stopped at {duty_pct}%: unplugged or stalled")
        }
        Fault::NodeRestarted { node, cause, times } => {
            let times = if *times > 1 { format!(" (x{times})") } else { String::new() };
            format!("{node} restarted: {cause}{times}")
        }
        Fault::StillDeaf { node, channels, recalibrated: true } => format!(
            "{node} still deaf on {} after recalibrating: power-cycle it from its node screen",
            listed_channels(channels)
        ),
        Fault::StillDeaf { node, channels, recalibrated: false } => format!(
            "{node} deaf on {}: power-cycle it from its node screen",
            listed_channels(channels)
        ),
    };
    ascii(&text)
}

/// A device restart's cause.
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

/// A device that shares only the frozen core with this build, and the fix, first: the device's
/// firmware is updated from a desktop, since the Pager carries none.
#[must_use]
pub fn incompatible(bridge: Version, host: Version, standing: Standing) -> String {
    match standing {
        Standing::Apart { older: End::Bridge } => format!(
            "run wartui update-device on a desktop: device firmware {bridge} is older than \
             wartui {host}"
        ),
        Standing::Apart { older: End::Host } => {
            format!("update wartui-pager: device firmware {bridge} is newer than wartui {host}")
        }
        // The last two are never incompatible, and read as a build this one cannot read.
        Standing::OtherBuild | Standing::Same | Standing::Fewer { .. } => format!(
            "run wartui update-device on a desktop: device firmware {bridge} and wartui \
             {host} are different builds"
        ),
    }
}

/// A note, as the terminal's footer words it.
#[must_use]
pub fn note(note: &Note) -> String {
    let text = match note {
        Note::LowSpace { free, reserve } => {
            format!("disk {} free: the capture stops at {}", space(*free), space(*reserve))
        }
        Note::BufferFull { wifi, bluetooth } => {
            let figures: Vec<String> = [("wifi", *wifi), ("ble", *bluetooth)]
                .into_iter()
                .filter(|(_, n)| *n > 0)
                .map(|(kind, n)| format!("{kind} {}", thousands(n)))
                .collect();
            format!("buffer full {}", figures.join("  "))
        }
        Note::UsbHoldsBridge => {
            format!("link down: {USB_TOOK_DEVICE}; back {HOST_SILENCE_SECS} s after USB stops")
        }
        Note::WaitingOnPairing { notice } | Note::WaitingOnReady { notice } => notice.clone(),
        Note::BridgeMinorApart { bridge, host, older: End::Bridge } => {
            format!("update-device: device {bridge} is older than wartui {host}")
        }
        Note::BridgeMinorApart { bridge, host, older: End::Host } => {
            format!("update wartui-pager: device {bridge} is newer than wartui {host}")
        }
        Note::DeafRecalibrated { node, channels } => {
            format!("{node} was deaf on {}; recalibrated", listed_channels(channels))
        }
    };
    ascii(&text)
}

/// `bytes` of disk space as `812 MB`, rounded down, so a figure just under the reserve never reads
/// as the reserve.
fn space(bytes: u64) -> String {
    format!("{} MB", whole_mib(bytes))
}

/// Why a capture ended itself, for the Summary screen.
#[must_use]
pub fn capture_stopped(reason: StopReason) -> String {
    match reason {
        StopReason::LowSpace { free } => {
            format!("stopped: disk nearly full, {} free", space(free))
        }
        StopReason::DiskFull => "stopped: disk full".to_owned(),
    }
}

/// Why no capture starts with `free` bytes left.
#[must_use]
pub fn no_space(free: u64) -> String {
    format!("not enough space: {} free, a capture needs {} to start", space(free), space(RESERVE))
}

/// Why a capture with no device does not start: it has nothing to hear `missing` with. Names the
/// Settings row to turn on, as the row is labeled.
#[must_use]
pub const fn no_source(missing: MissingSource) -> &'static str {
    match missing {
        MissingSource::WifiOrCell => {
            "no device, and the Pager's own Wi-Fi scan is off: turn on Pager Wi-Fi in Settings"
        }
        MissingSource::Bluetooth => {
            "no device, and the Pager's own Bluetooth scan is off: turn on Pager Bluetooth in \
             Settings"
        }
    }
}

/// [`no_source`] when a WiFi + BT start lacks both.
pub const NO_SOURCES: &str = "no device, and the Pager's own scans are off: turn on Pager Wi-Fi \
    and Pager Bluetooth in Settings";

/// The notice when the engine takes no command: its queue is full, or it has stopped.
pub const ENGINE_BUSY: &str = "the engine is not accepting commands";

/// The notice when a power-cycle is asked for with the link down. The transport holds commands
/// while it reconnects, so one sent now would cut the node whenever the device comes back.
pub const NOT_CONNECTED: &str = "the device is not connected, so it cannot switch node power";

/// The note under the rows of Settings opened from Home, which shows only the Pager's own.
pub const DEVICE_SETTINGS_ELSEWHERE: &str =
    "The device's settings are in a running capture's menu.";

/// The last row of Settings opened from Home, which opens the licenses page.
pub const LICENSES_ROW: &str = "Open-source licenses";

/// Settings' hint with the cursor on the licenses row, which changes nothing.
pub const LICENSES_ROW_HINT: &str = "B cancel  A open  up/down row";

/// The licenses page's title.
pub const LICENSES_TITLE: &str = "Open-source licenses";

/// The licenses page's hint.
pub const LICENSES_HINT: &str = "B or A back  up/down line  left/right page";

/// The licenses page's line when the payload's licenses file cannot be read. Why goes to the log.
pub const LICENSES_UNREAD: &str =
    "The licenses file is missing from the payload. Install the payload again.";

/// Either Settings' notice once its rows are applied and saved.
pub const SETTINGS_SAVED: &str = "settings applied and saved";

/// Either Settings' notice once its rows are applied and the save failed.
pub const SETTINGS_NOT_SAVED: &str = "settings applied, not saved";

/// What an apply that turns wardrive esp on adds to its notice: what the service costs.
pub const WARDRIVE_ESP_OPEN: &str = "; open to any phone in range";

/// Either Settings' notice once its rows are applied: whether the save landed, and with
/// `esp_opened`, an apply that turned wardrive esp on, what that costs.
#[must_use]
pub fn settings_notice(saved: bool, esp_opened: bool) -> String {
    let mut line = (if saved { SETTINGS_SAVED } else { SETTINGS_NOT_SAVED }).to_owned();
    if esp_opened {
        line.push_str(WARDRIVE_ESP_OPEN);
    }
    line
}

/// A Home item, the link one showing `link` and Start the scan mode, `bluetooth` adding Bluetooth
/// to WiFi.
#[must_use]
pub const fn home_item(item: HomeItem, link: HomeLink, bluetooth: bool) -> &'static str {
    match (item, link) {
        (HomeItem::Link, HomeLink::Usb) => "Link  < USB >",
        (HomeItem::Link, HomeLink::Bluetooth) => "Link  < Bluetooth >",
        (HomeItem::Link, HomeLink::None) => "Link  < None >",
        (HomeItem::Pair, _) => "Pair device",
        (HomeItem::Start, _) if bluetooth => "Start  < WiFi + BT >",
        (HomeItem::Start, _) => "Start  < WiFi >",
        (HomeItem::Map, _) => "Map",
        (HomeItem::Captures, _) => "Captures",
        (HomeItem::Settings, _) => "Settings",
        (HomeItem::Exit, _) => "Exit",
    }
}

/// Home's title, and that of its notice's own page.
pub const HOME_TITLE: &str = "wartui";
/// Home's hint.
pub const HOME_HINT: &str = "A pick  up/down move";
/// Home's hint on the link's row.
pub const HOME_LINK_HINT: &str = "A or left/right change  up/down move";
/// Home's hint on Start's row.
pub const HOME_START_HINT: &str = "A start  up/down move  left/right mode";

/// The Connecting screen's line over USB while no device has answered.
pub const CONNECTING: &str = "looking for the device on USB...";

/// The Connecting screen's line when no CH343 is attached. The transport's own text names a
/// desktop flag and a README; the Pager operator has a cable to check. DATA is the enclosure's
/// label on the CH343's USB-C port.
pub const NO_BRIDGE: &str =
    "no wartui device on the USB-A port: check its cable goes to the board's DATA port";

/// Why the link is down when a port opened and nothing on it answered as a device.
pub const NO_ANSWER: &str = "the device did not answer; if it stays silent, power-cycle it";

/// Why the link is down when the OS refused the device's port.
pub const USB_REFUSED: &str =
    "the device's USB port was refused: unplug its cable and plug it back in";

/// Why the link is down when the Pager's USB serial ports could not be listed.
pub const USB_NOT_LISTED: &str =
    "the Pager's USB ports could not be read: unplug the device and plug it back in";

/// Why the link is down or did not open, when the transport's words are a desktop's.
pub const CANNOT_CONNECT: &str = "could not connect to the device";

/// Why the simulator's capture did not start.
pub const NOT_SIMULATED: &str = "could not start the simulator";

/// Why a capture did not start when its file, or the loot it goes in, could not be made.
pub const CAPTURE_NOT_CREATED: &str = "could not create the capture file";

/// The Captures screen's title, and the reading screen's.
pub const CAPTURES_TITLE: &str = "Captures";

/// The reading screen's line while the captures are read.
pub const CAPTURES_READING: &str = "reading the captures...";

/// The reading screen's buttons.
pub const CAPTURES_READING_HINT: &str = "B back";

/// Why Captures did not open, or did not open again after a delete.
pub const CAPTURES_UNREAD: &str = "could not read the captures";

/// Why a delete said nothing of what it removed: its thread ended without a result.
pub const DELETE_STOPPED: &str = "the delete stopped unexpectedly";

/// A GPS receiver the Pager cannot read, as a fault and as the header says it. Only the Pager's
/// own reader raises it, never the device's receiver, so it names the Pager.
pub const GPS_UNREADABLE: &str = "the Pager's gps unreadable";

/// The transport's `reason` for a failure it names no cause for, in the Pager's words, or as it is
/// when the Pager has none:
///
/// - No device found is [`NO_BRIDGE`], and a silent one [`NO_ANSWER`]: the transport's text names
///   a flag and a command the Pager lacks. A sweep's reason joins several boards' reasons, so a
///   silent one is found by the words each shares.
/// - A port the OS refused is [`USB_REFUSED`], since the transport's fix is `sudo`.
/// - A port list the OS would not give is [`USB_NOT_LISTED`]: the transport's names a PC.
/// - Any other line that names a desktop's remedy is [`CANNOT_CONNECT`]
///   (`reasons::desktop_words_in`).
///
/// The radio's lines are [`bluetooth`]'s, by the cause each stands for.
#[must_use]
pub fn unnamed(reason: &str) -> &str {
    if reason == TransportError::NoBridgeFound.to_string() {
        NO_BRIDGE
    } else if reason.contains(ANSWERED) {
        NO_ANSWER
    } else if reason.starts_with(NOT_OPENED) && reason.ends_with(PORT_FORBIDDEN) {
        USB_REFUSED
    } else if reason == reasons::LIST_FAILED {
        USB_NOT_LISTED
    } else if reasons::desktop_words_in(reason).is_some() {
        CANNOT_CONNECT
    } else {
        reason
    }
}

/// Why the wait for the device's `Ready` ended without it, for the Connecting screen. A cause only
/// a Bluetooth link has is worded for one.
#[must_use]
pub fn not_ready(why: &NotReady) -> String {
    let text = match why {
        NotReady::Down { reason, cause } | NotReady::Retried { reason, cause } => {
            bluetooth::not_ready(*cause, reason).unwrap_or_else(|| unnamed(reason).to_owned())
        }
        NotReady::Closed => "the link closed".to_owned(),
        NotReady::SilentAfterPairing => "the device did not answer".to_owned(),
        NotReady::PairingRanOut => "the pairing wait ran out".to_owned(),
        NotReady::Incompatible(core) => incompatible(core.version, BRIDGE_VERSION, core.standing),
    };
    ascii(&text)
}

/// The `screen` row's label.
pub const SCREEN_ROW: &str = "screen";

/// The `territories` row's label.
pub const TERRITORIES_ROW: &str = "territories";

/// Whether the map shows territories, as the `territories` row says it.
#[must_use]
pub const fn territories(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The `streets` row's label.
pub const STREETS_ROW: &str = "streets";

/// Whether the map draws streets, as the `streets` row and its notice say it.
#[must_use]
pub const fn streets(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The `map refresh` row's label: how often the map redraws, at most, as the position moves.
pub const MAP_REFRESH_ROW: &str = "map refresh";

/// How often the map redraws as the position moves, as the `map refresh` row says it.
#[must_use]
pub const fn map_refresh(rate: PagerMapRefresh) -> &'static str {
    match rate {
        PagerMapRefresh::One => "1 a second",
        PagerMapRefresh::Two => "2 a second",
        PagerMapRefresh::Four => "4 a second",
    }
}

/// The `saved streets` row's label: how much of the streets the map has shown stays saved.
pub const SAVED_STREETS_ROW: &str = "saved streets";

/// How much of the streets the map has shown stays saved, as the `saved streets` row says it.
#[must_use]
pub const fn saved_streets(size: PagerSavedStreets) -> &'static str {
    match size {
        PagerSavedStreets::Mb50 => "50 MB",
        PagerSavedStreets::Mb100 => "100 MB",
        PagerSavedStreets::Mb200 => "200 MB",
    }
}

/// What the Pager's screen does, as the `screen` row and its notice say it.
#[must_use]
pub const fn pager_screen(screen: PagerScreen) -> &'static str {
    match screen {
        PagerScreen::Normal => "normal",
        PagerScreen::AwakeDimmed => "awake, dimmed",
        PagerScreen::AwakeFull => "awake, full",
    }
}

/// The `offline radius` row's label: how far a keep for offline reaches.
pub const KEEP_RADIUS_ROW: &str = "offline radius";

/// How far a keep for offline reaches, as the `offline radius` row and the Keep page say it.
#[must_use]
pub const fn keep_radius(radius: PagerKeepRadius) -> &'static str {
    match radius {
        PagerKeepRadius::Small => "80 km (50 mi)",
        PagerKeepRadius::Medium => "160 km (100 mi)",
        PagerKeepRadius::Large => "400 km (250 mi)",
    }
}

/// The `Pager Wi-Fi` row's label: what a capture takes from the Pager's own Wi-Fi radio.
pub const WIFI_ROW: &str = "Pager Wi-Fi";

/// What a capture takes from the Pager's own Wi-Fi radio, as the `Pager Wi-Fi` row says it.
#[must_use]
pub const fn wifi_mode(mode: PagerWifiMode) -> &'static str {
    match mode {
        PagerWifiMode::Off => "off",
        PagerWifiMode::AllChannels => "all channels",
        PagerWifiMode::PreferSixGhz => "prefer 6 GHz",
    }
}

/// The `Pager Bluetooth` row's label: whether the Pager's own Bluetooth takes a WiFi + BT
/// capture's Bluetooth.
pub const BLUETOOTH_ROW: &str = "Pager Bluetooth";

/// A switch's value, as a row says it.
#[must_use]
pub const fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// A shared settings row's label.
#[must_use]
pub const fn row(row: Row) -> &'static str {
    match row {
        Row::Pool => "channels",
        Row::Planner => "scan plan",
        Row::SparseNodes => "sparse nodes",
        Row::Fan => "fan",
        Row::WardriveEsp => "wardrive esp",
        Row::RememberBridge => "remember device",
        Row::WaitForFix => "wait for gps",
        Row::GpsRate => "gps update rate",
        Row::SdLog => "sd debug log",
        Row::SdSpeed => "sd speed",
    }
}

/// A shared settings row's value, or `None` while the row is locked.
#[must_use]
pub fn row_value(form: &Form, row: Row) -> Option<String> {
    let switch = |on: bool| on_off(on).to_owned();
    match row {
        Row::Pool => form.pool().map(|pool| pool.to_string()),
        Row::Planner => form.planner().map(|settings| settings.planner.to_string()),
        Row::SparseNodes => form
            .planner()
            .filter(|settings| settings.planner == wartui_proto::plan::Planner::Weighted)
            .map(|settings| settings.sparse_nodes.to_string()),
        Row::Fan => form.fan().map(|duty| duty.to_string()),
        Row::WardriveEsp => form.wardrive_esp().map(switch),
        Row::RememberBridge => Some(switch(form.remember_bridge())),
        Row::WaitForFix => Some(switch(form.wait_for_fix())),
        Row::GpsRate => Some(format!("{} Hz", form.gps_rate())),
        Row::SdLog => form.sd_log().map(switch),
        Row::SdSpeed => form.sd_speed().map(|speed| speed.to_string()),
    }
}

/// A lock as a row shows it, in place of the value.
#[must_use]
pub const fn lock(lock: Lock) -> &'static str {
    match lock {
        Lock::NoBridge => "no device",
        Lock::NoFan => "no fan",
        Lock::EvenDeal => "even plan",
        Lock::NoSlot => "no slot",
    }
}

/// The Summary screen's title.
pub const SUMMARY_TITLE: &str = "Capture stopped";

/// The Summary screen's hint.
pub const SUMMARY_HINT: &str = "B home  A upload";

/// The Summary screen's line for a port still held after the stop.
#[must_use]
pub fn held_port(path: &str) -> String {
    ascii(&format!("{path} has not closed; unplug and replug the device's USB cable"))
}

/// The Captures row that deletes every capture's DB.
pub const DELETE_DBS: &str = "Delete DBs";
/// The Captures row that deletes every export.
pub const DELETE_EXPORTS: &str = "Delete exports";
/// The Captures row that deletes both.
pub const DELETE_BOTH: &str = "Delete all DBs + exports";
/// The notice when B leaves a delete's confirm.
pub const NOT_DELETED: &str = "not deleted";
/// The notice when "Delete DBs" finds no capture.
pub const NO_CAPTURES_TO_DELETE: &str = "no captures to delete";
/// The notice when a delete is asked while an upload, which reads the captures, is under way.
pub const DELETE_UPLOADING: &str = "an upload is running: nothing deleted";
/// The body of both confirms that delete every export.
pub const ALL_EXPORTS_WARNING: &str = "This deletes ALL previous exports, even those whose DB is already gone. This cannot be undone.";
/// A delete confirm's hint.
pub const DELETE_HINT: &str = "B cancel  A delete";
/// The hint of a delete confirm that asks whether a capture's export goes too.
pub const DELETE_CHOICE_HINT: &str = "B cancel  A delete  up/down move";
/// A single capture's delete confirm's title.
pub const DELETE_ONE_TITLE: &str = "Delete this capture?";
/// Its items when the capture has an export, in order.
pub const DELETE_ONE_ITEMS: [&str; 2] = ["Delete DB only", "Delete DB and its export"];
/// "Delete DBs"' body.
pub const DELETE_DBS_BODY: &str = "Their exports stay. This cannot be undone.";
/// "Delete exports"' title.
pub const DELETE_EXPORTS_TITLE: &str = "Delete ALL exports?";

/// `n` and `noun`, plural but for one: `1 capture`, `7 captures`.
fn counted(n: usize, noun: &str) -> String {
    if n == 1 { format!("1 {noun}") } else { format!("{n} {noun}s") }
}

/// A single capture's delete confirm's body: its date and size, then, when it has an export, how
/// many files that is, else that a delete is for good.
#[must_use]
pub fn delete_one(row: &CaptureRow) -> String {
    let what = format!("{}, {}.", row_date(row), size(row.bytes));
    match row.exports.len() {
        0 => format!("{what} This cannot be undone."),
        n => format!("{what} It has an export ({}).", counted(n, "file")),
    }
}

/// "Delete DBs"' title, for `n` captures: `Delete 7 DBs?`.
#[must_use]
pub fn delete_dbs_title(n: usize) -> String {
    format!("Delete {}?", counted(n, "DB"))
}

/// "Delete all DBs + exports"' title, for `n` captures: `Delete all 7 DBs and ALL exports?`.
#[must_use]
pub fn delete_both_title(n: usize) -> String {
    format!("Delete all {} and ALL exports?", counted(n, "DB"))
}

/// What a delete removed: `deleted 7 captures, 4 exports`, `nothing to delete`, or with a
/// failure, `deleted 5 of 7 captures: <file> was not deleted`, naming the first. The caller logs
/// each failure's error.
#[must_use]
pub fn deleted(deleted: &Deleted) -> String {
    let failed = |is: fn(&Path) -> bool| deleted.failures.iter().filter(|(p, _)| is(p)).count();
    let captures_failed = failed(|path| path.extension().is_some_and(|ext| ext == "db"));
    let exports_failed = failed(|path| path.to_string_lossy().ends_with(".csv.gz"));
    let part = |done: usize, failed: usize, noun: &str| match (done + failed, failed) {
        (0, _) => None,
        (_, 0) => Some(counted(done, noun)),
        (of, _) => Some(format!("{done} of {}", counted(of, noun))),
    };
    let parts: Vec<String> = [
        part(deleted.captures, captures_failed, "capture"),
        part(deleted.exports, exports_failed, "export"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        // Only the loot itself, unreadable, can fail with nothing counted.
        let none = if deleted.failures.is_empty() {
            "nothing to delete".to_owned()
        } else {
            format!("nothing deleted: {CAPTURES_UNREAD}")
        };
        return none;
    }
    let mut text = format!("deleted {}", parts.join(", "));
    if let Some((path, _)) = deleted.failures.first() {
        let _ = write!(text, ": {} was not deleted", file_name(path));
    }
    ascii(&text)
}

/// The Map's top line on the live map and Home's, moved off the position.
pub const MAP_RECENTER: &str = "A: re-center";
/// The Map's top line on the live map before the first position.
pub const MAP_NO_POSITION: &str = "no position yet";
/// The Map's top line on a finished capture's map, moved off the whole trail.
pub const MAP_WHOLE_TRAIL: &str = "A: whole trail";
/// Map on Home's top line while no receiver is found on the USB-A port.
pub const MAP_PLUG_RECEIVER: &str = "plug a gps receiver into the USB-A port";
/// The Map's top line when its capture cannot be read, in the Captures row's term.
pub const MAP_UNREADABLE: &str = "this capture is unreadable";
/// The Map's top line on a finished capture with no positioned row.
pub const MAP_NO_POSITIONS: &str = "no positions in this capture";

/// The streets' attribution, which their data's license asks for wherever they are drawn. The
/// atlas has no `©`, so it is drawn `(c)` ([`ascii`]).
pub const MAP_ATTRIBUTION: &str = "© OpenStreetMap";

/// The Save for offline page's title.
pub const KEEP_TITLE: &str = "Save for offline";
/// The Keep page's hint with something to keep. Right opens Saved areas.
pub const KEEP_HINT: &str = "B back  A save  > areas";
/// The Keep page's hint once a keep ended kept or at the byte cap: A goes back, as B does.
pub const KEEP_OK_HINT: &str = "B back  A ok  > areas";
/// The Keep page's hint while a keep runs.
pub const KEEP_CANCEL_HINT: &str = "B back  A cancel  > areas";
/// The Keep page's hint with nothing to keep: the streets and territories off, no key, or no room.
pub const KEEP_NOTHING_HINT: &str = "B back  > areas";
/// The Map's bottom line once a held A found no center to keep around.
pub const KEEP_NO_POSITION: &str = "no position, so nothing to save";
/// The Keep page's line on what is kept, with nothing kept.
pub const KEEP_NOTHING_KEPT: &str = "saved now: nothing";
/// The Keep page's line on what a keep here does, when it adds an area.
pub const KEEP_ADDS: &str = "saving here adds an area";

/// The Saved areas page's title.
pub const AREAS_TITLE: &str = "Saved areas";
/// The Saved areas page with none kept.
pub const AREAS_NONE: &str = "no areas saved";
/// The Saved areas page until the loop has read the areas.
pub const AREAS_READING: &str = "reading the areas...";
/// The Saved areas page's hint with areas to remove.
pub const AREAS_HINT: &str = "B back  A remove  up/down move";
/// The Saved areas page's hint while a keep runs, with none kept, or before the areas are read:
/// nothing to remove.
pub const AREAS_BACK_HINT: &str = "B back";
/// The Saved areas page's line while a keep runs: removal waits for its end.
pub const AREAS_KEEP_RUNS: &str = "an area can be removed once the download ends";
/// The Saved areas page's confirm's title.
pub const AREA_REMOVE_TITLE: &str = "Remove this area?";
/// The Saved areas page's confirm's hint.
pub const AREA_REMOVE_HINT: &str = "B back  A remove";
/// The Saved areas page's line when a removal failed. The loop logs the error's kind.
pub const AREA_NOT_REMOVED: &str = "area not removed; try again";
/// The Saved areas page's line when a removal's thread ended before it reported.
pub const AREA_REMOVE_STOPPED: &str = "removing the area stopped unexpectedly; try again";

/// The Keep page's line on the area: `within 80 km (50 mi) of the map's center`.
#[must_use]
pub fn keep_area(radius: PagerKeepRadius) -> String {
    format!("within {} of the map's center", keep_radius(radius))
}

/// The Keep page's line on the streets, given `size`, the view zooms and the tiles
/// (`crate::keep::streets_size`), and `due` once read: the tiles to fetch, those with no fresh copy,
/// and the tiles the area a keep here replaces lacks fresh. `streets: zoom 9-14, 2,480 tiles to
/// fetch`, `zoom 9-14, 12 of 2,480 to fetch`, `0 of 2,480 to fetch` with the rest held elsewhere,
/// `zoom 9-14, 2,480 tiles, up to date` with the area near here whole, or `zoom 9-14, 2,480 tiles`
/// before the read. Or why none are kept. Each fits one page line at 3,000 tiles.
#[must_use]
pub fn keep_streets(
    on: bool,
    size: Option<(std::ops::RangeInclusive<u8>, u32)>,
    due: Option<(u32, u32)>,
) -> String {
    let Some((zooms, tiles)) = size.filter(|_| on) else {
        let why = if on { "none to save here" } else { "off in Settings" };
        return format!("streets: {why}");
    };
    let (low, top) = (zooms.start(), zooms.end());
    let tiles_said = tiles_worded(tiles);
    match due {
        None => format!("streets: zoom {low}-{top}, {tiles_said}"),
        Some((_, 0)) => format!("streets: zoom {low}-{top}, {tiles_said}, up to date"),
        Some((fetch, _)) if fetch >= tiles => {
            format!("streets: zoom {low}-{top}, {tiles_said} to fetch")
        }
        Some((fetch, _)) => {
            let (fetch, tiles) = (thousands(u64::from(fetch)), thousands(u64::from(tiles)));
            format!("streets: zoom {low}-{top}, {fetch} of {tiles} to fetch")
        }
    }
}

/// The Keep page's line on the territories: `territories: 12 requests`, or why none are kept.
/// `survey` is `None` until the loop has read it.
#[must_use]
pub fn keep_territories(on: bool, survey: Option<&crate::keep::Survey>) -> String {
    let state = match (on, survey) {
        (false, _) => "off in Settings".to_owned(),
        (true, None) => "checking...".to_owned(),
        (true, Some(survey)) if !survey.keyed => "no WDGWars key in wartui.toml".to_owned(),
        (true, Some(survey)) => match survey.requests {
            None => "none to save here".to_owned(),
            Some(0) => "up to date".to_owned(),
            Some(1) => "1 request".to_owned(),
            Some(of) => format!("{} requests", thousands(u64::from(of))),
        },
    };
    format!("territories: {state}")
}

/// The Keep page's line on the areas kept: `saved now: 3 of 5 areas, 112.4 MB`. Each area's age
/// and size are on Saved areas ([`area_row`]).
#[must_use]
pub fn keep_held(areas: &[crate::keep::AreaNow]) -> String {
    if areas.is_empty() {
        return KEEP_NOTHING_KEPT.to_owned();
    }
    let bytes = areas.iter().map(|area| area.bytes).sum();
    let of = crate::keep::KEPT_AREAS;
    let noun = if of == 1 { "area" } else { "areas" };
    format!("saved now: {} of {of} {noun}, {}", areas.len(), megabytes(bytes))
}

/// The Keep page's line on what a keep of the streets around `center` does, given the `survey`:
/// `saving here adds an area`, `saving here replaces the area saved 3 days ago`, `5 areas saved;
/// saving here replaces the oldest, saved 12 days ago`, or with too little free space, `not enough
/// space: 280 MB free, saving needs 319 MB`. Counts and ages alone.
#[must_use]
pub fn keep_next(survey: &crate::keep::Survey, center: crate::map::World) -> String {
    use wartui_app::openfreemap::{Placement, Why};
    if let Some(free) = survey.free.filter(|_| !survey.room()) {
        // Free rounded down and the need up, so the two never read as equal.
        let need = crate::keep::ROOM_NEEDED.div_ceil(1_000_000);
        let free = thousands(free / 1_000_000);
        return format!("not enough space: {free} MB free, saving needs {} MB", thousands(need));
    }
    let placed = crate::keep::placement(&survey.areas, center);
    let age_of = |id: u64| {
        let area = survey.areas.iter().find(|area| area.id == id);
        area.map_or_else(String::new, |area| keep_age(area.age))
    };
    match placed {
        Placement::Add => KEEP_ADDS.to_owned(),
        Placement::Replace { id, why: Why::Near } => {
            format!("saving here replaces the area {}", age_of(id))
        }
        Placement::Replace { id, why: Why::Oldest } => format!(
            "{} areas saved; saving here replaces the oldest, {}",
            survey.areas.len(),
            age_of(id)
        ),
    }
}

/// One row of Saved areas, measured from `from`, the Keep page's center: `saved 3 days ago, 80 km,
/// 31.2 MB, here` when a keep at `from` would replace it, else `..., 120 km away`. The Pager's
/// scale is metric, so the radius and the distance are in whole km.
#[must_use]
pub fn area_row(area: &crate::keep::AreaNow, from: crate::map::World) -> String {
    let km = |meters: f64| thousands((meters / 1_000.0).round() as u64);
    let place = if area.near(from) {
        "here".to_owned()
    } else {
        format!("{} km away", km(area.distance_m(from)))
    };
    format!(
        "{}, {} km, {}, {place}",
        keep_age(area.age),
        km(f64::from(area.meters)),
        megabytes(area.bytes)
    )
}

/// How long ago an area was kept: `saved under an hour ago`, `saved 5 hours ago`, `saved 3 days
/// ago`.
#[must_use]
pub fn keep_age(age: std::time::Duration) -> String {
    let hours = age.as_secs() / 3_600;
    match hours {
        0 => "saved under an hour ago".to_owned(),
        1 => "saved 1 hour ago".to_owned(),
        2..48 => format!("saved {hours} hours ago"),
        _ => format!("saved {} days ago", hours / 24),
    }
}

/// A running keep, as the Map's bottom line and the Keep page say it: `saving for offline: 340 of
/// 2,480`.
#[must_use]
pub fn keep_progress(progress: crate::keep::Progress) -> String {
    use crate::keep::Part;
    let (on, of) = (thousands(u64::from(progress.on)), thousands(u64::from(progress.of)));
    match progress.part {
        Part::Starting => "saving for offline: starting".to_owned(),
        Part::Territories if progress.of == 0 => {
            "saving for offline: checking territories".to_owned()
        }
        Part::Territories => format!("saving territories: {on} of {of}"),
        Part::Streets => format!("saving for offline: {on} of {of}"),
    }
}

/// How a keep ended, as the Map's bottom line and the Keep page say it. A failure is worded by its
/// kind (`crate::keep::territory_end`); the job logs the error's own words. Each fits the Map's
/// bottom line between the scale bar and the zoom ticks, and one line of the Keep page.
#[must_use]
pub fn keep_ended(end: crate::keep::End) -> String {
    use crate::keep::{End, Site};
    match end {
        End::Kept { tiles: Some(tiles), territories: true } => {
            format!("saved for offline: {}, territories", tiles_worded(tiles))
        }
        End::Kept { tiles: Some(tiles), territories: false } => {
            format!("saved for offline: {}", tiles_worded(tiles))
        }
        End::Kept { tiles: None, .. } => "saved for offline: territories".to_owned(),
        End::Capped { tiles, of } => format!(
            "saved {} of {} tiles; stopped at {} MB",
            thousands(u64::from(tiles)),
            thousands(u64::from(of)),
            crate::keep::BYTE_CAP / 1_000_000
        ),
        End::NoRoom => "download stopped: not enough space on the Pager".to_owned(),
        End::Unreached => "download stopped: no network".to_owned(),
        End::KeyRefused => "stopped: key refused; check wartui.toml".to_owned(),
        End::Refused(Site::Territories) => "download stopped by WDGWars; try later".to_owned(),
        End::Refused(Site::Streets) => "download stopped by the map server; try later".to_owned(),
        End::Unsaved => "download not saved; check the free space".to_owned(),
        End::Stopped => "download stopped unexpectedly; try again".to_owned(),
        End::Canceled => "download canceled; saved areas unchanged".to_owned(),
    }
}

/// `1 tile`, `2,480 tiles`.
fn tiles_worded(tiles: u32) -> String {
    if tiles == 1 { "1 tile".to_owned() } else { format!("{} tiles", thousands(u64::from(tiles))) }
}

/// `bytes` in decimal megabytes to one place: `31.2 MB`.
fn megabytes(bytes: u64) -> String {
    // Exact to a byte below 2^53, far past the Pager's storage.
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// The territories' line while a fetch runs.
pub const TERRITORY_FETCHING: &str = "fetching territories";
/// The territories' line once a fetch did not reach WDGWars: the cache is drawn.
pub const TERRITORY_UNREACHED: &str = "WDGWars not reached; showing saved";
/// The territories' line once a fetch failed otherwise: the cache is drawn.
pub const TERRITORY_FAILED: &str = "territories not updated; showing saved";
/// The territories' line when the view holds more cells than a frame paints.
pub const TERRITORY_TOO_MANY: &str = "too many territories to draw; zoom in";
/// The territories' line when the screen's fetched tiles hold no cell.
pub const TERRITORY_NONE_HERE: &str = "no territories held here yet";
/// The territories' line once WDGWars refused the key.
pub const TERRITORY_KEY_REFUSED: &str = "WDGWars refused the key; check wartui.toml";

/// The Map's bottom line for the territories. A failure is worded by its kind
/// (`territory::Failure::of`); the loop logs the error's own words.
#[must_use]
pub const fn territory_line(said: crate::territory::Said) -> &'static str {
    use crate::territory::Said;
    match said {
        Said::KeyRefused => TERRITORY_KEY_REFUSED,
        Said::TooMany => TERRITORY_TOO_MANY,
        Said::Fetching => TERRITORY_FETCHING,
        Said::Unreached => TERRITORY_UNREACHED,
        Said::Failed => TERRITORY_FAILED,
        Said::NoneHere => TERRITORY_NONE_HERE,
    }
}

/// The Map's top line: why it shows nothing, or what A does while the camera is off what it
/// follows. `None` while it follows, with nothing to say.
#[must_use]
pub fn map_line(map: &crate::ui::MapScreen) -> Option<&'static str> {
    use crate::ui::{MapOf, Seen};
    use wartui_app::follow::Outcome;
    let following = map.camera.following;
    // `wartui_app::follow` logs why a capture is unreadable.
    let line = match (&map.of, map.read, map.here) {
        (MapOf::Saved { .. } | MapOf::Live, Some(Outcome::Unreadable), _) => MAP_UNREADABLE,
        (MapOf::Saved { .. }, Some(Outcome::Read { positioned: false, .. }), _) => MAP_NO_POSITIONS,
        (MapOf::Saved { .. }, _, _) if !following => MAP_WHOLE_TRAIL,
        (MapOf::Home(Seen::Absent), _, None) => MAP_PLUG_RECEIVER,
        // `wartui_core::gps` logs the reason as it fails.
        (MapOf::Home(Seen::Unreadable), _, None) => GPS_UNREADABLE,
        (MapOf::Live | MapOf::Home(Seen::Found), _, None) => MAP_NO_POSITION,
        (MapOf::Live | MapOf::Home(_), _, Some(_)) if !following => MAP_RECENTER,
        _ => return None,
    };
    Some(line)
}

/// The live map's stats bar's word for the GPS, colored by how far the position can be trusted.
pub const MAP_GPS: &str = "GPS";

/// The live map's stats bar's counts: `APs: 4812`, and `APs: 4812 BT: 637` when `bluetooth`, the
/// unique Bluetooth devices, is given.
#[must_use]
pub fn map_counts(wifi: u64, bluetooth: Option<u64>) -> String {
    let mut line = format!("APs: {}", approx(wifi));
    if let Some(bluetooth) = bluetooth {
        let _ = write!(line, " BT: {}", approx(bluetooth));
    }
    line
}

/// The scale bar's length, `meters`: `500 m`, `2 km`.
#[must_use]
pub fn scale(meters: u32) -> String {
    if meters >= 1_000 && meters.is_multiple_of(1_000) {
        format!("{} km", meters / 1_000)
    } else {
        format!("{meters} m")
    }
}

#[cfg(test)]
mod tests {
    use wartui_bridge::DisconnectCause;

    use super::*;

    #[test]
    fn scale_says_meters_under_a_kilometer_and_kilometers_from_one() {
        assert_eq!(scale(10), "10 m");
        assert_eq!(scale(500), "500 m");
        assert_eq!(scale(1_000), "1 km");
        assert_eq!(scale(200_000), "200 km");
    }

    #[test]
    fn ascii_spells_symbols_when_text_has_them() {
        assert_eq!(ascii("a…b → c — d × 2 ±1 µs"), "a...b -> c - d x 2 +/-1 us");
    }

    #[test]
    fn ascii_keeps_degree_sign_when_text_has_it() {
        assert_eq!(ascii("41 °C"), "41 °C");
    }

    #[test]
    fn ascii_replaces_control_and_other_characters_when_text_has_them() {
        assert_eq!(ascii("a\nb\u{e9}"), "a b?");
    }

    #[test]
    fn channel_list_collapses_runs_when_channels_are_adjacent_in_table() {
        assert_eq!(channel_list(&[1, 2, 3, 6, 36, 40, 44]), "1-3,6,36-44");
        assert_eq!(channel_list(&[]), "none");
    }

    #[test]
    fn not_ready_names_data_port_when_no_bridge_is_attached() {
        let reason = TransportError::NoBridgeFound.to_string();
        let line = not_ready(&NotReady::Down { reason, cause: DisconnectCause::Other });
        assert_eq!(line, NO_BRIDGE);
        assert!(line.starts_with("no wartui device on the USB-A port"), "{line}");
        assert!(!line.contains("--device"), "{line}");
    }

    #[test]
    fn not_ready_shows_plain_line_when_pager_has_no_words_of_its_own() {
        // A transport line that names no desktop remedy is the operator's text as it is.
        let reason = wartui_bridge::reasons::USB_DROPPED.to_owned();
        let retried = NotReady::Retried { reason: reason.clone(), cause: DisconnectCause::Other };
        assert_eq!(not_ready(&retried), reason);
    }

    #[test]
    fn unnamed_words_desktop_lines_when_pager_has_none_of_their_remedies() {
        let port = "/dev/ttyACM0";
        let forbidden = TransportError::Forbidden { port: port.to_owned() }.to_string();
        let ambiguous = TransportError::AmbiguousBridge { boards: port.to_owned() }.to_string();
        for (reason, said) in [
            (TransportError::NoBridgeFound.to_string(), NO_BRIDGE),
            (reasons::silent(port, 6), NO_ANSWER),
            (reasons::swept(2), NO_ANSWER),
            (forbidden, USB_REFUSED),
            (reasons::LIST_FAILED.to_owned(), USB_NOT_LISTED),
            (ambiguous, CANNOT_CONNECT),
        ] {
            assert_eq!(unnamed(&reason), said, "{reason}");
        }
        let plain = reasons::open_failed(port, true);
        assert_eq!(unnamed(&plain), plain);
    }

    #[test]
    fn host_temp_drops_tenths_when_reading_has_them() {
        assert_eq!(host_temp(56_600), "56 °C");
        assert_eq!(host_temp(56_999), "56 °C");
    }

    #[test]
    fn battery_reads_percent_when_charge_is_known() {
        assert_eq!(battery(56), "56%");
    }

    fn with(captures: usize, exports: usize, failed: &[&str]) -> Deleted {
        let failures = failed
            .iter()
            .map(|name| {
                let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
                (std::path::PathBuf::from("/root/loot/wartui").join(name), error)
            })
            .collect();
        Deleted { captures, exports, failures }
    }

    #[test]
    fn deleted_counts_captures_and_exports_when_all_went() {
        assert_eq!(deleted(&with(1, 0, &[])), "deleted 1 capture");
        assert_eq!(deleted(&with(7, 0, &[])), "deleted 7 captures");
        assert_eq!(deleted(&with(0, 4, &[])), "deleted 4 exports");
        assert_eq!(deleted(&with(7, 4, &[])), "deleted 7 captures, 4 exports");
    }

    #[test]
    fn deleted_says_nothing_to_delete_when_nothing_was_there() {
        assert_eq!(deleted(&with(0, 0, &[])), "nothing to delete");
    }

    #[test]
    fn deleted_names_first_failure_when_a_file_stayed() {
        let failed = ["wartui-2026-12-05-14-30-07.db", "wartui-2026-12-04-09-00-00.db"];
        let text = deleted(&with(5, 0, &failed));
        assert_eq!(text, "deleted 5 of 7 captures: wartui-2026-12-05-14-30-07.db was not deleted");
        let text = deleted(&with(0, 2, &["wartui-2026-12-05-14-30-07-2.csv.gz"]));
        assert_eq!(
            text,
            "deleted 2 of 3 exports: wartui-2026-12-05-14-30-07-2.csv.gz was not deleted"
        );
    }

    #[test]
    fn deleted_leaves_out_error_when_failure_is_in_os_words() {
        let path = std::path::PathBuf::from("/root/loot/wartui/wartui-2026-12-05-14-30-07.db");
        let error = std::io::Error::other("GATT status 257 CCCD D-Bus (os error 16)");
        let text = deleted(&Deleted { captures: 1, exports: 0, failures: vec![(path, error)] });
        assert_eq!(text, "deleted 1 of 2 captures: wartui-2026-12-05-14-30-07.db was not deleted");
    }

    #[test]
    fn deleted_says_captures_unread_when_loot_could_not_be_read() {
        let error = std::io::Error::from_raw_os_error(13);
        let failures = vec![(std::path::PathBuf::from("/root/loot/wartui"), error)];
        let text = deleted(&Deleted { captures: 0, exports: 0, failures });
        assert_eq!(text, "nothing deleted: could not read the captures");
    }

    #[test]
    fn deleted_counts_capture_when_only_its_wal_stayed() {
        let text = deleted(&with(1, 0, &["wartui-2026-12-05-14-30-07.db-wal"]));
        assert_eq!(text, "deleted 1 capture: wartui-2026-12-05-14-30-07.db-wal was not deleted");
    }
}
