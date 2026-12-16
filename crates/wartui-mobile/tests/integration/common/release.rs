//! A release served on a local listener: its `SHA256SUMS`, node image and device image, or what a
//! test breaks of them. No test reaches the real releases.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;

use wartui_app::session::HostBuild;
use wartui_app::update::image::{BRIDGE_PROJECT, BridgeImage, NodeImage};
use wartui_app::update::release::{BRIDGE_APP_ASSET, NODE_APP_ASSET, SUMS};
use wartui_app::update::testing::{P4_APP_HEADER, fixture, fixture_with};
use wartui_proto::bus::{Board, NODE_VERSION};
use wartui_proto::link::BRIDGE_VERSION;

/// The release the tests' build names.
pub const TAG: &str = "v9.9.9";

/// A digest no image here has.
pub const OTHER_SUM: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// A build naming [`TAG`].
pub fn build() -> HostBuild {
    HostBuild { release_tag: Some(TAG.to_owned()), ..HostBuild::default() }
}

/// A node image of the version this tree builds, which the simulator's nodes take.
pub fn node_image() -> Vec<u8> {
    fixture(Board::Esp32c5, &NODE_VERSION.to_string(), 0x1000)
}

/// `bytes`' SHA-256, as `sha256sum` writes it.
pub fn sum(bytes: &[u8]) -> String {
    let digest = NodeImage::parse(bytes.to_vec()).expect("a node image").sha256();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// [`TAG`]'s `SHA256SUMS` listing `digest` for the node image.
pub fn sums(digest: &str) -> Vec<u8> {
    format!("{digest}  {NODE_APP_ASSET}\n").into_bytes()
}

/// [`TAG`]'s files: `SHA256SUMS` as `sums` and the node image as `image`, each left out when
/// `None`.
pub fn files(sums: Option<Vec<u8>>, image: Option<Vec<u8>>) -> Vec<(String, Vec<u8>)> {
    let sums = sums.map(|body| (format!("/{TAG}/{SUMS}"), body));
    let image = image.map(|body| (format!("/{TAG}/{NODE_APP_ASSET}"), body));
    sums.into_iter().chain(image).collect()
}

/// The whole release, as it should be.
pub fn whole() -> Vec<(String, Vec<u8>)> {
    let image = node_image();
    files(Some(sums(&sum(&image))), Some(image))
}

/// A device image of the version this tree builds, `len` bytes long.
pub fn device_image(len: usize) -> Vec<u8> {
    fixture_with(P4_APP_HEADER, BRIDGE_PROJECT, &BRIDGE_VERSION.to_string(), len)
}

/// The whole release with a device image `len` bytes long: its `SHA256SUMS` lists both images.
/// Its update takes four requests: each image's sums and the image.
pub fn whole_with_device(len: usize) -> Vec<(String, Vec<u8>)> {
    let (node, device) = (node_image(), device_image(len));
    let device_sum = BridgeImage::parse(device.clone()).expect("a device image").sha256();
    let device_sum: String = device_sum.iter().map(|byte| format!("{byte:02x}")).collect();
    let sums = format!("{}  {NODE_APP_ASSET}\n{device_sum}  {BRIDGE_APP_ASSET}\n", sum(&node));
    let mut files = files(Some(sums.into_bytes()), Some(node));
    files.push((format!("/{TAG}/{BRIDGE_APP_ASSET}"), device));
    files
}

/// Serve `files` by path for `requests` requests, then stop listening, answering anything else
/// 404. Returns the base URL and the thread, which ends once it has answered them all.
pub fn serve(files: Vec<(String, Vec<u8>)>, requests: usize) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let base = format!("http://{}", listener.local_addr().expect("its address"));
    let serving = std::thread::spawn(move || {
        for _ in 0..requests {
            let (mut stream, _) = listener.accept().expect("a request");
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).expect("the request");
                assert!(n > 0, "the client hung up mid-request");
                request.extend_from_slice(&buf[..n]);
            }
            let line = String::from_utf8_lossy(&request).lines().next().unwrap_or("").to_owned();
            let path = line.split(' ').nth(1).unwrap_or("").to_owned();
            let found = files.iter().find(|(served, _)| *served == path);
            let (status, body) = match found {
                Some((_, body)) => ("200 OK", body.clone()),
                None => ("404 Not Found", Vec::new()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).expect("the answer");
            stream.write_all(&body).expect("the answer's body");
        }
    });
    (base, serving)
}
