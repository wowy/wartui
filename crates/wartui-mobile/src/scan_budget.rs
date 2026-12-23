//! The phone's budget of scan starts: a `Radio` that holds a start the phone would refuse.
//!
//! **Android allows five scan starts per 30 s**, and refuses the next with no error the app can
//! read: the scan hears nothing. One `Connect` is many starts, since the transport retries without
//! end and every try after a failed direct connection scans. So the app core wraps the radio it
//! hands the transport and the survey in [`Budgeted`], which counts every `scan()` and holds a
//! start past [`SCAN_STARTS_PER_WINDOW`] in [`SCAN_WINDOW`] until the oldest ages out, whoever
//! asked. The limit keeps one start in hand below Android's.
//!
//! **A scan that wants location costs no start.** The radio refuses it before it asks Android for
//! one (`RadioErrorKind::wants_location`), so its start is given back. Charged, a few refused
//! tries would fill the window and hold the operator's own scan just after they allow location.
//! Any other failure counts, since Android may have counted it.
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
    /// Woken on each start, and on each given back, so the app recounts what it shows.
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

    /// Resolves after the next start is made or given back. One with no one waiting is kept, so
    /// the next call resolves at once.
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

    /// Take back the start made at `at`, which came to nothing. Starts made at one instant count
    /// alike, so any of them stands for it.
    fn give_back(&self, at: Instant) {
        let mut starts = self.lock();
        if let Some(index) = starts.iter().position(|&start| start == at) {
            starts.remove(index);
        }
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
            let at = loop {
                self.slot().await;
                let now = Instant::now();
                if self.take(now) {
                    break now;
                }
            };
            self.started.notify_one();
            let scanned = self.inner.scan().await;
            if scanned.as_ref().is_err_and(|error| error.kind.wants_location()) {
                self.give_back(at);
                self.started.notify_one();
            }
            scanned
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
    use wartui_bridge::pipe::RadioErrorKind;

    use super::*;

    /// A radio whose scans hear nothing, and which nothing else is asked of.
    #[derive(Debug, Default)]
    struct Quiet {
        /// How the next scans fail, each after how long. With none left, a scan starts at once.
        failures: Mutex<VecDeque<(Duration, RadioErrorKind)>>,
    }

    /// The budget over a radio whose next scans fail as `failures`.
    fn failing(failures: impl IntoIterator<Item = (Duration, RadioErrorKind)>) -> Budgeted {
        Budgeted::new(Arc::new(Quiet { failures: Mutex::new(failures.into_iter().collect()) }))
    }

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
            Box::pin(async {
                let failure = self.failures.lock().expect("not poisoned").pop_front();
                if let Some((after, kind)) = failure {
                    tokio::time::sleep(after).await;
                    return Err(RadioError::new(kind, "no scan"));
                }
                Ok(futures_util::stream::empty().boxed())
            })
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
        let radio = Budgeted::new(Arc::new(Quiet::default()));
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
        let radio = Budgeted::new(Arc::new(Quiet::default()));
        for _ in 0..3 * SCAN_STARTS_PER_WINDOW {
            assert_eq!(radio.held_for(Instant::now()), None);
            let start = Instant::now();
            drop(radio.scan().await.expect("started"));
            assert_eq!(start.elapsed(), Duration::ZERO);
            tokio::time::sleep(SCAN_WINDOW / 4 + Duration::from_millis(1)).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn scan_budget_charges_no_start_when_scan_wants_location() {
        for kind in [RadioErrorKind::LocationRefused, RadioErrorKind::LocationOff] {
            let refused = 2 * SCAN_STARTS_PER_WINDOW;
            let radio = failing(vec![(Duration::ZERO, kind); refused]);
            let start = Instant::now();
            for _ in 0..refused {
                assert!(radio.scan().await.is_err(), "{kind:?}");
            }
            assert_eq!(start.elapsed(), Duration::ZERO, "none was held, {kind:?}");
            assert_eq!(radio.held_for(Instant::now()), None, "{kind:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn scan_budget_charges_start_when_scan_fails_otherwise() {
        for kind in
            [RadioErrorKind::Other, RadioErrorKind::Unauthorized, RadioErrorKind::PoweredOff]
        {
            let radio = failing([(Duration::ZERO, kind); SCAN_STARTS_PER_WINDOW]);
            for _ in 0..SCAN_STARTS_PER_WINDOW {
                assert!(radio.scan().await.is_err(), "{kind:?}");
            }
            assert_eq!(radio.held_for(Instant::now()), Some(SCAN_WINDOW), "{kind:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn scan_budget_gives_back_its_own_start_when_another_came_meanwhile() {
        let secs = Duration::from_secs;
        let radio = failing([
            (Duration::ZERO, RadioErrorKind::Other),
            (secs(2), RadioErrorKind::LocationOff),
        ]);
        // Starts at 0, 1 and 2 s. The one at 1 s is refused at 3 s and given back.
        assert!(radio.scan().await.is_err());
        tokio::time::sleep(secs(1)).await;
        let later = async {
            tokio::time::sleep(secs(1)).await;
            radio.scan().await.is_ok()
        };
        let (refused, later) = tokio::join!(radio.scan(), later);
        assert!(refused.is_err() && later);

        let live: Vec<Duration> = radio.lock().iter().map(Instant::elapsed).collect();
        assert_eq!(live, [secs(3), secs(1)], "the starts at 0 and 2 s stay");
    }

    #[tokio::test(start_paused = true)]
    async fn scan_budget_wakes_the_app_when_a_start_is_given_back() {
        // The start fills the window, so the app shows a countdown until it is given back.
        let took = Duration::from_secs(2);
        let radio = failing([(took, RadioErrorKind::LocationRefused)]);
        let now = Instant::now();
        for _ in 1..SCAN_STARTS_PER_WINDOW {
            assert!(radio.take(now));
        }
        let shown = async {
            radio.started().await;
            assert_eq!(radio.held_for(Instant::now()), Some(SCAN_WINDOW), "made");
            radio.started().await;
            assert_eq!((now.elapsed(), radio.held_for(Instant::now())), (took, None), "given back");
        };
        let woken = tokio::time::timeout(SCAN_WINDOW, shown);
        let (scanned, woken) = tokio::join!(radio.scan(), woken);
        assert!(scanned.is_err());
        woken.expect("woken on the start given back");
    }
}
