//! wartui's command line.
//!
//! `run` is the tool; `flash-nodes` and `update-device` put the firmware on the boards it
//! drives, and `update-nodes` updates the nodes' firmware through the device. Everything else checks one
//! link in the chain when `run` is not showing what it should, and `crates/wartui/README.md`
//! § "When nothing arrives" has which to reach for.
//! `--log-file` is there because the TUI owns the terminal, so the transport has nowhere else
//! to say what it tried and what the OS said.
//!
//! **Every Bluetooth link is closed before the process exits.** `main` waits for each to
//! unsubscribe and disconnect once the command returns, by any route, so the bridge never keeps
//! serving a host that has gone (`wartui_bridge::close_all`). A ctrl-c reaches that wait too:
//! `status`, `reset`, `power-cycle`, `fan`, `channels`, `scan`, `sd`, `bluetooth` and
//! `gps-cold-start` stop at one, `update-device` once it has a device to update, and `sniff`,
//! `update-nodes` and `run`'s view watch for one themselves (`wartui_desktop::Terminate`), the view
//! also reading a typed one as a key. Watching installs tokio's handler for the rest of the
//! process, and `update-device`'s setup of a new board blocks its task, so nothing before a setup
//! watches; until then a ctrl-c ends the process at once.
//!
//! **A command's error is printed the moment it returns, and nothing at exit waits unbounded.**
//! A serial port thread the kernel holds in `write` or `close` never ends (`serial` § `connect`),
//! and a runtime dropped at the end of a `#[tokio::main]` waits for every worker before std prints
//! the error. So `main` builds its runtime by hand, prints the error itself, names each port still
//! held after 2 s (`serial::held_ports`) so the operator knows to replug it, and shuts the
//! runtime down without waiting on it.
//!
//! **A link's failure prints as one line, and any other with its causes** (`error_text`). A link's
//! causes are a stack's words, which the transport logs and a screen never shows
//! (`wartui_bridge::reasons`). A file's or a site's causes are the OS's or the library's words,
//! which name what to fix, so they stay, less the OS's error number.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use wartui_bridge::ble::{BleTransport, SCAN_FOR, pairing_notice_allowance};
use wartui_bridge::ports::{PortCandidate, is_ch343};
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::serial::{self, SerialTransport, discover_ports};
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::spec::BridgeSpec;
use wartui_bridge::{BridgeInfo, DisconnectCause, LinkEvent, LinkHandle, NO_FIRMWARE_P4};
use wartui_desktop::radio_traits;
use wartui_proto::link::LoopPhase;
use wartui_proto::mac;
use wartui_proto::reset::ResetCause;

use crate::config::Link;

mod analyze;
mod bench;
mod bluetooth;
mod channels;
mod config;
mod export;
mod fan;
mod flash;
mod gps_bench;
mod ota;
mod pick;
mod power_cycle;
mod reset;
mod run;
mod scan;
mod sd;
mod sd_files;
mod sd_log;
mod sniff;
mod status;
mod text;
mod tui;
mod upload;

#[derive(Parser)]
#[command(
    name = "wartui",
    version = env!("WARTUI_VERSION"),
    about = "Run a wartui wardriving device: capture, watch, export, upload"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Append this run's diagnostics to a file: which port was opened, why a
    /// link went down, commands that would not fit. `RUST_LOG` sets the level,
    /// `info` by default; `debug` adds every retry and every frame that would
    /// not decode. Without this, nothing is logged anywhere — the view cannot
    /// share a terminal with a log.
    #[arg(long, value_name = "PATH", global = true)]
    log_file: Option<PathBuf>,

    /// With no subcommand, these are `run`'s arguments.
    #[command(flatten)]
    run: run::Args,
}

#[derive(Subcommand)]
enum Command {
    /// Capture with the device and watch it live. The default.
    Run(run::Args),
    /// Write a capture as gzipped WiGLE CSV files.
    Export(export::Args),
    /// Summarize a capture: what it holds and what it lost on the way in.
    Analyze(analyze::Args),
    /// Upload a capture that has ended to WDGWars and WiGLE.
    Upload(upload::Args),
    /// Print every frame the device hears.
    Sniff(sniff::Args),
    /// Ask the device for its counters and uptime.
    Status(status::Args),
    /// Reboot the device, for when it has stopped answering.
    Reset(reset::Args),
    /// Switch one node off and on.
    PowerCycle(power_cycle::Args),
    /// Read or set the device's lid fan duty, which the device keeps across its reboots.
    Fan(fan::Args),
    /// Read or set the channels the nodes scan, which the device keeps across its reboots.
    Channels(channels::Args),
    /// Start or stop the device's scan, or show it. The device scans on with no host attached.
    Scan(scan::Args),
    /// Show the device's microSD card, format it, set whether the device logs to it and its bus
    /// clock, or list, pull and delete the log's files.
    Sd(sd::Args),
    /// Print an SD card log as text, from log files read off the card. `sd log` is the setting.
    SdLog(sd_log::Args),
    /// List the wartui devices, nodes and USB serial ports plugged in over USB, and the address
    /// of each.
    Ports,
    /// Flash node firmware onto every node plugged in over USB, skipping the device.
    #[command(name = "flash-nodes")]
    FlashFleet(flash::fleet::Args),
    /// Update the device's firmware over its USB or Bluetooth link.
    #[command(name = "update-device")]
    FlashBridge(flash::bridge::Args),
    /// Update the nodes' firmware through the device.
    #[command(name = "update-nodes")]
    Ota(ota::Args),
    /// Pair this PC with the device over Bluetooth, forget it, or let phones link to it.
    Bluetooth(bluetooth::Args),
    /// Drive the simulator into a store with nothing drawn, and report what it
    /// cost the disk.
    #[command(hide = true)]
    Bench(bench::Args),
    /// Cold-start the device's GPS receiver, or with `--dump` measure its navigation database.
    #[command(hide = true)]
    GpsColdStart(gps_bench::Args),
}

fn main() -> std::process::ExitCode {
    let cli = parse(std::env::args_os()).unwrap_or_else(|e| e.exit());
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("starting the async runtime")
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Error: {}", error_text(&error));
            return std::process::ExitCode::FAILURE;
        }
    };
    let code = runtime.block_on(command(cli));
    // Not waited on: the command has returned and its links are closed, so what is left is a
    // blocking call nobody awaits, such as the read of an answer a ctrl-c interrupted.
    runtime.shutdown_background();
    code
}

/// The longest `main` waits for a serial port's handles to close before naming it held.
const PORTS_CLOSE_WITHIN: Duration = Duration::from_secs(2);

/// Run the command, report how it ended, and let its links go.
async fn command(cli: Cli) -> std::process::ExitCode {
    // Held for the whole process: dropping the guard stops the writer thread,
    // and the last thing logged before an exit is usually the interesting one.
    let log = match logging(cli.log_file.as_deref()) {
        Ok(log) => log,
        Err(error) => {
            eprintln!("Error: {}", error_text(&error));
            return std::process::ExitCode::FAILURE;
        }
    };
    let outcome = match cli.command {
        // Each command loads `wartui.toml` itself, if at all. `status`, `sniff`, `reset`,
        // `power-cycle`, `fan`, `channels`, `scan`, `update-nodes`, `bluetooth` and
        // `gps-cold-start` read a broken one as no device remembered, and `ports` and
        // `flash-nodes` never read it.
        None => run::run(cli.run).await,
        Some(Command::Run(args)) => run::run(args).await,
        Some(Command::Export(args)) => export::run(args),
        Some(Command::Analyze(args)) => analyze::run(args),
        Some(Command::Upload(args)) => upload::run(args),
        Some(Command::Sniff(args)) => sniff::run(args).await,
        Some(Command::Status(args)) => interruptible(status::run(args)).await,
        Some(Command::Reset(args)) => interruptible(reset::run(args)).await,
        Some(Command::PowerCycle(args)) => interruptible(power_cycle::run(args)).await,
        Some(Command::Fan(args)) => interruptible(fan::run(args)).await,
        Some(Command::Channels(args)) => interruptible(channels::run(args)).await,
        Some(Command::Scan(args)) => interruptible(scan::run(args)).await,
        Some(Command::Sd(args)) => interruptible(sd::run(args)).await,
        Some(Command::SdLog(args)) => sd_log::run(args),
        Some(Command::Ports) => ports().await,
        Some(Command::FlashFleet(args)) => flash::fleet::run(args),
        // Interruptible once its link is open (`flash::p4`).
        Some(Command::FlashBridge(args)) => flash::bridge::run(args).await,
        Some(Command::Ota(args)) => ota::run(args).await,
        Some(Command::Bluetooth(args)) => interruptible(bluetooth::run(args)).await,
        Some(Command::Bench(args)) => bench::run(args).await,
        Some(Command::GpsColdStart(args)) => interruptible(gps_bench::run(args)).await,
    };
    // Printed now, in the form std prints for a `main` returning `anyhow::Result`: what follows
    // can wait on a port the kernel holds, and the reason must not wait with it.
    let code = match &outcome {
        Ok(()) => std::process::ExitCode::SUCCESS,
        // A ctrl-c says nothing, as a shell's own interrupt does.
        Err(error) if error.is::<Interrupted>() => std::process::ExitCode::from(INTERRUPTED_EXIT),
        Err(error) => {
            eprintln!("Error: {}", error_text(error));
            std::process::ExitCode::FAILURE
        }
    };
    // The command's links went with it; a Bluetooth one is let go of here.
    wartui_bridge::close_all(wartui_bridge::CLOSE_WITHIN).await;
    for path in serial::held_ports(PORTS_CLOSE_WITHIN).await {
        // The exit that follows can still free it: the kernel lets some held ports go there.
        eprintln!(
            "{path} has not closed. If this command does not return, unplug and replug the \
             cable in the device's DATA port"
        );
    }
    drop(log);
    code
}

/// What `main` prints after `Error: ` for a command that failed with `error`.
///
/// A link's failure is one line, as the fault box gives it: the transport's or the wait's own,
/// with no `Caused by:`, since a link's sources are a stack's words and the transport logs them
/// ([`link_line`]). Any other failure, a file's or a site's, keeps its context and its causes, the
/// OS's words included, which name what to fix; only the OS's error number goes.
pub(crate) fn error_text(error: &anyhow::Error) -> String {
    match error.chain().find_map(link_line) {
        Some(line) => line,
        None => without_os_error(&format!("{error:?}")),
    }
}

/// [`error_text`] on one line, its causes joined by `: `, for a line that quotes a failure.
pub(crate) fn error_line(error: &anyhow::Error) -> String {
    match error.chain().find_map(link_line) {
        Some(line) => line,
        None => without_os_error(&format!("{error:#}")),
    }
}

/// The operator's line for `error` when it is a link's failure: a transport's, a wait's, a queue's,
/// or a wait that ran out.
fn link_line(error: &(dyn std::error::Error + 'static)) -> Option<String> {
    if let Some(error) = error.downcast_ref::<wartui_bridge::TransportError>() {
        return Some(error.to_string());
    }
    if let Some(error) = error.downcast_ref::<wartui_app::ops::LinkError>() {
        return Some(status::link_text(error, status::NO_STATUS));
    }
    if let Some(error) = error.downcast_ref::<wartui_bridge::SendError>() {
        return Some(status::send_text(error, "the command"));
    }
    error.is::<tokio::time::error::Elapsed>().then(|| status::NO_STATUS.to_owned())
}

/// `text` without the ` (os error 2)` a Rust I/O error appends to the OS's words.
fn without_os_error(text: &str) -> String {
    const MARK: &str = " (os error ";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(MARK) {
        let after = &rest[at + MARK.len()..];
        let digits = after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len());
        if digits > 0 && after[digits..].starts_with(')') {
            out.push_str(&rest[..at]);
            rest = &after[digits + 1..];
        } else {
            out.push_str(&rest[..at + MARK.len()]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// The exit status after a ctrl-c: 128 plus `SIGINT`, as a shell reports one.
const INTERRUPTED_EXIT: u8 = 130;

/// A command stopped by ctrl-c.
#[derive(Debug)]
pub(crate) struct Interrupted;

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("interrupted")
    }
}

impl std::error::Error for Interrupted {}

/// Run `command`, or stop it at a ctrl-c, dropping its link so `main` can close it.
pub(crate) async fn interruptible<T>(command: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::select! {
        outcome = command => outcome,
        // A handler that would not install is no ctrl-c: the arm is disabled, not fired.
        Ok(()) = tokio::signal::ctrl_c() => Err(Interrupted.into()),
    }
}

/// Parse the command line, refusing `run`'s arguments ahead of another subcommand.
///
/// They are flattened into [`Cli`] so that a bare `wartui` runs, which means clap
/// accepts them before any subcommand too, and then nothing reads them:
/// `wartui --device X status` opens whatever board detection found and reports that
/// no device was there. An argument that silently does nothing is worse than an error,
/// so one typed there is refused. `--log-file` is global and means the same in either
/// place.
fn parse<I, T>(args: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    use clap::{CommandFactory, FromArgMatches, error::ErrorKind, parser::ValueSource};

    let mut command = Cli::command();
    let matches = command.try_get_matches_from_mut(args)?;
    if let Some((name, _)) = matches.subcommand() {
        let misplaced = command.get_arguments().find(|arg| {
            !arg.is_global_set()
                && matches.value_source(arg.get_id().as_str()) == Some(ValueSource::CommandLine)
        });
        if let Some(arg) = misplaced {
            let flag = arg.get_long().unwrap_or(arg.get_id().as_str());
            let takes_it = command
                .find_subcommand(name)
                .is_some_and(|sub| sub.get_arguments().any(|a| a.get_long() == Some(flag)));
            let advice = if takes_it {
                format!("put it after the subcommand: wartui {name} --{flag} ...")
            } else {
                format!("'{name}' does not take it")
            };
            return Err(command.error(
                ErrorKind::ArgumentConflict,
                format!("'--{flag}' before '{name}' would be ignored; {advice}"),
            ));
        }
    }
    Cli::from_arg_matches(&matches)
}

/// Send `tracing` output to `path`, if one was given (`wartui_desktop::log`).
fn logging(path: Option<&Path>) -> Result<Option<wartui_desktop::log::WorkerGuard>> {
    let Some(shown) = path else { return Ok(None) };
    wartui_desktop::log::to_file(path, "wartui", env!("WARTUI_VERSION"))
        .with_context(|| format!("opening the log file {}", shown.display()))
}

/// List the Espressif boards and CH343s attached, each named by the address it transmits
/// from.
///
/// The address is the point of the command. Every node reports one vendor and product
/// and sits on an adjacent device node, so a path says nothing about which node it
/// reaches — while a node's USB serial number *is* its MAC, so the OS has already
/// answered, with nothing opened and no `esp` tool. A CH343's serial number is its own,
/// so each is asked with `Identify` (`serial::probe`), and the row names the device
/// that answered. A node is the row `wartui sniff` attributes heartbeats to.
async fn ports() -> Result<()> {
    let attached = wartui_desktop::serial_ports();
    let found = discover_ports(attached.as_ref()).context("listing serial ports")?;
    if found.is_empty() {
        println!("{}", no_boards_notice());
        return Ok(());
    }
    for candidate in found {
        println!("{}", candidate.path);
        let (address, product) = if is_ch343(&candidate) {
            let probed = serial::probe(&attached, candidate.clone()).await;
            match (probed.mac, probed.refused) {
                (Some(mac), _) => (mac::full(&mac).to_string(), "wartui device (DATA port)"),
                // Only its USB IDs match: an unrelated adapter has the same ones.
                (None, None) => ("not answering".to_owned(), "USB serial"),
                (None, Some(_)) => ("busy or refused".to_owned(), "USB serial"),
            }
        } else {
            let address = candidate.mac().map_or_else(
                || "address not reported".to_owned(),
                |mac| mac::full(&mac).to_string(),
            );
            (address, candidate.product.as_deref().unwrap_or("unknown device"))
        };
        // Padded to the width of the longest words rather than an address: an unaddressed
        // board in the list must not shift every column on its own row.
        match (candidate.vid, candidate.pid) {
            (Some(vid), Some(pid)) => println!("  {address:<20}  {product}  ({vid:04x}:{pid:04x})"),
            _ => println!("  {address:<20}  {product}"),
        }
    }
    Ok(())
}

/// What `wartui ports` says with no board to list. A board the list misses has no address to
/// name it by, so only a path reaches it.
fn no_boards_notice() -> String {
    [
        "Nothing is plugged in over USB: no wartui device, node or USB serial port.".to_owned(),
        NO_FIRMWARE_P4.to_owned(),
        "A device not listed here can be named only by its path: --device PATH.".to_owned(),
    ]
    .join("\n")
}

/// The device saved in `wartui.toml`, from `explicit` (`--config`) or the default file, for a
/// command that does not save it to open first.
///
/// What the transport remembers into it is dropped at exit. Only `run` and `update-device` save
/// the device, so a one-off `wartui status --device X` never decides what every later run opens.
fn memory(explicit: Option<&Path>) -> BridgeMemory {
    unsaved_memory(&config::remembered_bridge(explicit))
}

/// A handle holding the bridge `saved` remembers, for a command that does not save it.
///
/// Remembering stays on whatever `remember` says: the handle is let go at exit, and within the
/// command the transport finds the board it connected to again by what it remembered.
fn unsaved_memory(saved: &config::Bridge) -> BridgeMemory {
    let memory = saved.memory();
    memory.set_enabled(true);
    memory
}

/// The link a command reaches the device over: `--link`, else what a `--device` path says, since
/// a path is a USB port, else `[device] link` as `saved`, else USB.
///
/// # Errors
/// When `--link bluetooth` is given with a `--device` path.
fn link_for(flag: Option<Link>, bridge: Option<&str>, saved: Option<Link>) -> Result<Link> {
    let by_path = bridge.filter(|bridge| matches!(spec(bridge), BridgeSpec::Path(_)));
    match (flag, by_path) {
        (Some(Link::Bluetooth), Some(path)) => anyhow::bail!(
            "--device {path} is a USB port; over --link bluetooth, name the device by its \
             address: --device XX:YY"
        ),
        (Some(link), _) => Ok(link),
        (None, Some(_)) => Ok(Link::Usb),
        (None, None) => Ok(saved.unwrap_or_default()),
    }
}

/// How long a command waits for the bridge to announce itself over `link`: over Bluetooth, the
/// scan that finds it comes first, and where the OS pairs on the connection, the subscription's
/// wait before its pairing notice, which stretches the wait ([`status::wait_for_ready`]).
fn connect_wait(link: Link) -> Duration {
    match link {
        Link::Usb => CONNECT_NOTICE_AFTER,
        Link::Bluetooth => {
            SCAN_FOR + CONNECT_NOTICE_AFTER + pairing_notice_allowance(radio_traits())
        }
    }
}

/// `--sim`'s node count: at most one node per node-bus slot, as on a real bridge.
fn sim_nodes() -> clap::builder::RangedI64ValueParser<u8> {
    clap::value_parser!(u8).range(0..=wartui_proto::plan::MAX_NODES as i64)
}

/// Open whichever transport the arguments called for: the simulator, or the bridge over `link`.
/// The one place a transport is picked.
fn open(
    bridge: Option<&str>,
    sim: Option<u8>,
    link: Link,
    memory: BridgeMemory,
) -> Result<LinkHandle> {
    if let Some(node_count) = sim {
        let config = SimConfig { node_count, ..SimConfig::default() };
        return SimTransport::new(config).start().context("starting the simulator");
    }
    match link {
        Link::Usb => match bridge.map(spec) {
            Some(spec) => SerialTransport::with_spec(wartui_desktop::serial_ports(), spec),
            None => SerialTransport::new(wartui_desktop::serial_ports()),
        }
        .remember_in(memory)
        .start(),
        Link::Bluetooth => match bridge.map(spec) {
            Some(spec) => BleTransport::with_spec(ble_radio(), spec),
            None => BleTransport::new(ble_radio()),
        }
        .remember_in(memory)
        .start(),
    }
    .context("opening the link")
}

/// The radio a Bluetooth link runs on: the desktop's.
fn ble_radio() -> std::sync::Arc<dyn wartui_bridge::pipe::Radio> {
    wartui_desktop::ble_radio()
}

/// Open the simulator, or the bridge `bridge` names over the link [`link_for`] picks, with the
/// remembered bridge read from `config`. Returns the handle and that link.
fn open_remembered(
    bridge: Option<&str>,
    sim: Option<u8>,
    flag: Option<Link>,
    config: Option<&Path>,
) -> Result<(LinkHandle, Link)> {
    let saved = config::remembered_bridge(config);
    let over = link_for(flag, bridge, saved.link)?;
    Ok((open(bridge, sim, over, unsaved_memory(&saved))?, over))
}

/// Open the one bridge `named` resolves to, with the remembered bridge read from `config`, and
/// wait for its `Ready`. `fan`, `channels`, `scan`, `sd`, `power-cycle` and `gps-cold-start`
/// connect through this.
///
/// Over USB it resolves as `wartui reset` does ([`reset::board_to_reset`]). Over Bluetooth the
/// transport refuses a `named` that several advertising bridges match, and the `Ready` names the
/// board before anything is sent.
async fn connect_one(
    named: Option<&str>,
    flag: Option<Link>,
    config: Option<&Path>,
) -> Result<(LinkHandle, BridgeInfo)> {
    let remembered = crate::config::remembered_bridge(config);
    let link = link_for(flag, named, remembered.link)?;
    let memory = unsaved_memory(&remembered);
    let mut handle = match link {
        Link::Usb => {
            let ports = wartui_desktop::serial_ports();
            let port = reset::board_to_reset(
                named,
                &remembered,
                || serial::discover_bridges(ports.as_ref()),
                |found| {
                    let ports = &ports;
                    async move { serial::probe_all(ports, &found).await }
                },
            )
            .await?;
            open(Some(&port), None, link, memory)?
        }
        Link::Bluetooth => open(named, None, link, memory)?,
    };
    match status::wait_for_ready(&mut handle, link, connect_wait(link)).await? {
        Some(info) => Ok((handle, info)),
        None => anyhow::bail!("{}", no_bridge_notice(named, link).await),
    }
}

/// A setting, as the command line spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum OnOff {
    On,
    Off,
}

impl OnOff {
    /// Whether this is `on`.
    const fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

/// How a `--device` value was meant. Parsing it cannot fail: what is not an address
/// is a path, and whether that path exists is the transport's question.
fn spec(bridge: &str) -> BridgeSpec {
    bridge.parse().unwrap_or_else(|never| match never {})
}

/// Render a link-level event that is not a frame.
///
/// These are printed for every mode: a disconnect during a capture is exactly
/// the kind of thing that should not be silent.
fn describe(event: &LinkEvent) -> Option<String> {
    match event {
        LinkEvent::Connected(info) => {
            Some(format!("device {}, firmware {}", mac::full(&info.mac), info.fw_version))
        }
        // The transport is connected and waits on the OS's pairing dialog, or past it on the
        // bridge's answer: its notice alone.
        LinkEvent::Disconnected {
            reason,
            cause: DisconnectCause::AwaitingPairing | DisconnectCause::AwaitingReady,
        } => Some(reason.clone()),
        LinkEvent::Disconnected { reason, .. } => Some(format!("link down: {reason}")),
        LinkEvent::Garbled(err) => Some(format!("undecodable frame: {err}")),
        // Once per life: every `Identify` brings another.
        LinkEvent::Incompatible { core, fresh: true } => Some(crate::text::incompatible_text(
            core.version,
            wartui_proto::link::BRIDGE_VERSION,
            core.standing,
        )),
        // The same life answering again: nothing new to say.
        LinkEvent::Again(_)
        | LinkEvent::Incompatible { fresh: false, .. }
        | LinkEvent::Message(_) => None,
    }
}

/// One line saying how the bridge came to be running this life.
///
/// Every command that has a [`BridgeInfo`] prints this, because a bridge that
/// restarted lost its channel and its peer table. [`ResetCause::PowerOn`] says so
/// plainly rather than being hidden, so an absent line never needs interpreting.
#[must_use]
pub fn last_reset_line(info: &BridgeInfo) -> String {
    let cause = match info.reset_cause {
        ResetCause::PowerOn => "powered on",
        ResetCause::Software => "reset by its own firmware, a panic or a reset command",
        ResetCause::Watchdog => {
            "reset by its watchdog: a hung image, or one on trial that no host confirmed"
        }
        ResetCause::Lockup => "reset by the chip after the CPU locked up",
        ResetCause::Brownout => "reset by a brownout, so check the cable and the hub",
        ResetCause::External => "reset over USB, by espflash or a replug",
        ResetCause::Unknown => "reset for a reason it could not name",
    };
    // The phase is only ever a hint: the radio link marks it on every packet, so it says
    // what ran last, not what stopped the bridge (`LoopPhase`). `Boot` is the exception:
    // nothing else has marked yet, so it is a fact. `Unknown` has nothing to name.
    let phase = match info.last_phase {
        LoopPhase::Command => Some("it last ran a host command"),
        LoopPhase::DrainLink => Some("it last read host commands"),
        LoopPhase::Pump => Some("it last wrote to the host"),
        LoopPhase::Boot => Some("it had not finished starting"),
        LoopPhase::RadioLink => Some("it last ran its radio link"),
        LoopPhase::Unknown => None,
    };
    match phase {
        Some(phase) => format!("last reset  {cause}; {phase}"),
        None => format!("last reset  {cause}"),
    }
}

/// How long to wait for a bridge to identify itself before saying nothing has.
///
/// The bridge answers in about two milliseconds when it is well, so this is not
/// a latency budget — it is long enough that a dongle still bringing its radio
/// up is not accused of being wedged. The time a bridge has to answer any request, so the notice
/// and every command's wait cannot disagree about how long was waited.
pub const CONNECT_NOTICE_AFTER: Duration = wartui_app::ops::REPLY_TIMEOUT;

/// What to say when no bridge has answered over `link`: over USB, [`silence_notice`] over the
/// CH343s attached now, where a listing that fails reads as none attached, and the transport
/// names that failure; over Bluetooth, [`bluetooth_silence_text`], asking BlueZ off the runtime
/// whether this PC is paired ([`listing_here`]).
pub async fn no_bridge_notice(bridge: Option<&str>, link: Link) -> String {
    match link {
        Link::Usb => silence_notice(
            bridge,
            &serial::discover_bridges(wartui_desktop::serial_ports().as_ref()).unwrap_or_default(),
            CONNECT_NOTICE_AFTER,
        ),
        Link::Bluetooth => bluetooth_silence_text(bridge, listing_here(bridge).await),
    }
}

/// What BlueZ lists of the bridge a silence over Bluetooth is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Listing {
    /// No such bridge, BlueZ did not answer, or the OS has no BlueZ.
    Absent,
    /// The bridge, and this PC is paired with none of its entries.
    Unpaired,
    /// The bridge, paired with this PC.
    Paired,
}

/// What to say about a silence over Bluetooth, given what BlueZ lists of the bridge.
///
/// A bridge listed and not paired is the likeliest cause, and goes first: the bridge drops such a
/// PC about 10 s after it connects, which can be after this notice. A bridge listed as paired may
/// have forgotten this PC, and then drops it about a second after it connects, which the
/// transport's timing does not name, so it goes after the USB host. A scan that found nothing, or
/// a bridge's refusal of a PC it is not paired with, arrives as the transport's own reason
/// instead; this is a subscription the bridge has not served.
fn bluetooth_silence_text(bridge: Option<&str>, listing: Listing) -> String {
    let seconds = connect_wait(Link::Bluetooth).as_secs();
    let where_ = bridge.map_or_else(String::new, |name| format!(" as {name}"));
    let mut lines = vec![
        format!(
            "nothing has identified itself as a wartui device{where_} over Bluetooth after \
             {seconds}s."
        ),
        "Usually one of:".to_owned(),
    ];
    if listing == Listing::Unpaired {
        lines.push(
            "  - this PC is not paired with the device, which serves no other: pair once with \
             `wartui bluetooth pair`"
                .to_owned(),
        );
    }
    lines.push(format!(
        "  - the device is in use over USB: it answers over Bluetooth {}s after USB stops",
        wartui_proto::link::HOST_SILENCE_SECS
    ));
    if listing == Listing::Paired {
        lines.push(
            "  - the device has forgotten this PC, as after another host's `wartui bluetooth \
             forget`: pair again with `wartui bluetooth pair --fresh`"
                .to_owned(),
        );
    }
    lines.extend([
        "  - the device is starting, or out of range".to_owned(),
        "`--log-file` records what the transport tried.".to_owned(),
    ]);
    lines.join("\n")
}

/// What BlueZ lists of a bridge `bridge` could name, or of any bridge with none named: paired
/// when this PC is paired with one of them. Absent when BlueZ does not answer. The read blocks on
/// D-Bus, so it runs off the runtime.
#[cfg(target_os = "linux")]
async fn listing_here(bridge: Option<&str>) -> Listing {
    let bridge = bridge.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        wartui_desktop::bluez::devices()
            .map_or(Listing::Absent, |devices| listing_among(&devices, bridge.as_deref()))
    })
    .await
    .unwrap_or(Listing::Absent)
}

/// [`listing_here`], over the `devices` BlueZ lists. A path names no Bluetooth bridge, so it is
/// read as none named.
#[cfg(target_os = "linux")]
fn listing_among(devices: &[wartui_desktop::bluez::Device], bridge: Option<&str>) -> Listing {
    let named = bridge.map(spec).filter(|named| !matches!(named, BridgeSpec::Path(_)));
    let mut bridges = devices
        .iter()
        .filter(|device| {
            device.octets.is_some_and(|o| wartui_bridge::ble::matches_octets(named.as_ref(), o))
        })
        .peekable();
    if bridges.peek().is_none() {
        Listing::Absent
    } else if bridges.any(|device| device.paired) {
        Listing::Paired
    } else {
        Listing::Unpaired
    }
}

/// Only BlueZ is asked: elsewhere the OS pairs on the first connection.
#[cfg(not(target_os = "linux"))]
async fn listing_here(_bridge: Option<&str>) -> Listing {
    Listing::Absent
}

/// What [`silence_notice`] says of a port that opened and did not answer.
const OPENED_SILENT: &str =
    "The port opened, so a board is there, but it does not answer as a wartui device.";

/// What to say about a silence, given the CH343s attached.
///
/// The case that otherwise produces no output at all, spelled out because each cause needs
/// its own action and the symptom is identical. A failure to *open* the port is not this:
/// that arrives as [`LinkEvent::Disconnected`] carrying the transport's reason. The wedged
/// case is the hard one — the port opens, the writes succeed, and nothing comes back — and
/// a reset is the only way to tell.
///
/// Only a path can reach a node: an address and a sweep ask CH343s alone. So node
/// firmware is a cause for a path and for nothing else. An address is matched by asking each
/// CH343, so a silence there may be no CH343 answering with it, and the transport's reason
/// says which.
fn silence_notice(bridge: Option<&str>, bridges: &[PortCandidate], within: Duration) -> String {
    let seconds = within.as_secs();
    let named = bridge.map(spec);
    let by_path = matches!(named, Some(BridgeSpec::Path(_)));
    if bridges.is_empty() && !by_path {
        // Nothing to open, so nothing to reset: `wartui reset` would refuse too.
        return [
            "no USB serial port that could be the device is plugged in, so nothing was opened."
                .to_owned(),
            "`wartui ports` lists what is attached, each board with its address.".to_owned(),
            NO_FIRMWARE_P4.to_owned(),
        ]
        .join("\n");
    }
    let (where_, wartui_reset, opened) = match (bridge, &named) {
        (Some(name), Some(BridgeSpec::Path(path))) => {
            (format!("on {path}"), format!("wartui reset --device {name}"), OPENED_SILENT)
        }
        (Some(name), _) => (
            format!("as {name}"),
            format!("wartui reset --device {name}"),
            "Each USB serial port that could be the device was asked, and none answered with that \
             address.",
        ),
        (None, _) => {
            ("on the board that was detected".to_owned(), "wartui reset".to_owned(), OPENED_SILENT)
        }
    };
    // Assembled a line at a time: a continued literal puts the source's own
    // indentation inside the string.
    let mut lines = vec![
        format!("nothing has identified itself as a wartui device {where_} after {seconds}s."),
        opened.to_owned(),
        "Usually one of:".to_owned(),
    ];
    if by_path {
        lines.push("  - it is running node firmware rather than device firmware".to_owned());
    }
    lines.extend([
        format!("  - the device is wedged, which a reboot clears: {wartui_reset}"),
        // Reachable with the port open: the exclusive open is refused only by a holder that
        // took `TIOCEXCL` or `flock`. One that took neither, such as `cat`, keeps reading from it.
        "  - another program is holding the port".to_owned(),
        "`wartui ports` lists what is attached; `--log-file` records what the transport tried."
            .to_owned(),
        // The fallback rather than the first suggestion: a bridge that has stopped
        // answering may still read, and reboots on being asked.
        "If that goes unanswered too, power-cycle it.".to_owned(),
    ]);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use wartui_bridge::ports::{CH343_PID, CH343_VID, PortCandidate, candidate};

    use wartui_bridge::{DisconnectCause, LinkEvent};

    use super::{
        BridgeInfo, BridgeSpec, CONNECT_NOTICE_AFTER, Command, Link, Listing,
        bluetooth_silence_text, connect_wait, describe, error_line, error_text, last_reset_line,
        link_for, no_boards_notice, parse, silence_notice, spec,
    };
    use wartui_proto::link::LoopPhase;
    use wartui_proto::reset::ResetCause;

    /// A P4 bridge's CH343 as the OS lists it.
    fn p4_bridge(device: &str) -> PortCandidate {
        candidate(device, Some(CH343_VID), Some(CH343_PID), Some("AAAAAAAAAA"))
    }

    #[test]
    fn describe_prints_link_down_when_link_goes_down() {
        let down = LinkEvent::Disconnected {
            reason: "could not open".to_owned(),
            cause: DisconnectCause::Other,
        };
        assert_eq!(describe(&down).as_deref(), Some("link down: could not open"));
    }

    #[test]
    fn describe_prints_notice_alone_when_transport_awaits_pairing() {
        let notice = "pairing: click Connect if macOS shows a dialog for 44:C0";
        let pairing = LinkEvent::Disconnected {
            reason: notice.to_owned(),
            cause: DisconnectCause::AwaitingPairing,
        };
        assert_eq!(describe(&pairing).as_deref(), Some(notice));
    }

    #[test]
    fn describe_prints_notice_alone_when_subscription_is_through() {
        let notice = "waiting for 44:C0 to answer";
        let through = LinkEvent::Disconnected {
            reason: notice.to_owned(),
            cause: DisconnectCause::AwaitingReady,
        };
        assert_eq!(describe(&through).as_deref(), Some(notice));
    }

    #[test]
    fn cli_parser_rejects_global_device_flag_when_placed_before_subcommand() {
        let error = parse(["wartui", "--device", "/dev/ttyACM2", "status"]).err().unwrap();
        let message = error.to_string();
        assert!(message.contains("wartui status --device"), "{message}");
    }

    #[test]
    fn cli_parser_rejects_run_specific_flags_when_passed_to_subcommand() {
        let error =
            parse(["wartui", "--sim", "3", "export", "--out", "tonight.csv"]).err().unwrap();
        let message = error.to_string();
        assert!(message.contains("'export' does not take it"), "{message}");
    }

    #[test]
    fn cli_parser_passes_device_argument_when_placed_after_subcommand() {
        let cli = parse(["wartui", "status", "--device", "/dev/ttyACM2"]).unwrap();
        let Some(Command::Status(args)) = cli.command else { panic!("not status") };
        assert_eq!(args.bridge.as_deref(), Some("/dev/ttyACM2"));
    }

    #[test]
    fn cli_parser_accepts_mac_address_as_device_spec_when_parsing_args() {
        let cli = parse(["wartui", "status", "--device", "02:00:5E:10:44:C0"]).unwrap();
        let Some(Command::Status(args)) = cli.command else { panic!("not status") };
        assert!(matches!(spec(args.bridge.as_deref().expect("a device")), BridgeSpec::Mac(_)));
    }

    #[test]
    fn cli_parser_defaults_to_run_command_when_subcommand_is_omitted() {
        let cli = parse(["wartui", "--device", "/dev/ttyACM2"]).unwrap();
        assert!(cli.command.is_none());
        assert_eq!(cli.run.bridge.as_deref(), Some("/dev/ttyACM2"));
    }

    #[test]
    fn cli_parser_rejects_removed_flags_when_given_before_or_after_subcommand() {
        // The device holds the pool, set with `wartui channels` or the settings modal; the store
        // commits at its built-in interval.
        for flag in [["--pool", "eu"], ["--commit-interval", "500"]] {
            for args in [
                ["wartui", flag[0], flag[1]].as_slice(),
                ["wartui", "run", flag[0], flag[1]].as_slice(),
            ] {
                assert!(parse(args).is_err(), "{args:?} should be refused");
            }
        }
    }

    #[test]
    fn cli_parser_rejects_sim_node_count_when_over_max_nodes() {
        let max = wartui_proto::plan::MAX_NODES.to_string();
        let over = (wartui_proto::plan::MAX_NODES + 1).to_string();
        for command in [None, Some("run"), Some("sniff"), Some("status"), Some("update-nodes")] {
            let args: Vec<&str> =
                ["wartui"].into_iter().chain(command).chain(["--sim", &over]).collect();
            assert!(parse(args.as_slice()).is_err(), "{args:?} should be refused");
        }
        assert!(parse(["wartui", "--sim", max.as_str()]).is_ok());
    }

    #[test]
    fn cli_parser_accepts_log_file_flag_when_placed_before_or_after_subcommand() {
        for args in [
            ["wartui", "--log-file", "w.log", "status", "--device", "/dev/x"],
            ["wartui", "status", "--log-file", "w.log", "--device", "/dev/x"],
        ] {
            let cli = parse(args).unwrap();
            assert_eq!(cli.log_file.as_deref(), Some(std::path::Path::new("w.log")));
        }
    }

    #[test]
    fn cli_parser_accepts_config_flag_when_passed_to_run() {
        let cli = parse(["wartui", "--config", "w.toml"]).unwrap();
        assert!(cli.command.is_none());
        assert_eq!(cli.run.config.as_deref(), Some(std::path::Path::new("w.toml")));

        let cli = parse(["wartui", "run", "--config", "w.toml"]).unwrap();
        let Some(Command::Run(args)) = cli.command else { panic!("not run") };
        assert_eq!(args.config.as_deref(), Some(std::path::Path::new("w.toml")));
    }

    #[test]
    fn cli_parser_keeps_deaf_nodes_when_run_is_given_keep_deaf() {
        let cli = parse(["wartui", "run", "--keep-deaf"]).unwrap();
        let Some(Command::Run(args)) = cli.command else { panic!("not run") };
        assert!(args.keep_deaf);
        assert!(parse(["wartui", "--keep-deaf"]).unwrap().run.keep_deaf);
        // Omitted, the run recalibrates a deaf node once.
        assert!(!parse(["wartui"]).unwrap().run.keep_deaf);
    }

    #[test]
    fn cli_parser_accepts_scan_type_when_given_to_run_bare_or_simulated() {
        use crate::run::ScanType;

        let cli = parse(["wartui", "--scan", "wifi-bt"]).unwrap();
        assert!(cli.command.is_none());
        assert_eq!(cli.run.scan, Some(ScanType::WifiBt));

        let cli = parse(["wartui", "run", "--scan", "wifi"]).unwrap();
        let Some(Command::Run(args)) = cli.command else { panic!("not run") };
        assert_eq!(args.scan, Some(ScanType::Wifi));

        let cli = parse(["wartui", "--sim", "3", "--scan", "wifi"]).unwrap();
        assert_eq!(cli.run.scan, Some(ScanType::Wifi));

        // Omitted, the run asks in its pop-up.
        assert_eq!(parse(["wartui"]).unwrap().run.scan, None);
    }

    #[test]
    fn cli_parser_refuses_scan_type_when_unknown_missing_or_given_to_another_command() {
        for args in [
            ["wartui", "--scan", "bluetooth"].as_slice(),
            &["wartui", "run", "--scan", "bt"],
            &["wartui", "--scan"],
            &["wartui", "run", "--scan"],
            &["wartui", "scan", "start", "--scan", "wifi"],
            &["wartui", "status", "--scan", "wifi"],
            &["wartui", "--scan", "wifi", "status"],
        ] {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn cli_parser_accepts_config_flag_when_passed_after_bridge_reading_subcommand() {
        for command in ["status", "sniff", "reset", "update-nodes"] {
            assert!(parse(["wartui", command, "--config", "w.toml"]).is_ok(), "{command}");
        }
        assert!(parse(["wartui", "update-device", "--config", "w.toml"]).is_ok());
    }

    #[test]
    fn cli_parser_accepts_power_cycle_when_given_slot_bridge_and_config() {
        let args = ["wartui", "power-cycle", "--slot", "N3", "--device", "44:C0", "--config", "w"];
        assert!(matches!(parse(args).unwrap().command, Some(Command::PowerCycle(_))));
        // Which node is the whole question, so there is no default.
        assert!(parse(["wartui", "power-cycle"]).is_err());
    }

    #[test]
    fn cli_parser_accepts_gps_cold_start_when_given_dump_bridge_and_config() {
        let args = ["wartui", "gps-cold-start", "--dump", "--device", "44:C0", "--config", "w"];
        assert!(matches!(parse(args).unwrap().command, Some(Command::GpsColdStart(_))));
        assert!(matches!(
            parse(["wartui", "gps-cold-start"]).unwrap().command,
            Some(Command::GpsColdStart(_))
        ));
    }

    #[test]
    fn cli_parser_refuses_bluetooth_when_given_a_slot() {
        // The device picks the node that scans Bluetooth; `scan start --bluetooth` asks for it.
        // `bluetooth` pairs this PC with the device, and names no node.
        assert!(parse(["wartui", "bluetooth", "N3"]).is_err());
        assert!(parse(["wartui", "bluetooth"]).is_err(), "an action is required");
    }

    #[test]
    fn cli_parser_accepts_bluetooth_pair_and_forget_when_given_their_flags() {
        for args in [
            ["wartui", "bluetooth", "pair"].as_slice(),
            &["wartui", "bluetooth", "pair", "--device", "44:C0", "--config", "w.toml"],
            &["wartui", "bluetooth", "forget"],
            &["wartui", "bluetooth", "forget", "--device", "44:C0", "--link", "bluetooth"],
            &["wartui", "bluetooth", "forget", "--link", "usb", "--config", "w.toml"],
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::Bluetooth(_))), "{args:?}");
        }
    }

    #[test]
    fn cli_parser_accepts_bluetooth_wardrive_esp_when_given_on_off_or_nothing() {
        for args in [
            ["wartui", "bluetooth", "wardrive-esp"].as_slice(),
            &["wartui", "bluetooth", "wardrive-esp", "on"],
            &["wartui", "bluetooth", "wardrive-esp", "off", "--device", "44:C0", "--link", "usb"],
            &["wartui", "bluetooth", "wardrive-esp", "--config", "w.toml"],
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::Bluetooth(_))), "{args:?}");
        }
    }

    #[test]
    fn cli_parser_refuses_bluetooth_wardrive_esp_when_given_another_word() {
        for args in [
            ["wartui", "bluetooth", "wardrive-esp", "yes"].as_slice(),
            &["wartui", "bluetooth", "wardrive-esp", "true"],
            &["wartui", "bluetooth", "wardrive-esp", "on", "off"],
        ] {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn cli_parser_accepts_fresh_only_when_passed_to_bluetooth_pair() {
        let fresh = ["wartui", "bluetooth", "pair", "--fresh", "--device", "44:C0"];
        assert!(matches!(parse(fresh).map(|cli| cli.command), Ok(Some(Command::Bluetooth(_)))));
        assert!(parse(["wartui", "bluetooth", "forget", "--fresh"]).is_err());
    }

    #[test]
    fn cli_parser_refuses_link_when_passed_to_bluetooth_pair() {
        // Pairing opens the window over USB and pairs over Bluetooth; no link is chosen.
        assert!(parse(["wartui", "bluetooth", "pair", "--link", "usb"]).is_err());
    }

    #[test]
    fn cli_parser_accepts_scan_when_given_an_action_or_none() {
        for args in [
            ["wartui", "scan"].as_slice(),
            &["wartui", "scan", "--device", "44:C0", "--config", "w.toml"],
            &["wartui", "scan", "start"],
            &["wartui", "scan", "start", "--bluetooth", "--device", "44:C0"],
            &["wartui", "scan", "stop", "--config", "w.toml"],
            &["wartui", "scan", "stop", "--sim"],
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::Scan(_))), "{args:?}");
        }
    }

    #[test]
    fn cli_parser_refuses_scan_when_given_unknown_action_or_bluetooth_on_stop() {
        // Wi-Fi is the scan; Bluetooth is added to it, never started alone.
        for args in [
            ["wartui", "scan", "bluetooth"].as_slice(),
            &["wartui", "scan", "wifi"],
            &["wartui", "scan", "stop", "--bluetooth"],
            &["wartui", "scan", "--bluetooth"],
            &["wartui", "scan", "--device", "44:C0", "start"],
        ] {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn cli_parser_accepts_sd_when_given_format_or_nothing() {
        for args in [
            ["wartui", "sd"].as_slice(),
            &["wartui", "sd", "--device", "44:C0", "--config", "w.toml"],
            &["wartui", "sd", "format"],
            &["wartui", "sd", "format", "--link", "usb", "--log-file", "w.log"],
            &["wartui", "sd", "format", "--sim"],
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::Sd(_))), "{args:?}");
        }
    }

    #[test]
    fn cli_parser_accepts_sd_log_when_given_on_off_or_nothing() {
        for args in [
            ["wartui", "sd", "log"].as_slice(),
            &["wartui", "sd", "log", "on"],
            &["wartui", "sd", "log", "off"],
            &["wartui", "sd", "log", "off", "--device", "44:C0", "--link", "usb"],
            &["wartui", "sd", "log", "on", "--sim"],
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::Sd(_))), "{args:?}");
        }
    }

    #[test]
    fn cli_parser_refuses_sd_log_when_given_another_word() {
        for args in [
            ["wartui", "sd", "log", "maybe"].as_slice(),
            &["wartui", "sd", "log", "true"],
            &["wartui", "sd", "log", "on", "off"],
        ] {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn cli_parser_accepts_sd_speed_when_given_8_20_or_nothing() {
        for args in [
            ["wartui", "sd", "speed"].as_slice(),
            &["wartui", "sd", "speed", "8"],
            &["wartui", "sd", "speed", "20"],
            &["wartui", "sd", "speed", "20", "--device", "44:C0", "--link", "usb"],
            &["wartui", "sd", "speed", "8", "--sim"],
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::Sd(_))), "{args:?}");
        }
    }

    #[test]
    fn cli_parser_refuses_sd_speed_when_given_another_value() {
        for args in [
            ["wartui", "sd", "speed", "40"].as_slice(),
            &["wartui", "sd", "speed", "20mhz"],
            &["wartui", "sd", "speed", "8", "20"],
        ] {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn cli_parser_accepts_sd_files_when_given_list_pull_or_delete() {
        for args in [
            ["wartui", "sd", "files"].as_slice(),
            &["wartui", "sd", "files", "--sim"],
            &["wartui", "sd", "files", "--device", "44:C0", "--link", "bluetooth"],
            &["wartui", "sd", "files", "pull", "7"],
            &["wartui", "sd", "files", "pull", "7", "00000008.BIN", "LOG/00000009.BIN"],
            &["wartui", "sd", "files", "pull", "--all", "--to", "logs", "--force"],
            &["wartui", "sd", "files", "pull", "--all", "--sim"],
            &["wartui", "sd", "files", "delete", "7", "8"],
            &["wartui", "sd", "files", "delete", "--all", "--device", "44:C0"],
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::Sd(_))), "{args:?}");
        }
    }

    #[test]
    fn cli_parser_refuses_sd_files_when_given_no_file_both_or_a_bad_name() {
        for args in [
            ["wartui", "sd", "files", "pull"].as_slice(),
            &["wartui", "sd", "files", "delete"],
            &["wartui", "sd", "files", "pull", "7", "--all"],
            &["wartui", "sd", "files", "delete", "seven"],
            &["wartui", "sd", "files", "delete", "--all", "--force"],
            &["wartui", "sd", "files", "pull", "00000007.TXT"],
        ] {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn cli_parser_accepts_sd_log_file_when_given_paths_and_verbose() {
        for args in [
            ["wartui", "sd-log", "LOG/00000007.BIN"].as_slice(),
            &["wartui", "sd-log", "LOG/00000007.BIN", "LOG/00000008.BIN"],
            &["wartui", "sd-log", "/Volumes/WARTUI/LOG", "--verbose"],
            &["wartui", "--log-file", "w.log", "sd-log", "LOG"],
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::SdLog(_))), "{args:?}");
        }
    }

    #[test]
    fn cli_parser_refuses_sd_log_file_when_given_no_path_or_a_bridge() {
        for args in [
            ["wartui", "sd-log"].as_slice(),
            &["wartui", "sd-log", "--verbose"],
            &["wartui", "sd-log", "LOG", "--device", "44:C0"],
        ] {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn cli_parser_refuses_sd_when_given_unknown_action_or_flag_before_it() {
        for args in [
            ["wartui", "sd", "erase"].as_slice(),
            &["wartui", "sd", "--device", "44:C0", "format"],
            &["wartui", "sd", "format", "--yes"],
        ] {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn cli_parser_accepts_fan_when_given_duty_bridge_and_config_or_nothing() {
        let args = ["wartui", "fan", "40", "--device", "44:C0", "--config", "w"];
        assert!(matches!(parse(args).unwrap().command, Some(Command::Fan(_))));
        assert!(matches!(parse(["wartui", "fan"]).unwrap().command, Some(Command::Fan(_))));
    }

    #[test]
    fn cli_parser_rejects_fan_duty_when_over_100() {
        assert!(parse(["wartui", "fan", "101"]).is_err());
        assert!(parse(["wartui", "fan", "100"]).is_ok());
    }

    #[test]
    fn cli_parser_rejects_device_and_config_flags_when_passed_to_flash_nodes() {
        // It knows the device by its USB IDs, so it has no use for either.
        for flag in [["--device", "/dev/x"], ["--config", "w.toml"]] {
            let args = ["wartui", "flash-nodes", flag[0], flag[1]];
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn cli_parser_rejects_config_flag_when_placed_before_other_subcommand() {
        // `run`'s flags are refused ahead of another subcommand, same as `--device` above.
        let error = parse(["wartui", "--config", "w.toml", "status"]).err().unwrap();
        let advice = "put it after the subcommand: wartui status --config";
        assert!(error.to_string().contains(advice), "{error}");

        let error = parse(["wartui", "--config", "w.toml", "ports"]).err().unwrap();
        assert!(error.to_string().contains("'ports' does not take it"), "{error}");
        // After it: `ports` has no `--config` of its own, so clap refuses an unknown argument.
        assert!(parse(["wartui", "ports", "--config", "w.toml"]).is_err());
    }

    #[test]
    fn cli_parser_accepts_flash_nodes_when_given_image_and_dry_run() {
        let cli = parse(["wartui", "flash-nodes", "--image", "fw.bin", "--dry-run"]).unwrap();
        let Some(Command::FlashFleet(args)) = cli.command else { panic!("not flash-nodes") };
        assert_eq!(args.image.as_deref(), Some(std::path::Path::new("fw.bin")));
        assert!(args.dry_run);
        assert_eq!(args.jobs, 4);
    }

    #[test]
    fn cli_parser_refuses_flash_nodes_when_given_features() {
        // The node firmware builds for one chip and has no features to choose.
        assert!(parse(["wartui", "flash-nodes", "--features", "esp32c5"]).is_err());
    }

    #[test]
    fn cli_parser_accepts_update_device_when_given_image_and_dry_run() {
        let cli = parse(["wartui", "update-device", "--image", "fw.bin", "--dry-run"]).unwrap();
        let Some(Command::FlashBridge(args)) = cli.command else { panic!("not update-device") };
        assert_eq!(args.image.as_deref(), Some(std::path::Path::new("fw.bin")));
        assert!(args.dry_run);
        assert_eq!(args.bridge, None);
    }

    #[test]
    fn cli_parser_accepts_update_device_when_given_device() {
        let cli = parse(["wartui", "update-device", "--device", "71:F4"]).unwrap();
        let Some(Command::FlashBridge(args)) = cli.command else { panic!("not update-device") };
        assert_eq!(args.bridge.as_deref(), Some("71:F4"));
    }

    #[test]
    fn cli_parser_accepts_update_device_when_given_yes() {
        for given in [&["--yes"][..], &["-y"], &[]] {
            let cli = parse([&["wartui", "update-device"][..], given].concat()).unwrap();
            let Some(Command::FlashBridge(args)) = cli.command else { panic!("not update-device") };
            assert_eq!(args.yes, !given.is_empty());
            assert!(!args.first_flash, "a setup is agreed to by --first-flash alone");
        }
    }

    #[test]
    fn cli_parser_accepts_update_device_when_given_force() {
        for given in [&["--force"][..], &[]] {
            let cli = parse([&["wartui", "update-device"][..], given].concat()).unwrap();
            let Some(Command::FlashBridge(args)) = cli.command else { panic!("not update-device") };
            assert_eq!(args.force, !given.is_empty());
            assert!(!args.yes, "the question is answered by --yes alone");
        }
    }

    #[test]
    fn cli_parser_accepts_update_device_when_given_first_flash_and_loader() {
        let cli = parse([
            "wartui",
            "update-device",
            "--device",
            "/dev/ttyACM0",
            "--first-flash",
            "--loader",
            "l.bin",
        ])
        .unwrap();
        let Some(Command::FlashBridge(args)) = cli.command else { panic!("not update-device") };
        assert!(args.first_flash);
        assert_eq!(args.loader.as_deref(), Some(std::path::Path::new("l.bin")));
        assert_eq!(args.bridge.as_deref(), Some("/dev/ttyACM0"));
    }

    #[test]
    fn cli_parser_refuses_update_device_when_given_features() {
        // The device firmware has no features to select.
        assert!(parse(["wartui", "update-device", "--features", "gps"]).is_err());
    }

    #[test]
    fn cli_parser_accepts_link_when_passed_to_a_command_that_opens_a_bridge() {
        for command in [
            ["wartui", "run"].as_slice(),
            &["wartui", "status"],
            &["wartui", "sniff"],
            &["wartui", "reset"],
            &["wartui", "power-cycle", "--slot", "N3"],
            &["wartui", "fan"],
            &["wartui", "channels"],
            &["wartui", "scan"],
            &["wartui", "scan", "start", "--bluetooth"],
            &["wartui", "scan", "stop"],
        ] {
            for link in ["usb", "bluetooth"] {
                let args: Vec<&str> = command.iter().copied().chain(["--link", link]).collect();
                assert!(parse(args.as_slice()).is_ok(), "{args:?}");
            }
        }
        assert!(parse(["wartui", "--link", "bluetooth"]).is_ok(), "a bare run");
    }

    #[test]
    fn cli_parser_refuses_link_when_passed_with_sim() {
        for command in [
            ["wartui"].as_slice(),
            &["wartui", "run"],
            &["wartui", "status"],
            &["wartui", "sniff"],
            &["wartui", "scan"],
            &["wartui", "scan", "start"],
            &["wartui", "scan", "stop"],
            &["wartui", "update-nodes"],
        ] {
            for flags in
                [["--link", "bluetooth", "--sim"].as_slice(), &["--sim", "2", "--link", "usb"]]
            {
                let args: Vec<&str> = command.iter().chain(flags).copied().collect();
                let Err(error) = parse(args.as_slice()) else { panic!("{args:?} parsed") };
                assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict, "{args:?}");
            }
        }
    }

    #[test]
    fn cli_parser_takes_link_when_passed_to_an_update() {
        for (args, link) in [
            (["wartui", "update-device", "--link", "bluetooth"].as_slice(), Link::Bluetooth),
            (&["wartui", "update-device", "--device", "44:C0", "--link", "usb"], Link::Usb),
            (&["wartui", "update-device", "--link=bluetooth", "--dry-run"], Link::Bluetooth),
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            let Some(Command::FlashBridge(args)) = cli.command else { panic!("not update-device") };
            assert_eq!(args.link, Some(link));
        }
        for args in [
            ["wartui", "update-nodes", "--link", "bluetooth"].as_slice(),
            &["wartui", "--log-file", "w.log", "update-nodes", "--node", "N3", "--link", "usb"],
        ] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::Ota(_))), "{args:?}");
        }
        // Before the subcommand it is `run`'s, and refused there as any other.
        let error = parse(["wartui", "--link", "bluetooth", "update-device"]).err().unwrap();
        assert!(error.to_string().contains("wartui update-device --link"), "{error}");
    }

    #[test]
    fn cli_parser_accepts_updates_when_given_update_device_update_nodes_or_flash_nodes() {
        let cli = parse(["wartui", "update-device"]).unwrap();
        assert!(matches!(cli.command, Some(Command::FlashBridge(_))));
        let cli = parse(["wartui", "update-nodes"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Ota(_))));
        let cli = parse(["wartui", "flash-nodes"]).unwrap();
        assert!(matches!(cli.command, Some(Command::FlashFleet(_))));
    }

    #[test]
    fn cli_parser_refuses_command_when_given_flash_bridge_ota_or_flash_fleet() {
        for command in ["flash-bridge", "ota", "flash-fleet"] {
            let Err(error) = parse(["wartui", command]) else { panic!("{command} parsed") };
            assert_eq!(error.kind(), clap::error::ErrorKind::InvalidSubcommand, "{command}");
        }
    }

    #[test]
    fn cli_parser_takes_channels_when_given_with_or_without_a_pool() {
        for args in [["wartui", "channels"].as_slice(), &["wartui", "channels", "us"]] {
            let cli = parse(args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(matches!(cli.command, Some(Command::Channels(_))), "{args:?}");
        }
        for args in [["wartui", "pool"].as_slice(), &["wartui", "pool", "us"]] {
            let Err(error) = parse(args) else { panic!("{args:?} parsed") };
            assert_eq!(error.kind(), clap::error::ErrorKind::InvalidSubcommand, "{args:?}");
        }
    }

    #[test]
    fn cli_parser_accepts_device_flag_when_given_to_any_command_that_opens_a_device() {
        for command in [
            ["wartui"].as_slice(),
            &["wartui", "run"],
            &["wartui", "status"],
            &["wartui", "sniff"],
            &["wartui", "reset"],
            &["wartui", "power-cycle", "--slot", "N3"],
            &["wartui", "fan"],
            &["wartui", "channels"],
            &["wartui", "scan"],
            &["wartui", "sd"],
            &["wartui", "bluetooth", "pair"],
            &["wartui", "bluetooth", "forget"],
            &["wartui", "bluetooth", "wardrive-esp"],
            &["wartui", "gps-cold-start"],
            &["wartui", "update-device"],
            &["wartui", "update-nodes"],
        ] {
            let args: Vec<&str> = command.iter().copied().chain(["--device", "44:C0"]).collect();
            assert!(parse(args.as_slice()).is_ok(), "{args:?}");
        }
    }

    #[test]
    fn cli_parser_refuses_bridge_flag_when_given_to_any_command() {
        for command in [
            ["wartui"].as_slice(),
            &["wartui", "run"],
            &["wartui", "status"],
            &["wartui", "reset"],
            &["wartui", "bluetooth", "pair"],
            &["wartui", "update-device"],
            &["wartui", "update-nodes"],
        ] {
            let args: Vec<&str> = command.iter().copied().chain(["--bridge", "44:C0"]).collect();
            let Err(error) = parse(args.as_slice()) else { panic!("{args:?} parsed") };
            assert_eq!(error.kind(), clap::error::ErrorKind::UnknownArgument, "{args:?}");
        }
    }

    #[test]
    fn cli_parser_refuses_link_when_value_or_command_does_not_take_it() {
        for args in [
            ["wartui", "status", "--link", "wifi"].as_slice(),
            &["wartui", "status", "--link", "bluetooth", "--sim"],
            &["wartui", "ports", "--link", "bluetooth"],
            &["wartui", "--link", "bluetooth", "status"],
        ] {
            assert!(parse(args).is_err(), "{args:?} should be refused");
        }
    }

    #[test]
    fn link_choice_takes_flag_then_path_then_config_when_resolving() {
        let bt = Some(Link::Bluetooth);
        assert_eq!(link_for(bt, None, None).unwrap(), Link::Bluetooth);
        assert_eq!(link_for(Some(Link::Usb), Some("44:C0"), bt).unwrap(), Link::Usb);
        assert_eq!(link_for(None, Some("/dev/ttyACM0"), bt).unwrap(), Link::Usb, "a path is USB");
        assert_eq!(link_for(None, Some("44:C0"), bt).unwrap(), Link::Bluetooth);
        assert_eq!(link_for(None, None, None).unwrap(), Link::Usb);
    }

    #[test]
    fn link_choice_follows_file_when_no_flag_is_given() {
        // An update resolves its link as every other command does.
        assert_eq!(link_for(None, None, Some(Link::Bluetooth)).unwrap(), Link::Bluetooth);
        assert_eq!(link_for(None, None, Some(Link::Usb)).unwrap(), Link::Usb);
    }

    #[test]
    fn link_choice_ignores_pager_device_when_the_pager_captures_with_none() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wartui.toml");
        std::fs::write(&file, "[device]\nlink = \"bluetooth\"\n[pager]\ndevice = false\n").unwrap();
        let saved = crate::config::load(Some(&file)).expect("a valid file");
        assert_eq!(link_for(None, None, saved.bridge.link).unwrap(), Link::Bluetooth);
    }

    #[test]
    fn link_choice_refuses_bluetooth_when_bridge_is_a_path() {
        let error = link_for(Some(Link::Bluetooth), Some("/dev/ttyACM0"), None).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("--device XX:YY"), "{message}");
        assert!(message.contains("--link bluetooth"), "{message}");
    }

    #[test]
    fn cli_diagnostics_names_usb_holder_when_bluetooth_bridge_is_silent() {
        let notice = bluetooth_silence_text(Some("44:C0"), Listing::Absent);
        let seconds = connect_wait(Link::Bluetooth).as_secs();
        let after = format!("as 44:C0 over Bluetooth after {seconds}s");
        assert!(notice.contains(&after), "{notice}");
        assert!(notice.contains("the device is in use over USB"), "{notice}");
        // Nothing about ports: none was opened.
        assert!(!notice.contains("DATA port"), "{notice}");
        assert!(!notice.contains("not paired"), "{notice}");
        assert!(!notice.contains("forgotten"), "{notice}");
    }

    #[test]
    fn cli_diagnostics_names_pairing_first_when_pc_is_not_paired_with_silent_bridge() {
        let notice = bluetooth_silence_text(None, Listing::Unpaired);
        let lines: Vec<&str> = notice.lines().collect();
        assert!(lines[2].contains("not paired") && lines[2].contains("wartui bluetooth pair"));
        assert!(lines[3].contains("the device is in use over USB"), "{notice}");
        assert!(!notice.contains("forgotten"), "{notice}");
    }

    #[test]
    fn cli_diagnostics_names_forgotten_pairing_when_pc_is_paired_with_silent_bridge() {
        let notice = bluetooth_silence_text(None, Listing::Paired);
        let lines: Vec<&str> = notice.lines().collect();
        assert!(lines[2].contains("the device is in use over USB"), "{notice}");
        assert!(lines[3].contains("the device has forgotten this PC"), "{notice}");
        assert!(lines[3].contains("`wartui bluetooth pair --fresh`"), "{notice}");
        assert!(!notice.contains("not paired"), "{notice}");
    }

    /// A device BlueZ lists, advertising `octets`.
    #[cfg(target_os = "linux")]
    fn listed(octets: Option<[u8; 2]>, paired: bool) -> wartui_desktop::bluez::Device {
        wartui_desktop::bluez::Device {
            path: "/org/bluez/hci0/dev_02_00_5E_10_44_C0".to_owned(),
            adapter: "/org/bluez/hci0".to_owned(),
            address: "02:00:5E:10:44:C0".to_owned(),
            name: Some("wartui 44:C0".to_owned()),
            octets,
            paired,
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cli_diagnostics_reads_bridge_as_unpaired_when_named_by_one_octet_or_a_path() {
        let devices = [listed(Some([0x44, 0xC0]), false)];
        let listing = |bridge| super::listing_among(&devices, Some(bridge));
        assert_eq!(listing("C0"), Listing::Unpaired, "one octet names it");
        assert_eq!(listing("44:C0"), Listing::Unpaired);
        assert_eq!(listing("/dev/ttyACM0"), Listing::Unpaired, "a path names none");
        assert_eq!(listing("C1"), Listing::Absent);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cli_diagnostics_reads_bridge_as_paired_when_any_entry_for_it_is_paired() {
        let devices = [listed(Some([0x44, 0xC0]), false), listed(Some([0x44, 0xC0]), true)];
        assert_eq!(super::listing_among(&devices, Some("C0")), Listing::Paired);
        assert_eq!(super::listing_among(&devices[1..], None), Listing::Paired);
        assert_eq!(super::listing_among(&[], None), Listing::Absent);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cli_diagnostics_reads_bridge_as_absent_when_listed_device_holds_no_id() {
        // The name is a label: a device BlueZ holds no service data for is matched by nothing.
        let devices = [listed(None, true)];
        assert_eq!(super::listing_among(&devices, None), Listing::Absent);
        assert_eq!(super::listing_among(&devices, Some("44:C0")), Listing::Absent);
    }

    #[test]
    fn cli_diagnostics_points_at_first_flash_and_path_when_no_board_is_attached() {
        let notice = no_boards_notice();
        assert!(notice.contains("no wartui device, node or USB serial port"), "{notice}");
        assert!(notice.contains(wartui_bridge::RECOVERY_ADDRESS), "{notice}");
        assert!(notice.contains("--device PATH"), "{notice}");
    }

    #[test]
    fn cli_diagnostics_formats_named_bridge_notice_when_bridge_is_specified() {
        let notice = silence_notice(Some("/dev/cu.usbmodem2101"), &[], CONNECT_NOTICE_AFTER);
        assert!(notice.contains("on /dev/cu.usbmodem2101 after 5s"), "{notice}");
        // The remedy has to be runnable as printed, which means carrying the
        // same board through rather than leaving the reader to fill it in.
        assert!(notice.contains("wartui reset --device /dev/cu.usbmodem2101"), "{notice}");
    }

    #[test]
    fn cli_diagnostics_names_wedge_and_holder_when_detected_p4_bridge_is_silent() {
        let notice = silence_notice(None, &[p4_bridge("/dev/ttyACM0")], CONNECT_NOTICE_AFTER);
        assert!(notice.contains("on the board that was detected"), "{notice}");
        assert!(notice.contains("The port opened"), "{notice}");
        assert!(notice.contains("wedged, which a reboot clears: wartui reset"), "{notice}");
        assert!(notice.contains("another program"), "{notice}");
        assert!(notice.contains("power-cycle"), "{notice}");
        // A sweep opens only CH343s.
        assert!(!notice.contains("node firmware"), "{notice}");
        // No dangling `--device` with nothing after it.
        assert!(!notice.contains("--device"), "{notice}");
    }

    #[test]
    fn cli_diagnostics_says_nothing_opened_when_no_usb_serial_port_is_plugged_in() {
        let notice = silence_notice(None, &[], CONNECT_NOTICE_AFTER);
        assert!(
            notice.contains("could be the device is plugged in, so nothing was opened"),
            "{notice}"
        );
        assert!(notice.contains("wartui ports"), "{notice}");
        assert!(notice.contains(wartui_bridge::RECOVERY_ADDRESS), "{notice}");
        // There is no port for any of these to be about.
        for wrong in ["wartui reset", "The port opened", "power-cycle"] {
            assert!(!notice.contains(wrong), "{wrong}: {notice}");
        }
    }

    #[test]
    fn cli_diagnostics_omits_node_firmware_when_address_names_silent_p4_bridge() {
        let notice =
            silence_notice(Some("44:C0"), &[p4_bridge("/dev/ttyACM0")], CONNECT_NOTICE_AFTER);
        assert!(notice.contains("as 44:C0 after 5s"), "{notice}");
        assert!(notice.contains("none answered with that address"), "{notice}");
        assert!(notice.contains("wartui reset --device 44:C0"), "{notice}");
        assert!(!notice.contains("node firmware"), "{notice}");
    }

    #[test]
    fn cli_diagnostics_says_nothing_opened_when_address_is_named_and_no_port_is_plugged_in() {
        let notice = silence_notice(Some("A1:B0"), &[], CONNECT_NOTICE_AFTER);
        assert!(
            notice.contains("could be the device is plugged in, so nothing was opened"),
            "{notice}"
        );
        assert!(!notice.contains("wartui reset"), "{notice}");
    }

    #[test]
    fn last_reset_line_says_what_ran_last_when_phase_is_only_a_hint() {
        let line = |last_phase| {
            last_reset_line(&BridgeInfo {
                mac: [0; 6],
                fw_version: String::new(),
                reset_cause: ResetCause::PowerOn,
                last_phase,
                uptime_ms: 0,
                node_board: wartui_proto::bus::NodeBoard::NoCarrier,
                radio: None,
                image: None,
                version: wartui_proto::link::BRIDGE_VERSION,
                trial: wartui_proto::link::Trial::Settled,
            })
        };
        for (phase, said) in [
            (LoopPhase::Command, "it last ran a host command"),
            (LoopPhase::DrainLink, "it last read host commands"),
            (LoopPhase::Pump, "it last wrote to the host"),
            (LoopPhase::RadioLink, "it last ran its radio link"),
            (LoopPhase::Boot, "it had not finished starting"),
        ] {
            assert_eq!(line(phase), format!("last reset  powered on; {said}"));
        }
        assert_eq!(line(LoopPhase::Unknown), "last reset  powered on");
    }

    #[test]
    fn cli_diagnostics_preserves_clean_formatting_when_generating_bridge_notice() {
        // A wrapped literal keeps the source's leading whitespace, which reads as
        // ragged gaps mid-sentence and is invisible here.
        let notice = silence_notice(Some("/dev/x"), &[], CONNECT_NOTICE_AFTER);
        for line in notice.lines() {
            // The bullets' own two-space indent is deliberate; a gap after the
            // text has started is the symptom being guarded against.
            let body = line.trim_start();
            assert!(!body.contains("  "), "gap inside {line:?}");
            assert_eq!(line, line.trim_end(), "trailing space in {line:?}");
        }
    }

    #[test]
    fn cli_formatter_formats_bullet_points_when_rendering_help_or_diagnostics() {
        let notice = silence_notice(Some("/dev/x"), &[], CONNECT_NOTICE_AFTER);
        for line in notice.lines().filter(|l| l.starts_with(' ')) {
            assert!(line.starts_with("  - "), "unexpected indent: {line:?}");
        }
    }

    #[test]
    fn cli_diagnostics_lists_node_firmware_when_bridge_is_named_by_path() {
        // A path is opened as given, so it can reach a node.
        let notice = silence_notice(Some("/dev/x"), &[], CONNECT_NOTICE_AFTER);
        for cause in ["node firmware", "wedged", "another program"] {
            assert!(notice.contains(cause), "missing {cause}: {notice}");
        }
    }

    #[test]
    fn error_text_prints_one_plain_line_when_command_fails_on_its_link() {
        use wartui_bridge::TransportError;
        let said = || crate::text::POISON.to_owned();
        let failures = [
            anyhow::Error::new(TransportError::Open {
                port: "/dev/ttyACM0".to_owned(),
                busy: true,
                said: said(),
            })
            .context("opening the link"),
            anyhow::Error::new(TransportError::Radio {
                kind: wartui_bridge::pipe::RadioErrorKind::Other,
                said: said(),
            })
            .context("opening the link")
            .context("pairing"),
            anyhow::Error::new(wartui_app::ops::LinkError::Down(
                wartui_bridge::reasons::USB_DROPPED.to_owned(),
            ))
            .context("reading the answer"),
            anyhow::Error::new(wartui_bridge::SendError::Full).context("queueing the reset"),
        ];
        for error in failures {
            let text = error_text(&error);
            assert!(!text.contains('\n'), "{text}");
            assert!(!text.contains("Caused by"), "{text}");
            assert_eq!(crate::text::poisoned(&text), None, "{text}");
            assert_eq!(error_line(&error), text);
        }
        let open = anyhow::Error::new(TransportError::Open {
            port: "/dev/ttyACM0".to_owned(),
            busy: true,
            said: said(),
        })
        .context("opening the link");
        assert_eq!(error_text(&open), "could not open /dev/ttyACM0; another program may hold it");
    }

    #[tokio::test(start_paused = true)]
    async fn error_text_says_device_did_not_answer_when_a_wait_runs_out() {
        let never = std::future::pending::<()>();
        let elapsed = tokio::time::timeout(std::time::Duration::ZERO, never).await.unwrap_err();
        let error = anyhow::Error::new(elapsed).context("waiting for the answer");
        assert_eq!(error_text(&error), "the device did not answer");
    }

    #[test]
    fn error_text_keeps_context_and_os_words_without_error_number_when_a_file_fails() {
        let missing = std::io::Error::from_raw_os_error(2);
        let said = missing.to_string();
        assert!(said.ends_with(" (os error 2)"), "{said}");
        let error = anyhow::Error::new(missing).context("opening tonight.db");
        let words = said.trim_end_matches(" (os error 2)");
        assert_eq!(error_text(&error), format!("opening tonight.db\n\nCaused by:\n    {words}"));
        assert_eq!(error_line(&error), format!("opening tonight.db: {words}"));
    }

    #[test]
    fn error_text_leaves_parentheses_alone_when_they_are_not_an_error_number() {
        for text in ["a (os error x) b", "trailing (os error ", "(os error 12"] {
            let error = anyhow::anyhow!("{text}");
            assert_eq!(error_text(&error), text);
        }
        let error = anyhow::anyhow!("one (os error 1) two (os error 22)");
        assert_eq!(error_text(&error), "one two");
    }

    #[test]
    fn silence_notice_holds_no_stack_words_when_a_port_opened_and_stayed_silent() {
        for bridge in [Some("/dev/x"), Some("44:C0"), None] {
            let notice = silence_notice(bridge, &[p4_bridge("/dev/ttyACM0")], CONNECT_NOTICE_AFTER);
            assert_eq!(crate::text::poisoned(&notice), None, "{notice}");
        }
        let notice = silence_notice(Some("/dev/x"), &[], CONNECT_NOTICE_AFTER);
        assert!(
            notice.contains(
                "The port opened, so a board is there, but it does not answer as a wartui device."
            ),
            "{notice}"
        );
    }
}
