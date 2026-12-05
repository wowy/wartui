//! What a capture is called, and how a front end finds the captures in a directory.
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

use std::io;
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;

/// What every capture's name starts with.
pub const PREFIX: &str = "wartui-";

/// And ends with.
pub const SUFFIX: &str = ".db";

/// The stamp in between, zero-padded throughout — which is what makes the names sort.
const STAMP: &str = "%Y-%m-%d-%H-%M-%S";

/// The name a capture started at `started`, the local time, is given.
///
/// Takes the time rather than reading a clock, for the same reason the engine does:
/// what it writes is then a fact a test can state. A naive time, because this crate's chrono
/// reads no time zone: the caller passes the local clock's.
pub fn dated_path(started: NaiveDateTime) -> PathBuf {
    PathBuf::from(format!("{PREFIX}{}{SUFFIX}", started.format(STAMP)))
}

/// The CSV a capture at `db` exports to: its own name, with `.csv` where the `.db` was.
///
/// Beside the capture rather than in the working directory, so a capture copied off the
/// card exports next to itself rather than wherever the export was run from. A `--db`
/// named without an extension gains one; a `--db` that already ends in `.csv` comes back
/// unchanged, and `export` refuses that rather than writing an export over a capture.
pub fn export_path(db: &Path) -> PathBuf {
    let mut csv = db.to_path_buf();
    csv.set_extension("csv");
    csv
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
pub fn started(path: &Path) -> Option<NaiveDateTime> {
    path.file_name()?.to_str().and_then(stamp)
}

/// Whether `name` is one [`dated_path`] could have produced.
fn is_capture_name(name: &str) -> bool {
    stamp(name).is_some()
}

/// The time in `name`, when [`dated_path`] could have produced it.
///
/// The stamp is parsed and written back out rather than only parsed: chrono reads an
/// unpadded `2026-9-8` for `%Y-%m-%d` quite happily, and a name spelled that way sorts
/// above every padded one. Only the canonical spelling is a capture.
fn stamp(name: &str) -> Option<NaiveDateTime> {
    let stamp = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    NaiveDateTime::parse_from_str(stamp, STAMP)
        .ok()
        .filter(|parsed| parsed.format(STAMP).to_string() == stamp)
}
