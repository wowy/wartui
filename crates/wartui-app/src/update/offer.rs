//! What one UPDATE brings up to date, and in which order.
//!
//! **One rule for every front end.** The offer is worked out here, from what a front end already
//! holds: the device's announcement, the view's node rows and the build's release tag. Every
//! front end that offers UPDATE then offers the same steps. It holds no link and reads no clock.
//!
//! **The device goes first.** A node update travels in messages outside the link's frozen core,
//! and so does the nodes' restart at the end. Both need a device that reads those messages, so a
//! device behind this build, or another build of it, is updated before any node.
//!
//! **Nothing is updated backward.** A device on a newer patch or minor, and a node on newer
//! firmware, are left as they are. A device a major ahead shares only the frozen core with this
//! app, which can drive nothing else on it, so the offer is to update the app.
//!
//! **The release is the build's own tag**, so the fleet, the device and the app come from one
//! tree. A build that names no tag has nothing to fetch.

use wartui_bridge::BridgeCore;
use wartui_proto::bus::Version;
use wartui_proto::link::{BRIDGE_VERSION, End, Standing};

use crate::view::{FirmwareShown, NodeRow, SlotShown};

/// The device as it announced itself: its version, and how it stands against this build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Device {
    /// The P4 firmware's version.
    pub version: Version,
    /// How it stands against [`BRIDGE_VERSION`].
    pub standing: Standing,
}

impl From<&BridgeCore> for Device {
    fn from(core: &BridgeCore) -> Self {
        Self { version: core.version, standing: core.standing }
    }
}

/// What UPDATE offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    /// Something is behind, and the build names a release to fetch it from.
    Update(Steps),
    /// The device and every node are current.
    NothingBehind,
    /// The device is a major ahead of this app.
    UpdateApp,
    /// Something is behind, and the build names no release tag, so there is nothing to fetch.
    NoRelease,
}

/// An update's steps, the device's first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steps {
    /// The release the images come from: the build's own tag.
    pub tag: String,
    /// The device's step, when it is behind.
    pub device: Option<Step>,
    /// The nodes the view shows behind now, by slot.
    pub nodes: Vec<NodeStep>,
}

/// One version to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// The version it runs.
    pub from: Version,
    /// The version it is updated to.
    pub to: Version,
}

/// A node's step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeStep {
    /// The node's slot.
    pub slot: SlotShown,
    /// The firmware it runs.
    pub from: Version,
    /// The firmware it is updated to.
    pub to: Version,
}

impl Offer {
    /// What UPDATE offers for `device` and the nodes in `nodes`, from `release_tag`, the release
    /// this build names.
    #[must_use]
    pub fn of(device: Device, nodes: &[NodeRow], release_tag: Option<&str>) -> Self {
        let device_behind = match device.standing {
            Standing::Apart { older: End::Host } => return Self::UpdateApp,
            Standing::Apart { older: End::Bridge } | Standing::OtherBuild => true,
            Standing::Same | Standing::Fewer { .. } => device.version < BRIDGE_VERSION,
        };
        let device = device_behind.then_some(Step { from: device.version, to: BRIDGE_VERSION });
        let mut nodes: Vec<NodeStep> = nodes
            .iter()
            .filter_map(|row| {
                let FirmwareShown { version, update_to: Some(to) } = row.firmware? else {
                    return None;
                };
                Some(NodeStep { slot: row.slot.clone(), from: version, to })
            })
            .collect();
        nodes.sort_by_key(|step| step.slot.index);
        if device.is_none() && nodes.is_empty() {
            return Self::NothingBehind;
        }
        let Some(tag) = release_tag else {
            return Self::NoRelease;
        };
        Self::Update(Steps { tag: tag.to_owned(), device, nodes })
    }
}

#[cfg(test)]
mod tests {
    use wartui_bridge::sim::minor_behind;
    use wartui_proto::bus::NODE_VERSION;

    use super::*;
    use crate::view::{NodeStatus, PowerCycle, Severity, ShareShown};

    const TAG: Option<&str> = Some("v3.1.2");

    /// A node in slot `index`, on `version`, or with no firmware read yet.
    fn row(index: u8, version: Option<Version>) -> NodeRow {
        NodeRow {
            mac: None,
            mac_tail: None,
            slot: slot(index),
            board: None,
            firmware: version.map(FirmwareShown::of),
            status: NodeStatus::Alive,
            severity: Severity::Ok,
            share: ShareShown::Idle,
            sightings: 0,
            batches_lost: 0,
            die_temp_c: None,
            hot: false,
            supply_dropped: false,
            power_cycle: PowerCycle::Allowed,
        }
    }

    fn slot(index: u8) -> SlotShown {
        SlotShown { index, label: format!("N{}", index + 1) }
    }

    /// A device on `version`, standing as a real one would against this build.
    fn device(version: Version) -> Device {
        Device { version, standing: Standing::of(version, BRIDGE_VERSION, true) }
    }

    fn current() -> Device {
        device(BRIDGE_VERSION)
    }

    fn node_behind() -> Version {
        minor_behind(NODE_VERSION)
    }

    fn node_step(index: u8, from: Version) -> NodeStep {
        NodeStep { slot: slot(index), from, to: NODE_VERSION }
    }

    fn device_step(from: Version) -> Option<Step> {
        Some(Step { from, to: BRIDGE_VERSION })
    }

    fn update(device: Option<Step>, nodes: Vec<NodeStep>) -> Offer {
        Offer::Update(Steps { tag: "v3.1.2".to_owned(), device, nodes })
    }

    #[test]
    fn offer_names_device_and_nodes_when_both_are_behind() {
        let older = minor_behind(BRIDGE_VERSION);
        let rows = [row(5, Some(node_behind())), row(0, Some(node_behind()))];
        assert_eq!(
            Offer::of(device(older), &rows, TAG),
            update(
                device_step(older),
                vec![node_step(0, node_behind()), node_step(5, node_behind())]
            )
        );
    }

    #[test]
    fn offer_says_nothing_behind_when_device_and_nodes_are_current() {
        let rows = [row(0, Some(NODE_VERSION)), row(1, Some(NODE_VERSION))];
        assert_eq!(Offer::of(current(), &rows, TAG), Offer::NothingBehind);
    }

    #[test]
    fn offer_says_nothing_behind_when_build_names_no_release_and_nothing_is_behind() {
        let rows = [row(0, Some(NODE_VERSION))];
        assert_eq!(Offer::of(current(), &rows, None), Offer::NothingBehind);
    }

    #[test]
    fn offer_says_update_app_when_device_is_a_major_ahead() {
        let ahead = Version::new(BRIDGE_VERSION.major + 1, 0, 0);
        let rows = [row(0, Some(node_behind()))];
        let device =
            Device { version: ahead, standing: Standing::of(ahead, BRIDGE_VERSION, false) };
        assert_eq!(device.standing, Standing::Apart { older: End::Host });
        assert_eq!(Offer::of(device, &rows, TAG), Offer::UpdateApp);
    }

    #[test]
    fn offer_says_no_release_when_build_names_no_tag_and_something_is_behind() {
        let rows = [row(0, Some(node_behind()))];
        assert_eq!(Offer::of(current(), &rows, None), Offer::NoRelease);
        let older = minor_behind(BRIDGE_VERSION);
        assert_eq!(Offer::of(device(older), &[], None), Offer::NoRelease);
    }

    #[test]
    fn offer_updates_device_when_it_is_a_major_behind() {
        let Some(major) = BRIDGE_VERSION.major.checked_sub(1) else {
            panic!("{BRIDGE_VERSION} has no major before it");
        };
        let older = Version::new(major, 0, 0);
        let device =
            Device { version: older, standing: Standing::of(older, BRIDGE_VERSION, false) };
        assert_eq!(device.standing, Standing::Apart { older: End::Bridge });
        assert_eq!(Offer::of(device, &[], TAG), update(device_step(older), Vec::new()));
    }

    #[test]
    fn offer_updates_device_when_it_is_another_build() {
        // Another build shares only the frozen core, whatever its version says, so it is flashed
        // with this build's, even from a newer patch.
        let newer = Version { patch: BRIDGE_VERSION.patch + 1, ..BRIDGE_VERSION };
        for version in [BRIDGE_VERSION, newer] {
            let device = Device { version, standing: Standing::of(version, BRIDGE_VERSION, false) };
            assert_eq!(device.standing, Standing::OtherBuild);
            assert_eq!(Offer::of(device, &[], TAG), update(device_step(version), Vec::new()));
        }
    }

    #[test]
    fn offer_updates_device_when_it_is_a_minor_behind() {
        let older = minor_behind(BRIDGE_VERSION);
        assert_eq!(device(older).standing, Standing::Fewer { older: End::Bridge });
        assert_eq!(Offer::of(device(older), &[], TAG), update(device_step(older), Vec::new()));
    }

    #[test]
    fn offer_updates_device_when_it_is_a_patch_behind() {
        let Some(patch) = BRIDGE_VERSION.patch.checked_sub(1) else {
            panic!("{BRIDGE_VERSION} has no patch before it");
        };
        let older = Version { patch, ..BRIDGE_VERSION };
        assert_eq!(device(older).standing, Standing::Same);
        assert_eq!(Offer::of(device(older), &[], TAG), update(device_step(older), Vec::new()));
    }

    #[test]
    fn offer_skips_device_when_it_runs_a_newer_patch() {
        let newer = Version { patch: BRIDGE_VERSION.patch + 1, ..BRIDGE_VERSION };
        assert_eq!(device(newer).standing, Standing::Same);
        assert_eq!(Offer::of(device(newer), &[], TAG), Offer::NothingBehind);
    }

    #[test]
    fn offer_skips_device_when_it_runs_a_newer_minor() {
        let newer = Version { minor: BRIDGE_VERSION.minor + 1, patch: 0, ..BRIDGE_VERSION };
        assert_eq!(device(newer).standing, Standing::Fewer { older: End::Host });
        let rows = [row(0, Some(node_behind()))];
        assert_eq!(
            Offer::of(device(newer), &rows, TAG),
            update(None, vec![node_step(0, node_behind())])
        );
    }

    #[test]
    fn offer_skips_node_when_it_runs_newer_firmware() {
        let newer = Version { minor: NODE_VERSION.minor + 1, ..NODE_VERSION };
        let rows = [row(0, Some(newer)), row(1, Some(node_behind()))];
        assert_eq!(
            Offer::of(current(), &rows, TAG),
            update(None, vec![node_step(1, node_behind())])
        );
    }

    #[test]
    fn offer_skips_node_when_no_firmware_is_read() {
        assert_eq!(Offer::of(current(), &[row(0, None)], TAG), Offer::NothingBehind);
    }

    #[test]
    fn offer_names_only_nodes_when_device_is_current() {
        let Some(patch) = NODE_VERSION.patch.checked_sub(1) else {
            panic!("{NODE_VERSION} has no patch before it");
        };
        let patch_behind = Version { patch, ..NODE_VERSION };
        let rows =
            [row(3, Some(NODE_VERSION)), row(2, Some(patch_behind)), row(1, Some(node_behind()))];
        assert_eq!(
            Offer::of(current(), &rows, TAG),
            update(None, vec![node_step(1, node_behind()), node_step(2, patch_behind)])
        );
    }
}
