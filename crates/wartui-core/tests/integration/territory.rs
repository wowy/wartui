//! The territory cache, end to end through real SQLite files.
//!
//! Every fixture is synthetic: made-up gangs, and cells in open ocean near 0° N 30° W, or at the
//! antimeridian on the equator. Coordinates are micro-degrees, with a 0.02° step in most tests.

use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use wartui_core::territory::{
    APPLICATION_ID, Bounds, Cell, CellsIn, Color, Gang, Grid, Held, Reader, Region, Run,
    SCHEMA_VERSION, Status, Territories, TerritoryError, Tile, View, ViewIn,
};

use crate::store::{ShapeFile, schema_shape, shape_check, shape_failure, split_shape};

/// A cell's side, in micro-degrees: 0.02°.
const STEP: i32 = 20_000;

/// One degree, in micro-degrees: a tile's side.
const DEG: i32 = 1_000_000;

/// Open ocean: 30° W.
const LNG0: i32 = -30_000_000;

/// 180° in micro-degrees.
const DEG_180: i32 = 180_000_000;

/// Room for every cell a test holds.
const NO_CAP: usize = 1_000_000;

/// When [`grid`] says it was fetched.
const FETCHED_AT: i64 = 1_767_225_600;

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
        fetched_at: FETCHED_AT,
        lat_step: STEP,
        lng_step: STEP,
    }
}

/// [`grid`], fetched at `fetched_at`.
fn grid_at(fetched_at: i64) -> Grid {
    Grid { fetched_at, ..grid() }
}

fn region(south: i16, west: i16, north: i16, east: i16) -> Region {
    Region::new(south, west, north, east).expect("a region")
}

/// The tiles around 0° N 30° W: 2° each way, 16 tiles.
fn ocean_region() -> Region {
    region(-2, -32, 2, -28)
}

/// Every tile.
fn world() -> Region {
    region(-90, -180, 90, 180)
}

/// Degrees for `micro` micro-degrees, which convert back exactly.
fn deg(micro: i32) -> f64 {
    f64::from(micro) / 1_000_000.0
}

fn bounds(south: i32, west: i32, north: i32, east: i32) -> Bounds {
    Bounds::from_degrees(deg(south), deg(west), deg(north), deg(east)).expect("bounds")
}

/// Replace `region` with `gangs` and `cells`, every one of which it owns, as `grid` fetched.
fn fill_grid(
    writer: &mut Territories,
    region: Region,
    gangs: &[Gang],
    cells: &[Cell],
    grid: &Grid,
) {
    let mut import = writer.import(region).expect("beginning the import");
    for gang in gangs {
        import.gang(gang).expect("adding a gang");
    }
    for cell in cells {
        assert!(import.cell(cell).expect("adding a cell"), "{cell:?} lies outside {region:?}");
    }
    import.finish(grid).expect("finishing the import");
}

/// Replace `region` with `gangs` and `cells`, every one of which it owns.
fn fill(writer: &mut Territories, region: Region, gangs: &[Gang], cells: &[Cell]) {
    fill_grid(writer, region, gangs, cells, &grid());
}

/// A writer on a new file at `path`, with `region` filled with `gangs` and `cells`.
fn filled_in(path: &Path, region: Region, gangs: &[Gang], cells: &[Cell]) -> Territories {
    let mut writer = Territories::open(path).expect("opening the writer");
    fill(&mut writer, region, gangs, cells);
    writer
}

/// A writer on a new file at `path`, with [`ocean_region`] filled with `gangs` and `cells`.
fn filled(path: &Path, gangs: &[Gang], cells: &[Cell]) -> Territories {
    filled_in(path, ocean_region(), gangs, cells)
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
    bounds(-DEG, LNG0 - DEG, DEG, LNG0 + DEG)
}

/// The stored tiles that meet [`ocean`], as `(lat, lng, fetched_at, cells)`.
fn ocean_tiles(reader: &Reader) -> Vec<(i16, i16, i64, u32)> {
    let tiles = reader.tiles_in(ocean()).expect("reading tiles");
    tiles.iter().map(|t| (t.lat, t.lng, t.fetched_at, t.cells)).collect()
}

/// The ids of the gangs the file at `path` holds, in order.
fn gang_ids(path: &Path) -> Vec<u32> {
    let conn = Connection::open(path).expect("opening");
    let mut ids = conn.prepare("SELECT id FROM gang ORDER BY id").expect("preparing");
    ids.query_map([], |r| r.get(0)).expect("reading").collect::<Result<_, _>>().expect("ids")
}

/// The tile the old region holds: 0° N 30° W.
fn old_region() -> Region {
    region(0, -30, 1, -29)
}

/// The old region the refusal tests start from: one tile, with one cell of gang 1.
fn old_set(path: &Path) -> Territories {
    filled_in(path, old_region(), &[gang(1)], &[cell(0, LNG0, 1)])
}

fn assert_old_set(path: &Path) {
    let reader = Reader::open(path).expect("opening the reader");
    assert_eq!(corners(&reader, ocean()), vec![(0, LNG0)]);
    let status = reader.status().expect("status").expect("a set");
    assert_eq!((status.cells, status.tiles), (1, 1));
    assert_eq!(ocean_tiles(&reader), vec![(0, -30, FETCHED_AT, 1)]);
}

#[test]
fn territory_replaces_region_atomically_when_reader_open_throughout() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);
    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(corners(&reader, ocean()), vec![(0, LNG0)]);

    let mut import = writer.import(old_region()).expect("beginning the import");
    import.gang(&gang(2)).expect("adding a gang");
    assert!(import.cell(&cell(STEP, LNG0 + STEP, 2)).expect("adding a cell"));
    assert!(import.cell(&cell(2 * STEP, LNG0, 2)).expect("adding a cell"));
    // The old region is cleared and the new rows are in, uncommitted: the reader sees the old one.
    let before = view(&reader, ocean(), NO_CAP, false);
    assert_eq!(before.runs, vec![Run { lat: 0, lng: LNG0, cells: 1, color: gang(1).color }]);
    assert_eq!(ocean_tiles(&reader), vec![(0, -30, FETCHED_AT, 1)]);

    let through = Grid { through: "2026-01-02 00:00:00".to_owned(), ..grid_at(FETCHED_AT + 60) };
    import.finish(&through).expect("finishing the import");
    assert_eq!(corners(&reader, ocean()), vec![(STEP, LNG0 + STEP), (2 * STEP, LNG0)]);
    assert_eq!(ocean_tiles(&reader), vec![(0, -30, FETCHED_AT + 60, 2)]);
    let status = reader.status().expect("status").expect("a set");
    assert_eq!(status, Status { grid: through, cells: 2, tiles: 1, oldest: Some(FETCHED_AT + 60) });
}

#[test]
fn territory_keeps_other_tiles_when_region_replaced() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // Three tiles in a row: 31° W, 30° W and 29° W.
    let west = cell(0, LNG0 - STEP, 1);
    let east = cell(0, LNG0 + DEG, 3);
    let mut writer = filled_in(&path, region(0, -31, 1, -30), &[gang(1)], &[west]);
    fill_grid(&mut writer, region(0, -29, 1, -28), &[gang(3)], &[east], &grid_at(FETCHED_AT + 1));
    fill_grid(
        &mut writer,
        old_region(),
        &[gang(2)],
        &[cell(0, LNG0, 2), cell(STEP, LNG0, 2)],
        &grid_at(FETCHED_AT + 2),
    );

    // The middle tile again, with one cell.
    let middle = cell(2 * STEP, LNG0 + STEP, 2);
    fill_grid(&mut writer, old_region(), &[gang(2)], &[middle], &grid_at(FETCHED_AT + 3));

    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(
        corners(&reader, ocean()),
        vec![(west.lat, west.lng), (east.lat, east.lng), (middle.lat, middle.lng)]
    );
    assert_eq!(
        ocean_tiles(&reader),
        vec![(0, -31, FETCHED_AT, 1), (0, -30, FETCHED_AT + 3, 1), (0, -29, FETCHED_AT + 1, 1)]
    );
    let status = reader.status().expect("status").expect("a set");
    let oldest = Some(FETCHED_AT);
    assert_eq!(status, Status { grid: grid_at(FETCHED_AT + 3), cells: 3, tiles: 3, oldest });
}

#[test]
fn territory_status_gives_oldest_fetch_when_tiles_stored() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = Territories::open(&path).expect("opening the writer");
    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(reader.status().expect("status"), None, "nothing stored");

    // The newer tile first, so the oldest is not the last written.
    fill_grid(&mut writer, region(0, -29, 1, -28), &[gang(1)], &[], &grid_at(FETCHED_AT + 9));
    fill_grid(&mut writer, region(0, -31, 1, -30), &[gang(1)], &[], &grid_at(FETCHED_AT + 2));

    let status = reader.status().expect("status").expect("a set");
    assert_eq!((status.tiles, status.oldest), (2, Some(FETCHED_AT + 2)));
    assert_eq!(status.grid.fetched_at, FETCHED_AT + 2, "the newest import's grid");
}

#[test]
fn territory_skips_cell_when_region_does_not_own_corner() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = Territories::open(&path).expect("opening the writer");

    let mut import = writer.import(old_region()).expect("beginning the import");
    import.gang(&gang(1)).expect("adding a gang");
    let skipped = [
        ("a step south", cell(-STEP, LNG0, 1)),
        ("a step west", cell(0, LNG0 - STEP, 1)),
        ("on the north edge", cell(DEG, LNG0, 1)),
        ("on the east edge", cell(0, LNG0 + DEG, 1)),
        ("on the north-east corner", cell(DEG, LNG0 + DEG, 1)),
    ];
    for (name, outside) in skipped {
        assert!(!import.cell(&outside).expect("offering a cell"), "{name}");
    }
    let owned = [cell(0, LNG0, 1), cell(DEG - STEP, LNG0 + DEG - STEP, 1)];
    for inside in owned {
        assert!(import.cell(&inside).expect("adding a cell"), "{inside:?}");
    }
    import.finish(&grid()).expect("finishing the import");

    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(corners(&reader, ocean()), owned.iter().map(|c| (c.lat, c.lng)).collect::<Vec<_>>());
    assert_eq!(ocean_tiles(&reader), vec![(0, -30, FETCHED_AT, 2)]);
}

#[test]
fn territory_keeps_old_set_when_import_dropped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);

    let mut import = writer.import(old_region()).expect("beginning the import");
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
        let mut import = writer.import(old_region()).expect("beginning the import");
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

    // Inside a region around the old tile, each off the grid.
    let around = region(-1, -31, 1, -29);
    for (lat, lng) in [(STEP / 2, LNG0), (STEP, LNG0 + 1), (-1, LNG0)] {
        let mut import = writer.import(around).expect("beginning the import");
        import.gang(&gang(2)).expect("adding a gang");
        import.cell(&cell(0, LNG0, 2)).expect("adding a cell");
        assert!(import.cell(&cell(lat, lng, 2)).expect("adding a cell"), "{lat}, {lng}");
        let refused = import.finish(&grid());
        assert!(matches!(refused, Err(TerritoryError::OffGrid)), "{lat}, {lng}: {refused:?}");
        assert_old_set(&path);
    }
}

#[test]
fn territory_skips_cell_when_corner_off_globe() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = Territories::open(&path).expect("opening the writer");

    // Multiples of the step that lie off the globe: no region owns them.
    let mut import = writer.import(world()).expect("beginning the import");
    import.gang(&gang(2)).expect("adding a gang");
    let off_globe =
        [(0, DEG_180), (0, -DEG_180 - STEP), (90 * DEG, LNG0), (-90 * DEG - STEP, LNG0)];
    for (lat, lng) in off_globe {
        assert!(!import.cell(&cell(lat, lng, 2)).expect("offering a cell"), "{lat}, {lng}");
    }
    // The globe's south-west corner and its north-east cell are on it.
    let edges = [cell(-90 * DEG, -DEG_180, 2), cell(90 * DEG - STEP, DEG_180 - STEP, 2)];
    for edge in edges {
        assert!(import.cell(&edge).expect("adding a cell"), "{edge:?}");
    }
    import.finish(&grid()).expect("finishing the import");

    let reader = Reader::open(&path).expect("opening the reader");
    let globe = Bounds::from_degrees(-90.0, -180.0, 90.0, 180.0).expect("bounds");
    assert_eq!(corners(&reader, globe), edges.iter().map(|c| (c.lat, c.lng)).collect::<Vec<_>>());
    let status = reader.status().expect("status").expect("a set");
    assert_eq!((status.cells, status.tiles), (2, 180 * 360));
}

#[test]
fn territory_keeps_old_set_when_finish_finds_unknown_gang() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);

    let mut import = writer.import(old_region()).expect("beginning the import");
    import.cell(&cell(0, LNG0, 2)).expect("adding a cell");
    import.gang(&gang(2)).expect("adding a gang");
    import.cell(&cell(STEP, LNG0, 3)).expect("adding a cell");
    let refused = import.finish(&grid());
    assert!(matches!(refused, Err(TerritoryError::UnknownGang)), "{refused:?}");
    assert_old_set(&path);

    // The writer is free for the next import.
    fill(&mut writer, old_region(), &[gang(2)], &[cell(0, LNG0, 2)]);
}

#[test]
fn territory_checks_only_region_when_other_tile_breaks_rules() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);
    // A cell west of the old tile, off the grid and of an unlisted gang, written some other way:
    // `finish` checks a tile at its own import, so an import elsewhere does not look at it.
    let raw = Connection::open(&path).expect("reopening");
    raw.execute(
        "INSERT INTO cell (band, lng, lat, gang, count, users, user_id, relay, towers) \
         VALUES (0, ?1, 0, 99, 1, 1, 1, 0, 0)",
        [LNG0 - STEP + 1],
    )
    .expect("writing a cell");
    drop(raw);

    fill(&mut writer, region(0, -29, 1, -28), &[gang(2)], &[cell(0, LNG0 + DEG, 2)]);
    // The old tile's gang need not be listed again.
    fill(&mut writer, old_region(), &[], &[cell(STEP, LNG0, 1)]);
    // Importing the tile that holds the bad cell clears it.
    fill(&mut writer, region(0, -31, 1, -30), &[], &[]);

    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(corners(&reader, ocean()), vec![(0, LNG0 + DEG), (STEP, LNG0)]);
}

#[test]
fn territory_keeps_old_set_when_cell_duplicated() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);

    let mut import = writer.import(old_region()).expect("beginning the import");
    import.gang(&gang(2)).expect("adding a gang");
    import.cell(&cell(STEP, LNG0, 2)).expect("adding a cell");
    let refused = import.cell(&cell(STEP, LNG0, 1));
    assert!(matches!(refused, Err(TerritoryError::DuplicateCell)), "{refused:?}");
    drop(import);

    assert_old_set(&path);
}

#[test]
fn territory_deletes_other_tiles_when_step_changes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // Gang 1 west of the old tile, gang 2 in it, and gang 4 in both; gang 3 comes with the new
    // step.
    let beside = region(0, -31, 1, -30);
    let mut writer = filled_in(
        &path,
        beside,
        &[gang(1), gang(4)],
        &[cell(0, LNG0 - STEP, 1), cell(STEP, LNG0 - STEP, 4)],
    );
    fill(&mut writer, old_region(), &[gang(2), gang(4)], &[cell(0, LNG0, 2), cell(STEP, LNG0, 4)]);
    assert_eq!(gang_ids(&path), vec![1, 2, 4]);

    let coarse = Grid { lat_step: 2 * STEP, lng_step: 2 * STEP, ..grid_at(FETCHED_AT + 1) };
    fill_grid(&mut writer, old_region(), &[gang(3)], &[cell(2 * STEP, LNG0, 3)], &coarse);

    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(corners(&reader, ocean()), vec![(2 * STEP, LNG0)]);
    assert_eq!(ocean_tiles(&reader), vec![(0, -30, FETCHED_AT + 1, 1)]);
    assert_eq!(reader.status().expect("status").expect("a set").grid, coarse);
    assert_eq!(gang_ids(&path), vec![3]);
}

#[test]
fn territory_updates_gang_when_listed_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);

    let renamed = Gang {
        id: 1,
        name: "Renamed".to_owned(),
        color: Color::from_hex("#abcdef").expect("a color"),
        logo: Some("logo".to_owned()),
    };
    // Listed by a region that holds none of its cells.
    fill(&mut writer, region(0, -31, 1, -30), std::slice::from_ref(&renamed), &[]);

    let reader = Reader::open(&path).expect("opening the reader");
    let held = reader.cell_at(deg(STEP / 2), deg(LNG0 + STEP / 2)).expect("reading");
    let held = held.expect("a cell");
    assert_eq!((held.gang, held.name, held.color), (1, renamed.name, renamed.color));
}

#[test]
fn territory_trims_oldest_tiles_when_cells_over_cap() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // 31° W: two cells of gang 1, fetched first. 30° W and 29° W, fetched together: two cells of
    // gang 2, then one of gang 3.
    let mut writer = filled_in(
        &path,
        region(0, -31, 1, -30),
        &[gang(1)],
        &[cell(0, LNG0 - STEP, 1), cell(STEP, LNG0 - STEP, 1)],
    );
    fill_grid(
        &mut writer,
        region(0, -30, 1, -28),
        &[gang(2), gang(3)],
        &[cell(0, LNG0, 2), cell(STEP, LNG0, 2), cell(0, LNG0 + DEG, 3)],
        &grid_at(FETCHED_AT + 1),
    );
    let reader = Reader::open(&path).expect("opening the reader");
    let all = ocean_tiles(&reader);
    assert_eq!(all.len(), 3);

    for cap in [5, 6, u32::MAX] {
        assert_eq!(writer.trim(cap, FETCHED_AT + 1, &[]).expect("trimming"), 0, "{cap}");
        assert_eq!(ocean_tiles(&reader), all, "{cap}");
    }
    assert_eq!(gang_ids(&path), vec![1, 2, 3]);

    // The oldest tile goes, and the three cells left fit.
    assert_eq!(writer.trim(4, FETCHED_AT + 1, &[]).expect("trimming"), 1);
    assert_eq!(ocean_tiles(&reader), all[1..].to_vec());
    assert_eq!(gang_ids(&path), vec![2, 3]);

    // A tie goes west first.
    assert_eq!(writer.trim(1, FETCHED_AT + 1, &[]).expect("trimming"), 1);
    assert_eq!(ocean_tiles(&reader), all[2..].to_vec());
    assert_eq!(corners(&reader, ocean()), vec![(0, LNG0 + DEG)]);
    assert_eq!(gang_ids(&path), vec![3]);
    let status = reader.status().expect("status").expect("a set");
    assert_eq!((status.cells, status.tiles), (1, 1));

    assert_eq!(writer.trim(0, FETCHED_AT + 1, &[]).expect("trimming"), 1);
    assert!(ocean_tiles(&reader).is_empty());
    assert!(gang_ids(&path).is_empty());
}

/// `conn`'s `data_version`, which moves when another connection commits.
fn data_version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "data_version", |r| r.get(0)).expect("reading data_version")
}

#[test]
fn territory_trim_keeps_empty_tiles_when_past_cap() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // 31° W fetched first and holding nothing; 30° W fetched later, holding two cells.
    let mut writer = filled_in(&path, region(0, -31, 1, -30), &[], &[]);
    fill_grid(
        &mut writer,
        region(0, -30, 1, -29),
        &[gang(1)],
        &[cell(0, LNG0, 1), cell(STEP, LNG0, 1)],
        &grid_at(FETCHED_AT + 1),
    );

    // The empty tile is the oldest, but removing it frees nothing.
    assert_eq!(writer.trim(1, FETCHED_AT + 1, &[]).expect("trimming"), 1);
    let reader = Reader::open(&path).expect("opening the reader");
    assert_eq!(ocean_tiles(&reader), vec![(0, -31, FETCHED_AT, 0)]);
    assert!(gang_ids(&path).is_empty());

    // Over no cap with only an empty tile left, nothing goes.
    assert_eq!(writer.trim(0, FETCHED_AT + 1, &[]).expect("trimming"), 0);
    assert_eq!(ocean_tiles(&reader), vec![(0, -31, FETCHED_AT, 0)]);
}

#[test]
fn territory_trim_keeps_tiles_in_kept_regions_when_past_cap() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    // 31° W: two cells, fetched first. 30° W: two cells, then 29° W: one, each fetched later.
    let mut writer = filled_in(
        &path,
        region(0, -31, 1, -30),
        &[gang(1)],
        &[cell(0, LNG0 - DEG, 1), cell(STEP, LNG0 - DEG, 1)],
    );
    fill_grid(
        &mut writer,
        region(0, -30, 1, -29),
        &[gang(2)],
        &[cell(0, LNG0, 2), cell(STEP, LNG0, 2)],
        &grid_at(FETCHED_AT + 1),
    );
    fill_grid(
        &mut writer,
        region(0, -29, 1, -28),
        &[gang(3)],
        &[cell(0, LNG0 + DEG, 3)],
        &grid_at(FETCHED_AT + 2),
    );
    let now = FETCHED_AT + 2;
    let oldest = [region(0, -31, 1, -30)];
    let reader = Reader::open(&path).expect("opening the reader");
    let all = ocean_tiles(&reader);
    assert_eq!(all.len(), 3);

    // The oldest tile is kept, so the next oldest goes in its place.
    assert_eq!(writer.trim(3, now, &oldest).expect("trimming"), 1);
    assert_eq!(ocean_tiles(&reader), vec![all[0], all[2]]);
    assert_eq!(gang_ids(&path), vec![1, 3]);

    // Under a cap of none, every tile outside the kept region goes, and the kept one stays over
    // the cap.
    let watcher = Connection::open(&path).expect("opening");
    let before = data_version(&watcher);
    assert_eq!(writer.trim(0, now, &oldest).expect("trimming"), 1);
    assert_ne!(data_version(&watcher), before, "a trim that removes a tile commits");
    assert_eq!(ocean_tiles(&reader), vec![all[0]]);
    assert_eq!(gang_ids(&path), vec![1]);

    // Only kept tiles hold cells: nothing goes, and nothing is written.
    let before = data_version(&watcher);
    for keep in [&oldest[..], &[region(0, -32, 1, -28)], &[region(-1, -40, 1, -30), oldest[0]]] {
        assert_eq!(writer.trim(0, now, keep).expect("trimming"), 0, "{keep:?}");
    }
    assert_eq!(data_version(&watcher), before);
    assert_eq!(ocean_tiles(&reader), vec![all[0]]);
    let status = reader.status().expect("status").expect("a set");
    assert_eq!((status.cells, status.tiles), (2, 1));
}

#[test]
fn territory_trim_removes_future_stamped_tiles_first_when_clock_moved_back() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let now = FETCHED_AT + 10;
    // One cell each: 31° W stamped ahead of `now`, 30° W the oldest, 29° W just before `now`.
    let mut writer = Territories::open(&path).expect("opening the writer");
    for (west, at) in [(-31, now + 1000), (-30, FETCHED_AT), (-29, now - 1)] {
        let corner = i32::from(west) * DEG;
        fill_grid(
            &mut writer,
            region(0, west, 1, west + 1),
            &[gang(1)],
            &[cell(0, corner, 1)],
            &grid_at(at),
        );
    }
    let reader = Reader::open(&path).expect("opening the reader");

    // The future tile looks newest, and goes first.
    assert_eq!(writer.trim(2, now, &[]).expect("trimming"), 1);
    assert_eq!(ocean_tiles(&reader), vec![(0, -30, FETCHED_AT, 1), (0, -29, now - 1, 1)]);

    // Then the oldest.
    assert_eq!(writer.trim(1, now, &[]).expect("trimming"), 1);
    assert_eq!(ocean_tiles(&reader), vec![(0, -29, now - 1, 1)]);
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
fn territory_stores_empty_tiles_when_region_holds_no_cell() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let _writer = filled_in(&path, region(0, -31, 2, -29), &[], &[]);

    let reader = Reader::open(&path).expect("opening the reader");
    let status = reader.status().expect("status").expect("a set");
    assert_eq!((status.cells, status.tiles), (0, 4));
    assert!(corners(&reader, ocean()).is_empty());
    let tiles = reader.tiles_in(ocean()).expect("reading tiles");
    let expected: Vec<Tile> = [(0, -31), (0, -30), (1, -31), (1, -30)]
        .iter()
        .map(|&(lat, lng)| Tile { lat, lng, fetched_at: FETCHED_AT, cells: 0 })
        .collect();
    assert_eq!(tiles, expected);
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
    assert!(reader.tiles_in(ocean()).expect("reading tiles").is_empty());
}

#[test]
fn territory_reads_tiles_on_both_sides_when_bounds_cross_antimeridian() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = filled_in(&path, region(0, 178, 1, 180), &[], &[]);
    fill(&mut writer, region(0, -180, 1, -178), &[], &[]);
    fill(&mut writer, region(0, 0, 1, 1), &[], &[]);

    let reader = Reader::open(&path).expect("opening the reader");
    // From 179.5° E across the line to 179.5° W.
    let across = bounds(DEG / 2, DEG_180 - DEG / 2, DEG / 2, -DEG_180 + DEG / 2);
    let found: Vec<(i16, i16)> =
        reader.tiles_in(across).expect("reading tiles").iter().map(|t| (t.lat, t.lng)).collect();
    assert_eq!(found, vec![(0, -180), (0, 179)]);
}

#[test]
fn territory_refuses_region_when_empty_or_off_globe() {
    let refused = [
        (0, 0, 0, 1),
        (1, 0, 0, 1),
        (0, 0, 1, 0),
        (0, 1, 1, 0),
        (-91, 0, 0, 1),
        (0, 0, 91, 1),
        (0, -181, 1, 0),
        (0, 0, 1, 181),
    ];
    for (south, west, north, east) in refused {
        assert_eq!(Region::new(south, west, north, east), None, "{south} {west} {north} {east}");
    }
    let whole = world();
    assert_eq!((whole.south(), whole.west(), whole.north(), whole.east()), (-90, -180, 90, 180));
    assert_eq!(whole.tiles(), 180 * 360);
    assert_eq!(region(0, -31, 2, -29).tiles(), 4);
}

#[test]
fn territory_covers_tiles_that_meet_bounds_when_region_planned() {
    let covering = |s: f64, w: f64, n: f64, e: f64| {
        Region::covering(Bounds::from_degrees(s, w, n, e).expect("bounds"))
    };
    let cases = [
        ("a plain box", (0.5, -30.5, 1.5, -29.5), vec![region(0, -31, 2, -29)]),
        // A whole-degree edge on the north or east meets the tile beyond it.
        ("whole-degree edges", (0.0, -30.0, 1.0, -29.0), vec![region(0, -30, 2, -28)]),
        ("south of zero", (-0.5, -0.5, -0.25, -0.25), vec![region(-1, -1, 0, 0)]),
        ("the poles", (-90.0, 10.0, 90.0, 10.5), vec![region(-90, 10, 90, 11)]),
        ("the world", (-90.0, -180.0, 90.0, 180.0), vec![world()]),
        (
            "across the antimeridian",
            (0.5, 179.5, 0.5, -179.5),
            vec![region(0, 179, 1, 180), region(0, -180, 1, -179)],
        ),
        // 180° is −180°, and an east edge there meets the tile east of it.
        (
            "east edge on the antimeridian",
            (0.5, 179.0, 0.5, 180.0),
            vec![region(0, 179, 1, 180), region(0, -180, 1, -179)],
        ),
        // The two spans meet at 10° E, so every longitude is covered.
        ("spans that meet", (0.5, 10.5, 0.5, 9.5), vec![region(0, -180, 1, 180)]),
    ];
    for (name, (s, w, n, e), expected) in cases {
        assert_eq!(covering(s, w, n, e), expected, "{name}");
    }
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
    let _writer = filled_in(&path, world(), &[gang(1)], &cells);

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
    let _writer = filled_in(&path, world(), &[gang(1)], &cells);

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
    let _writer = filled_in(&path, world(), &[gang(1)], &cells);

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
fn reader_view_in_reads_old_cells_and_tiles_when_an_import_is_open() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let mut writer = old_set(&path);
    let reader = Reader::open(&path).expect("opening the reader");
    let old = ViewIn {
        cells: CellsIn::View(View {
            lat_step: STEP,
            lng_step: STEP,
            runs: vec![Run { lat: 0, lng: LNG0, cells: 1, color: gang(1).color }],
        }),
        tiles: vec![Tile { lat: 0, lng: -30, fetched_at: FETCHED_AT, cells: 1 }],
    };
    assert_eq!(reader.view_in(ocean(), NO_CAP, false).expect("reading"), old);

    let mut import = writer.import(old_region()).expect("beginning the import");
    import.gang(&gang(2)).expect("adding a gang");
    assert!(import.cell(&cell(STEP, LNG0 + STEP, 2)).expect("adding a cell"));
    // Uncommitted: the reader sees the old cells and the old tile.
    assert_eq!(reader.view_in(ocean(), NO_CAP, false).expect("reading"), old);

    import.finish(&grid_at(FETCHED_AT + 60)).expect("finishing the import");
    let new = ViewIn {
        cells: CellsIn::View(View {
            lat_step: STEP,
            lng_step: STEP,
            runs: vec![Run { lat: STEP, lng: LNG0 + STEP, cells: 1, color: gang(2).color }],
        }),
        tiles: vec![Tile { lat: 0, lng: -30, fetched_at: FETCHED_AT + 60, cells: 1 }],
    };
    assert_eq!(reader.view_in(ocean(), NO_CAP, false).expect("reading"), new);
}

/// A held cell at `lat`, `lng` in micro-degrees, one [`STEP`] each way.
fn held_at(lat: i32, lng: i32) -> Held {
    Held {
        lat,
        lng,
        lat_step: STEP,
        lng_step: STEP,
        gang: 1,
        name: gang(1).name,
        color: gang(1).color,
        count: 3,
        users: 2,
        user_id: 7,
        relay: 1,
        towers: 0,
    }
}

#[test]
fn held_contains_point_on_south_and_west_edges_and_not_on_north_and_east() {
    let held = held_at(0, LNG0);
    let (mid, half) = (STEP / 2, LNG0 + STEP / 2);
    let cases = [
        ("inside", (mid, half), true),
        ("south edge", (0, half), true),
        ("west edge", (mid, LNG0), true),
        ("south-west corner", (0, LNG0), true),
        ("north edge", (STEP, half), false),
        ("east edge", (mid, LNG0 + STEP), false),
        ("just south", (-1, half), false),
        ("just west", (mid, LNG0 - 1), false),
    ];
    for (name, (lat, lng), expected) in cases {
        assert_eq!(held.contains(deg(lat), deg(lng)), expected, "{name}");
    }
    for (lat, lon) in [(f64::NAN, deg(half)), (deg(mid), f64::INFINITY), (90.5, 0.0)] {
        assert!(!held.contains(lat, lon), "{lat}, {lon}");
    }
}

#[test]
fn held_contains_point_at_180_in_cell_at_minus_180() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("territories.db");
    let _writer = filled_in(&path, region(0, -180, 1, -179), &[gang(1)], &[cell(0, -DEG_180, 1)]);
    let reader = Reader::open(&path).expect("opening the reader");
    let held = reader.cell_at(deg(STEP / 2), 180.0).expect("reading").expect("a cell");
    assert_eq!((held.lat, held.lng), (0, -DEG_180));
    assert!(held.contains(deg(STEP / 2), 180.0));
    assert!(held.contains(deg(STEP / 2), -180.0));
    assert!(!held.contains(deg(STEP / 2), deg(DEG_180 - 1)));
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
    fill(&mut writer, old_region(), &[gang(1)], &[cell(0, LNG0, 1)]);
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
    fill(&mut writer, old_region(), &[gang(1)], &[cell(0, LNG0, 1)]);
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
    // 12° by 10°: one import of 120 tiles.
    let mut import = writer.import(region(0, -30, 12, -20)).expect("beginning the import");
    for id in 1..=GANGS {
        import.gang(&gang(u32::try_from(id).expect("an id"))).expect("adding a gang");
    }
    for row in 0..ROWS {
        for col in 0..COLS {
            let held = cell(row * STEP, LNG0 + col * STEP, large_gang(row, col));
            assert!(import.cell(&held).expect("adding a cell"), "{held:?}");
        }
    }
    import.finish(&grid()).expect("finishing the import");
    let imported = started.elapsed();
    assert!(imported < IMPORT_BOUND, "the import took {imported:?}");

    let reader = Reader::open(&path).expect("opening the reader");
    let started = Instant::now();
    let status = reader.status().expect("status").expect("a set");
    assert_eq!(status.cells, u32::try_from(ROWS * COLS).expect("a count"));
    assert_eq!(status.tiles, 120);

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
