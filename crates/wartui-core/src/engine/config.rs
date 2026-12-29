use std::time::Duration;

use indexmap::IndexSet;
use wartui_proto::bus::{ACK_TIMEOUT_MS, SEND_TRIES};
use wartui_proto::fleet;

#[cfg(doc)]
use super::{Command, FleetEngine};
use crate::aid::AidFiles;
use crate::position::PositionChain;
use crate::record::{HostLink, SourceId};
use crate::source::SourceInfo;
use crate::ubx;

/// How long a record the host sends a node, an update's, waits for its `Delivered` before it is
/// treated as undelivered: a second past the bridge's own give-up, so the bridge's answer comes
/// first. A lost answer never comes.
pub const SEND_TIMEOUT: Duration =
    Duration::from_millis(ACK_TIMEOUT_MS * SEND_TRIES as u64 + 1_000);

#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// How long without a heartbeat before a node stops counting towards topology, fixed: no config
    /// key or flag sets it. The P4's own ([`fleet::HEARTBEAT_TIMEOUT_MS`]), so the view drops a
    /// node when the P4's plan does. 20 s rides out three missed 5 s heartbeats in a row.
    pub topology_timeout: Duration,
    /// Start the P4's scan on this run's first connection, in [`Self::start_bluetooth`]'s scan
    /// type (`engine/scan.rs` `//!` has the rule). A P4 found scanning is stopped first, so a
    /// capture starts with every node's dedup ring empty. Later in the run, a P4 found scanning
    /// is left alone and one found stopped is started again. Only a capture turns it on: a
    /// command that looks at the fleet leaves it as it is. A run with no device
    /// ([`HostLink::None`]) starts its sources at its first tick instead.
    pub auto_start: bool,
    /// The run's scan type, picked at its start and held for the run: `true` scans Wi-Fi and
    /// Bluetooth, `false` Wi-Fi only, whatever a P4 found scanning held. Read only with
    /// [`Self::auto_start`]. With a [`Self::bluetooth_source`], the fleet's part of either is Wi-Fi.
    ///
    /// The P4 gives Bluetooth to one node as its whole job, once two nodes can take a share. The
    /// two radios share one 2.4 GHz antenna, and a scan holds it through the window a node listens
    /// in. That cost a stock node every assignment sent to it (`docs/phase-0-findings.md`). A
    /// node sniffing no Wi-Fi has nothing to hold the antenna against, so Bluetooth costs the
    /// fleet a whole sniffer and buys back-to-back scans.
    pub start_bluetooth: bool,
    /// Hold that start until a receiver in [`Self::position`] has held a fix for
    /// `engine::FIX_WAIT`, or until [`Command::StartWithoutFix`]. Read only with
    /// [`Self::auto_start`].
    pub wait_for_fix: bool,
    /// Stop a scan the first `Status` of each connection reports running: a watch's rule
    /// (`engine/scan.rs` `//!`). Read only without [`Self::auto_start`].
    pub stop_found_scan: bool,
    /// How often to ask the bridge for its counters.
    pub status_interval: Duration,
    /// How many recent node sightings the snapshot carries. 0, the default, for none, since no
    /// front end shows them.
    pub tail_len: usize,
    /// Keep the undecoded bytes of every frame as well.
    pub record_raw: bool,
    /// Where the host believes it is.
    pub position: PositionChain,
    /// SSIDs never captured. A Wi-Fi sighting whose SSID equals an entry byte-for-byte is dropped
    /// before anything counts or records it. A Bluetooth name is not an SSID, so BLE is never
    /// dropped. [`Command::SetExcludedSsids`] replaces the list mid-run. A set for the lookup
    /// every Wi-Fi sighting makes, and one that keeps the operator's order, which the settings
    /// modal shows.
    pub excluded_ssids: IndexSet<Vec<u8>>,
    /// How often the bridge's GPS receiver reports a fix, in hertz. `FleetEngine::poll_bridge` says
    /// why every status poll carries it. [`Command::SetGpsRate`] changes it mid-run.
    pub gps_rate_hz: u8,
    /// Whether the view wants the bridge's GPS receiver to send `GSA` and `GSV`, which feed the
    /// view's sky list. Off unless [`Command::SetGpsSky`] turns it on while the GPS view is open.
    /// The receiver also sends them while the run waits for a fix (`FleetEngine::gps_sky`).
    pub gps_sky: bool,
    /// The link the host reaches the bridge over, or `None` under `--sim`. It sets how far behind
    /// the bridge the host must read to count as behind (`engine::behind_us`). With
    /// [`HostLink::None`] a run that has [`Self::auto_start`] has no fleet: its sources alone scan,
    /// and nothing is sent to a device (`engine/scan.rs` `//!`).
    pub link: Option<HostLink>,
    /// Where the bridge receiver's navigation databases are kept, one file per bridge, for the
    /// engine to dump and replay (`engine/aid.rs`). A handle the engine never opens: the runtime
    /// loads and saves through it. `None` turns aiding off.
    pub gps_aid: Option<AidFiles>,
    /// Whether the host's clock is right, so a replay may give the receiver the time. The front
    /// end says: `wartui_desktop::clock::trusted` for a desktop, and always for a phone.
    pub clock_trusted: bool,
    /// The receivers on the host the capture takes sightings from beside the fleet, numbered from
    /// 2 (`docs/sources.md`). An event naming any other source is ignored.
    pub sources: Vec<SourceInfo>,
    /// The host source that has the run's Bluetooth, for the whole run, so the fleet scans Wi-Fi
    /// alone whatever the source says of itself (`docs/sources.md` § "Bluetooth"). `None` leaves it
    /// with the fleet, as does an id that is no Bluetooth source in [`Self::sources`]. Read only
    /// with [`Self::start_bluetooth`]: a Wi-Fi run runs no Bluetooth source.
    pub bluetooth_source: Option<SourceId>,
    /// Ask a node found deaf on a channel to calibrate its receiver again, once per node per run
    /// (`engine/deaf.rs`). Off by default, so a watch never asks one: a capture turns it on, and
    /// `wartui run --keep-deaf` leaves it off for a bench that measures deaf pairs.
    pub recover_deaf: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            topology_timeout: Duration::from_millis(fleet::HEARTBEAT_TIMEOUT_MS),
            auto_start: false,
            start_bluetooth: false,
            wait_for_fix: false,
            stop_found_scan: false,
            status_interval: Duration::from_secs(5),
            tail_len: 0,
            record_raw: false,
            position: PositionChain::empty(),
            excluded_ssids: IndexSet::new(),
            gps_rate_hz: ubx::DEFAULT_RATE_HZ,
            gps_sky: false,
            link: None,
            gps_aid: None,
            clock_trusted: false,
            sources: Vec::new(),
            bluetooth_source: None,
            recover_deaf: false,
        }
    }
}
