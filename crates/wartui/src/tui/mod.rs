//! The fleet view.
//!
//! See the operator's manual (`crates/wartui/README.md`) for a usage guide.
//!
//! Each frame is drawn from a [`View`] of the latest [`Snapshot`], published four times a
//! second. Drawing per observation would back-pressure the link, since a busy fleet sends tens
//! of rows a second. The view holds every decision the fleet view draws, so a phone shows a
//! capture by the same rules; what is left here is the terminal's own: words, colors, widths and
//! layout.
//!
//! A capture that ends itself keeps the view up, under a box that says why (`stopped.rs`).
//!
//! One terminal session covers the scan pop-up (`pick.rs`) and the capture after it, so the
//! screen does not flicker back to the shell between them. A start refused after the pick
//! restores the terminal first, so its error prints on a readable screen.

mod blocks;
mod chart;
mod counts;
mod footer;
mod format;
mod gps;
mod header;
mod input;
mod pick;
mod settings;
mod stopped;
mod ui;
mod upload;

#[cfg(test)]
mod fixtures;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use ratatui::backend::Backend;
use ratatui::crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use ratatui::crossterm::execute;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::Line;
use ratatui::widgets::Block;
use ratatui::{DefaultTerminal, Frame, Terminal};
use tokio::sync::{mpsc, watch};
use wartui_app::session::{Controls, Panicked, Session};
use wartui_app::settings::Settings;
use wartui_app::upload::CANCEL_WAIT;
use wartui_app::view::View;
use wartui_core::engine::{EngineConfig, Snapshot};
use wartui_core::runtime::TICK;
use wartui_desktop::Terminate;

use blocks::draw_blocks;
use chart::draw_chart;
use footer::{draw_footer, fault_lines, fault_texts};
use gps::draw_gps_modal;
use header::draw_header;
use input::{Input, is_ctrl_c, quits, spawn_input};
use pick::Picked;
use settings::draw_settings_modal;
pub use stopped::End;
use stopped::{Stop, Stopped, draw_stopped};
use ui::Ui;
pub use upload::UploadTarget;
use upload::draw_confirm_modal;

/// How a run's view ended.
pub enum Ran {
    /// The operator quit at the scan pop-up, so no capture started.
    NotStarted,
    /// The capture ran: how the view went, and how the capture ended.
    Captured(Result<()>, Result<End, Panicked>),
}

/// Start a capture in the scan type `scan` names, or ask for one first with the scan pop-up over
/// the view an engine built from `behind` draws, over `settings`. `start` opens the link and starts
/// the session in the type picked. Then run the view over that session until the operator quits or
/// the capture ends, uploading with `u` to `upload`, and stop the session.
///
/// The ways out of a capture are a keypress, ctrl-c, or the engine ending on its own. The session
/// is stopped on every one, a view that failed included: that is what commits the last batch and
/// writes the capture's end time. It is stopped once the terminal is restored, so anything the
/// capture logs on the way out lands on a readable screen. A capture that ended itself is the
/// exception: the box that says so stops it, and stays up until the operator leaves.
///
/// # Errors
/// When the terminal cannot be prepared for the pop-up, or `start` fails. The terminal is
/// restored by then.
pub async fn run(
    scan: Option<bool>,
    behind: EngineConfig,
    settings: &Settings,
    upload: UploadTarget,
    start: impl FnOnce(bool) -> Result<Session>,
) -> Result<Ran> {
    let (session, screen) = match scan {
        Some(bluetooth) => (start(bluetooth)?, None),
        None => {
            let mut screen = Screen::open()?;
            let Screen { terminal, inputs, terminate, .. } = &mut screen;
            let picked = pick::pick(terminal, inputs, terminate, behind, settings).await;
            let started = match picked {
                Ok(Picked::Scan(bluetooth)) => start(bluetooth).map(Some),
                Ok(Picked::Quit) => Ok(None),
                Err(error) => Err(error),
            };
            match started {
                Ok(Some(session)) => {
                    // Keys pressed after the pick, a repeated `Enter` or one typed while the
                    // link opened, were meant for the pop-up. Left queued, an `Enter` would answer
                    // the waiting-for-GPS pop-up and start the scan without a fix.
                    screen.discard_keys();
                    (session, Some(screen))
                }
                Ok(None) => {
                    screen.close();
                    return Ok(Ran::NotStarted);
                }
                Err(error) => {
                    screen.close();
                    return Err(error);
                }
            }
        }
    };
    let (snapshots, controls) = (session.snapshots(), session.controls());
    let mut stop = Stop::of(session);
    let outcome = on_terminal(screen, snapshots, controls, upload, &mut stop).await;
    Ok(Ran::Captured(outcome, stop.end().await))
}

/// This process's terminal, prepared for the view, the keyboard thread that reads it, and the
/// stop signals both the scan pop-up and the view answer.
struct Screen {
    terminal: DefaultTerminal,
    inputs: mpsc::Receiver<Input>,
    /// Cleared to stop the keyboard thread.
    running: Arc<AtomicBool>,
    /// Built once for the pop-up and the view after it, so a signal sent while the capture starts
    /// between them is still heard. See `wartui_desktop::Terminate`.
    terminate: Terminate,
}

impl Screen {
    /// Prepare the terminal and start the keyboard thread. A thread that cannot start restores the
    /// terminal before the error is returned.
    fn open() -> Result<Self> {
        let terminal = ratatui::try_init().context("preparing the terminal")?;
        // A paste arrives as one event rather than as keystrokes, so a pasted newline
        // cannot press `Enter`. A terminal that refuses it still types the paste in.
        let _ = execute!(std::io::stdout(), EnableBracketedPaste);
        // ratatui's panic hook restores raw mode and the alternate screen, but not this.
        // Left on, the operator's shell would wrap every paste in escape codes.
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = execute!(std::io::stdout(), DisableBracketedPaste);
            previous(info);
        }));
        match spawn_input() {
            Ok((inputs, running)) => {
                Ok(Self { terminal, inputs, running, terminate: Terminate::new() })
            }
            Err(error) => {
                restore();
                Err(error)
            }
        }
    }

    /// Drop every key and paste the keyboard thread has queued so far.
    fn discard_keys(&mut self) {
        discard(&mut self.inputs);
    }

    /// Stop the keyboard thread and restore the terminal.
    fn close(self) {
        self.running.store(false, Ordering::Relaxed);
        restore();
    }
}

/// Drop everything queued in `inputs`, leaving it open for what comes next.
fn discard(inputs: &mut mpsc::Receiver<Input>) {
    while inputs.try_recv().is_ok() {}
}

/// Give the terminal back as the view found it.
fn restore() {
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
}

/// Run the view on `screen`, or on this process's terminal prepared now, and restore it.
async fn on_terminal(
    screen: Option<Screen>,
    mut snapshot: watch::Receiver<Arc<Snapshot>>,
    controls: Controls,
    upload: UploadTarget,
    stop: &mut Stop,
) -> Result<()> {
    let mut screen = match screen {
        Some(screen) => screen,
        None => Screen::open()?,
    };
    let mut ui = Ui::new(controls).uploading_to(upload);
    let Screen { terminal, inputs, terminate, .. } = &mut screen;
    let outcome = view(terminal, inputs, terminate, &mut snapshot, &mut ui, stop).await;
    screen.close();
    outcome
}

/// Draw `snapshot` and take `inputs` until something ends the view. Stops the session through
/// `stop` only for a capture that ended itself.
async fn view<B>(
    terminal: &mut Terminal<B>,
    inputs: &mut mpsc::Receiver<Input>,
    terminate: &mut Terminate,
    snapshot: &mut watch::Receiver<Arc<Snapshot>>,
    ui: &mut Ui,
    stop: &mut Stop,
) -> Result<()>
where
    B: Backend<Error: std::error::Error + Send + Sync + 'static>,
{
    // With the capture ended, what draws the upload's progress behind the box.
    let mut redraw = tokio::time::interval(TICK);
    redraw.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let outcome = loop {
        let current = snapshot.borrow_and_update().clone();
        ui.clamp(current.nodes.len());
        ui.poll_upload(&current);
        ui.poll_power(&current);
        ui.poll_sd(&current);
        if let Err(e) = terminal.draw(|frame| draw(frame, &current, ui)) {
            break Err(e).context("drawing the screen");
        }

        tokio::select! {
            input = inputs.recv() => match input {
                // ctrl-c always quits, modal or not.
                Some(Input::Key(key)) if is_ctrl_c(key) => break Ok(()),
                // The upload's confirm opens over everything, settings and the box on a capture
                // that ended itself included, so it answers first.
                Some(Input::Key(key)) if ui.upload().confirming() => ui.on_confirm_key(key, &current),
                // Over everything else, and only leaving answers it: a key pressed as it appears
                // was meant for what it covers.
                Some(Input::Key(key)) if ui.stopped().is_some() => {
                    if quits(key) {
                        break Ok(());
                    }
                }
                Some(Input::Paste(_)) if ui.stopped().is_some() => {}
                // Opened only from the fleet view, so nothing else is open under it.
                Some(Input::Key(key)) if ui.power_confirming() => {
                    ui.on_power_key(key, &current);
                }
                // Opened over the settings modal, which keys reach again once it closes.
                Some(Input::Key(key)) if ui.sd_confirming() => ui.on_sd_key(key, &current),
                // Ahead of `quits()`, so `q` closes the modal rather than the view. Also ahead of
                // the waiting-for-GPS pop-up it may be opened over, which keys reach again once
                // it closes.
                Some(Input::Key(key)) if ui.gps_open() => ui.on_gps_key(key),
                // An open modal gets the key ahead of `quits()`, so `esc` and `q`
                // close the modal, not the view.
                Some(Input::Key(key)) if ui.modal().is_some() => {
                    ui.on_modal_key(key, &current);
                }
                // The waiting-for-GPS pop-up has nothing to back out to, so `q` and `esc` fall
                // through to `quits()` and quit, as in the fleet view.
                Some(Input::Key(key)) if current.awaiting_fix && !quits(key) => {
                    ui.on_fix_wait_key(key, &current);
                }
                Some(Input::Key(key)) if quits(key) => break Ok(()),
                Some(Input::Key(key)) => ui.on_key(key, &current),
                Some(Input::Paste(text)) => ui.on_modal_paste(&text),
                // The input thread died. Carrying on would leave a view nobody can
                // quit.
                None => break Ok(()),
            },
            changed = snapshot.changed(), if ui.stopped().is_none() => {
                if changed.is_err() {
                    // The engine stopped. Its last snapshot says why when it stopped itself, and
                    // otherwise the link closed.
                    let reason = snapshot.borrow().stopping;
                    match reason {
                        Some(reason) => ui.capture_stopped(reason),
                        None => break Ok(()),
                    }
                }
            }
            // Under the upload's confirm too, so the capture is saved meanwhile.
            end = stop.wait(), if ui.stopped().is_some_and(Stopped::saving) => match end {
                Ok(end) => {
                    if let Some(stopped) = ui.stopped_mut() {
                        stopped.saved(&end.report);
                    }
                }
                // Nothing to say of it here: the caller reports it on a readable screen.
                Err(_) => break Ok(()),
            },
            _ = redraw.tick(), if ui.stopped().is_some() => {}
            // The same exit as `q`. The terminal is restored, and the caller stops the
            // session, which commits the last batch. See `wartui_desktop::Terminate`.
            () = terminate.recv() => break Ok(()),
        }
    };
    // Every way out lets a prepare delete what it built (`upload`'s `//!`).
    if let Some(canceled) = ui.cancel_upload_prepare() {
        let current = snapshot.borrow().clone();
        let _ = terminal.draw(|frame| draw(frame, &current, ui));
        // On the blocking pool, so the wait holds no worker.
        let _ = tokio::task::spawn_blocking(move || canceled.wait(CANCEL_WAIT)).await;
    }
    outcome
}

fn draw(frame: &mut Frame<'_>, snapshot: &Snapshot, ui: &mut Ui) {
    let view = View::of(snapshot, ui.link());
    // Faults get their own lines, and only when there are any, so the counters
    // cannot push them off screen.
    let faults = fault_lines(&fault_texts(&view), frame.area().width);
    let notes = u16::try_from(view.notes.len()).unwrap_or(u16::MAX);
    let upload = u16::try_from(ui.upload().status_lines().len()).unwrap_or(u16::MAX);
    let sources = u16::from(!view.sources.is_empty());
    let footer_height =
        1 + sources + notes + upload + u16::try_from(faults.len()).unwrap_or(u16::MAX);
    let area = frame.area();
    let body = Rect { height: area.height.saturating_sub(HEADER_H + footer_height), ..area };
    let wide = body.width >= WIDE_AT;
    let counts = counts::Counts::new(&view);
    let strip_min = strip_min(&counts, body.width, wide);
    let grid_height =
        blocks::wanted_height(&view, body.width, wide).min(body.height.saturating_sub(strip_min));
    let [header, strip, grid, footer] = Layout::vertical([
        Constraint::Length(HEADER_H),
        Constraint::Min(strip_min),
        Constraint::Length(grid_height),
        Constraint::Length(footer_height),
    ])
    .areas(area);

    draw_header(frame, header, &view);
    draw_strip(frame, strip, &view, &counts, wide);
    let (selected, scroll, cols) = ui.grid_mut();
    draw_blocks(frame, grid, &view, selected, scroll, cols, wide);
    draw_footer(frame, footer, &view, ui, &faults);

    let confirm = ui.upload().confirm_title().zip(ui.upload().confirm_lines());
    // In place of any other pop-up, whose keys it takes, and giving way to the upload's confirm,
    // which takes its own: left under, either would show around the other's edges.
    if let Some(stopped) = ui.stopped() {
        match confirm {
            Some((title, lines)) => draw_confirm_modal(frame, &title, &lines),
            None => draw_stopped(frame, stopped),
        }
        return;
    }
    if let Some(lines) = ui.fix_wait_lines(&view) {
        draw_confirm_modal(frame, " waiting for GPS ", &lines);
    }
    if let Some(modal) = ui.modal_mut() {
        draw_settings_modal(frame, modal, &view);
    }
    if ui.gps_open() {
        draw_gps_modal(frame, &view, wartui_app::view::receiver_rate(snapshot));
    }
    if let Some(lines) = ui.power_confirm_lines() {
        draw_confirm_modal(frame, " power-cycle ", &lines);
    }
    if let Some(lines) = ui.sd_confirm_lines() {
        draw_confirm_modal(frame, " format sd card ", &lines);
    }
    if let Some((title, lines)) = confirm {
        draw_confirm_modal(frame, &title, &lines);
    }
}

/// The header's rows.
const HEADER_H: u16 = 4;

/// The body width from which blocks carry labeled lines and the counts stack beside the chart.
const WIDE_AT: u16 = 100;

/// The strip's least height: its borders, then in the wide layout the rows of two stacked count
/// groups, which the chart uses on a run with one, or in the narrow one a counts band over three
/// bar rows and a label row. A narrow band that stacks the counts grows the strip by their height.
fn strip_min(counts: &counts::Counts, width: u16, wide: bool) -> u16 {
    if wide { 10 } else { 2 + counts.band_height(width.saturating_sub(2)).max(4) + 4 }
}

/// The strip under the header: the big unique counts, and the chart of Wi-Fi sightings per
/// channel of the device's pool, under a title of every sighting this capture holds.
fn draw_strip(frame: &mut Frame<'_>, area: Rect, view: &View, counts: &counts::Counts, wide: bool) {
    let title = format!(" {} sightings ", crate::text::thousands(view.totals.sightings));
    let right = " wifi sightings per channel ";
    let title_w = title.chars().count();
    let mut block = Block::bordered().title(title);
    if usize::from(area.width) >= title_w + right.chars().count() + 4 {
        block = block.title_top(Line::from(right).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if wide {
        let [left, chart] =
            Layout::horizontal([Constraint::Length(counts.wide_width()), Constraint::Min(0)])
                .areas(inner);
        counts.draw(frame, left, true);
        draw_chart(frame, chart, &view.chart);
    } else {
        let band = counts.band_height(inner.width);
        let [top, chart] =
            Layout::vertical([Constraint::Length(band), Constraint::Min(0)]).areas(inner);
        counts.draw(frame, top, false);
        draw_chart(frame, chart, &view.chart);
    }
}

/// A `width` by `height` box centered in `area`, clipped to it when too big.
fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use tokio::time::timeout;
    use wartui_app::disk::testing::FakeDisk;
    use wartui_app::session::SessionConfig;
    use wartui_app::settings::{Config, Settings};
    use wartui_app::upload::Endpoints;
    use wartui_bridge::remember::BridgeMemory;
    use wartui_bridge::sim::{SimConfig, SimTransport};
    use wartui_bridge::{LinkHandle, link_pair};
    use wartui_core::engine::StopReason;
    use wartui_core::position::{DEFAULT_MAX_AGE, PositionChain, Tier};
    use wartui_core::space::WARN;
    use wartui_core::store::{StoreConfig, StoreReport, UploadSite, last_upload, open_readonly};
    use wartui_proto::plan::ChannelPool;

    use super::*;
    use crate::tui::fixtures::*;

    #[test]
    fn tui_discards_keys_queued_at_pick_when_capture_starts() {
        // A second `Enter` at the scan pop-up would otherwise answer the waiting-for-GPS pop-up.
        let (tx, mut rx) = mpsc::channel(4);
        let enter = || Input::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        tx.try_send(enter()).expect("room");
        tx.try_send(Input::Paste("x".to_owned())).expect("room");
        discard(&mut rx);
        assert!(rx.try_recv().is_err(), "nothing left queued");
        tx.try_send(enter()).expect("still open");
        assert!(matches!(rx.try_recv(), Ok(Input::Key(_))), "a later key still arrives");
    }

    const LOW: StopReason = StopReason::LowSpace { free: 254 << 20 };

    /// A view whose capture ended itself, its session still stopping.
    fn saving_box() -> Ui {
        let db = PathBuf::from("wartui-2026-12-14-09-30-00.db");
        let mut ui = idle().uploading_to(UploadTarget { db, ..UploadTarget::default() });
        ui.capture_stopped(LOW);
        ui
    }

    /// The same once it is saved, with rows lost, which is the tallest the box gets.
    fn saved_box() -> Ui {
        let mut ui = saving_box();
        let report = StoreReport { written: 48_211, failed: 1_204, ..StoreReport::default() };
        ui.stopped_mut().expect("the box").saved(&report);
        ui
    }

    /// `ui` over `snapshot` on a screen of `width` by `height`.
    fn drawn(snapshot: &Snapshot, ui: &mut Ui, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
        terminal.draw(|frame| draw(frame, snapshot, ui)).expect("drawing");
        terminal.backend().to_string()
    }

    #[test]
    fn view_shows_whole_box_at_58_by_26_when_capture_stopped_itself() {
        let saving = drawn(&busy(), &mut saving_box(), 58, 26);
        let name = "wartui-2026-12-14-09-30-00.db";
        let reason = "stopped: disk nearly full, 254 MB free";
        for text in [" capture stopped ", reason, "saving…", name, "q quit"] {
            assert!(saving.contains(text), "{text:?} in {saving}");
        }
        let saved = drawn(&busy(), &mut saved_box(), 58, 26);
        let rows = ["48,211 rows written", "1,204 rows not saved"];
        for text in [" capture stopped ", reason, rows[0], rows[1], name, "q quit"] {
            assert!(saved.contains(text), "{text:?} in {saved}");
        }
        assert!(!saved.contains("saving…"), "{saved}");
    }

    #[test]
    fn view_shows_box_in_place_of_other_pop_ups_when_capture_stopped_itself() {
        let mut ui = saved_box();
        ui.open_gps();
        let rendered = drawn(&awaiting_fix(), &mut ui, 120, 30);
        assert!(rendered.contains(" capture stopped "), "{rendered}");
        assert!(!rendered.contains("esc close"), "the GPS modal: {rendered}");
        assert!(!rendered.contains("waiting for GPS"), "the fix wait: {rendered}");
        assert!(rendered.contains("unique APs"), "the view behind it: {rendered}");
    }

    /// A session into `db` over `link`, on `disk`, that places no row.
    fn session(db: &Path, link: LinkHandle, disk: &FakeDisk) -> Session {
        session_with(db, link, disk, Vec::new(), Settings::default())
    }

    /// A session into `db` over `link`, on `disk`, placing its rows by `tiers`. It passes for a
    /// drive, so its capture can be uploaded, to a test's own listener.
    fn session_with(
        db: &Path,
        link: LinkHandle,
        disk: &FakeDisk,
        tiers: Vec<Tier>,
        settings: Settings,
    ) -> Session {
        let config = SessionConfig {
            // Short batches, which go by real time, so a test's rows are soon in the file.
            store: StoreConfig {
                batch_interval: Duration::from_millis(20),
                ..StoreConfig::new(db)
            },
            space: Box::new(disk.clone()),
            notes: None,
            test_data: false,
            link: None,
            position: PositionChain::new(tiers, DEFAULT_MAX_AGE),
            bluetooth: false,
            wait_for_fix: false,
            record_raw: false,
            recover_deaf: false,
            excluded_ssids: Vec::new(),
            gps_rate_hz: wartui_core::ubx::DEFAULT_RATE_HZ,
            gps_aid_dir: None,
            clock_trusted: false,
            build: None,
            sources: Vec::new(),
            bluetooth_source: None,
        };
        Session::start(config, link, None, None, settings).expect("starting")
    }

    /// The view over a session, on a test's terminal and keyboard, as [`run`] sets it up. Each
    /// [`Self::show`] picks the view up where the last left it.
    struct Viewing {
        terminal: Terminal<TestBackend>,
        keys: mpsc::Sender<Input>,
        inputs: mpsc::Receiver<Input>,
        terminate: Terminate,
        snapshot: watch::Receiver<Arc<Snapshot>>,
        ui: Ui,
        stop: Stop,
    }

    impl Viewing {
        fn of(session: Session, db: &Path) -> Self {
            Self::uploading(session, UploadTarget { db: db.to_owned(), ..UploadTarget::default() })
        }

        fn uploading(session: Session, target: UploadTarget) -> Self {
            let (keys, inputs) = mpsc::channel(4);
            Self {
                terminal: Terminal::new(TestBackend::new(58, 26)).expect("test backend"),
                keys,
                inputs,
                terminate: Terminate::new(),
                snapshot: session.snapshots(),
                ui: Ui::new(session.controls()).uploading_to(target),
                stop: Stop::of(session),
            }
        }

        /// Press `code`.
        async fn press(&self, code: KeyCode) {
            let key = KeyEvent::new(code, KeyModifiers::NONE);
            self.keys.send(Input::Key(key)).await.expect("the view reads keys");
        }

        /// Run the view, staying up, until `done` holds of it. The upload's threads take real time,
        /// which the paused clock does not wait for.
        async fn shows(&mut self, done: impl Fn(&Ui) -> bool) {
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            while !done(&self.ui) {
                assert!(std::time::Instant::now() < deadline, "timed out: {:?}", self.ui.upload());
                assert!(!self.leaves().await, "the view stays up");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// What the last frame drew.
        fn screen(&self) -> String {
            self.terminal.backend().to_string()
        }

        /// Whether the view left within half a simulated minute.
        async fn leaves(&mut self) -> bool {
            let Self { terminal, inputs, terminate, snapshot, ui, stop, .. } = self;
            let shown = super::view(terminal, inputs, terminate, snapshot, ui, stop);
            match timeout(Duration::from_secs(30), shown).await {
                Ok(outcome) => outcome.map(|()| true).expect("the view did not fail"),
                Err(_) => false,
            }
        }
    }

    fn fleet() -> LinkHandle {
        SimTransport::new(SimConfig { node_count: 2, speed: 60.0, ..SimConfig::default() })
            .start()
            .expect("starting the simulator")
    }

    #[tokio::test(start_paused = true)]
    async fn view_holds_box_until_quit_when_capture_stops_itself() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = dir.path().join("wartui.db");
        let disk = FakeDisk::with(WARN);
        let mut viewing = Viewing::of(session(&db, fleet(), &disk), &db);
        viewing.ui.open_gps();
        assert!(!viewing.leaves().await, "a capture with room runs on");
        disk.set(254 << 20);
        assert!(!viewing.leaves().await, "the box holds the view");
        let rendered = viewing.terminal.backend().to_string();
        assert!(rendered.contains("stopped: disk nearly full, 254 MB free"), "{rendered}");
        assert!(rendered.contains("rows written"), "saved while it is up: {rendered}");

        // Meant for what the box covers, the GPS modal's own close among them.
        for code in [KeyCode::Char('x'), KeyCode::Enter, KeyCode::Char('g')] {
            viewing.press(code).await;
        }
        assert!(!viewing.leaves().await, "no other key dismisses it");
        viewing.press(KeyCode::Char('q')).await;
        assert!(viewing.leaves().await);

        let end = viewing.stop.end().await.expect("no panic");
        assert_eq!(end.reason, Some(LOW));
        assert!(end.report.written > 0, "{:?}", end.report);
    }

    /// A view up over a capture of two nodes into `dir`, with placed rows in the file, whose `u`
    /// uploads to a WiGLE at `base`.
    async fn uploading_to(dir: &Path, disk: &FakeDisk, base: &str) -> Viewing {
        let db = dir.join("wartui.db");
        let mut saved = Config::default();
        saved.api_keys.wigle_name = "AIDexamplename".to_owned();
        saved.api_keys.wigle_token = "exampletoken789".to_owned();
        let settings = Settings::new(None, saved, BridgeMemory::default());
        let placed = vec![Tier::fixed(0.001, 0.001, None)];
        let session = session_with(&db, fleet(), disk, placed, settings);
        let endpoints = Endpoints { wdgwars: NOWHERE.to_owned(), wigle: base.to_owned() };
        let target = UploadTarget { db: db.clone(), endpoints, parts_dir: dir.to_owned() };
        let mut viewing = Viewing::uploading(session, target);
        // The store's batches go by real time, as the upload's threads do.
        let conn = open_readonly(&db).expect("opening the capture");
        let written = || -> i64 {
            conn.query_row("SELECT COUNT(*) FROM observation", [], |row| row.get(0)).expect("rows")
        };
        viewing.shows(|_| written() > 0).await;
        viewing
    }

    /// A local server no test reaches.
    const NOWHERE: &str = "http://127.0.0.1:9";

    /// What only the confirm draws, and what only the box does.
    const CONFIRM: &str = " upload to WiGLE ";
    const BOX: &str = " capture stopped ";

    /// The confirm over the box, then the box again once `code` cancels the upload, then `q` out.
    async fn confirm_gives_way_to_box(viewing: &mut Viewing, code: KeyCode) {
        assert!(viewing.ui.stopped().is_some(), "the capture ended itself");
        assert!(!viewing.leaves().await, "the confirm holds the view");
        let shown = viewing.screen();
        assert!(shown.contains(CONFIRM) && !shown.contains(BOX), "{shown}");
        assert!(!viewing.ui.stopped().is_some_and(Stopped::saving), "saved under the confirm");

        viewing.press(code).await;
        assert!(!viewing.leaves().await, "{code:?} answers the confirm, not the box");
        assert!(!viewing.ui.upload().confirming());
        let shown = viewing.screen();
        assert!(shown.contains(BOX) && !shown.contains(CONFIRM), "{shown}");

        viewing.press(KeyCode::Char('q')).await;
        assert!(viewing.leaves().await, "the box has the keys again");
    }

    #[tokio::test(start_paused = true)]
    async fn view_answers_confirm_before_box_when_it_opened_before_the_capture_stopped() {
        for code in [KeyCode::Char('n'), KeyCode::Esc, KeyCode::Char('q')] {
            let dir = tempfile::tempdir().expect("temp dir");
            let disk = FakeDisk::with(WARN);
            let mut viewing = uploading_to(dir.path(), &disk, NOWHERE).await;
            viewing.press(KeyCode::Char('u')).await;
            viewing.shows(|ui| ui.upload().confirming()).await;
            disk.set(254 << 20);
            viewing.shows(|ui| ui.stopped().is_some()).await;
            confirm_gives_way_to_box(&mut viewing, code).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn view_opens_confirm_over_box_when_prepare_ends_after_the_capture_stopped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let disk = FakeDisk::with(WARN);
        let mut viewing = uploading_to(dir.path(), &disk, NOWHERE).await;
        disk.set(254 << 20);
        viewing.shows(|ui| ui.stopped().is_some()).await;
        // Started by hand, since the box takes `u`: a prepare still running when it opened.
        let current = viewing.snapshot.borrow().clone();
        viewing.ui.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE), &current);
        viewing.shows(|ui| ui.upload().confirming()).await;
        confirm_gives_way_to_box(&mut viewing, KeyCode::Char('n')).await;
    }

    #[tokio::test(start_paused = true)]
    async fn view_sends_and_records_upload_when_confirmed_after_the_capture_stopped() {
        let (base, server) = wartui_app::upload::testing::serve_once(
            "200 OK",
            r#"{"success":true,"results":{"transids":[{"transId":"20261122-00017"}]}}"#,
        );
        let dir = tempfile::tempdir().expect("temp dir");
        let disk = FakeDisk::with(WARN);
        let mut viewing = uploading_to(dir.path(), &disk, &base).await;
        viewing.press(KeyCode::Char('u')).await;
        viewing.shows(|ui| ui.upload().confirming()).await;
        disk.set(254 << 20);
        viewing.shows(|ui| ui.stopped().is_some_and(|stopped| !stopped.saving())).await;

        viewing.press(KeyCode::Char('y')).await;
        let queued = "upload: WiGLE queued as 20261122-00017";
        viewing
            .shows(|ui| ui.upload().status_lines().iter().any(|line| line.starts_with(queued)))
            .await;
        assert!(!viewing.leaves().await);
        let shown = viewing.screen();
        assert!(shown.contains(BOX) && shown.contains(queued), "behind the box: {shown}");
        server.join().expect("one request");

        let conn = open_readonly(&dir.path().join("wartui.db")).expect("reopening");
        let recorded = last_upload(&conn, UploadSite::Wigle).expect("reading it");
        assert_eq!(recorded.expect("recorded").job, "20261122-00017");
        viewing.press(KeyCode::Char('q')).await;
        assert!(viewing.leaves().await);
    }

    #[tokio::test(start_paused = true)]
    async fn view_leaves_when_link_closes_under_capture() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = dir.path().join("wartui.db");
        let (link, plumbing) = link_pair();
        let mut viewing = Viewing::of(session(&db, link, &FakeDisk::with(WARN)), &db);
        drop(plumbing);
        assert!(viewing.leaves().await);
        assert!(viewing.ui.stopped().is_none());
        assert_eq!(viewing.stop.end().await.expect("no panic").reason, None);
    }

    #[tokio::test(start_paused = true)]
    async fn view_leaves_session_for_caller_to_stop_when_operator_quits() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = dir.path().join("wartui.db");
        let mut viewing = Viewing::of(session(&db, fleet(), &FakeDisk::with(WARN)), &db);
        viewing.press(KeyCode::Char('q')).await;
        assert!(viewing.leaves().await);
        assert!(viewing.snapshot.has_changed().is_ok(), "the capture is still running");
        let end = viewing.stop.end().await.expect("no panic");
        assert_eq!(end.reason, None);
        assert!(viewing.snapshot.has_changed().is_err(), "and stops once waited for");
    }

    /// Rendering must not panic at any size the terminal might be.
    ///
    /// A layout that divides by a zero-width area or indexes past a short one panics.
    /// That ends the capture inside the alternate screen, where the backtrace is
    /// unreadable.
    #[test]
    fn view_renders_without_panicking_when_given_various_terminal_sizes() {
        let mut gps = idle();
        gps.open_gps();
        let mut lossy = fleet_of(14);
        lossy.nodes[3].state.batches_lost = 2;
        for snapshot in [busy(), empty(), with_sky(40), fleet_of(14), lossy, awaiting_fix()] {
            for (width, height) in [
                (200, 50),
                (138, 38),
                (120, 30),
                (100, 20),
                (99, 20),
                (80, 24),
                (58, 26),
                (40, 10),
                (20, 5),
                (6, 3),
                (1, 1),
            ] {
                for ui in [&mut idle(), &mut gps, &mut saving_box(), &mut saved_box()] {
                    let mut terminal =
                        Terminal::new(TestBackend::new(width, height)).expect("test backend");
                    terminal.draw(|frame| draw(frame, &snapshot, ui)).expect("drawing");
                }
            }
        }
    }

    #[test]
    fn view_draws_fix_wait_pop_up_over_live_view_when_awaiting_fix() {
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &awaiting_fix(), &mut idle())).expect("drawing");
        let rendered = terminal.backend().to_string();

        assert!(rendered.contains(" waiting for GPS "), "{rendered}");
        assert!(rendered.contains("Waiting for a GPS fix before the scan starts."), "{rendered}");
        assert!(rendered.contains("gps: searching"), "{rendered}");
        assert!(rendered.contains("[ ] skip this wait at every launch"), "{rendered}");
        assert!(
            rendered.contains("space tick · enter scan without a fix · g gps · q quit"),
            "{rendered}"
        );
        assert!(rendered.contains("unique APs"), "the live view behind it: {rendered}");

        terminal.draw(|frame| draw(frame, &busy(), &mut idle())).expect("drawing");
        assert!(!terminal.backend().to_string().contains("waiting for GPS"), "gone with the wait");
    }

    #[test]
    fn view_draws_gps_modal_over_fix_wait_pop_up_when_both_are_open() {
        let mut ui = idle();
        ui.open_gps();
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &awaiting_fix(), &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();

        assert!(rendered.contains(" gps "), "{rendered}");
        assert!(rendered.contains("sentences"), "the modal's rows: {rendered}");
        assert!(rendered.contains("esc close"), "{rendered}");
        assert!(!rendered.contains("skip this wait"), "the pop-up is under it: {rendered}");
    }

    #[test]
    fn view_shows_counts_chart_and_blocks_when_terminal_is_wide() {
        let mut terminal = Terminal::new(TestBackend::new(120, 38)).expect("test backend");
        terminal.draw(|frame| draw(frame, &busy(), &mut idle())).expect("drawing");
        let rendered = terminal.backend().to_string();

        assert!(rendered.contains("unique APs"), "{rendered}");
        assert!(rendered.contains("unique BLE"), "{rendered}");
        assert!(rendered.contains("1 2 3 4 5 6 7 8 9 0 1 2 3"), "the channel labels: {rendered}");
        assert!(rendered.contains("wifi sightings per channel"), "{rendered}");
        assert!(rendered.contains(" N7 "), "the blocks: {rendered}");
        assert!(rendered.contains("no heartbeat"), "the one node nothing can be sent to yet");
    }

    #[test]
    fn view_charts_pool_channels_when_pool_is_us() {
        let snapshot = Snapshot { pool: Some(ChannelPool::Us), ..busy() };
        let mut terminal = Terminal::new(TestBackend::new(120, 38)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        let rendered = terminal.backend().to_string();

        assert!(rendered.contains("channels US"), "{rendered}");
        assert!(!rendered.contains("1 2 3 4 5 6 7 8 9 0 1 2 3"), "no 12 or 13: {rendered}");
        assert!(rendered.contains("1 2 3 4 5 6 7 8 9 0 1  6 0 4 8"), "1-11 then 36: {rendered}");
    }

    #[test]
    fn view_shows_big_counts_chart_and_two_blocks_per_row_when_terminal_is_58_by_26() {
        let mut snapshot = fleet_of(6);
        snapshot.unique_wifi_aps = 95;
        snapshot.unique_ble_aps = 20;
        let mut terminal = Terminal::new(TestBackend::new(58, 26)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut idle())).expect("drawing");
        let rendered = terminal.backend().to_string();

        let counts = rendered.lines().find(|l| l.contains("unique APs")).expect("the counts");
        assert!(counts.contains("unique BLE"), "side by side: {rendered}");
        assert!(rendered.lines().any(|l| l.contains(" 36 ")), "a band label: {rendered}");
        let blocks = rendered.lines().find(|l| l.contains(" N1 ")).expect("the first row");
        assert!(blocks.contains(" N2 "), "two blocks a row: {rendered}");
        assert!(!rendered.contains(" N5 "), "the third row is below the fold: {rendered}");
        assert!(rendered.contains("N1 57:7E"), "the detail line: {rendered}");
    }
}
