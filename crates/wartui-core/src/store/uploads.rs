//! What a capture has sent to each site: its `upload` table.
//!
//! Apart from the writer because an upload is recorded beside a run or after it, over a connection
//! of the caller's own ([`open_readwrite`]). It never passes through the writer's queue, which may
//! drop a row: without its row, the next upload would send the same sightings again.

use rusqlite::{Connection, OptionalExtension, params};

#[cfg(doc)]
use super::{SCHEMA_VERSION, open_readwrite};

/// A site a capture is uploaded to. Each keeps its own cutoff, so an upload to one never reads as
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

/// An upload a site queued, as [`last_upload`] reads it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadRecord {
    /// The site's name for the upload: WDGWars' job number, or WiGLE's transaction id.
    pub job: String,
    /// When the site queued it, in unix milliseconds.
    pub uploaded_at_ms: i64,
    /// Rows the upload sent.
    pub rows: u64,
}

/// Record an upload `site` queued as `job`, covering observations through id `through_id`.
/// Returns the row's id, for [`mark_upload_queued`].
///
/// # Errors
/// If the insert fails.
pub fn record_upload(
    conn: &Connection,
    site: UploadSite,
    through_id: i64,
    uploaded_at_ms: i64,
    job: &str,
    rows: u64,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO upload (site, through_id, uploaded_at, job, rows) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![site.name(), through_id, uploaded_at_ms, job, rows as i64],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Record upload `id`'s result as `queued`: the site has taken the file.
///
/// # Errors
/// If the update fails.
pub fn mark_upload_queued(conn: &Connection, id: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE upload SET result = 'queued' WHERE id = ?1", [id])?;
    Ok(())
}

/// The newest upload to `site` that is not marked `failed`, if any.
///
/// This build writes no `failed`, but a capture of this [`SCHEMA_VERSION`] can hold one, for an
/// upload whose import the site reported failed. The site has none of its rows, so it is no cutoff.
///
/// # Errors
/// If the query fails.
pub fn last_upload(conn: &Connection, site: UploadSite) -> rusqlite::Result<Option<UploadRecord>> {
    conn.query_row(
        "SELECT job, uploaded_at, rows FROM upload WHERE site = ?1 AND result IS NOT 'failed' \
         ORDER BY id DESC LIMIT 1",
        [site.name()],
        |row| {
            Ok(UploadRecord {
                job: row.get(0)?,
                uploaded_at_ms: row.get(1)?,
                rows: row.get::<_, i64>(2)? as u64,
            })
        },
    )
    .optional()
}
