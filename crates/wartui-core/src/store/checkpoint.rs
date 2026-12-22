//! Copying the WAL back into the database file: from a thread beside a running capture, and once,
//! by [`fold_wal`], for a file about to leave this machine.
//!
//! Both read the same answer from SQLite. A checkpoint that could not finish is no error to it, so
//! a pass counts as caught up only when it was not busy and copied every frame.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use portable_atomic::{AtomicU64, Ordering};
use rusqlite::{Connection, OpenFlags};

#[cfg(doc)]
use super::{StoreConfig, open_readwrite};
use super::{StoreError, open_writable};

/// When the WAL is copied back into the database file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Checkpoint {
    /// SQLite's own, inside whichever commit takes the WAL past its limit
    /// ([`StoreConfig::wal_autocheckpoint_pages`]), so that commit waits for the card.
    #[default]
    Inline,
    /// A thread of its own with a connection of its own, so the writer does not wait.
    ///
    /// Woken by each commit, at most once every `every`, it copies the WAL back with a `PASSIVE`
    /// checkpoint that runs beside the writer. Timing matters: SQLite rewinds the WAL only when a
    /// writer starts a transaction and finds every frame copied. A pass that finishes before the
    /// next commit keeps the WAL one commit long. On a timer, passes straddle commits, never catch
    /// up, and the WAL only grows (`docs/store-io-findings.md`). If commits still outpace the card,
    /// the file grows anyway. Past `truncate_at` bytes, once a pass has caught up so nothing is
    /// left to copy under the writer's lock, a `TRUNCATE` rewinds it.
    Background {
        /// The least time between passes. Zero is a pass after every commit.
        every: Duration,
        /// The WAL file size in bytes past which to truncate it.
        truncate_at: u64,
    },
}

/// What the background checkpointer did. Empty under [`Checkpoint::Inline`], whose checkpoints sit
/// inside commit timings.
#[derive(Debug, Clone, Default)]
pub struct CheckpointReport {
    /// Every passive pass, in order.
    pub passes: Vec<CheckpointPass>,
    /// Every truncating checkpoint, in order.
    pub truncations: Vec<CheckpointPass>,
}

/// One checkpoint.
#[derive(Debug, Clone, Copy)]
pub struct CheckpointPass {
    /// When it returned, so a benchmark can leave out its warm-up.
    pub finished_at: Instant,
    /// How long it took.
    pub took: Duration,
    /// Frames in the WAL when it ran.
    pub frames: i64,
    /// Frames it had copied into the database file when it returned.
    pub copied: i64,
    /// Whether SQLite said it could not finish, for want of a lock.
    pub busy: bool,
}

/// Copy the WAL beside the database at `path` into the file and truncate it, so the one file holds
/// every row. A capture a killed process left keeps its last rows in its `-wal`, and a file shared
/// alone would lose them. Never creates the file.
///
/// It opens as [`open_readwrite`] does but checks no schema version: a share carries a capture
/// whole, whichever build wrote it, and the checkpoint reads no table.
///
/// The file's header is read first, read-only. A read-write connection to a file SQLite cannot
/// read as a database deletes the `-wal` beside it as it closes, and a caller that cannot fold the
/// WAL in still has the `-wal` to keep.
///
/// # Errors
/// [`StoreError::Sqlite`] when the file cannot be opened or is not SQLite,
/// [`StoreError::ReadOnly`] when it cannot be written, and [`StoreError::Unfolded`] when the pass
/// was busy or left frames uncopied.
pub fn fold_wal(path: &Path) -> Result<(), StoreError> {
    let probe = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    probe.query_row("PRAGMA schema_version", [], |_| Ok(()))?;
    drop(probe);
    let conn = open_writable(path)?;
    let CheckpointPass { busy, frames, copied, .. } = checkpoint(&conn, "TRUNCATE")?;
    if busy || copied < frames {
        return Err(StoreError::Unfolded { busy, frames, copied });
    }
    Ok(())
}

/// The background checkpointer's loop, woken by commits until the writer is gone. It always makes
/// one last pass, so a stopped store leaves no WAL for the next open to replay.
pub(super) fn checkpointer(
    conn: &Connection,
    wal: &Path,
    woken: &Receiver<()>,
    every: Duration,
    truncate_at: u64,
    caught_up_count: &AtomicU64,
) -> CheckpointReport {
    let mut report = CheckpointReport::default();
    let mut last_pass: Option<Instant> = None;
    // Too soon after the last pass, but still owed one, or the last commit before the fleet goes
    // quiet sits uncopied and unsynced, since the writer's own checkpoint is off.
    let mut owed = false;
    loop {
        let stopping = if owed {
            // A commit may wake it early again. The wait resumes for what is left.
            let left =
                last_pass.map_or(Duration::ZERO, |last| every.saturating_sub(last.elapsed()));
            matches!(woken.recv_timeout(left), Err(RecvTimeoutError::Disconnected))
        } else {
            woken.recv().is_err()
        };
        // Put off: a pass straight after the last would copy almost nothing and sync again for it.
        if !stopping && last_pass.is_some_and(|last| last.elapsed() < every) {
            owed = true;
            continue;
        }
        owed = false;
        last_pass = Some(Instant::now());
        let caught_up = match checkpoint(conn, "PASSIVE") {
            Ok(pass) => {
                let caught_up = !pass.busy && pass.copied >= pass.frames;
                report.passes.push(pass);
                caught_up
            }
            Err(e) => {
                tracing::warn!("a background checkpoint failed: {e}");
                false
            }
        };
        if caught_up {
            caught_up_count.fetch_add(1, Ordering::Relaxed);
        }
        // Only once a pass caught up, so the truncation holds the writer's lock only to rewind.
        if caught_up && std::fs::metadata(wal).is_ok_and(|m| m.len() > truncate_at) {
            match checkpoint(conn, "TRUNCATE") {
                Ok(pass) => report.truncations.push(pass),
                Err(e) => tracing::warn!("truncating the WAL failed: {e}"),
            }
        }
        if stopping {
            return report;
        }
    }
}

/// Run one checkpoint in `mode` and say what it did.
fn checkpoint(conn: &Connection, mode: &str) -> Result<CheckpointPass, rusqlite::Error> {
    let started = Instant::now();
    let (busy, frames, copied) =
        conn.query_row(&format!("PRAGMA wal_checkpoint({mode})"), [], |r| {
            Ok((r.get::<_, i64>(0)? != 0, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
        })?;
    let finished_at = Instant::now();
    Ok(CheckpointPass { finished_at, took: finished_at - started, frames, copied, busy })
}

/// SQLite's WAL for a database: the name with `-wal` on the end, not an extension.
pub(super) fn wal_path(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}
