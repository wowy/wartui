//! What a capture is called, and how a front end finds the captures in a directory and their
//! exports.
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
pub fn started(path: &Path) -> Option<NaiveDateTime> {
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

/// Whether `name` is one [`dated_path`] could have produced.
fn is_capture_name(name: &str) -> bool {
    stamp(name).is_some()
}

/// The time in `name`, when [`dated_path`] could have produced it.
fn stamp(name: &str) -> Option<NaiveDateTime> {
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
/// The stamp is parsed and written back out rather than only parsed: chrono reads an
/// unpadded `2026-9-8` for `%Y-%m-%d` quite happily, and a name spelled that way sorts
/// above every padded one. Only the canonical spelling is a capture.
fn parse_stamp(stamp: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(stamp, STAMP)
        .ok()
        .filter(|parsed| parsed.format(STAMP).to_string() == stamp)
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
