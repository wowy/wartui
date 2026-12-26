//! The headless half of wartui: what the fleet does, what gets written down, and what comes back
//! out.
//!
//! Nothing here draws a terminal or parses an argument, so `wartui export` and the TUI are two
//! front ends over one implementation, and the fleet's behavior is testable without either.
//!
//! [`engine`] is a pure state machine, [`runtime`] owns the clock and does what it asks, [`store`]
//! is the system of record, and [`export`], [`analyze`] and [`trail`] are views of it.
//! [`source`] takes sightings from receivers on the host beside the fleet's nodes, and [`cell`] is
//! what names a cell tower one of them hears.
//! [`territory`] is a cache of WDGWars' territories in a file of its own, apart from any capture.
//!
//! The P4 bridge plans the fleet and sends every node its assignment (`wartui_proto::fleet`); the
//! host asks it to start and stop, and mirrors what it reports. The only records the host sends a
//! node are an update's ([`ota`]), and a node that has accepted one services the bus continuously
//! until it ends.

pub mod aid;
pub mod analyze;
pub mod cell;
pub mod distinct;
pub mod engine;
pub mod export;
pub mod feed;
pub mod gps;
pub mod health;
pub mod nmea;
pub mod ota;
pub mod position;
pub mod receiver;
pub mod record;
pub mod runtime;
pub mod source;
pub mod space;
pub mod store;
pub mod territory;
pub mod trail;
pub mod ubx;
mod wifi_band;

pub use cell::{CellId, CellTech, OperatorName};
pub use engine::{
    ActionBatch, Command, Counters, Event, FleetEngine, NodeState, Now, Snapshot, WifiBandEstimates,
};
pub use feed::{FixFeed, LocationFix};
pub use gps::{Gps, GpsStatus, GpsView};
pub use position::{Fix, PositionChain, PositionSource, Provider, StandDown, Tier};
pub use record::Record;
pub use source::{Sighting, SightingFeed, SourceInfo, SourceState};
pub use store::{
    BatchTiming, CaptureInfo, Checkpoint, CheckpointPass, CheckpointReport, Store, StoreConfig,
    StoreError, StoreReport,
};
