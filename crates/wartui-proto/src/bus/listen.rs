//! Node → P4: what the node's radio received on each channel since its last heartbeat.
//!
//! It measures each node's receive floor per channel. Some nodes go deaf below about −78 dBm on
//! some channels, and their sightings alone cannot say whether a channel was quiet or the node
//! heard nothing. A node counts every frame it receives while armed on a dwell, whatever its type,
//! with the weakest RSSI and the noise floor the radio reported. It adds each dwell into one
//! record per channel and sends them with its next heartbeat, so the cost is one message per
//! heartbeat at any sweep rate. A record's `dwells` says how many dwells it covers. Delivery is
//! best-effort: a failed delivery's record can still reach the host later, so the node starts its
//! counts afresh after every try rather than count a dwell twice.
//!
//! The body is the node's MAC, a count, then that many 12-byte records in [`SCAN_CHANNELS`]
//! order, little-endian:
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 6 | the node's MAC |
//! | 6 | 1 | count, 1 to [`LISTEN_CHANNELS_MAX`] |
//! | 7 | 12 × count | records |
//!
//! Each record:
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 1 | channel number |
//! | 1 | 2 | dwells, saturating |
//! | 3 | 4 | frames of any type received while armed, saturating |
//! | 7 | 2 | beacons and probe responses ([`crate::beacon::is_report`]), saturating |
//! | 9 | 1 | the weakest frame's RSSI, `i8` dBm |
//! | 10 | 1 | the lowest noise floor, `i8` dBm |
//! | 11 | 1 | the highest noise floor, `i8` dBm |
//!
//! The last three are 0 when `frames` is 0: a channel that received nothing has no weakest frame
//! and no noise floor reading.
//!
//! The MAC names the node, as [`PanicMsg`](super::PanicMsg)'s does, so the host files the counts
//! under the node that made them. Up type 5 is outside the bus's frozen core: the layout changes
//! freely between builds.
//!
//! [`SCAN_CHANNELS`]: crate::plan::SCAN_CHANNELS

use super::DecodeError;
use super::msg::le_u32;
use crate::mac::Mac;
use crate::plan::{NUM_SCAN_CHANNELS, UNSUPPORTED_INDEX, index_of};

/// One channel's record, in bytes.
pub const LISTEN_RECORD: usize = 12;

/// The MAC and the count ahead of the records, in bytes.
pub const LISTEN_HEADER: usize = 7;

/// The most records a [`ListenMsg`] carries: every scan-table channel but 14, which no node
/// dwells on.
pub const LISTEN_CHANNELS_MAX: usize = NUM_SCAN_CHANNELS as usize - 1;

/// The longest [`ListenMsg`] body.
pub const LISTEN_MAX: usize = LISTEN_HEADER + LISTEN_RECORD * LISTEN_CHANNELS_MAX;

const _: () = assert!(LISTEN_MAX <= crate::link::MAX_NODE_PAYLOAD);

/// What one node received on one channel, over one or more dwells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenChannel {
    /// The channel number.
    pub channel: u8,
    /// Dwells the counts cover.
    pub dwells: u16,
    /// Frames of any type received while armed.
    pub frames: u32,
    /// Beacons and probe responses among them.
    pub beacons: u16,
    /// The weakest frame's RSSI, in dBm. `None` exactly when `frames` is 0.
    pub weakest_rssi: Option<i8>,
    /// The lowest noise floor the radio reported, in dBm. `None` exactly when `frames` is 0.
    pub noise_floor_min: Option<i8>,
    /// The highest noise floor the radio reported, in dBm. `None` exactly when `frames` is 0.
    pub noise_floor_max: Option<i8>,
}

impl ListenChannel {
    /// The record's bytes. The three readings encode as 0 when `frames` is 0.
    #[must_use]
    pub fn encode(&self) -> [u8; LISTEN_RECORD] {
        let reading = |value: Option<i8>| if self.frames == 0 { 0 } else { value.unwrap_or(0) };
        let mut out = [0u8; LISTEN_RECORD];
        out[0] = self.channel;
        out[1..3].copy_from_slice(&self.dwells.to_le_bytes());
        out[3..7].copy_from_slice(&self.frames.to_le_bytes());
        out[7..9].copy_from_slice(&self.beacons.to_le_bytes());
        out[9] = reading(self.weakest_rssi).to_le_bytes()[0];
        out[10] = reading(self.noise_floor_min).to_le_bytes()[0];
        out[11] = reading(self.noise_floor_max).to_le_bytes()[0];
        out
    }

    /// Read a record [`ListenMsg::decode`] has validated.
    fn read(record: &[u8; LISTEN_RECORD]) -> Self {
        let frames = le_u32(record, 3);
        let reading = |at: usize| (frames > 0).then(|| i8::from_le_bytes([record[at]]));
        Self {
            channel: record[0],
            dwells: u16::from_le_bytes([record[1], record[2]]),
            frames,
            beacons: u16::from_le_bytes([record[7], record[8]]),
            weakest_rssi: reading(9),
            noise_floor_min: reading(10),
            noise_floor_max: reading(11),
        }
    }
}

/// Whether `channel` may carry a record: in the scan table and not 14.
fn listenable(channel: u8) -> bool {
    index_of(channel).is_some_and(|idx| idx != UNSUPPORTED_INDEX)
}

/// Node → P4: what the node received on each channel since its last heartbeat.
///
/// [`Self::decode`] validates every record before returning, so [`Self::iter`] is infallible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenMsg<'a> {
    /// The node's station MAC, the address the host knows it by.
    pub mac: Mac,
    /// The records, back to back.
    records: &'a [u8],
    /// How many records follow. Always 1 to [`LISTEN_CHANNELS_MAX`].
    count: u8,
}

impl<'a> ListenMsg<'a> {
    /// Decode a body, validating every record before returning.
    ///
    /// # Errors
    /// [`DecodeError::TooShort`] under the header or for a count of 0;
    /// [`DecodeError::BadLength`] for a count past [`LISTEN_CHANNELS_MAX`] or a body that is not
    /// the header and `count` records; and [`DecodeError::UnknownChannel`] for a record whose
    /// channel is not in the scan table, or is 14.
    pub fn decode(body: &'a [u8]) -> Result<Self, DecodeError> {
        if body.len() < LISTEN_HEADER {
            return Err(DecodeError::TooShort { need: LISTEN_HEADER, got: body.len() });
        }
        let count = body[6];
        // An empty message is the same fault as one claiming records it does not carry: a body
        // this layout cannot produce.
        if count == 0 {
            return Err(DecodeError::TooShort {
                need: LISTEN_HEADER + LISTEN_RECORD,
                got: body.len(),
            });
        }
        if usize::from(count) > LISTEN_CHANNELS_MAX {
            return Err(DecodeError::BadLength { need: LISTEN_MAX, got: body.len() });
        }
        let need = LISTEN_HEADER + LISTEN_RECORD * usize::from(count);
        if body.len() != need {
            return Err(DecodeError::BadLength { need, got: body.len() });
        }
        let records = &body[LISTEN_HEADER..];
        if let Some(record) =
            records.as_chunks::<LISTEN_RECORD>().0.iter().find(|r| !listenable(r[0]))
        {
            return Err(DecodeError::UnknownChannel(record[0]));
        }
        let mut mac = [0; 6];
        mac.copy_from_slice(&body[..6]);
        Ok(Self { mac, records, count })
    }

    /// How many records the message carries.
    #[must_use]
    pub const fn count(&self) -> u8 {
        self.count
    }

    /// Every record, in the order the node sent them.
    pub fn iter(&self) -> impl Iterator<Item = ListenChannel> + 'a {
        self.records.as_chunks::<LISTEN_RECORD>().0.iter().map(ListenChannel::read)
    }

    /// Write the body of `mac` and `channels` into `out` and return its length.
    ///
    /// `None` when `channels` is empty or holds more than [`LISTEN_CHANNELS_MAX`], when a
    /// channel is not in the scan table or is 14, or when `out` is too short.
    #[must_use]
    pub fn encode_into(
        mac: Mac,
        channels: impl IntoIterator<Item = ListenChannel>,
        out: &mut [u8],
    ) -> Option<usize> {
        let mut count = 0usize;
        for channel in channels {
            if count == LISTEN_CHANNELS_MAX || !listenable(channel.channel) {
                return None;
            }
            let at = LISTEN_HEADER + LISTEN_RECORD * count;
            out.get_mut(at..at + LISTEN_RECORD)?.copy_from_slice(&channel.encode());
            count += 1;
        }
        if count == 0 {
            return None;
        }
        let header = out.get_mut(..LISTEN_HEADER)?;
        header[..6].copy_from_slice(&mac);
        // At most `LISTEN_CHANNELS_MAX`, checked above.
        header[6] = u8::try_from(count).ok()?;
        Some(LISTEN_HEADER + LISTEN_RECORD * count)
    }
}
