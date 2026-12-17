//! A simulated bridge at the byte level, a release served on a local listener, and the fleet they
//! update, for a test's loopback radio and the smoke programs.
//!
//! `wartui_bridge::sim::WireSim` is the simulator's Bluetooth side: Down's writes in, Up's
//! notification values out. A test's [`RadioDriver`](crate::radio::RadioDriver), in Rust, Kotlin
//! or Swift, sends its writes here and pumps [`WireSim::notified`] into
//! [`Radio::notified`](crate::radio::Radio::notified), which puts the whole binding under test
//! with no hardware: the radio adapter, the Bluetooth driver and the app core.
//!
//! **UPDATE needs a fleet behind and a release to bring it up to date.** [`WireSim::start_behind`]
//! and `WartuiApp.startWithFleetBehind` run a fleet a minor version behind this build's nodes, and
//! [`ReleaseServer`] serves a release of this build's node image from `127.0.0.1`, so an update
//! runs end to end and reaches no real site. Behind the `testing` feature, which no shipped build
//! enables.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::Mutex;
use wartui_app::update::image::NodeImage;
use wartui_app::update::release::{NODE_APP_ASSET, SUMS};
use wartui_app::update::testing::fixture;
use wartui_bridge::sim::{self, SimConfig, WireDown, WireUp, minor_behind};
use wartui_proto::bus::{Board, NODE_VERSION};

use crate::runtime::runtime;

/// A fleet of `nodes` nodes a minor version behind this build's, sixty times real time so its
/// restart after an update passes quickly.
pub(crate) fn behind(nodes: u8) -> SimConfig {
    SimConfig {
        node_count: nodes,
        speed: 60.0,
        fleet_version: minor_behind(NODE_VERSION),
        ..SimConfig::default()
    }
}

/// A simulated bridge at the byte level, for a test's loopback radio.
#[derive(Debug, uniffi::Object)]
pub struct WireSim {
    /// The bridge's octets, which it advertises as its id.
    id: Vec<u8>,
    /// `None` when the simulator did not start: it takes nothing and notifies nothing.
    down: Option<WireDown>,
    up: Mutex<Option<WireUp>>,
}

#[uniffi::export]
impl WireSim {
    /// A simulated bridge with `nodes` nodes, behind a link whose ATT MTU is `mtu`.
    #[uniffi::constructor]
    #[must_use]
    pub fn start(nodes: u8, mtu: u16) -> Arc<Self> {
        Self::starting(SimConfig { node_count: nodes, ..SimConfig::default() }, mtu)
    }

    /// [`Self::start`], with every node a minor version behind this build's, so UPDATE offers
    /// to update them.
    #[uniffi::constructor]
    #[must_use]
    pub fn start_behind(nodes: u8, mtu: u16) -> Arc<Self> {
        Self::starting(behind(nodes), mtu)
    }

    /// The service data the bridge advertises under the id UUID.
    #[must_use]
    pub fn id(&self) -> Vec<u8> {
        self.id.clone()
    }

    /// One write to Down.
    pub fn write(&self, bytes: Vec<u8>) {
        if let Some(down) = &self.down {
            down.write(&bytes);
        }
    }

    /// The next notification's value from Up, or `None` once the bridge is gone.
    pub async fn notified(&self) -> Option<Vec<u8>> {
        self.up.lock().await.as_mut()?.notified().await
    }
}

impl WireSim {
    fn starting(config: SimConfig, mtu: u16) -> Arc<Self> {
        let _inside = runtime().enter();
        match sim::WireSim::start(config, mtu) {
            Ok(wire) => {
                let mac = wire.mac();
                let (down, up) = wire.split();
                let id = vec![mac[4], mac[5]];
                Arc::new(Self { id, down: Some(down), up: Mutex::new(Some(up)) })
            }
            Err(error) => {
                tracing::warn!(%error, "the simulator did not start");
                Arc::new(Self { id: Vec::new(), down: None, up: Mutex::new(None) })
            }
        }
    }
}

/// How long the release server waits on one request before it drops the connection.
const REQUEST_WAIT: Duration = Duration::from_secs(5);

/// A release served from `127.0.0.1`: `SHA256SUMS` and this build's node image, under one tag, for
/// as many requests as come. Any other path is answered 404. It stops serving when dropped.
#[derive(Debug, uniffi::Object)]
pub struct ReleaseServer {
    /// The base URL a release is fetched from.
    base: String,
    /// Where it listens and the flag that stops it, `None` when it did not start.
    serving: Option<(SocketAddr, Arc<AtomicBool>)>,
}

#[uniffi::export]
impl ReleaseServer {
    /// Serve the release `tag` on a free local port. A port that cannot be had is logged, and
    /// [`Self::base`] names one that refuses every request.
    #[uniffi::constructor]
    #[must_use]
    pub fn start(tag: String) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").and_then(|listener| {
            let at = listener.local_addr()?;
            Ok((listener, at))
        });
        let (listener, at) = match listener {
            Ok(bound) => bound,
            Err(error) => {
                tracing::warn!(%error, "the release server did not start");
                return Arc::new(Self { base: "http://127.0.0.1:9".to_owned(), serving: None });
            }
        };
        let stopping = Arc::new(AtomicBool::new(false));
        let files = release(&tag);
        let stop = Arc::clone(&stopping);
        runtime().spawn_blocking(move || serve(&listener, &files, &stop));
        Arc::new(Self { base: format!("http://{at}"), serving: Some((at, stopping)) })
    }

    /// The base URL a release is fetched from: `WartuiApp.startWithFleetBehind`'s
    /// `releases_base`.
    #[must_use]
    pub fn base(&self) -> String {
        self.base.clone()
    }
}

impl Drop for ReleaseServer {
    fn drop(&mut self) {
        if let Some((at, stopping)) = &self.serving {
            stopping.store(true, Ordering::Relaxed);
            // Wakes the accept, which then reads the flag.
            let _ = TcpStream::connect_timeout(at, REQUEST_WAIT);
        }
    }
}

/// The release `tag`'s files, by path: its `SHA256SUMS` and this build's node image.
fn release(tag: &str) -> Vec<(String, Vec<u8>)> {
    let image = fixture(Board::Esp32c5, &NODE_VERSION.to_string(), 0x1000);
    let sums = match NodeImage::parse(image.clone()) {
        Ok(parsed) => {
            let digest: String = parsed.sha256().iter().map(|byte| format!("{byte:02x}")).collect();
            format!("{digest}  {NODE_APP_ASSET}\n")
        }
        Err(error) => {
            tracing::warn!(%error, "the release's node image does not parse");
            String::new()
        }
    };
    vec![(format!("/{tag}/{SUMS}"), sums.into_bytes()), (format!("/{tag}/{NODE_APP_ASSET}"), image)]
}

/// Answer each request `listener` takes from `files` until `stopping` is set.
fn serve(listener: &TcpListener, files: &[(String, Vec<u8>)], stopping: &AtomicBool) {
    for stream in listener.incoming() {
        if stopping.load(Ordering::Relaxed) {
            return;
        }
        match stream {
            Ok(mut stream) => {
                if let Err(error) = answer(&mut stream, files) {
                    tracing::warn!(%error, "the release server dropped a request");
                }
            }
            Err(error) => tracing::warn!(%error, "the release server missed a connection"),
        }
    }
}

/// Answer the one request on `stream` with its file, or 404.
fn answer(stream: &mut TcpStream, files: &[(String, Vec<u8>)]) -> std::io::Result<()> {
    stream.set_read_timeout(Some(REQUEST_WAIT))?;
    let mut request = Vec::new();
    let mut buf = [0u8; 4096];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        request.extend_from_slice(&buf[..n]);
    }
    let line = String::from_utf8_lossy(&request).lines().next().unwrap_or("").to_owned();
    let path = line.split(' ').nth(1).unwrap_or("");
    let (status, body) = match files.iter().find(|(served, _)| served == path) {
        Some((_, body)) => ("200 OK", body.as_slice()),
        None => ("404 Not Found", &[][..]),
    };
    let head =
        format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)
}
