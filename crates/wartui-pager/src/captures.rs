//! The Captures screen's reads and exports. The rules for listing, exporting and deleting the
//! loot's captures are `wartui_app::capture`'s.
//!
//! **A read of the captures runs on a thread of its own** ([`spawn_read`]), which sends its list to
//! the loop with the ticket it was asked under. It costs about 15 ms a capture on the Pager, about a
//! second for 60, and a loop that waited on it would read no buttons and draw nothing meanwhile.
//! The ticket lets `crate::ui::UiState::captures_read` drop a read the operator has left behind. A
//! panic in the read still sends a result, so the reading screen always ends.
//!
//! **An export runs on a thread of its own** ([`spawn_export`]), which sends its page to the loop,
//! so a large capture's seconds of writing never hold the loop's stop signal or its buttons. The
//! Exporting page takes the buttons until that page arrives, so a second export cannot start
//! beside it. A panic in the export still sends a page, so the Exporting page always ends.

use std::panic::AssertUnwindSafe;
use std::path::PathBuf;

use tokio::sync::mpsc::UnboundedSender;

use wartui_app::capture::{CaptureRow, export, rows};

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

/// A read of the captures: its ticket, and the list or why it could not be read, as the operator
/// reads it.
pub type Read = (u64, Result<Vec<CaptureRow>, String>);

/// Read the captures in `dir` as `wartui_app::capture::rows` does, on a thread of its own, and send
/// the list, or [`wording::CAPTURES_UNREAD`] with the error logged, on `tx` under `ticket`.
pub fn spawn_read(dir: PathBuf, ticket: u64, tx: UnboundedSender<Read>) {
    std::thread::spawn(move || {
        let read = std::panic::catch_unwind(AssertUnwindSafe(|| rows(&dir)));
        let said = match read {
            Ok(Ok(list)) => Ok(list),
            Ok(Err(error)) => {
                // The OS's words on the loot directory: no key and no SSID.
                tracing::warn!(dir = %dir.display(), %error, "reading the captures");
                Err(wording::CAPTURES_UNREAD.to_owned())
            }
            Err(_) => {
                tracing::error!(dir = %dir.display(), "reading the captures: the read panicked");
                Err(wording::CAPTURES_UNREAD.to_owned())
            }
        };
        // Closed only as the loop ends, when no screen is left to tell.
        let _ = tx.send((ticket, said));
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
