//! The update driver: every node's update run at once, over one link.
//!
//! Apart from the capture's loop because an update shares nothing with it but the clock ([`now`]).
//! It has no engine, store or snapshot. What to send is each [`OtaSession`]'s to decide, and this
//! only reads the link and the time for them. The scan is stopped first
//! ([`stop_scan`](super::stop_scan)), so nothing here expects a sighting.

use std::time::Duration;

use wartui_bridge::pace::{self, PacedSender};
use wartui_bridge::{LinkEvent, LinkHandle};
use wartui_proto::bus::{DownMsg, UpType, UpdateStatus};
use wartui_proto::link::{BridgeToHost, HostToBridge, Undelivered};
use wartui_proto::mac;
use wartui_proto::radio_link::update::{self, Op, Sender, Stage};

use super::now;
use crate::ota::{Failure, OtaEvent, OtaImage, OtaSession, Outcome, Progress};

/// How often [`drive_fleet`] ticks its sessions: well inside their 500 ms status timeout.
pub const OTA_TICK: Duration = Duration::from_millis(50);

/// What [`drive_fleet`] reports as it goes, for showing.
#[derive(Debug, Clone, Copy)]
pub enum FleetReport<'a> {
    /// The P4 checked the image uploaded into its cache, this long after the drive started.
    Cached(Duration),
    /// Session `index` stands at `progress`.
    Session(usize, &'a Progress),
}

/// Why [`drive_fleet`] ended a fleet before its sessions did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetError {
    /// The P4 refused or lost the upload into its cache.
    Upload(update::Failure),
    /// The P4 answered a chunk `NoImage` after checking the image: it lost the image since.
    CacheLost,
}

/// Run every node's update at once to its end, or until `stop` resolves, which cancels them all.
/// Returns each session's outcome, in the order given.
///
/// `image`, when given, is uploaded into the P4's node image cache beside the sessions' `begin`s,
/// and the sessions are told once the P4 has checked it ([`OtaEvent::Cached`]); none sends a
/// chunk before. Without one, nothing is uploaded and no session is told, so pass it whenever a
/// session streams. The upload is paced to the link (`wartui_bridge::pace`), and polled again as
/// soon as the link has written its last op; the sessions' records go out as they are due. An
/// upload the P4 refuses or loses cancels every session, which sends each its
/// abort, and is the error. So is the first chunk answered `NoImage` once the image is checked
/// ([`Failure::CacheLost`]), since every session's next chunk meets the same answer. The sessions
/// keep their outcomes then. A `Begin` for the image the cache already holds is answered
/// `Verified` at once, and the upload ends there. An upload left unverified, by `stop`, by its
/// failure or by every session ending first, is ended with an `Abort` once the sessions have ended
/// (`pace::abort`), since the P4 holds its cache session open and its SD log paused until then.
/// One the link stopped writing is not: the `Abort` would wait behind the same stall. A verified
/// image is never aborted: the nodes are fed from it.
///
/// Every event goes to every session still running, and each reads only its own: its node's
/// records, and the delivery answers to its own ids, which no two sessions share
/// ([`crate::ota::Ids`]). A session that fails leaves the rest running. A cancel still sends each
/// session's abort. `report` is called for every session after every event, and once when the
/// cache holds the image, for showing.
///
/// Every record sent, every delivery answer, every status from a node, every phase change and the
/// upload's end are logged at debug level with structured fields, so a bench log of an update
/// can be read back by a script.
///
/// # Errors
/// Why the P4 refused or lost the upload, or lost the image after checking it.
pub async fn drive_fleet(
    link: &mut LinkHandle,
    sessions: &mut [OtaSession],
    image: Option<&OtaImage>,
    stop: impl std::future::Future<Output = ()>,
    mut report: impl FnMut(FleetReport<'_>),
) -> Result<Vec<Outcome>, FleetError> {
    tokio::pin!(stop);
    let started = tokio::time::Instant::now();
    let mut cache =
        image.map(|image| PacedSender::new(Sender::new(&image.bytes, image.sha256, &image.sha256)));
    let mut written = link.written();
    let mut failed = None;
    let mut ticker = tokio::time::interval(OTA_TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut phases: Vec<_> = sessions.iter().map(|session| session.progress().phase).collect();
    for (session, phase) in sessions.iter().zip(&phases) {
        tracing::debug!(node = %mac::full(&session.node()), phase = ?phase, "ota phase");
    }
    let mut stopped = false;
    // The upload's session, once one is dropped before the P4 verified it: the P4 holds it open,
    // and its SD log waits, until an `Abort` ends it.
    let mut abandoned = None;
    while sessions.iter().any(|session| session.outcome().is_none()) {
        let mut sends = Vec::new();
        tokio::select! {
            () = &mut stop, if !stopped => {
                stopped = true;
                if let Some(sender) = cache.take() {
                    abandoned = abandon(&sender);
                }
                let now = now();
                for session in sessions.iter_mut() {
                    sends.extend(session.cancel(now));
                }
            }
            _ = ticker.tick() => feed(sessions, OtaEvent::Tick, &mut sends),
            // The link wrote what the upload queued, so its next ops may go.
            () = written.changed(), if cache.as_ref().is_some_and(PacedSender::is_waiting) => {}
            event = link.recv() => match event {
                Some(LinkEvent::Message(BridgeToHost::Delivered { id })) => {
                    tracing::debug!(id, status = "delivered", "ota send result");
                    feed(sessions, OtaEvent::Delivery { id, delivered: true }, &mut sends);
                }
                Some(LinkEvent::Message(BridgeToHost::Undelivered { id, reason })) => {
                    tracing::debug!(id, status = ?reason, "ota send result");
                    let event = match reason {
                        Undelivered::NoImage => OtaEvent::NoImage { id },
                        _ => OtaEvent::Delivery { id, delivered: false },
                    };
                    feed(sessions, event, &mut sends);
                }
                Some(LinkEvent::Message(BridgeToHost::FromNode { slot, kind, body, .. })) => {
                    if kind == UpType::UpdateStatus.as_u8()
                        && tracing::enabled!(tracing::Level::DEBUG)
                        && let Ok(status) = UpdateStatus::decode(&body)
                    {
                        tracing::debug!(
                            %slot,
                            session = status.session,
                            state = ?status.state,
                            next_offset = status.next_offset,
                            "ota status"
                        );
                    }
                    feed(sessions, OtaEvent::FromNode { slot, kind, body: &body }, &mut sends);
                }
                Some(LinkEvent::Message(BridgeToHost::CacheImage(bytes))) => {
                    if let Some(sender) = &mut cache
                        && let Some(Op::Status(status)) = Op::decode(&bytes)
                    {
                        sender.on_status(&status);
                    }
                }
                Some(_) => {}
                None => {
                    let closed = Outcome::Failed(Failure::LinkClosed);
                    return Ok(sessions
                        .iter()
                        .map(|session| session.outcome().cloned().unwrap_or_else(|| closed.clone()))
                        .collect());
                }
            },
        }
        // Never polled once verified: it would go on to `Install`, which the cache refuses.
        if let Some(sender) = &cache {
            if sender.is_verified() {
                cache = None;
                let elapsed = started.elapsed();
                tracing::debug!(elapsed_ms = elapsed.as_millis(), "ota cache verified");
                report(FleetReport::Cached(elapsed));
                feed(sessions, OtaEvent::Cached, &mut sends);
            } else if let Stage::Failed(failure) = sender.stage() {
                abandoned = abandon(sender);
                cache = None;
                tracing::debug!(failure = ?failure, "ota cache failed");
                failed = Some(FleetError::Upload(failure));
                let now = now();
                for session in sessions.iter_mut() {
                    sends.extend(session.cancel(now));
                }
            }
        }
        let lost = Outcome::Failed(Failure::CacheLost);
        if failed.is_none() && sessions.iter().any(|session| session.outcome() == Some(&lost)) {
            tracing::debug!("ota cache lost");
            failed = Some(FleetError::CacheLost);
            let now = now();
            for session in sessions.iter_mut() {
                sends.extend(session.cancel(now));
            }
        }
        for cmd in sends {
            log_send(&cmd);
            if let Err(e) = link.send_urgent(cmd) {
                // The session's own timeouts resend it.
                tracing::warn!("dropping an update record: {e}");
            }
        }
        // Polled after every event, so the next op goes as soon as a status allows it.
        if let Some(sender) = &mut cache {
            let now = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            if let Err(e) = sender.pump(link, now, HostToBridge::CacheImage) {
                // The upload's silence resends it.
                tracing::warn!("dropping an update record: {e}");
            }
        }
        for (i, (session, phase)) in sessions.iter().zip(&mut phases).enumerate() {
            let now_progress = session.progress();
            if now_progress.phase != *phase {
                *phase = now_progress.phase;
                tracing::debug!(
                    node = %mac::full(&session.node()),
                    phase = ?phase,
                    acked = now_progress.acked,
                    "ota phase"
                );
                if let Some(outcome) = session.outcome() {
                    let node = session.node();
                    tracing::debug!(node = %mac::full(&node), outcome = ?outcome, "ota outcome");
                }
            }
            report(FleetReport::Session(i, &now_progress));
        }
    }
    // Every session ended before the P4 verified the upload.
    if let Some(sender) = cache.take() {
        abandoned = abandon(&sender);
    }
    if let Some(session) = abandoned {
        let ended = pace::abort(link, session, HostToBridge::CacheImage, cache_status).await;
        tracing::debug!(session, ended, "ota cache aborted");
    }
    if let Some(failure) = failed {
        return Err(failure);
    }
    Ok(sessions.iter().filter_map(|session| session.outcome().cloned()).collect())
}

/// The session to end with an `Abort` for an upload given up on before the P4 verified it, or
/// `None` when the link stopped writing it ([`PacedSender::is_stalled`]), as the `Abort` would
/// wait behind the same stall.
fn abandon(sender: &PacedSender<'_>) -> Option<u8> {
    (!sender.is_stalled()).then(|| sender.session())
}

/// The status a [`BridgeToHost::CacheImage`] carries.
fn cache_status(message: &BridgeToHost) -> Option<UpdateStatus> {
    match message {
        BridgeToHost::CacheImage(bytes) => pace::status_in(bytes),
        _ => None,
    }
}

/// Hand `event` to every session still running, gathering what they send.
fn feed(sessions: &mut [OtaSession], event: OtaEvent<'_>, sends: &mut Vec<HostToBridge>) {
    let now = now();
    for session in sessions.iter_mut().filter(|session| session.outcome().is_none()) {
        sends.extend(session.handle(now, event));
    }
}

/// Log one update record at debug level.
fn log_send(cmd: &HostToBridge) {
    if !tracing::enabled!(tracing::Level::DEBUG) {
        return;
    }
    match cmd {
        HostToBridge::ToNode { slot, id, kind, body } => {
            let kind = match DownMsg::decode(*kind, body) {
                Ok(DownMsg::UpdateBegin(_)) => "begin",
                Ok(DownMsg::UpdateCommit(_)) => "commit",
                Ok(DownMsg::UpdateAbort(_)) => "abort",
                Ok(DownMsg::UpdateConfirm(_)) => "confirm",
                _ => "other",
            };
            tracing::debug!(%slot, id, kind, len = body.len(), "ota send");
        }
        HostToBridge::ToNodeChunk { slot, id, offset, len, .. } => {
            tracing::debug!(%slot, id, kind = "chunk", offset, len, "ota send");
        }
        _ => {}
    }
}
