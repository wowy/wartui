//! WDGWars territories on the map: when the overlay reads and asks, what a read comes to, how each
//! zoom draws it, the bottom line, and a fetch from a local listener into the cache and back.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use pagerctl::Color;
use wartui_app::settings::ApiKeys;
use wartui_app::territory::{Client, FAILED_HOLD, FetchError, REFRESH_AGE, REPLAN_EVERY};
use wartui_app::upload::SiteError;
use wartui_app::upload::testing::serve_sequence;
use wartui_core::trail::TrailPoint;
use wartui_pager::fonts::Fonts;
use wartui_pager::map::{
    Camera, DIM_FILL_PERCENT, DIM_FILL_ZOOM, FILL_PERCENT, OUTLINE_ZOOM, Pan, Projected,
    TERRITORY_ITEMS, World, ZOOMS, fill_percent, grids, outlines, territory_cap,
};
use wartui_pager::screen::{self, Frame, HEIGHT, Item, WIDTH};
use wartui_pager::streets::Streets;
use wartui_pager::territory::{
    Cells, Fetch, FetchAsk, Overlay, Patch, ReadAsk, Said, fetch, key, read,
};
use wartui_pager::ui::MapScreen;
use wartui_pager::wording;

use crate::common::{
    DRIVE_END, GANGS, TERRITORIES_FETCHED, TERRITORY_STEP, dense_cells, overlay_read,
    territory_cells, write_territories,
};

/// A camera on [`DRIVE_END`] at `zoom`, following.
fn camera(zoom: u8) -> Camera {
    Camera { center: World::of(DRIVE_END), zoom, following: true }
}

/// The live map on [`DRIVE_END`] at `zoom`.
fn live(zoom: u8) -> MapScreen {
    let mut map = MapScreen::live(Some(World::of(DRIVE_END)));
    map.camera.zoom = zoom;
    map
}

/// An overlay on a Map that shows territories, at `camera`.
fn asking(camera: &Camera, now: Instant) -> (Overlay, ReadAsk) {
    let mut overlay = Overlay::new();
    overlay.open(true);
    let ask = overlay.camera(camera, now).expect("a read");
    (overlay, ask)
}

/// A cache of the synthetic cells in a temporary directory.
fn cache(cells: &[(i32, i32, u32)]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("territories.db");
    write_territories(&path, cells, TERRITORIES_FETCHED);
    (dir, path)
}

/// `map` drawn over `overlay`, with no trail.
fn drawn(map: &MapScreen, overlay: &Overlay) -> Frame {
    let fonts = Fonts::load().expect("the atlas");
    screen::draw_map(map, None, &Projected::default(), overlay, &Streets::new(false), &fonts)
}

/// Each fill's color.
fn fill_colors(frame: &Frame) -> Vec<Color> {
    frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Fill { color, .. } => Some(*color),
            _ => None,
        })
        .collect()
}

/// `rgb` with each channel scaled by `percent` hundredths, as the map dims a gang's color.
fn dimmed(rgb: u32, percent: u32) -> Color {
    let scale = |shift: u32| (((rgb >> shift) & 0xFF) * percent / 100) as u8;
    Color::rgb(scale(16), scale(8), scale(0))
}

/// Whether `item` lies wholly inside the screen, with some size.
fn inside(item: &Item) -> bool {
    match *item {
        Item::Fill { x, y, w, h, .. } => {
            x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= WIDTH && y + h <= HEIGHT
        }
        Item::Line { x0, y0, x1, y1, .. } => {
            [x0, x1].iter().all(|x| (0..WIDTH).contains(x))
                && [y0, y1].iter().all(|y| (0..HEIGHT).contains(y))
        }
        Item::Text { x, y, w, h, .. } => x >= 0 && y >= 0 && x + w <= WIDTH && y + h <= HEIGHT,
    }
}

/// The grid's color.
const GRID: Color = Color::rgb(0x2C, 0x2C, 0x2C);

#[test]
fn territory_key_is_none_when_unset_blank_or_turned_off() {
    let keys = |wdgwars: &str| ApiKeys { wdgwars: wdgwars.to_owned(), ..ApiKeys::default() };
    assert_eq!(key(&keys(""), true), None);
    assert_eq!(key(&keys("   "), true), None);
    assert_eq!(key(&keys("abc123"), false), None, "[pager] territories = false");
    assert_eq!(key(&keys(" abc123 "), true), Some("abc123".to_owned()));
}

#[test]
fn territory_overlay_asks_nothing_when_map_shows_none() {
    // No key, or the setting off: the loop opens the overlay with `asks` false.
    let now = Instant::now();
    let mut overlay = Overlay::new();
    overlay.open(false);
    assert!(overlay.camera(&camera(12), now).is_none(), "no read");
    assert!(overlay.due(now + Duration::from_secs(3600)).is_none(), "no fetch");
    assert_eq!(overlay.wake_at(), None);
    assert_eq!(overlay.said(&camera(12)), None);
}

#[test]
fn territory_overlay_asks_nothing_when_no_map_is_up() {
    let now = Instant::now();
    let mut overlay = Overlay::new();
    assert!(overlay.camera(&camera(12), now).is_none());
    assert!(overlay.due(now).is_none());

    let (mut overlay, _) = asking(&camera(12), now);
    overlay.close();
    assert!(!overlay.is_up());
    assert!(overlay.camera(&camera(12), now).is_none());
    assert!(overlay.due(now).is_none());
    assert_eq!(overlay.wake_at(), None);
}

#[test]
fn territory_overlay_reads_and_fetches_at_once_when_map_opens() {
    let now = Instant::now();
    let (mut overlay, _) = asking(&camera(12), now);
    assert_eq!(overlay.wake_at(), Some(now));
    assert!(overlay.due(now).is_some());
}

#[test]
fn territory_overlay_runs_one_fetch_at_a_time_when_asked_again() {
    let now = Instant::now();
    let (mut overlay, ask) = asking(&camera(12), now);
    overlay.read(read(Path::new("/nonexistent/territories.db"), &ask));
    assert!(overlay.due(now).is_some());
    // A camera that moves to a new box plans, but waits for the fetch running.
    let mut far = camera(12);
    for _ in 0..3 {
        far.pan(Pan::Right);
    }
    assert!(overlay.camera(&far, now).is_some());
    assert!(overlay.due(now).is_none(), "one at a time");
    assert_eq!(overlay.wake_at(), None);
    assert!(overlay.fetched(Fetch::NothingDue, now).is_none());
    assert!(overlay.due(now).is_some(), "the moved box, once the first reports");
}

#[test]
fn territory_overlay_waits_for_canceled_fetch_when_map_reopens() {
    let now = Instant::now();
    let (mut overlay, ask) = asking(&camera(12), now);
    assert!(overlay.due(now).is_some());
    overlay.read(read(Path::new("/nonexistent/territories.db"), &ask));
    overlay.close();
    overlay.open(true);
    assert!(overlay.camera(&camera(12), now).is_some());
    assert!(overlay.due(now).is_none(), "the canceled fetch still runs");
    // Its ending, whatever it was, is ignored.
    let refused = FetchError::Site(SiteError::CredentialsRejected { reason: None });
    assert!(overlay.fetched(Fetch::Failed(refused), now).is_none());
    assert_eq!(overlay.said(&camera(12)), None);
    assert!(overlay.due(now).is_some());
}

#[test]
fn territory_overlay_plans_again_in_replan_every_when_nothing_is_due() {
    let now = Instant::now();
    let (mut overlay, _) = asking(&camera(12), now);
    overlay.due(now).expect("a fetch");
    overlay.fetched(Fetch::NothingDue, now);
    assert_eq!(overlay.wake_at(), Some(now + REPLAN_EVERY));
    assert!(overlay.due(now + REPLAN_EVERY - Duration::from_millis(1)).is_none());
    assert!(overlay.due(now + REPLAN_EVERY).is_some());
}

#[test]
fn territory_overlay_holds_fetches_when_one_fails() {
    let now = Instant::now();
    let (mut overlay, ask) = asking(&camera(12), now);
    overlay.read(read(Path::new("/nonexistent/territories.db"), &ask));
    overlay.due(now).expect("a fetch");
    let unreached = || {
        FetchError::Site(SiteError::Unreached {
            url: "https://example.invalid/api/member-territories".to_owned(),
            error: "dns failed".to_owned(),
        })
    };
    assert!(overlay.fetched(Fetch::Failed(unreached()), now).is_some(), "logged once");
    assert_eq!(overlay.said(&camera(12)), Some(Said::Unreached));
    // A pan to a new box waits out the hold too.
    let mut moved = camera(12);
    for _ in 0..3 {
        moved.pan(Pan::Up);
    }
    let later = now + Duration::from_secs(1);
    assert!(overlay.camera(&moved, later).is_some());
    assert!(overlay.due(later).is_none(), "held");
    assert_eq!(overlay.wake_at(), Some(now + FAILED_HOLD));
    overlay.due(now + FAILED_HOLD).expect("the hold ends");
    // The same failure again is not logged again.
    let again = now + FAILED_HOLD + Duration::from_secs(1);
    assert!(overlay.fetched(Fetch::Failed(unreached()), again).is_none());
}

#[test]
fn territory_overlay_rereads_when_fetch_commits() {
    let now = Instant::now();
    let (mut overlay, ask) = asking(&camera(12), now);
    overlay.read(read(Path::new("/nonexistent/territories.db"), &ask));
    assert!(overlay.camera(&camera(12), now).is_none(), "the read covers the camera");
    overlay.due(now).expect("a fetch");
    overlay.fetched(Fetch::Fetched, now);
    assert!(overlay.camera(&camera(12), now).is_some(), "a commit reads again");
    assert!(overlay.due(now).is_some(), "and plans again for more");
}

#[test]
fn territory_overlay_keeps_read_when_camera_pans_inside_its_padding() {
    let (_dir, path) = cache(&territory_cells());
    let now = Instant::now();
    let mut camera = camera(12);
    let mut overlay = overlay_read(&path, &camera);
    // A pan of a third of the screen stays inside half a screen's padding.
    camera.pan(Pan::Left);
    assert!(overlay.camera(&camera, now).is_none());
    camera.pan(Pan::Left);
    assert!(overlay.camera(&camera, now).is_some(), "past the padding");
}

#[test]
fn territory_overlay_reads_again_when_zoom_changes() {
    let (_dir, path) = cache(&territory_cells());
    let now = Instant::now();
    let mut camera = camera(12);
    let mut overlay = overlay_read(&path, &camera);
    camera.step_zoom(true);
    assert!(overlay.layer_at(13).is_none(), "a read at another zoom draws nothing");
    assert!(overlay.camera(&camera, now).is_some());
}

#[test]
fn territory_cap_holds_paint_budget_when_each_zoom_is_read() {
    // Outlined, a cell is five items; a fill or a run is one. A read covers four screens.
    for zoom in ZOOMS {
        let per_cell = if outlines(zoom) { 5 } else { 1 };
        assert_eq!(territory_cap(zoom) * per_cell, TERRITORY_ITEMS * 4, "{zoom}");
    }
    assert_eq!(territory_cap(9), 3_200);
    assert_eq!(territory_cap(10), 3_200);
    assert_eq!(territory_cap(11), 640);
    assert_eq!(territory_cap(14), 640);
}

#[test]
fn territory_read_refuses_when_cells_pass_the_cap() {
    let (_dir, path) = cache(&dense_cells());
    let overlay = overlay_read(&path, &camera(9));
    assert_eq!(overlay.layer_at(9).expect("a read").cells, Cells::OverCap);
    assert_eq!(overlay.said(&camera(9)), Some(Said::TooMany));
    // Nothing is drawn but the line.
    let frame = drawn(&live(9), &overlay);
    let gang = dimmed(GANGS[0].1, fill_percent(9));
    assert!(!fill_colors(&frame).contains(&gang));
}

#[test]
fn territory_read_projects_cell_edges_when_one_cell_is_held() {
    let (lat, lng) = (50_060_000, -29_940_000);
    let (_dir, path) = cache(&[(lat, lng, 1)]);
    let overlay = overlay_read(&path, &camera(12));
    let Cells::Shown { patches, tiles } = &overlay.layer_at(12).expect("a read").cells else {
        panic!("cells shown");
    };
    let degrees = |micro: i32| f64::from(micro) / 1e6;
    let corner =
        |lat: i32, lng: i32| World::of(TrailPoint { lat: degrees(lat), lon: degrees(lng) });
    let (north_west, south_east) =
        (corner(lat + TERRITORY_STEP, lng), corner(lat, lng + TERRITORY_STEP));
    let [patch] = patches.as_slice() else { panic!("one patch: {patches:?}") };
    assert_eq!(*patch, Patch { min: north_west, max: south_east, rgb: GANGS[0].1 });
    // Every fetched tile the read meets, its grid's 51 lines a side from zoom 11.
    assert!(!tiles.is_empty());
    assert!(tiles.iter().all(|tile| tile.xs.len() == 51 && tile.ys.len() == 51));
}

#[test]
fn territory_read_merges_runs_below_outline_zoom_when_cells_adjoin() {
    let (_dir, path) = cache(&territory_cells());
    let width = |zoom: u8| {
        let overlay = overlay_read(&path, &camera(zoom));
        let Cells::Shown { patches, .. } = overlay.layer_at(zoom).expect("a read").cells.clone()
        else {
            panic!("cells shown");
        };
        patches.iter().map(|patch| patch.max.x - patch.min.x).max().expect("a patch")
    };
    let one = width(OUTLINE_ZOOM);
    assert!(width(OUTLINE_ZOOM - 1) > one * 3, "runs of a gang's adjacent cells");
    assert!(width(OUTLINE_ZOOM - 2) > one * 3);
}

#[test]
fn territory_map_draws_fills_alone_when_zoom_is_9_or_10() {
    let (_dir, path) = cache(&territory_cells());
    for zoom in [9, 10] {
        let overlay = overlay_read(&path, &camera(zoom));
        let frame = drawn(&live(zoom), &overlay);
        let colors = fill_colors(&frame);
        for (_, rgb) in GANGS {
            assert!(colors.contains(&dimmed(rgb, fill_percent(zoom))), "{zoom}: each gang's fill");
            assert!(!colors.contains(&dimmed(rgb, 90)), "{zoom}: no outline");
        }
        assert!(!colors.contains(&GRID), "{zoom}: no grid");
        assert!(frame.items.iter().all(inside), "{zoom}: every item on screen");
    }
}

#[test]
fn territory_map_draws_outlines_and_grid_when_zoom_is_11_or_closer() {
    let (_dir, path) = cache(&territory_cells());
    for zoom in 11..=*ZOOMS.end() {
        let overlay = overlay_read(&path, &camera(zoom));
        let frame = drawn(&live(zoom), &overlay);
        let colors = fill_colors(&frame);
        let fill = fill_percent(zoom);
        assert!(GANGS.iter().any(|&(_, rgb)| colors.contains(&dimmed(rgb, fill))), "{zoom}: fills");
        assert!(GANGS.iter().any(|&(_, rgb)| colors.contains(&dimmed(rgb, 90))), "{zoom}: edges");
        assert_eq!(colors.contains(&GRID), grids(zoom), "{zoom}: grid");
        assert!(frame.items.iter().all(inside), "{zoom}: every item on screen");
    }
}

#[test]
fn territory_map_dims_fills_when_zoom_is_closest() {
    let (_dir, path) = cache(&territory_cells());
    for zoom in ZOOMS {
        let overlay = overlay_read(&path, &camera(zoom));
        let colors = fill_colors(&drawn(&live(zoom), &overlay));
        let has =
            |percent: u32| GANGS.iter().any(|&(_, rgb)| colors.contains(&dimmed(rgb, percent)));
        // Half brightness out to zoom 12; dimmer where a cell fills most of the screen.
        let (shown, not) = if zoom >= DIM_FILL_ZOOM {
            (DIM_FILL_PERCENT, FILL_PERCENT)
        } else {
            (FILL_PERCENT, DIM_FILL_PERCENT)
        };
        assert!(has(shown), "{zoom}: fills at {shown}");
        assert!(!has(not), "{zoom}: no fill at {not}");
    }
    assert_eq!((FILL_PERCENT, DIM_FILL_PERCENT, DIM_FILL_ZOOM), (50, 35, 13));
}

#[test]
fn territory_map_draws_under_the_position_when_both_show() {
    let (_dir, path) = cache(&territory_cells());
    let overlay = overlay_read(&path, &camera(12));
    let frame = drawn(&live(12), &overlay);
    let colors = fill_colors(&frame);
    let last_cell = colors
        .iter()
        .rposition(|color| GANGS.iter().any(|&(_, rgb)| *color == dimmed(rgb, fill_percent(12))))
        .expect("a fill");
    let here = colors.iter().position(|&color| color == screen::palette::HERE).expect("here");
    assert!(last_cell < here);
}

#[test]
fn territory_map_draws_nothing_when_no_tile_is_fetched() {
    // No file: nothing fetched, not even the grid.
    let dir = tempfile::tempdir().expect("a directory");
    let overlay = overlay_read(&dir.path().join("territories.db"), &camera(12));
    let frame = drawn(&live(12), &overlay);
    assert!(!fill_colors(&frame).contains(&GRID));
    assert_eq!(overlay.said(&camera(12)), None);
}

#[test]
fn territory_map_keeps_every_item_on_screen_when_camera_pans_and_zooms() {
    let (_dir, path) = cache(&territory_cells());
    for zoom in ZOOMS {
        for pan in [Pan::Left, Pan::Right, Pan::Up, Pan::Down] {
            let mut map = live(zoom);
            for _ in 0..4 {
                map.camera.pan(pan);
            }
            let overlay = overlay_read(&path, &map.camera);
            let frame = drawn(&map, &overlay);
            assert!(frame.items.iter().all(inside), "{zoom} {pan:?}");
        }
    }
}

#[test]
fn territory_line_says_none_here_when_fetched_tiles_hold_no_cell() {
    let (_dir, path) = cache(&[]);
    let overlay = overlay_read(&path, &camera(12));
    assert_eq!(overlay.said(&camera(12)), Some(Said::NoneHere));
    let frame = drawn(&live(12), &overlay);
    let texts: Vec<&str> = frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(texts.contains(&wording::TERRITORY_NONE_HERE), "{texts:?}");
}

#[test]
fn territory_line_sits_between_scale_bar_and_zoom_ticks_when_said() {
    let (_dir, path) = cache(&[]);
    let overlay = overlay_read(&path, &camera(12));
    let frame = drawn(&live(12), &overlay);
    let (x, y, w, h) = frame
        .items
        .iter()
        .find_map(|item| match item {
            Item::Text { x, y, w, h, text, .. } if text == wording::TERRITORY_NONE_HERE => {
                Some((*x, *y, *w, *h))
            }
            _ => None,
        })
        .expect("the line");
    // The scale bar's plate ends by 112 px; the zoom ticks' starts after 440.
    assert!(x > 112 && x + w < 440, "{x}..{}", x + w);
    assert!(y + h <= HEIGHT && y > HEIGHT / 2);
}

#[test]
fn territory_line_fits_between_plates_when_scale_bar_is_longest() {
    // The scale bar's plate ends by 109 px and the zoom ticks' starts at 438: the room between,
    // less a gap and the plate's margins, holds each line whole.
    let fonts = Fonts::load().expect("the atlas");
    let room = crate::common::BOTTOM_LINE_ROOM;
    for said in [
        Said::KeyRefused,
        Said::TooMany,
        Said::Fetching,
        Said::Unreached,
        Said::Failed,
        Said::NoneHere,
    ] {
        let line = wording::territory_line(said);
        assert!(fonts.width(line, Fonts::SMALL) <= room, "{line}");
    }
}

#[test]
fn territory_line_follows_its_order_when_states_overlap() {
    let (_dir, path) = cache(&[]);
    let mut overlay = overlay_read(&path, &camera(12));
    let now = Instant::now();
    assert_eq!(overlay.said(&camera(12)), Some(Said::NoneHere));
    overlay.due(now).expect("a fetch");
    assert_eq!(overlay.said(&camera(12)), Some(Said::NoneHere), "not fetching until it plans");
    overlay.fetching();
    assert_eq!(overlay.said(&camera(12)), Some(Said::Fetching));
    let failed = FetchError::Site(SiteError::Status { code: 500, said: None });
    overlay.fetched(Fetch::Failed(failed), now);
    assert_eq!(overlay.said(&camera(12)), Some(Said::Failed));
    overlay.due(now + FAILED_HOLD).expect("a fetch");
    let refused = FetchError::Site(SiteError::CredentialsRejected { reason: None });
    overlay.fetched(Fetch::Failed(refused), now + FAILED_HOLD);
    assert_eq!(overlay.said(&camera(12)), Some(Said::KeyRefused));
    overlay.due(now + 2 * FAILED_HOLD).expect("a fetch");
    overlay.fetching();
    assert_eq!(overlay.said(&camera(12)), Some(Said::KeyRefused), "the key first");
}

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

/// The job a Map's overlay asks for: its fetch, run against `client`.
fn run_fetch(path: &Path, client: &Client, ask: &FetchAsk, now: i64) -> (Fetch, bool) {
    let fetching = AtomicBool::new(false);
    let fetch = fetch(path, client, ask, now, || {
        fetching.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    (fetch, fetching.into_inner())
}

#[test]
fn territory_fetch_fills_cache_and_read_draws_it_when_site_answers() {
    let first = answer(&[(50.06, -29.94), (50.06, -29.92)]);
    let (base, server) = serve_sequence(&[("200 OK", &first)]);
    let dir = tempfile::tempdir().expect("a directory");
    // A directory the fetch creates, as the Pager's state directory may be missing.
    let path = dir.path().join("state/territories.db");
    let client = Client::new(&base, "synthetic-key".to_owned());
    let now = Instant::now();

    let (mut overlay, ask) = asking(&camera(12), now);
    overlay.read(read(&path, &ask));
    let job = overlay.due(now).expect("a fetch");
    let (fetched, fetching) = run_fetch(&path, &client, &job, TERRITORIES_FETCHED);
    assert!(fetching, "it planned a region");
    assert!(matches!(fetched, Fetch::Fetched));
    assert!(overlay.fetched(fetched, now).is_none());

    let reread = overlay.camera(&camera(12), now).expect("a read after the commit");
    overlay.read(read(&path, &reread));
    let Cells::Shown { patches, .. } = &overlay.layer_at(12).expect("a read").cells else {
        panic!("cells shown");
    };
    assert_eq!(patches.len(), 2);
    assert!(patches.iter().all(|patch| patch.rgb == 0x12_3456));
    let requests = server.join().expect("the listener");
    assert_eq!(requests.len(), 1);
    let head = String::from_utf8_lossy(&requests[0]);
    assert!(head.contains("/api/member-territories?"), "{head}");
    // The key goes as an upload sends it.
    assert!(head.to_lowercase().contains("x-api-key: synthetic-key"), "{head}");
}

#[test]
fn territory_fetch_asks_again_when_tiles_pass_refresh_age() {
    let first = answer(&[(50.06, -29.94)]);
    let second = answer(&[(50.06, -29.94), (50.08, -29.94)]);
    let (base, server) = serve_sequence(&[("200 OK", &first), ("200 OK", &second)]);
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("territories.db");
    let client = Client::new(&base, "synthetic-key".to_owned());
    let now = Instant::now();
    let (mut overlay, _) = asking(&camera(12), now);
    let ask = overlay.due(now).expect("a fetch");
    let at = TERRITORIES_FETCHED;

    assert!(matches!(run_fetch(&path, &client, &ask, at).0, Fetch::Fetched));
    // Fresh: nothing is asked.
    let hour = 3_600;
    assert!(matches!(run_fetch(&path, &client, &ask, at + hour).0, Fetch::NothingDue));
    // Past the age: the box is asked for again.
    let age = i64::try_from(REFRESH_AGE.as_secs()).expect("seconds");
    assert!(matches!(run_fetch(&path, &client, &ask, at + age).0, Fetch::Fetched));
    assert_eq!(server.join().expect("the listener").len(), 2);
}

#[test]
fn territory_fetch_fails_unreached_when_nothing_listens() {
    // A port nothing listens on: the request never reaches a site.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let base = format!("http://{}", listener.local_addr().expect("an address"));
    drop(listener);
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("territories.db");
    let client = Client::new(&base, "synthetic-key".to_owned());
    let now = Instant::now();
    let (mut overlay, _) = asking(&camera(12), now);
    let ask = overlay.due(now).expect("a fetch");
    let (fetched, _) = run_fetch(&path, &client, &ask, TERRITORIES_FETCHED);
    let logged = overlay.fetched(fetched, now).expect("a failure to log");
    // What is logged names no box.
    assert!(!logged.to_string().contains("bbox"), "{logged}");
    assert_eq!(overlay.said(&camera(12)), Some(Said::Unreached));
}
