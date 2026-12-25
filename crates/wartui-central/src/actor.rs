//! The thread's side: TrouBLE's stack, and the one task that runs it and answers the handle.
//!
//! Everything here is one task, so each wake polls the stack's runner first and then whatever the
//! handle asked for. Nothing in it may block, and nothing it awaits may wait on the driver.

use std::cell::Cell;
use std::collections::VecDeque;
use std::convert::Infallible;
use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::time::Duration;

use bt_hci::cmd::le::LeCreateConnCancel;
use bt_hci::controller::ExternalController;
use bt_hci::param::LeAdvReportsIter;
use bt_hci_transport::{PacketToController, PacketToHost, ReadHciError, Transport as Hci};
use embassy_time::Duration as Ticks;
use embedded_io::ErrorType;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use trouble_host::connection::{ConnectConfig, RequestedConnParams, ScanConfig};
use trouble_host::gatt::GattClient;
use trouble_host::prelude::{Central, DefaultPacketPool, EventHandler};
use trouble_host::{Address, BleHostError, Error, HostResources, IoCapabilities, Stack};
use wartui_bridge::pipe::{Connected, RadioError, Sighting};
use wartui_proto::mac::Mac;

use crate::link::{self, Facts};
use crate::radio::{Command, PairError, Reply, Seat, Shared};
use crate::scan::{For, Scan};
use crate::{BondStore, advert, error};

/// Bluetooth commands in flight at once.
const COMMANDS: usize = 10;
/// L2CAP channels beside the fixed ones. The link uses none.
const CHANNELS: usize = 1;

pub(crate) type Controller<T> = ExternalController<Shareable<T>, COMMANDS>;
pub(crate) type Pool = DefaultPacketPool;
pub(crate) type Host<'r, T> = Stack<'r, Controller<T>, Pool>;
pub(crate) type Connection<'a> = trouble_host::connection::Connection<'a, Pool>;
/// The const is the most services one discovery returns, and there is one to find.
pub(crate) type Client<'a, T> = GattClient<'a, Controller<T>, Pool, 4>;

/// Listening without a gap, at the pace the scan was benched.
const SCAN_WINDOW: Ticks = Ticks::from_millis(60);
/// What a [`Listening`](crate::Listening) scans while a link is up: half of the time, in pieces the
/// link's connection events fit between.
const LISTEN_WINDOW: Ticks = Ticks::from_millis(30);
const LISTEN_INTERVAL: Ticks = Ticks::from_millis(60);
/// How long a listener waits after a scan that did not start.
const LISTEN_AGAIN: Duration = Duration::from_secs(5);
/// How long a device that vanished holds the link. The C6 asks for the same.
const SUPERVISION_TIMEOUT: Ticks = Ticks::from_secs(4);
/// The link's parameters. TrouBLE's own are an 80 ms interval, which holds the stream to a third
/// of this.
const CONNECT_PARAMS: RequestedConnParams = RequestedConnParams {
    min_connection_interval: Ticks::from_millis(15),
    max_connection_interval: Ticks::from_millis(30),
    max_latency: 0,
    min_event_length: Ticks::from_ticks(0),
    max_event_length: Ticks::from_ticks(0),
    supervision_timeout: SUPERVISION_TIMEOUT,
};
/// How long a pairing waits for the device to be heard and connect.
const PAIR_REACH_WITHIN: Duration = Duration::from_secs(10);
/// How long a controller may take to give up a connection it is making.
const CANCEL_WITHIN: Duration = Duration::from_secs(2);
/// How long between two cancels. One sent before the connection was asked for is refused.
const CANCEL_AGAIN: Duration = Duration::from_millis(20);

/// How long the controller may take to start a scan, and to stop one. The driver allows a start
/// 5 s, and one may have the scan before it to stop first.
pub(crate) const SCAN_WITHIN: Duration = Duration::from_secs(2);
/// How long a link's encryption or pairing is seen through once its caller gave it up. Past the
/// supervision timeout, so the link of a device that went away has ended by itself.
const SEE_THROUGH_WITHIN: Duration = Duration::from_secs(5);
/// The longest [`CentralRadio::stop`](crate::CentralRadio::stop) takes: past the slowest orderly
/// close, which sees a link's work through, unsubscribes, hangs up and stops a scan. What is still
/// open then is dropped. A caller that gives up sooner leaves the adapter in use.
pub const STOP_WITHIN: Duration = SEE_THROUGH_WITHIN
    .saturating_add(link::UNSUBSCRIBE_WITHIN)
    .saturating_add(link::HANG_UP_WITHIN)
    .saturating_add(SCAN_WITHIN);
const _: () = assert!(SEE_THROUGH_WITHIN.as_millis() > SUPERVISION_TIMEOUT.as_millis() as u128);

/// An HCI transport a [`CentralRadio`](crate::CentralRadio) can run on.
pub trait Transport:
    Hci<Error: From<ReadHciError<Infallible>> + Send> + Send + Sync + 'static
{
}

impl<T> Transport for T where
    T: Hci<Error: From<ReadHciError<Infallible>> + Send> + Send + Sync + 'static
{
}

/// The caller's transport, which it keeps its own handle on.
///
/// **A read gives the rest of the task a turn first.** TrouBLE's receive loop reads for as long as
/// packets are ready, and drops one that finds its queue full (the [crate docs](crate)). With the
/// turn, everything behind that loop has emptied the queues before each packet is added.
pub(crate) struct Shareable<T>(Arc<T>);

impl<T: ErrorType> ErrorType for Shareable<T> {
    type Error = T::Error;
}

impl<T: Hci> Hci for Shareable<T> {
    async fn read<'a, P: PacketToHost<'a>>(&self, rx: &'a mut [u8]) -> Result<P, Self::Error> {
        embassy_futures::yield_now().await;
        self.0.read(rx).await
    }

    fn write<P: PacketToController>(
        &self,
        tx: &P,
    ) -> impl Future<Output = Result<(), Self::Error>> {
        self.0.write(tx)
    }
}

/// Run the stack over `transport` until the handle stops it or the adapter fails. The transport
/// is dropped before `seat` says the radio has finished.
pub(crate) fn run<T: Transport>(seat: Seat, transport: Arc<T>) {
    match tokio::runtime::Builder::new_current_thread().enable_time().build() {
        Ok(runtime) => runtime.block_on(Box::pin(async {
            serve(seat, transport).await;
            // TrouBLE leaves a timer years out in embassy's queue, which is one to a process and
            // has no cancel. Enough of them fill it, and the live tasks then wake each other
            // without end. The queue keeps one timer to a waker, the earlier, so one already due
            // on this waker takes it out.
            embassy_time::Timer::at(embassy_time::Instant::MIN).await;
        })),
        Err(error) => seat.shared.end(error::other(format!("no Bluetooth runtime: {error}"))),
    }
}

/// What [`run`] runs.
async fn serve<T: Transport>(seat: Seat, transport: Arc<T>) {
    // The first two go last, in this order's reverse, once `host` has dropped the transport.
    let Seat { finished: _finished, over: _over, shared, bonds, commands, mut stopping } = seat;
    let overdue = async {
        // It fails once the handle is dropped, which asks for the same.
        let _ = stopping.wait_for(|stopping| *stopping).await;
        tokio::time::sleep(STOP_WITHIN).await;
    };
    tokio::select! {
        biased;
        () = host(transport, &shared, bonds, commands) => {}
        // Whatever the stack waits on is dropped with it, so the adapter is given back.
        () = overdue => tracing::warn!("the Bluetooth radio did not stop in time"),
    }
}

async fn host<T: Transport>(
    transport: Arc<T>,
    shared: &Arc<Shared>,
    bonds: BondStore,
    commands: mpsc::UnboundedReceiver<Command>,
) {
    let mut resources = Box::new(HostResources::<Pool, 1, CHANNELS>::new());
    // No random address, so the central is known by the controller's public one.
    let stack = trouble_host::new(Controller::new(Shareable(transport)), &mut resources)
        .set_io_capabilities(IoCapabilities::NoInputNoOutput)
        .build();
    let mut runner = stack.runner();
    let reports = Reports(Arc::clone(shared));
    let running = async {
        let ended = runner.run_with_handler(&reports).await;
        // Before the actor is dropped, so each call it leaves unanswered reads why.
        shared.end(match ended {
            Ok(()) => error::other("the Bluetooth host ended"),
            Err(error) => error::stopped(&error),
        });
    };
    let mut actor = Actor {
        stack: &stack,
        central: stack.central(),
        shared: Arc::clone(shared),
        bonds,
        commands,
        parked: VecDeque::new(),
        scan: Scan::new(&stack),
        listener: Wanted { held: shared.wanted(), after: None, failing: false },
    };
    tokio::select! {
        biased;
        () = running => {}
        () = actor.serve() => {}
    }
}

/// Hands each advertising report to whoever the scan under way is for.
struct Reports(Arc<Shared>);

impl EventHandler for Reports {
    fn on_adv_reports(&self, reports: LeAdvReportsIter<'_>) {
        if let Some(hear) = self.0.listener() {
            reports.flatten().filter_map(|report| advert::advert(&report)).for_each(|a| hear(a));
            return;
        }
        for report in reports.flatten() {
            if let Some((peer, sighting)) =
                advert::sighting(report.addr_kind, &report.addr, report.data)
            {
                self.0.hear(peer, sighting);
            }
        }
    }
}

pub(crate) struct Actor<'a, 'r, T: Transport> {
    stack: &'a Host<'r, T>,
    central: Central<'a, Controller<T>, Pool>,
    shared: Arc<Shared>,
    bonds: BondStore,
    commands: mpsc::UnboundedReceiver<Command>,
    /// What waits for the connection being made, or for the link that is closing.
    parked: VecDeque<Command>,
    scan: Scan<'a, 'r, T>,
    listener: Wanted,
}

/// What a listener's scan goes by.
struct Wanted {
    /// Whether a [`Listening`](crate::Listening) is held.
    held: watch::Receiver<bool>,
    /// When a scan may be tried again, after one that did not start.
    after: Option<Instant>,
    /// Whether the last one did not start, which is logged once.
    failing: bool,
}

/// What only an idle radio does.
enum Next {
    Connect { peer: Mac, reply: Reply<Connected> },
    Pair { peer: Mac, reply: Reply<(), PairError> },
    Stop,
}

/// Why a call in progress was given up.
enum GivenUp {
    /// Its caller dropped it.
    Dropped,
    /// The handle abandoned it, and waits for that.
    Abandoned(oneshot::Sender<()>),
    /// The radio is stopping.
    Stopping,
}

/// Why no connection was made.
enum Unmade {
    GivenUp(GivenUp),
    NotReached,
    /// The controller gave the connection up by itself, with no link made.
    NoLink(RadioError),
    Failed(RadioError),
}

fn busy() -> RadioError {
    error::other("the Bluetooth radio is busy with another link")
}

impl<'a, 'r, T: Transport> Actor<'a, 'r, T> {
    async fn serve(&mut self) {
        loop {
            let stopping = match self.attend(None).await {
                Next::Connect { peer, reply } => self.connect(peer, reply).await,
                Next::Pair { peer, reply } => self.pair(peer, reply).await,
                Next::Stop => true,
            };
            if stopping {
                break;
            }
        }
        self.end_scan().await;
    }

    /// Answer the handle until it asks for what only an idle radio does. While a link is up,
    /// `closing` says whether it is ending: a connect then waits for that, and is refused
    /// otherwise.
    async fn attend(&mut self, closing: Option<&Cell<bool>>) -> Next {
        loop {
            let parked = match closing {
                None => self.parked.pop_front(),
                Some(_) => {
                    let scan = self.parked.iter().position(|c| matches!(c, Command::Scan { .. }));
                    scan.and_then(|at| self.parked.remove(at))
                }
            };
            let command = match parked {
                Some(command) => Some(command),
                None => {
                    let tending = tend(&mut self.scan, &self.shared, &mut self.listener, closing);
                    tokio::select! {
                        biased;
                        command = self.commands.recv() => command,
                        never = tending => match never {},
                    }
                }
            };
            match command {
                None | Some(Command::Stop) => return Next::Stop,
                Some(Command::Scan { sightings, reply }) => self.start_scan(sightings, reply).await,
                Some(Command::StopScan { done }) => {
                    if matches!(self.scan.is_for(), Some(For::Driver(_))) {
                        self.end_scan().await;
                    }
                    let _ = done.send(());
                }
                Some(Command::Abandon { peer, done }) => {
                    self.parked
                        .retain(|c| !matches!(c, Command::Connect { peer: p, .. } if *p == peer));
                    let _ = done.send(());
                }
                Some(command @ (Command::Connect { .. } | Command::Pair { .. })) => match closing {
                    Some(closing) if closing.get() => self.parked.push_back(command),
                    Some(_) => refuse(command),
                    None => match command {
                        Command::Connect { peer, reply } if !reply.is_closed() => {
                            return Next::Connect { peer, reply };
                        }
                        Command::Pair { peer, reply } if !reply.is_closed() => {
                            return Next::Pair { peer, reply };
                        }
                        // Its caller gave up while it waited.
                        _ => {}
                    },
                },
            }
        }
    }

    async fn start_scan(&mut self, sightings: mpsc::Sender<Sighting>, reply: Reply<()>) {
        self.end_scan().await;
        // Before the scan starts, so its first report has somewhere to go.
        self.shared.begin_scan(sightings.clone());
        let started = self.scan.start(For::Driver(sightings), SCAN_WINDOW, SCAN_WINDOW).await;
        if started.is_err() {
            self.shared.end_scan();
        }
        let _ = reply.send(started);
    }

    /// End the scan under way, whoever it is for: the stream first, then the controller's, which
    /// refuses a connect while it scans.
    async fn end_scan(&mut self) {
        self.shared.end_scan();
        self.shared.listens(false);
        self.scan.stop().await;
    }

    /// Connect to `peer`, hand the link over and hold it until it ends. Whether the radio is
    /// stopping.
    async fn connect(&mut self, peer: Mac, mut reply: Reply<Connected>) -> bool {
        self.end_scan().await;
        let bonded = match self.load_bond(Some(&peer)) {
            Ok(bonded) => bonded,
            Err(error) => {
                let _ = reply.send(Err(error));
                return false;
            }
        };
        let connection = match self.reach(peer, None, reply.closed()).await {
            Ok(connection) => connection,
            Err(Unmade::GivenUp(given_up)) => return given_up.settle(),
            Err(Unmade::NotReached) => {
                let _ = reply.send(Err(error::other("the device was not reached in time")));
                return false;
            }
            Err(Unmade::NoLink(error) | Unmade::Failed(error)) => {
                let _ = reply.send(Err(error));
                return false;
            }
        };
        let mut facts = Facts::default();
        let secured = see_through(
            link::secure(self.stack, &connection, bonded, &mut facts),
            given_up(&mut self.commands, &mut self.parked, peer, reply.closed()),
        )
        .await;
        let client = match secured {
            Ok(Ok(client)) => client,
            Ok(Err(error)) => {
                let _ = reply.send(Err(error));
                return false;
            }
            Err((_, given_up)) => {
                link::hang_up(&connection, &mut facts).await;
                return given_up.settle();
            }
        };
        let (held, link) = link::Held::new(&connection, &self.shared);
        // A caller that gave up meanwhile drops the link with the answer, which ends it at once.
        let _ = reply.send(Ok(Connected { connection: Box::new(link), made: true }));
        let closing = Cell::new(false);
        let stack = self.stack;
        let stopping = held
            .serve(stack, &connection, client, bonded, &closing, async {
                // Returns only to stop: a connect is parked or refused while the link is up.
                while !matches!(self.attend(Some(&closing)).await, Next::Stop) {}
            })
            .await;
        // A listener's scan goes with the link. The driver's own goes on.
        if matches!(self.scan.is_for(), Some(For::Listener)) {
            self.end_scan().await;
        }
        stopping
    }

    /// Pair with `peer` and keep the bond. Whether the radio is stopping.
    async fn pair(&mut self, peer: Mac, mut reply: Reply<(), PairError>) -> bool {
        self.end_scan().await;
        // The stack would resume a bond it holds. The store keeps it until this one replaces it.
        if let Err(error) = self.load_bond(None) {
            let _ = reply.send(Err(error.into()));
            return false;
        }
        let connection = match self.reach(peer, Some(PAIR_REACH_WITHIN), reply.closed()).await {
            Ok(connection) => connection,
            Err(Unmade::GivenUp(given_up)) => return given_up.settle(),
            Err(Unmade::NotReached | Unmade::NoLink(_)) => {
                let _ = reply.send(Err(PairError::NotReached));
                return false;
            }
            Err(Unmade::Failed(error)) => {
                let _ = reply.send(Err(error.into()));
                return false;
            }
        };
        let mut facts = Facts::default();
        let paired = see_through(
            link::pair(self.stack, &connection, &mut facts),
            given_up(&mut self.commands, &mut self.parked, peer, reply.closed()),
        )
        .await;
        let (paired, given_up) = match paired {
            Ok(paired) => (Some(paired), None),
            Err((paired, given_up)) => (paired, Some(given_up)),
        };
        // Given up or not: the device holds the bond, and may have replaced the one held here.
        let saved = paired.map(|paired| {
            let saved = self.bonds.insert(&advert::key(&peer), paired?);
            saved.map_err(|error| PairError::NotSaved(error.to_string()))
        });
        link::hang_up(&connection, &mut facts).await;
        if let Some(given_up) = given_up {
            if let Some(Err(error @ PairError::NotSaved(_))) = saved {
                tracing::warn!(%error, "a pairing that was given up succeeded");
            }
            return given_up.settle();
        }
        if let Some(saved) = saved {
            let _ = reply.send(saved.map_err(|error| facts.pairing_ended(error)));
        }
        false
    }

    /// Leave the stack holding `peer`'s bond alone, or none, and say whether it holds one. One at
    /// a time, since the store holds any number and the stack few.
    fn load_bond(&self, peer: Option<&Mac>) -> Result<bool, RadioError> {
        let wanted = peer.and_then(|peer| self.bonds.get(&advert::key(peer))).map(|bond| bond.0);
        let (held, others) = self.stack.with_bond_information(|bonds| {
            let (held, others): (Vec<_>, Vec<_>) =
                bonds.iter().partition(|&bond| Some(bond) == wanted.as_ref());
            (!held.is_empty(), others.into_iter().map(|bond| bond.identity).collect::<Vec<_>>())
        });
        for identity in others {
            let _ = self.stack.remove_bond_information(identity);
        }
        let Some(bond) = wanted else { return Ok(false) };
        if !held {
            let added = self.stack.add_bond_information(bond);
            added.map_err(|error| error::other(error::host(&error)))?;
        }
        Ok(true)
    }

    /// Connect to `peer` alone, for `within` if it is given. Given up, the controller has let go
    /// of it by the time this returns.
    async fn reach(
        &mut self,
        peer: Mac,
        within: Option<Duration>,
        dropped: impl Future<Output = ()>,
    ) -> Result<Connection<'a>, Unmade> {
        let target = [advert::address(&peer)];
        let config = config(&target);
        let mut connecting = pin!(self.central.connect(&config));
        let late = async {
            match within {
                Some(within) => tokio::time::sleep(within).await,
                None => std::future::pending().await,
            }
        };
        let unmade = tokio::select! {
            biased;
            made = &mut connecting => {
                return made.map_err(|error| match error {
                    // What TrouBLE makes of a Connection Complete with a failed status, which it
                    // drops.
                    BleHostError::BleHost(Error::Timeout) => Unmade::NoLink(error::radio(&error)),
                    error => Unmade::Failed(error::radio(&error)),
                });
            }
            given_up = given_up(&mut self.commands, &mut self.parked, peer, dropped) => {
                Unmade::GivenUp(given_up)
            }
            () = late => Unmade::NotReached,
        };
        if let Some(connection) = cancel(self.stack, connecting).await {
            link::hang_up(&connection, &mut Facts::default()).await;
        }
        Err(unmade)
    }
}

/// Look after the scan under way while nothing is asked: end the driver's once it let go of the
/// stream, and while a link is up and not `closing`, run one for a listener that wants it.
///
/// It may be dropped at any point and called again. What it had begun is in `scan`.
async fn tend<T: Transport>(
    scan: &mut Scan<'_, '_, T>,
    shared: &Shared,
    listener: &mut Wanted,
    closing: Option<&Cell<bool>>,
) -> Infallible {
    loop {
        // A stop whose caller was dropped.
        if scan.is_stopping() {
            scan.stop().await;
        }
        match scan.is_for() {
            Some(For::Driver(sightings)) => {
                sightings.closed().await;
                shared.end_scan();
                scan.stop().await;
            }
            Some(For::Listener) => match scan.started().await {
                Ok(()) => {
                    listener.failing = false;
                    shared.listens(true);
                    listener.until(false).await;
                    shared.listens(false);
                    scan.stop().await;
                }
                Err(error) => listener.put_off(&error),
            },
            None => {
                listener.until(true).await;
                if let Some(after) = listener.after {
                    tokio::time::sleep_until(after).await;
                    listener.after = None;
                    // It may have been let go of meanwhile.
                    continue;
                }
                if closing.is_none_or(Cell::get) {
                    std::future::pending::<()>().await;
                }
                let started = scan.start(For::Listener, LISTEN_INTERVAL, LISTEN_WINDOW).await;
                if let Err(error) = started {
                    listener.put_off(&error);
                }
            }
        }
    }
}

impl Wanted {
    /// Wait until a listener is `held` or not.
    async fn until(&mut self, held: bool) {
        if self.held.wait_for(|&now| now == held).await.is_err() {
            // `Shared` tells it, and the thread holds that for as long as it runs.
            std::future::pending::<()>().await;
        }
    }

    /// A scan did not start for `error`, so the next is tried after a pause.
    fn put_off(&mut self, error: &RadioError) {
        if !self.failing {
            tracing::warn!(%error, "the Bluetooth adapter did not start a scan beside the link");
        }
        self.failing = true;
        self.after = Some(Instant::now() + LISTEN_AGAIN);
    }
}

/// Run `work` on a link to its end. Given up, it is still run for up to [`SEE_THROUGH_WITHIN`],
/// and what it came to is returned beside why.
///
/// Hanging up at once would end the radio: an encryption still under way then finishes on a link
/// TrouBLE no longer finds, and that ends its runner (the [crate docs](crate)). A command sent
/// meanwhile waits in the channel.
async fn see_through<T>(
    work: impl Future<Output = T>,
    given_up: impl Future<Output = GivenUp>,
) -> Result<T, (Option<T>, GivenUp)> {
    let mut work = pin!(work);
    let given_up = tokio::select! {
        biased;
        done = &mut work => return Ok(done),
        given_up = given_up => given_up,
    };
    Err((tokio::time::timeout(SEE_THROUGH_WITHIN, work).await.ok(), given_up))
}

impl GivenUp {
    /// Tell a handle that waits, and say whether the radio is stopping.
    fn settle(self) -> bool {
        if let Self::Abandoned(done) = self {
            let _ = done.send(());
            return false;
        }
        matches!(self, Self::Stopping)
    }
}

fn config<'t>(target: &'t [Address; 1]) -> ConnectConfig<'t> {
    ConnectConfig {
        scan_config: ScanConfig {
            filter_accept_list: target,
            interval: SCAN_WINDOW,
            window: SCAN_WINDOW,
            ..ScanConfig::default()
        },
        connect_params: CONNECT_PARAMS,
    }
}

/// Cancel the connection `connecting` makes, and return the one that came up first, if it did.
///
/// The future is run to its end and not dropped. Dropped, TrouBLE cancels too, but a connection
/// that came up in the same moment stays in its one slot with nothing to accept or end it.
async fn cancel<'a, T: Transport>(
    stack: &Host<'_, T>,
    mut connecting: Pin<&mut impl Future<Output = Result<Connection<'a>, BleHostError<T::Error>>>>,
) -> Option<Connection<'a>> {
    let ended = async {
        loop {
            let cancelling = async {
                let _ = stack.command(LeCreateConnCancel::new()).await;
                tokio::time::sleep(CANCEL_AGAIN).await;
            };
            tokio::select! {
                biased;
                made = &mut connecting => return made.ok(),
                () = cancelling => {}
            }
        }
    };
    tokio::time::timeout(CANCEL_WITHIN, ended).await.unwrap_or_else(|_| {
        tracing::warn!("the Bluetooth adapter did not give up a connection it was making");
        None
    })
}

/// Wait until the call on `peer` is given up: `dropped` resolves, the handle abandons it, or the
/// radio stops. Other commands are refused or parked, so none waits behind it unread.
async fn given_up(
    commands: &mut mpsc::UnboundedReceiver<Command>,
    parked: &mut VecDeque<Command>,
    peer: Mac,
    dropped: impl Future<Output = ()>,
) -> GivenUp {
    let mut dropped = pin!(dropped);
    loop {
        // The drop first: a caller that dropped one connect and asked for another is not busy.
        let command = tokio::select! {
            biased;
            () = &mut dropped => return GivenUp::Dropped,
            command = commands.recv() => command,
        };
        match command {
            None | Some(Command::Stop) => return GivenUp::Stopping,
            Some(Command::Abandon { peer: abandoned, done }) if abandoned == peer => {
                return GivenUp::Abandoned(done);
            }
            Some(Command::Abandon { done, .. }) => {
                let _ = done.send(());
            }
            Some(Command::StopScan { done }) => {
                parked.retain(|command| !matches!(command, Command::Scan { .. }));
                let _ = done.send(());
            }
            Some(scan @ Command::Scan { .. }) => parked.push_back(scan),
            Some(command @ (Command::Connect { .. } | Command::Pair { .. })) => refuse(command),
        }
    }
}

/// Fail a connect or a pairing that another link is in the way of.
fn refuse(command: Command) {
    match command {
        Command::Connect { reply, .. } => drop(reply.send(Err(busy()))),
        Command::Pair { reply, .. } => drop(reply.send(Err(busy().into()))),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
