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
    HostBuild, Panicked, Refusal as SessionRefusal, Refused, Session, SessionConfig, SessionEnd,
};
use wartui_app::settings::{Link, Settings};
use wartui_app::upload::Endpoints;
use wartui_app::view::View;
use wartui_app::watch::Watch;
use wartui_bridge::pipe::Radio;
use wartui_bridge::{BridgeInfo, LinkHandle};
use wartui_core::engine::{Command, Snapshot};
use wartui_core::feed::FixFeed;
use wartui_core::gps::Gps;
use wartui_core::health::{Health, HealthReader};
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::store::StoreConfig;
use wartui_core::ubx;
use wartui_proto::link::BRIDGE_VERSION;

use crate::flow::{self, At, Effect, Event, Refusal};
use crate::intent::Intent;
use crate::link::{self, Simulator};
use crate::model::{AppModel, LinkModel, LinkOver, Numbered, TextLine, Tone, Wants};
use crate::scan::{self, ScanIntent, SummaryModel};
use crate::wording;

/// How long a notice stays.
const NOTICE_FOR: Duration = Duration::from_secs(8);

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
    loop {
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
        Held::Nothing | Held::Linked { .. } => std::future::pending().await,
    }
}

/// The task's state.
struct Core {
    radio: Option<Arc<dyn Radio>>,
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
    /// Why the last wait for the bridge ended without it, for the Device tab.
    not_ready: Option<String>,
    /// The capture running, or the last one.
    capture: Option<PathBuf>,
    /// The last capture stopped, for `Summary`.
    summary: Option<SummaryModel>,
    notice: Option<TextLine>,
    notice_until: Option<Instant>,
}

impl Core {
    fn new(deps: Deps, simulator: Simulator) -> Self {
        Self {
            radio: deps.radio,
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
            not_ready: None,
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
            device: Default::default(),
            scan: scan::model(stage, self.view.as_ref(), self.summary.as_ref()),
            map: Default::default(),
            captures: Default::default(),
            settings: Default::default(),
        }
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
        self.feed(Event::Intent(intent)).await;
    }

    /// Take what the held thing said.
    async fn heard(&mut self, heard: Heard) {
        match heard {
            Heard::Ready(waited) => self.ready(waited).await,
            Heard::Snapshot(true) => self.snapshot().await,
            Heard::Snapshot(false) => self.feed(Event::Ended).await,
            Heard::Stopped(ended) => self.stopped(*ended).await,
        }
    }

    /// A round of the wait for the bridge ended.
    async fn ready(&mut self, waited: ReadyWaited) {
        if let Held::Opening { notices, .. } = &mut self.held {
            for notice in notices.drain(..) {
                let (ReadyNotice::Pairing(text) | ReadyNotice::Through(text)) = notice;
                tracing::info!(text, "the wait for the bridge");
                self.waiting = Some(TextLine::new(text, Tone::Hint));
            }
        }
        match waited.ready {
            Ok(Some(info)) => {
                tracing::info!(firmware = info.fw_version, "the bridge announced itself");
                self.announced = Some(info);
                self.feed(Event::Announced).await;
            }
            // No bridge yet, and nothing new to say: another round.
            Ok(None) => {}
            Err(why @ (NotReady::Closed | NotReady::Incompatible(_))) => {
                let text = wording::not_ready(&why);
                tracing::warn!(text, "the wait for the bridge ended");
                self.say(TextLine::new(text.clone(), Tone::Fault));
                self.not_ready = Some(text);
                self.feed(Event::GaveUp).await;
            }
            // The transport retries: say why, and wait again.
            Err(why) => {
                let text = format!("link down: {}", wording::not_ready(&why));
                self.waiting = Some(TextLine::new(text, Tone::Warning));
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
            Effect::Open(opening) => self.open(&opening),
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

    /// Open `opening`'s link, and wait for the bridge on it.
    fn open(&mut self, opening: &flow::Opening) -> Option<Event> {
        let over = link::over(opening);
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
