//! The bench's build switches and its count of received ACL packets (issue #641). Throwaway, on
//! `bench/ble-pool-mtu` alone.
//!
//! Two variables change the image when it builds, and `firmware/radio-image` passes both on:
//!
//! - `WARTUI_BENCH_FIRST_MBUF_ONLY=1` makes the vendored esp-radio copy only the first buffer of a
//!   chained ACL packet, as 1.0.0-beta.1 did (`firmware/vendor-esp-radio/src/ble/npl/mod.rs`);
//! - `WARTUI_BENCH_DROP_HOST_BYTES_EVERY=N` discards every Nth `Down::HostBytes` unread, as though
//!   the UART had lost it.
//!
//! [`say`] sends the host one line once the P4 has said hello, and again as the counts change:
//!
//! ```text
//! acl 1234 max 255; chained 12 193-198; hci 251x24; mtu 247; up 61 s
//! ```
//!
//! Every length counts the packet's 4-byte ACL header, the counts run from the C6's boot, and
//! `hci` is the controller's own limit on an outgoing packet's data. A build with a switch names it
//! at the line's end: `FIRST-MBUF`, `DROP/50`.

use core::cell::Cell;

use embassy_time::{Duration, Instant};
use esp_radio::ble::{BENCH_FIRST_MBUF_ONLY, BenchRx, bench_rx};
use wartui_proto::ble::ATT_MTU;
use wartui_proto::config::env_usize;

use crate::link::Shared;

/// Which `Down::HostBytes` are discarded: every Nth, or none at 0.
const DROP_EVERY: usize = env_usize(option_env!("WARTUI_BENCH_DROP_HOST_BYTES_EVERY"), 0);

/// How often a change in the count of packets is said.
const SAY_EVERY: Duration = Duration::from_secs(5);

/// The least time between two lines when the count of chained packets changes.
const SAY_CHAINED_EVERY: Duration = Duration::from_secs(1);

/// What the bench keeps beside the link's state.
pub struct Bench {
    /// `Down::HostBytes` seen since the last one discarded.
    seen: Cell<usize>,
    /// The counts last said, and when, or `None` before the first line.
    said: Cell<Option<(BenchRx, Instant)>>,
    /// The controller's limit on an outgoing ACL packet's data, and how many it holds. Zeros until
    /// it has answered.
    hci: Cell<(u16, u8)>,
}

impl Bench {
    pub const fn new() -> Self {
        Self { seen: Cell::new(0), said: Cell::new(None), hci: Cell::new((0, 0)) }
    }

    /// Keep what the controller answered `LE Read Buffer Size` with.
    pub fn note_hci(&self, data_len: u16, packets: u8) {
        self.hci.set((data_len, packets));
    }

    /// Count one `Down::HostBytes`, and whether it is one to discard.
    pub fn discards(&self) -> bool {
        if DROP_EVERY == 0 {
            return false;
        }
        let seen = self.seen.get() + 1;
        self.seen.set(if seen == DROP_EVERY { 0 } else { seen });
        seen == DROP_EVERY
    }
}

/// Say the counts when they are due: the first time, [`SAY_CHAINED_EVERY`] after the last line
/// when a packet has chained since, and [`SAY_EVERY`] after it when any has arrived.
pub fn say(shared: &Shared) {
    let bench = &shared.bench;
    let now = bench_rx();
    let due = match bench.said.get() {
        None => true,
        Some((said, _)) if said == now => false,
        Some((said, at)) => {
            let every = if said.chained == now.chained { SAY_EVERY } else { SAY_CHAINED_EVERY };
            at.elapsed() >= every
        }
    };
    if !due {
        return;
    }
    bench.said.set(Some((now, Instant::now())));
    line(shared, now);
}

/// Out of line, to keep the formatting off the reader's frame.
#[inline(never)]
fn line(shared: &Shared, now: BenchRx) {
    let BenchRx { packets, chained, chained_min, chained_max, longest } = now;
    let (data_len, count) = shared.bench.hci.get();
    let up = Instant::now().as_secs();
    let first = if BENCH_FIRST_MBUF_ONLY { " FIRST-MBUF" } else { "" };
    // A line holds 96 bytes, and the switches are at its end.
    let head = format_args!(
        "acl {packets} max {longest}; chained {chained} {chained_min}-{chained_max}; \
         hci {data_len}x{count}; mtu {ATT_MTU}; up {up} s{first}"
    );
    if DROP_EVERY == 0 {
        shared.log(head);
    } else {
        shared.log(format_args!("{head} DROP/{DROP_EVERY}"));
    }
}
