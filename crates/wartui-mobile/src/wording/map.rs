//! The Map tab's wording: the title of the trail shown, the heat legend's steps, and the WDGWars
//! territory overlay's state, age, failures and tapped cell.

use wartui_app::territory::FetchError;
use wartui_core::store::UploadSite;

use super::captures::site_error;

/// The title while the capture shown runs.
pub const RUNNING: &str = "running";

/// The overlay is on and no WDGWars key is set.
pub const TERRITORY_NEEDS_KEY: &str = "a WDGWars key is needed";

/// The camera is zoomed out past where the overlay asks and draws.
pub const TERRITORY_ZOOM_IN: &str = "zoom in to see WDGWars territories";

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
