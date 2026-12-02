//! What a host OS says of a Bluetooth peripheral, as the radio on btleplug reads it: whether one
//! is the bridge remembered, and whether an error is the C6's refusal for want of a bond. Kept
//! apart from [`radio`](crate::radio) so the crate exports both on every target, Android's
//! included, where the radio is absent.

/// Whether a peripheral at `address`, with the OS identifier `id`, is the `remembered` one.
#[must_use]
pub fn is_remembered(remembered: &str, address: &str, id: &str) -> bool {
    remembered.eq_ignore_ascii_case(address) || remembered.eq_ignore_ascii_case(id)
}

/// Whether an OS error from a subscription or a write request is the C6's ATT refusal of a
/// link that is not encrypted with a bond it holds. The C6 answers both with Insufficient
/// Authentication (`0x05`), and each sign is how an OS words that:
///
/// - `not paired`: BlueZ's text for an ATT Insufficient Authentication, Encryption or Encryption
///   Key Size error (`org.bluez.Error.NotPermitted`), and the text btleplug passes on.
/// - `insufficient` beside `authentication` or `encryption`: CoreBluetooth's for
///   `CBATTError.insufficientAuthentication` and `.insufficientEncryption`.
///
/// Windows reports any ATT error as a bare protocol error, so it gives no sign.
#[must_use]
pub fn refused_for_bonding(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("not paired")
        || (error.contains("insufficient")
            && (error.contains("authentication") || error.contains("encryption")))
}
