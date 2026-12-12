//! One link, from the connection coming up to its end: the stored bond resumed or a new one made,
//! the characteristics, and the stream.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use bt_hci::param::Status;
use futures_util::FutureExt as _;
use tokio::sync::mpsc;
use trouble_host::attribute::{Characteristic, Uuid};
use trouble_host::connection::ConnectionEvent;
use trouble_host::{BleHostError, Error, PairingFailedReason};
use wartui_bridge::pipe::{Incoming, RadioError, RadioErrorKind, WriteKind};
use wartui_proto::ble::{DOWN_UUID, SERVICE_UUID, UP_UUID};

use crate::actor::{Client, Connection, Host, Transport};
use crate::bonds::Bond;
use crate::error;
use crate::radio::{Asked, Close, Link, LinkState, PairError, Request, Shared};

/// How long the link may take to come down. A device that is gone answers no disconnect, and its
/// link then ends at the supervision timeout.
pub(crate) const HANG_UP_WITHIN: Duration = Duration::from_secs(6);
/// How long a close waits for the device to take the unsubscribe.
pub(crate) const UNSUBSCRIBE_WITHIN: Duration = Duration::from_secs(1);
/// How long a pairing may take once connected. It takes about a second.
const PAIR_WITHIN: Duration = Duration::from_secs(20);
/// How long the device may take to answer after a pairing.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

const SUBSCRIBED: [u8; 2] = [1, 0];
const UNSUBSCRIBED: [u8; 2] = [0, 0];

/// What the link's events have said of its end.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    /// The disconnection's reason, once the link is down.
    reason: Option<Status>,
    /// The peer did not encrypt with the bond.
    bond_lost: bool,
    /// Pairing ran, or failed, that this host did not ask for.
    unasked: bool,
}

impl Facts {
    /// Whether the peer refused this host's bond while the link was being `secured`.
    ///
    /// A peer without the key has two ways to say so. Its host ends the link with a reason that
    /// names the refusal, as TrouBLE's peripheral and so the C6 does, with 0x05. Or its controller
    /// fails the encryption and the link stays up, until this host ends it. One with another key
    /// fails the link's integrity check.
    ///
    /// `BondLost` alone is no such word. TrouBLE reports it for every encryption that failed and
    /// drops the status, so a link lost while it encrypted reads the same. It counts, as `unasked`
    /// does, only when the link outlived it or ended in a refusal. Any other reason is a drop, and
    /// the driver tries again: a bond wrongly called forgotten is removed, which strands this host.
    fn forgot_bond(&self, securing: bool) -> bool {
        let refused = self.reason.is_some_and(|reason| {
            [
                Status::AUTHENTICATION_FAILURE,
                Status::PIN_OR_KEY_MISSING,
                Status::CONN_TERMINATED_DUE_TO_MIC_FAILURE,
            ]
            .contains(&reason)
        });
        let outlived =
            self.reason.is_none_or(|reason| reason == Status::CONN_TERMINATED_BY_LOCAL_HOST);
        (securing && refused) || ((self.bond_lost || self.unasked) && (refused || outlived))
    }

    /// `error`, which a pairing on this link came to, now that the link is down.
    ///
    /// A link the device itself ended is its refusal. Outside its pairing window the C6 ends it
    /// with 0x13, and for a host whose bond it still holds it does so at the Pairing Request,
    /// before this host sees the pairing complete without a bond.
    /// [`forgot_bond`](Self::forgot_bond) reads the same 0x13 as a plain drop, since its verdict
    /// costs this host the bond it holds. This one costs nothing: the flow pairs only when no bond
    /// is held, and a bond that [`pair`] was to replace stays in the store until a pairing
    /// succeeds.
    ///
    /// A central's controller reports a link up before the peer has answered on it, and takes it
    /// back with 0x3E when none does. The peer was never reached then.
    pub(crate) fn pairing_ended(&self, error: PairError) -> PairError {
        let Some(reason) = self.reason else { return error };
        let by_device = [
            Status::REMOTE_USER_TERMINATED_CONN,
            Status::AUTHENTICATION_FAILURE,
            Status::PIN_OR_KEY_MISSING,
        ];
        match error {
            PairError::HungUp(_) if reason == Status::CONN_FAILED_SYNCHRONIZATION_TIMEOUT => {
                PairError::NotReached
            }
            // `Failed` as well: the encryption under way fails first when the link goes.
            PairError::HungUp(_) | PairError::Failed(_) if by_device.contains(&reason) => {
                PairError::Refused(error::reason(reason))
            }
            error => error,
        }
    }

    /// What the link's end is to the driver, with a bond held (`bonded`) or not.
    fn verdict(&self, bonded: bool, securing: bool) -> RadioError {
        if bonded && self.forgot_bond(securing) {
            let text = "the device no longer holds this host's pairing";
            return RadioError::new(RadioErrorKind::PeerForgotBond, text);
        }
        if !bonded && self.unasked {
            return RadioError::new(RadioErrorKind::NotBonded, "the device asked to pair");
        }
        let text = match self.reason {
            Some(reason) => error::reason(reason),
            None => error::host(&Error::Disconnected),
        };
        RadioError::new(RadioErrorKind::Disconnected, text)
    }
}

/// Follow the link's events until one ends it, and note that one in `facts`.
///
/// On a link with a bond (`bonded`), the resumed bond reports `PairingComplete` and `Encrypted`,
/// and both with no bond. TrouBLE fills those fields for a bond it made alone, so they are no
/// sign of failure here, and the link's own security level is what says it is encrypted.
async fn watch<T: Transport>(
    stack: &Host<'_, T>,
    connection: &Connection<'_>,
    bonded: bool,
    facts: &mut Facts,
) {
    loop {
        match connection.next().await {
            ConnectionEvent::Disconnected { reason } => facts.reason = Some(reason),
            ConnectionEvent::BondLost => facts.bond_lost = true,
            ConnectionEvent::PairingFailed(_) => facts.unasked = true,
            ConnectionEvent::PairingComplete { .. } | ConnectionEvent::Encrypted { .. }
                if !bonded =>
            {
                facts.unasked = true;
            }
            // The C6 asks once the bond has resumed. TrouBLE refuses one that is not valid.
            ConnectionEvent::RequestConnectionParams(request) => {
                let _ = request.accept(None, stack).await;
                continue;
            }
            _ => continue,
        }
        return;
    }
}

fn encrypted(connection: &Connection<'_>) -> bool {
    connection.security_level().is_ok_and(|level| level.encrypted())
}

/// End the link if it is up, and wait until it is down.
///
/// The reason noted is the controller's, so a peer that ended the link first, or a link lost in the
/// same moment, reads as that and not as this host's close.
pub(crate) async fn hang_up(connection: &Connection<'_>, facts: &mut Facts) {
    if connection.is_connected() {
        connection.disconnect();
    }
    let down = async {
        while facts.reason.is_none() {
            match connection.next().await {
                ConnectionEvent::Disconnected { reason } => facts.reason = Some(reason),
                ConnectionEvent::BondLost => facts.bond_lost = true,
                _ => {}
            }
        }
    };
    if tokio::time::timeout(HANG_UP_WITHIN, down).await.is_err() {
        tracing::warn!("the Bluetooth adapter did not end the link in time");
    }
}

/// Exchange the MTU and, with a bond held (`bonded`), encrypt with it. On a failure the link is
/// down when this returns.
///
/// `GattClient::new` is the one public path that encrypts with the stored bond and stops there.
/// `Connection::request_security` counts as the user's own call, so when the peer has lost the
/// bond it goes on to pair afresh by itself. `new` only warns when the encryption fails, so the
/// link's security level is read after it.
pub(crate) async fn secure<'a, T: Transport>(
    stack: &Host<'_, T>,
    connection: &Connection<'a>,
    bonded: bool,
    facts: &mut Facts,
) -> Result<Client<'a, T>, RadioError> {
    let failed = tokio::select! {
        biased;
        made = Client::new(stack, connection) => match made {
            Ok(client) if !bonded || encrypted(connection) => return Ok(client),
            Ok(_) | Err(BleHostError::BleHost(Error::Disconnected)) => None,
            Err(error) => Some(error::radio(&error)),
        },
        () = watch(stack, connection, bonded, facts) => None,
    };
    hang_up(connection, facts).await;
    let told = facts.bond_lost
        || facts.unasked
        || facts.reason.is_some_and(|reason| reason != Status::CONN_TERMINATED_BY_LOCAL_HOST);
    if told {
        return Err(facts.verdict(bonded, true));
    }
    Err(failed.unwrap_or_else(|| error::other("the link could not be encrypted")))
}

/// What a pairing that ended in `error` is to the caller.
///
/// A security error is the pairing exchange ending on the device's word, or on an answer of the
/// device's that does not check out. `KeyRejected` is not one: TrouBLE gives it to an encryption
/// the controller could not start, which a link lost to the air does too.
fn failed(error: &Error) -> PairError {
    match error {
        Error::Disconnected => PairError::HungUp(error::host(error)),
        Error::Security(reason) if *reason != PairingFailedReason::KeyRejected => {
            PairError::Refused(error::host(error))
        }
        error => PairError::Failed(error::host(error)),
    }
}

/// Pair on a link that holds no bond, and return the new one once the device has it too.
pub(crate) async fn pair<T: Transport>(
    stack: &Host<'_, T>,
    connection: &Connection<'_>,
    facts: &mut Facts,
) -> Result<Bond, PairError> {
    connection.set_bondable(true).map_err(|error| failed(&error))?;
    connection.request_security().map_err(|error| failed(&error))?;
    let pairing = async {
        let mut made = None;
        loop {
            match connection.next().await {
                ConnectionEvent::PairingComplete { bond: Some(bond), .. } => {
                    made = Some(Bond(bond))
                }
                ConnectionEvent::PairingComplete { bond: None, .. } => {
                    return Err(PairError::Refused("it keeps no pairing now".to_owned()));
                }
                ConnectionEvent::PairingFailed(error) => return Err(failed(&error)),
                ConnectionEvent::Disconnected { reason } => {
                    facts.reason = Some(reason);
                    return Err(PairError::HungUp(error::reason(reason)));
                }
                ConnectionEvent::RequestConnectionParams(request) => {
                    let _ = request.accept(None, stack).await;
                }
                _ => {}
            }
            if encrypted(connection)
                && let Some(bond) = made.take()
            {
                return Ok(bond);
            }
        }
    };
    let late = || PairError::Failed(error::host(&Error::Timeout));
    let bond = tokio::time::timeout(PAIR_WITHIN, pairing).await.unwrap_or_else(|_| Err(late()))?;
    // The pairing ends for this side with its own last keys still on their way, and a disconnect
    // can overtake them. The device answers the MTU exchange after it has read them.
    let unanswered = |error| match error {
        BleHostError::BleHost(error) => failed(&error),
        error => PairError::Failed(error::words(&error)),
    };
    let answered = async {
        tokio::select! {
            biased;
            client = Client::new(stack, connection) => client.map(drop).map_err(unanswered),
            () = watch(stack, connection, true, facts) => {
                Err(PairError::HungUp(facts.verdict(false, false).text))
            }
        }
    };
    tokio::time::timeout(ANSWER_WITHIN, answered).await.unwrap_or_else(|_| Err(late()))?;
    Ok(bond)
}

/// The sending end of one subscription. It sends the link's drop once, when told why or when it is
/// dropped untold, as it is when the radio ends.
struct Up {
    handle: u16,
    incoming: mpsc::UnboundedSender<Incoming>,
    radio: Arc<Shared>,
    told: bool,
}

impl Up {
    fn notified(&self, bytes: &[u8]) {
        // Unbounded, so the receive loop never waits on the driver. The air is slower than the
        // driver, which reads the stream for as long as it holds the link.
        let _ = self.incoming.send(Incoming::Notified(bytes.to_vec()));
    }

    fn dropped(mut self, error: RadioError) {
        self.told = true;
        let _ = self.incoming.send(Incoming::Dropped(error));
    }
}

impl Drop for Up {
    fn drop(&mut self) {
        if !self.told {
            let _ = self.incoming.send(Incoming::Dropped(self.radio.ended()));
        }
    }
}

/// The link service's two characteristics.
struct Found {
    up: u16,
    /// Where Up's subscription is written.
    up_config: u16,
    down: u16,
}

/// The thread's end of a link it has handed to the driver.
pub(crate) struct Held {
    state: Arc<LinkState>,
    asked: Asked,
    radio: Arc<Shared>,
}

impl Held {
    /// Both ends of the link on `connection`, whose MTU exchange is done.
    pub fn new(connection: &Connection<'_>, radio: &Arc<Shared>) -> (Self, Link) {
        let state = Arc::new(LinkState::new(connection.att_mtu(), Arc::clone(radio)));
        let (link, asked) = Link::new(Arc::clone(&state));
        (Self { state, asked, radio: Arc::clone(radio) }, link)
    }

    /// Serve the link until the driver closes it, it drops, or `stopping` resolves. Whether it
    /// was `stopping`. The link is down when this returns.
    ///
    /// Every future here stays polled for the link's whole life, in this order, so what the
    /// receive loop queued is emptied within the wake that queued it (the [crate docs](crate)).
    pub async fn serve<T: Transport>(
        self,
        stack: &Host<'_, T>,
        connection: &Connection<'_>,
        client: Client<'_, T>,
        bonded: bool,
        closing: &Cell<bool>,
        stopping: impl Future<Output = ()>,
    ) -> bool {
        let Self { state, asked, radio } = self;
        let refused = stack.metrics(|metrics| metrics.rx_errors);
        let up = RefCell::new(None::<Up>);
        let forward = |handle: u16, bytes: &[u8]| {
            if let Some(up) = up.borrow().as_ref()
                && up.handle == handle
            {
                up.notified(bytes);
            }
        };
        // Before the driver can subscribe, so nothing sent on the answer is missed. A bonded
        // device remembers a subscription and may stream at once: until the driver's own, those go
        // nowhere.
        let mut notified = match client.listen_all() {
            Ok(notified) => notified,
            Err(error) => {
                // One listener is allowed, and a new client has none.
                state.end(error::radio(&error));
                hang_up(connection, &mut Facts::default()).await;
                return false;
            }
        };
        let mut facts = Facts::default();
        let mut close = None;
        let stopped = tokio::select! {
            biased;
            // It ends with the link, whose reason is the events' to give.
            _ = client.task() => false,
            () = async {
                loop {
                    let notification = notified.next().await;
                    forward(notification.handle(), notification.as_ref());
                }
            } => false,
            () = watch(stack, connection, bonded, &mut facts) => false,
            asked = answer(&client, asked, &up, &radio, closing) => {
                close = asked;
                false
            }
            () = stopping => true,
        };
        while let Some(notification) = notified.next().now_or_never() {
            forward(notification.handle(), notification.as_ref());
        }
        hang_up(connection, &mut facts).await;
        // TrouBLE is silent without its logs, and a packet it refused is a hole in the stream.
        let refused = stack.metrics(|metrics| metrics.rx_errors).wrapping_sub(refused);
        if refused > 0 {
            tracing::warn!(refused, "the Bluetooth host refused packets on this link");
        }
        let error = facts.verdict(bonded, false);
        state.end(error.clone());
        if let Some(up) = up.take() {
            up.dropped(error);
        }
        if let Some(Close { done, .. }) = close {
            let _ = done.send(());
        }
        stopped
    }
}

/// Answer the driver's requests one at a time until it closes the link or drops it, and return
/// the close it waits on.
///
/// A request is run to its end even when the driver gave up on it, and only a close cuts it short.
/// TrouBLE keeps one answer for whoever asks next, and delivers no notification while one waits.
async fn answer<T: Transport>(
    client: &Client<'_, T>,
    mut asked: Asked,
    up: &RefCell<Option<Up>>,
    radio: &Arc<Shared>,
    closing: &Cell<bool>,
) -> Option<Close> {
    let mut found = None;
    let close = loop {
        let request = tokio::select! {
            biased;
            close = &mut asked.close => break close.ok(),
            request = asked.requests.recv() => request,
        };
        // Both ends go together, so the close says what becomes of the link.
        let Some(request) = request else { break (&mut asked.close).await.ok() };
        tokio::select! {
            biased;
            close = &mut asked.close => {
                closing.set(true);
                // The answer under way would be taken for the unsubscribe's.
                return close.ok();
            }
            () = serve(client, request, &mut found, up, radio) => {}
        }
    };
    closing.set(true);
    if let (Some(Close { unsubscribe: true, .. }), Some(found)) = (&close, &found)
        && up.borrow().is_some()
    {
        let unsubscribing = client.write_handle(found.up_config, &UNSUBSCRIBED);
        let _ = tokio::time::timeout(UNSUBSCRIBE_WITHIN, unsubscribing).await;
    }
    close
}

async fn serve<T: Transport>(
    client: &Client<'_, T>,
    request: Request,
    found: &mut Option<Found>,
    up: &RefCell<Option<Up>>,
    radio: &Arc<Shared>,
) {
    let undiscovered = || error::other("the link service has not been looked for");
    match request {
        Request::Discover(reply) => {
            let discovered = discover(client).await;
            let _ = reply.send(discovered.map(|service| *found = Some(service)));
        }
        Request::Subscribe(reply) => {
            let Some(found) = found else {
                let _ = reply.send(Err(undiscovered()));
                return;
            };
            let (incoming, stream) = mpsc::unbounded_channel();
            let radio = Arc::clone(radio);
            // In place before the subscription is written, which `GattClient::subscribe` does in
            // the other order.
            let subscription = Up { handle: found.up, incoming, radio, told: false };
            if let Some(mut replaced) = up.replace(Some(subscription)) {
                replaced.told = true;
            }
            let subscribed = client.write_handle(found.up_config, &SUBSCRIBED).await;
            if subscribed.is_err()
                && let Some(mut refused) = up.take()
            {
                refused.told = true;
            }
            let _ = reply.send(subscribed.map(|()| stream).map_err(|error| error::radio(&error)));
        }
        Request::Write { bytes, kind, reply } => {
            let Some(found) = found else {
                let _ = reply.send(Err(undiscovered()));
                return;
            };
            let written = match kind {
                WriteKind::Command => {
                    client.write_handle_without_response(found.down, &bytes).await
                }
                WriteKind::Request => client.write_handle(found.down, &bytes).await,
            };
            let _ = reply.send(written.map_err(|error| error::radio(&error)));
        }
    }
}

async fn discover<T: Transport>(client: &Client<'_, T>) -> Result<Found, RadioError> {
    let none = || RadioError::new(RadioErrorKind::NoService, "the device has no wartui service");
    let missing = |error: BleHostError<T::Error>| match error {
        BleHostError::BleHost(Error::NotFound) => none(),
        error => error::radio(&error),
    };
    let services = client.services_by_uuid(&uuid(SERVICE_UUID)).await.map_err(missing)?;
    let service = services.first().ok_or_else(none)?;
    let up: Characteristic<[u8]> =
        client.characteristic_by_uuid(service, &uuid(UP_UUID)).await.map_err(missing)?;
    let down: Characteristic<[u8]> =
        client.characteristic_by_uuid(service, &uuid(DOWN_UUID)).await.map_err(missing)?;
    let up_config = up.cccd_handle.ok_or_else(none)?;
    Ok(Found { up: up.handle, up_config, down: down.handle })
}

fn uuid(value: u128) -> Uuid {
    Uuid::new_long(value.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(facts: &Facts, bonded: bool) -> RadioErrorKind {
        facts.verdict(bonded, true).kind
    }

    #[test]
    fn pairing_is_refused_when_the_device_ends_the_exchange() {
        let refused = Error::Security(PairingFailedReason::PairingNotSupported);
        assert!(matches!(failed(&refused), PairError::Refused(_)));
        // A lost link and a timeout are no word of the device's by themselves.
        assert!(matches!(failed(&Error::Disconnected), PairError::HungUp(_)));
        assert!(matches!(failed(&Error::Timeout), PairError::Failed(_)));
        let encryption = Error::Security(PairingFailedReason::KeyRejected);
        assert!(matches!(failed(&encryption), PairError::Failed(_)));
    }

    #[test]
    fn facts_say_the_bond_is_forgotten_when_the_peer_refuses_it() {
        for reason in [
            Status::AUTHENTICATION_FAILURE,
            Status::PIN_OR_KEY_MISSING,
            Status::CONN_TERMINATED_DUE_TO_MIC_FAILURE,
        ] {
            let facts = Facts { reason: Some(reason), ..Facts::default() };
            assert_eq!(verdict(&facts, true), RadioErrorKind::PeerForgotBond);
            assert_eq!(verdict(&facts, false), RadioErrorKind::Disconnected);
            assert_eq!(facts.verdict(true, false).kind, RadioErrorKind::Disconnected);
        }
    }

    #[test]
    fn facts_say_the_link_dropped_when_it_was_lost_while_encrypting() {
        for reason in [
            Status::CONN_TIMEOUT,
            Status::CONN_FAILED_SYNCHRONIZATION_TIMEOUT,
            Status::REMOTE_USER_TERMINATED_CONN,
            Status::UNSPECIFIED,
        ] {
            for (bond_lost, unasked) in [(true, false), (false, true), (true, true)] {
                let facts = Facts { reason: Some(reason), bond_lost, unasked };
                assert_eq!(verdict(&facts, true), RadioErrorKind::Disconnected, "{facts:?}");
            }
        }
    }

    #[test]
    fn facts_say_the_bond_is_forgotten_when_the_link_outlived_the_failed_encryption() {
        for reason in [
            None,
            Some(Status::CONN_TERMINATED_BY_LOCAL_HOST),
            Some(Status::AUTHENTICATION_FAILURE),
        ] {
            let facts = Facts { reason, bond_lost: true, ..Facts::default() };
            assert_eq!(verdict(&facts, true), RadioErrorKind::PeerForgotBond, "{facts:?}");
        }
    }

    #[test]
    fn pairing_did_not_reach_the_device_when_the_link_was_never_established() {
        let ended = |reason, error| Facts { reason, ..Facts::default() }.pairing_ended(error);
        let hung_up = || PairError::HungUp("gone".to_owned());
        let never = Some(Status::CONN_FAILED_SYNCHRONIZATION_TIMEOUT);
        assert!(matches!(ended(never, hung_up()), PairError::NotReached));
        // What the device said first stands.
        let refused = PairError::Refused("no".to_owned());
        assert!(matches!(ended(never, refused), PairError::Refused(_)));
    }

    #[test]
    fn pairing_is_refused_when_the_device_ended_the_link() {
        let ended = |reason, error| Facts { reason, ..Facts::default() }.pairing_ended(error);
        let hung_up = || PairError::HungUp("gone".to_owned());
        let failed = || PairError::Failed("no encryption".to_owned());
        for reason in [
            Status::REMOTE_USER_TERMINATED_CONN,
            Status::AUTHENTICATION_FAILURE,
            Status::PIN_OR_KEY_MISSING,
        ] {
            for error in [hung_up(), failed()] {
                let PairError::Refused(why) = ended(Some(reason), error) else {
                    panic!("{reason:?}")
                };
                assert_eq!(why, error::reason(reason));
            }
            // No link's end changes what became of the bond.
            let unsaved = PairError::NotSaved("disk full".to_owned());
            assert!(matches!(ended(Some(reason), unsaved), PairError::NotSaved(_)));
        }
        for reason in [
            None,
            Some(Status::CONN_TIMEOUT),
            Some(Status::CONN_TERMINATED_BY_LOCAL_HOST),
            Some(Status::CONN_TERMINATED_DUE_TO_MIC_FAILURE),
            Some(Status::UNSPECIFIED),
        ] {
            assert!(matches!(ended(reason, hung_up()), PairError::HungUp(_)), "{reason:?}");
            assert!(matches!(ended(reason, failed()), PairError::Failed(_)), "{reason:?}");
        }
    }

    #[test]
    fn facts_say_not_bonded_when_the_peer_pairs_unasked() {
        let facts = Facts { unasked: true, ..Facts::default() };
        assert_eq!(verdict(&facts, false), RadioErrorKind::NotBonded);
        assert_eq!(verdict(&facts, true), RadioErrorKind::PeerForgotBond);
    }
}
