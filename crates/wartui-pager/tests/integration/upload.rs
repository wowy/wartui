//! The upload machine: prepare, confirm, send, and the pages it shows on the way, against local
//! listeners only.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pagerctl::Buttons;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use wartui_app::settings::ApiKeys;
use wartui_app::upload::Endpoints;
use wartui_app::upload::testing::{
    EPOCH_MS, dated_capture, serve_once, serve_sequence, serve_sequence_held, sighting,
};
use wartui_core::record::Record;
use wartui_core::store::{Connection, UploadSite};
use wartui_pager::capture::Summary;
use wartui_pager::ui::{
    Effect, HomeItem, MENU_UPLOAD, Page, PageStage, Screen, StopConfirm, Target, Tone, UiState,
};
use wartui_pager::upload::{Report, Reported, Request, Upload};
use wartui_pager::wording;
use wartui_proto::bus::NodeBoard;

use crate::common::{fleet_of, view};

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

/// Where `captures` build their parts: beside the first, as the Pager's loot holds both.
fn parts_dir(captures: &[PathBuf]) -> PathBuf {
    captures.first().and_then(|db| db.parent()).map_or_else(std::env::temp_dir, Path::to_owned)
}

fn single(db: PathBuf, keys: ApiKeys) -> Request {
    let parts_dir = parts_dir(std::slice::from_ref(&db));
    let captures = vec![db];
    Request { captures, keys, excluded_ssids: Vec::new(), config: None, all_new: false, parts_dir }
}

fn all_new(captures: Vec<PathBuf>, keys: ApiKeys) -> Request {
    let parts_dir = parts_dir(&captures);
    Request { captures, keys, excluded_ssids: Vec::new(), config: None, all_new: true, parts_dir }
}

/// The names in `dir`.
fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

/// The upload directories in `dir`, one a site of each capture prepared.
fn upload_dirs(dir: &Path) -> Vec<String> {
    names(dir).into_iter().filter(|name| name.ends_with(".upload")).collect()
}

/// The part files in `dir`'s upload directories: built, or still being built.
fn part_files(dir: &Path) -> Vec<String> {
    upload_dirs(dir)
        .iter()
        .flat_map(|upload| names(&dir.join(upload)))
        .filter(|name| name.ends_with(".csv.gz") || name.ends_with(".part"))
        .collect()
}

/// An upload whose sites are at `wdgwars` and `wigle`, and the channel its threads report on.
fn upload(wdgwars: &str, wigle: &str) -> (Upload, UnboundedReceiver<Report>) {
    let (tx, rx) = unbounded_channel();
    let endpoints = Endpoints { wdgwars: wdgwars.to_owned(), wigle: wigle.to_owned() };
    (Upload::new(endpoints, tx), rx)
}

/// Feed the threads' reports in, as the loop does, until `done` holds. Fails after `secs`. Gives
/// the finish, once the upload has finished.
fn pump_until(
    upload: &mut Upload,
    rx: &mut UnboundedReceiver<Report>,
    secs: u64,
    done: impl Fn(&Upload) -> bool,
) -> Option<Reported> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut finished = None;
    loop {
        while let Ok(report) = rx.try_recv() {
            let reported = upload.on_report(report);
            if matches!(reported, Reported::Finished { .. }) {
                finished = Some(reported);
            }
        }
        if done(upload) {
            return finished;
        }
        assert!(Instant::now() < deadline, "timed out: {:?}", upload.page());
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn at(stage: PageStage) -> impl Fn(&Upload) -> bool {
    move |upload| upload.page().stage == stage
}

/// Whether a line of `page` contains `needle`.
fn has(page: &Page, needle: &str) -> bool {
    page.lines.iter().any(|(line, _)| line.contains(needle))
}

/// The tone of the first line of `page` that contains `needle`.
fn tone_of(page: &Page, needle: &str) -> Option<Tone> {
    page.lines.iter().find(|(line, _)| line.contains(needle)).map(|(_, tone)| *tone)
}

/// Whether anything connected to `listener`.
fn heard(listener: &TcpListener) -> bool {
    std::thread::sleep(Duration::from_millis(200));
    listener.set_nonblocking(true).unwrap();
    listener.accept().is_ok()
}

#[test]
fn upload_sends_to_both_sites_when_confirmed() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    // A second request, such as a poll of the job, fails the join.
    let (wdgwars_base, wdgwars) = serve_once("202 Accepted", r#"{"ok":true,"job_id":42}"#);
    let (wigle_base, wigle) = serve_once("200 OK", WIGLE_QUEUED);
    let (mut upload, mut rx) = upload(&wdgwars_base, &wigle_base);

    upload.start(single(db, both()));
    assert_eq!(upload.page().stage, PageStage::Working);
    assert!(upload.under_way());
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    let confirm = upload.page();
    assert_eq!(confirm.title, "Upload?");
    assert!(has(&confirm, "WDGWars  2 sightings  2 deduped"), "{confirm:?}");
    assert!(has(&confirm, "WiGLE  2 sightings  no dedup"), "{confirm:?}");
    assert!(has(&confirm, "first upload"), "{confirm:?}");

    upload.send();
    let sending = upload.page();
    assert_eq!(sending.stage, PageStage::Sending { left: 0 });
    let date = ("2026-05-01 18:00:00".to_owned(), Tone::Text);
    assert_eq!(sending.lines[0], date);
    assert!(has(&sending, "WDGWars sending"), "{sending:?}");
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));

    let ended = upload.page();
    assert_eq!(ended.lines[0], date);
    let queued = "WDGWars job 42 queued: import shows on wdgwars.pl";
    assert!(has(&ended, queued), "{ended:?}");
    assert_eq!(tone_of(&ended, queued), Some(Tone::Ok));
    assert!(has(&ended, "WiGLE queued 20261122-00017"), "{ended:?}");
    assert_eq!(tone_of(&ended, "WiGLE queued"), Some(Tone::Ok));
    assert!(!upload.under_way());
    assert!(upload_dirs(tmp.path()).is_empty(), "{:?}", names(tmp.path()));
    wdgwars.join().unwrap();
    wigle.join().unwrap();
}

#[test]
fn upload_sends_other_site_when_one_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    // A second request, such as a poll of the job, fails the join.
    let (wdgwars_base, wdgwars) = serve_once("202 Accepted", r#"{"ok":true,"job_id":42}"#);
    let wigle = TcpListener::bind("127.0.0.1:0").unwrap();
    let wigle_base = format!("http://{}", wigle.local_addr().unwrap());
    let (mut upload, mut rx) = upload(&wdgwars_base, &wigle_base);

    // A WiGLE name without its token.
    upload.start(single(db, keys("secret", "AIDexamplename", "")));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    let confirm = upload.page();
    assert_eq!(tone_of(&confirm, "WiGLE needs"), Some(Tone::Warning), "{confirm:?}");

    upload.send();
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    assert!(has(&upload.page(), "WDGWars job 42 queued"), "{:?}", upload.page());
    wdgwars.join().unwrap();
    assert!(!heard(&wigle), "WiGLE was sent to");
}

#[test]
fn upload_sends_each_capture_in_turn_when_all_new_is_confirmed() {
    let tmp = tempfile::tempdir().unwrap();
    let newer = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let older = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (wigle_base, wigle) = serve_sequence(&[("200 OK", WIGLE_QUEUED), ("200 OK", WIGLE_QUEUED)]);
    let (mut upload, mut rx) = upload(NOWHERE, &wigle_base);

    upload.start(all_new(vec![newer, older], wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    let confirm = upload.page();
    assert_eq!(confirm.title, "Upload all new?");
    assert!(has(&confirm, "2026-05-02 18:00:00"), "{confirm:?}");
    assert!(has(&confirm, "2026-05-01 18:00:00"), "{confirm:?}");

    upload.send();
    pump_until(&mut upload, &mut rx, 20, at(PageStage::Ended));
    let requests: Vec<String> =
        wigle.join().unwrap().iter().map(|r| String::from_utf8_lossy(r).into_owned()).collect();
    assert!(requests[0].contains("wartui-2026-05-02-18-00-00.csv.gz"), "{}", requests[0]);
    assert!(requests[1].contains("wartui-2026-05-01-18-00-00.csv.gz"), "{}", requests[1]);
}

#[test]
fn upload_holds_next_capture_when_earlier_one_is_sending() {
    let tmp = tempfile::tempdir().unwrap();
    let newer = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let older = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    // The first capture's answer is held, so it is in flight.
    let (base, held, server) = serve_sequence_held(
        &[
            ("202 Accepted", r#"{"ok":true,"job_id":42}"#),
            ("202 Accepted", r#"{"ok":true,"job_id":43}"#),
        ],
        0,
    );
    let (mut upload, mut rx) = upload(&base, NOWHERE);
    upload.start(all_new(vec![newer, older], keys("secret", "", "")));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    upload.send();
    assert!(has(&upload.page(), "WDGWars waiting ("), "{:?}", upload.page());

    held.arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    pump_until(&mut upload, &mut rx, 10, |upload| has(&upload.page(), "waiting for confirmation"));
    assert!(has(&upload.page(), "WDGWars waiting ("), "{:?}", upload.page());
    drop(held.release);
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let ended = upload.page();
    assert!(has(&ended, "WDGWars job 42 queued"), "{ended:?}");
    assert!(has(&ended, "WDGWars job 43 queued"), "{ended:?}");
    server.join().unwrap();
}

#[test]
fn upload_keeps_sending_and_shows_its_page_when_a_is_pressed_twice_on_summary() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    // The running capture's own upload, prepared before it stopped, its answer held.
    let (base, held, server) =
        serve_sequence_held(&[("202 Accepted", r#"{"ok":true,"job_id":42}"#)], 0);
    let (mut upload, mut rx) = upload(&base, NOWHERE);
    upload.start(single(db.clone(), keys("secret", "", "")));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    upload.send();
    held.arrived.recv_timeout(Duration::from_secs(10)).unwrap();

    // The capture stops, which drops an upload only when it is not sending yet.
    upload.cancel();
    let summary = Summary { path: db.clone(), written: 2, ..Summary::default() };
    let mut ui = UiState::at(Screen::Summary(summary.clone()));
    let ask = |ui: &mut UiState| {
        assert_eq!(ui.on_button(Buttons::A, None), Effect::Upload(Target::Capture(db.clone())));
        assert!(upload.under_way());
        ui.upload_busy(upload.page(), false, None);
    };
    ask(&mut ui);
    assert_eq!(ui.screen, Screen::Summary(summary.clone()));
    let busy = "another upload is in progress; press A again to see it";
    assert_eq!(ui.notice_in(None), Some((busy, Tone::Warning)));
    ask(&mut ui);
    let Screen::Upload { page, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
    assert_eq!((page, page.stage), (&upload.page(), PageStage::Sending { left: 0 }));
    assert_eq!(page.lines[0], ("2026-05-01 18:00:00".to_owned(), Tone::Text));
    // A lone capture has nothing to stop before. B leaves the page, and the first A says it again.
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    ask(&mut ui);
    assert_eq!((&ui.screen, ui.notice(None)), (&Screen::Summary(summary.clone()), Some(busy)));

    drop(held.release);
    let finished = pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let Some(Reported::Finished { failed, unsent }) = finished else { panic!("{finished:?}") };
    assert!(unsent.is_empty(), "nothing stopped it: {unsent:?}");
    ui.upload_ended(&failed, &unsent, None);
    assert_eq!(ui.screen, Screen::Summary(summary));
    assert_eq!(ui.notice(None), Some("upload finished"));
    server.join().unwrap();

    // A now asks for the Summary's capture, with nothing in its way.
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Upload(Target::Capture(db)));
    assert!(!upload.under_way());
    assert!(matches!(ui.screen, Screen::Upload { .. }), "{:?}", ui.screen);
}

/// Send `request` to a local site that holds its answer, then press A on the capture menu's upload
/// item while `running` is the running capture. Gives the ui as that left it to `check`, then lets
/// the upload end and presses A again, which asks for the running capture with nothing in its way.
fn menu_asks_while_sending(request: Request, running: &Path, check: impl Fn(&UiState, &Upload)) {
    let shown = view(&fleet_of(7, NodeBoard::Carrier14));
    let now = Some(shown.now_ms);
    let (base, held, server) =
        serve_sequence_held(&[("202 Accepted", r#"{"ok":true,"job_id":42}"#)], 0);
    let (mut upload, mut rx) = upload(&base, NOWHERE);
    upload.start(request);
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    upload.send();
    held.arrived.recv_timeout(Duration::from_secs(10)).unwrap();

    let mut ui = UiState::at(Screen::Menu { cursor: MENU_UPLOAD });
    assert_eq!(ui.on_button(Buttons::A, Some(&shown)), Effect::Upload(Target::Running));
    ui.upload_busy(upload.page(), upload.is_of(running), now);
    assert_eq!(upload.page().stage, PageStage::Sending { left: 0 }, "it carries on");
    check(&ui, &upload);

    drop(held.release);
    let finished = pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    assert_eq!(finished, Some(Reported::Finished { failed: Vec::new(), unsent: Vec::new() }));
    server.join().unwrap();
    ui.upload_page(upload.page());
    ui.upload_ended(&[], &[], now);
    if matches!(ui.screen, Screen::Upload { .. }) {
        assert_eq!(ui.on_button(Buttons::A, Some(&shown)), Effect::Redraw);
    } else {
        assert_eq!(ui.notice(now), Some("upload finished"));
    }
    assert!(!upload.under_way());
    assert_eq!(ui.on_button(Buttons::A, Some(&shown)), Effect::Upload(Target::Running));
}

#[test]
fn upload_shows_its_page_on_menu_when_running_capture_is_sending() {
    let tmp = tempfile::tempdir().unwrap();
    let running = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let request = single(running.clone(), keys("secret", "", ""));
    menu_asks_while_sending(request, &running, |ui, upload| {
        let Screen::Upload { page, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
        assert_eq!((page, page.stage), (&upload.page(), PageStage::Sending { left: 0 }));
        assert_eq!(ui.notice(None), None);
    });
}

#[test]
fn upload_leaves_menu_saying_so_when_another_capture_or_all_new_is_sending() {
    let tmp = tempfile::tempdir().unwrap();
    let running = dated_capture(tmp.path(), "2026-05-03-18-00-00", two_rows(), false);
    let one = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let other = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let key = || keys("secret", "", "");
    // An "Upload all new" is not the running capture's own, even one that holds nothing else.
    for request in
        [single(one, key()), all_new(vec![other], key()), all_new(vec![running.clone()], key())]
    {
        menu_asks_while_sending(request, &running, |ui, _| {
            assert_eq!(ui.screen, Screen::Menu { cursor: MENU_UPLOAD });
            assert_eq!(ui.notice_in(None), Some((wording::UPLOAD_BUSY, Tone::Warning)));
        });
    }
}

#[test]
fn upload_page_counts_bytes_then_waits_for_an_answer_when_sending() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let (base, held, server) = serve_sequence_held(&[("202 Accepted", r#"{"job_id":42}"#)], 0);
    let (mut upload, mut rx) = upload(&base, NOWHERE);
    upload.start(all_new(vec![db], keys("secret", "", "")));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    upload.send();
    assert!(has(&upload.page(), "WDGWars sending 0 / 1 kB"), "{:?}", upload.page());
    let answer = "WDGWars sent 1 kB, waiting for confirmation";
    pump_until(&mut upload, &mut rx, 10, |upload| has(&upload.page(), answer));
    assert_eq!(upload.page().stage, PageStage::Sending { left: 0 });
    drop(held.release);
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    assert!(has(&upload.page(), "WDGWars job 42 queued"), "{:?}", upload.page());
    server.join().unwrap();
}

/// Press `button` and do what the loop does with it, for an upload.
fn press(ui: &mut UiState, upload: &mut Upload, button: Buttons) {
    match ui.on_button(button, None) {
        Effect::SendUpload => {
            upload.send();
            ui.upload_page(upload.page());
        }
        Effect::StopUpload => {
            upload.stop();
            ui.upload_page(upload.page());
        }
        Effect::Upload(_) if upload.under_way() => ui.upload_busy(upload.page(), false, None),
        Effect::Redraw | Effect::None => {}
        other => panic!("{other:?}"),
    }
}

/// Feed the threads' reports in one at a time, showing the ui each page as the loop does, until
/// `done` holds. Gives the finish, once the upload has finished.
fn show_until(
    ui: &mut UiState,
    upload: &mut Upload,
    rx: &mut UnboundedReceiver<Report>,
    done: impl Fn(PageStage) -> bool,
) -> Option<Reported> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let stage = upload.page().stage;
        if done(stage) {
            return None;
        }
        assert!(Instant::now() < deadline, "timed out: {:?}", upload.page());
        let Ok(report) = rx.try_recv() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        let reported = upload.on_report(report);
        if reported != Reported::Ignored {
            ui.upload_page(upload.page());
        }
        if let Reported::Finished { failed, unsent } = &reported {
            ui.upload_ended(failed, unsent, None);
            return Some(reported);
        }
    }
}

/// "Upload all new" of `captures`, asked on Captures and up to its confirm.
fn all_new_asked(
    base: &str,
    captures: Vec<PathBuf>,
) -> (UiState, Upload, UnboundedReceiver<Report>) {
    let mut ui = UiState::at(Screen::Captures { list: Vec::new(), cursor: 0 });
    let (mut upload, mut rx) = upload(base, NOWHERE);
    assert!(matches!(ui.on_button(Buttons::A, None), Effect::Upload(Target::AllNew(_))));
    upload.start(all_new(captures, keys("secret", "", "")));
    show_until(&mut ui, &mut upload, &mut rx, |stage| stage == PageStage::Confirm);
    (ui, upload, rx)
}

/// Whether the ui's stop confirm is up, and the page under it.
fn stop_and_page(ui: &UiState) -> (StopConfirm, &Page) {
    let Screen::Upload { stop, page, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
    (*stop, page)
}

const JOB_42: (&str, &str) = ("202 Accepted", r#"{"ok":true,"job_id":42}"#);
const JOB_43: (&str, &str) = ("202 Accepted", r#"{"ok":true,"job_id":43}"#);
const JOB_44: (&str, &str) = ("202 Accepted", r#"{"ok":true,"job_id":44}"#);

#[test]
fn upload_stops_before_next_capture_and_leaves_no_files_when_stop_is_confirmed() {
    let tmp = tempfile::tempdir().unwrap();
    let newer = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let older = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    // Only the first capture's job, its answer held until the stop; a send of the second would
    // fail the join.
    let (base, held, server) = serve_sequence_held(&[JOB_42], 0);
    let (mut ui, mut upload, mut rx) = all_new_asked(&base, vec![newer, older.clone()]);
    assert_eq!(part_files(tmp.path()).len(), 2);
    // A sends, A asks, A stops.
    press(&mut ui, &mut upload, Buttons::A);
    // The first capture's part is at the site.
    held.arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    press(&mut ui, &mut upload, Buttons::A);
    assert_eq!(stop_and_page(&ui).0, StopConfirm::Open);
    press(&mut ui, &mut upload, Buttons::A);

    let says_stopping = |ui: &UiState| {
        let (stop, page) = stop_and_page(ui);
        assert_eq!((stop, page.stage), (StopConfirm::Closed, PageStage::Sending { left: 0 }));
        assert_eq!(page.lines[0], ("stopping after this capture".to_owned(), Tone::Warning));
    };
    says_stopping(&ui);
    // A does nothing more, and the page says so still when it is left and opened again.
    press(&mut ui, &mut upload, Buttons::A);
    says_stopping(&ui);
    press(&mut ui, &mut upload, Buttons::B);
    assert!(matches!(ui.screen, Screen::Captures { cursor: 0, .. }), "{:?}", ui.screen);
    press(&mut ui, &mut upload, Buttons::A);
    press(&mut ui, &mut upload, Buttons::A);
    says_stopping(&ui);

    drop(held.release);
    let finished = show_until(&mut ui, &mut upload, &mut rx, |_| false);
    let expected = Reported::Finished { failed: Vec::new(), unsent: vec![older] };
    assert_eq!(finished, Some(expected));
    let (_, ended) = stop_and_page(&ui);
    assert_eq!(ended.stage, PageStage::Ended);
    assert!(!has(ended, "stopping"), "{ended:?}");
    assert!(has(ended, "WDGWars job 42 queued"), "{ended:?}");
    assert_eq!(tone_of(ended, "WDGWars not sent: stopped"), Some(Tone::Warning), "{ended:?}");
    assert_eq!(tone_of(ended, "2026-05-01 18:00:00 not sent"), Some(Tone::Warning), "{ended:?}");
    assert!(upload_dirs(tmp.path()).is_empty(), "{:?}", names(tmp.path()));
    server.join().unwrap();
}

#[test]
fn upload_sends_every_capture_when_b_is_pressed_on_its_page_or_its_stop_confirm() {
    // A twice on the upload's confirm, a double press, sends and asks: B there stops nothing.
    for buttons in
        [&[Buttons::A, Buttons::B][..], &[Buttons::A, Buttons::A, Buttons::B, Buttons::B]]
    {
        let tmp = tempfile::tempdir().unwrap();
        let newer = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
        let older = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
        let (base, held, server) = serve_sequence_held(&[JOB_42, JOB_43], 0);
        let (mut ui, mut upload, mut rx) = all_new_asked(&base, vec![newer, older]);
        for &button in buttons {
            press(&mut ui, &mut upload, button);
        }
        assert!(matches!(ui.screen, Screen::Captures { cursor: 0, .. }), "{:?}", ui.screen);
        drop(held.release);
        let finished = show_until(&mut ui, &mut upload, &mut rx, |_| false);
        assert_eq!(finished, Some(Reported::Finished { failed: Vec::new(), unsent: Vec::new() }));
        assert_eq!(ui.notice(None), Some("upload finished"));
        assert!(ui.refresh_captures().is_some(), "each site's last upload is new");
        assert!(has(&upload.page(), "WDGWars job 43 queued"), "{:?}", upload.page());
        assert_eq!(server.join().unwrap().len(), 2);
    }
}

/// A on Home's Exit, as the loop answers it: whether the app exits.
fn exits(ui: &mut UiState, upload: &Upload) -> bool {
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Quit);
    ui.exits(upload.page().stage)
}

/// From the sending page of an upload asked on Captures: B, then Home, on Exit.
fn leave_to_exit(ui: &mut UiState, upload: &mut Upload) {
    press(ui, upload, Buttons::B);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
    ui.screen = Screen::Home { cursor: HomeItem::Exit };
}

#[test]
fn upload_goes_on_under_exit_confirm_when_it_is_sending() {
    let tmp = tempfile::tempdir().unwrap();
    let captures = ["2026-05-03-18-00-00", "2026-05-02-18-00-00", "2026-05-01-18-00-00"]
        .map(|date| dated_capture(tmp.path(), date, two_rows(), false));
    // The second capture's answer is held, so the last waits.
    let (base, held, server) = serve_sequence_held(&[JOB_42, JOB_43, JOB_44], 1);
    let (mut ui, mut upload, mut rx) = all_new_asked(&base, captures.to_vec());
    press(&mut ui, &mut upload, Buttons::A);
    leave_to_exit(&mut ui, &mut upload);
    assert!(!exits(&mut ui, &upload));
    assert_eq!(ui.screen, Screen::ConfirmExit { left: 2 });

    held.arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    let one = PageStage::Sending { left: 1 };
    show_until(&mut ui, &mut upload, &mut rx, |stage| stage == one);
    assert_eq!(ui.screen, Screen::ConfirmExit { left: 1 });
    // B stops nothing, and Exit asks again.
    press(&mut ui, &mut upload, Buttons::B);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Exit });
    assert_eq!(upload.page().stage, one);
    assert!(!exits(&mut ui, &upload));

    drop(held.release);
    let finished = show_until(&mut ui, &mut upload, &mut rx, |_| false);
    assert_eq!(finished, Some(Reported::Finished { failed: Vec::new(), unsent: Vec::new() }));
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Exit });
    assert_eq!(ui.notice_in(None), Some(("upload finished", Tone::Ok)));
    assert_eq!(server.join().unwrap().len(), 3);
    assert!(exits(&mut ui, &upload), "nothing is sending");
}

#[test]
fn upload_leaves_captures_out_of_exit_confirm_when_a_stop_is_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let newer = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let older = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (base, held, server) = serve_sequence_held(&[JOB_42], 0);
    let (mut ui, mut upload, mut rx) = all_new_asked(&base, vec![newer, older]);
    press(&mut ui, &mut upload, Buttons::A);
    held.arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    // A asks to stop, and A stops.
    press(&mut ui, &mut upload, Buttons::A);
    press(&mut ui, &mut upload, Buttons::A);
    leave_to_exit(&mut ui, &mut upload);
    assert!(!exits(&mut ui, &upload));
    assert_eq!(ui.screen, Screen::ConfirmExit { left: 0 });
    assert!(exits(&mut ui, &upload), "answered");
    drop(held.release);
    show_until(&mut ui, &mut upload, &mut rx, |_| false);
    server.join().unwrap();
}

#[test]
fn upload_lets_exit_go_unasked_when_it_is_not_sending() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let on_exit = || UiState::at(Screen::Home { cursor: HomeItem::Exit });
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    assert!(exits(&mut on_exit(), &upload), "none started");
    upload.start(all_new(vec![db], both()));
    assert_eq!(upload.page().stage, PageStage::Working);
    assert!(exits(&mut on_exit(), &upload), "preparing");
    // Its thread ends before the directory it builds in goes.
    pump_until(&mut upload, &mut rx, 10, |upload| !upload.prepare_lives());
}

#[test]
fn upload_moves_stop_confirm_on_when_later_captures_start() {
    let tmp = tempfile::tempdir().unwrap();
    let captures = ["2026-05-03-18-00-00", "2026-05-02-18-00-00", "2026-05-01-18-00-00"]
        .map(|date| dated_capture(tmp.path(), date, two_rows(), false));
    // The second capture's answer is held, so the last waits.
    let (base, held, server) = serve_sequence_held(&[JOB_42, JOB_43, JOB_44], 1);
    let (mut ui, mut upload, mut rx) = all_new_asked(&base, captures.to_vec());
    press(&mut ui, &mut upload, Buttons::A);
    press(&mut ui, &mut upload, Buttons::A);
    let (stop, page) = stop_and_page(&ui);
    assert_eq!((stop, page.stage), (StopConfirm::Open, PageStage::Sending { left: 2 }));

    held.arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    let one = PageStage::Sending { left: 1 };
    show_until(&mut ui, &mut upload, &mut rx, |stage| stage == one);
    let (stop, page) = stop_and_page(&ui);
    assert_eq!((stop, page.stage), (StopConfirm::Open, one));

    drop(held.release);
    let none = PageStage::Sending { left: 0 };
    show_until(&mut ui, &mut upload, &mut rx, |stage| stage == none);
    let (stop, page) = stop_and_page(&ui);
    assert_eq!((stop, page.stage), (StopConfirm::Overtaken, none));
    press(&mut ui, &mut upload, Buttons::A);
    let finished = show_until(&mut ui, &mut upload, &mut rx, |_| false);
    assert_eq!(finished, Some(Reported::Finished { failed: Vec::new(), unsent: Vec::new() }));
    // The A meant for the confirm leaves the outcome up.
    press(&mut ui, &mut upload, Buttons::A);
    let (_, ended) = stop_and_page(&ui);
    assert!(has(ended, "WDGWars job 44 queued"), "{ended:?}");
    assert_eq!(server.join().unwrap().len(), 3);
}

#[test]
fn upload_reads_nothing_new_when_capture_was_uploaded() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (wigle_base, wigle) = serve_once("200 OK", WIGLE_QUEUED);
    let (mut upload, mut rx) = upload(NOWHERE, &wigle_base);
    upload.start(single(db.clone(), wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    upload.send();
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    wigle.join().unwrap();

    upload.start(single(db, wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let page = upload.page();
    assert_eq!(page.title, "Nothing to upload");
    assert!(has(&page, "nothing new since 20261122-00017"), "{page:?}");
}

#[test]
fn upload_folds_test_captures_when_all_new_meets_them() {
    let tmp = tempfile::tempdir().unwrap();
    let real = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let simulated = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), true);
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);

    upload.start(all_new(vec![real, simulated], wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    let confirm = upload.page();
    assert_eq!(tone_of(&confirm, "1 test capture, never uploaded"), Some(Tone::Warning));
    assert!(!has(&confirm, "2026-05-01 18:00:00"), "{confirm:?}");
    upload.cancel();
    assert!(!upload.under_way());
}

#[test]
fn upload_lists_unreadable_capture_and_sends_rest_when_all_new() {
    let tmp = tempfile::tempdir().unwrap();
    let good = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    let other = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    // Another build's schema.
    Connection::open(&other).unwrap().pragma_update(None, "user_version", 9999).unwrap();
    let (wigle_base, wigle) = serve_once("200 OK", WIGLE_QUEUED);
    let (mut upload, mut rx) = upload(NOWHERE, &wigle_base);

    upload.start(all_new(vec![good, other], wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    let confirm = upload.page();
    assert_eq!(tone_of(&confirm, "wartui-2026-05-01-18-00-00.db"), Some(Tone::Fault));

    upload.send();
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let request = String::from_utf8_lossy(&wigle.join().unwrap()).into_owned();
    assert!(request.contains("wartui-2026-05-02-18-00-00.csv.gz"), "{request}");
    assert!(has(&upload.page(), "WiGLE queued 20261122-00017"), "{:?}", upload.page());
}

#[test]
fn upload_shows_nothing_to_upload_when_all_new_finds_no_captures() {
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    upload.start(all_new(Vec::new(), wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let page = upload.page();
    assert_eq!(page.title, "Nothing to upload");
    assert!(has(&page, "no captures yet"), "{page:?}");
}

#[test]
fn upload_gives_each_reason_when_all_new_has_nothing_to_send() {
    let tmp = tempfile::tempdir().unwrap();
    let simulated = dated_capture(tmp.path(), "2026-05-03-18-00-00", two_rows(), true);
    let other = dated_capture(tmp.path(), "2026-05-02-18-00-00", two_rows(), false);
    // Another build's schema.
    Connection::open(&other).unwrap().pragma_update(None, "user_version", 9999).unwrap();
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);

    upload.start(all_new(vec![simulated, other], wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let page = upload.page();
    assert_eq!(page.title, "Nothing to upload");
    // Neither capture is up to date, so no line may say so.
    assert_eq!(page.lines[0], ("nothing to send".to_owned(), Tone::Text));
    assert!(!has(&page, "nothing new"), "{page:?}");
    assert_eq!(tone_of(&page, "1 test capture, never uploaded"), Some(Tone::Warning));
    assert_eq!(tone_of(&page, "wartui-2026-05-02-18-00-00.db"), Some(Tone::Fault));
}

#[test]
fn upload_counts_captures_with_nothing_new_when_all_new_has_nothing_to_send() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (wigle_base, wigle) = serve_once("200 OK", WIGLE_QUEUED);
    let (mut upload, mut rx) = upload(NOWHERE, &wigle_base);
    upload.start(single(db.clone(), wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    upload.send();
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    wigle.join().unwrap();

    upload.start(all_new(vec![db], wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let page = upload.page();
    assert_eq!(
        page.lines,
        [
            ("nothing to send".to_owned(), Tone::Text),
            ("1 capture with nothing new".to_owned(), Tone::Text),
        ]
    );
}

#[test]
fn upload_ignores_report_when_from_canceled_upload() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    upload.start(single(db.clone(), wigle_only()));
    upload.cancel();
    assert!(!upload.under_way());
    // Held back until a second upload has started.
    let deadline = Instant::now() + Duration::from_secs(10);
    let first = loop {
        if let Ok(report) = rx.try_recv() {
            break report;
        }
        assert!(Instant::now() < deadline, "the first prepare never reported");
        std::thread::sleep(Duration::from_millis(20));
    };

    upload.start(single(db, wigle_only()));
    assert_eq!(upload.on_report(first), Reported::Ignored);
    assert_eq!(upload.page().stage, PageStage::Working);
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
}

#[test]
fn upload_keeps_preparing_when_send_is_pressed_while_preparing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    upload.start(single(db, wigle_only()));
    upload.send();
    assert!(upload.under_way());
    assert_eq!(upload.page().stage, PageStage::Working);
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
}

#[test]
fn upload_stops_prepare_early_when_all_new_is_canceled() {
    let tmp = tempfile::tempdir().unwrap();
    let captures = (1..=6)
        .map(|day| {
            dated_capture(tmp.path(), &format!("2026-05-0{day}-18-00-00"), two_rows(), false)
        })
        .collect();
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    upload.start(all_new(captures, wigle_only()));
    upload.cancel();
    let deadline = Instant::now() + Duration::from_secs(10);
    let report = loop {
        if let Ok(report) = rx.try_recv() {
            break report;
        }
        assert!(Instant::now() < deadline, "the canceled prepare never reported");
        std::thread::sleep(Duration::from_millis(20));
    };
    // It stopped after the capture it was on, with nothing prepared to hand over.
    assert!(format!("{report:?}").contains("unprepared"), "{report:?}");
    assert_eq!(upload.on_report(report), Reported::Ignored);
}

#[test]
fn upload_reports_changed_when_prepare_ends() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    upload.start(single(db, wigle_only()));
    let deadline = Instant::now() + Duration::from_secs(10);
    let report = loop {
        if let Ok(report) = rx.try_recv() {
            break report;
        }
        assert!(Instant::now() < deadline, "the prepare never reported");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(upload.on_report(report), Reported::Changed);
}

#[test]
fn upload_finishes_with_failed_site_when_send_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (wigle_base, wigle) = serve_once("500 Internal Server Error", "{}");
    let (mut upload, mut rx) = upload(NOWHERE, &wigle_base);
    upload.start(single(db, wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    upload.send();
    let finished = pump_until(&mut upload, &mut rx, 20, at(PageStage::Ended));
    let failed = Reported::Finished { failed: vec![UploadSite::Wigle], unsent: Vec::new() };
    assert_eq!(finished, Some(failed));
    wigle.join().unwrap();
}

#[test]
fn upload_finishes_with_no_failed_site_when_send_succeeds() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (wigle_base, wigle) = serve_once("200 OK", WIGLE_QUEUED);
    let (mut upload, mut rx) = upload(NOWHERE, &wigle_base);
    upload.start(single(db, wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    upload.send();
    let finished = pump_until(&mut upload, &mut rx, 20, at(PageStage::Ended));
    assert_eq!(finished, Some(Reported::Finished { failed: Vec::new(), unsent: Vec::new() }));
    wigle.join().unwrap();
}

#[test]
fn upload_shows_keys_page_when_no_credentials() {
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    let mut request = single(PathBuf::from("absent.db"), ApiKeys::default());
    request.config = Some(PathBuf::from("/root/.config/wartui/wartui.toml"));
    upload.start(request);
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let page = upload.page();
    assert_eq!(page.title, "No upload keys");
    assert!(has(&page, "/root/.config/wartui/wartui.toml"), "{page:?}");
    for line in
        ["[api-keys]", r#"wdgwars = "...""#, r#"wigle-name = "...""#, r#"wigle-token = "...""#]
    {
        assert!(has(&page, line), "{line}: {page:?}");
    }
}

#[test]
fn upload_shows_test_data_page_when_capture_is_simulated() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), true);
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    upload.start(single(db, wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let page = upload.page();
    assert_eq!(page.title, "Test data");
    assert!(has(&page, "a --sim capture is never uploaded"), "{page:?}");
}

#[test]
fn upload_shows_cannot_upload_page_when_capture_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("wartui-2026-05-01-18-00-00.db");
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    upload.start(single(db, wigle_only()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Ended));
    let page = upload.page();
    assert_eq!(page.title, "Cannot upload");
    assert!(has(&page, "wartui-2026-05-01-18-00-00.db"), "{page:?}");
    assert_eq!(tone_of(&page, "the capture could not be opened"), Some(Tone::Fault), "{page:?}");
}

#[test]
fn upload_sends_nothing_when_confirm_is_canceled() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (mut upload, mut rx) = upload(&base, &base);
    upload.start(single(db, both()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));

    upload.cancel();
    // A send after the cancel has nothing to send.
    upload.send();
    assert!(!upload.under_way());
    assert!(!heard(&listener), "the upload was sent anyway");
}

#[test]
fn upload_debug_prints_no_credentials_when_confirming() {
    let tmp = tempfile::tempdir().unwrap();
    let db = dated_capture(tmp.path(), "2026-05-01-18-00-00", two_rows(), false);
    let (mut upload, mut rx) = upload(NOWHERE, NOWHERE);
    upload.start(single(db, both()));
    pump_until(&mut upload, &mut rx, 10, at(PageStage::Confirm));
    let debug = format!("{upload:?}");
    assert!(debug.contains("confirming"), "{debug}");
    assert!(!debug.contains("secret") && !debug.contains("exampletoken789"), "{debug}");
    let page = format!("{:?}", upload.page());
    assert!(!page.contains("secret") && !page.contains("exampletoken789"), "{page}");
}
