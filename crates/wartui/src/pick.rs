//! Which wartui device an update goes to, and the questions asked before it: the half that
//! `update-device` and `update-nodes` share.
//!
//! **An operator at the terminal chooses among every device that answers.** With no `--device`,
//! each USB serial port that could be a device is asked which one it is (`serial::probe`). One
//! that answers is taken without a list, since the confirmation that follows names it. Several are
//! a numbered list. The device remembered in `wartui.toml` goes first and is the default; when it
//! did not answer, that is said and nothing is the default, so Enter never picks a device the
//! operator did not mean. Asking opens a port and writes into it, which disturbs a board another
//! program is using, and only the operator can say whether that matters less than the choice.
//!
//! **With nobody to choose, nothing is guessed.** Under `--yes`, or with no terminal, the target is
//! the remembered device, which must answer, else, with none remembered, the only device that
//! answered. Its port is asked first, found by the adapter's serial number, and the others only
//! when it does not answer there. A remembered device that does not answer is a refusal even when
//! another does: that board is known not to be the device. Several and none remembered is a refusal
//! that lists them.
//!
//! **`--device` settles it for `update-device`, at the terminal or not.** A path is the only port
//! asked, and one that names no CH343 opens nothing. The remembered device's whole address is asked
//! for on its own port first. Any other address, and the end of one, asks every CH343: another
//! device may share an ending, even the remembered device's, and stopping at the first match would
//! update one of the two on a guess. `update-nodes` leaves a `--device` to the transport.
//!
//! **Only a CH343 that answered can be chosen**, so a node beside a device blocks nothing and is
//! never picked. The listing still holds every fleet board, since a remembered address that a node
//! carries has to be told apart from one that is absent. The ports that stayed silent are handed
//! back with the refusal, for `update-device` to offer its setup (`crate::flash`).
//!
//! **A link is kept read while its question waits** ([`confirmed`]): a device whose host stops
//! reading fills its queue, and one unplugged meanwhile must be noticed before the update rather
//! than by it.

use std::io::{self, BufRead, IsTerminal, Write};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use wartui_app::ops::park;
use wartui_bridge::pipe::Ports;
use wartui_bridge::ports::{PortCandidate, could_be_a_bridge};
use wartui_bridge::serial::{Probed, discover_ports, is_remembered_port, probe, probe_all};
use wartui_bridge::spec::BridgeSpec;
use wartui_bridge::{BridgeCore, LinkHandle, RECOVERY_ADDRESS};
use wartui_proto::bus::Version;
use wartui_proto::mac::{self, Mac};

use crate::config;
use crate::flash::matches;

/// Why an update that must ask is refused with no terminal.
pub(crate) const NOBODY_ANSWERS: &str =
    "standard input is not a terminal, so nothing can answer; pass --yes to update";

/// What is said when the operator declines, or the input ends.
pub(crate) const NOTHING_UPDATED: &str = "nothing updated";

/// A device that answered on its USB serial port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Device {
    /// The port it answered on.
    pub(crate) board: PortCandidate,
    /// The address it answered with.
    pub(crate) mac: Mac,
    /// The firmware it runs.
    version: Version,
}

impl Device {
    /// The device that answered on the port `probed`, if one did.
    fn of(probed: &Probed) -> Option<Self> {
        let (mac, version) = probed.mac.zip(probed.version)?;
        Some(Self { board: probed.candidate.clone(), mac, version })
    }
}

/// The devices to choose among, the remembered one first.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Menu {
    devices: Vec<Device>,
    /// The first is the remembered device, and so the default.
    remembered_first: bool,
}

/// What asking the ports found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// This device alone, or the one named or remembered.
    One(Device),
    /// Several, for the operator to choose among.
    Several(Menu),
    /// None that may be taken, and why, with every port asked.
    Nobody { refusal: String, probed: Vec<Probed> },
}

/// What the choice came to.
#[derive(Debug)]
pub(crate) enum Picked {
    /// This device.
    Device(Device),
    /// The operator was shown the list and chose none.
    Declined,
    /// As [`Found::Nobody`].
    Nobody { refusal: String, probed: Vec<Probed> },
}

/// Choose the device among `ports`: `named` is `--device` as typed and as matched, `remembered` the
/// `[device]` table in `wartui.toml`, and `asks` whether an operator is there to choose.
///
/// Only a list installs a ctrl-c handler (`crate::interruptible`). One stays installed for the rest
/// of the process, and `update-device`'s setup, which follows no list, relies on ctrl-c ending the
/// process.
///
/// # Errors
/// The ports would not list, or a `--device` path names none that could be the device.
pub(crate) async fn pick(
    ports: &Arc<dyn Ports>,
    named: Option<(&str, &BridgeSpec)>,
    remembered: &config::Bridge,
    asks: bool,
) -> Result<Picked> {
    let (found, missing) = find(ports, named, remembered, asks).await?;
    if let Some(missing) = missing {
        println!("{missing}");
    }
    let menu = match found {
        Found::One(device) => return Ok(Picked::Device(device)),
        Found::Nobody { refusal, probed } => return Ok(Picked::Nobody { refusal, probed }),
        Found::Several(menu) => menu,
    };
    let chosen = tokio::task::spawn_blocking(move || {
        // Standard error is not locked (`confirm`).
        menu.ask(&mut io::stdin().lock(), &mut io::stderr())
    });
    let chosen = crate::interruptible(async { chosen.await.context("asking")? }).await?;
    Ok(chosen.map_or(Picked::Declined, Picked::Device))
}

/// [`pick`], short of putting a list to the operator: what was found, and what to say first of a
/// remembered device that is not among it.
pub(crate) async fn find(
    ports: &Arc<dyn Ports>,
    named: Option<(&str, &BridgeSpec)>,
    remembered: &config::Bridge,
    asks: bool,
) -> Result<(Found, Option<String>)> {
    let attached = discover_ports(ports.as_ref()).context("listing serial ports")?;
    let candidates = to_ask(&attached, named)?;
    let searching = (!candidates.is_empty()).then(Searching::start);
    let offers = asks && named.is_none();
    let probed = if offers {
        probe_all(ports, &candidates).await
    } else {
        ask(ports, candidates, named.map(|(_, spec)| spec), remembered).await
    };
    drop(searching);
    if offers && let Some((found, missing)) = offer(&attached, &probed, remembered.mac) {
        return Ok((found, missing));
    }
    Ok(match target(&attached, &probed, named, remembered.mac) {
        Ok(device) => (Found::One(device), None),
        Err(refusal) => (Found::Nobody { refusal: refusal.to_string(), probed }, None),
    })
}

/// What an operator may choose among the CH343s `probed`, and what to say first when the
/// `remembered` device is not one. `None` when no device answered.
fn offer(
    attached: &[PortCandidate],
    probed: &[Probed],
    remembered: Option<Mac>,
) -> Option<(Found, Option<String>)> {
    let mut devices: Vec<Device> = probed.iter().filter_map(Device::of).collect();
    // Stable, so the rest keep the order the ports list in.
    devices.sort_by_key(|device| Some(device.mac) != remembered);
    let remembered_first = devices.first().is_some_and(|first| Some(first.mac) == remembered);
    let missing =
        remembered.filter(|_| !remembered_first).map(|wanted| missing_text(attached, wanted));
    let found = match devices.len() {
        0 => return None,
        1 => Found::One(devices.remove(0)),
        _ => Found::Several(Menu { devices, remembered_first }),
    };
    Some((found, missing))
}

/// That the remembered device `wanted` did not answer, `attached` being every fleet board.
fn missing_text(attached: &[PortCandidate], wanted: Mac) -> String {
    let state = if attached.iter().any(|board| board.mac() == Some(wanted)) {
        "is attached but is not a wartui device"
    } else {
        "did not answer on any USB serial port"
    };
    format!("the remembered device {} {state}", mac::full(&wanted))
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

/// Whether `spec` names `board`: its path, or the address it answered with.
fn names(spec: &BridgeSpec, board: &Probed) -> bool {
    match spec {
        BridgeSpec::Path(_) => matches(spec, &board.candidate),
        BridgeSpec::Mac(_) | BridgeSpec::Tail(_) => {
            board.mac.is_some_and(|address| spec.matches_address(&address))
        }
    }
}

/// The one device to update out of the CH343s `probed`, where nobody chooses. `candidates` is
/// every fleet board attached. Reads nothing and opens nothing. A path that stays silent is refused
/// here, and `update-device` goes on to offer it the setup.
///
/// `named` is `--device` as typed and as matched; `remembered` is the device in `wartui.toml`.
fn target(
    candidates: &[PortCandidate],
    probed: &[Probed],
    named: Option<(&str, &BridgeSpec)>,
    remembered: Option<Mac>,
) -> Result<Device> {
    // Everything chosen below is chosen from the CH343s that answered: device firmware never
    // goes anywhere else.
    let bridges: Vec<&Probed> = probed.iter().filter(|board| board.mac.is_some()).collect();
    let labels = |boards: &[&Probed]| {
        boards.iter().map(|board| board.label()).collect::<Vec<_>>().join(", ")
    };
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
                    labels(several)
                ),
            }
        }
        None => match (remembered, bridges.as_slice()) {
            (Some(wanted), _) => {
                bridges.iter().copied().find(|board| board.mac == Some(wanted)).ok_or_else(
                    || {
                        anyhow!(
                            "{}. Name the device to update with --device (`wartui ports` lists \
                             each board's address)",
                            missing_text(candidates, wanted)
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
                labels(several),
            ),
        },
    };
    Device::of(chosen).context("the device named no firmware version")
}

impl Menu {
    /// The list, a line for each device under its number.
    fn lines(&self) -> Vec<String> {
        let port = |device: &Device| device.board.device.chars().count();
        let wide = self.devices.iter().map(port).max().unwrap_or(0);
        let mut lines = vec!["these wartui devices are connected:".to_owned()];
        for (at, Device { board, mac, version }) in self.devices.iter().enumerate() {
            let remembered = if at == 0 && self.remembered_first { "  remembered" } else { "" };
            let version = version.to_string();
            let line = format!(
                "{:>3}  {}  {:<wide$}  {version:<6}{remembered}",
                at + 1,
                mac::full(mac),
                board.device
            );
            lines.push(line.trim_end().to_owned());
        }
        lines
    }

    /// The device `answer` picks, if it names one: Enter alone takes the remembered device.
    fn chosen(&self, answer: &str) -> Option<&Device> {
        let answer = answer.trim();
        if answer.is_empty() {
            return self.devices.first().filter(|_| self.remembered_first);
        }
        let number: usize = answer.parse().ok()?;
        self.devices.get(number.checked_sub(1)?)
    }

    /// Print the list to `out` and ask until `input` names a device, or ends.
    fn ask(&self, input: &mut impl BufRead, out: &mut impl Write) -> Result<Option<Device>> {
        for line in self.lines() {
            writeln!(out, "{line}").context("writing the list")?;
        }
        let default = if self.remembered_first { " [1]" } else { "" };
        loop {
            let Some(answer) = answer(&format!("Which device?{default} "), input, out)? else {
                return Ok(None);
            };
            if let Some(device) = self.chosen(&answer) {
                return Ok(Some(device.clone()));
            }
            writeln!(out, "answer with a number from 1 to {}", self.devices.len())
                .context("writing the question")?;
        }
    }
}

/// The line `input` answers `question` with, or `None` when it has ended.
fn answer(
    question: &str,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> Result<Option<String>> {
    write!(out, "{question}").context("writing the question")?;
    out.flush().context("writing the question")?;
    let mut answer = String::new();
    if input.read_line(&mut answer).context("reading the answer")? == 0 {
        // Nothing was typed to end the question's line.
        writeln!(out).context("writing the question")?;
        return Ok(None);
    }
    Ok(Some(answer))
}

/// Whether `input` answers `question` with a yes. Anything else, its end included, is a no.
fn yes(question: &str, input: &mut impl BufRead, out: &mut impl Write) -> Result<bool> {
    let answer = answer(question, input, out)?.unwrap_or_default();
    Ok(matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}

/// Ask `question` on the terminal, as `confirm` in [`confirmed`]. The caller has made sure there is
/// one.
pub(crate) async fn confirm(question: String) -> Result<bool> {
    tokio::task::spawn_blocking(move || {
        // Each write locks standard error for itself alone. A ctrl-c abandons this thread in its
        // read, and a lock held there would block what `main` prints on its way out.
        yes(&question, &mut io::stdin().lock(), &mut io::stderr())
    })
    .await
    .context("asking")?
}

/// `link` once `confirm` has answered yes, kept read while it waits, or `None` for a no. Dropping
/// this drops the link, which `main` then closes.
///
/// # Errors
/// The device `label` is no longer the one the question was about: it is off the link, or has come
/// back on another image. Nothing was sent to it.
pub(crate) async fn confirmed(
    link: LinkHandle,
    label: &str,
    confirm: impl Future<Output = Result<bool>>,
) -> Result<Option<LinkHandle>> {
    let before = link.reached().copied();
    let parked = park(link);
    let yes = confirm.await?;
    let (link, _) = parked.resume().await?;
    if !yes {
        return Ok(None);
    }
    if !still_there(before.as_ref(), link.reached()) {
        bail!(
            "the device {label} disconnected, or restarted on other firmware, while the question \
             waited, so nothing was updated; run the command again"
        );
    }
    Ok(Some(link))
}

/// Whether the device reached `now` is the one reached `before`, on the image it ran then.
fn still_there(before: Option<&BridgeCore>, now: Option<&BridgeCore>) -> bool {
    before.zip(now).is_some_and(|(before, now)| {
        (before.mac, before.image, before.version) == (now.mac, now.image, now.version)
    })
}

/// `Searching for devices...` while ports are asked: on a terminal the line is cleared once it
/// drops, and otherwise it is an ordinary line.
#[derive(Debug)]
pub(crate) struct Searching {
    tty: bool,
}

impl Searching {
    pub(crate) fn start() -> Self {
        const TEXT: &str = "Searching for devices...";
        let tty = io::stdout().is_terminal();
        if tty {
            print!("{TEXT}");
            let _ = io::stdout().flush();
        } else {
            println!("{TEXT}");
        }
        Self { tty }
    }
}

impl Drop for Searching {
    fn drop(&mut self) {
        if self.tty {
            print!("\r\x1b[K");
            let _ = io::stdout().flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use wartui_bridge::ports::is_ch343;
    use wartui_bridge::{DisconnectCause, LinkEvent, link_pair};
    use wartui_proto::link::{BRIDGE_VERSION, BridgeToHost, End, Standing, Trial};

    use super::*;
    use crate::flash::canonical;
    use crate::flash::testing::{BRIDGE_MAC, FakePorts, NODE_MAC, board, bridge, ch343, silent};
    use crate::spec;
    use crate::text::jargon_in;

    /// Another device, and one whose address ends as [`BRIDGE_MAC`] does.
    const OTHER_MAC: Mac = [0x02, 0x00, 0x5E, 0x10, 0x71, 0xF4];
    const TWIN_MAC: Mac = [0x02, 0x00, 0x5E, 0x20, 0x44, 0xC0];

    fn named(given: &str) -> (&str, BridgeSpec) {
        (given, spec(given))
    }

    /// Every fleet board as `discover_ports` lists it: the nodes, then each probed CH343.
    fn listed(nodes: &[PortCandidate], probed: &[Probed]) -> Vec<PortCandidate> {
        nodes.iter().cloned().chain(probed.iter().map(|board| board.candidate.clone())).collect()
    }

    #[test]
    fn pick_targets_named_board_when_bridge_answers() {
        let mut p4 = bridge("/dev/ttyACM0", &BRIDGE_MAC);
        p4.candidate.path =
            "/dev/serial/by-id/usb-1a86_USB_Single_Serial_AAAAAAAAAA-if00".to_owned();
        let probed = [p4.clone()];
        let found = listed(&[board("/dev/ttyACM1", Some(&NODE_MAC))], &probed);
        for given in ["02:00:5e:10:44:c0", p4.candidate.path.as_str(), "/dev/ttyACM0"] {
            let (given, spec) = named(given);
            let chosen = target(&found, &probed, Some((given, &spec)), Some(NODE_MAC)).unwrap();
            assert_eq!(chosen, device(&p4));
        }
    }

    #[test]
    fn pick_refuses_run_when_named_bridge_matches_no_board() {
        let probed = [bridge("/dev/ttyACM1", &NODE_MAC)];
        let found = listed(&[], &probed);
        let (given, spec) = named("02:00:5E:10:44:C0");
        let error = target(&found, &probed, Some((given, &spec)), None).unwrap_err().to_string();
        assert!(error.contains("--device 02:00:5E:10:44:C0"), "{error}");
        assert!(error.contains("wartui ports"), "{error}");
    }

    #[test]
    fn pick_refuses_run_when_named_board_is_not_a_p4_bridge() {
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
    fn pick_refuses_named_path_when_its_ch343_does_not_answer() {
        let probed = [silent("/dev/ttyACM0")];
        let (given, spec) = named("/dev/ttyACM0");
        let error = target(&listed(&[], &probed), &probed, Some((given, &spec)), None);
        assert!(error.unwrap_err().to_string().contains("matches no attached wartui device"));
    }

    #[test]
    fn pick_targets_named_board_when_its_last_octets_match_one_board() {
        let probed = [bridge("/dev/ttyACM0", &NODE_MAC), bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let (given, spec) = named("44:c0");
        let chosen = target(&listed(&[], &probed), &probed, Some((given, &spec)), None).unwrap();
        assert_eq!(chosen, device(&probed[1]));
    }

    #[test]
    fn pick_refuses_run_when_named_tail_matches_several_boards() {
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
    fn pick_targets_remembered_board_when_several_answer() {
        let probed = [bridge("/dev/ttyACM0", &NODE_MAC), bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let chosen = target(&listed(&[], &probed), &probed, None, Some(BRIDGE_MAC)).unwrap();
        assert_eq!(chosen, device(&probed[1]));
    }

    #[test]
    fn pick_targets_only_board_when_nothing_is_known() {
        let probed = [bridge("/dev/ttyACM0", &BRIDGE_MAC)];
        let chosen = target(&listed(&[], &probed), &probed, None, None).unwrap();
        assert_eq!(chosen, device(&probed[0]));
        assert!(is_ch343(&chosen.board));
    }

    #[test]
    fn pick_passes_over_ch343_when_it_does_not_answer() {
        // A blank P4, or something else behind a CH343, beside the bridge.
        let probed = [silent("/dev/ttyACM0"), bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let chosen = target(&listed(&[], &probed), &probed, None, None).unwrap();
        assert_eq!(chosen, device(&probed[1]));
    }

    #[test]
    fn pick_targets_p4_bridge_when_a_node_is_also_attached() {
        // The node sorts first and is an ordinary sight on the desk. It blocks nothing.
        let probed = [bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let found = listed(&[board("/dev/ttyACM0", Some(&NODE_MAC))], &probed);
        assert_eq!(target(&found, &probed, None, None).unwrap(), device(&probed[0]));
    }

    #[test]
    fn pick_refuses_run_when_remembered_bridge_does_not_answer() {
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
    fn pick_refuses_run_when_remembered_board_is_a_node() {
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
    fn pick_targets_remembered_board_when_nodes_are_beside_it() {
        let probed = [bridge("/dev/ttyACM1", &BRIDGE_MAC)];
        let found = listed(&[board("/dev/ttyACM0", Some(&NODE_MAC))], &probed);
        assert_eq!(target(&found, &probed, None, Some(BRIDGE_MAC)).unwrap().mac, BRIDGE_MAC);
    }

    #[test]
    fn pick_refuses_run_when_several_answer_and_none_known() {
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
    fn pick_refuses_run_when_no_board_is_attached() {
        let error = target(&[], &[], None, None).unwrap_err().to_string();
        assert!(error.contains("no wartui device answered"), "{error}");
        assert!(error.contains(RECOVERY_ADDRESS), "{error}");
    }

    #[test]
    fn pick_refuses_target_when_only_nodes_and_silent_ch343s_are_attached() {
        // `target` alone refuses; `update-device` hands the silent CH343 to its setup.
        let probed = [silent("/dev/ttyACM1")];
        let found = listed(&[board("/dev/ttyACM0", Some(&NODE_MAC))], &probed);
        let error = target(&found, &probed, None, None).unwrap_err().to_string();
        assert!(error.contains("no wartui device answered"), "{error}");
        assert!(error.contains(RECOVERY_ADDRESS), "{error}");
    }

    /// A node on `device`, which no search for the device opens.
    fn node(device: &str) -> Probed {
        Probed {
            candidate: board(device, Some(&NODE_MAC)),
            refused: None,
            mac: None,
            version: None,
        }
    }

    /// The `[device]` table that remembers [`BRIDGE_MAC`] on the CH343 listed at `device`.
    fn remembered_on(device: &str) -> config::Bridge {
        config::Bridge {
            mac: Some(BRIDGE_MAC),
            serial: ch343(device).serial,
            ..config::Bridge::default()
        }
    }

    /// [`find`] over `ports` with nobody to choose, `--device` matched as `update-device` matches
    /// it.
    async fn find_among(
        ports: &Arc<FakePorts>,
        given: Option<&str>,
        remembered: &config::Bridge,
    ) -> Result<Found> {
        let ports: Arc<dyn Ports> = ports.clone();
        let named = given.map(|given| (given, canonical(spec(given))));
        let named = named.as_ref().map(|(given, spec)| (*given, spec));
        let (found, missing) = find(&ports, named, remembered, false).await?;
        assert_eq!(missing, None, "a refusal says it");
        Ok(found)
    }

    /// [`find`] over `ports` for an operator who named nothing.
    async fn offered(
        ports: &Arc<FakePorts>,
        remembered: &config::Bridge,
    ) -> (Found, Option<String>) {
        let ports: Arc<dyn Ports> = ports.clone();
        find(&ports, None, remembered, true).await.unwrap()
    }

    /// The refusal of a search that found nobody to update.
    fn refusal(found: Found) -> String {
        let Found::Nobody { refusal, .. } = found else { panic!("{found:?}") };
        refusal
    }

    /// The device that answered on `board`.
    fn device(board: &Probed) -> Device {
        Device::of(board).expect("it answered")
    }

    /// What [`find`] returns for a `board` it settled on.
    fn update(board: &Probed) -> Found {
        Found::One(device(board))
    }

    #[tokio::test]
    async fn pick_asks_only_named_port_when_several_are_attached() {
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
    async fn pick_asks_only_named_port_when_path_is_a_link() {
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
    async fn pick_hands_back_only_named_port_when_it_is_silent() {
        let named = silent("/dev/ttyACM1");
        let ports = FakePorts::new([
            bridge("/dev/ttyACM0", &BRIDGE_MAC),
            named.clone(),
            silent("/dev/ttyACM2"),
        ]);
        let remembered = remembered_on("/dev/ttyACM0");
        let found = find_among(&ports, Some("/dev/ttyACM1"), &remembered).await.unwrap();
        assert_eq!(ports.opened(), ["/dev/ttyACM1"]);
        let Found::Nobody { probed, .. } = found else { panic!("{found:?}") };
        assert_eq!(probed, [named], "the port `update-device` offers its setup");
    }

    #[tokio::test]
    async fn pick_opens_nothing_when_path_names_no_possible_device() {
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
    async fn pick_says_none_is_plugged_in_when_path_names_the_only_node() {
        let ports = FakePorts::new([node("/dev/ttyACM0")]);
        let refused = find_among(&ports, Some("/dev/ttyACM0"), &config::Bridge::default()).await;
        assert!(ports.opened().is_empty(), "{:?}", ports.opened());
        let text = refused.unwrap_err().to_string();
        assert!(text.contains("None is plugged in"), "{text}");
        assert_eq!(jargon_in(&text), None, "{text}");
    }

    #[tokio::test]
    async fn pick_asks_every_ch343_when_named_by_the_end_of_an_address() {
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
    async fn pick_refuses_shared_ending_when_one_is_the_remembered_device() {
        let ports = FakePorts::new([
            bridge("/dev/ttyACM0", &BRIDGE_MAC),
            bridge("/dev/ttyACM1", &TWIN_MAC),
        ]);
        let found = find_among(&ports, Some("44:C0"), &remembered_on("/dev/ttyACM0")).await;
        let text = refusal(found.unwrap());
        assert!(text.contains("--device 44:C0 matches 2 attached wartui devices"), "{text}");
        assert_eq!(ports.opened(), ["/dev/ttyACM0", "/dev/ttyACM1"]);
    }

    #[tokio::test]
    async fn pick_asks_every_ch343_when_another_address_is_named() {
        let other = bridge("/dev/ttyACM1", &OTHER_MAC);
        let ports = FakePorts::new([bridge("/dev/ttyACM0", &BRIDGE_MAC), other.clone()]);
        let remembered = remembered_on("/dev/ttyACM0");
        let found = find_among(&ports, Some("02:00:5E:10:71:F4"), &remembered).await.unwrap();
        assert_eq!(ports.opened(), ["/dev/ttyACM0", "/dev/ttyACM1"]);
        assert_eq!(found, update(&other));
    }

    #[tokio::test]
    async fn pick_asks_every_ch343_when_nothing_is_named_or_remembered() {
        let only = bridge("/dev/ttyACM2", &BRIDGE_MAC);
        let ports = FakePorts::new([node("/dev/ttyACM0"), silent("/dev/ttyACM1"), only.clone()]);
        let found = find_among(&ports, None, &config::Bridge::default()).await.unwrap();
        assert_eq!(ports.opened(), ["/dev/ttyACM1", "/dev/ttyACM2"]);
        assert_eq!(found, update(&only));
    }

    /// The ways to mean the remembered device: naming nothing, and its whole address.
    const REMEMBERED: [Option<&str>; 2] = [None, Some("02:00:5E:10:44:C0")];

    #[tokio::test]
    async fn pick_asks_only_remembered_port_when_it_answers() {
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
    async fn pick_asks_each_other_port_once_when_remembered_port_is_not_the_device() {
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
    async fn pick_refuses_run_when_remembered_device_answers_on_no_port() {
        // Every port is asked before the refusal says so, and no silent one is set up.
        let ports = FakePorts::new([bridge("/dev/ttyACM0", &OTHER_MAC), silent("/dev/ttyACM1")]);
        let found = find_among(&ports, None, &remembered_on("/dev/ttyACM1")).await;
        assert_eq!(ports.opened(), ["/dev/ttyACM1", "/dev/ttyACM0"]);
        let text = refusal(found.unwrap());
        assert!(text.contains("did not answer on any USB serial port"), "{text}");
    }

    /// The numbers and addresses the list for `menu` shows, and whether Enter picks.
    fn shown(menu: &Menu) -> (Vec<Mac>, bool) {
        (menu.devices.iter().map(|device| device.mac).collect(), menu.remembered_first)
    }

    #[tokio::test]
    async fn pick_lists_remembered_device_first_when_several_answer() {
        let ports = FakePorts::new([
            node("/dev/ttyACM0"),
            bridge("/dev/ttyACM1", &TWIN_MAC),
            silent("/dev/ttyACM2"),
            bridge("/dev/ttyACM3", &OTHER_MAC),
            bridge("/dev/ttyACM4", &BRIDGE_MAC),
        ]);
        let (found, missing) = offered(&ports, &remembered_on("/dev/ttyACM4")).await;
        let Found::Several(menu) = found else { panic!("{found:?}") };
        assert_eq!(shown(&menu), (vec![BRIDGE_MAC, TWIN_MAC, OTHER_MAC], true));
        assert_eq!(missing, None);
        let asked = ["/dev/ttyACM1", "/dev/ttyACM2", "/dev/ttyACM3", "/dev/ttyACM4"];
        assert_eq!(ports.opened(), asked, "every port but the node's");
    }

    #[tokio::test]
    async fn pick_lists_devices_without_default_when_remembered_one_does_not_answer() {
        let ports = FakePorts::new([
            bridge("/dev/ttyACM0", &TWIN_MAC),
            silent("/dev/ttyACM1"),
            bridge("/dev/ttyACM2", &OTHER_MAC),
        ]);
        let (found, missing) = offered(&ports, &remembered_on("/dev/ttyACM1")).await;
        let Found::Several(menu) = found else { panic!("{found:?}") };
        assert_eq!(shown(&menu), (vec![TWIN_MAC, OTHER_MAC], false));
        let missing = missing.expect("said first");
        let full = mac::full(&BRIDGE_MAC);
        let expected =
            format!("the remembered device {full} did not answer on any USB serial port");
        assert_eq!(missing, expected);
        assert_eq!(jargon_in(&missing), None, "{missing}");
    }

    #[tokio::test]
    async fn pick_lists_devices_without_default_when_none_is_remembered() {
        let ports = FakePorts::new([
            bridge("/dev/ttyACM0", &BRIDGE_MAC),
            bridge("/dev/ttyACM1", &OTHER_MAC),
        ]);
        let (found, missing) = offered(&ports, &config::Bridge::default()).await;
        let Found::Several(menu) = found else { panic!("{found:?}") };
        assert_eq!((shown(&menu), missing), ((vec![BRIDGE_MAC, OTHER_MAC], false), None));
    }

    #[tokio::test]
    async fn pick_takes_device_without_a_list_when_it_alone_answers() {
        let only = bridge("/dev/ttyACM1", &BRIDGE_MAC);
        let ports = FakePorts::new([silent("/dev/ttyACM0"), only.clone()]);
        for remembered in [config::Bridge::default(), remembered_on("/dev/ttyACM1")] {
            assert_eq!(offered(&ports, &remembered).await, (update(&only), None));
        }
    }

    #[tokio::test]
    async fn pick_says_remembered_device_is_missing_when_another_alone_answers() {
        let other = bridge("/dev/ttyACM1", &OTHER_MAC);
        // Absent, and remembered at an address a node carries.
        let ports = FakePorts::new([node("/dev/ttyACM0"), other.clone()]);
        let node = config::Bridge { mac: Some(NODE_MAC), ..config::Bridge::default() };
        for (remembered, state) in [
            (remembered_on("/dev/ttyACM9"), "did not answer on any USB serial port"),
            (node, "is attached but is not a wartui device"),
        ] {
            let (found, missing) = offered(&ports, &remembered).await;
            assert_eq!(found, update(&other));
            assert!(missing.expect("said first").ends_with(state), "{state}");
        }
    }

    #[tokio::test]
    async fn pick_refuses_as_without_a_terminal_when_nothing_answers() {
        // So `update-device` offers its setup in the same cases.
        let ports = FakePorts::new([silent("/dev/ttyACM0")]);
        for remembered in [config::Bridge::default(), remembered_on("/dev/ttyACM0")] {
            let (found, missing) = offered(&ports, &remembered).await;
            assert_eq!(found, find_among(&ports, None, &remembered).await.unwrap());
            let Found::Nobody { probed, .. } = found else { panic!("{found:?}") };
            assert_eq!((probed, missing), (vec![silent("/dev/ttyACM0")], None));
        }
    }

    #[tokio::test]
    async fn pick_refuses_to_guess_when_nobody_chooses_among_several() {
        let ports = FakePorts::new([
            bridge("/dev/ttyACM0", &BRIDGE_MAC),
            bridge("/dev/ttyACM1", &OTHER_MAC),
        ]);
        let text = refusal(find_among(&ports, None, &config::Bridge::default()).await.unwrap());
        assert!(text.contains("2 wartui devices are attached and none is remembered"), "{text}");
        assert_eq!(jargon_in(&text), None, "{text}");
    }

    /// Two devices, the first remembered or not.
    fn menu(remembered_first: bool) -> Menu {
        let devices = [
            bridge("/dev/ttyACM1", &BRIDGE_MAC),
            Probed { version: Some(Version::new(3, 10, 0)), ..bridge("/dev/ttyACM10", &OTHER_MAC) },
        ];
        let mut devices = devices.each_ref().map(device);
        devices[0].version = Version::new(3, 1, 0);
        Menu { devices: devices.into(), remembered_first }
    }

    #[test]
    fn pick_shows_address_port_and_version_when_listing_devices() {
        let lines = menu(true).lines();
        assert_eq!(
            lines,
            [
                "these wartui devices are connected:",
                "  1  02:00:5E:10:44:C0  /dev/ttyACM1   3.1.0   remembered",
                "  2  02:00:5E:10:71:F4  /dev/ttyACM10  3.10.0",
            ]
        );
        assert!(lines.iter().all(|line| line.chars().count() <= 58), "{lines:?}");
        assert!(menu(false).lines().iter().all(|line| !line.contains("remembered")));
    }

    /// What [`Menu::ask`] picks for the `typed` input, and what it wrote after the list.
    fn asked(menu: &Menu, typed: &str) -> (Option<Mac>, String) {
        let mut out = Vec::new();
        let chosen = menu.ask(&mut typed.as_bytes(), &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        let list = menu.lines().join("\n") + "\n";
        (chosen.map(|device| device.mac), out.strip_prefix(&list).unwrap().to_owned())
    }

    #[test]
    fn pick_takes_remembered_device_when_enter_is_pressed() {
        assert_eq!(asked(&menu(true), "\n"), (Some(BRIDGE_MAC), "Which device? [1] ".to_owned()));
        assert_eq!(asked(&menu(true), " 2 \n").0, Some(OTHER_MAC));
    }

    #[test]
    fn pick_asks_again_when_answer_names_no_device() {
        let again = "Which device? answer with a number from 1 to 2\n";
        let expected = format!("{}Which device? ", again.repeat(4));
        // Enter too, with nothing remembered to take.
        let typed = "\n0\n3\n/dev/ttyACM1\n1\n";
        assert_eq!(asked(&menu(false), typed), (Some(BRIDGE_MAC), expected));
    }

    #[test]
    fn pick_chooses_nothing_when_input_ends() {
        assert_eq!(asked(&menu(true), ""), (None, "Which device? [1] \n".to_owned()));
        assert_eq!(asked(&menu(false), "9\n").0, None);
    }

    #[test]
    fn pick_takes_only_a_yes_when_confirming() {
        for (typed, agreed) in [
            ("y\n", true),
            (" YES \n", true),
            ("\n", false),
            ("n\n", false),
            ("yep\n", false),
            ("", false),
        ] {
            let mut out = Vec::new();
            assert_eq!(
                yes("Update? ", &mut typed.as_bytes(), &mut out).unwrap(),
                agreed,
                "{typed}"
            );
            assert!(out.starts_with(b"Update? "));
        }
    }

    /// The core of the device at `mac` on the image `image`, `uptime_ms` after its boot.
    fn core(mac: Mac, image: u8, uptime_ms: u32) -> BridgeCore {
        BridgeCore {
            mac,
            image: Some([image; 32]),
            version: Version::new(BRIDGE_VERSION.major + 1, 0, 0),
            trial: Trial::Settled,
            uptime_ms,
            standing: Standing::Apart { older: End::Host },
        }
    }

    /// The link's report of a device this build reads only the core of.
    fn reached(core: BridgeCore) -> LinkEvent {
        LinkEvent::Incompatible { core, fresh: true }
    }

    /// A line the device says while the question waits.
    fn said() -> LinkEvent {
        LinkEvent::Message(BridgeToHost::Log { message: Default::default() })
    }

    fn dropped() -> LinkEvent {
        LinkEvent::Disconnected { reason: "gone".to_owned(), cause: DisconnectCause::Other }
    }

    /// [`confirmed`] over a link that brings `events` while the question waits, answered `agreed`.
    async fn after(events: Vec<LinkEvent>, agreed: bool) -> Result<Option<LinkHandle>> {
        let (mut link, plumbing) = link_pair();
        plumbing.events.send(reached(core(BRIDGE_MAC, 1, 400))).await.unwrap();
        link.recv().await.unwrap();
        let answer = async {
            for event in events {
                // Returns only while the link is read, once its queue is full.
                plumbing.events.send(event).await.unwrap();
            }
            while plumbing.events.capacity() < plumbing.events.max_capacity() {
                tokio::task::yield_now().await;
            }
            Ok(agreed)
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), confirmed(link, "44:C0", answer))
            .await
            .expect("the link is read while the question waits")
    }

    #[tokio::test]
    async fn pick_keeps_link_read_when_question_waits() {
        let events = (0..5_000).map(|_| said()).collect();
        let link = after(events, true).await.unwrap().expect("agreed");
        assert_eq!(link.reached(), Some(&core(BRIDGE_MAC, 1, 400)));
    }

    #[tokio::test]
    async fn pick_gives_link_back_when_device_returned_on_the_same_image() {
        let events = vec![dropped(), reached(core(BRIDGE_MAC, 1, 90))];
        assert!(after(events, true).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn pick_refuses_device_when_it_went_away_or_changed_while_question_waited() {
        for events in [
            vec![dropped()],
            vec![dropped(), reached(core(BRIDGE_MAC, 2, 90))],
            vec![dropped(), reached(core(OTHER_MAC, 1, 90))],
        ] {
            let text = after(events, true).await.unwrap_err().to_string();
            assert!(text.contains("the device 44:C0 disconnected"), "{text}");
            assert!(text.contains("nothing was updated"), "{text}");
            assert_eq!(crate::text::poisoned(&text), None, "{text}");
        }
    }

    #[tokio::test]
    async fn pick_returns_no_link_when_operator_declines() {
        assert!(after(Vec::new(), false).await.unwrap().is_none());
        // Gone or not, nothing was going to be sent.
        assert!(after(vec![dropped()], false).await.unwrap().is_none());
    }
}
