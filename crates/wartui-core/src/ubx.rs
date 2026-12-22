//! The u-blox side of a bridge's GPS receiver: the configuration and aiding the host writes to it,
//! and the split of what it sends back into NMEA and UBX.
//!
//! The bridge is a byte pipe (`firmware/common/src/gps.rs`), so everything that knows the receiver
//! speaks UBX lives here. A change to the rate, the sentence set or the aiding then costs a
//! `cargo run`, not a reflash.
//!
//! A receiver on a host port is configured here too ([`valset_host_rate`], [`valset_host_usb`],
//! and the legacy [`cfg_msg`] and [`cfg_rate`]); [`crate::receiver`] orders them.
//!
//! **The configuration goes to RAM only.** Every `VALSET` here writes layer RAM and never BBR or
//! flash, and the legacy frames change the running configuration, which only a `CFG-CFG` would
//! save. So nothing persists on the receiver: a power cycle returns it to its defaults, and the
//! host writes the configuration again rather than trusting what the receiver remembers.
//!
//! **The host keeps the receiver's navigation database, not the receiver.** [`mga_dbd_poll`] asks
//! for it as `MGA-DBD` frames, which [`Packet::aiding`] returns verbatim, and a later power-up gets
//! them back with the time ([`mga_ini_time_utc`]) and the last position ([`mga_ini_pos_llh`]). The
//! receiver holds them in RAM only, so a receiver whose backup cell is flat still starts warm. A
//! saved database is read back with [`frames`], which takes whole frames and nothing else.
//!
//! **The receiver's stream interleaves NMEA and UBX**, and the bridge splits it wherever an I2C
//! read ended. [`Demux`] reassembles a UBX packet across those splits and passes every other byte
//! on as NMEA. Without it, every acknowledgment the receiver sends reads as a rejected NMEA line.
//! A packet's length is capped at [`MAX_PAYLOAD`], so a stray `B5 62` in the stream costs at most
//! that many bytes before the demux resynchronizes.

use std::ops::RangeInclusive;
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::Offset;

/// The update rates every rate frame accepts, in hertz. Out-of-range rates clamp to it.
pub const RATE_HZ: RangeInclusive<u8> = 1..=5;

/// The rate the host asks for when the operator names none: the fastest, since a position at
/// driving speed ages by meters per fix.
pub const DEFAULT_RATE_HZ: u8 = 5;

/// The longest UBX payload [`Demux`] reassembles. The receiver is configured for NMEA, so its
/// UBX is acknowledgments and the replies to the host's polls. `MGA-DBD` replies are the longest of
/// those; u-blox documents no maximum, and `wartui gps-cold-start --dump` measures them. A longer
/// length is a stray sync in the stream, and the packet is dropped.
pub const MAX_PAYLOAD: usize = 512;

const SYNC1: u8 = 0xB5;
const SYNC2: u8 = 0x62;
/// Sync, class, id and length.
const HEADER: usize = 6;
const CHECKSUM: usize = 2;

const CLASS_ACK: u8 = 0x05;
const ID_ACK_NAK: u8 = 0x00;
const ID_ACK_ACK: u8 = 0x01;
const CLASS_CFG: u8 = 0x06;
const ID_CFG_MSG: u8 = 0x01;
const ID_CFG_RST: u8 = 0x04;
const ID_CFG_RATE: u8 = 0x08;
const ID_CFG_VALSET: u8 = 0x8A;
const CLASS_MGA: u8 = 0x13;
const ID_MGA_INI: u8 = 0x40;
const ID_MGA_ACK: u8 = 0x60;
const ID_MGA_DBD: u8 = 0x80;

/// `MGA-INI` message types.
const INI_POS_LLH: u8 = 0x01;
/// `MGA-INI-POS_LLH`'s payload length.
const INI_POS_LLH_LEN: usize = 20;
const INI_TIME_UTC: u8 = 0x10;
/// `MGA-INI-TIME_UTC`'s leap seconds when they are unknown (-128).
const LEAP_SECS_UNKNOWN: u8 = 0x80;
/// `MGA-ACK`'s type for a message the receiver used.
const MGA_ACK_ACCEPTED: u8 = 0x01;

/// VALSET's layer bit for RAM: applied now, lost at power-off.
const LAYER_RAM: u8 = 0x01;

/// Configuration keys, from the u-blox M10 interface description.
const CFG_RATE_MEAS: u32 = 0x3021_0001;
const CFG_RATE_NAV: u32 = 0x3021_0002;
const CFG_MSGOUT_NMEA_GGA_I2C: u32 = 0x2091_00BA;
const CFG_MSGOUT_NMEA_RMC_I2C: u32 = 0x2091_00AB;
const CFG_MSGOUT_NMEA_GSA_I2C: u32 = 0x2091_00BF;
const CFG_MSGOUT_NMEA_GSV_I2C: u32 = 0x2091_00C4;
const CFG_MSGOUT_NMEA_GLL_I2C: u32 = 0x2091_00C9;
const CFG_MSGOUT_NMEA_VTG_I2C: u32 = 0x2091_00B0;
const CFG_MSGOUT_NMEA_GGA_UART1: u32 = 0x2091_00BB;
const CFG_MSGOUT_NMEA_RMC_UART1: u32 = 0x2091_00AC;
const CFG_MSGOUT_NMEA_GSA_UART1: u32 = 0x2091_00C0;
const CFG_MSGOUT_NMEA_GSV_UART1: u32 = 0x2091_00C5;
const CFG_MSGOUT_NMEA_GLL_UART1: u32 = 0x2091_00CA;
const CFG_MSGOUT_NMEA_VTG_UART1: u32 = 0x2091_00B1;
const CFG_MSGOUT_NMEA_GGA_USB: u32 = 0x2091_00BD;
const CFG_MSGOUT_NMEA_RMC_USB: u32 = 0x2091_00AE;
const CFG_MSGOUT_NMEA_GSA_USB: u32 = 0x2091_00C2;
const CFG_MSGOUT_NMEA_GSV_USB: u32 = 0x2091_00C7;
const CFG_MSGOUT_NMEA_GLL_USB: u32 = 0x2091_00CC;
const CFG_MSGOUT_NMEA_VTG_USB: u32 = 0x2091_00B3;
const CFG_I2COUTPROT_NMEA: u32 = 0x1072_0002;
const CFG_UART1OUTPROT_UBX: u32 = 0x1074_0001;
const CFG_UART1OUTPROT_NMEA: u32 = 0x1074_0002;
const CFG_NAVSPG_ACKAIDING: u32 = 0x1011_0025;

/// One `UBX-CFG-VALSET` that sets the receiver's navigation rate and the NMEA it sends on I2C.
///
/// `GGA` and `RMC` arrive every solution, at `rate_hz` (clamped to [`RATE_HZ`]): they carry the
/// position. `GSA` and `GSV` feed only the sky view, so they arrive once a second whatever the rate
/// while `sky` is set, and not at all otherwise. Even once a second they are over half of what the
/// receiver sends at 5 Hz, so the host sets `sky` only while the GPS view is open. `GLL` and `VTG`
/// repeat what `RMC` says, so they are off.
///
/// **UART1 output is off.** The receiver's transmit buffers are shared across its ports, and by
/// default UART1 sends the same NMEA at 9600 baud, about 960 bytes a second. Nobody reads it, since
/// the bridge reads I2C only, and at 5 Hz it cannot keep up: its backlog fills the shared pool, and
/// the receiver drops I2C sentences and reports `txbuf alloc` in a `TXT` sentence.
///
/// **It also has the receiver answer each aiding message with an `MGA-ACK`**
/// (`CFG-NAVSPG-ACKAIDING`), so a replay paces its writes by what was used. The key rides in this
/// frame rather than its own: an `ACK-ACK` does not say which `VALSET` it answers, and this one
/// goes again with every status poll. The M10 and the M9 both take it.
#[must_use]
pub fn valset_rate(rate_hz: u8, sky: bool) -> Vec<u8> {
    let mut valset = Valset::new();
    valset.u2(CFG_RATE_MEAS, period_ms(rate_hz)).u2(CFG_RATE_NAV, 1);
    for sentence in Sentence::ALL {
        valset.u1(sentence.i2c_key(), sentence.every(rate_hz, sky));
    }
    valset.u1(CFG_UART1OUTPROT_UBX, 0).u1(CFG_UART1OUTPROT_NMEA, 0).u1(CFG_NAVSPG_ACKAIDING, 1);
    valset.frame()
}

/// One `UBX-CFG-VALSET` that has the receiver answer each aiding message with an `MGA-ACK`, and
/// sets nothing else: [`valset_rate`] carries the same key for a run, and the bench probe sends
/// this one alone to see whether the receiver takes it.
#[must_use]
pub fn valset_ack_aiding() -> Vec<u8> {
    let mut valset = Valset::new();
    valset.u1(CFG_NAVSPG_ACKAIDING, 1);
    valset.frame()
}

/// The NMEA sentences a host receiver is told about, in the order every dialect's frames name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sentence {
    /// Position, altitude, satellites and dilution.
    Gga,
    /// Position, speed and the date.
    Rmc,
    /// The satellites the solution uses.
    Gsa,
    /// The satellites in view.
    Gsv,
    /// Position again.
    Gll,
    /// Speed again.
    Vtg,
}

impl Sentence {
    /// Every sentence, in the order the frames name them.
    pub const ALL: [Self; 6] = [Self::Gga, Self::Rmc, Self::Gsa, Self::Gsv, Self::Gll, Self::Vtg];

    /// How many solutions apart the receiver sends it at `rate_hz` (clamped to [`RATE_HZ`]): `GGA`
    /// and `RMC` every solution, `GSA` and `GSV` once a second while `sky` is set and never
    /// otherwise, and `GLL` and `VTG` never. 0 is off.
    #[must_use]
    pub fn every(self, rate_hz: u8, sky: bool) -> u8 {
        match self {
            Self::Gga | Self::Rmc => 1,
            Self::Gsa | Self::Gsv if sky => clamp_rate(rate_hz),
            Self::Gsa | Self::Gsv | Self::Gll | Self::Vtg => 0,
        }
    }

    /// Its id in the standard NMEA class, as the legacy `CFG-MSG` names it.
    const fn legacy_id(self) -> u8 {
        match self {
            Self::Gga => 0x00,
            Self::Gll => 0x01,
            Self::Gsa => 0x02,
            Self::Gsv => 0x03,
            Self::Rmc => 0x04,
            Self::Vtg => 0x05,
        }
    }

    /// Its `CFG-MSGOUT` key for I2C.
    const fn i2c_key(self) -> u32 {
        match self {
            Self::Gga => CFG_MSGOUT_NMEA_GGA_I2C,
            Self::Rmc => CFG_MSGOUT_NMEA_RMC_I2C,
            Self::Gsa => CFG_MSGOUT_NMEA_GSA_I2C,
            Self::Gsv => CFG_MSGOUT_NMEA_GSV_I2C,
            Self::Gll => CFG_MSGOUT_NMEA_GLL_I2C,
            Self::Vtg => CFG_MSGOUT_NMEA_VTG_I2C,
        }
    }

    /// Its `CFG-MSGOUT` key for UART1.
    const fn uart1_key(self) -> u32 {
        match self {
            Self::Gga => CFG_MSGOUT_NMEA_GGA_UART1,
            Self::Rmc => CFG_MSGOUT_NMEA_RMC_UART1,
            Self::Gsa => CFG_MSGOUT_NMEA_GSA_UART1,
            Self::Gsv => CFG_MSGOUT_NMEA_GSV_UART1,
            Self::Gll => CFG_MSGOUT_NMEA_GLL_UART1,
            Self::Vtg => CFG_MSGOUT_NMEA_VTG_UART1,
        }
    }

    /// Its `CFG-MSGOUT` key for USB.
    const fn usb_key(self) -> u32 {
        match self {
            Self::Gga => CFG_MSGOUT_NMEA_GGA_USB,
            Self::Rmc => CFG_MSGOUT_NMEA_RMC_USB,
            Self::Gsa => CFG_MSGOUT_NMEA_GSA_USB,
            Self::Gsv => CFG_MSGOUT_NMEA_GSV_USB,
            Self::Gll => CFG_MSGOUT_NMEA_GLL_USB,
            Self::Vtg => CFG_MSGOUT_NMEA_VTG_USB,
        }
    }
}

/// `rate_hz` clamped to [`RATE_HZ`], as every frame here writes it.
#[must_use]
pub fn clamp_rate(rate_hz: u8) -> u8 {
    rate_hz.clamp(*RATE_HZ.start(), *RATE_HZ.end())
}

/// The measurement period at `rate_hz` (clamped to [`RATE_HZ`]), in milliseconds.
pub(crate) fn period_ms(rate_hz: u8) -> u16 {
    1000 / u16::from(clamp_rate(rate_hz))
}

/// One `UBX-CFG-VALSET`, layer RAM, of a host receiver: the navigation rate, the NMEA set
/// [`Sentence::every`] gives on UART1 while `read` and none otherwise, and none on I2C. For an M9
/// or M10 on UART1 behind a USB serial chip or, with `read` false, an M9 on its own USB.
///
/// **UART1's output protocols are left as they are**, unlike [`valset_rate`]'s: UART1 is the
/// port a puck's serial chip reads, so this frame never turns it off. Its sentences and I2C's NMEA
/// are off where unread, since an unread port's backlog takes the transmit buffers the read port
/// shares. SPI is left alone: a receiver without it would refuse the whole frame.
#[must_use]
pub fn valset_host_rate(rate_hz: u8, sky: bool, read: bool) -> Vec<u8> {
    let mut valset = Valset::new();
    valset.u2(CFG_RATE_MEAS, period_ms(rate_hz)).u2(CFG_RATE_NAV, 1);
    for sentence in Sentence::ALL {
        valset.u1(sentence.uart1_key(), if read { sentence.every(rate_hz, sky) } else { 0 });
    }
    valset.u1(CFG_I2COUTPROT_NMEA, 0);
    valset.frame()
}

/// One `UBX-CFG-VALSET`, layer RAM, of the NMEA set [`Sentence::every`] gives on USB while `read`,
/// and none otherwise, for an M9's USB port. A frame of its own, since a receiver refuses a
/// `VALSET` that names a key it lacks, and an M10 has no USB.
#[must_use]
pub fn valset_host_usb(rate_hz: u8, sky: bool, read: bool) -> Vec<u8> {
    let mut valset = Valset::new();
    for sentence in Sentence::ALL {
        valset.u1(sentence.usb_key(), if read { sentence.every(rate_hz, sky) } else { 0 });
    }
    valset.frame()
}

/// The legacy `UBX-CFG-MSG` of u-blox 6, 7 and M8: `sentence` every `uart1` solutions on UART1 and
/// every `usb` on USB, 0 off, and off on I2C, UART2 and SPI, which a host never reads. A host
/// reads one of UART1 and USB, and the other is set off too: an unread port's backlog takes the
/// transmit buffers the read port shares.
#[must_use]
pub fn cfg_msg(sentence: Sentence, uart1: u8, usb: u8) -> Vec<u8> {
    // The standard NMEA class, the id, then one rate for each I/O target: I2C (DDC), UART1, UART2,
    // USB, SPI and a reserved one.
    let payload = [0xF0, sentence.legacy_id(), 0, uart1, 0, usb, 0, 0];
    encode(CLASS_CFG, ID_CFG_MSG, &payload)
}

/// The legacy `UBX-CFG-RATE` of u-blox 6, 7 and M8: a solution every measurement at `rate_hz`
/// (clamped to [`RATE_HZ`]), aligned to GPS time.
#[must_use]
pub fn cfg_rate(rate_hz: u8) -> Vec<u8> {
    let mut payload = period_ms(rate_hz).to_le_bytes().to_vec();
    // navRate 1, timeRef 1 (GPS time).
    payload.extend_from_slice(&[0x01, 0x00, 0x01, 0x00]);
    encode(CLASS_CFG, ID_CFG_RATE, &payload)
}

/// `UBX-MGA-DBD` with no payload: the poll for the receiver's navigation database. The receiver
/// answers with a run of `MGA-DBD` frames and no end marker.
#[must_use]
pub fn mga_dbd_poll() -> Vec<u8> {
    encode(CLASS_MGA, ID_MGA_DBD, &[])
}

/// `UBX-MGA-INI-TIME_UTC`: the time as of the receipt of this message, `unix_ms` (clamped between
/// 1970 and [`Timestamp::MAX`], late in 9999), within `tacc`. The leap seconds are sent as unknown,
/// so the receiver takes its own.
#[must_use]
pub fn mga_ini_time_utc(unix_ms: i64, tacc: Duration) -> Vec<u8> {
    let unix_ms = unix_ms.clamp(0, Timestamp::MAX.as_millisecond());
    let at = Offset::UTC.to_datetime(Timestamp::from_millisecond(unix_ms).unwrap_or_default());
    let year = u16::try_from(at.year()).unwrap_or(u16::MAX);
    // Reference 0: the time is that of this message's receipt, with no external source.
    let mut payload = vec![INI_TIME_UTC, 0x00, 0x00, LEAP_SECS_UNKNOWN];
    payload.extend_from_slice(&year.to_le_bytes());
    for field in [at.month(), at.day(), at.hour(), at.minute(), at.second()] {
        payload.push(u8::try_from(field).unwrap_or(u8::MAX));
    }
    payload.push(0x00);
    payload.extend_from_slice(&at.subsec_nanosecond().to_le_bytes());
    let tacc_s = u16::try_from(tacc.as_secs()).unwrap_or(u16::MAX);
    payload.extend_from_slice(&tacc_s.to_le_bytes());
    payload.extend_from_slice(&[0x00, 0x00]);
    payload.extend_from_slice(&tacc.subsec_nanos().to_le_bytes());
    encode(CLASS_MGA, ID_MGA_INI, &payload)
}

/// `UBX-MGA-INI-POS_LLH`: a position in degrees and meters above the ellipsoid, within `acc_m`.
/// The engine passes GGA's altitude, above mean sea level: the geoid separation, tens of meters,
/// is far inside the 50 km accuracy it claims.
#[must_use]
pub fn mga_ini_pos_llh(lat_deg: f64, lon_deg: f64, alt_m: f64, acc_m: u32) -> Vec<u8> {
    // Float-to-int `as` saturates, and every real position fits.
    let lat = (lat_deg * 1e7).round() as i32;
    let lon = (lon_deg * 1e7).round() as i32;
    let alt_cm = (alt_m * 100.0).round() as i32;
    let mut payload = vec![INI_POS_LLH, 0x00, 0x00, 0x00];
    for field in [lat, lon, alt_cm] {
        payload.extend_from_slice(&field.to_le_bytes());
    }
    payload.extend_from_slice(&acc_m.saturating_mul(100).to_le_bytes());
    encode(CLASS_MGA, ID_MGA_INI, &payload)
}

/// `UBX-CFG-RST` for a cold start: every navigation record cleared, and GNSS alone restarted by a
/// controlled software reset. For the bench, to measure a first fix from nothing.
#[must_use]
pub fn cfg_rst_cold() -> Vec<u8> {
    encode(CLASS_CFG, ID_CFG_RST, &[0xFF, 0xFF, 0x02, 0x00])
}

/// A `UBX-CFG-VALSET` for layer RAM, built a key at a time.
struct Valset(Vec<u8>);

impl Valset {
    /// One that sets nothing yet: version 0, the layer and two reserved bytes.
    fn new() -> Self {
        Self(vec![0x00, LAYER_RAM, 0x00, 0x00])
    }

    /// Set a key that takes one byte.
    fn u1(&mut self, key: u32, value: u8) -> &mut Self {
        self.0.extend_from_slice(&key.to_le_bytes());
        self.0.push(value);
        self
    }

    /// Set a key that takes two bytes.
    fn u2(&mut self, key: u32, value: u16) -> &mut Self {
        self.0.extend_from_slice(&key.to_le_bytes());
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// The whole frame.
    fn frame(&self) -> Vec<u8> {
        encode(CLASS_CFG, ID_CFG_VALSET, &self.0)
    }
}

/// A UBX frame: sync, class, id, little-endian length, payload and checksum.
fn encode(class: u8, id: u8, payload: &[u8]) -> Vec<u8> {
    let len = u16::try_from(payload.len()).expect("a UBX payload fits its u16 length");
    let mut out = Vec::with_capacity(HEADER + payload.len() + CHECKSUM);
    out.extend_from_slice(&[SYNC1, SYNC2, class, id]);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(payload);
    let (a, b) = fletcher8(&out[2..]);
    out.extend_from_slice(&[a, b]);
    out
}

/// UBX's 8-bit Fletcher checksum, over class through the end of the payload.
fn fletcher8(bytes: &[u8]) -> (u8, u8) {
    bytes.iter().fold((0u8, 0u8), |(a, b), &byte| {
        let a = a.wrapping_add(byte);
        (a, b.wrapping_add(a))
    })
}

/// One UBX packet the receiver sent, checksum verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet<'a> {
    /// Message class.
    pub class: u8,
    /// Message id within the class.
    pub id: u8,
    /// The payload, without header or checksum.
    pub payload: &'a [u8],
}

/// The receiver's answer to a [`valset_rate`] frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValsetReply {
    /// `ACK-ACK`: the configuration took.
    Accepted,
    /// `ACK-NAK`: the receiver refused it.
    Refused,
}

/// The receiver's aiding traffic, as [`Packet::aiding`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AidReply {
    /// One `MGA-DBD` frame of the navigation database, whole and verbatim, from sync to checksum,
    /// to be written back as it came.
    Dbd(Vec<u8>),
    /// An `MGA-ACK` for one aiding message: whether the receiver used it.
    Ack {
        /// `true` when the receiver used the message, `false` when it did not.
        accepted: bool,
    },
}

impl Packet<'_> {
    /// Whether this packet is aiding traffic: a database frame, or an aiding message's answer.
    #[must_use]
    pub fn aiding(&self) -> Option<AidReply> {
        if self.class != CLASS_MGA {
            return None;
        }
        match self.id {
            ID_MGA_DBD => Some(AidReply::Dbd(self.frame())),
            ID_MGA_ACK => self
                .payload
                .first()
                .map(|&kind| AidReply::Ack { accepted: kind == MGA_ACK_ACCEPTED }),
            _ => None,
        }
    }

    /// The packet as the frame it came in, from sync to checksum.
    #[must_use]
    pub fn frame(&self) -> Vec<u8> {
        encode(self.class, self.id, self.payload)
    }

    /// Whether this packet is an `MGA-DBD` frame of the navigation database.
    #[must_use]
    pub fn is_dbd(&self) -> bool {
        self.class == CLASS_MGA && self.id == ID_MGA_DBD
    }

    /// Whether this packet is an `MGA-INI-POS_LLH` position ([`mga_ini_pos_llh`]), its payload
    /// whole.
    #[must_use]
    pub fn is_ini_pos(&self) -> bool {
        self.class == CLASS_MGA
            && self.id == ID_MGA_INI
            && self.payload.first() == Some(&INI_POS_LLH)
            && self.payload.len() == INI_POS_LLH_LEN
    }

    /// Whether this packet acknowledges a `CFG-VALSET`, and which way.
    #[must_use]
    pub fn valset_reply(&self) -> Option<ValsetReply> {
        if self.class != CLASS_ACK || self.payload != [CLASS_CFG, ID_CFG_VALSET] {
            return None;
        }
        match self.id {
            ID_ACK_ACK => Some(ValsetReply::Accepted),
            ID_ACK_NAK => Some(ValsetReply::Refused),
            _ => None,
        }
    }
}

/// `bytes` read as whole UBX frames back to back, each checksum verified, as a saved database
/// holds them. `None` when any byte is not part of such a frame.
#[must_use]
pub fn frames(mut bytes: &[u8]) -> Option<Vec<Packet<'_>>> {
    let mut packets = Vec::new();
    while !bytes.is_empty() {
        let header = bytes.get(..HEADER)?;
        if header[..2] != [SYNC1, SYNC2] {
            return None;
        }
        let len = usize::from(u16::from_le_bytes([header[4], header[5]]));
        let frame = bytes.get(..HEADER + len + CHECKSUM)?;
        let (body, sum) = frame.split_at(HEADER + len);
        if fletcher8(&body[2..]) != (sum[0], sum[1]) {
            return None;
        }
        packets.push(Packet { class: body[2], id: body[3], payload: &body[HEADER..] });
        bytes = &bytes[frame.len()..];
    }
    Some(packets)
}

/// Splits a receiver's byte stream into NMEA bytes and UBX packets.
///
/// Fed in whatever pieces the bridge read, it holds a partial UBX packet across calls. NMEA
/// bytes pass through in order, unparsed, for the line reader.
#[derive(Debug)]
pub struct Demux {
    /// The packet being reassembled, from its first sync byte. Empty while scanning NMEA.
    packet: Vec<u8>,
    /// The longest payload reassembled.
    max_payload: usize,
}

impl Default for Demux {
    fn default() -> Self {
        Self::with_max_payload(MAX_PAYLOAD)
    }
}

impl Demux {
    /// A demux expecting the start of a stream.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A demux that reassembles payloads up to `max_payload` rather than [`MAX_PAYLOAD`], for a
    /// bench that measures what the receiver sends.
    #[must_use]
    pub const fn with_max_payload(max_payload: usize) -> Self {
        Self { packet: Vec::new(), max_payload }
    }

    /// Consume the next piece of the stream.
    ///
    /// `nmea` gets runs of bytes outside any UBX packet. `ubx` gets each packet whose checksum
    /// holds. A packet with a bad checksum or an oversize length is dropped, with the bytes it
    /// consumed, and scanning resumes after it.
    pub fn push(&mut self, bytes: &[u8], mut nmea: impl FnMut(&[u8]), mut ubx: impl FnMut(Packet)) {
        // Start of the NMEA run in `bytes`, while scanning.
        let mut run = 0;
        for (i, &byte) in bytes.iter().enumerate() {
            // A lone first sync byte was not a packet after all.
            if self.packet.len() == 1 && byte != SYNC2 {
                nmea(&[SYNC1]);
                self.packet.clear();
                run = i;
            }
            if self.packet.is_empty() {
                if byte == SYNC1 {
                    if run < i {
                        nmea(&bytes[run..i]);
                    }
                    self.packet.push(byte);
                }
                continue;
            }
            self.packet.push(byte);
            if self.packet.len() < HEADER {
                continue;
            }
            let len = usize::from(u16::from_le_bytes([self.packet[4], self.packet[5]]));
            if len > self.max_payload {
                self.packet.clear();
                run = i + 1;
                continue;
            }
            if self.packet.len() == HEADER + len + CHECKSUM {
                let (body, sum) = self.packet.split_at(HEADER + len);
                if fletcher8(&body[2..]) == (sum[0], sum[1]) {
                    ubx(Packet { class: body[2], id: body[3], payload: &body[HEADER..] });
                }
                self.packet.clear();
                run = i + 1;
            }
        }
        if self.packet.is_empty() && run < bytes.len() {
            nmea(&bytes[run..]);
        }
    }
}

/// The receiver's `ACK-ACK` to a `CFG-VALSET`, as it arrives on the wire.
#[cfg(test)]
pub(crate) const ACK_VALSET: [u8; 10] =
    [0xB5, 0x62, 0x05, 0x01, 0x02, 0x00, 0x06, 0x8A, 0x98, 0xC1];

/// The receiver's `ACK-NAK` to a `CFG-VALSET`, as it arrives on the wire.
#[cfg(test)]
pub(crate) const NAK_VALSET: [u8; 10] =
    [0xB5, 0x62, 0x05, 0x00, 0x02, 0x00, 0x06, 0x8A, 0x97, 0xBC];

/// The receiver's `MGA-ACK` for an `MGA-INI` it used.
#[cfg(test)]
pub(crate) const MGA_ACK_ACCEPTED_FRAME: [u8; 16] = [
    0xB5, 0x62, 0x13, 0x60, 0x08, 0x00, 0x01, 0x00, 0x00, 0x40, 0x10, 0x00, 0x00, 0x00, 0xCC, 0xDC,
];

/// The receiver's `MGA-ACK` for an `MGA-INI` it did not use.
#[cfg(test)]
pub(crate) const MGA_ACK_REFUSED_FRAME: [u8; 16] = [
    0xB5, 0x62, 0x13, 0x60, 0x08, 0x00, 0x00, 0x00, 0x03, 0x40, 0x10, 0x00, 0x00, 0x00, 0xCE, 0xE6,
];

/// An `MGA-DBD` frame as the receiver sends it, its payload made up.
#[cfg(test)]
pub(crate) const MGA_DBD_FRAME: [u8; 32] = [
    0xB5, 0x62, 0x13, 0x80, 0x18, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09,
    0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0xBF, 0x00,
];

#[cfg(test)]
mod tests {
    use super::*;
    use wartui_proto::link::GPS_WRITE_MAX;

    #[derive(Debug, Default)]
    struct Seen {
        nmea: Vec<u8>,
        packets: Vec<(u8, u8, Vec<u8>)>,
    }

    fn feed(demux: &mut Demux, seen: &mut Seen, bytes: &[u8]) {
        demux.push(
            bytes,
            |run| seen.nmea.extend_from_slice(run),
            |packet| seen.packets.push((packet.class, packet.id, packet.payload.to_vec())),
        );
    }

    fn demux_all(chunks: &[&[u8]]) -> Seen {
        let mut demux = Demux::new();
        let mut seen = Seen::default();
        for chunk in chunks {
            feed(&mut demux, &mut seen, chunk);
        }
        seen
    }

    #[test]
    fn ubx_encodes_valset_byte_for_byte_when_rate_is_1_hz_with_sky() {
        // Worked out independently of `encode`: CFG-RATE-MEAS 1000 ms, GSA and GSV every epoch,
        // UART1 UBX and NMEA output off, aiding acknowledged.
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x3D, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
            0xE8, 0x03, 0x02, 0x00, 0x21, 0x30, 0x01, 0x00, 0xBA, 0x00, 0x91, 0x20, 0x01, 0xAB,
            0x00, 0x91, 0x20, 0x01, 0xBF, 0x00, 0x91, 0x20, 0x01, 0xC4, 0x00, 0x91, 0x20, 0x01,
            0xC9, 0x00, 0x91, 0x20, 0x00, 0xB0, 0x00, 0x91, 0x20, 0x00, 0x01, 0x00, 0x74, 0x10,
            0x00, 0x02, 0x00, 0x74, 0x10, 0x00, 0x25, 0x00, 0x11, 0x10, 0x01, 0x3C, 0x50,
        ];
        assert_eq!(valset_rate(1, true), expected);
    }

    #[test]
    fn ubx_encodes_valset_byte_for_byte_when_rate_is_5_hz_with_sky() {
        // CFG-RATE-MEAS 200 ms, GSA and GSV every fifth epoch, UART1 output off, aiding
        // acknowledged.
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x3D, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
            0xC8, 0x00, 0x02, 0x00, 0x21, 0x30, 0x01, 0x00, 0xBA, 0x00, 0x91, 0x20, 0x01, 0xAB,
            0x00, 0x91, 0x20, 0x01, 0xBF, 0x00, 0x91, 0x20, 0x05, 0xC4, 0x00, 0x91, 0x20, 0x05,
            0xC9, 0x00, 0x91, 0x20, 0x00, 0xB0, 0x00, 0x91, 0x20, 0x00, 0x01, 0x00, 0x74, 0x10,
            0x00, 0x02, 0x00, 0x74, 0x10, 0x00, 0x25, 0x00, 0x11, 0x10, 0x01, 0x21, 0xF8,
        ];
        assert_eq!(valset_rate(5, true), expected);
    }

    #[test]
    fn ubx_encodes_valset_byte_for_byte_when_rate_is_1_hz_without_sky() {
        // Worked out independently of `encode`: CFG-RATE-MEAS 1000 ms, GSA and GSV off, UART1
        // output off, aiding acknowledged.
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x3D, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
            0xE8, 0x03, 0x02, 0x00, 0x21, 0x30, 0x01, 0x00, 0xBA, 0x00, 0x91, 0x20, 0x01, 0xAB,
            0x00, 0x91, 0x20, 0x01, 0xBF, 0x00, 0x91, 0x20, 0x00, 0xC4, 0x00, 0x91, 0x20, 0x00,
            0xC9, 0x00, 0x91, 0x20, 0x00, 0xB0, 0x00, 0x91, 0x20, 0x00, 0x01, 0x00, 0x74, 0x10,
            0x00, 0x02, 0x00, 0x74, 0x10, 0x00, 0x25, 0x00, 0x11, 0x10, 0x01, 0x3A, 0x17,
        ];
        assert_eq!(valset_rate(1, false), expected);
    }

    #[test]
    fn ubx_encodes_valset_byte_for_byte_when_rate_is_5_hz_without_sky() {
        // CFG-RATE-MEAS 200 ms, GSA and GSV off, UART1 output off, aiding acknowledged.
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x3D, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
            0xC8, 0x00, 0x02, 0x00, 0x21, 0x30, 0x01, 0x00, 0xBA, 0x00, 0x91, 0x20, 0x01, 0xAB,
            0x00, 0x91, 0x20, 0x01, 0xBF, 0x00, 0x91, 0x20, 0x00, 0xC4, 0x00, 0x91, 0x20, 0x00,
            0xC9, 0x00, 0x91, 0x20, 0x00, 0xB0, 0x00, 0x91, 0x20, 0x00, 0x01, 0x00, 0x74, 0x10,
            0x00, 0x02, 0x00, 0x74, 0x10, 0x00, 0x25, 0x00, 0x11, 0x10, 0x01, 0x17, 0xDB,
        ];
        assert_eq!(valset_rate(5, false), expected);
    }

    #[test]
    fn ubx_clamps_valset_rate_when_out_of_range() {
        for sky in [false, true] {
            assert_eq!(valset_rate(0, sky), valset_rate(1, sky));
            assert_eq!(valset_rate(9, sky), valset_rate(5, sky));
        }
    }

    #[test]
    fn ubx_valset_fits_gps_write_when_at_any_rate() {
        for rate in RATE_HZ {
            for sky in [false, true] {
                assert!(valset_rate(rate, sky).len() <= GPS_WRITE_MAX);
            }
        }
    }

    // The frames below were worked out independently of `encode`, checksums included.

    #[test]
    fn ubx_encodes_host_valset_byte_for_byte_when_rate_is_5_hz_with_sky() {
        // CFG-RATE-MEAS 200 ms, NAV 1, then UART1's GGA and RMC every solution, GSA and GSV every
        // fifth, GLL and VTG off, and CFG-I2COUTPROT-NMEA off. No UART1 protocol key.
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x33, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
            0xC8, 0x00, 0x02, 0x00, 0x21, 0x30, 0x01, 0x00, 0xBB, 0x00, 0x91, 0x20, 0x01, 0xAC,
            0x00, 0x91, 0x20, 0x01, 0xC0, 0x00, 0x91, 0x20, 0x05, 0xC5, 0x00, 0x91, 0x20, 0x05,
            0xCA, 0x00, 0x91, 0x20, 0x00, 0xB1, 0x00, 0x91, 0x20, 0x00, 0x02, 0x00, 0x72, 0x10,
            0x00, 0x4F, 0xF3,
        ];
        assert_eq!(valset_host_rate(5, true, true), expected);
    }

    #[test]
    fn ubx_encodes_host_valset_byte_for_byte_when_uart1_is_unread() {
        // The rate as before, UART1's six sentences off, and CFG-I2COUTPROT-NMEA off.
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x33, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
            0xC8, 0x00, 0x02, 0x00, 0x21, 0x30, 0x01, 0x00, 0xBB, 0x00, 0x91, 0x20, 0x00, 0xAC,
            0x00, 0x91, 0x20, 0x00, 0xC0, 0x00, 0x91, 0x20, 0x00, 0xC5, 0x00, 0x91, 0x20, 0x00,
            0xCA, 0x00, 0x91, 0x20, 0x00, 0xB1, 0x00, 0x91, 0x20, 0x00, 0x02, 0x00, 0x72, 0x10,
            0x00, 0x43, 0x01,
        ];
        assert_eq!(valset_host_rate(5, true, false), expected);
    }

    #[test]
    fn ubx_encodes_host_valset_byte_for_byte_when_rate_is_1_hz_without_sky() {
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x33, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
            0xE8, 0x03, 0x02, 0x00, 0x21, 0x30, 0x01, 0x00, 0xBB, 0x00, 0x91, 0x20, 0x01, 0xAC,
            0x00, 0x91, 0x20, 0x01, 0xC0, 0x00, 0x91, 0x20, 0x00, 0xC5, 0x00, 0x91, 0x20, 0x00,
            0xCA, 0x00, 0x91, 0x20, 0x00, 0xB1, 0x00, 0x91, 0x20, 0x00, 0x02, 0x00, 0x72, 0x10,
            0x00, 0x68, 0x18,
        ];
        assert_eq!(valset_host_rate(1, false, true), expected);
    }

    #[test]
    fn ubx_encodes_host_usb_valset_byte_for_byte_when_rate_is_5_hz_with_sky() {
        // USB's GGA and RMC every solution, GSA and GSV every fifth, GLL and VTG off; no rate.
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x22, 0x00, 0x00, 0x01, 0x00, 0x00, 0xBD, 0x00, 0x91, 0x20,
            0x01, 0xAE, 0x00, 0x91, 0x20, 0x01, 0xC2, 0x00, 0x91, 0x20, 0x05, 0xC7, 0x00, 0x91,
            0x20, 0x05, 0xCC, 0x00, 0x91, 0x20, 0x00, 0xB3, 0x00, 0x91, 0x20, 0x00, 0x58, 0x6E,
        ];
        assert_eq!(valset_host_usb(5, true, true), expected);
    }

    #[test]
    fn ubx_encodes_host_usb_valset_byte_for_byte_when_rate_is_2_hz_without_sky() {
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x22, 0x00, 0x00, 0x01, 0x00, 0x00, 0xBD, 0x00, 0x91, 0x20,
            0x01, 0xAE, 0x00, 0x91, 0x20, 0x01, 0xC2, 0x00, 0x91, 0x20, 0x00, 0xC7, 0x00, 0x91,
            0x20, 0x00, 0xCC, 0x00, 0x91, 0x20, 0x00, 0xB3, 0x00, 0x91, 0x20, 0x00, 0x4E, 0xE7,
        ];
        assert_eq!(valset_host_usb(2, false, true), expected);
    }

    #[test]
    fn ubx_encodes_host_usb_valset_byte_for_byte_when_usb_is_unread() {
        // USB's six sentences off, whatever the rate and the sky.
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x22, 0x00, 0x00, 0x01, 0x00, 0x00, 0xBD, 0x00, 0x91, 0x20,
            0x00, 0xAE, 0x00, 0x91, 0x20, 0x00, 0xC2, 0x00, 0x91, 0x20, 0x00, 0xC7, 0x00, 0x91,
            0x20, 0x00, 0xCC, 0x00, 0x91, 0x20, 0x00, 0xB3, 0x00, 0x91, 0x20, 0x00, 0x4C, 0xB8,
        ];
        assert_eq!(valset_host_usb(5, true, false), expected);
    }

    #[test]
    fn ubx_encodes_cfg_msg_byte_for_byte_when_setting_a_sentence_on_the_read_port() {
        // GSV every fifth solution on UART1 only, then on USB only, and off on I2C, UART2, SPI and
        // the reserved target; and VTG off everywhere.
        let on_uart1 = [
            0xB5, 0x62, 0x06, 0x01, 0x08, 0x00, 0xF0, 0x03, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00,
            0x07, 0x51,
        ];
        assert_eq!(cfg_msg(Sentence::Gsv, 5, 0), on_uart1);
        let on_usb = [
            0xB5, 0x62, 0x06, 0x01, 0x08, 0x00, 0xF0, 0x03, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00,
            0x07, 0x47,
        ];
        assert_eq!(cfg_msg(Sentence::Gsv, 0, 5), on_usb);
        let vtg = [
            0xB5, 0x62, 0x06, 0x01, 0x08, 0x00, 0xF0, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x04, 0x46,
        ];
        assert_eq!(cfg_msg(Sentence::Vtg, 0, 0), vtg);
    }

    #[test]
    fn ubx_encodes_cfg_rate_byte_for_byte_when_rate_is_5_or_1_hz() {
        // measRate, navRate 1, timeRef 1 (GPS time).
        let five =
            [0xB5, 0x62, 0x06, 0x08, 0x06, 0x00, 0xC8, 0x00, 0x01, 0x00, 0x01, 0x00, 0xDE, 0x6A];
        assert_eq!(cfg_rate(5), five);
        let one =
            [0xB5, 0x62, 0x06, 0x08, 0x06, 0x00, 0xE8, 0x03, 0x01, 0x00, 0x01, 0x00, 0x01, 0x39];
        assert_eq!(cfg_rate(1), one);
    }

    #[test]
    fn ubx_turns_unread_ports_off_when_setting_a_legacy_sentence() {
        for sentence in Sentence::ALL {
            let frame = cfg_msg(sentence, 3, 4);
            // The six targets: I2C (DDC), UART1, UART2, USB, SPI, reserved.
            let rates = &frame[HEADER + 2..HEADER + 8];
            assert_eq!(rates, [0, 3, 0, 4, 0, 0], "{sentence:?}");
        }
    }

    #[test]
    fn ubx_turns_i2c_nmea_off_when_configuring_a_host_receiver_on_uart1() {
        for rate in RATE_HZ {
            for (sky, read) in [(false, false), (false, true), (true, false), (true, true)] {
                let frame = valset_host_rate(rate, sky, read);
                let mut key_and_value = CFG_I2COUTPROT_NMEA.to_le_bytes().to_vec();
                key_and_value.push(0);
                assert!(frame.windows(5).any(|w| w == key_and_value), "{frame:02X?}");
            }
        }
    }

    #[test]
    fn ubx_clamps_host_frames_when_rate_is_out_of_range() {
        for sky in [false, true] {
            assert_eq!(valset_host_rate(0, sky, true), valset_host_rate(1, sky, true));
            assert_eq!(valset_host_rate(9, sky, true), valset_host_rate(5, sky, true));
            assert_eq!(valset_host_usb(9, sky, true), valset_host_usb(5, sky, true));
        }
        assert_eq!(cfg_rate(0), cfg_rate(1));
        assert_eq!(cfg_rate(9), cfg_rate(5));
    }

    #[test]
    fn ubx_encodes_dbd_poll_byte_for_byte_when_asking_for_database() {
        assert_eq!(mga_dbd_poll(), [0xB5, 0x62, 0x13, 0x80, 0x00, 0x00, 0x93, 0xCC]);
    }

    #[test]
    fn ubx_encodes_time_byte_for_byte_when_given_unix_ms_and_accuracy() {
        // 2026-12-06 12:34:56.789 UTC within 2.5 s, leap seconds unknown.
        let expected = [
            0xB5, 0x62, 0x13, 0x40, 0x18, 0x00, 0x10, 0x00, 0x00, 0x80, 0xEA, 0x07, 0x0C, 0x06,
            0x0C, 0x22, 0x38, 0x00, 0x40, 0x2F, 0x07, 0x2F, 0x02, 0x00, 0x00, 0x00, 0x00, 0x65,
            0xCD, 0x1D, 0x5A, 0x05,
        ];
        assert_eq!(mga_ini_time_utc(1_796_560_496_789, Duration::from_millis(2_500)), expected);
    }

    #[test]
    fn ubx_clamps_time_when_past_either_end_of_its_range() {
        let encode_at = |unix_ms| mga_ini_time_utc(unix_ms, Duration::from_secs(2));
        // The payload's bytes 4 and 5.
        let year = |frame: &[u8]| u16::from_le_bytes([frame[HEADER + 4], frame[HEADER + 5]]);
        assert_eq!(year(&encode_at(i64::MAX)), 9999);

        let epoch = encode_at(0);
        assert_eq!(year(&epoch), 1970);
        assert_eq!(encode_at(-1), epoch);
        assert_eq!(encode_at(i64::MIN), epoch);
    }

    #[test]
    fn ubx_encodes_position_byte_for_byte_when_given_lat_lon_alt_and_accuracy() {
        // 37.7749, -122.4194, 12.3 m, within 50 km.
        let expected = [
            0xB5, 0x62, 0x13, 0x40, 0x14, 0x00, 0x01, 0x00, 0x00, 0x00, 0x08, 0xFE, 0x83, 0x16,
            0x30, 0x48, 0x08, 0xB7, 0xCE, 0x04, 0x00, 0x00, 0x40, 0x4B, 0x4C, 0x00, 0xE7, 0x1A,
        ];
        assert_eq!(mga_ini_pos_llh(37.7749, -122.4194, 12.3, 50_000), expected);
    }

    #[test]
    fn ubx_encodes_valset_byte_for_byte_when_turning_ack_aiding_on() {
        // CFG-NAVSPG-ACKAIDING = 1, layer RAM.
        let expected = [
            0xB5, 0x62, 0x06, 0x8A, 0x09, 0x00, 0x00, 0x01, 0x00, 0x00, 0x25, 0x00, 0x11, 0x10,
            0x01, 0xE1, 0x3E,
        ];
        assert_eq!(valset_ack_aiding(), expected);
    }

    #[test]
    fn ubx_encodes_cfg_rst_byte_for_byte_when_cold_starting() {
        // navBbrMask 0xFFFF, resetMode 0x02.
        let expected = [0xB5, 0x62, 0x06, 0x04, 0x04, 0x00, 0xFF, 0xFF, 0x02, 0x00, 0x0E, 0x61];
        assert_eq!(cfg_rst_cold(), expected);
    }

    #[test]
    fn ubx_aiding_frames_fit_gps_write_when_encoded() {
        let time = mga_ini_time_utc(i64::MAX, Duration::MAX);
        let position = mga_ini_pos_llh(90.0, 180.0, 1e9, u32::MAX);
        for frame in [mga_dbd_poll(), time, position, valset_ack_aiding(), cfg_rst_cold()] {
            assert!(frame.len() <= GPS_WRITE_MAX);
        }
    }

    /// Every packet in `stream`, read as aiding.
    fn aiding(stream: &[u8]) -> Vec<Option<AidReply>> {
        let mut replies = Vec::new();
        Demux::new().push(stream, |_| {}, |packet| replies.push(packet.aiding()));
        replies
    }

    #[test]
    fn ubx_recognizes_aiding_ack_when_receiver_used_the_message() {
        assert_eq!(aiding(&MGA_ACK_ACCEPTED_FRAME), [Some(AidReply::Ack { accepted: true })]);
    }

    #[test]
    fn ubx_recognizes_aiding_refusal_when_receiver_did_not_use_the_message() {
        assert_eq!(aiding(&MGA_ACK_REFUSED_FRAME), [Some(AidReply::Ack { accepted: false })]);
    }

    #[test]
    fn ubx_returns_dbd_frame_verbatim_when_it_comes_through_demux_amid_nmea() {
        let mut stream = b"$A\r\n".to_vec();
        stream.extend_from_slice(&MGA_DBD_FRAME);
        stream.extend_from_slice(b"$B\r\n");
        for cut in 0..=stream.len() {
            let (head, tail) = stream.split_at(cut);
            let mut demux = Demux::new();
            let mut replies = Vec::new();
            for chunk in [head, tail] {
                demux.push(chunk, |_| {}, |packet| replies.push(packet.aiding()));
            }
            assert_eq!(replies, [Some(AidReply::Dbd(MGA_DBD_FRAME.to_vec()))], "cut at {cut}");
        }
    }

    #[test]
    fn ubx_ignores_packet_as_aiding_when_it_is_not_mga() {
        assert_eq!(aiding(&ACK_VALSET), [None]);
        // MGA-INI, echoed: MGA, but neither a database frame nor an answer.
        assert_eq!(aiding(&mga_ini_pos_llh(0.0, 0.0, 0.0, 1)), [None]);
    }

    #[test]
    fn ubx_demux_separates_ack_from_nmea_when_interleaved() {
        let mut stream = b"$GNGGA,1*00\r\n".to_vec();
        stream.extend_from_slice(&ACK_VALSET);
        stream.extend_from_slice(b"$GNRMC,2*00\r\n");

        let seen = demux_all(&[&stream]);
        assert_eq!(seen.nmea, b"$GNGGA,1*00\r\n$GNRMC,2*00\r\n");
        assert_eq!(seen.packets, [(0x05, 0x01, vec![0x06, 0x8A])]);
    }

    #[test]
    fn ubx_demux_reassembles_packet_when_split_at_any_offset() {
        let mut stream = b"$A\r\n".to_vec();
        stream.extend_from_slice(&ACK_VALSET);
        stream.extend_from_slice(b"$B\r\n");
        for cut in 0..=stream.len() {
            let (head, tail) = stream.split_at(cut);
            let seen = demux_all(&[head, tail]);
            assert_eq!(seen.nmea, b"$A\r\n$B\r\n", "cut at {cut}");
            assert_eq!(seen.packets, [(0x05, 0x01, vec![0x06, 0x8A])], "cut at {cut}");
        }
    }

    #[test]
    fn ubx_recognizes_valset_refusal_when_receiver_naks() {
        let mut demux = Demux::new();
        let mut replies = Vec::new();
        demux.push(&NAK_VALSET, |_| {}, |packet| replies.push(packet.valset_reply()));
        demux.push(&ACK_VALSET, |_| {}, |packet| replies.push(packet.valset_reply()));
        assert_eq!(replies, [Some(ValsetReply::Refused), Some(ValsetReply::Accepted)]);
    }

    #[test]
    fn ubx_ignores_ack_when_it_answers_another_message() {
        let packet = Packet { class: 0x05, id: 0x01, payload: &[0x06, 0x01] };
        assert_eq!(packet.valset_reply(), None);
    }

    #[test]
    fn ubx_demux_drops_packet_and_resyncs_when_checksum_is_bad() {
        let mut bad = ACK_VALSET;
        bad[9] ^= 0xFF;
        let mut stream = bad.to_vec();
        stream.extend_from_slice(b"$A\r\n");
        stream.extend_from_slice(&ACK_VALSET);

        let seen = demux_all(&[&stream]);
        assert_eq!(seen.nmea, b"$A\r\n");
        assert_eq!(seen.packets, [(0x05, 0x01, vec![0x06, 0x8A])]);
    }

    #[test]
    fn ubx_demux_resyncs_after_header_when_length_is_oversize() {
        // A stray sync with a length past the cap: the header goes, the stream after it stays.
        let mut stream = vec![0xB5, 0x62, 0x01, 0x02, 0xFF, 0xFF];
        stream.extend_from_slice(b"$A\r\n");
        stream.extend_from_slice(&ACK_VALSET);

        let seen = demux_all(&[&stream]);
        assert_eq!(seen.nmea, b"$A\r\n");
        assert_eq!(seen.packets.len(), 1);
    }

    #[test]
    fn ubx_demux_reassembles_oversize_packet_when_built_with_larger_cap() {
        let payload = vec![0xAA; MAX_PAYLOAD + 1];
        let frame = encode(CLASS_MGA, ID_MGA_DBD, &payload);
        assert!(demux_all(&[&frame]).packets.is_empty());

        let mut packets = Vec::new();
        Demux::with_max_payload(usize::from(u16::MAX)).push(
            &frame,
            |_| {},
            |packet| packets.push(packet.payload.len()),
        );
        assert_eq!(packets, [MAX_PAYLOAD + 1]);
    }

    #[test]
    fn ubx_reads_frames_back_to_back_when_each_is_whole() {
        let position = mga_ini_pos_llh(37.7749, -122.4194, 12.3, 50_000);
        let bytes = [position.as_slice(), &MGA_DBD_FRAME, &MGA_DBD_FRAME].concat();
        let packets = frames(&bytes).expect("whole frames");
        let kinds: Vec<_> = packets.iter().map(|p| (p.is_ini_pos(), p.is_dbd())).collect();
        assert_eq!(kinds, [(true, false), (false, true), (false, true)]);
        assert_eq!(frames(&[]), Some(Vec::new()));
    }

    #[test]
    fn ubx_refuses_frames_when_a_byte_is_not_ubx() {
        let mut stray = MGA_DBD_FRAME.to_vec();
        stray.push(b'$');
        assert_eq!(frames(&stray), None);
        // Cut short.
        assert_eq!(frames(&MGA_DBD_FRAME[..MGA_DBD_FRAME.len() - 1]), None);
        let mut bad = MGA_DBD_FRAME;
        bad[MGA_DBD_FRAME.len() - 1] ^= 0xFF;
        assert_eq!(frames(&bad), None);
    }

    #[test]
    fn ubx_tells_time_from_position_when_both_are_mga_ini() {
        let time = mga_ini_time_utc(0, Duration::from_secs(2));
        let [packet] = frames(&time).expect("a frame")[..] else { panic!("one frame") };
        assert!(!packet.is_ini_pos());
        assert!(!packet.is_dbd());
    }

    #[test]
    fn ubx_demux_passes_lone_sync_byte_as_nmea_when_not_followed_by_second() {
        let seen = demux_all(&[&[b'$', 0xB5], &[b'A', 0xB5, 0xB5, 0x62], &ACK_VALSET[2..]]);
        assert_eq!(seen.nmea, [b'$', 0xB5, b'A', 0xB5]);
        assert_eq!(seen.packets.len(), 1);
    }
}
