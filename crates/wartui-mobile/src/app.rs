//! The app: one task that holds the link, the watch or the capture, runs [`flow`]'s effects and
//! publishes a model on every change. The only module that spawns.
//!
//! **[`App::send`] returns at once.** An intent queues for the task, which takes them in order
//! against everything else it hears: the wait for the bridge, a snapshot, a stop's end. It refuses
//! only what it can judge without waiting: an app shut down.
//!
//! **Models publish on change, coalesced.** The task publishes after each thing it hears, only
//! when the model differs from the last, on a channel that keeps the newest alone. A slow reader
//! skips to it, and [`App::next_model`] never returns a number at or below the one it was given.
//!
//! **The last model is the shut-down one**: no bridge, nothing to keep alive. The task publishes
//! it after the capture stops and the link closes, then ends. [`App::next_model`] hands over a
//! model its reader has not seen before it returns `None`, so a phone sees the app stop.
//!
//! **The notice clears itself** 8 s after it was set, on tokio's clock, so a phone sends nothing to
//! dismiss it and a test with a paused clock reads it.
//!
//! **The watch and the capture hand the link to each other**, through `Watch::stop` and
//! `Session::stop`. Neither closes it; [`Effect::Close`] and [`App::shutdown`] do.
//!
//! **A capture is named for the phone's local second.** `Start` carries the phone's offset from
//! UTC, since `capture::dated_path` takes a local naive time and this crate reads no time zone.
//! The directory is created first, as `Store::create` makes no parents.
//!
//! **A capture's clock is trusted**: Android and iOS set their clocks from the network, so the
//! bridge's receiver may be given the time with its database. No database is kept between runs.
//!
//! **The radio is wrapped once in the scan budget** (`scan_budget`), and the transport and the
//! survey both take the wrapped one, so every scan start counts against one budget.
//!
//! **A survey is held like a link**, with no link open: a task running `ble::survey` for
//! [`SURVEY_FOR`]. Opening a link, another survey and a close each end it first, aborting the task
//! and stopping its scan. What it heard fills the picker, keyed by octets: the radio's own key for
//! a peer stays in this module.
//!
//! **The problem is the connect's, kept until replaced.** Each round of the wait for the device
//! sets it from its notices and its end, and a survey from what it heard or how it failed. A
//! round that ends naming nothing sets it only when none is held, so a named cause is not lost to
//! a round that ran out while the transport waited to retry. `FindBridges`, `Connect` and the
//! device's announcement clear it.
//!
//! **A remembered device connects at launch**: with a radio, a device remembered and `[device]
//! link` saved as `bluetooth`, the task sends itself `Connect` before it takes anything else. The
//! watch saves the link and the device once one announces itself, as `run` does, so a device last
//! reached over USB starts no Bluetooth connect.
//!
//! **Counts move each second without a report.** The device reports its pairing window every few
//! seconds; the task anchors each report and counts it down, and wakes at each whole second while
//! the window is open or a scan start would be held, publishing only on change.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, TimeDelta, Utc};
use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::{JoinError, JoinHandle};
use tokio::time::Instant;
use wartui_app::capture;
use wartui_app::ops::{NotReady, ReadyNotice, ReadyWaited};
use wartui_app::position::Sources;
use wartui_app::session::{
    Controls, HostBuild, Panicked, Refusal as SessionRefusal, Refused, Session, SessionConfig,
    SessionEnd,
};
use wartui_app::settings::{Link, Settings};
use wartui_app::upload::Endpoints;
use wartui_app::view::{PairingShown, View};
use wartui_app::watch::Watch;
use wartui_bridge::ble;
use wartui_bridge::pipe::{Radio, RadioError, Sighting};
use wartui_bridge::{BridgeInfo, DisconnectCause, LinkHandle};
use wartui_core::engine::{Command, Snapshot};
use wartui_core::feed::FixFeed;
use wartui_core::gps::Gps;
use wartui_core::health::{Health, HealthReader};
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::store::StoreConfig;
use wartui_core::ubx;
use wartui_proto::bus::Slot;
use wartui_proto::link::BRIDGE_VERSION;

use crate::device::{self, Cause, ConnectModel, DeviceIntent};
use crate::flow::{self, At, Effect, Event, Refusal};
use crate::intent::Intent;
use crate::link::{self, Simulator};
use crate::model::{AppModel, LinkModel, LinkOver, Numbered, TextLine, Tone, Wants};
use crate::scan::{self, ScanIntent, SummaryModel};
use crate::scan_budget::Budgeted;
use crate::wording;

/// How long a notice stays.
const NOTICE_FOR: Duration = Duration::from_secs(8);

/// How long a survey listens for the devices nearby.
const SURVEY_FOR: Duration = Duration::from_secs(4);

/// What the app is given by the phone.
pub struct Deps {
    /// The phone's Bluetooth, or `None` where the app has none.
    pub radio: Option<Arc<dyn Radio>>,
    /// The saved settings, and the path that saves them.
    pub settings: Settings,
    /// The phone's location feed, or `None` where it has none.
    pub location: Option<FixFeed>,
    /// The phone's own battery and temperature, read once per host sample; `None` records nothing.
    pub health: Option<Arc<dyn Fn() -> Health + Send + Sync>>,
    /// Where the app keeps its files.
    pub dirs: Dirs,
    /// The build a capture records as its provenance.
    pub build: HostBuild,
    /// Where each upload site is reached: `Endpoints::live()` in a shipped app.
    pub endpoints: Endpoints,
}

/// Where the app keeps its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// Every capture.
    pub captures: PathBuf,
    /// Files the app removes when it is done with them.
    pub temp: PathBuf,
}

/// Why [`App::send`] took no intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    /// The app has shut down.
    ShutDown,
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ShutDown => f.write_str("the app has shut down"),
        }
    }
}

impl std::error::Error for Rejected {}

/// The running app.
#[derive(Debug)]
pub struct App {
    inbox: mpsc::UnboundedSender<Message>,
    models: watch::Receiver<Numbered<AppModel>>,
    shut: AtomicBool,
    task: Mutex<Option<JoinHandle<()>>>,
}

/// What the task is sent.
#[derive(Debug)]
enum Message {
    Intent(Intent),
    Shutdown,
}

impl App {
    /// Start the app's task. Call it inside a tokio runtime.
    #[must_use]
    pub fn start(deps: Deps) -> Self {
        Self::starting(deps, link::simulator())
    }

    /// [`Self::start`], with `Simulate { nodes }` opening what `simulator` returns rather than a
    /// `SimTransport` of its own. A test's seam: it can hold the link's other end.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn start_with_simulator(
        deps: Deps,
        simulator: impl Fn(u8) -> Result<LinkHandle, wartui_bridge::TransportError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self::starting(deps, Arc::new(simulator))
    }

    fn starting(deps: Deps, simulator: Simulator) -> Self {
        let core = Core::new(deps, simulator);
        let first = core.model();
        let (publish, models) = watch::channel(Numbered { seq: 1, value: first.clone() });
        let (inbox, received) = mpsc::unbounded_channel();
        let task = tokio::spawn(run(core, received, publish, first));
        Self { inbox, models, shut: AtomicBool::new(false), task: Mutex::new(Some(task)) }
    }

    /// Queue `intent`, and return at once.
    ///
    /// # Errors
    /// [`Rejected::ShutDown`] once [`Self::shutdown`] has been called.
    pub fn send(&self, intent: Intent) -> Result<(), Rejected> {
        if self.shut.load(Ordering::Relaxed) {
            return Err(Rejected::ShutDown);
        }
        self.inbox.send(Message::Intent(intent)).map_err(|_| Rejected::ShutDown)
    }

    /// The latest model.
    #[must_use]
    pub fn model(&self) -> Numbered<AppModel> {
        self.models.borrow().clone()
    }

    /// The newest model numbered past `after`, once there is one, or `None` once the app has shut
    /// down with none past `after`. The last model, the shut-down one, is handed over first.
    pub async fn next_model(&self, after: u64) -> Option<Numbered<AppModel>> {
        let mut models = self.models.clone();
        loop {
            {
                let model = models.borrow_and_update();
                if model.seq > after {
                    return Some(model.clone());
                }
            }
            // Closed with nothing newer: the app has shut down.
            models.changed().await.ok()?;
        }
    }

    /// Stop a capture, committing its last batch, close the link, publish the shut-down model and
    /// end the models.
    pub async fn shutdown(&self) {
        self.shut.store(true, Ordering::Relaxed);
        let _ = self.inbox.send(Message::Shutdown);
        let task = self.task.lock().await.take();
        match task {
            Some(task) => {
                if let Err(error) = task.await {
                    tracing::error!(%error, "the app's task panicked");
                }
            }
            // Another caller is waiting on the task: wait for the models to end.
            None => {
                let mut models = self.models.clone();
                while models.changed().await.is_ok() {}
            }
        }
    }
}

/// The task: take what it hears, one thing at a time, and publish the model when it changed.
/// Last, the shut-down model; the channel closes as the task ends.
async fn run(
    mut core: Core,
    mut inbox: mpsc::UnboundedReceiver<Message>,
    publish: watch::Sender<Numbered<AppModel>>,
    first: AppModel,
) {
    let mut last = first;
    let mut seq = 1;
    core.launch().await;
    publish_changed(&publish, &mut seq, &mut last, core.model());
    loop {
        let tick = core.next_tick();
        tokio::select! {
            message = inbox.recv() => match message {
                Some(Message::Intent(intent)) => core.intent(intent).await,
                Some(Message::Shutdown) | None => break,
            },
            heard = heard(&mut core.held, core.over) => core.heard(heard).await,
            () = expiry(core.notice_until) => {
                core.notice = None;
                core.notice_until = None;
            }
            // Only the counts moved: the model is rebuilt below.
            () = expiry(tick) => {}
            () = started(core.scans.as_deref()) => {}
        }
        publish_changed(&publish, &mut seq, &mut last, core.model());
    }
    core.shut_down().await;
    publish_changed(&publish, &mut seq, &mut last, core.model());
    tracing::info!("the app shut down");
}

/// Publish `model` as the next number, when it differs from `last`.
fn publish_changed(
    publish: &watch::Sender<Numbered<AppModel>>,
    seq: &mut u64,
    last: &mut AppModel,
    model: AppModel,
) {
    if model != *last {
        *seq += 1;
        publish.send_replace(Numbered { seq: *seq, value: model.clone() });
        *last = model;
    }
}

/// Resolves after the next scan start `scans` makes, or never with no radio.
async fn started(scans: Option<&Budgeted>) {
    match scans {
        Some(scans) => scans.started().await,
        None => std::future::pending().await,
    }
}

/// Resolves at `until`, or never.
async fn expiry(until: Option<Instant>) {
    match until {
        Some(until) => tokio::time::sleep_until(until).await,
        None => std::future::pending().await,
    }
}

/// What the app holds.
#[derive(Debug, Default)]
enum Held {
    /// Nothing open.
    #[default]
    Nothing,
    /// A survey, with no link open. `connect_one`: connect the only device it hears.
    Surveying { task: JoinHandle<Result<Vec<Sighting>, RadioError>>, connect_one: bool },
    /// A link, waiting for the bridge, and the wait's notices as they come.
    Opening { link: LinkHandle, notices: Vec<ReadyNotice> },
    /// A link between a watch and a capture, with the bridge it still had announced.
    Linked { link: LinkHandle, bridge: Option<BridgeInfo> },
    /// A watch, and its snapshots.
    Watching { watch: Watch, snapshots: watch::Receiver<Arc<Snapshot>> },
    /// A capture, and its snapshots.
    Capturing { session: Session, snapshots: watch::Receiver<Arc<Snapshot>> },
    /// A capture stopping.
    Stopping { stop: JoinHandle<Result<SessionEnd, Panicked>> },
}

/// What the held thing said.
#[derive(Debug)]
enum Heard {
    /// A round of the wait for the bridge ended.
    Ready(ReadyWaited),
    /// A new snapshot, or `false` when the watch or capture ended.
    Snapshot(bool),
    /// The stop ended. Boxed: what a stop gives back is large.
    Stopped(Box<Result<Result<SessionEnd, Panicked>, JoinError>>),
    /// The survey ended.
    Surveyed(Result<Result<Vec<Sighting>, RadioError>, JoinError>),
}

/// The next thing `held` says, or never while it says nothing.
async fn heard(held: &mut Held, over: Option<LinkOver>) -> Heard {
    match held {
        Held::Opening { link, notices } => {
            let over = over.unwrap_or(LinkOver::Simulated);
            Heard::Ready(link::ready_round(link, over, notices).await)
        }
        Held::Watching { snapshots, .. } | Held::Capturing { snapshots, .. } => {
            Heard::Snapshot(snapshots.changed().await.is_ok())
        }
        Held::Stopping { stop } => Heard::Stopped(Box::new(stop.await)),
        Held::Surveying { task, .. } => Heard::Surveyed(task.await),
        Held::Nothing | Held::Linked { .. } => std::future::pending().await,
    }
}

/// The task's state.
struct Core {
    /// The phone's radio, held to the scan budget.
    radio: Option<Arc<dyn Radio>>,
    /// The same radio, for what the budget holds.
    scans: Option<Arc<Budgeted>>,
    settings: Settings,
    location: Option<FixFeed>,
    health: Option<Arc<dyn Fn() -> Health + Send + Sync>>,
    captures: PathBuf,
    build: HostBuild,
    simulator: Simulator,
    at: At,
    held: Held,
    /// What reaches the bridge, while a link is open.
    over: Option<LinkOver>,
    /// The watch's or the capture's latest view.
    view: Option<View>,
    /// What the wait for the bridge last said, for the link line until a view arrives.
    waiting: Option<TextLine>,
    /// The bridge the wait heard announce itself, for the first watch.
    announced: Option<BridgeInfo>,
    /// Finding and connecting a device, for the Device tab. `searching` and `retry_in_s` are
    /// filled as the model is built.
    connect: ConnectModel,
    /// The key of the device the link being opened is for, if known.
    connecting_to: Option<String>,
    /// The pairing window the device last reported, and when.
    pairing_anchor: Option<(PairingShown, Instant)>,
    /// Whether the receiver's sky is on screen.
    sky: bool,
    /// The capture running, or the last one.
    capture: Option<PathBuf>,
    /// The last capture stopped, for `Summary`.
    summary: Option<SummaryModel>,
    notice: Option<TextLine>,
    notice_until: Option<Instant>,
}

impl Core {
    fn new(deps: Deps, simulator: Simulator) -> Self {
        let scans = deps.radio.map(|radio| Arc::new(Budgeted::new(radio)));
        Self {
            radio: scans.clone().map(|scans| scans as Arc<dyn Radio>),
            scans,
            settings: deps.settings,
            location: deps.location,
            health: deps.health,
            captures: deps.dirs.captures,
            build: deps.build,
            simulator,
            at: At::NoBridge,
            held: Held::Nothing,
            over: None,
            view: None,
            waiting: None,
            announced: None,
            connect: ConnectModel::default(),
            connecting_to: None,
            pairing_anchor: None,
            sky: false,
            capture: None,
            summary: None,
            notice: None,
            notice_until: None,
        }
    }

    /// The model as of now.
    fn model(&self) -> AppModel {
        let stage = self.at.stage();
        AppModel {
            stage,
            wants: Wants::of(stage),
            link: LinkModel {
                kind: self.over,
                up: self.view.as_ref().is_some_and(|view| view.link.up),
                line: wording::link_line(self.over, self.view.as_ref(), self.waiting.as_ref()),
            },
            notice: self.notice.clone(),
            device: device::model(
                stage,
                self.over,
                self.view.as_ref(),
                &self.connect_shown(),
                self.pairing(),
                self.sky,
            ),
            scan: scan::model(stage, self.view.as_ref(), self.summary.as_ref()),
            map: Default::default(),
            captures: Default::default(),
            settings: Default::default(),
        }
    }

    /// The connect as the model shows it: the survey running, and the scan budget counted now.
    fn connect_shown(&self) -> ConnectModel {
        let held_for = self.scans.as_ref().and_then(|scans| scans.held_for(Instant::now()));
        ConnectModel {
            searching: matches!(self.held, Held::Surveying { .. }),
            retry_in_s: device::retry_in_s(held_for),
            ..self.connect.clone()
        }
    }

    /// The pairing window the device last reported, counted down to now.
    fn pairing(&self) -> Option<PairingShown> {
        self.pairing_anchor.map(|(reported, at)| device::counted(reported, at.elapsed()))
    }

    /// When a count the model shows next moves: the pairing window's, or the scan budget's.
    fn next_tick(&self) -> Option<Instant> {
        let now = Instant::now();
        let pairing = match self.pairing_anchor {
            Some((PairingShown::Open { secs }, at)) => {
                let next = now.duration_since(at).as_secs() + 1;
                (next <= u64::from(secs)).then(|| at + Duration::from_secs(next))
            }
            Some((PairingShown::Closed | PairingShown::UntilBonded, _)) | None => None,
        };
        let retry = self.scans.as_ref().and_then(|scans| scans.held_for(now)).map(|left| {
            let part = Duration::from_nanos(
                u64::try_from(left.as_nanos() % 1_000_000_000).unwrap_or_default(),
            );
            now + if part.is_zero() { Duration::from_secs(1) } else { part }
        });
        [pairing, retry].into_iter().flatten().min()
    }

    /// At launch, connect to the device remembered when the saved link is Bluetooth.
    async fn launch(&mut self) {
        let remembered = self.settings.memory().recall().is_some();
        let bluetooth = self.settings.saved().bridge.link == Some(Link::Bluetooth);
        if self.radio.is_some() && remembered && bluetooth {
            tracing::info!("connecting to the device remembered");
            self.intent(Intent::Device(DeviceIntent::Connect { bridge: None })).await;
        }
    }

    /// The controls of the watch or the capture held.
    fn controls(&self) -> Option<Controls> {
        match &self.held {
            Held::Watching { watch, .. } => Some(watch.controls()),
            Held::Capturing { session, .. } => Some(session.controls()),
            Held::Nothing
            | Held::Surveying { .. }
            | Held::Opening { .. }
            | Held::Linked { .. }
            | Held::Stopping { .. } => None,
        }
    }

    /// The problem `cause` names for the link being opened.
    fn problem(&self, cause: Cause<'_>) -> Option<device::Problem> {
        device::problem(cause, self.connecting_to.clone(), self.over)
    }

    /// Tell the operator `line`, replacing any notice, until [`NOTICE_FOR`] has passed.
    fn say(&mut self, line: TextLine) {
        self.notice = Some(line);
        self.notice_until = Some(Instant::now() + NOTICE_FOR);
    }

    /// Take `intent`. A Start the Scan tab locks is refused here, saying why.
    async fn intent(&mut self, intent: Intent) {
        tracing::debug!(?intent, "intent");
        if let Intent::Scan(ScanIntent::Start { .. }) = intent
            && matches!(self.at, At::Idle | At::Summary)
            && let Some(why) = scan::can_start(self.at.stage(), self.view.as_ref())
        {
            self.say(why);
            return;
        }
        if let Intent::Device(DeviceIntent::FindBridges | DeviceIntent::Connect { .. }) = intent {
            self.connect.asked();
        }
        if let Intent::Device(DeviceIntent::Connect { bridge: None }) = intent
            && self.settings.memory().recall().is_none()
        {
            self.feed(Event::FindToConnect).await;
            return;
        }
        self.feed(Event::Intent(intent)).await;
    }

    /// Take what the held thing said.
    async fn heard(&mut self, heard: Heard) {
        match heard {
            Heard::Ready(waited) => self.ready(waited).await,
            Heard::Snapshot(true) => self.snapshot().await,
            Heard::Snapshot(false) => self.feed(Event::Ended).await,
            Heard::Stopped(ended) => self.stopped(*ended).await,
            Heard::Surveyed(ended) => self.surveyed(ended).await,
        }
    }

    /// The survey ended: fill the picker, and with a survey to connect, connect the one heard.
    async fn surveyed(&mut self, ended: Result<Result<Vec<Sighting>, RadioError>, JoinError>) {
        let connect_one = match std::mem::take(&mut self.held) {
            Held::Surveying { connect_one, .. } => connect_one,
            other => {
                self.held = other;
                return;
            }
        };
        self.connect.searched = true;
        match ended {
            Ok(Ok(sightings)) => {
                let octets: Vec<[u8; 2]> =
                    sightings.iter().map(|sighting| sighting.octets).collect();
                self.connect.nearby = device::nearby(&octets, self.settings.memory().recall());
                tracing::info!(heard = self.connect.nearby.len(), "survey");
                if !connect_one {
                    return;
                }
                match self.connect.nearby.as_slice() {
                    [] => self.connect.problem = device::problem(Cause::NoneHeard, None, None),
                    [one] => {
                        let connect = Some(one.key.clone());
                        self.feed(Event::Surveyed { connect }).await;
                    }
                    // The picker is filled, for the operator to pick.
                    [_, _, ..] => {}
                }
            }
            Ok(Err(error)) => {
                tracing::warn!(%error, "survey");
                self.connect.problem = device::problem(Cause::Survey(&error), None, None);
            }
            Err(error) => tracing::error!(%error, "the survey's task"),
        }
    }

    /// A round of the wait for the bridge ended.
    async fn ready(&mut self, waited: ReadyWaited) {
        let notices = match &mut self.held {
            Held::Opening { notices, .. } => std::mem::take(notices),
            _ => Vec::new(),
        };
        for notice in notices {
            let (text, cause) = match notice {
                ReadyNotice::Pairing(text) => (text, Cause::Pairing),
                ReadyNotice::Through(text) => {
                    self.connect.progress.push(TextLine::new(text.clone(), Tone::Hint));
                    (text, Cause::Through)
                }
            };
            tracing::info!(text, "the wait for the device");
            self.waiting = Some(TextLine::new(text, Tone::Hint));
            self.connect.problem = self.problem(cause);
        }
        match waited.ready {
            Ok(Some(info)) => {
                tracing::info!(firmware = info.fw_version, "the device announced itself");
                self.announced = Some(info);
                self.connect.announced();
                self.feed(Event::Announced).await;
            }
            // No bridge yet, and nothing new to say: another round. It names nothing, so it
            // replaces no named cause (the module's `//!`).
            Ok(None) => {
                if self.connect.problem.is_none() {
                    self.connect.problem = self.problem(Cause::Silent);
                }
            }
            Err(why @ (NotReady::Closed | NotReady::Incompatible(_))) => {
                let text = wording::not_ready(&why);
                tracing::warn!(text, "the wait for the device ended");
                self.say(TextLine::new(text, Tone::Fault));
                self.connect.problem = self.problem(Cause::NotReady(&why));
                self.feed(Event::GaveUp).await;
            }
            // The transport retries: say why, and wait again.
            Err(why) => {
                let text = format!("link down: {}", wording::not_ready(&why));
                self.waiting = Some(TextLine::new(text, Tone::Warning));
                let several = matches!(
                    why,
                    NotReady::Down { cause: DisconnectCause::SeveralAdvertising, .. }
                        | NotReady::Retried { cause: DisconnectCause::SeveralAdvertising, .. }
                );
                if several {
                    self.feed(Event::SeveralAdvertising).await;
                } else {
                    self.connect.problem = self.problem(Cause::NotReady(&why));
                }
            }
        }
    }

    /// The watch or the capture published a snapshot.
    async fn snapshot(&mut self) {
        let (snapshot, capturing) = match &mut self.held {
            Held::Watching { snapshots, .. } => (snapshots.borrow_and_update().clone(), false),
            Held::Capturing { snapshots, .. } => (snapshots.borrow_and_update().clone(), true),
            _ => return,
        };
        let over = self.over.unwrap_or(LinkOver::Simulated);
        let view = View::of(&snapshot, link::link(over));
        self.anchor(view.bridge_status.map(|status| status.pairing));
        let answered = self.view.as_ref().and_then(|view| view.answers.power.as_ref());
        if let Some(answer) = &view.answers.power
            && answered.map(|before| before.id) != Some(answer.id)
        {
            self.say(wording::power_answered(answer));
        }
        let was_up = self.view.as_ref().map(|view| view.link.up);
        let (up, awaiting) = (view.link.up, view.awaiting_fix);
        self.view = Some(view);
        match (was_up, up) {
            (Some(true), false) => self.feed(Event::LinkDropped).await,
            (Some(false), true) => self.feed(Event::LinkBack).await,
            _ => {}
        }
        if capturing && !awaiting && self.at == At::WaitingForFix {
            self.feed(Event::FixHeld).await;
        }
    }

    /// Anchor the pairing window the device reports, `reported`, when it differs from the last.
    fn anchor(&mut self, reported: Option<PairingShown>) {
        match reported {
            None => self.pairing_anchor = None,
            Some(reported) => {
                if self.pairing_anchor.map(|(anchored, _)| anchored) != Some(reported) {
                    self.pairing_anchor = Some((reported, Instant::now()));
                }
            }
        }
    }

    /// The stop ended.
    async fn stopped(&mut self, ended: Result<Result<SessionEnd, Panicked>, JoinError>) {
        // The stop's handle has finished, and is polled no more.
        self.held = Held::Nothing;
        let (link_back, ended) = match ended {
            Ok(Ok(end)) => {
                let report = end.report;
                tracing::info!(
                    written = report.written,
                    dropped = report.dropped,
                    "capture stopped"
                );
                self.summary = Some(SummaryModel {
                    file: self.capture_file().unwrap_or_default(),
                    written: report.written,
                    dropped: report.dropped,
                });
                let ended = end.link.ended();
                self.held = Held::Linked { link: end.link, bridge: end.bridge };
                (true, ended)
            }
            Ok(Err(error)) => {
                tracing::error!(%error, "stopping the capture");
                (false, false)
            }
            Err(error) => {
                tracing::error!(%error, "stopping the capture");
                (false, false)
            }
        };
        self.feed(Event::Stopped { link_back, ended }).await;
    }

    /// Step the flow on `event`, and run each effect, stepping again on what each came to.
    async fn feed(&mut self, event: Event) {
        let mut events = VecDeque::from([event]);
        while let Some(event) = events.pop_front() {
            let before = self.at;
            let (at, effects) = flow::step(before, event);
            self.at = at;
            if before == At::Summary && at != At::Summary {
                self.summary = None;
            }
            for effect in effects {
                if let Some(next) = self.run(effect).await {
                    events.push_back(next);
                }
            }
        }
    }

    /// Run `effect`, returning what it came to when the flow needs to hear it.
    async fn run(&mut self, effect: Effect) -> Option<Event> {
        match effect {
            Effect::Open(opening) => self.open(&opening).await,
            Effect::Survey { connect_one } => {
                self.survey(connect_one).await;
                None
            }
            Effect::OpenPairing => {
                self.open_pairing();
                None
            }
            Effect::PowerCycle { slot } => {
                self.power_cycle(slot);
                None
            }
            Effect::ShowSky(on) => {
                self.sky = on;
                if let Some(controls) = self.controls() {
                    controls.show_sky(on);
                }
                None
            }
            Effect::Close => {
                self.close().await;
                None
            }
            Effect::Watch => {
                self.watch();
                None
            }
            Effect::StartCapture { bluetooth, utc_offset_s } => {
                Some(self.start_capture(bluetooth, utc_offset_s).await)
            }
            Effect::SkipFixWait => {
                if let Held::Capturing { session, .. } = &self.held
                    && session.controls().command(Command::StartWithoutFix).is_err()
                {
                    self.say(TextLine::new(wording::ENGINE_BUSY, Tone::Warning));
                }
                None
            }
            Effect::StopCapture => {
                match std::mem::take(&mut self.held) {
                    Held::Capturing { session, .. } => {
                        self.held = Held::Stopping { stop: tokio::spawn(session.stop()) };
                    }
                    other => self.held = other,
                }
                None
            }
            Effect::Say(said) => {
                let file = self.capture_file();
                self.say(wording::said(said, file.as_deref()));
                None
            }
        }
    }

    /// Survey for the devices nearby, ending any survey held first.
    async fn survey(&mut self, connect_one: bool) {
        self.end_survey().await;
        if !matches!(self.held, Held::Nothing) {
            tracing::warn!("a survey asked for with a link held");
            return;
        }
        let Some(radio) = self.radio.clone() else {
            self.say(TextLine::new(wording::NO_RADIO, Tone::Fault));
            return;
        };
        let task = tokio::spawn(async move { ble::survey(&*radio, SURVEY_FOR).await });
        self.held = Held::Surveying { task, connect_one };
    }

    /// End a survey held: abort its task, and stop the scan it may have started.
    async fn end_survey(&mut self) {
        if !matches!(self.held, Held::Surveying { .. }) {
            return;
        }
        if let Held::Surveying { task, .. } = std::mem::take(&mut self.held) {
            task.abort();
        }
        if let Some(radio) = &self.radio {
            radio.stop_scan().await;
        }
    }

    /// Open the device's pairing window, on the link held while it is up.
    fn open_pairing(&mut self) {
        let up = self.view.as_ref().is_some_and(|view| view.link.up);
        match self.controls() {
            Some(controls) if up => {
                if controls.command(Command::OpenPairing).is_err() {
                    self.say(TextLine::new(wording::ENGINE_BUSY, Tone::Warning));
                }
            }
            Some(_) | None => self.say(TextLine::new(wording::LINK_DOWN, Tone::Warning)),
        }
    }

    /// Power-cycle the node in `slot`, when its card allows it and the link is up as it arrives.
    fn power_cycle(&mut self, slot: u8) {
        let Some(view) = &self.view else {
            self.say(TextLine::new(wording::LINK_DOWN, Tone::Warning));
            return;
        };
        let Some(row) = view.nodes.iter().find(|row| row.slot.index == slot) else {
            self.say(TextLine::new(wording::NO_NODE_IN_SLOT, Tone::Warning));
            return;
        };
        let lock = wording::power_cycle_lock(row.power_cycle);
        let locked = lock.or_else(|| (!view.link.up).then_some(wording::LINK_DOWN));
        if let Some(why) = locked {
            self.say(TextLine::new(why, Tone::Warning));
            return;
        }
        let (Some(slot), Some(controls)) = (Slot::from_u8(slot), self.controls()) else {
            self.say(TextLine::new(wording::LINK_DOWN, Tone::Warning));
            return;
        };
        if controls.command(Command::PowerCycle { slot }).is_err() {
            self.say(TextLine::new(wording::ENGINE_BUSY, Tone::Warning));
        }
    }

    /// Open `opening`'s link, and wait for the bridge on it, ending any survey held first.
    async fn open(&mut self, opening: &flow::Opening) -> Option<Event> {
        self.end_survey().await;
        let over = link::over(opening);
        self.connecting_to = match opening {
            flow::Opening::Bluetooth { bridge: Some(key) } => Some(key.clone()),
            flow::Opening::Bluetooth { bridge: None } => {
                self.settings.memory().recall().map(device::key_of)
            }
            flow::Opening::Simulated { .. } => None,
        };
        self.pairing_anchor = None;
        self.settings = match over {
            LinkOver::Bluetooth => self.settings.clone().over(Link::Bluetooth),
            LinkOver::Usb => self.settings.clone().over(Link::Usb),
            LinkOver::Simulated => self.settings.clone().simulated(),
        };
        self.view = None;
        self.waiting = None;
        self.announced = None;
        match link::open(opening, self.radio.as_ref(), &self.simulator, &self.settings) {
            Ok(link) => {
                self.over = Some(over);
                self.held = Held::Opening { link, notices: Vec::new() };
                if over == LinkOver::Bluetooth {
                    let looking = wording::looking_for(self.connecting_to.as_deref());
                    self.connect.progress.push(TextLine::new(looking, Tone::Hint));
                }
                None
            }
            Err(why) => {
                tracing::warn!(why, "the link did not open");
                self.say(TextLine::new(why, Tone::Fault));
                Some(Event::OpenFailed)
            }
        }
    }

    /// Let go of what is held: stop a capture or a watch, and close the link.
    async fn close(&mut self) {
        let link = match std::mem::take(&mut self.held) {
            Held::Nothing => None,
            Held::Surveying { task, .. } => {
                task.abort();
                if let Some(radio) = &self.radio {
                    radio.stop_scan().await;
                }
                None
            }
            Held::Opening { link, .. } | Held::Linked { link, .. } => Some(link),
            Held::Watching { watch, .. } => match watch.stop().await {
                Ok(end) => Some(end.link),
                Err(error) => {
                    tracing::error!(%error, "stopping the watch");
                    None
                }
            },
            Held::Capturing { session, .. } => Self::link_after(session.stop().await),
            Held::Stopping { stop } => match stop.await {
                Ok(ended) => Self::link_after(ended),
                Err(error) => {
                    tracing::error!(%error, "stopping the capture");
                    None
                }
            },
        };
        if let Some(link) = link {
            link.close().await;
            tracing::info!("link closed");
        }
        self.over = None;
        self.view = None;
        self.waiting = None;
        self.announced = None;
        self.pairing_anchor = None;
    }

    /// The link a stop gave back, logging what it wrote.
    fn link_after(ended: Result<SessionEnd, Panicked>) -> Option<LinkHandle> {
        match ended {
            Ok(end) => {
                let report = end.report;
                tracing::info!(
                    written = report.written,
                    dropped = report.dropped,
                    "capture stopped"
                );
                Some(end.link)
            }
            Err(error) => {
                tracing::error!(%error, "stopping the capture");
                None
            }
        }
    }

    /// Start a watch on the link held.
    fn watch(&mut self) {
        let (link, bridge) = match std::mem::take(&mut self.held) {
            Held::Opening { link, .. } => (link, self.announced.take()),
            Held::Linked { link, bridge } => (link, bridge),
            other => {
                self.held = other;
                return;
            }
        };
        let over = self.over.unwrap_or(LinkOver::Simulated);
        let position = self.sources().chain(DEFAULT_MAX_AGE);
        let health = self.health();
        let watch = Watch::start(
            link,
            link::host_link(over),
            bridge,
            position,
            health,
            self.settings.clone(),
        );
        watch.controls().show_sky(self.sky);
        let snapshots = watch.snapshots();
        self.held = Held::Watching { watch, snapshots };
    }

    /// Stop the watch, and start a capture on its link, named for the phone's local second.
    async fn start_capture(&mut self, bluetooth: bool, utc_offset_s: i32) -> Event {
        let watch = match std::mem::take(&mut self.held) {
            Held::Watching { watch, .. } => watch,
            other => {
                // Only a watch is held in `Idle` and `Summary`.
                self.held = other;
                return Event::Refused(Refusal::Store);
            }
        };
        let end = match watch.stop().await {
            Ok(end) => end,
            Err(error) => {
                tracing::error!(%error, "stopping the watch");
                return Event::WatchFailed;
            }
        };
        let path = match self.capture_path(utc_offset_s) {
            Ok(path) => path,
            Err(why) => {
                self.say(TextLine::new(why, Tone::Fault));
                self.held = Held::Linked { link: end.link, bridge: end.bridge };
                return Event::Refused(Refusal::Store);
            }
        };
        let over = self.over.unwrap_or(LinkOver::Simulated);
        let simulated = over == LinkOver::Simulated;
        let saved = self.settings.saved();
        let sources = self.sources();
        let config = SessionConfig {
            store: StoreConfig::new(&path),
            notes: None,
            test_data: simulated,
            link: link::host_link(over),
            position: sources.chain(DEFAULT_MAX_AGE),
            bluetooth: Some(bluetooth),
            wait_for_fix: sources.waits_for_fix(self.settings.waits_for_fix(), simulated),
            record_raw: false,
            excluded_ssids: saved.excluded_ssids,
            gps_rate_hz: saved.gps.bridge_rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ),
            gps_aid_dir: None,
            clock_trusted: true,
            build: Some(self.build.clone()),
        };
        let waits_for_fix = config.wait_for_fix;
        let bridge = end.bridge.clone();
        match Session::start(config, end.link, end.bridge, self.health(), self.settings.clone()) {
            Ok(session) => {
                tracing::info!(db = %path.display(), bluetooth, "capture started");
                self.capture = Some(path);
                self.summary = None;
                session.controls().show_sky(self.sky);
                let snapshots = session.snapshots();
                self.held = Held::Capturing { session, snapshots };
                Event::Started { waits_for_fix }
            }
            Err(Refused { reason, link }) => {
                let (why, refusal) = match &reason {
                    SessionRefusal::Store(error) => {
                        (wording::creating(&path, error), Refusal::Store)
                    }
                    SessionRefusal::Incompatible(core) => (
                        wording::incompatible(core.version, BRIDGE_VERSION, core.standing),
                        Refusal::Incompatible,
                    ),
                };
                tracing::warn!(why, "the capture did not start");
                self.say(TextLine::new(why, Tone::Fault));
                self.held = Held::Linked { link: *link, bridge };
                Event::Refused(refusal)
            }
        }
    }

    /// A new capture's path in the captures directory, created first, for the local second
    /// `utc_offset_s` from UTC now.
    fn capture_path(&self, utc_offset_s: i32) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.captures)
            .map_err(|error| wording::creating(&self.captures, &error))?;
        let utc = DateTime::<Utc>::from(SystemTime::now());
        let local = (utc + TimeDelta::seconds(i64::from(utc_offset_s))).naive_utc();
        Ok(self.captures.join(capture::dated_path(local)))
    }

    /// The capture file's name, of the capture running or the last.
    fn capture_file(&self) -> Option<String> {
        let path = self.capture.as_ref()?;
        Some(path.file_name()?.to_string_lossy().into_owned())
    }

    /// Where rows are placed: the bridge's receiver, then the phone's location.
    fn sources(&self) -> Sources {
        Sources {
            bridge: Some(Gps::bridged(DEFAULT_MAX_AGE)),
            platform: self.location.clone(),
            ..Sources::default()
        }
    }

    /// A fresh reader of the phone's health, for one watch or capture.
    fn health(&self) -> Option<HealthReader> {
        self.health.clone().map(|read| Box::new(move || read()) as HealthReader)
    }

    /// Stop any capture, committing its last batch, and close the link.
    async fn shut_down(&mut self) {
        self.close().await;
        self.at = At::NoBridge;
    }
}
