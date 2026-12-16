//! `wartui update-device` — device firmware onto exactly one wartui device.
//!
//! **No port is asked that the choice does not need**, since asking opens the port and writes into
//! it, which disturbs a board another program is using. A `--device` path is the only port asked,
//! and one that names no CH343 opens nothing. The remembered device, wanted when `--device` is
//! omitted or gives its whole address, is asked for on its CH343 first, found by serial number, and
//! the others are asked only when it does not answer there. Anything else asks every CH343. That
//! includes the end of an address, even the remembered device's: another device may share it, and
//! stopping at the first match would update one of the two on a guess.
//!
//! **The board is chosen before any image is sent, and only when the choice is certain.** Each
//! port asked says which device it is (`serial::probe`), and the choice is made among those that
//! answered: a node beside one blocks nothing, and no node can be chosen. So the target is the
//! device `--device` names, which must answer; else the device remembered in `wartui.toml`, which
//! must answer; else, with none remembered, the only device that answered.
//! A remembered device that does not answer is a refusal even when another device does: that
//! board is known not to be the device. A remembered address that a node carries is refused too,
//! which is why the listing holds every fleet board: the refusal has to say which of the two it
//! is. Several and none known is a refusal that lists them, never a guess.
//!
//! **No P4 bridge answering offers a setup** (`super::setup`). A blank P4 is a CH343 that does
//! not answer. When the choice is refused and a silent CH343 is left that the setup may take,
//! the run hands it over: with the operator's consent it writes the P4 C6 loader, then the bridge
//! firmware. With none left, the refusal stands and points at the first flash by hand
//! ([`RECOVERY_ADDRESS`]).
//!
//! **A board found here is remembered once flashed.** `update-device` saves its address and its
//! CH343's serial number to `wartui.toml` as `[device] mac` and `serial`, the way `run` does once
//! it connects, so `run` and the next `update-device` open that board first. Nothing is saved with remembering off, or for a board
//! named with `--device`: one flashed by name is often some other device, and must not disturb
//! which device the main fleet's `run` uses. A save that fails leaves the flash a success, and says
//! so.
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

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use clap::Args as ClapArgs;
use wartui_bridge::RECOVERY_ADDRESS;
use wartui_bridge::pipe::Ports;
use wartui_bridge::ports::{PortCandidate, could_be_a_bridge};
use wartui_bridge::serial::{Probed, discover_ports, is_remembered_port, probe, probe_all};
use wartui_bridge::spec::BridgeSpec;
use wartui_proto::mac::{self, Mac};

use super::{canonical, matches, p4, setup};
use crate::config::Link;
use crate::{config, spec};

#[derive(ClapArgs, Debug)]
pub struct Args {
    /// Which device to update, by path, by address or by the end of it (`71:F4`), which must
    /// match one wartui device that answers. A path is the only port asked, and one that does not
    /// answer is offered for setup instead; an address is matched by asking the USB serial ports
    /// which device each is. A device named here is not remembered. Without it, the device
    /// remembered in `wartui.toml`, which must answer; else, with none remembered, the only wartui
    /// device that answers. A board found without it is remembered as the device once flashed.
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

    /// Set up a P4 that does not answer without asking: the answer to update-device's
    /// y/N. A P4 that answers is updated as always, flag or not.
    #[arg(long)]
    pub first_flash: bool,

    /// The P4 C6 loader's merged image to set up a new board with, rather than building or
    /// downloading one.
    #[arg(long, value_name = "BIN")]
    pub loader: Option<PathBuf>,
}

pub async fn run(args: Args) -> Result<()> {
    let remembered = super::remembered_bridge(args.config.as_deref())?;
    if link(&args, &remembered)? == Link::Bluetooth {
        return over_bluetooth(&args, &remembered).await;
    }
    let named = args.bridge.as_deref().map(|given| (given, canonical(spec(given))));
    let ports = wartui_desktop::serial_ports();
    let chosen = named.as_ref().map(|(given, spec)| (*given, spec));
    let (board, expected) = match find(&ports, chosen, &remembered).await? {
        Found::Update { board, mac } => (board, mac),
        Found::SetUp(silent) => return setup::run(&args, named.is_some(), silent).await,
    };
    p4::run(&args, p4::Target::Usb { board: board.clone(), expected }).await?;
    if !args.dry_run {
        remember(&args, named.is_some(), &board, expected);
    }
    Ok(())
}

/// What `update-device` does with the board it found.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    /// Update this one, which answered at `mac`.
    Update { board: PortCandidate, mac: Mac },
    /// Offer the setup these, which did not answer.
    SetUp(Vec<PortCandidate>),
}

/// Find the board to update among `ports`, or the silent ones to offer the setup.
///
/// `named` is `--device` as typed and as matched; `remembered` is the `[device]` table in
/// `wartui.toml`.
async fn find(
    ports: &Arc<dyn Ports>,
    named: Option<(&str, &BridgeSpec)>,
    remembered: &config::Bridge,
) -> Result<Found> {
    let found = discover_ports(ports.as_ref()).context("listing serial ports")?;
    let candidates = to_ask(&found, named)?;
    let probed = ask(ports, candidates, named.map(|(_, spec)| spec), remembered).await;
    let refusal = match target(&found, &probed, named, remembered.mac) {
        Ok((board, mac)) => return Ok(Found::Update { board, mac }),
        Err(refusal) => refusal,
    };
    let silent = setup::blank_candidates(&probed, named.map(|(_, spec)| spec), remembered.mac);
    if silent.is_empty() { Err(refusal) } else { Ok(Found::SetUp(silent)) }
}

/// The ports that may be asked which device they are, out of the boards `found`: the one a
/// `--device` path names, else every CH343. A path that names no CH343 is refused here, before
/// anything is opened.
fn to_ask(
    found: &[PortCandidate],
    named: Option<(&str, &BridgeSpec)>,
) -> Result<Vec<PortCandidate>> {
    let ch343s: Vec<PortCandidate> =
        found.iter().filter(|board| could_be_a_bridge(board)).cloned().collect();
    let Some((given, spec @ BridgeSpec::Path(_))) = named else { return Ok(ch343s) };
    if let Some(board) = ch343s.iter().find(|board| matches(spec, board)) {
        return Ok(vec![board.clone()]);
    }
    // Listed from here, since `wartui ports` asks every port.
    let others = if ch343s.is_empty() {
        "None is plugged in".to_owned()
    } else {
        let paths: Vec<&str> = ch343s.iter().map(|board| board.path.as_str()).collect();
        format!("Those plugged in: {}", paths.join(", "))
    };
    bail!(
        "--device {given} does not name a USB serial port that could be the device, so nothing \
         was opened. {others}"
    )
}

/// Ask `candidates` which device each is, none of them twice.
///
/// When the remembered device is wanted, by naming nothing or its whole address, its port is asked
/// first, and the others only if it does not answer there. The end of an address asks them all,
/// since another device may share it.
async fn ask(
    ports: &Arc<dyn Ports>,
    mut candidates: Vec<PortCandidate>,
    named: Option<&BridgeSpec>,
    remembered: &config::Bridge,
) -> Vec<Probed> {
    let wanted = remembered.mac.filter(|mac| match named {
        None => true,
        Some(BridgeSpec::Mac(address)) => address == mac,
        Some(BridgeSpec::Path(_) | BridgeSpec::Tail(_)) => false,
    });
    let known = wanted.and_then(|_| {
        candidates.iter().position(|board| is_remembered_port(board, remembered.serial.as_deref()))
    });
    let mut probed = Vec::new();
    if let Some(at) = known {
        let first = probe(ports, candidates.remove(at)).await;
        let answered = first.mac == wanted;
        probed.push(first);
        if answered {
            return probed;
        }
    }
    probed.extend(probe_all(ports, &candidates).await);
    probed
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
    p4::run(args, p4::Target::Bluetooth { bridge, memory }).await
}

/// Remember the flashed board as the device, unless `--device` named it, saying so when that
/// fails.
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
/// `remember = false`.
fn remember_flashed(path: &Path, mac: Mac, serial: Option<String>) -> Result<()> {
    let mut config = config::load_at(path)?;
    if config.bridge.remember == Some(false) {
        return Ok(());
    }
    // Another board's Bluetooth address would connect the old bridge first.
    if config.bridge.mac != Some(mac) {
        config.bridge.bluetooth_address = None;
    }
    config.bridge.mac = Some(mac);
    config.bridge.serial = serial;
    config::save(path, &config)
}

/// Whether `spec` names `board`: its path, or the address it answered with.
fn names(spec: &BridgeSpec, board: &Probed) -> bool {
    match spec {
        BridgeSpec::Path(_) => matches(spec, &board.candidate),
        BridgeSpec::Mac(_) | BridgeSpec::Tail(_) => {
            board.mac.is_some_and(|address| spec.matches_address(&address))
        }
    }
}

/// The one board to flash, and the address it answered with, out of the CH343s `probed`.
/// `candidates` is every fleet board attached. Reads nothing and opens nothing. A path that stays
/// silent is refused here, and [`find`] goes on to offer it the setup.
///
/// `named` is `--device` as typed and as matched; `remembered` is the device in `wartui.toml`.
fn target(
    candidates: &[PortCandidate],
    probed: &[Probed],
    named: Option<(&str, &BridgeSpec)>,
    remembered: Option<Mac>,
) -> Result<(PortCandidate, Mac)> {
    // Everything chosen below is chosen from the CH343s that answered: bridge firmware never
    // goes anywhere else.
    let bridges: Vec<&Probed> = probed.iter().filter(|board| board.mac.is_some()).collect();
    let chosen = match named {
        Some((given, spec)) => {
            let named: Vec<&Probed> =
                bridges.iter().copied().filter(|board| names(spec, board)).collect();
            match named.as_slice() {
                [only] => *only,
                [] => bail!(
                    "--device {given} matches no attached wartui device. `wartui ports` asks each \
                     USB serial port which device it is; name the device by its address"
                ),
                several => bail!(
                    "--device {given} matches {} attached wartui devices: {}. Name the device by \
                     more of its address",
                    several.len(),
                    several.iter().map(|board| board.label()).collect::<Vec<_>>().join(", ")
                ),
            }
        }
        None => match (remembered, bridges.as_slice()) {
            (Some(wanted), _) => {
                bridges.iter().copied().find(|board| board.mac == Some(wanted)).ok_or_else(
                    || {
                        let state = if candidates.iter().any(|board| board.mac() == Some(wanted)) {
                            "is attached but is not a wartui device"
                        } else {
                            "did not answer on any USB serial port"
                        };
                        anyhow!(
                            "the remembered device {} {state}. Name the device to update with \
                             --device (`wartui ports` lists each board's address)",
                            mac::full(&wanted)
                        )
                    },
                )?
            }
            (None, [only]) => *only,
            (None, []) => bail!(
                "no wartui device answered, and no silent USB serial port is plugged in for \
                 update-device to set up. See {}",
                RECOVERY_ADDRESS
            ),
            (None, several) => bail!(
                "{} wartui devices are attached and none is remembered: {}. Name the one to update \
                 with --device (`wartui ports` lists each board's address)",
                several.len(),
                several.iter().map(|board| board.label()).collect::<Vec<_>>().join(", "),
            ),
        },
    };
    let mac = chosen.mac.expect("only boards that answered are chosen");
    Ok((chosen.candidate.clone(), mac))
}

#[cfg(test)]
mod tests {
    use wartui_bridge::ports::is_ch343;

    use super::super::testing::{BRIDGE_MAC, FakePorts, NODE_MAC, board, bridge, ch343, silent};
    use super::*;
    use crate::text::jargon_in;

    /// Another device, and one whose address ends as [`BRIDGE_MAC`] does.
    const OTHER_MAC: Mac = [0x02, 0x00, 0x5E, 0x10, 0x71, 0xF4];
    const TWIN_MAC: Mac = [0x02, 0x00, 0x5E, 0x20, 0x44, 0xC0];

    #[test]
    fn flash_bridge_names_file_without_its_error_when_device_is_not_remembered() {
        let saved = Unremembered::Unsaved(PathBuf::from("/home/op/wartui.toml"));
        let text = unremembered_text(BRIDGE_MAC, &saved);
        assert!(text.ends_with("will not open it first: /home/op/wartui.toml could not be saved"));
        let text = unremembered_text(BRIDGE_MAC, &Unremembered::Nowhere);
        assert!(text.ends_with("there is no default location for it; use --config"), "{text}");
        assert_eq!(crate::text::poisoned(&text), None, "{text}");
    }

    fn named(given: &str) -> (&str, BridgeSpec) {
        (given, spec(given))
    }

    /// Every fleet board as `discover_ports` lists it: the nodes, then each probed CH343.
    fn listed(nodes: &[PortCandidate], probed: &[Probed]) -> Vec<PortCandidate> {
        nodes.iter().cloned().chain(probed.iter().map(|board| board.candidate.clone())).collect()
    }

    #[test]
    fn flash_bridge_targets_named_board_when_bridge_answers() {
        let mut p4 = bridge("/dev/ttyACM0", &BRIDGE_MAC);
        p4.candidate.path =
            "/dev/serial/by-id/usb-1a86_USB_Single_Serial_AAAAAAAAAA-if00".to_owned();
        let probed = [p4.clone()];
        let found = listed(&[board("/dev/ttyACM1", Some(&NODE_MAC))], &probed);
        for given in ["02:00:5e:10:44:c0", p4.candidate.path.as_str(), "/dev/ttyACM0"] {
            let (given, spec) = named(given);
            let chosen = target(&found, &probed, Some((given, &spec)), Some(NODE_MAC)).unwrap();
            assert_eq!(chosen, (p4.candidate.clone(), BRIDGE_MAC));
        }
    }

    #[test]
    fn flash_bridge_refuses_run_when_named_bridge_matches_no_board() {
        let probed = [bridge("/dev/ttyACM1", &NODE_MAC)];
        let found = listed(&[], &probed);
        let (given, spec) = named("02:00:5E:10:44:C0");
        let error = target(&found, &probed, Some((given, &spec)), None).unwrap_err().to_string();
        assert!(error.contains("--device 02:00:5E:10:44:C0"), "{error}");
        assert!(error.contains("wartui ports"), "{error}");
    }

    #[test]
    fn flash_bridge_refuses_run_when_named_board_is_not_a_p4_bridge() {
        // Attached, and the operator's own choice, but bridge firmware over a node takes it out
        // of the fleet.
        let probed = [bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let found = listed(&[board("/dev/ttyACM0", Some(&NODE_MAC))], &probed);
        for given in ["02:00:5E:10:A1:B0", "A1:B0", "/dev/ttyACM0"] {
            let (given, spec) = named(given);
            let error =
                target(&found, &probed, Some((given, &spec)), None).unwrap_err().to_string();
            assert!(error.contains("matches no attached wartui device"), "{error}");
        }
    }

    #[test]
    fn flash_bridge_refuses_named_path_when_its_ch343_does_not_answer() {
        let probed = [silent("/dev/ttyACM0")];
        let (given, spec) = named("/dev/ttyACM0");
        let error = target(&listed(&[], &probed), &probed, Some((given, &spec)), None);
        assert!(error.unwrap_err().to_string().contains("matches no attached wartui device"));
    }

    #[test]
    fn flash_bridge_targets_named_board_when_its_last_octets_match_one_board() {
        let probed = [bridge("/dev/ttyACM0", &NODE_MAC), bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let (given, spec) = named("44:c0");
        let chosen = target(&listed(&[], &probed), &probed, Some((given, &spec)), None).unwrap();
        assert_eq!(chosen.0, probed[1].candidate);
    }

    #[test]
    fn flash_bridge_refuses_run_when_named_tail_matches_several_boards() {
        // A guess between two bridges ending the same way is never made.
        let twin = [0x02, 0x00, 0x5E, 0x20, 0x44, 0xC0];
        let probed = [bridge("/dev/ttyACM0", &twin), bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let (given, spec) = named("44:C0");
        let found = listed(&[], &probed);
        let error = target(&found, &probed, Some((given, &spec)), Some(BRIDGE_MAC))
            .unwrap_err()
            .to_string();
        assert!(error.contains("--device 44:C0 matches 2 attached wartui devices"), "{error}");
        assert!(
            error.contains(&mac::full(&BRIDGE_MAC).to_string())
                && error.contains(&mac::full(&twin).to_string()),
            "{error}"
        );
    }

    #[test]
    fn flash_bridge_targets_remembered_board_when_several_answer() {
        let probed = [bridge("/dev/ttyACM0", &NODE_MAC), bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let chosen = target(&listed(&[], &probed), &probed, None, Some(BRIDGE_MAC)).unwrap();
        assert_eq!(chosen, (probed[1].candidate.clone(), BRIDGE_MAC));
    }

    #[test]
    fn flash_bridge_targets_only_board_when_nothing_is_known() {
        let probed = [bridge("/dev/ttyACM0", &BRIDGE_MAC)];
        let (chosen, mac) = target(&listed(&[], &probed), &probed, None, None).unwrap();
        assert_eq!((&chosen, mac), (&probed[0].candidate, BRIDGE_MAC));
        assert!(is_ch343(&chosen));
    }

    #[test]
    fn flash_bridge_passes_over_ch343_when_it_does_not_answer() {
        // A blank P4, or something else behind a CH343, beside the bridge.
        let probed = [silent("/dev/ttyACM0"), bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let chosen = target(&listed(&[], &probed), &probed, None, None).unwrap();
        assert_eq!(chosen.0, probed[1].candidate);
    }

    #[test]
    fn flash_bridge_targets_p4_bridge_when_a_node_is_also_attached() {
        // The node sorts first and is an ordinary sight on the desk. It blocks nothing.
        let probed = [bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let found = listed(&[board("/dev/ttyACM0", Some(&NODE_MAC))], &probed);
        assert_eq!(target(&found, &probed, None, None).unwrap().0, probed[0].candidate);
    }

    #[test]
    fn flash_bridge_refuses_run_when_remembered_bridge_does_not_answer() {
        // The one bridge present is known not to be the bridge.
        let probed = [bridge("/dev/ttyACM0", &BRIDGE_MAC)];
        let absent = [0x02, 0x00, 0x5E, 0x10, 0x00, 0x08];
        let error = target(&listed(&[], &probed), &probed, None, Some(absent)).unwrap_err();
        let error = error.to_string();
        assert!(error.contains("did not answer on any USB serial port"), "{error}");
        assert!(error.contains(&mac::full(&absent).to_string()), "{error}");
        assert!(error.contains("--device"), "{error}");
    }

    #[test]
    fn flash_bridge_refuses_run_when_remembered_board_is_a_node() {
        // Attached, and remembered, and still not a P4 bridge. The P4 bridge beside it is not
        // taken in its place.
        let probed = [bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let found = listed(&[board("/dev/ttyACM0", Some(&NODE_MAC))], &probed);
        let error = target(&found, &probed, None, Some(NODE_MAC)).unwrap_err().to_string();
        assert!(error.contains("is attached but is not a wartui device"), "{error}");
        assert!(error.contains(&mac::full(&NODE_MAC).to_string()), "{error}");
        assert!(error.contains("--device"), "{error}");
    }

    #[test]
    fn flash_bridge_targets_remembered_board_when_nodes_are_beside_it() {
        let probed = [bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let found = listed(&[board("/dev/ttyACM0", Some(&NODE_MAC))], &probed);
        assert_eq!(target(&found, &probed, None, Some(BRIDGE_MAC)).unwrap().1, BRIDGE_MAC);
    }

    #[test]
    fn flash_bridge_refuses_run_when_several_answer_and_none_known() {
        let probed = [bridge("/dev/ttyACM0", &BRIDGE_MAC), bridge("/dev/ttyACM1", &NODE_MAC)];
        let error = target(&listed(&[], &probed), &probed, None, None).unwrap_err().to_string();
        assert!(
            error.contains(&mac::full(&BRIDGE_MAC).to_string())
                && error.contains(&mac::full(&NODE_MAC).to_string()),
            "{error}"
        );
        assert!(error.contains("--device"), "{error}");
    }

    #[test]
    fn flash_bridge_refuses_run_when_no_board_is_attached() {
        let error = target(&[], &[], None, None).unwrap_err().to_string();
        assert!(error.contains("no wartui device answered"), "{error}");
        assert!(error.contains(RECOVERY_ADDRESS), "{error}");
    }

    #[test]
    fn flash_bridge_refuses_target_when_only_nodes_and_silent_ch343s_are_attached() {
        // `target` alone refuses; `run` hands this refusal to the setup, which takes the silent
        // CH343.
        let probed = [silent("/dev/ttyACM1")];
        let found = listed(&[board("/dev/ttyACM0", Some(&NODE_MAC))], &probed);
        let error = target(&found, &probed, None, None).unwrap_err().to_string();
        assert!(error.contains("no wartui device answered"), "{error}");
        assert!(error.contains(RECOVERY_ADDRESS), "{error}");
    }

    /// A node on `device`, which no search for the device opens.
    fn node(device: &str) -> Probed {
        Probed { candidate: board(device, Some(&NODE_MAC)), opened: false, mac: None }
    }

    /// The `[device]` table that remembers [`BRIDGE_MAC`] on the CH343 listed at `device`.
    fn remembered_on(device: &str) -> config::Bridge {
        config::Bridge {
            mac: Some(BRIDGE_MAC),
            serial: ch343(device).serial,
            ..config::Bridge::default()
        }
    }

    /// [`find`] over `ports`, with `--device` matched as [`run`] matches it.
    async fn find_among(
        ports: &Arc<FakePorts>,
        given: Option<&str>,
        remembered: &config::Bridge,
    ) -> Result<Found> {
        let ports: Arc<dyn Ports> = ports.clone();
        let named = given.map(|given| (given, canonical(spec(given))));
        find(&ports, named.as_ref().map(|(given, spec)| (*given, spec)), remembered).await
    }

    /// What [`find`] returns for a `board` that answered.
    fn update(board: &Probed) -> Found {
        Found::Update { board: board.candidate.clone(), mac: board.mac.unwrap() }
    }

    #[tokio::test]
    async fn flash_bridge_asks_only_named_port_when_several_are_attached() {
        // Asking writes into the port, which disturbs a board another program is using.
        let named = bridge("/dev/ttyACM1", &OTHER_MAC);
        let ports = FakePorts::new([
            bridge("/dev/ttyACM0", &BRIDGE_MAC),
            named.clone(),
            silent("/dev/ttyACM2"),
        ]);
        let remembered = remembered_on("/dev/ttyACM0");
        let found = find_among(&ports, Some("/dev/ttyACM1"), &remembered).await.unwrap();
        assert_eq!(ports.opened(), ["/dev/ttyACM1"]);
        assert_eq!(found, update(&named));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn flash_bridge_asks_only_named_port_when_path_is_a_link() {
        let dir = tempfile::tempdir().unwrap();
        // macOS keeps its temporary directory behind a link of its own.
        let dir = dir.path().canonicalize().unwrap();
        let device = dir.join("ttyACM1");
        std::fs::write(&device, "").unwrap();
        let [listed, other] = ["by-id", "another"].map(|name| {
            let link = dir.join(name);
            std::os::unix::fs::symlink(&device, &link).unwrap();
            link.to_str().unwrap().to_owned()
        });
        let mut named = bridge(device.to_str().unwrap(), &BRIDGE_MAC);
        named.candidate.path = listed.clone();
        for given in [&listed, &other] {
            let ports = FakePorts::new([bridge("/dev/ttyACM0", &OTHER_MAC), named.clone()]);
            let found = find_among(&ports, Some(given), &config::Bridge::default()).await.unwrap();
            assert_eq!(ports.opened(), [listed.as_str()], "{given}");
            assert_eq!(found, update(&named), "{given}");
        }
    }

    #[tokio::test]
    async fn flash_bridge_offers_only_named_port_for_setup_when_it_is_silent() {
        let named = silent("/dev/ttyACM1");
        let ports = FakePorts::new([
            bridge("/dev/ttyACM0", &BRIDGE_MAC),
            named.clone(),
            silent("/dev/ttyACM2"),
        ]);
        let remembered = remembered_on("/dev/ttyACM0");
        let found = find_among(&ports, Some("/dev/ttyACM1"), &remembered).await.unwrap();
        assert_eq!(ports.opened(), ["/dev/ttyACM1"]);
        assert_eq!(found, Found::SetUp(vec![named.candidate]));
    }

    #[tokio::test]
    async fn flash_bridge_opens_nothing_when_path_names_no_possible_device() {
        // A node's path, and one nothing is attached at.
        for given in ["/dev/ttyACM0", "/dev/ttyACM7"] {
            let ports = FakePorts::new([
                node("/dev/ttyACM0"),
                bridge("/dev/ttyACM1", &BRIDGE_MAC),
                silent("/dev/ttyACM2"),
            ]);
            let refused = find_among(&ports, Some(given), &remembered_on("/dev/ttyACM1")).await;
            assert!(ports.opened().is_empty(), "{given}: {:?}", ports.opened());
            let text = refused.unwrap_err().to_string();
            assert!(text.contains(&format!("--device {given} does not name")), "{text}");
            assert!(text.contains("Those plugged in: /dev/ttyACM1, /dev/ttyACM2"), "{text}");
            assert_eq!(jargon_in(&text), None, "{text}");
        }
    }

    #[tokio::test]
    async fn flash_bridge_says_none_is_plugged_in_when_path_names_the_only_node() {
        let ports = FakePorts::new([node("/dev/ttyACM0")]);
        let refused = find_among(&ports, Some("/dev/ttyACM0"), &config::Bridge::default()).await;
        assert!(ports.opened().is_empty(), "{:?}", ports.opened());
        let text = refused.unwrap_err().to_string();
        assert!(text.contains("None is plugged in"), "{text}");
        assert_eq!(jargon_in(&text), None, "{text}");
    }

    #[tokio::test]
    async fn flash_bridge_asks_every_ch343_when_named_by_the_end_of_an_address() {
        // The remembered device's ending too: only asking them all shows whether another shares it.
        for (given, at) in [("71:F4", 1), ("44:C0", 2)] {
            let boards = [
                node("/dev/ttyACM0"),
                bridge("/dev/ttyACM1", &OTHER_MAC),
                bridge("/dev/ttyACM2", &BRIDGE_MAC),
            ];
            let ports = FakePorts::new(boards.clone());
            let remembered = remembered_on("/dev/ttyACM2");
            let found = find_among(&ports, Some(given), &remembered).await.unwrap();
            assert_eq!(ports.opened(), ["/dev/ttyACM1", "/dev/ttyACM2"], "{given}");
            assert_eq!(found, update(&boards[at]), "{given}");
        }
    }

    #[tokio::test]
    async fn flash_bridge_refuses_shared_ending_when_one_is_the_remembered_device() {
        let ports = FakePorts::new([
            bridge("/dev/ttyACM0", &BRIDGE_MAC),
            bridge("/dev/ttyACM1", &TWIN_MAC),
        ]);
        let refused = find_among(&ports, Some("44:C0"), &remembered_on("/dev/ttyACM0")).await;
        let text = refused.unwrap_err().to_string();
        assert!(text.contains("--device 44:C0 matches 2 attached wartui devices"), "{text}");
        assert_eq!(ports.opened(), ["/dev/ttyACM0", "/dev/ttyACM1"]);
    }

    #[tokio::test]
    async fn flash_bridge_asks_every_ch343_when_another_address_is_named() {
        let other = bridge("/dev/ttyACM1", &OTHER_MAC);
        let ports = FakePorts::new([bridge("/dev/ttyACM0", &BRIDGE_MAC), other.clone()]);
        let remembered = remembered_on("/dev/ttyACM0");
        let found = find_among(&ports, Some("02:00:5E:10:71:F4"), &remembered).await.unwrap();
        assert_eq!(ports.opened(), ["/dev/ttyACM0", "/dev/ttyACM1"]);
        assert_eq!(found, update(&other));
    }

    #[tokio::test]
    async fn flash_bridge_asks_every_ch343_when_nothing_is_named_or_remembered() {
        let only = bridge("/dev/ttyACM2", &BRIDGE_MAC);
        let ports = FakePorts::new([node("/dev/ttyACM0"), silent("/dev/ttyACM1"), only.clone()]);
        let found = find_among(&ports, None, &config::Bridge::default()).await.unwrap();
        assert_eq!(ports.opened(), ["/dev/ttyACM1", "/dev/ttyACM2"]);
        assert_eq!(found, update(&only));
    }

    /// The ways to mean the remembered device: naming nothing, and its whole address.
    const REMEMBERED: [Option<&str>; 2] = [None, Some("02:00:5E:10:44:C0")];

    #[tokio::test]
    async fn flash_bridge_asks_only_remembered_port_when_it_answers() {
        let known = bridge("/dev/ttyACM1", &BRIDGE_MAC);
        for given in REMEMBERED {
            let ports = FakePorts::new([
                bridge("/dev/ttyACM0", &OTHER_MAC),
                known.clone(),
                silent("/dev/ttyACM2"),
            ]);
            let remembered = remembered_on("/dev/ttyACM1");
            let found = find_among(&ports, given, &remembered).await.unwrap();
            assert_eq!(ports.opened(), ["/dev/ttyACM1"], "{given:?}");
            assert_eq!(found, update(&known), "{given:?}");
        }
    }

    #[tokio::test]
    async fn flash_bridge_asks_each_other_port_once_when_remembered_port_is_not_the_device() {
        // Silent, or another board on its adapter: the device answers on another port.
        let moved = bridge("/dev/ttyACM2", &BRIDGE_MAC);
        for port in [silent("/dev/ttyACM1"), bridge("/dev/ttyACM1", &OTHER_MAC)] {
            for given in REMEMBERED {
                let ports = FakePorts::new([silent("/dev/ttyACM0"), port.clone(), moved.clone()]);
                let remembered = remembered_on("/dev/ttyACM1");
                let found = find_among(&ports, given, &remembered).await.unwrap();
                let asked = ["/dev/ttyACM1", "/dev/ttyACM0", "/dev/ttyACM2"];
                assert_eq!(ports.opened(), asked, "{given:?}: {port:?}");
                assert_eq!(found, update(&moved), "{given:?}: {port:?}");
            }
        }
    }

    #[tokio::test]
    async fn flash_bridge_refuses_run_when_remembered_device_answers_on_no_port() {
        // Every port is asked before the refusal says so, and no silent one is set up.
        let ports = FakePorts::new([bridge("/dev/ttyACM0", &OTHER_MAC), silent("/dev/ttyACM1")]);
        let refused = find_among(&ports, None, &remembered_on("/dev/ttyACM1")).await;
        assert_eq!(ports.opened(), ["/dev/ttyACM1", "/dev/ttyACM0"]);
        let text = refused.unwrap_err().to_string();
        assert!(text.contains("did not answer on any USB serial port"), "{text}");
    }

    #[test]
    fn flash_bridge_remembers_flashed_board_when_file_holds_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wartui.toml");
        let text = "excluded-ssids = [\"HomeNet\"]\n[device]\nmac = \"02:00:5E:10:A1:B0\"\n";
        std::fs::write(&path, text).unwrap();

        remember_flashed(&path, BRIDGE_MAC, Some("AAAAAAAAAA".to_owned())).unwrap();

        let saved = config::load(Some(&path)).unwrap();
        assert_eq!(saved.bridge.mac, Some(BRIDGE_MAC), "the new device replaces the old");
        assert_eq!(saved.bridge.serial.as_deref(), Some("AAAAAAAAAA"), "with its port");
        assert_eq!(saved.excluded_ssids, ["HomeNet"], "the rest is kept");
    }

    #[test]
    fn flash_bridge_drops_bluetooth_address_when_flashed_board_is_another() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wartui.toml");
        let text = "[device]\nmac = \"02:00:5E:10:A1:B0\"\nbluetooth-address = \"02:00:5E:10:A1:B1\"\n\
                    link = \"bluetooth\"\n";
        std::fs::write(&path, text).unwrap();

        remember_flashed(&path, BRIDGE_MAC, None).unwrap();

        let saved = config::load(Some(&path)).unwrap();
        assert_eq!(saved.bridge.bluetooth_address, None, "the old board's");
        assert_eq!(saved.bridge.link, Some(config::Link::Bluetooth), "the link is kept");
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
