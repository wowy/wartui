//! The wartui-carrier: which one the P4 sits on, and its nodes' power, through the carrier's
//! I/O expander at 0x20 on I2C0 (`docs/node-bus.md` § "On the carrier board").
//!
//! **The board is read before the node buses are built**, because it picks the CS pins they
//! drive. [`detect`] runs blocking on the bus `main` brought up for the GPS. No answer at the
//! expander's address is no carrier: an `Error`, and no slot driven. Otherwise
//! `wartui_proto::carrier` decides from the registers, and [`detect`] does the I2C around it,
//! each transaction bounded by [`TRANSACTION_TIMEOUT_MS`]:
//!
//! - **warm**, a P4 reset under running nodes: nodes on stay on, and those with their output low
//!   are powered;
//! - **cold**: every port an input, the outputs low, then only the node ports outputs, and every
//!   node powered;
//! - **broken**, inputs naming no carrier: an `Error`, nothing powered and no slot driven.
//!
//! An expander that answers and then fails is an `Error` too, and leaves power control lost: a
//! power-cycle and a restart of every node answer `Failed`. The board is then the one the
//! registers named, or, when none had, the fourteen with no slot driven, which broken also
//! reports: a carrier is there, so its fan runs. A fault goes with every announcement, as the GPS
//! fault does, and so does a `Log` line naming a carrier that came up and what it powered at boot.
//!
//! **[`run`] raises the node ports that are off one after another, [`START_GAP`] apart**
//! ([`raise`]), at a boot and in every restart. Raised in one write, several nodes brown out and
//! reset as they start, on a steady supply too, and raising one bus and then the other does not
//! cure it (`docs/deaf-calibration-findings.md`). So do not join the writes, on a 10-node board
//! either: the gap allows for a weaker supply than the bench's. It does not keep the calibrations
//! apart. The radios still start close enough together to spoil each other's, and
//! `src/calibrate.rs` has the nodes calibrate again, one at a time, after any boot. Then [`run`]
//! serves power-cycle requests forever, one at a time: output low, [`POWER_OFF`], output high, and
//! `PowerCycled` once the node is powered again. Requests wait in a bitmask in [`Power`], so a
//! request for a slot already waiting or cycling joins that cycle and is answered once. The host
//! reader answers at once what needs no expander: `NoCarrier` with no carrier, `NotDriven` for a
//! slot the board does not drive, and `Failed` once control is lost.
//!
//! **A write that fails leaves its node and those after it off**, and the nodes before it on. The
//! same write is tried until it lands, so no node is skipped, and then the rest follow. The fault
//! [`UNPOWERED`] is set from the first failure until every node is powered. Each [`WRITE_TRIES`]
//! that fail answer `Failed` to every power-cycle waiting and to a host that asked for a restart,
//! once.
//!
//! **[`run`] restarts every node** ([`restart`]) after a lost node supply, after a dip in it, and
//! when the host asks. A supply that goes takes some nodes down and may leave others running on
//! what it had left. The restart gives every node a clean power-on, and calibrates them in one
//! sequence.
//!
//! **The P4 cannot sense the supply.** It stays up on its own USB-C while the carrier's node supply
//! is out, and the expander, on the P4's 3V3, keeps every node port high. Its sign is every present
//! node dropping at once, two or more, which `wartui_proto::carrier::DropWatch` decides from each
//! presence change. One node alone looks like a crash or a node pulled from its socket.
//!
//! **The reboot that ends an update can drop every node at once too.** So while nodes take one, and
//! for about a minute after its last record ([`updating`]), [`run`] leaves the ports alone on such
//! a drop and gives any node [`ANSWER_WAIT`] to come back ([`answered`]). When one does, it was the
//! reboot, and nothing is logged or counted. When none does, the supply is taken as out. One that
//! was lost and came back meanwhile restarted its nodes together, which reads as a dip.
//!
//! **A short dip restarts nodes without every one dropping**: some ride it out, or they are back
//! before the bus counts them absent. Its sign is in their heartbeats, two nodes restarted from
//! lost power close together, which `wartui_proto::carrier::DipWatch` decides. It is told of each
//! port switched on, so a restart the P4 made does not count. It reports at most one dip a minute,
//! so a weak supply cannot keep the fleet down, and keeps one that comes sooner until the minute is
//! over. It also keeps one while nodes take an update, and for about a minute after the last update
//! record ([`updating`]), so no node loses power as it writes its flash or boots the new image. The
//! host's own request does not wait. A restart for any other
//! reason settles a kept dip, since every node then starts again. So does a supply taken as out,
//! whose return starts them ([`expect_return`]).
//!
//! **The host asks with `RestartNodes`**, answered `NodesRestarted` once every node is powered. One
//! that arrives during a restart, for whatever reason that runs, joins it.
//!
//! **A restart writes every node port low, between requests, and holds it for [`RESTART_HOLD`].**
//! Nodes may be running, and must lose power rather than ride the gap out. The bus must count them
//! absent too, or a node from before would seem to answer the power-up. The drops the hold causes
//! are masked from `DropWatch`, and nothing after it is: a supply that dies as the nodes are
//! powered is a lost one. Every restart holds, a lost supply's included: one that came back before
//! the ports went low has nodes running, and with none running the hold costs only its 2 s.
//!
//! **A restart that cannot switch the nodes off stays owed.** The nodes run on as they were, and
//! after a lost supply every port is high for its return. So [`run`] tries again, [`RESTART_RETRY`]
//! after each try, until the expander takes the write, whatever asked for the restart. The reason
//! is logged and counted once, the fault goes to the host once and then with each announcement, and
//! a host that asked is answered `Failed` at the first try, and not again. Between tries
//! power-cycles are served, and a new loss, dip or request is tried at once.
//! `wartui_proto::carrier::next` decides the order.
//!
//! **After a power-up, any node has [`ANSWER_WAIT`] to be present** ([`answered`]). The P4 may boot
//! before the node supply, and with no node present `DropWatch` never fires. When none is, the
//! supply is taken as out, which is logged and counted once, and every port stays high. The nodes
//! then start together when it returns, so some may brown out once and start again. The P4 cannot
//! power them in turn there, since only a node that has started tells it the supply is back. That
//! takes a P4 still powered over DATA: when both supplies go, the P4 boots and powers the nodes in
//! turn. The first node to appear says the supply is back, and they calibrate in turn as after any
//! boot. That return is excused as a restart the P4 made ([`expect_return`]), or it would read as a
//! dip and restart every node once more. A request is served at once during either wait, and the
//! wait goes on after it. A board with no node seated waits forever, and a node seated later has
//! power at once.
//!
//! A node powered over its own USB stays present while the node supply is out, so the P4 takes
//! the supply as on, and sees no lost one. The other nodes start together when it returns, which
//! reads as a dip, and they restart beside the one that never stopped.
//!
//! **`Status` reports what the P4 takes the supply to be** ([`Power::stats`]): the losses since
//! boot, when the last began and when a node last answered after one, and whether the supply is
//! out now. A dip counts as a loss once it is answered, so one settled by another restart does
//! not. A loss is counted where it is logged, and a power-up no node answers while the supply is
//! already taken as out is neither: that is the same outage. A restart the host asked for, or a
//! boot, is no loss until no node answers it. The supply is back only once a node answers.
//!
//! **I2C0 is shared with the GPS reader.** [`run`] locks the bus for each transaction and never
//! across a timer, so the receiver's polls go on between the steps of a power-up or a cycle.

use core::cell::{Cell, RefCell};
use core::fmt::{self, Write};
use core::future::pending;

use embassy_futures::select::select;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer, with_deadline, with_timeout};
use esp_hal::Blocking;
use esp_hal::i2c::master::{Error, I2c, SoftwareTimeout};
use static_cell::ConstStaticCell;
use wartui_firmware::gps::bus_config;
use wartui_proto::bus::{Heartbeat, NodeBoard, Slot, SlotLabel};
use wartui_proto::carrier::{
    ADDRESS, ALL_INPUTS, Decision, DipWatch, DropWatch, Noticed, REG_CONFIG, REG_INPUT, REG_OUTPUT,
    Step, Supply, Why, decide, next, port, ports, power_up, warm_board,
};
use wartui_proto::link::{BridgeToHost, LogStr, PowerOutcome, SupplyStats};

use crate::{I2cBus, Shared, now_ms};

/// The gap between powering one node and the next. On the bench nodes powered 20 ms apart did not
/// brown out, and the rest is margin for a weaker supply (`docs/deaf-calibration-findings.md`).
const START_GAP: Duration = Duration::from_millis(100);
/// The gap between tries at a write that must land.
const WRITE_RETRY: Duration = Duration::from_millis(200);
/// How long a restart holds every node off. The bus counts a node absent about 1.5 s after it
/// loses power (`src/bus.rs`), and a node from before the restart must not seem to answer it.
const RESTART_HOLD: Duration = Duration::from_secs(2);
/// How long after a restart could not switch the nodes off it is tried again.
const RESTART_RETRY: Duration = Duration::from_secs(2);
/// How long any node has to be present after a power-up, or to come back after every one dropped
/// during an update. A node boots in under a second, and an absent slot is probed every 2 s.
const ANSWER_WAIT: Duration = Duration::from_secs(5);
/// Logged when no node answers a power-up.
const UNANSWERED: &str = "no node answered after power-up, so the node supply may be out";
/// Logged when every node dropped during an update and none came back.
const NONE_BACK: &str = "every node dropped and none came back, so the node supply was likely lost";
/// How long a power-cycle holds a node off.
pub const POWER_OFF: Duration = Duration::from_secs(1);
/// The longest one expander transaction may take. Three bytes at 400 kHz take well under a
/// millisecond.
pub const TRANSACTION_TIMEOUT_MS: u64 = 10;
/// Tries at switching a node back on before a cycle gives up, or at switching every node off
/// before a restart waits [`RESTART_RETRY`], or at switching one of them on before the host is
/// answered `Failed`.
const WRITE_TRIES: u8 = 3;
/// Tries at each expander transaction at boot, so one glitch neither hides a carrier nor loses
/// its power control. With no carrier, each of the first reads is NACKed at once, so they cost
/// little.
const DETECT_TRIES: u8 = 3;

/// The fault when the expander answered and then failed at boot.
const LOST: &str = "the carrier's I/O expander stopped answering, so node power is out of reach";
/// The fault when nothing answers at the expander's address.
const NONE: &str = "no wartui-carrier answered at 0x20, so no node is driven";
/// The fault when I2C0 refused its configuration, so the expander was never asked.
const UNREAD: &str =
    "I2C0 refused its configuration, so the carrier was not read and no node is driven";
/// The fault when the expander's inputs name no carrier.
const BROKEN: &str =
    "the carrier's I/O expander reads as no known carrier, so no node is powered or driven";
/// The fault while a failed write may have left a node off. The next write of the wanted state
/// that lands clears it.
const UNPOWERED: &str = "the carrier's I/O expander did not answer, so a node may be unpowered";

/// What [`detect`] found.
pub struct Carrier {
    /// What `Ready` reports.
    board: NodeBoard,
    /// Slots per bus the node buses drive: the board's, or none when its power is out of reach
    /// and the registers named no board.
    per_bus: u8,
    /// The output registers as last read or written.
    output: u16,
    /// Node ports to power.
    pending: u16,
    /// Whether the expander takes power requests.
    control: bool,
    /// Why not, or why nothing is driven.
    fault: Option<&'static str>,
}

impl Carrier {
    /// No carrier: nothing answered at the expander's address.
    const fn none() -> Self {
        let board = NodeBoard::NoCarrier;
        Self { board, per_bus: 0, output: 0, pending: 0, control: false, fault: Some(NONE) }
    }

    /// No carrier read, on a bus that refused its configuration.
    pub const fn unread() -> Self {
        Self { fault: Some(UNREAD), ..Self::none() }
    }

    /// A carrier that came up, with `output` in its registers and `pending` still to power.
    const fn up(board: NodeBoard, output: u16, pending: u16) -> Self {
        Self { board, per_bus: board.per_bus(), output, pending, control: true, fault: None }
    }

    /// A carrier whose power is out of reach, driving `board`'s slots, or, when the registers
    /// named no board, reported as the fourteen and driving none.
    const fn lost(board: Option<NodeBoard>, fault: &'static str) -> Self {
        let (board, per_bus) = match board {
            Some(board) => (board, board.per_bus()),
            None => (NodeBoard::Carrier14, 0),
        };
        Self { board, per_bus, output: 0, pending: 0, control: false, fault: Some(fault) }
    }

    /// The board, as `Ready` reports it.
    pub const fn board(&self) -> NodeBoard {
        self.board
    }

    /// Slots per bus the node buses drive.
    pub const fn per_bus(&self) -> u8 {
        self.per_bus
    }
}

/// Read the expander on `i2c`, set it up, and say what to power. Called once from `main`,
/// before the node buses are built.
///
/// Out of line, so its frame is not `main`'s.
#[inline(never)]
pub fn detect(i2c: &mut I2c<'_, Blocking>) -> Carrier {
    let bounded = bus_config().with_software_timeout(SoftwareTimeout::Transaction(
        esp_hal::time::Duration::from_millis(TRANSACTION_TIMEOUT_MS),
    ));
    if i2c.apply_config(&bounded).is_err() {
        return Carrier::unread();
    }
    let found = read_expander(i2c);
    // The shared bus's users bound their own transactions.
    let _ = i2c.apply_config(&bus_config());
    found
}

/// The first read decides whether a carrier is there.
fn read_expander(i2c: &mut I2c<'_, Blocking>) -> Carrier {
    let Ok(config) = tried(|| read16(i2c, REG_CONFIG)) else { return Carrier::none() };
    let warm = warm_board(config);
    let Ok(output) = tried(|| read16(i2c, REG_OUTPUT)) else { return Carrier::lost(warm, LOST) };
    if let Some(board) = warm {
        // The inputs are not read on this path.
        return Carrier::up(board, output, decide(config, output, 0).power());
    }
    // Every port an input first, which turns every node off, so the inputs name the carrier.
    if config != ALL_INPUTS && tried(|| write16(i2c, REG_CONFIG, ALL_INPUTS)).is_err() {
        return Carrier::lost(None, LOST);
    }
    let Ok(input) = tried(|| read16(i2c, REG_INPUT)) else { return Carrier::lost(None, LOST) };
    match decide(ALL_INPUTS, output, input) {
        Decision::Cold { board } => {
            // Low before they become outputs, so no node switches on early.
            if tried(|| write16(i2c, REG_OUTPUT, 0)).is_err()
                || tried(|| write16(i2c, REG_CONFIG, !ports(board))).is_err()
            {
                return Carrier::lost(Some(board), LOST);
            }
            Carrier::up(board, 0, ports(board))
        }
        Decision::Broken | Decision::Warm { .. } => Carrier::lost(None, BROKEN),
    }
}

/// `transaction`, tried up to [`DETECT_TRIES`] times until it lands.
fn tried<T>(mut transaction: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
    let mut tries = 1;
    loop {
        match transaction() {
            Err(_) if tries < DETECT_TRIES => tries += 1,
            result => return result,
        }
    }
}

/// A register pair, port 0 then port 1, as one value.
fn read16(i2c: &mut I2c<'_, Blocking>, reg: u8) -> Result<u16, Error> {
    let mut pair = [0; 2];
    i2c.write_read(ADDRESS, &[reg], &mut pair)?;
    Ok(u16::from_le_bytes(pair))
}

fn write16(i2c: &mut I2c<'_, Blocking>, reg: u8, value: u16) -> Result<(), Error> {
    let [low, high] = value.to_le_bytes();
    i2c.write(ADDRESS, &[reg, low, high])
}

/// The dip watch [`Power`] holds. Static, to keep its slot tables off the stack.
static DIPS: ConstStaticCell<DipWatch> = ConstStaticCell::new(DipWatch::new());

/// The carrier's state as the host reader and [`run`] share it.
pub struct Power {
    board: NodeBoard,
    control: bool,
    /// Bit `n` is set while slot byte `n` waits for a cycle or is in one.
    requests: Cell<u16>,
    /// The slot in a cycle now, or every slot while a restart holds them off, by the same bits.
    cycling: Cell<u16>,
    /// The host asked for every node to restart, and is owed the answer.
    restart_asked: Cell<bool>,
    /// Raised by each request, each lost supply and each dip, so a waiting [`run`] looks again.
    wake: Signal<NoopRawMutex, ()>,
    /// Watches presence for a lost supply.
    watch: Cell<DropWatch>,
    /// Every node dropped at once, and [`run`] has yet to answer it.
    lost: Cell<bool>,
    /// Watches heartbeats for a dip in the supply.
    dips: RefCell<&'static mut DipWatch>,
    /// The supply dipped, and [`run`] has yet to restart the nodes.
    dipped: Cell<bool>,
    /// The output registers as last written, or tried, which tells a write's newly high ports.
    output: Cell<u16>,
    /// Raised by each presence change, so a wait for a node to answer looks again.
    presence: Signal<NoopRawMutex, ()>,
    /// Said with every announcement while set.
    fault: Cell<Option<&'static str>>,
    /// The nodes a carrier that came up powers at boot, and those it found on.
    boot: Option<(u8, u8)>,
    /// What `Status` reports of the node supply, its times on the P4's clock.
    supply: Cell<SupplyStats>,
}

impl Power {
    /// The state `carrier` starts with. Called once, since it takes [`DIPS`].
    pub fn new(carrier: &Carrier) -> Self {
        let boot = carrier.control.then(|| {
            let powered = carrier.pending.count_ones() as u8;
            (powered, carrier.board.slot_count() - powered)
        });
        Self {
            board: carrier.board,
            control: carrier.control,
            requests: Cell::new(0),
            cycling: Cell::new(0),
            restart_asked: Cell::new(false),
            wake: Signal::new(),
            watch: Cell::new(DropWatch::new()),
            lost: Cell::new(false),
            dips: RefCell::new(DIPS.take()),
            dipped: Cell::new(false),
            output: Cell::new(carrier.output),
            presence: Signal::new(),
            fault: Cell::new(carrier.fault),
            boot,
            supply: Cell::new(SupplyStats {
                lost: 0,
                lost_at_ms: None,
                back_at_ms: None,
                out: false,
            }),
        }
    }

    /// The node supply as `Status` reports it, its times on the P4's clock, or `None` with no
    /// carrier or with node power out of reach.
    pub fn stats(&self) -> Option<SupplyStats> {
        (self.board.is_carrier() && self.control).then(|| self.supply.get())
    }

    /// Take the node supply as out from now, and count the loss.
    fn note_lost(&self) {
        let supply = self.supply.get();
        self.supply.set(SupplyStats {
            lost: supply.lost.saturating_add(1),
            lost_at_ms: Some(clock_ms()),
            out: true,
            ..supply
        });
    }
}

/// The P4's clock, in the `u32` milliseconds `Status` carries.
fn clock_ms() -> u32 {
    u32::try_from(now_ms()).unwrap_or(u32::MAX)
}

fn request_bit(slot: Slot) -> u16 {
    1 << slot.as_u8()
}

/// Take the host's request to power-cycle `slot`: queue it for [`run`], or answer at once.
pub fn request(shared: &Shared, slot: Slot) {
    let power = &shared.power;
    let refused = if !power.board.is_carrier() {
        Some(PowerOutcome::NoCarrier)
    } else if !power.board.drives(slot) {
        Some(PowerOutcome::NotDriven)
    } else if !power.control {
        Some(PowerOutcome::Failed)
    } else {
        None
    };
    match refused {
        Some(outcome) => answer(shared, slot, outcome),
        None => {
            power.requests.set(power.requests.get() | request_bit(slot));
            power.wake.signal(());
        }
    }
}

/// Take the host's request to restart every node: leave it for [`run`], or answer at once. One
/// that arrives while a restart runs is answered as that one ends.
pub fn request_restart(shared: &Shared) {
    let power = &shared.power;
    let refused = if !power.board.is_carrier() {
        Some(PowerOutcome::NoCarrier)
    } else if !power.control {
        Some(PowerOutcome::Failed)
    } else {
        None
    };
    power.restart_asked.set(true);
    match refused {
        Some(outcome) => answer_restart(shared, outcome),
        None => power.wake.signal(()),
    }
}

/// Note a heartbeat `body` from `slot`, and have [`run`] restart every node when it shows that the
/// supply dipped. Nothing without power control, or for a body this build does not decode.
pub fn heartbeat(shared: &Shared, slot: Slot, body: &[u8]) {
    let power = &shared.power;
    if !power.control {
        return;
    }
    let Ok(beat) = Heartbeat::decode(body) else { return };
    if power.dips.borrow_mut().note(slot, beat.counter, beat.reset_cause, now_ms()) {
        power.dipped.set(true);
        power.wake.signal(());
    }
}

/// Note that a record of a node's update goes to a node, which holds a dip's restart back, and has
/// every node dropping at once checked before it is taken as a lost supply.
pub fn updating(shared: &Shared) {
    shared.power.dips.borrow_mut().updating(now_ms());
}

/// Note that the slots in `present` hold a node, a mask by slot byte, and have [`run`] answer
/// every node dropping at once. Nothing without power control.
pub fn presence(shared: &Shared, present: u32) {
    let power = &shared.power;
    if !power.control {
        return;
    }
    // The expander's masks are 16 bits, and a carrier's slot bytes all fit in them.
    let present = present as u16;
    let mut watch = power.watch.get();
    if watch.note(present, power.cycling.get(), now_ms()) {
        power.lost.set(true);
        power.wake.signal(());
    }
    power.watch.set(watch);
    power.presence.signal(());
}

/// Answer the host's request to power-cycle `slot`, which then waits no more.
#[inline(never)]
fn answer(shared: &Shared, slot: Slot, outcome: PowerOutcome) {
    let requests = &shared.power.requests;
    requests.set(requests.get() & !request_bit(slot));
    shared.push_host(&BridgeToHost::PowerCycled { slot, outcome });
}

/// Answer the host's request to restart every node, if it made one.
#[inline(never)]
fn answer_restart(shared: &Shared, outcome: PowerOutcome) {
    if shared.power.restart_asked.take() {
        shared.push_host(&BridgeToHost::NodesRestarted { outcome });
    }
}

/// What the carrier has to tell a host: its fault, or the line naming it.
pub fn say(shared: &Shared) {
    let power = &shared.power;
    if let Some(fault) = power.fault.get() {
        shared.push_error(fault);
    }
    if let Some((powered, on)) = power.boot {
        let mut line = LogStr::new();
        let _ = write!(
            line,
            "{}: {} node slots; at boot {powered} powered, {on} already on",
            power.board,
            power.board.slot_count()
        );
        shared.push_log(&line);
    }
}

/// Send `args` to the host as a `Log` line behind the carrier's name.
#[inline(never)]
pub fn log(shared: &Shared, args: fmt::Arguments<'_>) {
    let mut line = LogStr::new();
    let _ = write!(line, "{}: {args}", shared.power.board);
    shared.push_log(&line);
}

/// `slot` as the operator reads it.
pub fn label(shared: &Shared, slot: Slot) -> SlotLabel {
    shared.power.board.label(slot)
}

/// Power the nodes [`detect`] left to power, then serve power-cycle requests forever, and between
/// them restart every node after a lost supply or a dip, and when the host asks. Waits forever
/// with no carrier, or with power out of reach.
pub async fn run(carrier: Carrier, i2c: Option<&'static I2cBus>, shared: &Shared) -> ! {
    let Some(i2c) = i2c.filter(|_| carrier.control) else { pending().await };
    let board = carrier.board;
    let output = carrier.output | carrier.pending;
    let mut supply = if carrier.pending == 0 {
        Supply::On
    } else {
        raise(i2c, shared, output, carrier.pending, "").await
    };
    let power = &shared.power;
    loop {
        note_back(shared);
        let noticed = Noticed {
            lost: power.lost.take(),
            updating: power.dips.borrow().holds(now_ms()),
            dipped: power.dipped.take(),
            asked: power.restart_asked.get(),
            cycles: power.requests.get(),
        };
        supply = match next(&mut supply, noticed, shared.nodes.present() as u16, now_ms()) {
            Step::Restart(why) => {
                if let Some(why) = why {
                    note_restart(shared, why);
                }
                restart(i2c, shared, board, output).await
            }
            Step::Cycle(slot) => {
                power.cycling.set(request_bit(slot));
                let outcome = cycle(i2c, shared, output, slot).await;
                let mut watch = power.watch.get();
                watch.cycled(request_bit(slot), now_ms());
                power.watch.set(watch);
                power.cycling.set(0);
                answer(shared, slot, outcome);
                supply
            }
            Step::Check => answered(shared, supply).await,
            Step::Await => {
                // A stale signal only costs another look.
                select(power.presence.wait(), power.wake.wait()).await;
                supply
            }
            Step::Wait(Some(at)) => {
                let _ = with_deadline(Instant::from_millis(at), power.wake.wait()).await;
                supply
            }
            Step::Wait(None) => {
                power.wake.wait().await;
                supply
            }
        };
    }
}

/// Log why every node restarts, and count a loss or a dip. Nodes were present, so that is a fresh
/// one even if the supply was taken as out.
fn note_restart(shared: &Shared, why: Why) {
    let said = match why {
        Why::Lost => "every node dropped at once, so the node supply was likely lost",
        Why::Dipped => "nodes lost power together, so the node supply likely dipped",
        Why::Asked => "the host asked, so every node restarts",
    };
    log(shared, format_args!("{said}"));
    if why != Why::Asked {
        shared.power.note_lost();
    }
}

/// Take a node supply taken as out as back once a node is present, and log which one showed it.
fn note_back(shared: &Shared) {
    let present = shared.nodes.present();
    let supply = shared.power.supply.get();
    let Some(first) = shared.power.board.slots().find(|slot| present & slot.bit() != 0) else {
        return;
    };
    if supply.out {
        let back = SupplyStats { back_at_ms: Some(clock_ms()), out: false, ..supply };
        shared.power.supply.set(back);
        let first = label(shared, first);
        log(shared, format_args!("{first} answered, so the node supply is back"));
    }
}

/// Whether a node is present within [`ANSWER_WAIT`], after a power-up, or after every node dropped
/// during an update, as `supply` says. A request ends the wait with `supply` as it was, so [`run`]
/// serves it and checks again after. Neither within the wait takes the node supply as out, with
/// every port high for its return.
async fn answered(shared: &Shared, supply: Supply) -> Supply {
    let power = &shared.power;
    let wait = async {
        loop {
            if shared.nodes.present() != 0 {
                return Supply::On;
            }
            if power.requests.get() != 0 || power.restart_asked.get() {
                return supply;
            }
            // A stale signal only costs another look.
            select(power.presence.wait(), power.wake.wait()).await;
        }
    };
    if let Ok(supply) = with_timeout(ANSWER_WAIT, wait).await {
        return supply;
    }
    let dropped = supply == Supply::Dropped;
    // A power-up no node answers while the supply is out is the loss already counted. Nodes that
    // dropped were present, so that is a fresh one.
    if dropped || !power.supply.get().out {
        log(shared, format_args!("{}", if dropped { NONE_BACK } else { UNANSWERED }));
        power.note_lost();
    }
    expect_return(power);
    Supply::Out
}

/// Note that no node is left and every port is high, so the supply's return starts every node. That
/// is the loss already counted and not a dip, and it settles a dip noticed or kept until now.
fn expect_return(power: &Power) {
    power.dipped.set(false);
    power.dips.borrow_mut().supply_out(power.board.slots());
}

/// Switch `slot`'s node off, then back to `output`, the registers' wanted state, which also
/// powers any node a failed write left off.
async fn cycle(i2c: &I2cBus, shared: &Shared, output: u16, slot: Slot) -> PowerOutcome {
    let bit = port(slot);
    if !write_output(i2c, shared, output & !bit).await {
        return PowerOutcome::Failed;
    }
    Timer::after(POWER_OFF).await;
    let landed = write_until_landed(i2c, shared, output).await;
    note_powered(shared, landed);
    if landed { PowerOutcome::Done } else { PowerOutcome::Failed }
}

/// Restart `board`'s nodes: every one off for [`RESTART_HOLD`], then [`raise`] up to `output`, the
/// wanted state. An expander that does not switch the nodes off leaves the restart owed, and the
/// host answered `Failed`.
async fn restart(i2c: &I2cBus, shared: &Shared, board: NodeBoard, output: u16) -> Supply {
    let power = &shared.power;
    let nodes = ports(board);
    if !write_until_landed(i2c, shared, output & !nodes).await {
        note_powered(shared, false);
        if shared.nodes.present() == 0 {
            // Every port is high. The restart is still owed, so a kept dip would only have it run
            // early and be counted as another loss.
            expect_return(power);
        }
        answer_restart(shared, PowerOutcome::Failed);
        return Supply::Owed { at_ms: now_ms() + RESTART_RETRY.as_millis() };
    }
    power.cycling.set(board.slots().fold(0, |bits, slot| bits | request_bit(slot)));
    Timer::after(RESTART_HOLD).await;
    power.cycling.set(0);
    // Every node is off, so this restart answers whatever was noticed until now. Not before the
    // hold: a node's last heartbeats may still arrive as it goes off.
    power.lost.set(false);
    power.dipped.set(false);
    power.dips.borrow_mut().settle();
    raise(i2c, shared, output, output & nodes, " again").await
}

/// Power the nodes of `ports`, all off, one a write and [`START_GAP`] apart, up to `output`, the
/// wanted state. Each write is tried until it lands, before the next. The host is answered if it
/// asked for a restart, and each set of tries that fails answers the power-cycles waiting too,
/// since none of them can be served. The supply is then unchecked. `again` ends the log line, and
/// is " again" in a restart.
async fn raise(i2c: &I2cBus, shared: &Shared, output: u16, ports: u16, again: &str) -> Supply {
    for (n, write) in power_up(shared.power.board, output, ports).enumerate() {
        if n != 0 {
            Timer::after(START_GAP).await;
        }
        while !write_until_landed(i2c, shared, write).await {
            note_powered(shared, false);
            answer_restart(shared, PowerOutcome::Failed);
            for slot in shared.power.board.slots() {
                if shared.power.requests.get() & request_bit(slot) != 0 {
                    answer(shared, slot, PowerOutcome::Failed);
                }
            }
        }
    }
    // Only now is the wanted state written.
    note_powered(shared, true);
    let powered = ports.count_ones();
    log(shared, format_args!("{powered} node slots powered{again}"));
    answer_restart(shared, PowerOutcome::Done);
    Supply::Unchecked
}

/// Note whether a write of the wanted state landed. One that did powers every node a failed
/// write left off, so it clears [`UNPOWERED`], and only that fault. One that did not may leave
/// a node off, which the host is told once, until a write lands.
fn note_powered(shared: &Shared, landed: bool) {
    let fault = &shared.power.fault;
    if !landed {
        if fault.replace(Some(UNPOWERED)) != Some(UNPOWERED) {
            shared.push_error(UNPOWERED);
        }
    } else if fault.get() == Some(UNPOWERED) {
        fault.set(None);
    }
}

/// [`write_output`], tried up to [`WRITE_TRIES`] times until it lands.
async fn write_until_landed(i2c: &I2cBus, shared: &Shared, output: u16) -> bool {
    for _ in 0..WRITE_TRIES {
        if write_output(i2c, shared, output).await {
            return true;
        }
        Timer::after(WRITE_RETRY).await;
    }
    false
}

/// Write both output registers, saying whether the expander took them in time. The dip watch hears
/// of each port this switches on, before the write, since one that times out may still land.
async fn write_output(i2c: &I2cBus, shared: &Shared, output: u16) -> bool {
    let power = &shared.power;
    let raised = output & !power.output.replace(output);
    for slot in power.board.slots().filter(|&slot| raised & port(slot) != 0) {
        power.dips.borrow_mut().raised(slot);
    }
    let [low, high] = output.to_le_bytes();
    let bytes = [REG_OUTPUT, low, high];
    let mut i2c = i2c.lock().await;
    let write = i2c.write_async(ADDRESS, &bytes);
    matches!(with_timeout(Duration::from_millis(TRANSACTION_TIMEOUT_MS), write).await, Ok(Ok(())))
}
