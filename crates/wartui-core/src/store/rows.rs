//! How each [`Record`] becomes rows, and the text its columns hold.
//!
//! The text is part of the file's shape. The export, the analysis and the capture review match on
//! these tokens in files already written, so a changed token is a changed meaning and moves
//! [`SCHEMA_VERSION`].
//!
//! An insert takes the batch's transaction and never commits it, so a record that writes to more
//! than one table lands whole or not at all.

use std::borrow::Cow;

use rusqlite::{Transaction, params};
use wartui_proto::bus::{RecordKind, Security};
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{BluetoothStatus, PairWindow, PowerOutcome, QueueStats};
use wartui_proto::plan::{ChannelPool, PlanSettings, Planner};
use wartui_proto::reset::ResetCause;

#[cfg(doc)]
use super::SCHEMA_VERSION;
use crate::cell::OperatorName;
#[cfg(doc)]
use crate::record::Record;
use crate::record::{
    BatchGap, BridgeSeen, BridgeStatusSeen, Calibration, CaptureSettings, CellObservation,
    DeafPair, Heartbeat, HostStatus, Listen, NodePanic, NodeSeen, Observation, PowerCycled,
    RawFrame, ShareChange, SourceRadio, SourceSeen,
};

/// The pool's name as stored, which is not its name on screen: `ChannelPool`'s `Display` says "US",
/// and a settings row says `pool=us`. `none` before the bridge has reported one.
const fn pool_name(pool: Option<ChannelPool>) -> &'static str {
    match pool {
        Some(ChannelPool::Us) => "us",
        Some(ChannelPool::Eu) => "eu",
        Some(ChannelPool::All) => "all",
        None => "none",
    }
}

/// The planner's name as a settings row stores it, `none` before the bridge has reported one.
const fn planner_name(planner: Option<PlanSettings>) -> &'static str {
    match planner {
        Some(PlanSettings { planner: Planner::Even, .. }) => "even",
        Some(PlanSettings { planner: Planner::Weighted, .. }) => "weighted",
        None => "none",
    }
}

/// The sparse node count as a settings row stores it, `auto` or `1` to `4`, and `none` before the
/// bridge has reported one.
const fn sparse_nodes_name(planner: Option<PlanSettings>) -> &'static str {
    match planner {
        Some(settings) => match settings.sparse_nodes.byte() {
            0 => "auto",
            1 => "1",
            2 => "2",
            3 => "3",
            // `SparseNodes` holds nothing over its `MAX`, 4.
            _ => "4",
        },
        None => "none",
    }
}

/// The scan mode's name as a settings row stores it, `none` before the bridge has reported one.
const fn mode_name(mode: Option<ScanMode>) -> &'static str {
    match mode {
        Some(ScanMode::Stopped) => "stopped",
        Some(ScanMode::Wifi) => "wifi",
        Some(ScanMode::WifiBluetooth) => "wifi+bluetooth",
        None => "none",
    }
}

/// Versioned key/value text, with no arbitrary strings needing escaping. Sequence lives in the
/// key so equal or reversed timestamps cannot overwrite a settings change.
pub(super) fn settings_text(at_ms: i64, settings: CaptureSettings) -> String {
    let mac = |value: Option<wartui_proto::mac::Mac>| {
        value.map_or_else(|| "none".to_owned(), |mac| wartui_proto::mac::full(&mac).to_string())
    };
    format!(
        "version=2;at_ms={at_ms};pool={};mode={};record_raw={};gps={};gps_max_age_ms={};\
         ble_slot={};ble_node={};planner={};sparse_nodes={}",
        pool_name(settings.pool),
        mode_name(settings.mode),
        settings.record_raw,
        settings.gps,
        settings.gps_max_age.as_millis(),
        // The bus name, as the store keeps every slot.
        settings.ble_slot.map_or_else(|| "none".to_owned(), |slot| slot.to_string()),
        mac(settings.ble_node),
        planner_name(settings.planner),
        sparse_nodes_name(settings.planner),
    )
}

/// The `bridge_bluetooth.pair_window` token for `window`, and its seconds left when open.
const fn window_columns(window: PairWindow) -> (&'static str, Option<u16>) {
    match window {
        PairWindow::Closed => ("closed", None),
        PairWindow::Open { secs } => ("open", Some(secs)),
        PairWindow::UntilBonded => ("until-bonded", None),
    }
}

/// The `security` column's text for `security`: what its `Display` writes. Only
/// [`Security::Unknown`] allocates.
fn security_text(security: Security) -> Cow<'static, str> {
    security.token().map_or_else(|| Cow::Owned(security.to_string()), Cow::Borrowed)
}

/// The `kind` column's token for `kind`.
pub(crate) const fn kind_name(kind: RecordKind) -> &'static str {
    match kind {
        RecordKind::Wifi => "wifi",
        RecordKind::Ble => "ble",
    }
}

/// The kind a `kind` column token names, or `None` for a token [`kind_name`] never writes.
pub(crate) fn parse_kind(name: &str) -> Option<RecordKind> {
    match name {
        "wifi" => Some(RecordKind::Wifi),
        "ble" => Some(RecordKind::Ble),
        _ => None,
    }
}

/// The word the store keeps for a power-cycle's outcome.
const fn power_outcome_name(outcome: PowerOutcome) -> &'static str {
    match outcome {
        PowerOutcome::Done => "done",
        PowerOutcome::Failed => "failed",
        PowerOutcome::NotDriven => "not_driven",
        PowerOutcome::NoCarrier => "no_carrier",
    }
}

/// A count as SQLite's signed integer, saturating: no count here comes near the limit.
fn column(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// Insert or refresh the row of the board in a slot.
pub(super) fn insert_node(tx: &Transaction<'_>, node: &NodeSeen) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO node (slot, mac, first_seen, last_seen, capabilities)
           VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(slot, mac) DO UPDATE SET
           last_seen = excluded.last_seen,
           capabilities = excluded.capabilities",
    )?
    .execute(params![
        node.slot.to_string(),
        &node.mac[..],
        node.first_seen_ms,
        node.last_seen_ms,
        node.capabilities
    ])?;
    Ok(())
}

/// One applied settings change, a `kv` row.
pub(super) fn insert_capture_settings(
    tx: &Transaction<'_>,
    sequence: u64,
    at_ms: i64,
    settings: CaptureSettings,
) -> rusqlite::Result<()> {
    tx.prepare_cached("INSERT INTO kv (k, v) VALUES (?1, ?2)")?.execute(params![
        format!("capture.settings.{sequence:020}"),
        settings_text(at_ms, settings),
    ])?;
    Ok(())
}

/// One `heartbeat` row.
pub(super) fn insert_heartbeat(tx: &Transaction<'_>, hb: &Heartbeat) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO heartbeat
           (node_mac, rx_at, counter, epoch, slot, wifi_refused, ble_refused,
            reset_cause, vdd_mv, die_temp_c, heap_free, heap_used, heap_high_water,
            bus_bad_magic, bus_bad_crc, bus_bad_len, bus_gaps, bus_early,
            bus_arm_failed, bus_inbox_full, bus_out_of_order, bus_repeats,
            bus_replaced, bus_resent, bus_undelivered, bus_handler_max_us,
            bus_settle_max_us, live)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                 ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)",
    )?
    .execute(params![
        &hb.node_mac[..],
        hb.rx_at_ms,
        hb.counter,
        hb.epoch,
        hb.slot.to_string(),
        hb.wifi_refused,
        hb.ble_refused,
        hb.reset_cause.as_str(),
        hb.vdd_mv,
        hb.die_temp_c,
        hb.heap_free,
        hb.heap_used,
        hb.heap_high_water,
        hb.bus.bad_magic,
        hb.bus.bad_crc,
        hb.bus.bad_len,
        hb.bus.gaps,
        hb.bus.early,
        hb.bus.arm_failed,
        hb.bus.inbox_full,
        hb.bus.out_of_order,
        hb.bus.repeats,
        hb.bus.replaced,
        hb.bus.resent,
        hb.bus.undelivered,
        hb.bus.handler_max_us,
        hb.bus.settle_max_us,
        hb.live
    ])?;
    Ok(())
}

/// One `observation` row, `id` the next of the sequence `cell_observation` shares.
pub(super) fn insert_observation(
    tx: &Transaction<'_>,
    id: i64,
    obs: &Observation,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO observation
           (rx_at, source, slot, bssid, ssid, security, channel, freq_mhz, rssi,
            kind, rcoi, mfgr_id, lat, lon, alt, accuracy, pos_source, pos_at,
            raw_body, id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,
                 ?19,?20)",
    )?
    .execute(params![
        obs.rx_at_ms,
        obs.origin.source().0,
        obs.origin.slot().map(|slot| slot.to_string()),
        &obs.bssid[..],
        obs.ssid,
        security_text(obs.security),
        obs.channel,
        obs.freq_mhz,
        obs.rssi,
        kind_name(obs.kind),
        obs.rcoi,
        obs.mfgr_id,
        obs.fix.lat,
        obs.fix.lon,
        obs.fix.alt,
        obs.fix.accuracy,
        obs.fix.source.as_str(),
        obs.fix.at_ms,
        obs.raw_body,
        id,
    ])?;
    Ok(())
}

/// One `cell_observation` row, `id` the next of the sequence `observation` shares.
pub(super) fn insert_cell(
    tx: &Transaction<'_>,
    id: i64,
    seen: &CellObservation,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO cell_observation
           (id, rx_at, source, tech, mcc, mnc, area, cell_id, arfcn, operator, dbm,
            lat, lon, alt, accuracy, pos_source, pos_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
    )?
    .execute(params![
        id,
        seen.rx_at_ms,
        seen.source.0,
        seen.cell.tech().as_str(),
        seen.cell.mcc(),
        seen.cell.mnc(),
        seen.cell.area(),
        seen.cell.cell(),
        seen.arfcn,
        seen.operator.as_ref().map(OperatorName::as_str),
        seen.dbm,
        seen.fix.lat,
        seen.fix.lon,
        seen.fix.alt,
        seen.fix.accuracy,
        seen.fix.source.as_str(),
        seen.fix.at_ms,
    ])?;
    Ok(())
}

/// The `source` row, unless its id has one.
pub(super) fn insert_source(tx: &Transaction<'_>, source: &SourceSeen) -> rusqlite::Result<()> {
    // The fleet's is sent at each connect; the row keeps the first per id.
    tx.prepare_cached(
        "INSERT OR IGNORE INTO source (id, kind, radio, name, capabilities, first_seen)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        source.id.0,
        source.kind.as_str(),
        source.radio.map(SourceRadio::as_str),
        source.name,
        source.capabilities,
        source.at_ms,
    ])?;
    Ok(())
}

/// The bridge, into the `capture` row.
pub(super) fn insert_bridge(tx: &Transaction<'_>, bridge: &BridgeSeen) -> rusqlite::Result<()> {
    // Which dongle produced this capture. Written when the bridge announces itself,
    // always after the capture row exists, and again if it re-announces.
    tx.prepare_cached(
        "UPDATE capture SET bridge_mac = ?1, bridge_fw = ?2, node_board = ?3
         WHERE id = 1",
    )?
    .execute(params![
        &bridge.mac[..],
        bridge.fw_version.as_str(),
        bridge.node_board.name()
    ])?;
    Ok(())
}

/// One `assignment` row.
pub(super) fn insert_share(tx: &Transaction<'_>, share: &ShareChange) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO assignment (rx_at, slot, epoch, channels, ble)
         VALUES (?1,?2,?3,?4,?5)",
    )?
    .execute(params![
        share.rx_at_ms,
        share.slot.to_string(),
        share.epoch,
        i64::try_from(share.channels.bits()).unwrap_or(0),
        share.ble,
    ])?;
    Ok(())
}

/// One `bridge_status` row, and the `bridge_queue` and `bridge_bluetooth` rows that name it.
pub(super) fn insert_bridge_status(
    tx: &Transaction<'_>,
    status: &BridgeStatusSeen,
) -> rusqlite::Result<()> {
    let radio_link = status.radio_link;
    let radio = status.health.radio;
    tx.prepare_cached(
        "INSERT INTO bridge_status
           (rx_at, rx_count, dropped_tx, uptime_ms, host_frames,
            rx_oversize, radio_link_packets, radio_link_crc_fail,
            radio_link_bad_magic, radio_link_seq_gap, radio_link_uart_errors,
            radio_link_radio_crc_fail, radio_link_radio_bad_magic,
            radio_link_radio_seq_gap, radio_link_radio_uart_errors, host_uart_errors,
            fan_duty, fan_rpm, supply_lost, supply_lost_at_ms, supply_back_at_ms,
            supply_out, slots_present, p4_die_temp_c, c6_die_temp_c,
            c6_vdd_mv, c6_heap_used, c6_heap_free, c6_heap_high_water)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,
                 ?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)",
    )?
    .execute(params![
        status.rx_at_ms,
        status.rx_count,
        status.dropped_tx,
        status.uptime_ms,
        column(status.host_frames),
        status.rx_oversize,
        radio_link.packets,
        radio_link.crc_fail,
        radio_link.bad_magic,
        radio_link.seq_gap,
        radio_link.uart_errors,
        radio_link.radio_crc_fail,
        radio_link.radio_bad_magic,
        radio_link.radio_seq_gap,
        radio_link.radio_uart_errors,
        status.host_uart_errors,
        status.fan.map(|fan| fan.duty.get()),
        status.fan.and_then(|fan| fan.rpm),
        status.supply.map(|supply| supply.lost),
        status.supply.and_then(|supply| supply.lost_at_ms),
        status.supply.and_then(|supply| supply.back_at_ms),
        status.supply.map(|supply| supply.out),
        status.slots_present,
        status.health.p4_die_temp.c(),
        radio.and_then(|radio| radio.die_temp.c()),
        radio.and_then(|radio| radio.vdd.mv()),
        radio.map(|radio| radio.heap_used),
        radio.map(|radio| radio.heap_free),
        radio.map(|radio| radio.heap_high_water),
    ])?;
    let status_id = tx.last_insert_rowid();
    insert_bridge_queues(tx, status_id, &status.queues)?;
    insert_bridge_bluetooth(tx, status_id, &status.bluetooth)
}

/// One `bridge_queue` row per queue of the `bridge_status` row `status_id`.
fn insert_bridge_queues(
    tx: &Transaction<'_>,
    status_id: i64,
    queues: &QueueStats,
) -> rusqlite::Result<()> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO bridge_queue (status_id, queue, capacity, high_water, dropped)
         VALUES (?1,?2,?3,?4,?5)",
    )?;
    for q in queues {
        insert.execute(params![status_id, q.queue.name(), q.capacity, q.high_water, q.dropped])?;
    }
    Ok(())
}

/// The `bridge_bluetooth` row of the `bridge_status` row `status_id`.
fn insert_bridge_bluetooth(
    tx: &Transaction<'_>,
    status_id: i64,
    bluetooth: &BluetoothStatus,
) -> rusqlite::Result<()> {
    let central = bluetooth.central;
    let c = &bluetooth.counters;
    let (window, window_secs) = window_columns(bluetooth.window);
    tx.prepare_cached(
        "INSERT INTO bridge_bluetooth
           (status_id, owner, bonds, pair_window, pair_window_secs,
            central_encrypted, central_bonded, central_mtu, central_phy,
            central_interval_us, pairings, failed_pairings, unbonded_kicks,
            last_disconnect, resynced_bytes, dropped_writes, phy, interval_us)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
    )?
    .execute(params![
        status_id,
        bluetooth.owner.name(),
        bluetooth.bonds,
        window,
        window_secs,
        central.map(|central| central.encrypted),
        central.map(|central| central.bonded),
        central.map(|central| central.mtu),
        central.map(|central| central.phy),
        central.map(|central| central.interval_us),
        c.pairings,
        c.failed_pairings,
        c.unbonded_kicks,
        c.last_disconnect,
        c.resynced_bytes,
        c.dropped_writes,
        c.phy,
        c.interval_us,
    ])?;
    Ok(())
}

/// One `host_status` row.
pub(super) fn insert_host_status(tx: &Transaction<'_>, host: &HostStatus) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO host_status
           (at, frames, duplicate_batches, garbled, undecodable, incompatible,
            lag_peak_us, store_written, store_dropped, store_queue_peak,
            store_commit_peak_us, throttled, soc_temp_mc, battery_mv, battery_ma,
            battery_pct)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
    )?
    .execute(params![
        host.at_ms,
        column(host.frames),
        column(host.duplicate_batches),
        column(host.garbled),
        column(host.undecodable),
        column(host.incompatible),
        column(host.lag_peak_us),
        column(host.store_written),
        column(host.store_dropped),
        column(host.store_queue_peak),
        column(host.store_commit_peak_us),
        host.throttled,
        host.soc_temp_mc,
        host.battery_mv,
        host.battery_ma,
        host.battery_pct,
    ])?;
    Ok(())
}

/// One `batch_gap` row.
pub(super) fn insert_batch_gap(tx: &Transaction<'_>, gap: &BatchGap) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO batch_gap (slot, rx_at, after_seq, seq, lost)
         VALUES (?1,?2,?3,?4,?5)",
    )?
    .execute(params![gap.slot.to_string(), gap.rx_at_ms, gap.after_seq, gap.seq, gap.lost])?;
    Ok(())
}

/// One `node_panic` row.
pub(super) fn insert_node_panic(tx: &Transaction<'_>, panic: &NodePanic) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO node_panic (node_mac, rx_at, slot, reset_cause, message)
         VALUES (?1,?2,?3,?4,?5)",
    )?
    .execute(params![
        &panic.node_mac[..],
        panic.rx_at_ms,
        panic.slot.to_string(),
        panic.reset_cause.map(ResetCause::as_str),
        panic.message,
    ])?;
    Ok(())
}

/// One `listen` row per channel.
pub(super) fn insert_listen(tx: &Transaction<'_>, listen: &Listen) -> rusqlite::Result<()> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO listen
           (node_mac, rx_at, slot, channel, dwells, frames, beacons, weakest_rssi,
            noise_floor_min, noise_floor_max)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
    )?;
    let slot = listen.slot.to_string();
    for channel in &listen.channels {
        insert.execute(params![
            &listen.node_mac[..],
            listen.rx_at_ms,
            slot,
            channel.channel,
            channel.dwells,
            channel.frames,
            channel.beacons,
            channel.weakest_rssi,
            channel.noise_floor_min,
            channel.noise_floor_max,
        ])?;
    }
    Ok(())
}

/// One `deaf_pair` row.
pub(super) fn insert_deaf_pair(tx: &Transaction<'_>, pair: &DeafPair) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO deaf_pair
           (rx_at, slot, node_mac, channel, dwells, frames, weakest_rssi, tier,
            action)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
    )?
    .execute(params![
        pair.rx_at_ms,
        pair.slot.to_string(),
        &pair.node_mac[..],
        pair.channel,
        pair.dwells,
        column(pair.frames),
        pair.weakest_rssi,
        pair.tier.as_str(),
        pair.action.name(),
    ])?;
    Ok(())
}

/// One `power_cycle` row.
pub(super) fn insert_power_cycle(
    tx: &Transaction<'_>,
    cycle: &PowerCycled,
) -> rusqlite::Result<()> {
    tx.prepare_cached("INSERT INTO power_cycle (rx_at, slot, outcome) VALUES (?1,?2,?3)")?
        .execute(params![
            cycle.rx_at_ms,
            cycle.slot.to_string(),
            power_outcome_name(cycle.outcome),
        ])?;
    Ok(())
}

/// One `calibration` row.
pub(super) fn insert_calibration(
    tx: &Transaction<'_>,
    calibration: &Calibration,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO calibration (rx_at, slot, node_mac, outcome, took_ms)
         VALUES (?1,?2,?3,?4,?5)",
    )?
    .execute(params![
        calibration.rx_at_ms,
        calibration.slot.to_string(),
        &calibration.node_mac[..],
        calibration.outcome.name(),
        calibration.took_ms,
    ])?;
    Ok(())
}

/// One `raw_frame` row.
pub(super) fn insert_raw_frame(tx: &Transaction<'_>, raw: &RawFrame) -> rusqlite::Result<()> {
    tx.prepare_cached("INSERT INTO raw_frame (rx_at, slot, kind, bytes) VALUES (?1,?2,?3,?4)")?
        .execute(params![raw.rx_at_ms, raw.slot.to_string(), raw.kind, raw.bytes])?;
    Ok(())
}
