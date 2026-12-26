//! What `wartui upload` says of an upload, from the typed values `wartui_app::upload` hands back.
//!
//! **A failure of the capture, a file or the network is the step that failed, never its error's
//! words**, as the phone words them (`wartui_mobile::wording::captures`). A store's, SQLite's or
//! the HTTP client's words name no fix. `wartui_app::upload` logs each refusal's source, each
//! site's failure, and the store's error when an upload could not be recorded. What a site
//! answered, its status and its reason, is kept: it is the site's to say.

use std::path::Path;

use jiff::Timestamp;
use wartui_app::export::NodeNames;
use wartui_app::upload::{
    Missing, Outcome, PartOutcome, Prepare, Prepared, Refusal, SendError, SiteError, SiteRefusal,
};
use wartui_core::export::ExportError;
use wartui_core::store::{UploadRecord, UploadSite, open_readonly};

use crate::export::{details, from_cells};
use crate::text::thousands;

/// What the bin crate says of a site.
pub(crate) trait Site {
    /// The site's name, as the operator reads it.
    fn label(self) -> &'static str;
    /// What the site calls an upload it queued.
    fn job(self) -> &'static str;
}

impl Site for UploadSite {
    fn label(self) -> &'static str {
        match self {
            Self::Wdgwars => "WDGWars",
            Self::Wigle => "WiGLE",
        }
    }

    fn job(self) -> &'static str {
        match self {
            Self::Wdgwars => "job",
            Self::Wigle => "transaction",
        }
    }
}

/// The site's label, possessive.
fn possessive(site: UploadSite) -> &'static str {
    match site {
        UploadSite::Wdgwars => "WDGWars'",
        UploadSite::Wigle => "WiGLE's",
    }
}

/// What the summaries of `outcomes` call the nodes of the capture at `db`. Only a ready site's
/// summary names nodes, so with none the capture is not opened: it may not exist. A capture that
/// cannot be opened names every slot by its bus name, as one whose board cannot be read does.
pub(crate) fn names(db: &Path, outcomes: &[(UploadSite, Prepare)]) -> NodeNames {
    if !outcomes.iter().any(|(_, outcome)| matches!(outcome, Prepare::Ready(_))) {
        return NodeNames::by_bus_name();
    }
    match open_readonly(db) {
        Ok(conn) => NodeNames::of(&conn),
        Err(error) => {
            tracing::warn!(%error, "cannot open the capture for its node boards; naming slots by bus name");
            NodeNames::by_bus_name()
        }
    }
}

/// What the operator is asked to send: the sightings, with the rows they fold into, the summary's
/// details, the CSV's size and its compressed size, a line each.
pub(crate) fn describe(prepared: &Prepared, names: &NodeNames) -> String {
    let mut text = rows_line(prepared);
    text.push_str(&details(prepared.summary(), names));
    text.push_str(&sizes(prepared));
    text
}

/// `812,345 sightings, 81,234 rows (deduped)`, so the fold's gain shows, or the sightings sent
/// when nothing folds them, `143,789 sightings (no dedup)`. Then `, 120 from cells` when some of
/// what is sent is, and `, in 3 uploads` when it is split.
fn rows_line(prepared: &Prepared) -> String {
    let summary = prepared.summary();
    let mut line = if prepared.deduped() {
        format!(
            "{} sightings, {} rows (deduped)",
            thousands(summary.sightings()),
            thousands(summary.rows)
        )
    } else {
        format!("{} sightings (no dedup)", thousands(summary.rows))
    };
    line.push_str(&from_cells(summary));
    let parts = prepared.parts().len();
    if parts > 1 {
        line.push_str(&format!(", in {parts} uploads"));
    }
    line.push('\n');
    line
}

/// How many of a split upload's parts went: `2 of 3 uploads sent`.
pub(crate) fn sent_text(outcome: &Outcome) -> String {
    format!("{} of {} uploads sent", outcome.sent(), outcome.parts)
}

/// How part `n` of a split upload's `of` to `site` ended, on one line that names its job or
/// transaction: `WDGWars upload 2 of 3: job 42 queued: its import shows on wdgwars.pl`.
pub(crate) fn part_text(site: UploadSite, n: usize, of: usize, part: &PartOutcome) -> String {
    let head = format!("{} upload {n} of {of}", site.label());
    match part {
        PartOutcome::SendFailed(error) => {
            format!("{head} failed: {}", send_error_text(site, error))
        }
        PartOutcome::Wigle { queued } => {
            let mut line = format!("{head}: queued as transaction {}", queued.trans_id);
            if let Some(warning) = &queued.warning {
                line.push_str(&format!("; WiGLE warns: {warning}"));
            }
            line
        }
        PartOutcome::Wdgwars { job } => format!("{head}: job {job} queued: {WDGWARS_IMPORT}"),
    }
}

fn sizes(prepared: &Prepared) -> String {
    let mut text = format!("  {:<11}{}\n", "csv", size(prepared.csv_bytes()));
    text.push_str(&format!("  {:<11}{}\n", "compressed", size(prepared.file_bytes())));
    text
}

/// `site`'s `jobs`, as `UploadRecord` joins them, after what the site calls one: `job 42`,
/// `jobs 41, 42`.
fn named_jobs(site: UploadSite, jobs: &str) -> String {
    let plural = if jobs.contains(',') { "s" } else { "" };
    format!("{}{plural} {jobs}", site.job())
}

/// `site` was sent the capture at `db` already: `WDGWars: tonight.db was already uploaded (job 42,
/// 2026-05-01 13:34 UTC); --resend sends it again`.
pub(crate) fn already_sent_text(site: UploadSite, db: &Path, sent: &UploadRecord) -> String {
    format!(
        "{}: {} was already uploaded ({}, {}); --resend sends it again",
        site.label(),
        db.display(),
        named_jobs(site, &sent.jobs),
        utc_minute(sent.uploaded_at_ms)
    )
}

/// `bytes` in decimal units, the ones WDGWars' limit is given in.
pub(crate) fn size(bytes: u64) -> String {
    const MB: u64 = 1_000_000;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else {
        format!("{} KB", bytes.div_ceil(1_000))
    }
}

/// Unix milliseconds in UTC to the minute, as the summary's span line gives times.
fn utc_minute(ms: i64) -> String {
    let at = Timestamp::from_millisecond(ms).unwrap_or_default();
    at.strftime("%Y-%m-%d %H:%M UTC").to_string()
}

/// Why an upload did not go: the capture would not open.
const CAPTURE_UNOPENED: &str = "the capture could not be opened";

/// Why an upload did not go: the capture would not read.
const CAPTURE_UNREAD: &str = "the capture could not be read";

/// Why an upload did not go: its file could not be written.
const FILE_UNWRITTEN: &str = "the upload's file could not be written";

/// Where the settings live, as a refusal names them: `config`, or the default file's name.
fn config_file(config: Option<&Path>) -> String {
    config.map_or_else(|| "wartui.toml".to_owned(), |path| path.display().to_string())
}

/// Why the whole upload of `db` is refused. `config` is where the settings live.
pub(crate) fn refusal_text(refusal: &Refusal, db: &Path, config: Option<&Path>) -> String {
    let db = db.display();
    match refusal {
        Refusal::NoCredentials => format!(
            "no upload credentials; paste a WDGWars API key or a WiGLE API name and token in the \
             settings modal (`c`), or set `wdgwars`, or `wigle-name` and `wigle-token`, under \
             `[api-keys]` in {}",
            config_file(config)
        ),
        Refusal::TestData => {
            format!("{db} holds test data (made with --sim or --lat/--lon), so it is not uploaded")
        }
        Refusal::Running => format!(
            "{db} is still running; stop it first, then upload it. If it was just cut off, try \
             again in 10 seconds"
        ),
        Refusal::Unopened(_) => CAPTURE_UNOPENED.to_owned(),
        Refusal::Unread(_) | Refusal::Export(ExportError::Sqlite(_)) => CAPTURE_UNREAD.to_owned(),
        Refusal::Export(ExportError::Io(_)) | Refusal::Write(_) => FILE_UNWRITTEN.to_owned(),
        Refusal::Canceled => "the upload was canceled".to_owned(),
    }
}

/// Why `site` alone cannot be sent to. `config` is where the settings live.
pub(crate) fn site_refusal_text(refusal: &SiteRefusal, config: Option<&Path>) -> String {
    let file = config_file(config);
    match refusal {
        SiteRefusal::Missing(Missing::WdgwarsKey) => format!(
            "no WDGWars API key; paste one in the settings modal (`c`) or set `wdgwars` under \
             `[api-keys]` in {file}"
        ),
        SiteRefusal::Missing(Missing::WigleNameAndToken) => format!(
            "no WiGLE API name and token; paste them in the settings modal (`c`) or set \
             `wigle-name` and `wigle-token` under `[api-keys]` in {file}"
        ),
        SiteRefusal::Missing(missing @ (Missing::WigleName | Missing::WigleToken)) => {
            let (what, key) = match missing {
                Missing::WigleName => ("name", "wigle-name"),
                _ => ("token", "wigle-token"),
            };
            format!(
                "WiGLE needs both an API name and an API token; paste the {what} in the settings \
                 modal (`c`) or set `{key}` under `[api-keys]` in {file}"
            )
        }
    }
}

/// `head`, and `reason` after it when there is one.
fn with_reason(head: String, reason: Option<&String>) -> String {
    match reason {
        Some(reason) => format!("{head}: {reason}"),
        None => head,
    }
}

/// What `site`'s API did instead of what was asked.
pub(crate) fn site_error_text(site: UploadSite, error: &SiteError) -> String {
    let label = site.label();
    match error {
        // The answer may be what was lost, so a send's failure and a fetch's read alike.
        SiteError::Unsent { .. } | SiteError::Unreached { .. } => {
            format!("{label} could not be reached: check this PC's connection")
        }
        SiteError::LoginRequired { location } => {
            format!("{label} did not accept the API key and asked for a login ({location})")
        }
        SiteError::Redirected { location } => {
            format!("{label} redirected to {}", location.as_deref().unwrap_or("nowhere"))
        }
        SiteError::CredentialsRejected { reason } => {
            let head = match site {
                UploadSite::Wdgwars => "WDGWars rejected the API key",
                UploadSite::Wigle => "WiGLE rejected the API name and token",
            };
            with_reason(head.to_owned(), reason.as_ref())
        }
        SiteError::TooLarge => format!("{label} refused the upload as too large"),
        SiteError::TooManyUploads { reason } => {
            with_reason(format!("{label} has taken too many uploads today"), reason.as_ref())
        }
        SiteError::Status { code, said } => {
            with_reason(format!("{label} answered {code}"), said.as_ref())
        }
        SiteError::Unread { .. } => format!("{label} sent an answer wartui could not read"),
        SiteError::NotText => format!("{} answer is not UTF-8", possessive(site)),
        SiteError::NotJson { quoted } => {
            format!("{label} answered with something other than a JSON object: {quoted}")
        }
        SiteError::Refused { reason } => format!("{label} refused: {reason}"),
        SiteError::Unnamed { quoted } => {
            format!("{label} accepted the upload but named no {}: {quoted}", site.job())
        }
    }
}

/// Why `site` did not queue a part.
pub(crate) fn send_error_text(site: UploadSite, error: &SendError) -> String {
    match error {
        SendError::NoConsent => "nothing sent: the confirmation was for another upload".to_owned(),
        // `wartui_app::upload` logs the store's error.
        SendError::Capture(_) => CAPTURE_UNOPENED.to_owned(),
        SendError::Site(error) => site_error_text(site, error),
    }
}

/// What to say of an upload `site` queued whole and the capture could not record, naming every job
/// or transaction, or `None` for one that was recorded or did not go whole.
pub(crate) fn unrecorded_text(site: UploadSite, outcome: &Outcome) -> Option<String> {
    outcome.unrecorded.as_ref()?;
    let (were, them) = if outcome.parts > 1 { ("were", "them") } else { ("was", "it") };
    Some(format!(
        "{} {were} sent but could not be recorded in the capture; the next upload sends {them} \
         again",
        named_jobs(site, &outcome.jobs())
    ))
}

/// Where a WDGWars job's import shows, since wartui does not follow it.
pub(crate) const WDGWARS_IMPORT: &str = "its import shows on wdgwars.pl";

#[cfg(test)]
mod tests {
    use std::path::Path;

    use wartui_app::settings::ApiKeys;
    use wartui_app::upload::testing::{EPOCH_MS, capture, part, prepared, sighting};
    use wartui_app::upload::{
        Missing, Options, Outcome, PartOutcome, Refusal, SendError, SiteError, SiteRefusal,
        prepare, wigle,
    };
    use wartui_core::export::{ExportSummary, KindStats};
    use wartui_core::store::{StoreError, UploadRecord, UploadSite};

    use super::{
        already_sent_text, describe, part_text, refusal_text, send_error_text, sent_text,
        site_error_text, site_refusal_text, size, unrecorded_text,
    };
    use wartui_app::export::NodeNames;

    const W: UploadSite = UploadSite::Wdgwars;
    const G: UploadSite = UploadSite::Wigle;

    /// Five sightings folded into two rows.
    fn two_rows() -> ExportSummary {
        let wifi = KindStats { networks: 2, sightings: 5, rows: 2 };
        ExportSummary { rows: 2, wifi, ..Default::default() }
    }

    /// A prepared upload to `site` of two rows.
    fn ready(site: UploadSite) -> wartui_app::upload::Prepared {
        prepared(site, vec![part(3_343_178, 412_345, two_rows())])
    }

    /// `n` sightings sent, a row each, beside one left out for having no position.
    fn unfolded(n: u64) -> ExportSummary {
        let wifi = KindStats { networks: 2, sightings: n + 1, rows: n };
        ExportSummary { rows: n, unpositioned: 1, wifi, ..Default::default() }
    }

    fn bus_names() -> NodeNames {
        NodeNames::by_bus_name()
    }

    fn rejected(reason: &str) -> SiteError {
        SiteError::CredentialsRejected { reason: Some(reason.to_owned()) }
    }

    #[test]
    fn upload_describe_shows_csv_and_compressed_sizes_when_prepared() {
        // The limit counts the CSV, so the operator sees that size beside the one sent.
        let text = describe(&ready(W), &bus_names());
        assert!(text.contains("  csv        3.3 MB\n"), "{text}");
        assert!(text.contains("  compressed 413 KB\n"), "{text}");
    }

    #[test]
    fn upload_already_sent_text_names_every_job_when_capture_was_uploaded() {
        let db = Path::new("tonight.db");
        let sent =
            |jobs: &str| UploadRecord { jobs: jobs.to_owned(), uploaded_at_ms: EPOCH_MS, rows: 1 };
        assert_eq!(
            already_sent_text(W, db, &sent("42")),
            "WDGWars: tonight.db was already uploaded (job 42, 2026-05-01 13:34 UTC); --resend \
             sends it again"
        );
        assert_eq!(
            already_sent_text(G, db, &sent("20261122-00017, 20261122-00018")),
            "WiGLE: tonight.db was already uploaded (transactions 20261122-00017, \
             20261122-00018, 2026-05-01 13:34 UTC); --resend sends it again"
        );
    }

    #[test]
    fn upload_describe_counts_uploads_when_split() {
        let parts = vec![part(19_000_000, 2_000_000, two_rows()), part(1_000, 500, two_rows())];
        let text = describe(&prepared(W, parts), &bus_names());
        assert!(text.starts_with("10 sightings, 4 rows (deduped), in 2 uploads\n"), "{text}");
        assert!(text.contains("  csv        19.0 MB\n"), "{text}");
    }

    #[test]
    fn upload_describe_counts_sightings_sent_when_not_deduped() {
        let whole = describe(&prepared(G, vec![part(10, 10, unfolded(143_789))]), &bus_names());
        assert!(whole.starts_with("143,789 sightings (no dedup)\n"), "{whole}");
        let parts = [100_000, 43_000, 789].map(|n| part(10, 10, unfolded(n)));
        let split = describe(&prepared(G, parts.into()), &bus_names());
        assert!(split.starts_with("143,789 sightings (no dedup), in 3 uploads\n"), "{split}");
    }

    #[test]
    fn upload_text_counts_cells_when_some_rows_are() {
        let mut summary = two_rows();
        summary.cells = KindStats { networks: 1, sightings: 1_300, rows: 1_200 };
        summary.rows += 1_200;
        let text = |site, parts: usize| {
            let parts = (0..parts).map(|_| part(9, 9, summary.clone())).collect();
            super::rows_line(&prepared(site, parts))
        };
        assert_eq!(
            text(UploadSite::Wdgwars, 1),
            "1,305 sightings, 1,202 rows (deduped), 1,200 from cells\n"
        );
        assert_eq!(
            text(UploadSite::Wigle, 2),
            "2,404 sightings (no dedup), 2,400 from cells, in 2 uploads\n"
        );
    }

    #[test]
    fn upload_describe_says_deduped_when_recapture_folds_wigle() {
        // The words follow what was built, not the site.
        let dir = tempfile::tempdir().unwrap();
        let heard = |at_ms| sighting([0x02, 0, 0, 0, 0, 1], at_ms, Some(37.0));
        let db = capture(dir.path(), vec![heard(EPOCH_MS), heard(EPOCH_MS + 1_000)]);
        let keys = ApiKeys {
            wigle_name: "AIDexamplename".to_owned(),
            wigle_token: "exampletoken789".to_owned(),
            ..ApiKeys::default()
        };
        for (recapture, line) in
            [(None, "2 sightings (no dedup)\n"), (Some(5), "2 sightings, 1 rows (deduped)\n")]
        {
            let options = Options { recapture, ..Options::new("test", dir.path()) };
            let mut outcomes = prepare(&keys, &db, &options).unwrap();
            let text = describe(&outcomes.remove(0).1.ready(), &bus_names());
            assert!(text.starts_with(line), "{text}");
        }
    }

    /// WDGWars' part that WDGWars queued as `job`.
    fn job(job: u64) -> PartOutcome {
        PartOutcome::Wdgwars { job }
    }

    /// WiGLE's part that WiGLE queued as `trans_id`.
    fn transaction(trans_id: &str) -> PartOutcome {
        let queued = wigle::Queued { trans_id: trans_id.to_owned(), warning: None };
        PartOutcome::Wigle { queued }
    }

    #[test]
    fn upload_sent_text_counts_parts_when_split() {
        let done = job(41);
        let failed = PartOutcome::SendFailed(SendError::Site(SiteError::TooLarge));
        let outcome = Outcome { parts: 3, attempted: vec![done, failed], unrecorded: None };
        assert_eq!(sent_text(&outcome), "1 of 3 uploads sent");
    }

    #[test]
    fn upload_part_text_names_each_part_job_when_split() {
        let attempted = [job(41), PartOutcome::SendFailed(SendError::Site(SiteError::TooLarge))];
        let lines: Vec<String> =
            (1..).zip(&attempted).map(|(n, part)| part_text(W, n, 3, part)).collect();
        assert_eq!(
            lines,
            [
                "WDGWars upload 1 of 3: job 41 queued: its import shows on wdgwars.pl",
                "WDGWars upload 2 of 3 failed: WDGWars refused the upload as too large",
            ]
        );
    }

    #[test]
    fn upload_part_text_names_each_part_transaction_when_split() {
        let warned = wigle::Queued {
            trans_id: "20261122-00018".to_owned(),
            warning: Some("duplicate file".to_owned()),
        };
        let attempted = [transaction("20261122-00017"), PartOutcome::Wigle { queued: warned }];
        let lines: Vec<String> =
            (1..).zip(&attempted).map(|(n, part)| part_text(G, n, 2, part)).collect();
        assert_eq!(
            lines,
            [
                "WiGLE upload 1 of 2: queued as transaction 20261122-00017",
                "WiGLE upload 2 of 2: queued as transaction 20261122-00018; WiGLE warns: \
                 duplicate file",
            ]
        );
    }

    #[test]
    fn upload_unrecorded_text_names_every_job_when_capture_kept_no_record() {
        // The store's words go to the log (`wartui_app::upload`), never to the line.
        let error = || StoreError::Create(std::io::Error::other(crate::text::POISON));
        let one = Outcome { parts: 1, attempted: vec![job(42)], unrecorded: Some(error()) };
        assert_eq!(
            unrecorded_text(W, &one).as_deref(),
            Some(
                "job 42 was sent but could not be recorded in the capture; the next upload sends \
                 it again"
            )
        );
        let attempted = vec![transaction("20261122-00017"), transaction("20261122-00018")];
        let split = Outcome { parts: 2, attempted, unrecorded: Some(error()) };
        assert_eq!(
            unrecorded_text(G, &split).as_deref(),
            Some(
                "transactions 20261122-00017, 20261122-00018 were sent but could not be recorded \
                 in the capture; the next upload sends them again"
            )
        );
        let recorded = Outcome { parts: 1, attempted: vec![job(42)], unrecorded: None };
        assert_eq!(unrecorded_text(W, &recorded), None);
    }

    #[test]
    fn upload_size_formats_decimal_units_when_bytes_large() {
        assert_eq!(size(40_000_000), "40.0 MB");
        assert_eq!(size(1_500_000), "1.5 MB");
        assert_eq!(size(12_345), "13 KB");
        assert_eq!(size(1_000), "1 KB");
    }

    #[test]
    fn upload_refusal_text_names_settings_and_file_when_no_credentials() {
        let file = Path::new("/home/op/.config/wartui/wartui.toml");
        let text = refusal_text(&Refusal::NoCredentials, Path::new("x.db"), Some(file));
        assert_eq!(
            text,
            "no upload credentials; paste a WDGWars API key or a WiGLE API name and token in the \
             settings modal (`c`), or set `wdgwars`, or `wigle-name` and `wigle-token`, under \
             `[api-keys]` in /home/op/.config/wartui/wartui.toml"
        );
        let text = refusal_text(&Refusal::NoCredentials, Path::new("x.db"), None);
        assert!(text.ends_with("under `[api-keys]` in wartui.toml"), "{text}");
    }

    #[test]
    fn upload_refusal_text_names_capture_when_test_data() {
        let text = refusal_text(&Refusal::TestData, Path::new("/tmp/sim.db"), None);
        assert_eq!(
            text,
            "/tmp/sim.db holds test data (made with --sim or --lat/--lon), so it is not uploaded"
        );
    }

    #[test]
    fn upload_refusal_text_says_stop_first_when_capture_is_running() {
        let text = refusal_text(&Refusal::Running, Path::new("tonight.db"), None);
        assert_eq!(
            text,
            "tonight.db is still running; stop it first, then upload it. If it was just cut off, \
             try again in 10 seconds"
        );
        assert_eq!(crate::text::jargon_in(&text), None);
    }

    #[test]
    fn upload_refusal_text_says_which_step_failed_when_capture_or_file_fails() {
        // The store's, SQLite's and the OS's words go to the log, never to the line.
        let db = Path::new("/tmp/a.db");
        let text = refusal_text(&Refusal::Unopened(StoreError::NotACapture), db, None);
        assert_eq!(text, "the capture could not be opened");
        let text = refusal_text(&Refusal::Unread(StoreError::NotACapture), db, None);
        assert_eq!(text, "the capture could not be read");
        let io = std::io::Error::other(crate::text::POISON);
        let text = refusal_text(&Refusal::Write(io), db, None);
        assert_eq!(text, "the upload's file could not be written");
        let export = super::ExportError::Io(std::io::Error::other(crate::text::POISON));
        let text = refusal_text(&Refusal::Export(export), db, None);
        assert_eq!(text, "the upload's file could not be written");
    }

    #[test]
    fn upload_refusal_text_says_canceled_when_prepare_was_canceled() {
        let text = refusal_text(&Refusal::Canceled, Path::new("/tmp/a.db"), None);
        assert_eq!(text, "the upload was canceled");
    }

    #[test]
    fn upload_site_refusal_text_names_missing_credentials_when_site_has_none() {
        let file = Some(Path::new("/etc/wartui.toml"));
        let text = |missing| site_refusal_text(&SiteRefusal::Missing(missing), file);
        assert_eq!(
            text(Missing::WdgwarsKey),
            "no WDGWars API key; paste one in the settings modal (`c`) or set `wdgwars` under \
             `[api-keys]` in /etc/wartui.toml"
        );
        assert_eq!(
            text(Missing::WigleNameAndToken),
            "no WiGLE API name and token; paste them in the settings modal (`c`) or set \
             `wigle-name` and `wigle-token` under `[api-keys]` in /etc/wartui.toml"
        );
        assert_eq!(
            text(Missing::WigleToken),
            "WiGLE needs both an API name and an API token; paste the token in the settings \
             modal (`c`) or set `wigle-token` under `[api-keys]` in /etc/wartui.toml"
        );
        assert_eq!(
            text(Missing::WigleName),
            "WiGLE needs both an API name and an API token; paste the name in the settings \
             modal (`c`) or set `wigle-name` under `[api-keys]` in /etc/wartui.toml"
        );
    }

    #[test]
    fn upload_site_error_text_names_site_when_transport_fails() {
        let url = "http://127.0.0.1:9/api/v2/file/upload".to_owned();
        // The HTTP client's words go to the log (`wartui_app::upload`), never to the line.
        let unsent = SiteError::Unsent { url: url.clone(), error: crate::text::POISON.to_owned() };
        assert_eq!(
            site_error_text(G, &unsent),
            "WiGLE could not be reached: check this PC's connection"
        );
        let unreached = SiteError::Unreached { url, error: crate::text::POISON.to_owned() };
        assert_eq!(
            site_error_text(W, &unreached),
            "WDGWars could not be reached: check this PC's connection"
        );
    }

    #[test]
    fn upload_site_error_text_names_location_when_site_redirects() {
        let login = SiteError::LoginRequired { location: "/login/".to_owned() };
        assert_eq!(
            site_error_text(W, &login),
            "WDGWars did not accept the API key and asked for a login (/login/)"
        );
        let elsewhere = SiteError::Redirected { location: Some("/elsewhere".to_owned()) };
        assert_eq!(site_error_text(W, &elsewhere), "WDGWars redirected to /elsewhere");
        assert_eq!(site_error_text(G, &elsewhere), "WiGLE redirected to /elsewhere");
        let nowhere = SiteError::Redirected { location: None };
        assert_eq!(site_error_text(W, &nowhere), "WDGWars redirected to nowhere");
    }

    #[test]
    fn upload_site_error_text_quotes_reason_when_credentials_rejected() {
        assert_eq!(
            site_error_text(W, &rejected("key revoked")),
            "WDGWars rejected the API key: key revoked"
        );
        let bare = SiteError::CredentialsRejected { reason: None };
        assert_eq!(site_error_text(W, &bare), "WDGWars rejected the API key");
        assert_eq!(site_error_text(G, &bare), "WiGLE rejected the API name and token");
        assert_eq!(
            site_error_text(G, &rejected("bad token")),
            "WiGLE rejected the API name and token: bad token"
        );
    }

    #[test]
    fn upload_site_error_text_words_refusal_when_site_refuses_by_status() {
        assert_eq!(
            site_error_text(W, &SiteError::TooLarge),
            "WDGWars refused the upload as too large"
        );
        let limit = SiteError::TooManyUploads { reason: Some("Too many uploads today".to_owned()) };
        assert_eq!(
            site_error_text(G, &limit),
            "WiGLE has taken too many uploads today: Too many uploads today"
        );
        let status = SiteError::Status { code: 500, said: Some("it broke".to_owned()) };
        assert_eq!(site_error_text(W, &status), "WDGWars answered 500: it broke");
        assert_eq!(site_error_text(G, &status), "WiGLE answered 500: it broke");
        let bare = SiteError::Status { code: 400, said: None };
        assert_eq!(site_error_text(G, &bare), "WiGLE answered 400");
        // WDGWars' error status with an empty body.
        let empty = SiteError::Status { code: 502, said: None };
        assert_eq!(site_error_text(W, &empty), "WDGWars answered 502");
    }

    #[test]
    fn upload_site_error_text_says_answer_unread_when_it_cannot_be_read() {
        let unread = SiteError::Unread { error: crate::text::POISON.to_owned() };
        assert_eq!(site_error_text(W, &unread), "WDGWars sent an answer wartui could not read");
        assert_eq!(site_error_text(G, &unread), "WiGLE sent an answer wartui could not read");
        assert_eq!(site_error_text(W, &SiteError::NotText), "WDGWars' answer is not UTF-8");
        assert_eq!(site_error_text(G, &SiteError::NotText), "WiGLE's answer is not UTF-8");
        let not_json = SiteError::NotJson { quoted: "<html>".to_owned() };
        assert_eq!(
            site_error_text(W, &not_json),
            "WDGWars answered with something other than a JSON object: <html>"
        );
    }

    #[test]
    fn upload_site_error_text_quotes_answer_when_it_says_too_little() {
        let refused = SiteError::Refused { reason: "file too small".to_owned() };
        assert_eq!(site_error_text(G, &refused), "WiGLE refused: file too small");
        let unnamed = SiteError::Unnamed { quoted: "{}".to_owned() };
        assert_eq!(
            site_error_text(G, &unnamed),
            "WiGLE accepted the upload but named no transaction: {}"
        );
        assert_eq!(
            site_error_text(W, &unnamed),
            "WDGWars accepted the upload but named no job: {}"
        );
    }

    #[test]
    fn upload_send_error_text_says_which_step_failed_when_part_was_not_queued() {
        let poisoned = StoreError::Create(std::io::Error::other(crate::text::POISON));
        assert_eq!(
            send_error_text(W, &SendError::Capture(poisoned)),
            "the capture could not be opened"
        );
        let site = SendError::Site(rejected("bad key"));
        assert_eq!(send_error_text(W, &site), "WDGWars rejected the API key: bad key");
        assert!(!send_error_text(W, &SendError::NoConsent).is_empty());
    }
}
