//! A node deaf on a channel, judged live from its `Listen` records, and the one power-cycle a run
//! gives it.
//!
//! A node can come up deaf on one channel after a cold start: it hears strong frames there and
//! misses weak ones until it restarts. On one 14-node drive, N10 was deaf on 48 and N12 on 64 for
//! the whole run, and 48 lost about 55 of 333 networks. A restart cures it about 96% of the time,
//! and a single node's power-cycle costs its share for a few seconds and two re-deals, so the
//! engine asks for one rather than leave the pair deaf for the run.
//!
//! **The verdict.** Each node keeps a tally per channel: dwells, frames and the weakest frame's
//! RSSI. Once a pair holds [`DEAF_MIN_DWELLS`] and [`DEAF_MIN_FRAMES`], it is deaf if its weakest
//! frame is at or above [`DEAF_FLOOR_5GHZ`] on 5 GHz, or [`DEAF_FLOOR_2GHZ`] on 2.4 GHz, and
//! healthy otherwise. The weakest frame only falls, so the first judgement settles the pair for
//! the node's life. A restart ends that life and clears the tally, and so do the bridge's answer
//! that it power-cycled the node and another board in the slot. A re-deal keeps it: the node's
//! power-on goes on.
//!
//! **The numbers are measured.** Replayed over two drives' `listen` rows, starting the tally at
//! every heartbeat in turn, the rule caught N10 on 48 at 4.3 minutes and N12 on 64 at 10.7, and
//! tripped no healthy pair in about 19,000 starts. 500 dwells caught them sooner but tripped two
//! healthy 2.4 GHz pairs. A healthy 2.4 GHz pair can sit at exactly −92 dBm for 1,000 dwells, so
//! the 2.4 GHz floor is −91, one above the capture-review survey's line, which judges a whole life
//! afterward. Deaf 2.4 GHz pairs stop at −76 to −91, so −91 still catches them. On older drives
//! with no dwell counts, no deaf pair ever has a sighting at or below −86 dBm, and every healthy
//! 5 GHz pair has one within a minute.
//!
//! **The frame guard keeps quiet channels out.** A channel like 120 can go 1,000 dwells on a
//! handful of frames, and one with no frames has no weakest frame at all. The cost: a pair that
//! hears nothing is never judged. That is the near-total kind seen after nodes start together,
//! which is rare with nodes started 500 ms apart.
//!
//! **One cycle per node per run, asked inside [`FleetEngine::handle`].** The engine pushes the
//! `PowerCycle` in the batch of the `Listen` that found the node deaf, so it is ordered against
//! every heartbeat as an operator's [`Command::PowerCycle`](super::Command::PowerCycle) is. It asks
//! only in a run that recovers deaf nodes ([`EngineConfig::recover_deaf`]), with its scan running,
//! the link up and a carrier to switch node power: a watch never cycles a node. The count does not
//! reset when the node restarts, so a node deaf again after its cycle stays deaf, and the view says
//! so. A cycle the carrier could not carry out uses it up too, since a second ask would meet the
//! same switch, and so does one whose answer a link change lost, unless the node's restart shows
//! it was carried out. The P4 serves power-cycles one at a time, each a second off, so two deaf nodes come
//! back more than 500 ms apart.
//!
//! [`EngineConfig::recover_deaf`]: super::EngineConfig::recover_deaf

use wartui_proto::bus::{ListenChannel, Slot};
use wartui_proto::link::{HostToBridge, PowerOutcome};
use wartui_proto::mac::{self, Mac};
use wartui_proto::plan::{
    Band, NUM_SCAN_CHANNELS, SCAN_CHANNELS, UNSUPPORTED_INDEX, channel_info, index_of,
};

use super::scan::Startup;
use super::{ActionBatch, FleetEngine, Now};
use crate::record::{CycleReason, DeafAction, DeafPair, PowerCycled, Record};

/// The dwells a pair needs before it is judged.
pub const DEAF_MIN_DWELLS: u32 = 1_000;

/// The frames a pair needs before it is judged, so a quiet channel is not called deaf.
pub const DEAF_MIN_FRAMES: u64 = 50;

/// On 5 GHz, a pair whose weakest frame is at or above this, in dBm, is deaf.
pub const DEAF_FLOOR_5GHZ: i8 = -85;

/// On 2.4 GHz, a pair whose weakest frame is at or above this, in dBm, is deaf.
pub const DEAF_FLOOR_2GHZ: i8 = -91;

/// What a pair's counts say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It hears strong frames and misses weak ones.
    Deaf,
    /// It hears weak frames.
    Healthy,
}

/// The verdict on `dwells` dwells and `frames` frames on `channel`, the weakest at `weakest_rssi`
/// dBm. `None` while the pair has too few of either, and for a channel no node dwells on: one
/// outside the scan table, or 14.
#[must_use]
pub fn verdict(channel: u8, dwells: u32, frames: u64, weakest_rssi: Option<i8>) -> Option<Verdict> {
    if dwells < DEAF_MIN_DWELLS || frames < DEAF_MIN_FRAMES || !dwelt_on(channel) {
        return None;
    }
    let floor = match channel_info(channel)?.band {
        Band::Ghz5 => DEAF_FLOOR_5GHZ,
        Band::Ghz2_4 => DEAF_FLOOR_2GHZ,
    };
    Some(if weakest_rssi? >= floor { Verdict::Deaf } else { Verdict::Healthy })
}

/// Whether a node dwells on `channel`: in the scan table and not 14.
fn dwelt_on(channel: u8) -> bool {
    index_of(channel).is_some_and(|idx| idx != UNSUPPORTED_INDEX)
}

/// One channel's counts over a node's life.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PairTally {
    /// Dwells, saturating.
    pub dwells: u32,
    /// Frames of any type, saturating.
    pub frames: u64,
    /// The weakest frame's RSSI, in dBm. `None` before a frame.
    pub weakest_rssi: Option<i8>,
    /// The first verdict, which stands for the life. `None` until the pair is judged.
    pub verdict: Option<Verdict>,
}

/// A pair the latest record judged deaf: its channel and counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Judged {
    /// The channel number.
    pub channel: u8,
    /// Its counts as judged.
    pub tally: PairTally,
}

/// What a node heard on each channel in this life, indexed like [`SCAN_CHANNELS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeafTally {
    pairs: [PairTally; NUM_SCAN_CHANNELS as usize],
}

impl Default for DeafTally {
    fn default() -> Self {
        Self { pairs: [PairTally::default(); NUM_SCAN_CHANNELS as usize] }
    }
}

impl DeafTally {
    /// Add one channel's record. `Some` when it settles the pair deaf.
    pub fn add(&mut self, record: &ListenChannel) -> Option<Judged> {
        let idx = index_of(record.channel).filter(|idx| *idx != UNSUPPORTED_INDEX)?;
        let pair = &mut self.pairs[usize::from(idx)];
        pair.dwells = pair.dwells.saturating_add(u32::from(record.dwells));
        pair.frames = pair.frames.saturating_add(u64::from(record.frames));
        pair.weakest_rssi = match (pair.weakest_rssi, record.weakest_rssi) {
            (Some(held), Some(new)) => Some(held.min(new)),
            (held, new) => held.or(new),
        };
        if pair.verdict.is_some() {
            return None;
        }
        pair.verdict = verdict(record.channel, pair.dwells, pair.frames, pair.weakest_rssi);
        (pair.verdict == Some(Verdict::Deaf))
            .then_some(Judged { channel: record.channel, tally: *pair })
    }

    /// The channels judged deaf in this life, in scan-table order.
    #[must_use]
    pub fn deaf_channels(&self) -> Vec<u8> {
        SCAN_CHANNELS
            .iter()
            .zip(&self.pairs)
            .filter(|(_, pair)| pair.verdict == Some(Verdict::Deaf))
            .map(|(&channel, _)| channel)
            .collect()
    }

    /// `channel`'s counts, `None` for a channel outside the scan table.
    #[must_use]
    pub fn pair(&self, channel: u8) -> Option<&PairTally> {
        self.pairs.get(usize::from(index_of(channel)?))
    }

    /// Forget every channel: a new life.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Where a node stands on its one power-cycle of the run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DeafCycle {
    /// The engine has asked for none.
    #[default]
    None,
    /// The engine asked, and the bridge has not answered.
    Asked,
    /// The bridge switched the node off and on.
    Done,
    /// The bridge could not: its answer was anything but done. The node's cycle is used.
    Failed,
}

impl FleetEngine {
    /// Add a `Listen` from `slot`, naming the board `src`, to its node's tally, and ask for the
    /// node's power-cycle when the node is deaf on a channel and may be cycled.
    pub(super) fn judge_hearing(
        &mut self,
        slot: Slot,
        src: Mac,
        channels: &[ListenChannel],
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let may_cycle = self.may_cycle_deaf();
        let label = self.slot_label(slot);
        // Filed only under the board that made the counts. A heartbeat seats the board before its
        // `Listen` arrives.
        let Some(node) = self.nodes.get_mut(&slot).filter(|node| node.mac == Some(src)) else {
            return;
        };
        let judged: Vec<Judged> = channels.iter().filter_map(|c| node.deaf.add(c)).collect();
        let deaf = node.deaf.deaf_channels();
        let cycle = may_cycle && node.deaf_cycle == DeafCycle::None && !deaf.is_empty();
        for Judged { channel, tally } in &judged {
            tracing::warn!(
                mac = %mac::full(&src),
                slot = %label,
                channel,
                dwells = tally.dwells,
                frames = tally.frames,
                weakest_rssi = tally.weakest_rssi,
                "node deaf on a channel"
            );
            batch.records.push(Record::DeafPair(DeafPair {
                rx_at_ms: now.unix_ms,
                slot,
                node_mac: src,
                channel: *channel,
                dwells: tally.dwells,
                frames: tally.frames,
                weakest_rssi: tally.weakest_rssi,
                action: if cycle { DeafAction::PowerCycle } else { DeafAction::None },
            }));
        }
        if cycle {
            tracing::warn!(
                mac = %mac::full(&src),
                slot = %label,
                channels = ?deaf,
                "power-cycling a node deaf on a channel"
            );
            node.deaf_cycle = DeafCycle::Asked;
            node.deaf_cycled_on = deaf;
            batch.bulk.push(HostToBridge::PowerCycle { slot });
        }
    }

    /// Whether this engine may power-cycle a deaf node now: a run that recovers them, its scan
    /// running, and a connected bridge with a carrier to switch node power.
    fn may_cycle_deaf(&self) -> bool {
        self.config.recover_deaf
            && self.wanted.is_some()
            && self.startup == Startup::Done
            && self.bridge_connected()
            && self.node_board().is_carrier()
    }

    /// A link change: an answer to a power-cycle still asked will not come, since the bridge clears
    /// its host queue when a host connects. Each such cycle counts as failed, so the node's one
    /// cycle is used and the view leaves a node still deaf to the operator. A restart heard before
    /// this counts as the answer instead (`rx.rs`, `on_heartbeat`).
    pub(super) fn lose_deaf_answers(&mut self) {
        for node in self.nodes.values_mut() {
            if node.deaf_cycle == DeafCycle::Asked {
                node.deaf_cycle = DeafCycle::Failed;
            }
        }
    }

    /// The bridge's answer to a power-cycle of `slot`: record it, with whether the engine asked
    /// for it, and settle the node's cycle. A node switched off and on starts a new life, whoever
    /// asked, so its tally goes now rather than at the heartbeat that shows the restart.
    pub(super) fn on_power_cycled(
        &mut self,
        slot: Slot,
        outcome: PowerOutcome,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let node = self.nodes.get_mut(&slot);
        let asked = node.as_ref().is_some_and(|node| node.deaf_cycle == DeafCycle::Asked);
        if let Some(node) = node {
            if asked {
                node.deaf_cycle =
                    if outcome == PowerOutcome::Done { DeafCycle::Done } else { DeafCycle::Failed };
            }
            if outcome == PowerOutcome::Done {
                node.deaf.clear();
            }
        }
        batch.records.push(Record::PowerCycle(PowerCycled {
            rx_at_ms: now.unix_ms,
            slot,
            outcome,
            reason: if asked { CycleReason::Deaf } else { CycleReason::Operator },
        }));
    }
}
