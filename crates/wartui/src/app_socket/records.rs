//! The records the app socket carries, laid out by hand like every wire in this tree.
//!
//! A frame is a `u16` little-endian length of what follows, a `u8` type and the body. Integers
//! are little-endian. A `str` is a `u16` length and that many bytes of UTF-8, and `bytes` a `u16`
//! length and that many bytes. A `bool` is one byte, `0` or `1`, and an `opt` one byte, `0` for
//! absent or `1` followed by the value. The type byte is the record: wartui's are below `0x80` and
//! the app's from `0x80` up, so each end reads the other end's half and a new record is a new type
//! and a new [`Record`] arm, with nothing reshaped.
//!
//! An encoder refuses a record whose type and body pass what the length field counts, rather than
//! clamp the length: a frame that undercounts itself leaves the reader misreading every record
//! after it. The terminal app's encoder refuses the same records.
//!
//! A decoder refuses an unknown type, tag or enum value, a `bool` other than `0` or `1`, a short
//! body and bytes left after the body, so the two ends never half-read each other.
//! `tests/app_socket_records.txt` pins every record's bytes, and the terminal app's Kotlin test
//! reads the same file.
//!
//! These are plain structs, free of `wartui-ffi`'s types, so the layout reads in one place; the
//! radio's connection converts them (`super::radio`).

use std::fmt;
use std::io::{self, Read, Write};

use wartui_bridge::pipe::RadioErrorKind;

/// wartui asks for the bridge's USB device.
const USB_OPEN: u8 = 0x01;
/// wartui opens a Bluetooth connection.
const RADIO_HELLO: u8 = 0x02;
/// wartui's radio requests and calls, one type each.
const RECALL: u8 = 0x10;
const KNOWN: u8 = 0x11;
const START_SCAN: u8 = 0x12;
const STOP_SCAN: u8 = 0x13;
const CONNECT: u8 = 0x14;
const ABANDON: u8 = 0x15;
const DISCOVER: u8 = 0x16;
const SUBSCRIBE: u8 = 0x17;
const WRITE: u8 = 0x18;
const CLOSE: u8 = 0x19;
/// The app grants the USB device, with its descriptor beside the frame.
const USB_GRANTED: u8 = 0x81;
/// The app refuses it.
const USB_REFUSED: u8 = 0x82;
/// The app's Bluetooth stack answers, hears, notifies and drops.
const COMPLETED: u8 = 0x90;
const HEARD: u8 = 0x91;
const NOTIFIED: u8 = 0x92;
const DROPPED: u8 = 0x93;

/// The frame's length field: the bytes before the type.
const LENGTH_BYTES: usize = 2;

/// The most a `str` or `bytes` field holds.
const FIELD_MAX: usize = u16::MAX as usize;

/// One record on the app socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    /// wartui asks for the USB device with these ids. It opens a USB connection.
    UsbOpen {
        /// The device's vendor id.
        vid: u16,
        /// The device's product id.
        pid: u16,
    },
    /// wartui opens a Bluetooth connection, naming what the app's driver looks for.
    RadioHello {
        /// The radio records' version, [`RADIO_VERSION`].
        version: u8,
        /// The wartui link service's UUID.
        service: String,
        /// Its Up characteristic's UUID.
        up: String,
        /// Its Down characteristic's UUID.
        down: String,
        /// The 16-bit UUID of the service data that marks a bridge.
        id: u16,
    },
    /// Whether the OS knows the peer `key` without a scan. Answered `Recalled`.
    Recall { request: u64, key: String },
    /// The peers the OS lists now. Answered `Known`.
    Known { request: u64 },
    /// Start a scan. Answered `Done`; then each device heard is a [`Record::Heard`].
    StartScan { request: u64 },
    /// Stop the scan.
    StopScan,
    /// Connect to `peer`. Answered `Connected`.
    Connect { request: u64, peer: String },
    /// Cancel a connect to `peer` that has not completed.
    Abandon { peer: String },
    /// Find the link service on `peer`. Answered `Done`.
    Discover { request: u64, peer: String },
    /// Subscribe to `peer`'s Up. Answered `Done`.
    Subscribe { request: u64, peer: String },
    /// Write `bytes` to `peer`'s Down. Answered `Done`.
    Write { request: u64, peer: String, with_response: bool, bytes: Vec<u8> },
    /// Unsubscribe from `peer`'s Up when `unsubscribe`, then disconnect it.
    Close { peer: String, unsubscribe: bool },
    /// The app grants the device: exactly one descriptor, its usbfs node, rides the same write as
    /// `SCM_RIGHTS`.
    UsbGranted,
    /// The app refuses the device.
    UsbRefused {
        /// Why.
        why: Refusal,
        /// The app's words, for the operator.
        text: String,
    },
    /// The answer to the request `request`.
    Completed { request: u64, outcome: Outcome },
    /// A device the scan heard.
    Heard(Device),
    /// One notification's value from `peer`'s Up.
    Notified { peer: String, bytes: Vec<u8> },
    /// The link to `peer` dropped.
    Dropped { peer: String, kind: RadioErrorKind, text: String },
}

/// The version [`Record::RadioHello`] names.
pub const RADIO_VERSION: u8 = 1;

/// Why the app refused a USB device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No such device is attached.
    NoDevice,
    /// Several are attached, and the app does not pick one.
    Several,
    /// Android is asking the operator for permission.
    PermissionPending,
    /// The operator refused permission.
    PermissionDenied,
    /// Android would not open the device.
    OpenFailed,
}

impl Refusal {
    const fn byte(self) -> u8 {
        match self {
            Self::NoDevice => 1,
            Self::Several => 2,
            Self::PermissionPending => 3,
            Self::PermissionDenied => 4,
            Self::OpenFailed => 5,
        }
    }

    const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::NoDevice),
            2 => Some(Self::Several),
            3 => Some(Self::PermissionPending),
            4 => Some(Self::PermissionDenied),
            5 => Some(Self::OpenFailed),
            _ => None,
        }
    }
}

/// How the app's stack answered a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Done: `StartScan`, `Discover`, `Subscribe` and `Write`.
    Done,
    /// Whether the OS knows the key `Recall` asked for.
    Recalled { known: bool },
    /// The peers `Known` lists.
    Known { devices: Vec<Device> },
    /// `Connect` holds a link: `made` by this call, and its ATT MTU.
    Connected { made: bool, mtu: u16 },
    /// The request failed.
    Failed { kind: RadioErrorKind, text: String },
}

/// An outcome's tag.
const DONE: u8 = 1;
const RECALLED: u8 = 2;
const KNOWN_PEERS: u8 = 3;
const CONNECTED: u8 = 4;
const FAILED: u8 = 5;

/// A device the app's stack heard or lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// The key the OS knows it by.
    pub peer: String,
    /// The service data it advertises under the id UUID, when the OS has it.
    pub id: Option<Vec<u8>>,
    /// The name it advertises, when the OS heard one.
    pub name: Option<String>,
    /// Heard advertising now, rather than only listed.
    pub live: bool,
}

/// `kind` on the wire.
const fn kind_byte(kind: RadioErrorKind) -> u8 {
    match kind {
        RadioErrorKind::NoAdapter => 1,
        RadioErrorKind::NotBonded => 2,
        RadioErrorKind::Disconnected => 3,
        RadioErrorKind::NoService => 4,
        RadioErrorKind::PoweredOff => 5,
        RadioErrorKind::Unauthorized => 6,
        RadioErrorKind::PeerForgotBond => 7,
        RadioErrorKind::Other => 8,
    }
}

/// The kind `byte` names.
const fn kind_from_byte(byte: u8) -> Option<RadioErrorKind> {
    match byte {
        1 => Some(RadioErrorKind::NoAdapter),
        2 => Some(RadioErrorKind::NotBonded),
        3 => Some(RadioErrorKind::Disconnected),
        4 => Some(RadioErrorKind::NoService),
        5 => Some(RadioErrorKind::PoweredOff),
        6 => Some(RadioErrorKind::Unauthorized),
        7 => Some(RadioErrorKind::PeerForgotBond),
        8 => Some(RadioErrorKind::Other),
        _ => None,
    }
}

/// Why a frame is not a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordError {
    /// The frame, or the body its type names, ends early.
    Short,
    /// No record has this type.
    UnknownType(u8),
    /// A refusal names a reason no [`Refusal`] has.
    UnknownRefusal(u8),
    /// A completion's outcome has a tag no [`Outcome`] has.
    UnknownOutcome(u8),
    /// An error names a kind no [`RadioErrorKind`] has.
    UnknownKind(u8),
    /// A `bool` is neither `0` nor `1`.
    NotBool(u8),
    /// An `opt` is neither `0` nor `1`.
    NotOpt(u8),
    /// Bytes follow the body.
    Trailing(usize),
    /// A text is not UTF-8.
    NotUtf8,
    /// A record's type and body, this many bytes, pass what a frame's length counts.
    TooLong(usize),
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Short => f.write_str("the record ends early"),
            Self::UnknownType(kind) => write!(f, "no record has type {kind:#04x}"),
            Self::UnknownRefusal(why) => write!(f, "no refusal has reason {why}"),
            Self::UnknownOutcome(tag) => write!(f, "no outcome has tag {tag}"),
            Self::UnknownKind(kind) => write!(f, "no radio error has kind {kind}"),
            Self::NotBool(byte) => write!(f, "{byte} is not a bool"),
            Self::NotOpt(byte) => write!(f, "{byte} is not an option's tag"),
            Self::Trailing(extra) => write!(f, "{extra} bytes follow the record's body"),
            Self::NotUtf8 => f.write_str("the record's text is not UTF-8"),
            Self::TooLong(size) => write!(f, "a record of {size} bytes fits no frame"),
        }
    }
}

impl std::error::Error for RecordError {}

impl Record {
    /// The record's type byte.
    #[must_use]
    pub const fn kind(&self) -> u8 {
        match self {
            Self::UsbOpen { .. } => USB_OPEN,
            Self::RadioHello { .. } => RADIO_HELLO,
            Self::Recall { .. } => RECALL,
            Self::Known { .. } => KNOWN,
            Self::StartScan { .. } => START_SCAN,
            Self::StopScan => STOP_SCAN,
            Self::Connect { .. } => CONNECT,
            Self::Abandon { .. } => ABANDON,
            Self::Discover { .. } => DISCOVER,
            Self::Subscribe { .. } => SUBSCRIBE,
            Self::Write { .. } => WRITE,
            Self::Close { .. } => CLOSE,
            Self::UsbGranted => USB_GRANTED,
            Self::UsbRefused { .. } => USB_REFUSED,
            Self::Completed { .. } => COMPLETED,
            Self::Heard(_) => HEARD,
            Self::Notified { .. } => NOTIFIED,
            Self::Dropped { .. } => DROPPED,
        }
    }

    /// The whole frame, its length included. A `str` or `bytes` longer than its length holds is
    /// cut, a text at a character boundary, and a refusal's text is cut to what the frame leaves,
    /// so a refusal always fits. wartui's own records stay far inside a frame: the longest is a
    /// write, at most an MTU.
    ///
    /// # Errors
    /// [`RecordError::TooLong`] when the record still fits no frame.
    pub fn encode(&self) -> Result<Vec<u8>, RecordError> {
        let mut frame = vec![0; LENGTH_BYTES];
        frame.push(self.kind());
        match self {
            Self::UsbOpen { vid, pid } => {
                frame.extend_from_slice(&vid.to_le_bytes());
                frame.extend_from_slice(&pid.to_le_bytes());
            }
            Self::RadioHello { version, service, up, down, id } => {
                frame.push(*version);
                put_str(&mut frame, service, FIELD_MAX);
                put_str(&mut frame, up, FIELD_MAX);
                put_str(&mut frame, down, FIELD_MAX);
                frame.extend_from_slice(&id.to_le_bytes());
            }
            Self::Recall { request, key } => {
                frame.extend_from_slice(&request.to_le_bytes());
                put_str(&mut frame, key, FIELD_MAX);
            }
            Self::Known { request } | Self::StartScan { request } => {
                frame.extend_from_slice(&request.to_le_bytes());
            }
            Self::StopScan | Self::UsbGranted => {}
            Self::Connect { request, peer }
            | Self::Discover { request, peer }
            | Self::Subscribe { request, peer } => {
                frame.extend_from_slice(&request.to_le_bytes());
                put_str(&mut frame, peer, FIELD_MAX);
            }
            Self::Abandon { peer } => put_str(&mut frame, peer, FIELD_MAX),
            Self::Write { request, peer, with_response, bytes } => {
                frame.extend_from_slice(&request.to_le_bytes());
                put_str(&mut frame, peer, FIELD_MAX);
                frame.push(u8::from(*with_response));
                put_bytes(&mut frame, bytes);
            }
            Self::Close { peer, unsubscribe } => {
                put_str(&mut frame, peer, FIELD_MAX);
                frame.push(u8::from(*unsubscribe));
            }
            Self::UsbRefused { why, text } => {
                frame.push(why.byte());
                // What the length field leaves after the type, the reason and the text's length.
                put_str(&mut frame, text, FIELD_MAX - 4);
            }
            Self::Completed { request, outcome } => {
                frame.extend_from_slice(&request.to_le_bytes());
                put_outcome(&mut frame, outcome);
            }
            Self::Heard(device) => put_device(&mut frame, device),
            Self::Notified { peer, bytes } => {
                put_str(&mut frame, peer, FIELD_MAX);
                put_bytes(&mut frame, bytes);
            }
            Self::Dropped { peer, kind, text } => {
                put_str(&mut frame, peer, FIELD_MAX);
                frame.push(kind_byte(*kind));
                put_str(&mut frame, text, FIELD_MAX);
            }
        }
        let size = frame.len() - LENGTH_BYTES;
        let length = u16::try_from(size).map_err(|_| RecordError::TooLong(size))?;
        frame[..LENGTH_BYTES].copy_from_slice(&length.to_le_bytes());
        Ok(frame)
    }

    /// The record in `frame`, which is the whole frame, its length included.
    ///
    /// # Errors
    /// When `frame` is not exactly one record.
    pub fn decode(frame: &[u8]) -> Result<Self, RecordError> {
        let (length, rest) = frame.split_at_checked(LENGTH_BYTES).ok_or(RecordError::Short)?;
        let length = usize::from(u16::from_le_bytes([length[0], length[1]]));
        if rest.len() < length {
            return Err(RecordError::Short);
        }
        if rest.len() > length {
            return Err(RecordError::Trailing(rest.len() - length));
        }
        let (&kind, body) = rest.split_first().ok_or(RecordError::Short)?;
        let mut body = Body(body);
        let record = match kind {
            USB_OPEN => Self::UsbOpen { vid: body.u16()?, pid: body.u16()? },
            RADIO_HELLO => Self::RadioHello {
                version: body.u8()?,
                service: body.str()?,
                up: body.str()?,
                down: body.str()?,
                id: body.u16()?,
            },
            RECALL => Self::Recall { request: body.u64()?, key: body.str()? },
            KNOWN => Self::Known { request: body.u64()? },
            START_SCAN => Self::StartScan { request: body.u64()? },
            STOP_SCAN => Self::StopScan,
            CONNECT => Self::Connect { request: body.u64()?, peer: body.str()? },
            ABANDON => Self::Abandon { peer: body.str()? },
            DISCOVER => Self::Discover { request: body.u64()?, peer: body.str()? },
            SUBSCRIBE => Self::Subscribe { request: body.u64()?, peer: body.str()? },
            WRITE => Self::Write {
                request: body.u64()?,
                peer: body.str()?,
                with_response: body.bool()?,
                bytes: body.bytes()?,
            },
            CLOSE => Self::Close { peer: body.str()?, unsubscribe: body.bool()? },
            USB_GRANTED => Self::UsbGranted,
            USB_REFUSED => {
                let why = body.u8()?;
                let why = Refusal::from_byte(why).ok_or(RecordError::UnknownRefusal(why))?;
                Self::UsbRefused { why, text: body.str()? }
            }
            COMPLETED => Self::Completed { request: body.u64()?, outcome: body.outcome()? },
            HEARD => Self::Heard(body.device()?),
            NOTIFIED => Self::Notified { peer: body.str()?, bytes: body.bytes()? },
            DROPPED => Self::Dropped { peer: body.str()?, kind: body.kind()?, text: body.str()? },
            other => return Err(RecordError::UnknownType(other)),
        };
        body.finish()?;
        Ok(record)
    }
}

/// Read one record from `reader`, and nothing past it.
///
/// # Errors
/// The reader's error, `UnexpectedEof` when it ends inside a frame, or `InvalidData` carrying the
/// [`RecordError`] when the frame is not a record.
pub fn read_record(reader: &mut impl Read) -> io::Result<Record> {
    let mut frame = vec![0; LENGTH_BYTES];
    reader.read_exact(&mut frame)?;
    let length = usize::from(u16::from_le_bytes([frame[0], frame[1]]));
    frame.resize(LENGTH_BYTES + length, 0);
    reader.read_exact(&mut frame[LENGTH_BYTES..])?;
    Record::decode(&frame).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Write `record` to `writer` as one frame.
///
/// # Errors
/// `InvalidInput` carrying the [`RecordError`] when the record fits no frame, with nothing
/// written, else the writer's.
pub fn write_record(writer: &mut impl Write, record: &Record) -> io::Result<()> {
    let frame = record.encode().map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    writer.write_all(&frame)?;
    writer.flush()
}

/// Append `text` as a `str`, cut to at most `max` bytes of UTF-8.
fn put_str(frame: &mut Vec<u8>, text: &str, max: usize) {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let length = u16::try_from(end).unwrap_or(u16::MAX);
    frame.extend_from_slice(&length.to_le_bytes());
    frame.extend_from_slice(&text.as_bytes()[..usize::from(length)]);
}

/// Append `bytes` as `bytes`, cut to what its length holds.
fn put_bytes(frame: &mut Vec<u8>, bytes: &[u8]) {
    let length = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    frame.extend_from_slice(&length.to_le_bytes());
    frame.extend_from_slice(&bytes[..usize::from(length)]);
}

/// Append `value` as an `opt`, its value written by `put`.
fn put_opt<T: ?Sized>(frame: &mut Vec<u8>, value: Option<&T>, put: impl FnOnce(&mut Vec<u8>, &T)) {
    match value {
        None => frame.push(0),
        Some(value) => {
            frame.push(1);
            put(frame, value);
        }
    }
}

fn put_device(frame: &mut Vec<u8>, device: &Device) {
    put_str(frame, &device.peer, FIELD_MAX);
    put_opt(frame, device.id.as_deref(), put_bytes);
    put_opt(frame, device.name.as_deref(), |frame, name| put_str(frame, name, FIELD_MAX));
    frame.push(u8::from(device.live));
}

fn put_outcome(frame: &mut Vec<u8>, outcome: &Outcome) {
    match outcome {
        Outcome::Done => frame.push(DONE),
        Outcome::Recalled { known } => {
            frame.push(RECALLED);
            frame.push(u8::from(*known));
        }
        Outcome::Known { devices } => {
            frame.push(KNOWN_PEERS);
            let count = u16::try_from(devices.len()).unwrap_or(u16::MAX);
            frame.extend_from_slice(&count.to_le_bytes());
            for device in &devices[..usize::from(count)] {
                put_device(frame, device);
            }
        }
        Outcome::Connected { made, mtu } => {
            frame.push(CONNECTED);
            frame.push(u8::from(*made));
            frame.extend_from_slice(&mtu.to_le_bytes());
        }
        Outcome::Failed { kind, text } => {
            frame.push(FAILED);
            frame.push(kind_byte(*kind));
            put_str(frame, text, FIELD_MAX);
        }
    }
}

/// A record's body, read from the front.
struct Body<'a>(&'a [u8]);

impl Body<'_> {
    fn take(&mut self, count: usize) -> Result<&[u8], RecordError> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(RecordError::Short)?;
        self.0 = rest;
        Ok(taken)
    }

    fn u8(&mut self) -> Result<u8, RecordError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, RecordError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u64(&mut self) -> Result<u64, RecordError> {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(bytes))
    }

    fn bool(&mut self) -> Result<bool, RecordError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(RecordError::NotBool(other)),
        }
    }

    fn bytes(&mut self) -> Result<Vec<u8>, RecordError> {
        let length = usize::from(self.u16()?);
        Ok(self.take(length)?.to_vec())
    }

    fn str(&mut self) -> Result<String, RecordError> {
        String::from_utf8(self.bytes()?).map_err(|_| RecordError::NotUtf8)
    }

    /// An `opt`, its value read by `read`.
    fn opt<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, RecordError>,
    ) -> Result<Option<T>, RecordError> {
        match self.u8()? {
            0 => Ok(None),
            1 => read(self).map(Some),
            other => Err(RecordError::NotOpt(other)),
        }
    }

    fn kind(&mut self) -> Result<RadioErrorKind, RecordError> {
        let kind = self.u8()?;
        kind_from_byte(kind).ok_or(RecordError::UnknownKind(kind))
    }

    fn device(&mut self) -> Result<Device, RecordError> {
        Ok(Device {
            peer: self.str()?,
            id: self.opt(Self::bytes)?,
            name: self.opt(Self::str)?,
            live: self.bool()?,
        })
    }

    fn outcome(&mut self) -> Result<Outcome, RecordError> {
        Ok(match self.u8()? {
            DONE => Outcome::Done,
            RECALLED => Outcome::Recalled { known: self.bool()? },
            KNOWN_PEERS => {
                let count = self.u16()?;
                let devices = (0..count).map(|_| self.device()).collect::<Result<_, _>>()?;
                Outcome::Known { devices }
            }
            CONNECTED => Outcome::Connected { made: self.bool()?, mtu: self.u16()? },
            FAILED => Outcome::Failed { kind: self.kind()?, text: self.str()? },
            other => return Err(RecordError::UnknownOutcome(other)),
        })
    }

    fn finish(self) -> Result<(), RecordError> {
        if self.0.is_empty() { Ok(()) } else { Err(RecordError::Trailing(self.0.len())) }
    }
}

#[cfg(test)]
mod tests {
    use wartui_bridge::pipe::RadioErrorKind;

    use super::{
        Device, Outcome, RADIO_VERSION, Record, RecordError, Refusal, kind_byte, kind_from_byte,
        read_record, write_record,
    };

    const FIXTURE: &str = include_str!("../../tests/app_socket_records.txt");

    /// The peer the radio samples name.
    const PEER: &str = "02:00:5E:10:44:C0";

    /// A bridge heard advertising, with its id and name.
    fn advertising() -> Device {
        Device {
            peer: PEER.to_string(),
            id: Some(vec![0x44, 0xC0]),
            name: Some("wartui 44:C0".to_string()),
            live: true,
        }
    }

    /// A peer listed with nothing heard of it.
    fn listed(peer: &str) -> Device {
        Device { peer: peer.to_string(), id: None, name: None, live: false }
    }

    /// The fixture's records, in its order.
    fn samples() -> Vec<Record> {
        let refused = |why, text: &str| Record::UsbRefused { why, text: text.to_string() };
        let peer = || PEER.to_string();
        let completed = |request, outcome| Record::Completed { request, outcome };
        vec![
            Record::UsbOpen { vid: 0x1A86, pid: 0x55D3 },
            Record::UsbGranted,
            refused(Refusal::NoDevice, "no device"),
            refused(Refusal::Several, "several"),
            refused(Refusal::PermissionPending, "asking"),
            refused(Refusal::PermissionDenied, "denied"),
            refused(Refusal::OpenFailed, "open failed"),
            refused(Refusal::OpenFailed, "café"),
            Record::RadioHello {
                version: RADIO_VERSION,
                service: "f2410001-d870-4eb6-a5a0-ed645732a877".to_string(),
                up: "f2410002-d870-4eb6-a5a0-ed645732a877".to_string(),
                down: "f2410003-d870-4eb6-a5a0-ed645732a877".to_string(),
                id: 0x5754,
            },
            Record::Recall { request: 1, key: peer() },
            Record::Known { request: 2 },
            Record::StartScan { request: 3 },
            Record::StopScan,
            Record::Connect { request: 4, peer: peer() },
            Record::Abandon { peer: peer() },
            Record::Discover { request: 0x0102_0304_0506_0708, peer: peer() },
            Record::Subscribe { request: 6, peer: peer() },
            Record::Write {
                request: 7,
                peer: peer(),
                with_response: true,
                bytes: vec![0x00, 0x05, 0xA1],
            },
            Record::Write {
                request: 8,
                peer: peer(),
                with_response: false,
                bytes: vec![0xFF, 0x10],
            },
            Record::Close { peer: peer(), unsubscribe: true },
            Record::Close { peer: peer(), unsubscribe: false },
            completed(1, Outcome::Done),
            completed(2, Outcome::Recalled { known: true }),
            completed(3, Outcome::Recalled { known: false }),
            completed(4, Outcome::Known { devices: vec![] }),
            completed(
                5,
                Outcome::Known { devices: vec![advertising(), listed("02:00:5E:10:A1:B0")] },
            ),
            completed(6, Outcome::Connected { made: true, mtu: 185 }),
            completed(7, Outcome::Connected { made: false, mtu: 23 }),
            completed(
                8,
                Outcome::Failed {
                    kind: RadioErrorKind::NoService,
                    text: "no wartui service".to_string(),
                },
            ),
            Record::Heard(advertising()),
            Record::Heard(listed(PEER)),
            Record::Notified { peer: peer(), bytes: vec![0x00, 0x2A, 0xFF] },
            Record::Dropped {
                peer: peer(),
                kind: RadioErrorKind::Disconnected,
                text: "the link dropped".to_string(),
            },
        ]
    }

    /// A fixture line: who sends it, its type, and its frame.
    struct Line {
        sender: String,
        kind: u8,
        frame: Vec<u8>,
    }

    fn fixture() -> Vec<Line> {
        let mut lines = FIXTURE.lines();
        assert_eq!(lines.next(), Some("records-version 1"));
        lines
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let fields: Vec<&str> = line.split(' ').collect();
                let [sender, kind, frame] = fields[..] else { panic!("not a sample: {line}") };
                Line {
                    sender: sender.to_string(),
                    kind: u8::from_str_radix(kind, 16).unwrap(),
                    frame: hex(frame),
                }
            })
            .collect()
    }

    fn hex(text: &str) -> Vec<u8> {
        assert_eq!(text, text.to_lowercase(), "the fixture's hex is lowercase");
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    fn sender(record: &Record) -> &'static str {
        match record {
            Record::UsbOpen { .. }
            | Record::RadioHello { .. }
            | Record::Recall { .. }
            | Record::Known { .. }
            | Record::StartScan { .. }
            | Record::StopScan
            | Record::Connect { .. }
            | Record::Abandon { .. }
            | Record::Discover { .. }
            | Record::Subscribe { .. }
            | Record::Write { .. }
            | Record::Close { .. } => "wartui",
            Record::UsbGranted
            | Record::UsbRefused { .. }
            | Record::Completed { .. }
            | Record::Heard(_)
            | Record::Notified { .. }
            | Record::Dropped { .. } => "app",
        }
    }

    #[test]
    fn app_records_match_fixture_when_samples_are_encoded() {
        let lines = fixture();
        let samples = samples();
        assert_eq!(lines.len(), samples.len());
        for (line, sample) in lines.iter().zip(&samples) {
            let frame = sample.encode().unwrap();
            assert_eq!(frame, line.frame, "{sample:?}");
            assert_eq!(line.sender, sender(sample), "{sample:?}");
            // The app's types are from 0x80 up.
            assert_eq!(sample.kind() >= 0x80, line.sender == "app", "{sample:?}");
            assert_eq!(line.kind, frame[2], "{sample:?}");
        }
    }

    #[test]
    fn app_records_decode_to_samples_when_fixture_is_read() {
        let lines = fixture();
        assert_eq!(lines.len(), samples().len());
        for (line, sample) in lines.iter().zip(samples()) {
            assert_eq!(Record::decode(&line.frame), Ok(sample));
        }
    }

    #[test]
    fn app_records_round_trip_every_error_kind_when_encoded() {
        let kinds = [
            RadioErrorKind::NoAdapter,
            RadioErrorKind::NotBonded,
            RadioErrorKind::Disconnected,
            RadioErrorKind::NoService,
            RadioErrorKind::PoweredOff,
            RadioErrorKind::Unauthorized,
            RadioErrorKind::PeerForgotBond,
            RadioErrorKind::Other,
        ];
        for (byte, kind) in (1..).zip(kinds) {
            assert_eq!(kind_byte(kind), byte, "{kind:?}");
            assert_eq!(kind_from_byte(byte), Some(kind));
            let dropped = Record::Dropped { peer: PEER.to_string(), kind, text: String::new() };
            assert_eq!(Record::decode(&dropped.encode().unwrap()), Ok(dropped));
            let failed = Outcome::Failed { kind, text: "no".to_string() };
            let completed = Record::Completed { request: 9, outcome: failed };
            assert_eq!(Record::decode(&completed.encode().unwrap()), Ok(completed));
        }
    }

    #[test]
    fn app_records_reject_bool_when_byte_is_not_zero_or_one() {
        // `Close { peer: "p", unsubscribe: 2 }`.
        let close = [0x05, 0x00, 0x19, 0x01, 0x00, b'p', 0x02];
        assert_eq!(Record::decode(&close), Err(RecordError::NotBool(2)));
        // `Heard { peer: "p", id: 2 .. }`: an `opt` whose tag is neither.
        let heard = [0x07, 0x00, 0x91, 0x01, 0x00, b'p', 0x02, 0x00, 0x00];
        assert_eq!(Record::decode(&heard), Err(RecordError::NotOpt(2)));
    }

    #[test]
    fn app_records_reject_outcome_when_tag_is_unknown() {
        // `Completed { request: 1 }` with outcome tags 0 and 6.
        for tag in [0, 6] {
            let frame = [0x0A, 0x00, 0x90, 0x01, 0, 0, 0, 0, 0, 0, 0, tag];
            assert_eq!(Record::decode(&frame), Err(RecordError::UnknownOutcome(tag)));
        }
    }

    #[test]
    fn app_records_reject_error_when_kind_is_unknown() {
        // `Dropped { peer: "p", kind: 0 or 9, text: "" }`.
        for kind in [0, 9] {
            let frame = [0x07, 0x00, 0x93, 0x01, 0x00, b'p', kind, 0x00, 0x00];
            assert_eq!(Record::decode(&frame), Err(RecordError::UnknownKind(kind)));
        }
        // `Completed { request: 1, Failed { kind: 9, text: "" } }`.
        let frame = [0x0D, 0x00, 0x90, 0x01, 0, 0, 0, 0, 0, 0, 0, 0x05, 0x09, 0x00, 0x00];
        assert_eq!(Record::decode(&frame), Err(RecordError::UnknownKind(9)));
    }

    #[test]
    fn app_records_reject_record_when_type_is_unknown() {
        assert_eq!(Record::decode(&[0x01, 0x00, 0x7F]), Err(RecordError::UnknownType(0x7F)));
    }

    #[test]
    fn app_records_reject_record_when_body_is_short() {
        // A `UsbOpen` whose length counts a pid one byte short.
        assert_eq!(Record::decode(&[0x04, 0x00, 0x01, 0x86, 0x1A, 0xD3]), Err(RecordError::Short));
        // A refusal whose text is shorter than its length.
        assert_eq!(
            Record::decode(&[0x06, 0x00, 0x82, 0x01, 0x03, 0x00, b'n', b'o']),
            Err(RecordError::Short)
        );
        // A frame shorter than its own length field.
        assert_eq!(Record::decode(&[0x05, 0x00, 0x01, 0x86]), Err(RecordError::Short));
        // A `Known` whose request is seven bytes.
        assert_eq!(
            Record::decode(&[0x08, 0x00, 0x11, 1, 0, 0, 0, 0, 0, 0]),
            Err(RecordError::Short)
        );
    }

    #[test]
    fn app_records_reject_record_when_bytes_follow_body() {
        // The length counts a byte past the empty grant.
        assert_eq!(Record::decode(&[0x02, 0x00, 0x81, 0x00]), Err(RecordError::Trailing(1)));
        // The frame runs past its length.
        assert_eq!(Record::decode(&[0x01, 0x00, 0x81, 0x00]), Err(RecordError::Trailing(1)));
    }

    #[test]
    fn app_records_reject_refusal_when_reason_is_unknown() {
        assert_eq!(
            Record::decode(&[0x04, 0x00, 0x82, 0x06, 0x00, 0x00]),
            Err(RecordError::UnknownRefusal(6))
        );
    }

    #[test]
    fn app_records_read_one_record_when_stream_holds_several() {
        let samples = samples();
        let stream: Vec<u8> = samples.iter().flat_map(|sample| sample.encode().unwrap()).collect();
        let mut reader = stream.as_slice();
        for sample in samples {
            assert_eq!(read_record(&mut reader).unwrap(), sample);
        }
        assert!(reader.is_empty());
    }

    /// A notification whose type and body come to `size` bytes: the type, the peer `"p"` as a
    /// `str` (3) and its bytes' length (2) leave `size - 6` for the bytes.
    fn notified_of_size(size: usize) -> Record {
        Record::Notified { peer: "p".to_string(), bytes: vec![0xA5; size - 6] }
    }

    #[test]
    fn app_records_refuse_write_when_bytes_leave_no_room_for_frame() {
        let write = Record::Write {
            request: 1,
            peer: PEER.to_string(),
            with_response: false,
            bytes: vec![0; 65_535],
        };
        // The type, the request, the peer's `str`, the bool and the bytes' `bytes`.
        let size = 1 + 8 + 2 + PEER.len() + 1 + 2 + 65_535;
        assert_eq!(write.encode(), Err(RecordError::TooLong(size)));
    }

    #[test]
    fn app_records_round_trip_record_when_it_fills_frame_exactly() {
        let largest = notified_of_size(65_535);
        let frame = largest.encode().unwrap();
        assert_eq!(frame.len(), 2 + 65_535);
        assert_eq!(frame[..2], [0xFF, 0xFF]);
        assert_eq!(Record::decode(&frame), Ok(largest));
        assert_eq!(notified_of_size(65_536).encode(), Err(RecordError::TooLong(65_536)));
    }

    #[test]
    fn app_records_write_nothing_when_record_fits_no_frame() {
        let mut written = Vec::new();
        let error = write_record(&mut written, &notified_of_size(65_536)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert!(error.to_string().contains("fits no frame"), "{error}");
        assert!(written.is_empty());
    }

    #[test]
    fn app_records_cut_refusal_text_when_it_passes_frame() {
        let refused = Record::UsbRefused { why: Refusal::OpenFailed, text: "x".repeat(70_000) };
        let frame = refused.encode().unwrap();
        assert_eq!(frame.len(), 2 + 65_535);
        let Ok(Record::UsbRefused { why: Refusal::OpenFailed, text }) = Record::decode(&frame)
        else {
            panic!("not a refusal")
        };
        assert_eq!(text, "x".repeat(65_531));
    }
}
