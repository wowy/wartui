//! The Map tab's wording: the title of the trail shown, the heat legend's steps, the WDGWars
//! territory overlay's state, age, failures, tapped cell, SAVE FOR OFFLINE and what is stored, and
//! keeping the streets for offline use, with the areas kept.

use wartui_app::openfreemap::{Placement, Why, distance_m};
use wartui_app::territory::FetchError;
use wartui_core::feed::FeedLoss;
use wartui_core::store::UploadSite;

use super::captures::site_error;
use super::{feed_loss, thousands};
use crate::host::Host;
use crate::map::{KeepRadius, STREETS_AREAS, STREETS_BYTE_CAP, StreetsHeld};
use crate::settings::Distance;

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
pub fn territory_failed(error: &FetchError, host: Host) -> String {
    match error {
        FetchError::Site(error) => site_error(UploadSite::Wdgwars, error, host),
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
pub const KEEP_CANCELED: &str = "the territory download was canceled";

/// A keep waits for a position to center it on.
pub const KEEP_LOCATING: &str = "waiting for a position";

/// A keep found no position to center it on within `locate::KEEP_LOCATE_FOR`, which a test holds
/// to the minutes this names.
pub const KEEP_NO_POSITION: &str = "no position found within 2 minutes, so no territories were \
                                    downloaded; try again under open sky";

/// A keep waiting for a position, and why the phone's location gives none, when it says:
/// `waiting for a position: the phone's location is off`.
#[must_use]
pub fn keep_locating(loss: Option<FeedLoss>, host: Host) -> String {
    match loss {
        None => KEEP_LOCATING.to_owned(),
        Some(loss) => format!("{KEEP_LOCATING}: {}", feed_loss(loss, host)),
    }
}

/// One of SAVE FOR OFFLINE's radii: `50 mi` with feet, `80 km` with meters.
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
/// `refreshed 12,345 cells within 80 km`, as the save-for-offline box's REFRESH reads it.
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

/// A streets radius's size, before the phone has a position to plan around.
#[must_use]
pub fn streets_size_later(host: Host) -> String {
    format!("the size shows once the {} has a position", host.noun())
}

/// Keeping the streets was canceled.
pub const STREETS_CANCELED: &str = "the street download was canceled";

/// A streets keep found no position to center it on within `locate::KEEP_LOCATE_FOR`, which a
/// test holds to the minutes this names.
pub const STREETS_NO_POSITION: &str =
    "no position found within 2 minutes, so no streets were downloaded; try again under open sky";

/// The phone's download of the streets could not fetch them.
#[must_use]
pub fn streets_unfetched(host: Host) -> String {
    format!(
        "the streets could not be fetched; check the {}'s connection and try again",
        host.noun()
    )
}

/// The phone's download of the streets could not save them.
#[must_use]
pub fn streets_unsaved(host: Host) -> String {
    format!("the streets could not be saved on the {}; free some space and try again", host.noun())
}

/// What keeping the streets within a radius takes: `to zoom 13, 2,475 tiles, up to 50 MB`.
#[must_use]
pub fn streets_estimate(top_zoom: u8, tiles: u32) -> String {
    format!("to zoom {top_zoom}, {}, up to {}", tiles_worded(tiles), byte_cap())
}

/// A streets keep's progress: `1,200 of 2,475 tiles, 18.3 MB`.
#[must_use]
pub fn streets_progress(tiles: u32, of: u32, bytes: u64) -> String {
    format!("{} of {}, {}", thousands(u64::from(tiles)), tiles_worded(of), megabytes(bytes))
}

/// A streets keep that kept every tile planned, within `radius`, the radius worded:
/// `saved 2,475 street tiles to zoom 13 within 50 mi`.
#[must_use]
pub fn streets_kept(tiles: u32, top_zoom: u8, radius: &str) -> String {
    let street = if tiles == 1 { "street tile" } else { "street tiles" };
    format!("saved {} {street} to zoom {top_zoom} within {radius}", thousands(u64::from(tiles)))
}

/// A streets keep that stopped at the byte cap with `kept` of the `of` tiles planned. MapLibre
/// fetches each zoom in turn, row by row, so the keep holds the lower zooms and part of the top
/// one, and which part the core does not know: `stopped at 50 MB with 1,900 of 2,475 street tiles
/// saved; part of the area may show less detail`.
#[must_use]
pub fn streets_capped(kept: u32, of: u32) -> String {
    let street = if of == 1 { "street tile" } else { "street tiles" };
    format!(
        "stopped at {} with {} of {} {street} saved; part of the area may show less detail",
        byte_cap(),
        thousands(u64::from(kept)),
        thousands(u64::from(of)),
    )
}

/// The areas the phone holds, together: `3 of 5 offline areas saved, 112.4 MB`.
#[must_use]
pub fn streets_total(areas: usize, bytes: u64) -> String {
    format!("{areas} of {STREETS_AREAS} offline areas saved, {}", megabytes(bytes))
}

/// A keep around the phone adds an area.
pub const STREETS_ADDS: &str = "saving here adds an area";

/// What a keep around the phone does to the areas `held`, as `placed` says, at `unix_now`: `saving
/// here adds an area`, `saving here replaces the area saved 3 days ago`, or `5 areas saved; saving
/// here replaces the oldest, saved 12 days ago`.
#[must_use]
pub fn streets_next(placed: Placement, held: &[StreetsHeld], unix_now: i64) -> String {
    let age_of = |id: u64| {
        let area = held.iter().find(|held| held.id == id);
        area.map_or_else(String::new, |area| kept_ago(unix_now - area.kept_unix))
    };
    match placed {
        Placement::Add => STREETS_ADDS.to_owned(),
        Placement::Replace { id, why: Why::Near } => {
            format!("saving here replaces the area {}", age_of(id))
        }
        Placement::Replace { id, why: Why::Oldest } => {
            format!("{} areas saved; saving here replaces the oldest, {}", held.len(), age_of(id))
        }
    }
}

/// One area the phone holds, at `unix_now`, measured from `here` in `distance`'s units: `saved 3
/// days ago, 50 mi, 2,475 tiles to zoom 13, 31.2 MB, here`, with fewer than planned `1,200 of
/// 2,475 tiles`, `..., 120 mi away` when a keep here would not replace it, and with no position no
/// place at all. On screen only: the distance says where the area lies.
#[must_use]
pub fn streets_area(
    held: &StreetsHeld,
    here: Option<(f64, f64)>,
    distance: Distance,
    unix_now: i64,
) -> String {
    let (unit, per) = match distance {
        Distance::Feet => ("mi", 1_609.344),
        Distance::Meters => ("km", 1_000.0),
    };
    // Whole units: a radius of 50 mi is 80,467 m, and reads back as 50.
    let whole = |meters: f64| format!("{} {unit}", thousands((meters / per).round() as u64));
    let tiles = if held.tiles >= held.of {
        tiles_worded(held.tiles)
    } else {
        format!("{} of {}", thousands(u64::from(held.tiles)), tiles_worded(held.of))
    };
    let mut line = format!(
        "{}, {}, {tiles} to zoom {}, {}",
        kept_ago(unix_now - held.kept_unix),
        whole(held.meters),
        held.top_zoom,
        megabytes(held.bytes)
    );
    if let Some((lat, lon)) = here {
        let away = distance_m(lat, lon, held.lat, held.lon);
        if away <= held.meters / 4.0 {
            line.push_str(", here");
        } else {
            line.push_str(&format!(", {} away", whole(away)));
        }
    }
    line
}

/// How long ago an area was kept, `secs` before now: `saved under an hour ago`, `saved 5 hours
/// ago`, `saved 3 days ago`. A negative age, from a clock that moved back, reads as under an hour.
#[must_use]
pub fn kept_ago(secs: i64) -> String {
    let hours = secs.max(0) / 3_600;
    match hours {
        0 => "saved under an hour ago".to_owned(),
        1 => "saved 1 hour ago".to_owned(),
        2..48 => format!("saved {hours} hours ago"),
        _ => format!("saved {} days ago", hours / 24),
    }
}

/// `1 tile`, `2,475 tiles`.
fn tiles_worded(tiles: u32) -> String {
    if tiles == 1 { "1 tile".to_owned() } else { format!("{} tiles", thousands(u64::from(tiles))) }
}

/// `bytes` in decimal megabytes to one place: `18.3 MB`.
fn megabytes(bytes: u64) -> String {
    // Exact to a byte below 2^53, far past any phone's storage.
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// The byte cap in whole decimal megabytes: `50 MB`.
fn byte_cap() -> String {
    format!("{} MB", STREETS_BYTE_CAP / 1_000_000)
}
