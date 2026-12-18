//! An upload's and an export's wording.
//!
//! Each line keeps `wartui upload`'s meaning (`crates/wartui/README.md` § "Uploading") in the few
//! words a 480 px line holds, and each names its site, since both sites share a page.
//!
//! A failure is worded by the step that failed, never by its error's chain, which holds SQLite's,
//! the OS's or the network library's words. `wartui_app::upload` logs a refusal's and an unopened
//! capture's error, and the export's caller logs its own (`crate::captures`). A site's own answer is
//! what the operator acts on, so it is shown.

use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use jiff::civil::DateTime;
use wartui_app::capture::{CaptureRow, ExportDone, Uploads, started};
use wartui_app::export::ExportError;
use wartui_app::upload::wdgwars::{CountValue, JobState, Last, Unfollowed, Waited};
use wartui_app::upload::{
    Missing, Outcome, PartOutcome, Prepare, Prepared, Progress, Refusal, SendError, SiteError,
    SiteRefusal,
};
use wartui_app::zone;
use wartui_core::export::ExportError as CoreExportError;
use wartui_core::store::{UploadRecord, UploadSite};

use super::thousands;
use crate::ui::Tone;

/// The upload page's title while the captures are read.
pub const PREPARING_TITLE: &str = "Preparing";
/// And its line.
pub const PREPARING: &str = "preparing the upload...";
/// What Exit shows while a canceled prepare deletes what it built.
pub const STOPPING_UPLOAD: &str = "stopping the upload...";
/// The title when no site has keys.
pub const NO_KEYS_TITLE: &str = "No upload keys";
/// The title when the capture holds test data.
pub const TEST_DATA_TITLE: &str = "Test data";
/// Why a capture of test data is not uploaded. On the Pager only `--sim` makes one.
pub const TEST_DATA: &str = "a --sim capture is never uploaded";
/// The title when the capture cannot be read or its upload built.
pub const CANNOT_UPLOAD_TITLE: &str = "Cannot upload";
/// The title when no site has anything to send.
pub const NOTHING_TITLE: &str = "Nothing to upload";
/// The confirm's title for one capture.
pub const CONFIRM_TITLE: &str = "Upload?";
/// The confirm's title for every capture's new rows.
pub const CONFIRM_ALL_NEW_TITLE: &str = "Upload all new?";
/// The title while the upload is sent.
pub const SENDING_TITLE: &str = "Uploading";
/// The title once every send has ended, however it ended.
pub const SENT_TITLE: &str = "Upload finished";
/// "Upload all new" with no capture in the loot.
pub const NO_CAPTURES: &str = "no captures yet";
/// "Upload all new" with captures and none to send, whose reasons follow.
pub const NOTHING_TO_SEND: &str = "nothing to send";
/// The export page's title while it runs.
pub const EXPORTING_TITLE: &str = "Exporting";
/// And its line.
pub const EXPORTING: &str = "exporting...";
/// The export page's title when it wrote a CSV.
pub const EXPORTED_TITLE: &str = "Exported";
/// The export page's title when it wrote none.
pub const NOT_EXPORTED_TITLE: &str = "Not exported";
/// The line when the export's thread ended without a result.
pub const EXPORT_STOPPED: &str = "the export stopped unexpectedly";
/// The notice when an upload ends while its page is not up and no site failed.
pub const UPLOAD_FINISHED: &str = "upload finished";
/// The notice when B leaves an upload's confirm.
pub const NOT_UPLOADED: &str = "not uploaded";
/// The line when the thread preparing an upload ended without a result.
pub const PREPARE_STOPPED: &str = "preparing stopped unexpectedly";
/// The line when the thread sending an upload ended before every site said its outcome.
pub const UPLOAD_STOPPED: &str = "the upload stopped unexpectedly";
/// The line when "Upload this capture" finds no capture running.
pub const NO_CAPTURE_RUNNING: &str = "no capture is running";

/// Why an upload or an export did not go: the capture could not be opened.
pub const CAPTURE_UNOPENED: &str = "the capture could not be opened";
/// Why an upload or an export did not go: the capture could not be read.
pub const CAPTURE_UNREAD: &str = "the capture could not be read";
/// Why an upload did not go: its file could not be written.
pub const UPLOAD_FILE_UNWRITTEN: &str = "the upload's file could not be written";
/// Why an export wrote nothing: its file could not be made.
pub const EXPORT_FILE_UNCREATED: &str = "the export's file could not be created";
/// Why an export wrote nothing: a row could not be written.
pub const EXPORT_UNWRITTEN: &str = "the export could not be written";

/// A site's line when its send's thread ended without an outcome.
#[must_use]
pub fn site_stopped(site: UploadSite) -> String {
    format!("{}: {UPLOAD_STOPPED}", site_name(site))
}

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

/// What a site called an upload it queued: `job 42` for WDGWars, WiGLE's transaction id as it is.
#[must_use]
pub fn upload_name(site: UploadSite, job: &str) -> String {
    match site {
        UploadSite::Wdgwars => format!("job {job}"),
        UploadSite::Wigle => job.to_owned(),
    }
}

/// `bytes` in decimal units, the ones WDGWars' limit is given in: `56 kB`, `12.3 MB`, `40 MB`.
#[must_use]
pub fn size(bytes: u64) -> String {
    const MB: u64 = 1_000_000;
    // kB round up, so anything over 999 kB would read `1000 kB`.
    let kb = bytes.div_ceil(1_000);
    if kb < 1_000 {
        return format!("{kb} kB");
    }
    let mb = format!("{:.1}", bytes as f64 / MB as f64);
    format!("{} MB", mb.strip_suffix(".0").unwrap_or(&mb))
}

/// Unix milliseconds as the Pager's local time to the minute, `12-01 14:30`.
#[must_use]
pub fn local_minute(ms: i64) -> String {
    zone::local(ms).strftime("%m-%d %H:%M").to_string()
}

/// A capture's date from its name, `2026-12-05 14:30:07`, or its file name when it is not named
/// for one.
#[must_use]
pub fn capture_date(path: &Path) -> String {
    started(path).map_or_else(|| file_name(path), date)
}

/// A listed capture's date, `2026-12-05 14:30:07`.
#[must_use]
pub fn row_date(row: &CaptureRow) -> String {
    date(row.started)
}

/// `at` as a capture's date is shown, `2026-12-05 14:30:07`.
fn date(at: DateTime) -> String {
    at.strftime("%Y-%m-%d %H:%M:%S").to_string()
}

/// A capture's row on the Captures list, `2026-12-05 14:30:07  12.3 MB`.
#[must_use]
pub fn capture_line(row: &CaptureRow) -> String {
    format!("{}  {}", row_date(row), size(row.bytes))
}

/// What a capture's row says of its uploads, `WDGWars 12-05 15:02  WiGLE never`, or `unreadable`
/// as a warning.
#[must_use]
pub fn last_uploads(uploads: &Uploads) -> (String, Tone) {
    let when = |site, record: &Option<UploadRecord>| {
        let at =
            record.as_ref().map_or_else(|| "never".to_owned(), |r| local_minute(r.uploaded_at_ms));
        format!("{} {at}", site_name(site))
    };
    match uploads {
        Uploads::Unreadable => ("unreadable".to_owned(), Tone::Warning),
        Uploads::Read { wdgwars, wigle, .. } => (
            format!("{}  {}", when(UploadSite::Wdgwars, wdgwars), when(UploadSite::Wigle, wigle)),
            Tone::Hint,
        ),
    }
}

/// A path's file name, or the whole path when it has none.
#[must_use]
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// `error` and each of its sources, joined by `: `, for the log.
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

/// The no-keys page's lines: the file to edit, then the table to add to it. `config` is the
/// config file read, else the default file's name.
#[must_use]
pub fn no_keys(config: Option<&Path>) -> Vec<(String, Tone)> {
    let file = config.map_or_else(|| "wartui.toml".to_owned(), |path| path.display().to_string());
    vec![
        (format!("add keys to {file}:"), Tone::Text),
        ("[api-keys]".to_owned(), Tone::Hint),
        (r#"wdgwars = "...""#.to_owned(), Tone::Hint),
        (r#"wigle-name = "...""#.to_owned(), Tone::Hint),
        (r#"wigle-token = "...""#.to_owned(), Tone::Hint),
    ]
}

/// `n` test captures folded into one line by "Upload all new".
#[must_use]
pub fn test_captures(n: usize) -> String {
    if n == 1 {
        "1 test capture, never uploaded".to_owned()
    } else {
        format!("{n} test captures, never uploaded")
    }
}

/// `n` captures with nothing new, which "Upload all new" leaves off.
#[must_use]
pub fn nothing_new(n: usize) -> String {
    if n == 1 {
        "1 capture with nothing new".to_owned()
    } else {
        format!("{n} captures with nothing new")
    }
}

/// Why the whole upload of a capture is refused: the step that failed.
#[must_use]
pub fn refusal(refusal: &Refusal) -> String {
    match refusal {
        Refusal::TestData => TEST_DATA.to_owned(),
        // Their own words, which carry no source.
        Refusal::NoCredentials | Refusal::Canceled => refusal.to_string(),
        Refusal::Unopened(_) => CAPTURE_UNOPENED.to_owned(),
        Refusal::Unread(_) | Refusal::Export(CoreExportError::Sqlite(_)) => {
            CAPTURE_UNREAD.to_owned()
        }
        Refusal::Export(CoreExportError::Io(_)) | Refusal::Write(_) => {
            UPLOAD_FILE_UNWRITTEN.to_owned()
        }
    }
}

/// Why a site alone is not sent to. Each names its site.
#[must_use]
pub fn site_refusal(refusal: &SiteRefusal) -> String {
    match refusal {
        SiteRefusal::Missing(Missing::WdgwarsKey) => "WDGWars needs a wdgwars key".to_owned(),
        SiteRefusal::Missing(Missing::WigleNameAndToken) => {
            "WiGLE needs wigle-name and wigle-token".to_owned()
        }
        SiteRefusal::Missing(Missing::WigleName) => {
            "WiGLE needs wigle-name as well as wigle-token".to_owned()
        }
        SiteRefusal::Missing(Missing::WigleToken) => {
            "WiGLE needs wigle-token as well as wigle-name".to_owned()
        }
    }
}

/// Why `site` has nothing to send, or `None` when it is ready.
#[must_use]
pub fn not_sent(site: UploadSite, outcome: &Prepare) -> Option<String> {
    let label = site_name(site);
    match outcome {
        Prepare::Ready(_) => None,
        Prepare::NothingNew { previous, .. } => {
            Some(format!("{label} nothing new since {}", upload_name(site, &previous.job)))
        }
        Prepare::NoRows(_) => Some(format!("{label} no positioned rows yet")),
        Prepare::Refused(refusal) => Some(site_refusal(refusal)),
    }
}

/// A ready site on the confirm: `WDGWars  812,345 sightings  81,234 deduped`, the sightings and
/// the rows they fold into, or the sightings sent when nothing folds them,
/// `WiGLE  143,789 sightings  no dedup`.
/// The size shows as each part goes ([`sending`]).
#[must_use]
pub fn ready(prepared: &Prepared) -> String {
    let (site, summary) = (site_name(prepared.site()), prepared.summary());
    let rows = thousands(summary.rows);
    if prepared.deduped() {
        format!("{site}  {} sightings  {rows} deduped", thousands(summary.sightings()))
    } else {
        format!("{site}  {rows} sightings  no dedup")
    }
}

/// The upload a ready site's follows on from, `  last: job 42 12-01 14:30` or `  first upload`,
/// then `, in 3 uploads` when it goes in `parts` files.
#[must_use]
pub fn previous(site: UploadSite, previous: Option<&UploadRecord>, parts: usize) -> String {
    let mut line = match previous {
        Some(record) => format!(
            "  last: {} {}",
            upload_name(site, &record.job),
            local_minute(record.uploaded_at_ms)
        ),
        None => "  first upload".to_owned(),
    };
    if parts > 1 {
        let _ = write!(line, ", in {parts} uploads");
    }
    line
}

/// A site's line while part `n` of `of`, a file of `bytes`, goes up: `WDGWars 2/3 sending 18 MB`,
/// or `WDGWars sending 18 MB` when it is the only one.
#[must_use]
pub fn sending(site: UploadSite, n: usize, of: usize, bytes: u64) -> String {
    if of > 1 {
        format!("{} {n}/{of} sending {}", site_name(site), size(bytes))
    } else {
        format!("{} sending {}", site_name(site), size(bytes))
    }
}

/// A site's line for a capture B stopped before it went.
#[must_use]
pub fn stopped(site: UploadSite) -> String {
    format!("{} not sent: stopped", site_name(site))
}

/// The captures B stopped before they went: one by its date, more by their count.
#[must_use]
pub fn unsent(captures: &[PathBuf]) -> String {
    match captures {
        [one] => format!("{} not sent", capture_date(one)),
        more => format!("{} captures not sent", more.len()),
    }
}

/// A site's line while an earlier capture is sent.
#[must_use]
pub fn waiting(site: UploadSite, bytes: u64) -> String {
    format!("{} waits to send {}", site_name(site), size(bytes))
}

/// `site`'s line while its upload goes: the part being sent, then a WDGWars job while it is
/// followed.
#[must_use]
pub fn progress(site: UploadSite, progress: &Progress) -> String {
    match progress {
        Progress::Part { n, of, bytes } => sending(site, *n, *of, *bytes),
        Progress::Queued { job, .. } => format!("WDGWars job {job} queued"),
        Progress::State { job, state } => format!("WDGWars job {job} {}", state_name(*state)),
        Progress::PollFailed { job, .. } => format!("WDGWars job {job}: poll failed, retrying"),
    }
}

const fn state_name(state: JobState) -> &'static str {
    match state {
        JobState::Queued => "queued",
        JobState::Processing => "processing",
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
        // The network library's words are left out. A send's answer may be what was lost, so
        // the site may hold the file; a retry is the remedy either way.
        SiteError::Unsent { .. } | SiteError::Unreached { .. } => {
            format!("{label} could not be reached: check the Pager's connection")
        }
        SiteError::LoginRequired { .. } => format!("{label} wants a login, not the key"),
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
        SiteError::UnknownState { quoted } => {
            format!("{label} sent an unknown job status: {quoted}")
        }
    }
}

/// Why the upload to `site` did not end recorded. Each names its site.
#[must_use]
pub fn send_error(site: UploadSite, error: &SendError) -> String {
    let label = site_name(site);
    match error {
        SendError::NoConsent => format!("{label} not sent: the yes was for another upload"),
        SendError::Capture(_) => format!("{label} not sent: {CAPTURE_UNOPENED}"),
        SendError::Site(error) => site_error(site, error),
        // The site holds the rows and the capture no cutoff.
        SendError::Unrecorded { job, .. } => {
            format!(
                "{label} sent as {}, not recorded: a retry sends it again",
                upload_name(site, job)
            )
        }
    }
}

/// Why a WDGWars job was not followed to its end.
fn unfollowed(unfollowed: &Unfollowed) -> String {
    match unfollowed {
        Unfollowed::Unreadable(error) => site_error(UploadSite::Wdgwars, error),
        Unfollowed::TimedOut { secs, last: Some(Last::State(state)) } => {
            format!("still {} after {secs} s", state_name(*state))
        }
        // The polls' failure reads apart from a slow import.
        Unfollowed::TimedOut { secs, last: Some(Last::PollFailed(error)) } => {
            format!("no answer in {secs} s: {}", site_error(UploadSite::Wdgwars, error))
        }
        Unfollowed::TimedOut { secs, last: None } => format!("no answer in {secs} s"),
    }
}

/// A site's lines once its upload has ended, each with its tone: a retry is called for when it is
/// a fault, and a warning stands for an upload that went with something left unknown. An unsplit
/// upload has one line. A split one has a line per part attempted, `2/3 WDGWars job 42: ...`, so
/// every job and transaction shows, then `WDGWars 2/3 sent`.
#[must_use]
pub fn outcome(site: UploadSite, outcome: &Outcome) -> Vec<(String, Tone)> {
    let tone = |failed| if failed { Tone::Fault } else { Tone::Ok };
    let of = outcome.parts;
    if of == 1 {
        let failed = outcome.failed();
        return outcome
            .attempted
            .iter()
            .map(|part| part_outcome(site, part, tone(failed)))
            .collect();
    }
    let mut lines: Vec<(String, Tone)> = (1..)
        .zip(&outcome.attempted)
        .map(|(n, part)| {
            let (line, tone) = part_outcome(site, part, tone(part.failed()));
            (format!("{n}/{of} {line}"), tone)
        })
        .collect();
    let sent = format!("{} {}/{of} sent", site_name(site), outcome.sent());
    lines.push((sent, tone(outcome.failed())));
    lines
}

/// How one part sent to `site` ended, as [`outcome`] words it, `tone` being Ok or a fault as a
/// retry is called for.
fn part_outcome(site: UploadSite, outcome: &PartOutcome, tone: Tone) -> (String, Tone) {
    match outcome {
        PartOutcome::SendFailed(error) => (send_error(site, error), Tone::Fault),
        PartOutcome::Wigle { queued, unrecorded } => {
            let mut line = format!("WiGLE queued {}", queued.trans_id);
            if let Some(warning) = &queued.warning {
                let _ = write!(line, "; warns: {warning}");
            }
            if unrecorded.is_some() {
                line.push_str("; result not recorded");
                return (line, Tone::Warning);
            }
            (line, tone)
        }
        PartOutcome::Wdgwars { job, waited, unrecorded, .. } => {
            let (mut line, tone) = match waited {
                Waited::Done(counts) if counts.is_empty() => {
                    (format!("WDGWars job {job}: done, no counts"), tone)
                }
                Waited::Done(counts) => {
                    let counts: Vec<String> = counts
                        .iter()
                        .map(|count| format!("{} {}", count.name, count_value(&count.value)))
                        .collect();
                    (format!("WDGWars job {job}: {}", counts.join(" ")), tone)
                }
                Waited::Unfollowed(why) => (
                    format!("WDGWars job {job} queued; see wdgwars.pl ({})", unfollowed(why)),
                    if tone == Tone::Fault { tone } else { Tone::Warning },
                ),
                Waited::Failed(message) => (format!("WDGWars job {job} failed: {message}"), tone),
            };
            if unrecorded.is_some() {
                line.push_str("; its end not recorded");
            }
            (line, tone)
        }
    }
}

fn count_value(value: &CountValue) -> String {
    match value {
        CountValue::Number(n) => thousands(*n),
        CountValue::Text(text) => text.clone(),
    }
}

/// The notice for an upload that ended while its page was not up: `failed` are the sites whose
/// upload needs a retry, and `unsent` the captures B stopped before.
#[must_use]
pub fn upload_ended(failed: &[UploadSite], unsent: &[PathBuf]) -> String {
    let mut sites: Vec<&str> = failed.iter().map(|&site| site_name(site)).collect();
    sites.sort_unstable();
    sites.dedup();
    match (sites.is_empty(), unsent.is_empty()) {
        (true, true) => UPLOAD_FINISHED.to_owned(),
        (false, true) => format!("upload: {} failed", sites.join(" and ")),
        (true, false) => format!("upload stopped: {}", self::unsent(unsent)),
        (false, false) => {
            format!("upload: {} failed; {}", sites.join(" and "), self::unsent(unsent))
        }
    }
}

/// What an export wrote: `812,345 sightings  81,234 deduped`, as the upload's confirm reads, the
/// rows left out for want of a position, and each file's full path, to copy it off with `scp`.
#[must_use]
pub fn exported(done: &ExportDone) -> Vec<(String, Tone)> {
    let summary = &done.summary;
    let written = format!(
        "{} sightings  {} deduped",
        thousands(summary.sightings()),
        thousands(summary.rows)
    );
    let mut lines = vec![(written, Tone::Ok)];
    if summary.unpositioned > 0 {
        lines.push((
            format!("{} rows left out: no position", thousands(summary.unpositioned)),
            Tone::Warning,
        ));
    }
    lines.extend(done.files.iter().map(|file| (file.display().to_string(), Tone::Text)));
    lines
}

/// Why an export wrote nothing: the step that failed.
#[must_use]
pub fn export_failed(error: &ExportError) -> String {
    match error {
        ExportError::Exists(_) => "already exported".to_owned(),
        ExportError::IsCapture(_) => "the export's name is the capture's".to_owned(),
        ExportError::Open(_) => CAPTURE_UNOPENED.to_owned(),
        ExportError::Create(_) => EXPORT_FILE_UNCREATED.to_owned(),
        ExportError::Export(CoreExportError::Sqlite(_)) => CAPTURE_UNREAD.to_owned(),
        ExportError::Export(CoreExportError::Io(_)) => EXPORT_UNWRITTEN.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use wartui_app::upload::testing::{EPOCH_MS, part, prepared};
    use wartui_app::upload::wdgwars::{Count, CountValue, JobState, Last, Unfollowed, Waited};
    use wartui_app::upload::{
        Missing, Outcome, PartOutcome, Prepare, Progress, Refusal, SendError, SiteError,
        SiteRefusal, wdgwars, wigle,
    };
    use wartui_core::export::{ExportSummary, KindStats};
    use wartui_core::store::{StoreError, UploadRecord, UploadSite};

    use super::*;
    use wartui_app::capture::ExportDone;

    const W: UploadSite = UploadSite::Wdgwars;
    const G: UploadSite = UploadSite::Wigle;

    fn record(job: &str) -> UploadRecord {
        UploadRecord { job: job.to_owned(), uploaded_at_ms: EPOCH_MS, rows: 1 }
    }

    fn rows(n: u64) -> ExportSummary {
        ExportSummary { rows: n, ..Default::default() }
    }

    /// `n` rows folded from ten times as many Wi-Fi sightings.
    fn folded(n: u64) -> ExportSummary {
        let wifi = KindStats { networks: n, sightings: n * 10, rows: n };
        ExportSummary { rows: n, wifi, ..Default::default() }
    }

    fn refused(missing: Missing) -> String {
        site_refusal(&SiteRefusal::Missing(missing))
    }

    /// A one-part upload that ended as `last`.
    fn one(last: PartOutcome) -> Outcome {
        Outcome { parts: 1, attempted: vec![last] }
    }

    /// The one line [`outcome`] gives an unsplit upload.
    fn single(site: UploadSite, ended: &Outcome) -> (String, Tone) {
        let lines = outcome(site, ended);
        let [line] = lines.as_slice() else { panic!("{lines:?}") };
        line.clone()
    }

    fn wdgwars_done(counts: Vec<Count>) -> Outcome {
        one(PartOutcome::Wdgwars {
            job: 42,
            url: "http://127.0.0.1:9/job/42".to_owned(),
            waited: Waited::Done(counts),
            unrecorded: None,
        })
    }

    fn wdgwars_waited(waited: Waited) -> Outcome {
        one(PartOutcome::Wdgwars {
            job: 42,
            url: "http://127.0.0.1:9/job/42".to_owned(),
            waited,
            unrecorded: None,
        })
    }

    fn wigle_queued(warning: Option<&str>, unrecorded: Option<StoreError>) -> Outcome {
        let queued = wigle::Queued {
            trans_id: "20261122-00017".to_owned(),
            warning: warning.map(str::to_owned),
        };
        one(PartOutcome::Wigle { queued, unrecorded })
    }

    fn count(name: &str, value: CountValue) -> Count {
        Count { name: name.to_owned(), value }
    }

    #[test]
    fn upload_words_name_failed_sites_when_upload_ended_with_failures() {
        assert_eq!(upload_ended(&[], &[]), "upload finished");
        assert_eq!(upload_ended(&[G], &[]), "upload: WiGLE failed");
        assert_eq!(upload_ended(&[G, W, G], &[]), "upload: WDGWars and WiGLE failed");
    }

    #[test]
    fn upload_words_name_unsent_captures_when_upload_was_stopped() {
        let one = [PathBuf::from("/root/loot/wartui/wartui-2026-12-05-14-30-07.db")];
        let two =
            [one[0].clone(), PathBuf::from("/root/loot/wartui/wartui-2026-12-04-09-00-00.db")];
        assert_eq!(unsent(&one), "2026-12-05 14:30:07 not sent");
        assert_eq!(unsent(&two), "2 captures not sent");
        assert_eq!(upload_ended(&[], &two), "upload stopped: 2 captures not sent");
        assert_eq!(upload_ended(&[G], &one), "upload: WiGLE failed; 2026-12-05 14:30:07 not sent");
        assert_eq!(stopped(W), "WDGWars not sent: stopped");
    }

    #[test]
    fn upload_words_name_site_when_its_send_stopped_unexpectedly() {
        assert_eq!(site_stopped(G), "WiGLE: the upload stopped unexpectedly");
        assert_eq!(site_stopped(W), "WDGWars: the upload stopped unexpectedly");
    }

    #[test]
    fn upload_words_size_in_decimal_units_when_bytes_vary() {
        assert_eq!(size(55_001), "56 kB");
        assert_eq!(size(12_345_678), "12.3 MB");
        assert_eq!(size(wdgwars::MAX_CSV), "40 MB");
    }

    #[test]
    fn upload_words_size_in_megabytes_when_kilobytes_round_up_to_a_thousand() {
        assert_eq!(size(999_000), "999 kB");
        assert_eq!(size(999_001), "1 MB");
        assert_eq!(size(999_999), "1 MB");
        assert_eq!(size(1_000_000), "1 MB");
    }

    #[test]
    fn upload_words_capture_date_from_name_when_capture_is_dated() {
        let dated = Path::new("/root/loot/wartui/wartui-2026-12-05-14-30-07.db");
        assert_eq!(capture_date(dated), "2026-12-05 14:30:07");
        assert_eq!(capture_date(Path::new("/tmp/tonight.db")), "tonight.db");
    }

    #[test]
    fn upload_words_name_config_file_when_no_keys() {
        let lines = no_keys(Some(Path::new("/root/wartui.toml")));
        assert_eq!(lines[0], ("add keys to /root/wartui.toml:".to_owned(), Tone::Text));
        assert_eq!(lines[1].0, "[api-keys]");
        assert_eq!(no_keys(None)[0].0, "add keys to wartui.toml:");
    }

    #[test]
    fn upload_words_fold_test_captures_when_counted() {
        assert_eq!(test_captures(1), "1 test capture, never uploaded");
        assert_eq!(test_captures(3), "3 test captures, never uploaded");
        assert_eq!(nothing_new(1), "1 capture with nothing new");
        assert_eq!(nothing_new(2), "2 captures with nothing new");
    }

    /// A stack's words, which no line shows.
    const POISON: &str = "GATT status 257 CCCD D-Bus os error 16";

    #[test]
    fn upload_words_name_failed_step_when_capture_cannot_be_read() {
        assert_eq!(refusal(&Refusal::TestData), TEST_DATA);
        let poison = || std::io::Error::other(POISON);
        for (refused, said) in [
            (Refusal::Unopened(StoreError::NotACapture), CAPTURE_UNOPENED),
            (Refusal::Unread(StoreError::NotACapture), CAPTURE_UNREAD),
            (Refusal::Export(CoreExportError::Io(poison())), UPLOAD_FILE_UNWRITTEN),
            (Refusal::Write(poison()), UPLOAD_FILE_UNWRITTEN),
        ] {
            assert_eq!(refusal(&refused), said, "{refused:?}");
        }
        assert_eq!(refusal(&Refusal::NoCredentials), "no upload credentials");
    }

    #[test]
    fn upload_words_name_failed_step_when_export_fails_in_stack_words() {
        let poison = || std::io::Error::other(POISON);
        for (error, said) in [
            (ExportError::Open(StoreError::NotACapture), CAPTURE_UNOPENED),
            (ExportError::Create(poison()), EXPORT_FILE_UNCREATED),
            (ExportError::Export(CoreExportError::Io(poison())), EXPORT_UNWRITTEN),
        ] {
            assert_eq!(export_failed(&error), said, "{error:?}");
        }
    }

    #[test]
    fn upload_words_leave_out_network_words_when_site_is_not_reached() {
        let url = || "http://127.0.0.1:9/upload".to_owned();
        for (site, error, said) in [
            (
                W,
                SiteError::Unsent { url: url(), error: POISON.to_owned() },
                "WDGWars could not be reached: check the Pager's connection",
            ),
            (
                G,
                SiteError::Unreached { url: url(), error: POISON.to_owned() },
                "WiGLE could not be reached: check the Pager's connection",
            ),
            (
                W,
                SiteError::Unread { error: POISON.to_owned() },
                "WDGWars sent an answer wartui could not read",
            ),
        ] {
            assert_eq!(site_error(site, &error), said);
            assert_eq!(send_error(site, &SendError::Site(error)), said);
        }
    }

    #[test]
    fn upload_words_say_canceled_when_prepare_was_canceled() {
        assert_eq!(refusal(&Refusal::Canceled), "canceled");
    }

    #[test]
    fn upload_words_name_missing_key_when_site_lacks_credentials() {
        assert_eq!(
            site_refusal(&SiteRefusal::Missing(Missing::WdgwarsKey)),
            "WDGWars needs a wdgwars key"
        );
        assert_eq!(refused(Missing::WigleNameAndToken), "WiGLE needs wigle-name and wigle-token");
        assert_eq!(refused(Missing::WigleName), "WiGLE needs wigle-name as well as wigle-token");
        assert_eq!(refused(Missing::WigleToken), "WiGLE needs wigle-token as well as wigle-name");
    }

    #[test]
    fn upload_words_say_why_not_sent_when_site_is_not_ready() {
        let nothing = Prepare::NothingNew { previous: record("42"), summary: rows(0) };
        assert_eq!(not_sent(W, &nothing).unwrap(), "WDGWars nothing new since job 42");
        let nothing = Prepare::NothingNew { previous: record("20261122-00017"), summary: rows(0) };
        assert_eq!(not_sent(G, &nothing).unwrap(), "WiGLE nothing new since 20261122-00017");
        assert_eq!(not_sent(G, &Prepare::NoRows(rows(0))).unwrap(), "WiGLE no positioned rows yet");
        let missing = Prepare::Refused(SiteRefusal::Missing(Missing::WigleToken));
        assert_eq!(not_sent(G, &missing).unwrap(), refused(Missing::WigleToken));
        let ready = Prepare::Ready(prepared(W, vec![part(10, 10, rows(1))], None));
        assert_eq!(not_sent(W, &ready), None);
    }

    #[test]
    fn upload_words_give_sightings_and_rows_when_site_is_ready() {
        let ready = prepared(W, vec![part(412_345, 55_001, folded(81_234))], None);
        assert_eq!(super::super::ready(&ready), "WDGWars  812,340 sightings  81,234 deduped");
        assert_eq!(previous(W, None, 1), "  first upload");
        let last = previous(W, Some(&record("42")), 1);
        assert!(last.starts_with("  last: job 42 "), "{last}");
        // The local time to the minute, whatever the zone.
        assert_eq!(last.len(), "  last: job 42 05-01 13:34".len(), "{last}");
    }

    #[test]
    fn upload_words_count_sightings_sent_when_not_deduped() {
        // One more was heard and left out, having no position: the count is what is sent.
        let wifi = KindStats { networks: 2, sightings: 143_790, rows: 143_789 };
        let sent = ExportSummary { rows: 143_789, unpositioned: 1, wifi, ..Default::default() };
        let ready = prepared(G, vec![part(412_345, 55_001, sent)], None);
        assert_eq!(super::super::ready(&ready), "WiGLE  143,789 sightings  no dedup");
    }

    #[test]
    fn upload_words_count_uploads_when_split() {
        let last = previous(W, Some(&record("42")), 3);
        assert!(last.starts_with("  last: job 42 ") && last.ends_with(", in 3 uploads"), "{last}");
        assert_eq!(previous(G, None, 2), "  first upload, in 2 uploads");
        assert_eq!(sending(W, 2, 3, 18_000_000), "WDGWars 2/3 sending 18 MB");
        let part = Progress::Part { n: 1, of: 2, bytes: 18_000_000 };
        assert_eq!(progress(G, &part), "WiGLE 1/2 sending 18 MB");
    }

    #[test]
    fn upload_words_name_each_part_transaction_when_split() {
        let queued = |trans_id: &str| PartOutcome::Wigle {
            queued: wigle::Queued { trans_id: trans_id.to_owned(), warning: None },
            unrecorded: None,
        };
        let failed = PartOutcome::SendFailed(SendError::Site(SiteError::TooLarge));
        let ended = Outcome { parts: 3, attempted: vec![queued("20261122-00017"), failed] };
        assert_eq!(
            outcome(G, &ended),
            [
                ("1/3 WiGLE queued 20261122-00017".to_owned(), Tone::Ok),
                ("2/3 WiGLE refused it as too large".to_owned(), Tone::Fault),
                ("WiGLE 1/3 sent".to_owned(), Tone::Fault),
            ]
        );
    }

    #[test]
    fn upload_words_name_each_part_job_when_split() {
        let job = |job: u64, unrecorded: Option<StoreError>| PartOutcome::Wdgwars {
            job,
            url: String::new(),
            waited: Waited::Done(vec![count("imported", CountValue::Number(1_200))]),
            unrecorded,
        };
        let ended = Outcome {
            parts: 2,
            attempted: vec![job(41, Some(StoreError::NotACapture)), job(42, None)],
        };
        let lines = outcome(W, &ended);
        assert_eq!(
            lines,
            [
                (
                    "1/2 WDGWars job 41: imported 1,200; its end not recorded".to_owned(),
                    Tone::Fault
                ),
                ("2/2 WDGWars job 42: imported 1,200".to_owned(), Tone::Ok),
                ("WDGWars 2/2 sent".to_owned(), Tone::Fault),
            ]
        );
        // Each fits the 480 px line's ~50 characters, or nearly.
        assert!(lines.iter().all(|(line, _)| line.len() <= 56), "{lines:?}");
    }

    #[test]
    fn upload_words_follow_job_when_wdgwars_reports_progress() {
        assert_eq!(sending(W, 1, 1, 55_001), "WDGWars sending 56 kB");
        assert_eq!(waiting(G, 55_001), "WiGLE waits to send 56 kB");
        assert_eq!(
            progress(W, &Progress::Queued { job: 42, n: 1, of: 1 }),
            "WDGWars job 42 queued"
        );
        let state = Progress::State { job: 42, state: JobState::Processing };
        assert_eq!(progress(W, &state), "WDGWars job 42 processing");
        let failed = Progress::PollFailed { job: 42, error: SiteError::NotText };
        assert_eq!(progress(W, &failed), "WDGWars job 42: poll failed, retrying");
    }

    #[test]
    fn upload_words_word_each_site_error_when_site_did_otherwise() {
        let reason = |text: &str| Some(text.to_owned());
        let cases = [
            (
                W,
                SiteError::Unsent { url: "http://x".into(), error: "reset".into() },
                "WDGWars could not be reached: check the Pager's connection",
            ),
            (
                G,
                SiteError::Unreached { url: "http://x".into(), error: "timed out".into() },
                "WiGLE could not be reached: check the Pager's connection",
            ),
            (
                W,
                SiteError::LoginRequired { location: "/login/".into() },
                "WDGWars wants a login, not the key",
            ),
            (W, SiteError::Redirected { location: reason("/else") }, "WDGWars redirected to /else"),
            (G, SiteError::Redirected { location: None }, "WiGLE redirected to nowhere"),
            (
                W,
                SiteError::CredentialsRejected { reason: reason("bad key") },
                "WDGWars rejected the key: bad key",
            ),
            (
                G,
                SiteError::CredentialsRejected { reason: None },
                "WiGLE rejected the name and token",
            ),
            (W, SiteError::TooLarge, "WDGWars refused it as too large"),
            (G, SiteError::TooManyUploads { reason: None }, "WiGLE: too many uploads today"),
            (
                G,
                SiteError::Status { code: 400, said: reason("bad file") },
                "WiGLE answered 400: bad file",
            ),
            (
                W,
                SiteError::Unread { error: "reset".into() },
                "WDGWars sent an answer wartui could not read",
            ),
            (G, SiteError::NotText, "WiGLE's answer is not UTF-8"),
            (
                W,
                SiteError::NotJson { quoted: "<html>".into() },
                "WDGWars answered with non-JSON: <html>",
            ),
            (G, SiteError::Refused { reason: "too small".into() }, "WiGLE refused: too small"),
            (G, SiteError::Unnamed { quoted: "{}".into() }, "WiGLE named no transaction: {}"),
            (
                W,
                SiteError::UnknownState { quoted: "{}".into() },
                "WDGWars sent an unknown job status: {}",
            ),
        ];
        for (site, error, line) in cases {
            assert_eq!(site_error(site, &error), line);
        }
    }

    #[test]
    fn upload_words_word_each_send_error_when_upload_did_not_end_recorded() {
        assert_eq!(
            send_error(W, &SendError::NoConsent),
            "WDGWars not sent: the yes was for another upload"
        );
        let capture = SendError::Capture(StoreError::ReadOnly(PathBuf::from("/tmp/a.db")));
        assert_eq!(send_error(G, &capture), "WiGLE not sent: the capture could not be opened");
        let site = SendError::Site(SiteError::TooLarge);
        assert_eq!(send_error(W, &site), "WDGWars refused it as too large");
        let unrecorded =
            SendError::Unrecorded { job: "42".to_owned(), error: StoreError::NotACapture };
        assert_eq!(
            send_error(W, &unrecorded),
            "WDGWars sent as job 42, not recorded: a retry sends it again"
        );
        let unrecorded = SendError::Unrecorded {
            job: "20261122-00017".to_owned(),
            error: StoreError::NotACapture,
        };
        assert_eq!(
            send_error(G, &unrecorded),
            "WiGLE sent as 20261122-00017, not recorded: a retry sends it again"
        );
    }

    #[test]
    fn upload_words_list_counts_when_wdgwars_job_done() {
        let counts = vec![
            count("imported", CountValue::Number(1_200)),
            count("captured", CountValue::Number(17)),
        ];
        assert_eq!(
            single(W, &wdgwars_done(counts)),
            ("WDGWars job 42: imported 1,200 captured 17".to_owned(), Tone::Ok)
        );
        assert_eq!(
            single(W, &wdgwars_done(Vec::new())),
            ("WDGWars job 42: done, no counts".to_owned(), Tone::Ok)
        );
    }

    #[test]
    fn upload_words_point_to_site_when_wdgwars_job_unfollowed() {
        let still = Unfollowed::TimedOut { secs: 30, last: Some(Last::State(JobState::Queued)) };
        assert_eq!(
            single(W, &wdgwars_waited(Waited::Unfollowed(still))),
            (
                "WDGWars job 42 queued; see wdgwars.pl (still queued after 30 s)".to_owned(),
                Tone::Warning
            )
        );
        let lost = Unfollowed::TimedOut {
            secs: 49,
            last: Some(Last::PollFailed(SiteError::Status { code: 502, said: None })),
        };
        let (line, _) = single(W, &wdgwars_waited(Waited::Unfollowed(lost)));
        assert!(line.ends_with("(no answer in 49 s: WDGWars answered 502)"), "{line}");
        let silent = Unfollowed::TimedOut { secs: 49, last: None };
        let (line, _) = single(W, &wdgwars_waited(Waited::Unfollowed(silent)));
        assert!(line.ends_with("(no answer in 49 s)"), "{line}");
        let login = Unfollowed::Unreadable(SiteError::LoginRequired { location: "/".into() });
        let (line, _) = single(W, &wdgwars_waited(Waited::Unfollowed(login)));
        assert!(line.ends_with("(WDGWars wants a login, not the key)"), "{line}");
    }

    #[test]
    fn upload_words_fault_when_wdgwars_import_failed_or_unrecorded() {
        assert_eq!(
            single(W, &wdgwars_waited(Waited::Failed("bad csv".to_owned()))),
            ("WDGWars job 42 failed: bad csv".to_owned(), Tone::Fault)
        );
        let unrecorded = one(PartOutcome::Wdgwars {
            job: 42,
            url: String::new(),
            waited: Waited::Done(Vec::new()),
            unrecorded: Some(StoreError::NotACapture),
        });
        assert_eq!(
            single(W, &unrecorded),
            ("WDGWars job 42: done, no counts; its end not recorded".to_owned(), Tone::Fault)
        );
    }

    #[test]
    fn upload_words_name_transaction_when_wigle_queued() {
        assert_eq!(
            single(G, &wigle_queued(None, None)),
            ("WiGLE queued 20261122-00017".to_owned(), Tone::Ok)
        );
        assert_eq!(
            single(G, &wigle_queued(Some("duplicate file"), None)),
            ("WiGLE queued 20261122-00017; warns: duplicate file".to_owned(), Tone::Ok)
        );
        // The row is written, so it is still a cutoff.
        assert_eq!(
            single(G, &wigle_queued(None, Some(StoreError::NotACapture))),
            ("WiGLE queued 20261122-00017; result not recorded".to_owned(), Tone::Warning)
        );
    }

    #[test]
    fn upload_words_fault_when_send_failed() {
        let failed = one(PartOutcome::SendFailed(SendError::Site(SiteError::TooManyUploads {
            reason: None,
        })));
        assert_eq!(single(G, &failed), ("WiGLE: too many uploads today".to_owned(), Tone::Fault));
    }

    #[test]
    fn upload_words_give_sightings_rows_and_path_when_exported() {
        let summary = ExportSummary { unpositioned: 5, ..folded(1_234) };
        let files = vec![PathBuf::from("/root/loot/wartui/wartui-2026-12-05-14-30-07.csv.gz")];
        let lines = exported(&ExportDone { files, summary });
        assert_eq!(
            lines,
            [
                ("12,340 sightings  1,234 deduped".to_owned(), Tone::Ok),
                ("5 rows left out: no position".to_owned(), Tone::Warning),
                ("/root/loot/wartui/wartui-2026-12-05-14-30-07.csv.gz".to_owned(), Tone::Text),
            ]
        );
    }

    #[test]
    fn upload_words_give_each_path_when_export_is_split() {
        let files: Vec<PathBuf> = (1..=2)
            .map(|n| {
                PathBuf::from(format!("/root/loot/wartui/wartui-2026-12-05-14-30-07-{n}.csv.gz"))
            })
            .collect();
        let lines = exported(&ExportDone { files, summary: folded(81_234) });
        assert_eq!(
            lines,
            [
                ("812,340 sightings  81,234 deduped".to_owned(), Tone::Ok),
                ("/root/loot/wartui/wartui-2026-12-05-14-30-07-1.csv.gz".to_owned(), Tone::Text),
                ("/root/loot/wartui/wartui-2026-12-05-14-30-07-2.csv.gz".to_owned(), Tone::Text),
            ]
        );
    }

    #[test]
    fn upload_words_read_already_exported_when_csv_exists() {
        let exists = ExportError::Exists(PathBuf::from("wartui-2026-12-05-14-30-07.csv.gz"));
        assert_eq!(export_failed(&exists), "already exported");
        let capture = ExportError::IsCapture(PathBuf::from("wartui-2026-12-05-14-30-07.csv.gz"));
        assert_eq!(export_failed(&capture), "the export's name is the capture's");
        let open = ExportError::Open(StoreError::NotACapture);
        assert_eq!(export_failed(&open), "the capture could not be opened");
    }
}
