//! The WDGWars territory overlay's vector tiles, read as a map asks for them, through
//! [`App::territory_tile`], from a cache the test seeds, and decoded.
//!
//! Every place is synthetic, near 0° N 0° E or on the antimeridian at the equator. At zoom 7 a tile
//! is 2.8125° wide, and 64/63 is the one whose south-west corner is 0° N 0° E; a 0.02° cell is
//! about 29 of its 4,096 units. At zoom 6 a tile is 5.625° wide, and that corner's is 32/31.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tracing::Dispatch;
use tracing::subscriber::NoSubscriber;
use wartui_core::territory::{Cell, Region, Territories};
use wartui_mobile::{App, MapCamera, MapIntent, RefreshAge, TILE_MAX_ZOOM, TerritoryState};

use crate::common::mvt::{Drawn, decode};
use crate::common::territory::{
    KEY, Site, answer_of, cache, held, keyed_app, on, overlay, overlay_on, seed, seed_cells,
    seed_gangs, send, territory, unix_now,
};

/// A cell's side, in micro-degrees: the site's 0.02°.
const STEP: i32 = 20_000;

/// The south-west corner of cell A, in micro-degrees: 0.5° N 0.5° E.
const A: (i32, i32) = (500_000, 500_000);

/// The south-west corner of cell B, A's east neighbor, in micro-degrees.
const B: (i32, i32) = (500_000, 500_000 + STEP);

/// Cell A's edges in the zoom 7 tile 64/63: left, top, right, bottom.
const A_EDGES: [i32; 4] = [728, 3339, 757, 3368];

/// Cell B's edges in the zoom 7 tile 64/63.
const B_EDGES: [i32; 4] = [757, 3339, 786, 3368];

/// The seeded cells' color, as a tile gives it.
const COLOR: &str = "#123456";

fn region(south: i16, west: i16, north: i16, east: i16) -> Region {
    Region::new(south, west, north, east).expect("a region")
}

/// A held cell at each of `corners`.
fn cells(corners: &[(i32, i32)]) -> Vec<Cell> {
    corners.iter().map(|&(lat, lng)| held(lat, lng, 1)).collect()
}

/// Seed `dir`'s cache with `region`, holding a cell at each of `corners`.
fn holding(dir: &Path, region: Region, corners: &[(i32, i32)]) {
    seed_cells(&cache(dir), region, &cells(corners), unix_now() - 60);
}

/// An app over `dir`'s cache with the overlay on. It reports no camera, so it asks for nothing.
async fn drawing(dir: &Path) -> App {
    let app = overlay(dir, &Site::answering(), RefreshAge::ThreeHours);
    on(&app).await;
    app
}

/// The tile `z`/`x`/`y`, decoded.
fn tile(app: &App, z: u8, x: u32, y: u32) -> Drawn {
    decode(&app.territory_tile(z, x, y).expect("the read succeeds"))
}

/// Each polygon's edges.
fn edges(drawn: &Drawn) -> Vec<[i32; 4]> {
    drawn.cells.iter().map(|cell| cell.edges()).collect()
}

/// The grid's rows and its columns: `(y, from, to)` and `(x, from, to)`, each from the lower end.
fn grid(drawn: &Drawn) -> (Vec<[i32; 3]>, Vec<[i32; 3]>) {
    let (mut rows, mut columns) = (Vec::new(), Vec::new());
    for &[(x0, y0), (x1, y1)] in &drawn.grid {
        if y0 == y1 {
            rows.push([y0, x0.min(x1), x0.max(x1)]);
        } else {
            assert_eq!(x0, x1, "a line along the grid");
            columns.push([x0, y0.min(y1), y0.max(y1)]);
        }
    }
    (rows, columns)
}

#[tokio::test(start_paused = true)]
async fn territory_tile_places_cells_and_grid_when_overlay_is_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    holding(dir.path(), region(0, 0, 1, 1), &[A, B]);
    let app = drawing(dir.path()).await;

    let drawn = tile(&app, 7, 64, 63);

    assert_eq!(edges(&drawn), [A_EDGES, B_EDGES]);
    assert!(drawn.cells.iter().all(|cell| cell.color == COLOR));
    // 51 rows and 51 columns outline the 1° tile's 50 by 50 cells, over its width and height.
    let (rows, columns) = grid(&drawn);
    assert_eq!((rows.len(), columns.len()), (51, 51));
    assert!(rows.iter().all(|&[_, from, to]| (from, to) == (0, 1456)), "{rows:?}");
    assert!(columns.iter().all(|&[_, from, to]| (from, to) == (2640, 4096)), "{columns:?}");
    // The grid's lines lie on the cells' edges.
    let [left, top, right, bottom] = A_EDGES;
    for x in [left, right] {
        assert!(columns.iter().any(|column| column[0] == x), "a column at {x}");
    }
    for y in [top, bottom] {
        assert!(rows.iter().any(|row| row[0] == y), "a row at {y}");
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_winds_each_ring_as_exterior_when_y_runs_south() {
    let dir = tempfile::tempdir().expect("temp dir");
    holding(dir.path(), region(-1, -1, 1, 1), &[A, B, (-STEP, -STEP), (-STEP, 0)]);
    let app = drawing(dir.path()).await;

    for (z, x, y) in [(7, 64, 63), (7, 63, 64), (6, 32, 31), (6, 31, 32)] {
        let drawn = tile(&app, z, x, y);
        assert!(!drawn.cells.is_empty(), "zoom {z}");
        for cell in &drawn.cells {
            let [left, top, right, bottom] = cell.edges().map(i64::from);
            assert_eq!(cell.area(), 2 * (right - left) * (bottom - top), "zoom {z}");
            assert!(cell.area() > 0, "zoom {z}");
        }
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_colors_each_gang_when_two_adjoin() {
    let dir = tempfile::tempdir().expect("temp dir");
    // B's gang is another, and its color has leading zeros. The third cell is A's gang's again.
    let third = (500_000, 500_000 + 2 * STEP);
    let mut cells = cells(&[A, B, third]);
    cells[1].gang = 8;
    let gangs = [(7, 0x12_3456), (8, 0x00_000A)];
    seed_gangs(&cache(dir.path()), region(0, 0, 1, 1), &gangs, &cells, unix_now() - 60);
    let app = drawing(dir.path()).await;

    // Merged or not, two gangs' neighbors stay apart.
    for (z, x, y) in [(6, 32, 31), (7, 64, 63)] {
        let drawn = tile(&app, z, x, y);
        let colors: Vec<_> = drawn.cells.iter().map(|cell| cell.color.as_str()).collect();
        assert_eq!(colors, [COLOR, "#00000a", COLOR], "zoom {z}");
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_reads_empty_until_model_leaves_off_when_overlay_is_turned_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    holding(dir.path(), region(0, 0, 1, 1), &[A, B]);
    let app = keyed_app(dir.path(), &Site::answering(), KEY);
    send(&app, MapIntent::Visible(true));

    let off = app.territory_tile(7, 64, 63);
    // The task has not yet taken the intent, so the model still shows the overlay off.
    send(&app, overlay_on(RefreshAge::ThreeHours));
    let early = app.territory_tile(7, 64, 63);
    on(&app).await;
    let drawn = tile(&app, 7, 64, 63);

    assert_eq!((off, early), (Some(Vec::new()), Some(Vec::new())));
    assert_eq!(edges(&drawn), [A_EDGES, B_EDGES]);
    assert_eq!(app.model().value.map.territory.revision, 0, "no commit prompts the second read");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_reads_empty_when_nothing_is_stored() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = drawing(dir.path()).await;

    // No file, then a file no import has filled, then one with a tile far from this one.
    assert_eq!(app.territory_tile(7, 64, 63), Some(Vec::new()));
    std::fs::create_dir_all(dir.path().join("data")).expect("a directory");
    drop(Territories::open(&cache(dir.path())).expect("the cache opens"));
    assert_eq!(app.territory_tile(7, 64, 63), Some(Vec::new()));
    seed(&cache(dir.path()), region(10, 10, 11, 11), unix_now() - 60);
    assert_eq!(app.territory_tile(7, 64, 63), Some(Vec::new()));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_reads_old_set_during_a_fetch_and_new_set_after_commit() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed_cells(&cache(dir.path()), region(0, 0, 1, 1), &cells(&[A]), unix_now() - 2 * 3600);
    let site = Site::holding_mid_body();
    site.answer_with(&answer_of(&[(0.5, 0.52, 12)]));
    let app = overlay(dir.path(), &site, RefreshAge::OneHour);
    let camera = MapCamera { south: 0.2, west: 0.2, north: 0.4, east: 0.4, zoom: 10.0 };

    send(&app, MapIntent::Camera(camera));
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    territory(&app, |model| model.state == TerritoryState::Fetching).await;
    // The answer's head and gangs are in, and the import's transaction open.
    let pause = tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(200)));
    pause.await.expect("a pause");
    assert_eq!(app.model().value.map.territory.revision, 0);
    assert_eq!(edges(&tile(&app, 7, 64, 63)), [A_EDGES]);

    site.release();
    territory(&app, |model| model.revision == 1).await;

    assert_eq!(edges(&tile(&app, 7, 64, 63)), [B_EDGES]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_grids_only_stored_tiles_when_one_between_is_not_stored() {
    let dir = tempfile::tempdir().expect("temp dir");
    // 0° E and 2° E are stored, with no cell. 1° E, 1456 to 2913 units, is not.
    seed(&cache(dir.path()), region(0, 0, 1, 1), unix_now() - 60);
    seed(&cache(dir.path()), region(0, 2, 1, 3), unix_now() - 60);
    let app = drawing(dir.path()).await;

    let drawn = tile(&app, 7, 64, 63);

    assert!(drawn.cells.is_empty());
    let (rows, columns) = grid(&drawn);
    let (west, east): (Vec<[i32; 3]>, _) = rows.iter().partition(|row| row[1] == 0);
    assert_eq!((west.len(), east.len()), (51, 51));
    assert!(west.iter().all(|row| row[2] == 1456), "{west:?}");
    assert!(east.iter().all(|row| (row[1], row[2]) == (2913, 4160)), "{east:?}");
    let inside = columns.iter().filter(|column| (1457..2913).contains(&column[0])).count();
    assert_eq!(inside, 0, "{columns:?}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_draws_each_grid_line_once_when_stored_tiles_abut() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed(&cache(dir.path()), region(0, 0, 2, 2), unix_now() - 60);
    let app = drawing(dir.path()).await;

    // 101 rows and 101 columns over 2° by 2°, the shared edges once and every line in one piece.
    let (rows, columns) = grid(&tile(&app, 7, 64, 63));

    assert_eq!((rows.len(), columns.len()), (101, 101));
    assert!(rows.iter().all(|row| (row[1], row[2]) == (0, 2913)), "{rows:?}");
    let lengths: Vec<_> = columns.iter().map(|column| (column[1], column[2])).collect();
    assert!(lengths.iter().all(|&ends| ends == lengths[0]), "{columns:?}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_holds_cell_in_both_tiles_when_it_crosses_their_edge() {
    let dir = tempfile::tempdir().expect("temp dir");
    // 2.8° to 2.82° each way, over the edges at 2.8125° E and near 2.8114° N, and the cell east of
    // it, in the west tile's buffer.
    let corner = (2_800_000, 2_800_000);
    let east = (corner.0, corner.1 + STEP);
    holding(dir.path(), region(2, 2, 3, 3), &[corner, east]);
    let app = drawing(dir.path()).await;

    let read = |x, y| edges(&tile(&app, 7, x, y));
    let (south_west, south_east) = (read(64, 63), read(65, 63));
    let (north_west, north_east) = (read(64, 62), read(65, 62));

    assert_eq!((south_west[0][0], south_west[0][2]), (4078, 4107));
    assert_eq!((south_east[0][0], south_east[0][2]), (-18, 11));
    // Neighbors meet exactly, and each edge lands on one place, a tile's side apart.
    for [first, second] in [&south_west, &south_east, &north_west, &north_east]
        .map(|cells| <[[i32; 4]; 2]>::try_from(cells.as_slice()).expect("both cells"))
    {
        assert_eq!(first[2], second[0]);
        assert_eq!((first[1], first[3]), (second[1], second[3]));
    }
    for (west, east) in [(&south_west, &south_east), (&north_west, &north_east)] {
        for edge in [0, 2] {
            assert_eq!(west[0][edge] - 4096, east[0][edge]);
        }
    }
    for (north, south) in [(&north_west, &south_west), (&north_east, &south_east)] {
        for edge in [1, 3] {
            assert_eq!(north[0][edge] - 4096, south[0][edge]);
        }
        assert!(south[0][1] < 0 && south[0][3] > 0, "over the edge: {south:?}");
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_clips_merged_run_to_both_tiles_when_it_crosses_their_edge() {
    let dir = tempfile::tempdir().expect("temp dir");
    // One run from 5.5° to 5.72° E, over zoom 6's edge at 5.625° E and past both tiles' buffers.
    let corners: Vec<_> = (0..11).map(|i| (500_000, 5_500_000 + i * STEP)).collect();
    holding(dir.path(), region(0, 5, 1, 6), &corners);
    let app = drawing(dir.path()).await;

    let (west, east) = (edges(&tile(&app, 6, 32, 31)), edges(&tile(&app, 6, 33, 31)));

    assert_eq!((west.len(), east.len()), (1, 1), "one run");
    assert_eq!((west[0][0], west[0][2]), (4005, 4160), "cut at the east buffer");
    assert_eq!((east[0][0], east[0][2]), (-64, 69), "cut at the west buffer");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_merges_runs_without_grid_when_zoom_is_6_and_not_7() {
    let dir = tempfile::tempdir().expect("temp dir");
    holding(dir.path(), region(0, 0, 1, 1), &[A, B]);
    let app = drawing(dir.path()).await;

    let merged = tile(&app, 6, 32, 31);
    let single = tile(&app, 7, 64, 63);

    // Two cells of zoom 6's 5.625°, from 0.5° to 0.54° E.
    let runs = edges(&merged);
    assert_eq!(runs.len(), 1);
    assert_eq!((runs[0][0], runs[0][2]), (364, 393));
    assert!(merged.grid.is_empty());
    assert_eq!((single.cells.len(), single.grid.len()), (2, 102));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_holds_cells_across_the_antimeridian_when_tile_is_the_first_or_last() {
    let dir = tempfile::tempdir().expect("temp dir");
    // The last cell west of 180° and the first east of it, each in its own 1° tile.
    holding(dir.path(), region(0, 179, 1, 180), &[(500_000, 180_000_000 - STEP)]);
    holding(dir.path(), region(0, -180, 1, -179), &[(500_000, -180_000_000)]);
    let app = drawing(dir.path()).await;

    // Both sides hold both cells, meeting on the tile's side.
    let sides = |x| {
        let mut across: Vec<_> =
            edges(&tile(&app, 7, x, 63)).iter().map(|cell| (cell[0], cell[2])).collect();
        across.sort_unstable();
        across
    };
    assert_eq!(sides(0), [(-29, 0), (0, 29)]);
    assert_eq!(sides(127), [(4067, 4096), (4096, 4125)]);
    // Merged, a run ends at the antimeridian and its neighbor begins there.
    let merged = |x, y| edges(&tile(&app, 6, x, y)).len();
    assert_eq!((merged(0, 31), merged(63, 31)), (2, 2));
    // A tile away from it holds neither.
    assert_eq!(app.territory_tile(7, 1, 63), Some(Vec::new()));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_grids_both_sides_of_the_antimeridian_when_one_side_is_stored() {
    let dir = tempfile::tempdir().expect("temp dir");
    let west_only = dir.path().join("west");
    seed(&cache(&west_only), region(0, 179, 1, 180), unix_now() - 60);
    let app = drawing(&west_only).await;

    // The first tile's west buffer reaches 0.044° past 180°: the columns at 180°, 179.98° and
    // 179.96°, and the rows up to 180°.
    let (rows, columns) = grid(&tile(&app, 7, 0, 63));
    assert_eq!(columns.iter().map(|column| column[0]).collect::<Vec<_>>(), [-58, -29, 0]);
    assert_eq!(rows.len(), 51);
    assert!(rows.iter().all(|row| (row[1], row[2]) == (-64, 0)), "{rows:?}");
    let (_, columns) = grid(&tile(&app, 7, 127, 63));
    assert_eq!(columns.iter().filter(|column| column[0] == 4096).count(), 1);
    app.shutdown().await;

    let east_only = dir.path().join("east");
    seed(&cache(&east_only), region(0, -180, 1, -179), unix_now() - 60);
    let app = drawing(&east_only).await;
    let (rows, columns) = grid(&tile(&app, 7, 127, 63));
    assert_eq!(columns.iter().map(|column| column[0]).collect::<Vec<_>>(), [4096, 4125, 4154]);
    assert!(rows.iter().all(|row| (row[1], row[2]) == (4096, 4160)), "{rows:?}");
    let (_, columns) = grid(&tile(&app, 7, 0, 63));
    assert_eq!(columns.iter().filter(|column| column[0] == 0).count(), 1);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_joins_grid_across_the_antimeridian_when_both_sides_are_stored() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed(&cache(dir.path()), region(0, 179, 1, 180), unix_now() - 60);
    seed(&cache(dir.path()), region(0, -180, 1, -179), unix_now() - 60);
    let app = drawing(dir.path()).await;

    // One degree is 1456 units, and each buffer 64.
    for (x, ends, side) in [(0, (-64, 1456), 0), (127, (2640, 4160), 4096)] {
        let (rows, columns) = grid(&tile(&app, 7, x, 63));
        assert_eq!(rows.len(), 51);
        assert!(rows.iter().all(|row| (row[1], row[2]) == ends), "{rows:?}");
        assert_eq!(columns.iter().filter(|column| column[0] == side).count(), 1, "drawn once");
        assert_eq!(columns.len(), 53, "51 of one side's, and two in the buffer");
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_reads_empty_when_address_or_zoom_is_off_range() {
    let dir = tempfile::tempdir().expect("temp dir");
    holding(dir.path(), region(0, 0, 1, 1), &[A, B]);
    let app = drawing(dir.path()).await;

    // Zooms 5 and 15 hold A and B at these addresses, outside the tile zooms.
    assert_eq!(TILE_MAX_ZOOM, 14);
    let off = [
        (5, 16, 15),
        (15, 16_429, 16_338),
        (200, 0, 0),
        (7, 128, 63),
        (7, 64, 128),
        (7, u32::MAX, u32::MAX),
    ];
    for (z, x, y) in off {
        assert_eq!(app.territory_tile(z, x, y), Some(Vec::new()), "{z}/{x}/{y}");
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_clips_cell_wider_than_it_when_zoom_is_the_last() {
    let dir = tempfile::tempdir().expect("temp dir");
    holding(dir.path(), region(0, 0, 1, 1), &[A]);
    let app = drawing(dir.path()).await;

    // A tile is 0.022° wide. A's west edge is 0.756 of the way over it and its south edge 0.244 of
    // the way down: the cell runs past the tile's north and east buffers.
    let [left, top, right, bottom] = edges(&tile(&app, TILE_MAX_ZOOM, 8214, 8169))[0];

    assert_eq!((top, right), (-64, 4160));
    assert!((3090..3100).contains(&left), "{left}");
    assert!((980..1010).contains(&bottom), "{bottom}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_reads_alike_when_threads_ask_at_once() {
    let dir = tempfile::tempdir().expect("temp dir");
    holding(dir.path(), region(0, 0, 1, 1), &[A, B]);
    let app = drawing(dir.path()).await;
    let expected = app.territory_tile(7, 64, 63);

    // A map's own threads, which hold no tokio context.
    std::thread::scope(|threads| {
        for _ in 0..8 {
            threads.spawn(|| assert_eq!(app.territory_tile(7, 64, 63), expected));
        }
    });
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_tile_reads_none_when_file_is_not_a_database() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::create_dir_all(dir.path().join("data")).expect("a directory");
    std::fs::write(cache(dir.path()), "not a database, ".repeat(64)).expect("a file");
    let app = drawing(dir.path()).await;

    assert_eq!(app.territory_tile(7, 64, 63), None);
    assert_eq!(app.territory_tile(5, 16, 15), Some(Vec::new()), "a zoom not read fails nothing");
    app.shutdown().await;
}

/// A dispatcher that wants no line, registered once and never dropped, so a thread with no
/// subscriber cannot have tracing cache a line as unwanted. `wartui-bridge`'s `log_capture` says
/// why.
static ANCHOR: OnceLock<Dispatch> = OnceLock::new();

/// Every line logged on this thread while it is the default subscriber, at any level: its level,
/// then each field with its value.
struct Lines(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for Lines {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        struct Fields(String);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push_str(&format!(" {}={value:?}", field.name()));
            }
        }
        let mut fields = Fields(event.metadata().level().to_string());
        event.record(&mut fields);
        self.0.lock().expect("the lines").push(fields.0);
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

/// What `run` logs on this thread.
fn logged(run: impl FnOnce()) -> Vec<String> {
    ANCHOR.get_or_init(|| Dispatch::new(NoSubscriber::default()));
    let lines = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(Lines(Arc::clone(&lines)), run);
    std::mem::take(&mut *lines.lock().expect("the lines"))
}

#[tokio::test(start_paused = true)]
async fn territory_tile_logs_no_address_when_read_succeeds_or_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (good, bad) = (dir.path().join("good"), dir.path().join("bad"));
    holding(&good, region(0, 0, 1, 1), &[A, B]);
    std::fs::create_dir_all(bad.join("data")).expect("a directory");
    std::fs::write(cache(&bad), "not a database, ".repeat(64)).expect("a file");
    let (reads, fails) = (drawing(&good).await, drawing(&bad).await);

    let built = logged(|| assert!(reads.territory_tile(14, 8214, 8169).is_some()));
    let failed = logged(|| assert!(fails.territory_tile(14, 8214, 8169).is_none()));

    let [built] = &built[..] else { panic!("one line, not {built:?}") };
    let [failed] = &failed[..] else { panic!("one line, not {failed:?}") };
    assert!(built.starts_with("DEBUG message=built WDGWars territory tile"), "{built}");
    // Every field the line carries, so a new one is checked against the rule before it lands here.
    let names: Vec<_> = built.split(' ').filter_map(|part| Some(part.split_once('=')?.0)).collect();
    assert_eq!(names, ["message", "read_ms", "encode_ms", "bytes", "runs", "lines", "z", "merge"]);
    assert!(built.contains(" runs=1 ") && built.contains(" z=14 "), "{built}");
    assert!(failed.starts_with("WARN message=reading a WDGWars territory tile error="), "{failed}");
    for address in ["8214", "8169"] {
        assert!(!built.contains(address) && !failed.contains(address), "{built} {failed}");
    }
    reads.shutdown().await;
    fails.shutdown().await;
}
