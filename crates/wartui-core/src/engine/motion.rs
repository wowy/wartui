//! Whether the device is moving, from the last minute of its positions.
//!
//! A node's weakest frame says how well it hears only while the device passes new networks.
//! Parked, a node hears the same few over and over, and if none is weak its weakest frame stays
//! strong however well it hears. So a run counts dwells toward a deaf verdict only while the
//! device moves (`deaf.rs`).
//!
//! **Moving is [`MOVED_M`] or more from any position held in the last [`MOVED_WITHIN`]**, a slow
//! walk. Any position, not the oldest, so a drive round the block that ends where it began still
//! counts. The device counts as moving for up to a minute after it halts, far less than a verdict
//! takes.
//!
//! **A position less sure than [`MOVED_M`] must be left by its own accuracy.** A phone's feed
//! takes fixes good to 100 m ([`crate::feed::MAX_ACCURACY_M`]), and a parked phone's wander within
//! that is not a move. The less sure of the two positions sets the distance. `trail.rs` thins its
//! line on the same idea.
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

/// How old that earlier position may be.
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

    /// Whether `other` is far enough away to be a move rather than either position's error.
    fn is_moved_from(self, other: Self) -> bool {
        let threshold = MOVED_M.max(self.accuracy_m).max(other.accuracy_m);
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
        self.places.iter().any(|(at, place)| is_recent(*at, mono) && here.is_moved_from(*place))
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

    /// A track that held `held` at `start`.
    fn track(held: &Fix, start: Instant) -> Track {
        let mut track = Track::default();
        track.note(held, start);
        track
    }

    fn secs(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    #[test]
    fn track_reads_moving_when_device_is_50_m_away() {
        let start = Instant::now();
        let track = track(&fix(0.0, None), start);

        assert!(!track.moving(&fix(49.9, None), start + secs(10)));
        assert!(track.moving(&fix(50.1, None), start + secs(10)));
    }

    #[test]
    fn track_reads_moving_when_platform_places_the_device() {
        let start = Instant::now();
        let platform = |north_m| Fix { source: PositionSource::Platform, ..fix(north_m, None) };

        assert!(track(&platform(0.0), start).moving(&platform(60.0), start + secs(10)));
    }

    #[test]
    fn track_reads_moving_when_only_a_middle_position_is_far() {
        // Out and back within the minute: both ends of the track are here.
        let start = Instant::now();
        let mut track = Track::default();
        for (at, north_m) in [(0, 0.0), (20, 80.0), (40, 0.0)] {
            track.note(&fix(north_m, None), start + secs(at));
        }

        assert!(track.moving(&fix(0.0, None), start + secs(45)));
    }

    #[test]
    fn track_reads_still_when_far_position_is_over_a_minute_old() {
        // No `note` in between, so `moving` ages the position itself.
        let start = Instant::now();
        let track = track(&fix(0.0, None), start);
        let here = fix(100.0, None);

        assert!(track.moving(&here, start + MOVED_WITHIN), "exactly at the limit");
        assert!(!track.moving(&here, start + MOVED_WITHIN + Duration::from_millis(1)));
    }

    #[test]
    fn track_reads_still_when_coarse_fix_wanders_within_its_accuracy() {
        let start = Instant::now();
        // Whichever of the two is the coarse one.
        for (then, now) in [(Some(80.0), Some(5.0)), (Some(5.0), Some(80.0)), (Some(80.0), None)] {
            let track = track(&fix(0.0, then), start);
            assert!(!track.moving(&fix(70.0, now), start + secs(10)), "{then:?} {now:?}");
            assert!(track.moving(&fix(81.0, now), start + secs(10)), "{then:?} {now:?}");
        }
    }

    #[test]
    fn track_ignores_static_position_when_noted_or_current() {
        let start = Instant::now();

        let held = track(&typed(0.0), start);
        assert!(held.places.is_empty());
        assert!(!held.moving(&fix(500.0, None), start + secs(10)));

        // A fix lost, and the chain falling back to the typed-in position.
        assert!(!track(&fix(0.0, None), start).moving(&typed(500.0), start + secs(10)));
    }

    #[test]
    fn track_reads_still_when_there_is_no_fix_now() {
        let start = Instant::now();

        assert!(!track(&fix(0.0, None), start).moving(&Fix::none(), start + secs(10)));
    }

    #[test]
    fn track_reads_moving_when_fix_returns_within_a_minute() {
        let start = Instant::now();
        let mut track = track(&fix(0.0, None), start);
        for at in 1..40 {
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
