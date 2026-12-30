//! The wait for a position that both keeps for offline share: the WDGWars territories'
//! ([`territory`](super::territory)) and the streets' ([`streets`](super::streets)).
//!
//! **A press with no position waits for one, for [`KEEP_LOCATE_FOR`].** The press may come before
//! the location permission is answered or before the first fix, and a line that only says to try
//! again cannot tell the operator that location is off. So the wait words why the phone gives no
//! position, when the phone says. It ends at all because the operator may be where the phone never
//! places itself, and the phone's location should not stay wanted for nothing.
//!
//! The wait holds no position, so it has nothing to keep out of a log. Each keep decides what a
//! position it can plan around is, and what its line says when the wait ends.

use std::time::Duration;

use tokio::time::Instant;
use wartui_core::feed::FeedLoss;

use super::territory::{KeepProgress, KeepRadius};
use crate::host::Host;
use crate::settings::Distance;
use crate::wording::map as words;

/// How long a keep asked for with no position waits for one. [`words::KEEP_NO_POSITION`] and
/// [`words::STREETS_NO_POSITION`] name it.
pub const KEEP_LOCATE_FOR: Duration = Duration::from_secs(120);

/// A keep waiting for a position. It holds none.
pub(crate) struct Locating {
    radius: KeepRadius,
    distance: Distance,
    /// When it was asked for.
    since: Instant,
    /// Why the phone's location gives no fix, as last read.
    loss: Option<FeedLoss>,
}

impl Locating {
    /// A keep at `radius` in `distance`'s units, asked for at `now`.
    pub(crate) const fn new(radius: KeepRadius, distance: Distance, now: Instant) -> Self {
        Self { radius, distance, since: now, loss: None }
    }

    /// The radius in meters.
    pub(crate) fn meters(&self) -> f64 {
        self.radius.meters(self.distance)
    }

    /// The radius worded, for how the keep ends.
    pub(crate) fn label(&self) -> String {
        words::keep_radius(self.radius, self.distance)
    }

    /// No position came by `now`: note `loss`, why the phone's location gives none, and return
    /// whether the keep still waits. It stops once [`KEEP_LOCATE_FOR`] has passed since it was
    /// asked for.
    pub(crate) fn waits(&mut self, loss: Option<FeedLoss>, now: Instant) -> bool {
        if now.duration_since(self.since) < KEEP_LOCATE_FOR {
            self.loss = loss;
            true
        } else {
            false
        }
    }

    /// Its progress on `host`: none yet, worded with the loss.
    pub(crate) fn progress(&self, host: Host) -> KeepProgress {
        KeepProgress { on: 0, of: 0, line: words::keep_locating(self.loss, host) }
    }
}
