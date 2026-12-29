//! What a capture is called, how a front end finds the captures in a directory and their
//! exports, and how it lists, exports and deletes them.
//!
//! A capture is one wardriving run, and the file is named for the second the run started,
//! so a directory of them reads as a log. Two runs begun inside the same second get the
//! same name, and the second is refused, as any `--db` that exists is by
//! [`wartui_core::store::Store::create`]. The date is ISO order — year, month, day —
//! whatever order the reader's locale would put them in: a name that begins with the year and continues in the operator's
//! own order sorts wrong for half the world and reads as an impossible date for the
//! other half. In ISO order the names sort chronologically as text, which is the whole
//! of [`list`] and [`newest`], and that is what lets `export` reach for the capture `run` just
//! wrote without the two commands sharing a literal.
//!
//! The clock is local, because the question asked of a filename is which evening it is
//! rather than which UTC instant. Nothing inside the capture is: the store keeps unix
//! millis and the WiGLE export is UTC. A name is read back only to sort it in [`list`] and
//! to show its start ([`started`]), on names written on the one host — and the repeated
//! hour of a daylight-saving fall-back is the one place those names are out of order, so
//! two runs an hour apart across it sort the wrong way round. An offset in the name would settle
//! it and would cost every other name the width.
//!
//! A row ([`rows`]) reads each capture read-only, so a capture still running or written by
//! another build never blocks the list: any open or query failure marks that row
//! [`Uploads::Unreadable`] and leaves the rest. The export ([`export`]) is
//! [`wigle_csv`] under the front end's own name (`OutName::Chosen`): gzip, beside the capture,
//! split past 35 MB of CSV. An export already there is refused rather than replaced, and the files
//! take their names only once every one is whole. It keeps the whole capture, folded into the
//! default recapture window, less the operator's excluded SSIDs. [`export_into`] writes the same
//! files into a directory the caller names, for a front end that hands them on and keeps none:
//! only an export beside its capture is one [`exports`] lists and [`delete`] takes.
//!
//! **A delete ([`delete`]) takes a capture's `-wal` and `-shm` only once its `.db` is gone**, so a
//! `.db` that could not be removed keeps the rows its WAL holds. An export is a capture's only when
//! the operator picks it, and goes only once its `.db` has, so a capture that stays keeps its
//! export. [`Exports::All`] takes every export in the directory ([`exports`]), a capture of theirs
//! present or not, since the operator asked for all of them. An upload's `*.upload` directory is
//! neither, and no delete touches it.

use std::io;
use std::path::{Path, PathBuf};

use jiff::civil::DateTime;
use wartui_core::export::{DEFAULT_RECAPTURE_SECS, ExportFilter, ExportSummary};
use wartui_core::store::{UploadRecord, UploadSite, is_simulated, last_upload, open_readonly};

use crate::export::{ExportError, OutName, wigle_csv};
use crate::settings::excluded_ssid_bytes;

/// What every capture's name starts with.
pub const PREFIX: &str = "wartui-";

/// And ends with.
pub const SUFFIX: &str = ".db";

/// The stamp in between, zero-padded throughout — which is what makes the names sort.
const STAMP: &str = "%Y-%m-%d-%H-%M-%S";

/// The name a capture started at `started`, the local time, is given.
///
/// Takes the time rather than reading a clock, for the same reason the engine does:
/// what it writes is then a fact a test can state. The caller passes the local clock's time:
/// [`crate::zone::now`], or a phone's own.
pub fn dated_path(started: DateTime) -> PathBuf {
    PathBuf::from(format!("{PREFIX}{}{SUFFIX}", started.strftime(STAMP)))
}

/// The file a capture at `db` exports to: its own name, with `.csv.gz` where the `.db` was.
///
/// Beside the capture rather than in the working directory, so a capture copied off the
/// card exports next to itself rather than wherever the export was run from. A `--db`
/// named without an extension gains one. A split export numbers it
/// (`wartui_app::export::out_paths`).
pub fn export_path(db: &Path) -> PathBuf {
    db.with_extension("csv.gz")
}

/// Every capture [`dated_path`] could have written into `dir`, newest first.
///
/// The names sort chronologically, so the order is theirs. By name and not by modification
/// time: a capture copied off the card keeps the evening it records in its name and loses it
/// from its timestamps. An entry that cannot be read is skipped.
pub fn list(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut names: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_str().is_some_and(is_capture_name))
        // Only after the name matches, because this is a `stat` each: a directory
        // someone archived a capture into carries the name without being one, and
        // handing it to the reader costs them SQLite's account of the failure
        // rather than this module's.
        .filter(|entry| entry.path().is_file())
        .map(|entry| entry.file_name())
        .collect();
    names.sort_unstable_by(|a, b| b.cmp(a));
    Ok(names.into_iter().map(|name| dir.join(name)).collect())
}

/// The most recent capture [`dated_path`] could have written into `dir`, or `None` when it
/// holds none.
pub fn newest(dir: &Path) -> io::Result<Option<PathBuf>> {
    Ok(list(dir)?.into_iter().next())
}

/// When the capture at `path` started, the local time its name was given for, or `None` when
/// [`dated_path`] could not have named it.
pub fn started(path: &Path) -> Option<DateTime> {
    path.file_name()?.to_str().and_then(stamp)
}

/// Every export in `dir`, single and split, whether or not its capture is still there, sorted
/// by name. An entry that cannot be read is skipped.
///
/// An export is named as [`export_path`] and `wartui_app::export::out_paths` name one: the
/// capture's stamp, then `.csv.gz`, or `-<n>.csv.gz` for a split's part. A `.part` file an
/// export is still building, or one a killed export left, is not an export.
pub fn exports(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut names: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_str().and_then(export_of).is_some())
        // A directory carrying an export's name is not one, as in [`list`].
        .filter(|entry| entry.path().is_file())
        .map(|entry| entry.file_name())
        .collect();
    names.sort_unstable();
    Ok(names.into_iter().map(|name| dir.join(name)).collect())
}

/// The entries of `exports` that are exports of the capture at `db`, single and split, in the
/// order given and named beside `db`: none when `db` is not named for a second.
///
/// It reads nothing, so a list of captures reads its directory's [`exports`] once and passes it
/// to each.
pub fn exports_of(db: &Path, exports: &[PathBuf]) -> Vec<PathBuf> {
    let Some(own) = db.file_name().and_then(|name| name.to_str()).and_then(stamp_text) else {
        return Vec::new();
    };
    exports
        .iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            (export_of(name) == Some(own)).then(|| db.with_file_name(name))
        })
        .collect()
}

/// One capture in a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureRow {
    /// The `.db` file.
    pub path: PathBuf,
    /// The `.db` file's length and its `-wal` file's.
    pub bytes: u64,
    /// When it started, read from its name ([`started`]). Every row has one: [`rows`] lists only
    /// what [`list`] finds, and [`list`] admits only names [`dated_path`] could have written.
    pub started: DateTime,
    /// When each site was last sent it.
    pub uploads: Uploads,
    /// Its export's files, as the list was read: none when it was never exported.
    pub exports: Vec<PathBuf>,
}

/// What the capture records of its uploads.
///
/// Whether it is test data lives here, not on [`CaptureRow`], because an unreadable capture has no
/// answer to either.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uploads {
    /// The capture could not be opened or queried: another build's schema, or a damaged file.
    Unreadable,
    /// The newest upload to each site.
    Read {
        /// WDGWars'.
        wdgwars: Option<UploadRecord>,
        /// WiGLE's.
        wigle: Option<UploadRecord>,
        /// Whether the capture is test data, which is never uploaded.
        test_data: bool,
    },
}

/// The captures in `dir`, newest first. A missing `dir` holds none.
///
/// # Errors
/// If `dir` exists and cannot be read.
pub fn rows(dir: &Path) -> io::Result<Vec<CaptureRow>> {
    let paths = match list(dir) {
        Ok(paths) => paths,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    // Read once for every row. Unreadable, the captures are still listed, without exports.
    let all = exports(dir).unwrap_or_default();
    Ok(paths
        .into_iter()
        .filter_map(|path| {
            let started = started(&path)?;
            let bytes = len(&path) + len(&wal(&path));
            let uploads = uploads(&path);
            let exports = exports_of(&path, &all);
            Some(CaptureRow { path, bytes, started, uploads, exports })
        })
        .collect())
}

/// A file's length, or 0 when it is absent.
fn len(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// The WAL beside capture `db`. A capture killed mid-drive keeps its last rows there; its `-shm`
/// is an index, not data.
fn wal(db: &Path) -> PathBuf {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    PathBuf::from(wal)
}

/// The shared-memory index beside capture `db`.
fn shm(db: &Path) -> PathBuf {
    let mut shm = db.as_os_str().to_owned();
    shm.push("-shm");
    PathBuf::from(shm)
}

fn uploads(path: &Path) -> Uploads {
    let read = || {
        let conn = open_readonly(path).ok()?;
        let wdgwars = last_upload(&conn, UploadSite::Wdgwars).ok()?;
        let wigle = last_upload(&conn, UploadSite::Wigle).ok()?;
        let test_data = is_simulated(&conn).ok()?;
        Some(Uploads::Read { wdgwars, wigle, test_data })
    };
    read().unwrap_or(Uploads::Unreadable)
}

/// Which exports a delete takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exports {
    /// None.
    None,
    /// These files.
    These(Vec<PathBuf>),
    /// Every export in the directory.
    All,
}

/// What a delete removed.
#[derive(Debug, Default)]
pub struct Deleted {
    /// The captures whose `.db` it removed.
    pub captures: usize,
    /// The exports it removed.
    pub exports: usize,
    /// Each file it could not remove, and why.
    pub failures: Vec<(PathBuf, io::Error)>,
}

/// Remove `captures`, each a `.db` with its `-wal` and `-shm`, and the exports `taking` names from
/// `dir`. A file already gone is no failure, except a capture's `.db`. [`Exports::These`] go only
/// when every `.db` went; [`Exports::All`] go regardless.
pub fn delete(dir: &Path, captures: &[PathBuf], taking: &Exports) -> Deleted {
    let mut deleted = Deleted::default();
    for db in captures {
        if let Err(error) = std::fs::remove_file(db) {
            deleted.failures.push((db.clone(), error));
            continue;
        }
        deleted.captures += 1;
        for beside in [wal(db), shm(db)] {
            remove(beside, &mut deleted.failures);
        }
    }
    let every_db_went = deleted.captures == captures.len();
    let doomed = match taking {
        Exports::None => Vec::new(),
        Exports::These(paths) if every_db_went => paths.clone(),
        Exports::These(_) => Vec::new(),
        Exports::All => match exports(dir) {
            Ok(paths) => paths,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                deleted.failures.push((dir.to_path_buf(), error));
                Vec::new()
            }
        },
    };
    for export in doomed {
        if remove(export, &mut deleted.failures) {
            deleted.exports += 1;
        }
    }
    deleted
}

/// Remove `path`: whether it was there to remove. A failure but `NotFound` joins `failures`.
fn remove(path: PathBuf, failures: &mut Vec<(PathBuf, io::Error)>) -> bool {
    match std::fs::remove_file(&path) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => {
            failures.push((path, error));
            false
        }
    }
}

/// What an export wrote.
#[derive(Debug, Clone)]
pub struct ExportDone {
    /// The gzipped CSV files, in order: beside the capture, or in the directory
    /// [`export_into`] was given.
    pub files: Vec<PathBuf>,
    /// What they hold.
    pub summary: ExportSummary,
}

/// Write the capture at `db` as gzipped WiGLE CSV files beside it, leaving out `excluded_ssids`.
/// `version` is the front end's own, which each names for itself.
///
/// # Errors
/// [`ExportError::Exists`] when an export is already there, else the step that failed.
pub fn export(
    db: &Path,
    excluded_ssids: &[String],
    version: &str,
) -> Result<ExportDone, ExportError> {
    export_to(db, &export_path(db), excluded_ssids, version)
}

/// [`export`], into `dir` rather than beside the capture, under the same file name.
///
/// # Errors
/// [`ExportError::Exists`] when `dir` holds an export of this capture, else the step that failed.
pub fn export_into(
    db: &Path,
    dir: &Path,
    excluded_ssids: &[String],
    version: &str,
) -> Result<ExportDone, ExportError> {
    let beside = export_path(db);
    let name = beside.file_name().ok_or_else(|| {
        let unnamed =
            io::Error::new(io::ErrorKind::InvalidInput, "the capture's path names no file");
        ExportError::Create(unnamed)
    })?;
    export_to(db, &dir.join(name), excluded_ssids, version)
}

/// Write the capture at `db` to `out`, the one filter for [`export`] and [`export_into`].
fn export_to(
    db: &Path,
    out: &Path,
    excluded_ssids: &[String],
    version: &str,
) -> Result<ExportDone, ExportError> {
    let filter = ExportFilter {
        recapture_secs: Some(DEFAULT_RECAPTURE_SECS),
        after: None,
        through: None,
        excluded_ssids: excluded_ssid_bytes(excluded_ssids).collect(),
    };
    let exported = wigle_csv(db, out, OutName::Chosen, &filter, version)?;
    Ok(ExportDone { files: exported.files, summary: exported.summary })
}

/// Whether `name` is one [`dated_path`] could have produced.
fn is_capture_name(name: &str) -> bool {
    stamp(name).is_some()
}

/// The time in `name`, when [`dated_path`] could have produced it.
fn stamp(name: &str) -> Option<DateTime> {
    parse_stamp(name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?)
}

/// The stamp text of capture `name`, when [`dated_path`] could have produced it.
fn stamp_text(name: &str) -> Option<&str> {
    let text = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    parse_stamp(text).map(|_| text)
}

/// The stamp of the capture `name` is an export of: `PREFIX`, the stamp and `.csv.gz`, or the
/// stamp, `-<n>` and `.csv.gz` for a split's part.
fn export_of(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(PREFIX)?.strip_suffix(EXPORT_SUFFIX)?;
    if parse_stamp(rest).is_some() {
        return Some(rest);
    }
    let (stamp, n) = rest.rsplit_once('-')?;
    let numbered = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    (numbered && parse_stamp(stamp).is_some()).then_some(stamp)
}

/// What an export's name ends with, after its stamp and any part number.
const EXPORT_SUFFIX: &str = ".csv.gz";

/// The time `stamp` spells, when it is spelled as [`dated_path`] spells one.
///
/// The stamp is parsed and written back out rather than only parsed: the parse takes an unpadded
/// `2026-9-8` for `%Y-%m-%d`, and a name spelled that way sorts above every padded one. It also
/// reads second 60 as 59, which no run is named for. Only the canonical spelling is a capture.
fn parse_stamp(stamp: &str) -> Option<DateTime> {
    DateTime::strptime(STAMP, stamp)
        .ok()
        .filter(|parsed| parsed.strftime(STAMP).to_string() == stamp)
}

#[cfg(test)]
mod tests {
    use super::export_of;

    const STAMP: &str = "2026-09-18-14-30-07";

    #[test]
    fn export_of_names_stamp_when_export_is_single() {
        assert_eq!(export_of(&format!("wartui-{STAMP}.csv.gz")), Some(STAMP));
    }

    #[test]
    fn export_of_names_stamp_when_export_is_split() {
        assert_eq!(export_of(&format!("wartui-{STAMP}-1.csv.gz")), Some(STAMP));
        assert_eq!(export_of(&format!("wartui-{STAMP}-12.csv.gz")), Some(STAMP));
    }

    #[test]
    fn export_of_names_other_stamp_when_export_is_another_captures() {
        let other = "2026-09-18-14-30-08";
        assert_eq!(export_of(&format!("wartui-{other}-2.csv.gz")), Some(other));
    }

    #[test]
    fn export_of_refuses_name_when_it_is_no_export() {
        for name in [
            "tonight.csv.gz".to_owned(),
            "wartui-notes.csv.gz".to_owned(),
            format!("wartui-{STAMP}.db"),
            format!("wartui-{STAMP}-.csv.gz"),
            format!("wartui-{STAMP}-x.csv.gz"),
            format!("wartui-{STAMP}.wigle.csv.gz"),
            format!("wartui-{STAMP}.csv.gz.99999-0.part"),
            format!("wartui-{STAMP}.csv.gz.99999-0.build.part"),
            // Unpadded: not a stamp `dated_path` writes.
            "wartui-2026-9-18-14-30-07.csv.gz".to_owned(),
        ] {
            assert_eq!(export_of(&name), None, "{name}");
        }
    }
}
