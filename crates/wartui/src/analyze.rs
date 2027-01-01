//! `wartui analyze` — what a capture holds, how fast it arrived, and what it lost on the way in.
//!
//! The report has three parts. The first is what `export` reports, from the same fold run into
//! nothing, so the counts match what an export of the same selection would write. The second is
//! the peak arrival rates and the third the losses, both from `wartui_core::analyze`, whose `//!`
//! says how each figure is counted. A last line says why, when wartui ended the capture itself.
//! Standard output, because nothing else is written there.
//!
//! Nodes go by slot label, as on the main screen, one line per slot wherever they appear in the
//! report.

use crate::export::{
    Selection, details, note_excluded, note_quality, note_unknown_kind, note_unpositioned,
};
use crate::text::{buffer_full, thousands};
use anyhow::{Context, Result};
use clap::Args as ClapArgs;
use wartui_app::export::NodeNames;
use wartui_core::analyze::{
    BridgeLoss, HostLoss, LossSummary, NodeLoss, Peak, PeakSummary, RadioLinkLoss, StoreLoss,
    losses, peaks,
};
use wartui_core::engine::behind_us;
use wartui_core::export::wigle_csv;
use wartui_core::record::HostLink;
use wartui_core::store::{EndedBy, ended_by, open_readonly};

#[derive(ClapArgs, Debug)]
pub struct Args {
    #[command(flatten)]
    selection: Selection,
}

pub fn run(args: Args) -> Result<()> {
    let (config, _) = args.selection.config()?;
    let db = args.selection.capture("analyzing")?;
    let conn = open_readonly(&db).with_context(|| format!("opening {}", db.display()))?;
    let filter = args.selection.filter(&config);
    let summary = wigle_csv(&conn, &filter, &mut std::io::sink(), env!("CARGO_PKG_VERSION"))?;
    let loss = losses(&conn).context("reading what the capture lost")?;
    let peak = peaks(&conn).context("reading how fast sightings arrived")?;
    let ended = ended_by(&conn).context("reading why the capture ended")?;
    let names = NodeNames::of(&conn);
    print!(
        "{} rows to export\n{}{}{}{}",
        thousands(summary.rows),
        details(&summary, &names),
        peaks_text(&peak, &names),
        losses_text(&loss, &names),
        ended.map(ended_text).unwrap_or_default()
    );
    note_unpositioned(&summary);
    note_unknown_kind(&summary);
    note_excluded(&summary);
    note_quality(&summary);
    Ok(())
}

/// Why wartui ended the capture itself, in the layout of [`details`]. A capture that somebody
/// stopped has no such line.
fn ended_text(ended: EndedBy) -> String {
    let why = match ended {
        EndedBy::LowSpace => "disk nearly full",
        EndedBy::DiskFull => "disk full",
    };
    format!("  {:<11}by wartui: {why}\n", "ended")
}

/// `names`, padded to the widest so the figures after them line up.
fn name_column(names: Vec<String>) -> Vec<String> {
    let width = names.iter().map(String::len).max().unwrap_or(0);
    names.into_iter().map(|name| format!("{name:<width$}")).collect()
}

/// The peak arrival rates over the device's link, in the layout of [`details`], or nothing when no
/// sighting of the fleet's was stored, as in a capture with no device.
fn peaks_text(peak: &PeakSummary, names: &NodeNames) -> String {
    use std::fmt::Write as _;

    if peak.sightings == 0 {
        return String::new();
    }
    let rate = |p: &Peak| format!("{}/s  {}/min", thousands(p.per_second), thousands(p.per_minute));
    let mut text = String::new();
    let _ = write!(
        text,
        "  {:<11}{} sightings/s  {}/min",
        "peak",
        thousands(peak.total.per_second),
        thousands(peak.total.per_minute)
    );
    if peak.clock_reversals > 0 {
        let plural = if peak.clock_reversals == 1 { "" } else { "s" };
        let _ =
            write!(text, "  wall clock reversed {} time{plural}", thousands(peak.clock_reversals));
    }
    text.push('\n');
    for (label, kind) in [("peak wifi", &peak.wifi), ("peak ble", &peak.ble)] {
        if kind.per_minute > 0 {
            let _ = writeln!(text, "  {label:<11}{}", rate(kind));
        }
    }
    // A sighting whose stored slot this build cannot read has no node to list.
    if !peak.nodes.is_empty() {
        let _ = writeln!(text, "  peak by node");
    }
    let column = name_column(peak.nodes.iter().map(|n| names.name(n.slot)).collect());
    for (name, node) in column.iter().zip(&peak.nodes) {
        let _ = writeln!(text, "    {name}  {}", rate(&node.peak));
    }
    text
}

/// The loss lines, in the layout of [`details`]. Heartbeats follow the core's modulo assumptions;
/// `lost on USB`, `lost on Bluetooth` in a capture over Bluetooth, is approximate to the bridge's
/// queued frames, and includes what the bridge received while it did not serve this host. A capture
/// with no device says so in place of the device's, link's and nodes' lines: it had none to lose
/// anything.
fn losses_text(loss: &LossSummary, names: &NodeNames) -> String {
    use std::fmt::Write as _;

    let mut text = String::new();
    if let Some(bridge) = &loss.bridge {
        let mut line = format!(
            "  {:<11}{} frames received  {} dropped",
            "device",
            thousands(bridge.received),
            thousands(bridge.dropped)
        );
        if bridge.received > 0 {
            let _ = write!(line, " ({})", percent(bridge.dropped, bridge.received));
        }
        if bridge.reboots > 0 {
            let plural = if bridge.reboots == 1 { "" } else { "s" };
            let _ = write!(line, "  {} reboot{plural}", thousands(bridge.reboots));
        }
        if bridge.host_read > 0 {
            let _ = write!(line, "  host read {}", thousands(bridge.host_read));
        }
        if bridge.link_lost > 0 {
            // The host's link, which is USB in a capture that names none.
            let on = if loss.link == Some(HostLink::Bluetooth) { "Bluetooth" } else { "USB" };
            let _ = write!(line, "  {} lost on {on}", thousands(bridge.link_lost));
        }
        if bridge.oversize > 0 {
            let _ = write!(line, "  {} oversize (not a node's)", thousands(bridge.oversize));
        }
        let _ = writeln!(text, "{line}");
        for queue in &bridge.queues {
            let _ = writeln!(
                text,
                "  {:<11}{}  peak {}/{} bytes  {} dropped",
                "queue",
                queue.queue.name(),
                thousands(queue.peak),
                thousands(queue.capacity),
                thousands(queue.dropped)
            );
        }
        let _ = writeln!(text, "  {:<11}{}", "radio link", radio_link_line(&bridge.radio_link));
        let _ = writeln!(text, "  {:<11}{}", "host link", host_link_line(loss.link, bridge));
    } else if loss.link == Some(HostLink::None) {
        let _ = writeln!(text, "  {:<11}none: from this host's own radios", "device");
    } else if let Some(link) = loss.link {
        // No status reply at all, where the link is the first suspect.
        let _ = writeln!(text, "  {:<11}{}  no status reply", "host link", link.name());
    }
    // A disk full from the start keeps no host row, and the rows it lost are still the answer.
    let host = loss.host.or_else(|| loss.store.map(|_| HostLoss::default()));
    if let Some(host) = &host {
        let _ = writeln!(text, "  {:<11}{}", "host", host_line(host, loss.store, loss.link));
        if let Some(health) = health_line(host) {
            let _ = writeln!(text, "  {:<11}{health}", "health");
        }
    }

    if loss.nodes.is_empty() {
        return text;
    }
    let total = |f: fn(&NodeLoss) -> u64| loss.nodes.iter().map(f).sum::<u64>();
    let _ = writeln!(
        text,
        "  {:<11}{} lost between node and host",
        "batches",
        thousands(total(|n| n.batches_lost))
    );
    // `buffer full` fills the label column, so it carries its own space.
    if let Some(figures) = buffer_full(total(|n| n.wifi_refused), total(|n| n.ble_refused)) {
        let _ = writeln!(text, "  {figures}");
    }

    let _ = writeln!(text, "  loss by node");
    let column = name_column(loss.nodes.iter().map(|n| names.name(n.slot)).collect());
    for (name, node) in column.iter().zip(&loss.nodes) {
        let mut line = format!("    {name}  batches {}", thousands(node.batches_lost));
        if node.heartbeats > 0 {
            let _ = write!(line, "  heartbeats {}", thousands(node.heartbeats));
        }
        if let Some(figures) = buffer_full(node.wifi_refused, node.ble_refused) {
            let _ = write!(line, "  {figures}");
        }
        if node.supply_drop {
            line.push_str("  supply drop");
        }
        let _ = writeln!(text, "{line}");
    }
    text
}

/// The link the host used, the P4's host UART errors, then only the C6's Bluetooth host link
/// faults that moved.
///
/// The UART errors are said at 0 over USB, where they answer whether the host's frames reached
/// the P4. Over Bluetooth that UART is not the host's link, so they are a fault like the rest.
/// The Bluetooth faults are reported over USB too: a Bluetooth host waiting behind USB is still
/// the C6's.
fn host_link_line(link: Option<HostLink>, bridge: &BridgeLoss) -> String {
    let over_bluetooth = link == Some(HostLink::Bluetooth);
    let mut parts: Vec<String> = link.map(|link| link.name().to_owned()).into_iter().collect();
    let b = &bridge.bluetooth;
    for (count, name, at_zero) in [
        (bridge.host_uart_errors, "host_uart_errors", !over_bluetooth),
        (b.resynced_bytes, "resynced_bytes", false),
        (b.dropped_writes, "dropped_writes", false),
        (b.unbonded_kicks, "unbonded_kicks", false),
        (b.failed_pairings, "failed_pairings", false),
    ] {
        if count > 0 || at_zero {
            parts.push(format!("{} {name}", thousands(count)));
        }
    }
    parts.join("  ")
}

/// The UART link's packets, then only the error counters that moved.
fn radio_link_line(radio_link: &RadioLinkLoss) -> String {
    use std::fmt::Write as _;

    let mut line = format!("{} packets", thousands(radio_link.packets));
    for (count, name) in [
        (radio_link.crc_fail, "crc_fail"),
        (radio_link.bad_magic, "bad_magic"),
        (radio_link.seq_gap, "seq_gap"),
        (radio_link.uart_errors, "uart_errors"),
        (radio_link.radio_crc_fail, "radio_crc_fail"),
        (radio_link.radio_bad_magic, "radio_bad_magic"),
        (radio_link.radio_seq_gap, "radio_seq_gap"),
        (radio_link.radio_uart_errors, "radio_uart_errors"),
    ] {
        if count > 0 {
            let _ = write!(line, "  {} {name}", thousands(count));
        }
    }
    line
}

/// The host's figures, each clause only when non-zero but `not saved`, the rows the store lost,
/// which is the answer even at 0. `store` is its own count at the close, there when a write failed.
/// A full disk refuses host rows too, so their count can end short of the store's, and `not saved`
/// is the larger.
/// `skipped` counts frames read and deliberately not stored. `behind` names the capture link's
/// threshold.
fn host_line(host: &HostLoss, store: Option<StoreLoss>, link: Option<HostLink>) -> String {
    let nonzero = |n: u64, what: &str| (n > 0).then(|| format!("{} {what}", thousands(n)));
    let mut clauses = Vec::new();
    let not_stored = host.duplicates + host.undecodable + host.incompatible;
    if not_stored > 0 {
        let why: Vec<String> = [
            nonzero(host.duplicates, "retries"),
            nonzero(host.undecodable, "undecodable"),
            nonzero(host.incompatible, "incompatible"),
        ]
        .into_iter()
        .flatten()
        .collect();
        clauses.push(format!("{} skipped: {}", thousands(not_stored), why.join("  ")));
    }
    let store = store.unwrap_or_default();
    let by_failure = nonzero(store.write_failed, "by failed writes").map(|by| format!(" ({by})"));
    clauses.push(format!(
        "{} not saved{}",
        thousands(host.store_dropped.max(store.lost())),
        by_failure.unwrap_or_default()
    ));
    clauses.extend(nonzero(host.garbled, "garbled"));
    if host.lag_behind > 0 {
        let plural = if host.lag_behind == 1 { "" } else { "s" };
        clauses.push(format!(
            "behind ≥{} {} time{plural} (worst {})",
            millis(behind_us(link)),
            thousands(host.lag_behind),
            millis(host.lag_peak_us)
        ));
    }
    if host.commit_peak_us > 0 {
        clauses.push(format!("slowest commit {}", millis(host.commit_peak_us)));
    }
    if host.queue_peak > 0 {
        clauses.push(format!("queue peak {}", thousands(host.queue_peak)));
    }
    clauses.join("  ")
}

/// The host's health, or `None` when no row read any. Once the throttle word was read, its
/// counts print even at 0, since a Pi that held up is the answer.
fn health_line(host: &HostLoss) -> Option<String> {
    let mut clauses = Vec::new();
    if let Some(n) = host.under_voltage {
        let plural = if n == 1 { "" } else { "s" };
        clauses.push(format!("under-voltage in {} sample{plural}", thousands(n)));
    }
    if let Some(n) = host.throttled {
        clauses.push(format!("throttled in {}", thousands(n)));
    }
    if let Some(bits) = host.since_boot.filter(|bits| *bits != 0) {
        let events: Vec<&str> =
            ["under-voltage", "frequency capped", "throttled", "soft temperature limit"]
                .into_iter()
                .enumerate()
                .filter(|(bit, _)| bits & (1 << bit) != 0)
                .map(|(_, name)| name)
                .collect();
        clauses.push(format!("since boot: {}", events.join(", ")));
    }
    if let Some(mc) = host.temp_max_mc {
        clauses.push(format!("temp max {:.1} °C", f64::from(mc) / 1000.0));
    }
    if let Some(mv) = host.battery_min_mv {
        clauses.push(format!("battery min {:.2} V", f64::from(mv) / 1000.0));
    }
    (!clauses.is_empty()).then(|| clauses.join("  "))
}

/// Microseconds as milliseconds: one decimal place under 10 ms, whole ones above.
fn millis(us: u64) -> String {
    if us < 10_000 {
        format!("{:.1} ms", us as f64 / 1000.0)
    } else {
        format!("{} ms", thousands((us + 500) / 1000))
    }
}

/// `part` as a share of a non-zero `whole`, to one decimal place.
fn percent(part: u64, whole: u64) -> String {
    format!("{:.1}%", part as f64 * 100.0 / whole as f64)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use wartui_core::analyze::{
        BluetoothLoss, BridgeLoss, HostLoss, LossSummary, NodeLoss, NodePeak, Peak, PeakSummary,
        QueueLoss, RadioLinkLoss,
    };
    use wartui_core::record::HostLink;
    use wartui_proto::bus::{NodeBoard, Slot};
    use wartui_proto::link::QueueId;

    use super::{EndedBy, StoreLoss, ended_text, losses_text, peaks_text};
    use wartui_app::export::NodeNames;

    /// Bus A's first three sockets, which are `N1` to `N3` on any carrier.
    fn a(index: u8) -> Slot {
        Slot::new(0, index).expect("a bus A slot")
    }

    /// `B7`, which is `N14` on the fourteen-node carrier.
    fn b7() -> Slot {
        Slot::new(1, 6).expect("B7")
    }

    /// Names for a capture on the fourteen-node carrier. The boards in its slots do not name them.
    fn labels() -> NodeNames {
        NodeNames::new(NodeBoard::Carrier14, &BTreeMap::new())
    }

    /// `losses_text` with the names of a capture on the fourteen-node carrier.
    fn loss_text(loss: &LossSummary) -> String {
        losses_text(loss, &labels())
    }

    /// `peaks_text` with the names of a capture on the fourteen-node carrier.
    fn peak_text(peak: &PeakSummary) -> String {
        peaks_text(peak, &labels())
    }

    /// A loss row with one batch lost.
    fn lost(slot: Slot) -> NodeLoss {
        NodeLoss {
            slot,
            batches_lost: 1,
            heartbeats: 0,
            wifi_refused: 0,
            ble_refused: 0,
            supply_drop: false,
        }
    }

    /// A summary of `nodes` alone.
    fn node_losses(nodes: Vec<NodeLoss>) -> LossSummary {
        LossSummary { nodes, ..Default::default() }
    }

    /// The rows under `heading`.
    fn rows<'a>(text: &'a str, heading: &str) -> Vec<&'a str> {
        text.lines().skip_while(|line| *line != heading).skip(1).collect()
    }

    /// Two nodes over an evening, behind a bridge that restarted once.
    fn evening() -> LossSummary {
        LossSummary {
            bridge: Some(BridgeLoss {
                received: 1_203_551,
                dropped: 1_300,
                reboots: 1,
                host_read: 0,
                link_lost: 0,
                oversize: 0,
                queues: vec![],
                radio_link: RadioLinkLoss::default(),
                host_uart_errors: 0,
                bluetooth: BluetoothLoss::default(),
            }),
            nodes: vec![
                NodeLoss {
                    slot: a(0),
                    batches_lost: 12,
                    heartbeats: 699,
                    wifi_refused: 0,
                    ble_refused: 1_203,
                    supply_drop: false,
                },
                NodeLoss {
                    slot: a(1),
                    batches_lost: 200,
                    heartbeats: 2_757,
                    wifi_refused: 18_220,
                    ble_refused: 0,
                    supply_drop: false,
                },
            ],
            host: None,
            ..Default::default()
        }
    }

    /// A drive on a Pi that sagged a few times, with the host falling behind now and then.
    fn drive() -> LossSummary {
        LossSummary {
            bridge: Some(BridgeLoss {
                received: 31_821,
                dropped: 0,
                reboots: 0,
                host_read: 31_821,
                link_lost: 0,
                oversize: 0,
                queues: vec![],
                radio_link: RadioLinkLoss::default(),
                host_uart_errors: 0,
                bluetooth: BluetoothLoss::default(),
            }),
            nodes: Vec::new(),
            host: Some(HostLoss {
                duplicates: 140,
                incompatible: 7,
                lag_behind: 31,
                lag_peak_us: 412_300,
                commit_peak_us: 58_000,
                queue_peak: 1_204,
                under_voltage: Some(3),
                throttled: Some(0),
                since_boot: Some(0b0001),
                temp_max_mc: Some(71_234),
                battery_min_mv: Some(3_618),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    /// The same evening's arrival rates.
    fn rates() -> PeakSummary {
        let peak = |per_second, per_minute| Peak { per_second, per_minute };
        PeakSummary {
            sightings: 1_203_551,
            total: peak(1_842, 41_210),
            wifi: peak(1_790, 39_880),
            ble: peak(120, 2_310),
            nodes: vec![
                NodePeak { slot: a(0), peak: peak(120, 2_310) },
                NodePeak { slot: a(1), peak: peak(1_790, 39_880) },
            ],
            clock_reversals: 0,
        }
    }

    #[test]
    fn analyze_report_prints_peak_lines_when_sightings_stored() {
        assert_eq!(
            peak_text(&rates()),
            "  peak       1,842 sightings/s  41,210/min\n\
             \x20 peak wifi  1,790/s  39,880/min\n\
             \x20 peak ble   120/s  2,310/min\n\
             \x20 peak by node\n\
             \x20   N1  120/s  2,310/min\n\
             \x20   N2  1,790/s  39,880/min\n"
        );
    }

    #[test]
    fn analyze_report_omits_peak_lines_when_no_sightings_stored() {
        assert_eq!(peak_text(&PeakSummary::default()), "");
    }

    #[test]
    fn analyze_report_omits_peak_ble_when_no_ble_sightings() {
        let text = peak_text(&PeakSummary { ble: Peak::default(), ..rates() });
        assert!(!text.contains("peak ble"), "{text}");
        assert!(text.contains("  peak wifi  "), "{text}");
    }

    #[test]
    fn analyze_report_names_clock_reversals_when_wall_clock_steps_back() {
        let text = peak_text(&PeakSummary { clock_reversals: 1, ..rates() });
        assert!(
            text.starts_with(
                "  peak       1,842 sightings/s  41,210/min  wall clock reversed 1 time\n"
            ),
            "{text}"
        );
        let text = peak_text(&PeakSummary { clock_reversals: 2, ..rates() });
        assert!(text.contains("41,210/min  wall clock reversed 2 times\n"), "{text}");
    }

    #[test]
    fn analyze_report_lists_node_lines_when_nodes_present() {
        let text = loss_text(&evening());
        assert!(
            text.contains("\n    N1  batches 12  heartbeats 699  buffer full ble 1,203\n"),
            "{text}"
        );
        assert!(
            text.contains("\n    N2  batches 200  heartbeats 2,757  buffer full wifi 18,220\n"),
            "{text}"
        );
        assert!(text.contains("  batches    212 lost between node and host\n"), "{text}");
        assert!(
            text.starts_with(
                "  device     1,203,551 frames received  1,300 dropped (0.1%)  1 reboot\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn analyze_report_omits_bridge_line_when_no_status_rows() {
        let mut loss = evening();
        loss.bridge = None;
        let text = loss_text(&loss);
        assert!(!text.contains("device"), "{text}");
        assert!(text.starts_with("  batches "), "{text}");
    }

    #[test]
    fn analyze_report_omits_reboot_clause_when_bridge_never_restarted() {
        let mut loss = evening();
        loss.bridge = Some(BridgeLoss {
            received: 10,
            dropped: 0,
            reboots: 0,
            host_read: 0,
            link_lost: 0,
            oversize: 0,
            queues: vec![],
            radio_link: RadioLinkLoss::default(),
            host_uart_errors: 0,
            bluetooth: BluetoothLoss::default(),
        });
        let text = loss_text(&loss);
        assert!(text.starts_with("  device     10 frames received  0 dropped (0.0%)\n"), "{text}");
    }

    /// A bridge line for `received`, `dropped` and `host_read`, `link_lost` taken as
    /// analyze takes it.
    fn bridge_line(received: u64, dropped: u64, host_read: u64) -> String {
        first_line(&loss_text(&bridge_counts(received, dropped, host_read)))
    }

    /// A capture whose bridge reported `received`, `dropped` and `host_read`.
    fn bridge_counts(received: u64, dropped: u64, host_read: u64) -> LossSummary {
        let link_lost = received.saturating_sub(dropped).saturating_sub(host_read);
        LossSummary {
            bridge: Some(BridgeLoss {
                received,
                dropped,
                reboots: 0,
                host_read,
                link_lost,
                oversize: 0,
                queues: vec![],
                radio_link: RadioLinkLoss::default(),
                host_uart_errors: 0,
                bluetooth: BluetoothLoss::default(),
            }),
            ..Default::default()
        }
    }

    /// The report's first line, the bridge's, with its newline.
    fn first_line(text: &str) -> String {
        text.split_inclusive('\n').next().unwrap_or_default().to_owned()
    }

    #[test]
    fn analyze_report_prints_oversize_clause_when_bridge_dropped_oversize_frames() {
        let loss = LossSummary {
            bridge: Some(BridgeLoss {
                received: 1_000,
                dropped: 10,
                reboots: 0,
                host_read: 990,
                link_lost: 0,
                oversize: 42,
                queues: vec![],
                radio_link: RadioLinkLoss::default(),
                host_uart_errors: 0,
                bluetooth: BluetoothLoss::default(),
            }),
            ..Default::default()
        };
        assert_eq!(
            first_line(&loss_text(&loss)),
            "  device     1,000 frames received  10 dropped (1.0%)  host read 990  \
             42 oversize (not a node's)\n"
        );
    }

    #[test]
    fn analyze_report_omits_oversize_clause_when_bridge_dropped_none() {
        let text = bridge_line(1_000, 10, 990);
        assert!(!text.contains("oversize"), "{text}");
    }

    #[test]
    fn analyze_report_prints_usb_clause_when_frames_lost_on_usb() {
        let text = bridge_line(1_000, 10, 985);
        assert_eq!(
            text,
            "  device     1,000 frames received  10 dropped (1.0%)  host read 985  5 lost on USB\n"
        );
    }

    #[test]
    fn analyze_report_omits_usb_clause_when_host_read_all_the_bridge_sent() {
        let text = bridge_line(1_000, 10, 990);
        assert_eq!(text, "  device     1,000 frames received  10 dropped (1.0%)  host read 990\n");
    }

    #[test]
    fn analyze_report_omits_usb_clause_when_host_read_exceeds_what_the_bridge_sent() {
        // A baseline taken while a backlog drained: the host reads frames the first reply
        // overtook.
        let text = bridge_line(1_000, 10, 1_004);
        assert_eq!(
            text,
            "  device     1,000 frames received  10 dropped (1.0%)  host read 1,004\n"
        );
    }

    /// A bridge's line, two of its queues and its radio link.
    fn bridge_with_link(radio_link: RadioLinkLoss) -> LossSummary {
        LossSummary {
            bridge: Some(BridgeLoss {
                received: 1_000,
                dropped: 0,
                reboots: 0,
                host_read: 1_000,
                link_lost: 0,
                oversize: 0,
                queues: vec![
                    QueueLoss {
                        queue: QueueId::HostBulk,
                        capacity: 262_144,
                        peak: 1_024,
                        dropped: 0,
                    },
                    QueueLoss { queue: QueueId::NodeDown, capacity: 4096, peak: 3102, dropped: 3 },
                ],
                radio_link,
                host_uart_errors: 0,
                bluetooth: BluetoothLoss::default(),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn analyze_report_prints_queue_lines_when_bridge_reports_queues() {
        assert_eq!(
            loss_text(&bridge_with_link(RadioLinkLoss { packets: 9, ..Default::default() })),
            "  device     1,000 frames received  0 dropped (0.0%)  host read 1,000\n\
             \x20 queue      host-bulk  peak 1,024/262,144 bytes  0 dropped\n\
             \x20 queue      node-down  peak 3,102/4,096 bytes  3 dropped\n\
             \x20 radio link 9 packets\n\
             \x20 host link  0 host_uart_errors\n"
        );
    }

    #[test]
    fn analyze_report_prints_radio_link_errors_only_when_nonzero() {
        let radio_link = RadioLinkLoss {
            packets: 48_210,
            crc_fail: 2,
            uart_errors: 1,
            radio_seq_gap: 4,
            ..Default::default()
        };
        let text = loss_text(&bridge_with_link(radio_link));
        assert!(
            text.contains(
                "  radio link 48,210 packets  2 crc_fail  1 uart_errors  4 radio_seq_gap\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn analyze_report_prints_radio_link_packets_alone_when_link_is_clean() {
        let text = loss_text(&bridge_with_link(RadioLinkLoss { packets: 9, ..Default::default() }));
        assert!(text.contains("  radio link 9 packets\n"), "{text}");
    }

    #[test]
    fn analyze_report_prints_host_uart_errors_even_at_zero_when_none_occurred() {
        let mut loss = bridge_with_link(RadioLinkLoss { packets: 9, ..Default::default() });
        assert!(loss_text(&loss).ends_with("  host link  0 host_uart_errors\n"));
        loss.bridge.as_mut().unwrap().host_uart_errors = 1_204;
        let text = loss_text(&loss);
        assert!(text.ends_with("  host link  1,204 host_uart_errors\n"), "{text}");
    }

    #[test]
    fn analyze_report_names_link_and_bluetooth_faults_when_capture_has_them() {
        let mut loss = bridge_with_link(RadioLinkLoss { packets: 9, ..Default::default() });
        loss.link = Some(HostLink::Bluetooth);
        // The P4's host UART is not this host's link, so its errors are not said at 0.
        assert!(loss_text(&loss).ends_with("  host link  bluetooth\n"));
        loss.bridge.as_mut().unwrap().bluetooth =
            BluetoothLoss { resynced_bytes: 1_244, unbonded_kicks: 2, ..BluetoothLoss::default() };
        loss.bridge.as_mut().unwrap().host_uart_errors = 3;
        let text = loss_text(&loss);
        assert!(
            text.ends_with(
                "  host link  bluetooth  3 host_uart_errors  1,244 resynced_bytes  \
                 2 unbonded_kicks\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn analyze_report_names_lost_frames_by_link_when_capture_is_over_bluetooth() {
        let mut loss = bridge_counts(1_000, 10, 985);
        assert!(loss_text(&loss).contains("  5 lost on USB\n"));
        loss.link = Some(HostLink::Bluetooth);
        let text = loss_text(&loss);
        assert!(text.contains("  5 lost on Bluetooth\n"), "{text}");
    }

    #[test]
    fn analyze_report_names_link_when_bridge_never_answered() {
        let loss = LossSummary { link: Some(HostLink::Bluetooth), ..LossSummary::default() };
        assert_eq!(loss_text(&loss), "  host link  bluetooth  no status reply\n");
        assert_eq!(loss_text(&LossSummary::default()), "");
    }

    #[test]
    fn analyze_report_says_no_device_when_capture_had_none() {
        let host = Some(HostLoss { commit_peak_us: 58_000, ..HostLoss::default() });
        let loss = LossSummary { link: Some(HostLink::None), host, ..LossSummary::default() };
        // No status reply, host link or node line: none was expected.
        assert_eq!(
            loss_text(&loss),
            "  device     none: from this host's own radios\n  \
             host       0 not saved  slowest commit 58 ms\n"
        );
    }

    #[test]
    fn analyze_report_omits_buffer_full_figures_when_zero() {
        let mut loss = evening();
        for node in &mut loss.nodes {
            node.wifi_refused = 0;
            node.ble_refused = 0;
        }
        let text = loss_text(&loss);
        assert!(!text.contains("buffer full"), "{text}");
        assert!(text.contains("\n    N1  batches 12  heartbeats 699\n"), "{text}");

        let text = loss_text(&evening());
        assert!(text.contains("  buffer full wifi 18,220  ble 1,203\n"), "{text}");
    }

    #[test]
    fn analyze_report_prints_host_and_health_lines_when_host_rows_present() {
        let text = loss_text(&drive());
        assert_eq!(
            text,
            "  device     31,821 frames received  0 dropped (0.0%)  host read 31,821\n\
             \x20 radio link 0 packets\n\
             \x20 host link  0 host_uart_errors\n\
             \x20 host       147 skipped: 140 retries  7 incompatible  0 not saved  \
             behind ≥100 ms 31 times (worst 412 ms)  slowest commit 58 ms  queue peak 1,204\n\
             \x20 health     under-voltage in 3 samples  throttled in 0  \
             since boot: under-voltage  temp max 71.2 °C  battery min 3.62 V\n"
        );
    }

    #[test]
    fn analyze_report_names_bluetooth_threshold_when_capture_is_over_bluetooth() {
        let mut loss = drive();
        loss.link = Some(HostLink::Bluetooth);
        loss.host.as_mut().unwrap().lag_peak_us = 612_300;
        let text = loss_text(&loss);
        assert!(text.contains("  behind ≥500 ms 31 times (worst 612 ms)  "), "{text}");
    }

    #[test]
    fn analyze_report_omits_battery_clause_when_no_battery_read() {
        let mut loss = drive();
        if let Some(host) = &mut loss.host {
            host.battery_min_mv = None;
        }
        let text = loss_text(&loss);
        assert!(text.contains("temp max 71.2 °C\n"), "{text}");
        assert!(!text.contains("battery"), "{text}");
    }

    #[test]
    fn analyze_report_prints_not_saved_alone_when_host_figures_are_zero() {
        let mut loss = drive();
        loss.host = Some(HostLoss::default());
        let text = loss_text(&loss);
        assert!(text.contains("\n  host       0 not saved\n"), "{text}");
        assert!(!text.contains("health "), "no health column was read: {text}");
    }

    #[test]
    fn analyze_report_counts_failed_writes_when_capture_records_them() {
        let mut loss = drive();
        let mut said = |store_dropped, queue_dropped| {
            loss.host.as_mut().unwrap().store_dropped = store_dropped;
            loss.store = Some(StoreLoss { write_failed: 1_204, queue_dropped });
            loss_text(&loss)
        };
        // The last host row that saved holds the queue's drops and none of the failed writes.
        let text = said(500, Some(500));
        assert!(text.contains("  1,704 not saved (1,204 by failed writes)  behind"), "{text}");
        let text = said(0, Some(0));
        assert!(text.contains("  1,204 not saved (1,204 by failed writes)  behind"), "{text}");
        // With no count of the queue's drops, the larger figure is the best there is.
        let text = said(1_300, None);
        assert!(text.contains("  1,300 not saved (1,204 by failed writes)  behind"), "{text}");
        let text = said(500, None);
        assert!(text.contains("  1,204 not saved (1,204 by failed writes)  behind"), "{text}");
    }

    #[test]
    fn analyze_report_says_why_when_wartui_ended_the_capture() {
        assert_eq!(ended_text(EndedBy::LowSpace), "  ended      by wartui: disk nearly full\n");
        assert_eq!(ended_text(EndedBy::DiskFull), "  ended      by wartui: disk full\n");
    }

    #[test]
    fn analyze_report_counts_failed_writes_when_no_host_rows() {
        let store = Some(StoreLoss { write_failed: 1_204, queue_dropped: Some(0) });
        let loss = LossSummary { store, ..LossSummary::default() };
        assert_eq!(loss_text(&loss), "  host       1,204 not saved (1,204 by failed writes)\n");
    }

    #[test]
    fn analyze_report_prints_temperature_alone_when_host_is_not_a_pi() {
        let mut loss = drive();
        loss.host = Some(HostLoss { temp_max_mc: Some(48_000), ..Default::default() });
        let text = loss_text(&loss);
        assert!(text.ends_with("\n  health     temp max 48.0 °C\n"), "{text}");
    }

    #[test]
    fn analyze_report_names_every_event_when_since_boot_bits_set() {
        let mut loss = drive();
        if let Some(host) = &mut loss.host {
            host.since_boot = Some(0b1110);
        }
        let text = loss_text(&loss);
        assert!(
            text.contains("  since boot: frequency capped, throttled, soft temperature limit  "),
            "{text}"
        );
    }

    #[test]
    fn analyze_report_omits_host_lines_when_no_host_rows() {
        let text = loss_text(&evening());
        assert!(!text.contains("  host       "), "{text}");
        assert!(!text.contains("health "), "{text}");
    }

    #[test]
    fn analyze_report_names_nodes_by_label_when_on_a_carrier() {
        let loss = node_losses(vec![lost(a(0)), lost(a(1))]);
        assert_eq!(
            rows(&loss_text(&loss), "  loss by node"),
            ["    N1  batches 1", "    N2  batches 1"]
        );
    }

    #[test]
    fn analyze_report_marks_only_the_dropped_node_when_a_supply_drop_is_recorded() {
        let dropped = NodeLoss { supply_drop: true, ..lost(a(1)) };
        let loss = node_losses(vec![lost(a(0)), dropped]);
        let text = loss_text(&loss);
        assert_eq!(
            rows(&text, "  loss by node"),
            ["    N1  batches 1", "    N2  batches 1  supply drop"]
        );
        assert!(!text.contains(" V"), "no voltage figure: {text}");
    }

    #[test]
    fn analyze_report_keeps_columns_aligned_when_label_widths_differ() {
        let loss = node_losses(vec![lost(a(0)), lost(b7())]);
        assert_eq!(
            rows(&loss_text(&loss), "  loss by node"),
            ["    N1   batches 1", "    N14  batches 1"]
        );
    }
}
