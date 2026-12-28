//! Hak5's `pineapd`, moved off the Pager's USB-A port for the length of a capture or of Map on
//! Home, and its 6 GHz radio held to 6 GHz when a capture asks.
//!
//! **`pineapd` reads a GPS on the USB-A port by default**, and opens whatever is there. With the
//! device plugged in it holds the device's tty, cycles its baud rate and takes a share of the
//! stream (`docs/pager-findings.md` § "Hak5's `pineapd` reads the bridge's port"), and a GPS
//! receiver there is its to read. Stopping it does not hold, since procd respawns it. Turning its
//! GPS off does: [`gps_off`] sets `pineapgps` to `0`, and [`gps_back`] sets the value [`read`]
//! found.
//!
//! **`pineapd` hops every band of its 6 GHz radio**, 95 channels at 200 ms, so a 6 GHz channel
//! comes round every 20 s (`docs/pager-findings.md` § "6 GHz Wi-Fi from the Pager's radio"). For a
//! capture in prefer 6 GHz, [`narrow`] sets that interface's `bands` to `6`, 59 channels, and
//! [`restore`] gives the value [`survey`] found back. Only the interface whose radio lists 6 GHz is
//! narrowed: `wlan0mon`'s radio hears 2.4 GHz alone, and keeps its bands. Only an interface whose
//! `bands` lists `6` is narrowed, since one that does not is the operator's choice, and one whose
//! `bands` is `6` already is left as it is and nothing is written down.
//!
//! **Each step here sets and nothing restarts**, so the adapter's helper, which alone calls them,
//! makes the GPS and the bands one change and [`restart`]s `pineapd` once (`crate::adapter`). The
//! helper writes each value down before it changes it, and outlives the app, so it gives `pineapd`
//! back after a `SIGKILL` too.
//!
//! **No change is committed**, so a reboot undoes it. Each is undone with `uci set` or `uci revert`
//! on its own key, never `uci revert pineapd`, which would drop any other uncommitted change.
//! Someone else's `uci commit pineapd` meanwhile writes the narrowed `bands` to flash, where a reboot
//! keeps it, so [`restore`] reads the value afterward and corrects a saved `6` as
//! `crate::adapter`'s `restore` does `blue5`'s: with `uci commit pineapd`, and only while nothing but
//! this key and the GPS's is pending. The GPS's key counts as wartui's only when this capture changed
//! it and its value is set back, which [`restore`] is told ([`Gps`]): any other pending GPS change is
//! someone else's, and a set-back that failed may leave wartui's own `0` pending, so it refuses the
//! commit. The GPS's value is set back first, so that commit saves its original too. A commit
//! followed by a reboot, before the helper gives back, loses the record, and the narrowed `6` then
//! reads as the operator's.
//!
//! **Someone else's pending change blocks the correction, and no retry can lift it**
//! ([`NotBack::Blocked`]): the old value is set back, pending, and saved with their commit. The
//! operator is told, and the helper drops the record, so the next capture is not refused for it. Any
//! other failure ([`NotBack::Failed`]) keeps the record, and the next helper tries again.
//!
//! **The restart runs in a process group of its own.** The firmware stops a payload with
//! `SIGINT`, then `SIGKILL`, to the payload's whole group, so a restart left in that group would
//! die with it, half done.

use crate::shell::Shell;
use crate::source::lists_6ghz;

/// `pineapd`'s GPS switch.
pub const KEY: &str = "pineapd.@pineapd[0].pineapgps";

/// The option [`KEY`] names, as `uci changes` lists it under the section's own name.
const GPS_OPTION: &str = "pineapgps";

/// `pineapd`'s config.
const CONFIG: &str = "pineapd";

/// `pineapd`'s init script.
pub const INIT: &str = "/etc/init.d/pineapd";

/// The `bands` a narrowed interface hops.
pub const NARROWED: &str = "6";

/// The most interfaces [`survey`] asks `iw` about, two commands each, so the helper's wait has a
/// sum (`crate::adapter`).
pub const IW_LOOKS: u32 = 4;

/// What a capture changes of the GPS, for [`gps_back`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    /// The value [`KEY`] held, or `None` with nothing to change.
    original: Option<String>,
}

impl Taken {
    /// The value `original` to give back, as [`read`] found it.
    pub(crate) const fn of(original: String) -> Self {
        Self { original: Some(original) }
    }

    /// The value to give back.
    pub(crate) fn original(&self) -> Option<&str> {
        self.original.as_deref()
    }

    /// Whether there is anything to give back.
    #[must_use]
    pub const fn changed(&self) -> bool {
        self.original.is_some()
    }
}

/// The value to give back once `pineapd`'s GPS has been turned off: nothing when it is off already,
/// or when there is no such option or no `uci`, as on a desktop. Changes nothing.
pub fn read(shell: &mut (impl Shell + ?Sized)) -> Taken {
    let value = match shell.output(&["uci", "-q", "get", KEY]) {
        Ok(Some(value)) => value.lines().next().unwrap_or_default().trim().to_owned(),
        // No such option: nothing reads the port.
        Ok(None) => return Taken::default(),
        Err(error) => {
            tracing::info!(%error, "no uci: pineapd left as it is");
            return Taken::default();
        }
    };
    if value == "0" { Taken::default() } else { Taken::of(value) }
}

/// Turn `pineapd`'s GPS off, for the next [`restart`]. Returns whether the setting changed. A
/// failed command is logged.
pub fn gps_off(shell: &mut (impl Shell + ?Sized)) -> bool {
    match uci(shell, &["uci", "set", &format!("{KEY}=0")]) {
        Ok(()) => {
            tracing::info!("pineapd's gps off for the capture");
            true
        }
        Err(error) => {
            tracing::warn!(error, "pineapd left on the port");
            false
        }
    }
}

/// Set the GPS's value `taken` holds back, for the next [`restart`]. A failure is logged.
///
/// # Errors
/// When the value is not back.
pub fn gps_back(shell: &mut (impl Shell + ?Sized), taken: &Taken) -> Result<(), String> {
    let Some(original) = taken.original() else { return Ok(()) };
    uci(shell, &["uci", "set", &format!("{KEY}={original}")])?;
    tracing::info!(original, "pineapd's gps given back");
    Ok(())
}

/// Restart `pineapd`, waiting for the restart, so it reads what was set.
///
/// # Errors
/// When the restart did not run to its end.
pub fn restart(shell: &mut (impl Shell + ?Sized)) -> Result<(), String> {
    shell.restart(&[INIT, "restart"], true).map_err(|error| format!("{INIT}: {error}"))
}

/// The `bands` of the interface a capture narrows, as they were before the take: what the journal
/// holds, and what [`restore`] gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bands {
    /// The interface's section in `pineapd`'s config, `[A-Za-z0-9_]` alone.
    section: String,
    /// Its `bands`, digits and commas alone.
    value: String,
    /// Whether the value was itself an uncommitted change.
    pending: bool,
}

impl Bands {
    /// The `bands` of `section` before the take, or `None` when the section's name or the value
    /// holds anything a `uci` argument or a journal line could misread.
    #[must_use]
    pub fn of(section: &str, value: &str, pending: bool) -> Option<Self> {
        let named =
            !section.is_empty() && section.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let listed = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit() || b == b',');
        (named && listed).then(|| Self {
            section: section.to_owned(),
            value: value.to_owned(),
            pending,
        })
    }

    /// The section's name.
    #[must_use]
    pub fn section(&self) -> &str {
        &self.section
    }

    /// The value to give back.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Whether the value was itself an uncommitted change.
    #[must_use]
    pub const fn pending(&self) -> bool {
        self.pending
    }

    /// The key, `pineapd.<section>.bands`.
    fn key(&self) -> String {
        format!("{CONFIG}.{}.bands", self.section)
    }
}

/// An interface section of `pineapd`'s config, as `uci show pineapd` lists it.
#[derive(Debug, Default)]
struct Section {
    name: String,
    device: Option<String>,
    disable: Option<String>,
    hop: Option<String>,
    bands: Option<String>,
}

/// Whether a `uci` boolean reads as on.
fn on(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true" | "yes" | "on"))
}

/// The interface sections of `uci show pineapd`'s `text`, in order.
fn sections(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else { continue };
        let value = value.trim().trim_matches('\'').to_owned();
        let mut parts = key.split('.');
        let (Some(CONFIG), Some(name)) = (parts.next(), parts.next()) else { continue };
        match parts.next() {
            None if value == "interface" => {
                sections.push(Section { name: name.to_owned(), ..Section::default() });
            }
            Some(option) => {
                let Some(section) = sections.iter_mut().find(|section| section.name == name) else {
                    continue;
                };
                let slot = match option {
                    "device" => &mut section.device,
                    "disable" => &mut section.disable,
                    "hop" => &mut section.hop,
                    "bands" => &mut section.bands,
                    _ => continue,
                };
                *slot = Some(value);
            }
            None => {}
        }
    }
    sections
}

/// Whether `name` is an interface name safe to pass to `iw`.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

/// The radio the interface `device` sits on, as `iw dev <device> info` names it: `phy1` for
/// `wiphy 1`.
fn phy_of(shell: &mut (impl Shell + ?Sized), device: &str) -> Option<String> {
    let text = shell.output(&["iw", "dev", device, "info"]).ok()??;
    let number = text.lines().find_map(|line| line.trim().strip_prefix("wiphy "))?.trim();
    number.bytes().all(|b| b.is_ascii_digit()).then(|| format!("phy{number}"))
}

/// The `bands` to narrow: the first interface section of `pineapd`'s config that is enabled, hops,
/// lists `6` and sits on a radio that lists a 6 GHz channel, as its value was, or `None` with
/// nothing to narrow (the module's `//!`). Changes nothing. A failure is logged and narrows
/// nothing.
pub fn survey(shell: &mut (impl Shell + ?Sized)) -> Option<Bands> {
    let text = match shell.output(&["uci", "show", CONFIG]) {
        Ok(Some(text)) => text,
        Ok(None) => {
            tracing::info!("uci did not show pineapd: its bands left as they are");
            return None;
        }
        Err(error) => {
            tracing::info!(%error, "no uci: pineapd's bands left as they are");
            return None;
        }
    };
    let mut looks = 0;
    for section in sections(&text) {
        let bands = section.bands.as_deref().unwrap_or_default();
        let six = bands.split(',').any(|band| band.trim() == NARROWED);
        if on(section.disable.as_deref()) || !on(section.hop.as_deref()) || !six {
            continue;
        }
        let device = section.device.clone().unwrap_or_else(|| section.name.clone());
        if !plain_name(&device) {
            continue;
        }
        if looks == IW_LOOKS {
            tracing::warn!("pineapd lists more interfaces than are looked at: its bands left");
            return None;
        }
        looks += 1;
        let Some(phy) = phy_of(shell, &device) else { continue };
        let channels = shell.output(&["iw", "phy", &phy, "channels"]).ok().flatten();
        if !channels.is_some_and(|channels| lists_6ghz(&channels)) {
            continue;
        }
        if bands == NARROWED {
            tracing::info!(device, "pineapd hops 6 GHz alone already: its bands left");
            return None;
        }
        let pending = changes(shell).map_or(true, |changes| {
            let key = format!("{CONFIG}.{}.bands", section.name);
            changes.iter().any(|line| key_of(line) == key)
        });
        let found = Bands::of(&section.name, bands, pending);
        if found.is_none() {
            tracing::warn!(device, "pineapd's interface has a name or bands not read: left");
        }
        return found;
    }
    tracing::info!("no interface pineapd runs hops 6 GHz: no bands to narrow");
    None
}

/// Narrow the interface `bands` names to 6 GHz, for the next [`restart`]. Returns whether the
/// setting changed. A failed command is logged.
pub fn narrow(shell: &mut (impl Shell + ?Sized), bands: &Bands) -> bool {
    match uci(shell, &["uci", "set", &format!("{}={NARROWED}", bands.key())]) {
        Ok(()) => {
            tracing::info!(section = bands.section, "pineapd hops 6 GHz alone for the capture");
            true
        }
        Err(error) => {
            tracing::warn!(error, "pineapd's bands left as they are");
            false
        }
    }
}

/// The key a line of `uci changes` changes: `pineapd.wlan1mon.bands` for
/// `pineapd.wlan1mon.bands='6'`, or with a `-` in front when it is deleted.
fn key_of(line: &str) -> &str {
    line.trim().trim_start_matches(['-', '+']).split('=').next().unwrap_or_default()
}

/// Whether `key` is the GPS's, which `uci changes` lists under the section's own name.
fn gps_key(key: &str) -> bool {
    key.strip_prefix(CONFIG).and_then(|rest| rest.strip_suffix(GPS_OPTION)).is_some_and(|section| {
        section.len() > 2 && section.starts_with('.') && section.ends_with('.')
    })
}

/// The uncommitted changes to `pineapd`, a line each.
fn changes(shell: &mut (impl Shell + ?Sized)) -> Result<Vec<String>, String> {
    let listed = match shell.output(&["uci", "changes", CONFIG]) {
        Ok(Some(listed)) => listed,
        Ok(None) => return Err("uci changes pineapd failed".to_owned()),
        Err(error) => return Err(format!("uci changes pineapd: {error}")),
    };
    Ok(listed.lines().filter(|line| !line.trim().is_empty()).map(str::to_owned).collect())
}

/// `key`'s value now.
fn value(shell: &mut (impl Shell + ?Sized), key: &str) -> Result<String, String> {
    match shell.output(&["uci", "-q", "get", key]) {
        Ok(Some(value)) => Ok(value.trim().to_owned()),
        Ok(None) => Err(format!("{key} cannot be read")),
        Err(error) => Err(format!("reading {key}: {error}")),
    }
}

/// Run a `uci` command that prints nothing.
fn uci(shell: &mut (impl Shell + ?Sized), argv: &[&str]) -> Result<(), String> {
    match shell.output(argv) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(format!("{} failed", argv.join(" "))),
        Err(error) => Err(format!("{}: {error}", argv.join(" "))),
    }
}

/// What became of the GPS's change in the give-back that restores the bands, which says whether a
/// pending GPS change is wartui's to commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gps {
    /// This capture did not change it: a pending change to it is someone else's.
    Untouched,
    /// This capture changed it and its value is set back: a pending change to it is wartui's.
    Back,
    /// This capture changed it and the set-back failed: a pending change to it may be wartui's own
    /// `0`, which no commit saves.
    NotBack,
}

/// Why a borrowed setting may not be back: the bands here, and `blue5`'s in `crate::adapter` (the
/// module's `//!`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotBack {
    /// The old value is set back and pending, and only someone else's pending change stops the
    /// commit that would save it over wartui's. No retry can help.
    Blocked,
    /// Anything else, such as a `uci` command or a read that failed, which a retry may get past.
    Failed(String),
}

impl From<String> for NotBack {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

/// Put the `bands` `was` there back, for the next [`restart`], and read that they are (the
/// module's `//!`). `gps` says whether a pending GPS change is wartui's. Runs at most
/// [`RESTORE_UCI`] `uci` commands.
///
/// # Errors
/// Why they may not be back.
pub fn restore(shell: &mut (impl Shell + ?Sized), was: &Bands, gps: Gps) -> Result<(), NotBack> {
    let key = was.key();
    let set = format!("{key}={}", was.value);
    // A list that cannot be read is an error in the end, and the change is undone all the same.
    let listed = changes(shell);
    let ours_pends =
        listed.as_ref().map_or(true, |changes| changes.iter().any(|l| key_of(l) == key));
    if ours_pends {
        if was.pending {
            uci(shell, &["uci", "set", &set])?;
        } else {
            uci(shell, &["uci", "revert", &key])?;
        }
    }
    let now = value(shell, &key)?;
    if now == NARROWED && was.value != NARROWED {
        tracing::warn!("someone committed pineapd while its bands were narrowed: correcting it");
        uci(shell, &["uci", "set", &set])?;
        if gps == Gps::NotBack {
            return Err(NotBack::Failed(
                "pineapd's gps is not back, so nothing is committed".into(),
            ));
        }
        let others = changes(shell)?.iter().any(|line| {
            let changed = key_of(line);
            changed != key && !(gps == Gps::Back && gps_key(changed))
        });
        if others {
            tracing::warn!("pineapd has changes that are not wartui's: its bands left pending");
            return Err(NotBack::Blocked);
        }
        uci(shell, &["uci", "commit", CONFIG])?;
        let (now, pending) = (value(shell, &key)?, changes(shell)?);
        // Only whether this key pends: `pineapd`'s other changes can hold SSIDs, which no log takes.
        let ours = pending.iter().any(|line| key_of(line) == key);
        if now != was.value || ours {
            return Err(format!("{key} reads {now} after its commit, pending: {ours}").into());
        }
    } else if now != was.value {
        tracing::info!(now, was = was.value, "someone chose other bands for pineapd: left alone");
    }
    tracing::info!(section = was.section, "pineapd's bands given back");
    Ok(listed.map(drop)?)
}

/// The most `uci` commands [`restore`] runs, as when someone committed the narrowed value.
pub const RESTORE_UCI: u32 = 8;

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    /// A shell that records every command and answers `uci get` with `value`.
    #[derive(Default)]
    struct Recording {
        /// `uci get`'s answer: `Err` for a missing `uci`, `Ok(None)` for no such option.
        value: Option<io::Result<Option<String>>>,
        /// Every command.
        ran: Vec<String>,
        /// Whether `uci set` fails.
        stuck: bool,
    }

    impl Recording {
        fn answering(value: io::Result<Option<String>>) -> Self {
            Self { value: Some(value), ..Self::default() }
        }
    }

    impl Shell for Recording {
        fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>> {
            self.ran.push(argv.join(" "));
            if argv.get(1) == Some(&"-q") {
                return match self.value.take() {
                    Some(Ok(value)) => Ok(value),
                    Some(Err(error)) => Err(error),
                    None => Ok(None),
                };
            }
            Ok((!self.stuck).then(String::new))
        }

        fn restart(&mut self, argv: &[&str], wait: bool) -> io::Result<()> {
            assert!(wait, "each restart is waited for");
            self.ran.push(argv.join(" "));
            Ok(())
        }

        fn exists(&mut self, path: &str) -> bool {
            unreachable!("pineapd has no kernel file: {path}")
        }

        fn write(&mut self, path: &str, _text: &str) -> io::Result<()> {
            unreachable!("pineapd has no kernel file: {path}")
        }
    }

    #[test]
    fn pineapd_sets_gps_off_and_back_without_restarting_when_asked() {
        let mut shell = Recording::answering(Ok(Some("2\n".to_owned())));
        let taken = read(&mut shell);
        assert_eq!(taken, Taken::of("2".to_owned()));
        assert!(gps_off(&mut shell));
        assert_eq!(gps_back(&mut shell, &taken), Ok(()));
        assert_eq!(
            shell.ran,
            [format!("uci -q get {KEY}"), format!("uci set {KEY}=0"), format!("uci set {KEY}=2")]
        );
        assert_eq!(restart(&mut shell), Ok(()));
        assert_eq!(shell.ran.last().map(String::as_str), Some("/etc/init.d/pineapd restart"));
    }

    #[test]
    fn pineapd_changes_nothing_when_gps_is_off_or_missing() {
        for answer in [Ok(Some("0\n".to_owned())), Ok(None), Err(io::ErrorKind::NotFound.into())] {
            let mut shell = Recording::answering(answer);
            let taken = read(&mut shell);
            assert!(!taken.changed());
            assert_eq!(gps_back(&mut shell, &taken), Ok(()));
            assert_eq!(shell.ran.len(), 1, "nothing to give back");
        }
    }

    #[test]
    fn pineapd_says_the_gps_is_not_back_when_its_set_fails() {
        let mut shell = Recording { stuck: true, ..Recording::default() };
        assert!(!gps_off(&mut shell));
        assert!(gps_back(&mut shell, &Taken::of("1".to_owned())).is_err());
    }

    #[test]
    fn pineapd_reads_interface_sections_in_order_when_uci_shows_them() {
        let text = "pineapd.@pineapd[0]=pineapd\n\
                    pineapd.@pineapd[0].pineapgps='1'\n\
                    pineapd.wlan0mon=interface\n\
                    pineapd.wlan0mon.device='wlan0mon'\n\
                    pineapd.wlan0mon.hop='1'\n\
                    pineapd.wlan0mon.bands='2,5,6'\n\
                    pineapd.wlan1mon=interface\n\
                    pineapd.wlan1mon.disable='1'\n\
                    pineapd.wlan1mon.bands='6'\n";
        let found = sections(text);
        let names: Vec<_> = found.iter().map(|section| section.name.as_str()).collect();
        assert_eq!(names, ["wlan0mon", "wlan1mon"]);
        assert_eq!(found[0].bands.as_deref(), Some("2,5,6"));
        assert_eq!(found[0].device.as_deref(), Some("wlan0mon"));
        assert!(on(found[0].hop.as_deref()) && !on(found[0].disable.as_deref()));
        assert!(on(found[1].disable.as_deref()) && !on(found[1].hop.as_deref()));
    }

    #[test]
    fn bands_refuse_section_or_value_when_either_holds_other_characters() {
        assert!(Bands::of("wlan1mon", "2,5,6", false).is_some());
        assert!(Bands::of("wlan_1", "6", true).is_some());
        for (section, value) in [
            ("", "2,5,6"),
            ("wlan1mon.bands", "2,5,6"),
            ("wlan 1", "2,5,6"),
            ("@pineapd[0]", "2,5,6"),
            ("wlan1mon", ""),
            ("wlan1mon", "2, 5"),
            ("wlan1mon", "2,5\nend"),
        ] {
            assert_eq!(Bands::of(section, value, false), None, "{section:?} {value:?}");
        }
    }

    #[test]
    fn pineapd_reads_only_the_gps_key_when_changes_are_listed() {
        assert!(gps_key(key_of("pineapd.cfg01a2b3.pineapgps='1'")));
        assert!(gps_key(key_of("pineapd.@pineapd[0].pineapgps='0'")));
        assert!(!gps_key(key_of("pineapd.wlan1mon.bands='6'")));
        assert!(!gps_key(key_of("pineapd.pineapgps='1'")));
        assert!(!gps_key(key_of("blue5.main.pineapgps='1'")));
        assert_eq!(key_of("-pineapd.wlan1mon.bands"), "pineapd.wlan1mon.bands");
    }
}
