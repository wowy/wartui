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
//!
//! An upload's lines keep `wartui upload`'s meanings (`crates/wartui/README.md` § "Uploading") in
//! the few words a 480 px line holds, and each names its site, since both sites share a page.

use std::error::Error;
use std::fmt::Write as _;
use std::path::Path;

use chrono::{DateTime, Local, NaiveDateTime};
use wartui_app::capture::{PREFIX, SUFFIX};
use wartui_app::export::ExportError;
use wartui_app::ops::NotReady;
use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::settings::{Applied, SaveError, SettingsEdit};
use wartui_app::upload::wdgwars::{CountValue, JobState, Last, Unfollowed, Waited};
use wartui_app::upload::{
    Missing, Outcome, Prepare, Prepared, Progress, Refusal, SendError, SiteError, SiteRefusal,
};
use wartui_app::view::{
    Augmentation, Fault, FirmwareShown, FixShown, HostShown, NodeStatus, Note, Planning,
    ReceiverStatus, ReceiverSummary, ReceiverView, RejectsFrom, ScanShown, ShareShown, View,
};
use wartui_bridge::TransportError;
use wartui_core::nmea::Constellation;
use wartui_core::store::{UploadRecord, UploadSite};
use wartui_proto::bus::{Board, Version};
use wartui_proto::link::BRIDGE_VERSION;
use wartui_proto::link::{End, HOST_SILENCE_SECS, Standing, USB_TOOK_BRIDGE};
use wartui_proto::plan::PlanSettings;
use wartui_proto::plan::{SCAN_CHANNELS, index_of};
use wartui_proto::reset::ResetCause;

use crate::captures::ExportDone;
use crate::ui::Tone;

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

/// The notice when the engine takes no command: its queue is full, or it has stopped.
pub const ENGINE_BUSY: &str = "the engine is not accepting commands";

/// The notice when a power-cycle is asked for with the link down. The transport holds commands
/// while it reconnects, so one sent now would cut the node whenever the bridge comes back.
pub const NOT_CONNECTED: &str = "the bridge is not connected, so it cannot switch node power";

/// The Connecting screen's line while no bridge has answered.
pub const CONNECTING: &str = "looking for the bridge on USB...";

/// The Connecting screen's line when no CH343 is attached. The transport's own text names a
/// desktop flag and a README; the Pager operator has a cable to check. DATA is the enclosure's
/// label on the CH343's USB-C port.
pub const NO_BRIDGE: &str =
    "no bridge on the USB-A port: check its cable goes to the board's DATA port";

/// Why the wait for the bridge's `Ready` ended without it, for the Connecting screen.
#[must_use]
pub fn not_ready(why: &NotReady) -> String {
    let text = match why {
        // Compared against the transport's own text, so the two cannot drift.
        NotReady::Down(reason) | NotReady::Retried(reason)
            if *reason == TransportError::NoBridgeFound.to_string() =>
        {
            NO_BRIDGE.to_owned()
        }
        NotReady::Down(reason) | NotReady::Retried(reason) => reason.clone(),
        NotReady::Closed => "the link closed".to_owned(),
        NotReady::SilentAfterPairing => "the bridge did not answer".to_owned(),
        NotReady::PairingRanOut => "the pairing wait ran out".to_owned(),
        NotReady::Incompatible(core) => incompatible(core.version, BRIDGE_VERSION, core.standing),
    };
    ascii(&text)
}

/// A settings row's label.
#[must_use]
pub const fn row(row: Row) -> &'static str {
    match row {
        Row::Pool => "pool",
        Row::Planner => "planner",
        Row::SparseNodes => "sparse nodes",
        Row::Fan => "fan",
        Row::Bluetooth => "bluetooth",
        Row::WardriveEsp => "wardrive esp",
        Row::RememberBridge => "remember bridge",
        Row::WaitForFix => "wait for gps",
        Row::GpsRate => "update rate",
        Row::SdLog => "sd log",
        Row::SdSpeed => "sd speed",
    }
}

/// A settings row's value, or `None` while the row is locked.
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
        Row::Bluetooth => form.bluetooth().map(on_off),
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
        Lock::NoBridge => "no bridge",
        Lock::NoFan => "no fan",
        Lock::ScanStopped => "scan stopped",
        Lock::EvenDeal => "even deal",
        Lock::NoSlot => "no slot",
    }
}

/// The notice once `edit` is in force: what went to the bridge, and where the file was saved or
/// why it was not.
#[must_use]
pub fn applied(edit: &SettingsEdit, applied: &Applied) -> String {
    let mut text = match edit.pool {
        Some(pool) => format!("pool {pool} sent to the bridge"),
        None => "settings applied".to_owned(),
    };
    // Writing into a `String` cannot fail.
    if let Some(PlanSettings { planner, sparse_nodes }) = edit.planner {
        let _ = write!(text, "; planner {planner}, sparse nodes {sparse_nodes} sent to the bridge");
    }
    if let Some(duty) = edit.fan {
        let _ = write!(text, "; fan {duty} sent to the bridge");
    }
    if let Some(on) = edit.bluetooth {
        text.push_str(if on { "; bluetooth on" } else { "; bluetooth off" });
    }
    if let Some(on) = edit.wardrive_esp {
        text.push_str(if on {
            "; wardrive esp on sent to the bridge, open to any phone in range"
        } else {
            "; wardrive esp off sent to the bridge"
        });
    }
    if let Some(on) = edit.sd_log {
        text.push_str(if on {
            "; sd log on sent to the bridge"
        } else {
            "; sd log off sent to the bridge"
        });
    }
    if let Some(speed) = edit.sd_speed {
        let _ = write!(text, "; sd speed {speed} sent to the bridge");
    }
    if let Some(rate) = edit.gps_rate {
        let _ = write!(text, "; gps {rate} Hz");
    }
    match applied.remember {
        Some(true) => text.push_str("; bridge remembered"),
        Some(false) => text.push_str("; bridge forgotten - each start scans for it"),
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

/// The notice suffix saying why nothing was saved.
#[must_use]
pub fn unsaved(error: &SaveError) -> String {
    match error {
        SaveError::Nowhere => "; nowhere to save it - use --config".to_owned(),
        SaveError::Invalid(_) | SaveError::Store(_) => format!("; could not save: {error}"),
    }
}

/// The Summary screen's line for a port still held after the stop.
#[must_use]
pub fn held_port(path: &str) -> String {
    ascii(&format!("{path} has not closed; unplug and replug the bridge's USB cable"))
}

/// The upload page's title while the captures are read.
pub const PREPARING_TITLE: &str = "Preparing";
/// And its line.
pub const PREPARING: &str = "preparing the upload...";
/// The title when no site has keys.
pub const NO_KEYS_TITLE: &str = "No upload keys";
/// The title when the capture holds test data.
pub const TEST_DATA_TITLE: &str = "Test data";
/// Why a capture of test data is not uploaded. On the Pager only `--sim` makes one.
pub const TEST_DATA: &str = "a --sim capture is never uploaded";
/// The title when the capture cannot be read or its upload built.
pub const CANNOT_UPLOAD_TITLE: &str = "Cannot upload";
/// The title when no site has anything to send.
pub const NOTHING_TITLE: &str = "Nothing to upload";
/// The confirm's title for one capture.
pub const CONFIRM_TITLE: &str = "Upload?";
/// The confirm's title for every capture's new rows.
pub const CONFIRM_ALL_NEW_TITLE: &str = "Upload all new?";
/// The title while the upload is sent.
pub const SENDING_TITLE: &str = "Uploading";
/// The title once every send has ended, however it ended.
pub const SENT_TITLE: &str = "Upload finished";
/// "Upload all new" with no capture in the loot.
pub const NO_CAPTURES: &str = "no captures yet";
/// "Upload all new" with captures and nothing new in any.
pub const NOTHING_NEW_ANYWHERE: &str = "nothing new in any capture";

/// A site's name, as the operator reads it.
#[must_use]
pub const fn site_name(site: UploadSite) -> &'static str {
    match site {
        UploadSite::Wdgwars => "WDGWars",
        UploadSite::Wigle => "WiGLE",
    }
}

/// A site's name, possessive.
const fn possessive(site: UploadSite) -> &'static str {
    match site {
        UploadSite::Wdgwars => "WDGWars'",
        UploadSite::Wigle => "WiGLE's",
    }
}

/// What a site called an upload it queued: `job 42` for WDGWars, WiGLE's transaction id as it is.
#[must_use]
pub fn upload_name(site: UploadSite, job: &str) -> String {
    match site {
        UploadSite::Wdgwars => format!("job {job}"),
        UploadSite::Wigle => job.to_owned(),
    }
}

/// `bytes` in decimal units, the ones WDGWars' limit is given in: `56 kB`, `12.3 MB`, `40 MB`.
#[must_use]
pub fn size(bytes: u64) -> String {
    const MB: u64 = 1_000_000;
    if bytes < MB {
        return format!("{} kB", bytes.div_ceil(1_000));
    }
    let mb = format!("{:.1}", bytes as f64 / MB as f64);
    format!("{} MB", mb.strip_suffix(".0").unwrap_or(&mb))
}

/// Unix milliseconds as the Pager's local time to the minute, `12-01 14:30`.
#[must_use]
pub fn local_minute(ms: i64) -> String {
    let at = DateTime::from_timestamp_millis(ms).unwrap_or_default();
    at.with_timezone(&Local).format("%m-%d %H:%M").to_string()
}

/// A capture's date from its name, `2026-12-05 14:30:07`, or its file name when it is not named
/// for one.
#[must_use]
pub fn capture_date(path: &Path) -> String {
    let name = file_name(path);
    let stamp = name.strip_prefix(PREFIX).and_then(|rest| rest.strip_suffix(SUFFIX));
    match stamp.and_then(|stamp| NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d-%H-%M-%S").ok()) {
        Some(at) => at.format("%Y-%m-%d %H:%M:%S").to_string(),
        None => name,
    }
}

/// A path's file name, or the whole path when it has none.
#[must_use]
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// `error` and each of its sources, joined by `: `.
#[must_use]
pub fn chain(error: &(dyn Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        let _ = write!(text, ": {next}");
        source = next.source();
    }
    text
}

/// The no-keys page's lines: the file to edit, then the table to add to it. `config` is the
/// `--config` path, else the default file's name.
#[must_use]
pub fn no_keys(config: Option<&Path>) -> Vec<(String, Tone)> {
    let file = config.map_or_else(|| "wartui.toml".to_owned(), |path| path.display().to_string());
    vec![
        (format!("add keys to {file}:"), Tone::Text),
        ("[api-keys]".to_owned(), Tone::Hint),
        (r#"wdgwars = "...""#.to_owned(), Tone::Hint),
        (r#"wigle-name = "...""#.to_owned(), Tone::Hint),
        (r#"wigle-token = "...""#.to_owned(), Tone::Hint),
    ]
}

/// `n` test captures folded into one line by "Upload all new".
#[must_use]
pub fn test_captures(n: usize) -> String {
    if n == 1 {
        "1 test capture, never uploaded".to_owned()
    } else {
        format!("{n} test captures, never uploaded")
    }
}

/// Why the whole upload of a capture is refused.
#[must_use]
pub fn refusal(refusal: &Refusal) -> String {
    match refusal {
        Refusal::TestData => TEST_DATA.to_owned(),
        other => chain(other),
    }
}

/// Why `site` alone is not sent to. Each names its site.
#[must_use]
pub fn site_refusal(site: UploadSite, refusal: &SiteRefusal) -> String {
    match refusal {
        SiteRefusal::Missing(Missing::WdgwarsKey) => "WDGWars needs a wdgwars key".to_owned(),
        SiteRefusal::Missing(Missing::WigleNameAndToken) => {
            "WiGLE needs wigle-name and wigle-token".to_owned()
        }
        SiteRefusal::Missing(Missing::WigleName) => {
            "WiGLE needs wigle-name as well as wigle-token".to_owned()
        }
        SiteRefusal::Missing(Missing::WigleToken) => {
            "WiGLE needs wigle-token as well as wigle-name".to_owned()
        }
        // WDGWars counts the CSV, WiGLE the file as sent.
        SiteRefusal::TooLarge { bytes, limit } => match site {
            UploadSite::Wdgwars => {
                format!("{} of CSV, over WDGWars' {}", size(*bytes), size(*limit))
            }
            UploadSite::Wigle => format!("{} gzipped, over WiGLE's {}", size(*bytes), size(*limit)),
        },
    }
}

/// Why `site` has nothing to send, or `None` when it is ready.
#[must_use]
pub fn not_sent(site: UploadSite, outcome: &Prepare) -> Option<String> {
    let label = site_name(site);
    match outcome {
        Prepare::Ready(_) => None,
        Prepare::NothingNew { previous, .. } => {
            Some(format!("{label} nothing new since {}", upload_name(site, &previous.job)))
        }
        Prepare::NoRows(_) => Some(format!("{label} no positioned rows yet")),
        Prepare::Refused(refusal) => Some(site_refusal(site, refusal)),
    }
}

/// A ready site on the confirm: `WDGWars  1,234 rows  56 kB`, the file as sent.
#[must_use]
pub fn ready(prepared: &Prepared) -> String {
    format!(
        "{}  {} rows  {}",
        site_name(prepared.site()),
        thousands(prepared.summary().rows),
        size(prepared.file_bytes())
    )
}

/// The upload a ready site's follows on from: `  last: job 42 12-01 14:30`, or `  first upload`.
#[must_use]
pub fn previous(site: UploadSite, previous: Option<&UploadRecord>) -> String {
    match previous {
        Some(record) => format!(
            "  last: {} {}",
            upload_name(site, &record.job),
            local_minute(record.uploaded_at_ms)
        ),
        None => "  first upload".to_owned(),
    }
}

/// A site's line while its file goes up.
#[must_use]
pub fn sending(site: UploadSite, bytes: u64) -> String {
    format!("{} sending {}", site_name(site), size(bytes))
}

/// A site's line while an earlier capture is sent.
#[must_use]
pub fn waiting(site: UploadSite, bytes: u64) -> String {
    format!("{} waits to send {}", site_name(site), size(bytes))
}

/// A WDGWars job's line while it is followed.
#[must_use]
pub fn progress(progress: &Progress) -> String {
    match progress {
        Progress::Queued { job } => format!("WDGWars job {job} queued"),
        Progress::State { job, state } => format!("WDGWars job {job} {}", state_name(*state)),
        Progress::PollFailed { job, .. } => format!("WDGWars job {job}: poll failed, retrying"),
    }
}

const fn state_name(state: JobState) -> &'static str {
    match state {
        JobState::Queued => "queued",
        JobState::Processing => "processing",
    }
}

/// `head`, then `: reason` when there is one.
fn with_reason(head: String, reason: Option<&String>) -> String {
    match reason {
        Some(reason) => format!("{head}: {reason}"),
        None => head,
    }
}

/// What `site`'s API did instead of what was asked. Each names its site.
#[must_use]
pub fn site_error(site: UploadSite, error: &SiteError) -> String {
    let label = site_name(site);
    match error {
        // The answer may be what was lost, so the site may hold the file.
        SiteError::Unsent { error, .. } => format!("{label} send failed: {error}"),
        SiteError::Unreached { error, .. } => format!("{label} unreachable: {error}"),
        SiteError::LoginRequired { .. } => format!("{label} wants a login, not the key"),
        SiteError::Redirected { location } => {
            format!("{label} redirected to {}", location.as_deref().unwrap_or("nowhere"))
        }
        SiteError::CredentialsRejected { reason } => {
            let head = match site {
                UploadSite::Wdgwars => "WDGWars rejected the key",
                UploadSite::Wigle => "WiGLE rejected the name and token",
            };
            with_reason(head.to_owned(), reason.as_ref())
        }
        SiteError::TooLarge => format!("{label} refused it as too large"),
        SiteError::TooManyUploads { reason } => {
            with_reason(format!("{label}: too many uploads today"), reason.as_ref())
        }
        SiteError::Status { code, said } => {
            with_reason(format!("{label} answered {code}"), said.as_ref())
        }
        SiteError::Unread { error } => format!("{} answer unreadable: {error}", possessive(site)),
        SiteError::NotText => format!("{} answer is not UTF-8", possessive(site)),
        SiteError::NotJson { quoted } => format!("{label} answered with non-JSON: {quoted}"),
        SiteError::Refused { reason } => format!("{label} refused: {reason}"),
        SiteError::Unnamed { quoted } => {
            let what = match site {
                UploadSite::Wdgwars => "job",
                UploadSite::Wigle => "transaction",
            };
            format!("{label} named no {what}: {quoted}")
        }
        SiteError::UnknownState { quoted } => {
            format!("{label} sent an unknown job status: {quoted}")
        }
    }
}

/// Why the upload to `site` did not end recorded. Each names its site.
#[must_use]
pub fn send_error(site: UploadSite, error: &SendError) -> String {
    let label = site_name(site);
    match error {
        SendError::NoConsent => format!("{label} not sent: the yes was for another upload"),
        SendError::Capture(error) => format!("{label} not sent: {}", chain(error)),
        SendError::Site(error) => site_error(site, error),
        // The site holds the rows and the capture no cutoff.
        SendError::Unrecorded { job, .. } => {
            format!("{label} sent as {job}, not recorded: a retry sends it again")
        }
    }
}

/// Why a WDGWars job was not followed to its end.
fn unfollowed(unfollowed: &Unfollowed) -> String {
    match unfollowed {
        Unfollowed::Unreadable(error) => site_error(UploadSite::Wdgwars, error),
        Unfollowed::TimedOut { secs, last: Some(Last::State(state)) } => {
            format!("still {} after {secs} s", state_name(*state))
        }
        // The polls' failure reads apart from a slow import.
        Unfollowed::TimedOut { secs, last: Some(Last::PollFailed(error)) } => {
            format!("no answer in {secs} s: {}", site_error(UploadSite::Wdgwars, error))
        }
        Unfollowed::TimedOut { secs, last: None } => format!("no answer in {secs} s"),
    }
}

/// A site's line once its upload has ended, and its tone: a retry is called for when it is a
/// fault, and a warning stands for an upload that went with something left unknown.
#[must_use]
pub fn outcome(site: UploadSite, outcome: &Outcome) -> (String, Tone) {
    let tone = if outcome.failed() { Tone::Fault } else { Tone::Ok };
    match outcome {
        Outcome::SendFailed(error) => (send_error(site, error), Tone::Fault),
        Outcome::Wigle { queued, unrecorded } => {
            let mut line = format!("WiGLE queued {}", queued.trans_id);
            if let Some(warning) = &queued.warning {
                let _ = write!(line, "; warns: {warning}");
            }
            if unrecorded.is_some() {
                line.push_str("; result not recorded");
                return (line, Tone::Warning);
            }
            (line, tone)
        }
        Outcome::Wdgwars { job, waited, unrecorded, .. } => {
            let (mut line, tone) = match waited {
                Waited::Done(counts) if counts.is_empty() => {
                    (format!("WDGWars job {job}: done, no counts"), tone)
                }
                Waited::Done(counts) => {
                    let counts: Vec<String> = counts
                        .iter()
                        .map(|count| format!("{} {}", count.name, count_value(&count.value)))
                        .collect();
                    (format!("WDGWars job {job}: {}", counts.join(" ")), tone)
                }
                Waited::Unfollowed(why) => (
                    format!("WDGWars job {job} queued; see wdgwars.pl ({})", unfollowed(why)),
                    if tone == Tone::Fault { tone } else { Tone::Warning },
                ),
                Waited::Failed(message) => (format!("WDGWars job {job} failed: {message}"), tone),
            };
            if unrecorded.is_some() {
                line.push_str("; its end not recorded");
            }
            (line, tone)
        }
    }
}

fn count_value(value: &CountValue) -> String {
    match value {
        CountValue::Number(n) => thousands(*n),
        CountValue::Text(text) => text.clone(),
    }
}

/// What an export wrote: its rows, the rows left out for want of a position, and the CSV's full
/// path, to copy it off with `scp`.
#[must_use]
pub fn exported(done: &ExportDone) -> Vec<(String, Tone)> {
    let summary = &done.summary;
    let mut lines = vec![(format!("{} rows written", thousands(summary.rows)), Tone::Ok)];
    if summary.unpositioned > 0 {
        lines.push((
            format!("{} rows left out: no position", thousands(summary.unpositioned)),
            Tone::Warning,
        ));
    }
    lines.push((done.csv.display().to_string(), Tone::Text));
    lines
}

/// Why an export wrote nothing.
#[must_use]
pub fn export_failed(error: &ExportError) -> String {
    match error {
        ExportError::Exists => "already exported".to_owned(),
        other => chain(other),
    }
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
    fn not_ready_names_data_port_when_no_bridge_is_attached() {
        let line = not_ready(&NotReady::Down(TransportError::NoBridgeFound.to_string()));
        assert_eq!(line, NO_BRIDGE);
        assert!(!line.contains("--bridge"), "{line}");
    }

    #[test]
    fn not_ready_passes_reason_through_when_bridge_is_otherwise_down() {
        let reason = "the serial port closed".to_owned();
        assert_eq!(not_ready(&NotReady::Retried(reason.clone())), reason);
    }

    #[test]
    fn elapsed_reads_hours_when_run_is_long() {
        assert_eq!(elapsed(3_723_000), "01:02:03");
        assert_eq!(elapsed(-5), "00:00:00");
    }

    mod upload {
        use std::path::{Path, PathBuf};

        use wartui_app::upload::testing::{EPOCH_MS, prepared};
        use wartui_app::upload::wdgwars::{Count, CountValue, JobState, Last, Unfollowed, Waited};
        use wartui_app::upload::{
            Missing, Outcome, Prepare, Progress, Refusal, SendError, SiteError, SiteRefusal,
            wdgwars, wigle,
        };
        use wartui_core::export::ExportSummary;
        use wartui_core::store::{StoreError, UploadRecord, UploadSite};

        use super::super::*;
        use crate::captures::ExportDone;

        const W: UploadSite = UploadSite::Wdgwars;
        const G: UploadSite = UploadSite::Wigle;

        fn record(job: &str) -> UploadRecord {
            UploadRecord { job: job.to_owned(), uploaded_at_ms: EPOCH_MS, rows: 1 }
        }

        fn rows(n: u64) -> ExportSummary {
            ExportSummary { rows: n, ..Default::default() }
        }

        fn refused(missing: Missing) -> String {
            site_refusal(G, &SiteRefusal::Missing(missing))
        }

        fn wdgwars_done(counts: Vec<Count>) -> Outcome {
            Outcome::Wdgwars {
                job: 42,
                url: "http://127.0.0.1:9/job/42".to_owned(),
                waited: Waited::Done(counts),
                unrecorded: None,
            }
        }

        fn wdgwars_waited(waited: Waited) -> Outcome {
            Outcome::Wdgwars {
                job: 42,
                url: "http://127.0.0.1:9/job/42".to_owned(),
                waited,
                unrecorded: None,
            }
        }

        fn wigle_queued(warning: Option<&str>, unrecorded: Option<StoreError>) -> Outcome {
            let queued = wigle::Queued {
                trans_id: "20261122-00017".to_owned(),
                warning: warning.map(str::to_owned),
            };
            Outcome::Wigle { queued, unrecorded }
        }

        fn count(name: &str, value: CountValue) -> Count {
            Count { name: name.to_owned(), value }
        }

        #[test]
        fn upload_words_size_in_decimal_units_when_bytes_vary() {
            assert_eq!(size(55_001), "56 kB");
            assert_eq!(size(12_345_678), "12.3 MB");
            assert_eq!(size(wdgwars::MAX_CSV), "40 MB");
        }

        #[test]
        fn upload_words_capture_date_from_name_when_capture_is_dated() {
            let dated = Path::new("/root/loot/wartui/wartui-2026-12-05-14-30-07.db");
            assert_eq!(capture_date(dated), "2026-12-05 14:30:07");
            assert_eq!(capture_date(Path::new("/tmp/tonight.db")), "tonight.db");
        }

        #[test]
        fn upload_words_name_config_file_when_no_keys() {
            let lines = no_keys(Some(Path::new("/root/wartui.toml")));
            assert_eq!(lines[0], ("add keys to /root/wartui.toml:".to_owned(), Tone::Text));
            assert_eq!(lines[1].0, "[api-keys]");
            assert_eq!(no_keys(None)[0].0, "add keys to wartui.toml:");
        }

        #[test]
        fn upload_words_fold_test_captures_when_counted() {
            assert_eq!(test_captures(1), "1 test capture, never uploaded");
            assert_eq!(test_captures(3), "3 test captures, never uploaded");
        }

        #[test]
        fn upload_words_chain_sources_when_capture_cannot_be_read() {
            assert_eq!(refusal(&Refusal::TestData), TEST_DATA);
            assert_eq!(
                refusal(&Refusal::Unopened(StoreError::NotACapture)),
                "opening the capture: this file is not a wartui capture: it has no capture table"
            );
            let io = std::io::Error::other("disk full");
            assert_eq!(refusal(&Refusal::Compress(io)), "compressing the upload: disk full");
        }

        #[test]
        fn upload_words_name_missing_key_when_site_lacks_credentials() {
            assert_eq!(
                site_refusal(W, &SiteRefusal::Missing(Missing::WdgwarsKey)),
                "WDGWars needs a wdgwars key"
            );
            assert_eq!(
                refused(Missing::WigleNameAndToken),
                "WiGLE needs wigle-name and wigle-token"
            );
            assert_eq!(
                refused(Missing::WigleName),
                "WiGLE needs wigle-name as well as wigle-token"
            );
            assert_eq!(
                refused(Missing::WigleToken),
                "WiGLE needs wigle-token as well as wigle-name"
            );
        }

        #[test]
        fn upload_words_name_limit_when_upload_too_large() {
            let csv = SiteRefusal::TooLarge { bytes: 12_345_678 * 4, limit: wdgwars::MAX_CSV };
            assert_eq!(site_refusal(W, &csv), "49.4 MB of CSV, over WDGWars' 40 MB");
            let file = SiteRefusal::TooLarge { bytes: wigle::MAX_FILE + 1, limit: wigle::MAX_FILE };
            assert_eq!(site_refusal(G, &file), "188.7 MB gzipped, over WiGLE's 188.7 MB");
        }

        #[test]
        fn upload_words_say_why_not_sent_when_site_is_not_ready() {
            let nothing = Prepare::NothingNew { previous: record("42"), summary: rows(0) };
            assert_eq!(not_sent(W, &nothing).unwrap(), "WDGWars nothing new since job 42");
            let nothing =
                Prepare::NothingNew { previous: record("20261122-00017"), summary: rows(0) };
            assert_eq!(not_sent(G, &nothing).unwrap(), "WiGLE nothing new since 20261122-00017");
            assert_eq!(
                not_sent(G, &Prepare::NoRows(rows(0))).unwrap(),
                "WiGLE no positioned rows yet"
            );
            let missing = Prepare::Refused(SiteRefusal::Missing(Missing::WigleToken));
            assert_eq!(not_sent(G, &missing).unwrap(), refused(Missing::WigleToken));
            let ready = Prepare::Ready(prepared(W, vec![0; 10], 10, rows(1), None));
            assert_eq!(not_sent(W, &ready), None);
        }

        #[test]
        fn upload_words_give_rows_and_size_when_site_is_ready() {
            let ready = prepared(W, vec![0; 55_001], 412_345, rows(1_234), None);
            assert_eq!(super::super::ready(&ready), "WDGWars  1,234 rows  56 kB");
            assert_eq!(previous(W, None), "  first upload");
            let last = previous(W, Some(&record("42")));
            assert!(last.starts_with("  last: job 42 "), "{last}");
            // The local time to the minute, whatever the zone.
            assert_eq!(last.len(), "  last: job 42 05-01 13:34".len(), "{last}");
        }

        #[test]
        fn upload_words_follow_job_when_wdgwars_reports_progress() {
            assert_eq!(sending(W, 55_001), "WDGWars sending 56 kB");
            assert_eq!(waiting(G, 55_001), "WiGLE waits to send 56 kB");
            assert_eq!(progress(&Progress::Queued { job: 42 }), "WDGWars job 42 queued");
            let state = Progress::State { job: 42, state: JobState::Processing };
            assert_eq!(progress(&state), "WDGWars job 42 processing");
            let failed = Progress::PollFailed { job: 42, error: SiteError::NotText };
            assert_eq!(progress(&failed), "WDGWars job 42: poll failed, retrying");
        }

        #[test]
        fn upload_words_word_each_site_error_when_site_did_otherwise() {
            let reason = |text: &str| Some(text.to_owned());
            let cases = [
                (
                    W,
                    SiteError::Unsent { url: "http://x".into(), error: "reset".into() },
                    "WDGWars send failed: reset",
                ),
                (
                    G,
                    SiteError::Unreached { url: "http://x".into(), error: "timed out".into() },
                    "WiGLE unreachable: timed out",
                ),
                (
                    W,
                    SiteError::LoginRequired { location: "/login/".into() },
                    "WDGWars wants a login, not the key",
                ),
                (
                    W,
                    SiteError::Redirected { location: reason("/else") },
                    "WDGWars redirected to /else",
                ),
                (G, SiteError::Redirected { location: None }, "WiGLE redirected to nowhere"),
                (
                    W,
                    SiteError::CredentialsRejected { reason: reason("bad key") },
                    "WDGWars rejected the key: bad key",
                ),
                (
                    G,
                    SiteError::CredentialsRejected { reason: None },
                    "WiGLE rejected the name and token",
                ),
                (W, SiteError::TooLarge, "WDGWars refused it as too large"),
                (G, SiteError::TooManyUploads { reason: None }, "WiGLE: too many uploads today"),
                (
                    G,
                    SiteError::Status { code: 400, said: reason("bad file") },
                    "WiGLE answered 400: bad file",
                ),
                (
                    W,
                    SiteError::Unread { error: "reset".into() },
                    "WDGWars' answer unreadable: reset",
                ),
                (G, SiteError::NotText, "WiGLE's answer is not UTF-8"),
                (
                    W,
                    SiteError::NotJson { quoted: "<html>".into() },
                    "WDGWars answered with non-JSON: <html>",
                ),
                (G, SiteError::Refused { reason: "too small".into() }, "WiGLE refused: too small"),
                (G, SiteError::Unnamed { quoted: "{}".into() }, "WiGLE named no transaction: {}"),
                (
                    W,
                    SiteError::UnknownState { quoted: "{}".into() },
                    "WDGWars sent an unknown job status: {}",
                ),
            ];
            for (site, error, line) in cases {
                assert_eq!(site_error(site, &error), line);
            }
        }

        #[test]
        fn upload_words_word_each_send_error_when_upload_did_not_end_recorded() {
            assert_eq!(
                send_error(W, &SendError::NoConsent),
                "WDGWars not sent: the yes was for another upload"
            );
            let capture = SendError::Capture(StoreError::ReadOnly(PathBuf::from("/tmp/a.db")));
            assert_eq!(send_error(G, &capture), "WiGLE not sent: /tmp/a.db cannot be written");
            let site = SendError::Site(SiteError::TooLarge);
            assert_eq!(send_error(W, &site), "WDGWars refused it as too large");
            let unrecorded =
                SendError::Unrecorded { job: "42".to_owned(), error: StoreError::NotACapture };
            assert_eq!(
                send_error(W, &unrecorded),
                "WDGWars sent as 42, not recorded: a retry sends it again"
            );
        }

        #[test]
        fn upload_words_list_counts_when_wdgwars_job_done() {
            let counts = vec![
                count("imported", CountValue::Number(1_200)),
                count("captured", CountValue::Number(17)),
            ];
            assert_eq!(
                outcome(W, &wdgwars_done(counts)),
                ("WDGWars job 42: imported 1,200 captured 17".to_owned(), Tone::Ok)
            );
            assert_eq!(
                outcome(W, &wdgwars_done(Vec::new())),
                ("WDGWars job 42: done, no counts".to_owned(), Tone::Ok)
            );
        }

        #[test]
        fn upload_words_point_to_site_when_wdgwars_job_unfollowed() {
            let still =
                Unfollowed::TimedOut { secs: 30, last: Some(Last::State(JobState::Queued)) };
            assert_eq!(
                outcome(W, &wdgwars_waited(Waited::Unfollowed(still))),
                (
                    "WDGWars job 42 queued; see wdgwars.pl (still queued after 30 s)".to_owned(),
                    Tone::Warning
                )
            );
            let lost = Unfollowed::TimedOut {
                secs: 49,
                last: Some(Last::PollFailed(SiteError::Status { code: 502, said: None })),
            };
            let (line, _) = outcome(W, &wdgwars_waited(Waited::Unfollowed(lost)));
            assert!(line.ends_with("(no answer in 49 s: WDGWars answered 502)"), "{line}");
            let silent = Unfollowed::TimedOut { secs: 49, last: None };
            let (line, _) = outcome(W, &wdgwars_waited(Waited::Unfollowed(silent)));
            assert!(line.ends_with("(no answer in 49 s)"), "{line}");
            let login = Unfollowed::Unreadable(SiteError::LoginRequired { location: "/".into() });
            let (line, _) = outcome(W, &wdgwars_waited(Waited::Unfollowed(login)));
            assert!(line.ends_with("(WDGWars wants a login, not the key)"), "{line}");
        }

        #[test]
        fn upload_words_fault_when_wdgwars_import_failed_or_unrecorded() {
            assert_eq!(
                outcome(W, &wdgwars_waited(Waited::Failed("bad csv".to_owned()))),
                ("WDGWars job 42 failed: bad csv".to_owned(), Tone::Fault)
            );
            let unrecorded = Outcome::Wdgwars {
                job: 42,
                url: String::new(),
                waited: Waited::Done(Vec::new()),
                unrecorded: Some(StoreError::NotACapture),
            };
            assert_eq!(
                outcome(W, &unrecorded),
                ("WDGWars job 42: done, no counts; its end not recorded".to_owned(), Tone::Fault)
            );
        }

        #[test]
        fn upload_words_name_transaction_when_wigle_queued() {
            assert_eq!(
                outcome(G, &wigle_queued(None, None)),
                ("WiGLE queued 20261122-00017".to_owned(), Tone::Ok)
            );
            assert_eq!(
                outcome(G, &wigle_queued(Some("duplicate file"), None)),
                ("WiGLE queued 20261122-00017; warns: duplicate file".to_owned(), Tone::Ok)
            );
            // The row is written, so it is still a cutoff.
            assert_eq!(
                outcome(G, &wigle_queued(None, Some(StoreError::NotACapture))),
                ("WiGLE queued 20261122-00017; result not recorded".to_owned(), Tone::Warning)
            );
        }

        #[test]
        fn upload_words_fault_when_send_failed() {
            let failed =
                Outcome::SendFailed(SendError::Site(SiteError::TooManyUploads { reason: None }));
            assert_eq!(
                outcome(G, &failed),
                ("WiGLE: too many uploads today".to_owned(), Tone::Fault)
            );
        }

        #[test]
        fn upload_words_give_rows_and_path_when_exported() {
            let summary = ExportSummary { rows: 1_234, unpositioned: 5, ..Default::default() };
            let csv = PathBuf::from("/root/loot/wartui/wartui-2026-12-05-14-30-07.csv");
            let lines = exported(&ExportDone { csv, summary });
            assert_eq!(
                lines,
                [
                    ("1,234 rows written".to_owned(), Tone::Ok),
                    ("5 rows left out: no position".to_owned(), Tone::Warning),
                    ("/root/loot/wartui/wartui-2026-12-05-14-30-07.csv".to_owned(), Tone::Text),
                ]
            );
        }

        #[test]
        fn upload_words_read_already_exported_when_csv_exists() {
            assert_eq!(export_failed(&ExportError::Exists), "already exported");
            let open = ExportError::Open(StoreError::NotACapture);
            assert_eq!(
                export_failed(&open),
                "opening the capture: this file is not a wartui capture: it has no capture table"
            );
        }
    }
}
