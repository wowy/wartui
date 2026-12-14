//! The bench's load toward the host (issue #641). Throwaway, on `bench/ble-pool-mtu` alone.
//!
//! `HostToBridge::Bench` starts a load of `BenchRecord`s, and [`run`] queues them as
//! `wartui_proto::bench::Load` schedules them, whichever host owns the queue. It stops
//! [`HEADROOM`] short of a full bulk ring, so it evicts nothing and other bulk frames still fit.
//! Records bypass `Shared::push_host`, and so the SD log.
//!
//! A load ends by itself, at a `Stop`, or when the queue changes owner or is released
//! (`crate::ble::own`).

use core::cell::RefCell;

use embassy_futures::yield_now;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Timer};
use wartui_proto::bench::{Due, Load};
use wartui_proto::link::{BenchLoad, HostOwner, MAX_FRAME, encode_frame};

use crate::{Shared, now_ms};

/// What the load leaves free in the bulk ring.
const HEADROOM: usize = 64 * 1024;

/// The most records queued before the other futures get a turn.
const BATCH: usize = 4;

/// How long to wait for room, or for the next record of a slow burst. A link at 200 KB/s drains
/// 1 KB in it.
const POLL: Duration = Duration::from_millis(5);

/// The load in progress.
pub struct Bench {
    load: RefCell<Option<Load>>,
    started: Signal<NoopRawMutex, ()>,
}

impl Bench {
    pub const fn new() -> Self {
        Self { load: RefCell::new(None), started: Signal::new() }
    }
}

/// Start `load` in place of any running, or stop.
pub fn set(shared: &Shared, run: u8, load: BenchLoad) {
    *shared.bench.load.borrow_mut() = Load::start(run, load, now_ms());
    shared.bench.started.signal(());
}

/// End the load: the queue changed owner or was released.
pub fn end(shared: &Shared) {
    *shared.bench.load.borrow_mut() = None;
}

/// Queue the running load's records forever.
pub async fn run(shared: &Shared) -> ! {
    loop {
        if shared.bench.load.borrow().is_none() {
            shared.bench.started.wait().await;
            continue;
        }
        let mut more = true;
        for _ in 0..BATCH {
            more = push(shared);
            if !more {
                break;
            }
        }
        if more {
            yield_now().await;
        } else {
            Timer::after(POLL).await;
        }
    }
}

/// Queue one record if one is due and fits, and whether to try again at once.
///
/// Out of line, with the record and its frame, to keep both out of [`run`]'s future.
#[inline(never)]
fn push(shared: &Shared) -> bool {
    let mut held = shared.bench.load.borrow_mut();
    let Some(load) = held.as_mut() else { return false };
    let writer = match shared.owner.get().owner() {
        HostOwner::Usb => &shared.pushed,
        HostOwner::Bluetooth => &shared.wake_link,
        HostOwner::None => {
            *held = None;
            return false;
        }
    };
    let now = now_ms();
    match load.due(now) {
        Due::Now => {}
        Due::In(_) => return false,
        Due::Over => {
            *held = None;
            return false;
        }
    }
    let mut host = shared.host.borrow_mut();
    let limit = host.bulk_capacity().saturating_sub(HEADROOM);
    // A frame sits behind the ring's two-byte length.
    if host.bulk_len() + 2 + MAX_FRAME > limit {
        return false;
    }
    let mut frame = [0; MAX_FRAME];
    // Every `BridgeToHost` fits `MAX_FRAME`.
    let Ok(len) = encode_frame(&load.record(now), &mut frame) else { return false };
    let queued = host.push_bulk_within(&frame[..len], limit);
    if queued {
        load.sent(now);
        writer.signal(());
    }
    queued
}
