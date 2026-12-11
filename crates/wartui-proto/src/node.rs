//! A node's sweep and heartbeat timings, the cursor that steps it through its assigned
//! channels, and the tally of what it received on each.
//!
//! The tally is here rather than in the firmware so `cargo test` covers its sums: a node folds
//! each dwell's counts into one entry per channel and sends them all with its next heartbeat as a
//! [`ListenMsg`]. It holds a fixed array indexed by the scan table, so it allocates nothing and
//! costs the same at any assignment.

use crate::bus::{ListenChannel, ListenMsg};
use crate::mac::Mac;
use crate::plan::{ChannelSet, NUM_SCAN_CHANNELS, SCAN_CHANNELS, UNSUPPORTED_INDEX, index_of};

/// How long a node listens on one channel before moving on.
///
/// A sniffing node needs a whole beacon interval on each channel. The default interval
/// is 102.4 ms, and a shorter dwell can miss an access point entirely.
pub const CHANNEL_DWELL_MS: u32 = 125;

/// How often an unassigned node sends a heartbeat.
///
/// An unassigned node does nothing else, so this is its whole cycle, and short enough that
/// joining a fleet costs a second.
pub const IDLE_BEAT_MS: u32 = 1000;

/// How often an assigned node, sweeping or scanning Bluetooth, sends a heartbeat.
///
/// On a timer rather than once per sweep, so the heartbeat's cost is the same at any fleet
/// size. The host reads liveness and the epoch held from it, so it is also how long the host
/// may take to see an assignment adopted.
pub const ASSIGNED_BEAT_MS: u32 = 5000;

/// Where a node is in its sweep of the set it was assigned.
///
/// It exists to get one seam right: adopting an assignment and dwelling on it. A node
/// steps the cursor at the foot of every pass, *after* the dwell and the report. A
/// cursor that started on the lowest index would be stepped past before that channel
/// was heard. The lowest channel of every fresh assignment would then go uncollected
/// until the sweep came round. That hole reports as nothing, on the channel most likely
/// to be busy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SweepCursor {
    at: Option<u8>,
}

impl SweepCursor {
    /// A cursor that has not begun, which differs from one on the first index. Put it
    /// in this state when an assignment is adopted.
    #[must_use]
    pub const fn new() -> Self {
        Self { at: None }
    }

    /// The [`SCAN_CHANNELS`] index being dwelt on, or `None` before the first
    /// step of a sweep.
    ///
    /// [`SCAN_CHANNELS`]: crate::plan::SCAN_CHANNELS
    #[must_use]
    pub const fn index(self) -> Option<u8> {
        self.at
    }

    /// Step to the next index of `channels` in ascending order, and say whether that
    /// wrapped. A wrap is what a node counts as a completed sweep.
    ///
    /// The set is passed in rather than held, because the assignment owns it. With one
    /// copy, the two cannot disagree about which indices exist.
    pub fn advance(&mut self, channels: ChannelSet) -> bool {
        let next = match self.at {
            Some(at) => channels.indices().find(|idx| *idx > at),
            None => channels.first(),
        };
        match next {
            Some(idx) => {
                self.at = Some(idx);
                false
            }
            None => {
                self.at = channels.first();
                true
            }
        }
    }
}

/// What the radio received during one dwell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DwellTally {
    /// Frames of any type received while armed.
    pub frames: u32,
    /// Beacons and probe responses among them.
    pub beacons: u32,
    /// The weakest frame's RSSI, in dBm, or `None` with no frame.
    pub weakest: Option<i8>,
    /// The lowest noise floor the radio reported, in dBm, or `None` with no frame.
    pub nf_min: Option<i8>,
    /// The highest noise floor the radio reported, in dBm, or `None` with no frame.
    pub nf_max: Option<i8>,
}

/// One channel's sums across dwells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChannelTally {
    dwells: u16,
    frames: u32,
    beacons: u16,
    weakest: Option<i8>,
    nf_min: Option<i8>,
    nf_max: Option<i8>,
}

impl ChannelTally {
    const EMPTY: Self =
        Self { dwells: 0, frames: 0, beacons: 0, weakest: None, nf_min: None, nf_max: None };
}

/// The lower of two readings, or whichever is present.
fn lower(a: Option<i8>, b: Option<i8>) -> Option<i8> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// The higher of two readings, or whichever is present.
fn higher(a: Option<i8>, b: Option<i8>) -> Option<i8> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// What a node received on each channel since its last [`ListenMsg`].
///
/// The counts saturate rather than wrap: a node whose messages go unacknowledged keeps adding
/// dwells into the same entries, and a wrapped count would read as a quiet channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenTally {
    channels: [ChannelTally; NUM_SCAN_CHANNELS as usize],
}

impl Default for ListenTally {
    fn default() -> Self {
        Self::new()
    }
}

impl ListenTally {
    /// An empty tally.
    #[must_use]
    pub const fn new() -> Self {
        Self { channels: [ChannelTally::EMPTY; NUM_SCAN_CHANNELS as usize] }
    }

    /// Add one dwell on `channel`. A channel outside the scan table, or 14, is ignored.
    pub fn fold(&mut self, channel: u8, dwell: &DwellTally) {
        let Some(idx) = index_of(channel).filter(|idx| *idx != UNSUPPORTED_INDEX) else { return };
        let entry = &mut self.channels[usize::from(idx)];
        entry.dwells = entry.dwells.saturating_add(1);
        entry.frames = entry.frames.saturating_add(dwell.frames);
        entry.beacons =
            entry.beacons.saturating_add(u16::try_from(dwell.beacons).unwrap_or(u16::MAX));
        entry.weakest = lower(entry.weakest, dwell.weakest);
        entry.nf_min = lower(entry.nf_min, dwell.nf_min);
        entry.nf_max = higher(entry.nf_max, dwell.nf_max);
    }

    /// Whether no dwell has been added since the last [`Self::clear`].
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.channels.iter().all(|entry| entry.dwells == 0)
    }

    /// Write the [`ListenMsg`] body of every channel dwelt on, in scan-table order, into `out`
    /// and return its length. `None` when the tally is empty or `out` is too short.
    #[must_use]
    pub fn encode_into(&self, mac: Mac, out: &mut [u8]) -> Option<usize> {
        let channels = SCAN_CHANNELS.iter().zip(&self.channels).filter(|(_, e)| e.dwells > 0).map(
            |(&channel, entry)| ListenChannel {
                channel,
                dwells: entry.dwells,
                frames: entry.frames,
                beacons: entry.beacons,
                weakest_rssi: entry.weakest,
                noise_floor_min: entry.nf_min,
                noise_floor_max: entry.nf_max,
            },
        );
        ListenMsg::encode_into(mac, channels, out)
    }

    /// Forget every channel's counts.
    pub fn clear(&mut self) {
        self.channels = [ChannelTally::EMPTY; NUM_SCAN_CHANNELS as usize];
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::{DwellTally, ListenTally};
    use crate::bus::{LISTEN_MAX, ListenChannel, ListenMsg};

    const MAC: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];

    fn dwell(frames: u32, beacons: u32, weakest: i8, nf: (i8, i8)) -> DwellTally {
        DwellTally {
            frames,
            beacons,
            weakest: Some(weakest),
            nf_min: Some(nf.0),
            nf_max: Some(nf.1),
        }
    }

    fn decoded(tally: &ListenTally) -> Vec<ListenChannel> {
        let mut out = [0u8; LISTEN_MAX];
        let len = tally.encode_into(MAC, &mut out).expect("encodes");
        let msg = ListenMsg::decode(&out[..len]).expect("decodes");
        assert_eq!(msg.mac, MAC);
        msg.iter().collect()
    }

    #[test]
    fn listen_tally_sums_dwells_when_folded_twice_on_one_channel() {
        let mut tally = ListenTally::new();
        tally.fold(6, &dwell(10, 3, -80, (-96, -95)));
        tally.fold(6, &dwell(5, 2, -85, (-97, -94)));
        assert_eq!(
            decoded(&tally),
            [ListenChannel {
                channel: 6,
                dwells: 2,
                frames: 15,
                beacons: 5,
                weakest_rssi: Some(-85),
                noise_floor_min: Some(-97),
                noise_floor_max: Some(-94),
            }]
        );
    }

    #[test]
    fn listen_tally_keeps_readings_when_a_dwell_hears_nothing() {
        let mut tally = ListenTally::new();
        tally.fold(36, &dwell(4, 1, -70, (-95, -95)));
        tally.fold(36, &DwellTally::default());
        let got = decoded(&tally);
        assert_eq!(got[0].dwells, 2);
        assert_eq!(got[0].weakest_rssi, Some(-70));
        assert_eq!(got[0].noise_floor_max, Some(-95));
    }

    #[test]
    fn listen_tally_encodes_scan_table_order_when_folded_out_of_order() {
        let mut tally = ListenTally::new();
        for channel in [149, 1, 36, 11] {
            tally.fold(channel, &DwellTally::default());
        }
        let channels: Vec<u8> = decoded(&tally).iter().map(|c| c.channel).collect();
        assert_eq!(channels, [1, 11, 36, 149]);
    }

    #[test]
    fn listen_tally_ignores_channel_when_outside_table_or_fourteen() {
        let mut tally = ListenTally::new();
        tally.fold(15, &dwell(1, 1, -60, (-96, -96)));
        tally.fold(14, &dwell(1, 1, -60, (-96, -96)));
        assert!(tally.is_empty());
    }

    #[test]
    fn listen_tally_empties_when_cleared() {
        let mut tally = ListenTally::new();
        tally.fold(1, &DwellTally::default());
        assert!(!tally.is_empty());
        tally.clear();
        assert!(tally.is_empty());
        assert_eq!(tally.encode_into(MAC, &mut [0u8; LISTEN_MAX]), None);
    }

    #[test]
    fn listen_tally_saturates_when_counts_pass_u16() {
        let mut tally = ListenTally::new();
        let loud = DwellTally { frames: u32::MAX, beacons: 40_000, ..DwellTally::default() };
        for _ in 0..u32::from(u16::MAX) + 2 {
            tally.fold(1, &loud);
        }
        let got = decoded(&tally);
        assert_eq!(got[0].dwells, u16::MAX);
        assert_eq!(got[0].beacons, u16::MAX);
        assert_eq!(got[0].frames, u32::MAX);
    }

    #[test]
    fn listen_tally_encodes_nothing_when_empty() {
        let tally = ListenTally::new();
        assert!(tally.is_empty());
        assert_eq!(tally.encode_into(MAC, &mut [0u8; LISTEN_MAX]), None);
    }

    #[test]
    fn listen_tally_encodes_nothing_when_buffer_is_short() {
        let mut tally = ListenTally::new();
        tally.fold(1, &DwellTally::default());
        assert_eq!(tally.encode_into(MAC, &mut [0u8; 18]), None);
    }
}
