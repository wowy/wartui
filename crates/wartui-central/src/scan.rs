//! The controller's one scan, whoever it is for: the driver's search for a device, or a
//! [`Listening`](crate::Listening) while a link is up.
//!
//! **A start or a stop is never dropped halfway.** What answers the handle while a link is up is
//! dropped as the link ends, which may be in the middle of a scan's start. TrouBLE's futures ask
//! the controller to stop when they are dropped, and nothing waits for that: the next connect could
//! reach a controller that still scans, which refuses it. So each is kept here, in what outlives
//! the caller, and the next call sees it through. Each method may be dropped and called again.
//!
//! **The controller scans for one at a time**, so whatever starts a scan stops the one before it.

use std::future::Future;
use std::pin::Pin;

use embassy_time::Duration as Ticks;
use tokio::sync::mpsc;
use tokio::time::timeout;
use trouble_host::connection::ScanConfig;
use trouble_host::prelude::Scanner;
use trouble_host::scan::ScanSession;
use wartui_bridge::pipe::{RadioError, Sighting};

use crate::actor::{Host, SCAN_WITHIN, Transport};
use crate::error;

type Session<'a> = ScanSession<'a, false>;
type Work<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Who a scan is for.
pub(crate) enum For {
    /// The link driver, which lets go of the stream by dropping it.
    Driver(mpsc::Sender<Sighting>),
    /// A [`Listening`](crate::Listening).
    Listener,
}

enum Phase<'a> {
    Starting(Work<'a, Result<Session<'a>, RadioError>>),
    Running(Session<'a>),
    Stopping(Work<'a, ()>),
}

/// The scan under way, if there is one.
pub(crate) struct Scan<'a, 'r, T: Transport> {
    stack: &'a Host<'r, T>,
    under_way: Option<(For, Phase<'a>)>,
}

impl<'a, 'r, T: Transport> Scan<'a, 'r, T> {
    pub fn new(stack: &'a Host<'r, T>) -> Self {
        Self { stack, under_way: None }
    }

    /// Who the scan under way is for, starting and stopping included.
    pub fn is_for(&self) -> Option<&For> {
        self.under_way.as_ref().map(|(whose, _)| whose)
    }

    /// Whether a stop is halfway, its caller dropped.
    pub const fn is_stopping(&self) -> bool {
        matches!(self.under_way, Some((_, Phase::Stopping(_))))
    }

    /// Start a scan for `whose`, `window` long each `interval`, once there is none. It is passive,
    /// takes legacy advertisements, and leaves each repeat in, so a stronger one is heard too.
    ///
    /// # Errors
    /// The controller refused, or did not answer in [`SCAN_WITHIN`].
    pub async fn start(
        &mut self,
        whose: For,
        interval: Ticks,
        window: Ticks,
    ) -> Result<(), RadioError> {
        self.stop().await;
        let stack = self.stack;
        let starting = async move {
            // `filter_duplicates` is off by default, and `active` is on.
            let config = ScanConfig { active: false, interval, window, ..ScanConfig::default() };
            let mut central = stack.central();
            let mut scanner = Scanner::new(&mut central);
            match timeout(SCAN_WITHIN, scanner.scan(&config)).await {
                Ok(started) => started.map_err(|error| error::radio(&error)),
                Err(_) => Err(error::other("the Bluetooth adapter did not answer")),
            }
        };
        self.under_way = Some((whose, Phase::Starting(Box::pin(starting))));
        self.started().await
    }

    /// See a start through.
    ///
    /// # Errors
    /// As [`Self::start`], and none is under way after.
    pub async fn started(&mut self) -> Result<(), RadioError> {
        if let Some((_, phase)) = &mut self.under_way
            && let Phase::Starting(starting) = phase
        {
            match starting.await {
                Ok(session) => *phase = Phase::Running(session),
                Err(error) => {
                    self.under_way = None;
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Stop the scan under way and wait until the controller has: it refuses a connect while it
    /// scans. It takes [`SCAN_WITHIN`] at most, with a start to see through first.
    pub async fn stop(&mut self) {
        if self.under_way.is_none() {
            return;
        }
        if timeout(SCAN_WITHIN, self.stopped()).await.is_err() {
            tracing::warn!("the Bluetooth adapter did not stop its scan in time");
            // Dropped, it still asks for the stop.
            self.under_way = None;
        }
    }

    async fn stopped(&mut self) {
        // One that fails to start is stopped.
        let _ = self.started().await;
        if let Some((whose, phase)) = self.under_way.take() {
            let phase = match phase {
                Phase::Running(session) => Phase::Stopping(Box::pin(session.stop())),
                phase => phase,
            };
            let (_, phase) = self.under_way.insert((whose, phase));
            if let Phase::Stopping(stopping) = phase {
                stopping.await;
            }
        }
        self.under_way = None;
    }
}
