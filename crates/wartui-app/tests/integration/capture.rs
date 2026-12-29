use std::path::{Path, PathBuf};

use jiff::civil::{DateTime, date};
use wartui_app::capture::{
    Exports, Uploads, dated_path, delete, export, export_into, export_path, exports, exports_of,
    list, newest, rows, started,
};
use wartui_app::export::ExportError;
use wartui_app::upload::testing::{EPOCH_MS, dated_capture, sighting};
use wartui_core::record::Record;
use wartui_core::store::{Connection, UploadRecord, UploadSite, open_readwrite, record_upload};

fn at(year: i16, month: i8, day: i8, hour: i8, minute: i8, second: i8) -> DateTime {
    date(year, month, day).at(hour, minute, second, 0)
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
            // Second 60, which the clock a run is named from never reads.
            "wartui-2026-12-24-23-59-60.db",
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
    assert_eq!(export_path(&db), Path::new("wartui-2026-09-18-14-30-07.csv.gz"));
}

#[test]
fn capture_preserves_parent_directory_when_deriving_csv_path() {
    assert_eq!(export_path(Path::new("/cards/tonight.db")), Path::new("/cards/tonight.csv.gz"));
}

#[test]
fn capture_derives_csv_gz_path_when_capture_is_named_csv() {
    assert_eq!(export_path(Path::new("tonight.csv")), Path::new("tonight.csv.gz"));
}

#[test]
fn capture_appends_csv_extension_when_input_path_lacks_extension() {
    assert_eq!(export_path(Path::new("tonight")), Path::new("tonight.csv.gz"));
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

/// A loot directory of two captures, one exported whole and one split, an export whose capture
/// is gone, and files and a directory that are not exports.
fn exported_loot(dir: &Path) {
    touch(
        dir,
        &[
            "wartui-2026-09-18-14-30-05.db",
            "wartui-2026-09-18-14-30-05.csv.gz",
            "wartui-2026-09-19-10-00-00.db",
            "wartui-2026-09-19-10-00-00-1.csv.gz",
            "wartui-2026-09-19-10-00-00-2.csv.gz",
            // Its capture was deleted.
            "wartui-2026-09-01-08-00-00.csv.gz",
            "tonight.csv.gz",
            "wartui-2026-09-18-14-30-05.csv.gz.99999-0.part",
        ],
    );
    std::fs::create_dir(dir.join("wartui-2026-09-20-00-00-00.csv.gz")).unwrap();
    std::fs::create_dir(dir.join("wartui-2026-09-18-14-30-05.12345.upload")).unwrap();
}

#[test]
fn capture_exports_lists_every_export_when_directory_mixes_names() {
    let dir = tempfile::tempdir().unwrap();
    exported_loot(dir.path());
    let names: Vec<_> = exports(dir.path())
        .unwrap()
        .into_iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "wartui-2026-09-01-08-00-00.csv.gz",
            "wartui-2026-09-18-14-30-05.csv.gz",
            "wartui-2026-09-19-10-00-00-1.csv.gz",
            "wartui-2026-09-19-10-00-00-2.csv.gz",
        ]
    );
}

#[test]
fn capture_exports_of_lists_only_own_exports_when_others_are_beside() {
    let dir = tempfile::tempdir().unwrap();
    exported_loot(dir.path());
    let all = exports(dir.path()).unwrap();
    let single = dir.path().join("wartui-2026-09-18-14-30-05.db");
    assert_eq!(exports_of(&single, &all), [dir.path().join("wartui-2026-09-18-14-30-05.csv.gz")]);
    let split = dir.path().join("wartui-2026-09-19-10-00-00.db");
    assert_eq!(
        exports_of(&split, &all),
        [
            dir.path().join("wartui-2026-09-19-10-00-00-1.csv.gz"),
            dir.path().join("wartui-2026-09-19-10-00-00-2.csv.gz"),
        ]
    );
}

#[test]
fn capture_exports_of_finds_none_when_capture_was_never_exported() {
    let dir = tempfile::tempdir().unwrap();
    exported_loot(dir.path());
    touch(dir.path(), &["wartui-2026-09-21-00-00-00.db"]);
    let all = exports(dir.path()).unwrap();
    assert!(exports_of(&dir.path().join("wartui-2026-09-21-00-00-00.db"), &all).is_empty());
    assert!(exports_of(&dir.path().join("tonight.db"), &all).is_empty());
    assert!(exports_of(&dir.path().join("wartui-2026-09-18-14-30-05.db"), &[]).is_empty());
}

#[test]
fn capture_exports_of_names_exports_beside_capture_when_given_in_any_order() {
    // It reads nothing: the names given are matched as they come.
    let given = [
        PathBuf::from("wartui-2026-09-19-10-00-00-2.csv.gz"),
        PathBuf::from("wartui-2026-09-18-14-30-05.csv.gz"),
        PathBuf::from("wartui-2026-09-19-10-00-00-1.csv.gz"),
    ];
    let db = Path::new("/absent/wartui-2026-09-19-10-00-00.db");
    assert_eq!(
        exports_of(db, &given),
        [
            Path::new("/absent/wartui-2026-09-19-10-00-00-2.csv.gz"),
            Path::new("/absent/wartui-2026-09-19-10-00-00-1.csv.gz"),
        ]
    );
}

fn two_sightings() -> Vec<Record> {
    vec![
        sighting([2, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
        sighting([2, 0, 0, 0, 0, 2], EPOCH_MS + 1_000, Some(37.0)),
    ]
}

/// Never uploaded, and not test data.
const FRESH: Uploads = Uploads::Read { wdgwars: None, wigle: None, test_data: false };

#[test]
fn capture_rows_lists_newest_first_with_size_when_dir_holds_two() {
    let tmp = tempfile::tempdir().unwrap();
    let older = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    let newer = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_sightings(), false);
    let listed = rows(tmp.path()).unwrap();
    assert_eq!(listed.iter().map(|row| &row.path).collect::<Vec<_>>(), [&newer, &older]);
    for row in &listed {
        assert!(row.bytes > 0);
        assert_eq!(row.uploads, FRESH);
    }
}

#[test]
fn capture_rows_gives_start_time_when_name_is_dated() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-07", two_sightings(), false);
    let listed = rows(tmp.path()).unwrap();
    assert_eq!((&listed[0].path, listed[0].started), (&db, at(2026, 5, 1, 18, 0, 7)));
}

#[test]
fn capture_rows_marks_test_data_when_capture_was_simulated() {
    let tmp = tempfile::tempdir().unwrap();
    let simulated = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_sightings(), true);
    let real = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    let flags: Vec<_> = rows(tmp.path())
        .unwrap()
        .into_iter()
        .map(|row| {
            let Uploads::Read { test_data, .. } = row.uploads else { panic!("{row:?}") };
            (row.path, test_data)
        })
        .collect();
    assert_eq!(flags, [(simulated, true), (real, false)]);
}

#[test]
fn capture_rows_counts_wal_in_size_when_capture_has_one() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    let db_bytes = std::fs::metadata(&db).unwrap().len();
    // A capture killed mid-drive: its rows still in the WAL. The `-shm` is not counted.
    let beside = |suffix: &str| {
        let mut path = db.clone().into_os_string();
        path.push(suffix);
        path
    };
    std::fs::write(beside("-wal"), vec![0; 12_345]).unwrap();
    std::fs::write(beside("-shm"), vec![0; 32_768]).unwrap();
    assert_eq!(rows(tmp.path()).unwrap()[0].bytes, db_bytes + 12_345);
}

#[test]
fn capture_rows_lists_nothing_when_dir_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(rows(&tmp.path().join("absent")).unwrap(), vec![]);
}

#[test]
fn capture_rows_shows_last_upload_when_site_recorded_one() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    record_upload(&open_readwrite(&db).unwrap(), UploadSite::Wigle, EPOCH_MS, "tx-1", 2).unwrap();
    let listed = rows(tmp.path()).unwrap();
    let record = UploadRecord { jobs: "tx-1".into(), uploaded_at_ms: EPOCH_MS, rows: 2 };
    assert_eq!(
        listed[0].uploads,
        Uploads::Read { wdgwars: None, wigle: Some(record), test_data: false }
    );
}

#[test]
fn capture_rows_marks_row_unreadable_when_schema_differs() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    Connection::open(&db).unwrap().pragma_update(None, "user_version", 9999).unwrap();
    let listed = rows(tmp.path()).unwrap();
    assert_eq!(listed[0].uploads, Uploads::Unreadable);
}

#[test]
fn capture_rows_lists_exports_when_capture_was_exported() {
    let tmp = loot();
    std::fs::write(tmp.path().join("wartui-2026-05-03-18-00-00.db"), b"x").unwrap();
    let listed = rows(tmp.path()).unwrap();
    let exports: Vec<Vec<String>> = listed
        .iter()
        .map(|row| {
            row.exports
                .iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        })
        .collect();
    assert_eq!(
        exports,
        [
            vec![],
            vec!["wartui-2026-05-02-18-00-00-1.csv.gz", "wartui-2026-05-02-18-00-00-2.csv.gz"],
            vec!["wartui-2026-05-01-18-00-00.csv.gz"],
        ]
    );
    for row in &listed {
        assert!(row.exports.iter().all(|path| path.parent() == Some(tmp.path())), "{row:?}");
    }
}

#[test]
fn capture_export_writes_gzipped_csv_beside_capture_when_picked() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    let done = export(&db, &[], "test").unwrap();
    let file = tmp.path().join("wartui-2026-05-01-18-00-00.csv.gz");
    assert_eq!(done.files, std::slice::from_ref(&file));
    assert!(file.is_file());
    assert_eq!(done.summary.rows, 2);
}

#[test]
fn capture_export_leaves_capture_directory_alone_when_given_another() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    let out = tempfile::tempdir().unwrap();
    let done = export_into(&db, out.path(), &[], "test").unwrap();
    // The name it has beside the capture, in the directory given.
    let file = out.path().join("wartui-2026-05-01-18-00-00.csv.gz");
    assert_eq!(done.files, std::slice::from_ref(&file));
    assert_eq!(done.summary.rows, 2);
    assert_eq!(exports(tmp.path()).unwrap(), Vec::<PathBuf>::new());
    // The same rows as an export beside it.
    let beside = export(&db, &[], "test").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), std::fs::read(&beside.files[0]).unwrap());
}

#[test]
fn capture_export_reads_already_exported_when_csv_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    export(&db, &[], "test").unwrap();
    assert!(matches!(export(&db, &[], "test"), Err(ExportError::Exists(_))));
}

/// A directory of two captures, each with its `-wal` and `-shm`: the first exported whole, the
/// second split. Beside them, an export whose capture is gone, an upload's directory and an
/// unrelated file.
fn loot() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    for name in [
        "wartui-2026-05-01-18-00-00.db",
        "wartui-2026-05-01-18-00-00.db-wal",
        "wartui-2026-05-01-18-00-00.db-shm",
        "wartui-2026-05-01-18-00-00.csv.gz",
        "wartui-2026-05-02-18-00-00.db",
        "wartui-2026-05-02-18-00-00.db-wal",
        "wartui-2026-05-02-18-00-00.db-shm",
        "wartui-2026-05-02-18-00-00-1.csv.gz",
        "wartui-2026-05-02-18-00-00-2.csv.gz",
        "wartui-2026-04-30-18-00-00.csv.gz",
        "notes.txt",
    ] {
        std::fs::write(tmp.path().join(name), b"x").unwrap();
    }
    let upload = tmp.path().join("wartui-2026-05-01-18-00-00.12345.upload");
    std::fs::create_dir(&upload).unwrap();
    std::fs::write(upload.join("wartui-2026-05-01-18-00-00.wigle.csv.gz"), b"x").unwrap();
    tmp
}

/// The names left in `dir`, sorted.
fn left(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn dbs(dir: &Path) -> Vec<PathBuf> {
    ["wartui-2026-05-02-18-00-00.db", "wartui-2026-05-01-18-00-00.db"]
        .map(|name| dir.join(name))
        .to_vec()
}

#[test]
fn capture_delete_removes_dbs_and_their_wal_and_shm_when_exports_stay() {
    let tmp = loot();
    let deleted = delete(tmp.path(), &dbs(tmp.path()), &Exports::None);
    assert_eq!((deleted.captures, deleted.exports), (2, 0));
    assert!(deleted.failures.is_empty(), "{:?}", deleted.failures);
    assert_eq!(
        left(tmp.path()),
        [
            "notes.txt",
            "wartui-2026-04-30-18-00-00.csv.gz",
            "wartui-2026-05-01-18-00-00.12345.upload",
            "wartui-2026-05-01-18-00-00.csv.gz",
            "wartui-2026-05-02-18-00-00-1.csv.gz",
            "wartui-2026-05-02-18-00-00-2.csv.gz",
        ]
    );
}

#[test]
fn capture_delete_removes_every_export_when_all_are_asked() {
    let tmp = loot();
    let deleted = delete(tmp.path(), &[], &Exports::All);
    // The one whose capture is gone too.
    assert_eq!((deleted.captures, deleted.exports), (0, 4));
    assert!(deleted.failures.is_empty(), "{:?}", deleted.failures);
    assert_eq!(
        left(tmp.path()),
        [
            "notes.txt",
            "wartui-2026-05-01-18-00-00.12345.upload",
            "wartui-2026-05-01-18-00-00.db",
            "wartui-2026-05-01-18-00-00.db-shm",
            "wartui-2026-05-01-18-00-00.db-wal",
            "wartui-2026-05-02-18-00-00.db",
            "wartui-2026-05-02-18-00-00.db-shm",
            "wartui-2026-05-02-18-00-00.db-wal",
        ]
    );
}

#[test]
fn capture_delete_leaves_upload_dir_and_other_files_when_dbs_and_exports_go() {
    let tmp = loot();
    let deleted = delete(tmp.path(), &dbs(tmp.path()), &Exports::All);
    assert_eq!((deleted.captures, deleted.exports), (2, 4));
    assert_eq!(left(tmp.path()), ["notes.txt", "wartui-2026-05-01-18-00-00.12345.upload"]);
    let upload = tmp.path().join("wartui-2026-05-01-18-00-00.12345.upload");
    assert_eq!(left(&upload), ["wartui-2026-05-01-18-00-00.wigle.csv.gz"]);
}

#[test]
fn capture_delete_removes_only_listed_export_when_one_capture_takes_its_own() {
    let tmp = loot();
    let db = tmp.path().join("wartui-2026-05-02-18-00-00.db");
    let own = rows(tmp.path()).unwrap().into_iter().find(|row| row.path == db).unwrap().exports;
    let deleted = delete(tmp.path(), &[db], &Exports::These(own));
    assert_eq!((deleted.captures, deleted.exports), (1, 2));
    let names = left(tmp.path());
    assert!(names.contains(&"wartui-2026-05-01-18-00-00.csv.gz".to_owned()), "{names:?}");
    assert!(names.contains(&"wartui-2026-04-30-18-00-00.csv.gz".to_owned()), "{names:?}");
    assert!(!names.iter().any(|name| name.starts_with("wartui-2026-05-02")), "{names:?}");
}

#[test]
fn capture_delete_counts_no_failure_when_wal_and_shm_are_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("wartui-2026-05-01-18-00-00.db");
    std::fs::write(&db, b"x").unwrap();
    let deleted = delete(tmp.path(), &[db], &Exports::None);
    assert_eq!(deleted.captures, 1);
    assert!(deleted.failures.is_empty(), "{:?}", deleted.failures);
}

#[test]
fn capture_delete_reports_failure_when_db_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("wartui-2026-05-01-18-00-00.db");
    // Its WAL stays: a capture whose `.db` was not removed keeps its rows.
    let mut wal = db.clone().into_os_string();
    wal.push("-wal");
    std::fs::write(&wal, b"x").unwrap();
    let deleted = delete(tmp.path(), std::slice::from_ref(&db), &Exports::None);
    assert_eq!(deleted.captures, 0);
    assert_eq!(deleted.failures.len(), 1);
    assert_eq!(deleted.failures[0].0, db);
    assert!(Path::new(&wal).exists());
}

#[test]
fn capture_delete_keeps_capture_export_when_its_db_stays() {
    let tmp = tempfile::tempdir().unwrap();
    // A missing `.db` fails like one that could not be removed.
    let db = tmp.path().join("wartui-2026-05-01-18-00-00.db");
    let export = tmp.path().join("wartui-2026-05-01-18-00-00.csv.gz");
    std::fs::write(&export, b"x").unwrap();
    let deleted =
        delete(tmp.path(), std::slice::from_ref(&db), &Exports::These(vec![export.clone()]));
    assert_eq!((deleted.captures, deleted.exports), (0, 0));
    assert_eq!(deleted.failures.len(), 1);
    assert_eq!(deleted.failures[0].0, db);
    assert!(export.exists());
}

#[test]
fn capture_delete_removes_nothing_when_dir_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let deleted = delete(&tmp.path().join("absent"), &[], &Exports::All);
    assert_eq!((deleted.captures, deleted.exports), (0, 0));
    assert!(deleted.failures.is_empty(), "{:?}", deleted.failures);
}
