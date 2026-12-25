//! `wartui bluetooth` — pair this PC with the bridge over Bluetooth, forget it, or let phones
//! link to it.
//!
//! **`pair` opens the window first, when it can.** The bridge lets a new host pair only inside its
//! pairing window: 120 s after it powers up, while it holds no bond, and 120 s after an
//! `OpenPairing`. A bridge that answers on USB is sent one, found as other commands find it, by
//! asking each CH343. One that does not is paired inside whatever window it has.
//!
//! **Then the OS pairs, because BlueZ never would.** On Linux `pair` scans for the id the bridge
//! advertises and pairs through BlueZ's D-Bus API (`wartui_desktop::bluez` has why). Other
//! OSes pair on their own on the first `--link bluetooth` connection inside the window, so `pair`
//! says so there and stops after the window. macOS raises a dialog for it, and that connection's
//! subscription waits on the click, mostly past the transport's 10 s; the pairing completes
//! anyway, and the next connection is served (`docs/ble-host-link-findings.md` § "macOS").
//!
//! **The flow is `wartui_app::ops`'s, and the words are here.** `ops::pair` finds the bridge,
//! pairs, proves that the bridge kept it and removes what it did not, and its module says why. This
//! one opens the window and words each step and each end (`step_line`, `failure`).
//!
//! **`forget` clears every bond the bridge keeps**, over the chosen link, and removes the bridge
//! from BlueZ on Linux. The bridge disconnects a host connected on a bond it cleared, this PC
//! too over Bluetooth. Every other host that paired keeps a bond the bridge dropped, and BlueZ
//! cannot reconnect on one (`docs/c6-ble-pairing-findings.md`, "Clearing the bridge's bonds
//! strands every host"), so `forget` says each must forget the bridge too.
//!
//! **`wardrive-esp` reads or sets whether phones may link** as to a WardriveESP board, with no
//! pairing. The bridge keeps the setting on its own flash, as it keeps the pool, and is reached
//! as `wartui channels` reaches it. Turning it on says what it costs: any phone in range can then
//! hold the bridge's one Bluetooth connection and start or stop the scan.
//!
//! **None saves `wartui.toml`.** Only `run` and `update-device` save the device
//! ([`crate::memory`]). The next `run --link bluetooth` finds a paired device and remembers it.
//! A remembered Bluetooth address BlueZ does not list, or one that does not answer, is followed by
//! a scan (`wartui_bridge::ble`).

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Args as ClapArgs, Subcommand};
use wartui_app::ops::{self, Cleared};
#[cfg(any(target_os = "linux", test))]
use wartui_app::ops::{PairFailure, PairStep, Paired, Refusal};
use wartui_bridge::LinkHandle;
#[cfg(any(target_os = "linux", test))]
use wartui_bridge::ble::Advertiser;
use wartui_bridge::serial::{self, Probed};
use wartui_bridge::spec::BridgeSpec;
#[cfg(any(target_os = "linux", test))]
use wartui_proto::link::HOST_SILENCE_SECS;
use wartui_proto::link::{BluetoothStatus, PAIR_WINDOW_SECS, PairWindow};
use wartui_proto::mac::{self, Mac};

use crate::OnOff;
use crate::config::Link;
use crate::status::{
    NO_STATUS, link_error, pairing_text, print_fault, wait_for_ready, wardrive_esp_text,
};
#[cfg(any(target_os = "linux", test))]
use crate::status::{bonds_text, fault_line};

/// What turning `wardrive-esp` on lets a stranger do.
const PHONES_NOTICE: &str = "Any phone in range can now link to the device with no pairing, hold \
                             its one Bluetooth connection, and start or stop the scan.";

#[derive(ClapArgs)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Pair this PC with the device, once. Opens the device's pairing window over USB when it is
    /// plugged in; otherwise pair within 120 s of the device powering up.
    Pair(PairArgs),
    /// Clear every Bluetooth bond the device keeps, and forget it on this PC. Every other host
    /// that paired with it must forget it too.
    Forget(ForgetArgs),
    /// Read or set whether phones may link to the device as a WardriveESP board, with no pairing.
    /// The device keeps it across its reboots.
    WardriveEsp(WardriveEspArgs),
}

#[derive(ClapArgs)]
struct PairArgs {
    /// The device, by its address or the end of it (`44:C0`). The remembered device, else the
    /// only one heard, when omitted.
    #[arg(long = "device", value_name = "MAC")]
    bridge: Option<String>,

    /// Remove this PC's pairing with the device first, then pair again: for a device that has
    /// forgotten this PC.
    #[arg(long)]
    fresh: bool,

    /// Read the remembered device from this file instead of the default `wartui.toml`. A file
    /// that does not load is no device remembered. Never written; see
    /// `crates/wartui/README.md` § "Config file".
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

#[derive(ClapArgs)]
struct ForgetArgs {
    /// The device, as a serial port's path, its address, or the end of it (`00:08`). Detected
    /// if omitted.
    #[arg(long = "device", value_name = "PATH|MAC")]
    bridge: Option<String>,

    #[command(flatten)]
    link_flag: crate::config::LinkFlag,

    /// Read the remembered device from this file instead of the default `wartui.toml`. A file
    /// that does not load is no device remembered. Never written; see
    /// `crates/wartui/README.md` § "Config file".
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

#[derive(ClapArgs)]
struct WardriveEspArgs {
    /// `on` lets phones link, `off` does not. Without it, prints the setting.
    #[arg(value_name = "on|off")]
    state: Option<OnOff>,

    /// The device, as a serial port's path, its address, or the end of it (`00:08`). Detected
    /// if omitted.
    #[arg(long = "device", value_name = "PATH|MAC")]
    bridge: Option<String>,

    #[command(flatten)]
    link_flag: crate::config::LinkFlag,

    /// Read the remembered device from this file instead of the default `wartui.toml`. A file
    /// that does not load is no device remembered. Never written; see
    /// `crates/wartui/README.md` § "Config file".
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

pub async fn run(args: Args) -> Result<()> {
    match args.action {
        Action::Pair(args) => pair(args).await,
        Action::Forget(args) => forget(args).await,
        Action::WardriveEsp(args) => wardrive_esp(args).await,
    }
}

/// Where the bridge's pairing window stands before pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Window {
    /// Opened over USB, on the bridge that answered as `mac`.
    Opened { mac: Mac, status: BluetoothStatus },
    /// No bridge answered on USB.
    NotOnUsb,
    /// Several bridges answered on USB and none was named, as these labels.
    Several(String),
    /// A bridge answered on USB and its window did not open, for this reason.
    Failed(String),
}

impl Window {
    /// The bridge the window was opened on, which names the one to pair with.
    fn mac(&self) -> Option<Mac> {
        match self {
            Self::Opened { mac, .. } => Some(*mac),
            Self::NotOnUsb | Self::Several(_) | Self::Failed(_) => None,
        }
    }

    /// What `pair` says about the window.
    fn line(&self) -> String {
        match self {
            Self::Opened { mac, status } => format!(
                "opened the pairing window of device {} over USB: {}",
                mac::full(mac),
                pairing_text(status)
            ),
            Self::NotOnUsb => format!(
                "the device is not on USB, so its pairing window is open only for \
                 {PAIR_WINDOW_SECS} s after it powers up, and while it holds no bond"
            ),
            Self::Several(labels) => format!(
                "several devices answer on USB ({labels}); name one with --device to open its \
                 pairing window over USB"
            ),
            Self::Failed(why) => format!("could not open the pairing window over USB: {why}"),
        }
    }
}

/// The bridge on USB that `pair` opens the window of.
#[derive(Debug, PartialEq, Eq)]
enum OnUsb<'a> {
    One(&'a Probed),
    None,
    Several(String),
}

/// The one bridge among the CH343s `probed` to open the window of: the one `named`, else the one
/// `remembered`, else the only one that answered.
fn usb_bridge<'a>(
    probed: &'a [Probed],
    named: Option<&BridgeSpec>,
    remembered: Option<Mac>,
) -> OnUsb<'a> {
    let answered = probed.iter().filter(|board| board.mac.is_some());
    let named: Vec<&Probed> = match named {
        Some(spec) => {
            answered.filter(|board| board.mac.is_some_and(|m| spec.matches_address(&m))).collect()
        }
        None => {
            let answered: Vec<&Probed> = answered.collect();
            match answered.iter().find(|board| board.mac.is_some() && board.mac == remembered) {
                Some(board) => vec![*board],
                None => answered,
            }
        }
    };
    match named.as_slice() {
        [] => OnUsb::None,
        [only] => OnUsb::One(only),
        several => {
            OnUsb::Several(several.iter().map(|board| board.label()).collect::<Vec<_>>().join(", "))
        }
    }
}

async fn pair(args: PairArgs) -> Result<()> {
    let remembered = crate::config::remembered_bridge(args.config.as_deref());
    let named = args.bridge.as_deref().map(crate::spec);
    if let Some(BridgeSpec::Path(path)) = &named {
        bail!("--device {path} is a USB port; name the device by its address: --device XX:YY");
    }
    let window = open_window(named.as_ref(), remembered.mac).await;
    println!("{}", window.line());
    let spec = window.mac().map(BridgeSpec::Mac).or(named);
    let preferred = spec.clone().or(remembered.mac.map(BridgeSpec::Mac));
    pair_with(spec, preferred, &window, args.fresh).await
}

/// The line that ends a failure to prove a pairing BlueZ held: the escape when the bridge has
/// forgotten this PC, naming the bridge by the `octets` it advertises.
#[cfg(any(target_os = "linux", test))]
fn fresh_hint(octets: [u8; 2]) -> String {
    format!(
        "If the device has forgotten this PC, run `wartui bluetooth pair --fresh --device {}`",
        mac::octets(&octets)
    )
}

/// Open the pairing window of the bridge on USB, if one answers there.
async fn open_window(named: Option<&BridgeSpec>, remembered: Option<Mac>) -> Window {
    let ports = wartui_desktop::serial_ports();
    let attached = serial::discover_bridges(ports.as_ref()).unwrap_or_default();
    if attached.is_empty() {
        return Window::NotOnUsb;
    }
    let probed = serial::probe_all(&ports, &attached).await;
    let board = match usb_bridge(&probed, named, remembered) {
        OnUsb::One(board) => board,
        OnUsb::None => return Window::NotOnUsb,
        OnUsb::Several(labels) => return Window::Several(labels),
    };
    match open_over_usb(&board.candidate.path).await {
        Ok((mac, status)) if status.window != PairWindow::Closed => Window::Opened { mac, status },
        Ok(_) => Window::Failed("the device reported its window still closed".to_owned()),
        // A link's failure is its plain line, which may carry the fix (`crate::error_line`).
        Err(why) => Window::Failed(crate::error_line(&why)),
    }
}

/// Send `OpenPairing` to the bridge on `path`, and read back its Bluetooth host link.
async fn open_over_usb(path: &str) -> Result<(Mac, BluetoothStatus)> {
    let memory = wartui_bridge::remember::BridgeMemory::none();
    let mut link = crate::open(Some(path), None, Link::Usb, memory)?;
    let opened = async {
        let info = wait_for_ready(&mut link, Link::Usb, crate::CONNECT_NOTICE_AFTER)
            .await?
            .context("the device did not announce itself")?;
        let opened = ops::open_pairing(&mut link, &mut print_fault).await;
        Ok((info.mac, opened.map_err(|error| link_error(error, NO_STATUS))?.bluetooth))
    }
    .await;
    link.close().await;
    opened
}

/// Ask the bridge for its status, and return its Bluetooth host link.
async fn bluetooth_status(link: &mut LinkHandle) -> Result<BluetoothStatus> {
    let status = ops::status(link, ops::REPLY_TIMEOUT, &mut print_fault).await;
    Ok(status.map_err(|error| link_error(error, NO_STATUS))?.bluetooth)
}

/// What `pair` says of one step, with the pairing window as it stands. `None` says nothing.
#[cfg(any(target_os = "linux", test))]
fn step_line(step: &PairStep, window: &Window) -> Option<String> {
    Some(match step {
        PairStep::Removing(found) => {
            format!("removing this PC's pairing with {}, as --fresh asks", found.label())
        }
        PairStep::NoneHeld(found) => format!("this PC has no pairing with {}", found.label()),
        PairStep::Checking(found) => format!(
            "this PC is paired with {} already; checking that the device still has it",
            found.label()
        ),
        // Only a window opened over USB leaves a USB host's silence to wait out.
        PairStep::Waiting if matches!(window, Window::Opened { .. }) => format!(
            "waiting for the device to serve this PC, up to {HOST_SILENCE_SECS} s after USB \
             stops"
        ),
        PairStep::Waiting => return None,
        PairStep::Fault(message) => fault_line(message),
        PairStep::Forgotten => {
            "the device has no pairing with this PC; removing this PC's and pairing again"
                .to_owned()
        }
        PairStep::Pairing(found) => format!("pairing with {}", found.label()),
        PairStep::NotReached(found) => {
            format!("could not reach {}; trying once more", found.label())
        }
    })
}

/// What `pair` says once the bridge keeps the bond, which it made or held already.
#[cfg(any(target_os = "linux", test))]
fn paired_line(Paired { found, status, .. }: &Paired) -> String {
    format!("{} paired and bonded, {}", found.label(), bonds_text(status.bonds))
}

/// What `pair` says when this PC's Bluetooth service does not answer.
#[cfg(any(target_os = "linux", test))]
const UNAVAILABLE: &str = "this PC's Bluetooth service did not answer; check it is running";

/// What `pair` says when this PC's Bluetooth fails a call beside the pairing.
#[cfg(any(target_os = "linux", test))]
const STACK_FAILED: &str =
    "this PC's Bluetooth failed the pairing; run `wartui bluetooth pair` again";

/// What `pair` fails with, with the pairing window as it stood. The stack's words each failure
/// carries go to the log here, where it is reported, and never into the line.
#[cfg(any(target_os = "linux", test))]
fn failure(failure: PairFailure, window: &Window) -> anyhow::Error {
    let text = match failure {
        // The transport's own line, which it logged with the stack's words.
        PairFailure::NotFound(error) => return error.into(),
        PairFailure::NotListed(found) => {
            // A full address is the log's, never a screen's.
            tracing::warn!(address = %found.address, "BlueZ does not list the device a scan heard");
            format!(
                "this PC lost sight of {} after hearing it; run `wartui bluetooth pair` again",
                found.label()
            )
        }
        PairFailure::Unavailable(why) => {
            tracing::warn!(%why, "BlueZ did not answer");
            UNAVAILABLE.to_owned()
        }
        PairFailure::Stack(why) => {
            tracing::warn!(%why, "BlueZ failed a call beside the pairing");
            STACK_FAILED.to_owned()
        }
        PairFailure::CouldNotPair { found, why } => {
            tracing::warn!(%why, "BlueZ could not pair");
            pair_failed(&found)
        }
        PairFailure::NotKept { refusal, .. } => {
            if let Refusal::Rejected(why) = &refusal {
                tracing::warn!(%why, "the device rejected the pairing");
            } else {
                tracing::warn!("the device refused this PC as unbonded after the pairing");
            }
            not_kept(window)
        }
        PairFailure::Unserved { found, dropped } => unserved(&found, dropped),
        PairFailure::Unproved { found, held, error } => {
            let line = crate::status::link_text(&error, NO_STATUS);
            if held { format!("{line}\n{}", fresh_hint(found.octets)) } else { line }
        }
    };
    anyhow::Error::msg(text)
}

/// Why a pairing BlueZ could not finish failed, and what to do: the bridge did not refuse it, so
/// the next try may well succeed.
#[cfg(any(target_os = "linux", test))]
fn pair_failed(found: &Advertiser) -> String {
    format!(
        "could not pair with {}. The device may be starting or out of range; run `wartui \
         bluetooth pair` again",
        found.label()
    )
}

/// Why the bridge did not keep a pairing, and what to do: with the window opened over USB, a
/// rejection; without, most likely a closed window.
#[cfg(any(target_os = "linux", test))]
fn not_kept(window: &Window) -> String {
    match window {
        Window::Opened { .. } => "the device did not keep the pairing although its window was \
                                  open. Run `wartui bluetooth pair` again; `wartui status` over \
                                  USB shows its pairing counters"
            .to_owned(),
        _ => format!(
            "the device did not keep the pairing, so its pairing window is most likely closed. \
             Plug in its USB cable and run `wartui bluetooth pair` again, or power-cycle the \
             device and pair within {PAIR_WINDOW_SECS} s of it powering up"
        ),
    }
}

/// Why `pair` stops without removing anything, when the bridge `found` did not serve this PC: a
/// USB host may hold it, and a link that `dropped` as the bridge drops an unbonded PC proves
/// nothing either way.
#[cfg(any(target_os = "linux", test))]
fn unserved(found: &Advertiser, dropped: bool) -> String {
    let dropped = if dropped {
        ", and dropped it before serving it as it drops a PC it holds no bond for, which a reset \
         of the device or a weak signal does too"
    } else {
        ""
    };
    format!(
        "{} did not serve this PC over Bluetooth{dropped}. It may be in use over USB: it \
         serves this PC {HOST_SILENCE_SECS} s after USB stops. Nothing was \
         removed; run `wartui bluetooth pair` again.\n{}",
        found.label(),
        fresh_hint(found.octets)
    )
}

#[cfg(target_os = "linux")]
use linux::pair_with;

#[cfg(target_os = "linux")]
mod linux {
    use anyhow::{Context, Result};
    use wartui_app::ops;
    use wartui_bridge::spec::BridgeSpec;
    use wartui_desktop::ble_radio;
    use wartui_desktop::bluez::{self, BluezError, BluezPairer, Device};
    use wartui_proto::mac::{self, Mac};

    use super::{Window, failure, paired_line, step_line};

    /// Run the pairing flow over BlueZ, and print what it does.
    pub(super) async fn pair_with(
        spec: Option<BridgeSpec>,
        preferred: Option<BridgeSpec>,
        window: &Window,
        fresh: bool,
    ) -> Result<()> {
        let step = &mut |step| {
            if let Some(line) = step_line(&step, window) {
                println!("{line}");
            }
        };
        let (spec, preferred) = (spec.as_ref(), preferred.as_ref());
        let pairer = BluezPairer::default();
        let paired = ops::pair(&pairer, &ble_radio, spec, preferred, fresh, step)
            .await
            .map_err(|error| failure(error, window))?;
        println!("{}", paired_line(&paired));
        Ok(())
    }

    /// Remove the bridge `mac` from BlueZ, by its advertised octets or the `address` remembered
    /// for it, and say what was done.
    pub(super) async fn forget_here(mac: Mac, address: Option<String>) {
        let name = format!("device {}", mac::short(&mac));
        let octets = [mac[4], mac[5]];
        let listed = blocking(move || -> Result<Vec<Device>, BluezError> {
            let devices = bluez::devices()?;
            Ok(devices
                .into_iter()
                .filter(|d| super::is_this_bridge(d.octets, &d.address, octets, address.as_deref()))
                .collect())
        })
        .await;
        let devices = match listed {
            Ok(Ok(devices)) => devices,
            Ok(Err(error)) => return not_forgotten(&name, &error, error.said()),
            Err(error) => return not_forgotten(&name, &error, ""),
        };
        if devices.is_empty() {
            return println!("this PC had no pairing with {name}");
        }
        for device in devices {
            match blocking(move || bluez::remove(&device)).await {
                Ok(Ok(())) => println!("forgot {name} on this PC"),
                Ok(Err(error)) => not_forgotten(&name, &error, error.said()),
                Err(error) => not_forgotten(&name, &error, ""),
            }
        }
    }

    /// Say that `name` was not forgotten on this PC, and log why: `error` and BlueZ's `said`.
    fn not_forgotten(name: &str, error: &dyn std::fmt::Display, said: &str) {
        tracing::warn!(%error, said, "could not remove the device from BlueZ");
        println!("{}", super::not_forgotten_text(name));
    }

    /// Run a blocking BlueZ call off the async runtime.
    async fn blocking<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> Result<T> {
        tokio::task::spawn_blocking(call).await.context("a BlueZ call panicked")
    }
}

/// What `pair` says, instead of pairing, on an OS that pairs on its own: on the first connection
/// inside the bridge's pairing window.
#[cfg(any(not(target_os = "linux"), test))]
const OS_PAIRS_NOTICE: &str = "On this OS, wartui does not pair itself: the OS pairs on the first \
                               `--link bluetooth` connection made inside the device's pairing \
                               window, such as `wartui status --link bluetooth`. On macOS, click \
                               Connect in the dialog it raises. The command says when the dialog \
                               may be up, and waits up to 30 s for the click.";

#[cfg(not(target_os = "linux"))]
async fn pair_with(
    _spec: Option<BridgeSpec>,
    _preferred: Option<BridgeSpec>,
    _window: &Window,
    fresh: bool,
) -> Result<()> {
    if fresh {
        println!(
            "On this OS, remove the device's pairing in the system's Bluetooth settings first."
        );
    }
    println!("{OS_PAIRS_NOTICE}");
    Ok(())
}

/// Whether a device the OS lists, advertising `listed_octets` at `listed_address`, is the bridge
/// that advertises `octets`, or sits at the Bluetooth address remembered for it. Every device
/// with the octets is taken, so two paired bridges that share their last two octets are both
/// removed. BlueZ keeps no service data across its own restart, so a paired bridge it has not
/// heard since is matched by the remembered address alone.
#[cfg(any(target_os = "linux", test))]
fn is_this_bridge(
    listed_octets: Option<[u8; 2]>,
    listed_address: &str,
    octets: [u8; 2],
    remembered: Option<&str>,
) -> bool {
    listed_octets == Some(octets)
        || remembered.is_some_and(|r| r.eq_ignore_ascii_case(listed_address))
}

async fn forget(args: ForgetArgs) -> Result<()> {
    let remembered = crate::config::remembered_bridge(args.config.as_deref());
    let over = crate::link_for(args.link_flag.link, args.bridge.as_deref(), remembered.link)?;
    let (mut link, info) =
        crate::connect_one(args.bridge.as_deref(), args.link_flag.link, args.config.as_deref())
            .await?;
    let name = format!("device {}", mac::short(&info.mac));
    println!("clearing every Bluetooth bond on device {}", mac::full(&info.mac));
    let cleared = cleared(&mut link, over).await;
    link.close().await;
    cleared?;
    #[cfg(target_os = "linux")]
    {
        let address = remembered.bluetooth_address.filter(|_| remembered.mac == Some(info.mac));
        linux::forget_here(info.mac, address).await;
    }
    println!("{}", stranded_notice(&name));
    Ok(())
}

async fn wardrive_esp(args: WardriveEspArgs) -> Result<()> {
    let (mut link, info) =
        crate::connect_one(args.bridge.as_deref(), args.link_flag.link, args.config.as_deref())
            .await?;
    let wanted = args.state.map(OnOff::is_on);
    let (bluetooth, taken) = match wanted {
        Some(on) => {
            let state = if on { "on" } else { "off" };
            println!("turning wardrive esp {state} on device {}", mac::full(&info.mac));
            let set = ops::set_wardrive_esp(&mut link, on, &mut print_fault).await;
            let set = set.map_err(|error| link_error(error, NO_STATUS))?;
            (set.status.bluetooth, set.taken)
        }
        None => (bluetooth_status(&mut link).await?, true),
    };
    println!("phones     {}", wardrive_esp_text(&bluetooth));
    if !taken {
        bail!("the device did not take the setting");
    }
    if wanted == Some(true) {
        println!("{PHONES_NOTICE}");
    }
    Ok(())
}

/// Clear the bonds and wait for them to go (`wartui_app::ops::clear_bonds`). Over USB the status
/// after shows them gone; over Bluetooth the bridge disconnecting this PC is the expected end.
async fn cleared(link: &mut LinkHandle, over: Link) -> Result<()> {
    let cleared = ops::clear_bonds(link, over, &mut print_fault)
        .await
        .map_err(|error| link_error(error, NO_STATUS))?;
    let Cleared::Status(status) = cleared else { return Ok(()) };
    println!("pairing    {}", pairing_text(&status.bluetooth));
    if status.bluetooth.bonds > 0 {
        bail!("the device did not clear its bonds");
    }
    Ok(())
}

/// What `forget` says when BlueZ would not remove `name` on this PC.
#[cfg(any(target_os = "linux", test))]
fn not_forgotten_text(name: &str) -> String {
    format!("could not forget {name} on this PC; remove it in the system's Bluetooth settings")
}

/// What `forget` says every other host must do.
fn stranded_notice(name: &str) -> String {
    #[cfg(target_os = "linux")]
    let here = "This PC pairs again with `wartui bluetooth pair`.";
    #[cfg(not(target_os = "linux"))]
    let here = "Remove it in this PC's Bluetooth settings too; this PC pairs again on its next \
                `--link bluetooth` connection inside the device's pairing window.";
    format!(
        "Every other host that paired with {name} keeps a bond the device no longer holds, and \
         cannot connect until it forgets the device: remove it in that host's Bluetooth settings, \
         then pair again inside the device's pairing window. {here}"
    )
}

#[cfg(test)]
mod tests {
    use wartui_app::ops::{LinkError, PairFailure, PairStep, Paired, Refusal};
    use wartui_bridge::TransportError;
    use wartui_bridge::ble::Advertiser;
    use wartui_bridge::ports::{CH343_PID, CH343_VID, candidate};
    use wartui_bridge::serial::Probed;
    use wartui_bridge::spec::BridgeSpec;
    use wartui_proto::link::{BRIDGE_VERSION, BluetoothStatus, PairWindow};

    use super::{
        OS_PAIRS_NOTICE, OnUsb, Window, failure, is_this_bridge, paired_line, step_line,
        stranded_notice, usb_bridge,
    };

    const BRIDGE: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
    const OTHER: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0xA1, 0xB0];

    /// The bridge a scan heard, with the name the OS heard.
    fn found(name: Option<&str>) -> Advertiser {
        Advertiser {
            octets: [0x44, 0xC0],
            name: name.map(str::to_owned),
            address: "02:00:5E:10:44:C0".to_owned(),
        }
    }

    fn answered(device: &str, mac: [u8; 6]) -> Probed {
        let ch343 = candidate(device, Some(CH343_VID), Some(CH343_PID), Some(device));
        Probed { candidate: ch343, refused: None, mac: Some(mac), version: Some(BRIDGE_VERSION) }
    }

    fn silent(device: &str) -> Probed {
        let ch343 = candidate(device, Some(CH343_VID), Some(CH343_PID), Some(device));
        Probed { candidate: ch343, refused: None, mac: None, version: None }
    }

    #[test]
    fn bluetooth_pair_opens_window_on_only_usb_bridge_when_none_is_named() {
        let probed = [silent("/dev/ttyACM0"), answered("/dev/ttyACM1", BRIDGE)];
        assert_eq!(usb_bridge(&probed, None, None), OnUsb::One(&probed[1]));
    }

    #[test]
    fn bluetooth_pair_opens_window_on_named_or_remembered_bridge_when_several_answer() {
        let probed = [answered("/dev/ttyACM0", OTHER), answered("/dev/ttyACM1", BRIDGE)];
        let named = "44:C0".parse::<BridgeSpec>().unwrap_or_else(|never| match never {});
        assert_eq!(usb_bridge(&probed, Some(&named), None), OnUsb::One(&probed[1]));
        assert_eq!(usb_bridge(&probed, None, Some(BRIDGE)), OnUsb::One(&probed[1]));
        assert!(matches!(usb_bridge(&probed, None, None), OnUsb::Several(_)));
    }

    #[test]
    fn bluetooth_pair_skips_usb_when_named_bridge_is_not_on_usb() {
        let probed = [answered("/dev/ttyACM0", OTHER)];
        let named = "44:C0".parse::<BridgeSpec>().unwrap_or_else(|never| match never {});
        assert_eq!(usb_bridge(&probed, Some(&named), Some(OTHER)), OnUsb::None);
        assert_eq!(usb_bridge(&[silent("/dev/ttyACM0")], None, None), OnUsb::None);
    }

    #[test]
    fn bluetooth_forget_matches_device_when_octets_or_remembered_address_agree() {
        let octets = [0x44, 0xC0];
        assert!(is_this_bridge(Some(octets), "02:00:5E:10:44:C2", octets, None));
        // BlueZ holds no service data for a bridge it has not heard since it restarted.
        assert!(is_this_bridge(None, "02:00:5E:10:44:C2", octets, Some("02:00:5e:10:44:c2")));
        assert!(!is_this_bridge(None, "02:00:5E:10:44:C2", octets, None));
        assert!(!is_this_bridge(Some([0xA1, 0xB0]), "02:00:5E:10:A1:B2", octets, None));
    }

    #[test]
    fn bluetooth_pair_says_click_connect_when_os_pairs_on_its_own() {
        let text = OS_PAIRS_NOTICE;
        assert!(text.contains("the OS pairs on the first `--link bluetooth` connection"), "{text}");
        assert!(text.contains("On macOS, click Connect in the dialog it raises"), "{text}");
    }

    #[test]
    fn bluetooth_forget_tells_every_other_host_to_forget_when_bonds_are_cleared() {
        let notice = stranded_notice("device 44:C0");
        assert!(notice.contains("Every other host that paired with device 44:C0"), "{notice}");
        assert!(notice.contains("forgets the device"), "{notice}");
    }

    /// The window opened over USB, with `bonds` held.
    fn opened(bonds: u8) -> Window {
        let window = PairWindow::Open { secs: 120 };
        let status = BluetoothStatus { window, bonds, ..BluetoothStatus::default() };
        Window::Opened { mac: BRIDGE, status }
    }

    /// Every window that was not opened.
    fn unopened() -> [Window; 3] {
        let text = || "gone".to_owned();
        [Window::NotOnUsb, Window::Several(text()), Window::Failed(text())]
    }

    /// `error` as `main` prints it, after `Error: `, with the window in `window`.
    fn printed(error: PairFailure, window: &Window) -> String {
        format!("{:?}", failure(error, window))
    }

    const POISON: &str = crate::text::POISON;

    const FRESH_HINT: &str = "If the device has forgotten this PC, run `wartui bluetooth pair \
                              --fresh --device 44:C0`";

    #[test]
    fn bluetooth_pair_says_where_the_window_stands_when_it_begins() {
        assert_eq!(
            opened(1).line(),
            "opened the pairing window of device 02:00:5E:10:44:C0 over USB: open for 120 s more, \
             1 bond stored"
        );
        assert_eq!(
            Window::NotOnUsb.line(),
            "the device is not on USB, so its pairing window is open only for 120 s after it \
             powers up, and while it holds no bond"
        );
        assert_eq!(
            Window::Several("44:C0, A1:B0".to_owned()).line(),
            "several devices answer on USB (44:C0, A1:B0); name one with --device to open its \
             pairing window over USB"
        );
        assert_eq!(
            Window::Failed("gone".to_owned()).line(),
            "could not open the pairing window over USB: gone"
        );
    }

    #[test]
    fn bluetooth_pair_says_each_step_when_the_flow_reports_it() {
        let device = || found(Some("wartui 44:C0"));
        for (step, line) in [
            (
                PairStep::Removing(device()),
                "removing this PC's pairing with wartui 44:C0, as --fresh asks",
            ),
            (PairStep::NoneHeld(device()), "this PC has no pairing with wartui 44:C0"),
            (
                PairStep::Checking(device()),
                "this PC is paired with wartui 44:C0 already; checking that the device still has \
                 it",
            ),
            (PairStep::Fault("updating".to_owned()), "fault      updating"),
            (
                PairStep::Forgotten,
                "the device has no pairing with this PC; removing this PC's and pairing again",
            ),
            (PairStep::Pairing(device()), "pairing with wartui 44:C0"),
            (PairStep::Pairing(found(None)), "pairing with device 44:C0"),
            (PairStep::NotReached(device()), "could not reach wartui 44:C0; trying once more"),
        ] {
            assert_eq!(step_line(&step, &opened(0)).as_deref(), Some(line));
            assert_eq!(step_line(&step, &Window::NotOnUsb).as_deref(), Some(line));
        }
    }

    #[test]
    fn bluetooth_pair_says_it_waits_on_the_device_only_when_usb_opened_the_window() {
        assert_eq!(
            step_line(&PairStep::Waiting, &opened(0)).as_deref(),
            Some("waiting for the device to serve this PC, up to 15 s after USB stops")
        );
        for window in unopened() {
            assert_eq!(step_line(&PairStep::Waiting, &window), None, "{window:?}");
        }
    }

    #[test]
    fn bluetooth_pair_prints_name_and_bonds_when_bridge_keeps_the_bond() {
        let status = BluetoothStatus { bonds: 2, ..BluetoothStatus::default() };
        for (name, already, line) in [
            (Some("wartui 44:C0"), false, "wartui 44:C0 paired and bonded, 2 bonds stored"),
            (Some("wartui 44:C0"), true, "wartui 44:C0 paired and bonded, 2 bonds stored"),
            (None, false, "device 44:C0 paired and bonded, 2 bonds stored"),
        ] {
            assert_eq!(paired_line(&Paired { found: found(name), status, already }), line);
        }
    }

    #[test]
    fn bluetooth_pair_fails_in_the_transports_words_when_no_device_is_found() {
        let none = TransportError::NotFound { bridge: Some("44:C0".to_owned()), secs: 12 };
        assert_eq!(
            printed(PairFailure::NotFound(none), &Window::NotOnUsb),
            "device 44:C0 did not advertise over Bluetooth in 12s; check the device is powered and \
             in range"
        );
        let several = TransportError::SeveralAdvertising { bridges: "44:C0, A1:B0".to_owned() };
        assert_eq!(
            printed(PairFailure::NotFound(several), &Window::NotOnUsb),
            "several wartui devices advertise over Bluetooth (44:C0, A1:B0); name one with \
             --device XX:YY"
        );
    }

    #[test]
    fn bluetooth_pair_fails_in_its_own_words_when_bluez_fails_beside_the_pairing() {
        assert_eq!(
            printed(PairFailure::NotListed(found(None)), &Window::NotOnUsb),
            "this PC lost sight of device 44:C0 after hearing it; run `wartui bluetooth pair` again"
        );
        assert_eq!(
            printed(PairFailure::Unavailable(POISON.to_owned()), &Window::NotOnUsb),
            "this PC's Bluetooth service did not answer; check it is running"
        );
        assert_eq!(
            printed(PairFailure::Stack(POISON.to_owned()), &Window::NotOnUsb),
            "this PC's Bluetooth failed the pairing; run `wartui bluetooth pair` again"
        );
    }

    #[test]
    fn bluetooth_pair_asks_for_another_try_when_bluez_could_not_pair() {
        let why = POISON.to_owned();
        assert_eq!(
            printed(PairFailure::CouldNotPair { found: found(None), why }, &Window::NotOnUsb),
            "could not pair with device 44:C0. The device may be starting or out of range; run \
             `wartui bluetooth pair` again"
        );
    }

    #[test]
    fn bluetooth_pair_blames_the_window_only_when_it_was_not_opened() {
        for refusal in [Refusal::Rejected(POISON.to_owned()), Refusal::Unbonded] {
            let failure = || PairFailure::NotKept { found: found(None), refusal: refusal.clone() };
            assert_eq!(
                printed(failure(), &opened(0)),
                "the device did not keep the pairing although its window was open. Run `wartui \
                 bluetooth pair` again; `wartui status` over USB shows its pairing counters"
            );
            for window in unopened() {
                assert_eq!(
                    printed(failure(), &window),
                    "the device did not keep the pairing, so its pairing window is most likely \
                     closed. Plug in its USB cable and run `wartui bluetooth pair` again, or \
                     power-cycle the device and pair within 120 s of it powering up"
                );
            }
        }
    }

    #[test]
    fn bluetooth_pair_shows_no_stack_words_or_full_address_when_any_failure_carries_them() {
        let failures = || {
            [
                PairFailure::NotListed(found(None)),
                PairFailure::Unavailable(POISON.to_owned()),
                PairFailure::Stack(POISON.to_owned()),
                PairFailure::CouldNotPair { found: found(None), why: POISON.to_owned() },
                PairFailure::NotKept {
                    found: found(None),
                    refusal: Refusal::Rejected(POISON.to_owned()),
                },
                PairFailure::NotKept { found: found(None), refusal: Refusal::Unbonded },
                PairFailure::Unserved { found: found(None), dropped: true },
                PairFailure::Unproved { found: found(None), held: true, error: LinkError::Closed },
                PairFailure::NotFound(TransportError::Radio {
                    kind: wartui_bridge::pipe::RadioErrorKind::Other,
                    said: POISON.to_owned(),
                }),
            ]
        };
        for window in [opened(0), Window::NotOnUsb] {
            for failure in failures() {
                let text = printed(failure, &window);
                assert_eq!(crate::text::poisoned(&text), None, "{text}");
                assert!(!text.contains("02:00:5E:10:44:C0"), "{text}");
                assert!(!text.contains("Caused by"), "{text}");
                assert!(!text.contains("P4"), "{text}");
            }
        }
        for step in [PairStep::NotReached(found(None)), PairStep::Pairing(found(None))] {
            let line = step_line(&step, &Window::NotOnUsb).expect("a line");
            assert_eq!(crate::text::poisoned(&line), None, "{line}");
        }
    }

    #[test]
    fn bluetooth_pair_keeps_usb_reason_whole_when_the_window_does_not_open() {
        // The transport's plain line, which carries the fix: kept whole, with no chain after it.
        let error = anyhow::Error::new(TransportError::Forbidden { port: "/dev/ttyACM0".into() })
            .context("opening the link");
        let line = Window::Failed(crate::error_line(&error)).line();
        assert_eq!(
            line,
            format!(
                "could not open the pairing window over USB: {}",
                TransportError::Forbidden { port: "/dev/ttyACM0".into() }
            )
        );
        assert!(line.contains("sudo usermod"), "{line}");
        let open = TransportError::Open {
            port: "/dev/ttyACM0".into(),
            busy: true,
            said: POISON.to_owned(),
        };
        let line = Window::Failed(crate::error_line(&anyhow::Error::new(open))).line();
        assert_eq!(crate::text::poisoned(&line), None, "{line}");
    }

    #[test]
    fn bluetooth_forget_names_the_system_settings_when_bluez_will_not_forget() {
        let text = super::not_forgotten_text("device 44:C0");
        assert_eq!(
            text,
            "could not forget device 44:C0 on this PC; remove it in the system's Bluetooth \
             settings"
        );
        assert_eq!(crate::text::poisoned(&text), None, "{text}");
    }

    #[test]
    fn bluetooth_pair_removes_nothing_and_asks_again_when_bridge_did_not_serve_this_pc() {
        let unserved = |dropped| {
            let failure = PairFailure::Unserved { found: found(Some("wartui 44:C0")), dropped };
            printed(failure, &Window::NotOnUsb)
        };
        let rest = "It may be in use over USB: it serves this PC 15 s after USB stops. \
                    Nothing was removed; run `wartui bluetooth pair` again.";
        assert_eq!(
            unserved(false),
            format!("wartui 44:C0 did not serve this PC over Bluetooth. {rest}\n{FRESH_HINT}")
        );
        assert_eq!(
            unserved(true),
            format!(
                "wartui 44:C0 did not serve this PC over Bluetooth, and dropped it before serving \
                 it as it drops a PC it holds no bond for, which a reset of the device or a weak \
                 signal does too. {rest}\n{FRESH_HINT}"
            )
        );
    }

    #[test]
    fn bluetooth_pair_adds_the_fresh_hint_when_the_check_of_a_held_pairing_fails() {
        let unproved = |held| {
            let error = LinkError::Closed;
            printed(PairFailure::Unproved { found: found(None), held, error }, &Window::NotOnUsb)
        };
        assert_eq!(unproved(false), "the link closed");
        assert_eq!(unproved(true), format!("the link closed\n{FRESH_HINT}"));
    }

    #[tokio::test(start_paused = true)]
    async fn bluetooth_pair_says_the_device_did_not_answer_when_the_proof_hears_no_status() {
        let never = std::future::pending::<()>();
        let elapsed = tokio::time::timeout(std::time::Duration::ZERO, never).await.unwrap_err();
        let error = LinkError::NoAnswer(elapsed);
        let unproved = PairFailure::Unproved { found: found(None), held: true, error };
        assert_eq!(
            printed(unproved, &Window::NotOnUsb),
            format!("the device did not answer\n{FRESH_HINT}")
        );
    }
}
