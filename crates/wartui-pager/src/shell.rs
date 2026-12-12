//! The Pager's commands and kernel files, behind a seam: what moves Hak5's daemons
//! ([`crate::pineapd`], [`crate::adapter`]) goes through [`Shell`], so its tests run on any host.
//!
//! **A payload runs with no `PATH`**, so every command here runs with one of its own.

use std::fs::OpenOptions;
use std::io::{self, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// The `PATH` every command runs with: OpenWrt's.
const PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

/// What runs the commands and reaches the kernel's files, so tests record both rather than change a
/// host.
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

    /// Whether `path` exists.
    fn exists(&mut self, path: &str) -> bool;

    /// Write `text` to the file at `path`, which exists already, in one write, as sysfs takes it.
    ///
    /// # Errors
    /// When the file cannot be opened, or the kernel refuses what was written.
    fn write(&mut self, path: &str, text: &str) -> io::Result<()>;
}

/// The pause between two looks at a command that runs.
const LOOK_EVERY: Duration = Duration::from_millis(10);

/// The longest a command is waited for.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// One whose output is read. Past it the command is killed.
    pub output: Duration,
    /// A restart. Past it the restart is left to run, since a daemon stopped halfway stays stopped.
    pub restart: Duration,
}

/// The Pager's own shell. A command past its limit is an error. The default waits for as long as
/// each takes.
#[derive(Debug, Clone, Copy, Default)]
pub struct System(Option<Limits>);

impl System {
    /// The Pager's shell, waiting no longer than `limits`.
    #[must_use]
    pub const fn within(limits: Limits) -> Self {
        Self(Some(limits))
    }

    /// `argv` as a command, with OpenWrt's `PATH`.
    fn command(argv: &[&str]) -> io::Result<Command> {
        let (program, args) = argv.split_first().ok_or(io::ErrorKind::InvalidInput)?;
        let mut command = Command::new(program);
        command.args(args).env("PATH", PATH).stdin(Stdio::null());
        Ok(command)
    }
}

/// Wait for `child` to end, for `within` when there is a limit.
fn wait(child: &mut Child, within: Option<Duration>) -> io::Result<ExitStatus> {
    let Some(within) = within else { return child.wait() };
    let until = Instant::now() + within;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= until {
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

impl Shell for System {
    fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>> {
        let mut command = Self::command(argv)?;
        command.stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = command.spawn()?;
        // The limited commands say a few lines, which the pipe holds until they are read below. One
        // that filled it would wait there, and end at its limit.
        if let Some(Limits { output, .. }) = self.0
            && let Err(error) = wait(&mut child, Some(output))
        {
            let _ = child.kill();
            return Err(error);
        }
        let output = child.wait_with_output()?;
        Ok(output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned()))
    }

    fn restart(&mut self, argv: &[&str], wait: bool) -> io::Result<()> {
        let mut child = Self::command(argv)?
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        if wait {
            self::wait(&mut child, self.0.map(|limits| limits.restart))?;
        }
        Ok(())
    }

    fn exists(&mut self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn write(&mut self, path: &str, text: &str) -> io::Result<()> {
        OpenOptions::new().write(true).open(path)?.write_all(text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits =
        Limits { output: Duration::from_millis(200), restart: Duration::from_millis(200) };

    #[test]
    fn shell_ends_the_wait_when_a_command_runs_past_its_limit() {
        let mut shell = System::within(LIMITS);
        let began = Instant::now();
        let late = shell.output(&["sleep", "30"]).expect_err("late");
        assert_eq!(late.kind(), io::ErrorKind::TimedOut);
        let late = shell.restart(&["sleep", "1"], true).expect_err("late");
        assert_eq!(late.kind(), io::ErrorKind::TimedOut);
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn shell_gives_the_output_when_a_command_ends_within_its_limit() {
        let ample = Duration::from_secs(30);
        let limited = System::within(Limits { output: ample, restart: ample });
        for mut shell in [limited, System::default()] {
            assert_eq!(shell.output(&["echo", "0"]).expect("it ran").as_deref(), Some("0\n"));
            assert_eq!(shell.output(&["false"]).expect("it ran"), None);
        }
    }
}
