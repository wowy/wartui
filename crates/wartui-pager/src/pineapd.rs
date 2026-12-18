//! Hak5's `pineapd`, moved off the Pager's USB-A port for the length of a capture, or of Map on
//! Home.
//!
//! **`pineapd` reads a GPS on the USB-A port by default**, and opens whatever is there. With the
//! device plugged in it holds the device's tty, cycles its baud rate and takes a share of the
//! stream (`docs/pager-findings.md` § "Hak5's `pineapd` reads the bridge's port"), and a GPS
//! receiver there is its to read. Stopping it does not hold, since procd respawns it. Turning its
//! GPS off does: [`turn_off`] sets `pineapgps` to `0` and restarts it, and [`give_back`] sets the
//! value [`read`] found and restarts it again.
//!
//! **The app does this for a USB capture and for Map on Home, and the adapter's helper for a
//! Bluetooth capture**
//! (`crate::adapter`). The helper writes the value down between [`read`] and [`turn_off`], and
//! outlives the app, so it gives `pineapd` back after a `SIGKILL` too. [`take`] is both steps at
//! once, for the app, which writes nothing down, and runs only once no helper has a value to give
//! back (`crate::adapter`).
//!
//! **The change is never committed**, so a `SIGKILL` that skips the app's [`give_back`], a USB
//! capture's or Map on Home's, is undone by a reboot. [`give_back`] sets the value back rather than running `uci revert pineapd`,
//! which would drop any other uncommitted change.
//!
//! **The restart runs in a process group of its own.** The firmware stops a payload with
//! `SIGINT`, then `SIGKILL`, to the payload's whole group, so a restart left in that group would
//! die with it, half done. The app does this rather than the payload's script, so a run from SSH
//! gets it too.

use crate::shell::Shell;

/// `pineapd`'s GPS switch.
pub const KEY: &str = "pineapd.@pineapd[0].pineapgps";

/// `pineapd`'s init script.
pub const INIT: &str = "/etc/init.d/pineapd";

/// What a capture changes, for [`give_back`].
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

/// What [`give_back`] could not do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    /// The value is not back, and `pineapd` was not restarted.
    Value,
    /// The value is back, and `pineapd` did not restart to read it.
    Restart,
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

/// Turn `pineapd`'s GPS off and restart it, waiting for the restart. Returns whether the setting
/// changed. A failed command is logged.
pub fn turn_off(shell: &mut (impl Shell + ?Sized)) -> bool {
    match shell.output(&["uci", "set", &format!("{KEY}=0")]) {
        Ok(Some(_)) => {}
        Ok(None) => {
            tracing::warn!("uci did not set {KEY}: pineapd left on the port");
            return false;
        }
        Err(error) => {
            tracing::warn!(%error, "uci did not run: pineapd left on the port");
            return false;
        }
    }
    if let Err(error) = shell.restart(&[INIT, "restart"], true) {
        tracing::warn!(%error, "restarting pineapd");
    }
    tracing::info!("pineapd's gps off for the capture");
    true
}

/// [`read`], then [`turn_off`] when it is on. Returns what was changed.
pub fn take(shell: &mut dyn Shell) -> Taken {
    let found = read(shell);
    if found.changed() && turn_off(shell) { found } else { Taken::default() }
}

/// Set the value `taken` holds back, and restart `pineapd`, waiting for the restart when `wait`.
/// A failure is logged.
///
/// # Errors
/// What is not back.
pub fn give_back(shell: &mut (impl Shell + ?Sized), taken: &Taken, wait: bool) -> Result<(), Left> {
    let Some(original) = taken.original() else { return Ok(()) };
    match shell.output(&["uci", "set", &format!("{KEY}={original}")]) {
        Ok(Some(_)) => {}
        Ok(None) => {
            tracing::warn!("uci did not set {KEY} back; a reboot restores it");
            return Err(Left::Value);
        }
        Err(error) => {
            tracing::warn!(%error, "uci did not run; a reboot restores pineapd");
            return Err(Left::Value);
        }
    }
    if let Err(error) = shell.restart(&[INIT, "restart"], wait) {
        tracing::warn!(%error, "restarting pineapd");
        return Err(Left::Restart);
    }
    tracing::info!(original, "pineapd's gps given back");
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    /// A shell that records every command and answers `uci get` with `value`.
    #[derive(Default)]
    struct Recording {
        /// `uci get`'s answer: `Err` for a missing `uci`, `Ok(None)` for no such option.
        value: Option<io::Result<Option<String>>>,
        /// Every command, and whether a restart was waited for.
        ran: Vec<(Vec<String>, Option<bool>)>,
        /// Whether `uci set` fails.
        stuck: bool,
        /// Whether a restart fails.
        no_restart: bool,
    }

    impl Recording {
        fn answering(value: io::Result<Option<String>>) -> Self {
            Self { value: Some(value), ..Self::default() }
        }

        fn commands(&self) -> Vec<String> {
            self.ran.iter().map(|(argv, _)| argv.join(" ")).collect()
        }
    }

    impl Shell for Recording {
        fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>> {
            self.ran.push((argv.iter().map(|s| (*s).to_owned()).collect(), None));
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
            self.ran.push((argv.iter().map(|s| (*s).to_owned()).collect(), Some(wait)));
            if self.no_restart { Err(io::ErrorKind::NotFound.into()) } else { Ok(()) }
        }

        fn exists(&mut self, path: &str) -> bool {
            unreachable!("pineapd has no kernel file: {path}")
        }

        fn write(&mut self, path: &str, _text: &str) -> io::Result<()> {
            unreachable!("pineapd has no kernel file: {path}")
        }
    }

    #[test]
    fn pineapd_turns_gps_off_and_restarts_when_gps_is_on() {
        let mut shell = Recording::answering(Ok(Some("1\n".to_owned())));
        let taken = take(&mut shell);
        assert!(taken.changed());
        assert_eq!(
            shell.commands(),
            [format!("uci -q get {KEY}"), format!("uci set {KEY}=0"), format!("{INIT} restart"),]
        );
        assert_eq!(shell.ran[2].1, Some(true), "the link waits for the restart");
    }

    #[test]
    fn pineapd_changes_nothing_when_gps_is_already_off() {
        let mut shell = Recording::answering(Ok(Some("0\n".to_owned())));
        let taken = take(&mut shell);
        assert!(!taken.changed());
        assert_eq!(shell.commands(), [format!("uci -q get {KEY}")]);
        assert_eq!(give_back(&mut shell, &taken, true), Ok(()));
        assert_eq!(shell.ran.len(), 1, "nothing to give back");
    }

    #[test]
    fn pineapd_changes_nothing_when_uci_is_missing() {
        let mut shell = Recording::answering(Err(io::ErrorKind::NotFound.into()));
        let taken = take(&mut shell);
        assert!(!taken.changed());
        assert_eq!(shell.commands(), [format!("uci -q get {KEY}")]);
    }

    #[test]
    fn pineapd_changes_nothing_when_option_is_missing() {
        let mut shell = Recording::answering(Ok(None));
        assert!(!take(&mut shell).changed());
        assert_eq!(shell.ran.len(), 1);
    }

    #[test]
    fn pineapd_gives_back_value_it_read_when_capture_ends() {
        let mut shell = Recording::answering(Ok(Some("2\n".to_owned())));
        let taken = take(&mut shell);
        shell.ran.clear();
        assert_eq!(give_back(&mut shell, &taken, false), Ok(()));
        assert_eq!(shell.commands(), [format!("uci set {KEY}=2"), format!("{INIT} restart")]);
        assert_eq!(shell.ran[1].1, Some(false), "a signal stop does not wait");
    }

    #[test]
    fn pineapd_changes_nothing_when_its_value_is_only_read() {
        let mut shell = Recording::answering(Ok(Some("1\n".to_owned())));
        assert_eq!(read(&mut shell), Taken::of("1".to_owned()));
        assert_eq!(shell.commands(), [format!("uci -q get {KEY}")]);
    }

    #[test]
    fn pineapd_says_what_is_not_back_when_a_command_fails() {
        let taken = Taken::of("1".to_owned());
        let mut shell = Recording { stuck: true, ..Recording::default() };
        assert_eq!(give_back(&mut shell, &taken, true), Err(Left::Value));
        assert_eq!(shell.ran.len(), 1, "restarted for nothing");
        let mut shell = Recording { no_restart: true, ..Recording::default() };
        assert_eq!(give_back(&mut shell, &taken, true), Err(Left::Restart));
    }
}
