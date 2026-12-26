//! The `pineapple` daemon as the Pager's sources read it: its API on a socket, and the rules a
//! reader keeps whatever it reads (`super::recon`, `super::blue5`).
//!
//! **A reader only sends `GET`**, over HTTP/1.0, which answers with a plain body.
//!
//! **No answer reaches a log**, at any level: a poll logs counts and ages, and a failure its kind
//! ([`Failure`]). A JSON error's text can quote a value, so only its category and place are logged.
//!
//! **One failed poll is not a radio that is off** ([`Failures`]). `pineapd` restarts for a capture's
//! GPS and bands, so a source is `RadioOff` after [`FAILS_BEFORE_OFF`] in a row, and the first of
//! them is the one that is logged.
//!
//! **The thread's end is bounded** ([`Polling`]). A daemon that takes no connection holds it in
//! `connect`, which has no timeout, and the stop does not wait on that.

use std::fmt;
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use wartui_core::record::SourceRadio;
use wartui_core::source::{Pushed, Sighting, SightingFeed, SourceState};

use crate::awake::API_SOCKET;

/// How often a source is read while the run wants it.
pub const POLL_EVERY: Duration = Duration::from_secs(1);

/// How often a source checks that what it reads still hears.
pub const CHECK_EVERY: Duration = Duration::from_secs(10);

/// The longest a source goes without reporting its state: inside
/// `wartui_core::source::REPORT_EVERY`.
pub const REPORT_EVERY: Duration = Duration::from_secs(5);

/// Failed polls in a row before a source reports `RadioOff`.
pub const FAILS_BEFORE_OFF: u32 = 3;

/// The longest answer read from the daemon. A longer one is an error.
pub const ANSWER_CAP: usize = 512 * 1024;

/// The longest one read or write on the daemon's socket waits. A page of 64 access points took
/// 0.02 to 0.07 s whole on the bench.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(1);

/// The longest a [`Polling`]'s end waits for its thread.
const STOP_WITHIN: Duration = Duration::from_millis(250);

/// What the daemon answered.
#[derive(Clone, PartialEq, Eq)]
pub struct Answer {
    /// The HTTP status.
    pub status: u16,
    /// The body, which holds names and addresses, so `Debug` gives only its length.
    pub body: Vec<u8>,
}

impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Answer")
            .field("status", &self.status)
            .field("body", &self.body.len())
            .finish()
    }
}

/// The `pineapple` daemon as a source reaches it, so tests stand a fake in for it.
pub trait Daemon {
    /// `GET path`.
    ///
    /// # Errors
    /// When the daemon cannot be reached or its answer cannot be read.
    fn get(&mut self, path: &str) -> io::Result<Answer>;
}

/// The daemon's API on its socket, over HTTP/1.0, which answers with a plain body.
#[derive(Debug, Clone)]
pub struct Api {
    socket: PathBuf,
}

impl Default for Api {
    fn default() -> Self {
        Self::at(API_SOCKET)
    }
}

impl Api {
    /// The daemon listening on `socket`.
    #[must_use]
    pub fn at(socket: impl Into<PathBuf>) -> Self {
        Self { socket: socket.into() }
    }
}

impl Daemon for Api {
    /// # Errors
    /// Also when the answer is over [`ANSWER_CAP`], has no status line or its status is not 2xx.
    fn get(&mut self, path: &str) -> io::Result<Answer> {
        let mut stream = UnixStream::connect(&self.socket)?;
        stream.set_read_timeout(Some(ANSWER_WITHIN))?;
        stream.set_write_timeout(Some(ANSWER_WITHIN))?;
        let request =
            format!("GET {path} HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes())?;
        let mut raw = Vec::new();
        let cap = u64::try_from(ANSWER_CAP).unwrap_or(u64::MAX).saturating_add(1);
        stream.take(cap).read_to_end(&mut raw)?;
        if raw.len() > ANSWER_CAP {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the answer is over the cap"));
        }
        let answer = parse_answer(&raw)?;
        if !(200..300).contains(&answer.status) {
            return Err(io::Error::other(format!("the daemon answered {}", answer.status)));
        }
        Ok(answer)
    }
}

/// An HTTP answer read to its end: its status, and the body after the blank line.
///
/// # Errors
/// When it has no status line or no blank line.
pub fn parse_answer(raw: &[u8]) -> io::Result<Answer> {
    let unreadable = || io::Error::new(io::ErrorKind::InvalidData, "the answer has no status line");
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(unreadable)?;
    let line = raw[..end].split(|&b| b == b'\n').next().unwrap_or_default();
    let status = std::str::from_utf8(line)
        .ok()
        .and_then(|line| line.strip_prefix("HTTP/"))
        .and_then(|rest| rest.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(unreadable)?;
    Ok(Answer { status, body: raw[end + 4..].to_vec() })
}

/// Why a poll failed, as the log gives it: never the answer's text.
pub(super) enum Failure {
    /// The daemon could not be reached or read.
    Io(io::Error),
    /// It answered a status that is not 2xx.
    Status(u16),
    /// Its body was not the JSON expected.
    Json { category: serde_json::error::Category, line: usize, column: usize },
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Status(status) => write!(f, "the daemon answered {status}"),
            Self::Json { category, line, column } => {
                write!(f, "unreadable answer ({category:?} at line {line}, column {column})")
            }
        }
    }
}

/// `GET path` from `daemon`, read as `T`.
pub(super) fn fetch<T: DeserializeOwned>(
    daemon: &mut impl Daemon,
    path: &str,
) -> Result<T, Failure> {
    let answer = daemon.get(path).map_err(Failure::Io)?;
    if !(200..300).contains(&answer.status) {
        return Err(Failure::Status(answer.status));
    }
    serde_json::from_slice(&answer.body).map_err(|error| Failure::Json {
        category: error.classify(),
        line: error.line(),
        column: error.column(),
    })
}

/// `radio` as a log line names it.
const fn named(radio: SourceRadio) -> &'static str {
    match radio {
        SourceRadio::Wifi => "Wi-Fi",
        SourceRadio::Bluetooth => "Bluetooth",
        SourceRadio::Cellular => "cell radio",
    }
}

/// Log that the Pager's clock stepped back by `seconds`, as the source of `radio` found.
pub(super) fn log_step_back(radio: SourceRadio, seconds: i64) {
    tracing::info!(seconds, "the Pager's clock stepped back, found by its {}", named(radio));
}

/// What one poll pushed, for its log line.
#[derive(Debug, Default)]
pub(super) struct Polled {
    pages: usize,
    pushed: usize,
    stale: usize,
    full: usize,
    /// The oldest age among the sightings the feed took, in milliseconds.
    oldest_ms: Option<i64>,
}

impl Polled {
    /// Push a page's `sightings` into `feed` at `now_ms`, counting what became of each.
    pub(super) fn push(&mut self, feed: &SightingFeed, sightings: Vec<Sighting>, now_ms: i64) {
        self.pages += 1;
        for sighting in sightings {
            let age_ms = now_ms.saturating_sub(sighting.heard_at_ms());
            match feed.push(sighting, now_ms) {
                Pushed::Taken => {
                    self.pushed += 1;
                    self.oldest_ms = Some(self.oldest_ms.map_or(age_ms, |o| o.max(age_ms)));
                }
                Pushed::Stale => self.stale += 1,
                Pushed::Full => self.full += 1,
            }
        }
    }

    /// Log it, with the `remembered` entries its reader holds.
    pub(super) fn log(&self, radio: SourceRadio, remembered: usize) {
        tracing::debug!(
            pages = self.pages,
            pushed = self.pushed,
            stale = self.stale,
            full = self.full,
            oldest_ms = self.oldest_ms,
            remembered,
            "the Pager's {} poll",
            named(radio)
        );
    }
}

/// Failed polls in a row (the module's `//!`).
#[derive(Debug)]
pub(super) struct Failures {
    radio: SourceRadio,
    row: u32,
}

impl Failures {
    /// None yet, for the source of `radio`.
    pub(super) const fn new(radio: SourceRadio) -> Self {
        Self { radio, row: 0 }
    }

    /// Start the count again, for a new run.
    pub(super) const fn reset(&mut self) {
        self.row = 0;
    }

    /// Count one step's failure, or its success. Logs the first of a row, and the row's end.
    pub(super) fn note(&mut self, failed: Option<&Failure>) {
        match failed {
            Some(failure) => {
                if self.row == 0 {
                    tracing::warn!(%failure, "reading the Pager's {} recon", named(self.radio));
                }
                self.row = self.row.saturating_add(1);
            }
            None => {
                if self.row > 0 {
                    tracing::info!(
                        failed = self.row,
                        "the Pager's {} recon answers again",
                        named(self.radio)
                    );
                }
                self.row = 0;
            }
        }
    }

    /// Whether so many failed that the radio is taken for off.
    pub(super) const fn off(&self) -> bool {
        self.row >= FAILS_BEFORE_OFF
    }
}

/// A source's state as its feed was last told it.
#[derive(Debug)]
pub(super) struct Reporter {
    feed: SightingFeed,
    state: SourceState,
    at: Option<Instant>,
}

impl Reporter {
    /// Nothing reported to `feed` yet.
    pub(super) const fn new(feed: SightingFeed) -> Self {
        Self { feed, state: SourceState::Off, at: None }
    }

    /// The state last reported.
    pub(super) const fn state(&self) -> SourceState {
        self.state
    }

    /// When the state is due again if it does not change. Nothing reported yet is due at once.
    pub(super) fn due(&self) -> Instant {
        self.at.map_or_else(Instant::now, |at| at + REPORT_EVERY)
    }

    /// Report `state` at a change, or once [`REPORT_EVERY`] has passed since the last report.
    pub(super) fn report(&mut self, state: SourceState, now: Instant) {
        let changed = state != self.state;
        let due = self.at.is_none_or(|at| now.duration_since(at) >= REPORT_EVERY);
        if changed {
            tracing::info!(?state, "the Pager's {} source", named(self.feed.info().radio));
        }
        if changed || due {
            self.feed.report(state);
            self.state = state;
            self.at = Some(now);
        }
    }
}

/// A source's rules running on a thread of their own, which ends as this is dropped.
#[derive(Debug)]
pub(super) struct Polling {
    feed: SightingFeed,
    /// Taken when it ends, which ends the thread.
    stop: Option<mpsc::Sender<()>>,
    /// Disconnects when the thread ends.
    done: mpsc::Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl Polling {
    /// Run `step` each [`POLL_EVERY`], given the clock and the wall clock in Unix milliseconds, for
    /// the source that pushes into `feed`.
    pub(super) fn spawn(
        feed: SightingFeed,
        mut step: impl FnMut(Instant, i64) + Send + 'static,
    ) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let (ended, done) = mpsc::channel();
        let thread = thread::spawn(move || {
            let _ended: mpsc::Sender<()> = ended;
            loop {
                step(Instant::now(), jiff::Timestamp::now().as_millisecond());
                match stopped.recv_timeout(POLL_EVERY) {
                    Err(RecvTimeoutError::Timeout) => {}
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self { feed, stop: Some(stop), done, thread: Some(thread) }
    }

    /// The source's feed, for the session.
    pub(super) fn feed(&self) -> SightingFeed {
        self.feed.clone()
    }
}

impl Drop for Polling {
    fn drop(&mut self) {
        drop(self.stop.take());
        let Some(thread) = self.thread.take() else { return };
        let radio = named(self.feed.info().radio);
        if self.done.recv_timeout(STOP_WITHIN) == Err(RecvTimeoutError::Timeout) {
            tracing::info!("the Pager's {radio} source is mid-request; its thread left to end");
            return;
        }
        if thread.join().is_err() {
            tracing::error!("the Pager's {radio} source's thread panicked");
        }
    }
}
