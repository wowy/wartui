//! The Captures tab's wording: each capture's card, an export, a delete, a share and an upload.
//!
//! An upload's lines keep the Pager's words (`crates/wartui-pager/src/wording/upload.rs`), which
//! keep `wartui upload`'s meaning, so an operator who knows one reads the other. Each line names
//! its site, so it reads whole in a list of several sites' lines, and [`headed`] takes the name off
//! a line drawn under the site's own heading. The phone's differ where the phone does: the keys are
//! set on the Settings tab, and only the simulator makes test data.
//!
//! Times are in the phone's system time zone: an upload's date is read as which evening it was.
//!
//! **A failure is worded by the step that failed, never by its error's chain**, which holds
//! SQLite's, the OS's or the HTTP client's own words. Whoever reports the failure logs the chain:
//! `crate::app` for an export, a share and a delete, and `wartui_app::upload` for an upload.

use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use jiff::civil::DateTime;
use wartui_app::capture::{Deleted, ExportDone, started};
use wartui_app::export::ExportError;
use wartui_app::upload::{
    Missing, Outcome, PartOutcome, Prepare, Prepared, Progress, Refusal, SendError, SiteError,
    SiteRefusal,
};
use wartui_app::zone;
use wartui_core::export::{ExportError as CoreExportError, ExportSummary};
use wartui_core::store::UploadSite;

use super::thousands;
use crate::model::{TextLine, Tone};

/// Why an action is locked on a capture that cannot be read.
pub const UNREADABLE: &str = "unreadable";
/// Why Upload, Delete and sharing the database are locked on the capture running.
pub const CAPTURE_RUNNING: &str = "capture running";
/// Why Upload is locked on a capture of test data.
pub const TEST_DATA_LOCK: &str = "test data";
/// Why Export is locked on a capture that has an export.
pub const ALREADY_EXPORTED: &str = "already exported";
/// Why deleting the export is locked on a capture that has none.
pub const NO_EXPORT: &str = "no export";
/// The notice for a delete that would remove nothing.
pub const NOTHING_TO_DELETE: &str = "nothing to delete";
/// The notice for a share or a save of a database whose WAL could not be folded in. It goes ahead
/// with both files, and the WAL may hold rows the database does not.
pub const NOT_FOLDED: &str = "the capture is in two files: keep them together";
/// The notice for a job refused while an export runs.
pub const EXPORT_RUNNING: &str = "an export is running";
/// The notice for a job refused while a delete waits for its answer.
pub const DELETE_WAITING: &str = "a delete is waiting for its answer";
/// The notice for a job refused while an upload runs.
pub const UPLOAD_RUNNING: &str = "an upload is running";
/// The notice for a delete refused while a canceled upload still deletes what it built.
pub const UPLOAD_STOPPING: &str = "the upload is still stopping";
/// An upload whose sheet was closed ended with no site failed and no capture left.
pub const UPLOAD_FINISHED: &str = "upload finished";
/// The notice for a job refused while a share is prepared.
pub const SHARE_PREPARING: &str = "a share is being prepared";
/// Why a capture of test data is not uploaded. On a phone only the simulator makes one.
pub const TEST_DATA: &str = "a simulated capture is never uploaded";
/// Why an upload did not go: the capture has not ended, and no scan of this app's is writing it.
/// One cut off, as when the phone ends the app, reads so for 10 seconds.
pub const NOT_ENDED: &str =
    "still running: stop it first. If it was just cut off, try again in 10 seconds";
/// The no-keys line.
pub const NO_KEYS: &str = "add upload keys on the Settings tab";
/// "Upload all new" with no capture.
pub const NO_CAPTURES: &str = "no captures yet";
/// "Upload all new" with captures and none to send, whose reasons follow.
pub const NOTHING_TO_SEND: &str = "nothing to send";
/// The line when the prepare ended without a result.
pub const PREPARE_STOPPED: &str = "preparing stopped unexpectedly";
/// The line when the send ended before every site said its outcome.
pub const UPLOAD_STOPPED: &str = "the upload stopped unexpectedly";
/// The line when an export ended without a result.
pub const EXPORT_STOPPED: &str = "the export stopped unexpectedly";
/// The line when a share ended without a result.
pub const SHARE_STOPPED: &str = "preparing the share stopped unexpectedly";
/// The line when a delete ended without a result.
pub const DELETE_STOPPED: &str = "the delete stopped unexpectedly";
/// The line when a read of the captures directory ended without a result.
pub const READ_STOPPED: &str = "reading the captures stopped unexpectedly";
/// The notice for an intent on every capture before the first read ends.
pub const STILL_READING: &str = "the captures are still being read";
/// The line for a captures directory that could not be read, and the notice for an intent on
/// every capture after that.
pub const NOT_READ: &str = "the captures could not be read";
/// Why a capture's upload or export did not go: the capture would not open.
pub const CAPTURE_UNOPENED: &str = "the capture could not be opened";
/// Why a capture's upload or export did not go: the capture would not read.
pub const CAPTURE_UNREAD: &str = "the capture could not be read";
/// Why an upload did not go: its file could not be written.
pub const UPLOAD_FILE_UNWRITTEN: &str = "the upload's file could not be written";
/// Why an export wrote nothing: its file could not be made.
pub const EXPORT_FILE_UNCREATED: &str = "the export's file could not be created";
/// Why an export wrote nothing: a row could not be written.
pub const EXPORT_UNWRITTEN: &str = "the export could not be written";

/// A site's name, as the operator reads it.
#[must_use]
pub const fn site_name(site: UploadSite) -> &'static str {
    match site {
        UploadSite::Wdgwars => "WDGWars",
        UploadSite::Wigle => "WiGLE",
    }
}

/// A site's name, possessive.
const fn possessive(site: UploadSite) -> &'static str {
    match site {
        UploadSite::Wdgwars => "WDGWars'",
        UploadSite::Wigle => "WiGLE's",
    }
}

/// `line`, one of `site`'s, as it reads under a heading that names the site: without the name it
/// starts with, or the one after `not sent to`. Only that one goes, so a site's own words that
/// name it stay whole.
#[must_use]
pub fn headed(site: UploadSite, line: TextLine) -> TextLine {
    let text = &line.text;
    if let Some(why) = text.strip_prefix(&not_sent_to(site)) {
        return TextLine::new(format!("not sent{why}"), line.tone);
    }
    match text.strip_prefix(possessive(site)).or_else(|| text.strip_prefix(site_name(site))) {
        Some(rest) => TextLine::new(rest.trim_start_matches([':', ' ']), line.tone),
        None => line,
    }
}

/// How a line starts that names the site after saying nothing went to it: `not sent to WDGWars`.
fn not_sent_to(site: UploadSite) -> String {
    format!("not sent to {}", site_name(site))
}

/// What a site called an upload it queued, `jobs` as `UploadRecord` joins them: `job 42` or
/// `jobs 41, 42` for WDGWars, WiGLE's transaction ids as they are.
fn upload_name(site: UploadSite, jobs: &str) -> String {
    match site {
        UploadSite::Wdgwars if jobs.contains(',') => format!("jobs {jobs}"),
        UploadSite::Wdgwars => format!("job {jobs}"),
        UploadSite::Wigle => jobs.to_owned(),
    }
}

/// `bytes` in decimal units, the ones WDGWars' limit is given in: `56 kB`, `12.3 MB`, `40 MB`.
#[must_use]
pub fn size(bytes: u64) -> String {
    const MB: u64 = 1_000_000;
    if in_kb(bytes) {
        return format!("{} kB", bytes.div_ceil(1_000));
    }
    let mb = format!("{:.1}", bytes as f64 / MB as f64);
    format!("{} MB", mb.strip_suffix(".0").unwrap_or(&mb))
}

/// Whether [`size`] gives `bytes` in kB. They round up, so anything over 999 kB would read
/// `1000 kB`.
fn in_kb(bytes: u64) -> bool {
    bytes.div_ceil(1_000) < 1_000
}

/// Unix milliseconds as the phone's local time to the minute, `2026-12-01 14:30`.
#[must_use]
pub fn local_minute(ms: i64) -> String {
    zone::local(ms).strftime("%Y-%m-%d %H:%M").to_string()
}

/// A site's card line for an upload recorded at `ms`: `sent 2026-12-06`, the phone's local date.
#[must_use]
pub fn sent_on(ms: i64) -> String {
    format!("sent {}", zone::local(ms).strftime("%Y-%m-%d"))
}

/// A capture's start, `2026-12-07 18:02`, the local time its name was given for.
#[must_use]
pub fn started_at(at: DateTime) -> String {
    at.strftime("%Y-%m-%d %H:%M").to_string()
}

/// A capture's date from its name, as [`started_at`] words it, or its file name when it is not
/// named for one.
#[must_use]
pub fn capture_date(path: &Path) -> String {
    started(path).map_or_else(|| file_name(path), started_at)
}

/// A path's file name, or the whole path when it has none.
#[must_use]
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// `error` and each of its sources, joined by `: `.
#[must_use]
pub fn chain(error: &(dyn Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        let _ = write!(text, ": {next}");
        source = next.source();
    }
    text
}

/// `n` test captures folded into one line by "Upload all new".
#[must_use]
pub fn test_captures(n: usize) -> String {
    format!("{}, never uploaded", counted(n, "test capture"))
}

/// `n` captures "Upload all new" leaves off, each uploaded before or with no row to send.
#[must_use]
pub fn up_to_date(n: usize) -> String {
    format!("{}: already uploaded, or no positions", counted(n, "capture"))
}

/// Why the whole upload of a capture is refused.
#[must_use]
pub fn refusal(refusal: &Refusal) -> String {
    match refusal {
        Refusal::TestData => TEST_DATA.to_owned(),
        // Their own words, which carry no source.
        Refusal::NoCredentials | Refusal::Canceled => refusal.to_string(),
        Refusal::Running => NOT_ENDED.to_owned(),
        Refusal::Unopened(_) => CAPTURE_UNOPENED.to_owned(),
        Refusal::Unread(_) | Refusal::Export(CoreExportError::Sqlite(_)) => {
            CAPTURE_UNREAD.to_owned()
        }
        Refusal::Export(CoreExportError::Io(_)) | Refusal::Write(_) => {
            UPLOAD_FILE_UNWRITTEN.to_owned()
        }
    }
}

/// Why a site alone is not sent to, in the Settings tab's terms. Each names its site.
#[must_use]
pub fn site_refusal(refusal: &SiteRefusal) -> String {
    match refusal {
        SiteRefusal::Missing(Missing::WdgwarsKey) => "WDGWars needs an API key".to_owned(),
        SiteRefusal::Missing(Missing::WigleNameAndToken) => {
            "WiGLE needs an API name and token".to_owned()
        }
        SiteRefusal::Missing(Missing::WigleName) => {
            "WiGLE needs an API name as well as a token".to_owned()
        }
        SiteRefusal::Missing(Missing::WigleToken) => {
            "WiGLE needs an API token as well as a name".to_owned()
        }
    }
}

/// Why `site` has nothing to send, or `None` when it is ready.
#[must_use]
pub fn not_sent(site: UploadSite, outcome: &Prepare) -> Option<String> {
    let label = site_name(site);
    match outcome {
        Prepare::Ready(_) => None,
        Prepare::AlreadySent(sent) => Some(format!(
            "{label} already uploaded {} ({})",
            local_minute(sent.uploaded_at_ms),
            upload_name(site, &sent.jobs)
        )),
        Prepare::NoRows(_) => Some(format!("{label} no positioned rows")),
        Prepare::Refused(refusal) => Some(site_refusal(refusal)),
    }
}

/// A ready site on the confirm: `WDGWars  812,345 sightings  81,234 deduped`, the sightings and
/// the rows they fold into, or the sightings sent when nothing folds them,
/// `WiGLE  143,789 sightings  no dedup`. Then `  120 from cells` when some of what is sent is.
#[must_use]
pub fn ready(prepared: &Prepared) -> String {
    let (site, summary) = (site_name(prepared.site()), prepared.summary());
    let (rows, cells) = (thousands(summary.rows), from_cells(summary));
    if prepared.deduped() {
        format!("{site}  {} sightings  {rows} deduped{cells}", thousands(summary.sightings()))
    } else {
        format!("{site}  {rows} sightings  no dedup{cells}")
    }
}

/// How many of `summary`'s rows are cells, after the count of them: `  120 from cells`, or nothing
/// when none is.
fn from_cells(summary: &ExportSummary) -> String {
    match summary.cells.rows {
        0 => String::new(),
        rows => format!("  {} from cells", thousands(rows)),
    }
}

/// How many uploads a ready site's rows go in, `in 3 uploads`, or `None` when it is one.
#[must_use]
pub fn uploads(parts: usize) -> Option<String> {
    (parts > 1).then(|| format!("in {parts} uploads"))
}

/// A site's line while part `n` of `of`, a file of `bytes`, goes up, `sent` of it gone:
/// `WDGWars 2/3 sending 9.2 / 18.4 MB`, or `WDGWars sending 9.2 / 18.4 MB` when it is the only one.
/// With all of it gone the site has yet to answer, which can take a minute, so the line says that
/// rather than hold a full count.
#[must_use]
pub fn sending(site: UploadSite, (n, of): (usize, usize), sent: u64, bytes: u64) -> String {
    let mut line = site_name(site).to_owned();
    if of > 1 {
        let _ = write!(line, " {n}/{of}");
    }
    let _ = if sent < bytes {
        write!(line, " sending {} / {}", sent_of(sent, bytes), size(bytes))
    } else {
        write!(line, " sent {}, waiting for confirmation", size(bytes))
    };
    line
}

/// `sent` as a bare figure in the unit [`size`] gives `bytes`, rounded down so it does not read
/// ahead of what has gone.
fn sent_of(sent: u64, bytes: u64) -> String {
    if in_kb(bytes) {
        return (sent / 1_000).to_string();
    }
    let tenths = sent / 100_000;
    match tenths % 10 {
        0 => (tenths / 10).to_string(),
        tenth => format!("{}.{tenth}", tenths / 10),
    }
}

/// A site's line for a capture a stop left before it went.
#[must_use]
pub fn stopped(site: UploadSite) -> String {
    format!("{} not sent: stopped", site_name(site))
}

/// A site's line when its send ended without an outcome.
#[must_use]
pub fn site_stopped(site: UploadSite) -> String {
    format!("{}: {UPLOAD_STOPPED}", site_name(site))
}

/// The captures a stop left before they went: one by its date, more by their count.
#[must_use]
pub fn unsent(captures: &[PathBuf]) -> String {
    match captures {
        [one] => format!("{} not sent", capture_date(one)),
        more => format!("{} not sent", counted(more.len(), "capture")),
    }
}

/// How an upload ended once its sheet was closed, as a notice: the `failed` sites, each named
/// once, and the `unsent` captures a stop left. Plain when it finished clean, else a warning.
#[must_use]
pub fn upload_ended(failed: &[UploadSite], unsent: &[PathBuf]) -> TextLine {
    let mut sites: Vec<&str> = failed.iter().map(|&site| site_name(site)).collect();
    sites.sort_unstable();
    sites.dedup();
    let sites = sites.join(" and ");
    let text = match (sites.is_empty(), unsent.is_empty()) {
        (true, true) => return TextLine::new(UPLOAD_FINISHED, Tone::Text),
        (false, true) => format!("upload: {sites} failed"),
        (true, false) => format!("upload stopped: {}", self::unsent(unsent)),
        (false, false) => format!("upload: {sites} failed; {}", self::unsent(unsent)),
    };
    TextLine::new(text, Tone::Warning)
}

/// A site's line while an earlier capture is sent.
#[must_use]
pub fn waiting(site: UploadSite, bytes: u64) -> String {
    format!("{} waiting ({})", site_name(site), size(bytes))
}

/// `site`'s line while its upload goes: the part being sent, and how much of it is.
#[must_use]
pub fn progress(site: UploadSite, progress: &Progress) -> String {
    match progress {
        Progress::Part { n, of, bytes } => sending(site, (*n, *of), 0, *bytes),
        Progress::Sent { n, of, sent, bytes } => sending(site, (*n, *of), *sent, *bytes),
    }
}

/// `head`, then `: reason` when there is one.
fn with_reason(head: String, reason: Option<&String>) -> String {
    match reason {
        Some(reason) => format!("{head}: {reason}"),
        None => head,
    }
}

/// What `site`'s API did instead of what was asked. Each names its site.
#[must_use]
pub fn site_error(site: UploadSite, error: &SiteError) -> String {
    let label = site_name(site);
    match error {
        // The answer may be what was lost, so the site may hold the file. A send's failure and a
        // fetch's read alike to the operator, and `wartui_app::upload` logs the client's words.
        SiteError::Unsent { .. } | SiteError::Unreached { .. } => {
            format!("{label} could not be reached: check the phone's connection")
        }
        SiteError::LoginRequired { .. } => {
            format!("{label} did not accept the key and asked for a login")
        }
        SiteError::Redirected { location } => {
            format!("{label} redirected to {}", location.as_deref().unwrap_or("nowhere"))
        }
        SiteError::CredentialsRejected { reason } => {
            let head = match site {
                UploadSite::Wdgwars => "WDGWars rejected the key",
                UploadSite::Wigle => "WiGLE rejected the name and token",
            };
            with_reason(head.to_owned(), reason.as_ref())
        }
        SiteError::TooLarge => format!("{label} refused it as too large"),
        SiteError::TooManyUploads { reason } => {
            with_reason(format!("{label}: too many uploads today"), reason.as_ref())
        }
        SiteError::Status { code, said } => {
            with_reason(format!("{label} answered {code}"), said.as_ref())
        }
        SiteError::Unread { .. } => format!("{label} sent an answer wartui could not read"),
        SiteError::NotText => format!("{} answer is not UTF-8", possessive(site)),
        SiteError::NotJson { quoted } => format!("{label} answered with non-JSON: {quoted}"),
        SiteError::Refused { reason } => format!("{label} refused: {reason}"),
        SiteError::Unnamed { quoted } => {
            let what = match site {
                UploadSite::Wdgwars => "job",
                UploadSite::Wigle => "transaction",
            };
            format!("{label} named no {what}: {quoted}")
        }
    }
}

/// Why `site` did not queue a part. Each names its site.
#[must_use]
pub fn send_error(site: UploadSite, error: &SendError) -> String {
    let label = site_name(site);
    match error {
        SendError::NoConsent => format!("{}: you confirmed a different upload", not_sent_to(site)),
        SendError::Capture(_) => format!("{label} not sent: {CAPTURE_UNOPENED}"),
        SendError::Site(error) => site_error(site, error),
    }
}

/// A site's lines once its upload has ended, each with its tone, a fault calling for a retry. An
/// unsplit upload has one line. A split one has a line per part attempted,
/// `2/3 WDGWars job 42 queued: ...`, so every job and transaction shows, then `WDGWars 2/3 sent`.
/// One that went and could not be recorded ends with a warning saying so.
#[must_use]
pub fn outcome(site: UploadSite, outcome: &Outcome) -> Vec<TextLine> {
    let tone = |failed| if failed { Tone::Fault } else { Tone::Ok };
    let of = outcome.parts;
    let mut lines: Vec<TextLine> = (1..)
        .zip(&outcome.attempted)
        .map(|(n, part)| {
            let line = part_outcome(site, part);
            let line = if of == 1 { line } else { format!("{n}/{of} {line}") };
            TextLine::new(line, tone(part.failed()))
        })
        .collect();
    if of > 1 {
        let sent = outcome.sent();
        lines.push(TextLine::new(format!("{} {sent}/{of} sent", site_name(site)), tone(sent < of)));
    }
    if outcome.unrecorded.is_some() {
        let label = site_name(site);
        let line = format!("{label} sent, but not recorded: the next upload sends it again");
        lines.push(TextLine::new(line, Tone::Warning));
    }
    lines
}

/// How one part sent to `site` ended, as [`outcome`] words it.
fn part_outcome(site: UploadSite, outcome: &PartOutcome) -> String {
    match outcome {
        PartOutcome::SendFailed(error) => send_error(site, error),
        PartOutcome::Wigle { queued } => {
            let mut line = format!("WiGLE queued {}", queued.trans_id);
            if let Some(warning) = &queued.warning {
                let _ = write!(line, "; warns: {warning}");
            }
            line
        }
        // wartui does not follow the import, so the line says where it shows.
        PartOutcome::Wdgwars { job } => {
            format!("WDGWars job {job} queued: its import shows on wdgwars.pl")
        }
    }
}

/// What an export wrote: `812,345 sightings  81,234 deduped in 2 files`, as the upload's confirm
/// reads, with how many are cells when any is, then the rows left out for want of a position, as a
/// warning.
#[must_use]
pub fn exported(done: &ExportDone) -> TextLine {
    let summary = &done.summary;
    let mut line = format!(
        "{} sightings  {} deduped{} in {}",
        thousands(summary.sightings()),
        thousands(summary.rows),
        from_cells(summary),
        counted(done.files.len(), "file")
    );
    if summary.unpositioned == 0 {
        return TextLine::new(line, Tone::Ok);
    }
    let _ = write!(line, "; {} rows left out: no position", thousands(summary.unpositioned));
    TextLine::new(line, Tone::Warning)
}

/// Why an export wrote nothing.
#[must_use]
pub fn export_failed(error: &ExportError) -> String {
    match error {
        ExportError::Exists(_) => ALREADY_EXPORTED.to_owned(),
        ExportError::IsCapture(_) => "the export's name is the capture's".to_owned(),
        ExportError::Open(_) => CAPTURE_UNOPENED.to_owned(),
        ExportError::Create(_) => EXPORT_FILE_UNCREATED.to_owned(),
        ExportError::Export(CoreExportError::Sqlite(_)) => CAPTURE_UNREAD.to_owned(),
        ExportError::Export(CoreExportError::Io(_)) => EXPORT_UNWRITTEN.to_owned(),
    }
}

/// `n` and `noun`, plural but for one.
fn counted(n: usize, noun: &str) -> String {
    if n == 1 { format!("1 {noun}") } else { format!("{n} {noun}s") }
}

/// The confirm for deleting one capture, whose export has `exports` files.
#[must_use]
pub fn delete_capture(exports: usize) -> String {
    match exports {
        0 => "delete this capture?".to_owned(),
        n => format!("delete this capture and its export ({})?", counted(n, "file")),
    }
}

/// The confirm for deleting one capture's export of `files` files.
#[must_use]
pub fn delete_exports_of(files: usize) -> String {
    format!("delete this capture's export ({})?", counted(files, "file"))
}

/// The confirm for deleting every export, `exports` files.
#[must_use]
pub fn delete_all_exports(exports: usize) -> String {
    format!("delete all {}?", counted(exports, "export"))
}

/// The confirm for deleting `captures` captures and every export, `exports` files, and leaving the
/// capture running when `running`. A count of none is left out.
#[must_use]
pub fn delete_everything(captures: usize, exports: usize, running: bool) -> String {
    let stays = if running { "; the running capture stays" } else { "" };
    let what = match (captures, exports) {
        (_, 0) => counted(captures, "capture"),
        (0, _) => format!("all {}", counted(exports, "export")),
        _ => format!("{} and all {}", counted(captures, "capture"), counted(exports, "export")),
    };
    format!("delete {what}{stays}?")
}

/// What a delete removed: `deleted 7 captures, 4 exports`, `nothing to delete`, or with a
/// failure, `deleted 5 of 7 captures: <file> could not be deleted`, naming the first.
#[must_use]
pub fn deleted(deleted: &Deleted) -> String {
    let failed = |is: fn(&Path) -> bool| deleted.failures.iter().filter(|(p, _)| is(p)).count();
    let captures_failed = failed(|path| path.extension().is_some_and(|ext| ext == "db"));
    let exports_failed = failed(|path| path.to_string_lossy().ends_with(".csv.gz"));
    let part = |done: usize, failed: usize, noun: &str| match (done + failed, failed) {
        (0, _) => None,
        (_, 0) => Some(counted(done, noun)),
        (of, _) => Some(format!("{done} of {}", counted(of, noun))),
    };
    let parts: Vec<String> = [
        part(deleted.captures, captures_failed, "capture"),
        part(deleted.exports, exports_failed, "export"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        // Only the directory itself, unreadable, can fail with nothing counted.
        return if deleted.failures.is_empty() {
            NOTHING_TO_DELETE.to_owned()
        } else {
            format!("nothing deleted: {NOT_READ}")
        };
    }
    let mut text = format!("deleted {}", parts.join(", "));
    if let Some((path, _)) = deleted.failures.first() {
        let _ = write!(text, ": {} could not be deleted", file_name(path));
    }
    text
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use wartui_app::capture::Deleted;
    use wartui_app::upload::testing::{EPOCH_MS, part, prepared};
    use wartui_app::upload::{Missing, Outcome, PartOutcome, Prepare, SiteRefusal, wigle};
    use wartui_core::export::{ExportSummary, KindStats};
    use wartui_core::store::{UploadRecord, UploadSite};

    use super::super::jargon_in;
    use super::*;

    /// A stack's words, which no line may show.
    const POISON: &str = "GATT status 257 CCCD D-Bus os error 16";

    const W: UploadSite = UploadSite::Wdgwars;
    const G: UploadSite = UploadSite::Wigle;

    fn record(job: &str) -> UploadRecord {
        UploadRecord { jobs: job.to_owned(), uploaded_at_ms: EPOCH_MS, rows: 1 }
    }

    /// `n` rows folded from ten times as many Wi-Fi sightings.
    fn folded(n: u64) -> ExportSummary {
        let wifi = KindStats { networks: n, sightings: n * 10, rows: n };
        ExportSummary { rows: n, wifi, ..Default::default() }
    }

    fn with(captures: usize, exports: usize, failed: &[&str]) -> Deleted {
        let failures = failed
            .iter()
            .map(|name| {
                let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
                (PathBuf::from("/data/captures").join(name), error)
            })
            .collect();
        Deleted { captures, exports, failures }
    }

    #[test]
    fn progress_counts_bytes_in_the_total_unit_when_a_part_is_sent() {
        for (sent, bytes, line) in [
            (0, 18_400_000, "WDGWars sending 0 / 18.4 MB"),
            (99_999, 18_400_000, "WDGWars sending 0 / 18.4 MB"),
            (400_000, 18_400_000, "WDGWars sending 0.4 / 18.4 MB"),
            (9_000_000, 18_400_000, "WDGWars sending 9 / 18.4 MB"),
            (9_200_000, 18_400_000, "WDGWars sending 9.2 / 18.4 MB"),
            // Rounded down: a full count is not shown before it is one.
            (18_399_999, 18_400_000, "WDGWars sending 18.3 / 18.4 MB"),
            (18_400_000, 18_400_000, "WDGWars sent 18.4 MB, waiting for confirmation"),
            (999, 55_001, "WDGWars sending 0 / 56 kB"),
            (55_000, 55_001, "WDGWars sending 55 / 56 kB"),
            (55_001, 55_001, "WDGWars sent 56 kB, waiting for confirmation"),
        ] {
            let said = progress(W, &Progress::Sent { n: 1, of: 1, sent, bytes });
            assert_eq!(said, line);
            assert_eq!(jargon_in(&said), None, "{said}");
        }
    }

    #[test]
    fn progress_names_the_part_when_split() {
        let part = Progress::Part { n: 1, of: 2, bytes: 18_000_000 };
        assert_eq!(progress(G, &part), "WiGLE 1/2 sending 0 / 18 MB");
        let sent = |sent| Progress::Sent { n: 2, of: 3, sent, bytes: 18_400_000 };
        assert_eq!(progress(W, &sent(9_200_000)), "WDGWars 2/3 sending 9.2 / 18.4 MB");
        let whole = "WDGWars 2/3 sent 18.4 MB, waiting for confirmation";
        assert_eq!(progress(W, &sent(18_400_000)), whole);
    }

    #[test]
    fn waiting_gives_the_size_when_an_earlier_capture_is_sent() {
        assert_eq!(waiting(W, 9_200_000), "WDGWars waiting (9.2 MB)");
        assert_eq!(jargon_in(&waiting(G, 55_001)), None);
    }

    #[test]
    fn size_words_decimal_units_when_bytes_vary() {
        assert_eq!(size(55_001), "56 kB");
        assert_eq!(size(12_345_678), "12.3 MB");
        assert_eq!(size(41_000_000), "41 MB");
    }

    #[test]
    fn size_words_megabytes_when_kilobytes_round_up_to_a_thousand() {
        assert_eq!(size(999_000), "999 kB");
        assert_eq!(size(999_001), "1 MB");
        assert_eq!(size(1_000_000), "1 MB");
    }

    #[test]
    fn deleted_counts_captures_and_exports_when_all_went() {
        assert_eq!(deleted(&with(1, 0, &[])), "deleted 1 capture");
        assert_eq!(deleted(&with(7, 0, &[])), "deleted 7 captures");
        assert_eq!(deleted(&with(0, 4, &[])), "deleted 4 exports");
        assert_eq!(deleted(&with(7, 4, &[])), "deleted 7 captures, 4 exports");
    }

    #[test]
    fn deleted_says_nothing_to_delete_when_nothing_was_there() {
        assert_eq!(deleted(&with(0, 0, &[])), "nothing to delete");
    }

    #[test]
    fn deleted_names_first_failure_when_a_file_stayed() {
        let failed = ["wartui-2026-12-05-14-30-07.db", "wartui-2026-12-04-09-00-00.db"];
        let text = deleted(&with(5, 0, &failed));
        assert_eq!(
            text,
            "deleted 5 of 7 captures: wartui-2026-12-05-14-30-07.db could not be deleted"
        );
        let text = deleted(&with(0, 2, &["wartui-2026-12-05-14-30-07-2.csv.gz"]));
        assert_eq!(
            text,
            "deleted 2 of 3 exports: wartui-2026-12-05-14-30-07-2.csv.gz could not be deleted"
        );
    }

    #[test]
    fn deleted_names_no_os_words_when_a_file_stayed() {
        let path = PathBuf::from("/data/captures/wartui-2026-12-05-14-30-07.db");
        let errors = [std::io::Error::from_raw_os_error(13), std::io::Error::other(POISON)];
        for error in errors {
            let failures = vec![(path.clone(), error)];
            let text = deleted(&Deleted { captures: 1, exports: 0, failures });
            assert_eq!(
                text,
                "deleted 1 of 2 captures: wartui-2026-12-05-14-30-07.db could not be deleted"
            );
        }
    }

    #[test]
    fn deleted_says_captures_unread_when_only_the_directory_failed() {
        let dir = PathBuf::from("/data/captures");
        let failures = vec![(dir, std::io::Error::other(POISON))];
        let text = deleted(&Deleted { captures: 0, exports: 0, failures });
        assert_eq!(text, "nothing deleted: the captures could not be read");
    }

    #[test]
    fn delete_confirm_names_count_when_asked() {
        assert_eq!(delete_capture(0), "delete this capture?");
        assert_eq!(delete_capture(2), "delete this capture and its export (2 files)?");
        assert_eq!(delete_exports_of(1), "delete this capture's export (1 file)?");
        assert_eq!(delete_all_exports(4), "delete all 4 exports?");
        assert_eq!(delete_everything(3, 2, false), "delete 3 captures and all 2 exports?");
        assert_eq!(
            delete_everything(3, 2, true),
            "delete 3 captures and all 2 exports; the running capture stays?"
        );
        assert_eq!(delete_everything(1, 0, true), "delete 1 capture; the running capture stays?");
        assert_eq!(delete_everything(0, 2, false), "delete all 2 exports?");
    }

    #[test]
    fn upload_words_capture_date_from_name_when_capture_is_dated() {
        let dated = Path::new("/data/captures/wartui-2026-12-05-14-30-07.db");
        assert_eq!(capture_date(dated), "2026-12-05 14:30");
        assert_eq!(capture_date(Path::new("/tmp/tonight.db")), "tonight.db");
    }

    #[test]
    fn upload_words_point_to_settings_when_site_lacks_credentials() {
        let refused = |missing| site_refusal(&SiteRefusal::Missing(missing));
        assert_eq!(refused(Missing::WdgwarsKey), "WDGWars needs an API key");
        assert_eq!(refused(Missing::WigleNameAndToken), "WiGLE needs an API name and token");
        assert_eq!(refused(Missing::WigleName), "WiGLE needs an API name as well as a token");
        assert_eq!(refused(Missing::WigleToken), "WiGLE needs an API token as well as a name");
    }

    #[test]
    fn upload_words_say_why_not_sent_when_site_is_not_ready() {
        // The local time to the minute, whatever the zone.
        let at = local_minute(EPOCH_MS);
        for (site, jobs, said) in [
            (W, "42", "job 42"),
            (W, "41, 42", "jobs 41, 42"),
            (G, "20261122-00017", "20261122-00017"),
        ] {
            assert_eq!(
                not_sent(site, &Prepare::AlreadySent(record(jobs))).unwrap(),
                format!("{} already uploaded {at} ({said})", site_name(site))
            );
        }
        let none = Prepare::NoRows(ExportSummary::default());
        assert_eq!(not_sent(G, &none).unwrap(), "WiGLE no positioned rows");
        let ready = Prepare::Ready(prepared(W, vec![part(10, 10, folded(1))]));
        assert_eq!(not_sent(W, &ready), None);
    }

    #[test]
    fn upload_words_give_sightings_and_rows_when_site_is_ready() {
        let ready = prepared(W, vec![part(412_345, 55_001, folded(81_234))]);
        assert_eq!(super::ready(&ready), "WDGWars  812,340 sightings  81,234 deduped");
        assert_eq!(uploads(1), None);
        assert_eq!(uploads(2).as_deref(), Some("in 2 uploads"));
    }

    #[test]
    fn upload_words_count_sightings_sent_when_not_deduped() {
        // One more was heard and left out, having no position: the count is what is sent.
        let wifi = KindStats { networks: 2, sightings: 143_790, rows: 143_789 };
        let sent = ExportSummary { rows: 143_789, unpositioned: 1, wifi, ..Default::default() };
        let ready = prepared(G, vec![part(412_345, 55_001, sent)]);
        assert_eq!(super::ready(&ready), "WiGLE  143,789 sightings  no dedup");
    }

    #[test]
    fn upload_words_name_each_part_transaction_when_split() {
        let queued = |trans_id: &str| PartOutcome::Wigle {
            queued: wigle::Queued { trans_id: trans_id.to_owned(), warning: None },
        };
        let failed = PartOutcome::SendFailed(SendError::Site(SiteError::TooLarge));
        let attempted = vec![queued("20261122-00017"), failed];
        let ended = Outcome { parts: 3, attempted, unrecorded: None };
        assert_eq!(
            outcome(G, &ended),
            [
                TextLine::new("1/3 WiGLE queued 20261122-00017", Tone::Ok),
                TextLine::new("2/3 WiGLE refused it as too large", Tone::Fault),
                TextLine::new("WiGLE 1/3 sent", Tone::Fault),
            ]
        );
    }

    #[test]
    fn upload_words_point_to_site_when_wdgwars_queued_each_part() {
        let ended = |jobs: &[u64]| Outcome {
            parts: jobs.len(),
            attempted: jobs.iter().map(|&job| PartOutcome::Wdgwars { job }).collect(),
            unrecorded: None,
        };
        assert_eq!(
            outcome(W, &ended(&[42])),
            [TextLine::new("WDGWars job 42 queued: its import shows on wdgwars.pl", Tone::Ok)]
        );
        assert_eq!(
            outcome(W, &ended(&[41, 42])),
            [
                TextLine::new(
                    "1/2 WDGWars job 41 queued: its import shows on wdgwars.pl",
                    Tone::Ok
                ),
                TextLine::new(
                    "2/2 WDGWars job 42 queued: its import shows on wdgwars.pl",
                    Tone::Ok
                ),
                TextLine::new("WDGWars 2/2 sent", Tone::Ok),
            ]
        );
    }

    #[test]
    fn upload_words_warn_once_when_upload_could_not_be_recorded() {
        let job = |job| PartOutcome::Wdgwars { job };
        for attempted in [vec![job(42)], vec![job(41), job(42)]] {
            let parts = attempted.len();
            let ended = Outcome { parts, attempted, unrecorded: Some(store_error()) };
            let mut lines = outcome(W, &ended);
            let last = lines.pop().expect("a line");
            let said = "WDGWars sent, but not recorded: the next upload sends it again";
            assert_eq!(last, TextLine::new(said, Tone::Warning));
            assert!(lines.iter().all(|line| line.tone == Tone::Ok), "it went: {lines:?}");
        }
    }

    #[test]
    fn upload_words_name_unsent_captures_when_upload_was_stopped() {
        let one = [PathBuf::from("/data/captures/wartui-2026-12-05-14-30-07.db")];
        let two = [one[0].clone(), PathBuf::from("/data/captures/wartui-2026-12-04-09-00-00.db")];
        assert_eq!(unsent(&one), "2026-12-05 14:30 not sent");
        assert_eq!(unsent(&two), "2 captures not sent");
    }

    #[test]
    fn upload_words_say_how_upload_ended_when_its_sheet_was_closed() {
        let two = [
            PathBuf::from("/data/captures/wartui-2026-12-05-14-30-07.db"),
            PathBuf::from("/data/captures/wartui-2026-12-04-09-00-00.db"),
        ];
        assert_eq!(upload_ended(&[], &[]), TextLine::new("upload finished", Tone::Text));
        assert_eq!(
            upload_ended(&[G, G], &[]),
            TextLine::new("upload: WiGLE failed", Tone::Warning)
        );
        assert_eq!(
            upload_ended(&[], &two),
            TextLine::new("upload stopped: 2 captures not sent", Tone::Warning)
        );
        assert_eq!(
            upload_ended(&[G, W], &two),
            TextLine::new("upload: WDGWars and WiGLE failed; 2 captures not sent", Tone::Warning)
        );
    }

    #[test]
    fn upload_words_fold_test_captures_when_counted() {
        assert_eq!(test_captures(1), "1 test capture, never uploaded");
        assert_eq!(test_captures(3), "3 test captures, never uploaded");
    }

    #[test]
    fn upload_words_count_captures_left_off_when_all_new_has_nothing_for_them() {
        assert_eq!(up_to_date(1), "1 capture: already uploaded, or no positions");
        assert_eq!(up_to_date(2), "2 captures: already uploaded, or no positions");
    }

    /// A store error holding [`POISON`].
    fn store_error() -> wartui_core::store::StoreError {
        wartui_core::store::StoreError::Create(std::io::Error::other(POISON))
    }

    /// Asserts `text` holds none of [`POISON`] and no stack's word.
    fn plain(text: &str) {
        for word in ["GATT", "257", "CCCD", "D-Bus", "os error"] {
            assert!(!text.contains(word), "{text}");
        }
        assert_eq!(wartui_bridge::reasons::stack_words_in(text), None, "{text}");
    }

    #[test]
    fn upload_words_say_check_connection_when_site_is_unreachable() {
        let url = format!("https://wdgwars.pl/{POISON}");
        let unsent = SiteError::Unsent { url: url.clone(), error: POISON.to_owned() };
        let unreached = SiteError::Unreached { url, error: POISON.to_owned() };
        assert_eq!(
            site_error(W, &unsent),
            "WDGWars could not be reached: check the phone's connection"
        );
        assert_eq!(
            site_error(G, &unreached),
            "WiGLE could not be reached: check the phone's connection"
        );
        let unread = SiteError::Unread { error: POISON.to_owned() };
        assert_eq!(site_error(W, &unread), "WDGWars sent an answer wartui could not read");
        for error in [unsent, unreached, unread] {
            plain(&site_error(G, &error));
            plain(&send_error(G, &SendError::Site(error)));
        }
    }

    #[test]
    fn upload_words_keep_sites_answer_when_site_refuses() {
        // The site's own words are what the operator acts on.
        let refused = SiteError::Refused { reason: "daily limit reached".to_owned() };
        assert_eq!(site_error(W, &refused), "WDGWars refused: daily limit reached");
        let status = SiteError::Status { code: 500, said: Some("try later".to_owned()) };
        assert_eq!(site_error(G, &status), "WiGLE answered 500: try later");
    }

    #[test]
    fn upload_words_give_the_failed_step_when_capture_fails() {
        let capture = SendError::Capture(store_error());
        assert_eq!(send_error(W, &capture), "WDGWars not sent: the capture could not be opened");
        let refusals = [
            (Refusal::Unopened(store_error()), CAPTURE_UNOPENED),
            (Refusal::Unread(store_error()), CAPTURE_UNREAD),
            (
                Refusal::Export(CoreExportError::Io(std::io::Error::other(POISON))),
                UPLOAD_FILE_UNWRITTEN,
            ),
            (Refusal::Write(std::io::Error::other(POISON)), UPLOAD_FILE_UNWRITTEN),
        ];
        for (refused, words) in refusals {
            let text = refusal(&refused);
            assert_eq!(text, words, "{refused:?}");
            plain(&text);
        }
        assert_eq!(refusal(&Refusal::Running), NOT_ENDED);
        assert_eq!(jargon_in(NOT_ENDED), None);
        assert_eq!(refusal(&Refusal::NoCredentials), "no upload credentials");
        assert_eq!(refusal(&Refusal::Canceled), "canceled");
    }

    #[test]
    fn export_failed_gives_the_failed_step_when_export_fails() {
        let failures = [
            (ExportError::Open(store_error()), CAPTURE_UNOPENED),
            (ExportError::Create(std::io::Error::other(POISON)), EXPORT_FILE_UNCREATED),
            (
                ExportError::Export(CoreExportError::Io(std::io::Error::other(POISON))),
                EXPORT_UNWRITTEN,
            ),
        ];
        for (error, words) in failures {
            let text = export_failed(&error);
            assert_eq!(text, words, "{error:?}");
            plain(&text);
        }
    }

    #[test]
    fn upload_words_count_cells_when_some_rows_are() {
        let mut summary = folded(1_234);
        summary.cells = KindStats { networks: 120, sightings: 240, rows: 120 };
        summary.rows += 120;
        let line = |site| super::ready(&prepared(site, vec![part(9, 9, summary.clone())]));
        assert_eq!(line(W), "WDGWars  12,580 sightings  1,354 deduped  120 from cells");
        assert_eq!(line(G), "WiGLE  1,354 sightings  no dedup  120 from cells");
        plain(&line(W));
        let files = vec![PathBuf::from("a.csv.gz")];
        assert_eq!(
            exported(&ExportDone { files, summary: summary.clone() }).text,
            "12,580 sightings  1,354 deduped  120 from cells in 1 file"
        );
    }

    #[test]
    fn exported_counts_files_when_export_is_split() {
        let files = vec![PathBuf::from("a-1.csv.gz"), PathBuf::from("a-2.csv.gz")];
        let line = exported(&ExportDone { files, summary: folded(81_234) });
        assert_eq!(line, TextLine::new("812,340 sightings  81,234 deduped in 2 files", Tone::Ok));
        let summary = ExportSummary { unpositioned: 5, ..folded(1_234) };
        let line = exported(&ExportDone { files: vec![PathBuf::from("a.csv.gz")], summary });
        assert_eq!(
            line,
            TextLine::new(
                "12,340 sightings  1,234 deduped in 1 file; 5 rows left out: no position",
                Tone::Warning
            )
        );
    }
}
