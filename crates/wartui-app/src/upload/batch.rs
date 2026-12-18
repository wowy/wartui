//! One capture, or every capture's new rows ("all new"), taken from prepare to each site's
//! outcome: the stage machine a front end drives and words.
//!
//! **The machine spawns nothing and owns no channel.** [`Batch::start`] hands back a
//! [`PrepareJob`] and [`Batch::confirm`] a [`SendJob`]. Each blocks in its `run` and reports
//! through a callback, so the front end picks the thread and the channel, and feeds each
//! [`Report`] back through [`Batch::on_report`]. A job dropped without `run` never reports, and
//! the batch then waits for it forever.
//!
//! **A prepare takes each capture in turn**, since building its parts reads the whole capture. A
//! send takes the captures in their order, one after another. For each, every ready site sends on
//! a thread of its own, because a send takes as long as the uplink and the two end separately.
//! The next capture starts once every site of this one has handed over its last part or ended. A
//! WDGWars job's follow runs on beside it: it is the site's work on data it already holds, and no
//! later capture's cutoff waits on it, since each capture records its own uploads in its own file.
//! Only the capture just before may still be following (`FOLLOWED`): [`SendJob::run`] joins the
//! one two back before the next starts, and the rest after the last. However many captures go,
//! each site then polls at most two jobs, on at most four site threads in all. One capture sends at
//! a time while the one before only polls, which keeps the uplink to two sends. Each job reports
//! its end however it ends, panic included, so a batch never stays on preparing or sending. A site
//! that never said its outcome counts as failed ([`SendState::Died`]): its thread panicked, never
//! started, or the send itself panicked before its capture began. A send that panicked before
//! joining every site says so in [`Ended::Sent`]'s `died`. A site that said its outcome keeps it,
//! joined or not, so no site is counted twice.
//!
//! **Every report carries its batch's generation.** A start that is taken and a cancel that drops
//! something move it on, so the report of an upload the operator left behind changes nothing,
//! however late it comes. A start while sending and a cancel elsewhere change nothing: a front end
//! may cancel at every capture stop, and a send under way keeps its reports.
//!
//! **One prepare at a time.** Each prepare reads a whole capture and sorts it through SQLite's
//! temporary files, so a second at once would contend for the disk and the RAM over work the
//! operator left behind. A cancel, and a start that leaves an upload, set the live prepare's
//! cancel flag, which is also its [`Options::cancel`]: it stops the capture under way within
//! moments, skips the rest, and drops what it built. A start while that prepare lives queues its
//! job, which [`Batch::on_report`] hands back once the live one's report arrives, after what that
//! report carries is dropped. Waiting on the live prepare instead would hold the front end's loop
//! until the cancel lands. Every prepare reports once as it ends, panic included, so a queued job
//! is never stranded.
//!
//! **Nothing is sent without the operator's yes.** [`Stage::Confirming`] carries a ticket, and
//! [`Batch::confirm`] with that ticket is the only way to a [`SendJob`]. A ticket from another
//! confirm, or a confirm anywhere else, sends nothing. Each site's [`Consent`] is made inside
//! `confirm` and moved into the job, so no caller holds one it could reuse.
//!
//! **A cancel drops a prepare or the confirm; a stop ends a send before its next capture.** The
//! capture under way finishes, since a site's queue cannot be taken back, and so does every
//! follow already running. The rest are dropped, their files deleted, their sites
//! [`SendState::Stopped`] and the captures in [`Ended::Sent`]'s `unsent`. The next capture begins
//! as soon as every site of the one before has its data, so a stop during that capture's follow
//! leaves only the captures after the next. A stop is the operator's, so it sets no `died`.
//!
//! **Once every site has its data, the upload is sent** ([`Batch::sent`]): WiGLE's at its outcome,
//! WDGWars' once it queues the last part. What follows is WDGWars' job follow, up to two minutes a
//! part, with the data already at the site. A front end may then let the operator leave without
//! stopping anything: the follow runs to its end, records its result and reports as usual. An
//! earlier part's follow is not sent, since the next part has yet to go. With many captures the
//! upload is sent once the last capture's sites have their data, the earlier captures' follows
//! running beside it.
//!
//! **"All new" prepares every capture and asks once.** [`prepare`] decides what is new: a capture
//! with nothing new is left off the confirm and counted ([`all_new_summary`]). Nothing filters on
//! a capture's upload record first, so a capture uploaded once and grown since still goes. A
//! capture of test data, or one that cannot be read, is refused alone, and the rest go.
//!
//! Nothing here reaches a capture's engine. The store's WAL gives the read its snapshot, so a
//! running capture uploads as a finished one does.
//!
//! [`Batch`], [`Report`], [`Found`] and the jobs write `Debug` by hand, so no key and nothing of a
//! prepared upload is printed.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::thread::ScopedJoinHandle;

use wartui_core::store::UploadSite;

use super::{
    Consent, Endpoints, Missing, Options, Outcome, Prepare, Prepared, Progress, Refusal,
    SiteRefusal, involved, prepare, upload,
};
use crate::settings::{ApiKeys, excluded_ssid_bytes};

/// What to upload, and what with.
#[derive(Debug, Clone)]
pub struct Request {
    /// The captures, in the order they are sent. One unless `all_new`.
    pub captures: Vec<PathBuf>,
    /// The keys, read as the upload starts.
    pub keys: ApiKeys,
    /// The Wi-Fi SSIDs left out.
    pub excluded_ssids: Vec<String>,
    /// "All new": every capture's new rows, under one confirm.
    pub all_new: bool,
    /// Where the parts are built ([`Options::parts_dir`]).
    pub parts_dir: PathBuf,
    /// The front end's package version, which the CSV's header names ([`Options::app_version`]).
    pub version: String,
}

/// What preparing one capture found.
pub struct Found {
    /// The capture.
    pub path: PathBuf,
    /// Each site's outcome, or why the whole capture is refused.
    pub outcome: Result<Vec<(UploadSite, Prepare)>, Refusal>,
}

impl Found {
    /// Whether some site of it is ready.
    fn any_ready(&self) -> bool {
        self.outcome.as_ref().is_ok_and(|outcomes| any_ready(outcomes))
    }
}

impl std::fmt::Debug for Found {
    // By hand, so nothing of a prepared upload is printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let outcome = match self.outcome {
            Ok(_) => "prepared",
            Err(_) => "refused",
        };
        f.debug_struct("Found").field("path", &self.path).field("outcome", &outcome).finish()
    }
}

/// Where a batch stands.
#[derive(Debug)]
pub enum Stage {
    /// No upload yet, or one canceled.
    Idle,
    /// Its captures are being prepared.
    Preparing { all_new: bool },
    /// Some site of some capture is ready, and the operator is asked. `ticket` is what
    /// [`Batch::confirm`] takes.
    Confirming { ticket: u64, all_new: bool, found: Vec<Found> },
    /// The ready sites are being sent, each capture's in turn, and `failed` are those that failed
    /// so far.
    Sending { all_new: bool, sends: Vec<SiteSending>, failed: Vec<UploadSite> },
    /// It has ended.
    Ended(Ended),
}

impl Stage {
    /// Whether it is sending and every site has handed over all it will (the module's `//!`).
    #[must_use]
    pub fn sent(&self) -> bool {
        matches!(self, Self::Sending { sends, .. } if sends.iter().all(|send| send.sent))
    }
}

/// One ready site of one capture, as a send goes.
#[derive(Debug)]
pub struct SiteSending {
    /// The capture.
    pub capture: PathBuf,
    /// The site.
    pub site: UploadSite,
    /// Where its send stands.
    pub state: SendState,
    /// It has handed over everything it will: its last part is queued, or it has ended. Stays
    /// set as its job is followed.
    pub sent: bool,
}

/// Where one site's send stands.
#[derive(Debug)]
pub enum SendState {
    /// A later capture's, not yet begun: a file of `bytes` in all.
    Waiting { bytes: u64 },
    /// Its first part, of `parts`, a file of `bytes`, is going.
    Starting { parts: usize, bytes: u64 },
    /// It reported this.
    Going(Progress),
    /// It has ended.
    Done(Outcome),
    /// A stop left its capture unsent.
    Stopped,
    /// It never said its outcome: its thread panicked or never started, or the send panicked
    /// before its capture began. The site counts as failed.
    Died,
}

impl SendState {
    /// Whether a site at this state has handed over everything it will.
    fn sends_all(&self) -> bool {
        match self {
            Self::Going(Progress::Queued { n, of, .. }) => n == of,
            Self::Done(_) | Self::Stopped | Self::Died => true,
            Self::Waiting { .. } | Self::Starting { .. } | Self::Going(_) => false,
        }
    }
}

/// How a batch ended.
#[derive(Debug)]
pub enum Ended {
    /// No site has credentials; nothing was prepared.
    NoKeys,
    /// The prepare panicked.
    PrepareDied,
    /// No site of any capture is ready, for the reasons `found` gives.
    Nothing { all_new: bool, found: Vec<Found> },
    /// Every send has ended.
    Sent {
        all_new: bool,
        sends: Vec<SiteSending>,
        /// The sites that failed, each once: those that said so, and those [`SendState::Died`].
        failed: Vec<UploadSite>,
        /// The send panicked before it joined every site.
        died: bool,
        /// The captures a stop left.
        unsent: Vec<PathBuf>,
    },
}

/// What a report did to the batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reported {
    /// It was from an upload left behind, or changed nothing.
    Ignored,
    /// The stage changed.
    Changed,
    /// Every send has ended, with the `failed` sites, and the `unsent` captures a stop left.
    Finished { failed: Vec<UploadSite>, unsent: Vec<PathBuf> },
}

/// [`Batch::confirm`]'s refusal: the ticket is not the confirm's on show, or none is. Nothing was
/// sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stale;

/// What a job reports, for [`Batch::on_report`].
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
            Event::Site { .. } => "site",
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
    /// The prepare has ended: every capture, prepared, in the request's order, or `None` when it
    /// was canceled or panicked.
    Prepared(Option<Vec<Found>>),
    /// The site at `at` in [`Stage::Sending`]'s `sends` is now at `state`.
    Site { at: usize, state: SendState },
    /// `site`'s upload has ended in a failure.
    Failed(UploadSite),
    /// Every send has ended, or the send `died` before some site's did. `unsent` are the captures
    /// a stop left.
    Sent { died: bool, unsent: Vec<PathBuf> },
}

/// One prepare's work, for whichever thread the front end runs it on.
#[must_use = "a prepare job never run never reports, and its batch waits for it forever"]
pub struct PrepareJob {
    captures: Vec<PathBuf>,
    keys: ApiKeys,
    /// Carries `cancel`.
    options: Options,
    cancel: Arc<AtomicBool>,
    generation: u64,
}

impl std::fmt::Debug for PrepareJob {
    // By hand, so the keys are never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrepareJob")
            .field("captures", &self.captures.len())
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

impl PrepareJob {
    /// Prepare each capture in turn, blocking until the last is done or the batch cancels it,
    /// then call `report` once, with what it found, or with nothing when canceled. A panic still
    /// reports, with nothing.
    pub fn run(self, report: impl FnOnce(Report)) {
        let ended = PrepareEnded { report: Some(report), generation: self.generation, found: None };
        let found = self.prepare_each();
        ended.with(found);
    }

    /// Prepare each capture in turn, or `None` once canceled, dropping what was built. The
    /// options carry the same flag, which stops the capture under way.
    fn prepare_each(self) -> Option<Vec<Found>> {
        let Self { captures, keys, options, cancel, .. } = self;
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
}

/// One confirmed send's work, for whichever thread the front end runs it on.
#[must_use = "a send job never run never reports, and its batch stays on sending forever"]
pub struct SendJob {
    plan: Vec<CaptureSend>,
    endpoints: Endpoints,
    stop: Arc<AtomicBool>,
    generation: u64,
}

impl std::fmt::Debug for SendJob {
    // By hand, so nothing of a prepared upload is printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sites: usize = self.plan.iter().map(|capture| capture.sites.len()).sum();
        f.debug_struct("SendJob")
            .field("captures", &self.plan.len())
            .field("sites", &sites)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

/// One capture's ready sites, for [`SendJob::run`].
struct CaptureSend {
    db: PathBuf,
    sites: Vec<SiteSend>,
}

struct SiteSend {
    /// Its place in [`Stage::Sending`]'s `sends`.
    at: usize,
    site: UploadSite,
    prepared: Prepared,
    consent: Consent,
}

impl SendJob {
    /// Send each capture in turn, every ready site of one on a thread of its own. The next capture
    /// starts once every site of this one has queued its last part or ended, and the capture two
    /// back has ended; a WDGWars job's follow runs on beside it. Blocks until every send has
    /// ended. Reports each site's progress and outcome through `report`, from those threads too,
    /// then a last report however it ends. Once [`Batch::stop`] is called, the captures not yet
    /// started are dropped.
    pub fn run(self, report: impl Fn(Report) + Send + Sync) {
        let Self { plan, endpoints, stop, generation } = self;
        let say = |event| report(Report { generation, event });
        let sites: Vec<(usize, UploadSite)> = plan
            .iter()
            .flat_map(|capture| capture.sites.iter().map(|send| (send.at, send.site)))
            .collect();
        // Set once a site's outcome is said, indexed by `at`. Declared before `ended`, which
        // reads it as it drops.
        let site_ended: Vec<AtomicBool> = sites.iter().map(|_| AtomicBool::new(false)).collect();
        let mut ended = SendEnded {
            report: &report,
            generation,
            sites,
            site_ended: &site_ended,
            joined: 0,
            unsent: Vec::new(),
        };
        std::thread::scope(|scope| {
            // Each capture's site threads, oldest first, until joined.
            let mut running: VecDeque<Vec<SiteThread<'_>>> = VecDeque::new();
            let join = |threads: Vec<SiteThread<'_>>, joined: &mut usize| {
                for (site, at, thread) in threads {
                    join_site(thread, site, at, &site_ended[at], &report, generation);
                    *joined += 1;
                }
            };
            for CaptureSend { db, sites } in plan {
                // At most FOLLOWED earlier captures' follows run beside this one.
                while running.len() > FOLLOWED {
                    join(running.pop_front().unwrap_or_default(), &mut ended.joined);
                }
                if stop.load(Ordering::Relaxed) {
                    for send in sites {
                        say(Event::Site { at: send.at, state: SendState::Stopped });
                        site_ended[send.at].store(true, Ordering::Relaxed);
                        ended.joined += 1;
                    }
                    ended.unsent.push(db);
                    continue;
                }
                // Each site holds a sender until it has handed over all it will. Nothing is sent
                // on it: `recv` returns once every sender has dropped, a panic's unwind included.
                let (handing, handed) = channel::<()>();
                let mut threads = Vec::new();
                for SiteSend { at, site, prepared, consent } in sites {
                    say(Event::Site { at, state: starting(&prepared) });
                    let (db, endpoints, report) = (db.clone(), &endpoints, &report);
                    let site_ended = &site_ended[at];
                    let handing = handing.clone();
                    let thread = scope.spawn(move || {
                        let mut handing = Some(handing);
                        let say = |event| report(Report { generation, event });
                        let outcome = upload(prepared, consent, &db, endpoints, |progress| {
                            let last =
                                matches!(progress, Progress::Queued { n, of, .. } if n == of);
                            say(Event::Site { at, state: SendState::Going(progress) });
                            if last {
                                handing = None;
                            }
                        });
                        if outcome.failed() {
                            say(Event::Failed(site));
                        }
                        say(Event::Site { at, state: SendState::Done(outcome) });
                        site_ended.store(true, Ordering::Relaxed);
                    });
                    threads.push((site, at, thread));
                }
                running.push_back(threads);
                drop(handing);
                let _ = handed.recv();
            }
            for threads in running {
                join(threads, &mut ended.joined);
            }
        });
    }
}

/// How many earlier captures' sites may still run, following their jobs, beside the capture being
/// sent (the module's `//!`). One keeps the polls to a pair per site, however many captures go.
const FOLLOWED: usize = 1;

/// A site's send of one capture, on a thread of its own.
type SiteThread<'scope> = (UploadSite, usize, ScopedJoinHandle<'scope, ()>);

/// A site's state as its first part goes.
fn starting(prepared: &Prepared) -> SendState {
    let bytes = prepared.parts().first().map_or(0, |part| part.file_bytes());
    SendState::Starting { parts: prepared.parts().len(), bytes }
}

/// Wait for `site`'s send, at `at`. One that panicked before it said its outcome is counted failed
/// and its state says so, and `ended` is set; the next capture still goes. Joined here, so the
/// scope does not panic too.
fn join_site(
    thread: ScopedJoinHandle<'_, ()>,
    site: UploadSite,
    at: usize,
    ended: &AtomicBool,
    report: &impl Fn(Report),
    generation: u64,
) {
    if thread.join().is_err() && !ended.swap(true, Ordering::Relaxed) {
        report(Report { generation, event: Event::Failed(site) });
        report(Report { generation, event: Event::Site { at, state: SendState::Died } });
    }
}

/// Makes a prepare's one report as it ends, however it ends.
struct PrepareEnded<F: FnOnce(Report)> {
    report: Option<F>,
    generation: u64,
    /// What it prepared, or `None` when canceled or unfinished.
    found: Option<Vec<Found>>,
}

impl<F: FnOnce(Report)> PrepareEnded<F> {
    /// Report `found`.
    fn with(mut self, found: Option<Vec<Found>>) {
        self.found = found;
    }
}

impl<F: FnOnce(Report)> Drop for PrepareEnded<F> {
    fn drop(&mut self) {
        if let Some(report) = self.report.take() {
            report(Report {
                generation: self.generation,
                event: Event::Prepared(self.found.take()),
            });
        }
    }
}

/// Makes a send's last report as it ends, however it ends.
struct SendEnded<'a, F: Fn(Report)> {
    report: &'a F,
    generation: u64,
    /// Every ready site and its `at`, in the order the send joins them.
    sites: Vec<(usize, UploadSite)>,
    /// Whether each site, by `at`, has said its outcome.
    site_ended: &'a [AtomicBool],
    /// How many of `sites` it has joined.
    joined: usize,
    /// The captures a stop left unsent.
    unsent: Vec<PathBuf>,
}

impl<F: Fn(Report)> Drop for SendEnded<'_, F> {
    // A site that has not said its outcome never will: its thread never started, or the send
    // panicked before its capture began. It counts as failed. One that said it, joined or not, is
    // left as it said. The scope has joined every site thread before this runs, so each flag is
    // final. The send `died` when it did not join every site.
    fn drop(&mut self) {
        let generation = self.generation;
        for &(at, site) in &self.sites {
            if !self.site_ended.get(at).is_some_and(|ended| ended.load(Ordering::Relaxed)) {
                (self.report)(Report { generation, event: Event::Failed(site) });
                let state = SendState::Died;
                (self.report)(Report { generation, event: Event::Site { at, state } });
            }
        }
        let died = self.joined < self.sites.len();
        let event = Event::Sent { died, unsent: std::mem::take(&mut self.unsent) };
        (self.report)(Report { generation, event });
    }
}

/// The upload under way, or how the last one ended.
pub struct Batch {
    endpoints: Endpoints,
    generation: u64,
    stage: Stage,
    /// The live prepare's cancel flag, until its report arrives.
    preparing: Option<Arc<AtomicBool>>,
    /// A prepare waiting for the live one to end.
    queued: Option<PrepareJob>,
    /// The send's stop flag, until its last report arrives.
    sending: Option<Arc<AtomicBool>>,
}

impl std::fmt::Debug for Batch {
    // By hand, so the keys in a prepared upload are never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let stage = match self.stage {
            Stage::Idle => "idle",
            Stage::Preparing { .. } => "preparing",
            Stage::Confirming { .. } => "confirming",
            Stage::Sending { .. } => "sending",
            Stage::Ended(_) => "ended",
        };
        f.debug_struct("Batch").field("stage", &stage).finish_non_exhaustive()
    }
}

impl Batch {
    /// No upload yet. Sends go to `endpoints`: [`Endpoints::live`] for a shipped front end, a
    /// local listener's in a test.
    #[must_use]
    pub fn new(endpoints: Endpoints) -> Self {
        Self {
            endpoints,
            generation: 0,
            stage: Stage::Idle,
            preparing: None,
            queued: None,
            sending: None,
        }
    }

    /// Where it stands.
    #[must_use]
    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// Whether an upload is preparing, asking or sending.
    #[must_use]
    pub fn under_way(&self) -> bool {
        matches!(
            self.stage,
            Stage::Preparing { .. } | Stage::Confirming { .. } | Stage::Sending { .. }
        )
    }

    /// Whether it is sending and every site has its data (the module's `//!`).
    #[must_use]
    pub fn sent(&self) -> bool {
        self.stage.sent()
    }

    /// Whether a prepare lives: its report has not arrived.
    #[must_use]
    pub fn prepare_lives(&self) -> bool {
        self.preparing.is_some()
    }

    /// Start preparing `request`, leaving any upload not yet sent. `None` when nothing is to run
    /// now: no site has keys ([`Ended::NoKeys`]), a send is under way, which keeps its account, or
    /// a prepare still lives, which this one waits for (the module's `//!`).
    pub fn start(&mut self, request: Request) -> Option<PrepareJob> {
        if matches!(self.stage, Stage::Sending { .. }) {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.stop_preparing();
        // What a confirm holds, and its files, go before a new prepare builds.
        self.stage = Stage::Idle;
        let Request { captures, keys, excluded_ssids, all_new, parts_dir, version } = request;
        if involved(&keys).is_empty() {
            self.stage = Stage::Ended(Ended::NoKeys);
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let options = Options {
            excluded_ssids: excluded_ssid_bytes(&excluded_ssids).collect(),
            cancel: Some(Arc::clone(&cancel)),
            ..Options::new(version, parts_dir)
        };
        let job = PrepareJob { captures, keys, options, cancel, generation: self.generation };
        self.stage = Stage::Preparing { all_new };
        if self.preparing.is_some() {
            self.queued = Some(job);
            return None;
        }
        Some(self.hand_out(job))
    }

    /// `job`, now the live prepare.
    fn hand_out(&mut self, job: PrepareJob) -> PrepareJob {
        self.preparing = Some(Arc::clone(&job.cancel));
        job
    }

    /// Tell the live prepare to stop, and drop the one waiting for it.
    fn stop_preparing(&mut self) {
        if let Some(cancel) = &self.preparing {
            cancel.store(true, Ordering::Relaxed);
        }
        self.queued = None;
    }

    /// Take a job's report. One from another generation is ignored. The second value is the
    /// prepare that waited for the one that just ended, for the front end to run.
    #[must_use = "a released prepare job never run never reports, and its batch waits forever"]
    pub fn on_report(&mut self, report: Report) -> (Reported, Option<PrepareJob>) {
        // Whatever its generation, a prepare's report says it has ended.
        let prepare_ended = matches!(report.event, Event::Prepared(_));
        if report.generation != self.generation {
            // Dropped first, so its files leave the disk before a waiting prepare builds.
            drop(report);
            return (Reported::Ignored, self.released(prepare_ended));
        }
        let released = self.released(prepare_ended);
        (self.take(report.event), released)
    }

    /// The live prepare has ended, when `ended`: the one waiting for it.
    fn released(&mut self, ended: bool) -> Option<PrepareJob> {
        if !ended {
            return None;
        }
        self.preparing = None;
        let job = self.queued.take()?;
        Some(self.hand_out(job))
    }

    /// Apply this generation's `event`.
    fn take(&mut self, event: Event) -> Reported {
        match (&mut self.stage, event) {
            (Stage::Preparing { all_new }, Event::Prepared(Some(found))) => {
                let all_new = *all_new;
                self.stage = if found.iter().any(Found::any_ready) {
                    Stage::Confirming { ticket: self.generation, all_new, found }
                } else {
                    Stage::Ended(Ended::Nothing { all_new, found })
                };
            }
            // Its own generation's prepare is never canceled, so it panicked.
            (Stage::Preparing { .. }, Event::Prepared(None)) => {
                self.stage = Stage::Ended(Ended::PrepareDied);
            }
            (Stage::Sending { sends, .. }, Event::Site { at, state }) => {
                if let Some(send) = sends.get_mut(at) {
                    send.sent |= state.sends_all();
                    send.state = state;
                }
            }
            (Stage::Sending { failed, .. }, Event::Failed(site)) => {
                failed.push(site);
                return Reported::Ignored;
            }
            (Stage::Sending { all_new, sends, failed }, Event::Sent { died, unsent }) => {
                let (all_new, sends, failed) =
                    (*all_new, std::mem::take(sends), std::mem::take(failed));
                let finished =
                    Reported::Finished { failed: failed.clone(), unsent: unsent.clone() };
                self.stage = Stage::Ended(Ended::Sent { all_new, sends, failed, died, unsent });
                self.sending = None;
                return finished;
            }
            _ => return Reported::Ignored,
        }
        Reported::Changed
    }

    /// The operator's yes to the confirm that showed `ticket`: consent to each ready site's upload
    /// and hand back the send, for the front end to run.
    ///
    /// # Errors
    /// [`Stale`] when no confirm is on show or its ticket is another; nothing changes.
    pub fn confirm(&mut self, ticket: u64) -> Result<SendJob, Stale> {
        let stage = std::mem::replace(&mut self.stage, Stage::Idle);
        let Stage::Confirming { ticket: shown, all_new, found } = stage else {
            self.stage = stage;
            return Err(Stale);
        };
        if shown != ticket {
            self.stage = Stage::Confirming { ticket: shown, all_new, found };
            return Err(Stale);
        }
        let mut sends = Vec::new();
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
            let first = plan.is_empty();
            let mut sites = Vec::with_capacity(ready.len());
            for (site, prepared) in ready {
                let state = if first {
                    starting(&prepared)
                } else {
                    SendState::Waiting { bytes: prepared.file_bytes() }
                };
                sites.push(SiteSend {
                    at: sends.len(),
                    site,
                    // The operator's yes, made here, for this upload alone.
                    consent: Consent::to(&prepared),
                    prepared,
                });
                sends.push(SiteSending { capture: path.clone(), site, state, sent: false });
            }
            plan.push(CaptureSend { db: path, sites });
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.sending = Some(Arc::clone(&stop));
        self.stage = Stage::Sending { all_new, sends, failed: Vec::new() };
        Ok(SendJob { plan, endpoints: self.endpoints.clone(), stop, generation: self.generation })
    }

    /// Stop the send before its next capture, dropping the rest (the module's `//!`). Anywhere
    /// else, does nothing.
    pub fn stop(&self) {
        if let Some(stop) = &self.sending {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// Drop the upload if it is preparing or asking, sending nothing. Anywhere else, does nothing.
    pub fn cancel(&mut self) {
        if matches!(self.stage, Stage::Preparing { .. } | Stage::Confirming { .. }) {
            self.generation = self.generation.wrapping_add(1);
            self.stop_preparing();
            self.stage = Stage::Idle;
        }
    }

    /// Exit: [`Batch::cancel`], tell the live prepare to stop, and drop the one waiting for it.
    /// Returns whether that prepare lives: its report, which [`Batch::on_report`] takes, comes
    /// once it has deleted what it built.
    pub fn cancel_prepare(&mut self) -> bool {
        self.cancel();
        self.stop_preparing();
        self.prepare_lives()
    }
}

/// Whether some site in `outcomes` is ready.
fn any_ready(outcomes: &[(UploadSite, Prepare)]) -> bool {
    outcomes.iter().any(|(_, outcome)| matches!(outcome, Prepare::Ready(_)))
}

/// What "all new" found, for a front end to word.
#[derive(Debug)]
pub struct AllNew<'a> {
    /// The captures with a site ready, in order.
    pub ready: Vec<&'a Found>,
    /// The captures left off for having nothing new: no site ready, and some site with nothing
    /// new or no rows.
    pub up_to_date: usize,
    /// The captures of test data, which a front end folds into one line.
    pub test_data: usize,
    /// Every other capture refused whole, and why.
    pub refused: Vec<(&'a Path, &'a Refusal)>,
    /// Each site's missing key, once: it is the same for every capture.
    pub missing: Vec<(UploadSite, Missing)>,
}

/// Sort what "all new" found by what a front end says of it.
#[must_use]
pub fn all_new_summary(found: &[Found]) -> AllNew<'_> {
    let mut summary = AllNew {
        ready: Vec::new(),
        up_to_date: 0,
        test_data: 0,
        refused: Vec::new(),
        missing: Vec::new(),
    };
    for each in found {
        let outcomes = match &each.outcome {
            Err(Refusal::TestData) => {
                summary.test_data += 1;
                continue;
            }
            Err(refusal) => {
                summary.refused.push((&each.path, refusal));
                continue;
            }
            Ok(outcomes) => outcomes,
        };
        for (site, outcome) in outcomes {
            if let Prepare::Refused(SiteRefusal::Missing(lack)) = outcome
                && !summary.missing.iter().any(|(listed, _)| listed == site)
            {
                summary.missing.push((*site, *lack));
            }
        }
        if any_ready(outcomes) {
            summary.ready.push(each);
        } else if outcomes
            .iter()
            .any(|(_, outcome)| matches!(outcome, Prepare::NothingNew { .. } | Prepare::NoRows(_)))
        {
            summary.up_to_date += 1;
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;

    use wartui_core::export::ExportSummary;

    use super::*;
    use crate::upload::testing::{part, prepared};
    use crate::upload::{PartOutcome, wdgwars, wigle};

    /// A local server for a site the test should never reach.
    const NOWHERE: &str = "http://127.0.0.1:9";

    fn nowhere() -> Endpoints {
        Endpoints { wdgwars: NOWHERE.to_owned(), wigle: NOWHERE.to_owned() }
    }

    fn keys() -> ApiKeys {
        ApiKeys {
            wigle_name: "AIDexamplename".to_owned(),
            wigle_token: "token".to_owned(),
            ..ApiKeys::default()
        }
    }

    fn job(captures: usize) -> PrepareJob {
        let cancel = Arc::new(AtomicBool::new(false));
        PrepareJob {
            captures: (0..captures).map(|i| PathBuf::from(format!("absent-{i}.db"))).collect(),
            keys: keys(),
            options: Options {
                cancel: Some(Arc::clone(&cancel)),
                ..Options::new("0.0.0", std::env::temp_dir())
            },
            cancel,
            generation: 0,
        }
    }

    fn request() -> Request {
        Request {
            captures: vec![PathBuf::from("absent.db")],
            keys: keys(),
            excluded_ssids: Vec::new(),
            all_new: false,
            parts_dir: std::env::temp_dir(),
            version: "0.0.0".to_owned(),
        }
    }

    /// Reports onto `tx`, as a front end's channel takes them.
    fn reporter(tx: &Sender<Report>) -> impl Fn(Report) + Send + Sync + 'static {
        let tx = tx.clone();
        move |report| {
            let _ = tx.send(report);
        }
    }

    fn spawn(job: PrepareJob, tx: &Sender<Report>) {
        let report = reporter(tx);
        std::thread::spawn(move || job.run(report));
    }

    fn next(rx: &Receiver<Report>) -> Report {
        rx.recv_timeout(Duration::from_secs(10)).expect("no report")
    }

    #[test]
    fn upload_batch_prepare_each_stops_before_next_capture_when_canceled() {
        let job = job(5);
        job.cancel.store(true, Ordering::Relaxed);
        assert!(job.prepare_each().is_none());
    }

    #[test]
    fn upload_batch_prepare_each_prepares_every_capture_when_not_canceled() {
        let found = job(3).prepare_each().expect("prepared");
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn upload_batch_cancel_prepare_reports_thread_live_until_its_report_arrives() {
        let (tx, rx) = channel();
        let mut batch = Batch::new(nowhere());
        assert!(!batch.cancel_prepare(), "no prepare yet");
        let job = batch.start(request()).expect("a prepare");
        let flag = batch.preparing.clone().expect("a live prepare");
        assert!(batch.cancel_prepare());
        assert!(flag.load(Ordering::Relaxed), "the prepare was not told");
        assert!(!batch.under_way());
        spawn(job, &tx);
        // Its report says it has ended, and changes no stage.
        let (reported, released) = batch.on_report(next(&rx));
        assert_eq!(reported, Reported::Ignored);
        assert!(released.is_none());
        assert!(!batch.prepare_lives());
        assert!(!batch.cancel_prepare());
    }

    #[test]
    fn upload_batch_queues_start_when_earlier_prepare_lives() {
        let (tx, rx) = channel();
        let mut batch = Batch::new(nowhere());
        let first_job = batch.start(request()).expect("a prepare");
        let first = batch.preparing.clone().expect("a live prepare");
        batch.cancel();
        assert!(first.load(Ordering::Relaxed), "the canceled prepare was not told");
        assert!(batch.start(request()).is_none(), "handed out beside a live prepare");
        // Its report has not arrived, so it still counts as alive.
        assert!(batch.queued.is_some());
        assert!(Arc::ptr_eq(batch.preparing.as_ref().unwrap(), &first));

        spawn(first_job, &tx);
        let (reported, released) = batch.on_report(next(&rx));
        assert_eq!(reported, Reported::Ignored);
        let second = released.expect("the waiting prepare");
        assert!(batch.queued.is_none());
        assert!(!Arc::ptr_eq(batch.preparing.as_ref().unwrap(), &first));
        assert!(matches!(batch.stage(), Stage::Preparing { .. }), "{batch:?}");
        spawn(second, &tx);
        assert_eq!(batch.on_report(next(&rx)).0, Reported::Changed);
        let Stage::Ended(Ended::Nothing { found, .. }) = batch.stage() else {
            panic!("not ended with nothing: {batch:?}");
        };
        assert!(matches!(found[0].outcome, Err(Refusal::Unopened(_))), "{found:?}");
        assert!(batch.preparing.is_none());
    }

    #[test]
    fn upload_batch_ends_with_prepare_died_when_prepare_panicked() {
        let (tx, rx) = channel();
        let mut batch = Batch::new(nowhere());
        batch.stage = Stage::Preparing { all_new: false };
        let ended =
            PrepareEnded { report: Some(reporter(&tx)), generation: batch.generation, found: None };
        let _ = std::thread::spawn(move || {
            let _ended = ended;
            panic!("prepare");
        })
        .join();
        assert_eq!(batch.on_report(next(&rx)).0, Reported::Changed);
        assert!(matches!(batch.stage(), Stage::Ended(Ended::PrepareDied)), "{batch:?}");
    }

    /// A batch sending one capture to both sites, as a confirm leaves it.
    fn sending_both() -> Batch {
        let mut batch = Batch::new(nowhere());
        let sending = |site| SiteSending {
            capture: PathBuf::from("absent.db"),
            site,
            state: SendState::Starting { parts: 1, bytes: 9 },
            sent: false,
        };
        let sends = vec![sending(UploadSite::Wdgwars), sending(UploadSite::Wigle)];
        batch.stage = Stage::Sending { all_new: false, sends, failed: Vec::new() };
        batch
    }

    /// Every report on `rx` so far, through `batch`, and the finish if one came.
    fn take_all(batch: &mut Batch, rx: &Receiver<Report>) -> Option<Reported> {
        let mut finished = None;
        while let Ok(report) = rx.try_recv() {
            let (reported, _) = batch.on_report(report);
            if matches!(reported, Reported::Finished { .. }) {
                finished = Some(reported);
            }
        }
        finished
    }

    /// `batch` takes the report that the site at `at` is now at `state`.
    fn site_at(batch: &mut Batch, at: usize, state: SendState) {
        let report = Report { generation: batch.generation, event: Event::Site { at, state } };
        assert_eq!(batch.on_report(report).0, Reported::Changed);
    }

    fn wigle_done() -> SendState {
        let queued = wigle::Queued { trans_id: "1".to_owned(), warning: None };
        let part = PartOutcome::Wigle { queued, unrecorded: None };
        SendState::Done(Outcome { parts: 1, attempted: vec![part] })
    }

    fn queued(n: usize, of: usize) -> SendState {
        SendState::Going(Progress::Queued { job: 42, n, of })
    }

    #[test]
    fn upload_batch_is_sent_when_every_site_has_its_last_part() {
        let mut batch = sending_both();
        assert!(!batch.sent());
        site_at(&mut batch, 1, wigle_done());
        assert!(!batch.sent(), "WDGWars has yet to queue");
        site_at(&mut batch, 0, queued(1, 1));
        assert!(batch.sent());
        // The job's follow keeps it sent.
        let state = wdgwars::JobState::Processing;
        site_at(&mut batch, 0, SendState::Going(Progress::State { job: 42, state }));
        assert!(batch.sent());
    }

    #[test]
    fn upload_batch_is_not_sent_when_split_upload_follows_earlier_part() {
        let mut batch = sending_both();
        site_at(&mut batch, 1, wigle_done());
        site_at(&mut batch, 0, queued(1, 2));
        assert!(!batch.sent(), "the second part has yet to go");
        let state = wdgwars::JobState::Processing;
        site_at(&mut batch, 0, SendState::Going(Progress::State { job: 42, state }));
        assert!(!batch.sent());
        site_at(&mut batch, 0, SendState::Going(Progress::Part { n: 2, of: 2, bytes: 9 }));
        assert!(!batch.sent());
        site_at(&mut batch, 0, queued(2, 2));
        assert!(batch.sent());
    }

    #[test]
    fn upload_batch_is_not_sent_when_later_capture_waits() {
        let mut batch = sending_both();
        let Stage::Sending { sends, .. } = &mut batch.stage else { unreachable!() };
        sends[1].capture = PathBuf::from("later.db");
        sends[1].state = SendState::Waiting { bytes: 9 };
        site_at(&mut batch, 0, queued(1, 1));
        assert!(!batch.sent(), "the later capture has yet to go");
    }

    #[test]
    fn upload_batch_is_not_sent_when_not_sending() {
        let mut batch = Batch::new(nowhere());
        assert!(!batch.sent());
        batch.stage = Stage::Confirming { ticket: 0, all_new: false, found: Vec::new() };
        assert!(!batch.sent());
        let mut batch = sending_both();
        site_at(&mut batch, 0, queued(1, 1));
        site_at(&mut batch, 1, wigle_done());
        assert!(batch.sent());
        let event = Event::Sent { died: false, unsent: Vec::new() };
        let (reported, _) = batch.on_report(Report { generation: batch.generation, event });
        assert!(matches!(reported, Reported::Finished { .. }));
        assert!(!batch.sent(), "an ended upload is no longer sending");
    }

    #[test]
    fn upload_batch_ends_died_when_send_panicked() {
        let (tx, rx) = channel();
        let mut batch = sending_both();
        let report = reporter(&tx);
        // The send panicked before joining either site. WDGWars' thread had said its outcome;
        // WiGLE's never did.
        let site_ended = [AtomicBool::new(true), AtomicBool::new(false)];
        let sites = vec![(0, UploadSite::Wdgwars), (1, UploadSite::Wigle)];
        let ended = SendEnded {
            report: &report,
            generation: batch.generation,
            sites,
            site_ended: &site_ended,
            joined: 0,
            unsent: Vec::new(),
        };
        std::thread::scope(|scope| {
            let _ = scope
                .spawn(move || {
                    let _ended = ended;
                    panic!("send");
                })
                .join();
        });
        let finished = Reported::Finished { failed: vec![UploadSite::Wigle], unsent: Vec::new() };
        assert_eq!(take_all(&mut batch, &rx), Some(finished));
        assert!(!batch.under_way());
        let Stage::Ended(Ended::Sent { died, failed, sends, .. }) = batch.stage() else {
            panic!("not sent: {batch:?}");
        };
        assert!(died);
        assert_eq!(failed, &[UploadSite::Wigle], "a site counted twice or a success counted");
        assert!(matches!(sends[0].state, SendState::Starting { .. }), "{sends:?}");
        assert!(matches!(sends[1].state, SendState::Died), "{sends:?}");
    }

    #[test]
    fn upload_batch_ends_not_died_when_every_site_joined() {
        let (tx, rx) = channel();
        let mut batch = sending_both();
        let report = reporter(&tx);
        let site_ended = [AtomicBool::new(true), AtomicBool::new(true)];
        let sites = vec![(0, UploadSite::Wdgwars), (1, UploadSite::Wigle)];
        drop(SendEnded {
            report: &report,
            generation: batch.generation,
            sites,
            site_ended: &site_ended,
            joined: 2,
            unsent: Vec::new(),
        });
        let finished = Reported::Finished { failed: Vec::new(), unsent: Vec::new() };
        assert_eq!(take_all(&mut batch, &rx), Some(finished));
        assert!(
            matches!(batch.stage(), Stage::Ended(Ended::Sent { died: false, .. })),
            "{batch:?}"
        );
    }

    #[test]
    fn upload_batch_join_site_counts_site_failed_when_its_thread_panicked() {
        let (tx, rx) = channel();
        let report = reporter(&tx);
        let ended = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let thread = scope.spawn(|| panic!("send"));
            join_site(thread, UploadSite::Wigle, 3, &ended, &report, 7);
        });
        assert!(ended.load(Ordering::Relaxed), "its outcome was not marked said");
        let failed = next(&rx);
        assert!(matches!(failed.event, Event::Failed(UploadSite::Wigle)), "{failed:?}");
        let died = next(&rx);
        assert_eq!(died.generation, 7);
        assert!(matches!(died.event, Event::Site { at: 3, state: SendState::Died }), "{died:?}");
    }

    #[test]
    fn upload_batch_sets_no_died_flag_when_operator_stops() {
        let (tx, rx) = channel();
        let rows = ExportSummary { rows: 2, last_id: Some(2), ..ExportSummary::default() };
        let ready = |site| {
            let prepared = prepared(site, vec![part(9, 9, rows.clone())], None);
            Ok(vec![(site, Prepare::Ready(prepared))])
        };
        let (first, second) = (PathBuf::from("first.db"), PathBuf::from("second.db"));
        let found = vec![
            Found { path: first.clone(), outcome: ready(UploadSite::Wigle) },
            Found { path: second.clone(), outcome: ready(UploadSite::Wigle) },
        ];
        let mut batch = Batch::new(nowhere());
        batch.stage = Stage::Confirming { ticket: batch.generation, all_new: true, found };
        let job = batch.confirm(batch.generation).expect("the confirm on show");
        // The operator's stop, before the first capture began.
        batch.stop();
        job.run(reporter(&tx));

        let finished = take_all(&mut batch, &rx);
        let unsent = vec![first, second];
        assert_eq!(
            finished,
            Some(Reported::Finished { failed: Vec::new(), unsent: unsent.clone() })
        );
        let Stage::Ended(Ended::Sent { died, sends, unsent: left, .. }) = batch.stage() else {
            panic!("not sent: {batch:?}");
        };
        assert!(!died, "an operator's stop read as a fault");
        assert_eq!(left, &unsent);
        assert!(sends.iter().all(|send| matches!(send.state, SendState::Stopped)), "{sends:?}");
    }
}
