//! The Pager's screen, kept on while the operator asks for it (`[pager] screen`).
//!
//! **Hak5's `pineapple` daemon owns the backlight.** It dims the screen after 15 s without a button
//! and turns it off after 60 s, whoever has taken the screen, and writes the level only as the
//! screen changes between on, dimmed and off. It restarts both timers on a button, and on
//! `POST /api/pager/display/wake` at its socket, which saves nothing. So the screen is kept on by
//! waking it every [`WAKE_EVERY`], under the shortest dim timeout the daemon takes, 5 s. Writing
//! the level alone would leave the timers running, and an uncommitted `uci` change does not reach
//! the daemon (`docs/pager-findings.md` § "Keeping the screen on").
//!
//! **A dark screen is the operator's.** POWER turns it off, and a wake would turn it back on. So
//! each look reads the level first, and at [`DARK`] or below does nothing but look again sooner,
//! until a button brings the screen back.
//!
//! **No level is raised.** Full is the Pager's own brightness, which the daemon lowers when it is
//! hot, so it is woken and never written. Dimmed writes the Pager's own dim level, and only over a
//! higher one. The level it replaced is written back when the mode changes or the app ends, and
//! only over the level written here: a dark screen, or one the daemon has changed since, is left
//! alone.
//!
//! **[`Keeper`] is the rules, with no clock and no sleep**: each look returns when to look next.
//! [`Awake`] runs one on a thread of its own, since the paint thread can wait on an `LED` command
//! for longer than a wake can. Its drop writes the level back too, so an error return and a panic's
//! unwind leave the screen as a clean exit does. After a `SIGKILL` the wakes stop and the daemon's
//! timers do the rest.

use std::fs::{self, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use wartui_app::settings::PagerScreen;

use crate::shell::{Shell, System};

/// The backlight's level, 0 to 16.
pub const BACKLIGHT: &str = "/sys/class/backlight/backlight_pwm/brightness";

/// The `pineapple` daemon's socket.
pub const API_SOCKET: &str = "/tmp/api.sock";

/// What restarts the daemon's screen timers, and lights a dimmed or dark screen.
pub const WAKE_REQUEST: &str = "POST /api/pager/display/wake HTTP/1.1\r\nHost: localhost\r\n\
                                Content-Length: 0\r\nConnection: close\r\n\r\n";

/// The Pager's own dim level.
pub const DIM_KEY: &str = "system.@pager[0].dim_brightness";

/// The dim level when [`DIM_KEY`] cannot be read: the Pager's factory value.
pub const DIM_FALLBACK: u32 = 5;

/// The lowest dim level, as the daemon takes it. One below would read as [`DARK`].
pub const DIM_FLOOR: u32 = 2;

/// The level the daemon writes to turn the screen off.
pub const DARK: u32 = 1;

/// How often a lit screen is woken.
pub const WAKE_EVERY: Duration = Duration::from_secs(4);

/// How soon a dark screen is looked at again, so it returns to the chosen level soon after a button
/// lights it.
pub const LOOK_WHILE_DARK: Duration = Duration::from_millis(500);

/// The longest one read or write on the daemon's socket waits.
pub const ANSWER_WITHIN: Duration = Duration::from_millis(250);

/// The longest [`Awake`]'s end waits for its thread. A daemon that has stopped taking connections
/// can hold one in `connect`, which has no timeout, and the exit does not wait on it.
const STOP_WITHIN: Duration = Duration::from_secs(2);

/// The Pager's screen as [`Keeper`] reaches it, so tests stand a fake daemon in for it.
pub trait Panel {
    /// The backlight's level.
    ///
    /// # Errors
    /// `NotFound` when there is no backlight, as on a desktop. Any other when it cannot be read.
    fn level(&mut self) -> io::Result<u32>;

    /// Write the backlight's level.
    ///
    /// # Errors
    /// When it cannot be written.
    fn set_level(&mut self, level: u32) -> io::Result<()>;

    /// Restart the daemon's screen timers, as a button does.
    ///
    /// # Errors
    /// When the daemon does not answer, or refuses.
    fn wake(&mut self) -> io::Result<()>;
}

/// The Pager's own backlight and daemon.
#[derive(Debug, Clone)]
pub struct Backlight {
    level: PathBuf,
    socket: PathBuf,
}

impl Default for Backlight {
    fn default() -> Self {
        Self::at(BACKLIGHT, API_SOCKET)
    }
}

impl Backlight {
    /// The backlight whose level is the file `level`, and the daemon listening on `socket`.
    #[must_use]
    pub fn at(level: impl Into<PathBuf>, socket: impl Into<PathBuf>) -> Self {
        Self { level: level.into(), socket: socket.into() }
    }
}

impl Panel for Backlight {
    fn level(&mut self) -> io::Result<u32> {
        let text = fs::read_to_string(&self.level)?;
        text.trim().parse().map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    fn set_level(&mut self, level: u32) -> io::Result<()> {
        // Never created: with no backlight there is nothing to write.
        OpenOptions::new().write(true).open(&self.level)?.write_all(level.to_string().as_bytes())
    }

    fn wake(&mut self) -> io::Result<()> {
        let mut stream = UnixStream::connect(&self.socket)?;
        stream.set_read_timeout(Some(ANSWER_WITHIN))?;
        stream.set_write_timeout(Some(ANSWER_WITHIN))?;
        stream.write_all(WAKE_REQUEST.as_bytes())?;
        // The status line says it all, so nothing past it is read.
        let mut answer = [0; 64];
        let mut got = 0;
        while got < answer.len() && !answer[..got].contains(&b'\n') {
            match stream.read(&mut answer[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        let answer = String::from_utf8_lossy(&answer[..got]);
        let status = answer.lines().next().unwrap_or_default();
        let code = status
            .strip_prefix("HTTP/")
            .and_then(|rest| rest.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok());
        match code {
            Some(200..=299) => Ok(()),
            _ => Err(io::Error::other(format!("the daemon answered {status:?}"))),
        }
    }
}

/// The Pager's own dim level, read through `shell`: [`DIM_FALLBACK`] when it cannot be read, and
/// never below [`DIM_FLOOR`].
pub fn dim_level(shell: &mut dyn Shell) -> u32 {
    let read = match shell.output(&["uci", "-q", "get", DIM_KEY]) {
        Ok(text) => text.and_then(|text| text.trim().parse().ok()),
        Err(error) => {
            tracing::info!(%error, "no uci: the dim level is the factory one");
            None
        }
    };
    read.unwrap_or(DIM_FALLBACK).max(DIM_FLOOR)
}

/// What a [`Keeper`] holds the screen at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    /// Nothing: the screen is the Pager's.
    Nothing,
    /// Awake, at whatever level the daemon gives it.
    Full,
    /// Awake, at this level or the daemon's lower one.
    Dimmed(u32),
}

/// A step that can keep failing, warned of once each time it starts to.
#[derive(Debug, Default)]
struct Fault {
    failing: bool,
}

impl Fault {
    /// `result`'s value, warning that `doing` failed unless it was failing already.
    fn note<T>(&mut self, doing: &str, result: io::Result<T>) -> Option<T> {
        match result {
            Ok(value) => {
                self.failing = false;
                Some(value)
            }
            Err(error) => {
                if !std::mem::replace(&mut self.failing, true) {
                    tracing::warn!(%error, "{doing}");
                }
                None
            }
        }
    }
}

/// The rules that keep a screen on (the module's `//!`), with no clock and no sleep.
#[derive(Debug)]
pub struct Keeper<P> {
    panel: P,
    hold: Hold,
    /// The Pager's dim level, once it has been needed.
    dim: Option<u32>,
    /// The level the dim level was last written over.
    before: Option<u32>,
    /// There is no backlight, so there is nothing to keep on.
    absent: bool,
    reads: Fault,
    writes: Fault,
    wakes: Fault,
}

impl<P: Panel> Keeper<P> {
    /// A keeper of `panel` that leaves it alone until [`Self::set`].
    #[must_use]
    pub fn new(panel: P) -> Self {
        Self {
            panel,
            hold: Hold::Nothing,
            dim: None,
            before: None,
            absent: false,
            reads: Fault::default(),
            writes: Fault::default(),
            wakes: Fault::default(),
        }
    }

    /// Keep the screen as `screen` says from the next [`Self::look`], writing the level back first
    /// when that leaves dimmed. The Pager's dim level is read through `shell` the first time it is
    /// needed.
    pub fn set(&mut self, screen: PagerScreen, shell: &mut dyn Shell) {
        let hold = match screen {
            PagerScreen::Normal => Hold::Nothing,
            PagerScreen::AwakeFull => Hold::Full,
            PagerScreen::AwakeDimmed => {
                Hold::Dimmed(*self.dim.get_or_insert_with(|| dim_level(shell)))
            }
        };
        if hold != self.hold {
            self.release();
            tracing::info!(?hold, "the Pager's screen");
            self.hold = hold;
        }
    }

    /// Look at the screen once and do what it needs. Returns how long until the next look, or
    /// `None` when there is nothing to look for until the next [`Self::set`].
    pub fn look(&mut self) -> Option<Duration> {
        if self.hold == Hold::Nothing || self.absent {
            return None;
        }
        // A level that cannot be read is not a dark screen, so the screen is woken all the same.
        let level = self.level();
        if self.absent {
            return None;
        }
        if level.is_some_and(|level| level <= DARK) {
            return Some(LOOK_WHILE_DARK);
        }
        let woken = self.panel.wake();
        self.wakes.note("waking the Pager's screen", woken);
        if let Hold::Dimmed(dim) = self.hold
            && let Some(level) = self.level().filter(|&level| level > dim)
            && self.write(dim)
        {
            self.before = Some(level);
        }
        Some(WAKE_EVERY)
    }

    /// Stop keeping the screen on, and write back the level the dim level replaced, unless the
    /// screen has gone dark or changed since.
    pub fn release(&mut self) {
        let hold = std::mem::replace(&mut self.hold, Hold::Nothing);
        if let (Hold::Dimmed(dim), Some(before)) = (hold, self.before.take())
            && self.level() == Some(dim)
        {
            self.write(before);
        }
    }

    /// The level, or `None` when it cannot be read or there is no backlight.
    fn level(&mut self) -> Option<u32> {
        match self.panel.level() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if !std::mem::replace(&mut self.absent, true) {
                    tracing::info!("no Pager backlight here: the screen setting does nothing");
                }
                None
            }
            read => self.reads.note("reading the Pager's backlight", read),
        }
    }

    /// Write `level`. Returns whether it was written.
    fn write(&mut self, level: u32) -> bool {
        let written = self.panel.set_level(level);
        self.writes.note("writing the Pager's backlight", written).is_some()
    }
}

/// The thread that keeps the Pager's screen on. While the mode is normal it sleeps on its channel,
/// with no timeout.
#[derive(Debug)]
pub struct Awake {
    /// Taken when it ends, which ends the thread.
    modes: Option<mpsc::Sender<PagerScreen>>,
    /// Disconnects when the thread ends.
    done: mpsc::Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl Awake {
    /// Keep the Pager's own screen as `screen` says.
    #[must_use]
    pub fn start(screen: PagerScreen) -> Self {
        Self::spawn(Backlight::default(), System::default(), screen)
    }

    /// Keep `panel` as `screen` says, reading the Pager's dim level through `shell`.
    #[must_use]
    pub fn spawn<P, S>(panel: P, shell: S, screen: PagerScreen) -> Self
    where
        P: Panel + Send + 'static,
        S: Shell + Send + 'static,
    {
        let (modes, queue) = mpsc::channel();
        let (ended, done) = mpsc::channel();
        let thread = thread::spawn(move || {
            let _ended: mpsc::Sender<()> = ended;
            keep(Keeper::new(panel), shell, &queue);
        });
        let awake = Self { modes: Some(modes), done, thread: Some(thread) };
        awake.set(screen);
        awake
    }

    /// Keep the screen as `screen` says from now on. Returns at once: the thread does the work.
    pub fn set(&self, screen: PagerScreen) {
        if let Some(modes) = &self.modes {
            // The thread ends only with this handle, or by a panic its end reports.
            let _ = modes.send(screen);
        }
    }

    /// Give the screen back to the Pager and join the thread, as a drop does.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // The thread takes what is queued, then finds the channel closed and gives the level back.
        drop(self.modes.take());
        let Some(thread) = self.thread.take() else { return };
        if self.done.recv_timeout(STOP_WITHIN) == Err(RecvTimeoutError::Timeout) {
            tracing::warn!("the Pager's daemon has not answered; its screen left as it is");
            return;
        }
        if thread.join().is_err() {
            tracing::error!("the screen's thread panicked");
        }
    }
}

/// Run `keeper` on the modes from `queue` until it closes, then give the screen back.
fn keep<P: Panel>(
    mut keeper: Keeper<P>,
    mut shell: impl Shell,
    queue: &mpsc::Receiver<PagerScreen>,
) {
    let mut next = None;
    loop {
        let heard = match next {
            Some(wait) => queue.recv_timeout(wait),
            None => queue.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match heard {
            Ok(screen) => keeper.set(screen, &mut shell),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        next = keeper.look();
    }
    keeper.release();
}
