//! `wartui status` — ask the device how it is doing.
//!
//! The only command that proves the link works in both directions, which makes
//! it the first thing to reach for when records are not arriving: a bridge that
//! answers is listening, and one that does not is either wedged or not there.
//!
//! `dropped_tx` is the number worth watching: frames the bridge threw away because
//! they arrived faster than the host drained the link — a host not reading,
//! or a burst too big to queue — so observations lost between the bridge and the
//! host rather than on the node bus.
//!
//! `oversize` counts node records the bridge dropped for being longer than any node of
//! this build sends: a node on another build.
//!
//! `fan` is the carrier's lid fan: the duty the bridge runs and keeps, and its speed. `supply`,
//! shown only once the bridge has taken the node supply as lost, or as dipped, since it booted,
//! counts the losses and says when the last began and how long it lasted, or that it lasts still.
//! A loss from before the radio's last restart has no time on the radio's clock, so it says only
//! that. The line fits 58 columns, the Linux handheld's width. `sd card` is the bridge's microSD
//! card: its size and free space, `not FAT32` for a card `wartui sd format` has to format first,
//! `no card`, or `no slot` for a bridge that drives none. `sd log` is the bridge's log on that
//! card: the setting, then what its writer is doing. `channels` is the channel pool the bridge
//! holds, which its planner deals, and `planner` the deal it uses and the sparse node count the
//! weighted deal takes. `slots` names the slots the bridge counts a node in, as the operator reads
//! them on its board. `scan`, `bluetooth` and the `share` lines are the planner's: its mode, the
//! node it picked for Bluetooth, and each node's share, from the `Fleet` report the bridge sends
//! behind every `Status`.
//!
//! `host` and `pairing` are the Bluetooth host link, labeled apart from `bluetooth`, which is the
//! node scanning Bluetooth. `host` is who the bridge serves, USB or a Bluetooth host, and the
//! Bluetooth host connected, if any. `pairing` is the pairing window and the bonds the bridge
//! keeps. The C6's pairing counters go with the other diagnostics.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, bail};
use clap::Args as ClapArgs;
use wartui_app::ops::{self, LinkError, NotReady, ReadyNotice, Request, Status};
use wartui_bridge::{BridgeInfo, LinkHandle, SendError};
use wartui_core::engine::board_text;
use wartui_proto::bus::{MAX_SLOTS, NodeBoard, Slot};
use wartui_proto::fan::FanStats;
use wartui_proto::fleet::{Report, ScanMode};
use wartui_proto::link::{
    BRIDGE_VERSION, BluetoothStatus, BridgeHealth, Central, HOST_SILENCE_SECS, HostOwner,
    PairWindow, QueueStat, QueueStats, RadioInfo, RadioLinkStats, Standing, SupplyStats,
};
use wartui_proto::mac;
use wartui_proto::plan::PlanSettings;
use wartui_proto::radio_link::BleCounters;

use crate::text::{SdForm, kib, sd_log_text, sd_speed_text, sd_text};

#[derive(ClapArgs)]
pub struct Args {
    /// The device, as a serial port's path, its address, or the end of it (`00:08`). Detected
    /// if omitted.
    #[arg(long = "device", value_name = "PATH|MAC")]
    pub(crate) bridge: Option<String>,

    #[command(flatten)]
    link_flag: crate::config::LinkFlag,

    /// Read the remembered device from this file instead of the default `wartui.toml`. A file
    /// that does not load is no device remembered. Never written; see
    /// `crates/wartui/README.md` § "Config file".
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Ask the simulator instead of hardware.
    #[arg(
        long,
        value_name = "NODES",
        num_args = 0..=1,
        default_missing_value = "3",
        value_parser = crate::sim_nodes(),
        conflicts_with = "link"
    )]
    sim: Option<u8>,
}

pub async fn run(args: Args) -> Result<()> {
    let (mut link, over) = super::open_remembered(
        args.bridge.as_deref(),
        args.sim,
        args.link_flag.link,
        args.config.as_deref(),
    )?;

    // The bridge announces itself on connect, so waiting for that keeps a status
    // request from going into a port nobody is listening on. The timeout is itself an
    // answer: it names the port and what to do about each cause.
    let Some(info) = wait_for_ready(&mut link, over, super::connect_wait(over)).await? else {
        bail!("{}", super::no_bridge_notice(args.bridge.as_deref(), over).await)
    };
    println!("device     {}, firmware {}", mac::full(&info.mac), info.fw_version);
    if let Standing::Fewer { older } = info.standing() {
        println!(
            "note       {}",
            crate::text::minor_apart_text(info.version, BRIDGE_VERSION, older)
        );
    }
    println!("board      {}", board_line(info.node_board));
    println!("{}", super::last_reset_line(&info));
    // A split bridge's radio restarts on its own, and this is where its reason shows.
    if let Some(radio) = &info.radio {
        println!("{}", radio_line(radio));
    }

    let (status, plan) = ops::status_and_plan(&mut link, ops::REPLY_TIMEOUT, &mut print_fault)
        .await
        .map_err(|error| link_error(error, NO_STATUS))?;

    let Status {
        rx_count,
        dropped_tx,
        uptime_ms,
        rx_oversize,
        queues,
        radio_link,
        host_uart_errors,
        fan,
        supply,
        pool,
        planner,
        scan,
        ble,
        present,
        sd,
        bluetooth,
        health,
    } = status;

    println!("received   {rx_count} records");
    println!("dropped    {dropped_tx} frames");
    println!("oversize   {rx_oversize} records");
    println!("uptime     {}", human_uptime(uptime_ms));
    println!("fan        {}", fan_text(fan));
    if let Some(text) = supply_text(supply, uptime_ms) {
        println!("supply     {text}");
    }
    println!("die temp   {}", die_text(&health));
    println!("radio rail {}", radio_health_text(&health));
    println!("sd card    {}", sd_text(sd, SdForm::Line));
    println!("sd log     {}", sd_log_text(sd));
    println!("sd speed   {}", sd_speed_text(sd));
    println!("channels   {pool}");
    println!("planner    {}", planner_text(planner));
    println!("scan       {}", scan_text(scan));
    println!("bluetooth  {}", ble_text(info.node_board, ble));
    println!("host       {}", host_text(&bluetooth));
    println!("pairing    {}", pairing_text(&bluetooth));
    println!("phones     {}", wardrive_esp_text(&bluetooth));
    println!("slots      {}", slots_text(info.node_board, present));
    for line in plan_lines(info.node_board, plan.as_ref()) {
        println!("{line}");
    }
    for line in diagnostic_lines(&queues, &radio_link, host_uart_errors) {
        println!("{line}");
    }
    println!("{}", counters_line(&bluetooth.counters));

    if dropped_tx > 0 {
        // Cumulative since the bridge booted, and one left powered with nothing
        // attached drops everything it hears — so a large number is not a fault.
        println!(
            "\n{dropped_tx} frames were discarded over those {}, because a host was \n\
             not reading or a burst arrived faster than the link could drain it. That \n\
             includes any time the device spent powered with nothing attached. \n\
             `wartui run` reports drops from the moment it connects, which is the \n\
             number that says whether a capture lost data.",
            human_uptime(uptime_ms)
        );
    }
    if let Some(note) = silence_note(rx_count, rx_oversize) {
        println!("\n{note}");
    }

    Ok(())
}

/// The lid fan's duty and speed, or why there is none.
pub(crate) fn fan_text(fan: Option<FanStats>) -> String {
    match fan {
        Some(FanStats { duty, rpm: Some(rpm) }) => format!("{duty}, {rpm} rpm"),
        // The bridge reads its tach for a second after boot before it has a speed.
        Some(FanStats { duty, rpm: None }) => format!("{duty}, rpm not read yet"),
        None => "no lid fan".to_owned(),
    }
}

/// The node supply's losses since the bridge booted, the last one's age and how long it lasted:
/// `lost 2×, last 1h 3m ago, for 2.1 s`. `None` with none lost, or no carrier.
///
/// A loss stamped 0 came before the radio's current life, so its age and length are unknown:
/// `lost 2×, last before radio restart`. Every form fits 58 columns behind the label.
pub(crate) fn supply_text(supply: Option<SupplyStats>, uptime_ms: u32) -> Option<String> {
    let supply = supply.filter(|supply| supply.lost > 0)?;
    let mut text = match supply.lost {
        1 => "lost once".to_owned(),
        n => format!("lost {n}×"),
    };
    let lost_at = supply.lost_at_ms;
    match lost_at {
        Some(0) => text.push_str(", last before radio restart"),
        Some(lost_at) => text
            .push_str(&format!(", last {} ago", human_uptime(uptime_ms.saturating_sub(lost_at)))),
        None => {}
    }
    if supply.out {
        text.push_str(", out now");
    } else if let Some(back) = lost_at
        .filter(|lost| *lost != 0)
        .zip(supply.back_at_ms)
        .and_then(|(lost, back)| back.checked_sub(lost))
    {
        text.push_str(&format!(", for {}", outage_text(back)));
    }
    Some(text)
}

/// How long an outage lasted: tenths of a second under a minute, else as an uptime reads.
fn outage_text(ms: u32) -> String {
    if ms < 60_000 { format!("{:.1} s", f64::from(ms) / 1000.0) } else { human_uptime(ms) }
}

/// The die temperature of each chip on the bridge, the P4 as `main`: `main 48 °C · radio 45 °C`.
/// The radio's waits for its first report, which it sends every 10 s once its Bluetooth
/// controller is up.
pub(crate) fn die_text(health: &BridgeHealth) -> String {
    match health.radio {
        Some(radio) => format!("main {} · radio {}", health.p4_die_temp, radio.die_temp),
        None => format!("main {} · radio not reported yet", health.p4_die_temp),
    }
}

/// The radio's 3.3 V rail and heap: `3.30 V · heap 64K used 40K free 104K peak`.
pub(crate) fn radio_health_text(health: &BridgeHealth) -> String {
    health.radio.map_or_else(
        || "not reported yet".to_owned(),
        |radio| {
            format!(
                "{} · heap {} used {} free {} peak",
                radio.vdd,
                kib(radio.heap_used),
                kib(radio.heap_free),
                kib(radio.heap_high_water)
            )
        },
    )
}

/// What the bridge's planner is asked to scan.
pub(crate) const fn scan_text(scan: ScanMode) -> &'static str {
    match scan {
        ScanMode::Stopped => "stopped",
        ScanMode::Wifi => "wifi",
        ScanMode::WifiBluetooth => "wifi + bluetooth",
    }
}

/// The deal the bridge's planner uses and its sparse node count: `weighted, sparse nodes auto`.
pub(crate) fn planner_text(planner: PlanSettings) -> String {
    format!("{}, sparse nodes {}", planner.planner, planner.sparse_nodes)
}

/// The slot the bridge's planner gave the Bluetooth scan, by its label, or `none`.
pub(crate) fn ble_text(board: NodeBoard, ble: Option<Slot>) -> String {
    ble.map_or_else(|| "none".to_owned(), |slot| board.label(slot).to_string())
}

/// Who the bridge serves, and the Bluetooth host connected, if any: `bluetooth` when that host
/// holds the bridge, or after a `;` when USB holds it or the host is not let in.
pub(crate) fn host_text(status: &BluetoothStatus) -> String {
    let owner = status.owner.name();
    match (status.owner, &status.central) {
        (_, None) => owner.to_owned(),
        (HostOwner::Bluetooth, Some(central)) => format!("{owner}, {}", central_text(central)),
        (_, Some(central)) => {
            format!("{owner}; a Bluetooth host is connected, {}", central_text(central))
        }
    }
}

/// Whether a connected Bluetooth host may be served: the bridge serves only one that is both.
const fn trust_text(central: &Central) -> &'static str {
    match (central.encrypted, central.bonded) {
        (true, true) => "encrypted and bonded",
        (true, false) => "encrypted, not bonded",
        (false, true) => "bonded, not encrypted",
        (false, false) => "not encrypted or bonded",
    }
}

/// A connected Bluetooth host: whether it may be served, and its link.
fn central_text(central: &Central) -> String {
    let mut text = format!("{}, MTU {}", trust_text(central), central.mtu);
    match central.phy {
        0 => {}
        1 => text.push_str(", 1M PHY"),
        2 => text.push_str(", 2M PHY"),
        3 => text.push_str(", Coded PHY"),
        other => text.push_str(&format!(", PHY {other}")),
    }
    if central.interval_us > 0 {
        text.push_str(&format!(", {} ms interval", millis(central.interval_us)));
    }
    text
}

/// Microseconds as milliseconds, with a decimal only when it carries one: `7.5`, `30`.
fn millis(us: u32) -> String {
    let text = format!("{:.2}", f64::from(us) / 1000.0);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The pairing window, then the bonds the bridge keeps.
pub(crate) fn pairing_text(status: &BluetoothStatus) -> String {
    let window = match status.window {
        PairWindow::Closed => "closed".to_owned(),
        PairWindow::Open { secs } => format!("open for {secs} s more"),
        PairWindow::UntilBonded => "open until a host pairs".to_owned(),
    };
    format!("{window}, {}", bonds_text(status.bonds))
}

/// The value of the `phones` line: whether the bridge lets phones link to it as a WardriveESP
/// board.
pub(crate) const fn wardrive_esp_text(status: &BluetoothStatus) -> &'static str {
    if status.wardrive_esp { "wardrive esp on" } else { "wardrive esp off" }
}

/// The bonds the bridge keeps, counted.
pub(crate) fn bonds_text(bonds: u8) -> String {
    match bonds {
        0 => "no bond stored".to_owned(),
        1 => "1 bond stored".to_owned(),
        n => format!("{n} bonds stored"),
    }
}

/// The C6's Bluetooth host counters, since it booted.
fn counters_line(c: &BleCounters) -> String {
    let last = match c.last_disconnect {
        0 => "none".to_owned(),
        code => format!("0x{code:02x}"),
    };
    format!(
        "  bluetooth host  pairings {}  failed_pairings {}  unbonded_kicks {}  \
         last_disconnect {last}  resynced_bytes {}  dropped_writes {}",
        c.pairings, c.failed_pairings, c.unbonded_kicks, c.resynced_bytes, c.dropped_writes
    )
}

/// The bridge's plan, a line per share by `board`'s slot labels, then the channels of the pool
/// no node can take. `shares     none` while no node holds one, and `not reported` with no report.
pub(crate) fn plan_lines(board: NodeBoard, plan: Option<&Report>) -> Vec<String> {
    let Some(plan) = plan else { return vec!["shares     not reported".to_owned()] };
    if plan.shares.is_empty() {
        return vec!["shares     none".to_owned()];
    }
    let mut lines: Vec<String> = plan
        .shares
        .iter()
        .map(|share| {
            let held = if share.ble {
                "bluetooth".to_owned()
            } else {
                let count = share.channels.len();
                let unit = if count == 1 { "channel" } else { "channels" };
                format!("{count} {unit}  {}", crate::text::channel_list(share.channels))
            };
            format!("share      {:<4} {held}", board.label(share.slot).to_string())
        })
        .collect();
    if !plan.unreachable.is_empty() {
        lines.push(format!(
            "unswept    {}, which no node can take",
            crate::text::channel_list(plan.unreachable)
        ));
    }
    lines
}

/// The slots `present` names, as `board` labels them, or `none`.
fn slots_text(board: NodeBoard, present: u32) -> String {
    let labels: Vec<String> = (0..MAX_SLOTS as u8)
        .filter_map(Slot::from_u8)
        .filter(|slot| present & slot.bit() != 0)
        .map(|slot| board.label(slot).to_string())
        .collect();
    if labels.is_empty() { "none".to_owned() } else { labels.join(" ") }
}

/// How many nodes the bridge holds, and the slots it drives: `14-node device, N1 to N14`.
fn board_line(board: NodeBoard) -> String {
    let text = board_text(board);
    if !board.is_carrier() {
        return text;
    }
    format!("{text}, {}", crate::text::slot_range(board))
}

/// The radio coprocessor behind a split bridge.
fn radio_line(radio: &RadioInfo) -> String {
    format!(
        "radio      {}, firmware {}, reset {:?}, last phase {:?}",
        mac::full(&radio.mac),
        radio.fw_version,
        radio.reset_cause,
        radio.last_phase
    )
}

/// One line per reported queue, the UART link's counters, then the host link's line errors.
fn diagnostic_lines(queues: &QueueStats, s: &RadioLinkStats, host_uart_errors: u32) -> Vec<String> {
    let mut lines: Vec<String> = queues.iter().map(queue_line).collect();
    lines.push(format!(
        "  radio link  packets {}  crc_fail {}  bad_magic {}  seq_gap {}  uart_errors {}  \
         radio_crc_fail {}  radio_bad_magic {}  radio_seq_gap {}  radio_uart_errors {}",
        s.packets,
        s.crc_fail,
        s.bad_magic,
        s.seq_gap,
        s.uart_errors,
        s.radio_crc_fail,
        s.radio_bad_magic,
        s.radio_seq_gap,
        s.radio_uart_errors,
    ));
    lines.push(format!("  host link   uart_errors {host_uart_errors}"));
    lines
}

fn queue_line(stat: &QueueStat) -> String {
    format!(
        "  queue {}  {}/{} bytes  dropped {}",
        stat.queue.name(),
        stat.high_water,
        stat.capacity,
        stat.dropped
    )
}

/// What to say when no node's record has reached the bridge, or `None` when one has.
///
/// An oversize record comes from a node on another build, so a bridge that has counted only
/// those has a node that needs updating.
fn silence_note(rx_count: u32, rx_oversize: u32) -> Option<String> {
    if rx_count > 0 {
        return None;
    }
    let heard = if rx_oversize > 0 {
        "A node is sending records too long for this build; update it with `wartui update-nodes`."
    } else {
        "The device has had no record from a node."
    };
    Some(format!("{heard} Check the nodes are powered and wired to the device's node bus."))
}

/// The bridge's announcement over `over` within `within`, or why the link went down first.
/// `None` when the wait runs out with no failure to name (`wartui_app::ops::ready`).
pub(crate) async fn wait_for_ready(
    link: &mut LinkHandle,
    over: crate::config::Link,
    within: Duration,
) -> Result<Option<BridgeInfo>> {
    match wait_for_ready_or_why(link, over, within).await.ready {
        Ok(info) => Ok(info),
        Err(why) => bail!("{}", not_ready_text(why)),
    }
}

/// [`wait_for_ready`], keeping why it ended and whether a frame arrived that failed the frame
/// check: a bridge running firmware from before the frozen core. Each pairing notice goes to
/// standard error as it comes.
pub(crate) async fn wait_for_ready_or_why(
    link: &mut LinkHandle,
    over: crate::config::Link,
    within: Duration,
) -> ops::ReadyWaited {
    let mut notice = |notice: ReadyNotice| match notice {
        ReadyNotice::Pairing(text) | ReadyNotice::Through(text) => eprintln!("{text}"),
    };
    ops::ready(link, over, within, crate::CONNECT_NOTICE_AFTER, &mut notice).await
}

/// Why a wait that announced the OS's pairing dialog ran out, when no failure is retried.
const PAIRING_RAN_OUT: &str =
    "no answer after waiting on the OS's pairing dialog; run the command again";

/// Why a wait ran out after the subscription that waited on the pairing went through, when no
/// failure is retried. The pairing stretched the deadline, so the usual no-bridge notice's wait
/// would understate it.
fn ready_ran_out() -> String {
    format!(
        "the device did not answer after the pairing. A USB host may hold it: it serves this PC \
         {HOST_SILENCE_SECS} s after its USB link goes quiet; run the command again"
    )
}

/// Why the bridge did not announce itself, as every command says it.
pub(crate) fn not_ready_text(why: NotReady) -> String {
    match why {
        NotReady::Incompatible(core) => {
            crate::text::incompatible_text(core.version, BRIDGE_VERSION, core.standing)
        }
        NotReady::Down { reason, .. } | NotReady::Retried { reason, .. } => reason,
        NotReady::Closed => "the link closed".to_owned(),
        NotReady::SilentAfterPairing => ready_ran_out(),
        NotReady::PairingRanOut => PAIRING_RAN_OUT.to_owned(),
    }
}

/// What every command says when the bridge does not answer its status request in time.
pub(crate) const NO_STATUS: &str = "the device did not answer";

/// Print a fault the bridge reports while a command waits, as `status` prints it. The bridge
/// announces a standing fault as an `Error` once a host connects, such as a P4 updating its
/// radio, and still answers.
pub(crate) fn print_fault(message: &str) {
    println!("{}", fault_line(message));
}

/// [`print_fault`]'s line.
pub(crate) fn fault_line(message: &str) -> String {
    format!("fault      {message}")
}

/// `error`, from a wait whose answer, when it did not come in time, `no_answer` names, as one
/// line with no source: `main` prints a source as `Caused by:`, and a link's failure reads as the
/// fault box does.
pub(crate) fn link_error(error: LinkError, no_answer: &str) -> anyhow::Error {
    anyhow::Error::msg(link_text(&error, no_answer))
}

/// [`link_error`]'s line. A command that could not be queued says which; the link's own failures
/// say themselves.
pub(crate) fn link_text(error: &LinkError, no_answer: &str) -> String {
    match error {
        LinkError::Down(reason) => reason.clone(),
        LinkError::Closed => CLOSED.to_owned(),
        LinkError::NoAnswer(_) => no_answer.to_owned(),
        LinkError::Queue { request, error } => send_text(error, queued(*request)),
        LinkError::Incompatible(core) => {
            crate::text::incompatible_text(core.version, BRIDGE_VERSION, core.standing)
        }
    }
}

/// What a command whose link closed says.
const CLOSED: &str = "the link closed";

/// Why `what` could not be sent, `error` having kept it from the link's queue.
pub(crate) fn send_text(error: &SendError, what: &str) -> String {
    match error {
        SendError::Closed => CLOSED.to_owned(),
        SendError::Full => format!(
            "could not send {what}: too many commands are waiting for the device; run the \
             command again"
        ),
        SendError::Incompatible(core) => {
            crate::text::incompatible_text(core.version, BRIDGE_VERSION, core.standing)
        }
    }
}

/// What a command that could not be queued was for.
const fn queued(request: Request) -> &'static str {
    match request {
        Request::Status => "the status request",
        Request::FanDuty => "the fan duty",
        Request::Pool => "the channels",
        Request::SdLog | Request::SdSpeed | Request::WardriveEsp => "the setting",
        Request::OpenPairing | Request::ClearBonds => "the request",
        Request::PowerCycle => "the power-cycle",
        Request::RestartNodes => "the restart of the nodes",
        Request::FormatSd => "the format",
        Request::SdFiles => "the listing",
        Request::SdRead => "the read",
        Request::SdDelete => "the delete",
        Request::StartScan => "the start",
    }
}

/// Uptime in the largest unit that still reads clearly.
fn human_uptime(ms: u32) -> String {
    let seconds = ms / 1000;
    match seconds {
        0..=59 => format!("{seconds}s"),
        60..=3599 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LinkError, NO_STATUS, NotReady, Report, Request, ScanMode, ble_text, board_line,
        counters_line, diagnostic_lines, die_text, fan_text, host_text, human_uptime, link_error,
        not_ready_text, pairing_text, plan_lines, planner_text, radio_health_text, radio_line,
        scan_text, silence_note, slots_text, supply_text, wardrive_esp_text,
    };
    use std::time::Duration;

    use wartui_bridge::DisconnectCause;

    use wartui_bridge::SendError;
    use wartui_proto::ble::ATT_MTU;
    use wartui_proto::bus::{DieTemp, Vdd};
    use wartui_proto::bus::{NodeBoard, Slot};
    use wartui_proto::fan::{FanDuty, FanStats};
    use wartui_proto::fleet::Share;
    use wartui_proto::link::{
        BluetoothStatus, BridgeHealth, Central, HostOwner, PairWindow, SupplyStats,
    };
    use wartui_proto::link::{
        LoopPhase, QueueId, QueueStat, QueueStats, RadioInfo, RadioLinkStats,
    };
    use wartui_proto::plan::{
        ChannelPool, ChannelSet, IndexRun, PlanSettings, Planner, SparseNodes,
    };
    use wartui_proto::radio_link::BleCounters;
    use wartui_proto::radio_link::RadioHealth;
    use wartui_proto::reset::ResetCause;

    #[test]
    fn status_prints_radio_line_when_radio_answered() {
        let radio = RadioInfo {
            mac: [0x58, 0x8c, 0x81, 0x00, 0x12, 0x34],
            fw_version: "0.1.0".try_into().expect("short"),
            reset_cause: ResetCause::Watchdog,
            last_phase: LoopPhase::RadioLink,
            uptime_ms: 72,
        };
        assert_eq!(
            radio_line(&radio),
            format!(
                "radio      {}, firmware 0.1.0, reset Watchdog, last phase RadioLink",
                wartui_proto::mac::full(&radio.mac)
            )
        );
    }

    #[test]
    fn status_prints_board_and_its_slots_when_bridge_announces() {
        assert_eq!(board_line(NodeBoard::Carrier6), "6-node device, N1 to N6");
        assert_eq!(board_line(NodeBoard::Carrier10), "10-node device, N1 to N10");
        assert_eq!(board_line(NodeBoard::Carrier14), "14-node device, N1 to N14");
    }

    #[test]
    fn status_prints_ble_slot_by_board_label_when_bridge_reports_one() {
        let b2 = Slot::new(1, 1);
        assert_eq!(ble_text(NodeBoard::Carrier14, b2), "N9");
        assert_eq!(ble_text(NodeBoard::Carrier14, None), "none");
    }

    #[test]
    fn status_prints_scan_mode_when_bridge_reports_one() {
        assert_eq!(scan_text(ScanMode::Stopped), "stopped");
        assert_eq!(scan_text(ScanMode::Wifi), "wifi");
        assert_eq!(scan_text(ScanMode::WifiBluetooth), "wifi + bluetooth");
    }

    #[test]
    fn status_prints_planner_and_sparse_nodes_when_bridge_reports_them() {
        assert_eq!(planner_text(PlanSettings::DEFAULT), "weighted, sparse nodes auto");
        let even = PlanSettings { planner: Planner::Even, ..PlanSettings::DEFAULT };
        assert_eq!(planner_text(even), "even, sparse nodes auto");
        let three = SparseNodes::fixed(3).expect("three");
        let weighted = PlanSettings { planner: Planner::Weighted, sparse_nodes: three };
        assert_eq!(planner_text(weighted), "weighted, sparse nodes 3");
    }

    /// A plan holding `shares`, scanning Wi-Fi and Bluetooth over the `all` pool.
    fn plan(shares: &[Share], unreachable: ChannelSet) -> Report {
        Report {
            mode: ScanMode::WifiBluetooth,
            pool: ChannelPool::All,
            shares: shares.iter().copied().collect(),
            unreachable,
        }
    }

    #[test]
    fn status_prints_one_line_per_share_when_bridge_reports_a_plan() {
        let a1 = Slot::new(0, 0).expect("A1");
        let b2 = Slot::new(1, 1).expect("B2");
        let channels = ChannelSet::from_run(IndexRun::new(0, 10));
        let shares = [
            Share { slot: a1, epoch: 3, ble: false, channels },
            Share { slot: b2, epoch: 4, ble: true, channels: ChannelSet::empty() },
        ];
        assert_eq!(
            plan_lines(NodeBoard::Carrier14, Some(&plan(&shares, ChannelSet::empty()))),
            ["share      N1   11 channels  1-11", "share      N9   bluetooth"]
        );
    }

    #[test]
    fn status_prints_unswept_channels_when_no_node_can_take_them() {
        let a1 = Slot::new(0, 0).expect("A1");
        let channels = ChannelSet::from_run(IndexRun::new(0, 0));
        let shares = [Share { slot: a1, epoch: 3, ble: false, channels }];
        let unreachable = ChannelSet::from_run(IndexRun::new(14, 38));
        let lines = plan_lines(NodeBoard::Carrier14, Some(&plan(&shares, unreachable)));
        assert_eq!(lines[0], "share      N1   1 channel  1");
        assert_eq!(lines[1], "unswept    36-165, which no node can take");
    }

    #[test]
    fn status_prints_no_shares_when_plan_is_empty_or_unreported() {
        let stopped = Report { mode: ScanMode::Stopped, ..plan(&[], ChannelSet::empty()) };
        assert_eq!(plan_lines(NodeBoard::Carrier14, Some(&stopped)), ["shares     none"]);
        assert_eq!(plan_lines(NodeBoard::Carrier14, None), ["shares     not reported"]);
    }

    #[test]
    fn status_prints_board_as_no_node_slots_when_bridge_has_no_carrier() {
        assert_eq!(board_line(NodeBoard::NoCarrier), "no node slots");
    }

    #[test]
    fn status_prints_queue_lines_when_queues_present() {
        let mut queues = QueueStats::new();
        queues
            .push(QueueStat {
                queue: QueueId::HostBulk,
                capacity: 262_144,
                high_water: 1_024,
                dropped: 0,
            })
            .expect("room");
        queues
            .push(QueueStat {
                queue: QueueId::NodeDown,
                capacity: 4_096,
                high_water: 3_102,
                dropped: 2,
            })
            .expect("room");
        queues
            .push(QueueStat {
                queue: QueueId::RadioUp,
                capacity: 8_192,
                high_water: 96,
                dropped: 0,
            })
            .expect("room");
        assert_eq!(
            diagnostic_lines(&queues, &RadioLinkStats::default(), 0),
            [
                "  queue host-bulk  1024/262144 bytes  dropped 0",
                "  queue node-down  3102/4096 bytes  dropped 2",
                "  queue radio-up  96/8192 bytes  dropped 0",
                RADIO_LINK_CLEAN,
                "  host link   uart_errors 0",
            ]
        );
    }

    /// The radio link's line with every counter at zero.
    const RADIO_LINK_CLEAN: &str = "  radio link  packets 0  crc_fail 0  bad_magic 0  seq_gap 0  \
         uart_errors 0  radio_crc_fail 0  radio_bad_magic 0  radio_seq_gap 0  radio_uart_errors 0";

    #[test]
    fn status_prints_radio_and_host_link_when_queues_empty() {
        assert_eq!(
            diagnostic_lines(&QueueStats::new(), &RadioLinkStats::default(), 3),
            [RADIO_LINK_CLEAN, "  host link   uart_errors 3"]
        );
    }

    #[test]
    fn status_cmd_formats_uptime_in_largest_unit_when_displaying_diagnostics() {
        assert_eq!(human_uptime(0), "0s");
        assert_eq!(human_uptime(59_999), "59s");
        assert_eq!(human_uptime(60_000), "1m 0s");
        assert_eq!(human_uptime(3_599_000), "59m 59s");
        assert_eq!(human_uptime(3_600_000), "1h 0m");
        assert_eq!(human_uptime(7_380_000), "2h 3m");
    }

    #[test]
    fn status_cmd_names_other_build_when_bridge_counted_only_oversize_records() {
        let note = silence_note(0, 3).expect("no node was heard");
        assert!(note.starts_with("A node is sending records too long"), "{note}");
        assert!(note.contains("wired to the device's node bus"), "{note}");
    }

    #[test]
    fn status_cmd_says_no_record_when_bridge_counted_none() {
        let note = silence_note(0, 0).expect("no node was heard");
        assert!(note.starts_with("The device has had no record from a node."), "{note}");
    }

    #[test]
    fn status_cmd_omits_silence_note_when_a_node_record_arrived() {
        assert_eq!(silence_note(1, 3), None);
    }

    #[test]
    fn status_prints_fan_duty_and_speed_when_bridge_reports_one() {
        let duty = FanDuty::new(40).expect("in range");
        assert_eq!(fan_text(Some(FanStats { duty, rpm: Some(1830) })), "40%, 1830 rpm");
        assert_eq!(fan_text(Some(FanStats { duty, rpm: None })), "40%, rpm not read yet");
    }

    #[test]
    fn status_prints_supply_losses_and_outage_when_supply_came_back() {
        let supply =
            SupplyStats { lost: 2, lost_at_ms: Some(60_000), back_at_ms: Some(62_100), out: false };
        assert_eq!(
            supply_text(Some(supply), 60_000 + 3_780_000).as_deref(),
            Some("lost 2×, last 1h 3m ago, for 2.1 s")
        );
        let long = SupplyStats { lost: 1, back_at_ms: Some(60_000 + 95_000), ..supply };
        assert_eq!(
            supply_text(Some(long), 200_000).as_deref(),
            Some("lost once, last 2m 20s ago, for 1m 35s")
        );
    }

    #[test]
    fn status_prints_supply_out_now_when_bridge_takes_it_as_out() {
        // The last return predates the last loss, so it says nothing of this one.
        let supply =
            SupplyStats { lost: 3, lost_at_ms: Some(90_000), back_at_ms: Some(62_100), out: true };
        assert_eq!(
            supply_text(Some(supply), 102_000).as_deref(),
            Some("lost 3×, last 12s ago, out now")
        );
    }

    #[test]
    fn status_prints_loss_before_radio_restart_when_loss_stamped_zero() {
        // Lost at P4 50 ms and back at P4 2000 ms, then the radio restarted: both stamps read 0.
        let supply = SupplyStats { lost: 1, lost_at_ms: Some(0), back_at_ms: Some(0), out: false };
        assert_eq!(
            supply_text(Some(supply), 600_000).as_deref(),
            Some("lost once, last before radio restart")
        );
        // The return came in this life, but the loss did not: its length is unknown too.
        let back = SupplyStats { lost: 2, back_at_ms: Some(1_500), ..supply };
        assert_eq!(
            supply_text(Some(back), 600_000).as_deref(),
            Some("lost 2×, last before radio restart")
        );
        let out = SupplyStats { lost: 2, out: true, ..supply };
        assert_eq!(
            supply_text(Some(out), 600_000).as_deref(),
            Some("lost 2×, last before radio restart, out now")
        );
    }

    #[test]
    fn status_omits_supply_outage_when_return_stamped_zero_after_loss() {
        // A return from before the radio's life reads 0, which predates this life's loss.
        let supply =
            SupplyStats { lost: 2, lost_at_ms: Some(30_000), back_at_ms: Some(0), out: false };
        assert_eq!(supply_text(Some(supply), 90_000).as_deref(), Some("lost 2×, last 1m 0s ago"));
    }

    #[test]
    fn status_fits_supply_line_in_58_columns_when_every_field_is_widest() {
        // A u32 of milliseconds holds 1193h 2m, so the widest age and return read `1192h 59m`.
        let widest_ms = (1192 * 3600 + 59 * 60) * 1000;
        let lines = [
            SupplyStats {
                lost: u16::MAX,
                lost_at_ms: Some(1),
                back_at_ms: Some(1 + widest_ms - 60_000),
                out: false,
            },
            SupplyStats { lost: u16::MAX, lost_at_ms: Some(1), back_at_ms: None, out: true },
            SupplyStats { lost: u16::MAX, lost_at_ms: Some(0), back_at_ms: None, out: true },
        ]
        .map(|supply| {
            format!("supply     {}", supply_text(Some(supply), 1 + widest_ms).expect("a loss"))
        });
        assert_eq!(lines[0], "supply     lost 65535×, last 1192h 59m ago, for 1192h 58m");
        for line in lines {
            assert!(line.chars().count() <= 58, "{line:?} is {} columns", line.chars().count());
        }
    }

    #[test]
    fn status_omits_supply_when_none_lost_or_no_carrier() {
        let never = SupplyStats { lost: 0, lost_at_ms: None, back_at_ms: None, out: false };
        assert_eq!(supply_text(Some(never), 5_000), None);
        assert_eq!(supply_text(None, 5_000), None);
    }

    #[test]
    fn status_prints_present_slots_by_board_label_when_bridge_reports_them() {
        // A1, A2 and B1: bytes 0, 1 and 7.
        let present = 1 << 0 | 1 << 1 | 1 << 7;
        assert_eq!(slots_text(NodeBoard::Carrier6, present), "N1 N2 N4");
        assert_eq!(slots_text(NodeBoard::Carrier14, present), "N1 N2 N8");
    }

    #[test]
    fn status_prints_none_when_no_slot_is_present() {
        assert_eq!(slots_text(NodeBoard::NoCarrier, 0), "none");
    }

    #[test]
    fn status_prints_both_chips_when_radio_reported_health() {
        let radio = RadioHealth {
            die_temp: DieTemp::from_c(45),
            vdd: Vdd::from_mv(3300),
            heap_used: 64 * 1024,
            heap_free: 40 * 1024,
            heap_high_water: 104 * 1024,
        };
        let health = BridgeHealth { p4_die_temp: DieTemp::from_c(48), radio: Some(radio) };
        assert_eq!(die_text(&health), "main 48 °C · radio 45 °C");
        assert_eq!(radio_health_text(&health), "3.30 V · heap 64K used 40K free 104K peak");
    }

    #[test]
    fn status_prints_not_reported_when_radio_sent_no_health() {
        let health = BridgeHealth { p4_die_temp: DieTemp::NONE, radio: None };
        assert_eq!(die_text(&health), "main — · radio not reported yet");
        assert_eq!(radio_health_text(&health), "not reported yet");
    }

    #[test]
    fn status_prints_no_lid_fan_when_bridge_reports_no_fan() {
        assert_eq!(fan_text(None), "no lid fan");
        assert!(!fan_text(None).contains("carrier"));
    }

    /// A bonded host on an encrypted 2M link at a 30 ms interval.
    const CENTRAL: Central =
        Central { encrypted: true, bonded: true, mtu: ATT_MTU, phy: 2, interval_us: 30_000 };

    #[test]
    fn status_prints_host_as_owner_alone_when_no_bluetooth_host_is_connected() {
        for (owner, text) in [
            (HostOwner::None, "none"),
            (HostOwner::Usb, "usb"),
            (HostOwner::Bluetooth, "bluetooth"),
        ] {
            let status = BluetoothStatus { owner, ..BluetoothStatus::default() };
            assert_eq!(host_text(&status), text);
        }
    }

    #[test]
    fn status_prints_bluetooth_host_link_when_it_holds_the_bridge() {
        let status = BluetoothStatus {
            owner: HostOwner::Bluetooth,
            central: Some(CENTRAL),
            ..BluetoothStatus::default()
        };
        assert_eq!(
            host_text(&status),
            "bluetooth, encrypted and bonded, MTU 247, 2M PHY, 30 ms interval"
        );
    }

    #[test]
    fn status_prints_waiting_bluetooth_host_when_usb_holds_the_bridge() {
        let central = Central { bonded: false, phy: 0, interval_us: 7_500, ..CENTRAL };
        let status = BluetoothStatus {
            owner: HostOwner::Usb,
            central: Some(central),
            ..BluetoothStatus::default()
        };
        assert_eq!(
            host_text(&status),
            "usb; a Bluetooth host is connected, encrypted, not bonded, MTU 247, 7.5 ms interval"
        );
    }

    #[test]
    fn status_prints_pairing_window_and_bonds_when_bridge_reports_them() {
        let pairing = |window, bonds| {
            pairing_text(&BluetoothStatus { window, bonds, ..BluetoothStatus::default() })
        };
        assert_eq!(pairing(PairWindow::Closed, 2), "closed, 2 bonds stored");
        assert_eq!(pairing(PairWindow::Open { secs: 87 }, 1), "open for 87 s more, 1 bond stored");
        assert_eq!(pairing(PairWindow::UntilBonded, 0), "open until a host pairs, no bond stored");
    }

    #[test]
    fn status_prints_wardrive_esp_setting_when_bridge_reports_it() {
        let text = |wardrive_esp| {
            wardrive_esp_text(&BluetoothStatus { wardrive_esp, ..BluetoothStatus::default() })
        };
        assert_eq!(text(true), "wardrive esp on");
        assert_eq!(text(false), "wardrive esp off");
    }

    #[test]
    fn status_prints_bluetooth_host_counters_when_bridge_reports_them() {
        let counters = BleCounters {
            pairings: 2,
            failed_pairings: 1,
            unbonded_kicks: 3,
            last_disconnect: 0x13,
            resynced_bytes: 40,
            dropped_writes: 0,
            ..BleCounters::default()
        };
        assert_eq!(
            counters_line(&counters),
            "  bluetooth host  pairings 2  failed_pairings 1  unbonded_kicks 3  \
             last_disconnect 0x13  resynced_bytes 40  dropped_writes 0"
        );
        assert!(counters_line(&BleCounters::default()).contains("last_disconnect none"));
    }

    #[test]
    fn status_cmd_words_each_ready_reason_when_bridge_does_not_announce_itself() {
        let other = DisconnectCause::Other;
        let down = NotReady::Down { reason: "could not open".to_owned(), cause: other };
        assert_eq!(not_ready_text(down), "could not open");
        let retried = NotReady::Retried { reason: "not found".to_owned(), cause: other };
        assert_eq!(not_ready_text(retried), "not found");
        assert_eq!(not_ready_text(NotReady::Closed), "the link closed");
        assert_eq!(
            not_ready_text(NotReady::PairingRanOut),
            "no answer after waiting on the OS's pairing dialog; run the command again"
        );
        assert_eq!(
            not_ready_text(NotReady::SilentAfterPairing),
            "the device did not answer after the pairing. A USB host may hold it: it serves \
             this PC 15 s after its USB link goes quiet; run the command again"
        );
    }

    #[test]
    fn status_cmd_words_link_errors_when_a_status_request_fails() {
        let no_answer = format!("{:?}", link_error(LinkError::Closed, NO_STATUS));
        assert_eq!(no_answer, "the link closed");
        let down = format!("{:?}", link_error(LinkError::Down("gone".to_owned()), NO_STATUS));
        assert_eq!(down, "gone");
        let queue = LinkError::Queue { request: Request::Status, error: SendError::Full };
        assert_eq!(
            format!("{:?}", link_error(queue, NO_STATUS)),
            "could not send the status request: too many commands are waiting for the device; \
             run the command again"
        );
        let closed = LinkError::Queue { request: Request::Status, error: SendError::Closed };
        assert_eq!(format!("{:?}", link_error(closed, NO_STATUS)), "the link closed");
    }

    #[tokio::test(start_paused = true)]
    async fn status_cmd_words_no_answer_as_one_line_when_status_never_comes() {
        let elapsed = tokio::time::timeout(Duration::ZERO, std::future::pending::<()>())
            .await
            .expect_err("runs out");
        let error = link_error(LinkError::NoAnswer(elapsed), NO_STATUS);
        assert_eq!(format!("{error:?}"), "the device did not answer");
        assert_eq!(error.chain().count(), 1, "no source to print as `Caused by:`");
    }

    #[test]
    fn status_cmd_words_link_errors_plainly_when_reason_carries_stack_words() {
        // A `Down` reason is the transport's line, which step 1 keeps plain; the rest are words
        // of this module's own.
        for reason in wartui_bridge::reasons::samples() {
            let line = format!("{:?}", link_error(LinkError::Down(reason.clone()), NO_STATUS));
            assert_eq!(crate::text::poisoned(&line), None, "{line}");
            assert!(!line.contains("Caused by"), "{line}");
        }
        for error in [SendError::Closed, SendError::Full] {
            let queue = LinkError::Queue { request: Request::Status, error };
            let line = format!("{:?}", link_error(queue, NO_STATUS));
            assert_eq!(crate::text::poisoned(&line), None, "{line}");
        }
    }
}
