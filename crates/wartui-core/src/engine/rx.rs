use wartui_proto::bus::{
    ACK_TIMEOUT_MS, Capabilities, DecodeError, Heartbeat as HeartbeatMsg, ListenMsg, NODE_VERSION,
    PanicMsg, Recalibrated, RecordKind, SightingBatch, SightingMsg, Slot, UpType,
};
use wartui_proto::hci::BleTrailer;
use wartui_proto::mac::{self, Mac};
use wartui_proto::plan::channel_info;

#[cfg(doc)]
use super::Counters;
use super::deaf;
use super::{ActionBatch, FleetEngine, NodeState, Now};
use crate::record::{
    BatchGap, Heartbeat, Listen, NodePanic, NodeSeen, Observation, Origin, RawFrame, Record,
};

/// Log a node's boot at `warn!` when its [`ResetCause`](wartui_proto::reset::ResetCause) is a
/// fault, so a brownout, watchdog, lockup or panic mid-drive reaches the operator, and at
/// `info!` when it was a power-on or a reset over USB.
macro_rules! by_reset {
    ($cause:expr, $($arg:tt)*) => {
        if $cause.is_fault() { tracing::warn!($($arg)*) } else { tracing::info!($($arg)*) }
    };
}

/// How long after a batch a byte-identical same-`seq` repeat still counts as a copy of it.
///
/// A copy is the node bus resending a batch whose ack the node did not see. It is dropped and
/// counted in [`Counters::duplicate_batches`]. Copies of one batch arrive at most one arm wait
/// plus one ack timeout apart, each [`ACK_TIMEOUT_MS`] on the node, so the window is twice that,
/// compared with a strict `<`. Each copy refreshes the stamp, so the window runs from the last.
///
/// A node that gives up on a batch discards it and starts its next under the same `seq`, with
/// new bytes, so that batch is recorded. A bridge reboot resets `rx_us`, so the wrapped difference
/// is huge and the batch is recorded: the safe direction.
pub(super) const DUPLICATE_BATCH_WINDOW_US: u64 = 2 * ACK_TIMEOUT_MS * 1_000;

/// A slot's latest sighting batch, kept to recognize a resend of it
/// ([`FleetEngine::is_duplicate_batch`]).
#[derive(Debug, Default)]
pub(super) struct LastBatch {
    /// The record's body.
    bytes: Vec<u8>,
    /// The bridge's stamp of its latest copy.
    rx_us: u32,
}

/// The smallest `seq` gap not counted as loss: one this large is read as a wrap or reordering
/// ([`FleetEngine::note_batch_seq`]).
const UNCOUNTED_GAP: u16 = 1024;

/// A since-boot count's contribution: nothing for a baseline, the whole value after a restart or a
/// fall, the difference otherwise.
///
/// Only a restart makes a count fall, so a fall counts as one even when `restarted` misses it. A
/// real u16 wrap reads the same, undercounting at most one heartbeat's worth every 65536 rather
/// than adding ~65000.
pub(crate) fn advance_since_boot(value: u64, prev: Option<u64>, restarted: bool) -> u64 {
    match prev {
        None => 0,
        Some(prev) if restarted || value < prev => value,
        Some(prev) => value - prev,
    }
}

/// The `node` row of the board `src`, seated in `node`'s slot, as its heartbeat at `now` gives it.
fn node_row(node: &NodeState, src: Mac, capabilities: Capabilities, now: Now) -> Record {
    Record::Node(NodeSeen {
        slot: node.slot,
        mac: src,
        first_seen_ms: node.first_seen_ms,
        last_seen_ms: now.unix_ms,
        capabilities: capabilities.to_string(),
    })
}

/// One record a node sent, as the bridge forwarded it.
#[derive(Debug, Clone, Copy)]
pub(super) struct FromNode<'a> {
    pub(super) slot: Slot,
    /// The bridge's microsecond stamp on arrival.
    pub(super) rx_us: u32,
    pub(super) kind: u8,
    pub(super) body: &'a [u8],
}

impl FleetEngine {
    pub(super) fn on_from_node(&mut self, rx: &FromNode<'_>, now: Now, batch: &mut ActionBatch) {
        let FromNode { slot, kind, body, .. } = *rx;
        self.counters.frames += 1;

        if self.config.record_raw {
            batch.records.push(Record::Raw(RawFrame {
                rx_at_ms: now.unix_ms,
                slot,
                kind,
                bytes: body.to_vec(),
            }));
        }

        match UpType::from_u8(kind) {
            Some(UpType::Heartbeat) => match HeartbeatMsg::decode(body) {
                // The right length is no guarantee of the right layout: a minor version may move
                // fields without resizing the body.
                Ok(heartbeat) if !heartbeat.capabilities.version.compat_with_host().drivable() => {
                    self.on_outdated_heartbeat(
                        rx,
                        heartbeat.mac,
                        heartbeat.capabilities,
                        now,
                        batch,
                    );
                }
                Ok(heartbeat) => self.on_heartbeat(rx, heartbeat, now, batch),
                // A heartbeat of another length still opens with the prefix and the MAC. From a
                // node on another major or minor that names a node one side must update; from one
                // on this minor it is a bug, counted like any other mismatch.
                Err(error @ DecodeError::BadLength { .. }) => match HeartbeatMsg::identity(body) {
                    Ok((caps, mac)) if !caps.version.compat_with_host().drivable() => {
                        self.on_outdated_heartbeat(rx, mac, caps, now, batch);
                    }
                    _ => self.count_decode_error(&error),
                },
                Err(error) => self.count_decode_error(&error),
            },
            // A node's update status is the update session's to read, not the engine's.
            Some(UpType::UpdateStatus) => {}
            // Read from a node this build drives only: these layouts are not in the bus's frozen
            // core. The record names no version: its slot's last heartbeat did. A node on another
            // major or minor may still hold an assignment from a build that could drive it, and
            // its batches are not this build's layout even when they parse.
            Some(UpType::Sightings | UpType::Panic | UpType::Listen | UpType::Recalibrated)
                if !self.drivable(slot) =>
            {
                self.counters.incompatible += 1;
            }
            Some(UpType::Sightings) => match SightingBatch::decode(body) {
                Ok(sightings) => self.on_sightings(rx, sightings, now, batch),
                Err(error) => self.count_decode_error(&error),
            },
            Some(UpType::Panic) => match PanicMsg::decode(body) {
                Ok(panic) => self.on_panic(rx, panic, now, batch),
                Err(error) => self.count_decode_error(&error),
            },
            Some(UpType::Listen) => match ListenMsg::decode(body) {
                Ok(listen) => self.on_listen(rx, &listen, now, batch),
                Err(error) => self.count_decode_error(&error),
            },
            Some(UpType::Recalibrated) => match Recalibrated::decode(body) {
                Ok(answer) => self.on_recalibrated(slot, answer, now, batch),
                Err(error) => self.count_decode_error(&error),
            },
            None => self.counters.undecodable += 1,
        }
    }

    /// Count a body that did not decode. A wrong length is a layout this build does not read.
    fn count_decode_error(&mut self, error: &DecodeError) {
        match error {
            DecodeError::BadLength { .. } => self.counters.incompatible += 1,
            _ => self.counters.undecodable += 1,
        }
    }

    /// Refresh the row of the node in `slot`, filing one on the slot's first record.
    fn see_slot(&mut self, slot: Slot, now: Now) -> &mut NodeState {
        let node = self.nodes.entry(slot).or_insert_with(|| NodeState::new(slot, now));
        node.last_seen = now.mono;
        node.last_seen_ms = now.unix_ms;
        node
    }

    /// [`Self::see_slot`] for a heartbeat from `slot` naming the board `src`.
    ///
    /// The first heartbeat names the board, and the row keeps all it gathered before. A heartbeat
    /// naming another board than the row's is another board after a carrier power cycle, since
    /// nodes do not move while powered: the slot starts afresh, so that heartbeat reads as the
    /// board's first.
    fn seat(&mut self, slot: Slot, src: Mac, now: Now) -> &mut NodeState {
        let label = self.slot_label(slot);
        let node = self.see_slot(slot, now);
        match node.mac {
            None => node.mac = Some(src),
            Some(held) if held == src => {}
            Some(held) => {
                tracing::info!(
                    slot = %label,
                    from = %mac::full(&held),
                    to = %mac::full(&src),
                    "another board in the slot"
                );
                *node = NodeState { mac: Some(src), ..NodeState::new(slot, now) };
            }
        }
        node
    }

    /// A heartbeat: proof of life, the board in the slot, and the epoch it holds.
    fn on_heartbeat(
        &mut self,
        rx: &FromNode<'_>,
        heartbeat: HeartbeatMsg,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let FromNode { slot, .. } = *rx;
        let label = self.slot_label(slot);
        let src = heartbeat.mac;
        self.counters.heartbeats += 1;
        // Read before borrowing the node: liveness decides whether its epoch is believed.
        let live = self.reading_live();
        // The share the P4's plan gives the slot, read before the borrow too.
        let current = self.share_at(slot).map(|share| share.epoch);
        self.seat(slot, src, now);
        let Some(node) = self.nodes.get_mut(&slot) else { return };
        // A falling counter means the node restarted and forgot its assignment.
        let counter_rebooted = node.counter.is_some_and(|previous| heartbeat.counter < previous);
        // So does a live heartbeat reporting no epoch from a node that held the share the P4's
        // plan still gives its slot: the epoch reset at boot too. A node the P4 stopped or
        // withdrew reports 0 as well, and the plan says so first: its report is a priority frame,
        // ahead of the heartbeats that follow it. A plan that has dealt the slot a new share since
        // is not that node's yet, so its 0 is the stop before the new share lands. A share's epoch
        // is never 0, so holding it is holding a real one. A node that turned its radio off
        // dropped its share itself, ahead of the plan that takes it away, so its 0 is no restart.
        let radio_off = heartbeat.capabilities.radio_off;
        let epoch_rebooted = live
            && heartbeat.epoch == 0
            && !radio_off
            && current.is_some()
            && node.held_epoch == current;
        let rebooted = counter_rebooted || epoch_rebooted;
        // The bridge has a joining node calibrate soon, as it does a restarted one.
        if node.last_heartbeat.is_none() || rebooted {
            self.calibrations.note_boot(now.mono);
        }
        // `seat` leaves `last_heartbeat` alone, so this is still the previous beat: `None` for the
        // slot's first heartbeat, or another board's.
        match node.last_heartbeat {
            None => by_reset!(
                heartbeat.reset_cause,
                mac = %mac::full(&src),
                slot = %label,
                capabilities = %heartbeat.capabilities,
                reset = %heartbeat.reset_cause,
                vdd = %heartbeat.vdd,
                die_temp = %heartbeat.die_temp,
                "node joined"
            ),
            // Only after a logged departure: nodes that never left heartbeat again after a link
            // outage.
            Some(last) if node.departed => {
                node.departed = false;
                let silent_ms = now.mono.duration_since(last).as_millis() as u64;
                tracing::info!(mac = %mac::full(&src), slot = %label, silent_ms, "node returned");
            }
            Some(_) => {}
        }
        if rebooted {
            by_reset!(
                heartbeat.reset_cause,
                mac = %mac::full(&src),
                slot = %label,
                counter_before = node.counter,
                counter_after = heartbeat.counter,
                reset = %heartbeat.reset_cause,
                vdd = %heartbeat.vdd,
                die_temp = %heartbeat.die_temp,
                "node restarted"
            );
            node.reboots += 1;
            // Only restarts seen here: a join's boot may predate the run.
            if heartbeat.reset_cause.is_fault() {
                node.fault_restart = Some(heartbeat.reset_cause);
                node.fault_restarts += 1;
            }
            // `seq` restarted too, so the gap since the last batch is history, not loss. An
            // identical batch after a reboot is new, not a retransmission.
            node.last_seq = None;
            node.last_seq_live = false;
            // The epoch reset too, so what it holds is unknown.
            node.held_epoch = None;
            // The new life is judged afresh.
            deaf::end_life(node, now, &mut batch.records);
        }
        // Once, as the flag comes on: every heartbeat of the boot carries it.
        if radio_off && !node.capabilities.is_some_and(|caps| caps.radio_off) {
            tracing::warn!(
                mac = %mac::full(&src),
                slot = %label,
                "node radio is off: it scans nothing until it restarts"
            );
        }
        node.capabilities = Some(heartbeat.capabilities);
        node.reset_cause = Some(heartbeat.reset_cause);
        // A replayed heartbeat's epoch is history and must not overwrite a live one.
        if live {
            node.held_epoch = Some(heartbeat.epoch);
        }
        // Since-boot counts to session counts (`advance_since_boot`). The first heartbeat is a
        // baseline, like the bridge's `dropped_baseline`: earlier refusals are not this capture's.
        // A falling count also reads as a restart, since a node rebooting out of range can return
        // with a higher counter. That decides only drop counting, not `reboots`.
        let advance = |value: u16, prev: Option<u16>| {
            advance_since_boot(u64::from(value), prev.map(u64::from), rebooted)
        };
        self.counters.wifi_refused += advance(heartbeat.wifi_refused, node.last_wifi_refused);
        self.counters.ble_refused += advance(heartbeat.ble_refused, node.last_ble_refused);
        node.last_wifi_refused = Some(heartbeat.wifi_refused);
        node.last_ble_refused = Some(heartbeat.ble_refused);
        node.counter = Some(heartbeat.counter);
        node.last_heartbeat = Some(now.mono);
        // Back on the bus: this heartbeat came through its slot.
        node.off_bus = false;
        node.heartbeats += 1;
        node.vdd = heartbeat.vdd;
        if node.vdd_baseline.mv().is_none() {
            node.vdd_baseline = heartbeat.vdd;
        }
        node.die_temp = heartbeat.die_temp;
        batch.records.push(node_row(node, src, heartbeat.capabilities, now));
        batch.records.push(Record::Heartbeat(Heartbeat {
            node_mac: src,
            rx_at_ms: now.unix_ms,
            counter: heartbeat.counter,
            epoch: heartbeat.epoch,
            slot,
            wifi_refused: heartbeat.wifi_refused,
            ble_refused: heartbeat.ble_refused,
            reset_cause: heartbeat.reset_cause,
            vdd_mv: heartbeat.vdd.mv(),
            die_temp_c: heartbeat.die_temp.c(),
            heap_free: heartbeat.heap_free,
            heap_used: heartbeat.heap_used,
            heap_high_water: heartbeat.heap_high_water,
            bus: heartbeat.bus,
            live,
        }));
    }

    /// A node's last panic, which it sends once in the boot after it. Logged and stored, and
    /// nothing else: the heartbeat ahead of it has already said the node restarted.
    fn on_panic(&self, rx: &FromNode<'_>, panic: PanicMsg<'_>, now: Now, batch: &mut ActionBatch) {
        let label = self.slot_label(rx.slot);
        // The slot's latest heartbeat said why this boot started, if it named the same board.
        let reset_cause = self
            .nodes
            .get(&rx.slot)
            .filter(|node| node.mac == Some(panic.mac))
            .and_then(|node| node.reset_cause);
        tracing::warn!(
            mac = %mac::full(&panic.mac),
            slot = %label,
            reset = reset_cause.map(tracing::field::display),
            "node panicked last boot: {}",
            panic.text
        );
        batch.records.push(Record::NodePanic(NodePanic {
            node_mac: panic.mac,
            rx_at_ms: now.unix_ms,
            slot: rx.slot,
            reset_cause,
            message: panic.text.to_owned(),
        }));
    }

    /// What a node heard on each channel since its last such record: stored, and judged for a
    /// channel the node is deaf on (`deaf.rs`).
    fn on_listen(
        &mut self,
        rx: &FromNode<'_>,
        listen: &ListenMsg<'_>,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let channels: Vec<_> = listen.iter().collect();
        batch.records.push(Record::Listen(Listen {
            node_mac: listen.mac,
            rx_at_ms: now.unix_ms,
            slot: rx.slot,
            channels: channels.clone(),
        }));
        self.judge_hearing(rx.slot, listen.mac, &channels, now, batch);
    }

    /// Whether the node in `slot` runs firmware this build can drive, as far as its last heartbeat
    /// said. A slot not yet heard from by heartbeat is given the benefit of the doubt.
    fn drivable(&self, slot: Slot) -> bool {
        self.nodes
            .get(&slot)
            .and_then(|node| node.capabilities)
            .is_none_or(|caps| caps.version.compat_with_host().drivable())
    }

    /// A heartbeat from a node on another major or minor, of which only the prefix and MAC are
    /// read.
    ///
    /// The board is filed in its slot and shown with its version so the operator can find it, and
    /// its `node` row is the only stored trace of it. It is never assignable
    /// ([`FleetEngine::is_assignable`]): nothing past the prefix is this build's layout, so its
    /// counter, epoch and refusals mean nothing here. It sets no `last_heartbeat`. The P4 reads the
    /// same prefix and leaves the node out of its plan.
    fn on_outdated_heartbeat(
        &mut self,
        rx: &FromNode<'_>,
        src: Mac,
        capabilities: Capabilities,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let label = self.slot_label(rx.slot);
        // An update goes to it through its slot. A fresh row has no capabilities, so another
        // board's warning logs again.
        let node = self.seat(rx.slot, src, now);
        if node.capabilities.map(|caps| caps.version) != Some(capabilities.version) {
            let mac = mac::full(&src);
            let version = capabilities.version;
            if capabilities.version.compat_with_host().node_behind() {
                tracing::warn!(
                    %mac,
                    slot = %label,
                    %version,
                    host = %NODE_VERSION,
                    "node needs update"
                );
            } else {
                tracing::warn!(
                    %mac,
                    slot = %label,
                    %version,
                    host = %NODE_VERSION,
                    "host needs update to drive this node"
                );
            }
        }
        // It may be calibrating after a boot too, and its later restarts are not read.
        let joined = node.heartbeats == 0;
        node.capabilities = Some(capabilities);
        node.heartbeats += 1;
        batch.records.push(node_row(node, src, capabilities, now));
        if joined {
            self.calibrations.note_boot(now.mono);
        }
    }

    /// A batch of sightings, recorded unless it retransmits the batch before it.
    fn on_sightings(
        &mut self,
        rx: &FromNode<'_>,
        sightings: SightingBatch<'_>,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let FromNode { slot, rx_us, body: payload, .. } = *rx;
        // Once per batch, not once per sighting.
        self.see_slot(slot, now);
        if self.is_duplicate_batch(slot, sightings.seq, payload, rx_us) {
            // A copy of the batch before. `see_slot` already took it as proof of life. Recording
            // it again would double the observations.
            self.counters.duplicate_batches += 1;
            if let Some(node) = self.nodes.get_mut(&slot) {
                node.duplicate_batches += 1;
            }
        } else {
            self.note_batch_seq(slot, sightings.seq, now, batch);
            for (sighting, raw) in sightings.iter() {
                self.on_sighting(rx, sighting, raw, now, batch);
            }
        }
        self.remember_batch(slot, payload, rx_us);
    }

    /// One record of a sighting batch, after [`Self::see_slot`] and [`Self::note_batch_seq`] ran
    /// for its batch.
    fn on_sighting(
        &mut self,
        rx: &FromNode<'_>,
        sighting: SightingMsg<'_>,
        raw: &[u8],
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let slot = rx.slot;
        // An excluded network is never captured: dropped before it counts, reaches the tail or is
        // recorded. Its batch already counted for liveness and sequence.
        if sighting.kind == RecordKind::Wifi && self.config.excluded_ssids.contains(sighting.ssid) {
            return;
        }
        // The scan table's frequency for the channel the node reported. A channel outside the
        // table, 0 included, names no known band.
        let freq_mhz = match sighting.kind {
            RecordKind::Wifi => channel_info(sighting.channel).map(|info| info.center_mhz),
            RecordKind::Ble => None,
        };
        self.count_sighting(sighting.kind, &sighting.bssid, freq_mhz);
        if let Some(node) = self.nodes.get_mut(&slot) {
            node.observations += 1;
        }
        // The trailer's meaning depends on the kind: roaming consortium body for Wi-Fi, flags and
        // company identifier for BLE. A BLE trailer that does not decode cannot come from a
        // well-formed batch of this build, so its identifier is dropped rather than guessed at,
        // and the sighting is still recorded.
        let (rcoi, mfgr_id) = match sighting.kind {
            RecordKind::Wifi => ((!sighting.ext.is_empty()).then(|| sighting.ext.to_vec()), None),
            RecordKind::Ble => (None, BleTrailer::decode(sighting.ext).and_then(|t| t.mfgr)),
        };
        let observation = Observation {
            rx_at_ms: now.unix_ms,
            origin: Origin::Node(slot),
            bssid: sighting.bssid,
            ssid: sighting.ssid.to_vec(),
            security: sighting.security,
            channel: u16::from(sighting.channel),
            freq_mhz,
            rssi: i16::from(sighting.rssi),
            kind: sighting.kind,
            rcoi,
            mfgr_id,
            fix: self.config.position.resolve(now.unix_ms),
            // One record's bytes. The batch header carries nothing a re-parse needs, and
            // `--record-raw` keeps the whole batch in `Record::Raw`.
            raw_body: Some(raw.to_vec()),
        };
        self.push_tail(slot, &observation);
        batch.records.push(Record::Observation(observation));
    }

    /// Track batches lost between the node in `slot` and the host.
    ///
    /// `seq` counts up once per batch the P4 acknowledges, wraps, and restarts at boot
    /// ([`Self::on_heartbeat`] resets the baseline). A retransmission never reaches here
    /// ([`Self::is_duplicate_batch`]). A repeated `seq` that does is a send the node gave up on
    /// though the batch arrived. The node reuses that `seq` for its next batch, so no loss is
    /// counted.
    ///
    /// A gap under [`UNCOUNTED_GAP`] is that many batches lost. At or past it the count wrapped or
    /// the batch came out of order, and guessing would invent history. Each counted gap is also a
    /// [`Record::BatchGap`], so the store's sum matches the live count.
    ///
    /// Only a gap after a live batch counts. One after a replayed batch spans a spell the host
    /// fell behind, whose losses are the bridge's `dropped_tx`. The few batches lost at the
    /// replay-to-live handoff go uncounted.
    fn note_batch_seq(&mut self, slot: Slot, seq: u16, now: Now, batch: &mut ActionBatch) {
        // Read before borrowing the node. See `reading_live`.
        let live = self.reading_live();
        let Some(node) = self.nodes.get_mut(&slot) else { return };
        if let Some(last) = node.last_seq.filter(|_| node.last_seq_live) {
            let gap = seq.wrapping_sub(last.wrapping_add(1));
            let counted = gap < UNCOUNTED_GAP;
            if counted {
                node.batches_lost += u64::from(gap);
                self.counters.batches_lost += u64::from(gap);
            }
            if counted && gap > 0 {
                batch.records.push(Record::BatchGap(BatchGap {
                    slot,
                    rx_at_ms: now.unix_ms,
                    after_seq: last,
                    seq,
                    lost: gap,
                }));
            }
        }
        node.last_seq = Some(seq);
        node.last_seq_live = live;
    }

    /// Whether `payload` at `rx_us` retransmits the latest batch from `slot`: same `seq`, same
    /// bytes, inside [`DUPLICATE_BATCH_WINDOW_US`]. A same-`seq` batch with different bytes is
    /// [`Self::note_batch_seq`]'s business.
    ///
    /// A batch from before a restart, or from another board in the slot, never matches. Each sets
    /// [`NodeState::last_seq`] to `None`, and only [`Self::on_sightings`] sets it again,
    /// remembering that batch in the same call. So nothing clears a [`LastBatch`].
    fn is_duplicate_batch(&self, slot: Slot, seq: u16, payload: &[u8], rx_us: u32) -> bool {
        self.nodes.get(&slot).is_some_and(|node| node.last_seq == Some(seq))
            && self.last_batches.get(&slot).is_some_and(|last| {
                last.bytes == payload
                    && u64::from(rx_us.wrapping_sub(last.rx_us)) < DUPLICATE_BATCH_WINDOW_US
            })
    }

    /// Remember this batch for the next [`Self::is_duplicate_batch`], in the slot's own buffer.
    /// Runs for every batch, duplicate or not.
    fn remember_batch(&mut self, slot: Slot, payload: &[u8], rx_us: u32) {
        let last = self.last_batches.entry(slot).or_default();
        last.bytes.clear();
        last.bytes.extend_from_slice(payload);
        last.rx_us = rx_us;
    }
}
