//! The Captures tab driven through its intents and read through its models: the list, an export,
//! a delete, a share and an upload. Every upload goes to a local listener, and the site a test
//! does not use is `NOWHERE`.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use tokio::time::timeout;
use wartui_app::capture;
use wartui_app::settings::ApiKeys;
use wartui_app::upload::Endpoints;
use wartui_app::upload::testing::{dated_capture, serve_once};

use wartui_mobile::{
    App, AppModel, CapturesIntent, DeleteWhat, DeviceIntent, Intent, JobModel, ScanIntent, Seams,
    ShareTo, ShareWhat, Stage, TextLine, Tone, UploadWhich, wording,
};

use crate::common::{
    NOWHERE, WAIT, WIGLE_QUEUED, deps, deps_with, fleet, left_open, sightings_in, two_rows, until,
    wal_of,
};

/// The capture each test lists, and its name.
const STAMP: &str = "2026-05-01-18-00-00";
const NAME: &str = "wartui-2026-05-01-18-00-00.db";

fn wigle_only() -> ApiKeys {
    ApiKeys {
        wdgwars: String::new(),
        wigle_name: "AIDexamplename".to_owned(),
        wigle_token: "exampletoken789".to_owned(),
    }
}

/// WiGLE at `wigle`, a local listener, and WDGWars nowhere.
fn endpoints(wigle: &str) -> Endpoints {
    Endpoints { wdgwars: NOWHERE.to_owned(), wigle: wigle.to_owned() }
}

/// The captures directory under `dir`, created.
fn captures_dir(dir: &Path) -> PathBuf {
    let captures = dir.join("captures");
    std::fs::create_dir_all(&captures).expect("creating the captures directory");
    captures
}

fn send(app: &App, intent: CapturesIntent) {
    app.send(Intent::Captures(intent)).expect("the app takes it");
}

/// Wait for the first read of the captures to list `n`.
async fn loaded(app: &App, n: usize) -> AppModel {
    until(app, |model| model.captures.loaded && model.captures.rows.len() == n).await.value
}

/// Wait for the job `is` holds for.
async fn job(app: &App, is: impl Fn(&JobModel) -> bool) -> JobModel {
    let model = until(app, |model| model.captures.job.as_ref().is_some_and(&is)).await.value;
    model.captures.job.expect("a job")
}

/// Wait for the notice `text`.
async fn told(app: &App, text: &str) -> AppModel {
    until(app, |model| model.notice.as_ref().is_some_and(|notice| notice.line.text == text))
        .await
        .value
}

/// The upload confirm, once a prepare of `which` reaches it: its ticket.
async fn confirm(app: &App, which: UploadWhich) -> u64 {
    send(app, CapturesIntent::PrepareUpload { which });
    match job(app, |job| matches!(job, JobModel::UploadConfirm { .. })).await {
        JobModel::UploadConfirm { ticket, .. } => ticket,
        other => panic!("not a confirm: {other:?}"),
    }
}

/// Whether anything connected to `listener`.
fn heard(listener: &TcpListener) -> bool {
    std::thread::sleep(Duration::from_millis(200));
    listener.set_nonblocking(true).unwrap();
    listener.accept().is_ok()
}

/// `path` as a share names it.
fn absolute(path: &Path) -> String {
    std::path::absolute(path).expect("an absolute path").to_string_lossy().into_owned()
}

#[tokio::test]
async fn app_exports_capture_when_asked() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    let _ = dated_capture(&captures, STAMP, two_rows(), false);
    let app = App::start(deps(dir.path(), None));
    let listed = loaded(&app, 1).await;
    assert_eq!(listed.captures.rows[0].can.export, None);

    send(&app, CapturesIntent::Export { capture: NAME.to_owned() });
    let exported = job(&app, |job| matches!(job, JobModel::Exported { .. })).await;

    let JobModel::Exported { capture, files, line } = exported else { unreachable!() };
    assert_eq!(capture, NAME);
    assert_eq!(files, ["wartui-2026-05-01-18-00-00.csv.gz"]);
    assert_eq!(line, TextLine::new("2 sightings  2 deduped in 1 file", Tone::Ok));
    assert!(captures.join(&files[0]).is_file());
    let model = until(&app, |model| model.captures.rows[0].exports == files).await.value;
    let locked = model.captures.rows[0].can.export.clone().map(|line| line.text);
    assert_eq!(locked.as_deref(), Some("already exported"));
    app.shutdown().await;
}

#[tokio::test]
async fn app_ignores_intent_when_capture_name_is_unknown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    let _ = dated_capture(&captures, STAMP, two_rows(), false);
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(NOWHERE)));
    loaded(&app, 1).await;

    // A name no row has, and one that would reach outside the directory if it were joined.
    for unknown in ["wartui-2020-01-01-00-00-00.db", "../captures/wartui-2026-05-01-18-00-00.db"] {
        let name = || unknown.to_owned();
        send(&app, CapturesIntent::Export { capture: name() });
        send(&app, CapturesIntent::Delete { what: DeleteWhat::Capture(name()) });
        send(&app, CapturesIntent::Delete { what: DeleteWhat::ExportsOf(name()) });
        send(&app, CapturesIntent::PrepareUpload { which: UploadWhich::One(name()) });
        let (what, to) = (ShareWhat::Database, ShareTo::Share);
        send(&app, CapturesIntent::PrepareShare { capture: name(), what, to });
    }
    // Intents are taken in order, so the confirm comes after every one above.
    send(&app, CapturesIntent::Delete { what: DeleteWhat::Capture(NAME.to_owned()) });
    let model =
        until(&app, |model| matches!(model.captures.job, Some(JobModel::DeleteConfirm { .. })))
            .await
            .value;

    assert_eq!(model.notice, None);
    assert!(captures.join(NAME).is_file());
    assert!(capture::exports(&captures).expect("listing the exports").is_empty());
    // No upload was prepared, so its parts directory was never made.
    assert!(!dir.path().join("temp").exists());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_refuses_intents_on_every_capture_when_captures_could_not_be_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    // A file where the directory goes, so the read fails.
    std::fs::write(dir.path().join("captures"), b"not a directory").expect("writing the file");
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(NOWHERE)));
    until(&app, |model| model.captures.loaded && model.captures.error.is_some()).await;

    let intents = [
        CapturesIntent::PrepareUpload { which: UploadWhich::AllNew },
        CapturesIntent::Delete { what: DeleteWhat::AllExports },
        CapturesIntent::Delete { what: DeleteWhat::Everything },
    ];
    for intent in intents {
        send(&app, intent);
        let model = told(&app, "the captures could not be read").await;
        assert_eq!(model.captures.job, None);
        assert_eq!(model.notice.map(|notice| notice.line.tone), Some(Tone::Warning));
        // Cleared, so the next intent's notice is its own.
        until(&app, |model| model.notice.is_none()).await;
    }
    app.shutdown().await;
}

#[tokio::test]
async fn app_sends_to_local_listener_when_upload_is_confirmed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let _ = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    let (wigle_base, wigle) = serve_once("200 OK", WIGLE_QUEUED);
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(&wigle_base)));
    let listed = loaded(&app, 1).await;
    assert_eq!(listed.captures.rows[0].wigle.text, "never");
    assert_eq!(listed.captures.rows[0].wdgwars.text, "no key");

    send(&app, CapturesIntent::PrepareUpload { which: UploadWhich::One(NAME.to_owned()) });
    let JobModel::UploadConfirm { ticket, sites, notes } =
        job(&app, |job| matches!(job, JobModel::UploadConfirm { .. })).await
    else {
        unreachable!()
    };
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(sites.len(), 1, "{sites:?}");
    assert!(sites[0].ready);
    assert_eq!(sites[0].site.text, "WiGLE");
    assert_eq!(sites[0].lines[0].text, "WiGLE  2 sightings  no dedup");

    send(&app, CapturesIntent::ConfirmUpload { ticket });
    let JobModel::Uploaded { outcome } =
        job(&app, |job| matches!(job, JobModel::Uploaded { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(outcome, [TextLine::new("WiGLE queued 20261122-00017", Tone::Ok)]);
    let request = wigle.join().expect("the listener");
    let request = String::from_utf8_lossy(&request);
    assert!(request.contains("wartui-2026-05-01-18-00-00.csv.gz"), "{request}");

    let today = format!("sent {}", wartui_app::zone::now().strftime("%Y-%m-%d"));
    until(&app, |model| model.captures.rows[0].wigle.text == today).await;
    app.shutdown().await;
}

#[tokio::test]
async fn app_sends_nothing_when_upload_ticket_is_stale() {
    let dir = tempfile::tempdir().expect("temp dir");
    let _ = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local listener");
    let base = format!("http://{}", listener.local_addr().expect("its address"));
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(&base)));
    loaded(&app, 1).await;
    let ticket = confirm(&app, UploadWhich::One(NAME.to_owned())).await;

    send(&app, CapturesIntent::ConfirmUpload { ticket: ticket + 1 });
    // Taken after the confirm above, and refused while the upload asks.
    send(&app, CapturesIntent::Export { capture: NAME.to_owned() });
    let model = told(&app, "an upload is running").await;

    let Some(JobModel::UploadConfirm { ticket: shown, .. }) = model.captures.job else {
        panic!("the confirm left: {:?}", model.captures.job);
    };
    assert_eq!(shown, ticket);
    assert!(!heard(&listener), "something was sent");
    app.shutdown().await;
}

/// A local listener that answers one request per `(status, body)` in turn, holding the answer at
/// `held` until the sender is sent to or dropped. Hands back its base and that sender.
fn serve_held(answers: &[(&str, &str)], held: usize) -> (String, mpsc::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local listener");
    let base = format!("http://{}", listener.local_addr().expect("its address"));
    let responses: Vec<String> = answers
        .iter()
        .map(|(status, body)| {
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        })
        .collect();
    let (release, released) = mpsc::channel();
    std::thread::spawn(move || {
        for (at, response) in responses.iter().enumerate() {
            let (mut stream, _) = listener.accept().expect("a request");
            read_request(&mut stream);
            if at == held {
                let _ = released.recv();
            }
            stream.write_all(response.as_bytes()).expect("writing the answer");
        }
    });
    (base, release)
}

/// Read one request whole: its headers, then the body their `Content-Length` gives.
fn read_request(stream: &mut TcpStream) {
    let mut request = Vec::new();
    let mut buf = [0u8; 8192];
    let header_end = loop {
        let n = stream.read(&mut buf).expect("reading the request");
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
        .map_or(0, |n| n.trim().parse::<usize>().expect("a length"));
    while request.len() < header_end + length {
        let n = stream.read(&mut buf).expect("reading the body");
        assert!(n > 0, "the client hung up mid-body");
        request.extend_from_slice(&buf[..n]);
    }
}

#[tokio::test]
async fn app_keeps_upload_sheet_when_dismissed_before_data_is_sent() {
    let dir = tempfile::tempdir().expect("temp dir");
    let _ = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    // WiGLE's answer is held, so its data has not reached the site.
    let (wigle_base, release) = serve_held(&[("200 OK", WIGLE_QUEUED)], 0);
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(&wigle_base)));
    loaded(&app, 1).await;
    let ticket = confirm(&app, UploadWhich::One(NAME.to_owned())).await;
    send(&app, CapturesIntent::ConfirmUpload { ticket });
    job(&app, |job| matches!(job, JobModel::Uploading { sent: false, .. })).await;

    send(&app, CapturesIntent::DismissJob);
    // Taken after the dismiss, and refused while the upload runs.
    send(&app, CapturesIntent::Export { capture: NAME.to_owned() });
    let model = told(&app, "an upload is running").await;
    assert!(
        matches!(model.captures.job, Some(JobModel::Uploading { sent: false, .. })),
        "the sheet closed before the data was sent: {:?}",
        model.captures.job
    );

    drop(release);
    let model = until(&app, |model| matches!(model.captures.job, Some(JobModel::Uploaded { .. })))
        .await
        .value;
    // The sheet shows how it ended, so no notice repeats it.
    let notice = model.notice.map(|notice| notice.line.text);
    assert_ne!(notice.as_deref(), Some(wording::captures::UPLOAD_FINISHED));
    app.shutdown().await;
}

#[tokio::test]
async fn app_closes_upload_sheet_and_ends_on_notice_when_dismissed_once_sent() {
    let dir = tempfile::tempdir().expect("temp dir");
    let _ = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    // WDGWars queues the part at once, and its job's first poll is held.
    let (wdgwars_base, release) = serve_held(
        &[
            ("202 Accepted", r#"{"ok":true,"job_id":42}"#),
            ("200 OK", r#"{"ok":true,"job_id":42,"status":"done","result":{"imported":2}}"#),
        ],
        1,
    );
    let keys = ApiKeys { wdgwars: "examplekey456".to_owned(), ..ApiKeys::default() };
    let endpoints = Endpoints { wdgwars: wdgwars_base, wigle: NOWHERE.to_owned() };
    let app = App::start(deps_with(dir.path(), keys, endpoints));
    loaded(&app, 1).await;
    let ticket = confirm(&app, UploadWhich::One(NAME.to_owned())).await;
    send(&app, CapturesIntent::ConfirmUpload { ticket });
    job(&app, |job| matches!(job, JobModel::Uploading { sent: true, .. })).await;

    send(&app, CapturesIntent::DismissJob);
    until(&app, |model| model.captures.job.is_none()).await;
    // The follow still writes the capture's upload record, so other jobs wait for it.
    send(&app, CapturesIntent::Export { capture: NAME.to_owned() });
    told(&app, "an upload is running").await;

    drop(release);
    let model = told(&app, wording::captures::UPLOAD_FINISHED).await;
    assert_eq!(model.notice.map(|notice| notice.line.tone), Some(Tone::Text));
    assert_eq!(model.captures.job, None);
    app.shutdown().await;
}

#[tokio::test]
async fn app_publishes_upload_refused_when_prepare_is_sent_for_a_test_capture() {
    let dir = tempfile::tempdir().expect("temp dir");
    let _ = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), true);
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(NOWHERE)));
    let listed = loaded(&app, 1).await;
    assert!(listed.captures.rows[0].test_data);

    send(&app, CapturesIntent::PrepareUpload { which: UploadWhich::One(NAME.to_owned()) });
    let refused = job(&app, |job| matches!(job, JobModel::UploadRefused { .. })).await;

    let lines = vec![TextLine::new("a simulated capture is never uploaded", Tone::Warning)];
    assert_eq!(refused, JobModel::UploadRefused { lines, needs_keys: false });
    app.shutdown().await;
}

#[tokio::test]
async fn app_refuses_delete_when_an_upload_is_under_way() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(NOWHERE)));
    loaded(&app, 1).await;
    let ticket = confirm(&app, UploadWhich::One(NAME.to_owned())).await;

    send(&app, CapturesIntent::Delete { what: DeleteWhat::Capture(NAME.to_owned()) });
    let model = told(&app, "an upload is running").await;

    assert!(
        matches!(model.captures.job, Some(JobModel::UploadConfirm { ticket: shown, .. }) if shown == ticket),
        "{:?}",
        model.captures.job
    );
    assert!(db.is_file());
    send(&app, CapturesIntent::CancelUpload);
    app.shutdown().await;
}

#[tokio::test]
async fn app_refuses_delete_when_a_canceled_prepare_still_lives() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    // The prepare waits on the blocking pool until the test releases it.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    let before_prepare = Arc::new(move || {
        let _ = held.lock().expect("the hold").recv();
    });
    let seams = Seams { before_prepare: Some(before_prepare), ..Seams::default() };
    let app = App::start_with_seams(deps_with(dir.path(), wigle_only(), endpoints(NOWHERE)), seams);
    loaded(&app, 1).await;
    send(&app, CapturesIntent::PrepareUpload { which: UploadWhich::One(NAME.to_owned()) });
    job(&app, |job| *job == JobModel::UploadPreparing { captures: 1 }).await;
    send(&app, CapturesIntent::CancelUpload);
    until(&app, |model| model.captures.job.is_none()).await;

    let delete = || CapturesIntent::Delete { what: DeleteWhat::Capture(NAME.to_owned()) };
    send(&app, delete());
    let model = told(&app, "the upload is still stopping").await;
    assert_eq!(model.captures.job, None);
    assert!(db.is_file());

    // Released, the canceled prepare reports, and the same delete then asks.
    release.send(()).expect("the prepare is held");
    let asked = timeout(WAIT, async {
        loop {
            send(&app, delete());
            let confirm = |model: &AppModel| {
                matches!(model.captures.job, Some(JobModel::DeleteConfirm { .. }))
            };
            if timeout(Duration::from_millis(50), until(&app, confirm)).await.is_ok() {
                return;
            }
        }
    })
    .await;
    assert!(asked.is_ok(), "the delete never asked");
    assert!(db.is_file(), "a confirm deletes nothing");
    app.shutdown().await;
}

#[tokio::test]
async fn app_ignores_export_when_an_upload_holds_the_slot() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    let _ = dated_capture(&captures, STAMP, two_rows(), false);
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(NOWHERE)));
    loaded(&app, 1).await;
    let ticket = confirm(&app, UploadWhich::One(NAME.to_owned())).await;

    send(&app, CapturesIntent::Export { capture: NAME.to_owned() });
    let model = told(&app, "an upload is running").await;

    assert!(
        matches!(model.captures.job, Some(JobModel::UploadConfirm { ticket: shown, .. }) if shown == ticket),
        "{:?}",
        model.captures.job
    );
    assert!(capture::exports(&captures).expect("listing the exports").is_empty());
    send(&app, CapturesIntent::CancelUpload);
    app.shutdown().await;
}

#[tokio::test]
async fn app_notes_test_captures_when_all_new_is_prepared() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    let _ = dated_capture(&captures, STAMP, two_rows(), false);
    let _ = dated_capture(&captures, "2026-05-02-18-00-00", two_rows(), true);
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(NOWHERE)));
    loaded(&app, 2).await;

    send(&app, CapturesIntent::PrepareUpload { which: UploadWhich::AllNew });
    let JobModel::UploadConfirm { sites, notes, .. } =
        job(&app, |job| matches!(job, JobModel::UploadConfirm { .. })).await
    else {
        unreachable!()
    };

    assert_eq!(notes, [TextLine::new("1 test capture, never uploaded", Tone::Warning)]);
    assert_eq!(sites.len(), 1, "{sites:?}");
    assert_eq!(sites[0].capture, Some(TextLine::new("2026-05-01 18:00", Tone::Text)));
    assert!(sites[0].ready);
    send(&app, CapturesIntent::CancelUpload);
    until(&app, |model| model.captures.job.is_none()).await;
    app.shutdown().await;
}

#[tokio::test]
async fn app_deletes_nothing_when_delete_ticket_is_stale() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    let app = App::start(deps(dir.path(), None));
    loaded(&app, 1).await;
    send(&app, CapturesIntent::Delete { what: DeleteWhat::Capture(NAME.to_owned()) });
    let JobModel::DeleteConfirm { ticket, line } =
        job(&app, |job| matches!(job, JobModel::DeleteConfirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(line.text, "delete this capture?");

    send(&app, CapturesIntent::ConfirmDelete { ticket: ticket + 1 });
    // Taken after the confirm above, and refused while the delete asks.
    send(&app, CapturesIntent::Export { capture: NAME.to_owned() });
    let model = told(&app, "a delete is waiting for its answer").await;

    assert_eq!(model.captures.job, Some(JobModel::DeleteConfirm { ticket, line }));
    assert!(db.is_file());
    app.shutdown().await;
}

#[tokio::test]
async fn app_deletes_only_exports_when_asked_for_all_exports() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    let exported = capture::export(&db, &[], "0.0.0").expect("exporting");
    let app = App::start(deps(dir.path(), None));
    let listed = loaded(&app, 1).await;
    assert_eq!(listed.captures.rows[0].exports.len(), 1);

    send(&app, CapturesIntent::Delete { what: DeleteWhat::AllExports });
    let JobModel::DeleteConfirm { ticket, line } =
        job(&app, |job| matches!(job, JobModel::DeleteConfirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(line.text, "delete all 1 export?");
    send(&app, CapturesIntent::ConfirmDelete { ticket });
    let deleted = job(&app, |job| matches!(job, JobModel::Deleted { .. })).await;

    assert_eq!(deleted, JobModel::Deleted { line: TextLine::new("deleted 1 export", Tone::Ok) });
    assert!(db.is_file());
    assert!(exported.files.iter().all(|file| !file.exists()));
    until(&app, |model| {
        model.captures.rows.len() == 1 && model.captures.rows[0].exports.is_empty()
    })
    .await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_skips_running_capture_when_everything_is_deleted() {
    let dir = tempfile::tempdir().expect("temp dir");
    let older = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    let app = App::start_with_simulator(deps(dir.path(), None), |nodes| Ok(fleet(nodes)));
    app.send(Intent::Device(DeviceIntent::Simulate { nodes: 3 })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    let start = ScanIntent::Start { bluetooth: false, utc_offset_s: 0 };
    app.send(Intent::Scan(start)).expect("the app takes it");
    let model = until(&app, |model| {
        model.captures.rows.len() == 2 && model.captures.rows.iter().any(|card| card.running)
    })
    .await
    .value;
    let running = model.captures.rows.iter().find(|card| card.running).expect("the running card");
    let running = dir.path().join("captures").join(&running.capture);
    let locked = model
        .captures
        .rows
        .iter()
        .find(|card| card.running)
        .and_then(|card| card.can.delete.as_ref().map(|line| line.text.clone()));
    assert_eq!(locked.as_deref(), Some("capture running"));

    send(&app, CapturesIntent::Delete { what: DeleteWhat::Everything });
    let JobModel::DeleteConfirm { ticket, line } =
        job(&app, |job| matches!(job, JobModel::DeleteConfirm { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(line.text, "delete 1 capture; the running capture stays?");
    send(&app, CapturesIntent::ConfirmDelete { ticket });
    let deleted = job(&app, |job| matches!(job, JobModel::Deleted { .. })).await;

    assert_eq!(deleted, JobModel::Deleted { line: TextLine::new("deleted 1 capture", Tone::Ok) });
    assert!(!older.exists());
    assert!(running.is_file());
    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Summary).await;
    app.shutdown().await;
}

#[tokio::test]
async fn app_publishes_upload_refused_when_no_key_is_set() {
    let dir = tempfile::tempdir().expect("temp dir");
    let _ = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    let app = App::start(deps(dir.path(), None));
    let listed = loaded(&app, 1).await;
    assert_eq!(listed.captures.rows[0].wigle.text, "no key");

    send(&app, CapturesIntent::PrepareUpload { which: UploadWhich::One(NAME.to_owned()) });
    let refused = job(&app, |job| matches!(job, JobModel::UploadRefused { .. })).await;

    let lines = vec![TextLine::new("add upload keys on the Settings tab", Tone::Warning)];
    assert_eq!(refused, JobModel::UploadRefused { lines, needs_keys: true });
    app.shutdown().await;
}

#[tokio::test]
async fn app_replaces_an_ended_job_when_another_starts() {
    let dir = tempfile::tempdir().expect("temp dir");
    let _ = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    let app = App::start(deps(dir.path(), None));
    loaded(&app, 1).await;
    send(&app, CapturesIntent::PrepareUpload { which: UploadWhich::One(NAME.to_owned()) });
    job(&app, |job| matches!(job, JobModel::UploadRefused { .. })).await;

    send(&app, CapturesIntent::Export { capture: NAME.to_owned() });
    let exported = job(&app, |job| matches!(job, JobModel::Exported { .. })).await;

    assert!(matches!(exported, JobModel::Exported { ref capture, .. } if capture == NAME));
    send(&app, CapturesIntent::DismissJob);
    until(&app, |model| model.captures.job.is_none()).await;
    app.shutdown().await;
}

#[tokio::test]
async fn app_shares_database_and_wal_when_checkpoint_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = captures_dir(dir.path()).join(NAME);
    std::fs::write(&db, vec![b'x'; 4096]).expect("writing the file");
    std::fs::write(wal_of(&db), vec![b'y'; 4096]).expect("writing its WAL");
    let app = App::start(deps(dir.path(), None));
    let listed = loaded(&app, 1).await;
    assert!(listed.captures.rows[0].unreadable);

    let (what, to) = (ShareWhat::Database, ShareTo::Share);
    send(&app, CapturesIntent::PrepareShare { capture: NAME.to_owned(), what, to });
    let shared = job(&app, |job| matches!(job, JobModel::ShareReady { .. })).await;

    let JobModel::ShareReady { to, paths, mime, .. } = shared else { unreachable!() };
    assert_eq!(to, ShareTo::Share);
    assert_eq!(paths, [absolute(&db), absolute(&wal_of(&db))]);
    assert_eq!(mime, "application/octet-stream");
    let notice = app.model().value.notice.map(|notice| notice.line);
    let folded = TextLine::new("the capture could not be folded into one file", Tone::Warning);
    assert_eq!(notice, Some(folded));
    app.shutdown().await;
}

#[tokio::test]
async fn app_shares_database_alone_when_checkpoint_fails_without_wal() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = captures_dir(dir.path()).join(NAME);
    std::fs::write(&db, vec![b'x'; 4096]).expect("writing the file");
    let app = App::start(deps(dir.path(), None));
    let listed = loaded(&app, 1).await;
    assert!(listed.captures.rows[0].unreadable);

    let (what, to) = (ShareWhat::Database, ShareTo::Share);
    send(&app, CapturesIntent::PrepareShare { capture: NAME.to_owned(), what, to });
    let shared = job(&app, |job| matches!(job, JobModel::ShareReady { .. })).await;

    let JobModel::ShareReady { paths, mime, .. } = shared else { unreachable!() };
    assert!(!wal_of(&db).exists());
    assert_eq!(paths, [absolute(&db)]);
    assert_eq!(mime, "application/vnd.sqlite3");
    // Nothing was left unfolded, so nothing is said.
    assert_eq!(app.model().value.notice, None);
    app.shutdown().await;
}

#[tokio::test]
async fn app_checkpoints_capture_when_share_is_prepared() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = left_open(&captures_dir(dir.path()), STAMP);
    let app = App::start(deps(dir.path(), None));
    loaded(&app, 1).await;

    let (what, to) = (ShareWhat::Database, ShareTo::Save);
    send(&app, CapturesIntent::PrepareShare { capture: NAME.to_owned(), what, to });
    let shared = job(&app, |job| matches!(job, JobModel::ShareReady { .. })).await;

    let JobModel::ShareReady { to, paths, mime, .. } = shared else { unreachable!() };
    assert_eq!(to, ShareTo::Save);
    assert_eq!(paths, [absolute(&db)]);
    assert_eq!(mime, "application/vnd.sqlite3");
    app.shutdown().await;
    // The `.db` alone holds every row.
    if wal_of(&db).exists() {
        std::fs::rename(wal_of(&db), dir.path().join("moved-wal")).expect("moving the WAL away");
    }
    assert_eq!(sightings_in(&db), Some(2));
}

#[tokio::test]
async fn app_exports_first_when_sharing_an_export_that_does_not_exist() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    let _ = dated_capture(&captures, STAMP, two_rows(), false);
    let app = App::start(deps(dir.path(), None));
    loaded(&app, 1).await;

    let (what, to) = (ShareWhat::Export, ShareTo::Share);
    send(&app, CapturesIntent::PrepareShare { capture: NAME.to_owned(), what, to });
    let shared = job(&app, |job| matches!(job, JobModel::ShareReady { .. })).await;

    let JobModel::ShareReady { paths, mime, .. } = shared else { unreachable!() };
    let export = captures.join("wartui-2026-05-01-18-00-00.csv.gz");
    assert_eq!(paths, [absolute(&export)]);
    assert_eq!(mime, "application/gzip");
    assert!(export.is_file());
    until(&app, |model| !model.captures.rows[0].exports.is_empty()).await;
    app.shutdown().await;
}

#[tokio::test]
async fn app_removes_leftover_upload_directories_when_started() {
    let dir = tempfile::tempdir().expect("temp dir");
    let temp = dir.path().join("temp");
    // A killed upload's directory, its pid no live process's.
    let leftover = temp.join("wartui-2026-05-01-18-00-00.999999999-0.upload");
    std::fs::create_dir_all(&leftover).expect("creating the leftover");
    std::fs::write(leftover.join("part.csv.gz"), b"part").expect("writing a part");
    let other = temp.join("not-an-upload");
    std::fs::create_dir_all(&other).expect("creating another directory");

    let app = App::start(deps(dir.path(), None));
    until(&app, |model| model.captures.loaded).await;

    assert!(!leftover.exists());
    assert!(other.is_dir());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_shows_no_os_words_when_captures_could_not_be_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    // A file where the directory goes, so the read fails in the OS's words.
    std::fs::write(dir.path().join("captures"), b"not a directory").expect("writing the file");
    let app = App::start(deps(dir.path(), None));
    let model =
        until(&app, |model| model.captures.loaded && model.captures.error.is_some()).await.value;
    let error = model.captures.error.expect("a line").text;
    assert_eq!(error, wording::captures::NOT_READ);
    assert!(!error.contains("os error"), "{error}");
    app.shutdown().await;
}

#[tokio::test]
async fn app_says_upload_folder_not_created_when_temp_cannot_be_made() {
    let dir = tempfile::tempdir().expect("temp dir");
    let _ = dated_capture(&captures_dir(dir.path()), STAMP, two_rows(), false);
    // A file where the upload's folder goes, so making it fails in the OS's words.
    std::fs::write(dir.path().join("temp"), b"not a directory").expect("writing the file");
    let app = App::start(deps_with(dir.path(), wigle_only(), endpoints(NOWHERE)));
    let _ = loaded(&app, 1).await;
    send(&app, CapturesIntent::PrepareUpload { which: UploadWhich::One(NAME.to_owned()) });
    let JobModel::Failed { line } = job(&app, |job| matches!(job, JobModel::Failed { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(line.text, wording::UPLOAD_FOLDER_NOT_CREATED);
    assert!(!line.text.contains("os error"), "{}", line.text);
    app.shutdown().await;
}
