//! What a tap sends: one [`Intent`], naming its tab.

use crate::captures::CapturesIntent;
use crate::device::DeviceIntent;
use crate::map::MapIntent;
use crate::scan::ScanIntent;
use crate::settings::SettingsIntent;

/// Something the operator asked for. `PartialEq` alone: the map's camera carries degrees.
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// From the Device tab.
    Device(DeviceIntent),
    /// From the Scan tab.
    Scan(ScanIntent),
    /// From the Map tab.
    Map(MapIntent),
    /// From the Captures tab.
    Captures(CapturesIntent),
    /// From the Settings tab.
    Settings(SettingsIntent),
}
