//! A phone's USB port, faked: [`FakePorts`] offers a port whose other end is a simulated bridge
//! ([`WireSim`]). The serial driver reads and writes it from OS threads, so a test over it runs on
//! the real clock. Each open starts a new device, but one from [`FakePorts::bridge_with`] stays
//! powered across a replug, as a device on its own supply does: each open reaches the same one.

use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::runtime::Handle;
use wartui_bridge::TransportError;
use wartui_bridge::pipe::{Abort, Ports, READ_TIMEOUT, SerialParts, SerialPipe};
use wartui_bridge::ports::{CH343_PID, CH343_VID, PortCandidate, candidate};
use wartui_bridge::sim::{SimConfig, WireDown, WireSim};
use wartui_proto::ble::ATT_MTU;

/// The serial number the device's CH343 gives.
pub const SERIAL: &str = "AAAAAAAAAA";

/// The one port a phone's USB offers, or nothing.
#[derive(Debug)]
pub struct FakePorts {
    /// Where the simulator runs: the driver opens ports from threads of its own.
    runtime: Handle,
    port: PortCandidate,
    /// Whether what the simulated bridge sends reaches the port.
    answers: bool,
    /// Whether the cable is in, as of the latest [`Self::plug`]. Each plug has a flag of its own,
    /// so a pipe from before a replug stays dead.
    plugged: Mutex<Option<Arc<AtomicBool>>>,
    opens: AtomicUsize,
    /// Every write is lost, once set.
    deaf: Arc<AtomicBool>,
    /// The device every open reaches, when it stays powered across a replug.
    powered: Option<Powered>,
}

/// A device that stays powered: where to write to it, and where what it sends goes, the pipe
/// opened last.
#[derive(Debug)]
struct Powered {
    down: WireDown,
    to: Arc<Mutex<Option<Sender<Vec<u8>>>>>,
}

impl FakePorts {
    /// A port the device's CH343 is on. Call it inside a tokio runtime.
    pub fn bridge() -> Arc<Self> {
        Self::offering(ch343(), true)
    }

    /// A port the device's CH343 is on, the device simulated as `config` says and powered across
    /// a replug. Call it inside a tokio runtime.
    pub fn bridge_with(config: SimConfig) -> Arc<Self> {
        let sim = WireSim::start(config, ATT_MTU).expect("starting the simulator");
        let (down, mut up) = sim.split();
        let to: Arc<Mutex<Option<Sender<Vec<u8>>>>> = Arc::default();
        let sending = Arc::clone(&to);
        tokio::spawn(async move {
            while let Some(value) = up.notified().await {
                let to = sending.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(to) = to.as_ref() {
                    let _ = to.send(value);
                }
            }
        });
        let mut ports = Self::new(ch343(), true);
        ports.powered = Some(Powered { down, to });
        ports.plug();
        Arc::new(ports)
    }

    /// A port the device's CH343 is on, with nothing heard from behind it.
    pub fn silent() -> Arc<Self> {
        Self::offering(ch343(), false)
    }

    /// A port something other than a CH343 is on, as a node's own USB-C port is.
    pub fn other() -> Arc<Self> {
        Self::offering(candidate("usb:303a:1001", Some(0x303A), Some(0x1001), None), true)
    }

    /// A port with nothing on it until [`Self::plug`].
    pub fn empty() -> Arc<Self> {
        let ports = Self::bridge();
        ports.unplug();
        ports
    }

    fn offering(port: PortCandidate, answers: bool) -> Arc<Self> {
        let ports = Self::new(port, answers);
        ports.plug();
        Arc::new(ports)
    }

    fn new(port: PortCandidate, answers: bool) -> Self {
        Self {
            runtime: Handle::current(),
            port,
            answers,
            plugged: Mutex::default(),
            opens: AtomicUsize::new(0),
            deaf: Arc::default(),
            powered: None,
        }
    }

    /// The cable goes in: the port is offered.
    pub fn plug(&self) {
        *self.held() = Some(Arc::new(AtomicBool::new(true)));
    }

    /// The cable comes out: the port is offered no more, and what is open on it fails.
    pub fn unplug(&self) {
        if let Some(plugged) = self.held().take() {
            plugged.store(false, Ordering::Relaxed);
        }
    }

    /// Lose every write from now on: nothing sent reaches the device.
    pub fn deafen(&self) {
        self.deaf.store(true, Ordering::Relaxed);
    }

    /// How many times the port has been opened.
    pub fn opens(&self) -> usize {
        self.opens.load(Ordering::Relaxed)
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Option<Arc<AtomicBool>>> {
        self.plugged.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Ports for FakePorts {
    fn list(&self) -> Result<Vec<PortCandidate>, TransportError> {
        Ok(self.held().iter().map(|_| self.port.clone()).collect())
    }

    fn open(&self, candidate: &PortCandidate) -> Result<Box<dyn SerialPipe>, TransportError> {
        let Some(plugged) = self.held().clone() else {
            let source = std::io::Error::new(ErrorKind::NotFound, "nothing is plugged in");
            return Err(TransportError::open(candidate.path.clone(), &source));
        };
        self.opens.fetch_add(1, Ordering::Relaxed);
        if let Some(Powered { down, to }) = &self.powered {
            let (bytes, arrived) = channel();
            *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(bytes);
            let reader = Reader { arrived, left: Vec::new(), plugged: Arc::clone(&plugged) };
            let writer = Writer { down: down.clone(), plugged, deaf: Arc::clone(&self.deaf) };
            return Ok(Box::new(Pipe { reader, writer }));
        }
        let _inside = self.runtime.enter();
        let sim = WireSim::start(
            SimConfig { node_count: 3, speed: 10.0, ..Default::default() },
            ATT_MTU,
        )?;
        let (down, mut up) = sim.split();
        let (bytes, arrived) = channel();
        let answers = self.answers;
        self.runtime.spawn(async move {
            while let Some(value) = up.notified().await {
                if answers && bytes.send(value).is_err() {
                    return;
                }
            }
        });
        let reader = Reader { arrived, left: Vec::new(), plugged: Arc::clone(&plugged) };
        let writer = Writer { down, plugged, deaf: Arc::clone(&self.deaf) };
        Ok(Box::new(Pipe { reader, writer }))
    }
}

/// The device's CH343, as the phone lists it.
fn ch343() -> PortCandidate {
    candidate("usb:1a86:55d3", Some(CH343_VID), Some(CH343_PID), Some(SERIAL))
}

/// The error every read and write gives once the cable is out.
fn gone() -> std::io::Error {
    std::io::Error::new(ErrorKind::BrokenPipe, "the cable is out")
}

/// What the simulator sends, read as a port reads: blocking for at most [`READ_TIMEOUT`].
struct Reader {
    arrived: Receiver<Vec<u8>>,
    /// What the last read had no room for.
    left: Vec<u8>,
    plugged: Arc<AtomicBool>,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if !self.plugged.load(Ordering::Relaxed) {
            return Err(gone());
        }
        if self.left.is_empty() {
            self.left = self.arrived.recv_timeout(READ_TIMEOUT).map_err(|error| match error {
                RecvTimeoutError::Timeout => ErrorKind::TimedOut.into(),
                RecvTimeoutError::Disconnected => gone(),
            })?;
        }
        let n = buf.len().min(self.left.len());
        buf[..n].copy_from_slice(&self.left[..n]);
        self.left.drain(..n);
        Ok(n)
    }
}

struct Writer {
    down: WireDown,
    plugged: Arc<AtomicBool>,
    deaf: Arc<AtomicBool>,
}

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if !self.plugged.load(Ordering::Relaxed) {
            return Err(gone());
        }
        if !self.deaf.load(Ordering::Relaxed) {
            self.down.write(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Pipe {
    reader: Reader,
    writer: Writer,
}

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reader.read(buf)
    }
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.writer.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.writer.flush()
    }
}

impl SerialPipe for Pipe {
    fn split(self: Box<Self>) -> std::io::Result<SerialParts> {
        let Self { reader, writer } = *self;
        Ok(SerialParts {
            reader: Box::new(reader),
            writer: Box::new(writer),
            abort: Box::new(NoQueue),
        })
    }
}

/// A write never blocks here, so there is no queue to empty.
struct NoQueue;

impl Abort for NoQueue {
    fn clear_output(&mut self) {}
}
