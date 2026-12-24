//! The host's serial ports through the `serialport` crate: [`SerialPorts`], the adapter under the
//! host link ([`Ports`]) and the puck reader ([`gps`]), and [`open_reader`] for a
//! caller that only listens.
//!
//! **Every port is opened by one function, `open_port`, which sets `FlowControl::None` and never
//! sets DTR or RTS.** Moving one modem line without the other is the reset sequence on a P4 board
//! and on a node ([`wartui_bridge::ports`] has why), so nothing here opens a port any other way.
//!
//! **Every port reads and writes non-blocking, and reports "nothing there" as `TimedOut`.**
//! `serialport` waits in `ppoll` up to the timeout, then calls a plain `read`. Another reader of
//! the tty (a GPS daemon, a terminal left open on it) can take the bytes `ppoll` reported, and on
//! a blocking descriptor that `read` then waits with no limit. So on unix `open_port` sets
//! `O_NONBLOCK` again after `serialport` clears it, and `Tty` turns the resulting `WouldBlock`
//! into the `TimedOut` every caller already reads as a quiet port ([`wartui_bridge::pipe`]).
//!
//! **A port is named by the most stable path the OS offers** ([`with_stable_paths`]): a udev
//! `by-id` name where it means one device, else its `by-path` name, else the device node. Both
//! the host link and the GPS search list through the same enumeration.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use wartui_bridge::TransportError;
use wartui_bridge::pipe::{Abort, Ports, READ_TIMEOUT, SerialParts, SerialPipe};
use wartui_bridge::ports::{self, PortCandidate};
use wartui_proto::link::HOST_BAUD;

use crate::gps::{self, ReceiverPort, ReceiverPorts};

use self::tty::Port;

/// Where udev keeps the names that survive a replug.
const BY_ID: &str = "/dev/serial/by-id";
const BY_PATH: &str = "/dev/serial/by-path";

/// The host's serial ports, as `serialport` lists and opens them.
#[derive(Debug, Clone, Copy, Default)]
pub struct SerialPorts;

/// [`SerialPorts`], shared the way the transports take it.
#[must_use]
pub fn serial_ports() -> Arc<dyn Ports> {
    Arc::new(SerialPorts)
}

impl Ports for SerialPorts {
    fn list(&self) -> Result<Vec<PortCandidate>, TransportError> {
        list().map_err(|e| TransportError::enumerate(&e.into()))
    }

    fn open(&self, candidate: &PortCandidate) -> Result<Box<dyn SerialPipe>, TransportError> {
        let path = &candidate.path;
        let port = open_port(path, HOST_BAUD, READ_TIMEOUT).map_err(|e| open_failure(path, &e))?;
        Ok(Box::new(Pipe(port)))
    }
}

impl ReceiverPorts for SerialPorts {
    fn list(&self) -> io::Result<Vec<PortCandidate>> {
        Ok(list()?)
    }

    fn open(&self, path: &str, baud: u32) -> io::Result<Box<dyn ReceiverPort>> {
        let port = open_port(path, baud, gps::READ_TIMEOUT)?;
        // Here rather than in `open_port`, which the host link shares; `gps` has why.
        if let Err(e) = port.clear_input() {
            tracing::debug!(port = %path, error = %e, "could not clear the GPS port's input");
        }
        Ok(Box::new(port))
    }
}

/// Open `path` at `baud` to listen, each read waiting up to `timeout`.
///
/// # Errors
/// The OS's reason the port would not open.
pub fn open_reader(path: &str, baud: u32, timeout: Duration) -> io::Result<Box<dyn Read + Send>> {
    Ok(Box::new(open_port(path, baud, timeout)?))
}

/// Open a serial port the one way this crate opens one.
fn open_port(path: &str, baud: u32, timeout: Duration) -> serialport::Result<Port> {
    let builder = serialport::new(path, baud)
        .timeout(timeout)
        // Named rather than left to the default, because it is the setting that
        // keeps the driver from moving RTS on its own; `wartui_bridge::ports` explains
        // why that matters on a board whose reset line is a pair of modem signals.
        .flow_control(serialport::FlowControl::None);
    #[cfg(unix)]
    let port = tty::port_from(builder.open_native()?)?;
    #[cfg(not(unix))]
    let port = tty::port_from(builder.open()?);
    Ok(port)
}

/// The open port. Its inner `serialport` port is private here, so every handle this file hands
/// out reads `WouldBlock` as `TimedOut`.
mod tty {
    use std::io::{self, Read, Write};

    /// An open port, as every caller here gets one.
    pub(super) type Port = Tty<Box<dyn serialport::SerialPort>>;

    /// `tty` as a [`Port`]: `O_NONBLOCK` set on its open file description, which its clones
    /// share.
    #[cfg(unix)]
    pub(super) fn port_from(tty: serialport::TTYPort) -> io::Result<Port> {
        update_status_flags(&tty, |flags| flags | libc::O_NONBLOCK)?;
        Ok(Tty(Box::new(tty)))
    }

    /// Set `tty`'s file status flags to `change` of the current ones, writing only when that
    /// differs, and return the resulting flags.
    #[cfg(unix)]
    #[allow(unsafe_code, reason = "a TTYPort lends only its raw descriptor, and std has no fcntl")]
    pub(super) fn update_status_flags(
        tty: &serialport::TTYPort,
        change: impl FnOnce(libc::c_int) -> libc::c_int,
    ) -> io::Result<libc::c_int> {
        use std::os::fd::AsRawFd;

        let fd = tty.as_raw_fd();
        // SAFETY: the borrow of `tty` keeps `fd` open until the function returns, which is why it
        // takes the port rather than a raw descriptor. F_GETFL takes no argument and F_SETFL an
        // integer; both touch only the status flags of the open file description.
        let current = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if current == -1 {
            return Err(io::Error::last_os_error());
        }
        let flags = change(current);
        // SAFETY: as for F_GETFL above.
        if flags != current && unsafe { libc::fcntl(fd, libc::F_SETFL, flags) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(flags)
    }

    /// `port` as a [`Port`].
    #[cfg(not(unix))]
    pub(super) fn port_from(port: Box<dyn serialport::SerialPort>) -> Port {
        Tty(port)
    }

    impl Port {
        /// A second handle on the port, which reads and writes as this one does.
        pub(super) fn try_clone(&self) -> serialport::Result<Self> {
            Ok(Tty(self.0.try_clone()?))
        }

        /// Empty the port's output queue.
        pub(super) fn clear_output(&self) -> serialport::Result<()> {
            self.0.clear(serialport::ClearBuffer::Output)
        }

        /// Discard what has arrived on the port and not been read.
        pub(super) fn clear_input(&self) -> serialport::Result<()> {
            self.0.clear(serialport::ClearBuffer::Input)
        }
    }

    /// A port whose `WouldBlock` is a `TimedOut`: on a non-blocking tty, nothing to read or no
    /// room to write is the quiet port the callers already wait out.
    pub(super) struct Tty<P>(P);

    impl<P: Read> Read for Tty<P> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            quiet(self.0.read(buf))
        }
    }

    impl<P: Write> Write for Tty<P> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            quiet(self.0.write(buf))
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    /// `result`, with `WouldBlock` reported as `TimedOut`.
    fn quiet(result: io::Result<usize>) -> io::Result<usize> {
        result.map_err(|e| match e.kind() {
            io::ErrorKind::WouldBlock => io::Error::new(io::ErrorKind::TimedOut, e),
            _ => e,
        })
    }

    #[cfg(test)]
    mod tests {
        use std::io::{self, Read, Write};

        use super::Tty;

        /// A port that answers every read and write with one result.
        struct Answers(fn() -> io::Result<usize>);

        impl Read for Answers {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                (self.0)()
            }
        }

        impl Write for Answers {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                (self.0)()
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        #[test]
        fn desktop_ports_report_timed_out_when_the_tty_would_block() {
            // Every caller waits out `TimedOut` as a quiet port.
            let mut port = Tty(Answers(|| Err(io::ErrorKind::WouldBlock.into())));
            assert_eq!(port.read(&mut [0; 4]).unwrap_err().kind(), io::ErrorKind::TimedOut);
            assert_eq!(port.write(&[0; 4]).unwrap_err().kind(), io::ErrorKind::TimedOut);
        }

        #[test]
        fn desktop_ports_pass_results_through_when_the_tty_does_not_block() {
            let mut port = Tty(Answers(|| Ok(3)));
            assert_eq!(port.read(&mut [0; 4]).unwrap(), 3);
            assert_eq!(port.write(&[0; 4]).unwrap(), 3);
            let mut port = Tty(Answers(|| Err(io::ErrorKind::BrokenPipe.into())));
            assert_eq!(port.read(&mut [0; 4]).unwrap_err().kind(), io::ErrorKind::BrokenPipe);
            assert_eq!(port.write(&[0; 4]).unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        }
    }
}

/// Every USB serial port attached, named by the most stable path the OS offers.
fn list() -> serialport::Result<Vec<PortCandidate>> {
    let ports = serialport::available_ports()?;
    Ok(with_stable_paths(from_port_infos(ports), &StableNames::read()))
}

/// The OS's reason a port would not open, with the remedy for the one that has one.
///
/// Permission is the failure worth separating: on Linux a serial port belongs to
/// `dialout`, and "no device found" is exactly the wrong thing to say about a board
/// that was found and refused.
fn open_failure(path: &str, error: &serialport::Error) -> TransportError {
    if matches!(error.kind(), serialport::ErrorKind::Io(io::ErrorKind::PermissionDenied)) {
        return TransportError::Forbidden { port: path.to_owned() };
    }
    TransportError::open(path, &error.clone().into())
}

/// `serialport`'s enumeration, in [`ports`]' terms. Non-USB ports are dropped:
/// nothing wartui talks to arrives over a motherboard serial header.
fn from_port_infos(ports: Vec<serialport::SerialPortInfo>) -> Vec<PortCandidate> {
    let mut found: Vec<PortCandidate> = ports
        .into_iter()
        .filter_map(|port| match port.port_type {
            serialport::SerialPortType::UsbPort(usb) => Some(PortCandidate {
                path: port.port_name.clone(),
                device: port.port_name,
                vid: Some(usb.vid),
                pid: Some(usb.pid),
                product: usb.product,
                manufacturer: usb.manufacturer,
                serial: usb.serial_number,
            }),
            _ => None,
        })
        .filter(|candidate| ports::is_usable_path(&candidate.device))
        .collect();
    found.sort_by(|a, b| a.device.cmp(&b.device));
    found
}

/// The stable names udev keeps for a device node.
///
/// Two directories rather than one because they fail differently. `by-id` is built
/// from what the device says about itself, so it is the name worth showing — but a
/// device that reports no serial number shares its name with every other of its
/// model, and udev can only give it to one of them. `by-path` names the socket
/// instead, which is unique whatever the device claims, and stable for as long as
/// the cable stays where it is.
#[derive(Debug, Default)]
pub struct StableNames {
    by_id: HashMap<String, String>,
    by_path: HashMap<String, String>,
}

impl StableNames {
    /// What udev has recorded. Empty where the directories do not exist, which is
    /// every non-Linux host and a Linux one with no serial device attached.
    #[must_use]
    pub fn read() -> Self {
        Self { by_id: links_in(BY_ID), by_path: links_in(BY_PATH) }
    }

    /// The same thing from `(device, link)` pairs, so the choosing can be tested
    /// without a `/dev` to read.
    #[must_use]
    pub fn from_pairs(
        by_id: impl IntoIterator<Item = (String, String)>,
        by_path: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        Self { by_id: by_id.into_iter().collect(), by_path: by_path.into_iter().collect() }
    }

    /// The best name for `device`, given whether its `by-id` name can be trusted to
    /// mean this device and no other.
    #[must_use]
    pub fn best<'a>(&'a self, device: &'a str, by_id_is_its_own: bool) -> &'a str {
        if by_id_is_its_own && let Some(link) = self.by_id.get(device) {
            return link;
        }
        self.by_path.get(device).map_or(device, String::as_str)
    }
}

/// Name each candidate by the most stable path that means it alone.
///
/// A `by-id` name is built from the vendor, product and serial number, so two
/// devices reporting the same three are one name between them — udev gives it to
/// whichever enumerated last, and a run that opened it would be opening whichever
/// was plugged in most recently rather than the one it meant. Those are named by
/// socket instead.
#[must_use]
pub fn with_stable_paths(
    candidates: Vec<PortCandidate>,
    names: &StableNames,
) -> Vec<PortCandidate> {
    let ambiguous = indistinct_identities(&candidates);
    candidates
        .into_iter()
        .map(|candidate| {
            let own = !ambiguous.contains(&identity(&candidate));
            let path = names.best(&candidate.device, own).to_owned();
            PortCandidate { path, ..candidate }
        })
        .collect()
}

/// What udev builds a `by-id` name out of.
fn identity(candidate: &PortCandidate) -> (Option<u16>, Option<u16>, Option<String>) {
    (candidate.vid, candidate.pid, candidate.serial.clone())
}

/// The identities more than one attached device answers to.
fn indistinct_identities(
    candidates: &[PortCandidate],
) -> HashSet<(Option<u16>, Option<u16>, Option<String>)> {
    let mut seen = HashSet::new();
    let mut twice = HashSet::new();
    for candidate in candidates {
        let id = identity(candidate);
        if !seen.insert(id.clone()) {
            twice.insert(id);
        }
    }
    twice
}

/// Every symlink in `dir`, keyed by the device node it resolves to.
fn links_in(dir: &str) -> HashMap<String, String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return HashMap::new() };
    let mut links = HashMap::new();
    for entry in entries.flatten() {
        let link = entry.path();
        let Ok(device) = std::fs::canonicalize(&link) else { continue };
        let (Some(device), Some(link)) = (to_str(&device), to_str(&link)) else { continue };
        // Sorted rather than last-wins so that two names for one device — `-if00`
        // and a `by-path` alias — resolve the same way on every run.
        links
            .entry(device)
            .and_modify(|held: &mut String| {
                if link < *held {
                    *held = link.clone();
                }
            })
            .or_insert(link);
    }
    links
}

fn to_str(path: &Path) -> Option<String> {
    path.to_str().map(str::to_owned)
}

/// An open `serialport` port.
struct Pipe(Port);

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl SerialPipe for Pipe {
    fn split(self: Box<Self>) -> io::Result<SerialParts> {
        let writer = self.0.try_clone()?;
        let abort = self.0.try_clone()?;
        Ok(SerialParts {
            reader: Box::new(self.0),
            writer: Box::new(writer),
            abort: Box::new(Clear(abort)),
        })
    }
}

/// The handle that empties the port's output queue. The handles share one open file
/// description, so this releases a write blocked on another.
struct Clear(Port);

impl Abort for Clear {
    fn clear_output(&mut self) {
        let _ = self.0.clear_output();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read, Write};

    use wartui_bridge::TransportError;
    use wartui_bridge::pipe::Ports;
    use wartui_bridge::ports::candidate;

    use super::{SerialPorts, open_failure};

    #[test]
    fn desktop_ports_report_open_error_when_path_does_not_exist() {
        let missing = std::env::temp_dir().join("wartui-desktop-test-missing").join("ttyACM0");
        let path = missing.to_str().expect("a UTF-8 temp dir");
        let opened = SerialPorts.open(&candidate(path, None, None, None));
        assert!(
            matches!(&opened, Err(TransportError::Open { port, .. }) if port == path),
            "{:?}",
            opened.err()
        );
    }

    #[test]
    fn desktop_ports_word_refusal_as_forbidden_when_open_is_denied() {
        // A port that belongs to `dialout` was found and refused, which "no device found"
        // is not.
        let denied = serialport::Error::new(
            serialport::ErrorKind::Io(std::io::ErrorKind::PermissionDenied),
            "Permission denied",
        );
        let refused = open_failure("/dev/ttyACM0", &denied);
        assert!(
            matches!(&refused, TransportError::Forbidden { port } if port == "/dev/ttyACM0"),
            "{refused:?}"
        );
    }

    /// Whether `tty`'s open file description, which every clone of it shares, is non-blocking.
    #[cfg(unix)]
    fn is_nonblocking(tty: &serialport::TTYPort) -> bool {
        super::tty::update_status_flags(tty, |flags| flags).expect("the tty's flags")
            & libc::O_NONBLOCK
            != 0
    }

    /// One read on `port`, failing the test rather than hanging it when the read blocks.
    #[cfg(unix)]
    fn read_once(mut port: impl Read + Send + 'static) -> io::Result<usize> {
        let (sent, read) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sent.send(port.read(&mut [0; 16]));
        });
        read.recv_timeout(std::time::Duration::from_secs(2)).expect("the read blocked")
    }

    #[cfg(unix)]
    #[test]
    fn desktop_ports_leave_the_tty_nonblocking_when_opened() {
        // `serialport` clears `O_NONBLOCK` on open. A blocking tty hangs the read it makes after
        // `ppoll` reported bytes another reader then took, which no test can time, so the flag is
        // checked directly.
        let (_master, slave) = serialport::TTYPort::pair().expect("a pty pair");
        let shared = slave.try_clone_native().expect("a second handle on the slave");
        assert!(!is_nonblocking(&shared));
        let port = super::tty::port_from(slave).expect("the slave as a port");
        assert!(is_nonblocking(&shared));
        // An empty tty times out in `serialport`'s `ppoll` before any `read`, blocking or not,
        // so this shows only that the port answers as a quiet one.
        assert_eq!(read_once(port).unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[cfg(unix)]
    #[test]
    fn desktop_ports_keep_handles_nonblocking_when_split() {
        // `split` hands out clones of the port, which share its open file description.
        use wartui_bridge::pipe::SerialPipe;

        let (mut master, slave) = serialport::TTYPort::pair().expect("a pty pair");
        let shared = slave.try_clone_native().expect("a second handle on the slave");
        let pipe: Box<dyn SerialPipe> =
            Box::new(super::Pipe(super::tty::port_from(slave).expect("the slave as a port")));
        let mut parts = pipe.split().expect("the port split");
        assert!(is_nonblocking(&shared));
        parts.writer.write_all(b"ok").expect("a write through the writer");
        let mut sent = [0; 2];
        master.read_exact(&mut sent).expect("the bytes at the master");
        assert_eq!(&sent, b"ok");
        // As above: this shows the reader answers as a quiet port, not that it cannot block.
        assert_eq!(read_once(parts.reader).unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[cfg(unix)]
    #[test]
    fn desktop_ports_read_only_later_bytes_when_input_is_cleared() {
        use serialport::SerialPort;

        /// Wait until `count` bytes are ready to read at `tty`.
        fn wait_for(tty: &serialport::TTYPort, count: u32) {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while tty.bytes_to_read().expect("the bytes waiting") < count {
                assert!(std::time::Instant::now() < until, "the bytes never reached the slave");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }

        let (mut master, slave) = serialport::TTYPort::pair().expect("a pty pair");
        let waiting = slave.try_clone_native().expect("a second handle on the slave");
        let mut port = super::tty::port_from(slave).expect("the slave as a port");
        master.write_all(b"stale").expect("a write before the clear");
        wait_for(&waiting, 5);
        port.clear_input().expect("the input cleared");
        master.write_all(b"live").expect("a write after the clear");
        wait_for(&waiting, 4);
        let mut read = [0; 16];
        let count = port.read(&mut read).expect("a read");
        assert_eq!(&read[..count], b"live");
    }
}
