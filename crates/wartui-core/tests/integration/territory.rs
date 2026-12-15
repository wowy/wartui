//! The territory cache, end to end through real SQLite files.
//!
//! Every fixture is synthetic: made-up gangs, and cells in open ocean near 0° N 30° W, or at the
//! antimeridian on the equator. Coordinates are micro-degrees, with a 0.02° step in most tests.

use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use wartui_core::territory::{
    APPLICATION_ID, Bounds, Cell, CellsIn, Color, Gang, Grid, Held, Reader, Run, SCHEMA_VERSION,
    Status, Territories, TerritoryError, View,
};

use crate::store::{ShapeFile, schema_shape, shape_check, shape_failure, split_shape};

/// A cell's side, in micro-degrees: 0.02°.
const STEP: i32 = 20_000;

/// Open ocean: 30° W.
const LNG0: i32 = -30_000_000;

/// 180° in micro-degrees.
const DEG_180: i32 = 180_000_000;

/// Room for every cell a test holds.
const NO_CAP: usize = 1_000_000;

fn gang(id: u32) -> Gang {
    let color = Color::from_hex(&format!("#{:06x}", id * 0x01_0203)).expect("a color");
    Gang { id, name: format!("Gang {id}"), color, logo: None }
}

fn cell(lat: i32, lng: i32, gang: u32) -> Cell {
    Cell { lat, lng, gang, count: 3, users: 2, user_id: 7, relay: 1, towers: 0 }
}

fn grid() -> Grid {
    Grid {
        through: "2026-01-01 00:00:00".to_owned(),
        fetched_at: 1_767_225_600,
        lat_step: STEP,
        lng_step: STEP,
    }
}

/// Degrees for `micro` micro-degrees, which convert back exactly.
fn deg(micro: i32) -> f64 {
    f64::from(micro) / 1_000_000.0
}

fn bounds(south: i32, west: i32, north: i32, east: i32) -> Bounds {
    Bounds::from_degrees(deg(south), deg(west), deg(north), deg(east)).expect("bounds")
}

/// Replace the set with `gangs` and `cells`.
fn fill(writer: &mut Territories, gangs: &[Gang], cells: &[Cell]) {
    let mut import = writer.import().expect("beginning the import");
    for gang in gangs {
        import.gang(gang).expect("adding a gang");
    }
    for cell in cells {
        import.cell(cell).expect("adding a cell");
    }
    import.finish(&grid()).expect("finishing the import");
}

/// A writer on a new file at `path`, filled with `gangs` and `cells`.
fn filled(path: &Path, gangs: &[Gang], cells: &[Cell]) -> Territories {
    let mut writer = Territories::open(path).expect("opening the writer");
    fill(&mut writer, gangs, cells);
    writer
}

fn view(reader: &Reader, bounds: Bounds, cap: usize, merge: bool) -> View {
    match reader.cells_in(bounds, cap, merge).expect("reading cells") {
        CellsIn::View(view) => view,
        other => panic!("expected a view, got {other:?}"),
    }
}

/// The corners of the cells that meet `bounds`, unmerged, in row order.
fn corners(reader: &Reader, bounds: Bounds) -> Vec<(i32, i32)> {
    view(reader, bounds, NO_CAP, false).runs.iter().map(|run| (run.lat, run.lng)).collect()
}

/// A box around every cell near 0° N 30° W.
fn ocean() -> Bounds {
    bounds(-1_000_000, LNG0 - 1_000_000, 1_000_000, LNG0 + 1_000_000)
}

/// The old set the refusal tests start from: one cell of gang 1.
fn old_set(path: &Path) -> Territories {
    filled(path, &[gang(1)], &[cell(0, LNG0, 1)])
}

fn assert_old_set(path: &Path) {
    let reader = Reader::open(path).expect("opening the reader");
    assert_eq!(corners(&reader, ocean()), vec![(0, LNG0)]);
    assert_eq!(reader.status().expect("status").expect("a set").cells, 1);
}

#[test]
fn territory_replaces_set_atomically_when_reader_open_throughout() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);
    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(corners(&reader, ocean()), vec![(0, LNG0)]);

    let mut import = writer.import().expect("beginning the import");
    import.gang(&gang(2)).expect("adding a gang");
    import.cell(&cell(STEP, LNG0 + STEP, 2)).expect("adding a cell");
    import.cell(&cell(2 * STEP, LNG0, 2)).expect("adding a cell");
    // The old set is cleared and the new rows are in, uncommitted: the reader sees the old set.
    let before = view(&reader, ocean(), NO_CAP, false);
    assert_eq!(before.runs, vec![Run { lat: 0, lng: LNG0, cells: 1, color: gang(1).color }]);
    assert_eq!(reader.status().expect("status").expect("a set").cells, 1);

    let mut through = grid();
    through.through = "2026-01-02 00:00:00".to_owned();
    import.finish(&through).expect("finishing the import");
    assert_eq!(corners(&reader, ocean()), vec![(STEP, LNG0 + STEP), (2 * STEP, LNG0)]);
    let status = reader.status().expect("status").expect("a set");
    assert_eq!(status, Status { grid: through, cells: 2 });
}

#[test]
fn territory_keeps_old_set_when_import_dropped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);

    let mut import = writer.import().expect("beginning the import");
    import.gang(&gang(2)).expect("adding a gang");
    import.cell(&cell(STEP, LNG0, 2)).expect("adding a cell");
    drop(import);

    assert_old_set(&path);
}

#[test]
fn territory_keeps_old_set_when_finish_refuses_step() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);

    for (lat_step, lng_step) in [(0, STEP), (STEP, 0), (-STEP, STEP), (STEP, -STEP)] {
        let mut import = writer.import().expect("beginning the import");
        import.gang(&gang(2)).expect("adding a gang");
        import.cell(&cell(STEP, LNG0, 2)).expect("adding a cell");
        let bad = Grid { lat_step, lng_step, ..grid() };
        let refused = import.finish(&bad);
        assert!(matches!(refused, Err(TerritoryError::BadStep)), "{lat_step}/{lng_step}");
        assert_old_set(&path);
    }
}

#[test]
fn territory_keeps_old_set_when_finish_finds_cell_off_grid() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);

    // The last four are multiples of the step that lie off the globe.
    let corners_refused = [
        (STEP / 2, LNG0),
        (STEP, LNG0 + 1),
        (-1, LNG0),
        (0, DEG_180),
        (0, -DEG_180 - STEP),
        (90_000_000, LNG0),
        (-90_000_000 - STEP, LNG0),
    ];
    for (lat, lng) in corners_refused {
        let mut import = writer.import().expect("beginning the import");
        import.gang(&gang(2)).expect("adding a gang");
        import.cell(&cell(0, LNG0, 2)).expect("adding a cell");
        import.cell(&cell(lat, lng, 2)).expect("adding a cell");
        let refused = import.finish(&grid());
        assert!(matches!(refused, Err(TerritoryError::OffGrid)), "{lat}, {lng}: {refused:?}");
        assert_old_set(&path);
    }

    // The globe's south-west corner and its north-east cell are on it.
    let edges = [cell(-90_000_000, -DEG_180, 2), cell(90_000_000 - STEP, DEG_180 - STEP, 2)];
    fill(&mut writer, &[gang(2)], &edges);
    let reader = Reader::open(&path).expect("opening the reader");
    let world = Bounds::from_degrees(-90.0, -180.0, 90.0, 180.0).expect("bounds");
    assert_eq!(corners(&reader, world), edges.iter().map(|c| (c.lat, c.lng)).collect::<Vec<_>>());
}

#[test]
fn territory_keeps_old_set_when_finish_finds_unknown_gang() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);

    let mut import = writer.import().expect("beginning the import");
    import.cell(&cell(0, LNG0, 2)).expect("adding a cell");
    import.gang(&gang(2)).expect("adding a gang");
    import.cell(&cell(STEP, LNG0, 3)).expect("adding a cell");
    let refused = import.finish(&grid());
    assert!(matches!(refused, Err(TerritoryError::UnknownGang)), "{refused:?}");
    assert_old_set(&path);

    // The writer is free for the next import.
    fill(&mut writer, &[gang(2)], &[cell(0, LNG0, 2)]);
}

#[test]
fn territory_keeps_old_set_when_cell_duplicated() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);

    let mut import = writer.import().expect("beginning the import");
    import.gang(&gang(2)).expect("adding a gang");
    import.cell(&cell(STEP, LNG0, 2)).expect("adding a cell");
    let refused = import.cell(&cell(STEP, LNG0, 1));
    assert!(matches!(refused, Err(TerritoryError::DuplicateCell)), "{refused:?}");
    drop(import);

    assert_old_set(&path);
}

#[test]
fn territory_refuses_read_when_stored_step_not_positive() {
    // Only `finish` checks the step, so a file written some other way could hold any.
    for (lat_step, lng_step) in [(0, STEP), (STEP, -STEP)] {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("territories.db");
        drop(filled(&path, &[gang(1)], &[cell(0, LNG0, 1)]));
        let raw = Connection::open(&path).expect("reopening");
        raw.execute(
            "UPDATE grid SET lat_step = ?1, lng_step = ?2 WHERE id = 1",
            [lat_step, lng_step],
        )
        .expect("writing the steps");
        drop(raw);

        let reader = Reader::open(&path).expect("opening the reader");
        let cells = reader.cells_in(ocean(), NO_CAP, false);
        assert!(matches!(cells, Err(TerritoryError::BadStep)), "{lat_step}/{lng_step}: {cells:?}");
        let held = reader.cell_at(0.01, deg(LNG0) + 0.01);
        assert!(matches!(held, Err(TerritoryError::BadStep)), "{lat_step}/{lng_step}: {held:?}");
    }
}

#[test]
fn territory_counts_zero_cells_when_import_empty() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let _writer = filled(&path, &[], &[]);

    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(reader.status().expect("status").expect("a set").cells, 0);
    assert!(corners(&reader, ocean()).is_empty());
}

#[test]
fn territory_reports_nothing_when_file_new() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let _writer = Territories::open(&path).expect("opening the writer");

    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(reader.status().expect("status"), None);
    assert_eq!(reader.cells_in(ocean(), NO_CAP, false).expect("reading"), CellsIn::NoData);
    assert_eq!(reader.cell_at(0.01, -29.99).expect("reading"), None);
}

#[test]
fn territory_finds_cells_that_meet_bounds_when_cells_straddle_edges() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // The box runs half a step inside each edge of a 5 × 5 block of cells.
    let (south, west) = (STEP / 2, LNG0 + STEP / 2);
    let (north, east) = (4 * STEP + STEP / 2, LNG0 + 4 * STEP + STEP / 2);
    let inside = cell(2 * STEP, LNG0 + 2 * STEP, 1);
    let straddles_south = cell(0, LNG0 + 2 * STEP, 1);
    let straddles_west = cell(2 * STEP, LNG0, 1);
    let straddles_north = cell(4 * STEP, LNG0 + 2 * STEP, 1);
    let straddles_east = cell(2 * STEP, LNG0 + 4 * STEP, 1);
    let outside = [
        cell(-STEP, LNG0 + 2 * STEP, 1),
        cell(2 * STEP, LNG0 - STEP, 1),
        cell(5 * STEP, LNG0 + 2 * STEP, 1),
        cell(2 * STEP, LNG0 + 5 * STEP, 1),
        cell(10 * STEP, LNG0 + 10 * STEP, 1),
    ];
    let mut cells = vec![inside, straddles_south, straddles_west, straddles_north, straddles_east];
    cells.extend(outside);
    let _writer = filled(&path, &[gang(1)], &cells);

    let reader = Reader::open(&path).expect("opening the reader");
    let found = corners(&reader, bounds(south, west, north, east));
    let expected: Vec<(i32, i32)> = [straddles_south, straddles_west, inside, straddles_east]
        .iter()
        .chain([&straddles_north])
        .map(|c| (c.lat, c.lng))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn territory_reads_line_as_north_and_east_when_corners_on_edges() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // A box on grid lines, four steps on a side.
    let (south, west, north, east) = (0, LNG0, 4 * STEP, LNG0 + 4 * STEP);
    let on_south_west = cell(south, west, 1);
    let one_step_south = cell(south - STEP, west + STEP, 1);
    let one_step_west = cell(south + STEP, west - STEP, 1);
    let on_north = cell(north, west + STEP, 1);
    let on_east = cell(south + STEP, east, 1);
    let on_north_east = cell(north, east, 1);
    let cells = [on_south_west, one_step_south, one_step_west, on_north, on_east, on_north_east];
    let _writer = filled(&path, &[gang(1)], &cells);

    let reader = Reader::open(&path).expect("opening the reader");
    let found = corners(&reader, bounds(south, west, north, east));
    let expected: Vec<(i32, i32)> =
        [on_south_west, on_east, on_north, on_north_east].iter().map(|c| (c.lat, c.lng)).collect();
    assert_eq!(found, expected);
}

#[test]
fn territory_reads_both_sides_when_bounds_cross_antimeridian() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let lngs = [DEG_180 - 100_000, DEG_180 - STEP, -DEG_180, -DEG_180 + 2 * STEP, 0];
    let cells: Vec<Cell> = lngs.iter().map(|&lng| cell(0, lng, 1)).collect();
    let _writer = filled(&path, &[gang(1)], &cells);

    let reader = Reader::open(&path).expect("opening the reader");
    // From 179.95° E across the line to 179.95° W.
    let across = bounds(0, DEG_180 - 50_000, STEP, -DEG_180 + 50_000);
    assert_eq!(
        corners(&reader, across),
        vec![(0, -DEG_180), (0, -DEG_180 + 2 * STEP), (0, DEG_180 - STEP)]
    );
    // 180° is −180°.
    let held = reader.cell_at(0.01, 180.0).expect("reading").expect("a cell");
    assert_eq!((held.lat, held.lng), (0, -DEG_180));
}

#[test]
fn territory_reads_every_cell_when_bounds_span_world() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let corners_held =
        [(-1_000_000, -DEG_180), (0, LNG0), (0, DEG_180 - STEP), (1_000_000, 100_000_000)];
    let cells: Vec<Cell> = corners_held.iter().map(|&(lat, lng)| cell(lat, lng, 1)).collect();
    let _writer = filled(&path, &[gang(1)], &cells);

    let reader = Reader::open(&path).expect("opening the reader");
    for (west, east) in [(-180.0, 180.0), (-400.0, 0.0), (10.0, 370.0)] {
        let world = Bounds::from_degrees(-90.0, west, 90.0, east).expect("bounds");
        assert_eq!(corners(&reader, world), corners_held, "{west}..{east}");
    }
}

#[test]
fn territory_keeps_cells_separate_unless_merged_when_one_gang_adjacent() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let cells: Vec<Cell> = (0..3).map(|col| cell(0, LNG0 + col * STEP, 1)).collect();
    let _writer = filled(&path, &[gang(1)], &cells);
    let color = gang(1).color;

    let reader = Reader::open(&path).expect("opening the reader");
    let separate: Vec<Run> =
        (0..3).map(|col| Run { lat: 0, lng: LNG0 + col * STEP, cells: 1, color }).collect();
    assert_eq!(view(&reader, ocean(), NO_CAP, false).runs, separate);
    let merged = view(&reader, ocean(), NO_CAP, true);
    assert_eq!(merged.runs, vec![Run { lat: 0, lng: LNG0, cells: 3, color }]);
    assert_eq!((merged.lat_step, merged.lng_step), (STEP, STEP));
}

#[test]
fn territory_ends_run_when_gang_changes_gap_opens_or_row_ends() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // Gangs 2 and 3 share a color, so only the gang tells their runs apart.
    let gangs = [gang(1), gang(2), Gang { id: 3, ..gang(2) }];
    let at = |row: i32, col: i32, gang: u32| cell(row * STEP, LNG0 + col * STEP, gang);
    let cells = [
        at(0, 0, 1),
        at(0, 1, 1),
        at(0, 2, 2),
        at(0, 3, 3),
        at(0, 5, 3),
        at(0, 6, 3),
        // The next row starts one step east of where the last ended.
        at(1, 7, 3),
    ];
    let _writer = filled(&path, &gangs, &cells);

    let reader = Reader::open(&path).expect("opening the reader");
    let (one, two) = (gang(1).color, gang(2).color);
    let run = |row: i32, col: i32, cells: u32, color: Color| Run {
        lat: row * STEP,
        lng: LNG0 + col * STEP,
        cells,
        color,
    };
    let expected = vec![
        run(0, 0, 2, one),
        run(0, 2, 1, two),
        run(0, 3, 1, two),
        run(0, 5, 2, two),
        run(1, 7, 1, two),
    ];
    assert_eq!(view(&reader, ocean(), NO_CAP, true).runs, expected);

    // A view that ends mid-run ends the run with it.
    let narrow = bounds(0, LNG0, 0, LNG0 + 5 * STEP);
    let expected = vec![run(0, 0, 2, one), run(0, 2, 1, two), run(0, 3, 1, two), run(0, 5, 1, two)];
    assert_eq!(view(&reader, narrow, NO_CAP, true).runs, expected);
}

#[test]
fn territory_stops_run_when_row_reaches_antimeridian() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let lngs = [DEG_180 - 2 * STEP, DEG_180 - STEP, -DEG_180, -DEG_180 + STEP];
    let cells: Vec<Cell> = lngs.iter().map(|&lng| cell(0, lng, 1)).collect();
    let _writer = filled(&path, &[gang(1)], &cells);

    let reader = Reader::open(&path).expect("opening the reader");
    let color = gang(1).color;
    let across = bounds(0, DEG_180 - 100_000, 0, -DEG_180 + 100_000);
    assert_eq!(
        view(&reader, across, NO_CAP, true).runs,
        vec![
            Run { lat: 0, lng: -DEG_180, cells: 2, color },
            Run { lat: 0, lng: DEG_180 - 2 * STEP, cells: 2, color },
        ]
    );
}

#[test]
fn territory_finds_cell_at_point_when_point_on_edges_corners_or_inside() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // A 3 × 3 block on the equator, each cell its own gang, numbered from the south-west. The
    // middle cell's corner is (0, LNG0).
    let id = |row: i32, col: i32| u32::try_from(row * 3 + col + 1).expect("an id");
    let mut cells = Vec::new();
    for row in 0..3 {
        for col in 0..3 {
            let mut held = cell((row - 1) * STEP, LNG0 + (col - 1) * STEP, id(row, col));
            held.count = 100 + id(row, col);
            cells.push(held);
        }
    }
    let gangs: Vec<Gang> = (1..=9).map(gang).collect();
    let _writer = filled(&path, &gangs, &cells);
    let reader = Reader::open(&path).expect("opening the reader");
    let gang_at = |lat: i32, lng: i32| {
        reader.cell_at(deg(lat), deg(lng)).expect("reading").map(|held| held.gang)
    };

    let middle = id(1, 1);
    let (mid, half) = (STEP / 2, LNG0 + STEP / 2);
    let cases = [
        ("inside", (mid, half), middle),
        ("south edge", (0, half), middle),
        ("west edge", (mid, LNG0), middle),
        ("north edge", (STEP, half), id(2, 1)),
        ("east edge", (mid, LNG0 + STEP), id(1, 2)),
        ("south-west corner", (0, LNG0), middle),
        ("south-east corner", (0, LNG0 + STEP), id(1, 2)),
        ("north-west corner", (STEP, LNG0), id(2, 1)),
        ("north-east corner", (STEP, LNG0 + STEP), id(2, 2)),
        ("just south", (-1, half), id(0, 1)),
        ("just west", (mid, LNG0 - 1), id(1, 0)),
    ];
    for (name, (lat, lng), expected) in cases {
        assert_eq!(gang_at(lat, lng), Some(expected), "{name}");
    }

    let held = reader.cell_at(deg(mid), deg(half)).expect("reading").expect("a cell");
    let expected = Held {
        lat: 0,
        lng: LNG0,
        lat_step: STEP,
        lng_step: STEP,
        gang: middle,
        name: gang(middle).name,
        color: gang(middle).color,
        count: 100 + middle,
        users: 2,
        user_id: 7,
        relay: 1,
        towers: 0,
    };
    assert_eq!(held, expected);

    assert_eq!(gang_at(3 * STEP, half), None, "an unheld cell");
    for (lat, lon) in [(f64::NAN, 0.0), (0.0, f64::INFINITY), (90.5, 0.0), (0.0, 181.0)] {
        assert_eq!(reader.cell_at(lat, lon).expect("reading"), None, "{lat}, {lon}");
    }
}

#[test]
fn territory_refuses_rather_than_truncates_when_cells_over_cap() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // Two rows of five, one each side of a band's edge at 1° N, so the cap spans two reads.
    let mut cells = Vec::new();
    for lat in [1_000_000 - STEP, 1_000_000] {
        for col in 0..5 {
            cells.push(cell(lat, LNG0 + col * STEP, 1));
        }
    }
    let _writer = filled(&path, &[gang(1)], &cells);
    let reader = Reader::open(&path).expect("opening the reader");
    let around = bounds(900_000, LNG0, 1_100_000, LNG0 + 200_000);

    for merge in [false, true] {
        let admitted = view(&reader, around, 10, merge);
        let held: u32 = admitted.runs.iter().map(|run| run.cells).sum();
        assert_eq!(held, 10, "merge: {merge}");
        let refused = reader.cells_in(around, 9, merge).expect("reading");
        assert_eq!(refused, CellsIn::OverCap, "merge: {merge}");
    }
    assert_eq!(reader.cells_in(around, 0, false).expect("reading"), CellsIn::OverCap);
}

#[test]
fn territory_rebuilds_file_empty_when_user_version_differs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let other = Connection::open(&path).expect("creating");
    other.pragma_update(None, "journal_mode", "WAL").expect("WAL");
    other
        .execute_batch("CREATE TABLE cell (x INTEGER); INSERT INTO cell VALUES (1);")
        .expect("creating a table");
    other.pragma_update(None, "application_id", APPLICATION_ID).expect("stamping");
    other.pragma_update(None, "user_version", SCHEMA_VERSION + 1).expect("stamping");
    drop(other);

    let refused = Reader::open(&path);
    assert!(
        matches!(
            refused,
            Err(TerritoryError::OtherVersion { found, ours })
                if found == SCHEMA_VERSION + 1 && ours == SCHEMA_VERSION
        ),
        "{:?}",
        refused.err()
    );

    let mut writer = Territories::open(&path).expect("rebuilding");
    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(reader.status().expect("status"), None);
    fill(&mut writer, &[gang(1)], &[cell(0, LNG0, 1)]);
    assert_eq!(corners(&reader, ocean()), vec![(0, LNG0)]);
}

#[test]
fn territory_refuses_file_untouched_when_not_territories() {
    // Each with another application_id or with objects under no markers, like a capture.
    let setups = [
        "CREATE TABLE capture (id INTEGER PRIMARY KEY); PRAGMA user_version = 12;",
        "CREATE TABLE unrelated (id INTEGER);",
        "PRAGMA application_id = 4660; PRAGMA user_version = 1;",
    ];
    for setup in setups {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("capture.db");
        let other = Connection::open(&path).expect("creating");
        other.execute_batch(setup).expect("setting up");
        drop(other);
        assert_refused_untouched(&path, setup);
        assert_eq!(names_beside(&path), ["capture.db"], "{setup}");
    }

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("notes.db");
    std::fs::write(&path, "not a database\n".repeat(300)).expect("writing");
    assert_refused_untouched(&path, "text");
    assert_eq!(names_beside(&path), ["notes.db"]);

    // A capture is always WAL. Reading its markers read-only can leave an empty `-wal` and a
    // `-shm` beside it, as any SQLite reader does, and the database file stays as it was.
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("capture.db");
    let other = Connection::open(&path).expect("creating");
    other.pragma_update(None, "journal_mode", "WAL").expect("WAL");
    other
        .execute_batch(
            "CREATE TABLE capture (id INTEGER PRIMARY KEY); INSERT INTO capture VALUES (1); \
             PRAGMA user_version = 12;",
        )
        .expect("setting up");
    drop(other);

    assert_refused_untouched(&path, "WAL");
    for name in names_beside(&path) {
        assert!(
            ["capture.db", "capture.db-wal", "capture.db-shm"].contains(&name.as_str()),
            "{name}"
        );
    }
    let wal = path.with_file_name("capture.db-wal");
    if wal.exists() {
        assert_eq!(std::fs::metadata(&wal).expect("the WAL").len(), 0);
    }
    let owner = Connection::open(&path).expect("reopening");
    let id: i64 = owner.query_row("SELECT id FROM capture", [], |r| r.get(0)).expect("the row");
    assert_eq!(id, 1);
    let version: i32 =
        owner.pragma_query_value(None, "user_version", |r| r.get(0)).expect("the version");
    assert_eq!(version, 12);
}

/// Both open calls refuse the file at `path`, and its bytes stay as they were.
fn assert_refused_untouched(path: &Path, setup: &str) {
    let before = std::fs::read(path).expect("reading");
    let writing = Territories::open(path).err();
    assert!(matches!(writing, Some(TerritoryError::NotTerritories(_))), "{setup}: {writing:?}");
    let reading = Reader::open(path).err();
    assert!(matches!(reading, Some(TerritoryError::NotTerritories(_))), "{setup}: {reading:?}");
    assert_eq!(std::fs::read(path).expect("reading"), before, "{setup}");
}

/// The names in the directory that holds `path`, sorted.
fn names_beside(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(path.parent().expect("a directory"))
        .expect("listing")
        .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn territory_creates_schema_when_file_empty() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    std::fs::write(&path, b"").expect("creating an empty file");

    let mut writer = Territories::open(&path).expect("opening the writer");
    fill(&mut writer, &[gang(1)], &[cell(0, LNG0, 1)]);
    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(corners(&reader, ocean()), vec![(0, LNG0)]);
}

#[test]
fn territory_keeps_schema_shape_when_schema_version_unchanged() {
    // As `store_keeps_schema_shape_when_schema_version_unchanged`, for the territory file.
    const SHAPE: ShapeFile =
        ShapeFile { path: "tests/territory_shape.txt", source: "territory.rs" };
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    drop(Territories::open(&path).expect("creating"));

    let conn = Connection::open(&path).expect("reopening");
    let shape = schema_shape(&conn);
    let (_, body) = split_shape(&shape);
    let file = include_str!("../territory_shape.txt");
    let (file_version, file_body) = split_shape(file);
    let check = shape_check(SCHEMA_VERSION, body, file_version, file_body);
    if let Some(failure) = shape_failure(check, SCHEMA_VERSION, body, file, &SHAPE) {
        panic!("{failure}");
    }
}

/// The large set's rows and columns: 300,000 cells.
const ROWS: i32 = 600;
const COLS: i32 = 500;

/// Gangs in the large set.
const GANGS: i32 = 50;

/// The longest the large set's import may take: about ten times the 0.87 s it takes on an M-series
/// Mac. A tripwire for a commit per row or a quadratic insert, not a benchmark: CI runs the dev
/// profile, where the bundled SQLite is unoptimized.
const IMPORT_BOUND: Duration = Duration::from_secs(10);

/// The longest the large set's reads may take, all of them together: they take 18 ms on an M-series
/// Mac. A tripwire for a quadratic read, not a benchmark, as [`IMPORT_BOUND`] is, and wide enough
/// to hold on a loaded CI runner that runs the suite in parallel.
const READ_BOUND: Duration = Duration::from_secs(1);

/// The large set's gang at a row and column: runs of seven cells, each a gang apart from the next.
fn large_gang(row: i32, col: i32) -> u32 {
    u32::try_from((col / 7 + row) % GANGS + 1).expect("a gang")
}

#[test]
fn territory_imports_and_reads_within_bounds_when_set_large() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = Territories::open(&path).expect("opening the writer");

    let started = Instant::now();
    let mut import = writer.import().expect("beginning the import");
    for id in 1..=GANGS {
        import.gang(&gang(u32::try_from(id).expect("an id"))).expect("adding a gang");
    }
    for row in 0..ROWS {
        for col in 0..COLS {
            let held = cell(row * STEP, LNG0 + col * STEP, large_gang(row, col));
            import.cell(&held).expect("adding a cell");
        }
    }
    import.finish(&grid()).expect("finishing the import");
    let imported = started.elapsed();
    assert!(imported < IMPORT_BOUND, "the import took {imported:?}");

    let reader = Reader::open(&path).expect("opening the reader");
    let started = Instant::now();
    let status = reader.status().expect("status").expect("a set");
    assert_eq!(status.cells, u32::try_from(ROWS * COLS).expect("a count"));

    // Rows 100 to 199 and columns 50 to 149: the box's edges are grid lines, so the row and column
    // one step south and west stay out.
    let (rows, cols) = (100..200, 50..150);
    let window = bounds(
        rows.start * STEP,
        LNG0 + cols.start * STEP,
        (rows.end - 1) * STEP,
        LNG0 + (cols.end - 1) * STEP,
    );
    let cells = rows.len() * cols.len();
    let separate = view(&reader, window, NO_CAP, false);
    assert_eq!(separate.runs.len(), cells);
    let merged = view(&reader, window, NO_CAP, true);
    // Each row's runs are the groups of seven columns the window touches.
    let groups = usize::try_from((cols.end - 1) / 7 - cols.start / 7 + 1).expect("a count");
    assert_eq!(merged.runs.len(), groups * rows.len());
    assert_eq!(merged.runs.iter().map(|run| run.cells as usize).sum::<usize>(), cells);

    let (row, col) = (321, 456);
    let point = (deg(row * STEP + STEP / 2), deg(LNG0 + col * STEP + STEP / 2));
    let held = reader.cell_at(point.0, point.1).expect("reading").expect("a cell");
    assert_eq!(held.gang, large_gang(row, col));
    let read = started.elapsed();
    assert!(read < READ_BOUND, "the reads took {read:?}");
}
