//! Synthetic street tiles, written by a small MVT encoder here, so no test or render reads a real
//! map tile, and a local listener that serves them. OpenStreetMap's data comes under the ODbL, and
//! nothing here asks a real host.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use wartui_pager::map::Camera;
use wartui_pager::streets::{Streets, TileId, cache, cover, read};

/// A tile's side in its own units, MVT's default.
pub const EXTENT: u32 = 4096;

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7F) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn key(out: &mut Vec<u8>, field: u64, wire: u64) {
    varint(out, (field << 3) | wire);
}

fn delimited(out: &mut Vec<u8>, field: u64, bytes: &[u8]) {
    key(out, field, 2);
    varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn packed(out: &mut Vec<u8>, field: u64, values: &[u32]) {
    let mut inner = Vec::new();
    for &v in values {
        varint(&mut inner, u64::from(v));
    }
    delimited(out, field, &inner);
}

const fn zigzag(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

/// A feature's geometry, in a tile's units.
#[derive(Debug, Clone)]
pub enum Geometry {
    /// Lines, each its points.
    Lines(Vec<Vec<(i32, i32)>>),
    /// Rings, each its points, not repeating the first: each exterior followed by its holes.
    Rings(Vec<Vec<(i32, i32)>>),
}

/// MVT's commands for `geometry`.
#[must_use]
pub fn commands(geometry: &Geometry) -> Vec<u32> {
    let (parts, close) = match geometry {
        Geometry::Lines(parts) => (parts, false),
        Geometry::Rings(parts) => (parts, true),
    };
    let mut out = Vec::new();
    let (mut x, mut y) = (0, 0);
    for part in parts {
        for (i, &(px, py)) in part.iter().enumerate() {
            if i == 0 {
                out.push((1 << 3) | 1);
            } else if i == 1 {
                out.push(((part.len() as u32 - 1) << 3) | 2);
            }
            out.push(zigzag(px - x));
            out.push(zigzag(py - y));
            (x, y) = (px, py);
        }
        if close {
            out.push((1 << 3) | 7);
        }
    }
    out
}

/// A tag's value.
#[derive(Debug, Clone, Copy)]
pub enum Value {
    /// A `string_value`.
    Text(&'static str),
    /// An `int_value`.
    Int(i64),
}

/// A feature: its tags and its geometry.
#[derive(Debug, Clone)]
pub struct Feature {
    /// Its tags.
    pub tags: Vec<(&'static str, Value)>,
    /// Its geometry.
    pub geometry: Geometry,
}

impl Feature {
    /// A line feature of road class `class`.
    #[must_use]
    pub fn road(class: &'static str, line: Vec<(i32, i32)>) -> Self {
        Self { tags: vec![("class", Value::Text(class))], geometry: Geometry::Lines(vec![line]) }
    }
}

/// A layer named `name` holding `features`, as a `Layer` message, its keys and values shared.
#[must_use]
pub fn layer(name: &str, features: &[Feature]) -> Vec<u8> {
    let mut keys: Vec<&str> = Vec::new();
    let mut values: Vec<String> = Vec::new();
    let mut value_bytes: Vec<Vec<u8>> = Vec::new();
    let mut out = Vec::new();
    key(&mut out, 15, 0);
    varint(&mut out, 2);
    delimited(&mut out, 1, name.as_bytes());
    for feature in features {
        let mut tags = Vec::new();
        for &(k, v) in &feature.tags {
            let ki = keys.iter().position(|&known| known == k).unwrap_or_else(|| {
                keys.push(k);
                keys.len() - 1
            });
            let (id, bytes) = match v {
                Value::Text(text) => {
                    let mut bytes = Vec::new();
                    delimited(&mut bytes, 1, text.as_bytes());
                    (format!("s{text}"), bytes)
                }
                Value::Int(n) => {
                    let mut bytes = Vec::new();
                    key(&mut bytes, 4, 0);
                    varint(&mut bytes, n as u64);
                    (format!("i{n}"), bytes)
                }
            };
            let vi = values.iter().position(|known| *known == id).unwrap_or_else(|| {
                values.push(id);
                value_bytes.push(bytes);
                values.len() - 1
            });
            tags.extend([ki as u32, vi as u32]);
        }
        let mut message = Vec::new();
        key(&mut message, 1, 0);
        varint(&mut message, 1);
        packed(&mut message, 2, &tags);
        key(&mut message, 3, 0);
        varint(&mut message, if matches!(feature.geometry, Geometry::Rings(_)) { 3 } else { 2 });
        packed(&mut message, 4, &commands(&feature.geometry));
        delimited(&mut out, 2, &message);
    }
    for k in keys {
        delimited(&mut out, 3, k.as_bytes());
    }
    for bytes in value_bytes {
        delimited(&mut out, 4, &bytes);
    }
    key(&mut out, 5, 0);
    varint(&mut out, u64::from(EXTENT));
    out
}

/// A tile holding `layers`, each a [`layer`]'s message.
#[must_use]
pub fn tile(layers: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for layer in layers {
        delimited(&mut out, 3, layer);
    }
    out
}

/// `body` gzipped.
#[must_use]
pub fn gzipped(body: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(body).unwrap();
    encoder.finish().unwrap()
}

/// A small deterministic generator.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: i32) -> i32 {
        (self.next() % n as u64) as i32
    }
}

/// A wandering line across the tile from `(x, y)` heading `(dx, dy)` per step, with jitter.
fn wander(
    rng: &mut Rng,
    (mut x, mut y): (i32, i32),
    (dx, dy): (i32, i32),
    steps: usize,
) -> Vec<(i32, i32)> {
    let mut line = vec![(x, y)];
    for _ in 0..steps {
        x += dx + rng.below(41) - 20;
        y += dy + rng.below(41) - 20;
        line.push((x, y));
    }
    line
}

/// The road classes and how many lines of each a synthetic tile holds, and each line's step.
const CLASSES: [(&str, usize); 9] = [
    ("motorway", 2),
    ("trunk", 2),
    ("primary", 4),
    ("secondary", 6),
    ("tertiary", 8),
    ("rail", 2),
    ("minor", 40),
    ("service", 16),
    ("track", 6),
];

/// A synthetic street tile, as a town's might be: a lake with an island, a river, a tunneled
/// stream's water that the map skips, and roads of every class, wandering across it. `seed`
/// varies it, so neighbors differ. `dense` holds three times the roads, as a city's center.
#[must_use]
pub fn street_tile(seed: u64, dense: bool) -> Vec<u8> {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed.wrapping_mul(0x2545_F491_4F6C_DD1D));
    let lake = vec![(900, 900), (2200, 700), (2600, 1500), (1900, 2300), (1000, 2000)];
    let island = vec![(1500, 1300), (1500, 1700), (1900, 1700), (1900, 1300)];
    let river = vec![(-64, 3000), (4160, 3300), (4160, 3500), (-64, 3200)];
    let tunnel = vec![(3000, 100), (3400, 100), (3400, 500), (3000, 500)];
    let water = layer(
        "water",
        &[
            Feature {
                tags: vec![("class", Value::Text("lake"))],
                geometry: Geometry::Rings(vec![lake, island]),
            },
            Feature {
                tags: vec![("class", Value::Text("river"))],
                geometry: Geometry::Rings(vec![river]),
            },
            Feature {
                tags: vec![("brunnel", Value::Text("tunnel")), ("intermittent", Value::Int(1))],
                geometry: Geometry::Rings(vec![tunnel]),
            },
        ],
    );
    let waterways: Vec<Feature> = (0..3)
        .map(|i| Feature {
            tags: vec![("class", Value::Text("stream"))],
            geometry: Geometry::Lines(vec![wander(&mut rng, (200 + i * 1200, -64), (10, 100), 42)]),
        })
        .collect();
    let mut roads = Vec::new();
    let times = if dense { 3 } else { 1 };
    for (class, count) in CLASSES {
        for i in 0..count * times {
            let across = (i % 2) == 0;
            let (at, drift) = (rng.below(4096), rng.below(61) - 30);
            let line = if across {
                wander(&mut rng, (-64, at), (160, drift), 27)
            } else {
                wander(&mut rng, (at, -64), (drift, 160), 27)
            };
            roads.push(Feature::road(class, line));
        }
    }
    tile(&[water, layer("waterway", &waterways), layer("transportation", &roads)])
}

/// The Streets overlay on a Map whose screen's tiles are each `street_tile`, saved in `dir` and
/// read as the loop would.
pub fn streets_read(dir: &Path, camera: &Camera, dense: bool) -> Streets {
    let now = SystemTime::now();
    for placed in cover(camera) {
        let TileId { x, y, .. } = placed.tile;
        let body = street_tile(u64::from(x) << 32 | u64::from(y), dense);
        cache::save(dir, placed.tile, &gzipped(&body), now).expect("a saved tile");
    }
    let mut streets = Streets::new(true);
    streets.open();
    while let Some(tile) = streets.camera(camera) {
        streets.read(read(dir, tile, now));
    }
    streets
}

/// One response: its status line's tail, extra headers (each ending `\r\n`) and body.
pub type Response = (&'static str, String, Vec<u8>);

/// A listener on a free local port that answers one request per response `answers` builds from
/// its base URL, in turn, and hands back each request's head.
pub fn serve(
    answers: impl FnOnce(&str) -> Vec<Response>,
) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let base = format!("http://{}", listener.local_addr().expect("an address"));
    let responses = answers(&base);
    let handle = std::thread::spawn(move || {
        responses
            .into_iter()
            .map(|(status, headers, body)| {
                let (mut stream, _) = listener.accept().expect("a request");
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut buf).expect("the request");
                    assert!(n > 0, "the client hung up mid-request");
                    request.extend_from_slice(&buf[..n]);
                }
                let mut response = format!(
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                response.extend_from_slice(&body);
                stream.write_all(&response).expect("the response");
                String::from_utf8_lossy(&request).into_owned()
            })
            .collect()
    });
    (base, handle)
}

/// What a [`Listener`] saw.
#[derive(Debug, Default)]
pub struct Seen {
    /// Each request's path, as it arrived.
    pub paths: Vec<String>,
    /// The most requests it held at once, from reading one's head to answering it.
    pub most: usize,
    open: usize,
}

/// A listener on a free local port that answers each request on a thread of its own, by its
/// path, after a delay its answer names, until [`Listener::finish`].
pub struct Listener {
    /// Its base URL.
    pub base: String,
    addr: std::net::SocketAddr,
    stop: Arc<std::sync::atomic::AtomicBool>,
    seen: Arc<Mutex<Seen>>,
    handle: std::thread::JoinHandle<()>,
}

/// One answer of a [`Listener`]'s: the response, and how long to wait before sending it.
pub type Answer = (Response, std::time::Duration);

impl Listener {
    /// Start one that answers each request's path with what `answer` says, given its base URL.
    pub fn serve(answer: impl Fn(&str, &str) -> Answer + Send + Sync + 'static) -> Self {
        use std::sync::atomic::Ordering;

        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let addr = listener.local_addr().expect("an address");
        let base = format!("http://{addr}");
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Seen::default()));
        let answer = Arc::new(answer);
        let (accepting, seen_by, at) = (Arc::clone(&stop), Arc::clone(&seen), base.clone());
        let handle = std::thread::spawn(move || {
            let mut answering = Vec::new();
            for stream in listener.incoming() {
                if accepting.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else { continue };
                let (seen, answer, base) = (Arc::clone(&seen_by), Arc::clone(&answer), at.clone());
                answering.push(std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&request).into_owned();
                    let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                    {
                        let mut seen = seen.lock().unwrap();
                        seen.paths.push(path.clone());
                        seen.open += 1;
                        seen.most = seen.most.max(seen.open);
                    }
                    let ((status, headers, body), delay) = answer(&base, &path);
                    std::thread::sleep(delay);
                    // Counted closed before the answer goes, so a request the client sends once
                    // it has the answer never overlaps this one here.
                    seen.lock().unwrap().open -= 1;
                    let mut response = format!(
                        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: \
                         close\r\n\r\n",
                        body.len()
                    )
                    .into_bytes();
                    response.extend_from_slice(&body);
                    let _ = stream.write_all(&response);
                }));
            }
            for thread in answering {
                thread.join().expect("an answer");
            }
        });
        Self { base, addr, stop, seen, handle }
    }

    /// Stop it, once every request it took is answered, and say what it saw.
    pub fn finish(self) -> Seen {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        // Wakes the accept, which then stops.
        let _ = std::net::TcpStream::connect(self.addr);
        self.handle.join().expect("the listener");
        std::mem::take(&mut *self.seen.lock().unwrap())
    }
}

/// Real street tiles a bench saved, laid out as the Pager's cache, `{z}/{x}/{y}.pbf`, in the
/// directory `var` names. `None` when it names none. Real tiles say where someone was and come
/// under the ODbL, so they stay outside the repository: only an ignored test or a render reads
/// them, and only from a path given at run time.
#[must_use]
pub fn real_tiles(var: &str) -> Option<(std::path::PathBuf, Vec<TileId>)> {
    let dir = std::path::PathBuf::from(std::env::var_os(var)?);
    let number = |entry: &std::fs::DirEntry| -> Option<u32> {
        let name = entry.file_name().into_string().ok()?;
        name.strip_suffix(".pbf").unwrap_or(&name).parse().ok()
    };
    let mut tiles = Vec::new();
    for z in std::fs::read_dir(&dir).ok()?.flatten() {
        let Some(zoom) = number(&z).and_then(|z| u8::try_from(z).ok()) else { continue };
        for x in std::fs::read_dir(z.path()).ok()?.flatten() {
            let Some(column) = number(&x) else { continue };
            for y in std::fs::read_dir(x.path()).ok()?.flatten() {
                let is_tile = y.path().extension().is_some_and(|ext| ext == "pbf");
                if let Some(row) = number(&y).filter(|_| is_tile) {
                    tiles.push(TileId { z: zoom, x: column, y: row });
                }
            }
        }
    }
    Some((dir, tiles))
}

/// The middle of the box `tiles` of zoom `z` fill, or `None` when they hold none of it.
#[must_use]
pub fn real_middle(tiles: &[TileId], z: u8) -> Option<wartui_pager::map::World> {
    let at = tiles.iter().filter(|tile| tile.z == z);
    let (x0, x1) = (at.clone().map(|t| t.x).min()?, at.clone().map(|t| t.x).max()? + 1);
    let (y0, y1) = (at.clone().map(|t| t.y).min()?, at.map(|t| t.y).max()? + 1);
    let side = wartui_pager::map::WORLD_WIDTH >> z;
    Some(wartui_pager::map::World {
        x: (i64::from(x0) + i64::from(x1)) * side / 2,
        y: (i64::from(y0) + i64::from(y1)) * side / 2,
    })
}

/// The Streets overlay on a Map at `camera`, holding each of its screen's tiles that `source`
/// holds, read as the loop would through a copy in `cache_dir`.
pub fn real_read(source: &Path, cache_dir: &Path, camera: &Camera) -> Streets {
    let now = SystemTime::now();
    for placed in cover(camera) {
        let from = cache::path(source, placed.tile);
        if let Ok(bytes) = std::fs::read(&from) {
            cache::save(cache_dir, placed.tile, &bytes, now).expect("a saved tile");
        }
    }
    let mut streets = Streets::new(true);
    streets.open();
    while let Some(tile) = streets.camera(camera) {
        streets.read(read(cache_dir, tile, now));
    }
    streets
}

/// What a log file holds as `run` runs: everything at `trace`, through the log file's own layer
/// and the `log` bridge `ureq` logs through. Each line's time is left out: its digits can match a
/// coordinate a test checks the log for.
pub fn logged(run: impl FnOnce()) -> String {
    use tracing_subscriber::layer::SubscriberExt as _;

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl tracing_subscriber::fmt::MakeWriter<'_> for Captured {
        type Writer = Self;

        fn make_writer(&self) -> Self {
            self.clone()
        }
    }

    static BRIDGE: std::sync::Once = std::sync::Once::new();
    BRIDGE.call_once(|| {
        let _ = tracing_log::LogTracer::init();
    });
    super::anchor_log();
    let file = Captured::default();
    let layer = wartui_desktop::log::layer(Some("trace"), file.clone());
    let subscriber = tracing_subscriber::registry().with(layer);
    tracing::subscriber::with_default(subscriber, run);
    let log = String::from_utf8(file.0.lock().unwrap().clone()).unwrap();
    log.split_inclusive('\n').map(without_time).collect()
}

/// `line` without the timestamp it starts with, or whole when it starts with none.
fn without_time(line: &str) -> &str {
    match line.split_once(' ') {
        Some((time, rest)) if time.ends_with('Z') && time.find('T') == Some(10) => rest,
        _ => line,
    }
}

/// A TileJSON naming `base`'s tiles under a versioned path.
pub fn tilejson(base: &str) -> Vec<u8> {
    format!(
        r#"{{"tilejson":"3.0.0","tiles":["{base}/planet/20261201_001001_pt/{{z}}/{{x}}/{{y}}.pbf"],"minzoom":0,"maxzoom":14}}"#
    )
    .into_bytes()
}

/// How many files lie under `dir`, a kept area's record aside: the tiles, and any leftover.
pub fn walk(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| match entry.path() {
                    path if path.is_dir() => walk(&path),
                    _ if entry.file_name() == wartui_pager::streets::kept::RECORD => 0,
                    _ => 1,
                })
                .sum()
        })
        .unwrap_or(0)
}
