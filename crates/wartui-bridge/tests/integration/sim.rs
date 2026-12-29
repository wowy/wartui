//! The simulated fleet.
//!
//! Runs on tokio's paused clock, so a sweep that takes seconds of wall time
//! completes instantly and deterministically.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use tokio::time::Instant;
use wartui_bridge::sim::{CALIBRATION_MS, SimConfig, SimTransport};
use wartui_bridge::{LinkEvent, LinkHandle};
use wartui_proto::bus::{
    Assign, DecodeError, DownType, Heartbeat, NodeBoard, Recalibrate, Recalibrated, Recalibration,
    RecordKind, Slot, Stop, UpMsg, Version,
};
use wartui_proto::calibrate::{GAP_MS, QUIET_MS};
use wartui_proto::fan::{FanDuty, FanStats};
use wartui_proto::fleet::{Report, ScanMode, Share};
use wartui_proto::hci::BleTrailer;
use wartui_proto::link::{
    BridgeToHost, HostToBridge, PowerOutcome, SD_READ_MAX, SdFileOutcome, SdFormatOutcome, SdLog,
    SdLogState, SdState, SdStatus, SupplyStats, ToNodeBody, Undelivered,
};
use wartui_proto::node::{ASSIGNED_BEAT_MS, CHANNEL_DWELL_MS, IDLE_BEAT_MS};
use wartui_proto::plan::{
    ChannelPool, ChannelSet, IndexRun, PlanSettings, Planner, SparseNodes, is_quiet,
};
use wartui_proto::sd::{SdSpeed, format};

/// One record a node sent, as the bridge forwarded it.
///
/// Held as owned bytes because a `SightingMsg` borrows its SSID from the body, so the caller
/// has to own the bytes to hold one.
struct Rec {
    slot: Slot,
    kind: u8,
    body: Vec<u8>,
}

impl Rec {
    fn msg(&self) -> Result<UpMsg<'_>, DecodeError> {
        UpMsg::decode(self.kind, &self.body)
    }
}

/// The next record a node sent.
async fn next_frame(link: &mut LinkHandle) -> Rec {
    loop {
        if let LinkEvent::Message(BridgeToHost::FromNode { slot, kind, body, .. }) =
            link.recv().await.expect("simulator keeps running")
        {
            let rec = Rec { slot, kind, body: body.to_vec() };
            rec.msg().expect("simulator emits valid records");
            return rec;
        }
    }
}

fn heartbeat_of(rec: &Rec) -> Option<Heartbeat> {
    match rec.msg() {
        Ok(UpMsg::Heartbeat(heartbeat)) => Some(heartbeat),
        _ => None,
    }
}

/// Wait for the next heartbeat from `want`, returning when it arrived.
async fn next_heartbeat_from(link: &mut LinkHandle, want: Slot) -> Instant {
    loop {
        let rec = next_frame(link).await;
        if rec.slot == want && heartbeat_of(&rec).is_some() {
            return Instant::now();
        }
    }
}

/// Wait for the next heartbeat from `want`, returning when it arrived and the
/// counter it carried — the sweep-count proof, since a heartbeat's own cadence
/// is fixed and carries none.
async fn next_heartbeat_counter_from(link: &mut LinkHandle, want: Slot) -> (Instant, u32) {
    loop {
        let rec = next_frame(link).await;
        if rec.slot == want
            && let Some(heartbeat) = heartbeat_of(&rec)
        {
            return (Instant::now(), heartbeat.counter);
        }
    }
}

/// Wait for the next heartbeat from `want`, returning it decoded.
async fn next_heartbeat_msg_from(link: &mut LinkHandle, want: Slot) -> Heartbeat {
    loop {
        let rec = next_frame(link).await;
        if rec.slot == want
            && let Some(heartbeat) = heartbeat_of(&rec)
        {
            return heartbeat;
        }
    }
}

fn assign_command(slot: Slot, assign: Assign) -> HostToBridge {
    let body = ToNodeBody::from_slice(&assign.encode()).expect("an assignment fits");
    HostToBridge::ToNode { slot, id: 1, kind: DownType::Assign.as_u8(), body }
}

fn stop_command(slot: Slot) -> HostToBridge {
    let body = ToNodeBody::from_slice(&Stop.encode()).expect("a stop fits");
    HostToBridge::ToNode { slot, id: 1, kind: DownType::Stop.as_u8(), body }
}

/// Every Wi-Fi address node 0 reports until its next heartbeat whose epoch `until` accepts.
async fn addresses_until(link: &mut LinkHandle, until: impl Fn(u8) -> bool) -> HashSet<[u8; 6]> {
    let node = SimTransport::node_slot(0);
    let mut seen = HashSet::new();
    loop {
        let rec = next_frame(link).await;
        match rec.msg() {
            Ok(UpMsg::Heartbeat(beat)) if rec.slot == node && until(beat.epoch) => {
                return seen;
            }
            Ok(UpMsg::Sightings(batch)) if rec.slot == node => {
                seen.extend(batch.iter().map(|(sighting, _)| sighting.bssid));
            }
            _ => {}
        }
    }
}

/// A slot the default fleets leave empty.
fn empty_slot() -> Slot {
    Slot::new(1, 6).expect("B7")
}

/// An assignment for node 0 sent by hand, as a `ToNode`, for what a node does with one the
/// planner never sends. The bridge's planner stops a node holding an epoch while it is stopped,
/// so only a test about the node's first answer uses it.
fn assign(link: &LinkHandle, version: u8, channels: ChannelSet, ble: bool) {
    link.send_urgent(assign_command(
        SimTransport::node_slot(0),
        Assign { epoch: version, flags: Assign::flags_for(ble), channels },
    ))
    .expect("queued");
}

/// Ask the bridge's planner to scan, as `wartui run` does. A wartui node idles and collects
/// nothing until told what to scan, so a test that wants to see anything starts the scan first.
fn start(link: &LinkHandle, bluetooth: bool) {
    link.send_urgent(HostToBridge::StartScan { bluetooth }).expect("queued");
}

/// Ask the bridge's planner to idle every node.
fn stop(link: &LinkHandle) {
    link.send_urgent(HostToBridge::StopScan).expect("queued");
}

/// The next plan the bridge reports that `want` accepts.
async fn report_where(link: &mut LinkHandle, want: impl Fn(&Report) -> bool) -> Report {
    loop {
        if let LinkEvent::Message(BridgeToHost::Fleet(report)) =
            link.recv().await.expect("simulator keeps running")
            && want(&report)
        {
            return report;
        }
    }
}

/// The slot the planner gives the Bluetooth scan in a fleet of `count`: the highest.
fn scanner(count: u8) -> Slot {
    SimTransport::node_slot(count - 1)
}

/// How many distinct Wi-Fi addresses are among the first `sightings` a lone node reports
/// from a neighborhood of forty networks.
async fn distinct_addresses(sightings_per_address: Option<u32>, sightings: usize) -> usize {
    let mut link = SimTransport::new(SimConfig {
        node_count: 1,
        wifi_networks: 40,
        ble_chance: 0.0,
        sightings_per_address,
        ..SimConfig::default()
    })
    .start()
    .expect("simulator starts");
    start(&link, false);

    let mut seen = HashSet::new();
    let mut reported = 0;
    'outer: while reported < sightings {
        let rec = next_frame(&mut link).await;
        let Ok(UpMsg::Sightings(batch)) = rec.msg() else { continue };
        for (sighting, _) in batch.iter() {
            seen.insert(sighting.bssid);
            reported += 1;
            if reported >= sightings {
                break 'outer;
            }
        }
    }
    seen.len()
}

#[tokio::test(start_paused = true)]
async fn sim_transport_tracks_distinct_macs_when_neighborhood_is_moving_vs_parked() {
    // Parked, forty networks fit the dedup ring, so whatever is reported again is one of
    // the same forty: the ring's refresh, not a new device.
    assert!(distinct_addresses(None, 120).await <= 40);
    // Moving on after two hearings, a network the ring suppressed once comes back under
    // an address it has never held, so every report is a device not seen before.
    assert_eq!(distinct_addresses(Some(2), 120).await, 120);
}

/// The next answer the bridge gives a `ToNode`.
async fn next_send_result(link: &mut LinkHandle) -> Result<u16, Undelivered> {
    loop {
        match link.recv().await.expect("running") {
            LinkEvent::Message(BridgeToHost::Delivered { id }) => return Ok(id),
            LinkEvent::Message(BridgeToHost::Undelivered { reason, .. }) => return Err(reason),
            _ => {}
        }
    }
}

/// Every channel there is, which is what a lone node on the `All` pool holds.
fn everything() -> ChannelSet {
    ChannelPool::All.channels()
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_emits_connected_event_first_when_simulation_starts() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    match link.recv().await.expect("an event") {
        LinkEvent::Connected(info) => {
            assert!(info.fw_version.ends_with("-sim"));
        }
        other => panic!("expected Connected first, got {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_receives_heartbeats_from_all_nodes_when_fleet_runs() {
    let config = SimConfig { node_count: 4, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");

    let mut seen: HashSet<(Slot, [u8; 6])> = HashSet::new();
    while seen.len() < 4 {
        let rec = next_frame(&mut link).await;
        if let Some(heartbeat) = heartbeat_of(&rec) {
            seen.insert((rec.slot, heartbeat.mac));
        }
    }
    // Node i sits in slot i, and its heartbeat names its own MAC.
    let expected: HashSet<(Slot, [u8; 6])> =
        (0..4).map(|i| (SimTransport::node_slot(i), SimTransport::node_mac(i))).collect();
    assert_eq!(seen, expected);
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_stamps_node_frames_in_order_when_fleet_runs() {
    // The bridge stamps a record where it takes it off the bus, so the host reads the stamps in
    // order, and its lag estimate counts each step as time on the bridge's clock.
    let config = SimConfig { node_count: 6, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, false);

    let mut last_rx_us = 0;
    let mut frames = 0;
    while frames < 300 {
        let event = link.recv().await.expect("simulator keeps running");
        let LinkEvent::Message(BridgeToHost::FromNode { rx_us, .. }) = event else { continue };
        assert!(rx_us >= last_rx_us, "frame {frames} stamped {rx_us} after {last_rx_us}");
        last_rx_us = rx_us;
        frames += 1;
    }
}

#[tokio::test(start_paused = true)]
async fn sim_node_increments_heartbeat_counter_monotonically_when_operating() {
    let config = SimConfig { node_count: 1, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");

    let mut counters = Vec::new();
    while counters.len() < 3 {
        if let Some(heartbeat) = heartbeat_of(&next_frame(&mut link).await) {
            counters.push(heartbeat.counter);
        }
    }
    assert_eq!(counters, vec![1, 2, 3], "a fresh node counts up from its boot");
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_emits_valid_sightings_with_negative_rssi_when_nodes_sniff() {
    let config = SimConfig { node_count: 1, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, false);

    let mut checked = 0;
    while checked < 20 {
        let rec = next_frame(&mut link).await;
        let Ok(UpMsg::Sightings(batch)) = rec.msg() else { continue };
        for (sighting, _) in batch.iter() {
            assert!(sighting.rssi < 0, "signal strengths are negative dBm");
            checked += 1;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_node_deduplicates_wifi_sightings_when_operating_in_static_neighborhood() {
    // A simulator that streamed the same networks forever would leave the fleet view
    // wrong about observation rates.
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, false);

    let mut counts: HashMap<[u8; 6], usize> = HashMap::new();
    let mut sweeps = 0;
    while sweeps < 3 {
        let rec = next_frame(&mut link).await;
        match rec.msg() {
            Ok(UpMsg::Heartbeat(_)) => sweeps += 1,
            Ok(UpMsg::Sightings(batch)) => {
                for (sighting, _) in batch.iter() {
                    *counts.entry(sighting.bssid).or_default() += 1;
                }
            }
            _ => {}
        }
    }
    assert!(!counts.is_empty(), "the fake neighborhood should not be empty");
    let repeats: Vec<_> = counts.iter().filter(|(_, n)| **n > 1).collect();
    assert!(repeats.is_empty(), "networks reported more than once over 3 sweeps: {repeats:?}");
}

#[tokio::test(start_paused = true)]
async fn sim_node_generates_new_ble_sightings_when_advertiser_addresses_rotate() {
    let config = SimConfig { node_count: 2, ble_chance: 1.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, true);

    let mut ble = HashSet::new();
    let mut sweeps = 0;
    while sweeps < 3 {
        let rec = next_frame(&mut link).await;
        match rec.msg() {
            Ok(UpMsg::Heartbeat(_)) if rec.slot == scanner(2) => sweeps += 1,
            Ok(UpMsg::Sightings(batch)) => {
                for (sighting, _) in batch.iter().filter(|(s, _)| s.kind == RecordKind::Ble) {
                    ble.insert(sighting.bssid);
                }
            }
            _ => {}
        }
    }
    assert!(ble.len() > 10, "rotating BLE addresses should keep producing new sightings");
}

#[tokio::test(start_paused = true)]
async fn sim_node_sends_node_shaped_ble_records_when_holding_bluetooth_scan() {
    // Every record carries a trailer a node would send, and some a name, so a run under
    // `--sim` exercises both on the host.
    let config = SimConfig { node_count: 2, ble_chance: 1.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, true);

    let (mut named, mut nameless, mut identified) = (0, 0, 0);
    while named + nameless < 50 {
        let rec = next_frame(&mut link).await;
        let Ok(UpMsg::Sightings(batch)) = rec.msg() else { continue };
        for (sighting, _) in batch.iter().filter(|(s, _)| s.kind == RecordKind::Ble) {
            let trailer = BleTrailer::decode(sighting.ext).expect("a node's trailer");
            identified += usize::from(trailer.mfgr.is_some());
            if sighting.ssid.is_empty() { nameless += 1 } else { named += 1 }
        }
    }
    assert!(named > 0 && nameless > 0, "{named} named, {nameless} not");
    assert!(identified > 0, "and some carry an identifier");
}

#[tokio::test(start_paused = true)]
async fn sim_node_heartbeats_at_assigned_beat_when_holding_bluetooth_scan() {
    // The heartbeat cadence is ASSIGNED_BEAT_MS, checked only between scans. The
    // schedule advances from the deadline rather than the fire time, so every gap stays
    // within one scan step of ASSIGNED_BEAT_MS, and the mean is exact.
    const SIM_SCAN_MS: u128 = 500; // mirrors the sim's own scan length

    let config = SimConfig { node_count: 2, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, true);

    let mut beats = Vec::new();
    let mut ble = 0;
    while beats.len() < 12 {
        let rec = next_frame(&mut link).await;
        if rec.slot != scanner(2) {
            continue;
        }
        match rec.msg() {
            Ok(UpMsg::Heartbeat(_)) => beats.push(tokio::time::Instant::now()),
            Ok(UpMsg::Sightings(batch)) => {
                ble += batch.iter().filter(|(s, _)| s.kind == RecordKind::Ble).count();
            }
            _ => {}
        }
    }
    let gaps: Vec<u128> = beats.windows(2).map(|pair| (pair[1] - pair[0]).as_millis()).collect();
    // The first gap straddles the idle-to-assigned transition and is off the
    // schedule; every gap after it is on it, across a full wrap of the cycle.
    let checked = &gaps[1..];
    assert!(
        checked.iter().all(|gap| gap.abs_diff(u128::from(ASSIGNED_BEAT_MS)) <= SIM_SCAN_MS),
        "every gap within one scan step of ASSIGNED_BEAT_MS: {gaps:?}"
    );
    let mean = checked.iter().sum::<u128>() / checked.len() as u128;
    assert_eq!(
        mean,
        u128::from(ASSIGNED_BEAT_MS),
        "no cumulative drift over a full wrap: {gaps:?}"
    );
    assert!(ble > 0, "and the default advertiser rate still produces some: {ble}");
}

#[tokio::test(start_paused = true)]
async fn sim_node_reports_only_ble_sightings_when_holding_ble_flag() {
    // The point of the split: the node holding the scan sweeps nothing, so every sighting
    // it produces is an advertiser, reported every scan rather than every sweep.
    let config = SimConfig { node_count: 2, ble_chance: 1.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, true);

    let mut wifi = 0;
    let mut ble = 0;
    let mut beats = 0;
    while beats < 4 {
        let rec = next_frame(&mut link).await;
        if rec.slot != scanner(2) {
            continue;
        }
        match rec.msg() {
            Ok(UpMsg::Heartbeat(_)) => beats += 1,
            Ok(UpMsg::Sightings(batch)) => {
                for (sighting, _) in batch.iter() {
                    if sighting.kind == RecordKind::Ble { ble += 1 } else { wifi += 1 }
                }
            }
            _ => {}
        }
    }
    assert_eq!(wifi, 0, "a Bluetooth node sniffs no Wi-Fi at all");
    assert!(ble > 10, "and reports advertisers every cycle instead: {ble}");
}

#[tokio::test(start_paused = true)]
async fn sim_node_idles_without_sightings_when_assigned_empty_channels_without_ble() {
    // The one assignment the host never sends. A node that took it literally would loop
    // on nothing, so it counts as never having been told anything: it idles, which
    // means the idle beat and no sightings of any kind.
    let config = SimConfig { node_count: 1, ble_chance: 1.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    assign(&link, 1, ChannelSet::empty(), false);

    let mut sightings = 0;
    let mut beats = 0;
    while beats < 4 {
        let rec = next_frame(&mut link).await;
        match rec.msg() {
            Ok(UpMsg::Heartbeat(_)) => beats += 1,
            Ok(UpMsg::Sightings(batch)) => sightings += batch.iter().count(),
            _ => {}
        }
    }
    assert_eq!(sightings, 0, "an idle node collects nothing");
}

#[tokio::test(start_paused = true)]
async fn sim_node_reports_epoch_zero_until_assigned_then_the_adopted_epoch() {
    // The heartbeat carries the epoch the node holds, so adoption is confirmed
    // by the epoch on the next heartbeat rather than inferred from cadence.
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let node = SimTransport::node_slot(0);

    let parked = next_heartbeat_msg_from(&mut link, node).await;
    assert_eq!(parked.epoch, 0, "unassigned since boot, nothing adopted yet");

    start(&link, false);
    let share = report_where(&mut link, |report| !report.shares.is_empty()).await.shares[0];

    // Skip the heartbeat that straddles the assignment landing mid-sweep.
    next_heartbeat_msg_from(&mut link, node).await;
    let adopted = next_heartbeat_msg_from(&mut link, node).await;
    assert_ne!(share.epoch, 0);
    assert_eq!(adopted.epoch, share.epoch, "the next clean heartbeat reports the adopted epoch");
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_announces_fourteen_node_carrier_when_simulation_starts() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    match link.recv().await.expect("an event") {
        LinkEvent::Connected(info) => assert_eq!(info.node_board, NodeBoard::Carrier14),
        other => panic!("expected Connected first, got {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn sim_node_boots_afresh_when_power_cycled() {
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let node = SimTransport::node_slot(0);
    start(&link, false);
    while next_heartbeat_msg_from(&mut link, node).await.epoch == 0 {}

    link.send_bulk(HostToBridge::PowerCycle { slot: node }).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::PowerCycled { slot, outcome }) =
            link.recv().await.expect("simulator keeps running")
        {
            assert_eq!((slot, outcome), (node, PowerOutcome::Done));
            break;
        }
    }
    // A heartbeat already on its way may arrive first; the reboot's follows it.
    let mut rebooted = false;
    for _ in 0..3 {
        let beat = next_heartbeat_msg_from(&mut link, node).await;
        if beat.epoch == 0 {
            rebooted = true;
            break;
        }
    }
    assert!(rebooted, "the node forgot its assignment, as a real reboot does");
}

/// The answer of the node at `index` to a request to calibrate its receiver again.
async fn recalibrated(link: &mut LinkHandle, index: u8) -> Recalibrated {
    let slot = SimTransport::node_slot(index);
    let body = ToNodeBody::from_slice(&Recalibrate.encode()).expect("an empty body fits");
    link.send_bulk(HostToBridge::ToNode { slot, id: 1, kind: DownType::Recalibrate.as_u8(), body })
        .expect("queued");
    loop {
        let rec = next_frame(link).await;
        if let Ok(UpMsg::Recalibrated(answer)) = rec.msg() {
            assert_eq!(rec.slot, slot);
            return answer;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_node_answers_with_its_result_when_asked_to_calibrate() {
    let config = SimConfig {
        node_count: 2,
        ble_chance: 0.0,
        radio_off_node: Some(1),
        ..SimConfig::default()
    };
    let mut link = SimTransport::new(config).start().expect("starts");
    let want = |index, result, took_ms| Recalibrated {
        mac: SimTransport::node_mac(index),
        result,
        took_ms,
    };

    let healthy = recalibrated(&mut link, 0).await;
    assert_eq!(healthy, want(0, Recalibration::Calibrated, CALIBRATION_MS));
    let radio_off = recalibrated(&mut link, 1).await;
    assert_eq!(radio_off, want(1, Recalibration::RadioOff, 0));
}

/// The nodes that calibrated over the next 20 s with nobody but the bridge asking, by index, each
/// with when its answer came.
async fn calibrations(link: &mut LinkHandle) -> Vec<(u8, Instant)> {
    let mut answers = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while let Ok(event) = tokio::time::timeout_at(deadline, link.recv()).await {
        let LinkEvent::Message(BridgeToHost::FromNode { slot, kind, body, .. }) =
            event.expect("running")
        else {
            continue;
        };
        if let Ok(UpMsg::Recalibrated(answer)) = UpMsg::decode(kind, &body) {
            let index = slot.as_u8();
            let result = Recalibration::Calibrated;
            let mac = SimTransport::node_mac(index);
            assert_eq!(answer, Recalibrated { mac, result, took_ms: CALIBRATION_MS });
            answers.push((index, Instant::now()));
        }
    }
    answers
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_has_each_node_calibrate_once_apart_when_fleet_starts() {
    let config = SimConfig { node_count: 3, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let started = Instant::now();

    let answers = calibrations(&mut link).await;

    assert_eq!(answers.iter().map(|(node, _)| *node).collect::<Vec<_>>(), [0, 1, 2]);
    assert!(answers[0].1 - started >= Duration::from_millis(QUIET_MS), "once every node is up");
    for pair in answers.windows(2) {
        assert!(pair[1].1 - pair[0].1 >= Duration::from_millis(GAP_MS), "{answers:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_has_one_node_calibrate_again_when_it_alone_was_power_cycled() {
    let config = SimConfig { node_count: 3, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    assert_eq!(calibrations(&mut link).await.len(), 3);

    let slot = SimTransport::node_slot(1);
    link.send_bulk(HostToBridge::PowerCycle { slot }).expect("queued");

    let answers = calibrations(&mut link).await;
    assert_eq!(answers.iter().map(|(node, _)| *node).collect::<Vec<_>>(), [1]);
}

/// The presence mask the next `Status` reports.
async fn next_present(link: &mut LinkHandle) -> u32 {
    link.send_bulk(HostToBridge::GetStatus).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::Status { present, .. }) =
            link.recv().await.expect("running")
        {
            return present;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_populated_slots_present_when_nodes_have_booted() {
    let config = SimConfig { node_count: 3, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    for index in 0..3 {
        next_heartbeat_from(&mut link, SimTransport::node_slot(index)).await;
    }
    assert_eq!(next_present(&mut link).await, 0b111, "A1 to A3, and no empty slot");
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_slot_absent_when_power_cycled_until_node_boots() {
    let config = SimConfig { node_count: 2, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let node = SimTransport::node_slot(0);
    next_heartbeat_from(&mut link, node).await;
    next_heartbeat_from(&mut link, SimTransport::node_slot(1)).await;
    assert_eq!(next_present(&mut link).await, 0b11);

    link.send_bulk(HostToBridge::PowerCycle { slot: node }).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::PowerCycled { .. }) =
            link.recv().await.expect("running")
        {
            break;
        }
    }
    let cycled = Instant::now();
    // The paused clock moves only through timers, so the node is still inside its second-long
    // hold at each of these, however the tasks are scheduled.
    assert_eq!(next_present(&mut link).await, 0b10, "A1 is off once the cycle is answered");
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(next_present(&mut link).await, 0b10, "and stays off through the hold");
    link.send_urgent(stop_command(node)).expect("queued");
    assert_eq!(next_send_result(&mut link).await, Err(Undelivered::NoNode), "no node to take it");

    let back = next_heartbeat_from(&mut link, node).await;
    assert!(back - cycled >= Duration::from_secs(1), "not before the hold ends");
    assert_eq!(next_present(&mut link).await, 0b11, "A1 is back once its node boots");
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_restarts_every_node_when_asked() {
    let asked = Arc::new(AtomicU32::new(0));
    let config = SimConfig {
        node_count: 3,
        ble_chance: 0.0,
        restart_requests: Some(Arc::clone(&asked)),
        ..SimConfig::default()
    };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, false);
    for index in 0..3 {
        while next_heartbeat_msg_from(&mut link, SimTransport::node_slot(index)).await.epoch == 0 {}
    }

    link.send_bulk(HostToBridge::RestartNodes).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::NodesRestarted { outcome }) =
            link.recv().await.expect("running")
        {
            assert_eq!(outcome, PowerOutcome::Done);
            break;
        }
    }
    assert_eq!(asked.load(Ordering::Relaxed), 1);
    assert_eq!(next_present(&mut link).await, 0, "every node is off through the hold");
    for index in 0..3 {
        let beat = next_heartbeat_msg_from(&mut link, SimTransport::node_slot(index)).await;
        assert_eq!(beat.epoch, 0, "node {index} booted afresh");
    }
    assert_eq!(next_present(&mut link).await, 0b111);
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_announces_given_version_when_set() {
    let version = Version::new(3, 0, 7);
    let config = SimConfig { bridge_version: version, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    match link.recv().await.expect("an event") {
        LinkEvent::Connected(info) => assert_eq!(info.version, version),
        other => panic!("expected Connected first, got {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn sim_node_reports_new_epoch_when_pool_is_narrowed() {
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let node = SimTransport::node_slot(0);
    start(&link, false);

    next_heartbeat_msg_from(&mut link, node).await;
    let first = next_heartbeat_msg_from(&mut link, node).await;
    assert_ne!(first.epoch, 0);

    link.send_urgent(HostToBridge::SetPool { pool: ChannelPool::Us }).expect("queued");
    let share = report_where(&mut link, |report| report.pool == ChannelPool::Us).await.shares[0];
    assert_ne!(share.epoch, first.epoch, "a narrower share takes a new epoch");

    // Skip the heartbeat that straddles the change, then check a clean one.
    next_heartbeat_msg_from(&mut link, node).await;
    let narrowed = next_heartbeat_msg_from(&mut link, node).await;
    assert_eq!(narrowed.epoch, share.epoch, "the heartbeat reports the new epoch after narrowing");
}

#[tokio::test(start_paused = true)]
async fn sim_node_heartbeats_at_assigned_beat_when_sweeping() {
    // A share of a few channels, a full fleet's, sweeps many times inside one heartbeat
    // interval: the beat is checked only between dwells, and the schedule advances from the
    // deadline rather than the fire time, so every gap stays within one dwell of
    // ASSIGNED_BEAT_MS and the mean is exact, while the counter climbs by many sweeps between
    // any two beats.
    let config = SimConfig { node_count: 14, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let node = SimTransport::node_slot(0);
    start(&link, false);

    let mut beats = Vec::new();
    while beats.len() < 12 {
        beats.push(next_heartbeat_counter_from(&mut link, node).await);
    }
    let gaps: Vec<u128> =
        beats.windows(2).map(|pair| (pair[1].0 - pair[0].0).as_millis()).collect();
    // The first gap straddles the idle-to-assigned transition and is off the
    // schedule; every gap after it is on it, across a full wrap of the cycle.
    let checked = &gaps[1..];
    assert!(
        checked
            .iter()
            .all(|gap| gap.abs_diff(u128::from(ASSIGNED_BEAT_MS)) <= u128::from(CHANNEL_DWELL_MS)),
        "every gap within one dwell step of ASSIGNED_BEAT_MS: {gaps:?}"
    );
    let mean = checked.iter().sum::<u128>() / checked.len() as u128;
    assert_eq!(
        mean,
        u128::from(ASSIGNED_BEAT_MS),
        "no cumulative drift over a full wrap: {gaps:?}"
    );

    let (_, c1) = beats[1];
    let (_, c2) = beats[2];
    assert!(c2 - c1 > 1, "many sweeps complete inside one heartbeat interval: {c1} -> {c2}");
}

#[tokio::test(start_paused = true)]
async fn sim_node_waits_a_full_beat_when_reassigned_after_idling() {
    // A stale `next_beat` left over from a share this node held before it
    // went idle must not fire on the very first dwell once it is reassigned.
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let node = SimTransport::node_slot(0);

    start(&link, false);
    // Let its next_beat deadline pass at least once while assigned, so it is
    // well in the past by the time this node goes idle.
    next_heartbeat_from(&mut link, node).await;
    next_heartbeat_from(&mut link, node).await;

    stop(&link);

    // Drain idle heartbeats until a whole beat interval has passed while
    // idle, so a stale deadline would be long overdue by the time this node
    // is reassigned. Draining rather than sleeping blind is what keeps a
    // backlog of idle beats from being mistaken for the first fresh one below.
    let past_a_beat =
        tokio::time::Instant::now() + Duration::from_millis(u64::from(ASSIGNED_BEAT_MS));
    let mut last_idle_at = next_heartbeat_from(&mut link, node).await;
    while tokio::time::Instant::now() < past_a_beat {
        last_idle_at = next_heartbeat_from(&mut link, node).await;
    }

    start(&link, false);
    let first = next_heartbeat_from(&mut link, node).await;
    let gap = (first - last_idle_at).as_millis();
    // At least a whole interval — the fix — never a mere dwell,
    // which is what the stale-deadline bug produced. The idle beat already in
    // flight when the reassignment lands can add up to one more IDLE_BEAT_MS,
    // since it is not cut short.
    assert!(
        gap >= u128::from(ASSIGNED_BEAT_MS) && gap <= u128::from(ASSIGNED_BEAT_MS + IDLE_BEAT_MS),
        "the first heartbeat after reassignment waits a full interval, not one dwell: {gap} ms"
    );
}

#[tokio::test(start_paused = true)]
async fn sim_node_advances_counter_once_per_scan_when_holding_bluetooth_scan() {
    // The counter is the proof visible without serial access, and it should climb
    // at a steady rate every heartbeat interval: one count per scan, not one per
    // heartbeat.
    let config = SimConfig { node_count: 2, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let node = scanner(2);
    start(&link, true);

    next_heartbeat_from(&mut link, node).await;
    let (_, c1) = next_heartbeat_counter_from(&mut link, node).await;
    let (_, c2) = next_heartbeat_counter_from(&mut link, node).await;
    let (_, c3) = next_heartbeat_counter_from(&mut link, node).await;

    assert!(c2 - c1 > 1, "several scans complete inside one heartbeat interval: {c1} -> {c2}");
    assert_eq!(c2 - c1, c3 - c2, "a steady per-scan rate: {c1}, {c2}, {c3}");
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_delivered_when_assignment_sent_to_active_node() {
    let config = SimConfig { node_count: 1, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    assign(&link, 1, ChannelSet::from_run(IndexRun::new(4, 8)), false);
    assert_eq!(next_send_result(&mut link).await, Ok(1));
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_no_node_when_assignment_sent_to_empty_slot() {
    // The host must be able to tell delivery from a successful enqueue.
    let config = SimConfig { node_count: 1, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");

    link.send_urgent(assign_command(
        empty_slot(),
        Assign { epoch: 1, flags: 0, channels: ChannelSet::from_run(IndexRun::new(0, 3)) },
    ))
    .expect("queued");
    assert_eq!(next_send_result(&mut link).await, Err(Undelivered::NoNode));
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_delivered_when_stop_sent_to_active_node() {
    let config = SimConfig { node_count: 1, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    link.send_urgent(stop_command(SimTransport::node_slot(0))).expect("queued");
    assert_eq!(next_send_result(&mut link).await, Ok(1));
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_no_node_when_stop_sent_to_empty_slot() {
    let config = SimConfig { node_count: 1, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    link.send_urgent(stop_command(empty_slot())).expect("queued");
    assert_eq!(next_send_result(&mut link).await, Err(Undelivered::NoNode));
}

#[tokio::test(start_paused = true)]
async fn sim_node_idles_at_epoch_zero_without_sightings_when_stopped() {
    // A stopped node is the node at boot: epoch 0 at the idle beat, collecting nothing.
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, false);
    assert!(!addresses_until(&mut link, |e| e != 0).await.is_empty(), "sweeping before the stop");

    stop(&link);
    // Whatever was reported before the stop landed comes ahead of the first epoch-0 beat.
    addresses_until(&mut link, |e| e == 0).await;
    let mut last = Instant::now();
    let mut beats = 0;
    while beats < 4 {
        let rec = next_frame(&mut link).await;
        match rec.msg() {
            Ok(UpMsg::Heartbeat(beat)) => {
                assert_eq!(beat.epoch, 0, "a stopped node holds no assignment");
                let gap = Instant::now() - last;
                assert_eq!(gap, Duration::from_millis(u64::from(IDLE_BEAT_MS)), "the idle beat");
                last = Instant::now();
                beats += 1;
            }
            Ok(UpMsg::Sightings(_)) => panic!("a stopped node reports nothing"),
            _ => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_flushes_dedup_rings_when_scan_stops_then_starts() {
    // A stop empties every node's ring, so a scan started after it reports what the nodes had
    // already reported.
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, false);
    let before = addresses_until(&mut link, |e| e != 0).await;
    assert!(!before.is_empty(), "sweeping before the stop");

    stop(&link);
    addresses_until(&mut link, |e| e == 0).await;

    start(&link, false);
    let after = addresses_until(&mut link, |e| e != 0).await;
    assert!(
        !after.is_disjoint(&before),
        "addresses reported before the stop are reported again after it"
    );
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_flushes_dedup_rings_when_stop_and_start_arrive_together() {
    // Back to back, as `wartui run` restarts a scanning fleet: the stop is still delivered,
    // so the start that follows it finds an emptied ring.
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, false);
    let before = addresses_until(&mut link, |e| e != 0).await;

    stop(&link);
    start(&link, false);
    let after = addresses_until(&mut link, |e| e != 0).await;
    assert!(!after.is_disjoint(&before), "the stop between the two scans emptied the ring");
}

#[tokio::test(start_paused = true)]
async fn sim_node_ignores_retransmitted_assignment_when_epoch_version_is_unchanged() {
    // Nodes compare with `!=`, and a node that has never heard the host holds
    // version 0. Re-sending the version it already has changes nothing, which
    // is exactly why the host must persist a monotonic counter across restarts.
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let node = SimTransport::node_slot(0);

    start(&link, false);
    let held = loop {
        let beat = next_heartbeat_msg_from(&mut link, node).await;
        if beat.epoch != 0 {
            break beat.epoch;
        }
    };

    // The same epoch, saying something completely different: acknowledged and then
    // discarded. The planner still wants what the node holds, so it sends nothing over it.
    let mut one = ChannelSet::empty();
    one.insert(0);
    assign(&link, held, one, false);

    let first = next_heartbeat_from(&mut link, node).await;
    let second = next_heartbeat_from(&mut link, node).await;
    let period = second - first;
    assert!(
        period > tokio::time::Duration::from_millis(2000),
        "epoch {held} is what the node already holds, so it should still be sweeping \
         the whole pool, but the period was {period:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_answers_status_request_when_queried() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    link.send_bulk(HostToBridge::GetStatus).expect("queued");

    loop {
        if let LinkEvent::Message(BridgeToHost::Status { .. }) = link.recv().await.expect("running")
        {
            return;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_no_supply_lost_when_queried() {
    // A carrier's node supply, which the simulator never loses.
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    link.send_bulk(HostToBridge::GetStatus).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::Status { supply, .. }) =
            link.recv().await.expect("running")
        {
            let never = SupplyStats { lost: 0, lost_at_ms: None, back_at_ms: None, out: false };
            assert_eq!(supply, Some(never));
            return;
        }
    }
}

/// The fan the next `Status` reports.
async fn next_fan(link: &mut LinkHandle) -> Option<FanStats> {
    link.send_bulk(HostToBridge::GetStatus).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::Status { fan, .. }) =
            link.recv().await.expect("running")
        {
            return fan;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_duty_set_when_host_sets_fan() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    let full = next_fan(&mut link).await.expect("a carrier has a fan");
    assert_eq!(full.duty, FanDuty::FULL, "no flash, so it starts at full");

    let duty = FanDuty::new(40).expect("in range");
    link.send_bulk(HostToBridge::SetFan { duty }).expect("queued");
    let set = next_fan(&mut link).await.expect("a carrier has a fan");

    assert_eq!(set.duty, duty);
    assert!(set.rpm.expect("a speed") < full.rpm.expect("a speed"), "slower at 40%");
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_fan_stopped_when_duty_is_below_15_percent() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    // As the bench fan: stopped at 10 %, turning from 15 %.
    for (pct, turns) in [(10, false), (15, true)] {
        let duty = FanDuty::new(pct).expect("in range");
        link.send_bulk(HostToBridge::SetFan { duty }).expect("queued");
        let fan = next_fan(&mut link).await.expect("a carrier has a fan");
        assert_eq!(fan.rpm.expect("a speed") > 0, turns, "{pct}%");
    }
}

/// The pool the next `Status` reports.
async fn next_pool(link: &mut LinkHandle) -> ChannelPool {
    link.send_bulk(HostToBridge::GetStatus).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::Status { pool, .. }) =
            link.recv().await.expect("running")
        {
            return pool;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_pool_set_when_host_sets_pool() {
    let config = SimConfig { pool: ChannelPool::Eu, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    assert_eq!(next_pool(&mut link).await, ChannelPool::Eu, "seeded from the config");

    link.send_bulk(HostToBridge::SetPool { pool: ChannelPool::Us }).expect("queued");
    assert_eq!(next_pool(&mut link).await, ChannelPool::Us);
}

/// The planner the next `Status` reports.
async fn next_planner(link: &mut LinkHandle) -> PlanSettings {
    link.send_bulk(HostToBridge::GetStatus).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::Status { planner, .. }) =
            link.recv().await.expect("running")
        {
            return planner;
        }
    }
}

/// The even planner.
const EVEN: PlanSettings = PlanSettings { planner: Planner::Even, sparse_nodes: SparseNodes::AUTO };

/// The weighted planner asking for `sparse_nodes`.
const fn weighted(sparse_nodes: SparseNodes) -> PlanSettings {
    PlanSettings { planner: Planner::Weighted, sparse_nodes }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_planner_set_when_host_sets_planner() {
    let one = SparseNodes::fixed(1).expect("in range");
    let config = SimConfig { planner: weighted(one), ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    assert_eq!(next_planner(&mut link).await, weighted(one), "seeded from the config");

    let planner = weighted(SparseNodes::fixed(3).expect("in range"));
    link.send_bulk(HostToBridge::SetPlanner { planner }).expect("queued");
    assert_eq!(next_planner(&mut link).await, planner);
    link.send_bulk(HostToBridge::SetPlanner { planner: EVEN }).expect("queued");
    assert_eq!(next_planner(&mut link).await, EVEN, "back to the even planner");
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_puts_quiet_channels_on_highest_slots_when_planner_is_set_to_weighted() {
    let config = SimConfig {
        node_count: 10,
        ble_chance: 0.0,
        pool: ChannelPool::Us,
        planner: EVEN,
        ..SimConfig::default()
    };
    let mut link = SimTransport::new(config).start().expect("starts");
    for index in 0..10 {
        next_heartbeat_from(&mut link, SimTransport::node_slot(index)).await;
    }
    start(&link, false);
    let even = report_where(&mut link, |report| report.shares.len() == 10).await;
    let busy = |share: &Share| !share.channels.indices().all(is_quiet);
    assert!(even.shares[8..].iter().all(busy), "the even deal gives them busy channels too");

    let planner = weighted(SparseNodes::AUTO);
    link.send_urgent(HostToBridge::SetPlanner { planner }).expect("queued");
    let report =
        report_where(&mut link, |report| report.shares.len() == 10 && report.shares != even.shares)
            .await;
    // Ten Wi-Fi slots ask for two sparse nodes: the two highest, holding only quiet channels.
    for share in &report.shares[8..] {
        assert!(!share.channels.is_empty(), "{:?} holds a channel", share.slot);
        assert!(
            share.channels.indices().all(is_quiet),
            "{:?} holds only quiet channels: {:?}",
            share.slot,
            share.channels
        );
    }
    let mut union = ChannelSet::empty();
    for share in &report.shares {
        for channel in share.channels.indices() {
            assert!(!union.contains(channel), "channel {channel} dealt twice");
            union.insert(channel);
        }
    }
    assert_eq!(union, ChannelPool::Us.channels(), "the whole pool is dealt");
    assert_eq!(next_planner(&mut link).await, planner);
}

/// The WardriveESP setting the next `Status` reports.
async fn next_wardrive_esp(link: &mut LinkHandle) -> bool {
    link.send_bulk(HostToBridge::GetStatus).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::Status { bluetooth, .. }) =
            link.recv().await.expect("running")
        {
            return bluetooth.wardrive_esp;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_wardrive_esp_when_set() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    assert!(!next_wardrive_esp(&mut link).await, "off by default");

    link.send_bulk(HostToBridge::SetWardriveEsp { on: true }).expect("queued");
    assert!(next_wardrive_esp(&mut link).await);
    link.send_bulk(HostToBridge::SetWardriveEsp { on: false }).expect("queued");
    assert!(!next_wardrive_esp(&mut link).await);
}

/// The card the next `Status` reports.
async fn next_sd(link: &mut LinkHandle) -> Option<SdStatus> {
    link.send_bulk(HostToBridge::GetStatus).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::Status { sd, .. }) =
            link.recv().await.expect("running")
        {
            return sd;
        }
    }
}

/// The next format answer.
async fn next_sd_formatted(link: &mut LinkHandle) -> SdFormatOutcome {
    loop {
        if let LinkEvent::Message(BridgeToHost::SdFormatted { outcome }) =
            link.recv().await.expect("running")
        {
            return outcome;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_formats_sd_card_when_asked() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    let waiting = SdLog { on: true, state: SdLogState::Waiting, ..SdLog::OFF };
    let blank = SdStatus { log: waiting, ..SdStatus::card(SdState::NoFat32, 30_436, None) };
    assert_eq!(next_sd(&mut link).await, Some(blank), "a card with no volume");

    link.send_bulk(HostToBridge::FormatSd).expect("queued");
    let card = next_sd(&mut link).await.expect("a card");
    assert_eq!(card.state, SdState::Formatting);
    // A second format while the first runs is refused at once.
    link.send_bulk(HostToBridge::FormatSd).expect("queued");
    assert_eq!(next_sd_formatted(&mut link).await, SdFormatOutcome::Busy);

    assert_eq!(next_sd_formatted(&mut link).await, SdFormatOutcome::Done);
    let card = next_sd(&mut link).await.expect("a card");
    let free_mb = format::plan(62_333_952, 0).expect("a layout").free_mb();
    let writing = SdLog { on: true, state: SdLogState::Writing, file: Some(1), ..SdLog::OFF };
    let ready = SdStatus::card(SdState::Ready, 30_436, Some(free_mb));
    assert_eq!(card, SdStatus { log: writing, ..ready });
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_sd_log_setting_when_set() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    let log = |sd: Option<SdStatus>| sd.expect("a card").log;
    assert_eq!(log(next_sd(&mut link).await).state, SdLogState::Waiting, "on at the start");

    link.send_bulk(HostToBridge::SetSdLog { on: false }).expect("queued");
    assert_eq!(log(next_sd(&mut link).await), SdLog::OFF);

    link.send_bulk(HostToBridge::SetSdLog { on: true }).expect("queued");
    let on = log(next_sd(&mut link).await);
    assert_eq!((on.on, on.state), (true, SdLogState::Waiting), "the card holds no volume");
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_sd_speed_setting_when_set() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    let speed = |sd: Option<SdStatus>| sd.expect("a card").speed;
    assert_eq!(speed(next_sd(&mut link).await), SdSpeed::Mhz8, "8 MHz at the start");

    link.send_bulk(HostToBridge::SetSdSpeed { speed: SdSpeed::Mhz20 }).expect("queued");
    assert_eq!(speed(next_sd(&mut link).await), SdSpeed::Mhz20);

    link.send_bulk(HostToBridge::SetSdSpeed { speed: SdSpeed::Mhz8 }).expect("queued");
    assert_eq!(speed(next_sd(&mut link).await), SdSpeed::Mhz8);
}

/// The next answer to a read of file 1: its first frame's offset and length, or why it sent none.
async fn next_read_answer(link: &mut LinkHandle) -> Result<(u32, usize), SdFileOutcome> {
    loop {
        match link.recv().await.expect("running") {
            LinkEvent::Message(BridgeToHost::SdData { file: 1, offset, bytes }) => {
                return Ok((offset, bytes.len()));
            }
            LinkEvent::Message(BridgeToHost::SdRead { file: 1, outcome, .. }) => {
                return Err(outcome);
            }
            _ => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_fails_read_when_length_is_zero_or_past_one_transfer() {
    let mut link = SimTransport::new(SimConfig::default()).start().expect("starts");
    link.send_bulk(HostToBridge::FormatSd).expect("queued");
    assert_eq!(next_sd_formatted(&mut link).await, SdFormatOutcome::Done);
    let read = |offset, len| HostToBridge::ReadSdFile { file: 1, offset, len };

    // No bytes, and a transfer's worth from inside a block, are refused as the P4's reader
    // refuses them.
    for (offset, len) in [(0, 0), (100, SD_READ_MAX)] {
        link.send_bulk(read(offset, len)).expect("queued");
        assert_eq!(next_read_answer(&mut link).await, Err(SdFileOutcome::Failed), "{offset} {len}");
    }
    link.send_bulk(read(100, SD_READ_MAX - 100)).expect("queued");
    assert_eq!(next_read_answer(&mut link).await.map(|(offset, _)| offset), Ok(100));
}

/// The mode and Bluetooth slot the next `Status` reports.
async fn next_scan(link: &mut LinkHandle) -> (ScanMode, Option<Slot>) {
    link.send_bulk(HostToBridge::GetStatus).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::Status { scan, ble, .. }) =
            link.recv().await.expect("running")
        {
            return (scan, ble);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_boots_stopped_with_nodes_idle_when_simulation_starts() {
    let config = SimConfig { node_count: 3, ble_chance: 1.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    let mut beats = 0;
    while beats < 9 {
        let rec = next_frame(&mut link).await;
        match rec.msg() {
            Ok(UpMsg::Heartbeat(beat)) => {
                assert_eq!(beat.epoch, 0, "nothing assigned before a start");
                beats += 1;
            }
            Ok(UpMsg::Sightings(_)) => panic!("an idle fleet reports nothing"),
            _ => {}
        }
    }
    assert_eq!(next_scan(&mut link).await, (ScanMode::Stopped, None));
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_partitions_pool_across_nodes_when_wifi_scan_starts() {
    let config = SimConfig { node_count: 3, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    for index in 0..3 {
        next_heartbeat_from(&mut link, SimTransport::node_slot(index)).await;
    }
    start(&link, false);
    let report = report_where(&mut link, |report| report.shares.len() == 3).await;
    assert_eq!(report.mode, ScanMode::Wifi);
    let mut union = ChannelSet::empty();
    for (index, share) in (0..).zip(&report.shares) {
        assert_eq!(share.slot, SimTransport::node_slot(index), "slot order");
        assert!(!share.ble && !share.channels.is_empty());
        for channel in share.channels.indices() {
            assert!(!union.contains(channel), "channel {channel} dealt twice");
            union.insert(channel);
        }
    }
    let mut pool = ChannelSet::empty();
    for channel in everything().indices().filter(|&c| !report.unreachable.contains(c)) {
        pool.insert(channel);
    }
    assert_eq!(union, pool, "every reachable channel of the pool is dealt");

    // And each node takes its share.
    for share in &report.shares {
        while next_heartbeat_msg_from(&mut link, share.slot).await.epoch != share.epoch {}
    }
    assert_eq!(next_scan(&mut link).await, (ScanMode::Wifi, None));
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_gives_bluetooth_to_highest_slot_when_scan_starts_with_bluetooth() {
    let config = SimConfig { node_count: 3, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    for index in 0..3 {
        next_heartbeat_from(&mut link, SimTransport::node_slot(index)).await;
    }
    start(&link, true);
    let report = report_where(&mut link, |report| report.shares.len() == 3).await;
    assert_eq!(report.mode, ScanMode::WifiBluetooth);
    let scanners: Vec<Slot> = report.shares.iter().filter(|s| s.ble).map(|s| s.slot).collect();
    assert_eq!(scanners, [scanner(3)], "one scanner, in the highest slot");
    assert!(report.shares[2].channels.is_empty(), "the scanner sniffs nothing");
    assert_eq!(next_scan(&mut link).await, (ScanMode::WifiBluetooth, Some(scanner(3))));
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_keeps_lone_node_on_wifi_when_scan_starts_with_bluetooth() {
    let config = SimConfig { node_count: 1, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    next_heartbeat_from(&mut link, SimTransport::node_slot(0)).await;
    start(&link, true);
    let report = report_where(&mut link, |report| report.shares.len() == 1).await;
    assert!(!report.shares[0].ble, "a lone node keeps Wi-Fi");
    assert!(!report.shares[0].channels.is_empty());
    assert_eq!(next_scan(&mut link).await, (ScanMode::WifiBluetooth, None));
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_idles_every_node_at_epoch_zero_when_scan_stops() {
    let config = SimConfig { node_count: 3, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    start(&link, true);
    let report = report_where(&mut link, |report| report.shares.len() == 3).await;
    for share in &report.shares {
        while next_heartbeat_msg_from(&mut link, share.slot).await.epoch != share.epoch {}
    }

    stop(&link);
    let stopped = report_where(&mut link, |report| report.mode == ScanMode::Stopped).await;
    assert!(stopped.shares.is_empty(), "a stopped plan holds no share");
    for index in 0..3 {
        let node = SimTransport::node_slot(index);
        while next_heartbeat_msg_from(&mut link, node).await.epoch != 0 {}
    }
    assert_eq!(next_scan(&mut link).await, (ScanMode::Stopped, None));
}

#[tokio::test(start_paused = true)]
async fn sim_bridge_reports_plan_when_mode_changes_and_after_each_status() {
    let config = SimConfig { node_count: 2, ble_chance: 0.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    // When the host attaches.
    let first = report_where(&mut link, |_| true).await;
    assert_eq!(first.mode, ScanMode::Stopped);

    for (bluetooth, mode) in [(false, ScanMode::Wifi), (true, ScanMode::WifiBluetooth)] {
        start(&link, bluetooth);
        report_where(&mut link, |report| report.mode == mode).await;
    }
    stop(&link);
    report_where(&mut link, |report| report.mode == ScanMode::Stopped).await;

    // A `Status`, then the plan straight after it.
    link.send_bulk(HostToBridge::GetStatus).expect("queued");
    loop {
        if let LinkEvent::Message(BridgeToHost::Status { .. }) = link.recv().await.expect("running")
        {
            break;
        }
    }
    match link.recv().await.expect("running") {
        LinkEvent::Message(BridgeToHost::Fleet(report)) => {
            assert_eq!(report.mode, ScanMode::Stopped)
        }
        other => panic!("the plan follows the status, got {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn sim_transport_produces_deterministic_sightings_when_seeded() {
    async fn first_sightings(seed: u64) -> Vec<Vec<u8>> {
        let config = SimConfig { node_count: 1, seed, ..SimConfig::default() };
        let mut link = SimTransport::new(config).start().expect("starts");
        start(&link, false);
        let mut frames = Vec::new();
        while frames.len() < 10 {
            let rec = next_frame(&mut link).await;
            if matches!(rec.msg(), Ok(UpMsg::Sightings(_))) {
                frames.push(rec.body);
            }
        }
        frames
    }

    assert_eq!(first_sightings(1234).await, first_sightings(1234).await);
    assert_ne!(first_sightings(1234).await, first_sightings(9999).await);
}

#[tokio::test(start_paused = true)]
async fn sim_fleet_restricts_ble_reports_to_assigned_node_when_partitioned() {
    let config = SimConfig { node_count: 2, ble_chance: 1.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starts");
    // The scanner gets the flag and no channels, and the whole pool goes to the node still
    // sniffing.
    start(&link, true);

    // A room where an advertiser turns up in every slot of every scan, so a node
    // that was going to report one has had every chance to.
    let mut ble_by_node: HashMap<Slot, usize> = HashMap::new();
    let mut sweeps = 0;
    while sweeps < 3 {
        let rec = next_frame(&mut link).await;
        match rec.msg() {
            Ok(UpMsg::Heartbeat(_)) if rec.slot == SimTransport::node_slot(0) => sweeps += 1,
            Ok(UpMsg::Sightings(batch)) => {
                let ble = batch.iter().filter(|(s, _)| s.kind == RecordKind::Ble).count();
                if ble > 0 {
                    *ble_by_node.entry(rec.slot).or_default() += ble;
                }
            }
            _ => {}
        }
    }
    assert!(ble_by_node[&scanner(2)] > 5, "the node that was asked");
    assert_eq!(ble_by_node.get(&SimTransport::node_slot(0)), None, "and only that node");
}

#[test]
fn sim_minor_behind_steps_back_one_minor_when_minor_is_above_zero() {
    use wartui_bridge::sim::minor_behind;
    assert_eq!(minor_behind(Version::new(0, 3, 7)), Version::new(0, 2, 7));
    assert_eq!(minor_behind(Version::new(2, 1, 0)), Version::new(2, 0, 0));
}

#[test]
#[should_panic(expected = "has no minor before it")]
fn sim_minor_behind_panics_when_minor_is_zero() {
    let _ = wartui_bridge::sim::minor_behind(Version::new(1, 0, 4));
}
