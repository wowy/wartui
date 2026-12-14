//! The bench's hold on the size of writes to Down (issue #641). Throwaway, on
//! `bench/ble-pool-mtu` alone.
//!
//! [`set_write_sizes`] makes every later Bluetooth connection cut its frames into writes of a given
//! size, or of each size of a range in turn, one size a write group, in place of
//! [`DOWN_VALUE_MAX`]. [`full_writes`] counts the writes of each size that went out whole, leaving
//! out a group's last, which carries the remainder.
//!
//! [`DOWN_VALUE_MAX`]: wartui_proto::ble::DOWN_VALUE_MAX

use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// The longest write counted: an ATT PDU of 255 bytes' value.
const SIZES: usize = 253;

/// The range, `0` when the transport chooses.
static FIRST: AtomicUsize = AtomicUsize::new(0);
static LAST: AtomicUsize = AtomicUsize::new(0);

static FULL: [AtomicU32; SIZES] = [const { AtomicU32::new(0) }; SIZES];

/// Cut every later connection's frames into writes of `sizes` bytes, each size for one group, up
/// to what the connection's MTU carries.
pub fn set_write_sizes(sizes: RangeInclusive<usize>) {
    LAST.store(*sizes.end(), Ordering::Relaxed);
    FIRST.store(*sizes.start(), Ordering::Relaxed);
}

/// The sizes [`set_write_sizes`] set, if it was called.
pub(crate) fn write_sizes() -> Option<RangeInclusive<usize>> {
    let first = FIRST.load(Ordering::Relaxed);
    (first > 0).then(|| first..=LAST.load(Ordering::Relaxed))
}

/// Count a write of `len` bytes that was not its group's last.
pub(crate) fn note_full(len: usize) {
    if let Some(count) = FULL.get(len) {
        count.fetch_add(1, Ordering::Relaxed);
    }
}

/// How many writes of `len` bytes have gone out since the process started, a group's last not
/// counted.
#[must_use]
pub fn full_writes(len: usize) -> u32 {
    FULL.get(len).map_or(0, |count| count.load(Ordering::Relaxed))
}
