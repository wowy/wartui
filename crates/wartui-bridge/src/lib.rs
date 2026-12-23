//! The host side of the link to the P4 bridge.
//!
//! Everything above this crate talks to a [`LinkHandle`] and never learns
//! whether the frames came from a real dongle or from [`sim`]. That is what
//! lets the fleet engine and the TUI be built and tested with nothing plugged
//! in.
//!
//! A real bridge is reached two ways: over USB through its CH343 ([`serial`]), or over Bluetooth
//! through its C6 ([`ble`]). A Bluetooth scan finds a bridge by the id it advertises, its last two
//! octets, and never by its name, which is a label for a person and free to change. Both admit
//! what the bridge sends through one rule, that a connection starts at its first `Ready`
//! (`gate`). A later `Ready` of the same life goes up as [`LinkEvent::Again`], since an update
//! reads its outcome from the answers to its `Identify` polls. They differ where the links do.
//! Both ask with `Identify` until a `Ready` answers. USB also sends a keepalive, since the P4's
//! USB gate closes after 15 s of silence: a `GetStatus`, or an `Identify` toward an incompatible
//! bridge, which decodes no other host frame. A Bluetooth subscription is the attachment and that
//! gate never closes on silence, so Bluetooth sends none. A Bluetooth write is a fragment of the
//! stream, so each connection's first starts with a `0x00` to end any partial frame. And over
//! Bluetooth, the P4's notice that a USB host took the bridge reads as the link going down, with
//! the central still subscribed for the handback.
//!
//! **A Bluetooth link is closed before the process exits.** The bridge serves a central for as
//! long as it stays subscribed, and a process that exits with the link up leaves BlueZ connected
//! to it, so the bridge keeps serving a host that is gone. Unsubscribing and disconnecting are
//! async calls, which a runtime shutting down never finishes. So every Bluetooth transport counts
//! itself running until its supervisor returns, [`LinkHandle::close`] waits for its own, and
//! [`close_all`] waits for every one before `main` returns, so no command path has to remember
//! to. Serial and the simulator close at once.
//!
//! **Every command a transport takes is reported done exactly once**, written or dropped
//! ([`CommandRx::done`], [`CommandRx::discard`]). [`LinkHandle::written_count`] is that count and
//! [`LinkHandle::backlog`] what is queued past it, so a sender that waits on it ([`pace`]) waits
//! for the link rather than a timer, and never hangs on a command the transport let go. Serial
//! is done with a command once its writer thread has written it, or at the connection's end for
//! one it never wrote, the simulator once it has handled one, and Bluetooth once the write group
//! carrying it is answered or has failed. Bluetooth also drops
//! what was queued before a connection's `Ready`, as the gate drops what decodes before it: a
//! command queued during a gap would reach the next connection stale. USB keeps it, since
//! `wartui reset` writes before any `Ready`. A transport outside this crate builds its link with
//! [`link_pair`] or [`link_pair_awaited`].
//!
//! **An incompatible bridge gets the frozen core alone.** A `Ready` whose rest this host did not
//! read, another major or a rest that does not decode, goes up as [`LinkEvent::Incompatible`] and
//! starts no connection. The bridge shares only the frozen messages with this host, so while the
//! last `Ready` heard was one of these, [`LinkHandle`]'s sends refuse every command but
//! `Identify`, `Reset` and `Update` ([`SendError::Incompatible`]). The rule is held in one
//! [`Compatibility`] that the transport sets from each `Ready` and the handle reads, never in the
//! connection: over USB the CH343 holds the connection through an update, so a bridge turns
//! compatible, or incompatible, under it. It outlives a disconnect, since the bridge is the same
//! until a `Ready` says otherwise, and before the first `Ready` nothing is refused: `wartui reset`
//! sends `Reset` blind.
//!
//! It also owns what the OS says a serial port is, in [`ports`], with no judgment about which of
//! them is a bridge, so anything else that opens a device reads the same description. The USB
//! transport reaches the ports through [`pipe::Ports`], so its protocol is one code path whatever
//! lists and opens them; `wartui-desktop`'s `SerialPorts` is the adapter built on `serialport`.
//! The Bluetooth transport reaches the radio through [`pipe::Radio`] the same way, and
//! `wartui-desktop`'s `BleRadio` is the adapter built on btleplug. A stack that pairs on request is
//! a [`pairer::Pairer`]. This crate names no desktop I/O library, so it compiles for a phone.
//!
//! **A transport's reason is the operator's text.** Every front end shows a
//! [`LinkEvent::Disconnected`]'s reason and a [`TransportError`]'s text as they are, for a cause it
//! does not word itself, so each is a line from [`reasons`], and the stack's own words go to the
//! log. A [`TransportError`] holds them apart ([`TransportError::said`]) and exposes no source:
//! `wartui`'s `main` prints each source of a failure as a `Caused by:` line.

pub mod ble;
mod gate;
#[cfg(test)]
mod log_capture;
pub mod pace;
pub mod pairer;
pub mod pipe;
pub mod ports;
pub mod reasons;
pub mod remember;
pub mod serial;
pub mod sim;
pub mod spec;
pub mod wire;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use portable_atomic::{AtomicU64, Ordering};
use thiserror::Error;
use tokio::sync::{mpsc, watch};
use wartui_proto::bus::{NodeBoard, Version};
use wartui_proto::link::{
    BRIDGE_VERSION, BridgeToHost, HostToBridge, LinkError, LoopPhase, RadioInfo, Ready, ReadyCore,
    ReadyRest, ShortStr, Standing, Trial,
};
use wartui_proto::mac::Mac;
use wartui_proto::ota::image::DIGEST_LEN;
use wartui_proto::reset::ResetCause;

/// Inbound event queue depth.
///
/// Bounded on purpose: if the engine ever wedges, we want the reader to stop
/// pulling bytes rather than grow without limit.
pub const EVENT_CAPACITY: usize = 4096;

/// Depth of the urgent command queue, which carries channel assignments.
///
/// Small, because an assignment is answered by the next heartbeat and a deep backlog would
/// be stale by the time it went out.
pub const URGENT_CAPACITY: usize = 64;

/// Depth of the bulk command queue: status polls, update records, resets.
pub const BULK_CAPACITY: usize = 512;

/// The longest [`LinkHandle::close`] and [`close_all`] wait for a Bluetooth link to unsubscribe
/// and disconnect. The unsubscribe takes milliseconds, and frees the bridge for another host.
/// The disconnect takes BlueZ 2 s, the timer its `Device1.Disconnect` runs before it drops a
/// link, and BlueZ abandons it if the caller exits first: on D0:1C a 2 s wait left the PC
/// connected after five of six `status` runs. A transport still connecting takes longer, and is
/// left to the runtime's shutdown.
pub const CLOSE_WITHIN: Duration = Duration::from_secs(4);

/// What the bridge announced about itself when it came up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeInfo {
    /// The bridge's MAC: its C6's, which names the bridge.
    pub mac: Mac,
    /// Bridge firmware version.
    pub fw_version: String,
    /// Why the bridge is running this life rather than the last one. Carried up here
    /// rather than logged and dropped, because a bridge restarts underneath a host
    /// that has no other way to tell.
    pub reset_cause: ResetCause,
    /// Where the previous life stopped, when the reset preserved it.
    pub last_phase: LoopPhase,
    /// How long the bridge had been up when it announced itself.
    ///
    /// Small means this connection is talking to a bridge that has just restarted;
    /// see `gate::is_a_new_life`.
    pub uptime_ms: u32,
    /// What carries the nodes, which names their slots for the operator.
    pub node_board: NodeBoard,
    /// The C6 behind the P4, as it described itself. Its reset cause is the only record of
    /// a radio crash under a running bridge. `None` until it answers.
    pub radio: Option<RadioInfo>,
    /// The digest appended to the P4's booted image. `wartui update-device` reads it to tell an
    /// installed image from a rollback. `None` when the P4 cannot read one: its partition
    /// table did not read, or the image carries no appended digest.
    pub image: Option<[u8; DIGEST_LEN]>,
    /// The P4 firmware's version (`wartui_proto::link::BRIDGE_VERSION`'s, on a bridge from this
    /// tree).
    pub version: Version,
    /// Where the booted image's trial stands.
    pub trial: Trial,
}

impl BridgeInfo {
    /// The bridge a `Ready` with this `core` and `rest` announces.
    #[must_use]
    pub fn from_ready(core: &ReadyCore, rest: ReadyRest) -> Self {
        Self {
            mac: core.mac,
            fw_version: rest.fw_version.as_str().to_owned(),
            reset_cause: rest.reset_cause,
            last_phase: rest.last_phase,
            uptime_ms: core.uptime_ms,
            node_board: rest.node_board,
            radio: rest.radio,
            image: core.image(),
            version: core.version,
            trial: core.trial,
        }
    }

    /// How this bridge stands against the host this tree builds: [`Standing::Same`], or
    /// [`Standing::Fewer`] for another minor, since this host read its rest.
    #[must_use]
    pub const fn standing(&self) -> Standing {
        Standing::of(self.version, BRIDGE_VERSION, true)
    }

    /// What its `Ready`'s frozen core says, which every bridge answers with.
    #[must_use]
    pub const fn core(&self) -> BridgeCore {
        BridgeCore {
            mac: self.mac,
            image: self.image,
            version: self.version,
            trial: self.trial,
            uptime_ms: self.uptime_ms,
            standing: self.standing(),
        }
    }

    /// The `Ready` this bridge announces itself with, `uptime_ms` into its life.
    #[must_use]
    pub fn ready(&self, uptime_ms: u32) -> Ready {
        Ready {
            core: ReadyCore {
                mac: self.mac,
                image: self.image.unwrap_or([0; DIGEST_LEN]),
                version: self.version,
                trial: self.trial,
                uptime_ms,
            },
            rest: Some(ReadyRest {
                fw_version: ShortStr::try_from(self.fw_version.as_str()).unwrap_or_default(),
                reset_cause: self.reset_cause,
                last_phase: self.last_phase,
                node_board: self.node_board,
                radio: self.radio.clone(),
            }),
        }
    }
}

/// What a `Ready`'s frozen core says of the bridge: the fields an update's outcome is read from,
/// and how the bridge stands against this host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BridgeCore {
    /// The bridge's MAC.
    pub mac: Mac,
    /// The digest appended to the P4's booted image, `None` when it cannot read one.
    pub image: Option<[u8; DIGEST_LEN]>,
    /// The P4 firmware's version.
    pub version: Version,
    /// Where the booted image's trial stands.
    pub trial: Trial,
    /// How long the bridge had been up when it sent the `Ready`.
    pub uptime_ms: u32,
    /// How the bridge stands against [`BRIDGE_VERSION`], as its `Ready` read.
    pub standing: Standing,
}

impl BridgeCore {
    /// The core of a `Ready` whose rest this host did not read: another major, or a rest that did
    /// not decode.
    #[must_use]
    pub fn unread(core: &ReadyCore) -> Self {
        Self {
            mac: core.mac,
            image: core.image(),
            version: core.version,
            trial: core.trial,
            uptime_ms: core.uptime_ms,
            standing: Standing::of(core.version, BRIDGE_VERSION, false),
        }
    }

    /// Whether this host reads every message both ends know: [`Standing::Same`] or
    /// [`Standing::Fewer`]. Any other bridge shares the frozen core alone.
    #[must_use]
    pub const fn compatible(&self) -> bool {
        matches!(self.standing, Standing::Same | Standing::Fewer { .. })
    }
}

/// Something that happened on the link.
// `Message` is much larger than the other variants because it carries an
// inline node record. Boxing it would mean an allocation for every frame
// received, and buys nothing: tokio's channels allocate blocks as messages
// arrive rather than reserving the full capacity up front, so an idle queue
// costs nothing either way.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkEvent {
    /// A bridge came up and its protocol version was accepted.
    Connected(BridgeInfo),
    /// A `Ready` from a life this connection has already reported: an answer to another
    /// `Identify`. It starts nothing; a caller that asked reads the bridge's state from it.
    Again(BridgeCore),
    /// A `Ready` whose rest this host did not read: a bridge on another major, or on this major
    /// with a rest that does not decode ([`BridgeCore::standing`]). Sent for each such `Ready`, on
    /// a connection announced or not. It starts no connection and ends any announcement: this
    /// host shares the frozen core alone with the bridge ([`SendError::Incompatible`]).
    Incompatible {
        /// What the frozen core says.
        core: BridgeCore,
        /// A life this connection has not seen yet.
        fresh: bool,
    },
    /// The link went away, or is up and not serving this host ([`DisconnectCause`] says which).
    /// The transport keeps trying to reconnect.
    Disconnected {
        /// Why, in terms fit to show a user.
        reason: String,
        /// What the transport knows of why, for a caller that acts on it. Nothing reads
        /// `reason`'s words for this.
        cause: DisconnectCause,
    },
    /// A decoded message from the bridge.
    Message(BridgeToHost),
    /// A frame arrived that could not be decoded. Counted rather than fatal:
    /// resets and cable events produce these, and the framing recovers.
    Garbled(LinkError),
}

impl LinkEvent {
    /// The core of the `Ready` this event carries, and whether it is a new life: `Connected` is
    /// one, `Again` is not, and `Incompatible` says. `None` for any other event.
    #[must_use]
    pub fn ready(&self) -> Option<(BridgeCore, bool)> {
        match self {
            Self::Connected(info) => Some((info.core(), true)),
            Self::Again(core) => Some((*core, false)),
            Self::Incompatible { core, fresh } => Some((*core, *fresh)),
            _ => None,
        }
    }
}

/// The reason a [`DisconnectCause::UsbTookBridge`] link down gives the operator. The P4's own
/// notice, [`wartui_proto::link::USB_TOOK_BRIDGE`], is a firmware string the transport matches.
pub const USB_TOOK_DEVICE: &str = "the device is in use over USB";

/// Why a link is down, as far as the transport can tell. Only the Bluetooth transport names a
/// cause other than [`DisconnectCause::Other`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectCause {
    /// Nothing the transport can name: a cable, range, a port or a connect that failed, a reset.
    Other,
    /// This host's own Bluetooth failed the search: it has no adapter
    /// ([`TransportError::NoAdapter`]), or a scan, the OS's listing or the recall of the
    /// remembered address failed or went unanswered ([`TransportError::Radio`]). A front end words
    /// it for its own radio.
    RadioFailed,
    /// A USB host took the bridge from this Bluetooth central, which stays subscribed for the
    /// handback.
    UsbTookBridge,
    /// The subscription waits on the OS, which can show a pairing dialog. The transport is
    /// still connected and waiting, and a `Connected` or another `Disconnected` follows.
    AwaitingPairing,
    /// The subscription that waited on the OS's pairing is through, and the bridge has not
    /// announced itself: a USB host may hold it. The transport stays subscribed, and a
    /// `Connected` or another `Disconnected` follows.
    AwaitingReady,
    /// The bridge refused this host's subscription or write request with an ATT authentication or
    /// encryption error: it holds no bond for this host. [`TransportError::NotBonded`] words it.
    NotBonded,
    /// The bridge may have refused this host for want of a bond, by one of two signs: the link
    /// dropped before any `Ready` when the C6 drops a central it holds no bond for, or the OS's
    /// pairing on the link failed ([`pipe::RadioErrorKind::PairingFailed`]) too soon for its
    /// request to have lapsed. A P4 reset or range lost at that moment looks the same, so it
    /// proves nothing. [`TransportError::MaybeNotBonded`] words it.
    MaybeNotBonded,
    /// The OS's Bluetooth is turned off ([`pipe::RadioErrorKind::PoweredOff`]).
    RadioOff,
    /// The OS does not let this app use Bluetooth ([`pipe::RadioErrorKind::Unauthorized`]).
    NotAuthorized,
    /// The OS does not let this app have the host's precise location, which its search for the
    /// bridge needs ([`pipe::RadioErrorKind::LocationRefused`]).
    LocationRefused,
    /// The host's location services are off, which its search for the bridge needs
    /// ([`pipe::RadioErrorKind::LocationOff`]).
    LocationOff,
    /// The OS holds a bond the bridge no longer does ([`pipe::RadioErrorKind::PeerForgotBond`]).
    StaleBond,
    /// This host's OS holds no bond for the bridge, so the transport ended rather than let the OS
    /// pair. The operator's Connect pairs again ([`pipe::RadioErrorKind::NoBond`]).
    NoBond,
    /// The operator declined the OS's pairing request
    /// ([`pipe::RadioErrorKind::PairingNotAccepted`]), or left it unanswered until the bridge's
    /// pairing deadline ended the link, which is read from the time. The transport ended rather
    /// than raise it again, and the operator's Connect does. Range lost close to that deadline
    /// looks the same.
    PairingNotAccepted,
    /// The search heard no bridge it could use. [`TransportError::NotFound`] words it.
    NotAdvertising,
    /// The search heard several bridges and none was named.
    /// [`TransportError::SeveralAdvertising`] words it.
    SeveralAdvertising,
}

/// [`RECOVERY_ADDRESS`] as a literal, for `concat!`.
macro_rules! recovery_address {
    () => {
        "https://github.com/wowy/wartui#recovering-a-device"
    };
}

/// Where a device is built or recovered: the root README's "Recovering a device", which links
/// the manual's steps. An operator has no checkout to open a path in, so it is the page's address.
///
/// Here rather than in `wartui` because [`TransportError::NoBridgeFound`] says it too, and this
/// crate sits below that one. At 50 characters it fits a line of the fault box at 58 columns, so
/// the TUI shows it whole.
pub const RECOVERY_ADDRESS: &str = recovery_address!();

/// Where a device with no firmware, which does not answer on its DATA port, is set up. Short, so
/// the reason it ends fits a 58-column screen's fault box.
pub const NO_FIRMWARE_P4: &str = concat!("No firmware? See ", recovery_address!());

pub use reasons::{NOT_OPENED, PORT_FORBIDDEN};

/// Why the link could not be established or used.
#[derive(Debug, Error)]
pub enum TransportError {
    /// No CH343 is attached. A bridge on any other port is reached only by its path.
    #[error(
        "no wartui device found: connect its DATA port, or name one with --device PATH. {}",
        NO_FIRMWARE_P4
    )]
    NoBridgeFound,
    /// A bridge was named by its address, and no attached CH343 answered with it.
    #[error("no attached wartui device answered as {spec}")]
    NoSuchBridge {
        /// The address that was asked for.
        spec: String,
    },
    /// Several CH343s are attached and nothing says which of them is the bridge.
    #[error(
        "several USB serial ports could be the device and none is known to be ({boards}); \
             name one with --device"
    )]
    AmbiguousBridge {
        /// The CH343s that were found, by path.
        boards: String,
    },
    /// A bridge was named by the end of its address, and several bridges answered ending that
    /// way.
    #[error(
        "several attached wartui devices end with {spec} ({boards}); name one by more of its \
         address"
    )]
    AmbiguousName {
        /// The octets that were asked for.
        spec: String,
        /// The bridges that end with them.
        boards: String,
    },
    /// The OS refused the port.
    #[error("{} {port}: {}", NOT_OPENED, PORT_FORBIDDEN)]
    Forbidden {
        /// The port path.
        port: String,
    },
    /// Opening the port failed for a reason other than permission ([`Self::open`]).
    #[error("{}", reasons::open_failed(.port, *.busy))]
    Open {
        /// The port path.
        port: String,
        /// The OS said another holds the port.
        busy: bool,
        /// The OS's words, for the log ([`Self::said`]).
        said: String,
    },
    /// Enumerating serial ports failed ([`Self::enumerate`]).
    #[error("{}", reasons::LIST_FAILED)]
    Enumerate {
        /// The OS's words, for the log ([`Self::said`]).
        said: String,
    },
    /// The OS has no Bluetooth adapter to use.
    #[error("{}", reasons::NO_ADAPTER)]
    NoAdapter,
    /// No bridge the spec names advertised its id within the scan.
    #[error(
        "{} over Bluetooth in {secs}s; check the device is powered and in range",
        not_advertised(.bridge.as_deref())
    )]
    NotFound {
        /// The bridge scanned for: its octets, or the spec as written when it gives one octet.
        /// `None` for any bridge.
        bridge: Option<String>,
        /// How long the scan ran.
        secs: u64,
    },
    /// Several bridges advertise, and nothing says which is meant.
    #[error(
        "several wartui devices advertise over Bluetooth ({bridges}); name one with --device XX:YY"
    )]
    SeveralAdvertising {
        /// Their octets, `XX:YY`.
        bridges: String,
    },
    /// The bridge refused this host's link, which is not encrypted with a bond it holds.
    #[error(
        "the device {bridge} refused this PC over Bluetooth because they are not paired; pair \
         once with `wartui bluetooth pair --device {bridge}`"
    )]
    NotBonded {
        /// The bridge, as its last two octets.
        bridge: String,
    },
    /// The bridge dropped this host before serving it, when it drops a host it holds no bond for.
    #[error(
        "if this PC is not paired, pair once with `wartui bluetooth pair --device {bridge}`: the \
         device {bridge} dropped this PC over Bluetooth before serving it, as it drops a PC it is \
         not paired with"
    )]
    MaybeNotBonded {
        /// The bridge, as its last two octets.
        bridge: String,
    },
    /// This host's Bluetooth stack failed a call of the search, or did not answer one in time,
    /// as `kind`.
    #[error("{}", reasons::radio_failed(*.kind))]
    Radio {
        /// What the stack named, which words the line.
        kind: pipe::RadioErrorKind,
        /// The stack's words, for the log ([`Self::said`]).
        said: String,
    },
    /// The transport refused what it was asked, in words of its own: no stack's failure.
    #[error("{0}")]
    Bluetooth(String),
}

impl TransportError {
    /// The OS failed to open `port` with `error`, for a reason other than permission, which is
    /// [`Self::Forbidden`]. Its words are kept apart ([`Self::said`]) and logged by whatever
    /// reports the failure: a transport's supervisor, or the one-shot call that returns it.
    #[must_use]
    pub fn open(port: impl Into<String>, error: &std::io::Error) -> Self {
        let port = port.into();
        Self::Open {
            busy: error.kind() == std::io::ErrorKind::ResourceBusy,
            said: error.to_string(),
            port,
        }
    }

    /// The OS failed to list its serial ports with `error`, kept and logged as [`Self::open`]'s is.
    #[must_use]
    pub fn enumerate(error: &std::io::Error) -> Self {
        Self::Enumerate { said: error.to_string() }
    }

    /// The stack's or the OS's own words for this failure, which its text leaves out: for the
    /// log, never for a screen.
    #[must_use]
    pub fn said(&self) -> Option<&str> {
        match self {
            Self::Open { said, .. } | Self::Enumerate { said } | Self::Radio { said, .. } => {
                Some(said)
            }
            Self::NoBridgeFound
            | Self::NoSuchBridge { .. }
            | Self::AmbiguousBridge { .. }
            | Self::AmbiguousName { .. }
            | Self::Forbidden { .. }
            | Self::NoAdapter
            | Self::NotFound { .. }
            | Self::SeveralAdvertising { .. }
            | Self::NotBonded { .. }
            | Self::MaybeNotBonded { .. }
            | Self::Bluetooth(_) => None,
        }
    }
}

/// What [`TransportError::NotFound`] says did not advertise: the `bridge` named, or any.
fn not_advertised(bridge: Option<&str>) -> String {
    bridge.map_or_else(
        || "no wartui device advertised".to_owned(),
        |bridge| format!("device {bridge} did not advertise"),
    )
}

/// Why a command could not be queued.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SendError {
    /// The transport has shut down.
    #[error("link closed")]
    Closed,
    /// The queue is full. For urgent commands this means the bridge is not
    /// keeping up and the assignment should be retried on the next heartbeat
    /// rather than blocking the engine.
    #[error("command queue full")]
    Full,
    /// The last `Ready` heard was this bridge's, whose rest this host did not read, so it takes
    /// `Identify`, `Reset` and `Update` alone ([`Compatibility`]).
    #[error("the device runs other firmware: update it")]
    Incompatible(BridgeCore),
}

/// Whether the last `Ready` a link heard left its rest unread, shared by the transport, which
/// sets it from each `Ready` ([`Self::heard`]), and the [`LinkHandle`], whose sends obey it.
///
/// Held apart from any one connection, so it outlives a disconnect: the bridge on the other end
/// is the same until a `Ready` says otherwise. Before the first `Ready` it holds nothing, and
/// nothing is refused.
#[derive(Debug, Clone, Default)]
pub struct Compatibility(Arc<Mutex<Option<BridgeCore>>>);

impl Compatibility {
    /// A `Ready` with `core` arrived: the link is incompatible when the core says so, and
    /// compatible when it does not.
    pub fn heard(&self, core: &BridgeCore) {
        *self.lock() = (!core.compatible()).then_some(*core);
    }

    /// The core of the last `Ready` heard, while it was one this host could not read.
    #[must_use]
    pub fn incompatible(&self) -> Option<BridgeCore> {
        *self.lock()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<BridgeCore>> {
        // The value is written whole, so a panic elsewhere leaves nothing torn.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether `cmd` is one of the frozen messages, which every bridge that carries the core reads.
const fn is_frozen(cmd: &HostToBridge) -> bool {
    matches!(cmd, HostToBridge::Identify | HostToBridge::Reset | HostToBridge::Update(_))
}

/// The engine's end of the link.
///
/// A transport announces a bridge once per life, as [`LinkEvent::Connected`], so the handle keeps
/// the announcement it has read ([`LinkHandle::announced`]) for whoever holds it next, and the core
/// of the last `Ready` it has read, of any kind ([`LinkHandle::reached`]). Toward an incompatible
/// bridge its sends take the frozen messages alone ([`SendError::Incompatible`]).
#[derive(Debug)]
pub struct LinkHandle {
    events: mpsc::Receiver<LinkEvent>,
    urgent: mpsc::Sender<HostToBridge>,
    bulk: mpsc::Sender<HostToBridge>,
    /// Commands accepted by either queue.
    queued: AtomicU64,
    /// Commands the transport is done with.
    written: watch::Receiver<u64>,
    /// Ends when a transport that must finish before exit has finished; `None` for the rest.
    running: Option<Finished>,
    /// The bridge the link has announced now: the last `Connected` read, until an
    /// `Incompatible`, a `Disconnected` or the transport's end.
    announced: Option<BridgeInfo>,
    /// The core of the last `Ready` read, `Connected`, `Again` or `Incompatible`, until a
    /// `Disconnected` or the transport's end.
    reached: Option<BridgeCore>,
    /// The core of the last `Incompatible` read, until a `Connected`: kept through a
    /// `Disconnected`, since the bridge is the same until a readable `Ready` says otherwise.
    unread: Option<BridgeCore>,
    /// Whether the last `Ready` the transport heard went unread, which [`Self::try_send`] obeys.
    compatibility: Compatibility,
}

impl LinkHandle {
    /// Close the link, and wait up to [`CLOSE_WITHIN`] for the transport to let the bridge go.
    /// Over Bluetooth that is the unsubscribe and the disconnect; over USB and in the simulator
    /// it is at once.
    pub async fn close(self) {
        let Self { events, urgent, bulk, running, .. } = self;
        drop((events, urgent, bulk));
        if let Some(running) = running {
            let _ = tokio::time::timeout(CLOSE_WITHIN, running.wait()).await;
        }
    }

    /// Wait for the next event, or `None` once the transport has stopped. Cancel-safe: the
    /// announcement it keeps ([`Self::announced`]) moves in the poll that returns the event.
    pub async fn recv(&mut self) -> Option<LinkEvent> {
        let event = self.events.recv().await;
        match &event {
            Some(LinkEvent::Connected(info)) => {
                self.announced = Some(info.clone());
                self.reached = Some(info.core());
                self.unread = None;
            }
            Some(LinkEvent::Again(core)) => self.reached = Some(*core),
            // The life announced is gone: the bridge rebooted into a build this host cannot read.
            Some(LinkEvent::Incompatible { core, .. }) => {
                self.announced = None;
                self.reached = Some(*core);
                self.unread = Some(*core);
            }
            Some(LinkEvent::Disconnected { .. }) | None => {
                self.announced = None;
                self.reached = None;
            }
            Some(LinkEvent::Message(_) | LinkEvent::Garbled(_)) => {}
        }
        event
    }

    /// Whether the transport has stopped, so no event will come after those already queued. A
    /// reconnecting transport has not ended.
    #[must_use]
    pub fn ended(&self) -> bool {
        self.events.is_closed()
    }

    /// The bridge the link has announced now, as [`Self::recv`] has read it: the last
    /// `Connected`, or `None` once an `Incompatible`, a `Disconnected` or the transport's end
    /// follows it. A bridge that rebooted into a build this host cannot read announces nothing.
    #[must_use]
    pub fn announced(&self) -> Option<&BridgeInfo> {
        self.announced.as_ref()
    }

    /// The core of the last `Ready` [`Self::recv`] has read, a new life's, a repeat's or an
    /// incompatible bridge's, or `None` once a `Disconnected` or the transport's end follows it:
    /// the bridge reached now.
    #[must_use]
    pub fn reached(&self) -> Option<&BridgeCore> {
        self.reached.as_ref()
    }

    /// The core of the last `Incompatible` [`Self::recv`] has read, until it reads a `Connected`.
    /// Unlike [`Self::reached`] it outlives a `Disconnected` and the transport's end: the bridge
    /// on the other end is the one this host knows it cannot read until a readable `Ready` says
    /// otherwise. Unlike [`Self::incompatible`] it moves only as the handle reads, so a link
    /// nothing has read yet holds nothing, however fast its transport heard a `Ready`. A capture
    /// and the wait for a `Ready` refuse by it.
    #[must_use]
    pub fn heard_incompatible(&self) -> Option<&BridgeCore> {
        self.unread.as_ref()
    }

    /// The core of the last `Ready` the transport heard, while it was one whose rest this host
    /// did not read; the sends then refuse all but the frozen messages. Read from the transport,
    /// so it can lead [`Self::recv`] and [`Self::heard_incompatible`].
    #[must_use]
    pub fn incompatible(&self) -> Option<BridgeCore> {
        self.compatibility.incompatible()
    }

    /// Queue a command that answers a node's heartbeat.
    ///
    /// Never blocks: a full queue means the bridge is behind, and the engine
    /// must keep running rather than wait on it.
    ///
    /// # Errors
    /// [`SendError`] if the queue is full, the link has closed, or the bridge is incompatible and
    /// `cmd` is not a frozen message.
    pub fn send_urgent(&self, cmd: HostToBridge) -> Result<(), SendError> {
        self.try_send(&self.urgent, cmd)
    }

    /// Queue a command that can wait behind urgent traffic.
    ///
    /// # Errors
    /// As [`Self::send_urgent`].
    pub fn send_bulk(&self, cmd: HostToBridge) -> Result<(), SendError> {
        self.try_send(&self.bulk, cmd)
    }

    /// How many commands either queue has accepted.
    #[must_use]
    pub fn queued(&self) -> u64 {
        self.queued.load(Ordering::Relaxed)
    }

    /// How many commands the transport is done with: written, or dropped.
    #[must_use]
    pub fn written_count(&self) -> u64 {
        *self.written.borrow()
    }

    /// How many accepted commands the transport is not yet done with.
    #[must_use]
    pub fn backlog(&self) -> u64 {
        // The transport can be done with a command before its send has counted it.
        self.queued().saturating_sub(self.written_count())
    }

    /// A waiter on [`Self::written_count`], to wake a sender as soon as the link catches up.
    #[must_use]
    pub fn written(&self) -> Written {
        Written(self.written.clone())
    }

    fn try_send(
        &self,
        tx: &mpsc::Sender<HostToBridge>,
        cmd: HostToBridge,
    ) -> Result<(), SendError> {
        // The one place the rule is enforced, whatever sends.
        if !is_frozen(&cmd)
            && let Some(core) = self.compatibility.incompatible()
        {
            return Err(SendError::Incompatible(core));
        }
        tx.try_send(cmd).map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => SendError::Full,
            mpsc::error::TrySendError::Closed(_) => SendError::Closed,
        })?;
        self.queued.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// Wakes when the transport is done with more commands ([`LinkHandle::written`]).
#[derive(Debug, Clone)]
pub struct Written(watch::Receiver<u64>);

impl Written {
    /// Resolves once the count moves. Pends forever once the transport is gone, so it can sit in
    /// a `select!` beside the link's events, which say so.
    pub async fn changed(&mut self) {
        if self.0.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// The transport's end of the same channels.
///
/// A transport sends [`LinkEvent`]s on `events` and takes commands from `commands`. It reports
/// every command it takes done exactly once, through [`CommandRx::done`] or
/// [`CommandRx::discard`] (the crate `//!`, "Every command a transport takes is reported done
/// exactly once"). Dropping the plumbing ends the link.
#[derive(Debug)]
pub struct LinkPlumbing {
    /// Where the transport reports what happened on the link.
    pub events: mpsc::Sender<LinkEvent>,
    /// The commands queued for the bridge.
    pub commands: CommandRx,
    /// Set from each `Ready` the transport hears, and read by the handle's sends.
    pub compatibility: Compatibility,
    /// Held while a transport that must finish before exit runs; dropped with it.
    _running: Option<watch::Sender<()>>,
}

/// Build a connected pair of endpoints.
#[must_use]
pub fn link_pair() -> (LinkHandle, LinkPlumbing) {
    let (event_tx, event_rx) = mpsc::channel(EVENT_CAPACITY);
    let (urgent_tx, urgent_rx) = mpsc::channel(URGENT_CAPACITY);
    let (bulk_tx, bulk_rx) = mpsc::channel(BULK_CAPACITY);
    let (written_tx, written_rx) = watch::channel(0);
    let compatibility = Compatibility::default();
    (
        LinkHandle {
            events: event_rx,
            urgent: urgent_tx,
            bulk: bulk_tx,
            queued: AtomicU64::new(0),
            written: written_rx,
            running: None,
            announced: None,
            reached: None,
            unread: None,
            compatibility: compatibility.clone(),
        },
        LinkPlumbing {
            events: event_tx,
            commands: CommandRx {
                urgent: urgent_rx,
                bulk: bulk_rx,
                held: None,
                written: written_tx,
            },
            compatibility,
            _running: None,
        },
    )
}

/// [`link_pair`] for a transport that must finish before the process exits: the handle's
/// [`LinkHandle::close`] and [`close_all`] wait until the plumbing is dropped.
#[must_use]
pub fn link_pair_awaited() -> (LinkHandle, LinkPlumbing) {
    let (mut handle, mut plumbing) = link_pair();
    let (tx, rx) = watch::channel(());
    running().push(Finished(rx.clone()));
    handle.running = Some(Finished(rx));
    plumbing._running = Some(tx);
    (handle, plumbing)
}

/// Ends once its transport has finished: the sender in its plumbing is dropped.
#[derive(Debug, Clone)]
struct Finished(watch::Receiver<()>);

impl Finished {
    async fn wait(mut self) {
        while self.0.changed().await.is_ok() {}
    }
}

/// Every transport this process started that must finish before it exits.
static RUNNING: Mutex<Vec<Finished>> = Mutex::new(Vec::new());

fn running() -> std::sync::MutexGuard<'static, Vec<Finished>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Wait up to `within` for every Bluetooth transport this process started to let its bridge
/// go. Each finishes once its [`LinkHandle`] is dropped or closed, so `main` calls this after the
/// command has returned, on every path.
pub async fn close_all(within: Duration) {
    let all = std::mem::take(&mut *running());
    let waits = futures_util::future::join_all(all.into_iter().map(Finished::wait));
    let _ = tokio::time::timeout(within, waits).await;
}

/// Receives commands, always preferring urgent ones.
///
/// Without this bias a burst of status polls can queue ahead of a channel
/// assignment and hold it back from the heartbeat it answers. It is the
/// concrete mechanism keeping assignments prompt.
///
/// It also keeps the count of commands the transport is done with, which the handle reads.
#[derive(Debug)]
pub struct CommandRx {
    urgent: mpsc::Receiver<HostToBridge>,
    bulk: mpsc::Receiver<HostToBridge>,
    /// A command taken and given back ([`Self::hold`]), returned before either queue.
    held: Option<HostToBridge>,
    written: watch::Sender<u64>,
}

impl CommandRx {
    /// Next command, urgent first. `None` once both senders are dropped.
    pub async fn recv(&mut self) -> Option<HostToBridge> {
        if let Some(cmd) = self.held.take() {
            return Some(cmd);
        }
        tokio::select! {
            biased;
            Some(cmd) = self.urgent.recv() => Some(cmd),
            Some(cmd) = self.bulk.recv() => Some(cmd),
            else => None,
        }
    }

    /// The next command already queued, urgent first, without waiting.
    pub fn try_recv(&mut self) -> Option<HostToBridge> {
        self.held
            .take()
            .or_else(|| self.urgent.try_recv().ok())
            .or_else(|| self.bulk.try_recv().ok())
    }

    /// Give back `cmd`, taken and not used: the next [`Self::recv`] or [`Self::try_recv`]
    /// returns it, and it stays owed a [`Self::done`].
    pub fn hold(&mut self, cmd: HostToBridge) {
        debug_assert!(self.held.is_none(), "one command held at a time");
        self.held = Some(cmd);
    }

    /// The transport is done with `n` more commands: written, or given up on.
    pub fn done(&mut self, n: u64) {
        if n > 0 {
            self.written.send_modify(|written| *written += n);
        }
    }

    /// Drop every command queued, counting each done, and return how many there were.
    pub fn discard(&mut self) -> usize {
        let mut dropped = 0;
        while self.try_recv().is_some() {
            dropped += 1;
        }
        self.done(dropped as u64);
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wartui_proto::link::BRIDGE_VERSION;

    #[tokio::test]
    async fn link_handle_prioritizes_urgent_commands_when_bulk_commands_are_backlogged() {
        // Without this bias a burst of status polls can queue ahead of a channel
        // assignment and hold it back from the heartbeat it answers.
        let (handle, mut plumbing) = link_pair();
        for _ in 0..32 {
            handle.send_bulk(HostToBridge::GetStatus).expect("queued");
        }
        handle.send_urgent(HostToBridge::Reset).expect("queued");

        assert_eq!(plumbing.commands.recv().await, Some(HostToBridge::Reset));
    }

    #[tokio::test]
    async fn link_handle_drains_bulk_commands_when_urgent_queue_is_empty() {
        let (handle, mut plumbing) = link_pair();
        handle.send_bulk(HostToBridge::GetStatus).expect("queued");
        handle.send_urgent(HostToBridge::Reset).expect("queued");

        assert_eq!(plumbing.commands.recv().await, Some(HostToBridge::Reset));
        assert_eq!(plumbing.commands.recv().await, Some(HostToBridge::GetStatus));
    }

    #[tokio::test]
    async fn command_rx_returns_none_when_link_handle_is_dropped() {
        let (handle, mut plumbing) = link_pair();
        drop(handle);
        assert_eq!(plumbing.commands.recv().await, None);
    }

    #[tokio::test]
    async fn link_handle_returns_full_error_when_urgent_queue_capacity_exceeded() {
        // The engine must keep running: a missed assignment is retried on the
        // next heartbeat, but a stalled engine misses everything.
        let (handle, _plumbing) = link_pair();
        for _ in 0..URGENT_CAPACITY {
            handle.send_urgent(HostToBridge::Reset).expect("queued");
        }
        assert_eq!(handle.send_urgent(HostToBridge::Reset), Err(SendError::Full));
    }

    /// A transport that lets its bridge go once the handle is gone, after `takes`.
    fn transport(
        mut plumbing: LinkPlumbing,
        takes: std::time::Duration,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while plumbing.commands.recv().await.is_some() {}
            tokio::time::sleep(takes).await;
            drop(plumbing);
        })
    }

    #[tokio::test]
    async fn link_handle_waits_for_transport_when_closed() {
        let (handle, plumbing) = link_pair_awaited();
        let task = transport(plumbing, std::time::Duration::from_millis(50));
        handle.close().await;
        assert!(task.is_finished(), "close returned before the transport let go");
    }

    #[tokio::test]
    async fn close_all_waits_for_transport_when_its_handle_was_dropped() {
        // The path every command takes: the handle goes with the command's future, and `main`
        // waits.
        let (handle, plumbing) = link_pair_awaited();
        let task = transport(plumbing, std::time::Duration::from_millis(50));
        drop(handle);
        close_all(CLOSE_WITHIN).await;
        assert!(task.is_finished(), "close_all returned before the transport let go");
    }

    #[tokio::test(start_paused = true)]
    async fn link_handle_gives_up_on_transport_when_it_outlasts_the_bound() {
        let (handle, plumbing) = link_pair_awaited();
        let task = transport(plumbing, CLOSE_WITHIN * 10);
        let started = tokio::time::Instant::now();
        handle.close().await;
        assert_eq!(started.elapsed(), CLOSE_WITHIN);
        assert!(!task.is_finished());
    }

    #[tokio::test]
    async fn link_handle_closes_at_once_when_transport_is_not_awaited() {
        // Serial and the simulator: nothing to wait for.
        let (handle, _plumbing) = link_pair();
        tokio::time::timeout(std::time::Duration::from_millis(100), handle.close())
            .await
            .expect("closed at once");
    }

    #[tokio::test]
    async fn link_handle_counts_command_written_when_transport_is_done_with_it() {
        let (handle, mut plumbing) = link_pair();
        let mut written = handle.written();
        handle.send_urgent(HostToBridge::Reset).expect("queued");
        handle.send_bulk(HostToBridge::GetStatus).expect("queued");
        assert_eq!((handle.queued(), handle.written_count(), handle.backlog()), (2, 0, 2));

        assert_eq!(plumbing.commands.recv().await, Some(HostToBridge::Reset));
        plumbing.commands.done(1);
        tokio::time::timeout(Duration::from_millis(100), written.changed())
            .await
            .expect("the waiter wakes");
        assert_eq!((handle.written_count(), handle.backlog()), (1, 1));
    }

    #[tokio::test]
    async fn command_rx_counts_commands_written_when_queue_is_discarded() {
        // A sender waiting on the backlog must see it empty, or it waits forever.
        let (handle, mut plumbing) = link_pair();
        for _ in 0..3 {
            handle.send_urgent(HostToBridge::Reset).expect("queued");
            handle.send_bulk(HostToBridge::GetStatus).expect("queued");
        }
        assert_eq!(plumbing.commands.discard(), 6);
        assert_eq!((handle.written_count(), handle.backlog()), (6, 0));
        assert_eq!(plumbing.commands.try_recv(), None);
    }

    #[tokio::test]
    async fn command_rx_returns_urgent_first_when_try_recv_finds_both() {
        let (handle, mut plumbing) = link_pair();
        handle.send_bulk(HostToBridge::GetStatus).expect("queued");
        handle.send_urgent(HostToBridge::Reset).expect("queued");
        assert_eq!(plumbing.commands.try_recv(), Some(HostToBridge::Reset));
        assert_eq!(plumbing.commands.try_recv(), Some(HostToBridge::GetStatus));
        assert_eq!(plumbing.commands.try_recv(), None);
    }

    #[tokio::test]
    async fn written_pends_when_transport_is_gone() {
        // Safe as a `select!` arm: a closed link must not spin the loop.
        let (handle, plumbing) = link_pair();
        let mut written = handle.written();
        drop(plumbing);
        let woke = tokio::time::timeout(Duration::from_millis(50), written.changed()).await;
        assert!(woke.is_err());
    }

    #[test]
    fn transport_error_keeps_os_words_out_of_its_text_when_open_fails() {
        let gone = std::io::Error::new(std::io::ErrorKind::NotFound, "No such file or directory");
        let error = TransportError::open("/dev/ttyACM0", &gone);
        assert_eq!(
            error.to_string(),
            "could not open /dev/ttyACM0; unplug the device and plug it back in"
        );
        assert_eq!(error.said(), Some("No such file or directory"));
        assert!(std::error::Error::source(&error).is_none());
    }

    #[test]
    fn transport_error_says_another_program_may_hold_port_when_os_says_busy() {
        let busy = std::io::Error::from(std::io::ErrorKind::ResourceBusy);
        let error = TransportError::open("/dev/ttyACM0", &busy);
        assert_eq!(error.to_string(), "could not open /dev/ttyACM0; another program may hold it");
    }

    #[test]
    fn transport_error_names_the_group_when_the_os_refuses_the_port() {
        let error = TransportError::Forbidden { port: "/dev/ttyACM0".into() };
        assert_eq!(
            error.to_string(),
            "could not open /dev/ttyACM0: permission denied. A serial port belongs to the \
             `dialout` group: `sudo usermod -aG dialout $USER`, then log in again"
        );
    }

    #[test]
    fn transport_error_keeps_os_words_apart_when_listing_fails() {
        // `wartui`'s `main` prints a source as `Caused by:`, so the OS's words are no source.
        let error = TransportError::enumerate(&std::io::Error::other("udev is unavailable"));
        assert!(std::error::Error::source(&error).is_none());
        assert_eq!(error.said(), Some("udev is unavailable"));
        assert_eq!(error.to_string(), "could not list this PC's serial ports");
    }

    /// A bridge announcing itself.
    fn bridge() -> BridgeInfo {
        BridgeInfo {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
            fw_version: "0.1.0".to_owned(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            uptime_ms: 800,
            node_board: NodeBoard::Carrier14,
            radio: None,
            image: None,
            version: BRIDGE_VERSION,
            trial: Trial::Settled,
        }
    }

    #[tokio::test]
    async fn link_handle_holds_the_announcement_when_bridge_connects() {
        let (mut handle, plumbing) = link_pair();
        assert_eq!(handle.announced(), None);
        plumbing.events.send(LinkEvent::Connected(bridge())).await.expect("the link reads");
        let fault = BridgeToHost::Error { message: "after".try_into().expect("short") };
        plumbing.events.send(LinkEvent::Message(fault)).await.expect("the link reads");
        handle.recv().await.expect("the announcement");
        handle.recv().await.expect("the fault");
        assert_eq!(handle.announced(), Some(&bridge()), "a message keeps it");
    }

    #[tokio::test]
    async fn link_handle_holds_repeat_core_when_bridge_answers_again() {
        let (mut handle, plumbing) = link_pair();
        plumbing.events.send(LinkEvent::Connected(bridge())).await.expect("the link reads");
        let again = BridgeCore { uptime_ms: 5_000, trial: Trial::OnTrial, ..bridge().core() };
        plumbing.events.send(LinkEvent::Again(again)).await.expect("the link reads");
        let first = handle.recv().await.expect("the announcement");
        assert_eq!(first.ready(), Some((bridge().core(), true)));
        assert_eq!(handle.reached(), Some(&bridge().core()));
        let repeat = handle.recv().await.expect("the repeat");
        assert_eq!(repeat.ready(), Some((again, false)));
        assert_eq!(handle.reached(), Some(&again));
        assert_eq!(handle.announced(), Some(&bridge()), "a repeat keeps the announcement");
    }

    #[tokio::test]
    async fn link_handle_holds_no_announcement_when_link_goes_down() {
        let (mut handle, plumbing) = link_pair();
        plumbing.events.send(LinkEvent::Connected(bridge())).await.expect("the link reads");
        let gone = LinkEvent::Disconnected {
            reason: "the device disconnected".to_owned(),
            cause: DisconnectCause::UsbTookBridge,
        };
        plumbing.events.send(gone).await.expect("the link reads");
        handle.recv().await.expect("the announcement");
        handle.recv().await.expect("the drop");
        assert_eq!(handle.announced(), None);
    }

    #[tokio::test]
    async fn link_handle_holds_no_announcement_when_transport_ended() {
        let (mut handle, plumbing) = link_pair();
        plumbing.events.send(LinkEvent::Connected(bridge())).await.expect("the link reads");
        drop(plumbing);
        handle.recv().await.expect("the announcement");
        assert_eq!(handle.recv().await, None);
        assert_eq!(handle.announced(), None);
    }

    /// A bridge one major past this host's, which answered with a `Ready` whose rest went unread.
    fn other_major() -> BridgeCore {
        let version = Version::new(BRIDGE_VERSION.major + 1, 0, 0);
        BridgeCore {
            version,
            standing: Standing::of(version, BRIDGE_VERSION, false),
            ..bridge().core()
        }
    }

    /// Every command a handle could be asked to send, the frozen three first.
    fn commands() -> (Vec<HostToBridge>, Vec<HostToBridge>) {
        let op = wartui_proto::link::UpdateOp::from_slice(&[6, 1]).expect("an Abort fits");
        let frozen = vec![HostToBridge::Identify, HostToBridge::Reset, HostToBridge::Update(op)];
        let rest = vec![
            HostToBridge::GetStatus,
            HostToBridge::StopScan,
            HostToBridge::StartScan { bluetooth: false },
            HostToBridge::OpenPairing,
        ];
        (frozen, rest)
    }

    #[tokio::test]
    async fn link_handle_refuses_command_when_bridge_is_incompatible() {
        let (handle, plumbing) = link_pair();
        plumbing.compatibility.heard(&other_major());
        for cmd in commands().1 {
            let refused = Err(SendError::Incompatible(other_major()));
            assert_eq!(handle.send_bulk(cmd.clone()), refused, "{cmd:?}");
            assert_eq!(handle.send_urgent(cmd.clone()), refused, "{cmd:?}");
        }
        assert_eq!(handle.queued(), 0, "nothing was queued");
        assert_eq!(handle.incompatible(), Some(other_major()));
    }

    #[tokio::test]
    async fn link_handle_takes_identify_reset_and_update_when_bridge_is_incompatible() {
        let (handle, mut plumbing) = link_pair();
        plumbing.compatibility.heard(&other_major());
        for cmd in commands().0 {
            handle.send_bulk(cmd.clone()).expect("a frozen message is sent");
            assert_eq!(plumbing.commands.recv().await, Some(cmd));
        }
    }

    #[tokio::test]
    async fn link_handle_takes_commands_again_when_bridge_comes_back_compatible() {
        // Over USB the connection holds while an update brings the bridge onto this major.
        let (handle, plumbing) = link_pair();
        plumbing.compatibility.heard(&other_major());
        assert!(handle.send_bulk(HostToBridge::GetStatus).is_err());
        plumbing.compatibility.heard(&bridge().core());
        handle.send_bulk(HostToBridge::GetStatus).expect("sent again");
        assert_eq!(handle.incompatible(), None);
    }

    #[tokio::test]
    async fn link_handle_takes_any_command_when_no_ready_has_arrived() {
        // `wartui reset` sends `Reset` blind, and nothing is known of the bridge yet.
        let (handle, _plumbing) = link_pair();
        let (frozen, rest) = commands();
        for cmd in frozen.into_iter().chain(rest) {
            handle.send_bulk(cmd.clone()).unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
        }
    }

    #[tokio::test]
    async fn link_handle_forgets_announcement_when_bridge_turns_incompatible() {
        let (mut handle, plumbing) = link_pair();
        plumbing.events.send(LinkEvent::Connected(bridge())).await.expect("the link reads");
        let turned = LinkEvent::Incompatible { core: other_major(), fresh: true };
        plumbing.events.send(turned).await.expect("the link reads");
        handle.recv().await.expect("the announcement");
        let event = handle.recv().await.expect("the unread `Ready`");
        assert_eq!(event.ready(), Some((other_major(), true)));
        assert_eq!(handle.announced(), None, "the dead life's announcement is gone");
        assert_eq!(handle.reached(), Some(&other_major()));
    }

    #[tokio::test]
    async fn link_handle_keeps_refusing_when_link_goes_down() {
        // The bridge on the other end is the same until a `Ready` says otherwise.
        let (mut handle, plumbing) = link_pair();
        plumbing.compatibility.heard(&other_major());
        let gone = LinkEvent::Disconnected {
            reason: "the device disconnected".to_owned(),
            cause: DisconnectCause::Other,
        };
        plumbing.events.send(gone).await.expect("the link reads");
        handle.recv().await.expect("the drop");
        assert!(handle.send_bulk(HostToBridge::GetStatus).is_err());
    }

    #[tokio::test]
    async fn link_handle_keeps_incompatible_bridge_until_connected_when_link_drops() {
        let (mut handle, plumbing) = link_pair();
        let gone = || LinkEvent::Disconnected {
            reason: "the device disconnected".to_owned(),
            cause: DisconnectCause::Other,
        };
        let unread = LinkEvent::Incompatible { core: other_major(), fresh: true };
        for event in [unread, gone(), LinkEvent::Connected(bridge()), gone()] {
            plumbing.events.send(event).await.expect("the link reads");
        }
        assert_eq!(handle.heard_incompatible(), None, "nothing read yet");
        handle.recv().await.expect("the unread `Ready`");
        handle.recv().await.expect("the drop");
        assert_eq!(handle.reached(), None);
        assert_eq!(handle.heard_incompatible(), Some(&other_major()), "kept through the drop");
        handle.recv().await.expect("a readable `Ready`");
        assert_eq!(handle.heard_incompatible(), None, "cleared by a readable `Ready`");
        handle.recv().await.expect("the next drop");
        assert_eq!(handle.heard_incompatible(), None);
    }

    #[test]
    fn bridge_core_reads_standing_when_ready_is_read_or_unread() {
        assert_eq!(bridge().core().standing, Standing::Same);
        assert!(bridge().core().compatible());
        let minor = Version::new(BRIDGE_VERSION.major, BRIDGE_VERSION.minor + 1, 0);
        let fewer = BridgeInfo { version: minor, ..bridge() }.core();
        assert!(fewer.compatible(), "{:?}", fewer.standing);
        assert!(!other_major().compatible());
    }

    #[tokio::test]
    async fn link_handle_returns_closed_error_when_sending_after_plumbing_dropped() {
        let (handle, plumbing) = link_pair();
        drop(plumbing);
        assert_eq!(handle.send_urgent(HostToBridge::Reset), Err(SendError::Closed));
    }
}
