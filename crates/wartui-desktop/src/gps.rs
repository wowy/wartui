//! The puck reader: a thread that finds an NMEA receiver among the host's serial ports, reads it,
//! and feeds what it says into a [`Gps`], whose state and parser are `wartui-core`'s.
//!
//! The reader runs on its own thread and publishes into the [`Gps`] it was given, so nothing
//! above waits on it ([`wartui_core::gps`] says why that matters).
//!
//! **It stands down when the chain tells it to** ([`Gps::set_suspended`], which
//! [`wartui_core::PositionChain::stand_down`] calls by its tier's rule: while the bridge's receiver
//! is sending sentences, or only while it holds a fix). It lets go of its port within
//! `READ_TIMEOUT` and opens nothing, so one capture reads one receiver, and it searches afresh once
//! the rule lets go. [`wartui_core::gps`] has the one port that never stands down.
//!
//! **The search, the backoff and the retries are the reader's** (`read_forever`). Each rule is
//! stated where it is applied: a port must stay readable for `HEALTHY` before the backoff is
//! forgiven, a port that has worked is retried `RETRIES_BEFORE_SEARCHING` times before the
//! search runs again, and a named port is never searched past. Which ports are listened to, and
//! what counts as a receiver, is [`discover`]'s.
//!
//! **A search can be held to one USB port of the host** ([`GpsConfig::behind`]). Its ports are then
//! listed only from there, named by their device nodes, and looked up again at every open: a udev
//! link can come to point at another port, and a device node can be another port's after a replug.
//!
//! **Nothing is written while searching; the settled port gets the rate.** Listening to a port
//! writes nothing to it, so a port that turns out not to be a receiver was never sent a byte. Once
//! the reader settles on a port, it writes the configuration the session asked for
//! ([`Gps::wanted`], [`wartui_core::receiver::host_config`]) to the receiver's port it reads
//! ([`discover::link_of`]) once it has heard the receiver on each open, which covers a replug and
//! the power cycle that loses it, and again within `READ_TIMEOUT` of a change. It waits for a whole
//! sentence because a serial chip enumerates at once while the receiver behind it is still booting,
//! and a receiver that is talking has booted. That is safe because the port has proven it talks
//! NMEA, the fleet's boards are never opened, and a port named with `--gps` is the operator's
//! instruction. With nothing asked for, as in every command but a capture, it writes nothing. The
//! frames go one at a time, with the line idle for [`FRAME_GAP`] after each has left it: an LC29H
//! lost the end of the 398-byte set sent in one burst, and took all of it with 2 ms between frames.
//! The wait counts each frame's time on the wire, since a write returns once the bytes are in the
//! kernel's buffer, before they leave; at 4800 baud a 60-byte frame takes 125 ms. A write that goes
//! through is noted on the receiver ([`Gps::note_written`]), at the rate written
//! ([`ReceiverLink::rate`]), for the view to hold the receiver to, and its sky lists follow the sky
//! written ([`Gps::set_sky_lists`]): with `GSA` off, the last fix mode it gave would stand for the
//! whole capture. A failed write is tried again every [`WRITE_RETRY`] while the port stays open. It
//! shows no line of its own and changes no status: a port that is gone fails its next read and says
//! so. Its error goes to the log once per open.
//!
//! **The stream goes through the UBX demux** ([`Gps::feed_bytes`]), so a u-blox's answers to its
//! configuration are not counted as rejected lines.
//!
//! **What the ports owe the reader** (`ReceiverPorts`, implemented by
//! [`SerialPorts`] and by a fake in the tests):
//!
//! - `open` opens at the baud asked for with no flow control, and **never sets DTR or RTS**:
//!   moving one modem line without the other resets a board ([`wartui_bridge::ports`] has why).
//! - `open` discards the input waiting once the port is configured. Stale bytes can be readable as
//!   soon as a port opens, and `serialport` does not discard them: on macOS its own flush comes
//!   before it sets the line rate, and elsewhere it has none. A failed flush does not fail the
//!   open. A first line that is still bad is not counted ([`Gps::reset_stream`]).
//! - A write returns within about `READ_TIMEOUT`, failing with [`ErrorKind::TimedOut`] when the
//!   port takes nothing.
//! - A read returns within about `READ_TIMEOUT`, failing with [`ErrorKind::TimedOut`] when
//!   nothing arrived. The reader polls its stop and stand-down flags between reads, so a read that
//!   blocks longer delays both by as much.
//! - A read returning `Ok(0)` means the device closed the port.
//! - A port that is gone fails its reads with an error.

use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wartui_bridge::ports::PortCandidate;
use wartui_core::gps::{Gps, GpsStatus};
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::receiver::{ReceiverLink, host_config};

use crate::SerialPorts;
use crate::discover::{self, BAUD_LADDER, PROBE_WINDOW};

/// How long a read blocks before the reader looks at its stop and stand-down flags again.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_millis(200);

/// How long after a failed write to a receiver the reader tries again.
const WRITE_RETRY: Duration = Duration::from_secs(1);

/// The idle time on the line between two configuration frames, after the first has left it. An
/// LC29H lost the end of the 398-byte set sent in one burst, and took all of it with 2 ms between
/// frames, so 20 ms leaves a wide margin.
const FRAME_GAP: Duration = Duration::from_millis(20);

/// First retry delay after the port fails, doubling to [`MAX_BACKOFF`].
const MIN_BACKOFF: Duration = Duration::from_millis(250);

/// Slowest retry: an unplugged puck is worth checking for every few seconds.
const MAX_BACKOFF: Duration = Duration::from_secs(5);

/// How long a port must stay readable before the backoff is forgiven. A device node left behind
/// after an unplug opens and then fails its first read, so forgiving on open would retry it four
/// times a second all capture.
const HEALTHY: Duration = Duration::from_secs(2);

/// How many times a port that has worked is retried before searching again. A receiver put back in
/// the same socket keeps its `by-id` name, so the common unplug costs a reconnection, not a walk of
/// the ladder. The search resumes when the path leaves the enumeration or these are spent.
const RETRIES_BEFORE_SEARCHING: u32 = 3;

/// An open receiver port: read while searching, and written only once settled on.
pub(crate) trait ReceiverPort: Read + Write + Send {}

impl<P: Read + Write + Send> ReceiverPort for P {}

/// The host's serial ports, as the receiver search listens to them.
pub(crate) trait ReceiverPorts: Send + Sync {
    /// Every USB serial port the reader may listen to, named by the path to open it by: the most
    /// stable the OS offers, or the device node in a search held to one USB port.
    fn list(&self) -> std::io::Result<Vec<PortCandidate>>;

    /// Open `path` at `baud`. The reader writes to it only once the search has settled on it.
    fn open(&self, path: &str, baud: u32) -> std::io::Result<Box<dyn ReceiverPort>>;
}

/// Where the kernel describes the host's devices.
const SYSFS: &str = "/sys";

/// The ports of `ports` on one USB port of the host, or on a hub plugged in there, and no other.
struct Behind {
    ports: Arc<dyn ReceiverPorts>,
    /// The USB port's location, such as `1-1.1`.
    location: String,
    /// Where sysfs is.
    sysfs: PathBuf,
}

impl Behind {
    fn has(&self, device: &str) -> bool {
        discover::is_behind(&self.sysfs, device, &self.location)
    }
}

impl ReceiverPorts for Behind {
    fn list(&self) -> std::io::Result<Vec<PortCandidate>> {
        let mut attached = self.ports.list()?;
        attached.retain(|candidate| self.has(&candidate.device));
        for candidate in &mut attached {
            candidate.path.clone_from(&candidate.device);
        }
        Ok(attached)
    }

    fn open(&self, path: &str, baud: u32) -> std::io::Result<Box<dyn ReceiverPort>> {
        if !self.has(path) {
            let why = "unplugged, or on another USB port";
            return Err(std::io::Error::new(ErrorKind::NotFound, why));
        }
        self.ports.open(path, baud)
    }
}

/// Which port to read, and how fast, or neither, and go and find out.
#[derive(Debug, Clone)]
pub struct GpsConfig {
    /// A device path the operator named. `None` searches for one.
    pub port: Option<String>,
    /// A line rate the operator named. `None` walks [`BAUD_LADDER`].
    pub baud: Option<u32>,
    /// Ports something else has claimed, which the search must not open.
    pub reserved: Vec<String>,
    /// The one USB port of the host to open ports on, by its location ([`Self::behind`]). `None` is
    /// all of them.
    pub location: Option<String>,
    /// How old a fix may be before the reader reports it stale. Match the position chain's limit.
    pub max_age: Duration,
}

impl Default for GpsConfig {
    fn default() -> Self {
        Self {
            port: None,
            baud: None,
            reserved: Vec::new(),
            location: None,
            max_age: DEFAULT_MAX_AGE,
        }
    }
}

impl GpsConfig {
    /// Go and find a receiver.
    #[must_use]
    pub fn search() -> Self {
        Self::default()
    }

    /// Read this port and no other.
    #[must_use]
    pub fn pinned(port: impl Into<String>) -> Self {
        Self { port: Some(port.into()), ..Self::default() }
    }

    /// Use this rate rather than walking the ladder.
    #[must_use]
    pub fn at_baud(mut self, baud: u32) -> Self {
        self.baud = Some(baud);
        self
    }

    /// Leave these ports alone, whatever they turn out to be.
    #[must_use]
    pub fn reserving(mut self, paths: Vec<String>) -> Self {
        self.reserved = paths;
        self
    }

    /// Open only what is on the USB port at `location`, as the kernel names it (`1-1.1`), or on a
    /// hub plugged in there. Only Linux says where a port is, so elsewhere nothing is opened.
    #[must_use]
    pub fn behind(mut self, location: impl Into<String>) -> Self {
        self.location = Some(location.into());
        self
    }

    /// The rates to try, in order.
    fn ladder(&self) -> Vec<u32> {
        self.baud.map_or_else(|| BAUD_LADDER.to_vec(), |baud| vec![baud])
    }
}

/// Open `config.port` on a background thread and keep it open, reconnecting if the receiver is
/// unplugged and put back. Returns at once: observations with no position are still worth having.
#[must_use]
pub fn spawn(config: GpsConfig) -> Gps {
    let ports: Arc<dyn ReceiverPorts> = match config.location.clone() {
        Some(location) => {
            Arc::new(Behind { ports: Arc::new(SerialPorts), location, sysfs: SYSFS.into() })
        }
        None => Arc::new(SerialPorts),
    };
    spawn_on(config, ports)
}

/// [`spawn`], listing and opening ports through `ports`.
fn spawn_on(config: GpsConfig, ports: Arc<dyn ReceiverPorts>) -> Gps {
    let gps = Gps::for_reader(config.port.is_some(), config.baud.is_some(), config.max_age);
    run_on(&gps, config, ports);
    gps
}

/// Start the reader thread feeding `gps`, listing and opening ports through `ports`.
fn run_on(gps: &Gps, config: GpsConfig, ports: Arc<dyn ReceiverPorts>) {
    let worker = gps.clone();
    let named = config.port.clone();
    let started = std::thread::Builder::new()
        .name("wartui-gps".to_owned())
        .spawn(move || Reader::new(&worker, ports.as_ref()).read_forever(&config));
    if let Err(e) = started {
        let what = named.as_deref().unwrap_or("the GPS receiver");
        tracing::warn!(error = %e, "the GPS reader thread did not start");
        gps.set_status(GpsStatus::Failed(could_not_read(what)));
    }
}

/// What the view says of a port the reader could not open or read. The OS's words go to the log
/// ([`Reader::log_failure`]), never to the screen.
fn could_not_read(port: &str) -> String {
    format!("could not read {port}")
}

/// What the view says of a searched port that left the OS's listing: it was unplugged.
fn no_longer_attached(port: &str) -> String {
    format!("{port} is no longer attached")
}

/// What the view says of a searched port still listed that stopped talking: reconfigured, a
/// failing cable, or held by another program, so the line names no cable.
fn stopped_sending(port: &str) -> String {
    format!("{port} stopped sending NMEA")
}

/// What the view says of a named port that opened and answered no NMEA.
fn answered_no_nmea(port: &str) -> String {
    format!("{port} answered no NMEA at any rate tried")
}

/// What the view says when the receiver ended the read.
const PORT_CLOSED: &str = "the receiver closed the port";

/// One instance of every reason the reader sets as [`GpsStatus::Failed`], for a front end's
/// wording tests. Each is plain at its source, so a front end shows it whole.
#[must_use]
pub fn failure_samples() -> Vec<String> {
    let port = "/dev/ttyACM0";
    vec![
        could_not_read(port),
        could_not_read("the GPS receiver"),
        no_longer_attached(port),
        stopped_sending(port),
        answered_no_nmea(port),
        PORT_CLOSED.to_owned(),
    ]
}

/// The reader thread's view: the receiver it feeds, and the ports it reads.
struct Reader<'a> {
    gps: &'a Gps,
    ports: &'a dyn ReceiverPorts,
    /// The failure last logged, until a port opens: a port that keeps failing is retried every
    /// backoff, and logs once.
    logged: std::cell::RefCell<Option<String>>,
}

impl<'a> Reader<'a> {
    fn new(gps: &'a Gps, ports: &'a dyn ReceiverPorts) -> Self {
        Self { gps, ports, logged: std::cell::RefCell::default() }
    }

    /// Log `said`, the OS's words for a failure the view words as `reason`, unless it was the
    /// last failure logged.
    fn log_failure(&self, reason: &str, said: &dyn std::fmt::Display) {
        let mut logged = self.logged.borrow_mut();
        if logged.as_deref() != Some(reason) {
            tracing::warn!(reason, %said, "the GPS port failed");
            *logged = Some(reason.to_owned());
        }
    }

    /// Whether the reader should let go of what it is doing: stopping, or standing down.
    fn halted(&self) -> bool {
        self.gps.is_stopped() || self.gps.is_suspended()
    }

    /// Sleep for `total`, in steps no longer than [`READ_TIMEOUT`], ending early when halted.
    fn pause(&self, total: Duration) {
        let until = Instant::now() + total;
        while !self.halted() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            std::thread::sleep(left.min(READ_TIMEOUT));
        }
    }

    /// Hold no port and search for none until resumed or stopped. The sky and the settled port
    /// are forgotten, since the receiver read on resume may be another one. The status is left at
    /// [`GpsStatus::Connecting`]: standing down is not a fault.
    fn stand_down(&self) {
        self.gps.hold_no_port();
        while self.gps.is_suspended() && !self.gps.is_stopped() {
            std::thread::sleep(READ_TIMEOUT);
        }
    }

    /// Find a receiver, read it, and look again when it goes away.
    ///
    /// The search runs here because nothing blocks on it: each row takes whatever position exists
    /// as it is written, and a run waiting for a fix checks [`Gps::fix_run`] on its tick, so
    /// seconds spent listening stall nothing. It also lets a receiver survive moving to another
    /// socket, which a reader given one literal path cannot.
    fn read_forever(&self, config: &GpsConfig) {
        let mut backoff = MIN_BACKOFF;
        // What the search settled on, kept across reconnections: a puck put back is the same port
        // at the same rate.
        let mut settled: Option<(String, u32)> = None;
        // Which of its receiver's ports the settled port reads, for the configuration written.
        let mut link = ReceiverLink::Serial;
        // Why reading stopped. A working receiver that stopped is news, either way. One that was
        // never there is not.
        let mut lost: Option<String> = None;
        let mut retries = 0_u32;

        while !self.gps.is_stopped() {
            if self.gps.is_suspended() {
                self.stand_down();
                // Resuming is a fresh search.
                backoff = MIN_BACKOFF;
                settled = None;
                lost = None;
                retries = 0;
                continue;
            }
            let searching = settled.is_none();
            let Some((port, baud)) =
                settled.clone().or_else(|| self.search(config, lost.is_none() && searching))
            else {
                if self.halted() {
                    continue;
                }
                let why = |path: &str| {
                    let (reason, said) = why_not(self.ports, path);
                    if let Some(said) = said {
                        self.log_failure(&reason, &said);
                    }
                    reason
                };
                self.gps.set_status(nothing_found(config.port.as_deref(), lost.as_deref(), why));
                self.pause(backoff);
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            };
            if settled.is_none() {
                settled = Some((port.clone(), baud));
                lost = None;
                retries = 0;
                // A failed listing leaves the port a serial line, whose rate the baud caps.
                link = self
                    .ports
                    .list()
                    .map_or(ReceiverLink::Serial, |attached| discover::link_of(&attached, &port));
                self.gps.settle(&port, baud);
                tracing::info!(port = %port, baud, ?link, "reading a receiver");
            }

            match self.ports.open(&port, baud) {
                Ok(handle) => {
                    self.logged.replace(None);
                    if !matches!(self.gps.view().status, GpsStatus::Fixed { .. }) {
                        self.gps.set_status(GpsStatus::Searching);
                    }
                    let opened = Instant::now();
                    let Some(reason) = self.read_port(&port, baud, link, handle) else {
                        // Halted, not failed: nothing is retried or backed off. A stand-down is
                        // handled at the top of the loop, and one already lifted reopens the
                        // settled port.
                        if self.gps.is_stopped() {
                            return;
                        }
                        continue;
                    };
                    if self.gps.is_stopped() {
                        return;
                    }
                    if self.gps.is_suspended() {
                        continue;
                    }
                    if opened.elapsed() >= HEALTHY {
                        backoff = MIN_BACKOFF;
                        retries = 0;
                    }
                    self.gps.set_status(GpsStatus::Failed(reason));
                }
                Err(_) if self.halted() => continue,
                Err(e) => {
                    let reason = could_not_read(&port);
                    self.log_failure(&reason, &e);
                    self.gps.set_status(GpsStatus::Failed(reason));
                }
            }

            // Look past a port that keeps failing or has gone, unless the operator named it:
            // searching would answer a question they did not ask.
            retries += 1;
            let gone = !still_there(self.ports, &port);
            if config.port.is_none() && (retries > RETRIES_BEFORE_SEARCHING || gone) {
                // Say what was established. A port that left the enumeration was unplugged. One
                // still there that stopped talking is reconfigured, a failing cable, or held by
                // another program, and sending the operator to check a plugged-in cable wastes the
                // one thing the note buys.
                lost = Some(if gone { no_longer_attached(&port) } else { stopped_sending(&port) });
                settled = None;
                self.gps.unsettle();
            }
            self.pause(backoff);
            backoff = (backoff * 2).min(MAX_BACKOFF);
        }
    }

    /// Listen to each candidate port at each rate until one is a receiver. `announce` is false
    /// while re-searching after a loss, so the note saying it has gone stays up. The scan is most
    /// of each cycle, and the operator needs the reason, not the activity.
    fn search(&self, config: &GpsConfig, announce: bool) -> Option<(String, u32)> {
        // Port and rate both named leaves detection nothing to decide. Reading is then the
        // operator's instruction, and a probe would refuse a working receiver for saying too little
        // in one window, as one set to a single sentence a second does.
        if let (Some(path), Some(baud)) = (&config.port, config.baud) {
            return Some((path.clone(), baud));
        }
        let ladder = config.ladder();
        let (candidates, needed) = match &config.port {
            // A named path says nothing about rate, so the ladder still runs. One sentence settles
            // each rate, since the operator has said what the device is.
            Some(path) => (
                vec![wartui_bridge::ports::candidate(path, None, None, None)],
                discover::SENTENCES_ON_A_NAMED_PORT,
            ),
            None => match self.ports.list() {
                Ok(attached) => (
                    discover::candidates(attached, &config.reserved),
                    discover::SENTENCES_TO_BELIEVE,
                ),
                Err(e) => {
                    tracing::debug!(error = %e, "could not list serial ports");
                    return None;
                }
            },
        };
        discover::settle(&candidates, &ladder, needed, |path, baud| {
            if announce {
                self.gps.set_status(GpsStatus::Scanning { port: path.to_owned(), baud });
            }
            self.listen(path, baud)
        })
        .map(|(path, baud)| (path.to_owned(), baud))
    }

    /// Read whatever a port has to say for [`PROBE_WINDOW`], and say nothing back.
    fn listen(&self, path: &str, baud: u32) -> Vec<u8> {
        // Standing down opens nothing, so the rest of the search falls through at once.
        if self.halted() {
            return Vec::new();
        }
        let Ok(mut port) = self.ports.open(path, baud) else { return Vec::new() };
        let mut sample = Vec::new();
        let mut buf = [0u8; 512];
        let until = Instant::now() + PROBE_WINDOW;
        // Short reads accumulated, so `stop` is noticed within the read timeout and shutdown does
        // not wait out the window.
        while Instant::now() < until && !self.halted() {
            match port.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => sample.extend_from_slice(&buf[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                Err(_) => break,
            }
        }
        sample
    }

    /// Read `path`'s `port`, at `baud`, until it fails, returning why in terms fit to show a user,
    /// or `None` when the reader was halted (stopped or standing down) rather than the port
    /// failing. The configuration wanted goes to it, for the receiver's port `link` names, once the
    /// receiver has spoken on this open, and after each change.
    fn read_port(
        &self,
        path: &str,
        baud: u32,
        link: ReceiverLink,
        mut port: Box<dyn ReceiverPort>,
    ) -> Option<String> {
        self.gps.reset_stream();
        let mut buf = [0u8; 512];
        // Whether a whole sentence has arrived on this open, the revision last written whole, when
        // a failed write may be tried again, and whether a failed write was logged.
        let mut heard = false;
        let mut written: Option<u64> = None;
        let mut retry_at: Option<Instant> = None;
        let mut write_failed = false;
        while !self.halted() {
            if heard
                && let Some(wanted) = self.gps.wanted()
                && written != Some(wanted.revision)
                && retry_at.is_none_or(|at| Instant::now() >= at)
            {
                let (rate_hz, sky) = (wanted.rate_hz, wanted.sky);
                let frames = host_config(rate_hz, sky, baud, link);
                match write_frames(port.as_mut(), &frames, baud, |wait| {
                    self.pause(wait);
                    !self.halted()
                }) {
                    Ok(()) => {
                        written = Some(wanted.revision);
                        retry_at = None;
                        self.gps.note_written(link.rate(rate_hz, sky, baud));
                        // The receiver's `GSA` now goes only while `sky`, so a fix mode it said
                        // before goes too.
                        self.gps.set_sky_lists(sky);
                        let said = "set the GPS rate";
                        tracing::debug!(port = %path, rate_hz, sky, baud, ?link, "{said}");
                    }
                    // Halted between frames: the port is let go, and nothing failed.
                    Err(_) if self.halted() => {}
                    Err(e) => {
                        retry_at = Some(Instant::now() + WRITE_RETRY);
                        if !write_failed {
                            write_failed = true;
                            let said = "could not set the GPS receiver's rate";
                            tracing::warn!(port = %path, error = %e, "{said}");
                        }
                    }
                }
            }
            match port.read(&mut buf) {
                Ok(0) => return Some(PORT_CLOSED.to_owned()),
                Ok(n) => {
                    let now_ms = jiff::Timestamp::now().as_millisecond();
                    // The receiver's aiding replies are the bridge's business; a puck has none.
                    let _ = self.gps.feed_bytes(&buf[..n], now_ms);
                    heard = heard || self.gps.is_talking(now_ms);
                }
                // Silence does not break the port, but it still ages the retained fix.
                Err(e) if e.kind() == ErrorKind::TimedOut => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => {
                    let reason = could_not_read(path);
                    self.log_failure(&reason, &e);
                    return Some(reason);
                }
            }
            self.gps.tick(jiff::Timestamp::now().as_millisecond());
        }
        None
    }
}

/// Write each of `frames` whole to `port`, a line at `baud`, with the line idle for [`FRAME_GAP`]
/// between consecutive frames. Each wait goes through `pause`, which returns whether to go on; a
/// halt ends the set with [`ErrorKind::Interrupted`]. A port with no room reads as `TimedOut`, and
/// is waited on for at most [`READ_TIMEOUT`] per frame, so a stuck port holds the reader no longer
/// than a read for each frame.
fn write_frames(
    port: &mut dyn ReceiverPort,
    frames: &[Vec<u8>],
    baud: u32,
    mut pause: impl FnMut(Duration) -> bool,
) -> std::io::Result<()> {
    for (i, frame) in frames.iter().enumerate() {
        if i > 0 && !pause(on_the_wire(frames[i - 1].len(), baud) + FRAME_GAP) {
            return Err(ErrorKind::Interrupted.into());
        }
        let until = Instant::now() + READ_TIMEOUT;
        let mut left = frame.as_slice();
        while !left.is_empty() {
            match port.write(left) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => left = &left[n..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::TimedOut && Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(e),
            }
        }
    }
    // No flush: on a tty it waits for the line to drain, with no limit.
    Ok(())
}

/// How long `bytes` take to leave a line at `baud`: ten bits a byte.
fn on_the_wire(bytes: usize, baud: u32) -> Duration {
    let micros = (bytes as u64).saturating_mul(10_000_000) / u64::from(baud.max(1));
    Duration::from_micros(micros)
}

/// What to say when a search came back with nothing.
///
/// This is what makes searching by default bearable. A receiver nobody asked for or attached is not
/// a fault, so the view names it in a word rather than a fault line, and the search runs again in
/// case one is plugged in mid-capture.
///
/// A receiver the operator *named* is the opposite: silence would leave a capture recording no
/// position for no stated reason. So is one that *was* being read and has gone. A puck out of its
/// socket halfway down a road decides whether a capture uploads, and only the operator can put it
/// back.
fn nothing_found(
    named: Option<&str>,
    lost: Option<&str>,
    why: impl FnOnce(&str) -> String,
) -> GpsStatus {
    match (named, lost) {
        (Some(path), _) => GpsStatus::Failed(why(path)),
        (None, Some(reason)) => GpsStatus::Failed(reason.to_owned()),
        (None, None) => GpsStatus::NoReceiver,
    }
}

/// Why a named port produced no receiver, and the OS's own words when it has any, for the log.
fn why_not(ports: &dyn ReceiverPorts, path: &str) -> (String, Option<String>) {
    match ports.open(path, BAUD_LADDER[0]) {
        Err(e) => (could_not_read(path), Some(e.to_string())),
        // It opened, so it is there and it is not a receiver — or not one talking
        // NMEA, which a u-blox configured to emit only UBX binary is not.
        Ok(_) => (answered_no_nmea(path), None),
    }
}

/// Whether the search's path is still among the attached ports. A receiver moved to another socket
/// returns under another name, and waiting for the old one is what a reader given one literal path
/// does. A failed enumeration counts as present: failing to list is no evidence a working port has
/// gone.
fn still_there(ports: &dyn ReceiverPorts, path: &str) -> bool {
    ports.list().map_or(true, |attached| {
        attached.iter().any(|candidate| candidate.path == path || candidate.device == path)
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Mutex, OnceLock};

    use tracing::Dispatch;
    use tracing::subscriber::NoSubscriber;

    use super::*;

    const GGA: &[u8] = b"$GPGGA,123519.00,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*69";

    /// Poll `done` until it holds or a few seconds pass.
    fn eventually(mut done: impl FnMut() -> bool) -> bool {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        done()
    }

    /// A path the fake has no script for, which it refuses to open as the OS would.
    const NO_SUCH_PORT: &str = "/dev/wartui-test-no-such-port";

    /// What a scripted port does once opened.
    #[derive(Debug, Clone)]
    enum Script {
        /// Refuse to open, for this reason.
        Refuse(ErrorKind),
        /// Refuse to open, in these words.
        RefuseSaying(&'static str),
        /// Yield these bytes, then report the port closed (`Ok(0)`).
        Ends(Vec<u8>),
        /// Yield these bytes, then time out on every read.
        Quiet(Vec<u8>),
    }

    /// What the fake lists, what each path does, and what the reader opened.
    #[derive(Debug, Default)]
    struct Bench {
        listed: Vec<PortCandidate>,
        scripts: HashMap<String, Script>,
        opened: Vec<(String, u32)>,
        unplugged: HashSet<String>,
        /// Every write, by the path it went to and when, in order.
        written: Vec<(String, Vec<u8>, Instant)>,
        /// Paths whose writes fail.
        unwritable: HashSet<String>,
        /// Paths whose next writes fail, and how many.
        failing: HashMap<String, usize>,
        /// Paths whose reads time out, whatever their script holds.
        hushed: HashSet<String>,
    }

    /// The host's ports as a test scripts them. Clones share one [`Bench`].
    #[derive(Debug, Clone, Default)]
    struct FakePorts(Arc<Mutex<Bench>>);

    impl FakePorts {
        /// List `candidate`, and script its path.
        fn attach(self, candidate: PortCandidate, script: Script) -> Self {
            self.script(&candidate.path.clone(), script);
            self.bench().listed.push(candidate);
            self
        }

        /// Script `path` without listing it, as a port only `--gps` names.
        fn script(&self, path: &str, script: Script) {
            self.bench().scripts.insert(path.to_owned(), script);
        }

        /// Take `path` out of the listing and fail its reads.
        fn unplug(&self, path: &str) {
            let mut bench = self.bench();
            bench.listed.retain(|candidate| candidate.path != path);
            bench.unplugged.insert(path.to_owned());
        }

        /// Put `path` back after [`Self::unplug`].
        fn replug(&self, path: &str) {
            self.bench().unplugged.remove(path);
        }

        /// Every `(path, baud)` opened so far, in order.
        fn opened(&self) -> Vec<(String, u32)> {
            self.bench().opened.clone()
        }

        /// Every byte written to `path` so far, in order.
        fn written_to(&self, path: &str) -> Vec<u8> {
            let bench = self.bench();
            bench
                .written
                .iter()
                .filter(|(to, _, _)| to == path)
                .flat_map(|(_, bytes, _)| bytes.clone())
                .collect()
        }

        /// Every write to `path` so far, with when it was made, in order.
        fn writes_to(&self, path: &str) -> Vec<(Vec<u8>, Instant)> {
            let bench = self.bench();
            let to_path = bench.written.iter().filter(|(to, _, _)| to == path);
            to_path.map(|(_, bytes, at)| (bytes.clone(), *at)).collect()
        }

        /// Whether anything at all has been written.
        fn wrote_anything(&self) -> bool {
            !self.bench().written.is_empty()
        }

        /// Fail every write to `path`.
        fn refuse_writes(&self, path: &str) {
            self.bench().unwritable.insert(path.to_owned());
        }

        /// Fail the next `count` writes to `path`.
        fn fail_writes(&self, path: &str, count: usize) {
            self.bench().failing.insert(path.to_owned(), count);
        }

        /// Time out every read of `path` while `hushed`, as a receiver still booting does.
        fn hush(&self, path: &str, hushed: bool) {
            let mut bench = self.bench();
            if hushed {
                bench.hushed.insert(path.to_owned());
            } else {
                bench.hushed.remove(path);
            }
        }

        fn shared(&self) -> Arc<dyn ReceiverPorts> {
            Arc::new(self.clone())
        }

        fn bench(&self) -> std::sync::MutexGuard<'_, Bench> {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        }
    }

    impl ReceiverPorts for FakePorts {
        fn list(&self) -> std::io::Result<Vec<PortCandidate>> {
            Ok(self.bench().listed.clone())
        }

        fn open(&self, path: &str, baud: u32) -> std::io::Result<Box<dyn ReceiverPort>> {
            let mut bench = self.bench();
            bench.opened.push((path.to_owned(), baud));
            if bench.unplugged.contains(path) {
                return Err(ErrorKind::NotFound.into());
            }
            let (bytes, ends) = match bench.scripts.get(path) {
                None => return Err(ErrorKind::NotFound.into()),
                Some(Script::Refuse(kind)) => return Err((*kind).into()),
                Some(Script::RefuseSaying(said)) => return Err(std::io::Error::other(*said)),
                Some(Script::Ends(bytes)) => (bytes.clone(), true),
                Some(Script::Quiet(bytes)) => (bytes.clone(), false),
            };
            let ports = self.clone();
            Ok(Box::new(FakePort { ports, path: path.to_owned(), bytes, at: 0, ends }))
        }
    }

    /// One open scripted port.
    struct FakePort {
        ports: FakePorts,
        path: String,
        bytes: Vec<u8>,
        at: usize,
        ends: bool,
    }

    impl Read for FakePort {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let bench = self.ports.bench();
            if bench.unplugged.contains(&self.path) {
                return Err(std::io::Error::other("the device is gone"));
            }
            let hushed = bench.hushed.contains(&self.path);
            drop(bench);
            if hushed {
                std::thread::sleep(Duration::from_millis(1));
                return Err(ErrorKind::TimedOut.into());
            }
            let left = &self.bytes[self.at..];
            if !left.is_empty() {
                let n = left.len().min(buf.len());
                buf[..n].copy_from_slice(&left[..n]);
                self.at += n;
                return Ok(n);
            }
            if self.ends {
                return Ok(0);
            }
            std::thread::sleep(Duration::from_millis(1));
            Err(ErrorKind::TimedOut.into())
        }
    }

    impl Write for FakePort {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let mut bench = self.ports.bench();
            if bench.unwritable.contains(&self.path) {
                return Err(std::io::Error::other("the device is gone"));
            }
            if let Some(left) = bench.failing.get_mut(&self.path).filter(|left| **left > 0) {
                *left -= 1;
                return Err(std::io::Error::other("the device is gone"));
            }
            bench.written.push((self.path.clone(), buf.to_vec(), Instant::now()));
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Two whole sentences, enough for the search to believe an unknown port.
    fn talk() -> Vec<u8> {
        [GGA, b"\r\n", GGA, b"\r\n"].concat()
    }

    /// A receiver on `path` that says nothing about itself.
    fn puck(path: &str) -> PortCandidate {
        wartui_bridge::ports::candidate(path, Some(0x1546), Some(0x01A7), None)
    }

    #[test]
    fn gps_reader_reads_fix_when_named_port_and_rate_talk_nmea() {
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(talk()));
        let gps = spawn_on(GpsConfig::pinned("/dev/ttyACM0").at_baud(4_800), ports.shared());
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Fixed { .. })));
        assert!(gps.latest().is_some());
        // Port and rate both named leave nothing to probe: the port is opened once, at that rate.
        assert_eq!(ports.opened(), [("/dev/ttyACM0".to_owned(), 4_800)]);
        gps.stop();
    }

    #[test]
    fn gps_reader_settles_on_talking_port_when_search_meets_a_silent_one() {
        // The silent port sorts first and closes at once at every rate, so the search moves on.
        let ports = FakePorts::default()
            .attach(puck("/dev/ttyACM0"), Script::Ends(Vec::new()))
            .attach(puck("/dev/ttyACM1"), Script::Quiet(talk()));
        let gps = spawn_on(GpsConfig::search(), ports.shared());
        let want = Some(("/dev/ttyACM1".to_owned(), BAUD_LADDER[0]));
        assert!(eventually(|| gps.view().settled == want), "{:?}", gps.view());
        let opened = ports.opened();
        for baud in BAUD_LADDER {
            assert!(opened.contains(&("/dev/ttyACM0".to_owned(), baud)), "{opened:?}");
        }
        gps.stop();
    }

    #[test]
    fn gps_reader_opens_no_fleet_board_when_searching() {
        // Both boards would pass for receivers if read, so only the listing keeps them shut.
        use wartui_bridge::ports::{
            CH343_PID, CH343_VID, ESPRESSIF_VID, SERIAL_JTAG_PID, candidate,
        };
        let bridge = candidate("/dev/ttyACM0", Some(CH343_VID), Some(CH343_PID), None);
        let node = candidate("/dev/ttyACM1", Some(ESPRESSIF_VID), Some(SERIAL_JTAG_PID), None);
        let ports = FakePorts::default()
            .attach(bridge, Script::Ends(talk()))
            .attach(node, Script::Ends(talk()))
            .attach(puck("/dev/ttyACM2"), Script::Quiet(talk()));
        let gps = spawn_on(GpsConfig::search(), ports.shared());
        let want = Some(("/dev/ttyACM2".to_owned(), BAUD_LADDER[0]));
        assert!(eventually(|| gps.view().settled == want), "{:?}", gps.view());
        let opened = ports.opened();
        assert!(opened.iter().all(|(path, _)| path == "/dev/ttyACM2"), "{opened:?}");
        gps.stop();
    }

    #[test]
    fn gps_reader_opens_no_reserved_port_when_searching() {
        let ports = FakePorts::default()
            .attach(puck("/dev/ttyACM0"), Script::Ends(talk()))
            .attach(puck("/dev/ttyACM1"), Script::Quiet(talk()));
        let config = GpsConfig::search().reserving(vec!["/dev/ttyACM0".to_owned()]);
        let gps = spawn_on(config, ports.shared());
        let want = Some(("/dev/ttyACM1".to_owned(), BAUD_LADDER[0]));
        assert!(eventually(|| gps.view().settled == want), "{:?}", gps.view());
        let opened = ports.opened();
        assert!(opened.iter().all(|(path, _)| path == "/dev/ttyACM1"), "{opened:?}");
        gps.stop();
    }

    #[test]
    fn gps_reader_reports_no_receiver_when_nothing_is_attached() {
        let ports = FakePorts::default();
        let gps = spawn_on(GpsConfig::search(), ports.shared());
        assert!(eventually(|| gps.view().status == GpsStatus::NoReceiver), "{:?}", gps.view());
        assert_eq!(ports.opened(), []);
        gps.stop();
    }

    #[test]
    fn gps_reader_fails_without_os_words_when_named_port_will_not_open() {
        // The OS's words go to the log; the view names the port.
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Refuse(ErrorKind::PermissionDenied));
        let gps = spawn_on(GpsConfig::pinned("/dev/ttyACM0"), ports.shared());
        let want = GpsStatus::Failed("could not read /dev/ttyACM0".to_owned());
        assert!(eventually(|| gps.view().status == want), "{:?}", gps.view());
        gps.stop();
    }

    #[test]
    fn gps_why_not_keeps_os_words_apart_when_named_port_will_not_open() {
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Refuse(ErrorKind::ResourceBusy));
        let (reason, said) = why_not(&ports, "/dev/ttyACM0");
        assert_eq!(reason, "could not read /dev/ttyACM0");
        let busy = std::io::Error::from(ErrorKind::ResourceBusy).to_string();
        assert_eq!(said, Some(busy));
        assert_eq!(wartui_bridge::reasons::stack_words_in(&reason), None);
    }

    #[test]
    fn gps_reader_says_port_is_no_longer_attached_when_it_leaves_the_listing() {
        let ports = FakePorts::default().attach(puck("/dev/ttyACM0"), Script::Quiet(talk()));
        let gps = spawn_on(GpsConfig::search(), ports.shared());
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Fixed { .. })));
        ports.unplug("/dev/ttyACM0");
        let want = GpsStatus::Failed("/dev/ttyACM0 is no longer attached".to_owned());
        assert!(eventually(|| gps.view().status == want), "{:?}", gps.view());
        gps.stop();
    }

    #[test]
    fn gps_reader_stands_down_without_a_fault_when_suspended() {
        // A receiver read and then lost is a fault. Standing down clears it, holds no port, and
        // resumes as a fresh search, which has nothing to report as lost.
        let ports = FakePorts::default().attach(puck("/dev/ttyACM0"), Script::Quiet(talk()));
        let gps = spawn_on(GpsConfig::search(), ports.shared());
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Fixed { .. })));
        ports.unplug("/dev/ttyACM0");
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Failed(_))));
        gps.set_suspended(true);
        assert!(eventually(|| gps.view().status == GpsStatus::Connecting));
        // Held there, not retried into another fault.
        std::thread::sleep(MIN_BACKOFF * 2);
        assert_eq!(gps.view().status, GpsStatus::Connecting);
        assert_eq!(gps.view().settled, None);
        gps.set_suspended(false);
        assert!(eventually(|| gps.view().status == GpsStatus::NoReceiver), "{:?}", gps.view());
        gps.stop();
    }

    #[test]
    fn gps_reader_ignores_suspension_when_port_is_pinned() {
        let gps =
            spawn_on(GpsConfig::pinned(NO_SUCH_PORT).at_baud(9_600), FakePorts::default().shared());
        gps.set_suspended(true);
        assert!(!gps.is_suspended());
        gps.stop();
    }

    #[test]
    fn gps_reader_reports_pinned_when_operator_names_the_port() {
        let gps =
            spawn_on(GpsConfig::pinned(NO_SUCH_PORT).at_baud(9_600), FakePorts::default().shared());
        assert!(gps.is_pinned());
        gps.stop();
        assert!(!Gps::detached().is_pinned());
        assert!(!Gps::bridged(DEFAULT_MAX_AGE).is_pinned());
    }

    #[test]
    fn gps_reader_reports_no_failure_when_read_ends_on_a_halt() {
        // A port that keeps talking ends its read only on a halt, which is not the port failing.
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(talk()));
        let suspended = Gps::for_reader(false, false, DEFAULT_MAX_AGE);
        suspended.set_suspended(true);
        let stopped = Gps::for_reader(false, false, DEFAULT_MAX_AGE);
        stopped.stop();
        for gps in [&suspended, &stopped] {
            let reader = Reader::new(gps, &ports);
            let port = ports.open("/dev/ttyACM0", BAUD_LADDER[0]).expect("a scripted port");
            let link = ReceiverLink::Serial;
            assert_eq!(reader.read_port("/dev/ttyACM0", BAUD_LADDER[0], link, port), None);
        }
    }

    #[test]
    fn gps_reader_sets_only_sampled_reasons_without_os_words_when_os_words_feed_them() {
        // The OS's words, as a stack gives them, fed in wherever an `io::Error` reaches a reason.
        const POISON: &str = "GATT status 257 CCCD D-Bus org.bluez.Error.Failed os error 16";
        /// A port whose every read fails in [`POISON`]'s words.
        struct Failing;
        impl Read for Failing {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other(POISON))
            }
        }
        impl Write for Failing {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other(POISON))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::RefuseSaying(POISON));
        let gps = Gps::for_reader(false, false, DEFAULT_MAX_AGE);
        let reader = Reader::new(&gps, &ports);
        let serial = ReceiverLink::Serial;
        let reasons = [
            why_not(&ports, "/dev/ttyACM0").0,
            reader.read_port("/dev/ttyACM0", 9_600, serial, Box::new(Failing)).expect("a failure"),
            reader
                .read_port("/dev/ttyACM0", 9_600, serial, Box::new(std::io::empty()))
                .expect("closed"),
        ];
        let samples = failure_samples();
        for reason in reasons {
            assert!(samples.contains(&reason), "{reason} is not sampled");
        }
        for sample in samples {
            assert!(!sample.contains("257") && !sample.contains("org.bluez"), "{sample}");
            assert_eq!(wartui_bridge::reasons::stack_words_in(&sample), None, "{sample}");
        }
    }

    #[test]
    fn gps_reader_logs_a_failure_once_when_the_port_keeps_failing_alike() {
        // The search retries a named port every backoff, and each pass would log the OS's words.
        let ports = FakePorts::default();
        let gps = Gps::for_reader(false, false, DEFAULT_MAX_AGE);
        let reader = Reader::new(&gps, &ports);
        reader.log_failure("could not read /dev/ttyACM0", &"No such file or directory");
        assert_eq!(reader.logged.borrow().as_deref(), Some("could not read /dev/ttyACM0"));
        reader.log_failure("could not read /dev/ttyACM1", &"Permission denied");
        assert_eq!(reader.logged.borrow().as_deref(), Some("could not read /dev/ttyACM1"));
    }

    /// `ports` held to the USB port `1-1.1`, over the scratch sysfs at `sysfs`.
    #[cfg(unix)]
    fn behind_usb_a(ports: &FakePorts, sysfs: &std::path::Path) -> Arc<dyn ReceiverPorts> {
        let location = "1-1.1".to_owned();
        Arc::new(Behind { ports: ports.shared(), location, sysfs: sysfs.to_owned() })
    }

    /// A receiver at the device node `device`, which a udev link names.
    #[cfg(unix)]
    fn linked_puck(device: &str) -> PortCandidate {
        PortCandidate { path: "/dev/serial/by-id/usb-hub-if00".to_owned(), ..puck(device) }
    }

    #[cfg(unix)]
    #[test]
    fn gps_reader_opens_only_ports_behind_location_when_search_is_held_to_one() {
        use crate::discover::tests::plug;

        // Every one talks NMEA and passes the vendor rule, so only where each is keeps it shut.
        let sysfs = tempfile::tempdir().expect("a temp dir");
        plug(sysfs.path(), "ttyACM0", "1-1/1-1.3");
        plug(sysfs.path(), "ttyACM1", "1-1/1-1.10");
        plug(sysfs.path(), "ttyUSB0", "1-1/1-1.1/1-1.1.2");
        let ports = FakePorts::default()
            .attach(puck("/dev/ttyACM0"), Script::Ends(talk()))
            .attach(puck("/dev/ttyACM1"), Script::Ends(talk()))
            .attach(puck("/dev/ttyACM2"), Script::Ends(talk()))
            .attach(linked_puck("/dev/ttyUSB0"), Script::Ends(talk()));
        ports.script("/dev/ttyUSB0", Script::Quiet(talk()));
        let gps = spawn_on(GpsConfig::search(), behind_usb_a(&ports, sysfs.path()));
        // Settled and opened by its device node, never by the link.
        let want = Some(("/dev/ttyUSB0".to_owned(), BAUD_LADDER[0]));
        assert!(eventually(|| gps.view().settled == want), "{:?}", gps.view());
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Fixed { .. })));
        let opened = ports.opened();
        assert!(opened.iter().all(|(path, _)| path == "/dev/ttyUSB0"), "{opened:?}");
        gps.stop();
    }

    #[cfg(unix)]
    #[test]
    fn gps_reader_opens_no_fleet_board_when_one_is_behind_location() {
        use crate::discover::tests::plug;
        use wartui_bridge::ports::{CH343_PID, CH343_VID, candidate};

        let sysfs = tempfile::tempdir().expect("a temp dir");
        plug(sysfs.path(), "ttyACM2", "1-1/1-1.1/1-1.1.1");
        let bridge = candidate("/dev/ttyACM2", Some(CH343_VID), Some(CH343_PID), None);
        let ports = FakePorts::default().attach(bridge, Script::Ends(talk()));
        let gps = spawn_on(GpsConfig::search(), behind_usb_a(&ports, sysfs.path()));
        assert!(eventually(|| gps.view().status == GpsStatus::NoReceiver), "{:?}", gps.view());
        assert_eq!(ports.opened(), []);
        gps.stop();
    }

    #[cfg(unix)]
    #[test]
    fn gps_ports_refuse_open_when_port_left_location_since_it_was_listed() {
        use crate::discover::tests::plug;

        let sysfs = tempfile::tempdir().expect("a temp dir");
        plug(sysfs.path(), "ttyUSB0", "1-1/1-1.1");
        let ports = FakePorts::default().attach(puck("/dev/ttyUSB0"), Script::Quiet(talk()));
        let behind = behind_usb_a(&ports, sysfs.path());
        let listed = behind.list().expect("listed");
        assert_eq!(listed.len(), 1);
        assert!(behind.open(&listed[0].path, 9_600).is_ok());
        assert_eq!(ports.opened().len(), 1);

        // Another port takes the name.
        plug(sysfs.path(), "ttyUSB0", "1-1/1-1.3");
        assert!(behind.open(&listed[0].path, 9_600).is_err());
        assert_eq!(ports.opened().len(), 1, "never asked of the host");
        assert_eq!(behind.list().expect("listed"), []);
    }

    /// The receiver's `ACK-ACK` to a `CFG-VALSET`, as it arrives on the wire.
    const ACK_VALSET: [u8; 10] = [0xB5, 0x62, 0x05, 0x01, 0x02, 0x00, 0x06, 0x8A, 0x98, 0xC1];

    /// A reader of `config` over `ports`, its rate asked for first when `rate` is given, as a
    /// session asks before the reader can settle.
    fn spawn_wanting(config: GpsConfig, ports: &FakePorts, rate: Option<u8>) -> Gps {
        let gps = Gps::for_reader(config.port.is_some(), config.baud.is_some(), config.max_age);
        if let Some(rate) = rate {
            gps.want_rate(rate);
        }
        run_on(&gps, config, ports.shared());
        gps
    }

    /// The bytes [`host_config`] writes to a receiver read over `link`, end to end.
    fn config_bytes(rate: u8, sky: bool, baud: u32, link: ReceiverLink) -> Vec<u8> {
        host_config(rate, sky, baud, link).concat()
    }

    /// A reader of `config` over `ports`, asked for 5 Hz with the sky before it can settle.
    fn spawn_wanting_sky(config: GpsConfig, ports: &FakePorts) -> Gps {
        let gps = Gps::for_reader(config.port.is_some(), config.baud.is_some(), config.max_age);
        gps.want_rate(5);
        gps.want_sky(true);
        run_on(&gps, config, ports.shared());
        gps
    }

    #[test]
    fn gps_reader_writes_nothing_when_searching() {
        // The silent port sorts first and is listened to at every rate; the talking one is listened
        // to before it is settled on. Only the settled port is written, once.
        let ports = FakePorts::default()
            .attach(puck("/dev/ttyACM0"), Script::Ends(Vec::new()))
            .attach(puck("/dev/ttyACM1"), Script::Quiet(talk()));
        let gps = spawn_wanting(GpsConfig::search(), &ports, Some(5));
        let want = config_bytes(5, false, BAUD_LADDER[0], ReceiverLink::OwnUsb);
        assert!(eventually(|| ports.written_to("/dev/ttyACM1") == want), "{:?}", gps.view());
        assert!(ports.written_to("/dev/ttyACM0").is_empty());
        let opened = ports.opened();
        assert!(
            opened.iter().filter(|(path, _)| path == "/dev/ttyACM1").count() >= 2,
            "{opened:?}"
        );
        gps.stop();
    }

    #[test]
    fn gps_reader_writes_config_when_settled_port_opens_and_rate_wanted() {
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(talk()));
        let config = GpsConfig::pinned("/dev/ttyACM0").at_baud(4_800);
        let gps = spawn_wanting(config, &ports, Some(5));
        // Capped by the line: 2 Hz at 4800 baud.
        let want = config_bytes(2, false, 9_600, ReceiverLink::Serial);
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == want));
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Fixed { .. })));
        assert_eq!(gps.view().written_rate_hz, Some(2), "the rate the line allows");
        gps.stop();
    }

    #[test]
    fn gps_reader_writes_nothing_when_port_opens_until_first_sentence_arrives() {
        // A serial chip that enumerates while its receiver still boots.
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(talk()));
        ports.hush("/dev/ttyACM0", true);
        let gps = spawn_wanting(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), &ports, Some(5));
        assert!(eventually(|| !ports.opened().is_empty()));
        std::thread::sleep(READ_TIMEOUT * 2);
        assert!(!ports.wrote_anything());

        ports.hush("/dev/ttyACM0", false);
        let want = config_bytes(5, false, 9_600, ReceiverLink::Serial);
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == want), "{:?}", gps.view());
        gps.stop();
    }

    #[test]
    fn gps_reader_writes_config_again_when_earlier_write_failed() {
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(talk()));
        ports.fail_writes("/dev/ttyACM0", 1);
        let gps = spawn_wanting(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), &ports, Some(5));
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Fixed { .. })));
        // The failed write noted nothing, and its retry goes whole.
        let want = config_bytes(5, false, 9_600, ReceiverLink::Serial);
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == want), "{:?}", gps.view());
        assert!(eventually(|| gps.view().written_rate_hz == Some(5)));
        assert_eq!(ports.bench().failing.get("/dev/ttyACM0"), Some(&0), "the first write failed");
        assert!(matches!(gps.view().status, GpsStatus::Fixed { .. }), "{:?}", gps.view());
        gps.stop();
    }

    #[test]
    fn gps_reader_writes_nothing_when_no_rate_wanted() {
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(talk()));
        let gps = spawn_wanting(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), &ports, None);
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Fixed { .. })));
        // A sky alone asks for no rate.
        gps.want_sky(true);
        std::thread::sleep(READ_TIMEOUT * 2);
        assert!(!ports.wrote_anything());
        gps.stop();
    }

    #[test]
    fn gps_reader_pauses_between_frames_when_writing_config() {
        // A receiver's command parser overruns on the whole set in one burst, so each frame goes
        // alone, after the one before it has left the line and the line has been idle a while.
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(talk()));
        let gps = spawn_wanting(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), &ports, Some(5));
        let frames = host_config(5, false, 9_600, ReceiverLink::Serial);
        assert!(eventually(|| ports.writes_to("/dev/ttyACM0").len() >= frames.len()));
        gps.stop();
        let writes = ports.writes_to("/dev/ttyACM0");
        let written: Vec<&Vec<u8>> = writes.iter().map(|(bytes, _)| bytes).collect();
        assert_eq!(written, frames.iter().collect::<Vec<_>>(), "one write per frame");
        for (i, pair) in writes.windows(2).enumerate() {
            let gap = pair[1].1.duration_since(pair[0].1);
            let least = on_the_wire(frames[i].len(), 9_600) + FRAME_GAP;
            assert!(gap >= least, "frame {}: {gap:?} after the one before, under {least:?}", i + 1);
        }
    }

    #[test]
    fn gps_reader_writes_config_again_when_rate_or_sky_changes() {
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(talk()));
        let gps = spawn_wanting(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), &ports, Some(5));
        let mut want = config_bytes(5, false, 9_600, ReceiverLink::Serial);
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == want));

        gps.want_sky(true);
        want.extend(config_bytes(5, true, 9_600, ReceiverLink::Serial));
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == want));

        gps.want_rate(2);
        want.extend(config_bytes(2, true, 9_600, ReceiverLink::Serial));
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == want));

        // No change, nothing written.
        gps.want_rate(2);
        std::thread::sleep(READ_TIMEOUT * 2);
        assert_eq!(ports.written_to("/dev/ttyACM0"), want);
        gps.stop();
    }

    #[test]
    fn gps_reader_writes_config_again_when_port_reopens_after_unplug() {
        // A replug or a power cycle loses the receiver's RAM configuration.
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(talk()));
        let gps = spawn_wanting(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), &ports, Some(5));
        let once = config_bytes(5, false, 9_600, ReceiverLink::Serial);
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == once));

        ports.unplug("/dev/ttyACM0");
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Failed(_))));
        ports.replug("/dev/ttyACM0");
        let twice = [once.as_slice(), &once].concat();
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == twice), "{:?}", gps.view());
        gps.stop();
    }

    /// The start of one sentence run into a later whole one, as an open can deliver first, then
    /// [`talk`].
    fn spliced_talk() -> Vec<u8> {
        [&GGA[..24], GGA, b"\r\n", &talk()].concat()
    }

    #[test]
    fn gps_reader_counts_no_rejected_line_when_stream_opens_on_a_spliced_line() {
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(spliced_talk()));
        let gps = spawn_on(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), ports.shared());
        assert!(eventually(|| gps.view().counters.fixes == 2), "{:?}", gps.view());
        assert_eq!(gps.view().counters.rejected, 0);
        gps.stop();
    }

    #[test]
    fn gps_reader_counts_no_rejected_line_when_port_reopens_on_a_spliced_line() {
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Quiet(spliced_talk()));
        let gps = spawn_on(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), ports.shared());
        assert!(eventually(|| gps.view().counters.fixes == 2), "{:?}", gps.view());

        ports.unplug("/dev/ttyACM0");
        assert!(eventually(|| matches!(gps.view().status, GpsStatus::Failed(_))));
        ports.replug("/dev/ttyACM0");
        // Each open yields two fixes, so the third and fourth come from the second one.
        assert!(eventually(|| gps.view().counters.fixes == 4), "{:?}", gps.view());
        assert_eq!(gps.view().counters.rejected, 0);
        gps.stop();
    }

    #[test]
    fn gps_reader_counts_no_rejected_line_when_ubx_ack_arrives() {
        let ports = FakePorts::default();
        let stream = [GGA, b"\r\n", &ACK_VALSET, GGA, b"\r\n"].concat();
        ports.script("/dev/ttyACM0", Script::Quiet(stream));
        let gps = spawn_wanting(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), &ports, Some(5));
        assert!(eventually(|| gps.view().counters.fixes == 2), "{:?}", gps.view());
        assert_eq!(gps.view().counters.rejected, 0);
        gps.stop();
    }

    #[test]
    fn gps_reader_keeps_status_when_rate_write_fails() {
        // A failed write shows nothing of its own; its error goes to the log, once per open.
        let ports = FakePorts::default();
        ports.script("/dev/ttyACM0", Script::Ends(talk()));
        ports.refuse_writes("/dev/ttyACM0");
        let gps = Gps::for_reader(true, true, DEFAULT_MAX_AGE);
        gps.want_rate(5);
        let reader = Reader::new(&gps, &ports);
        // Other tests' reader threads reach the same warning with no subscriber.
        ANCHOR.get_or_init(|| Dispatch::new(NoSubscriber::default()));
        let logged = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(logged.clone())
            .with_max_level(tracing::Level::WARN)
            .with_ansi(false)
            .finish();
        let port = ports.open("/dev/ttyACM0", 9_600).expect("a scripted port");
        let ended = tracing::subscriber::with_default(subscriber, || {
            gps.want_sky(true);
            reader.read_port("/dev/ttyACM0", 9_600, ReceiverLink::Serial, port)
        });
        assert_eq!(ended.as_deref(), Some(PORT_CLOSED));
        assert!(matches!(gps.view().status, GpsStatus::Fixed { .. }), "{:?}", gps.view());
        assert_eq!(gps.view().written_rate_hz, None, "nothing went through");
        let logged = logged.text();
        assert_eq!(logged.matches("could not set the GPS receiver's rate").count(), 1, "{logged}");
        assert!(logged.contains("the device is gone"), "{logged}");
    }

    #[test]
    fn gps_reader_writes_own_usb_config_when_listed_port_is_ublox() {
        // u-blox's vendor ID shows only on its own USB, which has no line: 5 Hz with the sky at
        // 9600, sentences on USB only.
        let ports = FakePorts::default().attach(puck("/dev/ttyACM0"), Script::Quiet(talk()));
        let gps = spawn_wanting_sky(GpsConfig::search().at_baud(9_600), &ports);
        let want = config_bytes(5, true, 9_600, ReceiverLink::OwnUsb);
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == want), "{:?}", gps.view());
        assert!(eventually(|| gps.view().written_rate_hz == Some(5)), "{:?}", gps.view());
        gps.stop();
    }

    #[test]
    fn gps_reader_writes_serial_config_when_listed_port_is_another_vendor() {
        // A puck behind a CP210x: UART1 is read, and the line caps it to 1 Hz with the sky.
        let uart =
            wartui_bridge::ports::candidate("/dev/ttyUSB0", Some(0x10C4), Some(0xEA60), None);
        let ports = FakePorts::default().attach(uart, Script::Quiet(talk()));
        let gps = spawn_wanting_sky(GpsConfig::search().at_baud(9_600), &ports);
        let want = config_bytes(5, true, 9_600, ReceiverLink::Serial);
        assert!(eventually(|| ports.written_to("/dev/ttyUSB0") == want), "{:?}", gps.view());
        assert!(eventually(|| gps.view().written_rate_hz == Some(1)), "{:?}", gps.view());
        gps.stop();
    }

    #[test]
    fn gps_reader_writes_own_usb_config_when_named_port_is_listed_as_ublox() {
        let ports = FakePorts::default().attach(puck("/dev/ttyACM0"), Script::Quiet(talk()));
        let gps = spawn_wanting_sky(GpsConfig::pinned("/dev/ttyACM0").at_baud(9_600), &ports);
        let want = config_bytes(5, true, 9_600, ReceiverLink::OwnUsb);
        assert!(eventually(|| ports.written_to("/dev/ttyACM0") == want), "{:?}", gps.view());
        assert!(eventually(|| gps.view().written_rate_hz == Some(5)), "{:?}", gps.view());
        gps.stop();
    }

    #[test]
    fn gps_reader_drops_fix_mode_when_config_turns_sky_off() {
        // A cold receiver's GSA says no fix, then the write turns GSA off, then GGA says fixed.
        // The first read takes 512 bytes, so GSAs land before the write and the GGA after.
        const GSA_NO_FIX: &[u8] = b"$GPGSA,A,1,,,,,,,,,,,,,99.99,99.99,99.99*30\r\n";
        let mut stream = Vec::new();
        while stream.len() < 512 {
            stream.extend_from_slice(GSA_NO_FIX);
        }
        stream.extend_from_slice(&[GGA, b"\r\n"].concat());
        let ports = FakePorts::default();
        ports.script("/dev/ttyUSB0", Script::Ends(stream));
        let gps = Gps::for_reader(true, true, DEFAULT_MAX_AGE);
        gps.want_rate(5);
        let reader = Reader::new(&gps, &ports);
        let port = ports.open("/dev/ttyUSB0", 9_600).expect("a scripted port");
        let ended = reader.read_port("/dev/ttyUSB0", 9_600, ReceiverLink::Serial, port);
        assert_eq!(ended.as_deref(), Some(PORT_CLOSED));
        assert_eq!(
            ports.written_to("/dev/ttyUSB0"),
            config_bytes(5, false, 9_600, ReceiverLink::Serial)
        );
        let view = gps.view();
        assert_eq!(view.sky.mode, None, "{view:?}");
        assert_eq!(view.sky.quality, Some(1), "{view:?}");
    }

    /// A dispatcher that wants no line, registered once and never dropped, so a thread with no
    /// subscriber cannot have tracing cache a line as unwanted. `wartui-bridge`'s `log_capture`
    /// says why.
    static ANCHOR: OnceLock<Dispatch> = OnceLock::new();

    /// A log held in memory.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Captured {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|e| e.into_inner())).into_owned()
        }
    }

    impl Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl tracing_subscriber::fmt::MakeWriter<'_> for Captured {
        type Writer = Self;

        fn make_writer(&self) -> Self {
            self.clone()
        }
    }

    #[test]
    fn nothing_found_is_no_receiver_when_none_named_or_lost() {
        // Searching is the default, so this is most captures. A fault here would be
        // a fault on the view of every run made without a GPS.
        assert_eq!(nothing_found(None, None, |_| unreachable!()), GpsStatus::NoReceiver);
    }

    #[test]
    fn nothing_found_fails_when_named_port_missing() {
        let status =
            nothing_found(Some("/dev/ttyNOPE"), None, |path| format!("{path}: no such device"));
        assert_eq!(status, GpsStatus::Failed("/dev/ttyNOPE: no such device".to_owned()));
    }

    #[test]
    fn nothing_found_fails_when_read_port_lost() {
        // Measured on the bench: pulling the puck mid-capture left the header with
        // nothing to say about it while the rows quietly stopped carrying a
        // position. The red `pos none` line is the alarm; this is the reason.
        let gone =
            nothing_found(None, Some("/dev/ttyACM0 is no longer attached"), |_| unreachable!());
        assert_eq!(gone, GpsStatus::Failed("/dev/ttyACM0 is no longer attached".to_owned()));
        // And a port still attached that has stopped talking says that instead, so
        // nobody is sent to check a cable that is plugged in.
        let quiet =
            nothing_found(None, Some("/dev/ttyACM0 stopped sending NMEA"), |_| unreachable!());
        assert_eq!(quiet, GpsStatus::Failed("/dev/ttyACM0 stopped sending NMEA".to_owned()));
    }
}
