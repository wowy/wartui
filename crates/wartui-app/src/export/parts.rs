//! A capture's WiGLE CSV built to gzip files on disk, split into parts no larger than a cap.
//!
//! **Each part is a file, never a buffer.** A part is written through a gzip encoder straight to
//! its file, so building one costs the deflate state and two write buffers, whatever the capture
//! holds. The Pager, with 251 MiB of RAM, builds an upload of a whole drive this way.
//!
//! **One cap, checked on every write.** [`Counted`] counts the CSV before compression and fails a
//! write that would pass the cap, so no file ever holds more than the cap of CSV. Gzip never makes
//! a CSV meaningfully larger, so [`PART_CSV`] bounds the file too, under both sites' limits.
//!
//! **A range past the cap is halved by sighting id.** The walk is an id range `(after, through]`,
//! and the fold restarts at its start, so part `n`, `(c[n-1], c[n]]`, holds exactly what a
//! separate export through `c[n]` after `c[n-1]` would. The builder fixes the range's end first,
//! in one snapshot, so a capture still being written splits at the ends it had. It builds the whole
//! range, and while a range passes the cap it halves it and builds again. It then carries on from
//! the end of the range that fit, starting at that range's width. A range of one id holds one
//! sighting at most, which fits any sensible cap, so the search ends. It may cut more parts than
//! the fewest that fit, which is fine for a case this rare.
//!
//! **A split part with no rows is folded into its neighbor.** A range can hold only sightings with
//! no position, such as a stretch with no GPS fix, and a file of no rows is no use to a site. Its
//! summary joins the next part kept, or the last when none follows, so that part's range and
//! counts cover it, and the parts are numbered without a gap. An unsplit export keeps its one
//! part whatever it holds, so the caller reads an empty capture's summary.
//!
//! **A part is written to a scratch file, and renamed once it is flushed.** Each attempt writes
//! the one scratch file the caller names, in the parts' directory, so a part's name never holds a
//! partial file. A failed build removes it. [`Built`] removes its file when it is dropped, panics
//! included, so a part not wanted is never left behind.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;
use wartui_core::export::{ExportError, ExportFilter, ExportSummary, bounds, wigle_csv};
use wartui_core::store::Connection;

use crate::upload::{wdgwars, wigle};

/// The most CSV, before compression, one part holds: 35 MB, under WDGWars' 40 MB with room to spare
/// and about a fifth of WiGLE's 180 MiB. As large as the smaller limit comfortably allows, because
/// an upload whose split stops partway sends every part again.
pub const PART_CSV: u64 = 35_000_000;

// Each site takes every part whole.
const _: () = assert!(PART_CSV < wdgwars::MAX_CSV && PART_CSV < wigle::MAX_FILE);

/// The buffer ahead of the gzip encoder: it runs a deflate call per write, and rows arrive in
/// fragments.
const GZ_BUFFER: usize = 64 * 1024;

/// A writer that counts what it passes on, and refuses a write that would take it past `cap`.
pub struct Counted<W> {
    inner: W,
    bytes: u64,
    cap: u64,
}

impl<W> Counted<W> {
    /// `inner`, counted from zero, taking at most `cap` bytes.
    pub fn new(inner: W, cap: u64) -> Self {
        Self { inner, bytes: 0, cap }
    }

    /// The bytes passed on so far.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The writer it wraps.
    pub fn into_inner(self) -> W {
        self.inner
    }
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.bytes.saturating_add(buf.len() as u64) > self.cap {
            return Err(io::Error::other(PastCap));
        }
        let written = self.inner.write(buf)?;
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The error a [`Counted`] write fails with past its cap.
#[derive(Debug, thiserror::Error)]
#[error("the part passes its cap")]
struct PastCap;

/// Whether `error` is a [`Counted`] write refused past its cap.
fn past_cap(error: &ExportError) -> bool {
    matches!(error, ExportError::Io(io) if io.get_ref().is_some_and(|inner| inner.is::<PastCap>()))
}

/// One part, gzipped, in its file. Dropping it removes the file.
#[derive(Debug)]
pub struct Built {
    path: PathBuf,
    csv_bytes: u64,
    file_bytes: u64,
    summary: ExportSummary,
}

impl Built {
    /// Where the file is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The CSV's length before compression.
    #[must_use]
    pub fn csv_bytes(&self) -> u64 {
        self.csv_bytes
    }

    /// The file's length.
    #[must_use]
    pub fn file_bytes(&self) -> u64 {
        self.file_bytes
    }

    /// What went into it.
    #[must_use]
    pub fn summary(&self) -> &ExportSummary {
        &self.summary
    }
}

#[cfg(any(test, feature = "testing"))]
impl Built {
    /// A part with no file behind it, for a test that words one.
    #[must_use]
    pub fn stand_in(csv_bytes: u64, file_bytes: u64, summary: ExportSummary) -> Self {
        Self { path: PathBuf::new(), csv_bytes, file_bytes, summary }
    }
}

impl Drop for Built {
    fn drop(&mut self) {
        // Gone already when the caller moved it on, which is no error.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Why no parts were built.
#[derive(Debug, thiserror::Error)]
pub enum PartsError {
    /// Reading the capture, or writing a row, failed.
    #[error(transparent)]
    Export(ExportError),
    /// A part's file could not be created, finished or named. A full disk lands here.
    #[error("writing the part file")]
    Write(#[source] io::Error),
}

/// Build the capture `conn` holds, as `filter` selects it, into gzipped WiGLE CSVs of at most
/// `cap` bytes of CSV each, stamped with `app_version`. Each attempt is written to `scratch`, then
/// renamed: to `name(None)` for an export that fits one part, and to `name(Some(n))` for part `n`
/// of a split, from 1. `scratch` and every name are in one directory, and none is another.
/// Returns the parts in id order. A failure leaves no file behind.
///
/// # Errors
/// [`PartsError`] for the step that failed. A cap too small for one sighting's row is a
/// [`PartsError::Write`].
pub fn build_parts(
    conn: &Connection,
    filter: &ExportFilter,
    cap: u64,
    scratch: &Path,
    name: impl Fn(Option<usize>) -> PathBuf,
    app_version: &str,
) -> Result<Vec<Built>, PartsError> {
    let built = split(conn, filter, cap, &name(None), scratch, &name, app_version);
    if built.is_err() {
        let _ = std::fs::remove_file(scratch);
    }
    built
}

/// [`build_parts`]' search, each attempt written to `scratch`.
fn split(
    conn: &Connection,
    filter: &ExportFilter,
    cap: u64,
    single: &Path,
    scratch: &Path,
    name: &impl Fn(Option<usize>) -> PathBuf,
    app_version: &str,
) -> Result<Vec<Built>, PartsError> {
    let (after, end) = bounds(conn, filter).map_err(PartsError::Export)?;
    let mut parts: Vec<Built> = Vec::new();
    // The summary of split parts with no rows, waiting for the next part kept.
    let mut empty: Option<ExportSummary> = None;
    let (mut start, mut width) = (after, end.saturating_sub(after));
    loop {
        let through = start.saturating_add(width).min(end);
        let range = ExportFilter { after: Some(start), through: Some(through), ..filter.clone() };
        let Some(mut part) = attempt(conn, &range, cap, scratch, app_version)? else {
            if through - start <= 1 {
                return Err(PartsError::Write(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "one sighting's row passes the part cap",
                )));
            }
            width = (through - start) / 2;
            continue;
        };
        let whole = parts.is_empty() && empty.is_none() && through == end;
        if whole {
            std::fs::rename(scratch, single).map_err(PartsError::Write)?;
            part.path = single.to_owned();
            parts.push(part);
            return Ok(parts);
        }
        if part.summary.rows == 0 {
            empty.get_or_insert_with(ExportSummary::default).absorb(&part.summary);
        } else {
            if let Some(empty) = empty.take() {
                part.summary.absorb(&empty);
            }
            let named = name(Some(parts.len() + 1));
            std::fs::rename(scratch, &named).map_err(PartsError::Write)?;
            part.path = named;
            parts.push(part);
        }
        start = through;
        if start >= end {
            break;
        }
    }
    if let (Some(empty), Some(last)) = (empty, parts.last_mut()) {
        last.summary.absorb(&empty);
    }
    Ok(parts)
}

/// Build `range` into `scratch`, or `None` when it passes `cap`. A `.part` that is not a [`Built`]
/// yet is the caller's to remove; one that is is removed when it drops. The cap counts the CSV as
/// written, ahead of [`GZ_BUFFER`], which gathers the row fragments into large deflate calls.
fn attempt(
    conn: &Connection,
    range: &ExportFilter,
    cap: u64,
    scratch: &Path,
    app_version: &str,
) -> Result<Option<Built>, PartsError> {
    // `File::create`: each attempt of one build rewrites its scratch file, a name no other build
    // shares.
    let file = File::create(scratch).map_err(PartsError::Write)?;
    let gz = GzEncoder::new(BufWriter::new(file), Compression::default());
    let mut csv = Counted::new(BufWriter::with_capacity(GZ_BUFFER, gz), cap);
    let summary = match wigle_csv(conn, range, &mut csv, app_version) {
        Ok(summary) => summary,
        Err(error) if past_cap(&error) => return Ok(None),
        Err(error) => return Err(PartsError::Export(error)),
    };
    let csv_bytes = csv.bytes();
    let file = csv
        .into_inner()
        .into_inner()
        .map_err(io::IntoInnerError::into_error)
        .and_then(GzEncoder::finish)
        .and_then(|buffered| buffered.into_inner().map_err(io::IntoInnerError::into_error))
        .map_err(PartsError::Write)?;
    let file_bytes = file.metadata().map_err(PartsError::Write)?.len();
    Ok(Some(Built { path: scratch.to_owned(), csv_bytes, file_bytes, summary }))
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;
    use std::path::{Path, PathBuf};

    use wartui_core::export::ExportFilter;
    use wartui_core::store::open_readonly;

    use super::{PartsError, build_parts};
    use crate::upload::testing::{EPOCH_MS, capture, cell_sighting, sighting};

    /// A cap that splits ten rows into several parts: the header and a few rows.
    const SMALL_CAP: u64 = 900;

    /// The scratch file in `dir`.
    fn scratch(dir: &Path) -> PathBuf {
        dir.join("part.csv.gz.part")
    }

    /// `n`'s file in `dir`: `part.csv.gz`, or `part-{n}.csv.gz`.
    fn named(dir: &Path) -> impl Fn(Option<usize>) -> PathBuf {
        let dir = dir.to_owned();
        move |n| {
            dir.join(n.map_or_else(|| "part.csv.gz".to_owned(), |n| format!("part-{n}.csv.gz")))
        }
    }

    /// The names in `dir`, sorted.
    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn build_parts_folds_part_without_rows_into_next_when_split() {
        // Ten sightings with no position, then ten with one: a split cuts some parts of the
        // first stretch that hold no row.
        let dir = tempfile::tempdir().unwrap();
        let records = (1..=20u8)
            .map(|n| {
                let lat = (n > 10).then_some(37.0);
                sighting([0x02, 0, 0, 0, 0, n], EPOCH_MS + i64::from(n) * 1_000, lat)
            })
            .collect();
        let db = capture(dir.path(), records);
        let out = tempfile::tempdir().unwrap();
        let conn = open_readonly(&db).unwrap();

        let (scratch, named) = (scratch(out.path()), named(out.path()));
        let parts =
            build_parts(&conn, &ExportFilter::default(), SMALL_CAP, &scratch, named, "test")
                .unwrap();

        assert!(parts.len() > 1, "{parts:?}");
        assert!(parts.iter().all(|part| part.summary().rows > 0), "{parts:?}");
        let names: Vec<String> = (1..=parts.len()).map(|n| format!("part-{n}.csv.gz")).collect();
        assert_eq!(entries(out.path()), names);
        // The first part kept covers the stretch before it.
        assert_eq!(parts[0].summary().unpositioned, 10);
        let rows: u64 = parts.iter().map(|part| part.summary().rows).sum();
        assert_eq!(rows, 10);
        assert_eq!(parts.last().unwrap().summary().last_id, Some(20));
    }

    #[test]
    fn parts_hold_every_row_once_when_capture_with_cells_splits() {
        // Networks and cells by turns, then cells alone: the last rows stored are all cells.
        let dir = tempfile::tempdir().unwrap();
        let records = (1..=20u8)
            .map(|n| {
                let at_ms = EPOCH_MS + i64::from(n) * 1_000;
                if n % 2 == 0 && n <= 10 {
                    sighting([0x02, 0, 0, 0, 0, n], at_ms, Some(37.0))
                } else {
                    cell_sighting(i64::from(n), at_ms, Some(37.0))
                }
            })
            .collect();
        let db = capture(dir.path(), records);
        let out = tempfile::tempdir().unwrap();
        let conn = open_readonly(&db).unwrap();

        let (scratch, named) = (scratch(out.path()), named(out.path()));
        let parts =
            build_parts(&conn, &ExportFilter::default(), SMALL_CAP, &scratch, named, "test")
                .unwrap();

        assert!(parts.len() > 1, "{parts:?}");
        let mut keys = Vec::new();
        for part in &parts {
            let mut csv = String::new();
            let file = std::fs::File::open(part.path()).unwrap();
            flate2::read::GzDecoder::new(file).read_to_string(&mut csv).unwrap();
            keys.extend(csv.lines().skip(2).map(|row| row.split(',').next().unwrap().to_owned()));
        }
        let mut expected: Vec<String> = (1..=20u8)
            .map(|n| {
                if n % 2 == 0 && n <= 10 {
                    format!("02:00:00:00:00:{n:02X}")
                } else {
                    format!("00101_1234_{n}")
                }
            })
            .collect();
        keys.sort();
        expected.sort();
        assert_eq!(keys, expected);
        let cells: u64 = parts.iter().map(|part| part.summary().cells.rows).sum();
        assert_eq!(cells, 15);
        assert_eq!(parts.last().unwrap().summary().last_id, Some(20), "the last cell stored");
    }

    #[test]
    fn build_parts_keeps_one_part_without_rows_when_unsplit() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), vec![sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, None)]);
        let out = tempfile::tempdir().unwrap();
        let conn = open_readonly(&db).unwrap();

        let (scratch, named) = (scratch(out.path()), named(out.path()));
        let parts =
            build_parts(&conn, &ExportFilter::default(), SMALL_CAP, &scratch, named, "test")
                .unwrap();

        let [part] = parts.as_slice() else { panic!("{parts:?}") };
        assert_eq!((part.summary().rows, part.summary().unpositioned), (0, 1));
        assert_eq!(entries(out.path()), ["part.csv.gz"]);
    }

    #[test]
    fn build_parts_leaves_no_file_when_cap_holds_no_row() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), vec![sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0))]);
        let out = tempfile::tempdir().unwrap();
        let conn = open_readonly(&db).unwrap();

        let (scratch, named) = (scratch(out.path()), named(out.path()));
        let built = build_parts(&conn, &ExportFilter::default(), 10, &scratch, named, "test");

        assert!(matches!(built, Err(PartsError::Write(_))), "{built:?}");
        assert!(entries(out.path()).is_empty());
    }
}
