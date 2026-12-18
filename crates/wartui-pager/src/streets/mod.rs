//! Streets on the Pager's map: OpenFreeMap's vector tiles, saved on the Pager, decoded on a blocking
//! thread and drawn under the trail.
//!
//! [`Streets`] is pure: it takes the clock as an argument, so a test decides it. The loop holds it,
//! runs the reads and fetches it returns on blocking threads ([`read`], [`fetch`]), and hands back
//! what they report. Decoding a view's tiles took 45 to 535 ms on the Pager, so it never runs on
//! the loop's thread.
//!
//! **It reads and asks only while a Map is up and `[pager] streets` is not `false`.** Turned off,
//! it drops what it holds, and the loop deletes the saved tiles ([`cache::clear`]).
//!
//! **Only the screen's tiles, nearest its center first** ([`tile::cover`]). One read of the cache
//! runs at a time, and one fetch beside it: a tile the cache lacks, or one past
//! [`cache::REFRESH_AGE`], whose saved copy stays drawn until the fetch replaces it. A failure
//! holds fetches for `FAILED_HOLD`, the territories' minute, so panning with no network asks
//! nothing of anyone, and the saved tiles stay drawn whatever their age. A Map that waits for its
//! first position looks at the world's corner, and asks for nothing there.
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
pub mod mvt;
pub mod tile;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};

use wartui_app::territory::FAILED_HOLD;

pub use fetch::{Client, Failure};
pub use tile::{Decoded, Kind, Placed, TileId, cover, decode};

use crate::map::{Camera, World};

/// The saved tiles' directory, in the state directory.
pub const DIR: &str = "streets";

/// How many decoded tiles stay in memory.
pub const MEMORY_TILES: usize = 32;

/// A fetch to run for a tile. No `Debug`: it holds the tile.
pub struct FetchAsk {
    /// The tile.
    pub tile: TileId,
    cancel: Arc<AtomicBool>,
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
    /// The last failure logged, so one that repeats is logged once.
    logged: Option<Failure>,
}

impl Streets {
    /// No Map up; streets shown when `on`.
    #[must_use]
    pub const fn new(on: bool) -> Self {
        Self {
            on,
            up: false,
            memory: Vec::new(),
            cover: Vec::new(),
            missing: Vec::new(),
            reading: None,
            fetching: None,
            held_until: None,
            logged: None,
        }
    }

    /// `[pager] streets` is `on` now. Returns whether it just turned off, when the saved tiles go:
    /// what is in memory goes at once, and a fetch running is canceled.
    pub fn turn(&mut self, on: bool) -> bool {
        let off = self.on && !on;
        self.on = on;
        if !on {
            self.memory.clear();
            self.missing.clear();
            self.cancel();
        }
        off
    }

    /// Whether streets are shown.
    #[must_use]
    pub const fn is_on(&self) -> bool {
        self.on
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
        let tile = self.next_due()?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.fetching = Some((tile, Arc::clone(&cancel)));
        Some(FetchAsk { tile, cancel })
    }

    /// The running fetch ended as `fetch`, as of `now`. Returns the failure to log: one not logged
    /// since the last success, in other terms than the last.
    pub fn fetched(&mut self, fetch: Fetch, now: Instant) -> Option<Failure> {
        let canceled =
            self.fetching.take().is_none_or(|(_, cancel)| cancel.load(Ordering::Relaxed));
        match fetch {
            Fetch::Fetched(tile, decoded) => {
                self.missing.retain(|missing| *missing != tile);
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
                self.held_until = Some(now + FAILED_HOLD);
                if self.logged.as_ref() == Some(&failure) {
                    return None;
                }
                self.logged = Some(failure.clone());
                Some(failure)
            }
            Fetch::Stopped => {
                if !canceled {
                    self.held_until = Some(now + FAILED_HOLD);
                }
                None
            }
        }
    }

    /// When [`Self::due`] next starts a fetch, held: `None` while one runs, none is due, or none
    /// is held.
    #[must_use]
    pub fn wake_at(&self) -> Option<Instant> {
        let ready = self.on && self.up && self.fetching.is_none();
        if ready && self.next_due().is_some() { self.held_until } else { None }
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

    /// The nearest of the screen's tiles to fetch.
    fn next_due(&self) -> Option<TileId> {
        self.cover.iter().map(|placed| placed.tile).find(|tile| {
            self.missing.contains(tile)
                || self.memory.iter().any(|held| held.tile == *tile && held.stale)
        })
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

/// Read `tile` from the saved tiles in `dir` as of `now`, and decode it. Blocking. A copy that
/// cannot be read or decoded counts as missing, so a fetch replaces it; the failure is logged by
/// its kind, without the tile.
#[must_use]
pub fn read(dir: &Path, tile: TileId, now: SystemTime) -> Read {
    let began = Instant::now();
    let (bytes, stale) = match cache::load(dir, tile, now) {
        Ok(cache::Cached::Found { bytes, stale }) => (bytes, stale),
        Ok(cache::Cached::Missing) => return Read::Missing(tile),
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "reading a saved street tile");
            return Read::Missing(tile);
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
            Read::Loaded { tile, decoded, stale }
        }
        Err(error) => {
            tracing::warn!(%error, "a saved street tile does not decode; fetching it again");
            Read::Missing(tile)
        }
    }
}

/// Fetch `ask`'s tile through `client`, decode it, save it gzipped in `dir` as of `now`, and trim
/// the saved tiles to [`cache::CAP_BYTES`]. Blocking. A tile that does not decode is not saved;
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
        let gzipped = if mvt::is_gzip(&bytes) { Ok(bytes.clone()) } else { cache::gzip(&bytes) };
        let saved = gzipped.and_then(|gz| cache::save(dir, ask.tile, &gz, now));
        if let Err(error) = saved {
            tracing::warn!(kind = %error.kind(), "saving a street tile");
        }
        match cache::trim(dir, cache::CAP_BYTES) {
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
    tracing::debug!(
        bytes = bytes.len(),
        fetched_ms,
        total_ms = began.elapsed().as_millis(),
        "fetched a street tile"
    );
    Fetch::Fetched(ask.tile, decoded)
}

/// Delete the saved tiles in `dir`. Blocking. A failure is logged by its kind.
pub fn clear(dir: &Path) {
    match cache::clear(dir) {
        Ok(()) => tracing::info!("the saved streets are deleted"),
        Err(error) => tracing::warn!(kind = %error.kind(), "deleting the saved streets"),
    }
}
