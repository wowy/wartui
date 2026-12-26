//! The update's wording: the offer, the steps and each node's line while it runs, and the outcome.
//!
//! **Every `match` names each variant, with no wildcard arm**, so a new `nodes::Progress`,
//! `Failed`, `CutShort`, `Action`, `RestartFailure`, `release::ReleaseError`, `ota::Phase`,
//! `ota::Outcome`, `ota::Failure`, `image::ImageError` or `UpdateState` fails to compile here until
//! it is worded.
//!
//! **An operator reads "device" and "firmware"**, never the board's parts, and no release URL or
//! error text: a failed fetch says what failed, not where it went or what the client said, and a
//! failed device step neither the transport's reason nor the device's own lines, which name its
//! chips. `crate::update` logs them at `warn` where the outcome is reported. The terminal names its
//! commands as the fix; the phone names UPDATE, or switching the device off and on, and a
//! computer for a device whose update left it needing one. That line names the command with no
//! backticks: it is the computer's, which a phone does not run (`reasons::desktop_words_in`).

use wartui_app::ops::RESTART_NODES_TIMEOUT;
use wartui_app::update::bridge;
use wartui_app::update::image::{ImageError, ImageOf};
use wartui_app::update::nodes::{Action, CutShort, Failed, Progress, RestartFailure, SelectError};
use wartui_app::update::release::ReleaseError;
use wartui_bridge::RECOVERY_ADDRESS;
use wartui_core::ota::{self, Failure, Phase};
use wartui_proto::bus::{UpdateState, Version};
use wartui_proto::link::{BRIDGE_VERSION, PowerOutcome};
use wartui_proto::radio_link::update;

use crate::update::DownloadError;

/// Why Start, a device row, pairing and a power-cycle are locked while an update runs.
pub const UPDATE_RUNNING: &str = "an update is running";

/// The notice for an intent an update refuses.
pub const STOP_IT_FIRST: &str = "an update is running: stop it first";

/// The confirm's warning for the nodes, under the offer's lines.
pub const WARNING: &str = "each node stops scanning and restarts into the new firmware; one \
                           that fails stays on its current firmware";

/// The confirm's warning for the device, ahead of the nodes'.
pub const DEVICE_WARNING: &str = "the device restarts into its new firmware first, and one whose \
                                  update fails is recovered from a computer";

/// Why UPDATE is locked while a capture runs.
pub const LOCK_CAPTURE: &str = "a capture runs";

/// Why UPDATE is locked when this build names no release to fetch from.
pub const LOCK_NO_RELEASE: &str = "this build names no release";

/// Why UPDATE is locked when the device is a major ahead of the app.
pub const LOCK_UPDATE_APP: &str = "update the app first";

/// The notice for UPDATE with nothing behind.
pub const NOTHING_TO_UPDATE: &str = "the device and its nodes are up to date";

/// The step while the release downloads.
pub const DOWNLOADING: &str = "downloading the release";

/// The step while the link is opened again, held to the device it reached.
pub const PINNING: &str = "reconnecting to the device";

/// The step while the device's firmware goes to it, and while it restarts into it.
pub const UPDATING_DEVICE: &str = "updating the device";

/// Why STOP is locked once the device installs its new firmware.
pub const STOP_LOCKED: &str =
    "the device is installing its new firmware: the update runs to its end";

/// The outcome when the device did not answer on a link opened for the update.
pub const NOT_REACHED: &str = "could not reach the device: nothing was sent";

/// The outcome's headline when the device step ended the update.
pub const NODES_NOT_RUN: &str = "the nodes were not updated";

/// The fix for a device whose update left it needing a computer.
pub const RECOVER_FROM_COMPUTER: &str =
    "connect it to a computer at its DATA port and run wartui update-device";

/// The device line's label while an update runs.
pub const DEVICE: &str = "device";

/// The step while the nodes' heartbeats are gathered.
pub const LISTENING: &str = "listening for the nodes";

/// The step while the nodes restart in turn.
pub const RESTARTING: &str = "restarting the nodes one after another";

/// The outcome when a stop came before anything was sent.
pub const STOPPED_NOTHING_SENT: &str = "update stopped: nothing was sent";

/// The outcome when a stop came after the device step, before any node was sent anything.
pub const STOPPED_NO_NODE: &str = "update stopped: no node was updated";

/// The outcome when the link closed before anything was sent.
pub const CLOSED_NOTHING_SENT: &str = "the link closed: nothing was sent";

/// The outcome when the link closed after the device step, before any node was sent anything.
pub const CLOSED_NO_NODE: &str = "the link closed: no node was updated";

/// [`STOPPED_NOTHING_SENT`], or after a device step that ran, [`STOPPED_NO_NODE`].
#[must_use]
pub const fn stopped_early(device_ran: bool) -> &'static str {
    if device_ran { STOPPED_NO_NODE } else { STOPPED_NOTHING_SENT }
}

/// [`CLOSED_NOTHING_SENT`], or after a device step that ran, [`CLOSED_NO_NODE`].
#[must_use]
pub const fn closed_early(device_ran: bool) -> &'static str {
    if device_ran { CLOSED_NO_NODE } else { CLOSED_NOTHING_SENT }
}

/// The outcome when the link could not be opened again, held to the device.
pub const NOT_REOPENED: &str = "could not reconnect to the device: nothing was sent";

/// The outcome when every node heard runs the release's firmware already.
pub const NOTHING_CHOSEN: &str = "every node heard is up to date";

/// The outcome when the update task panicked.
pub const STOPPED_UNEXPECTEDLY: &str = "the update stopped unexpectedly";

/// The confirm's warning: the nodes', after the device's when `device_step`.
#[must_use]
pub fn warning(device_step: bool) -> String {
    if device_step { format!("{DEVICE_WARNING}; then {WARNING}") } else { WARNING.to_owned() }
}

/// The offer's line for the device on `from`, to `to`: `device 0.6.0 -> 0.7.0`.
#[must_use]
pub fn device_offer(from: Version, to: Version) -> String {
    format!("{DEVICE} {from} -> {to}")
}

/// The outcome's device line once it runs `version`, confirmed.
#[must_use]
pub fn device_confirmed(version: Version) -> String {
    format!("{DEVICE} {version}, confirmed")
}

/// The outcome's device line when it already ran the release's firmware.
#[must_use]
pub fn device_current(version: Version) -> String {
    format!("{DEVICE} already runs {version}")
}

/// Where the device's step stands, and its percent while the firmware goes to it. `None` for a
/// line the device sent: its own words, which name its chips, go to the log alone.
#[must_use]
pub fn device_progress(progress: &bridge::Progress) -> Option<(String, Option<u8>)> {
    let said = |text: &str| Some((text.to_owned(), None));
    match progress {
        bridge::Progress::ScanNotStopped => said("starting"),
        bridge::Progress::Sending { percent } => Some((format!("{percent}%"), Some(*percent))),
        bridge::Progress::Installing => said("installing"),
        bridge::Progress::LinkDropped => said("restarting"),
        bridge::Progress::Confirmed => said("confirmed"),
        bridge::Progress::RadioRestarted => said("confirmed; its Bluetooth restarted"),
        bridge::Progress::RadioStillUpdating => said("confirmed; its Bluetooth is still updating"),
        bridge::Progress::Line(_) => None,
    }
}

/// How the device's step failed, and what to do. No transport reason reaches it (the module's
/// `//!`).
#[must_use]
pub fn device_failed(failed: &bridge::Failed) -> String {
    let kept = |what: &str| format!("{what}; the device keeps its firmware: UPDATE again");
    let computer = |what: &str| format!("{what}; {RECOVER_FROM_COMPUTER}");
    match failed {
        bridge::Failed::Dropped { .. } => kept("the link dropped while the firmware was sent"),
        bridge::Failed::Closed => "the link to the device closed during its update".to_owned(),
        bridge::Failed::RestartedIntoOther => {
            kept("the device restarted into other firmware while it was sent")
        }
        bridge::Failed::PortStalled { .. } => kept("the link stopped taking the firmware"),
        bridge::Failed::Queue(_) => kept("the firmware could not be queued for the device"),
        bridge::Failed::Stopped => kept("update stopped"),
        bridge::Failed::Sender { failure: update::Failure::Silent, image_known: false } => {
            wired("the device's firmware takes no update over its link")
        }
        bridge::Failed::Sender { failure, .. } => device_sender(*failure),
        bridge::Failed::NeverTookInstall => kept("the device never took the new firmware"),
        bridge::Failed::RolledBack => {
            "the device did not start the new firmware and went back to its own: UPDATE again"
                .to_owned()
        }
        bridge::Failed::OtherImage => computer("the device came back on other firmware"),
        bridge::Failed::NotConfirmed => {
            computer("the device could not confirm its new firmware, and rolls back by itself")
        }
        bridge::Failed::NoConfirm { .. } => {
            computer("the device's new firmware was not seen confirmed, and may roll back")
        }
        bridge::Failed::NoComeBack { .. } | bridge::Failed::NotBack => {
            computer("the device did not come back after its update")
        }
    }
}

/// `what`, and that a device which takes no update over its link is set up from a computer.
fn wired(what: &str) -> String {
    format!("{what}: set it up from a computer, see {RECOVERY_ADDRESS}")
}

/// How the device's receiver ended the firmware's send.
fn device_sender(failure: update::Failure) -> String {
    let kept = |what: &str| format!("{what}; the device keeps its firmware: UPDATE again");
    match failure {
        update::Failure::Silent => kept("the device stopped answering"),
        update::Failure::LostSession => kept("the device kept dropping the firmware"),
        update::Failure::SwitchFailed(_) => kept("the device could not switch to the firmware"),
        update::Failure::Refused(state) => match state {
            UpdateState::HashMismatch => kept("the firmware arrived damaged"),
            UpdateState::TooLarge => "the firmware is too large for the device".to_owned(),
            UpdateState::WrongBoard => "the firmware is for another board".to_owned(),
            UpdateState::FlashError => wired("the device has no room for an update"),
            UpdateState::Idle | UpdateState::Receiving | UpdateState::Verified => {
                kept("the device refused the firmware")
            }
            UpdateState::Unknown(_) => kept("the device gave an answer this app cannot read"),
        },
    }
}

/// The offer's line for `count` nodes on `from`, to `to`: `7 nodes 0.1.0 -> 0.2.0`.
#[must_use]
pub fn nodes_offer(count: usize, from: Version, to: Version) -> String {
    format!("{} {from} -> {to}", nodes(count))
}

/// The step while the image goes to `count` nodes.
#[must_use]
pub fn sending(count: usize) -> String {
    format!("updating {}", nodes(count))
}

/// The notification's line in the nodes step: `done` of the `chosen` nodes, and the lowest
/// `percent` still being sent: `2 of 7 done, 41%`, or `2 of 7 done` with none being sent.
#[must_use]
pub fn nodes_notice(done: usize, chosen: usize, percent: Option<u8>) -> String {
    match percent {
        Some(percent) => format!("{done} of {chosen} done, {percent}%"),
        None => format!("{done} of {chosen} done"),
    }
}

/// `1 node`, `7 nodes`.
fn nodes(count: usize) -> String {
    if count == 1 { "1 node".to_owned() } else { format!("{count} nodes") }
}

/// A node's versions: `0.1.0 -> 0.2.0`, or its own version alone with no image for it.
#[must_use]
pub fn versions(from: Version, to: Option<Version>) -> String {
    match to {
        Some(to) => format!("{from} -> {to}"),
        None => from.to_string(),
    }
}

/// What the plan does with a node, before it runs: `waiting`, or why it is skipped.
#[must_use]
pub fn action(action: Action, image: Option<Version>) -> String {
    match (action, image) {
        (Action::Update, _) => "waiting".to_owned(),
        (Action::Confirm, _) => "confirming".to_owned(),
        (Action::Same(version), _) => format!("skipped: already {version}"),
        (Action::Older, Some(image)) => format!("skipped: newer than {image}"),
        (Action::Older, None) => "skipped: newer firmware".to_owned(),
        (Action::NoImage(_), _) => "skipped: no firmware for this node".to_owned(),
    }
}

/// Where a node's session stands, and its percent while the image goes to it.
#[must_use]
pub fn phase(progress: ota::Progress) -> (String, Option<u8>) {
    match progress.phase {
        Phase::Begin => ("waiting for the node".to_owned(), None),
        Phase::Streaming => {
            let percent = percent(progress.acked, progress.total);
            (format!("{percent}%"), Some(percent))
        }
        Phase::Committing => ("checking".to_owned(), None),
        Phase::AwaitReboot => ("restarting".to_owned(), None),
        Phase::AwaitConfirm => ("confirming".to_owned(), None),
        Phase::Done => ("done".to_owned(), None),
        Phase::RadioOff => ("radio off".to_owned(), None),
        Phase::Failed => ("failed".to_owned(), None),
    }
}

/// `acked` of `total`, as a whole percent.
fn percent(acked: u32, total: u32) -> u8 {
    if total == 0 {
        return 0;
    }
    let percent = u64::from(acked.min(total)) * 100 / u64::from(total);
    u8::try_from(percent).unwrap_or(100)
}

/// How a node's session ended: `updated to 0.2.0`, `failed: no answer`.
#[must_use]
pub fn node_outcome(outcome: &ota::Outcome) -> String {
    match outcome {
        ota::Outcome::Done(version) => format!("updated to {version}"),
        ota::Outcome::RadioOff(version) => {
            format!("updated to {version}, but its radio is off: restart the device")
        }
        ota::Outcome::Failed(Failure::Canceled) => "stopped".to_owned(),
        ota::Outcome::Failed(failure) => format!("failed: {}", self::failure(failure)),
    }
}

/// Why a node's session failed.
#[must_use]
pub fn failure(failure: &Failure) -> String {
    match failure {
        Failure::NoAnswer => "no answer".to_owned(),
        Failure::Refused => "the node refused the update".to_owned(),
        Failure::WrongBoard => "the node is another board".to_owned(),
        Failure::TooLarge => "the firmware is too large for the node".to_owned(),
        Failure::FlashError => "the node could not write its flash".to_owned(),
        Failure::HashMismatch => "the firmware arrived damaged".to_owned(),
        Failure::NotAnswering => "the node stopped answering".to_owned(),
        Failure::SwitchFailed => "the node could not switch to the new firmware".to_owned(),
        Failure::NoReboot => "the node did not restart into the new firmware".to_owned(),
        Failure::StillOld(version) => format!("still running {version}"),
        Failure::RolledBack(version) => format!("rolled back to {version}"),
        Failure::Unconfirmed => {
            "the new firmware was never confirmed, and the node rolls back by itself".to_owned()
        }
        Failure::UnknownState(byte) => {
            format!("the node gave an answer this app cannot read ({byte})")
        }
        Failure::Canceled => "stopped".to_owned(),
        Failure::LinkClosed => "the link to the device closed".to_owned(),
        Failure::CacheLost => "the device lost the firmware".to_owned(),
    }
}

/// How many nodes updated, when every chosen node did.
#[must_use]
pub fn updated(count: usize) -> String {
    match count {
        0 => NOTHING_CHOSEN.to_owned(),
        count => format!("{} updated", nodes(count)),
    }
}

/// How a run that did not update every chosen node failed.
#[must_use]
pub fn failed(failed: Failed) -> String {
    match failed {
        Failed::Upload { failure, done } => {
            let before = match done {
                0 => "nothing was updated".to_owned(),
                done => format!("{} updated before it", nodes(done)),
            };
            format!("the device did not take the node firmware ({}); {before}", cache(failure))
        }
        Failed::CacheLost => "the device lost the node firmware: nodes already confirmed keep it, \
                              and UPDATE again updates the rest"
            .to_owned(),
        Failed::Canceled => "update stopped: every node still has working firmware".to_owned(),
        Failed::Incompatible(core) => {
            super::incompatible(core.version, BRIDGE_VERSION, core.standing)
        }
        Failed::Nodes { failed, radio_off, total } => nodes_failed(failed, radio_off, total),
    }
}

/// How many of `total` nodes did not update, and how many did but have their radio off.
fn nodes_failed(failed: usize, radio_off: usize, total: usize) -> String {
    let off = match radio_off {
        0 => return format!("{failed} of {} failed to update", nodes(total)),
        1 => "1 has its radio off".to_owned(),
        n => format!("{n} have their radios off"),
    };
    match (failed, total) {
        (0, 1) => "1 node updated, but its radio is off".to_owned(),
        (0, _) => format!("all {} updated, but {off}", nodes(total)),
        _ => format!("{failed} of {} failed to update, and {off}", nodes(total)),
    }
}

/// Why a run ended before every chosen node had its turn, after a device step when
/// `device_ran`.
#[must_use]
pub fn cut_short(cut: CutShort, device_ran: bool) -> String {
    match cut {
        CutShort::BeforeStart => stopped_early(device_ran).to_owned(),
        CutShort::Upload(failure) => {
            format!("the device did not take the node firmware: {}", cache(failure))
        }
        CutShort::CacheLost => "the device lost the node firmware".to_owned(),
        CutShort::Incompatible(core) => {
            super::incompatible(core.version, BRIDGE_VERSION, core.standing)
        }
    }
}

/// Why the device refused or lost the firmware sent into its memory.
#[must_use]
pub fn cache(failure: update::Failure) -> String {
    match failure {
        update::Failure::Refused(state) => state_words(state).to_owned(),
        update::Failure::SwitchFailed(state) => {
            format!("it could not take the firmware: {}", state_words(state))
        }
        update::Failure::Silent => "it stopped answering".to_owned(),
        update::Failure::LostSession => "it kept dropping the firmware".to_owned(),
    }
}

/// What a receiver's update state says went wrong.
const fn state_words(state: UpdateState) -> &'static str {
    match state {
        UpdateState::FlashError => "it has no room for the node firmware",
        UpdateState::TooLarge => "the firmware is too large for it",
        UpdateState::HashMismatch => "the firmware arrived damaged",
        UpdateState::WrongBoard => "the firmware is for another board",
        UpdateState::Idle | UpdateState::Receiving | UpdateState::Verified => {
            "it refused the firmware"
        }
        UpdateState::Unknown(_) => "it gave an answer this app cannot read",
    }
}

/// Why no node was chosen, after a device step when `device_ran`.
#[must_use]
pub const fn select(error: SelectError, device_ran: bool) -> &'static str {
    match (error, device_ran) {
        (SelectError::NoneHeard | SelectError::NoneInSlot(_), false) => {
            "no node was heard: nothing was sent"
        }
        (SelectError::NoneHeard | SelectError::NoneInSlot(_), true) => {
            "no node was heard: no node was updated"
        }
    }
}

/// The warning a run's restart of the nodes leaves, or `None` for the rest of its progress.
#[must_use]
pub fn restart(progress: &Progress) -> Option<String> {
    let warning = |why: &str| {
        format!(
            "the nodes were not restarted one after another: {why}. They may miss networks until \
             the device is switched off and on"
        )
    };
    match progress {
        Progress::RestartFailed(failure) => Some(warning(&restart_failure(failure))),
        Progress::RestartSkipped { bridge } => {
            Some(warning(&format!("the device firmware {bridge} cannot do it")))
        }
        Progress::ScanNotStopped
        | Progress::Fleet { .. }
        | Progress::Cached { .. }
        | Progress::Node { .. }
        | Progress::FleetEnded { .. }
        | Progress::Restarting
        | Progress::Restarted => None,
    }
}

/// Why the nodes were not seen to restart one after another.
#[must_use]
pub fn restart_failure(failure: &RestartFailure) -> String {
    match failure {
        RestartFailure::Refused(outcome) => match outcome {
            PowerOutcome::Done => "the device said it did, and then that it did not".to_owned(),
            PowerOutcome::NoCarrier => "the device has no node slots".to_owned(),
            PowerOutcome::NotDriven => "the device does not switch its nodes' power".to_owned(),
            PowerOutcome::Failed => "the device could not switch its nodes".to_owned(),
        },
        RestartFailure::NoAnswer => {
            format!("the device did not answer within {} s", RESTART_NODES_TIMEOUT.as_secs())
        }
        RestartFailure::Link { detail } => detail.clone(),
    }
}

/// Why the download failed.
#[must_use]
pub fn download(error: &DownloadError) -> String {
    match error {
        DownloadError::Release(error) => {
            format!("could not download the release: {}", release(error))
        }
        DownloadError::Image(error) => {
            format!("the release's firmware cannot be used: {}", image(error))
        }
        DownloadError::Panicked => "the download stopped unexpectedly".to_owned(),
    }
}

/// Why a release's asset could not be had. The line holds neither a URL nor the error's text;
/// `Core::downloaded` logs the whole error at `warn`.
#[must_use]
pub fn release(error: &ReleaseError) -> String {
    match error {
        ReleaseError::Fetch { .. } => "the request failed; check the phone's connection".to_owned(),
        ReleaseError::Read { .. } => {
            "the download did not finish; check the phone's connection".to_owned()
        }
        ReleaseError::SumsNotText(_) => "its checksums are not text".to_owned(),
        ReleaseError::Unlisted { .. } => "its checksums do not list the firmware".to_owned(),
        ReleaseError::Mismatch { .. } => "the firmware does not match its checksum".to_owned(),
        ReleaseError::CreateDir { .. } | ReleaseError::Write { .. } => {
            "it could not be saved on the phone".to_owned()
        }
    }
}

/// Why a release's image was refused.
#[must_use]
pub const fn image(error: &ImageError) -> &'static str {
    match error {
        ImageError::TooShort
        | ImageError::SegmentHeader { .. }
        | ImageError::SegmentPastEnd { .. }
        | ImageError::NoChecksum
        | ImageError::NoSha256 => "it is cut short",
        ImageError::NoHeader | ImageError::NoBootloaderHeader | ImageError::NoDescriptor => {
            "it is not firmware"
        }
        ImageError::OtherChip { .. } | ImageError::ChipOfProject { .. } => {
            "it is built for another chip"
        }
        ImageError::NotAtStart { .. } | ImageError::Merged => "it is a whole flash image",
        ImageError::Project { of: ImageOf::Node, .. } => "it is not node firmware",
        ImageError::Project { of: ImageOf::Bridge, .. } => "it is not the device's firmware",
        ImageError::Version { .. } => "it names no version",
        ImageError::Checksum { .. } | ImageError::Sha256 => "it is damaged",
        ImageError::TooLarge { of: ImageOf::Node, .. } => "it is too large for a node",
        ImageError::TooLarge { of: ImageOf::Bridge, .. } => "it is too large for the device",
        ImageError::NoAppendedDigest => "it carries no digest",
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use wartui_app::settings::Link;
    use wartui_app::update::bridge::{Failed as DeviceFailed, Line, Progress as DeviceProgress};
    use wartui_app::update::image::Chip;
    use wartui_bridge::BridgeCore;
    use wartui_bridge::SendError;
    use wartui_proto::bus::{Board, Slot};
    use wartui_proto::link::{End, Standing, Trial};

    use super::super::jargon_in;
    use super::*;

    const FROM: Version = Version::new(0, 1, 0);
    const TO: Version = Version::new(0, 2, 0);

    fn core() -> BridgeCore {
        BridgeCore {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
            image: None,
            version: Version::new(BRIDGE_VERSION.major + 1, 0, 0),
            trial: Trial::Settled,
            uptime_ms: 400,
            standing: Standing::Apart { older: End::Host },
        }
    }

    fn every_failure() -> Vec<Failure> {
        vec![
            Failure::NoAnswer,
            Failure::Refused,
            Failure::WrongBoard,
            Failure::TooLarge,
            Failure::FlashError,
            Failure::HashMismatch,
            Failure::NotAnswering,
            Failure::SwitchFailed,
            Failure::NoReboot,
            Failure::StillOld(FROM),
            Failure::RolledBack(FROM),
            Failure::Unconfirmed,
            Failure::UnknownState(9),
            Failure::Canceled,
            Failure::LinkClosed,
            Failure::CacheLost,
        ]
    }

    fn every_state() -> [UpdateState; 8] {
        [
            UpdateState::Idle,
            UpdateState::Receiving,
            UpdateState::Verified,
            UpdateState::HashMismatch,
            UpdateState::WrongBoard,
            UpdateState::TooLarge,
            UpdateState::FlashError,
            UpdateState::Unknown(9),
        ]
    }

    fn every_image_error() -> Vec<ImageError> {
        vec![
            ImageError::TooShort,
            ImageError::NoHeader,
            ImageError::NoBootloaderHeader,
            ImageError::OtherChip { id: 13, chip: Chip::Esp32c5 },
            ImageError::NotAtStart { at: 0x1000 },
            ImageError::Merged,
            ImageError::NoDescriptor,
            ImageError::Project { project: "other".to_owned(), of: ImageOf::Node },
            ImageError::Project { project: "other".to_owned(), of: ImageOf::Bridge },
            ImageError::Version { version: "x".to_owned() },
            ImageError::ChipOfProject { id: 13, project: "other".to_owned() },
            ImageError::SegmentHeader { segment: 1 },
            ImageError::SegmentPastEnd { segment: 1 },
            ImageError::NoChecksum,
            ImageError::Checksum { stored: 1, computed: 2 },
            ImageError::NoSha256,
            ImageError::Sha256,
            ImageError::TooLarge { len: 1, of: ImageOf::Node },
            ImageError::TooLarge { len: 1, of: ImageOf::Bridge },
            ImageError::NoAppendedDigest,
        ]
    }

    /// A stack's words, which no line the phone shows may hold.
    const POISON: &str = "GATT status 257 CCCD D-Bus os error 16";

    /// Every device step's progress, each line [`POISON`].
    fn every_device_progress() -> Vec<DeviceProgress> {
        vec![
            DeviceProgress::ScanNotStopped,
            DeviceProgress::Sending { percent: 41 },
            DeviceProgress::Installing,
            DeviceProgress::LinkDropped,
            DeviceProgress::Confirmed,
            DeviceProgress::RadioRestarted,
            DeviceProgress::RadioStillUpdating,
            DeviceProgress::Line(Line::Fault(POISON.to_owned())),
            DeviceProgress::Line(Line::Radio(POISON.to_owned())),
            DeviceProgress::Line(Line::Log(POISON.to_owned())),
        ]
    }

    /// Every way a device step fails, the transport's reason [`POISON`].
    fn every_device_failure() -> Vec<DeviceFailed> {
        let mut failures = vec![
            DeviceFailed::Dropped { reason: POISON.to_owned() },
            DeviceFailed::Closed,
            DeviceFailed::RestartedIntoOther,
            DeviceFailed::PortStalled { percent: 41 },
            DeviceFailed::Queue(SendError::Full),
            DeviceFailed::Queue(SendError::Closed),
            DeviceFailed::Queue(SendError::Incompatible(core())),
            DeviceFailed::Stopped,
            DeviceFailed::NoComeBack { over: Link::Usb, secs: 120 },
            DeviceFailed::NoComeBack { over: Link::Bluetooth, secs: 180 },
            DeviceFailed::NeverTookInstall,
            DeviceFailed::RolledBack,
            DeviceFailed::OtherImage,
            DeviceFailed::NotConfirmed,
            DeviceFailed::NoConfirm { secs: Some(3) },
            DeviceFailed::NoConfirm { secs: None },
            DeviceFailed::NotBack,
        ];
        let mut senders = vec![update::Failure::Silent, update::Failure::LostSession];
        for state in every_state() {
            senders.extend([update::Failure::Refused(state), update::Failure::SwitchFailed(state)]);
        }
        for failure in senders {
            for image_known in [false, true] {
                failures.push(DeviceFailed::Sender { failure, image_known });
            }
        }
        failures
    }

    /// Every release error, each one's error text [`POISON`].
    fn every_release_error() -> Vec<ReleaseError> {
        let url = "https://example.invalid/releases/download/v1/x.bin".to_owned();
        let not_text = String::from_utf8(vec![0xFF]).expect_err("not UTF-8");
        vec![
            ReleaseError::Fetch { url: url.clone(), error: POISON.to_owned() },
            ReleaseError::Read { url, error: POISON.to_owned() },
            ReleaseError::SumsNotText(not_text),
            ReleaseError::Unlisted { asset: "x.bin".to_owned() },
            ReleaseError::Mismatch {
                asset: "x.bin".to_owned(),
                actual: "aa".to_owned(),
                listed: "bb".to_owned(),
            },
            ReleaseError::CreateDir {
                dir: PathBuf::from("/files/firmware/v1"),
                error: std::io::Error::other(POISON),
            },
            ReleaseError::Write {
                path: PathBuf::from("/files/firmware/v1/x.bin"),
                error: std::io::Error::other(POISON),
            },
        ]
    }

    /// Every string this module words.
    fn every_text() -> Vec<String> {
        let mut texts: Vec<String> = [
            UPDATE_RUNNING,
            STOP_IT_FIRST,
            WARNING,
            LOCK_CAPTURE,
            LOCK_NO_RELEASE,
            LOCK_UPDATE_APP,
            NOTHING_TO_UPDATE,
            DOWNLOADING,
            UPDATING_DEVICE,
            STOP_LOCKED,
            NOT_REACHED,
            NODES_NOT_RUN,
            RECOVER_FROM_COMPUTER,
            DEVICE_WARNING,
            STOPPED_NO_NODE,
            CLOSED_NO_NODE,
            PINNING,
            LISTENING,
            RESTARTING,
            STOPPED_NOTHING_SENT,
            CLOSED_NOTHING_SENT,
            NOT_REOPENED,
            NOTHING_CHOSEN,
            STOPPED_UNEXPECTEDLY,
        ]
        .map(str::to_owned)
        .to_vec();
        texts.extend([nodes_offer(7, FROM, TO), nodes_offer(1, FROM, TO), sending(7), sending(1)]);
        texts.extend([nodes_notice(2, 7, Some(41)), nodes_notice(2, 7, None)]);
        texts.extend([versions(FROM, Some(TO)), versions(FROM, None)]);
        let actions = [
            Action::Update,
            Action::Confirm,
            Action::Same(TO),
            Action::Older,
            Action::NoImage(Board::Esp32c6),
        ];
        for each in actions {
            texts.push(action(each, Some(TO)));
            texts.push(action(each, None));
        }
        let phases = [
            Phase::Begin,
            Phase::Streaming,
            Phase::Committing,
            Phase::AwaitReboot,
            Phase::AwaitConfirm,
            Phase::Done,
            Phase::RadioOff,
            Phase::Failed,
        ];
        texts
            .extend(phases.map(|phase| self::phase(ota::Progress { phase, acked: 1, total: 2 }).0));
        texts.push(node_outcome(&ota::Outcome::Done(TO)));
        texts.push(node_outcome(&ota::Outcome::RadioOff(TO)));
        for each in every_failure() {
            texts.push(failure(&each));
            texts.push(node_outcome(&ota::Outcome::Failed(each)));
        }
        texts.extend([updated(0), updated(1), updated(7)]);
        let mut uploads = vec![update::Failure::Silent, update::Failure::LostSession];
        for state in every_state() {
            uploads.extend([update::Failure::Refused(state), update::Failure::SwitchFailed(state)]);
        }
        for upload in uploads {
            texts.push(cache(upload));
            texts.push(cut_short(CutShort::Upload(upload), false));
            texts.push(failed(Failed::Upload { failure: upload, done: 0 }));
            texts.push(failed(Failed::Upload { failure: upload, done: 3 }));
        }
        texts.extend([
            failed(Failed::CacheLost),
            failed(Failed::Canceled),
            failed(Failed::Incompatible(core())),
            failed(Failed::Nodes { failed: 1, radio_off: 0, total: 7 }),
            failed(Failed::Nodes { failed: 0, radio_off: 1, total: 1 }),
            failed(Failed::Nodes { failed: 0, radio_off: 2, total: 7 }),
            failed(Failed::Nodes { failed: 1, radio_off: 1, total: 7 }),
            cut_short(CutShort::BeforeStart, false),
            cut_short(CutShort::BeforeStart, true),
            cut_short(CutShort::CacheLost, false),
            cut_short(CutShort::Incompatible(core()), false),
        ]);
        let slot = Slot::new(0, 2).expect("A3");
        for device_ran in [false, true] {
            texts.extend(
                [
                    select(SelectError::NoneHeard, device_ran),
                    select(SelectError::NoneInSlot(slot), device_ran),
                    stopped_early(device_ran),
                    closed_early(device_ran),
                ]
                .map(str::to_owned),
            );
            texts.push(warning(device_ran));
        }
        texts.extend([device_offer(FROM, TO), device_confirmed(TO), device_current(TO)]);
        texts.extend(
            every_device_progress().iter().filter_map(device_progress).map(|(text, _)| text),
        );
        texts.extend(every_device_failure().iter().map(device_failed));
        let failures = [
            RestartFailure::Refused(PowerOutcome::Done),
            RestartFailure::Refused(PowerOutcome::NoCarrier),
            RestartFailure::Refused(PowerOutcome::NotDriven),
            RestartFailure::Refused(PowerOutcome::Failed),
            RestartFailure::NoAnswer,
            RestartFailure::Link { detail: "the link is down".to_owned() },
        ];
        let mut progress = vec![
            Progress::ScanNotStopped,
            Progress::Fleet { board: Some(Board::Esp32c5), nodes: Vec::new(), image_bytes: None },
            Progress::Cached { took: Duration::from_secs(1) },
            Progress::Node {
                node: core().mac,
                progress: ota::Progress { phase: Phase::Begin, acked: 0, total: 1 },
            },
            Progress::FleetEnded { outcomes: Vec::new() },
            Progress::Restarting,
            Progress::Restarted,
            Progress::RestartSkipped { bridge: Version::new(3, 0, 7) },
        ];
        progress.extend(failures.into_iter().map(Progress::RestartFailed));
        texts.extend(progress.iter().filter_map(restart));
        for error in every_release_error() {
            texts.push(release(&error));
            texts.push(download(&DownloadError::Release(error)));
        }
        for error in every_image_error() {
            texts.push(image(&error).to_owned());
            texts.push(download(&DownloadError::Image(error)));
        }
        texts.push(download(&DownloadError::Panicked));
        texts
    }

    #[test]
    fn wording_update_never_says_jargon_when_wording_anything() {
        for text in every_text() {
            assert!(!text.is_empty());
            assert_eq!(jargon_in(&text), None, "{text}");
        }
    }

    #[test]
    fn wording_update_puts_no_url_on_screen_when_a_fetch_fails() {
        for error in every_release_error() {
            let text = download(&DownloadError::Release(error));
            assert!(text.starts_with("could not download the release: "), "{text}");
            assert!(!text.contains("example.invalid"), "{text}");
            assert!(!text.contains("x.bin"), "{text}");
        }
    }

    #[test]
    fn wording_update_shows_no_error_text_when_a_release_fails() {
        let expected = [
            "could not download the release: the request failed; check the phone's connection",
            "could not download the release: the download did not finish; check the phone's \
             connection",
            "could not download the release: its checksums are not text",
            "could not download the release: its checksums do not list the firmware",
            "could not download the release: the firmware does not match its checksum",
            "could not download the release: it could not be saved on the phone",
            "could not download the release: it could not be saved on the phone",
        ];
        let errors = every_release_error();
        assert_eq!(errors.len(), expected.len());
        for (error, expected) in errors.into_iter().zip(expected) {
            let text = download(&DownloadError::Release(error));
            assert_eq!(text, expected);
            for word in ["GATT", "257", "CCCD", "D-Bus", "os error"] {
                assert!(!text.contains(word), "{text}");
            }
            assert_eq!(jargon_in(&text), None, "{text}");
        }
    }

    #[test]
    fn wording_update_shows_no_error_text_when_device_step_fails() {
        let dropped = device_failed(&DeviceFailed::Dropped { reason: POISON.to_owned() });
        assert_eq!(
            dropped,
            "the link dropped while the firmware was sent; the device keeps its firmware: UPDATE \
             again"
        );
        assert_eq!(device_progress(&DeviceProgress::Line(Line::Fault(POISON.to_owned()))), None);
        let mut texts: Vec<String> = every_device_failure().iter().map(device_failed).collect();
        texts.extend(
            every_device_progress().iter().filter_map(device_progress).map(|(text, _)| text),
        );
        for text in texts {
            for word in ["GATT", "257", "CCCD", "D-Bus", "os error"] {
                assert!(!text.contains(word), "{text}");
            }
            assert_eq!(jargon_in(&text), None, "{text}");
            assert_eq!(wartui_bridge::reasons::desktop_words_in(&text), None, "{text}");
        }
    }

    #[test]
    fn wording_update_sends_device_to_a_computer_when_its_update_leaves_it_needing_one() {
        let failures = [
            DeviceFailed::OtherImage,
            DeviceFailed::NotConfirmed,
            DeviceFailed::NoConfirm { secs: None },
            DeviceFailed::NoComeBack { over: Link::Bluetooth, secs: 180 },
            DeviceFailed::NotBack,
        ];
        for failed in failures {
            assert!(device_failed(&failed).ends_with(RECOVER_FROM_COMPUTER), "{failed:?}");
        }
        let wired = [
            DeviceFailed::Sender { failure: update::Failure::Silent, image_known: false },
            DeviceFailed::Sender {
                failure: update::Failure::Refused(UpdateState::FlashError),
                image_known: true,
            },
        ];
        for failed in wired {
            assert!(device_failed(&failed).ends_with(RECOVERY_ADDRESS), "{failed:?}");
        }
        assert!(device_failed(&DeviceFailed::Stopped).ends_with("UPDATE again"));
    }

    #[test]
    fn wording_update_reads_versions_and_percent_when_a_node_streams() {
        assert_eq!(nodes_offer(7, FROM, TO), "7 nodes 0.1.0 -> 0.2.0");
        assert_eq!(nodes_offer(1, FROM, TO), "1 node 0.1.0 -> 0.2.0");
        assert_eq!(device_offer(FROM, TO), "device 0.1.0 -> 0.2.0");
        let sending = DeviceProgress::Sending { percent: 41 };
        assert_eq!(device_progress(&sending), Some(("41%".to_owned(), Some(41))));
        let streaming = ota::Progress { phase: Phase::Streaming, acked: 41, total: 100 };
        assert_eq!(phase(streaming), ("41%".to_owned(), Some(41)));
        assert_eq!(action(Action::Same(TO), Some(TO)), "skipped: already 0.2.0");
        assert_eq!(node_outcome(&ota::Outcome::Failed(Failure::NoAnswer)), "failed: no answer");
    }

    #[test]
    fn wording_update_never_says_node_failed_to_update_when_only_its_radio_is_off() {
        assert_eq!(
            node_outcome(&ota::Outcome::RadioOff(TO)),
            "updated to 0.2.0, but its radio is off: restart the device"
        );
        let text =
            |failed, radio_off, total| super::failed(Failed::Nodes { failed, radio_off, total });
        assert_eq!(text(0, 1, 1), "1 node updated, but its radio is off");
        assert_eq!(text(0, 1, 7), "all 7 nodes updated, but 1 has its radio off");
        assert_eq!(text(0, 2, 7), "all 7 nodes updated, but 2 have their radios off");
        assert_eq!(text(1, 1, 7), "1 of 7 nodes failed to update, and 1 has its radio off");
    }

    #[test]
    fn wording_update_reads_count_and_percent_when_a_node_is_sent_its_image() {
        assert_eq!(nodes_notice(2, 7, Some(41)), "2 of 7 done, 41%");
    }

    #[test]
    fn wording_update_reads_count_alone_when_no_node_is_sent_its_image() {
        assert_eq!(nodes_notice(2, 7, None), "2 of 7 done");
    }
}
