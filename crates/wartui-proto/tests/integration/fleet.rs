//! The P4's fleet planner: membership, the cut, the Bluetooth pick, and what goes to each node.
//!
//! The rig plays the nodes: it encodes their heartbeats with the real encoder, delivers what the
//! core sends, and has each node adopt an assignment's epoch the way the firmware does.

use std::collections::BTreeSet;

use wartui_proto::bus::{
    Assign, Board, Capabilities, DieTemp, HEARTBEAT_LEN, Heartbeat, NODE_VERSION, NodeBus, Slot,
    Vdd, Version,
};
use wartui_proto::fleet::{
    BRIDGE_ID, CALIBRATE_ID, Fleet, HEARTBEAT_TIMEOUT_MS, REGROUP_MS, Report, ScanMode, SlotMsg,
    ToSlot, next_epoch, pick_bluetooth,
};
use wartui_proto::mac::Mac;
use wartui_proto::plan::{
    ChannelPool, ChannelSet, Dealer, Even, Job, PlanSettings, Planner, SparseNodes, index_of,
    is_quiet, plan_with,
};
use wartui_proto::reset::ResetCause;

fn slot(byte: u8) -> Slot {
    Slot::from_u8(byte).expect("a slot")
}

/// A synthetic, locally administered address.
fn mac(n: u8) -> Mac {
    [0x02, 0, 0, 0, 0xF1, n]
}

fn beat_body(mac: Mac, version: Version, counter: u32, epoch: u8) -> [u8; HEARTBEAT_LEN] {
    beat_of(mac, Capabilities { version, ..Capabilities::here(Board::Esp32c5) }, counter, epoch)
}

fn beat_of(mac: Mac, capabilities: Capabilities, counter: u32, epoch: u8) -> [u8; HEARTBEAT_LEN] {
    Heartbeat {
        capabilities,
        mac,
        counter,
        epoch,
        wifi_refused: 0,
        ble_refused: 0,
        reset_cause: ResetCause::PowerOn,
        vdd: Vdd::NONE,
        die_temp: DieTemp::NONE,
        heap_free: 0,
        heap_used: 0,
        heap_high_water: 0,
        bus: NodeBus::default(),
    }
    .encode()
}

/// A node as the rig plays it.
#[derive(Clone, Copy)]
struct Node {
    mac: Mac,
    counter: u32,
    epoch: u8,
    radio_off: bool,
}

struct Rig<D = PlanSettings> {
    fleet: Fleet<D>,
    now: u64,
    nodes: [Option<Node>; 14],
}

impl Rig {
    fn new() -> Self {
        Self::with_dealer(PlanSettings::DEFAULT)
    }

    fn started(bluetooth: bool) -> Self {
        let mut rig = Self::new();
        rig.fleet.start(bluetooth, rig.now);
        rig
    }
}

impl<D: Dealer + PartialEq> Rig<D> {
    fn with_dealer(dealer: D) -> Self {
        Self { fleet: Fleet::with_dealer(ChannelPool::All, dealer), now: 1_000, nodes: [None; 14] }
    }

    fn plug(&mut self, byte: u8, n: u8) {
        self.plug_holding(byte, n, 0);
    }

    fn plug_holding(&mut self, byte: u8, n: u8, epoch: u8) {
        self.nodes[usize::from(byte)] =
            Some(Node { mac: mac(n), counter: 1, epoch, radio_off: false });
    }

    fn unplug(&mut self, byte: u8) {
        self.nodes[usize::from(byte)] = None;
        let present =
            (0u8..14).filter(|b| self.nodes[usize::from(*b)].is_some()).fold(0, |m, b| m | 1 << b);
        self.fleet.on_presence(present, self.now);
    }

    /// The node at `byte` turns its radio off, dropping its assignment, as the firmware does.
    fn turn_radio_off(&mut self, byte: u8) {
        let node = self.nodes[usize::from(byte)].as_mut().expect("a node there");
        node.radio_off = true;
        node.epoch = 0;
    }

    fn node(&self, byte: u8) -> Node {
        self.nodes[usize::from(byte)].expect("a node there")
    }

    /// One heartbeat from the node at `byte`, then whatever the core sends.
    fn beat(&mut self, byte: u8) -> Vec<ToSlot> {
        let node = self.nodes[usize::from(byte)].as_mut().expect("a node there");
        node.counter += 1;
        let capabilities =
            Capabilities { radio_off: node.radio_off, ..Capabilities::here(Board::Esp32c5) };
        let body = beat_of(node.mac, capabilities, node.counter, node.epoch);
        self.fleet.on_heartbeat(slot(byte), &body, self.now);
        self.drain()
    }

    fn drain(&mut self) -> Vec<ToSlot> {
        std::iter::from_fn(|| self.fleet.next_send(self.now)).collect()
    }

    /// Deliver `sends`, and have each node take what it was sent.
    fn deliver(&mut self, sends: &[ToSlot]) {
        for send in sends {
            self.fleet.on_delivered(send.id, self.now);
            if let Some(node) = self.nodes[usize::from(send.slot.as_u8())].as_mut() {
                node.epoch = match send.msg {
                    SlotMsg::Assign(assign) => assign.epoch,
                    SlotMsg::Stop => 0,
                };
            }
        }
    }

    /// Every node beats once, and what is sent is delivered.
    fn round(&mut self) -> Vec<ToSlot> {
        let mut all = Vec::new();
        for byte in 0..14 {
            if self.nodes[usize::from(byte)].is_some() {
                let sends = self.beat(byte);
                self.deliver(&sends);
                all.extend(sends);
            }
        }
        all
    }

    /// One heartbeat from the node at `byte`, then its membership change's regroup, returning
    /// everything sent.
    fn join(&mut self, byte: u8) -> Vec<ToSlot> {
        let mut sends = self.beat(byte);
        sends.extend(self.regroup());
        sends
    }

    /// Let a membership change's window run out, tick, and return what the core sends.
    fn regroup(&mut self) -> Vec<ToSlot> {
        self.now += REGROUP_MS;
        self.fleet.on_tick(self.now);
        self.drain()
    }

    /// Rounds, each followed by a regroup, until the fleet sends nothing, returning everything
    /// sent.
    fn settle(&mut self) -> Vec<ToSlot> {
        let mut all = Vec::new();
        for _ in 0..5 {
            let mut sends = self.round();
            let regrouped = self.regroup();
            self.deliver(&regrouped);
            sends.extend(regrouped);
            if sends.is_empty() {
                return all;
            }
            all.extend(sends);
        }
        panic!("the fleet never settled");
    }

    fn report(&self) -> Report {
        self.fleet.report()
    }
}

fn assigns(sends: &[ToSlot]) -> Vec<(u8, Assign)> {
    sends
        .iter()
        .filter_map(|send| match send.msg {
            SlotMsg::Assign(assign) => Some((send.slot.as_u8(), assign)),
            SlotMsg::Stop => None,
        })
        .collect()
}

fn stops(sends: &[ToSlot]) -> Vec<u8> {
    sends.iter().filter(|send| send.msg == SlotMsg::Stop).map(|send| send.slot.as_u8()).collect()
}

/// The shares as (slot, channels, ble).
fn shares(report: &Report) -> Vec<(u8, ChannelSet, bool)> {
    report.shares.iter().map(|share| (share.slot.as_u8(), share.channels, share.ble)).collect()
}

/// The shares' channels are disjoint and cover the pool.
fn assert_partition(report: &Report) {
    let mut seen = BTreeSet::new();
    for share in &report.shares {
        for index in share.channels.indices() {
            assert!(seen.insert(index), "channel index {index} dealt twice");
        }
    }
    let pool: BTreeSet<u8> = report.pool.channels().indices().collect();
    assert_eq!(seen, pool, "the shares cover the pool exactly");
}

/// Every Wi-Fi share is non-empty and every empty one carries the Bluetooth flag.
fn assert_no_empty_wifi(sends: &[ToSlot]) {
    for (byte, assign) in assigns(sends) {
        assert!(
            !assign.channels.is_empty() || assign.scan_ble(),
            "slot {byte} was sent an empty set without the Bluetooth flag"
        );
    }
}

// ---- pick_bluetooth ----

#[test]
fn pick_bluetooth_returns_none_when_fewer_than_two_slots() {
    assert_eq!(pick_bluetooth(None, 0), None);
    assert_eq!(pick_bluetooth(None, slot(3).bit()), None);
    assert_eq!(pick_bluetooth(Some(slot(3)), slot(3).bit()), None);
}

#[test]
fn pick_bluetooth_keeps_current_when_still_assignable() {
    let mask = slot(0).bit() | slot(4).bit() | slot(13).bit();
    assert_eq!(pick_bluetooth(Some(slot(4)), mask), Some(slot(4)));
}

#[test]
fn pick_bluetooth_takes_highest_slot_when_current_is_gone_or_none() {
    let mask = slot(0).bit() | slot(4).bit() | slot(13).bit();
    assert_eq!(pick_bluetooth(None, mask), Some(slot(13)));
    assert_eq!(pick_bluetooth(Some(slot(7)), mask), Some(slot(13)));
    assert_eq!(pick_bluetooth(None, slot(0).bit() | slot(1).bit()), Some(slot(1)));
}

// ---- epochs ----

#[test]
fn fleet_next_epoch_skips_counter_when_its_wire_epoch_is_held() {
    let mut last = 0;
    assert_eq!(next_epoch(&mut last, Some(1)), 2);
    assert_eq!(next_epoch(&mut last, None), 3);
    assert_eq!(next_epoch(&mut last, Some(0)), 4);
    // Counter 256 narrows to wire epoch 1 again.
    let mut last = 255;
    assert_eq!(next_epoch(&mut last, Some(1)), 257);
}

#[test]
fn fleet_skips_held_epoch_when_dealing_first_assignment() {
    let mut rig = Rig::started(false);
    rig.plug_holding(0, 1, 1);
    let sends = rig.join(0);
    let sent = assigns(&sends);
    assert_eq!(sent.len(), 1);
    assert_ne!(sent[0].1.epoch, 1, "the node discards the epoch it holds");
    assert_ne!(sent[0].1.epoch, 0);
}

// ---- the cut ----

#[test]
fn fleet_partitions_whole_pool_when_nodes_join() {
    let mut rig = Rig::started(false);
    for (byte, n) in [(0, 1), (3, 2), (9, 3)] {
        rig.plug(byte, n);
        rig.settle();
        assert_partition(&rig.report());
    }
    let report = rig.report();
    let slots: Vec<u8> = report.shares.iter().map(|share| share.slot.as_u8()).collect();
    assert_eq!(slots, [0, 3, 9], "shares in slot order");
    assert!(report.shares.iter().all(|share| !share.ble && !share.channels.is_empty()));
    assert!(report.unreachable.is_empty());
}

#[test]
fn fleet_sends_assign_when_member_joins() {
    let mut rig = Rig::started(false);
    rig.plug(2, 1);
    let sends = rig.join(2);
    assert_eq!(assigns(&sends).len(), 1);
    assert_eq!(sends[0].slot, slot(2));
    match sends[0].msg {
        SlotMsg::Assign(assign) => assert_eq!(assign.channels, ChannelPool::All.channels()),
        SlotMsg::Stop => panic!("a joiner is assigned"),
    }
}

#[test]
fn fleet_orders_plan_by_slot_when_nodes_join_out_of_order() {
    // The same fleet, joined in two orders, cuts the same shares per slot.
    let mut one = Rig::started(false);
    let mut two = Rig::started(false);
    for byte in [5, 1, 9] {
        one.plug(byte, byte);
    }
    for byte in [9, 5, 1] {
        two.plug(byte, byte);
    }
    one.settle();
    two.settle();
    assert_eq!(shares(&one.report()), shares(&two.report()));
}

#[test]
fn fleet_recuts_every_share_when_node_joins() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    let before = shares(&rig.report());
    rig.plug(2, 3);
    let sends = rig.settle();
    let after = shares(&rig.report());
    assert_ne!(before, after);
    assert_partition(&rig.report());
    let sent: BTreeSet<u8> = assigns(&sends).iter().map(|(byte, _)| *byte).collect();
    assert_eq!(sent, BTreeSet::from([0, 1, 2]), "every changed share is sent");
}

#[test]
fn fleet_redeals_share_when_presence_shows_slot_absent() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.plug(4, 2);
    rig.settle();
    rig.unplug(4);
    let sends = rig.regroup();
    assert_eq!(shares(&rig.report()), [(0, ChannelPool::All.channels(), false)]);
    assert!(sends.iter().all(|send| send.slot == slot(0)), "nothing to the absent slot");
    assert_eq!(assigns(&sends).len(), 1);
}

#[test]
fn fleet_keeps_slot_out_of_plan_when_present_without_heartbeat() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.settle();
    rig.unplug(0);
    // The slot answers the bus again, but no heartbeat has said who is there.
    rig.fleet.on_presence(slot(0).bit(), rig.now);
    assert!(rig.drain().is_empty());
    assert!(rig.report().shares.is_empty());
    // A heartbeat brings it back.
    rig.plug(0, 1);
    assert_eq!(assigns(&rig.join(0)).len(), 1);
}

#[test]
fn fleet_drops_member_when_heartbeat_times_out() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    let heard = rig.now;
    rig.now = heard + HEARTBEAT_TIMEOUT_MS - 1;
    rig.beat(0);
    rig.fleet.on_tick(rig.now);
    assert_eq!(rig.report().shares.len(), 2, "inside the timeout");
    rig.now = heard + HEARTBEAT_TIMEOUT_MS;
    rig.fleet.on_tick(rig.now);
    let sends = rig.regroup();
    assert_eq!(shares(&rig.report()), [(0, ChannelPool::All.channels(), false)]);
    assert_eq!(assigns(&sends).iter().map(|(byte, _)| *byte).collect::<Vec<_>>(), [0]);
    // The silent node still answers the bus, so it is told to idle.
    assert_eq!(stops(&sends), [1]);
}

#[test]
fn fleet_recuts_when_pool_changes() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    rig.fleet.take_report();
    rig.fleet.set_pool(ChannelPool::Us, rig.now);
    let sends = rig.drain();
    assert_eq!(assigns(&sends).len(), 2);
    let report = rig.fleet.take_report().expect("a change");
    assert_eq!(report.pool, ChannelPool::Us);
    assert_partition(&report);
    assert_eq!(rig.fleet.pool(), ChannelPool::Us);
}

#[test]
fn fleet_keeps_plan_when_pool_set_unchanged() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.settle();
    rig.fleet.take_report();
    rig.fleet.set_pool(ChannelPool::All, rig.now);
    assert!(rig.drain().is_empty());
    assert!(rig.fleet.take_report().is_none());
}

// ---- a phone's channel list ----

/// The set naming `channels`.
fn channel_set(channels: &[u8]) -> ChannelSet {
    let mut set = ChannelSet::empty();
    for &channel in channels {
        set.insert(index_of(channel).expect("a table channel"));
    }
    set
}

/// Every channel index the shares hold.
fn dealt(report: &Report) -> ChannelSet {
    report.shares.iter().fold(ChannelSet::empty(), |all, share| {
        ChannelSet::from_bits(all.bits() | share.channels.bits())
    })
}

/// A started fleet with nodes in slots 0 to `count - 1`, settled.
fn settled(count: u8) -> Rig {
    settled_with(PlanSettings::DEFAULT, count)
}

/// [`settled`], cutting with `dealer`.
fn settled_with(dealer: PlanSettings, count: u8) -> Rig {
    let mut rig = Rig::with_dealer(dealer);
    rig.fleet.start(false, rig.now);
    for byte in 0..count {
        rig.plug(byte, byte + 1);
    }
    rig.settle();
    rig
}

#[test]
fn fleet_deals_only_the_list_when_a_phone_names_channels() {
    let mut rig = settled(3);
    let list = channel_set(&[1, 6, 11, 36]);
    rig.fleet.set_channels(Some(list), rig.now);
    rig.settle();
    let report = rig.report();
    assert_eq!(dealt(&report), list);
    let held: u32 = report.shares.iter().map(|share| share.channels.len()).sum();
    assert_eq!(held, list.len(), "each channel dealt once");
}

#[test]
fn fleet_deals_listed_channel_outside_the_pool_when_list_names_it() {
    // The list outranks the pool: 12 is in no US share, and a phone may still ask for it.
    let mut rig = settled(2);
    rig.fleet.set_pool(ChannelPool::Us, rig.now);
    rig.fleet.set_channels(Some(channel_set(&[1, 12])), rig.now);
    rig.settle();
    assert_eq!(dealt(&rig.report()), channel_set(&[1, 12]));
}

#[test]
fn fleet_never_deals_channel_14_when_list_names_it() {
    let mut rig = settled(2);
    rig.fleet.set_channels(Some(channel_set(&[1, 14])), rig.now);
    rig.settle();
    assert_eq!(dealt(&rig.report()), channel_set(&[1]));
}

#[test]
fn fleet_deals_pool_when_list_holds_only_channel_14() {
    let mut rig = settled(2);
    rig.fleet.set_channels(Some(channel_set(&[14])), rig.now);
    rig.settle();
    assert_partition(&rig.report());
}

#[test]
fn fleet_recuts_under_new_epochs_and_sends_at_once_when_list_changes() {
    let mut rig = settled(2);
    let before: Vec<u8> = rig.report().shares.iter().map(|share| share.epoch).collect();
    rig.fleet.take_report();
    rig.fleet.set_channels(Some(channel_set(&[1, 6, 11])), rig.now);
    let sends = rig.drain();
    let sent: Vec<(u8, u8)> =
        assigns(&sends).iter().map(|(byte, assign)| (*byte, assign.epoch)).collect();
    assert_eq!(sent.iter().map(|(byte, _)| *byte).collect::<Vec<_>>(), [0, 1]);
    for ((_, epoch), old) in sent.iter().zip(&before) {
        assert_ne!(epoch, old, "a changed share takes a new epoch");
    }
    let report = rig.fleet.take_report().expect("a change");
    assert_eq!(dealt(&report), channel_set(&[1, 6, 11]));
}

#[test]
fn fleet_keeps_plan_and_sends_nothing_when_same_list_set_again() {
    let mut rig = settled(2);
    rig.fleet.set_channels(Some(channel_set(&[1, 6])), rig.now);
    rig.settle();
    rig.fleet.take_report();
    rig.fleet.set_channels(Some(channel_set(&[1, 6])), rig.now);
    assert!(rig.drain().is_empty());
    assert!(rig.fleet.take_report().is_none());
}

#[test]
fn fleet_deals_pool_when_list_cleared() {
    let mut rig = settled(3);
    rig.fleet.set_channels(Some(channel_set(&[36, 40])), rig.now);
    rig.settle();
    rig.fleet.set_channels(None, rig.now);
    rig.settle();
    assert_partition(&rig.report());
}

#[test]
fn fleet_gives_every_member_a_channel_when_list_is_shorter_than_fleet() {
    let mut rig = settled(5);
    rig.fleet.set_channels(Some(channel_set(&[1, 6])), rig.now);
    let sends = rig.settle();
    assert_no_empty_wifi(&sends);
    let report = rig.report();
    assert_eq!(report.shares.len(), 5);
    assert!(report.shares.iter().all(|share| share.channels.len() == 1));
    assert_eq!(dealt(&report), channel_set(&[1, 6]));
}

// ---- the dealer ----

const EVEN: PlanSettings = PlanSettings { planner: Planner::Even, sparse_nodes: SparseNodes::AUTO };

const WEIGHTED: PlanSettings =
    PlanSettings { planner: Planner::Weighted, sparse_nodes: SparseNodes::AUTO };

/// The shares the report lists, by slot.
fn channels_by_slot(report: &Report) -> Vec<(u8, ChannelSet)> {
    report.shares.iter().map(|share| (share.slot.as_u8(), share.channels)).collect()
}

#[test]
fn fleet_recuts_and_sends_changed_shares_when_dealer_changes_on_ten_members() {
    let mut rig = settled_with(EVEN, 10);
    rig.fleet.set_pool(ChannelPool::Us, rig.now);
    rig.settle();
    let before = channels_by_slot(&rig.report());
    rig.fleet.take_report();

    rig.fleet.set_dealer(WEIGHTED, rig.now);
    let sends = rig.drain();
    assert_no_empty_wifi(&sends);
    let report = rig.fleet.take_report().expect("the shares changed");
    let after = channels_by_slot(&report);
    let want = plan_with(ChannelPool::Us.channels(), &[Job::Wifi; 10], &WEIGHTED).expect("valid");
    for (member, (_, channels)) in (0u8..).zip(&after) {
        assert_eq!(want.channels_for(member), Some(*channels), "member {member}");
    }
    let changed: Vec<u8> =
        before.iter().zip(&after).filter(|(old, new)| old != new).map(|(old, _)| old.0).collect();
    assert!(!changed.is_empty());
    let sent: Vec<u8> = assigns(&sends).iter().map(|(byte, _)| *byte).collect();
    assert_eq!(sent, changed, "every changed share and only those");
    assert_eq!(*rig.fleet.dealer(), WEIGHTED);

    rig.deliver(&sends);
    rig.settle();
    rig.fleet.set_dealer(WEIGHTED, rig.now);
    assert!(rig.drain().is_empty(), "the same dealer again");
    assert!(rig.fleet.take_report().is_none());
}

#[test]
fn fleet_sends_nothing_when_dealer_changes_on_three_members() {
    // Three Wi-Fi slots are too few to weight, so the weighted deal is the even one.
    let mut rig = settled_with(EVEN, 3);
    rig.fleet.take_report();
    rig.fleet.set_dealer(WEIGHTED, rig.now);
    assert!(rig.drain().is_empty());
    assert!(rig.fleet.take_report().is_none());
    assert_eq!(*rig.fleet.dealer(), WEIGHTED);
}

#[test]
fn fleet_puts_quiet_channels_on_sparse_nodes_when_weighted_phone_list_holds_them() {
    let mut rig = settled_with(WEIGHTED, 10);
    let busy = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 36, 44, 157, 100, 149, 153, 48, 40, 161, 112];
    let list = channel_set(&[&busy[..], &[52, 56, 60, 64]].concat());
    rig.fleet.set_channels(Some(list), rig.now);
    rig.settle();
    let report = rig.report();
    assert_eq!(dealt(&report), list);
    for share in &report.shares {
        let quiet = share.channels.indices().filter(|idx| is_quiet(*idx)).count();
        if share.slot.as_u8() >= 8 {
            assert_eq!(quiet, share.channels.len() as usize, "slot {} is sparse", share.slot);
        } else {
            assert_eq!(quiet, 0, "slot {} is busy", share.slot);
        }
    }
}

#[test]
fn fleet_deals_short_phone_list_as_even_when_weighted() {
    let list = channel_set(&[1, 6, 36, 52, 56]);
    let mut even = settled_with(EVEN, 10);
    let mut weighted = settled_with(WEIGHTED, 10);
    for rig in [&mut even, &mut weighted] {
        rig.fleet.set_channels(Some(list), rig.now);
        rig.settle();
    }
    assert_eq!(channels_by_slot(&weighted.report()), channels_by_slot(&even.report()));
}

/// The even deal, with the shares in reverse slot order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Backwards;

impl Dealer for Backwards {
    fn deal(&self, channels: ChannelSet, shares: &mut [ChannelSet]) {
        Even.deal(channels, shares);
        shares.reverse();
    }
}

#[test]
fn fleet_sends_fake_dealers_shares_when_built_with_dealer() {
    let mut rig = Rig::with_dealer(Backwards);
    rig.fleet.start(false, rig.now);
    for byte in [0, 4, 9] {
        rig.plug(byte, byte + 1);
    }
    let sends = rig.settle();
    let want = plan_with(ChannelPool::All.channels(), &[Job::Wifi; 3], &Even).expect("valid");
    let sent: Vec<(u8, ChannelSet)> =
        assigns(&sends).iter().map(|(byte, assign)| (*byte, assign.channels)).collect();
    let expected: Vec<(u8, ChannelSet)> = [(0, 2), (4, 1), (9, 0)]
        .into_iter()
        .map(|(byte, member)| (byte, want.channels_for(member).expect("assigned")))
        .collect();
    assert_eq!(channels_by_slot(&rig.report()), expected);
    for (byte, channels) in &expected {
        assert!(sent.contains(&(*byte, *channels)), "slot {byte} was sent its share");
    }
}

#[test]
fn fleet_keeps_epoch_and_sends_nothing_when_plan_settled() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    let report = rig.report();
    for _ in 0..3 {
        assert!(rig.round().is_empty());
    }
    assert_eq!(rig.report(), report);
}

#[test]
fn fleet_keeps_epoch_when_recut_leaves_share_unchanged() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.settle();
    let before = rig.report().shares[0];
    // A lone node keeps Wi-Fi, so the mode change re-cuts to the same share.
    rig.fleet.start(true, rig.now);
    assert!(rig.drain().is_empty());
    assert_eq!(rig.report().shares[0], before);
    assert_eq!(rig.fleet.mode(), ScanMode::WifiBluetooth);
}

// ---- Bluetooth ----

#[test]
fn fleet_keeps_wifi_when_lone_node_in_bluetooth_mode() {
    let mut rig = Rig::started(true);
    rig.plug(3, 1);
    rig.settle();
    assert_eq!(rig.fleet.bluetooth(), None);
    assert_eq!(shares(&rig.report()), [(3, ChannelPool::All.channels(), false)]);
    assert!(rig.report().unreachable.is_empty());
}

#[test]
fn fleet_picks_bluetooth_when_second_node_joins() {
    let mut rig = Rig::started(true);
    rig.plug(3, 1);
    rig.settle();
    rig.plug(5, 2);
    let sends = rig.settle();
    assert_no_empty_wifi(&sends);
    assert_eq!(rig.fleet.bluetooth(), Some(slot(5)));
    assert_eq!(
        shares(&rig.report()),
        [(3, ChannelPool::All.channels(), false), (5, ChannelSet::empty(), true)]
    );
}

#[test]
fn fleet_keeps_one_bluetooth_scanner_when_fleet_grows() {
    let mut rig = Rig::started(true);
    let mut sent = Vec::new();
    for byte in 0..6 {
        rig.plug(byte, byte);
        sent.extend(rig.settle());
        let ble = rig.report().shares.iter().filter(|share| share.ble).count();
        assert_eq!(ble, usize::from(byte >= 1), "at most one scanner, with {} nodes", byte + 1);
        assert_partition(&rig.report());
    }
    assert_no_empty_wifi(&sent);
}

#[test]
fn fleet_keeps_bluetooth_pick_when_higher_slot_joins() {
    let mut rig = Rig::started(true);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    assert_eq!(rig.fleet.bluetooth(), Some(slot(1)));
    rig.plug(6, 3);
    rig.settle();
    assert_eq!(rig.fleet.bluetooth(), Some(slot(1)), "the pick is sticky");
}

#[test]
fn fleet_moves_bluetooth_pick_when_picked_node_leaves() {
    let mut rig = Rig::started(true);
    rig.plug(0, 1);
    rig.plug(6, 3);
    rig.settle();
    rig.plug(1, 2);
    rig.settle();
    assert_eq!(rig.fleet.bluetooth(), Some(slot(6)));
    rig.unplug(6);
    let sends = rig.regroup();
    assert_eq!(rig.fleet.bluetooth(), Some(slot(1)), "the highest left");
    // Both ends of the move are re-cut: slot 1 to the scan, slot 0 to the whole pool.
    let sent = assigns(&sends);
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().any(|(byte, a)| *byte == 1 && a.scan_ble() && a.channels.is_empty()));
    assert!(sent.iter().any(|(byte, a)| *byte == 0 && a.channels == ChannelPool::All.channels()));
}

#[test]
fn fleet_returns_lone_node_to_wifi_when_other_node_leaves() {
    let mut rig = Rig::started(true);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    rig.unplug(0);
    let sends = rig.regroup();
    assert_eq!(rig.fleet.bluetooth(), None);
    let sent = assigns(&sends);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, 1);
    assert!(!sent[0].1.scan_ble());
    assert_eq!(sent[0].1.channels, ChannelPool::All.channels());
}

#[test]
fn fleet_drops_bluetooth_when_mode_returns_to_wifi() {
    let mut rig = Rig::started(true);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    rig.fleet.start(false, rig.now);
    let sends = rig.drain();
    assert_eq!(rig.fleet.bluetooth(), None);
    assert!(assigns(&sends).iter().all(|(_, a)| !a.scan_ble()));
    rig.settle();
    assert_partition(&rig.report());
    assert!(rig.report().shares.iter().all(|share| !share.ble));
}

// ---- membership ----

#[test]
fn fleet_never_admits_node_when_version_is_undrivable() {
    let mut rig = Rig::started(false);
    let older = Version::new(NODE_VERSION.major, NODE_VERSION.minor.wrapping_sub(1), 0);
    rig.fleet.on_heartbeat(slot(0), &beat_body(mac(1), older, 1, 7), rig.now);
    assert!(rig.drain().is_empty(), "neither an Assign nor a Stop");
    assert!(rig.report().shares.is_empty());
    assert_eq!(rig.fleet.next_deadline_ms(), None);
}

#[test]
fn fleet_never_admits_node_when_heartbeat_does_not_decode() {
    let mut rig = Rig::started(false);
    let body = beat_body(mac(1), NODE_VERSION, 1, 7);
    rig.fleet.on_heartbeat(slot(0), &body[..20], rig.now);
    rig.fleet.on_heartbeat(slot(1), &body[..3], rig.now);
    assert!(rig.drain().is_empty());
    assert!(rig.report().shares.is_empty());
}

#[test]
fn fleet_withdraws_member_at_once_when_heartbeat_names_another_minor() {
    let mut rig = Rig::started(true);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    assert_eq!(rig.fleet.bluetooth(), Some(slot(1)));
    let newer = Version::new(NODE_VERSION.major, NODE_VERSION.minor + 1, 0);
    let node = rig.node(1);
    rig.fleet.on_heartbeat(slot(1), &beat_body(node.mac, newer, 9, node.epoch), rig.now);
    let mut sends = rig.drain();
    sends.extend(rig.regroup());
    assert!(sends.iter().all(|send| send.slot == slot(0)), "nothing to the undrivable node");
    assert_eq!(rig.fleet.bluetooth(), None);
    assert_eq!(shares(&rig.report()), [(0, ChannelPool::All.channels(), false)]);
}

#[test]
fn fleet_deals_channels_to_the_rest_when_member_turns_its_radio_off() {
    let mut rig = Rig::started(false);
    for byte in 0..3 {
        rig.plug(byte, byte + 1);
    }
    rig.settle();
    rig.turn_radio_off(1);
    let mut sends = rig.beat(1);
    assert_eq!(rig.fleet.member_count(), 2, "it stops counting at once");
    sends.extend(rig.regroup());
    assert!(sends.iter().all(|send| send.slot != slot(1)), "nothing to the silent node");
    assert!(!rig.fleet.is_member(slot(1)));
    let report = rig.report();
    assert_eq!(shares(&report).iter().map(|(byte, ..)| *byte).collect::<Vec<_>>(), [0, 2]);
    assert_partition(&report);
}

#[test]
fn fleet_never_picks_node_for_bluetooth_when_its_radio_is_off() {
    let mut rig = Rig::started(true);
    for byte in 0..3 {
        rig.plug(byte, byte + 1);
    }
    // The highest slot, which the pick would take.
    rig.turn_radio_off(2);
    rig.settle();
    assert_eq!(rig.fleet.bluetooth(), Some(slot(1)));
}

#[test]
fn fleet_moves_bluetooth_pick_when_picked_node_turns_its_radio_off() {
    let mut rig = Rig::started(true);
    for byte in 0..3 {
        rig.plug(byte, byte + 1);
    }
    rig.settle();
    let held = rig.fleet.bluetooth().expect("a pick").as_u8();
    rig.turn_radio_off(held);
    rig.settle();
    let moved = rig.fleet.bluetooth().expect("another pick");
    assert_ne!(moved, slot(held));
    assert!(shares(&rig.report()).iter().all(|(byte, ..)| *byte != held));
    assert_partition(&rig.report());
}

#[test]
fn fleet_deals_to_node_again_when_heartbeat_says_its_radio_is_on() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.turn_radio_off(1);
    rig.settle();
    assert_eq!(shares(&rig.report()), [(0, ChannelPool::All.channels(), false)]);
    // Restarted, with its radio on.
    rig.plug(1, 2);
    let sends = rig.settle();
    assert!(assigns(&sends).iter().any(|(byte, _)| *byte == 1));
    assert_eq!(rig.report().shares.len(), 2);
    assert_partition(&rig.report());
}

#[test]
fn fleet_reassigns_slot_when_another_mac_heartbeats_from_it() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.settle();
    let epoch = rig.node(0).epoch;
    // Another node, holding by chance the epoch the slot's share carries.
    rig.plug_holding(0, 2, epoch);
    let sends = rig.join(0);
    let sent = assigns(&sends);
    assert_eq!(sent.len(), 1, "the newcomer is told its share");
    assert_ne!(sent[0].1.epoch, epoch);
    assert_eq!(sent[0].1.channels, ChannelPool::All.channels());
}

#[test]
fn fleet_counts_heartbeat_as_presence_when_slot_not_yet_reported() {
    let mut rig = Rig::started(false);
    rig.fleet.on_presence(0, rig.now);
    rig.plug(4, 1);
    assert_eq!(assigns(&rig.join(4)).len(), 1);
}

// ---- regrouping ----

/// Unplug every slot in `bytes`, `gap_ms` apart, as the driver does: drain and take the report
/// after each. Returns what was sent and how many reports were taken.
fn leave_apart(rig: &mut Rig, bytes: &[u8], gap_ms: u64) -> (Vec<ToSlot>, usize) {
    let mut sent = Vec::new();
    let mut reports = 0;
    for &byte in bytes {
        rig.now += gap_ms;
        rig.unplug(byte);
        sent.extend(rig.drain());
        reports += usize::from(rig.fleet.take_report().is_some());
    }
    (sent, reports)
}

#[test]
fn fleet_cuts_once_when_every_member_leaves_within_regroup() {
    let mut rig = settled(14);
    rig.fleet.take_report();
    let bytes: Vec<u8> = (0..14).collect();
    // The node supply drops: both buses empty within 280 ms.
    let (mut sent, mut reports) = leave_apart(&mut rig, &bytes, 20);
    sent.extend(rig.regroup());
    reports += usize::from(rig.fleet.take_report().is_some());
    assert!(sent.is_empty(), "no node is dealt a share it is about to drop");
    assert_eq!(reports, 1);
    assert!(rig.report().shares.is_empty());
}

#[test]
fn fleet_sends_survivor_one_assign_when_rest_leave_within_regroup() {
    let mut rig = settled(14);
    rig.fleet.take_report();
    let bytes: Vec<u8> = (1..14).collect();
    let (mut sent, mut reports) = leave_apart(&mut rig, &bytes, 20);
    assert!(sent.is_empty(), "nothing before the window closes");
    sent.extend(rig.regroup());
    reports += usize::from(rig.fleet.take_report().is_some());
    let sent = assigns(&sent);
    assert_eq!(sent.len(), 1, "one cut");
    assert_eq!(sent[0].0, 0, "nothing to a leaving slot");
    assert_eq!(sent[0].1.channels, ChannelPool::All.channels());
    assert_eq!(reports, 1);
    assert_eq!(shares(&rig.report()), [(0, ChannelPool::All.channels(), false)]);
}

#[test]
fn fleet_waits_regroup_before_cutting_when_member_leaves() {
    let mut rig = settled(3);
    let before = shares(&rig.report());
    let left = rig.now;
    rig.unplug(2);
    assert!(rig.drain().is_empty());
    rig.now = left + REGROUP_MS - 1;
    rig.fleet.on_tick(rig.now);
    assert!(rig.drain().is_empty(), "inside the window");
    assert_eq!(shares(&rig.report()), before[..2], "the rest keep their shares");
    rig.now = left + REGROUP_MS;
    rig.fleet.on_tick(rig.now);
    let sent: Vec<u8> = assigns(&rig.drain()).iter().map(|(byte, _)| *byte).collect();
    assert_eq!(sent, [0, 1]);
    assert_partition(&rig.report());
}

#[test]
fn fleet_cuts_once_when_nodes_return_within_regroup() {
    let mut rig = Rig::started(false);
    rig.fleet.take_report();
    let first = rig.now;
    let mut sent = Vec::new();
    let mut reports = 0;
    for byte in 0..7 {
        rig.now = first + u64::from(byte) * 60;
        rig.plug(byte, byte + 1);
        sent.extend(rig.beat(byte));
        reports += usize::from(rig.fleet.take_report().is_some());
    }
    assert!(sent.is_empty(), "nothing before the window closes");
    assert_eq!(reports, 0);
    rig.now = first + REGROUP_MS;
    rig.fleet.on_tick(rig.now);
    let sent: Vec<u8> = assigns(&rig.drain()).iter().map(|(byte, _)| *byte).collect();
    assert_eq!(sent, (0..7).collect::<Vec<u8>>(), "one Assign each");
    assert!(rig.fleet.take_report().is_some());
    assert_partition(&rig.report());
}

#[test]
fn fleet_reports_regroup_deadline_when_window_open() {
    let mut rig = settled(3);
    let left = rig.now;
    rig.unplug(2);
    assert_eq!(rig.fleet.next_deadline_ms(), Some(left + REGROUP_MS));
    // A later change joins the window rather than stretching it.
    rig.now += 100;
    rig.unplug(1);
    assert_eq!(rig.fleet.next_deadline_ms(), Some(left + REGROUP_MS));
}

/// A settled fleet of three whose slot 2 has just left, with the window open.
fn regrouping() -> (Rig, u64) {
    let mut rig = settled(3);
    rig.unplug(2);
    let window = rig.now + REGROUP_MS;
    assert_eq!(rig.fleet.next_deadline_ms(), Some(window));
    (rig, window)
}

/// The window is closed: the deadline is a heartbeat timeout, and its time cuts nothing more.
fn assert_regroup_closed(rig: &mut Rig, window: u64) {
    let deadline = rig.fleet.next_deadline_ms().expect("members");
    assert!(deadline > window, "the deadline is a member's timeout");
    rig.now = window;
    rig.fleet.on_tick(rig.now);
    assert!(rig.drain().is_empty());
}

#[test]
fn fleet_stops_at_once_when_stopped_with_regroup_open() {
    let (mut rig, window) = regrouping();
    rig.fleet.stop(rig.now);
    assert_eq!(stops(&rig.drain()), [0, 1]);
    assert_regroup_closed(&mut rig, window);
}

#[test]
fn fleet_starts_at_once_when_started_with_regroup_open() {
    let mut rig = settled(3);
    rig.fleet.stop(rig.now);
    let stop = rig.drain();
    rig.deliver(&stop);
    // A node leaves while stopped, and a start follows inside its window.
    rig.unplug(2);
    let window = rig.now + REGROUP_MS;
    assert_eq!(rig.fleet.next_deadline_ms(), Some(window));
    rig.fleet.start(false, rig.now);
    let sent: Vec<u8> = assigns(&rig.drain()).iter().map(|(byte, _)| *byte).collect();
    assert_eq!(sent, [0, 1]);
    assert_partition(&rig.report());
    assert_regroup_closed(&mut rig, window);
}

#[test]
fn fleet_recuts_at_once_when_pool_changes_with_regroup_open() {
    let (mut rig, window) = regrouping();
    rig.fleet.set_pool(ChannelPool::Us, rig.now);
    let sent: Vec<u8> = assigns(&rig.drain()).iter().map(|(byte, _)| *byte).collect();
    assert_eq!(sent, [0, 1]);
    assert_partition(&rig.report());
    assert_eq!(rig.report().pool, ChannelPool::Us);
    assert_regroup_closed(&mut rig, window);
}

#[test]
fn fleet_sends_one_assign_and_no_stop_when_member_returns_within_regroup() {
    let mut rig = settled(3);
    let held = rig.node(2).epoch;
    assert_ne!(held, 0);
    rig.unplug(2);
    // The same node is back inside the window, still scanning its old share.
    rig.now += 100;
    rig.plug_holding(2, 3, held);
    let mut sent = rig.beat(2);
    assert!(sent.is_empty(), "nothing before the window closes");
    sent.extend(rig.regroup());
    assert!(stops(&sent).is_empty(), "no Stop idles it until the cut");
    let sent = assigns(&sent);
    assert_eq!(sent.len(), 1, "one Assign");
    assert_eq!(sent[0].0, 2);
    assert_ne!(sent[0].1.epoch, held);
    assert_partition(&rig.report());
}

#[test]
fn fleet_stops_joiner_at_once_when_stopped_with_regroup_open() {
    let mut rig = settled(3);
    rig.fleet.stop(rig.now);
    let stop = rig.drain();
    rig.deliver(&stop);
    rig.unplug(2);
    assert!(rig.fleet.next_deadline_ms().is_some(), "the window is open");
    // A node still scanning from the P4's last life joins inside the window.
    rig.plug_holding(5, 6, 7);
    let sent = rig.beat(5);
    assert_eq!(stops(&sent), [5]);
    assert!(assigns(&sent).is_empty());
    rig.deliver(&sent);
    assert!(rig.regroup().is_empty());
}

/// The whole channel set to the first share, and nothing to the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FirstOnly;

impl Dealer for FirstOnly {
    fn deal(&self, channels: ChannelSet, shares: &mut [ChannelSet]) {
        if let Some(first) = shares.first_mut() {
            *first = channels;
        }
    }
}

#[test]
fn fleet_stops_joiner_at_cut_when_scanning_cut_leaves_it_idle() {
    let mut rig = Rig::with_dealer(FirstOnly);
    rig.fleet.start(false, rig.now);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    // A node still scanning from the P4's last life joins, opening the window, and the cut
    // gives it nothing.
    rig.plug_holding(5, 6, 7);
    assert!(rig.beat(5).is_empty(), "nothing before the window closes");
    let sent = rig.regroup();
    assert_eq!(stops(&sent), [5]);
    assert!(assigns(&sent).is_empty());
    rig.deliver(&sent);
    assert!(rig.beat(5).is_empty(), "idle at epoch 0");
}

// ---- delivery ----

#[test]
fn fleet_sends_one_assignment_when_node_beats_twice_unanswered() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    assert_eq!(rig.join(0).len(), 1);
    assert!(rig.beat(0).is_empty(), "one send in flight");
}

#[test]
fn fleet_resends_same_epoch_when_undelivered() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let first = rig.join(0);
    rig.fleet.on_undelivered(first[0].id, rig.now);
    let again = rig.beat(0);
    assert_eq!(assigns(&again), assigns(&first));
    assert_ne!(again[0].id, first[0].id);
}

#[test]
fn fleet_queues_nothing_more_when_send_unanswered_long_after() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let first = rig.join(0);
    // A backed-up downlink still holds it: a minute of heartbeats and ticks adds no duplicate.
    for _ in 0..60 {
        rig.now += 1_000;
        rig.fleet.on_tick(rig.now);
        assert!(rig.beat(0).is_empty(), "still in flight");
    }
    // Its answer comes at last, and the next heartbeat sends it again.
    rig.fleet.on_undelivered(first[0].id, rig.now);
    assert_eq!(assigns(&rig.beat(0)), assigns(&first));
}

#[test]
fn fleet_resends_when_delivered_epoch_not_adopted() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let first = rig.join(0);
    // Delivered, but the node never took it.
    rig.fleet.on_delivered(first[0].id, rig.now);
    assert_eq!(assigns(&rig.beat(0)), assigns(&first));
}

#[test]
fn fleet_ignores_outcome_when_id_is_not_in_flight() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let first = rig.join(0);
    rig.fleet.on_delivered(first[0].id ^ 1, rig.now);
    rig.fleet.on_undelivered(first[0].id.wrapping_add(7), rig.now);
    assert!(rig.beat(0).is_empty(), "the real send is still in flight");
}

#[test]
fn fleet_reissues_assignment_when_node_reboots() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let first = rig.settle();
    // A restart: the counter falls and the epoch is gone.
    let node = rig.nodes[0].as_mut().expect("a node");
    node.counter = 0;
    node.epoch = 0;
    let again = rig.beat(0);
    assert_eq!(assigns(&again), assigns(&first), "the same want, under the same epoch");
}

#[test]
fn fleet_reissues_assignment_when_counter_falls_with_send_in_flight() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.settle();
    rig.fleet.stop(rig.now);
    rig.fleet.start(false, rig.now);
    let sends = rig.drain();
    let assign = assigns(&sends).last().copied().expect("an assign");
    // The node restarts with that Assign still in flight.
    let node = rig.nodes[0].as_mut().expect("a node");
    node.counter = 0;
    node.epoch = 0;
    let again = rig.beat(0);
    assert_eq!(assigns(&again), [assign], "a reboot re-sends over a send in flight");
}

#[test]
fn fleet_reissues_when_epoch_returns_to_zero_after_delivery() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let first = rig.settle();
    rig.nodes[0].as_mut().expect("a node").epoch = 0;
    assert_eq!(assigns(&rig.beat(0)), assigns(&first));
}

#[test]
fn fleet_reissues_under_new_epoch_when_rebooted_node_rejoins() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let first = assigns(&rig.settle())[0].1;
    rig.unplug(0);
    rig.plug(0, 1);
    let again = assigns(&rig.join(0));
    assert_eq!(again.len(), 1);
    assert_ne!(again[0].1.epoch, first.epoch, "a departure ends the want");
    assert_eq!(again[0].1.channels, first.channels);
}

// ---- stop ----

#[test]
fn fleet_sends_stop_when_stopped_core_hears_held_epoch() {
    let mut rig = Rig::new();
    rig.plug_holding(0, 1, 9);
    let sends = rig.beat(0);
    assert_eq!(stops(&sends), [0]);
    assert!(assigns(&sends).is_empty());
    rig.deliver(&sends);
    assert!(rig.beat(0).is_empty(), "idle at epoch 0");
}

#[test]
fn fleet_sends_nothing_when_stopped_core_hears_epoch_zero() {
    let mut rig = Rig::new();
    rig.plug(0, 1);
    assert!(rig.beat(0).is_empty());
    assert!(rig.report().shares.is_empty());
}

#[test]
fn fleet_sends_assign_skipping_held_epoch_when_start_beats_stop() {
    let mut rig = Rig::new();
    rig.plug_holding(0, 1, 1);
    let body = beat_body(mac(1), NODE_VERSION, 2, 1);
    rig.fleet.on_heartbeat(slot(0), &body, rig.now);
    // The Stop is owed but not yet pulled when the start arrives.
    rig.fleet.start(false, rig.now);
    let sends = rig.drain();
    assert!(stops(&sends).is_empty(), "no Stop goes out");
    let sent = assigns(&sends);
    assert_eq!(sent.len(), 1);
    assert_ne!(sent[0].1.epoch, 1);
}

#[test]
fn fleet_idles_every_node_when_stopped() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.plug(5, 2);
    rig.settle();
    rig.fleet.stop(rig.now);
    let sends = rig.drain();
    assert_eq!(stops(&sends), [0, 5]);
    assert!(assigns(&sends).is_empty());
    rig.deliver(&sends);
    assert!(rig.settle().is_empty());
    assert!(rig.report().shares.is_empty());
    assert_eq!(rig.report().mode, ScanMode::Stopped);
}

#[test]
fn fleet_sends_stop_when_stopped_with_assign_in_flight() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let heard = rig.now;
    let assign = rig.join(0);
    rig.fleet.stop(rig.now);
    let stop = rig.drain();
    assert_eq!(stops(&stop), [0], "delivery is in order, so the Stop lands last");
    assert_ne!(stop[0].id, assign[0].id);
    // The Assign's late answer is not the Stop's.
    rig.fleet.on_delivered(assign[0].id, rig.now);
    rig.fleet.on_undelivered(assign[0].id, rig.now);
    assert_eq!(rig.fleet.next_deadline_ms(), Some(heard + HEARTBEAT_TIMEOUT_MS));
    // The node took the Assign before the Stop: its heartbeat now shows the epoch, and the Stop
    // is still in flight, so nothing more goes.
    rig.deliver(&assign);
    assert!(rig.beat(0).is_empty());
    rig.deliver(&stop);
    assert!(rig.beat(0).is_empty());
}

#[test]
fn fleet_sends_stop_when_stopped_after_delivery_before_next_heartbeat() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let assign = rig.join(0);
    rig.deliver(&assign);
    // The last heartbeat still said epoch 0, but the node holds what was delivered. A stop that
    // waited for the next heartbeat would let a start right behind it skip the flush.
    rig.fleet.stop(rig.now);
    let stop = rig.drain();
    assert_eq!(stops(&stop), [0]);
    rig.deliver(&stop);
    assert!(rig.beat(0).is_empty());
}

#[test]
fn fleet_resends_stop_when_undelivered_and_heartbeat_holds_epoch() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.settle();
    rig.fleet.stop(rig.now);
    let stop = rig.drain();
    rig.fleet.on_undelivered(stop[0].id, rig.now);
    let again = rig.beat(0);
    assert_eq!(stops(&again), [0]);
    rig.deliver(&again);
    assert!(rig.beat(0).is_empty());
}

#[test]
fn fleet_sends_nothing_when_node_reboots_while_stopped() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.settle();
    rig.fleet.stop(rig.now);
    let stop = rig.drain();
    rig.fleet.on_undelivered(stop[0].id, rig.now);
    let node = rig.nodes[0].as_mut().expect("a node");
    node.counter = 0;
    node.epoch = 0;
    assert!(rig.beat(0).is_empty());
}

// ---- reports, ids, deadlines ----

#[test]
fn fleet_takes_report_once_when_state_changes() {
    let mut rig = Rig::new();
    assert!(rig.fleet.take_report().is_none(), "nothing has changed");
    rig.fleet.start(false, rig.now);
    let report = rig.fleet.take_report().expect("the mode changed");
    assert_eq!(report.mode, ScanMode::Wifi);
    assert!(report.shares.is_empty());
    assert!(rig.fleet.take_report().is_none());

    rig.plug(0, 1);
    rig.join(0);
    let report = rig.fleet.take_report().expect("a share");
    assert_eq!(report, rig.report());
    assert_eq!(report.shares.len(), 1);
    assert!(rig.fleet.take_report().is_none());

    // Delivery and adoption change no share.
    rig.settle();
    assert!(rig.fleet.take_report().is_none());
    rig.fleet.start(false, rig.now);
    assert!(rig.fleet.take_report().is_none(), "the same mode again");

    rig.fleet.stop(rig.now);
    assert!(rig.fleet.take_report().is_some());
    assert!(rig.fleet.take_report().is_none());
}

#[test]
fn fleet_sends_ids_between_bridge_id_and_calibrate_id_when_counter_wraps() {
    let mut rig = Rig::new();
    rig.plug(0, 1);
    rig.beat(0);
    let span = usize::from(CALIBRATE_ID - BRIDGE_ID);
    let mut ids = Vec::new();
    // Each cycle sends an Assign, then a Stop over it.
    while ids.len() <= span {
        rig.fleet.start(false, rig.now);
        ids.extend(rig.drain().iter().map(|send| send.id));
        rig.fleet.stop(rig.now);
        ids.extend(rig.drain().iter().map(|send| send.id));
    }
    assert!(ids.iter().all(|id| (BRIDGE_ID..CALIBRATE_ID).contains(id)));
    assert_eq!(ids[0], BRIDGE_ID);
    // The ids above are the calibration sequence's, whose outcomes never reach the planner.
    assert_eq!(ids[span - 1], CALIBRATE_ID - 1);
    assert_eq!(ids[span], BRIDGE_ID);
}

#[test]
fn fleet_reports_deadline_when_member_heartbeats() {
    let mut rig = Rig::started(false);
    assert_eq!(rig.fleet.next_deadline_ms(), None, "nothing pending");
    rig.plug(0, 1);
    let heard = rig.now;
    let sends = rig.join(0);
    // A send in flight waits on its answer, not on the clock.
    assert_eq!(rig.fleet.next_deadline_ms(), Some(heard + HEARTBEAT_TIMEOUT_MS));
    rig.deliver(&sends);
    assert_eq!(rig.fleet.next_deadline_ms(), Some(heard + HEARTBEAT_TIMEOUT_MS));
    rig.now += 500;
    rig.beat(0);
    assert_eq!(rig.fleet.next_deadline_ms(), Some(rig.now + HEARTBEAT_TIMEOUT_MS));
    rig.unplug(0);
    rig.regroup();
    assert_eq!(rig.fleet.next_deadline_ms(), None);
}

#[test]
fn fleet_starts_stopped_when_new() {
    const FLEET: Fleet = Fleet::new(ChannelPool::Eu);
    assert_eq!(FLEET.mode(), ScanMode::Stopped);
    assert_eq!(FLEET.pool(), ChannelPool::Eu);
    assert_eq!(FLEET.bluetooth(), None);
    assert!(FLEET.report().shares.is_empty());
}

// ---- member count ----

#[test]
fn fleet_counts_no_members_when_no_heartbeat_arrived() {
    let mut rig = Rig::started(false);
    rig.fleet.on_presence(0b11, rig.now);
    assert_eq!(rig.fleet.member_count(), 0);
}

#[test]
fn fleet_counts_member_when_slot_heartbeats() {
    let mut rig = Rig::started(false);
    rig.plug(3, 7);
    rig.join(3);
    assert_eq!(rig.fleet.member_count(), 1);
}

#[test]
fn fleet_counts_members_when_stopped() {
    // A phone reads the count before it starts the scan.
    let mut rig = Rig::new();
    rig.plug(0, 1);
    rig.join(0);
    assert_eq!(rig.fleet.mode(), ScanMode::Stopped);
    assert_eq!(rig.fleet.member_count(), 1);
}

#[test]
fn fleet_counts_every_slot_when_fourteen_nodes_heartbeat() {
    let mut rig = Rig::started(false);
    for byte in 0..14 {
        rig.plug(byte, byte);
        rig.join(byte);
    }
    assert_eq!(rig.fleet.member_count(), 14);
}

#[test]
fn fleet_stops_counting_member_when_presence_shows_slot_absent() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.plug(1, 2);
    rig.settle();
    rig.unplug(1);
    assert_eq!(rig.fleet.member_count(), 1);
}

#[test]
fn fleet_stops_counting_member_when_heartbeat_times_out() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    let heard = rig.now;
    rig.join(0);
    rig.now = heard + HEARTBEAT_TIMEOUT_MS - 1;
    rig.fleet.on_tick(rig.now);
    assert_eq!(rig.fleet.member_count(), 1, "inside the timeout");
    rig.now = heard + HEARTBEAT_TIMEOUT_MS;
    rig.fleet.on_tick(rig.now);
    rig.regroup();
    assert_eq!(rig.fleet.member_count(), 0);
}

#[test]
fn fleet_stops_counting_member_when_heartbeat_names_another_minor() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.join(0);
    let newer = Version::new(NODE_VERSION.major, NODE_VERSION.minor + 1, 0);
    rig.fleet.on_heartbeat(slot(0), &beat_body(mac(1), newer, 9, 0), rig.now);
    assert_eq!(rig.fleet.member_count(), 0);
}

#[test]
fn fleet_reports_member_when_slot_heartbeats() {
    let mut rig = Rig::started(false);
    rig.plug(3, 1);
    assert!(!rig.fleet.is_member(slot(3)));
    rig.join(3);
    assert!(rig.fleet.is_member(slot(3)));
}

#[test]
fn fleet_reports_no_member_when_slot_is_silent() {
    let mut rig = Rig::started(false);
    rig.plug(0, 1);
    rig.plug(4, 2);
    let heard = rig.now;
    rig.join(0);
    // Slot 4 holds a node that has not heartbeated, and slot 5 holds none.
    assert!(!rig.fleet.is_member(slot(4)));
    assert!(!rig.fleet.is_member(slot(5)));
    rig.now = heard + HEARTBEAT_TIMEOUT_MS;
    rig.fleet.on_tick(rig.now);
    rig.regroup();
    assert!(!rig.fleet.is_member(slot(0)));
}
