//! The Pager's own Bluetooth as a capture's source, in place of the nodes': `[pager] bluetooth`,
//! off by default (`docs/sources.md` § "Bluetooth").
//!
//! **Each link reads the one adapter its own way**, since what holds the adapter differs
//! ([`PagerBluetooth`]):
//!
//! - **Over USB**, Hak5's `blue5` holds it, and the source reads what `blue5` hears
//!   ([`super::blue5`]).
//! - **Over Bluetooth**, the capture has borrowed it for the link, and `blue5` hears nothing. The
//!   source listens on it beside the link, through `wartui-central`'s
//!   [`listen`](CentralRadio::listen) ([`Beside`]).
//!
//! **Neither borrows anything.** Over Bluetooth the adapter is the capture's, and the source ends
//! before it is given back.
//!
//! **What [`Beside`] says about itself** ([`SourceState`]): `Off` while the run does not want it,
//! `Waiting` while no link is up or the driver searches for the device, `Running` while the adapter
//! scans for it, and `RadioOff` once the radio on it is over. A capture waits out a lost link, so
//! the source hears nothing until the link is back.
//!
//! **A sighting's time is when its advertisement was heard**: the radio hands each over at once.
//! It is pushed from within the radio's receive loop, where the link's own packets wait behind it,
//! and [`SightingFeed::push`] never blocks.

use std::sync::Arc;

use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};
use wartui_central::{Advert, CentralRadio, ListenState};
use wartui_core::record::{SourceId, SourceKind, SourceRadio};
use wartui_core::source::{Sighting, SightingFeed, SourceInfo, SourceState};

use super::blue5::Blue5;
use super::daemon::{Api, Reporter};

/// The source's row key. The fleet is 1, and the Pager's Wi-Fi takes 2.
pub const PAGER_BLUETOOTH: SourceId = SourceId(3);

/// The source as the capture's link has it, which ends as this is dropped.
#[derive(Debug)]
pub enum PagerBluetooth {
    /// What `blue5` hears, in a USB capture or one with no device.
    Blue5(Blue5),
    /// What the borrowed adapter hears beside the link, in a Bluetooth capture.
    Beside(Beside),
}

impl PagerBluetooth {
    /// Who the source is, for its feed, hearing through `name`.
    #[must_use]
    pub fn info(name: &str) -> SourceInfo {
        SourceInfo::new(PAGER_BLUETOOTH, SourceKind::Pager, SourceRadio::Bluetooth, name, "LE")
    }

    /// The source of a USB capture, or one with no device, on the Pager's own daemon.
    #[must_use]
    pub fn over_usb() -> Self {
        Self::Blue5(Blue5::spawn(SightingFeed::new(Self::info("blue5")), Api::default()))
    }

    /// The source of a Bluetooth capture, whose link runs on `radio`. Call it inside a tokio
    /// runtime.
    #[must_use]
    pub fn over_bluetooth(radio: Arc<CentralRadio>) -> Self {
        Self::Beside(Beside::spawn(SightingFeed::new(Self::info("adapter")), move |hear| {
            let listening = radio.listen(hear);
            let state = listening.watch();
            (listening, state)
        }))
    }

    /// The source's feed, for the session.
    #[must_use]
    pub fn feed(&self) -> SightingFeed {
        match self {
            Self::Blue5(source) => source.feed(),
            Self::Beside(source) => source.feed(),
        }
    }
}

/// What the radio calls with each advertisement.
pub type Hear = Box<dyn Fn(Advert) + Send + Sync>;

/// The source listening beside the link, on a task of its own, which ends as this is dropped.
#[derive(Debug)]
pub struct Beside {
    feed: SightingFeed,
    task: JoinHandle<()>,
}

impl Beside {
    /// Run the source into `feed`. `listen` has the radio call what it is given with each
    /// advertisement until the first of what it returns is dropped, and the second says whether it
    /// hears. Call it inside a tokio runtime.
    #[must_use]
    pub fn spawn<G: Send + 'static>(
        feed: SightingFeed,
        listen: impl Fn(Hear) -> (G, watch::Receiver<ListenState>) + Send + 'static,
    ) -> Self {
        let task = tokio::spawn(run(feed.clone(), listen));
        Self { feed, task }
    }

    /// The source's feed, for the session.
    #[must_use]
    pub fn feed(&self) -> SightingFeed {
        self.feed.clone()
    }
}

impl Drop for Beside {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Listen while the run wants the source, and report its state (the module's `//!`).
async fn run<G>(feed: SightingFeed, listen: impl Fn(Hear) -> (G, watch::Receiver<ListenState>)) {
    let mut scanning = feed.scanning();
    let mut reporter = Reporter::new(feed.clone());
    let mut listening: Option<(G, watch::Receiver<ListenState>)> = None;
    loop {
        if !*scanning.borrow_and_update() {
            listening = None;
        } else if listening.is_none() {
            listening = Some(listen(hearing(feed.clone())));
        }
        let state = match &mut listening {
            None => SourceState::Off,
            Some((_, heard)) if heard.has_changed().is_err() => SourceState::RadioOff,
            Some((_, heard)) => match *heard.borrow_and_update() {
                ListenState::Waiting => SourceState::Waiting,
                ListenState::Running => SourceState::Running,
            },
        };
        reporter.report(state, Instant::now().into_std());
        let changed = async {
            match &mut listening {
                // Closed, it says so at once each time it is asked.
                Some((_, heard)) if state != SourceState::RadioOff => drop(heard.changed().await),
                _ => std::future::pending().await,
            }
        };
        tokio::select! {
            wanted = scanning.changed() => if wanted.is_err() { return },
            () = changed => {}
            () = sleep_until(reporter.due().into()) => {}
        }
    }
}

/// What pushes each advertisement into `feed` as it is heard.
fn hearing(feed: SightingFeed) -> Hear {
    Box::new(move |advert| {
        let now_ms = jiff::Timestamp::now().as_millisecond();
        let Advert { address, name, mfgr_id, rssi } = advert;
        let rssi = i16::from(rssi);
        // The feed counts one it has no room for.
        let _ = feed.push(
            Sighting::Bluetooth { heard_at_ms: now_ms, address, name, rssi, mfgr_id },
            now_ms,
        );
    })
}
