//! The free space on the disk holding a capture, which core has injected rather than reads
//! ([`wartui_core::space`]).
//!
//! Read from the directory, not the file: [`Session::start`](crate::session::Session::start) asks
//! before the file exists. The figure is the space open to this user (`f_bavail`), since a
//! filesystem may hold some back for root (`f_bfree`), and a capture cannot have that part.
//!
//! A read that fails is an unknown, never a zero, so it ends no capture. It is logged once: a
//! filesystem that refuses one reading refuses them all, every few seconds.
//!
//! So is a filesystem of no blocks at all. A FUSE filesystem without a `statfs` handler answers with
//! every count 0, and taking that for a full disk would refuse every start on it. A disk that is
//! really full still has its size.

use std::path::{Path, PathBuf};

use wartui_core::space::FreeSpace;

/// Reads the free space on the disk holding one capture.
#[derive(Debug)]
pub struct DiskSpace {
    /// The directory holding the capture.
    dir: PathBuf,
    /// A failed read has been logged.
    logged: bool,
}

impl DiskSpace {
    /// A reader for the disk that `capture` goes on, whether or not the file exists yet.
    #[must_use]
    pub fn holding(capture: &Path) -> Self {
        // A bare file name's parent is empty, which names no directory.
        let dir = capture.parent().filter(|dir| !dir.as_os_str().is_empty());
        Self { dir: dir.unwrap_or(Path::new(".")).to_owned(), logged: false }
    }
}

impl FreeSpace for DiskSpace {
    fn free_bytes(&mut self) -> Option<u64> {
        match rustix::fs::statvfs(&self.dir) {
            Ok(disk) => free_of(disk.f_blocks, disk.f_bavail, disk.f_frsize),
            Err(error) => {
                if !self.logged {
                    self.logged = true;
                    tracing::debug!(dir = %self.dir.display(), %error, "reading the free space");
                }
                None
            }
        }
    }
}

/// The bytes in `available` blocks of `block_size`, on a filesystem of `blocks`, or `None` for one
/// that reports no size.
fn free_of(blocks: u64, available: u64, block_size: u64) -> Option<u64> {
    (blocks > 0).then(|| available.saturating_mul(block_size))
}

/// A free-space reader that says what a test tells it.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use std::sync::{Arc, Mutex, PoisonError};

    use wartui_core::space::FreeSpace;

    /// A disk whose free space the test sets. Its clones are the one disk, so a test keeps one and
    /// hands a capture another. The default cannot be read.
    #[derive(Debug, Clone, Default)]
    pub struct FakeDisk(Arc<Mutex<Option<u64>>>);

    impl FakeDisk {
        /// A disk with `free` bytes left.
        #[must_use]
        pub fn with(free: u64) -> Self {
            Self(Arc::new(Mutex::new(Some(free))))
        }

        /// Leave `free` bytes from the next reading on.
        pub fn set(&self, free: u64) {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(free);
        }
    }

    impl FreeSpace for FakeDisk {
        fn free_bytes(&mut self) -> Option<u64> {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_space_reads_a_figure_when_directory_exists() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut space = DiskSpace::holding(&dir.path().join("wartui.db"));
        assert!(space.free_bytes().is_some_and(|free| free > 0), "{space:?}");
    }

    #[test]
    fn disk_space_reads_none_when_filesystem_reports_no_size() {
        assert_eq!(free_of(0, 0, 0), None);
        assert_eq!(free_of(0, 0, 4096), None);
        assert_eq!(free_of(1_000, 0, 4096), Some(0), "a disk that is really full");
        assert_eq!(free_of(1_000, 10, 4096), Some(40_960));
        assert_eq!(free_of(u64::MAX, u64::MAX, 4096), Some(u64::MAX));
    }

    #[test]
    fn disk_space_reads_none_when_directory_is_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut space = DiskSpace::holding(&dir.path().join("gone").join("wartui.db"));
        assert_eq!(space.free_bytes(), None);
        assert_eq!(space.free_bytes(), None, "and again, once logged");
    }

    #[test]
    fn disk_space_reads_working_directory_when_capture_is_a_bare_name() {
        let mut space = DiskSpace::holding(Path::new("wartui.db"));
        assert_eq!(space.dir, Path::new("."));
        assert!(space.free_bytes().is_some(), "{space:?}");
    }
}
