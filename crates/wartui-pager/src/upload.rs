//! Uploading captures from the Pager: one capture, or every capture's new rows ("Upload all new").
//!
//! The batch is [`wartui_app::upload::batch`], whose `//!` holds its rules: one prepare at a time,
//! the generations, the ticketed confirm, cancel and stop. This wraps it for the Pager's loop. Each
//! job runs on a thread of its own, as the terminal view's `u` runs its upload
//! (`crates/wartui/src/tui/upload.rs`), so the loop keeps drawing, and reports over the loop's
//! unbounded channel, whose `send` needs no runtime. [`Upload::page`] words the batch's stage.
//!
//! **The parts go in the loot directory** ([`Request::parts_dir`]), on the eMMC beside the
//! captures, never in RAM: a capture's upload can pass 20 MB of CSV and is then split. Each site's
//! go in a directory of their own there, named for the capture, and are deleted with it once sent
//! or when the upload is dropped. Exit during a prepare cancels it and waits up to
//! [`CANCEL_WAIT`](wartui_app::upload::CANCEL_WAIT) for it to delete what it built. A stop signal,
//! a kill, or an exit mid-send leaves that directory in the loot, and the next launch removes it.
//!
//! **The sending and ended pages give each capture's date over its sites**, one capture's too: an
//! upload can run with its page closed and be seen again from another capture's screen.
//!
//! **A split upload's page gives a line per part attempted**, each naming its job or transaction,
//! then how many parts went, so the operator can look up every one.
//!
//! **A on the confirm sends; B there drops what was prepared.** B while sending only
//! leaves the page. A there asks, then stops the upload before its next capture ([`Upload::stop`]),
//! while some capture remains ([`PageStage::Sending`]'s `left`). The captures it left are named on
//! the ended page and its notice.
//!
//! **The app's end cuts a send off**, whatever part is in flight. The parts whose answer had come
//! are recorded in the capture, and a later upload starts after them. The one in flight is not
//! recorded, and the site may still queue it, so a later upload may send its rows again. Exit asks
//! first for that reason ([`UiState::exits`](crate::ui::UiState::exits)).
//!
//! **"Upload all new" asks once for every capture.** Captures of test data, which a `--sim` run
//! leaves in the loot, fold into one line rather than refuse the batch, a capture that cannot be
//! read is named, and a site's missing key, the same for every capture, is said once.

use std::path::{Path, PathBuf};

use tokio::sync::mpsc::UnboundedSender;
use wartui_app::settings::ApiKeys;
use wartui_app::upload::batch::{
    self, Batch, Ended, Found, PrepareJob, SendJob, SendState, SiteSending, Stage, all_new_summary,
};
pub use wartui_app::upload::batch::{Report, Reported};
use wartui_app::upload::{Endpoints, Prepare, Refusal, SiteRefusal};
use wartui_core::store::UploadSite;

use crate::ui::{Page, PageStage, Tone};
use crate::wording;

/// What to upload, and what with.
#[derive(Debug, Clone)]
pub struct Request {
    /// The captures, in the order they are sent. One unless `all_new`.
    pub captures: Vec<PathBuf>,
    /// The keys, read from the config file as the upload starts.
    pub keys: ApiKeys,
    /// The Wi-Fi SSIDs left out.
    pub excluded_ssids: Vec<String>,
    /// The config file the keys were read from, which the no-keys page names; `wartui.toml` when
    /// `None`.
    pub config: Option<PathBuf>,
    /// "Upload all new": every capture's new rows, under one confirm.
    pub all_new: bool,
    /// Where the parts are built: the loot directory.
    pub parts_dir: PathBuf,
}

/// The upload under way, or the last one's page.
pub struct Upload {
    batch: Batch,
    tx: UnboundedSender<Report>,
    /// The last upload's config file, which its no-keys page names.
    config: Option<PathBuf>,
}

impl std::fmt::Debug for Upload {
    // By hand: the batch's own prints no key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Upload").field("batch", &self.batch).finish_non_exhaustive()
    }
}

impl Upload {
    /// No upload yet. Sends go to `endpoints`; threads report on `tx`.
    #[must_use]
    pub fn new(endpoints: Endpoints, tx: UnboundedSender<Report>) -> Self {
        Self { batch: Batch::new(endpoints), tx, config: None }
    }

    /// Whether an upload is preparing, asking or sending.
    #[must_use]
    pub fn under_way(&self) -> bool {
        self.batch.under_way()
    }

    /// Whether the upload that is sending is of `capture` alone: not another capture's, nor an
    /// "Upload all new". Only a send outlives the page it was asked from, so one preparing or
    /// asking is not either.
    #[must_use]
    pub fn is_of(&self, capture: &Path) -> bool {
        matches!(
            self.batch.stage(),
            Stage::Sending { all_new: false, sends, .. }
                if sends.iter().all(|send| send.capture == capture)
        )
    }

    /// Start preparing `request`, leaving any upload not yet sent. While one is sending this does
    /// nothing, so its page keeps its account. While an earlier prepare thread lives, this one
    /// waits for it to end ([`Batch::start`]).
    pub fn start(&mut self, request: Request) {
        let Request { captures, keys, excluded_ssids, config, all_new, parts_dir } = request;
        if !matches!(self.batch.stage(), Stage::Sending { .. }) {
            self.config = config;
        }
        let request = batch::Request {
            captures,
            keys,
            excluded_ssids,
            all_new,
            parts_dir,
            version: env!("CARGO_PKG_VERSION").to_owned(),
        };
        if let Some(job) = self.batch.start(request) {
            self.spawn_prepare(job);
        }
    }

    /// Run `job` on a thread of its own, reporting to the loop.
    fn spawn_prepare(&self, job: PrepareJob) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            job.run(|report| {
                let _ = tx.send(report);
            });
        });
    }

    /// Run `job` on a thread of its own, reporting to the loop.
    fn spawn_send(&self, job: SendJob) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            job.run(|report| {
                let _ = tx.send(report);
            });
        });
    }

    /// Take a thread's report. One from another generation is dropped.
    pub fn on_report(&mut self, report: Report) -> Reported {
        let (reported, released) = self.batch.on_report(report);
        if let Some(job) = released {
            self.spawn_prepare(job);
        }
        reported
    }

    /// Exit: drop the upload if it is preparing or asking, tell the live prepare thread to stop,
    /// and drop the one waiting for it. Returns whether that thread lives: its report, which
    /// [`Upload::on_report`] takes, comes once it has deleted what it built.
    pub fn cancel_prepare(&mut self) -> bool {
        self.batch.cancel_prepare()
    }

    /// Whether a prepare thread lives: its report has not arrived.
    #[must_use]
    pub fn prepare_lives(&self) -> bool {
        self.batch.prepare_lives()
    }

    /// A on the confirm: consent to each ready site's upload, then send them. Anywhere else, does
    /// nothing.
    pub fn send(&mut self) {
        let &Stage::Confirming { ticket, .. } = self.batch.stage() else { return };
        // The stage's ticket is the confirm's on the ui: the loop hands every page change to the
        // ui (`ui.upload_page(upload.page())`) before it handles the next button, and the ui
        // emits `SendUpload` only while its page is a confirm.
        if let Ok(job) = self.batch.confirm(ticket) {
            self.spawn_send(job);
        }
    }

    /// A on the stop confirm: stop before the next capture, dropping the rest. Anywhere else, does
    /// nothing.
    pub fn stop(&self) {
        self.batch.stop();
    }

    /// B while preparing or on the confirm, or the capture stopping: drop the upload, sending
    /// nothing. Anywhere else, does nothing.
    pub fn cancel(&mut self) {
        self.batch.cancel();
    }

    /// What the upload shows now. With none started or after a cancel, an empty ended page.
    #[must_use]
    pub fn page(&self) -> Page {
        page(self.batch.stage(), self.batch.stopping(), self.config.as_deref())
    }
}

/// `stage`'s page, a send's saying when it is `stopping`. `config` is the config file the no-keys
/// page names.
fn page(stage: &Stage, stopping: bool, config: Option<&Path>) -> Page {
    let ended =
        |title: &str, lines| Page { title: title.to_owned(), lines, stage: PageStage::Ended };
    match stage {
        Stage::Idle => ended("", Vec::new()),
        Stage::Preparing { .. } => Page {
            title: wording::PREPARING_TITLE.to_owned(),
            lines: vec![(wording::PREPARING.to_owned(), Tone::Text)],
            stage: PageStage::Working,
        },
        Stage::Confirming { all_new, found, .. } => confirm(*all_new, found),
        Stage::Sending { sends, .. } => {
            let mut lines = sending_lines(sends);
            if stopping {
                lines.insert(0, (wording::STOPPING.to_owned(), Tone::Warning));
            }
            // A stop is asked once: a second would leave nothing more.
            let left = if stopping { 0 } else { left(sends) };
            let title = wording::SENDING_TITLE.to_owned();
            Page { title, lines, stage: PageStage::Sending { left } }
        }
        Stage::Ended(Ended::NoKeys) => ended(wording::NO_KEYS_TITLE, wording::no_keys(config)),
        Stage::Ended(Ended::PrepareDied) => ended(
            wording::CANNOT_UPLOAD_TITLE,
            vec![(wording::PREPARE_STOPPED.to_owned(), Tone::Fault)],
        ),
        Stage::Ended(Ended::Nothing { all_new, found }) => nothing(*all_new, found, config),
        Stage::Ended(Ended::Sent { sends, died, unsent, .. }) => {
            let mut lines = sending_lines(sends);
            if *died {
                lines.push((wording::UPLOAD_STOPPED.to_owned(), Tone::Fault));
            }
            if !unsent.is_empty() {
                lines.push((wording::unsent(unsent), Tone::Warning));
            }
            ended(wording::SENT_TITLE, lines)
        }
    }
}

/// The page saying why there is nothing to confirm.
fn nothing(all_new: bool, found: &[Found], config: Option<&Path>) -> Page {
    let ended =
        |title: &str, lines| Page { title: title.to_owned(), lines, stage: PageStage::Ended };
    if all_new {
        // The headline says nothing the lines under it could contradict: each reason is its own.
        let headline =
            if found.is_empty() { wording::NO_CAPTURES } else { wording::NOTHING_TO_SEND };
        let mut lines = vec![(headline.to_owned(), Tone::Text)];
        let up_to_date = all_new_summary(found).up_to_date;
        if up_to_date > 0 {
            lines.push((wording::nothing_new(up_to_date), Tone::Text));
        }
        lines.extend(all_new_lines(found));
        return ended(wording::NOTHING_TITLE, lines);
    }
    let Some(Found { path, outcome }) = found.first() else {
        return ended(wording::NOTHING_TITLE, Vec::new());
    };
    match outcome {
        Err(Refusal::NoCredentials) => ended(wording::NO_KEYS_TITLE, wording::no_keys(config)),
        Err(Refusal::TestData) => {
            ended(wording::TEST_DATA_TITLE, vec![(wording::TEST_DATA.to_owned(), Tone::Warning)])
        }
        Err(refusal) => ended(
            wording::CANNOT_UPLOAD_TITLE,
            vec![(wording::file_name(path), Tone::Text), (wording::refusal(refusal), Tone::Fault)],
        ),
        Ok(outcomes) => ended(wording::NOTHING_TITLE, site_lines(outcomes)),
    }
}

/// The confirm, which some site of some capture is ready on.
fn confirm(all_new: bool, found: &[Found]) -> Page {
    let (title, lines) = if all_new {
        (wording::CONFIRM_ALL_NEW_TITLE, all_new_lines(found))
    } else {
        let lines = match found.first().map(|found| &found.outcome) {
            Some(Ok(outcomes)) => site_lines(outcomes),
            _ => Vec::new(),
        };
        (wording::CONFIRM_TITLE, lines)
    };
    Page { title: title.to_owned(), lines, stage: PageStage::Confirm }
}

/// How many captures a stop would leave unsent: those with no site begun.
fn left(sends: &[SiteSending]) -> usize {
    sends
        .chunk_by(|a, b| a.capture == b.capture)
        .filter(|sites| sites.iter().all(|send| matches!(send.state, SendState::Waiting { .. })))
        .count()
}

/// The sending page's lines, and the ended page's: each site's, under its capture's date.
fn sending_lines(sends: &[SiteSending]) -> Vec<(String, Tone)> {
    let mut lines = Vec::new();
    let mut capture: Option<&Path> = None;
    for send in sends {
        if capture != Some(send.capture.as_path()) {
            lines.push((wording::capture_date(&send.capture), Tone::Text));
        }
        capture = Some(&send.capture);
        lines.extend(site_sending(send));
    }
    lines
}

/// One site's lines as its send goes: one, or a split upload's per part once it has ended.
fn site_sending(send: &SiteSending) -> Vec<(String, Tone)> {
    let site = send.site;
    let line = |text, tone| vec![(text, tone)];
    match &send.state {
        SendState::Waiting { bytes } => line(wording::waiting(site, *bytes), Tone::Text),
        SendState::Starting { parts, bytes } => {
            line(wording::sending(site, (1, *parts), 0, *bytes), Tone::Text)
        }
        SendState::Going(progress) => line(wording::progress(site, progress), Tone::Text),
        SendState::Done(outcome) => wording::outcome(site, outcome),
        SendState::Stopped => line(wording::stopped(site), Tone::Warning),
        SendState::Died => line(wording::site_stopped(site), Tone::Fault),
    }
}

/// A capture's sites: a ready one's rows, size and last upload, else why it is not sent.
fn site_lines(outcomes: &[(UploadSite, Prepare)]) -> Vec<(String, Tone)> {
    let mut lines = Vec::new();
    for (site, outcome) in outcomes {
        push_site(&mut lines, *site, outcome);
    }
    lines
}

fn push_site(lines: &mut Vec<(String, Tone)>, site: UploadSite, outcome: &Prepare) {
    match outcome {
        Prepare::Ready(prepared) => {
            lines.push((wording::ready(prepared), Tone::Text));
            lines.push((
                wording::previous(site, prepared.previous(), prepared.parts().len()),
                Tone::Hint,
            ));
        }
        not_ready => {
            if let Some(why) = wording::not_sent(site, not_ready) {
                lines.push((why, Tone::Warning));
            }
        }
    }
}

/// "Upload all new"'s lines: each capture with a site ready under its date, then the test
/// captures folded into one line, then each capture that cannot be read, by file, then each
/// site's missing key, once.
fn all_new_lines(found: &[Found]) -> Vec<(String, Tone)> {
    let summary = all_new_summary(found);
    let mut lines = Vec::new();
    for Found { path, outcome } in summary.ready {
        lines.push((wording::capture_date(path), Tone::Text));
        for (site, outcome) in outcome.iter().flatten() {
            if !matches!(outcome, Prepare::Refused(SiteRefusal::Missing(_))) {
                push_site(&mut lines, *site, outcome);
            }
        }
    }
    if summary.test_data > 0 {
        lines.push((wording::test_captures(summary.test_data), Tone::Warning));
    }
    for (path, refusal) in summary.refused {
        let line = format!("{}: {}", wording::file_name(path), wording::refusal(refusal));
        lines.push((line, Tone::Fault));
    }
    for (_, lack) in summary.missing {
        lines.push((wording::site_refusal(&SiteRefusal::Missing(lack)), Tone::Warning));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_confirm_counts_uploads_when_site_is_split() {
        use wartui_app::upload::testing::{part, prepared};
        use wartui_core::export::ExportSummary;

        let rows = ExportSummary { rows: 2, ..Default::default() };
        let parts = vec![part(19_000_000, 2_000_000, rows.clone()), part(9, 9, rows)];
        let ready = Prepare::Ready(prepared(UploadSite::Wdgwars, parts, None));
        let lines = site_lines(&[(UploadSite::Wdgwars, ready)]);
        assert_eq!(lines[0], ("WDGWars  0 sightings  4 deduped".to_owned(), Tone::Text));
        assert_eq!(lines[1], ("  first upload, in 2 uploads".to_owned(), Tone::Hint));
    }

    fn site(site: UploadSite, state: SendState) -> SiteSending {
        SiteSending { capture: PathBuf::from("absent.db"), site, state }
    }

    #[test]
    fn upload_page_shows_fault_when_prepare_died() {
        let page = page(&Stage::Ended(Ended::PrepareDied), false, None);
        assert_eq!(page.title, wording::CANNOT_UPLOAD_TITLE);
        assert_eq!(page.lines, [(wording::PREPARE_STOPPED.to_owned(), Tone::Fault)]);
    }

    #[test]
    fn upload_page_shows_fault_when_send_died() {
        // WiGLE's send was under way when the send's thread panicked.
        let sends = vec![
            site(UploadSite::Wdgwars, SendState::Stopped),
            site(UploadSite::Wigle, SendState::Starting { parts: 1, bytes: 9 }),
        ];
        let ended = Ended::Sent {
            all_new: false,
            sends,
            failed: vec![UploadSite::Wigle],
            died: true,
            unsent: Vec::new(),
        };
        let page = page(&Stage::Ended(ended), false, None);
        assert_eq!(page.title, wording::SENT_TITLE);
        assert_eq!(page.lines.len(), 4, "{page:?}");
        assert_eq!(page.lines[3], (wording::UPLOAD_STOPPED.to_owned(), Tone::Fault));
    }

    #[test]
    fn upload_page_shows_site_stopped_when_its_thread_died() {
        let sends = vec![site(UploadSite::Wigle, SendState::Died)];
        let stage = Stage::Sending { all_new: false, sends, failed: vec![UploadSite::Wigle] };
        let page = page(&stage, false, None);
        assert_eq!(page.stage, PageStage::Sending { left: 0 });
        let expected = [
            ("absent.db".to_owned(), Tone::Text),
            (wording::site_stopped(UploadSite::Wigle), Tone::Fault),
        ];
        assert_eq!(page.lines, expected);
    }

    /// A send of `capture` to `site` in ten parts: nine queued, the last failed.
    fn split(capture: &str, site: UploadSite) -> SiteSending {
        use wartui_app::upload::{Outcome, PartOutcome, SendError, SiteError, wigle};

        let mut attempted: Vec<_> = (0..9)
            .map(|part| match site {
                UploadSite::Wdgwars => PartOutcome::Wdgwars { job: 40 + part, unrecorded: None },
                UploadSite::Wigle => PartOutcome::Wigle {
                    queued: wigle::Queued {
                        trans_id: format!("20261205-0000{part}"),
                        warning: None,
                    },
                    unrecorded: None,
                },
            })
            .collect();
        attempted.push(PartOutcome::SendFailed(SendError::Site(SiteError::TooLarge)));
        let state = SendState::Done(Outcome { parts: 10, attempted });
        SiteSending { capture: PathBuf::from("/root/loot/wartui").join(capture), site, state }
    }

    #[test]
    fn upload_page_heads_each_capture_with_its_date_when_sending_or_ended() {
        let (one, two) = ("wartui-2026-12-05-14-30-07.db", "wartui-2026-12-04-09-00-00.db");
        let (one_date, two_date) = ("2026-12-05 14:30:07", "2026-12-04 09:00:00");
        for (all_new, captures, dates) in
            [(false, vec![one], vec![one_date]), (true, vec![one, two], vec![one_date, two_date])]
        {
            let sends = || {
                let both =
                    |capture| [UploadSite::Wdgwars, UploadSite::Wigle].map(|s| split(capture, s));
                captures.iter().copied().flat_map(both).collect::<Vec<_>>()
            };
            let sending = Stage::Sending { all_new, sends: sends(), failed: Vec::new() };
            let (failed, unsent) = (Vec::new(), Vec::new());
            let ended = Ended::Sent { all_new, sends: sends(), failed, died: false, unsent };
            for stage in [sending, Stage::Ended(ended)] {
                let page = page(&stage, false, None);
                assert_eq!(page.lines[0], (dates[0].to_owned(), Tone::Text));
                let shown: Vec<_> = page
                    .lines
                    .iter()
                    .map(|(line, _)| line)
                    .filter(|line| dates.contains(&line.as_str()))
                    .collect();
                assert_eq!(shown, dates, "once each, in order: {page:?}");
            }
        }
    }

    #[test]
    fn upload_page_counts_captures_with_no_site_begun_when_sending() {
        let send =
            |capture: &str, site, state| SiteSending { capture: capture.into(), site, state };
        let waiting = || SendState::Waiting { bytes: 9 };
        let starting = || SendState::Starting { parts: 1, bytes: 9 };
        let (w, g) = (UploadSite::Wdgwars, UploadSite::Wigle);
        // The second has one site begun and one whose report is still to come.
        let sends = vec![
            send("a.db", w, SendState::Died),
            send("b.db", w, starting()),
            send("b.db", g, waiting()),
            send("c.db", w, waiting()),
            send("c.db", g, waiting()),
            send("d.db", g, waiting()),
        ];
        let stage = Stage::Sending { all_new: true, sends, failed: Vec::new() };
        assert_eq!(page(&stage, false, None).stage, PageStage::Sending { left: 2 });
        let stopping = page(&stage, true, None);
        assert_eq!(stopping.stage, PageStage::Sending { left: 0 });
        assert_eq!(stopping.lines[0], (wording::STOPPING.to_owned(), Tone::Warning));
    }

    #[test]
    fn upload_page_shows_every_line_whole_when_longest_page_is_scrolled() {
        use crate::fonts::Fonts;
        use crate::screen::{self, HEIGHT, Item, WIDTH};
        use crate::ui::{Back, Screen, StopConfirm, UiState};

        let sends = [UploadSite::Wdgwars, UploadSite::Wigle]
            .map(|site| split("wartui-2026-12-05-14-30-07.db", site));
        let (failed, unsent) = (Vec::new(), Vec::new());
        let ended = Ended::Sent { all_new: false, sends: sends.into(), failed, died: true, unsent };
        let page = page(&Stage::Ended(ended), false, None);
        let fonts = Fonts::load().expect("the atlas");
        for (scroll, (line, _)) in page.lines.iter().enumerate() {
            let up = Screen::Upload {
                page: page.clone(),
                scroll,
                back: Back::Menu,
                stop: StopConfirm::Closed,
            };
            let frame = screen::draw(&UiState::at(up), None, &fonts);
            let mut shown = Vec::new();
            for item in &frame.items {
                if let Item::Text { x, y, w, h, text, .. } = item {
                    assert!(*x >= 0 && *y >= 0 && x + w <= WIDTH && y + h <= HEIGHT, "{item:?}");
                    shown.push(text.as_str());
                }
            }
            // A wrapped line is drawn in pieces.
            assert!(shown.join(" ").contains(wording::ascii(line).trim()), "{line} in {shown:?}");
        }
    }
}
