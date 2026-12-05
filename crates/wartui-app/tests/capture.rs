use std::path::Path;

use chrono::{NaiveDate, NaiveDateTime};
use wartui_app::capture::{dated_path, export_path, list, newest, started};

fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(year, month, day)
        .and_then(|day| day.and_hms_opt(hour, minute, second))
        .expect("a real date")
}

fn touch(dir: &Path, names: &[&str]) {
    for name in names {
        std::fs::File::create(dir.join(name)).unwrap();
    }
}

#[test]
fn capture_formats_filename_with_seconds_when_run_starts() {
    assert_eq!(dated_path(at(2026, 9, 18, 14, 30, 7)), Path::new("wartui-2026-09-18-14-30-07.db"));
}

#[test]
fn capture_sorts_records_in_chronological_order_when_listing_runs() {
    let written: Vec<_> = [
        at(2025, 12, 31, 23, 59, 59),
        at(2026, 1, 1, 0, 0, 0),
        at(2026, 9, 8, 9, 5, 0),
        at(2026, 9, 18, 14, 30, 9),
        at(2026, 9, 18, 14, 30, 10),
    ]
    .into_iter()
    .map(dated_path)
    .collect();
    let mut sorted = written.clone();
    sorted.sort();
    assert_eq!(written, sorted);
}

#[test]
fn capture_locates_most_recent_valid_capture_file_when_querying_directory() {
    let dir = tempfile::tempdir().unwrap();
    touch(
        dir.path(),
        &[
            "wartui-2026-09-18-14-30-05.db",
            "wartui-2026-09-18-14-30-41.db",
            "wartui-2026-09-08-09-05-00.db",
            "wartui-2025-12-31-23-59-59.db",
            // Named by hand rather than for a second: neither is the answer.
            "tonight.db",
            "wartui-notes.db",
            // Unpadded, so it would sort above every real one. Not a name `run` writes.
            "wartui-2026-9-8-9-5-0.db",
            // No seconds. Not a name `run` writes either.
            "wartui-2026-12-24-00-00.db",
        ],
    );
    // Carries the newest name of all and is not a capture.
    std::fs::create_dir(dir.path().join("wartui-2026-12-25-00-00-00.db")).unwrap();
    assert_eq!(newest(dir.path()).unwrap(), Some(dir.path().join("wartui-2026-09-18-14-30-41.db")));
}

#[test]
fn capture_finds_matching_filename_when_exporting_run() {
    let dir = tempfile::tempdir().unwrap();
    let written = dir.path().join(dated_path(at(2026, 9, 18, 14, 30, 7)));
    std::fs::File::create(&written).unwrap();
    assert_eq!(newest(dir.path()).unwrap(), Some(written));
}

#[test]
fn capture_returns_none_when_directory_has_no_captures() {
    let dir = tempfile::tempdir().unwrap();
    touch(dir.path(), &["out.csv"]);
    assert_eq!(newest(dir.path()).unwrap(), None);
}

#[test]
fn capture_derives_adjacent_csv_path_when_given_db_path() {
    let db = dated_path(at(2026, 9, 18, 14, 30, 7));
    assert_eq!(export_path(&db), Path::new("wartui-2026-09-18-14-30-07.csv"));
}

#[test]
fn capture_preserves_parent_directory_when_deriving_csv_path() {
    assert_eq!(export_path(Path::new("/cards/tonight.db")), Path::new("/cards/tonight.csv"));
}

#[test]
fn capture_exports_to_specified_csv_when_destination_path_is_given() {
    // Which `export` refuses rather than acting on; see its `is_the_capture`.
    assert_eq!(export_path(Path::new("tonight.csv")), Path::new("tonight.csv"));
}

#[test]
fn capture_appends_csv_extension_when_input_path_lacks_extension() {
    assert_eq!(export_path(Path::new("tonight")), Path::new("tonight.csv"));
}

#[test]
fn capture_list_returns_newest_first_when_directory_holds_captures() {
    let dir = tempfile::tempdir().unwrap();
    touch(
        dir.path(),
        &[
            "wartui-2026-09-08-09-05-00.db",
            "wartui-2026-09-18-14-30-41.db",
            "wartui-2025-12-31-23-59-59.db",
            "wartui-2026-09-18-14-30-05.db",
        ],
    );
    let expected: Vec<_> = [
        "wartui-2026-09-18-14-30-41.db",
        "wartui-2026-09-18-14-30-05.db",
        "wartui-2026-09-08-09-05-00.db",
        "wartui-2025-12-31-23-59-59.db",
    ]
    .into_iter()
    .map(|name| dir.path().join(name))
    .collect();
    assert_eq!(list(dir.path()).unwrap(), expected);
}

#[test]
fn capture_list_leaves_out_other_files_when_directory_mixes_names() {
    let dir = tempfile::tempdir().unwrap();
    touch(
        dir.path(),
        &[
            "wartui-2026-09-18-14-30-05.db",
            "tonight.db",
            "wartui-notes.db",
            "wartui-2026-9-8-9-5-0.db",
            "wartui-2026-12-24-00-00.db",
            "wartui-2026-09-18-14-30-05.csv",
        ],
    );
    std::fs::create_dir(dir.path().join("wartui-2026-12-25-00-00-00.db")).unwrap();
    assert_eq!(list(dir.path()).unwrap(), [dir.path().join("wartui-2026-09-18-14-30-05.db")]);
}

#[test]
fn capture_list_returns_empty_when_directory_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    assert!(list(dir.path()).unwrap().is_empty());
}

#[test]
fn capture_reads_start_from_name_when_dated_path_wrote_it() {
    let written = at(2026, 12, 5, 14, 30, 7);
    assert_eq!(started(&Path::new("/root/loot").join(dated_path(written))), Some(written));
    assert_eq!(started(Path::new("wartui-2026-9-8-14-30-07.db")), None);
    assert_eq!(started(Path::new("tonight.db")), None);
}
