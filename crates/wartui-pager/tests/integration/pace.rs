//! A Map's redraws paced as its position moves, driven on times given by hand.

use std::time::Duration;

use wartui_app::settings::PagerMapRefresh;
use wartui_core::trail::TrailPoint;
use wartui_pager::map::World;
use wartui_pager::pace::Pace;
use wartui_pager::ui::{MapScreen, Screen, UiState};

const ONE: Duration = PagerMapRefresh::One.interval();
const FOUR: Duration = PagerMapRefresh::Four.interval();

/// The `n`th position of a drive north.
fn position(n: u32) -> World {
    World::of(TrailPoint { lat: 49.0 + f64::from(n) * 0.001, lon: -30.0 })
}

/// A live Map and its pace, stepped as the loop steps them.
struct Drive {
    ui: UiState,
    pace: Pace,
    /// Each frame drawn: when, and the position it shows.
    frames: Vec<(u64, World)>,
}

impl Drive {
    /// A Map that comes up at `now_ms` on the drive's first position.
    fn opened(now_ms: u64) -> Self {
        let ui = UiState::at(Screen::Map(Box::new(MapScreen::live(Some(position(0))))));
        let mut drive = Self { ui, pace: Pace::default(), frames: Vec::new() };
        drive.draw(now_ms);
        drive
    }

    /// Draw the Map as it is.
    fn draw(&mut self, now_ms: u64) {
        let Screen::Map(map) = &self.ui.screen else { panic!("a map") };
        assert_eq!(map.here, Some(map.camera.center), "the camera follows");
        self.frames.push((now_ms, map.camera.center));
        self.pace.drew(now_ms);
    }

    /// The position moves to the drive's `n`th.
    fn moved(&mut self, now_ms: u64, n: u32, every: Duration) {
        self.ui.locate(Some(position(n)));
        if self.pace.moved(now_ms, every) {
            self.draw(now_ms);
        }
    }

    /// The timer: draw what is owed when it is due, and return when that was.
    fn timer(&mut self, every: Duration) -> Option<u64> {
        let due = self.pace.due(every)?;
        self.draw(due);
        Some(due)
    }
}

#[test]
fn pace_draws_one_frame_with_last_position_when_a_burst_lands_inside_an_interval() {
    let mut drive = Drive::opened(1_000);
    for (now_ms, n) in [(1_050, 1), (1_100, 2), (1_180, 3), (1_249, 4)] {
        drive.moved(now_ms, n, FOUR);
    }
    assert_eq!(drive.frames, [(1_000, position(0))], "none inside the interval");
    assert_eq!(drive.timer(FOUR), Some(1_250));
    assert_eq!(drive.frames[1..], [(1_250, position(4))], "one, with the last position");
    assert_eq!(drive.timer(FOUR), None, "and nothing left owed");
}

#[test]
fn pace_draws_an_update_at_the_intervals_end_when_it_lands_inside_one() {
    let mut drive = Drive::opened(1_000);
    drive.moved(1_400, 1, ONE);
    // A later one neither moves the time it is due nor adds a frame.
    assert_eq!(drive.pace.due(ONE), Some(2_000));
    drive.moved(1_900, 2, ONE);
    assert_eq!(drive.timer(ONE), Some(2_000));
    assert_eq!(drive.frames[1..], [(2_000, position(2))]);
}

#[test]
fn pace_draws_an_update_at_once_when_the_interval_has_passed() {
    let mut drive = Drive::opened(1_000);
    drive.moved(1_250, 1, FOUR);
    drive.moved(1_700, 2, FOUR);
    assert_eq!(drive.frames[1..], [(1_250, position(1)), (1_700, position(2))]);
    assert_eq!(drive.timer(FOUR), None);
}

#[test]
fn pace_clears_what_is_owed_and_restarts_the_interval_when_a_press_draws_inside_one() {
    let mut drive = Drive::opened(1_000);
    drive.moved(1_300, 1, ONE);
    // A press asks nothing of the pace, and its frame shows the position owed.
    drive.draw(1_400);
    assert_eq!(drive.frames[1..], [(1_400, position(1))]);
    assert_eq!(drive.pace.due(ONE), None, "paid by the press's frame");
    drive.moved(2_100, 2, ONE);
    assert_eq!(drive.timer(ONE), Some(2_400), "an interval after the press's frame");
}

#[test]
fn pace_follows_the_new_rate_from_the_next_interval_when_the_rate_changes() {
    let mut drive = Drive::opened(1_000);
    drive.moved(1_100, 1, ONE);
    // A quicker rate brings what is owed forward, past or not, and holds from there.
    assert_eq!(drive.timer(FOUR), Some(1_250));
    drive.moved(1_300, 2, FOUR);
    assert_eq!(drive.timer(FOUR), Some(1_500));
    // A slower one holds from the last frame.
    drive.moved(1_750, 3, ONE);
    assert_eq!(drive.timer(ONE), Some(2_500));
    assert_eq!(
        drive.frames[1..],
        [(1_250, position(1)), (1_500, position(2)), (2_500, position(3))]
    );
}

#[test]
fn pace_has_nothing_due_when_nothing_is_owed_or_no_map_is_up() {
    let mut pace = Pace::default();
    assert_eq!(pace.due(FOUR), None, "no Map yet");
    assert!(pace.moved(5, FOUR), "a Map never drawn draws at once");
    pace.drew(5);
    assert_eq!(pace.due(FOUR), None, "drawn, and not moved since");

    assert!(!pace.moved(10, FOUR));
    assert_eq!(pace.due(FOUR), Some(255));
    pace.reset();
    assert_eq!(pace.due(FOUR), None, "the Map is gone");
    assert!(pace.moved(20, FOUR), "the next Map starts afresh");
}
