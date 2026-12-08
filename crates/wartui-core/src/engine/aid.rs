//! The bridge receiver's aiding: its navigation database dumped while it holds a fix, and written
//! back at its next power-up with the time and the last position, so a first fix comes warm or
//! hot rather than cold. The bridge's receiver keeps nothing across a power cut once its backup
//! cell is flat, so the host keeps it instead (`crate::aid`).
//!
//! The engine decides when, and the runtime does the I/O: it loads the bridge's file after each
//! connect ([`AidEvent::Loaded`]), passes the receiver's database frames and aiding answers in
//! ([`AidEvent::Heard`]), and saves what [`AidAction::Save`] hands it. With no
//! [`EngineConfig::gps_aid`](super::EngineConfig::gps_aid), nothing here runs.
//!
//! **A dump happens while nothing else wants the receiver.** The receiver must have held a fix for
//! [`DUMP_AFTER_FIX`], so its database holds this sky; the last dump was [`DUMP_EVERY`] ago or
//! more; the host reads the link live, so the burst does not land on a backlog; the sky sentences
//! are off, so they do not compete for the receiver's transmit buffers; and no replay runs. The
//! dump is a burst with no end marker, so it ends after [`DUMP_QUIET`] with no new frame. It is
//! discarded when the link or the receiver goes, after [`DUMP_GIVE_UP`] with no frame, and past
//! `aid::MAX_DATABASE`. No dump is taken at a quit, whose window is a second or two; the stop
//! saves the database held with a fresher position instead.
//!
//! **A replay starts on the first tick of a connection, or of a receiver plugged back in, where
//! the receiver is talking and has been sent its rate**, which turns its aiding answers on
//! (`ubx::valset_rate`). A receiver that already holds a fix is left alone. The first write is the
//! time and the position, then the database packed whole into writes of at most [`PACK_MAX`]
//! bytes. The next write goes once the receiver has answered every message of the last, or after
//! [`ACK_WAIT`]; none is sent twice, since a lost write costs a little of the warm start and a
//! resend costs the next write its slot. The replay neither opens nor holds a run's wait for a fix.
//! "Sent its rate" means the rate went into a batch, not that the receiver took it. If that write
//! is lost, each replayed write waits out [`ACK_WAIT`] until the next poll's rate turns the answers
//! on, and the `gps aiding sent` line can read `acked=0`.
//!
//! **One receiver write in flight: none within [`WRITE_GAP`] of the last.** The bridge holds one
//! host write for its receiver and drops any write that finds it full
//! (`firmware/common/src/gps.rs`). Its run loop empties the slot within a few milliseconds, but
//! batches can come closer: a poll's rate, then a `Heard` whose answers release the next replayed
//! write. So every `GpsWrite` goes through `Writer::send`, which keeps them apart across batches,
//! and so one per batch at most. A replayed write or a dump's poll that would break the gap waits
//! for a later tick or `Heard`. A rate that would is pending, and goes at the first tick the gap
//! clears, ahead of any aiding write. A link change resets the gap, so a connection's first rate,
//! which the replay waits for, always goes. The gap is measured when the engine queues a write,
//! not when it reaches the bridge: over Bluetooth, or behind a backed-up bulk queue, two writes can
//! still arrive together, and the bridge drops the second. That costs a dump until the next
//! [`DUMP_EVERY`], a replay one write smaller, or a rate until the next poll resends it; each heals
//! itself.
//!
//! **The time goes only when the host's clock is right** ([`EngineConfig::clock_trusted`]): a
//! receiver told a wrong time searches the wrong sky, which is slower than no time at all.
//!
//! [`EngineConfig::clock_trusted`]: super::EngineConfig::clock_trusted

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use wartui_proto::link::{GPS_WRITE_MAX, GpsWriteBytes, HostToBridge};
use wartui_proto::mac::Mac;

use super::{ActionBatch, FleetEngine, Now};
use crate::aid::{MAX_DATABASE, SavedAid, SavedPosition};
use crate::position::is_fresh;
use crate::ubx::{self, AidReply};

/// How long the bridge's receiver holds a fix before its database is dumped: long enough for it
/// to have read the ephemeris of the satellites it uses.
pub const DUMP_AFTER_FIX: Duration = Duration::from_secs(90);

/// The least time between two dumps. A satellite's ephemeris is good for about four hours, so a
/// dump this old still gives a hot start.
pub const DUMP_EVERY: Duration = Duration::from_secs(600);

/// A dump is complete once this passes with no new frame. The receivers measured send theirs in
/// well under a second.
pub const DUMP_QUIET: Duration = Duration::from_secs(2);

/// A dump with no frame this long after its poll is given up.
pub const DUMP_GIVE_UP: Duration = Duration::from_secs(10);

/// How long a replayed write waits for the receiver's answers before the next goes.
pub const ACK_WAIT: Duration = Duration::from_secs(1);

/// The least time between two `GpsWrite`s: the bridge's run loop takes a write from its one slot
/// within a few milliseconds.
pub const WRITE_GAP: Duration = Duration::from_millis(50);

/// The most bytes one replayed write carries: a write must finish within the bridge's 10 ms I2C
/// transaction timeout, at about 38 µs a byte. A longer frame goes alone.
pub const PACK_MAX: usize = 160;

/// The accuracy a replayed position claims, in meters: the receiver may have moved anywhere a
/// car goes between runs.
pub const POSITION_ACC_M: u32 = 50_000;

/// The accuracy the replayed time claims: a synchronized host clock, plus the link and the
/// bridge's write.
pub const TIME_ACC: Duration = Duration::from_secs(2);

/// What the runtime tells the engine about aiding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AidEvent {
    /// The connected bridge's saved database, `None` when there is none.
    Loaded(Option<SavedAid>),
    /// The aiding replies one piece of the receiver's stream completed (`Gps::feed_bytes`).
    Heard(Vec<AidReply>),
}

/// What the engine asks the runtime to do with aiding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AidAction {
    /// Save `file` as the database of the bridge at `mac`.
    Save {
        /// The bridge.
        mac: Mac,
        /// What to save.
        file: SavedAid,
    },
}

/// The engine's aiding state.
#[derive(Debug, Default)]
pub(super) struct Aid {
    /// The newest database for a bridge, loaded or dumped, and that bridge's address.
    held: Option<(Mac, SavedAid)>,
    /// Whether this connection's [`AidEvent::Loaded`] has arrived.
    loaded: bool,
    /// Whether a rate write waits for the gap to clear: it goes at the next tick that allows it.
    pub(super) rate_pending: bool,
    /// Whether the rate, which turns the aiding answers on, has gone to the receiver since it was
    /// last connected or plugged in. Set when the rate goes into a batch, not when the receiver
    /// answers it: a lost rate write leaves the replay's writes each waiting out [`ACK_WAIT`] until
    /// the next poll's, and the `gps aiding sent` line can read `acked=0`.
    pub(super) rate_written: bool,
    /// Every `GpsWrite`, kept [`WRITE_GAP`] apart.
    pub(super) writer: Writer,
    replay: Replay,
    dump: Option<Dump>,
    /// When the last dump was polled.
    polled_at: Option<Instant>,
    /// The bridge receiver's fix run and the instant a tick first saw it, as `fix_run` is timed
    /// for the wait for a fix.
    fix_run: Option<(i64, Instant)>,
    /// Whether any replay this run wrote to the receiver, for the `gps fix held` line.
    pub(super) aided: bool,
}

/// The one way a `GpsWrite` goes out: none within [`WRITE_GAP`] of the last.
#[derive(Debug, Default)]
pub(super) struct Writer {
    /// When the last write went.
    last: Option<Instant>,
}

impl Writer {
    /// Whether a write may go at `now`.
    pub(super) fn clear(&self, now: Instant) -> bool {
        self.last.is_none_or(|last| now.duration_since(last) >= WRITE_GAP)
    }

    /// Queue `bytes` for the receiver, unless a write went within [`WRITE_GAP`] or they are longer
    /// than [`GPS_WRITE_MAX`], which logs a warning. Returns whether they were queued.
    pub(super) fn send(&mut self, bytes: &[u8], now: Instant, batch: &mut ActionBatch) -> bool {
        if !self.clear(now) {
            return false;
        }
        let Ok(bytes) = GpsWriteBytes::from_slice(bytes) else {
            let len = bytes.len();
            tracing::warn!(len, max = GPS_WRITE_MAX, "receiver write not sent: too long");
            return false;
        };
        batch.bulk.push(HostToBridge::GpsWrite { bytes });
        self.last = Some(now);
        true
    }
}

/// Where the replay stands on this connection or receiver.
#[derive(Debug, Default)]
enum Replay {
    /// Not yet started.
    #[default]
    Pending,
    Running(Running),
    /// Run, skipped, or nothing to send.
    Done,
}

#[derive(Debug)]
struct Running {
    /// The writes not yet sent.
    writes: VecDeque<Write>,
    /// The answers the write in flight still waits for.
    awaiting: usize,
    /// When the write in flight went.
    sent_at: Instant,
    /// Messages written.
    sent: usize,
    /// Messages the receiver used.
    acked: usize,
    /// Messages the receiver did not use.
    refused: usize,
    /// How old the database was when the replay began, in seconds: the host's clock less the
    /// dump's stamp, negative when the clock that stamped it ran ahead of this one.
    saved_age_s: i64,
    /// Whether the position was sent.
    position: bool,
    /// Whether the time was sent.
    time: bool,
}

/// One write of whole frames.
#[derive(Debug, PartialEq, Eq)]
struct Write {
    bytes: Vec<u8>,
    /// How many messages it carries, each answered once.
    messages: usize,
}

#[derive(Debug)]
struct Dump {
    polled_at: Instant,
    /// When the last frame arrived. `None` before the first.
    last_frame: Option<Instant>,
    frames: Vec<Vec<u8>>,
    bytes: usize,
}

impl Aid {
    /// The link came up or went down: the receiver's state is the last life's, and no write is
    /// in its slot.
    pub(super) fn on_link_change(&mut self) {
        self.loaded = false;
        self.writer = Writer::default();
        self.rate_pending = false;
        self.forget_receiver();
    }

    /// The bridge's receiver went, or came back: what it held is gone.
    pub(super) fn forget_receiver(&mut self) {
        self.rate_written = false;
        self.replay = Replay::Pending;
        self.fix_run = None;
        if self.dump.take().is_some() {
            tracing::info!("gps database dump discarded: the link or the receiver went");
        }
    }
}

/// `frames` in order, packed whole into writes of at most `max` bytes. A frame longer than `max`
/// goes alone, and one longer than a `GpsWrite` is not sent.
fn pack(frames: &[Vec<u8>], max: usize) -> VecDeque<Write> {
    let mut writes: VecDeque<Write> = VecDeque::new();
    for frame in frames.iter().filter(|frame| frame.len() <= GPS_WRITE_MAX) {
        match writes.back_mut() {
            Some(write) if write.bytes.len() + frame.len() <= max => {
                write.bytes.extend_from_slice(frame);
                write.messages += 1;
            }
            _ => writes.push_back(Write { bytes: frame.clone(), messages: 1 }),
        }
    }
    writes
}

impl FleetEngine {
    /// The bridge's saved database arrived: keep the newer of it and any this engine holds for
    /// the same bridge.
    pub(super) fn on_aid_loaded(&mut self, file: Option<SavedAid>) {
        let Some(mac) = self.bridge.as_ref().map(|bridge| bridge.mac) else { return };
        self.aid.loaded = true;
        let held = self.aid.held.take().filter(|(held, _)| *held == mac).map(|(_, aid)| aid);
        let newest = match (held, file) {
            (Some(held), Some(file)) if file.dumped_ms > held.dumped_ms => Some(file),
            (held, file) => held.or(file),
        };
        self.aid.held = newest.map(|aid| (mac, aid));
    }

    /// The receiver's answers to aiding and its database frames.
    pub(super) fn on_aid_heard(
        &mut self,
        replies: Vec<AidReply>,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        for reply in replies {
            match reply {
                AidReply::Ack { accepted } => {
                    if let Replay::Running(running) = &mut self.aid.replay {
                        // A late answer to the last write is counted against this one, which
                        // then goes on one answer early: no worse than its timeout.
                        running.awaiting = running.awaiting.saturating_sub(1);
                        if accepted {
                            running.acked += 1;
                        } else {
                            running.refused += 1;
                        }
                    }
                }
                AidReply::Dbd(frame) => {
                    let Some(dump) = &mut self.aid.dump else { continue };
                    if dump.bytes + frame.len() > MAX_DATABASE {
                        self.aid.dump = None;
                        tracing::warn!("gps database dump discarded: past {MAX_DATABASE} bytes");
                        continue;
                    }
                    dump.bytes += frame.len();
                    dump.frames.push(frame);
                    dump.last_frame = Some(now.mono);
                }
            }
        }
        // A rate the gap held goes first, on the next tick; the replay waits behind it.
        if !self.aid.rate_pending {
            self.advance_replay(now, batch);
        }
    }

    /// Each tick: end a dump, start or advance a replay, and poll for a dump when one is due.
    pub(super) fn tick_aid(&mut self, now: Now, batch: &mut ActionBatch) {
        if self.config.gps_aid.is_none() {
            return;
        }
        self.note_bridge_fix(now);
        self.check_dump(now, batch);
        if matches!(self.aid.replay, Replay::Pending) {
            self.start_replay(now, batch);
        }
        self.advance_replay(now, batch);
        self.poll_dump(now, batch);
    }

    /// On a stop, save the database held for this bridge with the receiver's latest position, if
    /// it is fresh: the next power-up then starts from where this run ended.
    pub(super) fn refresh_aid_on_stop(&mut self, now: Now, batch: &mut ActionBatch) {
        if self.config.gps_aid.is_none() {
            return;
        }
        let Some(mac) = self.bridge.as_ref().map(|bridge| bridge.mac) else { return };
        let Some(position) = self.bridge_position(now, true) else { return };
        let Some((held_mac, held)) = &mut self.aid.held else { return };
        if *held_mac != mac {
            return;
        }
        held.position = Some(position);
        batch.gps_aid = Some(AidAction::Save { mac, file: held.clone() });
    }

    /// Track how long the bridge's receiver has held its fix.
    fn note_bridge_fix(&mut self, now: Now) {
        let run = self.config.position.bridge_receiver().and_then(|gps| gps.fix_run(now.unix_ms));
        self.aid.fix_run = match (run, self.aid.fix_run) {
            (Some(run), Some((seen, since))) if seen == run => Some((run, since)),
            (Some(run), _) => Some((run, now.mono)),
            (None, _) => None,
        };
    }

    /// The bridge receiver's latest fix as a position to save, if it has one. `fresh` asks for one
    /// within the chain's age limit.
    fn bridge_position(&self, now: Now, fresh: bool) -> Option<SavedPosition> {
        let (fix, fix_ms) = self.config.position.bridge_receiver()?.latest()?;
        if fresh && !is_fresh(fix_ms, now.unix_ms, self.config.position.max_age()) {
            return None;
        }
        let frame =
            ubx::mga_ini_pos_llh(fix.lat?, fix.lon?, fix.alt.unwrap_or(0.0), POSITION_ACC_M);
        Some(SavedPosition { frame, fix_ms })
    }

    /// Whether the connected bridge's receiver is in the chain and answering.
    fn receiver_reachable(&self) -> bool {
        self.bridge_connected()
            && !self.bridge_lacks_gps
            && self.config.position.bridge_receiver().is_some()
    }

    /// End a dump that has gone quiet, saving it, or give up on one that never began.
    fn check_dump(&mut self, now: Now, batch: &mut ActionBatch) {
        let Some(dump) = &self.aid.dump else { return };
        match dump.last_frame {
            Some(last) if now.mono.duration_since(last) >= DUMP_QUIET => {}
            Some(_) => return,
            None if now.mono.duration_since(dump.polled_at) >= DUMP_GIVE_UP => {
                self.aid.dump = None;
                tracing::info!("gps database dump gave up: the receiver sent no frame");
                return;
            }
            None => return,
        }
        let Some(dump) = self.aid.dump.take() else { return };
        let Some(mac) = self.bridge.as_ref().map(|bridge| bridge.mac) else { return };
        let file = SavedAid {
            dumped_ms: now.unix_ms,
            position: self.bridge_position(now, false),
            database: dump.frames,
        };
        tracing::info!(frames = file.database.len(), bytes = dump.bytes, "gps database dumped");
        self.aid.held = Some((mac, file.clone()));
        batch.gps_aid = Some(AidAction::Save { mac, file });
    }

    /// Ask the receiver for its database when a dump is due.
    fn poll_dump(&mut self, now: Now, batch: &mut ActionBatch) {
        let held_long = self
            .aid
            .fix_run
            .is_some_and(|(_, since)| now.mono.duration_since(since) >= DUMP_AFTER_FIX);
        let due = self.aid.polled_at.is_none_or(|at| now.mono.duration_since(at) >= DUMP_EVERY);
        if !held_long
            || !due
            || self.aid.dump.is_some()
            || matches!(self.aid.replay, Replay::Running(_))
            || !self.receiver_reachable()
            || !self.reading_live()
            || self.gps_sky()
        {
            return;
        }
        if !self.aid.writer.clear(now.mono) {
            return;
        }
        // Set before the send, so a poll the writer refuses waits for the next `DUMP_EVERY`.
        self.aid.polled_at = Some(now.mono);
        if self.aid.writer.send(&ubx::mga_dbd_poll(), now.mono, batch) {
            self.aid.dump =
                Some(Dump { polled_at: now.mono, last_frame: None, frames: Vec::new(), bytes: 0 });
        }
    }

    /// Start this connection's replay once the receiver can take it.
    fn start_replay(&mut self, now: Now, batch: &mut ActionBatch) {
        let Some(gps) = self.config.position.bridge_receiver() else { return };
        if !self.receiver_reachable()
            || !self.aid.loaded
            || !self.aid.rate_written
            || !gps.is_talking(now.unix_ms)
            || !self.aid.writer.clear(now.mono)
        {
            return;
        }
        let mac = self.bridge.as_ref().map(|bridge| bridge.mac);
        let Some(saved) = self.aid.held.as_ref().filter(|(held, _)| Some(*held) == mac) else {
            tracing::debug!("gps aiding: nothing saved for this device");
            self.aid.replay = Replay::Done;
            return;
        };
        if gps.fix_run(now.unix_ms).is_some() {
            tracing::info!("gps aiding skipped: the receiver holds a fix");
            self.aid.replay = Replay::Done;
            return;
        }
        let saved = &saved.1;
        let time = self.config.clock_trusted;
        let mut first = Write { bytes: Vec::new(), messages: 0 };
        if time {
            first.bytes.extend(ubx::mga_ini_time_utc(now.unix_ms, TIME_ACC));
            first.messages += 1;
        }
        if let Some(position) = &saved.position {
            first.bytes.extend_from_slice(&position.frame);
            first.messages += 1;
        }
        let mut writes = pack(&saved.database, PACK_MAX);
        if first.messages > 0 {
            writes.push_front(first);
        }
        let running = Running {
            writes,
            awaiting: 0,
            sent_at: now.mono,
            sent: 0,
            acked: 0,
            refused: 0,
            saved_age_s: (now.unix_ms - saved.dumped_ms) / 1000,
            position: saved.position.is_some(),
            time,
        };
        self.aid.replay = Replay::Running(running);
        self.send_next(now, batch);
    }

    /// Send the replay's next write once the last is answered or timed out, and end the replay
    /// after its last.
    fn advance_replay(&mut self, now: Now, batch: &mut ActionBatch) {
        let Replay::Running(running) = &self.aid.replay else { return };
        let answered =
            running.awaiting == 0 || now.mono.duration_since(running.sent_at) >= ACK_WAIT;
        if answered {
            self.send_next(now, batch);
        }
    }

    /// Send the next write when the gap allows, or end the replay when none is left. A write the
    /// writer refuses with the gap clear is too long: it is dropped, and the next goes instead.
    fn send_next(&mut self, now: Now, batch: &mut ActionBatch) {
        let Replay::Running(running) = &mut self.aid.replay else { return };
        loop {
            let Some(write) = running.writes.front() else {
                let Running { sent, acked, refused, saved_age_s, position, time, .. } = *running;
                tracing::info!(
                    sent,
                    acked,
                    refused,
                    saved_age_s,
                    position,
                    time,
                    "gps aiding sent"
                );
                self.aid.replay = Replay::Done;
                return;
            };
            if !self.aid.writer.clear(now.mono) {
                return;
            }
            let messages = write.messages;
            let sent = self.aid.writer.send(&write.bytes, now.mono, batch);
            running.writes.pop_front();
            if sent {
                running.awaiting = messages;
                running.sent_at = now.mono;
                running.sent += messages;
                self.aid.aided = true;
                return;
            }
            if running.sent == 0 {
                // Nothing went before it, so it was the first write, which carries the time and
                // the position when they go.
                running.time = false;
                running.position = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Write, pack};
    use wartui_proto::link::GPS_WRITE_MAX;

    #[test]
    fn aid_packs_frames_whole_when_several_fit_a_write() {
        let frames = [vec![1; 60], vec![2; 60], vec![3; 60], vec![4; 40]];
        assert_eq!(
            pack(&frames, 160),
            [
                Write { bytes: [vec![1; 60], vec![2; 60]].concat(), messages: 2 },
                Write { bytes: [vec![3; 60], vec![4; 40]].concat(), messages: 2 },
            ]
        );
    }

    #[test]
    fn aid_sends_frame_alone_when_longer_than_pack_max() {
        let frames = [vec![1; 20], vec![2; 200], vec![3; 20]];
        let sizes: Vec<_> =
            pack(&frames, 160).iter().map(|write| (write.bytes.len(), write.messages)).collect();
        assert_eq!(sizes, [(20, 1), (200, 1), (20, 1)]);
    }

    #[test]
    fn aid_skips_frame_when_longer_than_gps_write() {
        let frames = [vec![1; 20], vec![2; GPS_WRITE_MAX + 1], vec![3; 20]];
        assert_eq!(
            pack(&frames, 160),
            [Write { bytes: [vec![1; 20], vec![3; 20]].concat(), messages: 2 }]
        );
    }
}
