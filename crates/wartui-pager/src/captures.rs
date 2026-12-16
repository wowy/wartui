//! A capture's export, run for the Captures screen. The rules for listing, exporting and deleting
//! the loot's captures are `wartui_app::capture`'s.
//!
//! **An export runs on a thread of its own** ([`spawn_export`]), which sends its page to the loop,
//! so a large capture's seconds of writing never hold the loop's stop signal or its buttons. The
//! Exporting page takes the buttons until that page arrives, so a second export cannot start
//! beside it. A panic in the export still sends a page, so the Exporting page always ends.

use std::panic::AssertUnwindSafe;
use std::path::PathBuf;

use tokio::sync::mpsc::UnboundedSender;

use wartui_app::capture::export;

use crate::ui::{Page, PageStage, Tone};
use crate::wording;

/// Export the capture at `db` as `wartui_app::capture::export` does, on a thread of its own, and
/// send the page that says how it went on `tx`.
pub fn spawn_export(db: PathBuf, excluded_ssids: Vec<String>, tx: UnboundedSender<Page>) {
    std::thread::spawn(move || {
        let exported = std::panic::catch_unwind(AssertUnwindSafe(|| {
            export(&db, &excluded_ssids, env!("CARGO_PKG_VERSION"))
        }));
        let page = match exported {
            Ok(Ok(done)) => ended(wording::EXPORTED_TITLE, wording::exported(&done)),
            Ok(Err(error)) => {
                // An export's error is SQLite's or the OS's: it holds no key and no SSID.
                let chain = wording::chain(&error);
                tracing::warn!(db = %db.display(), error = chain, "the export failed");
                not_exported(wording::export_failed(&error))
            }
            Err(_) => not_exported(wording::EXPORT_STOPPED.to_owned()),
        };
        let _ = tx.send(page);
    });
}

/// The page of an export that wrote nothing, saying `why`.
#[must_use]
pub fn not_exported(why: String) -> Page {
    ended(wording::NOT_EXPORTED_TITLE, vec![(why, Tone::Fault)])
}

fn ended(title: &str, lines: Vec<(String, Tone)>) -> Page {
    Page { title: title.to_owned(), lines, stage: PageStage::Ended }
}
