//! Uploading captures from the Pager: one capture, or every capture's new rows ("Upload all new").
//!
//! The steps are `wartui upload`'s own, [`wartui_app::upload`]'s `prepare` and `upload`, run on
//! threads as the terminal view's `u` runs them (`crates/wartui/src/tui/upload.rs`), so the loop
//! keeps drawing. One thread prepares each capture in turn, since building a body reads the whole
//! capture. After A, an orchestrating thread takes the captures in list order, one after another;
//! for each, every ready site sends on a thread of its own, because a send takes as long as the
//! uplink and the two end separately, and the orchestrator joins them before the next capture.
//! One capture at a time keeps the uplink to two sends and the page's lines in order. Each thread
//! reports over the loop's unbounded channel, whose `send` needs no runtime.
//!
//! **Every report carries its upload's generation.** A start or a cancel moves it on, so the
//! report of an upload the operator left behind changes nothing, however late it comes.
//!
//! **Nothing is sent until A on the confirm**, where each site's [`Consent`] is made. B there
//! drops what was prepared. Once sending, nothing stops it: a site's queue cannot be taken back,
//! and a send abandoned at exit leaves nothing queued, as the terminal's does.
//!
//! **"Upload all new" asks once for every capture.** A capture with nothing new is left off the
//! confirm. Captures of test data, which a `--sim` run leaves in the loot, fold into one line
//! rather than refuse the batch, and a capture that cannot be read is named and the rest go. A
//! site's missing key is the same for every capture, so it is said once.
//!
//! Nothing here reaches the capture's engine. The store's WAL gives the read its snapshot, so a
//! running capture uploads as a finished one does.

use std::path::PathBuf;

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
}

/// What a report did to the upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reported {
    /// It was from an upload left behind, or changed nothing.
    Ignored,
    /// The page changed.
    Changed,
    /// Every send has ended, with these sites failed.
    Finished(Vec<UploadSite>),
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
            Event::Prepared(_) => "prepared",
            Event::Line { .. } => "line",
            Event::Failed(_) => "failed",
            Event::Sent => "sent",
        };
        f.debug_struct("Report")
            .field("generation", &self.generation)
            .field("event", &event)
            .finish()
    }
}

enum Event {
    /// Every capture, prepared, in the request's order.
    Prepared(Vec<Found>),
    /// The sending page's line `at` now reads `line`.
    Line { at: usize, line: (String, Tone) },
    /// `site`'s upload has ended in a failure.
    Failed(UploadSite),
    /// Every send has ended.
    Sent,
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
    /// The sending page's lines, each replaced as its site reports, and the sites that failed.
    Sending(Vec<(String, Tone)>, Vec<UploadSite>),
    Ended(Page),
}

/// One capture's ready sites, for the orchestrator.
struct CaptureSend {
    db: PathBuf,
    sites: Vec<SiteSend>,
}

struct SiteSend {
    /// Its line on the sending page.
    at: usize,
    site: UploadSite,
    prepared: Prepared,
    consent: Consent,
}

/// The upload under way, or the last one's page.
pub struct Upload {
    endpoints: Endpoints,
    tx: UnboundedSender<Report>,
    generation: u64,
    stage: Stage,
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
        Self { endpoints, tx, generation: 0, stage: Stage::Idle }
    }

    /// Whether an upload is preparing, asking or sending.
    #[must_use]
    pub fn under_way(&self) -> bool {
        matches!(self.stage, Stage::Preparing(_) | Stage::Confirming(..) | Stage::Sending(..))
    }

    /// Start preparing `request`, leaving any upload not yet sent. While one is sending this does
    /// nothing, so its page keeps its account.
    pub fn start(&mut self, request: Request) {
        if matches!(self.stage, Stage::Sending(..)) {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let Request { captures, keys, excluded_ssids, config, all_new } = request;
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
            ..Options::new(env!("CARGO_PKG_VERSION"))
        };
        let (tx, generation) = (self.tx.clone(), self.generation);
        std::thread::spawn(move || {
            let found = captures
                .into_iter()
                .map(|path| {
                    let outcome = prepare(&keys, &path, &options);
                    Found { path, outcome }
                })
                .collect();
            let _ = tx.send(Report { generation, event: Event::Prepared(found) });
        });
        self.stage = Stage::Preparing(Context { config, all_new });
    }

    /// Take a thread's report. One from another generation is dropped.
    pub fn on_report(&mut self, report: Report) -> Reported {
        if report.generation != self.generation {
            return Reported::Ignored;
        }
        match (&mut self.stage, report.event) {
            (Stage::Preparing(context), Event::Prepared(found)) => {
                let context = context.clone();
                self.stage = prepared(context, found);
            }
            (Stage::Sending(lines, _), Event::Line { at, line }) => {
                if let Some(slot) = lines.get_mut(at) {
                    *slot = line;
                }
            }
            (Stage::Sending(_, failed), Event::Failed(site)) => {
                failed.push(site);
                return Reported::Ignored;
            }
            (Stage::Sending(lines, failed), Event::Sent) => {
                let (lines, failed) = (std::mem::take(lines), std::mem::take(failed));
                self.stage = Stage::Ended(Page {
                    title: words::SENT_TITLE.to_owned(),
                    lines,
                    stage: PageStage::Ended,
                });
                return Reported::Finished(failed);
            }
            _ => return Reported::Ignored,
        }
        Reported::Changed
    }

    /// A on the confirm: consent to each ready site's upload, then send them. Anywhere else, does
    /// nothing.
    pub fn send(&mut self) {
        let Stage::Confirming(context, found) = std::mem::replace(&mut self.stage, Stage::Idle)
        else {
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
                lines.push((words::capture_date(&path), Tone::Text));
            }
            let first = plan.is_empty();
            let mut sites = Vec::new();
            for (site, prepared) in ready {
                let bytes = prepared.file_bytes();
                let line =
                    if first { words::sending(site, bytes) } else { words::waiting(site, bytes) };
                sites.push(SiteSend {
                    at: lines.len(),
                    site,
                    // The operator's A, made here, for this upload alone.
                    consent: Consent::to(&prepared),
                    prepared,
                });
                lines.push((line, Tone::Text));
            }
            plan.push(CaptureSend { db: path, sites });
        }
        let (tx, generation, endpoints) =
            (self.tx.clone(), self.generation, self.endpoints.clone());
        std::thread::spawn(move || orchestrate(plan, &tx, generation, &endpoints));
        self.stage = Stage::Sending(lines, Vec::new());
    }

    /// B while preparing or on the confirm, or the capture stopping: drop the upload, sending
    /// nothing. Anywhere else, does nothing.
    pub fn cancel(&mut self) {
        if matches!(self.stage, Stage::Preparing(_) | Stage::Confirming(..)) {
            self.generation = self.generation.wrapping_add(1);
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
            Stage::Sending(lines, _) => Page {
                title: words::SENDING_TITLE.to_owned(),
                lines: lines.clone(),
                stage: PageStage::Sending,
            },
            Stage::Ended(page) => page.clone(),
        }
    }
}

/// Send each capture in `plan` in turn, every ready site of one at once, then say all have ended.
fn orchestrate(
    plan: Vec<CaptureSend>,
    tx: &UnboundedSender<Report>,
    generation: u64,
    endpoints: &Endpoints,
) {
    let say = |at, line| {
        let _ = tx.send(Report { generation, event: Event::Line { at, line } });
    };
    for CaptureSend { db, sites } in plan {
        let threads: Vec<_> = sites
            .into_iter()
            .map(|SiteSend { at, site, prepared, consent }| {
                say(at, (words::sending(site, prepared.file_bytes()), Tone::Text));
                let (tx, db, endpoints) = (tx.clone(), db.clone(), endpoints.clone());
                std::thread::spawn(move || {
                    let say = |line| {
                        let _ = tx.send(Report { generation, event: Event::Line { at, line } });
                    };
                    let outcome = upload(&prepared, consent, &db, &endpoints, |progress| {
                        say((words::progress(&progress), Tone::Text));
                    });
                    if outcome.failed() {
                        let _ = tx.send(Report { generation, event: Event::Failed(site) });
                    }
                    say(words::outcome(site, &outcome));
                })
            })
            .collect();
        for thread in threads {
            // A site's thread that panicked has said what it could; the next capture still goes.
            let _ = thread.join();
        }
    }
    let _ = tx.send(Report { generation, event: Event::Sent });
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
            lines.push((words::previous(site, prepared.previous()), Tone::Hint));
        }
        not_ready => {
            if let Some(why) = words::not_sent(site, not_ready) {
                lines.push((why, Tone::Warning));
            }
        }
    }
}

/// Whether a capture is left off "Upload all new"'s lines for having nothing new: no site ready
/// or over its limit, and some site with nothing new or no rows.
fn up_to_date(outcomes: &[(UploadSite, Prepare)]) -> bool {
    !outcomes.iter().any(|(_, outcome)| {
        matches!(outcome, Prepare::Ready(_) | Prepare::Refused(SiteRefusal::TooLarge { .. }))
    }) && outcomes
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
        // Nothing new, or no rows, is left off; a capture over a limit is not.
        let listed = outcomes.iter().any(|(_, outcome)| {
            matches!(outcome, Prepare::Ready(_) | Prepare::Refused(SiteRefusal::TooLarge { .. }))
        });
        if !listed {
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
    for (site, lack) in missing {
        lines.push((words::site_refusal(site, &SiteRefusal::Missing(lack)), Tone::Warning));
    }
    lines
}
