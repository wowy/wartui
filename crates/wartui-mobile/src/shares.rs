//! The WiGLE CSVs built for a share or a save, as temporary files under the app's temporary
//! directory.
//!
//! **A CSV is built for the share that asks for it, and never kept as the capture's.** The `.db` is
//! the record: a running capture's gains rows, and the excluded SSIDs change, so a stored CSV would
//! hold what the operator has since left out.
//!
//! **Each share gets a directory of its own**, `shares/<pid>-<n>`, mode 0700, so the file keeps its
//! plain name, which is the name the receiving app shows. A phone gives a new process a pid an old
//! one had, so a name already taken passes to the next number. A build that fails or panics
//! removes its directory ([`ShareDir`]).
//!
//! **The file outlives the share.** The app that receives it may open it long after the share sheet
//! closes, such as a mail client that sends when it next has a network, and nothing says when it
//! has. So no share removes its own file: [`sweep`] removes the directories last modified over
//! [`KEEP_FOR`] ago, at start and before each build. A day is longer than a receiver waits, and
//! bounds what the CSVs of long drives take on the phone. A directory stamped in the future was made
//! under another clock setting, so its age is unknown and it stays.
//!
//! **Every one is under `shares/` alone.** Android's `FileProvider` hands other apps files from the
//! directories it is told of, and it is told of this one: an upload's parts and SQLite's temporary
//! files are in the same cache, and no other app may be given those.

use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use wartui_app::capture::{self, ExportDone};
use wartui_app::export::ExportError;

/// The CSVs' directory, in the app's temporary directory.
const SHARES: &str = "shares";

/// How long a CSV is kept for the app it was shared with.
const KEEP_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// Write the capture at `db` as gzipped WiGLE CSV files in a new directory under `temp`, leaving
/// out `excluded_ssids`, once the CSVs too old at `now` are gone.
///
/// # Errors
/// The step that failed. Nothing of this build is left.
pub(crate) fn build_csv(
    db: &Path,
    temp: &Path,
    excluded_ssids: &[String],
    version: &str,
    now: SystemTime,
) -> Result<ExportDone, ExportError> {
    sweep(temp, now);
    let dir = ShareDir::create(temp).map_err(ExportError::Create)?;
    let done = capture::export_into(db, dir.path(), excluded_ssids, version)?;
    dir.keep();
    Ok(done)
}

/// Remove the shares' directories under `temp` last modified over [`KEEP_FOR`] before `now`. A
/// failure is logged, and the rest still go. A symlink is never followed, and a file is no share's.
pub(crate) fn sweep(temp: &Path, now: SystemTime) {
    let shares = temp.join(SHARES);
    let mut removed = 0_usize;
    for path in directories_in(&shares) {
        match is_old(&path, now).and_then(|old| {
            if old {
                std::fs::remove_dir_all(&path)?;
            }
            Ok(old)
        }) {
            Ok(old) => removed += usize::from(old),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "removing an old share");
            }
        }
    }
    if removed > 0 {
        tracing::info!(removed, "old shares");
    }
}

/// The real directories in `shares`: none when it is missing, or is itself a symlink. What cannot
/// be read is logged and left out.
fn directories_in(shares: &Path) -> Vec<PathBuf> {
    let read = || -> io::Result<Vec<PathBuf>> {
        if std::fs::symlink_metadata(shares)?.is_symlink() {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        for entry in std::fs::read_dir(shares)? {
            let entry = entry?;
            // The entry's own type: a link to a directory is a link.
            if entry.file_type()?.is_dir() {
                found.push(entry.path());
            }
        }
        Ok(found)
    };
    match read() {
        Ok(found) => found,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            tracing::warn!(dir = %shares.display(), %error, "reading the shares");
            Vec::new()
        }
    }
}

/// Whether `path` was last modified over [`KEEP_FOR`] before `now`.
fn is_old(path: &Path, now: SystemTime) -> io::Result<bool> {
    let modified = std::fs::symlink_metadata(path)?.modified()?;
    // An error is a time after `now`.
    Ok(now.duration_since(modified).is_ok_and(|age| age > KEEP_FOR))
}

/// A share's new directory. Dropping it removes it and what it holds, unless [`ShareDir::keep`]
/// gave it to the share.
struct ShareDir {
    path: PathBuf,
    kept: bool,
}

impl ShareDir {
    /// A new directory under `temp`'s shares, private to this user.
    fn create(temp: &Path) -> io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        Self::create_numbered(temp, &NEXT)
    }

    /// [`ShareDir::create`], numbered from `next`.
    fn create_numbered(temp: &Path, next: &AtomicUsize) -> io::Result<Self> {
        let shares = temp.join(SHARES);
        std::fs::create_dir_all(&shares)?;
        loop {
            let n = next.fetch_add(1, Ordering::Relaxed);
            let path = shares.join(format!("{}-{n}", std::process::id()));
            // `create`, not `create_all`: a path that exists is refused, not reused.
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self { path, kept: false }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// Leave the directory for [`sweep`].
    fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for ShareDir {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        if let Err(error) = std::fs::remove_dir_all(&self.path) {
            tracing::warn!(path = %self.path.display(), %error, "removing a failed share");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use wartui_app::upload::testing::{EPOCH_MS, dated_capture, sighting};

    use super::*;

    const HOUR: Duration = Duration::from_secs(60 * 60);

    /// The time the tests' sweeps run at.
    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }

    fn stamp(dir: &Path, modified: SystemTime) {
        let dir = std::fs::File::open(dir).expect("opening the directory");
        dir.set_modified(modified).expect("stamping the directory");
    }

    /// A share's directory named `name` under `temp`, holding a file, last modified at `modified`.
    fn share(temp: &Path, name: &str, modified: SystemTime) -> PathBuf {
        let dir = temp.join(SHARES).join(name);
        std::fs::create_dir_all(&dir).expect("creating a share");
        std::fs::write(dir.join("wartui-2026-05-01-18-00-00.csv.gz"), b"csv").expect("a CSV");
        stamp(&dir, modified);
        dir
    }

    /// The entries of `temp`'s shares.
    fn entries(temp: &Path) -> usize {
        std::fs::read_dir(temp.join(SHARES)).expect("reading the shares").count()
    }

    #[test]
    fn sweep_removes_share_when_it_is_over_a_day_old() {
        let temp = tempfile::tempdir().expect("temp dir");
        let old = share(temp.path(), "1-0", now() - 25 * HOUR);
        let day = share(temp.path(), "1-1", now() - 24 * HOUR);
        let recent = share(temp.path(), "1-2", now() - HOUR);
        sweep(temp.path(), now());
        assert!(!old.exists());
        assert!(day.is_dir());
        assert!(recent.is_dir());
    }

    #[test]
    fn sweep_keeps_share_when_it_is_stamped_in_the_future() {
        let temp = tempfile::tempdir().expect("temp dir");
        let future = share(temp.path(), "1-0", now() + 48 * HOUR);
        sweep(temp.path(), now());
        assert!(future.is_dir());
    }

    #[test]
    fn sweep_leaves_link_and_its_target_when_the_target_is_old() {
        let temp = tempfile::tempdir().expect("temp dir");
        let elsewhere = tempfile::tempdir().expect("temp dir");
        let target = share(elsewhere.path(), "1-0", now() - 48 * HOUR);
        std::fs::create_dir_all(temp.path().join(SHARES)).expect("creating the shares");
        let link = temp.path().join(SHARES).join("1-0");
        symlink(&target, &link).expect("linking");
        sweep(temp.path(), now());
        assert!(link.is_symlink());
        assert!(target.is_dir());
    }

    #[test]
    fn sweep_removes_nothing_when_the_shares_are_a_link() {
        let temp = tempfile::tempdir().expect("temp dir");
        let elsewhere = tempfile::tempdir().expect("temp dir");
        let target = share(elsewhere.path(), "1-0", now() - 48 * HOUR);
        symlink(elsewhere.path().join(SHARES), temp.path().join(SHARES)).expect("linking");
        sweep(temp.path(), now());
        assert!(target.is_dir());
    }

    #[test]
    fn sweep_makes_nothing_when_the_directory_is_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let temp = dir.path().join("temp");
        sweep(&temp, now());
        assert!(!temp.exists());
    }

    #[test]
    fn sweep_leaves_everything_else_when_it_is_not_a_share() {
        let temp = tempfile::tempdir().expect("temp dir");
        let old = share(temp.path(), "1-0", now() - 48 * HOUR);
        // A file among the shares, and a directory beside them.
        let file = temp.path().join(SHARES).join("note");
        std::fs::write(&file, b"note").expect("writing a file");
        stamp(&file, now() - 48 * HOUR);
        let beside = temp.path().join("other");
        std::fs::create_dir(&beside).expect("creating a directory");
        stamp(&beside, now() - 48 * HOUR);
        sweep(temp.path(), now());
        assert!(!old.exists());
        assert!(file.is_file());
        assert!(beside.is_dir());
    }

    #[test]
    fn share_dir_is_private_when_created() {
        let temp = tempfile::tempdir().expect("temp dir");
        let dir = ShareDir::create(temp.path()).expect("a directory");
        let mode = std::fs::metadata(dir.path()).expect("its metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn share_dir_takes_next_number_when_an_earlier_process_left_its_name() {
        let temp = tempfile::tempdir().expect("temp dir");
        // Two leftovers of a process that had this one's pid.
        let pid = std::process::id();
        for n in 0..2 {
            share(temp.path(), &format!("{pid}-{n}"), now());
        }
        let dir = ShareDir::create_numbered(temp.path(), &AtomicUsize::new(0)).expect("one");
        assert_eq!(dir.path(), temp.path().join(SHARES).join(format!("{pid}-2")));
        drop(dir);
        assert_eq!(entries(temp.path()), 2);
    }

    #[test]
    fn share_dir_goes_when_its_build_panics() {
        let temp = tempfile::tempdir().expect("temp dir");
        let built = std::panic::catch_unwind(|| {
            let dir = ShareDir::create(temp.path()).expect("a directory");
            std::fs::write(dir.path().join("half.part"), b"half").expect("a part");
            panic!("the build died");
        });
        assert!(built.is_err());
        assert_eq!(entries(temp.path()), 0);
    }

    #[test]
    fn build_csv_leaves_no_directory_when_the_capture_does_not_open() {
        let temp = tempfile::tempdir().expect("temp dir");
        let db = temp.path().join("wartui-2026-05-01-18-00-00.db");
        std::fs::write(&db, b"not a database").expect("writing the file");
        assert!(build_csv(&db, temp.path(), &[], "test", now()).is_err());
        assert_eq!(entries(temp.path()), 0);
    }

    #[test]
    fn build_csv_sweeps_old_shares_when_it_builds() {
        let temp = tempfile::tempdir().expect("temp dir");
        let rows = vec![sighting([2, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0))];
        let db = dated_capture(temp.path(), "2026-05-01-18-00-00", rows, false);
        let old = share(temp.path(), "1-0", now() - 25 * HOUR);
        let done = build_csv(&db, temp.path(), &[], "test", now()).expect("a CSV");
        assert!(!old.exists());
        assert_eq!(done.files.len(), 1);
        assert!(done.files[0].is_file());
    }
}
