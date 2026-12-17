//! The territory fetch against local listeners only, the plan of which region to ask for, and
//! KEEP FOR OFFLINE's plan.
//! Every fixture is synthetic: made-up gangs, a placeholder key, cells in open ocean.

use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use wartui_app::territory::{
    AnswerError, Client, EARTH_RADIUS_M, FetchError, Fetched, KeepPlan, MAX_SIDE, MIN_ZOOM, due,
    next_request,
};
use wartui_app::upload::SiteError;
use wartui_app::upload::testing::{header_values, serve_once_with};
use wartui_core::territory::{Bounds, CellsIn, Reader, Region, Territories, Tile};

const KEY: &str = "secret";

/// When the seeded region was fetched, and when a later fetch runs.
const SEEDED_AT: i64 = 1_800_000_000;
const NOW: i64 = SEEDED_AT + 3600;

/// The one-tile region most tests fetch: 0° to 1° N, 31° to 30° W.
fn region() -> Region {
    Region::new(0, -31, 1, -30).unwrap()
}

/// The inside of [`region`].
fn inside() -> Bounds {
    Bounds::from_degrees(0.0, -31.0, 0.98, -30.02).unwrap()
}

const GANGS: &str = r##""gangs":{"7":{"name":"Synthetic","color":"#123456","logo":null},
    "9":{"name":"Example","color":"#ABCDEF","logo":"/logo/9.png"}}"##;

const GRID: &str = r#""grid_lat":0.02,"grid_lng":0.02,"grid_through":"2026-01-01 00:00:00""#;

/// Three cells of [`region`]: two of gang 7 side by side, one of gang 9.
const CELLS: &str = r#""cells":[
    {"lat":0.5,"lng":-30.5,"gang_id":7,"count":3,"users":2,"user_id":11,"relay":1,"towers":4},
    {"lat":0.5,"lng":-30.48,"gang_id":7,"count":1,"users":1,"user_id":12,"relay":0,"towers":0},
    {"lat":0.62,"lng":-30.9,"gang_id":9,"count":5,"users":1,"user_id":13,"relay":0,"towers":1}]"#;

/// One cell of gang 9, to tell a seeded region from a later one.
const SEED_CELLS: &str = r#""cells":[{"lat":0.1,"lng":-30.1,"gang_id":9,"count":1}]"#;

/// An answer of `parts`, joined into one object.
fn answer(parts: &[&str]) -> String {
    format!("{{{}}}", parts.join(","))
}

/// The answer most tests serve.
fn good() -> String {
    answer(&[r#""ok":true"#, GRID, GANGS, CELLS])
}

/// A fresh database in `dir`.
fn open(dir: &Path) -> (PathBuf, Territories) {
    let path = dir.join("territories.db");
    let territories = Territories::open(&path).unwrap();
    (path, territories)
}

/// Fetch `region` into `into` from a listener answering `status`, `headers` and `body`, at `now`,
/// and return the outcome with the request the listener read.
fn fetch(
    into: &mut Territories,
    region: Region,
    now: i64,
    (status, headers, body): (&str, &str, &[u8]),
) -> (Result<Fetched, FetchError>, String) {
    let (base, server) = serve_once_with(status, headers, body);
    let outcome =
        Client::new(&base, KEY.to_owned()).fetch(region, &[], into, now, &AtomicBool::new(false));
    (outcome, String::from_utf8_lossy(&server.join().unwrap()).into_owned())
}

/// What `fetched` stored: its tiles, cells and skipped cells.
fn counts(fetched: &Fetched) -> (u32, u32, u32) {
    (fetched.tiles, fetched.cells, fetched.skipped)
}

/// A database holding [`SEED_CELLS`] in [`region`], fetched at [`SEEDED_AT`].
fn seeded(dir: &Path) -> (PathBuf, Territories) {
    let (path, mut territories) = open(dir);
    let body = answer(&[r#""ok":true"#, GRID, GANGS, SEED_CELLS]);
    fetch(&mut territories, region(), SEEDED_AT, ("200 OK", "", body.as_bytes())).0.unwrap();
    (path, territories)
}

/// Each held cell of `bounds` in the database at `path`: its corner, in micro-degrees, and color.
fn cells(path: &Path, bounds: Bounds) -> Vec<(i32, i32, u32)> {
    match Reader::open(path).unwrap().cells_in(bounds, 10_000, false).unwrap() {
        CellsIn::View(view) => view.runs.iter().map(|r| (r.lat, r.lng, r.color.rgb())).collect(),
        other => panic!("{other:?}"),
    }
}

/// Assert the database at `path` still holds the seeded region as [`seeded`] left it.
fn assert_seeded(path: &Path) {
    assert_eq!(cells(path, inside()), [(100_000, -30_100_000, 0xAB_CDEF)]);
    let tiles = Reader::open(path).unwrap().tiles_in(inside()).unwrap();
    assert_eq!(tiles, [Tile { lat: 0, lng: -31, fetched_at: SEEDED_AT, cells: 1 }]);
}

/// The answer in `parts` to a seeded database, its error, and the seeded region checked intact.
fn refused(status: &str, headers: &str, body: &str) -> FetchError {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut territories) = seeded(dir.path());
    let (outcome, _) = fetch(&mut territories, region(), NOW, (status, headers, body.as_bytes()));
    assert_seeded(&path);
    outcome.unwrap_err()
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

/// Assert neither `error`'s text nor its `Debug` holds the key or the box.
fn assert_quiet(error: &FetchError) {
    for text in [error.to_string(), format!("{error:?}")] {
        for secret in [KEY, "bbox", "-31,0,-30,1"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
}

#[test]
fn territory_client_sends_key_encoding_agent_and_query_when_fetching() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut territories) = open(dir.path());
    let (outcome, request) =
        fetch(&mut territories, region(), NOW, ("200 OK", "", good().as_bytes()));
    outcome.unwrap();
    assert!(
        request.starts_with(
            "GET /api/member-territories?compact=1&slim=1&zoom=8&bbox=-31,0,-30,1 HTTP/1.1\r\n"
        ),
        "{request}"
    );
    assert_eq!(header_values(&request, "x-api-key"), [KEY]);
    assert_eq!(header_values(&request, "accept-encoding"), ["gzip"]);
    assert_eq!(
        header_values(&request, "user-agent"),
        [concat!("wartui/", env!("CARGO_PKG_VERSION"))]
    );
}

#[test]
fn territory_client_imports_same_when_body_gzipped() {
    let plain_dir = tempfile::tempdir().unwrap();
    let (plain_path, mut plain) = open(plain_dir.path());
    let (outcome, _) = fetch(&mut plain, region(), NOW, ("200 OK", "", good().as_bytes()));
    let plain_fetched = outcome.unwrap();

    let gzip_dir = tempfile::tempdir().unwrap();
    let (gzip_path, mut gzipped) = open(gzip_dir.path());
    let body = gzip(good().as_bytes());
    let (outcome, _) =
        fetch(&mut gzipped, region(), NOW, ("200 OK", "Content-Encoding: gzip\r\n", &body));
    assert_eq!(counts(&outcome.unwrap()), counts(&plain_fetched));
    assert_eq!(cells(&gzip_path, inside()), cells(&plain_path, inside()));
    assert_eq!(cells(&gzip_path, inside()).len(), 3);
}

#[test]
fn territory_client_counts_answer_bytes_as_decoded_when_body_plain() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut territories) = open(dir.path());
    let (outcome, _) = fetch(&mut territories, region(), NOW, ("200 OK", "", good().as_bytes()));
    assert_eq!(outcome.unwrap().decoded, good().len() as u64);
}

#[test]
fn territory_client_counts_decoded_bytes_not_sent_ones_when_body_gzipped() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut territories) = open(dir.path());
    let body = gzip(good().as_bytes());
    let (outcome, _) =
        fetch(&mut territories, region(), NOW, ("200 OK", "Content-Encoding: gzip\r\n", &body));
    let decoded = outcome.unwrap().decoded;
    assert_eq!(decoded, good().len() as u64);
    assert_ne!(decoded, body.len() as u64);
}

#[test]
fn territory_client_stores_cells_gangs_grid_and_tiles_when_answer_ok() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut territories) = open(dir.path());
    // Two tiles, the eastern one empty.
    let two = Region::new(0, -31, 1, -29).unwrap();
    let (outcome, _) = fetch(&mut territories, two, NOW, ("200 OK", "", good().as_bytes()));
    assert_eq!(counts(&outcome.unwrap()), (2, 3, 0));

    let reader = Reader::open(&path).unwrap();
    let status = reader.status().unwrap().unwrap();
    assert_eq!(status.grid.through, "2026-01-01 00:00:00");
    assert_eq!(
        (status.grid.fetched_at, status.grid.lat_step, status.grid.lng_step),
        (NOW, 20_000, 20_000)
    );
    assert_eq!((status.cells, status.tiles), (3, 2));
    let both = Bounds::from_degrees(0.0, -31.0, 0.98, -29.02).unwrap();
    assert_eq!(
        reader.tiles_in(both).unwrap(),
        [
            Tile { lat: 0, lng: -31, fetched_at: NOW, cells: 3 },
            Tile { lat: 0, lng: -30, fetched_at: NOW, cells: 0 },
        ]
    );
    assert_eq!(
        cells(&path, inside()),
        [
            (500_000, -30_500_000, 0x12_3456),
            (500_000, -30_480_000, 0x12_3456),
            (620_000, -30_900_000, 0xAB_CDEF)
        ]
    );
    let held = reader.cell_at(0.51, -30.49).unwrap().unwrap();
    assert_eq!((held.gang, held.name.as_str(), held.color.rgb()), (7, "Synthetic", 0x12_3456));
    assert_eq!((held.count, held.users, held.user_id, held.relay, held.towers), (3, 2, 11, 1, 4));
}

#[test]
fn territory_client_keeps_old_region_when_body_cut_mid_cell() {
    let body = good();
    let cut = &body[..body.find(r#""gang_id":9"#).unwrap()];
    let error = refused("200 OK", "", cut);
    assert!(matches!(error, FetchError::Answer(AnswerError::Truncated { .. })), "{error:?}");
}

#[test]
fn territory_client_reports_refused_when_answer_not_ok() {
    let error = refused("200 OK", "", r#"{"ok":false,"error":"try later"}"#);
    let FetchError::Site(SiteError::Refused { reason }) = &error else { panic!("{error:?}") };
    assert_eq!(reason, "try later");
    let error = refused("200 OK", "", r#"{"message":"busy","ok":false}"#);
    let FetchError::Site(SiteError::Refused { reason }) = &error else { panic!("{error:?}") };
    assert_eq!(reason, "busy");
}

#[test]
fn territory_client_maps_status_when_site_refuses() {
    let error =
        refused("401 Unauthorized", "", r#"{"ok":false,"error":"Missing or invalid API key"}"#);
    let FetchError::Site(SiteError::CredentialsRejected { reason }) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(reason.as_deref(), Some("Missing or invalid API key"));
    let error = refused("403 Forbidden", "", "");
    assert!(
        matches!(error, FetchError::Site(SiteError::CredentialsRejected { reason: None })),
        "{error:?}"
    );
    let error = refused("302 Found", "Location: /login/\r\n", "");
    let FetchError::Site(SiteError::LoginRequired { location }) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(location, "/login/");
    let error = refused("302 Found", "Location: /elsewhere\r\n", "");
    let FetchError::Site(SiteError::Redirected { location }) = &error else { panic!("{error:?}") };
    assert_eq!(location.as_deref(), Some("/elsewhere"));
    let error = refused("500 Internal Server Error", "", "it broke");
    let FetchError::Site(SiteError::Status { code, said }) = &error else { panic!("{error:?}") };
    assert_eq!((*code, said.as_deref()), (500, Some("it broke")));
}

#[test]
fn territory_client_ignores_unknown_keys_when_at_any_level() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut territories) = open(dir.path());
    let body = r##"{"ok":true,"bbox":[-31,0,-30,1],"zoom":8,"compact":true,"slim":true,
        "zoom_skipped_hulls":true,"zoom_skipped_cells":false,"gang_hulls":[[[0,0],[1,1]]],
        "solo_cells":[[0.5,-30.5]],"future":{"nested":[1,2,{"x":null}]},
        "grid_lat":0.02,"grid_lng":0.02,"grid_through":"2026-01-01 00:00:00",
        "gangs":{"7":{"name":"Synthetic","color":"#123456","logo":null,"members":[1,2],"x":{}}},
        "cells":[{"lat":0.5,"lng":-30.5,"gang_id":7,"gang":"Synthetic","color":"#123456",
                  "logo":null,"extra":[1,{"y":2}]}]}"##;
    let (outcome, _) = fetch(&mut territories, region(), NOW, ("200 OK", "", body.as_bytes()));
    assert_eq!(counts(&outcome.unwrap()), (1, 1, 0));
    assert_eq!(cells(&path, inside()), [(500_000, -30_500_000, 0x12_3456)]);
}

#[test]
fn territory_client_imports_same_when_keys_in_another_order() {
    let orders = [
        answer(&[r#""ok":true"#, GRID, GANGS, CELLS]),
        answer(&[GRID, r#""ok":true"#, GANGS, CELLS]),
        answer(&[CELLS, GANGS, GRID, r#""ok":true"#]),
        answer(&[GANGS, CELLS, r#""ok":true"#, GRID]),
    ];
    let mut imported = Vec::new();
    for body in &orders {
        let dir = tempfile::tempdir().unwrap();
        let (path, mut territories) = open(dir.path());
        let (outcome, _) = fetch(&mut territories, region(), NOW, ("200 OK", "", body.as_bytes()));
        assert_eq!(counts(&outcome.unwrap()), (1, 3, 0), "{body}");
        imported.push(cells(&path, inside()));
    }
    assert!(imported.windows(2).all(|pair| pair[0] == pair[1]), "{imported:?}");
}

#[test]
fn territory_client_skips_status_keys_when_not_bool_or_string() {
    // Read as absent: no refusal, no zoom skip.
    for odd in
        [r#"[1,[2,{"a":3}],"x",null]"#, r#"{"a":[1,2],"b":{"c":true},"d":"x"}"#, "12.5", "null"]
    {
        let status =
            format!(r#""ok":{odd},"error":{odd},"message":{odd},"zoom_skipped_cells":{odd}"#);
        let dir = tempfile::tempdir().unwrap();
        let (path, mut territories) = open(dir.path());
        let body = answer(&[&status, GRID, GANGS, CELLS]);
        let (outcome, _) = fetch(&mut territories, region(), NOW, ("200 OK", "", body.as_bytes()));
        assert_eq!(counts(&outcome.unwrap()), (1, 3, 0), "{odd}");
        assert_eq!(cells(&path, inside()).len(), 3);
    }
    // A string where a bool belongs is absent too.
    let body = answer(&[r#""ok":"false","zoom_skipped_cells":"true""#, GRID, GANGS, CELLS]);
    let dir = tempfile::tempdir().unwrap();
    let (_, mut territories) = open(dir.path());
    let (outcome, _) = fetch(&mut territories, region(), NOW, ("200 OK", "", body.as_bytes()));
    outcome.unwrap();
}

#[test]
fn territory_client_refuses_with_fallback_reason_when_error_not_string() {
    let error = refused("200 OK", "", r#"{"ok":false,"error":[1,2,{"a":3}],"message":{"b":4}}"#);
    let FetchError::Site(SiteError::Refused { reason }) = &error else { panic!("{error:?}") };
    assert_eq!(reason, "the answer says it is not ok");
    // A string `message` stands in for an `error` that is not one.
    let error = refused("200 OK", "", r#"{"error":{"code":5},"message":"busy","ok":false}"#);
    let FetchError::Site(SiteError::Refused { reason }) = &error else { panic!("{error:?}") };
    assert_eq!(reason, "busy");
}

#[test]
fn territory_client_fails_when_answer_lacks_a_part() {
    for (body, missing) in [
        (answer(&[r#""ok":true"#, GRID, GANGS]), "cells"),
        (
            answer(&[r#""grid_lng":0.02,"grid_through":"2026-01-01 00:00:00""#, GANGS, CELLS]),
            "grid_lat",
        ),
        (
            answer(&[r#""grid_lat":0.02,"grid_through":"2026-01-01 00:00:00""#, GANGS, CELLS]),
            "grid_lng",
        ),
        (answer(&[r#""grid_lat":0.02,"grid_lng":0.02"#, GANGS, CELLS]), "grid_through"),
    ] {
        let error = refused("200 OK", "", &body);
        assert!(
            matches!(error, FetchError::Answer(AnswerError::Missing(m)) if m == missing),
            "{missing}: {error:?}"
        );
    }
}

#[test]
fn territory_client_fails_when_zoom_skipped_cells() {
    let body = answer(&[r#""ok":true,"zoom_skipped_cells":true,"gang_hulls":[]"#, GRID, GANGS]);
    let error = refused("200 OK", "", &body);
    assert!(matches!(error, FetchError::Answer(AnswerError::ZoomSkipped)), "{error:?}");
}

#[test]
fn territory_client_skips_cell_when_off_globe() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut territories) = open(dir.path());
    // Past the north pole, west of the antimeridian and east of it, beside a good cell.
    let body = answer(&[
        GRID,
        GANGS,
        r#""cells":[{"lat":90.02,"lng":-30.5,"gang_id":7},{"lat":0.5,"lng":-180.02,"gang_id":7},
            {"lat":0.5,"lng":-30.5,"gang_id":7},{"lat":0.5,"lng":180.5,"gang_id":9}]"#,
    ]);
    let (outcome, _) = fetch(&mut territories, region(), NOW, ("200 OK", "", body.as_bytes()));
    assert_eq!(counts(&outcome.unwrap()), (1, 1, 3));
    assert_eq!(cells(&path, inside()), [(500_000, -30_500_000, 0x12_3456)]);
}

#[test]
fn territory_client_refuses_when_grid_step_out_of_range() {
    for grid in [
        r#""grid_lat":180.02,"grid_lng":0.02,"grid_through":"2026-01-01 00:00:00""#,
        r#""grid_lat":0.02,"grid_lng":-200,"grid_through":"2026-01-01 00:00:00""#,
    ] {
        let error = refused("200 OK", "", &answer(&[grid, GANGS, CELLS]));
        assert!(
            matches!(error, FetchError::Answer(AnswerError::BadCoordinate)),
            "{grid}: {error:?}"
        );
    }
}

#[test]
fn territory_client_refuses_when_color_not_hex() {
    for color in ["red", "#12345", "#1234567", "123456", "#12345g"] {
        let gangs = format!(r#""gangs":{{"7":{{"name":"Synthetic","color":"{color}"}}}}"#);
        let body = answer(&[GRID, &gangs, r#""cells":[]"#]);
        let error = refused("200 OK", "", &body);
        assert!(matches!(error, FetchError::Answer(AnswerError::BadColor)), "{color}: {error:?}");
    }
}

#[test]
fn territory_client_refuses_malformed_when_answer_not_territory_json() {
    for body in [
        "<html>maintenance</html>",
        "[]",
        r#"{"cells":{}}"#,
        r#"{"cells":[{"lat":"north","lng":-30.5,"gang_id":7}]}"#,
        r#"{"cells":[{"lng":-30.5,"gang_id":7}]}"#,
        // JSON carries no infinity: a number too large for a double is no JSON number serde reads.
        r#"{"cells":[{"lat":1e999,"lng":-30.5,"gang_id":7}]}"#,
        r##"{"gangs":{"seven":{"name":"Synthetic","color":"#123456"}}}"##,
        &format!("{} trailing", good()),
    ] {
        let error = refused("200 OK", "", body);
        assert!(
            matches!(error, FetchError::Answer(AnswerError::Malformed { .. })),
            "{body}: {error:?}"
        );
        assert!(!error.to_string().contains("north"), "{error}");
    }
}

#[test]
fn territory_client_stores_zero_when_counts_missing_or_null() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut territories) = open(dir.path());
    let body = answer(&[
        GRID,
        GANGS,
        r#""cells":[{"lat":0.5,"lng":-30.5,"gang_id":7},
            {"lat":0.6,"lng":-30.5,"gang_id":7,"count":null,"users":null,"user_id":null,
             "relay":null,"towers":null}]"#,
    ]);
    let (outcome, _) = fetch(&mut territories, region(), NOW, ("200 OK", "", body.as_bytes()));
    outcome.unwrap();
    let reader = Reader::open(&path).unwrap();
    for lat in [0.51, 0.61] {
        let held = reader.cell_at(lat, -30.49).unwrap().unwrap();
        assert_eq!(
            (held.count, held.users, held.user_id, held.relay, held.towers),
            (0, 0, 0, 0, 0)
        );
    }
}

#[test]
fn territory_client_skips_cell_when_it_only_touches_region_edge() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut territories) = open(dir.path());
    // North of the region, east of it, and the corner beyond both: each touches an edge.
    let body = answer(&[
        GRID,
        GANGS,
        r#""cells":[{"lat":0.5,"lng":-30.5,"gang_id":7},{"lat":1.0,"lng":-30.5,"gang_id":7},
            {"lat":0.5,"lng":-30.0,"gang_id":7},{"lat":-0.02,"lng":-31.02,"gang_id":9}]"#,
    ]);
    let (outcome, _) = fetch(&mut territories, region(), NOW, ("200 OK", "", body.as_bytes()));
    assert_eq!(counts(&outcome.unwrap()), (1, 1, 3));
    let around = Bounds::from_degrees(-0.5, -31.5, 1.5, -29.5).unwrap();
    assert_eq!(cells(&path, around), [(500_000, -30_500_000, 0x12_3456)]);
}

#[test]
fn territory_client_stores_empty_tiles_when_cells_empty() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut territories) = seeded(dir.path());
    let body = answer(&[r#""ok":true"#, GRID, r#""gangs":{}"#, r#""cells":[]"#]);
    let (outcome, _) = fetch(&mut territories, region(), NOW, ("200 OK", "", body.as_bytes()));
    assert_eq!(counts(&outcome.unwrap()), (1, 0, 0));
    assert_eq!(cells(&path, inside()), []);
    let tiles = Reader::open(&path).unwrap().tiles_in(inside()).unwrap();
    assert_eq!(tiles, [Tile { lat: 0, lng: -31, fetched_at: NOW, cells: 0 }]);
}

/// A listener nothing should reach, and its base URL.
fn silent() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    (listener, base)
}

#[test]
fn territory_client_sends_nothing_when_canceled_before_call() {
    let dir = tempfile::tempdir().unwrap();
    let (path, mut territories) = seeded(dir.path());
    let (listener, base) = silent();
    let error = Client::new(&base, KEY.to_owned())
        .fetch(region(), &[], &mut territories, NOW, &AtomicBool::new(true))
        .unwrap_err();
    assert!(matches!(error, FetchError::Canceled), "{error:?}");
    std::thread::sleep(Duration::from_millis(100));
    assert!(listener.accept().is_err(), "a request arrived");
    assert_seeded(&path);
}

#[test]
fn territory_client_sends_nothing_when_region_past_max_side() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut territories) = open(dir.path());
    let (listener, base) = silent();
    let client = Client::new(&base, KEY.to_owned());
    let cancel = AtomicBool::new(false);
    for region in [
        Region::new(0, -40, 1, -40 + MAX_SIDE + 1).unwrap(),
        Region::new(0, -31, MAX_SIDE + 1, -30).unwrap(),
    ] {
        let error = client.fetch(region, &[], &mut territories, NOW, &cancel).unwrap_err();
        assert!(matches!(error, FetchError::RegionTooLarge), "{error:?}");
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(listener.accept().is_err(), "a request arrived");
}

#[test]
fn territory_client_fails_too_large_when_body_decodes_past_cap() {
    // Whitespace inside a valid start: gzip shrinks it to a few kB, and it decodes past 32 MiB.
    let mut body = br#"{"ok":true,"cells":["#.to_vec();
    body.resize(body.len() + 33 * 1024 * 1024, b' ');
    body.extend_from_slice(b"]}");
    let body = gzip(&body);
    let dir = tempfile::tempdir().unwrap();
    let (path, mut territories) = seeded(dir.path());
    let (outcome, _) =
        fetch(&mut territories, region(), NOW, ("200 OK", "Content-Encoding: gzip\r\n", &body));
    let error = outcome.unwrap_err();
    assert!(matches!(error, FetchError::Answer(AnswerError::TooLarge)), "{error:?}");
    assert_seeded(&path);
}

#[test]
fn territory_client_reports_unreached_without_query_when_nothing_listens() {
    // Bound then dropped, so the port refuses the connection.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let dir = tempfile::tempdir().unwrap();
    let (_, mut territories) = open(dir.path());
    let error = Client::new(&base, KEY.to_owned())
        .fetch(region(), &[], &mut territories, NOW, &AtomicBool::new(false))
        .unwrap_err();
    let FetchError::Site(SiteError::Unreached { url, .. }) = &error else { panic!("{error:?}") };
    assert_eq!(url, &format!("{base}/api/member-territories"));
    assert_quiet(&error);
}

#[test]
fn territory_client_cuts_location_query_when_redirected_to_login() {
    let location =
        "Location: /login?next=%2Fapi%2Fmember-territories%3Fbbox%3D-31%2C0%2C-30%2C1\r\n";
    let error = refused("302 Found", location, "");
    let FetchError::Site(SiteError::LoginRequired { location }) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(location, "/login");
    for text in [error.to_string(), format!("{error:?}")] {
        for secret in ["bbox", "-31"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
}

#[test]
fn territory_client_cuts_location_query_when_redirected_elsewhere() {
    let error = refused("302 Found", "Location: /elsewhere?bbox=-31,0,-30,1#frag\r\n", "");
    let FetchError::Site(SiteError::Redirected { location }) = &error else { panic!("{error:?}") };
    assert_eq!(location.as_deref(), Some("/elsewhere"));
    assert_quiet(&error);
}

#[test]
fn territory_client_names_neither_key_nor_box_when_failing() {
    let body = good();
    for error in [
        refused("401 Unauthorized", "", r#"{"ok":false,"error":"Missing or invalid API key"}"#),
        refused("302 Found", "Location: /login/\r\n", ""),
        refused("500 Internal Server Error", "", ""),
        refused("200 OK", "", &body[..body.len() - 4]),
        refused("200 OK", "", "<html>"),
        refused("200 OK", "", r#"{"ok":false}"#),
    ] {
        assert_quiet(&error);
    }
}

fn tile(lat: i16, lng: i16, fetched_at: i64) -> Tile {
    Tile { lat, lng, fetched_at, cells: 0 }
}

/// Every tile of `south..north` by `west..east`, fetched at `at`.
fn tiles(south: i16, west: i16, north: i16, east: i16, at: i64) -> Vec<Tile> {
    (south..north).flat_map(|lat| (west..east).map(move |lng| tile(lat, lng, at))).collect()
}

const HOUR: Option<Duration> = Some(Duration::from_secs(3600));

#[test]
fn territory_plan_says_due_when_never_fetched_or_old_enough() {
    let now = 1_000_000;
    for (fetched_at, age, expected) in [
        (None, HOUR, true),
        (None, None, true),
        (Some(now - 3600), HOUR, true),
        (Some(now - 3599), HOUR, false),
        (Some(now), HOUR, false),
        (Some(0), None, false),
        (Some(now + 1), HOUR, true),
        (Some(now - 1), Some(Duration::ZERO), true),
    ] {
        assert_eq!(due(now, fetched_at, age), expected, "{fetched_at:?} {age:?}");
    }
}

/// A view of 0° to 3° N and 31° to 28° W: nine tiles.
fn view() -> Bounds {
    Bounds::from_degrees(0.2, -30.8, 2.8, -28.2).unwrap()
}

#[test]
fn territory_plan_asks_nothing_when_zoom_below_minimum_or_not_finite() {
    for zoom in [MIN_ZOOM - 0.01, 0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(next_request(view(), zoom, &[], NOW, HOUR), None, "{zoom}");
    }
    assert!(next_request(view(), MIN_ZOOM, &[], NOW, HOUR).is_some());
}

#[test]
fn territory_plan_asks_nothing_when_all_fresh() {
    let stored = tiles(0, -31, 3, -28, NOW - 60);
    assert_eq!(next_request(view(), 8.0, &stored, NOW, HOUR), None);
    // Never refreshing, an old tile stays.
    let old = tiles(0, -31, 3, -28, 0);
    assert_eq!(next_request(view(), 8.0, &old, NOW, None), None);
}

#[test]
fn territory_plan_asks_for_due_tiles_when_some_due() {
    let fresh = NOW - 60;
    let old = NOW - 7200;
    let with = |due_tiles: &[(i16, i16)]| {
        let mut stored = tiles(0, -31, 3, -28, fresh);
        for tile in &mut stored {
            if due_tiles.contains(&(tile.lat, tile.lng)) {
                tile.fetched_at = old;
            }
        }
        stored
    };
    // Everything never fetched.
    assert_eq!(next_request(view(), 8.0, &[], NOW, HOUR), Region::new(0, -31, 3, -28));
    // One due tile.
    assert_eq!(
        next_request(view(), 8.0, &with(&[(1, -30)]), NOW, HOUR),
        Region::new(1, -30, 2, -29)
    );
    // One never fetched.
    let mut missing = tiles(0, -31, 3, -28, fresh);
    missing.retain(|tile| (tile.lat, tile.lng) != (2, -29));
    assert_eq!(next_request(view(), 8.0, &missing, NOW, HOUR), Region::new(2, -29, 3, -28));
    // Two apart: their bounding rectangle.
    assert_eq!(
        next_request(view(), 8.0, &with(&[(0, -31), (1, -30)]), NOW, HOUR),
        Region::new(0, -31, 2, -29)
    );
    // An L.
    assert_eq!(
        next_request(view(), 8.0, &with(&[(0, -31), (1, -31), (2, -31), (2, -30)]), NOW, HOUR),
        Region::new(0, -31, 3, -29)
    );
}

#[test]
fn territory_plan_asks_west_then_east_when_view_crosses_antimeridian() {
    let view = Bounds::from_degrees(10.2, 179.5, 10.8, -179.5).unwrap();
    let first = next_request(view, 8.0, &[], NOW, HOUR).unwrap();
    assert_eq!(Some(first), Region::new(10, 179, 11, 180));
    let stored = [tile(10, 179, NOW)];
    let second = next_request(view, 8.0, &stored, NOW, HOUR).unwrap();
    assert_eq!(Some(second), Region::new(10, -180, 11, -179));
    let stored = [tile(10, 179, NOW), tile(10, -180, NOW)];
    assert_eq!(next_request(view, 8.0, &stored, NOW, HOUR), None);
}

#[test]
fn territory_plan_asks_window_near_middle_when_due_past_max_side() {
    // 20° by 12°, nothing fetched.
    let view = Bounds::from_degrees(-5.5, -40.5, 6.5, -20.5).unwrap();
    let region = next_request(view, 6.0, &[], NOW, HOUR).unwrap();
    assert_eq!(region.north() - region.south(), MAX_SIDE);
    assert_eq!(region.east() - region.west(), MAX_SIDE);
    // The view's tiles run 6° S to 7° N and 41° to 20° W, so the middle is near 0.5° N, 30.5° W.
    assert_eq!(Some(region), Region::new(-4, -35, 4, -27));

    // One due tile in a far corner, with the rest fresh, is asked for alone.
    let mut stored = tiles(-6, -41, 7, -20, NOW);
    stored.iter_mut().find(|t| (t.lat, t.lng) == (-6, -41)).unwrap().fetched_at = 0;
    assert_eq!(next_request(view, 6.0, &stored, NOW, HOUR), Region::new(-6, -41, -5, -40));

    // Two far corners: a window that holds one of them.
    stored.iter_mut().find(|t| (t.lat, t.lng) == (6, -21)).unwrap().fetched_at = 0;
    let region = next_request(view, 6.0, &stored, NOW, HOUR).unwrap();
    assert!(
        region.north() - region.south() <= MAX_SIDE && region.east() - region.west() <= MAX_SIDE
    );
    let holds = |lat: i16, lng: i16| {
        (region.south()..region.north()).contains(&lat)
            && (region.west()..region.east()).contains(&lng)
    };
    assert!(holds(-6, -41) || holds(6, -21), "{region:?}");
}

#[test]
fn territory_plan_ends_when_planning_again_after_each_fetch() {
    for view in [
        Bounds::from_degrees(-5.5, -40.5, 6.5, -20.5).unwrap(),
        Bounds::from_degrees(-10.0, 170.0, 10.0, -170.0).unwrap(),
        Bounds::from_degrees(40.3, -3.7, 41.1, -2.9).unwrap(),
    ] {
        let mut stored: Vec<Tile> = Vec::new();
        let mut requests = 0;
        while let Some(region) = next_request(view, 7.0, &stored, NOW, HOUR) {
            requests += 1;
            assert!(requests <= 64, "{view:?} never ends");
            assert!(region.north() - region.south() <= MAX_SIDE);
            assert!(region.east() - region.west() <= MAX_SIDE);
            let fetched = tiles(region.south(), region.west(), region.north(), region.east(), NOW);
            let new =
                fetched.iter().filter(|t| !stored.iter().any(|s| (s.lat, s.lng) == (t.lat, t.lng)));
            assert!(new.count() > 0, "{region:?} holds no due tile");
            stored.retain(|s| !fetched.iter().any(|t| (s.lat, s.lng) == (t.lat, t.lng)));
            stored.extend(fetched);
        }
        assert!(requests > 0);
    }
}

/// Imports a saved answer, for timing and memory, never in CI. `WARTUI_TERRITORY_ANSWER` names the
/// file, gzipped when it ends `.gz`, and `WARTUI_TERRITORY_REGION` its region as
/// `south,west,north,east` in whole degrees. Read peak memory with `/usr/bin/time -l` (macOS) or
/// `-v` (Linux) around the test binary, which `cargo test --release --no-run` names; the local
/// listener holds the file in memory too. Keep the answer out of the repository.
#[test]
#[ignore = "needs a saved answer"]
fn territory_client_imports_saved_answer_when_given_one() {
    let path = std::env::var("WARTUI_TERRITORY_ANSWER").expect("WARTUI_TERRITORY_ANSWER");
    let edges: Vec<i16> = std::env::var("WARTUI_TERRITORY_REGION")
        .expect("WARTUI_TERRITORY_REGION")
        .split(',')
        .map(|edge| edge.trim().parse().expect("a whole degree"))
        .collect();
    let [south, west, north, east] = edges[..] else { panic!("four edges") };
    let region = Region::new(south, west, north, east).expect("a region");
    let body = std::fs::read(&path).unwrap();
    let headers = if path.ends_with(".gz") { "Content-Encoding: gzip\r\n" } else { "" };

    let dir = tempfile::tempdir().unwrap();
    let (_, mut territories) = open(dir.path());
    let started = std::time::Instant::now();
    let (outcome, _) = fetch(&mut territories, region, NOW, ("200 OK", headers, &body));
    let fetched = outcome.unwrap();
    println!(
        "{:?}: {} cells stored, {} skipped, {} tiles",
        started.elapsed(),
        fetched.cells,
        fetched.skipped,
        fetched.tiles
    );
}

// KEEP FOR OFFLINE's plan. Every center is synthetic: open ocean near 0° N 30° W, the North Sea's
// latitude in mid-ocean longitudes, the antimeridian at the equator, and the poles.

/// A tile by its south and west edges, in whole degrees.
type TileAt = (i16, i16);

/// The center most tests keep around: open ocean, inside the tile at 0° N 31° W.
const OCEAN: (f64, f64) = (0.5, -30.5);

/// The tiles `regions` hold, which must not overlap.
fn tiles_of(regions: &[Region]) -> std::collections::BTreeSet<TileAt> {
    let mut tiles = std::collections::BTreeSet::new();
    for region in regions {
        for lat in region.south()..region.north() {
            for lng in region.west()..region.east() {
                assert!(tiles.insert((lat, lng)), "{lat},{lng} is in two regions");
            }
        }
    }
    tiles
}

/// Assert `regions` are at most [`MAX_SIDE`] a side, never cross the antimeridian, never overlap,
/// and hold exactly `wanted`.
fn assert_packed(regions: &[Region], wanted: &std::collections::BTreeSet<TileAt>) {
    for region in regions {
        assert!(region.north() - region.south() <= MAX_SIDE, "{region:?}");
        assert!(region.east() - region.west() <= MAX_SIDE, "{region:?}");
        assert!(region.west() >= -180 && region.west() < region.east() && region.east() <= 180);
    }
    assert_eq!(&tiles_of(regions), wanted);
}

/// The plan around `center` at `radius_m`.
fn plan(center: (f64, f64), radius_m: f64) -> KeepPlan {
    KeepPlan::new(center.0, center.1, radius_m).expect("a plan")
}

/// Every tile of the rows `lats` and the columns `lngs`.
fn block(
    lats: std::ops::RangeInclusive<i16>,
    lngs: std::ops::RangeInclusive<i16>,
) -> std::collections::BTreeSet<TileAt> {
    lats.flat_map(|lat| lngs.clone().map(move |lng| (lat, lng))).collect()
}

/// A stored tile, fetched at `fetched_at`, holding `cells`.
fn kept_tile(at: TileAt, fetched_at: i64, cells: u32) -> Tile {
    Tile { lat: at.0, lng: at.1, fetched_at, cells }
}

/// The great-circle distance, in meters, between two points in degrees: the oracle's own.
fn oracle_m(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dl = (lon2 - lon1).to_radians();
    let cos = p1.sin() * p2.sin() + p1.cos() * p2.cos() * dl.cos();
    EARTH_RADIUS_M * cos.clamp(-1.0, 1.0).acos()
}

/// Assert the plan's tiles agree with a brute-force oracle: every tile within a band around the
/// circle whose edge, sampled every 1/400°, comes clearly nearer than the radius is in, and every
/// one clearly farther is out. A tile within 2 km of the radius is too close to call by sampling.
fn assert_meets_oracle(center: (f64, f64), radius_m: f64) {
    let planned = tiles_of(plan(center, radius_m).keep());
    let (lat, lon) = center;
    let reach = (radius_m / EARTH_RADIUS_M).to_degrees();
    let rows =
        ((lat - reach - 1.0).floor().max(-90.0) as i16)..=((lat + reach + 1.0).min(89.0) as i16);
    for south in rows {
        for west in -180..180_i16 {
            let (s, w) = (f64::from(south), f64::from(west));
            let inside = (s..s + 1.0).contains(&lat) && (w..w + 1.0).contains(&lon);
            let nearest = (0..=400)
                .map(|i| f64::from(i) / 400.0)
                .flat_map(|t| [(s + t, w), (s + t, w + 1.0), (s, w + t), (s + 1.0, w + t)])
                .map(|(plat, plon)| oracle_m(lat, lon, plat, plon))
                .fold(f64::INFINITY, f64::min);
            if inside || nearest < radius_m - 2_000.0 {
                assert!(planned.contains(&(south, west)), "{south},{west} at {nearest} m is out");
            } else if nearest > radius_m + 2_000.0 {
                assert!(!planned.contains(&(south, west)), "{south},{west} at {nearest} m is in");
            }
        }
    }
}

#[test]
fn territory_keep_takes_tiles_meeting_circle_when_at_equator() {
    // The neighbors' nearest edges are 0.5° away, about 56 km, and the corners' about 79 km.
    let plus: std::collections::BTreeSet<TileAt> =
        [(0, -31), (-1, -31), (1, -31), (0, -32), (0, -30)].into_iter().collect();
    let mut wide = block(-2..=2, -33..=-29);
    for corner in [(-2, -33), (-2, -29), (2, -33), (2, -29)] {
        wide.remove(&corner);
    }
    let cases = [
        (50_000.0, block(0..=0, -31..=-31)),
        (60_000.0, plus),
        (80_000.0, block(-1..=1, -32..=-30)),
        // 50 mi.
        (80_467.2, block(-1..=1, -32..=-30)),
        (200_000.0, wide),
    ];
    for (radius_m, wanted) in cases {
        let regions = plan(OCEAN, radius_m).keep().to_vec();
        assert_packed(&regions, &wanted);
        assert_meets_oracle(OCEAN, radius_m);
    }
}

#[test]
fn territory_keep_widens_in_longitude_when_at_60_north() {
    // A degree of longitude at 60.5° N is about 55 km, half of one at the equator.
    let north = (60.5, -30.5);
    let row = |center: (f64, f64)| -> Vec<i16> {
        let tiles = tiles_of(plan(center, 150_000.0).keep());
        let home = center.0.floor() as i16;
        tiles.iter().filter(|tile| tile.0 == home).map(|tile| tile.1).collect()
    };

    assert_eq!(row(OCEAN), [-32, -31, -30]);
    assert_eq!(row(north), [-34, -33, -32, -31, -30, -29, -28]);
    for radius_m in [80_000.0, 150_000.0, 402_336.0] {
        assert_meets_oracle(north, radius_m);
    }
}

#[test]
fn territory_keep_splits_at_antimeridian_when_circle_crosses_it() {
    let center = (0.5, 179.8);
    let regions = plan(center, 80_000.0).keep().to_vec();

    let mut wanted = block(-1..=1, 179..=179);
    wanted.extend(block(-1..=1, -180..=-180));
    assert_packed(&regions, &wanted);
    assert_eq!(regions.len(), 2);
    assert_meets_oracle(center, 80_000.0);
}

#[test]
fn territory_keep_takes_every_longitude_when_circle_holds_a_pole() {
    // 250 mi: the largest radius.
    for (center, rows) in [((89.9, 0.0), 86..=89), ((-89.9, 0.0), -90..=-87)] {
        let regions = plan(center, 402_336.0).keep().to_vec();
        assert_packed(&regions, &block(rows, -180..=179));
        assert_eq!(regions.len(), 45);
    }
}

#[test]
fn territory_keep_asks_all_when_cache_is_empty() {
    for radius_m in [80_000.0, 200_000.0, 402_336.0] {
        let plan = plan(OCEAN, radius_m);
        let requests = plan.requests(&[], NOW);
        assert_packed(&requests, &tiles_of(plan.keep()));
    }
}

#[test]
fn territory_keep_asks_nothing_when_cache_is_fully_fresh() {
    let plan = plan(OCEAN, 200_000.0);
    let keep = plan.keep().to_vec();
    let stored: Vec<Tile> =
        tiles_of(&keep).into_iter().map(|at| kept_tile(at, NOW - 60, 1)).collect();

    assert_eq!(plan.requests(&stored, NOW), []);
    assert_eq!(plan.keep(), keep, "the trim still keeps the whole circle");
    assert_eq!(plan.cells(&stored), 21);
}

#[test]
fn territory_keep_skips_tile_fetched_within_five_minutes_and_asks_older() {
    let plan = plan(OCEAN, 50_000.0);
    // One tile, the center's, fetched at each age; a tile stamped in the future heals.
    let cases = [(NOW - 299, false), (NOW - 300, true), (NOW - 3600, true), (NOW + 10, true)];
    for (fetched_at, asked) in cases {
        let requests = plan.requests(&[kept_tile((0, -31), fetched_at, 0)], NOW);
        let wanted = if asked { vec![Region::new(0, -31, 1, -30).unwrap()] } else { vec![] };
        assert_eq!(requests, wanted, "fetched at {fetched_at}");
    }
}

#[test]
fn territory_keep_packs_only_due_tiles_when_a_fresh_tile_sits_between() {
    let plan = plan(OCEAN, 80_000.0);
    // The center's tile is fresh and its eight neighbors are not: no rectangle may hold it.
    let mut stored: Vec<Tile> =
        block(-1..=1, -32..=-30).into_iter().map(|at| kept_tile(at, NOW - 3600, 0)).collect();
    stored.push(kept_tile((0, -31), NOW - 10, 0));
    // A tile outside the circle is ignored.
    stored.push(kept_tile((5, -31), NOW - 3600, 0));

    let requests = plan.requests(&stored, NOW);

    let mut wanted = block(-1..=1, -32..=-30);
    wanted.remove(&(0, -31));
    assert_packed(&requests, &wanted);
    assert_eq!(requests.len(), 4);
}

#[test]
fn territory_keep_orders_nearest_first() {
    // Packing starts at the antimeridian's west side, -180°; the center is on its east side.
    let requests = plan((0.5, 179.8), 80_000.0).requests(&[], NOW);
    assert_eq!(
        requests,
        [Region::new(-1, 179, 2, 180).unwrap(), Region::new(-1, -180, 2, -179).unwrap()]
    );

    // Packing starts at the south-west corner; the center's tile is asked first.
    let requests = plan(OCEAN, 402_336.0).requests(&[], NOW);
    assert!(tiles_of(&requests[..1]).contains(&(0, -31)), "{requests:?}");
    let last = requests.last().unwrap();
    assert!(!tiles_of(&[*last]).contains(&(0, -31)));

    // At the pole, the region around the center's meridian first, then outward either side.
    let requests = plan((89.9, 0.0), 402_336.0).requests(&[], NOW);
    let wests: Vec<i16> = requests.iter().take(5).map(|region| region.west()).collect();
    assert_eq!(wests, [-4, -12, 4, -20, 12]);
}

#[test]
fn territory_keep_counts_cells_of_circle_tiles_when_stored() {
    let plan = plan(OCEAN, 80_000.0);
    let stored = [
        kept_tile((0, -31), NOW, 7),
        kept_tile((-1, -32), NOW, 5),
        // Outside the circle.
        kept_tile((5, -31), NOW, 100),
        // Listed twice, as two reads that meet at an edge give it.
        kept_tile((-1, -32), NOW, 5),
    ];
    assert_eq!(plan.cells(&stored), 12);
}

#[test]
fn territory_keep_refuses_center_or_radius_when_not_finite_or_off_globe() {
    let refused = [
        (f64::NAN, 0.0, 1_000.0),
        (0.0, f64::INFINITY, 1_000.0),
        (90.1, 0.0, 1_000.0),
        (-90.1, 0.0, 1_000.0),
        (0.0, 0.0, 0.0),
        (0.0, 0.0, -1.0),
        (0.0, 0.0, f64::NAN),
        (0.0, 0.0, f64::INFINITY),
    ];
    for (lat, lon, radius_m) in refused {
        assert!(KeepPlan::new(lat, lon, radius_m).is_none(), "{lat} {lon} {radius_m}");
    }
    // A pole and a longitude past 180° are on the globe.
    assert!(KeepPlan::new(90.0, 0.0, 1_000.0).is_some());
    let wrapped = plan((0.5, 329.5), 50_000.0);
    assert_eq!(wrapped.keep(), [Region::new(0, -31, 1, -30).unwrap()]);
}
