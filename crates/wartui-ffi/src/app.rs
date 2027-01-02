//! The app core, `wartui_mobile::App`, as the phone calls it: one object that holds the link, runs
//! the flow from no bridge to a capture's summary, and publishes a numbered [`AppModel`].
//!
//! **An app built on [`App`] calls only these.** It makes a [`Radio`] over its `RadioDriver`, and
//! over its `PickerDriver` where the OS finds and pairs a device in a picker of its own, offers the
//! device on its USB port through [`UsbPorts`], opens [`Settings`] over its stores, feeds
//! [`LocationFeed`] and [`HealthFeed`], sets [`log_to`](crate::log_to), and reads
//! [`link_uuids`](crate::link_uuids), [`pairing_uuid`](crate::pairing_uuid) and
//! [`max_fix_accuracy_m`](crate::max_fix_accuracy_m). [`App`] runs the rest: the link, the
//! captures, their shares and uploads, and the updates. The binding carries nothing else but the
//! `testing` feature's seams below.
//!
//! **Threads.** The app core spawns its tasks when it starts, so [`App::start`] enters the
//! library's runtime first, as `WireSim::start` does; a Rust test's seam, `start_with_simulator`,
//! starts it on the test's runtime, whose clock can pause. [`App::next_model`] and
//! [`App::next_trail`] await the core's `tokio::sync::watch` channels, which any executor can
//! poll. [`App::shutdown`] spawns the core's shutdown on the library's runtime and awaits its
//! handle, so a phone that stops waiting still has the capture stopped. [`App::territory_tile`]
//! blocks the thread that calls it, since a map asks for its tiles on worker threads of its own and
//! wants the bytes back there. It touches no runtime. The export is a plain
//! `#[uniffi::export]`: UniFFI's own tokio support needs a feature this crate leaves off, and
//! brings a second runtime.
//!
//! **A dropped `App` stops in the background.** The core's task ends when the last sender to its
//! inbox drops, and stops any capture first, committing its last batch. That sender lives in the
//! core, so dropping this object drops it, and no `Drop` is written here.
//!
//! **Android needs a temporary directory before [`App::start`].** A share's CSV and an upload sort
//! through SQLite's temporary files, which go where `SQLITE_TMPDIR` says, and only the app can set
//! it (`temp.rs`). So `start` refuses without one. [`AppConfig::temp_dir`] is where an upload's
//! parts and a share's CSV are built, not SQLite's directory.
//!
//! **[`AppConfig::data_dir`] holds the files the app keeps that are not captures**: the WDGWars
//! territory cache, `territories.db`. On Android it is the files directory: the cache directory
//! may be emptied under an open connection, and the territories are not a capture.
//!
//! **[`AppConfig::form`] and [`AppConfig::platform`] say what the app runs on**, and have no
//! default: the core words its lines for it, and an iPad is not a phone.
//!
//! **A test reaches no real site.** Under the `testing` feature, `start_with_endpoints` sends the
//! uploads, the territories and the release fetches to a test's local listeners, and
//! `start_with_fleet_behind` adds a simulated fleet a minor version behind this build's nodes, so
//! UPDATE has something to bring up to date from a `ReleaseServer` (`testing.rs`).
//!
//! **Every model and intent crosses as a remote declaration**, grouped below by tab, so a field
//! added in `wartui-mobile` alone fails to compile here. Both languages call [`Intent`]
//! `WartuiIntent`, and [`App`] `WartuiApp`, which the attributes on it and its exported blocks
//! name (`uniffi.toml` says why).

use std::path::PathBuf;
use std::sync::Arc;

use wartui_app::disk::DiskSpace;
use wartui_app::session::HostBuild;
use wartui_app::settings::form::Row;
use wartui_app::update::release::Releases;
use wartui_app::upload::Endpoints;
use wartui_app::view::PairingShown;
use wartui_app::view::{ChannelBar, WifiBandTotals};
use wartui_bridge::pipe;
#[cfg(feature = "testing")]
use wartui_bridge::sim::SimTransport;
use wartui_core::health::Health;
use wartui_core::trail::{Heat, TrailPoint, TrailSegment};
use wartui_mobile::{
    Allowed, AppModel, BluetoothTotals, BridgeCard, CaptureCard, CapturesIntent, CapturesModel,
    CellTotals, Confirm, ConnectModel, DeleteWhat, Deps, DeviceIntent, DeviceModel, Dirs, Distance,
    EmptyWhy, FixWaitModel, Group, HeatStep, Here, Host, HostForm, HostPlatform, Intent, JobModel,
    KeepChoice, KeepProgress, KeepRadius, KeyName, KeysShown, LinkModel, LinkOver, LocationRemedy,
    MapCamera, MapIntent, MapModel, MapPoint, NearbyBridge, NodeCard, NodeMark, NodeUpdate, Notice,
    Numbered, Problem, ReceiverCard, RefreshAge, Remedy, RowCard, RowKind, ScanIntent, ScanModel,
    SelectedCell, SettingsIntent, SettingsModel, ShareTo, ShareWhat, SiteProgress, SiteSummary,
    SkyRow, SourceTotal, Stage, StartLock, StreetsArea, StreetsChoice, StreetsEnd, StreetsFault,
    StreetsHeld, StreetsKeepModel, StreetsOrder, SummaryModel, Temperature, TerritoryModel,
    TerritoryPrefs, TerritoryState, TextLine, Tone, TrailDelta, TrailState, Units, UpdateModel,
    UpdateOffer, UpdateOutcome, UpdateRunning, UploadWhich, Wants,
};

use crate::feeds::{BluetoothFeed, CellFeed, HealthFeed, LocationFeed, WifiFeed};
use crate::radio::Radio;
use crate::runtime::{runtime, spawn};
use crate::settings::Settings;
use crate::temp;
use crate::usb::UsbPorts;

/// What the app is started with.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AppConfig {
    /// Where every capture goes. It is created when the first capture starts.
    pub captures_dir: String,
    /// Where an upload's parts are built, and under `shares/` the CSVs built for a share, each kept at
    /// least a day. SQLite's temporary files go where `SQLITE_TMPDIR` says.
    pub temp_dir: String,
    /// Where the app keeps the files that are not captures: `territories.db`, the WDGWars
    /// territory cache, and under `firmware/` the release images an update downloads. Each is
    /// created when first written.
    pub data_dir: String,
    /// The app's build, recorded as each capture's provenance.
    pub build: HostBuild,
    /// Whether the app runs on a phone or a tablet. The model's lines name it: "this phone", "this
    /// iPhone", "this iPad".
    pub form: HostForm,
    /// The platform the app runs on, for what the model's lines call the phone or tablet and for a
    /// line that describes what one platform does.
    pub platform: HostPlatform,
}

/// The kind of thing the app runs on.
#[uniffi::remote(Enum)]
pub enum HostForm {
    /// A phone.
    Phone,
    /// A tablet: an iPad, or an Android tablet.
    Tablet,
}

/// The platform the app runs on.
#[uniffi::remote(Enum)]
pub enum HostPlatform {
    /// Android.
    Android,
    /// iOS, or iPadOS on an iPad.
    Ios,
}

/// The build a capture records as its provenance.
#[uniffi::remote(Record)]
pub struct HostBuild {
    /// The app's version.
    pub host_version: Option<String>,
    /// The short git hash it was built from.
    pub host_commit: Option<String>,
    /// Its release tag, when it is a tagged build.
    pub release_tag: Option<String>,
}

/// Where a test's uploads go: the base URL of each site's local listener.
#[cfg(feature = "testing")]
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UploadEndpoints {
    pub wdgwars: String,
    pub wigle: String,
}

/// Why the app did not start.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum AppError {
    /// On Android, `SQLITE_TMPDIR` and `TMPDIR` name no directory the app can write.
    #[error("no temporary directory is set")]
    NoTempDir,
}

/// Why [`App::send`] took no intent.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum Rejected {
    /// The app has shut down.
    #[error("the app has shut down")]
    ShutDown,
}

impl From<wartui_mobile::Rejected> for Rejected {
    fn from(rejected: wartui_mobile::Rejected) -> Self {
        match rejected {
            wartui_mobile::Rejected::ShutDown => Self::ShutDown,
        }
    }
}

/// One model, numbered.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AppModelNumbered {
    /// Its place in the app's models, the first 1.
    pub seq: u64,
    pub value: AppModel,
}

impl From<Numbered<AppModel>> for AppModelNumbered {
    fn from(numbered: Numbered<AppModel>) -> Self {
        let Numbered { seq, value } = numbered;
        Self { seq, value }
    }
}

/// The running app. `WartuiApp` in Kotlin and Swift.
#[derive(Debug, uniffi::Object)]
#[uniffi(name = "WartuiApp")]
pub struct App {
    app: Arc<wartui_mobile::App>,
}

#[uniffi::export(name = "WartuiApp")]
impl App {
    /// Start the app, with nothing open. `radio` is `None` where the phone has no Bluetooth, and
    /// `location` and `health` where it gives neither. `usb` is the phone's USB port, which
    /// `ConnectUsb` opens, or `None` where the app offers none. `wifi` is the phone's Wi-Fi
    /// scanner, a source of each capture started with `SettingsIntent.SetPhoneWifi(true)`, or
    /// `None` where the phone gives none. `bluetooth` is its Bluetooth scanner, on the same terms
    /// after `SettingsIntent.SetPhoneBluetooth(true)`, in each capture started with Bluetooth.
    /// `cell` is its cellular radio, a source of the cell towers in each capture started after
    /// `SettingsIntent.SetPhoneCell(true)`, with Bluetooth or without.
    ///
    /// # Errors
    /// [`AppError::NoTempDir`] on Android when no temporary directory is set.
    #[uniffi::constructor(default(usb = None, wifi = None, bluetooth = None, cell = None))]
    // Each is a thing the phone gives or lacks, and Kotlin and Swift name each at the call.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        config: AppConfig,
        radio: Option<Arc<Radio>>,
        settings: Arc<Settings>,
        location: Option<Arc<LocationFeed>>,
        health: Option<Arc<HealthFeed>>,
        usb: Option<Arc<UsbPorts>>,
        wifi: Option<Arc<WifiFeed>>,
        bluetooth: Option<Arc<BluetoothFeed>>,
        cell: Option<Arc<CellFeed>>,
    ) -> Result<Arc<Self>, AppError> {
        let ends = Ends { endpoints: Endpoints::live(), releases: Releases::live() };
        let phone = Phone { radio, usb, location, health, wifi, bluetooth, cell };
        starting(config, phone, &settings, ends)
    }

    /// Queue `intent`, and return at once.
    ///
    /// # Errors
    /// [`Rejected::ShutDown`] once [`Self::shutdown`] has been called.
    pub fn send(&self, intent: Intent) -> Result<(), Rejected> {
        Ok(self.app.send(intent)?)
    }

    /// The latest model, at once.
    #[must_use]
    pub fn model(&self) -> AppModelNumbered {
        self.app.model().into()
    }

    /// The newest model past `after` (0 for the first), or `None` once the app has shut down with
    /// none past `after`. The last model, the shut-down one, is handed over first.
    pub async fn next_model(&self, after: u64) -> Option<AppModelNumbered> {
        self.app.next_model(after).await.map(Into::into)
    }

    /// What changed in the Map tab's trail since the caller's last delta, or `None` once the app
    /// has shut down. `epoch`, `after_seq` and `rev` are what the caller holds: the last delta's
    /// `epoch` and `rev`, and the last closed `seq` it holds; 0, 0 and 0 at first. Another epoch
    /// resolves at once with a reset and the whole trail; the current one waits for a change.
    pub async fn next_trail(&self, epoch: u32, after_seq: u32, rev: u64) -> Option<TrailDelta> {
        self.app.next_trail(epoch, after_seq, rev).await
    }

    /// The WDGWars territory overlay's web-mercator tile `z`/`x`/`y`, as a Mapbox Vector Tile. Its
    /// layer `cells` holds the held cells, each with its gang's `color` as `#rrggbb`, and `grid`
    /// the gray grid over what is stored, for `z` from `TerritoryModel.draw_zoom` to
    /// `tile_max_zoom`.
    ///
    /// It blocks on the read: call it on the map's own worker threads, several at once, never on
    /// the main thread. Empty when there is nothing to draw there, the overlay off included.
    /// `None` when the read failed: call it once more, then answer the map with an error, since
    /// MapLibre does not ask again for a failed tile while it stays in view. Ask again for every
    /// tile when the model's territory revision moves, or its state leaves `Off`.
    #[must_use]
    pub fn territory_tile(&self, z: u8, x: u32, y: u32) -> Option<Vec<u8>> {
        self.app.territory_tile(z, x, y)
    }

    /// Stop any capture, committing its last batch, close the link, publish the shut-down model
    /// and end the models.
    pub async fn shutdown(&self) {
        let app = Arc::clone(&self.app);
        if let Err(error) = spawn(async move { app.shutdown().await }).await {
            tracing::error!(%error, "the app's shutdown panicked");
        }
    }
}

#[cfg(feature = "testing")]
#[uniffi::export(name = "WartuiApp")]
impl App {
    /// [`Self::start`], with uploads sent to `endpoints` and releases fetched from
    /// `releases_base`, for a test's local listeners. The WDGWars endpoint serves the map's
    /// territories too.
    ///
    /// # Errors
    /// As [`Self::start`].
    #[uniffi::constructor]
    pub fn start_with_endpoints(
        config: AppConfig,
        radio: Option<Arc<Radio>>,
        settings: Arc<Settings>,
        location: Option<Arc<LocationFeed>>,
        health: Option<Arc<HealthFeed>>,
        endpoints: UploadEndpoints,
        releases_base: String,
    ) -> Result<Arc<Self>, AppError> {
        let UploadEndpoints { wdgwars, wigle } = endpoints;
        let ends = Ends {
            endpoints: Endpoints { wdgwars, wigle },
            releases: Releases { base: releases_base },
        };
        let phone =
            Phone { radio, usb: None, location, health, wifi: None, bluetooth: None, cell: None };
        starting(config, phone, &settings, ends)
    }

    /// [`Self::start_with_endpoints`] with no radio, where `Simulate` opens a fleet a minor version
    /// behind this build's nodes, so UPDATE offers to update them from `releases_base`.
    ///
    /// # Errors
    /// As [`Self::start`].
    #[uniffi::constructor]
    pub fn start_with_fleet_behind(
        config: AppConfig,
        location: Option<Arc<LocationFeed>>,
        settings: Arc<Settings>,
        endpoints: UploadEndpoints,
        releases_base: String,
    ) -> Result<Arc<Self>, AppError> {
        let UploadEndpoints { wdgwars, wigle } = endpoints;
        let ends = Ends {
            endpoints: Endpoints { wdgwars, wigle },
            releases: Releases { base: releases_base },
        };
        Self::simulating(config, location, &settings, ends, |nodes| {
            SimTransport::new(crate::testing::behind(nodes)).start()
        })
    }
}

#[cfg(feature = "testing")]
impl App {
    /// [`Self::start`] with no radio and the settings saved nowhere, `Simulate` opening what
    /// `simulator` returns and releases fetched from `releases_base`: a Rust test's seam, for a
    /// simulated fleet it configures. Not exported.
    ///
    /// Called inside a tokio runtime, it starts the core there rather than on the library's, so
    /// a test can pause the clock its tasks wait on.
    ///
    /// # Errors
    /// As [`Self::start`].
    pub fn start_with_simulator(
        config: AppConfig,
        location: Option<Arc<LocationFeed>>,
        releases_base: String,
        simulator: impl Fn(u8) -> Result<wartui_bridge::LinkHandle, wartui_bridge::TransportError>
        + Send
        + Sync
        + 'static,
    ) -> Result<Arc<Self>, AppError> {
        let ends =
            Ends { endpoints: Endpoints::live(), releases: Releases { base: releases_base } };
        Self::simulating(config, location, &Settings::unsaved(), ends, simulator)
    }

    /// The app core over `simulator`, on the caller's tokio runtime when there is one.
    fn simulating(
        config: AppConfig,
        location: Option<Arc<LocationFeed>>,
        settings: &Settings,
        ends: Ends,
        simulator: impl Fn(u8) -> Result<wartui_bridge::LinkHandle, wartui_bridge::TransportError>
        + Send
        + Sync
        + 'static,
    ) -> Result<Arc<Self>, AppError> {
        let phone = Phone {
            radio: None,
            usb: None,
            location,
            health: None,
            wifi: None,
            bluetooth: None,
            cell: None,
        };
        let deps = deps(config, phone, settings, ends)?;
        // The app core spawns its tasks here.
        let handle =
            tokio::runtime::Handle::try_current().unwrap_or_else(|_| runtime().handle().clone());
        let _inside = handle.enter();
        let app = wartui_mobile::App::start_with_simulator(deps, simulator);
        Ok(Arc::new(Self { app: Arc::new(app) }))
    }
}

/// Where the app reaches the sites: each upload site, and the releases UPDATE fetches from.
struct Ends {
    endpoints: Endpoints,
    releases: Releases,
}

/// What the phone gives the app core, each `None` where it gives none.
struct Phone {
    radio: Option<Arc<Radio>>,
    usb: Option<Arc<UsbPorts>>,
    location: Option<Arc<LocationFeed>>,
    health: Option<Arc<HealthFeed>>,
    wifi: Option<Arc<WifiFeed>>,
    bluetooth: Option<Arc<BluetoothFeed>>,
    cell: Option<Arc<CellFeed>>,
}

/// Start the app core on the library's runtime, reaching the sites at `ends`.
fn starting(
    config: AppConfig,
    phone: Phone,
    settings: &Settings,
    ends: Ends,
) -> Result<Arc<App>, AppError> {
    let deps = deps(config, phone, settings, ends)?;
    // The app core spawns its tasks here.
    let _inside = runtime().enter();
    Ok(Arc::new(App { app: Arc::new(wartui_mobile::App::start(deps)) }))
}

/// What the app core is given, reaching the sites at `ends`.
fn deps(
    config: AppConfig,
    phone: Phone,
    settings: &Settings,
    ends: Ends,
) -> Result<Deps, AppError> {
    if cfg!(target_os = "android") && temp::found().is_none() {
        return Err(AppError::NoTempDir);
    }
    let AppConfig { captures_dir, temp_dir, data_dir, build, form, platform } = config;
    let Ends { endpoints, releases } = ends;
    let Phone { radio, usb, location, health, wifi, bluetooth, cell } = phone;
    let health = health.map(|feed| {
        let read: Arc<dyn Fn() -> Health + Send + Sync> = Arc::new(move || feed.latest());
        read
    });
    Ok(Deps {
        picker: radio.as_ref().and_then(|radio| radio.picker()),
        radio: radio.map(|radio| radio as Arc<dyn pipe::Radio>),
        ports: usb.map(|usb| usb as Arc<dyn pipe::Ports>),
        settings: settings.app(),
        location: location.map(|feed| feed.feed()),
        wifi: wifi.map(|feed| feed.wifi()),
        bluetooth: bluetooth.map(|feed| feed.bluetooth()),
        cell: cell.map(|feed| feed.cell()),
        health,
        space: Arc::new(|capture| Box::new(DiskSpace::holding(capture))),
        dirs: Dirs {
            captures: PathBuf::from(captures_dir),
            temp: PathBuf::from(temp_dir),
            data: PathBuf::from(data_dir),
        },
        build,
        host: Host { form, platform },
        endpoints,
        releases,
    })
}

// The whole app.

/// Everything a phone draws, as of one change.
#[uniffi::remote(Record)]
pub struct AppModel {
    /// Where the flow is.
    pub stage: Stage,
    /// What the phone's adapters keep running.
    pub wants: Wants,
    /// The link, for a header line.
    pub link: LinkModel,
    /// The latest thing the operator should be told once. It clears itself.
    pub notice: Option<Notice>,
    /// The Device tab.
    pub device: DeviceModel,
    /// The Scan tab.
    pub scan: ScanModel,
    /// The Map tab.
    pub map: MapModel,
    /// The Captures tab.
    pub captures: CapturesModel,
    /// The Settings tab.
    pub settings: SettingsModel,
}

/// Where the flow is.
#[uniffi::remote(Enum)]
pub enum Stage {
    /// No link is open, and no capture runs. The Scan tab can start a capture from the phone's own
    /// radios here (`ScanModel.start_lock`).
    NoBridge,
    /// A link is open, and the bridge has not announced itself.
    Connecting,
    /// A watch shows the bridge and its nodes, and no capture runs.
    Idle,
    /// A capture runs, holding its scan for a fix. From here to `Summary`, `LinkModel.kind` is
    /// `None` when the capture has no device.
    WaitingForFix,
    /// A capture runs.
    Scanning,
    /// The capture is stopping and committing its last batch.
    Stopping,
    /// The stopped capture's report: over a watch again, or over nothing when the capture had no
    /// device, where every device intent acts as at `NoBridge`.
    Summary,
    /// An update downloads its images, then runs over the link the watch held.
    Updating,
}

/// What the phone keeps running for the app.
#[uniffi::remote(Record)]
pub struct Wants {
    /// The location adapter feeds fixes: from `Idle` on, so a fix is held when Start is tapped,
    /// at `NoBridge` while a capture with no device could start, and in every stage while the map
    /// is visible. An update places nothing, so it wants a fix only for the map.
    pub location: bool,
    /// The foreground service holds the app alive: from `WaitingForFix` to `Stopping`, and while
    /// an update runs.
    pub keep_alive: bool,
}

/// The link, typed, for a header line and for anything that acts on its edges.
#[uniffi::remote(Record)]
pub struct LinkModel {
    /// What reaches the bridge, or `None` with no bridge, a capture running or not.
    pub kind: Option<LinkOver>,
    /// The bridge has announced itself and the link is up.
    pub up: bool,
    /// The header's line.
    pub line: TextLine,
}

/// What reaches the bridge.
#[uniffi::remote(Enum)]
pub enum LinkOver {
    /// The bridge's C6, over Bluetooth.
    Bluetooth,
    /// The bridge's CH343, over USB.
    Usb,
    /// The simulator, whose captures are test data.
    Simulated,
}

/// Something the operator is told once. Each one said is numbered anew, so a phone that hid a
/// notice shows the same words said again.
#[uniffi::remote(Record)]
pub struct Notice {
    /// Its number: one more than the last notice's. The first is 1.
    pub id: u64,
    /// What it says.
    pub line: TextLine,
}

/// A line of text and how it reads.
#[uniffi::remote(Record)]
pub struct TextLine {
    /// The words.
    pub text: String,
    /// How a phone colors them.
    pub tone: Tone,
}

/// How a line reads.
#[uniffi::remote(Enum)]
pub enum Tone {
    /// Ordinary text.
    Text,
    /// Secondary detail.
    Hint,
    /// Done as asked, or healthy.
    Ok,
    /// Not done, and nothing broke.
    Warning,
    /// Something failed.
    Fault,
}

/// Something the operator asked for. `WartuiIntent` in Kotlin and Swift.
#[uniffi::remote(Enum)]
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

// The Device tab.

/// What the Device tab shows.
#[uniffi::remote(Record)]
pub struct DeviceModel {
    /// Finding and connecting a device.
    pub connect: ConnectModel,
    /// The device, from `Idle` on.
    pub bridge: Option<BridgeCard>,
    /// The carrier's slots: 6, 10 or 14, and 0 with no carrier.
    pub slots: u8,
    /// The nodes present, by slot.
    pub nodes: Vec<NodeCard>,
    /// The nodes by status: `12 ok, 1 stale`, `no nodes`.
    pub nodes_line: TextLine,
    /// The device's GPS receiver, only while it talks.
    pub receiver: Option<ReceiverCard>,
    /// Every fault, most urgent first, except why the link is down, which the header's line says.
    pub faults: Vec<TextLine>,
    /// What the operator should know that is no fault, except what the header's line says.
    pub notes: Vec<TextLine>,
    /// What `Disconnect` ends while a capture runs: `stop the capture and disconnect?`.
    pub disconnect_confirm: Option<TextLine>,
    /// UPDATE: what it offers, the update running, and how the last one ended.
    pub update: UpdateModel,
}

/// UPDATE, as the Device tab shows it.
#[uniffi::remote(Record)]
pub struct UpdateModel {
    /// What UPDATE would bring up to date, and why it is locked when it is. `None` with nothing
    /// behind or no device held.
    pub offer: Option<UpdateOffer>,
    /// The update running, while one runs.
    pub running: Option<UpdateRunning>,
    /// How the last update ended, until `DismissUpdate` or the next `Update`.
    pub outcome: Option<UpdateOutcome>,
}

/// What UPDATE offers, as the confirm shows it.
#[uniffi::remote(Record)]
pub struct UpdateOffer {
    /// One line a step: `7 nodes 0.1.0 -> 0.2.0`.
    pub lines: Vec<TextLine>,
    /// What the confirm warns of.
    pub warning: TextLine,
    /// Why UPDATE is locked, when it is: `a capture runs`, `this build names no release`.
    pub lock: Option<TextLine>,
}

/// The update running.
#[uniffi::remote(Record)]
pub struct UpdateRunning {
    /// The step under way: `downloading the release`, `updating 7 nodes`.
    pub step: TextLine,
    /// A line for each node heard, by slot.
    pub nodes: Vec<NodeUpdate>,
    /// Why STOP is locked, when it is. `None` while every step takes a stop.
    pub stop_lock: Option<TextLine>,
    /// The device's line, labeled `device`, once its step starts.
    pub device: Option<NodeUpdate>,
    /// The notification's line under the step. In the device step the device's line
    /// (`0.6.0 -> 0.7.0  41%`); in the nodes step how many of the chosen nodes are done and the
    /// lowest percent still being sent (`2 of 7 done, 41%`), or the count alone once no node is
    /// being sent anything (`2 of 7 done`). `None` in a step whose title says it all: downloading,
    /// reconnecting, listening. A `String`, as `ScanModel.notice_position` is: a notification has
    /// no tone.
    pub notice_line: Option<String>,
}

/// A node's line while an update runs.
#[uniffi::remote(Record)]
pub struct NodeUpdate {
    /// `N2`, or the end of its address when it was heard in no slot.
    pub label: String,
    /// `0.1.0 -> 0.2.0  41%`, `0.2.0  skipped: already 0.2.0`.
    pub line: TextLine,
    /// How much of the firmware it holds, while it is sent.
    pub percent: Option<u8>,
}

/// How an update ended.
#[uniffi::remote(Record)]
pub struct UpdateOutcome {
    /// What happened: `7 nodes updated`, `could not download the release: …`.
    pub line: TextLine,
    /// A line for each node that did not update, or did and has its radio off:
    /// `N9  failed: no answer`.
    pub failed: Vec<TextLine>,
    /// How the device's step ended, when it ran: `device 3.1.2, confirmed`, or why it failed.
    pub device: Option<TextLine>,
}

/// Finding and connecting a device.
#[uniffi::remote(Record)]
pub struct ConnectModel {
    /// A survey is running, or the platform's device picker is on screen.
    pub searching: bool,
    /// A survey or a pick has finished since the app started.
    pub searched: bool,
    /// The devices the last survey found, by key: heard, or listed by the phone. Beside a location
    /// `problem` they are only listed, and may not be near. Where the platform has a device picker,
    /// the devices the phone has paired, which may not be near either: filled with no search, at a
    /// start that connects nothing, as a pick closes, and each time a connect or a link ends.
    pub nearby: Vec<NearbyBridge>,
    /// The connect's steps, newest last: `connecting to 96:C4`.
    pub progress: Vec<TextLine>,
    /// Why the last connect or survey failed, until the next cause, `FindBridges`, `Connect` or
    /// `ConnectUsb`.
    pub problem: Option<Problem>,
    /// Seconds until a scan start would not be held, while one would be: the buttons lock.
    pub retry_in_s: Option<u32>,
    /// What to do about a device the platform's picker does not list, to show beside FIND DEVICES
    /// at all times. `None` where the app surveys.
    #[uniffi(default = None)]
    pub find_hint: Option<TextLine>,
}

/// A device a survey found.
#[uniffi::remote(Record)]
pub struct NearbyBridge {
    /// What the picker shows: `wartui 96:C4`.
    pub name: String,
    /// Its two advertised octets, `96:C4`, which `Connect` takes.
    pub key: String,
    /// The device the settings remember.
    pub remembered: bool,
}

/// Why a connect or a survey failed, and what the phone can offer.
#[uniffi::remote(Record)]
pub struct Problem {
    /// The headline: `the device refused this phone`.
    pub line: TextLine,
    /// The rest, one idea per line.
    pub detail: Vec<TextLine>,
    /// What the phone can offer.
    pub remedy: Remedy,
    /// The `NearbyBridge.key` it was connecting to, if one.
    pub bridge: Option<String>,
    /// The link a connect was on, which a retry opens again, or `None` for a survey.
    pub over: Option<LinkOver>,
}

/// What the phone can offer for a `Problem`: what to do, never an Android screen, so iOS reads
/// the same values.
#[uniffi::remote(Enum)]
pub enum Remedy {
    /// Nothing to tap: it comes right on its own, or cannot be fixed from the phone.
    Wait,
    /// Turn the phone's Bluetooth on.
    TurnBluetoothOn,
    /// Grant the app's Bluetooth permission.
    GrantBluetooth,
    /// Allow the app precise location, which the phone's search for the device needs.
    GrantLocation,
    /// Turn the phone's location on, which its search for the device needs.
    TurnLocationOn,
    /// Try again.
    Retry,
    /// Accept the phone's pairing request.
    AcceptPairing,
    /// Power-cycle the device, and connect inside its pairing window.
    PowerCycleBridge,
    /// Forget the device in the phone's Bluetooth settings, then pair again.
    ForgetInSystemSettings,
    /// Update the device's firmware.
    UpdateBridge,
    /// Update the app.
    UpdateApp,
}

/// The device, once it has announced itself.
#[uniffi::remote(Record)]
pub struct BridgeCard {
    /// `device 96:C4`: the last two octets only.
    pub name: TextLine,
    /// `bluetooth, MTU 182`, or `MTU 182` on iOS, or `reconnecting` with the link down. `link down`
    /// once only the operator can bring it back.
    pub link: TextLine,
    /// `firmware 0.7.0`.
    pub firmware: TextLine,
    /// `up 2 h 14 min`.
    pub uptime: TextLine,
    /// The P4's die: `47 °C`.
    pub temperature: Option<TextLine>,
    /// The lid fan: `fan 60%, 3,200 rpm`.
    pub fan: Option<TextLine>,
    /// The SD card: `SD 29.7 GB, 29.6 GB free`.
    pub sd: Option<TextLine>,
    /// The bonds the device holds, of the most it keeps: `2 of 4 pairings used`. A new one past the
    /// most evicts the oldest. `pairings unknown` before the first status or with the link down.
    pub bonds: TextLine,
    /// Whether a phone that holds no bond may pair, counted down each second.
    pub pairing: PairingShown,
    /// Why `OpenPairing` is locked, when it is: `link down`, `an update is running`, `open until a
    /// phone or computer pairs`.
    pub pairing_lock: Option<TextLine>,
    /// Whether the phone may open the pairing window: only over USB or the simulator. Over
    /// Bluetooth the phone holds the device's one connection, and the device advertises to nobody
    /// else while it does, so the window would let nobody in.
    pub pairing_offered: bool,
    /// Why `ForgetPairings` is locked, when it is: `connect a device first`, `the device has not
    /// answered yet`, `an update is running`, `a scan is running`, `link down`. `None` only at
    /// `Idle` or `Summary` with the link up.
    pub forget_lock: Option<TextLine>,
    /// FORGET ALL PAIRINGS' confirm: the question, then what follows over the link held. Over
    /// Bluetooth the device ends this phone's link, and the phone must forget the device to pair
    /// again, or on iOS pick it again.
    pub forget_confirm: Vec<TextLine>,
}

/// A node.
#[uniffi::remote(Record)]
pub struct NodeCard {
    /// The link's slot byte, which `PowerCycle` takes.
    pub slot: u8,
    /// Its place on the board, from 0: the silk number less one.
    pub tile: u8,
    /// `N4`.
    pub label: String,
    /// `alive`, `stale`, toned by severity.
    pub status: TextLine,
    /// `57:84`.
    pub tail: String,
    /// `v0.1.0`, or `v0.1.0 -> v0.2.0` when it needs an update.
    pub firmware: TextLine,
    /// Its channels, `1-11,36-48`, or `bluetooth`, `idle`, `unassigned`.
    pub share: TextLine,
    /// Sightings it reported.
    pub sightings: u64,
    /// Its sighting batches lost on the way.
    pub batches_lost: u64,
    /// Its die: `52 °C`, `71 °C, hot`.
    pub temperature: Option<TextLine>,
    /// `supply dropped`.
    pub supply: Option<TextLine>,
    /// Why `PowerCycle` is locked: `link down`, `no node slots`. `None` when it is not.
    pub power_cycle_lock: Option<TextLine>,
}

/// The device's GPS receiver, while it talks.
#[uniffi::remote(Record)]
pub struct ReceiverCard {
    /// What its sentences say of its fix: `3D fix (DGPS)`.
    pub status: TextLine,
    /// `9 satellites used`, `12:34:56 UTC`, `altitude 41 m`, `speed 12 km/h`: one line each.
    pub solution: Vec<TextLine>,
    /// Every satellite in view, while `ShowSky(true)`.
    pub sky: Vec<SkyRow>,
}

/// A satellite in view.
#[uniffi::remote(Record)]
pub struct SkyRow {
    /// `GPS`, `Galileo`.
    pub system: String,
    /// Its PRN in that system.
    pub prn: u16,
    /// Signal to noise in dB-Hz, `None` when not tracked.
    pub snr: Option<u8>,
    /// The solution uses it.
    pub used: bool,
}

/// What the Device tab asks for.
#[uniffi::remote(Enum)]
pub enum DeviceIntent {
    /// Survey for the devices nearby, filling the picker, or show the platform's own device picker
    /// and connect the one picked.
    FindBridges,
    /// Open the Bluetooth link to `bridge`, a `NearbyBridge.key` (`96:C4`), or with `None`, to
    /// the device remembered, else the only one nearby. Where the platform has a device picker,
    /// it picks the device where none is remembered, and picks it again once its pairing is gone.
    Connect { bridge: Option<String> },
    /// Open the USB link to the device on the phone's port, which the phone has offered through
    /// `UsbPorts.attach`. With none there it changes nothing, and a notice says so.
    ConnectUsb,
    /// Stop any capture, close the link and go back to no device.
    Disconnect,
    /// Open the simulator with `nodes` nodes. Its captures are test data.
    Simulate { nodes: u8 },
    /// Open the device's pairing window, so another phone or host can pair.
    OpenPairing,
    /// Forget every pairing the device keeps: every phone and computer paired with it must pair
    /// again.
    ForgetPairings,
    /// Switch the node in `slot`, a `NodeCard.slot`, off and on.
    PowerCycle { slot: u8 },
    /// The receiver's sky is on screen, or not.
    ShowSky(bool),
    /// Bring every node behind to this app's release, as `UpdateModel.offer` offers it. A locked
    /// or absent offer refuses it, with the lock's reason.
    Update,
    /// Stop the update running. Every node keeps a firmware that runs.
    StopUpdate,
    /// Put the last update's outcome away.
    DismissUpdate,
}

// The Scan tab.

/// What the Scan tab shows.
#[uniffi::remote(Record)]
pub struct ScanModel {
    /// The one line on top: `idle - 13 of 14 nodes ready`, `scan wifi + bt`.
    pub headline: TextLine,
    /// Where rows are placed: `pos (phone) ±4 m`, `pos (device), 9 sats`, `pos none`.
    pub position: TextLine,
    /// `position` as the capture's notification words it: `pos ±4 m`, `pos fix` for the phone's
    /// fix, which the phone's own notification need not name, and else `position`'s text.
    pub notice_position: String,
    /// The capture was started with Bluetooth, so its Bluetooth figures are shown, a zero included.
    /// It holds for the run, whoever scans the Bluetooth, and is `false` with no capture running.
    pub scans_bluetooth: bool,
    /// Seconds since the capture started, while one runs.
    pub elapsed_s: Option<u64>,
    /// Distinct Wi-Fi access points, estimated. The phone draws the `~`.
    pub unique_wifi: u64,
    /// Distinct Wi-Fi access points per band, estimated; an AP heard on several bands counts in
    /// each. The phone draws the `~`.
    pub unique_wifi_by_band: WifiBandTotals,
    /// Distinct Bluetooth advertisers, estimated.
    pub unique_bluetooth: u64,
    /// Wi-Fi sightings recorded.
    pub wifi_sightings: u64,
    /// Bluetooth sightings recorded.
    pub bluetooth_sightings: u64,
    /// The cell towers heard, zeros included. `None` when the run has no cell source.
    #[uniffi(default = None)]
    pub cells: Option<CellTotals>,
    /// Wi-Fi sightings per channel of the bridge's pool, in scan-table order.
    pub chart: Vec<ChannelBar>,
    /// Nodes alive and holding to the plan.
    pub nodes_ok: u32,
    /// Nodes heard.
    pub nodes_total: u32,
    /// `13 of 14 ok   N4 stale`. `None` with no device, which has no nodes to count: draw no node
    /// count then, `nodes_ok` and `nodes_total` included.
    pub nodes_line: Option<TextLine>,
    /// The carrier's slots: 6, 10 or 14, and 0 with no carrier or no device.
    #[uniffi(default = 0)]
    pub slots: u8,
    /// A mark per node present, in the view's order: `nodes_total` of them, `nodes_ok` of them
    /// toned `Ok`. A slot with no mark is an empty place. Empty with no device.
    #[uniffi(default)]
    pub nodes: Vec<NodeMark>,
    /// That only this phone's radios scan, before a capture with no device could start and for as
    /// long as one runs: `no device connected: this phone's radios only`. `None` with a device, and
    /// when no such capture could start.
    pub no_device: Option<TextLine>,
    /// Every fault, most urgent first, except why the link is down, which the header's line says.
    pub faults: Vec<TextLine>,
    /// What the operator should know that is no fault, in the view's order, except what the
    /// header's line says.
    pub notes: Vec<TextLine>,
    /// Each receiver on the phone beside the nodes, in the view's order: `phone Wi-Fi 1,204`, or
    /// why it records nothing. Empty when only the nodes scan.
    pub sources: Vec<TextLine>,
    /// The wait for a fix, while the capture holds its scan for one.
    pub fix_wait: Option<FixWaitModel>,
    /// The stopped capture, in `Summary`.
    pub summary: Option<SummaryModel>,
    /// Why each scan type's Start is locked, when it is.
    pub start_lock: StartLock,
    /// What the phone can offer when its location feed is lost.
    pub location_remedy: Option<LocationRemedy>,
}

/// A node on the Scan tab: where it sits and how it is doing, for a pip.
#[uniffi::remote(Record)]
pub struct NodeMark {
    /// Its place on the board, from 0: the silk number less one.
    pub tile: u8,
    /// `N4`.
    pub label: String,
    /// How it is doing, by the rule `nodes_line` counts by: `Ok` when it is counted in `nodes_ok`,
    /// a hot die or a supply drop included, and `Hint` when it is not counted yet and needs
    /// nothing.
    pub tone: Tone,
}

/// Why each scan type's Start is locked, `None` where a capture could start. With no device the
/// two can differ, and each names the Settings switches that unlock it.
#[uniffi::remote(Record)]
pub struct StartLock {
    /// A Wi-Fi scan's Start.
    pub wifi: Option<TextLine>,
    /// A Wi-Fi and Bluetooth scan's Start.
    pub wifi_bluetooth: Option<TextLine>,
}

/// The capture's wait for a fix.
#[uniffi::remote(Record)]
pub struct FixWaitModel {
    /// What it waits on.
    pub line: TextLine,
    /// Seconds waited.
    pub waited_s: u64,
}

/// A stopped capture.
#[uniffi::remote(Record)]
pub struct SummaryModel {
    /// The capture file's name, in the captures directory.
    pub file: String,
    /// Rows written.
    pub written: u64,
    /// Rows lost, whether to a full write queue or a failed write.
    pub dropped: u64,
    /// Why the capture stopped itself, `None` when the operator stopped it.
    pub reason: Option<TextLine>,
    /// Whole seconds the capture ran.
    pub elapsed_s: u64,
    /// Distinct Wi-Fi access points, estimated. The phone draws the `~`.
    pub unique_wifi: u64,
    /// Distinct Wi-Fi access points per band, estimated; an AP heard on several bands counts in
    /// each. The phone draws the `~`.
    pub unique_wifi_by_band: WifiBandTotals,
    /// Wi-Fi sightings recorded.
    pub wifi_sightings: u64,
    /// What it heard over Bluetooth, zeros included. `None` when it was started on Wi-Fi alone.
    pub bluetooth: Option<BluetoothTotals>,
    /// The cell towers heard, zeros included. `None` when it ran with no cell source.
    #[uniffi(default = None)]
    pub cells: Option<CellTotals>,
    /// Each receiver on the phone beside the nodes, in the view's order. Empty when only the nodes
    /// scanned.
    pub sources: Vec<SourceTotal>,
}

/// What a stopped capture heard over Bluetooth.
#[uniffi::remote(Record)]
pub struct BluetoothTotals {
    /// Distinct Bluetooth advertisers, estimated. The phone draws the `~`.
    pub unique: u64,
    /// Bluetooth sightings recorded.
    pub sightings: u64,
}

/// What a capture's cell source heard.
#[uniffi::remote(Record)]
pub struct CellTotals {
    /// Distinct cells, estimated. The phone draws the `~`.
    pub unique: u64,
    /// Cell sightings recorded.
    pub sightings: u64,
}

/// What a receiver on the phone recorded in a stopped capture.
#[uniffi::remote(Record)]
pub struct SourceTotal {
    /// The receiver: `phone Wi-Fi`.
    pub name: String,
    /// What it recorded, and why no more when it was kept from scanning: `1,204 sightings`,
    /// `0 sightings, not allowed`.
    pub line: TextLine,
}

/// What a phone can offer the operator when its location feed is lost.
#[uniffi::remote(Enum)]
pub enum LocationRemedy {
    /// Ask for the location permission again: it was refused.
    Grant,
    /// Ask for precise location: only approximate was allowed.
    Precise,
    /// Open the settings that turn location on: it is off.
    TurnOn,
}

/// What the Scan tab asks for.
#[uniffi::remote(Enum)]
pub enum ScanIntent {
    /// Start a capture, scanning Bluetooth beside Wi-Fi when `bluetooth`. `utc_offset_s` is the
    /// phone's offset from UTC in seconds, which names the capture for its local second.
    Start { bluetooth: bool, utc_offset_s: i32 },
    /// Start the scan without waiting for a fix.
    StartWithoutFix,
    /// Stop the capture.
    Stop,
    /// Put the summary away.
    DismissSummary,
}

// The Map tab.

/// What the Map tab shows.
#[uniffi::remote(Record)]
pub struct MapModel {
    /// The trail this model describes: `TrailDelta.epoch`.
    pub epoch: u32,
    /// The file name of the capture shown, or `None` when the map shows only `here`.
    pub capture: Option<String>,
    /// `running`, or when the capture started: `2026-12-06 09:14`.
    pub title: Option<TextLine>,
    /// The capture shown is not the running one, so `MapIntent.Show` with `None` would change the
    /// map; false when no capture is shown.
    pub pinned: bool,
    /// The position now.
    pub here: Option<Here>,
    /// Distinct Wi-Fi networks the trail has placed, estimated. The phone draws the `~`.
    pub total_aps: u64,
    /// Five steps, `Zero` first.
    pub legend: Vec<HeatStep>,
    /// Where the trail stands.
    pub state: TrailState,
    /// The WDGWars territory overlay.
    pub territory: TerritoryModel,
    /// Keeping the streets for offline use.
    pub streets: StreetsKeepModel,
}

/// Where the phone is.
#[uniffi::remote(Record)]
pub struct Here {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lon: f64,
    /// The fix's reported horizontal accuracy, in meters, when its source gives one.
    pub accuracy_m: Option<f64>,
}

/// One step of the heat legend.
#[uniffi::remote(Record)]
pub struct HeatStep {
    /// The bucket.
    pub heat: Heat,
    /// The networks a segment heard to fall in it: `1-9`, `80+`.
    pub label: String,
}

/// Where the trail shown stands.
#[uniffi::remote(Enum)]
pub enum TrailState {
    /// No capture is shown: the map shows only `here`.
    Position,
    /// The capture shown has nothing to draw, and why.
    Empty(EmptyWhy),
    /// The capture's first read has not ended, or the map has not been visible since it was shown.
    Loading,
    /// The running capture, positioned or not yet.
    Live,
    /// A finished capture with a positioned Wi-Fi row.
    Saved,
}

/// Why the capture shown has no trail.
#[uniffi::remote(Enum)]
pub enum EmptyWhy {
    /// The saved capture has no positioned Wi-Fi row. The trail skips Bluetooth.
    NoPositionedRow,
    /// The capture could not be opened: another build's schema, or a damaged file.
    Unreadable,
}

/// What the Map tab asks for.
#[uniffi::remote(Enum)]
pub enum MapIntent {
    /// The map is on screen, or not. The trail is read, and territories asked for, only while it
    /// is.
    Visible(bool),
    /// The save-for-offline box is on screen, or not. The core wants the phone's location while it
    /// is, so REFRESH has a position to center on.
    KeepShown(bool),
    /// Show the capture with this file name, or with `None` return to the live map: the running
    /// capture, or no capture when none runs.
    Show { capture: Option<String> },
    /// The territory overlay's preferences, which the phone keeps: sent at start and on each
    /// change.
    Territories(TerritoryPrefs),
    /// The camera came to rest.
    Camera(MapCamera),
    /// End a running territory fetch.
    CancelTerritories,
    /// The operator tapped the map here: select the held cell there, or clear the selection.
    Tap(MapPoint),
    /// SAVE FOR OFFLINE: fetch the territories within this radius of the phone's position, the
    /// model's `here`, whatever the map shows.
    KeepOffline(KeepRadius),
    /// End SAVE FOR OFFLINE. What it stored stays.
    CancelKeepOffline,
    /// The switch for the streets on the map: sent at start and on each change. Off ends a streets
    /// keep.
    Streets(bool),
    /// Keep the streets within this radius of the phone's position, the model's `here`, for
    /// offline use. The model's `streets.order` then says what to download.
    KeepStreets(KeepRadius),
    /// End keeping the streets: the order leaves the model. Stop its download.
    CancelKeepStreets,
    /// The streets' keep is on screen, or not. The core wants the phone's location while it is.
    StreetsKeepShown(bool),
    /// The download of order `id` has kept `tiles` tiles and `bytes` bytes.
    StreetsProgress { id: u64, tiles: u32, bytes: u64 },
    /// The download of order `id` ended. A cancel is the core's own: never report one.
    StreetsEnded { id: u64, end: StreetsEnd },
    /// Every area the phone holds of the streets kept, a region each, in any order: empty for
    /// none. Sent at start, after each keep's end and after each removal.
    StreetsHeld(Vec<StreetsHeld>),
}

/// Keeping the streets for offline use, as the Map tab shows it.
#[uniffi::remote(Record)]
pub struct StreetsKeepModel {
    /// The three radii, worded in the units set.
    pub radii: Vec<StreetsChoice>,
    /// While a keep waits or runs: the tiles kept of those planned, worded `waiting for a
    /// position`, with why the phone gives none, `starting` or `1,200 of 2,475 tiles, 18.3 MB`.
    /// Offer CANCEL then.
    pub progress: Option<KeepProgress>,
    /// How the last keep ended, until the next starts or the streets are turned off.
    pub told: Option<TextLine>,
    /// The areas the phone holds, together: `3 of 5 offline areas saved, 112.4 MB`. `None`
    /// for none.
    pub total: Option<TextLine>,
    /// Each area the phone holds, newest first, with the id a removal names.
    pub areas: Vec<StreetsArea>,
    /// What a keep around the phone does to the areas: `saving here adds an area`, `saving here
    /// replaces the area saved 3 days ago`, or `5 areas saved; saving here replaces the oldest,
    /// saved 12 days ago`. `None` with no position, or with the streets off.
    pub next: Option<TextLine>,
    /// The download to run, while a keep runs. Its box is never logged.
    pub order: Option<StreetsOrder>,
}

/// One area the phone holds, worded.
#[uniffi::remote(Record)]
pub struct StreetsArea {
    /// The phone's region id: remove that region on the operator's confirm.
    pub id: u64,
    /// `saved 3 days ago, 50 mi, 2,475 tiles to zoom 13, 31.2 MB, here`, or `..., 120 mi away`.
    /// On screen only: it says where the area lies.
    pub line: TextLine,
}

/// One radius to keep the streets within, worded.
#[uniffi::remote(Record)]
pub struct StreetsChoice {
    /// The radius to send back in `MapIntent.KeepStreets`.
    pub radius: KeepRadius,
    /// It, worded in the units set: `50 mi`, `80 km`.
    pub label: String,
    /// What a keep there takes, around the phone now: `to zoom 13, 2,475 tiles, up to 50 MB`.
    pub estimate: String,
}

/// The download to run while a streets keep runs: a box, a zoom range and OpenFreeMap's limits.
/// Never logged.
#[uniffi::remote(Record)]
pub struct StreetsOrder {
    /// Names this keep: report its progress and its end with it.
    pub id: u64,
    /// The keep's center, in degrees: store it with the region, for `StreetsHeld`.
    pub lat: f64,
    /// The keep's center, in degrees: store it with the region, for `StreetsHeld`.
    pub lon: f64,
    /// The keep's radius, in meters: store it with the region, for `StreetsHeld`.
    pub meters: f64,
    /// When the keep started, in Unix seconds: store it with the region, for `StreetsHeld`.
    pub kept_unix: i64,
    /// The region to drop once this keep ends `Kept` or `Capped`, by its id; `None` drops none.
    /// A keep that fails or is canceled drops nothing.
    pub replaces: Option<u64>,
    /// The box's south edge, in degrees.
    pub south: f64,
    /// The box's west edge, in degrees, never east of `east`.
    pub west: f64,
    /// The box's north edge, in degrees.
    pub north: f64,
    /// The box's east edge, in degrees.
    pub east: f64,
    /// The lowest zoom to keep.
    pub min_zoom: u8,
    /// The highest zoom to keep.
    pub top_zoom: u8,
    /// The tiles planned.
    pub tiles: u32,
    /// Stop once this many bytes are kept, and report `Capped`.
    pub max_bytes: u64,
    /// Make at most this many requests at once.
    pub parallel: u32,
}

/// One area the phone holds of the streets kept: a region, with what its order said of it. Never
/// logged.
#[uniffi::remote(Record)]
pub struct StreetsHeld {
    /// The region's id.
    pub id: u64,
    /// The tiles held.
    pub tiles: u32,
    /// The tiles planned. Fewer held means the keep is incomplete.
    pub of: u32,
    /// The highest zoom planned.
    pub top_zoom: u8,
    /// The bytes held.
    pub bytes: u64,
    /// The order's `lat`.
    pub lat: f64,
    /// The order's `lon`.
    pub lon: f64,
    /// The order's `meters`.
    pub meters: f64,
    /// The order's `kept_unix`.
    pub kept_unix: i64,
}

/// How a streets download ended. A cancel is the core's own, so the phone never reports one.
#[uniffi::remote(Enum)]
pub enum StreetsEnd {
    /// Every tile planned is kept.
    Kept,
    /// It stopped at the order's `max_bytes`.
    Capped,
    /// It failed.
    Failed(StreetsFault),
}

/// Why a streets download failed.
#[uniffi::remote(Enum)]
pub enum StreetsFault {
    /// The tiles could not be fetched.
    Network,
    /// The tiles could not be saved on the phone.
    Storage,
}

/// How far around the phone SAVE FOR OFFLINE reaches. The units set decide the distance: miles
/// with feet, kilometers with meters.
#[uniffi::remote(Enum)]
pub enum KeepRadius {
    /// 50 mi, or 80 km.
    Small,
    /// 100 mi, or 160 km.
    Medium,
    /// 250 mi, or 400 km.
    Large,
}

/// One of SAVE FOR OFFLINE's radii, worded.
#[uniffi::remote(Record)]
pub struct KeepChoice {
    /// The radius to send back in `MapIntent.KeepOffline`.
    pub radius: KeepRadius,
    /// It, worded in the units set: `50 mi`, `80 km`.
    pub label: String,
}

/// How far SAVE FOR OFFLINE has come.
#[uniffi::remote(Record)]
pub struct KeepProgress {
    /// The request it is on, from 1; 0 before it has planned.
    pub on: u32,
    /// How many requests it makes; 0 while it waits for a position or a view's fetch, or plans.
    pub of: u32,
    /// It worded: `waiting for a position`, with why the phone gives none, or `starting`, then
    /// `2 of 5`.
    pub line: String,
}

/// The territory overlay's preferences, which the phone keeps and sends.
#[uniffi::remote(Record)]
pub struct TerritoryPrefs {
    /// The overlay is on.
    pub shown: bool,
    /// How old a stored tile may grow before a view asks for it again.
    pub refresh: RefreshAge,
}

/// How old a stored tile may grow before a view asks for it again.
#[uniffi::remote(Enum)]
pub enum RefreshAge {
    /// 30 minutes.
    HalfHour,
    /// One hour.
    OneHour,
    /// Two hours.
    TwoHours,
    /// Three hours, the default.
    ThreeHours,
    /// Six hours.
    SixHours,
    /// Twelve hours.
    TwelveHours,
    /// 24 hours.
    OneDay,
}

/// Where the map's camera rests, sent when it comes to rest. Never logged.
#[uniffi::remote(Record)]
pub struct MapCamera {
    /// The view's south edge, in degrees.
    pub south: f64,
    /// The view's west edge, in degrees: east of `east` when the view crosses the antimeridian.
    pub west: f64,
    /// The view's north edge, in degrees.
    pub north: f64,
    /// The view's east edge, in degrees.
    pub east: f64,
    /// The map's zoom.
    pub zoom: f64,
}

/// The territory overlay, as the Map tab shows it.
#[uniffi::remote(Record)]
pub struct TerritoryModel {
    /// Where the overlay stands.
    pub state: TerritoryState,
    /// How old the oldest stored tile in view is: a hint, a warning once past the setting.
    pub age: Option<TextLine>,
    /// The lowest zoom the overlay asks, reads and draws at, and the first `territory_tile` serves.
    pub draw_zoom: f64,
    /// The zoom from which every cell is drawn alone. A tile drawn only below it holds row runs and
    /// no grid.
    pub merge_zoom: f64,
    /// The last zoom `territory_tile` serves: past it, let the map draw these tiles larger.
    pub tile_max_zoom: u8,
    /// The zoom from which a tap selects a cell, never below `draw_zoom`. Below it a tap does
    /// nothing.
    pub tap_zoom: f64,
    /// Moves on each commit to the stored territories, and only then.
    pub revision: u64,
    /// The state worded, when something is in the way. `None` while off or ready.
    pub line: Option<TextLine>,
    /// The last failure worded, until a commit, a key change or the overlay turned off.
    pub told: Option<TextLine>,
    /// The cell the operator tapped, read again on each commit. `None` while the overlay is off.
    pub selected: Option<SelectedCell>,
    /// SAVE FOR OFFLINE's three radii, worded in the units set.
    pub keep_radii: Vec<KeepChoice>,
    /// SAVE FOR OFFLINE's progress, while a keep waits or runs: offer CANCEL then.
    pub keep_progress: Option<KeepProgress>,
    /// How the last keep ended, until the next starts or the overlay is turned off.
    pub keep_told: Option<TextLine>,
    /// What the phone holds: the cells and the oldest tile's age. `None` until first read.
    pub stored: Option<TextLine>,
}

/// A point on the map, in degrees, as a tap sends it. Never logged.
#[uniffi::remote(Record)]
pub struct MapPoint {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lon: f64,
}

/// The cell the operator tapped, and the gang that holds it.
#[uniffi::remote(Record)]
pub struct SelectedCell {
    /// Its south edge, in degrees.
    pub south: f64,
    /// Its west edge, in degrees.
    pub west: f64,
    /// Its north edge, in degrees.
    pub north: f64,
    /// Its east edge, in degrees.
    pub east: f64,
    /// The gang's name, as the site gives it.
    pub gang: String,
    /// The gang's color, `0xRRGGBB`.
    pub color: u32,
    /// The access points the site credits there.
    pub count: u32,
    /// `count`, worded: `1 AP`, `12 APs`.
    pub count_line: String,
}

/// Where the territory overlay stands.
#[uniffi::remote(Enum)]
pub enum TerritoryState {
    /// The overlay is off.
    Off,
    /// No WDGWars key is set.
    NeedsKey,
    /// The camera is not reported yet, or is zoomed out past the overlay's least zoom.
    ZoomedOut,
    /// A fetch runs, or one is about to for a tile never stored.
    Fetching,
    /// Every tile in view is stored, or the view is not read yet and no fetch is about to.
    Ready,
    /// The view was read, a tile in it was never stored, and nothing can ask for it now.
    PartlyMissing,
}

/// What changed in the trail since the caller's last delta.
#[uniffi::remote(Record)]
pub struct TrailDelta {
    /// Which trail this is. It moves when the capture shown changes.
    pub epoch: u32,
    /// Moves on every change to this trail.
    pub rev: u64,
    /// Drop what was drawn: `closed` starts at seq 1.
    pub reset: bool,
    /// The closed segments past the caller's, in order.
    pub closed: Vec<TrailSegment>,
    /// The stretch still being driven. Replace the one drawn; do not append it.
    pub open: Option<TrailSegment>,
}

/// A stretch of the drive.
#[uniffi::remote(Record)]
pub struct TrailSegment {
    /// 1, 2, 3 … in the order segments open.
    pub seq: u32,
    /// The kept points, in order. A segment that joins the previous one starts at its last point.
    pub points: Vec<TrailPoint>,
    /// Distinct networks placed on this segment.
    pub heard_aps: u32,
    /// `heard_aps`, bucketed.
    pub heat: Heat,
    /// Its first row's time, in Unix milliseconds.
    pub started_ms: i64,
    /// Its last row's time, in Unix milliseconds.
    pub ended_ms: i64,
    /// Whether the line runs on from the previous segment: false after a break.
    pub joins_previous: bool,
}

/// A place on the line, in degrees.
#[uniffi::remote(Record)]
pub struct TrailPoint {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lon: f64,
}

/// A segment's count, bucketed for the phone to color.
#[uniffi::remote(Enum)]
pub enum Heat {
    /// No network heard.
    Zero,
    /// From the legend's second step.
    Few,
    /// From its third.
    Several,
    /// From its fourth.
    Many,
    /// From its fifth.
    Dense,
}

// The Captures tab.

/// What the Captures tab shows.
#[uniffi::remote(Record)]
pub struct CapturesModel {
    /// False until the first read of the directory ends.
    pub loaded: bool,
    /// Every capture, newest first.
    pub rows: Vec<CaptureCard>,
    /// Why the directory could not be read, when it could not.
    pub error: Option<TextLine>,
    /// The one delete, share or upload, under way or ended.
    pub job: Option<JobModel>,
}

/// One capture.
#[uniffi::remote(Record)]
pub struct CaptureCard {
    /// The `.db` file's name: the handle every intent takes.
    pub capture: String,
    /// When it started: `2026-12-07 18:02`.
    pub started: TextLine,
    /// The database and its WAL: `41 MB`.
    pub size: TextLine,
    /// It is the capture running.
    pub running: bool,
    /// It holds test data, which is never uploaded.
    pub test_data: bool,
    /// It could not be read: another build's schema, or damaged.
    pub unreadable: bool,
    /// WDGWars: `sent 2026-12-06`, `never` or `no key`; empty when unreadable.
    pub wdgwars: TextLine,
    /// WiGLE, as `wdgwars`.
    pub wigle: TextLine,
    /// What it allows.
    pub can: Allowed,
}

/// Each action on a capture: `None` when open, or why it is locked.
#[uniffi::remote(Record)]
pub struct Allowed {
    /// Show it on the Map tab.
    pub map: Option<TextLine>,
    /// Upload it.
    pub upload: Option<TextLine>,
    /// Share its database.
    pub share_database: Option<TextLine>,
    /// Share it as a WiGLE CSV, built for that share.
    pub share_export: Option<TextLine>,
    /// Delete it.
    pub delete: Option<TextLine>,
}

/// The Captures tab's job: one at a time. One under way holds the slot; one ended stays until it
/// is dismissed or another starts.
#[uniffi::remote(Enum)]
pub enum JobModel {
    /// A delete waits for its answer: `line` names what goes, and `ticket` is what
    /// `ConfirmDelete` takes.
    DeleteConfirm { ticket: u64, line: TextLine },
    /// A delete ended.
    Deleted { line: TextLine },
    /// An upload of `captures` captures is being prepared.
    UploadPreparing { captures: u32 },
    /// An upload waits for the operator's yes: each site of each capture, what "all new" leaves
    /// off in `notes`, and the `ticket` `ConfirmUpload` takes.
    UploadConfirm { ticket: u64, sites: Vec<SiteSummary>, notes: Vec<TextLine> },
    /// An upload ended with nothing to confirm, and why. `needs_keys` when the fix is the
    /// Settings tab's keys.
    UploadRefused { lines: Vec<TextLine>, needs_keys: bool },
    /// An upload is being sent: one line per site of each capture.
    Uploading { progress: Vec<SiteProgress> },
    /// An upload ended: each site's outcome.
    Uploaded { outcome: Vec<TextLine> },
    /// A share is being prepared.
    SharePreparing { capture: String },
    /// Files are ready for the share sheet or the "Save to" picker, as `to` asked, at absolute
    /// paths: a database in the captures directory, or a CSV under `shares/` in the temporary
    /// directory, which stays there at least a day for the app it is shared with. The phone
    /// launches each `ticket` once.
    ShareReady { ticket: u64, to: ShareTo, paths: Vec<String>, mime: String },
    /// The job failed, and why.
    Failed { line: TextLine },
}

/// One site of one capture on an upload's confirm.
#[uniffi::remote(Record)]
pub struct SiteSummary {
    /// The capture's date under "all new", or `None` for a single capture.
    pub capture: Option<TextLine>,
    /// The site's name.
    pub site: TextLine,
    /// Its rows, and how many uploads they split into, when `ready`, else why it is not sent.
    /// `site` heads them, so they leave its name out.
    pub lines: Vec<TextLine>,
    /// It goes on the yes.
    pub ready: bool,
}

/// One site of one capture while an upload is sent.
#[uniffi::remote(Record)]
pub struct SiteProgress {
    /// The capture's date under "all new", or `None` for a single capture.
    pub capture: Option<TextLine>,
    /// The site's name.
    pub site: TextLine,
    /// Where its send stands. `site` heads it, so it leaves the name out.
    pub line: TextLine,
}

/// What a delete takes.
#[uniffi::remote(Enum)]
pub enum DeleteWhat {
    /// That capture.
    Capture(String),
    /// Every capture but the running one.
    Everything,
}

/// What an upload sends.
#[uniffi::remote(Enum)]
pub enum UploadWhich {
    /// That capture.
    One(String),
    /// Every capture not yet uploaded, but for the one running.
    AllNew,
}

/// What a share carries.
#[uniffi::remote(Enum)]
pub enum ShareWhat {
    /// The database, its WAL folded in.
    Database,
    /// A WiGLE CSV of the capture, built for that share, without the SSIDs excluded now.
    Export,
}

/// Where a share goes.
#[uniffi::remote(Enum)]
pub enum ShareTo {
    /// The phone's share sheet.
    Share,
    /// The phone's "Save to" picker.
    Save,
}

/// What the Captures tab asks for.
#[uniffi::remote(Enum)]
pub enum CapturesIntent {
    /// Read the captures again.
    Refresh,
    /// Ask to delete `what`. Nothing goes until `ConfirmDelete`.
    Delete { what: DeleteWhat },
    /// The operator's yes to the delete confirm showing `ticket`.
    ConfirmDelete { ticket: u64 },
    /// Drop the delete confirm.
    CancelDelete,
    /// Prepare an upload, and ask.
    PrepareUpload { which: UploadWhich },
    /// The operator's yes to the upload confirm showing `ticket`.
    ConfirmUpload { ticket: u64 },
    /// Drop the upload while it prepares or asks.
    CancelUpload,
    /// Stop the upload before its next capture.
    StopUpload,
    /// Ready a capture's files for the share sheet or the "Save to" picker.
    PrepareShare { capture: String, what: ShareWhat, to: ShareTo },
    /// Put an ended job away.
    DismissJob,
}

// The Settings tab.

/// What the Settings tab shows.
#[uniffi::remote(Record)]
pub struct SettingsModel {
    /// Each row shown, the phone's first.
    pub rows: Vec<RowCard>,
    /// The device's rows' title: `device 96:C4`. `None` with no device.
    pub bridge_title: Option<TextLine>,
    /// Each API key, masked. Never its whole text.
    pub keys: KeysShown,
    /// The excluded SSIDs in force.
    pub excluded: Vec<String>,
    /// Why the last SSID added was refused, until the next add, remove, apply or discard.
    pub excluded_refusal: Option<TextLine>,
    /// A device row is staged. The phone's rows, a key and the excluded list are saved at once,
    /// never staged.
    pub dirty: bool,
    /// The card's line: `SD 29.7 GB, 29.6 GB free`. `None` with no slot or no device.
    pub sd: Option<TextLine>,
    /// A format can be asked for: a card is in, no format runs, and the link is up.
    pub can_format_sd: bool,
    /// `Some` while a format awaits its yes.
    pub sd_format: Option<Confirm>,
    /// How lengths, speeds and temperatures are worded.
    pub units: Units,
    /// A line per stored setting that could not be read or used, each saying what holds or what to
    /// do. Empty when nothing was wrong.
    pub faults: Vec<TextLine>,
    /// Why the excluded list takes no change: the stored one could not be read. `Some` until a new
    /// list is started: show START NEW LIST then, and only then.
    pub excluded_lock: Option<TextLine>,
    /// `Some` while starting a new excluded list awaits its yes. Its `line` is what the yes gives
    /// up, not the question: the app asks that in its own title above it.
    pub new_excluded: Option<Confirm>,
}

/// One row of the Settings tab.
#[uniffi::remote(Record)]
pub struct RowCard {
    /// Which row: the phone labels it.
    pub row: Row,
    /// The phone's or the device's.
    pub group: Group,
    /// How it is drawn.
    pub kind: RowKind,
    /// Its value: `US`, `40%`, `on`. Empty while the row holds none.
    pub value: TextLine,
    /// Why it holds no value: `no device`, `no fan`, `even plan`, `no slot`.
    pub lock: Option<TextLine>,
    /// A step down changes it.
    pub can_step_down: bool,
    /// A step up changes it.
    pub can_step_up: bool,
    /// What its staged value means: wardrive esp on is `any phone in range can connect`.
    pub note: Option<TextLine>,
}

/// A row of the settings form, which both languages call `SettingsRow` (`uniffi.toml`).
#[uniffi::remote(Enum)]
pub enum Row {
    Pool,
    Planner,
    SparseNodes,
    Fan,
    WardriveEsp,
    SdLog,
    SdSpeed,
    RememberBridge,
    WaitForFix,
    GpsRate,
}

/// Whose a row is.
#[uniffi::remote(Enum)]
pub enum Group {
    /// The phone's: wait for gps and remember.
    Phone,
    /// The device's.
    Bridge,
}

/// How a row is drawn.
#[uniffi::remote(Enum)]
pub enum RowKind {
    /// It steps through values.
    Stepper,
    /// It flips, on any non-zero step. `on` is false with no value.
    Switch { on: bool },
}

/// An API key.
#[uniffi::remote(Enum)]
pub enum KeyName {
    /// WDGWars' key.
    Wdgwars,
    /// WiGLE's API Name.
    WigleName,
    /// WiGLE's API Token.
    WigleToken,
}

/// Each saved API key as the page shows it, masked: `abc••••••456`. `None` when the key is not
/// set. Kotlin's generated `toString()` prints the masked text, so the app logs no `KeysShown`,
/// and no `SettingsModel` or `AppModel` that holds one.
#[uniffi::remote(Record)]
pub struct KeysShown {
    /// WDGWars' key.
    pub wdgwars: Option<String>,
    /// WiGLE's API Name.
    pub wigle_name: Option<String>,
    /// WiGLE's API Token.
    pub wigle_token: Option<String>,
}

/// A confirm awaiting its yes.
#[uniffi::remote(Record)]
pub struct Confirm {
    /// What the yes takes.
    pub ticket: u64,
    /// What the yes answers: the question itself for a format, `erase everything on the 29.7 GB
    /// card?`, and what is given up for a new excluded list.
    pub line: TextLine,
}

/// How lengths, speeds and temperatures are worded. Meters and Celsius by default.
#[uniffi::remote(Record)]
pub struct Units {
    /// Lengths, and speeds with them.
    pub distance: Distance,
    /// Temperatures.
    pub temperature: Temperature,
}

/// Lengths in meters or feet, and speeds in km/h or mph with them.
#[uniffi::remote(Enum)]
pub enum Distance {
    Meters,
    Feet,
}

/// Temperatures in Celsius or Fahrenheit.
#[uniffi::remote(Enum)]
pub enum Temperature {
    Celsius,
    Fahrenheit,
}

/// What the Settings tab asks for. Kotlin's generated `toString()` prints `SetKey`'s text, so a
/// log names an intent's type only.
#[uniffi::remote(Enum)]
pub enum SettingsIntent {
    /// Step `row` by `delta`. A switch flips on any non-zero `delta`. A device row is staged; a
    /// phone row is saved at once.
    Step { row: Row, delta: i8 },
    /// Save `key` as `text`, trimmed, at once; an empty text clears it. Nothing staged moves.
    SetKey { key: KeyName, text: String },
    /// Add an SSID to the excluded list, and put the list in force at once. Nothing staged moves.
    AddExcluded(String),
    /// Remove this SSID, its first exact match, from the excluded list, and put the list in force
    /// at once. With none matching it does nothing. Nothing staged moves.
    RemoveExcluded(String),
    /// Word lengths, speeds and temperatures in these units.
    SetUnits(Units),
    /// Run the phone's Wi-Fi as a source of the captures started from now on.
    SetPhoneWifi(bool),
    /// Run the phone's Bluetooth as the source of Bluetooth in the captures started with it from
    /// now on.
    SetPhoneBluetooth(bool),
    /// Record the cell towers the phone hears in the captures started from now on, with Bluetooth
    /// or without. Off until the app says, so send the operator's saved choice at start.
    SetPhoneCell(bool),
    /// Put what is staged in force, and save it.
    Apply,
    /// Drop what is staged.
    Discard,
    /// Ask to format the SD card. Nothing is sent until `ConfirmFormatSd`.
    FormatSd,
    /// The operator's yes to the format confirm showing `ticket`.
    ConfirmFormatSd { ticket: u64 },
    /// Drop the format confirm.
    CancelFormatSd,
    /// Ask to start an empty excluded list in place of one that could not be read. Nothing is saved
    /// until `ConfirmNewExcluded`. Ignored while the list is readable.
    StartNewExcluded,
    /// The operator's yes to the new list's confirm showing `ticket`. Any other ticket does
    /// nothing.
    ConfirmNewExcluded { ticket: u64 },
    /// Drop the new list's confirm.
    CancelNewExcluded,
}
