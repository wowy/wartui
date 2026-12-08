//! The Device tab: the bridge, and what reaches it.

/// What the Device tab shows. Empty until its fields are added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceModel {}

/// What the Device tab asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceIntent {
    /// Open the Bluetooth link to `bridge` (a whole address, or its last octets as `96:C4`), or
    /// with `None`, to the bridge remembered, else the only one nearby.
    Connect {
        /// The bridge's name.
        bridge: Option<String>,
    },
    /// Stop any capture, close the link and go back to no bridge.
    Disconnect,
    /// Open the simulator with `nodes` nodes. Its captures are test data.
    Simulate {
        /// How many nodes it runs.
        nodes: u8,
    },
}
