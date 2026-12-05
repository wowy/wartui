//! Hak5's `pineapd`, moved off the bridge's port for the length of a USB capture.
//!
//! **`pineapd` reads a GPS on the USB-A port by default**, and opens whatever is there. With the
//! bridge plugged in it holds the bridge's tty, cycles its baud rate and takes a share of the
//! stream (`docs/pager-findings.md` § "Hak5's `pineapd` reads the bridge's port"). Stopping it
//! does not hold, since procd respawns it. Turning its GPS off does: [`take`] sets
//! `pineapgps` to `0` and restarts it, and [`give_back`] sets the value it read and restarts it
//! again.
//!
//! **The change is never committed**, so a `SIGKILL` that skips [`give_back`] is undone by a
//! reboot. [`give_back`] sets the value back rather than running `uci revert pineapd`, which would
//! drop any other uncommitted change.
//!
//! **The restart runs in a process group of its own.** The firmware stops a payload with
//! `SIGINT`, then `SIGKILL`, to the payload's whole group, so a restart left in that group would
//! die with it, half done. The app does this rather than the payload's script, so a run from SSH
//! gets it too.
//!
//! **A payload runs with no `PATH`**, so every command here runs with one of its own.

use std::io;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};

/// `pineapd`'s GPS switch.
pub const KEY: &str = "pineapd.@pineapd[0].pineapgps";

/// `pineapd`'s init script.
pub const INIT: &str = "/etc/init.d/pineapd";

/// The `PATH` every command runs with: OpenWrt's.
const PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

/// What runs the commands, so tests record them rather than run them.
pub trait Shell {
    /// Run `argv` to its end: its standard output when it exits 0, or `None` when it exits with
    /// another status.
    ///
    /// # Errors
    /// When it cannot start, as when the program is missing.
    fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>>;

    /// Start `argv` in a process group of its own, and wait for its end when `wait`.
    ///
    /// # Errors
    /// When it cannot start.
    fn restart(&mut self, argv: &[&str], wait: bool) -> io::Result<()>;
}

/// The Pager's own shell.
#[derive(Debug, Clone, Copy, Default)]
pub struct System;

impl System {
    /// `argv` as a command, with OpenWrt's `PATH`.
    fn command(argv: &[&str]) -> io::Result<Command> {
        let (program, args) = argv.split_first().ok_or(io::ErrorKind::InvalidInput)?;
        let mut command = Command::new(program);
        command.args(args).env("PATH", PATH).stdin(Stdio::null());
        Ok(command)
    }
}

impl Shell for System {
    fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>> {
        let output = Self::command(argv)?.stderr(Stdio::null()).output()?;
        Ok(output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned()))
    }

    fn restart(&mut self, argv: &[&str], wait: bool) -> io::Result<()> {
        let mut child = Self::command(argv)?
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        if wait {
            child.wait()?;
        }
        Ok(())
    }
}

/// What [`take`] changed, for [`give_back`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    /// The value [`KEY`] held, or `None` when nothing was changed.
    original: Option<String>,
}

impl Taken {
    /// Whether [`take`] changed anything.
    #[must_use]
    pub const fn changed(&self) -> bool {
        self.original.is_some()
    }
}

/// Turn `pineapd`'s GPS off and restart it, waiting for the restart, unless it is off already.
/// A missing `uci`, as on a desktop, or a failed command is logged, and changes nothing.
pub fn take(shell: &mut dyn Shell) -> Taken {
    let original = match shell.output(&["uci", "-q", "get", KEY]) {
        Ok(Some(value)) => value.trim().to_owned(),
        // No such option: nothing reads the port.
        Ok(None) => return Taken::default(),
        Err(error) => {
            tracing::info!(%error, "no uci: pineapd left as it is");
            return Taken::default();
        }
    };
    if original == "0" {
        return Taken::default();
    }
    match shell.output(&["uci", "set", &format!("{KEY}=0")]) {
        Ok(Some(_)) => {}
        Ok(None) => {
            tracing::warn!("uci did not set {KEY}: pineapd left on the port");
            return Taken::default();
        }
        Err(error) => {
            tracing::warn!(%error, "uci did not run: pineapd left on the port");
            return Taken::default();
        }
    }
    if let Err(error) = shell.restart(&[INIT, "restart"], true) {
        tracing::warn!(%error, "restarting pineapd");
    }
    tracing::info!(original, "pineapd's gps off for the capture");
    Taken { original: Some(original) }
}

/// Set what [`take`] read back, and restart `pineapd`, waiting for the restart when `wait`.
pub fn give_back(shell: &mut dyn Shell, taken: Taken, wait: bool) {
    let Some(original) = taken.original else { return };
    match shell.output(&["uci", "set", &format!("{KEY}={original}")]) {
        Ok(Some(_)) => {}
        Ok(None) => {
            tracing::warn!("uci did not set {KEY} back; a reboot restores it");
            return;
        }
        Err(error) => {
            tracing::warn!(%error, "uci did not run; a reboot restores pineapd");
            return;
        }
    }
    if let Err(error) = shell.restart(&[INIT, "restart"], wait) {
        tracing::warn!(%error, "restarting pineapd");
    }
    tracing::info!(original, "pineapd's gps given back");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shell that records every command and answers `uci get` with `value`.
    #[derive(Default)]
    struct Recording {
        /// `uci get`'s answer: `Err` for a missing `uci`, `Ok(None)` for no such option.
        value: Option<io::Result<Option<String>>>,
        /// Every command, and whether a restart was waited for.
        ran: Vec<(Vec<String>, Option<bool>)>,
    }

    impl Recording {
        fn answering(value: io::Result<Option<String>>) -> Self {
            Self { value: Some(value), ran: Vec::new() }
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
            Ok(Some(String::new()))
        }

        fn restart(&mut self, argv: &[&str], wait: bool) -> io::Result<()> {
            self.ran.push((argv.iter().map(|s| (*s).to_owned()).collect(), Some(wait)));
            Ok(())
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
        give_back(&mut shell, taken, true);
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
        give_back(&mut shell, taken, false);
        assert_eq!(shell.commands(), [format!("uci set {KEY}=2"), format!("{INIT} restart")]);
        assert_eq!(shell.ran[1].1, Some(false), "a signal stop does not wait");
    }
}
