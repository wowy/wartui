//! An export spawned on its own thread, and the page it sends.

use std::time::Duration;

use tokio::sync::mpsc::unbounded_channel;
use wartui_app::upload::testing::{EPOCH_MS, dated_capture, sighting};
use wartui_pager::captures::spawn_export;
use wartui_pager::ui::{Page, PageStage, Tone};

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
