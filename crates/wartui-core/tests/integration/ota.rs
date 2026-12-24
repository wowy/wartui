//! The host's update session, driven on a clock the test invents against a scripted node
//! running the real receiver over a flash slot in memory. Then the same session against the
//! simulated fleet, end to end.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use tracing::Dispatch;
use tracing::subscriber::NoSubscriber;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::{LinkEvent, LinkHandle, LinkPlumbing, link_pair};
use wartui_core::engine::Now;
use wartui_core::ota::{
    BEGIN_TIMEOUT, CONFIRM_TIMEOUT, Failure, Ids, MAX_RESTARTS, MAX_SEND_FAILURES,
    MAX_STATUS_TIMEOUTS, OtaEvent, OtaImage, OtaSession, Outcome, Phase, REBOOT_GRACE,
    REBOOT_TIMEOUT, STATUS_TIMEOUT,
};
use wartui_core::runtime::{FleetError, FleetReport, drive_fleet, now};
use wartui_proto::bus::{
    Board, Capabilities, DieTemp, DownMsg, DownType, Heartbeat, MAX_SLOTS, NODE_VERSION, NodeBus,
    Slot, UPDATE_CHUNK, UPDATE_CHUNK_MAX, UpType, UpdateState, UpdateStatus, Vdd, Version,
};
use wartui_proto::carrier::DIP_UPDATE_HOLD_MS;
use wartui_proto::link::{
    BridgeToHost, FromNodeBody, HostToBridge, UPDATE_STATUS_MAX, UpdateStatusBytes,
    cache_chunk_body, image_tag,
};
use wartui_proto::mac::Mac;
use wartui_proto::ota::{Receiver, SECTOR, SectorSink};
use wartui_proto::radio_link::update;
use wartui_proto::reset::ResetCause;

const NODE: Mac = [0x02, 0, 0, 0, 0, 7];
const OLD: Version = Version::new(0, 1, 0);
const NEW: Version = Version::new(0, 1, 1);
const BOARD: Board = Board::Esp32c5;
const SESSION: u8 = 0x5A;
/// The node-bus slot the node sits in.
const SLOT: Slot = slot(0, 3);
/// A slot the node is not in.
const OTHER_SLOT: Slot = slot(1, 0);
/// Five and a half sectors, so the last chunk is short and the last sector partial.
const IMAGE_LEN: usize = 5 * SECTOR + 1500;

const fn slot(bus: u8, index: u8) -> Slot {
    match Slot::new(bus, index) {
        Some(slot) => slot,
        None => panic!("not a slot"),
    }
}

#[test]
fn ota_session_waits_end_within_dip_hold_when_node_is_silent() {
    let hold = Duration::from_millis(DIP_UPDATE_HOLD_MS);
    // The commit's answer, then the reboot.
    assert!(hold > REBOOT_TIMEOUT + STATUS_TIMEOUT);
    assert!(hold > CONFIRM_TIMEOUT);
}

fn image_bytes() -> Vec<u8> {
    (0..IMAGE_LEN).map(|i| u8::try_from(i * 7 % 251).unwrap_or(0)).collect()
}

fn image(version: Version) -> OtaImage {
    let bytes = image_bytes();
    let sha256 = Sha256::digest(&bytes).into();
    OtaImage { bytes: Arc::from(bytes), sha256, version, board: BOARD }
}

/// An update slot held in memory, which fails every operation once told to.
struct Flash {
    flash: Vec<u8>,
    fail: bool,
}

impl SectorSink for Flash {
    type Error = ();

    fn capacity(&self) -> u32 {
        0x1E_0000
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), ()> {
        if self.fail {
            return Err(());
        }
        let (at, len) = (offset as usize, len as usize);
        self.flash[at..at + len].fill(0xFF);
        Ok(())
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), ()> {
        if self.fail {
            return Err(());
        }
        let at = offset as usize;
        self.flash[at..at + data.len()].copy_from_slice(data);
        Ok(())
    }
}

/// A node as the firmware behaves: any update record it decodes confirms a trial image, it
/// answers every record that has a status, and it reboots into the image on `Verified`.
struct Node {
    receiver: Box<Receiver>,
    flash: Flash,
    version: Version,
    trial: bool,
    /// Never confirms a trial image.
    rejecting: bool,
    /// Reports `Verified` and stays on the old image.
    cannot_switch: bool,
    /// Heartbeats with its radio off.
    radio_off: bool,
}

impl Node {
    fn new() -> Self {
        Self {
            receiver: Box::new(Receiver::new(BOARD)),
            flash: Flash { flash: vec![0; 0x1E_0000], fail: false },
            version: OLD,
            trial: false,
            rejecting: false,
            cannot_switch: false,
            radio_off: false,
        }
    }

    fn heartbeat(&self) -> Vec<u8> {
        heartbeat_with(NODE, self.version, self.trial, self.radio_off)
    }

    /// Take a record from the host, returning the status the node sends back.
    fn hear(&mut self, kind: u8, body: &[u8]) -> Option<UpdateStatus> {
        let msg = DownMsg::decode(kind, body).ok()?;
        if !self.rejecting {
            self.trial = false;
        }
        let status = match msg {
            DownMsg::UpdateBegin(msg) if self.trial => UpdateStatus {
                session: msg.session,
                state: UpdateState::FlashError,
                next_offset: 0,
            },
            DownMsg::UpdateBegin(msg) => self.receiver.begin(&msg, &self.flash),
            DownMsg::UpdateChunk(msg) => self.receiver.chunk(&msg, &mut self.flash)?,
            DownMsg::UpdateCommit(msg) => self.receiver.commit(&msg, &mut self.flash),
            DownMsg::UpdateAbort(msg) => self.receiver.abort(&msg),
            _ => return None,
        };
        if status.state == UpdateState::Verified && !self.cannot_switch {
            self.reboot(self.receiver.version().unwrap_or(self.version), true);
        }
        Some(status)
    }

    fn reboot(&mut self, version: Version, trial: bool) {
        self.receiver.reset();
        self.version = version;
        self.trial = trial;
    }
}

fn heartbeat(version: Version, trial: bool) -> Vec<u8> {
    heartbeat_of(NODE, version, trial)
}

fn heartbeat_of(mac: Mac, version: Version, trial: bool) -> Vec<u8> {
    heartbeat_with(mac, version, trial, false)
}

fn heartbeat_with(mac: Mac, version: Version, trial: bool, radio_off: bool) -> Vec<u8> {
    Heartbeat {
        capabilities: Capabilities { version, trial, radio_off, ..Capabilities::here(BOARD) },
        mac,
        counter: 1,
        epoch: 0,
        wifi_refused: 0,
        ble_refused: 0,
        reset_cause: ResetCause::PowerOn,
        vdd: Vdd::NONE,
        die_temp: DieTemp::NONE,
        heap_free: 0,
        heap_used: 0,
        heap_high_water: 0,
        bus: NodeBus::default(),
    }
    .encode()
    .to_vec()
}

/// A heartbeat from `slot`.
fn beat_from(slot: Slot, body: &[u8]) -> OtaEvent<'_> {
    OtaEvent::FromNode { slot, kind: UpType::Heartbeat.as_u8(), body }
}

/// An update status from `slot`.
fn status_from(slot: Slot, body: &[u8]) -> OtaEvent<'_> {
    OtaEvent::FromNode { slot, kind: UpType::UpdateStatus.as_u8(), body }
}

/// A record the session sent, for asserting on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Out {
    Begin,
    Chunk(u32),
    Commit,
    Abort,
    Confirm,
}

/// The record `cmd` carries to its node: a `ToNode`'s, or the chunk a `ToNodeChunk` names, built
/// from `image`, tagged `tag`, as the P4 builds it from its cache.
fn record(cmd: &HostToBridge, image: &[u8], tag: u32) -> (Slot, u16, u8, Vec<u8>) {
    match cmd {
        HostToBridge::ToNode { slot, id, kind, body } => (*slot, *id, *kind, body.to_vec()),
        HostToBridge::ToNodeChunk { slot, id, image: named, session, offset, len } => {
            assert_eq!(*named, tag, "the chunk names the session's image");
            let mut body = [0u8; UPDATE_CHUNK_MAX];
            let n = cache_chunk_body(image, *session, *offset, *len, &mut body)
                .expect("a chunk inside the image");
            (*slot, *id, DownType::UpdateChunk.as_u8(), body[..n].to_vec())
        }
        other => panic!("the session sent {other:?}"),
    }
}

fn summarize(kind: u8, body: &[u8]) -> Out {
    match DownMsg::decode(kind, body) {
        Ok(DownMsg::UpdateBegin(_)) => Out::Begin,
        Ok(DownMsg::UpdateChunk(msg)) => Out::Chunk(msg.offset),
        Ok(DownMsg::UpdateCommit(_)) => Out::Commit,
        Ok(DownMsg::UpdateAbort(_)) => Out::Abort,
        Ok(DownMsg::UpdateConfirm(_)) => Out::Confirm,
        other => panic!("the session sent {other:?}"),
    }
}

/// What becomes of one record on its way to the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// Delivered and read; the node's answer comes back.
    Deliver,
    /// Delivered and never read, which the node bus never does: its delivery is in order.
    Lose,
    /// Undelivered, and not read.
    Undelivered,
    /// Delivered and read, and the node's answer is lost.
    Mute,
    /// Read, and reported undelivered: the node's acks are lost.
    Unheard,
}

fn deliver(_: Out) -> Fate {
    Fate::Deliver
}

/// The session, the node, and a clock.
struct Bench {
    session: OtaSession,
    /// The image the session sends, as the P4's cache holds it, and its tag.
    image: Arc<[u8]>,
    tag: u32,
    node: Node,
    /// The slot the node heartbeats from.
    slot: Slot,
    start: Instant,
    elapsed: Duration,
    next_beat: Duration,
    queue: VecDeque<HostToBridge>,
    sent: Vec<Out>,
}

impl Bench {
    fn new(image: &OtaImage) -> Self {
        Self::from(image, OLD)
    }

    /// A bench whose node runs `from`.
    fn from(image: &OtaImage, from: Version) -> Self {
        Self::with_ids(image, from, Ids { next: 1, step: 1 })
    }

    /// A bench whose node runs `from`, and whose session takes `ids`, with the image cached.
    fn with_ids(image: &OtaImage, from: Version, ids: Ids) -> Self {
        let mut bench = Self::uncached(image, from, ids);
        bench.feed(OtaEvent::Cached);
        bench
    }

    /// A bench whose session starts from the node's slot, with the image cached.
    fn seeded(image: &OtaImage) -> Self {
        let mut bench = Self::uncached(image, OLD, Ids { next: 1, step: 1 });
        let session =
            OtaSession::new(NODE, OLD, image, SESSION, Ids { next: 1, step: 1 }, bench.now());
        bench.session = session.with_slot(SLOT);
        bench.feed(OtaEvent::Cached);
        bench
    }

    /// A bench whose node runs `from`, and whose session takes `ids`, before the P4's cache holds
    /// the image.
    fn uncached(image: &OtaImage, from: Version, ids: Ids) -> Self {
        let start = Instant::now();
        let now = Now { mono: start, unix_ms: 0 };
        let mut node = Node::new();
        node.version = from;
        Self {
            session: OtaSession::new(NODE, from, image, SESSION, ids, now),
            image: Arc::clone(&image.bytes),
            tag: image_tag(&image.sha256),
            node,
            slot: SLOT,
            start,
            elapsed: Duration::ZERO,
            next_beat: Duration::from_millis(1000),
            queue: VecDeque::new(),
            sent: Vec::new(),
        }
    }

    fn now(&self) -> Now {
        Now { mono: self.start + self.elapsed, unix_ms: 0 }
    }

    fn feed(&mut self, event: OtaEvent<'_>) {
        let sends = self.session.handle(self.now(), event);
        self.queue.extend(sends);
    }

    fn beat(&mut self) {
        let frame = self.node.heartbeat();
        self.feed(beat_from(self.slot, &frame));
    }

    fn beat_as(&mut self, version: Version, trial: bool) {
        let frame = heartbeat(version, trial);
        self.feed(beat_from(self.slot, &frame));
    }

    fn status(&mut self, slot: Slot, status: UpdateStatus) {
        self.feed(status_from(slot, &status.encode()));
    }

    /// The node's status naming `next_offset`, from its slot.
    fn receiving(&mut self, next_offset: u32) {
        let status = UpdateStatus { session: SESSION, state: UpdateState::Receiving, next_offset };
        self.status(SLOT, status);
    }

    /// Open the session: a heartbeat, and the node's status at 0 answering the `begin`.
    fn open(&mut self) {
        self.beat();
        assert_eq!(self.queued(), [Out::Begin]);
        self.queue.clear();
        self.receiving(0);
    }

    /// What the session has queued and not yet sent, in order.
    fn queued(&self) -> Vec<Out> {
        self.queue
            .iter()
            .map(|cmd| {
                let (_, _, kind, body) = record(cmd, &self.image, self.tag);
                summarize(kind, &body)
            })
            .collect()
    }

    /// Answer the queued chunk at `offset`, `delivered` or not, without the node reading it.
    fn answer_chunk(&mut self, offset: u32, delivered: bool) {
        let at = self
            .queue
            .iter()
            .position(
                |cmd| matches!(cmd, HostToBridge::ToNodeChunk { offset: o, .. } if *o == offset),
            )
            .unwrap_or_else(|| panic!("chunk {offset} is queued: {:?}", self.queued()));
        let Some(HostToBridge::ToNodeChunk { id, .. }) = self.queue.remove(at) else {
            unreachable!("found above")
        };
        self.feed(OtaEvent::Delivery { id, delivered });
    }

    /// Carry every queued record to the node, the delivery result back before the node's
    /// answer, until nothing is left to send.
    fn settle(&mut self, fate: &mut impl FnMut(Out) -> Fate) {
        self.settle_until(fate, &|_| false);
    }

    /// [`Self::settle`], stopping early once `done`.
    fn settle_until(&mut self, fate: &mut impl FnMut(Out) -> Fate, done: &impl Fn(&Self) -> bool) {
        while !done(self)
            && let Some(cmd) = self.queue.pop_front()
        {
            let (slot, id, kind, body) = record(&cmd, &self.image, self.tag);
            assert_eq!(slot, self.slot, "sent to the slot the node heartbeats from");
            let out = summarize(kind, &body);
            self.sent.push(out);
            let fate = fate(out);
            let status = match fate {
                Fate::Deliver | Fate::Mute | Fate::Unheard => self.node.hear(kind, &body),
                Fate::Lose | Fate::Undelivered => None,
            };
            let delivered = !matches!(fate, Fate::Undelivered | Fate::Unheard);
            self.feed(OtaEvent::Delivery { id, delivered });
            if let Some(status) = status.filter(|_| fate != Fate::Mute) {
                self.status(self.slot, status);
            }
        }
    }

    /// Run in 50 ms ticks, the node heartbeating every second, until `done` or the session
    /// ends, or `limit` passes.
    fn run(
        &mut self,
        fate: &mut impl FnMut(Out) -> Fate,
        limit: Duration,
        done: impl Fn(&Self) -> bool,
    ) {
        let end = self.elapsed + limit;
        loop {
            self.settle_until(fate, &done);
            if done(self) || self.session.outcome().is_some() || self.elapsed >= end {
                return;
            }
            self.elapsed += Duration::from_millis(50);
            if self.elapsed >= self.next_beat {
                self.next_beat += Duration::from_millis(1000);
                self.beat();
            }
            self.feed(OtaEvent::Tick);
        }
    }

    fn run_to_end(&mut self, fate: &mut impl FnMut(Out) -> Fate) -> Outcome {
        self.run(fate, Duration::from_secs(300), |_| false);
        self.session.outcome().cloned().expect("the session ended")
    }

    fn count(&self, out: Out) -> usize {
        self.sent.iter().filter(|o| **o == out).count()
    }

    fn assert_image_written(&self) {
        assert_eq!(&self.node.flash.flash[..IMAGE_LEN], &image_bytes()[..]);
    }
}

#[test]
fn ota_session_updates_and_confirms_node_when_nothing_is_lost() {
    let mut bench = Bench::new(&image(NEW));
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    bench.assert_image_written();
    assert_eq!((bench.node.version, bench.node.trial), (NEW, false));
    // Every chunk once, in order, and one of each other frame.
    let chunks: Vec<u32> = bench
        .sent
        .iter()
        .filter_map(|o| if let Out::Chunk(at) = o { Some(*at) } else { None })
        .collect();
    let expected: Vec<u32> = (0..IMAGE_LEN as u32).step_by(1024).collect();
    assert_eq!(chunks, expected);
    assert_eq!(bench.count(Out::Begin), 1);
    assert_eq!(bench.count(Out::Commit), 1);
    assert_eq!(bench.count(Out::Confirm), 1);
    let progress = bench.session.progress();
    assert_eq!((progress.phase, progress.acked), (Phase::Done, IMAGE_LEN as u32));
}

#[test]
fn ota_session_sends_begin_only_when_node_heartbeats() {
    let mut bench = Bench::new(&image(NEW));
    // Nothing names the node's slot until its own heartbeat does.
    for _ in 0..20 {
        bench.elapsed += Duration::from_millis(50);
        bench.feed(OtaEvent::Tick);
    }
    let other = heartbeat_of([9; 6], OLD, false);
    bench.feed(beat_from(SLOT, &other));
    let idle = UpdateStatus { session: SESSION, state: UpdateState::Idle, next_offset: 0 };
    bench.status(SLOT, idle);
    assert!(bench.queue.is_empty(), "nothing before a heartbeat: {:?}", bench.queue);
    bench.beat();
    bench.settle(&mut deliver);
    assert_eq!(bench.sent.first(), Some(&Out::Begin));
}

#[test]
fn ota_session_sends_begin_on_first_tick_when_seeded_with_slot() {
    let mut bench = Bench::seeded(&image(NEW));
    assert!(bench.queue.is_empty(), "nothing before a tick: {:?}", bench.queue);
    bench.feed(OtaEvent::Tick);
    assert_eq!(bench.queued(), [Out::Begin]);
    bench.feed(OtaEvent::Tick);
    assert_eq!(bench.queued(), [Out::Begin], "one begin until a heartbeat");
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    bench.assert_image_written();
}

#[test]
fn ota_session_waits_for_heartbeat_when_seeded_begin_is_undelivered() {
    let mut bench = Bench::seeded(&image(NEW));
    bench.feed(OtaEvent::Tick);
    let Some(HostToBridge::ToNode { id, .. }) = bench.queue.pop_front() else {
        panic!("the begin: {:?}", bench.queue);
    };
    // No node in the slot: it moved since it was heard.
    bench.feed(OtaEvent::Delivery { id, delivered: false });
    for _ in 0..10 {
        bench.elapsed += Duration::from_millis(50);
        bench.feed(OtaEvent::Tick);
    }
    assert!(bench.queue.is_empty(), "nothing before a heartbeat: {:?}", bench.queue);
    bench.beat();
    assert_eq!(bench.queued(), [Out::Begin]);
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
}

#[test]
fn ota_session_holds_chunks_when_image_is_not_cached() {
    let image = image(NEW);
    let mut bench = Bench::uncached(&image, OLD, Ids { next: 1, step: 1 });
    bench.beat();
    assert_eq!(bench.queued(), [Out::Begin]);
    bench.queue.clear();
    bench.receiving(0);
    // Waiting on the cache is no silence from the node: no status timeout runs.
    for _ in 0..(MAX_STATUS_TIMEOUTS * 20) {
        bench.elapsed += Duration::from_millis(50);
        bench.feed(OtaEvent::Tick);
    }
    assert!(bench.queue.is_empty(), "nothing before the cache: {:?}", bench.queue);
    assert_eq!(bench.session.progress().phase, Phase::Streaming);
    bench.feed(OtaEvent::Cached);
    assert_eq!(
        bench.queued(),
        [Out::Chunk(0), Out::Chunk(1024), Out::Chunk(2048), Out::Chunk(3072)]
    );
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    bench.assert_image_written();
}

#[test]
fn ota_session_sends_nothing_when_canceled_before_any_heartbeat() {
    let mut bench = Bench::new(&image(NEW));
    let sends = bench.session.cancel(bench.now());
    assert!(sends.is_empty(), "no slot to send the abort to: {sends:?}");
    assert_eq!(bench.session.outcome(), Some(&Outcome::Failed(Failure::Canceled)));
}

#[test]
fn ota_session_ignores_status_when_another_slot_sends_it() {
    let mut bench = Bench::new(&image(NEW));
    bench.run(&mut deliver, Duration::from_secs(5), |b| b.session.progress().acked >= 4096);
    let queued = bench.queue.len();
    // An `Idle` for this session from a slot the node is not in leaves the stream running.
    let idle = UpdateStatus { session: SESSION, state: UpdateState::Idle, next_offset: 0 };
    bench.status(OTHER_SLOT, idle);
    assert_eq!(bench.session.progress().phase, Phase::Streaming);
    assert_eq!(bench.queue.len(), queued, "nothing sent");
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    assert_eq!(bench.count(Out::Begin), 1);
}

#[test]
fn ota_session_sends_to_new_slot_when_node_heartbeats_from_another() {
    let mut bench = Bench::new(&image(NEW));
    bench.run(&mut |_| Fate::Lose, Duration::from_secs(3), |b| b.count(Out::Begin) == 2);
    // The node is moved to another slot; `settle` checks every record follows it there.
    bench.slot = OTHER_SLOT;
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    bench.assert_image_written();
}

#[test]
fn ota_session_retries_begin_on_each_heartbeat_when_unanswered() {
    let mut bench = Bench::new(&image(NEW));
    let mut begins = 0;
    let mut fate = |out| match out {
        Out::Begin => {
            begins += 1;
            if begins <= 2 { Fate::Lose } else { Fate::Deliver }
        }
        _ => Fate::Deliver,
    };
    bench.run(&mut fate, Duration::from_secs(10), |b| {
        b.session.progress().phase == Phase::Streaming
    });
    assert_eq!(bench.count(Out::Begin), 3, "one per heartbeat until answered");
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
}

#[test]
fn ota_session_fails_when_begin_goes_unanswered() {
    let mut bench = Bench::new(&image(NEW));
    let outcome = bench.run_to_end(&mut |_| Fate::Lose);
    assert_eq!(outcome, Outcome::Failed(Failure::NoAnswer));
    assert!(bench.elapsed >= BEGIN_TIMEOUT);
}

#[test]
fn ota_session_resends_chunk_when_send_is_undelivered() {
    let mut bench = Bench::new(&image(NEW));
    let mut failed = false;
    let mut fate = |out| {
        if out == Out::Chunk(2048) && !failed {
            failed = true;
            return Fate::Undelivered;
        }
        Fate::Deliver
    };
    assert_eq!(bench.run_to_end(&mut fate), Outcome::Done(NEW));
    assert_eq!(bench.count(Out::Chunk(2048)), 2);
    assert_eq!(bench.count(Out::Chunk(1024)), 1);
    bench.assert_image_written();
}

#[test]
fn ota_session_fails_when_chunks_stay_undelivered_across_every_begin() {
    let mut bench = Bench::new(&image(NEW));
    let mut fate = |out| if out == Out::Chunk(2048) { Fate::Undelivered } else { Fate::Deliver };
    assert_eq!(bench.run_to_end(&mut fate), Outcome::Failed(Failure::NotAnswering));
    // Each begin resumes at 2048 and sends it until the streak gives up on it. The first
    // streak takes one more: its first failure comes before the status reporting 2048, which is
    // progress and starts the count again.
    let per_begin = MAX_SEND_FAILURES as usize + 1;
    let begins = MAX_RESTARTS as usize + 1;
    assert_eq!(bench.count(Out::Chunk(2048)), per_begin * begins + 1);
    // The node holds the session throughout, so the status a chunk still out draws after each
    // return to the begin answers as the begin would.
    assert!(bench.count(Out::Begin) <= begins);
    assert_eq!(bench.sent.last(), Some(&Out::Abort), "the node is told to leave update mode");
}

#[test]
fn ota_session_sends_no_further_chunk_when_answered_noimage() {
    let mut bench = Bench::new(&image(NEW));
    bench.open();
    assert_eq!(
        bench.queued(),
        [Out::Chunk(0), Out::Chunk(1024), Out::Chunk(2048), Out::Chunk(3072)]
    );
    let Some(HostToBridge::ToNodeChunk { id, .. }) = bench.queue.pop_front() else {
        panic!("a chunk is queued")
    };
    bench.queue.clear();
    bench.feed(OtaEvent::NoImage { id });
    // The P4 lost its cache: another chunk would draw the same answer.
    assert_eq!(bench.session.outcome(), Some(&Outcome::Failed(Failure::CacheLost)));
    assert_eq!(bench.queued(), [Out::Abort], "the node is told to leave update mode");
    bench.queue.clear();
    bench.receiving(1024);
    bench.feed(OtaEvent::Tick);
    assert!(bench.queued().is_empty());
}

#[test]
fn ota_session_begins_again_and_restarts_when_node_reboots_mid_stream() {
    let mut bench = Bench::new(&image(NEW));
    bench.run(&mut deliver, Duration::from_secs(5), |b| b.session.progress().acked >= 8192);
    // A hard reset: the node acknowledges nothing while it boots, and comes back without the
    // session.
    bench.node.reboot(OLD, false);
    let mut fate = |_| Fate::Undelivered;
    bench.run(&mut fate, Duration::from_secs(1), |b| b.session.progress().phase == Phase::Begin);
    assert_eq!(bench.session.progress().phase, Phase::Begin, "back to the begin, not failed");
    assert!(bench.session.outcome().is_none());
    let begins = bench.count(Out::Begin);
    let zeros = bench.count(Out::Chunk(0));
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    assert_eq!(bench.count(Out::Begin), begins + 1, "on the next heartbeat");
    assert_eq!(bench.count(Out::Chunk(0)), zeros + 1, "streaming restarts from 0");
    bench.assert_image_written();
}

#[test]
fn ota_session_goes_back_to_reported_offset_when_sector_status_is_lost() {
    let mut bench = Bench::new(&image(NEW));
    let mut muted = false;
    // The chunk completing the second sector lands, and the node's status for it is lost.
    let mut fate = |out| {
        if out == Out::Chunk(7168) && !muted {
            muted = true;
            return Fate::Mute;
        }
        Fate::Deliver
    };
    assert_eq!(bench.run_to_end(&mut fate), Outcome::Done(NEW));
    // The host waited, then resent from the last offset the node reported; the node's
    // answer to that duplicate is the status that was lost. Nothing past the sector went
    // out before it.
    let at = |out| bench.sent.iter().position(|o| *o == out).expect("sent");
    let resent = bench.sent.iter().rposition(|o| *o == Out::Chunk(4096)).expect("sent");
    assert_ne!(resent, at(Out::Chunk(4096)), "chunk 4096 went out twice");
    assert!(resent < at(Out::Chunk(8192)));
    bench.assert_image_written();
}

#[test]
fn ota_session_goes_back_to_reported_offset_when_delivered_chunk_is_dropped() {
    let mut bench = Bench::new(&image(NEW));
    let mut lost = false;
    let mut fate = |out| {
        if out == Out::Chunk(1024) && !lost {
            lost = true;
            return Fate::Lose;
        }
        Fate::Deliver
    };
    assert_eq!(bench.run_to_end(&mut fate), Outcome::Done(NEW));
    // The node's gap statuses name 1024 and send nothing back; the status timeout does.
    assert_eq!(bench.count(Out::Chunk(1024)), 2);
    bench.assert_image_written();
}

#[test]
fn ota_session_begins_again_and_resumes_when_node_reports_idle() {
    let mut bench = Bench::new(&image(NEW));
    bench.run(&mut deliver, Duration::from_secs(5), |b| b.session.progress().acked >= 8192);
    // The node rebooted and lost the session: its next chunk is answered `Idle`.
    bench.node.receiver.reset();
    let idle = UpdateStatus { session: SESSION, state: UpdateState::Idle, next_offset: 0 };
    bench.status(SLOT, idle);
    bench.queue.clear();
    assert_eq!(bench.session.progress().phase, Phase::Begin);
    let begins = bench.count(Out::Begin);
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    assert_eq!(bench.count(Out::Begin), begins + 1);
    bench.assert_image_written();
}

#[test]
fn ota_session_resumes_from_node_offset_when_begin_finds_progress() {
    let image = image(NEW);
    let mut first = Bench::new(&image);
    first.run(&mut deliver, Duration::from_secs(5), |b| b.session.progress().acked >= 8192);
    // The host restarts with the same session byte; the node kept its progress.
    let mut bench = Bench::new(&image);
    bench.node = first.node;
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    assert_eq!(bench.count(Out::Chunk(0)), 0, "resumed from the node's offset");
    assert_eq!(bench.count(Out::Chunk(8192)), 1);
    bench.assert_image_written();
}

#[test]
fn ota_session_fails_when_node_reports_flash_error() {
    let mut bench = Bench::new(&image(NEW));
    bench.run(&mut deliver, Duration::from_secs(5), |b| b.session.progress().acked >= 4096);
    bench.node.flash.fail = true;
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Failed(Failure::FlashError));
}

#[test]
fn ota_session_fails_when_node_reports_hash_mismatch() {
    let mut wrong = image(NEW);
    wrong.sha256[0] ^= 1;
    let mut bench = Bench::new(&wrong);
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Failed(Failure::HashMismatch));
    assert_eq!(bench.node.version, OLD);
}

#[test]
fn ota_session_sends_abort_when_failing_after_node_accepted() {
    let mut wrong = image(NEW);
    wrong.sha256[0] ^= 1;
    let mut bench = Bench::new(&wrong);
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Failed(Failure::HashMismatch));
    // Once, so the node leaves update mode now rather than after 30 s of silence.
    assert_eq!(bench.sent.last(), Some(&Out::Abort));
    assert_eq!(bench.count(Out::Abort), 1);
    assert!(!bench.node.receiver.is_active());
}

#[test]
fn ota_session_sends_no_abort_when_begin_is_never_accepted() {
    let mut bench = Bench::new(&image(NEW));
    assert_eq!(bench.run_to_end(&mut |_| Fate::Lose), Outcome::Failed(Failure::NoAnswer));
    assert_eq!(bench.count(Out::Abort), 0);
}

#[test]
fn ota_session_confirms_instead_of_streaming_again_when_rebegun_after_install() {
    let mut bench = Bench::new(&image(NEW));
    let mut first = true;
    // `Verified` is lost; every resent commit then goes undelivered while the node reboots
    // into the new image, which returns the session to its `begin`.
    let mut fate = |out| match out {
        Out::Commit if first => {
            first = false;
            Fate::Mute
        }
        Out::Commit => Fate::Undelivered,
        _ => Fate::Deliver,
    };
    bench.run(&mut fate, Duration::from_secs(5), |b| {
        b.sent.contains(&Out::Commit) && b.session.progress().phase == Phase::Begin
    });
    assert_eq!(bench.session.progress().phase, Phase::Begin);
    assert_eq!((bench.node.version, bench.node.trial), (NEW, true));
    // The new image's first heartbeat is confirmed, never answered with a `begin`.
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    assert_eq!(bench.count(Out::Begin), 1, "no second begin");
    assert_eq!(bench.count(Out::Chunk(0)), 1, "no second stream");
    assert!(!bench.node.trial);
}

#[test]
fn ota_session_resends_confirm_when_its_delivery_is_lost_on_same_version() {
    // `--force` onto the version the node runs: only a delivered confirm says it is done.
    let mut bench = Bench::from(&image(NEW), NEW);
    let mut first = true;
    let mut fate = |out| {
        if out == Out::Confirm && first {
            first = false;
            return Fate::Unheard;
        }
        Fate::Deliver
    };
    assert_eq!(bench.run_to_end(&mut fate), Outcome::Done(NEW));
    assert!(!bench.node.trial);
    assert_eq!(bench.count(Out::Confirm), 2, "once more after the lost delivery");
}

#[test]
fn ota_session_confirms_trial_node_when_started_to_confirm() {
    let start = Instant::now();
    let now = |ms| Now { mono: start + Duration::from_millis(ms), unix_ms: 0 };
    let mut session = OtaSession::confirm_trial(NODE, NEW, Ids { next: 1, step: 1 }, now(0));
    let beat = heartbeat(NEW, true);
    let sends = session.handle(now(10), beat_from(SLOT, &beat));
    let [HostToBridge::ToNode { slot, id, kind, body }] = sends.as_slice() else {
        panic!("one confirm: {sends:?}")
    };
    assert_eq!((*slot, summarize(*kind, body)), (SLOT, Out::Confirm));
    session.handle(now(20), OtaEvent::Delivery { id: *id, delivered: true });
    let beat = heartbeat(NEW, false);
    session.handle(now(1000), beat_from(SLOT, &beat));
    assert_eq!(session.outcome(), Some(&Outcome::Done(NEW)));
}

#[test]
fn ota_session_confirms_and_ends_radio_off_when_new_image_keeps_its_radio_off() {
    let mut bench = Bench::new(&image(NEW));
    bench.node.radio_off = true;
    bench.run(&mut deliver, Duration::from_secs(30), |b| {
        b.session.progress().phase == Phase::AwaitConfirm
    });
    assert_eq!((bench.node.version, bench.node.trial), (NEW, true));
    // Confirmed all the same: a rollback could return the node to an image that transmits.
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::RadioOff(NEW));
    assert!(bench.count(Out::Confirm) >= 1, "{:?}", bench.sent);
    assert!(!bench.node.trial);
    let progress = bench.session.progress();
    assert_eq!((progress.phase, progress.acked), (Phase::RadioOff, IMAGE_LEN as u32));
}

#[test]
fn ota_session_succeeds_when_verified_is_lost_and_new_image_heartbeats_on_trial() {
    let mut bench = Bench::new(&image(NEW));
    let mut fate = |out| if out == Out::Commit { Fate::Mute } else { Fate::Deliver };
    bench.run(&mut fate, Duration::from_secs(5), |b| b.node.version == NEW);
    // The node switched and rebooted; the host never heard `Verified`.
    assert_eq!((bench.node.version, bench.node.trial), (NEW, true));
    bench.queue.clear();
    bench.beat();
    assert_eq!(bench.session.progress().phase, Phase::AwaitConfirm);
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    assert!(!bench.node.trial);
}

#[test]
fn ota_session_succeeds_when_verified_is_lost_and_resent_commit_confirms_new_image() {
    let mut bench = Bench::new(&image(NEW));
    let mut muted = false;
    let mut fate = |out| {
        if out == Out::Commit && !muted {
            muted = true;
            return Fate::Mute;
        }
        Fate::Deliver
    };
    // The resent commit reaches the new image, which confirms on hearing the host and answers
    // that it holds no session; its next heartbeat is the new image, confirmed.
    assert_eq!(bench.run_to_end(&mut fate), Outcome::Done(NEW));
    assert!(bench.count(Out::Commit) >= 2);
}

#[test]
fn ota_session_fails_when_node_rolls_back() {
    let mut bench = Bench::new(&image(NEW));
    bench.node.rejecting = true;
    bench.run(&mut deliver, Duration::from_secs(30), |b| {
        b.session.progress().phase == Phase::AwaitConfirm
    });
    assert_eq!(bench.session.progress().phase, Phase::AwaitConfirm);
    // Three unconfirmed boots later, the old image is back.
    bench.node.reboot(OLD, false);
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Failed(Failure::RolledBack(OLD)));
}

#[test]
fn ota_session_ignores_old_image_heartbeat_when_reboot_grace_has_not_passed() {
    let mut bench = Bench::new(&image(NEW));
    bench.node.cannot_switch = true;
    bench.run(&mut deliver, Duration::from_secs(30), |b| {
        b.session.progress().phase == Phase::AwaitReboot
    });
    bench.beat_as(OLD, false);
    assert_eq!(bench.session.progress().phase, Phase::AwaitReboot, "a beat from before the reboot");
    // The node never switched, and keeps heartbeating the old image.
    let outcome = bench.run_to_end(&mut deliver);
    assert_eq!(outcome, Outcome::Failed(Failure::StillOld(OLD)));
    assert!(bench.elapsed >= REBOOT_GRACE);
}

#[test]
fn ota_session_fails_when_new_image_is_never_confirmed() {
    let mut bench = Bench::new(&image(NEW));
    bench.node.rejecting = true;
    bench.run(&mut deliver, Duration::from_secs(30), |b| {
        b.session.progress().phase == Phase::AwaitConfirm
    });
    let start = bench.elapsed;
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Failed(Failure::Unconfirmed));
    assert!(bench.elapsed - start >= CONFIRM_TIMEOUT);
    assert!(bench.count(Out::Confirm) > 10, "a confirm on every trial heartbeat");
}

#[test]
fn ota_session_sends_abort_when_canceled() {
    let mut bench = Bench::new(&image(NEW));
    bench.run(&mut deliver, Duration::from_secs(5), |b| b.session.progress().acked >= 4096);
    let sends = bench.session.cancel(bench.now());
    bench.queue.extend(sends);
    bench.settle(&mut deliver);
    assert_eq!(bench.sent.last(), Some(&Out::Abort));
    assert_eq!(bench.session.outcome(), Some(&Outcome::Failed(Failure::Canceled)));
    assert!(!bench.node.receiver.is_active(), "the node dropped the session");
}

#[test]
fn ota_session_ignores_heartbeat_when_another_node_sends_it() {
    let mut bench = Bench::new(&image(NEW));
    let frame = heartbeat_of([9; 6], OLD, false);
    let sends = bench.session.handle(bench.now(), beat_from(OTHER_SLOT, &frame));
    assert!(sends.is_empty());
}

#[test]
fn ota_session_reads_heartbeat_prefix_when_node_runs_another_minor() {
    let mut bench = Bench::new(&image(NEW));
    // A longer heartbeat of some other minor's layout: only the prefix is read.
    let mut frame = heartbeat(Version::new(0, 0, 9), false);
    frame.extend_from_slice(&[0xAA; 9]);
    bench.feed(beat_from(SLOT, &frame));
    let queued: Vec<Out> = bench
        .queue
        .iter()
        .map(|cmd| match cmd {
            HostToBridge::ToNode { kind, body, .. } => summarize(*kind, body),
            other => panic!("the session sent {other:?}"),
        })
        .collect();
    assert_eq!(queued, [Out::Begin]);
}

#[test]
fn ota_session_sends_a_sector_of_chunks_before_any_delivery() {
    let mut bench = Bench::new(&image(NEW));
    bench.open();
    assert_eq!(
        bench.queued(),
        [Out::Chunk(0), Out::Chunk(1024), Out::Chunk(2048), Out::Chunk(3072)]
    );
}

#[test]
fn ota_session_sends_no_chunk_past_sector_when_one_is_delivered() {
    let mut bench = Bench::new(&image(NEW));
    bench.open();
    bench.answer_chunk(0, true);
    assert_eq!(bench.queued(), [Out::Chunk(1024), Out::Chunk(2048), Out::Chunk(3072)]);
}

#[test]
fn ota_session_holds_next_sector_until_status() {
    let mut bench = Bench::new(&image(NEW));
    bench.open();
    for offset in (0..4096).step_by(1024) {
        bench.answer_chunk(offset, true);
    }
    // The node writes the sector on its last chunk, and says so before the next goes.
    assert_eq!(bench.queued(), []);
    bench.receiving(4096);
    assert_eq!(
        bench.queued(),
        [Out::Chunk(4096), Out::Chunk(5120), Out::Chunk(6144), Out::Chunk(7168)]
    );
}

#[test]
fn ota_session_rewinds_to_undelivered_chunk() {
    let mut bench = Bench::new(&image(NEW));
    bench.open();
    bench.answer_chunk(0, true);
    bench.answer_chunk(1024, false);
    // 2048 and 3072 reach a node lacking 1024, which drops them, so they go again after it.
    assert_eq!(
        bench.queued(),
        [Out::Chunk(2048), Out::Chunk(3072), Out::Chunk(1024), Out::Chunk(2048)]
    );
    bench.answer_chunk(2048, true);
    assert_eq!(
        bench.queued(),
        [Out::Chunk(3072), Out::Chunk(1024), Out::Chunk(2048), Out::Chunk(3072)]
    );
}

#[test]
fn ota_session_resends_from_undelivered_chunk_only_when_status_falls_behind() {
    let mut bench = Bench::new(&image(NEW));
    bench.open();
    for offset in (0..4096).step_by(1024) {
        bench.answer_chunk(offset, true);
    }
    bench.receiving(4096);
    bench.answer_chunk(4096, true);
    bench.answer_chunk(5120, false);
    assert_eq!(
        bench.queued(),
        [Out::Chunk(6144), Out::Chunk(7168), Out::Chunk(5120), Out::Chunk(6144)]
    );
    bench.answer_chunk(6144, true);
    bench.answer_chunk(7168, true);
    assert_eq!(bench.queued(), [Out::Chunk(5120), Out::Chunk(6144), Out::Chunk(7168)]);
    // The node's gap status on that 6144 names 5120, which is already on its way; a stale
    // status names 4096. Neither sends anything back.
    bench.receiving(5120);
    bench.receiving(4096);
    assert_eq!(bench.queued(), [Out::Chunk(5120), Out::Chunk(6144), Out::Chunk(7168)]);
    bench.answer_chunk(5120, true);
    bench.answer_chunk(6144, true);
    bench.answer_chunk(7168, true);
    assert_eq!(bench.queued(), [], "nothing past 8192 without its sector's status");
}

#[test]
fn ota_session_ignores_status_when_it_falls_behind_sent_chunks() {
    let mut bench = Bench::new(&image(NEW));
    bench.open();
    for offset in (0..4096).step_by(1024) {
        bench.answer_chunk(offset, true);
    }
    bench.receiving(4096);
    let sector = [Out::Chunk(4096), Out::Chunk(5120), Out::Chunk(6144), Out::Chunk(7168)];
    assert_eq!(bench.queued(), sector);
    // Answers to duplicates of earlier chunks, written before 4096 arrived. Delivery is in
    // order, so they say nothing was lost, before the chunks' delivery or after it.
    bench.receiving(4096);
    assert_eq!(bench.queued(), sector);
    bench.answer_chunk(4096, true);
    bench.answer_chunk(5120, true);
    assert_eq!(bench.queued(), [Out::Chunk(6144), Out::Chunk(7168)]);
    bench.receiving(4096);
    assert_eq!(bench.queued(), [Out::Chunk(6144), Out::Chunk(7168)]);
}

#[test]
fn ota_session_ignores_delivery_for_another_sessions_id() {
    let mut bench = Bench::with_ids(&image(NEW), OLD, Ids { next: 2, step: 3 });
    bench.beat();
    bench.receiving(0);
    let ids: Vec<u16> = bench
        .queue
        .iter()
        .map(|cmd| match cmd {
            HostToBridge::ToNode { id, .. } | HostToBridge::ToNodeChunk { id, .. } => *id,
            other => panic!("the session sent {other:?}"),
        })
        .collect();
    assert_eq!(ids, [2, 5, 8, 11, 14], "the begin, then a sector's four chunks");
    let queued = bench.queue.clone();
    bench.feed(OtaEvent::Delivery { id: 3, delivered: true });
    bench.feed(OtaEvent::Delivery { id: 4, delivered: false });
    assert_eq!(bench.queue, queued, "nothing sent");
    assert_eq!(bench.session.progress().phase, Phase::Streaming);
}

#[test]
fn ota_session_sends_chunks_as_tonodechunk_with_image_tag() {
    let image = image(NEW);
    let mut bench = Bench::new(&image);
    bench.open();
    let HostToBridge::ToNodeChunk { slot, image: tag, session, offset, len, .. } = bench.queue[1]
    else {
        panic!("a chunk command: {:?}", bench.queue[1]);
    };
    assert_eq!((slot, tag, session), (SLOT, image_tag(&image.sha256), SESSION));
    assert_eq!((offset, usize::from(len)), (1024, UPDATE_CHUNK));
    // The last is what is left of the image.
    assert_eq!(bench.run_to_end(&mut deliver), Outcome::Done(NEW));
    bench.assert_image_written();
}

// End to end, against the simulated fleet.

/// How much faster than real time the fake fleet runs.
const SPEED: f64 = 20.0;

async fn connected(link: &mut LinkHandle) {
    loop {
        match link.recv().await {
            Some(LinkEvent::Connected(_)) => return,
            Some(_) => {}
            None => panic!("the link closed"),
        }
    }
}

/// The version each node heartbeats, once all of `nodes` have.
async fn versions(link: &mut LinkHandle, nodes: &[Mac]) -> Vec<Capabilities> {
    let mut heard = vec![None; nodes.len()];
    while heard.iter().any(Option::is_none) {
        if let Some(LinkEvent::Message(BridgeToHost::FromNode { kind, body, .. })) =
            link.recv().await
            && kind == UpType::Heartbeat.as_u8()
            && let Ok((caps, mac)) = Heartbeat::identity(&body)
            && let Some(i) = nodes.iter().position(|n| *n == mac)
        {
            heard[i] = Some(caps);
        }
    }
    heard.into_iter().flatten().collect()
}

fn sim_image(version: Version) -> OtaImage {
    OtaImage { board: Board::Esp32c5, ..image(version) }
}

#[tokio::test(start_paused = true)]
async fn drive_fleet_updates_sim_fleet_when_nodes_drop_chunks_lose_verified_and_roll_back() {
    let old = wartui_bridge::sim::minor_behind(NODE_VERSION);
    let mut link = SimTransport::new(SimConfig {
        node_count: 4,
        speed: SPEED,
        fleet_version: old,
        lossy_node: Some((1, 0.2)),
        rejecting_node: Some(2),
        mute_verified_node: Some(3),
        ..SimConfig::default()
    })
    .start()
    .expect("starting the simulator");
    connected(&mut link).await;
    let nodes: Vec<Mac> = (0..4).map(SimTransport::node_mac).collect();
    for caps in versions(&mut link, &nodes).await {
        assert_eq!((caps.version, caps.trial), (old, false));
    }

    let new = NODE_VERSION;
    let image = sim_image(new);
    let mut sessions: Vec<OtaSession> = nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let session = u8::try_from(0x40 + i).unwrap_or(1);
            OtaSession::new(*node, old, &image, session, Ids::of(i, nodes.len()), now())
        })
        .collect();
    let outcomes =
        drive_fleet(&mut link, &mut sessions, Some(&image), std::future::pending(), |_| {})
            .await
            .expect("the upload");
    assert_eq!(outcomes[0], Outcome::Done(new));
    assert_eq!(outcomes[1], Outcome::Done(new), "chunk drops are recovered");
    assert_eq!(outcomes[2], Outcome::Failed(Failure::RolledBack(old)));
    assert_eq!(outcomes[3], Outcome::Done(new), "a lost `Verified` is recovered");

    let after = versions(&mut link, &nodes).await;
    assert_eq!((after[0].version, after[0].trial), (new, false));
    assert_eq!((after[1].version, after[1].trial), (new, false));
    assert_eq!((after[2].version, after[2].trial), (old, false));
    assert_eq!((after[3].version, after[3].trial), (new, false));
}

/// A dispatcher that wants no line, registered once and never dropped, so a thread with no
/// subscriber cannot have tracing cache a line as unwanted. `wartui-bridge`'s `log_capture` says
/// why.
static ANCHOR: OnceLock<Dispatch> = OnceLock::new();

/// Every warning logged on this thread while it is the default subscriber, by its message.
struct Warnings(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for Warnings {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() <= tracing::Level::WARN
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        struct Message<'a>(&'a mut String);
        impl tracing::field::Visit for Message<'_> {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    *self.0 = format!("{value:?}");
                }
            }
        }
        let mut message = String::new();
        event.record(&mut Message(&mut message));
        self.0.lock().unwrap().push(message);
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

#[tokio::test(start_paused = true)]
async fn drive_fleet_updates_sim_fleet_when_link_writes_slowly() {
    // A Bluetooth link writes one group at a time, each answered in 60 ms or more. A full
    // fleet's records and the upload share it. Nodes run in real time: sped up, their heartbeats
    // and the `begin` each one draws outrun a link this slow before the upload starts.
    // The test asserts a warning is absent, so a lost line would pass unseen.
    ANCHOR.get_or_init(|| Dispatch::new(NoSubscriber::default()));
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let _logged = tracing::subscriber::set_default(Warnings(Arc::clone(&warnings)));
    let old = wartui_bridge::sim::minor_behind(NODE_VERSION);
    let count = u8::try_from(MAX_SLOTS).unwrap();
    let mut link = SimTransport::new(SimConfig {
        node_count: count,
        speed: 1.0,
        fleet_version: old,
        command_latency: Duration::from_millis(60),
        ..SimConfig::default()
    })
    .start()
    .expect("starting the simulator");
    connected(&mut link).await;
    let nodes: Vec<Mac> = (0..count).map(SimTransport::node_mac).collect();
    versions(&mut link, &nodes).await;

    let new = NODE_VERSION;
    let image = sim_image(new);
    let mut sessions: Vec<OtaSession> = nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let session = u8::try_from(0x40 + i).unwrap_or(1);
            OtaSession::new(*node, old, &image, session, Ids::of(i, nodes.len()), now())
        })
        .collect();
    let outcomes =
        drive_fleet(&mut link, &mut sessions, Some(&image), std::future::pending(), |_| {})
            .await
            .expect("the upload");
    assert!(outcomes.iter().all(|outcome| *outcome == Outcome::Done(new)), "{outcomes:?}");
    let warnings = warnings.lock().unwrap();
    assert!(!warnings.iter().any(|w| w.contains("dropping an update record")), "{warnings:?}");
}

#[tokio::test(start_paused = true)]
async fn drive_fleet_fails_upload_when_link_stops_taking_commands() {
    // A bridge that handles no command for an hour, as a transport between connections reads
    // none: the upload's op is never written, and the upload still ends in its silence.
    let old = wartui_bridge::sim::minor_behind(NODE_VERSION);
    let mut link = SimTransport::new(SimConfig {
        node_count: 2,
        speed: SPEED,
        fleet_version: old,
        command_latency: Duration::from_secs(3_600),
        ..SimConfig::default()
    })
    .start()
    .expect("starting the simulator");
    connected(&mut link).await;
    let nodes: Vec<Mac> = (0..2).map(SimTransport::node_mac).collect();
    versions(&mut link, &nodes).await;

    let image = sim_image(NODE_VERSION);
    let mut sessions: Vec<OtaSession> = nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let session = u8::try_from(0x40 + i).unwrap_or(1);
            OtaSession::new(*node, old, &image, session, Ids::of(i, nodes.len()), now())
        })
        .collect();
    let start = tokio::time::Instant::now();
    let ended =
        drive_fleet(&mut link, &mut sessions, Some(&image), std::future::pending(), |_| {}).await;
    assert_eq!(ended, Err(FleetError::Upload(update::Failure::Silent)));
    assert!(start.elapsed() < Duration::from_secs(30), "failed after {:?}", start.elapsed());
}

/// Every op the scripted cache took, by its code, and whether each `Abort` was answered `Idle`.
type CacheLog = Arc<Mutex<Vec<(u8, Option<UpdateState>)>>>;

/// How the scripted cache behaves.
#[derive(Debug, Clone, Copy)]
struct CacheScript {
    /// The cache's size, in sectors.
    sectors: usize,
    /// How long each command takes.
    per_command: Duration,
    /// Takes no command after this many, as a link that stopped writing.
    stalls_after: Option<usize>,
    /// The node heartbeats at once, and refuses its update's `begin` with `FlashError`.
    refusing_node: bool,
}

impl CacheScript {
    /// A cache of `sectors` sectors, 10 ms a command, behind a node that never heartbeats.
    const fn of(sectors: usize) -> Self {
        Self {
            sectors,
            per_command: Duration::from_millis(10),
            stalls_after: None,
            refusing_node: false,
        }
    }
}

/// A P4 at the bridge's end of the link that takes the node image upload into its cache as its
/// receiver does, as `script` says, and counts every other command done.
fn scripted_cache(mut plumbing: LinkPlumbing, script: CacheScript) -> CacheLog {
    let log = CacheLog::default();
    let taken = Arc::clone(&log);
    tokio::spawn(async move {
        let mut receiver = Box::new(Receiver::new(BOARD));
        let mut cache = Cache(vec![0xFF; script.sectors * SECTOR]);
        if script.refusing_node {
            let body = FromNodeBody::from_slice(&heartbeat(OLD, false)).unwrap();
            let kind = UpType::Heartbeat.as_u8();
            let beat = BridgeToHost::FromNode { slot: SLOT, rx_us: 1, kind, body };
            if plumbing.events.send(LinkEvent::Message(beat)).await.is_err() {
                return;
            }
        }
        let mut handled = 0;
        while let Some(cmd) = plumbing.commands.recv().await {
            if script.stalls_after.is_some_and(|after| handled >= after) {
                std::future::pending::<()>().await;
            }
            handled += 1;
            tokio::time::sleep(script.per_command).await;
            plumbing.commands.done(1);
            let up = match cmd {
                HostToBridge::CacheImage(bytes) => {
                    let op = update::Op::decode(&bytes).expect("an op");
                    let code = bytes[0];
                    let status = match update::receive(&mut receiver, op, Some(&mut cache), false) {
                        update::Received::Status(status) => status,
                        update::Received::Install(_) => None,
                    };
                    taken.lock().unwrap().push((code, status.map(|status| status.state)));
                    let Some(status) = status else { continue };
                    let mut buf = [0u8; UPDATE_STATUS_MAX];
                    let len = update::Op::Status(status).encode(&mut buf);
                    BridgeToHost::CacheImage(UpdateStatusBytes::from_slice(&buf[..len]).unwrap())
                }
                HostToBridge::ToNode { slot, kind, body, .. }
                    if script.refusing_node && kind == DownType::UpdateBegin.as_u8() =>
                {
                    let Ok(DownMsg::UpdateBegin(begin)) = DownMsg::decode(kind, &body) else {
                        continue;
                    };
                    let state = UpdateState::FlashError;
                    let refused = UpdateStatus { session: begin.session, state, next_offset: 0 };
                    let body = FromNodeBody::from_slice(&refused.encode()).unwrap();
                    let kind = UpType::UpdateStatus.as_u8();
                    BridgeToHost::FromNode { slot, rx_us: 2, kind, body }
                }
                _ => continue,
            };
            if plumbing.events.send(LinkEvent::Message(up)).await.is_err() {
                return;
            }
        }
    });
    log
}

/// The scripted P4's node image cache.
struct Cache(Vec<u8>);

impl SectorSink for Cache {
    type Error = ();

    fn capacity(&self) -> u32 {
        u32::try_from(self.0.len()).unwrap_or(u32::MAX)
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), ()> {
        let (at, len) = (offset as usize, len as usize);
        self.0[at..at + len].fill(0xFF);
        Ok(())
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), ()> {
        let at = offset as usize;
        self.0[at..at + data.len()].copy_from_slice(data);
        Ok(())
    }
}

/// The op code of `Abort` (`radio_link::update`).
const ABORT: u8 = 6;

/// Drive one node's update against [`scripted_cache`] until `stop`, and what the cache took,
/// with whether the upload was verified.
async fn drive_against_cache(
    script: CacheScript,
    stop: impl std::future::Future<Output = ()>,
) -> (Result<Vec<Outcome>, FleetError>, CacheLog, bool) {
    let (mut link, plumbing) = link_pair();
    let log = scripted_cache(plumbing, script);
    let image = image(NEW);
    let mut sessions = [OtaSession::new(NODE, OLD, &image, SESSION, Ids::of(0, 1), now())];
    let mut cached = false;
    let ended = drive_fleet(&mut link, &mut sessions, Some(&image), stop, |report| {
        cached |= matches!(report, FleetReport::Cached(_));
    })
    .await;
    (ended, log, cached)
}

fn aborts(log: &CacheLog) -> Vec<Option<UpdateState>> {
    let log = log.lock().unwrap();
    log.iter().filter(|(code, _)| *code == ABORT).map(|(_, state)| *state).collect()
}

#[tokio::test(start_paused = true)]
async fn drive_fleet_sends_cache_abort_when_stopped_mid_upload() {
    // Each op takes 10 ms, so the upload is a sector or so in at the stop.
    let stop = tokio::time::sleep(Duration::from_millis(100));
    let (ended, log, cached) = drive_against_cache(CacheScript::of(64), stop).await;
    assert_eq!(ended, Ok(vec![Outcome::Failed(Failure::Canceled)]));
    assert!(!cached, "stopped before the cache verified the image");
    assert_eq!(aborts(&log), [Some(UpdateState::Idle)], "one abort, answered");
}

#[tokio::test(start_paused = true)]
async fn drive_fleet_sends_cache_abort_when_upload_fails() {
    // A cache too small for the image refuses its `Begin`.
    let (ended, log, cached) =
        drive_against_cache(CacheScript::of(1), std::future::pending()).await;
    assert!(matches!(ended, Err(FleetError::Upload(update::Failure::Refused(_)))), "{ended:?}");
    assert!(!cached);
    assert_eq!(aborts(&log), [Some(UpdateState::Idle)]);
}

#[tokio::test(start_paused = true)]
async fn drive_fleet_sends_no_abort_when_stopped_after_cache_verified() {
    // The node never heartbeats, so its session waits until the stop.
    let stop = tokio::time::sleep(Duration::from_secs(5));
    let (_, log, cached) = drive_against_cache(CacheScript::of(64), stop).await;
    assert!(cached, "the cache verified the image before the stop");
    assert!(aborts(&log).is_empty(), "the nodes are fed from the verified image");
}

#[tokio::test(start_paused = true)]
async fn drive_fleet_sends_cache_abort_when_sessions_end_before_cache_is_verified() {
    // The node refuses its `begin` while the upload is a few ops in, at 100 ms an op.
    let script = CacheScript {
        per_command: Duration::from_millis(100),
        refusing_node: true,
        ..CacheScript::of(64)
    };
    let (ended, log, cached) = drive_against_cache(script, std::future::pending()).await;
    assert_eq!(ended, Ok(vec![Outcome::Failed(Failure::Refused)]));
    assert!(!cached, "the session ended before the cache verified the image");
    assert_eq!(aborts(&log), [Some(UpdateState::Idle)], "one abort, answered");
}

#[tokio::test(start_paused = true)]
async fn drive_fleet_sends_no_abort_when_upload_stalled_on_the_link() {
    // The link takes the `Begin` and nothing after, so the upload fails on its stall. An `Abort`
    // would wait behind it for the whole write bound before the failure was heard.
    let script = CacheScript { stalls_after: Some(1), ..CacheScript::of(64) };
    let start = tokio::time::Instant::now();
    let (ended, log, _) = drive_against_cache(script, std::future::pending()).await;
    assert_eq!(ended, Err(FleetError::Upload(update::Failure::Silent)));
    assert!(aborts(&log).is_empty());
    // The stall bound and the sender's tries, with no write bound for an `Abort` after them.
    assert!(start.elapsed() < Duration::from_secs(15), "failed after {:?}", start.elapsed());
}

#[test]
fn ota_ids_stay_below_bridge_id_and_skip_zero_when_they_wrap() {
    // The P4 marks its own sends with `BRIDGE_ID`, and answers those to its planner alone, so a
    // host id carrying it would never be answered.
    use wartui_proto::fleet::BRIDGE_ID;
    for step in [1, 3, 14] {
        let mut ids = Ids { next: 1, step };
        let first = ids.take();
        // Once round the cycle, and back to the start.
        for _ in 0..BRIDGE_ID / step {
            let id = ids.take();
            assert!(id != 0 && id < BRIDGE_ID, "id {id} at step {step}");
            assert_eq!(id % step, first % step, "each id keeps its residue at step {step}");
            if id == first {
                break;
            }
        }
        assert_eq!(ids.next, first + step, "wrapped back to the first id at step {step}");
    }
}
