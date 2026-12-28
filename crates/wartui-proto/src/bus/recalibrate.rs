//! The request that a node calibrate its receiver again, and the node's answer.
//!
//! Nodes that calibrate at the same moment spoil each other's, so a node never does it by itself
//! (`firmware/node/src/calibrate.rs`). The P4 asks each node once after every boot, one node at a
//! time ([`crate::calibrate`]). A node can still be deaf to weak frames on a channel, which only the
//! host can tell, from what the node hears over a drive. So the host asks too, and spaces its
//! requests, and the P4 keeps its own clear of them.
//!
//! [`Recalibrate`] has no body. [`Recalibrated`] is nine bytes, little-endian:
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 6 | the node's MAC |
//! | 6 | 1 | the result ([`Recalibration`]) |
//! | 7 | 2 | how long the calibration took, in ms, 0 when none was attempted |
//!
//! The MAC names the node, as [`PanicMsg`](super::PanicMsg)'s does, so the host files the answer
//! under the node that gave it. Down type 8 and up type 6 are outside the bus's frozen core: both
//! layouts change freely between builds. A request taken twice calibrates twice, which is
//! harmless.

use super::DecodeError;
use super::msg::fixed;
use crate::mac::Mac;

/// Length of a [`Recalibrate`]'s body: none.
pub const RECALIBRATE_LEN: usize = 0;

/// Length of a [`Recalibrated`]'s body.
pub const RECALIBRATED_LEN: usize = 9;

/// P4 → node: calibrate the receiver again. The P4 and the host both write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recalibrate;

impl Recalibrate {
    /// Decode an empty body.
    ///
    /// # Errors
    /// [`DecodeError::BadLength`] for a body that is not empty.
    pub fn decode(body: &[u8]) -> Result<Self, DecodeError> {
        fixed(body, RECALIBRATE_LEN)?;
        Ok(Self)
    }

    /// The empty body.
    #[must_use]
    pub const fn encode(&self) -> [u8; RECALIBRATE_LEN] {
        []
    }
}

/// What came of a [`Recalibrate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Recalibration {
    /// The receiver calibrated.
    Calibrated = 1,
    /// The node tried, and its PHY library did not calibrate.
    NotCalibrated = 2,
    /// The node's radio is off until it restarts, so it did not try.
    RadioOff = 3,
    /// An update was running, so it did not try.
    Updating = 4,
}

impl Recalibration {
    /// The result byte.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// The result a byte names, if this build knows it.
    #[must_use]
    pub const fn from_u8(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Calibrated),
            2 => Some(Self::NotCalibrated),
            3 => Some(Self::RadioOff),
            4 => Some(Self::Updating),
            _ => None,
        }
    }

    /// Whether the node tried to calibrate.
    #[must_use]
    pub const fn attempted(self) -> bool {
        matches!(self, Self::Calibrated | Self::NotCalibrated)
    }
}

/// Node → P4: the answer to a [`Recalibrate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recalibrated {
    /// The node's station MAC, the address the host knows it by.
    pub mac: Mac,
    /// What came of it.
    pub result: Recalibration,
    /// How long the calibration took, in milliseconds, saturating. 0 when none was attempted.
    pub took_ms: u16,
}

impl Recalibrated {
    /// Decode a body.
    ///
    /// # Errors
    /// [`DecodeError::BadLength`] for a body that is not [`RECALIBRATED_LEN`] bytes, and
    /// [`DecodeError::UnknownResult`] for a result this build does not know.
    pub fn decode(body: &[u8]) -> Result<Self, DecodeError> {
        fixed(body, RECALIBRATED_LEN)?;
        let mut mac = [0; 6];
        mac.copy_from_slice(&body[..6]);
        Ok(Self {
            mac,
            result: Recalibration::from_u8(body[6]).ok_or(DecodeError::UnknownResult(body[6]))?,
            took_ms: u16::from_le_bytes([body[7], body[8]]),
        })
    }

    /// The body's bytes.
    #[must_use]
    pub fn encode(&self) -> [u8; RECALIBRATED_LEN] {
        let mut out = [0; RECALIBRATED_LEN];
        out[..6].copy_from_slice(&self.mac);
        out[6] = self.result.as_u8();
        out[7..].copy_from_slice(&self.took_ms.to_le_bytes());
        out
    }
}
