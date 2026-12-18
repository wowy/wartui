//! WDGWars' territories near the map: one region fetched at a time, imported as it arrives into
//! `wartui_core`'s territory database, and the plan for which region a map view asks for next.
//!
//! The site's endpoint takes a box, so wartui asks only for what a map view needs, and keeps its
//! load on the site small. The world is cut into 1° tiles on whole degrees, and a request is a
//! [`Region`] of whole tiles, at most [`MAX_SIDE`] a side. Whole tiles let the database replace
//! exactly what a request covered, keep when each tile was fetched, and age each one alone. The
//! side cap holds a request under what the site's own map asks for at its widest.
//!
//! A map view larger than one region, or across the antimeridian, takes several requests. The
//! caller plans again after each commit ([`next_request`]), and each plan holds at least one due
//! tile, so plan, fetch and plan again always ends. The trim after a commit cannot undo it: the
//! caller passes the view's regions as `keep`, so a commit never evicts a tile of the view being
//! filled. Nothing is asked below [`MIN_ZOOM`], where the site sends no cells.
//!
//! KEEP FOR OFFLINE asks for the tiles around the phone rather than a view's ([`KeepPlan`]): every
//! tile that meets a circle and is past one grid rebuild, whatever the map shows. It plans once and
//! fetches its regions in sequence, each passing the whole circle as `keep`, so the trim after a
//! later request never evicts what an earlier one stored. It fills the same cache as a view: a
//! tile is a tile, and past the cap the tiles fetched longest ago go first, whoever fetched them.
//!
//! The body is streamed, compressed or not, from the decoder into the import, one cell at a time:
//! an answer is never held whole, so memory stays flat however many cells it carries. Nothing
//! counts the cells. The database stores only the cells the region owns, one per corner, on the
//! grid, with a listed gang, which bounds what one region holds; a cap on the decoded bytes bounds
//! the transaction; and a trim after each commit keeps the file to [`MAX_STORED_CELLS`] beyond
//! what the kept view holds.
//! Any failure before the commit rolls the import back, and the region keeps what it held.
//!
//! The request always sends `zoom=8`: the site answers cells rather than hulls from zoom 6 up, and
//! 8 is the zoom the endpoint was measured at. The map's own zoom decides only whether to ask.
//!
//! A request's query names where the map looks, and so where the operator is. An operator
//! attaches errors and logs to a bug report, so an error names the URL without its query and a
//! redirect's location without its query. A refusal's reason is the site's own words, quoted as
//! the site wrote them. Nothing here logs or prints the key or a request's head.
//!
//! `ureq` itself writes a request's path and query to its `log` lines once `trace` is on for any
//! target. The phone and the Pager fetch territories. The phone's log bridges no `log`
//! (`wartui-ffi`'s `log`). The Pager's log file does, and `wartui_desktop::log` caps the `ureq`
//! target at `info` in every desktop log file, so no box reaches a log. A cap at `debug` does not
//! hide the query: with `trace` on anywhere, `ureq` puts it in a `debug` line.
//!
//! A front end's job runs one [`step`] at a time ([`fetch_next`]): read the view's stored tiles,
//! plan, fetch. The timing beside it is shared too: a failure holds the next request for
//! [`FAILED_HOLD`], a view with nothing due is planned again in [`REPLAN_EVERY`], and a tile is
//! due at [`REFRESH_AGE`] unless the front end lets the operator set another.

mod answer;
mod keep;
mod plan;
pub mod step;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use wartui_core::territory::{Region, Territories, TerritoryError};

pub use keep::{EARTH_RADIUS_M, KeepPlan};
pub use plan::{due, next_request};
pub use step::{
    KeepAsk, KeepOutcome, KeepReport, Step, Stored, fetch_next, keep, keep_requests, open_writer,
    read_stored, stored_in,
};

use crate::http::{SiteError, agent, wdgwars_status};

/// The lowest map zoom that asks: the site sends cells only from zoom 6 up.
pub const MIN_ZOOM: f64 = 6.0;

/// A request's largest side, in tiles: under the about 21° × 10° the site's own map asks for at
/// zoom 6 on a desktop.
pub const MAX_SIDE: i16 = 8;

/// The most cells the database keeps beyond the map view being filled: every cell of the largest
/// request on the site's 0.02° grid, about 4.5 MiB.
pub const MAX_STORED_CELLS: u32 = 160_000;

/// How often the site rebuilds its grid: the soonest a pre-fetch asks again.
pub const GRID_REBUILD: Duration = Duration::from_secs(5 * 60);

/// How long a failed fetch holds a view's automatic requests, so a site that is down, or a network
/// that is gone, is not asked again on every pan.
pub const FAILED_HOLD: Duration = Duration::from_secs(60);

/// How often a view with nothing due is planned again, as its tiles age.
pub const REPLAN_EVERY: Duration = Duration::from_secs(60);

/// How old a stored tile grows before a view asks for it again, where the operator sets no other
/// age: the phone's default `refresh after`.
pub const REFRESH_AGE: Duration = Duration::from_secs(3 * 60 * 60);

/// The most decoded bytes an answer may run to: twice the most a true answer can be, since
/// [`MAX_STORED_CELLS`] compact cells are about 16 MB.
const MAX_DECODED: u64 = 32 * 1024 * 1024;

/// The zoom every request sends.
const REQUEST_ZOOM: u8 = 8;

/// The endpoint's path.
const PATH: &str = "/api/member-territories";

/// What a fetch stored, and how long each part took.
#[derive(Debug, Clone, Copy)]
pub struct Fetched {
    /// The region's tiles, each now fetched.
    pub tiles: u32,
    /// The cells stored.
    pub cells: u32,
    /// The cells the answer listed that the region does not own: they only touch its edges, or
    /// lie off the globe.
    pub skipped: u32,
    /// The answer's bytes once decoded, as the import read them.
    pub decoded: u64,
    /// From sending the request to its headers: the connect and the site's wait.
    pub waited: Duration,
    /// From the headers to the import's commit. The body streams into the database, so this is
    /// the download and the import together: neither can be timed alone.
    pub imported: Duration,
    /// The trim after the commit.
    pub trimmed: Duration,
}

/// Why a fetch stored nothing. The region keeps what it held.
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    /// The site did not answer with territories.
    #[error(transparent)]
    Site(#[from] SiteError),
    /// The answer is not what the site sends.
    #[error(transparent)]
    Answer(#[from] AnswerError),
    /// The database refused the answer or could not be written.
    #[error(transparent)]
    Store(#[from] TerritoryError),
    /// The caller canceled.
    #[error("the territory fetch was canceled")]
    Canceled,
    /// The region is wider or taller than [`MAX_SIDE`]. Nothing was sent.
    #[error("the region is more than {MAX_SIDE} tiles a side")]
    RegionTooLarge,
}

/// What is wrong with an answer. None quotes it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AnswerError {
    /// The answer lacks a key it needs.
    #[error("the territory answer has no `{0}`")]
    Missing(&'static str),
    /// The site sent no cells because of the zoom.
    #[error("the territory answer skipped its cells for the zoom")]
    ZoomSkipped,
    /// The grid's step is more than 180°.
    #[error("the territory grid's step is out of range")]
    BadCoordinate,
    /// A gang's color is not `#rrggbb`.
    #[error("a gang's color is not #rrggbb")]
    BadColor,
    /// The answer decoded past [`MAX_DECODED`] bytes.
    #[error("the territory answer is too large")]
    TooLarge,
    /// The answer ends before its JSON does.
    #[error("the territory answer ends early, at line {line} column {column}")]
    Truncated { line: usize, column: usize },
    /// The answer is not the territory JSON.
    #[error("the territory answer is not what the site sends, at line {line} column {column}")]
    Malformed { line: usize, column: usize },
}

/// The site's territory endpoint, for one key. It has no `Debug`: it holds the key.
pub struct Client {
    base: String,
    key: String,
    agent: ureq::Agent,
}

/// How much one fetch may read and the file may keep.
#[derive(Debug, Clone, Copy)]
struct Limits {
    decoded: u64,
    stored: u32,
}

impl Client {
    /// A client for the site at `base`, as [`crate::upload::Endpoints`] names it, sending `key`.
    #[must_use]
    pub fn new(base: &str, key: String) -> Self {
        Self { base: base.trim_end_matches('/').to_owned(), key, agent: agent() }
    }

    /// Fetch `region` into `into`, stamping its tiles `now` (Unix seconds), then trim the file to
    /// [`MAX_STORED_CELLS`] beyond what `keep` and `region` hold. Blocking. `cancel` is read
    /// before the request and as the body arrives; once set, nothing is committed.
    ///
    /// `keep` holds the regions the trim leaves alone beside `region`: the tiles of the map view
    /// being filled ([`Region::covering`] of it), or of a pre-fetch. It may be empty.
    ///
    /// A trim that fails is logged, and the fetch still succeeds: the region is committed.
    ///
    /// # Errors
    /// [`FetchError::RegionTooLarge`] before anything is sent, [`FetchError::Canceled`],
    /// [`FetchError::Site`] for a status or transport failure, [`FetchError::Answer`] for an
    /// answer that is not the territories, [`FetchError::Store`] when the database refuses it.
    /// On any of them the region keeps what it held.
    pub fn fetch(
        &self,
        region: Region,
        keep: &[Region],
        into: &mut Territories,
        now: i64,
        cancel: &AtomicBool,
    ) -> Result<Fetched, FetchError> {
        self.fetch_with(
            region,
            keep,
            into,
            now,
            cancel,
            Limits { decoded: MAX_DECODED, stored: MAX_STORED_CELLS },
        )
    }

    fn fetch_with(
        &self,
        region: Region,
        keep: &[Region],
        into: &mut Territories,
        now: i64,
        cancel: &AtomicBool,
        limits: Limits,
    ) -> Result<Fetched, FetchError> {
        if region.north() - region.south() > MAX_SIDE || region.east() - region.west() > MAX_SIDE {
            return Err(FetchError::RegionTooLarge);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(FetchError::Canceled);
        }
        let url = format!("{}{PATH}", self.base);
        let query = format!(
            "compact=1&slim=1&zoom={REQUEST_ZOOM}&bbox={},{},{},{}",
            region.west(),
            region.south(),
            region.east(),
            region.north()
        );
        let sent = Instant::now();
        let response = self
            .agent
            .get(&format!("{url}?{query}"))
            .header("X-API-Key", &self.key)
            .call()
            .map_err(|error| {
                // An error that quotes the URI would carry the box.
                let error = error.to_string().replace(&format!("?{query}"), "");
                SiteError::Unreached { url: url.clone(), error }
            })?;
        let headers = Instant::now();
        let body = wdgwars_status(response).map_err(without_query)?.into_body().into_reader();
        let stored = answer::import(body, region, into, now, cancel, limits.decoded)?;
        let committed = Instant::now();
        // The region just stored is kept too, so a fetch never evicts what it stored.
        let keep = [keep, &[region]].concat();
        if let Err(error) = into.trim(limits.stored, now, &keep) {
            tracing::warn!("trimming the territory database failed: {error}");
        }
        Ok(Fetched {
            tiles: region.tiles(),
            cells: stored.cells,
            skipped: stored.skipped,
            decoded: stored.decoded,
            waited: headers - sent,
            imported: committed - headers,
            trimmed: committed.elapsed(),
        })
    }
}

/// `error` with a redirect's location cut at its query or fragment, which can name the box.
fn without_query(error: SiteError) -> SiteError {
    let cut = |mut location: String| {
        if let Some(at) = location.find(['?', '#']) {
            location.truncate(at);
        }
        location
    };
    match error {
        SiteError::LoginRequired { location } => {
            SiteError::LoginRequired { location: cut(location) }
        }
        SiteError::Redirected { location } => SiteError::Redirected { location: location.map(cut) },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use wartui_core::territory::{Bounds, Reader, Region, Territories};

    use super::{Client, Limits, next_request};
    use crate::upload::testing::serve_sequence;

    /// An answer of one gang holding `cells`, each `(lat, lng)` in degrees, on a 0.02° grid.
    fn answer(cells: &[(f64, f64)]) -> String {
        let cells: Vec<String> = cells
            .iter()
            .map(|(lat, lng)| format!(r#"{{"lat":{lat},"lng":{lng},"gang_id":7,"count":1}}"#))
            .collect();
        format!(
            r##"{{"ok":true,"grid_lat":0.02,"grid_lng":0.02,"grid_through":"2026-01-01 00:00:00",
                "gangs":{{"7":{{"name":"Synthetic","color":"#123456","logo":null}}}},
                "cells":[{}]}}"##,
            cells.join(",")
        )
    }

    #[test]
    fn territory_client_trims_oldest_tiles_when_past_stored_cap() {
        let first = answer(&[(0.5, -30.5), (0.52, -30.5)]);
        let second = answer(&[(0.5, -29.5), (0.52, -29.5), (0.54, -29.5)]);
        let (base, server) = serve_sequence(&[("200 OK", &first), ("200 OK", &second)]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("territories.db");
        let mut territories = Territories::open(&path).unwrap();
        let client = Client::new(&base, "secret".to_owned());
        let cancel = AtomicBool::new(false);
        let limits = Limits { decoded: 1024 * 1024, stored: 4 };

        let west = Region::new(0, -31, 1, -30).unwrap();
        let east = Region::new(0, -30, 1, -29).unwrap();
        client.fetch_with(west, &[], &mut territories, 100, &cancel, limits).unwrap();
        // Five cells against a cap of four: the older tile goes.
        client.fetch_with(east, &[], &mut territories, 200, &cancel, limits).unwrap();
        server.join().unwrap();

        let reader = wartui_core::territory::Reader::open(&path).unwrap();
        let status = reader.status().unwrap().unwrap();
        assert_eq!((status.tiles, status.cells), (1, 3));
        let bounds = wartui_core::territory::Bounds::from_degrees(0.0, -31.0, 0.9, -29.1).unwrap();
        let tiles = reader.tiles_in(bounds).unwrap();
        assert_eq!(tiles.len(), 1);
        assert_eq!((tiles[0].lat, tiles[0].lng, tiles[0].fetched_at), (0, -30, 200));
    }

    #[test]
    fn territory_client_keeps_view_tiles_when_view_holds_more_than_cap() {
        let first = answer(&[(0.5, -30.5), (0.52, -30.5)]);
        let second = answer(&[(0.5, -29.5), (0.52, -29.5), (0.54, -29.5)]);
        let (base, server) = serve_sequence(&[("200 OK", &first), ("200 OK", &second)]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("territories.db");
        let mut territories = Territories::open(&path).unwrap();
        let client = Client::new(&base, "secret".to_owned());
        let cancel = AtomicBool::new(false);
        let limits = Limits { decoded: 1024 * 1024, stored: 4 };

        // One view of two tiles, holding five cells against a cap of four.
        let west = Region::new(0, -31, 1, -30).unwrap();
        let east = Region::new(0, -30, 1, -29).unwrap();
        let keep = [west, east];
        client.fetch_with(west, &keep, &mut territories, 100, &cancel, limits).unwrap();
        client.fetch_with(east, &keep, &mut territories, 200, &cancel, limits).unwrap();
        server.join().unwrap();

        let reader = Reader::open(&path).unwrap();
        let status = reader.status().unwrap().unwrap();
        assert_eq!((status.tiles, status.cells), (2, 5));
        // The plan finds nothing left to ask for, so plan, fetch and plan again ends.
        let view = Bounds::from_degrees(0.0, -31.0, 0.9, -29.1).unwrap();
        let stored = reader.tiles_in(view).unwrap();
        let hour = Duration::from_secs(3600);
        assert_eq!(next_request(view, 8.0, &stored, 201, hour), None);
    }

    #[test]
    fn territory_client_evicts_tiles_outside_view_when_past_stored_cap() {
        let outside = answer(&[(0.5, -31.5)]);
        let first = answer(&[(0.5, -30.5), (0.52, -30.5)]);
        let second = answer(&[(0.5, -29.5), (0.52, -29.5), (0.54, -29.5)]);
        let (base, server) =
            serve_sequence(&[("200 OK", &outside), ("200 OK", &first), ("200 OK", &second)]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("territories.db");
        let mut territories = Territories::open(&path).unwrap();
        let client = Client::new(&base, "secret".to_owned());
        let cancel = AtomicBool::new(false);
        let limits = Limits { decoded: 1024 * 1024, stored: 5 };

        let older = Region::new(0, -32, 1, -31).unwrap();
        let west = Region::new(0, -31, 1, -30).unwrap();
        let east = Region::new(0, -30, 1, -29).unwrap();
        let keep = [west, east];
        client.fetch_with(older, &[], &mut territories, 50, &cancel, limits).unwrap();
        client.fetch_with(west, &keep, &mut territories, 100, &cancel, limits).unwrap();
        // Six cells against a cap of five: the older tile outside the view goes.
        client.fetch_with(east, &keep, &mut territories, 200, &cancel, limits).unwrap();
        server.join().unwrap();

        let reader = Reader::open(&path).unwrap();
        let status = reader.status().unwrap().unwrap();
        assert_eq!((status.tiles, status.cells), (2, 5));
        let around = Bounds::from_degrees(0.0, -32.0, 0.9, -29.1).unwrap();
        let tiles: Vec<(i16, i16)> =
            reader.tiles_in(around).unwrap().iter().map(|t| (t.lat, t.lng)).collect();
        assert_eq!(tiles, [(0, -31), (0, -30)]);
    }
}
