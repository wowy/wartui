//! The Captures tab: every capture in the captures directory as a card, and the one job at a time
//! it runs on them, a delete, a share or an upload.
//!
//! **A capture is named by its `.db` file's name.** A path never crosses in an intent, so the phone
//! cannot name a file outside the captures directory: [`crate::app`] matches each name against the
//! rows it last read and takes the path from that row.
//!
//! **What a card locks is decided here** ([`Allowed`]), with the reason as its words, and the app
//! refuses every locked intent but Upload with the same words. Upload goes to the batch, which
//! refuses a test-data or unreadable capture itself and says why as the upload's refusal
//! ([`JobModel::UploadRefused`]), so the rule lives once. The app refuses what the batch cannot
//! know of: the capture running, and an excluded list that could not be read.
//!
//! **An excluded list that could not be read locks Upload and the CSV share**, for every capture.
//! Each leaves out the networks excluded now, so with the list lost it would send them. A database
//! is shared whole whatever the list says, so it stays open.
//!
//! **The running capture cannot be uploaded, deleted or have its database shared.** The app knows
//! which one it is, so the lock does not rest on the store's guess at whether a capture has ended
//! (`wartui_core::store::is_running`), which a phone that suspends the app can outlast. Sharing it as
//! a CSV stays open, since an export reads a capture still being written. A capture that cannot be
//! read opens only sharing its database and Delete.
//!
//! **A CSV is no part of a capture.** Each share builds its own and none is listed or deleted here
//! (`shares`).
//!
//! **An upload's model is worded from the batch's stage** ([`upload_job`]), as the Pager's upload
//! page is (`crates/wartui-pager/src/upload.rs`): the stage machine is
//! `wartui_app::upload::batch`'s, and this crate only says where it stands.
//!
//! **An upload's sheet stays up until the upload ends.** A send ends once each site has queued its
//! last part, since neither site's import is followed, so the wait is the uplink's. Until the batch
//! ends, other jobs and deletes stay refused, since the send writes each capture's upload record.
//! An upload that ends with its sheet down says how it ended on a notice.

use std::path::Path;

use wartui_app::capture::{CaptureRow, Uploads};
use wartui_app::upload::batch::{Ended, Found, SendState, SiteSending, Stage, all_new_summary};
use wartui_app::upload::{Prepare, Refusal, SiteRefusal};
use wartui_core::store::{UploadRecord, UploadSite};

use crate::host::Host;
use crate::model::{TextLine, Tone};
use crate::wording::captures as words;
use crate::wording::settings as settings_words;

/// What the Captures tab shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CapturesModel {
    /// False until the first read of the directory ends.
    pub loaded: bool,
    /// Every capture, newest first.
    pub rows: Vec<CaptureCard>,
    /// Why the directory could not be read, when it could not.
    pub error: Option<TextLine>,
    /// The one delete, share or upload, under way or ended.
    pub job: Option<JobModel>,
}

/// One capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureCard {
    /// The `.db` file's name: the handle every intent takes.
    pub capture: String,
    /// When it started: `2026-12-07 18:02`.
    pub started: TextLine,
    /// The database and its WAL: `41 MB`.
    pub size: TextLine,
    /// It is the capture running.
    pub running: bool,
    /// It holds test data, which is never uploaded.
    pub test_data: bool,
    /// It could not be read: another build's schema, or damaged.
    pub unreadable: bool,
    /// WDGWars: `sent 2026-12-06`, `never` or `no key`; empty when unreadable.
    pub wdgwars: TextLine,
    /// WiGLE, as `wdgwars`.
    pub wigle: TextLine,
    /// What it allows.
    pub can: Allowed,
}

/// Each action on a capture: `None` when open, or why it is locked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Allowed {
    /// Show it on the Map tab.
    pub map: Option<TextLine>,
    /// Upload it.
    pub upload: Option<TextLine>,
    /// Share its database.
    pub share_database: Option<TextLine>,
    /// Share it as a WiGLE CSV, built for that share.
    pub share_export: Option<TextLine>,
    /// Delete it.
    pub delete: Option<TextLine>,
}

/// The Captures tab's job: one at a time. One under way holds the slot; one ended stays until
/// it is dismissed or another starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobModel {
    /// A delete waits for its answer: `line` names what goes, and `ticket` is what
    /// `ConfirmDelete` takes.
    DeleteConfirm { ticket: u64, line: TextLine },
    /// A delete ended.
    Deleted { line: TextLine },
    /// An upload of `captures` captures is being prepared.
    UploadPreparing { captures: u32 },
    /// An upload waits for the operator's yes: each site of each capture, what "all new" leaves
    /// off in `notes`, and the `ticket` `ConfirmUpload` takes.
    UploadConfirm { ticket: u64, sites: Vec<SiteSummary>, notes: Vec<TextLine> },
    /// An upload ended with nothing to confirm, and why. `needs_keys` when the fix is the
    /// Settings tab's keys.
    UploadRefused { lines: Vec<TextLine>, needs_keys: bool },
    /// An upload is being sent: one line per site of each capture.
    Uploading { progress: Vec<SiteProgress> },
    /// An upload ended: each site's outcome.
    Uploaded { outcome: Vec<TextLine> },
    /// A share is being prepared.
    SharePreparing { capture: String },
    /// Files are ready for the share sheet or the "Save to" picker, as `to` asked, at absolute
    /// paths: a database in the captures directory, or a CSV under `shares/` in the temporary
    /// directory, which stays there at least a day for the app it is shared with. The phone
    /// launches each `ticket` once.
    ShareReady { ticket: u64, to: ShareTo, paths: Vec<String>, mime: String },
    /// The job failed, and why.
    Failed { line: TextLine },
}

/// One site of one capture on an upload's confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteSummary {
    /// The capture's date under "all new", or `None` for a single capture.
    pub capture: Option<TextLine>,
    /// The site's name.
    pub site: TextLine,
    /// Its rows, and how many uploads they split into, when `ready`, else why it is not sent.
    /// `site` heads them, so they leave its name out.
    pub lines: Vec<TextLine>,
    /// It goes on the yes.
    pub ready: bool,
}

/// One site of one capture while an upload is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteProgress {
    /// The capture's date under "all new", or `None` for a single capture.
    pub capture: Option<TextLine>,
    /// The site's name.
    pub site: TextLine,
    /// Where its send stands. `site` heads it, so it leaves the name out.
    pub line: TextLine,
}

/// What a delete takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteWhat {
    /// That capture.
    Capture(String),
    /// Every capture but the running one.
    Everything,
}

/// What an upload sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadWhich {
    /// That capture.
    One(String),
    /// Every capture not yet uploaded, but for the one running.
    AllNew,
}

/// What a share carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareWhat {
    /// The database, its WAL folded in.
    Database,
    /// A WiGLE CSV of the capture, built for that share, without the SSIDs excluded now.
    Export,
}

/// Where a share goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareTo {
    /// The phone's share sheet.
    Share,
    /// The phone's "Save to" picker.
    Save,
}

/// What the Captures tab asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapturesIntent {
    /// Read the captures again.
    Refresh,
    /// Ask to delete `what`. Nothing goes until `ConfirmDelete`.
    Delete { what: DeleteWhat },
    /// The operator's yes to the delete confirm showing `ticket`.
    ConfirmDelete { ticket: u64 },
    /// Drop the delete confirm.
    CancelDelete,
    /// Prepare an upload, and ask.
    PrepareUpload { which: UploadWhich },
    /// The operator's yes to the upload confirm showing `ticket`.
    ConfirmUpload { ticket: u64 },
    /// Drop the upload while it prepares or asks.
    CancelUpload,
    /// Stop the upload before its next capture.
    StopUpload,
    /// Ready a capture's files for the share sheet or the "Save to" picker.
    PrepareShare { capture: String, what: ShareWhat, to: ShareTo },
    /// Put an ended job away.
    DismissJob,
}

/// A path's file name, as an intent names a capture.
pub(crate) fn name_of(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The card for `row`: the capture running when `running`, with keys for the `involved` sites, and
/// `excluded_unreadable` when the stored excluded list could not be read.
pub(crate) fn card(
    row: &CaptureRow,
    running: bool,
    involved: &[UploadSite],
    excluded_unreadable: bool,
) -> CaptureCard {
    let (test_data, unreadable) = match &row.uploads {
        Uploads::Unreadable => (false, true),
        Uploads::Read { test_data, .. } => (*test_data, false),
    };
    let site_line = |site: UploadSite, record: Option<&UploadRecord>| {
        let text = if !involved.contains(&site) {
            "no key".to_owned()
        } else if let Some(record) = record {
            words::sent_on(record.uploaded_at_ms)
        } else {
            "never".to_owned()
        };
        TextLine::new(text, Tone::Hint)
    };
    let (wdgwars, wigle) = match &row.uploads {
        Uploads::Unreadable => (TextLine::new("", Tone::Hint), TextLine::new("", Tone::Hint)),
        Uploads::Read { wdgwars, wigle, .. } => (
            site_line(UploadSite::Wdgwars, wdgwars.as_ref()),
            site_line(UploadSite::Wigle, wigle.as_ref()),
        ),
    };
    CaptureCard {
        capture: name_of(&row.path),
        started: TextLine::new(words::started_at(row.started), Tone::Text),
        size: TextLine::new(words::size(row.bytes), Tone::Hint),
        running,
        test_data,
        unreadable,
        wdgwars,
        wigle,
        can: allowed(row, running, excluded_unreadable),
    }
}

/// What `row` allows, the capture running when `running`, and `excluded_unreadable` when the stored
/// excluded list could not be read.
pub(crate) fn allowed(row: &CaptureRow, running: bool, excluded_unreadable: bool) -> Allowed {
    let lock = |why: &str| Some(TextLine::new(why, Tone::Hint));
    let running_lock = if running { lock(words::CAPTURE_RUNNING) } else { None };
    let list_lock =
        if excluded_unreadable { lock(settings_words::EXCLUDED_UNREADABLE) } else { None };
    let test_data = match &row.uploads {
        Uploads::Unreadable => {
            return Allowed {
                map: lock(words::UNREADABLE),
                upload: lock(words::UNREADABLE),
                share_database: running_lock.clone(),
                share_export: lock(words::UNREADABLE),
                delete: running_lock,
            };
        }
        Uploads::Read { test_data, .. } => *test_data,
    };
    Allowed {
        map: None,
        // Test data first: it holds once the capture has ended and the list is new too.
        upload: if test_data {
            lock(words::TEST_DATA_LOCK)
        } else {
            list_lock.clone().or_else(|| running_lock.clone())
        },
        share_database: running_lock.clone(),
        share_export: list_lock,
        delete: running_lock,
    }
}

/// The upload's model at `stage`, `captures` being how many the request named, or `None` with no
/// upload.
pub(crate) fn upload_job(stage: &Stage, captures: u32, host: Host) -> Option<JobModel> {
    let line = |text: &str, tone| TextLine::new(text, tone);
    Some(match stage {
        Stage::Idle => return None,
        Stage::Preparing { .. } => JobModel::UploadPreparing { captures },
        Stage::Confirming { ticket, all_new, found } => {
            let notes = if *all_new { all_new_notes(found) } else { Vec::new() };
            JobModel::UploadConfirm {
                ticket: *ticket,
                sites: confirm_sites(*all_new, found),
                notes,
            }
        }
        Stage::Sending { all_new, sends, .. } => JobModel::Uploading {
            progress: sends.iter().map(|send| site_progress(*all_new, send, host)).collect(),
        },
        Stage::Ended(Ended::NoKeys) => JobModel::UploadRefused {
            lines: vec![line(words::NO_KEYS, Tone::Warning)],
            needs_keys: true,
        },
        Stage::Ended(Ended::PrepareDied) => JobModel::UploadRefused {
            lines: vec![line(words::PREPARE_STOPPED, Tone::Fault)],
            needs_keys: false,
        },
        Stage::Ended(Ended::Nothing { all_new, found }) => JobModel::UploadRefused {
            lines: nothing_lines(*all_new, found),
            needs_keys: needs_keys(found),
        },
        Stage::Ended(Ended::Sent { all_new, sends, died, unsent, .. }) => {
            let mut outcome = sent_lines(*all_new, sends, host);
            if *died {
                outcome.push(line(words::UPLOAD_STOPPED, Tone::Fault));
            }
            if !unsent.is_empty() {
                outcome.push(TextLine::new(words::unsent(unsent), Tone::Warning));
            }
            JobModel::Uploaded { outcome }
        }
    })
}

/// Whether the keys are the fix: some site was refused, and every site refused lacks a key. A
/// capture refused whole, such as test data, is no site refusal.
fn needs_keys(found: &[Found]) -> bool {
    let mut refused = false;
    for (_, outcome) in found.iter().filter_map(|found| found.outcome.as_ref().ok()).flatten() {
        match outcome {
            Prepare::Refused(SiteRefusal::Missing(_)) => refused = true,
            Prepare::Ready(_) | Prepare::AlreadySent(_) | Prepare::NoRows(_) => {}
        }
    }
    refused
}

/// The confirm's sites: under "all new", each ready capture's sites under its date, leaving out a
/// site that lacks its key, which `notes` says once; for one capture, every site.
fn confirm_sites(all_new: bool, found: &[Found]) -> Vec<SiteSummary> {
    let mut sites = Vec::new();
    if all_new {
        for Found { path, outcome } in all_new_summary(found).ready {
            let date = TextLine::new(words::capture_date(path), Tone::Text);
            for (site, outcome) in outcome.iter().flatten() {
                if !matches!(outcome, Prepare::Refused(SiteRefusal::Missing(_))) {
                    sites.push(site_summary(Some(date.clone()), *site, outcome));
                }
            }
        }
    } else if let Some(Found { outcome: Ok(outcomes), .. }) = found.first() {
        for (site, outcome) in outcomes {
            sites.push(site_summary(None, *site, outcome));
        }
    }
    sites
}

/// One site of one capture on the confirm.
fn site_summary(capture: Option<TextLine>, site: UploadSite, outcome: &Prepare) -> SiteSummary {
    let site_line = TextLine::new(words::site_name(site), Tone::Text);
    SiteSummary {
        capture,
        site: site_line,
        lines: site_lines(site, outcome)
            .into_iter()
            .map(|line| words::headed(site, line))
            .collect(),
        ready: is_ready(outcome),
    }
}

fn is_ready(outcome: &Prepare) -> bool {
    matches!(outcome, Prepare::Ready(_))
}

/// A site's lines, naming it: a ready one's rows and how many uploads a split takes, else why it is
/// not sent.
fn site_lines(site: UploadSite, outcome: &Prepare) -> Vec<TextLine> {
    match outcome {
        Prepare::Ready(prepared) => {
            let mut lines = vec![TextLine::new(words::ready(prepared), Tone::Text)];
            if let Some(uploads) = words::uploads(prepared.parts().len()) {
                lines.push(TextLine::new(uploads, Tone::Hint));
            }
            lines
        }
        not_ready => words::not_sent(site, not_ready)
            .map(|why| vec![TextLine::new(why, Tone::Warning)])
            .unwrap_or_default(),
    }
}

/// What "all new" folds and no site can say: the test captures in one line, each capture that
/// could not be read, by file, then each site's missing key, once.
fn all_new_notes(found: &[Found]) -> Vec<TextLine> {
    let summary = all_new_summary(found);
    let mut lines = Vec::new();
    if summary.test_data > 0 {
        lines.push(TextLine::new(words::test_captures(summary.test_data), Tone::Warning));
    }
    for (path, refusal) in summary.refused {
        let line = format!("{}: {}", words::file_name(path), words::refusal(refusal));
        lines.push(TextLine::new(line, Tone::Fault));
    }
    for (_, lack) in summary.missing {
        lines.push(TextLine::new(words::site_refusal(&SiteRefusal::Missing(lack)), Tone::Warning));
    }
    lines
}

/// Why there is nothing to confirm.
fn nothing_lines(all_new: bool, found: &[Found]) -> Vec<TextLine> {
    if all_new {
        // The headline says nothing the lines under it could contradict: each reason is its own.
        let headline = if found.is_empty() { words::NO_CAPTURES } else { words::NOTHING_TO_SEND };
        let mut lines = vec![TextLine::new(headline, Tone::Text)];
        let up_to_date = all_new_summary(found).up_to_date;
        if up_to_date > 0 {
            lines.push(TextLine::new(words::up_to_date(up_to_date), Tone::Text));
        }
        lines.extend(all_new_notes(found));
        return lines;
    }
    let Some(Found { path, outcome }) = found.first() else { return Vec::new() };
    match outcome {
        Err(Refusal::NoCredentials) => vec![TextLine::new(words::NO_KEYS, Tone::Warning)],
        Err(Refusal::TestData) => vec![TextLine::new(words::TEST_DATA, Tone::Warning)],
        Err(refusal) => vec![
            TextLine::new(words::file_name(path), Tone::Text),
            TextLine::new(words::refusal(refusal), Tone::Fault),
        ],
        Ok(outcomes) => {
            outcomes.iter().flat_map(|(site, outcome)| site_lines(*site, outcome)).collect()
        }
    }
}

/// One site's line as its send goes, under the site's name.
fn site_progress(all_new: bool, send: &SiteSending, host: Host) -> SiteProgress {
    let capture = all_new.then(|| TextLine::new(words::capture_date(&send.capture), Tone::Text));
    let site = TextLine::new(words::site_name(send.site), Tone::Text);
    let line = sending_lines(send, host).pop().unwrap_or_else(|| TextLine::new("", Tone::Text));
    SiteProgress { capture, site, line: words::headed(send.site, line) }
}

/// The ended upload's lines: each site's, under its capture's date when `all_new`.
fn sent_lines(all_new: bool, sends: &[SiteSending], host: Host) -> Vec<TextLine> {
    let mut lines = Vec::new();
    let mut capture: Option<&Path> = None;
    for send in sends {
        if all_new && capture != Some(send.capture.as_path()) {
            lines.push(TextLine::new(words::capture_date(&send.capture), Tone::Text));
        }
        capture = Some(&send.capture);
        lines.extend(sending_lines(send, host));
    }
    lines
}

/// One site's lines as its send goes, naming it: one, or a split upload's per part once it has
/// ended.
fn sending_lines(send: &SiteSending, host: Host) -> Vec<TextLine> {
    let site = send.site;
    let line = |text, tone| vec![TextLine::new(text, tone)];
    match &send.state {
        SendState::Waiting { bytes } => line(words::waiting(site, *bytes), Tone::Text),
        SendState::Starting { parts, bytes } => {
            line(words::sending(site, (1, *parts), 0, *bytes), Tone::Text)
        }
        SendState::Going(progress) => line(words::progress(site, progress), Tone::Text),
        SendState::Done(outcome) => words::outcome(site, outcome, host),
        SendState::Stopped => line(words::stopped(site), Tone::Warning),
        SendState::Died => line(words::site_stopped(site), Tone::Fault),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use jiff::civil::date;
    use wartui_app::upload::batch::Found;
    use wartui_app::upload::testing::{EPOCH_MS, part, prepared};
    use wartui_app::upload::{
        Missing, Outcome, PartOutcome, Progress, SendError, SiteError, wigle,
    };
    use wartui_core::export::{ExportSummary, KindStats};
    use wartui_core::store::StoreError;

    use super::*;

    const BOTH: &[UploadSite] = &[UploadSite::Wdgwars, UploadSite::Wigle];

    /// [`super::card`] with the excluded list readable.
    fn card(row: &CaptureRow, running: bool, involved: &[UploadSite]) -> CaptureCard {
        super::card(row, running, involved, false)
    }

    fn row(stamp: &str, uploads: Uploads) -> CaptureRow {
        let started = date(2026, 12, 7).at(18, 2, 0, 0);
        CaptureRow {
            path: PathBuf::from(format!("/data/captures/wartui-{stamp}.db")),
            bytes: 41_000_000,
            started,
            uploads,
            exports: Vec::new(),
        }
    }

    fn read(test_data: bool) -> Uploads {
        Uploads::Read { wdgwars: None, wigle: None, test_data }
    }

    fn hint(text: &str) -> Option<TextLine> {
        Some(TextLine::new(text, Tone::Hint))
    }

    #[test]
    fn upload_job_counts_bytes_of_the_capture_going_when_sending() {
        let send = |name: &str, state| SiteSending {
            capture: PathBuf::from(name),
            site: UploadSite::Wigle,
            state,
        };
        let going = |sent| Progress::Sent { n: 1, of: 2, sent, bytes: 18_400_000 };
        for (state, line) in [
            (SendState::Starting { parts: 2, bytes: 18_400_000 }, "1/2 sending 0 / 18.4 MB"),
            (SendState::Going(going(9_200_000)), "1/2 sending 9.2 / 18.4 MB"),
            (SendState::Going(going(18_400_000)), "1/2 sent 18.4 MB, waiting for confirmation"),
        ] {
            let later = send("b.db", SendState::Waiting { bytes: 9_200_000 });
            let sends = vec![send("a.db", state), later];
            let stage = Stage::Sending { all_new: true, sends, failed: Vec::new() };
            let Some(JobModel::Uploading { progress }) = upload_job(&stage, 2, Host::ANDROID_PHONE)
            else {
                panic!("not uploading")
            };
            let lines: Vec<_> = progress.into_iter().map(|site| site.line).collect();
            let expected = [line, "waiting (9.2 MB)"];
            assert_eq!(lines, expected.map(|line| TextLine::new(line, Tone::Text)));
        }
    }

    #[test]
    fn captures_model_lists_newest_first_when_directory_holds_several() {
        // `capture::rows` lists newest first, and the cards keep its order.
        let rows =
            [row("2026-12-07-18-02-00", read(false)), row("2026-12-06-09-00-00", read(false))];
        let cards: Vec<CaptureCard> = rows.iter().map(|row| card(row, false, BOTH)).collect();
        let names: Vec<&str> = cards.iter().map(|card| card.capture.as_str()).collect();
        assert_eq!(names, ["wartui-2026-12-07-18-02-00.db", "wartui-2026-12-06-09-00-00.db"]);
        assert_eq!(cards[0].started.text, "2026-12-07 18:02");
        assert_eq!(cards[0].size.text, "41 MB");
    }

    #[test]
    fn captures_model_locks_upload_and_delete_when_capture_is_running() {
        let card = card(&row("2026-12-07-18-02-00", read(false)), true, BOTH);
        assert!(card.running);
        assert_eq!(card.can.delete, hint("capture running"));
        assert_eq!(card.can.share_database, hint("capture running"));
        assert_eq!(card.can.upload, hint("capture running"));
        assert_eq!(card.can.share_export, None);
    }

    #[test]
    fn captures_model_locks_upload_as_test_data_when_a_simulated_capture_is_running() {
        let simulated = card(&row("2026-12-07-18-02-00", read(true)), true, BOTH);
        assert_eq!(simulated.can.upload, hint("test data"));
        assert_eq!(simulated.can.delete, hint("capture running"));
        let unreadable = card(&row("2026-12-07-18-02-00", Uploads::Unreadable), true, BOTH);
        assert_eq!(unreadable.can.upload, hint("unreadable"));
    }

    #[test]
    fn captures_model_locks_upload_when_capture_is_test_data() {
        let card = card(&row("2026-12-07-18-02-00", read(true)), false, BOTH);
        assert_eq!(card.can.upload, hint("test data"));
        assert_eq!(card.can.share_export, None);
        assert_eq!(card.can.delete, None);
    }

    #[test]
    fn captures_model_locks_upload_and_csv_when_excluded_list_is_unreadable() {
        let lost = hint("the excluded ssids could not be read: start a new list in Settings");
        let can = |uploads, running| {
            super::card(&row("2026-12-07-18-02-00", uploads), running, BOTH, true).can
        };
        let ended = can(read(false), false);
        assert_eq!((&ended.upload, &ended.share_export), (&lost, &lost));
        assert_eq!((ended.map, ended.share_database, ended.delete), (None, None, None));
        // What starting a new list would not end comes first, and what ends by itself after.
        let simulated = can(read(true), false);
        assert_eq!(simulated.upload, hint(words::TEST_DATA_LOCK));
        assert_eq!(simulated.share_export, lost);
        let unreadable = can(Uploads::Unreadable, false);
        assert_eq!(unreadable.upload, hint(words::UNREADABLE));
        assert_eq!(unreadable.share_export, hint(words::UNREADABLE));
        assert_eq!(can(read(false), true).upload, lost);
    }

    #[test]
    fn captures_model_says_sent_when_a_site_has_an_upload_record() {
        let record = UploadRecord { jobs: "42".to_owned(), uploaded_at_ms: EPOCH_MS, rows: 2 };
        let uploads = Uploads::Read { wdgwars: Some(record), wigle: None, test_data: false };
        let card = card(&row("2026-12-07-18-02-00", uploads), false, BOTH);
        // The phone's local date, whatever the zone.
        assert!(card.wdgwars.text.starts_with("sent 2026-05-0"), "{:?}", card.wdgwars);
        assert_eq!(card.wdgwars.text.len(), "sent 2026-05-01".len());
    }

    #[test]
    fn captures_model_asks_for_keys_when_every_refused_site_lacks_one() {
        let path = PathBuf::from("/data/captures/wartui-2026-12-07-18-02-00.db");
        let missing = |lack| Prepare::Refused(SiteRefusal::Missing(lack));
        let nothing = |outcomes| {
            Stage::Ended(Ended::Nothing {
                all_new: false,
                found: vec![Found { path: path.clone(), outcome: Ok(outcomes) }],
            })
        };
        let refused = |stage: &Stage| match upload_job(stage, 1, Host::ANDROID_PHONE) {
            Some(JobModel::UploadRefused { needs_keys, .. }) => needs_keys,
            other => panic!("not refused: {other:?}"),
        };

        // A half-set WiGLE pair ends as nothing to send, not as no keys.
        let stage = nothing(vec![
            (UploadSite::Wdgwars, missing(Missing::WdgwarsKey)),
            (UploadSite::Wigle, missing(Missing::WigleToken)),
        ]);
        assert!(refused(&stage));
        let stage = nothing(vec![
            (UploadSite::Wdgwars, Prepare::NoRows(ExportSummary::default())),
            (UploadSite::Wigle, missing(Missing::WigleName)),
        ]);
        assert!(refused(&stage), "the site with nothing to send was refused nothing");
        let stage = nothing(vec![(UploadSite::Wigle, Prepare::NoRows(ExportSummary::default()))]);
        assert!(!refused(&stage), "no site was refused");
        let test_data = Stage::Ended(Ended::Nothing {
            all_new: false,
            found: vec![Found { path, outcome: Err(Refusal::TestData) }],
        });
        assert!(!refused(&test_data), "a capture refused whole");
        assert!(refused(&Stage::Ended(Ended::NoKeys)));
    }

    #[test]
    fn captures_model_marks_test_data_when_capture_is_simulated() {
        let card = card(&row("2026-12-07-18-02-00", read(true)), false, BOTH);
        assert!(card.test_data);
        assert!(!card.unreadable);
    }

    #[test]
    fn captures_model_opens_only_share_and_delete_when_capture_is_unreadable() {
        let card = card(&row("2026-12-07-18-02-00", Uploads::Unreadable), false, BOTH);
        assert!(card.unreadable);
        assert_eq!((card.wdgwars.text.as_str(), card.wigle.text.as_str()), ("", ""));
        let unreadable = hint("unreadable");
        let can = card.can;
        assert_eq!((can.share_database, can.delete), (None, None));
        for locked in [can.map, can.upload, can.share_export] {
            assert_eq!(locked, unreadable);
        }
    }

    #[test]
    fn captures_model_says_never_when_a_site_has_no_upload_record() {
        let card = card(&row("2026-12-07-18-02-00", read(false)), false, BOTH);
        assert_eq!(card.wdgwars, TextLine::new("never", Tone::Hint));
        assert_eq!(card.wigle, TextLine::new("never", Tone::Hint));
    }

    #[test]
    fn captures_model_says_no_key_when_a_site_has_none() {
        let record = UploadRecord { jobs: "42".to_owned(), uploaded_at_ms: EPOCH_MS, rows: 2 };
        let uploads = Uploads::Read { wdgwars: Some(record), wigle: None, test_data: false };
        let card = card(&row("2026-12-07-18-02-00", uploads), false, &[UploadSite::Wigle]);
        // No key reads first, whatever the capture records.
        assert_eq!(card.wdgwars, TextLine::new("no key", Tone::Hint));
        assert_eq!(card.wigle, TextLine::new("never", Tone::Hint));
    }

    #[test]
    fn upload_job_words_each_site_when_one_capture_is_confirmed() {
        let rows = ExportSummary { rows: 2, last_id: Some(2), ..ExportSummary::default() };
        let ready = prepared(UploadSite::Wigle, vec![part(9, 9, rows.clone()), part(9, 9, rows)]);
        let found = vec![Found {
            path: PathBuf::from("/data/captures/wartui-2026-12-07-18-02-00.db"),
            outcome: Ok(vec![
                (UploadSite::Wdgwars, Prepare::NoRows(ExportSummary::default())),
                (UploadSite::Wigle, Prepare::Ready(ready)),
            ]),
        }];
        let stage = Stage::Confirming { ticket: 7, all_new: false, found };
        let Some(JobModel::UploadConfirm { ticket, sites, notes }) =
            upload_job(&stage, 1, Host::ANDROID_PHONE)
        else {
            panic!("not a confirm");
        };
        assert_eq!(ticket, 7);
        assert!(notes.is_empty());
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0].lines, [TextLine::new("no positioned rows", Tone::Warning)]);
        assert!(!sites[0].ready);
        assert!(sites[1].ready);
        assert_eq!(sites[1].site.text, "WiGLE");
        assert_eq!(sites[1].lines[0], TextLine::new("4 sightings  no dedup", Tone::Text));
        assert_eq!(sites[1].lines[1], TextLine::new("in 2 uploads", Tone::Hint));
        assert_eq!(sites[1].capture, None);
    }

    /// Asserts `line`, drawn under `site`'s name, reads whole without it: not empty, and starting
    /// with a word rather than the name, a space or the punctuation that followed it.
    fn assert_headed(site: UploadSite, line: &str) {
        assert!(!line.starts_with(words::site_name(site)), "{line}");
        assert!(line.starts_with(|first: char| first.is_ascii_alphanumeric()), "{line:?}");
    }

    /// Every state a send can be in but a site's error, with its line under the site's name.
    fn send_states() -> Vec<(UploadSite, SendState, &'static str)> {
        const W: UploadSite = UploadSite::Wdgwars;
        const G: UploadSite = UploadSite::Wigle;
        let going =
            |n, of, sent| SendState::Going(Progress::Sent { n, of, sent, bytes: 18_400_000 });
        let ended = |parts, attempted, unrecorded| {
            SendState::Done(Outcome { parts, attempted, unrecorded })
        };
        let done = |parts, attempted| ended(parts, attempted, None);
        let failed = |error| done(1, vec![PartOutcome::SendFailed(error)]);
        let job = || PartOutcome::Wdgwars { job: 42 };
        let queued = |warning: Option<&str>| PartOutcome::Wigle {
            queued: wigle::Queued {
                trans_id: "20261122-00017".to_owned(),
                warning: warning.map(str::to_owned),
            },
        };
        let unrecorded = "sent, but not recorded: the next upload sends it again";
        vec![
            (W, SendState::Waiting { bytes: 9_200_000 }, "waiting (9.2 MB)"),
            (W, SendState::Starting { parts: 1, bytes: 18_400_000 }, "sending 0 / 18.4 MB"),
            (G, SendState::Starting { parts: 3, bytes: 18_400_000 }, "1/3 sending 0 / 18.4 MB"),
            (
                W,
                SendState::Going(Progress::Part { n: 2, of: 3, bytes: 18_400_000 }),
                "2/3 sending 0 / 18.4 MB",
            ),
            (W, going(2, 3, 9_200_000), "2/3 sending 9.2 / 18.4 MB"),
            (G, going(1, 1, 9_200_000), "sending 9.2 / 18.4 MB"),
            (W, going(1, 1, 18_400_000), "sent 18.4 MB, waiting for confirmation"),
            (W, SendState::Stopped, "not sent: stopped"),
            (G, SendState::Died, "the upload stopped unexpectedly"),
            (W, done(1, vec![job()]), "job 42 queued: its import shows on wdgwars.pl"),
            (W, ended(1, vec![job()], Some(StoreError::NotACapture)), unrecorded),
            (G, done(1, vec![queued(None)]), "queued 20261122-00017"),
            (
                G,
                done(1, vec![queued(Some("WiGLE is slow today"))]),
                "queued 20261122-00017; warns: WiGLE is slow today",
            ),
            (W, done(3, vec![job(), job(), job()]), "3/3 sent"),
            (
                G,
                done(3, vec![queued(None), PartOutcome::SendFailed(SendError::NoConsent)]),
                "1/3 sent",
            ),
            (W, failed(SendError::NoConsent), "not sent: you confirmed a different upload"),
            (
                G,
                failed(SendError::Capture(StoreError::NotACapture)),
                "not sent: the capture could not be opened",
            ),
        ]
    }

    /// Every error a site can end a send with, with its line under the site's name. The reasons
    /// start with the name, which is the site's own word there.
    fn site_errors() -> Vec<(UploadSite, SiteError, &'static str)> {
        const W: UploadSite = UploadSite::Wdgwars;
        const G: UploadSite = UploadSite::Wigle;
        let (url, error) = (|| "https://example.invalid".to_owned(), || "os error 16".to_owned());
        let unreached = "could not be reached: check the phone's connection";
        let says = |site| format!("{} is busy", words::site_name(site));
        vec![
            (W, SiteError::Unsent { url: url(), error: error() }, unreached),
            (G, SiteError::Unreached { url: url(), error: error() }, unreached),
            (
                W,
                SiteError::LoginRequired { location: url() },
                "did not accept the key and asked for a login",
            ),
            (W, SiteError::Redirected { location: None }, "redirected to nowhere"),
            (W, SiteError::CredentialsRejected { reason: None }, "rejected the key"),
            (
                G,
                SiteError::CredentialsRejected { reason: Some(says(G)) },
                "rejected the name and token: WiGLE is busy",
            ),
            (W, SiteError::TooLarge, "refused it as too large"),
            (G, SiteError::TooManyUploads { reason: None }, "too many uploads today"),
            (
                G,
                SiteError::TooManyUploads { reason: Some(says(G)) },
                "too many uploads today: WiGLE is busy",
            ),
            (W, SiteError::Status { code: 500, said: None }, "answered 500"),
            (
                W,
                SiteError::Status { code: 500, said: Some(says(W)) },
                "answered 500: WDGWars is busy",
            ),
            (W, SiteError::Unread { error: error() }, "sent an answer wartui could not read"),
            (W, SiteError::NotText, "answer is not UTF-8"),
            (G, SiteError::NotText, "answer is not UTF-8"),
            (W, SiteError::NotJson { quoted: says(W) }, "answered with non-JSON: WDGWars is busy"),
            (W, SiteError::Refused { reason: says(W) }, "refused: WDGWars is busy"),
            (W, SiteError::Unnamed { quoted: says(W) }, "named no job: WDGWars is busy"),
            (G, SiteError::Unnamed { quoted: says(G) }, "named no transaction: WiGLE is busy"),
        ]
    }

    #[test]
    fn upload_job_names_site_once_when_its_name_heads_the_line() {
        let errors = site_errors().into_iter().map(|(site, error, line)| {
            let attempted = vec![PartOutcome::SendFailed(SendError::Site(error))];
            (site, SendState::Done(Outcome { parts: 1, attempted, unrecorded: None }), line)
        });
        for (site, state, line) in send_states().into_iter().chain(errors) {
            let send = SiteSending { capture: PathBuf::from("a.db"), site, state };
            let progress = site_progress(false, &send, Host::ANDROID_PHONE);
            assert_eq!(progress.site.text, words::site_name(site));
            assert_eq!(progress.line.text, line);
            assert_headed(site, line);

            // The ended sheet lists every site's lines with no heading, so each names its site.
            let ended = sent_lines(false, &[send], Host::ANDROID_PHONE);
            assert_eq!(ended.last().map(|line| line.tone), Some(progress.line.tone));
            for line in ended {
                assert!(line.text.contains(words::site_name(site)), "{}", line.text);
            }
        }
    }

    #[test]
    fn upload_job_names_site_once_when_its_name_heads_the_confirm() {
        const W: UploadSite = UploadSite::Wdgwars;
        const G: UploadSite = UploadSite::Wigle;
        let missing = |lack| Prepare::Refused(SiteRefusal::Missing(lack));
        let wifi = KindStats { networks: 1, sightings: 812_345, rows: 81_234 };
        let rows = || ExportSummary { rows: 81_234, wifi, ..Default::default() };
        let ready = |site| Prepare::Ready(prepared(site, vec![part(9, 9, rows())]));
        let sent = |jobs: &str| {
            let jobs = jobs.to_owned();
            Prepare::AlreadySent(UploadRecord { jobs, uploaded_at_ms: EPOCH_MS, rows: 1 })
        };
        let at = words::local_minute(EPOCH_MS);
        let (job, transaction) =
            (format!("already uploaded {at} (job 42)"), format!("already uploaded {at} (T-7)"));
        for (site, outcome, line) in [
            (W, ready(W), "812,345 sightings  81,234 deduped"),
            (G, ready(G), "81,234 sightings  no dedup"),
            (W, sent("42"), job.as_str()),
            (G, sent("T-7"), transaction.as_str()),
            (W, Prepare::NoRows(ExportSummary::default()), "no positioned rows"),
            (W, missing(Missing::WdgwarsKey), "needs an API key"),
            (G, missing(Missing::WigleNameAndToken), "needs an API name and token"),
            (G, missing(Missing::WigleName), "needs an API name as well as a token"),
            (G, missing(Missing::WigleToken), "needs an API token as well as a name"),
        ] {
            let summary = site_summary(None, site, &outcome);
            assert_eq!(summary.site.text, words::site_name(site));
            assert_eq!(summary.lines[0].text, line);
            for line in &summary.lines {
                assert_headed(site, &line.text);
            }

            // The refused sheet has no heading, so its line names its site.
            let found = [Found { path: PathBuf::from("a.db"), outcome: Ok(vec![(site, outcome)]) }];
            let named = nothing_lines(false, &found).swap_remove(0).text;
            assert!(named.starts_with(words::site_name(site)), "{named}");
        }
    }
}
