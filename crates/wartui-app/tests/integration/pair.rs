//! The pairing flow, over a fake stack and a fake radio that share one script and one record, so
//! each test reads every call and every step in the order they came. The clock is paused, so the
//! proof's wait costs nothing.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::future::BoxFuture;
use futures_util::stream::{self, BoxStream};
use tokio::sync::mpsc;
use tokio::time::Instant;
use wartui_app::ops::{self, LinkError, PairFailure, PairStep, Paired, Refusal};
use wartui_bridge::TransportError;
use wartui_bridge::ble::Advertiser;
use wartui_bridge::pairer::{Pairer, PairerError, Pairing};
use wartui_bridge::pipe::{
    Connected, Connection, Incoming, Radio, RadioError, RadioErrorKind, RadioTraits, Recalled,
    Sighting, WriteKind,
};
use wartui_bridge::spec::BridgeSpec;
use wartui_proto::ble::ATT_MTU;
use wartui_proto::bus::NodeBoard;
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{
    BRIDGE_VERSION, BluetoothStatus, BridgeToHost, Central, FrameAccumulator, HostToBridge,
    LoopPhase, MAX_FRAME, QueueStats, RadioLinkStats, Ready, ReadyCore, ReadyRest, ShortStr, Trial,
    decode_host_frame, encode_frame,
};
use wartui_proto::plan::{ChannelPool, PlanSettings};
use wartui_proto::reset::ResetCause;

const PEER: &str = "02:00:5E:10:44:C2";
const FAULT: &str = "updating the radio to the bundled image (40%)";

/// What the flow did, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Did {
    /// Asked for a radio.
    Radio,
    Scan,
    /// Asked the stack whether a pairing is held.
    Asked,
    Pair,
    Remove,
    /// Connected, or tried to.
    Connect,
    Close,
    Step(PairStep),
}

/// How the device answers one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// It serves this host, and says it is bonded.
    Bonded,
    /// The same, with a fault ahead of its status.
    BondedWithFault,
    /// It serves this host, and says it is not bonded.
    StatusUnbonded,
    /// It serves this host, then drops the link in place of a status.
    DropsAtStatus,
    /// It refuses the subscription for want of a bond.
    NotBonded,
    /// The stack says the device lost this host's bond.
    StaleBond,
    /// It never serves this host, and drops the link when it drops an unbonded one.
    Drops,
    /// It never serves this host.
    Silent,
}

#[derive(Debug)]
struct Script {
    did: Vec<Did>,
    in_range: Vec<Sighting>,
    pairing: Pairing,
    /// Each pairing's outcome, in turn.
    pairs: VecDeque<Result<(), PairerError>>,
    removes: Result<(), PairerError>,
    /// Whether a removal that succeeds leaves the pairing held all the same.
    keeps_removed: bool,
    /// What is in range once a pairing is removed, when that changes it.
    after_removal: Option<Vec<Sighting>>,
    /// Each connection's answer, in turn.
    answers: VecDeque<Answer>,
}

/// The stack and the radio. Clones share the script.
#[derive(Debug, Clone)]
struct Bench(Arc<Mutex<Script>>);

impl Bench {
    /// One device in range, with a pairing held or not, and these answers.
    fn new(pairing: Pairing, pairs: &[Result<(), PairerError>], answers: &[Answer]) -> Self {
        Self(Arc::new(Mutex::new(Script {
            did: Vec::new(),
            in_range: vec![sighting(PEER, [0x44, 0xC0])],
            pairing,
            pairs: pairs.iter().cloned().collect(),
            removes: Ok(()),
            keeps_removed: false,
            after_removal: None,
            answers: answers.iter().copied().collect(),
        })))
    }

    fn script(&self) -> MutexGuard<'_, Script> {
        self.0.lock().expect("no test panicked holding it")
    }

    fn note(&self, did: Did) {
        self.script().did.push(did);
    }

    fn did(&self) -> Vec<Did> {
        self.script().did.clone()
    }

    async fn pair(&self, fresh: bool) -> Result<Paired, PairFailure> {
        self.pair_with(Some("44:C0"), fresh).await
    }

    async fn pair_with(&self, spec: Option<&str>, fresh: bool) -> Result<Paired, PairFailure> {
        let spec = spec.map(|spec| spec.parse::<BridgeSpec>().expect("any text is a spec"));
        let radio = || -> Arc<dyn Radio> {
            self.note(Did::Radio);
            Arc::new(self.clone())
        };
        let step = &mut |step| self.note(Did::Step(step));
        ops::pair(self, &radio, spec.as_ref(), None, fresh, step).await
    }
}

fn sighting(peer: &str, octets: [u8; 2]) -> Sighting {
    Sighting { peer: peer.to_owned(), octets, name: None, live: true }
}

fn found() -> Advertiser {
    Advertiser { octets: [0x44, 0xC0], name: None, address: PEER.to_owned() }
}

/// Finding the device: its radio, its scan, and what the stack holds of it.
fn finding() -> Vec<Did> {
    vec![Did::Radio, Did::Scan, Did::Asked]
}

/// Proving the pairing over a radio of its own, on `links` connections.
fn proving(links: usize) -> Vec<Did> {
    let mut did = vec![Did::Radio, Did::Step(PairStep::Waiting)];
    for _ in 0..links {
        did.extend([Did::Scan, Did::Connect, Did::Close]);
    }
    did
}

fn step(step: PairStep) -> Vec<Did> {
    vec![Did::Step(step)]
}

fn not_reached() -> Result<(), PairerError> {
    Err(PairerError::NotReached("ConnectionAttemptFailed: Page Timeout".to_owned()))
}

impl Pairer for Bench {
    fn pairing<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<Pairing, PairerError>> {
        Box::pin(async move {
            assert_eq!(peer, PEER);
            self.note(Did::Asked);
            Ok(self.script().pairing)
        })
    }

    fn pair<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<(), PairerError>> {
        Box::pin(async move {
            assert_eq!(peer, PEER);
            self.note(Did::Pair);
            let outcome = self.script().pairs.pop_front().expect("a pairing the test expects");
            if outcome.is_ok() {
                self.script().pairing = Pairing::Held;
            }
            outcome
        })
    }

    fn remove<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<(), PairerError>> {
        Box::pin(async move {
            assert_eq!(peer, PEER);
            self.note(Did::Remove);
            let mut script = self.script();
            if script.removes.is_ok() && !script.keeps_removed {
                script.pairing = Pairing::NotHeld;
            }
            if let Some(later) = script.after_removal.take() {
                script.in_range = later;
            }
            script.removes.clone()
        })
    }
}

impl Radio for Bench {
    fn traits(&self) -> RadioTraits {
        RadioTraits { pairs_on_connect: false, macos: false }
    }

    fn recall<'a>(&'a self, _key: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
        Box::pin(async { Ok(None) })
    }

    fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
        Box::pin(async {
            self.note(Did::Scan);
            let heard = stream::iter(self.script().in_range.clone());
            Ok(heard.chain(stream::pending()).boxed())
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
        peer: &'a str,
        _may_pair: bool,
    ) -> BoxFuture<'a, Result<Connected, RadioError>> {
        Box::pin(async move {
            assert_eq!(peer, PEER);
            self.note(Did::Connect);
            let answer = self.script().answers.pop_front().expect("a link the test expects");
            if answer == Answer::StaleBond {
                // Nothing is left to close: the stack made no link.
                self.note(Did::Close);
                let text = "the device no longer holds this host's pairing";
                return Err(RadioError::new(RadioErrorKind::PeerForgotBond, text));
            }
            let link = Link {
                bench: self.clone(),
                answer,
                notify: None,
                acc: FrameAccumulator::new(),
                until: (answer == Answer::Drops).then(|| Instant::now() + Duration::from_secs(10)),
            };
            Ok(Connected { connection: Box::new(link), made: true })
        })
    }

    fn abandon<'a>(&'a self, _peer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

struct Link {
    bench: Bench,
    answer: Answer,
    notify: Option<mpsc::UnboundedSender<Incoming>>,
    acc: FrameAccumulator<MAX_FRAME>,
    /// When the device drops it.
    until: Option<Instant>,
}

impl Link {
    fn up(&self) -> bool {
        self.until.is_none_or(|until| Instant::now() < until)
    }

    fn send(&self, message: &BridgeToHost) {
        let mut buf = [0; MAX_FRAME];
        let len = encode_frame(message, &mut buf).expect("it fits a frame");
        let notify = self.notify.as_ref().expect("subscribed before it writes");
        let _ = notify.send(Incoming::Notified(buf[..len].to_vec()));
    }

    fn take(&mut self, command: &HostToBridge) {
        match (command, self.answer) {
            (HostToBridge::Identify, Answer::Drops | Answer::Silent) => {}
            (HostToBridge::Identify, _) => self.send(&ready()),
            (HostToBridge::GetStatus, Answer::DropsAtStatus) => {
                let gone = RadioError::new(RadioErrorKind::Disconnected, "gone");
                let notify = self.notify.take().expect("subscribed before it writes");
                let _ = notify.send(Incoming::Dropped(gone));
            }
            (HostToBridge::GetStatus, answer) => {
                if answer == Answer::BondedWithFault {
                    let message = FAULT.try_into().expect("short");
                    self.send(&BridgeToHost::Error { message });
                }
                self.send(&status(answer != Answer::StatusUnbonded));
            }
            _ => {}
        }
    }
}

impl Connection for Link {
    fn discover(&mut self) -> BoxFuture<'_, Result<(), RadioError>> {
        Box::pin(async { Ok(()) })
    }

    fn subscribe(&mut self) -> BoxFuture<'_, Result<BoxStream<'static, Incoming>, RadioError>> {
        Box::pin(async {
            if self.answer == Answer::NotBonded {
                let refused = "Insufficient Authentication";
                return Err(RadioError::new(RadioErrorKind::NotBonded, refused));
            }
            let (notify, mut incoming) = mpsc::unbounded_channel();
            self.notify = Some(notify);
            Ok(stream::poll_fn(move |cx| incoming.poll_recv(cx)).boxed())
        })
    }

    fn mtu(&self) -> u16 {
        ATT_MTU
    }

    fn write<'a>(
        &'a mut self,
        bytes: &'a [u8],
        _kind: WriteKind,
    ) -> BoxFuture<'a, Result<(), RadioError>> {
        Box::pin(async move {
            if !self.up() {
                return Err(RadioError::new(RadioErrorKind::Other, "not connected"));
            }
            for &byte in bytes {
                let command = self.acc.push(byte).map(decode_host_frame);
                if let Some(Ok(Some(command))) = command {
                    self.take(&command);
                }
            }
            Ok(())
        })
    }

    fn is_connected(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { self.up() })
    }

    fn close(self: Box<Self>, _unsubscribe: bool) -> BoxFuture<'static, ()> {
        Box::pin(async move { self.bench.note(Did::Close) })
    }
}

fn ready() -> BridgeToHost {
    BridgeToHost::Ready(Ready {
        core: ReadyCore {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
            image: [0; 32],
            version: BRIDGE_VERSION,
            trial: Trial::Settled,
            uptime_ms: 1_000,
        },
        rest: Some(ReadyRest {
            fw_version: ShortStr::new(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            node_board: NodeBoard::NoCarrier,
            radio: None,
        }),
    })
}

/// The device's Bluetooth link with this host on it, `bonded` or not.
fn bluetooth(bonded: bool) -> BluetoothStatus {
    let central = Central { encrypted: true, bonded, mtu: ATT_MTU, phy: 2, interval_us: 30_000 };
    BluetoothStatus { bonds: 2, central: Some(central), ..BluetoothStatus::default() }
}

fn status(bonded: bool) -> BridgeToHost {
    BridgeToHost::Status {
        rx_count: 0,
        dropped_tx: 0,
        uptime_ms: 2_000,
        rx_oversize: 0,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool: ChannelPool::All,
        planner: PlanSettings::DEFAULT,
        scan: ScanMode::Stopped,
        ble: None,
        present: 0,
        sd: None,
        bluetooth: bluetooth(bonded),
        health: Default::default(),
    }
}

/// A pairing proved, which this host held `already` or made.
fn paired(already: bool) -> Paired {
    Paired { found: found(), status: bluetooth(true), already }
}

#[tokio::test(start_paused = true)]
async fn pair_pairs_and_proves_it_when_no_pairing_is_held() {
    let bench = Bench::new(Pairing::NotHeld, &[Ok(())], &[Answer::Bonded]);
    assert_eq!(bench.pair(false).await.expect("paired"), paired(false));
    let expected =
        [finding(), step(PairStep::Pairing(found())), vec![Did::Pair], proving(1)].concat();
    assert_eq!(bench.did(), expected);
}

#[tokio::test(start_paused = true)]
async fn pair_makes_no_pairing_and_removes_none_when_device_keeps_the_one_held() {
    let bench = Bench::new(Pairing::Held, &[], &[Answer::Bonded]);
    assert_eq!(bench.pair(false).await.expect("paired"), paired(true));
    let expected = [finding(), step(PairStep::Checking(found())), proving(1)].concat();
    assert_eq!(bench.did(), expected);
}

#[tokio::test(start_paused = true)]
async fn pair_pairs_again_when_device_refuses_the_pairing_held() {
    for refusal in [Answer::NotBonded, Answer::StaleBond, Answer::StatusUnbonded] {
        let bench = Bench::new(Pairing::Held, &[Ok(())], &[refusal, Answer::Bonded]);
        assert_eq!(bench.pair(false).await.expect("paired"), paired(false), "{refusal:?}");
        let expected = [
            finding(),
            step(PairStep::Checking(found())),
            proving(1),
            step(PairStep::Forgotten),
            vec![Did::Remove],
            finding(),
            step(PairStep::Pairing(found())),
            vec![Did::Pair],
            proving(1),
        ];
        assert_eq!(bench.did(), expected.concat(), "{refusal:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn pair_removes_the_pairing_held_unchecked_when_fresh() {
    let bench = Bench::new(Pairing::Held, &[Ok(())], &[Answer::Bonded]);
    assert_eq!(bench.pair(true).await.expect("paired"), paired(false));
    let expected = [
        step(PairStep::Removing(found())),
        vec![Did::Remove],
        finding(),
        step(PairStep::Pairing(found())),
        vec![Did::Pair],
        proving(1),
    ];
    assert_eq!(bench.did(), [finding(), expected.concat()].concat());
}

#[tokio::test(start_paused = true)]
async fn pair_removes_nothing_when_fresh_and_no_pairing_is_held() {
    let bench = Bench::new(Pairing::NotHeld, &[Ok(())], &[Answer::Bonded]);
    assert_eq!(bench.pair(true).await.expect("paired"), paired(false));
    let expected = [
        finding(),
        step(PairStep::NoneHeld(found())),
        step(PairStep::Pairing(found())),
        vec![Did::Pair],
        proving(1),
    ];
    assert_eq!(bench.did(), expected.concat());
}

#[tokio::test(start_paused = true)]
async fn pair_tries_once_and_removes_its_side_when_device_rejects_the_pairing() {
    let why = "AuthenticationCanceled".to_owned();
    let rejected = Err(PairerError::Rejected(why.clone()));
    let bench = Bench::new(Pairing::NotHeld, &[rejected], &[]);
    let failure = bench.pair(false).await.expect_err("rejected");
    let PairFailure::NotKept { found: device, refusal } = failure else { panic!("{failure:?}") };
    assert_eq!((device, refusal), (found(), Refusal::Rejected(why)));
    let expected =
        [finding(), step(PairStep::Pairing(found())), vec![Did::Pair, Did::Remove]].concat();
    assert_eq!(bench.did(), expected);
}

#[tokio::test(start_paused = true)]
async fn pair_removes_its_side_when_device_did_not_keep_the_pairing() {
    for refusal in [Answer::NotBonded, Answer::StaleBond, Answer::StatusUnbonded] {
        let bench = Bench::new(Pairing::NotHeld, &[Ok(())], &[refusal]);
        // What BlueZ answers for a device it stopped listing meanwhile changes nothing.
        bench.script().removes = Err(PairerError::Failed("DoesNotExist".to_owned()));
        let failure = bench.pair(false).await.expect_err("not kept");
        let kept = matches!(failure, PairFailure::NotKept { refusal: Refusal::Unbonded, .. });
        assert!(kept, "{refusal:?}: {failure:?}");
        let expected = [
            finding(),
            step(PairStep::Pairing(found())),
            vec![Did::Pair],
            proving(1),
            vec![Did::Remove],
        ];
        assert_eq!(bench.did(), expected.concat(), "{refusal:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn pair_removes_nothing_when_a_drop_only_may_mean_unbonded() {
    let answers = [Answer::Drops, Answer::Silent];
    for (pairing, pairs) in [(Pairing::Held, vec![]), (Pairing::NotHeld, vec![Ok(())])] {
        let bench = Bench::new(pairing, &pairs, &answers);
        let started = Instant::now();
        let failure = bench.pair(false).await.expect_err("unserved");
        assert!(matches!(failure, PairFailure::Unserved { dropped: true, .. }), "{failure:?}");
        assert_eq!(started.elapsed(), Duration::from_secs(40), "the proof's whole wait");
        let first = match pairing {
            Pairing::Held => step(PairStep::Checking(found())),
            _ => [step(PairStep::Pairing(found())), vec![Did::Pair]].concat(),
        };
        assert_eq!(bench.did(), [finding(), first, proving(2)].concat());
    }
}

#[tokio::test(start_paused = true)]
async fn pair_says_nothing_dropped_when_device_never_serves_this_host() {
    let bench = Bench::new(Pairing::Held, &[], &[Answer::Silent]);
    let failure = bench.pair(false).await.expect_err("unserved");
    assert!(matches!(failure, PairFailure::Unserved { dropped: false, .. }), "{failure:?}");
    assert!(!bench.did().contains(&Did::Remove));
}

#[tokio::test(start_paused = true)]
async fn pair_pairs_on_second_try_when_stack_first_does_not_reach_the_device() {
    let bench = Bench::new(Pairing::NotHeld, &[not_reached(), Ok(())], &[Answer::Bonded]);
    let started = Instant::now();
    assert_eq!(bench.pair(false).await.expect("paired"), paired(false));
    assert_eq!(started.elapsed(), Duration::from_secs(1), "the pause before the second try");
    let expected = [
        finding(),
        step(PairStep::Pairing(found())),
        vec![Did::Pair],
        step(PairStep::NotReached(found())),
        vec![Did::Pair],
        proving(1),
    ];
    assert_eq!(bench.did(), expected.concat());
}

#[tokio::test(start_paused = true)]
async fn pair_gives_up_and_removes_nothing_when_stack_never_reaches_the_device() {
    let bench = Bench::new(Pairing::NotHeld, &[not_reached(), not_reached(), Ok(())], &[]);
    let failure = bench.pair(false).await.expect_err("not reached");
    let PairFailure::CouldNotPair { why, .. } = failure else { panic!("{failure:?}") };
    assert_eq!(why, "ConnectionAttemptFailed: Page Timeout");
    let expected = [
        finding(),
        step(PairStep::Pairing(found())),
        vec![Did::Pair],
        step(PairStep::NotReached(found())),
        vec![Did::Pair],
    ];
    assert_eq!(bench.did(), expected.concat());
}

#[tokio::test(start_paused = true)]
async fn pair_tries_once_and_removes_nothing_when_the_pairing_fails_otherwise() {
    let failed = Err(PairerError::Failed("InProgress: In Progress".to_owned()));
    let bench = Bench::new(Pairing::NotHeld, &[failed, Ok(())], &[]);
    let failure = bench.pair(false).await.expect_err("failed");
    assert!(matches!(failure, PairFailure::CouldNotPair { .. }), "{failure:?}");
    let expected = [finding(), step(PairStep::Pairing(found())), vec![Did::Pair]].concat();
    assert_eq!(bench.did(), expected);
}

#[tokio::test(start_paused = true)]
async fn pair_says_the_stack_is_unavailable_when_it_stops_answering() {
    let gone = PairerError::Unavailable("no bus".to_owned());
    let bench = Bench::new(Pairing::NotHeld, &[Err(gone.clone())], &[]);
    let failure = bench.pair(false).await.expect_err("unavailable");
    assert!(matches!(&failure, PairFailure::Unavailable(why) if why == "no bus"), "{failure:?}");

    let bench = Bench::new(Pairing::Held, &[], &[]);
    bench.script().removes = Err(gone);
    let failure = bench.pair(true).await.expect_err("unavailable");
    assert!(matches!(&failure, PairFailure::Unavailable(why) if why == "no bus"), "{failure:?}");
}

#[tokio::test(start_paused = true)]
async fn pair_stops_when_the_pairing_held_cannot_be_removed() {
    let bench = Bench::new(Pairing::Held, &[], &[]);
    bench.script().removes = Err(PairerError::Failed("NotReady: ".to_owned()));
    let failure = bench.pair(true).await.expect_err("not removed");
    assert!(matches!(&failure, PairFailure::Stack(why) if why == "NotReady: "), "{failure:?}");
    let expected = [finding(), step(PairStep::Removing(found())), vec![Did::Remove]].concat();
    assert_eq!(bench.did(), expected);
}

/// The other device is the one a scan hears once the pairing is removed. The stack's calls assert
/// that they name the first.
#[tokio::test(start_paused = true)]
async fn pair_touches_no_other_device_when_the_one_whose_pairing_it_removed_is_gone() {
    for (fresh, answers) in [(true, vec![]), (false, vec![Answer::StaleBond])] {
        let bench = Bench::new(Pairing::Held, &[], &answers);
        bench.script().after_removal = Some(vec![sighting("02:00:5E:10:A1:B2", [0xA1, 0xB0])]);
        let failure = bench.pair_with(None, fresh).await.expect_err("it is gone");
        let PairFailure::NotFound(TransportError::NotFound { bridge, .. }) = failure else {
            panic!("{failure:?}")
        };
        assert_eq!(bridge.as_deref(), Some("44:C0"));
        let removing = if fresh {
            step(PairStep::Removing(found()))
        } else {
            let checking = step(PairStep::Checking(found()));
            [checking, proving(1), step(PairStep::Forgotten)].concat()
        };
        let expected = [finding(), removing, vec![Did::Remove, Did::Radio, Did::Scan]].concat();
        assert_eq!(bench.did(), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn pair_stops_when_the_stack_still_holds_the_pairing_it_removed() {
    for (fresh, answers) in [(true, vec![]), (false, vec![Answer::StaleBond])] {
        let bench = Bench::new(Pairing::Held, &[], &answers);
        bench.script().keeps_removed = true;
        let failure = bench.pair(fresh).await.expect_err("still held");
        let PairFailure::Stack(why) = failure else { panic!("{failure:?}") };
        assert_eq!(why, "the pairing with device 44:C0 is still held after it was removed");
        assert!(!bench.did().contains(&Did::Pair));
    }
}

#[tokio::test(start_paused = true)]
async fn pair_finds_no_device_when_none_advertises() {
    let bench = Bench::new(Pairing::NotHeld, &[], &[]);
    bench.script().in_range.clear();
    let failure = bench.pair(false).await.expect_err("nothing advertises");
    assert!(
        matches!(failure, PairFailure::NotFound(TransportError::NotFound { .. })),
        "{failure:?}"
    );
    assert_eq!(bench.did(), [Did::Radio, Did::Scan]);
}

#[tokio::test(start_paused = true)]
async fn pair_takes_no_device_when_several_advertise_and_none_is_named() {
    let bench = Bench::new(Pairing::NotHeld, &[], &[]);
    bench.script().in_range.push(sighting("02:00:5E:10:A1:B2", [0xA1, 0xB0]));
    let failure = bench.pair_with(None, false).await.expect_err("several advertise");
    let PairFailure::NotFound(TransportError::SeveralAdvertising { bridges }) = failure else {
        panic!("{failure:?}")
    };
    assert_eq!(bridges, "44:C0, A1:B0");
    assert_eq!(bench.did(), [Did::Radio, Did::Scan]);
}

#[tokio::test(start_paused = true)]
async fn pair_says_device_is_not_listed_when_the_stack_does_not_know_it() {
    let bench = Bench::new(Pairing::Unlisted, &[], &[]);
    let failure = bench.pair(false).await.expect_err("not listed");
    assert!(matches!(&failure, PairFailure::NotListed(d) if *d == found()), "{failure:?}");
    assert_eq!(bench.did(), finding());
}

#[tokio::test(start_paused = true)]
async fn pair_removes_nothing_when_the_proof_itself_fails() {
    for (pairing, held) in [(Pairing::Held, true), (Pairing::NotHeld, false)] {
        let bench = Bench::new(pairing, &[Ok(())], &[Answer::DropsAtStatus]);
        let failure = bench.pair(false).await.expect_err("no status");
        let PairFailure::Unproved { held: checking, error: LinkError::Down(_), .. } = &failure
        else {
            panic!("{failure:?}")
        };
        assert_eq!(*checking, held);
        assert!(!bench.did().contains(&Did::Remove));
    }
}

#[tokio::test(start_paused = true)]
async fn pair_hands_over_a_fault_when_device_reports_one_during_the_proof() {
    let bench = Bench::new(Pairing::Held, &[], &[Answer::BondedWithFault]);
    assert_eq!(bench.pair(false).await.expect("paired"), paired(true));
    let fault = Did::Step(PairStep::Fault(FAULT.to_owned()));
    let did = bench.did();
    let at = did.iter().position(|did| *did == fault).expect("handed over");
    assert_eq!(did[at + 1..], [Did::Close]);
}

#[tokio::test(start_paused = true)]
async fn pair_leaves_no_link_running_when_it_is_dropped_during_the_proof() {
    let bench = Bench::new(Pairing::Held, &[], &[Answer::Silent]);
    let dropped = tokio::time::timeout(Duration::from_secs(5), bench.pair(false)).await;
    assert!(dropped.is_err(), "the proof still waits");
    assert_eq!(bench.did().last(), Some(&Did::Connect), "a link is up");
    // Longer than the transport waits between tries, so one still running would connect again.
    tokio::time::sleep(Duration::from_secs(60)).await;
    let expected = [finding(), step(PairStep::Checking(found())), proving(1)].concat();
    assert_eq!(bench.did(), expected);
}
