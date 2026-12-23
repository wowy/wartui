//! When a Map that follows the position redraws: at most once per interval of `[pager]
//! map-refresh`, always with the newest state.
//!
//! **The pacing is here, ahead of the layout**, rather than on the paint thread (`crate::device`).
//! A redraw skipped there has already cost its layout, every street and territory placed, so one
//! skipped here costs neither layout nor paint. And the paint thread sees only frames: it cannot
//! tell a pan, which the operator waits on, from the position moving.
//!
//! **Only what moves the map on its own is paced**: a snapshot, the trail and Map on Home's
//! receiver. The loop asks [`Pace::moved`] for each. One inside the interval is owed, not queued:
//! the loop draws the state as it is at [`Pace::due`], so a burst costs one frame and its last
//! position is never dropped. Anything else draws at once and says so with [`Pace::drew`], which
//! pays what is owed, since that frame shows it, and starts the interval again.
//!
//! **The interval comes with each call**, so a change of setting counts from the last frame drawn,
//! with nothing here to update. Times are milliseconds on the input's clock
//! (`crate::device::Device::input_ms`), as `UiState::hold_due`'s are, so tests need no clock.

use std::time::Duration;

/// When the Map was last drawn, and whether a redraw is owed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pace {
    /// When the Map was last drawn, or `None` with no Map up.
    drawn_ms: Option<u64>,
    /// The Map has moved since.
    owed: bool,
}

impl Pace {
    /// The Map moved at `now_ms`. Returns whether to draw it now, `every` or more after the last
    /// frame; otherwise the redraw is owed at [`Self::due`].
    #[must_use]
    pub fn moved(&mut self, now_ms: u64, every: Duration) -> bool {
        let now = self.end(every).is_none_or(|end| now_ms >= end);
        self.owed |= !now;
        now
    }

    /// The Map was drawn at `now_ms`, whatever asked for it: nothing is owed, and the interval
    /// starts again.
    pub const fn drew(&mut self, now_ms: u64) {
        *self = Self { drawn_ms: Some(now_ms), owed: false };
    }

    /// When the redraw owed is due, `every` after the last frame, or `None` with none owed. It may
    /// be past, and stays until [`Self::drew`] or [`Self::reset`].
    #[must_use]
    pub fn due(&self, every: Duration) -> Option<u64> {
        self.end(every).filter(|_| self.owed)
    }

    /// No Map is up: nothing is owed, and the next Map starts afresh.
    pub const fn reset(&mut self) {
        *self = Self { drawn_ms: None, owed: false };
    }

    /// The end of the interval the last frame started.
    fn end(&self, every: Duration) -> Option<u64> {
        let every = u64::try_from(every.as_millis()).unwrap_or(u64::MAX);
        self.drawn_ms.map(|drawn| drawn.saturating_add(every))
    }
}
