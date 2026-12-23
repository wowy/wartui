//! Save for offline: the streets' plan, the streets' keep against a local listener, the kept areas
//! beside the saved tiles, a keep's run, its log lines, and its page, Saved areas and map line.
//! Every center is synthetic: [`DRIVE_END`], or round numbers away from any real place.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use pagerctl::input::{Buttons, EventKind};
use wartui_app::follow::{Outcome, Report};
use wartui_app::openfreemap::{Placement, Why};
use wartui_app::settings::PagerKeepRadius;
use wartui_app::territory::FetchError;
use wartui_app::territory::step::{KeepOutcome, KeepReport};
use wartui_app::upload::SiteError;
use wartui_core::trail::TrailPoint;
use wartui_pager::fonts::Fonts;
use wartui_pager::keep::{
    AreaNow, BYTE_CAP, Counts, End, FAILED_IN_A_ROW, KEEP_PARALLEL, KEPT_AREAS, Next, Part,
    Progress, ROOM_NEEDED, Run, Site, StreetsAsk, StreetsPlan, StreetsReport, Survey, TILE_CAP,
    TerritoryOrder, ZOOMS, areas_now, ended_line, keep_streets, placement, record, started_line,
    streets_size, streets_to_fetch, survey, target, territory_end,
};
use wartui_pager::map::{Camera, Projected, WORLD_WIDTH, World, street_zoom};
use wartui_pager::screen::{self, Item};
use wartui_pager::streets::kept::Target;
use wartui_pager::streets::{Client, Read, Streets, TileId, cache, cover, kept, mvt, read};
use wartui_pager::territory::Overlay;
use wartui_pager::ui::{
    Effect, KEEP_HOLD_MS, KeepPage, KeptAreasPage, MapScreen, NOTICE_MS, Screen, UiState,
};
use wartui_pager::wording;

use crate::common::streets::{
    Answer, Listener, Response, gzipped, logged, serve, street_tile, tilejson, walk,
};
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

/// A [`Listener`] that answers the TileJSON at once, and each tile's request with what `tile` says
/// for its path.
fn tiles_served(tile: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Listener {
    Listener::serve(move |base, path| {
        if path == "/planet" {
            let json = ("200 OK", "Content-Type: application/json\r\n".to_owned(), tilejson(base));
            (json, Duration::ZERO)
        } else {
            tile(path)
        }
    })
}

/// Whether the request `path` asks for `tile`.
fn asks_for(path: &str, tile: TileId) -> bool {
    path.ends_with(&tile_path(tile))
}

/// How long a slow listener here takes to answer, so several requests are in flight at once.
const SLOW: Duration = Duration::from_millis(100);

/// A radius whose plan holds enough tiles that a keep has several in flight more than once.
const WIDE_RADIUS: f64 = 1_000.0;

/// The plan of [`WIDE_RADIUS`] around [`center`].
fn wide_plan() -> StreetsPlan {
    let plan = StreetsPlan::new(center(), WIDE_RADIUS).expect("a plan");
    assert!(plan.tiles().len() >= 3 * KEEP_PARALLEL as usize, "{}", plan.tiles().len());
    plan
}

/// The area every keep here keeps into, unless it says otherwise.
const AREA: u64 = 1;

/// The area [`AREA`]'s directory under `root`.
fn area(root: &Path) -> PathBuf {
    kept::area_dir(root, AREA)
}

/// Make what lies in the keep's own directory under `root` the area `id`, kept around `at` with
/// [`SMALL_RADIUS`] at `kept_unix`, as a keep that ended kept leaves it.
fn kept_area(root: &Path, id: u64, at: World, kept_unix: i64) {
    let plan = StreetsPlan::new(at, SMALL_RADIUS).expect("a plan");
    let when = SystemTime::UNIX_EPOCH + Duration::from_secs(kept_unix.unsigned_abs());
    kept::write_record(root, &record(&plan, (at, SMALL_RADIUS), when)).expect("a record");
    kept::promote(root, Target::Replace(id)).expect("promoted");
}

/// A tile no keep here plans, in the area [`AREA`] under `root`, as an earlier keep left it.
fn old_keep(root: &Path) -> TileId {
    let old = TileId { z: 3, x: 1, y: 2 };
    cache::save(&kept::next(root), old, &gzipped(&street_tile(9, false)), SystemTime::now())
        .expect("an old kept tile");
    kept_area(root, AREA, center(), 1_000);
    old
}

/// What the area [`AREA`] under `root` holds.
fn held(root: &Path) -> kept::Area {
    let areas = kept::areas(root).expect("listed");
    areas.into_iter().find(|area| area.id == AREA).expect("held")
}

/// The streets' directory under `dir`.
fn root_in(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("streets")
}

/// A keep of `plan` around [`center`] into [`AREA`] through `streets`' guard, with its cancel.
fn ask(plan: StreetsPlan, streets: &Streets) -> (StreetsAsk, Arc<AtomicBool>) {
    ask_into(plan, streets, (Target::Replace(AREA), center()), SystemTime::now())
}

/// A keep of `plan` around `area.1` into the area `area.0`, started at `now`, through `streets`'
/// guard, with its cancel.
fn ask_into(
    plan: StreetsPlan,
    streets: &Streets,
    (into, at): (Target, World),
    now: SystemTime,
) -> (StreetsAsk, Arc<AtomicBool>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let record = record(&plan, (at, SMALL_RADIUS), now);
    (StreetsAsk::new(plan, streets.guard(), Arc::clone(&cancel), (into, record)), cancel)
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
    let report = keep_streets(
        &root,
        &Client::new(&base),
        &ask,
        (BYTE_CAP, None, SystemTime::now()),
        |on, of| {
            told.push((on, of));
        },
    );
    let requests = server.join().unwrap();

    let count = u32::try_from(tiles.len()).unwrap();
    assert_eq!(report.end, End::Kept { tiles: Some(count), territories: false });
    assert_eq!((report.kept, report.skipped), (count, 0));
    assert_eq!(told, (0..=count).map(|on| (on, count)).collect::<Vec<_>>(), "none held fresh");
    assert_eq!(report.reused, 0);
    assert_eq!(requests.len(), tiles.len() + 1, "one request a tile, after the TileJSON");
    // The first goes alone, with the TileJSON; the rest run at once, so arrive in any order.
    assert!(requests[1].contains(&tile_path(tiles[0])), "{}", requests[1]);
    for &tile in &tiles {
        let asked = requests[1..].iter().filter(|request| request.contains(&tile_path(tile)));
        assert_eq!(asked.count(), 1, "{:?}", zxy(tile));
    }
    for &tile in &tiles {
        let saved = std::fs::read(cache::path(&area(&root), tile)).expect("kept");
        assert!(mvt::is_gzip(&saved), "kept gzipped");
        assert!(!cache::path(&root, tile).exists(), "apart from the saved tiles");
    }
    assert!(!kept::next(&root).exists(), "the keep's own directory became the kept area");
    assert_eq!(held(&root).tiles, count);
    assert_eq!(kept::areas(&root).unwrap().len(), 1, "one area");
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
        keep_streets(&root, &Client::new(&base), &ask, (cap, None, SystemTime::now()), |_, _| {});
    server.join().unwrap();

    assert_eq!(report.end, End::Capped { tiles: 2, of });
    assert!(report.bytes <= cap);
    assert!(!cache::path(&area(&root), old).exists(), "the old area is replaced");
    for tile in first {
        assert!(cache::path(&area(&root), tile).exists());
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
    let report =
        keep_streets(&root, &client, &ask, (BYTE_CAP, None, SystemTime::now()), |on, _| {
            // The listener goes after the first tile: the next request reaches nothing.
            if let Some(server) = server.take_if(|_| on == 1) {
                server.join().unwrap();
            }
        });

    assert_eq!(report.end, End::Unreached);
    assert_eq!(report.kept, 1);
    assert!(cache::path(&area(&root), old).exists(), "the old area stays");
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
    let report = keep_streets(
        &root,
        &Client::new(&base),
        &ask,
        (BYTE_CAP, None, SystemTime::now()),
        |on, _| {
            if on == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    server.join().unwrap();

    assert_eq!(report.end, End::Canceled);
    assert!(cache::path(&area(&root), old).exists(), "the old area stays");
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
    let report = keep_streets(
        &root,
        &Client::new(&base),
        &ask,
        (BYTE_CAP, None, SystemTime::now()),
        |_, _| {},
    );
    let requests = server.join().unwrap();

    let count = u32::try_from(tiles.len()).unwrap();
    assert_eq!(report.end, End::Kept { tiles: Some(count - 2), territories: false });
    assert_eq!(report.skipped, 2);
    assert_eq!(requests.len(), tiles.len() + 1, "not asked again");
    // The 404 is the first tile's, which goes alone; the 5xx is one of those run at once after.
    assert!(!cache::path(&area(&root), tiles[0]).exists());
    assert_eq!(held(&root).tiles, count - 2);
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

/// A keep of `plan` against a listener answering each tile with `tile`, over a kept area an earlier
/// keep left: its report, the paths asked for, the TileJSON's first, the earlier keep's tile and
/// the root.
fn kept_over_old(
    plan: StreetsPlan,
    tile: impl Fn(&str) -> Answer + Send + Sync + 'static,
    byte_cap: u64,
) -> (StreetsReport, Vec<String>, TileId, tempfile::TempDir) {
    let listener = tiles_served(tile);
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let old = old_keep(&root);
    let streets = Streets::new(true);
    let (ask, _) = ask(plan, &streets);
    let report = keep_streets(
        &root,
        &Client::new(&listener.base),
        &ask,
        (byte_cap, None, SystemTime::now()),
        |_, _| {},
    );
    (report, listener.finish().paths, old, dir)
}

/// The most tile requests a keep makes that ends at the `n`th answer: those `n`, and those handed
/// out while the last came back.
const fn asked_at_most(n: u32) -> usize {
    (n + KEEP_PARALLEL - 1) as usize
}

/// Whether the earlier keep's `old` tile is the whole kept area under `dir`'s root.
fn only_old_kept(dir: &tempfile::TempDir, old: TileId) -> bool {
    let root = root_in(dir);
    cache::path(&area(&root), old).exists() && walk(&root) == 1
}

#[test]
fn keep_streets_leaves_old_area_and_ends_refused_when_portal_answers_every_tile() {
    let (report, requests, old, dir) =
        kept_over_old(small_plan(), |_| (portal_page(), Duration::ZERO), BYTE_CAP);
    assert_eq!(report.end, End::Refused(Site::Streets));
    assert_eq!((report.kept, report.skipped), (0, FAILED_IN_A_ROW));
    let tiles = requests.len() - 1;
    assert!(tiles <= asked_at_most(FAILED_IN_A_ROW), "no tile asked past the run: {tiles}");
    assert!(only_old_kept(&dir, old), "nothing saved, and the old area stays");
}

#[test]
fn keep_streets_ends_refused_after_one_request_when_host_answers_429_or_403() {
    for status in ["429 Too Many Requests", "403 Forbidden"] {
        let (report, requests, old, dir) =
            kept_over_old(small_plan(), move |_| (bare(status), Duration::ZERO), BYTE_CAP);
        assert_eq!(report.end, End::Refused(Site::Streets), "{status}");
        // The first tile goes alone, with the TileJSON.
        assert_eq!(requests.len(), 2, "{status}: the TileJSON and one tile");
        assert!(only_old_kept(&dir, old), "{status}");
    }
}

#[test]
fn keep_streets_ends_refused_when_three_tiles_in_a_row_answer_5xx() {
    let errors = ["500 Internal Server Error", "502 Bad Gateway", "503 Service Unavailable"];
    let answered = std::sync::atomic::AtomicUsize::new(0);
    let (report, requests, old, dir) = kept_over_old(
        small_plan(),
        move |_| (bare(errors[answered.fetch_add(1, Ordering::SeqCst) % 3]), Duration::ZERO),
        BYTE_CAP,
    );
    assert_eq!(report.end, End::Refused(Site::Streets));
    assert!(requests.len() - 1 <= asked_at_most(FAILED_IN_A_ROW), "{}", requests.len());
    assert!(only_old_kept(&dir, old));
}

#[test]
fn keep_streets_leaves_old_area_when_every_tile_answers_404() {
    let (report, _, old, dir) =
        kept_over_old(small_plan(), |_| (bare("404 Not Found"), Duration::ZERO), BYTE_CAP);
    assert_eq!(report.end, End::Refused(Site::Streets));
    assert_eq!(report.kept, 0);
    assert!(only_old_kept(&dir, old));
}

#[test]
fn keep_streets_never_puts_keep_in_place_when_it_stops_with_no_tile_kept() {
    // The portal's page passes the byte cap before any tile is kept.
    let (report, requests, old, dir) =
        kept_over_old(small_plan(), |_| (portal_page(), Duration::ZERO), 1);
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
    cache::save(&kept::next(&root), tile, &gzipped(&street_tile(4, false)), now).unwrap();
    kept_area(&root, AREA, center(), 1_000);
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
    let report = keep_streets(
        &root,
        &Client::new(&base),
        &ask,
        (BYTE_CAP, None, SystemTime::now()),
        |on, _| {
            if on == 1 {
                let clear = streets.turn(false).expect("turned off");
                wartui_pager::streets::clear(&root, &clear);
            }
        },
    );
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
        cache::save(&area(&root), tile, &gzipped(&street_tile(2, false)), now).unwrap();
    }
    cache::trim(&root, 0).unwrap();
    for &tile in plan.tiles() {
        assert!(!cache::path(&root, tile).exists(), "the saved tiles go");
        assert!(cache::path(&area(&root), tile).exists(), "the kept ones stay");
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
        cache::save(&kept::next(&root), placed.tile, &body, now).unwrap();
    }
    kept_area(&root, AREA, center(), 1_000);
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
        None,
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
        cache::save(&kept::next(&root), tile, &body, now).unwrap();
    }
    let kept_unix = wartui_pager::keep::unix(now);
    kept_area(&root, AREA, center(), kept_unix);
    let later = now + Duration::from_secs(3 * 86_400);
    let surveyed = survey(Some(&root), None, (center(), SMALL_RADIUS), false, later);
    let tiles = u32::try_from(small_plan().tiles().len()).unwrap();
    let bytes = body.len() as u64 * u64::from(tiles);
    let [kept] = &surveyed.areas[..] else { panic!("one area: {:?}", surveyed.areas) };
    assert_eq!((kept.id, kept.tiles, kept.bytes), (AREA, tiles, bytes));
    assert_eq!((kept.kept_unix, kept.meters, kept.center), (kept_unix, 100, center()));
    assert!(kept.age >= Duration::from_secs(3 * 86_400));
    assert_eq!((surveyed.keyed, surveyed.requests), (false, None));
    assert!(surveyed.free.is_some_and(|free| free > 0), "the disk's free space is read");
    let nothing = survey(Some(dir.path()), None, (center(), SMALL_RADIUS), false, now);
    assert_eq!(nothing.areas, []);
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
    let fetch = Some(u32::try_from(tiles.len()).unwrap());
    let started = started_line(Some(&plan), (fetch, (Placement::Add, 0)), Some(Some(12)));
    let (ask, _) = ask(plan, &streets);
    let mut report = None;
    let log = logged(|| {
        report = Some(keep_streets(
            &root,
            &Client::new(&base),
            &ask,
            (BYTE_CAP, None, SystemTime::now()),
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
            "keep for offline started: streets zoom 9-14, {0} tiles, {0} to fetch, area 1 of 5, \
             adds, territories 12 requests",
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
    let added = (None, (Placement::Add, 0));
    assert_eq!(
        started_line(None, added, Some(None)),
        "keep for offline started: streets off, territories, requests unknown"
    );
    let plan = small_plan();
    let line = started_line(Some(&plan), added, None);
    assert!(line.ends_with("territories off"), "{line}");
}

#[test]
fn keep_started_line_says_what_keep_does_to_areas_when_it_adds_or_replaces() {
    let plan = small_plan();
    let tiles = plan.tiles().len();
    let line = |placed| started_line(Some(&plan), (None, placed), None);
    let near = Placement::Replace { id: 2, why: Why::Near };
    let oldest = Placement::Replace { id: 4, why: Why::Oldest };
    assert_eq!(
        line((Placement::Add, 2)),
        format!(
            "keep for offline started: streets zoom 9-14, {tiles} tiles, area 3 of 5, adds, \
             territories off"
        )
    );
    assert!(line((near, 3)).contains(&format!("{tiles} tiles, replaces the nearby area,")));
    assert!(line((oldest, 5)).contains(&format!("{tiles} tiles, replaces the oldest,")));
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

/// A synthetic place far from [`center`], which no keep here reaches.
fn elsewhere() -> World {
    World::of(TrailPoint { lat: 10.0, lon: 20.0 })
}

/// The area `id` of 80 km around `at`, kept `days` ago, holding `tiles` and `bytes`.
fn area_now(id: u64, at: World, days: u64, (tiles, bytes): (u32, u64)) -> AreaNow {
    let age = Duration::from_secs(days * 86_400);
    let kept_unix = 1_800_000_000 - i64::try_from(age.as_secs()).unwrap();
    AreaNow { id, tiles, bytes, age, kept_unix, meters: 80_000, center: at }
}

/// A survey with a key or not, 12 requests with one, and `areas`.
fn surveyed_with(keyed: bool, areas: Vec<AreaNow>) -> Survey {
    let requests = keyed.then_some(12);
    Survey { keyed, requests, areas, free: None, fetch: None, unkept: None }
}

/// The Keep page around [`center`], as the loop surveys it: a key, 12 requests, and one area kept
/// elsewhere.
fn keep_page(keyed: bool) -> UiState {
    keep_page_with(surveyed_with(keyed, vec![area_now(1, elsewhere(), 3, (2_480, 31_200_000))]))
}

/// The Keep page around [`center`], surveyed as `survey`.
fn keep_page_with(survey: Survey) -> UiState {
    let mut ui = panned();
    ui.on_input(Buttons::A, EventKind::Press, 0, None);
    assert_eq!(ui.on_tick(KEEP_HOLD_MS), Effect::OpenKeep);
    ui.surveyed(ui.keep_generation(), survey);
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
    assert_eq!(ui.keep_line().as_deref(), Some("saving for offline: 340 of 2,480"));
    let shown = texts(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains(&"saving for offline: 340 of 2,480".to_owned()), "{shown:?}");
    ui.keep_ended(End::Kept { tiles: Some(2_480), territories: true }, 5_000);
    assert_eq!(ui.keep_line().as_deref(), Some("saved for offline: 2,480 tiles, territories"));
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
        "saved now: 1 of 5 areas, 31.2 MB",
        "saving here adds an area",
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
    for line in ["saving territories: 3 of 12", wording::KEEP_CANCEL_HINT] {
        assert!(shown.iter().any(|text| text == line), "{line} in {shown:?}");
    }
}

#[test]
fn screen_shows_how_keep_ended_when_it_ended() {
    let mut ui = keep_page(true);
    start_keep(&mut ui, Progress { part: Part::Streets, on: 3, of: 10 });
    ui.keep_ended(End::Unreached, 0);
    let shown = page_texts(&ui).join(" ");
    assert!(shown.contains("download stopped: no network"), "{shown}");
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

/// The widest values the Keep page's lines can hold: every area kept, each full, long ago and far.
fn worst_areas() -> Vec<AreaNow> {
    let far = World::of(TrailPoint { lat: -40.0, lon: 140.0 });
    (1..=KEPT_AREAS as u64)
        .map(|id| AreaNow { meters: 400_000, ..area_now(id, far, 999, (TILE_CAP, BYTE_CAP)) })
        .collect()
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
        wording::keep_held(&worst_areas()),
        wording::KEEP_NOTHING_KEPT.to_owned(),
    ];
    // What a keep does to the areas is wrapped, in two lines at most.
    let at = center();
    let near = |days| vec![area_now(1, at, days, (TILE_CAP, BYTE_CAP))];
    for survey in [
        surveyed_with(false, worst_areas()),
        surveyed_with(false, near(999)),
        surveyed_with(false, near(0)),
        surveyed_with(false, Vec::new()),
        Survey { free: Some(ROOM_NEEDED - 1), ..surveyed_with(false, Vec::new()) },
        Survey { free: Some(0), ..surveyed_with(false, Vec::new()) },
    ] {
        let next = wording::keep_next(&survey, at);
        let w = fonts.width(&wording::ascii(&next), Fonts::BODY);
        assert!(w <= 2 * room - 60, "{w} px over two lines of {room}: {next}");
    }
    for (on, survey) in [
        (true, None),
        (false, None),
        (true, Some(surveyed_with(false, Vec::new()))),
        (true, Some(Survey { requests: Some(999), ..surveyed_with(true, Vec::new()) })),
        (true, Some(Survey { requests: None, ..surveyed_with(true, Vec::new()) })),
    ] {
        lines.push(wording::keep_territories(on, survey.as_ref()));
    }
    for line in lines {
        let w = fonts.width(&wording::ascii(&line), Fonts::BODY);
        assert!(w <= room, "{w} px over {room}: {line}");
    }
    // Drawn, nothing is cut or dropped, whatever the keep says below the lines.
    let survey = surveyed_with(false, worst_areas());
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
        ui.surveyed(ui.keep_generation(), survey.clone());
        let said = ui.keeping.map_or_else(
            || wording::keep_ended(ui.keep_end.expect("an end")),
            wording::keep_progress,
        );
        let shown = page_texts(&ui);
        assert!(shown.iter().all(|text| !text.ends_with("...")), "{shown:?}");
        assert!(shown.join(" ").contains(&said), "{said} in {shown:?}");
        let oldest = "5 areas saved; saving here replaces the oldest, saved 999 days ago";
        assert!(shown.join(" ").contains(oldest), "{shown:?}");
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
        Survey { requests: Some(0), ..surveyed_with(true, Vec::new()) },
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
    keep_streets(
        &root,
        &Client::new(&base),
        &first,
        (BYTE_CAP, None, SystemTime::now()),
        |_, _| {},
    );
    server.join().unwrap();

    let (base, server) = silent();
    let (again, _) = ask(small_plan(), &streets);
    let mut told = Vec::new();
    let report = keep_streets(
        &root,
        &Client::new(&base),
        &again,
        (BYTE_CAP, None, SystemTime::now()),
        |on, of| {
            told.push((on, of));
        },
    );

    assert!(server.join().unwrap().is_empty(), "no request");
    assert_eq!(report.end, End::Kept { tiles: Some(count), territories: false });
    assert_eq!((report.kept, report.reused, report.skipped), (count, count, 0));
    assert!(told.iter().all(|&told| told == (0, 0)), "nothing to fetch: {told:?}");
    for &tile in &tiles {
        assert!(cache::path(&area(&root), tile).exists(), "the same tiles kept");
    }
    assert_eq!(held(&root).tiles, count);
}

#[test]
fn keep_streets_fetches_tile_again_when_copy_is_older_than_refresh_age() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    let tiles = hold_plan(&kept::next(&root), now);
    kept_area(&root, AREA, center(), 1_000);
    let stale = now - cache::REFRESH_AGE - Duration::from_secs(86_400);
    cache::save(&area(&root), tiles[0], &gzipped(&street_tile(5, false)), stale).unwrap();
    let (base, server) = serve(|base| answers(base, 1));
    let streets = Streets::new(true);
    let (ask, _) = ask(small_plan(), &streets);
    let report = keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, None, now), |_, _| {});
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
    let report = keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, None, now), |_, _| {});

    assert!(server.join().unwrap().is_empty(), "no request");
    let count = u32::try_from(tiles.len()).unwrap();
    assert_eq!(report.end, End::Kept { tiles: Some(count), territories: false });
    assert_eq!(report.reused, count);
    for &tile in &tiles {
        assert!(cache::path(&area(&root), tile).exists(), "kept");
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
    keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, None, now), |_, _| {});
    server.join().unwrap();

    let modified = |path: PathBuf| std::fs::metadata(path).unwrap().modified().unwrap();
    for &tile in &tiles {
        let kept_at = modified(cache::path(&area(&root), tile));
        assert_eq!(kept_at, modified(cache::path(&root, tile)), "{:?}", zxy(tile));
    }
    // The area's age is the keep's, not its tiles': a keep that reused old tiles is kept now.
    let surveyed = survey(Some(&root), None, (center(), SMALL_RADIUS), false, now);
    assert_eq!(surveyed.areas.first().map(|area| area.age), Some(Duration::ZERO));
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
        let report = keep_streets(&root, &Client::new(&base), &ask, (cap, None, now), |_, _| {});

        assert!(server.join().unwrap().is_empty(), "{keep}: no request");
        assert_eq!(report.end, End::Capped { tiles: 2, of }, "{keep}");
        assert_eq!(report.reused, 2, "{keep}");
        assert!(report.bytes <= cap, "{keep}");
        assert_eq!(held(&root).tiles, 2, "{keep}");
    }
}

#[test]
fn keep_streets_leaves_no_file_when_streets_turn_off_mid_reuse() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let now = SystemTime::now();
    hold_plan(&kept::next(&root), now);
    kept_area(&root, AREA, center(), 1_000);
    let (base, server) = silent();
    let mut streets = Streets::new(true);
    let (ask, _) = ask(small_plan(), &streets);
    let mut told = 0;
    let report = keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, None, now), |_, _| {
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
    let kept = area_now(1, page_of(&ui).center, 0, (816, 19_400_000));
    ui.surveyed(
        ui.keep_generation(),
        Survey {
            keyed: true,
            requests: Some(0),
            areas: vec![kept],
            free: None,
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
            Survey { keyed: true, requests, areas: vec![kept], free: None, fetch, unkept: fetch },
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
    // Fetched: the large tile is the third, and comes back after the second, which is in flight
    // beside it.
    let (small_body, large_body) = (small.clone(), large.clone());
    let listener = tiles_served(move |path| {
        let (body, delay) =
            if asks_for(path, third) { (&large_body, SLOW) } else { (&small_body, Duration::ZERO) };
        let header = "Content-Type: application/x-protobuf\r\n".to_owned();
        (("200 OK", header, body.clone()), delay)
    });
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let streets = Streets::new(true);
    let (fetched, _) = ask(small_plan(), &streets);
    let report = keep_streets(
        &root,
        &Client::new(&listener.base),
        &fetched,
        (cap, None, SystemTime::now()),
        |_, _| {},
    );
    listener.finish();
    assert_eq!(report.end, End::Capped { tiles: 2, of }, "fetched");
    assert_eq!(report.bytes, 2 * s, "fetched");
    assert!(!cache::path(&area(&root), third).exists(), "fetched: dropped, not saved");
    assert!(held(&root).bytes <= cap, "fetched");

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
    let report = keep_streets(&root, &Client::new(&base), &reused, (cap, None, now), |_, _| {});
    assert!(server.join().unwrap().is_empty());
    assert_eq!(report.end, End::Capped { tiles: 2, of }, "reused");
    assert_eq!(report.bytes, 2 * s, "reused");
    assert!(!cache::path(&area(&root), third).exists(), "reused: not linked");
}

// Several requests at once.

/// A keep of `plan` into [`AREA`] under `dir`'s root, against `listener`, within `byte_cap`, with
/// `progress`: its report and what the listener saw.
fn kept_against(
    dir: &tempfile::TempDir,
    (plan, listener): (StreetsPlan, Listener),
    byte_cap: u64,
    progress: impl FnMut(u32, u32, &AtomicBool),
) -> (StreetsReport, crate::common::streets::Seen) {
    let mut progress = progress;
    let streets = Streets::new(true);
    let (ask, cancel) = ask(plan, &streets);
    let report = keep_streets(
        &root_in(dir),
        &Client::new(&listener.base),
        &ask,
        (byte_cap, None, SystemTime::now()),
        |on, of| progress(on, of, &cancel),
    );
    (report, listener.finish())
}

#[test]
fn keep_streets_runs_keep_parallel_requests_at_most_when_answers_take_time() {
    assert_eq!(KEEP_PARALLEL, wartui_app::openfreemap::PARALLEL - 1, "one left for the map");
    let plan = wide_plan();
    let tiles = plan.tiles().to_vec();
    let dir = tempfile::tempdir().unwrap();
    let listener = tiles_served(|_| (tile_answer(), SLOW));
    let (report, seen) = kept_against(&dir, (plan, listener), BYTE_CAP, |_, _, _| {});

    assert!(seen.most <= KEEP_PARALLEL as usize, "{}", seen.most);
    assert!(seen.most > 1, "several at once");
    let count = u32::try_from(tiles.len()).unwrap();
    assert_eq!(report.end, End::Kept { tiles: Some(count), territories: false });
    assert_eq!(seen.paths.iter().filter(|path| *path == "/planet").count(), 1, "one TileJSON");
    assert_eq!(seen.paths.len(), tiles.len() + 1, "one request a tile");
    let root = root_in(&dir);
    for &tile in &tiles {
        assert!(cache::path(&area(&root), tile).exists(), "{:?}", zxy(tile));
    }
    assert_eq!(held(&root).tiles, count, "the plan, whole");
}

#[test]
fn keep_streets_hands_out_no_tile_after_429_when_tiles_are_in_flight() {
    let plan = wide_plan();
    let tiles = plan.tiles().to_vec();
    // The third tile is refused at once, while the second and the fourth are still answered.
    let refused = tiles[2];
    let (report, requests, old, dir) = kept_over_old(
        plan,
        move |path| {
            if asks_for(path, refused) {
                (bare("429 Too Many Requests"), Duration::ZERO)
            } else {
                (tile_answer(), SLOW)
            }
        },
        BYTE_CAP,
    );

    assert_eq!(report.end, End::Refused(Site::Streets));
    // The first alone, then three at once, and none once the 429 came back.
    assert_eq!(requests.len() - 1, 1 + KEEP_PARALLEL as usize, "{}", requests.len());
    for &tile in &tiles[..=KEEP_PARALLEL as usize] {
        assert!(requests.iter().any(|path| asks_for(path, tile)), "{:?}", zxy(tile));
    }
    assert!(only_old_kept(&dir, old), "what was in flight is dropped, and the old area stays");
}

#[test]
fn keep_streets_never_passes_byte_cap_when_tiles_are_in_flight() {
    let plan = wide_plan();
    let of = u32::try_from(plan.tiles().len()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let listener = tiles_served(|_| (tile_answer(), SLOW));
    // Room for a few of the plan's tiles.
    let cap = street_tile(5, false).len() as u64 * 9 / 2;
    let (report, seen) = kept_against(&dir, (plan, listener), cap, |_, _, _| {});

    assert!(matches!(report.end, End::Capped { of: planned, .. } if planned == of), "{report:?}");
    assert!(report.bytes <= cap);
    assert!(held(&root_in(&dir)).bytes <= cap);
    assert!(seen.most > 1, "several at once");
    // Each tile asked for fits beside those in flight: none is fetched to be dropped.
    assert_eq!(seen.paths.len() - 1, report.kept as usize);
}

#[test]
fn keep_streets_hands_out_no_tile_after_cancel_when_tiles_are_in_flight() {
    let dir = tempfile::tempdir().unwrap();
    let listener = tiles_served(|_| (tile_answer(), SLOW));
    let (report, seen) = kept_against(&dir, (wide_plan(), listener), BYTE_CAP, |on, _, cancel| {
        if on == 2 {
            cancel.store(true, Ordering::Relaxed);
        }
    });

    assert_eq!(report.end, End::Canceled);
    // The first alone, then three at once; canceled as the second came back, nothing more.
    assert_eq!(seen.paths.len() - 1, 1 + KEEP_PARALLEL as usize);
    assert_eq!(walk(&root_in(&dir)), 0, "the keep's own tiles go");
}

#[test]
fn keep_streets_ends_refused_when_three_answers_in_a_row_fail_with_tiles_in_flight() {
    let first = wide_plan().tiles()[0];
    // The first tile is kept; every later one fails, slowly, so several are in flight.
    let (report, requests, old, dir) = kept_over_old(
        wide_plan(),
        move |path| {
            if asks_for(path, first) {
                (tile_answer(), Duration::ZERO)
            } else {
                (bare("503 Service Unavailable"), SLOW)
            }
        },
        BYTE_CAP,
    );

    assert_eq!(report.end, End::Refused(Site::Streets));
    assert_eq!((report.kept, report.skipped), (1, FAILED_IN_A_ROW));
    assert!(requests.len() - 1 <= 1 + asked_at_most(FAILED_IN_A_ROW), "{}", requests.len());
    assert!(only_old_kept(&dir, old), "a keep refused leaves the old area");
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
    Survey {
        keyed: true,
        requests: Some(0),
        areas: Vec::new(),
        free: None,
        fetch: Some(5),
        unkept: Some(5),
    }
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
            assert!(shown.iter().any(|text| text == "saving for offline: 3 of 10"), "{shown:?}");
            assert!(shown.iter().any(|text| text == wording::KEEP_CANCEL_HINT), "{shown:?}");
            ui.keep_ended(kept, 30_000);
        }
        let shown = page_texts(&ui);
        assert!(shown.iter().any(|text| text == wording::KEEP_HINT), "{running}: {shown:?}");
        assert!(!shown.join(" ").contains("saved for offline"), "{running}: {shown:?}");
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
    // Kept: the area near the center holds the plan.
    hold_plan(&kept::next(&root), now);
    kept_area(&root, AREA, center(), 1_000);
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

// Several areas: where a keep goes, what it replaces, and removal.

/// The plan of [`SMALL_RADIUS`] around `at`.
fn plan_at(at: World) -> StreetsPlan {
    StreetsPlan::new(at, SMALL_RADIUS).expect("a plan")
}

/// Keep [`SMALL_RADIUS`] around `at` under `root` against a local listener, as the loop does: into
/// the area the kept areas place it in, with `free` bytes on the disk. Returns the report and the
/// requests the listener saw.
fn keep_at(
    root: &Path,
    streets: &Streets,
    at: World,
    free: Option<u64>,
) -> (StreetsReport, Vec<String>) {
    let now = SystemTime::now();
    let plan = plan_at(at);
    // The listener answers the tiles the keep fetches, and the TileJSON before any.
    let due = streets_to_fetch(root, &plan, now) as usize;
    let room = free.is_none_or(|free| free >= ROOM_NEEDED);
    let fetched = if room { due } else { 0 };
    let (base, server) =
        serve(|base| if fetched == 0 { Vec::new() } else { answers(base, fetched) });
    let areas = areas_now(root, now);
    let (ask, _) = ask_into(plan, streets, (target(placement(&areas, at)), at), now);
    let report = keep_streets(root, &Client::new(&base), &ask, (BYTE_CAP, free, now), |_, _| {});
    (report, server.join().unwrap())
}

/// A synthetic place a few hundred kilometers from [`center`] and from every other `place(i)`.
fn place(i: u32) -> World {
    World::of(TrailPoint { lat: 10.0 * f64::from(i), lon: 20.0 })
}

/// Areas 1 to [`KEPT_AREAS`] under `root`, each one tile at [`place`] of its id, kept on the
/// day of its id but area 3, kept first.
fn five_areas(root: &Path) {
    for id in 1..=KEPT_AREAS as u64 {
        let tile = TileId { z: 3, x: 1, y: u32::try_from(id).unwrap() };
        let body = gzipped(&street_tile(id, false));
        cache::save(&kept::next(root), tile, &body, SystemTime::now()).expect("a tile");
        let day = if id == 3 { 0 } else { i64::try_from(id).unwrap() };
        kept_area(root, id, place(u32::try_from(id).unwrap()), 1_000_000 + day * 86_400);
    }
}

/// The ids and centers of the areas under `root`, by id.
fn ids_at(root: &Path) -> Vec<(u64, World)> {
    let mut ids: Vec<(u64, World)> =
        kept::areas(root).unwrap().iter().map(|area| (area.id, area.record.center)).collect();
    ids.sort_by_key(|&(id, _)| id);
    ids
}

#[test]
fn keep_streets_adds_area_and_both_draw_offline_when_second_keep_is_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let streets = Streets::new(true);
    let (first, _) = keep_at(&root, &streets, center(), None);
    let (second, _) = keep_at(&root, &streets, elsewhere(), None);

    assert!(matches!(first.end, End::Kept { .. }), "{:?}", first.end);
    assert!(matches!(second.end, End::Kept { .. }), "{:?}", second.end);
    assert_eq!(ids_at(&root), [(1, center()), (2, elsewhere())]);
    // No listener now: every tile of both reads from its area.
    let now = SystemTime::now();
    for at in [center(), elsewhere()] {
        for &tile in plan_at(at).tiles() {
            assert!(matches!(read(&root, tile, now), Read::Loaded { stale: false, .. }));
        }
    }
}

#[test]
fn keep_streets_replaces_near_area_alone_when_keep_is_near_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let old = old_keep(&root);
    let other = TileId { z: 3, x: 4, y: 4 };
    cache::save(&kept::next(&root), other, &gzipped(&street_tile(7, false)), SystemTime::now())
        .unwrap();
    kept_area(&root, 2, elsewhere(), 2_000);
    let streets = Streets::new(true);
    let areas = areas_now(&root, SystemTime::now());
    assert_eq!(placement(&areas, center()), Placement::Replace { id: AREA, why: Why::Near });
    let (report, _) = keep_at(&root, &streets, center(), None);

    assert!(matches!(report.end, End::Kept { .. }), "{:?}", report.end);
    assert_eq!(ids_at(&root), [(AREA, center()), (2, elsewhere())]);
    assert!(!cache::path(&area(&root), old).exists(), "the near area is replaced");
    assert!(cache::path(&kept::area_dir(&root, 2), other).exists(), "the other stays");
}

#[test]
fn keep_streets_replaces_oldest_when_five_are_kept_and_none_is_near() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    five_areas(&root);
    let streets = Streets::new(true);
    let (report, _) = keep_at(&root, &streets, center(), None);

    assert!(matches!(report.end, End::Kept { .. }), "{:?}", report.end);
    let ids = ids_at(&root);
    assert_eq!(ids.len(), KEPT_AREAS);
    assert_eq!(ids[2], (3, center()), "area 3, kept first, holds the new keep");
    for (id, at) in ids.into_iter().filter(|&(id, _)| id != 3) {
        assert_eq!(at, place(u32::try_from(id).unwrap()), "area {id} stays");
    }
    assert_eq!(held(&root).tiles, 1, "area 1's tile stays");
}

#[test]
fn keep_streets_leaves_every_area_when_keep_fails_or_is_canceled_with_five_kept() {
    for cancel in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = root_in(&dir);
        five_areas(&root);
        let before = ids_at(&root);
        let streets = Streets::new(true);
        let plan = small_plan();
        let areas = areas_now(&root, SystemTime::now());
        let into = target(placement(&areas, center()));
        let (base, server) = serve(|base| answers(base, 1));
        let mut server = Some(server);
        let (ask, canceled) = ask_into(plan, &streets, (into, center()), SystemTime::now());
        let client = Client::new(&base);
        let report =
            keep_streets(&root, &client, &ask, (BYTE_CAP, None, SystemTime::now()), |on, _| {
                if on == 1 {
                    canceled.store(cancel, Ordering::Relaxed);
                    // Uncanceled, the listener goes: the next request reaches nothing.
                    if let Some(server) = server.take_if(|_| !cancel) {
                        server.join().unwrap();
                    }
                }
            });
        if let Some(server) = server {
            server.join().unwrap();
        }

        let end = if cancel { End::Canceled } else { End::Unreached };
        assert_eq!(report.end, end);
        assert_eq!(ids_at(&root), before, "{end:?}: every area stays");
        assert_eq!(walk(&root), KEPT_AREAS, "{end:?}: one tile each, and none of the keep's");
    }
}

#[test]
fn keep_streets_ends_no_room_with_no_request_when_free_space_is_under_floor() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    old_keep(&root);
    let streets = Streets::new(true);
    let (base, server) = silent();
    let (ask, _) = ask(small_plan(), &streets);
    let mut told = Vec::new();
    let free = Some(ROOM_NEEDED - 1);
    let log = logged(|| {
        let now = SystemTime::now();
        let report =
            keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, free, now), |on, of| {
                told.push((on, of));
            });
        assert_eq!(report.end, End::NoRoom);
        assert_eq!((report.kept, report.bytes), (0, 0));
    });

    assert!(server.join().unwrap().is_empty(), "no request");
    assert!(told.is_empty(), "no progress");
    assert_eq!(walk(&root), 1, "the area stays, and nothing else is written");
    assert!(log.contains(&(ROOM_NEEDED - 1).to_string()), "the free bytes: {log}");
    // Exactly the floor is room enough.
    let (report, _) = keep_at(&root, &streets, center(), Some(ROOM_NEEDED));
    assert!(matches!(report.end, End::Kept { .. }), "{:?}", report.end);
}

#[test]
fn keep_survey_reads_no_room_when_free_space_is_under_floor() {
    let survey = |free| Survey { free, ..surveyed_with(false, Vec::new()) };
    assert!(survey(None).room(), "unknown: a keep may try");
    assert!(survey(Some(ROOM_NEEDED)).room());
    assert!(!survey(Some(ROOM_NEEDED - 1)).room());
    // The floor is the capture's reserve and a whole keep's bytes.
    assert_eq!(ROOM_NEEDED, wartui_core::space::RESERVE + BYTE_CAP);
}

#[test]
fn kept_remove_leaves_other_areas_drawn_when_one_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let streets = Streets::new(true);
    keep_at(&root, &streets, center(), None);
    keep_at(&root, &streets, elsewhere(), None);
    let mut removed = Ok(());
    assert!(streets.guard().write(&root, || removed = kept::remove(&root, 1)));
    removed.unwrap();

    assert_eq!(ids_at(&root), [(2, elsewhere())]);
    let now = SystemTime::now();
    for &tile in plan_at(center()).tiles() {
        assert!(matches!(read(&root, tile, now), Read::Missing(_)), "removed");
    }
    for &tile in plan_at(elsewhere()).tiles() {
        assert!(matches!(read(&root, tile, now), Read::Loaded { .. }), "kept");
    }
    // The next add takes the free id.
    let areas = areas_now(&root, now);
    assert_eq!(target(placement(&areas, center())), Target::Add);
    keep_at(&root, &streets, center(), None);
    assert_eq!(ids_at(&root), [(1, center()), (2, elsewhere())]);
}

#[test]
fn keep_streets_adds_area_past_kept_one_when_add_is_planned_against_no_areas() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let old = old_keep(&root);
    // A listing that failed reads as no area: the keep is planned as an add against none.
    let into = target(placement(&[], elsewhere()));
    assert_eq!(into, Target::Add);
    let streets = Streets::new(true);
    let now = SystemTime::now();
    let plan = plan_at(elsewhere());
    let due = streets_to_fetch(&root, &plan, now) as usize;
    let (base, server) = serve(|base| answers(base, due));
    let (ask, _) = ask_into(plan, &streets, (into, elsewhere()), now);
    let report = keep_streets(&root, &Client::new(&base), &ask, (BYTE_CAP, None, now), |_, _| {});
    server.join().unwrap();

    assert!(matches!(report.end, End::Kept { .. }), "{:?}", report.end);
    assert_eq!(ids_at(&root), [(AREA, center()), (2, elsewhere())]);
    assert!(cache::path(&area(&root), old).exists(), "area 1 whole");
    assert_eq!(held(&root).record.kept_unix, 1_000);
}

#[test]
fn streets_clear_removes_every_area_when_streets_turn_off() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    five_areas(&root);
    let mut streets = Streets::new(true);
    let clear = streets.turn(false).expect("turned off");
    wartui_pager::streets::clear(&root, &clear);
    assert_eq!(walk(&root), 0);
    assert_eq!(kept::areas(&root).unwrap_or_default().len(), 0);
}

#[test]
fn keep_area_prints_no_center_when_debugged() {
    let at = World::of(TrailPoint { lat: 10.0, lon: 20.0 });
    let area = area_now(4, at, 3, (2_480, 31_200_000));
    let survey = surveyed_with(true, vec![area]);
    let plan = plan_at(at);
    let record = record(&plan, (at, 80_000.0), SystemTime::UNIX_EPOCH);
    for printed in [format!("{area:?}"), format!("{survey:?}"), format!("{record:?}")] {
        for part in [at.x.to_string(), at.y.to_string(), "10.0".to_owned(), "20.0".to_owned()] {
            assert!(!printed.contains(&part), "{part}: {printed}");
        }
        assert!(!printed.contains("center"), "{printed}");
    }
}

#[test]
fn keep_streets_logs_no_center_when_keeps_add_and_replace_at_trace() {
    let dir = tempfile::tempdir().unwrap();
    let root = root_in(&dir);
    let streets = Streets::new(true);
    let log = logged(|| {
        keep_at(&root, &streets, elsewhere(), None);
        keep_at(&root, &streets, elsewhere(), None);
        let now = SystemTime::now();
        let surveyed = survey(Some(&root), None, (elsewhere(), SMALL_RADIUS), false, now);
        assert_eq!(surveyed.areas.len(), 1, "the second replaced the first");
    });
    let at = elsewhere();
    for part in [at.x.to_string(), at.y.to_string(), "10.0".to_owned(), "20.0".to_owned()] {
        assert!(!log.contains(&part), "{part}: {log}");
    }
    for &tile in plan_at(at).tiles() {
        assert!(!log.contains(&format!("{}/{}", tile.x, tile.y)), "{log}");
    }
}

// The Keep page among areas, and Saved areas.

#[test]
fn screen_shows_what_keep_does_when_it_adds_replaces_or_has_no_room() {
    let near = area_now(2, center(), 3, (2_480, 31_200_000));
    let full: Vec<AreaNow> =
        (1..=5).map(|id| area_now(id, place(id as u32), 20 - id, (1, 1))).collect();
    let no_room = Survey { free: Some(280_400_000), ..surveyed_with(true, Vec::new()) };
    for (survey, line, hint) in [
        (surveyed_with(true, Vec::new()), "saving here adds an area", wording::KEEP_HINT),
        (
            surveyed_with(true, vec![near]),
            "saving here replaces the area saved 3 days ago",
            wording::KEEP_HINT,
        ),
        (
            surveyed_with(true, full),
            "5 areas saved; saving here replaces the oldest, saved 19 days ago",
            wording::KEEP_HINT,
        ),
        (no_room, "not enough space: 280 MB free, saving needs 319 MB", wording::KEEP_NOTHING_HINT),
    ] {
        let mut ui = keep_page_with(survey);
        let shown = page_texts(&ui);
        assert!(shown.join(" ").contains(line), "{line} in {shown:?}");
        assert!(shown.iter().any(|text| text == hint), "{hint} in {shown:?}");
        let pressed = ui.on_button(Buttons::A, None);
        let starts = hint == wording::KEEP_HINT;
        assert_eq!(pressed, if starts { Effect::StartKeep } else { Effect::None }, "{line}");
    }
}

#[test]
fn ui_state_keeps_territories_alone_when_no_room_and_streets_are_off() {
    // No room is the streets': territories alone still keep.
    let mut ui = keep_page_with(Survey { free: Some(0), ..surveyed_with(true, Vec::new()) });
    ui.pager_streets = false;
    assert!(!page_texts(&ui).join(" ").contains("not enough space"));
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartKeep);
}

/// Saved areas, opened from the Keep page with `areas` surveyed, and `areas` read.
fn kept_areas_page(areas: Vec<AreaNow>) -> UiState {
    let mut ui = keep_page_with(surveyed_with(true, areas.clone()));
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::OpenKeptAreas);
    ui.kept_areas(areas);
    ui
}

/// The Saved areas page `ui` shows.
fn areas_of(ui: &UiState) -> &KeptAreasPage {
    let Screen::KeptAreas(page) = &ui.screen else { panic!("kept areas, not {:?}", ui.screen) };
    page
}

/// Three areas, newest first: here, 3 days ago, and far, 10 and 20 days ago.
fn three_areas() -> Vec<AreaNow> {
    vec![
        area_now(2, center(), 3, (2_475, 31_200_000)),
        area_now(1, elsewhere(), 10, (900, 12_000_000)),
        area_now(3, place(5), 20, (3_000, 50_000_000)),
    ]
}

#[test]
fn screen_shows_kept_areas_rows_when_areas_are_kept() {
    let ui = kept_areas_page(three_areas());
    let shown = page_texts(&ui);
    let rows: Vec<&String> = shown.iter().filter(|text| text.starts_with("saved ")).collect();
    assert_eq!(rows.len(), 3, "{shown:?}");
    assert_eq!(rows[0], "saved 3 days ago, 80 km, 31.2 MB, here");
    assert!(rows[1].starts_with("saved 10 days ago, 80 km, 12.0 MB, "), "{shown:?}");
    assert!(rows[1].ends_with(" km away"), "{shown:?}");
    for line in [wording::AREAS_TITLE, "1 of 3", wording::AREAS_HINT] {
        assert!(shown.iter().any(|text| text == line), "{line} in {shown:?}");
    }
    assert!(shown.iter().all(|text| !text.ends_with("...")), "{shown:?}");
}

#[test]
fn screen_shows_kept_areas_whole_when_five_are_kept_at_widest() {
    let mut ui = kept_areas_page(worst_areas());
    for i in 0..KEPT_AREAS {
        let shown = page_texts(&ui);
        assert!(shown.iter().all(|text| !text.ends_with("...")), "{shown:?}");
        assert!(shown.iter().any(|text| *text == format!("{} of 5", i + 1)), "{shown:?}");
        let rows = shown.iter().filter(|text| text.starts_with("saved ")).count();
        assert!(rows >= 4, "{rows} rows: {shown:?}");
        ui.on_button(Buttons::DOWN, None);
    }
}

/// Saved areas, opened from a Keep page whose survey is not in yet, the areas not read either.
fn kept_areas_unread() -> UiState {
    let mut ui = panned();
    ui.on_input(Buttons::A, EventKind::Press, 0, None);
    assert_eq!(ui.on_tick(KEEP_HOLD_MS), Effect::OpenKeep);
    assert_eq!(page_of(&ui).survey, None);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::OpenKeptAreas);
    ui
}

#[test]
fn ui_state_reads_kept_areas_when_opened_before_keep_page_survey_is_in() {
    let mut ui = kept_areas_unread();
    assert_eq!(areas_of(&ui).list, None, "reading");
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None, "nothing to remove yet");
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None);
    assert!(!areas_of(&ui).confirming);
    // The Keep page's survey, in late, is that page's alone.
    ui.surveyed(ui.keep_generation(), surveyed_with(true, Vec::new()));
    assert_eq!(areas_of(&ui).list, None);
    ui.kept_areas(three_areas());
    assert_eq!(areas_of(&ui).list, Some(three_areas()));
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw, "asks to remove the pick");
}

#[test]
fn ui_state_reads_kept_areas_afresh_when_keep_page_surveyed_none() {
    // The Keep page's survey may be older than the areas: the page reads its own.
    let mut ui = keep_page_with(surveyed_with(true, Vec::new()));
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::OpenKeptAreas);
    assert_eq!(areas_of(&ui).list, None);
    ui.kept_areas(three_areas());
    assert_eq!(areas_of(&ui).list.as_ref().map(Vec::len), Some(3));
}

#[test]
fn screen_shows_reading_when_kept_areas_are_not_read() {
    let mut ui = kept_areas_unread();
    let shown = page_texts(&ui);
    for line in [wording::AREAS_TITLE, wording::AREAS_READING, wording::AREAS_BACK_HINT] {
        assert!(shown.iter().any(|text| text == line), "{line} in {shown:?}");
    }
    assert!(!shown.iter().any(|text| text == wording::AREAS_NONE), "{shown:?}");
    ui.kept_areas(Vec::new());
    let shown = page_texts(&ui);
    assert!(shown.iter().any(|text| text == wording::AREAS_NONE), "{shown:?}");
    assert!(!shown.iter().any(|text| text == wording::AREAS_READING), "{shown:?}");
}

#[test]
fn screen_shows_no_areas_when_none_is_kept() {
    let mut ui = kept_areas_page(Vec::new());
    let shown = page_texts(&ui);
    for line in [wording::AREAS_TITLE, wording::AREAS_NONE, wording::AREAS_BACK_HINT] {
        assert!(shown.iter().any(|text| text == line), "{line} in {shown:?}");
    }
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None, "nothing to remove");
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None);
}

#[test]
fn ui_state_removes_picked_area_when_a_is_pressed_twice_on_kept_areas() {
    let mut ui = kept_areas_page(three_areas());
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::None, "at the top");
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None, "at the bottom");
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::Redraw);
    assert_eq!(areas_of(&ui).cursor, 1);
    // A asks; B backs out of the ask, not the page.
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
    let shown = page_texts(&ui);
    assert!(shown.iter().any(|text| text == wording::AREA_REMOVE_TITLE), "{shown:?}");
    assert!(shown.iter().any(|text| text == wording::AREA_REMOVE_HINT), "{shown:?}");
    assert!(shown.join(" ").contains("saved 10 days ago"), "the pick: {shown:?}");
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None, "the pick holds while asking");
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    assert!(!areas_of(&ui).confirming);
    // A, A removes the pick.
    ui.on_button(Buttons::A, None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::RemoveArea(1));
    let mut left = three_areas();
    left.remove(1);
    ui.kept_areas(left.clone());
    assert_eq!((areas_of(&ui).list.clone(), areas_of(&ui).cursor), (Some(left), 1));
    // The last removed: the pick steps back.
    ui.on_button(Buttons::A, None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::RemoveArea(3));
    ui.kept_areas(three_areas()[..1].to_vec());
    assert_eq!(areas_of(&ui).cursor, 0);
}

#[test]
fn ui_state_reads_keep_page_afresh_when_b_is_pressed_on_kept_areas() {
    let mut ui = kept_areas_page(three_areas());
    let before = ui.keep_generation();
    assert_eq!(ui.on_button(Buttons::B, None), Effect::OpenKeep);
    assert_eq!(page_of(&ui).survey, None, "read again");
    assert_ne!(ui.keep_generation(), before, "a survey for the page before is dropped");
}

#[test]
fn ui_state_refuses_removal_when_keep_runs() {
    let mut ui = keep_page_with(surveyed_with(true, three_areas()));
    start_keep(&mut ui, Progress { part: Part::Streets, on: 3, of: 10 });
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::OpenKeptAreas);
    ui.kept_areas(three_areas());
    let shown = page_texts(&ui);
    for line in [wording::AREAS_KEEP_RUNS, wording::AREAS_BACK_HINT] {
        assert!(shown.iter().any(|text| text == line), "{line} in {shown:?}");
    }
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert!(!areas_of(&ui).confirming);
}
