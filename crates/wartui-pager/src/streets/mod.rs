//! Streets on the Pager's map: OpenFreeMap's vector tiles, saved on the Pager, decoded on a blocking
//! thread and drawn under the trail.
//!
//! [`Streets`] is pure: it takes the clock as an argument, so a test decides it. The loop holds it,
//! runs the reads and fetches it returns on blocking threads ([`read`], [`fetch`]), and hands back
//! what they report. Decoding a view's tiles took 45 to 535 ms on the Pager, so it never runs on
//! the loop's thread.
//!
//! **It reads and asks only while a Map is up and `[pager] streets` is not `false`.** Turned off,
//! it drops what it holds, and the loop deletes the saved tiles ([`clear`]).
//!
//! **A read tries the saved tiles, then each area kept for offline use, newest first** ([`kept`]),
//! so a tile the map fetched since a keep draws first, a newer keep's copy before an older one's,
//! and a kept tile draws with no network. Finding the areas lists `kept/` and reads each record, at
//! most `wartui_app::openfreemap::KEPT_AREAS` small files. A copy that does not read or decode
//! passes to the next, so a broken file never hides a good one. A kept tile is no tile missing, so
//! the map asks for it only once it is past [`cache::REFRESH_AGE`], and then saves the answer in
//! the cache, leaving the kept areas as the keeps left them.
//!
//! **A save never outlives the clear that follows it.** A fetch runs on its own thread, and may be
//! past its cancel check as the streets turn off. So the saved tiles have a generation
//! ([`Writes`]), moved on the loop's thread as they turn off, and a save and a clear each take one
//! lock: a save from an earlier generation drops its tile, and the first save of a new generation
//! finishes a clear not yet run before it writes. So no tile from before the switch stays, and none
//! fetched after a quick off and on is lost to the clear. A keep for offline writes its tiles
//! through the same lock ([`Guard`]), so the clear takes the kept areas too, and a keep still
//! running leaves nothing behind it.
//!
//! **The saved tiles' cap, `[pager] saved-streets`, sits beside that lock** ([`Writes`]), so every
//! save trims to the size in force as it writes. A smaller size trims at once ([`Streets::size`],
//! [`trim`]), under the same lock on a blocking thread, and a larger one only raises the limit.
//! Neither touches the streets kept for offline use, which the trim never reads.
//!
//! **Only the screen's tiles, nearest its center first** ([`tile::cover`]). One read of the cache
//! runs at a time, and one fetch beside it: a tile the cache lacks, or one past
//! [`cache::REFRESH_AGE`], whose saved copy stays drawn until the fetch replaces it. A failure
//! that reached no host, or the TileJSON's, holds every fetch for `FAILED_HOLD`, the
//! territories' minute, so panning with no network asks nothing of anyone, and the saved tiles
//! stay drawn whatever their age. Any other failure, a status or a tile that does not decode,
//! holds that tile alone for as long, so the screen's other tiles still come; the last
//! [`FAILED_TILES`] such are remembered. A Map that waits for its first position looks at the
//! world's corner, and asks for nothing there.
//!
//! **The last [`MEMORY_TILES`] tiles stay decoded**, the least recently shown going first. A screen
//! meets at most four tiles, since they are 512 px at every zoom, so that holds one place's tiles
//! at every zoom, or several screens' pans at one, in a few MB: the Pager has memory to spare.
//!
//! **A failure is logged once** ([`Streets::fetched`]): one that repeats in the same terms is not
//! logged again until a fetch succeeds. Its line names the request's kind and host and why
//! ([`fetch::Failure`]), never the path.
//!
//! **No tile reaches a log.** A [`TileId`] has no `Debug`, nor does [`Streets`], [`FetchAsk`] or
//! anything else that holds one, and the jobs log counts, durations and an error's kind alone.

pub mod cache;
pub mod fetch;
pub mod kept;
pub mod mvt;
pub mod tile;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use wartui_app::settings::PagerSavedStreets;
use wartui_app::territory::FAILED_HOLD;

pub use fetch::{Client, Failure};
pub use tile::{Decoded, Kind, Placed, TileId, cover, decode};

use crate::map::{Camera, World};

/// The saved tiles' directory, in the state directory.
pub const DIR: &str = "streets";

/// How many decoded tiles stay in memory.
pub const MEMORY_TILES: usize = 32;

/// How many tiles' own failures are remembered, the oldest going first.
pub const FAILED_TILES: usize = 64;

/// The saved tiles' generation, which moves as the streets turn off, and the last one cleared
/// for, under the lock every save and clear takes, and the cap every save trims to (the module's
/// `//!`). The cap is held in megabytes: the Pager's MIPS32 has no 64-bit atomics.
pub struct Writes {
    held: Mutex<(u64, u64)>,
    cap_mb: AtomicU32,
}

impl Default for Writes {
    fn default() -> Self {
        Self {
            held: Mutex::default(),
            cap_mb: AtomicU32::new(PagerSavedStreets::default().megabytes()),
        }
    }
}

impl Writes {
    /// The generation a save asked for now belongs to.
    fn generation(&self) -> u64 {
        self.held.lock().map_or(0, |held| held.0)
    }

    /// The streets turned off: saves asked for before drop their tiles.
    fn forget(&self) {
        if let Ok(mut held) = self.held.lock() {
            held.0 += 1;
        }
    }

    /// Run `write` in `dir` for a save of `generation`, after any clear still owed. Returns whether
    /// it ran: not when the streets have turned off since.
    fn write(&self, dir: &Path, generation: u64, write: impl FnOnce()) -> bool {
        let Ok(mut held) = self.held.lock() else { return false };
        if held.0 != generation {
            return false;
        }
        Self::settle(&mut held, dir);
        write();
        true
    }

    /// Clear `dir` if this generation has not been yet.
    fn clear(&self, dir: &Path) {
        if let Ok(mut held) = self.held.lock() {
            Self::settle(&mut held, dir);
        }
    }

    /// The bytes the saved tiles may hold.
    fn cap(&self) -> u64 {
        u64::from(self.cap_mb.load(Ordering::Relaxed)) * 1_000_000
    }

    /// Run the clear `held` still owes, if any.
    fn settle(held: &mut (u64, u64), dir: &Path) {
        if held.1 != held.0 {
            clear_now(dir);
            held.1 = held.0;
        }
    }
}

/// A clear of the saved tiles, owed since the streets turned off. No `Debug`, as nothing here.
pub struct Clear(Arc<Writes>);

/// A trim of the saved tiles to a smaller cap, owed since `[pager] saved-streets` shrank, as of the
/// generation it was asked in. No `Debug`, as nothing here.
pub struct Trim {
    writes: Arc<Writes>,
    generation: u64,
}

/// The saved tiles' guard, as of the generation it was taken in: a keep for offline writes through
/// it, so the streets turned off since drop its writes (the module's `//!`).
pub struct Guard {
    writes: Arc<Writes>,
    generation: u64,
}

impl Guard {
    /// Run `write` in the streets' directory `root`, after any clear still owed. Returns whether it
    /// ran: not when the streets have turned off since the guard was taken.
    pub fn write(&self, root: &Path, write: impl FnOnce()) -> bool {
        self.writes.write(root, self.generation, write)
    }
}

/// A fetch to run for a tile. No `Debug`: it holds the tile.
pub struct FetchAsk {
    /// The tile.
    pub tile: TileId,
    cancel: Arc<AtomicBool>,
    /// The saved tiles' guard, and the generation the fetch was asked in.
    writes: Arc<Writes>,
    generation: u64,
}

impl FetchAsk {
    /// Whether the Map that asked for it has gone.
    #[must_use]
    pub fn canceled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// How a read of the cache ended.
pub enum Read {
    /// The tile was saved: decoded, and due again when `stale`.
    Loaded {
        /// The tile.
        tile: TileId,
        /// What it draws.
        decoded: Decoded,
        /// Older than [`cache::REFRESH_AGE`].
        stale: bool,
    },
    /// The cache does not hold it, or holds a copy that does not read.
    Missing(TileId),
}

/// How a fetch ended.
pub enum Fetch {
    /// The tile was fetched and saved, or fetched and not saved, and decoded.
    Fetched(TileId, Decoded),
    /// It drew nothing new.
    Failed(Failure),
    /// The Map went before it asked.
    Canceled,
    /// Its thread ended before it reported.
    Stopped,
}

/// What a job tells the loop.
pub enum News {
    /// A read ended.
    Read(Read),
    /// A read's thread ended before it reported.
    Unread,
    /// A fetch ended.
    Fetched(Fetch),
}

/// A tile in memory.
struct Held {
    tile: TileId,
    decoded: Decoded,
    stale: bool,
}

/// The streets' state on the map (the module's `//!`).
pub struct Streets {
    /// `[pager] streets` is not `false`.
    on: bool,
    /// A Map is up.
    up: bool,
    /// The decoded tiles, the least recently shown first.
    memory: Vec<Held>,
    /// The screen's tiles as of the last camera, nearest its center first.
    cover: Vec<Placed>,
    /// Tiles of the cover the cache lacks.
    missing: Vec<TileId>,
    /// The tile a read runs for.
    reading: Option<TileId>,
    /// The tile a fetch runs for, and its cancel.
    fetching: Option<(TileId, Arc<AtomicBool>)>,
    /// Fetches wait until then.
    held_until: Option<Instant>,
    /// Tiles whose own fetch failed, and when, the oldest first.
    failed: Vec<(TileId, Instant)>,
    /// The saved tiles' guard.
    writes: Arc<Writes>,
    /// The last failure logged, so one that repeats is logged once.
    logged: Option<Failure>,
}

impl Streets {
    /// No Map up; streets shown when `on`.
    #[must_use]
    pub fn new(on: bool) -> Self {
        Self {
            on,
            up: false,
            memory: Vec::new(),
            cover: Vec::new(),
            missing: Vec::new(),
            reading: None,
            fetching: None,
            held_until: None,
            failed: Vec::new(),
            writes: Arc::default(),
            logged: None,
        }
    }

    /// `[pager] streets` is `on` now. Returns the clear owed when it just turned off, to run with
    /// [`clear`]: what is in memory goes at once, a fetch running is canceled, and no save asked
    /// for before writes.
    pub fn turn(&mut self, on: bool) -> Option<Clear> {
        let off = self.on && !on;
        self.on = on;
        if !on {
            self.memory.clear();
            self.missing.clear();
            self.failed.clear();
            self.cancel();
        }
        off.then(|| {
            self.writes.forget();
            Clear(Arc::clone(&self.writes))
        })
    }

    /// Whether streets are shown.
    #[must_use]
    pub const fn is_on(&self) -> bool {
        self.on
    }

    /// The saved tiles' guard as of now, for a keep for offline to write through.
    #[must_use]
    pub fn guard(&self) -> Guard {
        Guard { writes: Arc::clone(&self.writes), generation: self.writes.generation() }
    }

    /// `[pager] saved-streets` is `size` now, which every later save trims to. Returns the trim
    /// owed when the cap just shrank, to run with [`trim`].
    pub fn size(&mut self, size: PagerSavedStreets) -> Option<Trim> {
        let cap_mb = size.megabytes();
        let was = self.writes.cap_mb.swap(cap_mb, Ordering::Relaxed);
        (cap_mb < was).then(|| Trim {
            writes: Arc::clone(&self.writes),
            generation: self.writes.generation(),
        })
    }

    /// A keep for offline ended with tiles kept, or an area was removed: the tiles known missing are
    /// read again, as the kept areas hold them now.
    pub fn forget_missing(&mut self) {
        self.missing.clear();
    }

    /// A Map came up.
    pub const fn open(&mut self) {
        self.up = true;
    }

    /// The Map went away: a running fetch is canceled. The decoded tiles stay for the next.
    pub fn close(&mut self) {
        self.up = false;
        self.cancel();
        self.cover.clear();
        self.missing.clear();
    }

    /// Whether a Map is up.
    #[must_use]
    pub const fn is_up(&self) -> bool {
        self.up
    }

    /// The camera is at `camera`. Returns the tile to read from the cache: the nearest of the
    /// screen's that is neither in memory nor known missing, while no read runs.
    pub fn camera(&mut self, camera: &Camera) -> Option<TileId> {
        if !self.on || !self.up || camera.center == World::default() {
            self.cover.clear();
            return None;
        }
        self.cover = cover(camera);
        let shown: Vec<TileId> = self.cover.iter().map(|placed| placed.tile).collect();
        self.missing.retain(|tile| shown.contains(tile));
        for tile in &shown {
            if let Some(at) = self.memory.iter().position(|held| held.tile == *tile) {
                let held = self.memory.remove(at);
                self.memory.push(held);
            }
        }
        if self.reading.is_some() {
            return None;
        }
        let next = shown.into_iter().find(|tile| {
            !self.missing.contains(tile)
                && !self.memory.iter().any(|held| held.tile == *tile)
                && self.fetching.as_ref().is_none_or(|(fetching, _)| fetching != tile)
        })?;
        self.reading = Some(next);
        Some(next)
    }

    /// A read came to `read`.
    pub fn read(&mut self, read: Read) {
        self.reading = None;
        if !self.on {
            return;
        }
        match read {
            Read::Loaded { tile, decoded, stale } => self.keep(tile, decoded, stale),
            Read::Missing(tile) => {
                if !self.missing.contains(&tile) {
                    self.missing.push(tile);
                }
            }
        }
    }

    /// A read's thread ended before it reported: the next camera reads again.
    pub const fn unread(&mut self) {
        self.reading = None;
    }

    /// The fetch to start as of `now`: the nearest of the screen's tiles the cache lacks or holds
    /// past its age, while no fetch runs and no failure holds them.
    pub fn due(&mut self, now: Instant) -> Option<FetchAsk> {
        if !self.on || !self.up || self.fetching.is_some() {
            return None;
        }
        if self.held_until.is_some_and(|end| end > now) {
            return None;
        }
        let tile =
            self.due_tiles().find(|&tile| self.tile_held(tile).is_none_or(|end| end <= now))?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.fetching = Some((tile, Arc::clone(&cancel)));
        let writes = Arc::clone(&self.writes);
        Some(FetchAsk { tile, cancel, generation: writes.generation(), writes })
    }

    /// The running fetch ended as `fetch`, as of `now`. Returns the failure to log: one not logged
    /// since the last success, in other terms than the last.
    pub fn fetched(&mut self, fetch: Fetch, now: Instant) -> Option<Failure> {
        let ran = self.fetching.take();
        let canceled = ran.as_ref().is_none_or(|(_, cancel)| cancel.load(Ordering::Relaxed));
        let tile_of = ran.map(|(tile, _)| tile);
        match fetch {
            Fetch::Fetched(tile, decoded) => {
                self.missing.retain(|missing| *missing != tile);
                self.failed.retain(|(failed, _)| *failed != tile);
                if self.on {
                    self.keep(tile, decoded, false);
                }
                self.held_until = None;
                self.logged = None;
                None
            }
            Fetch::Canceled => None,
            Fetch::Failed(failure) => {
                if canceled || !self.up {
                    return None;
                }
                let everywhere = failure.request == fetch::Request::Metadata
                    || matches!(failure.why, fetch::Why::Unreached | fetch::Why::TimedOut);
                match tile_of {
                    Some(tile) if !everywhere => self.hold_tile(tile, now),
                    _ => self.held_until = Some(now + FAILED_HOLD),
                }
                if self.logged.as_ref() == Some(&failure) {
                    return None;
                }
                self.logged = Some(failure.clone());
                Some(failure)
            }
            Fetch::Stopped => {
                if let Some(tile) = tile_of.filter(|_| !canceled) {
                    self.hold_tile(tile, now);
                }
                None
            }
        }
    }

    /// When [`Self::due`] next starts a fetch, held: `None` while one runs, none is due, or none
    /// is held.
    #[must_use]
    pub fn wake_at(&self) -> Option<Instant> {
        if !self.on || !self.up || self.fetching.is_some() {
            return None;
        }
        // Each due tile is free once both holds on it end; the first such, if all are held.
        let mut first: Option<Instant> = None;
        for tile in self.due_tiles() {
            let free = match (self.held_until, self.tile_held(tile)) {
                (None, None) => return None,
                (a, b) => a.max(b)?,
            };
            first = Some(first.map_or(free, |first| first.min(free)));
        }
        first
    }

    /// The decoded tiles `camera`'s screen meets, with where each lies for it.
    #[must_use]
    pub fn shown(&self, camera: &Camera) -> Vec<(World, &Decoded)> {
        if !self.on {
            return Vec::new();
        }
        cover(camera)
            .into_iter()
            .filter_map(|placed| {
                let held = self.memory.iter().find(|held| held.tile == placed.tile)?;
                Some((placed.origin, &held.decoded))
            })
            .collect()
    }

    /// The screen's tiles to fetch, the nearest first.
    fn due_tiles(&self) -> impl Iterator<Item = TileId> + '_ {
        self.cover.iter().map(|placed| placed.tile).filter(|tile| {
            self.missing.contains(tile)
                || self.memory.iter().any(|held| held.tile == *tile && held.stale)
        })
    }

    /// When `tile`'s own failure stops holding it, if one does.
    fn tile_held(&self, tile: TileId) -> Option<Instant> {
        self.failed.iter().find(|(failed, _)| *failed == tile).map(|&(_, at)| at + FAILED_HOLD)
    }

    /// `tile`'s own fetch failed `now`: it waits, and the others do not.
    fn hold_tile(&mut self, tile: TileId, now: Instant) {
        self.failed.retain(|(failed, at)| *failed != tile && *at + FAILED_HOLD > now);
        self.failed.push((tile, now));
        if self.failed.len() > FAILED_TILES {
            let over = self.failed.len() - FAILED_TILES;
            self.failed.drain(..over);
        }
    }

    /// Keep `decoded` as `tile`, the most recently shown, past any copy of it.
    fn keep(&mut self, tile: TileId, decoded: Decoded, stale: bool) {
        self.memory.retain(|held| held.tile != tile);
        self.memory.push(Held { tile, decoded, stale });
        if self.memory.len() > MEMORY_TILES {
            let over = self.memory.len() - MEMORY_TILES;
            self.memory.drain(..over);
        }
    }

    /// Cancel a running fetch: its ending is then ignored.
    fn cancel(&mut self) {
        if let Some((_, cancel)) = &self.fetching {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Read `tile` from the saved tiles in `dir` as of `now`, else from the areas kept for offline use
/// under it, newest first, and decode it. Blocking. A copy that cannot be read or decoded counts as
/// missing, so the next copy draws in its place, or with none a fetch replaces it; the failure is
/// logged by its kind, without the tile.
#[must_use]
pub fn read(dir: &Path, tile: TileId, now: SystemTime) -> Read {
    let began = Instant::now();
    let areas = kept::listed(dir).unwrap_or_else(|error| {
        tracing::warn!(kind = %error.kind(), "listing the streets kept for offline use");
        Vec::new()
    });
    let froms = areas.into_iter().map(|(id, _)| kept::area_dir(dir, id));
    for from in std::iter::once(dir.to_path_buf()).chain(froms) {
        let (bytes, stale) = match cache::load(&from, tile, now) {
            Ok(cache::Cached::Found { bytes, stale }) => (bytes, stale),
            Ok(cache::Cached::Missing) => continue,
            Err(error) => {
                tracing::warn!(kind = %error.kind(), "reading a saved street tile");
                continue;
            }
        };
        match decode(&bytes, tile) {
            Ok(decoded) => {
                tracing::debug!(
                    bytes = bytes.len(),
                    stale,
                    read_ms = began.elapsed().as_millis(),
                    "read a saved street tile"
                );
                return Read::Loaded { tile, decoded, stale };
            }
            Err(error) => {
                tracing::warn!(%error, "a saved street tile does not decode; fetching it again");
            }
        }
    }
    Read::Missing(tile)
}

/// Fetch `ask`'s tile through `client`, decode it, save it gzipped in `dir` as of `now`, and trim
/// the saved tiles to the cap in force. Blocking. A tile that does not decode is not saved;
/// one that decodes and cannot be saved is still drawn, and the failure logged by its kind.
#[must_use]
pub fn fetch(dir: &Path, client: &Client, ask: &FetchAsk, now: SystemTime) -> Fetch {
    if ask.canceled() {
        return Fetch::Canceled;
    }
    let began = Instant::now();
    let (bytes, host) = match client.tile(ask.tile) {
        Ok(answer) => answer,
        Err(failure) => return Fetch::Failed(failure),
    };
    let fetched_ms = began.elapsed().as_millis();
    let decoded = match decode(&bytes, ask.tile) {
        Ok(decoded) => decoded,
        Err(_) => {
            return Fetch::Failed(Failure {
                request: fetch::Request::Tile,
                host,
                why: fetch::Why::NotATile,
            });
        }
    };
    if !ask.canceled() {
        save(dir, ask, &bytes, now);
    }
    tracing::debug!(
        bytes = bytes.len(),
        fetched_ms,
        total_ms = began.elapsed().as_millis(),
        "fetched a street tile"
    );
    Fetch::Fetched(ask.tile, decoded)
}

/// Save `bytes`, `ask`'s tile as fetched, gzipped in `dir` as of `now`, and trim the saved tiles
/// to the cap in force, unless the streets have turned off since it was asked for: then it
/// drops the tile and returns `false`. Blocking. A failure is logged by its kind.
pub fn save(dir: &Path, ask: &FetchAsk, bytes: &[u8], now: SystemTime) -> bool {
    // An empty tile, a 204, is kept as a gzip stream of nothing, never as an empty file.
    let gzipped = if mvt::is_gzip(bytes) { Ok(bytes.to_vec()) } else { cache::gzip(bytes) };
    let gzipped = match gzipped {
        Ok(gzipped) => gzipped,
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "saving a street tile");
            return false;
        }
    };
    ask.writes.write(dir, ask.generation, || {
        if let Err(error) = cache::save(dir, ask.tile, &gzipped, now) {
            tracing::warn!(kind = %error.kind(), "saving a street tile");
        }
        trim_now(dir, ask.writes.cap());
    })
}

/// Run `trim`: trim the saved tiles in `dir` to the cap in force, unless the streets have turned
/// off since it was asked for. Blocking. A failure is logged by its kind.
pub fn trim(dir: &Path, trim: &Trim) {
    trim.writes.write(dir, trim.generation, || trim_now(dir, trim.writes.cap()));
}

/// Trim the saved tiles in `dir` to `cap` bytes now. A failure is logged by its kind.
fn trim_now(dir: &Path, cap: u64) {
    match cache::trim(dir, cap) {
        Ok(trimmed) if trimmed.removed > 0 => {
            tracing::debug!(
                removed = trimmed.removed,
                kept = trimmed.kept,
                "trimmed the saved streets"
            );
        }
        Ok(_) => {}
        Err(error) => tracing::warn!(kind = %error.kind(), "trimming the saved streets"),
    }
}

/// Run `clear`: delete the saved tiles in `dir`, unless a save of the new generation already has.
/// Blocking. A failure is logged by its kind.
pub fn clear(dir: &Path, clear: &Clear) {
    clear.0.clear(dir);
}

/// Delete the saved tiles in `dir` now. A failure is logged by its kind.
fn clear_now(dir: &Path) {
    match cache::clear(dir) {
        Ok(()) => tracing::info!("the saved streets are deleted"),
        Err(error) => tracing::warn!(kind = %error.kind(), "deleting the saved streets"),
    }
}
