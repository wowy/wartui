//! A pairing under way: `wartui_app::ops::pair` over the Pager's radio, polled by the loop.
//!
//! The flow's future is not `Send`, and the loop runs on one thread, so it is held boxed here and
//! polled beside the buttons. Dropping a [`Pairing`] gives the flow up, and its link with it; the
//! adapter it ran on is the loop's to give back.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::mpsc;
use wartui_app::ops::{self, PairFailure, PairStep, Paired};
use wartui_bridge::ble::Advertiser;
use wartui_bridge::pairer::Pairer;
use wartui_bridge::pipe::Radio;
use wartui_bridge::spec::BridgeSpec;

/// What a pairing has to say.
#[derive(Debug)]
pub enum News {
    /// It began this step.
    Step(PairStep),
    /// It ended.
    Ended(Result<Paired, PairFailure>),
}

/// Which device to pair with.
///
/// Forgetting a pairing takes a device by name, so a retry after one device did not answer never
/// forgets the pairing of another that is near.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    /// The one that is near, or `preferred` when several are.
    Near {
        /// The device last used.
        preferred: Option<BridgeSpec>,
    },
    /// This one and no other, forgetting this Pager's pairing with it first.
    Again(Advertiser),
}

/// The pairing flow's future.
type Flow = Pin<Box<dyn Future<Output = Result<Paired, PairFailure>>>>;

/// A pairing under way.
pub struct Pairing {
    /// `None` once it has ended.
    flow: Option<Flow>,
    steps: mpsc::UnboundedReceiver<PairStep>,
    ended: Option<Result<Paired, PairFailure>>,
}

impl Pairing {
    /// Pair with the device `wanted`, over `radio`.
    #[must_use]
    pub fn start<R: Radio + Pairer + 'static>(radio: Arc<R>, wanted: Wanted) -> Self {
        let (says, steps) = mpsc::unbounded_channel();
        let flow = async move {
            let radios = || Arc::clone(&radio) as Arc<dyn Radio>;
            let step = &mut |step| {
                let _ = says.send(step);
            };
            let (spec, preferred) = match wanted {
                Wanted::Near { preferred } => (None, preferred),
                Wanted::Again(found) => (Some(BridgeSpec::Tail(found.octets.to_vec())), None),
            };
            let fresh = spec.is_some();
            ops::pair(&*radio, &radios, spec.as_ref(), preferred.as_ref(), fresh, step).await
        };
        Self { flow: Some(Box::pin(flow)), steps, ended: None }
    }

    /// The next thing it has to say, every step ahead of its end, or never once it has said that.
    /// Safe to drop mid-wait.
    pub async fn news(&mut self) -> News {
        if let Some(flow) = &mut self.flow {
            tokio::select! {
                biased;
                Some(step) = self.steps.recv() => return News::Step(step),
                ended = flow => {
                    self.flow = None;
                    self.ended = Some(ended);
                }
            }
        }
        // The steps it reported in its last poll.
        if let Ok(step) = self.steps.try_recv() {
            return News::Step(step);
        }
        match self.ended.take() {
            Some(ended) => News::Ended(ended),
            None => std::future::pending().await,
        }
    }
}
