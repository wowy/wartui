//! `prepare_upload` and `PreparedUpload::send`, against local listeners only: no test reaches
//! WDGWars or WiGLE.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use wartui_app::upload::testing::{
    EPOCH_MS, capture, capture_simulated, serve_once, serve_sequence, sighting,
};
use wartui_core::record::{BridgeSeen, Heartbeat, NodeSeen, Record};
use wartui_core::store::UploadSite;
use wartui_ffi::{
    PartOutcome, PreparedUpload, Settings, SinkError, SitePrepared, UploadEndpoints, UploadError,
    UploadListener, UploadOptions, UploadOutcome, UploadProgress, UploadRefusal, UploadSendFailure,
    prepare_upload_at,
};
use wartui_proto::bus::{NodeBoard, NodeBus, Slot};
use wartui_proto::reset::ResetCause;

use common::Memory;

/// A local port nothing listens on, for a site a test never sends to.
const NOWHERE: &str = "http://127.0.0.1:9";

/// WiGLE's answer queuing an upload.
const WIGLE_QUEUED: &str =
    r#"{"success":true,"results":{"transids":[{"transId":"20261122-00017"}]}}"#;

/// Settings holding `keys`, the `[api-keys]` table's lines. Every key is obviously fake.
fn keyed(keys: &str) -> Arc<Settings> {
    let text = format!("[api-keys]\n{keys}\n");
    Settings::open(Memory::holding(&text), None).expect("the settings load")
}

fn wdgwars_key() -> Arc<Settings> {
    keyed(r#"wdgwars = "AAAAAAAAAA""#)
}

fn wigle_keys() -> Arc<Settings> {
    keyed("wigle-name = \"AAAAAAAAAA\"\nwigle-token = \"AAAAAAAAAA\"")
}

/// Every site with credentials, each over its own window.
fn options() -> UploadOptions {
    UploadOptions { to: None, recapture_secs: None, resend: false, app_version: "0.1.0".to_owned() }
}

fn at(wdgwars: &str, wigle: &str) -> UploadEndpoints {
    UploadEndpoints { wdgwars: wdgwars.to_owned(), wigle: wigle.to_owned() }
}

fn path(db: &Path) -> String {
    db.display().to_string()
}

/// One positioned sighting, in a capture at `dir`.
fn one_row(dir: &Path) -> PathBuf {
    capture(dir, vec![sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0))])
}

/// The names in `dir`.
fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("the directory reads")
        .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
        .collect()
}

/// The upload directories in `dir`, one a site.
fn upload_dirs(dir: &Path) -> Vec<String> {
    names(dir).into_iter().filter(|name| name.ends_with(".upload")).collect()
}

/// The gzipped files in each upload directory in `dir`: the parts built there.
fn gz_files(dir: &Path) -> Vec<String> {
    upload_dirs(dir)
        .iter()
        .flat_map(|upload| names(&dir.join(upload)))
        .filter(|name| name.ends_with(".gz"))
        .collect()
}

/// The one ready upload `prepared` holds.
fn ready(prepared: Vec<SitePrepared>) -> Arc<PreparedUpload> {
    let [SitePrepared::Ready { upload }] = <[SitePrepared; 1]>::try_from(prepared)
        .unwrap_or_else(|prepared| panic!("not one upload: {prepared:?}"))
    else {
        panic!("nothing ready")
    };
    upload
}

/// Every step an upload reports.
#[derive(Default)]
struct Steps(Mutex<Vec<UploadProgress>>);

impl Steps {
    fn heard(&self) -> Vec<UploadProgress> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl UploadListener for Steps {
    fn progress(&self, progress: UploadProgress) -> Result<(), SinkError> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(progress);
        Ok(())
    }
}

#[tokio::test]
async fn upload_prepare_refuses_capture_when_it_holds_test_data() {
    let dir = tempfile::tempdir().expect("temp dir");
    let records = vec![sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0))];
    let db = capture_simulated(dir.path(), records, true);
    let refused = prepare_upload_at(wdgwars_key(), path(&db), options(), at(NOWHERE, NOWHERE));
    assert!(matches!(refused.await, Err(UploadRefusal::TestData)));
}

#[tokio::test]
async fn upload_prepare_refuses_when_no_site_has_credentials() {
    let refused = prepare_upload_at(
        Settings::unsaved(),
        "/nonexistent/wartui.db".to_owned(),
        options(),
        at(NOWHERE, NOWHERE),
    )
    .await;
    assert!(matches!(refused, Err(UploadRefusal::NoCredentials)), "{refused:?}");
}

#[tokio::test]
async fn upload_prepare_refuses_site_when_wigle_token_is_missing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = one_row(dir.path());
    let settings = keyed("wdgwars = \"AAAAAAAAAA\"\nwigle-name = \"AAAAAAAAAA\"");
    let prepared = prepare_upload_at(settings, path(&db), options(), at(NOWHERE, NOWHERE))
        .await
        .expect("prepared");
    let [wdgwars, wigle] = prepared.as_slice() else { panic!("not two sites: {prepared:?}") };
    let SitePrepared::Ready { upload } = wdgwars else { panic!("WDGWars not ready: {wdgwars:?}") };
    assert_eq!(upload.shown().site, UploadSite::Wdgwars);
    assert!(
        matches!(
            wigle,
            SitePrepared::Refused {
                site: UploadSite::Wigle,
                refusal: wartui_app::upload::SiteRefusal::Missing(
                    wartui_app::upload::Missing::WigleToken
                ),
            }
        ),
        "{wigle:?}"
    );
}

#[tokio::test]
async fn upload_prepare_leaves_out_ssid_when_settings_exclude_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    // `upload::testing`'s sightings are all of the network `example`.
    let records = vec![
        sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
        sighting([0x02, 0, 0, 0, 0, 2], EPOCH_MS, Some(37.0)),
    ];
    let db = capture(dir.path(), records);
    let settings = keyed("wdgwars = \"AAAAAAAAAA\"");
    let kept = prepare_upload_at(settings, path(&db), options(), at(NOWHERE, NOWHERE));
    assert_eq!(ready(kept.await.expect("prepared")).shown().summary.rows, 2);

    let text = "excluded-ssids = [\"example\"]\n[api-keys]\nwdgwars = \"AAAAAAAAAA\"\n";
    let settings = Settings::open(Memory::holding(text), None).expect("the settings load");
    let prepared = prepare_upload_at(settings, path(&db), options(), at(NOWHERE, NOWHERE));
    let prepared = prepared.await.expect("prepared");
    let [SitePrepared::NoRows { summary, .. }] = prepared.as_slice() else {
        panic!("rows to send: {prepared:?}")
    };
    assert_eq!((summary.rows, summary.excluded_ssid), (0, 2), "{summary:?}");
}

#[tokio::test]
async fn upload_prepare_names_nodes_in_the_summary_when_capture_holds_their_heartbeats() {
    let dir = tempfile::tempdir().expect("temp dir");
    // The board in the slot `upload::testing`'s sightings come from, N1 of a carrier.
    let node = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x84];
    let slot = Slot::new(0, 0).expect("A1");
    let bridge = BridgeSeen {
        mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
        fw_version: "0.1.0".to_owned(),
        node_board: NodeBoard::Carrier14,
    };
    let beat = Heartbeat {
        node_mac: node,
        rx_at_ms: EPOCH_MS,
        counter: 1,
        epoch: 1,
        slot,
        wifi_refused: 0,
        ble_refused: 0,
        reset_cause: ResetCause::PowerOn,
        vdd_mv: None,
        die_temp_c: None,
        heap_free: 40_000,
        heap_used: 0,
        heap_high_water: 0,
        bus: NodeBus::default(),
        live: true,
    };
    let seen = NodeSeen {
        slot,
        mac: node,
        first_seen_ms: EPOCH_MS,
        last_seen_ms: EPOCH_MS,
        capabilities: "0.1.0;5g".to_owned(),
    };
    let records = vec![
        Record::Bridge(bridge),
        Record::Node(seen),
        Record::Heartbeat(beat),
        sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
    ];
    let db = capture(dir.path(), records);
    let prepared = prepare_upload_at(wdgwars_key(), path(&db), options(), at(NOWHERE, NOWHERE));
    let shown = ready(prepared.await.expect("prepared")).shown();
    assert_eq!(shown.summary.rows, 1);
    let nodes: Vec<(&str, Option<&str>)> =
        shown.summary.nodes.iter().map(|node| (node.name.as_str(), node.mac.as_deref())).collect();
    assert_eq!(nodes, [("N1", Some("02:00:5E:10:57:84"))]);
    assert!(shown.file_bytes > 0 && shown.csv_bytes > 0, "{shown:?}");
    assert_eq!((shown.sightings, shown.parts), (1, 1));
}

#[tokio::test]
async fn upload_send_queues_at_wigle_and_records_it_when_site_answers() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = one_row(dir.path());
    let (base, server) = serve_once("200 OK", WIGLE_QUEUED);
    let prepared = prepare_upload_at(wigle_keys(), path(&db), options(), at(NOWHERE, &base));
    let upload = ready(prepared.await.expect("prepared"));
    let sent = upload.send(None).await.expect("sent");
    server.join().expect("the listener answered once");

    assert!(!sent.failed, "{sent:?}");
    let [PartOutcome::Wigle { queued, unrecorded: None }] = sent.attempted.as_slice() else {
        panic!("not a recorded WiGLE transaction: {sent:?}")
    };
    assert_eq!(queued.trans_id, "20261122-00017");
    // Recorded, so the capture has nothing new for WiGLE.
    let again = prepare_upload_at(wigle_keys(), path(&db), options(), at(NOWHERE, NOWHERE));
    let again = again.await.expect("prepared");
    let [SitePrepared::NothingNew { site: UploadSite::Wigle, previous, .. }] = again.as_slice()
    else {
        panic!("something new: {again:?}")
    };
    assert_eq!(previous.job, "20261122-00017");
}

#[tokio::test]
async fn upload_send_follows_the_wdgwars_job_and_reports_progress_when_site_queues_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = one_row(dir.path());
    let (base, server) = serve_sequence(&[
        ("202 Accepted", r#"{"ok":true,"job_id":42}"#),
        ("200 OK", r#"{"ok":true,"job_id":42,"status":"processing"}"#),
        ("200 OK", r#"{"ok":true,"job_id":42,"status":"done","result":{"imported":1}}"#),
    ]);
    let prepared = prepare_upload_at(wdgwars_key(), path(&db), options(), at(&base, NOWHERE));
    let upload = ready(prepared.await.expect("prepared"));
    let bytes = upload.shown().file_bytes;
    let steps = Arc::new(Steps::default());
    let sent = upload.send(Some(steps.clone())).await.expect("sent");
    server.join().expect("the listener answered each request");

    use wartui_app::upload::wdgwars::{Count, CountValue, JobState, Waited};
    assert_eq!(
        steps.heard(),
        [
            UploadProgress::Part { n: 1, of: 1, bytes },
            UploadProgress::Queued { job: 42 },
            UploadProgress::State { job: 42, state: JobState::Processing },
        ]
    );
    let [PartOutcome::Wdgwars { job: 42, waited, unrecorded: None, .. }] =
        sent.attempted.as_slice()
    else {
        panic!("not a followed WDGWars job: {sent:?}")
    };
    let imported = Count { name: "imported".to_owned(), value: CountValue::Number(1) };
    assert_eq!(waited, &Waited::Done(vec![imported]));
    assert_eq!((sent.parts, sent.sent), (1, 1));
    assert!(!sent.failed);
    assert!(upload_dirs(dir.path()).is_empty(), "the sent part's directory is left");
}

#[tokio::test]
async fn upload_prepared_removes_its_files_when_dropped_unsent() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = one_row(dir.path());
    let prepared = prepare_upload_at(wdgwars_key(), path(&db), options(), at(NOWHERE, NOWHERE));
    let upload = ready(prepared.await.expect("prepared"));
    assert_eq!(gz_files(dir.path()), ["wartui.wdgwars.csv.gz"]);
    drop(upload);
    assert!(upload_dirs(dir.path()).is_empty(), "the unsent part's directory is left");
}

#[tokio::test]
async fn upload_send_fails_and_asks_for_a_retry_when_site_refuses() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = one_row(dir.path());
    let (base, server) = serve_once("401 Unauthorized", r#"{"success":false,"message":"no"}"#);
    let prepared = prepare_upload_at(wigle_keys(), path(&db), options(), at(NOWHERE, &base));
    let sent = ready(prepared.await.expect("prepared")).send(None).await.expect("sent");
    server.join().expect("the listener answered once");

    assert!(sent.failed, "{sent:?}");
    let [PartOutcome::SendFailed { failure: UploadSendFailure::Site { error } }] =
        sent.attempted.as_slice()
    else {
        panic!("not refused by the site: {sent:?}")
    };
    let rejected = wartui_app::upload::SiteError::CredentialsRejected { reason: Some("no".into()) };
    assert_eq!(error, &rejected);
}

#[tokio::test]
async fn upload_send_refuses_a_second_send_when_the_first_went_out() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = one_row(dir.path());
    let (base, server) = serve_once("200 OK", WIGLE_QUEUED);
    let prepared = prepare_upload_at(wigle_keys(), path(&db), options(), at(NOWHERE, &base));
    let upload = ready(prepared.await.expect("prepared"));
    upload.send(None).await.expect("sent");
    // The listener panics, failing the join, if a second request arrives.
    let again = upload.send(None).await;
    assert!(matches!(again, Err(UploadError::AlreadySent)), "{again:?}");
    server.join().expect("one request alone");
}

#[test]
fn upload_outcome_keeps_every_part_when_split() {
    use wartui_app::upload::wdgwars::Waited;
    use wartui_app::upload::{Outcome, PartOutcome as AppPart};
    use wartui_core::store::StoreError;

    let job = |job: u64, unrecorded: Option<StoreError>| AppPart::Wdgwars {
        job,
        url: String::new(),
        waited: Waited::Done(Vec::new()),
        unrecorded,
    };
    // The first part's end went unrecorded; the two after it went cleanly.
    let outcome = Outcome {
        parts: 3,
        attempted: vec![job(41, Some(StoreError::NotACapture)), job(42, None), job(43, None)],
    };
    let outcome = UploadOutcome::from(outcome);
    let jobs: Vec<u64> = outcome
        .attempted
        .iter()
        .map(|part| match part {
            PartOutcome::Wdgwars { job, .. } => *job,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(jobs, [41, 42, 43]);
    assert!(matches!(outcome.attempted[0], PartOutcome::Wdgwars { unrecorded: Some(_), .. }));
    assert_eq!((outcome.parts, outcome.sent), (3, 3));
    assert!(outcome.failed, "{outcome:?}");
}
