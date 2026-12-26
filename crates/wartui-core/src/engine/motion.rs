//! Whether the device is moving, from the last minute of its positions.
//!
//! A node's weakest frame says how well it hears only while the device passes new networks.
//! Parked, a node hears the same few over and over, and if none is weak its weakest frame stays
//! strong however well it hears. So a run counts dwells toward a deaf verdict only while the
//! device moves (`deaf.rs`).
//!
//! **Moving is [`MOVED_M`] or more from any [`MOVED_FROM`] positions kept in the last
//! [`MOVED_WITHIN`]**, a slow walk. Any of them, not the oldest, so a drive round the block that
//! ends where it began still counts. The device counts as moving for up to a minute after it
//! halts, far less than a verdict takes.
//!
//! **Two positions, so one stray fix is not a move.** A reflection or a cold start can put a
//! parked receiver's fix far off for a moment, and its accuracy, worked out from HDOP, does not
//! show it. Were one position enough, a kept stray would read as movement for a whole minute.
//! Positions are kept [`SAMPLE_EVERY`] apart, so one stray among good fixes is kept once. It costs
//! a drive about 5 s at its start.
//!
//! **Some false movement is accepted.** A stray reads as movement while it is the current position,
//! 5 s at most by default ([`crate::position::DEFAULT_MAX_AGE`]). Fixes that stay off for longer
//! are kept twice, and read as movement for up to a minute. A window of a node's counts stays open
//! until it fills, so enough of either in a long parked capture could still judge a healthy node
//! deaf. None has been seen: over six parked captures, 9.5 hours in all, no fix is more than 22 m
//! from the middle one, and none reads as moving. Asking for more positions would miss a slow walk.
//!
//! **Inexact positions must be further apart: by the sum of their accuracies**, when that is over
//! [`MOVED_M`]. A phone's feed takes fixes good to 100 m ([`crate::feed::MAX_ACCURACY_M`]), and a
//! parked phone's two can be off in opposite directions. The sum is not a bound, since a platform
//! is only about 68% sure of the figure it gives. A slow walk on fixes worse than about 35 m can
//! stay under the sum, and then nothing is judged.
//!
//! **Only a live position counts**, from a receiver or a platform's location services. A typed-in
//! one never moves, and falling back to it when a fix is lost would read as a jump. With no
//! position now the device is not moving, as far as anyone knows. Positions from before the gap
//! still count while they are young enough, so a drive out of a short tunnel is moving at its
//! first fix.
//!
//! **Timed by the monotonic clock**, never the wall clock, which a host sets mid-run: a step would
//! age every position at once, or keep an old one young.
//!
//! **Memory is fixed.** Positions are kept [`SAMPLE_EVERY`] apart and dropped past
//! [`MOVED_WITHIN`], so a [`Track`] holds at most 13 however long the capture runs. After a
//! minute of steady fixes the oldest is always about 55 s old or more, so the spacing costs a slow
//! walk little.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::position::{Fix, PositionSource};
use crate::trail::{TrailPoint, distance_m};

/// How far from an earlier position the device must be to count as moving, in meters.
const MOVED_M: f64 = 50.0;

/// How many kept positions the device must be that far from.
const MOVED_FROM: usize = 2;

/// How old those positions may be.
const MOVED_WITHIN: Duration = Duration::from_secs(60);

/// The least time between two kept positions.
const SAMPLE_EVERY: Duration = Duration::from_secs(5);

/// Where the device was, and how surely.
#[derive(Debug, Clone, Copy)]
struct Place {
    point: TrailPoint,
    /// Horizontal accuracy in meters, 0 when unknown.
    accuracy_m: f64,
}

impl Place {
    /// `fix`'s place, or `None` when it has none or is not a live position.
    fn of(fix: &Fix) -> Option<Self> {
        match fix.source {
            PositionSource::Gps | PositionSource::Platform => {}
            PositionSource::Static | PositionSource::None => return None,
        }
        Some(Self {
            point: TrailPoint { lat: fix.lat?, lon: fix.lon? },
            accuracy_m: fix.accuracy.unwrap_or(0.0),
        })
    }

    /// Whether `other` is far enough away to be a move rather than the two positions' errors.
    fn is_moved_from(self, other: Self) -> bool {
        let threshold = MOVED_M.max(self.accuracy_m + other.accuracy_m);
        distance_m(self.point, other.point) >= threshold
    }
}

/// The device's positions over the last [`MOVED_WITHIN`], oldest first.
#[derive(Debug, Clone, Default)]
pub(super) struct Track {
    places: VecDeque<(Instant, Place)>,
}

impl Track {
    /// Keep `fix`, held at `mono`, unless the last kept is under [`SAMPLE_EVERY`] old or `fix` is
    /// not a live position. Drops what is past [`MOVED_WITHIN`] either way.
    pub(super) fn note(&mut self, fix: &Fix, mono: Instant) {
        while self.places.front().is_some_and(|(at, _)| !is_recent(*at, mono)) {
            self.places.pop_front();
        }
        let due = self.places.back().is_none_or(|(at, _)| mono.duration_since(*at) >= SAMPLE_EVERY);
        if due && let Some(place) = Place::of(fix) {
            self.places.push_back((mono, place));
        }
    }

    /// Whether the device, at `fix` as of `mono`, is moving. Judges each kept position's age
    /// itself, since it may be asked well after the last [`Self::note`].
    pub(super) fn moving(&self, fix: &Fix, mono: Instant) -> bool {
        let Some(here) = Place::of(fix) else { return false };
        self.places
            .iter()
            .filter(|(at, place)| is_recent(*at, mono) && here.is_moved_from(*place))
            .take(MOVED_FROM)
            .count()
            == MOVED_FROM
    }
}

/// Whether a position held at `at` still counts at `mono`.
fn is_recent(at: Instant, mono: Instant) -> bool {
    mono.duration_since(at) <= MOVED_WITHIN
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A receiver's position `north_m` meters north of 0, 0, good to `accuracy_m`.
    fn fix(north_m: f64, accuracy_m: Option<f64>) -> Fix {
        Fix {
            lat: Some(north_m / 111_194.93),
            lon: Some(0.0),
            accuracy: accuracy_m,
            source: PositionSource::Gps,
            ..Fix::none()
        }
    }

    /// [`fix`] typed in by the operator.
    fn typed(north_m: f64) -> Fix {
        Fix { source: PositionSource::Static, ..fix(north_m, None) }
    }

    /// A track noting each of `held`, seconds from `start` and meters north, good to `accuracy_m`.
    fn track(held: &[(u64, f64)], accuracy_m: Option<f64>, start: Instant) -> Track {
        let mut track = Track::default();
        for &(at, north_m) in held {
            track.note(&fix(north_m, accuracy_m), start + secs(at));
        }
        track
    }

    fn secs(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    /// Two kept positions at 0, 0, the fewest a move is judged from.
    const TWO: [(u64, f64); 2] = [(0, 0.0), (5, 0.0)];

    #[test]
    fn track_reads_moving_when_device_is_50_m_away() {
        let start = Instant::now();
        let track = track(&TWO, None, start);

        assert!(!track.moving(&fix(49.9, None), start + secs(10)));
        assert!(track.moving(&fix(50.1, None), start + secs(10)));
    }

    #[test]
    fn track_reads_moving_when_platform_places_the_device() {
        let start = Instant::now();
        let platform = |north_m| Fix { source: PositionSource::Platform, ..fix(north_m, None) };
        let mut track = Track::default();
        for (at, north_m) in TWO {
            track.note(&platform(north_m), start + secs(at));
        }

        assert!(track.moving(&platform(60.0), start + secs(10)));
    }

    #[test]
    fn track_reads_moving_when_only_middle_positions_are_far() {
        // Out and back within the minute: both ends of the track are here.
        let start = Instant::now();
        let held = [(0, 0.0), (20, 80.0), (25, 80.0), (45, 0.0)];

        assert!(track(&held, None, start).moving(&fix(0.0, None), start + secs(50)));
    }

    #[test]
    fn track_reads_still_when_one_kept_position_is_a_stray() {
        // Parked for two minutes, with one stray fix kept a minute in, near and far.
        for stray_m in [70.0, 5_000.0] {
            let start = Instant::now();
            let mut track = Track::default();
            for at in 0..=125 {
                let now = start + secs(at);
                let here = fix(if at == 60 { stray_m } else { 0.0 }, None);
                track.note(&here, now);
                // The stray itself reads as a move while it is the current position.
                assert_eq!(track.moving(&here, now), at == 60, "{stray_m} m, at {at} s");
            }
        }
    }

    #[test]
    fn track_reads_moving_when_two_kept_positions_are_far() {
        let start = Instant::now();
        let held = [(0, 0.0), (5, 0.0), (10, 70.0), (15, 70.0)];

        assert!(track(&held, None, start).moving(&fix(0.0, None), start + secs(20)));
    }

    #[test]
    fn track_reads_still_when_a_far_position_is_over_a_minute_old() {
        // No `note` in between, so `moving` ages the positions itself.
        let start = Instant::now();
        let track = track(&TWO, None, start);
        let here = fix(100.0, None);

        assert!(track.moving(&here, start + MOVED_WITHIN), "exactly at the limit");
        // One of the two is left.
        assert!(!track.moving(&here, start + MOVED_WITHIN + Duration::from_millis(1)));
    }

    #[test]
    fn track_reads_still_when_coarse_fixes_wander_within_their_accuracies() {
        // Both can be off, in opposite directions, so the two accuracies add up.
        let start = Instant::now();
        for (then, now, both_m) in [
            (Some(80.0), Some(5.0), 85.0),
            (Some(5.0), Some(80.0), 85.0),
            (Some(80.0), None, 80.0),
            (None, Some(80.0), 80.0),
        ] {
            let track = track(&TWO, then, start);
            for within in [70.0, both_m - 1.0] {
                assert!(!track.moving(&fix(within, now), start + secs(10)), "{then:?} {now:?}");
            }
            assert!(track.moving(&fix(both_m + 1.0, now), start + secs(10)), "{then:?} {now:?}");
        }
    }

    #[test]
    fn track_reads_still_when_two_coarse_fixes_are_off_in_opposite_directions() {
        let start = Instant::now();
        let track = track(&TWO, Some(60.0), start);

        assert!(!track.moving(&fix(90.0, Some(60.0)), start + secs(10)));
        assert!(track.moving(&fix(121.0, Some(60.0)), start + secs(10)));
    }

    #[test]
    fn track_ignores_static_position_when_noted_or_current() {
        let start = Instant::now();

        let mut held = Track::default();
        for (at, north_m) in TWO {
            held.note(&typed(north_m), start + secs(at));
        }
        assert!(held.places.is_empty());
        assert!(!held.moving(&fix(500.0, None), start + secs(10)));

        // A fix lost, and the chain falling back to the typed-in position.
        assert!(!track(&TWO, None, start).moving(&typed(500.0), start + secs(10)));
    }

    #[test]
    fn track_reads_still_when_there_is_no_fix_now() {
        let start = Instant::now();

        assert!(!track(&TWO, None, start).moving(&Fix::none(), start + secs(10)));
    }

    #[test]
    fn track_reads_moving_when_fix_returns_within_a_minute() {
        let start = Instant::now();
        let mut track = track(&TWO, None, start);
        for at in 6..40 {
            track.note(&Fix::none(), start + secs(at));
        }

        assert!(track.moving(&fix(400.0, None), start + secs(40)), "out of the tunnel");
    }

    #[test]
    fn track_holds_at_most_13_positions_when_noted_every_tick() {
        let start = Instant::now();
        let mut track = Track::default();
        let mut most = 0;
        // Ten minutes of the runtime's 250 ms ticks.
        for tick in 0..2_400 {
            track.note(&fix(f64::from(tick), None), start + Duration::from_millis(250) * tick);
            most = most.max(track.places.len());
        }

        assert_eq!(most, 13);
    }
}
