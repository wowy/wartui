//! What the host writes to a GPS receiver on one of its own ports to set its rate and its
//! sentences, in every dialect wartui speaks.
//!
//! **Every dialect goes, and each receiver ignores what it does not speak.** A host port says
//! nothing about the receiver behind it, and asking first would cost a round trip per dialect on
//! every open. So [`host_config`] writes them all: an M9 or M10 takes `CFG-VALSET`, a u-blox 6, 7
//! or M8 takes the legacy `CFG-MSG` and `CFG-RATE`, and a MediaTek takes `PMTK314` and `PMTK220`.
//! A u-blox refuses another generation's frames with a NAK, which the reader logs at `debug`, and
//! a MediaTek drops binary it cannot parse. Any other receiver keeps its own rate.
//!
//! **Two `VALSET`s, not one.** The USB keys ride apart from UART1's, since a receiver refuses a
//! `VALSET` naming a key it lacks, and an M10 has no USB. Neither turns UART1's output off, as the
//! device's [`crate::ubx::valset_rate`] does: UART1 is the port a puck's serial chip reads, so that
//! frame never goes to a host receiver.
//!
//! **The ports nobody reads send no NMEA** (I2C in the `VALSET`; I2C, UART2 and SPI in `CFG-MSG`):
//! a receiver's ports share its transmit buffers, and an unread port's backlog at 5 Hz takes them
//! from the port that is read.
//!
//! **The sentence set is cut before the rate goes up.** Within each dialect the sentences come
//! first and the rate last, and the USB `VALSET`, which carries no rate, goes before the one that
//! does. A receiver at its power-up default sends GSA, GSV, GLL and VTG too; raised to 5 Hz with
//! those still on, it would send more than a 9600 baud line carries, and drop sentences.
//!
//! **The rate is capped by the line.** At 9600 baud, GGA and RMC at 5 Hz are about 725 bytes a
//! second of the 960 the line carries. Below 9600 the cap is [`SLOW_LINE_RATE_HZ`]. A USB receiver
//! reports a nominal baud, so it gets the cap of the rate the search settled on.

use crate::nmea::{pmtk220, pmtk314};
use crate::ubx::{RATE_HZ, Sentence, cfg_msg, cfg_rate, valset_host_rate, valset_host_usb};

/// The slowest line that carries [`RATE_HZ`]'s top rate.
pub const FULL_RATE_BAUD: u32 = 9_600;

/// The fastest rate written to a receiver on a line slower than [`FULL_RATE_BAUD`].
pub const SLOW_LINE_RATE_HZ: u8 = 2;

/// The rate written to a receiver asked for `rate_hz` on a line at `baud`: clamped to
/// [`RATE_HZ`], then capped by the line.
#[must_use]
pub fn rate_for(rate_hz: u8, baud: u32) -> u8 {
    let rate = rate_hz.clamp(*RATE_HZ.start(), *RATE_HZ.end());
    if baud < FULL_RATE_BAUD { rate.min(SLOW_LINE_RATE_HZ) } else { rate }
}

/// The frames that set a host receiver on a line at `baud` to `rate_hz` ([`rate_for`]), with
/// `GSA` and `GSV` once a second while `sky` is set, in the order they are written.
#[must_use]
pub fn host_config(rate_hz: u8, sky: bool, baud: u32) -> Vec<Vec<u8>> {
    let rate = rate_for(rate_hz, baud);
    let mut frames = vec![valset_host_usb(rate, sky), valset_host_rate(rate, sky)];
    frames.extend(Sentence::ALL.map(|sentence| cfg_msg(sentence, sentence.every(rate, sky))));
    frames.push(cfg_rate(rate));
    frames.push(pmtk314(rate, sky));
    frames.push(pmtk220(rate));
    frames
}
