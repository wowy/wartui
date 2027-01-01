//! Where the host was over the last half minute, for placing a host source's sighting where it was
//! heard.
//!
//! A platform hands a scan's results over seconds after it heard them: a phone's Wi-Fi scan can
//! take 6 to 7 s, and the host has moved on by the end of it. So a sighting is placed at the moment
//! it was heard, between the fixes on each side of it. A node's sighting reaches the engine as it
//! is heard, and is placed where the host is then ([`PositionChain::resolve`]).
//!
//! **Timed by the host's wall clock**, since that is the clock a sighting's heard time is on. A
//! fix's own [`Fix::at_ms`] is not always on it: a receiver's is satellite time, which a host whose
//! clock is wrong can be hours from, and may be missing. So a receiver's fix is keyed by when it
//! arrived, and a platform's by its own time, which its feed keeps on the host's clock
//! ([`PositionChain::resolve_timed`]). `motion.rs` keeps positions too, by the monotonic clock: it
//! compares them with now alone.
//!
//! **Only a live fix is kept**, from a receiver or a platform's location services. A typed-in
//! position has no time.
//!
//! **A fix places only what was heard within the chain's age limit of it**, on either side
//! ([`PositionChain::max_age`]), as it places a node's sighting only while it is that recent. With
//! a fix on each side, the position is on the straight line between them. With one side alone it is
//! that fix, unmoved: past it the road is a guess. So it is between two kinds of source, whose
//! difference is the sources' as much as the road's, and across the antimeridian, where a straight
//! line between the longitudes goes the long way round the Earth.
//!
//! **Fixes are kept [`SAMPLE_EVERY`] apart**, just under a second, so a 1 Hz receiver that jitters
//! has every fix kept, and a 10 Hz one is thinned. The newest fix may be one not kept, so placing
//! takes the chain's current fix beside the kept ones.
//!
//! **Memory is fixed by the age limits.** A kept fix is dropped once it is older than the oldest
//! sighting taken ([`MAX_AGE`]) by more than the chain's limit: nothing heard that long ago is
//! still to come. That is 35 s by default, and at most 39 fixes.
//!
//! **A host clock stepped back drops the fixes ahead of it.** They were stamped by the clock as it
//! was, and a sighting heard at that time again was heard somewhere else.

use std::collections::VecDeque;
use std::time::Duration;

#[cfg(doc)]
use crate::position::PositionChain;
use crate::position::{Fix, PositionSource};
use crate::source::MAX_AGE;

/// The least time between two kept fixes.
const SAMPLE_EVERY: Duration = Duration::from_millis(900);

/// A live fix, and when it held on the host's clock, in Unix milliseconds.
#[derive(Debug, Clone, Copy)]
struct Held {
    at_ms: i64,
    fix: Fix,
}

/// The host's recent live fixes, oldest first.
#[derive(Debug, Clone, Default)]
pub(super) struct History {
    fixes: VecDeque<Held>,
}

impl History {
    /// Keep `fix`, held at `held_at_ms`, unless it is under [`SAMPLE_EVERY`] newer than the last
    /// kept. `None` is a fix with no time, which is not a live one. Drops what is too old to place a
    /// sighting, under a chain that believes a fix for `max_age`, and what is ahead of `now_ms`.
    pub(super) fn note(
        &mut self,
        (fix, held_at_ms): (Fix, Option<i64>),
        now_ms: i64,
        max_age: Duration,
    ) {
        let keep_ms = millis(MAX_AGE.saturating_add(max_age));
        self.fixes.retain(|held| held.at_ms <= now_ms && held.at_ms.abs_diff(now_ms) <= keep_ms);
        let Some(at_ms) = held_at_ms.filter(|at_ms| *at_ms <= now_ms) else { return };
        let due = self.fixes.back().is_none_or(|last| {
            at_ms > last.at_ms && at_ms.abs_diff(last.at_ms) >= millis(SAMPLE_EVERY)
        });
        if due {
            self.fixes.push_back(Held { at_ms, fix });
        }
    }

    /// Where the host was at `heard_at_ms`, from the kept fixes and the chain's `current` one, each
    /// believed for `max_age` either side of its time. With none that near, the operator's typed-in
    /// position when the chain is on it, and otherwise nowhere.
    pub(super) fn place(
        &self,
        heard_at_ms: i64,
        (current, current_at_ms): (Fix, Option<i64>),
        max_age: Duration,
    ) -> Fix {
        let live = current_at_ms.map(|at_ms| Held { at_ms, fix: current });
        let near = || {
            let held = self.fixes.iter().copied().chain(live);
            held.filter(|held| held.at_ms.abs_diff(heard_at_ms) <= millis(max_age))
        };
        let before = near().filter(|held| held.at_ms <= heard_at_ms).max_by_key(|held| held.at_ms);
        let after = near().filter(|held| held.at_ms > heard_at_ms).min_by_key(|held| held.at_ms);
        match (before, after) {
            (Some(before), Some(after)) => between(before, after, heard_at_ms),
            (Some(held), None) | (None, Some(held)) => held.fix,
            (None, None) if current.source == PositionSource::Static => current,
            (None, None) => Fix::none(),
        }
    }
}

/// The position at `heard_at_ms` on the line from `before` to `after`, or the nearer of the two
/// where no line is to be drawn (the module's `//!`).
fn between(before: Held, after: Held, heard_at_ms: i64) -> Fix {
    // `after` is later than `heard_at_ms` and `before` is not, so the span is never 0.
    let fraction =
        heard_at_ms.abs_diff(before.at_ms) as f64 / after.at_ms.abs_diff(before.at_ms) as f64;
    let (from, to) = (before.fix, after.fix);
    let nearer = if fraction <= 0.5 { from } else { to };
    if from.source != to.source {
        return nearer;
    }
    let (Some(from_lat), Some(to_lat)) = (from.lat, to.lat) else { return nearer };
    let (Some(from_lon), Some(to_lon)) = (from.lon, to.lon) else { return nearer };
    if (to_lon - from_lon).abs() > 180.0 {
        return nearer;
    }
    let along = |from: f64, to: f64| from + (to - from) * fraction;
    Fix {
        lat: Some(along(from_lat, to_lat)),
        lon: Some(along(from_lon, to_lon)),
        alt: from.alt.zip(to.alt).map_or(nearer.alt, |(from, to)| Some(along(from, to))),
        // The worse of the two, and unknown when either is: no better claim holds for the line.
        accuracy: from.accuracy.zip(to.accuracy).map(|(from, to)| from.max(to)),
        source: from.source,
        // By the same fraction, so it stays on the fixes' own clock.
        at_ms: from.at_ms.zip(to.at_ms).map(|(from, to)| {
            from.saturating_add((to.saturating_sub(from) as f64 * fraction).round() as i64)
        }),
    }
}

/// `duration` in whole milliseconds. Saturating: an operator may type a silly age limit.
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::position::DEFAULT_MAX_AGE;

    /// A host time well after the epoch, in Unix milliseconds.
    const T: i64 = 1_800_000_000_000;

    /// A receiver's fix at `lat`, 10, stamped with a satellite time of its own.
    fn gps(lat: f64, satellite_ms: i64) -> Fix {
        Fix {
            lat: Some(lat),
            lon: Some(10.0),
            alt: Some(lat * 10.0),
            accuracy: Some(lat),
            source: PositionSource::Gps,
            at_ms: Some(satellite_ms),
        }
    }

    /// A history noting a fix at each of `held`, host milliseconds from [`T`] and latitude, as it
    /// arrived.
    fn history(held: &[(i64, f64)]) -> History {
        let mut history = History::default();
        for &(at, lat) in held {
            history.note((gps(lat, at), Some(T + at)), T + at, DEFAULT_MAX_AGE);
        }
        history
    }

    /// When each kept fix held, in milliseconds from [`T`].
    fn kept(history: &History) -> Vec<i64> {
        history.fixes.iter().map(|held| held.at_ms - T).collect()
    }

    /// Where `history` places a sighting heard `at` milliseconds from [`T`], with no fix current.
    fn place(history: &History, at: i64) -> Fix {
        history.place(T + at, (Fix::none(), None), DEFAULT_MAX_AGE)
    }

    fn assert_near(actual: Option<f64>, expected: f64) {
        assert!(actual.is_some_and(|actual| (actual - expected).abs() < 1e-9), "{actual:?}");
    }

    #[test]
    fn history_interpolates_every_figure_when_a_fix_is_on_each_side() {
        let fix = place(&history(&[(0, 1.0), (4_000, 3.0)]), 1_000);

        assert_near(fix.lat, 1.5);
        assert_near(fix.lon, 10.0);
        assert_near(fix.alt, 15.0);
        assert_eq!(fix.accuracy, Some(3.0), "the worse of the two");
        assert_eq!(fix.source, PositionSource::Gps);
        assert_eq!(fix.at_ms, Some(1_000), "on the satellites' clock, not the host's");
    }

    #[test]
    fn history_leaves_figures_out_when_one_fix_lacks_them() {
        let mut history = history(&[(0, 1.0)]);
        let bare = Fix { alt: None, accuracy: None, at_ms: None, ..gps(3.0, 0) };
        history.note((bare, Some(T + 4_000)), T + 4_000, DEFAULT_MAX_AGE);

        let near_first = place(&history, 1_000);
        assert_near(near_first.lat, 1.5);
        assert_eq!(near_first.alt, Some(10.0), "the nearer fix's own");
        assert_eq!((near_first.accuracy, near_first.at_ms), (None, None));
        assert_eq!(place(&history, 3_000).alt, None, "the nearer fix has none");
    }

    #[test]
    fn history_gives_nearer_fix_when_longitudes_straddle_the_antimeridian() {
        let mut history = History::default();
        for (at, lon) in [(0, 179.9), (4_000, -179.9)] {
            let fix = Fix { lon: Some(lon), ..gps(1.0, at) };
            history.note((fix, Some(T + at)), T + at, DEFAULT_MAX_AGE);
        }

        assert_eq!(place(&history, 1_000).lon, Some(179.9));
        assert_eq!(place(&history, 3_000).lon, Some(-179.9));
    }

    #[test]
    fn history_places_nothing_when_no_fix_is_within_the_age_limit() {
        // A tunnel: 20 s with no fix.
        let history = history(&[(0, 1.0), (20_000, 2.0)]);

        assert_eq!(place(&history, 5_000).lat, Some(1.0), "exactly at the limit, unmoved");
        assert_eq!(place(&history, 5_001), Fix::none());
        assert_eq!(place(&history, 14_999), Fix::none());
        assert_eq!(place(&history, 15_000).lat, Some(2.0));
    }

    #[test]
    fn history_places_by_current_fix_when_it_is_not_kept() {
        // A 10 Hz receiver's last fix, too soon after the last kept.
        let history = history(&[(0, 1.0), (1_000, 2.0)]);
        let current = (gps(3.0, 1_400), Some(T + 1_400));

        let fix = history.place(T + 1_200, current, DEFAULT_MAX_AGE);
        assert_near(fix.lat, 2.5);
    }

    #[test]
    fn history_keeps_every_fix_when_a_1_hz_receiver_jitters() {
        let held = [(0, 1.0), (1_090, 1.0), (1_995, 1.0), (3_050, 1.0), (3_950, 1.0)];
        assert_eq!(kept(&history(&held)), [0, 1_090, 1_995, 3_050, 3_950]);
    }

    #[test]
    fn history_ignores_fix_when_not_newer_than_last_kept() {
        let mut history = history(&[(0, 1.0), (4_000, 2.0)]);
        // The same fix at the next tick, then a switch to a tier whose fix is older.
        history.note((gps(2.0, 4_000), Some(T + 4_000)), T + 4_250, DEFAULT_MAX_AGE);
        history.note((gps(9.0, 1_000), Some(T + 1_000)), T + 4_500, DEFAULT_MAX_AGE);

        assert_eq!(kept(&history), [0, 4_000]);
    }

    #[test]
    fn history_keeps_nothing_when_position_is_static_or_absent() {
        let mut history = History::default();
        let typed = Fix { source: PositionSource::Static, at_ms: None, ..gps(1.0, 0) };
        history.note((typed, None), T, DEFAULT_MAX_AGE);
        history.note((Fix::none(), None), T, DEFAULT_MAX_AGE);

        assert!(history.fixes.is_empty());
        assert_eq!(history.place(T, (typed, None), DEFAULT_MAX_AGE), typed);
    }

    #[test]
    fn history_drops_fixes_ahead_when_host_clock_steps_back() {
        let mut history = history(&[(0, 1.0), (1_000, 2.0), (2_000, 3.0), (3_000, 4.0)]);
        // Two seconds back, with the receiver's last fix still stamped by the old clock.
        history.note((gps(4.0, 3_000), Some(T + 3_000)), T + 1_250, DEFAULT_MAX_AGE);
        assert_eq!(kept(&history), [0, 1_000]);

        // The next fix is stamped by the clock as it is now.
        history.note((gps(5.0, 4_000), Some(T + 2_000)), T + 2_000, DEFAULT_MAX_AGE);
        assert_eq!(kept(&history), [0, 1_000, 2_000]);
    }

    #[test]
    fn history_holds_at_most_39_fixes_when_receiver_reports_at_10_hz() {
        let mut history = History::default();
        let mut most = 0;
        // Ten minutes of the runtime's 250 ms ticks, each with a new fix, then of ticks at the
        // spacing that keeps the most.
        for (ticks, every_ms) in [(2_400, 250), (700, 900)] {
            let from = history.fixes.back().map_or(T, |held| held.at_ms);
            for tick in 1..=ticks {
                let now_ms = from + tick * every_ms;
                history.note((gps(1.0, 0), Some(now_ms)), now_ms, DEFAULT_MAX_AGE);
                most = most.max(history.fixes.len());
            }
        }

        assert_eq!(most, 39);
        let oldest = history.fixes.front().expect("a kept fix").at_ms;
        let newest = history.fixes.back().expect("a kept fix").at_ms;
        assert!(newest - oldest <= 35_000, "{}", newest - oldest);
        assert!(newest - oldest > 34_000, "a sighting 30 s old has a fix before it");
    }
}
