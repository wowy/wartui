//! The Map tab driven through its intents and read through its model and the trail's stream: a
//! saved capture's trail, and a running one's, placed by fixes pushed along a line; and the WDGWars
//! territory overlay and SAVE FOR OFFLINE, against a local WDGWars; and keeping the streets for
//! offline use, the phone's download played by its intents.
//!
//! Every position is synthetic, near 0° N 0° E, or at 37° N 0° E for the streets. A row's time is
//! the wall clock, which the paused clock does not move, so the trail's time cuts never fire and
//! each pushed step is far enough to pass the 100 m cut. The store commits on its own thread in
//! real time, so a live test waits in real time for each step to reach the trail, and the paused
//! clock moves the fleet in between.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::time::timeout;
use wartui_app::settings::ApiKeys;
use wartui_app::territory::KeepPlan;
use wartui_core::feed::{FeedLoss, FixFeed, LocationFix, Pushed};
use wartui_core::position::DEFAULT_MAX_AGE;
use wartui_core::territory::Region;
use wartui_core::trail::TrailPoint;
use wartui_mobile::{
    App, AppModel, CELL_CAP, CapturesIntent, DeleteWhat, Deps, DeviceIntent, Distance, EmptyWhy,
    GridStep, Here, Intent, JobModel, KeepRadius, KeyName, MapBounds, MapCamera, MapIntent,
    MapPoint, RefreshAge, ScanIntent, SelectedCell, SettingsIntent, Stage, StoredTile, StreetsEnd,
    StreetsFault, StreetsHeld, StreetsKeepModel, StreetsOrder, StreetsPlan, TerritoryBand,
    TerritoryCells, TerritoryModel, TerritoryPrefs, TerritoryState, TerritoryView, TextLine, Tone,
    TrailState, Units,
};

use crate::common::territory::{
    SEED_COLOR, SEED_GANG, Site, answer_of, cache, held, seed, seed_cells, stored, unix_now,
};
use crate::common::{
    Held, Kept, WAIT, deps, deps_kept, deps_with, fleet, north, trail_capture, trail_of, until,
};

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

/// Wait for the captures read to list `stamp`'s, which a `Show` naming it needs, and show it.
async fn pick(app: &App, stamp: &str) {
    let capture = name(stamp);
    until(app, |model| model.captures.rows.iter().any(|row| row.capture == capture)).await;
    show(app, Some(stamp));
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

/// An app over the simulated fleet, idle, the map visible, with the phone's feed `feed`.
async fn connected(dir: &Path, feed: &FixFeed) -> App {
    let app = App::start_with_simulator(deps(dir, Some(feed.clone())), |nodes| Ok(fleet(nodes)));
    app.send(Intent::Device(DeviceIntent::Simulate { nodes: 3 })).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Idle && model.scan.nodes_ok == 3).await;
    send(&app, MapIntent::Visible(true));
    app
}

/// Start a scan on `app`, with no wait for a fix.
async fn scan(app: &App) {
    let start = ScanIntent::Start { bluetooth: false, utc_offset_s: 0 };
    app.send(Intent::Scan(start)).expect("the app takes it");
    let started =
        until(app, |model| matches!(model.stage, Stage::WaitingForFix | Stage::Scanning)).await;
    if started.value.stage == Stage::WaitingForFix {
        app.send(Intent::Scan(ScanIntent::StartWithoutFix)).expect("the app takes it");
    }
    until(app, |model| model.stage == Stage::Scanning).await;
}

/// [`connected`], scanning.
async fn scanning(dir: &Path, feed: &FixFeed) -> App {
    let app = connected(dir, feed).await;
    scan(&app).await;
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
    pick(&app, NEWER).await;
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
    pick(&app, NEWER).await;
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
    pick(&app, NEWER).await;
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
    pick(&app, OLDER).await;
    let pinned = until(&app, |model| model.map.pinned).await.value;
    assert_eq!(pinned.map.capture, Some(name(OLDER)));

    std::fs::remove_file(&older).expect("deleting the capture");
    app.send(Intent::Captures(CapturesIntent::Refresh)).expect("the app takes it");
    let model = until(&app, |model| model.map.state == TrailState::Position).await.value;

    assert_eq!((model.map.capture, model.map.title), (None, None));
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
    pick(&app, NEWER).await;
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
    pick(&app, NEWER).await;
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
    let model = until(&app, |model| model.map.state == TrailState::Position).await.value;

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
async fn app_wants_location_when_keep_box_is_shown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(deps(dir.path(), Some(FixFeed::new(DEFAULT_MAX_AGE))));
    assert!(!app.model().value.wants.location, "no device, and the map hidden");

    send(&app, MapIntent::KeepShown(true));
    let shown = until(&app, |model| model.wants.location).await.value;
    send(&app, MapIntent::KeepShown(false));
    let hidden = until(&app, |model| !model.wants.location).await.value;

    assert_eq!(shown.stage, Stage::NoBridge);
    assert_eq!(hidden.stage, Stage::NoBridge);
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
async fn map_model_shows_no_capture_when_idle_with_captures_listed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, NEWER, 10, 0.0);
    trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));
    let first = app.model().value;

    send(&app, MapIntent::Visible(true));
    let listed =
        until(&app, |model| model.wants.location && model.captures.rows.len() == 2).await.value;

    for model in [&first, &listed] {
        assert_eq!(model.map.state, TrailState::Position);
        assert_eq!((&model.map.capture, &model.map.title), (&None, &None));
        assert!(!model.map.pinned);
        assert_eq!(model.map.total_aps, 0);
    }
    assert_eq!(listed.map.epoch, first.map.epoch);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn map_model_keeps_stopped_capture_pinned_when_captures_are_read_after_the_stop() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = scanning(dir.path(), &feed).await;
    let mut held = Held::default();
    drive_to(&app, &feed, &mut held, north(0.0)).await;
    drive_to(&app, &feed, &mut held, north(150.0)).await;
    let live = until(&app, |model| model.map.state == TrailState::Live).await.value;
    let running = live.map.capture.clone().expect("the running capture");
    until(&app, |model| model.captures.rows.iter().any(|row| row.capture == running)).await;
    // Listed only by the read the stop asks for, and newer than the capture that stops.
    let later = "2099-01-01-00-00-00";
    trail_capture(&captures_dir(dir.path()), later, 7, 1_000.0);

    app.send(Intent::Scan(ScanIntent::Stop)).expect("the app takes it");
    let stopped = until(&app, |model| {
        model.map.state == TrailState::Saved
            && model.captures.rows.iter().any(|row| row.capture == name(later))
    })
    .await
    .value;

    assert_eq!(stopped.map.capture, live.map.capture);
    assert_eq!(stopped.map.epoch, live.map.epoch);
    assert!(stopped.map.pinned);
    show(&app, None);
    let model = until(&app, |model| model.map.state == TrailState::Position).await.value;
    assert_eq!(model.map.capture, None);
    assert!(!model.map.pinned);
    assert_eq!(model.map.total_aps, 0);
    assert!(model.map.epoch > stopped.map.epoch);
    held.until(&app, |held| held.epoch == model.map.epoch).await;
    assert!(held.closed.is_empty() && held.open.is_none(), "{:?} {:?}", held.closed, held.open);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn map_model_returns_to_running_capture_when_none_is_named_during_a_scan() {
    let dir = tempfile::tempdir().expect("temp dir");
    trail_capture(&captures_dir(dir.path()), OLDER, 7, 1_000.0);
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = scanning(dir.path(), &feed).await;
    let live = until(&app, |model| model.map.state == TrailState::Live).await.value;
    pick(&app, OLDER).await;
    let picked = shown(&app, OLDER, TrailState::Saved).await;
    assert!(picked.map.pinned);

    show(&app, None);
    let model = until(&app, |model| model.map.state == TrailState::Live).await.value;

    assert_eq!(model.stage, Stage::Scanning);
    assert_eq!(model.map.capture, live.map.capture);
    assert!(!model.map.pinned);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn map_model_shows_running_capture_when_scan_starts_with_another_picked() {
    let dir = tempfile::tempdir().expect("temp dir");
    trail_capture(&captures_dir(dir.path()), OLDER, 7, 1_000.0);
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = connected(dir.path(), &feed).await;
    pick(&app, OLDER).await;
    let picked = shown(&app, OLDER, TrailState::Saved).await;
    assert!(picked.map.pinned);

    scan(&app).await;
    let model = until(&app, |model| model.map.state == TrailState::Live).await.value;

    assert_ne!(model.map.capture, picked.map.capture);
    assert_eq!(model.map.title, Some(TextLine::new("running", Tone::Ok)));
    assert!(!model.map.pinned);
    assert!(model.map.epoch > picked.map.epoch);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn pinned_is_true_when_the_newest_capture_is_shown_by_name() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, NEWER, 10, 0.0);
    trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));

    pick(&app, NEWER).await;
    let model = shown(&app, NEWER, TrailState::Loading).await;

    assert!(model.map.pinned);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn pinned_is_true_when_an_older_capture_is_shown_by_name() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, NEWER, 10, 0.0);
    trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));

    pick(&app, OLDER).await;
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
async fn app_returns_map_to_default_when_shown_capture_is_deleted() {
    let dir = tempfile::tempdir().expect("temp dir");
    let captures = captures_dir(dir.path());
    trail_capture(&captures, NEWER, 10, 0.0);
    trail_capture(&captures, OLDER, 7, 1_000.0);
    let app = App::start(deps(dir.path(), None));
    pick(&app, OLDER).await;
    let pinned = until(&app, |model| model.map.pinned).await.value;

    let delete = CapturesIntent::Delete { what: DeleteWhat::Capture(name(OLDER)) };
    app.send(Intent::Captures(delete)).expect("the app takes it");
    let confirm =
        until(&app, |model| matches!(model.captures.job, Some(JobModel::DeleteConfirm { .. })))
            .await
            .value;
    let Some(JobModel::DeleteConfirm { ticket, .. }) = confirm.captures.job else { unreachable!() };
    app.send(Intent::Captures(CapturesIntent::ConfirmDelete { ticket })).expect("the app takes it");
    let model = until(&app, |model| model.map.state == TrailState::Position).await.value;

    // The newer capture is still there, and is not shown in its place.
    assert_eq!(model.map.capture, None);
    assert!(!model.map.pinned);
    assert!(model.map.epoch > pinned.map.epoch, "{} after {}", model.map.epoch, pinned.map.epoch);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_pauses_trail_reads_when_map_is_not_visible() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = trail_capture(&captures_dir(dir.path()), NEWER, 10, 0.0);
    let app = App::start(deps(dir.path(), None));
    pick(&app, NEWER).await;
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

// The WDGWars territory overlay, against a local WDGWars. Every box is synthetic, near 0° N 0° E.

/// An obviously fake WDGWars key.
const KEY: &str = "fake-wdgwars-key-7Q9";

/// Another obviously fake WDGWars key, which replaces [`KEY`].
const NEW_KEY: &str = "fake-wdgwars-key-8R2";

/// A camera over the box, in degrees, at `zoom`.
fn camera(south: f64, west: f64, north: f64, east: f64, zoom: f64) -> MapIntent {
    MapIntent::Camera(MapCamera { south, west, north, east, zoom })
}

/// A camera at zoom 10 inside the tile whose south-west corner is `lat`, `lng`.
fn over(lat: f64, lng: f64) -> MapIntent {
    camera(lat + 0.2, lng + 0.2, lat + 0.4, lng + 0.4, 10.0)
}

/// The overlay on, with `refresh`.
fn overlay_on(refresh: RefreshAge) -> MapIntent {
    MapIntent::Territories(TerritoryPrefs { shown: true, refresh })
}

/// An app with its files in `dir`, WDGWars at `site`, and the WDGWars key `key`.
fn keyed_app(dir: &Path, site: &Site, key: &str) -> App {
    let keys = ApiKeys { wdgwars: key.to_owned(), ..ApiKeys::default() };
    App::start(deps_with(dir, keys, site.endpoints()))
}

/// [`keyed_app`] with [`KEY`], the map visible and the overlay on with `refresh`.
fn overlay(dir: &Path, site: &Site, refresh: RefreshAge) -> App {
    let app = keyed_app(dir, site, KEY);
    send(&app, MapIntent::Visible(true));
    send(&app, overlay_on(refresh));
    app
}

/// Wait for a territory model `seen` holds for, and return it.
async fn territory(app: &App, seen: impl Fn(&TerritoryModel) -> bool) -> TerritoryModel {
    until(app, |model| seen(&model.map.territory)).await.value.map.territory
}

/// When the tile whose south-west corner is `lat`, `lng` was fetched, as stored in `dir`'s cache.
fn fetched_at(dir: &Path, lat: i16, lng: i16) -> Option<i64> {
    let (south, west) = (f64::from(lat) + 0.5, f64::from(lng) + 0.5);
    stored(&cache(dir), south, west, south, west).first().map(|tile| tile.fetched_at)
}

/// Let `real` pass in real time, while the paused clock stands still.
async fn real_pause(real: Duration) {
    tokio::task::spawn_blocking(move || std::thread::sleep(real)).await.expect("a pause");
}

#[tokio::test(start_paused = true)]
async fn territory_fetches_view_when_camera_has_rested_one_second() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);

    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_millis(900)).await;
    real_pause(Duration::from_millis(50)).await;
    assert_eq!(site.asked(), 0, "the camera has not rested a second");
    tokio::time::sleep(Duration::from_millis(100)).await;
    site.until_asked(1).await;
    let model = territory(&app, |model| model.revision == 1).await;

    assert_eq!(site.boxes(), ["0,0,1,1"]);
    assert_eq!(model.state, TerritoryState::Ready);
    assert_eq!(model.line, None);
    assert_eq!(model.age, Some(TextLine::new("under a minute old", Tone::Hint)));
    assert!(fetched_at(dir.path(), 0, 0).is_some());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_asks_nothing_when_map_is_hidden_or_overlay_is_off() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = keyed_app(dir.path(), &site, KEY);
    send(&app, overlay_on(RefreshAge::ThreeHours));
    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_secs(10)).await;
    let hidden = app.model().value.map.territory;
    assert_eq!(site.asked(), 0, "the map is hidden");
    assert_eq!(hidden.state, TerritoryState::PartlyMissing);
    assert_eq!(
        hidden.line,
        Some(TextLine::new("no WDGWars territory data for part of the view", Tone::Warning))
    );

    // Shown, it asks at once: the camera rested long ago.
    send(&app, MapIntent::Visible(true));
    site.until_asked(1).await;
    territory(&app, |model| model.revision == 1).await;

    send(&app, MapIntent::Territories(TerritoryPrefs::default()));
    send(&app, over(0.0, 2.0));
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(site.asked(), 1, "the overlay is off");
    assert_eq!(app.model().value.map.territory.state, TerritoryState::Off);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_asks_once_for_last_view_when_cameras_come_within_a_second() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);

    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_millis(500)).await;
    send(&app, over(0.0, 2.0));
    tokio::time::sleep(Duration::from_millis(500)).await;
    send(&app, over(0.0, 4.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    territory(&app, |model| model.revision == 1).await;
    tokio::time::sleep(Duration::from_secs(5)).await;

    assert_eq!(site.boxes(), ["4,0,5,1"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_asks_nothing_when_view_is_stored_and_fresh() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed(&cache(dir.path()), Region::new(0, 0, 1, 1).expect("a region"), unix_now() - 60);
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);

    send(&app, over(0.0, 0.0));
    let model = territory(&app, |model| model.age.is_some()).await;
    tokio::time::sleep(Duration::from_secs(150)).await;

    assert_eq!(site.asked(), 0);
    assert_eq!(model.state, TerritoryState::Ready);
    assert_eq!(model.age, Some(TextLine::new("1 min old", Tone::Hint)));
    assert_eq!(app.model().value.map.territory.revision, 0);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_asks_twice_in_turn_when_view_is_wider_than_eight_degrees() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::holding();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);

    // Ten tiles wide, at the overlay's least zoom.
    send(&app, camera(0.2, 0.5, 0.4, 9.5, 6.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    real_pause(Duration::from_millis(100)).await;
    assert_eq!(site.asked(), 1, "one request at a time");
    site.release();
    site.until_asked(2).await;
    site.release();
    territory(&app, |model| model.revision == 2).await;

    assert_eq!(site.boxes(), ["0,0,8,1", "8,0,10,1"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_asks_nothing_when_no_key_is_set() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = keyed_app(dir.path(), &site, "");
    send(&app, MapIntent::Visible(true));
    send(&app, overlay_on(RefreshAge::ThreeHours));
    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_secs(10)).await;

    let model = app.model().value.map.territory;
    assert_eq!(site.asked(), 0);
    assert_eq!(model.state, TerritoryState::NeedsKey);
    assert_eq!(model.line, Some(TextLine::new("a WDGWars key is needed", Tone::Warning)));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_asks_nothing_when_zoomed_out_past_six() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);
    send(&app, camera(0.2, 0.2, 0.4, 0.4, 5.9));
    tokio::time::sleep(Duration::from_secs(10)).await;

    let model = app.model().value.map.territory;
    assert_eq!(site.asked(), 0);
    assert_eq!(model.state, TerritoryState::ZoomedOut);
    assert_eq!((model.draw_zoom, model.merge_zoom, model.tap_zoom), (6.0, 7.5, 9.0));
    assert_eq!(model.line, Some(TextLine::new("zoom in to see WDGWars territories", Tone::Hint)));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_holds_automatic_requests_when_a_fetch_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::holding();
    site.fail_next("500 Internal Server Error");
    site.fail_next("500 Internal Server Error");
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);

    site.release();
    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    let failed = territory(&app, |model| model.told.is_some()).await;
    assert!(failed.told.is_some_and(|told| told.text.starts_with("WDGWars answered 500")));
    assert_eq!(failed.state, TerritoryState::PartlyMissing);

    // A new view inside the hold waits for its end.
    send(&app, over(0.0, 2.0));
    tokio::time::sleep(Duration::from_secs(59)).await;
    real_pause(Duration::from_millis(50)).await;
    assert_eq!(site.asked(), 1, "held");
    // The hold ends 60 s after the failure. Sleeping past it would wait on the held answer.
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(2).await;
    territory(&app, |model| model.state == TerritoryState::Fetching).await;
    site.release();
    territory(&app, |model| model.state == TerritoryState::PartlyMissing).await;

    assert_eq!(site.boxes(), ["0,0,1,1", "2,0,3,1"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_asks_with_new_key_at_once_when_key_is_replaced_during_a_fetch() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::holding();
    site.fail_next("401 Unauthorized");
    let file = Kept::holding("");
    let keychain = Kept::holding(&format!("[api-keys]\nwdgwars = \"{KEY}\"\n"));
    let app =
        App::start(Deps { endpoints: site.endpoints(), ..deps_kept(dir.path(), &file, &keychain) });
    send(&app, MapIntent::Visible(true));
    send(&app, overlay_on(RefreshAge::ThreeHours));

    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    let new_key = SettingsIntent::SetKey { key: KeyName::Wdgwars, text: NEW_KEY.to_owned() };
    app.send(Intent::Settings(new_key)).expect("the app takes it");
    real_pause(Duration::from_millis(50)).await;
    // The old key's request is refused once the key it carries is gone.
    site.release();
    // No hold: the paused clock stands still.
    site.until_asked(2).await;
    real_pause(Duration::from_millis(50)).await;
    let asking = app.model().value.map.territory;
    site.release();
    territory(&app, |model| model.revision == 1).await;

    assert_eq!(asking.told, None, "the old key's refusal says nothing of the new key");
    assert_eq!(site.keys(), [KEY, NEW_KEY]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keeps_old_data_when_cancel_ends_a_fetch() {
    let dir = tempfile::tempdir().expect("temp dir");
    let old = unix_now() - 2 * 3600;
    seed(&cache(dir.path()), Region::new(0, 0, 1, 1).expect("a region"), old);
    let site = Site::holding();
    let app = overlay(dir.path(), &site, RefreshAge::OneHour);

    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    territory(&app, |model| model.state == TerritoryState::Fetching).await;
    send(&app, MapIntent::CancelTerritories);
    territory(&app, |model| model.state != TerritoryState::Fetching).await;
    site.release();
    let model = territory(&app, |model| model.age.is_some()).await;
    tokio::time::sleep(Duration::from_secs(30)).await;

    assert_eq!(site.asked(), 1, "the cancel holds automatic requests");
    assert_eq!((model.revision, model.told), (0, None));
    assert_eq!(model.age, Some(TextLine::new("2 h old", Tone::Warning)));
    assert_eq!(fetched_at(dir.path(), 0, 0), Some(old));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keeps_old_data_when_overlay_is_turned_off_mid_fetch() {
    let dir = tempfile::tempdir().expect("temp dir");
    let old = unix_now() - 2 * 3600;
    seed(&cache(dir.path()), Region::new(0, 0, 1, 1).expect("a region"), old);
    let site = Site::holding();
    let app = overlay(dir.path(), &site, RefreshAge::OneHour);

    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    territory(&app, |model| model.state == TerritoryState::Fetching).await;
    send(&app, MapIntent::Territories(TerritoryPrefs::default()));
    territory(&app, |model| model.state == TerritoryState::Off).await;
    site.release();
    // The paused clock stands still until the job ends.
    tokio::time::sleep(Duration::from_secs(5)).await;

    let model = app.model().value.map.territory;
    assert_eq!((model.revision, model.told, model.line), (0, None, None));
    assert_eq!(fetched_at(dir.path(), 0, 0), Some(old));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keeps_old_data_and_words_cause_when_a_fetch_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let old = unix_now() - 2 * 3600;
    seed(&cache(dir.path()), Region::new(0, 0, 1, 1).expect("a region"), old);
    let site = Site::answering();
    site.fail_next("500 Internal Server Error");
    let app = overlay(dir.path(), &site, RefreshAge::OneHour);

    // Tile 0,1 was never stored.
    send(&app, camera(0.2, 0.2, 0.4, 1.5, 10.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let model = territory(&app, |model| model.told.is_some()).await;

    let told = model.told.expect("the cause");
    assert!(told.text.starts_with("WDGWars answered 500"), "{}", told.text);
    assert_eq!(told.tone, Tone::Fault);
    assert_eq!(model.state, TerritoryState::PartlyMissing);
    assert_eq!(
        model.line,
        Some(TextLine::new("no WDGWars territory data for part of the view", Tone::Warning))
    );
    assert_eq!(model.age, Some(TextLine::new("2 h old", Tone::Warning)));
    assert_eq!(model.revision, 0);
    assert_eq!(fetched_at(dir.path(), 0, 0), Some(old));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_revision_moves_when_a_fetch_commits_and_only_then() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);

    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    territory(&app, |model| model.revision == 1).await;
    // Plans each minute find nothing due.
    tokio::time::sleep(Duration::from_secs(200)).await;
    assert_eq!(app.model().value.map.territory.revision, 1);
    site.fail_next("500 Internal Server Error");
    send(&app, over(0.0, 2.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let failed = territory(&app, |model| model.told.is_some()).await;

    assert_eq!(failed.revision, 1);
    assert_eq!(site.asked(), 2);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_debug_prints_neither_key_nor_camera_when_formatted() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);
    let intent = Intent::Map(camera(0.123_457, 0.234_567, 0.345_679, 0.456_789, 9.5));
    let tap = Intent::Map(MapIntent::Tap(MapPoint { lat: 0.123_457, lon: 0.234_567 }));
    let bounds = MapBounds { south: 0.123_457, west: 0.234_567, north: 0.345_679, east: 0.456_789 };

    let shown = format!("{intent:?} {tap:?} {bounds:?} {:?}", app.model());

    for secret in [KEY, "0.123457", "0.234567", "0.345679", "0.456789"] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
    assert!(shown.contains("zoom: 9.5"), "{shown}");
    app.shutdown().await;
}

// The cells a view reads, and the tapped cell. Every cell is synthetic, in the tile at 0° N 0° E.

/// A cell's side, in micro-degrees: the site's 0.02°.
const STEP: i32 = 20_000;

/// The south-west corner of cell A, in micro-degrees: 0.5° N 0.5° E.
const A: (i32, i32) = (500_000, 500_000);

/// The south-west corner of cell B, A's east neighbor, in micro-degrees.
const B: (i32, i32) = (500_000, 500_000 + STEP);

/// The tile at 0° N 0° E.
fn home_tile() -> Region {
    Region::new(0, 0, 1, 1).expect("a region")
}

/// Degrees for `micro` micro-degrees.
fn deg(micro: i32) -> f64 {
    f64::from(micro) / 1_000_000.0
}

/// A point inside the cell whose south-west corner is `corner`.
fn inside((lat, lng): (i32, i32)) -> MapPoint {
    MapPoint { lat: deg(lat + STEP / 4), lon: deg(lng + STEP / 4) }
}

/// A box inside the tile at 0° N 0° E.
fn home_view() -> MapBounds {
    MapBounds { south: 0.2, west: 0.2, north: 0.8, east: 0.8 }
}

/// Cells A, crediting 3 APs, and B, crediting 12, stored in `dir`'s cache as fetched at
/// `fetched_at`.
fn seed_a_and_b(dir: &Path, fetched_at: i64) {
    let cells = [held(A.0, A.1, 3), held(B.0, B.1, 12)];
    seed_cells(&cache(dir), home_tile(), &cells, fetched_at);
}

/// The view `cells` holds, failing on `Off` or a refusal.
fn view_of(cells: TerritoryCells) -> TerritoryView {
    match cells {
        TerritoryCells::View(view) => view,
        other => panic!("a view, not {other:?}"),
    }
}

/// The text of a view holding nothing.
const EMPTY: &str = r#"{"type":"FeatureCollection","features":[]}"#;

/// The GeoJSON of one cell each, of [`SEED_GANG`], at `corners`, as [`App::territory_cells`]
/// writes it.
fn cells_at(corners: &[(i32, i32)]) -> String {
    let features: Vec<String> = corners
        .iter()
        .map(|&(lat, lng)| {
            let (w, s, e, n) = (deg(lng), deg(lat), deg(lng + STEP), deg(lat + STEP));
            format!(
                r##"{{"type":"Feature","geometry":{{"type":"Polygon","coordinates":[[[{w},{s}],[{e},{s}],[{e},{n}],[{w},{n}],[{w},{s}]]]}},"properties":{{"color":"#{SEED_COLOR:06x}"}}}}"##
            )
        })
        .collect();
    format!(r#"{{"type":"FeatureCollection","features":[{}]}}"#, features.join(","))
}

/// The GeoJSON of one run of `cells` seed cells eastward from the south-west corner `corner`.
fn run_at((lat, lng): (i32, i32), cells: i32) -> String {
    let (w, s, e, n) = (deg(lng), deg(lat), deg(lng + cells * STEP), deg(lat + STEP));
    format!(
        r##"{{"type":"FeatureCollection","features":[{{"type":"Feature","geometry":{{"type":"Polygon","coordinates":[[[{w},{s}],[{e},{s}],[{e},{n}],[{w},{n}],[{w},{s}]]]}},"properties":{{"color":"#{SEED_COLOR:06x}"}}}}]}}"##
    )
}

fn tap(app: &App, point: MapPoint) {
    send(app, MapIntent::Tap(point));
}

/// Wait for the model to carry a selected cell crediting `count` APs, and return it.
async fn selected(app: &App, count: u32) -> SelectedCell {
    let model = territory(app, |model| model.selected.as_ref().is_some_and(|c| c.count == count));
    model.await.selected.expect("a cell")
}

/// Wait for the model to carry no selected cell.
async fn deselected(app: &App) {
    territory(app, |model| model.selected.is_none()).await;
}

/// An app over a cache holding A and B, fetched a minute ago, the overlay on with `refresh`, the
/// camera at zoom 10 over the tile at 0° N 0° E.
async fn tapping(dir: &Path, site: &Site, refresh: RefreshAge) -> App {
    seed_a_and_b(dir, unix_now() - 60);
    let app = overlay(dir, site, refresh);
    send(&app, over(0.0, 0.0));
    territory(&app, |model| model.state != TerritoryState::ZoomedOut).await;
    app
}

/// Wait for the overlay to be on, in the model [`App::territory_cells`] reads.
async fn on(app: &App) {
    territory(app, |model| model.state != TerritoryState::Off).await;
}

#[tokio::test(start_paused = true)]
async fn territory_cells_returns_cells_and_step_when_overlay_is_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fetched_at = unix_now() - 60;
    seed_a_and_b(dir.path(), fetched_at);
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);
    on(&app).await;

    let view = view_of(app.territory_cells(home_view(), 10.0).await);

    assert_eq!(view.revision, 0);
    assert_eq!(view.band, TerritoryBand::Cells);
    assert_eq!(view.step, Some(GridStep { lat: 0.02, lng: 0.02 }));
    assert_eq!((view.geojson, view.runs, view.cells), (cells_at(&[A, B]), 2, 2));
    assert_eq!(view.tiles, [StoredTile { south: 0, west: 0, fetched_at }]);
    assert_eq!(site.asked(), 0);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_cells_returns_nothing_when_overlay_is_off() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed_a_and_b(dir.path(), unix_now() - 60);
    let site = Site::answering();
    let app = keyed_app(dir.path(), &site, KEY);
    send(&app, MapIntent::Visible(true));

    let cells = app.territory_cells(home_view(), 10.0).await;

    assert_eq!(cells, TerritoryCells::Off);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_cells_reads_off_until_model_leaves_off_when_overlay_is_turned_on() {
    let dir = tempfile::tempdir().expect("temp dir");
    // Fresh, so nothing is due and no commit moves the revision.
    seed_a_and_b(dir.path(), unix_now() - 60);
    let site = Site::answering();
    let app = keyed_app(dir.path(), &site, KEY);
    send(&app, MapIntent::Visible(true));
    send(&app, over(0.0, 0.0));
    territory(&app, |model| model.state == TerritoryState::Off).await;

    // The task has not yet taken the intent, so the model still shows the overlay off.
    send(&app, overlay_on(RefreshAge::ThreeHours));
    let early = app.territory_cells(home_view(), 10.0).await;
    on(&app).await;
    let view = view_of(app.territory_cells(home_view(), 10.0).await);

    assert_eq!(early, TerritoryCells::Off);
    assert_eq!((view.revision, view.geojson), (0, cells_at(&[A, B])));
    assert_eq!(app.model().value.map.territory.revision, 0);
    assert_eq!(site.asked(), 0);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_cells_returns_no_step_when_nothing_is_stored() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);
    on(&app).await;

    let view = view_of(app.territory_cells(home_view(), 10.0).await);

    assert_eq!(view.band, TerritoryBand::Cells);
    assert_eq!(
        (view.step, view.geojson.as_str(), view.runs, view.tiles),
        (None, EMPTY, 0, Vec::new())
    );
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_cells_reads_old_set_during_a_fetch_and_new_set_with_new_revision_after_commit() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed_cells(&cache(dir.path()), home_tile(), &[held(A.0, A.1, 3)], unix_now() - 2 * 3600);
    let site = Site::holding_mid_body();
    site.answer_with(&answer_of(&[(deg(B.0), deg(B.1), 12)]));
    let app = overlay(dir.path(), &site, RefreshAge::OneHour);

    send(&app, over(0.0, 0.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    territory(&app, |model| model.state == TerritoryState::Fetching).await;
    // The answer's head and gangs are in, and the import's transaction open.
    real_pause(Duration::from_millis(200)).await;
    let during = view_of(app.territory_cells(home_view(), 10.0).await);
    assert_eq!((during.revision, during.geojson), (0, cells_at(&[A])));

    site.release();
    territory(&app, |model| model.revision == 1).await;
    let after = view_of(app.territory_cells(home_view(), 10.0).await);

    assert_eq!((after.revision, after.geojson), (1, cells_at(&[B])));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_cells_refuses_when_view_holds_more_than_the_cap() {
    let dir = tempfile::tempdir().expect("temp dir");
    // Rows of 250 cells, 5° wide, from 0° N 0° E.
    let cells: Vec<_> = (0..=CELL_CAP)
        .map(|i| {
            let (row, col) = (i32::try_from(i / 250).expect("a row"), i32::try_from(i % 250));
            held(row * STEP, col.expect("a column") * STEP, 1)
        })
        .collect();
    let region = Region::new(0, 0, 5, 5).expect("a region");
    seed_cells(&cache(dir.path()), region, &cells, unix_now() - 60);
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);
    on(&app).await;

    let view = MapBounds { south: 0.0, west: 0.0, north: 4.99, east: 4.99 };
    let refused = app.territory_cells(view, 6.0).await;

    let line = TextLine::new("too many WDGWars territories in view: zoom in", Tone::Hint);
    assert_eq!(refused, TerritoryCells::TooMany { revision: 0, line });
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_cells_lists_only_stored_tiles_when_view_spans_an_unstored_tile() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fetched_at = unix_now() - 60;
    seed_a_and_b(dir.path(), fetched_at);
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);
    on(&app).await;

    // Over the tile at 0° N 0° E, stored, and the one at 0° N 1° E, never stored.
    let wide = MapBounds { south: 0.2, west: 0.2, north: 0.8, east: 1.5 };
    let view = view_of(app.territory_cells(wide, 10.0).await);

    assert_eq!(view.tiles, [StoredTile { south: 0, west: 0, fetched_at }]);
    assert_eq!((view.geojson, view.runs, view.cells), (cells_at(&[A, B]), 2, 2));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_cells_reads_each_band_when_zoom_crosses_each_boundary() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed_a_and_b(dir.path(), unix_now() - 60);
    let site = Site::answering();
    let app = overlay(dir.path(), &site, RefreshAge::ThreeHours);
    on(&app).await;

    let below = view_of(app.territory_cells(home_view(), 5.99).await);
    let merged = view_of(app.territory_cells(home_view(), 6.0).await);
    let merged_last = view_of(app.territory_cells(home_view(), 7.49).await);
    let cells = view_of(app.territory_cells(home_view(), 7.5).await);

    assert_eq!(below.band, TerritoryBand::Hidden);
    assert_eq!((below.step, below.geojson.as_str(), below.tiles), (None, EMPTY, Vec::new()));
    // One gang's neighbors are one run of two cells from the draw boundary to the merge one.
    for view in [&merged, &merged_last] {
        assert_eq!(view.band, TerritoryBand::Merged);
        assert_eq!((view.runs, view.cells), (1, 2));
        assert_eq!(view.geojson, run_at(A, 2));
    }
    // From the merge boundary every run is one cell.
    assert_eq!(cells.band, TerritoryBand::Cells);
    assert_eq!((cells.geojson, cells.runs, cells.cells), (cells_at(&[A, B]), 2, 2));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_selects_held_cell_when_tapped_with_none_selected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = tapping(dir.path(), &site, RefreshAge::ThreeHours).await;

    tap(&app, inside(A));
    let cell = selected(&app, 3).await;

    let expected = SelectedCell {
        south: 0.5,
        west: 0.5,
        north: 0.52,
        east: 0.52,
        gang: SEED_GANG.to_owned(),
        color: SEED_COLOR,
        count: 3,
        count_line: "3 APs".to_owned(),
    };
    assert_eq!(cell, expected);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_clears_selection_when_selected_cell_is_tapped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = tapping(dir.path(), &site, RefreshAge::ThreeHours).await;
    tap(&app, inside(A));
    selected(&app, 3).await;

    tap(&app, inside(A));
    deselected(&app).await;
    real_pause(Duration::from_millis(100)).await;

    assert_eq!(app.model().value.map.territory.selected, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_moves_selection_when_another_held_cell_is_tapped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = tapping(dir.path(), &site, RefreshAge::ThreeHours).await;
    tap(&app, inside(A));
    selected(&app, 3).await;

    tap(&app, inside(B));
    let cell = selected(&app, 12).await;

    assert_eq!((cell.west, cell.east, cell.count_line.as_str()), (0.52, 0.54, "12 APs"));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_clears_selection_when_unheld_cell_is_tapped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = tapping(dir.path(), &site, RefreshAge::ThreeHours).await;
    tap(&app, inside(A));
    selected(&app, 3).await;

    // A's north neighbor, in the same stored tile, is held by no gang.
    tap(&app, inside((A.0 + STEP, A.1)));
    deselected(&app).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_clears_selection_when_tap_is_in_a_tile_not_stored() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = tapping(dir.path(), &site, RefreshAge::ThreeHours).await;
    tap(&app, inside(A));
    selected(&app, 3).await;

    tap(&app, MapPoint { lat: 0.5, lon: 1.5 });
    deselected(&app).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_ignores_tap_when_overlay_is_off() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed_a_and_b(dir.path(), unix_now() - 60);
    let site = Site::answering();
    let app = keyed_app(dir.path(), &site, KEY);
    send(&app, MapIntent::Visible(true));
    send(&app, over(0.0, 0.0));

    tap(&app, inside(A));
    real_pause(Duration::from_millis(100)).await;
    send(&app, overlay_on(RefreshAge::ThreeHours));
    on(&app).await;
    real_pause(Duration::from_millis(100)).await;

    assert_eq!(app.model().value.map.territory.selected, None, "the tap was not kept");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_clears_selection_when_camera_rests_below_draw_boundary() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = tapping(dir.path(), &site, RefreshAge::ThreeHours).await;
    tap(&app, inside(A));
    selected(&app, 3).await;

    send(&app, camera(0.2, 0.2, 0.8, 0.8, 5.99));
    deselected(&app).await;
    tap(&app, inside(B));
    real_pause(Duration::from_millis(100)).await;

    let model = app.model().value.map.territory;
    assert_eq!(model.state, TerritoryState::ZoomedOut);
    assert_eq!(model.selected, None, "a tap there selects nothing");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_clears_selection_when_a_refresh_drops_the_cell() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed_a_and_b(dir.path(), unix_now() - 2 * 3600);
    let site = Site::holding();
    site.answer_with(&answer_of(&[(deg(B.0), deg(B.1), 12)]));
    let app = overlay(dir.path(), &site, RefreshAge::OneHour);
    send(&app, over(0.0, 0.0));
    tap(&app, inside(A));
    selected(&app, 3).await;

    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    site.release();
    territory(&app, |model| model.revision == 1).await;
    deselected(&app).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_rereads_selection_when_a_refresh_changes_its_count() {
    let dir = tempfile::tempdir().expect("temp dir");
    seed_a_and_b(dir.path(), unix_now() - 2 * 3600);
    let site = Site::holding();
    site.answer_with(&answer_of(&[(deg(A.0), deg(A.1), 7), (deg(B.0), deg(B.1), 12)]));
    let app = overlay(dir.path(), &site, RefreshAge::OneHour);
    send(&app, over(0.0, 0.0));
    tap(&app, inside(A));
    selected(&app, 3).await;

    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;
    site.release();
    let cell = selected(&app, 7).await;

    assert_eq!(cell.count_line, "7 APs");
    assert_eq!(app.model().value.map.territory.revision, 1);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_clears_selection_when_overlay_is_turned_off() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let app = tapping(dir.path(), &site, RefreshAge::ThreeHours).await;
    tap(&app, inside(A));
    selected(&app, 3).await;

    send(&app, MapIntent::Territories(TerritoryPrefs::default()));
    territory(&app, |model| model.state == TerritoryState::Off).await;
    send(&app, overlay_on(RefreshAge::ThreeHours));
    on(&app).await;
    real_pause(Duration::from_millis(100)).await;

    assert_eq!(app.model().value.map.territory.selected, None, "cleared, not hidden");
    app.shutdown().await;
}

// SAVE FOR OFFLINE, against a local WDGWars. Every center is synthetic, in open ocean near 0° N
// 30° W, and every view near 0° N 20° W.

/// Where the phone is when it keeps: inside the tile at 0° N 31° W.
const SEA: TrailPoint = TrailPoint { lat: 0.5, lon: -30.5 };

/// An app with its files in `dir`, WDGWars at `site` with [`KEY`], the phone's feed `feed`, and
/// the overlay on with the map hidden.
fn keeping_app(dir: &Path, site: &Site, feed: &FixFeed) -> App {
    let keys = ApiKeys { wdgwars: KEY.to_owned(), ..ApiKeys::default() };
    let deps = Deps { location: Some(feed.clone()), ..deps_with(dir, keys, site.endpoints()) };
    let app = App::start(deps);
    send(&app, overlay_on(RefreshAge::ThreeHours));
    app
}

/// SAVE FOR OFFLINE at `radius`, the phone holding a fresh fix at [`SEA`].
fn keep(app: &App, feed: &FixFeed, radius: KeepRadius) {
    push(feed, SEA);
    send(app, MapIntent::KeepOffline(radius));
}

/// The requests a keep at [`SEA`] makes over an empty cache, as `bbox`es.
fn planned_boxes(meters: f64) -> Vec<String> {
    let plan = KeepPlan::new(SEA.lat, SEA.lon, meters).expect("a plan");
    plan.requests(&[], unix_now()).iter().map(bbox).collect()
}

/// A region as its request's `bbox`: west, south, east, north.
fn bbox(region: &Region) -> String {
    format!("{},{},{},{}", region.west(), region.south(), region.east(), region.north())
}

/// Every tile the requests' `bbox`es cover, each once.
fn tiles_asked(site: &Site) -> std::collections::BTreeSet<(i16, i16)> {
    let mut tiles = std::collections::BTreeSet::new();
    for asked in site.boxes() {
        let edges: Vec<i16> =
            asked.split(',').map(|edge| edge.parse().expect("a degree")).collect();
        let [west, south, east, north] = edges[..] else { panic!("four edges in {asked}") };
        for lat in south..north {
            for lng in west..east {
                assert!(tiles.insert((lat, lng)), "{lat},{lng} asked twice");
            }
        }
    }
    tiles
}

#[tokio::test(start_paused = true)]
async fn territory_keep_asks_for_circle_tiles_when_each_radius_in_both_units() {
    for distance in [Distance::Feet, Distance::Meters] {
        for radius in KeepRadius::ALL {
            let dir = tempfile::tempdir().expect("temp dir");
            let site = Site::answering();
            let feed = FixFeed::new(DEFAULT_MAX_AGE);
            let app = keeping_app(dir.path(), &site, &feed);
            let units = Units { distance, ..Units::default() };
            app.send(Intent::Settings(SettingsIntent::SetUnits(units))).expect("the app takes it");

            keep(&app, &feed, radius);
            let model = territory(&app, |model| model.keep_told.is_some()).await;

            let label = model
                .keep_radii
                .iter()
                .find(|choice| choice.radius == radius)
                .expect("each radius is offered")
                .label
                .clone();
            let told = format!("refreshed 0 cells within {label}");
            assert_eq!(model.keep_told, Some(TextLine::new(told, Tone::Ok)), "{label}");
            assert_eq!(site.boxes(), planned_boxes(radius.meters(distance)), "{label}");
            assert_eq!(model.revision, u64::try_from(site.asked()).unwrap());
            assert_eq!(model.keep_progress, None);
            app.shutdown().await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn territory_keep_skips_tiles_fetched_within_five_minutes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = cache(dir.path());
    let now = unix_now();
    seed(&path, Region::new(0, -31, 1, -30).expect("a region"), now - 60);
    seed(&path, Region::new(0, -30, 1, -29).expect("a region"), now - 600);
    let site = Site::answering();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);

    // 80 km: the 3 × 3 tiles around the center's.
    keep(&app, &feed, KeepRadius::Small);
    territory(&app, |model| model.keep_told.is_some()).await;

    let mut wanted: std::collections::BTreeSet<(i16, i16)> =
        (-1..=1).flat_map(|lat| (-32..=-30).map(move |lng| (lat, lng))).collect();
    wanted.remove(&(0, -31));
    assert_eq!(tiles_asked(&site), wanted);
    assert_eq!(fetched_at(dir.path(), 0, -31), Some(now - 60), "the fresh tile stays");
    assert!(fetched_at(dir.path(), 0, -30).is_some_and(|at| at >= now), "the older is asked");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_asks_regions_in_turn_and_counts_progress_when_circle_spans_several() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::holding();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    let planned = planned_boxes(KeepRadius::Large.meters(Distance::Meters));
    let of = u32::try_from(planned.len()).unwrap();
    assert!(of > 2, "{planned:?}");

    keep(&app, &feed, KeepRadius::Large);
    site.until_asked(1).await;
    let first =
        territory(&app, |model| model.keep_progress.as_ref().is_some_and(|p| p.of > 0)).await;
    let progress = first.keep_progress.expect("running");
    assert_eq!((progress.on, progress.of, progress.line), (1, of, format!("1 of {of}")));
    assert_eq!(first.revision, 0);
    real_pause(Duration::from_millis(100)).await;
    assert_eq!(site.asked(), 1, "one request at a time");

    site.release();
    site.until_asked(2).await;
    let second = territory(&app, |model| model.revision == 1).await;
    assert_eq!(second.keep_progress.map(|p| p.line), Some(format!("2 of {of}")));
    real_pause(Duration::from_millis(100)).await;
    assert_eq!(site.asked(), 2, "one request at a time");
    for n in 3..=planned.len() {
        site.release();
        site.until_asked(n).await;
    }
    site.release();
    let done = territory(&app, |model| model.keep_told.is_some()).await;

    assert_eq!(done.revision, u64::from(of), "each commit moves the revision");
    assert_eq!(done.keep_progress, None);
    assert_eq!(site.boxes(), planned);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_waits_for_phone_fix_when_pressed_before_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    send(&app, MapIntent::KeepShown(true));

    // The press comes before the phone's first fix, as it does while the permission is asked.
    send(&app, MapIntent::KeepOffline(KeepRadius::Small));
    let waiting = territory(&app, |model| model.keep_progress.is_some()).await;
    let progress = waiting.keep_progress.expect("waiting");
    assert_eq!((progress.on, progress.of), (0, 0));
    assert_eq!(progress.line, "waiting for a position");
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(site.asked(), 0);

    push(&feed, SEA);
    let model = territory(&app, |model| model.keep_told.is_some()).await;

    assert_eq!(model.keep_told, Some(TextLine::new("refreshed 0 cells within 80 km", Tone::Ok)));
    assert_eq!(site.boxes(), planned_boxes(KeepRadius::Small.meters(Distance::Meters)));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_says_no_position_when_none_comes_within_two_minutes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    feed.lost(FeedLoss::Disabled);

    send(&app, MapIntent::KeepOffline(KeepRadius::Medium));
    let waiting = territory(&app, |model| model.keep_progress.is_some()).await;
    assert_eq!(
        waiting.keep_progress.map(|progress| progress.line),
        Some("waiting for a position: the phone's location is off".to_owned())
    );
    tokio::time::sleep(Duration::from_secs(120)).await;
    let model = territory(&app, |model| model.keep_told.is_some()).await;

    assert_eq!(
        model.keep_told,
        Some(TextLine::new(
            "no position found within 2 minutes, so no territories were downloaded; try again \
             under open sky",
            Tone::Warning
        ))
    );
    assert_eq!(model.keep_progress, None);
    assert_eq!(site.asked(), 0);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_wants_location_while_keep_waits_for_position() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    assert!(!app.model().value.wants.location, "the map hidden, and the keep box too");

    send(&app, MapIntent::KeepOffline(KeepRadius::Small));
    let waiting =
        until(&app, |model| model.wants.location && model.map.territory.keep_progress.is_some())
            .await
            .value;
    send(&app, MapIntent::CancelKeepOffline);
    let canceled = until(&app, |model| !model.wants.location).await.value;

    assert_eq!(waiting.stage, Stage::NoBridge);
    assert_eq!(
        canceled.map.territory.keep_told,
        Some(TextLine::new("the territory download was canceled", Tone::Hint))
    );
    assert_eq!(site.asked(), 0);
    app.shutdown().await;
}

/// A keep of 400 km at [`SEA`] whose first region has landed and whose second is held at the
/// site: the app, its site and feed, and the planned requests.
async fn keep_halfway(dir: &Path) -> (App, Site, FixFeed, Vec<Region>) {
    let site = Site::holding();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir, &site, &feed);
    let plan = KeepPlan::new(SEA.lat, SEA.lon, 400_000.0).expect("a plan");
    let planned = plan.requests(&[], unix_now());

    keep(&app, &feed, KeepRadius::Large);
    site.until_asked(1).await;
    site.release();
    site.until_asked(2).await;
    territory(&app, |model| model.revision == 1).await;
    (app, site, feed, planned)
}

/// When the south-west tile of `region` was fetched, as stored in `dir`'s cache.
fn region_fetched_at(dir: &Path, region: &Region) -> Option<i64> {
    fetched_at(dir, region.south(), region.west())
}

#[tokio::test(start_paused = true)]
async fn territory_keep_keeps_landed_regions_when_canceled() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, site, _feed, planned) = keep_halfway(dir.path()).await;

    send(&app, MapIntent::CancelKeepOffline);
    territory(&app, |model| model.keep_progress.is_none()).await;
    site.release();
    let model = territory(&app, |model| model.keep_told.is_some()).await;
    tokio::time::sleep(Duration::from_secs(150)).await;

    assert_eq!(
        model.keep_told,
        Some(TextLine::new("the territory download was canceled", Tone::Hint))
    );
    assert_eq!(model.revision, 1);
    assert_eq!(site.asked(), 2);
    assert!(region_fetched_at(dir.path(), &planned[0]).is_some(), "the first region stays");
    assert_eq!(region_fetched_at(dir.path(), &planned[1]), None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_starts_again_when_asked_right_after_cancel() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::holding();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    keep(&app, &feed, KeepRadius::Large);
    site.until_asked(1).await;
    territory(&app, |model| model.keep_progress.as_ref().is_some_and(|p| p.of > 0)).await;

    send(&app, MapIntent::CancelKeepOffline);
    territory(&app, |model| model.keep_progress.is_none()).await;
    // The canceled job still waits on its answer: the press waits behind it.
    keep(&app, &feed, KeepRadius::Small);
    let queued = territory(&app, |model| model.keep_progress.is_some()).await;
    assert_eq!(queued.keep_progress.map(|p| p.line), Some("starting".to_owned()));
    assert_eq!(queued.keep_told, None);
    real_pause(Duration::from_millis(100)).await;
    assert_eq!(site.asked(), 1, "one request at a time");

    site.release();
    site.until_asked(2).await;
    site.release();
    let model = territory(&app, |model| model.keep_told.is_some()).await;

    assert_eq!(model.keep_told, Some(TextLine::new("refreshed 0 cells within 80 km", Tone::Ok)));
    assert_eq!(site.boxes()[1], "-32,-1,-29,2");
    assert_eq!(model.revision, 1, "the canceled request committed nothing");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_keeps_landed_regions_when_overlay_turned_off() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (app, site, _feed, planned) = keep_halfway(dir.path()).await;

    send(&app, MapIntent::Territories(TerritoryPrefs::default()));
    territory(&app, |model| model.state == TerritoryState::Off && model.keep_progress.is_none())
        .await;
    site.release();
    // The paused clock stands still until the job ends.
    tokio::time::sleep(Duration::from_secs(5)).await;
    real_pause(Duration::from_millis(100)).await;
    tokio::time::sleep(Duration::from_secs(5)).await;

    let model = app.model().value.map.territory;
    assert_eq!((model.keep_told, model.keep_progress), (None, None));
    assert_eq!(site.asked(), 2);
    assert!(region_fetched_at(dir.path(), &planned[0]).is_some(), "the first region stays");
    assert_eq!(region_fetched_at(dir.path(), &planned[1]), None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_ends_keeps_landed_and_words_cause_when_a_fetch_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    site.fail_next("200 OK");
    site.fail_next("401 Unauthorized");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    let planned =
        KeepPlan::new(SEA.lat, SEA.lon, 400_000.0).expect("a plan").requests(&[], unix_now());

    keep(&app, &feed, KeepRadius::Large);
    let model = territory(&app, |model| model.keep_told.is_some()).await;
    tokio::time::sleep(Duration::from_secs(150)).await;

    let told = model.keep_told.expect("the cause");
    assert!(told.text.starts_with("WDGWars rejected the key"), "{}", told.text);
    assert_eq!(told.tone, Tone::Fault);
    assert_eq!(model.revision, 1);
    assert_eq!(site.asked(), 2, "a failure is not retried");
    assert!(region_fetched_at(dir.path(), &planned[0]).is_some(), "the first region stays");
    assert_eq!(region_fetched_at(dir.path(), &planned[1]), None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_waits_for_view_fetch_and_view_waits_for_keep() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::holding();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    send(&app, MapIntent::Visible(true));
    send(&app, over(0.0, -20.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    site.until_asked(1).await;

    // 80 km: one region.
    keep(&app, &feed, KeepRadius::Small);
    let waiting = territory(&app, |model| model.keep_progress.is_some()).await;
    assert_eq!(waiting.keep_progress.map(|p| p.line), Some("starting".to_owned()));
    real_pause(Duration::from_millis(100)).await;
    assert_eq!(site.asked(), 1, "the keep waits for the view's fetch");

    site.release();
    site.until_asked(2).await;
    // A new view, and the map shown again: a plan due at once. The paused clock stands still
    // while the keep's request is held, so only a plan due now could start.
    send(&app, over(0.0, -22.0));
    send(&app, MapIntent::Visible(false));
    send(&app, MapIntent::Visible(true));
    real_pause(Duration::from_millis(200)).await;
    assert_eq!(site.asked(), 2, "the view waits for the keep");

    site.release();
    site.until_asked(3).await;
    site.release();
    let model = territory(&app, |model| model.revision == 3).await;

    assert_eq!(site.boxes(), ["-20,0,-19,1", "-32,-1,-29,2", "-22,0,-21,1"]);
    assert_eq!(model.keep_told, Some(TextLine::new("refreshed 0 cells within 80 km", Tone::Ok)));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_runs_when_map_hidden_or_zoomed_out() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    send(&app, camera(0.0, -40.0, 10.0, -20.0, 3.0));

    keep(&app, &feed, KeepRadius::Small);
    let model = territory(&app, |model| model.keep_told.is_some()).await;

    assert_eq!(model.state, TerritoryState::ZoomedOut);
    assert_eq!(model.keep_told, Some(TextLine::new("refreshed 0 cells within 80 km", Tone::Ok)));
    assert_eq!(site.boxes(), ["-32,-1,-29,2"]);
    assert!(fetched_at(dir.path(), 0, -31).is_some());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_asks_around_phone_fix_when_keep_box_is_shown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    send(&app, MapIntent::KeepShown(true));
    until(&app, |model| model.wants.location).await;

    keep(&app, &feed, KeepRadius::Small);
    let model = territory(&app, |model| model.keep_told.is_some()).await;

    assert_eq!(model.keep_told, Some(TextLine::new("refreshed 0 cells within 80 km", Tone::Ok)));
    assert_eq!(site.boxes(), ["-32,-1,-29,2"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_words_kept_cells_when_answer_holds_some() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::answering();
    site.answer_with(&answer_of(&[(0.5, -30.5, 3), (0.52, -30.5, 1)]));
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);

    keep(&app, &feed, KeepRadius::Small);
    let model = territory(&app, |model| model.keep_told.is_some()).await;

    assert_eq!(model.keep_told, Some(TextLine::new("refreshed 2 cells within 80 km", Tone::Ok)));
    assert_eq!(
        model.stored,
        Some(TextLine::new("2 cells stored, the oldest under a minute old", Tone::Hint))
    );
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_model_words_stored_cells_and_oldest_age_at_start() {
    let empty = tempfile::tempdir().expect("temp dir");
    let app = App::start(deps(empty.path(), None));
    let model = territory(&app, |model| model.stored.is_some()).await;
    assert_eq!(model.stored, Some(TextLine::new("no WDGWars territories stored", Tone::Hint)));
    app.shutdown().await;

    let dir = tempfile::tempdir().expect("temp dir");
    let cells = [held(A.0, A.1, 3), held(B.0, B.1, 1)];
    let region = Region::new(0, 0, 1, 1).expect("a region");
    seed_cells(&cache(dir.path()), region, &cells, unix_now() - 3 * 3600 - 60);
    let app = App::start(deps(dir.path(), None));
    let model = territory(&app, |model| model.stored.is_some()).await;

    assert_eq!(model.stored, Some(TextLine::new("2 cells stored, the oldest 3 h old", Tone::Hint)));
    assert_eq!(model.state, TerritoryState::Off, "the overlay need not be on");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn territory_keep_debug_prints_no_center_when_formatted() {
    let dir = tempfile::tempdir().expect("temp dir");
    let site = Site::holding();
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = keeping_app(dir.path(), &site, &feed);
    let center = TrailPoint { lat: 0.512_345, lon: -30.567_891 };
    push(&feed, center);
    let intent = Intent::Map(MapIntent::KeepOffline(KeepRadius::Small));
    app.send(intent.clone()).expect("the app takes it");
    site.until_asked(1).await;
    let running = territory(&app, |model| model.keep_progress.is_some()).await;

    let shown = format!("{intent:?} {running:?}");

    for secret in [KEY, "0.512345", "30.567891"] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
    site.release();
    app.shutdown().await;
}

/// Where the phone keeps the streets around: synthetic, at 37° N 0° E, where the hand-worked plans
/// of `map::streets` lie.
const STREETS_AT: TrailPoint = TrailPoint { lat: 37.0, lon: 0.0 };

/// An app with no device, its files in `dir` and the phone's feed `feed`.
fn streets_app(dir: &Path, feed: &FixFeed) -> App {
    App::start(deps(dir, Some(feed.clone())))
}

/// Wait for a streets keep's model `seen` holds for, and return it.
async fn streets(app: &App, seen: impl Fn(&StreetsKeepModel) -> bool) -> StreetsKeepModel {
    until(app, |model| seen(&model.map.streets)).await.value.map.streets
}

/// Keep the streets at `radius`, the phone holding a fresh fix at [`STREETS_AT`], and wait for the
/// order.
async fn keep_streets(app: &App, feed: &FixFeed, radius: KeepRadius) -> StreetsOrder {
    push(feed, STREETS_AT);
    send(app, MapIntent::KeepStreets(radius));
    streets(app, |model| model.order.is_some()).await.order.expect("an order")
}

/// The area `id` the phone holds, of 80 km around `(lat, lon)`, a synthetic place, kept `hours`
/// ago with an hour's slack, holding `tiles` of 2,475 to zoom 13 and 31.2 MB.
fn area(id: u64, (lat, lon): (f64, f64), hours: i64, tiles: u32) -> StreetsHeld {
    StreetsHeld {
        id,
        tiles,
        of: 2_475,
        top_zoom: 13,
        bytes: 31_200_000,
        lat,
        lon,
        meters: 80_000.0,
        kept_unix: unix_now() - hours * 3_600 - 1_800,
    }
}

/// One area the phone holds, far from [`STREETS_AT`], sent last so the model that shows it has
/// taken every intent before.
fn holding(tiles: u32) -> StreetsHeld {
    area(1, (10.0, 20.0), 0, tiles)
}

/// Send `held`, the first the phone reports, and wait for the model that words it: every intent
/// sent before has been taken.
async fn settled(app: &App, held: StreetsHeld) -> StreetsKeepModel {
    send(app, MapIntent::StreetsHeld(vec![held]));
    streets(app, |model| model.total.is_some()).await
}

#[tokio::test(start_paused = true)]
async fn streets_keep_orders_box_around_position_when_pressed_with_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);

    let order = keep_streets(&app, &feed, KeepRadius::Small).await;

    let plan = StreetsPlan::new(STREETS_AT.lat, STREETS_AT.lon, 80_000.0).expect("a plan");
    assert_eq!(order.id, 1);
    assert_eq!(
        (order.south, order.west, order.north, order.east),
        (plan.south, plan.west, plan.north, plan.east)
    );
    assert!(order.south < 37.0 && order.north > 37.0 && order.west < 0.0 && order.east > 0.0);
    assert_eq!((order.min_zoom, order.top_zoom, order.tiles), (0, 13, 2_475));
    assert_eq!((order.max_bytes, order.parallel), (50_000_000, 4));
    let model = app.model().value.map.streets;
    let progress = model.progress.expect("running");
    assert_eq!((progress.on, progress.of, progress.line.as_str()), (0, 2_475, "starting"));
    assert_eq!(model.told, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_waits_and_words_loss_then_orders_when_first_fix_comes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    feed.lost(FeedLoss::Disabled);

    send(&app, MapIntent::KeepStreets(KeepRadius::Small));
    let waiting = streets(&app, |model| model.progress.is_some()).await;
    let progress = waiting.progress.expect("waiting");
    assert_eq!((progress.on, progress.of), (0, 0));
    assert_eq!(progress.line, "waiting for a position: the phone's location is off");
    assert_eq!(waiting.order, None);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(app.model().value.map.streets.order, None);

    push(&feed, STREETS_AT);
    let model = streets(&app, |model| model.order.is_some()).await;

    let order = model.order.expect("an order");
    assert_eq!((order.id, order.top_zoom, order.tiles), (1, 13, 2_475));
    assert_eq!(model.progress.map(|progress| progress.line), Some("starting".to_owned()));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_says_no_position_when_none_comes_within_two_minutes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);

    send(&app, MapIntent::KeepStreets(KeepRadius::Medium));
    streets(&app, |model| model.progress.is_some()).await;
    tokio::time::sleep(Duration::from_secs(120)).await;
    let model = streets(&app, |model| model.told.is_some()).await;

    assert_eq!(
        model.told,
        Some(TextLine::new(
            "no position found within 2 minutes, so no streets were downloaded; try again under \
             open sky",
            Tone::Warning
        ))
    );
    assert_eq!((model.progress, model.order), (None, None));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_ignores_later_reports_when_canceled() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let order = keep_streets(&app, &feed, KeepRadius::Small).await;

    send(&app, MapIntent::CancelKeepStreets);
    let canceled = streets(&app, |model| model.order.is_none()).await;
    // The canceled download reports late.
    send(&app, MapIntent::StreetsProgress { id: order.id, tiles: 10, bytes: 1_000 });
    send(&app, MapIntent::StreetsEnded { id: order.id, end: StreetsEnd::Kept });
    let model = settled(&app, holding(10)).await;

    let told = Some(TextLine::new("the street download was canceled", Tone::Hint));
    assert_eq!((canceled.told, canceled.progress), (told.clone(), None));
    assert_eq!((model.told, model.progress, model.order), (told, None, None));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_ends_and_forgets_how_it_ended_when_streets_turned_off() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let first = keep_streets(&app, &feed, KeepRadius::Small).await;
    send(&app, MapIntent::CancelKeepStreets);
    streets(&app, |model| model.told.is_some()).await;
    let second = keep_streets(&app, &feed, KeepRadius::Small).await;

    send(&app, MapIntent::Streets(false));
    let off = streets(&app, |model| model.order.is_none()).await;

    assert_eq!((first.id, second.id), (1, 2));
    assert_eq!((off.told, off.progress), (None, None));
    // A late report of the keep the switch ended changes nothing.
    send(&app, MapIntent::StreetsEnded { id: second.id, end: StreetsEnd::Kept });
    let model = settled(&app, holding(2_475)).await;
    assert_eq!((model.told, model.progress, model.order), (None, None, None));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_refuses_press_when_streets_are_off() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    send(&app, MapIntent::Streets(false));
    push(&feed, STREETS_AT);

    send(&app, MapIntent::KeepStreets(KeepRadius::Small));
    let off = settled(&app, holding(2_475)).await;

    assert_eq!((off.progress, off.order), (None, None));
    // On again, a press orders.
    send(&app, MapIntent::Streets(true));
    let order = keep_streets(&app, &feed, KeepRadius::Small).await;
    assert_eq!(order.id, 1);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_refuses_press_when_one_runs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let first = keep_streets(&app, &feed, KeepRadius::Small).await;

    send(&app, MapIntent::KeepStreets(KeepRadius::Large));
    let model = settled(&app, holding(2_475)).await;

    assert_eq!(model.order, Some(first));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_words_progress_when_phone_reports() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let order = keep_streets(&app, &feed, KeepRadius::Small).await;

    // Another download's report is ignored.
    send(&app, MapIntent::StreetsProgress { id: order.id + 1, tiles: 9, bytes: 9 });
    let other = settled(&app, holding(9)).await;
    send(&app, MapIntent::StreetsProgress { id: order.id, tiles: 1_200, bytes: 18_300_000 });
    let model = streets(&app, |model| model.progress.as_ref().is_some_and(|p| p.on > 0)).await;

    let starting = other.progress.expect("running");
    assert_eq!((starting.on, starting.of, starting.line.as_str()), (0, 2_475, "starting"));
    let progress = model.progress.expect("running");
    assert_eq!((progress.on, progress.of), (1_200, 2_475));
    assert_eq!(progress.line, "1,200 of 2,475 tiles, 18.3 MB");
    assert_eq!(model.order, Some(order));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_words_each_end_when_phone_reports_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let ends = [
        (StreetsEnd::Kept, "saved 2,475 street tiles to zoom 13 within 80 km", Tone::Ok),
        // No progress before it: none counts as kept.
        (
            StreetsEnd::Capped,
            "stopped at 50 MB with 0 of 2,475 street tiles saved; part of the area may show less \
             detail",
            Tone::Hint,
        ),
        (
            StreetsEnd::Failed(StreetsFault::Network),
            "the streets could not be fetched; check the phone's connection and try again",
            Tone::Warning,
        ),
        (
            StreetsEnd::Failed(StreetsFault::Storage),
            "the streets could not be saved on the phone; free some space and try again",
            Tone::Fault,
        ),
    ];

    for (end, text, tone) in ends {
        let order = keep_streets(&app, &feed, KeepRadius::Small).await;
        send(&app, MapIntent::StreetsEnded { id: order.id, end });
        let model = streets(&app, |model| model.order.is_none()).await;

        assert_eq!(model.told, Some(TextLine::new(text, tone)), "{end:?}");
        assert_eq!(model.progress, None, "{end:?}");
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_words_tiles_last_reported_when_capped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let order = keep_streets(&app, &feed, KeepRadius::Small).await;

    send(&app, MapIntent::StreetsProgress { id: order.id, tiles: 1_200, bytes: 18_300_000 });
    send(&app, MapIntent::StreetsProgress { id: order.id, tiles: 1_900, bytes: 49_800_000 });
    send(&app, MapIntent::StreetsEnded { id: order.id, end: StreetsEnd::Capped });
    let model = streets(&app, |model| model.order.is_none()).await;

    let text = "stopped at 50 MB with 1,900 of 2,475 street tiles saved; part of the area may show \
                less detail";
    assert_eq!(model.told, Some(TextLine::new(text, Tone::Hint)));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_model_words_total_and_rows_newest_first_when_areas_are_held() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let before = app.model().value.map.streets;
    assert_eq!((before.total, before.areas, before.next), (None, Vec::new(), None));

    // Sent oldest first: the rows come newest first. Area 3 lies at the phone, the others far.
    let here = (STREETS_AT.lat, STREETS_AT.lon);
    let held = vec![
        area(1, (10.0, 20.0), 12 * 24, 1_200),
        area(2, (0.0, 0.0), 5, 2_475),
        area(3, here, 3 * 24, 2_475),
    ];
    send(&app, MapIntent::StreetsHeld(held.clone()));
    let unplaced = streets(&app, |model| model.total.is_some()).await;
    // The model is rebuilt as an intent is taken: the report again reads the fix.
    push(&feed, STREETS_AT);
    send(&app, MapIntent::StreetsHeld(held));
    let metric = streets(&app, |model| model.next.is_some()).await;
    let units = Units { distance: Distance::Feet, ..Units::default() };
    app.send(Intent::Settings(SettingsIntent::SetUnits(units))).expect("the app takes it");
    let imperial = streets(&app, |model| model.radii[0].label == "50 mi").await;
    send(&app, MapIntent::StreetsHeld(Vec::new()));
    let none = streets(&app, |model| model.total.is_none()).await;

    let line = |text: &str| TextLine::new(text, Tone::Hint);
    assert_eq!(unplaced.total, Some(line("3 of 5 offline areas saved, 93.6 MB")));
    let ids: Vec<u64> = metric.areas.iter().map(|area| area.id).collect();
    assert_eq!(ids, [2, 3, 1], "newest first");
    let rows = |model: &StreetsKeepModel| -> Vec<String> {
        model.areas.iter().map(|area| area.line.text.clone()).collect()
    };
    // With no position, a row says no place.
    assert_eq!(
        rows(&unplaced),
        [
            "saved 5 hours ago, 80 km, 2,475 tiles to zoom 13, 31.2 MB",
            "saved 3 days ago, 80 km, 2,475 tiles to zoom 13, 31.2 MB",
            "saved 12 days ago, 80 km, 1,200 of 2,475 tiles to zoom 13, 31.2 MB",
        ]
    );
    let away = |(lat, lon): (f64, f64), per: f64| {
        let meters = wartui_app::openfreemap::distance_m(here.0, here.1, lat, lon);
        wartui_mobile::wording::thousands((meters / per).round() as u64)
    };
    assert_eq!(
        rows(&metric),
        [
            format!(
                "saved 5 hours ago, 80 km, 2,475 tiles to zoom 13, 31.2 MB, {} km away",
                away((0.0, 0.0), 1_000.0)
            ),
            "saved 3 days ago, 80 km, 2,475 tiles to zoom 13, 31.2 MB, here".to_owned(),
            format!(
                "saved 12 days ago, 80 km, 1,200 of 2,475 tiles to zoom 13, 31.2 MB, {} km away",
                away((10.0, 20.0), 1_000.0)
            ),
        ]
    );
    let miles = rows(&imperial);
    assert_eq!(miles[1], "saved 3 days ago, 50 mi, 2,475 tiles to zoom 13, 31.2 MB, here");
    let far = format!(", {} mi away", away((10.0, 20.0), 1_609.344));
    assert!(miles[2].ends_with(&far), "{miles:?}");
    assert_eq!((none.total, none.areas), (None, Vec::new()));
    app.shutdown().await;
}

/// Five areas far from [`STREETS_AT`] and from each other, area 4 kept longest ago.
fn five_far() -> Vec<StreetsHeld> {
    (1..=5_u32)
        .map(|id| {
            let hours = if id == 4 { 20 * 24 } else { i64::from(id) * 24 };
            area(u64::from(id), (-10.0 * f64::from(id), 20.0), hours, 2_475)
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn streets_model_says_what_keep_does_when_it_adds_replaces_or_has_no_position() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    send(&app, MapIntent::StreetsHeld(vec![holding(2_475)]));
    let unplaced = streets(&app, |model| model.total.is_some()).await;
    // The model is rebuilt as an intent is taken: the report again reads the fix.
    push(&feed, STREETS_AT);
    send(&app, MapIntent::StreetsHeld(vec![holding(2_475)]));
    let adds = streets(&app, |model| model.next.is_some()).await;
    let near = area(7, (STREETS_AT.lat + 0.1, STREETS_AT.lon), 3 * 24, 2_475);
    send(&app, MapIntent::StreetsHeld(vec![holding(2_475), near]));
    let replaces = streets(&app, |model| model.areas.len() == 2).await;
    send(&app, MapIntent::StreetsHeld(five_far()));
    let oldest = streets(&app, |model| model.areas.len() == 5).await;
    send(&app, MapIntent::Streets(false));
    let off = streets(&app, |model| model.next.is_none()).await;

    let next = |model: StreetsKeepModel| model.next.map(|line| line.text);
    assert_eq!(next(unplaced), None, "no position");
    assert_eq!(next(adds).as_deref(), Some("saving here adds an area"));
    assert_eq!(next(replaces).as_deref(), Some("saving here replaces the area saved 3 days ago"));
    assert_eq!(
        next(oldest).as_deref(),
        Some("5 areas saved; saving here replaces the oldest, saved 20 days ago")
    );
    assert_eq!(next(off), None, "the streets off");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_orders_area_to_replace_when_it_adds_or_replaces() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let near = area(7, (STREETS_AT.lat + 0.1, STREETS_AT.lon), 3 * 24, 2_475);
    let cases = [
        (Vec::new(), None),
        (vec![holding(2_475)], None),
        (vec![holding(2_475), near], Some(7)),
        (five_far(), Some(4)),
    ];

    for (held, replaces) in cases {
        send(&app, MapIntent::StreetsHeld(held));
        let before = unix_now();
        let order = keep_streets(&app, &feed, KeepRadius::Small).await;
        send(&app, MapIntent::CancelKeepStreets);
        streets(&app, |model| model.order.is_none()).await;

        assert_eq!(order.replaces, replaces);
        assert_eq!((order.lat, order.lon, order.meters), (37.0, 0.0, 80_000.0));
        assert!((before..=unix_now()).contains(&order.kept_unix), "{}", order.kept_unix);
    }
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_takes_no_report_from_replaced_area_when_order_id_is_stale() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    send(&app, MapIntent::StreetsHeld(five_far()));
    let first = keep_streets(&app, &feed, KeepRadius::Small).await;
    send(&app, MapIntent::CancelKeepStreets);
    streets(&app, |model| model.order.is_none()).await;
    let second = keep_streets(&app, &feed, KeepRadius::Small).await;

    // The first keep's end, late, changes nothing of the second's.
    send(&app, MapIntent::StreetsEnded { id: first.id, end: StreetsEnd::Kept });
    let model = settled(&app, holding(2_475)).await;
    assert_eq!(model.order, Some(second));
    app.shutdown().await;
}

#[test]
fn streets_debug_prints_no_coordinate_when_area_or_order_is_formatted() {
    let held = StreetsHeld {
        lat: 10.123_45,
        lon: 20.678_91,
        meters: 80_467.0,
        // Fixed, since the wall clock's digits can hold the radius's.
        kept_unix: 1_000_000,
        ..holding(2_475)
    };
    let shown = format!("{held:?}");
    let order = StreetsOrder {
        id: 3,
        lat: 10.123_45,
        lon: 20.678_91,
        meters: 80_467.0,
        kept_unix: 1_000_000,
        replaces: Some(4),
        south: 9.4,
        west: 19.9,
        north: 10.8,
        east: 21.4,
        min_zoom: 0,
        top_zoom: 13,
        tiles: 2_475,
        max_bytes: 50_000_000,
        parallel: 4,
    };
    let ordered = format!("{order:?}");

    for text in [&shown, &ordered] {
        for part in ["10.1", "20.6", "80467", "9.4", "19.9", "10.8", "21.4", "lat", "lon"] {
            assert!(!text.contains(part), "{part}: {text}");
        }
    }
    assert!(shown.contains("id: 1") && shown.contains("tiles: 2475"), "{shown}");
    assert!(ordered.contains("replaces: Some(4)"), "{ordered}");
}

#[tokio::test(start_paused = true)]
async fn streets_model_words_estimate_when_position_known_in_both_units() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let later = "the size shows once the phone has a position";
    let before = app.model().value.map.streets;
    let estimates: Vec<&str> = before.radii.iter().map(|choice| choice.estimate.as_str()).collect();
    assert_eq!(estimates, [later, later, later]);

    push(&feed, STREETS_AT);
    let metric = until(&app, |model| model.map.here.is_some()).await.value.map.streets;
    let units = Units { distance: Distance::Feet, ..Units::default() };
    app.send(Intent::Settings(SettingsIntent::SetUnits(units))).expect("the app takes it");
    let imperial = streets(&app, |model| model.radii[0].label == "50 mi").await;

    let worded = |model: &StreetsKeepModel| -> Vec<(KeepRadius, String, String)> {
        let radii = model.radii.iter();
        radii.map(|choice| (choice.radius, choice.label.clone(), choice.estimate.clone())).collect()
    };
    let row = |radius, label: &str, estimate: &str| (radius, label.to_owned(), estimate.to_owned());
    assert_eq!(
        worded(&metric),
        [
            row(KeepRadius::Small, "80 km", "to zoom 13, 2,475 tiles, up to 50 MB"),
            row(KeepRadius::Medium, "160 km", "to zoom 12, 2,447 tiles, up to 50 MB"),
            row(KeepRadius::Large, "400 km", "to zoom 10, 985 tiles, up to 50 MB"),
        ]
    );
    assert_eq!(
        worded(&imperial),
        [
            row(KeepRadius::Small, "50 mi", "to zoom 13, 2,517 tiles, up to 50 MB"),
            row(KeepRadius::Medium, "100 mi", "to zoom 12, 2,447 tiles, up to 50 MB"),
            row(KeepRadius::Large, "250 mi", "to zoom 10, 985 tiles, up to 50 MB"),
        ]
    );
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_wants_location_when_streets_keep_is_shown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start(deps(dir.path(), Some(FixFeed::new(DEFAULT_MAX_AGE))));
    assert!(!app.model().value.wants.location, "no device, and the map hidden");

    send(&app, MapIntent::StreetsKeepShown(true));
    let shown = until(&app, |model| model.wants.location).await.value;
    send(&app, MapIntent::StreetsKeepShown(false));
    let hidden = until(&app, |model| !model.wants.location).await.value;

    assert_eq!(shown.stage, Stage::NoBridge);
    assert_eq!(hidden.stage, Stage::NoBridge);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_wants_location_while_streets_keep_waits_for_position() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    assert!(!app.model().value.wants.location, "the map hidden, and the keep too");

    send(&app, MapIntent::KeepStreets(KeepRadius::Small));
    let waiting =
        until(&app, |model| model.wants.location && model.map.streets.progress.is_some()).await;
    send(&app, MapIntent::CancelKeepStreets);
    let canceled = until(&app, |model| !model.wants.location).await.value;

    assert_eq!(waiting.value.map.streets.order, None);
    assert_eq!(
        canceled.map.streets.told,
        Some(TextLine::new("the street download was canceled", Tone::Hint))
    );
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn streets_keep_debug_prints_no_coordinate_when_formatted() {
    let dir = tempfile::tempdir().expect("temp dir");
    let feed = FixFeed::new(DEFAULT_MAX_AGE);
    let app = streets_app(dir.path(), &feed);
    let center = TrailPoint { lat: 37.012_345, lon: 0.067_891 };
    push(&feed, center);
    let intent = Intent::Map(MapIntent::KeepStreets(KeepRadius::Small));
    app.send(intent.clone()).expect("the app takes it");
    let model = streets(&app, |model| model.order.is_some()).await;
    let order = model.order.clone().expect("an order");

    let shown = format!("{intent:?} {model:?} {order:?}");

    let edges = [order.south, order.west, order.north, order.east].map(|edge| edge.to_string());
    for secret in ["37.012345", "0.067891"].iter().copied().chain(edges.iter().map(String::as_str))
    {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
    app.shutdown().await;
}
