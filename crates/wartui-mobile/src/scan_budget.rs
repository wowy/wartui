//! The phone's budget of scan starts: a `Radio` that holds a start the phone would refuse.
//!
//! **Android allows five scan starts per 30 s**, and refuses the next with no error the app can
//! read: the scan hears nothing. One `Connect` is many starts, since the transport retries without
//! end and every try after a failed direct connection scans. So the app core wraps the radio it
//! hands the transport and the survey in [`Budgeted`], which counts every `scan()` and holds a
//! start past [`SCAN_STARTS_PER_WINDOW`] in [`SCAN_WINDOW`] until the oldest ages out, whoever
//! asked. The limit keeps one start in hand below Android's.
//!
//! **A hold is not a failed start.** `Radio::scan_slot` resolves when a start would not be held,
//! and the transport and `ble::survey` await it before they time the start, so a held start never
//! reads as a radio that did not answer.
//!
//! **On tokio's clock**, so a test on a paused clock reads exact holds. The limits are named, so
//! iOS can set its own.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;
use tokio::sync::Notify;
use tokio::time::Instant;
use wartui_bridge::pipe::{Connected, Radio, RadioError, RadioTraits, Recalled, Sighting};

/// Scan starts one [`SCAN_WINDOW`] takes; the next is held.
pub(crate) const SCAN_STARTS_PER_WINDOW: usize = 4;

/// The window [`SCAN_STARTS_PER_WINDOW`] counts starts over.
pub(crate) const SCAN_WINDOW: Duration = Duration::from_secs(30);

/// A radio whose scan starts are held to the budget. Every other call goes straight through.
#[derive(Debug)]
pub(crate) struct Budgeted {
    inner: Arc<dyn Radio>,
    /// When each start in the window was made, oldest first.
    starts: Mutex<VecDeque<Instant>>,
    /// Woken on each start, so the app recounts what it shows.
    started: Notify,
}

impl Budgeted {
    /// `inner`, its scan starts held to the budget.
    pub(crate) fn new(inner: Arc<dyn Radio>) -> Self {
        Self { inner, starts: Mutex::default(), started: Notify::new() }
    }

    /// How long a start asked for at `now` would be held, or `None` when it would not be.
    pub(crate) fn held_for(&self, now: Instant) -> Option<Duration> {
        held(&self.lock(), now)
    }

    /// Resolves after the next start is made. A start made with no one waiting is kept, so the
    /// next call resolves at once.
    pub(crate) async fn started(&self) {
        self.started.notified().await;
    }

    /// Wait until a start would not be held.
    async fn slot(&self) {
        while let Some(wait) = self.held_for(Instant::now()) {
            tokio::time::sleep(wait).await;
        }
    }

    /// Record a start at `now`, unless it would be held: `false` then.
    fn take(&self, now: Instant) -> bool {
        let mut starts = self.lock();
        while starts.front().is_some_and(|&at| at + SCAN_WINDOW <= now) {
            starts.pop_front();
        }
        if held(&starts, now).is_some() {
            return false;
        }
        starts.push_back(now);
        true
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<Instant>> {
        self.starts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How long a start at `now` waits for the oldest of `starts` that keeps the window full to age
/// out, or `None` with room in the window.
pub(crate) fn held(starts: &VecDeque<Instant>, now: Instant) -> Option<Duration> {
    let live: Vec<Instant> = starts.iter().copied().filter(|&at| now < at + SCAN_WINDOW).collect();
    let over = live.len().checked_sub(SCAN_STARTS_PER_WINDOW)?;
    Some(live[over] + SCAN_WINDOW - now)
}

impl Radio for Budgeted {
    fn traits(&self) -> RadioTraits {
        self.inner.traits()
    }

    fn recall<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        self.inner.recall(key)
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        Box::pin(async move {
            loop {
                self.slot().await;
                if self.take(Instant::now()) {
                    break;
                }
            }
            self.started.notify_one();
            self.inner.scan().await
        })
    }

    fn scan_slot(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.slot())
    }

    fn stop_scan(&self) -> BoxFuture<'_, ()> {
        self.inner.stop_scan()
    }

    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
        self.inner.known()
    }

    fn connect<'a>(
        &'a self,
        peer: &'a str,
        may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>> {
        self.inner.connect(peer, may_pair)
    }

    fn abandon<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, ()> {
        self.inner.abandon(peer)
    }
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt as _;

    use super::*;

    /// A radio whose scans hear nothing, and which nothing else is asked of.
    #[derive(Debug)]
    struct Quiet;

    impl Radio for Quiet {
        fn traits(&self) -> RadioTraits {
            RadioTraits { pairs_on_connect: true, macos: false }
        }

        fn recall<'a>(
            &'a self,
            _key: &'a str,
        ) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
            Box::pin(async { Ok(None) })
        }

        fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
            Box::pin(async { Ok(futures_util::stream::empty().boxed()) })
        }

        fn stop_scan(&self) -> BoxFuture<'_, ()> {
            Box::pin(async {})
        }

        fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn connect<'a>(
            &'a self,
            _peer: &'a str,
            _may_pair: bool,
        ) -> BoxFuture<'a, Result<Connected, RadioError>> {
            Box::pin(std::future::pending())
        }

        fn abandon<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, ()> {
            Box::pin(async {})
        }
    }

    #[tokio::test(start_paused = true)]
    async fn scan_budget_holds_fifth_start_when_four_came_within_the_window() {
        let radio = Budgeted::new(Arc::new(Quiet));
        let start = Instant::now();
        for _ in 0..SCAN_STARTS_PER_WINDOW {
            drop(radio.scan().await.expect("started"));
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        // Four starts at 0, 2, 4 and 6 s: the fifth waits for the first to age out at 30 s.
        assert_eq!(radio.held_for(Instant::now()), Some(SCAN_WINDOW - Duration::from_secs(8)));
        radio.scan_slot().await;
        assert_eq!(start.elapsed(), SCAN_WINDOW);
        drop(radio.scan().await.expect("started"));
        assert_eq!(start.elapsed(), SCAN_WINDOW, "the slot is free once the first ages out");
        assert_eq!(radio.held_for(Instant::now()), Some(Duration::from_secs(2)));
    }

    #[tokio::test(start_paused = true)]
    async fn scan_budget_holds_nothing_when_starts_are_spread_out() {
        let radio = Budgeted::new(Arc::new(Quiet));
        for _ in 0..3 * SCAN_STARTS_PER_WINDOW {
            assert_eq!(radio.held_for(Instant::now()), None);
            let start = Instant::now();
            drop(radio.scan().await.expect("started"));
            assert_eq!(start.elapsed(), Duration::ZERO);
            tokio::time::sleep(SCAN_WINDOW / 4 + Duration::from_millis(1)).await;
        }
    }
}
