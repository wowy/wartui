//! The captures in the loot directory, as the Pager lists them, their WiGLE CSV export, and their
//! deletion.
//!
//! A row reads each capture read-only, so a capture still running or written by another build
//! never blocks the list: any open or query failure marks that row [`Uploads::Unreadable`] and
//! leaves the rest. The export is `wartui_app::export::wigle_csv` under the front end's own name
//! (`OutName::Chosen`): gzip, beside the capture, split past 20 MB of CSV. An export already there
//! is refused rather than replaced, and the files take their names only once every one is whole. It
//! keeps the whole capture, folded into the default recapture window, less the operator's excluded
//! SSIDs.
//!
//! **An export runs on a thread of its own** ([`spawn_export`]), which sends its page to the loop,
//! so a large capture's seconds of writing never hold the loop's stop signal or its buttons. The
//! Exporting page takes the buttons until that page arrives, so a second export cannot start
//! beside it. A panic in the export still sends a page, so the Exporting page always ends.
//!
//! **A delete takes a capture's `-wal` and `-shm` only once its `.db` is gone**, so a `.db` that
//! could not be removed keeps the rows its WAL holds. An export is a capture's only when the
//! operator picks it, and goes only once its `.db` has, so a capture that stays keeps its export.
//! The deletes of every export take each one in the loot (`wartui_app::capture::exports`), a
//! capture of theirs present or not, since the operator asked for all of them. An upload's
//! `*.upload` directory is neither, and no delete touches it.

use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};

use tokio::sync::mpsc::UnboundedSender;

use wartui_app::capture::{export_path, exports, exports_of, list};
use wartui_app::export::{ExportError, OutName, wigle_csv};
use wartui_app::settings::excluded_ssid_bytes;
use wartui_core::export::{DEFAULT_RECAPTURE_SECS, ExportFilter, ExportSummary};
use wartui_core::store::{UploadRecord, UploadSite, last_upload, open_readonly};

use crate::ui::{Exports, Page, PageStage, Tone};
use crate::words;

/// One capture in the loot directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureRow {
    /// The `.db` file.
    pub path: PathBuf,
    /// The `.db` file's length and its `-wal` file's.
    pub bytes: u64,
    /// What each site was last sent of it.
    pub uploads: Uploads,
    /// Its export's files, as the list was read: none when it was never exported.
    pub exports: Vec<PathBuf>,
}

/// What the capture records of its uploads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uploads {
    /// The capture could not be opened or queried: another build's schema, or a damaged file.
    Unreadable,
    /// The newest upload each site did not report failed.
    Read {
        /// WDGWars'.
        wdgwars: Option<UploadRecord>,
        /// WiGLE's.
        wigle: Option<UploadRecord>,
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
        .map(|path| {
            let bytes = len(&path) + len(&wal(&path));
            let uploads = uploads(&path);
            let exports = exports_of(&path, &all);
            CaptureRow { path, bytes, uploads, exports }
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

/// Remove `captures`, each a `.db` with its `-wal` and `-shm`, and `exports` from the loot `dir`.
/// A file already gone is no failure, except a capture's `.db`. [`Exports::These`] go only when
/// every `.db` went; [`Exports::All`] go regardless.
pub fn delete(dir: &Path, captures: &[PathBuf], exports: &Exports) -> Deleted {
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
    let exports = match exports {
        Exports::None => Vec::new(),
        Exports::These(paths) if every_db_went => paths.clone(),
        Exports::These(_) => Vec::new(),
        Exports::All => match wartui_app::capture::exports(dir) {
            Ok(paths) => paths,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                deleted.failures.push((dir.to_path_buf(), error));
                Vec::new()
            }
        },
    };
    for export in exports {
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

fn uploads(path: &Path) -> Uploads {
    let read = || {
        let conn = open_readonly(path).ok()?;
        let wdgwars = last_upload(&conn, UploadSite::Wdgwars).ok()?;
        let wigle = last_upload(&conn, UploadSite::Wigle).ok()?;
        Some(Uploads::Read { wdgwars, wigle })
    };
    read().unwrap_or(Uploads::Unreadable)
}

/// What an export wrote.
#[derive(Debug, Clone)]
pub struct ExportDone {
    /// The gzipped CSV files, beside the capture, in order.
    pub files: Vec<PathBuf>,
    /// What they hold.
    pub summary: ExportSummary,
}

/// Write the capture at `db` as gzipped WiGLE CSV files beside it, leaving out `excluded_ssids`.
///
/// # Errors
/// [`ExportError::Exists`] when an export is already there, else the step that failed.
pub fn export(db: &Path, excluded_ssids: &[String]) -> Result<ExportDone, ExportError> {
    let out = export_path(db);
    let filter = ExportFilter {
        recapture_secs: DEFAULT_RECAPTURE_SECS,
        after_uploads: None,
        after: None,
        through: None,
        excluded_ssids: excluded_ssid_bytes(excluded_ssids).collect(),
    };
    let exported = wigle_csv(db, &out, OutName::Chosen, &filter, env!("CARGO_PKG_VERSION"))?;
    Ok(ExportDone { files: exported.files, summary: exported.summary })
}

/// Export the capture at `db` as [`export`] does, on a thread of its own, and send the page that
/// says how it went on `tx`.
pub fn spawn_export(db: PathBuf, excluded_ssids: Vec<String>, tx: UnboundedSender<Page>) {
    std::thread::spawn(move || {
        let exported = std::panic::catch_unwind(AssertUnwindSafe(|| export(&db, &excluded_ssids)));
        let page = match exported {
            Ok(Ok(done)) => ended(words::EXPORTED_TITLE, words::exported(&done)),
            Ok(Err(error)) => not_exported(words::export_failed(&error)),
            Err(_) => not_exported(words::EXPORT_STOPPED.to_owned()),
        };
        let _ = tx.send(page);
    });
}

/// The page of an export that wrote nothing, saying `why`.
#[must_use]
pub fn not_exported(why: String) -> Page {
    ended(words::NOT_EXPORTED_TITLE, vec![(why, Tone::Fault)])
}

fn ended(title: &str, lines: Vec<(String, Tone)>) -> Page {
    Page { title: title.to_owned(), lines, stage: PageStage::Ended }
}
