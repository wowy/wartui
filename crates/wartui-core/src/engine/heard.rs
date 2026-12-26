//! What the session has heard, counted for the view, beside the totals in [`Counters`].
//!
//! A sighting counts the same whoever heard it, a node or a host source, so both go through
//! [`FleetEngine::count_sighting`] and no count can hold one kind of receiver and miss the other.
//! What a node or a source heard on its own is counted where its sightings are taken (`rx.rs`,
//! `source.rs`).
//!
//! A cell is counted on its own ([`FleetEngine::count_cell`]): it is no network or advertiser, and
//! has no Wi-Fi channel or band, so no other count moves with it.
//!
//! A band and a channel are read from the frequency alone: a 6 GHz channel number is also a 2.4 or
//! 5 GHz one.

use wartui_proto::bus::RecordKind;
use wartui_proto::mac::Mac;
use wartui_proto::plan::{NUM_SCAN_CHANNELS, SCAN_CHANNELS, channel_info};

#[cfg(doc)]
use super::Counters;
use super::FleetEngine;
use crate::cell::CellId;
use crate::distinct::Distinct;
use crate::wifi_band::{WifiBand, wifi_band};

/// The distinct addresses and cells heard, and the Wi-Fi sightings on each channel.
#[derive(Debug)]
pub(super) struct Heard {
    /// Wi-Fi addresses, whatever their band.
    pub(super) wifi: Distinct,
    /// Wi-Fi addresses by band. One heard on no known band is in [`Self::wifi`] alone.
    pub(super) wifi_2_4: Distinct,
    pub(super) wifi_5: Distinct,
    pub(super) wifi_6: Distinct,
    /// Bluetooth addresses.
    pub(super) ble: Distinct,
    /// Cells, by their whole identity.
    pub(super) cells: Distinct,
    /// Wi-Fi sightings recorded per entry of [`SCAN_CHANNELS`], indexed like the table, for the
    /// view's channel histogram. Index 13 (channel 14) is never dealt, so it stays 0.
    pub(super) wifi_by_channel: [u64; NUM_SCAN_CHANNELS as usize],
}

impl Heard {
    pub(super) fn new() -> Self {
        Self {
            wifi: Distinct::new(),
            wifi_2_4: Distinct::new(),
            wifi_5: Distinct::new(),
            wifi_6: Distinct::new(),
            ble: Distinct::new(),
            cells: Distinct::new(),
            wifi_by_channel: [0; NUM_SCAN_CHANNELS as usize],
        }
    }

    /// Note a Wi-Fi sighting of `bssid` on `freq_mhz`. `None`, or a frequency outside the scan
    /// table, counts toward no channel, and toward a band only when the frequency names one.
    fn note_wifi(&mut self, bssid: &Mac, freq_mhz: Option<u16>) {
        self.wifi.insert(bssid);
        match wifi_band(freq_mhz.map(i64::from)) {
            Some(WifiBand::Ghz2_4) => self.wifi_2_4.insert(bssid),
            Some(WifiBand::Ghz5) => self.wifi_5.insert(bssid),
            Some(WifiBand::Ghz6) => self.wifi_6.insert(bssid),
            None => {}
        }
        if let Some(i) = freq_mhz.and_then(scan_index) {
            self.wifi_by_channel[i] += 1;
        }
    }
}

/// Where `freq_mhz` sits in [`SCAN_CHANNELS`], for the per-channel count. A frequency outside the
/// table, any 6 GHz one included, counts toward no channel: a channel number alone names no band.
fn scan_index(freq_mhz: u16) -> Option<usize> {
    SCAN_CHANNELS
        .iter()
        .position(|&channel| channel_info(channel).is_some_and(|info| info.center_mhz == freq_mhz))
}

impl FleetEngine {
    /// Count one recorded sighting of `address`, a node's or a host source's. `freq_mhz` is the
    /// frequency a Wi-Fi one was heard on, `None` when unknown. Bluetooth ignores it.
    pub(super) fn count_sighting(
        &mut self,
        kind: RecordKind,
        address: &Mac,
        freq_mhz: Option<u16>,
    ) {
        self.counters.observations += 1;
        match kind {
            RecordKind::Wifi => {
                self.counters.wifi_observations += 1;
                self.heard.note_wifi(address, freq_mhz);
            }
            RecordKind::Ble => {
                self.counters.ble_observations += 1;
                self.heard.ble.insert(address);
            }
        }
    }

    /// Count one recorded sighting of `cell`, apart from every other count.
    pub(super) fn count_cell(&mut self, cell: &CellId) {
        self.counters.cell_observations += 1;
        self.heard.cells.insert(cell);
    }
}
