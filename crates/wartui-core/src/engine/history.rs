//! Where the host was over the last half minute, for placing a host source's sighting where it was
//! heard.
//!
//! A platform hands a scan's results over seconds after it heard them: a phone's Wi-Fi scan can
//! take 6 to 7 s, and the host has moved on by the end of it. So a sighting is placed at the moment
//! it was heard, between the fixes on each side of it. A node's sighting reaches the engine as it
//! is heard, and is placed where the host is then ([`PositionChain::resolve`]).
//!
//! **Kept by the monotonic clock**, as `motion.rs` keeps its positions. A phone or a Pager corrects
//! its wall clock during a capture, and a fix kept by its wall time would then name another moment:
//! after a step back of 20 s, a sighting heard 6 s ago would be placed where the host was 26 s ago.
//! An age is right on either clock, so each wall time is turned into one as it is read, a fix's as it
//! is noted and a sighting's as it is placed. A kept fix never moves. The monotonic clock stops while
//! a host is suspended, and the phone app holds a wake lock through a capture, so it is not.
//!
//! **A fix's age is from its time on the host's clock** ([`PositionChain::resolve_timed`]), when a
//! receiver's arrived or a platform's was taken, never [`Fix::at_ms`]: a receiver's is satellite
//! time, which a host whose clock is wrong can be hours from, and may be missing. One stamped ahead
//! of the clock holds now, as the chain reads it. After a step back, that is the last fix until the
//! next one replaces it.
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

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::Now;
#[cfg(doc)]
use crate::position::PositionChain;
use crate::position::{Fix, PositionSource};
use crate::source::MAX_AGE;

/// The least time between two kept fixes.
const SAMPLE_EVERY: Duration = Duration::from_millis(900);

/// The host's recent live fixes, each with when it held, oldest first.
#[derive(Debug, Clone, Default)]
pub(super) struct History {
    fixes: VecDeque<(Instant, Fix)>,
}

/// A live fix, and how long ago it held.
#[derive(Debug, Clone, Copy)]
struct Aged {
    age: Duration,
    fix: Fix,
}

impl History {
    /// Keep `fix`, held at `held_at_ms` on the host's wall clock, unless it is under
    /// [`SAMPLE_EVERY`] newer than the last kept. `None` is a fix with no time, which is not a live
    /// one. Drops what is too old to place a sighting, under a chain that believes a fix for
    /// `max_age`.
    pub(super) fn note(
        &mut self,
        (fix, held_at_ms): (Fix, Option<i64>),
        now: Now,
        max_age: Duration,
    ) {
        let keep = MAX_AGE.saturating_add(max_age);
        self.fixes.retain(|(at, _)| now.mono.saturating_duration_since(*at) <= keep);
        let held_at = held_at_ms.and_then(|at_ms| now.mono.checked_sub(age(at_ms, now)));
        let Some(at) = held_at else { return };
        // One held from before the last kept is 0 after it, and not due either.
        let due = self
            .fixes
            .back()
            .is_none_or(|(last, _)| at.saturating_duration_since(*last) >= SAMPLE_EVERY);
        if due {
            self.fixes.push_back((at, fix));
        }
    }

    /// Where the host was at `heard_at_ms` on its wall clock, from the kept fixes and the chain's
    /// `current` one, each believed for `max_age` either side of when it held. With none that near,
    /// the operator's typed-in position when the chain is on it, and otherwise nowhere.
    pub(super) fn place(
        &self,
        heard_at_ms: i64,
        (current, current_at_ms): (Fix, Option<i64>),
        now: Now,
        max_age: Duration,
    ) -> Fix {
        let heard = age(heard_at_ms, now);
        let live = current_at_ms.map(|at_ms| Aged { age: age(at_ms, now), fix: current });
        let near = || {
            let kept = self.fixes.iter().map(|&(at, fix)| {
                // The engine's time never goes back, so no kept fix is ahead of it.
                Aged { age: now.mono.saturating_duration_since(at), fix }
            });
            kept.chain(live).filter(|held| held.age.abs_diff(heard) <= max_age)
        };
        let before = near().filter(|held| held.age >= heard).min_by_key(|held| held.age);
        let after = near().filter(|held| held.age < heard).max_by_key(|held| held.age);
        match (before, after) {
            (Some(before), Some(after)) => between(before, after, heard),
            (Some(held), None) | (None, Some(held)) => held.fix,
            (None, None) if current.source == PositionSource::Static => current,
            (None, None) => Fix::none(),
        }
    }
}

/// How long before `now` the host's wall clock read `at_ms`. A time ahead of it is now.
fn age(at_ms: i64, now: Now) -> Duration {
    Duration::from_millis(u64::try_from(now.unix_ms.saturating_sub(at_ms)).unwrap_or(0))
}

/// The position `heard` ago on the line from `before` to `after`, or the nearer of the two where no
/// line is to be drawn (the module's `//!`).
fn between(before: Aged, after: Aged, heard: Duration) -> Fix {
    // `after` is newer than `heard` and `before` is not, so the span is never 0.
    let fraction = (before.age - heard).div_duration_f64(before.age - after.age);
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

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use super::*;
    use crate::position::DEFAULT_MAX_AGE;

    /// The moment the tests count from, on the monotonic clock.
    static BASE: LazyLock<Instant> = LazyLock::new(Instant::now);

    /// [`BASE`] on the host's wall clock, in Unix milliseconds.
    const T: i64 = 1_800_000_000_000;

    /// `at` milliseconds after [`BASE`], on both clocks.
    fn now(at: i64) -> Now {
        let since = Duration::from_millis(u64::try_from(at).expect("after the base"));
        Now { mono: *BASE + since, unix_ms: T + at }
    }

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
            history.note((gps(lat, at), Some(T + at)), now(at), DEFAULT_MAX_AGE);
        }
        history
    }

    /// When each kept fix held, in milliseconds from [`BASE`].
    fn kept(history: &History) -> Vec<u128> {
        history.fixes.iter().map(|(at, _)| at.duration_since(*BASE).as_millis()).collect()
    }

    /// Where `history` places a sighting heard `at` milliseconds from [`T`] and taken at 30 s, with no
    /// fix current.
    fn place(history: &History, at: i64) -> Fix {
        history.place(T + at, (Fix::none(), None), now(30_000), DEFAULT_MAX_AGE)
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
        history.note((bare, Some(T + 4_000)), now(4_000), DEFAULT_MAX_AGE);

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
            history.note((fix, Some(T + at)), now(at), DEFAULT_MAX_AGE);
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

        let fix = history.place(T + 1_200, current, now(1_500), DEFAULT_MAX_AGE);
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
        history.note((gps(2.0, 4_000), Some(T + 4_000)), now(4_250), DEFAULT_MAX_AGE);
        history.note((gps(9.0, 1_000), Some(T + 1_000)), now(4_500), DEFAULT_MAX_AGE);

        assert_eq!(kept(&history), [0, 4_000]);
    }

    #[test]
    fn history_keeps_nothing_when_position_is_static_or_absent() {
        let mut history = History::default();
        let typed = Fix { source: PositionSource::Static, at_ms: None, ..gps(1.0, 0) };
        history.note((typed, None), now(0), DEFAULT_MAX_AGE);
        history.note((Fix::none(), None), now(0), DEFAULT_MAX_AGE);

        assert!(history.fixes.is_empty());
        assert_eq!(history.place(T, (typed, None), now(0), DEFAULT_MAX_AGE), typed);
    }

    #[test]
    fn history_keeps_fixes_where_they_were_when_host_clock_steps() {
        for step_ms in [-20_000, 20_000] {
            let mut history = history(&[(0, 1.0), (1_000, 2.0), (2_000, 3.0)]);
            let stepped = |at| Now { unix_ms: T + at + step_ms, ..now(at) };
            // At the next tick the last fix is still stamped by the old clock: ahead of it, or old.
            history.note((gps(3.0, 2_000), Some(T + 2_000)), stepped(2_250), DEFAULT_MAX_AGE);
            history.note(
                (gps(4.0, 3_000), Some(T + 3_000 + step_ms)),
                stepped(3_000),
                DEFAULT_MAX_AGE,
            );
            assert_eq!(kept(&history), [0, 1_000, 2_000, 3_000], "{step_ms}");

            // Heard before the step, and stamped by the clock as it is after it.
            let heard_at_ms = T + 500 + step_ms;
            let none = (Fix::none(), None);
            let fix = history.place(heard_at_ms, none, stepped(3_000), DEFAULT_MAX_AGE);
            assert_near(fix.lat, 1.5);
        }
    }

    #[test]
    fn history_holds_at_most_39_fixes_when_receiver_reports_at_10_hz() {
        let mut history = History::default();
        let (mut at, mut most) = (0, 0);
        // Ten minutes of the runtime's 250 ms ticks, each with a new fix, then of ticks at the
        // spacing that keeps the most.
        for (ticks, every_ms) in [(2_400, 250), (700, 900)] {
            for _ in 0..ticks {
                at += every_ms;
                history.note((gps(1.0, 0), Some(T + at)), now(at), DEFAULT_MAX_AGE);
                most = most.max(history.fixes.len());
            }
        }

        assert_eq!(most, 39);
        let kept = kept(&history);
        let span = kept[kept.len() - 1] - kept[0];
        assert!(span <= 35_000, "{span}");
        assert!(span > 34_000, "a sighting 30 s old has a fix before it");
    }
}
