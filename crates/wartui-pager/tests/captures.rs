//! The loot directory's capture rows and the WiGLE CSV export beside a capture.

mod common;

use std::time::Duration;
use wartui_app::export::ExportError;
use wartui_app::upload::testing::{EPOCH_MS, sighting};
use wartui_core::store::{Connection, UploadRecord, UploadSite, open_readwrite, record_upload};

use tokio::sync::mpsc::unbounded_channel;
use wartui_pager::captures::{Uploads, export, rows, spawn_export};
use wartui_pager::ui::{Page, PageStage, Tone};

use common::dated_capture;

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
