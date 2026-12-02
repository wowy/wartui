//! The phone's Bluetooth, asked of the terminal app over its socket.
//!
//! Android gives Bluetooth only to an app's process, so the terminal app runs the GATT client and
//! wartui drives it over a connection of its own on the app's socket: `RadioHello` first, then a
//! record per [`RadioDriver`] call one way, and a record per answer, sighting, notification and
//! drop the other. [`SocketDriver`] is that driver under `wartui_ffi::Radio`, the adapter the
//! phone app loads, so the bench runs the request table, the scan's bookkeeping and the
//! subscription's ordering the phone app will. The driver and its records go with the terminal
//! app.
//!
//! **Every call writes its record before it returns**, under one mutex, within
//! [`WRITE_WITHIN`]. `close`, `stop_scan` and `abandon` are fire-and-forget, and `main` closes
//! every link (`wartui_bridge::close_all`) and then shuts its runtime down, so a record queued for
//! a writer task could be lost as the process exits; a record already in the socket is not. A
//! write that fails shuts the socket down, since a frame cut part way leaves the app misreading
//! every one after it. A record that fits no frame fails its call alone: it is refused before
//! anything is written, so the socket stays whole.
//!
//! **Each connected peer's MTU is cached**, from the `Connected` outcome that answers its connect,
//! because [`RadioDriver::mtu`] answers at once and the app's stack learns the MTU only after the
//! connection. The cache is written before the completion is reported, so an `mtu()` read as soon
//! as the connect returns sees it. A peer leaves the cache on its drop and on `close`, and
//! `is_connected` reads it.
//!
//! **The socket's end closes every link.** The app reads it as "close every link", and wartui
//! reads it the same way: each peer it holds as connected drops, and each request outstanding
//! fails. One thread reads the app's records for the life of the process, in blocking `std` I/O,
//! since wartui's tokio carries no `net`; it never holds the state's lock while it reports to the
//! radio.

use std::collections::HashMap;
use std::io::{self, Write as _};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
#[cfg(target_os = "android")]
use std::sync::OnceLock;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use wartui_bridge::pipe::{RadioError, RadioErrorKind};
use wartui_ffi::{Completion, DriverError, Heard, Radio, RadioDriver, link_uuids};

use super::records::{Device, Outcome, RADIO_VERSION, Record, read_record, write_record};

/// The longest a write to the app may take.
pub const WRITE_WITHIN: Duration = Duration::from_secs(1);

/// The smallest ATT MTU, for a peer the app has reported none for.
const MIN_MTU: u16 = 23;

/// What every failure of the socket names.
const SOCKET: &str = "the wartui app's socket";

/// The terminal app's Bluetooth stack, over one connection to its socket.
#[derive(Debug)]
pub struct SocketDriver {
    stream: Mutex<UnixStream>,
    state: Arc<Mutex<State>>,
}

#[derive(Debug, Default)]
struct State {
    /// Each request written and not answered, with the peer a connect named.
    outstanding: HashMap<u64, Option<String>>,
    /// Each peer connected, with its ATT MTU.
    connected: HashMap<String, u16>,
    /// Why the socket ended, once it has.
    ended: Option<String>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    // Every write leaves the maps whole, so a panic elsewhere leaves nothing torn.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn failed(detail: impl Into<String>) -> DriverError {
    DriverError::Failed { detail: detail.into() }
}

impl SocketDriver {
    /// The radio over `stream`, a connection to the app's socket: says hello, and starts the
    /// thread that reads the app's records.
    ///
    /// # Errors
    /// When the hello cannot be written or the reader cannot start.
    pub fn over(stream: UnixStream) -> io::Result<Arc<Radio>> {
        Self::start(stream).map(|(radio, _)| radio)
    }

    /// [`Self::over`], and the driver under the radio.
    fn start(stream: UnixStream) -> io::Result<(Arc<Radio>, Arc<Self>)> {
        stream.set_write_timeout(Some(WRITE_WITHIN))?;
        let reader = stream.try_clone()?;
        let uuids = link_uuids();
        let hello = Record::RadioHello {
            version: RADIO_VERSION,
            service: uuids.service,
            up: uuids.up,
            down: uuids.down,
            id: uuids.id,
        };
        write_record(&mut &stream, &hello)?;
        let state = Arc::new(Mutex::new(State::default()));
        let driver = Arc::new(Self { stream: Mutex::new(stream), state: Arc::clone(&state) });
        let radio = Radio::new(Arc::clone(&driver) as Arc<dyn RadioDriver>);
        let weak = Arc::downgrade(&radio);
        std::thread::Builder::new()
            .name("app-radio".to_owned())
            .spawn(move || read(reader, &state, &weak))?;
        Ok((radio, driver))
    }

    /// The state, while the socket has not ended.
    fn live(&self) -> Result<MutexGuard<'_, State>, DriverError> {
        let state = lock(&self.state);
        if let Some(why) = &state.ended {
            return Err(failed(why.clone()));
        }
        Ok(state)
    }

    /// Write the request `request`, which `record` carries, noting it outstanding first, since
    /// its answer may arrive before the write returns.
    fn ask(&self, request: u64, peer: Option<&str>, record: &Record) -> Result<(), DriverError> {
        self.live()?.outstanding.insert(request, peer.map(str::to_owned));
        let sent = self.send(record);
        if sent.is_err() {
            lock(&self.state).outstanding.remove(&request);
        }
        sent
    }

    /// Write `record`, which nothing answers.
    fn tell(&self, record: &Record) -> Result<(), DriverError> {
        drop(self.live()?);
        self.send(record)
    }

    fn send(&self, record: &Record) -> Result<(), DriverError> {
        let frame = record.encode().map_err(|error| failed(format!("{SOCKET}: {error}")))?;
        let mut stream = self.stream.lock().unwrap_or_else(PoisonError::into_inner);
        stream.write_all(&frame).map_err(|error| {
            // The reader reads the shutdown as the socket's end.
            let _ = stream.shutdown(Shutdown::Both);
            failed(format!("{SOCKET}: {error}"))
        })
    }
}

impl RadioDriver for SocketDriver {
    fn pairs_on_connect(&self) -> Result<bool, DriverError> {
        Ok(true)
    }

    fn recall(&self, request: u64, key: String) -> Result<(), DriverError> {
        self.ask(request, None, &Record::Recall { request, key })
    }

    fn known(&self, request: u64) -> Result<(), DriverError> {
        self.ask(request, None, &Record::Known { request })
    }

    fn start_scan(&self, request: u64) -> Result<(), DriverError> {
        self.ask(request, None, &Record::StartScan { request })
    }

    fn stop_scan(&self) -> Result<(), DriverError> {
        self.tell(&Record::StopScan)
    }

    fn connect(&self, request: u64, peer: String) -> Result<(), DriverError> {
        self.ask(request, Some(&peer), &Record::Connect { request, peer: peer.clone() })
    }

    fn abandon(&self, peer: String) -> Result<(), DriverError> {
        self.tell(&Record::Abandon { peer })
    }

    fn discover(&self, request: u64, peer: String) -> Result<(), DriverError> {
        self.ask(request, None, &Record::Discover { request, peer })
    }

    fn subscribe(&self, request: u64, peer: String) -> Result<(), DriverError> {
        self.ask(request, None, &Record::Subscribe { request, peer })
    }

    fn mtu(&self, peer: String) -> Result<u16, DriverError> {
        Ok(self.live()?.connected.get(&peer).copied().unwrap_or(MIN_MTU))
    }

    fn write(
        &self,
        request: u64,
        peer: String,
        bytes: Vec<u8>,
        with_response: bool,
    ) -> Result<(), DriverError> {
        self.ask(request, None, &Record::Write { request, peer, with_response, bytes })
    }

    fn is_connected(&self, peer: String) -> Result<bool, DriverError> {
        Ok(self.live()?.connected.contains_key(&peer))
    }

    fn close(&self, peer: String, unsubscribe: bool) -> Result<(), DriverError> {
        self.live()?.connected.remove(&peer);
        self.tell(&Record::Close { peer, unsubscribe })
    }
}

/// Read the app's records from `stream` until the socket ends, reporting each to `radio`, then
/// end every link and request.
fn read(mut stream: UnixStream, state: &Mutex<State>, radio: &Weak<Radio>) {
    let why = loop {
        let record = match read_record(&mut stream) {
            Ok(record) => record,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                break "closed".to_owned();
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                break format!("sent a record that does not decode: {error}");
            }
            Err(error) => break format!("failed: {error}"),
        };
        if let Err(why) = deliver(state, radio, record) {
            break why;
        }
    };
    let text = format!("{SOCKET} {why}");
    tracing::info!(%text, "the app's radio ended");
    end(state, radio, &text);
}

/// Report one of the app's records to `radio`: an error for one that is not the radio's.
fn deliver(state: &Mutex<State>, radio: &Weak<Radio>, record: Record) -> Result<(), String> {
    // A radio dropped has no one to report to.
    let Some(radio) = radio.upgrade() else { return Ok(()) };
    match record {
        Record::Completed { request, outcome } => {
            {
                let mut state = lock(state);
                let asked = state.outstanding.remove(&request);
                if let (Some(Some(peer)), Outcome::Connected { mtu, .. }) = (asked, &outcome) {
                    state.connected.insert(peer, (*mtu).max(MIN_MTU));
                }
            }
            radio.completed(request, completion(outcome));
        }
        Record::Heard(device) => radio.heard(heard(device)),
        Record::Notified { peer, bytes } => radio.notified(peer, bytes),
        Record::Dropped { peer, kind, text } => {
            lock(state).connected.remove(&peer);
            radio.dropped(peer, RadioError::new(kind, text));
        }
        other @ (Record::UsbOpen { .. }
        | Record::RadioHello { .. }
        | Record::Recall { .. }
        | Record::Known { .. }
        | Record::StartScan { .. }
        | Record::StopScan
        | Record::Connect { .. }
        | Record::Abandon { .. }
        | Record::Discover { .. }
        | Record::Subscribe { .. }
        | Record::Write { .. }
        | Record::Close { .. }
        | Record::UsbGranted
        | Record::UsbRefused { .. }) => {
            return Err(format!("sent a record of type {:#04x}, not the radio's", other.kind()));
        }
    }
    Ok(())
}

/// The socket ended, as `text` says: drop every peer connected and fail every request
/// outstanding, and fail every call from now on.
fn end(state: &Mutex<State>, radio: &Weak<Radio>, text: &str) {
    let (connected, outstanding) = {
        let mut state = lock(state);
        state.ended = Some(text.to_owned());
        (std::mem::take(&mut state.connected), std::mem::take(&mut state.outstanding))
    };
    let Some(radio) = radio.upgrade() else { return };
    for peer in connected.into_keys() {
        radio.dropped(peer, RadioError::new(RadioErrorKind::Disconnected, text));
    }
    for request in outstanding.into_keys() {
        let error = RadioError::new(RadioErrorKind::Other, text);
        radio.completed(request, Completion::Failed { error });
    }
}

fn completion(outcome: Outcome) -> Completion {
    match outcome {
        Outcome::Done => Completion::Done,
        Outcome::Recalled { known } => Completion::Recalled { known },
        Outcome::Known { devices } => {
            Completion::Known { bridges: devices.into_iter().map(heard).collect() }
        }
        Outcome::Connected { made, mtu: _ } => Completion::Connected { made },
        Outcome::Failed { kind, text } => Completion::Failed { error: RadioError::new(kind, text) },
    }
}

fn heard(Device { peer, id, name, live }: Device) -> Heard {
    Heard { peer, id, name, live }
}

/// The radio over the app's socket, connected on first use and kept for the process: `None`
/// when no socket is named, else the radio or why the socket could not be reached.
#[cfg(target_os = "android")]
pub fn radio() -> Option<Result<Arc<Radio>, String>> {
    static RADIO: OnceLock<Option<Result<Arc<Radio>, String>>> = OnceLock::new();
    RADIO
        .get_or_init(|| {
            let socket = super::path()?;
            let radio = UnixStream::connect(&socket).and_then(SocketDriver::over);
            Some(radio.map_err(|error| format!("{SOCKET} {}: {error}", socket.display())))
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use futures_util::StreamExt as _;
    use futures_util::stream::BoxStream;
    use tokio::runtime::Handle;
    use tokio::time::timeout;
    use wartui_bridge::LinkEvent;
    use wartui_bridge::ble::BleTransport;
    use wartui_bridge::pipe::{self, Connection, Incoming, RadioError, RadioErrorKind};
    use wartui_ffi::{Radio, RadioDriver, WireSim, link_uuids};

    use super::SocketDriver;
    use crate::app_socket::records::{
        Device, Outcome, RADIO_VERSION, Record, read_record, write_record,
    };

    /// The longest any wait takes before the test fails rather than hangs.
    const WAIT: Duration = Duration::from_secs(15);

    const PEER: &str = "02:00:5E:10:44:C0";

    /// A radio over one end of a socket pair, its driver, and the app's end, read past the hello.
    fn started() -> (Arc<Radio>, Arc<SocketDriver>, UnixStream) {
        let (ours, mut app) = UnixStream::pair().unwrap();
        app.set_read_timeout(Some(WAIT)).unwrap();
        let (radio, driver) = SocketDriver::start(ours).unwrap();
        assert!(matches!(read_record(&mut app).unwrap(), Record::RadioHello { .. }));
        (radio, driver, app)
    }

    /// The next record at the app's end, which must already be there.
    fn already_written(app: &UnixStream) -> Record {
        app.set_nonblocking(true).unwrap();
        let record = read_record(&mut &*app).expect("written before the call returned");
        app.set_nonblocking(false).unwrap();
        record
    }

    /// Wait until `done` holds, within [`WAIT`].
    fn until(mut done: impl FnMut() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < WAIT, "not in time");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn answer(app: &mut UnixStream, request: u64, outcome: Outcome) {
        write_record(app, &Record::Completed { request, outcome }).unwrap();
    }

    /// A link to [`PEER`] through `radio`, the app answering its connect with `mtu`.
    async fn connected(radio: &Arc<Radio>, app: &mut UnixStream, mtu: u16) -> Box<dyn Connection> {
        let connector = Arc::clone(radio);
        let connecting = tokio::spawn(async move { pipe::Radio::connect(&*connector, PEER).await });
        let Record::Connect { request, peer } = read_record(app).unwrap() else {
            panic!("not a connect")
        };
        assert_eq!(peer, PEER);
        answer(app, request, Outcome::Connected { made: true, mtu });
        let connected = timeout(WAIT, connecting).await.expect("in time").expect("no panic");
        connected.expect("connected").connection
    }

    /// A link to [`PEER`] subscribed to, and its stream.
    async fn subscribed(
        radio: &Arc<Radio>,
        app: &mut UnixStream,
    ) -> (Box<dyn Connection>, BoxStream<'static, Incoming>) {
        let connection = connected(radio, app, 185).await;
        let subscribing = tokio::spawn(async move {
            let mut connection = connection;
            let incoming = connection.subscribe().await;
            (connection, incoming)
        });
        let Record::Subscribe { request, .. } = read_record(app).unwrap() else {
            panic!("not a subscription")
        };
        answer(app, request, Outcome::Done);
        let (connection, incoming) =
            timeout(WAIT, subscribing).await.expect("in time").expect("no panic");
        (connection, incoming.expect("subscribed"))
    }

    fn socket_text(error: &RadioError) -> bool {
        error.text.contains("the wartui app's socket")
    }

    #[test]
    fn socket_driver_sends_hello_first_when_started() {
        let (ours, mut app) = UnixStream::pair().unwrap();
        app.set_read_timeout(Some(WAIT)).unwrap();
        let _radio = SocketDriver::over(ours).unwrap();
        let uuids = link_uuids();
        let hello = Record::RadioHello {
            version: RADIO_VERSION,
            service: uuids.service,
            up: uuids.up,
            down: uuids.down,
            id: uuids.id,
        };
        assert_eq!(read_record(&mut app).unwrap(), hello);
    }

    #[test]
    fn socket_driver_writes_request_before_returning_when_called() {
        let (_radio, driver, app) = started();
        driver.connect(7, PEER.to_owned()).unwrap();
        assert_eq!(already_written(&app), Record::Connect { request: 7, peer: PEER.to_owned() });
        driver.write(8, PEER.to_owned(), vec![1, 2], false).unwrap();
        let write = Record::Write {
            request: 8,
            peer: PEER.to_owned(),
            with_response: false,
            bytes: vec![1, 2],
        };
        assert_eq!(already_written(&app), write);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn socket_driver_answers_mtu_from_connect_completion_when_asked() {
        let (radio, driver, mut app) = started();
        let connection = connected(&radio, &mut app, 185).await;
        assert_eq!(connection.mtu(), 185);
        assert_eq!(driver.mtu(PEER.to_owned()).unwrap(), 185);
        assert!(driver.is_connected(PEER.to_owned()).unwrap());
    }

    #[test]
    fn socket_driver_reads_minimum_mtu_when_peer_never_connected() {
        let (_radio, driver, _app) = started();
        assert_eq!(driver.mtu(PEER.to_owned()).unwrap(), 23);
        assert!(!driver.is_connected(PEER.to_owned()).unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn socket_driver_reports_disconnected_when_drop_record_arrives() {
        let (radio, driver, mut app) = started();
        let (_connection, mut incoming) = subscribed(&radio, &mut app).await;
        let dropped = Record::Dropped {
            peer: PEER.to_owned(),
            kind: RadioErrorKind::Disconnected,
            text: "the link dropped".to_owned(),
        };
        write_record(&mut app, &dropped).unwrap();
        let read = timeout(WAIT, incoming.next()).await.expect("in time");
        let gone = RadioError::new(RadioErrorKind::Disconnected, "the link dropped");
        assert_eq!(read, Some(Incoming::Dropped(gone)));
        assert!(!driver.is_connected(PEER.to_owned()).unwrap());
        assert_eq!(driver.mtu(PEER.to_owned()).unwrap(), 23);
    }

    #[test]
    fn socket_driver_writes_close_before_returning_when_closed() {
        let (_radio, driver, mut app) = started();
        driver.connect(1, PEER.to_owned()).unwrap();
        assert!(matches!(read_record(&mut app).unwrap(), Record::Connect { request: 1, .. }));
        answer(&mut app, 1, Outcome::Connected { made: true, mtu: 185 });
        until(|| driver.is_connected(PEER.to_owned()).unwrap());

        driver.close(PEER.to_owned(), true).unwrap();
        let close = Record::Close { peer: PEER.to_owned(), unsubscribe: true };
        assert_eq!(already_written(&app), close);
        assert!(!driver.is_connected(PEER.to_owned()).unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn socket_driver_fails_outstanding_requests_when_socket_closes() {
        let (radio, _driver, mut app) = started();
        let asker = Arc::clone(&radio);
        let listing = tokio::spawn(async move { pipe::Radio::known(&*asker).await });
        assert!(matches!(read_record(&mut app).unwrap(), Record::Known { .. }));
        drop(app);
        let listed = timeout(WAIT, listing).await.expect("in time").expect("no panic");
        let error = listed.unwrap_err();
        assert_eq!(error.kind, RadioErrorKind::Other);
        assert!(socket_text(&error), "{error}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn socket_driver_drops_connected_peers_when_socket_closes() {
        let (radio, _driver, mut app) = started();
        let (_connection, mut incoming) = subscribed(&radio, &mut app).await;
        drop(app);
        let read = timeout(WAIT, incoming.next()).await.expect("in time");
        let Some(Incoming::Dropped(error)) = read else { panic!("not a drop: {read:?}") };
        assert_eq!(error.kind, RadioErrorKind::Disconnected);
        assert!(socket_text(&error), "{error}");
        assert_eq!(timeout(WAIT, incoming.next()).await.expect("in time"), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn socket_driver_fails_write_and_keeps_socket_when_record_fits_no_frame() {
        let (radio, driver, mut app) = started();
        let Err(wartui_ffi::DriverError::Failed { detail }) =
            driver.write(1, PEER.to_owned(), vec![0; 65_535], false)
        else {
            panic!("a record that fits no frame was sent")
        };
        assert!(detail.contains("fits no frame"), "{detail}");
        // The refused request waits on no answer.
        assert!(super::lock(&driver.state).outstanding.is_empty());
        // The socket is whole: the next request reaches the app and is answered.
        let asker = Arc::clone(&radio);
        let listing = tokio::spawn(async move { pipe::Radio::known(&*asker).await });
        let Record::Known { request } = read_record(&mut app).unwrap() else {
            panic!("not a listing")
        };
        answer(&mut app, request, Outcome::Known { devices: vec![] });
        let listed = timeout(WAIT, listing).await.expect("in time").expect("no panic");
        assert_eq!(listed.unwrap(), vec![]);
    }

    #[test]
    fn socket_driver_fails_call_when_socket_has_closed() {
        let (_radio, driver, app) = started();
        drop(app);
        // `is_connected` writes nothing, so it fails only once the reader has read the end.
        until(|| driver.is_connected(PEER.to_owned()).is_err());
        let Err(wartui_ffi::DriverError::Failed { detail }) = driver.known(1) else {
            panic!("a call after the socket's end succeeded")
        };
        assert!(detail.contains("the wartui app's socket closed"), "{detail}");
        assert!(driver.close(PEER.to_owned(), false).is_err());
    }

    /// The app's end over a simulated bridge: it answers each request as a phone's stack does,
    /// hears `sim` on a scan, and pumps its notifications once subscribed.
    fn simulated_app(app: UnixStream, sim: Arc<WireSim>, tasks: Handle) {
        let writer = Arc::new(Mutex::new(app.try_clone().unwrap()));
        let send = move |writer: &Mutex<UnixStream>, record: &Record| {
            let mut stream = writer.lock().unwrap_or_else(PoisonError::into_inner);
            write_record(&mut *stream, record).is_ok()
        };
        std::thread::spawn(move || {
            let mut reader = app;
            let mut pumping = false;
            while let Ok(record) = read_record(&mut reader) {
                let done = |request| Record::Completed { request, outcome: Outcome::Done };
                let replies = match record {
                    Record::RadioHello { .. }
                    | Record::StopScan
                    | Record::Abandon { .. }
                    | Record::Close { .. } => vec![],
                    Record::Recall { request, .. } => {
                        let outcome = Outcome::Recalled { known: false };
                        vec![Record::Completed { request, outcome }]
                    }
                    Record::Known { request } => {
                        let outcome = Outcome::Known { devices: vec![] };
                        vec![Record::Completed { request, outcome }]
                    }
                    Record::StartScan { request } => {
                        let device = Device {
                            peer: PEER.to_owned(),
                            id: Some(sim.id()),
                            name: None,
                            live: true,
                        };
                        vec![done(request), Record::Heard(device)]
                    }
                    Record::Connect { request, .. } => {
                        let outcome = Outcome::Connected { made: true, mtu: 185 };
                        vec![Record::Completed { request, outcome }]
                    }
                    Record::Discover { request, .. } => vec![done(request)],
                    Record::Subscribe { request, peer } => {
                        if !pumping {
                            pumping = true;
                            let (sim, tasks, writer) =
                                (Arc::clone(&sim), tasks.clone(), Arc::clone(&writer));
                            std::thread::spawn(move || {
                                while let Some(bytes) = tasks.block_on(sim.notified()) {
                                    let notified = Record::Notified { peer: peer.clone(), bytes };
                                    if !send(&writer, &notified) {
                                        return;
                                    }
                                }
                            });
                        }
                        vec![done(request)]
                    }
                    Record::Write { request, bytes, .. } => {
                        sim.write(bytes);
                        vec![done(request)]
                    }
                    other => panic!("the app was sent {other:?}"),
                };
                for reply in &replies {
                    if !send(&writer, reply) {
                        return;
                    }
                }
            }
        });
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn socket_radio_reaches_ready_when_app_end_is_a_simulated_bridge() {
        let (ours, app) = UnixStream::pair().unwrap();
        let sim = WireSim::start(3, 185);
        let id = sim.id();
        simulated_app(app, sim, Handle::current());
        let radio = SocketDriver::over(ours).unwrap();
        let mut link = BleTransport::new(radio).start().unwrap();
        let ready = async {
            loop {
                match link.recv().await {
                    Some(LinkEvent::Connected(info)) => return info,
                    Some(_) => {}
                    None => panic!("the link ended"),
                }
            }
        };
        let info = timeout(WAIT, ready).await.expect("the bridge's Ready in time");
        assert_eq!(info.mac[4..], id[..]);
        link.close().await;
    }
}
