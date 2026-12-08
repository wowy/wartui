//! How many distinct addresses a session has heard, in memory that does not grow with it.
//!
//! An exact answer means holding every address: about 18 bytes each, 9 MiB for a day's 500 k
//! networks and 42 MiB for the burst `docs/store-io-findings.md` measured. The store cannot
//! answer instead without undoing what makes capture cheap. `COUNT(DISTINCT bssid)` scans and sorts
//! an unindexed table on the card, and its read snapshot holds back the checkpoint that keeps the
//! WAL one commit long. A table or index keyed by address is a random-key B-tree, and the one the
//! schema dropped (`obs_bssid`) made capture write fourteen times as much.
//!
//! So the figure is an estimate: a HyperLogLog of 2^16 one-byte registers, 64 KiB whatever the
//! session hears, with about 0.4% standard error. Below roughly 160 thousand addresses linear
//! counting takes over: off by a handful at a few thousand, and by about the same 0.4% near the
//! switch. It is for a person watching a capture. The store holds every sighting, and export
//! counts networks exactly.

use std::hash::{DefaultHasher, Hash, Hasher};

use wartui_proto::mac::Mac;

/// Bits of the hash that choose a register.
const PRECISION: u32 = 16;

/// Registers, and so bytes, held.
pub const REGISTERS: usize = 1 << PRECISION;

/// The highest rank a register holds: the bits left after the index, plus one.
const MAX_RANK: u32 = u64::BITS - PRECISION + 1;

/// A cardinality estimate over addresses, in fixed memory.
#[derive(Debug, Clone)]
pub struct Distinct {
    registers: Box<[u8]>,
}

impl Default for Distinct {
    fn default() -> Self {
        Self::new()
    }
}

impl Distinct {
    /// An estimator that has heard nothing.
    #[must_use]
    pub fn new() -> Self {
        Self { registers: vec![0; REGISTERS].into_boxed_slice() }
    }

    /// Note one address. Hearing it again changes nothing.
    pub fn insert(&mut self, mac: &Mac) {
        // `DefaultHasher::new()` has fixed keys, so an address always lands in the same register.
        // Nothing is persisted, so a hash change across Rust releases costs nothing.
        let mut hasher = DefaultHasher::new();
        mac.hash(&mut hasher);
        let hash = hasher.finish();
        let index = (hash >> (u64::BITS - PRECISION)) as usize;
        let rest = hash << PRECISION;
        // The run of zeros in what is left, plus one, capped at the bits there are.
        let rank = (rest.leading_zeros() + 1).min(MAX_RANK) as u8;
        let register = &mut self.registers[index];
        *register = (*register).max(rank);
    }

    /// Roughly how many distinct addresses have been inserted.
    #[must_use]
    pub fn estimate(&self) -> u64 {
        let m = REGISTERS as f64;
        // How many registers hold each rank, so the sum below is one term per rank rather than
        // one per register.
        let mut ranks = [0u32; MAX_RANK as usize + 1];
        for &rank in &*self.registers {
            ranks[usize::from(rank)] += 1;
        }
        let sum: f64 = ranks
            .iter()
            .zip(0i32..)
            .map(|(&count, rank)| f64::from(count) * 2f64.powi(-rank))
            .sum();
        let zeros = ranks[0];
        let alpha = 0.7213 / (1.0 + 1.079 / m);
        let raw = alpha * m * m / sum;
        // Small counts leave registers empty, where the raw estimate runs high and counting empties
        // is far closer. A 64-bit hash needs no top-end correction.
        let estimate =
            if raw <= 2.5 * m && zeros > 0 { m * (m / f64::from(zeros)).ln() } else { raw };
        estimate.round() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic, locally-administered address for `n`.
    fn mac(n: u32) -> Mac {
        let [a, b, c, d] = n.to_be_bytes();
        [0x02, 0x00, a, b, c, d]
    }

    fn within(estimate: u64, truth: u64, fraction: f64) -> bool {
        (estimate as f64 - truth as f64).abs() <= truth as f64 * fraction
    }

    #[test]
    fn distinct_estimates_zero_when_empty() {
        assert_eq!(Distinct::new().estimate(), 0);
    }

    #[test]
    fn distinct_counts_address_once_when_heard_repeatedly() {
        let mut distinct = Distinct::new();
        for _ in 0..10_000 {
            distinct.insert(&mac(7));
        }
        assert_eq!(distinct.estimate(), 1);
    }

    #[test]
    fn distinct_stays_within_a_handful_when_under_a_thousand_addresses() {
        // Linear counting's own noise is about three addresses at a thousand, so a
        // bound much tighter than this would be testing the hash, not the estimator.
        let mut distinct = Distinct::new();
        for n in 0..1_000 {
            distinct.insert(&mac(n));
            let truth = u64::from(n) + 1;
            let estimate = distinct.estimate();
            assert!(estimate.abs_diff(truth) <= truth / 50 + 2, "{estimate} for {truth}");
        }
    }

    #[test]
    fn distinct_stays_within_one_percent_when_millions_heard() {
        let mut distinct = Distinct::new();
        for n in 0..2_000_000 {
            distinct.insert(&mac(n));
            if n + 1 == 500_000 {
                let estimate = distinct.estimate();
                assert!(within(estimate, 500_000, 0.01), "{estimate} for a drive's 500 k");
            }
        }
        let estimate = distinct.estimate();
        assert!(within(estimate, 2_000_000, 0.01), "{estimate} for 2 M");
        assert_eq!(distinct.registers.len(), REGISTERS);
    }
}
