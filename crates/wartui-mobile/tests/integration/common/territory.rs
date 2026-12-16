//! A local WDGWars for the map's territory tests: it answers each territory request with no held
//! cell, records what was asked and with which key, can fail a request with a chosen status, and can hold each answer
//! until the test releases it. No test reaches the real site.
//!
//! It also seeds the territory cache with tiles fetched at a chosen time, and reads it back.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wartui_app::upload::Endpoints;
use wartui_core::territory::{Bounds, Grid, Reader, Region, Territories, Tile};

use super::NOWHERE;

/// An answer that holds no cell, on the site's 0.02° grid.
const EMPTY: &str = r#"{"ok":true,"grid_lat":0.02,"grid_lng":0.02,"grid_through":"2026-01-01 00:00:00","gangs":{},"cells":[]}"#;

/// How long, in real time, a wait for a request may take.
const ARRIVES_WITHIN: Duration = Duration::from_secs(20);

/// The site's state, shared with its threads.
#[derive(Default)]
struct Shared {
    /// Each request's target, path and query, in order of arrival.
    targets: Mutex<Vec<String>>,
    /// Each request's `X-API-Key`, in order of arrival.
    keys: Mutex<Vec<String>>,
    /// The statuses the next requests answer with; `200 OK` once it is empty.
    statuses: Mutex<VecDeque<&'static str>>,
    /// Each answer waits for a release.
    holding: bool,
    /// Releases not yet taken.
    released: Mutex<u32>,
    wake: Condvar,
    stop: AtomicBool,
}

/// A local WDGWars on a free port.
pub struct Site {
    base: String,
    shared: Arc<Shared>,
}

impl Site {
    /// A site that answers each request at once.
    pub fn answering() -> Self {
        Self::start(false)
    }

    /// A site that holds each answer until [`Self::release`].
    pub fn holding() -> Self {
        Self::start(true)
    }

    fn start(holding: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        listener.set_nonblocking(true).expect("a listener that does not block");
        let base = format!("http://{}", listener.local_addr().expect("its address"));
        let shared = Arc::new(Shared { holding, ..Shared::default() });
        let accepting = Arc::clone(&shared);
        std::thread::spawn(move || {
            while !accepting.stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let shared = Arc::clone(&accepting);
                        std::thread::spawn(move || answer(stream, &shared));
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => panic!("accepting: {error}"),
                }
            }
        });
        Self { base, shared }
    }

    /// Where an app reaches it, as WDGWars. WiGLE is nowhere.
    pub fn endpoints(&self) -> Endpoints {
        Endpoints { wdgwars: self.base.clone(), wigle: NOWHERE.to_owned() }
    }

    /// Answer the next request not yet answered with `status`.
    pub fn fail_next(&self, status: &'static str) {
        lock(&self.shared.statuses).push_back(status);
    }

    /// Let one held answer go.
    pub fn release(&self) {
        *lock(&self.shared.released) += 1;
        self.shared.wake.notify_all();
    }

    /// Each request's `bbox`, in order of arrival.
    pub fn boxes(&self) -> Vec<String> {
        lock(&self.shared.targets)
            .iter()
            .map(|target| {
                let (_, query) = target.split_once("bbox=").expect("a bbox");
                query.split('&').next().unwrap_or_default().to_owned()
            })
            .collect()
    }

    /// Each request's key, in order of arrival.
    pub fn keys(&self) -> Vec<String> {
        lock(&self.shared.keys).clone()
    }

    /// How many requests have arrived.
    pub fn asked(&self) -> usize {
        lock(&self.shared.targets).len()
    }

    /// Wait, in real time, until `n` requests have arrived. A waiting test never moves the paused
    /// clock: it stands still while a blocking task runs.
    pub async fn until_asked(&self, n: usize) {
        let deadline = std::time::Instant::now() + ARRIVES_WITHIN;
        while self.asked() < n {
            assert!(std::time::Instant::now() < deadline, "{} of {n} requests", self.asked());
            tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(5)))
                .await
                .expect("a pause");
        }
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        *lock(&self.shared.released) = u32::MAX;
        self.shared.wake.notify_all();
    }
}

/// Read one request's head, record its target, and answer it, once released when holding.
fn answer(mut stream: TcpStream, shared: &Shared) {
    stream.set_nonblocking(false).expect("a stream that blocks");
    let mut head = Vec::new();
    let mut buf = [0u8; 4096];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let target = head.split_whitespace().nth(1).unwrap_or_default().to_owned();
    let key = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("x-api-key").then(|| value.trim().to_owned())
    });
    // The key first: a test reads it once the target has arrived.
    lock(&shared.keys).push(key.unwrap_or_default());
    lock(&shared.targets).push(target);
    let status = lock(&shared.statuses).pop_front().unwrap_or("200 OK");
    if shared.holding {
        let mut released = lock(&shared.released);
        while *released == 0 {
            released = shared.wake.wait(released).unwrap_or_else(PoisonError::into_inner);
        }
        *released = released.saturating_sub(1);
    }
    let body = if status == "200 OK" { EMPTY } else { r#"{"ok":false}"# };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    // A canceled fetch may have hung up.
    let _ = stream.write_all(response.as_bytes());
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The territory cache an app with its files in `dir` keeps.
pub fn cache(dir: &Path) -> PathBuf {
    dir.join("data").join("territories.db")
}

/// The wall clock in Unix seconds, which a fetch stamps its tiles with.
pub fn unix_now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).expect("a clock after 1970");
    i64::try_from(since.as_secs()).expect("seconds that fit")
}

/// Store the tiles of `region` in the cache at `path`, holding no cell, as fetched at
/// `fetched_at` (Unix seconds).
pub fn seed(path: &Path, region: Region, fetched_at: i64) {
    std::fs::create_dir_all(path.parent().expect("a directory")).expect("creating it");
    let mut territories = Territories::open(path).expect("the cache opens");
    let import = territories.import(region).expect("an import");
    let grid = Grid {
        through: "2026-01-01 00:00:00".to_owned(),
        fetched_at,
        lat_step: 20_000,
        lng_step: 20_000,
    };
    import.finish(&grid).expect("the import commits");
}

/// The tiles stored in the cache at `path` that meet the box, in degrees.
pub fn stored(path: &Path, south: f64, west: f64, north: f64, east: f64) -> Vec<Tile> {
    let bounds = Bounds::from_degrees(south, west, north, east).expect("a box");
    Reader::open(path).expect("the cache reads").tiles_in(bounds).expect("its tiles")
}
