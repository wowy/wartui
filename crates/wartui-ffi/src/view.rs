//! The view's types that the app core's models carry: `wartui_app::view`'s.
//!
//! Each type here is a remote declaration of the app's own, field for field and variant for
//! variant, so the phone sees the app's shape: nothing renamed, reordered or flattened. A field or
//! variant added on one side only fails to compile.

use wartui_app::view::{ChannelBar, PairingShown, WifiBandTotals};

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
    /// A channel worth labeling between the band starts where there is room. 1, 6 and 11 are the
    /// 2.4 GHz channels that do not overlap, and each 5 GHz guide starts an 80 MHz block. A band
    /// start is not a guide.
    pub guide: bool,
}

/// Approximate distinct Wi-Fi access points counted in each recognized band.
#[uniffi::remote(Record)]
pub struct WifiBandTotals {
    /// 2.4 GHz.
    pub ghz2_4: u64,
    /// 5 GHz.
    pub ghz5: u64,
    /// 6 GHz.
    pub ghz6: u64,
}
