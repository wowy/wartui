//! `wartui update-device` — device firmware onto exactly one wartui device.
//!
//! **The device is chosen first** (`crate::pick`): the one `--device` names; else the one that
//! answers, or the operator's pick from a list of those that do; else, with nobody to pick, the
//! remembered device or the only one there is.
//!
//! **The operator agrees to the update once its image is had and the device has answered on its
//! link** (`super::p4`), so the question names both versions. `--yes` answers it, and never the
//! setup's question, since a setup wipes a board: `--first-flash` answers that one and no other.
//! With no terminal and neither flag the run is refused before a port is opened, and with
//! `--first-flash` alone only a blank board is written.
//!
//! **No device answering offers a setup** (`super::setup`). A blank P4 is a CH343 that does not
//! answer. When the choice is refused and a silent CH343 is left that the setup may take, the run
//! hands it over: with the operator's consent it writes the P4 C6 loader, then the device firmware.
//! With none left, the refusal stands and points at the first flash by hand
//! (`wartui_bridge::RECOVERY_ADDRESS`).
//!
//! **A device picked here is remembered only when no other is.** `update-device` saves its address
//! and its CH343's serial number to `wartui.toml` as `[device] mac` and `serial`, the way `run`
//! does once it connects, so `run` and the next `update-device` open that board first. It refreshes
//! the remembered device's own port the same way. It never replaces another device: updating a
//! second one from the list says nothing about which of them `run` should open. Nothing is saved
//! with remembering off, for a device named with `--device`, or when the operator declines. A save
//! that fails leaves the update a success, and says so.
//!
//! **The device is updated over its own link** (`super::p4`), picked as every command picks one
//! (`crate::link_for`): `--link`, else a `--device` path's USB, else `[device] link`, else USB.
//!
//! **Over Bluetooth, the bridge is the one named or remembered there**
//! (`reset::bluetooth_target`), never one a scan happens to hear, and nothing is probed or saved:
//! a named bridge is not saved, and a remembered one is saved already.
//!
//! There is no `--skip` or `--jobs`: there is one target. There is no `--features` either: the P4
//! bridge firmware has none, so a build and a release image are the same.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use clap::Args as ClapArgs;
use wartui_bridge::ports::PortCandidate;
use wartui_proto::mac::{self, Mac};

use super::p4::Ran;
use super::setup::Consent;
use super::{canonical, p4, setup};
use crate::config::Link;
use crate::pick::{self, NOBODY_ANSWERS, NOTHING_UPDATED, Picked};
use crate::{config, spec};

#[derive(ClapArgs, Debug)]
pub struct Args {
    /// Which device to update, by path, by address or by the end of it (`71:F4`), which must
    /// match one wartui device that answers. A path is the only port asked, and one that does not
    /// answer is offered for setup instead; an address is matched by asking the USB serial ports
    /// which device each is. A device named here is not remembered. Without it, the wartui device
    /// that answers, or the one picked from a list when several do, the remembered one first. It
    /// is remembered as the device once updated, unless another is.
    #[arg(long = "device", value_name = "PATH|MAC")]
    pub bridge: Option<String>,

    /// Send the update over this link: `usb` or `bluetooth`. `[device] link` in `wartui.toml`
    /// when omitted, else `usb`; a `--device` path is always USB. Over Bluetooth it goes to the
    /// device `--device` names or the one remembered there, slower than over USB, and a failed
    /// update is recovered over USB.
    #[arg(long, value_name = "LINK", value_parser = crate::config::link_parser())]
    pub link: Option<Link>,

    /// Read and save the remembered device in this file instead of the default `wartui.toml`. A
    /// file that does not load refuses the run; see `crates/wartui/README.md` § "Config file".
    #[arg(long, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Send this app-only image rather than building or downloading one.
    #[arg(long, value_name = "BIN", conflicts_with = "firmware_dir")]
    pub image: Option<PathBuf>,

    /// Build the image from the device firmware in this directory.
    #[arg(long, value_name = "DIR")]
    pub firmware_dir: Option<PathBuf>,

    /// Say where the image would come from and which board would be updated, then stop. Builds,
    /// downloads and sends no image; over USB, the ports an update would ask are still asked which
    /// device they are.
    #[arg(long)]
    pub dry_run: bool,

    /// Update without asking. Without `--device`, the device is the one remembered, or the only
    /// one that answers when none is. Does not agree to set up a new board: `--first-flash` does.
    #[arg(long, short)]
    pub yes: bool,

    /// Also send an image the device already runs. The update is still asked about: `--yes`
    /// answers that.
    #[arg(long)]
    pub force: bool,

    /// Set up a P4 that does not answer without asking. A device that answers is not set up, and
    /// its update is still asked about.
    #[arg(long)]
    pub first_flash: bool,

    /// The P4 C6 loader's merged image to set up a new board with, rather than building or
    /// downloading one.
    #[arg(long, value_name = "BIN")]
    pub loader: Option<PathBuf>,
}

pub async fn run(args: Args) -> Result<()> {
    run_at(args, std::io::stdin().is_terminal()).await
}

/// [`run`], with an operator at a `terminal` or not.
async fn run_at(args: Args, terminal: bool) -> Result<()> {
    let remembered = super::remembered_bridge(args.config.as_deref())?;
    let over = link(&args, &remembered)?;
    let refused = !args.dry_run && setup::consent(args.yes, terminal) == Consent::Refused;
    // `--first-flash` answers for a setup, which only a USB port is offered.
    if refused && (over == Link::Bluetooth || !args.first_flash) {
        bail!("{NOBODY_ANSWERS}");
    }
    if over == Link::Bluetooth {
        return over_bluetooth(&args, &remembered).await;
    }
    let named = args.bridge.as_deref().map(|given| (given, canonical(spec(given))));
    let ports = wartui_desktop::serial_ports();
    let chosen = named.as_ref().map(|(given, spec)| (*given, spec));
    let device = match pick::pick(&ports, chosen, &remembered, terminal && !args.yes).await? {
        Picked::Device(device) => device,
        Picked::Declined => {
            println!("{NOTHING_UPDATED}");
            return Ok(());
        }
        Picked::Nobody { refusal, probed } => {
            let spec = chosen.map(|(_, spec)| spec);
            let silent = setup::blank_candidates(&probed, spec, remembered.mac);
            if silent.is_empty() {
                bail!(refusal);
            }
            return setup::run(&args, named.is_some(), silent).await;
        }
    };
    if refused {
        bail!("{}", answered_text(device.mac));
    }
    let target = p4::Target::Usb { board: device.board.clone(), expected: device.mac };
    if p4::run(&args, target).await? == Ran::Current {
        remember(&args, named.is_some(), &device.board, device.mac);
    }
    Ok(())
}

/// Why a device that answered at `mac` is not updated on `--first-flash` alone.
fn answered_text(mac: Mac) -> String {
    format!(
        "the device {} answered, so it is not set up, and --first-flash does not agree to update \
         it; {NOBODY_ANSWERS}",
        mac::short(&mac)
    )
}

/// The link the update goes over, given the `[device]` table `wartui.toml` holds.
fn link(args: &Args, remembered: &config::Bridge) -> Result<Link> {
    crate::link_for(args.link, args.bridge.as_deref(), remembered.link)
}

/// Update the bridge named or remembered over Bluetooth.
async fn over_bluetooth(args: &Args, remembered: &config::Bridge) -> Result<()> {
    let bridge =
        crate::reset::bluetooth_target(args.bridge.as_deref(), remembered, "update-device")
            .map_err(anyhow::Error::msg)?;
    let memory = crate::unsaved_memory(remembered);
    p4::run(args, p4::Target::Bluetooth { bridge, memory }).await?;
    Ok(())
}

/// Remember the flashed board as the device, unless `--device` named it or another is remembered,
/// saying so when the save fails.
pub(super) fn remember(args: &Args, named: bool, board: &PortCandidate, mac: Mac) {
    if named {
        return;
    }
    let saved = match config::path(args.config.as_deref()) {
        None => Err(Unremembered::Nowhere),
        // A settings file's error is not logged: a parser's message can quote a key.
        Some(path) => remember_flashed(&path, mac, board.serial.clone())
            .map_err(|_| Unremembered::Unsaved(path)),
    };
    if let Err(why) = saved {
        println!("{}", unremembered_text(mac, &why));
    }
}

/// Why the flashed board was not remembered.
#[derive(Debug)]
enum Unremembered {
    /// There is no default `wartui.toml`, and none was named.
    Nowhere,
    /// The `wartui.toml` at this path could not be read or written.
    Unsaved(PathBuf),
}

/// What `update-device` says of `mac` when it was not remembered, `why`.
fn unremembered_text(mac: Mac, why: &Unremembered) -> String {
    let why = match why {
        Unremembered::Nowhere => "there is no default location for it; use --config".to_owned(),
        Unremembered::Unsaved(path) => format!("{} could not be saved", path.display()),
    };
    format!(
        "{:<6} not remembered as the device, so `run` and the next update-device will not open it \
         first: {why}",
        mac::short(&mac)
    )
}

/// Save `mac`, on the CH343 with `serial`, as the bridge in the `wartui.toml` at `path`, keeping
/// every other key. A missing file is created. Writes nothing when the file says
/// `remember = false`, or remembers another device.
fn remember_flashed(path: &Path, mac: Mac, serial: Option<String>) -> Result<()> {
    let mut config = config::load_at(path)?;
    let another = config.bridge.mac.is_some_and(|remembered| remembered != mac);
    if config.bridge.remember == Some(false) || another {
        return Ok(());
    }
    // An address with no device beside it is nobody's, and would be connected to first.
    if config.bridge.mac.is_none() {
        config.bridge.bluetooth_address = None;
    }
    config.bridge.mac = Some(mac);
    config.bridge.serial = serial;
    config::save(path, &config)
}

#[cfg(test)]
mod tests {
    use super::super::testing::BRIDGE_MAC;
    use super::*;

    #[test]
    fn flash_bridge_names_file_without_its_error_when_device_is_not_remembered() {
        let saved = Unremembered::Unsaved(PathBuf::from("/home/op/wartui.toml"));
        let text = unremembered_text(BRIDGE_MAC, &saved);
        assert!(text.ends_with("will not open it first: /home/op/wartui.toml could not be saved"));
        let text = unremembered_text(BRIDGE_MAC, &Unremembered::Nowhere);
        assert!(text.ends_with("there is no default location for it; use --config"), "{text}");
        assert_eq!(crate::text::poisoned(&text), None, "{text}");
    }

    #[test]
    fn flash_bridge_remembers_flashed_board_when_file_holds_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wartui.toml");
        let text = "excluded-ssids = [\"HomeNet\"]\n[device]\nlink = \"usb\"\n";
        std::fs::write(&path, text).unwrap();

        remember_flashed(&path, BRIDGE_MAC, Some("AAAAAAAAAA".to_owned())).unwrap();

        let saved = config::load(Some(&path)).unwrap();
        assert_eq!(saved.bridge.mac, Some(BRIDGE_MAC), "none was remembered");
        assert_eq!(saved.bridge.serial.as_deref(), Some("AAAAAAAAAA"), "with its port");
        assert_eq!(saved.excluded_ssids, ["HomeNet"], "the rest is kept");
    }

    #[test]
    fn flash_bridge_keeps_remembered_device_when_flashed_board_is_another() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wartui.toml");
        let text = "[device]\nmac = \"02:00:5E:10:A1:B0\"\nserial = \"BBBBBBBBBB\"\n\
                    bluetooth-address = \"02:00:5E:10:A1:B1\"\n";
        std::fs::write(&path, text).unwrap();

        remember_flashed(&path, BRIDGE_MAC, Some("AAAAAAAAAA".to_owned())).unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn flash_bridge_refreshes_port_when_flashed_board_is_the_remembered_device() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wartui.toml");
        let text = "[device]\nmac = \"02:00:5E:10:44:C0\"\nserial = \"BBBBBBBBBB\"\n\
                    bluetooth-address = \"02:00:5E:10:44:C2\"\nlink = \"bluetooth\"\n";
        std::fs::write(&path, text).unwrap();

        remember_flashed(&path, BRIDGE_MAC, Some("AAAAAAAAAA".to_owned())).unwrap();

        let saved = config::load(Some(&path)).unwrap().bridge;
        assert_eq!(saved.serial.as_deref(), Some("AAAAAAAAAA"));
        assert_eq!(saved.bluetooth_address.as_deref(), Some("02:00:5E:10:44:C2"), "its own");
        assert_eq!(saved.link, Some(config::Link::Bluetooth), "the link is kept");
    }

    #[test]
    fn flash_bridge_drops_bluetooth_address_when_no_device_was_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wartui.toml");
        std::fs::write(&path, "[device]\nbluetooth-address = \"02:00:5E:10:A1:B1\"\n").unwrap();

        remember_flashed(&path, BRIDGE_MAC, None).unwrap();

        let saved = config::load(Some(&path)).unwrap().bridge;
        assert_eq!((saved.mac, saved.bluetooth_address), (Some(BRIDGE_MAC), None));
    }

    #[test]
    fn flash_bridge_writes_nothing_when_remember_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wartui.toml");
        let original = "[device]\nremember = false\n";
        std::fs::write(&path, original).unwrap();

        remember_flashed(&path, BRIDGE_MAC, Some("AAAAAAAAAA".to_owned())).unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    }

    /// `update-device` as typed with `--device` and `--link`, reading `config`.
    fn args(bridge: Option<&str>, link: Option<Link>, config: Option<&Path>) -> Args {
        Args {
            bridge: bridge.map(str::to_owned),
            link,
            config: config.map(Path::to_path_buf),
            image: None,
            firmware_dir: None,
            dry_run: false,
            yes: false,
            force: false,
            first_flash: false,
            loader: None,
        }
    }

    /// A `wartui.toml` holding `text`, in a directory kept as long as the result.
    fn config_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wartui.toml");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[tokio::test]
    async fn flash_bridge_refuses_unnamed_bridge_when_over_bluetooth_with_none_remembered_there() {
        // Remembered over USB only: only a scan would find it, and a scan may find another
        // fleet's bridge. A dry run, so nothing is built or sent if the refusal ever goes.
        let (_dir, path) =
            config_file("[device]\nmac = \"02:00:5E:10:44:C0\"\nlink = \"bluetooth\"\n");
        let args = Args { dry_run: true, ..args(None, None, Some(&path)) };
        let refused = run(args).await.unwrap_err().to_string();
        assert!(refused.contains("`wartui update-device`"), "{refused}");
        assert!(refused.contains("--device XX:YY"), "{refused}");
    }

    #[tokio::test]
    async fn flash_bridge_dry_runs_over_bluetooth_when_bridge_is_named_or_remembered_there() {
        let (_dir, usb_only) = config_file("[device]\nmac = \"02:00:5E:10:44:C0\"\n");
        let named =
            Args { dry_run: true, ..args(Some("44:C0"), Some(Link::Bluetooth), Some(&usb_only)) };
        run(named).await.expect("the named device");
        let (_dir, there) = config_file(
            "[device]\nmac = \"02:00:5E:10:44:C0\"\nbluetooth-address = \"02:00:5E:10:44:C2\"\n\
             link = \"bluetooth\"\n",
        );
        run(Args { dry_run: true, ..args(None, None, Some(&there)) }).await.expect("remembered");
    }

    #[tokio::test]
    async fn flash_bridge_refuses_run_when_nobody_can_answer() {
        // Over Bluetooth only a named or remembered device is updated, never set up, so
        // `--first-flash` answers nothing there. A path that names no port would be the refusal
        // over USB, were a port looked at first.
        let (_dir, path) = config_file("");
        let usb = args(Some("/dev/no-such-port"), None, Some(&path));
        let bluetooth = || args(Some("44:C0"), Some(Link::Bluetooth), Some(&path));
        for args in [usb, bluetooth(), Args { first_flash: true, ..bluetooth() }] {
            let refused = run_at(args, false).await.unwrap_err().to_string();
            assert_eq!(refused, NOBODY_ANSWERS);
            assert!(refused.contains("--yes"), "{refused}");
        }
    }

    #[tokio::test]
    async fn flash_bridge_looks_for_a_board_to_set_up_when_only_first_flash_answers() {
        let (_dir, path) = config_file("");
        let args = args(Some("/dev/no-such-port"), None, Some(&path));
        let refused = run_at(Args { first_flash: true, ..args }, false).await.unwrap_err();
        assert!(refused.to_string().contains("--device /dev/no-such-port"), "{refused}");
    }

    #[test]
    fn flash_bridge_asks_for_yes_when_first_flash_meets_a_device_that_answers() {
        let text = answered_text(BRIDGE_MAC);
        assert!(text.starts_with("the device 44:C0 answered"), "{text}");
        assert!(text.contains("--first-flash") && text.contains("pass --yes"), "{text}");
        assert_eq!(crate::text::poisoned(&text), None, "{text}");
    }

    #[test]
    fn flash_bridge_refuses_bluetooth_when_bridge_is_a_path() {
        let none = config::Bridge::default();
        let refused = link(&args(Some("/dev/ttyACM0"), Some(Link::Bluetooth), None), &none);
        assert!(refused.is_err());
        // A path alone keeps the update on USB, whatever the file says.
        let bluetooth = config::Bridge { link: Some(Link::Bluetooth), ..config::Bridge::default() };
        let by_path = link(&args(Some("/dev/ttyACM0"), None, None), &bluetooth);
        assert_eq!(by_path.unwrap(), Link::Usb);
    }

    #[test]
    fn flash_bridge_follows_file_link_when_no_flag_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wartui.toml");
        std::fs::write(&path, "[device]\nlink = \"bluetooth\"\n").unwrap();
        let remembered = super::super::remembered_bridge(Some(&path)).unwrap();
        for bridge in [None, Some("44:C0")] {
            let over = link(&args(bridge, None, Some(&path)), &remembered).unwrap();
            assert_eq!(over, Link::Bluetooth, "{bridge:?}");
        }
        let flagged = link(&args(None, Some(Link::Usb), Some(&path)), &remembered).unwrap();
        assert_eq!(flagged, Link::Usb, "the flag wins");
    }

    #[test]
    fn flash_bridge_creates_file_when_remembering_and_none_exists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/wartui.toml");

        remember_flashed(&path, BRIDGE_MAC, None).unwrap();

        assert_eq!(config::load(Some(&path)).unwrap().bridge.mac, Some(BRIDGE_MAC));
    }
}
