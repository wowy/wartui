//! [`UsbHci`], a Bluetooth adapter driven from this process over usbfs.
//!
//! **The kernel's driver must have let go first, and this module never makes it.** [`Adapter::open`]
//! takes the interface with a plain claim, which fails with [`HciError::Held`] while btusb has it.
//! `nusb`'s claim that detaches a driver binds it again whenever the claim drops, at a moment
//! nobody chose, so it is not used. Unbinding is a sysfs write, left to the caller, as is the
//! binding that gives the adapter back. [`Adapter::sysfs_name`] names the device there.
//!
//! **It sets no configuration.** The MT7921U is one USB device with Wi-Fi on another interface,
//! which mt7921u holds, and a new configuration would take that from it.
//!
//! **The firmware is btusb's job.** [`UsbHci::power_on`] switches on a controller btusb has set up
//! once since it was plugged in. One with no firmware does not answer its reset, and that is
//! [`HciError::NotSetUp`].
//!
//! **A read asks for exactly one USB packet.** A transfer ends when its buffer is full or at a
//! short packet, and an HCI packet of an exact multiple of the packet size sends none. In a longer
//! buffer that packet would wait for the next one.
//!
//! **What an earlier owner left unread is not an answer.** `FUNC_CTRL` on and off are answered
//! alike, and one `HCI_Reset` as another, so each is sent only once what was waiting has been read
//! and dropped. A second reset answer would also reach the host stack after its own, and bt-hci
//! fails every other pending command on one.
//!
//! **Reads and writes are cancel-safe**, because a host stack drops and recreates them. The
//! transfers, the packet half read and the packets not yet taken all stay in [`UsbHci`]. A write
//! dropped while its ACL is in flight leaves the transfer queued, and the next write collects it.

use std::future::poll_fn;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use bt_hci_transport::{PacketKind, PacketToController, PacketToHost, ReadHciError, Transport};
use nusb::transfer::{
    Buffer, Bulk, BulkOrInterrupt, ControlIn, ControlOut, ControlType, In, Interrupt, Out,
    Recipient, TransferError,
};
use nusb::{DeviceInfo, Endpoint, ErrorKind, Interface};
use tokio::sync::Mutex;
use tokio::time::{Instant, sleep, timeout};

use crate::device::{interfaces, settle};
use crate::hci::{self, CLASS_BLUETOOTH, Desynchronized, Intake, LayoutError, Packet, Pipe};
use crate::mtk;

/// The IN transfers kept queued on each endpoint, each one USB packet.
const IN_TRANSFERS: usize = 8;

/// The longest a command's control transfer waits.
const COMMAND_WAIT: Duration = Duration::from_secs(5);

/// The longest one poll for a WMT answer waits.
const WMT_READ_WAIT: Duration = Duration::from_millis(200);

/// The longest a WMT command's answer takes.
const WMT_ANSWER_WAIT: Duration = Duration::from_secs(3);

/// The pause after a poll that found no WMT answer.
const WMT_PAUSE: Duration = Duration::from_millis(10);

/// The empty polls in a row that mean no WMT answer is left.
const WMT_EMPTY: u32 = 10;

/// The longest a drain of WMT answers takes: twice what its last empty polls take when each one
/// times out.
const WMT_DRAIN_WAIT: Duration =
    WMT_READ_WAIT.saturating_add(WMT_PAUSE).saturating_mul(2 * WMT_EMPTY);

/// The longest [`UsbHci::power_off`] takes: a drain, the command, its answer and another drain. A
/// drain runs over by the poll it was in.
pub const POWER_OFF_WITHIN: Duration = WMT_DRAIN_WAIT
    .saturating_add(WMT_READ_WAIT)
    .saturating_add(WMT_PAUSE)
    .saturating_mul(2)
    .saturating_add(COMMAND_WAIT)
    .saturating_add(WMT_ANSWER_WAIT);

/// How long what an earlier owner left unread is dropped for. A fixed time, since a controller left
/// scanning never goes quiet.
const LEFTOVER_WAIT: Duration = Duration::from_millis(100);

/// The longest a controller that is set up takes to answer `HCI_Reset`.
const RESET_WAIT: Duration = Duration::from_secs(3);

/// Why a Bluetooth adapter could not be used.
#[derive(Debug, thiserror::Error)]
pub enum HciError {
    /// The OS would not list its USB devices.
    #[error("cannot list USB devices: {0}")]
    List(#[source] nusb::Error),
    /// The OS would not open the device.
    #[error("cannot open the Bluetooth adapter: {0}")]
    Open(#[source] nusb::Error),
    /// The device has no configuration in force.
    #[error("the Bluetooth adapter is not ready: {0}")]
    Configuration(#[source] nusb::ActiveConfigurationError),
    /// The device lacks an interface or an endpoint HCI needs.
    #[error(transparent)]
    Layout(#[from] LayoutError),
    /// The kernel's driver, or another program, holds the interface.
    #[error("the Bluetooth adapter's interface {interface} is in use by the kernel's driver")]
    Held {
        /// The interface.
        interface: u8,
    },
    /// The OS would not give the interface or an endpoint for another reason.
    #[error("cannot take the Bluetooth adapter: {0}")]
    Claim(#[source] nusb::Error),
    /// A USB transfer failed.
    #[error("{what} failed: {source}")]
    Transfer {
        /// What the transfer carried.
        what: &'static str,
        /// The failure.
        source: TransferError,
    },
    /// The controller's ACL stream is out of step.
    #[error(transparent)]
    Desynchronized(#[from] Desynchronized),
    /// A whole packet did not parse as what the host stack reads.
    #[error("cannot read the controller's packet: {0}")]
    Packet(#[from] ReadHciError<std::convert::Infallible>),
    /// The host sent a kind of packet this transport does not carry.
    #[error("{0:?} packets are not carried")]
    Unsupported(PacketKind),
    /// The controller refused to switch its Bluetooth function.
    #[error(transparent)]
    Refused(#[from] mtk::Refused),
    /// The controller answered no WMT command.
    #[error("the controller did not answer WMT operation {op:#04x}")]
    Unanswered {
        /// The operation.
        op: u8,
    },
    /// The controller kept sending WMT answers for seconds, so its queue may not be empty.
    #[error("the controller kept sending WMT answers, and some may be left unread")]
    Undrained,
    /// The controller did not answer `HCI_Reset`: it has no firmware, which the kernel's driver
    /// loads. Give the adapter back to the kernel, then take it again.
    #[error(
        "the Bluetooth adapter is not set up: the kernel's driver must load its firmware first"
    )]
    NotSetUp,
}

impl embedded_io::Error for HciError {
    fn kind(&self) -> embedded_io::ErrorKind {
        use embedded_io::ErrorKind as Kind;
        match self {
            Self::Transfer { source: TransferError::Disconnected, .. } => Kind::NotConnected,
            Self::Desynchronized(_) => Kind::InvalidData,
            Self::Packet(e) => e.kind(),
            Self::Unsupported(_) => Kind::Unsupported,
            Self::Unanswered { .. } | Self::NotSetUp => Kind::TimedOut,
            _ => Kind::Other,
        }
    }
}

/// A USB device with a Bluetooth interface.
pub struct Adapter {
    info: DeviceInfo,
}

impl std::fmt::Debug for Adapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the whole `DeviceInfo`, which prints the serial number.
        f.debug_struct("Adapter")
            .field("vendor_id", &format_args!("{:#06x}", self.vendor_id()))
            .field("product_id", &format_args!("{:#06x}", self.product_id()))
            .field("sysfs_name", &self.sysfs_name())
            .finish_non_exhaustive()
    }
}

/// The USB devices that have a Bluetooth interface.
///
/// # Errors
/// [`HciError::List`].
pub async fn adapters() -> Result<Vec<Adapter>, HciError> {
    let devices = nusb::list_devices().await.map_err(HciError::List)?;
    let bluetooth = |info: &DeviceInfo| {
        info.interfaces().any(|i| (i.class(), i.subclass(), i.protocol()) == CLASS_BLUETOOTH)
    };
    Ok(devices.filter(bluetooth).map(|info| Adapter { info }).collect())
}

impl Adapter {
    /// The USB vendor ID.
    #[must_use]
    pub fn vendor_id(&self) -> u16 {
        self.info.vendor_id()
    }

    /// The USB product ID.
    #[must_use]
    pub fn product_id(&self) -> u16 {
        self.info.product_id()
    }

    /// The device's name under `/sys/bus/usb/devices`, such as `1-1.2`. Its interface 0, the name
    /// a driver is unbound by, is that and `:1.0` in configuration 1.
    #[must_use]
    pub fn sysfs_name(&self) -> String {
        self.info.sysfs_path().file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// Take the adapter. Its controller is as the last owner left it: call
    /// [`UsbHci::power_on`] before handing the transport to a host stack.
    ///
    /// # Errors
    /// [`HciError::Held`] while the kernel's driver has the interface, [`HciError::Layout`] for a
    /// device without HCI's endpoints, and [`HciError::Open`], [`HciError::Configuration`] or
    /// [`HciError::Claim`] when the OS refuses.
    pub async fn open(&self) -> Result<UsbHci, HciError> {
        let device = self.info.open().await.map_err(HciError::Open)?;
        let layout = {
            let configuration = device.active_configuration().map_err(HciError::Configuration)?;
            hci::choose(self.vendor_id(), &interfaces(&configuration))?
        };
        // A plain claim, never one that detaches the kernel's driver (`//!`).
        let interface =
            device.claim_interface(layout.interface).await.map_err(|e| match e.kind() {
                ErrorKind::Busy => HciError::Held { interface: layout.interface },
                _ => HciError::Claim(e),
            })?;
        let inlet = Inlet {
            events: InPipe::new(
                interface.endpoint(layout.events).map_err(HciError::Claim)?,
                "reading the controller's events",
            ),
            acl: InPipe::new(
                interface.endpoint(layout.acl_in).map_err(HciError::Claim)?,
                "reading the controller's data",
            ),
            intake: Intake::new(),
        };
        let outlet = Outlet(interface.endpoint(layout.acl_out).map_err(HciError::Claim)?);
        tracing::info!(adapter = ?self, ?layout, "Bluetooth adapter taken");
        Ok(UsbHci {
            inlet: Mutex::new(inlet),
            outlet: Mutex::new(outlet),
            interface,
            mediatek: self.vendor_id() == hci::VENDOR_MEDIATEK,
        })
    }
}

/// A Bluetooth adapter's HCI over USB, as a [`Transport`].
///
/// **The first command must be `HCI_Reset`.** [`Transport::read`] yields nothing until it is
/// answered, so what a dead process's connection left behind never reaches the host stack
/// ([`hci::Intake`]). TrouBLE's first command is `HCI_Reset`.
///
/// **A failed transfer or a stream out of step ends the stream until the next reset.** The read
/// returns the error, and later reads yield nothing until another `HCI_Reset` is answered.
///
/// One read and one write proceed at a time; others wait their turn. Dropping it releases the
/// interface, with the controller left as it is: call [`UsbHci::power_off`] first to give the
/// adapter back to the kernel.
pub struct UsbHci {
    // The endpoints go before the interface they stand on.
    inlet: Mutex<Inlet>,
    outlet: Mutex<Outlet>,
    interface: Interface,
    mediatek: bool,
}

impl std::fmt::Debug for UsbHci {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsbHci")
            .field("interface", &self.interface)
            .field("mediatek", &self.mediatek)
            .finish_non_exhaustive()
    }
}

impl UsbHci {
    /// Bring the controller from the state a host left it in to one a new host can reset: switch a
    /// MediaTek controller's Bluetooth function on, then reset the controller, whatever its vendor.
    /// A halted endpoint is not recovered. Everything read meanwhile is dropped, and reads still
    /// wait for the caller's own reset afterward.
    ///
    /// # Errors
    /// [`HciError::NotSetUp`] when the reset goes unanswered, [`HciError::Refused`],
    /// [`HciError::Unanswered`] or [`HciError::Undrained`] when the switch fails, and
    /// [`HciError::Transfer`].
    pub async fn power_on(&mut self) -> Result<(), HciError> {
        if self.mediatek {
            self.func_ctrl(true).await?;
        }
        let inlet = self.inlet.get_mut();
        inlet.intake.close();
        if let Ok(failure) = timeout(LEFTOVER_WAIT, poll_fn(|cx| inlet.poll_discard(cx))).await {
            return Err(failure);
        }
        command(&self.interface, &hci::RESET).await?;
        // The gate makes the first packet the reset's answer.
        let answer = timeout(RESET_WAIT, poll_fn(|cx| inlet.poll_packet(cx))).await;
        inlet.intake.close();
        tracing::debug!(dropped = inlet.intake.dropped(), "Bluetooth controller reset");
        match answer {
            Ok(packet) => packet.map(drop),
            Err(_) => Err(HciError::NotSetUp),
        }
    }

    /// Switch a MediaTek controller's Bluetooth function off, and leave no WMT answer queued.
    /// It does nothing for another vendor's.
    ///
    /// **The emptied queue is the point.** btusb takes the first answer it reads as its own, so one
    /// left behind fails its setup ("Wrong op received 6 expected 1") and leaves the adapter down.
    /// Call this before binding the kernel's driver again.
    ///
    /// # Errors
    /// [`HciError::Undrained`], with the adapter not ready to give back, [`HciError::Refused`],
    /// [`HciError::Unanswered`] or [`HciError::Transfer`], within [`POWER_OFF_WITHIN`].
    pub async fn power_off(&self) -> Result<(), HciError> {
        if self.mediatek { self.func_ctrl(false).await } else { Ok(()) }
    }

    /// Drain what an earlier command left, send `FUNC_CTRL` and wait for its answer, then drain
    /// what else is queued, whatever the answer was.
    async fn func_ctrl(&self, on: bool) -> Result<(), HciError> {
        let op = mtk::OP_FUNC_CTRL;
        self.drain_wmt().await?;
        command(&self.interface, &mtk::func_ctrl(on)).await?;
        let answer = timeout(WMT_ANSWER_WAIT, async {
            loop {
                let read = self.read_wmt().await?;
                if let Some(answer) = mtk::answer_to(op, &read) {
                    return answer.map_err(HciError::from);
                }
                if read.is_empty() {
                    sleep(WMT_PAUSE).await;
                }
            }
        })
        .await
        .unwrap_or(Err(HciError::Unanswered { op }));
        let drained = self.drain_wmt().await;
        tracing::debug!(on, ?answer, "Bluetooth function switched");
        answer.and(drained)
    }

    /// Read and drop WMT answers until none is left, which [`WMT_EMPTY`] empty polls in a row
    /// mean. [`HciError::Undrained`] when that takes longer than [`WMT_DRAIN_WAIT`].
    async fn drain_wmt(&self) -> Result<(), HciError> {
        let until = Instant::now() + WMT_DRAIN_WAIT;
        let mut empty = 0;
        while empty < WMT_EMPTY {
            if Instant::now() >= until {
                return Err(HciError::Undrained);
            }
            let read = self.read_wmt().await?;
            if read.is_empty() {
                empty += 1;
                sleep(WMT_PAUSE).await;
            } else {
                tracing::debug!(answer = format_args!("{read:02x?}"), "stale WMT answer dropped");
                empty = 0;
            }
        }
        Ok(())
    }

    /// One poll for WMT answers, empty when there is none yet.
    async fn read_wmt(&self) -> Result<Vec<u8>, HciError> {
        let request = ControlIn {
            control_type: ControlType::Vendor,
            recipient: Recipient::Device,
            request: 1,
            value: 48,
            index: 0,
            length: 64,
        };
        match self.interface.control_in(request, WMT_READ_WAIT).await {
            Ok(read) => Ok(read),
            // The poll timed out.
            Err(TransferError::Cancelled) => Ok(Vec::new()),
            Err(source) => Err(HciError::Transfer { what: "reading a WMT answer", source }),
        }
    }
}

impl embedded_io::ErrorType for UsbHci {
    type Error = HciError;
}

impl Transport for UsbHci {
    async fn read<'a, P: PacketToHost<'a>>(&self, rx: &'a mut [u8]) -> Result<P, HciError> {
        let packet = {
            let mut inlet = self.inlet.lock().await;
            poll_fn(|cx| inlet.poll_packet(cx)).await?
        };
        // No await from here on, so a packet taken is a packet returned.
        let kind = match packet.pipe {
            Pipe::Event => PacketKind::Event,
            Pipe::Acl => PacketKind::AclData,
        };
        Ok(P::read_hci(kind, &mut packet.bytes.as_slice(), rx)?)
    }

    async fn write<P: PacketToController>(&self, tx: &P) -> Result<(), HciError> {
        let mut bytes = Vec::with_capacity(tx.size());
        let Ok(()) = tx.write_hci(&mut bytes);
        match P::KIND {
            PacketKind::Cmd => command(&self.interface, &bytes).await,
            PacketKind::AclData => self.outlet.lock().await.send(bytes).await,
            kind => Err(HciError::Unsupported(kind)),
        }
    }
}

/// Send a whole HCI command packet, as a class request on the control endpoint.
async fn command(interface: &Interface, packet: &[u8]) -> Result<(), HciError> {
    let request = ControlOut {
        control_type: ControlType::Class,
        recipient: Recipient::Device,
        request: 0,
        value: 0,
        index: 0,
        data: packet,
    };
    interface
        .control_out(request, COMMAND_WAIT)
        .await
        .map_err(|source| HciError::Transfer { what: "sending a command", source })
}

/// The controller's two IN endpoints and what is made of their transfers.
struct Inlet {
    events: InPipe<Interrupt>,
    acl: InPipe<Bulk>,
    intake: Intake,
}

impl Inlet {
    /// The next packet. An error closes the gate: the stream ends until the next reset.
    fn poll_packet(&mut self, cx: &mut Context<'_>) -> Poll<Result<Packet, HciError>> {
        let packet = self.poll_stream(cx);
        if let Poll::Ready(Err(_)) = packet {
            self.intake.close();
        }
        packet
    }

    /// The next packet, with ACL polled only when no event is waiting, so a connection's own event
    /// comes before its data.
    fn poll_stream(&mut self, cx: &mut Context<'_>) -> Poll<Result<Packet, HciError>> {
        loop {
            if let Poll::Ready(event) = self.events.poll_transfer(cx)? {
                if self.intake.takes_acl_first(&event) {
                    while let Poll::Ready(data) = self.acl.poll_transfer(cx)? {
                        self.intake.feed(Pipe::Acl, &data)?;
                    }
                }
                self.intake.feed(Pipe::Event, &event)?;
                continue;
            }
            if let Some(packet) = self.intake.next_packet() {
                return Poll::Ready(Ok(packet));
            }
            let data = ready!(self.acl.poll_transfer(cx)?);
            self.intake.feed(Pipe::Acl, &data)?;
        }
    }

    /// Read and drop what arrives on both endpoints, until one fails.
    fn poll_discard(&mut self, cx: &mut Context<'_>) -> Poll<HciError> {
        loop {
            let polled = [self.events.poll_transfer(cx), self.acl.poll_transfer(cx)];
            if polled.iter().all(Poll::is_pending) {
                return Poll::Pending;
            }
            for transfer in polled {
                if let Poll::Ready(Err(failure)) = transfer {
                    return Poll::Ready(failure);
                }
            }
        }
    }
}

/// An IN endpoint with [`IN_TRANSFERS`] always queued.
struct InPipe<T: BulkOrInterrupt> {
    endpoint: Endpoint<T, In>,
    /// What a transfer carries, for an error.
    what: &'static str,
}

impl<T: BulkOrInterrupt> InPipe<T> {
    fn new(mut endpoint: Endpoint<T, In>, what: &'static str) -> Self {
        for _ in 0..IN_TRANSFERS {
            // Exactly one USB packet (`//!`).
            endpoint.submit(Buffer::new(endpoint.max_packet_size()));
        }
        Self { endpoint, what }
    }

    /// The next completed transfer's bytes, its buffer queued again.
    fn poll_transfer(&mut self, cx: &mut Context<'_>) -> Poll<Result<Vec<u8>, HciError>> {
        let done = ready!(self.endpoint.poll_next_complete(cx));
        let read = done.status.map(|()| done.buffer.to_vec());
        self.endpoint.submit(done.buffer);
        Poll::Ready(read.map_err(|source| HciError::Transfer { what: self.what, source }))
    }
}

impl<T: BulkOrInterrupt> Drop for InPipe<T> {
    fn drop(&mut self) {
        settle(&mut self.endpoint, Duration::ZERO);
    }
}

/// The endpoint that carries ACL to the controller.
struct Outlet(Endpoint<Bulk, Out>);

impl Outlet {
    /// Send one packet as one transfer, and wait for it to complete. A packet of an exact multiple
    /// of the USB packet size is not followed by an empty one, as btusb sends none.
    async fn send(&mut self, packet: Vec<u8>) -> Result<(), HciError> {
        // What a dropped write left in flight.
        while self.0.pending() > 0 {
            self.complete().await?;
        }
        self.0.submit(packet.into());
        self.complete().await
    }

    async fn complete(&mut self) -> Result<(), HciError> {
        self.0
            .next_complete()
            .await
            .status
            .map_err(|source| HciError::Transfer { what: "sending data", source })
    }
}

impl Drop for Outlet {
    fn drop(&mut self) {
        settle(&mut self.0, Duration::ZERO);
    }
}
