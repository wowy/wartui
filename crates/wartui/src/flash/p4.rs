//! `wartui update-device` on the device: its app image, sent over its own link.
//!
//! **The update is `wartui_app::update::bridge`'s**, and so is its reasoning: what the link
//! carries, what a `Ready` means while sending and after the install, how the outcome is judged
//! over USB, and how it is read across the reconnects over Bluetooth. This command adds which
//! bridge and which link, where the image comes from, the dry run, and every line the operator
//! reads.
//!
//! **The link is opened and its `Ready` waited for here**, and over USB the bridge that answers
//! must be the one chosen (`crate::pick`). The port is opened by path: the probe that chose it has
//! already asked, and the reboot leaves the CH343 where it is.
//!
//! **The update is asked about last**, once the image is had and the device has answered: the
//! question names the version it runs and the one it would run. A device already on the image is
//! told so and not asked about, unless `--force` sends it again, and then the question says it is
//! the same image. The link is read while the question waits (`crate::pick::confirmed`).
//!
//! **A ctrl-c ends the command until the image is sent**: while it is built or downloaded, on a
//! thread of its own, while the link opens and while the question waits. One while the image is
//! sent is the update's stop: it ends the bridge's update session, and the bridge keeps its image;
//! the command says so and exits as an interrupted one does. From the install on the update runs to
//! its outcome, since only the host's frames confirm the new image, and a second ctrl-c exits
//! without it. `main` closes the link.
//!
//! **Only the device's lines that bear on the update are shown** (`shown`). An `Identify` makes the
//! P4 repeat its announcement, whose log lines name each node, so an update that polls with it
//! would print the fleet between its own steps, and a device with no GPS receiver would report a
//! fault that is not the update's. So its log is left out, but for a panic of the boot before,
//! which is how a new image that crashed says so. Its faults are shown, but for the GPS receiver's.
//! The C6's update is part of this one, and its progress is shown. The transport logs every line a
//! device sends (`wartui_bridge`'s gate), so `--log-file` holds what is left out.
//!
//! A failed update over Bluetooth is recovered over USB, by running `update-device` there.
//!
//! **A bridge this build reads only for its frozen core is updated all the same.** One on another
//! major, or another build of this one, answers with a `Ready` whose rest this build does not
//! read, which every other command refuses (`NotReady::Incompatible`). The core names its image,
//! and the update needs nothing more, so this command says what it found and asks to update it. The
//! operator reads that as other firmware, as the incompatible fault words it, and never as the
//! frozen core.
//!
//! **A P4 that cannot take an update names the fix.** One running firmware from before the frozen
//! core sends frames that fail this build's frame check, and one on espflash's default partition
//! table refuses the `Begin`. Both need one last wired flash. A P4 that sends nothing at all is
//! more likely held by another program, or still starting, so that advice is kept for frames that
//! arrived garbled. A silence's reason is the transport's line, which carries its own fix, so the
//! line keeps it.

use std::io::{IsTerminal, Write};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use wartui_app::ops::NotReady;
use wartui_app::update::bridge::{self, Failed, Line, Progress, Updated};
use wartui_app::update::image::{BridgeImage, Chip};
use wartui_app::update::release;
use wartui_bridge::ports::PortCandidate;
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::serial::SerialTransport;
use wartui_bridge::spec::BridgeSpec;
use wartui_bridge::{BridgeCore, LinkHandle, RECOVERY_ADDRESS};
use wartui_proto::bus::{UpdateState, Version};
use wartui_proto::link::{BRIDGE_VERSION, End, GPS_BUS_REFUSED, NO_GPS_RECEIVER, Standing};
use wartui_proto::mac::{self, Mac};
use wartui_proto::ota::image::DIGEST_LEN;
use wartui_proto::radio_link::update::Failure;

use super::bridge::Args;
use super::{Firmware, RELEASE_TAG, Source, app, espflash_present, obtain, read, source};
use crate::config::Link;
use crate::gps_bench::WRITE_REFUSED;
use crate::pick::{self, NOTHING_UPDATED};

/// The device's app-only image, which `update-device` sends it over its link. A board that is
/// set up takes the merged one, [`P4_BRIDGE`], by wire.
const P4_BRIDGE_APP: Firmware = Firmware {
    dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../../firmware/p4-bridge"),
    elf: "target/riscv32imafc-unknown-none-elf/release/wartui-p4-bridge-fw",
    what: "device",
    chip: Chip::Esp32p4,
    partition_table: "partitions.csv",
    // The table ends at 0xFF1000, past espflash's default 4 MB. The board's flash is 32 MB, so a
    // 16 MB header is safe on it. The wired flash's runner names the same size
    // (`firmware/p4-bridge/.cargo/config.toml`), so its image carries this one's digest.
    flash_size: Some("16mb"),
    merged: false,
    asset: release::BRIDGE_APP_ASSET,
};

/// The device's merged image, which a setup writes once the C6 is set up (`super::setup`).
pub(super) const P4_BRIDGE: Firmware =
    Firmware { merged: true, asset: "wartui-device-fw-esp32p4.bin", ..P4_BRIDGE_APP };

/// The longest to wait for the P4's `Ready`. It announces once its C6 answers, or after 2 s
/// without. The transport's first failure ends the wait sooner: a held port at once, and a silent
/// lone board after the transport's 6 s.
const READY_WAIT: Duration = Duration::from_secs(10);

/// Which bridge to update, and over which link.
pub(super) enum Target {
    /// The P4 bridge on `board`, which answered as `expected`, over its CH343.
    Usb { board: PortCandidate, expected: Mac },
    /// The bridge `bridge` names, over Bluetooth, with the remembered bridge in `memory`.
    Bluetooth { bridge: BridgeSpec, memory: BridgeMemory },
}

impl Target {
    /// The bridge, as the lines name it before it has answered.
    fn label(&self) -> String {
        match self {
            Self::Usb { expected, .. } => mac::short(expected).to_string(),
            Self::Bluetooth { bridge: BridgeSpec::Mac(mac), .. } => mac::short(mac).to_string(),
            Self::Bluetooth { bridge, .. } => bridge.to_string(),
        }
    }
}

/// How a run that did not fail ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ran {
    /// The device runs the image, updated or already on it.
    Current,
    /// Nothing was sent: a dry run, or the operator declined.
    Untouched,
}

/// Update the P4 bridge `target` names, over its link, once the operator agrees or `--yes` has.
pub(super) async fn run(args: &Args, target: Target) -> Result<Ran> {
    let label = target.label();
    let source =
        source(&P4_BRIDGE_APP, args.image.as_deref(), args.firmware_dir.as_deref(), RELEASE_TAG);
    println!("image  {}", source.describe(args.dry_run));
    if args.dry_run {
        if let Source::File(path) = &source {
            // Every check the update makes, so a file the update would refuse is refused here.
            app::checked(path, BridgeImage::parse(read(path)?))?;
        }
        match target {
            Target::Usb { .. } => println!("{label:<6} would update over its link"),
            Target::Bluetooth { .. } => println!("{label:<6} would update over Bluetooth"),
        }
        return Ok(Ran::Untouched);
    }
    // On a thread of its own: a list the operator chose from leaves ctrl-c handled, and a build
    // that blocked this task would not see one.
    let image = tokio::task::spawn_blocking(move || image_from(&source));
    let image = crate::interruptible(async { image.await.context("finding the image")? }).await?;
    let (link, over, core, label) = crate::interruptible(open(target, label)).await?;
    let found =
        before_update(&label, &core, &image.digest(), args.force).map_err(anyhow::Error::msg)?;
    let same = core.image == Some(image.digest());
    if same && !args.force {
        println!("{label:<6} {ALREADY_CURRENT}");
        return Ok(Ran::Current);
    }
    if let Some(found) = found {
        println!("{label:<6} {found}");
    }
    let link = if args.yes {
        link
    } else {
        let question = question(&label, core.version, image.version(), same);
        let asked = pick::confirmed(link, &label, pick::confirm(question));
        let Some(link) = crate::interruptible(asked).await? else {
            println!("{NOTHING_UPDATED}");
            return Ok(Ran::Untouched);
        };
        link
    };
    update_over_link(link, over, &core, &label, &image, args.force).await?;
    Ok(Ran::Current)
}

/// What a device already on the image is said to do, without `--force`.
const ALREADY_CURRENT: &str = "already runs this image (use --force to send it again)";

/// Build, download or read the device's image from `source`, and check it.
fn image_from(source: &Source) -> Result<BridgeImage> {
    if matches!(source, Source::Build(_)) {
        // It saves the built ELF as an image.
        espflash_present()?;
    }
    let path = obtain(&P4_BRIDGE_APP, source)?;
    app::checked(&path, BridgeImage::parse(read(&path)?))
}

/// The question put to the operator before the device `label`, on `from`, is sent an image of
/// `to`: the `same` one it runs, which `--force` sends again, or another. Another that shares its
/// version is another build of it.
fn question(label: &str, from: Version, to: Version, same: bool) -> String {
    if same {
        return format!("Update device {label} again, to the {to} image it already runs? [y/N] ");
    }
    let to = if from == to { format!("another build of {to}") } else { to.to_string() };
    format!("Update device {label} from {from} to {to}? [y/N] ")
}

/// What to say before updating the bridge `label`, whose `Ready` carried `core`, to the image
/// named `digest`: nothing for a bridge this build reads, and what it found for one it reads only
/// for its frozen core.
///
/// # Errors
/// Without `force`, that incompatible bridge already runs this image: sending it again leaves it
/// as unreadable as it is, and the remedy is a wartui that reads it, or another image.
fn before_update(
    label: &str,
    core: &BridgeCore,
    digest: &[u8; DIGEST_LEN],
    force: bool,
) -> Result<Option<String>, String> {
    if core.compatible() {
        return Ok(None);
    }
    if core.image == Some(*digest) && !force {
        return Err(format!(
            "{label} already runs this image: device firmware {}, {}, which this wartui only \
             updates or resets. Use a wartui built from the tree the image came from, or send a \
             different image",
            core.version,
            against(core)
        ));
    }
    Ok(Some(found_text(core)))
}

/// How the firmware of a bridge whose `Ready` carried `core` stands against this build's.
fn against(core: &BridgeCore) -> String {
    match core.standing {
        Standing::Apart { older: End::Bridge } => format!("older than wartui {BRIDGE_VERSION}"),
        Standing::Apart { older: End::Host } => format!("newer than wartui {BRIDGE_VERSION}"),
        Standing::OtherBuild | Standing::Same | Standing::Fewer { .. } => {
            format!("another build than wartui {BRIDGE_VERSION}'s")
        }
    }
}

/// What this command says of a bridge it reads only for its frozen core, before it asks to update
/// it.
fn found_text(core: &BridgeCore) -> String {
    format!(
        "runs other firmware, device firmware {}, {}, which this wartui only updates or resets",
        core.version,
        against(core)
    )
}

/// Open the link to the bridge `target` names and wait for its `Ready`: the link, which it is,
/// the `Ready`'s frozen core, and the label the lines name it by. A bridge whose rest this build
/// cannot read is taken by its core.
async fn open(target: Target, label: String) -> Result<(LinkHandle, Link, BridgeCore, String)> {
    Ok(match target {
        Target::Usb { board, expected } => {
            let (link, core) = open_usb(&label, &board.path).await?;
            ensure!(core.mac == expected, "{label} answered with another address");
            (link, Link::Usb, core, label)
        }
        Target::Bluetooth { bridge, memory } => {
            let (link, core) = open_bluetooth(&label, &bridge, memory).await?;
            // The transport checked the `Ready` against the name; its address names the lines.
            let label = mac::short(&core.mac).to_string();
            (link, Link::Bluetooth, core, label)
        }
    })
}

/// Send `image` to the bridge whose `Ready` carried `core` on `link`, over `over`, to the
/// outcome; `force` sends one it already runs. The first ctrl-c is the update's stop, and a
/// second exits.
async fn update_over_link(
    mut link: LinkHandle,
    over: Link,
    core: &BridgeCore,
    label: &str,
    image: &BridgeImage,
    force: bool,
) -> Result<()> {
    let progress = Mutex::new(ProgressLine::new(label.to_owned()));
    let line = || progress.lock().unwrap_or_else(PoisonError::into_inner);
    let (stopping, stopped) = tokio::sync::oneshot::channel::<()>();
    let stop = async {
        let _ = stopped.await;
    };
    let updated =
        bridge::update(&mut link, over, core.image, image, force, stop, |said| line().take(said));
    tokio::pin!(updated);
    let mut stopping = Some(stopping);
    let updated = loop {
        tokio::select! {
            updated = &mut updated => break updated,
            // A handler that would not install is no ctrl-c: the arm is disabled, not fired.
            Ok(()) = tokio::signal::ctrl_c() => {
                let Some(stopping) = stopping.take() else {
                    return Err(crate::Interrupted.into());
                };
                let _ = stopping.send(());
                line().stopping();
            }
        }
    };
    match updated {
        Ok(Updated::AlreadyCurrent) => {
            println!("{label:<6} {ALREADY_CURRENT}");
            Ok(())
        }
        Ok(Updated::Installed) => Ok(()),
        // A ctrl-c, which exits as any interrupted command does, once the line is out.
        Err(Failed::Stopped) => {
            line().note(&stopped_text(label));
            Err(crate::Interrupted.into())
        }
        Err(failed) => Err(failed_error(label, failed)),
    }
}

/// What a stop while the image was sent leaves, the bridge named `label`.
fn stopped_text(label: &str) -> String {
    format!(
        "stopped before the install; {label} keeps its image, and update-device can be run again"
    )
}

/// Open the P4 bridge on `path` over its CH343 and wait for its `Ready`.
pub(super) async fn open_usb(label: &str, path: &str) -> Result<(LinkHandle, BridgeCore)> {
    // By path: the probe that chose it has already asked, and the reboot leaves the CH343 where
    // it is.
    let mut link = SerialTransport::with_spec(
        wartui_desktop::serial_ports(),
        BridgeSpec::Path(path.to_owned()),
    )
    .remember_in(BridgeMemory::none())
    .start()
    .context("opening the link")?;
    let waited = crate::status::wait_for_ready_or_why(&mut link, Link::Usb, READY_WAIT).await;
    match waited.ready {
        Ok(Some(info)) => Ok((link, info.core())),
        Err(NotReady::Incompatible(core)) => Ok((link, core)),
        Err(why) => {
            let why = crate::status::not_ready_text(why);
            bail!("{}", no_ready_text(label, path, &why, waited.garbled))
        }
        Ok(None) => {
            let why = format!("no answer in {} s", READY_WAIT.as_secs());
            bail!("{}", no_ready_text(label, path, &why, waited.garbled))
        }
    }
}

/// Open the bridge `bridge` names over Bluetooth and wait for its `Ready`, through the failed
/// tries the transport makes again on its own, as `wartui status` waits.
async fn open_bluetooth(
    label: &str,
    bridge: &BridgeSpec,
    memory: BridgeMemory,
) -> Result<(LinkHandle, BridgeCore)> {
    let named = bridge.to_string();
    let mut link = crate::open(Some(&named), None, Link::Bluetooth, memory)?;
    let within = crate::connect_wait(Link::Bluetooth);
    let waited = crate::status::wait_for_ready_or_why(&mut link, Link::Bluetooth, within).await;
    match waited.ready {
        Ok(Some(info)) => Ok((link, info.core())),
        Err(NotReady::Incompatible(core)) => Ok((link, core)),
        Err(why) => {
            let why = crate::status::not_ready_text(why);
            bail!("{}", no_ready_over_bluetooth(label, &why, waited.garbled))
        }
        Ok(None) if waited.garbled => {
            let why = format!("no answer in {} s", within.as_secs());
            bail!("{}", no_ready_over_bluetooth(label, &why, waited.garbled))
        }
        Ok(None) => bail!("{}", crate::no_bridge_notice(Some(&named), Link::Bluetooth).await),
    }
}

/// Why no `Ready` arrived from `board` over Bluetooth, and what to do. A refusal or a scan that
/// found nothing arrives as the transport's own reason.
fn no_ready_over_bluetooth(board: &str, why: &str, garbled: bool) -> String {
    if garbled {
        too_old(&format!("{board} sent frames over Bluetooth that this wartui cannot read"))
    } else {
        format!("{board} did not announce itself over Bluetooth: {why}")
    }
}

/// Why no `Ready` arrived from `board` on `path`, and what to do. Frames that fail the frame
/// check are firmware from before the frozen core, which a wired flash alone updates; silence is
/// a held port or a bridge still starting.
fn no_ready_text(board: &str, path: &str, why: &str, garbled: bool) -> String {
    if garbled {
        too_old(&format!("{board} on {path} sent frames that this wartui cannot read"))
    } else {
        format!(
            "{board} on {path} did not announce itself ({why}). Another program may hold the \
             port, such as a running `wartui run`, or the device is still starting; try again"
        )
    }
}

/// `head`, then why: the device runs other firmware, too old to take an update over its link,
/// and what fixes it.
fn too_old(head: &str) -> String {
    format!(
        "{head}: the device runs other firmware, too old to take an update over its link. Flash \
         it once by hand: see {RECOVERY_ADDRESS}"
    )
}

/// What follows a confirm that was not seen.
const ROLLS_BACK: &str = "It rolls back to its old image unless a host confirms this one: run \
                          update-device again, or any wartui command that opens the device";

/// How the update ended when it failed, as the operator reads it, the bridge named `label`.
fn failed_error(label: &str, failed: Failed) -> anyhow::Error {
    match failed {
        Failed::Dropped { reason } => anyhow!(
            "the link dropped before the update finished ({reason}); the device keeps its image, \
             and update-device can be run again"
        ),
        Failed::Closed => anyhow!("the link closed"),
        Failed::RestartedIntoOther => anyhow!(
            "the device restarted into another image before the update finished; run \
             update-device again"
        ),
        Failed::PortStalled { percent } => anyhow!(port_stall_text(percent)),
        Failed::Sender { failure, image_known } => anyhow!(failure_text(failure, image_known)),
        Failed::Queue(error) => anyhow!(crate::status::send_text(&error, "the update")),
        Failed::Stopped => anyhow!(stopped_text(label)),
        Failed::NoComeBack { over: Link::Usb, secs } => anyhow!(
            "the device did not come back within {secs} s of the install; read its log on its \
             DATA port"
        ),
        Failed::NoComeBack { over: Link::Bluetooth, secs } => anyhow!(
            "the device did not come back over Bluetooth within {secs} s of the install; \
             update-device --link usb recovers it, and its DATA port shows its log"
        ),
        Failed::NeverTookInstall => {
            anyhow!("{label} never took the install, and keeps its image; run update-device again")
        }
        Failed::RolledBack => anyhow!("{label} did not boot the new image; rolled back"),
        Failed::OtherImage => anyhow!("{label} came back running another image"),
        Failed::NotConfirmed => {
            anyhow!("{label} installed the new image, but could not confirm it. {ROLLS_BACK}")
        }
        Failed::NoConfirm { secs: Some(secs) } => anyhow!(
            "{label} installed the new image, but no confirm was seen within {secs} s. \
             {ROLLS_BACK}"
        ),
        Failed::NoConfirm { secs: None } => anyhow!(
            "{label} installed the new image, but no confirm was seen over Bluetooth. {ROLLS_BACK}"
        ),
        Failed::NotBack => anyhow!("{label} did not come back"),
    }
}

/// Why the update stopped when the link stopped writing it at `percent`, and what fixes it.
fn port_stall_text(percent: u8) -> String {
    format!(
        "the device's port stopped taking the image at {percent}%. The device keeps its image. \
         If this command does not return, unplug and replug the cable in the device's DATA port. \
         `update-device --link bluetooth` carries the update"
    )
}

/// Why the update stopped, and what fixes it.
fn failure_text(failure: Failure, image_known: bool) -> String {
    match failure {
        Failure::Silent if !image_known => format!(
            "the device did not answer the update, and its `Ready` names no image: it runs \
             firmware that takes no update over its link. Flash it once by hand: \
             see {RECOVERY_ADDRESS}"
        ),
        Failure::Silent => "the device stopped answering the update".to_owned(),
        Failure::Refused(UpdateState::FlashError) => format!(
            "the device refused the update: it has no second app slot or trial sector, or is \
             still on trial. A board on espflash's default partition table needs one flash by \
             hand with the device's own: see {RECOVERY_ADDRESS}"
        ),
        Failure::Refused(UpdateState::HashMismatch) => {
            "the device received the image damaged; run update-device again".to_owned()
        }
        Failure::Refused(UpdateState::TooLarge) => {
            "the image is larger than the device's update slot".to_owned()
        }
        Failure::Refused(state) => {
            format!("the device refused the update: {}", crate::text::update_state_text(state))
        }
        Failure::SwitchFailed(_) => "the device received the image whole, but switching to it \
                                     failed; run update-device again"
            .to_owned(),
        Failure::LostSession => {
            "the device kept dropping the update session; run update-device again".to_owned()
        }
    }
}

/// What starts a P4 log line that says the boot before ended in a panic, and goes on with it
/// (`firmware/p4-bridge/src/sd_log.rs`).
const PANICKED: [&str; 2] = ["last boot panicked: ", "last boot panicked, cont.: "];

/// A line the device sent during its update, as the operator reads it, or `None` for one that has
/// nothing to do with the update (the module's `//!`).
fn shown(line: &Line) -> Option<String> {
    match line {
        Line::Fault(text) => {
            let gps = [NO_GPS_RECEIVER, GPS_BUS_REFUSED, WRITE_REFUSED].contains(&text.as_str());
            (!gps).then(|| format!("fault  {text}"))
        }
        Line::Radio(text) => Some(format!("Info  {text}")),
        Line::Log(text) => {
            PANICKED.iter().any(|start| text.starts_with(start)).then(|| format!("Info  {text}"))
        }
    }
}

/// The update's progress, redrawn in place on a terminal and a line per tenth otherwise, and
/// the bridge's lines between.
struct ProgressLine {
    board: String,
    tty: bool,
    /// The last percentage drawn, and a line is half-drawn on the terminal.
    drawn: Option<u8>,
    /// `Install` is out, so a stop is not taken.
    installing: bool,
}

impl ProgressLine {
    fn new(board: String) -> Self {
        Self { board, tty: std::io::stdout().is_terminal(), drawn: None, installing: false }
    }

    /// The operator pressed ctrl-c.
    fn stopping(&mut self) {
        if self.installing {
            self.say("installing, so the update runs to its outcome; ctrl-c again exits now");
        } else {
            self.say("stopping; ending the device's update session");
        }
    }

    fn show(&mut self, percent: u8) {
        let due = match self.drawn {
            None => true,
            Some(last) if self.tty => last != percent,
            Some(last) => last / 10 != percent / 10,
        };
        if !due {
            return;
        }
        self.drawn = Some(percent);
        let text = format!("{:<6} {percent:>3}%  sending", self.board);
        if self.tty {
            print!("\r\x1b[K{text}");
            let _ = std::io::stdout().flush();
        } else {
            println!("{text}");
        }
    }

    /// A line of its own, below the progress.
    fn say(&mut self, text: &str) {
        if self.tty && self.drawn.is_some() {
            print!("\r\x1b[K");
        }
        self.drawn = None;
        println!("{:<6} {text}", self.board);
    }

    /// A line of its own, below the progress, naming the bridge itself.
    fn note(&mut self, text: &str) {
        if self.tty && self.drawn.is_some() {
            print!("\r\x1b[K");
        }
        self.drawn = None;
        println!("{text}");
    }

    /// What the update said, as its line.
    fn take(&mut self, said: Progress) {
        match said {
            Progress::ScanNotStopped => {
                self.say("did not report its scan stopped; updating anyway")
            }
            Progress::Sending { percent } => self.show(percent),
            Progress::Installing => {
                self.installing = true;
                self.say("installing; waiting for the device to come back");
            }
            Progress::LinkDropped => {
                self.say("the link dropped as the device restarts; reconnecting")
            }
            Progress::Confirmed => self.say("installed and confirmed"),
            Progress::RadioRestarted => self.say("the radio restarted on its bundled image"),
            Progress::RadioStillUpdating => {
                self.say("the radio's update is still running; `wartui status` shows its end");
            }
            Progress::Line(line) => {
                if let Some(text) = shown(&line) {
                    self.say(&text);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use wartui_app::update::image::BRIDGE_PROJECT;
    use wartui_app::update::testing::{P4_APP_HEADER, fixture_with};

    use super::super::{normalize, save_image_args};
    use super::*;

    #[test]
    fn flash_p4_saves_image_for_sixteen_megabytes_when_building() {
        // The P4's table ends at 0xFF1000, which `save-image` refuses under its 4 MB default.
        let args = save_image_args(&P4_BRIDGE_APP, Path::new("fw"), Path::new("e"), Path::new("b"));
        let at = args.iter().position(|arg| arg == "--flash-size").expect("no --flash-size");
        assert_eq!(args[at + 1], "16mb");
    }

    #[test]
    fn flash_p4_chooses_source_when_given_each_combination() {
        let image = Path::new("fw.bin");
        let dir = Path::new("fw");
        assert_eq!(
            source(&P4_BRIDGE_APP, Some(image), None, Some("v1")),
            Source::File(image.to_owned())
        );
        assert_eq!(
            source(&P4_BRIDGE_APP, None, Some(dir), Some("v1")),
            Source::Build(dir.to_owned())
        );
        let found = source(&P4_BRIDGE_APP, None, None, None);
        assert_eq!(found, Source::Build(normalize(Path::new(P4_BRIDGE_APP.dir))));
        let Source::Build(default) = found else { panic!("not a build") };
        assert!(default.ends_with("firmware/p4-bridge"), "{}", default.display());
    }

    #[test]
    fn flash_p4_fetches_release_asset_when_built_for_a_release() {
        // The name `release.yml` publishes the device's app image under.
        let asset = "wartui-device-app-esp32p4.bin";
        assert_eq!(
            source(&P4_BRIDGE_APP, None, None, Some("v1")),
            Source::Release { tag: "v1".to_owned(), asset }
        );
    }

    #[tokio::test]
    async fn flash_p4_refuses_image_in_a_dry_run_when_it_carries_no_appended_digest() {
        // As the real run refuses it: the digest is what names the image to the P4.
        let mut image = fixture_with(P4_APP_HEADER, BRIDGE_PROJECT, "0.1.0", 0x1000);
        // The header's `hash_appended` flag, cleared, and the SHA-256 it promised taken off.
        image[23] = 0;
        image.truncate(image.len() - 32);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p4.bin");
        std::fs::write(&path, image).unwrap();
        let args = Args {
            bridge: None,
            link: Some(Link::Bluetooth),
            config: None,
            image: Some(path.clone()),
            firmware_dir: None,
            dry_run: true,
            yes: false,
            force: false,
            first_flash: false,
            loader: None,
        };
        let bridge = BridgeSpec::Mac([0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0]);
        let target = Target::Bluetooth { bridge, memory: BridgeMemory::none() };
        let refused = run(&args, target).await.unwrap_err();
        let expected = format!(
            "{} carries no appended digest, which names the image to the device",
            path.display()
        );
        assert_eq!(format!("{refused:?}"), expected);
    }

    #[test]
    fn flash_p4_names_both_versions_when_asking() {
        let (from, to) = (Version::new(3, 1, 0), Version::new(3, 2, 0));
        assert_eq!(
            question("44:C0", from, to, false),
            "Update device 44:C0 from 3.1.0 to 3.2.0? [y/N] "
        );
        assert_eq!(
            question("44:C0", to, to, false),
            "Update device 44:C0 from 3.2.0 to another build of 3.2.0? [y/N] "
        );
        assert_eq!(
            question("44:C0", to, to, true),
            "Update device 44:C0 again, to the 3.2.0 image it already runs? [y/N] "
        );
    }

    #[test]
    fn flash_p4_shows_only_lines_about_the_update_when_device_says_others() {
        let fault = |text: &str| shown(&Line::Fault(text.to_owned()));
        let log = |text: &str| shown(&Line::Log(text.to_owned()));
        for gps in [NO_GPS_RECEIVER, GPS_BUS_REFUSED, WRITE_REFUSED] {
            assert_eq!(fault(gps), None, "{gps}");
        }
        assert_eq!(
            fault("the radio coprocessor is not answering").as_deref(),
            Some("fault  the radio coprocessor is not answering")
        );
        assert_eq!(log("N3 (A1:B0) runs 0.1.1"), None);
        assert_eq!(log("the node said: last boot panicked: x"), None, "a node's");
        for panic in ["last boot panicked: at main.rs", "last boot panicked, cont.: :12"] {
            assert_eq!(log(panic), Some(format!("Info  {panic}")));
        }
        let radio = "updating the radio to the bundled image (40%)";
        assert_eq!(shown(&Line::Radio(radio.to_owned())), Some(format!("Info  {radio}")));
    }

    #[test]
    fn flash_p4_names_wired_flash_when_bridge_reports_no_digest() {
        let text = failure_text(Failure::Silent, false);
        assert!(text.contains("names no image") && text.contains(RECOVERY_ADDRESS), "{text}");
        assert!(!failure_text(Failure::Silent, true).contains(RECOVERY_ADDRESS));
    }

    #[test]
    fn flash_p4_names_port_stall_when_sender_goes_silent_on_unwritten_ops() {
        // A port that stops draining is not a receiver that stopped answering: the remedy is
        // the cable, and the command itself may not return.
        let text = failed_error("71:F4", Failed::PortStalled { percent: 42 }).to_string();
        assert!(text.contains("stopped taking the image at 42%"), "{text}");
        assert!(text.contains("replug the cable in the device's DATA port"), "{text}");
        assert!(text.contains("`update-device --link bluetooth`"), "{text}");
    }

    #[test]
    fn flash_p4_names_wired_flash_when_bridge_has_no_update_slot() {
        let failure = Failure::Refused(UpdateState::FlashError);
        let text = failed_error("71:F4", Failed::Sender { failure, image_known: true });
        let text = text.to_string();
        assert!(text.contains("partition table") && text.contains(RECOVERY_ADDRESS), "{text}");
    }

    #[test]
    fn flash_p4_says_run_again_when_switch_to_image_fails() {
        // A refusal after `Install`: the image arrived whole, so the table is not at fault.
        let text = failure_text(Failure::SwitchFailed(UpdateState::FlashError), true);
        assert!(text.contains("switching") && text.contains("run update-device again"), "{text}");
        assert!(!text.contains("partition table") && !text.contains(RECOVERY_ADDRESS), "{text}");
    }

    #[test]
    fn flash_p4_names_wired_flash_when_frames_fail_the_frame_check() {
        // A build from before the frozen core: no `Ready` of it reads, so only a wire reaches it.
        let text = no_ready_text("71:F4", "/dev/ttyACM0", "no answer in 10 s", true);
        assert!(text.contains("runs other firmware") && text.contains(RECOVERY_ADDRESS), "{text}");
        let text = no_ready_over_bluetooth("71:F4", "no answer in 30 s", true);
        assert!(text.contains("runs other firmware") && text.contains(RECOVERY_ADDRESS), "{text}");
    }

    #[test]
    fn flash_p4_says_no_frozen_core_or_stack_words_when_any_line_names_the_firmware() {
        let version = wartui_proto::bus::Version::new(BRIDGE_VERSION.major + 1, 0, 0);
        let digest = [0x11; DIGEST_LEN];
        let mut lines = vec![
            no_ready_text("71:F4", "/dev/ttyACM0", "no answer in 10 s", true),
            no_ready_over_bluetooth("71:F4", "no answer in 30 s", true),
        ];
        for standing in [
            Standing::of(version, BRIDGE_VERSION, false),
            Standing::Apart { older: End::Bridge },
            Standing::OtherBuild,
        ] {
            let core = BridgeCore {
                mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
                image: Some(digest),
                version,
                trial: wartui_proto::link::Trial::Settled,
                uptime_ms: 400,
                standing,
            };
            lines.push(found_text(&core));
            lines.push(before_update("44:C0", &core, &digest, false).expect_err("already runs it"));
        }
        for state in [
            UpdateState::Idle,
            UpdateState::Receiving,
            UpdateState::Verified,
            UpdateState::WrongBoard,
            UpdateState::Unknown(9),
        ] {
            lines.push(failure_text(Failure::Refused(state), true));
        }
        for error in [wartui_bridge::SendError::Full, wartui_bridge::SendError::Closed] {
            lines.push(format!("{:?}", failed_error("71:F4", Failed::Queue(error))));
        }
        for line in lines {
            assert!(!line.contains("frozen core"), "{line}");
            assert!(!line.contains("P4"), "{line}");
            assert!(!line.contains("Caused by"), "{line}");
            assert_eq!(crate::text::poisoned(&line), None, "{line}");
            // `{:?}` of a state would print its variant's name.
            assert!(!line.contains("Unknown(") && !line.contains("WrongBoard"), "{line}");
        }
    }

    #[test]
    fn flash_p4_keeps_the_transports_line_when_device_does_not_announce_itself() {
        // The reason is the transport's plain line, which carries its fix; no stack's words reach
        // it, since the transport keeps them apart.
        let forbidden =
            wartui_bridge::TransportError::Forbidden { port: "/dev/ttyACM0".to_owned() };
        let open = wartui_bridge::TransportError::Open {
            port: "/dev/ttyACM0".to_owned(),
            busy: true,
            said: crate::text::POISON.to_owned(),
        };
        for why in [forbidden.to_string(), open.to_string()] {
            let usb = no_ready_text("71:F4", "/dev/ttyACM0", &why, false);
            assert!(usb.contains(&format!("({why})")), "{usb}");
            let bluetooth = no_ready_over_bluetooth("71:F4", &why, false);
            assert!(bluetooth.ends_with(&why), "{bluetooth}");
            for line in [usb, bluetooth] {
                assert_eq!(crate::text::poisoned(&line), None, "{line}");
            }
        }
        for reason in wartui_bridge::reasons::samples() {
            let line = no_ready_over_bluetooth("71:F4", &reason, false);
            assert_eq!(crate::text::poisoned(&line), None, "{line}");
        }
    }

    #[test]
    fn flash_p4_says_what_it_found_when_bridge_is_incompatible() {
        let version = wartui_proto::bus::Version::new(BRIDGE_VERSION.major + 1, 0, 0);
        let core = BridgeCore {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
            image: None,
            version,
            trial: wartui_proto::link::Trial::Settled,
            uptime_ms: 400,
            standing: Standing::of(version, BRIDGE_VERSION, false),
        };
        let text = found_text(&core);
        assert!(text.contains(&format!("{version}, newer than wartui {BRIDGE_VERSION}")), "{text}");
        let other = BridgeCore { version: BRIDGE_VERSION, standing: Standing::OtherBuild, ..core };
        assert!(found_text(&other).contains("another build"), "{}", found_text(&other));
    }

    #[test]
    fn flash_p4_refuses_when_incompatible_bridge_already_runs_the_image() {
        // The update would end `AlreadyCurrent` and leave the bridge as unreadable as it was.
        let version = wartui_proto::bus::Version::new(BRIDGE_VERSION.major + 1, 0, 0);
        let digest = [0x11; DIGEST_LEN];
        let core = BridgeCore {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
            image: Some(digest),
            version,
            trial: wartui_proto::link::Trial::Settled,
            uptime_ms: 400,
            standing: Standing::of(version, BRIDGE_VERSION, false),
        };
        let refused = before_update("44:C0", &core, &digest, false).expect_err("a failure");
        assert_eq!(
            refused,
            format!(
                "44:C0 already runs this image: device firmware {version}, newer than wartui \
                 {BRIDGE_VERSION}, which this wartui only updates or resets. Use a wartui built \
                 from the tree the image came from, or send a different image"
            )
        );

        // Another image is sent, and a readable bridge is said nothing of.
        let other = before_update("44:C0", &core, &[0x22; DIGEST_LEN], false).expect("sent");
        assert_eq!(
            other.as_deref(),
            Some(
                format!(
                    "runs other firmware, device firmware {version}, newer than wartui \
                     {BRIDGE_VERSION}, which this wartui only updates or resets"
                )
                .as_str()
            )
        );
        // `--force` sends the same image, saying what it found as for another.
        assert_eq!(before_update("44:C0", &core, &digest, true), Ok(other));
        let readable = BridgeCore { version: BRIDGE_VERSION, standing: Standing::Same, ..core };
        for force in [false, true] {
            assert_eq!(before_update("44:C0", &readable, &digest, force), Ok(None));
        }
    }

    #[test]
    fn flash_p4_names_held_port_when_nothing_arrived() {
        let text = no_ready_text("71:F4", "/dev/ttyACM0", "no answer in 10 s", false);
        assert!(text.contains("wartui run") && text.contains("still starting"), "{text}");
        assert!(!text.contains("frame check") && !text.contains(RECOVERY_ADDRESS), "{text}");
    }

    #[test]
    fn flash_p4_claims_no_wait_beyond_the_reason_when_port_fails_at_once() {
        // A held port fails at about 0 s, so the text's only figure is the one in the reason.
        let text = no_ready_text("71:F4", "/dev/ttyACM0", "could not open /dev/ttyACM0", false);
        assert!(text.contains("(could not open /dev/ttyACM0)"), "{text}");
        assert!(!text.contains(" s "), "{text}");
    }

    #[test]
    fn flash_p4_words_failed_confirm_when_ready_says_confirm_failed() {
        let text = failed_error("71:F4", Failed::NotConfirmed).to_string();
        assert!(text.contains("could not confirm it") && text.contains("rolls back"), "{text}");
        assert!(text.starts_with("71:F4 installed the new image, but "), "{text}");
    }

    #[test]
    fn flash_p4_says_image_kept_when_stopped_while_sending() {
        let text = stopped_text("71:F4");
        assert_eq!(
            text,
            "stopped before the install; 71:F4 keeps its image, and update-device can be run again"
        );
    }

    #[test]
    fn flash_p4_says_rolls_back_when_confirm_is_unseen() {
        let text = failed_error("71:F4", Failed::NoConfirm { secs: Some(3) }).to_string();
        assert!(text.contains("no confirm was seen within 3 s") && text.contains("rolls back"));
        let text = failed_error("71:F4", Failed::NoConfirm { secs: None }).to_string();
        assert!(text.contains("no confirm was seen over Bluetooth") && text.contains("rolls back"));
    }

    #[test]
    fn flash_p4_names_bridge_when_it_comes_back_on_another_image() {
        let text = failed_error("71:F4", Failed::RolledBack).to_string();
        assert_eq!(text, "71:F4 did not boot the new image; rolled back");
        let text = failed_error("71:F4", Failed::OtherImage).to_string();
        assert_eq!(text, "71:F4 came back running another image");
        let text = failed_error("71:F4", Failed::NeverTookInstall).to_string();
        assert_eq!(
            text,
            "71:F4 never took the install, and keeps its image; run update-device again"
        );
        assert_eq!(failed_error("71:F4", Failed::NotBack).to_string(), "71:F4 did not come back");
    }

    #[test]
    fn flash_p4_names_the_link_when_bridge_does_not_come_back() {
        let usb = failed_error("71:F4", Failed::NoComeBack { over: Link::Usb, secs: 120 });
        let usb = usb.to_string();
        assert!(usb.starts_with("the device did not come back within 120 s"), "{usb}");
        let bt = failed_error("71:F4", Failed::NoComeBack { over: Link::Bluetooth, secs: 180 });
        let bt = bt.to_string();
        assert!(bt.contains("over Bluetooth within 180 s") && bt.contains("--link usb"), "{bt}");
    }

    #[test]
    fn flash_p4_says_update_was_not_sent_when_an_op_cannot_be_queued() {
        let error = failed_error("71:F4", Failed::Queue(wartui_bridge::SendError::Full));
        assert_eq!(
            format!("{error:?}"),
            "could not send the update: too many commands are waiting for the device; run the \
             command again"
        );
    }
}
