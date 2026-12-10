//! The Map tab driven through its intents and read through its model and the trail's stream: a
//! saved capture's trail, and a running one's, placed by fixes pushed along a line.
//!
//! Every position is synthetic, near 0° N 0° E. A row's time is the wall clock, which the paused
//! clock does not move, so the trail's time cuts never fire and each pushed step is far enough to
//! pass the 100 m cut. The store commits on its own thread in real time, so a live test waits in
//! real time for each step to reach the trail, and the paused clock moves the fleet in between.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::time::timeout;
use wartui_core::feed::{FixFeed, LocationFix, Pushed};
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::trail::TrailPoint;
use wartui_mobile::{
    App, AppModel, CapturesIntent, DeleteWhat, DeviceIntent, EmptyWhy, Here, Intent, JobModel,
    MapIntent, ScanIntent, Stage, TextLine, Tone, TrailState,
};

use crate::common::{Held, WAIT, deps, fleet, north, trail_capture, trail_of, until};

/// The two captures the saved tests list, newest first.
const NEWER: &str = "2026-05-02-18-00-00";
const OLDER: &str = "2026-05-01-18-00-00";

/// How long a live test waits, in real time, for one step to reach the trail.
const STEP_WITHIN: Duration = Duration::from_secs(20);

fn name(stamp: &str) -> String {
    format!("wartui-{stamp}.db")
}

fn captures_dir(dir: &Path) -> PathBuf {
    dir.join("captures")
}

fn send(app: &App, intent: MapIntent) {
    app.send(Intent::Map(intent)).expect("the app takes it");
}

fn show(app: &App, stamp: Option<&str>) {
    send(app, MapIntent::Show { capture: stamp.map(name) });
}

/// Wait for the map to show `stamp`'s capture in `state`.
async fn shown(app: &App, stamp: &str, state: TrailState) -> AppModel {
    let capture = name(stamp);
    until(app, |model| {
        model.map.capture.as_deref() == Some(capture.as_str()) && model.map.state == state
    })
    .await
    .value
}

/// Push a fix at `point`, taken now.
fn push(feed: &FixFeed, point: TrailPoint) {
    let now_ms = wartui_core::runtime::now().unix_ms;
    let fix = LocationFix {
        lat: point.lat,
        lon: point.lon,
        alt_msl: None,
        accuracy_m: Some(3.0),
        at_ms: now_ms,
        mock: false,
    };
    assert_eq!(feed.push(fix, now_ms), Pushed::Taken);
}

/// An app over the simulated fleet, the map visible, scanning with the phone's feed `feed` and
/// no wait for a fix.
async fn scanning(dir: &Path, feed: &FixFeed) -> App {
    let app = App::start_with_simulator(deps(dir, Some(feed.clone())), |nodes| Ok(fleet(nodes)));
    app.send(Intent::Device(DeviceIntent::Simulate { nodes: 3 })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    send(&app, MapIntent::Visible(true));
    let start = ScanIntent::Start { bluetooth: false, utc_offset_s: 0 };
    app.send(Intent::Scan(start)).expect("the app takes it");
    let started =
        until(&app, |model| matches!(model.stage, Stage::WaitingForFix | Stage::Scanning)).await;
    if started.value.stage == Stage::WaitingForFix {
        app.send(Intent::Scan(ScanIntent::StartWithoutFix)).expect("the app takes it");
    }
    until(&app, |model| model.stage == Stage::Scanning).await;
    app
}

/// Hold the phone at `point` until the trail `held` passes through it.
async fn drive_to(app: &App, feed: &FixFeed, held: &mut Held, point: TrailPoint) {
    drive(app, feed, held, point, |_| true).await;
}

/// Hold the phone at `point` until the trail `held` passes through it and `done` holds: push a
/// fresh fix, let the fleet run on the paused clock, and give the store's thread real time to
/// commit. No wait here is on the paused clock alone, which would run past a commit.
async fn drive(
    app: &App,
    feed: &FixFeed,
    held: &mut Held,
    point: TrailPoint,
    done: impl Fn(&Held) -> bool,
) {
    let deadline = std::time::Instant::now() + STEP_WITHIN;
    loop {
        push(feed, point);
        tokio::time::sleep(Duration::from_millis(200)).await;
        held.drain(app).await;
        if held.reaches(point) && done(held) {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the trail never reached {point:?}");
        // The paused clock stands still while a blocking task runs.
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(20)))
            .await
            .expect("a pause");
    }
}

/// The capture the running app writes: the only one in the directory.
fn running_capture(dir: &Path) -> PathBuf {
    let names = crate::common::captures(&captures_dir(dir));
    assert_eq!(names.len(), 1, "{names:?}");
    captures_dir(dir).join(&names[0])
}

#[tokio::test(start_paused = true)]
async fn map_model_follows_trail_when_capture_runs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = scanning(dir.path(), &feed).await;
    let file = running_capture(dir.path());
    let live = until(&app, |model| model.map.state == TrailState::Live).await.value;

    let mut held = Held::default();
    drive_to(&app, &feed, &mut held, north(0.0)).await;
    drive_to(&app, &feed, &mut held, north(150.0)).await;
    drive(&app, &feed, &mut held, north(300.0), |held| held.closed.len() >= 2).await;
    let at = north(300.0);
    let model = until(&app, |model| {
        model.map.total_aps > 0 && model.map.here.is_some_and(|here| here.lat == at.lat)
    })
    .await
    .value;

    let map = model.map;
    assert_eq!(map.capture, file.file_name().map(|name| name.to_string_lossy().into_owned()));
    assert_eq!(map.title, Some(TextLine::new("running", Tone::Ok)));
    assert!(!map.pinned);
    assert_eq!(map.state, TrailState::Live);
    assert_eq!(map.epoch, live.map.epoch);
    assert_eq!(held.epoch, map.epoch);
    // Each step closed the segment before it.
    assert!(held.closed.len() >= 2, "{:?}", held.closed);
    assert!(held.open.is_some());
    let here = map.here.expect("the phone is placed");
    assert_eq!((here.lat, here.lon), (at.lat, at.lon));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_appends_segments_by_sequence_when_trail_is_read_twice() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = scanning(dir.path(), &feed).await;
    let mut held = Held::default();
    drive_to(&app, &feed, &mut held, north(0.0)).await;
    drive(&app, &feed, &mut held, north(150.0), |held| !held.closed.is_empty()).await;
    let (epoch, seq, rev) = (held.epoch, held.seq, held.rev);

    drive_to(&app, &feed, &mut held, north(300.0)).await;
    drive(&app, &feed, &mut held, north(450.0), |held| held.seq >= seq + 2).await;
    let second = timeout(WAIT, app.next_trail(epoch, seq, rev))
        .await
        .expect("at once")
        .expect("the app is running");

    assert!(!second.reset);
    assert_eq!(second.epoch, epoch);
    assert_ne!(second.rev, rev);
    // Only what came after the first read, numbered on from it.
    let seqs: Vec<u32> = second.closed.iter().map(|segment| segment.seq).collect();
    let expected: Vec<u32> =
        (seq + 1..=seq + u32::try_from(seqs.len()).expect("a count")).collect();
    assert_eq!(seqs, expected);
    assert!(seqs.len() >= 2, "{seqs:?}");
    let from = usize::try_from(seq).expect("an index");
    assert_eq!(second.closed[..], held.closed[from..from + second.closed.len()]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_gives_every_missed_segment_when_reader_is_behind() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = trail_capture(&captures_dir(dir.path()), NEWER, 10, 0.0);
    let app = App::start(deps(dir.path(), None));
    // Hidden, the map reads nothing: the reader holds the empty trail.
    let loading = shown(&app, NEWER, TrailState::Loading).await;
    let mut held = Held::default();
    held.until(&app, |held| held.epoch == loading.map.epoch).await;
    let (epoch, rev) = (held.epoch, held.rev);

    send(&app, MapIntent::Visible(true));
    shown(&app, NEWER, TrailState::Saved).await;
    let behind = timeout(WAIT, app.next_trail(epoch, 0, rev))
        .await
        .expect("at once")
        .expect("the app is running");

    let (closed, open) = trail_of(&db);
    assert!(closed.len() >= 3, "{closed:?}");
    assert!(!behind.reset);
    assert_eq!(behind.closed, closed, "every segment missed, in one delta");
    assert_eq!(behind.open, open);
    // A reader holding the first segment gets the rest.
    let rest = timeout(WAIT, app.next_trail(epoch, 1, rev))
        .await
        .expect("at once")
        .expect("the app is running");
    assert_eq!(rest.closed[..], closed[1..]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_resets_trail_when_another_capture_is_shown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    let newer = trail_capture(&captures, NEWER, 10, 0.0);
    let older = trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));
    send(&app, MapIntent::Visible(true));
    let first = shown(&app, NEWER, TrailState::Saved).await;
    let mut held = Held::default();
    let newer_trail = trail_of(&newer);
    held.until(&app, |held| held.is(&newer_trail)).await;

    show(&app, Some(OLDER));
    let reset = held.next(&app).await;
    let model = shown(&app, OLDER, TrailState::Saved).await;
    let older_trail = trail_of(&older);
    held.until(&app, |held| held.is(&older_trail)).await;

    assert!(reset.reset);
    assert_ne!(reset.epoch, first.map.epoch);
    assert_eq!(held.epoch, model.map.epoch);
    assert!(model.map.pinned);
    assert_eq!(model.map.title, Some(TextLine::new("2026-05-01 18:00", Tone::Text)));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_gives_whole_trail_at_once_when_reader_holds_another_epoch() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = trail_capture(&captures_dir(dir.path()), NEWER, 10, 0.0);
    let app = App::start(deps(dir.path(), None));
    send(&app, MapIntent::Visible(true));
    let model = shown(&app, NEWER, TrailState::Saved).await;
    let epoch = model.map.epoch;

    let first = timeout(WAIT, app.next_trail(0, 0, 0)).await.expect("at once").expect("running");
    let stale = timeout(WAIT, app.next_trail(epoch - 1, 3, 99))
        .await
        .expect("at once")
        .expect("the app is running");

    let (closed, open) = trail_of(&db);
    for delta in [first, stale] {
        assert!(delta.reset);
        assert_eq!(delta.epoch, epoch);
        assert_eq!(delta.closed, closed);
        assert_eq!(delta.open, open);
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_returns_map_to_default_when_shown_capture_is_gone_at_a_refresh() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, NEWER, 10, 0.0);
    let older = trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));
    shown(&app, NEWER, TrailState::Loading).await;
    show(&app, Some(OLDER));
    let pinned = until(&app, |model| model.map.pinned).await.value;
    assert_eq!(pinned.map.capture, Some(name(OLDER)));

    std::fs::remove_file(&older).expect("deleting the capture");
    app.send(Intent::Captures(CapturesIntent::Refresh)).expect("the app takes it");
    let model = shown(&app, NEWER, TrailState::Loading).await;

    assert!(!model.map.pinned);
    assert!(model.map.epoch > pinned.map.epoch, "{} after {}", model.map.epoch, pinned.map.epoch);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_resolves_a_waiting_trail_call_when_another_capture_is_shown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    let newer = trail_capture(&captures, NEWER, 10, 0.0);
    trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));
    send(&app, MapIntent::Visible(true));
    shown(&app, NEWER, TrailState::Saved).await;
    let mut held = Held::default();
    let newer_trail = trail_of(&newer);
    held.until(&app, |held| held.is(&newer_trail)).await;

    let waiting = app.next_trail(held.epoch, held.seq, held.rev);
    tokio::pin!(waiting);
    assert!(timeout(Duration::from_secs(5), &mut waiting).await.is_err(), "it waits");
    show(&app, Some(OLDER));
    let delta = timeout(WAIT, waiting).await.expect("resolved in time").expect("running");

    assert!(delta.reset);
    assert_ne!(delta.epoch, held.epoch);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_a_trail_call_waiting_when_caller_holds_the_current_trail() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = trail_capture(&captures_dir(dir.path()), NEWER, 10, 0.0);
    let app = App::start(deps(dir.path(), None));
    send(&app, MapIntent::Visible(true));
    shown(&app, NEWER, TrailState::Saved).await;
    let mut held = Held::default();
    let trail = trail_of(&db);
    held.until(&app, |held| held.is(&trail)).await;

    let waited = timeout(Duration::from_secs(30), app.next_trail(held.epoch, held.seq, held.rev));
    assert!(waited.await.is_err(), "nothing changed");
    // A saved capture is read once: shown again, it is not read again.
    send(&app, MapIntent::Visible(false));
    send(&app, MapIntent::Visible(true));
    let waited = timeout(Duration::from_secs(30), app.next_trail(held.epoch, held.seq, held.rev));
    assert!(waited.await.is_err(), "nothing changed");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_gives_the_open_segment_when_it_moved_between_two_calls() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = scanning(dir.path(), &feed).await;
    let mut held = Held::default();
    drive_to(&app, &feed, &mut held, north(0.0)).await;
    let (epoch, seq, rev) = (held.epoch, held.seq, held.rev);
    let before = held.open.clone().expect("an open segment");

    // 30 m on: past the 5 m thinning, short of the 100 m cut.
    drive_to(&app, &feed, &mut held, north(30.0)).await;
    let delta = timeout(WAIT, app.next_trail(epoch, seq, rev))
        .await
        .expect("at once")
        .expect("the app is running");

    assert!(!delta.reset);
    assert_ne!(delta.rev, rev);
    assert!(delta.closed.is_empty(), "no segment closed: {:?}", delta.closed);
    let open = delta.open.expect("the open segment");
    assert_eq!(open.seq, before.seq);
    assert_eq!(open.points, [north(0.0), north(30.0)]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_gives_an_empty_trail_when_no_capture_is_shown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(deps(dir.path(), None));
    let model =
        until(&app, |model| model.map.state == TrailState::Empty(EmptyWhy::NoCapture)).await.value;

    let delta = timeout(WAIT, app.next_trail(0, 0, 0)).await.expect("at once").expect("running");

    assert_eq!((model.map.capture, model.map.title), (None, None));
    assert!(model.map.epoch >= 1);
    assert!(delta.reset);
    assert_eq!(delta.epoch, model.map.epoch);
    assert!(delta.closed.is_empty());
    assert_eq!(delta.open, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn map_model_skips_unreadable_capture_when_picking_the_default() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, OLDER, 7, 0.0);
    // Named as a capture, and not one.
    std::fs::write(captures.join(name(NEWER)), b"not a capture").expect("writing the file");
    let app = App::start(deps(dir.path(), None));
    until(&app, |model| model.captures.loaded && model.captures.rows.len() == 2).await;

    let model = shown(&app, OLDER, TrailState::Loading).await;

    assert!(model.captures.rows[0].unreadable, "{:?}", model.captures.rows[0]);
    assert!(!model.map.pinned);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn map_model_reads_again_when_unreadable_capture_is_shown_again() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, OLDER, 7, 0.0);
    let newer = captures.join(name(NEWER));
    std::fs::write(&newer, b"not a capture").expect("writing the file");
    let app = App::start(deps(dir.path(), None));
    until(&app, |model| model.captures.loaded && model.captures.rows.len() == 2).await;
    send(&app, MapIntent::Visible(true));
    show(&app, Some(NEWER));
    let unreadable = shown(&app, NEWER, TrailState::Empty(EmptyWhy::Unreadable)).await;
    let (epoch, rev) = (unreadable.map.epoch, 0);
    let delta = app.next_trail(epoch, 0, rev).await.expect("the trail");
    assert!(delta.closed.is_empty() && delta.open.is_none(), "{delta:?}");

    // The file becomes a capture, and the map is shown again.
    std::fs::remove_file(&newer).expect("removing the file");
    trail_capture(&captures, NEWER, 7, 0.0);
    send(&app, MapIntent::Visible(false));
    send(&app, MapIntent::Visible(true));

    let model = shown(&app, NEWER, TrailState::Saved).await;
    assert_eq!(model.map.epoch, epoch);
    assert!(model.map.pinned);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn map_model_gives_here_from_the_feed_when_no_bridge_is_connected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let point = north(25.0);
    push(&feed, point);
    let app = App::start(deps(dir.path(), Some(feed.clone())));
    assert!(!app.model().value.wants.location, "no device, and the map hidden");

    send(&app, MapIntent::Visible(true));
    let model = until(&app, |model| model.wants.location && model.map.here.is_some()).await.value;

    assert_eq!(model.stage, Stage::NoBridge);
    let here = Here { lat: point.lat, lon: point.lon, accuracy_m: Some(3.0) };
    assert_eq!(model.map.here, Some(here));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_builds_same_trail_live_and_saved_when_capture_stops() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = scanning(dir.path(), &feed).await;
    let file = running_capture(dir.path());
    let mut held = Held::default();
    drive_to(&app, &feed, &mut held, north(0.0)).await;
    drive_to(&app, &feed, &mut held, north(150.0)).await;
    drive(&app, &feed, &mut held, north(300.0), |held| held.closed.len() >= 2).await;
    let live = until(&app, |model| model.map.state == TrailState::Live).await.value;

    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    let saved =
        until(&app, |model| model.stage == Stage::Summary && model.map.state == TrailState::Saved)
            .await
            .value;
    let trail = trail_of(&file);
    held.until(&app, |held| held.is(&trail)).await;

    assert_eq!(saved.map.epoch, live.map.epoch, "the same capture, the same trail");
    assert_eq!(saved.map.capture, live.map.capture);
    assert_eq!(held.resets, 1, "the epoch never moved");
    assert!(trail.0.len() >= 2, "{:?}", trail.0);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn default_live_is_true_while_a_scan_runs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = scanning(dir.path(), &feed).await;

    let model = until(&app, |model| model.map.state == TrailState::Live).await.value;

    assert_eq!(model.stage, Stage::Scanning);
    assert!(model.map.default_live);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn default_live_is_false_when_no_scan_runs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = scanning(dir.path(), &feed).await;
    until(&app, |model| model.map.default_live).await;

    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    let summary = until(&app, |model| model.stage == Stage::Summary).await.value;
    app.send(Intent::Scan(ScanIntent::DismissSummary)).expect("the app takes it");
    let idle = until(&app, |model| model.stage == Stage::Idle).await.value;

    assert!(!summary.map.default_live);
    assert!(!idle.map.default_live);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn pinned_is_false_when_the_newest_capture_is_shown_by_name() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, NEWER, 10, 0.0);
    trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));
    shown(&app, NEWER, TrailState::Loading).await;
    show(&app, Some(OLDER));
    until(&app, |model| model.map.pinned).await;

    show(&app, Some(NEWER));
    let model = shown(&app, NEWER, TrailState::Loading).await;

    // The default already: the button back to it would change nothing.
    assert!(!model.map.pinned);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn pinned_is_true_when_an_older_capture_is_shown_by_name() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, NEWER, 10, 0.0);
    trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));
    shown(&app, NEWER, TrailState::Loading).await;

    show(&app, Some(OLDER));
    let model = shown(&app, OLDER, TrailState::Loading).await;

    assert!(model.map.pinned);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn pinned_is_false_when_the_running_capture_is_shown_by_name() {
    let dir = tempfile::tempdir().expect("temp dir");
    trail_capture(&captures_dir(dir.path()), OLDER, 7, 1_000.0);
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = scanning(dir.path(), &feed).await;
    let live = until(&app, |model| model.map.state == TrailState::Live).await.value;
    let running = live.map.capture.expect("the running capture");
    until(&app, |model| model.captures.rows.iter().any(|row| row.capture == running)).await;
    show(&app, Some(OLDER));
    until(&app, |model| model.map.pinned).await;

    send(&app, MapIntent::Show { capture: Some(running.clone()) });
    let model = until(&app, |model| {
        model.map.capture.as_deref() == Some(running.as_str())
            && model.map.state == TrailState::Live
    })
    .await
    .value;

    assert!(!model.map.pinned);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn pinned_turns_false_when_the_shown_capture_becomes_the_default() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, NEWER, 10, 0.0);
    trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));
    shown(&app, NEWER, TrailState::Loading).await;
    show(&app, Some(OLDER));
    let pinned = until(&app, |model| model.map.pinned).await.value;

    let delete = CapturesIntent::Delete { what: DeleteWhat::Capture(name(NEWER)) };
    app.send(Intent::Captures(delete)).expect("the app takes it");
    let confirm =
        until(&app, |model| matches!(model.captures.job, Some(JobModel::DeleteConfirm { .. })))
            .await
            .value;
    let Some(JobModel::DeleteConfirm { ticket, .. }) = confirm.captures.job else { unreachable!() };
    app.send(Intent::Captures(CapturesIntent::ConfirmDelete { ticket })).expect("the app takes it");
    let model = until(&app, |model| !model.map.pinned).await.value;

    // The pin still holds the capture, which is the default now.
    assert_eq!(model.map.capture, Some(name(OLDER)));
    assert_eq!(model.map.epoch, pinned.map.epoch);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_pauses_trail_reads_when_map_is_not_visible() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = trail_capture(&captures_dir(dir.path()), NEWER, 10, 0.0);
    let app = App::start(deps(dir.path(), None));
    let loading = shown(&app, NEWER, TrailState::Loading).await;
    let mut held = Held::default();
    held.until(&app, |held| held.epoch == loading.map.epoch).await;

    tokio::time::sleep(Duration::from_secs(30)).await;
    let waited = timeout(Duration::from_secs(10), app.next_trail(held.epoch, held.seq, held.rev));
    assert!(waited.await.is_err(), "nothing was read");
    assert_eq!(app.model().value.map.state, TrailState::Loading);

    send(&app, MapIntent::Visible(true));
    shown(&app, NEWER, TrailState::Saved).await;
    let trail = trail_of(&db);
    held.until(&app, |held| held.is(&trail)).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_ends_trail_when_shut_down() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(deps(dir.path(), None));
    let mut held = Held::default();
    held.next(&app).await;

    let (ended, ()) = tokio::join!(app.next_trail(held.epoch, held.seq, held.rev), app.shutdown());

    assert_eq!(ended, None, "a waiting call ends");
    assert_eq!(app.next_trail(0, 0, 0).await, None);
}
