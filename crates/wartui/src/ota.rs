//! `wartui update-nodes` — update nodes over the node bus, all at once, through the device.
//!
//! **The update is `wartui_app::update::nodes`'s**, and so is its reasoning: why it listens
//! first, why the plan is the decision, why the image crosses the host link once, why every node
//! updates at once, and why the scan stops first. This command adds the flags, the link and the
//! bridge, where each board's image comes from, the table, the question, the drawing and the exit.
//!
//! **The device is chosen first** (`crate::pick`): over USB, the one that answers or the operator's
//! pick from a list, unless `--device` names it, which the transport then finds. `--yes` leaves
//! nobody to pick, so nothing is guessed. The port chosen is opened by its path, and the device
//! that announces itself there must be the one chosen. `wartui.toml` is read for the remembered
//! device and never written.
//!
//! **It listens for up to `--listen` seconds**, and stops once every node the device counts has
//! been heard (`nodes::listen`). The default, 12, is long enough for an assigned node, which beats
//! every 5 s, to be heard once, and for the last of 14 nodes, which is up about 10.5 s after the
//! device is switched on (`ops::FLEET_BOOT`).
//!
//! **The table is shown before anything is sent**, and nothing is sent until the operator says
//! yes, or `--yes` said it already. The link is read while the question waits
//! (`crate::pick::confirmed`).
//!
//! **The link is picked as every command picks it** (`crate::link_for`): `--link`, else a
//! `--device` path's USB, else `[device] link`. Over Bluetooth the bridge is the one named or
//! remembered there (`reset::bluetooth_target`), never one a scan hears, whose fleet would take
//! the image. The upload and every session's records go through the one `LinkHandle` as over USB,
//! more slowly.
//!
//! **A ctrl-c ends the run through `main`, which closes a Bluetooth link.** While choosing the
//! device, connecting, listening, finding images, asking and stopping the scan, it ends the run at
//! once ([`unless_stopped`]); once sessions run, it cancels them, so each node is told before the
//! run ends. While the nodes restart in turn after their update, it ends the wait, and the run ends
//! as their updates did.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::Args as ClapArgs;
use wartui_app::export::node_name;
use wartui_app::ops::RESTART_NODES_TIMEOUT;
use wartui_app::update::image::NodeImage;
use wartui_app::update::nodes::{
    self, Action, CutShort, Failed, Plan, Progress as Said, RestartFailure, Row, SelectError,
    Target,
};
use wartui_bridge::LinkHandle;
use wartui_bridge::ports::PortCandidate;
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::serial::{PROBE_WAIT, Probed};
use wartui_bridge::sim::{SimConfig, SimTransport, minor_behind};

use crate::config::Link;
use wartui_core::engine::nodes_restarted_text;
use wartui_core::ota::{Outcome, Phase, Progress};
use wartui_proto::bus::{Board, NODE_VERSION, NodeBoard, Slot, UpdateState};
use wartui_proto::mac::{self, Mac};
use wartui_proto::radio_link::update;

use crate::flash::app::{self, board_name};
use crate::pick::{self, NOBODY_ANSWERS, NOTHING_UPDATED, Picked, Searching};

#[derive(ClapArgs)]
pub struct Args {
    /// The device, as a serial port's path, its address, or the end of it (`00:08`). If
    /// omitted, over USB the one that answers, or the one picked from a list when several do, and
    /// over Bluetooth the one remembered there.
    #[arg(long = "device", value_name = "PATH|MAC")]
    bridge: Option<String>,

    #[command(flatten)]
    link_flag: crate::config::LinkFlag,

    /// Read the remembered device from this file instead of the default `wartui.toml`. A file
    /// that does not load is no device remembered. Never written; see
    /// `crates/wartui/README.md` § "Config file".
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// A node to update, by the slot label the node blocks show (`N3`). Repeatable. Every node
    /// heard by default.
    #[arg(long = "node", value_name = "SLOT")]
    nodes: Vec<String>,

    /// Send this app-only image, to the nodes of the board it was built for, rather than
    /// building or downloading one.
    #[arg(long, value_name = "BIN", conflicts_with = "firmware_dir")]
    image: Option<PathBuf>,

    /// Build the image from the node firmware in this directory.
    #[arg(long, value_name = "DIR")]
    firmware_dir: Option<PathBuf>,

    /// The longest to listen for heartbeats before choosing, in seconds. Listening ends sooner
    /// once every node the device counts, or every `--node`, has been heard.
    #[arg(long, value_name = "SECS", default_value_t = 12)]
    listen: u64,

    /// Also update a node already on the image's version, or on a newer one.
    #[arg(long)]
    force: bool,

    /// Update without asking. Without `--device`, over USB, the device is the one remembered, or
    /// the only one that answers when none is.
    #[arg(long, short)]
    yes: bool,

    /// Update simulated nodes instead of hardware. They run an older version, so there is
    /// something to update.
    #[arg(
        long,
        value_name = "NODES",
        num_args = 0..=1,
        default_missing_value = "3",
        value_parser = crate::sim_nodes(),
        conflicts_with = "link"
    )]
    sim: Option<u8>,
}

/// The slots `names` mean on `board`. A bridge with no carrier has no slot names to take.
fn slots_named(board: NodeBoard, names: &[String]) -> Result<Vec<Slot>, String> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    if !board.is_carrier() {
        return Err("this device has no node slots, so no slot has a name to pick a node by; \
                    leave out --node to update every node heard"
            .to_owned());
    }
    names.iter().map(|name| crate::text::slot_named(board, name)).collect()
}

/// What the run does with one node, as the table says it.
fn action_text(action: &Action) -> String {
    match action {
        Action::Update => "update".to_owned(),
        Action::Confirm => "confirm".to_owned(),
        Action::Same(version) => format!("skip: already {version}"),
        Action::Older => "skip: older image (use --force)".to_owned(),
        Action::NoImage(board) => format!("refuse: no image for {}", board_name(*board)),
    }
}

/// Why no node was chosen, as the operator reads it, on `board` after listening `listened`.
fn select_text(error: SelectError, board: NodeBoard, listened: Duration) -> String {
    match error {
        SelectError::NoneHeard => {
            "no node heartbeated; check they are powered and in range of the device".to_owned()
        }
        SelectError::NoneInSlot(slot) => {
            format!("no node heartbeated from {} in {}s", board.label(slot), listened.as_secs())
        }
    }
}

pub async fn run(args: Args) -> Result<()> {
    if !args.yes && !std::io::stdin().is_terminal() {
        bail!("{NOBODY_ANSWERS}");
    }
    // Leaving without releasing the port is what costs a replug. See `wartui_desktop::Terminate`.
    let mut terminate = wartui_desktop::Terminate::new();
    let stop = terminate.recv();
    tokio::pin!(stop);
    let Some(Opened { mut link, over, bridge, picked }) =
        unless_stopped(&mut stop, open(&args)).await??
    else {
        println!("{NOTHING_UPDATED}");
        return Ok(());
    };
    // Over USB the transport asks each port which device it is, to find the one `--device` names.
    let searching =
        (over == Link::Usb && picked.is_none() && args.sim.is_none()).then(Searching::start);
    let ready = crate::status::wait_for_ready(&mut link, over, super::connect_wait(over));
    let ready = unless_stopped(&mut stop, ready).await;
    drop(searching);
    let Some(info) = ready?? else {
        bail!("{}", super::no_bridge_notice(bridge.as_deref(), over).await)
    };
    if let Some(picked) = picked
        && picked != info.mac
    {
        bail!("{}", another_text(picked));
    }
    let board = info.node_board;
    let named = slots_named(board, &args.nodes).map_err(anyhow::Error::msg)?;
    println!("device  {}, firmware {}", mac::full(&info.mac), info.fw_version);
    println!("listening up to {} s for heartbeats", args.listen);
    let listen_for = Duration::from_secs(args.listen);
    let heard = unless_stopped(&mut stop, nodes::listen(&mut link, listen_for, &named))
        .await?
        .map_err(|nodes::LinkClosed| anyhow!("the link closed"))?;
    let targets = nodes::select(&heard, &named)
        .map_err(|error| anyhow!(select_text(error, board, listen_for)))?;
    let names: HashMap<Mac, String> = targets
        .iter()
        .map(|target| (target.node, node_name(board, target.slot, &target.node)))
        .collect();

    let images = unless_stopped(&mut stop, images(&args, &targets)).await??;
    let plan = Plan::of(targets, images, args.force);
    print_table(plan.rows(), &names);

    if plan.chosen() == 0 {
        println!("nothing to update");
        return Ok(());
    }
    if !args.yes {
        let label = mac::short(&info.mac).to_string();
        let asked = pick::confirm(question(plan.chosen(), &label));
        let asked = pick::confirmed(link, &label, asked);
        let Some(confirmed) = unless_stopped(&mut stop, asked).await?? else {
            println!("{NOTHING_UPDATED}");
            return Ok(());
        };
        link = confirmed;
    }

    let mut view: Option<FleetView> = None;
    let say = |said: Said| match said {
        Said::ScanNotStopped => {
            println!("the device did not report its scan stopped; updating anyway")
        }
        Said::Fleet { nodes, image_bytes, .. } => {
            let lines = nodes.iter().map(|node| (*node, names[node].clone())).collect();
            view = Some(FleetView::new(lines, image_bytes));
        }
        Said::Cached { took } => {
            if let Some(view) = &mut view {
                view.cached(took);
            }
        }
        Said::Node { node, progress } => {
            if let Some(view) = &mut view {
                view.show(node, &progress);
            }
        }
        Said::FleetEnded { outcomes } => {
            if let Some(view) = &mut view {
                view.finish(&outcomes);
            }
        }
        Said::Restarting
        | Said::Restarted
        | Said::RestartFailed(_)
        | Said::RestartSkipped { .. } => {
            if let Some(text) = restart_text(&said) {
                println!("{text}");
            }
        }
    };
    let ended = nodes::run(&mut link, &plan, &mut stop, say).await;
    if ended.cut_short == Some(CutShort::BeforeStart) {
        return Err(crate::Interrupted.into());
    }
    ended.verdict().map_err(|failed| anyhow!(failed_text(failed)))
}

/// The question put to the operator before `chosen` nodes of the device `label` are updated.
fn question(chosen: usize, label: &str) -> String {
    let nodes = if chosen == 1 { "1 node".to_owned() } else { format!("{chosen} nodes") };
    format!("Update {nodes} on device {label}? [y/N] ")
}

/// Why the run stopped when the port of the device chosen, at `picked`, brought another.
fn another_text(picked: Mac) -> String {
    format!(
        "another device answered where {} did, so nothing was updated; run update-nodes again",
        mac::short(&picked)
    )
}

/// What the operator reads of restarting the nodes after their update, `None` for the rest of a
/// run's progress.
fn restart_text(said: &Said) -> Option<String> {
    let warning = |why: &str, todo: &str| {
        format!(
            "warning: the nodes were not restarted one after another: {why}. They may miss \
             networks until they are restarted; {todo}"
        )
    };
    match said {
        Said::Restarting => Some("restarting the nodes one after another".to_owned()),
        Said::Restarted => Some("restarted the nodes one after another".to_owned()),
        Said::RestartFailed(failure) => {
            let why = match failure {
                RestartFailure::Refused(outcome) => nodes_restarted_text(*outcome).to_owned(),
                RestartFailure::NoAnswer => {
                    format!("the device did not answer within {}s", RESTART_NODES_TIMEOUT.as_secs())
                }
                RestartFailure::Link { detail } => detail.clone(),
            };
            Some(warning(&why, "switch the device off and on"))
        }
        Said::RestartSkipped { bridge } => Some(warning(
            &format!("the device firmware {bridge} cannot do it"),
            "run `wartui update-device`, then switch the device off and on",
        )),
        Said::ScanNotStopped
        | Said::Fleet { .. }
        | Said::Cached { .. }
        | Said::Node { .. }
        | Said::FleetEnded { .. } => None,
    }
}

/// How a run that did not update every chosen node ended, as the operator reads it.
fn failed_text(failed: Failed) -> String {
    match failed {
        Failed::Upload { failure, done } => {
            let why = cache_failure(failure);
            let updated = match done {
                0 => "nothing was updated".to_owned(),
                1 => "1 node was updated before it".to_owned(),
                n => format!("{n} nodes were updated before it"),
            };
            format!("the device did not take the node image ({why}); {updated}")
        }
        Failed::CacheLost => "the device lost the node image; nodes already confirmed keep the \
                              new image, and running `wartui update-nodes` again updates the \
                              rest from the start"
            .to_owned(),
        Failed::Canceled => "canceled".to_owned(),
        Failed::Nodes { failed, radio_off, total } => nodes_text(failed, radio_off, total),
        Failed::Incompatible(core) => crate::text::incompatible_text(
            core.version,
            wartui_proto::link::BRIDGE_VERSION,
            core.standing,
        ),
    }
}

/// How many of `total` nodes did not update, and how many did but keep their radio off.
fn nodes_text(failed: usize, radio_off: usize, total: usize) -> String {
    let off = match radio_off {
        0 => return format!("{failed} of {total} nodes failed to update"),
        1 => "1 has its radio off".to_owned(),
        n => format!("{n} have their radios off"),
    };
    match (failed, total) {
        (0, 1) => "the node updated, but its radio is off".to_owned(),
        (0, _) => format!("all {total} nodes updated, but {off}"),
        _ => format!("{failed} of {total} nodes failed to update, and {off}"),
    }
}

/// Why the cache refused or lost an upload, for an operator.
fn cache_failure(failure: update::Failure) -> String {
    match failure {
        update::Failure::Refused(UpdateState::FlashError) => {
            "it has no PSRAM for its node image cache".to_owned()
        }
        update::Failure::Refused(UpdateState::TooLarge) => {
            "the image is too large for its cache".to_owned()
        }
        update::Failure::Refused(UpdateState::HashMismatch) => {
            "the image arrived corrupted (hash mismatch)".to_owned()
        }
        update::Failure::Refused(state) | update::Failure::SwitchFailed(state) => {
            format!("it refused the image: {}", crate::text::update_state_text(state))
        }
        update::Failure::Silent => "it stopped answering".to_owned(),
        update::Failure::LostSession => "it kept dropping the upload".to_owned(),
    }
}

/// The link the run opened.
struct Opened {
    link: LinkHandle,
    over: Link,
    /// The bridge as it was named to the transport, if it was.
    bridge: Option<String>,
    /// The device chosen, which must be the one that announces itself.
    picked: Option<Mac>,
}

/// Open the simulator, the bridge [`reach`] names, or, when it names none, the one chosen among
/// those that answer over USB. `None` when the operator was shown several and chose none.
async fn open(args: &Args) -> Result<Option<Opened>> {
    if let Some(node_count) = args.sim {
        let config = SimConfig {
            node_count,
            fleet_version: minor_behind(NODE_VERSION),
            ..SimConfig::default()
        };
        let link = SimTransport::new(config).start().context("starting the simulator")?;
        return Ok(Some(Opened { link, over: Link::Usb, bridge: None, picked: None }));
    }
    let remembered = crate::config::remembered_bridge(args.config.as_deref());
    let (over, bridge) = reach(args, &remembered)?;
    if over == Link::Usb && bridge.is_none() {
        let ports = wartui_desktop::serial_ports();
        let device = match pick::pick(&ports, None, &remembered, !args.yes).await? {
            Picked::Device(device) => device,
            Picked::Declined => return Ok(None),
            Picked::Nobody { refusal, probed } => bail!("{}", nobody_text(refusal, &probed)),
        };
        // By path: asking has settled which device is on it.
        let path = device.board.path;
        let link = super::open(Some(&path), None, over, BridgeMemory::none())?;
        return Ok(Some(Opened { link, over, bridge: Some(path), picked: Some(device.mac) }));
    }
    let link = super::open(bridge.as_deref(), None, over, super::unsaved_memory(&remembered))?;
    Ok(Some(Opened { link, over, bridge, picked: None }))
}

/// Why no device was chosen among the ports `probed`: `refusal`, which names those that answered.
/// When none did, it is why the ports would not open, or else what a silent port means.
fn nobody_text(refusal: String, probed: &[Probed]) -> String {
    if probed.iter().any(|board| board.mac.is_some()) {
        return refusal;
    }
    let unopened: Vec<&str> = probed.iter().filter_map(|board| board.refused.as_deref()).collect();
    if unopened.is_empty() {
        let asked: Vec<PortCandidate> =
            probed.iter().map(|board| board.candidate.clone()).collect();
        return super::silence_notice(None, &asked, PROBE_WAIT);
    }
    format!("no wartui device answered: {}", unopened.join("; "))
}

/// The link `crate::link_for` picks, given the `[device]` table `wartui.toml` holds, and the
/// device to name on it: over USB `--device`, and over Bluetooth the device named or remembered
/// there ([`crate::reset::bluetooth_target`]).
fn reach(args: &Args, remembered: &crate::config::Bridge) -> Result<(Link, Option<String>)> {
    let named = args.bridge.as_deref();
    let over = super::link_for(args.link_flag.link, named, remembered.link)?;
    let bridge = match over {
        Link::Usb => named.map(str::to_owned),
        Link::Bluetooth => {
            let target = crate::reset::bluetooth_target(named, remembered, "update-nodes")
                .map_err(anyhow::Error::msg)?;
            Some(target.to_string())
        }
    };
    Ok((over, bridge))
}

/// `step`'s output, or [`crate::Interrupted`] when `stop` resolves first.
async fn unless_stopped<T>(
    stop: impl Future<Output = ()>,
    step: impl Future<Output = T>,
) -> Result<T> {
    tokio::select! {
        out = step => Ok(out),
        () = stop => Err(crate::Interrupted.into()),
    }
}

/// One image per board among `targets`: `--image` for its own board, else a build or a
/// release download per board.
async fn images(args: &Args, targets: &[Target]) -> Result<HashMap<Board, NodeImage>> {
    let boards = nodes::boards(targets);
    let image = args.image.clone();
    let firmware_dir = args.firmware_dir.clone();
    // Builds and downloads block, and the link's reader must keep running meanwhile.
    let found = tokio::task::spawn_blocking(move || -> Result<Vec<NodeImage>> {
        if let Some(path) = image {
            let image = app::load(&path)?;
            println!(
                "image   {} for {}, {}",
                image.version(),
                board_name(image.board()),
                path.display()
            );
            return Ok(vec![image]);
        }
        let mut found = Vec::new();
        for board in boards {
            let source = app::source_for(board, firmware_dir.as_deref())?;
            println!("image   {}: {}", board_name(board), source.describe(false));
            let image = app::obtain(board, &source)?;
            println!("image   {} for {}", image.version(), board_name(board));
            found.push(image);
        }
        Ok(found)
    })
    .await
    .context("finding images")??;
    Ok(found.into_iter().map(|image| (image.board(), image)).collect())
}

fn print_table(plan: &[Row], names: &HashMap<Mac, String>) {
    println!();
    for line in table(plan, names) {
        println!("{line}");
    }
    println!();
}

/// The table's lines, header first, each node by the name in `names`.
fn table(plan: &[Row], names: &HashMap<Mac, String>) -> Vec<String> {
    let mut lines =
        vec![format!("{:<7}  {:<14}  {:<8}  {:<8}  action", "node", "board", "version", "image")];
    for Row { target: Target { node, caps, .. }, image, action } in plan {
        let image = image.map_or_else(|| "—".to_owned(), |v| v.to_string());
        let version =
            if caps.trial { format!("{};trial", caps.version) } else { caps.version.to_string() };
        let name = names.get(node).cloned().unwrap_or_else(|| mac::short(node).to_string());
        lines.push(format!(
            "{name:<7}  {:<14}  {version:<8}  {image:<8}  {}",
            board_name(caps.board),
            action_text(action),
        ));
    }
    lines
}

/// The upload into the bridge's cache, and every node's progress: on a terminal, a line each
/// redrawn in place, and otherwise a line at each change. Then each node's outcome.
struct FleetView {
    /// The upload's line, while the fleet sends an image.
    cache: Option<CacheLine>,
    /// Each node's line, by its address.
    lines: Vec<(Mac, ProgressLine)>,
    tty: bool,
    /// Rows the last redraw wrote, which the next moves the cursor back over.
    rows: usize,
    drawn: Option<Instant>,
}

/// The upload of an image of `len` bytes into the bridge's cache, and how long it took once the
/// bridge has checked it.
struct CacheLine {
    len: usize,
    took: Option<Duration>,
}

impl CacheLine {
    fn text(&self) -> String {
        let kb = self.len.div_ceil(1024);
        match self.took {
            Some(took) => format!("cache   {kb} KB to the device in {:.1} s", took.as_secs_f64()),
            None => format!("cache   sending {kb} KB to the device"),
        }
    }
}

impl FleetView {
    /// A view of `nodes`, each by its name, and of an upload of `image` bytes when the fleet
    /// sends an image.
    fn new(nodes: Vec<(Mac, String)>, image: Option<usize>) -> Self {
        Self {
            cache: image.map(|len| CacheLine { len, took: None }),
            lines: nodes.into_iter().map(|(node, name)| (node, ProgressLine::new(name))).collect(),
            tty: std::io::stdout().is_terminal(),
            rows: 0,
            drawn: None,
        }
    }

    /// The bridge checked the image `took` after the fleet started.
    fn cached(&mut self, took: Duration) {
        let Some(cache) = &mut self.cache else { return };
        cache.took = Some(took);
        if self.tty {
            self.redraw(Instant::now());
        } else {
            println!("{}", cache.text());
        }
    }

    /// Where `node`'s session stands.
    fn show(&mut self, node: Mac, progress: &Progress) {
        let now = Instant::now();
        // A node's rate counts from when it may stream: once the image is cached.
        let cached = self.cache.as_ref().is_none_or(|cache| cache.took.is_some());
        let Some((_, line)) = self.lines.iter_mut().find(|(at, _)| *at == node) else { return };
        let changed = line.update(progress, now, cached);
        if self.tty {
            let due =
                self.drawn.is_none_or(|at| now.duration_since(at) >= Duration::from_millis(250));
            if changed || due {
                self.redraw(now);
            }
        } else if changed
            && !matches!(progress.phase, Phase::Done | Phase::RadioOff | Phase::Failed)
        {
            // `finish` says how it ended.
            println!("{}", line.render(progress, now));
        }
    }

    /// Show each node's outcome, in place of its progress on a terminal.
    fn finish(&mut self, outcomes: &[(Mac, Outcome)]) {
        self.take_outcomes(outcomes);
        if self.tty {
            self.redraw(Instant::now());
        } else {
            for (_, line) in &self.lines {
                println!("{}", line.text(Instant::now()));
            }
        }
    }

    /// Give each node with an outcome its outcome, on its own line.
    fn take_outcomes(&mut self, outcomes: &[(Mac, Outcome)]) {
        for (node, outcome) in outcomes {
            if let Some((_, line)) = self.lines.iter_mut().find(|(at, _)| at == node) {
                line.outcome = Some(outcome.clone());
            }
        }
    }

    fn redraw(&mut self, now: Instant) {
        let mut text = String::new();
        if self.rows > 0 {
            let _ = write!(text, "\x1b[{}A", self.rows);
        }
        if let Some(cache) = &self.cache {
            let _ = writeln!(text, "\r\x1b[K{}", cache.text());
        }
        for (_, line) in &self.lines {
            let _ = writeln!(text, "\r\x1b[K{}", line.text(now));
        }
        print!("{text}");
        let _ = std::io::stdout().flush();
        self.rows = self.lines.len() + usize::from(self.cache.is_some());
        self.drawn = Some(now);
    }
}

/// One node's progress, and how it ended.
struct ProgressLine {
    node: String,
    progress: Option<Progress>,
    outcome: Option<Outcome>,
    /// When streaming started, and how much the node held then, for the rate.
    streaming: Option<(Instant, u32)>,
    /// When the node first held the whole image, which stops the rate's clock.
    streamed: Option<Instant>,
}

impl ProgressLine {
    fn new(node: String) -> Self {
        Self { node, progress: None, outcome: None, streaming: None, streamed: None }
    }

    /// Take the latest progress, returning whether its phase changed. The rate's clock starts
    /// once the node is streaming and the image is `cached`.
    fn update(&mut self, progress: &Progress, now: Instant, cached: bool) -> bool {
        if cached && progress.phase == Phase::Streaming && self.streaming.is_none() {
            self.streaming = Some((now, progress.acked));
        }
        if progress.acked == progress.total && self.streamed.is_none() {
            self.streamed = Some(now);
        }
        let changed = self.progress.is_none_or(|last| last.phase != progress.phase);
        self.progress = Some(*progress);
        changed
    }

    fn text(&self, now: Instant) -> String {
        match (&self.outcome, &self.progress) {
            (Some(outcome), _) => {
                let result = match outcome {
                    Outcome::Done(version) => format!("done {version} (confirmed)"),
                    Outcome::RadioOff(version) => {
                        format!("on {version}, but its radio is off; restart the device")
                    }
                    Outcome::Failed(failure) => format!("failed: {failure}"),
                };
                format!("{:<7}  {result}", self.node)
            }
            (None, Some(progress)) => self.render(progress, now),
            (None, None) => format!("{:<7}  waiting", self.node),
        }
    }

    fn render(&self, progress: &Progress, now: Instant) -> String {
        // A confirm alone sends no image, and is all of what is left to do.
        let percent = if progress.total == 0 {
            100
        } else {
            u64::from(progress.acked) * 100 / u64::from(progress.total)
        };
        let rate = self.streaming.map_or(0, |(since, from)| {
            let secs = self.streamed.unwrap_or(now).duration_since(since).as_secs_f64();
            let bytes = f64::from(progress.acked.saturating_sub(from));
            // Whole KB/s, from at most a slot's worth of bytes.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let rate = if secs > 0.0 { (bytes / secs / 1024.0) as u64 } else { 0 };
            rate
        });
        format!("{:<7}  {percent:>3}%  {rate:>4} KB/s  {}", self.node, progress.phase)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash::testing::{bridge, silent};

    use wartui_app::update::nodes::Heard;
    use wartui_bridge::spec::BridgeSpec;
    use wartui_core::ota::Failure;
    use wartui_proto::bus::{Capabilities, Version};
    use wartui_proto::link::PowerOutcome;

    const NEW: Version = Version::new(0, 1, 1);

    /// A bridge's address, locally administered.
    const BRIDGE: Mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];

    #[test]
    fn update_nodes_cmd_names_what_to_do_when_nodes_were_not_restarted() {
        let text = |said| restart_text(&said).expect("a line");
        assert_eq!(text(Said::Restarting), "restarting the nodes one after another");
        assert_eq!(text(Said::Restarted), "restarted the nodes one after another");
        assert_eq!(
            text(Said::RestartFailed(RestartFailure::NoAnswer)),
            "warning: the nodes were not restarted one after another: the device did not answer \
             within 30s. They may miss networks until they are restarted; switch the device off \
             and on"
        );
        assert_eq!(
            text(Said::RestartSkipped { bridge: Version::new(3, 0, 7) }),
            "warning: the nodes were not restarted one after another: the device firmware 3.0.7 \
             cannot do it. They may miss networks until they are restarted; run `wartui \
             update-device`, then switch the device off and on"
        );
        for outcome in [PowerOutcome::NoCarrier, PowerOutcome::NotDriven, PowerOutcome::Failed] {
            let line = text(Said::RestartFailed(RestartFailure::Refused(outcome)));
            assert!(!line.contains("bridge") && !line.contains("carrier"), "{line}");
        }
        assert_eq!(restart_text(&Said::ScanNotStopped), None);
    }

    /// `update-nodes` as typed with `--device` and `--link`.
    fn args(bridge: Option<&str>, link: Option<Link>) -> Args {
        Args {
            bridge: bridge.map(str::to_owned),
            link_flag: crate::config::LinkFlag { link },
            config: None,
            nodes: Vec::new(),
            image: None,
            firmware_dir: None,
            listen: 12,
            force: false,
            yes: true,
            sim: None,
        }
    }

    #[test]
    fn ota_cmd_refuses_unnamed_bridge_when_over_bluetooth_with_none_remembered_there() {
        // Remembered over USB only: only a scan would find it, and a scan may hear another
        // fleet's bridge, whose nodes would take this image.
        let usb_only = crate::config::Bridge {
            mac: Some(BRIDGE),
            link: Some(Link::Bluetooth),
            ..crate::config::Bridge::default()
        };
        let refused = reach(&args(None, None), &usb_only).unwrap_err().to_string();
        assert!(refused.contains("`wartui update-nodes`"), "{refused}");
        assert!(refused.contains("--device XX:YY"), "{refused}");
        let (over, bridge) = reach(&args(Some("44:C0"), None), &usb_only).unwrap();
        assert_eq!((over, bridge.as_deref()), (Link::Bluetooth, Some("44:C0")), "named");
        // Over USB `open` chooses among the devices that answer.
        let (over, bridge) = reach(&args(None, Some(Link::Usb)), &usb_only).unwrap();
        assert_eq!((over, bridge), (Link::Usb, None));
    }

    #[test]
    fn ota_cmd_names_remembered_bridge_when_over_bluetooth_with_it_remembered_there() {
        let remembered = crate::config::Bridge {
            mac: Some(BRIDGE),
            bluetooth_address: Some("02:00:5E:10:44:C2".to_owned()),
            link: Some(Link::Bluetooth),
            ..crate::config::Bridge::default()
        };
        let (over, bridge) = reach(&args(None, None), &remembered).unwrap();
        let mac = BridgeSpec::Mac(BRIDGE).to_string();
        assert_eq!((over, bridge), (Link::Bluetooth, Some(mac)));
    }

    #[test]
    fn ota_cmd_counts_nodes_and_names_device_when_asking() {
        assert_eq!(question(1, "44:C0"), "Update 1 node on device 44:C0? [y/N] ");
        assert_eq!(question(10, "44:C0"), "Update 10 nodes on device 44:C0? [y/N] ");
    }

    #[test]
    fn ota_cmd_says_why_no_device_was_chosen_when_none_or_several_answer() {
        let silent = silent("/dev/ttyACM0");
        let refused = wartui_bridge::TransportError::Open {
            port: "/dev/ttyACM1".to_owned(),
            busy: true,
            said: crate::text::POISON.to_owned(),
        };
        let held = Probed { refused: Some(refused.to_string()), ..silent.clone() };
        let answered = [silent.clone(), bridge("/dev/ttyACM2", &BRIDGE)];
        let refusal = || "name one with --device".to_owned();

        assert_eq!(nobody_text(refusal(), &answered), refusal(), "it lists those that answered");
        let text = nobody_text(refusal(), &[silent.clone(), held]);
        assert_eq!(text, format!("no wartui device answered: {refused}"));
        assert_eq!(crate::text::poisoned(&text), None, "{text}");
        // As long as each port was asked, not as long as a link is waited for.
        let text = nobody_text(refusal(), &[silent]);
        assert!(text.contains("nothing has identified itself"), "{text}");
        assert!(text.contains(&format!("after {}s", PROBE_WAIT.as_secs())), "{text}");
        assert!(nobody_text(refusal(), &[]).contains("nothing was opened"));
        let text = another_text(BRIDGE);
        assert!(text.contains("44:C0") && text.contains("nothing was updated"), "{text}");
    }

    fn caps(version: Version, trial: bool) -> Capabilities {
        Capabilities { version, trial, ..Capabilities::here(Board::Esp32c5) }
    }

    #[test]
    fn ota_cmd_words_each_action_when_printing_table() {
        assert_eq!(action_text(&Action::Update), "update");
        assert_eq!(action_text(&Action::Confirm), "confirm");
        assert_eq!(action_text(&Action::Same(NEW)), "skip: already 0.1.1");
        assert_eq!(action_text(&Action::Older), "skip: older image (use --force)");
        assert_eq!(action_text(&Action::NoImage(Board::Esp32c6)), "refuse: no image for esp32c6");
    }

    #[test]
    fn ota_cmd_selects_nodes_by_slot_when_named() {
        // A carrier-14 with node 0 in A1, `N1`, and node 1 in A2.
        let nodes = [[0x02, 0, 0, 0, 0, 1], [0x02, 0, 0, 0, 0, 2]];
        let heard = Heard {
            nodes: nodes.iter().map(|node| (*node, caps(NEW, false))).collect(),
            slots: HashMap::from([
                (nodes[0], Slot::new(0, 0).unwrap()),
                (nodes[1], Slot::new(0, 1).unwrap()),
            ]),
        };
        let board = NodeBoard::Carrier14;
        let listened = Duration::from_secs(10);
        let pick = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            let named = slots_named(board, &names).map_err(anyhow::Error::msg)?;
            nodes::select(&heard, &named)
                .map_err(|error| anyhow!(select_text(error, board, listened)))
        };

        assert_eq!(pick(&[]).unwrap().len(), 2, "none named picks every node heard");
        let chosen = pick(&["N1"]).unwrap();
        assert_eq!(chosen.iter().map(|target| target.node).collect::<Vec<_>>(), [nodes[0]]);
        let error = pick(&["N3"]).unwrap_err().to_string();
        assert_eq!(error, "no node heartbeated from N3 in 10s");
        let error = pick(&["N15"]).unwrap_err().to_string();
        assert!(error.contains("N1 to N14"), "{error}");
        let error = select_text(SelectError::NoneHeard, board, listened);
        assert_eq!(error, "no node heartbeated; check they are powered and in range of the device");
    }

    #[test]
    fn ota_cmd_refuses_slot_name_when_bridge_has_no_carrier() {
        assert_eq!(slots_named(NodeBoard::NoCarrier, &[]), Ok(Vec::new()));
        let refused = slots_named(NodeBoard::NoCarrier, &["N1".to_owned()]).expect_err("refused");
        assert!(refused.contains("no node slots"), "{refused}");
    }

    #[test]
    fn ota_cmd_names_node_by_slot_when_printing_table() {
        let (named, slotless) = ([0x02, 0, 0, 0, 0, 1], [0x02, 0, 0, 0, 0x57, 0x84]);
        let board = NodeBoard::Carrier14;
        let names: HashMap<Mac, String> = [
            (named, node_name(board, Slot::new(0, 0), &named)),
            (slotless, node_name(board, None, &slotless)),
        ]
        .into();
        let row = |node, caps, action| Row {
            target: Target { node, caps, slot: None },
            image: Some(NEW),
            action,
        };
        let plan = [
            row(named, caps(Version::new(0, 0, 9), false), Action::Update),
            row(slotless, caps(NEW, true), Action::Same(NEW)),
        ];
        let lines = table(&plan, &names);
        assert_eq!(lines[0], "node     board           version   image     action");
        assert_eq!(lines[1], "N1       esp32c5         0.0.9     0.1.1     update");
        assert!(lines[2].starts_with("57:84    esp32c5         0.1.1;trial"), "{lines:?}");
        assert!(lines[2].ends_with("skip: already 0.1.1"), "{lines:?}");
    }

    #[test]
    fn ota_cmd_counts_earlier_updates_when_a_later_upload_fails() {
        let failure = update::Failure::Silent;
        let error = failed_text(Failed::Upload { failure, done: 2 });
        let expected = "the device did not take the node image (it stopped answering); 2 nodes \
                        were updated before it";
        assert_eq!(error, expected);
        let error = failed_text(Failed::Upload { failure, done: 1 });
        assert!(error.ends_with("; 1 node was updated before it"), "{error}");
        let error = failed_text(Failed::Upload { failure, done: 0 });
        assert!(error.ends_with("; nothing was updated"), "{error}");
    }

    #[test]
    fn ota_cmd_words_each_failure_when_a_run_fails() {
        let error = failed_text(Failed::CacheLost);
        assert!(error.starts_with("the device lost the node image;"), "{error}");
        assert_eq!(failed_text(Failed::Canceled), "canceled");
        let nodes = |failed, radio_off, total| {
            let line = failed_text(Failed::Nodes { failed, radio_off, total });
            assert_eq!(crate::text::poisoned(&line), None, "{line}");
            line
        };
        assert_eq!(nodes(1, 0, 4), "1 of 4 nodes failed to update");
        assert_eq!(nodes(0, 1, 1), "the node updated, but its radio is off");
        assert_eq!(nodes(0, 1, 4), "all 4 nodes updated, but 1 has its radio off");
        assert_eq!(nodes(0, 2, 4), "all 4 nodes updated, but 2 have their radios off");
        assert_eq!(nodes(1, 1, 4), "1 of 4 nodes failed to update, and 1 has its radio off");
    }

    #[test]
    fn ota_cmd_words_cache_refusal_when_bridge_names_its_state() {
        let refused = update::Failure::Refused(UpdateState::TooLarge);
        assert_eq!(cache_failure(refused), "the image is too large for its cache");
        assert_eq!(cache_failure(update::Failure::LostSession), "it kept dropping the upload");
    }

    #[test]
    fn ota_cmd_words_refused_state_when_the_device_names_one_this_build_does_not_word() {
        let states = [
            UpdateState::Idle,
            UpdateState::Receiving,
            UpdateState::Verified,
            UpdateState::WrongBoard,
            UpdateState::Unknown(9),
        ];
        for state in states {
            for failure in [update::Failure::Refused(state), update::Failure::SwitchFailed(state)] {
                let line = failed_text(Failed::Upload { failure, done: 0 });
                assert!(line.contains("it refused the image: "), "{line}");
                assert!(!line.contains(&format!("{state:?}")), "{line}");
                assert_eq!(crate::text::poisoned(&line), None, "{line}");
            }
        }
        let wrong = cache_failure(update::Failure::Refused(UpdateState::WrongBoard));
        assert_eq!(wrong, "it refused the image: the image is for another board");
    }

    #[test]
    fn ota_cmd_words_incompatible_device_as_other_firmware_when_it_refuses_the_update() {
        let version = Version::new(wartui_proto::link::BRIDGE_VERSION.major + 1, 0, 0);
        let core = wartui_bridge::BridgeCore {
            mac: BRIDGE,
            image: None,
            version,
            trial: wartui_proto::link::Trial::Settled,
            uptime_ms: 400,
            standing: wartui_proto::link::Standing::of(
                version,
                wartui_proto::link::BRIDGE_VERSION,
                false,
            ),
        };
        let line = failed_text(Failed::Incompatible(core));
        assert!(!line.contains("frozen core"), "{line}");
        assert!(line.contains(&version.to_string()), "{line}");
        assert_eq!(crate::text::poisoned(&line), None, "{line}");
        // The shared texts read the same way, for any front end that shows them.
        let shared = [
            Failed::Incompatible(core).to_string(),
            wartui_app::ops::LinkError::Incompatible(core).to_string(),
            wartui_bridge::SendError::Incompatible(core).to_string(),
        ];
        for text in shared {
            assert!(text.contains("runs other firmware"), "{text}");
            assert!(!text.contains("frozen core"), "{text}");
        }
    }

    #[test]
    fn ota_cmd_shows_outcome_on_its_nodes_line_when_outcomes_arrive_out_of_order() {
        let (first, second) = ([0x02, 0, 0, 0, 0, 1], [0x02, 0, 0, 0, 0, 2]);
        let lines = vec![(first, "N1".to_owned()), (second, "N2".to_owned())];
        let mut view = FleetView::new(lines, None);
        let failed = Outcome::Failed(Failure::RolledBack(Version::new(0, 0, 9)));
        view.take_outcomes(&[(second, failed), (first, Outcome::Done(NEW))]);
        let now = Instant::now();
        let texts: Vec<String> = view.lines.iter().map(|(_, line)| line.text(now)).collect();
        assert_eq!(
            texts,
            ["N1       done 0.1.1 (confirmed)", "N2       failed: rolled back to 0.0.9"]
        );
    }

    #[test]
    fn ota_cmd_says_radio_is_off_when_node_runs_the_new_image_without_it() {
        let mut line = ProgressLine::new("N1".to_owned());
        line.outcome = Some(Outcome::RadioOff(NEW));
        let text = line.text(Instant::now());
        assert_eq!(text, "N1       on 0.1.1, but its radio is off; restart the device");
        assert_eq!(crate::text::poisoned(&text), None, "{text}");
    }

    #[test]
    fn ota_cmd_keeps_progress_on_a_nodes_line_when_it_has_no_outcome() {
        let (first, second) = ([0x02, 0, 0, 0, 0, 1], [0x02, 0, 0, 0, 0, 2]);
        let lines = vec![(first, "N1".to_owned()), (second, "N2".to_owned())];
        let mut view = FleetView::new(lines, None);
        view.take_outcomes(&[(second, Outcome::Done(NEW))]);
        let now = Instant::now();
        assert_eq!(view.lines[0].1.text(now), "N1       waiting");
        assert_eq!(view.lines[1].1.text(now), "N2       done 0.1.1 (confirmed)");
    }
}
