//! Talking to a real bridge through its board's CH343, at [`HOST_BAUD`].
//!
//! Deliberately built on blocking reads and writes on dedicated threads rather than an async
//! serial crate. A tty file descriptor is a poor fit for kqueue/epoll readiness, and the extra
//! hop costs latency on every frame, an update's windowed records and the scan's start and stop
//! among them. Two threads and a pair of channels are simpler and more predictable.
//!
//! Everything here is protocol: which ports a sweep opens, what goes into them and how long
//! each is worth. The ports themselves are a [`Ports`] adapter's, opened as a
//! [`SerialPipe`](crate::pipe::SerialPipe) whose contract (`pipe`) the threads below rely on;
//! `wartui-desktop`'s `SerialPorts` is the one built on `serialport`.
//!
//! **A reason is a line from [`reasons`](crate::reasons), and the OS's words go to the log.** A
//! connection's end carries both apart ([`Down`]), and [`supervise`] logs the OS's words beside the
//! reason on the lines it writes, so one `--log-file` holds both and no screen shows them. A sweep
//! that tried several ports gives one reason for all of them, and the log holds each port's. The
//! calls a command makes with no supervisor, [`discover_ports`], [`discover_bridges`], [`probe`]
//! and [`probe_all`], log their own failures' words. Each failure is logged once, where it is
//! reported, and a repeat is the same line in the same words.
//!
//! [`HOST_BAUD`]: wartui_proto::link::HOST_BAUD

use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, watch};
use wartui_proto::bus::Version;
use wartui_proto::link::{
    BridgeToHost, FrameAccumulator, HostToBridge, MAX_FRAME, MAX_HOST_FRAME, Reads, decode_frame,
};
use wartui_proto::mac::{self, Mac};

use crate::gate::{Admitted, Gate};
// The tests here pin the rule the gate applies, as serial's connections live it.
#[cfg(test)]
use crate::gate::is_a_new_life;
use crate::pipe::{Abort, Ports, SerialParts};
use crate::ports::{self, PortCandidate};
use crate::reasons::{self, LastDown, USB_DROPPED};
use crate::remember::BridgeMemory;
use crate::spec::BridgeSpec;
use crate::wire::encode_for_wire;
use crate::{
    BridgeCore, Compatibility, DisconnectCause, LinkEvent, LinkHandle, TransportError, link_pair,
};

/// How long one tick of the patience below is, and how often a CH343 is asked again. The
/// first tick of a tokio interval fires immediately, which is when the first `Identify` goes
/// out.
const IDENTIFY_INTERVAL: Duration = Duration::from_millis(500);

/// How long to wait for a board when there is no other to try, in ticks of
/// [`IDENTIFY_INTERVAL`].
///
/// The thirteenth tick gives up, at 6.0 s — a second past the CLI's five-second
/// notice, so the operator reads the long form before the one-line reason. Long
/// because a bridge still starting is not a hung one, and the remedy for a hung one
/// (`wartui reset`) is worth being sure about.
///
/// Patience is about how long a board is worth *before another is tried*. With
/// another attached, a board gets [`PROBE_TICKS`]: opening the others costs a second
/// and a half each, and waiting the full six for a board that may not be the bridge
/// would put the answer past the notice the CLI prints at five. A board passed over
/// that way is tried again on the next pass, 750 ms later.
const SETTLE_TICKS: u32 = 12;

/// How long a board gets when there is another to try, in the same ticks.
///
/// 1.5 s, because a healthy bridge answers in about two milliseconds
/// (`docs/phase-3-findings.md`). Passing over the real bridge costs a retry rather than a
/// failure, which is the trade [`SETTLE_TICKS`] explains.
const PROBE_TICKS: u32 = 3;

/// How many undecodable frames from an unproven board before it is passed over.
///
/// A device behind a CH343 that speaks something else talks constantly and none of it
/// is a frame, so this is the difference between rejecting one in a tenth of a second
/// and waiting out [`PROBE_TICKS`]. A P4 that is booting reads the same way: its
/// bootloader prints for about 250 ms at 115200 baud, garbage at the link's rate. One
/// passed over for that is tried again on the next pass, by when it has booted. It is
/// never applied to a proven board: a bridge forwarding a busy fleet down a bad cable,
/// or rebooting under a held connection, produces these too, and giving up on it would
/// tear down a working link.
const PROBE_GARBLE_LIMIT: u32 = 64;

/// The longest a proven connection goes without writing a frame.
///
/// The P4 writes to a host only while it hears one, and stops [`HOST_SILENCE_SECS`] after the last
/// frame it decodes (`firmware/p4-bridge/src/host.rs`). A command waiting on something else — an
/// operator's answer, an image build, a node's heartbeat — would otherwise go deaf partway. So a
/// connection that has written nothing for this long sends a `GetStatus`, or an `Identify` toward
/// an incompatible bridge, which cannot decode this host's `GetStatus`. Twice the engine's 5 s
/// status poll, so a running capture never needs one: the engine checks for a due poll only on its
/// tick, and a keepalive on the same interval would usually fire first and double the polls. Never
/// before the first `Ready`: until then the board is unproven ([`connect`]).
///
/// [`HOST_SILENCE_SECS`]: wartui_proto::link::HOST_SILENCE_SECS
const KEEPALIVE: Duration = Duration::from_secs(10);

/// How long a connection's end waits for its port's handles to close.
///
/// A healthy port's threads end within one [`READ_TIMEOUT`](crate::pipe::READ_TIMEOUT). One the
/// kernel holds in `write` or `close` is left behind after this ([`connect`]).
const PORT_CLOSE_WITHIN: Duration = Duration::from_secs(2);

/// Why a connection or a pass ended: the operator's line, and the OS's words for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Down {
    reason: String,
    said: Option<String>,
}

impl Down {
    /// `reason`, with no words of the OS's.
    fn plain(reason: impl Into<String>) -> Self {
        Self { reason: reason.into(), said: None }
    }

    /// `reason`, and the OS's words `said`.
    fn said(reason: impl Into<String>, said: impl ToString) -> Self {
        Self { reason: reason.into(), said: Some(said.to_string()) }
    }

    /// A [`TransportError`]'s text, and its OS's words.
    fn of(error: &TransportError) -> Self {
        Self { reason: error.to_string(), said: error.said().map(str::to_owned) }
    }

    /// For the log: `port`, its reason, and the OS's words when there are any.
    fn on(&self, port: &str) -> String {
        match &self.said {
            Some(said) => format!("{port}: {} ({said})", self.reason),
            None => format!("{port}: {}", self.reason),
        }
    }
}

/// Log `error`, which no transport's supervisor reports, with the OS's words: the one record of
/// them for a command that only prints its text.
fn logged(error: TransportError) -> TransportError {
    tracing::warn!(reason = %error, said = error.said(), "the serial ports failed");
    error
}

/// Slowest retry after a sweep that opened several boards and found no bridge.
///
/// A sweep costs an open and a wait per board, so repeating one every
/// `reconnect_delay` would have wartui opening every attached tty twice a second
/// for as long as it runs. A single candidate keeps the short delay: retrying one
/// port is cheap, and it is the case where something is about to be plugged in.
const MAX_SWEEP_DELAY: Duration = Duration::from_secs(5);

/// Every board of the fleet attached: the CH343s and any node on USB.
///
/// # Errors
/// [`TransportError::Enumerate`] if the ports cannot be listed.
pub fn discover_ports(ports: &dyn Ports) -> Result<Vec<PortCandidate>, TransportError> {
    Ok(boards_among(ports.list().map_err(logged)?))
}

/// The fleet's boards out of everything the OS listed, for a caller that lists the ports itself
/// and logs a failed listing its own way.
#[must_use]
pub fn boards_among(mut listed: Vec<PortCandidate>) -> Vec<PortCandidate> {
    listed.retain(|candidate| {
        ports::is_wartui_board(candidate) && ports::is_usable_path(&candidate.path)
    });
    listed
}

/// The CH343s attached, the only ports worth writing to when looking for a bridge.
///
/// # Errors
/// [`TransportError::Enumerate`] if the ports cannot be listed.
pub fn discover_bridges(ports: &dyn Ports) -> Result<Vec<PortCandidate>, TransportError> {
    Ok(bridges_among(ports.list().map_err(logged)?))
}

/// The CH343s out of everything the OS listed.
#[must_use]
pub fn bridges_among(mut listed: Vec<PortCandidate>) -> Vec<PortCandidate> {
    listed.retain(ports::could_be_a_bridge);
    listed
}

/// How long a probe waits for `Ready`, asking again every [`IDENTIFY_INTERVAL`].
///
/// Longer than the P4's boot silence: it announces nothing until its C6 answers or
/// `wartui_proto::split::RADIO_WAIT_MS` (2 s) passes, behind about 250 ms of bootloader. A
/// probe right after a reset or a replug would otherwise read a booting bridge as absent.
pub const PROBE_WAIT: Duration = Duration::from_secs(3);

/// How often a connection asks and how long it waits, which only a test sets to other than
/// [`IDENTIFY_INTERVAL`], [`KEEPALIVE`] and [`PROBE_WAIT`].
#[derive(Debug, Clone, Copy)]
struct Cadence {
    identify_every: Duration,
    keepalive: Duration,
    probe_wait: Duration,
}

impl Default for Cadence {
    fn default() -> Self {
        Self { identify_every: IDENTIFY_INTERVAL, keepalive: KEEPALIVE, probe_wait: PROBE_WAIT }
    }
}

/// A CH343 asked which bridge it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probed {
    /// The port as the OS listed it.
    pub candidate: PortCandidate,
    /// Why the port did not open, as the transport words it, or `None` when it opened.
    pub refused: Option<String>,
    /// The address its `Ready` named, when one came.
    pub mac: Option<Mac>,
    /// The device firmware's version its `Ready` named, when one came.
    pub version: Option<Version>,
}

impl Probed {
    /// The bridge's address if it answered, else its path.
    #[must_use]
    pub fn label(&self) -> String {
        self.mac.map_or_else(|| self.candidate.path.clone(), |mac| mac::full(&mac).to_string())
    }
}

/// Ask the board on `candidate` which bridge it is: open it, send `Identify` every
/// `IDENTIFY_INTERVAL`, and wait up to `PROBE_WAIT` for its `Ready`.
///
/// The one way to learn a P4 bridge's address, since its CH343 reports a serial number of its
/// own (`ports`). Only CH343s are probed, and a CH343 always drains its UART, so asking again
/// costs nothing and reaches a P4 that lost the first `Identify` while booting.
pub async fn probe(ports: &Arc<dyn Ports>, candidate: PortCandidate) -> Probed {
    told(probe_with(ports, candidate, PROBE_WAIT, IDENTIFY_INTERVAL).await)
}

/// [`probe`] each candidate in turn, never at once, in the order given.
pub async fn probe_all(ports: &Arc<dyn Ports>, candidates: &[PortCandidate]) -> Vec<Probed> {
    let asked = probe_each(ports, candidates, PROBE_WAIT, IDENTIFY_INTERVAL).await;
    asked.into_iter().map(told).collect()
}

/// A probe, and why its port did not open, when it did not.
type Asked = (Probed, Option<TransportError>);

/// A probe a command asked for, its port's failure to open logged: no supervisor reports it.
fn told((probed, unopened): Asked) -> Probed {
    if let Some(error) = unopened {
        let (port, said) = (&probed.candidate.path, error.said());
        tracing::warn!(port = %port, reason = %error, said, "the probe could not open the port");
    }
    probed
}

/// [`probe`], waiting up to `wait` and asking every `every`.
async fn probe_with(
    ports: &Arc<dyn Ports>,
    candidate: PortCandidate,
    wait: Duration,
    every: Duration,
) -> Asked {
    let ports = Arc::clone(ports);
    let asking = candidate.clone();
    let asked =
        tokio::task::spawn_blocking(move || probe_port(ports.as_ref(), &asking, wait, every)).await;
    let (answer, refused, error) = match asked {
        Ok(Ok(answer)) => (answer, None, None),
        Ok(Err(error)) => (None, Some(error.to_string()), Some(error)),
        Err(_) => (None, Some(reasons::unusable(&candidate.path)), None),
    };
    let (mac, version) = answer.unzip();
    (Probed { candidate, refused, mac, version }, error)
}

/// [`probe_all`], waiting up to `wait` on each and asking every `every`.
async fn probe_each(
    ports: &Arc<dyn Ports>,
    candidates: &[PortCandidate],
    wait: Duration,
    every: Duration,
) -> Vec<Asked> {
    let mut probed = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        probed.push(probe_with(ports, candidate.clone(), wait, every).await);
    }
    probed
}

/// [`probe`]'s blocking half: the address and version the port answered with, or why it did not
/// open.
fn probe_port(
    ports: &dyn Ports,
    candidate: &PortCandidate,
    wait: Duration,
    every: Duration,
) -> Result<Option<(Mac, Version)>, TransportError> {
    let mut port = ports.open(candidate)?;
    let answer = identify(&mut *port, wait, every);
    if answer.is_none() {
        tracing::debug!(port = %candidate.path, "probed, and nothing answered");
    }
    Ok(answer)
}

/// Write `Identify` into `port`, the first behind a lone `0x00` and again every `every`, and
/// read for up to `wait` until a `Ready` names an address and a version.
///
/// Generic over the port only so a test can stand in for one.
fn identify<P: Read + Write + ?Sized>(
    port: &mut P,
    wait: Duration,
    every: Duration,
) -> Option<(Mac, Version)> {
    let mut frame = [0u8; MAX_HOST_FRAME + 1];
    let first = encode_for_wire(&HostToBridge::Identify, true, &mut frame).ok()?;
    port.write_all(&frame[..first]).ok()?;
    let mut again = [0u8; MAX_HOST_FRAME + 1];
    let again_len = encode_for_wire(&HostToBridge::Identify, false, &mut again).ok()?;
    let started = Instant::now();
    let deadline = started + wait;
    let mut next_ask = started + every;
    let mut acc = FrameAccumulator::<MAX_FRAME>::new();
    let mut buf = [0u8; 1024];
    while Instant::now() < deadline {
        if Instant::now() >= next_ask {
            port.write_all(&again[..again_len]).ok()?;
            next_ask += every;
        }
        let read = match port.read(&mut buf) {
            Ok(n) => n,
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => continue,
            Err(_) => return None,
        };
        for &byte in &buf[..read] {
            let Some(frame) = acc.push(byte) else { continue };
            // Whatever decodes ahead of the `Ready` was sent before this question. The address and
            // the version are in the frozen core, so a bridge on any build names both.
            if let Ok(Some(BridgeToHost::Ready(ready))) = decode_frame(frame, Reads::Core) {
                return Some((ready.core.mac, ready.core.version));
            }
        }
    }
    None
}

/// The one board in `probed` an address or tail names. A path names no board in a list, so
/// it is refused like an address nothing answered with.
///
/// Callers probe [`discover_bridges`], the list the sweep uses, so an address that only a node
/// carries names nothing and a node sharing a P4 bridge's tail does not make it ambiguous.
/// `wartui reset` transmits at once to the board named, so a node here is a node rebooted.
///
/// A spec that names a board not attached is refused rather than answered with
/// another: an operator who named a board meant that board, and quietly opening a
/// different one is how a capture ends up attributed to the wrong fleet. A tail
/// that several boards end with is refused for the same reason: two P4 bridges can share
/// their last octets, and guessing between them is transmitting into another fleet's bridge.
///
/// # Errors
/// [`TransportError::NoSuchBridge`] if nothing in `probed` answered as that board, or
/// [`TransportError::AmbiguousName`] if several did.
pub fn named_board<'a>(
    probed: &'a [Probed],
    spec: &BridgeSpec,
) -> Result<&'a Probed, TransportError> {
    match named_in(probed, spec).as_slice() {
        [only] => Ok(only),
        [] => Err(TransportError::NoSuchBridge { spec: spec.to_string() }),
        several => Err(TransportError::AmbiguousName {
            spec: spec.to_string(),
            boards: several.iter().map(|board| board.label()).collect::<Vec<_>>().join(", "),
        }),
    }
}

/// Every probed board whose address the spec matches.
fn named_in<'a>(probed: &'a [Probed], spec: &BridgeSpec) -> Vec<&'a Probed> {
    probed.iter().filter(|board| board.mac.is_some_and(|mac| spec.matches_address(&mac))).collect()
}

/// The boards to try, in the order they are worth trying.
///
/// A path is the only candidate there is, however many are attached: an operator who named
/// one meant that one. It is opened as given, and carries what the OS lists for its device, so
/// a CH343 named by path is remembered on its serial number and asked like any other CH343
/// (`connect`). An address or tail is matched by asking, so every board is a
/// candidate for the [`probe`] that finds it. Otherwise the order puts the CH343 the bridge
/// answered on last first, by its `remembered` serial number — so the ordinary run opens one
/// port and no others — and after that is simply deterministic, which is what makes a sweep
/// testable and keeps two runs on one machine from disagreeing about what they tried.
#[must_use]
pub fn select(
    candidates: &[PortCandidate],
    spec: Option<&BridgeSpec>,
    remembered: Option<&str>,
) -> Vec<PortCandidate> {
    match spec {
        // Opened as given whether or not it is listed: the OS says better than a list
        // whether anything is there.
        Some(BridgeSpec::Path(path)) => vec![listed_as(candidates, path)],
        Some(BridgeSpec::Mac(_) | BridgeSpec::Tail(_)) | None => {
            let mut ordered = candidates.to_vec();
            ordered.sort_by_key(|candidate| {
                (!is_remembered_port(candidate, remembered), candidate.path.clone())
            });
            ordered
        }
    }
}

/// `path` as a candidate, with the IDs and serial number the OS lists for its device, or none
/// when it is not listed. Matched by device node, so a `by-id` link and the `ttyACM` it
/// resolves to name the same listing.
fn listed_as(candidates: &[PortCandidate], path: &str) -> PortCandidate {
    let device = std::fs::canonicalize(path)
        .ok()
        .and_then(|device| device.to_str().map(str::to_owned))
        .unwrap_or_else(|| path.to_owned());
    candidates.iter().find(|listed| listed.device == device || listed.path == path).map_or_else(
        || ports::candidate(path, None, None, None),
        |listed| PortCandidate { path: path.to_owned(), ..listed.clone() },
    )
}

/// The one board a command may reach without being asked which.
///
/// `wartui reset` transmits before anything has identified itself — that is the
/// point of it, since the board it is for answers nothing — so it can never be
/// pointed at a sweep: a `Reset` sent to the wrong bridge reboots another fleet's. It
/// gets the CH343 the bridge was `remembered` on, or the only one attached, or none.
///
/// # Errors
/// [`TransportError::NoBridgeFound`] if nothing is attached, or
/// [`TransportError::AmbiguousBridge`] if several CH343s are and none is known.
pub fn unambiguous_bridge<'a>(
    candidates: &'a [PortCandidate],
    remembered: Option<&str>,
) -> Result<&'a PortCandidate, TransportError> {
    if let Some(known) =
        candidates.iter().find(|candidate| is_remembered_port(candidate, remembered))
    {
        return Ok(known);
    }
    match candidates {
        [] => Err(TransportError::NoBridgeFound),
        [only] => Ok(only),
        several => Err(TransportError::AmbiguousBridge {
            boards: several
                .iter()
                .map(|candidate| candidate.label())
                .collect::<Vec<_>>()
                .join(", "),
        }),
    }
}

/// A link to a real bridge, reconnecting on its own when the cable moves.
#[derive(Debug, Clone)]
pub struct SerialTransport {
    ports: Arc<dyn Ports>,
    spec: Option<BridgeSpec>,
    memory: BridgeMemory,
    /// Whether a silent remembered board costs [`Self::memory`] its port alone.
    keep_address: bool,
    reconnect_delay: Duration,
    cadence: Cadence,
}

impl SerialTransport {
    /// Find a bridge automatically among `ports`.
    #[must_use]
    pub fn new(ports: Arc<dyn Ports>) -> Self {
        Self {
            ports,
            spec: None,
            memory: BridgeMemory::none(),
            keep_address: false,
            reconnect_delay: Duration::from_millis(750),
            cadence: Cadence::default(),
        }
    }

    /// Use the board among `ports` the operator named, by path, by address or by the end of one.
    #[must_use]
    pub fn with_spec(ports: Arc<dyn Ports>, spec: BridgeSpec) -> Self {
        Self { spec: Some(spec), ..Self::new(ports) }
    }

    /// Ask and wait on `cadence` rather than the board's.
    #[cfg(test)]
    #[must_use]
    const fn cadence(mut self, cadence: Cadence) -> Self {
        self.cadence = cadence;
        self
    }

    /// Start from the bridge `memory` holds, and hold there the bridge this transport
    /// connects to.
    #[must_use]
    pub fn remember_in(mut self, memory: BridgeMemory) -> Self {
        self.memory = memory;
        self
    }

    /// When the remembered board opens and stays silent, forget the port it was on and keep its
    /// address and Bluetooth address, rather than forget it whole.
    ///
    /// For a front end that also reaches the device over Bluetooth and runs no `update-device`.
    /// That command reads a remembered address as a device that still answers: it offers no set-up
    /// of a silent board while one is held, and takes no other device in its place
    /// (`crates/wartui/src/flash/setup.rs`, `blank_candidates`, and `bridge.rs` beside it). So the
    /// default forgets everything.
    #[must_use]
    pub const fn keep_address_when_silent(mut self) -> Self {
        self.keep_address = true;
        self
    }

    /// How long to wait between reconnection attempts.
    #[must_use]
    pub const fn reconnect_delay(mut self, delay: Duration) -> Self {
        self.reconnect_delay = delay;
        self
    }

    /// Open the link and start pumping it.
    ///
    /// Returns as soon as the supervisor is running; the first
    /// [`LinkEvent::Connected`] arrives once a bridge has announced itself.
    ///
    /// # Errors
    /// Currently infallible — connection problems surface as
    /// [`LinkEvent::Disconnected`] so a cable that is not plugged in yet is not
    /// a fatal startup error.
    pub fn start(self) -> Result<LinkHandle, TransportError> {
        let (handle, plumbing) = link_pair();
        tokio::spawn(supervise(self, plumbing));
        Ok(handle)
    }
}

/// Keep a link up: sweep for a bridge, pump it, report the failure, try again.
///
/// The sweep is why this is a loop over a list rather than over one path. Two P4 bridges
/// can be attached, and one may be held by another program, so the board that sorts
/// first is not reliably the one that answers — and opening it forever is a capture that
/// never starts, with a log that says nothing but the same line.
///
/// Once a board *has* answered, this stops sweeping and waits for that board. Reaching
/// for another would mean this run quietly driving another fleet the moment the bridge
/// is unplugged.
async fn supervise(transport: SerialTransport, mut plumbing: crate::LinkPlumbing) {
    // A link that keeps failing the same way is one event, not thousands. Only
    // a change of reason earns a line at `warn`: a capture left running against
    // a port that is somebody else's retries every `reconnect_delay` for as long
    // as it runs, and the log file the README sends operators to would be those
    // same few lines a hundred thousand times over. A whole sweep folds to one
    // reason for the same purpose — otherwise the flood is per board per retry.
    let mut previous = LastDown::default();
    let mut repeats = 0_u32;
    let mut delay = transport.reconnect_delay;
    // The board this run has settled on. `remembered` only orders the first sweep;
    // this replaces it entirely, and is what stops a sweep reaching another board later.
    let mut settled: Option<Settled> = None;
    let remembered = transport.memory.recall_serial();

    loop {
        let unreported = previous.is_none();
        let pass =
            sweep(&transport, &mut plumbing, settled.as_ref(), remembered.as_deref(), unreported);
        let Down { reason, said } = match pass.await {
            Pass::HandleDropped => return, // Nobody is listening.
            Pass::Connected(board) => {
                // The address was remembered the moment this board announced
                // itself, not here: `run` holds its connection until the view
                // has stopped, and the view is what saves it.
                settled = Some(board);
                previous = LastDown::default();
                repeats = 0;
                delay = transport.reconnect_delay;
                // Waited out like any other retry, rather than reopening at once.
                // A board that announces itself and then drops — a marginal cable,
                // or one rebooting in a loop — would otherwise be reopened and
                // asked again as fast as the port can be opened, for as long as it
                // kept doing it. `Disconnected` has already gone out for this one.
                tokio::time::sleep(delay).await;
                continue;
            }
            Pass::Failed { down, opened } => {
                // One open is one port, retried cheaply. Several is a sweep, and
                // repeating one every 750 ms opens every attached tty twice a
                // second for as long as the capture runs.
                delay = if opened > 1 {
                    (delay * 2).min(MAX_SWEEP_DELAY)
                } else {
                    transport.reconnect_delay
                };
                down
            }
        };

        let cause = DisconnectCause::Other;
        if previous.repeats(&reason, said.as_deref()) {
            repeats = repeats.saturating_add(1);
            tracing::debug!(
                reason = %reason,
                cause = ?cause,
                said = said.as_deref(),
                repeats,
                "link still down"
            );
        } else {
            // The view has one line to say this on and shares it with everything
            // else, so a log file is where a link that keeps failing the same way
            // becomes obvious.
            tracing::warn!(
                reason = %reason,
                cause = ?cause,
                said = said.as_deref(),
                retry_in = ?delay,
                "link down"
            );
            repeats = 0;
        }
        let down = LinkEvent::Disconnected { reason, cause };
        if plumbing.events.send(down).await.is_err() {
            return;
        }
        tokio::time::sleep(delay).await;
    }
}

/// The board a run has settled on: its address, and the port it answered on.
struct Settled {
    mac: Mac,
    port: PortCandidate,
}

impl Settled {
    /// Where to look for it again: the CH343 with its serial number, wherever the OS put it, or
    /// the same path when it reported none or was named by one.
    fn candidates(&self, attached: &[PortCandidate]) -> Vec<PortCandidate> {
        match self.port.serial.as_deref() {
            Some(serial) => attached
                .iter()
                .filter(|candidate| is_remembered_port(candidate, Some(serial)))
                .cloned()
                .collect(),
            None => vec![self.port.clone()],
        }
    }
}

/// What one pass over the candidates came to.
enum Pass {
    /// The engine dropped its handle; there is nothing left to do.
    HandleDropped,
    /// A board announced itself, and the connection to it has since ended.
    Connected(Settled),
    /// Nothing answered. `opened` counts the ports that were actually opened, which
    /// is what decides how long to wait before trying again: a candidate the OS
    /// refused, or that vanished between the enumeration and the open, cost no time
    /// and is no reason to wait longer.
    Failed { down: Down, opened: usize },
}

/// Try each candidate in turn until one answers, or the list runs out.
///
/// Strictly in order, never at once: every open holds a [`Shutdown`] guard and a
/// pair of threads, and two boards answering together would leave one connection
/// with nobody reading it.
async fn sweep(
    transport: &SerialTransport,
    plumbing: &mut crate::LinkPlumbing,
    settled: Option<&Settled>,
    remembered: Option<&str>,
    unreported: bool,
) -> Pass {
    // Listed here rather than through `discover_bridges`, which logs: `supervise` logs this.
    let attached = match transport.ports.list() {
        Ok(listed) => bridges_among(listed),
        Err(e) => return Pass::Failed { down: Down::of(&e), opened: 0 },
    };
    let mut opened = 0;
    // A run that has found its bridge wants that board and no other, so the list
    // narrows to it. Not finding it costs no open at all.
    let candidates = match (settled, &transport.spec) {
        (Some(settled), _) => settled.candidates(&attached),
        // Named by address: each CH343 is asked which bridge it is, and only the one named
        // is opened to stay. A tail several answer to, or none, is refused here, so the
        // reason says which.
        (None, Some(spec @ (BridgeSpec::Mac(_) | BridgeSpec::Tail(_)))) => {
            let asked = probe_each(
                &transport.ports,
                &select(&attached, Some(spec), remembered),
                transport.cadence.probe_wait,
                transport.cadence.identify_every,
            )
            .await;
            let unopened: Vec<String> = asked
                .iter()
                .filter_map(|(board, error)| {
                    Some(Down::of(error.as_ref()?).on(&board.candidate.path))
                })
                .collect();
            let probed: Vec<Probed> = asked.into_iter().map(|(board, _)| board).collect();
            opened += probed.iter().filter(|board| board.refused.is_none()).count();
            match named_board(&probed, spec) {
                Ok(board) => {
                    // The board named answered, so the others' failures end nothing.
                    if !unopened.is_empty() {
                        let unopened = unopened.join("; ");
                        tracing::info!(%unopened, "the probe could not open other ports");
                    }
                    vec![board.candidate.clone()]
                }
                Err(error) => {
                    // The ports that did not open may hold the one named: their words go to
                    // the log beside the pass's reason.
                    let mut down = Down::of(&error);
                    if !unopened.is_empty() {
                        down.said = Some(unopened.join("; "));
                    }
                    return Pass::Failed { down, opened };
                }
            }
        }
        (None, spec) => select(&attached, spec.as_ref(), remembered),
    };
    if candidates.is_empty() {
        let reason = match settled {
            Some(settled) => reasons::unattached(&mac::short(&settled.mac).to_string()),
            None => TransportError::NoBridgeFound.to_string(),
        };
        return Pass::Failed { down: Down::plain(reason), opened };
    }

    // Whether this pass has anywhere else to go. It decides both how long each board
    // is worth and whether a board's silence is worth concluding anything from.
    let alone = candidates.len() == 1 || transport.spec.is_some() || settled.is_some();
    if !alone {
        // Said once per sweep, so that the announcement below reads as a choice
        // rather than as the only board there was. With two bridges attached it is
        // the only record of which one this run is driving and which it passed over.
        tracing::info!(
            boards = candidates.len(),
            "no wartui device is known yet; asking each in turn"
        );
    }

    let mut failures = Vec::new();
    // Set only by the remembered board being opened and then saying nothing, which
    // is the one thing that means it has stopped being the bridge.
    let mut remembered_went_quiet = false;
    for candidate in &candidates {
        let state = Arc::new(Attempt {
            serial: candidate.serial.clone(),
            drains: ports::is_ch343(candidate),
            ..Attempt::default()
        });
        let attempt =
            connect(transport, candidate, patience(alone), alone, &state, plumbing, unreported);
        match attempt.await {
            Ok(()) => return Pass::HandleDropped,
            Err(down) => {
                let was_opened = state.opened.load(Ordering::Relaxed);
                if was_opened {
                    opened += 1;
                }
                if silence_disowns_it(alone, was_opened, remembered, candidate) {
                    remembered_went_quiet = true;
                }
                // Copied out rather than read in place: the guard would otherwise
                // be held across the send below, which is not `Send`.
                let announced = *state.mac.lock().unwrap_or_else(|e| e.into_inner());
                // A board that announced itself and then went away is not a failed
                // candidate: the sweep is over and what is left is a reconnection.
                if let Some(mac) = announced {
                    let Down { reason, said } = down;
                    let said = said.as_deref();
                    let cause = DisconnectCause::Other;
                    tracing::warn!(
                        reason = %reason,
                        cause = ?cause,
                        said,
                        mac = %mac::full(&mac),
                        "link down"
                    );
                    let down = LinkEvent::Disconnected { reason, cause };
                    if plumbing.events.send(down).await.is_err() {
                        return Pass::HandleDropped;
                    }
                    return Pass::Connected(Settled { mac, port: candidate.clone() });
                }
                failures.push((candidate.path.clone(), down));
            }
        }
    }

    // A board remembered as the bridge, opened, heard out in full, and silent has
    // been reflashed or replaced. Kept, it would cost every later run that patience
    // before the sweep it needed anyway.
    //
    // It is not the only way the memory is corrected, and not the common one: whatever
    // board does answer puts its own address in its place. This is for the case where
    // nothing answers at all, which is the only case that leaves a wrong entry
    // standing.
    //
    // **Opened is the whole of it.** A port that would not open said nothing because
    // nothing was asked of it: ModemManager holds a fresh CDC-ACM device for a few
    // seconds on some distributions, and a missing `dialout` group holds it for
    // ever. Forgetting the bridge over either would throw away the right answer for
    // a reason that has nothing to do with the board.
    //
    // The serial number alone orders a sweep, so forgetting the port is enough to spare later
    // runs. The address goes with it unless the front end asked to keep it
    // (`keep_address_when_silent`).
    if settled.is_none() && remembered_went_quiet {
        if transport.keep_address {
            transport.memory.forget_port();
        } else {
            transport.memory.forget();
        }
    }

    // One reason for the whole pass. Reporting each would put a line per board per
    // retry into the log, and the view has one line to say any of it on. Each board's goes to
    // the log as the pass's words, which `supervise` writes beside its reason.
    let down = match failures.as_mut_slice() {
        [(_, only)] => std::mem::replace(only, Down::plain(String::new())),
        several => {
            let each: Vec<String> = several.iter().map(|(port, down)| down.on(port)).collect();
            Down::said(reasons::swept(several.len()), each.join("; "))
        }
    };
    Pass::Failed { down, opened }
}

/// What the reader thread and the connection loop share about one attempt.
///
/// One value rather than several `Arc`s because they are read together and mean
/// something only together: `garbled` without `announced` is a board running node
/// firmware. The sweep keeps it after [`connect`] returns, to read `mac`.
#[derive(Debug, Default)]
struct Attempt {
    /// Set to abandon the port: both threads check it between blocking calls.
    stop: AtomicBool,
    /// The port was opened, as against refused or absent. A candidate that never
    /// opened cost nothing, which is what the sweep's backoff turns on.
    opened: AtomicBool,
    /// A `Ready` of either kind has arrived, so this board is the bridge: it answered, whether or
    /// not this host reads the rest of what it says.
    announced: AtomicBool,
    /// Frames that would not decode. A board running node firmware talks
    /// constantly and none of it is a frame, which is what this counts.
    garbled: std::sync::atomic::AtomicU32,
    /// The address, once a board has announced one.
    mac: std::sync::Mutex<Option<Mac>>,
    /// The port's USB serial number, remembered with the address.
    serial: Option<String>,
    /// The port is a CH343, which drains its UART whatever is behind it, so `Identify` may be
    /// sent again ([`connect`]).
    drains: bool,
}

/// Every port this process has opened to connect, until each of its handles has closed.
///
/// A thread the kernel holds in `write` or `close` keeps its handle past the connection, which
/// [`connect`] leaves behind rather than join. The port stays held until the cable is replugged,
/// and [`held_ports`] is how `main` learns which to name.
static OPEN_PORTS: Mutex<Vec<OpenPort>> = Mutex::new(Vec::new());

/// One port in [`OPEN_PORTS`].
#[derive(Debug)]
struct OpenPort {
    path: String,
    /// Ends once every [`PortHold`] on the port is dropped.
    closed: watch::Receiver<()>,
}

/// Held beside each handle on one port, and dropped only after that handle: the reader's, the
/// writer's and [`Shutdown`]'s. The port is closed once every clone is gone.
#[derive(Debug, Clone)]
struct PortHold {
    _closes: Arc<watch::Sender<()>>,
}

/// Enter `path` in `registry`, dropping the entries already closed, and return the hold its
/// handles share and the signal that ends once they are all closed.
fn register_in(registry: &Mutex<Vec<OpenPort>>, path: &str) -> (PortHold, watch::Receiver<()>) {
    let (tx, closed) = watch::channel(());
    let mut open = registry.lock().unwrap_or_else(PoisonError::into_inner);
    open.retain(|port| !is_closed(&port.closed));
    open.push(OpenPort { path: path.to_owned(), closed: closed.clone() });
    (PortHold { _closes: Arc::new(tx) }, closed)
}

/// Whether every hold on the port behind `closed` is gone.
fn is_closed(closed: &watch::Receiver<()>) -> bool {
    closed.has_changed().is_err()
}

/// Wait up to `within` for the port behind `closed` to close, and say whether it did.
async fn port_closed(mut closed: watch::Receiver<()>, within: Duration) -> bool {
    // Nothing sends, so `changed` ends only when the last hold is dropped.
    let wait = async { while closed.changed().await.is_ok() {} };
    tokio::time::timeout(within, wait).await.is_ok()
}

/// Wait up to `within` for every port this process opened to close, and return the paths of
/// those still held: a thread on each is in the kernel, and replugging the cable frees it.
pub async fn held_ports(within: Duration) -> Vec<String> {
    held_in(&OPEN_PORTS, within).await
}

/// [`held_ports`], over `registry`.
async fn held_in(registry: &Mutex<Vec<OpenPort>>, within: Duration) -> Vec<String> {
    let waits: Vec<_> = registry
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|port| port_closed(port.closed.clone(), within))
        .collect();
    futures_util::future::join_all(waits).await;
    let mut open = registry.lock().unwrap_or_else(PoisonError::into_inner);
    open.retain(|port| !is_closed(&port.closed));
    open.iter().map(|port| port.path.clone()).collect()
}

/// One command for the writer thread.
#[derive(Debug)]
struct Outgoing {
    cmd: HostToBridge,
    /// It came from the link handle, which is owed a `done` for it. `connect`'s own `Identify`
    /// and keepalive were never counted.
    counted: bool,
}

/// The link handle's commands [`connect`] handed its writer thread, against those the writer has
/// reported finished with.
///
/// Each is counted done exactly once (`crate` docs): on the writer's report, or at the
/// connection's end for any it abandoned or never reached.
#[derive(Debug, Default)]
struct Tally {
    handed: u64,
    reported: u64,
}

impl Tally {
    /// One more command handed over, or lost with a writer that has stopped.
    fn hand(&mut self) {
        self.handed += 1;
    }

    /// The writer has finished with `n` more.
    fn report(&mut self, commands: &mut crate::CommandRx, n: u64) {
        self.reported += n;
        commands.done(n);
    }

    /// The connection is over: count done every command handed over and not reported.
    fn settle(self, commands: &mut crate::CommandRx) {
        commands.done(self.handed.saturating_sub(self.reported));
    }
}

/// One candidate's turn, opened through `transport`'s ports and timed on its cadence. `Err`
/// carries a reason to show the user, and the OS's words for the log.
///
/// `patience` is the whole difference between a probe and settling on a board: the
/// open, the guard, the threads and the frame are one code path either way, which
/// is what keeps there from being two places to get [`Shutdown`] wrong. A probe
/// that wins needs no handing over, because the `identify` arm below is already
/// gated off once a board has announced itself.
async fn connect(
    transport: &SerialTransport,
    candidate: &PortCandidate,
    patience: u32,
    proven: bool,
    state: &Arc<Attempt>,
    plumbing: &mut crate::LinkPlumbing,
    unreported: bool,
) -> Result<(), Down> {
    let path = candidate.path.as_str();
    let memory = &transport.memory;
    let cadence = transport.cadence;
    // An attempt that is retrying a failure already reported is not news, and
    // there is one of them every `reconnect_delay`. `RUST_LOG=debug` keeps them.
    macro_rules! progress {
        ($($arg:tt)*) => {
            if unreported { tracing::info!($($arg)*) } else { tracing::debug!($($arg)*) }
        };
    }
    progress!(port = %path, "opening the device");

    let port = transport.ports.open(candidate).map_err(|e| Down::of(&e))?;
    // Distinct from being connected: the port is ours, and whether anything is
    // listening is the next question. Which line is last in the log is the diagnosis.
    state.opened.store(true, Ordering::Relaxed);
    progress!(port = %path, "port open; asking the device to identify itself");
    // The reader's, the writer's, and a third handle, given to the guard below so that the
    // cleanup it does is owned by a value rather than by a code path.
    let SerialParts { reader: port, writer, abort } =
        port.split().map_err(|e| Down::said(reasons::unusable(path), e))?;
    let (hold, closed) = register_in(&OPEN_PORTS, path);

    let (dead_tx, mut dead_rx) = mpsc::channel::<Down>(1);
    // Unbounded, and deliberately so. The biased select below arbitrates when a
    // command is taken rather than when it reaches the wire, so a burst of bulk
    // commands drains into this queue and an urgent one behind them inherits the
    // latency: 28-35 ms measured for a record answering a heartbeat, and that is the
    // pessimistic figure, taken from unacknowledged sends (`docs/phase-4-findings.md`).
    // Two bounded channels and a condvar in `write_loop` is the fix if that ever
    // changes.
    let (write_tx, write_rx) = std::sync::mpsc::channel::<Outgoing>();
    // The writer's word that it is done with a handle command, so the handle counts it done
    // when it is written rather than when it is queued (`crate::pace`).
    let (report_tx, mut report_rx) = mpsc::unbounded_channel::<()>();
    let mut tally = Tally::default();

    let reader = std::thread::Builder::new()
        .name(format!("wartui-serial-rx {path}"))
        .spawn({
            let events = plumbing.events.clone();
            let compatibility = plumbing.compatibility.clone();
            let state = Arc::clone(state);
            let memory = memory.clone();
            let hold = hold.clone();
            move || {
                // Takes the port, and closes it on return, before the hold goes.
                let reason = read_loop(port, &events, &compatibility, &state, &memory);
                drop(hold);
                let _ = dead_tx.blocking_send(reason);
            }
        })
        .map_err(|e| Down::said(reasons::unusable(path), e))?;

    // Before the second spawn, not after both: a `?` there would otherwise
    // return with the reader thread still running on a port nobody will ever
    // stop, while `supervise` reopens the same path every `reconnect_delay`.
    let shutdown = Shutdown { state: Arc::clone(state), handle: Some((abort, hold.clone())) };

    let writer_thread = std::thread::Builder::new()
        .name(format!("wartui-serial-tx {path}"))
        .spawn({
            let state = Arc::clone(state);
            move || {
                // As the reader: the port closes on return, before the hold goes.
                write_loop(writer, &write_rx, &state.stop, &report_tx);
                drop(hold);
            }
        })
        .map_err(|e| Down::said(reasons::unusable(path), e))?;

    // The P4 writes to its host only once a host frame arrives
    // (`firmware/p4-bridge/src/host.rs`), so a connection opening the port hears nothing
    // unprompted. So we ask, and how often depends on what the port is.
    //
    // **A CH343 is asked every tick until a `Ready` arrives.** Its USB side enumerates
    // before the P4 app runs — at power-up, or on a replug — so the first `Identify` can land
    // in the bootloader at the wrong baud, and the P4 never announces unprompted. A CH343
    // drains its UART whatever is behind it, so a repeated ask never piles up on the host.
    //
    // **Any other port is asked exactly once, and then only waited on.** A path given to
    // `--device` is opened whatever it reaches, and a node's USB Serial/JTAG absorbs exactly
    // one packet: it takes one into its OUT FIFO and NACKs every one after it until firmware
    // reads that FIFO, which node firmware never does. A second frame is therefore still in
    // flight when the port is closed, and `close` waits for the tty's output queue —
    // measured at 30 s against a node on this bench, which is the kernel's own timer giving
    // up rather than the board relenting. Nothing can interrupt it: the thread stays alive
    // in the kernel, and because a process cannot exit while one of its threads is in there,
    // `wartui status` pointed at a node hung for half a minute after printing its answer. One
    // frame, the `Identify` behind a lone `0x00` (`encode_for_wire`), never reaches that.
    //
    // **A CH343's writes can stop draining too**, mid-image, on a Mac behind a dock's chained
    // hubs (`docs/p4-host-uart-findings.md`). No ask avoids that, so the end of a connection
    // never waits on its threads: one the kernel holds in `write` or `close` is left behind
    // after `PORT_CLOSE_WITHIN`, and the port stays in `OPEN_PORTS` for `main` to name.
    let mut identify = tokio::time::interval(cadence.identify_every);
    let mut waited = 0_u32;
    let mut keepalive = tokio::time::interval_at(
        tokio::time::Instant::now() + cadence.keepalive,
        cadence.keepalive,
    );
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    // Forward commands, preserving the urgent-first bias, until either the
    // reader dies or the engine drops its handle.
    let outcome = loop {
        tokio::select! {
            biased;
            down = dead_rx.recv() => {
                break Err(down.unwrap_or_else(|| Down::said(USB_DROPPED, "the reader stopped")));
            }
            _ = identify.tick(), if !state.announced.load(Ordering::Relaxed) => {
                // Never applied to a proven board: a bridge forwarding a busy fleet
                // down a bad cable produces undecodable frames too, and giving up
                // on it would tear down a working link every few seconds.
                if !proven && state.garbled.load(Ordering::Relaxed) >= PROBE_GARBLE_LIMIT {
                    break Err(Down::plain(reasons::talking(path)));
                }
                // Frames that decode ahead of a `Ready` count for nothing here: they are
                // dropped as stale (`read_loop`), and a connection whose `Identify` went
                // unanswered delivers nothing until it gives up and the next one asks again.
                if waited >= patience {
                    let millis = cadence.identify_every.as_millis() * u128::from(patience);
                    // A board that was named or remembered is the one the advice is
                    // for; one passed over in a sweep may be another fleet's bridge, and
                    // telling an operator to reset it would be telling them to reboot
                    // the wrong board.
                    break Err(Down::plain(if proven {
                        reasons::silent(path, millis / 1000)
                    } else {
                        reasons::silent_briefly(path, millis)
                    }));
                }
                waited += 1;
                // The first tick of a tokio interval fires immediately, so the first ask
                // goes as soon as the port is open. See above for which ports are asked
                // again.
                if asks_on_tick(waited, state.drains)
                    && write_tx.send(Outgoing { cmd: HostToBridge::Identify, counted: false })
                        .is_err()
                {
                    break Err(Down::said(USB_DROPPED, "the writer stopped"));
                }
            }
            _ = keepalive.tick(), if state.announced.load(Ordering::Relaxed) => {
                // The frozen `Identify` is the frame every bridge decodes (`KEEPALIVE`).
                let cmd = if plumbing.compatibility.incompatible().is_some() {
                    HostToBridge::Identify
                } else {
                    HostToBridge::GetStatus
                };
                let keep = Outgoing { cmd, counted: false };
                if write_tx.send(keep).is_err() {
                    break Err(Down::said(USB_DROPPED, "the writer stopped"));
                }
            }
            Some(()) = report_rx.recv() => {
                let mut n = 1;
                while report_rx.try_recv().is_ok() {
                    n += 1;
                }
                tally.report(&mut plumbing.commands, n);
            }
            cmd = plumbing.commands.recv() => match cmd {
                Some(cmd) => {
                    // Counted done on the writer's report, or at the end if it never comes.
                    tally.hand();
                    if write_tx.send(Outgoing { cmd, counted: true }).is_err() {
                        break Err(Down::said(USB_DROPPED, "the writer stopped"));
                    }
                    keepalive.reset();
                }
                None => break Ok(()),
            },
        }
    };

    // Explicitly, because the wait below is on threads that only stop once it has run. On the
    // path where this task is dropped instead, the same work happens without this line being
    // reached at all.
    drop(shutdown);
    drop(write_tx);
    // Reports after this are not read: what the writer has not reported is counted here.
    drop(report_rx);
    tally.settle(&mut plumbing.commands);
    // Awaited, never joined: a join blocks this runtime worker for as long as the kernel holds
    // a thread, and the process's exit with it. Dropping the handles detaches the threads.
    drop((reader, writer_thread));
    if !port_closed(closed, PORT_CLOSE_WITHIN).await {
        tracing::warn!(
            port = %path,
            within = ?PORT_CLOSE_WITHIN,
            "the port did not close; its threads are left behind"
        );
    }
    outcome
}

/// Stops the port's threads and empties its output queue, however the
/// connection ends.
///
/// A `Drop` rather than a few lines at the end of [`connect`], because the end that
/// matters does not reach those lines: quitting a capture drops the task, so the
/// runtime stops it at an await and the reader and writer threads keep their handles
/// on the port. Whatever is queued for a device that is not reading then goes into a
/// `close` that waits for it — the wedge, by the one path that had no cleanup.
///
/// Clearing the queue is also what releases a writer already blocked inside a write:
/// the handles share one open file description.
///
/// It does **not** make that close safe, and cannot: a `tcflush` empties the tty's
/// own queue, and the packet the USB layer has already accepted is past it. Not
/// writing a second packet is what keeps the close short, which is why [`connect`]
/// asks a port that is not a CH343 only once. A CH343 whose writes stop draining is past
/// it too (`docs/p4-host-uart-findings.md`).
///
/// So its own handle is closed on a short-lived thread of its own, never on the runtime
/// worker that drops it: the last close of a wedged tty blocks in the kernel, and a worker
/// held there stalls the runtime and the process's exit. The [`PortHold`] goes with the
/// handle, so the port counts as closed only once that close returns.
struct Shutdown {
    state: Arc<Attempt>,
    /// Taken by the drop. Always `Some` until then.
    handle: Option<(Box<dyn Abort>, PortHold)>,
}

impl Drop for Shutdown {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Relaxed);
        let Some((mut port, hold)) = self.handle.take() else { return };
        port.clear_output();
        // A spawn that fails drops the closure here, closing the handle inline.
        let _ =
            std::thread::Builder::new().name("wartui-serial-close".to_owned()).spawn(move || {
                drop(port);
                drop(hold);
            });
    }
}

/// One line describing a frame that did not decode, for the debug log: its length, where it
/// sat in the `read()` that delivered its terminator, whether the chunk before it decoded, and
/// its bytes as hex. `frame` is the raw COBS-encoded chunk as `FrameAccumulator::push` returned it
/// (terminator excluded). `read_len` is that `read()`'s byte count and `offset` the index of the
/// terminator within it, so a frame that began in an earlier `read()` shows `offset < len`.
/// `prev_ok` is `None` for the first chunk of a connection.
fn describe_garbled(frame: &[u8], read_len: usize, offset: usize, prev_ok: Option<bool>) -> String {
    use std::fmt::Write as _;
    let prev = match prev_ok {
        Some(true) => "ok",
        Some(false) => "bad",
        None => "none",
    };
    let mut line = format!("len={} read={read_len} at={offset} prev={prev} hex=", frame.len());
    for byte in frame {
        // Writing to a `String` cannot fail.
        let _ = write!(line, "{byte:02x}");
    }
    line
}

/// Blocking read loop. Returns why it stopped.
///
/// Generic over the port only so a test can feed it bytes.
fn read_loop<R: Read>(
    port: R,
    events: &mpsc::Sender<LinkEvent>,
    compatibility: &Compatibility,
    state: &Attempt,
    memory: &BridgeMemory,
) -> Down {
    let mut gate = Gate::new();
    let reason = read_frames(port, events, compatibility, state, memory, &mut gate);
    // Said when the `Ready` arrives otherwise. A connection that ends without one shows
    // what it heard here.
    if !state.announced.load(Ordering::Relaxed) && gate.skipped() > 0 {
        tracing::debug!("skipped {} frames from before this connection", gate.skipped());
    }
    reason
}

/// [`read_loop`]'s body: what decodes goes through this connection's [`Gate`], which drops
/// what arrives ahead of the first `Ready` (`crate::gate`). Each `Ready` sets `compatibility`.
///
/// What it returns reaches the operator only when the port fails or the engine stops listening.
/// It stops for its stop flag only once [`connect`] has ended the connection for a reason of its
/// own, so the last line's words reach no one.
fn read_frames<R: Read>(
    mut port: R,
    events: &mpsc::Sender<LinkEvent>,
    compatibility: &Compatibility,
    state: &Attempt,
    memory: &BridgeMemory,
    gate: &mut Gate,
) -> Down {
    let mut acc = FrameAccumulator::<MAX_FRAME>::new();
    let mut buf = [0u8; 1024];
    // Whether the last completed chunk decoded, and a copy of the current one taken before
    // `decode_frame` rewrites it in place: the evidence a garbled frame's debug line carries.
    // The copy is taken only when debug logging is on; otherwise `debug!` does not evaluate
    // its arguments, so a stale `raw` is never read.
    let mut prev_ok: Option<bool> = None;
    let mut raw = Vec::with_capacity(MAX_FRAME);

    while !state.stop.load(Ordering::Relaxed) {
        let read = match port.read(&mut buf) {
            Ok(0) => continue,
            Ok(n) => n,
            // A timeout just means the fleet is quiet.
            Err(e) if e.kind() == ErrorKind::TimedOut => continue,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Down::said(USB_DROPPED, format!("read failed: {e}")),
        };

        for (at, &byte) in buf[..read].iter().enumerate() {
            let Some(frame) = acc.push(byte) else { continue };
            if tracing::enabled!(tracing::Level::DEBUG) {
                raw.clear();
                raw.extend_from_slice(frame);
            }
            let decoded = decode_frame(frame, gate.reads());
            let prev = prev_ok.replace(decoded.is_ok());
            let event = match decoded {
                Ok(Some(msg)) => match gate.admit(msg, Instant::now()) {
                    Admitted::Ready { info, fresh, .. } => {
                        prove(state, memory, info.mac);
                        compatibility.heard(&info.core());
                        // Another answer to an `Identify` is the same life, reported as a
                        // repeat. A new life under a held connection is a C6 that restarted,
                        // or a P4 that rebooted and was asked again by the next host frame,
                        // while the CH343 stayed on the bus.
                        if fresh {
                            LinkEvent::Connected(info)
                        } else {
                            LinkEvent::Again(info.core())
                        }
                    }
                    // A bridge whose rest this host cannot read. Its address is in the frozen
                    // core, so it proves the board as any `Ready` does: it answered.
                    Admitted::Unread { core, fresh } => {
                        prove(state, memory, core.mac);
                        let core = BridgeCore::unread(&core);
                        compatibility.heard(&core);
                        LinkEvent::Incompatible { core, fresh }
                    }
                    Admitted::Message(msg) => LinkEvent::Message(msg),
                    // Written before the connection, out of the CH343's or the tty's buffer.
                    Admitted::Stale => continue,
                },
                // A sound frame of a code this host does not read: a later build's message, or
                // any but the core's from a bridge not yet known to be readable.
                Ok(None) => {
                    tracing::debug!("skipped a frame this host does not read");
                    continue;
                }
                // The bootloader's log after a reset and half-frames land here; the
                // framing has already resynchronized, so this is a counter rather than a
                // fault. At `debug`, or a bad cable writes the log as fast as the bridge
                // talks.
                Err(e) => {
                    state.garbled.fetch_add(1, Ordering::Relaxed);
                    tracing::debug!(
                        error = %e,
                        "undecodable frame: {}",
                        describe_garbled(&raw, read, at, prev)
                    );
                    LinkEvent::Garbled(e)
                }
            };
            if events.blocking_send(event).is_err() {
                return Down::said(USB_DROPPED, "the engine stopped listening");
            }
        }
    }
    Down::said(USB_DROPPED, "the connection was stopped")
}

/// A `Ready` from `mac` arrived: the board is the bridge.
///
/// Read by the sweep, which stops here and holds this board for the rest of the run rather than
/// reaching for another. The address is remembered here rather than when the connection ends,
/// because `run`'s view saves it while the capture goes on, and a connection held for the whole
/// run ends only after the view has stopped.
fn prove(state: &Attempt, memory: &BridgeMemory, mac: Mac) {
    state.announced.store(true, Ordering::Relaxed);
    let first = state.mac.lock().unwrap_or_else(|e| e.into_inner()).replace(mac).is_none();
    if first {
        memory.remember_on(mac, state.serial.clone());
    }
}

/// Blocking write loop. Each handle command it finishes with, written whole or dropped
/// unencoded, is reported on `finished`; one abandoned mid-write is left to [`Tally::settle`].
///
/// Generic over the port only so a test can stand in for one.
fn write_loop<W: Write>(
    mut port: W,
    commands: &std::sync::mpsc::Receiver<Outgoing>,
    stop: &AtomicBool,
    finished: &mpsc::UnboundedSender<()>,
) {
    let mut buf = [0u8; MAX_HOST_FRAME + 1];
    let mut first = true;
    while let Ok(Outgoing { cmd, counted }) = commands.recv() {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        // Nobody reads a report once the connection has ended, which `connect` settles.
        let report = || {
            if counted {
                let _ = finished.send(());
            }
        };
        let Ok(n) = encode_for_wire(&cmd, first, &mut buf) else {
            // Only reachable if a command outgrew MAX_HOST_FRAME, which the
            // const assertion in wartui-proto is there to prevent.
            tracing::error!("command did not fit in a frame; dropping it");
            report();
            continue;
        };
        first = false;
        // Not `write_all`, which cannot be told to stop. Emptying the output queue
        // is what releases a write blocked against a device that is not reading,
        // and `write_all` would answer by writing the rest of the frame straight
        // back into the queue just cleared. So the frame is abandoned: nobody is
        // reading it, and its connection is over.
        let mut sent = 0;
        while sent < n {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            match port.write(&buf[sent..n]) {
                Ok(0) => return,
                Ok(written) => sent += written,
                // A write timeout is the port being slow, not shut: the loop
                // re-checks `stop`, which is how this thread notices a shutdown
                // while the fleet is quiet.
                Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                Err(e) => {
                    tracing::warn!("serial write failed: {e}");
                    return;
                }
            }
        }
        report();
    }
}

/// Whether this board's silence says it has stopped being the bridge.
///
/// `remembered` is the CH343 serial number the bridge last answered on.
///
/// Silence alone says nothing, and each of the three guards here is a way of being
/// silent for a reason that is not the board's:
///
/// - **It has to be the remembered board.** Any other board's silence is just a
///   board that was never the bridge.
/// - **The port has to have opened.** One that would not said nothing because
///   nothing was asked of it: ModemManager holds a fresh serial device for a few
///   seconds on some distributions, and a missing `dialout` group holds it forever.
/// - **There has to have been nothing else to try.** A board with another waiting
///   gets [`PROBE_TICKS`], which is not the full [`SETTLE_TICKS`], and a bridge still
///   bringing its radio up can take longer. Concluding from less than a full settle is
///   concluding from impatience.
///
/// A full settle is enough even for a bridge that was booting when the port opened. A CH343
/// is asked every tick of it ([`connect`]), so the first `Identify` after the P4 app starts
/// is decoded, and the P4 answers within `wartui_proto::split::RADIO_WAIT_MS` (2 s) of its
/// boot, well inside the 6 s.
///
/// This is not the usual way the memory is corrected, and not the important one:
/// whatever board does answer puts its own address in its place. This is for the case
/// where nothing answers at all, which is the only one that leaves a wrong entry
/// standing.
fn silence_disowns_it(
    alone: bool,
    opened: bool,
    remembered: Option<&str>,
    candidate: &PortCandidate,
) -> bool {
    alone && opened && is_remembered_port(candidate, remembered)
}

/// Whether `candidate` is the CH343 with the `remembered` serial number. Nothing matches when
/// either is missing: a port with no serial number of its own is no port in particular.
#[must_use]
pub fn is_remembered_port(candidate: &PortCandidate, remembered: Option<&str>) -> bool {
    remembered.is_some() && candidate.serial.as_deref() == remembered
}

/// Whether [`connect`] sends `Identify` on the `waited`th tick of its patience, counting from
/// 1: every tick on a port that `drains` its UART, and only the first on any other.
fn asks_on_tick(waited: u32, drains: bool) -> bool {
    drains || waited == 1
}

/// How many ticks of [`IDENTIFY_INTERVAL`] a candidate is worth: a board with nowhere else
/// to go is settled on, and one with company gets a brief probe.
fn patience(alone: bool) -> u32 {
    if alone { SETTLE_TICKS } else { PROBE_TICKS }
}

#[cfg(test)]
mod fake;
#[cfg(test)]
mod sweep_tests;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc;
    use wartui_proto::bus::{NodeBoard, Slot, Version};
    use wartui_proto::link::{
        BRIDGE_TO_HOST_CODES, BRIDGE_VERSION, BridgeToHost, End, FRAME_VERSION, FromNodeBody,
        HostToBridge, LoopPhase, MAX_FRAME, MAX_HOST_FRAME, Ready, ReadyCore, ReadyRest, ShortStr,
        Standing, Trial, crc16, encode_frame,
    };
    use wartui_proto::reset::ResetCause;

    use super::{
        Attempt, Outgoing, PORT_CLOSE_WITHIN, PROBE_TICKS, SETTLE_TICKS, Settled, Tally,
        asks_on_tick, describe_garbled, held_in, identify, is_a_new_life, is_remembered_port,
        patience, port_closed, read_loop, register_in, silence_disowns_it, write_loop,
    };
    use crate::remember::BridgeMemory;
    use crate::wire::encode_for_wire;
    use crate::{Compatibility, LinkEvent};

    use crate::ports::{CH343_PID, CH343_VID, PortCandidate, candidate};

    /// The CH343 serial numbers of the remembered bridge's board and of another.
    const BRIDGE_SERIAL: &str = "AAAAAAAAAA";
    const OTHER_SERIAL: &str = "BBBBBBBBBB";

    fn board(serial: &str) -> PortCandidate {
        candidate("/dev/ttyACM0", Some(CH343_VID), Some(CH343_PID), Some(serial))
    }

    #[test]
    fn serial_link_disowns_remembered_board_when_device_fails_to_respond() {
        assert!(silence_disowns_it(true, true, Some(BRIDGE_SERIAL), &board(BRIDGE_SERIAL)));
    }

    #[test]
    fn serial_link_preserves_remembered_board_when_port_fails_to_open() {
        // It said nothing because nothing was asked of it — ModemManager holding a
        // fresh device, or a missing `dialout` group. Forgetting the bridge over
        // either throws away the right answer for a reason that is not the board's.
        assert!(!silence_disowns_it(true, false, Some(BRIDGE_SERIAL), &board(BRIDGE_SERIAL)));
    }

    #[test]
    fn serial_link_preserves_remembered_board_when_only_short_probe_completed() {
        // A bridge power-cycled alongside a node can take longer than the short
        // patience to bring its radio up, and would otherwise be forgotten for
        // being slow.
        assert!(!silence_disowns_it(false, true, Some(BRIDGE_SERIAL), &board(BRIDGE_SERIAL)));
    }

    #[test]
    fn serial_link_ignores_unrelated_board_silence_when_evaluating_disown() {
        assert!(!silence_disowns_it(true, true, Some(BRIDGE_SERIAL), &board(OTHER_SERIAL)));
    }

    #[test]
    fn serial_link_returns_false_when_no_board_is_remembered() {
        assert!(!silence_disowns_it(true, true, None, &board(BRIDGE_SERIAL)));
    }

    #[test]
    fn serial_link_preserves_remembered_board_when_board_named_by_path_is_silent() {
        // A board named by path reports no serial number, so its silence says nothing
        // about which board is remembered.
        let named = candidate("/dev/ttyACM0", None, None, None);
        assert!(!silence_disowns_it(true, true, Some(BRIDGE_SERIAL), &named));
    }

    #[test]
    fn serial_link_preserves_remembered_board_when_another_named_board_is_silent() {
        // `run --device` attaches the memory, so another named board's silence must not
        // erase the remembered bridge.
        assert!(!silence_disowns_it(true, true, Some(BRIDGE_SERIAL), &board(OTHER_SERIAL)));
    }

    #[test]
    fn serial_link_disowns_remembered_board_when_it_is_named_and_silent() {
        // Named or not, it was opened, heard out in full and said nothing, which is
        // the same evidence an unnamed run forgets it on.
        assert!(silence_disowns_it(true, true, Some(BRIDGE_SERIAL), &board(BRIDGE_SERIAL)));
    }

    #[test]
    fn serial_link_probes_briefly_when_board_has_company() {
        assert_eq!(patience(false), PROBE_TICKS);
    }

    #[test]
    fn serial_link_settles_when_board_is_alone() {
        assert_eq!(patience(true), SETTLE_TICKS);
    }

    #[test]
    fn serial_link_recognizes_new_life_when_receiving_initial_ready_frame() {
        let now = Instant::now();
        assert!(is_a_new_life(0, now, None));
        assert!(is_a_new_life(10_800_000, now, None), "attaching to one already up for hours");
    }

    #[test]
    fn serial_link_ignores_duplicate_ready_frame_when_uptime_advances() {
        // Two `Identify` frames in flight, answered two milliseconds apart.
        let t0 = Instant::now();
        let now = t0 + Duration::from_millis(2);
        assert!(!is_a_new_life(1_202, now, Some((1_200, t0))));
        assert!(
            !is_a_new_life(1_200, t0, Some((1_200, t0))),
            "the same millisecond counts as the same life"
        );
    }

    #[test]
    fn serial_link_ignores_duplicate_ready_frame_when_read_late_within_slack() {
        // The second answer was written 2 ms after the first but read a second later,
        // behind a backlog, so its uptime falls short of the projection by about 1 s.
        let t0 = Instant::now();
        let now = t0 + Duration::from_secs(1);
        assert!(!is_a_new_life(1_202, now, Some((1_200, t0))));
    }

    #[test]
    fn serial_link_reports_reboot_event_when_bridge_uptime_decreases() {
        // What a restart of either chip produces: the CH343 stays on the bus, so this
        // arrives on the connection the old life was announced on.
        let t0 = Instant::now();
        let now = t0 + Duration::from_millis(500);
        assert!(
            is_a_new_life(180, now, Some((10_800_000, t0))),
            "a restart after hours of service"
        );
        assert!(is_a_new_life(0, now, Some((3_100, t0))), "and one only seconds into a life");
    }

    #[test]
    fn serial_link_reports_new_life_when_c6_restarts_with_higher_uptime_than_last_ready() {
        // `update-device` updating both chips: the P4's `Ready` carries the uptime of a C6
        // reset with it, and the C6 restarts into its new image 5 s later. The new life's
        // uptime is above the old `Ready`'s, but far below that life's projection.
        let t0 = Instant::now();
        let now = t0 + Duration::from_secs(5);
        assert!(is_a_new_life(400, now, Some((60, t0))));
    }

    #[test]
    fn serial_link_reports_new_life_when_bridge_restarts_within_slack_of_short_life() {
        // `wartui reset` right after a fresh bridge's first `Ready`: the next life's uptime
        // is within the slack of the projection, but below the last `Ready`'s.
        let t0 = Instant::now();
        let now = t0 + Duration::from_millis(1_500);
        assert!(is_a_new_life(500, now, Some((600, t0))));
    }

    #[test]
    fn serial_link_asks_every_tick_when_port_is_a_ch343() {
        // A CH343 drains its UART, and a P4 booting behind it loses the first ask.
        assert!((1..=SETTLE_TICKS).all(|tick| asks_on_tick(tick, true)));
    }

    #[test]
    fn serial_link_asks_once_when_port_is_not_a_known_ch343() {
        // It may be a node, which absorbs one packet and wedges `close` on the next.
        assert!(asks_on_tick(1, false));
        assert!((2..=SETTLE_TICKS).all(|tick| !asks_on_tick(tick, false)));
    }

    #[test]
    fn serial_link_matches_remembered_port_only_when_both_serials_are_known() {
        let named = candidate("/dev/ttyACM0", None, None, None);
        assert!(is_remembered_port(&board(BRIDGE_SERIAL), Some(BRIDGE_SERIAL)));
        assert!(!is_remembered_port(&board(OTHER_SERIAL), Some(BRIDGE_SERIAL)));
        assert!(!is_remembered_port(&board(BRIDGE_SERIAL), None));
        assert!(!is_remembered_port(&named, None), "None never matches None");
        assert!(!is_remembered_port(&named, Some(BRIDGE_SERIAL)));
    }

    #[test]
    fn serial_link_looks_only_for_settled_board_when_another_is_attached() {
        // After a drop, a transport that has heard a board's `Ready` reopens that board alone:
        // an update across the device's reboot never lands on another device.
        let mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
        let ours = candidate("/dev/ttyACM1", Some(CH343_VID), Some(CH343_PID), Some(BRIDGE_SERIAL));
        let other = candidate("/dev/ttyACM0", Some(CH343_VID), Some(CH343_PID), Some(OTHER_SERIAL));
        let settled = Settled { mac, port: ours.clone() };
        // The OS may give it another path when it comes back.
        let moved =
            candidate("/dev/ttyACM2", Some(CH343_VID), Some(CH343_PID), Some(BRIDGE_SERIAL));
        let found = settled.candidates(&[other.clone(), moved.clone()]);
        assert_eq!(
            found.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(),
            [moved.path.as_str()]
        );
        assert!(settled.candidates(std::slice::from_ref(&other)).is_empty());

        // A board that gave no serial number is looked for at its own path alone.
        let bare = candidate("/dev/ttyACM1", Some(CH343_VID), Some(CH343_PID), None);
        let settled = Settled { mac, port: bare.clone() };
        let found = settled.candidates(&[other, ours]);
        assert_eq!(found.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), [bare.path.as_str()]);
    }

    /// Hands out its bytes, then fails the read, which ends [`read_loop`].
    struct Bytes(std::io::Cursor<Vec<u8>>);

    impl std::io::Read for Bytes {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.0.read(buf)? {
                0 => Err(std::io::Error::other("end of test bytes")),
                n => Ok(n),
            }
        }
    }

    fn frame(msg: &BridgeToHost) -> Vec<u8> {
        let mut buf = [0; MAX_FRAME];
        let len = encode_frame(msg, &mut buf).unwrap();
        buf[..len].to_vec()
    }

    fn rx(rx_us: u32) -> BridgeToHost {
        let body = FromNodeBody::from_slice(b"body").unwrap();
        BridgeToHost::FromNode { slot: Slot::new(0, 0).unwrap(), rx_us, kind: 1, body }
    }

    fn ready() -> BridgeToHost {
        up(BRIDGE_VERSION, [1, 2, 3, 4, 5, 6], 0)
    }

    /// A `Ready` from a bridge on `version` at `mac`, `uptime_ms` into its life.
    fn up(version: Version, mac: [u8; 6], uptime_ms: u32) -> BridgeToHost {
        BridgeToHost::Ready(Ready {
            core: ReadyCore { mac, image: [0; 32], version, trial: Trial::Settled, uptime_ms },
            rest: Some(ReadyRest {
                fw_version: ShortStr::new(),
                reset_cause: ResetCause::PowerOn,
                last_phase: LoopPhase::Unknown,
                node_board: NodeBoard::NoCarrier,
                radio: None,
            }),
        })
    }

    /// A bridge one major past this host's.
    const NEXT_MAJOR: Version = Version::new(BRIDGE_VERSION.major + 1, 0, 0);

    /// What a link's handle would share with the reader.
    fn heard() -> Compatibility {
        Compatibility::default()
    }

    #[test]
    fn serial_link_skips_frames_when_they_arrive_before_first_ready() {
        let mut bytes = frame(&rx(10));
        bytes.extend(frame(&ready()));
        bytes.extend(frame(&rx(20)));

        let (events, mut received) = mpsc::channel(8);
        let state = Attempt::default();
        read_loop(
            Bytes(std::io::Cursor::new(bytes)),
            &events,
            &heard(),
            &state,
            &BridgeMemory::none(),
        );

        assert!(matches!(received.try_recv(), Ok(LinkEvent::Connected(_))));
        assert!(matches!(
            received.try_recv(),
            Ok(LinkEvent::Message(BridgeToHost::FromNode { rx_us: 20, .. }))
        ));
        assert!(received.try_recv().is_err());
        assert!(state.announced.load(Ordering::Relaxed));
    }

    #[test]
    fn serial_reader_reports_incompatible_when_ready_is_from_another_major() {
        // The bridge answered, so it is proven, and its other messages are skipped unread: no
        // garble each, so they never pass a probe's limit.
        let mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
        let mut bytes = frame(&up(NEXT_MAJOR, mac, 500));
        bytes.extend(frame(&rx(20)));
        bytes.extend(frame(&rx(30)));

        let (events, mut received) = mpsc::channel(8);
        let state = Attempt::default();
        let compatibility = heard();
        let bytes = Bytes(std::io::Cursor::new(bytes));
        read_loop(bytes, &events, &compatibility, &state, &BridgeMemory::none());

        let Ok(LinkEvent::Incompatible { core, fresh: true }) = received.try_recv() else {
            panic!("not reported incompatible")
        };
        assert_eq!((core.mac, core.version), (mac, NEXT_MAJOR));
        assert_eq!(core.standing, Standing::Apart { older: End::Host });
        assert!(received.try_recv().is_err(), "nothing else passed on");
        assert!(state.announced.load(Ordering::Relaxed), "it answered");
        assert_eq!(*state.mac.lock().unwrap(), Some(mac), "the board is proven");
        assert_eq!(state.garbled.load(Ordering::Relaxed), 0);
        assert_eq!(compatibility.incompatible(), Some(core), "the sends follow it");
    }

    #[test]
    fn serial_reader_skips_frame_when_code_is_past_last_known() {
        // A later minor's message, once the bridge has announced itself readable.
        let mut bytes = frame(&ready());
        let mut body = vec![FRAME_VERSION, BRIDGE_TO_HOST_CODES, 1, 2];
        let crc = crc16(&body);
        body.extend(crc.to_le_bytes());
        // COBS by hand, for a body this short: each run of non-zero bytes behind its length.
        let mut later = Vec::new();
        for run in body.split(|&b| b == 0) {
            later.push(u8::try_from(run.len() + 1).unwrap());
            later.extend_from_slice(run);
        }
        later.push(0);
        bytes.extend(later);
        bytes.extend(frame(&rx(20)));

        let (events, mut received) = mpsc::channel(8);
        let state = Attempt::default();
        read_loop(
            Bytes(std::io::Cursor::new(bytes)),
            &events,
            &heard(),
            &state,
            &BridgeMemory::none(),
        );

        assert!(matches!(received.try_recv(), Ok(LinkEvent::Connected(_))));
        assert!(matches!(
            received.try_recv(),
            Ok(LinkEvent::Message(BridgeToHost::FromNode { rx_us: 20, .. }))
        ));
        assert!(received.try_recv().is_err());
        assert_eq!(state.garbled.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn serial_link_emits_garbled_and_keeps_decoding_when_a_frame_is_corrupt() {
        // The framing resynchronizes on the next terminator, so one bad frame costs only itself.
        let mut corrupt = frame(&rx(10));
        let mid = corrupt.len() / 2;
        // A changed interior byte that is not a terminator keeps the chunk whole but fails it.
        corrupt[mid] = if corrupt[mid] == 0x55 { 0x56 } else { 0x55 };
        let mut bytes = frame(&ready());
        bytes.extend(corrupt);
        bytes.extend(frame(&rx(20)));

        let (events, mut received) = mpsc::channel(8);
        let state = Attempt::default();
        read_loop(
            Bytes(std::io::Cursor::new(bytes)),
            &events,
            &heard(),
            &state,
            &BridgeMemory::none(),
        );

        assert!(matches!(received.try_recv(), Ok(LinkEvent::Connected(_))));
        assert!(matches!(received.try_recv(), Ok(LinkEvent::Garbled(_))));
        assert!(matches!(
            received.try_recv(),
            Ok(LinkEvent::Message(BridgeToHost::FromNode { rx_us: 20, .. }))
        ));
        assert!(received.try_recv().is_err());
        assert_eq!(state.garbled.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn describe_garbled_reports_length_offset_and_hex_when_given_a_frame() {
        assert_eq!(
            describe_garbled(&[0x01, 0xff, 0x7f], 1024, 611, Some(true)),
            "len=3 read=1024 at=611 prev=ok hex=01ff7f"
        );
    }

    #[test]
    fn describe_garbled_names_previous_chunk_state_when_bad_or_unknown() {
        assert_eq!(
            describe_garbled(&[0x0a], 8, 2, Some(false)),
            "len=1 read=8 at=2 prev=bad hex=0a"
        );
        assert_eq!(describe_garbled(&[], 8, 0, None), "len=0 read=8 at=0 prev=none hex=");
    }

    #[test]
    fn serial_link_passes_bridge_error_on_when_logging_it() {
        // `status`, `sniff` and `update-device` print these from the event, so logging one must not
        // consume it.
        let message = "the radio has stopped answering".try_into().unwrap();
        let mut bytes = frame(&ready());
        bytes.extend(frame(&BridgeToHost::Error { message }));

        let (events, mut received) = mpsc::channel(8);
        let state = Attempt::default();
        read_loop(
            Bytes(std::io::Cursor::new(bytes)),
            &events,
            &heard(),
            &state,
            &BridgeMemory::none(),
        );

        assert!(matches!(received.try_recv(), Ok(LinkEvent::Connected(_))));
        assert!(matches!(received.try_recv(), Ok(LinkEvent::Message(BridgeToHost::Error { .. }))));
    }

    #[test]
    fn serial_link_stays_unannounced_when_only_frames_before_ready_arrive() {
        // Stale frames prove nothing about this connection, so `connect` still runs out of
        // patience and the next connection asks again.
        let mut bytes = frame(&rx(10));
        bytes.extend(frame(&rx(20)));

        let (events, mut received) = mpsc::channel(8);
        let state = Attempt::default();
        let reason = read_loop(
            Bytes(std::io::Cursor::new(bytes)),
            &events,
            &heard(),
            &state,
            &BridgeMemory::none(),
        );

        assert!(received.try_recv().is_err(), "nothing passed on");
        assert!(!state.announced.load(Ordering::Relaxed));
        assert_eq!(reason.reason, crate::reasons::USB_DROPPED);
        assert_eq!(reason.said.as_deref(), Some("read failed: end of test bytes"));
    }

    #[test]
    fn serial_link_reports_new_life_when_p4_reboots_under_held_connection() {
        // The CH343 stays on the bus, so the reboot arrives on the same connection: the
        // bootloader's log at the wrong rate, then a `Ready` whose uptime fell.
        let up = |uptime_ms| up(BRIDGE_VERSION, [1, 2, 3, 4, 5, 6], uptime_ms);
        let mut bytes = frame(&up(50_000));
        bytes.extend([0x00, 0xF0, 0x80, 0xFE, 0x00, 0x13, 0x77, 0x00]);
        bytes.extend(frame(&up(120)));

        let (events, mut received) = mpsc::channel(8);
        let state = Attempt::default();
        read_loop(
            Bytes(std::io::Cursor::new(bytes)),
            &events,
            &heard(),
            &state,
            &BridgeMemory::none(),
        );

        let lives: Vec<u32> = std::iter::from_fn(|| received.try_recv().ok())
            .filter_map(|event| match event {
                LinkEvent::Connected(info) => Some(info.uptime_ms),
                _ => None,
            })
            .collect();
        assert_eq!(lives, [50_000, 120]);
    }

    #[test]
    fn serial_reader_reports_again_when_same_life_answers_twice() {
        // An update polls `Identify` and reads each answer.
        let up = |uptime_ms| up(BRIDGE_VERSION, [0x02, 0, 0x5E, 0x10, 0x44, 0xC0], uptime_ms);
        let mut bytes = frame(&up(50_000));
        bytes.extend(frame(&up(50_010)));

        let (events, mut received) = mpsc::channel(8);
        let state = Attempt::default();
        read_loop(
            Bytes(std::io::Cursor::new(bytes)),
            &events,
            &heard(),
            &state,
            &BridgeMemory::none(),
        );

        assert!(matches!(received.try_recv(), Ok(LinkEvent::Connected(_))));
        let Ok(LinkEvent::Again(core)) = received.try_recv() else { panic!("not a repeat") };
        assert_eq!(core.uptime_ms, 50_010);
        assert!(received.try_recv().is_err());
    }

    /// A port that hands out its bytes, then times out, and keeps what is written to it.
    struct FakePort {
        reply: std::io::Cursor<Vec<u8>>,
        written: Vec<u8>,
    }

    impl FakePort {
        fn answering(reply: Vec<u8>) -> Self {
            Self { reply: std::io::Cursor::new(reply), written: Vec::new() }
        }
    }

    impl std::io::Read for FakePort {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.reply.read(buf)? {
                0 => Err(std::io::ErrorKind::TimedOut.into()),
                n => Ok(n),
            }
        }
    }

    impl std::io::Write for FakePort {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    const WAIT: std::time::Duration = std::time::Duration::from_millis(20);

    #[test]
    fn serial_probe_returns_ready_mac_when_bridge_answers() {
        let mut port = FakePort::answering(frame(&ready()));
        assert_eq!(identify(&mut port, WAIT, WAIT), Some(([1, 2, 3, 4, 5, 6], BRIDGE_VERSION)));
        // One question, behind the lone `0x00`, and nothing more.
        let mut asked = [0u8; MAX_HOST_FRAME + 1];
        let n = encode_for_wire(&HostToBridge::Identify, true, &mut asked).unwrap();
        assert_eq!(port.written, &asked[..n]);
    }

    #[test]
    fn serial_probe_names_bridge_when_ready_is_from_another_major() {
        // The address and the version are in the frozen core, so a bridge on any build names both.
        let mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];
        let mut port = FakePort::answering(frame(&up(NEXT_MAJOR, mac, 0)));
        assert_eq!(identify(&mut port, WAIT, WAIT), Some((mac, NEXT_MAJOR)));
    }

    #[test]
    fn serial_probe_returns_ready_mac_when_garbage_and_frames_precede_it() {
        // A P4 that just booted printed its bootloader's log, and one already serving a host
        // sent frames before the answer.
        let mut reply = b"ESP-ROM:esp32p4-eco2-20240710\r\nrst:0x1".to_vec();
        reply.extend([0x00, 0xFF, 0x13, 0x00]);
        reply.extend(frame(&rx(40)));
        reply.extend(frame(&ready()));
        let mut port = FakePort::answering(reply);
        assert_eq!(identify(&mut port, WAIT, WAIT), Some(([1, 2, 3, 4, 5, 6], BRIDGE_VERSION)));
    }

    /// A P4 booting behind its CH343: the first `Identify` reaches the bootloader and is lost,
    /// and the app answers the next one.
    struct BootingPort {
        writes: usize,
        reply: std::io::Cursor<Vec<u8>>,
    }

    impl std::io::Read for BootingPort {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.writes < 2 {
                std::thread::sleep(Duration::from_millis(1));
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            match self.reply.read(buf)? {
                0 => Err(std::io::ErrorKind::TimedOut.into()),
                n => Ok(n),
            }
        }
    }

    impl std::io::Write for BootingPort {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.writes += 1;
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn serial_probe_returns_ready_mac_when_bridge_misses_first_identify() {
        let mut port = BootingPort { writes: 0, reply: std::io::Cursor::new(frame(&ready())) };
        let answer = identify(&mut port, Duration::from_secs(2), Duration::from_millis(10));
        assert_eq!(answer, Some(([1, 2, 3, 4, 5, 6], BRIDGE_VERSION)));
        assert_eq!(port.writes, 2, "asked again, and not after the answer");
    }

    #[test]
    fn serial_probe_asks_again_without_terminator_when_nothing_answers() {
        let mut port = FakePort::answering(Vec::new());
        assert_eq!(identify(&mut port, Duration::from_millis(55), Duration::from_millis(10)), None);
        let mut first = [0u8; MAX_HOST_FRAME + 1];
        let first_len = encode_for_wire(&HostToBridge::Identify, true, &mut first).unwrap();
        let mut again = [0u8; MAX_HOST_FRAME + 1];
        let again_len = encode_for_wire(&HostToBridge::Identify, false, &mut again).unwrap();
        assert_eq!(&port.written[..first_len], &first[..first_len]);
        let rest = &port.written[first_len..];
        assert!(rest.len() >= again_len, "asked again");
        assert!(rest.chunks(again_len).all(|ask| ask == &again[..again_len]), "{rest:?}");
    }

    #[test]
    fn serial_probe_returns_none_when_nothing_answers() {
        let mut port = FakePort::answering(frame(&rx(40)));
        assert_eq!(identify(&mut port, WAIT, WAIT), None);
    }

    /// What the writer saw, in order: bytes it took, and reports `write_loop` had sent by then.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Seen {
        Wrote(usize),
        Reported,
    }

    /// Takes at most four bytes a call, and notes before each the reports sent so far.
    struct Watching {
        reports: tokio::sync::mpsc::UnboundedReceiver<()>,
        seen: Vec<Seen>,
    }

    impl Watching {
        fn note_reports(&mut self) {
            while self.reports.try_recv().is_ok() {
                self.seen.push(Seen::Reported);
            }
        }
    }

    impl std::io::Write for Watching {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.note_reports();
            let n = buf.len().min(4);
            self.seen.push(Seen::Wrote(n));
            Ok(n)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// How many bytes the writer had taken at each report.
    fn written_at_reports(seen: &[Seen]) -> Vec<usize> {
        let mut total = 0;
        let mut at = Vec::new();
        for entry in seen {
            match entry {
                Seen::Wrote(n) => total += n,
                Seen::Reported => at.push(total),
            }
        }
        at
    }

    #[test]
    fn serial_link_counts_command_done_when_writer_has_written_it() {
        // `PacedSender` waits on the done count to know a USB write went out. Counted on the
        // hand-over, a write the port never drains reads as written, and its stall path never
        // runs. `Identify` is `connect`'s own, and the handle never counted it.
        let (report_tx, report_rx) = tokio::sync::mpsc::unbounded_channel();
        let (queue, commands) = std::sync::mpsc::channel();
        queue.send(Outgoing { cmd: HostToBridge::Identify, counted: false }).unwrap();
        queue.send(Outgoing { cmd: HostToBridge::GetStatus, counted: true }).unwrap();
        drop(queue);
        let mut port = Watching { reports: report_rx, seen: Vec::new() };
        write_loop(&mut port, &commands, &AtomicBool::new(false), &report_tx);
        port.note_reports();

        let mut buf = [0u8; MAX_HOST_FRAME + 1];
        let identify = encode_for_wire(&HostToBridge::Identify, true, &mut buf).unwrap();
        let status = encode_for_wire(&HostToBridge::GetStatus, false, &mut buf).unwrap();
        assert_eq!(written_at_reports(&port.seen), [identify + status], "{:?}", port.seen);
    }

    #[test]
    fn serial_link_counts_queued_commands_done_when_connection_ends() {
        // A writer that stops, or never reaches its queue, leaves commands unreported. A sender
        // waiting on the count would wait on them forever, so the end counts them, and only
        // them: one the writer reported is not counted again.
        let (handle, mut plumbing) = crate::link_pair();
        for _ in 0..3 {
            handle.send_bulk(HostToBridge::GetStatus).unwrap();
        }
        let mut tally = Tally::default();
        for _ in 0..3 {
            assert!(plumbing.commands.try_recv().is_some());
            tally.hand();
        }
        tally.report(&mut plumbing.commands, 1);
        assert_eq!((handle.written_count(), handle.backlog()), (1, 2));

        tally.settle(&mut plumbing.commands);
        assert_eq!((handle.written_count(), handle.backlog()), (3, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn serial_link_ends_connection_when_writer_never_returns() {
        // A thread the kernel holds in `write` or `close` never ends, and joining it blocks a
        // runtime worker for good. A thread parked on a channel stands in for it.
        let registry = std::sync::Mutex::new(Vec::new());
        let (held, closed) = register_in(&registry, "/dev/ttyACM0");
        let (release, parked) = std::sync::mpsc::channel::<()>();
        let wedged = std::thread::spawn(move || {
            let _ = parked.recv();
            drop(held);
        });

        let started = tokio::time::Instant::now();
        assert!(!port_closed(closed.clone(), PORT_CLOSE_WITHIN).await);
        assert_eq!(started.elapsed(), PORT_CLOSE_WITHIN);

        release.send(()).unwrap();
        wedged.join().unwrap();
        assert!(port_closed(closed, PORT_CLOSE_WITHIN).await, "closes once the thread lets go");
    }

    #[tokio::test]
    async fn serial_link_lists_port_as_held_when_a_handle_stays_open() {
        // `main` names the port so the operator knows to replug it.
        let registry = std::sync::Mutex::new(Vec::new());
        let (held, _) = register_in(&registry, "/dev/ttyACM0");
        let (other, _) = register_in(&registry, "/dev/ttyACM1");
        drop(other);
        assert_eq!(held_in(&registry, Duration::from_millis(20)).await, ["/dev/ttyACM0"]);
        drop(held);
    }

    #[tokio::test]
    async fn serial_link_lists_no_port_as_held_when_every_handle_closes() {
        let registry = std::sync::Mutex::new(Vec::new());
        let (held, _) = register_in(&registry, "/dev/ttyACM0");
        let closing = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            drop(held);
        });
        assert!(held_in(&registry, Duration::from_secs(2)).await.is_empty());
        assert!(registry.lock().unwrap().is_empty(), "a closed port's entry goes");
        closing.await.unwrap();
    }
}
