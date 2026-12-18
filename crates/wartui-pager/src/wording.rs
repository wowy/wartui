//! The Pager's wording, in the terminal view's terms, so an operator who knows one reads the other.
//! `wartui_app::view` decides what to say; this only words it.
//!
//! | Term | Meaning |
//! |---|---|
//! | `alive` | a node heartbeats and holds its share |
//! | `starting` | a node first heard under two heartbeats ago |
//! | `stale` | heartbeats have stopped, or the node is not yet drivable: no share |
//! | `not found` | the device's `Status` shows the node's slot absent |
//! | `no heartbeat` | sightings arrive and no heartbeat has |
//! | `needs update` | the node runs an older major or minor |
//! | `newer firmware` | the node runs a newer major or minor: update wartui |
//! | `rebooted xN` | the node restarted under the capture |
//! | `buffer full` | sightings a node's full pending buffer turned away |
//! | `pending` | a share in the device's plan that the node's heartbeat does not yet carry |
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
use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::settings::{Applied, Link, PagerScreen, SaveError, SettingsEdit};
use wartui_app::view::{
    Augmentation, Fault, FirmwareShown, FixShown, HostShown, NodeStatus, Note, Planning, RateShown,
    ReceiverPort, ReceiverStatus, ReceiverSummary, ReceiverView, RejectsFrom, ScanShown,
    ShareShown, View,
};
use wartui_bridge::reasons::{self, ANSWERED, NOT_OPENED, PORT_FORBIDDEN};
use wartui_bridge::{TransportError, USB_TOOK_DEVICE};
use wartui_core::engine::{StopReason, WriteFailure};
use wartui_core::nmea::Constellation;
use wartui_core::space::{RESERVE, whole_mib};
use wartui_proto::bus::Version;
use wartui_proto::link::BRIDGE_VERSION;
use wartui_proto::link::{End, HOST_SILENCE_SECS, Standing};
use wartui_proto::plan::PlanSettings;
use wartui_proto::plan::{SCAN_CHANNELS, index_of};
use wartui_proto::reset::ResetCause;

use crate::ui::HomeItem;

pub mod bluetooth;
pub mod upload;
pub use bluetooth::{
    ADAPTER_ABSENT, ADAPTER_BUSY, ADAPTER_LEFT, ADAPTER_NOT_TAKEN, ADAPTER_READYING,
    ADAPTER_RETURNING, ADAPTER_SETTING_LEFT, ADAPTER_SLOW, ADAPTER_STILL_HELD, ADAPTER_TITLE,
    CONNECTING_BLUETOOTH, LINK_UNSAVED, PAIR_AGAIN, PAIR_AGAIN_HINT, PAIR_ENDED_HINT, PAIR_HINT,
    PAIR_TITLE, PINEAPD_LEFT, pair_failure, pair_step, paired,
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
        NodeStatus::Stale => "stale".to_owned(),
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

/// The host link, `usb` or `bluetooth`, and what the device says of it while the link is up.
#[must_use]
pub fn host(host: HostShown) -> String {
    match host {
        HostShown::Usb { bluetooth_waits: true } => "usb; bluetooth waits".to_owned(),
        HostShown::Usb { bluetooth_waits: false } => "usb".to_owned(),
        HostShown::Bluetooth { mtu: None } => "bluetooth".to_owned(),
        HostShown::Bluetooth { mtu: Some(mtu) } => format!("bluetooth, MTU {mtu}"),
    }
}

/// The link, the device's last two octets and whether it is up: `usb 96:C4`, `usb 96:C4 down`,
/// or `usb, waiting for device`.
#[must_use]
pub fn link(view: &View) -> String {
    let host = host(view.link.host);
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

/// How many nodes hold a share, or why none does.
#[must_use]
pub fn planning(planning: Planning) -> String {
    match planning {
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
            format!("channels {pool}: {} unswept, no node can tune them", channel_list(channels))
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
            format!("link down: {USB_TOOK_DEVICE}; back {HOST_SILENCE_SECS} s after USB goes quiet")
        }
        Note::WaitingOnPairing { notice } | Note::WaitingOnReady { notice } => notice.clone(),
        Note::BridgeMinorApart { bridge, host, older: End::Bridge } => {
            format!("update-device: device {bridge} is older than wartui {host}")
        }
        Note::BridgeMinorApart { bridge, host, older: End::Host } => {
            format!("update wartui-pager: device {bridge} is newer than wartui {host}")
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

/// The notice when the engine takes no command: its queue is full, or it has stopped.
pub const ENGINE_BUSY: &str = "the engine is not accepting commands";

/// The notice when a power-cycle is asked for with the link down. The transport holds commands
/// while it reconnects, so one sent now would cut the node whenever the device comes back.
pub const NOT_CONNECTED: &str = "the device is not connected, so it cannot switch node power";

/// A Home item, the link one showing `link`.
#[must_use]
pub const fn home_item(item: HomeItem, link: Link) -> &'static str {
    match (item, link) {
        (HomeItem::Link, Link::Usb) => "Link  < USB >",
        (HomeItem::Link, Link::Bluetooth) => "Link  < Bluetooth >",
        (HomeItem::Pair, _) => "Pair device",
        (HomeItem::Wifi, _) => "Start WiFi capture",
        (HomeItem::WifiBluetooth, _) => "Start WiFi + BT capture",
        (HomeItem::Map, _) => "Map",
        (HomeItem::Captures, _) => "Captures",
        (HomeItem::Exit, _) => "Exit",
    }
}

/// Home's hint.
pub const HOME_HINT: &str = "up/down move  A pick";
/// Home's hint on the link's row.
pub const HOME_LINK_HINT: &str = "up/down move  left/right or A change";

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

/// Whether the map shows territories, as the `territories` row and its notice say it.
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

/// What the Pager's screen does, as the `screen` row and its notice say it.
#[must_use]
pub const fn pager_screen(screen: PagerScreen) -> &'static str {
    match screen {
        PagerScreen::Normal => "normal",
        PagerScreen::AwakeDimmed => "awake, dimmed",
        PagerScreen::AwakeFull => "awake, full",
    }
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
        Row::GpsRate => "update rate",
        Row::SdLog => "sd debug log",
        Row::SdSpeed => "sd speed",
    }
}

/// A shared settings row's value, or `None` while the row is locked.
#[must_use]
pub fn row_value(form: &Form, row: Row) -> Option<String> {
    let on_off = |on: bool| if on { "on" } else { "off" }.to_owned();
    match row {
        Row::Pool => form.pool().map(|pool| pool.to_string()),
        Row::Planner => form.planner().map(|settings| settings.planner.to_string()),
        Row::SparseNodes => form
            .planner()
            .filter(|settings| settings.planner == wartui_proto::plan::Planner::Weighted)
            .map(|settings| settings.sparse_nodes.to_string()),
        Row::Fan => form.fan().map(|duty| duty.to_string()),
        Row::WardriveEsp => form.wardrive_esp().map(on_off),
        Row::RememberBridge => Some(on_off(form.remember_bridge())),
        Row::WaitForFix => Some(on_off(form.wait_for_fix())),
        Row::GpsRate => Some(format!("{} Hz", form.gps_rate())),
        Row::SdLog => form.sd_log().map(on_off),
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

/// The notice once `edit` is in force: what went to the device, what the Pager's screen does now
/// when `screen` says it moved, whether the map shows territories and streets when `territories`
/// and `streets` say they moved, and where the file was saved or why it was not.
#[must_use]
pub fn applied(
    edit: &SettingsEdit,
    screen: Option<PagerScreen>,
    territories: Option<bool>,
    streets: Option<bool>,
    applied: &Applied,
) -> String {
    let mut text = match edit.pool {
        Some(pool) => format!("channels {pool} sent to the device"),
        None => "settings applied".to_owned(),
    };
    // Writing into a `String` cannot fail.
    if let Some(PlanSettings { planner, sparse_nodes }) = edit.planner {
        let _ =
            write!(text, "; scan plan {planner}, sparse nodes {sparse_nodes} sent to the device");
    }
    if let Some(duty) = edit.fan {
        let _ = write!(text, "; fan {duty} sent to the device");
    }
    if let Some(on) = edit.wardrive_esp {
        text.push_str(if on {
            "; wardrive esp on sent to the device, open to any phone in range"
        } else {
            "; wardrive esp off sent to the device"
        });
    }
    if let Some(on) = edit.sd_log {
        text.push_str(if on {
            "; sd debug log on sent to the device"
        } else {
            "; sd debug log off sent to the device"
        });
    }
    if let Some(speed) = edit.sd_speed {
        let _ = write!(text, "; sd speed {speed} sent to the device");
    }
    if let Some(rate) = edit.gps_rate {
        let _ = write!(text, "; gps {rate} Hz");
    }
    if let Some(screen) = screen {
        let _ = write!(text, "; screen {}", pager_screen(screen));
    }
    if let Some(on) = territories {
        let _ = write!(text, "; territories {}", self::territories(on));
    }
    if let Some(on) = streets {
        let _ = write!(text, "; streets {}", self::streets(on));
    }
    match applied.remember {
        Some(true) => text.push_str("; device remembered"),
        Some(false) => text.push_str("; device forgotten - each start scans for it"),
        None => {}
    }
    match &applied.saved {
        Ok(place) => {
            // The row lives only in the file, so it changes nothing unless the save lands.
            if applied.wait_for_fix_moved {
                text.push_str("; gps wait from the next launch");
            }
            let _ = write!(text, "; saved to {place}");
        }
        Err(error) => text.push_str(&unsaved(error)),
    }
    ascii(&text)
}

/// The notice suffix saying why nothing was saved. A failed save's error is the store's or the
/// serializer's, and names no remedy.
#[must_use]
pub fn unsaved(error: &SaveError) -> String {
    match error {
        SaveError::Nowhere => "; nowhere to save it - use --config".to_owned(),
        SaveError::Invalid(_) | SaveError::Store(_) => "; could not save".to_owned(),
    }
}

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
pub const DELETE_HINT: &str = "A delete  B cancel";
/// The hint of a delete confirm that asks whether a capture's export goes too.
pub const DELETE_CHOICE_HINT: &str = "up/down move  A delete  B cancel";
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
