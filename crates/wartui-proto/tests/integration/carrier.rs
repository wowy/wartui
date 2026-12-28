//! The carrier's I/O expander as the P4 reads it at boot, the watches for a lost node supply and
//! for one that dipped, and what the P4 does next about either.

use wartui_proto::bus::{NodeBoard, Slot};
use wartui_proto::carrier::{
    ALL_INPUTS, DIP_QUIET_MS, DIP_UPDATE_HOLD_MS, DIP_WINDOW_MS, DROP_WINDOW_MS, Decision,
    DipWatch, DropWatch, Noticed, Step, Supply, Why, decide, next, port, ports, power_up,
    warm_board,
};
use wartui_proto::reset::ResetCause;

const CARRIERS: [NodeBoard; 3] = [NodeBoard::Carrier6, NodeBoard::Carrier10, NodeBoard::Carrier14];

/// The inputs with every port an input: low where a node socket is wired, high where spare.
fn inputs(board: NodeBoard) -> u16 {
    !ports(board)
}

#[test]
fn carrier_maps_ports_to_slots_when_read_as_one_value() {
    assert_eq!(port(Slot::new(0, 0).unwrap()), 1 << 15, "A1 is P17");
    assert_eq!(port(Slot::new(0, 6).unwrap()), 1 << 9, "A7 is P11");
    assert_eq!(port(Slot::new(1, 0).unwrap()), 1, "B1 is P00");
    assert_eq!(port(Slot::new(1, 6).unwrap()), 1 << 6, "B7 is P06");
    assert_eq!(ports(NodeBoard::Carrier6), 0b1110_0000_0000_0111);
    assert_eq!(ports(NodeBoard::Carrier10), 0b1111_1000_0001_1111);
    assert_eq!(ports(NodeBoard::Carrier14), 0b1111_1110_0111_1111);
    assert_eq!(ports(NodeBoard::NoCarrier), 0);
}

#[test]
fn carrier_powers_every_node_when_boot_is_cold() {
    for board in CARRIERS {
        // A power-up: every port an input, every output high.
        let decision = decide(ALL_INPUTS, 0xFFFF, inputs(board));
        assert_eq!(decision, Decision::Cold { board }, "{board}");
        assert_eq!(decision.power(), ports(board), "{board}");
    }
}

#[test]
fn carrier_powers_nothing_when_warm_boot_finds_all_nodes_on() {
    for board in CARRIERS {
        let config = !ports(board);
        assert_eq!(warm_board(config), Some(board), "{board}");
        // The inputs are not read on this path, so whatever they hold is ignored.
        let decision = decide(config, ports(board), 0);
        assert_eq!(decision, Decision::Warm { board, power: 0 }, "{board}");
    }
}

#[test]
fn carrier_powers_one_node_when_warm_boot_finds_its_output_low() {
    let board = NodeBoard::Carrier10;
    let b2 = port(Slot::new(1, 1).unwrap());
    let decision = decide(!ports(board), ports(board) & !b2, 0);
    assert_eq!(decision, Decision::Warm { board, power: b2 });
    assert_eq!(decision.power(), b2);
}

#[test]
fn carrier_takes_cold_path_when_config_matches_no_carrier() {
    let board = NodeBoard::Carrier14;
    // A port of the 14 left an input, and one config with a spare port made an output.
    for config in [!ports(board) | 1, !ports(NodeBoard::Carrier6) & !(1 << 8), 0, ALL_INPUTS] {
        assert_eq!(warm_board(config), None, "{config:#06x}");
        assert_eq!(decide(config, 0, inputs(board)), Decision::Cold { board }, "{config:#06x}");
    }
}

#[test]
fn carrier_ignores_unwired_ports_when_reading_inputs() {
    // P07 and P10 wire no node on any carrier, so their level names nothing.
    let board = NodeBoard::Carrier6;
    let input = inputs(board) & !(1 << 7) & !(1 << 8);
    assert_eq!(decide(ALL_INPUTS, 0xFFFF, input), Decision::Cold { board });
}

#[test]
fn carrier_reports_broken_board_when_inputs_match_no_carrier() {
    // A6 reads wired on a ten, and B1 reads spare on a six.
    let broken = [
        inputs(NodeBoard::Carrier10) & !port(Slot::new(0, 5).unwrap()),
        inputs(NodeBoard::Carrier6) | port(Slot::new(1, 0).unwrap()),
        0xFFFF,
    ];
    for input in broken {
        let decision = decide(ALL_INPUTS, 0xFFFF, input);
        assert_eq!(decision, Decision::Broken, "{input:#06x}");
        assert_eq!(decision.power(), 0);
    }
}

/// The two expander bits no carrier wires to a node.
const SPARE: u16 = 1 << 7 | 1 << 8;

/// The slot names of the ports each write of a power-up switches on, from outputs of `before`.
fn raised(board: NodeBoard, before: u16, writes: &[u16]) -> Vec<Vec<String>> {
    let mut held = before;
    writes
        .iter()
        .map(|&write| {
            assert_eq!(held & !write, 0, "a write switches nothing off");
            let new = write & !held;
            held = write;
            board
                .slots()
                .filter(|&slot| new & port(slot) != 0)
                .map(|slot| board.label(slot).to_string())
                .collect()
        })
        .collect()
}

#[test]
fn carrier_powers_one_node_a_write_in_slot_order_when_every_node_is_off() {
    for board in CARRIERS {
        let writes: Vec<u16> = power_up(board, ports(board), ports(board)).collect();
        let expected: Vec<_> = (1..=board.slot_count()).map(|n| vec![format!("N{n}")]).collect();
        assert_eq!(raised(board, 0, &writes), expected, "{board}");
        assert_eq!(writes.last(), Some(&ports(board)), "{board}");
    }
}

#[test]
fn carrier_keeps_running_nodes_on_when_it_powers_the_rest() {
    let board = NodeBoard::Carrier10;
    let off = [(0, 1), (0, 4), (1, 2)].map(|(bus, index)| port(Slot::new(bus, index).unwrap()));
    let power = off.iter().fold(0, |bits, port| bits | port);
    let on = ports(board) & !power;
    let writes: Vec<u16> = power_up(board, ports(board), power).collect();
    assert_eq!(writes, [on | off[0], on | off[0] | off[1], ports(board)]);
    assert_eq!(raised(board, on, &writes), [["N2"], ["N5"], ["N8"]]);
}

#[test]
fn carrier_keeps_other_output_bits_when_it_powers_nodes() {
    // High and low alike: they are whatever the wanted outputs hold.
    for spare in [0, 1 << 7, 1 << 8, SPARE] {
        for board in [NodeBoard::Carrier10, NodeBoard::Carrier14] {
            let output = ports(board) | spare;
            let writes: Vec<u16> = power_up(board, output, ports(board)).collect();
            assert!(writes.iter().all(|write| write & !ports(board) == spare), "{board}");
            assert_eq!(writes.last(), Some(&output), "{board}");
        }
    }
}

#[test]
fn carrier_writes_nothing_when_no_node_is_to_be_powered() {
    let board = NodeBoard::Carrier14;
    assert_eq!(power_up(board, ports(board), 0).count(), 0);
}

/// The present-mask bit for `bus` slot `index`.
fn bit(bus: u8, index: u8) -> u16 {
    1 << Slot::new(bus, index).unwrap().as_u8()
}

/// A watch that has seen `present` arrive at time 0.
fn watching(present: u16) -> DropWatch {
    let mut watch = DropWatch::new();
    assert!(!watch.note(present, 0, 0));
    watch
}

#[test]
fn drop_watch_reports_supply_loss_when_every_node_drops_within_window() {
    let (a1, b1, a2) = (bit(0, 0), bit(1, 0), bit(0, 1));
    let mut watch = watching(a1 | b1 | a2);
    assert!(!watch.note(b1 | a2, 0, 10_000));
    assert!(!watch.note(a2, 0, 10_700));
    assert!(watch.note(0, 0, 10_000 + DROP_WINDOW_MS));
}

#[test]
fn drop_watch_reports_nothing_when_a_node_stays_present() {
    let (a1, b1) = (bit(0, 0), bit(1, 0));
    let mut watch = watching(a1 | b1);
    assert!(!watch.note(b1, 0, 10_000));
    assert!(!watch.note(b1, 0, 10_500));
}

#[test]
fn drop_watch_reports_nothing_when_no_node_was_ever_present() {
    let mut watch = DropWatch::new();
    assert!(!watch.note(0, 0, 0));
    assert!(!watch.note(0, 0, 10_000));
}

#[test]
fn drop_watch_reports_nothing_when_lone_node_drops() {
    // Its drop may be a crash or an operator pulling it.
    let a1 = bit(0, 0);
    let mut watch = watching(a1);
    assert!(!watch.note(0, 0, 10_000));
}

#[test]
fn drop_watch_reports_nothing_when_dropping_nodes_are_power_cycled() {
    let (a1, b1) = (bit(0, 0), bit(1, 0));
    let mut watch = watching(a1 | b1);
    assert!(!watch.note(b1, a1 | b1, 10_000));
    assert!(!watch.note(0, a1 | b1, 10_500));
}

#[test]
fn drop_watch_leaves_out_node_when_it_drops_just_after_its_power_cycle() {
    // A node is absent only some time after it loses power, which may be after its cycle ends.
    let (a1, b1, a2) = (bit(0, 0), bit(1, 0), bit(0, 1));
    let mut watch = watching(a1 | b1 | a2);
    watch.cycled(a1, 10_000);
    assert!(!watch.note(b1 | a2, 0, 10_000 + DROP_WINDOW_MS));
    assert!(watch.note(0, 0, 10_500 + DROP_WINDOW_MS));
}

#[test]
fn drop_watch_counts_node_when_its_power_cycle_ended_long_before() {
    let (a1, b1) = (bit(0, 0), bit(1, 0));
    let mut watch = watching(a1 | b1);
    watch.cycled(a1, 10_000);
    assert!(!watch.note(b1, 0, 10_001 + DROP_WINDOW_MS));
    assert!(watch.note(0, 0, 10_500 + DROP_WINDOW_MS));
}

#[test]
fn drop_watch_reports_supply_loss_when_others_drop_beside_a_cycled_node() {
    let (a1, b1, a2) = (bit(0, 0), bit(1, 0), bit(0, 1));
    let mut watch = watching(a1 | b1 | a2);
    assert!(!watch.note(b1 | a2, a1, 10_000));
    assert!(watch.note(0, a1, 10_500));
}

#[test]
fn drop_watch_reports_only_late_drops_when_earlier_ones_fall_outside_window() {
    // Once A1 had gone, B1 and A2 alone were present, and both then dropped.
    let (a1, b1, a2) = (bit(0, 0), bit(1, 0), bit(0, 1));
    let mut watch = watching(a1 | b1 | a2);
    assert!(!watch.note(b1 | a2, 0, 10_000));
    assert!(!watch.note(a2, 0, 10_001 + DROP_WINDOW_MS));
    assert!(watch.note(0, 0, 10_500 + DROP_WINDOW_MS));
}

#[test]
fn drop_watch_reports_nothing_when_one_node_drops_long_after_the_rest() {
    let (a1, b1) = (bit(0, 0), bit(1, 0));
    let mut watch = watching(a1 | b1);
    assert!(!watch.note(b1, 0, 10_000));
    assert!(!watch.note(0, 0, 10_001 + DROP_WINDOW_MS));
}

#[test]
fn drop_watch_reports_nothing_when_last_node_cycled_after_an_old_drop() {
    let (a1, b1, a2) = (bit(0, 0), bit(1, 0), bit(0, 1));
    let mut watch = watching(a1 | b1 | a2);
    assert!(!watch.note(b1, 0, 10_000));
    assert!(!watch.note(0, b1, 30_000));
}

#[test]
fn drop_watch_reports_supply_loss_once_when_set_stays_empty() {
    let (a1, b1) = (bit(0, 0), bit(1, 0));
    let mut watch = watching(a1 | b1);
    assert!(watch.note(0, 0, 10_000));
    assert!(!watch.note(0, 0, 10_100));
}

#[test]
fn drop_watch_reports_supply_loss_when_it_follows_a_masked_restart() {
    // The P4 switches every node off and masks the drops while it holds them off. Once it powers
    // them again, a supply that dies is a loss at once.
    let (a1, b1) = (bit(0, 0), bit(1, 0));
    let mut watch = watching(a1 | b1);
    assert!(!watch.note(b1, a1 | b1, 11_200));
    assert!(!watch.note(0, a1 | b1, 11_300));
    assert!(!watch.note(a1, 0, 12_500));
    assert!(!watch.note(a1 | b1, 0, 13_000));
    assert!(!watch.note(b1, 0, 13_100));
    assert!(watch.note(0, 0, 13_200));
}

/// Slot `index` of bus A.
fn slot(index: u8) -> Slot {
    Slot::new(0, index).unwrap()
}

/// A watch that heard slots A1 to A4 at time 0, each with its counter at 500.
fn hearing() -> DipWatch {
    let mut watch = DipWatch::new();
    for index in 0..4 {
        assert!(!watch.note(slot(index), 500, ResetCause::PowerOn, 0));
    }
    watch
}

#[test]
fn dip_watch_reports_dip_once_when_two_nodes_lose_power_together() {
    for cause in [ResetCause::PowerOn, ResetCause::Brownout] {
        let mut watch = hearing();
        assert!(!watch.note(slot(0), 1, cause, 100_000));
        assert!(watch.note(slot(1), 1, cause, 100_400));
        // The rest of the same dip.
        assert!(!watch.note(slot(2), 1, cause, 100_500));
        assert!(!watch.note(slot(3), 1, cause, 100_600));
    }
}

#[test]
fn dip_watch_reports_nothing_when_one_node_loses_power() {
    let mut watch = hearing();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 100_000));
    assert!(!watch.note(slot(1), 501, ResetCause::PowerOn, 100_400));
    assert!(!watch.note(slot(0), 2, ResetCause::PowerOn, 101_000));
}

#[test]
fn dip_watch_reports_nothing_when_same_node_loses_power_twice() {
    let mut watch = hearing();
    assert!(!watch.note(slot(0), 3, ResetCause::PowerOn, 100_000));
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 103_000));
}

#[test]
fn dip_watch_reports_dip_when_first_counters_heard_are_past_one() {
    // An absent slot is probed every 2 s, so the first heartbeat of a life may go unheard.
    let mut watch = hearing();
    assert!(!watch.note(slot(0), 2, ResetCause::PowerOn, 100_000));
    assert!(watch.note(slot(1), 3, ResetCause::PowerOn, 101_000));
}

#[test]
fn dip_watch_reports_nothing_when_restarts_are_not_from_lost_power() {
    // An update reboots every node by software.
    let causes = [
        ResetCause::Software,
        ResetCause::Watchdog,
        ResetCause::Lockup,
        ResetCause::External,
        ResetCause::Unknown,
    ];
    for cause in causes {
        let mut watch = hearing();
        for index in 0..4 {
            assert!(!watch.note(slot(index), 1, cause, 100_000), "{cause}");
        }
    }
}

#[test]
fn dip_watch_excuses_one_restart_when_port_was_raised() {
    let mut watch = hearing();
    for index in 0..2 {
        watch.raised(slot(index));
    }
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 100_000));
    assert!(!watch.note(slot(1), 1, ResetCause::PowerOn, 100_500));
    assert!(!watch.note(slot(0), 2, ResetCause::PowerOn, 101_000));
    assert!(!watch.note(slot(1), 2, ResetCause::PowerOn, 101_500));
    // The next is not the P4's.
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 103_000));
    assert!(watch.note(slot(1), 1, ResetCause::PowerOn, 103_500));
}

#[test]
fn dip_watch_spends_excuse_when_raised_node_did_not_restart() {
    // A node on its own USB runs on while its port is switched.
    let mut watch = hearing();
    watch.raised(slot(0));
    assert!(!watch.note(slot(0), 501, ResetCause::PowerOn, 100_000));
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 101_000));
    assert!(watch.note(slot(1), 1, ResetCause::PowerOn, 101_500));
}

#[test]
fn dip_watch_reports_dip_only_when_restarts_fall_within_window() {
    let mut watch = hearing();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 100_000));
    assert!(watch.note(slot(1), 1, ResetCause::PowerOn, 100_000 + DIP_WINDOW_MS));
    let mut watch = hearing();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 100_000));
    assert!(!watch.note(slot(1), 1, ResetCause::PowerOn, 100_001 + DIP_WINDOW_MS));
}

/// A watch that has just reported a dip of A1 and A2, at time 100 000, its nodes restarted since.
/// Its quiet time ends at the time returned.
fn quiet() -> (DipWatch, u64) {
    let mut watch = hearing();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 100_000));
    assert!(watch.note(slot(1), 1, ResetCause::PowerOn, 100_000));
    watch.settle();
    for index in 0..4 {
        watch.raised(slot(index));
        assert!(!watch.note(slot(index), 1, ResetCause::PowerOn, 110_000));
        assert!(!watch.note(slot(index), 50, ResetCause::PowerOn, 130_000));
    }
    (watch, 100_000 + DIP_QUIET_MS)
}

#[test]
fn dip_watch_keeps_dip_until_quiet_time_passes_when_dips_repeat() {
    let (mut watch, over) = quiet();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 144_000));
    assert!(!watch.note(slot(1), 1, ResetCause::PowerOn, 144_100));
    assert!(!watch.note(slot(2), 60, ResetCause::PowerOn, over - 1), "not before");
    // Any slot's heartbeat, though the two restarts are long past the window.
    assert!(watch.note(slot(2), 61, ResetCause::PowerOn, over));
    // Once, and it started a quiet time of its own.
    assert!(!watch.note(slot(3), 60, ResetCause::PowerOn, over + 1));
    assert!(!watch.note(slot(2), 1, ResetCause::PowerOn, over + 20_000));
    assert!(!watch.note(slot(3), 1, ResetCause::PowerOn, over + 20_001));
    assert!(!watch.note(slot(0), 60, ResetCause::PowerOn, over + DIP_QUIET_MS - 1));
    assert!(watch.note(slot(0), 61, ResetCause::PowerOn, over + DIP_QUIET_MS));
}

#[test]
fn dip_watch_reports_nothing_more_when_kept_dip_was_reported() {
    let (mut watch, over) = quiet();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 144_000));
    assert!(!watch.note(slot(1), 1, ResetCause::PowerOn, 144_100));
    assert!(watch.note(slot(2), 60, ResetCause::PowerOn, over));
    let next = over + DIP_QUIET_MS;
    for index in 0..4 {
        assert!(!watch.note(slot(index), 100, ResetCause::PowerOn, next + u64::from(index)));
    }
}

#[test]
fn dip_watch_forgets_kept_dip_when_every_node_restarts() {
    let (mut watch, over) = quiet();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 144_000));
    assert!(!watch.note(slot(1), 1, ResetCause::PowerOn, 144_100));
    watch.settle();
    assert!(!watch.note(slot(2), 60, ResetCause::PowerOn, over));
}

#[test]
fn dip_watch_keeps_quiet_time_when_every_node_restarts() {
    let (mut watch, over) = quiet();
    watch.settle();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, over - 2));
    assert!(!watch.note(slot(1), 1, ResetCause::PowerOn, over - 1));
    assert!(watch.note(slot(2), 60, ResetCause::PowerOn, over));
}

#[test]
fn dip_watch_pairs_no_restart_with_one_before_every_node_restarted() {
    let mut watch = hearing();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 100_000));
    watch.settle();
    assert!(!watch.note(slot(1), 1, ResetCause::PowerOn, 100_500));
}

#[test]
fn dip_watch_keeps_dip_when_one_slot_is_power_cycled() {
    let (mut watch, over) = quiet();
    assert!(!watch.note(slot(0), 2, ResetCause::PowerOn, 144_000));
    assert!(!watch.note(slot(1), 2, ResetCause::PowerOn, 144_100));
    watch.raised(slot(0));
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 150_000));
    assert!(watch.note(slot(0), 2, ResetCause::PowerOn, over));
}

#[test]
fn dip_watch_keeps_nothing_when_one_node_restarts_in_quiet_time() {
    let (mut watch, over) = quiet();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, 144_000));
    for index in 0..4 {
        assert!(!watch.note(slot(index), 100, ResetCause::PowerOn, over + u64::from(index)));
    }
}

#[test]
fn dip_watch_reports_dip_when_its_restarts_straddle_quiet_time_end() {
    let (mut watch, over) = quiet();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, over - 5_000));
    assert!(!watch.note(slot(2), 60, ResetCause::PowerOn, over), "one alone");
    assert!(watch.note(slot(1), 1, ResetCause::PowerOn, over + 5_000));
    // And not when they are further apart than the window.
    let (mut watch, over) = quiet();
    assert!(!watch.note(slot(0), 1, ResetCause::PowerOn, over - 5_000));
    assert!(!watch.note(slot(1), 1, ResetCause::PowerOn, over - 4_999 + DIP_WINDOW_MS));
}

#[test]
fn dip_watch_reports_nothing_when_slots_are_first_heard() {
    // A P4 that boots under running nodes, or a node seated later, has no counter to compare.
    let mut watch = DipWatch::new();
    for index in 0..4 {
        assert!(!watch.note(slot(index), 1, ResetCause::PowerOn, 1_000));
    }
}

/// `watch` hears A1 and A2 restart from lost power at `at_ms`, each on counter `counter`.
fn dip(watch: &mut DipWatch, counter: u32, at_ms: u64) -> bool {
    let first = watch.note(slot(0), counter, ResetCause::PowerOn, at_ms);
    first | watch.note(slot(1), counter, ResetCause::PowerOn, at_ms)
}

#[test]
fn dip_watch_holds_dip_until_update_is_over_when_nodes_take_one() {
    let mut watch = hearing();
    watch.updating(100_000);
    assert!(!dip(&mut watch, 1, 100_500));
    // Each record starts the hold again.
    watch.updating(150_000);
    let over = 150_000 + DIP_UPDATE_HOLD_MS;
    assert!(!watch.note(slot(2), 600, ResetCause::PowerOn, over - 1), "not before");
    assert!(watch.note(slot(2), 601, ResetCause::PowerOn, over));
    // Once.
    let next = over + DIP_QUIET_MS;
    for index in 0..4 {
        assert!(!watch.note(slot(index), 700, ResetCause::PowerOn, next + u64::from(index)));
    }
}

#[test]
fn dip_watch_forgets_held_dip_when_every_node_restarts_after_update() {
    let mut watch = hearing();
    watch.updating(100_000);
    assert!(!dip(&mut watch, 1, 100_500));
    watch.settle();
    let over = 100_000 + DIP_UPDATE_HOLD_MS;
    assert!(!watch.note(slot(2), 600, ResetCause::PowerOn, over));
}

#[test]
fn dip_watch_forgets_kept_dip_when_supply_is_taken_as_out() {
    // One an update holds, and one the quiet time does.
    let mut held = hearing();
    held.updating(100_000);
    let (quiet, quiet_over) = quiet();
    for (mut watch, over) in [(held, 100_000 + DIP_UPDATE_HOLD_MS), (quiet, quiet_over)] {
        assert!(!dip(&mut watch, 5, 144_000));
        watch.supply_out((0..4).map(slot));
        // The supply returns, and starts them all.
        for index in 0..4 {
            assert!(!watch.note(slot(index), 1, ResetCause::PowerOn, 155_000));
        }
        for index in 0..4 {
            assert!(!watch.note(slot(index), 60, ResetCause::PowerOn, over + u64::from(index)));
        }
        // The next is not the supply's return.
        assert!(dip(&mut watch, 1, over + 20_000));
    }
}

#[test]
fn dip_watch_keeps_update_hold_when_every_node_restarts() {
    let mut watch = hearing();
    watch.updating(100_000);
    watch.settle();
    assert!(!dip(&mut watch, 1, 101_000));
    assert!(watch.note(slot(2), 600, ResetCause::PowerOn, 100_000 + DIP_UPDATE_HOLD_MS));
}

#[test]
fn dip_watch_waits_for_later_of_quiet_time_and_update_when_both_run() {
    // The update ends last.
    let (mut watch, quiet_over) = quiet();
    watch.updating(140_000);
    let update_over = 140_000 + DIP_UPDATE_HOLD_MS;
    assert!(quiet_over < update_over);
    assert!(!dip(&mut watch, 1, 144_000));
    assert!(!watch.note(slot(2), 60, ResetCause::PowerOn, quiet_over));
    assert!(!watch.note(slot(2), 61, ResetCause::PowerOn, update_over - 1));
    assert!(watch.note(slot(2), 62, ResetCause::PowerOn, update_over));
    // The quiet time ends last.
    let mut watch = hearing();
    watch.updating(90_000);
    let update_over = 90_000 + DIP_UPDATE_HOLD_MS;
    assert!(dip(&mut watch, 5, update_over));
    let quiet_over = update_over + DIP_QUIET_MS;
    watch.updating(quiet_over - 1 - DIP_UPDATE_HOLD_MS);
    assert!(!dip(&mut watch, 1, quiet_over - 1));
    assert!(watch.note(slot(2), 600, ResetCause::PowerOn, quiet_over));
}

#[test]
fn dip_watch_reports_nothing_when_update_records_come_alone() {
    let mut watch = hearing();
    for at in [100_000, 100_500, 101_000] {
        watch.updating(at);
    }
    let over = 101_000 + DIP_UPDATE_HOLD_MS;
    for index in 0..4 {
        assert!(!watch.note(slot(index), 600, ResetCause::PowerOn, over + u64::from(index)));
    }
}

/// A restart owed since a try at time 100 000 failed.
const OWED: Supply = Supply::Owed { at_ms: 102_000 };

/// Every supply but an owed restart.
const SUPPLIES: [Supply; 4] = [Supply::On, Supply::Unchecked, Supply::Dropped, Supply::Out];

/// Something noticed, that `set` sets.
fn noticed(set: impl FnOnce(&mut Noticed)) -> Noticed {
    let mut noticed = Noticed::default();
    set(&mut noticed);
    noticed
}

/// What [`next`] says, for a `supply` not looked at after.
fn step(mut supply: Supply, noticed: Noticed, present: u16, now_ms: u64) -> Step {
    next(&mut supply, noticed, present, now_ms)
}

#[test]
fn next_restarts_every_node_at_once_when_something_new_asks() {
    let (a2, b1) = (bit(0, 1), bit(1, 0));
    let cases = [
        (noticed(|n| n.lost = true), 0, Why::Lost),
        (noticed(|n| n.dipped = true), a2, Why::Dipped),
        (noticed(|n| n.asked = true), a2, Why::Asked),
    ];
    for (mut noticed, present, why) in cases {
        // Ahead of a power-cycle, and without waiting for an owed one's delay.
        noticed.cycles = b1;
        for supply in SUPPLIES.into_iter().chain([OWED]) {
            let want = Step::Restart(Some(why));
            assert_eq!(step(supply, noticed, present, 100_500), want, "{supply:?}");
        }
    }
}

#[test]
fn next_names_lost_supply_when_several_ask_at_once() {
    let all = Noticed { lost: true, dipped: true, asked: true, ..Noticed::default() };
    assert_eq!(step(Supply::On, all, 0, 0), Step::Restart(Some(Why::Lost)));
    let rest = Noticed { lost: false, ..all };
    assert_eq!(step(Supply::On, rest, 0, 0), Step::Restart(Some(Why::Dipped)));
}

#[test]
fn next_tries_owed_restart_again_without_a_reason_when_its_delay_is_over() {
    let none = Noticed::default();
    assert_eq!(step(OWED, none, 0, 101_999), Step::Wait(Some(102_000)));
    assert_eq!(step(OWED, none, 0, 102_000), Step::Restart(None), "nothing new to log or count");
    // Ahead of a power-cycle, so that requests cannot hold it off.
    let cycles = noticed(|n| n.cycles = bit(0, 1));
    assert_eq!(step(OWED, cycles, 0, 102_000), Step::Restart(None));
}

#[test]
fn next_serves_power_cycles_when_owed_restart_is_not_due() {
    let cycles = noticed(|n| n.cycles = bit(0, 1) | bit(1, 0));
    assert_eq!(step(OWED, cycles, 0, 100_500), Step::Cycle(slot(1)));
}

#[test]
fn next_serves_power_cycle_before_waiting_for_a_node_when_one_is_asked_for() {
    let cycles = noticed(|n| n.cycles = bit(1, 0));
    let cycle = Step::Cycle(Slot::new(1, 0).unwrap());
    for was in SUPPLIES {
        let mut supply = was;
        assert_eq!(next(&mut supply, cycles, 0, 0), cycle, "{was:?}");
        assert_eq!(supply, was, "and it goes on after");
    }
}

#[test]
fn next_follows_supply_when_nothing_is_noticed() {
    let none = Noticed::default();
    assert_eq!(step(Supply::On, none, bit(0, 0), 0), Step::Wait(None));
    assert_eq!(step(Supply::Unchecked, none, 0, 0), Step::Check);
    assert_eq!(step(Supply::Dropped, none, 0, 0), Step::Check);
}

#[test]
fn next_leaves_ports_alone_when_supply_is_out() {
    // They are high, so the nodes start as it returns, however long that takes.
    let mut supply = Supply::Out;
    for now in [0, 5_000, 3_600_000] {
        assert_eq!(next(&mut supply, Noticed::default(), 0, now), Step::Await);
        assert_eq!(supply, Supply::Out);
    }
    // The first node to appear shows it back.
    assert_eq!(next(&mut supply, Noticed::default(), bit(1, 0), 3_700_000), Step::Wait(None));
    assert_eq!(supply, Supply::On);
}

/// Every node dropped at once during an update.
const DROPPED: Noticed =
    Noticed { lost: true, updating: true, dipped: false, asked: false, cycles: 0 };

#[test]
fn next_checks_for_returning_node_when_every_one_drops_during_update() {
    for was in SUPPLIES {
        let mut supply = was;
        assert_eq!(next(&mut supply, DROPPED, 0, 100_000), Step::Check, "{was:?}");
        assert_eq!(supply, Supply::Dropped);
    }
    // One may be back before the P4 looks.
    assert_eq!(step(Supply::On, DROPPED, bit(0, 0), 100_000), Step::Check);
}

#[test]
fn next_restarts_every_node_at_once_when_they_drop_outside_update() {
    let mut supply = Supply::On;
    let want = Step::Restart(Some(Why::Lost));
    assert_eq!(next(&mut supply, Noticed { updating: false, ..DROPPED }, 0, 100_000), want);
    assert_eq!(supply, Supply::On);
}

#[test]
fn next_waits_as_before_when_update_runs_without_a_drop() {
    let updating = noticed(|n| n.updating = true);
    let mut supply = Supply::On;
    assert_eq!(next(&mut supply, updating, bit(0, 0), 0), Step::Wait(None));
    assert_eq!(supply, Supply::On);
}

#[test]
fn next_keeps_restart_owed_when_every_node_drops_during_update() {
    let mut supply = OWED;
    assert_eq!(next(&mut supply, DROPPED, 0, 100_500), Step::Wait(Some(102_000)));
    assert_eq!(supply, OWED);
    assert_eq!(next(&mut supply, Noticed::default(), 0, 102_000), Step::Restart(None));
}

#[test]
fn next_serves_power_cycle_then_checks_again_when_nodes_dropped_during_update() {
    let mut supply = Supply::On;
    // Asked for before the drop was looked at, or during the check.
    let both = Noticed { cycles: bit(0, 1), ..DROPPED };
    assert_eq!(next(&mut supply, both, 0, 100_000), Step::Cycle(slot(1)));
    let later = noticed(|n| n.cycles = bit(0, 1));
    assert_eq!(next(&mut supply, later, 0, 101_000), Step::Cycle(slot(1)));
    assert_eq!(next(&mut supply, Noticed::default(), 0, 102_000), Step::Check);
}

#[test]
fn next_restarts_every_node_when_host_asks_during_check() {
    let want = Step::Restart(Some(Why::Asked));
    assert_eq!(step(Supply::On, Noticed { asked: true, ..DROPPED }, 0, 100_000), want);
    assert_eq!(step(Supply::Dropped, noticed(|n| n.asked = true), 0, 101_000), want);
}

#[test]
fn dip_watch_holds_from_update_record_when_one_goes_out() {
    let mut watch = hearing();
    assert!(!watch.holds(100_000));
    watch.updating(100_000);
    // A restart of every node leaves it.
    watch.settle();
    assert!(watch.holds(100_000 + DIP_UPDATE_HOLD_MS - 1));
    assert!(!watch.holds(100_000 + DIP_UPDATE_HOLD_MS));
}

#[test]
fn dip_watch_keeps_dip_when_supply_returns_during_update_reboot() {
    let over = 100_000 + DIP_UPDATE_HOLD_MS;
    // The supply went and came back while the P4 gave the nodes time.
    let mut watch = hearing();
    watch.updating(100_000);
    assert!(!dip(&mut watch, 1, 104_000));
    assert!(watch.note(slot(2), 600, ResetCause::PowerOn, over));
    // Only the reboot.
    let mut watch = hearing();
    watch.updating(100_000);
    for index in 0..4 {
        assert!(!watch.note(slot(index), 1, ResetCause::Software, 104_000));
    }
    assert!(!watch.note(slot(2), 600, ResetCause::Software, over));
}

#[test]
fn dip_watch_reports_nothing_when_nodes_return_after_supply_was_out() {
    // The P4 excuses every slot as it takes the supply as out, so its return, minutes later, does
    // not have every node restarted once more.
    let mut watch = hearing();
    for index in 0..4 {
        watch.raised(slot(index));
    }
    for index in 0..4 {
        assert!(!watch.note(slot(index), 1, ResetCause::PowerOn, 600_000));
    }
    assert!(!watch.note(slot(0), 2, ResetCause::PowerOn, 601_000));
}
