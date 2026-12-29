//! The wartui-carrier's I/O expander as the P4 reads it at boot: which carrier this is, and
//! which nodes to power. The firmware does the I2C around [`decide`]. [`DropWatch`] tells the
//! firmware when the carrier's node supply was likely lost, and [`DipWatch`] when it likely
//! dipped. [`next`] decides what the firmware does about either, and about the host's requests.
//!
//! The expander sits at [`ADDRESS`] with sixteen ports, and driving a port high powers its
//! node ([`port`]). Each enable is pulled down on the board, so a port that is an input reads
//! low where a node socket is wired and high where it is spare. With every port an input, the
//! inputs name the carrier ([`ports`]).
//!
//! **A P4 boot leaves running nodes running.** The expander is powered from the P4's 3V3, which
//! a software reset does not drop, so it keeps its registers through one. Only this firmware
//! writes them, and it makes exactly one carrier's node ports outputs. So:
//!
//! - **Warm**: the config registers show one carrier's node ports as outputs. Nodes already on
//!   stay on, and any node port whose output is low is powered, since a previous life may have
//!   died mid-cycle.
//! - **Cold**: anything else. The firmware makes every port an input, which turns every node
//!   off, reads the inputs, writes the outputs low, makes only the node ports outputs, and powers
//!   every node. A power-up leaves every port an input with its output high, so every node
//!   starts off.
//! - **Broken**: inputs that name no carrier. Nothing is powered and no slot is driven.
//!
//! As a 16-bit value, a register pair is `port1 << 8 | port0`.
//!
//! **Nodes are powered one a write, never together** ([`power_up`]). Several that start in the same
//! instant brown out and reset (`docs/deaf-calibration-findings.md`). The firmware leaves a gap
//! after each write.
//!
//! **The P4 cannot sense the node supply**, and stays up on its own USB-C while it is out. Its
//! only sign is every present node going absent at once, which [`DropWatch`] looks for. A node
//! in a power-cycle drops for that reason, so its drop does not count, while one still waiting
//! for its cycle has power and counts like any other. Nor does a lone node's drop count: it is no
//! different from a crash or an operator pulling it.
//!
//! **Nodes that take an update reboot together, which looks the same.** So while an update holds
//! dips back ([`DIP_UPDATE_HOLD_MS`]), every node dropping at once is not taken as a lost supply
//! yet ([`Supply::Dropped`]). One that comes back shows it was the reboot, and only when none does
//! is the supply taken as out. Cutting power on the drop alone would cost the new images one of
//! the boots they have to prove themselves in. A supply that did go and came back meanwhile shows
//! in the heartbeats, as a dip.
//!
//! **A supply taken as out is waited for, with every port high** ([`Supply::Out`]). The nodes start
//! together as it returns, and the first to appear shows it back. Some may brown out once and start
//! again. The P4 cannot power them in turn there, since it learns that the supply is back only from
//! a node that has started. [`crate::calibrate`] has each calibrate its receiver after any boot.
//!
//! **A short dip never reads as a drop.** Some nodes ride it out, or every node is back before the
//! bus counts it absent. The heartbeats of those it restarted show it: a counter below the
//! last one heard, and a reset cause of lost power. [`DipWatch`] looks for two of them close
//! together. One alone says nothing of the supply: its own socket or cable may be at fault. A
//! restart the P4 made itself, by switching the node's port, does not count.
//!
//! **A restart of every node that could not switch them off stays owed** ([`Supply::Owed`]). The
//! nodes run on as they were, or every port is high for a supply that returns, so only trying
//! again answers it. [`next`] tries again after a while, for as long as it takes, serves
//! power-cycles between the tries, and goes at once when something new asks for a restart.

use crate::bus::{MAX_SLOTS, NodeBoard, Slot};
use crate::reset::ResetCause;

/// The expander's I2C address.
pub const ADDRESS: u8 = 0x20;
/// Input registers, port 0 then port 1.
pub const REG_INPUT: u8 = 0;
/// Output registers.
pub const REG_OUTPUT: u8 = 2;
/// Configuration registers: a set bit makes its port an input.
pub const REG_CONFIG: u8 = 6;
/// The configuration with every port an input: the expander's power-on state.
pub const ALL_INPUTS: u16 = 0xFFFF;

/// The expander port bit that switches `slot`'s node: bus A slot *i* is bit 15 − *i* (P17
/// down), bus B slot *i* is bit *i* (P00 up).
#[must_use]
pub const fn port(slot: Slot) -> u16 {
    let i = slot.index();
    if slot.bus() == 0 { 1 << (15 - i) } else { 1 << i }
}

/// The node ports `board` wires: none with no carrier, which drives no slot.
#[must_use]
pub fn ports(board: NodeBoard) -> u16 {
    board.slots().fold(0, |bits, slot| bits | port(slot))
}

/// The output registers each write of a power-up holds, in turn: one more of `board`'s node ports
/// in `power` on, in slot order, and the last write `output`, the wanted state. A bit outside
/// `power` is `output`'s in every write, so nodes already on stay on. No writes for no ports.
pub fn power_up(board: NodeBoard, output: u16, power: u16) -> impl Iterator<Item = u16> {
    let mut off = power & ports(board);
    board.slots().map(port).filter(move |port| power & port != 0).map(move |port| {
        off &= !port;
        output & !off
    })
}

/// The carriers, smallest first.
const CARRIERS: [NodeBoard; 3] = [NodeBoard::Carrier6, NodeBoard::Carrier10, NodeBoard::Carrier14];

/// What the expander's registers say at boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// A P4 reset under running nodes: power the node ports in `power`, which are those whose
    /// output is low.
    Warm {
        /// The carrier the config registers name.
        board: NodeBoard,
        /// Node ports to power.
        power: u16,
    },
    /// A cold start: set up `board`'s node ports and power every node.
    Cold {
        /// The carrier the inputs name.
        board: NodeBoard,
    },
    /// The inputs name no carrier.
    Broken,
}

impl Decision {
    /// The node ports to power, in turn ([`power_up`]).
    #[must_use]
    pub fn power(self) -> u16 {
        match self {
            Self::Warm { power, .. } => power,
            Self::Cold { board } => ports(board),
            Self::Broken => 0,
        }
    }
}

/// The carrier whose node ports, and only those, `config` makes outputs: what this firmware
/// leaves behind, so a warm boot. The firmware reads the inputs only when this is `None`.
#[must_use]
pub fn warm_board(config: u16) -> Option<NodeBoard> {
    CARRIERS.into_iter().find(|&board| config == !ports(board))
}

/// Decide from the registers: `config` and `output` as found, and `input` as read once every port
/// is an input. `input` is read only on the cold path, so a warm decision ignores it.
///
/// Only the node ports' inputs are compared. The two ports no carrier wires to a node (P07 and
/// P10) carry nothing a variant differs in.
#[must_use]
pub fn decide(config: u16, output: u16, input: u16) -> Decision {
    if let Some(board) = warm_board(config) {
        return Decision::Warm { board, power: ports(board) & !output };
    }
    let wired = ports(NodeBoard::Carrier14);
    CARRIERS
        .into_iter()
        .find(|&board| input & wired == !ports(board) & wired)
        .map_or(Decision::Broken, |board| Decision::Cold { board })
}

/// How close together every present node's drops must fall to read as a lost supply. A node is
/// absent about 1.5 s after it loses power.
pub const DROP_WINDOW_MS: u64 = 2_000;

/// Watches which slots hold a node, for every one dropping at once. It does not know why they did:
/// [`next`] allows for the reboot that ends an update. A mask's bit `n` is slot byte `n`
/// ([`Slot::as_u8`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DropWatch {
    /// The slots present at the last change.
    present: u16,
    /// The slots that dropped since [`Self::since_ms`], cycled ones aside.
    dropped: u16,
    /// When the first of [`Self::dropped`] went.
    since_ms: u64,
    /// Slots whose cycle ended lately, so a late drop is still the cycle's.
    cycled: u16,
    /// Until when [`Self::cycled`] holds.
    cycled_until_ms: u64,
}

impl DropWatch {
    /// Nothing present yet.
    #[must_use]
    pub const fn new() -> Self {
        Self { present: 0, dropped: 0, since_ms: 0, cycled: 0, cycled_until_ms: 0 }
    }

    /// Note that `present` hold a node at `now_ms`, while `cycling` are in a power-cycle now, or
    /// held off to restart every node.
    /// Returns whether every node dropped at once: the last goes within [`DROP_WINDOW_MS`] of the
    /// first, and there are two or more.
    pub fn note(&mut self, present: u16, cycling: u16, now_ms: u64) -> bool {
        if now_ms > self.cycled_until_ms {
            self.cycled = 0;
        }
        // A node arriving is no supply loss, and drops further apart are no single event.
        if present & !self.present != 0 || now_ms.saturating_sub(self.since_ms) > DROP_WINDOW_MS {
            self.dropped = 0;
        }
        let gone = self.present & !present & !cycling & !self.cycled;
        self.present = present;
        if gone != 0 {
            if self.dropped == 0 {
                self.since_ms = now_ms;
            }
            self.dropped |= gone;
        }
        present == 0 && core::mem::take(&mut self.dropped).count_ones() >= 2
    }

    /// The cycle of `slots` ended at `now_ms`. A node is absent only some time after it loses
    /// power, so a drop within [`DROP_WINDOW_MS`] is still the cycle's.
    pub fn cycled(&mut self, slots: u16, now_ms: u64) {
        if now_ms > self.cycled_until_ms {
            self.cycled = 0;
        }
        self.cycled |= slots;
        self.cycled_until_ms = now_ms.saturating_add(DROP_WINDOW_MS);
    }
}

/// What the P4 takes the node supply to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Supply {
    /// On, as far as the P4 knows: a node answered after the last power-up, or none has run.
    On,
    /// Unknown: ports were raised and no node has answered yet.
    Unchecked,
    /// Unknown: every node dropped at once during an update, and none has come back yet.
    Dropped,
    /// Out: no node answered. Every port is high for its return.
    Out,
    /// Unknown, with a restart of every node owed: the expander did not switch them off.
    Owed {
        /// When to try again.
        at_ms: u64,
    },
}

/// What has come up since the P4 last looked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Noticed {
    /// [`DropWatch::note`] reported every node dropping at once.
    pub lost: bool,
    /// An update holds dips back, from [`DipWatch::holds`], so a drop may be its reboot.
    pub updating: bool,
    /// [`DipWatch::note`] reported a dip.
    pub dipped: bool,
    /// The host asked for every node to restart.
    pub asked: bool,
    /// The slots waiting for a power-cycle: bit `n` is slot byte `n`.
    pub cycles: u16,
}

/// What asked for a restart of every node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The node supply was likely lost.
    Lost,
    /// The node supply likely dipped.
    Dipped,
    /// The host.
    Asked,
}

/// What the P4 does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Restart every node, for this reason, to log and count. `None` is one already owed, tried
    /// again.
    Restart(Option<Why>),
    /// Power-cycle this slot.
    Cycle(Slot),
    /// Give any node a while to answer.
    Check,
    /// Wait for a node to answer, however long it takes, or for something to come up.
    Await,
    /// Wait for something to come up, and no later than this time if there is one.
    Wait(Option<u64>),
}

/// What to do next with the supply as `supply`, after `noticed`, with a node in the `present`
/// slots, at `now_ms`.
///
/// Every node dropping at once during an update makes the supply [`Supply::Dropped`], to be checked
/// rather than restarted. A restart already owed stays so, and due when it was. A node present
/// makes a supply taken as out [`Supply::On`].
///
/// Whatever newly asks for a restart goes first, an owed one's delay notwithstanding. An owed
/// restart that is due goes before a power-cycle, so requests cannot hold it off, and its delay
/// starts after the try, so they are served in between. A wait for a node to answer comes after the
/// power-cycles, since a waiting one would end it at once.
#[must_use]
pub fn next(supply: &mut Supply, noticed: Noticed, present: u16, now_ms: u64) -> Step {
    if *supply == Supply::Out && present != 0 {
        *supply = Supply::On;
    }
    let owed = matches!(supply, Supply::Owed { .. });
    if noticed.lost && noticed.updating && !owed {
        *supply = Supply::Dropped;
    }
    let why = if noticed.lost && !noticed.updating {
        Some(Why::Lost)
    } else if noticed.dipped {
        Some(Why::Dipped)
    } else if noticed.asked {
        Some(Why::Asked)
    } else {
        None
    };
    if why.is_some() {
        return Step::Restart(why);
    }
    if let Supply::Owed { at_ms } = *supply
        && now_ms >= at_ms
    {
        return Step::Restart(None);
    }
    if let Some(slot) = (0..16).filter(|n| noticed.cycles & 1 << n != 0).find_map(Slot::from_u8) {
        return Step::Cycle(slot);
    }
    match *supply {
        Supply::On => Step::Wait(None),
        Supply::Unchecked | Supply::Dropped => Step::Check,
        Supply::Out => Step::Await,
        Supply::Owed { at_ms } => Step::Wait(Some(at_ms)),
    }
}

/// How close together two nodes' restarts must be heard to read as one supply dip. An idle node
/// heartbeats every second, and an absent slot is probed every 2 s, so nodes that lost power
/// together are heard again well inside it.
pub const DIP_WINDOW_MS: u64 = 10_000;

/// How long after a dip no other is reported. The answer to one restarts every node, so a weak
/// supply or two failing nodes must not keep the fleet down. A dip meanwhile is kept, and reported
/// once this has passed.
pub const DIP_QUIET_MS: u64 = 60_000;

/// How long after the last record of a node's update no dip is reported. The answer to one cuts
/// every node's power, which must not land on a flash write, nor on the boots a new image has to
/// prove itself in.
///
/// A host sends a node update records without a break until the commit: a lost status has it send
/// again in half a second, past the slowest flash erase, and the node answers a commit at once. The
/// long silence is after the node has switched images, while the host waits up to 60 s
/// (`wartui_core::ota::REBOOT_TIMEOUT`) for the new one to heartbeat, and each heartbeat on trial
/// then draws another record. The rest is room for the commit's answer and the first heartbeat.
///
/// Between a node's `begin` and its first chunk, the host may still be sending the image to the P4,
/// for minutes over Bluetooth. A dip may then be reported, which costs only a new `begin`: the node
/// has written nothing.
pub const DIP_UPDATE_HOLD_MS: u64 = 65_000;

/// Watches the nodes' heartbeats for two that lost power together, while the bus may never have
/// counted them absent. It reports a dip at most once every [`DIP_QUIET_MS`], and none within
/// [`DIP_UPDATE_HOLD_MS`] of a node's update. It keeps one that comes meanwhile until both have
/// passed, unless a restart of every node ([`Self::settle`]) or a lost supply ([`Self::supply_out`])
/// settles it first.
///
/// A dip reported just before an update's first record may restart the nodes as the update starts,
/// which costs only a new `begin` too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DipWatch {
    /// The counter each slot's last heartbeat carried, by slot byte.
    counters: [Option<u32>; MAX_SLOTS],
    /// When each slot was last heard to have lost power and restarted.
    restarted_ms: [Option<u64>; MAX_SLOTS],
    /// Slots whose port was switched on since their last heartbeat: bit `n` is slot byte `n`.
    raised: u32,
    /// Until when no dip is reported.
    quiet_until_ms: u64,
    /// Until when an update holds a dip back.
    update_until_ms: u64,
    /// Two slots lost power together, and no dip was reported since.
    pending: bool,
}

impl Default for DipWatch {
    fn default() -> Self {
        Self::new()
    }
}

impl DipWatch {
    /// No node heard yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            counters: [None; MAX_SLOTS],
            restarted_ms: [None; MAX_SLOTS],
            raised: 0,
            quiet_until_ms: 0,
            update_until_ms: 0,
            pending: false,
        }
    }

    /// The P4 switches `slot`'s port on, so the restart its next heartbeat may show is already
    /// accounted for.
    pub fn raised(&mut self, slot: Slot) {
        self.raised |= slot.bit();
    }

    /// No node is left, and `slots`' ports are on, so the supply starts them as it returns. That
    /// restart is accounted for ([`Self::raised`]), and it answers a dip not yet reported, as
    /// switching every node off does ([`Self::settle`]).
    pub fn supply_out(&mut self, slots: impl Iterator<Item = Slot>) {
        self.settle();
        slots.for_each(|slot| self.raised(slot));
    }

    /// Every node was switched off, to start again: forget the restarts noted so far and a dip
    /// not yet reported, since none of those nodes runs as that left it. The quiet time and an
    /// update's hold stand. Called once no node can still be heard from before, or its restart
    /// would count after all.
    pub fn settle(&mut self) {
        self.restarted_ms = [None; MAX_SLOTS];
        self.pending = false;
    }

    /// Note that a record of a node's update ([`is_update`]) goes to a node at `now_ms`.
    ///
    /// [`is_update`]: crate::bus::DownType::is_update
    pub fn updating(&mut self, now_ms: u64) {
        self.update_until_ms = now_ms.saturating_add(DIP_UPDATE_HOLD_MS);
    }

    /// Whether a node's update holds a dip back at `now_ms`.
    #[must_use]
    pub const fn holds(&self, now_ms: u64) -> bool {
        now_ms < self.update_until_ms
    }

    /// Note a heartbeat from `slot` at `now_ms`, with its `counter` and reset `cause`. Returns
    /// whether to restart every node, since the node supply likely dipped: two slots lost power and
    /// restarted within [`DIP_WINDOW_MS`], now or while a dip was held back.
    ///
    /// A dip held back is returned on the first heartbeat after the quiet time and the update's
    /// hold are both over, from any slot. A running node heartbeats about every 5 s, or every
    /// second while idle or taking an update, so that needs no timer.
    ///
    /// The first heartbeat heard from a new life may carry any low counter, since an absent slot
    /// is probed only now and then, so a restart is a counter below the last one.
    pub fn note(&mut self, slot: Slot, counter: u32, cause: ResetCause, now_ms: u64) -> bool {
        let index = usize::from(slot.as_u8());
        let fell = self.counters[index].replace(counter).is_some_and(|last| counter < last);
        let excused = self.raised & slot.bit() != 0;
        self.raised &= !slot.bit();
        let lost_power = matches!(cause, ResetCause::PowerOn | ResetCause::Brownout);
        if fell && lost_power && !excused {
            self.restarted_ms[index] = Some(now_ms);
            let close = |at: &u64| now_ms.saturating_sub(*at) <= DIP_WINDOW_MS;
            self.pending |= self.restarted_ms.iter().flatten().filter(|at| close(at)).count() >= 2;
        }
        if !self.pending || now_ms < self.quiet_until_ms || self.holds(now_ms) {
            return false;
        }
        self.settle();
        self.quiet_until_ms = now_ms.saturating_add(DIP_QUIET_MS);
        true
    }
}
