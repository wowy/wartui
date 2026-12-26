//! Three simulated sources for `--sim`: 6 GHz Wi-Fi and cell towers, which the nodes cannot hear,
//! and Bluetooth advertisers, which the source scans in place of the fleet in a Wi-Fi and Bluetooth
//! run.
//!
//! Each runs as a tokio task on tokio's clock, so a paused test drives it with the simulated
//! fleet. It scans only while its feed's flag says the run wants it, reports its state every
//! [`REPORT`], and stamps each sighting with the wall clock, as the runtime stamps the engine's
//! `Now`. A `--sim` capture is test data already, and is never uploaded.
//!
//! The neighborhood comes from a seed through a xorshift generator, as the simulated fleet's
//! does, so a seeded run is reproducible and no dependency is added for it. Its cells are on the
//! test network, MCC 001 and MNC 01, which no operator runs.

use std::time::Duration;

use tokio::task::JoinHandle;
use wartui_proto::bus::Security;
use wartui_proto::mac::Mac;

use super::{Pushed, Sighting, SightingFeed, SourceInfo, SourceState};
use crate::cell::{CellId, CellTech, OperatorName};
use crate::record::{SourceId, SourceKind, SourceRadio};

/// How often a simulated source reports its state: inside [`super::REPORT_EVERY`].
pub const REPORT: Duration = Duration::from_secs(5);

/// How often a simulated source delivers a handful of sightings while it scans.
pub const DELIVER: Duration = Duration::from_millis(500);

/// How many 6 GHz networks the simulated neighborhood holds.
const WIFI_NETWORKS: usize = 40;

/// How many Bluetooth advertisers it holds.
const ADVERTISERS: usize = 30;

/// The cells it holds: technology, area, cell ID, channel number and signal. All invented.
const CELLS: [(CellTech, i64, i64, u32, i16); 6] = [
    (CellTech::Lte, 1_001, 256_001, 5_110, -92),
    (CellTech::Lte, 1_001, 256_002, 5_110, -101),
    (CellTech::Lte, 1_002, 256_770, 66_586, -108),
    (CellTech::Nr, 70_001, 4_294_967_301, 520_110, -88),
    (CellTech::Nr, 70_001, 4_294_967_302, 520_110, -104),
    (CellTech::Wcdma, 2_001, 131_072, 4_385, -97),
];

/// The simulated sources, running. Dropping this stops their tasks.
#[derive(Debug)]
pub struct SimSources {
    /// The 6 GHz Wi-Fi source's feed.
    pub wifi: SightingFeed,
    /// The Bluetooth source's feed.
    pub bluetooth: SightingFeed,
    /// The cell source's feed.
    pub cell: SightingFeed,
    tasks: Vec<JoinHandle<()>>,
}

impl SimSources {
    /// Start the sources, each as the id named for it, with a neighborhood drawn from `seed`. Call
    /// it inside a tokio runtime.
    #[must_use]
    pub fn spawn(wifi: SourceId, bluetooth: SourceId, cell: SourceId, seed: u64) -> Self {
        let wifi = SightingFeed::new(SourceInfo::new(
            wifi,
            SourceKind::Sim,
            SourceRadio::Wifi,
            "simulated Wi-Fi",
            "6 GHz",
        ));
        let bluetooth = SightingFeed::new(SourceInfo::new(
            bluetooth,
            SourceKind::Sim,
            SourceRadio::Bluetooth,
            "simulated Bluetooth",
            "LE",
        ));
        let cell = SightingFeed::new(SourceInfo::new(
            cell,
            SourceKind::Sim,
            SourceRadio::Cellular,
            "simulated cell",
            "WCDMA, LTE, NR",
        ));
        let mut rng = Xorshift::new(seed);
        let networks = six_ghz_networks(&mut rng);
        let advertisers = advertisers(&mut rng);
        let towers = towers();
        let tasks = vec![
            tokio::spawn(run(wifi.clone(), Xorshift::new(rng.next_u64()), move |rng, now_ms| {
                let network = &networks[rng.below(networks.len())];
                network.heard(rng, now_ms)
            })),
            tokio::spawn(run(
                bluetooth.clone(),
                Xorshift::new(rng.next_u64()),
                move |rng, now_ms| {
                    let advertiser = &advertisers[rng.below(advertisers.len())];
                    advertiser.heard(rng, now_ms)
                },
            )),
            tokio::spawn(run(cell.clone(), Xorshift::new(rng.next_u64()), move |rng, now_ms| {
                let tower = &towers[rng.below(towers.len())];
                tower.heard(rng, now_ms)
            })),
        ];
        Self { wifi, bluetooth, cell, tasks }
    }

    /// Every feed, for the session.
    #[must_use]
    pub fn feeds(&self) -> Vec<SightingFeed> {
        vec![self.wifi.clone(), self.bluetooth.clone(), self.cell.clone()]
    }
}

impl Drop for SimSources {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// One source's loop: report every [`REPORT`] and at each change of the run's wish, and deliver
/// three sightings every [`DELIVER`] while scanning.
async fn run(
    feed: SightingFeed,
    mut rng: Xorshift,
    mut hear: impl FnMut(&mut Xorshift, i64) -> Sighting + Send,
) {
    let mut scanning = feed.scanning();
    let mut report = tokio::time::interval(REPORT);
    let mut deliver = tokio::time::interval(DELIVER);
    let state = |on: bool| if on { SourceState::Running } else { SourceState::Off };
    loop {
        tokio::select! {
            _ = report.tick() => feed.report(state(*scanning.borrow())),
            changed = scanning.changed() => {
                if changed.is_err() {
                    return;
                }
                feed.report(state(*scanning.borrow_and_update()));
            }
            _ = deliver.tick() => {
                if !*scanning.borrow() {
                    continue;
                }
                let now_ms = jiff::Timestamp::now().as_millisecond();
                for _ in 0..3 {
                    // A full feed is the engine's backlog to show, not the simulator's.
                    if feed.push(hear(&mut rng, now_ms), now_ms) != Pushed::Taken {
                        break;
                    }
                }
            }
        }
    }
}

/// A simulated access point on 6 GHz.
#[derive(Debug, Clone)]
struct Network {
    bssid: Mac,
    ssid: Vec<u8>,
    security: Security,
    channel: u16,
    rssi: i16,
}

impl Network {
    /// A sighting of it now, its signal jittered by up to 6 dB either way.
    fn heard(&self, rng: &mut Xorshift, now_ms: i64) -> Sighting {
        Sighting::Wifi {
            heard_at_ms: now_ms,
            bssid: self.bssid,
            ssid: self.ssid.clone(),
            security: self.security,
            channel: self.channel,
            freq_mhz: 5950 + 5 * self.channel,
            rssi: self.rssi + jitter(rng),
            rcoi: None,
        }
    }
}

/// A simulated Bluetooth advertiser.
#[derive(Debug, Clone)]
struct Advertiser {
    address: Mac,
    name: Vec<u8>,
    rssi: i16,
    mfgr_id: Option<u16>,
}

impl Advertiser {
    /// A sighting of it now, its signal jittered as a network's is.
    fn heard(&self, rng: &mut Xorshift, now_ms: i64) -> Sighting {
        Sighting::Bluetooth {
            heard_at_ms: now_ms,
            address: self.address,
            name: self.name.clone(),
            rssi: self.rssi + jitter(rng),
            mfgr_id: self.mfgr_id,
        }
    }
}

/// A simulated cell.
#[derive(Debug, Clone)]
struct Tower {
    cell: CellId,
    arfcn: u32,
    dbm: i16,
}

impl Tower {
    /// A sighting of it now, its signal jittered as a network's is.
    fn heard(&self, rng: &mut Xorshift, now_ms: i64) -> Sighting {
        Sighting::Cell {
            heard_at_ms: now_ms,
            cell: self.cell,
            arfcn: Some(self.arfcn),
            operator: OperatorName::new("Simulated Mobile"),
            dbm: self.dbm + jitter(rng),
        }
    }
}

/// [`CELLS`], on the test network.
fn towers() -> Vec<Tower> {
    CELLS
        .into_iter()
        .filter_map(|(tech, area, cell, arfcn, dbm)| {
            CellId::new(tech, "001", "01", area, cell).map(|cell| Tower { cell, arfcn, dbm })
        })
        .collect()
}

/// The 6 GHz neighborhood: 20 MHz channels 1 to 233, centered at 5950 + 5 × channel MHz. WPA3, as
/// the band requires, with OWE among them as `[UNDEFINED]`, the node's word for it.
fn six_ghz_networks(rng: &mut Xorshift) -> Vec<Network> {
    let securities = [Security::Wpa3Psk, Security::Wpa2Wpa3Psk, Security::Undefined];
    (0..WIFI_NETWORKS)
        .map(|i| Network {
            bssid: rng.mac(),
            ssid: format!("net6-{i:03}").into_bytes(),
            security: securities[rng.below(securities.len())],
            channel: 1 + 4 * u16::try_from(rng.below(59)).unwrap_or(0),
            rssi: -45 - i16::try_from(rng.below(45)).unwrap_or(0),
        })
        .collect()
}

/// The advertisers: a third named, half carrying a manufacturer identifier, 76, which a person
/// can check against the SIG company list.
fn advertisers(rng: &mut Xorshift) -> Vec<Advertiser> {
    (0..ADVERTISERS)
        .map(|i| Advertiser {
            address: rng.mac(),
            name: if rng.below(3) == 0 {
                format!("sim-tag-{i:02}").into_bytes()
            } else {
                Vec::new()
            },
            rssi: -50 - i16::try_from(rng.below(40)).unwrap_or(0),
            mfgr_id: (rng.below(2) == 0).then_some(76),
        })
        .collect()
}

/// Up to 6 dB either way.
fn jitter(rng: &mut Xorshift) -> i16 {
    i16::try_from(rng.below(13)).unwrap_or(0) - 6
}

/// Xorshift64, so a seeded run is reproducible.
#[derive(Debug)]
struct Xorshift(u64);

impl Xorshift {
    const fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    const fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { usize::try_from(self.next_u64() % n as u64).unwrap_or(0) }
    }

    fn mac(&mut self) -> Mac {
        let v = self.next_u64().to_le_bytes();
        // Locally administered and unicast, so a simulated device is never taken for a real one.
        [0x02, v[1], v[2], v[3], v[4], v[5]]
    }
}
