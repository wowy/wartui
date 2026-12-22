//! The upload batch: prepare, confirm, send, cancel and stop, against local listeners only.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use wartui_app::settings::ApiKeys;
use wartui_app::upload::batch::{
    Batch, Ended, PrepareJob, Report, Reported, Request, SendJob, SendState, Stage, all_new_summary,
};
use wartui_app::upload::testing::{
    EPOCH_MS, dated_capture, serve_once, serve_sequence_held, sighting,
};
use wartui_app::upload::{Endpoints, Prepare, Refusal};
use wartui_core::record::Record;
use wartui_core::store::{
    CaptureInfo, Store, StoreConfig, UploadSite, open_readwrite, record_upload,
};

/// A local server for a site the test should never reach.
const NOWHERE: &str = "http://127.0.0.1:9";

/// WiGLE's answer when it queues an upload.
const WIGLE_QUEUED: &str =
    r#"{"success":true,"results":{"transids":[{"transId":"20261122-00017"}]}}"#;

fn two_rows() -> Vec<Record> {
    vec![
        sighting([2, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
        sighting([2, 0, 0, 0, 0, 2], EPOCH_MS + 1_000, Some(37.1)),
    ]
}

fn keys(wdgwars: &str, wigle_name: &str, wigle_token: &str) -> ApiKeys {
    ApiKeys {
        wdgwars: wdgwars.to_owned(),
        wigle_name: wigle_name.to_owned(),
        wigle_token: wigle_token.to_owned(),
    }
}

fn both() -> ApiKeys {
    keys("secret", "AIDexamplename", "exampletoken789")
}

fn wigle_only() -> ApiKeys {
    keys("", "AIDexamplename", "exampletoken789")
}

fn request(captures: Vec<PathBuf>, keys: ApiKeys, all_new: bool) -> Request {
    // Beside the first capture, as the Pager's loot holds both.
    let parts_dir =
        captures.first().and_then(|db| db.parent()).map_or_else(std::env::temp_dir, Path::to_owned);
    Request {
        captures,
        keys,
        excluded_ssids: Vec::new(),
        all_new,
        parts_dir,
        version: "0.0.0".to_owned(),
    }
}

fn single(db: &Path, keys: ApiKeys) -> Request {
    request(vec![db.to_owned()], keys, false)
}

fn batch(wdgwars: &str, wigle: &str) -> Batch {
    Batch::new(Endpoints { wdgwars: wdgwars.to_owned(), wigle: wigle.to_owned() })
}

/// The upload directories in `dir`, one a site of each capture prepared.
fn upload_dirs(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".upload"))
        .collect()
}

/// Reports onto `tx`, as a front end's channel takes them.
fn reporter(tx: &Sender<Report>) -> impl Fn(Report) + Send + Sync + 'static {
    let tx = tx.clone();
    move |report| {
        let _ = tx.send(report);
    }
}

fn run_prepare(job: PrepareJob, tx: &Sender<Report>) {
    let report = reporter(tx);
    std::thread::spawn(move || job.run(report));
}

fn run_send(job: SendJob, tx: &Sender<Report>) {
    let report = reporter(tx);
    std::thread::spawn(move || job.run(report));
}

/// Feed the jobs' reports in, as a front end's loop does, running each prepare handed back, until
/// `done` holds. Fails after `secs`. Gives the finish, once the batch has finished.
fn pump_until(
    batch: &mut Batch,
    tx: &Sender<Report>,
    rx: &Receiver<Report>,
    secs: u64,
    done: impl Fn(&Batch) -> bool,
) -> Option<Reported> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut finished = None;
    loop {
        while let Ok(report) = rx.try_recv() {
            let (reported, released) = batch.on_report(report);
            if let Some(job) = released {
                run_prepare(job, tx);
            }
            if matches!(reported, Reported::Finished { .. }) {
                finished = Some(reported);
            }
        }
        if done(batch) {
            return finished;
        }
        assert!(Instant::now() < deadline, "timed out: {:?}", batch.stage());
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn confirming(batch: &Batch) -> bool {
    matches!(batch.stage(), Stage::Confirming { .. })
}

fn ended(batch: &Batch) -> bool {
    matches!(batch.stage(), Stage::Ended(_))
}

/// The ticket of the confirm on show.
fn ticket(batch: &Batch) -> u64 {
    let &Stage::Confirming { ticket, .. } = batch.stage() else {
        panic!("no confirm on show: {:?}", batch.stage());
    };
    ticket
}

/// Prepare `request`, then confirm and send it, to its end.
fn upload_all(batch: &mut Batch, request: Request) -> Option<Reported> {
    let (tx, rx) = channel();
    run_prepare(batch.start(request).expect("a prepare"), &tx);
    pump_until(batch, &tx, &rx, 10, confirming);
    run_send(batch.confirm(ticket(batch)).expect("the confirm on show"), &tx);
    pump_until(batch, &tx, &rx, 20, ended)
}

/// Whether anything connected to `listener`.
fn heard(listener: &TcpListener) -> bool {
    std::thread::sleep(Duration::from_millis(200));
    listener.set_nonblocking(true).unwrap();
    listener.accept().is_ok()
}

#[test]
fn upload_batch_sends_nothing_when_ticket_is_stale() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mut batch = batch(&base, &base);
    let (tx, rx) = channel();

    run_prepare(batch.start(single(&db, both())).expect("a prepare"), &tx);
    pump_until(&mut batch, &tx, &rx, 10, confirming);
    let old = ticket(&batch);
    assert!(batch.confirm(old.wrapping_add(1)).is_err(), "sent on another ticket");
    assert!(confirming(&batch), "a stale ticket changed the stage");

    // A later confirm of the same capture takes a ticket of its own.
    batch.cancel();
    assert!(batch.confirm(old).is_err(), "sent with no confirm on show");
    run_prepare(batch.start(single(&db, both())).expect("a prepare"), &tx);
    pump_until(&mut batch, &tx, &rx, 10, confirming);
    assert_ne!(ticket(&batch), old);
    assert!(batch.confirm(old).is_err(), "sent on the earlier confirm's ticket");
    assert!(confirming(&batch));
    batch.cancel();
    assert!(!heard(&listener), "the upload was sent anyway");
}

#[test]
fn upload_batch_sends_once_when_confirmed_twice() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    // It panics on a second request.
    let (wigle_base, wigle) = serve_once("200 OK", WIGLE_QUEUED);
    let mut batch = batch(NOWHERE, &wigle_base);
    let (tx, rx) = channel();

    run_prepare(batch.start(single(&db, wigle_only())).expect("a prepare"), &tx);
    pump_until(&mut batch, &tx, &rx, 10, confirming);
    let ticket = ticket(&batch);
    let job = batch.confirm(ticket).expect("the confirm on show");
    assert!(batch.confirm(ticket).is_err(), "a second yes made a second send");
    run_send(job, &tx);
    let finished = pump_until(&mut batch, &tx, &rx, 20, ended);
    assert_eq!(finished, Some(Reported::Finished { failed: Vec::new(), unsent: Vec::new() }));
    wigle.join().unwrap();
}

#[test]
fn upload_batch_ignores_report_when_generation_has_moved_on() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let mut batch = batch(NOWHERE, NOWHERE);
    let (tx, rx) = channel();

    // The first prepare runs to its end, and its report is held back until the batch moves on.
    let first = batch.start(single(&db, wigle_only())).expect("a prepare");
    let (held_tx, held_rx) = channel();
    first.run(reporter(&held_tx));
    let held = held_rx.recv().unwrap();
    batch.cancel();
    assert!(batch.start(single(&db, wigle_only())).is_none(), "beside a live prepare");

    let (reported, second) = batch.on_report(held);
    assert_eq!(reported, Reported::Ignored);
    assert!(
        matches!(batch.stage(), Stage::Preparing { .. }),
        "the canceled prepare filled the confirm: {:?}",
        batch.stage()
    );
    run_prepare(second.expect("the waiting prepare"), &tx);
    pump_until(&mut batch, &tx, &rx, 10, confirming);
    batch.cancel();
}

#[test]
fn upload_batch_stops_before_next_capture_when_stopped() {
    let tmp = tempfile::tempdir().unwrap();
    let newer = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let older = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    // Only the first capture's job, its answer held until the stop; a send of the second would
    // fail the join.
    let (base, held, server) =
        serve_sequence_held(&[("202 Accepted", r#"{"ok":true,"job_id":42}"#)], 0);
    let mut batch = batch(&base, NOWHERE);
    let (tx, rx) = channel();
    let all_new = request(vec![newer, older.clone()], keys("secret", "", ""), true);
    run_prepare(batch.start(all_new).expect("a prepare"), &tx);
    pump_until(&mut batch, &tx, &rx, 10, confirming);
    run_send(batch.confirm(ticket(&batch)).expect("the confirm on show"), &tx);

    // The first capture's part is at the site.
    held.arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!batch.stopping());
    batch.stop();
    assert!(batch.stopping());
    drop(held.release);
    let finished = pump_until(&mut batch, &tx, &rx, 20, ended);
    assert!(!batch.stopping(), "none is under way");

    let expected = Reported::Finished { failed: Vec::new(), unsent: vec![older.clone()] };
    assert_eq!(finished, Some(expected));
    let Stage::Ended(Ended::Sent { sends, died, unsent, .. }) = batch.stage() else {
        panic!("not sent: {:?}", batch.stage());
    };
    assert!(!died, "an operator's stop read as a fault");
    assert_eq!(unsent, &[older]);
    assert!(matches!(&sends[0].state, SendState::Done(outcome) if !outcome.failed()), "{sends:?}");
    assert!(matches!(sends[1].state, SendState::Stopped), "{sends:?}");
    assert!(upload_dirs(tmp.path()).is_empty(), "{:?}", upload_dirs(tmp.path()));
    server.join().unwrap();
}

#[test]
fn upload_batch_waits_for_live_prepare_when_started_again() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let mut batch = batch(NOWHERE, NOWHERE);
    let (tx, rx) = channel();

    let first = batch.start(single(&db, wigle_only())).expect("a prepare");
    assert!(batch.start(single(&db, wigle_only())).is_none(), "two prepares at once");
    assert!(batch.prepare_lives());
    assert!(matches!(batch.stage(), Stage::Preparing { .. }), "{:?}", batch.stage());

    // The first was left, so it reports nothing prepared, and hands over to the second.
    first.run(reporter(&tx));
    let (reported, second) = batch.on_report(rx.recv().unwrap());
    assert_eq!(reported, Reported::Ignored);
    assert!(batch.prepare_lives(), "the waiting prepare was not handed out");
    run_prepare(second.expect("the waiting prepare"), &tx);
    pump_until(&mut batch, &tx, &rx, 10, confirming);
    assert!(!batch.prepare_lives());
    batch.cancel();
}

#[test]
fn upload_batch_skips_a_site_when_it_was_already_sent_the_capture() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (wigle_base, wigle) = serve_once("200 OK", WIGLE_QUEUED);
    let mut batch = batch(NOWHERE, &wigle_base);
    upload_all(&mut batch, single(&db, wigle_only()));
    wigle.join().unwrap();

    // WiGLE has the capture; WDGWars does not.
    let (tx, rx) = channel();
    run_prepare(batch.start(single(&db, both())).expect("a prepare"), &tx);
    pump_until(&mut batch, &tx, &rx, 10, confirming);
    let Stage::Confirming { found, .. } = batch.stage() else { unreachable!() };
    let outcomes = found[0].outcome.as_ref().expect("prepared");
    assert!(
        matches!(
            outcomes[..],
            [
                (UploadSite::Wdgwars, Prepare::Ready(_)),
                (UploadSite::Wigle, Prepare::AlreadySent(_))
            ]
        ),
        "{outcomes:?}"
    );

    run_send(batch.confirm(ticket(&batch)).expect("the confirm on show"), &tx);
    let Stage::Sending { sends, .. } = batch.stage() else { unreachable!() };
    let sites: Vec<UploadSite> = sends.iter().map(|send| send.site).collect();
    assert_eq!(sites, [UploadSite::Wdgwars]);
    // WDGWars is a closed port, so its send fails, and WiGLE is not asked again.
    let finished = pump_until(&mut batch, &tx, &rx, 20, ended);
    let failed = Reported::Finished { failed: vec![UploadSite::Wdgwars], unsent: Vec::new() };
    assert_eq!(finished, Some(failed));
}

#[test]
fn upload_batch_refuses_running_capture_alone_when_all_new() {
    let tmp = tempfile::tempdir().unwrap();
    let sent = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let fresh = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    // A capture still running: its store stays open throughout, started now.
    let running = tmp.path().join("wartui-2026-05-03-18-00-00.db");
    let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
    let store = Store::create(&StoreConfig::new(&running), &info, now).unwrap();
    assert_eq!(store.submit(two_rows()), 0);
    let conn = open_readwrite(&sent).unwrap();
    record_upload(&conn, UploadSite::Wigle, EPOCH_MS, "20261121-00001", 2).unwrap();

    let (wigle_base, wigle) = serve_once("200 OK", WIGLE_QUEUED);
    let mut batch = batch(NOWHERE, &wigle_base);
    let (tx, rx) = channel();
    let captures = vec![running.clone(), fresh.clone(), sent];
    let job = batch.start(request(captures, wigle_only(), true)).expect("a prepare");
    run_prepare(job, &tx);
    pump_until(&mut batch, &tx, &rx, 10, confirming);
    let Stage::Confirming { found, .. } = batch.stage() else { unreachable!() };
    let summary = all_new_summary(found);
    let ready: Vec<&Path> = summary.ready.iter().map(|found| found.path.as_path()).collect();
    assert_eq!((ready, summary.up_to_date), (vec![fresh.as_path()], 1));
    assert!(
        matches!(summary.refused[..], [(path, Refusal::Running)] if path == running),
        "{found:?}"
    );

    // The rest go: one upload, to the one capture not yet sent.
    run_send(batch.confirm(ticket(&batch)).expect("the confirm on show"), &tx);
    let finished = pump_until(&mut batch, &tx, &rx, 20, ended);
    assert_eq!(finished, Some(Reported::Finished { failed: Vec::new(), unsent: Vec::new() }));
    wigle.join().unwrap();
    store.close();
}

#[test]
fn upload_batch_refuses_every_site_when_capture_is_test_data() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), true);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mut batch = batch(&base, &base);
    let (tx, rx) = channel();

    run_prepare(batch.start(single(&db, both())).expect("a prepare"), &tx);
    pump_until(&mut batch, &tx, &rx, 10, ended);
    let Stage::Ended(Ended::Nothing { found, .. }) = batch.stage() else {
        panic!("not refused: {:?}", batch.stage());
    };
    assert!(matches!(found[0].outcome, Err(Refusal::TestData)), "{found:?}");
    assert!(batch.confirm(0).is_err() && batch.confirm(1).is_err());
    assert!(!heard(&listener), "test data was sent");
}

#[test]
fn upload_batch_ends_with_no_keys_when_no_site_has_credentials() {
    let mut batch = batch(NOWHERE, NOWHERE);
    let job = batch.start(single(Path::new("absent.db"), ApiKeys::default()));
    assert!(job.is_none(), "prepared with no keys");
    assert!(matches!(batch.stage(), Stage::Ended(Ended::NoKeys)), "{:?}", batch.stage());
    assert!(!batch.under_way());
    assert!(!batch.prepare_lives());
}
