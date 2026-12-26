//! How many distinct addresses, or cells, a session has heard, in memory that does not grow with
//! it.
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
//!
//! The estimate is read on every snapshot, four times a second, for every estimator the view
//! shows, and a pass over the 64 KiB on each read adds up on the Pager's CPU. So the estimator
//! keeps the two figures the estimate needs, updated as a register rises: the registers still
//! empty, and the sum of `2^-rank` over every register, held exact as an integer scaled by
//! `2^MAX_RANK`. Reading the estimate costs no pass over the registers, and the two add a few
//! bytes to the 64 KiB.

use std::hash::{DefaultHasher, Hash, Hasher};

/// Bits of the hash that choose a register.
const PRECISION: u32 = 16;

/// Registers, and so bytes, held.
pub const REGISTERS: usize = 1 << PRECISION;

/// The highest rank a register holds: the bits left after the index, plus one.
const MAX_RANK: u32 = u64::BITS - PRECISION + 1;

/// A cardinality estimate over addresses or cell identities, in fixed memory.
#[derive(Debug, Clone)]
pub struct Distinct {
    registers: Box<[u8]>,
    /// Registers still at rank 0.
    zeros: u32,
    /// The sum of `2^(MAX_RANK - rank)` over every register: the estimate's `Σ 2^-rank`, scaled
    /// by `2^MAX_RANK` so it is exact. One term is up to `2^49` and the total up to `2^65`.
    sum: u128,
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
        Self {
            registers: vec![0; REGISTERS].into_boxed_slice(),
            zeros: REGISTERS as u32,
            sum: (REGISTERS as u128) << MAX_RANK,
        }
    }

    /// Note one address, or whatever else names a thing heard. Hearing it again changes nothing.
    pub fn insert<T: Hash>(&mut self, item: &T) {
        // `DefaultHasher::new()` has fixed keys, so an item always lands in the same register.
        // Nothing is persisted, so a hash change across Rust releases costs nothing.
        let mut hasher = DefaultHasher::new();
        item.hash(&mut hasher);
        let hash = hasher.finish();
        let index = (hash >> (u64::BITS - PRECISION)) as usize;
        let rest = hash << PRECISION;
        // The run of zeros in what is left, plus one, capped at the bits there are.
        let rank = (rest.leading_zeros() + 1).min(MAX_RANK) as u8;
        let register = &mut self.registers[index];
        let old = *register;
        if rank <= old {
            return;
        }
        *register = rank;
        self.sum -= term(old);
        self.sum += term(rank);
        if old == 0 {
            self.zeros -= 1;
        }
    }

    /// Roughly how many distinct items have been inserted.
    #[must_use]
    pub fn estimate(&self) -> u64 {
        let m = REGISTERS as f64;
        // Exact until here; one rounding into f64, then the scale taken back out.
        let sum = self.sum as f64 / 2f64.powi(MAX_RANK as i32);
        let zeros = self.zeros;
        let alpha = 0.7213 / (1.0 + 1.079 / m);
        let raw = alpha * m * m / sum;
        // Small counts leave registers empty, where the raw estimate runs high and counting empties
        // is far closer. A 64-bit hash needs no top-end correction.
        let estimate =
            if raw <= 2.5 * m && zeros > 0 { m * (m / f64::from(zeros)).ln() } else { raw };
        estimate.round() as u64
    }
}

/// One register's term in [`Distinct::sum`]: `2^-rank`, scaled by `2^MAX_RANK`.
fn term(rank: u8) -> u128 {
    1 << (MAX_RANK - u32::from(rank))
}

#[cfg(test)]
mod tests {
    use wartui_proto::mac::Mac;

    use super::*;

    /// A synthetic, locally-administered address for `n`.
    fn mac(n: u32) -> Mac {
        let [a, b, c, d] = n.to_be_bytes();
        [0x02, 0x00, a, b, c, d]
    }

    /// `zeros` and `sum` counted afresh from the registers, as [`Distinct`] keeps them.
    fn recount(distinct: &Distinct) -> (u32, u128) {
        let zeros = distinct.registers.iter().filter(|&&rank| rank == 0).count() as u32;
        let sum = distinct.registers.iter().map(|&rank| term(rank)).sum();
        (zeros, sum)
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

    #[test]
    fn distinct_keeps_sum_and_zeros_equal_to_registers_when_addresses_inserted() {
        // Checked empty, at one, well inside linear counting, and past its switch near 160 k,
        // where the raw estimate reads the sum.
        let mut distinct = Distinct::new();
        assert_eq!((distinct.zeros, distinct.sum), recount(&distinct));
        for n in 0..300_000 {
            distinct.insert(&mac(n));
            if matches!(n + 1, 1 | 1_000 | 300_000) {
                assert_eq!((distinct.zeros, distinct.sum), recount(&distinct), "after {}", n + 1);
            }
        }
        assert!(within(distinct.estimate(), 300_000, 0.01), "{}", distinct.estimate());
    }

    #[test]
    fn distinct_keeps_sum_and_zeros_when_address_repeats() {
        let mut distinct = Distinct::new();
        distinct.insert(&mac(7));
        let kept = (distinct.zeros, distinct.sum);
        distinct.insert(&mac(7));
        assert_eq!((distinct.zeros, distinct.sum), kept);
        assert_eq!(kept, recount(&distinct));
        assert_eq!(kept.0, REGISTERS as u32 - 1);
    }
}
