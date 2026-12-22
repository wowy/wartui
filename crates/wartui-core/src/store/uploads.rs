//! What a capture has sent to each site: its `upload` table.
//!
//! Apart from the writer because an upload is recorded once the capture has ended, over a
//! connection of the caller's own ([`open_readwrite`]).
//!
//! A row is one upload of the whole capture, written once the site has queued every part of it. So
//! a row for a site means the site was handed the whole capture, and without one an upload sends
//! all of it: no row says how far an upload got.

use rusqlite::{Connection, OptionalExtension, params};

#[cfg(doc)]
use super::open_readwrite;

/// A site a capture is uploaded to. Each has its own records, so an upload to one never reads as
/// sent to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadSite {
    /// wdgwars.pl.
    Wdgwars,
    /// wigle.net.
    Wigle,
}

impl UploadSite {
    /// The text the capture stores in `upload.site`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Wdgwars => "wdgwars",
            Self::Wigle => "wigle",
        }
    }
}

/// An upload of the whole capture, as [`last_upload`] reads it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadRecord {
    /// The site's name for each part, in order, joined with `, `: WDGWars' job numbers, or WiGLE's
    /// transaction ids.
    pub jobs: String,
    /// When the site had queued every part, in unix milliseconds.
    pub uploaded_at_ms: i64,
    /// Rows the upload sent.
    pub rows: u64,
}

/// Record that `site` queued the whole capture as `jobs`, `rows` rows in all.
///
/// # Errors
/// If the insert fails.
pub fn record_upload(
    conn: &Connection,
    site: UploadSite,
    uploaded_at_ms: i64,
    jobs: &str,
    rows: u64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO upload (site, uploaded_at, jobs, rows) VALUES (?1, ?2, ?3, ?4)",
        params![site.name(), uploaded_at_ms, jobs, rows as i64],
    )?;
    Ok(())
}

/// The newest upload to `site`, if any.
///
/// # Errors
/// If the query fails.
pub fn last_upload(conn: &Connection, site: UploadSite) -> rusqlite::Result<Option<UploadRecord>> {
    conn.query_row(
        "SELECT jobs, uploaded_at, rows FROM upload WHERE site = ?1 ORDER BY id DESC LIMIT 1",
        [site.name()],
        |row| {
            Ok(UploadRecord {
                jobs: row.get(0)?,
                uploaded_at_ms: row.get(1)?,
                rows: row.get::<_, i64>(2)? as u64,
            })
        },
    )
    .optional()
}
