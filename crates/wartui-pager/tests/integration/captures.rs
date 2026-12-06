//! The loot directory's capture rows, the WiGLE CSV export beside a capture, and deletes.

use std::time::Duration;
use wartui_app::export::ExportError;
use wartui_app::upload::testing::{EPOCH_MS, sighting};
use wartui_core::store::{Connection, UploadRecord, UploadSite, open_readwrite, record_upload};

use tokio::sync::mpsc::unbounded_channel;
use wartui_pager::captures::{Uploads, delete, export, rows, spawn_export};
use wartui_pager::ui::{Exports, Page, PageStage, Tone};

use crate::common::dated_capture;

fn two_sightings() -> Vec<wartui_core::record::Record> {
    vec![
        sighting([2, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
        sighting([2, 0, 0, 0, 0, 2], EPOCH_MS + 1_000, Some(37.0)),
    ]
}

#[test]
fn captures_lists_newest_first_with_size_when_dir_holds_two() {
    let tmp = tempfile::tempdir().unwrap();
    let older = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    let newer = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_sightings(), false);
    let listed = rows(tmp.path()).unwrap();
    assert_eq!(listed.iter().map(|row| &row.path).collect::<Vec<_>>(), [&newer, &older]);
    for row in &listed {
        assert!(row.bytes > 0);
        assert_eq!(row.uploads, Uploads::Read { wdgwars: None, wigle: None });
    }
}

#[test]
fn captures_counts_wal_in_size_when_capture_has_one() {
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
fn captures_lists_nothing_when_dir_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(rows(&tmp.path().join("absent")).unwrap(), vec![]);
}

#[test]
fn captures_shows_last_upload_when_site_recorded_one() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    record_upload(&open_readwrite(&db).unwrap(), UploadSite::Wigle, 2, EPOCH_MS, "tx-1", 2)
        .unwrap();
    let listed = rows(tmp.path()).unwrap();
    let record = UploadRecord { job: "tx-1".into(), uploaded_at_ms: EPOCH_MS, rows: 2 };
    assert_eq!(listed[0].uploads, Uploads::Read { wdgwars: None, wigle: Some(record) });
}

#[test]
fn captures_marks_row_unreadable_when_schema_differs() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    Connection::open(&db).unwrap().pragma_update(None, "user_version", 9999).unwrap();
    let listed = rows(tmp.path()).unwrap();
    assert_eq!(listed[0].uploads, Uploads::Unreadable);
}

#[test]
fn export_writes_gzipped_csv_beside_capture_when_picked() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    let done = export(&db, &[]).unwrap();
    let file = tmp.path().join("wartui-2026-05-01-18-00-00.csv.gz");
    assert_eq!(done.files, std::slice::from_ref(&file));
    assert!(file.is_file());
    assert_eq!(done.summary.rows, 2);
}

#[test]
fn export_reads_already_exported_when_csv_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    export(&db, &[]).unwrap();
    assert!(matches!(export(&db, &[]), Err(ExportError::Exists(_))));
}

/// The page a spawned export sends, waiting up to ten seconds.
fn exported_page(db: &std::path::Path) -> Page {
    let (tx, mut rx) = unbounded_channel();
    spawn_export(db.to_path_buf(), Vec::new(), tx);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(page) = rx.try_recv() {
            return page;
        }
        assert!(std::time::Instant::now() < deadline, "the export never reported");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn export_sends_page_when_spawned_export_ends() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    let page = exported_page(&db);
    assert_eq!((page.title.as_str(), page.stage), ("Exported", PageStage::Ended));
    assert_eq!(page.lines[0], ("2 sightings  2 deduped".to_owned(), Tone::Ok));

    let again = exported_page(&db);
    assert_eq!(again.title, "Not exported");
    assert_eq!(again.lines, [("already exported".to_owned(), Tone::Fault)]);
}

/// A loot of two captures, each with its `-wal` and `-shm`: the first exported whole, the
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
fn left(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn dbs(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    ["wartui-2026-05-02-18-00-00.db", "wartui-2026-05-01-18-00-00.db"]
        .map(|name| dir.join(name))
        .to_vec()
}

#[test]
fn delete_removes_dbs_and_their_wal_and_shm_when_exports_stay() {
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
fn delete_removes_every_export_when_all_are_asked() {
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
fn delete_leaves_upload_dir_and_other_files_when_dbs_and_exports_go() {
    let tmp = loot();
    let deleted = delete(tmp.path(), &dbs(tmp.path()), &Exports::All);
    assert_eq!((deleted.captures, deleted.exports), (2, 4));
    assert_eq!(left(tmp.path()), ["notes.txt", "wartui-2026-05-01-18-00-00.12345.upload"]);
    let upload = tmp.path().join("wartui-2026-05-01-18-00-00.12345.upload");
    assert_eq!(left(&upload), ["wartui-2026-05-01-18-00-00.wigle.csv.gz"]);
}

#[test]
fn delete_removes_only_listed_export_when_one_capture_takes_its_own() {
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
fn delete_counts_no_failure_when_wal_and_shm_are_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("wartui-2026-05-01-18-00-00.db");
    std::fs::write(&db, b"x").unwrap();
    let deleted = delete(tmp.path(), &[db], &Exports::None);
    assert_eq!(deleted.captures, 1);
    assert!(deleted.failures.is_empty(), "{:?}", deleted.failures);
}

#[test]
fn delete_reports_failure_when_db_is_missing() {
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
    assert!(std::path::Path::new(&wal).exists());
}

#[test]
fn delete_keeps_capture_export_when_its_db_stays() {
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
fn delete_removes_nothing_when_loot_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let deleted = delete(&tmp.path().join("absent"), &[], &Exports::All);
    assert_eq!((deleted.captures, deleted.exports), (0, 0));
    assert!(deleted.failures.is_empty(), "{:?}", deleted.failures);
}

#[test]
fn captures_lists_exports_when_capture_was_exported() {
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
