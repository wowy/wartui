//! The records the app socket carries, laid out by hand like every wire in this tree.
//!
//! A frame is a `u16` little-endian length of what follows, a `u8` type and the body. Integers
//! are little-endian, and a `str` is a `u16` length and that many bytes of UTF-8. The type byte is
//! the record: wartui's are below `0x80` and the app's from `0x80` up, so each end reads the other
//! end's half and a new record is a new type and a new [`Record`] arm, with nothing reshaped.
//!
//! A decoder refuses an unknown type, an unknown enum value, a short body and bytes left after the
//! body, so the two ends never half-read each other. `tests/app_socket_records.txt` pins every
//! record's bytes, and the terminal app's Kotlin test reads the same file.

use std::fmt;
use std::io::{self, Read, Write};

/// wartui asks for the bridge's USB device.
const USB_OPEN: u8 = 0x01;
/// The app grants it, with its descriptor beside the frame.
const USB_GRANTED: u8 = 0x81;
/// The app refuses it.
const USB_REFUSED: u8 = 0x82;

/// The frame's length field: the bytes before the type.
const LENGTH_BYTES: usize = 2;

/// One record on the app socket.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::enum_variant_names, reason = "USB is the only purpose until Bluetooth's records")]
pub enum Record {
    /// wartui asks for the USB device with these ids. It opens a USB connection.
    UsbOpen {
        /// The device's vendor id.
        vid: u16,
        /// The device's product id.
        pid: u16,
    },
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
}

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

/// Why a frame is not a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordError {
    /// The frame, or the body its type names, ends early.
    Short,
    /// No record has this type.
    UnknownType(u8),
    /// A refusal names a reason no [`Refusal`] has.
    UnknownRefusal(u8),
    /// Bytes follow the body.
    Trailing(usize),
    /// A text is not UTF-8.
    NotUtf8,
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Short => f.write_str("the record ends early"),
            Self::UnknownType(kind) => write!(f, "no record has type {kind:#04x}"),
            Self::UnknownRefusal(why) => write!(f, "no refusal has reason {why}"),
            Self::Trailing(extra) => write!(f, "{extra} bytes follow the record's body"),
            Self::NotUtf8 => f.write_str("the record's text is not UTF-8"),
        }
    }
}

impl std::error::Error for RecordError {}

impl Record {
    /// The whole frame, its length included. A text longer than a frame holds is cut at a
    /// character boundary.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut frame = vec![0; LENGTH_BYTES];
        match self {
            Self::UsbOpen { vid, pid } => {
                frame.push(USB_OPEN);
                frame.extend_from_slice(&vid.to_le_bytes());
                frame.extend_from_slice(&pid.to_le_bytes());
            }
            Self::UsbGranted => frame.push(USB_GRANTED),
            Self::UsbRefused { why, text } => {
                frame.push(USB_REFUSED);
                frame.push(why.byte());
                // What the length field leaves after the type, the reason and the text's length.
                put_str(&mut frame, text, usize::from(u16::MAX) - 4);
            }
        }
        let length = u16::try_from(frame.len() - LENGTH_BYTES).unwrap_or(u16::MAX);
        frame[..LENGTH_BYTES].copy_from_slice(&length.to_le_bytes());
        frame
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
            USB_GRANTED => Self::UsbGranted,
            USB_REFUSED => {
                let why = body.u8()?;
                let why = Refusal::from_byte(why).ok_or(RecordError::UnknownRefusal(why))?;
                Self::UsbRefused { why, text: body.str()? }
            }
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
/// The writer's.
pub fn write_record(writer: &mut impl Write, record: &Record) -> io::Result<()> {
    writer.write_all(&record.encode())?;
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

    fn str(&mut self) -> Result<String, RecordError> {
        let length = usize::from(self.u16()?);
        let bytes = self.take(length)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| RecordError::NotUtf8)
    }

    fn finish(self) -> Result<(), RecordError> {
        if self.0.is_empty() { Ok(()) } else { Err(RecordError::Trailing(self.0.len())) }
    }
}

#[cfg(test)]
mod tests {
    use super::{Record, RecordError, Refusal, read_record};

    const FIXTURE: &str = include_str!("../../tests/app_socket_records.txt");

    /// The fixture's records, in its order.
    fn samples() -> Vec<Record> {
        let refused = |why, text: &str| Record::UsbRefused { why, text: text.to_string() };
        vec![
            Record::UsbOpen { vid: 0x1A86, pid: 0x55D3 },
            Record::UsbGranted,
            refused(Refusal::NoDevice, "no device"),
            refused(Refusal::Several, "several"),
            refused(Refusal::PermissionPending, "asking"),
            refused(Refusal::PermissionDenied, "denied"),
            refused(Refusal::OpenFailed, "open failed"),
            refused(Refusal::OpenFailed, "café"),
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
            Record::UsbOpen { .. } => "wartui",
            Record::UsbGranted | Record::UsbRefused { .. } => "app",
        }
    }

    #[test]
    fn app_records_match_fixture_when_samples_are_encoded() {
        let lines = fixture();
        let samples = samples();
        assert_eq!(lines.len(), samples.len());
        for (line, sample) in lines.iter().zip(&samples) {
            let frame = sample.encode();
            assert_eq!(frame, line.frame, "{sample:?}");
            assert_eq!(line.sender, sender(sample), "{sample:?}");
            assert_eq!(line.kind, frame[2], "{sample:?}");
        }
    }

    #[test]
    fn app_records_decode_to_samples_when_fixture_is_read() {
        for (line, sample) in fixture().iter().zip(samples()) {
            assert_eq!(Record::decode(&line.frame), Ok(sample));
        }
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
        let stream: Vec<u8> = samples.iter().flat_map(Record::encode).collect();
        let mut reader = stream.as_slice();
        for sample in samples {
            assert_eq!(read_record(&mut reader).unwrap(), sample);
        }
        assert!(reader.is_empty());
    }
}
