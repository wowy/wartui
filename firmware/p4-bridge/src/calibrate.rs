//! The P4 has each node calibrate its receiver after every boot, one node at a time.
//!
//! The nodes are powered 100 ms apart (`src/carrier.rs`). That is close enough for one starting
//! radio to spoil the calibration another makes as it starts, and only the P4 knows when no other
//! node is calibrating. `wartui_proto::calibrate` has the reasoning and every decision, which
//! `cargo test` covers; this feeds it and sends what it asks for. It runs with no host, and without
//! power control too: nodes that restart by themselves are calibrated as well.
//!
//! **Inputs are only noted, and [`run`] acts.** A delivery outcome arrives inside a borrow of the
//! downlinks, where nothing can be queued ([`crate::fleet`] has the same rule), so every input goes
//! to the core alone and wakes [`run`] when it moved the core's deadline. Most heartbeats move
//! nothing. The core is never borrowed across an `.await`.
//!
//! **The host's own `Recalibrate` passes through** and is noted on its way ([`host_asked`]), with
//! its outcome, so the sequence keeps its distance from it. Every `Recalibrated` goes to the host
//! as any record does, whoever asked.
//!
//! **What it logs**: one line as a sequence ends, and one for each node given up on.

use core::fmt;

use embassy_futures::select::select;
use embassy_time::{Instant, Timer};
use wartui_proto::bus::{DownType, Recalibrate, Slot};
use wartui_proto::calibrate::{Ask, Calibrator, Note, Why};

use crate::carrier::{label, log};
use crate::fleet::Outcome;
use crate::{Shared, now_ms};

/// Sleep until the core's next deadline, or until an input moves it, then tick, send what it asks
/// for, and log what it has to say.
pub async fn run(shared: &Shared) -> ! {
    loop {
        let deadline = shared.calibrator.borrow().next_deadline_ms();
        match deadline {
            Some(ms) => {
                let at = Timer::at(Instant::from_millis(ms));
                select(at, shared.calibrate_wake.wait()).await;
            }
            None => shared.calibrate_wake.wait().await,
        }
        shared.calibrator.borrow_mut().on_tick(now_ms());
        let ask = shared.calibrator.borrow_mut().next_send(now_ms());
        if let Some(ask) = ask {
            send(shared, ask);
        }
        loop {
            let note = shared.calibrator.borrow_mut().take_note();
            let Some(note) = note else { break };
            say(shared, note);
        }
    }
}

/// Queue the request in its slot's downlink. A refusal is its outcome.
fn send(shared: &Shared, Ask { slot, id }: Ask) {
    let kind = DownType::Recalibrate.as_u8();
    if crate::bus::push_down(shared, slot, id, kind, &Recalibrate.encode()).is_err() {
        shared.calibrator.borrow_mut().on_undelivered(id, now_ms());
    }
}

#[inline(never)]
fn say(shared: &Shared, note: Note) {
    match note {
        Note::Settled(_) => {}
        Note::GaveUp { slot, why, .. } => {
            let (slot, why) = (label(shared, slot), Said(why));
            log(shared, format_args!("{slot} did not calibrate its receiver: {why}"));
        }
        Note::Ended { calibrated, gave_up, took_ms } => {
            let (nodes, secs, tenths) =
                (calibrated + gave_up, took_ms / 1000, took_ms % 1000 / 100);
            log(
                shared,
                format_args!("calibrated {calibrated} of {nodes} nodes in {secs}.{tenths} s"),
            );
        }
    }
}

/// Why a node was given up on, for the log.
struct Said(Why);

impl fmt::Display for Said {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            Why::RadioOff => "its radio is off",
            Why::NotCalibrated => "it tried and could not",
            Why::Undelivered => "the last request did not reach it",
            Why::Silent => "it did not answer the last request",
        })
    }
}

/// Give the core an input, and wake [`run`] when it moved the core's deadline.
fn note(shared: &Shared, input: impl FnOnce(&mut Calibrator, u64)) {
    let mut core = shared.calibrator.borrow_mut();
    let before = core.next_deadline_ms();
    input(&mut core, now_ms());
    if core.next_deadline_ms() != before {
        shared.calibrate_wake.signal(());
    }
}

/// Note a heartbeat `body` from `slot`.
#[inline(never)]
pub fn on_heartbeat(shared: &Shared, slot: Slot, body: &[u8]) {
    note(shared, |core, now| core.on_heartbeat(slot, body, now));
}

/// The slots holding a node are now `present`.
pub fn on_presence(shared: &Shared, present: u32) {
    note(shared, |core, now| core.on_presence(present, now));
}

/// Note a `Recalibrated` `body` from `slot`, whoever asked.
pub fn on_recalibrated(shared: &Shared, slot: Slot, body: &[u8]) {
    note(shared, |core, now| core.on_recalibrated(slot, body, now));
}

/// The host's own `Recalibrate`, under `id`, is on its way to `slot`.
pub fn host_asked(shared: &Shared, slot: Slot, id: u16) {
    note(shared, |core, now| core.on_host_ask(slot, id, now));
}

/// Note the outcome of send `id`, this sequence's or a host's. One that is no request's is ignored.
///
/// Safe inside a `downlinks` borrow.
pub fn on_outcome(shared: &Shared, id: u16, outcome: Outcome) {
    note(shared, |core, now| match outcome {
        Outcome::Delivered => core.on_delivered(id, now),
        Outcome::Undelivered(_) => core.on_undelivered(id, now),
    });
}
