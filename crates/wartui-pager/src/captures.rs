//! The captures in the loot directory, as the Pager lists them, and their WiGLE CSV export.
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

use std::io;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};

use tokio::sync::mpsc::UnboundedSender;

use wartui_app::capture::{export_path, list};
use wartui_app::export::{ExportError, OutName, wigle_csv};
use wartui_app::settings::excluded_ssid_bytes;
use wartui_core::export::{DEFAULT_RECAPTURE_SECS, ExportFilter, ExportSummary};
use wartui_core::store::{UploadRecord, UploadSite, last_upload, open_readonly};

use crate::ui::{Page, PageStage, Tone};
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
    Ok(paths
        .into_iter()
        .map(|path| {
            let bytes = len(&path) + len(&wal(&path));
            let uploads = uploads(&path);
            CaptureRow { path, bytes, uploads }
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
