//! Number, label and message text shared by the subcommands' reports and the TUI.
//!
//! [`message_text`] is the one-liner for each message from the device. `wartui sniff` prints it
//! for a message the device sends now, and `wartui sd-log` for one its log kept, so a message reads
//! alike in both.
//!
//! [`incompatible_text`] is what the operator reads of a device that shares only the frozen core
//! with this build, wherever it is met: the footer's fault line and every command's refusal. It
//! names both versions and the fix, which depends on which end is older. [`minor_apart_text`] is
//! the footer's note for a device a minor apart, which leads with its fix too, since a note is
//! clipped rather than wrapped.

use wartui_app::session::MissingSource;
use wartui_core::engine::{StopReason, board_text, nodes_restarted_text, power_cycled_text};
use wartui_core::record::{SourceKind, SourceRadio};
use wartui_core::source::SourceState;
use wartui_core::space::{RESERVE, whole_mib};
use wartui_proto::bus::{
    Heartbeat, ListenMsg, NodeBoard, NodeBus, Recalibrated, Recalibration, Slot, UpMsg,
    UpdateState, Version,
};
use wartui_proto::link::{
    BridgeHealth, BridgeToHost, End, FRAME_VERSION, Ready, SdLogState, SdState, SdStatus, Standing,
};
use wartui_proto::mac;
use wartui_proto::plan::{ChannelSet, SCAN_CHANNELS};

/// `n` with a comma between each group of three digits.
pub(crate) fn thousands(n: u64) -> String {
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

/// `1,204 rows not saved`.
pub(crate) fn rows_not_saved(rows: u64) -> String {
    let plural = if rows == 1 { "" } else { "s" };
    format!("{} row{plural} not saved", thousands(rows))
}

/// `bytes` of disk space as `812 MB`, rounded down, so a figure just under the reserve never reads
/// as the reserve. Every figure an operator is told is short of a gigabyte.
fn space(bytes: u64) -> String {
    format!("{} MB", whole_mib(bytes))
}

/// `disk 812 MB free: the capture stops at 256 MB`.
pub(crate) fn low_space_text(free: u64, reserve: u64) -> String {
    format!("disk {} free: the capture stops at {}", space(free), space(reserve))
}

/// Why a capture ended itself: `stopped: disk nearly full, 254 MB free`, or `stopped: disk full`
/// after a write that found it so.
pub(crate) fn stop_text(reason: StopReason) -> String {
    match reason {
        StopReason::LowSpace { free } => {
            format!("stopped: disk nearly full, {} free", space(free))
        }
        StopReason::DiskFull => "stopped: disk full".to_owned(),
    }
}

/// Why no capture starts with `free` bytes left. In two lines, each within the Linux handheld's 58
/// columns.
pub(crate) fn no_space_text(free: u64) -> String {
    format!("not enough space: {} free,\na capture needs {} to start", space(free), space(RESERVE))
}

/// Why a capture with no device does not start: it has nothing to hear `missing` with.
pub(crate) const fn no_source_text(missing: MissingSource) -> &'static str {
    match missing {
        MissingSource::WifiOrCell => "no device, and no Wi-Fi or cell source to scan with",
        MissingSource::Bluetooth => "no device, and no Bluetooth source to scan with",
    }
}

/// `buffer full` and the non-zero counts of sightings a full pending buffer refused, or
/// `None` when both are zero. The TUI footer prints the same text.
pub(crate) fn buffer_full(wifi: u64, ble: u64) -> Option<String> {
    let figures: Vec<String> = [("wifi", wifi), ("ble", ble)]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(kind, n)| format!("{kind} {}", thousands(n)))
        .collect();
    (!figures.is_empty()).then(|| format!("buffer full {}", figures.join("  ")))
}

/// Why a device on `device`, standing `standing` against this build's `host`, takes no command but
/// an update or a reset, and what to do: `wartui update-device` when the device is older or another
/// build, an update of wartui when wartui is older. Leads with the fix, so a footer that cuts the
/// line keeps it.
pub(crate) fn incompatible_text(device: Version, host: Version, standing: Standing) -> String {
    match standing {
        Standing::Apart { older: End::Bridge } => format!(
            "run `wartui update-device`: device firmware {device} is older than wartui {host}, \
             which only updates or resets it"
        ),
        Standing::Apart { older: End::Host } => format!(
            "update wartui: device firmware {device} is newer than wartui {host}, which only \
             updates or resets it"
        ),
        // The last two are never incompatible, and read as a build this one cannot read.
        Standing::OtherBuild | Standing::Same | Standing::Fewer { .. } => {
            let of = if device == host { "one version" } else { "one major" };
            format!(
                "run `wartui update-device` to put this build's firmware on the device: device \
                 firmware {device} and wartui {host} are different builds of {of}"
            )
        }
    }
}

/// A device on `device`, a minor apart from this build's `host`, with the `older` end lacking
/// the other's newer messages until it is updated. Leads with the fix, so a footer that clips the
/// line keeps it.
pub(crate) fn minor_apart_text(device: Version, host: Version, older: End) -> String {
    match older {
        End::Bridge => format!("update-device: device {device} is older than wartui {host}"),
        End::Host => format!("update wartui: device {device} is newer than wartui {host}"),
    }
}

/// The slot names `board` takes, as a range: `N1 to N10` on a carrier, `none` with no carrier.
pub(crate) fn slot_range(board: NodeBoard) -> String {
    match (board.slots().next(), board.slots().last()) {
        (Some(first), Some(last)) => format!("{} to {}", board.label(first), board.label(last)),
        _ => "none".to_owned(),
    }
}

/// The slot an operator's `name` means on `board`, or why it is refused with the names the board
/// does take.
pub(crate) fn slot_named(board: NodeBoard, name: &str) -> Result<Slot, String> {
    board.parse_label(name).ok_or_else(|| {
        let board_text = board_text(board);
        format!("{name:?} is not a slot on this {board_text}: name one of {}", slot_range(board))
    })
}

/// The slot `name` means on a carrier `board`, or why it is refused: `no_carrier` for a device
/// with no carrier, and otherwise the names the board does take.
pub(crate) fn carrier_slot_named(
    board: NodeBoard,
    name: &str,
    no_carrier: &str,
) -> Result<Slot, String> {
    if !board.is_carrier() {
        return Err(no_carrier.to_owned());
    }
    slot_named(board, name)
}

/// Where the device's microSD card is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SdForm {
    /// `wartui status` and `wartui sd`: a line printed once.
    Line,
    /// The settings modal's row, redrawn while a format runs, beside a tip that says the rest.
    Row,
}

/// `mib` in GB, MiB / 1024 with one decimal: `58.9`.
pub(crate) fn gb(mib: u32) -> String {
    format!("{:.1}", f64::from(mib) / 1024.0)
}

/// The device's microSD card, as `form` shows it: `53.7 of 58.9 GB free`, or `no slot` for a
/// device with none.
pub(crate) fn sd_text(sd: Option<SdStatus>, form: SdForm) -> String {
    let Some(SdStatus { state, card_mb, free_mb, .. }) = sd else { return "no slot".to_owned() };
    sd_card_text(state, card_mb, free_mb, form)
}

/// A card in `state` of `card_mb` MiB, `free_mb` free, as [`sd_text`] shows it.
pub(crate) fn sd_card_text(
    state: SdState,
    card_mb: u32,
    free_mb: Option<u32>,
    form: SdForm,
) -> String {
    let size = gb(card_mb);
    match (state, form) {
        (SdState::NoCard, _) => "no card".to_owned(),
        (SdState::NoFat32, _) => format!("{size} GB, not FAT32"),
        (SdState::Ready, _) => match free_mb {
            Some(free) => format!("{} of {size} GB free", gb(free)),
            None => format!("{size} GB, FAT32"),
        },
        (SdState::Formatting, SdForm::Line) => "formatting".to_owned(),
        (SdState::Formatting, SdForm::Row) => "formatting…".to_owned(),
        (SdState::Failed, SdForm::Line) => format!("card error ({size} GB)"),
        (SdState::Failed, SdForm::Row) => "card error".to_owned(),
    }
}

/// `bytes` in KB, MB or GB: whole KiB, or MiB and GiB with one decimal as [`gb`] gives them,
/// `1.2 MB`. The unit is the smallest whose rounded value is under 1024, so it never prints
/// `1024 KB` or `1024.0 MB`.
pub(crate) fn bytes_text(bytes: u64) -> String {
    // Ties to even, as `format!` rounds.
    let kib = (bytes as f64 / 1024.0).round_ties_even();
    if kib < 1024.0 {
        return format!("{kib:.0} KB");
    }
    let mib = bytes as f64 / (1024.0 * 1024.0);
    let tenths = (mib * 10.0).round_ties_even();
    if tenths < 10_240.0 {
        format!("{:.1} MB", tenths / 10.0)
    } else {
        format!("{:.1} GB", mib / 1024.0)
    }
}

/// `bytes` in whole KiB, rounded, as `61K`: short enough for three heap figures on one line.
pub(crate) fn kib(bytes: u32) -> String {
    // Ties to even, as `bytes_text` rounds.
    format!("{:.0}K", (f64::from(bytes) / 1024.0).round_ties_even())
}

/// A node's listen counts, a `channel:frames/dwells` per channel in the order sent: `1:900/8
/// 44:0/8`. A channel at `0` frames heard nothing in that many dwells.
pub(crate) fn listen_text(listen: &ListenMsg<'_>) -> String {
    let channels: Vec<String> =
        listen.iter().map(|c| format!("{}:{}/{}", c.channel, c.frames, c.dwells)).collect();
    channels.join(" ")
}

/// What came of a request to calibrate a node's receiver again: `calibrated in 45 ms`, `did not
/// calibrate, 45 ms`, `radio off` or `updating`.
pub(crate) fn recalibrated_text(answer: &Recalibrated) -> String {
    match answer.result {
        Recalibration::Calibrated => format!("calibrated in {} ms", answer.took_ms),
        Recalibration::NotCalibrated => format!("did not calibrate, {} ms", answer.took_ms),
        Recalibration::RadioOff => "radio off".to_owned(),
        Recalibration::Updating => "updating".to_owned(),
    }
}

/// A heartbeat past its node's MAC: counter, epoch, reset cause, capabilities, rail, die,
/// refusals and heap, `#412 e7 power_on 0.7.0;5g · 3.30 V · 52 °C · refused 3/0 · heap 61K used
/// 39K free 68K peak`. The refusals are Wi-Fi's then Bluetooth's as the node counts them, since
/// boot and wrapping. The heap's peak is the most in use since boot. `—` is a failed reading.
pub(crate) fn heartbeat_text(hb: &Heartbeat) -> String {
    format!(
        "#{} e{} {} {} · {} · {} · refused {}/{} · heap {} used {} free {} peak",
        hb.counter,
        hb.epoch,
        hb.reset_cause,
        hb.capabilities,
        hb.vdd,
        hb.die_temp,
        hb.wifi_refused,
        hb.ble_refused,
        kib(hb.heap_used),
        kib(hb.heap_free),
        kib(hb.heap_high_water),
    )
}

/// A node's own view of the bus since boot: its nonzero counts by name, then its two gauges,
/// `bus bad_crc 2 gaps 1 · handler max 14 µs, settle max 3 µs`. All counts zero read `bus clean`.
pub(crate) fn node_bus_text(bus: &NodeBus) -> String {
    let counts: Vec<String> = [
        ("bad_magic", bus.bad_magic),
        ("bad_crc", bus.bad_crc),
        ("bad_len", bus.bad_len),
        ("gaps", bus.gaps),
        ("early", bus.early),
        ("arm_failed", bus.arm_failed),
        ("inbox_full", bus.inbox_full),
        ("out_of_order", bus.out_of_order),
        ("repeats", bus.repeats),
        ("replaced", bus.replaced),
        ("resent", bus.resent),
        ("undelivered", bus.undelivered),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .map(|(name, n)| format!("{name} {}", thousands(u64::from(n))))
    .collect();
    let counts = if counts.is_empty() { "clean".to_owned() } else { counts.join(" ") };
    format!(
        "bus {counts} · handler max {} µs, settle max {} µs",
        thousands(u64::from(bus.handler_max_us)),
        thousands(u64::from(bus.settle_max_us)),
    )
}

/// The device's own chips, after a status line: ` · P4 48 °C`, then ` · C6 45 °C 3.30 V heap 40K
/// free` once the C6 has reported.
fn health_text(health: &BridgeHealth) -> String {
    let c6 = health.radio.map_or_else(String::new, |radio| {
        format!(" · C6 {} {} heap {} free", radio.die_temp, radio.vdd, kib(radio.heap_free))
    });
    format!(" · P4 {}{c6}", health.p4_die_temp)
}

/// A node's record: a heartbeat, a panic, listen counts or a calibration's result this build reads,
/// or its type and length. A heartbeat from another major or minor is not this build's layout past
/// its prefix, even at this length.
fn node_text(label: impl core::fmt::Display, kind: u8, body: &[u8]) -> (&'static str, String) {
    match UpMsg::decode(kind, body) {
        Ok(UpMsg::Heartbeat(hb)) if hb.capabilities.version.compat_with_host().drivable() => {
            ("heartbeat", format!("{label} {} {}", mac::short(&hb.mac), heartbeat_text(&hb)))
        }
        Ok(UpMsg::Panic(panic)) => {
            ("panic", format!("{label} last boot: {}", panic.text.escape_debug()))
        }
        Ok(UpMsg::Listen(listen)) => {
            ("listen", format!("{label} {} {}", mac::short(&listen.mac), listen_text(&listen)))
        }
        Ok(UpMsg::Recalibrated(answer)) => (
            "calibrate",
            format!("{label} {} {}", mac::short(&answer.mac), recalibrated_text(&answer)),
        ),
        _ => ("node", format!("{label} type {kind}, {} bytes", body.len())),
    }
}

/// The device's SD log: `off`, `on · waiting for a card`, `on · writing LOG/00000007.BIN · 1.2 MB
/// written · 0 dropped · 0 errors · longest step 90 µs`, or `no slot` for a device with no card
/// slot. The longest step is the writer's longest stretch without yielding.
pub(crate) fn sd_log_text(sd: Option<SdStatus>) -> String {
    let Some(SdStatus { log, .. }) = sd else { return "no slot".to_owned() };
    if !log.on {
        return "off".to_owned();
    }
    let doing = match log.state {
        // The writer has not said yet.
        SdLogState::Off => return "on".to_owned(),
        SdLogState::Waiting => "waiting for a card".to_owned(),
        SdLogState::Writing => {
            let file = log.file.map_or_else(String::new, |n| format!(" LOG/{n:08}.BIN"));
            format!(
                "writing{file} · {} written · {} dropped · {} errors · longest step {} µs",
                bytes_text(log.written),
                thousands(u64::from(log.dropped)),
                thousands(u64::from(log.errors)),
                thousands(u64::from(log.busy_max_us)),
            )
        }
        SdLogState::Full => "card full".to_owned(),
        SdLogState::Refused => "volume refused".to_owned(),
        SdLogState::Failed => "stopped after a card error".to_owned(),
    };
    format!("on · {doing}")
}

/// The device's SD bus clock: `8 MHz`, `20 MHz`, or `no slot` for a device with no card slot.
pub(crate) fn sd_speed_text(sd: Option<SdStatus>) -> String {
    sd.map_or_else(|| "no slot".to_owned(), |sd| sd.speed.to_string())
}

/// A message from the device as one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MessageText {
    /// What the message is, in a word: `status`, `log`, `fleet`.
    pub(crate) kind: &'static str,
    /// What it says.
    pub(crate) text: String,
}

/// `msg` as one line, naming slots as `board` labels them.
pub(crate) fn message_text(msg: &BridgeToHost, board: NodeBoard) -> MessageText {
    let (kind, text) = match msg {
        BridgeToHost::Ready(Ready { core, rest: Some(rest) }) => (
            "ready",
            format!("{} firmware {} link v{FRAME_VERSION}", mac::full(&core.mac), rest.fw_version),
        ),
        // A build whose rest this host cannot read names only its address and version.
        BridgeToHost::Ready(Ready { core, rest: None }) => {
            ("ready", format!("{} version {}", mac::full(&core.mac), core.version))
        }
        BridgeToHost::Status { rx_count, dropped_tx, uptime_ms, rx_oversize, health, .. } => (
            "status",
            format!(
                "{rx_count} received, {dropped_tx} dropped, {rx_oversize} oversize, up {}s{}",
                uptime_ms / 1000,
                health_text(health),
            ),
        ),
        BridgeToHost::Log { message } => ("log", message.to_string()),
        BridgeToHost::Error { message } => ("error", message.to_string()),
        BridgeToHost::Gps { bytes } => ("gps", format!("{} bytes", bytes.len())),
        BridgeToHost::Update(status) => ("update", hex(status)),
        BridgeToHost::FromNode { slot, kind, body, .. } => {
            node_text(board.label(*slot), *kind, body)
        }
        BridgeToHost::Delivered { id } => ("delivered", format!("record {id} delivered")),
        BridgeToHost::Undelivered { id, reason } => {
            ("undelivered", format!("record {id} undelivered: {reason:?}"))
        }
        BridgeToHost::PowerCycled { slot, outcome } => {
            ("power", power_cycled_text(board, *slot, *outcome))
        }
        BridgeToHost::NodesRestarted { outcome } => {
            ("power", nodes_restarted_text(*outcome).to_owned())
        }
        BridgeToHost::CacheImage(status) => ("cache", hex(status)),
        BridgeToHost::Fleet(report) => (
            "fleet",
            format!("{:?}, pool {}, {} shares", report.mode, report.pool, report.shares.len()),
        ),
        BridgeToHost::SdFormatted { outcome } => ("sd", format!("formatted: {outcome:?}")),
        BridgeToHost::SdFiles { files, end } => {
            let end = end.map_or_else(|| "more follow".to_owned(), |end| format!("{end:?}"));
            ("sd", format!("listed {} files: {end}", files.len()))
        }
        BridgeToHost::SdData { file, offset, bytes } => {
            ("sd", format!("LOG/{file:08}.BIN: {} bytes at {offset}", bytes.len()))
        }
        BridgeToHost::SdRead { file, offset, outcome } => {
            ("sd", format!("read LOG/{file:08}.BIN at {offset}: {outcome:?}"))
        }
        BridgeToHost::SdDeleted { file, outcome } => {
            ("sd", format!("deleted LOG/{file:08}.BIN: {outcome:?}"))
        }
    };
    MessageText { kind, text }
}

/// `bytes` as lowercase hex, two digits each and nothing between.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Format a set as channel numbers, the units every other tool uses.
///
/// Runs collapse to `first-last`, so a contiguous set reads `1-11`.
pub(crate) fn channel_list(set: ChannelSet) -> String {
    let mut out = String::new();
    let mut run: Option<(u8, u8)> = None;
    for idx in set.indices() {
        match run {
            Some((start, end)) if idx == end + 1 => run = Some((start, idx)),
            Some((start, end)) => {
                push_run(&mut out, start, end);
                run = Some((idx, idx));
            }
            None => run = Some((idx, idx)),
        }
    }
    if let Some((start, end)) = run {
        push_run(&mut out, start, end);
    }
    if out.is_empty() { "none".to_owned() } else { out }
}

/// Append one run to `out`: `6`, or `36-48`.
fn push_run(out: &mut String, start: u8, end: u8) {
    use core::fmt::Write as _;
    let first = SCAN_CHANNELS.get(usize::from(start)).copied().unwrap_or(0);
    let last = SCAN_CHANNELS.get(usize::from(end)).copied().unwrap_or(0);
    if !out.is_empty() {
        out.push(',');
    }
    // Writing into a `String` cannot fail.
    let _ = if first == last { write!(out, "{first}") } else { write!(out, "{first}-{last}") };
}

/// Why a board refused an image, by the state its update status gave: the end of `refused the
/// update: …` and `refused the image: …`.
pub(crate) const fn update_state_text(state: UpdateState) -> &'static str {
    match state {
        UpdateState::Idle => "its update session had ended",
        UpdateState::Receiving => "the image was not finished",
        UpdateState::Verified => "it had already verified the image",
        UpdateState::HashMismatch => "the image arrived damaged",
        UpdateState::WrongBoard => "the image is for another board",
        UpdateState::TooLarge => "the image is too large for it",
        UpdateState::FlashError => "writing its flash failed",
        UpdateState::Unknown(_) => "for a reason this wartui does not know",
    }
}

/// What an operator calls a sighting source: the receiver and its radio, "phone Wi-Fi" or "Pager
/// Bluetooth", never the interface or the API its row names. `None` is a source the capture
/// holds no row for, and a radio `None` is one the row leaves blank, as the fleet's does: its
/// nodes hear both.
pub(crate) const fn source_name(
    kind: Option<SourceKind>,
    radio: Option<SourceRadio>,
) -> &'static str {
    match (kind, radio) {
        (None, _) => "another source",
        (Some(SourceKind::Fleet), _) => "nodes",
        (Some(SourceKind::Phone), Some(SourceRadio::Wifi)) => "phone Wi-Fi",
        (Some(SourceKind::Phone), Some(SourceRadio::Bluetooth)) => "phone Bluetooth",
        (Some(SourceKind::Phone), Some(SourceRadio::Cellular)) => "phone cell",
        (Some(SourceKind::Phone), None) => "phone",
        (Some(SourceKind::Pager), Some(SourceRadio::Wifi)) => "Pager Wi-Fi",
        (Some(SourceKind::Pager), Some(SourceRadio::Bluetooth)) => "Pager Bluetooth",
        (Some(SourceKind::Pager), Some(SourceRadio::Cellular)) => "Pager cell",
        (Some(SourceKind::Pager), None) => "Pager",
        (Some(SourceKind::Sim), Some(SourceRadio::Wifi)) => "simulated Wi-Fi",
        (Some(SourceKind::Sim), Some(SourceRadio::Bluetooth)) => "simulated Bluetooth",
        (Some(SourceKind::Sim), Some(SourceRadio::Cellular)) => "simulated cell",
        (Some(SourceKind::Sim), None) => "simulated source",
    }
}

/// What a host source is doing, after its [`source_name`]: its `recorded` sightings while it
/// runs, `1,204, 6 GHz off` while it runs with its 6 GHz off, else why it records none.
pub(crate) fn source_state_text(state: SourceState, recorded: u64) -> String {
    match state {
        SourceState::Running => thousands(recorded),
        SourceState::SixGhzOff => format!("{}, 6 GHz off", thousands(recorded)),
        SourceState::Waiting => "waiting".to_owned(),
        SourceState::Silent => "not answering".to_owned(),
        SourceState::RadioOff => "radio off".to_owned(),
        SourceState::Refused => "not allowed".to_owned(),
        SourceState::Absent => "no radio".to_owned(),
        SourceState::Off => "off".to_owned(),
    }
}

/// Words an everyday screen never says, in lowercase: the board's parts, and states named for
/// them. `sniff` and `sd-log` keep them, being diagnostics.
#[cfg(test)]
pub(crate) const JARGON: [&str; 6] =
    ["bridge", "ch343", "carrier", "host behind", "off bus", "store dropped"];

/// The first of [`JARGON`] in `text`, ignoring case, the chip `C5` as a word of its own, or a
/// stack's word ([`wartui_bridge::reasons::stack_words_in`]). A `:` joins a word, so an address's
/// octet is never read as the chip.
#[cfg(test)]
pub(crate) fn jargon_in(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    if let Some(word) = JARGON.into_iter().find(|word| lower.contains(word)) {
        return Some(word);
    }
    let joined = |c: char| c.is_alphanumeric() || c == ':' || c == '_';
    if text.split(|c: char| !joined(c)).any(|word| word == "C5") {
        return Some("C5");
    }
    wartui_bridge::reasons::stack_words_in(text)
}

/// A stack's own words, for tests that feed them in where a failure starts and check that none
/// reaches a line a screen shows.
#[cfg(test)]
pub(crate) const POISON: &str =
    "GATT status 257 CCCD D-Bus org.bluez.Error.AuthenticationFailed os error 16";

/// The first word of [`POISON`] in `text`, else what [`jargon_in`] finds.
#[cfg(test)]
pub(crate) fn poisoned(text: &str) -> Option<&'static str> {
    ["257", "org.bluez", "AuthenticationFailed", "os error 16"]
        .into_iter()
        .find(|word| text.contains(word))
        .or_else(|| jargon_in(text))
}

#[cfg(test)]
mod tests {
    use wartui_core::space::WARN;

    use wartui_proto::bus::{NodeBoard, Slot};
    use wartui_proto::link::{SdLog, SdLogState, SdState, SdStatus};
    use wartui_proto::mac::Mac;
    use wartui_proto::plan::{ChannelPool, ChannelSet, IndexRun};

    use wartui_proto::bus::{
        Board, Capabilities, DieTemp, Heartbeat, LISTEN_MAX, ListenChannel, ListenMsg,
        NODE_VERSION, NodeBus, PANIC_MAX, PanicMsg, Recalibrated, Recalibration, UpType, Vdd,
    };
    use wartui_proto::link::{BridgeHealth, BridgeToHost, FromNodeBody};
    use wartui_proto::radio_link::RadioHealth;
    use wartui_proto::reset::ResetCause;
    use wartui_proto::sd::SdSpeed;

    use super::{
        MissingSource, RESERVE, SdForm, StopReason, bytes_text, channel_list, heartbeat_text,
        jargon_in, kib, low_space_text, message_text, no_source_text, no_space_text, node_bus_text,
        sd_log_text, sd_speed_text, sd_text, slot_named, slot_range, stop_text, thousands,
    };

    const MAC: Mac = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x84];

    /// A heartbeat from a node on this build, with readings.
    fn heartbeat() -> Heartbeat {
        Heartbeat {
            capabilities: Capabilities::here(Board::Esp32c5),
            mac: MAC,
            counter: 412,
            epoch: 7,
            wifi_refused: 3,
            ble_refused: 0,
            reset_cause: ResetCause::PowerOn,
            vdd: Vdd::from_mv(3300),
            die_temp: DieTemp::from_c(52),
            heap_free: 39 * 1024,
            heap_used: 61 * 1024,
            heap_high_water: 68 * 1024,
            bus: NodeBus::default(),
        }
    }

    /// A record from N8 on a fourteen-node carrier.
    fn from_node(kind: u8, body: &[u8]) -> BridgeToHost {
        BridgeToHost::FromNode {
            slot: Slot::new(1, 0).expect("B1"),
            rx_us: 0,
            kind,
            body: FromNodeBody::from_slice(body).expect("fits"),
        }
    }

    fn status(health: BridgeHealth) -> BridgeToHost {
        BridgeToHost::Status {
            rx_count: 1_200,
            dropped_tx: 3,
            uptime_ms: 123_400,
            rx_oversize: 0,
            queues: wartui_proto::link::QueueStats::new(),
            radio_link: wartui_proto::link::RadioLinkStats::default(),
            host_uart_errors: 0,
            fan: None,
            supply: None,
            pool: wartui_proto::plan::ChannelPool::All,
            planner: wartui_proto::plan::PlanSettings::DEFAULT,
            scan: wartui_proto::fleet::ScanMode::Stopped,
            ble: None,
            present: 0,
            sd: None,
            bluetooth: Default::default(),
            health,
        }
    }

    #[test]
    fn space_texts_fit_58_columns_without_jargon_when_space_runs_out() {
        assert_eq!(
            no_space_text(96 << 20),
            "not enough space: 96 MB free,\na capture needs 256 MB to start"
        );
        let texts = [
            // As the terminal prints it, with what `main` puts ahead of an error.
            format!("Error: {}", no_space_text(RESERVE - 1)),
            low_space_text(WARN - 1, RESERVE),
            stop_text(StopReason::LowSpace { free: RESERVE - 1 }),
            stop_text(StopReason::DiskFull),
            no_source_text(MissingSource::WifiOrCell).to_owned(),
            no_source_text(MissingSource::Bluetooth).to_owned(),
        ];
        for line in texts.iter().flat_map(|text| text.lines()) {
            assert!(line.chars().count() <= 58, "{line}");
            assert_eq!(jargon_in(line), None, "{line}");
            assert!(!line.contains("256 MB free"), "never at the reserve it is under: {line}");
        }
    }

    #[test]
    fn heartbeat_text_prints_each_field_when_node_has_readings() {
        assert_eq!(
            heartbeat_text(&heartbeat()),
            format!(
                "#412 e7 power_on {NODE_VERSION};5g · 3.30 V · 52 °C · refused 3/0 · heap 61K \
                 used 39K free 68K peak"
            )
        );
    }

    #[test]
    fn heartbeat_text_prints_dash_when_readings_failed() {
        let hb = Heartbeat { vdd: Vdd::NONE, die_temp: DieTemp::NONE, ..heartbeat() };
        assert!(heartbeat_text(&hb).contains(";5g · — · — · refused"), "{}", heartbeat_text(&hb));
    }

    #[test]
    fn kib_rounds_to_whole_kib_when_bytes_fall_between() {
        assert_eq!(kib(0), "0K");
        assert_eq!(kib(1_535), "1K");
        assert_eq!(kib(1_537), "2K");
        assert_eq!(kib(400 * 1024), "400K");
    }

    #[test]
    fn node_bus_text_reads_clean_when_counts_are_zero() {
        let bus = NodeBus { handler_max_us: 14, settle_max_us: 3, ..NodeBus::default() };
        assert_eq!(node_bus_text(&bus), "bus clean · handler max 14 µs, settle max 3 µs");
    }

    #[test]
    fn node_bus_text_names_nonzero_counts_when_bus_saw_faults() {
        let bus = NodeBus {
            bad_crc: 2,
            gaps: 1,
            undelivered: 1_200,
            handler_max_us: 14,
            settle_max_us: 3,
            ..NodeBus::default()
        };
        assert_eq!(
            node_bus_text(&bus),
            "bus bad_crc 2 gaps 1 undelivered 1,200 · handler max 14 µs, settle max 3 µs"
        );
    }

    #[test]
    fn message_text_names_heartbeat_by_slot_and_address_tail_when_body_decodes() {
        let said = message_text(
            &from_node(UpType::Heartbeat.as_u8(), &heartbeat().encode()),
            NodeBoard::Carrier14,
        );
        assert_eq!(said.kind, "heartbeat");
        assert_eq!(said.text, format!("N8 57:84 {}", heartbeat_text(&heartbeat())));
    }

    #[test]
    fn message_text_prints_type_and_length_when_heartbeat_does_not_decode() {
        let board = NodeBoard::Carrier14;
        let mut short = heartbeat().encode().to_vec();
        short.truncate(14);
        let said = message_text(&from_node(UpType::Heartbeat.as_u8(), &short), board);
        assert_eq!((said.kind, said.text.as_str()), ("node", "N8 type 1, 14 bytes"));
        // Full length, but another minor's layout past the prefix.
        let minor = NODE_VERSION.minor + 1;
        let version = wartui_proto::bus::Version { minor, ..NODE_VERSION };
        let ahead = Heartbeat {
            capabilities: Capabilities { version, ..Capabilities::here(Board::Esp32c5) },
            ..heartbeat()
        };
        let said = message_text(&from_node(UpType::Heartbeat.as_u8(), &ahead.encode()), board);
        assert_eq!((said.kind, said.text.as_str()), ("node", "N8 type 1, 63 bytes"));
    }

    #[test]
    fn incompatible_text_never_says_bridge_when_given_any_standing() {
        use wartui_proto::link::{End, Standing};
        let host = wartui_proto::bus::Version::new(3, 1, 0);
        let standings = [
            Standing::Same,
            Standing::Fewer { older: End::Bridge },
            Standing::Fewer { older: End::Host },
            Standing::Apart { older: End::Bridge },
            Standing::Apart { older: End::Host },
            Standing::OtherBuild,
        ];
        for standing in standings {
            let text = super::incompatible_text(host, host, standing);
            assert!(text.contains("device"), "{standing:?}: {text}");
            assert!(!text.to_lowercase().contains("bridge"), "{standing:?}: {text}");
        }
        for older in [End::Bridge, End::Host] {
            let text = super::minor_apart_text(host, host, older);
            assert!(text.contains("device"), "{older:?}: {text}");
            assert!(!text.to_lowercase().contains("bridge"), "{older:?}: {text}");
        }
    }

    #[test]
    fn incompatible_text_names_update_device_when_device_is_older() {
        use wartui_proto::link::{End, Standing};
        let (device, host) =
            (wartui_proto::bus::Version::new(2, 0, 0), wartui_proto::bus::Version::new(3, 0, 0));
        let text = super::incompatible_text(device, host, Standing::Apart { older: End::Bridge });
        assert!(text.starts_with("run `wartui update-device`: device firmware 2.0.0"), "{text}");
        let note = super::minor_apart_text(device, host, End::Bridge);
        assert_eq!(note, "update-device: device 2.0.0 is older than wartui 3.0.0");
    }

    #[test]
    fn message_text_names_address_and_version_when_ready_rest_is_unread() {
        let core = wartui_proto::link::ReadyCore {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
            image: [0; 32],
            version: wartui_proto::bus::Version::new(3, 1, 0),
            trial: wartui_proto::link::Trial::Settled,
            uptime_ms: 10,
        };
        let ready = BridgeToHost::Ready(wartui_proto::link::Ready { core, rest: None });
        let said = message_text(&ready, NodeBoard::Carrier14);
        assert_eq!((said.kind, said.text.as_str()), ("ready", "02:00:5E:10:44:C0 version 3.1.0"));
    }

    #[test]
    fn message_text_names_last_boot_when_panic_decodes() {
        let mut body = [0; PANIC_MAX];
        let msg = PanicMsg { mac: MAC, text: "src/main.rs:1:1: oops\nmore" };
        let len = msg.encode_into(&mut body).expect("fits");
        let said =
            message_text(&from_node(UpType::Panic.as_u8(), &body[..len]), NodeBoard::Carrier14);
        assert_eq!(said.kind, "panic");
        // On one line, as `sd-log --verbose` prints a device's last panic.
        assert_eq!(said.text, "N8 last boot: src/main.rs:1:1: oops\\nmore");
    }

    #[test]
    fn message_text_names_each_channel_when_listen_decodes() {
        let heard = ListenChannel {
            channel: 1,
            dwells: 8,
            frames: 900,
            beacons: 120,
            weakest_rssi: Some(-91),
            noise_floor_min: Some(-97),
            noise_floor_max: Some(-95),
        };
        let deaf = ListenChannel {
            channel: 44,
            frames: 0,
            beacons: 0,
            weakest_rssi: None,
            noise_floor_min: None,
            noise_floor_max: None,
            ..heard
        };
        let mut body = [0; LISTEN_MAX];
        let len = ListenMsg::encode_into(MAC, [heard, deaf], &mut body).expect("fits");
        let said =
            message_text(&from_node(UpType::Listen.as_u8(), &body[..len]), NodeBoard::Carrier14);
        assert_eq!(said.kind, "listen");
        assert_eq!(said.text, format!("N8 {} 1:900/8 44:0/8", wartui_proto::mac::short(&MAC)));
    }

    #[test]
    fn message_text_says_what_came_of_it_when_node_answers_a_calibration_request() {
        for (result, took_ms, want) in [
            (Recalibration::Calibrated, 45, "calibrated in 45 ms"),
            (Recalibration::NotCalibrated, 45, "did not calibrate, 45 ms"),
            (Recalibration::RadioOff, 0, "radio off"),
            (Recalibration::Updating, 0, "updating"),
        ] {
            let body = Recalibrated { mac: MAC, result, took_ms }.encode();
            let said =
                message_text(&from_node(UpType::Recalibrated.as_u8(), &body), NodeBoard::Carrier14);
            assert_eq!(said.kind, "calibrate");
            assert_eq!(said.text, format!("N8 {} {want}", wartui_proto::mac::short(&MAC)));
        }
    }

    #[test]
    fn message_text_appends_bridge_health_when_status_carries_it() {
        let radio = RadioHealth {
            die_temp: DieTemp::from_c(45),
            vdd: Vdd::from_mv(3300),
            heap_used: 60 * 1024,
            heap_free: 40 * 1024,
            heap_high_water: 70 * 1024,
        };
        let health = BridgeHealth { p4_die_temp: DieTemp::from_c(48), radio: Some(radio) };
        let said = message_text(&status(health), NodeBoard::Carrier14);
        assert_eq!(
            said.text,
            "1200 received, 3 dropped, 0 oversize, up 123s · P4 48 °C · C6 45 °C 3.30 V heap 40K \
             free"
        );
    }

    #[test]
    fn message_text_leaves_c6_out_when_status_has_no_radio_health() {
        let said = message_text(&status(BridgeHealth::default()), NodeBoard::Carrier14);
        assert_eq!(said.text, "1200 received, 3 dropped, 0 oversize, up 123s · P4 —");
    }

    /// A "64 GB" card: 60,350 MiB, 58.9 GB.
    fn card(state: SdState, free_mb: Option<u32>) -> Option<SdStatus> {
        Some(SdStatus::card(state, 60_350, free_mb))
    }

    /// A ready card whose log is `log`.
    fn logging(log: SdLog) -> Option<SdStatus> {
        Some(SdStatus { log, ..SdStatus::card(SdState::Ready, 60_350, Some(55_000)) })
    }

    #[test]
    fn sd_log_text_names_each_state_when_setting_is_on() {
        let on = |state| sd_log_text(logging(SdLog { on: true, state, ..SdLog::OFF }));
        assert_eq!(on(SdLogState::Waiting), "on · waiting for a card");
        assert_eq!(on(SdLogState::Full), "on · card full");
        assert_eq!(on(SdLogState::Refused), "on · volume refused");
        assert_eq!(on(SdLogState::Failed), "on · stopped after a card error");
        assert_eq!(on(SdLogState::Off), "on");
    }

    #[test]
    fn sd_log_text_names_file_and_counts_when_writing() {
        let log = SdLog {
            on: true,
            state: SdLogState::Writing,
            file: Some(7),
            written: 1_258_291,
            dropped: 0,
            errors: 1_200,
            busy_max_us: 90,
        };
        assert_eq!(
            sd_log_text(logging(log)),
            "on · writing LOG/00000007.BIN · 1.2 MB written · 0 dropped · 1,200 errors · longest step \
             90 µs"
        );
    }

    #[test]
    fn sd_log_text_reads_off_or_no_slot_when_setting_is_off_or_bridge_has_no_slot() {
        assert_eq!(sd_log_text(logging(SdLog::OFF)), "off");
        // Off is the setting, whatever the writer is still finishing.
        let closing = SdLog { state: SdLogState::Writing, file: Some(3), ..SdLog::OFF };
        assert_eq!(sd_log_text(logging(closing)), "off");
        assert_eq!(sd_log_text(None), "no slot");
    }

    #[test]
    fn sd_speed_text_names_speed_or_no_slot_when_bridge_reports_a_card_or_none() {
        assert_eq!(sd_speed_text(card(SdState::NoCard, None)), "8 MHz");
        let fast = SdStatus { speed: SdSpeed::Mhz20, ..SdStatus::card(SdState::NoCard, 0, None) };
        assert_eq!(sd_speed_text(Some(fast)), "20 MHz");
        assert_eq!(sd_speed_text(None), "no slot");
    }

    #[test]
    fn bytes_text_switches_unit_when_past_1_mb_and_1024_mb() {
        assert_eq!(bytes_text(0), "0 KB");
        assert_eq!(bytes_text(12_800), "12 KB");
        assert_eq!(bytes_text(1_258_291), "1.2 MB");
        assert_eq!(bytes_text(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
    }

    #[test]
    fn bytes_text_switches_unit_when_rounding_reaches_1024() {
        assert_eq!(bytes_text(1023 * 1024), "1023 KB");
        assert_eq!(bytes_text(1_048_570), "1.0 MB", "just under 1 MiB");
        assert_eq!(bytes_text(1024 * 1024), "1.0 MB");
        assert_eq!(bytes_text(1_073_741_823), "1.0 GB", "just under 1 GiB");
    }

    #[test]
    fn sd_text_names_each_state_when_printed_as_a_line() {
        let line = |sd| sd_text(sd, SdForm::Line);
        let no_card = SdStatus::card(SdState::NoCard, 0, None);
        assert_eq!(line(None), "no slot");
        assert_eq!(line(Some(no_card)), "no card");
        assert_eq!(line(card(SdState::NoFat32, None)), "58.9 GB, not FAT32");
        assert_eq!(line(card(SdState::Ready, Some(55_000))), "53.7 of 58.9 GB free");
        assert_eq!(line(card(SdState::Ready, None)), "58.9 GB, FAT32");
        assert_eq!(line(card(SdState::Formatting, None)), "formatting");
        assert_eq!(line(card(SdState::Failed, None)), "card error (58.9 GB)");
    }

    #[test]
    fn sd_text_shortens_formatting_and_error_when_drawn_as_a_row() {
        let row = |sd| sd_text(sd, SdForm::Row);
        assert_eq!(row(card(SdState::Formatting, None)), "formatting…");
        assert_eq!(row(card(SdState::Failed, None)), "card error");
        // The rest read as the line does.
        assert_eq!(row(card(SdState::Ready, Some(55_000))), "53.7 of 58.9 GB free");
        assert_eq!(row(None), "no slot");
    }

    #[test]
    fn sd_text_rounds_to_one_decimal_when_size_is_not_whole_gb() {
        let sd = Some(SdStatus::card(SdState::NoFat32, 30_436, None));
        assert_eq!(sd_text(sd, SdForm::Line), "29.7 GB, not FAT32");
    }

    #[test]
    fn source_name_says_receiver_and_radio_without_jargon_when_any_source_is_named() {
        use wartui_core::record::{SourceKind, SourceRadio};

        assert_eq!(
            super::source_name(Some(SourceKind::Phone), Some(SourceRadio::Wifi)),
            "phone Wi-Fi"
        );
        assert_eq!(
            super::source_name(Some(SourceKind::Pager), Some(SourceRadio::Bluetooth)),
            "Pager Bluetooth"
        );
        assert_eq!(
            super::source_name(Some(SourceKind::Phone), Some(SourceRadio::Cellular)),
            "phone cell"
        );
        assert_eq!(super::source_name(Some(SourceKind::Fleet), None), "nodes");
        assert_eq!(super::source_name(None, Some(SourceRadio::Wifi)), "another source");
        let kinds = [
            None,
            Some(SourceKind::Fleet),
            Some(SourceKind::Pager),
            Some(SourceKind::Phone),
            Some(SourceKind::Sim),
        ];
        let radios = [
            None,
            Some(SourceRadio::Wifi),
            Some(SourceRadio::Bluetooth),
            Some(SourceRadio::Cellular),
        ];
        for kind in kinds {
            for radio in radios {
                let name = super::source_name(kind, radio);
                assert_eq!(jargon_in(name), None, "{name}");
                assert!(name.len() <= 20, "{name} fits a report's column");
            }
        }
    }

    #[test]
    fn jargon_finds_chip_and_part_names_when_text_holds_them() {
        assert_eq!(jargon_in("N7 C5 57:84"), Some("C5"));
        assert_eq!(jargon_in("the device's CH343"), Some("ch343"));
        assert_eq!(jargon_in("N7 host behind"), Some("host behind"));
        // An address's octet, a longer word and a hex number are not the chip.
        assert_eq!(jargon_in("02:00:5E:10:44:C5 0xC5 C5s N7"), None);
    }

    #[test]
    fn slot_named_names_device_size_when_refusing_a_name() {
        let refused = slot_named(NodeBoard::Carrier10, "N11").expect_err("past the board");
        assert!(refused.contains("this 10-node device"), "{refused}");
        assert_eq!(jargon_in(&refused), None, "{refused}");
    }

    #[test]
    fn slot_named_refuses_name_with_range_when_board_does_not_take_it() {
        assert_eq!(slot_named(NodeBoard::Carrier14, "n14"), Ok(Slot::new(1, 6).expect("B7")));
        let refused = slot_named(NodeBoard::Carrier14, "N15").expect_err("past the board");
        assert!(refused.contains("N1 to N14"), "{refused}");
    }

    #[test]
    fn slot_range_names_first_and_last_slot_when_board_is_a_carrier() {
        assert_eq!(slot_range(NodeBoard::Carrier6), "N1 to N6");
        assert_eq!(slot_range(NodeBoard::Carrier14), "N1 to N14");
    }

    #[test]
    fn slot_range_names_none_when_there_is_no_carrier() {
        assert_eq!(slot_range(NodeBoard::NoCarrier), "none");
    }

    #[test]
    fn thousands_separates_groups_when_number_exceeds_999() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000), "1,000");
    }

    #[test]
    fn channel_list_formats_indices_as_channel_numbers_when_given_index_runs() {
        // Indices into SCAN_CHANNELS belong to the wire format, not the screen.
        assert_eq!(channel_list(ChannelSet::from_run(IndexRun::new(0, 0))), "1");
        assert_eq!(channel_list(ChannelSet::from_run(IndexRun::new(0, 10))), "1-11");
        assert_eq!(channel_list(ChannelSet::from_run(IndexRun::new(14, 38))), "36-165");
    }

    #[test]
    fn channel_list_formats_channels_as_compact_runs_when_channel_set_is_scattered() {
        assert_eq!(channel_list(ChannelPool::Us.channels()), "1-11,36-165");
        let mut comb = ChannelSet::empty();
        for idx in [0, 2, 4, 14, 15] {
            comb.insert(idx);
        }
        assert_eq!(channel_list(comb), "1,3,5,36-40");
        assert_eq!(channel_list(ChannelSet::empty()), "none");
    }
}
