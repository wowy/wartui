//! The handle's side: the [`Radio`] and the [`Connection`] the driver calls, and what they share
//! with the thread that runs the stack.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use futures_util::{FutureExt as _, StreamExt as _};
use tokio::sync::{mpsc, oneshot, watch};
use wartui_bridge::pairer::{Pairer, PairerError, Pairing};
use wartui_bridge::pipe::{
    Connected, Connection, Incoming, Radio, RadioError, RadioTraits, Recalled, Sighting, WriteKind,
};
use wartui_proto::mac::Mac;

use crate::actor::{self, Transport};
use crate::{Advert, BondStore, advert, error};

/// The devices one scan keeps. Any advertiser can claim to be one, so past it a new one is
/// ignored.
const MAX_HEARD: usize = 64;
/// The sightings held for a driver that has yet to read them. One that does not fit is yielded
/// when the device is heard again.
const SIGHTINGS: usize = 64;

/// The answer to one request.
pub(crate) type Reply<T, E = RadioError> = oneshot::Sender<Result<T, E>>;

/// What the handle asks of the thread.
pub(crate) enum Command {
    Scan { sightings: mpsc::Sender<Sighting>, reply: Reply<()> },
    StopScan { done: oneshot::Sender<()> },
    Connect { peer: Mac, reply: Reply<Connected> },
    Abandon { peer: Mac, done: oneshot::Sender<()> },
    Pair { peer: Mac, reply: Reply<(), PairError> },
    Stop,
}

/// What a [`Link`] asks of the connection it holds.
pub(crate) enum Request {
    Discover(Reply<()>),
    Subscribe(Reply<BoxStream<'static, Incoming>>),
    Write { bytes: Vec<u8>, kind: WriteKind, reply: Reply<()> },
}

/// The end a [`Link`] asks for.
pub(crate) struct Close {
    pub unsubscribe: bool,
    pub done: oneshot::Sender<()>,
}

/// Why a pairing failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    /// The device was not heard, did not connect in time, or never answered on the link.
    #[error("the device was not reached in time")]
    NotReached,
    /// The device refused the pairing, finished it and kept none, or ended the link before it was
    /// done, for this reason.
    #[error("the device refused the pairing: {0}")]
    Refused(String),
    /// The pairing failed otherwise, for this reason.
    #[error("pairing failed: {0}")]
    Failed(String),
    /// The link was lost before the pairing was done, for this reason, and not by the device's
    /// refusal.
    #[error("{0} before pairing was done")]
    HungUp(String),
    /// The pairing succeeded and its bond could not be saved, so this host does not hold it.
    #[error("the pairing could not be saved: {0}")]
    NotSaved(String),
    /// The radio failed, or is busy with another link.
    #[error(transparent)]
    Radio(#[from] RadioError),
}

/// What the handles and the thread share.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    /// Why the radio serves no more. Set once.
    over: OnceLock<RadioError>,
    heard: Mutex<Heard>,
    ears: Mutex<Ears>,
    /// Whether [`Ears`] hold a listener, for the thread to wait on.
    wanted: watch::Sender<bool>,
}

/// What a [`Listening`] gave to be called with.
type Hear = Arc<dyn Fn(Advert) + Send + Sync>;

/// Who listens beside the link.
#[derive(Default)]
struct Ears {
    listener: Option<Listener>,
    /// Whether the controller scans for one.
    listens: bool,
    /// How many there have been, which numbers them.
    held: u64,
}

struct Listener {
    number: u64,
    hear: Hear,
    state: watch::Sender<ListenState>,
}

impl fmt::Debug for Ears {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ears")
            .field("listener", &self.listener.is_some())
            .field("listens", &self.listens)
            .finish_non_exhaustive()
    }
}

impl Ears {
    const fn state(&self) -> ListenState {
        if self.listens { ListenState::Running } else { ListenState::Waiting }
    }
}

/// Whether a [`Listening`] is hearing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenState {
    /// No link is up, the driver searches, or the adapter did not start the scan.
    Waiting,
    /// The adapter scans for it.
    Running,
}

/// A [`CentralRadio::listen`] under way. Dropping it ends it, without waiting for the adapter to
/// stop. A call that is under way as it drops still finishes.
#[derive(Debug)]
pub struct Listening {
    number: u64,
    shared: Arc<Shared>,
    state: watch::Receiver<ListenState>,
}

impl Listening {
    /// Whether it is hearing, now and at each change. It closes once it never will again: the
    /// radio is over, or another [`CentralRadio::listen`] took its place.
    #[must_use]
    pub fn watch(&self) -> watch::Receiver<ListenState> {
        self.state.clone()
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let mut ears = self.shared.ears();
        if ears.listener.as_ref().is_some_and(|listener| listener.number == self.number) {
            ears.listener = None;
            self.shared.wanted.send_replace(false);
        }
    }
}

/// The scan's hearing.
#[derive(Debug, Default)]
struct Heard {
    /// What this scan has yielded of each device, kept until the next one starts.
    seen: BTreeMap<Mac, Sighting>,
    /// Where the scan under way yields.
    sightings: Option<mpsc::Sender<Sighting>>,
}

impl Shared {
    /// The radio serves no more, for `error` unless it already had a reason. Ends the scan's
    /// stream.
    pub fn end(&self, error: RadioError) {
        let _ = self.over.set(error);
        self.end_scan();
        self.ears().listener = None;
    }

    /// Call `hear` with each advertisement the listener's scan hears, in place of any before it.
    fn listen(self: &Arc<Self>, hear: Hear) -> Listening {
        let mut ears = self.ears();
        ears.held += 1;
        let number = ears.held;
        let (state, watched) = watch::channel(ears.state());
        // Read under the lock `end` takes after it sets it, so none is left behind by either.
        if self.over.get().is_none() {
            ears.listener = Some(Listener { number, hear, state });
            self.wanted.send_replace(true);
        }
        Listening { number, shared: Arc::clone(self), state: watched }
    }

    /// Whether a listener is held, now and at each change.
    pub fn wanted(&self) -> watch::Receiver<bool> {
        self.wanted.subscribe()
    }

    /// Whether the controller scans for a listener.
    pub fn listens(&self, listens: bool) {
        let mut ears = self.ears();
        ears.listens = listens;
        let now = ears.state();
        if let Some(listener) = &ears.listener {
            listener.state.send_if_modified(|state| std::mem::replace(state, now) != now);
        }
    }

    /// What to call with an advertisement, while the controller scans for a listener. The lock is
    /// not held across the call.
    pub fn listener(&self) -> Option<Hear> {
        let ears = self.ears();
        let listener = ears.listener.as_ref().filter(|_| ears.listens)?;
        Some(Arc::clone(&listener.hear))
    }

    fn ears(&self) -> MutexGuard<'_, Ears> {
        // As with `heard`.
        self.ears.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Why a call went unanswered.
    pub fn ended(&self) -> RadioError {
        let gave_up = || error::other("the Bluetooth radio gave the call up");
        self.over.get().cloned().unwrap_or_else(gave_up)
    }

    /// Start yielding into `sightings`, with nothing heard yet.
    pub fn begin_scan(&self, sightings: mpsc::Sender<Sighting>) {
        *self.heard() = Heard { seen: BTreeMap::new(), sightings: Some(sightings) };
    }

    /// End the scan's stream.
    pub fn end_scan(&self) {
        self.heard().sightings = None;
    }

    /// A device advertised. It is yielded when first heard, and again when what is known of it
    /// changes. Called from within the stack's receive loop, so it waits on nothing.
    pub fn hear(&self, peer: Mac, mut sighting: Sighting) {
        let mut heard = self.heard();
        let Heard { seen, sightings: Some(sightings) } = &mut *heard else { return };
        match seen.get(&peer) {
            Some(known) => {
                if sighting.name.is_none() {
                    sighting.name.clone_from(&known.name);
                }
                if *known == sighting {
                    return;
                }
            }
            None if seen.len() >= MAX_HEARD => return,
            None => {}
        }
        if sightings.try_send(sighting.clone()).is_ok() {
            seen.insert(peer, sighting);
        }
    }

    fn heard(&self) -> MutexGuard<'_, Heard> {
        // Every write leaves it whole, so a panic elsewhere leaves nothing torn.
        self.heard.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// wartui's own Bluetooth central as the link driver's radio. The [crate docs](crate) have how it
/// works.
///
/// Dropping it ends its thread, and any link with it, without waiting for either.
pub struct CentralRadio {
    commands: mpsc::UnboundedSender<Command>,
    shared: Arc<Shared>,
    bonds: BondStore,
    /// Asks the thread to end, beside the commands, which a thread waiting on the adapter does
    /// not read.
    stopping: watch::Sender<bool>,
    /// Closes once the thread has let go of the transport.
    running: watch::Receiver<()>,
}

impl CentralRadio {
    /// A radio over `transport`, whose controller is switched on and reset, with the bonds in
    /// `bonds`. It starts the thread the stack runs on.
    ///
    /// # Errors
    /// The thread could not be started.
    pub fn start<T: Transport>(transport: Arc<T>, bonds: BondStore) -> io::Result<Self> {
        let (radio, seat) = Self::new(bonds);
        let thread = std::thread::Builder::new().name("bluetooth".to_owned());
        thread.spawn(move || actor::run(seat, transport))?;
        Ok(radio)
    }

    /// The handle, and what its thread serves it with.
    pub(crate) fn new(bonds: BondStore) -> (Self, Seat) {
        let (commands, asked) = mpsc::unbounded_channel();
        let (finished, running) = watch::channel(());
        let (stopping, asked_to_stop) = watch::channel(false);
        let shared = Arc::new(Shared::default());
        let seat = Seat {
            finished,
            over: Over(Arc::clone(&shared)),
            shared: Arc::clone(&shared),
            bonds: bonds.clone(),
            commands: asked,
            stopping: asked_to_stop,
        };
        (Self { commands, shared, bonds, stopping, running }, seat)
    }

    /// Pair with `peer`, a key a [`Sighting`] gave, and keep the bond in the store. The device
    /// must be taking pairings. A bond already held for it is set aside, and replaced only by a
    /// pairing that succeeds.
    ///
    /// Dropping the future gives the pairing up. One that has reached the device is seen through
    /// for a few seconds first, and if it succeeds its bond is kept: the device holds it too, and
    /// may have replaced the one it held before.
    ///
    /// It does not check that the device kept the bond: a later [`Radio::connect`] does.
    ///
    /// # Errors
    /// Why it failed.
    pub async fn pair(&self, peer: &str) -> Result<(), PairError> {
        let peer = advert::peer(peer)?;
        let (reply, answer) = oneshot::channel();
        self.send(Command::Pair { peer, reply });
        answer.await.unwrap_or_else(|_| Err(self.shared.ended().into()))
    }

    /// Call `hear` with each advertisement the adapter hears while a link is up, until what is
    /// returned is dropped. The scan is passive and comes after everything the driver asks for
    /// (the [crate docs](crate)). A second listener takes the first one's place.
    ///
    /// `hear` is called from within the stack's receive loop, so it must never wait.
    #[must_use = "it listens until it is dropped"]
    pub fn listen(&self, hear: impl Fn(Advert) + Send + Sync + 'static) -> Listening {
        self.shared.listen(Arc::new(hear))
    }

    /// Close any link, end the thread, and wait until it has dropped the transport. Every later
    /// call fails.
    ///
    /// It resolves within [`STOP_WITHIN`](crate::STOP_WITHIN) even when the adapter answers
    /// nothing: what does not close in that time is dropped.
    pub async fn stop(&self) {
        self.stopping.send_replace(true);
        self.send(Command::Stop);
        let mut running = self.running.clone();
        while running.changed().await.is_ok() {}
    }

    /// The thread may have ended, and then the answer never comes.
    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    fn serving(&self) -> Result<(), RadioError> {
        self.shared.over.get().map_or(Ok(()), |error| Err(error.clone()))
    }
}

/// The thread's end of a [`CentralRadio`].
pub(crate) struct Seat {
    /// Dropped once the transport is, by a panic too: [`CentralRadio::stop`] waits for it.
    pub finished: watch::Sender<()>,
    pub over: Over,
    pub shared: Arc<Shared>,
    pub bonds: BondStore,
    pub commands: mpsc::UnboundedReceiver<Command>,
    /// Set by a stop, and closed by the handle's drop.
    pub stopping: watch::Receiver<bool>,
}

/// Leaves the radio over however the thread ends.
pub(crate) struct Over(Arc<Shared>);

impl Drop for Over {
    fn drop(&mut self) {
        self.0.end(error::other("the Bluetooth radio stopped"));
    }
}

impl fmt::Debug for CentralRadio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CentralRadio").field("over", &self.shared.over).finish_non_exhaustive()
    }
}

impl Radio for CentralRadio {
    fn traits(&self) -> RadioTraits {
        RadioTraits { pairs_on_connect: false, macos: false }
    }

    fn recall<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        async move {
            self.serving()?;
            // A key another host remembered, such as CoreBluetooth's, names no device listed here,
            // and the driver then scans. It would end each try on an error.
            let Ok(peer) = advert::peer(key) else { return Ok(None) };
            let key = advert::key(&peer);
            let held = self.bonds.get(&key).is_some();
            Ok(held.then(|| Recalled { peer: key, octets: Some(octets(&peer)) }))
        }
        .boxed()
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        async move {
            let (sightings, mut heard) = mpsc::channel(SIGHTINGS);
            let (reply, answer) = oneshot::channel();
            self.send(Command::Scan { sightings, reply });
            answer.await.unwrap_or_else(|_| Err(self.shared.ended()))?;
            Ok(stream::poll_fn(move |cx| heard.poll_recv(cx)).boxed())
        }
        .boxed()
    }

    fn stop_scan(&self) -> BoxFuture<'_, ()> {
        async move {
            let (done, stopped) = oneshot::channel();
            self.send(Command::StopScan { done });
            let _ = stopped.await;
        }
        .boxed()
    }

    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
        async move {
            self.serving()?;
            let mut known = self.shared.heard().seen.clone();
            for key in self.bonds.peers() {
                // A key edited by hand names no device.
                let Ok(peer) = advert::peer(&key) else { continue };
                known.entry(peer).or_insert_with(|| Sighting {
                    peer: key,
                    octets: octets(&peer),
                    name: None,
                    live: false,
                });
            }
            Ok(known.into_values().collect())
        }
        .boxed()
    }

    // `may_pair` goes unread: the central never pairs on connect. It pairs only when the pairing
    // flow asks.
    fn connect<'a>(
        &'a self,
        peer: &'a str,
        _may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>> {
        async move {
            let peer = advert::peer(peer)?;
            let (reply, answer) = oneshot::channel();
            self.send(Command::Connect { peer, reply });
            answer.await.unwrap_or_else(|_| Err(self.shared.ended()))
        }
        .boxed()
    }

    fn abandon<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, ()> {
        async move {
            let Ok(peer) = advert::peer(peer) else { return };
            let (done, abandoned) = oneshot::channel();
            self.send(Command::Abandon { peer, done });
            let _ = abandoned.await;
        }
        .boxed()
    }
}

/// A device is paired when its bond is in the [`BondStore`], and pairing with one that is does
/// nothing.
impl Pairer for CentralRadio {
    fn pairing<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<Pairing, PairerError>> {
        async move {
            self.serving().map_err(|error| PairerError::Unavailable(error.text))?;
            let held = self.bonds.get(&bonded_as(peer)?).is_some();
            Ok(if held { Pairing::Held } else { Pairing::NotHeld })
        }
        .boxed()
    }

    fn pair<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<(), PairerError>> {
        async move {
            if self.pairing(peer).await? == Pairing::Held {
                return Ok(());
            }
            // The inherent one, which pairs afresh whatever is held.
            let paired = Self::pair(self, peer).await;
            paired.map_err(|error| pairer_error(error, self.serving().is_ok()))
        }
        .boxed()
    }

    fn remove<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<(), PairerError>> {
        async move {
            self.bonds.remove(&bonded_as(peer)?).map_err(|error| {
                PairerError::Failed(format!("the pairing could not be removed: {error}"))
            })
        }
        .boxed()
    }
}

/// The key `peer`'s bond is kept under.
fn bonded_as(peer: &str) -> Result<String, PairerError> {
    let peer = advert::peer(peer).map_err(|error| PairerError::Failed(error.text))?;
    Ok(advert::key(&peer))
}

/// `error` as the pairing flow reads it, from a radio that is still `serving` or not.
///
/// A pairing that could not be saved is a failure and no rejection: the device holds its side, and
/// this host has none to remove. So is a link that was lost, which range does. One the device ended
/// is a [`PairError::Refused`] already.
fn pairer_error(error: PairError, serving: bool) -> PairerError {
    match error {
        PairError::NotReached => PairerError::NotReached(error.to_string()),
        PairError::Refused(why) => PairerError::Rejected(why),
        PairError::Radio(error) if !serving => PairerError::Unavailable(error.text),
        PairError::Failed(_)
        | PairError::HungUp(_)
        | PairError::NotSaved(_)
        | PairError::Radio(_) => PairerError::Failed(error.to_string()),
    }
}

/// The octets a device's id carries, which end its address too.
fn octets(peer: &Mac) -> [u8; 2] {
    [peer[4], peer[5]]
}

/// What a [`Link`] and the connection it holds share.
#[derive(Debug)]
pub(crate) struct LinkState {
    mtu: u16,
    /// Why the link ended. Set once.
    ended: OnceLock<RadioError>,
    radio: Arc<Shared>,
}

impl LinkState {
    pub fn new(mtu: u16, radio: Arc<Shared>) -> Self {
        Self { mtu, ended: OnceLock::new(), radio }
    }

    /// The link ended, for `error`.
    pub fn end(&self, error: RadioError) {
        let _ = self.ended.set(error);
    }

    /// Why the link ended, when it has.
    fn over(&self) -> Option<&RadioError> {
        self.ended.get().or_else(|| self.radio.over.get())
    }
}

/// The driver's handle on one link. Dropped without a close, it ends the link.
pub(crate) struct Link {
    state: Arc<LinkState>,
    requests: mpsc::UnboundedSender<Request>,
    close: oneshot::Sender<Close>,
}

/// The thread's end of a [`Link`].
pub(crate) struct Asked {
    pub requests: mpsc::UnboundedReceiver<Request>,
    /// Fails once the [`Link`] is dropped.
    pub close: oneshot::Receiver<Close>,
}

impl Link {
    pub fn new(state: Arc<LinkState>) -> (Self, Asked) {
        let (requests, asked) = mpsc::unbounded_channel();
        let (close, closed) = oneshot::channel();
        (Self { state, requests, close }, Asked { requests: asked, close: closed })
    }

    async fn ask<T>(&self, request: impl FnOnce(Reply<T>) -> Request) -> Result<T, RadioError> {
        let (reply, answer) = oneshot::channel();
        let _ = self.requests.send(request(reply));
        answer.await.unwrap_or_else(|_| {
            Err(self.state.over().cloned().unwrap_or_else(|| self.state.radio.ended()))
        })
    }
}

impl Connection for Link {
    fn discover(&mut self) -> BoxFuture<'_, Result<(), RadioError>> {
        self.ask(Request::Discover).boxed()
    }

    fn subscribe(&mut self) -> BoxFuture<'_, Result<BoxStream<'static, Incoming>, RadioError>> {
        self.ask(Request::Subscribe).boxed()
    }

    fn mtu(&self) -> u16 {
        self.state.mtu
    }

    fn write<'a>(
        &'a mut self,
        bytes: &'a [u8],
        kind: WriteKind,
    ) -> BoxFuture<'a, Result<(), RadioError>> {
        let bytes = bytes.to_vec();
        self.ask(move |reply| Request::Write { bytes, kind, reply }).boxed()
    }

    fn is_connected(&self) -> BoxFuture<'_, bool> {
        std::future::ready(self.state.over().is_none()).boxed()
    }

    fn close(self: Box<Self>, unsubscribe: bool) -> BoxFuture<'static, ()> {
        async move {
            let (done, closed) = oneshot::channel();
            let _ = self.close.send(Close { unsubscribe, done });
            let _ = closed.await;
        }
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEER: Mac = [0xC2, 0x00, 0x5E, 0x10, 0x57, 0x84];

    fn heard(name: Option<&str>) -> Sighting {
        Sighting {
            peer: advert::key(&PEER),
            octets: octets(&PEER),
            name: name.map(str::to_owned),
            live: true,
        }
    }

    #[test]
    fn pairer_error_is_a_rejection_only_when_the_device_refused() {
        let why = || "why".to_owned();
        let radio = || PairError::Radio(error::other(why()));
        let failed = |text: &str| PairerError::Failed(text.to_owned());
        for (error, serving, read) in [
            (PairError::Refused(why()), true, PairerError::Rejected(why())),
            (
                PairError::NotReached,
                true,
                PairerError::NotReached("the device was not reached in time".to_owned()),
            ),
            (PairError::Failed(why()), true, failed("pairing failed: why")),
            (PairError::HungUp(why()), true, failed("why before pairing was done")),
            (PairError::NotSaved(why()), true, failed("the pairing could not be saved: why")),
            (radio(), true, failed("why")),
            (radio(), false, PairerError::Unavailable(why())),
        ] {
            assert_eq!(pairer_error(error, serving), read);
        }
    }

    #[test]
    fn scan_yields_a_device_again_when_what_is_known_changes() {
        let shared = Shared::default();
        let (sightings, mut yielded) = mpsc::channel(8);
        shared.begin_scan(sightings);
        for name in [None, None, Some("a"), None, Some("a"), Some("b")] {
            shared.hear(PEER, heard(name));
        }
        for name in [None, Some("a"), Some("b")] {
            assert_eq!(yielded.try_recv(), Ok(heard(name)));
        }
        assert!(yielded.try_recv().is_err());
        shared.end_scan();
        assert_eq!(yielded.try_recv(), Err(mpsc::error::TryRecvError::Disconnected));
    }

    #[test]
    fn scan_yields_a_device_later_when_the_stream_was_full() {
        let shared = Shared::default();
        let (sightings, mut yielded) = mpsc::channel(1);
        shared.begin_scan(sightings);
        shared.hear(PEER, heard(None));
        shared.hear(PEER, heard(Some("a")));
        assert_eq!(yielded.try_recv(), Ok(heard(None)));
        shared.hear(PEER, heard(Some("a")));
        assert_eq!(yielded.try_recv(), Ok(heard(Some("a"))));
    }

    #[test]
    fn scan_keeps_a_bounded_list_when_many_devices_advertise() {
        let shared = Shared::default();
        let (sightings, _yielded) = mpsc::channel(4 * MAX_HEARD);
        shared.begin_scan(sightings);
        for n in 0..2 * MAX_HEARD as u16 {
            let [high, low] = n.to_be_bytes();
            shared.hear([0xC2, 0, 0, 0, high, low], heard(None));
        }
        assert_eq!(shared.heard().seen.len(), MAX_HEARD);
    }
}
