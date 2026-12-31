//! The Map tab: the trail of one capture, colored by the networks heard along it, and the phone's
//! position on it.
//!
//! **What it shows.** The live map is the default: the running capture's trail, growing, or with no
//! scan running, no capture and only `here`. The tab answers "where am I", and a saved capture may
//! lie far from there, so one is shown only when a Captures row's Map action picks it. A scan that
//! starts is shown in its place. One that stops while shown stays, read once more as saved, since
//! the operator is still looking at it. The model calls the map pinned while the capture shown is
//! not the running one, which is when a return to the live map would change something. A shown
//! capture that leaves the directory returns the map to the default; the app core checks when the
//! map becomes visible, on a Captures refresh and after a delete.
//!
//! **The follower** is `wartui_app::follow`, which the Pager's map shares: one task that reads the
//! capture shown while the map is visible, through a connection per read, and publishes the trail
//! on its own stream, [`App::next_trail`](crate::App::next_trail), not in the model: a model
//! published four times a second must not carry two thousand segments. Its `//!` holds the rules
//! for reads, retries, epochs and revisions. [`MapModel::epoch`] carries the epoch, since the
//! model and the trail arrive on separate streams; it moves whenever [`MapModel::capture`] changes,
//! to `None` included.
//!
//! **`here`** is the position the watch or the capture places rows at, so the dot moves with no
//! scan running. With no device, it is the phone's latest fix, only while the feed holds a fix run:
//! `FixFeed::latest` keeps the last fix however old.
//!
//! **The WDGWars territory overlay** ([`territory`]) rides the model as [`TerritoryModel`]: its
//! state, worded, how old the view's data is, and a revision that moves on each commit. It asks
//! the site only while the map is visible, the overlay on, a key set and the camera close enough;
//! it waits for the camera to rest, runs one fetch at a time on `app`'s job channel, and holds
//! automatic requests after a failure or a CANCEL. A front end's map draws it from vector tiles it
//! asks for with [`App::territory_tile`](crate::App::territory_tile), outside the task, so a long
//! read never holds up an intent. A tap ([`MapIntent::Tap`]) is read on `app`'s job channel, and the model
//! carries the selected cell, worded. SAVE FOR OFFLINE ([`MapIntent::KeepOffline`]) fetches the
//! territories around `here` in the same slot, whatever the map shows, and the model carries its
//! radii, progress, how it ended and what the phone holds. The model wants the phone's location
//! while the box is on screen ([`MapIntent::KeepShown`]), since with no device `here` is the
//! phone's fix. `territory`'s `//!` gives each rule's reason.
//!
//! **Keeping the streets for offline use** ([`streets`]) rides the model as [`StreetsKeepModel`],
//! apart from the territories: the core plans the box and the zooms within OpenFreeMap's limits,
//! and the phone runs MapLibre's download from the order the model carries, reporting its progress
//! and its end as intents. It shares only the wait for a position with the territories' keep
//! ([`locate`]). `streets`' `//!` gives each rule's reason.

use std::path::Path;

pub(crate) use wartui_app::follow::{FIRST_EPOCH, Follow, Outcome, Report, Trail, follow};
pub use wartui_app::follow::{READ_EVERY, TrailDelta};
use wartui_app::view::PositionView;
use wartui_core::feed::FixFeed;
use wartui_core::trail::{self, Heat, TrailRules};

use crate::model::{TextLine, Tone};
use crate::wording::captures::{capture_date, file_name};
use crate::wording::map as words;

pub(crate) mod locate;
pub(crate) mod streets;
pub(crate) mod territory;

pub use streets::{
    STREETS_AREAS, STREETS_BYTE_CAP, STREETS_PARALLEL, STREETS_TILE_CAP, STREETS_TOP_ZOOM,
    StreetsArea, StreetsChoice, StreetsEnd, StreetsFault, StreetsHeld, StreetsKeepModel,
    StreetsOrder, StreetsPlan,
};
pub use territory::{
    CELLS_LAYER, COLOR_PROPERTY, DRAW_ZOOM, GRID_LAYER, KeepChoice, KeepProgress, KeepRadius,
    MERGE_ZOOM, MapCamera, MapPoint, RefreshAge, SelectedCell, TAP_ZOOM, TILE_MAX_ZOOM,
    TerritoryModel, TerritoryPrefs, TerritoryState,
};

/// What the Map tab shows.
#[derive(Debug, Clone, PartialEq)]
pub struct MapModel {
    /// The trail this model describes: [`TrailDelta::epoch`].
    pub epoch: u32,
    /// The file name of the capture shown, or `None` when the map shows only [`here`](Self::here).
    pub capture: Option<String>,
    /// `running`, or when the capture started: `2026-12-06 09:14`.
    pub title: Option<TextLine>,
    /// The capture shown is not the running one, so [`MapIntent::Show`] with `None` would change
    /// the map; false when no capture is shown.
    pub pinned: bool,
    /// The position now.
    pub here: Option<Here>,
    /// Distinct Wi-Fi networks the trail has placed, estimated. The phone draws the `~`.
    pub total_aps: u64,
    /// Five steps, [`Heat::Zero`] first.
    pub legend: Vec<HeatStep>,
    /// Where the trail stands.
    pub state: TrailState,
    /// The WDGWars territory overlay.
    pub territory: TerritoryModel,
    /// Keeping the streets for offline use.
    pub streets: StreetsKeepModel,
}

/// Where the phone is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Here {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lon: f64,
    /// The fix's reported horizontal accuracy, in meters, when its source gives one.
    pub accuracy_m: Option<f64>,
}

/// One step of the heat legend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeatStep {
    /// The bucket.
    pub heat: Heat,
    /// The networks a segment heard to fall in it: `1-9`, `80+`.
    pub label: String,
}

/// Where the trail shown stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrailState {
    /// No capture is shown: the map shows only `here`.
    Position,
    /// The capture shown has nothing to draw, and why.
    Empty(EmptyWhy),
    /// The capture's first read has not ended, or the map has not been visible since it was shown.
    Loading,
    /// The running capture, positioned or not yet.
    Live,
    /// A finished capture with a positioned Wi-Fi row.
    Saved,
}

/// Why the capture shown has no trail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyWhy {
    /// The saved capture has no positioned Wi-Fi row. The trail skips Bluetooth.
    NoPositionedRow,
    /// The capture could not be opened: another build's schema, or a file damaged or changed since
    /// it was listed.
    Unreadable,
}

/// What the Map tab asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum MapIntent {
    /// The map is on screen, or not. The trail is read, and territories asked for, only while it
    /// is.
    Visible(bool),
    /// The save-for-offline box is on screen, or not. The core wants the phone's location while it
    /// is, so REFRESH has a position to center on.
    KeepShown(bool),
    /// Show the capture with this file name, or with `None` return to the live map: the running
    /// capture, or no capture when none runs.
    Show { capture: Option<String> },
    /// The territory overlay's preferences, which the phone keeps: sent at start and on each
    /// change.
    Territories(TerritoryPrefs),
    /// The camera came to rest.
    Camera(MapCamera),
    /// End a running territory fetch.
    CancelTerritories,
    /// The operator tapped the map here: select the held cell there, or clear the selection.
    Tap(MapPoint),
    /// SAVE FOR OFFLINE: fetch the territories within this radius of the phone's position, `here`,
    /// whatever the map shows.
    KeepOffline(KeepRadius),
    /// End SAVE FOR OFFLINE. What it stored stays.
    CancelKeepOffline,
    /// The phone's switch for the streets on the map: sent at start and on each change. Off ends a
    /// streets keep.
    Streets(bool),
    /// Keep the streets within this radius of the phone's position, `here`, for offline use.
    KeepStreets(KeepRadius),
    /// End keeping the streets: the order leaves the model.
    CancelKeepStreets,
    /// The streets' keep is on screen, or not. The core wants the phone's location while it is,
    /// so a keep has a position to center on.
    StreetsKeepShown(bool),
    /// The phone's download of order `id` has kept `tiles` tiles and `bytes` bytes.
    StreetsProgress {
        /// The order's id.
        id: u64,
        /// The tiles kept.
        tiles: u32,
        /// The bytes kept.
        bytes: u64,
    },
    /// The phone's download of order `id` ended.
    StreetsEnded {
        /// The order's id.
        id: u64,
        /// How it ended.
        end: StreetsEnd,
    },
    /// Every area the phone holds of the streets kept, in any order: none for nothing.
    StreetsHeld(Vec<StreetsHeld>),
}

/// The Map tab's model.
///
/// `shown` is the capture shown, `live` whether it is the one running, and `read` the follower's
/// last word on this epoch. `territory` is the overlay's model, and `streets` the streets keep's.
pub(crate) fn model(
    epoch: u32,
    shown: Option<&Path>,
    live: bool,
    read: Option<Outcome>,
    here: Option<Here>,
    territory: TerritoryModel,
    streets: StreetsKeepModel,
) -> MapModel {
    let state = match (shown, read) {
        (None, _) => TrailState::Position,
        (Some(_), None) => TrailState::Loading,
        (Some(_), Some(Outcome::Unreadable)) => TrailState::Empty(EmptyWhy::Unreadable),
        (Some(_), Some(Outcome::Read { .. })) if live => TrailState::Live,
        (Some(_), Some(Outcome::Read { positioned: true, .. })) => TrailState::Saved,
        (Some(_), Some(Outcome::Read { positioned: false, .. })) => {
            TrailState::Empty(EmptyWhy::NoPositionedRow)
        }
    };
    let total_aps = match read {
        Some(Outcome::Read { total_aps, .. }) => total_aps,
        Some(Outcome::Unreadable) | None => 0,
    };
    let title = shown.map(|path| {
        if live {
            TextLine::new(words::RUNNING, Tone::Ok)
        } else {
            TextLine::new(capture_date(path), Tone::Text)
        }
    });
    MapModel {
        epoch,
        capture: shown.map(file_name),
        title,
        pinned: shown.is_some() && !live,
        here,
        total_aps,
        legend: legend(&TrailRules::default()),
        state,
        territory,
        streets,
    }
}

/// The legend's five steps under `rules`: `Zero` from 0, then each bound to the next.
fn legend(rules: &TrailRules) -> Vec<HeatStep> {
    let [few, several, many, dense] = trail::legend(rules);
    let steps = [
        (Heat::Zero, 0),
        (Heat::Few, few),
        (Heat::Several, several),
        (Heat::Many, many),
        (Heat::Dense, dense),
    ];
    steps
        .iter()
        .enumerate()
        .map(|(i, &(heat, from))| {
            let below = steps.get(i + 1).map(|&(_, next)| next);
            HeatStep { heat, label: words::heat_range(from, below) }
        })
        .collect()
}

/// Where the phone is: the position the watch or the capture places rows at, when one is held,
/// else the feed's latest fix while it holds a fix run as of `now_ms`.
pub(crate) fn here(
    position: Option<&PositionView>,
    feed: Option<&FixFeed>,
    now_ms: i64,
) -> Option<Here> {
    match position {
        Some(position) => {
            Some(Here { lat: position.lat?, lon: position.lon?, accuracy_m: position.accuracy_m })
        }
        None => {
            let feed = feed?;
            feed.fix_run(now_ms)?;
            let fix = feed.latest()?;
            Some(Here { lat: fix.lat?, lon: fix.lon?, accuracy_m: fix.accuracy })
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use wartui_core::feed::{FeedLoss, LocationFix, Pushed};
    use wartui_core::position::DEFAULT_MAX_AGE;

    use super::*;
    use crate::host::Host;

    /// A feed holding a fix near 0° N 0° E, taken at `at_ms`.
    fn feed_with_fix(at_ms: i64) -> FixFeed {
        let feed = FixFeed::new(DEFAULT_MAX_AGE);
        let fix = LocationFix {
            lat: 0.0012,
            lon: 0.0034,
            alt_msl: None,
            accuracy_m: Some(4.0),
            at_ms,
            mock: false,
        };
        assert_eq!(feed.push(fix, at_ms), Pushed::Taken);
        feed
    }

    const NOW_MS: i64 = 1_777_642_477_000;

    /// The territory overlay's model, off.
    fn off() -> TerritoryModel {
        let units = crate::settings::Units::default();
        territory::Overlay::new(false, Host::ANDROID_PHONE).model(
            tokio::time::Instant::now(),
            0,
            units,
        )
    }

    /// The streets keep's model, idle.
    fn idle() -> StreetsKeepModel {
        streets::StreetsKeep::new(Host::ANDROID_PHONE).model(
            None,
            crate::settings::Units::default(),
            0,
        )
    }

    #[test]
    fn map_model_shows_position_when_no_capture_is_shown() {
        let here = Here { lat: 0.0012, lon: 0.0034, accuracy_m: Some(4.0) };

        let model = model(1, None, false, None, Some(here), off(), idle());

        assert_eq!(model.state, TrailState::Position);
        assert_eq!((model.capture, model.title), (None, None));
        assert!(!model.pinned);
        assert_eq!(model.total_aps, 0);
        assert_eq!(model.here, Some(here));
    }

    #[test]
    fn map_model_describes_saved_capture_when_one_is_shown() {
        let shown = PathBuf::from("captures/wartui-2026-12-06-09-14-00.db");
        let read = Outcome::Read { total_aps: 42, positioned: true };

        let model = model(2, Some(&shown), false, Some(read), None, off(), idle());

        assert_eq!(model.capture.as_deref(), Some("wartui-2026-12-06-09-14-00.db"));
        assert_eq!(model.title, Some(TextLine::new("2026-12-06 09:14", Tone::Text)));
        assert_eq!(model.state, TrailState::Saved);
        assert!(model.pinned);
        assert_eq!(model.total_aps, 42);
        let labels: Vec<&str> = model.legend.iter().map(|step| step.label.as_str()).collect();
        assert_eq!(labels, ["0", "1-9", "10-29", "30-79", "80+"]);
        assert_eq!(model.legend[0].heat, Heat::Zero);
    }

    #[test]
    fn map_model_gives_here_when_phone_holds_a_fix() {
        let feed = feed_with_fix(NOW_MS);

        let here = here(None, Some(&feed), NOW_MS + 500);

        assert_eq!(here, Some(Here { lat: 0.0012, lon: 0.0034, accuracy_m: Some(4.0) }));
    }

    #[test]
    fn map_model_says_why_when_saved_capture_has_no_positioned_row() {
        let shown = PathBuf::from("captures/wartui-2026-12-06-09-14-00.db");
        let read = Outcome::Read { total_aps: 0, positioned: false };

        let model = model(3, Some(&shown), false, Some(read), None, off(), idle());

        assert_eq!(model.state, TrailState::Empty(EmptyWhy::NoPositionedRow));
        assert!(model.pinned);
    }

    #[test]
    fn map_model_reads_live_when_running_capture_has_no_positioned_row() {
        let shown = PathBuf::from("captures/wartui-2026-12-06-09-14-00.db");
        let read = Outcome::Read { total_aps: 0, positioned: false };

        let model = model(4, Some(&shown), true, Some(read), None, off(), idle());

        assert_eq!(model.state, TrailState::Live);
        assert_eq!(model.title, Some(TextLine::new("running", Tone::Ok)));
        assert!(!model.pinned);
        // Before its first read ends, it loads.
        let loading = super::model(4, Some(&shown), true, None, None, off(), idle());
        assert_eq!(loading.state, TrailState::Loading);
    }

    #[test]
    fn map_model_gives_no_here_when_the_feed_holds_no_fix_run() {
        let feed = feed_with_fix(NOW_MS);

        // The fix is held, and a minute old: no run.
        assert!(feed.latest().is_some());
        assert_eq!(here(None, Some(&feed), NOW_MS + 60_000), None);
        // A loss ends the run at once.
        feed.lost(FeedLoss::Disabled);
        assert_eq!(here(None, Some(&feed), NOW_MS + 500), None);
        assert_eq!(here(None, None, NOW_MS), None);
    }
}
