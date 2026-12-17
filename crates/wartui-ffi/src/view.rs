//! The view's types that the app core's models carry: `wartui_app::view`'s.
//!
//! Each type here is a remote declaration of the app's own, field for field and variant for
//! variant, so the phone sees the app's shape: nothing renamed, reordered or flattened. A field or
//! variant added on one side only fails to compile.

use wartui_app::view::{ChannelBar, PairingShown};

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
