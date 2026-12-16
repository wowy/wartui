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
//! **A u-blox sends NMEA on the port the host reads, and on no other** ([`ReceiverLink`]). Its
//! ports share its transmit buffers, so an unread port's backlog takes them from the read one: an
//! M8 read over its own USB that also sends on UART1, at its default 9600 baud, falls behind there
//! with the sky on, and the USB stream drops sentences. The host tells the two apart by the USB
//! vendor ID: a u-blox's own USB shows u-blox's, and a puck behind a USB-to-UART chip shows the
//! chip's. So UART1 gets the sentences over a serial link and USB over the u-blox's own, and I2C,
//! UART2 and SPI get none.
//!
//! **Two `VALSET`s, not one.** The USB keys ride apart from UART1's, since a receiver refuses a
//! `VALSET` naming a key it lacks, and an M10 has no USB. Neither turns UART1's output protocols
//! off, as the device's [`crate::ubx::valset_rate`] does: UART1 is the port a puck's serial chip
//! reads, so that frame never goes to a host receiver.
//!
//! **The sentence set is cut before the rate goes up.** Within each dialect the sentences come
//! first and the rate last, and the USB `VALSET`, which carries no rate, goes before the one that
//! does. A receiver at its power-up default sends GSA, GSV, GLL and VTG too; raised to 5 Hz with
//! those still on, it would send more than its line carries, and drop sentences.
//!
//! **Over a serial link the rate is capped by the line** ([`rate_for`]). A line at `baud` carries
//! `baud / 10` bytes a second, and the rate written is the highest whose sentences fill at most
//! [`LINE_SHARE_PERCENT`] of it, leaving room for the jitter of a receiver's output. A fix costs
//! [`FIX_BYTES`], and the sky, while it is wanted, [`SKY_BYTES`] a second whatever the rate,
//! since it goes once a second. A receiver whose line overruns drops sentences, and the view would
//! then name a rate asked that wartui made it miss. At 9600 baud or below with the sky on, 1 Hz
//! still overruns the line, and it is written anyway: that set is less than the receiver's own
//! power-up output, which adds `GLL` and `VTG`, and nothing lower is left without hiding the sky
//! the operator opened the screen for. A u-blox on its own USB has no line, so its rate is only
//! clamped to [`RATE_HZ`] whatever baud the search settled on.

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

/// Which of a host receiver's ports the host reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverLink {
    /// A u-blox's own USB, told by its vendor ID. No line lies between it and the host, so the baud
    /// caps nothing.
    OwnUsb,
    /// A serial line: UART1 behind a USB-to-UART chip, or any receiver not known to be a u-blox
    /// on its own USB. The baud caps the rate.
    Serial,
}

impl ReceiverLink {
    /// The rate [`host_config`] writes for `rate_hz` with the sky while `sky`, read at `baud`:
    /// [`rate_for`] over a serial link, and `rate_hz` clamped to [`RATE_HZ`] on a u-blox's own
    /// USB.
    #[must_use]
    pub fn rate(self, rate_hz: u8, sky: bool, baud: u32) -> u8 {
        match self {
            Self::OwnUsb => ubx::clamp_rate(rate_hz),
            Self::Serial => rate_for(rate_hz, baud, sky),
        }
    }
}

/// The frames that set a host receiver read over `link` at `baud` to `rate_hz`
/// ([`ReceiverLink::rate`]), with `GSA` and `GSV` once a second while `sky` is set, in the order
/// they are written. A u-blox sends its sentences on the port `link` names and on no other.
#[must_use]
pub fn host_config(rate_hz: u8, sky: bool, baud: u32, link: ReceiverLink) -> Vec<Vec<u8>> {
    let rate = link.rate(rate_hz, sky, baud);
    let (usb, uart1) = (link == ReceiverLink::OwnUsb, link == ReceiverLink::Serial);
    let mut frames = vec![valset_host_usb(rate, sky, usb), valset_host_rate(rate, sky, uart1)];
    frames.extend(Sentence::ALL.map(|sentence| {
        let every = sentence.every(rate, sky);
        cfg_msg(sentence, if uart1 { every } else { 0 }, if usb { every } else { 0 })
    }));
    frames.push(cfg_rate(rate));
    frames.push(pmtk314(rate, sky));
    frames.push(pmtk220(rate));
    frames.extend(Sentence::ALL.map(|sentence| pair062(sentence, sentence.every(rate, sky))));
    frames.push(pair050(rate));
    frames
}
