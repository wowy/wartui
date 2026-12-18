//! The saved street tiles: one gzipped file per tile, `{z}/{x}/{y}.pbf` under the state
//! directory's `streets`, so a drive through them draws with no network.
//!
//! **Two times per file.** Its modification time is when it was fetched, which the age rule reads
//! ([`REFRESH_AGE`]); its access time is when the map last used it, which eviction reads
//! ([`trim`]). A save sets both and a load the access time, explicitly, since a mount's `noatime`
//! or `relatime` stops the kernel's own access times but not an explicit one.
//!
//! **A file is written whole or not at all**: to a `.tmp` beside it, synced to the disk, then
//! renamed over it, so neither a killed app nor a power cut leaves half a tile to decode. A
//! stray `.tmp` is removed by the next trim. A file found empty, as a rename that reached the
//! disk before its data can leave, is missing: it is fetched again. So an empty tile, which the
//! host answers with a 204, is saved as a gzip stream of nothing, never as an empty file: a cut
//! file then fails to inflate, and a whole one reads as empty. A keep's tiles skip the sync
//! ([`save_unsynced`]), for the reason `super::kept` gives.
//!
//! **The cap is `[pager] saved-streets`**, the phone's three sizes, passed to [`trim`] by its
//! caller (`super::Writes`), so a smaller size takes effect with the next trim.
//!
//! **The trim reads only the zooms' directories**, named by number, so the streets kept for
//! offline use (`super::kept`), which live beside them under `kept`, are never trimmed: they are
//! the operator's, and only a keep that replaces an area, a removal, or the streets turned off
//! removes them.
//!
//! **No path reaches a log.** A tile's path says where the operator was, and `io::Error`'s own
//! words name none, so callers log an error's kind alone.

use std::fs::{self, File, FileTimes};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::tile::TileId;

/// How old a saved tile grows before the map asks for it again. It stays drawn until a fetch
/// replaces it.
pub const REFRESH_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// A saved tile's file name's ending.
const SUFFIX: &str = "pbf";

/// A file being written's ending.
const PARTIAL: &str = "tmp";

/// Where `tile` is saved under `dir`.
#[must_use]
pub fn path(dir: &Path, tile: TileId) -> PathBuf {
    dir.join(tile.z.to_string()).join(tile.x.to_string()).join(format!("{}.{SUFFIX}", tile.y))
}

/// What the cache holds for a tile.
pub enum Cached {
    /// Nothing.
    Missing,
    /// Its bytes, as saved, and whether it is older than [`REFRESH_AGE`] as of the load.
    Found {
        /// The file's bytes.
        bytes: Vec<u8>,
        /// Due to be asked for again.
        stale: bool,
    },
}

/// The tile `tile` from `dir`, as of `now`, which marks it used.
///
/// # Errors
/// When the file exists and cannot be read.
pub fn load(dir: &Path, tile: TileId, now: SystemTime) -> io::Result<Cached> {
    let mut file = match File::open(path(dir, tile)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Cached::Missing),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if bytes.is_empty() {
        return Ok(Cached::Missing);
    }
    let fetched = file.metadata()?.modified()?;
    let stale = now.duration_since(fetched).is_ok_and(|age| age > REFRESH_AGE);
    // A file the app cannot mark used still draws; it goes sooner from a full cache.
    let _ = file.set_times(FileTimes::new().set_accessed(now));
    Ok(Cached::Found { bytes, stale })
}

/// Save `bytes` as `tile` under `dir`, fetched and used `now`.
///
/// # Errors
/// When the directory or the file cannot be written.
pub fn save(dir: &Path, tile: TileId, bytes: &[u8], now: SystemTime) -> io::Result<()> {
    write(dir, tile, bytes, now, true)
}

/// [`save`], renamed into place without syncing it to the disk first: for a keep's tiles, which
/// become an area only as the keep ends (`super::kept`).
///
/// # Errors
/// When the directory or the file cannot be written.
pub fn save_unsynced(dir: &Path, tile: TileId, bytes: &[u8], now: SystemTime) -> io::Result<()> {
    write(dir, tile, bytes, now, false)
}

/// Write `bytes` as `tile` under `dir` through a partial file, synced first when `sync`.
fn write(dir: &Path, tile: TileId, bytes: &[u8], now: SystemTime, sync: bool) -> io::Result<()> {
    let path = path(dir, tile);
    let parent = path.parent().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension(format!("{SUFFIX}.{PARTIAL}"));
    let mut file = File::create(&partial)?;
    file.write_all(bytes)?;
    file.set_times(FileTimes::new().set_accessed(now).set_modified(now))?;
    if sync {
        file.sync_all()?;
    }
    drop(file);
    fs::rename(&partial, &path)
}

/// What a trim found and did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trimmed {
    /// The files removed.
    pub removed: usize,
    /// The bytes the cache holds after.
    pub kept: u64,
}

/// Remove the least recently used tiles under `dir` until it holds `cap` bytes or fewer, and any
/// file a killed save left. Only the zooms' directories are read: the kept streets beside them are
/// neither counted nor removed.
///
/// # Errors
/// When `dir` exists and cannot be listed.
pub fn trim(dir: &Path, cap: u64) -> io::Result<Trimmed> {
    let mut tiles: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut columns = Vec::new();
    let zooms = match fs::read_dir(dir) {
        Ok(zooms) => zooms,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Trimmed { removed: 0, kept: 0 });
        }
        Err(error) => return Err(error),
    };
    for zoom in zooms.flatten() {
        // A zoom is a number; the kept streets' directories are not.
        let numbered = zoom.file_name().to_str().is_some_and(|name| name.parse::<u8>().is_ok());
        if !numbered {
            continue;
        }
        let Ok(xs) = fs::read_dir(zoom.path()) else { continue };
        for column in xs.flatten() {
            let Ok(files) = fs::read_dir(column.path()) else { continue };
            columns.push(column.path());
            for file in files.flatten() {
                let path = file.path();
                let Ok(meta) = file.metadata() else { continue };
                match path.extension().and_then(|ext| ext.to_str()) {
                    Some(SUFFIX) => {
                        let used = meta.accessed().or_else(|_| meta.modified());
                        tiles.push((used.unwrap_or(SystemTime::UNIX_EPOCH), meta.len(), path));
                    }
                    Some(PARTIAL) => {
                        let _ = fs::remove_file(&path);
                    }
                    _ => {}
                }
            }
        }
    }
    let mut kept: u64 = tiles.iter().map(|&(_, len, _)| len).sum();
    let mut removed = 0;
    if kept > cap {
        tiles.sort_by_key(|&(used, _, _)| used);
        for (_, len, path) in &tiles {
            if kept <= cap {
                break;
            }
            if fs::remove_file(path).is_ok() {
                kept -= len;
                removed += 1;
            }
        }
        // A column left empty goes too; one that is not stays.
        for column in &columns {
            let _ = fs::remove_dir(column);
        }
    }
    Ok(Trimmed { removed, kept })
}

/// Delete every saved tile: `dir` and all under it. Nothing to delete is no failure.
///
/// # Errors
/// When `dir` exists and cannot be removed.
pub fn clear(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// `body` gzipped, quickly: what the cache keeps of a tile that arrived inflated.
///
/// # Errors
/// When the encoder fails, which writing to memory does not.
pub fn gzip(body: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(body)?;
    encoder.finish()
}
