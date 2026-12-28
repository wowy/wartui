//! A node deaf on a channel, judged live from its `Listen` records, and the one calibration a run
//! asks of it.
//!
//! A node can be deaf on one channel: it hears strong frames there and misses weak ones. On one
//! 14-node drive, N10 was deaf on 48 and N12 on 64 for the whole run, and 48 lost about 55 of 333
//! networks. So the engine asks such a node to calibrate its receiver again. That takes about 45 ms
//! and costs the node none of its share, where a power-cycle costs up to 9 s of the share and two
//! re-deals. The one drive that could judge it showed no cure: N11 stayed deaf on 64 and 52
//! (`docs/deaf-calibration-findings.md`). The power-cycles judged before it showed none either. A
//! node still deaf after it is left to the operator, who can power-cycle it.
//!
//! **The verdict.** Each node keeps a tally per channel, in windows: dwells, frames and the weakest
//! frame's RSSI. A window closes at the first of two tiers it reaches: [`DEAF_MIN_DWELLS`] and
//! [`DEAF_MIN_FRAMES`], or [`DEAF_QUIET_DWELLS`] and [`DEAF_QUIET_FRAMES`] for a quiet channel. At
//! either it is deaf if its weakest frame is at or above [`DEAF_FLOOR_5GHZ`] on 5 GHz, or
//! [`DEAF_FLOOR_2GHZ`] on 2.4 GHz, and healthy otherwise. One whose weakest frame is at or above
//! [`DEAF_CEILING`] closes with no verdict. The next record then opens another window from nothing.
//! So a verdict is on what the node hears now, and a channel's memory is fixed however long the
//! run. The record names the tier, so a review can weigh a quiet-channel verdict apart.
//!
//! **One deaf window settles a pair until a window has been healthy, and after that it takes
//! [`DEAF_WINDOWS_AFTER_HEALTHY`] in a row.** A pair not yet heard to hear well is most likely deaf
//! since the node started, and waiting for a second window would only lose networks. One that has
//! heard well is probably still healthy, and one window can miss the weak frames by chance. A
//! healthy window between two deaf ones starts the count again, and one with no verdict does not. A
//! pair settled deaf stays so for the node's life, and is judged no more.
//!
//! A restart ends that life and clears the tally, and so do a calibration, the bridge's answer that
//! it power-cycled the node and another board in the slot. The next window is then a first one
//! again. A re-deal keeps the tally: the node's power-on goes on.
//!
//! **A node can go deaf mid-run**, with no restart. Replayed over eleven captures with `listen`
//! rows:
//!
//! - On the 12-26 drive, N10 heard weak frames on 48 for about 2.4 minutes and then none for the
//!   rest of the run. The rule settles it 13.5 minutes in.
//! - On the 12-18 drive, N5 heard down to about −100 dBm on 3 and 9, then nothing under −86 from
//!   about 20 minutes in. Its 48 and the other nodes' 2.4 GHz channels kept hearing weak frames.
//!   The rule settles its 3 at 28.7 minutes.
//! - Every pair whose first window is deaf is settled at that window.
//! - One deaf window after a healthy one is not enough: it would judge N14's 165 deaf on the 12-26
//!   drive, and that heard −93 dBm again a few minutes later.
//! - Started mid-life at about 52,300 points on pairs whose first window is healthy, only N10's 48
//!   and N5's 3 and 9 trip. A parked capture's 409 starts trip none.
//! - Longer windows, of 100 frames, or of 1,500 or 2,000 dwells for the first tier, lose deaf pairs
//!   that these tiers catch.
//!
//! That replay approximated the movement test from the observations' positions.
//!
//! **A window that hears only a near transmitter is not judged.** A phone hotspot or a dashcam in
//! the car fills a window's frame count with nothing weak, which says nothing about how well the
//! node hears. Such a window closes rather than staying open: left open, the first weaker frame
//! would settle the pair on the transmitter's count. Over the same eleven captures, 670 pairs, all
//! 46 settled pairs settle with a weakest frame of −77 to −91 dBm, so the ceiling is 17 dB above
//! the strongest. It settles all 46 at the same moment as without it, and no other pair. With a
//! made-up hotspot at −40 dBm and one frame a dwell added to the 624 pairs never settled, 21 are
//! settled deaf without the ceiling and 6 with it. Those 6, on N12's 64 and N11's 64 and 52, heard
//! nothing below −83 dBm in their whole life, so they are probably deaf, and the added frames only
//! supplied the count. The limit: a transmitter in the car can still supply the count for a channel
//! that hears a few networks, all above the floor.
//!
//! **Dwells and frames count only while the device moves** (`motion.rs`), 50 m or more within a
//! minute, by more than one stray fix. A node's weakest frame says how well it hears only while
//! the device passes new networks. Parked, a node hears the same few over and over, and a weak one
//! may never come: judged on every dwell, a 7.5-minute desk capture has 7 deaf pairs, six of them
//! on 8 networks or fewer, on five nodes. Requiring more frames does not help, since one
//! near network sends thousands. The weakest frame counts moving or not, since a weak frame shows
//! the node hears. With no fix, or on a typed-in position, nothing is judged: such a capture is
//! not known to be a drive. The cost is that a really deaf node is left alone while the device is
//! parked. That is rare, since the bridge has each node calibrate again after it boots.
//!
//! Replayed over seven captures on first windows, all 36 deaf pairs on three drives of 32 to 70
//! minutes are judged the same, later than on every dwell by a median of 85, 185 and 117 s, and
//! 1,135 s at worst. Three more drives, of 31 to 85 minutes, stay at none, and a parked 12-minute
//! capture goes from 17 to none. A drive counts as moving for 90 to 96% of its records. The
//! 7.5-minute one, replayed under a plain 50 m in a minute, goes from 7 to none.
//!
//! **The tiers are measured**, on every dwell of a drive, moving or not, so the times here and
//! below are before the wait for movement. Replayed over four drives' `listen` rows, starting the
//! tally at every heartbeat in turn, the two tiers caught all 36 deaf pairs and tripped no healthy
//! pair in about 52,700 starts. The first tier alone caught 27, a median 6.5 minutes in. 500
//! dwells caught them sooner but tripped two healthy 2.4 GHz pairs. A healthy 2.4 GHz pair can sit
//! at exactly −92 dBm for 1,000 dwells, so the 2.4 GHz floor is −91, one above the capture-review
//! survey's line, which judges a whole life afterward. Deaf 2.4 GHz pairs stop at −76 to −91, so
//! −91 still catches them. On older drives with no dwell counts, no deaf pair ever has a sighting
//! at or below −86 dBm, and every healthy 5 GHz pair has one within a minute.
//!
//! **The quiet tier catches deaf quiet channels.** The 9 pairs the first tier missed were one
//! sparse node, N9, on its quiet channels in two power-ons: 5 to 49 frames over 2,500 to 4,100
//! dwells, the weakest −79 to −83. The second tier catches all 9, about 34 minutes in on a node
//! holding eight channels. It needs both numbers, measured without the ceiling: at 1,500 dwells, an
//! in-car transmitter's 6 to 9 frames at −32 to −34 dBm judge a healthy pair deaf, and with 3 frames
//! at 2,000 a healthy quiet pair's weakest sits 1 dB under the floor. With 5, the nearest healthy
//! pair's sits 4 dB under.
//!
//! **Silence is not judged.** A pair with no frame has no weakest frame, so it is never deaf.
//! Healthy busy 5 GHz pairs go 900 to 4,900 dwells with no frame while moving, the node's 2.4 GHz
//! channel hearing all along, and no capture holds a deaf pair that hears nothing. A near-total
//! deaf busy pair, at about one frame in 25 dwells, still hears 50 strong frames and meets the
//! first tier 4 to 14 minutes in.
//!
//! **One try per node per run.** A deaf verdict makes the node's try [`DeafTry::Owed`], in a run
//! that recovers deaf nodes ([`EngineConfig::recover_deaf`]) with its scan running and the link up,
//! so a watch asks no node. The request goes in the batch of the `Listen` that found the node deaf
//! when nothing holds it back, and else at the first tick that nothing does. It is a
//! [`Recalibrate`](wartui_proto::bus::Recalibrate) to the node, which the bridge passes on.
//! An owed try outlives a link change, and a channel judged deaf meanwhile joins it. It carries
//! when it was first owed, so the view can name a deaf node whose request is held up for long.
//!
//! **Only a node that can hear is asked** ([`FleetEngine::is_assignable`]): the bridge refuses a
//! record for an empty slot at once, which would use the try up. A node off the bus, silent or with
//! its radio off stays owed, and the next owed node goes ahead of it.
//!
//! **Requests are spaced, because calibrations at the same moment spoil each other.** After any
//! boot the bridge has every node that booted calibrate, one at a time
//! (`wartui_proto::calibrate`). So no request goes while another node's is unanswered, within
//! [`ASK_GAP`] of the last, or within [`BOOT_QUIET`] of any node's join or restart. A connect counts
//! as every node's restart, since a restart during an outage shows only at the node's next
//! heartbeat.
//!
//! **An answer nobody here asked for is ordinary**: the bridge's requests bring one from each node
//! after its boot. It is recorded, and one that calibrated clears the tally, as the run's own does.
//! A request still owed goes with the verdicts it was for, and the node keeps its try for a later
//! one. An answer that did not calibrate cures nothing, so the request stays owed.
//!
//! **A node that calibrated is judged afresh.** Its tally goes, so its next window settles a
//! channel still deaf at once. That channel gets no second try: the view says so. Its next `Listen`
//! can still hold a few seconds of dwells from before the calibration. That is harmless: a deaf
//! node's weakest frame there is strong, and the window keeps the minimum.
//!
//! **A request that comes to nothing uses the try up**: a node that refuses it or does not
//! calibrate, a record the bridge could not deliver, no answer in [`ANSWER_WAIT`], a link change or
//! the node's restart. A calibrated answer that comes after that still counts, whether the node was
//! late or the bridge asked it again after a restart. A restart before the request goes out leaves
//! the node its try, since the verdict went with its counts.
//!
//! [`EngineConfig::recover_deaf`]: super::EngineConfig::recover_deaf

use std::time::{Duration, Instant};

use wartui_proto::bus::{DownType, ListenChannel, Recalibrate, Recalibrated, Recalibration, Slot};
use wartui_proto::link::{HostToBridge, PowerOutcome, ToNodeBody};
use wartui_proto::mac::{self, Mac};
use wartui_proto::plan::{
    Band, NUM_SCAN_CHANNELS, SCAN_CHANNELS, UNSUPPORTED_INDEX, channel_info, index_of,
};

use super::scan::Startup;
use super::{ActionBatch, FleetEngine, NodeState, Now};
use crate::ota::Ids;
use crate::record::{Calibration, CalibrationOutcome, DeafAction, DeafPair, PowerCycled, Record};

/// The dwells a window needs before it is judged.
pub const DEAF_MIN_DWELLS: u32 = 1_000;

/// The frames a window needs before it is judged, so a quiet channel is not called deaf.
pub const DEAF_MIN_FRAMES: u64 = 50;

/// The dwells a quiet pair's window, short of [`DEAF_MIN_FRAMES`], needs before it is judged.
pub const DEAF_QUIET_DWELLS: u32 = 2_000;

/// The frames a quiet pair's window needs at [`DEAF_QUIET_DWELLS`], so a few strong frames from a
/// transmitter in the car do not judge a quiet channel deaf.
pub const DEAF_QUIET_FRAMES: u64 = 5;

/// On 5 GHz, a window whose weakest frame is at or above this, in dBm, and below [`DEAF_CEILING`]
/// is deaf.
pub const DEAF_FLOOR_5GHZ: i8 = -85;

/// On 2.4 GHz, a window whose weakest frame is at or above this, in dBm, and below [`DEAF_CEILING`]
/// is deaf.
pub const DEAF_FLOOR_2GHZ: i8 = -91;

/// On either band, a window whose weakest frame is at or above this, in dBm, heard only a near
/// transmitter, such as a phone in the car, and closes with no verdict.
pub const DEAF_CEILING: i8 = -60;

/// The deaf windows in a row that settle a pair deaf once a window in its life has been healthy.
/// Before that, one does.
pub const DEAF_WINDOWS_AFTER_HEALTHY: u8 = 2;

/// What a pair's counts say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It hears strong frames and misses weak ones.
    Deaf,
    /// It hears weak frames.
    Healthy,
}

/// Which tier's counts a window reached when it was judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeafTier {
    /// [`DEAF_MIN_DWELLS`] and [`DEAF_MIN_FRAMES`].
    Frames,
    /// [`DEAF_QUIET_DWELLS`] and [`DEAF_QUIET_FRAMES`], short of the first tier's frames.
    FewFrames,
}

impl DeafTier {
    /// The word the store keeps.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Frames => "frames",
            Self::FewFrames => "few_frames",
        }
    }
}

/// The tier `dwells` dwells and `frames` frames reach, the first when both do. `None` below both.
#[must_use]
pub fn tier(dwells: u32, frames: u64) -> Option<DeafTier> {
    if dwells >= DEAF_MIN_DWELLS && frames >= DEAF_MIN_FRAMES {
        Some(DeafTier::Frames)
    } else if dwells >= DEAF_QUIET_DWELLS && frames >= DEAF_QUIET_FRAMES {
        Some(DeafTier::FewFrames)
    } else {
        None
    }
}

/// The verdict on `dwells` dwells and `frames` frames on `channel`, the weakest at `weakest_rssi`
/// dBm. `None` while they reach no [`tier`], when the weakest is at or above [`DEAF_CEILING`], and
/// for a channel no node dwells on: one outside the scan table, or 14.
#[must_use]
pub fn verdict(channel: u8, dwells: u32, frames: u64, weakest_rssi: Option<i8>) -> Option<Verdict> {
    if tier(dwells, frames).is_none() || !dwelt_on(channel) {
        return None;
    }
    let floor = match channel_info(channel)?.band {
        Band::Ghz5 => DEAF_FLOOR_5GHZ,
        Band::Ghz2_4 => DEAF_FLOOR_2GHZ,
    };
    let weakest = weakest_rssi?;
    if weakest >= DEAF_CEILING {
        return None;
    }
    Some(if weakest >= floor { Verdict::Deaf } else { Verdict::Healthy })
}

/// Whether a node dwells on `channel`: in the scan table and not 14.
fn dwelt_on(channel: u8) -> bool {
    index_of(channel).is_some_and(|idx| idx != UNSUPPORTED_INDEX)
}

/// One channel's counts in its latest window, and where it stands in the node's life.
///
/// `dwells`, `frames` and `weakest_rssi` are the open window's while `closed` is false. Once it has
/// closed they are what it closed on, until the next record opens another. A pair settled deaf opens
/// no more, so they stay those of the window that settled it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PairTally {
    /// The window's dwells while moving, saturating.
    pub dwells: u32,
    /// The window's frames of any type while moving, saturating.
    pub frames: u64,
    /// The window's weakest frame's RSSI, in dBm, moving or not. `None` before a frame.
    pub weakest_rssi: Option<i8>,
    /// Whether the window has reached a tier, and so ended, with a verdict or without one.
    pub closed: bool,
    /// Deaf windows in a row, up to the latest one judged. One closed with no verdict neither adds
    /// to them nor starts them again.
    pub deaf_windows: u8,
    /// The pair's verdict in this life: `None` until a window is judged, `Healthy` from its first
    /// healthy window, and `Deaf` once settled, which stands.
    pub verdict: Option<Verdict>,
}

impl PairTally {
    /// Open the next window: its counts start from nothing, and what the life has shown stays.
    fn open_window(&mut self) {
        *self = Self { deaf_windows: self.deaf_windows, verdict: self.verdict, ..Self::default() };
    }
}

/// A pair the latest record settled deaf: its channel, and the counts and tier of the window that
/// settled it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Judged {
    /// The channel number.
    pub channel: u8,
    /// Its counts as judged: the window's dwells and frames while moving, and its weakest frame.
    pub tally: PairTally,
    /// The tier those counts reached.
    pub tier: DeafTier,
}

/// What a node heard on each channel in its latest window, and each pair's verdict in this life,
/// indexed like [`SCAN_CHANNELS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeafTally {
    pairs: [PairTally; NUM_SCAN_CHANNELS as usize],
}

impl Default for DeafTally {
    fn default() -> Self {
        Self { pairs: [PairTally::default(); NUM_SCAN_CHANNELS as usize] }
    }
}

impl DeafTally {
    /// Add one channel's record, which arrived with the device `moving` or not. `Some` exactly when
    /// it settles the pair deaf. One that arrived while the device was not moving adds its weakest
    /// frame alone, and closes no window. A pair already settled deaf takes no more.
    pub fn add(&mut self, record: &ListenChannel, moving: bool) -> Option<Judged> {
        let idx = index_of(record.channel).filter(|idx| *idx != UNSUPPORTED_INDEX)?;
        let pair = &mut self.pairs[usize::from(idx)];
        if pair.verdict == Some(Verdict::Deaf) {
            return None;
        }
        if pair.closed {
            pair.open_window();
        }
        pair.weakest_rssi = match (pair.weakest_rssi, record.weakest_rssi) {
            (Some(held), Some(new)) => Some(held.min(new)),
            (held, new) => held.or(new),
        };
        if !moving {
            return None;
        }
        pair.dwells = pair.dwells.saturating_add(u32::from(record.dwells));
        pair.frames = pair.frames.saturating_add(u64::from(record.frames));
        let tier = tier(pair.dwells, pair.frames)?;
        // Before the verdict, since a window with none closes too: left open, the first weaker frame
        // would settle the pair on a near transmitter's count.
        pair.closed = true;
        let window = verdict(record.channel, pair.dwells, pair.frames, pair.weakest_rssi)?;
        if window == Verdict::Healthy {
            pair.deaf_windows = 0;
            pair.verdict = Some(Verdict::Healthy);
            return None;
        }
        pair.deaf_windows += 1;
        // A pair with a verdict here has been healthy, since a deaf one returned above.
        let settles = if pair.verdict.is_some() { DEAF_WINDOWS_AFTER_HEALTHY } else { 1 };
        if pair.deaf_windows < settles {
            return None;
        }
        pair.verdict = Some(Verdict::Deaf);
        Some(Judged { channel: record.channel, tally: *pair, tier })
    }

    /// The channels judged deaf in this life, in scan-table order.
    #[must_use]
    pub fn deaf_channels(&self) -> Vec<u8> {
        SCAN_CHANNELS
            .iter()
            .zip(&self.pairs)
            .filter(|(_, pair)| pair.verdict == Some(Verdict::Deaf))
            .map(|(&channel, _)| channel)
            .collect()
    }

    /// `channel`'s latest window and verdict, `None` for a channel outside the scan table.
    #[must_use]
    pub fn pair(&self, channel: u8) -> Option<&PairTally> {
        self.pairs.get(usize::from(index_of(channel)?))
    }

    /// Forget every channel: a new life.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// The least time between two requests.
///
/// A node takes a request between dwells or Bluetooth scans, up to half a second after it lands,
/// and calibrates for about 45 ms. So a second keeps a node whose answer was lost clear of the next
/// one's calibration.
pub const ASK_GAP: Duration = Duration::from_secs(1);

/// How long after any node's join or restart, or a connect, no request goes out.
///
/// The bridge starts its nodes' calibrations 3 s after the last boot and takes about 0.6 s a node,
/// so 14 are done about 12 s after it. Powering them in turn puts the last boot up to 1.3 s behind
/// the first, which matters only to a connect as they start. The rest is room for the bridge's
/// retries. After a connect it also covers two heartbeats, so a node that restarted during the
/// outage has said so.
pub const BOOT_QUIET: Duration = Duration::from_secs(20);

/// How long a request waits for its answer.
///
/// The bridge gives up on a record the node does not acknowledge after 3 s, and the node answers
/// within a scan and its own delivery, so 5 s covers both.
pub const ANSWER_WAIT: Duration = Duration::from_secs(5);

/// Where a node stands on its one calibration of the run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DeafTry {
    /// The engine wants none.
    #[default]
    None,
    /// The node is deaf on a channel, and the request has yet to go out.
    Owed {
        /// Unix milliseconds it was first owed.
        since_ms: i64,
    },
    /// The engine asked, and nothing has answered.
    Asked {
        /// The send id of the request.
        id: u16,
        /// When it went out.
        at: Instant,
    },
    /// The node calibrated its receiver again.
    Done,
    /// The request came to nothing. The node's try is used.
    Failed,
}

/// What the engine keeps to space its requests.
#[derive(Debug)]
pub(super) struct Calibrations {
    /// The engine is a run's only sender of records to nodes, so these ids are its own.
    ids: Ids,
    /// When the last request went out.
    last_ask: Option<Instant>,
    /// When any node last joined or restarted, or may have.
    last_boot: Option<Instant>,
}

impl Default for Calibrations {
    fn default() -> Self {
        Self { ids: Ids::of(0, 1), last_ask: None, last_boot: None }
    }
}

impl Calibrations {
    /// A node joined or restarted, or the bridge connected and any may have.
    pub(super) fn note_boot(&mut self, now: Instant) {
        self.last_boot = Some(now);
    }

    /// Whether a request at `now` keeps clear of the last one and of the bridge's own after a boot.
    fn clear(&self, now: Instant) -> bool {
        let past =
            |at: Option<Instant>, gap| at.is_none_or(|at| now.saturating_duration_since(at) >= gap);
        past(self.last_ask, ASK_GAP) && past(self.last_boot, BOOT_QUIET)
    }
}

/// `node`'s life ended: its counts and verdicts go. A request it has not answered failed with it,
/// and one not yet sent has nothing left to ask for.
pub(super) fn end_life(node: &mut NodeState, now: Now, records: &mut Vec<Record>) {
    node.deaf.clear();
    match node.deaf_try {
        DeafTry::Owed { .. } => {
            node.deaf_try = DeafTry::None;
            node.deaf_tried_on.clear();
        }
        DeafTry::Asked { .. } => fail(node, CalibrationOutcome::Restarted, now, records),
        DeafTry::None | DeafTry::Done | DeafTry::Failed => {}
    }
}

/// `node`'s request came to nothing: use its try up and record why.
fn fail(node: &mut NodeState, outcome: CalibrationOutcome, now: Now, records: &mut Vec<Record>) {
    node.deaf_try = DeafTry::Failed;
    // Judged from the `Listen` of the slot's board, so it has named itself.
    let Some(node_mac) = node.mac else { return };
    tracing::warn!(
        mac = %mac::full(&node_mac),
        outcome = outcome.name(),
        "a deaf node did not calibrate its receiver again"
    );
    records.push(Record::Calibration(Calibration {
        rx_at_ms: now.unix_ms,
        slot: node.slot,
        node_mac,
        outcome,
        took_ms: None,
    }));
}

impl FleetEngine {
    /// Add a `Listen` from `slot`, naming the board `src`, to its node's tally. A node deaf on a
    /// channel is owed a calibration, which is asked for now if nothing holds it back.
    pub(super) fn judge_hearing(
        &mut self,
        slot: Slot,
        src: Mac,
        channels: &[ListenChannel],
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let may_ask = self.may_calibrate();
        let label = self.slot_label(slot);
        let moving = self.track.moving(&self.config.position.resolve(now.unix_ms), now.mono);
        // Filed only under the board that made the counts. A heartbeat seats the board before its
        // `Listen` arrives.
        let Some(node) = self.nodes.get_mut(&slot).filter(|node| node.mac == Some(src)) else {
            return;
        };
        let judged: Vec<Judged> =
            channels.iter().filter_map(|c| node.deaf.add(c, moving)).collect();
        let deaf = node.deaf.deaf_channels();
        if may_ask && node.deaf_try == DeafTry::None && !deaf.is_empty() {
            node.deaf_try = DeafTry::Owed { since_ms: now.unix_ms };
        }
        let owed = matches!(node.deaf_try, DeafTry::Owed { .. });
        if owed {
            for channel in deaf {
                if !node.deaf_tried_on.contains(&channel) {
                    node.deaf_tried_on.push(channel);
                }
            }
            node.deaf_tried_on.sort_by_key(|&channel| index_of(channel));
        }
        for Judged { channel, tally, tier } in &judged {
            tracing::warn!(
                mac = %mac::full(&src),
                slot = %label,
                channel,
                tier = tier.as_str(),
                dwells = tally.dwells,
                frames = tally.frames,
                weakest_rssi = tally.weakest_rssi,
                "node deaf on a channel"
            );
            batch.records.push(Record::DeafPair(DeafPair {
                rx_at_ms: now.unix_ms,
                slot,
                node_mac: src,
                channel: *channel,
                dwells: tally.dwells,
                frames: tally.frames,
                weakest_rssi: tally.weakest_rssi,
                tier: *tier,
                action: if owed { DeafAction::Calibrate } else { DeafAction::None },
            }));
        }
        self.ask_owed(now, batch);
    }

    /// Whether this engine may ask a deaf node to calibrate now: a run that recovers them, its scan
    /// running, and a connected bridge.
    fn may_calibrate(&self) -> bool {
        self.config.recover_deaf
            && self.wanted.is_some()
            && self.startup == Startup::Done
            && self.bridge_connected()
    }

    /// Give up on a request unanswered for [`ANSWER_WAIT`], then send the next one owed.
    pub(super) fn tick_calibrations(&mut self, now: Now, batch: &mut ActionBatch) {
        for node in self.nodes.values_mut() {
            if let DeafTry::Asked { at, .. } = node.deaf_try
                && now.mono.saturating_duration_since(at) >= ANSWER_WAIT
            {
                fail(node, CalibrationOutcome::NoAnswer, now, &mut batch.records);
            }
        }
        self.ask_owed(now, batch);
    }

    /// Ask the lowest slot owed a calibration that can hear for it, when nothing holds it back: one
    /// request at a time, clear of the last and of the bridge's own.
    fn ask_owed(&mut self, now: Now, batch: &mut ActionBatch) {
        if !self.may_calibrate()
            || !self.calibrations.clear(now.mono)
            || self.nodes.values().any(|node| matches!(node.deaf_try, DeafTry::Asked { .. }))
        {
            return;
        }
        let board = self.node_board();
        let owed = |node: &&NodeState| {
            matches!(node.deaf_try, DeafTry::Owed { .. }) && self.is_assignable(node, now)
        };
        let Some(slot) = self.nodes.values().find(owed).map(|node| node.slot) else { return };
        let Some(node) = self.nodes.get_mut(&slot) else { return };
        let id = self.calibrations.ids.take();
        self.calibrations.last_ask = Some(now.mono);
        node.deaf_try = DeafTry::Asked { id, at: now.mono };
        tracing::warn!(
            mac = node.mac.as_ref().map(|mac| tracing::field::display(mac::full(mac))),
            slot = %board.label(node.slot),
            channels = ?node.deaf_tried_on,
            "asking a node deaf on a channel to calibrate its receiver again"
        );
        batch.bulk.push(HostToBridge::ToNode {
            slot: node.slot,
            id,
            kind: DownType::Recalibrate.as_u8(),
            // An empty body, which always fits.
            body: ToNodeBody::from_slice(&Recalibrate.encode()).unwrap_or_default(),
        });
    }

    /// The bridge could not deliver the record it was given as `id`.
    pub(super) fn on_undelivered(&mut self, id: u16, now: Now, batch: &mut ActionBatch) {
        for node in self.nodes.values_mut() {
            if let DeafTry::Asked { id: asked, .. } = node.deaf_try
                && asked == id
            {
                fail(node, CalibrationOutcome::Undelivered, now, &mut batch.records);
            }
        }
    }

    /// A node's answer to a request, this engine's or the bridge's own after a boot, recorded
    /// either way. One that calibrated is judged afresh, and counts even after its request failed.
    pub(super) fn on_recalibrated(
        &mut self,
        slot: Slot,
        answer: Recalibrated,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        let label = self.slot_label(slot);
        let Some(node) = self.nodes.get_mut(&slot).filter(|node| node.mac == Some(answer.mac))
        else {
            return;
        };
        let outcome = CalibrationOutcome::from(answer.result);
        let took_ms = answer.result.attempted().then_some(answer.took_ms);
        let calibrated = answer.result == Recalibration::Calibrated;
        let mac = mac::full(&answer.mac);
        if calibrated {
            tracing::info!(%mac, slot = %label, took_ms, "node calibrated its receiver again");
            node.deaf.clear();
        } else if matches!(node.deaf_try, DeafTry::Asked { .. }) {
            tracing::warn!(
                %mac,
                slot = %label,
                outcome = outcome.name(),
                "a deaf node did not calibrate its receiver again"
            );
        } else {
            tracing::info!(
                %mac,
                slot = %label,
                outcome = outcome.name(),
                "node did not calibrate its receiver again"
            );
        }
        node.deaf_try = match (node.deaf_try, calibrated) {
            (DeafTry::Asked { .. } | DeafTry::Failed, true) => DeafTry::Done,
            (DeafTry::Asked { .. }, false) => DeafTry::Failed,
            // The bridge asked, and the verdict the request was for is gone.
            (DeafTry::Owed { .. }, true) => {
                node.deaf_tried_on.clear();
                DeafTry::None
            }
            // The bridge asked, or the node answered twice.
            (held, _) => held,
        };
        batch.records.push(Record::Calibration(Calibration {
            rx_at_ms: now.unix_ms,
            slot,
            node_mac: answer.mac,
            outcome,
            took_ms,
        }));
    }

    /// A link change: the answer to a request still unanswered will not come, since the bridge
    /// clears its host queue when a host connects.
    pub(super) fn lose_calibration_answer(&mut self, now: Now, batch: &mut ActionBatch) {
        for node in self.nodes.values_mut() {
            if matches!(node.deaf_try, DeafTry::Asked { .. }) {
                fail(node, CalibrationOutcome::LinkLost, now, &mut batch.records);
            }
        }
    }

    /// The bridge's answer to the operator's power-cycle of `slot`, recorded. A node switched off
    /// and on starts a new life, so its old one ends now rather than at the heartbeat that shows
    /// the restart.
    pub(super) fn on_power_cycled(
        &mut self,
        slot: Slot,
        outcome: PowerOutcome,
        now: Now,
        batch: &mut ActionBatch,
    ) {
        if outcome == PowerOutcome::Done {
            self.calibrations.note_boot(now.mono);
            if let Some(node) = self.nodes.get_mut(&slot) {
                end_life(node, now, &mut batch.records);
            }
        }
        batch.records.push(Record::PowerCycle(PowerCycled {
            rx_at_ms: now.unix_ms,
            slot,
            outcome,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record of `channel`: its dwells, frames and weakest frame.
    fn heard(channel: u8, dwells: u16, frames: u32, weakest: i8) -> ListenChannel {
        ListenChannel {
            channel,
            dwells,
            frames,
            beacons: 0,
            weakest_rssi: Some(weakest),
            noise_floor_min: Some(-97),
            noise_floor_max: Some(-92),
        }
    }

    /// Add one window's worth of `channel`, the weakest at `weakest`, while moving.
    fn window(tally: &mut DeafTally, channel: u8, weakest: i8) -> Option<Judged> {
        tally.add(&heard(channel, 1_000, 50, weakest), true)
    }

    /// A tally whose first window on `channel` was healthy.
    fn healthy_on(channel: u8) -> DeafTally {
        let mut tally = DeafTally::default();
        assert_eq!(window(&mut tally, channel, -95), None);
        assert_eq!(verdict_of(&tally, channel), Some(Verdict::Healthy));
        tally
    }

    fn verdict_of(tally: &DeafTally, channel: u8) -> Option<Verdict> {
        tally.pair(channel).expect("in the table").verdict
    }

    #[test]
    fn tally_settles_pair_deaf_when_two_deaf_windows_follow_a_healthy_one() {
        let mut tally = healthy_on(48);

        assert_eq!(tally.add(&heard(48, 1_100, 60, -70), true), None);
        assert_eq!(verdict_of(&tally, 48), Some(Verdict::Healthy), "healthy until it is settled");
        assert_eq!(tally.add(&heard(48, 700, 30, -75), true), None, "the window is still open");
        let judged = tally.add(&heard(48, 500, 45, -80), true).expect("settled");

        let PairTally { dwells, frames, weakest_rssi, verdict, .. } = judged.tally;
        assert_eq!((judged.channel, judged.tier), (48, DeafTier::Frames));
        assert_eq!((dwells, frames, weakest_rssi), (1_200, 75, Some(-80)), "the second window's");
        assert_eq!(verdict, Some(Verdict::Deaf));
        assert_eq!(tally.deaf_channels(), [48]);
    }

    #[test]
    fn tally_keeps_pair_healthy_when_a_healthy_window_parts_two_deaf_ones() {
        let mut tally = healthy_on(48);

        for weakest in [-80, -95, -80, -95, -80] {
            assert_eq!(window(&mut tally, 48, weakest), None);
            assert_eq!(verdict_of(&tally, 48), Some(Verdict::Healthy));
        }
    }

    #[test]
    fn tally_settles_pair_deaf_at_once_when_its_first_window_is_deaf() {
        let mut tally = DeafTally::default();

        let judged = window(&mut tally, 48, -80).expect("settled");

        assert_eq!((judged.tally.dwells, judged.tally.frames), (1_000, 50));
        assert_eq!(tally.deaf_channels(), [48]);
    }

    #[test]
    fn tally_keeps_deaf_verdict_and_its_counts_when_weak_windows_follow() {
        let mut tally = DeafTally::default();
        let judged = window(&mut tally, 48, -80).expect("settled");

        for _ in 0..3 {
            assert_eq!(window(&mut tally, 48, -95), None);
        }
        // Nor is it settled a second time.
        assert_eq!(window(&mut tally, 48, -80), None);

        assert_eq!(tally.pair(48), Some(&judged.tally));
    }

    #[test]
    fn tally_judges_open_window_healthy_when_its_weak_frame_was_heard_parked() {
        let mut tally = healthy_on(48);
        window(&mut tally, 48, -80);

        // The first record after a window closed opens the next one, parked or not.
        assert_eq!(tally.add(&heard(48, 5_000, 500, -90), false), None);
        assert_eq!(window(&mut tally, 48, -80), None, "healthy, by the parked frame");
        assert_eq!(window(&mut tally, 48, -80), None, "deaf, the first in a row");

        assert!(window(&mut tally, 48, -80).is_some(), "deaf, the second");
    }

    #[test]
    fn tally_closes_no_window_when_parked() {
        let mut tally = healthy_on(48);
        window(&mut tally, 48, -80);
        tally.add(&heard(48, 600, 30, -80), true);

        for _ in 0..10 {
            assert_eq!(tally.add(&heard(48, 5_000, 500, -80), false), None);
        }

        let pair = tally.pair(48).expect("in the table");
        assert_eq!((pair.dwells, pair.frames, pair.closed), (600, 30, false));
        assert_eq!((pair.deaf_windows, pair.verdict), (1, Some(Verdict::Healthy)));
        assert!(tally.add(&heard(48, 400, 20, -80), true).is_some(), "the same window goes on");
    }

    #[test]
    fn tally_applies_each_bands_floor_when_pair_has_been_healthy() {
        for (channel, floor) in [(6, DEAF_FLOOR_2GHZ), (48, DEAF_FLOOR_5GHZ)] {
            let mut under = healthy_on(channel);
            let mut at = healthy_on(channel);
            for _ in 0..3 {
                assert_eq!(window(&mut under, channel, floor - 1), None, "{channel}");
            }
            assert_eq!(window(&mut at, channel, floor), None, "{channel}");
            assert!(window(&mut at, channel, floor).is_some(), "{channel}");
        }
    }

    #[test]
    fn tally_settles_quiet_pair_deaf_when_it_has_been_healthy() {
        let mut tally = healthy_on(48);
        let quiet = |dwells, frames| heard(48, dwells, frames, -80);

        assert_eq!(tally.add(&quiet(2_000, 5), true), None);
        assert_eq!(tally.add(&quiet(1_999, 5), true), None, "one dwell short");
        let judged = tally.add(&quiet(1, 0), true).expect("settled");

        assert_eq!(judged.tier, DeafTier::FewFrames);
        assert_eq!((judged.tally.dwells, judged.tally.frames), (2_000, 5));
    }

    #[test]
    fn tally_leaves_first_window_unjudged_when_its_weakest_frame_is_at_the_ceiling() {
        for channel in [6, 48] {
            let mut at = DeafTally::default();
            assert_eq!(window(&mut at, channel, DEAF_CEILING), None, "{channel}");
            let pair = at.pair(channel).expect("in the table");
            assert_eq!(
                (pair.closed, pair.deaf_windows, pair.verdict),
                (true, 0, None),
                "{channel}"
            );

            let mut under = DeafTally::default();
            assert!(window(&mut under, channel, DEAF_CEILING - 1).is_some(), "{channel}");
            assert_eq!(verdict_of(&under, channel), Some(Verdict::Deaf), "{channel}");
        }
    }

    #[test]
    fn tally_judges_window_on_its_own_counts_when_it_follows_a_near_only_one() {
        let mut tally = DeafTally::default();
        assert_eq!(window(&mut tally, 48, -40), None);

        // The near transmitter's 50 frames do not count toward this one's verdict.
        assert_eq!(tally.add(&heard(48, 10, 1, -80), true), None);
        let pair = tally.pair(48).expect("in the table");
        assert_eq!((pair.dwells, pair.frames, pair.closed), (10, 1, false));

        let judged = tally.add(&heard(48, 990, 49, -80), true).expect("settled");
        assert_eq!((judged.tally.dwells, judged.tally.frames), (1_000, 50));
    }

    #[test]
    fn tally_keeps_pair_healthy_when_only_near_only_windows_follow() {
        let mut tally = healthy_on(48);

        for _ in 0..10 {
            assert_eq!(window(&mut tally, 48, -40), None);
            let pair = tally.pair(48).expect("in the table");
            assert_eq!((pair.deaf_windows, pair.verdict), (0, Some(Verdict::Healthy)));
        }
    }

    #[test]
    fn tally_settles_pair_deaf_when_a_near_only_window_parts_two_deaf_ones() {
        let mut tally = healthy_on(48);

        assert_eq!(window(&mut tally, 48, -80), None);
        assert_eq!(window(&mut tally, 48, -40), None);

        assert!(window(&mut tally, 48, -80).is_some());
    }

    #[test]
    fn tally_leaves_quiet_window_unjudged_when_its_weakest_frame_is_at_the_ceiling() {
        let mut tally = DeafTally::default();

        assert_eq!(tally.add(&heard(48, 2_000, 5, DEAF_CEILING), true), None);
        assert_eq!(verdict_of(&tally, 48), None);
        assert_eq!(tally.add(&heard(48, 10, 1, -80), true), None, "a window of its own");
        let judged = tally.add(&heard(48, 1_990, 4, DEAF_CEILING - 1), true).expect("settled");

        assert_eq!(judged.tier, DeafTier::FewFrames);
        assert_eq!((judged.tally.dwells, judged.tally.frames), (2_000, 5));

        let mut under = DeafTally::default();
        assert!(under.add(&heard(48, 2_000, 5, DEAF_CEILING - 1), true).is_some());
    }

    #[test]
    fn tally_settles_first_window_at_once_when_cleared_after_a_healthy_one() {
        let mut tally = healthy_on(48);

        tally.clear();

        assert!(window(&mut tally, 48, -80).is_some());
    }
}
