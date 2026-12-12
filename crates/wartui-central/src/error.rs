//! TrouBLE's failures as the driver's kinds. The match is on typed values, never on text.

use std::fmt::Display;

use bt_hci::param::Status;
use trouble_host::att::AttErrorCode;
use trouble_host::{BleHostError, Error};
use wartui_bridge::pipe::{RadioError, RadioErrorKind};

/// `error` as the driver's kind, in TrouBLE's words.
pub(crate) fn radio<E: Display>(error: &BleHostError<E>) -> RadioError {
    RadioError::new(kind(error), words(error))
}

/// An [`RadioErrorKind::Other`] in the words `text`.
pub(crate) fn other(text: impl Into<String>) -> RadioError {
    RadioError::new(RadioErrorKind::Other, text)
}

fn kind<E>(error: &BleHostError<E>) -> RadioErrorKind {
    match error {
        BleHostError::BleHost(Error::Att(
            AttErrorCode::INSUFFICIENT_AUTHENTICATION
            | AttErrorCode::INSUFFICIENT_ENCRYPTION
            | AttErrorCode::INSUFFICIENT_ENCRYPTION_KEY_SIZE,
        )) => RadioErrorKind::NotBonded,
        BleHostError::BleHost(Error::Disconnected) => RadioErrorKind::Disconnected,
        _ => RadioErrorKind::Other,
    }
}

pub(crate) fn words<E: Display>(error: &BleHostError<E>) -> String {
    match error {
        BleHostError::Controller(error) => error.to_string(),
        BleHostError::BleHost(error) => host(error),
    }
}

/// Why the stack's runner ended, which ends the radio. A host error there is the stack's own
/// failure and says nothing of a device, whatever its name.
pub(crate) fn stopped<E: Display>(error: &BleHostError<E>) -> RadioError {
    match error {
        BleHostError::Controller(error) => other(error.to_string()),
        BleHostError::BleHost(error) => other(format!("the Bluetooth host failed: {error:?}")),
    }
}

/// What a host error says. None of its variants holds a key.
pub(crate) fn host(error: &Error) -> String {
    match error {
        Error::Att(code) => format!("the device refused: {code}"),
        Error::Security(reason) => reason.to_string(),
        Error::Hci(error) => format!("the Bluetooth adapter refused: {error}"),
        Error::Disconnected => "the device disconnected".to_owned(),
        Error::Timeout => "no answer in time".to_owned(),
        error => format!("the Bluetooth host failed: {error:?}"),
    }
}

/// Why a link ended, from its disconnection's `reason`.
pub(crate) fn reason(reason: Status) -> String {
    if reason == Status::CONN_TERMINATED_BY_LOCAL_HOST {
        return "the link was closed".to_owned();
    }
    format!("the device disconnected: {reason:?}")
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use super::*;

    fn of(error: Error) -> RadioErrorKind {
        radio(&BleHostError::<Infallible>::BleHost(error)).kind
    }

    #[test]
    fn radio_error_is_not_bonded_when_att_refuses_the_links_security() {
        for code in [
            AttErrorCode::INSUFFICIENT_AUTHENTICATION,
            AttErrorCode::INSUFFICIENT_ENCRYPTION_KEY_SIZE,
            AttErrorCode::INSUFFICIENT_ENCRYPTION,
        ] {
            assert_eq!(of(Error::Att(code)), RadioErrorKind::NotBonded);
        }
    }

    #[test]
    fn radio_error_is_other_when_att_refuses_for_another_reason() {
        for code in [
            AttErrorCode::INVALID_HANDLE,
            AttErrorCode::WRITE_NOT_PERMITTED,
            AttErrorCode::INSUFFICIENT_AUTHORISATION,
        ] {
            assert_eq!(of(Error::Att(code)), RadioErrorKind::Other);
        }
    }

    #[test]
    fn radio_error_keeps_the_drop_apart_when_the_link_is_gone() {
        assert_eq!(of(Error::Disconnected), RadioErrorKind::Disconnected);
        assert_eq!(of(Error::OutOfMemory), RadioErrorKind::Other);
    }

    #[test]
    fn radio_error_uses_the_transports_words_when_the_adapter_fails() {
        let gone = BleHostError::Controller(std::io::Error::other("the adapter is gone"));
        assert_eq!(radio(&gone), other("the adapter is gone"));
        assert_eq!(stopped(&gone), other("the adapter is gone"));
    }

    #[test]
    fn radio_error_blames_the_host_when_the_stack_itself_ends() {
        let ended = BleHostError::<Infallible>::BleHost(Error::Disconnected);
        assert_eq!(stopped(&ended), other("the Bluetooth host failed: Disconnected"));
    }
}
