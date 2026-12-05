//! The Pager's wording, in the terminal view's terms, so an operator who knows one reads the other.
//! `wartui_app::view` decides what to say; this only words it.
//!
//! | Term | Meaning |
//! |---|---|
//! | `alive` | a node heartbeats and holds its share |
//! | `starting` | a node first heard under two heartbeats ago |
//! | `stale` | heartbeats have stopped, or the node is not yet drivable: no share |
//! | `off bus` | the bridge's `Status` shows the node's slot absent |
//! | `no heartbeat` | sightings arrive and no heartbeat has |
//! | `needs update` | the node runs an older major or minor |
//! | `host behind` | the node runs a newer major or minor: update the host |
//! | `rebooted xN` | the node restarted under the capture |
//! | `buffer full` | sightings a node's full pending buffer turned away |
//! | `pending` | a share in the bridge's plan that the node's heartbeat does not yet carry |
//!
//! **ASCII and `°` only.** The atlas holds nothing else (`crate::fonts`), and pagerctl skips any
//! other character silently, so `…` would vanish and `→` leave a gap. These words write `...`,
//! `->`, `-` and `x`. Text that comes from elsewhere, a transport's account of a failure or a
//! `Display` from `wartui-proto`, goes through [`ascii`], which every text item on screen passes
//! (`crate::screen`).

use std::fmt::Write as _;

use wartui_app::view::{
    Augmentation, Fault, FirmwareShown, FixShown, HostShown, NodeStatus, Note, Planning,
    ReceiverStatus, ReceiverSummary, ReceiverView, RejectsFrom, ScanShown, ShareShown, View,
};
use wartui_core::nmea::Constellation;
use wartui_proto::bus::{Board, Version};
use wartui_proto::link::{End, HOST_SILENCE_SECS, Standing, USB_TOOK_BRIDGE};
use wartui_proto::plan::{SCAN_CHANNELS, index_of};
use wartui_proto::reset::ResetCause;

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

/// `n` in at most six characters, for a tile: `9,999`, then `12.3k`, `123k`, `1.2M` and on to `E`.
#[must_use]
pub fn compact(n: u64) -> String {
    if n < 10_000 {
        return thousands(n);
    }
    let mut value = n as f64;
    for unit in ["k", "M", "G", "T", "P", "E"] {
        value /= 1000.0;
        if value < 999.5 {
            return if value < 99.95 {
                format!("{value:.1}{unit}")
            } else {
                format!("{value:.0}{unit}")
            };
        }
    }
    format!("{value:.0}E")
}

/// A duration as `HH:MM:SS`.
#[must_use]
pub fn elapsed(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    format!("{:02}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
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

/// A node's chip, from the board its heartbeats announce, or `-` before one.
#[must_use]
pub const fn chip(board: Option<Board>) -> &'static str {
    match board {
        Some(Board::Esp32c5) => "C5",
        Some(Board::Esp32c6) => "C6",
        Some(Board::Esp32p4) => "P4",
        Some(Board::Unknown(_)) => "??",
        None => NONE,
    }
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

/// The host link, `usb` or `bluetooth`, and what the bridge says of it while the link is up.
#[must_use]
pub fn host(host: HostShown) -> String {
    match host {
        HostShown::Usb { bluetooth_waits: true } => "usb; bluetooth waits".to_owned(),
        HostShown::Usb { bluetooth_waits: false } => "usb".to_owned(),
        HostShown::Bluetooth { mtu: None } => "bluetooth".to_owned(),
        HostShown::Bluetooth { mtu: Some(mtu) } => format!("bluetooth, MTU {mtu}"),
    }
}

/// The link, the bridge's last two octets and whether it is up: `usb 96:C4`, `usb 96:C4 down`,
/// or `usb, waiting for bridge`.
#[must_use]
pub fn link(view: &View) -> String {
    let host = host(view.link.host);
    match &view.bridge {
        Some(bridge) if view.link.up => format!("{host} {}", bridge.mac_tail),
        Some(bridge) => format!("{host} {} down", bridge.mac_tail),
        None => format!("{host}, waiting for bridge"),
    }
}

/// What the bridge's planner scans: `scan wifi`, `scan wifi +bt N7`.
#[must_use]
pub fn scan(scan: &ScanShown) -> String {
    match scan {
        ScanShown::Unknown => format!("scan {NONE}"),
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

/// What the receiver does for the capture's positions: `gps ok, 9 sats`, or why not.
#[must_use]
pub fn receiver_summary(summary: &ReceiverSummary) -> String {
    match summary {
        ReceiverSummary::Failed { reason } => format!("gps: {reason}"),
        ReceiverSummary::Positioning { satellites: Some(n) } => format!("gps ok, {n} sats"),
        ReceiverSummary::Positioning { satellites: None } => "gps ok".to_owned(),
        ReceiverSummary::Connecting => "gps connecting".to_owned(),
        ReceiverSummary::Scanning { port, baud } => format!("gps scanning {port} @{baud}"),
        ReceiverSummary::Searching => "gps searching".to_owned(),
        ReceiverSummary::StaleFix => "gps fix is stale".to_owned(),
        ReceiverSummary::NoReceiver => "gps no receiver".to_owned(),
    }
}

/// What the receiver reports, or `off` with none read.
#[must_use]
pub fn receiver_status(receiver: Option<&ReceiverView>) -> String {
    let Some(receiver) = receiver else { return "off".to_owned() };
    match &receiver.status {
        ReceiverStatus::Connecting => "connecting".to_owned(),
        ReceiverStatus::Scanning { port, baud } => format!("looking on {port} @{baud}"),
        ReceiverStatus::NoReceiver => "no receiver found".to_owned(),
        ReceiverStatus::Failed { reason } => format!("failed: {reason}"),
        ReceiverStatus::Reading { fix: shown, silent_secs: Some(secs) } => {
            format!("{}, silent {secs} s", fix(*shown))
        }
        ReceiverStatus::Reading { fix: shown, silent_secs: None } => fix(*shown),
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
        Fault::LinkDown(link) => format!("link down: {}", link.detail),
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
        Fault::BridgeDropped { frames } => format!("bridge dropped {}", thousands(*frames)),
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

/// A bridge that shares only the frozen core with this build, and the fix, first: the bridge's
/// firmware is updated from a desktop, since the Pager carries none.
#[must_use]
pub fn incompatible(bridge: Version, host: Version, standing: Standing) -> String {
    match standing {
        Standing::Apart { older: End::Bridge } => format!(
            "update the bridge with flash-bridge on a desktop: firmware {bridge} is older than \
             wartui {host}"
        ),
        Standing::Apart { older: End::Host } => {
            format!("update wartui-pager: bridge firmware {bridge} is newer than wartui {host}")
        }
        // The last two are never incompatible, and read as a build this one cannot read.
        Standing::OtherBuild | Standing::Same | Standing::Fewer { .. } => format!(
            "update the bridge with flash-bridge on a desktop: firmware {bridge} and wartui \
             {host} are different builds"
        ),
    }
}

/// A note, as the terminal's footer words it.
#[must_use]
pub fn note(note: &Note) -> String {
    let text = match note {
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
            format!("flash-bridge: bridge {bridge} is older than wartui {host}")
        }
        Note::BridgeMinorApart { bridge, host, older: End::Host } => {
            format!("update wartui-pager: bridge {bridge} is newer than wartui {host}")
        }
    };
    ascii(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn compact_fits_six_characters_when_count_is_any_u64() {
        for n in [0, 9_999, 10_000, 99_949, 99_950, 999_499, 999_500, 12_345_678, u64::MAX] {
            assert!(compact(n).len() <= 6, "{n}: {}", compact(n));
        }
        assert_eq!(compact(9_999), "9,999");
        assert_eq!(compact(12_345), "12.3k");
        assert_eq!(compact(123_456), "123k");
        assert_eq!(compact(999_500), "1.0M");
        assert_eq!(compact(u64::MAX), "18.4E");
    }

    #[test]
    fn channel_list_collapses_runs_when_channels_are_adjacent_in_table() {
        assert_eq!(channel_list(&[1, 2, 3, 6, 36, 40, 44]), "1-3,6,36-44");
        assert_eq!(channel_list(&[]), "none");
    }

    #[test]
    fn elapsed_reads_hours_when_run_is_long() {
        assert_eq!(elapsed(3_723_000), "01:02:03");
        assert_eq!(elapsed(-5), "00:00:00");
    }
}
