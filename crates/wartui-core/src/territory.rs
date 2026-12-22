//! The territory cache: which WDGWars gang holds which grid cell, in its own SQLite file
//! (`territories.db`), for a map view to read.
//!
//! The file is a cache of the site's answer, not a capture. Nothing in it is the operator's, so a
//! fetch replaces what it covers and nothing in it is ever brought forward. It shares nothing with
//! the capture store. Its shape has its own marker, [`SCHEMA_VERSION`], and a file with another
//! marker is deleted and filled again by the next fetch. [`APPLICATION_ID`] names the file as a
//! territory cache. [`Territories::open`] reads both before it writes anything, so a capture or
//! any other database passed by mistake is refused, and never written to or deleted. Reading a WAL
//! database's markers can leave an empty `-wal` and a `-shm` beside it, as any SQLite reader does.
//!
//! Coordinates are integer micro-degrees inside the module, so every edge rule is exact integer
//! arithmetic. Degrees are converted once, at the door ([`micro_degrees`]). A cell's `lat` and
//! `lng` name its south-west corner, and the cell runs one step north and one step east. A line
//! belongs to the cell north and east of it.
//!
//! The site is asked for the territories near the map, not the world, so the file holds what was
//! fetched in 1° tiles on whole degrees. A tile owns the cells whose corner lies in it. A fetch asks
//! for a [`Region`], a rectangle of whole tiles, and [`Territories::import`] replaces that region
//! alone: its cells and its `tile` rows, and nothing outside it. Each tile keeps when it was fetched
//! and how many cells it holds, so a caller tells a fetched tile with no held cell from one never
//! fetched ([`Reader::tiles_in`]), plans which are due, and keeps the file under a cap by dropping
//! the oldest whole tiles ([`Territories::trim`]). A tile and a band are the same 1°, so a region's
//! cells are one contiguous key range per band, and a replace or a trim deletes by range.
//!
//! The trim leaves alone the regions its caller keeps, so a map view that holds more than the cap
//! is never evicted by its own next fetch and asked for again without end. The file then exceeds
//! the cap by what the kept regions hold. A tile with no cell stays too: removing it frees nothing
//! and makes it look never fetched. A tile stamped later than the trim's `now` goes first, since a
//! clock that moved back would make it look newest and the region just fetched oldest.
//!
//! The site's answer for a box also lists the cells that only touch its edges. [`Import::cell`]
//! skips a cell the region does not own, so each cell is stored by the one fetch that owns its
//! tile, and a neighbor's edge never overwrites a newer answer.
//!
//! A map view is a box, so the key is shaped for a box read. With `(lat, lng)` as the key, a box
//! read walks a whole latitude band around the globe, or touches one page per grid row. The key is
//! `(band, lng, lat)` instead, where `band` is the latitude in whole degrees (`BAND`): the cells
//! of a 1°-tall strip of the box are contiguous, so a view reads a few short ranges. The band is
//! independent of the grid step, because the site sends the cells before the step. SQLite's R*Tree
//! loses on this data: it caps a node at 51 entries, triples the file, and takes five to ten
//! times as long to import. `docs/territory-findings.md` has the numbers.
//!
//! An import is one transaction, so a reader on its own connection sees the old region or the new
//! one, never a mix. [`Reader::view_in`] reads a view's cells and its tiles in one read
//! transaction for the same reason: the tiles a front end draws as fetched are the ones the cells
//! came from. Cells may arrive before gangs, so `cell.gang` has no foreign key. Gangs are
//! shared across regions, so an import updates a gang it lists, and only a change of step or a
//! trim deletes one.
//! [`Import::finish`] checks what the reads rely on instead: a positive step, every corner of the
//! region on the grid, and every one of its cells' gangs listed. Tiles outside the region passed
//! the same checks at their own import. [`Reader::cell_at`] finds a cell by arithmetic on the
//! point, and merging joins neighbors by one step, and both are right only on cells that pass. A
//! region that fails is rolled back, and the old one stays.
//!
//! The file holds one grid: the `grid` row's, which is the newest fetch's. A fetch on another step
//! deletes every tile outside its region, with its cells and the gangs no cell names any more,
//! since those cells were cut on the other grid and the reads would misplace them.
//!
//! After a commit the writer truncates the WAL, which otherwise stays the size of the largest
//! import.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{
    Connection, ErrorCode, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};

/// The shape of a territory file this build writes and reads. Bump it for any change to a table,
/// column or index. `territory_keeps_schema_shape_when_schema_version_unchanged` fails on a change
/// without a bump.
pub const SCHEMA_VERSION: i32 = 2;

/// The `application_id` that names a file as a territory cache: `WTER` in ASCII.
pub const APPLICATION_ID: i32 = 0x5754_4552;

/// A band's height in micro-degrees: 1°. A cell's band is `lat.div_euclid(BAND)`.
const BAND: i32 = 1_000_000;

/// 90° in micro-degrees.
const MAX_LAT: i32 = 90_000_000;

/// 180° in micro-degrees.
const MAX_LNG: i32 = 180_000_000;

/// How long a connection waits for another's lock before giving up.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The schema, applied with both markers in one transaction.
const SCHEMA: &str = r"
-- The newest import's grid, which every stored cell is on: `id` is always 1. No row before the
-- first import commits.
CREATE TABLE grid (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  -- The site's time, as the site wrote it.
  grid_through TEXT NOT NULL,
  -- Unix seconds.
  fetched_at INTEGER NOT NULL,
  -- Micro-degrees.
  lat_step INTEGER NOT NULL,
  lng_step INTEGER NOT NULL
);

-- One row per fetched tile, a tile with no held cell included. `lat` and `lng` are its south
-- and west edges in whole degrees.
CREATE TABLE tile (
  lat INTEGER NOT NULL,
  lng INTEGER NOT NULL,
  -- Unix seconds.
  fetched_at INTEGER NOT NULL,
  cells INTEGER NOT NULL,
  PRIMARY KEY (lat, lng)
) WITHOUT ROWID;

CREATE TABLE gang (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  -- 0xRRGGBB.
  color INTEGER NOT NULL,
  logo TEXT
);

-- One row per cell. `lat` and `lng` are the south-west corner in micro-degrees, and `band` is
-- `lat.div_euclid(1_000_000)`.
CREATE TABLE cell (
  band INTEGER NOT NULL,
  lng INTEGER NOT NULL,
  lat INTEGER NOT NULL,
  gang INTEGER NOT NULL,
  count INTEGER NOT NULL,
  users INTEGER NOT NULL,
  user_id INTEGER NOT NULL,
  relay INTEGER NOT NULL,
  towers INTEGER NOT NULL,
  PRIMARY KEY (band, lng, lat)
) WITHOUT ROWID;
";

/// `degrees` to the nearest micro-degree. `None` when it is not finite or lies beyond ±180°.
#[must_use]
pub fn micro_degrees(degrees: f64) -> Option<i32> {
    if !degrees.is_finite() || degrees.abs() > 180.0 {
        return None;
    }
    // At most 180,000,000 in magnitude, well inside `i32`.
    Some((degrees * 1_000_000.0).round() as i32)
}

/// The point at `lat`, `lon` in degrees, in micro-degrees, with longitude 180° as −180°. `None`
/// when either is not finite or the point is off the globe.
fn micro_point(lat: f64, lon: f64) -> Option<(i32, i32)> {
    let (lat, lng) = (micro_degrees(lat)?, micro_degrees(lon)?);
    if lat.abs() > MAX_LAT {
        return None;
    }
    Some((lat, if lng == MAX_LNG { -MAX_LNG } else { lng }))
}

/// A gang's color, `0xRRGGBB`. [`Display`](fmt::Display) writes `#rrggbb`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color(u32);

impl Color {
    /// The color `#rrggbb` names: exactly `#` and six hex digits, either case.
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok().map(Self)
    }

    /// The color as `0xRRGGBB`.
    #[must_use]
    pub const fn rgb(self) -> u32 {
        self.0
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:06x}", self.0)
    }
}

/// A gang, as an import lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gang {
    /// The site's id for it.
    pub id: u32,
    /// Its name.
    pub name: String,
    /// The color its cells are drawn in.
    pub color: Color,
    /// Its logo, as the site gives it.
    pub logo: Option<String>,
}

/// A held cell, as an import lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// The south-west corner's latitude, in micro-degrees.
    pub lat: i32,
    /// The south-west corner's longitude, in micro-degrees.
    pub lng: i32,
    /// The gang that holds it.
    pub gang: u32,
    /// The site's `count`: the access points it credits there.
    pub count: u32,
    /// The site's `users`.
    pub users: u32,
    /// The site's `user_id`.
    pub user_id: u32,
    /// The site's `relay`.
    pub relay: u32,
    /// The site's `towers`.
    pub towers: u32,
}

/// What an import says about its grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    /// The site's time the answer runs through, as the site wrote it.
    pub through: String,
    /// When it was fetched, in Unix seconds.
    pub fetched_at: i64,
    /// A cell's height, in micro-degrees.
    pub lat_step: i32,
    /// A cell's width, in micro-degrees.
    pub lng_step: i32,
}

/// What a file holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The newest import's grid.
    pub grid: Grid,
    /// How many cells its tiles hold.
    pub cells: u32,
    /// How many tiles it holds.
    pub tiles: u32,
    /// When the oldest tile was fetched, in Unix seconds: `None` with no tile.
    pub oldest: Option<i64>,
}

/// A rectangle of whole 1° tiles, half-open, in whole degrees: from `south` up to `north` and from
/// `west` up to `east`. It never crosses the antimeridian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    south: i16,
    west: i16,
    north: i16,
    east: i16,
}

impl Region {
    /// The region between the four edges, in whole degrees. `None` when it is empty (`south` not
    /// below `north`, or `west` not below `east`) or an edge lies off the globe.
    #[must_use]
    pub const fn new(south: i16, west: i16, north: i16, east: i16) -> Option<Self> {
        if south >= north || west >= east || south < -90 || north > 90 || west < -180 || east > 180
        {
            return None;
        }
        Some(Self { south, west, north, east })
    }

    /// The regions holding every tile whose area meets `bounds`: one, or two for a box across the
    /// antimeridian, the one holding its west edge first. A box edge on a whole degree meets the
    /// tile north or east of it.
    #[must_use]
    pub fn covering(bounds: Bounds) -> Vec<Self> {
        let south = tile_of(bounds.south).clamp(-90, 89);
        let north = tile_of(bounds.north).clamp(-90, 89) + 1;
        let lngs = match bounds.lngs {
            Lngs::World => vec![(-180, 180)],
            Lngs::Span { west, east } if west <= east => vec![(tile_of(west), tile_of(east) + 1)],
            Lngs::Span { west, east } => {
                let (eastward, westward) = ((tile_of(west), 180), (-180, tile_of(east) + 1));
                // Two spans that overlap or meet cover every tile.
                if westward.1 >= eastward.0 { vec![(-180, 180)] } else { vec![eastward, westward] }
            }
        };
        lngs.into_iter().map(|(west, east)| Self { south, west, north, east }).collect()
    }

    /// The south edge, in whole degrees.
    #[must_use]
    pub const fn south(self) -> i16 {
        self.south
    }

    /// The west edge, in whole degrees.
    #[must_use]
    pub const fn west(self) -> i16 {
        self.west
    }

    /// The north edge, in whole degrees: the region stops short of it.
    #[must_use]
    pub const fn north(self) -> i16 {
        self.north
    }

    /// The east edge, in whole degrees: the region stops short of it.
    #[must_use]
    pub const fn east(self) -> i16 {
        self.east
    }

    /// How many tiles it holds.
    #[must_use]
    pub const fn tiles(self) -> u32 {
        // Both factors are positive and at most 360.
        (self.north - self.south) as u32 * (self.east - self.west) as u32
    }

    /// Whether the region owns the cell whose corner is at `lat`, `lng` in micro-degrees.
    fn owns(self, lat: i32, lng: i32) -> bool {
        let (lat, lng) = (lat.div_euclid(BAND), lng.div_euclid(BAND));
        (i32::from(self.south)..i32::from(self.north)).contains(&lat)
            && (i32::from(self.west)..i32::from(self.east)).contains(&lng)
    }

    /// Whether the region holds the tile whose south and west edges are `lat` and `lng`, in whole
    /// degrees.
    fn holds_tile(self, lat: i16, lng: i16) -> bool {
        (self.south..self.north).contains(&lat) && (self.west..self.east).contains(&lng)
    }

    /// The region's longitudes in micro-degrees, half-open.
    fn lng_micro(self) -> (i32, i32) {
        (i32::from(self.west) * BAND, i32::from(self.east) * BAND)
    }
}

/// A fetched tile: 1° on whole degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    /// Its south edge, in whole degrees.
    pub lat: i16,
    /// Its west edge, in whole degrees.
    pub lng: i16,
    /// When it was fetched, in Unix seconds.
    pub fetched_at: i64,
    /// How many held cells it holds.
    pub cells: u32,
}

/// Why the territory database could not be opened, filled or read.
#[derive(Debug, thiserror::Error)]
pub enum TerritoryError {
    /// SQLite said no.
    #[error("territory database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// The file could not be checked for or removed.
    #[error("could not replace the territory database: {0}")]
    Io(#[from] std::io::Error),
    /// The file is not a territory database. It is never written to or deleted.
    #[error("{} is not a territory database, so it was left alone", .0.display())]
    NotTerritories(PathBuf),
    /// The file is a territory database of another shape. The writer rebuilds it.
    #[error(
        "the territory database is v{found}, and this build reads only v{ours}: the next fetch \
         rebuilds it"
    )]
    OtherVersion {
        /// What the file says.
        found: i32,
        /// What this build writes.
        ours: i32,
    },
    /// The grid's step is not positive.
    #[error("the territory grid's step is not positive")]
    BadStep,
    /// A cell's corner is not on the grid: not a multiple of the step, or off the globe.
    #[error("a territory cell lies off the grid or off the globe")]
    OffGrid,
    /// A cell names a gang the import did not list.
    #[error("a territory cell names a gang the import did not list")]
    UnknownGang,
    /// Two cells share a corner.
    #[error("two territory cells share a corner")]
    DuplicateCell,
}

/// The writer: the one connection that replaces regions and trims tiles.
pub struct Territories {
    conn: Connection,
}

impl Territories {
    /// Open the territory database at `path` for writing, creating it if needed.
    ///
    /// A missing file, an empty one, or an empty database is created with the schema. A file of
    /// another [`SCHEMA_VERSION`] is deleted with its `-wal` and `-shm` and created empty. Any
    /// other file is refused, and never written to or deleted. Reading a WAL database's markers can
    /// leave an empty `-wal` and a `-shm` beside it, as any SQLite reader does.
    ///
    /// # Errors
    /// [`TerritoryError::NotTerritories`] for a file that is not a territory database, including
    /// one SQLite cannot read; [`TerritoryError::Io`] when an old file cannot be removed; otherwise
    /// [`TerritoryError::Sqlite`].
    pub fn open(path: &Path) -> Result<Self, TerritoryError> {
        if path.try_exists()? {
            match probe(path)? {
                Found::Empty => {}
                Found::Ours => return Ok(Self { conn: writer(path)? }),
                Found::OtherVersion(_) => remove(path)?,
                Found::Foreign => return Err(TerritoryError::NotTerritories(path.to_owned())),
            }
        }
        let mut conn = writer(path)?;
        // All or nothing: the markers say the tables exist.
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
        Ok(Self { conn })
    }

    /// Begin replacing `region`. Its cells and tiles are cleared inside the import's transaction,
    /// so a reader sees them until [`Import::finish`] commits, and dropping the import keeps them.
    /// Everything outside the region stays as it is.
    ///
    /// # Errors
    /// [`TerritoryError::Sqlite`] if the transaction cannot begin or the region cannot be cleared.
    pub fn import(&mut self, region: Region) -> Result<Import<'_>, TerritoryError> {
        // Unchecked so the import keeps the connection for the checkpoint after its commit. The
        // `&mut self` still rules out a second transaction.
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let (west, east) = region.lng_micro();
        {
            let mut cells =
                tx.prepare_cached("DELETE FROM cell WHERE band = ?1 AND lng >= ?2 AND lng < ?3")?;
            for band in region.south..region.north {
                cells.execute(params![band, west, east])?;
            }
        }
        tx.execute(
            "DELETE FROM tile WHERE lat >= ?1 AND lat < ?2 AND lng >= ?3 AND lng < ?4",
            params![region.south, region.north, region.west, region.east],
        )?;
        Ok(Import { conn: &self.conn, tx, region, counts: HashMap::new() })
    }

    /// Remove whole tiles until the tiles' cells add up to no more than `max_cells`, then the
    /// gangs no cell names. Writes nothing when they already fit, or when no tile can go.
    ///
    /// A tile inside a region of `keep` stays, and so does a tile with no cell: removing it frees
    /// nothing and forgets that it was fetched. The rest go in order: those stamped later than
    /// `now` (Unix seconds) first, since a clock that moved back would make them look newest, then
    /// the oldest fetched, ties south-west first.
    ///
    /// Afterwards the cells add up to no more than `max_cells`, or every tile that still holds a
    /// cell is inside `keep`: the file exceeds the cap by at most what the kept regions hold.
    ///
    /// Returns how many tiles it removed.
    ///
    /// # Errors
    /// [`TerritoryError::Sqlite`] if a read or a delete fails. Nothing is removed then.
    pub fn trim(
        &mut self,
        max_cells: u32,
        now: i64,
        keep: &[Region],
    ) -> Result<u32, TerritoryError> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let mut total: i64 =
            tx.query_row("SELECT COALESCE(SUM(cells), 0) FROM tile", [], |r| r.get(0))?;
        if total <= i64::from(max_cells) {
            // Dropped, so it rolls back having written nothing.
            return Ok(0);
        }
        let mut evicted: Vec<(i16, i16)> = Vec::new();
        {
            let mut tiles = tx.prepare_cached(
                "SELECT lat, lng, cells FROM tile WHERE cells > 0 \
                 ORDER BY fetched_at > ?1 DESC, fetched_at, lat, lng",
            )?;
            let mut rows = tiles.query(params![now])?;
            while total > i64::from(max_cells)
                && let Some(row) = rows.next()?
            {
                let (lat, lng, cells): (i16, i16, i64) = (row.get(0)?, row.get(1)?, row.get(2)?);
                if keep.iter().any(|region| region.holds_tile(lat, lng)) {
                    continue;
                }
                total -= cells;
                evicted.push((lat, lng));
            }
        }
        if evicted.is_empty() {
            // Only kept tiles hold cells. Dropped, so it rolls back having written nothing.
            return Ok(0);
        }
        {
            let mut cells =
                tx.prepare_cached("DELETE FROM cell WHERE band = ?1 AND lng >= ?2 AND lng < ?3")?;
            let mut tile = tx.prepare_cached("DELETE FROM tile WHERE lat = ?1 AND lng = ?2")?;
            for &(lat, lng) in &evicted {
                let west = i32::from(lng) * BAND;
                cells.execute(params![lat, west, west + BAND])?;
                tile.execute(params![lat, lng])?;
            }
        }
        tx.execute(PRUNE_GANGS, [])?;
        tx.commit()?;
        truncate_wal(&self.conn);
        Ok(u32::try_from(evicted.len()).unwrap_or(u32::MAX))
    }
}

/// Delete the gangs no cell names.
const PRUNE_GANGS: &str = "DELETE FROM gang WHERE id NOT IN (SELECT gang FROM cell)";

/// Truncate the WAL after a commit. Best effort: the pass waits up to the busy timeout for a
/// reader's short read, which is what lets it truncate; a reader that holds on past it leaves the
/// WAL for the next pass. SQLite reports that as a busy row, not an error.
fn truncate_wal(conn: &Connection) {
    match conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0)) {
        Ok(0) => {}
        Ok(_) => tracing::debug!("a reader held the territory WAL, so it was not truncated"),
        Err(e) => tracing::debug!("truncating the territory WAL failed: {e}"),
    }
}

/// A replacement of one region in progress. Dropping it rolls back, and the old region stays.
pub struct Import<'a> {
    conn: &'a Connection,
    tx: Transaction<'a>,
    region: Region,
    /// The cells stored so far, by tile.
    counts: HashMap<(i16, i16), u32>,
}

impl Import<'_> {
    /// Add a gang, or update the name, color and logo of one already held.
    ///
    /// # Errors
    /// [`TerritoryError::Sqlite`] if the write fails.
    pub fn gang(&mut self, gang: &Gang) -> Result<(), TerritoryError> {
        self.tx
            .prepare_cached(
                "INSERT INTO gang (id, name, color, logo) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT(id) DO UPDATE SET \
                 name = excluded.name, color = excluded.color, logo = excluded.logo",
            )?
            .execute(params![gang.id, gang.name, gang.color.rgb(), gang.logo])?;
        Ok(())
    }

    /// Add a cell and return `true`, or return `false` and store nothing when the region does not
    /// own its corner. The site's answer for a box lists the cells that only touch its edges, so a
    /// skip is expected. Its gang may come later.
    ///
    /// # Errors
    /// [`TerritoryError::DuplicateCell`] for a second cell at one corner, otherwise
    /// [`TerritoryError::Sqlite`] if the insert fails.
    pub fn cell(&mut self, cell: &Cell) -> Result<bool, TerritoryError> {
        if !self.region.owns(cell.lat, cell.lng) {
            return Ok(false);
        }
        self.tx
            .prepare_cached(
                "INSERT INTO cell (band, lng, lat, gang, count, users, user_id, relay, towers) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?
            .execute(params![
                cell.lat.div_euclid(BAND),
                cell.lng,
                cell.lat,
                cell.gang,
                cell.count,
                cell.users,
                cell.user_id,
                cell.relay,
                cell.towers
            ])
            .map_err(|e| match e.sqlite_error() {
                Some(f) if f.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY => {
                    TerritoryError::DuplicateCell
                }
                _ => TerritoryError::Sqlite(e),
            })?;
        let tile = (tile_of(cell.lat), tile_of(cell.lng));
        let count = self.counts.entry(tile).or_insert(0);
        *count = count.saturating_add(1);
        Ok(true)
    }

    /// Check the region's cells against `grid`, write its tiles and the grid row, and commit. On a
    /// refusal nothing is committed, and the old region stays.
    ///
    /// A `grid` on another step than the stored one deletes every tile outside the region, with
    /// its cells and the gangs no cell names any more: the file holds one grid.
    ///
    /// # Errors
    /// [`TerritoryError::BadStep`] for a step that is not positive, [`TerritoryError::OffGrid`]
    /// for a cell of the region whose corner is not a multiple of the step,
    /// [`TerritoryError::UnknownGang`] for a cell of the region whose gang is not held, otherwise
    /// [`TerritoryError::Sqlite`].
    pub fn finish(self, grid: &Grid) -> Result<(), TerritoryError> {
        if grid.lat_step <= 0 || grid.lng_step <= 0 {
            return Err(TerritoryError::BadStep);
        }
        let Region { south, west, north, east } = self.region;
        let (west_micro, east_micro) = self.region.lng_micro();

        if let Some(steps) = grid_step_unchecked(&self.tx)?
            && steps != (grid.lat_step, grid.lng_step)
        {
            // The region's own tiles were cleared when the import began.
            self.tx.execute(
                "DELETE FROM cell WHERE NOT (band >= ?1 AND band < ?2 AND lng >= ?3 AND lng < ?4)",
                params![south, north, west_micro, east_micro],
            )?;
            self.tx.execute("DELETE FROM tile", [])?;
            self.tx.execute(PRUNE_GANGS, [])?;
        }

        // The region lies on the globe, and `cell` stored only what it owns, so every corner
        // checked here is on the globe too.
        let region_cells = "FROM cell WHERE band >= ?1 AND band < ?2 AND lng >= ?3 AND lng < ?4";
        let off_grid: bool = self.tx.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 {region_cells} AND (lat % ?5 != 0 OR lng % ?6 != 0))"
            ),
            params![south, north, west_micro, east_micro, grid.lat_step, grid.lng_step],
            |row| row.get(0),
        )?;
        if off_grid {
            return Err(TerritoryError::OffGrid);
        }
        let unknown_gang: bool = self.tx.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 {region_cells} AND gang NOT IN (SELECT id FROM gang))"
            ),
            params![south, north, west_micro, east_micro],
            |row| row.get(0),
        )?;
        if unknown_gang {
            return Err(TerritoryError::UnknownGang);
        }

        {
            let mut tile = self.tx.prepare_cached(
                "INSERT INTO tile (lat, lng, fetched_at, cells) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for lat in south..north {
                for lng in west..east {
                    let cells = self.counts.get(&(lat, lng)).copied().unwrap_or(0);
                    tile.execute(params![lat, lng, grid.fetched_at, cells])?;
                }
            }
        }
        self.tx.execute(
            "INSERT OR REPLACE INTO grid (id, grid_through, fetched_at, lat_step, lng_step) \
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![grid.through, grid.fetched_at, grid.lat_step, grid.lng_step],
        )?;
        self.tx.commit()?;
        truncate_wal(self.conn);
        Ok(())
    }
}

/// The tile edge, in whole degrees, at or south or west of `micro` micro-degrees.
fn tile_of(micro: i32) -> i16 {
    // Within ±180 for any corner a region owns and any edge a `Bounds` holds.
    micro.div_euclid(BAND) as i16
}

/// A view's box, in micro-degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    south: i32,
    north: i32,
    lngs: Lngs,
}

/// A box's longitudes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lngs {
    /// All of them.
    World,
    /// From `west` east to `east`, across the antimeridian when `west > east`.
    Span { west: i32, east: i32 },
}

impl Bounds {
    /// The box between the four edges, in degrees. Latitudes clamp to ±90°. A span of 360° or
    /// more is the whole world. Otherwise each longitude is taken into `[−180°, 180°)`, and a
    /// `west` east of `east` crosses the antimeridian. `None` when an edge is not finite or
    /// `south` is north of `north`.
    #[must_use]
    pub fn from_degrees(south: f64, west: f64, north: f64, east: f64) -> Option<Self> {
        if ![south, west, north, east].iter().all(|v| v.is_finite()) || south > north {
            return None;
        }
        let south = micro_degrees(south.clamp(-90.0, 90.0))?;
        let north = micro_degrees(north.clamp(-90.0, 90.0))?;
        // Rounded before the span is measured, so edges that round a full turn apart are the
        // world rather than a strip where `west == east`.
        let (west, east) = (unwrapped_micro(west), unwrapped_micro(east));
        let lngs = if east.saturating_sub(west) >= 2 * i64::from(MAX_LNG) {
            Lngs::World
        } else {
            Lngs::Span { west: wrapped_lng(west)?, east: wrapped_lng(east)? }
        };
        Some(Self { south, north, lngs })
    }

    /// The longitude ranges a read takes, each widened one step west, as inclusive bounds.
    fn lng_ranges(self, step: i64) -> Vec<(i64, i64)> {
        let world = vec![(-i64::from(MAX_LNG) - step + 1, i64::from(MAX_LNG))];
        match self.lngs {
            Lngs::World => world,
            Lngs::Span { west, east } if west <= east => {
                vec![(i64::from(west) - step + 1, i64::from(east))]
            }
            Lngs::Span { west, east } => {
                let eastward = (i64::from(west) - step + 1, i64::from(MAX_LNG));
                let westward = (-i64::from(MAX_LNG) - step + 1, i64::from(east));
                // Widened ranges that meet cover every longitude, and reading both would return
                // the cells between them twice.
                if westward.1 >= eastward.0 { world } else { vec![eastward, westward] }
            }
        }
    }
}

/// A finite longitude to the nearest micro-degree, not wrapped. The cast saturates on a huge one.
fn unwrapped_micro(degrees: f64) -> i64 {
    (degrees * 1_000_000.0).round() as i64
}

/// A longitude in micro-degrees, taken into `[−180°, 180°)`.
fn wrapped_lng(micro: i64) -> Option<i32> {
    let turn = 2 * i64::from(MAX_LNG);
    let east_of_meridian = micro.rem_euclid(turn);
    let wrapped = if east_of_meridian >= i64::from(MAX_LNG) {
        east_of_meridian - turn
    } else {
        east_of_meridian
    };
    i32::try_from(wrapped).ok()
}

/// Cells in one row, drawn as one: the south-west corner of the first, and how many run east.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    /// The first cell's south-west corner's latitude, in micro-degrees.
    pub lat: i32,
    /// The first cell's south-west corner's longitude, in micro-degrees.
    pub lng: i32,
    /// How many cells the run holds, east from the first.
    pub cells: u32,
    /// Its gang's color.
    pub color: Color,
}

/// The cells that meet a box, in row order: south to north, then west to east.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// A cell's height, in micro-degrees.
    pub lat_step: i32,
    /// A cell's width, in micro-degrees.
    pub lng_step: i32,
    /// The cells, as runs.
    pub runs: Vec<Run>,
}

/// What [`Reader::cells_in`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellsIn {
    /// No import has committed.
    NoData,
    /// The cells that meet the box.
    View(View),
    /// More cells meet the box than the cap allows.
    OverCap,
}

/// What [`Reader::view_in`] found: a view's cells and the stored tiles that meet it, from one
/// import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewIn {
    /// The cells, as [`Reader::cells_in`] reads them.
    pub cells: CellsIn,
    /// The stored tiles, as [`Reader::tiles_in`] reads them.
    pub tiles: Vec<Tile>,
}

/// The cell that holds a point, with its gang.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// The south-west corner's latitude, in micro-degrees.
    pub lat: i32,
    /// The south-west corner's longitude, in micro-degrees.
    pub lng: i32,
    /// The cell's height, in micro-degrees.
    pub lat_step: i32,
    /// The cell's width, in micro-degrees.
    pub lng_step: i32,
    /// The gang that holds it.
    pub gang: u32,
    /// The gang's name.
    pub name: String,
    /// The gang's color.
    pub color: Color,
    /// The site's `count`: the access points it credits there.
    pub count: u32,
    /// The site's `users`.
    pub users: u32,
    /// The site's `user_id`.
    pub user_id: u32,
    /// The site's `relay`.
    pub relay: u32,
    /// The site's `towers`.
    pub towers: u32,
}

impl Held {
    /// Whether the point at `lat`, `lon` in degrees falls in the cell, by [`Reader::cell_at`]'s
    /// rules: a point on the south or west edge is inside, one on the north or east edge is not,
    /// and longitude 180° is −180°. A point off the globe is in no cell.
    #[must_use]
    pub fn contains(&self, lat: f64, lon: f64) -> bool {
        let Some((lat, lng)) = micro_point(lat, lon) else {
            return false;
        };
        let within = |v: i32, start: i32, step: i32| {
            let (v, start) = (i64::from(v), i64::from(start));
            (start..start + i64::from(step)).contains(&v)
        };
        within(lat, self.lat, self.lat_step) && within(lng, self.lng, self.lng_step)
    }
}

/// A read-only connection. It never creates, changes or deletes the file, and an import in
/// progress on the writer never shows through it.
pub struct Reader {
    conn: Connection,
}

impl Reader {
    /// Open the territory database at `path` for reading.
    ///
    /// # Errors
    /// [`TerritoryError::OtherVersion`] for a territory database of another shape,
    /// [`TerritoryError::NotTerritories`] for any other file SQLite opens, otherwise
    /// [`TerritoryError::Sqlite`], a missing file included.
    pub fn open(path: &Path) -> Result<Self, TerritoryError> {
        let conn = open_readonly(path)?;
        match markers(&conn, path)? {
            Found::Ours => Ok(Self { conn }),
            Found::OtherVersion(found) => {
                Err(TerritoryError::OtherVersion { found, ours: SCHEMA_VERSION })
            }
            Found::Empty | Found::Foreign => Err(TerritoryError::NotTerritories(path.to_owned())),
        }
    }

    /// What the file holds, or `None` before the first import commits.
    ///
    /// # Errors
    /// [`TerritoryError::Sqlite`] if the read fails.
    pub fn status(&self) -> Result<Option<Status>, TerritoryError> {
        // One read transaction, so the grid and the totals belong to one import.
        let tx = self.conn.unchecked_transaction()?;
        let grid = tx
            .query_row(
                "SELECT grid_through, fetched_at, lat_step, lng_step FROM grid WHERE id = 1",
                [],
                |row| {
                    Ok(Grid {
                        through: row.get(0)?,
                        fetched_at: row.get(1)?,
                        lat_step: row.get(2)?,
                        lng_step: row.get(3)?,
                    })
                },
            )
            .optional()?;
        let Some(grid) = grid else {
            return Ok(None);
        };
        let (cells, tiles, oldest): (i64, i64, Option<i64>) = tx.query_row(
            "SELECT COALESCE(SUM(cells), 0), COUNT(*), MIN(fetched_at) FROM tile",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let count = |n: i64| u32::try_from(n).unwrap_or(u32::MAX);
        Ok(Some(Status { grid, cells: count(cells), tiles: count(tiles), oldest }))
    }

    /// The stored tiles whose area meets `bounds`, south to north, then west to east. A tile on
    /// the box's north or east edge meets it.
    ///
    /// # Errors
    /// [`TerritoryError::Sqlite`] if a read fails.
    pub fn tiles_in(&self, bounds: Bounds) -> Result<Vec<Tile>, TerritoryError> {
        let tx = self.conn.unchecked_transaction()?;
        tiles_in(&tx, bounds)
    }

    /// The held cells whose area meets `bounds`, in row order. A cell whose corner lies less than
    /// a step south or west of the box meets it, and so does one whose corner is on its north or
    /// east edge. With `merge`, adjacent cells of one gang in one row are one [`Run`]; without it
    /// every run is one cell.
    ///
    /// More than `cap` cells is [`CellsIn::OverCap`], never a part of the answer.
    ///
    /// # Errors
    /// [`TerritoryError::Sqlite`] if a read fails, [`TerritoryError::BadStep`] if the stored step
    /// is not positive, and [`TerritoryError::UnknownGang`] if a cell names a gang the file does
    /// not hold.
    pub fn cells_in(
        &self,
        bounds: Bounds,
        cap: usize,
        merge: bool,
    ) -> Result<CellsIn, TerritoryError> {
        // One read transaction, so the step and the cells belong to one import.
        let tx = self.conn.unchecked_transaction()?;
        cells_in(&tx, bounds, cap, merge)
    }

    /// What [`cells_in`](Self::cells_in) and [`tiles_in`](Self::tiles_in) return for `bounds`,
    /// read in one transaction, so the cells and the tiles of a view belong to one import.
    ///
    /// # Errors
    /// As [`cells_in`](Self::cells_in).
    pub fn view_in(
        &self,
        bounds: Bounds,
        cap: usize,
        merge: bool,
    ) -> Result<ViewIn, TerritoryError> {
        let tx = self.conn.unchecked_transaction()?;
        let cells = cells_in(&tx, bounds, cap, merge)?;
        let tiles = tiles_in(&tx, bounds)?;
        Ok(ViewIn { cells, tiles })
    }

    /// The held cell that holds the point, or `None` for an unheld one, a point off the globe, or
    /// a file no import has filled. A point on a cell's south or west edge is in that cell, and
    /// one on its north or east edge is in the neighbor. Longitude 180° is −180°.
    ///
    /// # Errors
    /// [`TerritoryError::Sqlite`] if a read fails, and [`TerritoryError::BadStep`] if the stored
    /// step is not positive.
    pub fn cell_at(&self, lat: f64, lon: f64) -> Result<Option<Held>, TerritoryError> {
        let Some((lat, lng)) = micro_point(lat, lon) else {
            return Ok(None);
        };

        // One read transaction, so the step and the cell belong to one import.
        let tx = self.conn.unchecked_transaction()?;
        let Some((lat_step, lng_step)) = grid_step(&tx)? else {
            return Ok(None);
        };
        let corner = |v: i32, step: i32| {
            let (v, step) = (i64::from(v), i64::from(step));
            i32::try_from(v.div_euclid(step) * step).ok()
        };
        let (Some(lat0), Some(lng0)) = (corner(lat, lat_step), corner(lng, lng_step)) else {
            return Ok(None);
        };
        let held = tx
            .prepare_cached(
                "SELECT c.gang, c.count, c.users, c.user_id, c.relay, c.towers, g.name, g.color \
                 FROM cell c JOIN gang g ON g.id = c.gang \
                 WHERE c.band = ?1 AND c.lng = ?2 AND c.lat = ?3",
            )?
            .query_row(params![lat0.div_euclid(BAND), lng0, lat0], |r| {
                Ok(Held {
                    lat: lat0,
                    lng: lng0,
                    lat_step,
                    lng_step,
                    gang: r.get(0)?,
                    count: r.get(1)?,
                    users: r.get(2)?,
                    user_id: r.get(3)?,
                    relay: r.get(4)?,
                    towers: r.get(5)?,
                    name: r.get(6)?,
                    color: Color(r.get(7)?),
                })
            })
            .optional()?;
        Ok(held)
    }
}

/// What a file's markers say it is.
enum Found {
    /// A database with neither marker and nothing in it.
    Empty,
    /// A territory database of this build's shape.
    Ours,
    /// A territory database of another shape, with its marker.
    OtherVersion(i32),
    /// Anything else.
    Foreign,
}

/// Read a file's markers through a read-only connection, so a file that is not ours is never
/// written to. A read-write connection to a file SQLite cannot read as a database deletes the
/// `-wal` beside it as it closes.
fn probe(path: &Path) -> Result<Found, TerritoryError> {
    markers(&open_readonly(path)?, path)
}

/// A read-only connection to the file at `path`, which must exist.
fn open_readonly(path: &Path) -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// What `conn`'s markers say the file at `path` is.
fn markers(conn: &Connection, path: &Path) -> Result<Found, TerritoryError> {
    let read = || -> Result<(i32, i32, bool), rusqlite::Error> {
        let application: i32 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let objects: bool =
            conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master)", [], |r| r.get(0))?;
        Ok((application, version, objects))
    };
    match read() {
        Ok((APPLICATION_ID, SCHEMA_VERSION, _)) => Ok(Found::Ours),
        Ok((APPLICATION_ID, version, _)) => Ok(Found::OtherVersion(version)),
        Ok((0, 0, false)) => Ok(Found::Empty),
        Ok(_) => Ok(Found::Foreign),
        Err(e) if e.sqlite_error_code() == Some(ErrorCode::NotADatabase) => {
            Err(TerritoryError::NotTerritories(path.to_owned()))
        }
        Err(e) => Err(e.into()),
    }
}

/// The writer's connection, with the capture store's pragmas: WAL so a reader and the writer never
/// wait on each other, and NORMAL since a cache that loses its last import to a power cut is
/// filled again by the next fetch.
fn writer(path: &Path) -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// Delete the file at `path` with its `-wal` and `-shm`.
fn remove(path: &Path) -> Result<(), std::io::Error> {
    std::fs::remove_file(path)?;
    for suffix in ["-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match std::fs::remove_file(PathBuf::from(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// The committed grid's steps, or `None` before the first import commits. A step that is not
/// positive is refused: the reads divide by it, and only [`Import::finish`] checks it.
fn grid_step(conn: &Connection) -> Result<Option<(i32, i32)>, TerritoryError> {
    match grid_step_unchecked(conn)? {
        Some((lat_step, lng_step)) if lat_step <= 0 || lng_step <= 0 => {
            Err(TerritoryError::BadStep)
        }
        steps => Ok(steps),
    }
}

/// The committed grid's steps as stored, or `None` before the first import commits.
fn grid_step_unchecked(conn: &Connection) -> Result<Option<(i32, i32)>, rusqlite::Error> {
    conn.query_row("SELECT lat_step, lng_step FROM grid WHERE id = 1", [], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .optional()
}

/// [`Reader::tiles_in`] inside a read transaction.
fn tiles_in(conn: &Connection, bounds: Bounds) -> Result<Vec<Tile>, TerritoryError> {
    let mut read = conn.prepare_cached(
        "SELECT lat, lng, fetched_at, cells FROM tile \
         WHERE lat >= ?1 AND lat < ?2 AND lng >= ?3 AND lng < ?4",
    )?;
    let mut tiles = Vec::new();
    for region in Region::covering(bounds) {
        let rows =
            read.query_map(params![region.south, region.north, region.west, region.east], |r| {
                Ok(Tile { lat: r.get(0)?, lng: r.get(1)?, fetched_at: r.get(2)?, cells: r.get(3)? })
            })?;
        for row in rows {
            tiles.push(row?);
        }
    }
    tiles.sort_unstable_by_key(|tile| (tile.lat, tile.lng));
    Ok(tiles)
}

/// [`Reader::cells_in`] inside a read transaction.
fn cells_in(
    conn: &Connection,
    bounds: Bounds,
    cap: usize,
    merge: bool,
) -> Result<CellsIn, TerritoryError> {
    let Some((lat_step, lng_step)) = grid_step(conn)? else {
        return Ok(CellsIn::NoData);
    };

    let lat_lo = i64::from(bounds.south) - i64::from(lat_step) + 1;
    let lat_hi = i64::from(bounds.north);
    let band_height = i64::from(BAND);
    // One past the cap, to tell a full answer from one over it.
    let limit = cap.saturating_add(1);
    let mut cells: Vec<(i32, i32, u32)> = Vec::new();
    let mut read = conn.prepare_cached(
        "SELECT lat, lng, gang FROM cell \
         WHERE band = ?1 AND lng BETWEEN ?2 AND ?3 AND lat BETWEEN ?4 AND ?5 LIMIT ?6",
    )?;
    for band in lat_lo.div_euclid(band_height)..=lat_hi.div_euclid(band_height) {
        for (west, east) in bounds.lng_ranges(i64::from(lng_step)) {
            let left = i64::try_from(limit - cells.len()).unwrap_or(i64::MAX);
            let rows = read.query_map(params![band, west, east, lat_lo, lat_hi, left], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
            for row in rows {
                cells.push(row?);
            }
            if cells.len() > cap {
                return Ok(CellsIn::OverCap);
            }
        }
    }
    drop(read);
    cells.sort_unstable_by_key(|&(lat, lng, _)| (lat, lng));

    let colors: HashMap<u32, Color> = conn
        .prepare_cached("SELECT id, color FROM gang")?
        .query_map([], |r| Ok((r.get(0)?, Color(r.get(1)?))))?
        .collect::<Result<_, _>>()?;

    let mut runs: Vec<Run> = Vec::new();
    // The gang and the last cell's longitude of the run being built.
    let mut tail: Option<(u32, i32)> = None;
    for (lat, lng, gang) in cells {
        let color = *colors.get(&gang).ok_or(TerritoryError::UnknownGang)?;
        if merge
            && let (Some(run), Some((run_gang, end))) = (runs.last_mut(), tail)
            && run.lat == lat
            && run_gang == gang
            && i64::from(end) + i64::from(lng_step) == i64::from(lng)
        {
            run.cells += 1;
        } else {
            runs.push(Run { lat, lng, cells: 1, color });
        }
        tail = Some((gang, lng));
    }
    Ok(CellsIn::View(View { lat_step, lng_step, runs }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn micro_degrees_rounds_to_nearest_when_degrees_finite() {
        assert_eq!(micro_degrees(45.02), Some(45_020_000));
        assert_eq!(micro_degrees(-45.02), Some(-45_020_000));
        assert_eq!(micro_degrees(180.0), Some(180_000_000));
        assert_eq!(micro_degrees(-180.0), Some(-180_000_000));
        assert_eq!(micro_degrees(0.000_000_4), Some(0));
        assert_eq!(micro_degrees(0.000_000_6), Some(1));
    }

    #[test]
    fn micro_degrees_refuses_when_not_finite_or_off_globe() {
        for degrees in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 181.0, -180.5] {
            assert_eq!(micro_degrees(degrees), None, "{degrees}");
        }
    }

    #[test]
    fn color_reads_and_writes_when_hex() {
        let color = Color::from_hex("#1A2b3C").expect("a color");
        assert_eq!(color.rgb(), 0x1A_2B3C);
        assert_eq!(color.to_string(), "#1a2b3c");
        assert_eq!(Color::from_hex("#000000").expect("black").to_string(), "#000000");
    }

    #[test]
    fn color_refuses_when_not_hash_and_six_hex_digits() {
        for text in ["", "#", "1a2b3c", "#1a2b3", "#1a2b3c4", "#1a2b3g", "#+1a2b3", " #1a2b3c"] {
            assert_eq!(Color::from_hex(text), None, "{text:?}");
        }
    }

    #[test]
    fn bounds_refuses_when_edge_not_finite_or_south_above_north() {
        assert_eq!(Bounds::from_degrees(f64::NAN, 0.0, 1.0, 1.0), None);
        assert_eq!(Bounds::from_degrees(0.0, f64::INFINITY, 1.0, 1.0), None);
        assert_eq!(Bounds::from_degrees(2.0, 0.0, 1.0, 1.0), None);
    }

    #[test]
    fn bounds_clamps_latitude_and_wraps_longitude_when_off_globe() {
        let bounds = Bounds::from_degrees(-95.0, 190.0, 95.0, 200.0).expect("bounds");
        assert_eq!(bounds.south, -MAX_LAT);
        assert_eq!(bounds.north, MAX_LAT);
        assert_eq!(bounds.lngs, Lngs::Span { west: -170_000_000, east: -160_000_000 });
        let edge = Bounds::from_degrees(0.0, 180.0, 1.0, 180.0).expect("bounds");
        assert_eq!(edge.lngs, Lngs::Span { west: -MAX_LNG, east: -MAX_LNG });
    }

    #[test]
    fn bounds_reads_two_ranges_when_crossing_antimeridian() {
        let bounds = Bounds::from_degrees(0.0, 179.0, 1.0, -179.0).expect("bounds");
        assert_eq!(
            bounds.lng_ranges(20_000),
            vec![(178_980_001, 180_000_000), (-180_019_999, -179_000_000)]
        );
    }

    #[test]
    fn bounds_reads_world_when_widened_ranges_meet() {
        // 359.99° wide: the gap between the two ranges is narrower than a step.
        let bounds = Bounds::from_degrees(0.0, 10.01, 1.0, 10.0).expect("bounds");
        let world = vec![(-180_019_999, 180_000_000)];
        assert_eq!(bounds.lng_ranges(20_000), world);
        // Edges that round a full turn apart are the world, never a strip where `west == east`.
        for (west, east) in
            [(0.0, 359.999_999_9), (-180.0, 179.999_999_7), (0.000_000_4, 359.999_999_6)]
        {
            let bounds = Bounds::from_degrees(-10.0, west, 10.0, east).expect("bounds");
            assert_eq!(bounds.lngs, Lngs::World, "{west}..{east}");
        }
        let huge = Bounds::from_degrees(0.0, -1e300, 1.0, 1e300).expect("bounds");
        assert_eq!(huge.lngs, Lngs::World);
        let wide = Bounds::from_degrees(0.0, -200.0, 1.0, 160.0).expect("bounds");
        assert_eq!(wide.lngs, Lngs::World);
        assert_eq!(wide.lng_ranges(20_000), world);
    }
}
