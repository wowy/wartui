//! The P4 bridge's view of its C6: whether the radio is up, what `Ready` says to the host,
//! and what `Status` reports.
//!
//! The firmware consults [`Pair`] for these decisions so they are testable on the host.
//!
//! - **`Ready.mac` is the C6's**, because that is the address the host finds the bridge by
//!   (`[bridge]` in `wartui.toml`, `wartui ports`). The P4 therefore waits [`RADIO_WAIT_MS`] for the C6's first hello
//!   before it announces anything. Only if the C6 never answers does it announce its own MAC,
//!   with a fault.
//! - **`Ready.uptime_ms` is the C6's uptime now.** The host detects a bridge restart by
//!   that value going backwards (`is_a_new_life` in `crates/wartui-bridge/src/serial.rs`).
//!   Since that uptime is the C6's, a C6 restart under a running P4 must read as a bridge
//!   restart too; a hello arriving after the link was up is [`PairEvent::NewLife`], and the
//!   firmware answers with a fresh `Ready`.
//! - **The C6 repeats its hello** until it hears the P4's, so [`Pair`] tells a new life from a
//!   repeat by the packet seq; see [`Pair::on_hello`]. A restarted C6 boots through the same
//!   code to the same first hello, often within a millisecond of the last life's uptime, so
//!   equal uptimes prove nothing.
//! - **`Ready.reset_cause` is the C6's after a C6 restart**, since that restart is the
//!   bridge restart the host sees. The P4's own boot reports the P4's cause.
//! - **A link revision mismatch does not bridge.** The hello is frozen, so the P4 can
//!   always read it and say so, but sends it no records.
//! - **The P4 carries the C6's image, and the C6 runs it.** A hello whose image digest
//!   differs from the bundled one is [`RadioState::Updating`]: the P4 sends the bundle over
//!   the link (`crate::radio_link::update`) and sends it no records meanwhile. The C6 reboots
//!   into the new image, and its next hello is a new life. One attempt per P4 life, so an
//!   image that will not take cannot loop: a C6 still on another build afterwards is
//!   [`RadioState::Stale`], bridged with a fault when its revision matches.
//! - **A C6 that never says hello after the install is power-cycled**, with
//!   [`PairEvent::ResetRadio`], up to [`TRIAL_BOOTS`] times. A trial image that hangs gets no
//!   watchdog, and each power cycle counts a trial boot, so the C6 rolls back to the image it
//!   ran before (`firmware/common/src/ota.rs`).
//! - **`Ready.image` is the P4's own image digest**, never the C6's: it is the image the host
//!   updates over the host link (`HostToBridge::Update`, which the P4 handles itself), and the bundle
//!   decides the C6's.
//! - **A C6 that stops answering polls is a fault.** One hung holding RTS parks the P4's writer,
//!   while `Status` goes on answering with its last counters and an update stays
//!   [`RadioState::Updating`]. A poll arms [`RADIO_SILENT_MS`] and any verified packet disarms it,
//!   so only a C6 that is sending nothing faults ([`PairEvent::RadioSilent`]). A
//!   [`RadioState::Mismatch`] gets no records, so its silence means nothing; `Waiting` and `Absent`
//!   have their own faults, and an install has its resets.
//! - **`Status.health.radio` is this C6 life's latest `Up::Health`.** A new life clears it with
//!   the counters, so a restarted C6 reads as no reading until it sends one.
//! - **`Status.supply`'s times are on `Status.uptime_ms`'s clock**, so a host subtracts one from
//!   the other. The P4 stamps them on its own clock, and [`Pair::status`] moves them across. A
//!   stamp from before the C6's current life reads 0.

use core::fmt::Write;

use crate::bus::{DieTemp, MAX_SLOTS, NodeBoard};
use crate::fan::FanStats;
use crate::link::{
    BRIDGE_VERSION, BridgeHealth, BridgeToHost, LogStr, LoopPhase, QueueStat, QueueStats,
    RADIO_UPDATING, RadioInfo, RadioLinkStats, Ready, ReadyCore, ReadyRest, ShortStr, SupplyStats,
    Trial,
};
use crate::mac::Mac;
use crate::ota::TRIAL_BOOTS;
use crate::ota::image::DIGEST_LEN;
use crate::plan::{ChannelPool, PlanSettings};
use crate::radio_link::{Hello, LINK_REVISION, RadioHealth, RadioStatus};
use crate::reset::ResetCause;

/// How long the P4 waits for the C6's first hello before announcing its own MAC.
pub const RADIO_WAIT_MS: u64 = 2_000;

/// How long the P4 waits for the C6's hello after an update's install, or after resetting
/// it since, before resetting it again.
///
/// Before the new image's first hello the C6 erases the trial sector, rewrites `otadata`,
/// reboots, and writes the trial's boot count before Wi-Fi starts. Each reset counts a
/// trial boot and the third rolls back, so a wait too short rolls back a good image that
/// boots slowly.
pub const INSTALL_WAIT_MS: u64 = 10_000;

/// How long the P4 waits for any packet from the C6 after a host's poll before saying the radio
/// has stopped answering.
///
/// It comfortably exceeds a sector's flash work and the update's
/// [`REPLY_WAIT_MS`](crate::radio_link::update::REPLY_WAIT_MS), so a C6 busy updating never reads
/// as hung.
pub const RADIO_SILENT_MS: u64 = 12_000;

/// What the P4 knows of its C6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RadioState {
    /// No hello yet, within [`RADIO_WAIT_MS`].
    Waiting,
    /// The C6 answered, runs the bundled image and speaks this P4's [`LINK_REVISION`].
    Up(Hello),
    /// The C6 runs another image, and the P4 is sending it the bundled one.
    Updating(Hello),
    /// The C6 runs another image after this P4 life's update, and speaks this P4's revision:
    /// bridged, with a fault.
    Stale(Hello),
    /// The C6 answered speaking another revision, and no update brought it to this one.
    Mismatch(Hello),
    /// No hello arrived in time.
    Absent,
}

/// What a hello or a tick changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairEvent {
    /// Nothing the host needs to hear.
    None,
    /// A new bridge life begins from the host's view: announce a fresh `Ready`.
    NewLife,
    /// The C6 installed an update and has not said hello since: reset it.
    ResetRadio,
    /// The C6 has not answered a poll within [`RADIO_SILENT_MS`]: tell the host.
    RadioSilent,
}

/// The P4's own counters, which [`Pair::status`] reports beside the C6's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct P4Counters {
    /// The host queue's two rings.
    pub host: [QueueStat; 2],
    /// The queue toward the C6.
    pub down: QueueStat,
    /// The queues toward the nodes.
    pub node_down: QueueStat,
    /// The P4–C6 link's counters as the P4 kept them.
    pub radio_link: RadioLinkStats,
    /// What the host queue dropped.
    pub host_dropped: u32,
    /// Line errors on the host UART.
    pub host_uart_errors: u32,
    /// Node records forwarded to the host.
    pub rx_count: u32,
    /// Node records too long to forward.
    pub rx_oversize: u32,
    /// The carrier's lid fan, or `None` with no carrier.
    pub fan: Option<FanStats>,
    /// The carrier's node supply, or `None` with no carrier or with node power out of reach. Its
    /// times are on the P4's clock, and [`Pair::status`] moves them to the bridge uptime's.
    pub supply: Option<SupplyStats>,
    /// The channel pool in force.
    pub pool: ChannelPool,
    /// The planner in force and its sparse node count.
    pub planner: PlanSettings,
    /// What the fleet planner is asked to scan.
    pub scan: crate::fleet::ScanMode,
    /// The slot the fleet planner gave the Bluetooth scan, or `None` for no node.
    pub ble: Option<crate::bus::Slot>,
    /// The slots that hold a node, bit n for [`crate::bus::Slot`] byte n.
    pub present: u32,
    /// The fleet planner's members ([`crate::fleet::Fleet::members`]).
    pub members: heapless::Vec<crate::fleet::Member, MAX_SLOTS>,
    /// The microSD card, or `None` when the P4 does not drive one.
    pub sd: Option<crate::link::SdStatus>,
    /// The Bluetooth host link as the P4 sees it. [`Pair::status`] replaces its `counters`, and
    /// a connected central's `phy` and `interval_us`, with the C6's once the C6 has reported
    /// them.
    pub bluetooth: crate::link::BluetoothStatus,
    /// The P4's die temperature, read for this `Status`.
    pub p4_die_temp: DieTemp,
}

/// The P4's pair state.
#[derive(Debug, Clone)]
pub struct Pair {
    state: RadioState,
    /// The P4 clock when the current hello arrived.
    hello_at_ms: u64,
    /// The seq of the last C6 packet, of any kind.
    c6_seq: u32,
    /// The current life began with a C6 restart under a running P4.
    life_from_radio: bool,
    status: Option<RadioStatus>,
    /// The C6's latest health, this life.
    health: Option<RadioHealth>,
    own_mac: Mac,
    own_fw: ShortStr,
    own_cause: ResetCause,
    own_phase: LoopPhase,
    boot_ms: u64,
    /// The digest of the C6 image the P4 carries.
    bundled: [u8; DIGEST_LEN],
    /// The digest of the P4's own booted image, for `Ready`.
    own_image: Option<[u8; DIGEST_LEN]>,
    /// What carries the nodes, for `Ready`.
    node_board: NodeBoard,
    /// This P4 life has tried to update the C6.
    attempted: bool,
    /// How much of the image the C6 holds, in percent.
    progress: u8,
    /// When the C6 was last told to install or reset, while no hello has followed.
    installed_at: Option<u64>,
    /// Resets since the install.
    resets: u32,
    /// When a host's poll first went unanswered by any C6 packet.
    asked_at: Option<u64>,
    /// [`RADIO_SILENT_MS`] passed after `asked_at`, and no packet has arrived since.
    silent: bool,
}

impl Pair {
    /// A pair that has heard nothing yet. `boot_ms` is the P4 clock at its start, and
    /// `bundled` is the digest of the C6 image the P4 carries.
    pub fn new(
        own_mac: Mac,
        own_fw: ShortStr,
        own_cause: ResetCause,
        own_phase: LoopPhase,
        boot_ms: u64,
        bundled: [u8; DIGEST_LEN],
    ) -> Self {
        Self {
            state: RadioState::Waiting,
            hello_at_ms: boot_ms,
            c6_seq: 0,
            life_from_radio: false,
            status: None,
            health: None,
            own_mac,
            own_fw,
            own_cause,
            own_phase,
            boot_ms,
            bundled,
            own_image: None,
            node_board: NodeBoard::NoCarrier,
            attempted: false,
            progress: 0,
            installed_at: None,
            resets: 0,
            asked_at: None,
            silent: false,
        }
    }

    /// The same pair, announcing `image` as the digest of the P4's booted image, which the
    /// host reads to tell an installed P4 image from a rollback.
    #[must_use]
    pub fn with_own_image(mut self, image: Option<[u8; DIGEST_LEN]>) -> Self {
        self.own_image = image;
        self
    }

    /// The board the P4 read at boot, for `Ready`.
    #[must_use]
    pub fn with_node_board(mut self, board: NodeBoard) -> Self {
        self.node_board = board;
        self
    }

    /// The C6 sent a hello in its packet `seq`, at P4 time `now_ms`.
    ///
    /// The C6 repeats its hello until it has heard the P4's, so a hello may be the same life
    /// again. A hello is a [`PairEvent::NewLife`] when any of these holds:
    ///
    /// - it is the first, or its MAC or link revision changed;
    /// - its seq is not past the last C6 packet's ([`Pair::note_seq`]). The C6 counts packets
    ///   from 0 at every boot, sends each once, and counts only upwards within a life, so an
    ///   equal or lower seq is a restart, wherever in the last life it came.
    ///
    /// Anything else leaves the anchor and counters alone, so `Ready.uptime_ms` never steps
    /// back. That misses one case: a C6 that restarts having sent only seq 0, and whose next
    /// life's seq 0 is lost, reads as the same life.
    ///
    /// A new life's state follows from its image digest; see the module documentation.
    pub fn on_hello(&mut self, hello: Hello, seq: u32, now_ms: u64) -> PairEvent {
        let last_seq = core::mem::replace(&mut self.c6_seq, seq);
        let running = match &self.state {
            RadioState::Up(old)
            | RadioState::Updating(old)
            | RadioState::Stale(old)
            | RadioState::Mismatch(old) => {
                let same = old.mac == hello.mac && old.link_rev == hello.link_rev && seq > last_seq;
                if same {
                    return PairEvent::None;
                }
                true
            }
            RadioState::Waiting | RadioState::Absent => false,
        };
        self.state = self.judge(hello);
        self.installed_at = None;
        self.asked_at = None;
        self.silent = false;
        self.hello_at_ms = now_ms;
        self.life_from_radio = running;
        // A new C6 life: counters and health from the last one no longer apply.
        self.status = None;
        self.health = None;
        PairEvent::NewLife
    }

    /// The state a new life's hello puts the pair in.
    fn judge(&mut self, hello: Hello) -> RadioState {
        let revision = hello.link_rev == LINK_REVISION;
        let bundled = hello.image == self.bundled;
        if bundled && revision {
            RadioState::Up(hello)
        } else if !bundled && !self.attempted {
            self.attempted = true;
            self.progress = 0;
            RadioState::Updating(hello)
        } else if !bundled && revision {
            RadioState::Stale(hello)
        } else {
            RadioState::Mismatch(hello)
        }
    }

    /// The update reached `percent` of the image.
    pub fn note_update_progress(&mut self, percent: u8) {
        self.progress = percent;
    }

    /// How much of the image the C6 holds, in percent, as last noted.
    pub fn update_progress(&self) -> u8 {
        self.progress
    }

    /// The P4 sent the C6 `Install` at `now_ms`. Until a hello follows, [`Pair::on_tick`]
    /// resets the C6 every [`INSTALL_WAIT_MS`], and [`Pair::fault`] says it is installing.
    pub fn note_installed(&mut self, now_ms: u64) {
        if matches!(self.state, RadioState::Updating(_)) {
            self.installed_at = Some(now_ms);
            self.resets = 0;
            self.asked_at = None;
            self.silent = false;
        }
    }

    /// The update failed: the C6 refused the image or its install, or stopped answering. It is
    /// [`RadioState::Stale`] if its revision matches, so it still bridges, and no reset
    /// follows.
    pub fn on_update_failed(&mut self) {
        self.installed_at = None;
        if let RadioState::Updating(hello) = &self.state {
            let hello = hello.clone();
            let revision = hello.link_rev == LINK_REVISION;
            self.state =
                if revision { RadioState::Stale(hello) } else { RadioState::Mismatch(hello) };
        }
    }

    /// The C6 sent a packet other than a hello, numbered `seq`.
    pub fn note_seq(&mut self, seq: u32) {
        self.c6_seq = seq;
    }

    /// The host polled at `now_ms`. Arms [`RADIO_SILENT_MS`], unless it is armed already or
    /// the state answers for silence itself; see the module documentation.
    pub fn note_asked(&mut self, now_ms: u64) {
        if self.asked_at.is_none() && self.owes_answer() {
            self.asked_at = Some(now_ms);
        }
    }

    /// A verified packet arrived from the C6, of any kind.
    pub fn note_heard(&mut self) {
        self.asked_at = None;
        self.silent = false;
    }

    /// Whether a poll going unanswered means the radio has stopped.
    fn owes_answer(&self) -> bool {
        self.installed_at.is_none()
            && matches!(
                self.state,
                RadioState::Up(_) | RadioState::Stale(_) | RadioState::Updating(_)
            )
    }

    /// When [`Pair::on_tick`] calls the radio silent, if it has not already.
    fn silent_deadline_ms(&self) -> Option<u64> {
        if self.silent || !self.owes_answer() {
            return None;
        }
        self.asked_at.map(|at| at + RADIO_SILENT_MS)
    }

    /// The P4 clock reached `now_ms`.
    ///
    /// Gives up on a C6 silent since boot, resets one silent since an install, at most
    /// [`TRIAL_BOOTS`] times before giving up on it too, and reports one silent since a poll.
    pub fn on_tick(&mut self, now_ms: u64) -> PairEvent {
        if self.state == RadioState::Waiting && now_ms.saturating_sub(self.boot_ms) >= RADIO_WAIT_MS
        {
            self.state = RadioState::Absent;
            return PairEvent::NewLife;
        }
        if let Some(at) = self.installed_at
            && now_ms.saturating_sub(at) >= INSTALL_WAIT_MS
        {
            if self.resets < TRIAL_BOOTS {
                self.resets += 1;
                self.installed_at = Some(now_ms);
                return PairEvent::ResetRadio;
            }
            self.installed_at = None;
            self.state = RadioState::Absent;
            return PairEvent::NewLife;
        }
        if self.silent_deadline_ms().is_some_and(|at| now_ms >= at) {
            self.silent = true;
            return PairEvent::RadioSilent;
        }
        PairEvent::None
    }

    /// The earliest P4 time at which [`Pair::on_tick`] acts, or `None` while it has nothing
    /// to wait for. A caller sleeps until then instead of polling.
    pub fn next_deadline_ms(&self) -> Option<u64> {
        let waiting = (self.state == RadioState::Waiting).then_some(self.boot_ms + RADIO_WAIT_MS);
        let installed = self.installed_at.map(|at| at + INSTALL_WAIT_MS);
        [waiting, installed, self.silent_deadline_ms()].into_iter().flatten().min()
    }

    /// The C6's current state.
    pub fn state(&self) -> &RadioState {
        &self.state
    }

    /// Whether records flow to and from the C6: it is up, or stale with a matching revision.
    pub fn bridges(&self) -> bool {
        matches!(self.state, RadioState::Up(_) | RadioState::Stale(_))
    }

    /// Whether the C6's records are read: while it bridges, and while it updates speaking this
    /// P4's revision, so its lines about the update reach the host.
    pub fn reads_records(&self) -> bool {
        match &self.state {
            RadioState::Updating(hello) => hello.link_rev == LINK_REVISION,
            _ => self.bridges(),
        }
    }

    fn radio_hello(&self) -> Option<&Hello> {
        match &self.state {
            RadioState::Up(hello)
            | RadioState::Updating(hello)
            | RadioState::Stale(hello)
            | RadioState::Mismatch(hello) => Some(hello),
            RadioState::Waiting | RadioState::Absent => None,
        }
    }

    /// The MAC `Ready` names the bridge by: `None` until the P4 knows which to use.
    pub fn bridge_mac(&self) -> Option<Mac> {
        match &self.state {
            RadioState::Waiting => None,
            RadioState::Absent => Some(self.own_mac),
            RadioState::Up(hello)
            | RadioState::Updating(hello)
            | RadioState::Stale(hello)
            | RadioState::Mismatch(hello) => Some(hello.mac),
        }
    }

    /// Milliseconds since this bridge life began, as the host counts it.
    fn uptime_ms(&self, now_ms: u64) -> u32 {
        match self.radio_hello() {
            Some(hello) => {
                hello.uptime_ms.saturating_add(clamp_u32(now_ms.saturating_sub(self.hello_at_ms)))
            }
            None => clamp_u32(now_ms.saturating_sub(self.boot_ms)),
        }
    }

    /// The `Ready` to announce, with the booted image's `trial`, or `None` while the P4 is still
    /// waiting for the C6.
    pub fn ready(&self, now_ms: u64, trial: Trial) -> Option<Ready> {
        let mac = self.bridge_mac()?;
        let hello = self.radio_hello();
        let (reset_cause, last_phase) = match hello {
            Some(hello) if self.life_from_radio => (hello.reset_cause, hello.last_phase),
            _ => (self.own_cause, self.own_phase),
        };
        let core = ReadyCore {
            mac,
            image: self.own_image.unwrap_or([0; DIGEST_LEN]),
            version: BRIDGE_VERSION,
            trial,
            uptime_ms: self.uptime_ms(now_ms),
        };
        let rest = ReadyRest {
            fw_version: self.own_fw.clone(),
            reset_cause,
            last_phase,
            node_board: self.node_board,
            radio: hello.map(|hello| RadioInfo {
                mac: hello.mac,
                fw_version: hello.fw_version.clone(),
                reset_cause: hello.reset_cause,
                last_phase: hello.last_phase,
                uptime_ms: hello.uptime_ms,
            }),
        };
        Some(Ready { core, rest: Some(rest) })
    }

    /// The fault to tell the host about, if the radio is not usable.
    pub fn fault(&self) -> Option<LogStr> {
        let mut text = LogStr::new();
        match &self.state {
            RadioState::Up(_) | RadioState::Stale(_) | RadioState::Updating(_) if self.silent => {
                let _ = write!(
                    text,
                    "the radio has stopped answering; wartui reset restarts the bridge"
                );
            }
            RadioState::Mismatch(hello) => {
                let _ = write!(
                    text,
                    "radio speaks link revision {}, this P4 speaks {}; update the radio",
                    hello.link_rev, LINK_REVISION
                );
            }
            RadioState::Updating(_) if self.installed_at.is_some() => {
                let _ = write!(text, "{RADIO_UPDATING}: installing the bundled image");
            }
            RadioState::Updating(_) => {
                let _ = write!(text, "{RADIO_UPDATING} to the bundled image ({}%)", self.progress);
            }
            RadioState::Stale(_) => {
                let _ = write!(text, "radio runs another build; the bundled image did not take");
            }
            RadioState::Absent => {
                let _ = write!(text, "the radio coprocessor is not answering");
            }
            RadioState::Waiting | RadioState::Up(_) => return None,
        }
        Some(text)
    }

    /// The C6 reported its counters.
    pub fn note_radio_status(&mut self, status: RadioStatus) {
        self.status = Some(status);
    }

    /// The C6 reported its health.
    pub fn note_radio_health(&mut self, health: RadioHealth) {
        self.health = Some(health);
    }

    /// The `Status` to answer a poll with: `p4`'s counters with the C6's.
    pub fn status(&self, now_ms: u64, p4: P4Counters) -> BridgeToHost {
        let P4Counters {
            host,
            down,
            node_down,
            mut radio_link,
            host_dropped,
            host_uart_errors,
            rx_count,
            rx_oversize,
            fan,
            supply,
            pool,
            planner,
            scan,
            ble,
            present,
            members,
            sd,
            mut bluetooth,
            p4_die_temp,
        } = p4;
        let uptime_ms = self.uptime_ms(now_ms);
        // The bridge uptime that stood `now_ms - at` ago.
        let rebase =
            |at: u32| uptime_ms.saturating_sub(clamp_u32(now_ms.saturating_sub(at.into())));
        let supply = supply.map(|supply| SupplyStats {
            lost_at_ms: supply.lost_at_ms.map(rebase),
            back_at_ms: supply.back_at_ms.map(rebase),
            ..supply
        });
        let mut queues = QueueStats::new();
        let mut radio_up_drops = 0u32;
        if let Some(status) = &self.status {
            for stat in &status.queues {
                if stat.queue.in_dropped_tx() {
                    radio_up_drops = radio_up_drops.saturating_add(stat.dropped);
                }
                let _ = queues.push(*stat);
            }
            radio_link.radio_crc_fail = status.crc_fail;
            radio_link.radio_bad_magic = status.bad_magic;
            radio_link.radio_seq_gap = status.seq_gap;
            radio_link.radio_uart_errors = status.uart_errors;
            bluetooth.counters = status.ble;
            if let Some(central) = &mut bluetooth.central {
                central.phy = status.ble.phy;
                central.interval_us = status.ble.interval_us;
            }
        }
        // The C6's queues leave room for these: 4 + 4 fits in 8.
        let _ = queues.push(down);
        let _ = queues.push(node_down);
        for stat in host {
            let _ = queues.push(stat);
        }
        BridgeToHost::Status {
            rx_count,
            dropped_tx: host_dropped.saturating_add(radio_up_drops),
            uptime_ms,
            rx_oversize,
            queues,
            radio_link,
            host_uart_errors,
            fan,
            supply,
            pool,
            planner,
            scan,
            ble,
            present,
            members,
            sd,
            bluetooth,
            health: BridgeHealth { p4_die_temp, radio: self.health },
        }
    }
}

fn clamp_u32(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}
