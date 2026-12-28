//! The P4's calibration sequence: who is owed a calibration, when each is asked, and what each
//! outcome costs.
//!
//! The rig plays the nodes and the bus: it encodes their heartbeats and answers with the real
//! encoders, and steps a clock of its own.

use wartui_proto::bus::{
    Board, Capabilities, DieTemp, HEARTBEAT_LEN, Heartbeat, NODE_VERSION, NodeBus, Recalibrated,
    Recalibration, Slot, Vdd, Version,
};
use wartui_proto::calibrate::{
    ANSWER_MS, Ask, Calibrator, GAP_MS, Note, OUTCOME_MS, QUIET_MAX_MS, QUIET_MS, RETRY_MS, TRIES,
    Why,
};
use wartui_proto::fleet::CALIBRATE_ID;
use wartui_proto::mac::Mac;
use wartui_proto::reset::ResetCause;

fn slot(byte: u8) -> Slot {
    Slot::from_u8(byte).expect("a slot")
}

/// The synthetic, locally administered address of the node in slot `byte`.
fn mac(byte: u8) -> Mac {
    [0x02, 0, 0, 0, 0xCA, byte]
}

/// A heartbeat of the node in slot `byte`, 500 beats into its life.
fn beat(byte: u8) -> Heartbeat {
    Heartbeat {
        capabilities: Capabilities::here(Board::Esp32c5),
        mac: mac(byte),
        counter: 500,
        epoch: 0,
        wifi_refused: 0,
        ble_refused: 0,
        reset_cause: ResetCause::PowerOn,
        vdd: Vdd::NONE,
        die_temp: DieTemp::NONE,
        heap_free: 0,
        heap_used: 0,
        heap_high_water: 0,
        bus: NodeBus { handler_max_us: 40, ..NodeBus::default() },
    }
}

/// The next life of the node in slot `byte`.
fn reboot(byte: u8) -> Heartbeat {
    Heartbeat { counter: 1, ..beat(byte) }
}

fn radio_off(beat: Heartbeat) -> Heartbeat {
    Heartbeat { capabilities: Capabilities { radio_off: true, ..beat.capabilities }, ..beat }
}

struct Rig {
    core: Calibrator,
    now: u64,
}

impl Rig {
    fn new() -> Self {
        Self { core: Calibrator::new(), now: 100_000 }
    }

    /// A rig whose slots `bytes` each heard their node boot now.
    fn booted(bytes: &[u8]) -> Self {
        let mut rig = Self::new();
        for &byte in bytes {
            rig.hear(byte, &beat(byte));
        }
        rig
    }

    fn hear(&mut self, byte: u8, beat: &Heartbeat) {
        self.core.on_heartbeat(slot(byte), &beat.encode(), self.now);
    }

    fn present(&mut self, bytes: &[u8]) {
        let mask = bytes.iter().fold(0, |mask, &byte| mask | slot(byte).bit());
        self.core.on_presence(mask, self.now);
    }

    /// Sleep as the driver does until a request goes, and return it with the time it went.
    fn next(&mut self) -> Option<(u8, u64)> {
        self.next_ask().map(|ask| (ask.slot.as_u8(), self.now))
    }

    fn next_ask(&mut self) -> Option<Ask> {
        for _ in 0..100 {
            if let Some(ask) = self.core.next_send(self.now) {
                assert!(ask.id >= CALIBRATE_ID, "{ask:?}");
                assert_eq!(self.core.next_send(self.now), None, "one request at a time");
                return Some(ask);
            }
            self.now = self.now.max(self.core.next_deadline_ms()?);
            self.core.on_tick(self.now);
        }
        panic!("the core's deadline spins its driver");
    }

    /// The node in slot `byte` answers now.
    fn answer(&mut self, byte: u8, result: Recalibration) {
        let body = Recalibrated { mac: mac(byte), result, took_ms: 36 }.encode();
        self.core.on_recalibrated(slot(byte), &body, self.now);
    }

    /// The next request goes, arrives and is answered `result`. Returns whose it was.
    fn serve(&mut self, result: Recalibration) -> Option<u8> {
        let ask = self.next_ask()?;
        self.now += 10;
        self.core.on_delivered(ask.id, self.now);
        self.now += 100;
        self.answer(ask.slot.as_u8(), result);
        Some(ask.slot.as_u8())
    }

    fn notes(&mut self) -> Vec<Note> {
        std::iter::from_fn(|| self.core.take_note()).collect()
    }
}

#[test]
fn calibrator_asks_each_node_once_in_slot_order_when_they_boot_together() {
    let mut rig = Rig::booted(&[9, 0, 3]);
    let start = rig.now;
    assert_eq!(rig.next(), Some((0, start + QUIET_MS)), "after the quiet time");
    rig.now += 60;
    rig.answer(0, Recalibration::Calibrated);
    let answered = rig.now;
    assert_eq!(rig.next(), Some((3, answered + GAP_MS)), "spaced from the last answer");
    rig.answer(3, Recalibration::Calibrated);
    assert_eq!(rig.serve(Recalibration::Calibrated), Some(9));
    let took_ms = rig.now - (start + QUIET_MS);
    let settled = [0, 3, 9].map(|byte| Note::Settled(slot(byte)));
    let ended = Note::Ended { calibrated: 3, gave_up: 0, took_ms };
    assert_eq!(rig.notes(), [&settled[..], &[ended]].concat());
    assert_eq!(rig.core.next_deadline_ms(), None);
    assert_eq!(rig.next(), None);
}

#[test]
fn calibrator_owes_nothing_when_heartbeats_go_on() {
    let mut rig = Rig::booted(&[0]);
    rig.serve(Recalibration::Calibrated);
    rig.notes();
    for n in 1..5 {
        rig.now += 5_000;
        let bus = NodeBus { handler_max_us: 40 + n, ..NodeBus::default() };
        rig.hear(0, &Heartbeat { counter: 500 + u32::from(n), bus, ..beat(0) });
        assert_eq!(rig.core.next_deadline_ms(), None);
    }
    assert_eq!(rig.notes(), []);
}

#[test]
fn calibrator_owes_another_when_node_boots_again() {
    let bus = NodeBus { handler_max_us: 39, ..NodeBus::default() };
    let boots = [
        ("another node", Heartbeat { mac: mac(7), ..beat(0) }),
        ("counter fell", Heartbeat { counter: 499, ..beat(0) }),
        ("cause changed", Heartbeat { reset_cause: ResetCause::Software, ..beat(0) }),
        // Unheard until its counter had passed the old one.
        ("handler maximum fell", Heartbeat { counter: 501, bus, ..beat(0) }),
    ];
    for (why, boot) in boots {
        let mut rig = Rig::booted(&[0]);
        rig.serve(Recalibration::Calibrated);
        rig.now += 60_000;
        rig.hear(0, &boot);
        let heard = rig.now;
        assert_eq!(rig.next(), Some((0, heard + QUIET_MS)), "{why}");
    }
}

#[test]
fn calibrator_owes_nothing_when_node_speaks_another_version() {
    let Version { major, minor, patch } = NODE_VERSION;
    for version in [Version::new(major, minor - 1, patch), Version::new(major, minor + 1, 0)] {
        let mut rig = Rig::new();
        let capabilities = Capabilities { version, ..Capabilities::here(Board::Esp32c5) };
        rig.hear(0, &Heartbeat { capabilities, ..beat(0) });
        assert_eq!(rig.next(), None, "{version}");
    }
    // A patch changes neither the wire nor who calibrates.
    let mut rig = Rig::new();
    let version = Version::new(major, minor, patch + 1);
    let capabilities = Capabilities { version, ..Capabilities::here(Board::Esp32c5) };
    rig.hear(0, &Heartbeat { capabilities, ..beat(0) });
    assert!(rig.next().is_some());
}

#[test]
fn calibrator_owes_nothing_when_radio_is_off_from_boot() {
    let mut rig = Rig::new();
    rig.hear(0, &radio_off(beat(0)));
    assert_eq!(rig.next(), None);
    assert_eq!(rig.notes(), []);
}

#[test]
fn calibrator_gives_up_at_once_when_radio_goes_off_before_request() {
    let mut rig = Rig::booted(&[0]);
    rig.now += 1_000;
    rig.hear(0, &radio_off(Heartbeat { counter: 501, ..beat(0) }));
    assert_eq!(rig.next(), None);
    let gave_up = Note::GaveUp { slot: slot(0), why: Why::RadioOff, tries: 0 };
    assert_eq!(rig.notes(), [gave_up, Note::Ended { calibrated: 0, gave_up: 1, took_ms: 0 }]);
}

#[test]
fn calibrator_forgets_slot_when_heartbeat_does_not_decode() {
    let mut rig = Rig::booted(&[0]);
    rig.core.on_heartbeat(slot(0), &[0; HEARTBEAT_LEN + 1], rig.now);
    assert_eq!(rig.next(), None);
    assert_eq!(rig.notes(), []);
    // The next that decodes is a boot, whatever it carries.
    rig.hear(0, &beat(0));
    assert!(rig.next().is_some());
}

#[test]
fn calibrator_waits_again_when_another_node_boots_in_quiet_time() {
    let mut rig = Rig::booted(&[0]);
    rig.now += QUIET_MS - 1;
    rig.hear(1, &beat(1));
    let heard = rig.now;
    assert_eq!(rig.next(), Some((0, heard + QUIET_MS)));
}

#[test]
fn calibrator_waits_for_last_boot_when_updated_nodes_reboot_late_in_sequence() {
    let mut rig = Rig::booted(&[0, 1, 2, 3]);
    let start = rig.now;
    // Three are updating, which keeps the sequence open past the longest wait.
    while rig.now <= start + QUIET_MAX_MS {
        let byte = rig.next_ask().expect("a request").slot.as_u8();
        let result = if byte == 3 { Recalibration::Calibrated } else { Recalibration::Updating };
        rig.answer(byte, result);
    }
    rig.now += GAP_MS;
    for byte in [0, 1, 2] {
        rig.now += 400;
        rig.hear(byte, &reboot(byte));
        assert_eq!(rig.core.next_send(rig.now), None, "asked as N{byte} was heard");
    }
    let mut due = rig.now + QUIET_MS;
    let mut served = Vec::new();
    while let Some((byte, at)) = rig.next() {
        assert_eq!(at, due, "after the last boot, then one at a time: {served:?}");
        rig.answer(byte, Recalibration::Calibrated);
        due = rig.now + GAP_MS;
        served.push(byte);
    }
    served.sort_unstable();
    assert_eq!(served, [0, 1, 2]);
}

#[test]
fn calibrator_waits_quiet_time_when_lone_node_boots_late_in_sequence() {
    let mut rig = Rig::booted(&[0, 1]);
    let start = rig.now;
    while rig.now <= start + 2 * QUIET_MAX_MS {
        let byte = rig.next_ask().expect("a request").slot.as_u8();
        let result = if byte == 0 { Recalibration::Updating } else { Recalibration::Calibrated };
        rig.answer(byte, result);
    }
    rig.now += GAP_MS;
    rig.hear(1, &reboot(1));
    let heard = rig.now;
    assert_eq!(rig.next().map(|(_, at)| at), Some(heard + QUIET_MS));
}

/// Who is asked, and when, while N0 of three nodes that booted together at the rig's start boots
/// again every `every_ms`. The other two calibrate when asked.
fn asked_while_n0_reboots(every_ms: u64) -> Vec<(u8, u64)> {
    let mut rig = Rig::booted(&[0, 1, 2]);
    let start = rig.now;
    let mut asked = Vec::new();
    // N0 is the lowest slot, which would go first each time if a boot forgot that it was asked.
    for n in 1..30 {
        let boot = start + every_ms * n;
        while let Some(at) = rig.core.next_deadline_ms().filter(|&at| at < boot) {
            rig.now = rig.now.max(at);
            rig.core.on_tick(rig.now);
            if let Some(ask) = rig.core.next_send(rig.now) {
                asked.push((ask.slot.as_u8(), rig.now - start));
                if ask.slot != slot(0) {
                    rig.answer(ask.slot.as_u8(), Recalibration::Calibrated);
                }
            }
        }
        rig.now = boot;
        rig.hear(0, &Heartbeat { counter: 400 - n as u32, ..beat(0) });
    }
    asked
}

#[test]
fn calibrator_asks_the_rest_when_one_node_reboots_within_quiet_time() {
    for every_ms in [1_000, QUIET_MS - 1] {
        let asked = asked_while_n0_reboots(every_ms);
        assert_eq!(asked[0], (0, QUIET_MAX_MS), "held back no longer than this");
        let of = |byte| asked.iter().filter(|(asked, _)| *asked == byte).count();
        assert_eq!((of(1), of(2)), (1, 1), "every {every_ms} ms: {asked:?}");
    }
}

#[test]
fn calibrator_asks_the_rest_when_one_node_reboots_past_quiet_time() {
    for every_ms in [QUIET_MS + 1, 2 * QUIET_MS] {
        let asked = asked_while_n0_reboots(every_ms);
        assert_eq!(asked[0], (0, QUIET_MS), "between two boots");
        let of = |byte| asked.iter().filter(|(asked, _)| *asked == byte).count();
        assert_eq!((of(1), of(2)), (1, 1), "every {every_ms} ms: {asked:?}");
        // Every request goes a quiet time after N0's last boot.
        for (_, at) in &asked {
            assert!(at % every_ms >= QUIET_MS, "every {every_ms} ms: {asked:?}");
        }
    }
}

#[test]
fn calibrator_passes_over_slot_when_it_is_absent() {
    let mut rig = Rig::booted(&[0, 1]);
    rig.present(&[1]);
    assert_eq!(rig.serve(Recalibration::Calibrated), Some(1));
    assert_eq!(rig.next(), None, "a debt waits for its node");
    let notes = rig.notes();
    assert!(matches!(notes[..], [_, Note::Ended { calibrated: 1, gave_up: 0, .. }]), "{notes:?}");
    // The same life comes back, still owed and with every try left.
    rig.now += 60_000;
    rig.present(&[0, 1]);
    for _ in 0..TRIES {
        assert_eq!(rig.serve(Recalibration::NotCalibrated), Some(0));
    }
    assert_eq!(rig.next(), None);
}

#[test]
fn calibrator_ends_quietly_when_every_node_leaves_unserved() {
    let mut rig = Rig::booted(&[0, 1]);
    rig.present(&[]);
    assert_eq!(rig.next(), None);
    assert_eq!(rig.notes(), []);
}

#[test]
fn calibrator_retries_then_gives_up_when_every_try_fails() {
    type Fail = fn(&mut Rig, Ask);
    let fails: [(Why, Fail); 3] = [
        (Why::NotCalibrated, |rig, ask| {
            rig.core.on_delivered(ask.id, rig.now);
            rig.answer(ask.slot.as_u8(), Recalibration::NotCalibrated);
        }),
        (Why::Undelivered, |rig, ask| rig.core.on_undelivered(ask.id, rig.now)),
        (Why::Silent, |rig, ask| {
            rig.core.on_delivered(ask.id, rig.now);
            rig.now += ANSWER_MS;
            rig.core.on_tick(rig.now);
        }),
    ];
    for (why, fail) in fails {
        let mut rig = Rig::booted(&[0]);
        for n in 0..TRIES {
            let failed = rig.now;
            let ask = rig.next_ask().expect("a try");
            if n > 0 {
                assert_eq!(rig.now, failed + RETRY_MS, "{why:?}");
            }
            assert_eq!(rig.notes(), [], "{why:?}");
            fail(&mut rig, ask);
        }
        assert_eq!(rig.next(), None, "{why:?}");
        let notes = rig.notes();
        assert_eq!(notes[0], Note::GaveUp { slot: slot(0), why, tries: TRIES });
        assert!(matches!(notes[1], Note::Ended { calibrated: 0, gave_up: 1, .. }), "{notes:?}");
    }
}

#[test]
fn calibrator_asks_another_node_when_one_waits_for_its_retry() {
    let mut rig = Rig::booted(&[0, 1]);
    assert_eq!(rig.serve(Recalibration::NotCalibrated), Some(0));
    let failed = rig.now;
    assert_eq!(rig.next(), Some((1, failed + GAP_MS)));
}

#[test]
fn calibrator_holds_sequence_when_request_is_still_in_downlink() {
    let mut rig = Rig::booted(&[0, 1]);
    let ask = rig.next_ask().expect("a request");
    let asked = rig.now;
    assert_eq!(rig.core.next_deadline_ms(), Some(asked + OUTCOME_MS));
    rig.now += OUTCOME_MS - 1;
    rig.core.on_tick(rig.now);
    assert_eq!(rig.core.next_send(rig.now), None);
    // Its time to answer runs from its delivery.
    rig.core.on_delivered(ask.id, rig.now);
    assert_eq!(rig.core.next_deadline_ms(), Some(rig.now + ANSWER_MS));
}

#[test]
fn calibrator_gives_up_on_request_when_bus_never_answers_it() {
    let mut rig = Rig::booted(&[0, 1]);
    let ask = rig.next_ask().expect("a request");
    let asked = rig.now;
    assert_eq!(rig.next(), Some((1, asked + OUTCOME_MS + GAP_MS)));
    // Its outcome comes after all, and is no one's.
    rig.core.on_undelivered(ask.id, rig.now);
    assert_eq!(rig.core.next_deadline_ms(), Some(rig.now + OUTCOME_MS));
}

#[test]
fn calibrator_spends_no_try_when_node_is_updating() {
    let mut rig = Rig::booted(&[0]);
    for _ in 0..3 * TRIES {
        assert_eq!(rig.serve(Recalibration::Updating), Some(0));
        let refused = rig.now;
        assert_eq!(rig.core.next_deadline_ms(), Some(refused + RETRY_MS));
    }
    assert_eq!(rig.serve(Recalibration::Calibrated), Some(0));
    let notes = rig.notes();
    assert!(matches!(notes[..], [Note::Settled(_), Note::Ended { gave_up: 0, .. }]), "{notes:?}");
}

#[test]
fn calibrator_gives_up_at_first_try_when_node_answers_radio_off() {
    let mut rig = Rig::booted(&[0]);
    assert_eq!(rig.serve(Recalibration::RadioOff), Some(0));
    assert_eq!(rig.next(), None);
    let gave_up = Note::GaveUp { slot: slot(0), why: Why::RadioOff, tries: 0 };
    assert_eq!(rig.notes()[0], gave_up);
}

#[test]
fn calibrator_ends_request_when_its_node_restarts() {
    let mut rig = Rig::booted(&[0]);
    let ask = rig.next_ask().expect("a request");
    rig.core.on_delivered(ask.id, rig.now);
    rig.now += 300;
    rig.hear(0, &reboot(0));
    let heard = rig.now;
    assert_eq!(rig.next(), Some((0, heard + QUIET_MS)), "neither its answer nor its silence");
    assert_eq!(rig.notes(), []);
}

#[test]
fn calibrator_gives_every_try_again_when_node_restarts() {
    let mut rig = Rig::booted(&[0]);
    for _ in 1..TRIES {
        assert_eq!(rig.serve(Recalibration::NotCalibrated), Some(0));
    }
    rig.hear(0, &reboot(0));
    for _ in 0..TRIES {
        assert_eq!(rig.serve(Recalibration::NotCalibrated), Some(0));
    }
    assert_eq!(rig.next(), None);
}

#[test]
fn calibrator_settles_slot_when_answer_comes_late() {
    let mut rig = Rig::booted(&[0]);
    let ask = rig.next_ask().expect("a request");
    rig.core.on_delivered(ask.id, rig.now);
    rig.now += ANSWER_MS;
    rig.core.on_tick(rig.now);
    rig.now += 100;
    rig.answer(0, Recalibration::Calibrated);
    assert_eq!(rig.next(), None);
    assert_eq!(rig.notes()[0], Note::Settled(slot(0)));
}

#[test]
fn calibrator_ignores_result_when_answer_names_another_node() {
    let mut rig = Rig::booted(&[0]);
    rig.next_ask().expect("a request");
    let answer = Recalibrated { mac: mac(5), result: Recalibration::Calibrated, took_ms: 36 };
    rig.core.on_recalibrated(slot(0), &answer.encode(), rig.now);
    assert_eq!(rig.notes(), []);
    assert!(rig.next().is_some(), "asked again");
}

#[test]
fn calibrator_waits_for_answer_and_spacing_when_host_asks_a_node() {
    let mut rig = Rig::booted(&[0, 1]);
    rig.now += QUIET_MS;
    rig.core.on_host_ask(slot(1), 7, rig.now);
    assert_eq!(rig.core.next_send(rig.now), None);
    rig.core.on_delivered(7, rig.now);
    assert_eq!(rig.core.next_deadline_ms(), Some(rig.now + ANSWER_MS));
    rig.now += 200;
    rig.answer(1, Recalibration::Calibrated);
    let answered = rig.now;
    // The host's request served the slot too.
    assert_eq!(rig.notes(), [Note::Settled(slot(1))]);
    assert_eq!(rig.next(), Some((0, answered + GAP_MS)));
    rig.answer(0, Recalibration::Calibrated);
    assert_eq!(rig.next(), None);
}

#[test]
fn calibrator_goes_on_when_host_request_comes_to_nothing() {
    // Undelivered.
    let mut rig = Rig::booted(&[0]);
    rig.now += QUIET_MS;
    rig.core.on_host_ask(slot(1), 7, rig.now);
    rig.core.on_undelivered(7, rig.now);
    let ended = rig.now;
    assert_eq!(rig.next(), Some((0, ended + GAP_MS)));
    // Delivered, and never answered.
    let mut rig = Rig::booted(&[0]);
    rig.now += QUIET_MS;
    rig.core.on_host_ask(slot(1), 7, rig.now);
    rig.core.on_delivered(7, rig.now);
    let delivered = rig.now;
    assert_eq!(rig.next(), Some((0, delivered + ANSWER_MS + GAP_MS)));
    // No word from the bus.
    let mut rig = Rig::booted(&[0]);
    rig.now += QUIET_MS;
    rig.core.on_host_ask(slot(1), 7, rig.now);
    let asked = rig.now;
    assert_eq!(rig.next(), Some((0, asked + OUTCOME_MS + GAP_MS)));
}

#[test]
fn calibrator_spends_no_try_when_failed_answer_is_to_host() {
    let mut rig = Rig::booted(&[0]);
    rig.core.on_host_ask(slot(0), 7, rig.now);
    rig.core.on_delivered(7, rig.now);
    rig.answer(0, Recalibration::NotCalibrated);
    for _ in 0..TRIES {
        assert_eq!(rig.serve(Recalibration::NotCalibrated), Some(0));
    }
    assert_eq!(rig.next(), None);
}

#[test]
fn calibrator_gives_answer_to_older_request_when_host_asks_same_node() {
    let mut rig = Rig::booted(&[0, 1]);
    let ask = rig.next_ask().expect("a request");
    rig.core.on_delivered(ask.id, rig.now);
    rig.now += 10;
    rig.core.on_host_ask(slot(0), 7, rig.now);
    rig.core.on_delivered(7, rig.now);
    let delivered = rig.now;
    rig.now += 100;
    rig.answer(0, Recalibration::Calibrated);
    // The host's is still out, so its node may calibrate again.
    assert_eq!(rig.core.next_deadline_ms(), Some(delivered + ANSWER_MS));
    rig.now += 100;
    rig.answer(0, Recalibration::Calibrated);
    let answered = rig.now;
    assert_eq!(rig.next(), Some((1, answered + GAP_MS)));
}

#[test]
fn calibrator_sends_every_id_from_calibrate_id_up_when_counter_wraps() {
    let mut rig = Rig::booted(&[0]);
    for n in 0..=256u16 {
        let ask = rig.next_ask().expect("a request");
        assert_eq!(ask.id, CALIBRATE_ID + n % 256);
        rig.answer(0, Recalibration::Updating);
    }
}
