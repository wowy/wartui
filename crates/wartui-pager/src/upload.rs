//! Uploading captures from the Pager: one capture, or every capture's new rows ("Upload all new").
//!
//! The steps are `wartui upload`'s own, [`wartui_app::upload`]'s `prepare` and `upload`, run on
//! threads as the terminal view's `u` runs them (`crates/wartui/src/tui/upload.rs`), so the loop
//! keeps drawing. One thread prepares each capture in turn, since building its parts reads the
//! whole capture. After A, an orchestrating thread takes the captures in list order, one after another;
//! for each, every ready site sends on a thread of its own, because a send takes as long as the
//! uplink and the two end separately, and the orchestrator joins them before the next capture.
//! One capture at a time keeps the uplink to two sends and the page's lines in order. Each thread
//! reports over the loop's unbounded channel, whose `send` needs no runtime. The orchestrator
//! reports its end however it ends, so the page never stays on sending: a panic counts every site
//! not yet joined as failed and adds a fault line.
//!
//! **Every report carries its upload's generation.** A start or a cancel moves it on, so the
//! report of an upload the operator left behind changes nothing, however late it comes.
//!
//! **The parts go in the loot directory** ([`Request::parts_dir`]), on the eMMC beside the
//! captures, never in RAM: a capture's upload can pass 20 MB of CSV and is then split. Each site's
//! go in a directory of their own there, named for the capture, and are deleted with it once sent
//! or when the upload is dropped. Exit during a prepare cancels it and waits up to
//! [`CANCEL_WAIT`](wartui_app::upload::CANCEL_WAIT) for it to delete what it built. A stop signal,
//! a kill, or an exit mid-send leaves that directory in the loot, and the next launch removes it.
//!
//! **A split upload's page gives a line per part attempted**, each naming its job or transaction,
//! then how many parts went, so the operator can look up every one.
//!
//! **One prepare thread at a time.** Each prepare reads a whole capture and sorts it through
//! SQLite's temporary files on the eMMC, so a second at once would contend for the card and the
//! Pager's RAM over work the operator left behind. A cancel, and a start that leaves an upload,
//! set the old thread's cancel flag, which is also its prepare's [`Options::cancel`]: it stops
//! the capture under way within moments, skips the rest, and drops what it built. A start while
//! that thread lives waits in its place and is spawned when the old thread's report arrives, once
//! what that report carries is dropped. Joining the old thread instead would hold the loop, and
//! its stop signal, until the cancel lands. Every prepare thread reports once as it ends, panic
//! included, so a waiting start is never stranded.
//!
//! **Nothing is sent until A on the confirm**, where each site's [`Consent`] is made. B there
//! drops what was prepared. B while sending ([`Upload::stop`]) stops the upload before its next
//! capture: the capture under way finishes, since a site's queue cannot be taken back, and the
//! rest are dropped, their files deleted, and named on the ended page and its notice. A send
//! abandoned at exit leaves nothing queued, as the terminal's does.
//!
//! **"Upload all new" asks once for every capture.** A capture with nothing new is left off the
//! confirm. Captures of test data, which a `--sim` run leaves in the loot, fold into one line
//! rather than refuse the batch, and a capture that cannot be read is named and the rest go. A
//! site's missing key is the same for every capture, so it is said once.
//!
//! Nothing here reaches the capture's engine. The store's WAL gives the read its snapshot, so a
//! running capture uploads as a finished one does.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use tokio::sync::mpsc::UnboundedSender;
use wartui_app::settings::{ApiKeys, excluded_ssid_bytes};
use wartui_app::upload::{
    Consent, Endpoints, Missing, Options, Prepare, Prepared, Refusal, SiteRefusal, involved,
    prepare, upload,
};
use wartui_core::store::UploadSite;

use crate::ui::{Page, PageStage, Tone};
use crate::words;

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

/// What a report did to the upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reported {
    /// It was from an upload left behind, or changed nothing.
    Ignored,
    /// The page changed.
    Changed,
    /// Every send has ended, with the `failed` sites, and the `unsent` captures B left.
    Finished { failed: Vec<UploadSite>, unsent: Vec<PathBuf> },
}

/// What an upload's thread reports.
pub struct Report {
    generation: u64,
    event: Event,
}

impl std::fmt::Debug for Report {
    // By hand, so nothing of a prepared upload is printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let event = match self.event {
            Event::Prepared(Some(_)) => "prepared",
            Event::Prepared(None) => "unprepared",
            Event::Line { .. } => "line",
            Event::Failed(_) => "failed",
            Event::Sent { .. } => "sent",
        };
        f.debug_struct("Report")
            .field("generation", &self.generation)
            .field("event", &event)
            .finish()
    }
}

enum Event {
    /// The prepare thread has ended: every capture, prepared, in the request's order, or `None`
    /// when it was canceled or panicked.
    Prepared(Option<Vec<Found>>),
    /// The sending page's slot `at` now reads `lines`: one, or a split upload's per part.
    Line { at: usize, lines: Vec<(String, Tone)> },
    /// `site`'s upload has ended in a failure.
    Failed(UploadSite),
    /// Every send has ended, or the orchestrator `stopped` before some site's did. `unsent` are
    /// the captures a stop left.
    Sent { stopped: bool, unsent: Vec<PathBuf> },
}

/// What preparing one capture found.
struct Found {
    path: PathBuf,
    outcome: Result<Vec<(UploadSite, Prepare)>, Refusal>,
}

/// What every page of one upload needs from its request.
#[derive(Clone)]
struct Context {
    config: Option<PathBuf>,
    all_new: bool,
}

enum Stage {
    Idle,
    Preparing(Context),
    Confirming(Context, Vec<Found>),
    /// The sending page's slots of lines, each replaced as its site reports, and the sites that
    /// failed.
    Sending(Vec<Vec<(String, Tone)>>, Vec<UploadSite>),
    Ended(Page),
}

/// One capture's ready sites, for the orchestrator.
struct CaptureSend {
    db: PathBuf,
    sites: Vec<SiteSend>,
}

struct SiteSend {
    /// Its slot on the sending page.
    at: usize,
    site: UploadSite,
    prepared: Prepared,
    consent: Consent,
}

/// One prepare's work, for its thread.
struct PrepareJob {
    captures: Vec<PathBuf>,
    keys: ApiKeys,
    options: Options,
}

/// The upload under way, or the last one's page.
pub struct Upload {
    endpoints: Endpoints,
    tx: UnboundedSender<Report>,
    generation: u64,
    stage: Stage,
    /// The live prepare thread's cancel flag, until its report arrives.
    preparing: Option<Arc<AtomicBool>>,
    /// A prepare waiting for the live one to end.
    queued: Option<PrepareJob>,
    /// The sending orchestrator's stop flag, until its last report arrives.
    sending: Option<Arc<AtomicBool>>,
}

impl std::fmt::Debug for Upload {
    // By hand, so the keys in a prepared upload are never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let stage = match self.stage {
            Stage::Idle => "idle",
            Stage::Preparing(_) => "preparing",
            Stage::Confirming(..) => "confirming",
            Stage::Sending(..) => "sending",
            Stage::Ended(_) => "ended",
        };
        f.debug_struct("Upload").field("stage", &stage).finish_non_exhaustive()
    }
}

impl Upload {
    /// No upload yet. Sends go to `endpoints`; threads report on `tx`.
    #[must_use]
    pub fn new(endpoints: Endpoints, tx: UnboundedSender<Report>) -> Self {
        Self {
            endpoints,
            tx,
            generation: 0,
            stage: Stage::Idle,
            preparing: None,
            queued: None,
            sending: None,
        }
    }

    /// Whether an upload is preparing, asking or sending.
    #[must_use]
    pub fn under_way(&self) -> bool {
        matches!(self.stage, Stage::Preparing(_) | Stage::Confirming(..) | Stage::Sending(..))
    }

    /// Start preparing `request`, leaving any upload not yet sent. While one is sending this does
    /// nothing, so its page keeps its account. While an earlier prepare thread lives, this one
    /// waits for it to end (the module's `//!`).
    pub fn start(&mut self, request: Request) {
        if matches!(self.stage, Stage::Sending(..)) {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.stop_preparing();
        // What a confirm holds, and its files, go before a new prepare builds.
        self.stage = Stage::Idle;
        let Request { captures, keys, excluded_ssids, config, all_new, parts_dir } = request;
        if involved(&keys).is_empty() {
            self.stage = Stage::Ended(Page {
                title: words::NO_KEYS_TITLE.to_owned(),
                lines: words::no_keys(config.as_deref()),
                stage: PageStage::Ended,
            });
            return;
        }
        let options = Options {
            excluded_ssids: excluded_ssid_bytes(&excluded_ssids).collect(),
            ..Options::new(env!("CARGO_PKG_VERSION"), parts_dir)
        };
        let job = PrepareJob { captures, keys, options };
        if self.preparing.is_some() {
            self.queued = Some(job);
        } else {
            self.spawn_prepare(job);
        }
        self.stage = Stage::Preparing(Context { config, all_new });
    }

    /// Tell the live prepare thread to stop, and drop the one waiting for it.
    fn stop_preparing(&mut self) {
        if let Some(cancel) = &self.preparing {
            cancel.store(true, Ordering::Relaxed);
        }
        self.queued = None;
    }

    /// Prepare `job` on a thread of its own, for the current generation.
    fn spawn_prepare(&mut self, mut job: PrepareJob) {
        let cancel = Arc::new(AtomicBool::new(false));
        job.options.cancel = Some(Arc::clone(&cancel));
        let flag = Arc::clone(&cancel);
        let ended = PrepareEnded { tx: self.tx.clone(), generation: self.generation, found: None };
        std::thread::spawn(move || ended.with(prepare_each(job, &flag)));
        self.preparing = Some(cancel);
    }

    /// Take a thread's report. One from another generation is dropped.
    pub fn on_report(&mut self, report: Report) -> Reported {
        // Whatever its generation, a prepare's report says its thread has ended.
        let prepare_ended = matches!(report.event, Event::Prepared(_));
        if report.generation != self.generation {
            // Dropped first, so its files leave the card before a waiting prepare builds.
            drop(report);
            if prepare_ended {
                self.prepare_ended();
            }
            return Reported::Ignored;
        }
        if prepare_ended {
            self.prepare_ended();
        }
        match (&mut self.stage, report.event) {
            (Stage::Preparing(context), Event::Prepared(Some(found))) => {
                let context = context.clone();
                self.stage = prepared(context, found);
            }
            // Its own generation's thread is never canceled, so it panicked.
            (Stage::Preparing(_), Event::Prepared(None)) => {
                self.stage = Stage::Ended(Page {
                    title: words::CANNOT_UPLOAD_TITLE.to_owned(),
                    lines: vec![(words::PREPARE_STOPPED.to_owned(), Tone::Fault)],
                    stage: PageStage::Ended,
                });
            }
            (Stage::Sending(slots, _), Event::Line { at, lines }) => {
                if let Some(slot) = slots.get_mut(at) {
                    *slot = lines;
                }
            }
            (Stage::Sending(_, failed), Event::Failed(site)) => {
                failed.push(site);
                return Reported::Ignored;
            }
            (Stage::Sending(slots, failed), Event::Sent { stopped, unsent }) => {
                let mut lines: Vec<(String, Tone)> = std::mem::take(slots).concat();
                let failed = std::mem::take(failed);
                if stopped {
                    lines.push((words::UPLOAD_STOPPED.to_owned(), Tone::Fault));
                }
                if !unsent.is_empty() {
                    lines.push((words::unsent(&unsent), Tone::Warning));
                }
                self.stage = Stage::Ended(Page {
                    title: words::SENT_TITLE.to_owned(),
                    lines,
                    stage: PageStage::Ended,
                });
                self.sending = None;
                return Reported::Finished { failed, unsent };
            }
            _ => return Reported::Ignored,
        }
        Reported::Changed
    }

    /// Exit: drop the upload if it is preparing or asking, tell the live prepare thread to stop,
    /// and drop the one waiting for it. Returns whether that thread lives: its report, which
    /// [`Upload::on_report`] takes, comes once it has deleted what it built.
    pub fn cancel_prepare(&mut self) -> bool {
        self.cancel();
        self.stop_preparing();
        self.prepare_lives()
    }

    /// Whether a prepare thread lives: its report has not arrived.
    #[must_use]
    pub fn prepare_lives(&self) -> bool {
        self.preparing.is_some()
    }

    /// The live prepare thread has ended: spawn the one waiting for it.
    fn prepare_ended(&mut self) {
        self.preparing = None;
        if let Some(job) = self.queued.take() {
            self.spawn_prepare(job);
        }
    }

    /// A on the confirm: consent to each ready site's upload, then send them. Anywhere else, does
    /// nothing.
    pub fn send(&mut self) {
        let stage = std::mem::replace(&mut self.stage, Stage::Idle);
        let Stage::Confirming(context, found) = stage else {
            self.stage = stage;
            return;
        };
        let mut lines = Vec::new();
        let mut plan = Vec::new();
        for Found { path, outcome } in found {
            let Ok(outcomes) = outcome else { continue };
            let ready: Vec<(UploadSite, Prepared)> = outcomes
                .into_iter()
                .filter_map(|(site, outcome)| match outcome {
                    Prepare::Ready(prepared) => Some((site, prepared)),
                    _ => None,
                })
                .collect();
            if ready.is_empty() {
                continue;
            }
            if context.all_new {
                lines.push(vec![(words::capture_date(&path), Tone::Text)]);
            }
            let first = plan.is_empty();
            let mut sites = Vec::new();
            for (site, prepared) in ready {
                let line = if first {
                    sending_first(&prepared)
                } else {
                    words::waiting(site, prepared.file_bytes())
                };
                sites.push(SiteSend {
                    at: lines.len(),
                    site,
                    // The operator's A, made here, for this upload alone.
                    consent: Consent::to(&prepared),
                    prepared,
                });
                lines.push(vec![(line, Tone::Text)]);
            }
            plan.push(CaptureSend { db: path, sites });
        }
        let (tx, generation, endpoints) =
            (self.tx.clone(), self.generation, self.endpoints.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        std::thread::spawn(move || orchestrate(plan, &tx, generation, &endpoints, &flag));
        self.sending = Some(stop);
        self.stage = Stage::Sending(lines, Vec::new());
    }

    /// B while sending: stop before the next capture, dropping the rest (the module's `//!`).
    /// Anywhere else, does nothing.
    pub fn stop(&self) {
        if let Some(stop) = &self.sending {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// B while preparing or on the confirm, or the capture stopping: drop the upload, sending
    /// nothing. Anywhere else, does nothing.
    pub fn cancel(&mut self) {
        if matches!(self.stage, Stage::Preparing(_) | Stage::Confirming(..)) {
            self.generation = self.generation.wrapping_add(1);
            self.stop_preparing();
            self.stage = Stage::Idle;
        }
    }

    /// What the upload shows now. With none started or after a cancel, an empty ended page.
    #[must_use]
    pub fn page(&self) -> Page {
        match &self.stage {
            Stage::Idle => {
                Page { title: String::new(), lines: Vec::new(), stage: PageStage::Ended }
            }
            Stage::Preparing(_) => Page {
                title: words::PREPARING_TITLE.to_owned(),
                lines: vec![(words::PREPARING.to_owned(), Tone::Text)],
                stage: PageStage::Working,
            },
            Stage::Confirming(context, found) => confirm(context, found),
            Stage::Sending(slots, _) => Page {
                title: words::SENDING_TITLE.to_owned(),
                lines: slots.concat(),
                stage: PageStage::Sending,
            },
            Stage::Ended(page) => page.clone(),
        }
    }
}

/// Sends a prepare thread's one report as it ends, however it ends.
struct PrepareEnded {
    tx: UnboundedSender<Report>,
    generation: u64,
    /// What it prepared, or `None` when canceled or unfinished.
    found: Option<Vec<Found>>,
}

impl PrepareEnded {
    /// Send `found` as the thread's report.
    fn with(mut self, found: Option<Vec<Found>>) {
        self.found = found;
    }
}

impl Drop for PrepareEnded {
    fn drop(&mut self) {
        let event = Event::Prepared(self.found.take());
        let _ = self.tx.send(Report { generation: self.generation, event });
    }
}

/// Sends the orchestrator's last report as it ends, however it ends.
struct SendEnded {
    tx: UnboundedSender<Report>,
    generation: u64,
    /// Every ready site, in the order the orchestrator joins them.
    sites: Vec<UploadSite>,
    /// How many of `sites` it has joined.
    joined: usize,
    /// The captures a stop left unsent.
    unsent: Vec<PathBuf>,
}

impl Drop for SendEnded {
    // Every site joined has said its outcome. One not joined has not, so the orchestrator
    // panicked: that site counts as failed and the page says the upload stopped.
    fn drop(&mut self) {
        let unjoined = self.sites.get(self.joined..).unwrap_or_default();
        for &site in unjoined {
            let _ =
                self.tx.send(Report { generation: self.generation, event: Event::Failed(site) });
        }
        let event =
            Event::Sent { stopped: !unjoined.is_empty(), unsent: std::mem::take(&mut self.unsent) };
        let _ = self.tx.send(Report { generation: self.generation, event });
    }
}

/// Prepare each of `job`'s captures in turn, or `None` once `cancel` is set, dropping what was
/// built. `job`'s options carry the same flag, which stops the capture under way.
fn prepare_each(job: PrepareJob, cancel: &AtomicBool) -> Option<Vec<Found>> {
    let PrepareJob { captures, keys, options } = job;
    let mut found = Vec::with_capacity(captures.len());
    for path in captures {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let outcome = prepare(&keys, &path, &options);
        found.push(Found { path, outcome });
    }
    (!cancel.load(Ordering::Relaxed)).then_some(found)
}

/// Send each capture in `plan` in turn, every ready site of one at once, then say all have ended
/// ([`SendEnded`]). Once `stop` is set, the captures not yet started are dropped, each site's
/// line saying so.
fn orchestrate(
    plan: Vec<CaptureSend>,
    tx: &UnboundedSender<Report>,
    generation: u64,
    endpoints: &Endpoints,
    stop: &AtomicBool,
) {
    let sites = plan.iter().flat_map(|capture| capture.sites.iter().map(|send| send.site));
    let mut ended = SendEnded {
        tx: tx.clone(),
        generation,
        sites: sites.collect(),
        joined: 0,
        unsent: Vec::new(),
    };
    let say = |at, line| {
        let _ = tx.send(Report { generation, event: Event::Line { at, lines: vec![line] } });
    };
    for CaptureSend { db, sites } in plan {
        if stop.load(Ordering::Relaxed) {
            for send in sites {
                say(send.at, (words::stopped(send.site), Tone::Warning));
                ended.joined += 1;
            }
            ended.unsent.push(db);
            continue;
        }
        let threads: Vec<_> = sites
            .into_iter()
            .map(|SiteSend { at, site, prepared, consent }| {
                say(at, (sending_first(&prepared), Tone::Text));
                let (tx, db, endpoints) = (tx.clone(), db.clone(), endpoints.clone());
                let thread = std::thread::spawn(move || {
                    let say = |lines| {
                        let _ = tx.send(Report { generation, event: Event::Line { at, lines } });
                    };
                    let outcome = upload(prepared, consent, &db, &endpoints, |progress| {
                        say(vec![(words::progress(site, &progress), Tone::Text)]);
                    });
                    if outcome.failed() {
                        let _ = tx.send(Report { generation, event: Event::Failed(site) });
                    }
                    say(words::outcome(site, &outcome));
                });
                (site, at, thread)
            })
            .collect();
        for (site, at, thread) in threads {
            join_site(thread, site, at, tx, generation);
            ended.joined += 1;
        }
    }
}

/// A site's line as its first part goes.
fn sending_first(prepared: &Prepared) -> String {
    let bytes = prepared.parts().first().map_or(0, |part| part.file_bytes());
    words::sending(prepared.site(), 1, prepared.parts().len(), bytes)
}

/// Wait for `site`'s send, in slot `at`. One that panicked said no outcome, so it is counted
/// failed and its line says so; the next capture still goes.
fn join_site(
    thread: JoinHandle<()>,
    site: UploadSite,
    at: usize,
    tx: &UnboundedSender<Report>,
    generation: u64,
) {
    if thread.join().is_err() {
        let _ = tx.send(Report { generation, event: Event::Failed(site) });
        let lines = vec![(words::site_stopped(site), Tone::Fault)];
        let _ = tx.send(Report { generation, event: Event::Line { at, lines } });
    }
}

/// Where an upload stands once every capture is prepared: the confirm, or a page saying why
/// there is nothing to confirm.
fn prepared(context: Context, found: Vec<Found>) -> Stage {
    let ended = |title: &str, lines| {
        Stage::Ended(Page { title: title.to_owned(), lines, stage: PageStage::Ended })
    };
    let any_ready = found.iter().any(|found| {
        found.outcome.as_ref().is_ok_and(|outcomes| {
            outcomes.iter().any(|(_, outcome)| matches!(outcome, Prepare::Ready(_)))
        })
    });
    if any_ready {
        return Stage::Confirming(context, found);
    }
    if context.all_new {
        // The headline says nothing the lines under it could contradict: each reason is its own.
        let headline = if found.is_empty() { words::NO_CAPTURES } else { words::NOTHING_TO_SEND };
        let mut lines = vec![(headline.to_owned(), Tone::Text)];
        let up_to_date = found
            .iter()
            .filter(|found| found.outcome.as_ref().is_ok_and(|outcomes| up_to_date(outcomes)))
            .count();
        if up_to_date > 0 {
            lines.push((words::nothing_new(up_to_date), Tone::Text));
        }
        lines.extend(all_new_lines(&found));
        return ended(words::NOTHING_TITLE, lines);
    }
    let Some(Found { path, outcome }) = found.first() else {
        return ended(words::NOTHING_TITLE, Vec::new());
    };
    match outcome {
        Err(Refusal::NoCredentials) => {
            ended(words::NO_KEYS_TITLE, words::no_keys(context.config.as_deref()))
        }
        Err(Refusal::TestData) => {
            ended(words::TEST_DATA_TITLE, vec![(words::TEST_DATA.to_owned(), Tone::Warning)])
        }
        Err(refusal) => ended(
            words::CANNOT_UPLOAD_TITLE,
            vec![(words::file_name(path), Tone::Text), (words::refusal(refusal), Tone::Fault)],
        ),
        Ok(outcomes) => ended(words::NOTHING_TITLE, site_lines(outcomes)),
    }
}

/// The confirm, which some site of some capture is ready on.
fn confirm(context: &Context, found: &[Found]) -> Page {
    let (title, lines) = if context.all_new {
        (words::CONFIRM_ALL_NEW_TITLE, all_new_lines(found))
    } else {
        let lines = match found.first().map(|found| &found.outcome) {
            Some(Ok(outcomes)) => site_lines(outcomes),
            _ => Vec::new(),
        };
        (words::CONFIRM_TITLE, lines)
    };
    Page { title: title.to_owned(), lines, stage: PageStage::Confirm }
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
            lines.push((words::ready(prepared), Tone::Text));
            lines.push((
                words::previous(site, prepared.previous(), prepared.parts().len()),
                Tone::Hint,
            ));
        }
        not_ready => {
            if let Some(why) = words::not_sent(site, not_ready) {
                lines.push((why, Tone::Warning));
            }
        }
    }
}

/// Whether a capture is left off "Upload all new"'s lines for having nothing new: no site ready,
/// and some site with nothing new or no rows.
fn up_to_date(outcomes: &[(UploadSite, Prepare)]) -> bool {
    !outcomes.iter().any(|(_, outcome)| matches!(outcome, Prepare::Ready(_)))
        && outcomes
            .iter()
            .any(|(_, outcome)| matches!(outcome, Prepare::NothingNew { .. } | Prepare::NoRows(_)))
}

/// "Upload all new"'s lines: each capture with something to say under its date, then the test
/// captures folded into one line, then each capture that cannot be read, by file, then each
/// site's missing key, once.
fn all_new_lines(found: &[Found]) -> Vec<(String, Tone)> {
    let mut lines = Vec::new();
    let mut tests = 0;
    let mut refused = Vec::new();
    let mut missing: Vec<(UploadSite, Missing)> = Vec::new();
    for Found { path, outcome } in found {
        let outcomes = match outcome {
            Err(Refusal::TestData) => {
                tests += 1;
                continue;
            }
            Err(refusal) => {
                let line = format!("{}: {}", words::file_name(path), words::refusal(refusal));
                refused.push((line, Tone::Fault));
                continue;
            }
            Ok(outcomes) => outcomes,
        };
        for (site, outcome) in outcomes {
            if let Prepare::Refused(SiteRefusal::Missing(lack)) = outcome
                && !missing.iter().any(|(listed, _)| listed == site)
            {
                missing.push((*site, *lack));
            }
        }
        // Nothing new, or no rows, is left off.
        if !outcomes.iter().any(|(_, outcome)| matches!(outcome, Prepare::Ready(_))) {
            continue;
        }
        lines.push((words::capture_date(path), Tone::Text));
        for (site, outcome) in outcomes {
            if !matches!(outcome, Prepare::Refused(SiteRefusal::Missing(_))) {
                push_site(&mut lines, *site, outcome);
            }
        }
    }
    if tests > 0 {
        lines.push((words::test_captures(tests), Tone::Warning));
    }
    lines.extend(refused);
    for (_, lack) in missing {
        lines.push((words::site_refusal(&SiteRefusal::Missing(lack)), Tone::Warning));
    }
    lines
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::*;

    fn keys() -> ApiKeys {
        ApiKeys {
            wigle_name: "AIDexamplename".to_owned(),
            wigle_token: "token".to_owned(),
            ..ApiKeys::default()
        }
    }

    fn job(captures: usize) -> PrepareJob {
        PrepareJob {
            captures: (0..captures).map(|i| PathBuf::from(format!("absent-{i}.db"))).collect(),
            keys: keys(),
            options: Options::new("0.0.0", std::env::temp_dir()),
        }
    }

    fn request() -> Request {
        Request {
            captures: vec![PathBuf::from("absent.db")],
            keys: keys(),
            excluded_ssids: Vec::new(),
            config: None,
            all_new: false,
            parts_dir: std::env::temp_dir(),
        }
    }

    fn next(rx: &mut UnboundedReceiver<Report>) -> Report {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(report) = rx.try_recv() {
                return report;
            }
            assert!(Instant::now() < deadline, "no report");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn prepare_each_stops_before_next_capture_when_canceled() {
        let cancel = AtomicBool::new(true);
        assert!(prepare_each(job(5), &cancel).is_none());
    }

    #[test]
    fn prepare_each_prepares_every_capture_when_not_canceled() {
        let cancel = AtomicBool::new(false);
        let found = prepare_each(job(3), &cancel).expect("prepared");
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn upload_cancel_prepare_reports_thread_live_until_its_report_arrives() {
        let (tx, mut rx) = unbounded_channel();
        let mut upload = Upload::new(Endpoints::live(), tx);
        assert!(!upload.cancel_prepare(), "no prepare thread yet");
        upload.start(request());
        let flag = upload.preparing.clone().expect("a prepare thread");
        assert!(upload.cancel_prepare());
        assert!(flag.load(Ordering::Relaxed), "the thread was not told");
        assert!(!upload.under_way());
        // Its report says it has ended, and changes no page.
        assert_eq!(upload.on_report(next(&mut rx)), Reported::Ignored);
        assert!(!upload.prepare_lives());
        assert!(!upload.cancel_prepare());
    }

    #[test]
    fn upload_queues_start_when_earlier_prepare_thread_lives() {
        let (tx, mut rx) = unbounded_channel();
        let mut upload = Upload::new(Endpoints::live(), tx);
        upload.start(request());
        let first = upload.preparing.clone().expect("a prepare thread");
        upload.cancel();
        assert!(first.load(Ordering::Relaxed), "the canceled thread was not told");
        upload.start(request());
        // Its thread has not reported, so it still counts as alive.
        assert!(upload.queued.is_some() && upload.preparing.is_some());
        assert!(Arc::ptr_eq(upload.preparing.as_ref().unwrap(), &first));

        assert_eq!(upload.on_report(next(&mut rx)), Reported::Ignored);
        assert!(upload.queued.is_none(), "the waiting prepare was not spawned");
        assert!(!Arc::ptr_eq(upload.preparing.as_ref().unwrap(), &first));
        assert_eq!(upload.page().stage, PageStage::Working);
        assert_eq!(upload.on_report(next(&mut rx)), Reported::Changed);
        assert_eq!(upload.page().title, words::CANNOT_UPLOAD_TITLE);
        assert!(upload.preparing.is_none());
    }

    #[test]
    fn upload_ends_with_fault_when_prepare_thread_panicked() {
        let (tx, mut rx) = unbounded_channel();
        let mut upload = Upload::new(Endpoints::live(), tx.clone());
        upload.stage = Stage::Preparing(Context { config: None, all_new: false });
        let ended = PrepareEnded { tx, generation: upload.generation, found: None };
        let _ = std::thread::spawn(move || {
            let _ended = ended;
            panic!("prepare");
        })
        .join();
        assert_eq!(upload.on_report(next(&mut rx)), Reported::Changed);
        let page = upload.page();
        assert_eq!(page.lines, [(words::PREPARE_STOPPED.to_owned(), Tone::Fault)]);
    }

    #[test]
    fn upload_ends_with_fault_when_orchestrator_panicked() {
        let (tx, mut rx) = unbounded_channel();
        let mut upload = Upload::new(Endpoints::live(), tx.clone());
        let lines =
            vec![("WDGWars sent".to_owned(), Tone::Ok), ("WiGLE sending".to_owned(), Tone::Text)];
        let slots = lines.iter().map(|line| vec![line.clone()]).collect();
        upload.stage = Stage::Sending(slots, Vec::new());
        // WDGWars was joined; WiGLE's send was under way when the orchestrator panicked.
        let sites = vec![UploadSite::Wdgwars, UploadSite::Wigle];
        let ended =
            SendEnded { tx, generation: upload.generation, sites, joined: 1, unsent: Vec::new() };
        let _ = std::thread::spawn(move || {
            let _ended = ended;
            panic!("orchestrate");
        })
        .join();
        assert_eq!(upload.on_report(next(&mut rx)), Reported::Ignored);
        let finished = Reported::Finished { failed: vec![UploadSite::Wigle], unsent: Vec::new() };
        assert_eq!(upload.on_report(next(&mut rx)), finished);
        assert!(!upload.under_way());
        let page = upload.page();
        assert_eq!(page.lines[..2], lines);
        assert_eq!(page.lines[2..], [(words::UPLOAD_STOPPED.to_owned(), Tone::Fault)]);
    }

    #[test]
    fn upload_ends_without_fault_when_orchestrator_joined_every_site() {
        let (tx, mut rx) = unbounded_channel();
        let mut upload = Upload::new(Endpoints::live(), tx.clone());
        let lines = vec![("WiGLE sent".to_owned(), Tone::Ok)];
        upload.stage = Stage::Sending(vec![lines.clone()], Vec::new());
        let sites = vec![UploadSite::Wigle];
        drop(SendEnded { tx, generation: upload.generation, sites, joined: 1, unsent: Vec::new() });
        let finished = Reported::Finished { failed: Vec::new(), unsent: Vec::new() };
        assert_eq!(upload.on_report(next(&mut rx)), finished);
        assert_eq!(upload.page().lines, lines);
    }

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

    #[test]
    fn join_site_counts_site_failed_when_its_thread_panicked() {
        let (tx, mut rx) = unbounded_channel();
        let thread = std::thread::spawn(|| panic!("send"));
        join_site(thread, UploadSite::Wigle, 3, &tx, 7);
        let failed = next(&mut rx);
        assert!(matches!(failed.event, Event::Failed(UploadSite::Wigle)), "{failed:?}");
        let line = next(&mut rx);
        assert_eq!(line.generation, 7);
        let Event::Line { at, lines } = line.event else { panic!("not a line") };
        assert_eq!((at, lines), (3, vec![(words::site_stopped(UploadSite::Wigle), Tone::Fault)]));
    }
}
