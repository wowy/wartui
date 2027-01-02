//! What the integration tests share: the simulated fleet, an app over it, a radio that hears
//! nothing, a USB port ([`usb`]), a local WDGWars for the map's territories ([`territory`]),
//! captures to list, the stores a phone keeps its settings in, a
//! trail along a line, and the waits on its models and its trail.

pub mod forgetting;
pub mod mvt;
pub mod release;
pub mod territory;
pub mod usb;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use tokio::sync::{Notify, watch};
use tokio::time::timeout;
use wartui_app::disk::testing::FakeDisk;
use wartui_app::session::HostBuild;
use wartui_app::settings::testing::PhoneStore;
use wartui_app::settings::{ApiKeys, Bridge, Config, Setting, Settings};
use wartui_app::update::release::Releases;
use wartui_app::upload::Endpoints;
use wartui_app::upload::testing::{EPOCH_MS, dated_capture, sighting};
use wartui_bridge::pipe::{
    Connected, Radio, RadioError, RadioErrorKind, RadioTraits, Recalled, Sighting,
};
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::{DisconnectCause, LinkEvent, LinkHandle, link_pair};
use wartui_core::feed::FixFeed;
use wartui_core::position::{Fix, PositionSource};
use wartui_core::record::{Observation, Origin, Record};
use wartui_core::space::WARN;
use wartui_core::store::{CaptureInfo, Checkpoint, Store, StoreConfig, open_readonly};
use wartui_core::trail::{self, TrailBuilder, TrailPoint, TrailRules, TrailSegment};
use wartui_mobile::{
    App, AppModel, Deps, DevicePicker, Dirs, Host, HostForm, HostPlatform, Intent, Numbered,
    SettingsIntent, SpaceOf, TrailDelta, wording,
};
use wartui_proto::bus::{RecordKind, Security, Slot};
use wartui_proto::link::HostToBridge;

/// The longest any wait below may take, on the paused clock, before the test fails rather than
/// hangs.
pub const WAIT: Duration = Duration::from_secs(120);

/// An upload site no test reaches.
pub const NOWHERE: &str = "http://127.0.0.1:9";

/// WiGLE's answer when it queues an upload.
pub const WIGLE_QUEUED: &str =
    r#"{"success":true,"results":{"transids":[{"transId":"20261122-00017"}]}}"#;

/// A simulated fleet of `nodes`, fast-forwarded so a few seconds cover whole sweeps.
pub fn fleet(nodes: u8) -> LinkHandle {
    SimTransport::new(SimConfig { node_count: nodes, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator")
}

/// What the tests' app runs on.
pub const PHONE: Host = Host { form: HostForm::Phone, platform: HostPlatform::Android };

/// What an app is given: captures in `dir`, no Bluetooth or USB, the phone's location feed
/// `location`, and upload sites and releases no test reaches.
pub fn deps(dir: &Path, location: Option<FixFeed>) -> Deps {
    Deps {
        radio: None,
        picker: None,
        ports: None,
        settings: Settings::default(),
        location,
        wifi: None,
        bluetooth: None,
        cell: None,
        health: None,
        space: on(&FakeDisk::with(WARN)),
        dirs: Dirs {
            captures: dir.join("captures"),
            temp: dir.join("temp"),
            data: dir.join("data"),
        },
        build: HostBuild::default(),
        host: PHONE,
        endpoints: Endpoints { wdgwars: NOWHERE.to_owned(), wigle: NOWHERE.to_owned() },
        releases: Releases { base: NOWHERE.to_owned() },
    }
}

/// What reads every capture's free space from `disk`.
pub fn on(disk: &FakeDisk) -> SpaceOf {
    let disk = disk.clone();
    Arc::new(move |_| Box::new(disk.clone()))
}

/// A phone's Bluetooth with no device in range: its scans hear nothing, and a connect never
/// answers.
#[derive(Debug)]
pub struct Quiet;

impl Radio for Quiet {
    fn traits(&self) -> RadioTraits {
        RadioTraits { pairs_on_connect: true, macos: false }
    }

    fn recall<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        Box::pin(async { Ok(None) })
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        // A scan that ends reads as the adapter stopping, so this one runs until stopped.
        Box::pin(async { Ok(futures_util::stream::pending().boxed()) })
    }

    fn stop_scan(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn connect<'a>(
        &'a self,
        _peer: &'a str,
        _may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>> {
        Box::pin(std::future::pending())
    }

    fn abandon<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// A phone's Bluetooth that knows the device by its address, with the device off: a connect goes
/// straight to the address and never answers, and a scan hears nothing. It counts the connects and
/// the scans.
#[derive(Debug, Default)]
pub struct Recalling {
    pub connects: AtomicUsize,
    pub scans: AtomicUsize,
}

impl Radio for Recalling {
    fn traits(&self) -> RadioTraits {
        Quiet.traits()
    }

    fn recall<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        Box::pin(async { Ok(Some(Recalled { peer: key.to_owned(), octets: None })) })
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        self.scans.fetch_add(1, Ordering::Relaxed);
        Quiet.scan()
    }

    fn stop_scan(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn connect<'a>(
        &'a self,
        _peer: &'a str,
        _may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>> {
        self.connects.fetch_add(1, Ordering::Relaxed);
        Box::pin(std::future::pending())
    }

    fn abandon<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// A radio whose scans want location, failing as `kind`, and that lists devices ending in
/// `listed`. It counts the connects asked of it, which never complete.
#[derive(Debug)]
pub struct Unlocated {
    pub kind: RadioErrorKind,
    pub listed: Vec<[u8; 2]>,
    pub connects: AtomicUsize,
}

impl Radio for Unlocated {
    fn traits(&self) -> RadioTraits {
        Quiet.traits()
    }

    fn recall<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        Box::pin(async { Ok(None) })
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        Box::pin(async { Err(RadioError::new(self.kind, "GATT status 257")) })
    }

    fn stop_scan(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
        let sighting = |octets: &[u8; 2]| Sighting {
            peer: format!("peer-{:02x}{:02x}", octets[0], octets[1]),
            octets: *octets,
            name: None,
            live: false,
        };
        let known = self.listed.iter().map(sighting).collect();
        Box::pin(async { Ok(known) })
    }

    fn connect<'a>(
        &'a self,
        _peer: &'a str,
        _may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>> {
        self.connects.fetch_add(1, Ordering::Relaxed);
        Box::pin(std::future::pending())
    }

    fn abandon<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// A phone's device picker the test answers. It notes the device each pick was to offer again, and
/// stays on screen until the test closes it.
#[derive(Debug, Default)]
pub struct Picking {
    asked: Mutex<Vec<Option<[u8; 2]>>>,
    closes: Notify,
    changes: Notify,
    outcome: Mutex<Option<Result<Option<Sighting>, RadioError>>>,
}

impl Picking {
    /// The device each pick so far was to offer again, in order.
    pub fn asked(&self) -> Vec<Option<[u8; 2]>> {
        self.asked.lock().expect("the asks").clone()
    }

    /// Close the picker on screen, or the next, with `outcome`.
    pub fn close(&self, outcome: Result<Option<Sighting>, RadioError>) {
        *self.outcome.lock().expect("the outcome") = Some(outcome);
        self.closes.notify_one();
    }

    /// Say the OS added or removed a device set up with the app.
    pub fn change(&self) {
        self.changes.notify_one();
    }
}

impl DevicePicker for Picking {
    fn pick(&self, again: Option<[u8; 2]>) -> BoxFuture<'_, Result<Option<Sighting>, RadioError>> {
        self.asked.lock().expect("the asks").push(again);
        Box::pin(async {
            self.closes.notified().await;
            self.outcome.lock().expect("the outcome").take().expect("an outcome")
        })
    }

    fn changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.changes.notified())
    }
}

/// What an app is given: captures in `dir`, no Bluetooth, the saved `keys`, and uploads sent to
/// `endpoints`.
pub fn deps_with(dir: &Path, keys: ApiKeys, endpoints: Endpoints) -> Deps {
    let config = Config { api_keys: keys, ..Config::default() };
    Deps {
        settings: Settings::new(None, config, BridgeMemory::default()),
        endpoints,
        ..deps(dir, None)
    }
}

/// What an app is given: captures in `dir`, no Bluetooth, and the settings `phone` holds, as a
/// phone keeps them, the device they remember included.
pub fn deps_kept(dir: &Path, phone: &Arc<PhoneStore>) -> Deps {
    Deps { settings: phone.settings(), ..deps(dir, None) }
}

/// A phone that excludes `ssids`, with nothing else saved.
pub fn excluding(ssids: &[&str]) -> Arc<PhoneStore> {
    let excluded_ssids = ssids.iter().map(|&ssid| ssid.to_owned()).collect();
    PhoneStore::holding(&Config { excluded_ssids, ..Config::default() })
}

/// A phone with `key` saved as its WDGWars key, and nothing else.
pub fn with_key(key: &str) -> Arc<PhoneStore> {
    let api_keys = ApiKeys { wdgwars: key.to_owned(), ..ApiKeys::default() };
    PhoneStore::holding(&Config { api_keys, ..Config::default() })
}

/// A phone that excludes `HomeNet` and has WiGLE's keys, whose list is there and cannot be read.
pub fn list_lost() -> Arc<PhoneStore> {
    let phone = PhoneStore::holding(&Config {
        excluded_ssids: vec!["HomeNet".to_owned()],
        api_keys: ApiKeys {
            wdgwars: String::new(),
            wigle_name: "AIDexamplename".to_owned(),
            wigle_token: "exampletoken789".to_owned(),
        },
        ..Config::default()
    });
    phone.refuse(Setting::ExcludedSsids);
    phone
}

/// Start a new excluded list in `app`, whose stored one could not be read, and wait for it to land.
pub async fn new_list(app: &App) -> AppModel {
    let settings = |intent| app.send(Intent::Settings(intent)).expect("the app takes it");
    settings(SettingsIntent::StartNewExcluded);
    let asked = until(app, |model| model.settings.new_excluded.is_some()).await.value;
    let ticket = asked.settings.new_excluded.expect("a confirm").ticket;
    settings(SettingsIntent::ConfirmNewExcluded { ticket });
    until(app, |model| model.settings.excluded_lock.is_none()).await.value
}

/// Two positioned Wi-Fi sightings.
pub fn two_rows() -> Vec<Record> {
    vec![
        sighting([2, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
        sighting([2, 0, 0, 0, 0, 2], EPOCH_MS + 1_000, Some(37.1)),
    ]
}

/// A capture a killed process left, named for the evening `stamp` in `dir`: a copy of a `.db` and
/// its `-wal`, taken while a `Store` held the original open, so its rows are in the `-wal`.
pub fn left_open(dir: &Path, stamp: &str) -> PathBuf {
    let scratch = tempfile::tempdir().expect("temp dir");
    let original = scratch.path().join("original.db");
    let mut config = StoreConfig::new(&original);
    config.batch_interval = Duration::from_millis(10);
    // Nothing copies the WAL back while the store runs.
    config.checkpoint = Checkpoint::Inline;
    config.wal_autocheckpoint_pages = Some(1_000_000);
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");
    assert_eq!(store.submit(two_rows()), 0);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while sightings_in(&original) != Some(2) {
        assert!(std::time::Instant::now() < deadline, "the rows never committed");
        std::thread::sleep(Duration::from_millis(1));
    }
    std::fs::create_dir_all(dir).expect("creating the captures directory");
    let db = dir.join(format!("wartui-{stamp}.db"));
    std::fs::copy(&original, &db).expect("copying the database");
    std::fs::copy(scratch.path().join("original.db-wal"), wal_of(&db)).expect("copying the WAL");
    store.close();
    assert!(std::fs::metadata(wal_of(&db)).expect("the WAL").len() > 0, "the WAL is empty");
    db
}

/// The sightings the capture at `db` holds, or `None` when it cannot be read.
pub fn sightings_in(db: &Path) -> Option<i64> {
    let conn = open_readonly(db).ok()?;
    conn.query_row("SELECT COUNT(*) FROM observation", [], |row| row.get(0)).ok()
}

/// The WAL beside `db`.
pub fn wal_of(db: &Path) -> PathBuf {
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    PathBuf::from(wal)
}

/// Wait for a model of `app` that `seen` holds for, and return it.
pub async fn until(app: &App, seen: impl Fn(&AppModel) -> bool) -> Numbered<AppModel> {
    timeout(WAIT, async {
        let mut model = app.model();
        while !seen(&model.value) {
            model = app.next_model(model.seq).await.expect("the app is running");
        }
        model
    })
    .await
    .expect("a model in time")
}

/// Whether `dir` holds any capture file.
pub fn captures(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".db"))
        .collect();
    names.sort();
    names
}

/// A simulated fleet of `nodes` behind a link a test drops and restores: while `down` holds
/// `true` the link reads as down and nothing crosses it, and when it turns `false` the bridge
/// announces itself again, as a transport that reconnects reports it.
pub fn relayed(nodes: u8, down: watch::Receiver<bool>) -> LinkHandle {
    relayed_noting(nodes, down, Arc::default())
}

/// [`relayed`], noting in `sent` every command the app gives the link, up or down. One given while
/// the link is down is lost, as Bluetooth drops what was queued before the device's `Ready`.
pub fn relayed_noting(
    nodes: u8,
    mut down: watch::Receiver<bool>,
    sent: Arc<Mutex<Vec<HostToBridge>>>,
) -> LinkHandle {
    let mut sim = fleet(nodes);
    let (handle, mut plumbing) = link_pair();
    tokio::spawn(async move {
        let mut announced = None;
        let mut dropped = false;
        loop {
            tokio::select! {
                event = sim.recv() => {
                    let Some(event) = event else { break };
                    if let LinkEvent::Connected(info) = &event {
                        announced = Some(info.clone());
                    }
                    if !dropped && plumbing.events.send(event).await.is_err() {
                        break;
                    }
                }
                command = plumbing.commands.recv() => {
                    let Some(command) = command else { break };
                    plumbing.commands.done(1);
                    sent.lock().expect("the commands sent").push(command.clone());
                    if !dropped {
                        let _ = sim.send_bulk(command);
                    }
                }
                changed = down.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    dropped = *down.borrow_and_update();
                    let event = if dropped {
                        let reason = "the device disconnected".to_owned();
                        LinkEvent::Disconnected { reason, cause: DisconnectCause::Other }
                    } else {
                        match &announced {
                            Some(info) => LinkEvent::Connected(info.clone()),
                            None => continue,
                        }
                    };
                    if plumbing.events.send(event).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    handle
}

/// A simulated fleet of `nodes` whose bridge never hears the stop that ends a scan it was told to
/// start, so a capture waits out its whole quit. `asked` turns `true` at that stop.
pub fn unstopped(nodes: u8, asked: watch::Sender<bool>) -> LinkHandle {
    let mut sim = fleet(nodes);
    let (handle, mut plumbing) = link_pair();
    tokio::spawn(async move {
        let mut scanning = false;
        loop {
            tokio::select! {
                event = sim.recv() => {
                    let Some(event) = event else { break };
                    if plumbing.events.send(event).await.is_err() {
                        break;
                    }
                }
                command = plumbing.commands.recv() => {
                    let Some(command) = command else { break };
                    plumbing.commands.done(1);
                    scanning |= matches!(command, HostToBridge::StartScan { .. });
                    if scanning && matches!(command, HostToBridge::StopScan) {
                        asked.send_replace(true);
                    } else {
                        let _ = sim.send_bulk(command);
                    }
                }
            }
        }
    });
    handle
}

/// A simulated fleet of `nodes` that starts once `go` holds `true`. Until then the link is open
/// and silent, as a device that has yet to announce itself, so the app waits in `Connecting`, and
/// what the app sends is dropped.
pub fn announced_on(nodes: u8, mut go: watch::Receiver<bool>) -> LinkHandle {
    let (handle, mut plumbing) = link_pair();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                released = go.wait_for(|go| *go) => match released {
                    Ok(_) => break,
                    Err(_) => return,
                },
                command = plumbing.commands.recv() => {
                    if command.is_none() {
                        return;
                    }
                    plumbing.commands.done(1);
                }
            }
        }
        let mut sim = fleet(nodes);
        loop {
            tokio::select! {
                event = sim.recv() => {
                    let Some(event) = event else { break };
                    if plumbing.events.send(event).await.is_err() {
                        break;
                    }
                }
                command = plumbing.commands.recv() => {
                    let Some(command) = command else { break };
                    plumbing.commands.done(1);
                    let _ = sim.send_bulk(command);
                }
            }
        }
    });
    handle
}

/// Degrees of latitude in one meter.
pub const DEG_PER_M: f64 = 1.0 / (6_371_000.0 * std::f64::consts::PI / 180.0);

/// Where every synthetic trail starts: open ocean, near 0° N 0° E.
pub const ORIGIN: TrailPoint = TrailPoint { lat: 0.001, lon: 0.001 };

/// The point `m` meters north of [`ORIGIN`].
pub fn north(m: f64) -> TrailPoint {
    TrailPoint { lat: ORIGIN.lat + m * DEG_PER_M, lon: ORIGIN.lon }
}

/// `n` positioned Wi-Fi rows a second apart, each a network of its own, 60 m apart going north
/// from `from_m` north of [`ORIGIN`]: two steps reach the 100 m cut, so every other row or so
/// closes a segment.
pub fn trail_rows(n: u8, from_m: f64) -> Vec<Record> {
    (0..n)
        .map(|i| {
            let at_ms = EPOCH_MS + i64::from(i) * 1_000;
            let point = north(from_m + f64::from(i) * 60.0);
            Record::Observation(Observation {
                rx_at_ms: at_ms,
                origin: Origin::Node(Slot::new(0, 0).expect("A1")),
                bssid: [0x02, 0, 0, 0, 0, i],
                ssid: b"example".to_vec(),
                security: Security::Wpa2Psk,
                channel: 6,
                freq_mhz: Some(2437),
                rssi: -60,
                kind: RecordKind::Wifi,
                rcoi: None,
                mfgr_id: None,
                fix: Fix {
                    lat: Some(point.lat),
                    lon: Some(point.lon),
                    alt: None,
                    accuracy: Some(3.0),
                    source: PositionSource::Platform,
                    at_ms: Some(at_ms),
                },
                raw_body: Some(Vec::new()),
            })
        })
        .collect()
}

/// A saved capture named for the evening `stamp` in `dir`, holding [`trail_rows`].
pub fn trail_capture(dir: &Path, stamp: &str, n: u8, from_m: f64) -> PathBuf {
    std::fs::create_dir_all(dir).expect("creating the captures directory");
    dated_capture(dir, stamp, trail_rows(n, from_m), false)
}

/// The trail read from the capture at `db` in one go: its closed segments and its open one.
pub fn trail_of(db: &Path) -> (Vec<TrailSegment>, Option<TrailSegment>) {
    let conn = open_readonly(db).expect("opening the capture");
    let mut builder = TrailBuilder::new(TrailRules::default());
    trail::read(&conn, &mut builder).expect("reading its trail");
    (builder.closed().to_vec(), builder.open())
}

/// A trail as a phone holds it, built from the deltas `App::next_trail` gives.
#[derive(Debug, Default)]
pub struct Held {
    pub epoch: u32,
    /// The last closed segment's `seq`, 0 with none.
    pub seq: u32,
    pub rev: u64,
    pub closed: Vec<TrailSegment>,
    pub open: Option<TrailSegment>,
    /// Deltas that reset the trail.
    pub resets: u32,
}

impl Held {
    /// Take `delta` as a phone does: drop what was drawn on a reset, append the closed segments,
    /// which must follow on with no gap, and replace the open one.
    pub fn apply(&mut self, delta: &TrailDelta) {
        if delta.reset {
            self.closed.clear();
            self.resets += 1;
        }
        for segment in &delta.closed {
            let next = u32::try_from(self.closed.len()).expect("a count") + 1;
            assert_eq!(segment.seq, next, "segments arrive in order with no gap");
            self.closed.push(segment.clone());
        }
        self.epoch = delta.epoch;
        self.rev = delta.rev;
        self.seq = self.closed.last().map_or(0, |segment| segment.seq);
        self.open.clone_from(&delta.open);
    }

    /// The next delta, applied.
    pub async fn next(&mut self, app: &App) -> TrailDelta {
        let delta = timeout(WAIT, app.next_trail(self.epoch, self.seq, self.rev))
            .await
            .expect("a delta in time")
            .expect("the app is running");
        self.apply(&delta);
        delta
    }

    /// Apply deltas until `done` holds for the trail held.
    pub async fn until(&mut self, app: &App, done: impl Fn(&Self) -> bool) {
        while !done(self) {
            self.next(app).await;
        }
    }

    /// Apply every delta ready now, waiting for none.
    pub async fn drain(&mut self, app: &App) {
        while let Ok(Some(delta)) =
            timeout(Duration::ZERO, app.next_trail(self.epoch, self.seq, self.rev)).await
        {
            self.apply(&delta);
        }
    }

    /// Whether the trail held equals `trail`.
    pub fn is(&self, trail: &(Vec<TrailSegment>, Option<TrailSegment>)) -> bool {
        self.closed == trail.0 && self.open == trail.1
    }

    /// Whether the trail held passes through `point`.
    pub fn reaches(&self, point: TrailPoint) -> bool {
        self.closed.iter().chain(&self.open).any(|segment| segment.points.contains(&point))
    }
}

/// Waits until the device behind `app` has reported its status. The simulated device reports no
/// pairing, so a status still on its way when the clear is sent, with none read before it, would
/// read as the clear's.
pub async fn reported(app: &App) {
    until(app, |model| {
        model.device.bridge.as_ref().is_some_and(|card| card.uptime.text != wording::UPTIME_UNKNOWN)
    })
    .await;
}

/// The device `phone` remembers once `seen` holds for it. A save follows what it saves.
pub async fn until_saved(phone: &Arc<PhoneStore>, seen: impl Fn(&Bridge) -> bool) -> Bridge {
    timeout(WAIT, async {
        loop {
            let bridge = phone.config().bridge;
            if seen(&bridge) {
                return bridge;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("a save in time")
}
