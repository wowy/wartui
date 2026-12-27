//! Byte-exact checks on the message bodies node-bus records carry.
//!
//! These vectors are written out by hand, and there is nothing else they could be:
//! the wire is ours in both directions, so there is no second implementation to check
//! against — only the rule that a byte written here is a byte a node is already sending,
//! and changing one is changing the protocol. So every vector spells out what it pins.

use wartui_proto::bus::{
    ASSIGN_FLAG_BLE, ASSIGN_LEN, Assign, Board, Capabilities, DecodeError, DieTemp, DownMsg,
    DownType, EXT_MAX, HEARTBEAT_IDENTITY_LEN, HEARTBEAT_LEN, HEARTBEAT_PREFIX_LEN, Heartbeat,
    LISTEN_CHANNELS_MAX, LISTEN_HEADER, LISTEN_MAX, LISTEN_RECORD, ListenChannel, ListenMsg,
    NodeBus, PANIC_MAX, PANIC_MIN, PANIC_TEXT_MAX, PanicMsg, RECALIBRATE_LEN, RECALIBRATED_LEN,
    Recalibrate, Recalibrated, Recalibration, RecordKind, SIGHTING_BATCH_HEADER,
    SIGHTING_BATCH_MAX, SIGHTING_RECORD_MAX, SIGHTING_RECORD_MIN, SIGHTINGS_PER_BATCH_MAX,
    SSID_MAX, STOP_LEN, Security, SightingBatch, SightingBatchWriter, SightingMsg, Stop,
    UPDATE_ABORT_LEN, UPDATE_BEGIN_LEN, UPDATE_CHUNK, UPDATE_CHUNK_HEADER, UPDATE_CHUNK_MAX,
    UPDATE_COMMIT_LEN, UPDATE_CONFIRM_LEN, UPDATE_STATUS_LEN, UpMsg, UpType, UpdateAbort,
    UpdateBegin, UpdateChunk, UpdateCommit, UpdateConfirm, UpdateState, UpdateStatus, Vdd, Version,
};
use wartui_proto::link::{MAX_NODE_DOWN, MAX_NODE_PAYLOAD};
use wartui_proto::plan::{ChannelSet, IndexRun};
use wartui_proto::reset::ResetCause;

const HEARTBEAT: &[u8] = &[
    0x00, 0x01, 0x02, // version 0.1.2
    0x01, // board: ESP32-C5
    0x01, // flags: 5g
    0x02, 0x00, 0x00, 0x00, 0x0D, 0x20, // mac 02:00:00:00:0D:20
    0x78, 0x56, 0x34, 0x12, // counter 0x1234_5678, little-endian
    0x05, // epoch
    0x2A, 0x00, // wifi_refused 42, little-endian
    0x04, 0x03, // ble_refused 0x0304, little-endian
    0x05, // reset_cause: brownout
    0x43, // vdd: code 67, 3304 mV
    0x51, // die_temp: code 81, 41 °C
    0x40, 0x9C, 0x00, 0x00, // heap_free 40,000, little-endian
    0x60, 0xEA, 0x00, 0x00, // heap_used 60,000, little-endian
    0x2C, 0x0F, 0x01, 0x00, // heap_high_water 69,420, little-endian
    0x01, 0x11, // bus.bad_magic 0x1101, little-endian, as every bus field
    0x02, 0x12, // bus.bad_crc 0x1202
    0x03, 0x13, // bus.bad_len 0x1303
    0x04, 0x14, // bus.gaps 0x1404
    0x05, 0x15, // bus.early 0x1505
    0x06, 0x16, // bus.arm_failed 0x1606
    0x07, 0x17, // bus.inbox_full 0x1707
    0x08, 0x18, // bus.out_of_order 0x1808
    0x09, 0x19, // bus.repeats 0x1909
    0x0A, 0x1A, // bus.replaced 0x1A0A
    0x0B, 0x1B, // bus.resent 0x1B0B
    0x0C, 0x1C, // bus.undelivered 0x1C0C
    0x0D, 0x1D, // bus.handler_max_us 0x1D0D
    0x0E, 0x1E, // bus.settle_max_us 0x1E0E
];

/// [`HEARTBEAT`]'s bus counters, field by field.
const HEARTBEAT_BUS: NodeBus = NodeBus {
    bad_magic: 0x1101,
    bad_crc: 0x1202,
    bad_len: 0x1303,
    gaps: 0x1404,
    early: 0x1505,
    arm_failed: 0x1606,
    inbox_full: 0x1707,
    out_of_order: 0x1808,
    repeats: 0x1909,
    replaced: 0x1A0A,
    resent: 0x1B0B,
    undelivered: 0x1C0C,
    handler_max_us: 0x1D0D,
    settle_max_us: 0x1E0E,
};

/// A heartbeat from a node unassigned since boot: epoch 0, never sent by the host.
const HEARTBEAT_NO_EPOCH: &[u8] = &[
    0x00, 0x01, 0x00, // version 0.1.0
    0x01, // board: ESP32-C5
    0x02, // flags: trial, 5 GHz clear
    0x02, 0x00, 0x00, 0x00, 0x1A, 0x50, // mac 02:00:00:00:1A:50
    0x78, 0x56, 0x34, 0x12, // counter 0x1234_5678, little-endian
    0x00, // epoch: none held
    0x00, 0x00, // wifi_refused 0
    0x00, 0x00, // ble_refused 0
    0x01, // reset_cause: power on
    0x00, // vdd: no reading
    0xFF, // die_temp: no reading
    0x00, 0x00, 0x00, 0x00, // heap_free 0
    0x00, 0x00, 0x00, 0x00, // heap_used 0
    0x00, 0x00, 0x00, 0x00, // heap_high_water 0
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // bus: bad_magic to gaps 0
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // early to out_of_order 0
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // repeats to undelivered 0
    0x00, 0x00, 0x00, 0x00, // handler_max_us and settle_max_us 0
];

/// A Wi-Fi record: no header of its own, since [`SightingBatch`] carries one
/// for the whole batch.
const WIFI_RECORD: &[u8] = &[
    0x00, // kind: Wi-Fi
    0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, // bssid
    0x0B, // channel 11
    0xD6, // rssi -42
    0x03, // security: [WPA2_PSK]
    0x06, // ssid_len
    b'M', b'y', b',', b'N', b'e', b't', // and the comma survives
    0x00, // no trailer: this access point beaconed no roaming consortium
];

/// A BLE record from an advertiser that sent no name and no manufacturer data.
const BLE_RECORD: &[u8] = &[
    0x01, // kind: BLE
    0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, // address
    0x00, // channel 0, which is what BLE reports
    0xBA, // rssi -70
    0x0A, // security: [BLE]
    0x00, // no name
    0x01, // ext_len: the flags byte alone
    0x00, // flags: public address, not connectable
];

/// A Wi-Fi record whose beacon carried the OpenRoaming roaming consortium
/// triple, verbatim in the trailer: count, the nibble-packed lengths, then
/// three five-byte identifiers. The widest record there is.
const WIFI_RCOI_RECORD: &[u8] = &[
    0x00, // kind: Wi-Fi
    0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, // bssid
    0x0B, // channel 11
    0xD6, // rssi -42
    0x03, // security: [WPA2_PSK]
    0x06, // ssid_len
    b'M', b'y', b',', b'N', b'e', b't', 0x11, // ext_len: 17, the most there is
    0x02, // ANQP OI count
    0x55, // OI lengths: five and five, the third implicit
    0x5A, 0x03, 0xBA, 0x00, 0x00, // 5A03BA0000
    0xBA, 0xA2, 0xD0, 0x00, 0x00, // BAA2D00000
    0xBA, 0xA2, 0xD0, 0x20, 0x00, // BAA2D02000
];

/// A BLE record from an advertiser that sent a name and a manufacturer identifier.
const BLE_MFGR_RECORD: &[u8] = &[
    0x01, // kind: BLE
    0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, // address
    0x00, // channel 0
    0xBA, // rssi -70
    0x0A, // security: [BLE]
    0x03, b'T', b'a', b'g', // the advertised name, as the SSID
    0x03, // ext_len: flags and identifier
    0x03, // flags: random address, connectable
    0x4C, 0x00, // company identifier 76, little-endian
];

/// One batch, carrying the one Wi-Fi record above.
const SIGHTING_BATCH_1: &[u8] = &[
    0x01, 0x00, // seq 1, little-endian
    0x01, // count
    0x00, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x0B, 0xD6, 0x03, 0x06, b'M', b'y', b',', b'N', b'e',
    b't', 0x00, // WIFI_RECORD
];

/// A single-record BLE batch, for the tests that want `UpMsg::Sightings` on a
/// BLE record without a Wi-Fi one alongside it.
const SIGHTING_BATCH_BLE: &[u8] = &[
    0x09, 0x00, // seq 9
    0x01, // count
    0x01, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x00, 0xBA, 0x0A, 0x00, 0x01,
    0x00, // BLE_RECORD
];

/// A mixed batch: Wi-Fi, then BLE, then the widest record there is.
const SIGHTING_BATCH_3: &[u8] = &[
    0x07, 0x00, // seq 7
    0x03, // count
    // WIFI_RECORD
    0x00, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x0B, 0xD6, 0x03, 0x06, b'M', b'y', b',', b'N', b'e',
    b't', 0x00, //
    // BLE_RECORD
    0x01, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x00, 0xBA, 0x0A, 0x00, 0x01, 0x00, //
    // WIFI_RCOI_RECORD
    0x00, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x0B, 0xD6, 0x03, 0x06, b'M', b'y', b',', b'N', b'e',
    b't', 0x11, 0x02, 0x55, 0x5A, 0x03, 0xBA, 0x00, 0x00, 0xBA, 0xA2, 0xD0, 0x00, 0x00, 0xBA, 0xA2,
    0xD0, 0x20, 0x00,
];

const ASSIGN: &[u8] = &[
    0x07, // epoch
    0x00, // flags
    0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, // indices 16..=23
];

const ASSIGN_BLE: &[u8] = &[
    0xC8, // epoch 200
    0x01, // ASSIGN_FLAG_BLE
    0x41, 0x20, 0x00, 0x00, 0x00, 0x02, // indices 0, 6, 13 and 41
];

/// The assignment a node whose whole job is Bluetooth is sent: the flag, and an
/// empty [`ChannelSet`]. The one assignment carrying a mask of zero, and the reason an
/// empty mask means "Bluetooth is all of it" rather than "scan nothing".
const ASSIGN_BLE_ONLY: &[u8] = &[
    0x09, // epoch
    0x01, // ASSIGN_FLAG_BLE
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // no channels at all
];

/// Empty: the whole instruction is the type byte.
const STOP: &[u8] = &[];

/// An update session opening: session 7, a 0x0001_E240-byte image (123456), a hash of
/// 0x00..=0x1F, version 0.2.3, for an ESP32-C6.
const OTA_BEGIN: &[u8] = &[
    0x07, // session
    0x40, 0xE2, 0x01, 0x00, // len 123456, little-endian
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, // sha256
    0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F, //
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, //
    0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x1F, //
    0x00, 0x02, 0x03, // version 0.2.3
    0x02, // board: ESP32-C6
];

/// A final chunk of three bytes. Data runs to the end of the body; nothing says its length.
const OTA_CHUNK_SHORT: &[u8] = &[
    0x07, // session
    0x00, 0x04, 0x01, 0x00, // offset 0x0001_0400, little-endian
    0xAA, 0xBB, 0xCC, // data
];

/// The session.
const OTA_COMMIT: &[u8] = &[0x07];

/// The session.
const OTA_ABORT: &[u8] = &[0x07];

/// Empty: the whole instruction is the type byte.
const OTA_CONFIRM: &[u8] = &[];

/// A node answering session 7: receiving, and wanting offset 0x0000_2000 next.
const OTA_STATUS: &[u8] = &[
    0x07, // session
    0x01, // state: receiving
    0x00, 0x20, 0x00, 0x00, // next_offset 8192, little-endian
];

#[test]
fn bus_msg_codec_matches_expected_body_lengths_when_checking_constants() {
    assert_eq!(HEARTBEAT.len(), HEARTBEAT_LEN);
    assert_eq!(ASSIGN.len(), ASSIGN_LEN);
    assert_eq!(
        BLE_RECORD.len(),
        SIGHTING_RECORD_MIN + 1,
        "the floor, and a BLE record's flags byte"
    );
    assert_eq!(
        WIFI_RCOI_RECORD.len(),
        SIGHTING_RECORD_MIN + 6 + EXT_MAX,
        "the widest trailer there is"
    );
    assert_eq!(SIGHTING_RECORD_MAX, SIGHTING_RECORD_MIN + SSID_MAX + EXT_MAX);
    assert_eq!(
        SIGHTING_BATCH_1.len(),
        SIGHTING_BATCH_HEADER + WIFI_RECORD.len(),
        "the header plus the one record it carries"
    );
    assert_eq!(STOP.len(), STOP_LEN, "empty");
    assert_eq!(LISTEN_MAX, 499, "a record for every channel but 14");
    // The ceiling is the 1024 bytes every body a node sends keeps to, and a batch is packed
    // to fill exactly that many.
    const {
        assert!(HEARTBEAT_LEN < 64 && SIGHTING_RECORD_MAX < SIGHTING_BATCH_MAX);
        assert!(SIGHTING_BATCH_MAX == MAX_NODE_PAYLOAD);
    };
}

#[test]
fn heartbeat_serializes_byte_for_byte_when_encoded_and_decoded() {
    let msg = Heartbeat {
        capabilities: Capabilities {
            version: Version::new(0, 1, 2),
            board: Board::Esp32c5,
            five_ghz: true,
            trial: false,
            radio_off: false,
        },
        mac: [0x02, 0, 0, 0, 0x0D, 0x20],
        counter: 0x1234_5678,
        epoch: 5,
        wifi_refused: 42,
        ble_refused: 0x0304,
        reset_cause: ResetCause::Brownout,
        vdd: Vdd(67),
        die_temp: DieTemp(81),
        heap_free: 40_000,
        heap_used: 60_000,
        heap_high_water: 69_420,
        bus: HEARTBEAT_BUS,
    };
    assert_eq!(msg.encode().as_slice(), HEARTBEAT);
    assert_eq!(Heartbeat::decode(HEARTBEAT), Ok(msg));
}

#[test]
fn heartbeat_serializes_epoch_zero_when_node_holds_no_assignment() {
    let msg = Heartbeat {
        capabilities: Capabilities {
            version: Version::new(0, 1, 0),
            board: Board::Esp32c5,
            five_ghz: false,
            trial: true,
            radio_off: false,
        },
        mac: [0x02, 0, 0, 0, 0x1A, 0x50],
        counter: 0x1234_5678,
        epoch: 0,
        wifi_refused: 0,
        ble_refused: 0,
        reset_cause: ResetCause::PowerOn,
        vdd: Vdd::NONE,
        die_temp: DieTemp::NONE,
        heap_free: 0,
        heap_used: 0,
        heap_high_water: 0,
        bus: NodeBus::default(),
    };
    assert_eq!(msg.encode().as_slice(), HEARTBEAT_NO_EPOCH);
    assert_eq!(Heartbeat::decode(HEARTBEAT_NO_EPOCH), Ok(msg));
}

#[test]
fn heartbeat_carries_mac_after_prefix_when_encoded() {
    let decoded = Heartbeat::decode(HEARTBEAT).expect("valid");
    assert_eq!(decoded.mac, [0x02, 0, 0, 0, 0x0D, 0x20]);
    assert_eq!(&HEARTBEAT[HEARTBEAT_PREFIX_LEN..HEARTBEAT_IDENTITY_LEN], &decoded.mac);
}

#[test]
fn heartbeat_serializes_counter_as_little_endian_when_encoded() {
    // A counter read big-endian would still be monotonic, so the reboot
    // detector would never notice; only the bytes say which it is.
    let decoded = Heartbeat::decode(HEARTBEAT).expect("valid");
    assert_eq!(decoded.counter, 0x1234_5678);
    assert_eq!(&HEARTBEAT[11..15], &[0x78, 0x56, 0x34, 0x12]);
}

#[test]
fn heartbeat_serializes_refusal_counts_as_little_endian_when_encoded() {
    let decoded = Heartbeat::decode(HEARTBEAT).expect("valid");
    assert_eq!(decoded.wifi_refused, 42);
    assert_eq!(decoded.ble_refused, 0x0304);
    assert_eq!(&HEARTBEAT[16..18], &[0x2A, 0]);
    assert_eq!(&HEARTBEAT[18..20], &[0x04, 0x03]);
}

#[test]
fn heartbeat_round_trips_reset_cause_when_encoded_at_its_offset() {
    let decoded = Heartbeat::decode(HEARTBEAT).expect("valid");
    assert_eq!(decoded.reset_cause, ResetCause::Brownout);
    assert_eq!(HEARTBEAT[20], 0x05);

    for reset_cause in [
        ResetCause::PowerOn,
        ResetCause::Software,
        ResetCause::Watchdog,
        ResetCause::Lockup,
        ResetCause::Brownout,
        ResetCause::External,
        ResetCause::Unknown,
    ] {
        let msg = Heartbeat { reset_cause, ..decoded };
        let body = msg.encode();
        assert_eq!(body[20], reset_cause.as_u8());
        assert_eq!(Heartbeat::decode(&body), Ok(msg));
    }
}

#[test]
fn heartbeat_round_trips_health_when_encoded_at_its_offsets() {
    let decoded = Heartbeat::decode(HEARTBEAT).expect("valid");
    assert_eq!((decoded.vdd.mv(), decoded.die_temp.c()), (Some(3304), Some(41)));
    assert_eq!(&HEARTBEAT[21..23], &[0x43, 0x51]);

    let msg = Heartbeat { vdd: Vdd::NONE, die_temp: DieTemp::NONE, ..decoded };
    let body = msg.encode();
    assert_eq!(&body[21..23], &[0x00, 0xFF]);
    assert_eq!(Heartbeat::decode(&body), Ok(msg));
}

#[test]
fn heartbeat_serializes_heap_free_as_little_endian_when_encoded() {
    let decoded = Heartbeat::decode(HEARTBEAT).expect("valid");
    assert_eq!(decoded.heap_free, 40_000);
    assert_eq!(&HEARTBEAT[23..27], &[0x40, 0x9C, 0, 0]);

    let msg = Heartbeat { heap_free: u32::MAX, ..decoded };
    assert_eq!(&msg.encode()[23..27], &[0xFF; 4]);
    assert_eq!(Heartbeat::decode(&msg.encode()), Ok(msg));
}

#[test]
fn heartbeat_serializes_heap_used_and_high_water_as_little_endian_when_encoded() {
    let decoded = Heartbeat::decode(HEARTBEAT).expect("valid");
    assert_eq!((decoded.heap_used, decoded.heap_high_water), (60_000, 69_420));
    assert_eq!(&HEARTBEAT[27..31], &[0x60, 0xEA, 0, 0]);
    assert_eq!(&HEARTBEAT[31..35], &[0x2C, 0x0F, 0x01, 0]);

    let msg = Heartbeat { heap_used: 0x0403_0201, heap_high_water: 0x0807_0605, ..decoded };
    let body = msg.encode();
    assert_eq!(&body[27..35], &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(Heartbeat::decode(&body), Ok(msg));
}

#[test]
fn heartbeat_places_each_bus_field_at_its_offset_when_encoded() {
    // Every field differs, so two swapped fields fail here rather than round-tripping.
    let decoded = Heartbeat::decode(HEARTBEAT).expect("valid");
    assert_eq!(decoded.bus, HEARTBEAT_BUS);
    let b = HEARTBEAT_BUS;
    for (at, value) in [
        (35, b.bad_magic),
        (37, b.bad_crc),
        (39, b.bad_len),
        (41, b.gaps),
        (43, b.early),
        (45, b.arm_failed),
        (47, b.inbox_full),
        (49, b.out_of_order),
        (51, b.repeats),
        (53, b.replaced),
        (55, b.resent),
        (57, b.undelivered),
        (59, b.handler_max_us),
        (61, b.settle_max_us),
    ] {
        assert_eq!(&HEARTBEAT[at..at + 2], &value.to_le_bytes(), "the field at {at}");
    }
    assert_eq!(61 + 2, HEARTBEAT_LEN, "settle_max_us ends the body");
}

#[test]
fn vdd_encodes_no_reading_when_read_returns_zero() {
    assert_eq!(Vdd::from_mv(0), Vdd::NONE);
    assert_eq!(Vdd::NONE.mv(), None);
}

#[test]
fn vdd_rounds_to_nearest_step_when_encoding_millivolts() {
    // 800 mV above the base is 66.7 steps, so 67: 3304 mV.
    assert_eq!(Vdd::from_mv(3300), Vdd(67));
    assert_eq!(Vdd::from_mv(3300).mv(), Some(3304));
}

#[test]
fn vdd_clamps_to_encodable_range_when_reading_is_outside_it() {
    // A real reading never becomes the no-reading code.
    assert_eq!(Vdd::from_mv(2500), Vdd(1));
    assert_eq!(Vdd::from_mv(1), Vdd(1));
    assert_eq!(Vdd::from_mv(5560), Vdd(255));
    assert_eq!(Vdd::from_mv(9000), Vdd(255));
    assert_eq!(Vdd(255).mv(), Some(5560));
}

#[test]
fn vdd_displays_volts_when_formatted() {
    assert_eq!(Vdd::from_mv(3300).to_string(), "3.30 V");
    assert_eq!(Vdd::NONE.to_string(), "—");
}

#[test]
fn die_temp_encodes_whole_degrees_when_reading_is_in_range() {
    assert_eq!(DieTemp::from_c(-40), DieTemp(0));
    assert_eq!(DieTemp::from_c(41), DieTemp(81));
    assert_eq!(DieTemp::from_c(214), DieTemp(254));
    assert_eq!(DieTemp(81).c(), Some(41));
    assert_eq!(DieTemp(0).c(), Some(-40));
}

#[test]
fn die_temp_clamps_to_encodable_range_when_reading_is_outside_it() {
    assert_eq!(DieTemp::from_c(-41), DieTemp(0));
    // Above 214 °C is 254, never the no-reading code.
    assert_eq!(DieTemp::from_c(300), DieTemp(254));
}

#[test]
fn die_temp_decodes_no_reading_when_code_is_0xff() {
    assert_eq!(DieTemp(0xFF).c(), None);
    assert_eq!(DieTemp::NONE.to_string(), "—");
}

#[test]
fn die_temp_displays_celsius_when_formatted() {
    assert_eq!(DieTemp::from_c(41).to_string(), "41 °C");
    assert_eq!(DieTemp::from_c(-5).to_string(), "-5 °C");
}

#[test]
fn heartbeat_decodes_unknown_reset_cause_when_byte_unassigned() {
    // A node naming a cause this build has no name for is still a node.
    let mut body = HEARTBEAT.to_vec();
    body[20] = 0xEE;
    let decoded = Heartbeat::decode(&body).expect("valid");
    assert_eq!(decoded.reset_cause, ResetCause::Unknown);
}

#[test]
fn heartbeat_rejects_body_when_node_sends_shorter_heartbeat() {
    // A node flashed from another tree, whose heartbeat is shorter. The engine counts
    // this as incompatible and asks for a reflash.
    let got = HEARTBEAT_LEN - 2;
    assert_eq!(
        Heartbeat::decode(&HEARTBEAT[..got]),
        Err(DecodeError::BadLength { need: HEARTBEAT_LEN, got })
    );
    assert_eq!(
        UpMsg::decode(UpType::Heartbeat.as_u8(), &HEARTBEAT[..got]),
        Err(DecodeError::BadLength { need: HEARTBEAT_LEN, got })
    );
}

#[test]
fn heartbeat_rejects_body_when_node_sends_longer_heartbeat() {
    // A longer body is the dangerous half, because its leading bytes would parse.
    let mut longer = HEARTBEAT.to_vec();
    longer.push(0);
    assert_eq!(
        Heartbeat::decode(&longer),
        Err(DecodeError::BadLength { need: HEARTBEAT_LEN, got: HEARTBEAT_LEN + 1 })
    );
    assert_eq!(
        UpMsg::decode(UpType::Heartbeat.as_u8(), &longer),
        Err(DecodeError::BadLength { need: HEARTBEAT_LEN, got: HEARTBEAT_LEN + 1 })
    );
}

#[test]
fn sighting_msg_serializes_wifi_record_byte_for_byte_when_encoded_and_decoded() {
    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 11,
        rssi: -42,
        security: Security::Wpa2Psk,
        ssid: b"My,Net",
        ext: &[],
    };
    let mut buf = [0u8; SIGHTING_RECORD_MAX];
    let len = msg.encode_record_into(&mut buf).expect("SIGHTING_RECORD_MAX is always enough");
    assert_eq!(&buf[..len], WIFI_RECORD);
    assert_eq!(SightingMsg::decode_record(WIFI_RECORD), Ok((msg, WIFI_RECORD.len())));
}

#[test]
fn sighting_msg_serializes_roaming_consortium_trailer_when_encoded() {
    // The trailer is the element's body verbatim — count byte and lengths
    // byte included — so a change to how it is read costs a re-export, never
    // a re-flash.
    const OPEN_ROAMING: &[u8] = &[
        0x02, 0x55, //
        0x5A, 0x03, 0xBA, 0x00, 0x00, //
        0xBA, 0xA2, 0xD0, 0x00, 0x00, //
        0xBA, 0xA2, 0xD0, 0x20, 0x00,
    ];
    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 11,
        rssi: -42,
        security: Security::Wpa2Psk,
        ssid: b"My,Net",
        ext: OPEN_ROAMING,
    };
    let mut buf = [0u8; SIGHTING_RECORD_MAX];
    let len = msg.encode_record_into(&mut buf).expect("fits");
    assert_eq!(&buf[..len], WIFI_RCOI_RECORD);
    let (back, consumed) = SightingMsg::decode_record(WIFI_RCOI_RECORD).expect("valid");
    assert_eq!(consumed, WIFI_RCOI_RECORD.len());
    assert_eq!(back, msg);
    assert_eq!(back.ext, OPEN_ROAMING, "the body survives the wire unchanged");
}

#[test]
fn sighting_msg_preserves_comma_in_ssid_when_decoded_from_wire() {
    // The SSID is length-prefixed, so nothing has to be escaped or rewritten.
    let (decoded, _) = SightingMsg::decode_record(WIFI_RECORD).expect("valid");
    assert_eq!(decoded.ssid, b"My,Net");
}

#[test]
fn sighting_msg_serializes_ble_record_byte_for_byte_when_encoded_and_decoded() {
    let msg = SightingMsg {
        kind: RecordKind::Ble,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 0,
        rssi: -70,
        security: Security::Ble,
        ssid: b"",
        ext: &[0x00],
    };
    let mut buf = [0u8; SIGHTING_RECORD_MAX];
    let len = msg.encode_record_into(&mut buf).expect("fits");
    assert_eq!(&buf[..len], BLE_RECORD);
    assert_eq!(SightingMsg::decode_record(BLE_RECORD), Ok((msg, BLE_RECORD.len())));
}

#[test]
fn sighting_msg_serializes_ble_manufacturer_trailer_when_encoded() {
    // The wire carries the name and the trailer as bytes; `hci::BleTrailer` says what
    // the trailer's bytes mean.
    let msg = SightingMsg {
        kind: RecordKind::Ble,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 0,
        rssi: -70,
        security: Security::Ble,
        ssid: b"Tag",
        ext: &[0x03, 0x4C, 0x00],
    };
    let mut buf = [0u8; SIGHTING_RECORD_MAX];
    let len = msg.encode_record_into(&mut buf).expect("fits");
    assert_eq!(&buf[..len], BLE_MFGR_RECORD);
    assert_eq!(SightingMsg::decode_record(BLE_MFGR_RECORD), Ok((msg, BLE_MFGR_RECORD.len())));
}

#[test]
fn sighting_msg_parses_signed_rssi_and_unsigned_channel_when_decoded() {
    // 0xD6 as an unsigned byte is 214, which is a plausible-looking number and
    // a nonsensical dBm. Channel 165 is the other way round: the top of the
    // 5 GHz pool, and a channel read as a signed byte would be -91.
    let (decoded, _) = SightingMsg::decode_record(WIFI_RECORD).expect("valid");
    assert_eq!(decoded.rssi, -42);

    let msg = SightingMsg { channel: 165, ..decoded };
    let mut buf = [0u8; SIGHTING_RECORD_MAX];
    let len = msg.encode_record_into(&mut buf).expect("fits");
    assert_eq!(SightingMsg::decode_record(&buf[..len]).expect("valid").0.channel, 165);
}

#[test]
fn sighting_msg_fits_max_buffer_when_ssid_and_trailer_are_longest() {
    let ssid = [b'x'; SSID_MAX];
    let ext = [0xEE; EXT_MAX];
    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [1, 2, 3, 4, 5, 6],
        channel: 1,
        rssi: -1,
        security: Security::Open,
        ssid: &ssid,
        ext: &ext,
    };
    let mut buf = [0u8; SIGHTING_RECORD_MAX];
    let len = msg.encode_record_into(&mut buf).expect("that is what the constant is for");
    assert_eq!(len, SIGHTING_RECORD_MAX);
    let (back, consumed) = SightingMsg::decode_record(&buf[..len]).expect("valid");
    assert_eq!(consumed, len);
    assert_eq!(back.ssid, &ssid[..]);
    assert_eq!(back.ext, &ext[..]);

    // And a buffer one byte short refuses rather than truncating, so a node
    // cannot broadcast a half-formed record.
    let mut cramped = [0u8; SIGHTING_RECORD_MAX - 1];
    assert_eq!(msg.encode_record_into(&mut cramped), None);
}

#[test]
fn sighting_msg_rejects_oversized_ssid_when_encoding_or_decoding() {
    let ssid = [b'x'; SSID_MAX + 1];
    let msg = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [1, 2, 3, 4, 5, 6],
        channel: 1,
        rssi: -1,
        security: Security::Open,
        ssid: &ssid,
        ext: &[],
    };
    let mut buf = [0u8; 128];
    assert_eq!(msg.encode_record_into(&mut buf), None);

    let mut record = BLE_RECORD.to_vec();
    record[10] = 33; // ssid_len
    assert_eq!(SightingMsg::decode_record(&record), Err(DecodeError::SsidTooLong(33)));
}

#[test]
fn sighting_msg_rejects_oversized_trailer_when_encoding_or_decoding() {
    // Refused on the way in, so a node cannot broadcast it, and on the way
    // out, so a batch from a build with a wider trailer is named rather than
    // half-read.
    let msg = SightingMsg {
        kind: RecordKind::Ble,
        bssid: [1, 2, 3, 4, 5, 6],
        channel: 0,
        rssi: -1,
        security: Security::Ble,
        ssid: b"",
        ext: &[0xEE; EXT_MAX + 1],
    };
    let mut buf = [0u8; 128];
    assert_eq!(msg.encode_record_into(&mut buf), None);

    let mut record = WIFI_RECORD.to_vec();
    record[17] = 18; // ext_len
    assert_eq!(SightingMsg::decode_record(&record), Err(DecodeError::ExtTooLong(18)));
}

#[test]
fn sighting_msg_returns_too_short_error_when_trailer_length_is_truncated() {
    // `ext_len` says three and two arrived. Reading what is there would file an
    // identifier nobody sent.
    let mut record = BLE_MFGR_RECORD.to_vec();
    record.pop();
    assert_eq!(
        SightingMsg::decode_record(&record),
        Err(DecodeError::TooShort {
            need: SIGHTING_RECORD_MIN + 3 + 3,
            got: SIGHTING_RECORD_MIN + 3 + 2
        })
    );
}

#[test]
fn sighting_msg_returns_too_short_error_when_ssid_is_truncated() {
    // `ssid_len` says six and five arrived. Reading what is there would file
    // an access point under a name it never had.
    let mut record = WIFI_RECORD.to_vec();
    record.pop();
    assert_eq!(
        SightingMsg::decode_record(&record),
        Err(DecodeError::TooShort { need: SIGHTING_RECORD_MIN + 6, got: SIGHTING_RECORD_MIN + 5 })
    );
}

#[test]
fn sighting_msg_preserves_sighting_with_unknown_security_when_decoded() {
    // A node from a later build reporting a mode this host has no name for
    // still reported an access point, and the address is the part that matters.
    let mut record = BLE_RECORD.to_vec();
    record[9] = 200; // security
    let (decoded, _) = SightingMsg::decode_record(&record).expect("still a sighting");
    assert_eq!(decoded.security, Security::Unknown(200));
    assert_eq!(decoded.security.token(), None);
    assert_eq!(decoded.security.to_string(), "[UNKNOWN:200]");
}

#[test]
fn sighting_batch_writer_packs_one_record_byte_for_byte_when_built() {
    let mut writer = SightingBatchWriter::new(1);
    assert!(writer.push(&SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 11,
        rssi: -42,
        security: Security::Wpa2Psk,
        ssid: b"My,Net",
        ext: &[],
    }));
    assert_eq!(writer.len(), 1);
    assert_eq!(writer.as_bytes(), SIGHTING_BATCH_1);

    let batch = SightingBatch::decode(SIGHTING_BATCH_1).expect("valid");
    assert_eq!(batch.seq, 1);
    assert_eq!(batch.count, 1);
    let records: Vec<_> = batch.iter().collect();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].1, WIFI_RECORD);
}

#[test]
fn sighting_batch_writer_packs_mixed_records_byte_for_byte_when_built() {
    let mut writer = SightingBatchWriter::new(7);
    assert!(writer.push(&SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 11,
        rssi: -42,
        security: Security::Wpa2Psk,
        ssid: b"My,Net",
        ext: &[],
    }));
    assert!(writer.push(&SightingMsg {
        kind: RecordKind::Ble,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 0,
        rssi: -70,
        security: Security::Ble,
        ssid: b"",
        ext: &[0x00],
    }));
    // The trailer bytes of `WIFI_RCOI_RECORD`, past its own header-free fields.
    assert!(writer.push(&SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 11,
        rssi: -42,
        security: Security::Wpa2Psk,
        ssid: b"My,Net",
        ext: &WIFI_RCOI_RECORD[18..],
    }));
    assert_eq!(writer.as_bytes(), SIGHTING_BATCH_3);

    let batch = SightingBatch::decode(SIGHTING_BATCH_3).expect("valid");
    let raw: Vec<&[u8]> = batch.iter().map(|(_, raw)| raw).collect();
    assert_eq!(raw, std::vec![WIFI_RECORD, BLE_RECORD, WIFI_RCOI_RECORD]);
}

#[test]
fn sighting_batch_writer_fills_to_batch_ceiling_when_packing_minimal_records() {
    // Eighty-four bare records and one carrying a one-byte SSID sum to
    // exactly 1021 bytes behind the three-byte header: 1024 total, the batch
    // ceiling, reached at exactly SIGHTINGS_PER_BATCH_MAX records.
    // A hidden network with no roaming consortium: the smallest record a node sends.
    let minimal = SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0; 6],
        channel: 1,
        rssi: -1,
        security: Security::Open,
        ssid: b"",
        ext: &[],
    };
    let mut writer = SightingBatchWriter::new(1);
    for _ in 0..SIGHTINGS_PER_BATCH_MAX - 1 {
        assert!(writer.push(&minimal));
    }
    assert!(writer.push(&SightingMsg { ssid: b"1", ..minimal }));
    assert_eq!(writer.len(), SIGHTINGS_PER_BATCH_MAX);
    assert_eq!(writer.as_bytes().len(), SIGHTING_BATCH_MAX);

    // One more record, however small, no longer fits: nothing is written, and
    // the batch already packed is unchanged.
    assert!(!writer.push(&minimal));
    assert_eq!(writer.len(), SIGHTINGS_PER_BATCH_MAX, "the refused push wrote nothing");
    assert_eq!(writer.as_bytes().len(), SIGHTING_BATCH_MAX);

    let batch = SightingBatch::decode(writer.as_bytes()).expect("valid");
    assert_eq!(batch.iter().count(), SIGHTINGS_PER_BATCH_MAX);
}

#[test]
fn sighting_batch_rejects_body_when_count_is_zero() {
    let mut body = SIGHTING_BATCH_1[..SIGHTING_BATCH_HEADER].to_vec();
    body[2] = 0; // count
    assert_eq!(
        SightingBatch::decode(&body),
        Err(DecodeError::TooShort {
            need: SIGHTING_BATCH_HEADER + SIGHTING_RECORD_MIN,
            got: body.len(),
        })
    );
}

#[test]
fn sighting_batch_rejects_body_when_count_exceeds_records_present() {
    let mut body = SIGHTING_BATCH_1.to_vec();
    body[2] = 2; // claims a second record that is not there
    assert_eq!(
        SightingBatch::decode(&body),
        Err(DecodeError::TooShort { need: SIGHTING_RECORD_MIN, got: 0 })
    );
}

#[test]
fn sighting_batch_rejects_body_when_trailing_bytes_follow_last_record() {
    let mut body = SIGHTING_BATCH_1.to_vec();
    body.extend_from_slice(BLE_RECORD); // count still says 1
    assert_eq!(
        SightingBatch::decode(&body),
        Err(DecodeError::BadLength {
            need: SIGHTING_BATCH_HEADER + WIFI_RECORD.len(),
            got: body.len(),
        })
    );
}

#[test]
fn sighting_batch_rejects_whole_body_when_second_record_is_malformed() {
    // Validated whole before anything is yielded: a fault in the second
    // record must not let the first through.
    let second = SIGHTING_BATCH_HEADER + WIFI_RECORD.len();

    let mut bad_ssid = SIGHTING_BATCH_3.to_vec();
    bad_ssid[second + 10] = 33; // the second record's ssid_len
    assert_eq!(SightingBatch::decode(&bad_ssid), Err(DecodeError::SsidTooLong(33)));

    let mut bad_kind = SIGHTING_BATCH_3.to_vec();
    bad_kind[second] = 2; // no RecordKind is 2
    assert_eq!(SightingBatch::decode(&bad_kind), Err(DecodeError::UnknownType(2)));
}

#[test]
fn security_enum_round_trips_to_wigle_tokens_when_converted() {
    // These tokens leave the host in the `AuthMode` column, so they are a format
    // even though they never travel on the wire.
    let named = [
        (Security::Open, "[OPEN]"),
        (Security::Wep, "[WEP]"),
        (Security::WpaPsk, "[WPA_PSK]"),
        (Security::Wpa2Psk, "[WPA2_PSK]"),
        (Security::WpaWpa2Psk, "[WPA_WPA2_PSK]"),
        (Security::Wpa2Enterprise, "[WPA2]"),
        (Security::Wpa3Psk, "[WPA3_PSK]"),
        (Security::Wpa2Wpa3Psk, "[WPA2_WPA3_PSK]"),
        (Security::WapiPsk, "[WAPI_PSK]"),
        (Security::Undefined, "[UNDEFINED]"),
        (Security::Ble, "[BLE]"),
    ];
    for (security, token) in named {
        assert_eq!(security.token(), Some(token));
        assert_eq!(Security::from_u8(security.as_u8()), security);
    }
    // And `Unknown` never shadows one of the named values, so the two
    // conversions are inverses over the whole byte range.
    for raw in 0..=u8::MAX {
        assert_eq!(Security::from_u8(raw).as_u8(), raw);
    }
}

#[test]
fn assign_serializes_byte_for_byte_when_encoded_to_wire() {
    let msg = Assign { epoch: 7, flags: 0, channels: ChannelSet::from_run(IndexRun::new(16, 23)) };
    assert_eq!(msg.encode().as_slice(), ASSIGN);
    assert_eq!(Assign::decode(ASSIGN), Ok(msg));
}

#[test]
fn assign_serializes_channel_mask_as_little_endian_when_encoded() {
    // Four indices chosen to straddle byte boundaries and to reach the top of
    // the forty-two, so a mask written big-endian — or in five bytes rather
    // than six — cannot produce these bytes.
    let mut channels = ChannelSet::empty();
    for idx in [0, 6, 13, 41] {
        channels.insert(idx);
    }
    let msg = Assign { epoch: 200, flags: ASSIGN_FLAG_BLE, channels };
    assert_eq!(msg.encode().as_slice(), ASSIGN_BLE);

    let back = Assign::decode(ASSIGN_BLE).expect("valid");
    assert_eq!(back.channels.indices().collect::<Vec<_>>(), vec![0, 6, 13, 41]);
    assert!(back.scan_ble());
}

#[test]
fn assign_encodes_ble_flag_and_empty_mask_when_node_scans_bluetooth() {
    let msg = Assign { epoch: 9, flags: ASSIGN_FLAG_BLE, channels: ChannelSet::empty() };
    assert_eq!(msg.encode().as_slice(), ASSIGN_BLE_ONLY);

    let back = Assign::decode(ASSIGN_BLE_ONLY).expect("valid");
    assert!(back.channels.is_empty(), "it sniffs nothing");
    assert!(back.scan_ble(), "and the flag is what says why");
}

#[test]
fn assign_preserves_unknown_flag_bits_when_round_tripped() {
    // A newer host setting a bit this build has no name for must not have it
    // quietly dropped on the way through.
    let mut body = ASSIGN_BLE.to_vec();
    body[1] = 0b1000_0001;
    let decoded = Assign::decode(&body).expect("valid");
    assert_eq!(decoded.flags, 0b1000_0001);
    assert!(decoded.scan_ble());
    assert_eq!(decoded.encode().as_slice(), body.as_slice());
}

#[test]
fn stop_serializes_byte_for_byte_when_encoded_and_decoded() {
    assert_eq!(Stop.encode().as_slice(), STOP);
    assert_eq!(Stop::decode(STOP), Ok(Stop));
}

#[test]
fn stop_rejects_body_when_not_empty() {
    // The same reasoning `BadLength` exists for everywhere else: a wider body from a later
    // build must not be taken as a plausible stop.
    assert_eq!(Stop::decode(&[0xFF]), Err(DecodeError::BadLength { need: STOP_LEN, got: 1 }));
    assert_eq!(
        DownMsg::decode(DownType::Stop.as_u8(), ASSIGN),
        Err(DecodeError::BadLength { need: STOP_LEN, got: ASSIGN_LEN })
    );
}

#[test]
fn msg_decoder_dispatches_type_byte_to_corresponding_message_when_decoded() {
    let up = |kind: UpType, body| UpMsg::decode(kind.as_u8(), body);
    let down = |kind: DownType, body| DownMsg::decode(kind.as_u8(), body);
    assert!(matches!(up(UpType::Heartbeat, HEARTBEAT), Ok(UpMsg::Heartbeat(_))));
    assert!(matches!(up(UpType::Sightings, SIGHTING_BATCH_1), Ok(UpMsg::Sightings(_))));
    assert!(matches!(up(UpType::Sightings, SIGHTING_BATCH_BLE), Ok(UpMsg::Sightings(_))));
    assert!(matches!(up(UpType::UpdateStatus, OTA_STATUS), Ok(UpMsg::UpdateStatus(_))));
    assert!(matches!(up(UpType::Panic, PANIC), Ok(UpMsg::Panic(_))));
    assert!(matches!(up(UpType::Listen, LISTEN), Ok(UpMsg::Listen(_))));
    assert!(matches!(up(UpType::Recalibrated, RECALIBRATED), Ok(UpMsg::Recalibrated(_))));
    assert!(matches!(down(DownType::Assign, ASSIGN), Ok(DownMsg::Assign(_))));
    assert!(matches!(down(DownType::Stop, STOP), Ok(DownMsg::Stop(_))));
    assert!(matches!(down(DownType::UpdateBegin, OTA_BEGIN), Ok(DownMsg::UpdateBegin(_))));
    assert!(matches!(down(DownType::UpdateChunk, OTA_CHUNK_SHORT), Ok(DownMsg::UpdateChunk(_))));
    assert!(matches!(down(DownType::UpdateCommit, OTA_COMMIT), Ok(DownMsg::UpdateCommit(_))));
    assert!(matches!(down(DownType::UpdateAbort, OTA_ABORT), Ok(DownMsg::UpdateAbort(_))));
    assert!(matches!(down(DownType::UpdateConfirm, OTA_CONFIRM), Ok(DownMsg::UpdateConfirm(_))));
    assert!(matches!(down(DownType::Recalibrate, RECALIBRATE), Ok(DownMsg::Recalibrate(_))));
}

/// Up types 1 and 3 and down types 3 to 7 are the bus's frozen core. Their codes must never
/// change, and no code is reused.
#[test]
fn msg_types_number_each_direction_from_one_when_pinned() {
    let up = [
        UpType::Heartbeat,
        UpType::Sightings,
        UpType::UpdateStatus,
        UpType::Panic,
        UpType::Listen,
        UpType::Recalibrated,
    ];
    for (byte, kind) in (1..).zip(up) {
        assert_eq!(kind.as_u8(), byte);
        assert_eq!(UpType::from_u8(byte), Some(kind));
    }
    let down = [
        DownType::Assign,
        DownType::Stop,
        DownType::UpdateBegin,
        DownType::UpdateChunk,
        DownType::UpdateCommit,
        DownType::UpdateAbort,
        DownType::UpdateConfirm,
        DownType::Recalibrate,
    ];
    for (byte, kind) in (1..).zip(down) {
        assert_eq!(kind.as_u8(), byte);
        assert_eq!(DownType::from_u8(byte), Some(kind));
        let plain = matches!(kind, DownType::Assign | DownType::Stop | DownType::Recalibrate);
        assert_eq!(kind.is_update(), !plain);
    }
    assert_eq!(UpType::from_u8(0), None);
    assert_eq!(UpType::from_u8(7), None);
    assert_eq!(DownType::from_u8(9), None);
}

/// A panic record: the MAC, then the text.
const PANIC: &[u8] = &[
    0x02, 0x00, 0x00, 0x00, 0x0D, 0x20, // mac 02:00:00:00:0D:20
    b's', b'r', b'c', b'/', b'm', b'a', b'i', b'n', b'.', b'r', b's', b':', b'9', b':', b'5', b':',
    b' ', b'o', b'o', b'p', b's', // "src/main.rs:9:5: oops"
];

#[test]
fn panic_msg_round_trips_body_when_pinned() {
    let msg = PanicMsg::decode(PANIC).expect("valid");
    assert_eq!(msg, PanicMsg { mac: [0x02, 0, 0, 0, 0x0D, 0x20], text: "src/main.rs:9:5: oops" });
    let mut out = [0u8; PANIC_MAX];
    let len = msg.encode_into(&mut out).expect("fits");
    assert_eq!(&out[..len], PANIC);
    assert_eq!(UpMsg::Panic(msg).kind(), UpType::Panic);
}

#[test]
fn panic_msg_decodes_body_when_text_is_empty() {
    let msg = PanicMsg::decode(&PANIC[..PANIC_MIN]).expect("valid");
    assert_eq!(msg.text, "");
    let mut out = [0u8; PANIC_MIN];
    assert_eq!(msg.encode_into(&mut out), Some(PANIC_MIN));
}

#[test]
fn panic_msg_rejects_body_when_shorter_than_mac() {
    assert_eq!(
        PanicMsg::decode(&PANIC[..PANIC_MIN - 1]),
        Err(DecodeError::TooShort { need: PANIC_MIN, got: PANIC_MIN - 1 })
    );
}

#[test]
fn panic_msg_rejects_body_when_text_is_too_long() {
    let body = [b'x'; PANIC_MAX + 1];
    assert!(PanicMsg::decode(&body[..PANIC_MAX]).is_ok(), "the longest text is taken");
    assert_eq!(
        PanicMsg::decode(&body),
        Err(DecodeError::BadLength { need: PANIC_MAX, got: PANIC_MAX + 1 })
    );
    // Nor is one encoded.
    let text = core::str::from_utf8(&body[PANIC_MIN..]).expect("ascii");
    assert_eq!(text.len(), PANIC_TEXT_MAX + 1);
    let mut out = [0u8; PANIC_MAX + 1];
    assert_eq!(PanicMsg { mac: [0x02, 0, 0, 0, 0, 1], text }.encode_into(&mut out), None);
}

#[test]
fn panic_msg_rejects_body_when_text_is_not_utf8() {
    let mut body = PANIC.to_vec();
    // A lone continuation byte.
    body.push(0x80);
    assert_eq!(PanicMsg::decode(&body), Err(DecodeError::NotUtf8));
}

/// The host's request that a node calibrate its receiver again: no body.
const RECALIBRATE: &[u8] = &[];

/// A node's answer to it.
const RECALIBRATED: &[u8] = &[
    0x02, 0x00, 0x00, 0x00, 0x0D, 0x20, // mac 02:00:00:00:0D:20
    0x01, // result: calibrated
    0x2D, 0x01, // took_ms 301, little-endian
];

#[test]
fn recalibrate_msg_round_trips_body_when_pinned() {
    assert_eq!(RECALIBRATE.len(), RECALIBRATE_LEN);
    let msg = DownMsg::decode(8, RECALIBRATE).expect("valid");
    assert_eq!(msg, DownMsg::Recalibrate(Recalibrate));
    assert_eq!(msg.kind(), DownType::Recalibrate);
    assert_eq!(msg.encode_into(&mut [0u8; 1]), Some(0));
}

#[test]
fn recalibrate_msg_rejects_body_when_not_empty() {
    assert_eq!(
        Recalibrate::decode(&[0]),
        Err(DecodeError::BadLength { need: RECALIBRATE_LEN, got: 1 })
    );
}

#[test]
fn recalibrated_msg_round_trips_body_when_pinned() {
    assert_eq!(RECALIBRATED.len(), RECALIBRATED_LEN);
    let msg = Recalibrated::decode(RECALIBRATED).expect("valid");
    let want = Recalibrated {
        mac: [0x02, 0, 0, 0, 0x0D, 0x20],
        result: Recalibration::Calibrated,
        took_ms: 301,
    };
    assert_eq!(msg, want);
    assert_eq!(msg.encode(), RECALIBRATED);
    assert_eq!(UpMsg::decode(6, RECALIBRATED), Ok(UpMsg::Recalibrated(want)));
    assert_eq!(UpMsg::Recalibrated(msg).kind(), UpType::Recalibrated);
}

#[test]
fn recalibrated_msg_reads_each_result_when_byte_is_pinned() {
    let results = [
        (1, Recalibration::Calibrated),
        (2, Recalibration::NotCalibrated),
        (3, Recalibration::RadioOff),
        (4, Recalibration::Updating),
    ];
    for (byte, result) in results {
        let mut body = RECALIBRATED.to_vec();
        body[6] = byte;
        let msg = Recalibrated::decode(&body).expect("valid");
        assert_eq!(msg.result, result);
        assert_eq!(msg.encode(), body.as_slice());
        assert_eq!(result.attempted(), byte <= 2, "{byte}");
    }
}

#[test]
fn recalibrated_msg_rejects_body_when_result_is_unknown() {
    for byte in [0, 5, 0xFF] {
        let mut body = RECALIBRATED.to_vec();
        body[6] = byte;
        assert_eq!(Recalibrated::decode(&body), Err(DecodeError::UnknownResult(byte)));
    }
}

#[test]
fn recalibrated_msg_rejects_body_when_length_is_wrong() {
    let longer = [RECALIBRATED, &[0]].concat();
    for body in [&RECALIBRATED[..RECALIBRATED_LEN - 1], &longer, &[]] {
        assert_eq!(
            Recalibrated::decode(body),
            Err(DecodeError::BadLength { need: RECALIBRATED_LEN, got: body.len() })
        );
    }
}

/// A listen record of two channels, one that received nothing.
const LISTEN: &[u8] = &[
    0x02, 0x00, 0x00, 0x00, 0x0D, 0x20, // mac 02:00:00:00:0D:20
    0x02, // count
    // channel 6
    0x06, // channel
    0x28, 0x00, // dwells 40, little-endian
    0x10, 0x27, 0x00, 0x00, // frames 10,000, little-endian
    0xE8, 0x03, // beacons 1,000, little-endian
    0xB0, // weakest rssi -80
    0x9F, // noise floor min -97
    0xA1, // noise floor max -95
    // channel 165
    0xA5, // channel
    0x03, 0x00, // dwells 3
    0x00, 0x00, 0x00, 0x00, // frames 0
    0x00, 0x00, // beacons 0
    0x00, 0x00, 0x00, // no readings: nothing received
];

/// The two channels [`LISTEN`] carries.
const LISTEN_CHANNELS: [ListenChannel; 2] = [
    ListenChannel {
        channel: 6,
        dwells: 40,
        frames: 10_000,
        beacons: 1_000,
        weakest_rssi: Some(-80),
        noise_floor_min: Some(-97),
        noise_floor_max: Some(-95),
    },
    ListenChannel {
        channel: 165,
        dwells: 3,
        frames: 0,
        beacons: 0,
        weakest_rssi: None,
        noise_floor_min: None,
        noise_floor_max: None,
    },
];

#[test]
fn listen_msg_decodes_body_when_pinned() {
    assert_eq!(LISTEN.len(), LISTEN_HEADER + 2 * LISTEN_RECORD);
    let msg = ListenMsg::decode(LISTEN).expect("valid");
    assert_eq!(msg.mac, [0x02, 0, 0, 0, 0x0D, 0x20]);
    assert_eq!(msg.count(), 2);
    assert_eq!(msg.iter().collect::<Vec<_>>(), LISTEN_CHANNELS);
    assert_eq!(UpMsg::Listen(msg).kind(), UpType::Listen);
}

#[test]
fn listen_msg_round_trips_body_when_encoded() {
    let mut out = [0u8; LISTEN_MAX];
    let len = ListenMsg::encode_into([0x02, 0, 0, 0, 0x0D, 0x20], LISTEN_CHANNELS, &mut out)
        .expect("fits");
    assert_eq!(&out[..len], LISTEN);
    let msg = ListenMsg::decode(&out[..len]).expect("valid");
    let mut again = [0u8; LISTEN_MAX];
    assert_eq!(ListenMsg::encode_into(msg.mac, msg.iter(), &mut again), Some(len));
    assert_eq!(&again[..len], LISTEN);
}

#[test]
fn listen_msg_encodes_zero_readings_when_no_frames() {
    // A reading beside no frames is no reading: the wire carries 0 and the decoder `None`.
    let quiet = ListenChannel {
        frames: 0,
        weakest_rssi: Some(-50),
        noise_floor_min: Some(-90),
        noise_floor_max: Some(-90),
        ..LISTEN_CHANNELS[1]
    };
    assert_eq!(quiet.encode(), LISTEN[LISTEN_HEADER + LISTEN_RECORD..]);
    let mut out = [0u8; LISTEN_MAX];
    let len = ListenMsg::encode_into([0x02, 0, 0, 0, 0, 1], [quiet], &mut out).expect("fits");
    let got = ListenMsg::decode(&out[..len]).expect("valid").iter().next().expect("one record");
    assert_eq!(got.weakest_rssi, None);
    assert_eq!(got.noise_floor_min, None);
    assert_eq!(got.noise_floor_max, None);
}

#[test]
fn listen_msg_takes_every_channel_when_count_is_the_maximum() {
    let channels = wartui_proto::plan::SCAN_CHANNELS
        .into_iter()
        .filter(|c| *c != 14)
        .map(|c| ListenChannel { channel: c, ..LISTEN_CHANNELS[0] });
    let mut out = [0u8; LISTEN_MAX];
    assert_eq!(ListenMsg::encode_into([0x02, 0, 0, 0, 0, 1], channels, &mut out), Some(LISTEN_MAX));
    let msg = ListenMsg::decode(&out).expect("valid");
    assert_eq!(usize::from(msg.count()), LISTEN_CHANNELS_MAX);
}

#[test]
fn listen_msg_rejects_body_when_count_is_zero() {
    let mut body = LISTEN[..LISTEN_HEADER].to_vec();
    body[6] = 0;
    assert_eq!(
        ListenMsg::decode(&body),
        Err(DecodeError::TooShort { need: LISTEN_HEADER + LISTEN_RECORD, got: LISTEN_HEADER })
    );
    // Nor is one encoded.
    let mut out = [0u8; LISTEN_MAX];
    assert_eq!(ListenMsg::encode_into([0x02, 0, 0, 0, 0, 1], [], &mut out), None);
}

#[test]
fn listen_msg_rejects_body_when_shorter_than_header() {
    assert_eq!(
        ListenMsg::decode(&LISTEN[..LISTEN_HEADER - 1]),
        Err(DecodeError::TooShort { need: LISTEN_HEADER, got: LISTEN_HEADER - 1 })
    );
}

#[test]
fn listen_msg_rejects_body_when_short_of_its_records() {
    assert_eq!(
        ListenMsg::decode(&LISTEN[..LISTEN.len() - 1]),
        Err(DecodeError::BadLength { need: LISTEN.len(), got: LISTEN.len() - 1 })
    );
}

#[test]
fn listen_msg_rejects_body_when_bytes_trail_its_records() {
    let mut body = LISTEN.to_vec();
    body.push(0);
    assert_eq!(
        ListenMsg::decode(&body),
        Err(DecodeError::BadLength { need: LISTEN.len(), got: LISTEN.len() + 1 })
    );
}

#[test]
fn listen_msg_rejects_body_when_count_is_over_the_maximum() {
    let count = LISTEN_CHANNELS_MAX + 1;
    let mut body = vec![0u8; LISTEN_HEADER + LISTEN_RECORD * count];
    body[6] = u8::try_from(count).expect("fits");
    for record in body[LISTEN_HEADER..].as_chunks_mut::<LISTEN_RECORD>().0 {
        record[0] = 1;
    }
    assert_eq!(
        ListenMsg::decode(&body),
        Err(DecodeError::BadLength { need: LISTEN_MAX, got: body.len() })
    );
    // Nor is one encoded.
    let channels = (0..count).map(|_| LISTEN_CHANNELS[0]);
    let mut out = [0u8; LISTEN_MAX + LISTEN_RECORD];
    assert_eq!(ListenMsg::encode_into([0x02, 0, 0, 0, 0, 1], channels, &mut out), None);
}

#[test]
fn listen_msg_rejects_body_when_channel_is_outside_table_or_fourteen() {
    for channel in [0, 14, 15, 255] {
        let mut body = LISTEN.to_vec();
        body[LISTEN_HEADER + LISTEN_RECORD] = channel;
        assert_eq!(ListenMsg::decode(&body), Err(DecodeError::UnknownChannel(channel)));
        let bad = ListenChannel { channel, ..LISTEN_CHANNELS[0] };
        let mut out = [0u8; LISTEN_MAX];
        assert_eq!(ListenMsg::encode_into([0x02, 0, 0, 0, 0, 1], [bad], &mut out), None);
    }
}

#[test]
fn down_msg_encodes_body_when_written_into_buffer() {
    let mut out = [0u8; MAX_NODE_DOWN];
    let msg = DownMsg::Assign(Assign::decode(ASSIGN).expect("valid"));
    assert_eq!(msg.kind(), DownType::Assign);
    let len = msg.encode_into(&mut out).expect("fits");
    assert_eq!(&out[..len], ASSIGN);
    let chunk = DownMsg::UpdateChunk(UpdateChunk::decode(OTA_CHUNK_SHORT).expect("valid"));
    let len = chunk.encode_into(&mut out).expect("fits");
    assert_eq!(&out[..len], OTA_CHUNK_SHORT);
    assert_eq!(DownMsg::Stop(Stop).encode_into(&mut out), Some(0));
}

#[test]
fn msg_decoder_rejects_body_when_type_does_not_fit_it() {
    // A record names its type, so a body read under the wrong one fails its length check:
    // reading an assignment out of a heartbeat would be adopting counter bytes as a mask.
    let down = |kind: DownType, body| DownMsg::decode(kind.as_u8(), body);
    let up = |kind: UpType, body| UpMsg::decode(kind.as_u8(), body);
    assert!(matches!(down(DownType::Assign, HEARTBEAT), Err(DecodeError::BadLength { .. })));
    assert!(matches!(up(UpType::Heartbeat, ASSIGN), Err(DecodeError::BadLength { .. })));
    assert!(matches!(down(DownType::UpdateBegin, OTA_COMMIT), Err(DecodeError::BadLength { .. })));
    assert!(matches!(
        down(DownType::UpdateConfirm, OTA_COMMIT),
        Err(DecodeError::BadLength { .. })
    ));
    assert!(matches!(up(UpType::UpdateStatus, OTA_COMMIT), Err(DecodeError::BadLength { .. })));
}

#[test]
fn msg_decoder_rejects_record_when_type_byte_is_unknown() {
    assert_eq!(UpMsg::decode(0x42, HEARTBEAT), Err(DecodeError::UnknownType(0x42)));
    assert_eq!(DownMsg::decode(0x42, ASSIGN), Err(DecodeError::UnknownType(0x42)));
}

#[test]
fn msg_decoder_rejects_truncated_body_when_body_is_too_short() {
    // A batch needs its own header: seq and count.
    assert_eq!(
        UpMsg::decode(UpType::Sightings.as_u8(), &SIGHTING_BATCH_1[..SIGHTING_BATCH_HEADER - 1]),
        Err(DecodeError::TooShort { need: SIGHTING_BATCH_HEADER, got: SIGHTING_BATCH_HEADER - 1 })
    );
    // The other two are each one size, so either side of it is a layout this
    // build does not read.
    assert_eq!(
        UpMsg::decode(UpType::Heartbeat.as_u8(), &HEARTBEAT[..HEARTBEAT_LEN - 1]),
        Err(DecodeError::BadLength { need: HEARTBEAT_LEN, got: HEARTBEAT_LEN - 1 })
    );
    assert_eq!(
        DownMsg::decode(DownType::Assign.as_u8(), &ASSIGN[..ASSIGN_LEN - 1]),
        Err(DecodeError::BadLength { need: ASSIGN_LEN, got: ASSIGN_LEN - 1 })
    );
}

/// The prefix and MAC are the bus's frozen core, `HEARTBEAT_LEN` aside. They must never change:
/// any host names any node build by them.
#[test]
fn heartbeat_pins_prefix_and_mac_when_inspecting_body() {
    // Version, board and flags, then the MAC: what a host reads from a node on another
    // layout to name it.
    assert_eq!(HEARTBEAT_LEN, 63);
    assert_eq!(HEARTBEAT_PREFIX_LEN, 5);
    assert_eq!(HEARTBEAT_IDENTITY_LEN, 11);
    assert_eq!(&HEARTBEAT[..11], &[0, 1, 2, 1, 1, 0x02, 0, 0, 0, 0x0D, 0x20]);
}

#[test]
fn heartbeat_prefix_decodes_version_board_and_flags_when_body_is_exact() {
    let prefix = Capabilities::decode_prefix(HEARTBEAT).expect("a heartbeat");
    assert_eq!(prefix, Heartbeat::decode(HEARTBEAT).expect("valid").capabilities);
    assert_eq!(prefix.version, Version::new(0, 1, 2));
    assert_eq!(prefix.board, Board::Esp32c5);
}

/// The prefix decodes from a body of its five bytes alone.
#[test]
fn heartbeat_prefix_decodes_when_body_is_prefix_only() {
    // An older or newer minor's heartbeat: the prefix is all that is read.
    let older = [0, 0, 7, 2, 0];
    let caps = Capabilities::decode_prefix(&older).expect("prefix only");
    assert_eq!(caps.version, Version::new(0, 0, 7));
    assert_eq!(caps.board, Board::Esp32c6);
    assert!(!caps.five_ghz);
}

/// The frozen identity, read from a heartbeat longer than this build's, as a later build may
/// send. These bytes must never change.
#[test]
fn heartbeat_identity_reads_pinned_prefix_and_mac_when_body_is_longer_than_this_build() {
    let mut body = vec![
        0x00, 0x07, 0x01, // version 0.7.1
        0x01, // board: ESP32-C5
        0x03, // flags: 5g, trial
        0x02, 0x00, 0x00, 0x00, 0x4F, 0x98, // mac 02:00:00:00:4F:98
    ];
    body.extend_from_slice(&[0xAA; 40]);
    let caps = Capabilities {
        version: Version::new(0, 7, 1),
        board: Board::Esp32c5,
        five_ghz: true,
        trial: true,
        radio_off: false,
    };
    assert_eq!(Heartbeat::identity(&body), Ok((caps, [0x02, 0x00, 0x00, 0x00, 0x4F, 0x98])));
    assert_eq!(Capabilities::decode_prefix(&body), Ok(caps));
}

#[test]
fn heartbeat_prefix_rejects_body_when_shorter_than_prefix() {
    assert_eq!(
        Capabilities::decode_prefix(&HEARTBEAT[..4]),
        Err(DecodeError::TooShort { need: 5, got: 4 })
    );
    assert_eq!(
        Heartbeat::identity(&HEARTBEAT[..10]),
        Err(DecodeError::TooShort { need: 11, got: 10 })
    );
}

#[test]
fn msg_decoder_rejects_body_when_fixed_body_exceeds_expected_length() {
    // The half of a layout change that would otherwise be silent: a wider assignment from a
    // newer host has a known type byte and enough bytes for every field this build knows, so
    // a length check is the only thing between it and being adopted as a plausible wrong
    // share.
    let mut wider = ASSIGN.to_vec();
    wider.push(0xFF);
    assert_eq!(
        DownMsg::decode(DownType::Assign.as_u8(), &wider),
        Err(DecodeError::BadLength { need: ASSIGN_LEN, got: ASSIGN_LEN + 1 })
    );
}

/// The update records' lengths and `UPDATE_CHUNK` are the bus's frozen core. They must never
/// change: any later host updates any node build with them.
#[test]
fn update_codec_matches_expected_body_lengths_when_checking_constants() {
    assert_eq!(OTA_BEGIN.len(), UPDATE_BEGIN_LEN);
    assert_eq!(UPDATE_BEGIN_LEN, 41);
    assert_eq!(UPDATE_CHUNK_HEADER, 5);
    assert_eq!(UPDATE_CHUNK, 1024);
    assert_eq!(UPDATE_CHUNK_MAX, 1029);
    assert_eq!(OTA_COMMIT.len(), UPDATE_COMMIT_LEN);
    assert_eq!(OTA_ABORT.len(), UPDATE_ABORT_LEN);
    assert_eq!(UPDATE_COMMIT_LEN, 1);
    assert_eq!(OTA_CONFIRM.len(), UPDATE_CONFIRM_LEN);
    assert_eq!(UPDATE_CONFIRM_LEN, 0);
    assert_eq!(OTA_STATUS.len(), UPDATE_STATUS_LEN);
    assert_eq!(UPDATE_STATUS_LEN, 6);
    // A chunk is longer than anything a node sends; the status keeps to the node ceiling.
    const {
        assert!(UPDATE_CHUNK_MAX == MAX_NODE_DOWN);
        assert!(UPDATE_CHUNK_MAX > MAX_NODE_PAYLOAD);
        assert!(UPDATE_STATUS_LEN <= MAX_NODE_PAYLOAD);
    };
}

fn ota_begin() -> UpdateBegin {
    let mut sha256 = [0u8; 32];
    for (i, byte) in sha256.iter_mut().enumerate() {
        *byte = i as u8;
    }
    UpdateBegin {
        session: 7,
        len: 123_456,
        sha256,
        version: Version::new(0, 2, 3),
        board: Board::Esp32c6,
    }
}

/// These bytes are the bus's frozen core. They must never change.
#[test]
fn update_begin_serializes_byte_for_byte_when_encoded_and_decoded() {
    assert_eq!(ota_begin().encode().as_slice(), OTA_BEGIN);
    assert_eq!(UpdateBegin::decode(OTA_BEGIN), Ok(ota_begin()));
}

#[test]
fn update_begin_rejects_body_when_length_differs() {
    let mut wider = OTA_BEGIN.to_vec();
    wider.push(0);
    assert_eq!(
        UpdateBegin::decode(&wider),
        Err(DecodeError::BadLength { need: UPDATE_BEGIN_LEN, got: UPDATE_BEGIN_LEN + 1 })
    );
    assert_eq!(
        UpdateBegin::decode(&OTA_BEGIN[..UPDATE_BEGIN_LEN - 1]),
        Err(DecodeError::BadLength { need: UPDATE_BEGIN_LEN, got: UPDATE_BEGIN_LEN - 1 })
    );
}

/// These bytes are the bus's frozen core. They must never change.
#[test]
fn update_chunk_serializes_byte_for_byte_when_encoded_and_decoded() {
    let chunk = UpdateChunk { session: 7, offset: 0x0001_0400, data: &[0xAA, 0xBB, 0xCC] };
    let mut out = [0u8; UPDATE_CHUNK_MAX];
    let len = chunk.encode_into(&mut out).expect("fits");
    assert_eq!(&out[..len], OTA_CHUNK_SHORT);
    assert_eq!(UpdateChunk::decode(OTA_CHUNK_SHORT), Ok(chunk));
}

#[test]
fn update_chunk_round_trips_when_data_is_a_full_chunk() {
    let data: Vec<u8> = (0..UPDATE_CHUNK).map(|i| i as u8).collect();
    let chunk = UpdateChunk { session: 1, offset: 4096, data: &data };
    let mut out = [0u8; UPDATE_CHUNK_MAX];
    assert_eq!(chunk.encode_into(&mut out), Some(UPDATE_CHUNK_MAX));
    assert_eq!(UpdateChunk::decode(&out), Ok(chunk));
}

#[test]
fn update_chunk_rejects_body_when_data_is_empty_or_longer_than_a_chunk() {
    assert_eq!(
        UpdateChunk::decode(&OTA_CHUNK_SHORT[..UPDATE_CHUNK_HEADER]),
        Err(DecodeError::TooShort { need: UPDATE_CHUNK_HEADER + 1, got: UPDATE_CHUNK_HEADER })
    );
    let mut wider = [0u8; UPDATE_CHUNK_MAX + 1];
    wider[..UPDATE_CHUNK_HEADER].copy_from_slice(&OTA_CHUNK_SHORT[..UPDATE_CHUNK_HEADER]);
    assert_eq!(
        UpdateChunk::decode(&wider),
        Err(DecodeError::BadLength { need: UPDATE_CHUNK_MAX, got: UPDATE_CHUNK_MAX + 1 })
    );
}

#[test]
fn update_chunk_refuses_to_encode_when_data_is_empty_or_too_long() {
    let mut out = [0x5Au8; UPDATE_CHUNK_MAX];
    let empty = UpdateChunk { session: 1, offset: 0, data: &[] };
    assert_eq!(empty.encode_into(&mut out), None);
    let long = [0u8; UPDATE_CHUNK + 1];
    let long = UpdateChunk { session: 1, offset: 0, data: &long };
    assert_eq!(long.encode_into(&mut out), None);
    let short_out = &mut [0u8; UPDATE_CHUNK_HEADER + 2];
    let three = UpdateChunk { session: 1, offset: 0, data: &[1, 2, 3] };
    assert_eq!(three.encode_into(short_out), None);
    assert!(out.iter().all(|&b| b == 0x5A), "nothing written on a refusal");
}

/// These bytes are the bus's frozen core. They must never change.
#[test]
fn update_commit_and_abort_serialize_byte_for_byte_when_encoded_and_decoded() {
    assert_eq!(UpdateCommit { session: 7 }.encode().as_slice(), OTA_COMMIT);
    assert_eq!(UpdateCommit::decode(OTA_COMMIT), Ok(UpdateCommit { session: 7 }));
    assert_eq!(UpdateAbort { session: 7 }.encode().as_slice(), OTA_ABORT);
    assert_eq!(UpdateAbort::decode(OTA_ABORT), Ok(UpdateAbort { session: 7 }));

    let mut wider = OTA_COMMIT.to_vec();
    wider.push(0);
    assert_eq!(
        UpdateCommit::decode(&wider),
        Err(DecodeError::BadLength { need: UPDATE_COMMIT_LEN, got: UPDATE_COMMIT_LEN + 1 })
    );
    assert_eq!(
        UpdateAbort::decode(&OTA_ABORT[..UPDATE_ABORT_LEN - 1]),
        Err(DecodeError::BadLength { need: UPDATE_ABORT_LEN, got: UPDATE_ABORT_LEN - 1 })
    );
}

/// These bytes are the bus's frozen core. They must never change.
#[test]
fn update_confirm_serializes_byte_for_byte_when_encoded_and_decoded() {
    assert_eq!(UpdateConfirm.encode().as_slice(), OTA_CONFIRM);
    assert_eq!(UpdateConfirm::decode(OTA_CONFIRM), Ok(UpdateConfirm));
    let mut wider = OTA_CONFIRM.to_vec();
    wider.push(0);
    assert_eq!(
        UpdateConfirm::decode(&wider),
        Err(DecodeError::BadLength { need: UPDATE_CONFIRM_LEN, got: UPDATE_CONFIRM_LEN + 1 })
    );
}

/// These bytes are the bus's frozen core. They must never change.
#[test]
fn update_status_serializes_byte_for_byte_when_encoded_and_decoded() {
    let status = UpdateStatus { session: 7, state: UpdateState::Receiving, next_offset: 8192 };
    assert_eq!(status.encode().as_slice(), OTA_STATUS);
    assert_eq!(UpdateStatus::decode(OTA_STATUS), Ok(status));
    let mut wider = OTA_STATUS.to_vec();
    wider.push(0);
    assert_eq!(
        UpdateStatus::decode(&wider),
        Err(DecodeError::BadLength { need: UPDATE_STATUS_LEN, got: UPDATE_STATUS_LEN + 1 })
    );
}

/// The `UpdateState` codes 0 to 6 are the bus's frozen core. They must never change.
#[test]
fn update_state_round_trips_every_byte_when_converted() {
    let named = [
        (UpdateState::Idle, 0),
        (UpdateState::Receiving, 1),
        (UpdateState::Verified, 2),
        (UpdateState::HashMismatch, 3),
        (UpdateState::WrongBoard, 4),
        (UpdateState::TooLarge, 5),
        (UpdateState::FlashError, 6),
    ];
    for (state, byte) in named {
        assert_eq!(state.as_u8(), byte);
        assert_eq!(UpdateState::from_u8(byte), state);
    }
    for raw in 0..=u8::MAX {
        assert_eq!(UpdateState::from_u8(raw).as_u8(), raw);
    }
    assert_eq!(UpdateState::from_u8(7), UpdateState::Unknown(7));
}
