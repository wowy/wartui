/// The node's scan order.
///
/// Indices 0..=13 are the 2.4 GHz channels 1..=14; 14..=41 are 5 GHz. Every bit of the
/// [`ChannelSet`] on the wire indexes this table, so never sort or deduplicate it.
/// Reordering it silently repoints every assignment in flight and every stored row.
pub const SCAN_CHANNELS: [u8; 42] = [
    // 2.4 GHz
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, //
    // 5 GHz
    36, 40, 44, 48, //
    52, 56, 60, 64, //
    100, 104, 108, 112, 116, 120, 124, 128, 132, 136, 140, 144, //
    149, 153, 157, 161, 165, 169, 173, 177,
];

/// How many entries [`SCAN_CHANNELS`] has.
pub const NUM_SCAN_CHANNELS: u8 = 42;

/// Upper bound on runs in any pool. Every pool has two; the headroom is for a
/// "US non-DFS" pool, which would have three.
const MAX_RUNS: usize = 4;

/// An inclusive run of [`SCAN_CHANNELS`] indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexRun {
    /// First index, inclusive.
    pub start: u8,
    /// Last index, inclusive.
    pub end: u8,
}

impl IndexRun {
    /// A run covering `start..=end`.
    #[must_use]
    pub const fn new(start: u8, end: u8) -> Self {
        Self { start, end }
    }

    /// How many channels the run covers. Never zero.
    #[must_use]
    pub const fn len(&self) -> u8 {
        self.end - self.start + 1
    }

    /// Always false: a run is inclusive, so covers at least one channel. Present
    /// because clippy asks for it alongside [`Self::len`].
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        false
    }

    /// Whether `idx` falls inside the run.
    #[must_use]
    pub const fn contains(&self, idx: u8) -> bool {
        idx >= self.start && idx <= self.end
    }
}

/// A set of [`SCAN_CHANNELS`] indices — the forty-two bits an assignment carries.
///
/// One bit per entry of the table, index `i` in bit `i`, so the set is exactly as
/// expressive as the wire field.
///
/// Bits at or above [`NUM_SCAN_CHANNELS`] name channels this build does not know. They
/// are dropped on the way in, not rejected: the indices below them are still right, and
/// refusing the whole assignment would strand the node on whatever it held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct ChannelSet(u64);

/// Bytes a [`ChannelSet`] occupies on the wire. Forty-two bits, little-endian.
pub const CHANNEL_SET_BYTES: usize = 6;

const CHANNEL_SET_MASK: u64 = (1u64 << NUM_SCAN_CHANNELS) - 1;

impl ChannelSet {
    /// The empty set.
    ///
    /// Sent only alongside [`crate::bus::ASSIGN_FLAG_BLE`], where it means "Bluetooth is
    /// the whole of the job" (see [`Job::Bluetooth`]). Without the flag a node sent it
    /// would park, so the planner skips a node it has nothing for instead.
    ///
    /// [`Job::Bluetooth`]: super::Job::Bluetooth
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Every index in `run`.
    #[must_use]
    pub const fn from_run(run: IndexRun) -> Self {
        // `run.len()` is at most `NUM_SCAN_CHANNELS` and at least 1, so the
        // shift stays under 64 and the subtraction cannot underflow.
        let width = run.len() as u32;
        let bits = if width >= 64 { u64::MAX } else { (1u64 << width) - 1 };
        Self((bits << run.start) & CHANNEL_SET_MASK)
    }

    /// The raw bits, index `i` in bit `i`.
    #[must_use]
    pub const fn bits(self) -> u64 {
        self.0
    }

    /// A set from raw bits, discarding anything this build cannot scan.
    #[must_use]
    pub const fn from_bits(bits: u64) -> Self {
        Self(bits & CHANNEL_SET_MASK)
    }

    /// Add one index. Out of range is a no-op, for the reason on the type.
    pub const fn insert(&mut self, idx: u8) {
        if idx < NUM_SCAN_CHANNELS {
            self.0 |= 1u64 << idx;
        }
    }

    /// Whether the set holds `idx`.
    #[must_use]
    pub const fn contains(self, idx: u8) -> bool {
        idx < NUM_SCAN_CHANNELS && (self.0 >> idx) & 1 == 1
    }

    /// The indices both sets hold.
    #[must_use]
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// How many channels the node holding this would dwell on per sweep.
    #[must_use]
    pub const fn len(self) -> u32 {
        self.0.count_ones()
    }

    /// Whether there is nothing to scan.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The indices, ascending, which is [`SCAN_CHANNELS`] order and therefore
    /// the order a node sweeps them in.
    #[must_use]
    pub const fn indices(self) -> ChannelSetIter {
        ChannelSetIter(self.0)
    }

    /// The lowest index in the set, if any.
    #[must_use]
    pub const fn first(self) -> Option<u8> {
        if self.0 == 0 {
            return None;
        }
        // At most 41: the mask keeps every set bit below NUM_SCAN_CHANNELS.
        #[allow(clippy::cast_possible_truncation)]
        Some(self.0.trailing_zeros() as u8)
    }

    /// The six wire bytes, little-endian.
    #[must_use]
    pub const fn to_bytes(self) -> [u8; CHANNEL_SET_BYTES] {
        let all = self.0.to_le_bytes();
        [all[0], all[1], all[2], all[3], all[4], all[5]]
    }

    /// A set from the six wire bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; CHANNEL_SET_BYTES]) -> Self {
        Self::from_bits(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], 0, 0,
        ]))
    }
}

/// On the link as its `u64` bits. Decoding goes through [`ChannelSet::from_bits`], so bits this
/// build cannot scan are dropped, for the reason on the type.
impl serde::Serialize for ChannelSet {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> serde::Deserialize<'de> for ChannelSet {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        u64::deserialize(deserializer).map(Self::from_bits)
    }
}

/// The indices of a [`ChannelSet`], ascending.
#[derive(Debug, Clone, Copy)]
pub struct ChannelSetIter(u64);

impl Iterator for ChannelSetIter {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        if self.0 == 0 {
            return None;
        }
        // Below NUM_SCAN_CHANNELS by construction, so the cast is lossless.
        #[allow(clippy::cast_possible_truncation)]
        let idx = self.0.trailing_zeros() as u8;
        // Clear the lowest set bit.
        self.0 &= self.0 - 1;
        Some(idx)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.0.count_ones() as usize;
        (n, Some(n))
    }
}

impl ExactSizeIterator for ChannelSetIter {}

const US_RUNS: [IndexRun; 2] = [
    // 2.4 GHz channels 1-11. Excludes 12, 13 and 14.
    IndexRun::new(0, 10),
    // 5 GHz channels 36-165. Excludes the UNII-4 channels 169, 173 and 177.
    IndexRun::new(14, 38),
];

const EU_RUNS: [IndexRun; 2] = [
    // 2.4 GHz channels 1-13. Excludes 14, which is in no pool.
    IndexRun::new(0, 12),
    // 5 GHz 36-140: 5150-5350 and 5470-5725. Excludes 144, whose 20 MHz slot
    // runs past 5725, and all of 149-177.
    IndexRun::new(14, 32),
];

const ALL_RUNS: [IndexRun; 2] = [
    // Everything below channel 14.
    IndexRun::new(0, 12),
    // Everything above it, to the end of the table.
    IndexRun::new(14, NUM_SCAN_CHANNELS - 1),
];

/// Channel 14, which no pool contains and no node can tune.
///
/// The node's driver takes its channels from ESP-IDF's regulatory table under the country the
/// node sets, `CA`, whose 2.4 GHz entry ends at 13 (`firmware/node/README.md` § "The
/// regulatory domain is set here"). A node handed this index silently refuses the hop once
/// per sweep, for the life of the assignment (`docs/phase-1-findings.md`).
///
/// It stays in [`SCAN_CHANNELS`] because that table's indices are the wire format.
pub const UNSUPPORTED_INDEX: u8 = 13;

const _: () = assert!(
    SCAN_CHANNELS[UNSUPPORTED_INDEX as usize] == 14,
    "UNSUPPORTED_INDEX must still be channel 14"
);

/// The first 5 GHz entry of [`SCAN_CHANNELS`].
///
/// The table is 2.4 GHz then 5 GHz, so band membership is a comparison rather than a
/// lookup. The assert below checks the value against the table.
pub const FIRST_FIVE_GHZ_INDEX: u8 = 14;

const _: () = assert!(
    SCAN_CHANNELS[FIRST_FIVE_GHZ_INDEX as usize - 1] == 14
        && SCAN_CHANNELS[FIRST_FIVE_GHZ_INDEX as usize] == 36,
    "SCAN_CHANNELS is no longer 2.4 GHz followed by 5 GHz"
);

/// Whether `idx` is a 5 GHz channel.
#[must_use]
pub const fn is_five_ghz(idx: u8) -> bool {
    idx >= FIRST_FIVE_GHZ_INDEX
}

/// The [`SCAN_CHANNELS`] indices of the busy 5 GHz channels, most networks first: 36, 44, 157,
/// 100, 149, 153, 48, 40, 161 and 112.
///
/// The weighted deal ([`super::Weighted`]) deals these to the busy shares and the rest of 5 GHz
/// to the sparse nodes. The order is the networks per channel two 10-node `us` drives measured
/// (issue #362).
pub const BUSY_FIVE_GHZ: [u8; 10] = [14, 16, 36, 22, 34, 35, 17, 15, 37, 25];

const _: () = {
    let channels: [u8; 10] = [36, 44, 157, 100, 149, 153, 48, 40, 161, 112];
    let mut i = 0;
    while i < BUSY_FIVE_GHZ.len() {
        assert!(
            SCAN_CHANNELS[BUSY_FIVE_GHZ[i] as usize] == channels[i],
            "BUSY_FIVE_GHZ must still name 36, 44, 157, 100, 149, 153, 48, 40, 161 and 112"
        );
        i += 1;
    }
};

/// Whether `idx` is a quiet channel: 5 GHz, in [`SCAN_CHANNELS`] and not in [`BUSY_FIVE_GHZ`].
#[must_use]
pub const fn is_quiet(idx: u8) -> bool {
    if idx >= NUM_SCAN_CHANNELS || !is_five_ghz(idx) {
        return false;
    }
    let mut i = 0;
    while i < BUSY_FIVE_GHZ.len() {
        if BUSY_FIVE_GHZ[i] == idx {
            return false;
        }
        i += 1;
    }
    true
}

/// The [`SCAN_CHANNELS`] index of `channel`, or `None` when the table lacks it.
#[must_use]
pub const fn index_of(channel: u8) -> Option<u8> {
    let mut idx = 0;
    while idx < NUM_SCAN_CHANNELS {
        if SCAN_CHANNELS[idx as usize] == channel {
            return Some(idx);
        }
        idx += 1;
    }
    None
}

/// The band a channel of [`SCAN_CHANNELS`] lies in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    /// 2.4 GHz: channels 1 to 14.
    Ghz2_4,
    /// 5 GHz: channels 36 to 177.
    Ghz5,
}

/// What the radio needs to know about one channel of [`SCAN_CHANNELS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelInfo {
    /// Center frequency in MHz. Channel 14 is 2484, the one 2.4 GHz channel off the
    /// 5 MHz ladder.
    pub center_mhz: u16,
    /// The band the channel lies in.
    pub band: Band,
}

/// What [`ChannelInfo`] says about `channel`, or `None` when it is not in [`SCAN_CHANNELS`].
///
/// One scan of the table answers every field, so a caller on the firmware's promiscuous
/// callback pays for one lookup per channel.
#[must_use]
pub const fn channel_info(channel: u8) -> Option<ChannelInfo> {
    let Some(idx) = index_of(channel) else { return None };
    let band = if is_five_ghz(idx) { Band::Ghz5 } else { Band::Ghz2_4 };
    let ch = channel as u16;
    let center_mhz = match band {
        Band::Ghz2_4 if channel == 14 => 2484,
        Band::Ghz2_4 => 2407 + 5 * ch,
        Band::Ghz5 => 5000 + 5 * ch,
    };
    Some(ChannelInfo { center_mhz, band })
}

// The planner deals from a flattened iterator and indexes nothing by run, but a pool
// exceeding `MAX_RUNS` is a pool nobody thought about. A new pool goes here as well as
// in `ChannelPool::runs`.
const _: () = assert!(
    US_RUNS.len() <= MAX_RUNS && EU_RUNS.len() <= MAX_RUNS && ALL_RUNS.len() <= MAX_RUNS,
    "a channel pool has more runs than MAX_RUNS; raise it"
);

/// Which channels the fleet is allowed to scan.
///
/// A pool bounds where a node *listens*. The node parks and reads beacons rather than
/// probing, so a restricted pool is a choice about coverage, not legality.
///
/// A pool cannot make a node quiet; only the node firmware can. [`crate::beacon`] says
/// why an active scan does not belong on DFS channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ChannelPool {
    /// FCC-permitted unlicensed WLAN channels: 2.4 GHz 1-11 and 5 GHz 36-165.
    ///
    /// 5 GHz 52-144 are DFS channels, where the rules require passive scanning. A
    /// wartui node only listens, so is welcome there.
    Us,
    /// ETSI-permitted unlicensed WLAN channels: 2.4 GHz 1-13 and 5 GHz 36-140.
    ///
    /// The 5 GHz half is 5150-5350 and 5470-5725, ending at channel 140. Channel 144's
    /// twenty megahertz run past 5725, and 149 upwards is another band. The 2.4 GHz half
    /// adds channels 12 and 13 to [`Self::Us`]'s.
    Eu,
    /// Every channel a node can actually tune: 2.4 GHz 1-13 and all of 5 GHz.
    ///
    /// The unrestricted pool, including the UNII-4 channels 169, 173 and 177 that
    /// [`Self::Us`] leaves out. It has 41 channels in two runs, not 42 in one, because
    /// channel 14 is unsupported (see [`UNSUPPORTED_INDEX`]).
    ///
    /// The default. A pool bounds where a node listens, not what it emits. Narrowing
    /// the default to one regulatory domain would cost an operator in another domain
    /// channels never swept.
    #[default]
    All,
}

impl ChannelPool {
    /// The contiguous runs making up this pool, in ascending index order.
    #[must_use]
    pub const fn runs(self) -> &'static [IndexRun] {
        match self {
            Self::Us => &US_RUNS,
            Self::Eu => &EU_RUNS,
            Self::All => &ALL_RUNS,
        }
    }

    /// Total channels in the pool.
    #[must_use]
    pub fn channel_count(self) -> u16 {
        self.runs().iter().map(|r| u16::from(r.len())).sum()
    }

    /// Whether the pool includes a given index.
    #[must_use]
    pub fn contains(self, idx: u8) -> bool {
        self.runs().iter().any(|r| r.contains(idx))
    }

    /// The whole pool as one set: every channel a single node could be told to hold.
    #[must_use]
    pub fn channels(self) -> ChannelSet {
        self.runs().iter().fold(ChannelSet::empty(), |set, run| {
            ChannelSet::from_bits(set.bits() | ChannelSet::from_run(*run).bits())
        })
    }
}

/// How the pool is named on screen and in prose — "US", not the variant's `Us`.
///
/// A label, not an identifier. `wartui-core`'s `pool_name` keeps its own lowercase
/// spelling for the capture's settings rows, which has stored rows behind it and must not
/// follow this.
impl core::fmt::Display for ChannelPool {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Us => "US",
            Self::Eu => "EU",
            Self::All => "All",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_of_finds_each_table_channel_and_rejects_others() {
        for (i, &channel) in SCAN_CHANNELS.iter().enumerate() {
            assert_eq!(index_of(channel), u8::try_from(i).ok(), "channel {channel}");
        }
        for channel in [0, 15, 35, 37, 178, 255] {
            assert_eq!(index_of(channel), None, "channel {channel}");
        }
    }
}
