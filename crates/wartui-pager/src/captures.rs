//! The captures in the loot directory, as the Pager lists them, and their WiGLE CSV export.
//!
//! A row reads each capture read-only, so a capture still running or written by another build
//! never blocks the list: any open or query failure marks that row [`Uploads::Unreadable`] and
//! leaves the rest. The export is `wartui_app::export::wigle_csv` under the front end's own name
//! (`OutName::Chosen`), so a CSV already beside the capture is refused rather than replaced, and a
//! partial one is removed. It keeps the whole capture, folded into the default recapture window,
//! less the operator's excluded SSIDs.

use std::io;
use std::path::{Path, PathBuf};

use wartui_app::capture::{export_path, list};
use wartui_app::export::{ExportError, OutName, wigle_csv};
use wartui_app::settings::excluded_ssid_bytes;
use wartui_core::export::{DEFAULT_RECAPTURE_SECS, ExportFilter, ExportSummary};
use wartui_core::store::{UploadRecord, UploadSite, last_upload, open_readonly};

/// One capture in the loot directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureRow {
    /// The `.db` file.
    pub path: PathBuf,
    /// The file's length.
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
            let bytes = std::fs::metadata(&path).map_or(0, |meta| meta.len());
            let uploads = uploads(&path);
            CaptureRow { path, bytes, uploads }
        })
        .collect())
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
    /// The CSV, beside the capture.
    pub csv: PathBuf,
    /// What it holds.
    pub summary: ExportSummary,
}

/// Write the capture at `db` as a WiGLE CSV beside it, leaving out `excluded_ssids`.
///
/// # Errors
/// [`ExportError::Exists`] when the CSV is already there, else the step that failed.
pub fn export(db: &Path, excluded_ssids: &[String]) -> Result<ExportDone, ExportError> {
    let csv = export_path(db);
    let filter = ExportFilter {
        recapture_secs: DEFAULT_RECAPTURE_SECS,
        after_uploads: None,
        excluded_ssids: excluded_ssid_bytes(excluded_ssids).collect(),
    };
    let exported = wigle_csv(db, &csv, OutName::Chosen, &filter, env!("CARGO_PKG_VERSION"))?;
    Ok(ExportDone { csv, summary: exported.summary })
}
