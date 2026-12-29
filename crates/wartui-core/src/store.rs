//! The observation store: SQLite, one writer thread, batched transactions.
//!
//! SQLite is the system of record and the WiGLE CSV an export from it. A CSV-only capture cannot be
//! re-exported after a decoder fix, queried mid-run, or asked which node saw a network.
//!
//! A sighting is filed by its source, a `source` row, and a node's also by the node-bus slot it
//! came from, since a node's frames carry their slot and only its heartbeat carries its MAC. Batch
//! gaps are filed by slot too. The `node` table pairs the two: one row per slot and the board
//! whose heartbeats came from it.
//!
//! A cell a host source heard is a `cell_observation` row. Its `id` and `observation.id` come from
//! one sequence, which the writer thread owns, so a range of ids covers both tables and an export
//! splits at one id (`docs/sources.md` § "In the store").
//!
//! One thread owns the connection: SQLite serializes writes anyway, so sharing one buys contention,
//! not throughput. Writes are batched to [`StoreConfig::batch_rows`] or
//! [`StoreConfig::batch_interval`], whichever comes first. A commit per row is an fsync per row, a
//! hundred inserts a second instead of a hundred thousand. The interval keeps a quiet fleet's rows
//! from sitting unwritten. The queue is bounded and drops rather than blocks, because a lost
//! observation is one row while a stalled engine misses everything. Drops are counted and shown.
//!
//! A batch that will not commit is lost whole, with no retry: behind a filling queue, retrying
//! would turn a full disk into a wedged capture. Its rows are counted apart from the queue's
//! drops, with what stopped them ([`WriteFailure`]), because the fixes differ: a full disk needs
//! room, and a full queue a faster card.
//!
//! A second thread with its own connection copies the WAL back into the file after each commit
//! ([`Checkpoint::Background`]), so no commit waits for the card. `docs/store-io-findings.md` has
//! the measurements behind the batching, the checkpoint and the lack of any index on sightings.
//!
//! A file holds one run. [`Store::create`] refuses a path that exists, so every export, analysis
//! and upload is about one file, with no run to pick. Each upload site has its own records
//! ([`UploadSite`]), since what one site holds says nothing about the other. An upload sends a
//! whole capture that has ended ([`is_running`]).
//!
//! Each status reply's Bluetooth host link is a `bridge_bluetooth` row beside its `bridge_status`
//! row, as its queues are `bridge_queue` rows: its counters are the C6's, which restart with the C6
//! while the P4's run on, and its central columns are null whenever no central is connected. A
//! capture over USB keeps it too, since a Bluetooth host waiting behind USB shows only there. The
//! link the host used is a `capture` column, written once at [`Store::create`]: a run picks its
//! link before it opens it, and keeps it. A capture with no device says so there, `none`, so a
//! reader does not take its missing bridge rows for a device that never answered.
//!
//! A node judged deaf on a channel is a `deaf_pair` row naming the tier that judged it, and what
//! came of asking it to calibrate again a `calibration` row (`engine/deaf.rs`). A review then tells
//! a verdict on a few frames from one on many, and whether the node was deaf again after. Every
//! node's answer to the bridge after a boot is a `calibration` row too. Whether
//! the run asks at all is `capture.recover_deaf`, written once at [`Store::create`]. Every bridge
//! answer to a power-cycle is a `power_cycle` row, which tells a restart the operator asked for
//! from a supply event.
//!
//! The version marker, [`SCHEMA_VERSION`], names a file's shape. [`check_version`] refuses any
//! other marker, because queries against another shape fail or misread. There is no migration to
//! offer, so the fix for a refused file is a new `--db` path.

mod checkpoint;
mod rows;
mod schema;
mod uploads;
mod writer;

use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::mpsc::Receiver;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use portable_atomic::{AtomicU8, AtomicU64, Ordering};
pub use rusqlite::Connection;
use rusqlite::{OpenFlags, OptionalExtension, params};
use wartui_proto::bus::BUS_VERSION;

pub use crate::engine::WriteFailure;
use crate::engine::{StopReason, StorePeaks, StoreStats};
use crate::record::{CaptureSettings, HostLink, Record};
pub use checkpoint::{Checkpoint, CheckpointPass, CheckpointReport, fold_wal};
use checkpoint::{checkpointer, wal_path};
use rows::settings_text;
pub(crate) use rows::{kind_name, parse_kind};
pub use schema::SCHEMA_VERSION;
use schema::{SCHEMA, check_version};
pub use uploads::{UploadRecord, UploadSite, last_upload, record_upload};
use writer::writer;

/// The `kv` key holding the count of rows lost to failed writes. Written at the close, and only
/// when there were any. A capture that was cut off, or whose disk was still full at the close, has
/// none whatever it lost.
pub(crate) const ROWS_WRITE_FAILED: &str = "capture.rows_write_failed";

/// The `kv` key holding the count of rows the full queue dropped, 0 included. Written with
/// [`ROWS_WRITE_FAILED`] and never without it: failed writes take `host_status` rows too, so only
/// the pair says what the capture lost in all. With no failed write, those rows say it.
pub(crate) const ROWS_QUEUE_DROPPED: &str = "capture.rows_queue_dropped";

/// The `kv` key holding why wartui ended the capture, an [`EndedBy::name`]. Written at the close, and
/// only when it did. Without it the reason is unknown: somebody stopped the capture, it was cut off,
/// or the key found no room.
const ENDED_BY: &str = "capture.ended_by";

/// Why wartui ended a capture, as the file keeps it: a [`StopReason`] without its figures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedBy {
    /// [`StopReason::LowSpace`].
    LowSpace,
    /// [`StopReason::DiskFull`].
    DiskFull,
}

impl EndedBy {
    /// The token stored for it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::LowSpace => "low_space",
            Self::DiskFull => "disk_full",
        }
    }

    /// The reason a stored token names, or `None` for one [`Self::name`] never writes.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "low_space" => Some(Self::LowSpace),
            "disk_full" => Some(Self::DiskFull),
            _ => None,
        }
    }
}

impl From<StopReason> for EndedBy {
    fn from(reason: StopReason) -> Self {
        match reason {
            StopReason::LowSpace { .. } => Self::LowSpace,
            StopReason::DiskFull => Self::DiskFull,
        }
    }
}

/// Why the store could not be opened or written.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// SQLite said no.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// The writer thread could not be started.
    #[error("could not start the store writer thread: {0}")]
    Spawn(#[source] std::io::Error),
    /// The path is taken. A capture holds one run, so it is never appended to.
    #[error("{} already exists; a capture holds one run, so name a new --db", .0.display())]
    Exists(PathBuf),
    /// The file is there but this user cannot write it.
    #[error("{} cannot be written", .0.display())]
    ReadOnly(PathBuf),
    /// The database file could not be created.
    #[error("could not create the database file: {0}")]
    Create(#[source] std::io::Error),
    /// The database carries another schema version's marker.
    #[error(
        "capture is schema v{found}, and this build handles only v{ours}: read it with the wartui \
         build that wrote it, or start a new capture at a different --db path to record"
    )]
    SchemaMismatch {
        /// What the file says.
        found: i32,
        /// What this build writes.
        ours: i32,
    },
    /// The file carries this build's marker and has no `capture` table.
    #[error("this file is not a wartui capture: it has no capture table")]
    NotACapture,
    /// [`fold_wal`]'s checkpoint left frames in the WAL: another connection held a lock, or the
    /// pass copied fewer frames than the log held.
    #[error("the WAL was not folded in: {copied} of {frames} frames copied, busy: {busy}")]
    Unfolded {
        /// Whether SQLite said it could not finish, for want of a lock.
        busy: bool,
        /// Frames in the WAL.
        frames: i64,
        /// Frames copied into the database file.
        copied: i64,
    },
}

/// How the store should behave.
#[derive(Debug, Clone)]
pub struct StoreConfig {
    /// Where the database lives.
    pub path: PathBuf,
    /// Commit once this many rows are pending.
    pub batch_rows: usize,
    /// Commit at least this often, so a quiet fleet's rows still land.
    pub batch_interval: Duration,
    /// Queue depth between the engine and the writer.
    pub queue_depth: usize,
    /// The writer's page cache, in KiB. `None` leaves SQLite's default, about 2 MiB.
    pub cache_kib: Option<u32>,
    /// WAL pages before a commit checkpoints it. `None` leaves SQLite's 1000.
    pub wal_autocheckpoint_pages: Option<u32>,
    /// Page size in bytes, taken only by a new file since WAL keeps its size. `None` leaves
    /// SQLite's 4096.
    pub page_size: Option<u32>,
    /// The most pages the writer may grow the database to, past which a batch fails as it does on
    /// a full disk. For tests, which cannot fill one. `None` leaves SQLite's limit. It holds for
    /// the writer's connection alone, since SQLite keeps it per connection and not in the file. It
    /// does not limit the WAL, so a write that adds no page still lands, where a full disk can
    /// refuse even that.
    pub max_pages: Option<u32>,
    /// Keep every batch's wall time for [`Store::close`]. Off unless `wartui bench` asks: it grows
    /// per commit.
    pub timings: bool,
    /// When the WAL is copied back into the database file.
    pub checkpoint: Checkpoint,
}

impl StoreConfig {
    /// Defaults for a live capture on a microSD card: commit every second or 16,384 rows, queue up
    /// to 16,384 records, checkpoint from its own thread after each commit, and SQLite's cache and
    /// page size.
    ///
    /// Measured on a Raspberry Pi writing a full drive to a card (`docs/store-io-findings.md`). A
    /// commit a second rewrites each touched page once a second, not ten times, and checkpointing
    /// right after lets the writer rewind the WAL. Together they cut bytes written from 2.8× the
    /// database to 2.2×, and the slowest batch from 149 ms to 58 ms. The queue is about 1.4 s of a
    /// drive's rows for about 2 MiB, against that 58 ms. A crash loses at most the uncommitted
    /// second plus the queue. The checkpoint syncs the WAL once a second, so a power cut loses no
    /// more.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            batch_rows: 16_384,
            batch_interval: Duration::from_secs(1),
            queue_depth: 16_384,
            cache_kib: None,
            wal_autocheckpoint_pages: None,
            page_size: None,
            max_pages: None,
            timings: false,
            // A pass after every commit. Truncation is a valve a one-commit WAL never reaches.
            checkpoint: Checkpoint::Background { every: Duration::ZERO, truncate_at: 64 << 20 },
        }
    }
}

/// What the writer did over the store's life, from [`Store::close`]. For `wartui bench`, which
/// judges store changes on the slow cards they matter on. The view needs only [`StoreStats`].
#[derive(Debug, Clone, Default)]
pub struct StoreReport {
    /// Rows written.
    pub written: u64,
    /// Rows dropped by a full queue.
    pub dropped: u64,
    /// Rows lost to a batch that would not commit.
    pub failed: u64,
    /// What stopped the batches in `failed`, or `None` when it is 0.
    pub failure: Option<WriteFailure>,
    /// Every committed batch, in order, if [`StoreConfig::timings`] asked.
    pub batches: Vec<BatchTiming>,
    /// What the background checkpointer did, if there was one.
    pub checkpoints: CheckpointReport,
}

impl StoreReport {
    /// Every row lost, whether to a full queue or a failed batch.
    #[must_use]
    pub const fn lost(&self) -> u64 {
        self.dropped.saturating_add(self.failed)
    }
}

/// One committed batch, as [`StoreReport`] keeps it.
#[derive(Debug, Clone, Copy)]
pub struct BatchTiming {
    /// When the commit returned, so a benchmark can leave out its warm-up.
    pub committed_at: Instant,
    /// Rows in the batch.
    pub rows: usize,
    /// Statements and commit together.
    pub batch: Duration,
    /// The `COMMIT` alone, where the WAL is written and SQLite runs any automatic checkpoint.
    pub commit: Duration,
}

/// What to record about the capture being created. Not the bridge's identity: a capture is created
/// before any bridge announces itself, so that arrives later as a [`Record::Bridge`].
#[derive(Debug, Clone, Default)]
pub struct CaptureInfo {
    /// Anything the operator wants to remember about this run.
    pub notes: Option<String>,
    /// Whether it holds test data: made with `--sim` or `--lat`/`--lon`.
    pub simulated: bool,
    /// The link the host reaches the bridge over, [`HostLink::None`] for a capture with no device,
    /// or `None` under `--sim`.
    pub link: Option<HostLink>,
    /// Whether the run asks a node deaf on a channel to calibrate again, kept as
    /// `capture.recover_deaf`.
    pub recover_deaf: bool,
}

/// The `kv` key holding whether the run asks a node deaf on a channel to calibrate again, `true` or
/// `false`. Written at creation.
pub const RECOVER_DEAF: &str = "capture.recover_deaf";

/// The link this capture's host used, [`HostLink::None`] when the capture has no device, or `None`
/// under `--sim`.
///
/// # Errors
/// If the query fails.
pub fn capture_link(conn: &Connection) -> rusqlite::Result<Option<HostLink>> {
    let name: Option<String> =
        conn.query_row("SELECT link FROM capture WHERE id = 1", [], |row| row.get(0))?;
    Ok(name.as_deref().and_then(HostLink::from_name))
}

/// Why wartui ended this capture itself, or `None` when it did not or the file does not say.
///
/// # Errors
/// If the query fails.
pub fn ended_by(conn: &Connection) -> rusqlite::Result<Option<EndedBy>> {
    let name: Option<String> =
        conn.query_row("SELECT v FROM kv WHERE k = ?1", [ENDED_BY], |row| row.get(0)).optional()?;
    Ok(name.as_deref().and_then(EndedBy::from_name))
}

/// Host identity and applied initial settings, supplied by the executable creating a capture.
///
/// Missing values are unknown, never inferred from a shared package or firmware version.
#[derive(Debug, Clone, Default)]
pub struct CaptureProvenance {
    /// Executable's package version.
    pub host_version: Option<String>,
    /// Short git hash of the build.
    pub host_commit: Option<String>,
    /// Release tag, if this is a tagged executable.
    pub release_tag: Option<String>,
    /// Applied settings before the runtime begins, committed atomically with capture metadata.
    pub initial_settings: Option<CaptureSettings>,
}

/// [`Stats::failure`]'s values, in rank order, so keeping the largest keeps a full disk.
const NO_FAILURE: u8 = 0;
const FAILURE_OTHER: u8 = 1;
const FAILURE_FULL: u8 = 2;

#[derive(Debug, Default)]
struct Stats {
    written: AtomicU64,
    dropped: AtomicU64,
    failed: AtomicU64,
    /// What stopped the batches in `failed`: [`NO_FAILURE`], [`FAILURE_OTHER`] or [`FAILURE_FULL`].
    failure: AtomicU8,
    /// Records in the queue, counted in by [`Store::offer`] and out by the writer.
    queued: AtomicU64,
    /// The largest `queued` since [`Store::take_peaks`].
    queue_peak: AtomicU64,
    /// The slowest batch since [`Store::take_peaks`], in microseconds.
    commit_peak_us: AtomicU64,
    /// Why the capture ended itself, set ahead of the close for the writer to record.
    ended_by: OnceLock<EndedBy>,
}

impl Stats {
    /// Count a batch of `rows` that would not commit. The kind goes first, so a reader that sees
    /// the rows sees what stopped them.
    fn count_failed(&self, rows: u64, failure: WriteFailure) {
        let rank = match failure {
            WriteFailure::Other => FAILURE_OTHER,
            WriteFailure::Full => FAILURE_FULL,
        };
        self.failure.fetch_max(rank, Ordering::Relaxed);
        self.failed.fetch_add(rows, Ordering::Release);
    }

    /// The running totals.
    fn read(&self) -> StoreStats {
        let failed = self.failed.load(Ordering::Acquire);
        StoreStats {
            written: self.written.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            failed,
            failure: match self.failure.load(Ordering::Relaxed) {
                NO_FAILURE => None,
                FAILURE_FULL => Some(WriteFailure::Full),
                _ => Some(WriteFailure::Other),
            },
        }
    }
}

/// A handle to the writer thread.
#[derive(Debug)]
pub struct Store {
    tx: Option<SyncSender<Record>>,
    stats: Arc<Stats>,
    join: Option<JoinHandle<StoreReport>>,
    /// The background checkpointer, under [`Checkpoint::Background`]. It stops with the writer,
    /// which holds the only thing that wakes it.
    checkpointer: Option<JoinHandle<CheckpointReport>>,
    /// Passes that caught up, counted live. Not a third field in [`Stats`], so the two threads
    /// writing them do not share a cache line.
    caught_up: Arc<AtomicU64>,
}

impl Store {
    /// Create the database at an unoccupied path and start the writer. `create_new` makes the file
    /// before SQLite sees it, so a taken path, even one another process takes first, is refused.
    ///
    /// # Errors
    /// [`StoreError::Exists`] if the path is taken, otherwise [`StoreError`] if creating the file,
    /// applying the schema or starting the writer fails.
    pub fn create(
        config: &StoreConfig,
        capture: &CaptureInfo,
        started_at_ms: i64,
    ) -> Result<Self, StoreError> {
        Self::create_with_provenance(config, capture, started_at_ms, &CaptureProvenance::default())
    }

    /// Create a capture with durable host provenance in the existing key/value table.
    ///
    /// # Errors
    /// Same as [`Self::create`]. No existing file is altered or migrated.
    pub fn create_with_provenance(
        config: &StoreConfig,
        capture: &CaptureInfo,
        started_at_ms: i64,
        provenance: &CaptureProvenance,
    ) -> Result<Self, StoreError> {
        std::fs::OpenOptions::new().write(true).create_new(true).open(&config.path).map_err(
            |e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => StoreError::Exists(config.path.clone()),
                _ => StoreError::Create(e),
            },
        )?;
        let mut conn = Connection::open(&config.path)?;
        prepare(&conn, config)?;
        // All or nothing. The marker says the tables exist, so a half-applied schema would pass
        // `check_version` and fail on a missing table.
        let tx = conn.transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.execute(
            "INSERT INTO capture (id, started_at, link, notes, simulated) \
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![
                started_at_ms,
                capture.link.map(HostLink::name),
                capture.notes,
                capture.simulated
            ],
        )?;
        for (key, value) in [
            ("capture.bus_version", Some(BUS_VERSION.to_string())),
            (RECOVER_DEAF, Some(capture.recover_deaf.to_string())),
            ("capture.core_version", Some(env!("CARGO_PKG_VERSION").to_owned())),
            ("capture.host_version", provenance.host_version.clone()),
            ("capture.host_commit", provenance.host_commit.clone()),
            ("capture.release_tag", provenance.release_tag.clone()),
            (
                "capture.settings.initial",
                provenance.initial_settings.map(|settings| settings_text(started_at_ms, settings)),
            ),
        ] {
            if let Some(value) = value {
                tx.execute("INSERT INTO kv (k, v) VALUES (?1, ?2)", params![key, value])?;
            }
        }
        tx.commit()?;

        // One waiting wake-up stands for any number of commits, so the channel holds one.
        let (wake, woken) = match config.checkpoint {
            Checkpoint::Inline => (None, None),
            Checkpoint::Background { .. } => {
                let (wake, woken) = sync_channel(1);
                (Some(wake), Some(woken))
            }
        };

        let (tx, rx) = sync_channel(config.queue_depth);
        let stats = Arc::new(Stats::default());
        let join = std::thread::Builder::new()
            .name("wartui-store".to_owned())
            .spawn({
                let stats = Arc::clone(&stats);
                let config = config.clone();
                move || writer(conn, &rx, &config, &stats, wake.as_ref())
            })
            .map_err(StoreError::Spawn)?;

        let caught_up = Arc::new(AtomicU64::new(0));
        let checkpointer = match (config.checkpoint, woken) {
            (Checkpoint::Background { every, truncate_at }, Some(woken)) => {
                let conn = Connection::open(&config.path)?;
                // Waits out the writer's commit rather than failing a truncation on it.
                conn.busy_timeout(Duration::from_secs(5))?;
                let wal = wal_path(&config.path);
                let counted = Arc::clone(&caught_up);
                let join = std::thread::Builder::new()
                    .name("wartui-checkpoint".to_owned())
                    .spawn(move || checkpointer(&conn, &wal, &woken, every, truncate_at, &counted))
                    .map_err(StoreError::Spawn)?;
                Some(join)
            }
            _ => None,
        };

        Ok(Self { tx: Some(tx), stats, join: Some(join), checkpointer, caught_up })
    }

    /// Queue records, dropping what does not fit rather than waiting. Never blocks. Returns how
    /// many were dropped, also counted into [`Self::stats`].
    pub fn submit(&self, records: Vec<Record>) -> usize {
        let dropped =
            records.into_iter().map(|record| self.offer(record)).filter(|&ok| !ok).count();
        self.count_dropped(dropped as u64);
        dropped
    }

    /// Queue one record if it fits, without counting a refusal as a drop. Never blocks. For a
    /// caller that retries, and counts the record lost only once it gives up
    /// ([`Self::count_dropped`]).
    pub fn offer(&self, record: Record) -> bool {
        let Some(tx) = &self.tx else { return false };
        // Counted in before the send, so the writer's count out never runs ahead and wraps. A
        // record that does not fit is counted back out.
        let ahead = self.stats.queued.fetch_add(1, Ordering::Relaxed);
        if tx.try_send(record).is_ok() {
            self.stats.queue_peak.fetch_max(ahead + 1, Ordering::Relaxed);
            true
        } else {
            self.stats.queued.fetch_sub(1, Ordering::Relaxed);
            false
        }
    }

    /// Count records the caller gave up on into [`Self::stats`].
    pub fn count_dropped(&self, count: u64) {
        if count > 0 {
            self.stats.dropped.fetch_add(count, Ordering::Relaxed);
        }
    }

    /// Rows written and rows lost so far, and what stopped a batch that failed.
    #[must_use]
    pub fn stats(&self) -> StoreStats {
        self.stats.read()
    }

    /// The deepest queue and slowest batch since the last call, both then reset. Peaks, because a
    /// sample every few seconds would rarely land on the moment a slow commit backed the queue up.
    #[must_use]
    pub fn take_peaks(&self) -> StorePeaks {
        StorePeaks {
            queue: self.stats.queue_peak.swap(0, Ordering::Relaxed),
            commit_us: self.stats.commit_peak_us.swap(0, Ordering::Relaxed),
        }
    }

    /// Background checkpoints that have caught up so far, each letting the next commit rewind the
    /// WAL. Counted live because [`StoreReport::checkpoints`] arrives only at close. 0 under
    /// [`Checkpoint::Inline`].
    #[must_use]
    pub fn checkpoints_caught_up(&self) -> u64 {
        self.caught_up.load(Ordering::Relaxed)
    }

    /// Flush the queue, record the capture's end and stop the writer. Explicit, not `Drop`, so a
    /// failed last transaction is reported. Returns what the writer did, for the benchmark.
    pub fn close(self) -> StoreReport {
        self.close_for(None)
    }

    /// [`Self::close`], recording why the capture ended itself when it did.
    pub fn close_for(mut self, reason: Option<StopReason>) -> StoreReport {
        if let Some(reason) = reason {
            // `self` is consumed, so nothing has set it before.
            let _ = self.stats.ended_by.set(reason.into());
        }
        self.shutdown()
    }

    /// A store with no writer, whose queue only the test drains: a full queue on demand.
    #[cfg(test)]
    pub(crate) fn detached(queue_depth: usize) -> (Self, Receiver<Record>) {
        let (tx, rx) = sync_channel(queue_depth);
        let store = Self {
            tx: Some(tx),
            stats: Arc::new(Stats::default()),
            join: None,
            checkpointer: None,
            caught_up: Arc::new(AtomicU64::new(0)),
        };
        (store, rx)
    }

    fn shutdown(&mut self) -> StoreReport {
        drop(self.tx.take());
        let mut report = match self.join.take().map(JoinHandle::join) {
            Some(Ok(report)) => report,
            Some(Err(_)) => {
                tracing::error!("the store writer thread panicked; the last batch may be lost");
                StoreReport::default()
            }
            None => StoreReport::default(),
        };
        // After the writer, whose end stops it, so the last batch gets a checkpoint.
        if let Some(join) = self.checkpointer.take() {
            match join.join() {
                Ok(checkpoints) => report.checkpoints = checkpoints,
                Err(_) => tracing::error!("the store checkpoint thread panicked"),
            }
        }
        let StoreStats { written, dropped, failed, failure } = self.stats.read();
        StoreReport { written, dropped, failed, failure, ..report }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Open a second connection for reading, as export does. WAL makes this safe mid-capture: exporting
/// an hour of data cannot stall ingest.
///
/// # Errors
/// [`StoreError`] if the file cannot be opened, carries another schema version, or is not a capture.
pub fn open_readonly(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    check_version(&conn)?;
    Ok(conn)
}

/// Open a second connection that may write, as recording an upload does. Never creates the file.
/// WAL and the busy timeout let it write beside another reader or writer.
///
/// # Errors
/// [`StoreError`] if the file cannot be opened or written, carries another schema version, or is
/// not a capture.
pub fn open_readwrite(path: &Path) -> Result<Connection, StoreError> {
    let conn = open_writable(path)?;
    check_version(&conn)?;
    Ok(conn)
}

/// Open the file at `path` to write, whatever its schema, never creating it. SQLite silently opens
/// an unwritable file read-only, so that is checked here.
fn open_writable(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_URI,
    )?;
    if conn.is_readonly(rusqlite::MAIN_DB)? {
        return Err(StoreError::ReadOnly(path.to_owned()));
    }
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(conn)
}

/// Whether this capture holds test data: made with `--sim` or `--lat`/`--lon`.
///
/// # Errors
/// If the query fails.
pub fn is_simulated(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT simulated FROM capture WHERE id = 1", [], |row| row.get(0))
}

/// How near the present a capture with no end last wrote for [`is_running`] to read it as still
/// being written. A run writes a `host_status` row every
/// [`HOST_SAMPLE`](crate::runtime::HOST_SAMPLE), 5 s, so this is two of them: enough
/// that a run between two samples reads as running, and little enough that a capture just cut off
/// can soon be uploaded.
const RUNNING_WITHIN: Duration = Duration::from_secs(10);

/// Whether this capture is still being written, as of `now_ms`, the wall clock in unix
/// milliseconds.
///
/// A simple guard against uploading a capture mid-run, not a lock: a run whose rows are slow to
/// commit can read as ended. A front end that knows which capture it is recording goes by that.
///
/// `capture.ended_at` alone does not say. A crash or a power loss leaves a capture without one, and
/// it must read as ended, since nothing will ever write its end. So a capture with no end is
/// running only while its newest `host_status` row is recent: a live run writes one every 5 s, the
/// first at once. Its `started_at` stands in for a row not yet written. The gap counts
/// in either direction, so a clock stepped back a little still reads the capture as running.
///
/// # Errors
/// If a query fails.
pub fn is_running(conn: &Connection, now_ms: i64) -> rusqlite::Result<bool> {
    let (started_at, ended_at): (i64, Option<i64>) =
        conn.query_row("SELECT started_at, ended_at FROM capture WHERE id = 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    if ended_at.is_some() {
        return Ok(false);
    }
    let sampled: Option<i64> = conn
        .query_row("SELECT at FROM host_status ORDER BY id DESC LIMIT 1", [], |row| row.get(0))
        .optional()?;
    let last = sampled.unwrap_or(started_at);
    Ok(u128::from(last.abs_diff(now_ms)) <= RUNNING_WITHIN.as_millis())
}

fn prepare(conn: &Connection, config: &StoreConfig) -> Result<(), rusqlite::Error> {
    // First, because a new file's page size is fixed when its header is written, and
    // switching it to WAL writes the header.
    if let Some(bytes) = config.page_size {
        conn.pragma_update(None, "page_size", bytes)?;
    }
    // WAL so the export's reader and the ingest writer never wait on each other;
    // NORMAL because losing a capture's tail to a power cut beats fsyncing every
    // commit; a busy timeout so a concurrent export backs off instead of erroring.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    if let Some(kib) = config.cache_kib {
        // Negative means KiB, not pages, whatever the page size.
        conn.pragma_update(None, "cache_size", -i64::from(kib))?;
    }
    if let Some(pages) = config.max_pages {
        conn.pragma_update(None, "max_page_count", pages)?;
    }
    if matches!(config.checkpoint, Checkpoint::Background { .. }) {
        // The checkpointer's job now; a commit that ran one would wait for the card.
        conn.pragma_update(None, "wal_autocheckpoint", 0)?;
    } else if let Some(pages) = config.wal_autocheckpoint_pages {
        conn.pragma_update(None, "wal_autocheckpoint", pages)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Store;
    use crate::record::{BridgeStatusSeen, Record};

    fn status(rx_at_ms: i64) -> Record {
        Record::BridgeStatus(BridgeStatusSeen {
            rx_at_ms,
            rx_count: 0,
            dropped_tx: 0,
            uptime_ms: 0,
            host_frames: 0,
            rx_oversize: 0,
            queues: Default::default(),
            radio_link: Default::default(),
            host_uart_errors: 0,
            fan: None,
            supply: None,
            slots_present: 0,
            bluetooth: Default::default(),
            health: Default::default(),
        })
    }

    #[test]
    fn store_offer_leaves_drops_uncounted_when_queue_is_full() {
        let (store, _rx) = Store::detached(1);
        assert!(store.offer(status(0)));
        assert!(!store.offer(status(1)));
        assert_eq!(store.stats().dropped, 0);
        // `submit` still counts what it could not queue.
        assert_eq!(store.submit(vec![status(2)]), 1);
        assert_eq!(store.stats().dropped, 1);
    }
}
