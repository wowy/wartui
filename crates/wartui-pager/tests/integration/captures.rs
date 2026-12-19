//! An export and a read of the captures spawned on their own threads, and what each sends.

use std::time::Duration;

use tokio::sync::mpsc::unbounded_channel;
use wartui_app::upload::testing::{EPOCH_MS, dated_capture, sighting};
use wartui_pager::captures::{Read, spawn_export, spawn_read};
use wartui_pager::ui::{Page, PageStage, Tone};
use wartui_pager::wording;

use crate::common::POISON;

fn two_sightings() -> Vec<wartui_core::record::Record> {
    vec![
        sighting([2, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
        sighting([2, 0, 0, 0, 0, 2], EPOCH_MS + 1_000, Some(37.0)),
    ]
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

/// What a read of `dir` spawned under `ticket` sends, waiting up to ten seconds.
fn read_of(dir: &std::path::Path, ticket: u64) -> Read {
    let (tx, mut rx) = unbounded_channel();
    spawn_read(dir.to_path_buf(), ticket, tx);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(read) = rx.try_recv() {
            return read;
        }
        assert!(std::time::Instant::now() < deadline, "the read never reported");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn captures_read_sends_list_under_its_ticket_when_the_loot_is_read() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_sightings(), false);
    let (ticket, read) = read_of(tmp.path(), 7);
    assert_eq!(ticket, 7);
    let list = read.expect("the loot is readable");
    assert_eq!(list.iter().map(|row| row.path.clone()).collect::<Vec<_>>(), [db]);
}

#[test]
fn captures_read_says_captures_unread_alone_when_the_loot_fails_in_os_words() {
    // A file where the directory should be, named in a stack's words: the OS's error, and any
    // path it carries, stay out of the line.
    let tmp = tempfile::tempdir().unwrap();
    let loot = tmp.path().join(POISON);
    std::fs::write(&loot, b"").unwrap();
    let (ticket, read) = read_of(&loot, 3);
    assert_eq!(ticket, 3);
    let said = read.expect_err("a file is no loot");
    assert_eq!(said, wording::CAPTURES_UNREAD);
    assert!(!said.contains("GATT") && !said.contains("os error"), "{said}");
}
