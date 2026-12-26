//! UPDATE's work, all but the spawning: the download, and the task that holds the link while the
//! device and then the nodes update. `crate::app` spawns both and holds what they give back.
//!
//! **The download runs before the link moves.** It fetches the device's image when the offer has a
//! device step, and the node image for the boards of the nodes the offer names, as the view shows
//! them, while the watch still holds the link. With a device step, or with no view, as for an
//! incompatible device, it fetches every board's node image instead: the nodes step plans against
//! the nodes heard after the device comes back, which the view did not show behind. A node heard
//! on a board with no image is the plan's `NoImage` row and shows as skipped. The cache is
//! `firmware/` in the app's data directory (`Dirs::data`), pruned to this build's tag first, so a
//! phone keeps one release's images.
//!
//! **The device goes first** (`wartui_app::update::offer`). Its step is
//! `wartui_app::update::bridge::update`, the terminal's `update-device` on the link the app holds,
//! and a failed one ends the update: the nodes step needs a device that reads its messages. After
//! it the task reads the device again from the link, since the nodes are labeled on the board it
//! announces, and a device still incompatible, or one that did not come back, ends the update.
//! The device's own lines go to the log alone: they name its chips.
//!
//! **An incompatible device is updated from its problem** ([`Reached::Opened`]). No watch held a
//! link, so `crate::app` opens one to it and the task waits for its `Ready` first, taking an
//! incompatible one as the device reached: the device step runs over the frozen core.
//!
//! **The task owns the link as the watch does, and every way out gives it back**: a stop, a
//! closed link, no node heard and a run that ended. Only a panic loses it, which `crate::app`
//! reads from the join. A stop before anything is sent leaves every node as it was. A stop while
//! the device's image is sent aborts its session, and the device keeps its firmware. From
//! `Installing` until the nodes step starts, STOP is locked ([`words::STOP_LOCKED`]): the device
//! installs and confirms its image whatever the stop does, so `crate::app` refuses STOP while the
//! lock shows and sends the task none. Every stop the task receives was pressed while STOP was
//! unlocked, so none is discarded: one that arrives after `bridge::update` stopped reading it, as
//! when the device already runs the release or between `Install` and the lock showing, ends the
//! update before the nodes step. A stop during the nodes step cancels every session, so each node
//! is told and keeps a firmware that runs.
//!
//! **An update runs over a link held to one device.** A Bluetooth link opened with no device named
//! or remembered goes to the only one advertising, and after the device's reboot, a node restart or
//! a drop could reach another. Such a link is closed and opened again, named by the address the
//! device announced, before anything is sent ([`Pin`]). The phone may not pair on it: the operator
//! asked for an update, not a pairing. The task says whether the link it gives back is held so
//! ([`Updated::pinned`]): one with no address to pin to is given back as it came, and the next
//! UPDATE pins it.
//!
//! **The lines come from the task's progress, not the view**, which froze when the watch
//! stopped. Each node is labeled by its slot on the board the device announced, as the terminal
//! labels it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use wartui_app::export::node_name;
use wartui_app::ops::{self, NotReady};
use wartui_app::settings::Link;
use wartui_app::update::bridge;
use wartui_app::update::image::{BridgeImage, ImageError, NodeImage, has_node_image};
use wartui_app::update::nodes::{self, Action, Ended, Progress, Row};
use wartui_app::update::offer::NodeStep;
use wartui_app::update::release::{self, ReleaseError, Releases};
use wartui_app::view::NodeRow;
use wartui_bridge::ble::BleTransport;
use wartui_bridge::pipe::Radio;
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::spec::BridgeSpec;
use wartui_bridge::{BridgeCore, BridgeInfo, LinkHandle};
use wartui_core::ota::{Outcome, Phase};
use wartui_proto::bus::{Board, NodeBoard};
use wartui_proto::link::BRIDGE_VERSION;
use wartui_proto::mac::Mac;

use crate::device::{self, NodeUpdate, UpdateOutcome, UpdateRunning};
use crate::model::{TextLine, Tone};
use crate::wording::update as words;

/// The longest the update listens for the nodes before it plans, when a slot stays silent
/// ([`nodes::listen`]): an assigned node beats every 5 s, and the last of 14 is up about 10.5 s
/// after power-on (`crates/wartui/src/ota.rs`).
pub(crate) const LISTEN_FOR: Duration = Duration::from_secs(12);

/// How long the update waits for the device on a link opened again to pin it.
const PIN_WITHIN: Duration = Duration::from_secs(30);

/// How long the update waits for an incompatible device on the link opened to it.
const REACH_WITHIN: Duration = Duration::from_secs(30);

/// How long the update waits for the device's `Ready` after its step, when the link holds none:
/// a Bluetooth link still reconnecting.
const READY_AFTER: Duration = Duration::from_secs(30);

/// The directory in the app's data directory that caches release images.
pub(crate) const FIRMWARE_DIR: &str = "firmware";

/// Why the download failed.
#[derive(Debug)]
pub(crate) enum DownloadError {
    /// An asset could not be had.
    Release(ReleaseError),
    /// An image downloaded is not one the device or a node takes.
    Image(ImageError),
    /// The download panicked.
    Panicked,
}

/// The boards the download fetches for: those of the rows in `rows` that `steps` names, with an
/// image, each once.
pub(crate) fn boards(steps: &[NodeStep], rows: &[NodeRow]) -> Vec<Board> {
    let mut boards: Vec<Board> = steps
        .iter()
        .filter_map(|step| rows.iter().find(|row| row.slot.index == step.slot.index))
        .filter_map(|row| row.board)
        .filter(|board| has_node_image(*board))
        .collect();
    boards.sort_by_key(|board| board.as_u8());
    boards.dedup();
    boards
}

/// Every board a release has a node image for.
pub(crate) fn every_board() -> Vec<Board> {
    [Board::Esp32c5, Board::Esp32c6, Board::Esp32p4]
        .into_iter()
        .filter(|board| release::node_asset(*board).is_some())
        .collect()
}

/// The images an update sends.
#[derive(Debug)]
pub(crate) struct Images {
    /// The device's, when the offer has a device step.
    pub(crate) device: Option<BridgeImage>,
    /// A node image for each board fetched.
    pub(crate) nodes: HashMap<Board, NodeImage>,
}

/// Release `tag`'s images, from `releases` or `cache`, checked: the device's when `device`, and
/// the node image for each of `boards`. Prunes the cache to `tag` first. Blocks on the network.
///
/// # Errors
/// An asset could not be had, or is not the image it is named for.
pub(crate) fn download(
    releases: &Releases,
    tag: &str,
    cache: &Path,
    device: bool,
    boards: &[Board],
) -> Result<Images, DownloadError> {
    for removed in release::prune(cache, tag) {
        tracing::info!(path = %removed.display(), "removed an earlier release's images");
    }
    let device = if device {
        let asset = release::BRIDGE_APP_ASSET;
        let cached = release::fetch(releases, tag, asset, cache).map_err(DownloadError::Release)?;
        let image = BridgeImage::parse(cached.into_bytes()).map_err(DownloadError::Image)?;
        tracing::info!("device image ready");
        Some(image)
    } else {
        None
    };
    let mut images = HashMap::new();
    for &board in boards {
        let Some(asset) = release::node_asset(board) else { continue };
        let cached = release::fetch(releases, tag, asset, cache).map_err(DownloadError::Release)?;
        let image = NodeImage::parse(cached.into_bytes()).map_err(DownloadError::Image)?;
        tracing::info!(?board, version = %image.version(), "node image ready");
        images.insert(board, image);
    }
    Ok(Images { device, nodes: images })
}

/// What opens the link again, held to the device it reached: the phone's radio, and where the
/// settings remember the device.
pub(crate) struct Pin {
    pub(crate) radio: Arc<dyn Radio>,
    pub(crate) memory: BridgeMemory,
}

/// How the task reached the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reached {
    /// It announced itself on a watch's link.
    Announced,
    /// The link was opened to an incompatible device's problem, and its `Ready` is still to come.
    Opened,
}

/// What the update task runs on.
pub(crate) struct Job {
    pub(crate) link: LinkHandle,
    /// What the link reaches the device over.
    pub(crate) over: Link,
    /// The device as the link last announced it.
    pub(crate) bridge: Option<BridgeInfo>,
    pub(crate) reached: Reached,
    pub(crate) images: Images,
    /// What pins the link first, when it is not held to one device.
    pub(crate) pin: Option<Pin>,
}

/// What the update task gives back.
#[derive(Debug)]
pub(crate) struct Updated {
    /// The link, or `None` when it was closed to pin it and none opened again.
    pub(crate) link: Option<LinkHandle>,
    /// The device as the link last announced it.
    pub(crate) bridge: Option<BridgeInfo>,
    /// The link is held to one device: opened again by [`Pin`], or held so when the task started,
    /// with no `Pin` given.
    pub(crate) pinned: bool,
    /// The device's core, when the link it gives back last heard an incompatible device.
    pub(crate) incompatible: Option<BridgeCore>,
    pub(crate) outcome: UpdateOutcome,
}

/// Update the device when `job` carries its image, then the nodes behind, over `job`'s link,
/// pinning it first when it carries a `Pin`. Stops when `stop` turns true or its sender drops, as
/// the module's `//!` says, and publishes each change on `progress`.
pub(crate) async fn run(
    job: Job,
    mut stop: watch::Receiver<bool>,
    progress: watch::Sender<UpdateRunning>,
) -> Updated {
    let Job { link, over, bridge, reached, images, pin } = job;
    let said = |text: &str, tone| UpdateOutcome::said(TextLine::new(text, tone));
    let (mut link, mut bridge) = match pin {
        Some(pin) => {
            progress.send_modify(|running| running.step = step(words::PINNING));
            match pinned(link, bridge.as_ref(), pin, &mut stop).await {
                Ok(pinned) => pinned,
                Err(unpinned) => {
                    let Unpinned { link, pinned, outcome } = *unpinned;
                    return Updated { link, bridge, pinned, incompatible: None, outcome };
                }
            }
        }
        None => (link, bridge),
    };
    // Past the pin, the link is held to one device.
    let give_back = |link: LinkHandle, bridge: Option<BridgeInfo>, outcome| {
        let incompatible = link.incompatible();
        let bridge = link.announced().cloned().or(bridge);
        Updated { link: Some(link), bridge, pinned: true, incompatible, outcome }
    };

    if reached == Reached::Opened {
        progress.send_modify(|running| running.step = step(words::PINNING));
        let notice = &mut |_| {};
        let waited = tokio::select! {
            waited = ops::ready(&mut link, over, REACH_WITHIN, ops::REPLY_TIMEOUT, notice) => waited,
            () = stopped(&mut stop) => {
                return give_back(link, bridge, said(words::STOPPED_NOTHING_SENT, Tone::Warning));
            }
        };
        match waited.ready {
            Ok(Some(info)) => bridge = Some(info),
            // The device step runs over the frozen core.
            Err(NotReady::Incompatible(_)) => {}
            Ok(None) => {
                tracing::warn!("the device did not answer on the link opened to update it");
                return give_back(link, bridge, said(words::NOT_REACHED, Tone::Fault));
            }
            Err(why) => {
                tracing::warn!(why = crate::wording::not_ready(&why), "the link opened to update");
                return give_back(link, bridge, said(words::NOT_REACHED, Tone::Fault));
            }
        }
    }

    let mut device = None;
    if let Some(image) = &images.device {
        match device_step(&mut link, over, bridge.as_ref(), image, &mut stop, &progress).await {
            Ok((info, line)) => {
                bridge = Some(info);
                device = Some(line);
            }
            Err(outcome) => return give_back(link, bridge, *outcome),
        }
        // A stop the device step did not take is honored below (the module's `//!`).
        progress.send_modify(|running| running.stop_lock = None);
    }
    let device_ran = device.is_some();
    let said = |text: &str, tone| said(text, tone).with_device(device.clone());

    let board = bridge.as_ref().map_or(NodeBoard::NoCarrier, |bridge| bridge.node_board);
    progress.send_modify(|running| {
        running.step = step(words::LISTENING);
        running.notice_line = None;
    });
    let heard = tokio::select! {
        heard = nodes::listen(&mut link, LISTEN_FOR, &[]) => heard,
        () = stopped(&mut stop) => {
            return give_back(link, bridge, said(words::stopped_early(device_ran), Tone::Warning));
        }
    };
    let Ok(heard) = heard else {
        return give_back(link, bridge, said(words::closed_early(device_ran), Tone::Warning));
    };
    let targets = match nodes::select(&heard, &[]) {
        Ok(targets) => targets,
        Err(error) => {
            return give_back(link, bridge, said(words::select(error, device_ran), Tone::Warning));
        }
    };
    let plan = nodes::Plan::of(targets, images.nodes, false);
    let mut nodes = Nodes::of(plan.rows(), board, progress.borrow().device.clone());
    progress.send_replace(nodes.running(step(&words::sending(plan.chosen()))));
    tracing::info!(chosen = plan.chosen(), heard = plan.rows().len(), "updating the nodes");

    let ended = nodes::run(&mut link, &plan, stopped(&mut stop), |said| {
        if nodes.take(&said) {
            progress.send_replace(nodes.running(nodes.step.clone()));
        }
    })
    .await;
    log(&ended);
    let outcome = device::outcome(&ended, nodes.restart.as_ref(), &nodes.labels(), device);
    give_back(link, bridge, outcome)
}

/// The device's step: `image` sent over `link`, and the device read again once it runs it. Its
/// announcement and the outcome's device line, or the outcome that ends the update.
async fn device_step(
    link: &mut LinkHandle,
    over: Link,
    bridge: Option<&BridgeInfo>,
    image: &BridgeImage,
    stop: &mut watch::Receiver<bool>,
    progress: &watch::Sender<UpdateRunning>,
) -> Result<(BridgeInfo, TextLine), Box<UpdateOutcome>> {
    let reached = link.reached().copied();
    let running = match bridge {
        Some(bridge) => bridge.image,
        None => reached.and_then(|core| core.image),
    };
    let from = bridge.map(|bridge| bridge.version).or(reached.map(|core| core.version));
    let mut line = DeviceLine {
        versions: from.map_or_else(
            || BRIDGE_VERSION.to_string(),
            |from| words::versions(from, Some(BRIDGE_VERSION)),
        ),
        state: words::action(Action::Update, None),
        percent: None,
    };
    progress.send_modify(|running| {
        running.step = step(words::UPDATING_DEVICE);
        running.device = Some(line.shown());
        running.notice_line = Some(line.text());
    });
    tracing::info!(?from, to = %BRIDGE_VERSION, "updating the device");
    let say = |said: bridge::Progress| {
        match &said {
            bridge::Progress::Line(bridge::Line::Fault(text)) => {
                tracing::warn!(text, "the device said");
            }
            bridge::Progress::Line(bridge::Line::Radio(text) | bridge::Line::Log(text)) => {
                tracing::info!(text, "the device said");
            }
            _ => {}
        }
        let Some((state, percent)) = words::device_progress(&said) else { return };
        (line.state, line.percent) = (state, percent);
        let shown = line.shown();
        let text = line.text();
        let locks = said == bridge::Progress::Installing;
        progress.send_if_modified(|running| {
            let changed = running.device.as_ref() != Some(&shown) || locks;
            running.device = Some(shown);
            running.notice_line = Some(text);
            if locks {
                running.stop_lock = Some(TextLine::new(words::STOP_LOCKED, Tone::Hint));
            }
            changed
        });
    };
    let failed = |failed: &bridge::Failed| {
        let tone = match failed {
            bridge::Failed::Stopped => Tone::Warning,
            _ => Tone::Fault,
        };
        let device = TextLine::new(words::device_failed(failed), tone);
        let outcome = UpdateOutcome::said(TextLine::new(words::NODES_NOT_RUN, Tone::Warning));
        Box::new(outcome.with_device(Some(device)))
    };
    let updated = match bridge::update(link, over, running, image, false, stopped(stop), say).await
    {
        Ok(updated) => updated,
        Err(error) => {
            tracing::warn!(%error, "the device's update failed");
            return Err(failed(&error));
        }
    };
    tracing::info!(?updated, "the device's update ended");
    let now = match (link.incompatible(), link.announced().cloned()) {
        (Some(core), _) => Err(core),
        (None, Some(info)) => Ok(info),
        (None, None) => {
            let notice = &mut |_| {};
            match ops::ready(link, over, READY_AFTER, ops::REPLY_TIMEOUT, notice).await.ready {
                Ok(Some(info)) => Ok(info),
                Err(NotReady::Incompatible(core)) => Err(core),
                Ok(None) | Err(_) => {
                    tracing::warn!("the device did not come back after its update");
                    return Err(failed(&bridge::Failed::NotBack));
                }
            }
        }
    };
    let version = now.as_ref().map_or_else(|core| core.version, |info| info.version);
    let device = match updated {
        bridge::Updated::Installed => TextLine::new(words::device_confirmed(version), Tone::Ok),
        bridge::Updated::AlreadyCurrent => {
            line.state = words::action(Action::Same(version), None);
            progress.send_modify(|running| {
                running.device = Some(line.shown());
                running.notice_line = Some(line.text());
            });
            TextLine::new(words::device_current(version), Tone::Hint)
        }
    };
    match now {
        Ok(info) => Ok((info, device)),
        // The problem the app shows says what the device runs.
        Err(core) => {
            tracing::warn!(version = %core.version, "the device is incompatible after its update");
            let outcome = UpdateOutcome::said(TextLine::new(words::NODES_NOT_RUN, Tone::Warning));
            Err(Box::new(outcome.with_device(Some(device))))
        }
    }
}

/// The device's line while its step runs.
struct DeviceLine {
    versions: String,
    state: String,
    percent: Option<u8>,
}

impl DeviceLine {
    /// The line's text: `0.6.0 -> 0.7.0  41%`. The notification's line too.
    fn text(&self) -> String {
        format!("{}  {}", self.versions, self.state)
    }

    /// The line as the model shows it.
    fn shown(&self) -> NodeUpdate {
        NodeUpdate {
            label: words::DEVICE.to_owned(),
            line: TextLine::new(self.text(), Tone::Text),
            percent: self.percent,
        }
    }
}

/// Why the link could not be pinned: the link, if one is open, whether it is the one opened again,
/// and the outcome.
struct Unpinned {
    link: Option<LinkHandle>,
    pinned: bool,
    outcome: UpdateOutcome,
}

/// `link` closed and opened again, named by `bridge`'s address, once the device announces itself
/// on it.
async fn pinned(
    link: LinkHandle,
    bridge: Option<&BridgeInfo>,
    pin: Pin,
    stop: &mut watch::Receiver<bool>,
) -> Result<(LinkHandle, Option<BridgeInfo>), Box<Unpinned>> {
    let not_reopened = || UpdateOutcome::said(TextLine::new(words::NOT_REOPENED, Tone::Fault));
    let Some(mac) = bridge.map(|bridge| bridge.mac) else {
        let unpinned = Unpinned { link: Some(link), pinned: false, outcome: not_reopened() };
        return Err(Box::new(unpinned));
    };
    link.close().await;
    let opened = BleTransport::with_spec(pin.radio, BridgeSpec::Mac(mac))
        .remember_in(pin.memory)
        .may_pair(false)
        .start();
    let mut link = match opened {
        Ok(link) => link,
        Err(error) => {
            tracing::warn!(%error, "opening the link again to pin it");
            return Err(Box::new(Unpinned { link: None, pinned: false, outcome: not_reopened() }));
        }
    };
    let notice = &mut |_| {};
    let waited = tokio::select! {
        waited = ops::ready(&mut link, Link::Bluetooth, PIN_WITHIN, ops::REPLY_TIMEOUT, notice) => waited,
        () = stopped(stop) => {
            let outcome = UpdateOutcome::said(TextLine::new(words::STOPPED_NOTHING_SENT, Tone::Warning));
            return Err(Box::new(Unpinned { link: Some(link), pinned: true, outcome }));
        }
    };
    match waited.ready {
        Ok(Some(info)) => Ok((link, Some(info))),
        Ok(None) => {
            tracing::warn!("the device did not answer on the pinned link");
            Err(Box::new(Unpinned { link: Some(link), pinned: true, outcome: not_reopened() }))
        }
        Err(why) => {
            tracing::warn!(why = crate::wording::not_ready(&why), "the pinned link");
            Err(Box::new(Unpinned { link: Some(link), pinned: true, outcome: not_reopened() }))
        }
    }
}

/// Resolves once `stop` turns true, or its sender drops.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

/// The step line `text` reads.
fn step(text: &str) -> TextLine {
    TextLine::new(text, Tone::Hint)
}

/// The step while the release downloads.
pub(crate) fn downloading() -> UpdateRunning {
    UpdateRunning {
        step: step(words::DOWNLOADING),
        nodes: Vec::new(),
        stop_lock: None,
        device: None,
        notice_line: None,
    }
}

/// Log how the run ended.
fn log(ended: &Ended) {
    for (node, outcome) in &ended.outcomes {
        match outcome {
            Outcome::Done(version) => {
                tracing::info!(node = %wartui_proto::mac::short(node), %version, "updated")
            }
            Outcome::RadioOff(version) => {
                let node = wartui_proto::mac::short(node);
                tracing::warn!(%node, %version, "updated, with its radio off");
            }
            Outcome::Failed(failure) => {
                tracing::warn!(node = %wartui_proto::mac::short(node), %failure, "not updated");
            }
        }
    }
    if let Some(cut) = ended.cut_short {
        tracing::warn!(?cut, "the update ended early");
    }
}

/// Each node's line as the run goes, the restart's warning, and the device's line from its step.
struct Nodes {
    step: TextLine,
    lines: Vec<NodeLine>,
    restart: Option<Progress>,
    device: Option<NodeUpdate>,
}

/// One node's line.
struct NodeLine {
    node: Mac,
    label: String,
    /// Where it sorts: by slot, and a node in none last.
    order: (u8, Mac),
    versions: String,
    state: String,
    tone: Tone,
    percent: Option<u8>,
    /// The plan updates it.
    chosen: bool,
    /// Its update is done.
    done: bool,
}

impl Nodes {
    /// A line for each of `rows`, labeled on `board`, in slot order, beside the device's `device`.
    fn of(rows: &[Row], board: NodeBoard, device: Option<NodeUpdate>) -> Self {
        let mut lines: Vec<NodeLine> = rows
            .iter()
            .map(|row| {
                let node = row.target.node;
                let chosen = matches!(row.action, Action::Update | Action::Confirm);
                let to = chosen.then_some(row.image).flatten();
                NodeLine {
                    node,
                    label: node_name(board, row.target.slot, &node),
                    order: (row.target.slot.map_or(u8::MAX, |slot| slot.as_u8()), node),
                    versions: words::versions(row.target.caps.version, to),
                    state: words::action(row.action, row.image),
                    tone: if chosen { Tone::Text } else { Tone::Hint },
                    percent: None,
                    chosen,
                    done: false,
                }
            })
            .collect();
        lines.sort_by_key(|line| line.order);
        Self { step: TextLine::new("", Tone::Hint), lines, restart: None, device }
    }

    /// Fold `progress` in. `true` when a line or the step changed.
    fn take(&mut self, progress: &Progress) -> bool {
        match progress {
            Progress::Node { node, progress } => {
                let Some(line) = self.line(node) else { return false };
                let (state, percent) = words::phase(*progress);
                let changed = line.state != state || line.percent != percent;
                (line.state, line.percent) = (state, percent);
                line.done |= progress.phase == Phase::Done;
                changed
            }
            Progress::FleetEnded { outcomes } => {
                for (node, outcome) in outcomes {
                    if let Some(line) = self.line(node) {
                        line.state = words::node_outcome(outcome);
                        line.percent = None;
                        line.done = matches!(outcome, Outcome::Done(_));
                        line.tone = match outcome {
                            Outcome::Done(_) => Tone::Ok,
                            Outcome::RadioOff(_) | Outcome::Failed(_) => Tone::Fault,
                        };
                    }
                }
                true
            }
            Progress::Restarting => {
                self.step = step(words::RESTARTING);
                true
            }
            Progress::RestartFailed(_) | Progress::RestartSkipped { .. } => {
                self.restart = Some(progress.clone());
                false
            }
            Progress::ScanNotStopped => {
                tracing::warn!("the device did not report its scan stopped; the update goes on");
                false
            }
            Progress::Fleet { .. } | Progress::Cached { .. } | Progress::Restarted => false,
        }
    }

    fn line(&mut self, node: &Mac) -> Option<&mut NodeLine> {
        self.lines.iter_mut().find(|line| line.node == *node)
    }

    /// Each node's label, by its address.
    fn labels(&self) -> HashMap<Mac, String> {
        self.lines.iter().map(|line| (line.node, line.label.clone())).collect()
    }

    /// The update running, at `step`.
    fn running(&mut self, step: TextLine) -> UpdateRunning {
        self.step = step.clone();
        let nodes = self
            .lines
            .iter()
            .map(|line| NodeUpdate {
                label: line.label.clone(),
                line: TextLine::new(format!("{}  {}", line.versions, line.state), line.tone),
                percent: line.percent,
            })
            .collect();
        let chosen = self.lines.iter().filter(|line| line.chosen).count();
        let done = self.lines.iter().filter(|line| line.chosen && line.done).count();
        let percent = self.lines.iter().filter_map(|line| line.percent).min();
        UpdateRunning {
            step,
            nodes,
            stop_lock: None,
            device: self.device.clone(),
            notice_line: Some(words::nodes_notice(done, chosen, percent)),
        }
    }
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt as _;
    use futures_util::future::BoxFuture;
    use futures_util::stream::BoxStream;
    use wartui_bridge::pipe::{Connected, RadioError, RadioTraits, Recalled, Sighting};
    use wartui_bridge::sim::{SimConfig, SimTransport};
    use wartui_proto::bus::{Capabilities, Slot, Version};

    use super::*;

    /// A radio whose scans hear nothing and whose connects never answer.
    #[derive(Debug)]
    struct Quiet;

    impl Radio for Quiet {
        fn traits(&self) -> RadioTraits {
            RadioTraits { pairs_on_connect: true, macos: false }
        }

        fn recall<'a>(
            &'a self,
            _key: &'a str,
        ) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
            Box::pin(async { Ok(None) })
        }

        fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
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

    fn pin() -> Pin {
        Pin { radio: Arc::new(Quiet), memory: BridgeMemory::none() }
    }

    /// A simulated link, and the device it announced.
    async fn announced() -> (LinkHandle, BridgeInfo) {
        let mut link = SimTransport::new(SimConfig::default()).start().expect("the simulator");
        let notice = &mut |_| {};
        let waited = ops::ready(&mut link, Link::Usb, PIN_WITHIN, ops::REPLY_TIMEOUT, notice).await;
        let info = waited.ready.expect("no failure").expect("an announcement");
        (link, info)
    }

    /// A job on `link`, a watch's, with `images`.
    fn job(link: LinkHandle, bridge: Option<BridgeInfo>, images: Images, pin: Option<Pin>) -> Job {
        Job { link, over: Link::Usb, bridge, reached: Reached::Announced, images, pin }
    }

    /// Run the update on `link` with no images, stopped before it starts.
    async fn run_stopped(
        link: LinkHandle,
        bridge: Option<BridgeInfo>,
        pin: Option<Pin>,
    ) -> Updated {
        let (_stop, stopped) = watch::channel(true);
        let (progress, _) = watch::channel(downloading());
        let images = Images { device: None, nodes: HashMap::new() };
        run(job(link, bridge, images, pin), stopped, progress).await
    }

    #[tokio::test(start_paused = true)]
    async fn update_gives_back_link_unpinned_when_device_has_not_announced() {
        // With no address to pin to, the link comes back as it came.
        let (link, _) = announced().await;
        let updated = run_stopped(link, None, Some(pin())).await;
        assert!(!updated.pinned);
        assert_eq!(updated.outcome.line.text, words::NOT_REOPENED);
        updated.link.expect("the link given back").close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn update_gives_back_link_pinned_when_stopped_on_link_opened_again() {
        let (link, info) = announced().await;
        let updated = run_stopped(link, Some(info), Some(pin())).await;
        assert!(updated.pinned);
        assert_eq!(updated.outcome.line.text, words::STOPPED_NOTHING_SENT);
        updated.link.expect("the link opened again").close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn update_gives_back_link_pinned_when_device_step_ran() {
        use wartui_app::update::image::BRIDGE_PROJECT;
        use wartui_app::update::testing::{P4_APP_HEADER, fixture_with};
        use wartui_bridge::sim::{SimBoot, SimBridgeUpdate};

        let update = SimBridgeUpdate { running: [0x22; 32], boots: SimBoot::Sent, aborts: None };
        let config = SimConfig {
            node_count: 1,
            bridge_version: wartui_proto::bus::Version::new(BRIDGE_VERSION.major, 0, 0),
            bridge_update: Some(update),
            ..SimConfig::default()
        };
        let mut link = SimTransport::new(config).start().expect("the simulator");
        let notice = &mut |_| {};
        let waited = ops::ready(&mut link, Link::Usb, PIN_WITHIN, ops::REPLY_TIMEOUT, notice).await;
        let info = waited.ready.expect("no failure").expect("an announcement");
        let bytes =
            fixture_with(P4_APP_HEADER, BRIDGE_PROJECT, &BRIDGE_VERSION.to_string(), 0x1000);
        let image = BridgeImage::parse(bytes).expect("a device image");
        let digest = image.digest();
        let images = Images { device: Some(image), nodes: HashMap::new() };
        let (_stop, stopped) = watch::channel(false);
        let (progress, _) = watch::channel(downloading());
        let updated = run(job(link, Some(info), images, None), stopped, progress).await;
        assert!(updated.pinned);
        assert_eq!(updated.incompatible, None);
        let device = updated.outcome.device.map(|line| line.text);
        assert_eq!(device, Some(words::device_confirmed(BRIDGE_VERSION)));
        assert_eq!(updated.bridge.and_then(|bridge| bridge.image), Some(digest));
        updated.link.expect("the link given back").close().await;
    }

    #[tokio::test(start_paused = true)]
    async fn update_runs_no_nodes_step_when_stopped_while_device_was_already_current() {
        use wartui_app::update::image::BRIDGE_PROJECT;
        use wartui_app::update::testing::{P4_APP_HEADER, fixture_with};
        use wartui_bridge::sim::{SimBoot, SimBridgeUpdate};

        // The device already runs the release, so no install locks STOP: a stop the app took
        // then is the operator's, and ends the update before the nodes step.
        let bytes =
            fixture_with(P4_APP_HEADER, BRIDGE_PROJECT, &BRIDGE_VERSION.to_string(), 0x1000);
        let image = BridgeImage::parse(bytes).expect("a device image");
        let update =
            SimBridgeUpdate { running: image.digest(), boots: SimBoot::Sent, aborts: None };
        let config =
            SimConfig { node_count: 1, bridge_update: Some(update), ..SimConfig::default() };
        let mut link = SimTransport::new(config).start().expect("the simulator");
        let notice = &mut |_| {};
        let waited = ops::ready(&mut link, Link::Usb, PIN_WITHIN, ops::REPLY_TIMEOUT, notice).await;
        let info = waited.ready.expect("no failure").expect("an announcement");
        let images = Images { device: Some(image), nodes: HashMap::new() };
        let (_stop, stopped) = watch::channel(true);
        let (progress, _) = watch::channel(downloading());
        let updated = run(job(link, Some(info), images, None), stopped, progress).await;
        assert_eq!(updated.outcome.line.text, words::STOPPED_NO_NODE);
        let device = updated.outcome.device.map(|line| line.text);
        assert_eq!(device, Some(words::device_current(BRIDGE_VERSION)));
        updated.link.expect("the link given back").close().await;
    }

    /// A plan's row for the node at `last` in slot `index` of bus A, on 0.1.0, doing `action`.
    fn row(last: u8, index: u8, action: Action) -> Row {
        let caps = Capabilities {
            version: Version::new(0, 1, 0),
            board: Board::Esp32c5,
            five_ghz: true,
            trial: false,
            radio_off: false,
        };
        let target =
            nodes::Target { node: [0x02, 0, 0, 0, 0, last], caps, slot: Slot::new(0, index) };
        Row { target, image: Some(Version::new(0, 2, 0)), action }
    }

    /// Where a node's session stands: `phase`, with `acked` of 100 bytes held.
    fn node(last: u8, phase: Phase, acked: u32) -> Progress {
        let progress = wartui_core::ota::Progress { phase, acked, total: 100 };
        Progress::Node { node: [0x02, 0, 0, 0, 0, last], progress }
    }

    /// The notification's line of `nodes` at the nodes step.
    fn notice(nodes: &mut Nodes) -> Option<String> {
        nodes.running(step(&words::sending(2))).notice_line
    }

    #[test]
    fn nodes_notice_line_counts_done_of_chosen_nodes_when_rows_are_skipped() {
        let same = Action::Same(Version::new(0, 2, 0));
        let rows = [row(1, 0, Action::Update), row(2, 1, Action::Confirm), row(3, 2, same)];
        let mut nodes = Nodes::of(&rows, NodeBoard::Carrier14, None);
        assert_eq!(notice(&mut nodes).as_deref(), Some("0 of 2 done"));
        nodes.take(&node(2, Phase::Done, 100));
        assert_eq!(notice(&mut nodes).as_deref(), Some("1 of 2 done"));
        let ended = vec![([0x02, 0, 0, 0, 0, 1], Outcome::Done(Version::new(0, 2, 0)))];
        nodes.take(&Progress::FleetEnded { outcomes: ended });
        assert_eq!(notice(&mut nodes).as_deref(), Some("2 of 2 done"));
    }

    #[test]
    fn nodes_line_faults_and_counts_no_node_done_when_its_radio_is_off() {
        let mut nodes = Nodes::of(&[row(1, 0, Action::Update)], NodeBoard::Carrier14, None);
        nodes.take(&node(1, Phase::RadioOff, 100));
        assert_eq!(notice(&mut nodes).as_deref(), Some("0 of 1 done"));
        let ended = vec![([0x02, 0, 0, 0, 0, 1], Outcome::RadioOff(Version::new(0, 2, 0)))];
        nodes.take(&Progress::FleetEnded { outcomes: ended });
        assert_eq!(notice(&mut nodes).as_deref(), Some("0 of 1 done"));
        assert_eq!(nodes.lines[0].tone, Tone::Fault);
    }

    #[test]
    fn nodes_notice_line_takes_lowest_percent_when_nodes_are_sent_their_image() {
        let rows = [row(1, 0, Action::Update), row(2, 1, Action::Update)];
        let mut nodes = Nodes::of(&rows, NodeBoard::Carrier14, None);
        nodes.take(&node(1, Phase::Streaming, 63));
        nodes.take(&node(2, Phase::Streaming, 41));
        assert_eq!(notice(&mut nodes).as_deref(), Some("0 of 2 done, 41%"));
    }

    #[test]
    fn nodes_notice_line_drops_percent_when_no_node_is_sent_its_image() {
        let rows = [row(1, 0, Action::Update), row(2, 1, Action::Update)];
        let mut nodes = Nodes::of(&rows, NodeBoard::Carrier14, None);
        nodes.take(&node(1, Phase::Streaming, 63));
        nodes.take(&node(1, Phase::Committing, 100));
        nodes.take(&node(2, Phase::AwaitConfirm, 100));
        assert_eq!(notice(&mut nodes).as_deref(), Some("0 of 2 done"));
    }

    #[tokio::test(start_paused = true)]
    async fn update_gives_back_link_pinned_when_no_pin_is_given() {
        let (link, info) = announced().await;
        let updated = run_stopped(link, Some(info), None).await;
        assert!(updated.pinned);
        assert_eq!(updated.outcome.line.text, words::STOPPED_NOTHING_SENT);
        updated.link.expect("the link given back").close().await;
    }
}
