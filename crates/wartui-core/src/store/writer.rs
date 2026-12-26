//! The writer thread: records off the queue, a transaction per batch, and the close.
//!
//! Nobody waits on it while a capture runs, so no failure here can be returned. It is logged and
//! counted into [`Stats`], and the thread carries on. [`rows`] says what each record writes.
//!
//! **Every sighting's id comes from one counter this thread keeps** ([`SightingIds`]), whichever
//! table its row goes in. An upload splits at ids, and SQLite's own numbering would give each table
//! its own, so one range would mean two things. The counter starts at 1 because a file holds one
//! run, and it never goes back: a batch that fails leaves a gap, never an id used twice.

use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

use portable_atomic::Ordering;
use rusqlite::{Connection, ErrorCode, params};

use super::{
    BatchTiming, ENDED_BY, ROWS_QUEUE_DROPPED, ROWS_WRITE_FAILED, Stats, StoreConfig, StoreReport,
    rows,
};
use crate::engine::{StoreStats, WriteFailure};
use crate::record::Record;

/// The next sighting's id, in `observation` or `cell_observation`.
struct SightingIds(i64);

impl SightingIds {
    fn take(&mut self) -> i64 {
        let id = self.0;
        self.0 += 1;
        id
    }
}

/// Commit what `rx` brings until its senders are gone, then record the capture's end. `wake` is
/// told of each commit, for the background checkpointer.
pub(super) fn writer(
    mut conn: Connection,
    rx: &Receiver<Record>,
    config: &StoreConfig,
    stats: &Stats,
    wake: Option<&SyncSender<()>>,
) -> StoreReport {
    let (batch_rows, batch_interval) = (config.batch_rows, config.batch_interval);
    let mut pending: Vec<Record> = Vec::with_capacity(batch_rows);
    let mut last_flush = Instant::now();
    let mut report = StoreReport::default();
    let mut ids = SightingIds(1);
    let mut flush = |conn: &mut Connection, pending: &mut Vec<Record>| {
        let committing = !pending.is_empty();
        flush(conn, pending, &mut ids, stats, config.timings.then_some(&mut report));
        // A full channel already has a wake-up waiting, and that one covers this commit.
        if committing && let Some(wake) = wake {
            let _ = wake.try_send(());
        }
    };

    loop {
        match rx.recv_timeout(batch_interval) {
            Ok(record) => {
                stats.queued.fetch_sub(1, Ordering::Relaxed);
                pending.push(record);
                // Without the row count a burst commits one enormous transaction. Without the
                // elapsed check a trickle below the count sits in memory forever, since the timeout
                // fires only when the queue goes quiet.
                if pending.len() >= batch_rows || last_flush.elapsed() >= batch_interval {
                    flush(&mut conn, &mut pending);
                    last_flush = Instant::now();
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                flush(&mut conn, &mut pending);
                last_flush = Instant::now();
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    flush(&mut conn, &mut pending);
    if let Err(e) = conn.execute(
        "UPDATE capture SET ended_at = ?1 WHERE id = 1",
        params![jiff::Timestamp::now().as_millisecond()],
    ) {
        tracing::warn!("could not close out the capture row: {e}");
    }
    // Apart from the end time, so a write that finds no room does not cost the capture that. One
    // statement for both counts, so neither is there without the other, and then one for the reason,
    // which is owed whether or not a write failed.
    let StoreStats { dropped, failed, .. } = stats.read();
    if failed > 0
        && let Err(e) = conn.execute(
            "INSERT INTO kv (k, v) VALUES (?1, ?2), (?3, ?4)",
            params![ROWS_WRITE_FAILED, failed.to_string(), ROWS_QUEUE_DROPPED, dropped.to_string()],
        )
    {
        tracing::warn!(
            "could not record the {failed} rows lost to failed writes and the {dropped} the full \
             queue dropped: {e}"
        );
    }
    if let Some(ended_by) = stats.ended_by.get()
        && let Err(e) = conn
            .execute("INSERT INTO kv (k, v) VALUES (?1, ?2)", params![ENDED_BY, ended_by.name()])
    {
        tracing::warn!(reason = ended_by.name(), "could not record why the capture ended: {e}");
    }
    report
}

fn flush(
    conn: &mut Connection,
    pending: &mut Vec<Record>,
    ids: &mut SightingIds,
    stats: &Stats,
    report: Option<&mut StoreReport>,
) {
    if pending.is_empty() {
        return;
    }
    let count = pending.len();
    let started = Instant::now();
    match write_batch(conn, pending, ids) {
        Ok(commit) => {
            let batch_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
            stats.commit_peak_us.fetch_max(batch_us, Ordering::Relaxed);
            if let Some(report) = report {
                report.batches.push(BatchTiming {
                    committed_at: Instant::now(),
                    rows: count,
                    batch: started.elapsed(),
                    commit,
                });
            }
            stats.written.fetch_add(count as u64, Ordering::Relaxed);
        }
        Err(e) => {
            // Retrying forever behind a filling queue would turn a full disk into a wedged capture.
            stats.count_failed(count as u64, failure_of(&e));
            tracing::error!("dropping {count} rows: {e}");
        }
    }
    pending.clear();
}

/// What kind of failure `error` is. A spent quota is [`WriteFailure::Other`]: SQLite reports it as
/// an I/O error, and only a disk with no room left as full.
fn failure_of(error: &rusqlite::Error) -> WriteFailure {
    match error.sqlite_error_code() {
        Some(ErrorCode::DiskFull) => WriteFailure::Full,
        _ => WriteFailure::Other,
    }
}

/// Write one batch in one transaction, returning how long the commit alone took.
fn write_batch(
    conn: &mut Connection,
    pending: &[Record],
    ids: &mut SightingIds,
) -> Result<Duration, rusqlite::Error> {
    let tx = conn.transaction()?;
    for record in pending {
        match record {
            Record::Node(node) => rows::insert_node(&tx, node)?,
            Record::CaptureSettings { sequence, at_ms, settings } => {
                rows::insert_capture_settings(&tx, *sequence, *at_ms, *settings)?;
            }
            Record::Heartbeat(hb) => rows::insert_heartbeat(&tx, hb)?,
            Record::Observation(obs) => rows::insert_observation(&tx, ids.take(), obs)?,
            Record::Cell(cell) => rows::insert_cell(&tx, ids.take(), cell)?,
            Record::Source(source) => rows::insert_source(&tx, source)?,
            Record::Bridge(bridge) => rows::insert_bridge(&tx, bridge)?,
            Record::Share(share) => rows::insert_share(&tx, share)?,
            Record::BridgeStatus(status) => rows::insert_bridge_status(&tx, status)?,
            Record::HostStatus(host) => rows::insert_host_status(&tx, host)?,
            Record::BatchGap(gap) => rows::insert_batch_gap(&tx, gap)?,
            Record::NodePanic(panic) => rows::insert_node_panic(&tx, panic)?,
            Record::Listen(listen) => rows::insert_listen(&tx, listen)?,
            Record::DeafPair(pair) => rows::insert_deaf_pair(&tx, pair)?,
            Record::PowerCycle(cycle) => rows::insert_power_cycle(&tx, cycle)?,
            Record::Calibration(row) => rows::insert_calibration(&tx, row)?,
            Record::Raw(raw) => rows::insert_raw_frame(&tx, raw)?,
        }
    }
    let committing = Instant::now();
    tx.commit()?;
    Ok(committing.elapsed())
}
