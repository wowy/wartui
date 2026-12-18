use std::time::Instant;

use wartui_proto::bus::{Capabilities, DieTemp, Slot, Vdd};
use wartui_proto::mac::Mac;
use wartui_proto::reset::ResetCause;

use super::Now;
use super::deaf::{DeafCycle, DeafTally};
#[cfg(doc)]
use super::{Counters, FleetEngine};

/// Everything the engine knows about the node in one slot.
#[derive(Debug, Clone)]
pub struct NodeState {
    /// The node-bus slot every record of this node came from: what this host sends it anything
    /// through, and where the P4's plan finds its share.
    pub slot: Slot,
    /// The board in the slot as its latest heartbeat named it, by its full six-byte MAC. `None`
    /// until the first.
    pub mac: Option<Mac>,
    /// Unix milliseconds of the first record from this board in this session.
    pub first_seen_ms: i64,
    /// Unix milliseconds of the most recent record of any kind.
    pub last_seen_ms: i64,
    /// Monotonic time of the most recent record of any kind. Only a heartbeat refreshes
    /// `last_heartbeat`, which answers a different question.
    pub last_seen: Instant,
    /// Monotonic time of the most recent heartbeat, which decides whether the node is alive.
    pub last_heartbeat: Option<Instant>,
    /// The node's most recent heartbeat counter.
    pub counter: Option<u32>,
    /// Reboots detected: the heartbeat counter went backwards, or a live heartbeat's epoch fell
    /// back to 0 after a real one while the P4's plan still gives its slot a share. Each forgets
    /// the assignment held.
    pub reboots: u32,
    /// Heartbeats received in this session.
    pub heartbeats: u64,
    /// Observations received in this session.
    pub observations: u64,
    /// The node chip's 3.3 V rail, from its latest heartbeat. [`Vdd::NONE`] before one, or
    /// when that heartbeat's read failed.
    pub vdd: Vdd,
    /// The first [`Vdd`] reading heard from this node, which [`Self::supply_dropped`] compares
    /// against. [`Vdd::NONE`] before one. It survives the node's reboots, since the offset it
    /// stands in for is the chip's, and starts again with another board in the slot.
    pub vdd_baseline: Vdd,
    /// The node's die temperature, from its latest heartbeat. [`DieTemp::NONE`] before one, or
    /// when that heartbeat's read failed.
    pub die_temp: DieTemp,
    /// What the node said it is, from its latest heartbeat, so a reflashed node stops claiming the
    /// old build's features. `None` until a heartbeat arrives. Such a node is not assignable
    /// ([`FleetEngine::is_assignable`]).
    pub capabilities: Option<Capabilities>,
    /// The host logged this node leaving the fleet, so its next heartbeat logs it returning.
    pub departed: bool,
    /// A bridge `Status` showed this node's slot absent, and no heartbeat has come since. Not
    /// alive until one does ([`FleetEngine::on_bus`]).
    pub off_bus: bool,
    /// The epoch this node's latest *live* heartbeat reported holding, `0` for none. A replayed
    /// heartbeat never sets it, since it says what the node held then, not now
    /// ([`FleetEngine::reading_live`]).
    pub held_epoch: Option<u8>,
    /// The cause of this node's latest restart the host saw that was a fault
    /// ([`ResetCause::is_fault`]). Never set by the first heartbeat, whose boot may predate the
    /// run, nor cleared by a later restart that is not a fault: it stays for the run, as a bridge
    /// restart does.
    pub fault_restart: Option<ResetCause>,
    /// How many restarts the host saw were faults. [`Self::fault_restart`] is the latest.
    pub fault_restarts: u32,
    /// Why this node's current boot started, as its latest heartbeat said. `None` before one.
    pub reset_cause: Option<ResetCause>,
    /// The `seq` of this node's latest sighting batch. Reset on reboot, since `seq` restarts at
    /// boot and a gap across one is not a loss.
    pub last_seq: Option<u16>,
    /// Whether the batch that set `last_seq` arrived live. A gap after a replayed batch is not
    /// counted ([`FleetEngine::note_batch_seq`]).
    pub(super) last_seq_live: bool,
    /// Bytes of this node's latest sighting batch, kept to recognize a resend of it. Reset with
    /// `last_seq` on reboot.
    pub(super) last_batch: Option<Vec<u8>>,
    /// Bridge-local stamp of [`Self::last_batch`], the near end of
    /// [`FleetEngine::is_duplicate_batch`]'s window. Reset with it on reboot.
    pub(super) last_batch_rx_us: Option<u32>,
    /// Batches lost between this node and the host, from `seq` gaps after a live batch. Each is a
    /// whole dwell's or Bluetooth scan's output, hidden until the node's dedup ring refreshes it.
    pub batches_lost: u64,
    /// Batches from this node dropped as resends ([`Counters::duplicate_batches`]).
    pub duplicate_batches: u64,
    /// The `wifi_refused` of this node's latest heartbeat: the baseline [`Counters::wifi_refused`]
    /// advances from.
    pub(super) last_wifi_refused: Option<u16>,
    /// The same for `ble_refused` and [`Counters::ble_refused`].
    pub(super) last_ble_refused: Option<u16>,
    /// What this node heard on each channel in this life, from its `Listen` records, and each
    /// pair's verdict (`deaf.rs`). Cleared by a restart and by a power-cycle's `Done`.
    pub deaf: DeafTally,
    /// Where it stands on the one power-cycle a run gives a deaf node. Not reset by a restart.
    pub deaf_cycle: DeafCycle,
    /// The channels it was deaf on when the engine asked for its power-cycle. Empty before.
    pub deaf_cycled_on: Vec<u8>,
}

/// How far a node's rail reading must fall below its first, in millivolts, to count as a drop.
///
/// The reading is low by a per-chip offset, so only a change on one node means anything.
/// `crates/wartui/README.md` § "Reading the node blocks" has the measurements. Readings come in
/// 12 mV steps and a healthy node's does not move, so this is well clear of noise.
const SUPPLY_DROP_MV: u16 = 150;
/// A warning on the die, which runs above ambient, so it comes well before the board around it
/// reaches this temperature.
const HOT_DIE_C: i16 = 70;

/// Whether a rail reading of `mv` is a drop from the node's first reading, `baseline_mv`.
pub(crate) const fn supply_dropped_from(baseline_mv: u16, mv: u16) -> bool {
    baseline_mv.saturating_sub(mv) >= SUPPLY_DROP_MV
}

impl NodeState {
    /// A slot that has just been heard from for the first time, or whose heartbeat has just named
    /// another board.
    #[must_use]
    pub fn new(slot: Slot, now: Now) -> Self {
        Self {
            slot,
            mac: None,
            first_seen_ms: now.unix_ms,
            last_seen_ms: now.unix_ms,
            last_seen: now.mono,
            last_heartbeat: None,
            counter: None,
            reboots: 0,
            heartbeats: 0,
            observations: 0,
            vdd: Vdd::NONE,
            vdd_baseline: Vdd::NONE,
            die_temp: DieTemp::NONE,
            capabilities: None,
            departed: false,
            off_bus: false,
            held_epoch: None,
            fault_restart: None,
            fault_restarts: 0,
            reset_cause: None,
            last_seq: None,
            last_seq_live: false,
            last_batch: None,
            last_batch_rx_us: None,
            batches_lost: 0,
            duplicate_batches: 0,
            last_wifi_refused: None,
            last_ble_refused: None,
            deaf: DeafTally::default(),
            deaf_cycle: DeafCycle::None,
            deaf_cycled_on: Vec::new(),
        }
    }

    /// The channels this node is deaf on in this life, in scan-table order.
    #[must_use]
    pub fn deaf_channels(&self) -> Vec<u8> {
        self.deaf.deaf_channels()
    }

    /// Whether the latest heartbeat's rail reading is at least [`SUPPLY_DROP_MV`] below
    /// [`Self::vdd_baseline`]. `false` without one, and again once the reading recovers.
    #[must_use]
    pub fn supply_dropped(&self) -> bool {
        self.vdd_baseline
            .mv()
            .zip(self.vdd.mv())
            .is_some_and(|(baseline, mv)| supply_dropped_from(baseline, mv))
    }

    /// Whether the latest heartbeat's die reading is at or above [`HOT_DIE_C`]. `false` without
    /// one.
    #[must_use]
    pub fn hot(&self) -> bool {
        self.die_temp.c().is_some_and(|c| c >= HOT_DIE_C)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A `Vdd` moves in 12 mV steps and misses 150 exactly, so the edge is tested in raw millivolts.
    #[test]
    fn supply_drop_trips_when_fall_is_exactly_the_threshold() {
        assert!(supply_dropped_from(3300, 3300 - SUPPLY_DROP_MV));
    }

    #[test]
    fn supply_drop_stays_clear_when_fall_is_one_millivolt_short() {
        assert!(!supply_dropped_from(3300, 3300 - SUPPLY_DROP_MV + 1));
    }

    #[test]
    fn supply_drop_stays_clear_when_reading_rises() {
        assert!(!supply_dropped_from(3000, 3300));
    }
}
