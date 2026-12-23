//! Pairing this host with a bridge over Bluetooth, and proving that the bridge kept it.
//!
//! The flow finds the bridge by a scan, pairs through a [`Pairer`], and connects once to ask the
//! bridge what it holds. It reports each [`PairStep`] as it comes and ends in [`Paired`] or a
//! [`PairFailure`], and the front end words them all.
//!
//! **A pairing is proved, never assumed.** Outside its window the bridge accepts the pairing and
//! then drops the host as unbonded, so a pairing the stack reports done can be one the bridge did
//! not keep. The flow connects once over the transport and asks the bridge whether this host is
//! encrypted and bonded. A pairing already held is checked the same way first: a bond the bridge
//! refuses is stale, and is removed and paired afresh, since neither stack pairs again on its own.
//! A pairing the bridge did not keep is removed too, so this host holds no one-sided bond.
//!
//! **One bridge throughout.** After a removal the scan looks for the bridge whose pairing was
//! removed and no other, even when none was named, so a second bridge in range keeps its pairing.
//!
//! **`fresh` is the escape for a bond only this host kept.** A bridge whose bonds were cleared
//! drops a host that still holds one, and that drop is weak evidence, so the flow never removes
//! the pairing on it. `fresh` removes this host's pairing first, on the operator's word, then
//! pairs as usual.
//!
//! **Only the bridge's own word removes a pairing**: [`DisconnectCause::NotBonded`],
//! [`DisconnectCause::StaleBond`], a status saying this host is not bonded, or a pairing it
//! rejected. A link that only dropped before serving this host, at the time the bridge drops an
//! unbonded one, is no proof: a bonded host waiting behind a USB host and then cut off by a P4
//! reset or range drops the same way, and removing its bond would strand it. Then the flow
//! removes nothing and ends [`PairFailure::Unserved`].
//!
//! **Dropping the flow leaves no link running.** The proof's link is a transport whose handle the
//! flow holds, and one whose handle is gone unsubscribes, disconnects and ends on its own
//! (`wartui_bridge::ble`, § "Closing"). A pairing under way is the [`Pairer`]'s to see through.

use std::sync::Arc;
use std::time::Duration;

use wartui_bridge::ble::{Advertiser, BleTransport, find_advertiser};
use wartui_bridge::pairer::{Pairer, PairerError, Pairing};
use wartui_bridge::pipe::Radio;
use wartui_bridge::spec::BridgeSpec;
use wartui_bridge::{DisconnectCause, LinkEvent, LinkHandle, TransportError};
use wartui_proto::link::BluetoothStatus;

use super::{LinkError, REPLY_TIMEOUT, status};

/// How long the proof waits for the bridge to serve this host: a connect, and the
/// [`HOST_SILENCE_SECS`] a USB host that just opened the window holds the bridge for, with room.
///
/// [`HOST_SILENCE_SECS`]: wartui_proto::link::HOST_SILENCE_SECS
const PROVE_WITHIN: Duration = Duration::from_secs(40);

/// How many times the flow asks the stack to pair while it does not reach the bridge.
const PAIR_TRIES: u32 = 2;

/// How long the flow waits before its second try. The bridge restarts its advertising when its
/// bonds or its pairing window change, and a connect the stack sends then is lost.
const SECOND_TRY_AFTER: Duration = Duration::from_secs(1);

/// What the flow does, reported as it begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairStep {
    /// Removing this host's pairing with the bridge first, as `fresh` asks.
    Removing(Advertiser),
    /// `fresh` was asked, and this host holds no pairing with the bridge to remove.
    NoneHeld(Advertiser),
    /// This host holds a pairing with the bridge already: checking that the bridge keeps it.
    Checking(Advertiser),
    /// Waiting for the bridge to serve this host, for the proof. A bridge that just left a USB
    /// host waits that host's silence out first.
    Waiting,
    /// A fault the bridge reported during the proof, which goes on.
    Fault(String),
    /// The bridge holds no bond for the pairing checked: removing it, then pairing again.
    Forgotten,
    /// Pairing with the bridge.
    Pairing(Advertiser),
    /// The stack did not reach the bridge: trying once more.
    NotReached(Advertiser),
}

/// A pairing the bridge keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    /// The bridge.
    pub found: Advertiser,
    /// Its Bluetooth host link, as it answered this host over the pairing.
    pub status: BluetoothStatus,
    /// Whether this host held the pairing already, so none was made.
    pub already: bool,
}

/// Why the flow ended with no pairing proved.
#[derive(Debug)]
pub enum PairFailure {
    /// The scan gave no bridge: none was heard, several were and none was named, or the radio
    /// failed.
    NotFound(TransportError),
    /// The stack does not list the bridge, which a scan just heard.
    NotListed(Advertiser),
    /// The stack did not answer. Its words say what to check.
    Unavailable(String),
    /// The stack did not say whether a pairing is held, or did not remove one, for this reason.
    Stack(String),
    /// The pairing did not finish, for this reason in the stack's words. The bridge did not refuse
    /// it, so the next try may well succeed.
    CouldNotPair { found: Advertiser, why: String },
    /// The bridge did not keep the pairing, and this host's side is removed.
    NotKept { found: Advertiser, refusal: Refusal },
    /// The bridge did not serve this host in time, and nothing was removed. `dropped` says whether
    /// a link dropped as the bridge drops an unbonded host, which proves nothing.
    Unserved { found: Advertiser, dropped: bool },
    /// The proof itself failed, and nothing was removed. `held` says whether it was checking a
    /// pairing this host held already, rather than the one it just made.
    Unproved { found: Advertiser, held: bool, error: LinkError },
}

/// How the bridge did not keep a pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It rejected the pairing, in the stack's words.
    Rejected(String),
    /// The pairing finished, and the bridge refused this host as unbonded in the proof.
    Unbonded,
}

/// Find the bridge `spec` names, preferring one `preferred` names, pair this host with it through
/// `pairer` unless a pairing it keeps is already there, and prove the bond. `radio` gives the
/// radio each scan and each proof runs on. `step` hears what the flow does as it goes.
///
/// # Errors
/// [`PairFailure`] says what ended it.
pub async fn pair(
    pairer: &dyn Pairer,
    radio: &dyn Fn() -> Arc<dyn Radio>,
    spec: Option<&BridgeSpec>,
    preferred: Option<&BridgeSpec>,
    fresh: bool,
    step: &mut dyn FnMut(PairStep),
) -> Result<Paired, PairFailure> {
    let (mut found, held) = find_listed(pairer, radio, spec, preferred).await?;
    match first_step(held, fresh) {
        First::Remove => {
            step(PairStep::Removing(found.clone()));
            found = remove_and_find(pairer, radio, &found).await?;
        }
        First::Pair if fresh => step(PairStep::NoneHeld(found.clone())),
        First::Pair => {}
        First::Check => {
            step(PairStep::Checking(found.clone()));
            match prove(&found, radio(), step).await {
                Ok(Proof::Bonded(status)) => return Ok(Paired { found, status, already: true }),
                Ok(Proof::NotBonded) => {
                    step(PairStep::Forgotten);
                    found = remove_and_find(pairer, radio, &found).await?;
                }
                Ok(Proof::Unserved { dropped }) => {
                    return Err(PairFailure::Unserved { found, dropped });
                }
                Err(error) => return Err(PairFailure::Unproved { found, held: true, error }),
            }
        }
    }
    step(PairStep::Pairing(found.clone()));
    match try_pairing(pairer, &found, step).await {
        Ok(()) => {}
        Err(PairerError::Rejected(why)) => {
            remove_quietly(pairer, &found).await;
            return Err(PairFailure::NotKept { found, refusal: Refusal::Rejected(why) });
        }
        Err(PairerError::Failed(why) | PairerError::NotReached(why)) => {
            return Err(PairFailure::CouldNotPair { found, why });
        }
        Err(PairerError::Unavailable(why)) => return Err(PairFailure::Unavailable(why)),
    }
    match prove(&found, radio(), step).await {
        Ok(Proof::Bonded(status)) => Ok(Paired { found, status, already: false }),
        Ok(Proof::NotBonded) => {
            remove_quietly(pairer, &found).await;
            Err(PairFailure::NotKept { found, refusal: Refusal::Unbonded })
        }
        Ok(Proof::Unserved { dropped }) => Err(PairFailure::Unserved { found, dropped }),
        Err(error) => Err(PairFailure::Unproved { found, held: false, error }),
    }
}

/// What the flow does first with a bridge this host is `paired` with or not, given `fresh`.
#[derive(Debug, PartialEq, Eq)]
enum First {
    /// Check that the bridge keeps the pairing, and pair again only if it refuses it.
    Check,
    /// Remove the pairing, on `fresh`, and pair again.
    Remove,
    /// Pair: there is no pairing to check or remove.
    Pair,
}

fn first_step(paired: bool, fresh: bool) -> First {
    match (paired, fresh) {
        (true, false) => First::Check,
        (true, true) => First::Remove,
        (false, _) => First::Pair,
    }
}

/// Scan for the bridge `spec` names, preferring one `preferred` names, and whether this host holds
/// a pairing with what the scan heard.
async fn find_listed(
    pairer: &dyn Pairer,
    radio: &dyn Fn() -> Arc<dyn Radio>,
    spec: Option<&BridgeSpec>,
    preferred: Option<&BridgeSpec>,
) -> Result<(Advertiser, bool), PairFailure> {
    let radio = radio();
    let found = find_advertiser(&*radio, spec, preferred).await.map_err(PairFailure::NotFound)?;
    match pairer.pairing(&found.address).await.map_err(stack)? {
        Pairing::Held => Ok((found, true)),
        Pairing::NotHeld => Ok((found, false)),
        Pairing::Unlisted => Err(PairFailure::NotListed(found)),
    }
}

/// Remove this host's pairing with the bridge `found`, then find that bridge again, and no other:
/// another in range may hold a pairing of its own, which is not this flow's to touch.
async fn remove_and_find(
    pairer: &dyn Pairer,
    radio: &dyn Fn() -> Arc<dyn Radio>,
    found: &Advertiser,
) -> Result<Advertiser, PairFailure> {
    pairer.remove(&found.address).await.map_err(stack)?;
    let (again, held) = find_listed(pairer, radio, Some(&named(found)), None).await?;
    if held {
        // The stack would make no new pairing over it.
        let label = again.label();
        let why = format!("the pairing with {label} is still held after it was removed");
        return Err(PairFailure::Stack(why));
    }
    Ok(again)
}

/// The bridge `found`, by the octets it advertises.
fn named(found: &Advertiser) -> BridgeSpec {
    BridgeSpec::Tail(found.octets.to_vec())
}

/// Remove a pairing the bridge did not keep, so this host holds no one-sided bond.
async fn remove_quietly(pairer: &dyn Pairer, found: &Advertiser) {
    if let Err(error) = pairer.remove(&found.address).await {
        tracing::warn!(%error, "could not remove the unkept pairing");
    }
}

/// What ends the flow when the stack fails a call other than the pairing.
fn stack(error: PairerError) -> PairFailure {
    match error {
        PairerError::Unavailable(why) => PairFailure::Unavailable(why),
        PairerError::Rejected(why) | PairerError::NotReached(why) | PairerError::Failed(why) => {
            PairFailure::Stack(why)
        }
    }
}

/// Pair with the bridge `found`, and once more [`SECOND_TRY_AFTER`] later when the stack does not
/// reach it. Any other outcome, and the second try's, is returned as it is.
async fn try_pairing(
    pairer: &dyn Pairer,
    found: &Advertiser,
    step: &mut dyn FnMut(PairStep),
) -> Result<(), PairerError> {
    let mut tries = 1;
    loop {
        match pairer.pair(&found.address).await {
            Err(PairerError::NotReached(why)) if tries < PAIR_TRIES => {
                // The step carries no words of the stack's, so this is their one record.
                tracing::warn!(%why, "the stack did not reach the device; trying once more");
                step(PairStep::NotReached(found.clone()));
                tokio::time::sleep(SECOND_TRY_AFTER).await;
                tries += 1;
            }
            outcome => return outcome,
        }
    }
}

/// What the bridge said of this host once connected.
enum Proof {
    /// Encrypted and bonded, beside these bonds.
    Bonded(BluetoothStatus),
    /// Refused as holding no bond, in the bridge's own words.
    NotBonded,
    /// Not served within [`PROVE_WITHIN`], and whether a link dropped as the bridge drops an
    /// unbonded host, which proves nothing.
    Unserved { dropped: bool },
}

/// Connect to the bridge `found` names, and ask whether this host is encrypted and bonded.
///
/// Named by its advertised octets, so a retry that scans reaches that bridge and no other.
async fn prove(
    found: &Advertiser,
    radio: Arc<dyn Radio>,
    step: &mut dyn FnMut(PairStep),
) -> Result<Proof, LinkError> {
    // It refuses only a bridge named by a port, which no scan gives.
    let started = BleTransport::with_spec(radio, named(found)).start();
    let mut link = started.map_err(|error| LinkError::Down(error.to_string()))?;
    step(PairStep::Waiting);
    let mut dropped = false;
    let proof = match tokio::time::timeout(PROVE_WITHIN, served(&mut link, &mut dropped)).await {
        Err(_) => Ok(Proof::Unserved { dropped }),
        Ok(Err(error)) => Err(error),
        Ok(Ok(false)) => Ok(Proof::NotBonded),
        Ok(Ok(true)) => bonded(&mut link, step).await,
    };
    link.close().await;
    proof
}

/// Wait for the bridge's `Ready`: `true`, or `false` when it refuses this host as unbonded.
/// Other failures are retried by the transport, and a drop that only may mean no bond sets
/// `dropped`.
async fn served(link: &mut LinkHandle, dropped: &mut bool) -> Result<bool, LinkError> {
    loop {
        let event = link.recv().await.ok_or(LinkError::Closed)?;
        match served_by(&event) {
            Served::Yes => return Ok(true),
            Served::Refused => return Ok(false),
            Served::Dropped => {
                *dropped = true;
                tracing::info!("the device dropped the proof's connection; retrying");
            }
            Served::Failed(reason) => {
                tracing::info!(%reason, "the proof's connection failed; retrying");
            }
            Served::Waiting => {}
        }
    }
}

/// What the bridge's `Status` says of this host.
async fn bonded(link: &mut LinkHandle, step: &mut dyn FnMut(PairStep)) -> Result<Proof, LinkError> {
    let fault = &mut |message: &str| step(PairStep::Fault(message.to_owned()));
    let bluetooth = status(link, REPLY_TIMEOUT, fault).await?.bluetooth;
    Ok(match bluetooth.central {
        Some(central) if central.encrypted && central.bonded => Proof::Bonded(bluetooth),
        _ => Proof::NotBonded,
    })
}

/// What one link event says while the flow waits for the bridge to serve this host.
#[derive(Debug, PartialEq, Eq)]
enum Served<'a> {
    /// The bridge announced itself.
    Yes,
    /// The bridge refused this host for holding no bond: proof enough to remove the pairing.
    Refused,
    /// The link dropped as the bridge drops an unbonded host, which proves nothing.
    Dropped,
    /// The link failed some other way, for this reason.
    Failed(&'a str),
    /// Nothing yet.
    Waiting,
}

/// What `event` says of the proof.
fn served_by(event: &LinkEvent) -> Served<'_> {
    match event {
        // A bridge this host cannot read past its core still served this host its `Ready`.
        LinkEvent::Connected(_) | LinkEvent::Incompatible { .. } => Served::Yes,
        // `StaleBond` is the bridge's own word too: the stack offered it this host's bond, and it
        // held none. `wartui-central` reports it. btleplug names no such failure, so BlueZ's proof
        // never meets it.
        LinkEvent::Disconnected {
            cause: DisconnectCause::NotBonded | DisconnectCause::StaleBond,
            ..
        } => Served::Refused,
        LinkEvent::Disconnected { cause: DisconnectCause::MaybeNotBonded, .. } => Served::Dropped,
        // Still connected, and waiting on the OS or, past it, on the bridge.
        LinkEvent::Disconnected {
            cause: DisconnectCause::AwaitingPairing | DisconnectCause::AwaitingReady,
            ..
        } => Served::Waiting,
        LinkEvent::Disconnected { reason, .. } => Served::Failed(reason),
        LinkEvent::Again(_) | LinkEvent::Message(_) | LinkEvent::Garbled(_) => Served::Waiting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(cause: DisconnectCause) -> LinkEvent {
        LinkEvent::Disconnected { reason: "gone".to_owned(), cause }
    }

    #[test]
    fn pair_reads_refusal_only_when_bridge_refused_this_host_itself() {
        assert_eq!(served_by(&down(DisconnectCause::NotBonded)), Served::Refused);
        assert_eq!(served_by(&down(DisconnectCause::StaleBond)), Served::Refused);
        // A drop at the time the bridge drops an unbonded host proves nothing.
        assert_eq!(served_by(&down(DisconnectCause::MaybeNotBonded)), Served::Dropped);
        assert_eq!(served_by(&down(DisconnectCause::Other)), Served::Failed("gone"));
        assert_eq!(served_by(&down(DisconnectCause::UsbTookBridge)), Served::Failed("gone"));
        // This host's own want of a bond, not the bridge's refusal.
        assert_eq!(served_by(&down(DisconnectCause::NoBond)), Served::Failed("gone"));
        assert_eq!(served_by(&down(DisconnectCause::PairingNotAccepted)), Served::Failed("gone"));
        assert_eq!(served_by(&down(DisconnectCause::AwaitingPairing)), Served::Waiting);
        assert_eq!(served_by(&down(DisconnectCause::AwaitingReady)), Served::Waiting);
    }

    #[test]
    fn pair_removes_pairing_first_only_when_fresh_and_paired() {
        assert_eq!(first_step(true, false), First::Check);
        assert_eq!(first_step(true, true), First::Remove);
        assert_eq!(first_step(false, true), First::Pair);
        assert_eq!(first_step(false, false), First::Pair);
    }
}
