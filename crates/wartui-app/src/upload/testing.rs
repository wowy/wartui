//! Fixtures for upload tests, here and in a front end: captures to send, a prepared upload to word,
//! and a local HTTP server to send to, so no test reaches a real site.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use wartui_core::export::ExportSummary;
use wartui_core::position::{Fix, PositionSource};
use wartui_core::record::{
    Observation, Origin, Record, SourceId, SourceKind, SourceRadio, SourceSeen,
};
use wartui_core::store::{CaptureInfo, Store, StoreConfig, UploadRecord, UploadSite};
use wartui_proto::bus::{RecordKind, Slot};

use super::{Credentials, PartsDir, Prepare, Prepared, recapture_secs};
use crate::export::parts::Built;

/// The capture's start, and the time the sightings are stamped from.
pub const EPOCH_MS: i64 = 1_777_642_477_000;

/// One Wi-Fi sighting of `bssid` from slot A1, positioned when `lat` is given.
#[must_use]
pub fn sighting(bssid: [u8; 6], at_ms: i64, lat: Option<f64>) -> Record {
    Record::Observation(Observation {
        rx_at_ms: at_ms,
        origin: Origin::Node(Slot::new(0, 0).expect("A1")),
        bssid,
        ssid: b"example".to_vec(),
        security: "[WPA2_PSK]".to_owned(),
        channel: 6,
        freq_mhz: Some(2437),
        rssi: -60,
        kind: RecordKind::Wifi,
        rcoi: None,
        mfgr_id: None,
        fix: Fix {
            lat,
            lon: lat.map(|_| -122.0),
            alt: None,
            accuracy: None,
            source: PositionSource::Static,
            at_ms: None,
        },
        raw_body: Some(Vec::new()),
    })
}

/// The source [`phone_sighting`] names: a phone's Wi-Fi radio.
pub const PHONE: SourceId = SourceId(2);

/// [`PHONE`]'s `source` row.
#[must_use]
pub fn phone_source() -> Record {
    Record::Source(SourceSeen {
        id: PHONE,
        kind: SourceKind::Phone,
        radio: Some(SourceRadio::Wifi),
        name: "example phone".to_owned(),
        capabilities: "2.4;5;6".to_owned(),
        at_ms: EPOCH_MS,
    })
}

/// One Wi-Fi sighting of `bssid` that [`PHONE`] heard on 6 GHz channel 37, positioned when `lat`
/// is given: a host source's row, with no slot and no node record.
#[must_use]
pub fn phone_sighting(bssid: [u8; 6], at_ms: i64, lat: Option<f64>) -> Record {
    let mut record = sighting(bssid, at_ms, lat);
    if let Record::Observation(obs) = &mut record {
        obs.origin = Origin::Host(PHONE);
        obs.channel = 37;
        obs.freq_mhz = Some(6135);
        obs.raw_body = None;
    }
    record
}

/// A capture at `dir/wartui.db` holding `records`.
#[must_use]
pub fn capture(dir: &Path, records: Vec<Record>) -> PathBuf {
    capture_simulated(dir, records, false)
}

/// [`capture`], marked as test data when `simulated`.
#[must_use]
pub fn capture_simulated(dir: &Path, records: Vec<Record>, simulated: bool) -> PathBuf {
    capture_at(dir.join("wartui.db"), records, simulated)
}

/// A capture holding `records`, named for the evening `stamp` (`2026-05-01-18-00-00`) as
/// [`crate::capture::dated_path`] names one, in `dir`, and marked as test data when `simulated`.
#[must_use]
pub fn dated_capture(dir: &Path, stamp: &str, records: Vec<Record>, simulated: bool) -> PathBuf {
    capture_at(dir.join(format!("wartui-{stamp}.db")), records, simulated)
}

/// A capture at `path` holding `records`, marked as test data when `simulated`.
fn capture_at(path: PathBuf, records: Vec<Record>, simulated: bool) -> PathBuf {
    let mut config = StoreConfig::new(&path);
    config.batch_interval = Duration::from_millis(10);
    let info = CaptureInfo { notes: None, simulated, link: None, recover_deaf: false };
    let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");
    assert_eq!(store.submit(records), 0, "nothing should have been dropped");
    store.close();
    path
}

/// An upload to `site` of `parts` as [`super::prepare`] would build one, signed in with placeholder
/// credentials and deduped as `site`'s is by default, for a test that words one. Its summary totals
/// the parts'.
#[must_use]
pub fn prepared(site: UploadSite, parts: Vec<Built>, previous: Option<UploadRecord>) -> Prepared {
    let credentials = match site {
        UploadSite::Wdgwars => Credentials::Wdgwars { key: "secret".to_owned() },
        UploadSite::Wigle => Credentials::Wigle {
            name: "AIDexamplename".to_owned(),
            token: "exampletoken789".to_owned(),
        },
    };
    let mut summary = ExportSummary::default();
    for part in &parts {
        summary.absorb(part.summary());
    }
    let deduped = recapture_secs(site).is_some();
    Prepared { credentials, parts, summary, deduped, previous, dir: PartsDir::stand_in() }
}

/// A part of `csv_bytes` of CSV in a file of `file_bytes`, holding `summary`, with no file on
/// disk, for [`prepared`].
#[must_use]
pub fn part(csv_bytes: u64, file_bytes: u64, summary: ExportSummary) -> Built {
    Built::stand_in(csv_bytes, file_bytes, summary)
}

impl Prepare {
    /// The upload, for a test that built a capture with something new in it.
    ///
    /// # Panics
    /// When there is nothing to send.
    #[must_use]
    pub fn ready(self) -> Prepared {
        match self {
            Prepare::Ready(prepared) => prepared,
            _ => panic!("nothing to send"),
        }
    }
}

/// A server on a free local port that answers one request with `status` and `body`,
/// and hands back the request it read.
#[must_use]
pub fn serve_once(status: &str, body: &str) -> (String, std::thread::JoinHandle<Vec<u8>>) {
    serve_once_with(status, "", body.as_bytes())
}

/// [`serve_once`], with `headers` (each ending `\r\n`) added to the response.
#[must_use]
pub fn serve_once_with(
    status: &str,
    headers: &str,
    body: &[u8],
) -> (String, std::thread::JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let response = response(status, headers, body);
    let handle = std::thread::spawn(move || {
        let request = answer(&listener, &response);
        refuse_more(&listener);
        request
    });
    (base, handle)
}

/// A server that answers one request per `(status, body)` in turn, then refuses any more,
/// and hands back the requests it read.
#[must_use]
pub fn serve_sequence(answers: &[(&str, &str)]) -> (String, std::thread::JoinHandle<Vec<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let responses: Vec<Vec<u8>> =
        answers.iter().map(|(status, body)| response(status, "", body.as_bytes())).collect();
    let handle = std::thread::spawn(move || {
        let requests = responses.iter().map(|response| answer(&listener, response)).collect();
        refuse_more(&listener);
        requests
    });
    (base, handle)
}

/// Every value of header `name` in `request`, matched case-insensitively, as a listener read it.
#[must_use]
pub fn header_values<'a>(request: &'a str, name: &str) -> Vec<&'a str> {
    request
        .lines()
        .skip(1)
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .filter(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
        .collect()
}

fn response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{headers}\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(body);
    response
}

/// Accept one connection, read its request whole, and write `response`.
fn answer(listener: &TcpListener, response: &[u8]) -> Vec<u8> {
    let (mut stream, _) = listener.accept().unwrap();
    let request = read_request(&mut stream);
    stream.write_all(response).unwrap();
    request
}

/// Read one request whole: its headers, then the body their `Content-Length` gives.
fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    let mut request = Vec::new();
    let mut buf = [0u8; 8192];
    let header_end = loop {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0, "the client hung up mid-request");
        request.extend_from_slice(&buf[..n]);
        if let Some(at) = request.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let headers = String::from_utf8_lossy(&request[..header_end]).to_ascii_lowercase();
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .map_or(0, |n| n.trim().parse::<usize>().unwrap());
    while request.len() < header_end + length {
        let n = stream.read(&mut buf).unwrap();
        assert!(n > 0, "the client hung up mid-body");
        request.extend_from_slice(&buf[..n]);
    }
    request
}

/// A local listener [`serve_routed`] runs: its base, what releases its held answers when it
/// drops, and each request line it read, in order.
pub struct Routed {
    /// The URL an [`super::Endpoints`] takes.
    pub base: String,
    /// Dropping it answers every held request, and holds no later one.
    pub release: Sender<()>,
    /// Each request line read, in the order read.
    pub lines: Arc<Mutex<Vec<String>>>,
}

/// A local listener that answers each request on a thread of its own with what `answer` gives
/// for its request line: a status, a body, and whether to hold the answer until [`Routed`]'s
/// `release` drops. Requests that arrive in either order are answered alike, and a held one
/// keeps no other waiting.
///
/// # Panics
/// When no local port can be bound.
#[must_use]
pub fn serve_routed(
    answer: impl Fn(&str) -> (&'static str, String, bool) + Send + Sync + 'static,
) -> Routed {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (release, released) = channel::<()>();
    let released = Arc::new(Mutex::new(released));
    let lines = Arc::new(Mutex::new(Vec::new()));
    let (answer, heard) = (Arc::new(answer), Arc::clone(&lines));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (answer, released, heard) =
                (Arc::clone(&answer), Arc::clone(&released), Arc::clone(&heard));
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                let request = read_request(&mut stream);
                let line =
                    String::from_utf8_lossy(&request).lines().next().unwrap_or_default().to_owned();
                let (status, body, held) = answer(&line);
                heard.lock().unwrap().push(line);
                if held {
                    let _ = released.lock().unwrap().recv();
                }
                stream.write_all(&response(status, "", body.as_bytes())).unwrap();
            });
        }
    });
    Routed { base, release, lines }
}

/// WDGWars on [`serve_routed`]: each upload queued as the next job from 42, and each job's poll
/// answered done with 2 imported, job `held`'s held.
#[must_use]
pub fn serve_wdgwars(held: Option<u64>) -> Routed {
    let next = AtomicU64::new(42);
    serve_routed(move |line| {
        if line.starts_with("POST ") {
            let job = next.fetch_add(1, Ordering::Relaxed);
            return ("202 Accepted", format!(r#"{{"ok":true,"job_id":{job}}}"#), false);
        }
        let job: u64 = line
            .split_whitespace()
            .nth(1)
            .and_then(|path| path.rsplit('/').next())
            .and_then(|job| job.parse().ok())
            .unwrap_or_else(|| panic!("not a job's poll: {line}"));
        let done =
            format!(r#"{{"ok":true,"job_id":{job},"status":"done","result":{{"imported":2}}}}"#);
        ("200 OK", done, Some(job) == held)
    })
}

/// Panic if another request arrives: a followed redirect would come back for one.
fn refuse_more(listener: &TcpListener) {
    listener.set_nonblocking(true).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    if let Ok((mut stream, _)) = listener.accept() {
        let mut buf = [0u8; 8192];
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let n = stream.read(&mut buf).unwrap_or(0);
        panic!("a second request arrived: {}", String::from_utf8_lossy(&buf[..n]));
    }
}
