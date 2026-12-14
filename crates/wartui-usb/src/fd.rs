//! [`FdPorts`] on `nusb`, and [`adopt`], which takes the descriptor it is built from.
//!
//! **A number is adopted only once it names a usbfs node.** Adopting gives the descriptor an
//! owner that closes it, and a phone app's process holds many descriptors of its own, such as the
//! runtime's. A wrong number adopted, then refused by `nusb`, would close one of those under its
//! real owner, so [`adopt`] refuses anything that is not a character device of major
//! [`USB_DEVICE_MAJOR`] first. An OS that withholds the attributes is taken on trust: the check
//! catches a wrong number and is no security boundary. The one `unsafe` is in `adopt_vetted`, past
//! that check.
//!
//! **Everything an open claims is released when its three handles are dropped, and not after.**
//! Each handle holds a share of the claim, and its endpoint goes before its share. A transfer
//! still pending when an endpoint drops keeps the interface claimed until the OS returns it, so
//! a handle first waits a moment for its transfers, then cancels the rest and waits for them
//! back ([`settle`]). Without that, the next open's claim, which the kernel grants twice on one
//! descriptor, would be released under it.
//!
//! **One open at a time.** The kernel grants a second claim of an interface on the same
//! descriptor without complaint, so [`FdPorts`] counts its own ([`Turn`]). A link opened again at
//! once arrives while the last one's threads still hold their handles, so an open waits up to
//! [`HANDLES_CLOSE_WITHIN`] for them, and is [`TransportError::Open`] past that. The driver opens
//! again later. The wait blocks the caller, one of the runtime's workers, as the rest of an open
//! does. The last link ends on the other worker (`wartui-ffi`'s `runtime.rs`) and drops its
//! handles on threads of their own, and `UsbPorts::open` holds no lock across the wait.
//!
//! **A device that names a serial number is offered with it or not at all.** A link finds its
//! device again by that number (`wartui_bridge::serial`), so a replug offered without it would
//! leave a running capture down for good. A read that fails is tried again ([`serial_number`]),
//! and then [`FdPorts::new`] fails, which the phone can say. A device that names none is offered
//! without one.
//!
//! **Transfer sizes.** A read queues [`READ_TRANSFERS`] transfers of [`READ_TRANSFER`] bytes,
//! each a multiple of any bulk packet size, as `nusb` requires of an IN transfer. A transfer
//! ends at a short packet, so a quiet link costs no latency, and the queue holds about 160 ms of
//! a 4 Mbaud stream while the reader thread is busy. A write takes the frame it is given, up to
//! [`WRITE_TRANSFER`] bytes, and submits it at once: the driver never flushes, so nothing may
//! wait in a buffer for more.

use std::io::{self, Read, Write};
use std::num::NonZeroU8;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use nusb::descriptors::language_id::US_ENGLISH;
use nusb::io::{EndpointRead, EndpointWrite};
use nusb::transfer::{Bulk, ControlOut, ControlType, In, Out, Recipient};
use nusb::{Device, GetDescriptorError, Interface, MaybeFuture};
use wartui_bridge::TransportError;
use wartui_bridge::pipe::{Abort, Ports, READ_TIMEOUT, SerialParts, SerialPipe};
use wartui_bridge::ports::PortCandidate;
use wartui_proto::link::HOST_BAUD;

use crate::device::{self, CANCEL_WITHIN, settle};
use crate::turn::{Taken, Turn};
use crate::{
    Layout, LayoutError, SET_LINE_CODING, USB_DEVICE_MAJOR, candidate, choose, device_major,
    line_coding, open_failure,
};

/// The bytes one IN transfer asks for.
const READ_TRANSFER: usize = 16 * 1024;

/// The IN transfers kept queued.
const READ_TRANSFERS: usize = 4;

/// The most one write takes, more than a link frame.
const WRITE_TRANSFER: usize = 4 * 1024;

/// The OUT transfers in flight before a write waits for one.
const WRITE_TRANSFERS: usize = 4;

/// The longest one string descriptor read waits. A failed one leaves the product or manufacturer
/// out, and is tried again for the serial number ([`serial_number`]).
const STRING_WAIT: Duration = Duration::from_millis(250);

/// How many times a serial number is read before its device is refused.
const SERIAL_TRIES: u32 = 3;

/// The longest `SET_LINE_CODING` waits.
const CONTROL_WAIT: Duration = Duration::from_secs(1);

/// The longest a closing writer waits for its submitted frames to go out, as a tty's close does,
/// before it cancels them.
const CLOSE_DRAIN: Duration = Duration::from_millis(500);

/// The longest an open waits for the last one's handles to drop: a read or a write to return,
/// the writer's drain, each endpoint's cancelled transfers, and a margin for the release.
const HANDLES_CLOSE_WITHIN: Duration = READ_TIMEOUT
    .saturating_add(CLOSE_DRAIN)
    .saturating_add(CANCEL_WITHIN.saturating_mul(2))
    .saturating_add(Duration::from_millis(250));

/// Take ownership of descriptor `raw`, a usbfs node this process was handed open.
///
/// The caller is `wartui-ffi`'s `UsbPorts::attach`, whose docs ask the same of the phone: `raw`
/// names a descriptor Android's `UsbManager` opened, which the phone app detached from its own
/// owner and passed on for this purpose. Nothing else in the process owns or will close it, and it
/// is adopted once. A number refused here is left open, and is still the phone's to close.
///
/// # Errors
/// [`io::ErrorKind::InvalidInput`] for a negative number, for 0, 1 or 2, which are the process's
/// standard input, output and error, and for a descriptor that is not a USB device node: not a
/// character device, or one whose major is not [`USB_DEVICE_MAJOR`]. [`io::ErrorKind::NotFound`]
/// for a number no descriptor of this process has. Any other error reading what the descriptor is.
pub fn adopt(raw: RawFd) -> io::Result<OwnedFd> {
    if raw < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("descriptor {raw} is negative, and no descriptor is"),
        ));
    }
    if raw <= 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "descriptor {raw} is the process's standard input, output or error, never a USB \
                 device's"
            ),
        ));
    }
    usb_node(raw)?;
    Ok(adopt_vetted(raw))
}

/// Refuse `raw` unless it is open and names a usbfs node, so a wrong or a stale number is an error
/// that closes nothing.
fn usb_node(raw: RawFd) -> io::Result<()> {
    let not_usb = |why: String| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("descriptor {raw} is not a USB device: {why}"),
        )
    };
    // `metadata` follows the link to the open file and stats that.
    let metadata = match std::fs::metadata(format!("/proc/self/fd/{raw}")) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no descriptor {raw} is open"),
            ));
        }
        // The check guards against a wrong number and is no security boundary. A policy that
        // grants the device's read, write and ioctl but not its attributes, as an Android SELinux
        // policy may, would refuse every real descriptor here, so the number is taken on trust.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            tracing::debug!(descriptor = raw, error = %e, "descriptor not checked as a USB device");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let kind = metadata.file_type();
    if !kind.is_char_device() {
        let what = if kind.is_file() {
            "it is a regular file"
        } else if kind.is_dir() {
            "it is a directory"
        } else if kind.is_fifo() {
            "it is a pipe"
        } else if kind.is_socket() {
            "it is a socket"
        } else if kind.is_block_device() {
            "it is a block device"
        } else {
            "it is not a character device"
        };
        return Err(not_usb(what.to_owned()));
    }
    let major = device_major(metadata.rdev());
    if major != USB_DEVICE_MAJOR {
        return Err(not_usb(format!(
            "its device major is {major}, and a USB device's is {USB_DEVICE_MAJOR}"
        )));
    }
    Ok(())
}

/// Take ownership of `raw`, which [`adopt`] has vetted.
///
/// The caller's side, as [`adopt`]'s: `raw` names a descriptor handed to this process for this
/// purpose, which nothing else in the process owns or will close, and it is adopted once.
#[allow(unsafe_code, reason = "std adopts a descriptor by its number only through from_raw_fd")]
fn adopt_vetted(raw: RawFd) -> OwnedFd {
    // SAFETY: `raw` is open in this process and is not 0, 1 or 2 (`adopt` checked both, and that
    // it is a usbfs node unless the OS withheld its attributes). It names a descriptor Android's
    // `UsbManager` opened, which the phone app detached from its own owner and passed to
    // `wartui-ffi`'s `UsbPorts::attach` for this purpose. Nothing else in the process owns or
    // closes it, and `attach` adopts it once, so the `OwnedFd` is its only owner.
    unsafe { OwnedFd::from_raw_fd(raw) }
}

/// Why a descriptor could not be made into [`FdPorts`].
#[derive(Debug, thiserror::Error)]
pub enum FdError {
    /// The OS would not treat it as a USB device.
    #[error("not a USB device: {0}")]
    Device(#[source] nusb::Error),
    /// The device has no configuration in force.
    #[error("the USB device is not ready: {0}")]
    Configuration(#[source] nusb::ActiveConfigurationError),
    /// The device is not CDC-ACM.
    #[error(transparent)]
    Layout(#[from] LayoutError),
    /// The device names a serial number and would not give it. Worded for the phone that plugged
    /// it in, which shows it.
    #[error("the device did not give its serial number: unplug it and plug it back in")]
    SerialNumber(#[source] GetDescriptorError),
}

/// The serial number string at `index`, by `read`, tried up to [`SERIAL_TRIES`] times: `None` for a
/// device that names none, and the last try's error when every one fails.
fn serial_number<E>(
    index: Option<NonZeroU8>,
    mut read: impl FnMut(NonZeroU8) -> Result<String, E>,
) -> Result<Option<String>, E> {
    let Some(index) = index else { return Ok(None) };
    for _ in 1..SERIAL_TRIES {
        if let Ok(serial) = read(index) {
            return Ok(Some(serial));
        }
    }
    read(index).map(Some)
}

/// The one USB device a descriptor reaches, as the host link's ports.
pub struct FdPorts {
    device: Device,
    layout: Layout,
    candidate: PortCandidate,
    /// Held by an open until its handles drop.
    turn: Turn,
}

impl std::fmt::Debug for FdPorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FdPorts")
            .field("candidate", &self.candidate)
            .field("layout", &self.layout)
            .finish_non_exhaustive()
    }
}

impl FdPorts {
    /// The device behind `fd`, an open usbfs descriptor: its layout, and its candidate. The
    /// candidate leaves out a product or manufacturer the device does not give within a quarter
    /// second, and a serial number only when the device names none. The reads block for up to
    /// 1.25 s.
    ///
    /// # Errors
    /// [`FdError`] when `fd` is not a CDC-ACM device the OS will drive, or one that names a serial
    /// number and does not give it.
    pub fn new(fd: OwnedFd) -> Result<Self, FdError> {
        let device = Device::from_fd(fd).wait().map_err(FdError::Device)?;
        let layout = {
            let configuration = device.active_configuration().map_err(FdError::Configuration)?;
            choose(&device::interfaces(&configuration))?
        };
        let descriptor = device.device_descriptor();
        let read = |index| device.get_string_descriptor(index, US_ENGLISH, STRING_WAIT).wait();
        let string = |index: Option<NonZeroU8>| read(index?).ok();
        // First, so a device already gone is refused before the others are waited for.
        let serial = serial_number(descriptor.serial_number_string_index(), read)
            .map_err(FdError::SerialNumber)?;
        let candidate = candidate(
            descriptor.vendor_id(),
            descriptor.product_id(),
            string(descriptor.product_string_index()),
            string(descriptor.manufacturer_string_index()),
            serial,
        );
        tracing::info!(device = %candidate.path, ?layout, "USB descriptor adopted");
        Ok(Self { device, layout, candidate, turn: Turn::default() })
    }

    /// Claim both interfaces, set the line coding and open the data endpoints, once the last
    /// open's handles have dropped (`//!`).
    fn open_pipe(&self, port: &str) -> Result<Pipe, TransportError> {
        // Declared first, so on an early return it is dropped after what was claimed.
        let held = self.turn.take(HANDLES_CLOSE_WITHIN).ok_or_else(|| TransportError::Open {
            port: port.to_owned(),
            source: io::Error::new(
                io::ErrorKind::ResourceBusy,
                "the last connection's handles are still open",
            ),
        })?;
        let claim = |number: u8| {
            // Detaching takes the interface from a kernel `cdc_acm` that holds it.
            self.device.detach_and_claim_interface(number).wait().map_err(|e| {
                let os_error = e.os_error();
                open_failure(port, os_error, e.into())
            })
        };
        let communications = claim(self.layout.communications)?;
        // Declared after, so on an early return it is released first, as `Claim` releases it.
        let data = claim(self.layout.data)?;
        // The line coding alone. `SET_CONTROL_LINE_STATE` would move DTR and RTS (`//!`).
        let coding = line_coding(HOST_BAUD);
        communications
            .control_out(
                ControlOut {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request: SET_LINE_CODING,
                    value: 0,
                    index: u16::from(self.layout.communications),
                    data: &coding,
                },
                CONTROL_WAIT,
            )
            .wait()
            .map_err(|e| TransportError::Open { port: port.to_owned(), source: e.into() })?;
        let endpoint_failure = |e: nusb::Error| {
            let os_error = e.os_error();
            open_failure(port, os_error, e.into())
        };
        // Wrapped at once, so that an early return settles its queued transfers too.
        let rx = Rx(Some(
            data.endpoint::<Bulk, In>(self.layout.bulk_in)
                .map_err(endpoint_failure)?
                .reader(READ_TRANSFER)
                .with_read_timeout(READ_TIMEOUT)
                .with_num_transfers(READ_TRANSFERS),
        ));
        let writer = data
            .endpoint::<Bulk, Out>(self.layout.bulk_out)
            .map_err(endpoint_failure)?
            .writer(WRITE_TRANSFER)
            .with_write_timeout(READ_TIMEOUT)
            .with_num_transfers(WRITE_TRANSFERS);
        let ending = Arc::new(AtomicBool::new(false));
        Ok(Pipe {
            rx,
            tx: Tx { inner: Some(writer), ending: Arc::clone(&ending) },
            ending,
            claim: Arc::new(Claim { _data: data, _communications: communications, _held: held }),
        })
    }
}

impl Ports for FdPorts {
    fn list(&self) -> Result<Vec<PortCandidate>, TransportError> {
        Ok(vec![self.candidate.clone()])
    }

    fn open(&self, candidate: &PortCandidate) -> Result<Box<dyn SerialPipe>, TransportError> {
        let port = candidate.path.as_str();
        if port != self.candidate.path {
            return Err(TransportError::Open {
                port: port.to_owned(),
                source: io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("the USB descriptor reaches {} alone", self.candidate.path),
                ),
            });
        }
        Ok(Box::new(self.open_pipe(port)?))
    }
}

/// What one open claimed, shared by its handles. The interfaces are released as it drops, and
/// the turn given up after them, in field order.
///
/// The data interface goes first. Releasing an interface taken with `detach_and_claim_interface`
/// reattaches the kernel's driver to it, and `cdc_acm` binds from the communications interface
/// and claims the data interface with it, so the data interface must be free by then or
/// `/dev/ttyACM*` stays gone until a replug.
struct Claim {
    _data: Interface,
    _communications: Interface,
    _held: Taken,
}

/// The data endpoint's IN half. `None` only inside its drop.
struct Rx(Option<EndpointRead<Bulk>>);

impl Read for Rx {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // A timeout is `TimedOut` and leaves its transfers queued, so nothing is lost across it.
        // A device that is gone fails as `ConnectionAborted`, never as `Ok(0)`.
        self.0.as_mut().map_or_else(|| Err(closed()), |reader| reader.read(buf))
    }
}

impl Drop for Rx {
    fn drop(&mut self) {
        if let Some(reader) = self.0.take() {
            // What is still coming in is nobody's once the reader goes.
            settle(&mut reader.into_inner(), Duration::ZERO);
        }
    }
}

/// The data endpoint's OUT half. `None` only inside its drop.
struct Tx {
    inner: Option<EndpointWrite<Bulk>>,
    /// Set by [`Stop::clear_output`].
    ending: Arc<AtomicBool>,
}

impl Write for Tx {
    /// Take what fits of `buf` and submit it at once.
    ///
    /// `EndpointWrite::write` only buffers, and waits up to its timeout only when every transfer
    /// slot is in flight, failing with `TimedOut` and taking nothing. `submit` then sends what it
    /// took without waiting, so each call puts its bytes on the wire and returns within the
    /// timeout. The driver's writer loop never flushes.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.ending.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "the connection is ending"));
        }
        let writer = self.inner.as_mut().ok_or_else(closed)?;
        let taken = writer.write(buf)?;
        writer.submit();
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.as_mut().map_or_else(|| Err(closed()), Write::flush)
    }
}

impl Drop for Tx {
    fn drop(&mut self) {
        if let Some(writer) = self.inner.take() {
            // Every write submitted what it took, so nothing is left in the writer's buffer.
            settle(&mut writer.into_inner(), CLOSE_DRAIN);
        }
    }
}

fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "the USB pipe is closed")
}

/// One open: both halves of the data endpoint and the claim they stand on.
struct Pipe {
    rx: Rx,
    tx: Tx,
    ending: Arc<AtomicBool>,
    claim: Arc<Claim>,
}

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.rx.read(buf)
    }
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tx.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tx.flush()
    }
}

impl SerialPipe for Pipe {
    fn split(self: Box<Self>) -> io::Result<SerialParts> {
        let Pipe { rx, tx, ending, claim } = *self;
        Ok(SerialParts {
            reader: Box::new(Reader { rx, _claim: Arc::clone(&claim) }),
            writer: Box::new(Writer { tx, _claim: Arc::clone(&claim) }),
            abort: Box::new(Stop { ending, _claim: claim }),
        })
    }
}

/// The reader thread's handle. Its endpoint drops before its share of the claim.
struct Reader {
    rx: Rx,
    _claim: Arc<Claim>,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.rx.read(buf)
    }
}

/// The writer thread's handle. Its endpoint drops before its share of the claim.
struct Writer {
    tx: Tx,
    _claim: Arc<Claim>,
}

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tx.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tx.flush()
    }
}

/// The handle that ends a connection's writes.
struct Stop {
    ending: Arc<AtomicBool>,
    _claim: Arc<Claim>,
}

impl Abort for Stop {
    fn clear_output(&mut self) {
        self.ending.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::{ErrorKind, Write};
    use std::os::fd::{AsRawFd, IntoRawFd};

    use super::{
        FdError, GetDescriptorError, NonZeroU8, SERIAL_TRIES, adopt, adopt_vetted, serial_number,
    };

    #[test]
    fn usb_serial_number_is_read_again_when_a_read_fails() {
        let index = NonZeroU8::new(3).unwrap();
        for failures in 0..SERIAL_TRIES {
            let mut reads = 0;
            let serial = serial_number(Some(index), |asked| {
                assert_eq!(asked, index);
                reads += 1;
                if reads > failures { Ok("AAAAAAAAAA".to_owned()) } else { Err("timed out") }
            });
            assert_eq!(serial, Ok(Some("AAAAAAAAAA".to_owned())), "after {failures} failures");
            assert_eq!(reads, failures + 1);
        }
    }

    #[test]
    fn usb_serial_number_fails_when_every_read_does() {
        let mut reads = 0;
        let serial = serial_number(NonZeroU8::new(3), |_| {
            reads += 1;
            Err(reads)
        });
        assert_eq!(serial, Err(SERIAL_TRIES), "the last read's error");
        assert_eq!(reads, SERIAL_TRIES);
    }

    #[test]
    fn usb_serial_number_is_none_when_device_names_no_string() {
        let serial = serial_number(None, |_| -> Result<String, ()> { panic!("nothing to read") });
        assert_eq!(serial, Ok(None));
    }

    #[test]
    fn usb_descriptor_error_says_what_to_do_when_serial_number_is_not_given() {
        let error = FdError::SerialNumber(GetDescriptorError::InvalidDescriptor);
        assert_eq!(
            error.to_string(),
            "the device did not give its serial number: unplug it and plug it back in"
        );
    }

    #[test]
    fn usb_adopt_refuses_standard_descriptors_when_given_0_1_or_2() {
        for raw in [0, 1, 2, -1] {
            let refused = adopt(raw).unwrap_err();
            assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput, "{raw}");
        }
    }

    #[test]
    fn usb_adopt_refuses_number_when_no_descriptor_is_open() {
        // Above the kernel's ceiling on descriptor numbers, so no other test can open it.
        let raw = i32::MAX;
        assert!(!std::path::Path::new(&format!("/proc/self/fd/{raw}")).exists());
        assert_eq!(adopt(raw).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn usb_adopt_refuses_descriptor_when_it_is_a_regular_file() {
        let mut file = tempfile::tempfile().unwrap();
        let refused = adopt(file.as_raw_fd()).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidInput);
        assert!(refused.to_string().contains("regular file"), "{refused}");
        // Refused, not adopted and dropped: the descriptor is still the `File`'s.
        file.write_all(b"still open").unwrap();
        file.metadata().unwrap();
    }

    #[test]
    fn usb_adopt_refuses_descriptor_when_it_is_a_character_device_but_not_usb() {
        // `/dev/null` is major 1.
        let file = File::open("/dev/null").unwrap();
        let refused = adopt(file.as_raw_fd()).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidInput);
        assert!(refused.to_string().contains("major is 1,"), "{refused}");
        file.metadata().unwrap();
    }

    #[test]
    fn usb_adopt_vetted_owns_descriptor_when_it_is_open() {
        // Given up by its `File` first, so the adopted `OwnedFd` is its one owner.
        let raw = tempfile::tempfile().unwrap().into_raw_fd();
        let owned = adopt_vetted(raw);
        assert_eq!(owned.as_raw_fd(), raw);
    }
}
