//! The streets kept for offline use: the tiles a keep fetched around a place before a drive, apart
//! from the saved tiles the map fills as it goes (`super::cache`), under the streets' directory.
//!
//! **Apart from the cache, so its trim never takes them.** The cache keeps the tiles shown last,
//! up to its cap, and a long drive through new places would evict a keep made the night before.
//! The kept tiles sit in [`DIR`], `kept/{z}/{x}/{y}.pbf`, gzipped and written as the cache writes a
//! tile: whole or not at all, and an empty file read as missing. A read tries the cache first, for
//! a tile the map fetched since the keep, then the kept area (`super::read`).
//!
//! **A keep writes to a directory of its own, and replaces the kept area only once it ends
//! kept or stopped at the byte cap, with a tile kept** ([`promote`]). A keep that failed, was
//! refused or was canceled leaves the area it found, so a keep cut short by a lost network costs
//! nothing already kept. A keep killed midway leaves its directory, which the next keep removes as
//! it begins ([`begin`]).
//!
//! **The last area survives a promote that fails or is killed.** It moves aside to [`OLD`] before
//! the keep's directory takes its place. A second rename that fails moves it back. One the app's
//! end cuts short leaves [`OLD`] with no area, so [`recover`], at launch and as a keep begins, moves
//! it back before anything removes a leftover.
//!
//! **Every write goes through the streets' generation lock** (`super::Guard`), as a save of the
//! map's does, so turning the streets off, which deletes the whole directory, leaves no kept tile
//! behind a keep still running.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The kept area's directory, under the streets' directory.
pub const DIR: &str = "kept";

/// A running keep's directory, under the streets' directory.
const NEXT: &str = "keeping";

/// The kept area being replaced, under the streets' directory.
const OLD: &str = "kept.old";

/// The kept area under the streets' directory `root`.
#[must_use]
pub fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

/// A running keep's directory under `root`, which [`promote`] makes the kept area.
#[must_use]
pub fn next(root: &Path) -> PathBuf {
    root.join(NEXT)
}

/// Make ready for a keep under `root`: put back an area a promote cut short set aside
/// ([`recover`]), then remove what a keep killed midway left.
///
/// # Errors
/// When the area cannot be put back, or a leftover exists and cannot be removed.
pub fn begin(root: &Path) -> io::Result<()> {
    recover(root)?;
    remove(&root.join(NEXT))?;
    remove(&root.join(OLD))
}

/// Put the kept area under `root` back where a promote cut short left it aside: [`OLD`] with no
/// [`DIR`]. Nothing otherwise.
///
/// # Errors
/// When the area set aside cannot be renamed back.
pub fn recover(root: &Path) -> io::Result<()> {
    let (kept, old) = (root.join(DIR), root.join(OLD));
    if old.is_dir() && !kept.exists() { fs::rename(&old, &kept) } else { Ok(()) }
}

/// The keep under `root` ended kept or at the byte cap: its tiles become the kept area, in place
/// of the last one. A keep that saved no tile leaves the area it found.
///
/// # Errors
/// When a directory cannot be renamed or removed.
pub fn promote(root: &Path) -> io::Result<()> {
    promote_by(root, |from, to| fs::rename(from, to))
}

/// [`promote`], renaming through `rename`, which a test fails.
fn promote_by(root: &Path, rename: impl Fn(&Path, &Path) -> io::Result<()>) -> io::Result<()> {
    let (next, kept, old) = (root.join(NEXT), root.join(DIR), root.join(OLD));
    if !next.exists() {
        return Ok(());
    }
    remove(&old)?;
    let set_aside = kept.exists();
    if set_aside {
        rename(&kept, &old)?;
    }
    if let Err(error) = rename(&next, &kept) {
        // The last area goes back: a keep that cannot take its place costs nothing kept.
        if set_aside {
            fs::rename(&old, &kept)?;
        }
        return Err(error);
    }
    remove(&old)
}

/// The keep under `root` failed or was canceled: its tiles go, and the kept area stays.
///
/// # Errors
/// When its directory exists and cannot be removed.
pub fn discard(root: &Path) -> io::Result<()> {
    remove(&root.join(NEXT))
}

/// What the kept area holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    /// Its tiles.
    pub tiles: u32,
    /// Their bytes, as saved.
    pub bytes: u64,
    /// When the oldest was fetched: a tile a keep reused keeps its own time.
    pub fetched: SystemTime,
}

/// What the kept area under `root` holds, or `None` with no tile.
///
/// # Errors
/// When the area exists and cannot be listed.
pub fn held(root: &Path) -> io::Result<Option<Held>> {
    let kept = root.join(DIR);
    let zooms = match fs::read_dir(&kept) {
        Ok(zooms) => zooms,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut held: Option<Held> = None;
    for zoom in zooms.flatten() {
        let Ok(columns) = fs::read_dir(zoom.path()) else { continue };
        for column in columns.flatten() {
            let Ok(files) = fs::read_dir(column.path()) else { continue };
            for file in files.flatten() {
                let is_tile = file.path().extension().is_some_and(|ext| ext == "pbf");
                let Ok(meta) = file.metadata() else { continue };
                if !is_tile || meta.len() == 0 {
                    continue;
                }
                let fetched = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                held = Some(match held {
                    None => Held { tiles: 1, bytes: meta.len(), fetched },
                    Some(held) => Held {
                        tiles: held.tiles.saturating_add(1),
                        bytes: held.bytes + meta.len(),
                        fetched: held.fetched.min(fetched),
                    },
                });
            }
        }
    }
    Ok(held)
}

/// Remove `dir` and all under it. Nothing to remove is no failure.
fn remove(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A tile under `dir`'s area, as a keep leaves one.
    fn tile_in(dir: &Path) -> PathBuf {
        let tile = dir.join("8").join("1").join("2.pbf");
        fs::create_dir_all(tile.parent().unwrap()).unwrap();
        fs::write(&tile, b"tile").unwrap();
        tile
    }

    #[test]
    fn kept_promote_leaves_last_area_when_second_rename_fails() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        tile_in(&root.join(DIR));
        tile_in(&root.join(NEXT));
        let renames = Cell::new(0);
        let failing = |from: &Path, to: &Path| {
            renames.set(renames.get() + 1);
            if renames.get() == 2 { Err(io::ErrorKind::Other.into()) } else { fs::rename(from, to) }
        };
        assert!(promote_by(root, failing).is_err());
        assert_eq!(renames.get(), 2);
        assert_eq!(held(root).unwrap().map(|held| held.tiles), Some(1), "the last area, readable");
        assert!(!root.join(OLD).exists());
    }

    #[test]
    fn kept_begin_restores_last_area_when_promote_was_cut_short() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        tile_in(&root.join(OLD));
        tile_in(&root.join(NEXT));
        begin(root).unwrap();
        assert_eq!(held(root).unwrap().map(|held| held.tiles), Some(1), "the area set aside");
        assert!(!root.join(OLD).exists() && !root.join(NEXT).exists(), "leftovers removed");
    }

    #[test]
    fn kept_recover_does_nothing_when_area_is_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        tile_in(&root.join(DIR));
        tile_in(&root.join(OLD));
        recover(root).unwrap();
        assert!(root.join(OLD).exists(), "a promote's leftover, for begin to remove");
        recover(&root.join("absent")).unwrap();
    }
}
