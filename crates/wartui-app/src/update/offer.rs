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
//! **The node list is provisional.** It names the nodes the view shows behind now, and the view
//! keeps a node's firmware after it leaves the bus, so the list can name a node that no longer
//! answers. The nodes step's plan, made from the heartbeats it hears, decides what runs, and
//! reports any node it skips.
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
    /// The nodes the view shows behind now, by slot. Provisional: the view keeps a node that has
    /// left the bus, and the nodes step's own plan decides what runs and reports what it skips.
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
        Self::against(device, nodes, release_tag, BRIDGE_VERSION)
    }

    /// [`Offer::of`], against `here`, the device version this build was made with.
    fn against(
        device: Device,
        nodes: &[NodeRow],
        release_tag: Option<&str>,
        here: Version,
    ) -> Self {
        let device_behind = match device.standing {
            Standing::Apart { older: End::Host } => return Self::UpdateApp,
            Standing::Apart { older: End::Bridge } | Standing::OtherBuild => true,
            Standing::Same | Standing::Fewer { .. } => device.version < here,
        };
        let device = device_behind.then_some(Step { from: device.version, to: here });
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
    use super::*;
    use crate::view::{NodeStatus, PowerCycle, Severity, ShareShown};

    /// The device version the tests' build was made with.
    const HERE: Version = Version::new(3, 1, 2);
    /// The node version the tests' build was made with.
    const NODE_HERE: Version = Version::new(0, 8, 0);
    /// A node a minor behind [`NODE_HERE`].
    const NODE_BEHIND: Version = Version::new(0, 7, 3);
    /// A node a patch behind [`NODE_HERE`]: the view names its update too.
    const NODE_PATCH_BEHIND: Version = Version::new(0, 7, 9);
    const TAG: Option<&str> = Some("v3.1.2");

    /// A node in slot `index` whose firmware the view shows as `firmware`, or with none read yet.
    fn row(index: u8, firmware: Option<FirmwareShown>) -> NodeRow {
        NodeRow {
            mac: None,
            mac_tail: None,
            slot: slot(index),
            board: None,
            firmware,
            status: NodeStatus::Alive,
            severity: Severity::Ok,
            share: ShareShown::Idle,
            sightings: 0,
            batches_lost: 0,
            die_temp_c: None,
            hot: false,
            supply_dropped: false,
            deaf: Vec::new(),
            power_cycle: PowerCycle::Allowed,
        }
    }

    /// A node the view shows behind, on `version`.
    fn behind(version: Version) -> Option<FirmwareShown> {
        Some(FirmwareShown { version, update_to: Some(NODE_HERE) })
    }

    /// A node the view names no update for, on `version`: current or newer.
    fn not_behind(version: Version) -> Option<FirmwareShown> {
        Some(FirmwareShown { version, update_to: None })
    }

    fn slot(index: u8) -> SlotShown {
        SlotShown { index, label: format!("N{}", index + 1) }
    }

    /// A device on `version`, standing as a real one would against [`HERE`].
    fn device(version: Version, rest_read: bool) -> Device {
        Device { version, standing: Standing::of(version, HERE, rest_read) }
    }

    fn current() -> Device {
        device(HERE, true)
    }

    fn offer(device: Device, rows: &[NodeRow], release_tag: Option<&str>) -> Offer {
        Offer::against(device, rows, release_tag, HERE)
    }

    fn node_step(index: u8, from: Version) -> NodeStep {
        NodeStep { slot: slot(index), from, to: NODE_HERE }
    }

    fn device_step(from: Version) -> Option<Step> {
        Some(Step { from, to: HERE })
    }

    fn update(device: Option<Step>, nodes: Vec<NodeStep>) -> Offer {
        Offer::Update(Steps { tag: "v3.1.2".to_owned(), device, nodes })
    }

    #[test]
    fn offer_names_device_and_nodes_when_both_are_behind() {
        let older = Version::new(3, 0, 4);
        let rows = [row(5, behind(NODE_BEHIND)), row(0, behind(NODE_BEHIND))];
        assert_eq!(
            offer(device(older, true), &rows, TAG),
            update(device_step(older), vec![node_step(0, NODE_BEHIND), node_step(5, NODE_BEHIND)])
        );
    }

    #[test]
    fn offer_says_nothing_behind_when_device_and_nodes_are_current() {
        let rows = [row(0, not_behind(NODE_HERE)), row(1, not_behind(NODE_HERE))];
        assert_eq!(offer(current(), &rows, TAG), Offer::NothingBehind);
    }

    #[test]
    fn offer_says_nothing_behind_when_build_names_no_release_and_nothing_is_behind() {
        let rows = [row(0, not_behind(NODE_HERE))];
        assert_eq!(offer(current(), &rows, None), Offer::NothingBehind);
    }

    #[test]
    fn offer_says_update_app_when_device_is_a_major_ahead() {
        let ahead = device(Version::new(4, 0, 0), false);
        assert_eq!(ahead.standing, Standing::Apart { older: End::Host });
        let rows = [row(0, behind(NODE_BEHIND))];
        assert_eq!(offer(ahead, &rows, TAG), Offer::UpdateApp);
    }

    #[test]
    fn offer_says_no_release_when_build_names_no_tag_and_something_is_behind() {
        let rows = [row(0, behind(NODE_BEHIND))];
        assert_eq!(offer(current(), &rows, None), Offer::NoRelease);
        assert_eq!(offer(device(Version::new(3, 0, 4), true), &[], None), Offer::NoRelease);
    }

    #[test]
    fn offer_updates_device_when_it_is_a_major_behind() {
        let older = Version::new(2, 9, 0);
        assert_eq!(device(older, false).standing, Standing::Apart { older: End::Bridge });
        assert_eq!(offer(device(older, false), &[], TAG), update(device_step(older), Vec::new()));
    }

    #[test]
    fn offer_updates_device_when_it_is_another_build() {
        // Another build shares only the frozen core, whatever its version says, so it is flashed
        // with this build's, even from a newer patch.
        for version in [HERE, Version::new(3, 1, 3)] {
            let other = device(version, false);
            assert_eq!(other.standing, Standing::OtherBuild);
            assert_eq!(offer(other, &[], TAG), update(device_step(version), Vec::new()));
        }
    }

    #[test]
    fn offer_updates_device_when_it_is_a_minor_behind() {
        let older = Version::new(3, 0, 4);
        assert_eq!(device(older, true).standing, Standing::Fewer { older: End::Bridge });
        assert_eq!(offer(device(older, true), &[], TAG), update(device_step(older), Vec::new()));
    }

    #[test]
    fn offer_updates_device_when_it_is_a_patch_behind() {
        let older = Version::new(3, 1, 1);
        assert_eq!(device(older, true).standing, Standing::Same);
        assert_eq!(offer(device(older, true), &[], TAG), update(device_step(older), Vec::new()));
    }

    #[test]
    fn offer_skips_device_when_it_runs_a_newer_patch() {
        let newer = device(Version::new(3, 1, 3), true);
        assert_eq!(newer.standing, Standing::Same);
        assert_eq!(offer(newer, &[], TAG), Offer::NothingBehind);
    }

    #[test]
    fn offer_skips_device_when_it_runs_a_newer_minor() {
        let newer = device(Version::new(3, 2, 0), true);
        assert_eq!(newer.standing, Standing::Fewer { older: End::Host });
        let rows = [row(0, behind(NODE_BEHIND))];
        assert_eq!(offer(newer, &rows, TAG), update(None, vec![node_step(0, NODE_BEHIND)]));
    }

    #[test]
    fn offer_skips_node_when_it_runs_newer_firmware() {
        let rows = [row(0, not_behind(Version::new(0, 9, 0))), row(1, behind(NODE_BEHIND))];
        assert_eq!(offer(current(), &rows, TAG), update(None, vec![node_step(1, NODE_BEHIND)]));
    }

    #[test]
    fn offer_skips_node_when_no_firmware_is_read() {
        assert_eq!(offer(current(), &[row(0, None)], TAG), Offer::NothingBehind);
    }

    #[test]
    fn offer_names_only_nodes_when_device_is_current() {
        let rows = [
            row(3, not_behind(NODE_HERE)),
            row(2, behind(NODE_PATCH_BEHIND)),
            row(1, behind(NODE_BEHIND)),
        ];
        assert_eq!(
            offer(current(), &rows, TAG),
            update(None, vec![node_step(1, NODE_BEHIND), node_step(2, NODE_PATCH_BEHIND)])
        );
    }
}
