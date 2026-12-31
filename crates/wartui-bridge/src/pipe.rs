//! The byte pipes under the link drivers.
//!
//! A link driver is the protocol: which ports or bridges it opens, what it writes into them, how
//! long it waits and when it gives up ([`serial`](crate::serial), [`ble`](crate::ble)). An adapter
//! is the OS: how a port is listed, opened and read, or how a radio scans, connects and
//! subscribes. The two meet here, so each driver is the same code whatever is under it, and is
//! tested against a fake rather than a board. `wartui-desktop` holds the desktop's adapters, built
//! on the `serialport` and `btleplug` crates: `SerialPorts` and `BleRadio`. `wartui-usb` holds a
//! [`Ports`] over a USB descriptor, for a host with no serial ports: `FdPorts`. `wartui-central`
//! holds a [`Radio`] on a Bluetooth stack of wartui's own, for a host whose OS cannot carry the
//! link: `CentralRadio`.
//!
//! **What a [`Ports`] adapter owes the driver**, which relies on each point:
//!
//! - [`Ports::open`] opens at [`HOST_BAUD`] with no flow control, and **never sets DTR or RTS**.
//!   Moving one modem line without the other resets a P4 board, and a node's USB Serial/JTAG
//!   reads it the same way ([`ports`](crate::ports) has why). A refusal for permission is
//!   [`TransportError::Forbidden`], so the operator is told about `dialout` rather than that no
//!   bridge was found; any other is [`TransportError::open`], which reads a busy port from the
//!   error's kind and keeps the OS's words for the log.
//! - A read or a write returns within about [`READ_TIMEOUT`], failing with
//!   [`ErrorKind::TimedOut`] when nothing moved. An adapter over a tty keeps to this even when
//!   another process reading the same tty takes the bytes the OS reported, so it reads without
//!   blocking. The driver's threads poll a stop flag between calls, so a call that blocks longer
//!   delays the end of a connection by as much.
//! - A port that is gone fails its reads and writes with an error. A read returning `Ok(0)`
//!   means nothing arrived, and the driver reads again at once, so an adapter must not report an
//!   unplugged device as end-of-file.
//! - [`Ports::list`] and [`Ports::open`] block. The driver calls both from its async task (only
//!   a probe moves the open to a blocking thread), so each must return promptly, as a tty open
//!   does.
//! - The three [`SerialParts`] are handles on one port. The port closes once all three are
//!   dropped, and [`Abort::clear_output`] on one releases a write blocked on another.
//!
//! **What a [`Radio`] adapter owes the driver**, which relies on each point:
//!
//! - A [`Sighting`] is only of a device carrying the id (`wartui_proto::ble::ID_UUID`). `live`
//!   means heard advertising in this scan, not a replay of the OS's listing. `peer` is stable
//!   across scans and process runs, since [`BridgeMemory`](crate::remember::BridgeMemory) keeps it.
//! - Any call may pend. The driver times each, since a CoreBluetooth connect to a bridge that
//!   dropped this host's bond never completes, and drops a future it gave up on.
//!   [`Radio::abandon`] then cancels the pending connect, and a [`Connection`] whose call was
//!   dropped still takes [`Connection::close`].
//! - The notifications stream is opened before the subscription is asked for, so nothing sent on
//!   its answer is missed. A notification ready beside a drop is yielded first.
//!   [`Incoming::Dropped`] comes at most once, with kind [`RadioErrorKind::Disconnected`] for the
//!   peer's own drop.
//! - The driver does not read that stream while a write waits for its answer or while the engine's
//!   queue is full. An adapter holds what arrives meanwhile, in order. One that cannot hold it
//!   ends the stream with an [`Incoming::Dropped`], never with a silent gap, which would cut a
//!   frame. An [`Inbox`] does both, bounded at [`QUEUE`] (`inbox.rs`).
//! - [`RadioErrorKind::NotBonded`] is the peer's ATT Insufficient Authentication or Encryption
//!   answer to a subscription or a write request.
//! - [`RadioErrorKind::PoweredOff`], [`RadioErrorKind::Unauthorized`],
//!   [`RadioErrorKind::LocationRefused`], [`RadioErrorKind::LocationOff`] and
//!   [`RadioErrorKind::PeerForgotBond`] are for an adapter whose stack names them, from any call.
//!   The driver reports each as its own cause, so a front end asks the operator for the remedy
//!   (Bluetooth on, the app's permission, precise location allowed or location on, the bond
//!   forgotten in the OS's settings, or the device paired again where wartui holds the bonds
//!   itself). An OS that gives a Bluetooth scan no results without the host's location, as
//!   Android does, says nothing of it: the scan starts and hears nothing. So an adapter over one
//!   checks before it scans, and fails [`Radio::scan`] as one of the two, with no scan started. It
//!   fails neither [`Radio::connect`] nor [`Radio::known`] so, which need no location.
//!   [`RadioErrorKind::NoBond`], [`RadioErrorKind::PairingFailed`] and
//!   [`RadioErrorKind::PairingNotAccepted`] are the next points'. Any other failure is
//!   [`RadioErrorKind::Other`]: btleplug names none of these eight, so the desktop's adapter never
//!   reports them.
//! - An adapter whose OS pairs on connect, and that can tell whether it holds a bond for `peer`,
//!   fails a [`Radio::connect`] with `may_pair` false to a peer it holds no bond for as
//!   [`RadioErrorKind::NoBond`], before any connection or pairing starts. The driver ends the run
//!   there rather than show a pairing request nobody asked for. An adapter that cannot tell
//!   connects as asked, as btleplug cannot on macOS.
//! - An adapter whose OS sets a device up in a picker of its own, as iOS's accessory picker does,
//!   pairs there and never on a connect, and an app's scan hears only the devices set up. The front
//!   end shows the picker in place of a survey (`wartui_mobile::picker`). So the adapter:
//!   - reports [`RadioTraits::pairs_on_connect`] false. With true, a slow subscription tells the
//!     operator to accept a pairing request that never shows;
//!   - fails [`Radio::recall`] of a key that is not set up as [`RadioErrorKind::NoBond`], as one is
//!     that the operator forgot in the OS's settings. The driver ends the run there. With `None`
//!     it scans, which cannot hear that device, and says it is not answering;
//!   - fails [`Radio::connect`] to a device not set up as [`RadioErrorKind::NoBond`], whatever
//!     `may_pair` is, before connecting;
//!   - lists the devices set up from [`Radio::known`], each with its id. The OS's listing carries
//!     no service data, so the adapter keeps each id itself from when the device was picked;
//!   - reports [`RadioErrorKind::PeerForgotBond`] only when a link that drops right after it
//!     connects, before discovery answers, does so again. A stack that does not name a device's
//!     lost bond may show it so, and range ends one link that way too.
//! - An adapter whose OS pairs on connect, and that reports the bond's state, fails the call a
//!   failed pairing ended (the connect, the discovery, the subscription, a write, or the stream's
//!   [`Incoming::Dropped`]) as [`RadioErrorKind::PairingFailed`]. The driver reports it as a
//!   device that may have refused this host, since a link lost to range mid-pairing ends the same
//!   way. An OS may never say that it began pairing, so the adapter also reads a pairing from
//!   where its OS pairs: Android's as the host subscribes. An adapter that cannot tell reports
//!   the end as any other.
//! - An OS may leave the link up, and the subscription unanswered, once the operator declines its
//!   pairing request, as Android does. An adapter whose OS says the pairing ended with no bond made
//!   then fails the waiting subscription as [`RadioErrorKind::PairingNotAccepted`], and the driver
//!   ends the run. A link that ends instead stays [`RadioErrorKind::PairingFailed`]. An OS that
//!   reports the two apart may promise no order, so the adapter waits briefly for the link's end
//!   first. The driver itself tells a request nobody answered, from how long the subscription
//!   waited ([`ble`](crate::ble) § "Waiting on the OS's pairing").
//! - A radio that holds scan starts to a budget of its own, as a phone's does, holds them in
//!   [`Radio::scan_slot`], which the driver awaits before it times [`Radio::scan`].
//! - [`Connection::close`] does not disconnect a link that already dropped.
//! - [`Connection::mtu`] is the ATT MTU, so an OS that reports a maximum write length adds the
//!   3-byte ATT header.
//!
//! [`HOST_BAUD`]: wartui_proto::link::HOST_BAUD
//! [`ErrorKind::TimedOut`]: std::io::ErrorKind::TimedOut

use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;

use crate::TransportError;
use crate::ports::PortCandidate;

mod inbox;

pub use inbox::{Inbox, QUEUE, inbox};

/// The longest a read or a write on a [`SerialPipe`] blocks before failing with `TimedOut`.
///
/// Long enough not to spin, short enough that shutdown feels immediate.
pub const READ_TIMEOUT: Duration = Duration::from_millis(50);

/// The host's serial ports: what is attached, and a way to open one for the host link.
pub trait Ports: std::fmt::Debug + Send + Sync {
    /// Every USB serial port attached, named by the most stable path the OS offers.
    ///
    /// # Errors
    /// [`TransportError::Enumerate`] if the ports cannot be listed.
    fn list(&self) -> Result<Vec<PortCandidate>, TransportError>;

    /// Open `candidate.path` for the host link.
    ///
    /// # Errors
    /// [`TransportError::Forbidden`] if the OS refused it for permission, else
    /// [`TransportError::Open`].
    fn open(&self, candidate: &PortCandidate) -> Result<Box<dyn SerialPipe>, TransportError>;
}

/// One open port, read and written as bytes.
pub trait SerialPipe: std::io::Read + std::io::Write + Send {
    /// The port as three handles: one to read, one to write, and one to abort a write.
    ///
    /// # Errors
    /// The OS's reason a handle could not be made.
    fn split(self: Box<Self>) -> std::io::Result<SerialParts>;
}

/// The handles [`SerialPipe::split`] makes, all on one port.
pub struct SerialParts {
    /// The reader thread's handle.
    pub reader: Box<dyn std::io::Read + Send>,
    /// The writer thread's handle.
    pub writer: Box<dyn std::io::Write + Send>,
    /// The handle that ends a connection.
    pub abort: Box<dyn Abort>,
}

/// What ends a connection's writes.
pub trait Abort: Send {
    /// Empty the port's output queue, which releases a write blocked in it.
    fn clear_output(&mut self);
}

/// What the driver needs to know of the OS under a [`Radio`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadioTraits {
    /// Whether the OS pairs on the first connection, behind a dialog of its own, as Android and
    /// macOS do. BlueZ pairs beforehand, and iOS in its accessory picker.
    pub pairs_on_connect: bool,
    /// Whether the OS is macOS, whose dialog and settings the driver's notices name.
    pub macos: bool,
}

/// A radio call that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadioError {
    /// What the driver acts on.
    pub kind: RadioErrorKind,
    /// The stack's words, for the log: the driver words what the operator reads by `kind` and
    /// the call that failed (`crate::reasons`).
    pub text: String,
}

impl RadioError {
    /// A failure of `kind`, in the words `text`.
    #[must_use]
    pub fn new(kind: RadioErrorKind, text: impl Into<String>) -> Self {
        Self { kind, text: text.into() }
    }
}

impl std::fmt::Display for RadioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for RadioError {}

/// What kind of failure a [`RadioError`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioErrorKind {
    /// The OS has no Bluetooth adapter to use.
    NoAdapter,
    /// The peer's ATT refusal of a link not encrypted with a bond it holds.
    NotBonded,
    /// The peer's link dropped.
    Disconnected,
    /// The peer offers no wartui link service.
    NoService,
    /// The OS's Bluetooth is turned off.
    PoweredOff,
    /// The OS does not let this app use Bluetooth.
    Unauthorized,
    /// The OS does not let this app have the host's precise location, without which its Bluetooth
    /// scans hear nothing.
    LocationRefused,
    /// The host's location services are off, without which its Bluetooth scans hear nothing.
    LocationOff,
    /// This host holds a bond for the peer, and the peer answers that it holds none
    /// (CoreBluetooth's "peer removed pairing information"). The remedy is the operator's: the
    /// bond forgotten in the OS's settings, or a new pairing where wartui holds the bonds itself.
    PeerForgotBond,
    /// The OS holds no bond for the peer, and the connect was not allowed to pair.
    NoBond,
    /// The OS began pairing with a peer it held no bond for, and the link ended or a request
    /// failed with no bond made. The peer may have refused the pairing, as the C6 does outside its
    /// pairing window; a link lost to range mid-pairing ends the same way.
    PairingFailed,
    /// The OS's pairing with the peer ended with no bond made, on a link that stayed up: the
    /// operator declined the OS's pairing request.
    PairingNotAccepted,
    /// Anything else, in the stack's words.
    Other,
}

impl RadioErrorKind {
    /// Whether a scan failed for want of the host's location. The OS started no scan then, and a
    /// connect to a peer it knows, or its listing, needs none.
    #[must_use]
    pub const fn wants_location(self) -> bool {
        matches!(self, Self::LocationRefused | Self::LocationOff)
    }
}

/// A bridge heard or listed: a device carrying the id (`wartui_proto::ble::ID_UUID`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sighting {
    /// The key the OS knows it by, which [`BridgeMemory`](crate::remember::BridgeMemory) stores.
    pub peer: String,
    /// The last two octets its id carries.
    pub octets: [u8; 2],
    /// The name it advertises, when the OS heard one: a label, never matched.
    pub name: Option<String>,
    /// Heard advertising now, rather than only listed.
    pub live: bool,
}

/// A peer the OS knows without a scan ([`Radio::recall`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recalled {
    /// The key the OS knows it by.
    pub peer: String,
    /// The last two octets its id carries, when the OS has them.
    pub octets: Option<[u8; 2]>,
}

/// A link [`Radio::connect`] holds.
pub struct Connected {
    /// The link.
    pub connection: Box<dyn Connection>,
    /// Whether this call made the link, rather than finding one the OS already held.
    pub made: bool,
}

impl std::fmt::Debug for Connected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connected").field("made", &self.made).finish_non_exhaustive()
    }
}

/// What a subscription to Up carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// One notification's value.
    Notified(Vec<u8>),
    /// The link dropped.
    Dropped(RadioError),
}

/// The host's Bluetooth radio: what it hears, and a way to connect to a bridge.
pub trait Radio: std::fmt::Debug + Send + Sync {
    /// What the driver needs to know of the OS under it.
    fn traits(&self) -> RadioTraits;

    /// The peer the OS knows by `key` without a scan, if it lists one.
    fn recall<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>>;

    /// Start an unfiltered scan. The stream yields each bridge as it is heard, again when what is
    /// known of it changes, and ends only if the adapter stops reporting.
    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>>;

    /// Resolves once a [`Self::scan`] may start without being held by a budget the radio keeps.
    /// The driver awaits it before it times the start, so a hold never reads as a radio that did
    /// not start. A radio with no budget is ready at once.
    fn scan_slot(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::ready(()))
    }

    /// Stop the scan.
    fn stop_scan(&self) -> BoxFuture<'_, ()>;

    /// The bridges the OS lists now, heard by this scan or not.
    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>>;

    /// Connect to `peer`, a key a [`Sighting`] or [`Recalled`] gave. Unless `may_pair`, an OS that
    /// pairs on connect does not pair: a peer it holds no bond for fails as
    /// [`RadioErrorKind::NoBond`].
    fn connect<'a>(
        &'a self,
        peer: &'a str,
        may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>>;

    /// Cancel a connect to `peer` that has not completed.
    fn abandon<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, ()>;
}

/// One link to a bridge.
pub trait Connection: Send + Sync {
    /// Find the link service's Up and Down. [`RadioErrorKind::NoService`] when the peer offers
    /// none.
    fn discover(&mut self) -> BoxFuture<'_, Result<(), RadioError>>;

    /// Subscribe to Up. The stream carries Up's notifications and the link's drop.
    fn subscribe(&mut self) -> BoxFuture<'_, Result<BoxStream<'static, Incoming>, RadioError>>;

    /// The ATT MTU, 23 when the OS does not say.
    fn mtu(&self) -> u16;

    /// Write `bytes` to Down.
    fn write<'a>(
        &'a mut self,
        bytes: &'a [u8],
        kind: WriteKind,
    ) -> BoxFuture<'a, Result<(), RadioError>>;

    /// Whether the OS still holds the link.
    fn is_connected(&self) -> BoxFuture<'_, bool>;

    /// Let the peer go: unsubscribe from Up when `unsubscribe`, then disconnect a link that is
    /// still up.
    fn close(self: Box<Self>, unsubscribe: bool) -> BoxFuture<'static, ()>;
}

/// How a write to Down goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteKind {
    /// A write without response: the central waits on nothing.
    Command,
    /// A write request, which the C6 answers once it has forwarded it.
    Request,
}
