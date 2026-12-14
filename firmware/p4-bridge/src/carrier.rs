//! The wartui-carrier: which one the P4 sits on, and its nodes' power, through the carrier's
//! I/O expander at 0x20 on I2C0 (`docs/node-bus.md` § "On the carrier board").
//!
//! **The board is read before the node buses are built**, because it picks the CS pins they
//! drive. [`detect`] runs blocking on the bus `main` brought up for the GPS. No answer at the
//! expander's address is no carrier: an `Error`, and no slot driven. Otherwise
//! `wartui_proto::carrier` decides from the registers, and [`detect`] does the I2C around it,
//! each transaction bounded by [`TRANSACTION_TIMEOUT_MS`]:
//!
//! - **warm**, a P4 reset under running nodes: nodes on stay on, and any with its output low is
//!   powered;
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
//! **[`run`] powers the nodes one at a time, [`STAGGER`] apart**, in slot order A1, B1, A2, B2,
//! so no node's start leaves another deaf on a channel, and their inrush never adds up. With every
//! node off, the others wait for the first to answer, and then take 6.5 s for the thirteen of them.
//! Then it serves power-cycle requests forever, one at a time: output low, [`POWER_OFF`], output
//! high, and `PowerCycled` once the node is powered again. Requests wait in a bitmask in
//! [`Power`], so a request for a slot already waiting or cycling joins that cycle and is answered
//! once. The host reader answers at once what needs no expander: `NoCarrier` with no carrier,
//! `NotDriven` for a slot the board does not drive, and `Failed` once control is lost.
//!
//! **Nodes that started together are all switched off and powered in turn again.** They can stay
//! deaf on some channels until their next restart ([`STAGGER`]), and a node restarted alone beside
//! running ones leaves a pair of them nearly deaf too, so [`run`] restarts every node
//! ([`restart`]): after a lost node supply, after a dip in it, and when the host asks.
//!
//! **A lost node supply would start every node at once as it returns.** The P4 stays up on its own
//! USB-C while the carrier's node supply is out, and the expander, on the P4's 3V3, keeps every
//! node port high. The P4 cannot sense the supply. Its sign is every present node dropping at
//! once, two or more, which `wartui_proto::carrier::DropWatch` decides from each presence change.
//! One node alone has no inrush to stagger, and its drop looks like a crash or a node pulled from
//! its socket.
//!
//! **The reboot that ends an update can drop every node at once too.** So while nodes take one, and
//! for about a minute after its last record ([`updating`]), [`run`] leaves the ports alone on such
//! a drop and gives any node [`SCOUT_WAIT`] to come back ([`answered`]). When one does, it was the
//! reboot, and nothing is logged or counted. When none does, the supply is taken as lost. One that
//! was lost and came back meanwhile restarted its nodes together, which reads as a dip.
//!
//! **A short dip restarts nodes without every one dropping**: some ride it out, or they are back
//! before the bus counts them absent. Its sign is in their heartbeats, two nodes restarted from
//! lost power close together, which `wartui_proto::carrier::DipWatch` decides. It is told of each
//! port switched on, so a restart the P4 made does not count. It reports at most one dip a minute,
//! so a weak supply cannot keep the fleet down, and keeps one that comes sooner until the minute is
//! over. It also keeps one while nodes take an update, and for about a minute after the last update
//! record ([`updating`]), so no node loses power as it writes its flash or boots the new image. The
//! host's own request does not wait, since it asks once its update is over. A restart for any other
//! reason settles a kept dip, since every node then starts in turn.
//!
//! **The host asks with `RestartNodes`** after an update, which reboots the nodes together. It is
//! answered `NodesRestarted` once every node is powered. One that arrives during a restart, for
//! whatever reason that runs, joins it.
//!
//! **A restart writes every node port low, between requests, and holds it for [`RESTART_HOLD`].**
//! Nodes may be running, and must lose power rather than ride the gap out. The bus must count them
//! absent too, or a scout would seem to answer at once. The drops the hold causes are masked from
//! `DropWatch`, and nothing after it is: a supply that dies as the nodes are powered is a lost one.
//! Every restart holds, a lost supply's included: one that came back before the ports went low has
//! nodes running, and with none running the hold costs only its 2 s.
//!
//! **A restart that cannot switch the nodes off stays owed.** The nodes run on as they started, and
//! after a lost supply every port is high for its return. So [`run`] tries again, [`RESTART_RETRY`]
//! after each try, until the expander takes the write, whatever asked for the restart. It never
//! writes the wanted state instead, which raises every port at once. The reason is logged and
//! counted once, the fault goes to the host once and then with each announcement, and a host that
//! asked is answered `Failed` at the first try, and not again. Between tries power-cycles are
//! served, and a new loss, dip or request is tried at once. `wartui_proto::carrier::next` decides
//! the order.
//!
//! **With every node off, the first to answer says the supply is on** ([`power_in_turn`]). The P4
//! may boot before the node supply, and ports raised into a dead one start every node together when
//! it comes. So a restart, and a boot that finds every node port low, switch on one slot at a time,
//! the scout, for up to [`SCOUT_WAIT`], and off again when it is silent: in a restart the slots
//! that were present first, then every other slot the board drives, round and round. Only one
//! node's inrush meets a supply that has just come on, and a node seated in any socket ends the
//! wait. A scout that answers means the supply is on, and the other ports are powered [`STAGGER`]
//! apart. A silent scout may be an empty socket, so only [`SILENT_SCOUTS`] in a row are logged and
//! counted as a lost supply, when it is not already taken as out. A board with no node seated
//! scouts forever, and a node seated later is powered when the scout reaches its socket.
//!
//! **A power-cycle request ends the scouting**, so no request waits on the supply, and every port
//! is raised with nothing known of it. With no node present `DropWatch` never fires, so [`run`]
//! then waits up to [`SCOUT_WAIT`] for any node to be present ([`answered`]). It does so after a
//! warm boot that powers only the nodes it found off as well, which no scout proved either. A
//! request is served at once, also during that wait, and the wait starts again after it. Without a
//! node the supply is taken as out, and [`run`] restarts the nodes.
//!
//! A node powered over its own USB stays present while the node supply is out, so the P4 takes
//! the supply as on, and sees no lost one. The other nodes start together when it returns, which
//! reads as a dip, and they restart in turn beside the one that never stopped.
//!
//! **`Status` reports what the P4 takes the supply to be** ([`Power::stats`]): the losses since
//! boot, when the last began and when a node last answered after one, and whether the supply is
//! out now. A dip counts as a loss once it is answered, so one settled by another restart does
//! not. A loss is counted where it is logged, except a power-up no node answers while the supply
//! is already taken as out, as after a request ended the scouting: that is the same outage. A
//! restart the host asked for, or a boot, is no loss until [`SILENT_SCOUTS`] are silent. The
//! supply is back only once a node answers: a scout, or any node after a request.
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
use wartui_proto::bus::{BUSES, Heartbeat, NodeBoard, Slot};
use wartui_proto::carrier::{
    ADDRESS, ALL_INPUTS, Decision, DipWatch, DropWatch, Noticed, REG_CONFIG, REG_INPUT, REG_OUTPUT,
    Step, Supply, Why, decide, next, port, ports, warm_board,
};
use wartui_proto::link::{BridgeToHost, LogStr, PowerOutcome, SupplyStats};

use crate::{I2cBus, Shared, now_ms};

/// The gap between powering one node and the next.
///
/// Inrush is not the only reason. Nodes that start too close together can stay deaf on some
/// channels until their next restart: on the bench, 42% of node and channel pairs at 100 ms, 6% at
/// 250 ms, and at 500 ms as few as when each node restarts alone (issue #649). The likely cause,
/// not measured, is that each node calibrates its radio at boot and a neighbor doing the same
/// disturbs it.
pub const STAGGER: Duration = Duration::from_millis(500);
/// The gap between tries at a write that must land.
const WRITE_RETRY: Duration = Duration::from_millis(200);
/// How long a restart holds every node off. The bus counts a node absent about 1.5 s after it
/// loses power (`src/bus.rs`), and a scout must not be taken for the node it was before.
const RESTART_HOLD: Duration = Duration::from_secs(2);
/// How long after a restart could not switch the nodes off it is tried again.
const RESTART_RETRY: Duration = Duration::from_secs(2);
/// How long a scout has to answer, any node after a power-up no scout proved, and any node to come
/// back after every one dropped during an update. A node boots in under a second, and an absent
/// slot is probed every 2 s.
const SCOUT_WAIT: Duration = Duration::from_secs(5);
/// Logged when no node answers a power-up.
const UNANSWERED: &str = "no node answered after power-up, so the node supply may be out";
/// Logged when every node dropped during an update and none came back.
const NONE_BACK: &str = "every node dropped and none came back, so the node supply was likely lost";
/// Scouts in a row that must be silent, about 15 s, before the node supply is taken as out. One or
/// two are more likely empty sockets.
const SILENT_SCOUTS: u8 = 3;
/// How long a power-cycle holds a node off.
pub const POWER_OFF: Duration = Duration::from_secs(1);
/// The longest one expander transaction may take. Three bytes at 400 kHz take well under a
/// millisecond.
pub const TRANSACTION_TIMEOUT_MS: u64 = 10;
/// Tries at switching a node back on before a cycle gives up, or at switching every node off
/// before a restart waits [`RESTART_RETRY`], and the host is answered `Failed`.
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
    /// Node ports to power, staggered.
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
    /// The slots present before every node dropped, while [`run`] has yet to restart them.
    lost: Cell<u16>,
    /// Watches heartbeats for a dip in the supply.
    dips: RefCell<&'static mut DipWatch>,
    /// The supply dipped, and [`run`] has yet to restart the nodes.
    dipped: Cell<bool>,
    /// The output registers as last written, or tried, which tells a write's newly high ports.
    output: Cell<u16>,
    /// Raised by each presence change, so a waiting scout looks again.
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
            lost: Cell::new(0),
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

    /// Take the node supply as back now that a node answered, when it was taken as out.
    fn note_back(&self) {
        let supply = self.supply.get();
        if supply.out {
            self.supply.set(SupplyStats { back_at_ms: Some(clock_ms()), out: false, ..supply });
        }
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

/// Note that the slots in `present` hold a node, a mask by slot byte, and have [`run`] restart
/// them when every node dropped at once. Nothing without power control.
pub fn presence(shared: &Shared, present: u32) {
    let power = &shared.power;
    if !power.control {
        return;
    }
    // The expander's masks are 16 bits, and a carrier's slot bytes all fit in them.
    let present = present as u16;
    let mut watch = power.watch.get();
    if let Some(lost) = watch.note(present, power.cycling.get(), now_ms()) {
        power.lost.set(power.lost.get() | lost);
        power.wake.signal(());
    }
    power.watch.set(watch);
    power.presence.signal(());
}

#[inline(never)]
fn answer(shared: &Shared, slot: Slot, outcome: PowerOutcome) {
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

/// Send `args` to the host as a `Log` line.
fn log(shared: &Shared, args: fmt::Arguments<'_>) {
    let mut line = LogStr::new();
    let _ = line.write_fmt(args);
    shared.push_log(&line);
}

/// `board`'s slots in the order they are powered: A1, B1, A2, B2.
fn stagger(board: NodeBoard) -> impl Iterator<Item = Slot> + Clone {
    (0..board.per_bus()).flat_map(|index| (0..BUSES).filter_map(move |bus| Slot::new(bus, index)))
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
    } else if carrier.pending == ports(board) {
        power_in_turn(i2c, shared, board, output, 0, "").await
    } else {
        // A P4 reset under running nodes, some of them off: only those are powered.
        let low = stagger(board).filter(|&slot| carrier.pending & port(slot) != 0);
        raise(i2c, shared, carrier.output, low).await;
        Supply::Unchecked(0)
    };
    let power = &shared.power;
    loop {
        let noticed = Noticed {
            lost: power.lost.take(),
            updating: power.dips.borrow().holds(now_ms()),
            dipped: power.dipped.take(),
            asked: power.restart_asked.get(),
            cycles: power.requests.get(),
        };
        supply = match next(&mut supply, noticed, shared.nodes.present() as u16, now_ms()) {
            Step::Restart { first, why } => {
                if let Some(why) = why {
                    note_restart(shared, board, why);
                }
                restart(i2c, shared, board, output, first).await
            }
            Step::Cycle(slot) => {
                power.cycling.set(request_bit(slot));
                let outcome = cycle(i2c, shared, output, slot).await;
                let mut watch = power.watch.get();
                watch.cycled(request_bit(slot), now_ms());
                power.watch.set(watch);
                power.cycling.set(0);
                power.requests.set(power.requests.get() & !request_bit(slot));
                answer(shared, slot, outcome);
                supply
            }
            Step::Check(first) => answered(shared, board, supply, first).await,
            Step::Wait(until) => {
                // With a restart owed, a node that answers still shows the supply on.
                if shared.nodes.present() != 0 {
                    power.note_back();
                }
                match until {
                    Some(at) => {
                        let _ = with_deadline(Instant::from_millis(at), power.wake.wait()).await;
                    }
                    None => power.wake.wait().await,
                }
                supply
            }
        };
    }
}

/// Log why every node restarts, and count a loss or a dip. Nodes were present, so that is a fresh
/// one even if the supply was taken as out.
fn note_restart(shared: &Shared, board: NodeBoard, why: Why) {
    let said = match why {
        Why::Lost => "every node dropped at once, so the node supply was likely lost",
        Why::Dipped => "nodes lost power together, so the node supply likely dipped",
        Why::Asked => "the host asked, so every node restarts in turn",
    };
    log(shared, format_args!("{board}: {said}"));
    if why != Why::Asked {
        shared.power.note_lost();
    }
}

/// Whether a node is present within [`SCOUT_WAIT`], after a power-up that raised every port, or
/// after every node dropped during an update, as `supply` says. A request ends the wait with
/// `supply` as it was, so [`run`] serves it and checks again after. Neither within the wait takes
/// the node supply as out, and that is logged. `first` is carried through.
async fn answered(shared: &Shared, board: NodeBoard, supply: Supply, first: u16) -> Supply {
    let power = &shared.power;
    let wait = async {
        loop {
            if shared.nodes.present() != 0 {
                // After a request ended the scouting, this is the supply coming back.
                power.note_back();
                return Supply::On;
            }
            if power.requests.get() != 0 || power.restart_asked.get() {
                return supply;
            }
            // A stale signal only costs another look.
            select(power.presence.wait(), power.wake.wait()).await;
        }
    };
    if let Ok(supply) = with_timeout(SCOUT_WAIT, wait).await {
        return supply;
    }
    let dropped = matches!(supply, Supply::Dropped(_));
    let said = if dropped { NONE_BACK } else { UNANSWERED };
    log(shared, format_args!("{board}: {said}"));
    // Still out after a request ended the scouting is the loss already counted. Nodes that dropped
    // were present, so that is a fresh one.
    if dropped || !power.supply.get().out {
        power.note_lost();
    }
    Supply::Out(first)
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

/// Restart `board`'s nodes in turn: every one off for [`RESTART_HOLD`], then [`power_in_turn`] up
/// to `output`, the wanted state, scouting the slots in `first` first. An expander that does not
/// switch the nodes off leaves the restart owed, and the host answered `Failed`. The wanted state
/// is not written back then: it would raise every port at once.
async fn restart(
    i2c: &I2cBus,
    shared: &Shared,
    board: NodeBoard,
    output: u16,
    first: u16,
) -> Supply {
    let power = &shared.power;
    let off = output & !ports(board);
    if !write_until_landed(i2c, shared, off).await {
        note_powered(shared, false);
        if shared.nodes.present() == 0 {
            // Every port is high, so the nodes start as a lost supply returns. That is the loss
            // already counted, not a dip.
            for slot in board.slots() {
                power.dips.borrow_mut().raised(slot);
            }
        }
        answer_restart(shared, PowerOutcome::Failed);
        return Supply::Owed { first, at_ms: now_ms() + RESTART_RETRY.as_millis() };
    }
    power.cycling.set(board.slots().fold(0, |bits, slot| bits | request_bit(slot)));
    Timer::after(RESTART_HOLD).await;
    power.cycling.set(0);
    // Every node is off, so this restart answers whatever was noticed until now. Not before the
    // hold: a node's last heartbeats may still arrive as it goes off.
    let first = first | power.lost.take();
    power.dipped.set(false);
    power.dips.borrow_mut().settle();
    power_in_turn(i2c, shared, board, output, first, " again").await
}

/// Power `board`'s nodes, every one of them off, up to `output`, the wanted state: one scout at a
/// time, the slots in `first` first, then the rest the board drives, until one answers or a
/// power-cycle request waits, then the others [`STAGGER`] apart. A scout that answered shows the
/// supply on. After a request it is unchecked, and `first` is carried, so a later scouting starts
/// at the same slots. The host is answered at the end if it asked for a restart, however late.
/// `again` ends the log line: ` again` in a restart.
async fn power_in_turn(
    i2c: &I2cBus,
    shared: &Shared,
    board: NodeBoard,
    output: u16,
    first: u16,
    again: &str,
) -> Supply {
    let power = &shared.power;
    let off = output & !ports(board);
    let is_first = move |slot: &Slot| first & request_bit(*slot) != 0;
    let scouts =
        stagger(board).filter(is_first).chain(stagger(board).filter(move |s| !is_first(s)));
    let mut silent = 0u8;
    let (scout, ended) = 'found: loop {
        for slot in scouts.clone() {
            match try_scout(i2c, shared, off, slot).await {
                Scouted::Silent => {}
                ended => break 'found (slot, ended),
            }
            silent = silent.saturating_add(1);
            // A supply already taken as out is the loss already counted.
            if silent >= SILENT_SCOUTS && !power.supply.get().out {
                log(shared, format_args!("{board}: {UNANSWERED}"));
                power.note_lost();
            }
        }
    };
    let was_out = power.supply.get().out;
    if ended == Scouted::Answered {
        power.note_back();
    }
    let on = off | port(scout);
    let rest = stagger(board).filter(move |&slot| slot != scout && output & port(slot) != 0);
    Timer::after(STAGGER).await;
    let powered = 1 + raise(i2c, shared, on, rest).await;
    let label = board.label(scout);
    let why = match ended {
        Scouted::Answered if was_out => {
            format_args!("{label} answered, so the node supply is back")
        }
        Scouted::Answered => format_args!("{label} answered"),
        _ => format_args!("a power-cycle request ended the wait"),
    };
    log(shared, format_args!("{board}: {why}; {powered} node slots powered{again}"));
    let unpowered = power.fault.get() == Some(UNPOWERED);
    answer_restart(shared, if unpowered { PowerOutcome::Failed } else { PowerOutcome::Done });
    // After a request, the supply may still be out, and `run` checks once it has served it.
    if ended == Scouted::Answered { Supply::On } else { Supply::Unchecked(first) }
}

/// Switch on `slots` over `on`, [`STAGGER`] apart, and return how many there were.
async fn raise(
    i2c: &I2cBus,
    shared: &Shared,
    mut on: u16,
    slots: impl Iterator<Item = Slot>,
) -> u8 {
    let mut raised = 0;
    for slot in slots {
        if raised != 0 {
            Timer::after(STAGGER).await;
        }
        on |= port(slot);
        note_powered(shared, write_output(i2c, shared, on).await);
        raised += 1;
    }
    raised
}

/// How one scout's wait ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scouted {
    /// Its node answered.
    Answered,
    /// A power-cycle request is waiting.
    Requested,
    /// Neither within [`SCOUT_WAIT`], so it is off again.
    Silent,
}

/// Switch on `slot`'s node over `off`, and wait up to [`SCOUT_WAIT`] for it to answer or a
/// power-cycle request to arrive. Without either, it is switched off again.
async fn try_scout(i2c: &I2cBus, shared: &Shared, off: u16, slot: Slot) -> Scouted {
    let power = &shared.power;
    power.presence.reset();
    note_powered(shared, write_output(i2c, shared, off | port(slot)).await);
    let bit = request_bit(slot);
    let wait = async {
        loop {
            if shared.nodes.present() & u32::from(bit) != 0 {
                return Scouted::Answered;
            }
            if power.requests.get() != 0 {
                return Scouted::Requested;
            }
            // `run` reads what was asked and noticed itself, not the wake.
            select(power.presence.wait(), power.wake.wait()).await;
        }
    };
    let ended = with_timeout(SCOUT_WAIT, wait).await.unwrap_or(Scouted::Silent);
    if ended == Scouted::Silent {
        let _ = write_output(i2c, shared, off).await;
    }
    ended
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
