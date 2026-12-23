//! The streets kept for offline use: up to `wartui_app::openfreemap::KEPT_AREAS` areas, each the
//! tiles one keep fetched around a place before a drive, apart from the saved tiles the map fills
//! as it goes (`super::cache`), under the streets' directory.
//!
//! **Apart from the cache, so its trim never takes them.** The cache keeps the tiles shown last,
//! up to its cap, and a long drive through new places would evict a keep made the night before.
//! Each area sits in a directory of its own, `kept/<id>/{z}/{x}/{y}.pbf`, gzipped and written as
//! the cache writes a tile, through a rename, and an empty file read as missing. A read tries the
//! cache first, for a tile the map fetched since the keep, then each area, newest first
//! (`super::read`).
//!
//! **A keep's tiles are not synced one by one** (`super::cache::save_unsynced`, and a copy in place
//! of a link). They land in the keep's own directory and become an area only at [`promote`], so a
//! sync per tile, 10 ms on the Pager's card, buys nothing: a power cut mid-keep loses the keep
//! whatever was synced. One that follows the promote can leave a tile empty, which reads as
//! missing, or one that does not decode, which falls through to the next copy. The record is
//! synced ([`write_record`]) before the promote's rename.
//!
//! **An area is a directory with its record** ([`RECORD`], `kept/<id>/area`): the keep's center,
//! radius, tiles planned, top zoom and when it ran ([`Record`]). The record is what the next keep's
//! placement reads (`wartui_app::openfreemap::place`), and what the Keep page and the Saved areas
//! page word. An entry under `kept/` that is no directory, has no id for a name, or has no record
//! file or one that does not parse, is not an area, and [`recover`] removes it, so a layout with no
//! records, or a record cut short, needs no case of its own. A record that cannot be read for any
//! other reason, such as an I/O error or too many open files, says nothing of the area: `recover`
//! logs its kind and leaves the entry, at launch and as a keep begins, so a passing error never
//! costs a kept area. A listing ([`listed`], [`areas`]) leaves such an entry out until it reads.
//!
//! **A keep writes to a directory of its own, and takes an area's place only once it ends kept or
//! stopped at the byte cap, with a tile kept** ([`promote`]). It writes its record there first. A
//! replace takes the replaced area's id. An add takes the smallest id with no entry under `kept/`,
//! neither `<id>` nor `<id>.old`, read from the directory under the guard as it promotes
//! ([`Target`]): a listing may leave out an area whose record did not read, or fail whole, and an
//! id taken from it could land on that area. A keep that failed, was refused or was canceled leaves
//! every area as it found them, so a keep cut short by a lost network costs nothing already kept. A
//! keep killed midway leaves its directory, which the next keep removes as it begins ([`begin`]).
//!
//! **An area replaced survives a promote that fails or is killed.** It moves aside to
//! `kept/<id>.old` before the keep's directory takes its place. A second rename that fails moves it
//! back. One the app's end cuts short leaves the `.old` with no area beside it, so [`recover`], at
//! launch and as a keep begins, moves it back before anything removes a leftover.
//!
//! **Every write goes through the streets' generation lock** (`super::Guard`), as a save of the
//! map's does, so turning the streets off, which deletes the whole directory, leaves no kept tile
//! behind a keep still running. A removal of one area ([`remove`]) takes it too.
//!
//! **No center reaches a log.** [`Record`]'s and [`Area`]'s `Debug` print no center, and callers
//! log an error's kind alone.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::map::World;

/// The kept areas' directory, under the streets' directory.
pub const DIR: &str = "kept";

/// An area's record, in its directory.
pub const RECORD: &str = "area";

/// A running keep's directory, under the streets' directory.
const NEXT: &str = "keeping";

/// The ending of an area being replaced, beside it under [`DIR`].
const OLD: &str = "old";

/// What a kept area is: its center and radius, its plan, and when it was kept. Its `Debug` prints
/// no center.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Record {
    /// The keep's center.
    pub center: World,
    /// Its radius, in whole meters.
    pub meters: u32,
    /// The tiles it planned.
    pub of: u32,
    /// The highest tile zoom it planned.
    pub top_zoom: u8,
    /// When it started, in Unix seconds.
    pub kept_unix: i64,
}

impl fmt::Debug for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record")
            .field("meters", &self.meters)
            .field("of", &self.of)
            .field("top_zoom", &self.top_zoom)
            .field("kept_unix", &self.kept_unix)
            .finish_non_exhaustive()
    }
}

impl Record {
    /// The record as its file holds it: one value a line, each named.
    fn text(&self) -> String {
        let Self { center, meters, of, top_zoom, kept_unix } = self;
        format!(
            "center {} {}\nmeters {meters}\ntiles {of}\ntop {top_zoom}\nkept {kept_unix}\n",
            center.x, center.y
        )
    }

    /// The record `text` holds, or `None` for one that is not whole.
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines().map(|line| line.split_whitespace().collect::<Vec<_>>());
        let mut next = |name: &str, values: usize| {
            lines.next().filter(|line| line.len() == values + 1 && line[0] == name)
        };
        let center = next("center", 2)?;
        let center = World { x: center[1].parse().ok()?, y: center[2].parse().ok()? };
        let meters = next("meters", 1)?[1].parse().ok()?;
        let of = next("tiles", 1)?[1].parse().ok()?;
        let top_zoom = next("top", 1)?[1].parse().ok()?;
        let kept_unix = next("kept", 1)?[1].parse().ok()?;
        Some(Self { center, meters, of, top_zoom, kept_unix })
    }

    /// The record in the area directory `dir`, or `None` with no record file there or one that is
    /// not whole.
    ///
    /// # Errors
    /// When the record file exists and cannot be read.
    fn read(dir: &Path) -> io::Result<Option<Self>> {
        let bytes = match fs::read(dir.join(RECORD)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        Ok(std::str::from_utf8(&bytes).ok().and_then(Self::parse))
    }
}

/// Where a keep's tiles go as they become an area ([`promote`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The area with this id, in place of the one there, if any.
    Replace(u64),
    /// A new area, at the smallest id with no entry under `kept/`.
    Add,
}

/// The kept areas' directory under the streets' directory `root`.
#[must_use]
pub fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

/// The area `id`'s directory under `root`.
#[must_use]
pub fn area_dir(root: &Path, id: u64) -> PathBuf {
    root.join(DIR).join(id.to_string())
}

/// A running keep's directory under `root`, which [`promote`] makes an area.
#[must_use]
pub fn next(root: &Path) -> PathBuf {
    root.join(NEXT)
}

/// Make ready for a keep under `root`: put back an area a promote cut short set aside, and remove
/// what is no area ([`recover`]), then what a keep killed midway left.
///
/// # Errors
/// When an area cannot be put back, or a leftover exists and cannot be removed.
pub fn begin(root: &Path) -> io::Result<()> {
    recover(root)?;
    remove_dir(&root.join(NEXT))
}

/// Put each area under `root` back where a promote cut short left it aside: `kept/<id>.old` with no
/// `kept/<id>`. Then remove every `.old` left beside its area, and every entry that is no area: no
/// directory, no id for a name, no record file, or a record that does not parse. An entry whose
/// record cannot be read otherwise stays, its error's kind logged.
///
/// # Errors
/// When an area set aside cannot be renamed back, or a leftover cannot be removed.
pub fn recover(root: &Path) -> io::Result<()> {
    let kept = root.join(DIR);
    let entries = match fs::read_dir(&kept) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let names: Vec<String> =
        entries.flatten().filter_map(|entry| entry.file_name().into_string().ok()).collect();
    for name in &names {
        let Some(id) = name.strip_suffix(&format!(".{OLD}")).and_then(id_of) else { continue };
        let area = kept.join(id.to_string());
        if area.exists() {
            remove_dir(&kept.join(name))?;
        } else {
            fs::rename(kept.join(name), area)?;
        }
    }
    for entry in fs::read_dir(&kept)?.flatten() {
        let path = entry.path();
        let named = entry.file_name().to_str().and_then(id_of);
        let no_area = match entry.file_type() {
            _ if named.is_none() => true,
            Ok(kind) if !kind.is_dir() => true,
            Ok(_) => match Record::read(&path) {
                Ok(record) => record.is_none(),
                Err(error) => {
                    tracing::warn!(kind = %error.kind(), "reading an area of streets kept");
                    false
                }
            },
            Err(error) => {
                tracing::warn!(kind = %error.kind(), "reading an area of streets kept");
                false
            }
        };
        if no_area {
            remove_any(&path)?;
        }
    }
    Ok(())
}

/// Write `record` into the running keep's directory under `root`, before it is promoted.
///
/// # Errors
/// When the file cannot be written.
pub fn write_record(root: &Path, record: &Record) -> io::Result<()> {
    let next = root.join(NEXT);
    fs::create_dir_all(&next)?;
    let partial = next.join(format!("{RECORD}.tmp"));
    let file = fs::File::create(&partial)?;
    io::Write::write_all(&mut &file, record.text().as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&partial, next.join(RECORD))
}

/// The keep under `root` ended kept or at the byte cap: its tiles become the area `target` names.
/// A keep that saved no tile leaves the areas it found.
///
/// # Errors
/// When the areas' directory cannot be listed, or a directory cannot be renamed or removed.
pub fn promote(root: &Path, target: Target) -> io::Result<()> {
    promote_by(root, target, |from, to| fs::rename(from, to))
}

/// [`promote`], renaming through `rename`, which a test fails.
fn promote_by(
    root: &Path,
    target: Target,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let next = root.join(NEXT);
    if !next.exists() {
        return Ok(());
    }
    let kept = root.join(DIR);
    fs::create_dir_all(&kept)?;
    let id = match target {
        Target::Replace(id) => id,
        Target::Add => unused_id(&kept)?,
    };
    let (area, old) = (area_dir(root, id), kept.join(format!("{id}.{OLD}")));
    remove_dir(&old)?;
    let set_aside = area.exists();
    if set_aside {
        rename(&area, &old)?;
    }
    if let Err(error) = rename(&next, &area) {
        // The area goes back: a keep that cannot take its place costs nothing kept.
        if set_aside {
            fs::rename(&old, &area)?;
        }
        return Err(error);
    }
    remove_dir(&old)
}

/// The keep under `root` failed or was canceled: its tiles go, and the areas stay.
///
/// # Errors
/// When its directory exists and cannot be removed.
pub fn discard(root: &Path) -> io::Result<()> {
    remove_dir(&root.join(NEXT))
}

/// Remove the area `id` under `root`. Nothing to remove is no failure.
///
/// # Errors
/// When it exists and cannot be removed.
pub fn remove(root: &Path, id: u64) -> io::Result<()> {
    remove_dir(&area_dir(root, id))
}

/// One kept area: its id, its record and what it holds. Its `Debug` prints no center.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// Its id, its directory's name.
    pub id: u64,
    /// What it is.
    pub record: Record,
    /// Its tiles.
    pub tiles: u32,
    /// Their bytes, as saved.
    pub bytes: u64,
}

/// The areas under `root` by their records, newest first: an entry with no whole record, or one that
/// cannot be read, is left out. Reads no tile.
///
/// # Errors
/// When the areas' directory exists and cannot be listed.
pub fn listed(root: &Path) -> io::Result<Vec<(u64, Record)>> {
    let entries = match fs::read_dir(root.join(DIR)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut listed: Vec<(u64, Record)> = entries
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().to_str().and_then(id_of)?;
            Some((id, Record::read(&entry.path()).ok().flatten()?))
        })
        .collect();
    listed.sort_by_key(|&(id, record)| std::cmp::Reverse((record.kept_unix, id)));
    Ok(listed)
}

/// The areas under `root` and what each holds, newest first.
///
/// # Errors
/// When the areas' directory exists and cannot be listed.
pub fn areas(root: &Path) -> io::Result<Vec<Area>> {
    Ok(listed(root)?
        .into_iter()
        .map(|(id, record)| {
            let (tiles, bytes) = held(&area_dir(root, id));
            Area { id, record, tiles, bytes }
        })
        .collect())
}

/// The tiles under the area directory `dir`, and their bytes.
fn held(dir: &Path) -> (u32, u64) {
    let (mut tiles, mut bytes) = (0_u32, 0_u64);
    let Ok(zooms) = fs::read_dir(dir) else { return (0, 0) };
    for zoom in zooms.flatten() {
        let Ok(columns) = fs::read_dir(zoom.path()) else { continue };
        for column in columns.flatten() {
            let Ok(files) = fs::read_dir(column.path()) else { continue };
            for file in files.flatten() {
                let is_tile = file.path().extension().is_some_and(|ext| ext == "pbf");
                let Ok(meta) = file.metadata() else { continue };
                if is_tile && meta.len() > 0 {
                    tiles = tiles.saturating_add(1);
                    bytes += meta.len();
                }
            }
        }
    }
    (tiles, bytes)
}

/// The smallest id from 1 up with no entry under the areas' directory `kept`, neither `<id>` nor
/// `<id>.old`: an added area's.
fn unused_id(kept: &Path) -> io::Result<u64> {
    let mut taken = Vec::new();
    for entry in fs::read_dir(kept)? {
        let name = entry?.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(id) = id_of(name.strip_suffix(&format!(".{OLD}")).unwrap_or(name)) {
            taken.push(id);
        }
    }
    Ok((1..).find(|id| !taken.contains(id)).unwrap_or(1))
}

/// The id a directory named `name` holds: a whole number from 1 up.
fn id_of(name: &str) -> Option<u64> {
    let digits = !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit());
    name.parse().ok().filter(|&id| digits && id > 0)
}

/// Remove `dir` and all under it. Nothing to remove is no failure.
fn remove_dir(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// Remove `path`, a directory and all under it or a file. Nothing to remove is no failure.
fn remove_any(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return remove_dir(path);
    }
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A record kept at `kept_unix`, at a synthetic center.
    const fn record(kept_unix: i64) -> Record {
        Record {
            center: World { x: 1 << 31, y: 1 << 31 },
            meters: 80_000,
            of: 2_480,
            top_zoom: 13,
            kept_unix,
        }
    }

    /// An area under `dir`, as a keep leaves one: a tile, and the record when `kept_unix` is given.
    fn area_in(dir: &Path, kept_unix: Option<i64>) {
        let tile = dir.join("8").join("1").join("2.pbf");
        fs::create_dir_all(tile.parent().unwrap()).unwrap();
        fs::write(&tile, b"tile").unwrap();
        if let Some(kept_unix) = kept_unix {
            fs::write(dir.join(RECORD), record(kept_unix).text()).unwrap();
        }
    }

    /// The record in the area directory `dir`, which holds one.
    fn read(dir: &Path) -> Record {
        Record::read(dir).unwrap().expect("a record")
    }

    /// An area under `dir` with a tile and a record that cannot be read: a directory in its place,
    /// which a read fails with an error other than not found.
    fn unreadable_in(dir: &Path) {
        area_in(dir, None);
        fs::create_dir(dir.join(RECORD)).unwrap();
    }

    /// The ids of the areas under `root`, newest first.
    fn ids(root: &Path) -> Vec<u64> {
        areas(root).unwrap().iter().map(|area| area.id).collect()
    }

    #[test]
    fn kept_promote_leaves_area_when_second_rename_fails() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        area_in(&area_dir(root, 1), Some(10));
        area_in(&root.join(NEXT), Some(20));
        let renames = Cell::new(0);
        let failing = |from: &Path, to: &Path| {
            renames.set(renames.get() + 1);
            if renames.get() == 2 { Err(io::ErrorKind::Other.into()) } else { fs::rename(from, to) }
        };
        assert!(promote_by(root, Target::Replace(1), failing).is_err());
        assert_eq!(renames.get(), 2);
        let kept = areas(root).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].tiles, kept[0].record.kept_unix), (1, 10), "the area, readable");
        assert!(!dir_of(root, "1.old").exists());
    }

    #[test]
    fn kept_promote_replaces_only_its_own_area_when_others_are_kept() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for (id, at) in [(1, 10), (2, 20), (3, 30)] {
            area_in(&area_dir(root, id), Some(at));
        }
        area_in(&root.join(NEXT), Some(40));

        promote(root, Target::Replace(2)).unwrap();

        assert_eq!(ids(root), [2, 3, 1]);
        assert_eq!(read(&area_dir(root, 2)).kept_unix, 40);
        assert!(!root.join(NEXT).exists());
    }

    #[test]
    fn kept_promote_adds_area_at_one_when_none_is_kept() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        area_in(&root.join(NEXT), Some(40));

        promote(root, Target::Add).unwrap();

        assert_eq!(ids(root), [1]);
    }

    #[test]
    fn kept_promote_adds_area_past_every_entry_when_listing_misses_them() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        // A listing that failed reads as no area, so the keep planned an add against none. Area 1
        // is there all the same, and an area set aside as 2.old.
        area_in(&area_dir(root, 1), Some(10));
        area_in(&dir_of(root, "2.old"), Some(20));
        area_in(&root.join(NEXT), Some(40));

        promote(root, Target::Add).unwrap();

        assert_eq!(read(&area_dir(root, 1)).kept_unix, 10, "area 1 whole");
        assert_eq!(held(&area_dir(root, 1)), (1, 4));
        assert!(dir_of(root, "2.old").exists(), "the area set aside stays");
        assert_eq!(read(&area_dir(root, 3)).kept_unix, 40, "the add lands past both");
    }

    #[test]
    fn kept_promote_adds_area_past_area_when_its_record_does_not_read() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        area_in(&area_dir(root, 1), Some(10));
        unreadable_in(&area_dir(root, 2));
        area_in(&root.join(NEXT), Some(40));
        assert_eq!(ids(root), [1], "the listing leaves area 2 out");

        promote(root, Target::Add).unwrap();

        assert_eq!(held(&area_dir(root, 2)), (1, 4), "area 2's tile stays");
        assert!(Record::read(&area_dir(root, 2)).is_err(), "area 2 untouched");
        assert_eq!(ids(root), [3, 1]);
    }

    #[test]
    fn kept_begin_restores_area_when_promote_was_cut_short() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        area_in(&area_dir(root, 1), Some(10));
        area_in(&dir_of(root, "2.old"), Some(20));
        area_in(&root.join(NEXT), Some(30));
        begin(root).unwrap();
        assert_eq!(ids(root), [2, 1], "the area set aside, beside the other");
        assert!(!dir_of(root, "2.old").exists() && !root.join(NEXT).exists(), "leftovers removed");
    }

    #[test]
    fn kept_recover_removes_old_when_its_area_is_in_place() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        area_in(&area_dir(root, 1), Some(30));
        area_in(&dir_of(root, "1.old"), Some(10));
        recover(root).unwrap();
        assert_eq!(read(&area_dir(root, 1)).kept_unix, 30, "the new area stays");
        assert!(!dir_of(root, "1.old").exists());
        recover(&root.join("absent")).unwrap();
    }

    #[test]
    fn kept_recover_removes_entry_when_it_is_no_area() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        // A zoom's directory straight under `kept/`, as a layout with no records leaves, a record
        // cut short, a name that is no id, and a stray file.
        area_in(&dir_of(root, "8"), None);
        area_in(&area_dir(root, 3), None);
        fs::write(area_dir(root, 3).join(RECORD), "center 1 2\nmeters").unwrap();
        area_in(&dir_of(root, "x"), Some(10));
        fs::write(dir_of(root, "stray"), b"").unwrap();
        area_in(&area_dir(root, 4), Some(10));

        recover(root).unwrap();

        let left: Vec<String> = fs::read_dir(dir(root))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        assert_eq!(left, ["4"]);
    }

    #[test]
    fn kept_recover_leaves_area_when_its_record_does_not_read() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        unreadable_in(&area_dir(root, 2));
        let error = Record::read(&area_dir(root, 2)).unwrap_err();
        assert_ne!(error.kind(), io::ErrorKind::NotFound, "{:?}", error.kind());
        // A stray file with an id for a name is no area either.
        fs::write(area_dir(root, 5), b"").unwrap();

        recover(root).unwrap();
        begin(root).unwrap();

        assert_eq!(held(&area_dir(root, 2)), (1, 4), "the area stays, its tile whole");
        assert!(!area_dir(root, 5).exists());
        assert!(ids(root).is_empty(), "left out of a listing until its record reads");
    }

    #[test]
    fn kept_areas_lists_newest_first_when_several_are_kept() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for (id, at) in [(1, 30), (2, 10), (3, 20), (4, 30)] {
            area_in(&area_dir(root, id), Some(at));
        }

        let kept = areas(root).unwrap();

        assert_eq!(kept.iter().map(|area| area.id).collect::<Vec<_>>(), [4, 1, 3, 2]);
        assert!(kept.iter().all(|area| (area.tiles, area.bytes) == (1, 4)));
        assert_eq!(areas(&root.join("absent")).unwrap(), []);
    }

    #[test]
    fn kept_remove_leaves_other_areas_when_one_goes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for (id, at) in [(1, 10), (2, 20)] {
            area_in(&area_dir(root, id), Some(at));
        }
        remove(root, 1).unwrap();
        remove(root, 9).unwrap();
        assert_eq!(ids(root), [2]);
    }

    #[test]
    fn kept_record_reads_back_when_written() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write_record(root, &record(1_700_000_000)).unwrap();
        assert_eq!(Record::read(&root.join(NEXT)).unwrap(), Some(record(1_700_000_000)));
        assert_eq!(Record::read(&root.join("absent")).unwrap(), None);
        fs::write(root.join(NEXT).join(RECORD), [0xff, 0xfe]).unwrap();
        assert_eq!(Record::read(&root.join(NEXT)).unwrap(), None, "not text: not whole");
        assert_eq!(Record::parse(""), None);
        assert_eq!(Record::parse("center 1\nmeters 2\ntiles 3\ntop 4\nkept 5\n"), None);
    }

    #[test]
    fn kept_record_debug_prints_no_center_when_formatted() {
        let shown = format!("{:?}", Area { id: 2, record: record(5), tiles: 1, bytes: 4 });
        assert!(!shown.contains("center") && !shown.contains("2147483648"), "{shown}");
        assert!(shown.contains("meters: 80000"), "{shown}");
    }

    #[test]
    fn kept_unused_id_takes_smallest_unused_when_ids_have_gaps() {
        let temp = tempfile::tempdir().unwrap();
        let kept = dir(temp.path());
        fs::create_dir_all(&kept).unwrap();
        assert_eq!(unused_id(&kept).unwrap(), 1);
        for name in ["1", "2.old", "4", "x", "0"] {
            fs::create_dir(kept.join(name)).unwrap();
        }
        assert_eq!(unused_id(&kept).unwrap(), 3);
        fs::remove_dir(kept.join("1")).unwrap();
        assert_eq!(unused_id(&kept).unwrap(), 1);
    }

    /// The entry `name` under `root`'s areas' directory.
    fn dir_of(root: &Path, name: &str) -> PathBuf {
        dir(root).join(name)
    }
}
