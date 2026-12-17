//! The view's types that the app core's models and a `SettingsEdit` carry: `wartui_app::view`'s,
//! and the plain enums they use from the crates below.
//!
//! Each type here is a remote declaration of the app's own, field for field and variant for
//! variant, so the phone sees the app's shape: nothing renamed, reordered or flattened. A field or
//! variant added on one side only fails to compile.

use wartui_app::view::{ChannelBar, PairingShown, PlannerShown};
use wartui_proto::plan::{ChannelPool, Planner};
use wartui_proto::sd::SdSpeed;

/// A channel pool: the channels the bridge's planner deals.
#[uniffi::remote(Enum)]
pub enum ChannelPool {
    /// FCC-permitted channels: 2.4 GHz 1-11 and 5 GHz 36-165.
    Us,
    /// ETSI-permitted channels: 2.4 GHz 1-13 and 5 GHz 36-140.
    Eu,
    /// Every channel a node can tune: 2.4 GHz 1-13 and all of 5 GHz.
    All,
}

/// A deal the bridge's planner cuts channels with.
#[uniffi::remote(Enum)]
pub enum Planner {
    /// Shares within one channel of each other.
    Even,
    /// The quiet 5 GHz channels on a few sparse nodes.
    Weighted,
}

/// The bridge's SD card bus clock.
#[uniffi::remote(Enum)]
pub enum SdSpeed {
    /// 8 MHz, for any card.
    Mhz8,
    /// 20 MHz, for a card that runs clean at it.
    Mhz20,
}

/// The planner and its sparse node count, as the view shows it and a `SettingsEdit` sends it.
#[uniffi::remote(Record)]
pub struct PlannerShown {
    /// The deal.
    pub planner: Planner,
    /// The sparse nodes the weighted deal asks for, 1 to `settings_limits().sparse_nodes_max`,
    /// or `None` for automatic.
    pub sparse_nodes: Option<u8>,
}

/// Whether a central that holds no bond may pair with the bridge.
#[uniffi::remote(Enum)]
pub enum PairingShown {
    /// Only a bonded central is served.
    Closed,
    /// A new central may pair for `secs` more seconds.
    Open { secs: u16 },
    /// The bridge holds no bond, so it takes a new one at any time.
    UntilBonded,
}

/// One charted channel.
#[uniffi::remote(Record)]
pub struct ChannelBar {
    /// The channel number.
    pub channel: u8,
    /// Wi-Fi sightings on it.
    pub sightings: u64,
    /// A band starts at it.
    pub starts_band: bool,
}
