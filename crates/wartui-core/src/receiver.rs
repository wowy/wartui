//! What the host writes to a GPS receiver on one of its own ports to set its rate and its
//! sentences, in every dialect wartui speaks.
//!
//! **Every dialect goes, and each receiver ignores what it does not speak.** A host port says
//! nothing about the receiver behind it, and asking first would cost a round trip per dialect on
//! every open. So [`host_config`] writes them all: an M9 or M10 takes `CFG-VALSET`, a u-blox 6, 7
//! or M8 takes the legacy `CFG-MSG` and `CFG-RATE`, a MediaTek takes `PMTK314` and `PMTK220`, and
//! an Airoha (Quectel's LC29H) takes `PAIR062` and `PAIR050`. A u-blox refuses another
//! generation's frames with a NAK, which the reader logs at `debug`. A MediaTek or an Airoha drops
//! binary, and an Airoha answers a `PMTK` with a `$PAIR001` refusal, which the reader takes as an
//! ordinary sentence. Any other receiver keeps its own rate. The reader writes the frames one at a
//! time, with the line idle between them (`wartui_desktop::gps`).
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
//! those still on, it would send more than its line carries, and drop sentences.
//!
//! **The rate is capped by the line** ([`rate_for`]). A line at `baud` carries `baud / 10` bytes a
//! second, and the rate written is the highest whose sentences fill at most
//! [`LINE_SHARE_PERCENT`] of it, leaving room for the jitter of a receiver's output. A fix costs
//! [`FIX_BYTES`], and the sky, while it is wanted, [`SKY_BYTES`] a second whatever the rate,
//! since it goes once a second. A receiver whose line overruns drops sentences, and the view would
//! then name a rate asked that wartui made it miss. A receiver on its own USB ignores the baud, so
//! it gets the cap of the rate the search settled on: the ladder's first rung, 115200
//! (`wartui_desktop::discover::BAUD_LADDER`), which holds no rate below the highest.

use crate::nmea::{pair050, pair062, pmtk220, pmtk314};
use crate::ubx::{self, RATE_HZ, Sentence, cfg_msg, cfg_rate, valset_host_rate, valset_host_usb};

/// The bytes of one fix: a `GGA` and an `RMC`, with their line ends.
pub const FIX_BYTES: u32 = 150;

/// The bytes of a second's `GSA` and `GSV` across several constellations, with their line ends.
pub const SKY_BYTES: u32 = 1_000;

/// The share of a line's bytes a second the sentences may fill, in percent.
pub const LINE_SHARE_PERCENT: u32 = 80;

/// The rate written to a receiver asked for `rate_hz` on a line at `baud`, with its sky while
/// `sky`: clamped to [`RATE_HZ`], then the highest whose sentences fit the line, and never below
/// 1 Hz.
#[must_use]
pub fn rate_for(rate_hz: u8, baud: u32, sky: bool) -> u8 {
    let rate = ubx::clamp_rate(rate_hz);
    // Ten bits a byte on the line: a start bit, eight data bits and a stop bit.
    let budget = baud / 10 * LINE_SHARE_PERCENT / 100;
    let room = budget.saturating_sub(if sky { SKY_BYTES } else { 0 });
    let fits = u8::try_from(room / FIX_BYTES).unwrap_or(u8::MAX);
    rate.min(fits).max(*RATE_HZ.start())
}

/// The frames that set a host receiver on a line at `baud` to `rate_hz` ([`rate_for`]), with
/// `GSA` and `GSV` once a second while `sky` is set, in the order they are written.
#[must_use]
pub fn host_config(rate_hz: u8, sky: bool, baud: u32) -> Vec<Vec<u8>> {
    let rate = rate_for(rate_hz, baud, sky);
    let mut frames = vec![valset_host_usb(rate, sky), valset_host_rate(rate, sky)];
    frames.extend(Sentence::ALL.map(|sentence| cfg_msg(sentence, sentence.every(rate, sky))));
    frames.push(cfg_rate(rate));
    frames.push(pmtk314(rate, sky));
    frames.push(pmtk220(rate));
    frames.extend(Sentence::ALL.map(|sentence| pair062(sentence, sentence.every(rate, sky))));
    frames.push(pair050(rate));
    frames
}
