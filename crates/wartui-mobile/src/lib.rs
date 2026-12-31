//! The app core the Android and iOS apps share: the flow from "no device" to a capture's summary,
//! with a device or from the phone's own radios,
//! a plain-data model per tab, the intents a tap sends, and the words on screen. A phone draws
//! the models and sends intents; everything it decides is decided here once.
//!
//! The Pager is the pattern. [`flow`] moves between stages, and [`scan`], [`device`], [`map`] and
//! [`settings`] lay out the Scan, Device, Map and Settings tabs as plain data, all pure. [`app`] is
//! the one task that runs them: it holds the link, the watch, the capture or the update, and is
//! the only module that spawns, the map's follower and the update's task included, whose bodies
//! are [`map`]'s and `update`'s.
//!
//! **This crate words what it shows, and `wartui-app` does not.** `wartui_app::view` decides
//! what to say once for every front end, as data. Each front end words it for its own screen: the
//! terminal for its columns, the Pager for its atlas, and a phone here, where Kotlin and Swift
//! share one wording rather than writing two. [`wording`] holds it, in the terminal's terms, so
//! an operator who knows one reads the other. A phone names the command `wartui update-device`
//! only where a computer is the remedy. A line that names the phone or tablet the app runs on
//! takes its noun from [`host`].
//!
//! | Term | Meaning |
//! |---|---|
//! | `alive` | a node heartbeats and holds its share |
//! | `starting` | a node first heard under two heartbeats ago |
//! | `stale` | heartbeats have stopped, or the node is not yet drivable: no share |
//! | `not found` | the device's `Status` shows the node's slot absent |
//! | `radio off` | the node could not be sure its radio was silent, so it scans nothing: no share |
//! | `no heartbeat` | sightings arrive and no heartbeat has |
//! | `needs update` | the node runs an older major or minor |
//! | `newer firmware` | the node runs a newer major or minor: update the app |
//! | `rebooted xN` | the node restarted under the capture |
//! | `buffer full` | sightings a node's full pending buffer turned away |
//! | `not answering` | a source on the phone beside the nodes has said nothing for a while |
//! | `not allowed` | the phone refused a source its radio |
//!
//! A phone has room, so no line is cut to a width, and any character may be drawn.
//!
//! It names no UniFFI and no desktop I/O crate, which CI checks (`.github/workflows/wartui.yml`).

pub mod app;
pub mod captures;
pub mod device;
pub mod flow;
pub mod host;
pub mod intent;
mod link;
pub mod map;
pub mod model;
pub mod picker;
pub mod scan;
mod scan_budget;
pub mod settings;
mod shares;
pub mod source;
mod update;
pub mod wording;

#[cfg(feature = "testing")]
pub use app::Seams;
pub use app::{App, Deps, Dirs, Rejected, SpaceOf};
pub use captures::{
    Allowed, CaptureCard, CapturesIntent, CapturesModel, DeleteWhat, JobModel, ShareTo, ShareWhat,
    SiteProgress, SiteSummary, UploadWhich,
};
pub use device::{
    BridgeCard, ConnectModel, DeviceIntent, DeviceModel, NearbyBridge, NodeCard, NodeUpdate,
    Problem, ReceiverCard, Remedy, SkyRow, UpdateModel, UpdateOffer, UpdateOutcome, UpdateRunning,
};
pub use flow::Stage;
pub use host::{Host, HostForm, HostPlatform};
pub use intent::Intent;
pub use map::{
    CELLS_LAYER, COLOR_PROPERTY, DRAW_ZOOM, EmptyWhy, GRID_LAYER, HeatStep, Here, KeepChoice,
    KeepProgress, KeepRadius, MERGE_ZOOM, MapCamera, MapIntent, MapModel, MapPoint, RefreshAge,
    STREETS_AREAS, STREETS_BYTE_CAP, STREETS_PARALLEL, STREETS_TILE_CAP, STREETS_TOP_ZOOM,
    SelectedCell, StreetsArea, StreetsChoice, StreetsEnd, StreetsFault, StreetsHeld,
    StreetsKeepModel, StreetsOrder, StreetsPlan, TAP_ZOOM, TILE_MAX_ZOOM, TerritoryModel,
    TerritoryPrefs, TerritoryState, TrailDelta, TrailState,
};
pub use model::{AppModel, LinkModel, LinkOver, Notice, Numbered, TextLine, Tone, Wants};
pub use picker::DevicePicker;
pub use scan::{
    BluetoothTotals, CellTotals, FixWaitModel, LocationRemedy, NodeMark, ScanIntent, ScanModel,
    SourceTotal, StartLock, SummaryModel,
};
pub use settings::{
    Confirm, Distance, Group, KeyName, KeysShown, RowCard, RowKind, SettingsIntent, SettingsModel,
    Temperature, Units,
};
pub use source::{
    BLUETOOTH_NAME_MAX, BluetoothResult, CellResult, PHONE_BLUETOOTH, PHONE_CELL,
    PHONE_CELL_MAX_AGE, PHONE_WIFI, PHONE_WIFI_MAX_AGE, PhoneBluetooth, PhoneCell, PhoneWifi,
    Tally, WifiResult,
};
