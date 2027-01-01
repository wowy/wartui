//! What the app publishes: one [`AppModel`] per change, numbered, holding each tab's model and
//! what the phone's adapters follow.
//!
//! **Plain data**, so each type crosses the binding as a record or an enum.

use crate::captures::CapturesModel;
use crate::device::DeviceModel;
use crate::flow::Stage;
use crate::map::MapModel;
use crate::scan::ScanModel;
use crate::settings::SettingsModel;

/// A value and its place in the order the app published it. The first is 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Numbered<T> {
    /// Its place: each published value's is one more than the last's.
    pub seq: u64,
    /// The value.
    pub value: T,
}

/// Everything a phone draws, as of one change.
#[derive(Debug, Clone, PartialEq)]
pub struct AppModel {
    /// Where the flow is.
    pub stage: Stage,
    /// What the phone's adapters keep running.
    pub wants: Wants,
    /// The link, for a header line.
    pub link: LinkModel,
    /// The latest thing the operator should be told once. It clears itself.
    pub notice: Option<Notice>,
    /// The Device tab.
    pub device: DeviceModel,
    /// The Scan tab.
    pub scan: ScanModel,
    /// The Map tab.
    pub map: MapModel,
    /// The Captures tab.
    pub captures: CapturesModel,
    /// The Settings tab.
    pub settings: SettingsModel,
}

/// What the phone keeps running for the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wants {
    /// The location adapter feeds fixes: from `Idle` on, so a fix is held when Start is tapped,
    /// at `NoBridge` while a capture with no device could start, for the same reason, and in
    /// every stage while the map is visible, so the phone is placed on it. An update places
    /// nothing, so it wants a fix only for the map.
    pub location: bool,
    /// The foreground service holds the app alive: from `WaitingForFix` to `Stopping`, and while
    /// an update runs, whose screen may go dark.
    pub keep_alive: bool,
}

impl Wants {
    /// What `stage` wants, `phone_can_start` when the phone's own radios could start a capture with
    /// no device. The app core adds the map's want of the location.
    #[must_use]
    pub const fn of(stage: Stage, phone_can_start: bool) -> Self {
        match stage {
            Stage::NoBridge => Self { location: phone_can_start, keep_alive: false },
            Stage::Connecting => Self { location: false, keep_alive: false },
            Stage::Idle | Stage::Summary => Self { location: true, keep_alive: false },
            Stage::WaitingForFix | Stage::Scanning | Stage::Stopping => {
                Self { location: true, keep_alive: true }
            }
            Stage::Updating => Self { location: false, keep_alive: true },
        }
    }
}

/// The link, typed, for a header line and for anything that acts on its edges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkModel {
    /// What reaches the bridge, or `None` with no bridge, a capture running or not.
    pub kind: Option<LinkOver>,
    /// The bridge has announced itself and the link is up.
    pub up: bool,
    /// The header's line: `BT 96:C4 up`, or `96:C4 up` on iOS, `link down: device out of range`,
    /// `no device`.
    pub line: TextLine,
}

/// What reaches the bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkOver {
    /// The bridge's C6, over Bluetooth.
    Bluetooth,
    /// The bridge's CH343, over USB.
    Usb,
    /// The simulator, whose captures are test data.
    Simulated,
}

/// Something the operator is told once. Each one said is numbered anew, so a phone that hid a
/// notice shows the same words said again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Its number: one more than the last notice's. The first is 1.
    pub id: u64,
    /// What it says.
    pub line: TextLine,
}

/// A line of text and how it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLine {
    /// The words.
    pub text: String,
    /// How a phone colors them.
    pub tone: Tone,
}

impl TextLine {
    /// `text` in `tone`.
    pub fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self { text: text.into(), tone }
    }
}

/// How a line reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Ordinary text.
    Text,
    /// Secondary detail.
    Hint,
    /// Done as asked, or healthy.
    Ok,
    /// Not done, and nothing broke.
    Warning,
    /// Something failed.
    Fault,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wants_keep_alive_without_location_when_updating() {
        // The core adds the map's want of location.
        assert_eq!(Wants::of(Stage::Updating, true), Wants { location: false, keep_alive: true });
    }

    #[test]
    fn wants_location_at_no_bridge_only_when_phone_can_start() {
        for phone_can_start in [false, true] {
            let wants = Wants::of(Stage::NoBridge, phone_can_start);
            assert_eq!(wants, Wants { location: phone_can_start, keep_alive: false });
        }
    }

    #[test]
    fn wants_ignore_the_phones_radios_when_past_no_bridge() {
        let stages = [
            Stage::Connecting,
            Stage::Idle,
            Stage::WaitingForFix,
            Stage::Scanning,
            Stage::Stopping,
            Stage::Summary,
            Stage::Updating,
        ];
        for stage in stages {
            assert_eq!(Wants::of(stage, true), Wants::of(stage, false), "{stage:?}");
        }
    }
}
