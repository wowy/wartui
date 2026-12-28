//! The P4's calibration sequence: which node calibrates its receiver, and when.
//!
//! **Why.** The PHY library calibrates a node's receiver as its radio starts, and a neighbor doing
//! the same at that moment spoils it. The node then misses weak frames on most channels for the
//! whole boot, and nothing it can read says so. The carrier's nodes are powered 100 ms apart, so
//! their radios still start close enough together that any of them may come up that way.
//! Calibrating again cures it, but only while no other node calibrates
//! (`docs/deaf-calibration-findings.md`). A node cannot tell when another does, so the P4 asks each
//! of them, one at a time, after every boot.
//!
//! [`Calibrator`] is a pure state machine shaped like [`crate::fleet::Fleet`]: inputs carry
//! `now_ms`, and the driver pulls the request to send ([`Calibrator::next_send`]), when to look
//! again ([`Calibrator::next_deadline_ms`]) and what to log ([`Calibrator::take_note`]). Pull, not
//! return, because the P4 answers a send inside a borrow of its downlinks, where it cannot queue
//! another. It allocates nothing and reads no clock.
//!
//! - **Each new boot of a node owes its slot one calibration**, with fresh tries. A boot is a
//!   heartbeat from a slot not heard in this P4 life, from another MAC, with a counter below the
//!   last, with another reset cause, or with a lower [`handler_max_us`], a maximum since boot that
//!   falls only at a restart. The last two find a restart whose first heartbeats went unheard until
//!   its counter had passed the old one. A P4 that restarts under running nodes knows nothing of
//!   them, so it has each calibrate again, which harms no healthy one.
//! - **Only a node that speaks [`NODE_VERSION`] and has its radio on is owed one.** Another
//!   version may calibrate by itself, or not know the request. A heartbeat that does not decode is
//!   no node to ask, and the slot is forgotten.
//! - **An absent slot keeps its debt**, and is passed over, at no try, until it is present again.
//! - **None is asked while another may be booting**: [`QUIET_MS`] after the last boot heard, but no
//!   longer than [`QUIET_MAX_MS`] after the first boot of its burst. Boots less than [`QUIET_MS`]
//!   apart are one burst. The limit is the burst's and not the sequence's, which an updating node
//!   holds open for its whole update: the nodes that then reboot together get their quiet time.
//! - **One request at a time, [`GAP_MS`] apart.** A request ends on its answer, on the bus saying
//!   it was not delivered, on its node's restart, or on silence: [`ANSWER_MS`] after its delivery,
//!   and [`OUTCOME_MS`] with no word from the bus. A request still in a downlink holds the
//!   sequence, since its node may calibrate whenever it lands.
//! - **The slot asked least goes next, then the lowest.** Requests are counted over the sequence
//!   and not per boot, or a node that keeps restarting would go first every time.
//! - **The host's requests count.** A run asks a node it finds deaf (`wartui_core::engine`'s
//!   `deaf`). The sequence waits for that one to end as it does for its own.
//! - **[`Recalibration::Calibrated`] settles the slot, whoever asked and however late.** A radio
//!   that is off settles it too, as given up on. A failed calibration, a request not delivered and
//!   silence each spend one of [`TRIES`]. A node that is updating spends none: it is asked again
//!   until its update ends. Each waits [`RETRY_MS`].
//!
//! **Send ids are [`CALIBRATE_ID`] and up**, the top of the P4's range, which the planner leaves
//! free, so the driver tells whose outcome it holds by the id alone.
//!
//! [`handler_max_us`]: crate::bus::NodeBus::handler_max_us
//! [`NODE_VERSION`]: crate::bus::NODE_VERSION

use heapless::Deque;

use crate::bus::{Heartbeat, MAX_SLOTS, Recalibrated, Recalibration, Slot};
use crate::fleet::CALIBRATE_ID;
use crate::mac::Mac;
use crate::reset::ResetCause;

/// How long after the last boot heard the first request goes, so that no node is still starting.
/// The P4 powers the last of 14 nodes 1.3 s after the first, and a node boots in under a second, so
/// every radio has started by then, even one not heard yet.
pub const QUIET_MS: u64 = 3_000;

/// The longest a burst of boots, each heard less than [`QUIET_MS`] after the one before, holds the
/// sequence back, from the first of them.
///
/// A node that keeps restarting that fast would otherwise hold it for good, and every other node
/// would stay as it came up. Nodes the P4 powers in turn are heard within a few seconds of each
/// other, so only such a node reaches this. Past it, the others risk a spoiled calibration rather
/// than none. A node that restarts more slowly leaves the sequence time between its boots.
pub const QUIET_MAX_MS: u64 = 10_000;

/// The least time between the end of one request and the next.
pub const GAP_MS: u64 = 500;

/// How long a node that took a request has to answer. It answers after the dwell or the Bluetooth
/// scan it is in, and a calibration takes about 36 ms.
pub const ANSWER_MS: u64 = 2_000;

/// The longest wait for the bus to say what became of a request. The bus answers every record
/// within a few seconds, so this only bounds a fault.
pub const OUTCOME_MS: u64 = 10_000;

/// The least time before the same node is asked again.
pub const RETRY_MS: u64 = 2_000;

/// Tries a boot's calibration gets before the slot is given up on.
pub const TRIES: u8 = 5;

/// The [`Note`]s held for a driver that has yet to take them. One input makes two at most, and the
/// driver takes them after each.
const NOTES: usize = 8;

/// Why a slot was given up on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The node's radio is off until it restarts.
    RadioOff,
    /// The node tried, and its receiver did not calibrate.
    NotCalibrated,
    /// The request did not reach the node.
    Undelivered,
    /// The node did not answer.
    Silent,
}

/// What the sequence has to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    /// The node in this slot calibrated.
    Settled(Slot),
    /// The slot is given up on until its node restarts.
    GaveUp {
        /// Where the node sits.
        slot: Slot,
        /// What came of the last try.
        why: Why,
        /// The tries it was given.
        tries: u8,
    },
    /// No present node is owed a calibration any more.
    Ended {
        /// How many calibrated.
        calibrated: u8,
        /// How many were given up on.
        gave_up: u8,
        /// From the first request to the end of the last, in milliseconds.
        took_ms: u64,
    },
}

/// A `Recalibrate` to send, and the id its outcome comes back under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ask {
    /// Where it goes.
    pub slot: Slot,
    /// The id [`Calibrator::on_delivered`] and [`Calibrator::on_undelivered`] name it by.
    pub id: u16,
}

/// A request with no answer yet.
#[derive(Debug, Clone, Copy)]
struct Flight {
    id: u16,
    asked_ms: u64,
    delivered: bool,
    /// When it is given up on.
    until_ms: u64,
}

impl Flight {
    const fn new(id: u16, now_ms: u64) -> Self {
        Self { id, asked_ms: now_ms, delivered: false, until_ms: now_ms + OUTCOME_MS }
    }

    /// Whether the bus has yet to say what became of `id`, and this is it. An id says nothing once
    /// it is answered: its sender may use it again.
    const fn awaits(&self, id: u16) -> bool {
        self.id == id && !self.delivered
    }
}

/// What the sequence knows of one slot.
#[derive(Debug, Clone, Copy)]
struct Entry {
    /// The MAC its last heartbeat named, or `None` before one.
    mac: Option<Mac>,
    counter: u32,
    cause: ResetCause,
    handler_max_us: u16,
    /// Tries spent since the node booted.
    tries: u8,
    /// Requests sent in this sequence.
    asked: u16,
    /// When it may be asked again.
    retry_ms: u64,
    /// The host's request, while it has no answer.
    host: Option<Flight>,
}

impl Entry {
    const EMPTY: Self = Self {
        mac: None,
        counter: 0,
        cause: ResetCause::Unknown,
        handler_max_us: 0,
        tries: 0,
        asked: 0,
        retry_ms: 0,
        host: None,
    };
}

/// Boots each heard less than [`QUIET_MS`] after the one before.
#[derive(Debug, Clone, Copy)]
struct Burst {
    first_ms: u64,
    last_ms: u64,
}

/// The P4's calibration sequence. See the module documentation.
#[derive(Debug, Clone)]
pub struct Calibrator {
    entries: [Entry; MAX_SLOTS],
    /// Bit n for slot byte n: the slot holds a node.
    present: u32,
    /// Bit n for slot byte n: the slot is owed a calibration.
    owed: u32,
    /// The sequence's own request, while it has no answer.
    ours: Option<(Slot, Flight)>,
    /// The last burst of boots heard, or `None` before one.
    burst: Option<Burst>,
    /// When the sequence first had a present node to ask, or `None` between sequences.
    since_ms: Option<u64>,
    /// When its first request went.
    first_ms: Option<u64>,
    /// When a request last ended, whoever sent it.
    ended_ms: Option<u64>,
    calibrated: u8,
    gave_up: u8,
    /// The low bits of the next send id.
    next_id: u8,
    notes: Deque<Note, NOTES>,
}

impl Default for Calibrator {
    fn default() -> Self {
        Self::new()
    }
}

impl Calibrator {
    /// A sequence that has heard no node.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: [Entry::EMPTY; MAX_SLOTS],
            present: 0,
            owed: 0,
            ours: None,
            burst: None,
            since_ms: None,
            first_ms: None,
            ended_ms: None,
            calibrated: 0,
            gave_up: 0,
            next_id: 0,
            notes: Deque::new(),
        }
    }

    /// A heartbeat `body` arrived from `slot`. It counts as presence, as it does for the planner.
    pub fn on_heartbeat(&mut self, slot: Slot, body: &[u8], now_ms: u64) {
        self.present |= slot.bit();
        let index = usize::from(slot.as_u8());
        let Ok(beat) = Heartbeat::decode(body) else {
            self.end_flights(slot, now_ms);
            self.owed &= !slot.bit();
            self.entries[index] = Entry { asked: self.entries[index].asked, ..Entry::EMPTY };
            self.settle(now_ms);
            return;
        };
        let last = self.entries[index];
        let booted = last.mac != Some(beat.mac)
            || beat.counter < last.counter
            || beat.reset_cause != last.cause
            || beat.bus.handler_max_us < last.handler_max_us;
        let drivable = beat.capabilities.version.compat_with_host().drivable();
        if booted {
            let first_ms = self
                .burst
                .filter(|burst| now_ms < burst.last_ms + QUIET_MS)
                .map_or(now_ms, |burst| burst.first_ms);
            self.burst = Some(Burst { first_ms, last_ms: now_ms });
            // Whatever was asked, the life that was asked is over.
            self.end_flights(slot, now_ms);
            self.owed &= !slot.bit();
            if drivable && !beat.capabilities.radio_off {
                self.owed |= slot.bit();
            }
            self.entries[index] = Entry { asked: last.asked, ..Entry::EMPTY };
        } else if beat.capabilities.radio_off {
            self.give_up(slot, Why::RadioOff);
        }
        let entry = &mut self.entries[index];
        entry.mac = Some(beat.mac);
        entry.counter = beat.counter;
        entry.cause = beat.reset_cause;
        entry.handler_max_us = beat.bus.handler_max_us;
        self.settle(now_ms);
    }

    /// The slots holding a node are now `present`, bit n for slot byte n.
    pub fn on_presence(&mut self, present: u32, now_ms: u64) {
        self.present = present;
        self.settle(now_ms);
    }

    /// The host's own `Recalibrate`, under `id`, is on its way to `slot`. Its outcome comes back
    /// through [`Self::on_delivered`] or [`Self::on_undelivered`], as the sequence's own does.
    pub fn on_host_ask(&mut self, slot: Slot, id: u16, now_ms: u64) {
        self.entries[usize::from(slot.as_u8())].host = Some(Flight::new(id, now_ms));
        self.settle(now_ms);
    }

    /// Request `id` reached its node, which has [`ANSWER_MS`] to answer. An id that names no
    /// request is ignored.
    pub fn on_delivered(&mut self, id: u16, now_ms: u64) {
        let ours = self.ours.as_mut().map(|(_, flight)| flight);
        let hosts = self.entries.iter_mut().filter_map(|entry| entry.host.as_mut());
        if let Some(flight) = ours.into_iter().chain(hosts).find(|flight| flight.awaits(id)) {
            flight.delivered = true;
            flight.until_ms = now_ms + ANSWER_MS;
        }
    }

    /// Request `id` did not reach its node. An id that names no request is ignored.
    pub fn on_undelivered(&mut self, id: u16, now_ms: u64) {
        if self.ours.is_some_and(|(_, flight)| flight.awaits(id)) {
            self.fail(Why::Undelivered, now_ms);
        }
        for entry in &mut self.entries {
            if entry.host.is_some_and(|flight| flight.awaits(id)) {
                entry.host = None;
                self.ended_ms = Some(now_ms);
            }
        }
        self.settle(now_ms);
    }

    /// A `Recalibrated` `body` arrived from `slot`.
    ///
    /// With both the host's request and the sequence's out to one node, the answer is the older
    /// one's, since delivery toward a node is in order. One answer for the two leaves the newer to
    /// its timeout.
    pub fn on_recalibrated(&mut self, slot: Slot, body: &[u8], now_ms: u64) {
        let Ok(answer) = Recalibrated::decode(body) else { return };
        // Even a late one says that its node just calibrated.
        self.ended_ms = Some(now_ms);
        let index = usize::from(slot.as_u8());
        if self.entries[index].mac != Some(answer.mac) {
            return;
        }
        let ours = self.ours.filter(|(asked, _)| *asked == slot).map(|(_, flight)| flight);
        let host = self.entries[index].host;
        let is_ours = match (ours, host) {
            (Some(ours), Some(host)) => ours.asked_ms <= host.asked_ms,
            (ours, _) => ours.is_some(),
        };
        if !is_ours {
            self.entries[index].host = None;
        }
        match answer.result {
            Recalibration::Calibrated => {
                if is_ours {
                    self.ours = None;
                }
                if self.owed & slot.bit() != 0 {
                    self.owed &= !slot.bit();
                    self.calibrated = self.calibrated.saturating_add(1);
                    self.note(Note::Settled(slot));
                }
            }
            Recalibration::RadioOff => {
                if is_ours {
                    self.ours = None;
                }
                self.give_up(slot, Why::RadioOff);
            }
            Recalibration::NotCalibrated if is_ours => self.fail(Why::NotCalibrated, now_ms),
            Recalibration::Updating if is_ours => {
                self.ours = None;
                self.entries[index].retry_ms = now_ms + RETRY_MS;
            }
            Recalibration::NotCalibrated | Recalibration::Updating => {}
        }
        self.settle(now_ms);
    }

    /// The P4 clock reached `now_ms`: give up on requests with no answer.
    pub fn on_tick(&mut self, now_ms: u64) {
        if self.ours.is_some_and(|(_, flight)| now_ms >= flight.until_ms) {
            self.fail(Why::Silent, now_ms);
        }
        for entry in &mut self.entries {
            if entry.host.is_some_and(|flight| now_ms >= flight.until_ms) {
                entry.host = None;
                self.ended_ms = Some(now_ms);
            }
        }
        self.settle(now_ms);
    }

    /// The earliest P4 time at which [`Self::on_tick`] or [`Self::next_send`] acts, or `None` while
    /// nothing waits on the clock. A caller sleeps until then instead of polling.
    #[must_use]
    pub fn next_deadline_ms(&self) -> Option<u64> {
        self.flights().map(|flight| flight.until_ms).min().or_else(|| {
            let gate = self.gate_ms()?;
            self.servable().map(|slot| gate.max(self.entry(slot).retry_ms)).min()
        })
    }

    /// The request to send now, if one is due. A caller sends it, answers its id, and asks again.
    pub fn next_send(&mut self, now_ms: u64) -> Option<Ask> {
        if self.flights().next().is_some() || now_ms < self.gate_ms()? {
            return None;
        }
        // The lowest slot of those asked least, since `min_by_key` keeps the first.
        let slot = self
            .servable()
            .filter(|&slot| now_ms >= self.entry(slot).retry_ms)
            .min_by_key(|&slot| self.entry(slot).asked)?;
        let id = CALIBRATE_ID | u16::from(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        let entry = &mut self.entries[usize::from(slot.as_u8())];
        entry.asked = entry.asked.saturating_add(1);
        self.first_ms.get_or_insert(now_ms);
        self.ours = Some((slot, Flight::new(id, now_ms)));
        Some(Ask { slot, id })
    }

    /// The oldest thing to say that was not taken yet.
    pub fn take_note(&mut self) -> Option<Note> {
        self.notes.pop_front()
    }

    fn entry(&self, slot: Slot) -> &Entry {
        &self.entries[usize::from(slot.as_u8())]
    }

    /// The present slots owed a calibration, ascending.
    fn servable(&self) -> impl Iterator<Item = Slot> {
        let mask = self.owed & self.present;
        (0..MAX_SLOTS as u8).filter_map(Slot::from_u8).filter(move |slot| mask & slot.bit() != 0)
    }

    /// Every request with no answer yet.
    fn flights(&self) -> impl Iterator<Item = Flight> {
        let hosts = self.entries.iter().filter_map(|entry| entry.host);
        self.ours.map(|(_, flight)| flight).into_iter().chain(hosts)
    }

    /// The earliest any node may be asked, or `None` between sequences.
    fn gate_ms(&self) -> Option<u64> {
        let burst = self.since_ms.and(self.burst)?;
        let quiet = (burst.last_ms + QUIET_MS).min(burst.first_ms + QUIET_MAX_MS);
        Some(self.ended_ms.map_or(quiet, |ended| quiet.max(ended + GAP_MS)))
    }

    /// End every request to `slot`, whose node restarted or is no node to ask.
    fn end_flights(&mut self, slot: Slot, now_ms: u64) {
        let ours = self.ours.take_if(|(asked, _)| *asked == slot).is_some();
        let host = self.entries[usize::from(slot.as_u8())].host.take().is_some();
        if ours || host {
            self.ended_ms = Some(now_ms);
        }
    }

    /// End the sequence's own request, which came to nothing, at the cost of a try.
    fn fail(&mut self, why: Why, now_ms: u64) {
        let Some((slot, _)) = self.ours.take() else { return };
        self.ended_ms = Some(now_ms);
        let entry = &mut self.entries[usize::from(slot.as_u8())];
        entry.tries = entry.tries.saturating_add(1);
        entry.retry_ms = now_ms + RETRY_MS;
        if entry.tries >= TRIES {
            self.give_up(slot, why);
        }
    }

    /// Give up on `slot`, if it is owed a calibration.
    fn give_up(&mut self, slot: Slot, why: Why) {
        if self.owed & slot.bit() == 0 {
            return;
        }
        self.owed &= !slot.bit();
        self.gave_up = self.gave_up.saturating_add(1);
        self.note(Note::GaveUp { slot, why, tries: self.entry(slot).tries });
    }

    fn note(&mut self, note: Note) {
        // A driver that takes none loses the newest: they are only for a log.
        let _ = self.notes.push_back(note);
    }

    /// Begin a sequence once a present node is owed a calibration, and end it once none is and its
    /// last request has ended.
    fn settle(&mut self, now_ms: u64) {
        if self.owed & self.present != 0 {
            self.since_ms.get_or_insert(now_ms);
            return;
        }
        if self.ours.is_some() || self.since_ms.take().is_none() {
            return;
        }
        for entry in &mut self.entries {
            entry.asked = 0;
        }
        let first = self.first_ms.take();
        let (calibrated, gave_up) =
            (core::mem::take(&mut self.calibrated), core::mem::take(&mut self.gave_up));
        // Nodes that left before any was served are no news.
        if calibrated != 0 || gave_up != 0 {
            let took_ms =
                first.zip(self.ended_ms).map_or(0, |(first, ended)| ended.saturating_sub(first));
            self.note(Note::Ended { calibrated, gave_up, took_ms });
        }
    }
}
