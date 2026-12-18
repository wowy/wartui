//! Keep for offline: the streets' plan, the streets' keep against a local listener, the kept area
//! beside the saved tiles, a keep's run, its log lines, and its page and map line.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use pagerctl::input::{Buttons, EventKind};
use wartui_app::follow::{Outcome, Report};
use wartui_app::settings::PagerKeepRadius;
use wartui_app::territory::FetchError;
use wartui_app::territory::step::{KeepOutcome, KeepReport};
use wartui_app::upload::SiteError;
use wartui_core::trail::TrailPoint;
use wartui_pager::fonts::Fonts;
use wartui_pager::keep::{
    BYTE_CAP, Counts, End, FAILED_IN_A_ROW, KeptNow, Next, Part, Progress, Run, Site, StreetsAsk,
    StreetsPlan, StreetsReport, Survey, TILE_CAP, TerritoryOrder, ZOOMS, ended_line, keep_streets,
    started_line, streets_size, survey, territory_end,
};
use wartui_pager::map::{Camera, Projected, WORLD_WIDTH, World, street_zoom};
use wartui_pager::screen::{self, Item};
use wartui_pager::streets::{Client, Read, Streets, TileId, cache, cover, kept, mvt, read};
use wartui_pager::territory::Overlay;
use wartui_pager::ui::{Effect, KEEP_HOLD_MS, KeepPage, MapScreen, NOTICE_MS, Screen, UiState};
use wartui_pager::wording;

use crate::common::streets::{Response, gzipped, logged, serve, street_tile, tilejson, walk};
use crate::common::{DRIVE_END, POISON};

/// A radius whose box holds a tile or two at each zoom, so a keep's requests stay few.
const SMALL_RADIUS: f64 = 100.0;

/// The center every keep here reaches around.
fn center() -> World {
    World::of(DRIVE_END)
}

/// The plan of [`SMALL_RADIUS`] around [`center`].
fn small_plan() -> StreetsPlan {
    StreetsPlan::new(center(), SMALL_RADIUS).expect("a plan")
}

fn fonts() -> Fonts {
    Fonts::load().expect("the atlas")
}

/// `(z, x, y)` of `tile`, which has no `Debug`.
const fn zxy(tile: TileId) -> (u8, u32, u32) {
    (tile.z, tile.x, tile.y)
}

/// `tile`'s path, as a request names it.
fn tile_path(tile: TileId) -> String {
    format!("/{}/{}/{}.pbf", tile.z, tile.x, tile.y)
}

/// One tile's answer: the same synthetic tile for each, so each is the same size.
fn tile_answer() -> Response {
    ("200 OK", "Content-Type: application/x-protobuf\r\n".to_owned(), street_tile(5, false))
}

/// The TileJSON, then `tiles` tiles.
fn answers(base: &str, tiles: usize) -> Vec<Response> {
    let mut answers =
        vec![("200 OK", "Content-Type: application/json\r\n".to_owned(), tilejson(base))];
    answers.extend(std::iter::repeat_with(tile_answer).take(tiles));
    answers
}

/// A tile no keep here plans, in the kept area under `root`, as an earlier keep left it.
fn old_keep(root: &Path) -> TileId {
    let old = TileId { z: 3, x: 1, y: 2 };
    cache::save(&kept::dir(root), old, &gzipped(&street_tile(9, false)), SystemTime::now())
        .expect("an old kept tile");
    old
}

/// The streets' directory under `dir`.
fn root_in(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("streets")
}

/// A keep of `plan` through `streets`' guard, with its cancel.
fn ask(plan: StreetsPlan, streets: &Streets) -> (StreetsAsk, Arc<AtomicBool>) {
    let cancel = Arc::new(AtomicBool::new(false));
    (StreetsAsk::new(plan, streets.guard(), Arc::clone(&cancel)), cancel)
}

#[test]
fn keep_plan_holds_the_zooms_the_map_draws_when_planned() {
    assert_eq!(ZOOMS, street_zoom(*wartui_pager::map::ZOOMS.start())..=13);
    assert_eq!(*ZOOMS.start(), 8);
    let plan = small_plan();
    assert_eq!(plan.top_zoom(), 13, "a small circle keeps every zoom");
    let (zooms, tiles) = streets_size(center(), SMALL_RADIUS).expect("a size");
    assert_eq!(zooms, 9..=14, "view zooms");
    assert_eq!(tiles as usize, plan.tiles().len());
}

#[test]
fn keep_plan_lowers_top_zoom_when_radius_grows() {
    let tops: Vec<u8> = PagerKeepRadius::ALL
        .into_iter()
        .map(|radius| StreetsPlan::new(center(), radius.meters()).expect("a plan").top_zoom())
        .collect();
    assert!(tops.windows(2).all(|pair| pair[0] >= pair[1]), "{tops:?}");
    assert!(tops[0] > tops[2], "the widest keeps less detail: {tops:?}");
}

#[test]
fn keep_plan_stays_within_tile_cap_when_each_radius_is_planned() {
    for radius in PagerKeepRadius::ALL {
        let plan = StreetsPlan::new(center(), radius.meters()).expect("a plan");
        let count = plan.tiles().len();
        assert!(count <= TILE_CAP as usize, "{radius:?}: {count}");
        let (zooms, tiles) = streets_size(center(), radius.meters()).expect("a size");
        assert_eq!(tiles as usize, count, "{radius:?}");
        assert_eq!(*zooms.end(), plan.top_zoom() + 1, "{radius:?}");
    }
}

/// The squared distance from [`center`] to `tile`'s middle, in world pixels.
fn far(tile: TileId) -> i128 {
    let side = WORLD_WIDTH >> tile.z;
    let dx = i128::from(i64::from(tile.x) * side + side / 2 - center().x);
    let dy = i128::from(i64::from(tile.y) * side + side / 2 - center().y);
    dx * dx + dy * dy
}

#[test]
fn keep_plan_orders_tiles_by_zoom_then_distance_when_planned() {
    let plan = StreetsPlan::new(center(), PagerKeepRadius::Medium.meters()).expect("a plan");
    let tiles = plan.tiles();
    assert!(tiles.windows(2).all(|pair| pair[0].z <= pair[1].z), "lower zooms first");
    for pair in tiles.windows(2).filter(|pair| pair[0].z == pair[1].z) {
        assert!(far(pair[0]) <= far(pair[1]), "{:?} before {:?}", zxy(pair[0]), zxy(pair[1]));
    }
    // The first tile holds the center.
    let first = tiles[0];
    let side = WORLD_WIDTH >> first.z;
    assert_eq!((center().x / side, center().y / side), (i64::from(first.x), i64::from(first.y)));
}

#[test]
fn keep_plan_clamps_latitudes_and_never_wraps_when_circle_passes_an_edge() {
    let north = World::of(TrailPoint { lat: 84.9, lon: -30.0 });
    let plan = StreetsPlan::new(north, PagerKeepRadius::Large.meters()).expect("a plan");
    assert!(plan.tiles().iter().all(|tile| tile.y < 1 << tile.z), "inside the world");
    assert!(plan.tiles().iter().any(|tile| tile.y == 0), "reaches the top row");
    let east = World::of(TrailPoint { lat: 0.5, lon: 179.95 });
    let plan = StreetsPlan::new(east, PagerKeepRadius::Large.meters()).expect("a plan");
    assert!(plan.tiles().iter().all(|tile| tile.x < 1 << tile.z), "inside the world");
    assert!(plan.tiles().iter().all(|tile| tile.x > 0), "no column across the antimeridian");
    assert!(plan.tiles().len() <= TILE_CAP as usize);
}

#[test]
fn keep_plan_prints_counts_alone_when_debugged() {
    let plan = small_plan();
    let printed = format!("{plan:?}");
    assert_eq!(printed, format!("StreetsPlan {{ zooms: 8..=13, tiles: {} }}", plan.tiles().len()));
}

#[test]
fn keep_streets_puts_tiles_in_kept_area_when_every_tile_is_fetched() {
    let plan = small_plan();
    let tiles = plan.tiles().to_vec();
    let (base, server) = serve(|base| answers(base, tiles.len()));
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let streets = Streets::new(true);
    let (ask, _) = ask(plan, &streets);
    let mut told = Vec::new();
    let report =
        keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, SystemTime::now()), |on, of| {
            told.push((on, of));
        });
    let requests = server.join().unwrap();

    let count = u32::try_from(tiles.len()).unwrap();
    assert_eq!(report.end, End::Kept { tiles: Some(count), territories: false });
    assert_eq!((report.kept, report.skipped), (count, 0));
    assert_eq!(told, (0..=count).map(|on| (on, count)).collect::<Vec<_>>(), "none held fresh");
    assert_eq!(report.reused, 0);
    assert_eq!(requests.len(), tiles.len() + 1, "one request a tile, after the TileJSON");
    for (request, &tile) in requests[1..].iter().zip(&tiles) {
        assert!(request.contains(&tile_path(tile)), "in order: {request}");
    }
    for &tile in &tiles {
        let saved = std::fs::read(cache::path(&kept::dir(&root), tile)).expect("kept");
        assert!(mvt::is_gzip(&saved), "kept gzipped");
        assert!(!cache::path(&root, tile).exists(), "apart from the saved tiles");
    }
    assert!(!kept::next(&root).exists(), "the keep's own directory became the kept area");
    let held = kept::held(&root).unwrap().expect("held");
    assert_eq!(held.tiles, count);
}

#[test]
fn keep_streets_stops_at_byte_cap_and_replaces_old_area_when_bytes_reach_it() {
    let plan = small_plan();
    let of = u32::try_from(plan.tiles().len()).unwrap();
    let first = plan.tiles()[..2].to_vec();
    let (base, server) = serve(|base| answers(base, 2));
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let old = old_keep(&root);
    let streets = Streets::new(true);
    let (ask, _) = ask(plan, &streets);
    // Two tiles, and room for half another: the keep stops before the third.
    let cap = street_tile(5, false).len() as u64 * 5 / 2;
    let report =
        keep_streets(&root, &Client::new(&base), &ask, (cap, SystemTime::now()), |_, _| {});
    server.join().unwrap();

    assert_eq!(report.end, End::Capped { tiles: 2, of });
    assert!(report.bytes <= cap);
    assert!(!cache::path(&kept::dir(&root), old).exists(), "the old area is replaced");
    for tile in first {
        assert!(cache::path(&kept::dir(&root), tile).exists());
    }
    assert_eq!(walk(&root), 2);
}

#[test]
fn keep_streets_leaves_old_area_when_network_is_lost() {
    let plan = small_plan();
    let (base, server) = serve(|base| answers(base, 1));
    let mut server = Some(server);
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let old = old_keep(&root);
    let streets = Streets::new(true);
    let (ask, _) = ask(plan, &streets);
    let client = Client::new(&base);
    let report = keep_streets(&root, &client, &ask, (BYTE_CAP, SystemTime::now()), |on, _| {
        // The listener goes after the first tile: the next request reaches nothing.
        if let Some(server) = server.take_if(|_| on == 1) {
            server.join().unwrap();
        }
    });

    assert_eq!(report.end, End::Unreached);
    assert_eq!(report.kept, 1);
    assert!(cache::path(&kept::dir(&root), old).exists(), "the old area stays");
    assert!(!kept::next(&root).exists(), "the keep's own tiles go");
    assert_eq!(walk(&root), 1);
}

#[test]
fn keep_streets_leaves_old_area_when_canceled() {
    let plan = small_plan();
    let (base, server) = serve(|base| answers(base, 1));
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let old = old_keep(&root);
    let streets = Streets::new(true);
    let (ask, cancel) = ask(plan, &streets);
    let report =
        keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, SystemTime::now()), |on, _| {
            if on == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        });
    server.join().unwrap();

    assert_eq!(report.end, End::Canceled);
    assert!(cache::path(&kept::dir(&root), old).exists(), "the old area stays");
    assert_eq!(walk(&root), 1);
}

#[test]
fn keep_streets_skips_tile_when_host_answers_a_lone_404_or_5xx() {
    let plan = small_plan();
    let tiles = plan.tiles().to_vec();
    let (base, server) = serve(|base| {
        // A lone 404, then later a lone 5xx: each skipped.
        let mut answers = answers(base, tiles.len() - 2);
        answers.insert(1, ("404 Not Found", String::new(), Vec::new()));
        answers.insert(3, ("500 Internal Server Error", String::new(), Vec::new()));
        answers
    });
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let streets = Streets::new(true);
    let (ask, _) = ask(plan, &streets);
    let report =
        keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, SystemTime::now()), |_, _| {});
    let requests = server.join().unwrap();

    let count = u32::try_from(tiles.len()).unwrap();
    assert_eq!(report.end, End::Kept { tiles: Some(count - 2), territories: false });
    assert_eq!(report.skipped, 2);
    assert_eq!(requests.len(), tiles.len() + 1, "not asked again");
    assert!(!cache::path(&kept::dir(&root), tiles[0]).exists());
    assert!(cache::path(&kept::dir(&root), tiles[1]).exists());
}

/// A captive portal's answer to a tile: its own page, with a 200.
fn portal_page() -> Response {
    (
        "200 OK",
        "Content-Type: text/html\r\n".to_owned(),
        b"<html><body>Sign in</body></html>".to_vec(),
    )
}

/// An answer of `status` with no body.
fn bare(status: &'static str) -> Response {
    (status, String::new(), Vec::new())
}

/// A keep of [`small_plan`] against a listener giving the TileJSON then `tiles`, over a kept area
/// an earlier keep left: its report, the requests made, the earlier keep's tile and the root.
fn kept_over_old(
    tiles: Vec<Response>,
    byte_cap: u64,
) -> (StreetsReport, Vec<String>, TileId, tempfile::TempDir) {
    let (base, server) = serve(move |base| {
        let mut answers = answers(base, 0);
        answers.extend(tiles);
        answers
    });
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let old = old_keep(&root);
    let streets = Streets::new(true);
    let (ask, _) = ask(small_plan(), &streets);
    let report =
        keep_streets(&root, &Client::new(&base), &ask, (byte_cap, SystemTime::now()), |_, _| {});
    (report, server.join().unwrap(), old, dir)
}

/// Whether the earlier keep's `old` tile is the whole kept area under `dir`'s root.
fn only_old_kept(dir: &tempfile::TempDir, old: TileId) -> bool {
    let root = root_in(dir);
    cache::path(&kept::dir(&root), old).exists() && walk(&root) == 1
}

#[test]
fn keep_streets_leaves_old_area_and_ends_refused_when_portal_answers_every_tile() {
    let pages = (0..FAILED_IN_A_ROW).map(|_| portal_page()).collect();
    let (report, requests, old, dir) = kept_over_old(pages, BYTE_CAP);
    assert_eq!(report.end, End::Refused(Site::Streets));
    assert_eq!((report.kept, report.skipped), (0, FAILED_IN_A_ROW));
    assert_eq!(requests.len(), 1 + FAILED_IN_A_ROW as usize, "no tile asked past the run");
    assert!(only_old_kept(&dir, old), "nothing saved, and the old area stays");
}

#[test]
fn keep_streets_ends_refused_after_one_request_when_host_answers_429_or_403() {
    for status in ["429 Too Many Requests", "403 Forbidden"] {
        let (report, requests, old, dir) = kept_over_old(vec![bare(status)], BYTE_CAP);
        assert_eq!(report.end, End::Refused(Site::Streets), "{status}");
        assert_eq!(requests.len(), 2, "{status}: the TileJSON and one tile");
        assert!(only_old_kept(&dir, old), "{status}");
    }
}

#[test]
fn keep_streets_ends_refused_when_three_tiles_in_a_row_answer_5xx() {
    let errors = vec![
        bare("500 Internal Server Error"),
        bare("502 Bad Gateway"),
        bare("503 Service Unavailable"),
    ];
    let (report, requests, old, dir) = kept_over_old(errors, BYTE_CAP);
    assert_eq!(report.end, End::Refused(Site::Streets));
    assert_eq!(requests.len(), 4);
    assert!(only_old_kept(&dir, old));
}

#[test]
fn keep_streets_leaves_old_area_when_every_tile_answers_404() {
    let missing = (0..FAILED_IN_A_ROW).map(|_| bare("404 Not Found")).collect();
    let (report, _, old, dir) = kept_over_old(missing, BYTE_CAP);
    assert_eq!(report.end, End::Refused(Site::Streets));
    assert_eq!(report.kept, 0);
    assert!(only_old_kept(&dir, old));
}

#[test]
fn keep_streets_never_puts_keep_in_place_when_it_stops_with_no_tile_kept() {
    // The portal's page passes the byte cap before any tile is kept.
    let (report, requests, old, dir) = kept_over_old(vec![portal_page()], 1);
    assert_eq!(report.end, End::Refused(Site::Streets), "never kept nor capped");
    assert_eq!(requests.len(), 2);
    assert!(only_old_kept(&dir, old));
}

#[test]
fn keep_map_draws_kept_tile_when_saved_copy_does_not_decode() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let tile = small_plan().tiles()[0];
    let corrupt = gzipped(&[0xFF; 32]);
    assert!(wartui_pager::streets::decode(&corrupt, tile).is_err(), "a copy that does not decode");
    cache::save(&root, tile, &corrupt, now).unwrap();
    cache::save(&kept::dir(&root), tile, &gzipped(&street_tile(4, false)), now).unwrap();
    let Read::Loaded { decoded, .. } = read(&root, tile, now) else { panic!("the kept copy") };
    assert!(!decoded.is_empty());
}

#[test]
fn keep_streets_leaves_no_file_when_streets_turn_off_mid_keep() {
    let plan = small_plan();
    let (base, server) = serve(|base| answers(base, 2));
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    old_keep(&root);
    let mut streets = Streets::new(true);
    let (ask, _) = ask(plan, &streets);
    let report =
        keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, SystemTime::now()), |on, _| {
            if on == 1 {
                let clear = streets.turn(false).expect("turned off");
                wartui_pager::streets::clear(&root, &clear);
            }
        });
    server.join().unwrap();

    assert_eq!(report.end, End::Canceled);
    assert_eq!(walk(&root), 0, "neither the kept area nor the keep's tiles");
}

#[test]
fn keep_trim_keeps_kept_tiles_when_cache_passes_its_cap() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let plan = small_plan();
    for &tile in plan.tiles() {
        cache::save(&root, tile, &gzipped(&street_tile(1, false)), now).unwrap();
        cache::save(&kept::dir(&root), tile, &gzipped(&street_tile(2, false)), now).unwrap();
    }
    cache::trim(&root, 0).unwrap();
    for &tile in plan.tiles() {
        assert!(!cache::path(&root, tile).exists(), "the saved tiles go");
        assert!(cache::path(&kept::dir(&root), tile).exists(), "the kept ones stay");
    }
}

#[test]
fn keep_map_draws_kept_tiles_when_no_network_is_reached() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let camera = Camera { center: center(), zoom: 13, following: true };
    for placed in cover(&camera) {
        let body = gzipped(&street_tile(u64::from(placed.tile.x), false));
        cache::save(&kept::dir(&root), placed.tile, &body, now).unwrap();
    }
    let mut streets = Streets::new(true);
    streets.open();
    while let Some(tile) = streets.camera(&camera) {
        let read = read(&root, tile, now);
        assert!(matches!(read, Read::Loaded { stale: false, .. }), "read from the kept area");
        streets.read(read);
    }
    assert_eq!(streets.due(Instant::now()).map(|ask| zxy(ask.tile)), None, "nothing to fetch");
    let mut map = MapScreen::live(Some(center()));
    map.camera = camera;
    let frame = screen::draw_map(
        &map,
        &wartui_pager::map::Projected::default(),
        &Overlay::new(),
        &streets,
        &fonts(),
    );
    let attributed = frame.items.iter().any(|item| {
        matches!(item, Item::Text { text, .. } if text == &wording::ascii(wording::MAP_ATTRIBUTION))
    });
    assert!(attributed, "streets drawn");
}

#[test]
fn keep_survey_reads_kept_area_when_a_keep_ran() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let body = gzipped(&street_tile(1, false));
    for &tile in small_plan().tiles() {
        cache::save(&kept::dir(&root), tile, &body, now).unwrap();
    }
    let later = now + Duration::from_secs(3 * 86_400);
    let surveyed = survey(Some(&root), None, (center(), SMALL_RADIUS), false, later);
    let tiles = u32::try_from(small_plan().tiles().len()).unwrap();
    let bytes = body.len() as u64 * u64::from(tiles);
    let kept = surveyed.kept.expect("kept");
    assert_eq!((kept.tiles, kept.bytes), (tiles, bytes));
    assert!(kept.age >= Duration::from_secs(3 * 86_400));
    assert_eq!((surveyed.keyed, surveyed.requests), (false, None));
    let nothing = survey(Some(dir.path()), None, (center(), SMALL_RADIUS), false, now);
    assert_eq!(nothing.kept, None);
}

#[test]
fn keep_streets_logs_counts_and_hosts_alone_when_run_at_trace() {
    let plan = small_plan();
    let tiles = plan.tiles().to_vec();
    let (base, server) = serve(|base| {
        let mut answers = answers(base, tiles.len() - 1);
        answers.insert(1, ("404 Not Found", String::new(), Vec::new()));
        answers
    });
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let streets = Streets::new(true);
    let started =
        started_line(Some(&plan), Some(u32::try_from(tiles.len()).unwrap()), Some(Some(12)));
    let (ask, _) = ask(plan, &streets);
    let mut report = None;
    let log = logged(|| {
        report = Some(keep_streets(
            &root,
            &Client::new(&base),
            &ask,
            (BYTE_CAP, SystemTime::now()),
            |_, _| {},
        ));
    });
    server.join().unwrap();

    let lines: Vec<&str> = log.lines().filter(|line| line.contains("map request:")).collect();
    assert_eq!(lines.len(), tiles.len() + 1, "{log}");
    for &tile in &tiles {
        assert!(!log.contains(&tile_path(tile)), "{log}");
        assert!(!log.contains(&format!("{}/{}", tile.x, tile.y)), "{log}");
    }
    for place in ["50.06", "-29.94", "29.94", "20261201"] {
        assert!(!log.contains(place), "{place}: {log}");
    }
    assert_eq!(
        started,
        format!(
            "keep for offline started: streets zoom 9-14, {0} tiles, {0} to fetch, territories 12 \
             requests",
            tiles.len()
        )
    );
    let report = report.expect("a report");
    let counts = Counts {
        tiles_of: u32::try_from(tiles.len()).unwrap(),
        kept: report.kept,
        reused: report.reused,
        skipped: report.skipped,
        bytes: report.bytes,
        requests: 12,
    };
    let ended = ended_line(report.end, counts);
    assert_eq!(
        ended,
        format!(
            "keep for offline ended: kept; streets {0} of {1} tiles kept, 0 reused, {0} fetched, 1 \
             skipped, {2} bytes; territories 12 requests",
            tiles.len() - 1,
            tiles.len(),
            report.bytes
        )
    );
    for place in ["50.06", "29.94"] {
        assert!(!started.contains(place) && !ended.contains(place));
    }
}

#[test]
fn keep_started_line_says_what_is_off_when_streets_or_territories_are() {
    assert_eq!(
        started_line(None, None, Some(None)),
        "keep for offline started: streets off, territories, requests unknown"
    );
    let plan = small_plan();
    let line = started_line(Some(&plan), None, None);
    assert!(line.ends_with("territories off"), "{line}");
}

/// A run of territories and streets around [`center`].
fn both() -> Run {
    let order = TerritoryOrder { center: center(), meters: SMALL_RADIUS };
    Run::start(Some(order), Some(small_plan())).expect("a run")
}

/// The territories' report: kept.
const fn territories_kept() -> KeepReport {
    KeepReport { outcome: KeepOutcome::Kept { cells: 4 }, stored: None }
}

#[test]
fn keep_run_waits_for_map_fetch_then_keeps_territories_then_streets_when_both_kept() {
    let mut run = both();
    assert!(run.has_territories() && run.has_streets());
    assert_eq!(run.progress(), Progress { part: Part::Starting, on: 0, of: 0 });
    assert!(matches!(run.next(true), Next::Wait), "the map's own fetch runs");
    let Next::Territories(ask) = run.next(false) else { panic!("the territories") };
    let (lat, lon) = ask.center();
    assert!((lat - DRIVE_END.lat).abs() < 1e-4 && (lon - DRIVE_END.lon).abs() < 1e-4);
    assert!((ask.meters() - SMALL_RADIUS).abs() < f64::EPSILON);
    assert!(matches!(run.next(false), Next::Wait), "one job at a time");
    run.planned(3);
    run.committed();
    assert_eq!(run.progress(), Progress { part: Part::Territories, on: 1, of: 3 });
    assert_eq!(run.territories_done(&territories_kept()), None);
    let Next::Streets(plan, _) = run.next(false) else { panic!("the streets") };
    let of = u32::try_from(plan.tiles().len()).unwrap();
    assert!(matches!(run.next(false), Next::Wait), "started once");
    assert_eq!(run.progress(), Progress { part: Part::Streets, on: 0, of }, "all, until told");
    run.tiles(2, 5);
    assert_eq!(run.progress(), Progress { part: Part::Streets, on: 2, of: 5 }, "those to fetch");
    let report = StreetsReport {
        end: End::Kept { tiles: Some(of), territories: false },
        kept: of,
        ..done()
    };
    assert_eq!(run.streets_done(report), End::Kept { tiles: Some(of), territories: true });
    assert_eq!(run.counts().requests, 1);
}

/// A streets report with nothing in it.
const fn done() -> StreetsReport {
    StreetsReport { end: End::Canceled, kept: 0, reused: 0, skipped: 0, bytes: 0 }
}

#[test]
fn keep_run_ends_canceled_when_canceled_before_a_job_starts() {
    let mut run = both();
    run.cancel();
    assert!(matches!(run.next(false), Next::Ended(End::Canceled)));
    let mut run = both();
    let Next::Territories(_) = run.next(false) else { panic!("the territories") };
    run.cancel();
    assert_eq!(run.territories_done(&territories_kept()), None);
    assert!(matches!(run.next(false), Next::Ended(End::Canceled)), "the streets never start");
}

#[test]
fn keep_run_starts_streets_at_once_when_it_keeps_no_territories() {
    let mut run = Run::start(None, Some(small_plan())).expect("a run");
    assert!(!run.has_territories());
    assert!(matches!(run.next(true), Next::Streets(..)), "the map's fetch is no matter");
    let order = TerritoryOrder { center: center(), meters: SMALL_RADIUS };
    let mut run = Run::start(Some(order), None).expect("a run");
    let Next::Territories(_) = run.next(false) else { panic!("the territories") };
    assert_eq!(run.territories_done(&territories_kept()), None);
    assert!(matches!(run.next(false), Next::Ended(End::Kept { tiles: None, territories: true })));
    assert!(Run::start(None, None).is_none(), "nothing to keep");
}

#[test]
fn keep_run_ends_by_kind_when_territories_fail_in_stack_words() {
    let failed =
        |error: FetchError| KeepReport { outcome: KeepOutcome::Failed(error), stored: None };
    let cases = [
        (
            FetchError::Site(SiteError::Unreached {
                url: POISON.to_owned(),
                error: POISON.to_owned(),
            }),
            End::Unreached,
        ),
        (
            FetchError::Site(SiteError::CredentialsRejected { reason: Some(POISON.to_owned()) }),
            End::KeyRefused,
        ),
        (
            FetchError::Site(SiteError::Status { code: 500, said: Some(POISON.to_owned()) }),
            End::Refused(Site::Territories),
        ),
        (FetchError::Canceled, End::Canceled),
    ];
    for (error, end) in cases {
        let mut run = both();
        let Next::Territories(_) = run.next(false) else { panic!("the territories") };
        assert_eq!(run.territories_done(&failed(error)), Some(end));
        let said = wording::keep_ended(end);
        assert!(!said.contains(POISON), "{said}");
    }
    assert_eq!(territory_end(&KeepOutcome::Stopped), Some(End::Stopped));
    assert_eq!(territory_end(&KeepOutcome::Canceled), Some(End::Canceled));
}

#[test]
fn territory_overlay_starts_no_fetch_when_a_keep_holds_the_request() {
    let now = Instant::now();
    let mut overlay = Overlay::new();
    overlay.open(true);
    let camera = Camera { center: center(), zoom: 12, following: true };
    overlay.camera(&camera, now).expect("a read");
    overlay.pause();
    assert!(overlay.due(now).is_none(), "the keep holds the request");
    assert_eq!(overlay.wake_at(), None);
    assert!(!overlay.busy());
    overlay.resume(now);
    assert!(overlay.due(now).is_some(), "planned again once the keep's part ends");
    assert!(overlay.busy());
}

// The Map's A and the Keep page.

/// The live map on [`center`], panned left once.
fn panned() -> UiState {
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::live(Some(center())))));
    assert_eq!(ui.on_input(Buttons::LEFT, EventKind::Press, 0, None), Effect::Redraw);
    ui
}

/// The camera of the map `ui` shows.
fn camera_of(ui: &UiState) -> Camera {
    let Screen::Map(map) = &ui.screen else { panic!("the map, not {:?}", ui.screen) };
    map.camera
}

/// The Keep page `ui` shows.
fn page_of(ui: &UiState) -> &KeepPage {
    let Screen::Keep(page) = &ui.screen else { panic!("the keep page, not {:?}", ui.screen) };
    page
}

#[test]
fn ui_state_opens_keep_around_map_center_when_a_is_held_and_not_when_tapped() {
    let mut ui = panned();
    let camera = camera_of(&ui);
    assert_eq!(ui.on_input(Buttons::A, EventKind::Press, 100, None), Effect::None);
    assert_eq!(ui.hold_due(), Some(100 + KEEP_HOLD_MS));
    assert_eq!(ui.on_tick(100 + KEEP_HOLD_MS - 1), Effect::None);
    assert_eq!(ui.on_tick(100 + KEEP_HOLD_MS), Effect::OpenKeep);
    assert_eq!(page_of(&ui).center, camera.center, "the panned center, not the position");
    assert_eq!(page_of(&ui).survey, None);
    assert_eq!(ui.on_input(Buttons::A, EventKind::Release, 1_500, None), Effect::None);
    assert!(matches!(ui.screen, Screen::Keep(_)));

    // A late release with no tick opens it too; a quick one re-centers.
    let mut ui = panned();
    ui.on_input(Buttons::A, EventKind::Press, 0, None);
    assert_eq!(ui.on_input(Buttons::A, EventKind::Release, KEEP_HOLD_MS, None), Effect::OpenKeep);
    let mut ui = panned();
    ui.on_input(Buttons::A, EventKind::Press, 0, None);
    assert_eq!(ui.on_input(Buttons::A, EventKind::Release, 200, None), Effect::Redraw);
    assert_eq!(camera_of(&ui).center, center(), "re-centered");
}

#[test]
fn ui_state_returns_to_same_camera_when_b_is_pressed_on_keep() {
    let mut ui = panned();
    let camera = camera_of(&ui);
    ui.on_input(Buttons::A, EventKind::Press, 0, None);
    assert_eq!(ui.on_tick(KEEP_HOLD_MS), Effect::OpenKeep);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    assert_eq!(camera_of(&ui), camera);
}

#[test]
fn ui_state_says_no_position_when_a_is_held_on_home_map_with_no_fix() {
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::home())));
    ui.on_input(Buttons::A, EventKind::Press, 0, None);
    assert_eq!(ui.on_tick(KEEP_HOLD_MS), Effect::Redraw);
    assert!(matches!(ui.screen, Screen::Map(_)), "no page");
    assert_eq!(ui.keep_line().as_deref(), Some(wording::KEEP_NO_POSITION));
    let until = KEEP_HOLD_MS + NOTICE_MS.unsigned_abs();
    assert_eq!(ui.hold_due(), Some(until), "the line's end is due");
    assert_eq!(ui.on_input(Buttons::A, EventKind::Release, KEEP_HOLD_MS + 10, None), Effect::None);
    assert_eq!(ui.on_tick(until), Effect::Redraw);
    assert_eq!(ui.keep_line(), None);
    assert_eq!(ui.hold_due(), None);
}

/// A keep from the Keep page that is up starts, as `progress`.
fn start_keep(ui: &mut UiState, progress: Progress) {
    let center = page_of(ui).center;
    ui.keep_started(center, progress);
}

/// The Keep page around [`center`], as the loop surveys it: a key, 12 requests, and a keep.
fn keep_page(keyed: bool) -> UiState {
    let mut ui = panned();
    ui.on_input(Buttons::A, EventKind::Press, 0, None);
    assert_eq!(ui.on_tick(KEEP_HOLD_MS), Effect::OpenKeep);
    let kept = KeptNow { tiles: 2_480, bytes: 31_200_000, age: Duration::from_secs(3 * 86_400) };
    let requests = keyed.then_some(12);
    ui.surveyed(
        ui.keep_generation(),
        Survey { keyed, requests, kept: Some(kept), fetch: None, unkept: None },
    );
    ui
}

#[test]
fn ui_state_starts_or_cancels_keep_when_a_is_pressed_on_keep_page() {
    let mut ui = keep_page(true);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartKeep);
    ui.keep_progress(Progress { part: Part::Streets, on: 3, of: 10 });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::CancelKeep);
    // Nothing to keep: the streets off, and no key.
    let mut ui = keep_page(false);
    ui.pager_streets = false;
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    ui.pager_streets = true;
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartKeep);
}

#[test]
fn ui_state_shows_keep_progress_then_end_on_map_line_until_a_pan() {
    let mut ui = panned();
    ui.keep_progress(Progress { part: Part::Streets, on: 340, of: 2_480 });
    assert_eq!(ui.keep_line().as_deref(), Some("keeping for offline: 340 of 2,480"));
    let shown = texts(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains(&"keeping for offline: 340 of 2,480".to_owned()), "{shown:?}");
    ui.keep_ended(End::Kept { tiles: Some(2_480), territories: true }, 5_000);
    assert_eq!(ui.keep_line().as_deref(), Some("kept for offline: 2,480 tiles and territories"));
    assert_eq!(ui.hold_due(), Some(5_000 + NOTICE_MS.unsigned_abs()));
    assert_eq!(ui.on_input(Buttons::RIGHT, EventKind::Press, 6_000, None), Effect::Redraw);
    assert_eq!(ui.keep_line(), None, "a pan ends it");
    assert_eq!(ui.keeping, None);
    assert_eq!(ui.keep_end, Some(End::Kept { tiles: Some(2_480), territories: true }));
}

/// The texts of `frame`.
fn texts(frame: &screen::Frame) -> Vec<String> {
    frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// The texts the Keep page `ui` shows.
fn page_texts(ui: &UiState) -> Vec<String> {
    texts(&screen::draw(ui, None, &fonts()))
}

#[test]
fn screen_shows_keep_page_lines_when_keep_is_idle() {
    let ui = keep_page(true);
    let shown = page_texts(&ui);
    // Around the page's center: the map's, as panned.
    let at = page_of(&ui).center;
    let (zooms, tiles) = streets_size(at, PagerKeepRadius::Small.meters()).unwrap();
    let streets = format!(
        "streets: zoom {}-{}, {} tiles",
        zooms.start(),
        zooms.end(),
        wording::thousands(u64::from(tiles))
    );
    for line in [
        wording::KEEP_TITLE,
        "within 80 km (50 mi) of the map's center",
        &streets,
        "territories: 12 requests",
        "kept now: 2,480 tiles, 31.2 MB",
        "kept 3 days ago",
        wording::KEEP_HINT,
    ] {
        assert!(shown.iter().any(|text| text == line), "{line} in {shown:?}");
    }
}

#[test]
fn screen_shows_why_nothing_is_kept_when_streets_are_off_and_no_key_is_set() {
    let mut ui = keep_page(false);
    ui.pager_streets = false;
    let shown = page_texts(&ui);
    for line in [
        "streets: off in Settings",
        "territories: no WDGWars key in wartui.toml",
        wording::KEEP_NOTHING_HINT,
    ] {
        assert!(shown.iter().any(|text| text == line), "{line} in {shown:?}");
    }
    ui.pager_territories = false;
    assert!(page_texts(&ui).iter().any(|text| text == "territories: off in Settings"));
}

#[test]
fn screen_shows_keep_progress_and_cancel_when_keep_runs() {
    let mut ui = keep_page(true);
    ui.keep_progress(Progress { part: Part::Territories, on: 3, of: 12 });
    let shown = page_texts(&ui);
    for line in ["keeping territories: 3 of 12", wording::KEEP_CANCEL_HINT] {
        assert!(shown.iter().any(|text| text == line), "{line} in {shown:?}");
    }
}

#[test]
fn screen_shows_how_keep_ended_when_it_ended() {
    let mut ui = keep_page(true);
    start_keep(&mut ui, Progress { part: Part::Streets, on: 3, of: 10 });
    ui.keep_ended(End::Unreached, 0);
    let shown = page_texts(&ui).join(" ");
    assert!(shown.contains("keep stopped: no network"), "{shown}");
    assert!(shown.contains(wording::KEEP_HINT), "another keep may start");
}

#[test]
fn screen_prints_keep_page_without_its_center_when_debugged() {
    let ui = keep_page(true);
    let printed = format!("{:?}", ui.screen);
    let center = center();
    assert!(!printed.contains(&center.x.to_string()), "{printed}");
    assert!(!printed.contains(&center.y.to_string()), "{printed}");
    assert!(!printed.contains("camera"), "{printed}");
}

#[test]
fn ui_state_drops_held_a_when_another_button_is_pressed() {
    // A press while a hold runs means its release was lost, as for a held zoom.
    let mut ui = panned();
    ui.on_input(Buttons::A, EventKind::Press, 0, None);
    assert_eq!(ui.on_input(Buttons::LEFT, EventKind::Press, 10, None), Effect::Redraw);
    assert_eq!(ui.on_tick(KEEP_HOLD_MS), Effect::None);
    assert!(matches!(ui.screen, Screen::Map(_)));
}

/// Every way a keep ends, at its widest values.
fn every_end_at_worst() -> Vec<End> {
    vec![
        End::Kept { tiles: Some(TILE_CAP), territories: true },
        End::Kept { tiles: Some(TILE_CAP), territories: false },
        End::Kept { tiles: None, territories: true },
        End::Capped { tiles: TILE_CAP - 1, of: TILE_CAP },
        End::Unreached,
        End::KeyRefused,
        End::Refused(Site::Territories),
        End::Refused(Site::Streets),
        End::Unsaved,
        End::Stopped,
        End::Canceled,
    ]
}

/// Every running keep's progress, at its widest values.
fn every_progress_at_worst() -> Vec<Progress> {
    let (on, of) = (TILE_CAP - 1, TILE_CAP);
    vec![
        Progress { part: Part::Starting, on: 0, of: 0 },
        Progress { part: Part::Territories, on: 0, of: 0 },
        Progress { part: Part::Territories, on, of },
        Progress { part: Part::Streets, on, of },
    ]
}

/// The widest values the Keep page's lines can hold.
fn worst_kept() -> KeptNow {
    KeptNow { tiles: TILE_CAP, bytes: BYTE_CAP, age: Duration::from_secs(99 * 86_400) }
}

#[test]
fn keep_map_line_fits_between_scale_bar_and_zoom_ticks_when_values_are_widest() {
    let fonts = fonts();
    let room = crate::common::BOTTOM_LINE_ROOM;
    let mut lines: Vec<String> =
        every_progress_at_worst().into_iter().map(wording::keep_progress).collect();
    lines.extend(every_end_at_worst().into_iter().map(wording::keep_ended));
    lines.push(wording::KEEP_NO_POSITION.to_owned());
    let over: Vec<String> = lines
        .iter()
        .filter_map(|line| {
            let small = fonts.width(&wording::ascii(line), Fonts::SMALL);
            let body = fonts.width(&wording::ascii(line), Fonts::BODY);
            (small > room).then(|| format!("{small} px ({body} px in the body font): {line}"))
        })
        .collect();
    assert!(over.is_empty(), "over {room} px:\n{}", over.join("\n"));
}

#[test]
fn keep_page_draws_every_line_whole_when_values_are_widest() {
    let fonts = fonts();
    // The page's lines, in the body font, from MARGIN + 4 to MARGIN short of the right edge.
    let room = screen::WIDTH - 2 * 4 - 4;
    let mut lines = vec![
        wording::KEEP_TITLE.to_owned(),
        wording::keep_area(PagerKeepRadius::Large),
        wording::keep_streets(true, Some((9..=14, TILE_CAP)), Some((TILE_CAP, TILE_CAP))),
        wording::keep_streets(true, Some((9..=14, TILE_CAP)), Some((TILE_CAP - 1, TILE_CAP))),
        wording::keep_streets(true, Some((9..=14, TILE_CAP)), Some((0, TILE_CAP))),
        wording::keep_streets(true, Some((9..=14, TILE_CAP)), Some((0, 0))),
        wording::keep_streets(false, None, None),
        wording::keep_held(Some(worst_kept())),
        wording::keep_age(worst_kept().age),
        wording::KEEP_NOTHING_KEPT.to_owned(),
    ];
    for (on, survey) in [
        (true, None),
        (false, None),
        (
            true,
            Some(Survey { keyed: false, requests: None, kept: None, fetch: None, unkept: None }),
        ),
        (
            true,
            Some(Survey {
                keyed: true,
                requests: Some(999),
                kept: None,
                fetch: None,
                unkept: None,
            }),
        ),
        (true, Some(Survey { keyed: true, requests: None, kept: None, fetch: None, unkept: None })),
    ] {
        lines.push(wording::keep_territories(on, survey));
    }
    for line in lines {
        let w = fonts.width(&wording::ascii(&line), Fonts::BODY);
        assert!(w <= room, "{w} px over {room}: {line}");
    }
    // Drawn, nothing is cut or dropped, whatever the keep says below the lines.
    let survey = Survey {
        keyed: false,
        requests: None,
        kept: Some(worst_kept()),
        fetch: None,
        unkept: None,
    };
    let mut states: Vec<UiState> = Vec::new();
    let widest = || {
        let mut ui = keep_page(true);
        ui.pager_keep_radius = PagerKeepRadius::Large;
        ui
    };
    for progress in every_progress_at_worst() {
        let mut ui = widest();
        start_keep(&mut ui, progress);
        states.push(ui);
    }
    for end in every_end_at_worst() {
        let mut ui = widest();
        start_keep(&mut ui, Progress { part: Part::Streets, on: 3, of: 10 });
        ui.keep_ended(end, 0);
        states.push(ui);
    }
    for mut ui in states {
        ui.surveyed(ui.keep_generation(), survey);
        let said = ui.keeping.map_or_else(
            || wording::keep_ended(ui.keep_end.expect("an end")),
            wording::keep_progress,
        );
        let shown = page_texts(&ui);
        assert!(shown.iter().all(|text| !text.ends_with("...")), "{shown:?}");
        assert!(shown.join(" ").contains(&said), "{said} in {shown:?}");
        assert!(shown.iter().any(|text| text == "kept 99 days ago"), "{shown:?}");
    }
}

#[test]
fn ui_state_goes_back_to_map_when_a_is_pressed_on_keep_that_ended_kept() {
    for end in [
        End::Kept { tiles: Some(816), territories: true },
        End::Kept { tiles: None, territories: true },
        End::Capped { tiles: 1_200, of: 2_480 },
    ] {
        let mut ui = keep_page(true);
        let camera = page_of(&ui).map.camera;
        start_keep(&mut ui, Progress { part: Part::Streets, on: 3, of: 10 });
        ui.keep_ended(end, 0);
        assert!(page_texts(&ui).iter().any(|text| text == wording::KEEP_OK_HINT), "{end:?}");
        assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw, "{end:?}: no keep again");
        assert_eq!(camera_of(&ui), camera, "{end:?}: the map as it was");
    }
}

#[test]
fn ui_state_starts_new_keep_when_a_is_pressed_after_keep_did_not_end_kept() {
    for end in [End::Unreached, End::Refused(Site::Streets), End::Unsaved, End::Canceled] {
        let mut ui = keep_page(true);
        start_keep(&mut ui, Progress { part: Part::Streets, on: 3, of: 10 });
        ui.keep_ended(end, 0);
        assert!(page_texts(&ui).iter().any(|text| text == wording::KEEP_HINT), "{end:?}");
        assert_eq!(ui.on_button(Buttons::A, None), Effect::StartKeep, "{end:?}");
    }
}

#[test]
fn ui_state_offers_keep_again_when_page_opens_afresh_after_keep_ended_kept() {
    let mut ui = keep_page(true);
    start_keep(&mut ui, Progress { part: Part::Streets, on: 3, of: 10 });
    ui.keep_ended(End::Kept { tiles: Some(816), territories: false }, 0);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    ui.on_input(Buttons::A, EventKind::Press, 20_000, None);
    assert_eq!(ui.on_tick(20_000 + KEEP_HOLD_MS), Effect::OpenKeep);
    ui.surveyed(
        ui.keep_generation(),
        Survey { keyed: true, requests: Some(0), kept: None, fetch: None, unkept: None },
    );
    assert!(page_texts(&ui).iter().any(|text| text == wording::KEEP_HINT));
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartKeep);
}

/// Save every tile of [`small_plan`] in `dir` as of `at`, each the same synthetic tile.
fn hold_plan(dir: &Path, at: SystemTime) -> Vec<TileId> {
    let tiles = small_plan().tiles().to_vec();
    for &tile in &tiles {
        cache::save(dir, tile, &gzipped(&street_tile(5, false)), at).expect("a held tile");
    }
    tiles
}

/// A listener that answers nothing: a request reaches no host.
fn silent() -> (String, std::thread::JoinHandle<Vec<String>>) {
    serve(|_| Vec::new())
}

#[test]
fn keep_streets_makes_no_request_when_same_area_is_kept_again() {
    let plan = small_plan();
    let tiles = plan.tiles().to_vec();
    let count = u32::try_from(tiles.len()).unwrap();
    let (base, server) = serve(|base| answers(base, tiles.len()));
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let streets = Streets::new(true);
    let (first, _) = ask(plan, &streets);
    keep_streets(&root, &Client::new(&base), &first, (BYTE_CAP, SystemTime::now()), |_, _| {});
    server.join().unwrap();

    let (base, server) = silent();
    let (again, _) = ask(small_plan(), &streets);
    let mut told = Vec::new();
    let report = keep_streets(
        &root,
        &Client::new(&base),
        &again,
        (BYTE_CAP, SystemTime::now()),
        |on, of| {
            told.push((on, of));
        },
    );

    assert!(server.join().unwrap().is_empty(), "no request");
    assert_eq!(report.end, End::Kept { tiles: Some(count), territories: false });
    assert_eq!((report.kept, report.reused, report.skipped), (count, count, 0));
    assert!(told.iter().all(|&told| told == (0, 0)), "nothing to fetch: {told:?}");
    for &tile in &tiles {
        assert!(cache::path(&kept::dir(&root), tile).exists(), "the same tiles kept");
    }
    assert_eq!(kept::held(&root).unwrap().expect("held").tiles, count);
}

#[test]
fn keep_streets_fetches_tile_again_when_copy_is_older_than_refresh_age() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let tiles = hold_plan(&kept::dir(&root), now);
    let stale = now - cache::REFRESH_AGE - Duration::from_secs(86_400);
    cache::save(&kept::dir(&root), tiles[0], &gzipped(&street_tile(5, false)), stale).unwrap();
    let (base, server) = serve(|base| answers(base, 1));
    let streets = Streets::new(true);
    let (ask, _) = ask(small_plan(), &streets);
    let report = keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, now), |_, _| {});
    let requests = server.join().unwrap();

    let count = u32::try_from(tiles.len()).unwrap();
    assert_eq!(requests.len(), 2, "the TileJSON, then the stale tile alone");
    assert!(requests[1].contains(&tile_path(tiles[0])), "{}", requests[1]);
    assert_eq!(report.end, End::Kept { tiles: Some(count), territories: false });
    assert_eq!(report.reused, count - 1);
}

#[test]
fn keep_streets_reuses_fresh_tile_when_regular_cache_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let tiles = hold_plan(&root, now);
    let (base, server) = silent();
    let streets = Streets::new(true);
    let (ask, _) = ask(small_plan(), &streets);
    let report = keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, now), |_, _| {});

    assert!(server.join().unwrap().is_empty(), "no request");
    let count = u32::try_from(tiles.len()).unwrap();
    assert_eq!(report.end, End::Kept { tiles: Some(count), territories: false });
    assert_eq!(report.reused, count);
    for &tile in &tiles {
        assert!(cache::path(&kept::dir(&root), tile).exists(), "kept");
        assert!(cache::path(&root, tile).exists(), "and still saved");
    }
}

#[test]
fn keep_streets_keeps_copy_age_when_tile_is_reused() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let saved = now - Duration::from_secs(5 * 86_400);
    let tiles = hold_plan(&root, saved);
    let (base, server) = silent();
    let streets = Streets::new(true);
    let (ask, _) = ask(small_plan(), &streets);
    keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, now), |_, _| {});
    server.join().unwrap();

    let modified = |path: PathBuf| std::fs::metadata(path).unwrap().modified().unwrap();
    for &tile in &tiles {
        let kept_at = modified(cache::path(&kept::dir(&root), tile));
        assert_eq!(kept_at, modified(cache::path(&root, tile)), "{:?}", zxy(tile));
    }
    let surveyed = survey(Some(&root), None, (center(), SMALL_RADIUS), false, now);
    assert!(surveyed.kept.expect("kept").age >= Duration::from_secs(5 * 86_400));
}

#[test]
fn keep_streets_counts_reused_bytes_against_cap_when_tiles_are_held() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    hold_plan(&root, now);
    let of = u32::try_from(small_plan().tiles().len()).unwrap();
    // Two tiles, and room for half another, as saved.
    let cap = gzipped(&street_tile(5, false)).len() as u64 * 5 / 2;
    let streets = Streets::new(true);
    for keep in ["first", "repeated"] {
        let (base, server) = silent();
        let (ask, _) = ask(small_plan(), &streets);
        let report = keep_streets(&root, &Client::new(&base), &ask, (cap, now), |_, _| {});

        assert!(server.join().unwrap().is_empty(), "{keep}: no request");
        assert_eq!(report.end, End::Capped { tiles: 2, of }, "{keep}");
        assert_eq!(report.reused, 2, "{keep}");
        assert!(report.bytes <= cap, "{keep}");
        assert_eq!(kept::held(&root).unwrap().expect("held").tiles, 2, "{keep}");
    }
}

#[test]
fn keep_streets_leaves_no_file_when_streets_turn_off_mid_reuse() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    hold_plan(&kept::dir(&root), now);
    let (base, server) = silent();
    let mut streets = Streets::new(true);
    let (ask, _) = ask(small_plan(), &streets);
    let mut told = 0;
    let report = keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, now), |_, _| {
        told += 1;
        // The first is before any tile; the second after the first reused.
        if told == 2 {
            let clear = streets.turn(false).expect("turned off");
            wartui_pager::streets::clear(&root, &clear);
        }
    });
    server.join().unwrap();

    assert_eq!(report.end, End::Canceled);
    assert_eq!(walk(&root), 0, "neither the kept area nor the keep's links");
}

#[test]
fn keep_survey_counts_tiles_to_fetch_when_some_are_held_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let tiles = hold_plan(&root, now);
    let surveyed = survey(Some(&root), None, (center(), SMALL_RADIUS), false, now);
    assert_eq!(surveyed.fetch, Some(0));
    std::fs::remove_file(cache::path(&root, tiles[1])).unwrap();
    let surveyed = survey(Some(&root), None, (center(), SMALL_RADIUS), false, now);
    assert_eq!(surveyed.fetch, Some(1));
}

#[test]
fn ui_state_goes_back_to_map_when_a_is_pressed_on_keep_that_is_up_to_date() {
    let mut ui = keep_page(true);
    let camera = page_of(&ui).map.camera;
    let kept = KeptNow { tiles: 816, bytes: 19_400_000, age: Duration::from_secs(3_600) };
    ui.surveyed(
        ui.keep_generation(),
        Survey {
            keyed: true,
            requests: Some(0),
            kept: Some(kept),
            fetch: Some(0),
            unkept: Some(0),
        },
    );
    let shown = page_texts(&ui);
    assert!(shown.iter().any(|text| text.ends_with("tiles, up to date")), "{shown:?}");
    assert!(shown.iter().any(|text| text == wording::KEEP_OK_HINT), "{shown:?}");
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw, "no keep");
    assert_eq!(camera_of(&ui), camera);
    // A street tile or a territory request due offers a keep.
    for (requests, fetch) in [(Some(0), Some(3)), (Some(2), Some(0)), (Some(0), None)] {
        let mut ui = keep_page(true);
        ui.surveyed(
            ui.keep_generation(),
            Survey { keyed: true, requests, kept: Some(kept), fetch, unkept: fetch },
        );
        assert!(page_texts(&ui).iter().any(|text| text == wording::KEEP_HINT), "{fetch:?}");
        assert_eq!(ui.on_button(Buttons::A, None), Effect::StartKeep, "{requests:?} {fetch:?}");
    }
}

#[test]
fn keep_streets_never_passes_byte_cap_when_last_tile_is_larger() {
    let (small, large) = (gzipped(&street_tile(5, false)), gzipped(&street_tile(6, true)));
    let (s, l) = (small.len() as u64, large.len() as u64);
    assert!(l > s, "the dense tile is the larger");
    // Room for two small tiles and more than a third, but not the large one: the check before
    // the third passes by the largest so far, and only its size says it does not fit.
    let cap = 3 * s + (l - s) / 2;
    let plan = small_plan();
    let of = u32::try_from(plan.tiles().len()).unwrap();
    let third = plan.tiles()[2];
    let gz = |body: &Vec<u8>| -> Response {
        ("200 OK", "Content-Type: application/x-protobuf\r\n".to_owned(), body.clone())
    };
    // Fetched: the large tile arrives third.
    let (base, server) = serve(|base| {
        let json = ("200 OK", "Content-Type: application/json\r\n".to_owned(), tilejson(base));
        vec![json, gz(&small), gz(&small), gz(&large)]
    });
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let streets = Streets::new(true);
    let (fetched, _) = ask(small_plan(), &streets);
    let report =
        keep_streets(&root, &Client::new(&base), &fetched, (cap, SystemTime::now()), |_, _| {});
    server.join().unwrap();
    assert_eq!(report.end, End::Capped { tiles: 2, of }, "fetched");
    assert_eq!(report.bytes, 2 * s, "fetched");
    assert!(!cache::path(&kept::dir(&root), third).exists(), "fetched: dropped, not saved");
    assert!(kept::held(&root).unwrap().expect("held").bytes <= cap, "fetched");

    // Reused: the large tile is the third held.
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    for (at, &tile) in plan.tiles().iter().enumerate() {
        let body = if at == 2 { &large } else { &small };
        cache::save(&root, tile, body, now).unwrap();
    }
    let (base, server) = silent();
    let (reused, _) = ask(small_plan(), &streets);
    let report = keep_streets(&root, &Client::new(&base), &reused, (cap, now), |_, _| {});
    assert!(server.join().unwrap().is_empty());
    assert_eq!(report.end, End::Capped { tiles: 2, of }, "reused");
    assert_eq!(report.bytes, 2 * s, "reused");
    assert!(!cache::path(&kept::dir(&root), third).exists(), "reused: not linked");
}

/// Back from the Keep page, pan the map at `at_ms`, and open Keep around the new center.
fn reopen_elsewhere(ui: &mut UiState, at_ms: u64) {
    let before = page_of(ui).center;
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    assert_eq!(ui.on_input(Buttons::LEFT, EventKind::Press, at_ms, None), Effect::Redraw);
    ui.on_input(Buttons::LEFT, EventKind::Release, at_ms + 50, None);
    ui.on_input(Buttons::A, EventKind::Press, at_ms + 100, None);
    assert_eq!(ui.on_tick(at_ms + 100 + KEEP_HOLD_MS), Effect::OpenKeep);
    assert_ne!(page_of(ui).center, before, "another center");
}

/// A survey with street tiles and no territory request due.
const fn due_survey() -> Survey {
    Survey { keyed: true, requests: Some(0), kept: None, fetch: Some(5), unkept: Some(5) }
}

#[test]
fn ui_state_offers_own_keep_when_keep_ended_for_another_center() {
    // Ended before the page opened, or while it was up after opening mid-keep.
    for running in [false, true] {
        let mut ui = keep_page(true);
        start_keep(&mut ui, Progress { part: Part::Streets, on: 3, of: 10 });
        let kept = End::Kept { tiles: Some(816), territories: true };
        if !running {
            ui.keep_ended(kept, 0);
        }
        reopen_elsewhere(&mut ui, 20_000);
        ui.surveyed(ui.keep_generation(), due_survey());
        if running {
            let shown = page_texts(&ui);
            assert!(shown.iter().any(|text| text == "keeping for offline: 3 of 10"), "{shown:?}");
            assert!(shown.iter().any(|text| text == wording::KEEP_CANCEL_HINT), "{shown:?}");
            ui.keep_ended(kept, 30_000);
        }
        let shown = page_texts(&ui);
        assert!(shown.iter().any(|text| text == wording::KEEP_HINT), "{running}: {shown:?}");
        assert!(!shown.join(" ").contains("kept for offline"), "{running}: {shown:?}");
        assert_eq!(ui.on_button(Buttons::A, None), Effect::StartKeep, "{running}");
    }
}

#[test]
fn ui_state_drops_survey_when_it_was_read_for_an_earlier_page() {
    let mut ui = keep_page(true);
    let earlier = ui.keep_generation();
    reopen_elsewhere(&mut ui, 20_000);
    ui.surveyed(earlier, due_survey());
    assert_eq!(page_of(&ui).survey, None, "read for the page before");
    ui.surveyed(ui.keep_generation(), due_survey());
    assert_eq!(page_of(&ui).survey, Some(due_survey()));
}

#[test]
fn ui_state_starts_nothing_when_a_is_pressed_before_survey_is_read() {
    let mut ui = panned();
    ui.on_input(Buttons::A, EventKind::Press, 0, None);
    assert_eq!(ui.on_tick(KEEP_HOLD_MS), Effect::OpenKeep);
    ui.on_input(Buttons::A, EventKind::Release, KEEP_HOLD_MS + 10, None);
    assert!(page_texts(&ui).iter().any(|text| text == wording::KEEP_NOTHING_HINT));
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None, "the page does not know the key yet");
    assert!(matches!(ui.screen, Screen::Keep(_)));
    ui.surveyed(ui.keep_generation(), due_survey());
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartKeep);
}

#[test]
fn ui_state_offers_keep_when_plan_is_saved_but_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let count = u32::try_from(hold_plan(&root, now).len()).unwrap();
    let surveyed = survey(Some(&root), None, (center(), SMALL_RADIUS), false, now);
    assert_eq!((surveyed.fetch, surveyed.unkept), (Some(0), Some(count)), "saved, not kept");
    let mut ui = keep_page(false);
    ui.surveyed(ui.keep_generation(), Survey { fetch: Some(0), unkept: Some(983), ..surveyed });
    let shown = page_texts(&ui);
    assert!(shown.iter().any(|text| text.ends_with(" 0 of 983 to fetch")), "{shown:?}");
    assert!(shown.iter().any(|text| text == wording::KEEP_HINT), "{shown:?}");
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartKeep, "links them in");
    // Kept: the kept area holds the plan.
    hold_plan(&kept::dir(&root), now);
    let surveyed = survey(Some(&root), None, (center(), SMALL_RADIUS), false, now);
    assert_eq!((surveyed.fetch, surveyed.unkept), (Some(0), Some(0)));
}

#[test]
fn ui_state_shows_follower_report_when_back_from_keep_on_finished_capture() {
    let read = Report { epoch: 3, outcome: Outcome::Read { total_aps: 9, positioned: true } };
    for ok in [false, true] {
        let mut ui =
            UiState::at(Screen::Map(Box::new(MapScreen::saved(crate::common::capture_rows(2), 0))));
        ui.bound(Projected::of(&crate::common::drive(40), None).extent());
        ui.reading(3);
        ui.on_input(Buttons::A, EventKind::Press, 0, None);
        assert_eq!(ui.on_tick(KEEP_HOLD_MS), Effect::OpenKeep);
        assert!(!ui.followed(read), "not on the map");
        if ok {
            let done =
                Survey { fetch: Some(0), unkept: Some(0), requests: Some(0), ..due_survey() };
            ui.surveyed(ui.keep_generation(), done);
            assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw, "ok");
        } else {
            assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
        }
        let Screen::Map(map) = &ui.screen else { panic!("the map") };
        assert_eq!(map.read, Some(read.outcome), "{ok}: the report that came");
    }
}
