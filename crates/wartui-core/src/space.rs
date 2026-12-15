//! Free space on the disk holding the capture, and how little of it ends one.
//!
//! **A capture stops while it can still close out.** On a disk full at the close, the checkpoint
//! fails, the WAL is never rewound, and neither `ended_at` nor the last batch lands. So a capture
//! ends itself at [`RESERVE`], the way a quit ends it ([`crate::runtime`]), and the view warns from
//! [`WARN`].
//!
//! [`RESERVE`] covers what is written between the sample that finds the disk short and the end:
//!
//! - the WAL copied into the database at the close, up to the 64 MiB it is truncated at
//!   ([`crate::store::Checkpoint::Background`]);
//! - one host sample's rows ([`crate::runtime::HOST_SAMPLE`]), about 13 MiB in the benchmark's
//!   busiest;
//! - the stop itself, up to [`crate::runtime::QUIT_WAIT`], and its last batch.
//!
//! The rest is left to the system and to other programs, since a device behaves badly with no disk
//! left. Space something else takes faster than the samples come can still run out first.
//!
//! **Core reads no disk's free space.** The call is the OS's, and this crate compiles for a phone,
//! so whoever starts a capture injects a [`FreeSpace`] into [`crate::runtime::drive`].
//! `wartui-app`'s `disk` is the real one. With none, or where the figure cannot be read, a capture
//! stops only once a write has found the disk full.

/// The free space a capture leaves, in bytes: with less, it ends itself, and none starts.
pub const RESERVE: u64 = 256 << 20;

/// The free space, in bytes, below which the view says the capture is about to stop.
pub const WARN: u64 = 1 << 30;

/// What reads the free space on the disk holding the capture, once per host sample
/// ([`crate::runtime::HOST_SAMPLE`]).
pub trait FreeSpace: Send + std::fmt::Debug {
    /// The bytes this user may still write there, or `None` when it cannot be read.
    fn free_bytes(&mut self) -> Option<u64>;
}

/// `bytes` in whole MiB, rounded down, so a figure just under [`RESERVE`] never reads as the
/// reserve itself.
#[must_use]
pub const fn whole_mib(bytes: u64) -> u64 {
    bytes >> 20
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_mib_rounds_down_when_figure_is_just_under_the_reserve() {
        assert_eq!(whole_mib(RESERVE), 256);
        assert_eq!(whole_mib(RESERVE - 1), 255);
        assert_eq!(whole_mib(WARN - 1), 1023);
        assert_eq!(whole_mib(0), 0);
    }
}
