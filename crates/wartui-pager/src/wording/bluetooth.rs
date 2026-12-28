//! The Bluetooth link's wording: the adapter, the pairing, and why the link is down. What a USB
//! capture borrows through the adapter's helper, `pineapd`'s settings alone, is worded here too,
//! beside the adapter's, without naming Bluetooth.
//!
//! The transport's texts for a named cause name a desktop's command line and a PC, so each such
//! failure is worded here by its cause, for an operator with six buttons. A failure the transport
//! names no cause for is worded by its line where that line is the radio's, matched against
//! `wartui_bridge::reasons`' own constants, and otherwise by `super::unnamed`.
//!
//! **No line holds the stack's words.** A pairing that fails in the stack's words says only what
//! failed; the words go to the log (`crate::pairing`).

use wartui_app::ops::{LinkError, PairFailure, PairStep, Paired};
use wartui_app::view::LinkFaultKind;
use wartui_bridge::ble::Advertiser;
use wartui_bridge::reasons;
use wartui_bridge::{DisconnectCause, TransportError};
use wartui_proto::link::BRIDGE_VERSION;
use wartui_proto::mac;

use super::{ascii, incompatible};

/// The title of the screens that get the adapter ready and give it back.
pub const ADAPTER_TITLE: &str = "Bluetooth";

/// While the adapter is being taken.
pub const ADAPTER_READYING: &str = "getting the Pager's Bluetooth ready...";

/// While the adapter is being given back.
pub const ADAPTER_RETURNING: &str = "giving the Pager's Bluetooth back...";

/// This host has no adapter to take: a desktop, or a Pager without it.
pub const ADAPTER_ABSENT: &str = "the Pager's Bluetooth is not here";

/// Another wartui holds the adapter.
pub const ADAPTER_BUSY: &str =
    "another wartui is using the Pager's Bluetooth: try again once it has ended";

/// The adapter could not be taken or switched on. What was changed is undone.
pub const ADAPTER_NOT_TAKEN: &str =
    "the Pager's Bluetooth did not get ready: try again, or reboot the Pager";

/// `blue5`'s setting may not be as it was, and a reboot may not undo that.
pub const ADAPTER_SETTING_LEFT: &str = "the Pager's own Bluetooth may stay off, even after a \
    reboot: wartui's Pager manual says how to restore it";

/// The adapter is being given back still, past the time that takes.
pub const ADAPTER_SLOW: &str =
    "the Pager's Bluetooth is still being given back: if it stays off, reboot the Pager";

/// The adapter may not have been given back.
pub const ADAPTER_LEFT: &str = "the Pager's own Bluetooth may be off: a reboot restores it";

/// The adapter was given back, and the GPS of `pineapd`, held for the capture too, may not be.
pub const PINEAPD_LEFT: &str = "the Pager's own GPS may be off: a reboot restores it";

/// The bands of `pineapd`'s 6 GHz radio, narrowed for the capture, may not be back, and a reboot
/// may not undo that.
pub const PINEAPD_BANDS_LEFT: &str = "the Pager's own Wi-Fi may stay on 6 GHz alone, even after \
    a reboot: wartui's Pager manual says how to restore it";

/// The title of the screens that get the Pager ready for a capture that borrows its settings alone,
/// over USB or with no device, or for Map on Home, and give its settings back.
pub const SETTINGS_TITLE: &str = "Pager";

/// While such a capture's or Map on Home's settings are being taken.
pub const SETTINGS_READYING: &str = "getting the Pager ready...";

/// While a capture's or Map on Home's settings with no Bluetooth are being given back, or whatever
/// an earlier run left.
pub const SETTINGS_RETURNING: &str = "giving the Pager's settings back...";

/// Another wartui holds what such a capture or Map on Home borrows.
pub const SETTINGS_BUSY: &str =
    "another wartui is changing the Pager's settings: try again once it has ended";

/// What such a capture or Map on Home borrows could not be taken. What was changed is undone.
pub const SETTINGS_NOT_READY: &str = "the Pager did not get ready: try again, or reboot the Pager";

/// The settings are being given back still, past the time that takes.
pub const SETTINGS_SLOW: &str =
    "the Pager's settings are still being given back: if its GPS stays off, reboot the Pager";

/// The Connecting screen's line over Bluetooth while no device has answered, and the pairing
/// screen's first.
pub const CONNECTING_BLUETOOTH: &str = "looking for the device over Bluetooth...";

/// The pairing screen's title.
pub const PAIR_TITLE: &str = "Pair device";

/// A scan that heard no device.
const NONE_NEAR: &str = "no device heard over Bluetooth: check it is powered and near";

/// A scan that heard several, none of them the one remembered.
const SEVERAL_NEAR: &str = "several devices are near: power off the others";

/// The notice when the link picked on Home could not be saved. It still applies to this run.
pub const LINK_UNSAVED: &str = "this link choice lasts only until you exit: it could not be saved";

/// A device by the two octets on its label.
fn octets(found: &Advertiser) -> String {
    mac::octets(&found.octets).to_string()
}

/// What the pairing does now.
#[must_use]
pub fn pair_step(step: &PairStep) -> String {
    let text = match step {
        PairStep::Removing(found) => format!("forgetting the pairing with {}...", octets(found)),
        PairStep::NoneHeld(found) => format!("no pairing with {} to forget", octets(found)),
        PairStep::Checking(found) => format!("checking the pairing with {}...", octets(found)),
        PairStep::Waiting => "waiting for the device to answer...".to_owned(),
        PairStep::Fault(message) => format!("the device reports: {message}"),
        PairStep::Forgotten => "the device has forgotten this Pager: pairing again...".to_owned(),
        PairStep::Pairing(found) => format!("pairing with {}...", octets(found)),
        PairStep::NotReached(found) => {
            format!("{} was not reached: trying once more...", octets(found))
        }
    };
    ascii(&text)
}

/// A pairing the device keeps.
#[must_use]
pub fn paired(paired: &Paired) -> String {
    let octets = octets(&paired.found);
    if paired.already {
        format!("already paired with {octets}")
    } else {
        format!("paired with {octets}")
    }
}

/// Why the pairing ended without one, and what to do.
#[must_use]
pub fn pair_failure(failure: &PairFailure) -> String {
    let text = match failure {
        // One device was looked for, to forget its pairing and pair again.
        PairFailure::NotFound(TransportError::NotFound { bridge: Some(octets), .. }) => {
            format!("{octets} was not heard over Bluetooth: check it is powered and near")
        }
        PairFailure::NotFound(TransportError::NotFound { .. }) => NONE_NEAR.to_owned(),
        PairFailure::NotFound(TransportError::SeveralAdvertising { .. }) => SEVERAL_NEAR.to_owned(),
        // The stack's words, which these carry, go to the log.
        PairFailure::NotFound(_) | PairFailure::Unavailable(_) | PairFailure::Stack(_) => {
            format!("{RADIO_FAILED}; try again")
        }
        PairFailure::NotListed(found) => {
            format!("{} was heard, then lost: bring it near and try again", octets(found))
        }
        PairFailure::CouldNotPair { found, .. } => {
            format!("could not pair with {}; try again", octets(found))
        }
        PairFailure::NotKept { found, .. } => format!(
            "{} did not keep the pairing, since its pairing window is closed: power-cycle the \
             device and pair within 2 minutes",
            octets(found)
        ),
        PairFailure::Unserved { found, dropped: true } => format!(
            "{} dropped this Pager before answering: it may have forgotten the pairing",
            octets(found)
        ),
        PairFailure::Unserved { found, dropped: false } => format!(
            "{} did not answer: it may be in use over USB, or have forgotten the pairing",
            octets(found)
        ),
        PairFailure::Unproved { error: LinkError::Incompatible(core), .. } => {
            incompatible(core.version, BRIDGE_VERSION, core.standing)
        }
        PairFailure::Unproved { found, error, .. } => {
            let why = match error {
                LinkError::Down(_) | LinkError::Closed => "the link dropped",
                LinkError::NoAnswer(_) | LinkError::Queue { .. } | LinkError::Incompatible(_) => {
                    "it did not answer"
                }
            };
            format!("could not check the pairing with {}: {why}; try again", octets(found))
        }
    };
    ascii(&text)
}

/// Under a failure that offers to forget the pairing: what pairing again needs.
pub const PAIR_AGAIN: &str =
    "to pair again, power-cycle the device first: it takes pairings for 2 minutes";

/// The pairing screen's hint while it runs.
pub const PAIR_HINT: &str = "B cancel";
/// The pairing screen's hint once it has ended.
pub const PAIR_ENDED_HINT: &str = "A or B home";
/// The pairing screen's hint when the device may have forgotten this Pager.
pub const PAIR_AGAIN_HINT: &str = "A: forget the pairing and pair again  B home";

/// The Pager's own Bluetooth failed the search for the device.
const RADIO_FAILED: &str = "the Pager's Bluetooth failed";

/// Why a Bluetooth link is down or never came up, or `None` when its cause names nothing, and the
/// transport's own text says it.
fn down(kind: LinkFaultKind) -> Option<String> {
    Some(match kind {
        // The Pager's central never reports `NoBond` or `PairingNotAccepted`, since it never pairs
        // on connect.
        LinkFaultKind::NotBonded
        | LinkFaultKind::StaleBond
        | LinkFaultKind::NoBond
        | LinkFaultKind::PairingNotAccepted => {
            "the device is not paired with this Pager: pick Pair device on Home".to_owned()
        }
        LinkFaultKind::MaybeNotBonded => {
            "the device dropped this Pager: if this continues, pick Pair device on Home".to_owned()
        }
        LinkFaultKind::NotAdvertising => NONE_NEAR.to_owned(),
        LinkFaultKind::SeveralAdvertising => SEVERAL_NEAR.to_owned(),
        LinkFaultKind::RadioOff | LinkFaultKind::NotAuthorized => {
            "the Pager's Bluetooth is off".to_owned()
        }
        // The Pager's own Bluetooth needs no location, so its central never reports these two.
        LinkFaultKind::LocationRefused
        | LinkFaultKind::LocationOff
        | LinkFaultKind::RadioFailed => RADIO_FAILED.to_owned(),
        LinkFaultKind::Other => return None,
    })
}

/// The cause of a radio's line the transport gives for a failure it names no cause for, or `None`
/// when `reason` is no such line. Each is worded for a desktop: `this PC`, the system's settings.
fn radio_kind(reason: &str) -> Option<LinkFaultKind> {
    let kinds = [
        (reasons::RADIO_NOT_RESPONDING, LinkFaultKind::RadioFailed),
        (reasons::RADIO_OFF, LinkFaultKind::RadioOff),
        (reasons::NOT_ALLOWED, LinkFaultKind::NotAuthorized),
        (reasons::LOCATION_REFUSED, LinkFaultKind::LocationRefused),
        (reasons::LOCATION_OFF, LinkFaultKind::LocationOff),
        (reasons::DEVICE_FORGOT, LinkFaultKind::StaleBond),
        (reasons::HOST_FORGOT, LinkFaultKind::NoBond),
        (reasons::PAIRING_NOT_ACCEPTED, LinkFaultKind::PairingNotAccepted),
    ];
    kinds.into_iter().find_map(|(line, kind)| (reason == line).then_some(kind))
}

/// The Pager's words for the radio's lines no cause names, beside [`radio_kind`]'s.
fn radio_words(reason: &str) -> Option<String> {
    (reason == reasons::NO_ADAPTER).then(|| ADAPTER_ABSENT.to_owned())
}

/// `kind`, or for [`LinkFaultKind::Other`] the kind `reason` is the radio's line for.
fn kind_of(kind: LinkFaultKind, reason: &str) -> Option<LinkFaultKind> {
    match kind {
        LinkFaultKind::Other => radio_kind(reason),
        named => Some(named),
    }
}

/// [`down`] for a running capture's fault, whose radio comes back only with a new capture, by its
/// `kind` and the transport's `reason`. `None` when neither names a cause the Pager words.
pub(super) fn link_fault(kind: LinkFaultKind, reason: &str) -> Option<String> {
    let Some(kind) = kind_of(kind, reason) else { return radio_words(reason) };
    let text = down(kind)?;
    Some(match kind {
        LinkFaultKind::RadioFailed => {
            format!("{text}; if it stays, stop the capture and start again")
        }
        _ => text,
    })
}

/// [`down`] for the wait for the device, by the transport's `cause` and `reason`. `None` when
/// neither names a cause the Pager words.
pub(super) fn not_ready(cause: DisconnectCause, reason: &str) -> Option<String> {
    let kind = match cause {
        DisconnectCause::NotBonded => LinkFaultKind::NotBonded,
        DisconnectCause::MaybeNotBonded => LinkFaultKind::MaybeNotBonded,
        DisconnectCause::StaleBond => LinkFaultKind::StaleBond,
        DisconnectCause::NoBond => LinkFaultKind::NoBond,
        DisconnectCause::PairingNotAccepted => LinkFaultKind::PairingNotAccepted,
        DisconnectCause::RadioFailed => LinkFaultKind::RadioFailed,
        DisconnectCause::RadioOff => LinkFaultKind::RadioOff,
        DisconnectCause::NotAuthorized => LinkFaultKind::NotAuthorized,
        DisconnectCause::LocationRefused => LinkFaultKind::LocationRefused,
        DisconnectCause::LocationOff => LinkFaultKind::LocationOff,
        DisconnectCause::NotAdvertising => LinkFaultKind::NotAdvertising,
        DisconnectCause::SeveralAdvertising => LinkFaultKind::SeveralAdvertising,
        DisconnectCause::Other => LinkFaultKind::Other,
        // Each is news of a link that is up, in the transport's plain words.
        DisconnectCause::UsbTookBridge
        | DisconnectCause::AwaitingPairing
        | DisconnectCause::AwaitingReady => return None,
    };
    let Some(kind) = kind_of(kind, reason) else { return radio_words(reason) };
    let text = down(kind)?;
    Some(match kind {
        LinkFaultKind::RadioFailed => format!("{text}; if it stays, press B and start again"),
        _ => text,
    })
}
