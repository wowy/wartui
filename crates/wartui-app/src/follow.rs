//! A capture's trail, followed for a map: read through `wartui_core::trail` while the map is on
//! screen, and published on a watch channel. The phone's Map tab and the Pager's map share it.
//!
//! **One task owns a [`TrailBuilder`] for the capture shown** ([`follow`]), and opens a read-only
//! connection to it for each read, closed when the read ends. A connection held between reads would
//! still be open when the capture's writer closes at a stop, and SQLite folds the WAL into the file
//! only on the last connection's close. It reads only while the map is visible, and on resume reads
//! from the builder's last row id, so nothing is recounted. The running capture is read every
//! [`READ_EVERY`], on the blocking pool, and nothing is held between reads, so the writer's
//! checkpoints can rewind the WAL. A saved capture is read once. When the scan stops, the same
//! trail is read once more and stands as saved, so a trail built live equals the trail read from
//! the finished file.
//!
//! **A capture that will not open is unreadable, and tried again.** A first read that fails keeps
//! none of its rows, so the trail never shows part of a capture called unreadable. The running
//! capture is tried again at each tick and at the stop, and a saved one each time the map is shown
//! again: a passing error must not hide a whole drive. A new epoch publishes its empty trail at
//! once, and a read still under way for the old one is dropped.
//!
//! **Epochs and revisions.** There is always a current epoch, 1 or more, and the caller moves it
//! whenever the capture shown changes. `rev` moves on every change to the current trail: a segment
//! closing, and the open segment growing, moving or closing. Sequence numbers alone cannot say the
//! open segment moved, and a saved trail keeps an open tail forever. A caller that holds the last
//! delta's `epoch` and `rev` and the last closed `seq` asks [`Trail::owed`] for what it lacks:
//! another epoch resolves with a reset and the whole trail, the current one with the closed
//! segments past `seq` and the open one. Nothing is held per caller.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinError;
use tokio::time::MissedTickBehavior;
use wartui_core::store;
use wartui_core::trail::{self, TrailBuilder, TrailRules, TrailSegment};

/// How often the running capture's trail is read while the map is visible.
pub const READ_EVERY: Duration = Duration::from_secs(2);

/// The epoch before any capture is shown.
pub const FIRST_EPOCH: u32 = 1;

/// What changed in the trail since the caller's last delta.
#[derive(Debug, Clone, PartialEq)]
pub struct TrailDelta {
    /// Which trail this is. It moves when the capture shown changes.
    pub epoch: u32,
    /// Moves on every change to this trail.
    pub rev: u64,
    /// Drop what was drawn: `closed` starts at seq 1.
    pub reset: bool,
    /// The closed segments past the caller's, in order.
    pub closed: Vec<TrailSegment>,
    /// The stretch still being driven. Replace the one drawn; do not append it.
    pub open: Option<TrailSegment>,
}

/// What a front end asks the follower to read. The latest wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Follow {
    /// The trail's epoch.
    pub epoch: u32,
    /// The capture shown.
    pub capture: Option<PathBuf>,
    /// It is the capture running.
    pub live: bool,
    /// The map is on screen.
    pub visible: bool,
    /// How many times the map has come on screen. A count, not an edge: the channel keeps only
    /// the latest, so a hide and a show between two looks would be lost.
    pub shows: u32,
}

impl Follow {
    /// Nothing shown, and the map hidden.
    #[must_use]
    pub const fn first() -> Self {
        Self { epoch: FIRST_EPOCH, capture: None, live: false, visible: false, shows: 0 }
    }
}

/// What a read came to, for a front end's model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// It read: the networks placed, estimated, and whether any Wi-Fi row was positioned.
    Read { total_aps: u64, positioned: bool },
    /// The capture could not be opened or read.
    Unreadable,
}

/// The follower's word on a trail, sent when what its outcome says changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    /// The trail it is about.
    pub epoch: u32,
    /// What its last read came to.
    pub outcome: Outcome,
}

/// The trail as published. `closed` is shared, and rebuilt only when a segment closes.
#[derive(Debug, Clone)]
pub struct Trail {
    epoch: u32,
    rev: u64,
    closed: Arc<Vec<TrailSegment>>,
    open: Option<TrailSegment>,
}

impl Trail {
    /// No segment, at `epoch`.
    #[must_use]
    pub fn empty(epoch: u32, rev: u64) -> Self {
        Self { epoch, rev, closed: Arc::default(), open: None }
    }

    /// The trail's epoch.
    #[must_use]
    pub const fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The closed segments, in order.
    #[must_use]
    pub fn closed(&self) -> &[TrailSegment] {
        &self.closed
    }

    /// The stretch still being driven, or a saved capture's tail.
    #[must_use]
    pub const fn open(&self) -> Option<&TrailSegment> {
        self.open.as_ref()
    }

    /// What a caller holding `epoch`, `after_seq` and `rev` is owed, or `None` while it holds the
    /// current trail.
    #[must_use]
    pub fn owed(&self, epoch: u32, after_seq: u32, rev: u64) -> Option<TrailDelta> {
        if epoch != self.epoch {
            Some(self.delta(true, 0))
        } else if rev != self.rev {
            Some(self.delta(false, after_seq))
        } else {
            None
        }
    }

    /// The closed segments past `after_seq`, and the open one. Segments are numbered from 1 with
    /// no gap, so segment `n` is at index `n - 1`.
    fn delta(&self, reset: bool, after_seq: u32) -> TrailDelta {
        let from = usize::try_from(after_seq).unwrap_or(usize::MAX);
        TrailDelta {
            epoch: self.epoch,
            rev: self.rev,
            reset,
            closed: self.closed.get(from..).map(<[_]>::to_vec).unwrap_or_default(),
            open: self.open.clone(),
        }
    }
}

/// Follow the trail `asked` names, publishing it on `trail` and its outcome through `report`,
/// until `asked` closes. Dropping `trail` then ends every caller's wait.
pub async fn follow(
    mut asked: watch::Receiver<Follow>,
    trail: watch::Sender<Trail>,
    report: impl Fn(Report),
) {
    let (epoch, rev) = {
        let first = trail.borrow();
        (first.epoch, first.rev)
    };
    let mut follower = Follower::new(trail, epoch, rev);
    let mut ticks = tokio::time::interval(READ_EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let want = asked.borrow_and_update().clone();
        follower.start(want.epoch);
        follower.shown(want.shows);
        if follower.wants_read(&want) {
            if !follower.read(&want, &mut asked, &report).await {
                return;
            }
            ticks.reset();
            continue;
        }
        let following = want.visible && want.live && want.capture.is_some();
        tokio::select! {
            changed = asked.changed() => if changed.is_err() {
                return;
            },
            _ = ticks.tick(), if following => follower.due = true,
        }
    }
}

/// The follower's state, for one epoch at a time.
struct Follower {
    trail: watch::Sender<Trail>,
    epoch: u32,
    /// The last `rev` published, across epochs.
    rev: u64,
    builder: TrailBuilder,
    /// A read of this epoch has ended.
    read: bool,
    /// A read of the capture saved has ended: nothing more is read.
    finished: bool,
    /// The capture could not be opened or first read, and has not been read whole since.
    unreadable: bool,
    /// [`Follow::shows`] at the last look.
    shows: u32,
    /// A tick came since the last read.
    due: bool,
    /// The last outcome reported for this epoch.
    reported: Option<Outcome>,
}

/// What one read on the blocking pool gives back.
struct Read {
    builder: TrailBuilder,
    failed: Option<String>,
}

impl Follower {
    fn new(trail: watch::Sender<Trail>, epoch: u32, rev: u64) -> Self {
        Self {
            trail,
            epoch,
            rev,
            builder: TrailBuilder::new(TrailRules::default()),
            read: false,
            finished: false,
            unreadable: false,
            shows: 0,
            due: false,
            reported: None,
        }
    }

    /// Note how many times the map has come on screen. Shown again, a saved capture that was unreadable is
    /// tried again.
    fn shown(&mut self, shows: u32) {
        if shows != self.shows && self.unreadable {
            self.finished = false;
        }
        self.shows = shows;
    }

    /// Follow `epoch`: when it is another, drop the trail and publish it empty at once.
    fn start(&mut self, epoch: u32) {
        if epoch == self.epoch {
            return;
        }
        self.epoch = epoch;
        self.builder = TrailBuilder::new(TrailRules::default());
        self.read = false;
        self.finished = false;
        self.unreadable = false;
        self.due = false;
        self.reported = None;
        self.rev += 1;
        self.trail.send_replace(Trail::empty(epoch, self.rev));
    }

    /// Whether `want` calls for a read now: the first, a tick's on the running capture, or the one
    /// a saved capture gets, the stop's included.
    fn wants_read(&self, want: &Follow) -> bool {
        want.capture.is_some()
            && want.visible
            && !self.finished
            && (!self.read || !want.live || self.due)
    }

    /// Read `want`'s capture on the blocking pool. A new epoch meanwhile drops the read's result.
    /// Returns `false` once `asked` closes.
    async fn read(
        &mut self,
        want: &Follow,
        asked: &mut watch::Receiver<Follow>,
        report: &impl Fn(Report),
    ) -> bool {
        let Some(path) = want.capture.clone() else { return true };
        self.due = false;
        let builder =
            std::mem::replace(&mut self.builder, TrailBuilder::new(TrailRules::default()));
        let live = want.live;
        let mut reading = tokio::task::spawn_blocking(move || read_trail(&path, builder));
        let joined = loop {
            tokio::select! {
                joined = &mut reading => break joined,
                changed = asked.changed() => {
                    if changed.is_err() {
                        return false;
                    }
                    let epoch = asked.borrow_and_update().epoch;
                    if epoch != self.epoch {
                        // The read ends on its own; its builder is the old epoch's.
                        self.start(epoch);
                        return true;
                    }
                }
            }
        };
        self.take(joined, live);
        self.publish();
        let outcome = self.outcome();
        // The read that finishes a capture is always reported: the app core forgets the live
        // outcome when the capture stops.
        if self.reported != Some(outcome) || self.finished {
            self.reported = Some(outcome);
            report(Report { epoch: self.epoch, outcome });
        }
        true
    }

    /// Take a read's result. An open or a first read that fails makes the capture unreadable; a
    /// later one keeps the trail, and the running capture is read again at the next tick.
    fn take(&mut self, joined: Result<Read, JoinError>, live: bool) {
        match joined {
            Ok(Read { builder, failed: None }) => {
                self.builder = builder;
                self.unreadable = false;
            }
            Ok(Read { builder, failed: Some(error) }) => {
                let first = !self.read || self.unreadable;
                tracing::warn!(error, first, "reading the trail");
                if first {
                    // Its rows are dropped: the next try starts from the first.
                    self.unreadable = true;
                } else {
                    self.builder = builder;
                }
            }
            Err(error) => {
                tracing::error!(%error, "reading the trail");
                self.unreadable = true;
            }
        }
        self.read = true;
        self.finished = !live;
    }

    /// Publish the trail when a segment closed or the open one changed.
    fn publish(&mut self) {
        let closed = self.builder.closed();
        let open = self.builder.open();
        let (closed_moved, open_moved) = {
            let shown = self.trail.borrow();
            (shown.closed.len() != closed.len(), shown.open != open)
        };
        if !closed_moved && !open_moved {
            return;
        }
        self.rev += 1;
        let rev = self.rev;
        self.trail.send_modify(|shown| {
            if closed_moved {
                shown.closed = Arc::new(closed.to_vec());
            }
            shown.open = open;
            shown.rev = rev;
        });
    }

    /// What the reads of this epoch came to.
    fn outcome(&self) -> Outcome {
        if self.unreadable {
            return Outcome::Unreadable;
        }
        let positioned = !self.builder.closed().is_empty() || self.builder.open().is_some();
        Outcome::Read { total_aps: self.builder.total_aps(), positioned }
    }
}

/// Read the capture at `path` into `builder`, through a connection opened for this read alone.
fn read_trail(path: &Path, mut builder: TrailBuilder) -> Read {
    let conn = match store::open_readonly(path) {
        Ok(conn) => conn,
        Err(error) => return Read { builder, failed: Some(error.to_string()) },
    };
    let failed = trail::read(&conn, &mut builder).err().map(|error| error.to_string());
    Read { builder, failed }
}
