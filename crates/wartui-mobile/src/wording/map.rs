//! The Map tab's wording: the title of the trail shown, the heat legend's steps, and the WDGWars
//! territory overlay's state, age, failures, tapped cell, KEEP FOR OFFLINE and what is stored.

use wartui_app::territory::FetchError;
use wartui_core::feed::FeedLoss;
use wartui_core::store::UploadSite;

use super::captures::site_error;
use super::{feed_loss, thousands};
use crate::map::KeepRadius;
use crate::settings::Distance;

/// The title while the capture shown runs.
pub const RUNNING: &str = "running";

/// The overlay is on and no WDGWars key is set.
pub const TERRITORY_NEEDS_KEY: &str = "a WDGWars key is needed";

/// The camera is zoomed out past where the overlay asks and draws.
pub const TERRITORY_ZOOM_IN: &str = "zoom in to see WDGWars territories";

/// The view holds more territory cells than a read returns.
pub const TERRITORY_TOO_MANY: &str = "too many WDGWars territories in view: zoom in";

/// A fetch runs, or is about to.
pub const TERRITORY_FETCHING: &str = "fetching WDGWars territories";

/// A tile in view was never stored, and nothing can ask for it now.
pub const TERRITORY_PART_MISSING: &str = "no WDGWars territory data for part of the view";

/// A fetch's job panicked.
pub const TERRITORY_STOPPED: &str = "fetching WDGWars territories stopped unexpectedly";

/// A heat step's networks, from `from` to below `below`: `0`, `1-9`, `80+` with no bound above.
#[must_use]
pub fn heat_range(from: u32, below: Option<u32>) -> String {
    match below {
        None => format!("{from}+"),
        Some(below) if below <= from.saturating_add(1) => from.to_string(),
        Some(below) => format!("{from}-{}", below - 1),
    }
}

/// How old territory data fetched `secs` ago is: `under a minute old`, `12 min old`, `3 h old`,
/// `2 d old`. A negative age, from a clock that moved back, reads as under a minute.
#[must_use]
pub fn territory_age(secs: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    if secs < MINUTE {
        "under a minute old".to_owned()
    } else if secs < HOUR {
        format!("{} min old", secs / MINUTE)
    } else if secs < DAY {
        format!("{} h old", secs / HOUR)
    } else {
        format!("{} d old", secs / DAY)
    }
}

/// A territory cell's access points, as the site credits them: `1 AP`, `12 APs`.
#[must_use]
pub fn territory_aps(count: u32) -> String {
    if count == 1 { "1 AP".to_owned() } else { format!("{count} APs") }
}

/// Why a territory fetch stored nothing. The line holds no error's text; the fetch job logs the
/// whole error at `warn`.
#[must_use]
pub fn territory_failed(error: &FetchError) -> String {
    match error {
        FetchError::Site(error) => site_error(UploadSite::Wdgwars, error),
        FetchError::Answer(_) => "WDGWars sent territories wartui cannot read".to_owned(),
        FetchError::Store(_) => "the WDGWars territory data could not be saved".to_owned(),
        FetchError::Canceled => "the WDGWars territory fetch was canceled".to_owned(),
        FetchError::RegionTooLarge => {
            "the view asks WDGWars for too many territories at once".to_owned()
        }
    }
}

/// A keep waits for a view's fetch, or plans.
pub const KEEP_STARTING: &str = "starting";

/// A keep was canceled. What landed before stays.
pub const KEEP_CANCELED: &str = "refreshing the territories for offline use was canceled";

/// A keep waits for a position to center it on.
pub const KEEP_LOCATING: &str = "waiting for a position";

/// A keep found no position to center it on within `territory::KEEP_LOCATE_FOR`, which a test
/// holds to the minutes this names.
pub const KEEP_NO_POSITION: &str =
    "no position within 2 minutes to refresh the territories around; try again under open sky";

/// A keep waiting for a position, and why the phone's location gives none, when it says:
/// `waiting for a position: the phone's location is off`.
#[must_use]
pub fn keep_locating(loss: Option<FeedLoss>) -> String {
    match loss {
        None => KEEP_LOCATING.to_owned(),
        Some(loss) => format!("{KEEP_LOCATING}: {}", feed_loss(loss)),
    }
}

/// One of KEEP FOR OFFLINE's radii: `50 mi` with feet, `80 km` with meters.
#[must_use]
pub fn keep_radius(radius: KeepRadius, distance: Distance) -> String {
    let unit = match distance {
        Distance::Feet => "mi",
        Distance::Meters => "km",
    };
    format!("{} {unit}", radius.whole(distance))
}

/// A keep's progress: on request `on` of `of`, `2 of 5`.
#[must_use]
pub fn keep_progress(on: u32, of: u32) -> String {
    format!("{on} of {of}")
}

/// A keep that ended with the circle's tiles holding `cells`, within `radius`, the radius worded:
/// `refreshed 12,345 cells within 80 km`, as the keep-for-offline box's REFRESH reads it.
#[must_use]
pub fn keep_kept(cells: u32, radius: &str) -> String {
    format!("refreshed {} within {radius}", cells_worded(cells))
}

/// What the phone holds: `cells` and how long ago its oldest tile was fetched,
/// `12,345 cells stored, the oldest 3 h old`. With no tile, `oldest_secs` is `None`.
#[must_use]
pub fn territory_stored(cells: u32, oldest_secs: Option<i64>) -> String {
    match oldest_secs {
        None => "no WDGWars territories stored".to_owned(),
        Some(secs) => {
            format!("{} stored, the oldest {}", cells_worded(cells), territory_age(secs))
        }
    }
}

/// `1 cell`, `12,345 cells`.
fn cells_worded(cells: u32) -> String {
    if cells == 1 { "1 cell".to_owned() } else { format!("{} cells", thousands(u64::from(cells))) }
}
