//! Sending a capture to WDGWars and WiGLE.
//!
//! Each site is its own module: [`wdgwars`] and [`wigle`] know their endpoints, their answers
//! and their limits. What both share is here. [`batch`] takes one capture or many from prepare to
//! each site's outcome, for a front end to word.
//!
//! **What is uploaded is the capture, not a CSV file.** The store is the system of record, and
//! building the CSV from it at each upload means no CSV kept on disk can be stale: an upload after
//! a decoder fix sends what the capture reads as now, not what it read as last week. Uploading a
//! capture that is still being written is safe for the reason exporting one is: WAL gives the read
//! a consistent snapshot.
//!
//! **Each site's body is built to files in the parts directory**, which the front end names
//! ([`Options::parts_dir`]): a RAM-backed `/tmp` on the Pager would hold the body in memory after
//! all. Building costs a fixed amount of memory whatever the capture holds, and the send streams
//! each file ([`crate::export::parts`]). A [`Prepared`] owns its files and removes them when it is
//! dropped, so they are gone after the send, a cancel, or a panic.
//!
//! **Each site's files go in a directory of their own**, made fresh in the parts directory with
//! mode `0700` and named `{stem}.{pid}-{n}.upload`, where `n` counts the process's uploads. The
//! parts directory may be the system's `/tmp`, which every user writes: a name made only for this
//! upload, refused if it exists, keeps another user from planting a link where a part is written,
//! and the mode keeps them from reading the capture's rows. Two uploads of one capture at once
//! build apart. The directory goes when its [`Prepared`] drops, after the files in it, or as
//! [`prepare`] returns when the site has nothing to send. A killed upload leaves its directory,
//! which no upload reads. A front end whose parts directory no other program uses clears these
//! at launch with [`remove_leftovers`], leaving one whose pid is a live process other than this
//! one, since a second instance may be mid-upload; elsewhere they stay for the operator.
//!
//! **An upload past [`PART_CSV`] is split into parts at sighting ids**, each sent as its own file,
//! `{stem}-{n}.csv.gz`, so the site's list tells them apart. Parts go in order, each only once the
//! one before it stands: the cutoff is the highest one recorded, so a part that failed behind one
//! that went would be skipped for good. A site's first part that does not stand ends that site's
//! upload, its later parts dropped unsent, and a retry rebuilds them from the cutoff. [`Outcome`]
//! keeps how every part attempted ended, so each part's job or transaction reaches the operator,
//! and an earlier part that calls for a retry is not hidden by a later one that went.
//!
//! **Each site gets its own body.** An upload goes to every site with credentials, or to the one
//! [`Options::to`] names. A site with half its credentials (a WiGLE name and no token) is refused
//! by name rather than read as unset, since it is a mistake worth seeing, and the other site
//! still goes. WDGWars' rows fold over its recapture window and WiGLE's fold over none
//! ([`recapture_secs`]), unless [`Options::recapture`] sets a window for both.
//! [`Prepared::deduped`] says whether a body's rows were folded, so a front end words what was
//! built, whichever site it is for.
//!
//! **Nothing is sent without the operator's yes.** An upload cannot be taken back, so [`upload`]
//! takes a [`Consent`], built once a front end has shown what will go and been told yes: by the
//! front end itself (the CLI's `upload`, the TUI), or by [`batch::Batch::confirm`] on
//! its yes. It names every part.
//!
//! **The capture records each upload per site**, so a repeat sends a site only what came after
//! its last one, and an upload to one site is no cutoff for the other. A part's cutoff is the last
//! sighting it covered, in the order the capture stored them, read in the same snapshot as its CSV,
//! so it is exactly what was considered and a capture still being written loses nothing to it. The
//! record is written once the site has queued the part, because that is when it has been uploaded.
//! The capture is opened for writing before anything is sent, so one this user cannot write is
//! refused with nothing uploaded rather than uploaded and left unrecorded. A part the site reports
//! failed imported nothing and is no cutoff. [`Options::resend`] ignores the record and sends
//! everything, which is what a decoder fix needs: an upload then sends the whole capture as it
//! reads now.
//!
//! **Every ready site is sent to, whatever happened to the other.** A front end finishes each
//! before starting the next, or runs them side by side, as [`batch`] does; WDGWars' jobs are
//! followed to their end either way. [`batch`] starts a capture's sites once the capture before
//! has handed over its data, its follows still running. [`Outcome::failed`] says whether a retry
//! is called for: a part was not sent, or WDGWars reports a part's import failed. A WiGLE upload
//! whose `queued` result cannot be written is none: its row is written, and is a cutoff. The retry
//! is safe: a site that queued reads "nothing new". The exception is [`SendError::Unrecorded`]: the
//! site holds the rows and the capture holds no cutoff, so a retry sends them again.
//!
//! **A capture of test data is refused for every site**, whatever the options say: invented
//! networks or a fixed position would be published as real, WDGWars and WiGLE ban both, and an
//! upload cannot be taken back. The capture records that it holds test data.
//!
//! **Every function blocks.** Preparing reads the whole capture, sending takes as long as the
//! uplink, and following a WDGWars job takes up to two minutes a part. The front end picks the
//! thread. [`prepare`] builds and [`upload`] sends, reporting each step through a callback.
//! [`batch::SendJob::run`] starts the site threads itself, one per ready site of a capture.
//!
//! **A prepare stops within moments of its cancel** ([`Options::cancel`]), so a front end that
//! exits waits for it to drop what it built rather than leave its directory. A SQLite progress
//! handler reads the flag as each statement steps, and ends the statement under way when it is
//! set; one step of the sort is the longest the flag goes unread, which [`CANCEL_WAIT`] bounds.
//! Any failure of a canceled prepare is [`Refusal::Canceled`]. A send is never interrupted: a
//! part the site took cannot be taken back.

pub mod batch;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod wdgwars;
pub mod wigle;

use std::collections::HashSet;
use std::ffi::c_int;
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use wartui_core::export::{DEFAULT_RECAPTURE_SECS, ExportError, ExportFilter, ExportSummary};
use wartui_core::store::{
    Connection, StoreError, UploadRecord, UploadSite, is_simulated, last_upload, open_readonly,
    open_readwrite, record_upload, set_upload_result,
};

pub use crate::http::SiteError;

use crate::export::parts::{Built, PART_CSV, PartsError, build_parts};
use crate::settings::ApiKeys;

/// Every site, in the order an upload goes to them.
pub const SITES: [UploadSite; 2] = [UploadSite::Wdgwars, UploadSite::Wigle];

/// How long a front end that exits waits for a canceled prepare to drop what it built. The cancel
/// lands between SQLite's steps, and one step of the sort can take seconds on the Pager's eMMC.
pub const CANCEL_WAIT: Duration = Duration::from_secs(10);

/// The SQLite steps between reads of [`Options::cancel`] as a statement runs.
const CANCEL_EVERY_STEPS: c_int = 1_000;

/// How long a network's sightings fold into one row for `site` when no window is given, or `None`
/// when they are not folded.
#[must_use]
pub fn recapture_secs(site: UploadSite) -> Option<u64> {
    match site {
        // The leaderboard's scan cooldown.
        UploadSite::Wdgwars => Some(DEFAULT_RECAPTURE_SECS),
        // It places a network from every observation.
        UploadSite::Wigle => None,
    }
}

/// The sites `keys` holds credentials for, whole or half, in [`SITES`] order.
#[must_use]
pub fn involved(keys: &ApiKeys) -> Vec<UploadSite> {
    SITES
        .into_iter()
        .filter(|site| match site {
            UploadSite::Wdgwars => !keys.wdgwars.trim().is_empty(),
            UploadSite::Wigle => {
                !keys.wigle_name.trim().is_empty() || !keys.wigle_token.trim().is_empty()
            }
        })
        .collect()
}

/// What an upload covers, beside the capture.
#[derive(Debug, Clone)]
pub struct Options {
    /// The one site to send to; every site with credentials when `None`.
    pub to: Option<UploadSite>,
    /// The recapture window for every site, in seconds; each site's own default, which may be no
    /// fold ([`recapture_secs`]), when `None`.
    pub recapture: Option<u64>,
    /// Send everything, ignoring what earlier uploads sent.
    pub resend: bool,
    /// Wi-Fi SSIDs left out.
    pub excluded_ssids: HashSet<Vec<u8>>,
    /// The front end's package version, which the CSV's header names as `export` writes it.
    pub app_version: String,
    /// Where each site's files are built and wait to be sent: disk, not RAM.
    pub parts_dir: PathBuf,
    /// Once set, a prepare under way stops within moments and drops what it built.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Options {
    /// Every site with credentials, each folded as [`recapture_secs`] has it, sending what is new,
    /// leaving out no SSID, built in `parts_dir`.
    #[must_use]
    pub fn new(app_version: impl Into<String>, parts_dir: impl Into<PathBuf>) -> Self {
        Self {
            to: None,
            recapture: None,
            resend: false,
            excluded_ssids: HashSet::new(),
            app_version: app_version.into(),
            parts_dir: parts_dir.into(),
            cancel: None,
        }
    }

    /// Whether [`Options::cancel`] is set.
    fn canceled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed))
    }
}

/// Where each site is reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub wdgwars: String,
    pub wigle: String,
}

impl Endpoints {
    /// The sites themselves.
    #[must_use]
    pub fn live() -> Self {
        Self { wdgwars: wdgwars::BASE.to_owned(), wigle: wigle::BASE.to_owned() }
    }
}

/// What a site signs in with.
enum Credentials {
    Wdgwars { key: String },
    Wigle { name: String, token: String },
}

impl Credentials {
    fn site(&self) -> UploadSite {
        match self {
            Self::Wdgwars { .. } => UploadSite::Wdgwars,
            Self::Wigle { .. } => UploadSite::Wigle,
        }
    }
}

/// What is ready to send to one site: its parts, in the order they go. It cannot be changed once
/// built, which is what lets a [`Consent`] name it. Dropping it removes its files and their
/// directory. Holds the credentials, so `Debug` is written by hand and prints none of them.
pub struct Prepared {
    credentials: Credentials,
    parts: Vec<Built>,
    summary: ExportSummary,
    deduped: bool,
    previous: Option<UploadRecord>,
    /// After `parts`, so it drops once they have emptied it.
    dir: PartsDir,
}

/// One site's directory in the parts directory, private to this user. Dropping it removes it,
/// once its parts' own drops have emptied it: a file left in it, which no part of this upload
/// owns, keeps it.
struct PartsDir(PathBuf);

impl PartsDir {
    /// A new directory in `parent` for an upload of the capture named `stem`.
    fn create(parent: &Path, stem: &str) -> std::io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!("{stem}.{}-{n}.upload", std::process::id()));
        // `create`, not `create_all`: a path that exists is refused, not reused.
        DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(any(test, feature = "testing"))]
impl PartsDir {
    /// No directory, for a [`Prepared`] whose parts have no files.
    fn stand_in() -> Self {
        Self(PathBuf::new())
    }
}

impl Drop for PartsDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// What [`remove_leftovers`] did.
#[derive(Debug, Default)]
pub struct Leftovers {
    /// The upload directories removed.
    pub removed: usize,
    /// The upload directories left because their pid is a live process other than this one.
    pub skipped: usize,
    /// Each path that could not be read or removed, and why.
    pub failures: Vec<(PathBuf, std::io::Error)>,
}

/// Removes every upload directory a killed upload left in `parts_dir`: a real directory named as
/// [`PartsDir::create`] names one. A symlink or a file with such a name is left alone, and so is a
/// directory whose pid is a live process other than this one, such as a second instance's upload.
///
/// Only for a parts directory no other program uses, such as the Pager's loot, and only before
/// any upload of this process starts: on a shared `/tmp` it would delete other programs' uploads.
/// A missing `parts_dir` holds nothing to remove.
pub fn remove_leftovers(parts_dir: &Path) -> Leftovers {
    remove_leftovers_with(parts_dir, pid_alive)
}

/// [`remove_leftovers`], asking `alive` whether a directory's pid is a live process.
fn remove_leftovers_with(parts_dir: &Path, alive: impl Fn(u32) -> bool) -> Leftovers {
    let mut leftovers = Leftovers::default();
    let entries = match std::fs::read_dir(parts_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return leftovers,
        Err(error) => {
            leftovers.failures.push((parts_dir.to_owned(), error));
            return leftovers;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                leftovers.failures.push((parts_dir.to_owned(), error));
                continue;
            }
        };
        let Some(pid) = entry.file_name().to_str().and_then(upload_dir_pid) else {
            continue;
        };
        let path = entry.path();
        // Not followed: a link's target is not this upload's to delete.
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_dir() => {
                if alive(pid) {
                    leftovers.skipped += 1;
                    continue;
                }
                match std::fs::remove_dir_all(&path) {
                    Ok(()) => leftovers.removed += 1,
                    Err(error) => leftovers.failures.push((path, error)),
                }
            }
            Ok(_) => {}
            Err(error) => leftovers.failures.push((path, error)),
        }
    }
    leftovers
}

/// Whether `pid` is a live process other than this one.
///
/// This process's own pid is not live: `exec` keeps the pid, and no upload of this process has
/// started when [`remove_leftovers`] runs. Without `/proc`, as on macOS, no pid is live.
fn pid_alive(pid: u32) -> bool {
    pid != std::process::id() && Path::new(&format!("/proc/{pid}")).exists()
}

/// The pid in `name` if it is one [`PartsDir::create`] makes: `{stem}.{pid}-{n}.upload`.
fn upload_dir_pid(name: &str) -> Option<u32> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let (stem, count) = name.strip_suffix(".upload")?.rsplit_once('.')?;
    let (pid, n) = count.split_once('-')?;
    if stem.is_empty() || !digits(pid) || !digits(n) {
        return None;
    }
    pid.parse().ok()
}

impl Prepared {
    /// The site it goes to.
    #[must_use]
    pub fn site(&self) -> UploadSite {
        self.credentials.site()
    }

    /// Its parts, each a gzipped CSV in its file, in the order they are sent. One unless the
    /// upload passed [`PART_CSV`].
    #[must_use]
    pub fn parts(&self) -> &[Built] {
        &self.parts
    }

    /// The CSVs' length before compression, every part's.
    #[must_use]
    pub fn csv_bytes(&self) -> u64 {
        self.parts.iter().map(Built::csv_bytes).sum()
    }

    /// The files' size as sent, every part's.
    #[must_use]
    pub fn file_bytes(&self) -> u64 {
        self.parts.iter().map(Built::file_bytes).sum()
    }

    /// What went into the CSVs, every part's totaled.
    #[must_use]
    pub fn summary(&self) -> &ExportSummary {
        &self.summary
    }

    /// Whether its rows were folded over a recapture window. When not, each row is one positioned
    /// sighting, so [`ExportSummary::rows`] is how many sightings are sent.
    #[must_use]
    pub fn deduped(&self) -> bool {
        self.deduped
    }

    /// The upload to this site this one follows on from. `None` with [`Options::resend`], which
    /// follows on from nothing.
    #[must_use]
    pub fn previous(&self) -> Option<&UploadRecord> {
        self.previous.as_ref()
    }
}

impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prepared")
            .field("site", &self.site())
            .field("parts", &self.parts.len())
            .field("file_bytes", &self.file_bytes())
            .field("csv_bytes", &self.csv_bytes())
            .field("summary", &self.summary)
            .field("deduped", &self.deduped)
            .field("previous", &self.previous)
            .finish_non_exhaustive()
    }
}

/// What [`prepare`] found for one site.
#[derive(Debug)]
pub enum Prepare {
    Ready(Prepared),
    /// Every row was covered by `previous`.
    NothingNew {
        previous: UploadRecord,
        summary: ExportSummary,
    },
    /// No positioned row, and no upload before this one.
    NoRows(ExportSummary),
    /// The site cannot be sent to.
    Refused(SiteRefusal),
}

/// Why one site cannot be sent to. The other still goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SiteRefusal {
    /// Its credentials are missing, whole or half.
    #[error("credentials missing: {0:?}")]
    Missing(Missing),
}

/// Which credentials a site lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    WdgwarsKey,
    WigleNameAndToken,
    WigleName,
    WigleToken,
}

/// Why the whole upload is refused before anything is sent.
#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    /// No site has credentials.
    #[error("no upload credentials")]
    NoCredentials,
    /// The capture holds test data.
    #[error("the capture holds test data")]
    TestData,
    /// The capture cannot be opened.
    #[error("opening the capture")]
    Unopened(#[source] StoreError),
    /// The capture cannot be read.
    #[error("reading the capture")]
    Unread(#[source] StoreError),
    /// The CSV cannot be built.
    #[error("exporting the capture")]
    Export(#[source] ExportError),
    /// A file in the parts directory could not be written, as on a full disk.
    #[error("writing the upload's file")]
    Write(#[source] std::io::Error),
    /// The prepare was canceled through [`Options::cancel`].
    #[error("canceled")]
    Canceled,
}

impl From<PartsError> for Refusal {
    fn from(error: PartsError) -> Self {
        match error {
            PartsError::Export(error) => Self::Export(error),
            PartsError::Write(error) => Self::Write(error),
        }
    }
}

/// What `keys` holds for `site`, or what it lacks.
fn credentials(keys: &ApiKeys, site: UploadSite) -> Result<Credentials, Missing> {
    match site {
        UploadSite::Wdgwars => {
            let key = keys.wdgwars.trim();
            if key.is_empty() {
                return Err(Missing::WdgwarsKey);
            }
            Ok(Credentials::Wdgwars { key: key.to_owned() })
        }
        UploadSite::Wigle => {
            let (name, token) = (keys.wigle_name.trim(), keys.wigle_token.trim());
            match (name.is_empty(), token.is_empty()) {
                (false, false) => {
                    Ok(Credentials::Wigle { name: name.to_owned(), token: token.to_owned() })
                }
                (true, true) => Err(Missing::WigleNameAndToken),
                (false, true) => Err(Missing::WigleToken),
                (true, false) => Err(Missing::WigleName),
            }
        }
    }
}

/// Check the credentials, then build each site's parts from what came after its last upload, or
/// from everything with [`Options::resend`], each site's in a new directory of its own in
/// [`Options::parts_dir`]. One outcome per site, in [`SITES`] order. Contacts nothing, so every
/// refusal here costs no request. When every site named lacks credentials, each is refused
/// without opening the capture.
///
/// # Errors
/// [`Refusal`] refuses the whole upload: no site has credentials, the capture holds test data or
/// cannot be read, a file or directory cannot be written, or [`Options::cancel`] was set. Nothing
/// is left in the parts directory. A refusal with a source is logged with it, since a front end
/// may word the refusal alone.
pub fn prepare(
    keys: &ApiKeys,
    db: &Path,
    options: &Options,
) -> Result<Vec<(UploadSite, Prepare)>, Refusal> {
    let prepared = prepare_capped(keys, db, options, PART_CSV);
    if let Err(refusal) = &prepared
        && std::error::Error::source(refusal).is_some()
    {
        // A store's, a file's or an export's error: none holds a key or an SSID.
        tracing::warn!(db = %db.display(), error = %refusal, detail = ?refusal, "upload not prepared");
    }
    prepared
}

/// [`prepare`], each part at most `cap` bytes of CSV.
fn prepare_capped(
    keys: &ApiKeys,
    db: &Path,
    options: &Options,
    cap: u64,
) -> Result<Vec<(UploadSite, Prepare)>, Refusal> {
    canceled_when_set(prepare_uncanceled(keys, db, options, cap), options)
}

/// `prepared`, or [`Refusal::Canceled`] for any failure once `options`' cancel is set: an
/// interrupted statement fails as whatever step it was.
fn canceled_when_set<T>(prepared: Result<T, Refusal>, options: &Options) -> Result<T, Refusal> {
    match prepared {
        Err(_) if options.canceled() => Err(Refusal::Canceled),
        prepared => prepared,
    }
}

/// [`prepare_capped`], its failures as they come.
fn prepare_uncanceled(
    keys: &ApiKeys,
    db: &Path,
    options: &Options,
    cap: u64,
) -> Result<Vec<(UploadSite, Prepare)>, Refusal> {
    let sites = options.to.map_or_else(|| involved(keys), |site| vec![site]);
    if sites.is_empty() {
        return Err(Refusal::NoCredentials);
    }
    let signed: Vec<(UploadSite, Result<Credentials, Missing>)> =
        sites.into_iter().map(|site| (site, credentials(keys, site))).collect();
    if signed.iter().all(|(_, credentials)| credentials.is_err()) {
        let refused = signed.into_iter().filter_map(|(site, credentials)| {
            credentials.err().map(|missing| (site, Prepare::Refused(SiteRefusal::Missing(missing))))
        });
        return Ok(refused.collect());
    }
    let mut conn = open_readonly(db).map_err(Refusal::Unopened)?;
    if let Some(cancel) = &options.cancel {
        interrupt_when_set(&mut conn, cancel)?;
    }
    if is_simulated(&conn).map_err(|error| Refusal::Unread(error.into()))? {
        return Err(Refusal::TestData);
    }
    let stem = stem(db);
    signed
        .into_iter()
        .map(|(site, credentials)| {
            // A flag set between statements, which no progress handler call reads.
            if options.canceled() {
                return Err(Refusal::Canceled);
            }
            let outcome = match credentials {
                Ok(credentials) => prepare_site(&conn, &stem, credentials, options, cap)?,
                Err(missing) => Prepare::Refused(SiteRefusal::Missing(missing)),
            };
            Ok((site, outcome))
        })
        // On a failure the sites already built drop here, each its parts and then its directory.
        .collect()
}

/// End each statement on `conn` with `SQLITE_INTERRUPT` once `cancel` is set, read every
/// [`CANCEL_EVERY_STEPS`] steps.
fn interrupt_when_set(conn: &mut Connection, cancel: &Arc<AtomicBool>) -> Result<(), Refusal> {
    let cancel = Arc::clone(cancel);
    conn.progress_handler(CANCEL_EVERY_STEPS, Some(move || cancel.load(Ordering::Relaxed)))
        .map_err(|error| Refusal::Unread(error.into()))
}

/// [`prepare`] for the site `credentials` signs in to, its files named for `stem` in a directory
/// of their own.
fn prepare_site(
    conn: &Connection,
    stem: &str,
    credentials: Credentials,
    options: &Options,
    cap: u64,
) -> Result<Prepare, Refusal> {
    let site = credentials.site();
    let filter = ExportFilter {
        recapture_secs: options.recapture.or_else(|| recapture_secs(site)),
        after_uploads: (!options.resend).then_some(site),
        excluded_ssids: options.excluded_ssids.clone(),
        ..ExportFilter::default()
    };
    let previous = match filter.after_uploads {
        Some(site) => last_upload(conn, site).map_err(|error| Refusal::Unread(error.into()))?,
        None => None,
    };
    let dir = PartsDir::create(&options.parts_dir, stem).map_err(Refusal::Write)?;
    let name = |n: Option<usize>| dir.path().join(part_file(stem, n, site));
    let scratch = dir.path().join(format!("{}.part", part_file(stem, None, site)));
    // Declared after `dir`, so on every return here the parts drop first and empty it.
    let parts = build_parts(conn, &filter, cap, &scratch, name, &options.app_version)?;
    let mut summary = ExportSummary::default();
    for part in &parts {
        summary.absorb(part.summary());
    }
    if summary.rows == 0 {
        return Ok(match previous {
            Some(previous) => Prepare::NothingNew { previous, summary },
            None => Prepare::NoRows(summary),
        });
    }
    let deduped = filter.recapture_secs.is_some();
    Ok(Prepare::Ready(Prepared { credentials, parts, summary, deduped, previous, dir }))
}

/// A part's file in its site's directory: `{stem}.{site}.csv.gz`, or part `n` of a split,
/// `{stem}-{n}.{site}.csv.gz`.
fn part_file(stem: &str, n: Option<usize>, site: UploadSite) -> String {
    let site = site.name();
    match n {
        None => format!("{stem}.{site}.csv.gz"),
        Some(n) => format!("{stem}-{n}.{site}.csv.gz"),
    }
}

/// The name a part in `path` goes up under: its file's name without the site, as
/// `wartui-2026-09-18-14-30-07-2.csv.gz`.
fn sent_name(path: &Path, site: UploadSite) -> String {
    let file =
        path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let suffix = format!(".{}.csv.gz", site.name());
    file.strip_suffix(&suffix).map_or(file.clone(), |stem| format!("{stem}.csv.gz"))
}

/// The capture's file name without its extension, which its uploads are named for.
fn stem(db: &Path) -> String {
    db.file_stem().map_or_else(|| "wartui".to_owned(), |s| s.to_string_lossy().into_owned())
}

/// The operator's yes to sending one prepared upload, every part of it. It is built once a front
/// end has shown what will go and been told yes, by the front end itself (the CLI's `upload`, the
/// TUI) or by [`batch::Batch::confirm`]: an upload cannot be taken back. It names the
/// upload it was given for, part by part, so it sends no other, and [`upload`] consumes it, so it
/// sends that one once.
#[derive(Debug)]
pub struct Consent {
    site: UploadSite,
    /// Each part's last sighting and rows.
    parts: Vec<(Option<i64>, u64)>,
}

impl Consent {
    /// Consent to sending `prepared`.
    #[must_use]
    pub fn to(prepared: &Prepared) -> Self {
        Self { site: prepared.site(), parts: named(prepared) }
    }

    /// Whether this is consent to sending `prepared`.
    fn covers(&self, prepared: &Prepared) -> bool {
        self.site == prepared.site() && self.parts == named(prepared)
    }
}

/// What a [`Consent`] names of each of `prepared`'s parts.
fn named(prepared: &Prepared) -> Vec<(Option<i64>, u64)> {
    prepared.parts.iter().map(|part| (part.summary().last_id, part.summary().rows)).collect()
}

/// Why a part's send did not end with the site's upload recorded.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// The consent names another upload. Nothing was sent.
    #[error("no consent to this upload")]
    NoConsent,
    /// The capture cannot be opened for writing. Nothing was sent.
    #[error("opening the capture for writing")]
    Capture(#[source] StoreError),
    /// The site did not queue the part.
    #[error("the site did not queue the upload")]
    Site(#[source] SiteError),
    /// The site queued it as `job` and the capture could not record it, so it is no cutoff.
    #[error("recording job {job}")]
    Unrecorded {
        job: String,
        #[source]
        error: StoreError,
    },
}

/// A part a site queued.
enum Sent {
    /// WDGWars queued a job, which [`wdgwars::wait`] follows and [`finish`] records the end of.
    Wdgwars { client: wdgwars::Client, job: Job },
    /// WiGLE queued a transaction, recorded as `queued`. `unrecorded` is why that result could
    /// not be written; the row is written all the same, so it is still a cutoff.
    Wigle { queued: wigle::Queued, unrecorded: Option<StoreError> },
}

/// A WDGWars job, and the capture's record of it.
struct Job {
    id: u64,
    /// The rows the part carried, which the wait grows with ([`wdgwars::give_up`]).
    rows: u64,
    record: i64,
}

/// Hand `part` to the site `credentials` signs in to at `endpoints`, then record on `conn`, the
/// capture open for writing, that the site queued it.
///
/// # Panics
/// When `part` covers no sighting, which [`prepare`] never makes ready.
fn send(
    credentials: &Credentials,
    part: &Built,
    conn: &Connection,
    endpoints: &Endpoints,
) -> Result<Sent, SendError> {
    let site = credentials.site();
    let filename = sent_name(part.path(), site);
    let through = part.summary().last_id.expect("a part with rows has a last sighting");
    let rows = part.summary().rows;
    let now = unix_ms();
    match credentials {
        Credentials::Wdgwars { key } => {
            let client = wdgwars::Client::new(&endpoints.wdgwars, key.clone());
            let id = client.submit(part.path(), &filename).map_err(|error| {
                unsent(site, &client.upload_url(), &error);
                SendError::Site(error)
            })?;
            let job = id.to_string();
            let record = record_upload(conn, site, through, now, &job, rows)
                .map_err(|error| SendError::Unrecorded { job, error: error.into() })?;
            Ok(Sent::Wdgwars { client, job: Job { id, rows, record } })
        }
        Credentials::Wigle { name, token } => {
            let client = wigle::Client::new(&endpoints.wigle, name, token);
            let queued = client.submit(part.path(), &filename).map_err(|error| {
                unsent(site, &client.upload_url(), &error);
                SendError::Site(error)
            })?;
            let id = &queued.trans_id;
            let record = record_upload(conn, site, through, now, id, rows)
                .map_err(|error| SendError::Unrecorded { job: id.clone(), error: error.into() })?;
            let unrecorded = set_upload_result(conn, record, "queued").err().map(StoreError::from);
            Ok(Sent::Wigle { queued, unrecorded })
        }
    }
}

/// Log that `site` did not queue the part sent to `url`, and why. The capture records only what a
/// site queued, so the log is where a refused send's status survives.
fn unsent(site: UploadSite, url: &str, error: &SiteError) {
    tracing::warn!(
        site = site.name(),
        url,
        status = ?status(error),
        error = %error,
        detail = ?error,
        "upload not queued"
    );
}

/// The HTTP status `error` stands for, when it stands for one. [`SiteError::CredentialsRejected`]
/// is `None`: WDGWars folds 401 and 403 into it, and the variant does not keep which.
fn status(error: &SiteError) -> Option<u16> {
    match error {
        SiteError::Status { code, .. } => Some(*code),
        SiteError::TooLarge => Some(413),
        SiteError::TooManyUploads { .. } => Some(429),
        _ => None,
    }
}

/// Record on `conn` how the wait for WDGWars' `job` ended, `elapsed` after it began, and log it.
/// The store keeps only the result, so the log is where an unfollowed job's reason survives.
fn finish(
    conn: &Connection,
    job: &Job,
    waited: &wdgwars::Waited,
    elapsed: Duration,
) -> Result<(), StoreError> {
    let (id, rows, elapsed_s) = (job.id, job.rows, elapsed.as_secs());
    let result = match waited {
        wdgwars::Waited::Done(_) => {
            tracing::info!(
                site = "wdgwars",
                job = id,
                rows,
                elapsed_s,
                result = "done",
                "WDGWars upload"
            );
            "done"
        }
        wdgwars::Waited::Unfollowed(reason) => {
            let result = "unfollowed";
            tracing::info!(
                site = "wdgwars",
                job = id,
                rows,
                elapsed_s,
                result,
                reason = ?reason,
                "WDGWars upload"
            );
            result
        }
        wdgwars::Waited::Failed(reason) => {
            let result = "failed";
            tracing::warn!(
                site = "wdgwars",
                job = id,
                rows,
                elapsed_s,
                result,
                reason = reason.as_str(),
                "WDGWars upload"
            );
            result
        }
    };
    set_upload_result(conn, job.record, result)?;
    Ok(())
}

/// What an upload under way reports. Each carries what a front end draws it from, so it draws
/// statelessly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Part `n` of `of`, a file of `bytes`, is being sent. Before each part.
    Part { n: usize, of: usize, bytes: u64 },
    /// WDGWars took part `n` of `of` as `job`. Once, before the first poll.
    Queued { job: u64, n: usize, of: usize },
    /// A poll found the job queued or processing.
    State { job: u64, state: wdgwars::JobState },
    /// A poll failed, and the wait carries on.
    PollFailed { job: u64, error: SiteError },
}

/// How one part's send ended.
#[derive(Debug)]
pub enum PartOutcome {
    /// It did not end with the part recorded.
    SendFailed(SendError),
    /// WiGLE queued it. `unrecorded`: its `queued` result could not be written; the row is, so
    /// it is still a cutoff.
    Wigle { queued: wigle::Queued, unrecorded: Option<StoreError> },
    /// WDGWars queued it as `job`, whose status is at `url`. `unrecorded`: how the wait ended
    /// could not be written.
    Wdgwars { job: u64, url: String, waited: wdgwars::Waited, unrecorded: Option<StoreError> },
}

impl PartOutcome {
    /// Whether a retry is called for: not sent, sent and left unrecorded, the import failed, or
    /// its end is unrecorded. A WiGLE part whose `queued` result is unwritten is none.
    #[must_use]
    pub fn failed(&self) -> bool {
        match self {
            Self::SendFailed(_) => true,
            Self::Wigle { .. } => false,
            Self::Wdgwars { waited, unrecorded, .. } => {
                matches!(waited, wdgwars::Waited::Failed(_)) || unrecorded.is_some()
            }
        }
    }

    /// Whether the site holds it, so the next part may go: queued, and for WDGWars not reported
    /// failed. An unfollowed job stands, as it does for the cutoff.
    fn stands(&self) -> bool {
        match self {
            Self::SendFailed(_) => false,
            Self::Wigle { .. } => true,
            Self::Wdgwars { waited, .. } => !matches!(waited, wdgwars::Waited::Failed(_)),
        }
    }
}

/// What a prepared upload came to.
#[derive(Debug)]
pub struct Outcome {
    /// The parts it had.
    pub parts: usize,
    /// How each part attempted ended, in order: every part, or those through the first that did
    /// not stand. Never empty: an upload refused before its first part went holds the refusal as
    /// that part's.
    pub attempted: Vec<PartOutcome>,
}

impl Outcome {
    /// The parts that stand at the site, in order.
    #[must_use]
    pub fn sent(&self) -> usize {
        self.attempted.iter().take_while(|part| part.stands()).count()
    }

    /// Whether a retry is called for: some part was not attempted, or any part attempted calls
    /// for one ([`PartOutcome::failed`]).
    #[must_use]
    pub fn failed(&self) -> bool {
        self.attempted.len() < self.parts || self.attempted.iter().any(PartOutcome::failed)
    }
}

/// Check the consent, open `db` for writing, then send each of `prepared`'s parts in turn to its
/// site at `endpoints`, recording each the site queued: for WDGWars, follow its job with
/// [`wdgwars::wait`] on the real clock and record how it ended. Each part goes only once the one
/// before it stands. Reports every step through `say`. Blocks until the last part has ended or its
/// wait has given up. Each part's file is removed once it is sent, and the parts left unsent are
/// removed with it, then their directory.
pub fn upload(
    prepared: Prepared,
    consent: Consent,
    db: &Path,
    endpoints: &Endpoints,
    say: impl FnMut(Progress),
) -> Outcome {
    let origin = Instant::now();
    upload_on(prepared, consent, db, endpoints, say, std::thread::sleep, || origin.elapsed())
}

/// [`upload`], on a clock that sleeps with `sleep` and reads the time since some origin with
/// `now`.
fn upload_on(
    prepared: Prepared,
    consent: Consent,
    db: &Path,
    endpoints: &Endpoints,
    mut say: impl FnMut(Progress),
    mut sleep: impl FnMut(Duration),
    now: impl Fn() -> Duration,
) -> Outcome {
    let of = prepared.parts.len();
    let unsent = |error| Outcome { parts: of, attempted: vec![PartOutcome::SendFailed(error)] };
    if !consent.covers(&prepared) {
        return unsent(SendError::NoConsent);
    }
    let conn = match open_readwrite(db) {
        Ok(conn) => conn,
        Err(error) => {
            tracing::warn!(db = %db.display(), %error, detail = ?error, "upload's capture not opened");
            return unsent(SendError::Capture(error));
        }
    };
    let Prepared { credentials, parts, dir, .. } = prepared;
    let mut attempted = Vec::with_capacity(of);
    for (n, part) in (1..).zip(parts) {
        say(Progress::Part { n, of, bytes: part.file_bytes() });
        let outcome = match send(&credentials, &part, &conn, endpoints) {
            Err(error) => PartOutcome::SendFailed(error),
            Ok(Sent::Wigle { queued, unrecorded }) => PartOutcome::Wigle { queued, unrecorded },
            Ok(Sent::Wdgwars { client, job }) => {
                let id = job.id;
                say(Progress::Queued { job: id, n, of });
                let started = now();
                let elapsed = || now().saturating_sub(started);
                let give_up = wdgwars::give_up(job.rows);
                let waited =
                    wdgwars::wait(id, give_up, || client.poll(id), &mut sleep, elapsed, &mut say);
                let unrecorded = finish(&conn, &job, &waited, elapsed()).err();
                PartOutcome::Wdgwars { job: id, url: client.job_url(id), waited, unrecorded }
            }
        };
        // Its file goes now; a part not sent goes when the loop ends.
        drop(part);
        let stands = outcome.stands();
        attempted.push(outcome);
        if !stands {
            break;
        }
    }
    // Every part's file is gone, so their directory can go.
    drop(dir);
    Outcome { parts: of, attempted }
}

/// Now, in unix milliseconds.
fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::Read;
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use flate2::read::GzDecoder;
    use wartui_core::export::{ExportFilter, ExportSummary, wigle_csv};
    use wartui_core::record::{SourceId, SourceKind, SourceRadio};
    use wartui_core::store::{
        StoreError, UploadSite, last_upload, open_readonly, open_readwrite, record_upload,
        set_upload_result,
    };

    use super::testing::{
        EPOCH_MS, PHONE, capture, capture_simulated, part, phone_sighting, phone_source, prepared,
        serve_once, serve_sequence, sighting,
    };
    use super::{
        Consent, Credentials, Endpoints, Job, Missing, Options, Outcome, PartOutcome, PartsDir,
        Prepare, Prepared, Progress, Refusal, SendError, SiteError, SiteRefusal, canceled_when_set,
        finish, interrupt_when_set, pid_alive, prepare, prepare_capped, prepare_site,
        remove_leftovers, remove_leftovers_with, sent_name, status, upload_dir_pid, upload_on,
        wdgwars, wigle,
    };
    use crate::export::parts::Counted;
    use crate::settings::ApiKeys;

    /// A local server for a site the test should never reach.
    const NOWHERE: &str = "http://127.0.0.1:9";

    /// WiGLE's answer queuing an upload.
    const WIGLE_QUEUED: &str =
        r#"{"success":true,"results":{"transids":[{"transId":"20261122-00017"}]}}"#;

    /// A cap that splits [`many`]'s capture into several parts: its header and a few rows.
    const SMALL_CAP: u64 = 900;

    fn keyed() -> ApiKeys {
        ApiKeys { wdgwars: "secret".to_owned(), ..ApiKeys::default() }
    }

    /// [`keyed`], with a WiGLE name and token too.
    fn both() -> ApiKeys {
        ApiKeys {
            wigle_name: "AIDexamplename".to_owned(),
            wigle_token: "exampletoken789".to_owned(),
            ..keyed()
        }
    }

    /// WiGLE's credentials alone.
    fn wigle_only() -> ApiKeys {
        ApiKeys { wdgwars: String::new(), ..both() }
    }

    /// The default options, building in the system's temp directory: a test that reads the
    /// parts directory names one of its own.
    fn options() -> Options {
        Options::new("test", std::env::temp_dir())
    }

    /// The default options, building in `dir`.
    fn options_in(dir: &Path) -> Options {
        Options::new("test", dir)
    }

    /// Both sites at `wdgwars` and `wigle`.
    fn endpoints(wdgwars: &str, wigle: &str) -> Endpoints {
        Endpoints { wdgwars: wdgwars.to_owned(), wigle: wigle.to_owned() }
    }

    /// `prepare` with `options`, as a list of outcomes.
    fn outcomes_of(keys: &ApiKeys, db: &Path, options: &Options) -> Vec<(UploadSite, Prepare)> {
        prepare(keys, db, options).unwrap()
    }

    /// `prepare` with the default options, for the one site `keys` names.
    fn prepare_one(keys: &ApiKeys, db: &Path, resend: bool) -> Prepare {
        let options = Options { resend, ..options_in(db.parent().unwrap()) };
        let mut outcomes = outcomes_of(keys, db, &options);
        assert_eq!(outcomes.len(), 1);
        outcomes.remove(0).1
    }

    /// The one site `keys` names, ready, each part at most `cap` bytes of CSV, built in `dir`.
    fn ready_capped(keys: &ApiKeys, db: &Path, dir: &Path, cap: u64) -> Prepared {
        let mut outcomes = prepare_capped(keys, db, &options_in(dir), cap).unwrap();
        assert_eq!(outcomes.len(), 1);
        outcomes.remove(0).1.ready()
    }

    /// `site`'s outcome in `outcomes`.
    fn outcome(outcomes: Vec<(UploadSite, Prepare)>, site: UploadSite) -> Prepare {
        outcomes.into_iter().find(|(s, _)| *s == site).expect("an outcome for the site").1
    }

    /// `prepared`, uploaded with consent to it on a clock that never waits, with what it said.
    fn send_now(prepared: Prepared, db: &Path, endpoints: &Endpoints) -> (Outcome, Vec<Progress>) {
        let consent = Consent::to(&prepared);
        send_with(prepared, consent, db, endpoints)
    }

    /// `prepared`, uploaded with `consent` on a clock that never waits, with what it said.
    fn send_with(
        prepared: Prepared,
        consent: Consent,
        db: &Path,
        endpoints: &Endpoints,
    ) -> (Outcome, Vec<Progress>) {
        let clock = Cell::new(Duration::ZERO);
        let mut said = Vec::new();
        let outcome = upload_on(
            prepared,
            consent,
            db,
            endpoints,
            |progress| said.push(progress),
            |delay| clock.set(clock.get() + delay),
            || clock.get(),
        );
        (outcome, said)
    }

    /// `count` networks, one sighting each a second apart, every one positioned.
    fn many(dir: &Path, count: u8) -> PathBuf {
        let records = (1..=count)
            .map(|n| sighting([0x02, 0, 0, 0, 0, n], EPOCH_MS + i64::from(n) * 1_000, Some(37.0)))
            .collect();
        capture(dir, records)
    }

    /// The directory `prepared`'s parts are built in.
    fn built_in(prepared: &Prepared) -> PathBuf {
        prepared.parts()[0].path().parent().unwrap().to_owned()
    }

    /// The names in `dir`, sorted.
    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// The CSV in a gzip file.
    fn gunzip(path: &Path) -> String {
        let mut csv = String::new();
        GzDecoder::new(std::fs::File::open(path).unwrap()).read_to_string(&mut csv).unwrap();
        csv
    }

    /// The CSV `filter` exports from `db`.
    fn exported(db: &Path, filter: &ExportFilter) -> String {
        let mut csv = Vec::new();
        wigle_csv(&open_readonly(db).unwrap(), filter, &mut csv, "test").unwrap();
        String::from_utf8(csv).unwrap()
    }

    /// The MACs in a gzipped CSV's rows.
    fn macs(path: &Path) -> Vec<String> {
        let csv = gunzip(path);
        csv.lines().skip(2).map(|line| line.split(',').next().unwrap().to_owned()).collect()
    }

    /// The file names multipart requests carried, in order.
    fn sent_files(requests: &[Vec<u8>]) -> Vec<String> {
        requests
            .iter()
            .filter_map(|request| {
                let text = String::from_utf8_lossy(request);
                let (_, rest) = text.split_once("filename=\"")?;
                Some(rest.split('"').next()?.to_owned())
            })
            .collect()
    }

    #[test]
    fn upload_body_gunzips_to_export_csv_when_capture_has_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 2);
        let prepared = prepare_one(&keyed(), &db, false).ready();
        assert_eq!(prepared.summary().rows, 2);
        let [part] = prepared.parts() else { panic!("not one part") };
        let filter =
            ExportFilter { after_uploads: Some(UploadSite::Wdgwars), ..Default::default() };
        assert_eq!(gunzip(part.path()), exported(&db, &filter));
    }

    #[test]
    fn upload_body_counts_csv_bytes_before_compression_when_built() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 2);
        let prepared = prepare_one(&keyed(), &db, false).ready();
        let [part] = prepared.parts() else { panic!("not one part") };
        assert_eq!(part.csv_bytes(), gunzip(part.path()).len() as u64);
        assert_eq!(part.file_bytes(), std::fs::metadata(part.path()).unwrap().len());
        assert_eq!(
            (prepared.csv_bytes(), prepared.file_bytes()),
            (part.csv_bytes(), part.file_bytes())
        );
    }

    #[test]
    fn upload_body_names_app_version_when_options_give_one() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let options = Options::new("9.8.7", dir.path());
        let prepared = outcome(outcomes_of(&keyed(), &db, &options), UploadSite::Wdgwars).ready();
        let csv = gunzip(prepared.parts()[0].path());
        assert!(csv.starts_with("WigleWifi-1.6,appRelease=9.8.7,"), "{csv}");
    }

    #[test]
    fn upload_body_stops_writing_when_csv_passes_part_cap() {
        let mut csv = Counted::new(Vec::new(), 10);
        std::io::Write::write_all(&mut csv, b"012345").unwrap();
        let error = std::io::Write::write_all(&mut csv, b"6789A").unwrap_err();
        assert_eq!(error.to_string(), "the part passes its cap");
        // The refused write wrote nothing, so what is there fits.
        assert_eq!((csv.bytes(), csv.into_inner()), (6, b"012345".to_vec()));
        // Every part of a split fits its cap the same way.
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let prepared = ready_capped(&keyed(), &many(dir.path(), 20), parts.path(), SMALL_CAP);
        assert!(prepared.parts().iter().all(|part| part.csv_bytes() <= SMALL_CAP));
    }

    #[test]
    fn upload_prepare_builds_parts_in_private_directory_when_ready() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 2);
        let mut outcomes = outcomes_of(&both(), &db, &options_in(parts.path()));
        let wigle = outcomes.pop().unwrap().1.ready();
        let wdgwars = outcomes.pop().unwrap().1.ready();
        // A directory each, named for the capture and this process, beside nothing else.
        let (wdgwars_dir, wigle_dir) = (built_in(&wdgwars), built_in(&wigle));
        assert_ne!(wdgwars_dir, wigle_dir);
        let mut names = Vec::new();
        for (built, file) in
            [(&wdgwars_dir, "wartui.wdgwars.csv.gz"), (&wigle_dir, "wartui.wigle.csv.gz")]
        {
            assert_eq!(built.parent(), Some(parts.path()));
            let name = built.file_name().unwrap().to_string_lossy().into_owned();
            let prefix = format!("wartui.{}-", std::process::id());
            assert!(name.starts_with(&prefix) && name.ends_with(".upload"), "{name}");
            let mode = std::fs::metadata(built).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{name}: {mode:o}");
            assert_eq!(entries(built), [file]);
            names.push(name);
        }
        names.sort();
        assert_eq!(entries(parts.path()), names);
    }

    #[test]
    fn upload_prepared_removes_its_directory_when_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let prepared = ready_capped(&keyed(), &many(dir.path(), 20), parts.path(), SMALL_CAP);
        assert!(prepared.parts().len() > 1);
        assert_eq!(entries(parts.path()).len(), 1);
        drop(prepared);
        assert!(entries(parts.path()).is_empty());
    }

    #[test]
    fn upload_prepare_leaves_no_directory_when_nothing_is_ready() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = uploaded_through_second(dir.path());
        let conn = open_readwrite(&db).unwrap();
        let id = record_upload(&conn, UploadSite::Wdgwars, 3, EPOCH_MS + 150_000, "8", 1).unwrap();
        set_upload_result(&conn, id, "done").unwrap();
        let other = tempfile::tempdir().unwrap();
        let unpositioned =
            capture(other.path(), vec![sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, None)]);
        let options = options_in(parts.path());
        // Nothing new for WDGWars, and no rows at all in the other capture.
        let nothing = outcome(outcomes_of(&keyed(), &db, &options), UploadSite::Wdgwars);
        assert!(matches!(nothing, Prepare::NothingNew { .. }), "{nothing:?}");
        let none = outcome(outcomes_of(&keyed(), &unpositioned, &options), UploadSite::Wdgwars);
        assert!(matches!(none, Prepare::NoRows(_)), "{none:?}");
        assert!(entries(parts.path()).is_empty(), "{:?}", entries(parts.path()));
    }

    #[test]
    fn upload_prepare_leaves_no_part_file_when_finished() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let prepared = ready_capped(&keyed(), &db, parts.path(), SMALL_CAP);
        // Only the parts, each under its name: no `.part` left by the attempts that split them.
        let names = entries(&built_in(&prepared));
        assert_eq!(names.len(), prepared.parts().len());
        assert!(names.iter().all(|name| name.ends_with(".wdgwars.csv.gz")), "{names:?}");
        // With nothing to send, nothing at all.
        let unpositioned = tempfile::tempdir().unwrap();
        let db =
            capture(unpositioned.path(), vec![sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, None)]);
        let empty = tempfile::tempdir().unwrap();
        let outcomes = outcomes_of(&keyed(), &db, &options_in(empty.path()));
        assert!(matches!(outcome(outcomes, UploadSite::Wdgwars), Prepare::NoRows(_)));
        assert!(entries(empty.path()).is_empty());
    }

    #[test]
    fn upload_prepare_removes_part_file_when_export_fails() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 2);
        // A channel that is not a number fails the export as it reads the row, after the part's
        // file is created.
        open_readwrite(&db).unwrap().execute_batch("UPDATE observation SET channel = 'x'").unwrap();
        let refusal = prepare(&keyed(), &db, &options_in(parts.path()));
        assert!(matches!(refusal, Err(Refusal::Export(_))), "{refusal:?}");
        assert!(entries(parts.path()).is_empty());
    }

    /// [`options_in`] `dir`, with a cancel flag already set.
    fn canceled_in(dir: &Path) -> Options {
        let cancel = Arc::new(AtomicBool::new(true));
        Options { cancel: Some(cancel), ..options_in(dir) }
    }

    #[test]
    fn upload_prepare_refuses_as_canceled_when_cancel_is_set() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let refusal = prepare(&both(), &db, &canceled_in(parts.path()));
        assert!(matches!(refusal, Err(Refusal::Canceled)), "{refusal:?}");
        assert!(entries(parts.path()).is_empty(), "{:?}", entries(parts.path()));
    }

    #[test]
    fn upload_prepare_interrupts_export_and_removes_its_files_when_canceled_mid_statement() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 200);
        // `resend` skips the cutoff's read, so the site's first statement is the export's, after
        // its directory and scratch file are made. The flag is set before it, and `prepare_site`
        // has no check of its own, so only the progress handler can stop it.
        let options = Options { resend: true, ..canceled_in(parts.path()) };
        let mut conn = open_readonly(&db).unwrap();
        interrupt_when_set(&mut conn, options.cancel.as_ref().unwrap()).unwrap();
        let credentials = Credentials::Wdgwars { key: "secret".to_owned() };
        let built = prepare_site(&conn, "wartui", credentials, &options, SMALL_CAP);

        let Err(Refusal::Export(error)) = &built else { panic!("not interrupted: {built:?}") };
        assert!(error.to_string().contains("interrupted"), "{error}");
        assert!(matches!(canceled_when_set(built, &options), Err(Refusal::Canceled)));
        assert!(entries(parts.path()).is_empty(), "{:?}", entries(parts.path()));
    }

    #[test]
    fn upload_prepare_splits_into_parts_under_cap_when_rows_exceed_it() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let prepared = ready_capped(&keyed(), &many(dir.path(), 20), parts.path(), SMALL_CAP);
        let names: Vec<String> = prepared
            .parts()
            .iter()
            .map(|part| part.path().file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(names.len() > 1, "{names:?}");
        for (n, name) in (1..).zip(&names) {
            assert_eq!(name, &format!("wartui-{n}.wdgwars.csv.gz"));
        }
        assert!(prepared.parts().iter().all(|part| part.csv_bytes() <= SMALL_CAP));
        // The summary totals the parts.
        assert_eq!(prepared.summary().rows, 20);
        assert_eq!(prepared.summary().last_id, Some(20));
    }

    #[test]
    fn upload_parts_together_hold_every_row_once_when_split() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let prepared = ready_capped(&keyed(), &db, parts.path(), SMALL_CAP);
        let mut after = 0;
        let mut rows = Vec::new();
        for part in prepared.parts() {
            let through = part.summary().last_id.unwrap();
            // What a separate upload through this part's cutoff, after the last one's, would send.
            let filter =
                ExportFilter { after: Some(after), through: Some(through), ..Default::default() };
            let csv = gunzip(part.path());
            assert_eq!(csv, exported(&db, &filter));
            rows.extend(csv.lines().skip(2).map(str::to_owned));
            after = through;
        }
        let whole = exported(&db, &ExportFilter::default());
        let mut every: Vec<String> = whole.lines().skip(2).map(str::to_owned).collect();
        rows.sort();
        every.sort();
        assert_eq!(rows, every);
    }

    #[test]
    fn upload_prepared_removes_every_part_file_when_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let prepared = ready_capped(&keyed(), &many(dir.path(), 20), parts.path(), SMALL_CAP);
        let built = built_in(&prepared);
        assert!(entries(&built).len() > 1);
        drop(prepared);
        assert!(entries(parts.path()).is_empty());
        assert!(!built.exists());
    }

    #[test]
    fn upload_sends_next_part_only_after_previous_one_stands() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let prepared = ready_capped(&keyed(), &db, parts.path(), SMALL_CAP);
        let of = prepared.parts().len();
        let mut answers = Vec::new();
        let queued: Vec<String> =
            (1..=of).map(|job| format!(r#"{{"ok":true,"job_id":{job}}}"#)).collect();
        let done: Vec<String> = (1..=of)
            .map(|job| format!(r#"{{"ok":true,"job_id":{job},"status":"done","result":{{}}}}"#))
            .collect();
        for (queued, done) in queued.iter().zip(&done) {
            answers.push(("202 Accepted", queued.as_str()));
            answers.push(("200 OK", done.as_str()));
        }
        let (base, server) = serve_sequence(&answers);
        let (outcome, said) = send_now(prepared, &db, &endpoints(&base, NOWHERE));
        let requests = server.join().unwrap();

        // Each part's job is followed to its end before the next part goes.
        let lines: Vec<String> = requests
            .iter()
            .map(|request| String::from_utf8_lossy(request).lines().next().unwrap().to_owned())
            .collect();
        for (at, pair) in lines.chunks(2).enumerate() {
            assert!(pair[0].starts_with("POST /api/v2/upload-csv "), "{lines:?}");
            assert!(
                pair[1].starts_with(&format!("GET /api/v2/upload-job/{} ", at + 1)),
                "{lines:?}"
            );
        }
        let names: Vec<String> = (1..=of).map(|n| format!("wartui-{n}.csv.gz")).collect();
        assert_eq!(sent_files(&requests), names);
        assert!(matches!(said[0], Progress::Part { n: 1, .. }), "{said:?}");
        assert!(said.contains(&Progress::Queued { job: of as u64, n: of, of }));
        assert_eq!((outcome.parts, outcome.sent(), outcome.attempted.len()), (of, of, of));
        assert!(!outcome.failed(), "{outcome:?}");
        // Each part is recorded, so nothing is new, and every file is gone.
        assert!(matches!(prepare_one(&keyed(), &db, false), Prepare::NothingNew { .. }));
        assert!(entries(parts.path()).is_empty());
    }

    #[test]
    fn upload_stops_site_when_a_part_fails_and_its_rows_follow_cutoff_on_retry() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let prepared = ready_capped(&keyed(), &db, parts.path(), SMALL_CAP);
        assert!(prepared.parts().len() > 2);
        let first_rows = prepared.parts()[0].summary().rows;
        let (base, server) = serve_sequence(&[
            ("202 Accepted", r#"{"ok":true,"job_id":1}"#),
            ("200 OK", r#"{"ok":true,"job_id":1,"status":"done","result":{}}"#),
            ("202 Accepted", r#"{"ok":true,"job_id":2}"#),
            ("200 OK", r#"{"ok":true,"job_id":2,"status":"failed","error":"bad rows"}"#),
        ]);
        // The server refuses a fifth request, failing the join, so no later part went.
        let (outcome, _) = send_now(prepared, &db, &endpoints(&base, NOWHERE));
        server.join().unwrap();

        assert_eq!(outcome.sent(), 1);
        assert!(outcome.failed());
        let [
            PartOutcome::Wdgwars { job: 1, waited: wdgwars::Waited::Done(_), .. },
            PartOutcome::Wdgwars { job: 2, waited: wdgwars::Waited::Failed(_), .. },
        ] = outcome.attempted.as_slice()
        else {
            panic!("{outcome:?}")
        };
        assert!(entries(parts.path()).is_empty(), "the unsent parts' files are left");
        // The retry sends every row after the first part, and only those.
        let retry = prepare_one(&keyed(), &db, false).ready();
        assert_eq!(retry.summary().rows, 20 - first_rows);
        assert_eq!(retry.previous().map(|p| p.job.as_str()), Some("1"));
    }

    #[test]
    fn upload_fails_when_earlier_part_end_is_unrecorded_and_later_parts_succeed() {
        let dir = tempfile::tempdir().unwrap();
        let parts = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let prepared = ready_capped(&keyed(), &db, parts.path(), SMALL_CAP);
        let of = prepared.parts().len();
        assert!(of > 2, "{of}");
        // Writing how job 1 ended fails, as a full disk would; every later write goes.
        open_readwrite(&db)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER refuse_first_result BEFORE UPDATE ON upload WHEN OLD.job = '1' \
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();
        let queued: Vec<String> =
            (1..=of).map(|job| format!(r#"{{"ok":true,"job_id":{job}}}"#)).collect();
        let done: Vec<String> = (1..=of)
            .map(|job| format!(r#"{{"ok":true,"job_id":{job},"status":"done","result":{{}}}}"#))
            .collect();
        let mut answers = Vec::new();
        for (queued, done) in queued.iter().zip(&done) {
            answers.push(("202 Accepted", queued.as_str()));
            answers.push(("200 OK", done.as_str()));
        }
        let (base, server) = serve_sequence(&answers);
        let (outcome, _) = send_now(prepared, &db, &endpoints(&base, NOWHERE));
        server.join().unwrap();

        // Every part went, and each one's job is kept, the first's unrecorded end with it.
        assert_eq!((outcome.parts, outcome.sent()), (of, of));
        let jobs: Vec<u64> = outcome
            .attempted
            .iter()
            .map(|part| match part {
                PartOutcome::Wdgwars { job, .. } => *job,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(jobs, (1..=of as u64).collect::<Vec<_>>());
        assert!(
            matches!(outcome.attempted[0], PartOutcome::Wdgwars { unrecorded: Some(_), .. }),
            "{outcome:?}"
        );
        assert!(outcome.failed(), "{outcome:?}");
    }

    #[test]
    fn upload_send_names_part_csv_gz_when_file_on_disk_is_site_suffixed() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let options = Options { to: Some(UploadSite::Wigle), ..options_in(dir.path()) };
        let prepared = outcome(outcomes_of(&both(), &db, &options), UploadSite::Wigle).ready();
        assert_eq!(prepared.parts()[0].path().file_name().unwrap(), "wartui.wigle.csv.gz");

        let (base, server) = serve_once("200 OK", WIGLE_QUEUED);
        let (outcome, _) = send_now(prepared, &db, &endpoints(NOWHERE, &base));
        assert!(!outcome.failed(), "{outcome:?}");
        assert_eq!(sent_files(&[server.join().unwrap()]), ["wartui.csv.gz"]);
        let split = PathBuf::from("/loot/wartui-2026-09-18-14-30-07-3.wdgwars.csv.gz");
        assert_eq!(sent_name(&split, UploadSite::Wdgwars), "wartui-2026-09-18-14-30-07-3.csv.gz");
    }

    #[test]
    fn upload_send_refuses_when_consent_names_other_parts() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let whole = tempfile::tempdir().unwrap();
        let split = tempfile::tempdir().unwrap();
        let one = ready_capped(&keyed(), &db, whole.path(), u64::MAX);
        let several = ready_capped(&keyed(), &db, split.path(), SMALL_CAP);
        // The same rows, through the same cutoff, cut differently.
        assert_eq!(one.summary().rows, several.summary().rows);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let consent = Consent::to(&one);
        let (outcome, said) = send_with(several, consent, &db, &endpoints(&base, &base));
        assert!(
            matches!(outcome.attempted.as_slice(), [PartOutcome::SendFailed(SendError::NoConsent)]),
            "{outcome:?}"
        );
        assert!(said.is_empty(), "{said:?}");
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err(), "the upload was sent anyway");
    }

    #[test]
    fn upload_prepared_debug_prints_no_credentials_when_formatted() {
        for site in [UploadSite::Wdgwars, UploadSite::Wigle] {
            let prepared = prepared(site, vec![part(9, 9, ExportSummary::default())], None);
            let debug = format!("{prepared:?}");
            assert!(!debug.contains("secret"), "{debug}");
            assert!(!debug.contains("AIDexamplename"), "{debug}");
            assert!(!debug.contains("exampletoken789"), "{debug}");
        }
    }

    #[test]
    fn upload_refuses_without_contacting_server_when_no_credentials() {
        // `prepare` takes no client, so a refusal here cannot have sent anything; the
        // capture does not even exist.
        let refusal = prepare(&ApiKeys::default(), Path::new("/nonexistent/wartui.db"), &options());
        assert!(matches!(refusal, Err(Refusal::NoCredentials)), "{refusal:?}");
    }

    #[test]
    fn upload_refuses_named_site_when_it_has_no_credentials() {
        let options = Options { to: Some(UploadSite::Wdgwars), ..options() };
        let outcomes =
            outcomes_of(&ApiKeys::default(), Path::new("/nonexistent/wartui.db"), &options);
        assert!(
            matches!(
                outcomes.as_slice(),
                [(
                    UploadSite::Wdgwars,
                    Prepare::Refused(SiteRefusal::Missing(Missing::WdgwarsKey))
                )]
            ),
            "{outcomes:?}"
        );
    }

    #[test]
    fn upload_refuses_every_site_when_capture_simulated() {
        let dir = tempfile::tempdir().unwrap();
        let records = vec![sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0))];
        let db = capture_simulated(dir.path(), records, true);
        for resend in [false, true] {
            let options = Options { resend, ..options_in(dir.path()) };
            let refusal = prepare(&both(), &db, &options);
            assert!(matches!(refusal, Err(Refusal::TestData)), "{refusal:?}");
        }
    }

    #[test]
    fn upload_refuses_when_capture_cannot_be_opened() {
        let refusal = prepare(&keyed(), Path::new("/nonexistent/wartui.db"), &options());
        assert!(matches!(refusal, Err(Refusal::Unopened(_))), "{refusal:?}");
    }

    #[test]
    fn upload_sends_nothing_when_capture_has_no_positioned_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), vec![sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, None)]);
        assert!(matches!(prepare_one(&keyed(), &db, false), Prepare::NoRows(_)));
    }

    #[test]
    fn upload_prepare_counts_host_source_sighting_when_capture_holds_one() {
        let dir = tempfile::tempdir().unwrap();
        let records = vec![
            phone_source(),
            sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS + 1_000, Some(37.0)),
            phone_sighting([0x02, 0, 0, 0, 0, 2], EPOCH_MS + 2_000, Some(37.0)),
        ];
        let db = capture(dir.path(), records);
        let prepared = prepare_one(&keyed(), &db, false).ready();
        let summary = prepared.summary();
        assert_eq!((summary.rows, summary.wifi.rows), (2, 2));
        assert_eq!(summary.wifi_bands.ghz6, 1);
        let sources: Vec<_> =
            summary.sources.iter().map(|s| (s.id, s.kind, s.radio, s.wifi, s.ble)).collect();
        // The capture holds no fleet row, so the fleet's sightings count under its id alone.
        assert_eq!(
            sources,
            [
                (SourceId::FLEET, None, None, 1, 0),
                (PHONE, Some(SourceKind::Phone), Some(SourceRadio::Wifi), 1, 0),
            ]
        );
    }

    #[test]
    fn upload_prepare_reports_no_rows_when_every_ssid_is_excluded() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 2);
        // `sighting` stores every network as `example`.
        let excluded_ssids = std::collections::HashSet::from([b"example".to_vec()]);
        let options = Options { excluded_ssids, ..options_in(dir.path()) };
        let outcomes = outcomes_of(&keyed(), &db, &options);
        let Prepare::NoRows(summary) = outcome(outcomes, UploadSite::Wdgwars) else {
            panic!("rows to upload")
        };
        assert_eq!(summary.excluded_ssid, 2);
    }

    #[test]
    fn upload_prepare_covers_every_configured_site_when_none_named() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let outcomes = outcomes_of(&both(), &db, &options_in(dir.path()));
        let sites: Vec<UploadSite> = outcomes.iter().map(|(site, _)| *site).collect();
        assert_eq!(sites, [UploadSite::Wdgwars, UploadSite::Wigle]);
        assert!(outcomes.iter().all(|(_, outcome)| matches!(outcome, Prepare::Ready(_))));
    }

    #[test]
    fn upload_prepare_covers_only_named_site_when_to_given() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let options = Options { to: Some(UploadSite::Wigle), ..options_in(dir.path()) };
        let outcomes = outcomes_of(&both(), &db, &options);
        let [(UploadSite::Wigle, Prepare::Ready(prepared))] = outcomes.as_slice() else {
            panic!("not WiGLE alone")
        };
        assert_eq!(prepared.site(), UploadSite::Wigle);
    }

    #[test]
    fn upload_prepare_refuses_wigle_when_token_missing() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let keys = ApiKeys { wigle_token: "  ".to_owned(), ..both() };
        let outcomes = outcomes_of(&keys, &db, &options_in(dir.path()));
        assert!(
            matches!(
                outcomes.as_slice(),
                [
                    (UploadSite::Wdgwars, Prepare::Ready(_)),
                    (
                        UploadSite::Wigle,
                        Prepare::Refused(SiteRefusal::Missing(Missing::WigleToken))
                    )
                ]
            ),
            "{outcomes:?}"
        );
    }

    #[test]
    fn upload_prepare_names_what_wigle_lacks_when_credentials_are_half() {
        let path = Path::new("/nonexistent/wartui.db");
        let only = Options { to: Some(UploadSite::Wigle), ..options() };
        for (name, token, missing) in [
            ("", "", Missing::WigleNameAndToken),
            ("AIDexamplename", "", Missing::WigleToken),
            ("", "exampletoken789", Missing::WigleName),
        ] {
            let keys =
                ApiKeys { wigle_name: name.to_owned(), wigle_token: token.to_owned(), ..keyed() };
            let outcomes = outcomes_of(&keys, path, &only);
            let [(UploadSite::Wigle, Prepare::Refused(SiteRefusal::Missing(found)))] =
                outcomes.as_slice()
            else {
                panic!("{outcomes:?}")
            };
            assert_eq!(*found, missing);
        }
    }

    #[test]
    fn upload_prepare_folds_wdgwars_alone_when_no_recapture_given() {
        // One network seen twice, 1 s apart: one row in WDGWars' hour, and each a row for WiGLE.
        let dir = tempfile::tempdir().unwrap();
        let db = capture(
            dir.path(),
            vec![
                sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
                sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS + 1_000, Some(37.1)),
            ],
        );
        let mut outcomes = outcomes_of(&both(), &db, &options_in(dir.path()));
        let Prepare::Ready(wigle) = outcomes.pop().unwrap().1 else { panic!("WiGLE not ready") };
        let Prepare::Ready(wdgwars) = outcomes.pop().unwrap().1 else {
            panic!("WDGWars not ready")
        };
        assert_eq!((wdgwars.summary().rows, wigle.summary().rows), (1, 2));
        assert_eq!((wdgwars.deduped(), wigle.deduped()), (true, false));
        assert_eq!((wdgwars.summary().sightings(), wigle.summary().sightings()), (2, 2));
    }

    #[test]
    fn upload_prepare_folds_every_site_over_given_window_when_recapture_given() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(
            dir.path(),
            vec![
                sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
                sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS + 10_000, Some(37.1)),
            ],
        );
        for (recapture, rows) in [(3_600, 1), (1, 2)] {
            let options = Options { recapture: Some(recapture), ..options_in(dir.path()) };
            for (site, outcome) in outcomes_of(&both(), &db, &options) {
                let Prepare::Ready(prepared) = outcome else { panic!("{site:?} not ready") };
                assert_eq!(prepared.summary().rows, rows, "{site:?} at {recapture} s");
                assert!(prepared.deduped(), "{site:?} at {recapture} s");
            }
        }
    }

    /// Three networks heard a minute apart, positioned, with a WDGWars upload recorded through
    /// the second.
    fn uploaded_through_second(dir: &Path) -> PathBuf {
        let db = capture(
            dir,
            vec![
                sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
                sighting([0x02, 0, 0, 0, 0, 2], EPOCH_MS + 60_000, Some(37.1)),
                sighting([0x02, 0, 0, 0, 0, 3], EPOCH_MS + 120_000, Some(37.2)),
            ],
        );
        let conn = open_readwrite(&db).unwrap();
        let id = record_upload(&conn, UploadSite::Wdgwars, 2, EPOCH_MS + 90_000, "7", 2).unwrap();
        set_upload_result(&conn, id, "done").unwrap();
        db
    }

    #[test]
    fn upload_prepare_sends_wigle_every_row_when_only_wdgwars_has_uploaded() {
        let dir = tempfile::tempdir().unwrap();
        let db = uploaded_through_second(dir.path());
        let outcomes = outcomes_of(&both(), &db, &options_in(dir.path()));
        let Prepare::Ready(wigle) = outcome(outcomes, UploadSite::Wigle) else {
            panic!("WiGLE not ready")
        };
        assert_eq!(wigle.summary().rows, 3);
        assert_eq!(wigle.previous(), None);
    }

    #[test]
    fn upload_records_job_and_cutoff_when_submit_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let prepared = prepare_one(&keyed(), &db, false).ready();
        assert_eq!(prepared.previous(), None);

        let (base, server) = serve_sequence(&[
            ("202 Accepted", r#"{"ok":true,"job_id":42}"#),
            ("200 OK", r#"{"ok":true,"job_id":42,"status":"done","result":{}}"#),
        ]);
        let (outcome, _) = send_now(prepared, &db, &endpoints(&base, NOWHERE));
        server.join().unwrap();
        let [PartOutcome::Wdgwars { job: 42, .. }] = outcome.attempted.as_slice() else {
            panic!("{outcome:?}")
        };

        // Everything went, so a repeat has nothing to send, and the record names the job.
        assert!(matches!(prepare_one(&keyed(), &db, false), Prepare::NothingNew { .. }));
        let previous = last_upload(&open_readonly(&db).unwrap(), UploadSite::Wdgwars)
            .unwrap()
            .expect("a record");
        assert_eq!((previous.job.as_str(), previous.rows), ("42", 1));
    }

    #[test]
    fn upload_records_wigle_transaction_as_queued_when_wigle_accepts() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let prepared = prepare_one(&wigle_only(), &db, false).ready();

        let (base, server) = serve_once("200 OK", WIGLE_QUEUED);
        let (sent, said) = send_now(prepared, &db, &endpoints(NOWHERE, &base));
        server.join().unwrap();
        let [PartOutcome::Wigle { queued, unrecorded: None }] = sent.attempted.as_slice() else {
            panic!("not a recorded WiGLE transaction: {sent:?}")
        };
        assert_eq!(queued.trans_id, "20261122-00017");
        assert!(matches!(said.as_slice(), [Progress::Part { n: 1, of: 1, .. }]), "{said:?}");

        let conn = open_readonly(&db).unwrap();
        let (site, job, result): (String, String, Option<String>) = conn
            .query_row("SELECT site, job, result FROM upload", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!((site.as_str(), job.as_str()), ("wigle", "20261122-00017"));
        assert_eq!(result.as_deref(), Some("queued"));
        // WiGLE has it all now, and WDGWars still has nothing.
        let outcomes = outcomes_of(&both(), &db, &options_in(dir.path()));
        let Prepare::NothingNew { previous, .. } = outcome(outcomes, UploadSite::Wigle) else {
            panic!("WiGLE has something new")
        };
        assert_eq!(previous.job, "20261122-00017");
        let outcomes = outcomes_of(&both(), &db, &options_in(dir.path()));
        assert!(matches!(outcome(outcomes, UploadSite::Wdgwars), Prepare::Ready(_)));
    }

    /// Make every later write of an upload's result fail on `db`, as a full disk would.
    fn refuse_result_writes(db: &Path) {
        open_readwrite(db)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER refuse_result BEFORE UPDATE ON upload \
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();
    }

    #[test]
    fn upload_returns_wigle_success_with_error_when_queued_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let prepared = prepare_one(&wigle_only(), &db, false).ready();
        refuse_result_writes(&db);

        let (base, server) = serve_once("200 OK", WIGLE_QUEUED);
        let (outcome, _) = send_now(prepared, &db, &endpoints(NOWHERE, &base));
        server.join().unwrap();
        let [PartOutcome::Wigle { queued, unrecorded: Some(error) }] = outcome.attempted.as_slice()
        else {
            panic!("not a WiGLE transaction with an unrecorded result: {outcome:?}")
        };
        assert_eq!(queued.trans_id, "20261122-00017");
        assert!(matches!(error, StoreError::Sqlite(_)), "{error:?}");
        assert!(!outcome.failed());

        // WiGLE has the file, and the row is still its cutoff.
        let conn = open_readonly(&db).unwrap();
        let (site, job, result): (String, String, Option<String>) = conn
            .query_row("SELECT site, job, result FROM upload", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!((site.as_str(), job.as_str(), result), ("wigle", "20261122-00017", None));
    }

    #[test]
    fn upload_sends_nothing_when_capture_not_writable() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let prepared = prepare_one(&keyed(), &db, false).ready();
        let mut permissions = std::fs::metadata(&db).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&db, permissions).unwrap();
        if std::fs::OpenOptions::new().write(true).open(&db).is_ok() {
            // Running as root, which file permissions do not stop.
            return;
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (outcome, _) = send_now(prepared, &db, &endpoints(&base, &base));
        assert!(
            matches!(
                outcome.attempted.as_slice(),
                [PartOutcome::SendFailed(SendError::Capture(StoreError::ReadOnly(_)))]
            ),
            "{outcome:?}"
        );
        listener.set_nonblocking(true).unwrap();
        let accepted = listener.accept();
        assert!(accepted.is_err(), "the upload was sent anyway");
    }

    #[test]
    fn upload_send_refuses_and_sends_nothing_when_consent_is_for_another_upload() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let mut outcomes = outcomes_of(&both(), &db, &options_in(dir.path()));
        let wigle = outcomes.pop().unwrap().1.ready();
        let wdgwars = outcomes.pop().unwrap().1.ready();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        // Consent to WiGLE's upload sends neither WDGWars' nor, rebuilt, a larger one.
        let consent = Consent::to(&wigle);
        let (outcome, _) = send_with(wdgwars, consent, &db, &endpoints(&base, &base));
        assert!(matches!(outcome.attempted[0], PartOutcome::SendFailed(SendError::NoConsent)));
        let summary = wigle.parts()[0].summary();
        let larger = ExportSummary { rows: summary.rows + 1, ..summary.clone() };
        let grown = prepared(UploadSite::Wigle, vec![part(0, 0, larger)], None);
        let (outcome, _) = send_with(grown, Consent::to(&wigle), &db, &endpoints(&base, &base));
        assert!(matches!(outcome.attempted[0], PartOutcome::SendFailed(SendError::NoConsent)));

        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err(), "the upload was sent anyway");
        assert!(last_upload(&open_readonly(&db).unwrap(), UploadSite::Wdgwars).unwrap().is_none());
    }

    #[test]
    fn upload_sends_only_new_sightings_when_repeated() {
        let dir = tempfile::tempdir().unwrap();
        let db = uploaded_through_second(dir.path());
        let prepared = prepare_one(&keyed(), &db, false).ready();
        assert_eq!(macs(prepared.parts()[0].path()), ["02:00:00:00:00:03"]);
        assert_eq!(prepared.previous().map(|p| p.job.as_str()), Some("7"));
    }

    #[test]
    fn upload_sends_everything_when_resend() {
        let dir = tempfile::tempdir().unwrap();
        let db = uploaded_through_second(dir.path());
        let prepared = prepare_one(&keyed(), &db, true).ready();
        assert_eq!(prepared.summary().rows, 3);
        assert_eq!(prepared.previous(), None);
    }

    #[test]
    fn upload_finish_records_failed_when_job_failed() {
        // A failed job is no cutoff, so the next upload sends what it carried again.
        let dir = tempfile::tempdir().unwrap();
        let db = uploaded_through_second(dir.path());
        let conn = open_readwrite(&db).unwrap();
        let record =
            record_upload(&conn, UploadSite::Wdgwars, 3, EPOCH_MS + 150_000, "8", 1).unwrap();
        let job = Job { id: 8, rows: 1, record };
        let failed = wdgwars::Waited::Failed("failed".to_owned());
        finish(&conn, &job, &failed, Duration::from_secs(3)).unwrap();

        let previous = last_upload(&open_readonly(&db).unwrap(), UploadSite::Wdgwars)
            .unwrap()
            .expect("a record");
        assert_eq!(previous.job, "7");
    }

    #[test]
    fn upload_reports_queued_then_outcome_when_job_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 1);
        let prepared = prepare_one(&keyed(), &db, false).ready();
        let bytes = prepared.file_bytes();
        let (base, server) = serve_sequence(&[
            ("202 Accepted", r#"{"ok":true,"job_id":42}"#),
            ("200 OK", r#"{"ok":true,"job_id":42,"status":"processing"}"#),
            ("200 OK", r#"{"ok":true,"job_id":42,"status":"done","result":{"imported":1}}"#),
        ]);
        let (outcome, said) = send_now(prepared, &db, &endpoints(&base, NOWHERE));
        server.join().unwrap();

        assert_eq!(
            said,
            [
                Progress::Part { n: 1, of: 1, bytes },
                Progress::Queued { job: 42, n: 1, of: 1 },
                Progress::State { job: 42, state: wdgwars::JobState::Processing },
            ]
        );
        let [PartOutcome::Wdgwars { job: 42, url, waited, unrecorded: None }] =
            outcome.attempted.as_slice()
        else {
            panic!("{outcome:?}")
        };
        assert_eq!(url, &format!("{base}/api/v2/upload-job/42"));
        let imported =
            wdgwars::Count { name: "imported".to_owned(), value: wdgwars::CountValue::Number(1) };
        assert_eq!(waited, &wdgwars::Waited::Done(vec![imported]));
        assert!(!outcome.failed());
        let conn = open_readonly(&db).unwrap();
        let result: Option<String> =
            conn.query_row("SELECT result FROM upload", [], |row| row.get(0)).unwrap();
        assert_eq!(result.as_deref(), Some("done"));
    }

    fn queued() -> wigle::Queued {
        wigle::Queued { trans_id: "20261122-00017".to_owned(), warning: None }
    }

    /// A one-part upload that ended as `last`.
    fn ended(last: PartOutcome) -> Outcome {
        Outcome { parts: 1, attempted: vec![last] }
    }

    /// A WDGWars part that waited to `waited`, its end recorded unless `unrecorded`.
    fn followed(waited: wdgwars::Waited, unrecorded: bool) -> PartOutcome {
        PartOutcome::Wdgwars {
            job: 42,
            url: format!("{NOWHERE}/api/v2/upload-job/42"),
            waited,
            unrecorded: unrecorded.then_some(StoreError::NotACapture),
        }
    }

    #[test]
    fn upload_outcome_fails_when_not_sent() {
        assert!(ended(PartOutcome::SendFailed(SendError::NoConsent)).failed());
        let site = SendError::Site(SiteError::TooLarge);
        assert!(ended(PartOutcome::SendFailed(site)).failed());
    }

    #[test]
    fn upload_outcome_fails_when_import_failed() {
        assert!(ended(followed(wdgwars::Waited::Failed("bad header".to_owned()), false)).failed());
    }

    #[test]
    fn upload_outcome_fails_when_end_unrecorded() {
        assert!(ended(followed(wdgwars::Waited::Done(Vec::new()), true)).failed());
    }

    #[test]
    fn upload_outcome_fails_when_a_part_was_not_sent() {
        // Two parts went, and the third was never attempted.
        let went = || PartOutcome::Wigle { queued: queued(), unrecorded: None };
        let outcome = Outcome { parts: 3, attempted: vec![went(), went()] };
        assert_eq!(outcome.sent(), 2);
        assert!(outcome.failed());
    }

    #[test]
    fn upload_outcome_fails_when_an_earlier_part_calls_for_a_retry() {
        let unrecorded = followed(wdgwars::Waited::Done(Vec::new()), true);
        let done = || followed(wdgwars::Waited::Done(Vec::new()), false);
        let outcome = Outcome { parts: 3, attempted: vec![unrecorded, done(), done()] };
        assert_eq!(outcome.sent(), 3);
        assert!(outcome.failed());
    }

    #[test]
    fn upload_outcome_succeeds_when_wigle_queued_with_an_unwritten_result() {
        // WiGLE has the file and the row is a cutoff, so a retry would send nothing new.
        let last =
            PartOutcome::Wigle { queued: queued(), unrecorded: Some(StoreError::NotACapture) };
        assert!(!ended(last).failed());
    }

    #[test]
    fn upload_remove_leftovers_removes_only_dead_upload_directories() {
        const LIVE: u32 = 4_000_000;
        let parts = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let stem = "wartui-2026-05-01-18-00-00";
        let mut made = Vec::new();
        for _ in 0..2 {
            let dir = PartsDir::create(parts.path(), stem).unwrap();
            std::fs::write(dir.path().join(format!("{stem}.wigle.csv.gz")), b"rows").unwrap();
            made.push(dir.path().to_owned());
            // Left behind, as a killed upload leaves it.
            std::mem::forget(dir);
        }
        // Another instance's upload, under way.
        std::fs::create_dir(parts.path().join(format!("{stem}.{LIVE}-0.upload"))).unwrap();
        std::fs::write(parts.path().join(format!("{stem}.db")), b"capture").unwrap();
        std::fs::write(parts.path().join(format!("{stem}.csv.gz")), b"export").unwrap();
        std::fs::create_dir(parts.path().join("notes.upload")).unwrap();
        std::fs::create_dir(parts.path().join("wartui.12-.upload")).unwrap();
        std::fs::write(parts.path().join("wartui.1-0.upload"), b"file").unwrap();
        std::fs::write(outside.path().join("kept"), b"kept").unwrap();
        std::os::unix::fs::symlink(outside.path(), parts.path().join("wartui.2-0.upload")).unwrap();
        let before = entries(parts.path());

        let leftovers = remove_leftovers_with(parts.path(), |pid| pid == LIVE);

        assert_eq!(leftovers.removed, 2);
        assert_eq!(leftovers.skipped, 1);
        assert!(leftovers.failures.is_empty(), "{:?}", leftovers.failures);
        let names: Vec<_> =
            made.iter().map(|path| path.file_name().unwrap().to_str().unwrap()).collect();
        let kept: Vec<_> =
            before.iter().filter(|name| !names.contains(&name.as_str())).cloned().collect();
        assert_eq!(entries(parts.path()), kept);
        assert_eq!(kept.len(), 7);
        assert!(kept.contains(&format!("{stem}.{LIVE}-0.upload")));
        // The link is not followed.
        assert_eq!(entries(outside.path()), ["kept"]);
    }

    #[test]
    fn upload_remove_leftovers_removes_own_pid_when_checking_live_processes() {
        assert!(!pid_alive(std::process::id()));
        let parts = tempfile::tempdir().unwrap();
        let dir = PartsDir::create(parts.path(), "wartui-2026-05-01-18-00-00").unwrap();
        std::mem::forget(dir);

        let leftovers = remove_leftovers(parts.path());

        assert_eq!((leftovers.removed, leftovers.skipped), (1, 0));
        assert!(leftovers.failures.is_empty(), "{:?}", leftovers.failures);
        assert!(entries(parts.path()).is_empty());
    }

    #[test]
    fn upload_remove_leftovers_removes_nothing_when_dir_is_missing() {
        let parts = tempfile::tempdir().unwrap();
        let leftovers = remove_leftovers(&parts.path().join("missing"));
        assert_eq!(leftovers.removed, 0);
        assert!(leftovers.failures.is_empty(), "{:?}", leftovers.failures);
    }

    #[test]
    fn upload_dir_pid_parses_when_named_as_parts_dir_names_it() {
        for (name, pid) in [
            ("wartui-2026-05-01-18-00-00.123-4.upload", Some(123)),
            ("wartui.1-0.upload", Some(1)),
            ("a.b.c.9-10.upload", Some(9)),
            ("wartui.4294967295-0.upload", Some(u32::MAX)),
            ("wartui.4294967296-0.upload", None),
            ("wartui-2026-05-01-18-00-00.db", None),
            ("wartui-2026-05-01-18-00-00.csv.gz", None),
            ("notes.upload", None),
            (".1-0.upload", None),
            ("wartui.12-.upload", None),
            ("wartui.-3.upload", None),
            ("wartui.12.upload", None),
            ("wartui.1-2-3.upload", None),
            ("wartui.1a-0.upload", None),
            ("wartui.1-0.upload.tmp", None),
        ] {
            assert_eq!(upload_dir_pid(name), pid, "{name}");
        }
    }

    #[test]
    fn upload_outcome_succeeds_when_done() {
        assert!(!ended(followed(wdgwars::Waited::Done(Vec::new()), false)).failed());
        let unfollowed = wdgwars::Unfollowed::TimedOut { secs: 30, last: None };
        assert!(!ended(followed(wdgwars::Waited::Unfollowed(unfollowed), false)).failed());
        assert!(!ended(PartOutcome::Wigle { queued: queued(), unrecorded: None }).failed());
    }

    #[test]
    fn upload_status_names_http_status_when_error_stands_for_one() {
        let said = Some("no".to_owned());
        for (error, code) in [
            (SiteError::Status { code: 404, said: said.clone() }, Some(404)),
            (SiteError::TooLarge, Some(413)),
            (SiteError::TooManyUploads { reason: said.clone() }, Some(429)),
            // WDGWars' 401 and 403 both land here, so it names neither.
            (SiteError::CredentialsRejected { reason: said }, None),
            (SiteError::Unsent { url: NOWHERE.to_owned(), error: "refused".to_owned() }, None),
            (SiteError::NotText, None),
        ] {
            assert_eq!(status(&error), code, "{error:?}");
        }
    }
}
