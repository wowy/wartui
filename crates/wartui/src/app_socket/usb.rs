//! The bridge's USB, asked of the terminal app over its socket.
//!
//! [`AppPorts`] asks the app for the CH343 on the first sweep that needs it: one connection, one
//! `UsbOpen`, one answer. A grant carries the open usbfs descriptor as `SCM_RIGHTS`, which stable
//! `std` cannot receive, so the answer is read with `rustix`'s `recvmsg`, which hands the
//! descriptor over as an `OwnedFd` with no `unsafe` here. Every read of the answer passes an
//! ancillary buffer, because a plain read discards a descriptor that rides it.
//!
//! The granted connection stays open for as long as the grant holds. wartui's exit ends it from
//! this side, and the app then closes its `UsbDeviceConnection`. The app ends it from its side when
//! the device is unplugged, because a replugged device is a new usbfs node and the held descriptor
//! opens nothing again. So each `list` first peeks at the connection, without blocking or
//! consuming anything, and at its EOF drops the grant and asks again, as a desktop's serial
//! transport finds a replugged bridge. A refusal holds nothing, so the transport's next sweep asks
//! again, and the operator reads the app's words in between, such as that Android is asking for
//! permission. No device attached is an empty list, as a desktop with no bridge plugged in lists
//! none.
//!
//! `list` and `open` block, and [`Ports`] needs both to return promptly. A write and each read of
//! the answer wait at most [`ANSWER_WITHIN`], and no read starts past that long after the first.
//! The timeouts are set once, before the request: macOS refuses to set one on a socket whose peer
//! has closed, as the app's end does after a refusal.

use std::fmt;
use std::io::{self, IoSliceMut, Read};
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustix::io::Errno;
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, recv, recvmsg,
};
use wartui_bridge::TransportError;
use wartui_bridge::pipe::{Ports, SerialPipe};
use wartui_bridge::ports::{CH343_PID, CH343_VID, PortCandidate};

use super::records::{Record, Refusal, read_record, write_record};

/// The longest the app has to answer, and a write to it to complete.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(1);

/// Ask the kernel to mark a received descriptor close-on-exec, where it can. Apple's has no such
/// flag; only the tests receive there.
#[cfg(any(target_os = "linux", target_os = "android"))]
const RECV_FLAGS: RecvFlags = RecvFlags::CMSG_CLOEXEC;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const RECV_FLAGS: RecvFlags = RecvFlags::empty();

/// What makes ports of a granted descriptor.
type Build = dyn Fn(OwnedFd) -> Result<Arc<dyn Ports>, String> + Send + Sync;

/// The host link's ports, over the device the terminal app grants.
pub struct AppPorts {
    socket: PathBuf,
    build: Box<Build>,
    held: Mutex<Option<Held>>,
}

/// A granted device, held for as long as the grant holds.
struct Held {
    ports: Arc<dyn Ports>,
    /// The connection the grant came over. The app releases the device when this end closes, and
    /// closes its end when the device is unplugged.
    token: UnixStream,
}

impl Held {
    /// Whether the app has ended the grant. The peek returns at once whatever the read timeout,
    /// and the app sends nothing after `UsbGranted`, so a byte read means only that it is open.
    fn ended(&self) -> bool {
        match recv(&self.token, &mut [0; 1], RecvFlags::PEEK | RecvFlags::DONTWAIT) {
            Ok((read, _)) => read == 0,
            Err(error) => error != Errno::WOULDBLOCK,
        }
    }
}

impl AppPorts {
    /// Ports that ask the app at `socket`, and make ports of its descriptor with `build`.
    pub fn new(
        socket: PathBuf,
        build: impl Fn(OwnedFd) -> Result<Arc<dyn Ports>, String> + Send + Sync + 'static,
    ) -> Self {
        Self { socket, build: Box::new(build), held: Mutex::new(None) }
    }

    /// Ask the app for the CH343: the held ports on a grant, `None` when none is attached.
    fn ask(&self) -> Result<Option<Held>, TransportError> {
        let stream = UnixStream::connect(&self.socket).map_err(|e| self.fault(e))?;
        stream.set_write_timeout(Some(ANSWER_WITHIN)).map_err(|e| self.fault(e))?;
        stream.set_read_timeout(Some(ANSWER_WITHIN)).map_err(|e| self.fault(e))?;
        write_record(&mut &stream, &Record::UsbOpen { vid: CH343_VID, pid: CH343_PID })
            .map_err(|e| self.fault(timed(e)))?;
        let mut answer = Answer::new(&stream);
        let record = read_record(&mut answer).map_err(|e| self.fault(timed(e)))?;
        match record {
            Record::UsbGranted => {
                let fd = answer.descriptor().map_err(|e| self.fault(e))?;
                let ports = (self.build)(fd).map_err(|e| self.fault(e))?;
                Ok(Some(Held { ports, token: stream }))
            }
            Record::UsbRefused { why: Refusal::NoDevice, .. } => Ok(None),
            Record::UsbRefused {
                why:
                    Refusal::Several
                    | Refusal::PermissionPending
                    | Refusal::PermissionDenied
                    | Refusal::OpenFailed,
                text,
            } => Err(TransportError::Enumerate(io::Error::other(text))),
            other => Err(self.fault(format!("answered UsbOpen with type {:#04x}", other.kind()))),
        }
    }

    /// A failure talking to the app, naming its socket.
    fn fault(&self, why: impl fmt::Display) -> TransportError {
        TransportError::Enumerate(io::Error::other(format!(
            "the wartui app's socket {}: {why}",
            self.socket.display()
        )))
    }
}

impl Ports for AppPorts {
    fn list(&self) -> Result<Vec<PortCandidate>, TransportError> {
        // Held across the ask, so two sweeps never ask the app twice.
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.as_ref().is_some_and(Held::ended) {
            *held = None;
        }
        if held.is_none() {
            match self.ask()? {
                Some(granted) => *held = Some(granted),
                None => return Ok(vec![]),
            }
        }
        held.as_ref().map_or_else(|| Ok(vec![]), |held| held.ports.list())
    }

    fn open(&self, candidate: &PortCandidate) -> Result<Box<dyn SerialPipe>, TransportError> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        match held.as_ref() {
            Some(held) => held.ports.open(candidate),
            None => Err(TransportError::Open {
                port: candidate.path.clone(),
                source: io::Error::new(
                    io::ErrorKind::NotFound,
                    "the wartui app has granted no USB device",
                ),
            }),
        }
    }
}

impl fmt::Debug for AppPorts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        f.debug_struct("AppPorts")
            .field("socket", &self.socket)
            .field("held", &held.as_ref().map(|held| &held.ports))
            .finish_non_exhaustive()
    }
}

/// Words for a read or write that ran out of time, which the OS reports as `WouldBlock`.
fn timed(error: io::Error) -> io::Error {
    match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => io::Error::new(
            io::ErrorKind::TimedOut,
            format!("the app did not answer within {} s", ANSWER_WITHIN.as_secs()),
        ),
        _ => error,
    }
}

/// The app's answer, read with every descriptor that rides it, in reads that start within
/// [`ANSWER_WITHIN`].
struct Answer<'a> {
    stream: &'a UnixStream,
    deadline: Instant,
    descriptors: Vec<OwnedFd>,
    truncated: bool,
}

impl<'a> Answer<'a> {
    fn new(stream: &'a UnixStream) -> Self {
        Self {
            stream,
            deadline: Instant::now() + ANSWER_WITHIN,
            descriptors: Vec::new(),
            truncated: false,
        }
    }

    /// The one descriptor a grant carries.
    fn descriptor(mut self) -> Result<OwnedFd, &'static str> {
        if self.truncated || self.descriptors.len() > 1 {
            return Err("granted the device with more than one descriptor");
        }
        self.descriptors.pop().ok_or("granted the device without its descriptor")
    }
}

impl Read for Answer<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let message = recvmsg(self.stream, &mut [IoSliceMut::new(buf)], &mut control, RECV_FLAGS)?;
        self.truncated |= message.flags.contains(ReturnFlags::CTRUNC);
        for ancillary in control.drain() {
            if let RecvAncillaryMessage::ScmRights(fds) = ancillary {
                self.descriptors.extend(fds);
            }
        }
        Ok(message.bytes)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{IoSlice, Read};
    use std::mem::MaybeUninit;
    use std::os::fd::{AsFd, OwnedFd};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
    use wartui_bridge::TransportError;
    use wartui_bridge::pipe::{Ports, SerialPipe};
    use wartui_bridge::ports::{CH343_PID, CH343_VID, PortCandidate};

    use super::AppPorts;
    use crate::app_socket::records::{Record, Refusal, read_record, write_record};

    /// What the fake app answers one connection with.
    enum Answer {
        /// `UsbGranted`, with a temp file's descriptor beside it.
        Grant,
        /// As `Grant`, then the connection closed once `end` is told to, as the app closes it when
        /// the device is unplugged, and a message on `ended` once it is closed.
        GrantUntil { end: mpsc::Receiver<()>, ended: mpsc::Sender<()> },
        /// `UsbGranted` with no descriptor.
        GrantBare,
        /// `UsbRefused`.
        Refuse(Refusal, &'static str),
        /// Nothing, with the connection held open.
        Silent,
    }

    /// The app's end: a listener that answers each connection from a script.
    struct FakeApp {
        _dir: tempfile::TempDir,
        socket: std::path::PathBuf,
        /// Connections accepted.
        connections: Arc<AtomicUsize>,
        /// One message per granted connection, once wartui's end of it closes.
        closed: mpsc::Receiver<()>,
    }

    fn fake_app(script: Vec<Answer>) -> FakeApp {
        let dir = tempfile::tempdir().unwrap();
        // macOS holds a socket path to 104 bytes, so the name is short.
        let socket = dir.path().join("s");
        let listener = UnixListener::bind(&socket).unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let (closed_tx, closed) = mpsc::channel();
        let counter = Arc::clone(&connections);
        std::thread::spawn(move || {
            let mut script = script.into_iter();
            let mut silent = Vec::new();
            // Past the script, it accepts and counts, and answers nothing.
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                counter.fetch_add(1, Ordering::SeqCst);
                let request = read_record(&mut stream).unwrap();
                assert_eq!(request, Record::UsbOpen { vid: CH343_VID, pid: CH343_PID });
                match script.next() {
                    Some(Answer::Grant) => {
                        grant(&stream);
                        let closed_tx = closed_tx.clone();
                        std::thread::spawn(move || {
                            // Blocks until wartui's end closes.
                            let _ = stream.read(&mut [0; 1]);
                            let _ = closed_tx.send(());
                        });
                    }
                    Some(Answer::GrantUntil { end, ended }) => {
                        grant(&stream);
                        std::thread::spawn(move || {
                            let _ = end.recv();
                            drop(stream);
                            let _ = ended.send(());
                        });
                    }
                    Some(Answer::GrantBare) => {
                        write_record(&mut stream, &Record::UsbGranted).unwrap()
                    }
                    Some(Answer::Refuse(why, text)) => {
                        let refusal = Record::UsbRefused { why, text: text.to_string() };
                        write_record(&mut stream, &refusal).unwrap();
                    }
                    Some(Answer::Silent) | None => silent.push(stream),
                }
            }
        });
        FakeApp { _dir: dir, socket, connections, closed }
    }

    /// Send `UsbGranted` with a temp file's descriptor as `SCM_RIGHTS`.
    fn grant(stream: &UnixStream) {
        let file = tempfile::tempfile().unwrap();
        let fds = [file.as_fd()];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        assert!(control.push(SendAncillaryMessage::ScmRights(&fds)));
        let frame = Record::UsbGranted.encode().unwrap();
        let sent =
            sendmsg(stream, &[IoSlice::new(&frame)], &mut control, SendFlags::empty()).unwrap();
        assert_eq!(sent, frame.len());
    }

    /// The test's hold on a `GrantUntil` connection.
    struct Unplug {
        end: mpsc::Sender<()>,
        ended: mpsc::Receiver<()>,
    }

    impl Unplug {
        /// Close the app's end of the granted connection, and wait until it is closed.
        fn now(&self) {
            self.end.send(()).unwrap();
            self.ended.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }

    /// A grant the test ends with the returned `Unplug`.
    fn grant_until() -> (Answer, Unplug) {
        let (end_tx, end) = mpsc::channel();
        let (ended, ended_rx) = mpsc::channel();
        (Answer::GrantUntil { end, ended }, Unplug { end: end_tx, ended: ended_rx })
    }

    /// Ports that list one candidate, as `FdPorts` lists its CH343.
    #[derive(Debug)]
    struct OneCandidate;

    fn candidate() -> PortCandidate {
        PortCandidate {
            path: "usb:app".to_string(),
            device: "usb:app".to_string(),
            vid: Some(CH343_VID),
            pid: Some(CH343_PID),
            product: None,
            manufacturer: None,
            serial: None,
        }
    }

    impl Ports for OneCandidate {
        fn list(&self) -> Result<Vec<PortCandidate>, TransportError> {
            Ok(vec![candidate()])
        }

        fn open(&self, candidate: &PortCandidate) -> Result<Box<dyn SerialPipe>, TransportError> {
            Err(TransportError::Open {
                port: candidate.path.clone(),
                source: std::io::Error::other("a fake opens nothing"),
            })
        }
    }

    /// Ports over `app`, and the count of descriptors their builder received.
    fn app_ports(app: &FakeApp) -> (AppPorts, Arc<AtomicUsize>) {
        let built = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&built);
        let ports = AppPorts::new(app.socket.clone(), move |fd: OwnedFd| {
            drop(fd);
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(Arc::new(OneCandidate) as Arc<dyn Ports>)
        });
        (ports, built)
    }

    fn enumerate_text(result: Result<Vec<PortCandidate>, TransportError>) -> String {
        match result {
            Err(TransportError::Enumerate(error)) => error.to_string(),
            other => panic!("expected an enumeration error, got {other:?}"),
        }
    }

    #[test]
    fn app_ports_list_descriptor_ports_when_app_grants_it() {
        let app = fake_app(vec![Answer::Grant]);
        let (ports, built) = app_ports(&app);
        assert_eq!(ports.list().unwrap(), vec![candidate()]);
        assert_eq!(built.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn app_ports_list_nothing_when_no_device_is_attached() {
        let app = fake_app(vec![Answer::Refuse(Refusal::NoDevice, "no device")]);
        let (ports, built) = app_ports(&app);
        assert_eq!(ports.list().unwrap(), vec![]);
        assert_eq!(built.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn app_ports_report_app_text_when_permission_is_pending() {
        let text = "Android is asking for permission to use the bridge";
        let app = fake_app(vec![Answer::Refuse(Refusal::PermissionPending, text)]);
        let (ports, _) = app_ports(&app);
        assert_eq!(enumerate_text(ports.list()), text);
    }

    #[test]
    fn app_ports_ask_again_when_last_answer_was_a_refusal() {
        let app =
            fake_app(vec![Answer::Refuse(Refusal::PermissionPending, "asking"), Answer::Grant]);
        let (ports, built) = app_ports(&app);
        assert!(ports.list().is_err());
        assert_eq!(ports.list().unwrap(), vec![candidate()]);
        assert_eq!(app.connections.load(Ordering::SeqCst), 2);
        assert_eq!(built.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn app_ports_ask_once_when_descriptor_is_held() {
        let app = fake_app(vec![Answer::Grant]);
        let (ports, built) = app_ports(&app);
        for _ in 0..3 {
            assert_eq!(ports.list().unwrap(), vec![candidate()]);
        }
        assert_eq!(app.connections.load(Ordering::SeqCst), 1);
        assert_eq!(built.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn app_ports_ask_again_when_app_ends_the_granted_connection() {
        let (first, unplug) = grant_until();
        let app = fake_app(vec![first, Answer::Grant]);
        let (ports, built) = app_ports(&app);
        assert_eq!(ports.list().unwrap(), vec![candidate()]);
        unplug.now();
        assert_eq!(ports.list().unwrap(), vec![candidate()]);
        assert_eq!(app.connections.load(Ordering::SeqCst), 2);
        assert_eq!(built.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn app_ports_list_nothing_when_device_is_unplugged_and_none_is_attached() {
        let (first, unplug) = grant_until();
        let script = vec![first, Answer::Refuse(Refusal::NoDevice, "no device"), Answer::Grant];
        let app = fake_app(script);
        let (ports, built) = app_ports(&app);
        assert_eq!(ports.list().unwrap(), vec![candidate()]);
        unplug.now();
        assert_eq!(ports.list().unwrap(), vec![]);
        // Plugged back in: the next sweep picks up the app's fresh grant.
        assert_eq!(ports.list().unwrap(), vec![candidate()]);
        assert_eq!(app.connections.load(Ordering::SeqCst), 3);
        assert_eq!(built.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn app_ports_keep_connection_open_when_descriptor_is_held() {
        let app = fake_app(vec![Answer::Grant]);
        let (ports, _) = app_ports(&app);
        ports.list().unwrap();
        // The app's end reads no EOF while the ports live...
        assert!(app.closed.recv_timeout(Duration::from_millis(200)).is_err());
        drop(ports);
        // ...and reads it once they drop, which is when the app releases the device.
        app.closed.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    fn app_ports_fail_within_timeout_when_app_does_not_answer() {
        let app = fake_app(vec![Answer::Silent]);
        let (ports, _) = app_ports(&app);
        let started = Instant::now();
        let text = enumerate_text(ports.list());
        assert!(started.elapsed() < Duration::from_secs(3), "took {:?}", started.elapsed());
        assert!(text.contains("did not answer"), "{text}");
        assert!(text.contains(&app.socket.display().to_string()), "{text}");
    }

    #[test]
    fn app_ports_refuse_grant_when_no_descriptor_came_with_it() {
        let app = fake_app(vec![Answer::GrantBare]);
        let (ports, built) = app_ports(&app);
        let text = enumerate_text(ports.list());
        assert!(text.contains("without its descriptor"), "{text}");
        assert_eq!(built.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn app_ports_fail_open_when_nothing_is_held() {
        let app = fake_app(vec![]);
        let (ports, _) = app_ports(&app);
        match ports.open(&candidate()) {
            Err(TransportError::Open { port, source }) => {
                assert_eq!(port, candidate().path);
                assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
            }
            Err(other) => panic!("expected an open error, got {other:?}"),
            Ok(_) => panic!("opened with nothing held"),
        }
        // Opening asks the app nothing.
        assert_eq!(app.connections.load(Ordering::SeqCst), 0);
    }
}
