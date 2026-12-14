//! The schedule of a bench load toward the host (issue #641). Throwaway, on
//! `bench/ble-pool-mtu` alone.
//!
//! [`Load`] says which record is due when. Its driver, `firmware/p4-bridge/src/bench.rs` or the
//! simulator, queues it once there is room, so a full queue delays a record and never drops one.

use crate::link::{BENCH_PAD, BenchLoad, BenchPad, BridgeToHost};

/// What a [`Load`] needs at a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// [`Load::record`] goes now, then [`Load::sent`].
    Now,
    /// Nothing until this many milliseconds have passed.
    In(u64),
    /// Every record has gone.
    Over,
}

/// A running load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    run: u8,
    load: BenchLoad,
    started_ms: u64,
    /// The next record's number.
    seq: u32,
    over: bool,
}

impl Load {
    /// `load`, started at `now_ms`, or `None` for one with nothing to send.
    #[must_use]
    pub const fn start(run: u8, load: BenchLoad, now_ms: u64) -> Option<Self> {
        match load {
            BenchLoad::Stop | BenchLoad::Burst { records: 0, .. } => None,
            BenchLoad::Saturate { .. } | BenchLoad::Burst { .. } => {
                Some(Self { run, load, started_ms: now_ms, seq: 0, over: false })
            }
        }
    }

    /// What is due at `now_ms`. A rate of 0 counts as 1.
    #[must_use]
    pub fn due(&self, now_ms: u64) -> Due {
        if self.over {
            return Due::Over;
        }
        let BenchLoad::Burst { rate, .. } = self.load else { return Due::Now };
        let at = self.started_ms + u64::from(self.seq) * 1_000 / u64::from(rate.max(1));
        if at <= now_ms { Due::Now } else { Due::In(at - now_ms) }
    }

    /// The next record, as it goes at `now_ms`.
    #[must_use]
    pub fn record(&self, now_ms: u64) -> BridgeToHost {
        let mut pad = BenchPad::new();
        // Never longer than its capacity. No zeros, which COBS would stuff differently.
        let _ = pad.resize(BENCH_PAD, 0x55);
        BridgeToHost::BenchRecord { run: self.run, seq: self.seq, end: self.ends(now_ms), pad }
    }

    /// The record [`Self::record`] gave for `now_ms` is queued.
    pub fn sent(&mut self, now_ms: u64) {
        self.over = self.ends(now_ms);
        self.seq = self.seq.wrapping_add(1);
    }

    /// Whether the record going at `now_ms` is the last.
    fn ends(&self, now_ms: u64) -> bool {
        match self.load {
            BenchLoad::Stop => true,
            BenchLoad::Saturate { secs } => {
                now_ms.saturating_sub(self.started_ms) >= u64::from(secs) * 1_000
            }
            BenchLoad::Burst { records, .. } => self.seq + 1 >= records,
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    /// The numbers and `end` flags that go when the clock moves 1 ms at a time to `until_ms`.
    fn sent(mut load: Load, until_ms: u64) -> Vec<(u64, u32, bool)> {
        let mut out = Vec::new();
        for now_ms in 0..=until_ms {
            // A saturating load is always due, so take one a millisecond.
            if load.due(now_ms) == Due::Now {
                let BridgeToHost::BenchRecord { seq, end, .. } = load.record(now_ms) else {
                    panic!("not a bench record");
                };
                load.sent(now_ms);
                out.push((now_ms, seq, end));
            }
        }
        out
    }

    #[test]
    fn load_spaces_records_at_the_rate_when_bursting() {
        let load = Load::start(1, BenchLoad::Burst { records: 3, rate: 100 }, 0).expect("a load");
        assert_eq!(load.due(0), Due::Now);
        assert_eq!(sent(load, 100), [(0, 0, false), (10, 1, false), (20, 2, true)]);
    }

    #[test]
    fn load_says_how_long_to_wait_when_the_next_record_is_not_due() {
        let mut load =
            Load::start(1, BenchLoad::Burst { records: 3, rate: 100 }, 50).expect("a load");
        load.sent(50);
        assert_eq!(load.due(54), Due::In(6));
    }

    #[test]
    fn load_catches_up_when_the_queue_was_full() {
        let mut load =
            Load::start(1, BenchLoad::Burst { records: 3, rate: 100 }, 0).expect("a load");
        for seq in 0..3 {
            assert_eq!(load.due(1_000), Due::Now, "record {seq}");
            load.sent(1_000);
        }
        assert_eq!(load.due(1_000), Due::Over);
    }

    #[test]
    fn load_ends_with_one_marked_record_when_its_time_is_up() {
        let load = Load::start(1, BenchLoad::Saturate { secs: 1 }, 0).expect("a load");
        let sent = sent(load, 2_000);
        assert_eq!(sent.last(), Some(&(1_000, 1_000, true)));
        assert!(sent.iter().rev().skip(1).all(|(.., end)| !end));
    }

    #[test]
    fn load_is_none_when_there_is_nothing_to_send() {
        assert_eq!(Load::start(1, BenchLoad::Stop, 0), None);
        assert_eq!(Load::start(1, BenchLoad::Burst { records: 0, rate: 5 }, 0), None);
    }
}
