//! A phone's Bluetooth that reaches one simulated device by bytes ([`WireSim`]) and can forget it,
//! as an operator does in the phone's settings: the link drops, and a connect that may not pair
//! fails as `NoBond`. It can also fail every subscription, as a phone whose pairing the device
//! refused does, lose every write, as a link out of range does, fail every connect as
//! `PeerForgotBond`, as a phone whose pairing the device dropped does, and recall the device
//! without a scan.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use futures_util::{FutureExt as _, StreamExt as _};
use tokio::sync::watch;
use wartui_bridge::pipe::{
    Connected, Connection, Incoming, Radio, RadioError, RadioErrorKind, RadioTraits, Recalled,
    Sighting, WriteKind,
};
use wartui_bridge::sim::{SimConfig, WireDown, WireSim, WireUp};
use wartui_proto::ble::ATT_MTU;
use wartui_proto::mac::Mac;

/// The key the phone knows the device by.
const PEER: &str = "wire-sim";

/// A phone's radio, which pairs on connect, with one simulated device in range.
#[derive(Debug)]
pub struct Forgetting {
    mac: Mac,
    octets: [u8; 2],
    /// The device's halves, taken by the first connect.
    wire: Mutex<Option<(WireDown, WireUp)>>,
    /// The phone holds no pairing with the device.
    forgotten: AtomicBool,
    /// Set when the device is forgotten, which drops the link.
    dropped: watch::Sender<bool>,
    /// How every subscription fails, once set, and how long after it is asked for.
    subscriptions_fail: Mutex<Option<(RadioError, Duration)>>,
    /// Every write is lost, once set.
    deaf: Arc<AtomicBool>,
    /// The device dropped the phone's pairing: every connect meets the stale one.
    peer_forgot: AtomicBool,
    /// The phone recalls the device by its address, without its octets, once set.
    recalls: AtomicBool,
    /// The scans asked for.
    scans: AtomicUsize,
    /// Whether each connect asked for might pair, in order.
    connects: Mutex<Vec<bool>>,
}

impl Forgetting {
    /// A radio with a simulated device of `nodes` in range. Call it inside a tokio runtime.
    pub fn new(nodes: u8) -> Arc<Self> {
        let config = SimConfig { node_count: nodes, speed: 60.0, ..SimConfig::default() };
        let sim = WireSim::start(config, ATT_MTU).expect("the simulator starts");
        let mac = sim.mac();
        Arc::new(Self {
            mac,
            octets: [mac[4], mac[5]],
            wire: Mutex::new(Some(sim.split())),
            forgotten: AtomicBool::new(false),
            dropped: watch::Sender::new(false),
            subscriptions_fail: Mutex::new(None),
            deaf: Arc::new(AtomicBool::new(false)),
            peer_forgot: AtomicBool::new(false),
            recalls: AtomicBool::new(false),
            scans: AtomicUsize::new(0),
            connects: Mutex::new(Vec::new()),
        })
    }

    /// The device's address, as its `Ready` names it.
    pub const fn mac(&self) -> Mac {
        self.mac
    }

    /// The device's key, as the no-device screen names it: its last two octets.
    pub fn key(&self) -> String {
        format!("{:02X}:{:02X}", self.octets[0], self.octets[1])
    }

    /// Forget the device in the phone's settings: the link drops, and the phone holds no pairing.
    pub fn forget(&self) {
        self.forgotten.store(true, Ordering::SeqCst);
        self.dropped.send_replace(true);
    }

    /// Drop the link as the device does once it forgets this phone's pairing: the phone still
    /// holds its own.
    pub fn drop_link(&self) {
        self.dropped.send_replace(true);
    }

    /// Lose every write from now on, as a link out of range does: nothing sent reaches the device.
    pub fn deafen(&self) {
        self.deaf.store(true, Ordering::SeqCst);
    }

    /// Fail every connect from now on as the phone's stale pairing does, once the device dropped
    /// its own.
    pub fn peer_forgot(&self) {
        self.peer_forgot.store(true, Ordering::SeqCst);
    }

    /// Fail every subscription from now on with `error`. Each connect then leaves the device's
    /// halves alone, so every retry fails the same way.
    pub fn fail_subscriptions(&self, error: RadioError) {
        self.fail_subscriptions_after(Duration::ZERO, error);
    }

    /// [`Self::fail_subscriptions`], each `after` it is asked for, as one that waited on the
    /// phone's pairing request does.
    pub fn fail_subscriptions_after(&self, after: Duration, error: RadioError) {
        let fails = Some((error, after));
        *self.subscriptions_fail.lock().unwrap_or_else(PoisonError::into_inner) = fails;
    }

    /// Let every subscription from now on work again, as a device back in range does.
    pub fn restore_subscriptions(&self) {
        *self.subscriptions_fail.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The device, as a picker names it once the operator picks it.
    pub fn picked(&self) -> Sighting {
        Sighting { peer: PEER.to_owned(), octets: self.octets, name: None, live: true }
    }

    /// Recall the device by its address from now on, so a connect needs no scan. Its octets stay
    /// unknown, as in an app that has just started and heard nothing.
    pub fn recall_unheard(&self) {
        self.recalls.store(true, Ordering::SeqCst);
    }

    /// The scans asked for so far.
    pub fn scans(&self) -> usize {
        self.scans.load(Ordering::SeqCst)
    }

    /// Whether each connect asked for so far might pair, in order.
    pub fn connects(&self) -> Vec<bool> {
        self.connects.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Radio for Forgetting {
    fn traits(&self) -> RadioTraits {
        RadioTraits { pairs_on_connect: true, macos: false }
    }

    fn recall<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        let recalls = self.recalls.load(Ordering::SeqCst);
        let recalled = recalls.then(|| Recalled { peer: key.to_owned(), octets: None });
        async { Ok(recalled) }.boxed()
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        self.scans.fetch_add(1, Ordering::SeqCst);
        let sighting =
            Sighting { peer: PEER.to_owned(), octets: self.octets, name: None, live: true };
        // Heard once, and the scan runs on until stopped.
        let sightings = stream::once(async { sighting }).chain(stream::pending()).boxed();
        async { Ok(sightings) }.boxed()
    }

    fn stop_scan(&self) -> BoxFuture<'_, ()> {
        async {}.boxed()
    }

    fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
        async { Ok(Vec::new()) }.boxed()
    }

    fn connect<'a>(
        &'a self,
        _peer: &'a str,
        may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>> {
        async move {
            self.connects.lock().unwrap_or_else(PoisonError::into_inner).push(may_pair);
            if self.peer_forgot.load(Ordering::SeqCst) {
                let stale = "the peer removed its pairing information";
                return Err(RadioError::new(RadioErrorKind::PeerForgotBond, stale));
            }
            if !may_pair && self.forgotten.load(Ordering::SeqCst) {
                return Err(RadioError::new(RadioErrorKind::NoBond, "no pairing with the device"));
            }
            let fails = self.subscriptions_fail.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((error, after)) = fails.clone() {
                let connection = Box::new(Failing { error, after });
                return Ok(Connected { connection, made: true });
            }
            drop(fails);
            let wire = self.wire.lock().unwrap_or_else(PoisonError::into_inner).take();
            let (down, up) =
                wire.ok_or_else(|| RadioError::new(RadioErrorKind::Other, "connected once"))?;
            let dropped = self.dropped.subscribe();
            let connection = Link { down, up: Some(up), dropped, deaf: Arc::clone(&self.deaf) };
            Ok(Connected { connection: Box::new(connection), made: true })
        }
        .boxed()
    }

    fn abandon<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, ()> {
        async {}.boxed()
    }
}

/// The one link [`Forgetting::connect`] makes.
struct Link {
    down: WireDown,
    up: Option<WireUp>,
    dropped: watch::Receiver<bool>,
    deaf: Arc<AtomicBool>,
}

impl Connection for Link {
    fn discover(&mut self) -> BoxFuture<'_, Result<(), RadioError>> {
        async { Ok(()) }.boxed()
    }

    fn subscribe(&mut self) -> BoxFuture<'_, Result<BoxStream<'static, Incoming>, RadioError>> {
        let (up, dropped) = (self.up.take(), self.dropped.clone());
        async move {
            let up = up.ok_or_else(|| RadioError::new(RadioErrorKind::Other, "subscribed"))?;
            // Up's values until the device is forgotten, then the drop, once.
            let values = stream::unfold(Some((up, dropped)), |held| async move {
                let (mut up, mut dropped) = held?;
                let value = tokio::select! {
                    value = up.notified() => value,
                    _ = dropped.wait_for(|dropped| *dropped) => {
                        let gone = RadioError::new(RadioErrorKind::Disconnected, "disconnected");
                        return Some((Incoming::Dropped(gone), None));
                    }
                };
                value.map(|value| (Incoming::Notified(value), Some((up, dropped))))
            });
            Ok(values.boxed())
        }
        .boxed()
    }

    fn mtu(&self) -> u16 {
        ATT_MTU
    }

    fn write<'a>(
        &'a mut self,
        bytes: &'a [u8],
        _kind: WriteKind,
    ) -> BoxFuture<'a, Result<(), RadioError>> {
        if !self.deaf.load(Ordering::SeqCst) {
            self.down.write(bytes);
        }
        async { Ok(()) }.boxed()
    }

    fn is_connected(&self) -> BoxFuture<'_, bool> {
        let up = !*self.dropped.borrow();
        async move { up }.boxed()
    }

    fn close(self: Box<Self>, _unsubscribe: bool) -> BoxFuture<'static, ()> {
        async {}.boxed()
    }
}

/// A link whose subscription fails with its error ([`Forgetting::fail_subscriptions`]).
struct Failing {
    error: RadioError,
    after: Duration,
}

impl Connection for Failing {
    fn discover(&mut self) -> BoxFuture<'_, Result<(), RadioError>> {
        async { Ok(()) }.boxed()
    }

    fn subscribe(&mut self) -> BoxFuture<'_, Result<BoxStream<'static, Incoming>, RadioError>> {
        let (error, after) = (self.error.clone(), self.after);
        async move {
            tokio::time::sleep(after).await;
            Err(error)
        }
        .boxed()
    }

    fn mtu(&self) -> u16 {
        ATT_MTU
    }

    fn write<'a>(
        &'a mut self,
        _bytes: &'a [u8],
        _kind: WriteKind,
    ) -> BoxFuture<'a, Result<(), RadioError>> {
        let error = self.error.clone();
        async move { Err(error) }.boxed()
    }

    fn is_connected(&self) -> BoxFuture<'_, bool> {
        async { false }.boxed()
    }

    fn close(self: Box<Self>, _unsubscribe: bool) -> BoxFuture<'static, ()> {
        async {}.boxed()
    }
}
