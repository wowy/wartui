//! UPDATE's work, all but the spawning: the download, and the task that holds the link while the
//! nodes update. `crate::app` spawns both and holds what they give back.
//!
//! **The download runs before the link moves.** It fetches for the boards of the nodes the offer
//! names, as the view shows them, while the watch still holds the link. A listen comes later, so
//! a node heard then on a board with no image is the plan's `NoImage` row and shows as skipped.
//! The cache is `firmware/` in the app's data directory (`Dirs::data`), pruned to this build's
//! tag first, so a phone keeps one release's images.
//!
//! **The task owns the link as the watch does, and every way out gives it back**: a stop, a
//! closed link, no node heard and a run that ended. Only a panic loses it, which `crate::app`
//! reads from the join. A stop before anything is sent leaves every node as it was. A stop during
//! the nodes step cancels every session, so each node is told and keeps a firmware that runs.
//!
//! **An update runs over a link held to one device.** A Bluetooth link opened with no device named
//! or remembered goes to the only one advertising, and after a node restart or a drop could reach
//! another. Such a link is closed and opened again, named by the address the device announced,
//! before anything is sent ([`Pin`]). The phone may not pair on it: the operator asked for an
//! update, not a pairing. The task says whether the link it gives back is held so
//! ([`Updated::pinned`]): one with no address to pin to is given back as it came, and the next
//! UPDATE pins it.
//!
//! **The nodes' lines come from the task's progress, not the view**, which froze when the watch
//! stopped. Each node is labeled by its slot on the board the device announced, as the terminal
//! labels it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use wartui_app::export::node_name;
use wartui_app::ops;
use wartui_app::settings::Link;
use wartui_app::update::image::{ImageError, NodeImage, has_node_image};
use wartui_app::update::nodes::{self, Action, Ended, Progress, Row};
use wartui_app::update::offer::NodeStep;
use wartui_app::update::release::{self, ReleaseError, Releases};
use wartui_app::view::NodeRow;
use wartui_bridge::ble::BleTransport;
use wartui_bridge::pipe::Radio;
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::spec::BridgeSpec;
use wartui_bridge::{BridgeInfo, LinkHandle};
use wartui_core::ota::Outcome;
use wartui_proto::bus::{Board, NodeBoard};
use wartui_proto::mac::Mac;

use crate::device::{self, NodeUpdate, UpdateOutcome, UpdateRunning};
use crate::model::{TextLine, Tone};
use crate::wording::update as words;

/// How long the update listens for the nodes before it plans: an assigned node beats every 5 s,
/// and the last of 14 is up about 10.5 s after power-on (`crates/wartui/src/ota.rs`).
pub(crate) const LISTEN_FOR: Duration = Duration::from_secs(12);

/// How long the update waits for the device on a link opened again to pin it.
const PIN_WITHIN: Duration = Duration::from_secs(30);

/// The directory in the app's data directory that caches release images.
pub(crate) const FIRMWARE_DIR: &str = "firmware";

/// Why the download failed.
#[derive(Debug)]
pub(crate) enum DownloadError {
    /// An asset could not be had.
    Release(ReleaseError),
    /// The node image downloaded is not one a node takes.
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

/// Release `tag`'s node image for each of `boards`, from `releases` or `cache`, checked. Prunes
/// the cache to `tag` first. Blocks on the network.
///
/// # Errors
/// An asset could not be had, or is not a node image.
pub(crate) fn download(
    releases: &Releases,
    tag: &str,
    cache: &Path,
    boards: &[Board],
) -> Result<HashMap<Board, NodeImage>, DownloadError> {
    for removed in release::prune(cache, tag) {
        tracing::info!(path = %removed.display(), "removed an earlier release's images");
    }
    let mut images = HashMap::new();
    for &board in boards {
        let Some(asset) = release::node_asset(board) else { continue };
        let cached = release::fetch(releases, tag, asset, cache).map_err(DownloadError::Release)?;
        let image = NodeImage::parse(cached.into_bytes()).map_err(DownloadError::Image)?;
        tracing::info!(?board, version = %image.version(), "node image ready");
        images.insert(board, image);
    }
    Ok(images)
}

/// What opens the link again, held to the device it reached: the phone's radio, and where the
/// settings remember the device.
pub(crate) struct Pin {
    pub(crate) radio: Arc<dyn Radio>,
    pub(crate) memory: BridgeMemory,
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
    pub(crate) outcome: UpdateOutcome,
}

/// Update the nodes behind over `link`, from `images`, pinning it first when `pin` is given.
/// Stops when `stop` turns true or its sender drops, and publishes each change on `progress`.
pub(crate) async fn run(
    link: LinkHandle,
    bridge: Option<BridgeInfo>,
    images: HashMap<Board, NodeImage>,
    pin: Option<Pin>,
    mut stop: watch::Receiver<bool>,
    progress: watch::Sender<UpdateRunning>,
) -> Updated {
    let said = |text: &str, tone| UpdateOutcome::said(TextLine::new(text, tone));
    let (mut link, bridge) = match pin {
        Some(pin) => {
            progress.send_modify(|running| running.step = step(words::PINNING));
            match pinned(link, bridge.as_ref(), pin, &mut stop).await {
                Ok(pinned) => pinned,
                Err(unpinned) => {
                    let Unpinned { link, pinned, outcome } = *unpinned;
                    return Updated { link, bridge, pinned, outcome };
                }
            }
        }
        None => (link, bridge),
    };
    let board = bridge.as_ref().map_or(NodeBoard::NoCarrier, |bridge| bridge.node_board);
    // Past the pin, the link is held to one device.
    let give_back = |link: LinkHandle, outcome| {
        let bridge = link.announced().cloned().or_else(|| bridge.clone());
        Updated { link: Some(link), bridge, pinned: true, outcome }
    };

    progress.send_modify(|running| running.step = step(words::LISTENING));
    let heard = tokio::select! {
        heard = nodes::listen(&mut link, LISTEN_FOR) => heard,
        () = stopped(&mut stop) => {
            return give_back(link, said(words::STOPPED_NOTHING_SENT, Tone::Warning));
        }
    };
    let Ok(heard) = heard else {
        return give_back(link, said(words::CLOSED_NOTHING_SENT, Tone::Warning));
    };
    let targets = match nodes::select(&heard, &[]) {
        Ok(targets) => targets,
        Err(error) => return give_back(link, said(words::select(error), Tone::Warning)),
    };
    let plan = nodes::Plan::of(targets, images, false);
    let mut nodes = Nodes::of(plan.rows(), board);
    progress.send_replace(nodes.running(step(&words::sending(plan.chosen()))));
    tracing::info!(chosen = plan.chosen(), heard = plan.rows().len(), "updating the nodes");

    let ended = nodes::run(&mut link, &plan, stopped(&mut stop), |said| {
        if nodes.take(&said) {
            progress.send_replace(nodes.running(nodes.step.clone()));
        }
    })
    .await;
    log(&ended);
    let outcome = device::outcome(&ended, nodes.restart.as_ref(), &nodes.labels());
    give_back(link, outcome)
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
    UpdateRunning { step: step(words::DOWNLOADING), nodes: Vec::new(), stop_lock: None }
}

/// Log how the run ended.
fn log(ended: &Ended) {
    for (node, outcome) in &ended.outcomes {
        match outcome {
            Outcome::Done(version) => {
                tracing::info!(node = %wartui_proto::mac::short(node), %version, "updated")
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

/// Each node's line as the run goes, and the restart's warning.
struct Nodes {
    step: TextLine,
    lines: Vec<NodeLine>,
    restart: Option<Progress>,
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
}

impl Nodes {
    /// A line for each of `rows`, labeled on `board`, in slot order.
    fn of(rows: &[Row], board: NodeBoard) -> Self {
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
                }
            })
            .collect();
        lines.sort_by_key(|line| line.order);
        Self { step: TextLine::new("", Tone::Hint), lines, restart: None }
    }

    /// Fold `progress` in. `true` when a line or the step changed.
    fn take(&mut self, progress: &Progress) -> bool {
        match progress {
            Progress::Node { node, progress } => {
                let Some(line) = self.line(node) else { return false };
                let (state, percent) = words::phase(*progress);
                let changed = line.state != state || line.percent != percent;
                (line.state, line.percent) = (state, percent);
                changed
            }
            Progress::FleetEnded { outcomes } => {
                for (node, outcome) in outcomes {
                    if let Some(line) = self.line(node) {
                        line.state = words::node_outcome(outcome);
                        line.percent = None;
                        line.tone = match outcome {
                            Outcome::Done(_) => Tone::Ok,
                            Outcome::Failed(_) => Tone::Fault,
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
        UpdateRunning { step, nodes, stop_lock: None }
    }
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt as _;
    use futures_util::future::BoxFuture;
    use futures_util::stream::BoxStream;
    use wartui_bridge::pipe::{Connected, RadioError, RadioTraits, Recalled, Sighting};
    use wartui_bridge::sim::{SimConfig, SimTransport};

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

    /// Run the update on `link` with no images, stopped before it starts.
    async fn run_stopped(
        link: LinkHandle,
        bridge: Option<BridgeInfo>,
        pin: Option<Pin>,
    ) -> Updated {
        let (_stop, stopped) = watch::channel(true);
        let (progress, _) = watch::channel(downloading());
        run(link, bridge, HashMap::new(), pin, stopped, progress).await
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
    async fn update_gives_back_link_pinned_when_no_pin_is_given() {
        let (link, info) = announced().await;
        let updated = run_stopped(link, Some(info), None).await;
        assert!(updated.pinned);
        assert_eq!(updated.outcome.line.text, words::STOPPED_NOTHING_SENT);
        updated.link.expect("the link given back").close().await;
    }
}
