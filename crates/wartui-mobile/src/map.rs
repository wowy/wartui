//! The Map tab: the trail of one capture, colored by the networks heard along it, and the phone's
//! position on it.
//!
//! **What it shows.** While a scan runs, that capture's trail, growing. With none running, the
//! newest capture this build can read. A Captures row's Map action pins that capture until another
//! is shown or a scan starts. The model calls the map pinned only while the capture shown is not the
//! default, since a return to the default would change nothing. A shown capture that leaves the directory returns the map to the
//! default; the app core checks when the map becomes visible, on a Captures refresh and after a
//! delete.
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
//! automatic requests after a failure or a CANCEL. A front end reads the cells for its view with
//! [`App::territory_cells`](crate::App::territory_cells), outside the task, so a long read never
//! holds up an intent. A tap ([`MapIntent::Tap`]) is read on `app`'s job channel, and the model
//! carries the selected cell, worded. KEEP FOR OFFLINE ([`MapIntent::KeepOffline`]) fetches the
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

use std::path::{Path, PathBuf};

use wartui_app::capture::{CaptureRow, Uploads};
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
    CELL_CAP, DRAW_ZOOM, GridStep, KeepChoice, KeepProgress, KeepRadius, MERGE_ZOOM, MapBounds,
    MapCamera, MapPoint, RefreshAge, SelectedCell, StoredTile, TAP_ZOOM, TerritoryBand,
    TerritoryCells, TerritoryModel, TerritoryPrefs, TerritoryState, TerritoryView, band,
};

/// What the Map tab shows.
#[derive(Debug, Clone, PartialEq)]
pub struct MapModel {
    /// The trail this model describes: [`TrailDelta::epoch`].
    pub epoch: u32,
    /// The file name of the capture shown.
    pub capture: Option<String>,
    /// `running`, or when the capture started: `2026-12-06 09:14`.
    pub title: Option<TextLine>,
    /// A `Show` naming a capture picked it, and it is not the default capture now; false when the
    /// capture shown is the default.
    pub pinned: bool,
    /// The default capture, the one [`MapIntent::Show`] with `None` returns to, is the capture
    /// running.
    pub default_live: bool,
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
    /// Nothing to draw, and why.
    Empty(EmptyWhy),
    /// The capture's first read has not ended, or the map has not been visible since it was shown.
    Loading,
    /// The running capture, positioned or not yet.
    Live,
    /// A finished capture with a positioned Wi-Fi row.
    Saved,
}

/// Why the map has no trail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyWhy {
    /// The directory holds no capture this build can read.
    NoCapture,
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
    /// The keep-for-offline box is on screen, or not. The core wants the phone's location while it
    /// is, so REFRESH has a position to center on.
    KeepShown(bool),
    /// Show the capture with this file name, or with `None` return to the default.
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
    /// KEEP FOR OFFLINE: fetch the territories within this radius of the phone's position, `here`,
    /// whatever the map shows.
    KeepOffline(KeepRadius),
    /// End KEEP FOR OFFLINE. What it stored stays.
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
/// `shown` is the capture shown, `pinned` whether a pin holds it and it is not the default, and
/// `live` whether it is the one running; `default_live` whether
/// any capture runs; `read` is the follower's last word on this epoch, and `loaded` whether a read
/// of the captures directory has ended. `territory` is the overlay's model, and `streets` the
/// streets keep's.
// Each is a separate fact the app core holds; a struct to hold them would only rename them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn model(
    epoch: u32,
    shown: Option<&Path>,
    pinned: bool,
    live: bool,
    default_live: bool,
    read: Option<Outcome>,
    loaded: bool,
    here: Option<Here>,
    territory: TerritoryModel,
    streets: StreetsKeepModel,
) -> MapModel {
    let state = match (shown, read) {
        // No flash of "no captures" before the directory has been read.
        (None, _) if !loaded => TrailState::Loading,
        (None, _) => TrailState::Empty(EmptyWhy::NoCapture),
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
        pinned: pinned && shown.is_some(),
        default_live,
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

/// The capture the map shows when none is pinned: the one `running`, else the newest of `rows`
/// (newest first) this build can read and that `exists`, so a list read before a delete is not
/// trusted.
pub(crate) fn default_capture(
    running: Option<&Path>,
    rows: &[CaptureRow],
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(running) = running {
        return Some(running.to_path_buf());
    }
    rows.iter()
        .find(|row| row.uploads != Uploads::Unreadable && exists(&row.path))
        .map(|row| row.path.clone())
}

#[cfg(test)]
mod tests {
    use wartui_core::feed::{FeedLoss, LocationFix, Pushed};
    use wartui_core::position::DEFAULT_MAX_AGE;

    use super::*;

    /// A capture listed as `stamp`, readable or not.
    fn row(stamp: &str, readable: bool) -> CaptureRow {
        let path = PathBuf::from(format!("captures/wartui-{stamp}.db"));
        let started = wartui_app::capture::started(&path).expect("a dated name");
        let uploads = if readable {
            Uploads::Read { wdgwars: None, wigle: None, test_data: false }
        } else {
            Uploads::Unreadable
        };
        CaptureRow { path, bytes: 4096, started, uploads, exports: Vec::new() }
    }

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
        territory::Overlay::new(false).model(tokio::time::Instant::now(), 0, units)
    }

    /// The streets keep's model, idle.
    fn idle() -> StreetsKeepModel {
        streets::StreetsKeep::new().model(None, crate::settings::Units::default(), 0)
    }

    #[test]
    fn map_model_shows_newest_capture_when_idle() {
        let rows = [row("2026-12-06-09-14-00", true), row("2026-12-05-18-00-00", true)];

        let shown = default_capture(None, &rows, |_| true).expect("a capture");
        let read = Outcome::Read { total_aps: 42, positioned: true };
        let model =
            model(2, Some(&shown), false, false, false, Some(read), true, None, off(), idle());

        assert_eq!(model.capture.as_deref(), Some("wartui-2026-12-06-09-14-00.db"));
        assert_eq!(model.title, Some(TextLine::new("2026-12-06 09:14", Tone::Text)));
        assert_eq!(model.state, TrailState::Saved);
        assert!(!model.pinned);
        assert_eq!(model.total_aps, 42);
        let labels: Vec<&str> = model.legend.iter().map(|step| step.label.as_str()).collect();
        assert_eq!(labels, ["0", "1-9", "10-29", "30-79", "80+"]);
        assert_eq!(model.legend[0].heat, Heat::Zero);
        // A list read before the newest was deleted is not trusted.
        let newest = rows[0].path.clone();
        let rest = default_capture(None, &rows, |path| path != newest);
        assert_eq!(rest, Some(rows[1].path.clone()));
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

        let model =
            model(3, Some(&shown), true, false, false, Some(read), true, None, off(), idle());

        assert_eq!(model.state, TrailState::Empty(EmptyWhy::NoPositionedRow));
        assert!(model.pinned);
    }

    #[test]
    fn map_model_reads_live_when_running_capture_has_no_positioned_row() {
        let shown = PathBuf::from("captures/wartui-2026-12-06-09-14-00.db");
        let read = Outcome::Read { total_aps: 0, positioned: false };

        let model =
            model(4, Some(&shown), false, true, true, Some(read), true, None, off(), idle());

        assert_eq!(model.state, TrailState::Live);
        assert_eq!(model.title, Some(TextLine::new("running", Tone::Ok)));
        // Before its first read ends, it loads.
        let loading =
            super::model(4, Some(&shown), false, true, true, None, true, None, off(), idle());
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
