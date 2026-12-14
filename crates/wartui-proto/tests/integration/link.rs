//! The host link's framing.
//!
//! Both sample sets carry one case per variant and panic rather than `ok()` on a full
//! vector: a push that failed silently would drop a variant out of every round trip
//! below and leave the suite passing.

use heapless::{String, Vec};
use wartui_proto::ChannelPool;
use wartui_proto::bus::Version;
use wartui_proto::bus::{
    Assign, Board, Capabilities, DieTemp, DownType, Heartbeat, NodeBoard, NodeBus, RecordKind,
    Security, SightingBatchWriter, SightingMsg, Slot, UPDATE_CHUNK, UPDATE_CHUNK_MAX, UpType,
    UpdateChunk, UpdateState, UpdateStatus, Vdd,
};
use wartui_proto::fan::{FanDuty, FanStats};
use wartui_proto::fleet::{Report, ScanMode, Share};
use wartui_proto::link::{
    BENCH_PAD, BENCH_RECORD_LEN, BRIDGE_TO_HOST_CODES, BRIDGE_VERSION, BenchLoad, BenchPad,
    BluetoothStatus, BridgeHealth, BridgeToHost, Central, FRAME_VERSION, FrameAccumulator,
    FromNodeBody, GPS_FRAME, GPS_WRITE_MAX, GpsBytes, GpsWriteBytes, HOST_TO_BRIDGE_CODES,
    HostOwner, HostToBridge, LinkError, LoopPhase, MAX_FRAME, MAX_HOST_FRAME, MAX_NODE_DOWN,
    MAX_NODE_PAYLOAD, PairWindow, PowerOutcome, QueueId, QueueStat, QueueStats, RadioInfo,
    RadioLinkStats, Reads, Ready, ReadyCore, ReadyRest, SD_DATA_MAX, SD_FILES_MAX, SD_READ_MAX,
    SdDataBytes, SdFile, SdFileOutcome, SdFormatOutcome, SdLog, SdLogState, SdState, SdStatus,
    SupplyStats, ToNodeBody, Trial, UPDATE_STATUS_MAX, Undelivered, UpdateOp, UpdateStatusBytes,
    cache_chunk_body, crc16, decode_frame, decode_host_frame, encode_frame, encode_host_frame,
    image_tag,
};
use wartui_proto::plan::{PlanSettings, Planner, SparseNodes};
use wartui_proto::radio_link::update::{OP_MAX, Op};
use wartui_proto::radio_link::{BleCounters, RadioHealth};
use wartui_proto::reset::ResetCause;
use wartui_proto::sd::SdSpeed;

use crate::common::status::largest_status;

fn sample_commands() -> Vec<HostToBridge, 25> {
    let assign = Assign { epoch: 3, flags: 0, channels: wartui_proto::plan::ChannelSet::empty() };
    let body = ToNodeBody::from_slice(&assign.encode()).expect("an assignment fits");

    let mut v = Vec::new();
    v.push(HostToBridge::Identify).expect("sample_commands has room");
    v.push(HostToBridge::GetStatus).expect("sample_commands has room");
    v.push(HostToBridge::Reset).expect("sample_commands has room");
    v.push(HostToBridge::GpsWrite {
        bytes: GpsWriteBytes::from_slice(&[0xB5, 0x62, 0x06, 0x8A]).expect("fits"),
    })
    .expect("sample_commands has room");
    v.push(HostToBridge::Update(encoded_op(&Op::Begin { session: 7, len: 1234, sha256: [9; 32] })))
        .expect("sample_commands has room");
    v.push(HostToBridge::ToNode {
        slot: Slot::new(1, 2).expect("B3"),
        id: 0xBEEF,
        kind: DownType::Assign.as_u8(),
        body,
    })
    .expect("sample_commands has room");
    v.push(HostToBridge::PowerCycle { slot: Slot::new(0, 6).expect("A7") })
        .expect("sample_commands has room");
    v.push(HostToBridge::CacheImage(encoded_op(&Op::Begin {
        session: 2,
        len: 905_000,
        sha256: [5; 32],
    })))
    .expect("sample_commands has room");
    v.push(sample_chunk_command()).expect("sample_commands has room");
    v.push(HostToBridge::SetFan { duty: FanDuty::new(40).expect("in range") })
        .expect("sample_commands has room");
    v.push(HostToBridge::SetPool { pool: ChannelPool::Eu }).expect("sample_commands has room");
    v.push(HostToBridge::StartScan { bluetooth: true }).expect("sample_commands has room");
    v.push(HostToBridge::StopScan).expect("sample_commands has room");
    v.push(HostToBridge::OpenPairing).expect("sample_commands has room");
    v.push(HostToBridge::ClearBonds).expect("sample_commands has room");
    v.push(HostToBridge::SetWardriveEsp { on: true }).expect("sample_commands has room");
    v.push(HostToBridge::FormatSd).expect("sample_commands has room");
    v.push(HostToBridge::SetSdLog { on: false }).expect("sample_commands has room");
    v.push(HostToBridge::SetPlanner { planner: weighted(2) }).expect("sample_commands has room");
    v.push(HostToBridge::SetSdSpeed { speed: SdSpeed::Mhz20 }).expect("sample_commands has room");
    v.push(HostToBridge::ListSdFiles).expect("sample_commands has room");
    // 70,000 is 368 bytes into its block, so the longest read from it is 368 short.
    v.push(HostToBridge::ReadSdFile { file: 7, offset: 70_000, len: SD_READ_MAX - 368 })
        .expect("sample_commands has room");
    v.push(HostToBridge::DeleteSdFile { file: 12_345_678 }).expect("sample_commands has room");
    v.push(HostToBridge::RestartNodes).expect("sample_commands has room");
    v.push(HostToBridge::Bench { run: 3, load: BenchLoad::Burst { records: 500, rate: 2_000 } })
        .expect("sample_commands has room");
    v
}

/// Every [`SdFileOutcome`], in declaration order.
const SD_FILE_OUTCOMES: [SdFileOutcome; 8] = [
    SdFileOutcome::Done,
    SdFileOutcome::NoCard,
    SdFileOutcome::NoVolume,
    SdFileOutcome::NoFile,
    SdFileOutcome::PastEnd,
    SdFileOutcome::Gone,
    SdFileOutcome::Busy,
    SdFileOutcome::Failed,
];

/// The even planner, whose bytes the samples and pins carry.
const EVEN: PlanSettings = PlanSettings { planner: Planner::Even, sparse_nodes: SparseNodes::AUTO };

/// The weighted planner with `n` sparse nodes.
fn weighted(n: u8) -> PlanSettings {
    PlanSettings {
        planner: Planner::Weighted,
        sparse_nodes: SparseNodes::fixed(n).expect("in range"),
    }
}

/// A [`HostToBridge::ToNodeChunk`] with every field distinct, so a pin shows their order.
fn sample_chunk_command() -> HostToBridge {
    HostToBridge::ToNodeChunk {
        slot: Slot::new(1, 2).expect("B3"),
        id: 0xBEEF,
        image: 0x0403_0201,
        session: 7,
        offset: 4096,
        len: 1024,
    }
}

/// `op` as a [`HostToBridge::Update`] carries it.
fn encoded_op(op: &Op<'_>) -> UpdateOp {
    let mut buf = [0u8; OP_MAX];
    let len = op.encode(&mut buf);
    UpdateOp::from_slice(&buf[..len]).expect("an op fits")
}

/// A status as a [`BridgeToHost::Update`] carries it.
fn encoded_status(status: UpdateStatus) -> UpdateStatusBytes {
    let mut buf = [0u8; UPDATE_STATUS_MAX];
    let len = Op::Status(status).encode(&mut buf);
    UpdateStatusBytes::from_slice(&buf[..len]).expect("a status fits")
}

/// The version the sample `Ready`s carry: this build's major, so their rest reads, and a minor
/// and patch of their own, so a minor bump leaves their bytes in `link_messages.txt` alone.
const SAMPLE_VERSION: Version = Version::new(BRIDGE_VERSION.major, 0, 0);

/// The node firmware the sample heartbeat names: fixed, since the link carries a node's body
/// unread, so a node bump leaves its bytes in `link_messages.txt` alone.
const SAMPLE_NODE_VERSION: Version = Version::new(0, 7, 0);

fn sample_ready(core: ReadyCore, rest: ReadyRest) -> Ready {
    Ready { core, rest: Some(rest) }
}

/// A host frame of a code this build knows, decoded.
fn decode_host(frame: &mut [u8]) -> Result<HostToBridge, LinkError> {
    decode_host_frame(frame).map(|msg| msg.expect("a code this build knows"))
}

/// A bridge frame of a code this build knows, decoded with every message read.
fn decode_bridge(frame: &mut [u8]) -> Result<BridgeToHost, LinkError> {
    decode_frame(frame, Reads::All).map(|msg| msg.expect("a code this build knows"))
}

/// The bytes between a frame's version byte and its CRC: the message's code, then its body.
fn frame_body(frame: &[u8]) -> std::vec::Vec<u8> {
    let mut decoded = frame.to_vec();
    let len = cobs::decode_in_place(&mut decoded[..frame.len() - 1]).expect("valid cobs");
    decoded[1..len - 2].to_vec()
}

fn sample_events() -> Vec<BridgeToHost, 48> {
    let mut writer = SightingBatchWriter::new(1);
    assert!(writer.push(&SightingMsg {
        kind: RecordKind::Wifi,
        bssid: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        channel: 6,
        rssi: -50,
        security: Security::Wpa2Psk,
        ssid: b"net",
        ext: &[],
    }));
    let body = FromNodeBody::from_slice(writer.as_bytes()).expect("a batch fits the node ceiling");
    let heartbeat = Heartbeat {
        capabilities: Capabilities {
            version: SAMPLE_NODE_VERSION,
            ..Capabilities::here(Board::Esp32c5)
        },
        mac: [2, 0, 0, 0, 0, 1],
        counter: 42,
        epoch: 0,
        wifi_refused: 0,
        ble_refused: 0,
        reset_cause: ResetCause::PowerOn,
        vdd: Vdd::NONE,
        die_temp: DieTemp::NONE,
        heap_free: 40_000,
        heap_used: 0,
        heap_high_water: 0,
        bus: NodeBus::default(),
    };

    let mut v = Vec::new();
    v.push(BridgeToHost::Ready(sample_ready(
        ReadyCore {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
            image: [0; 32],
            version: SAMPLE_VERSION,
            trial: Trial::Settled,
            uptime_ms: 8_675_309,
        },
        ReadyRest {
            fw_version: String::try_from("0.1.0").expect("short"),
            // Not the defaults: a round trip that only ever carried the zero
            // variant of an enum would pass just as well with the field dropped.
            reset_cause: ResetCause::Watchdog,
            last_phase: LoopPhase::Command,
            node_board: NodeBoard::NoCarrier,
            radio: None,
        },
    )))
    .expect("sample_events has room");
    // A second one, because `Option` and the enums the first case does not reach are the
    // fields a round trip would otherwise pass on without carrying.
    v.push(BridgeToHost::Ready(sample_ready(
        ReadyCore {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC1],
            image: [0xD1; 32],
            version: SAMPLE_VERSION,
            trial: Trial::ConfirmFailed,
            uptime_ms: 1_000,
        },
        ReadyRest {
            fw_version: String::try_from("0.1.0").expect("short"),
            reset_cause: ResetCause::Lockup,
            last_phase: LoopPhase::Pump,
            node_board: NodeBoard::Carrier14,
            radio: Some(RadioInfo {
                mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC2],
                fw_version: String::try_from("0.1.1").expect("short"),
                reset_cause: ResetCause::Watchdog,
                last_phase: LoopPhase::RadioLink,
                uptime_ms: 77,
            }),
        },
    )))
    .expect("sample_events has room");
    v.push(BridgeToHost::FromNode {
        slot: Slot::new(0, 0).expect("A1"),
        rx_us: 123_456,
        kind: UpType::Sightings.as_u8(),
        body,
    })
    .expect("sample_events has room");
    v.push(BridgeToHost::FromNode {
        slot: Slot::new(1, 6).expect("B7"),
        rx_us: 7,
        kind: UpType::Heartbeat.as_u8(),
        body: FromNodeBody::from_slice(&heartbeat.encode()).expect("fits"),
    })
    .expect("sample_events has room");
    v.push(BridgeToHost::Delivered { id: 7 }).expect("sample_events has room");
    for reason in
        [Undelivered::NoNode, Undelivered::QueueFull, Undelivered::Timeout, Undelivered::NoImage]
    {
        v.push(BridgeToHost::Undelivered { id: 8, reason }).expect("sample_events has room");
    }
    v.push(BridgeToHost::Status {
        rx_count: 1000,
        dropped_tx: 0,
        uptime_ms: 60_000,
        rx_oversize: 2,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: Some(FanStats { duty: FanDuty::new(40).expect("in range"), rpm: Some(1830) }),
        supply: Some(SupplyStats {
            lost: 2,
            lost_at_ms: Some(41_000),
            back_at_ms: Some(43_100),
            out: false,
        }),
        pool: ChannelPool::Us,
        planner: EVEN,
        scan: ScanMode::WifiBluetooth,
        ble: Slot::new(1, 0),
        present: 0b11_1111,
        sd: Some(SdStatus {
            log: SdLog {
                on: true,
                state: SdLogState::Writing,
                file: Some(7),
                written: 1_200_000,
                dropped: 3,
                errors: 1,
                busy_max_us: 150,
            },
            ..SdStatus::card(SdState::Ready, 60_350, Some(60_340))
        }),
        bluetooth: usb_bluetooth(),
        health: BridgeHealth {
            p4_die_temp: DieTemp::from_c(45),
            radio: Some(RadioHealth {
                die_temp: DieTemp::from_c(42),
                vdd: Vdd::from_mv(3_300),
                heap_used: 40_000,
                heap_free: 32_000,
                heap_high_water: 51_000,
            }),
        },
    })
    .expect("sample_events has room");
    v.push(BridgeToHost::Log {
        message: String::try_from("bus A slot 3 answered").expect("short"),
    })
    .expect("sample_events has room");
    v.push(BridgeToHost::Error {
        message: String::try_from("the radio coprocessor is not answering").expect("short"),
    })
    .expect("sample_events has room");
    v.push(BridgeToHost::Gps { bytes: GpsBytes::from_slice(b"$GNGGA,").expect("fits") })
        .expect("sample_events has room");
    v.push(BridgeToHost::Update(encoded_status(UpdateStatus {
        session: 7,
        state: UpdateState::Receiving,
        next_offset: 4096,
    })))
    .expect("sample_events has room");
    for outcome in
        [PowerOutcome::Done, PowerOutcome::NoCarrier, PowerOutcome::NotDriven, PowerOutcome::Failed]
    {
        let slot = Slot::new(1, 0).expect("B1");
        v.push(BridgeToHost::PowerCycled { slot, outcome }).expect("sample_events has room");
    }
    v.push(BridgeToHost::CacheImage(encoded_status(UpdateStatus {
        session: 2,
        state: UpdateState::Verified,
        next_offset: 905_000,
    })))
    .expect("sample_events has room");
    v.push(BridgeToHost::Fleet(full_report())).expect("sample_events has room");
    for outcome in [
        SdFormatOutcome::Done,
        SdFormatOutcome::NoCard,
        SdFormatOutcome::Busy,
        SdFormatOutcome::Failed,
    ] {
        v.push(BridgeToHost::SdFormatted { outcome }).expect("sample_events has room");
    }
    let page = |files: &[(u32, u32)]| {
        files.iter().map(|&(number, size)| SdFile { number, size }).collect::<Vec<_, 64>>()
    };
    v.push(BridgeToHost::SdFiles { files: page(&[(1, 67_108_864), (2, 0)]), end: None })
        .expect("sample_events has room");
    v.push(BridgeToHost::SdFiles { files: page(&[(3, 1_234)]), end: Some(SdFileOutcome::Done) })
        .expect("sample_events has room");
    v.push(BridgeToHost::SdFiles { files: page(&[]), end: Some(SdFileOutcome::NoVolume) })
        .expect("sample_events has room");
    v.push(BridgeToHost::SdData {
        file: 7,
        offset: 70_000,
        bytes: SdDataBytes::from_slice(&[0x00, 0x01, 0xFF]).expect("fits"),
    })
    .expect("sample_events has room");
    for outcome in SD_FILE_OUTCOMES {
        v.push(BridgeToHost::SdRead { file: 7, offset: 70_000, outcome })
            .expect("sample_events has room");
    }
    for outcome in [SdFileOutcome::Done, SdFileOutcome::NoFile] {
        v.push(BridgeToHost::SdDeleted { file: 7, outcome }).expect("sample_events has room");
    }
    for outcome in [PowerOutcome::Done, PowerOutcome::NoCarrier, PowerOutcome::Failed] {
        v.push(BridgeToHost::NodesRestarted { outcome }).expect("sample_events has room");
    }
    v.push(BridgeToHost::BenchRecord {
        run: 3,
        seq: 70_000,
        end: true,
        pad: BenchPad::from_slice(&[0x55; 4]).expect("fits"),
    })
    .expect("sample_events has room");
    v
}

/// A P4 serving a host on USB, with no Bluetooth link.
fn usb_bluetooth() -> BluetoothStatus {
    BluetoothStatus {
        owner: HostOwner::Usb,
        bonds: 0,
        window: PairWindow::Closed,
        central: None,
        counters: BleCounters::default(),
        wardrive_esp: false,
    }
}

/// [`usb_bluetooth`]'s bytes: `owner`, `bonds`, `window`, `central`'s tag, eight counters, then
/// `wardrive_esp`.
const USB_BLUETOOTH_BYTES: [u8; 13] = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// `BridgeHealth::default()`'s bytes: the P4's `DieTemp::NONE`, then `radio`'s `None` tag.
const NO_HEALTH_BYTES: [u8; 2] = [0xFF, 0];

/// A Status body with a default `health` taken off its end.
fn without_health(mut body: std::vec::Vec<u8>) -> std::vec::Vec<u8> {
    let at = body.len() - NO_HEALTH_BYTES.len();
    assert_eq!(body[at..], NO_HEALTH_BYTES, "the Status ends in a default health");
    body.truncate(at);
    body
}

/// A Status body with [`usb_bluetooth`] and a default `health` taken off its end.
fn without_bluetooth(body: std::vec::Vec<u8>) -> std::vec::Vec<u8> {
    let mut body = without_health(body);
    let at = body.len() - USB_BLUETOOTH_BYTES.len();
    assert_eq!(body[at..], USB_BLUETOOTH_BYTES, "the Status ends in usb_bluetooth");
    body.truncate(at);
    body
}

/// A Status body with `sd: None`'s tag and [`usb_bluetooth`] taken off its end.
fn without_sd_and_bluetooth(body: std::vec::Vec<u8>) -> std::vec::Vec<u8> {
    let mut body = without_bluetooth(body);
    assert_eq!(body.pop(), Some(0), "`sd` is `None` ahead of `bluetooth`");
    body
}

/// A report with a share in every slot, the largest a [`BridgeToHost::Fleet`] carries.
fn full_report() -> Report {
    let mut shares = heapless::Vec::new();
    for byte in 0..14 {
        let channels = wartui_proto::plan::ChannelSet::from_bits(u64::MAX);
        let slot = Slot::from_u8(byte).expect("a slot");
        shares.push(Share { slot, epoch: 254, ble: byte == 13, channels }).expect("fits");
    }
    Report {
        mode: ScanMode::WifiBluetooth,
        pool: ChannelPool::All,
        shares,
        unreachable: wartui_proto::plan::ChannelSet::from_bits(u64::MAX),
    }
}

#[test]
fn crc16_matches_ccitt_false_standard_when_given_test_vectors() {
    // The standard check value for CRC-16/CCITT-FALSE.
    assert_eq!(crc16(b"123456789"), 0x29B1);
    assert_eq!(crc16(b""), 0xFFFF);
}

/// The bitwise form `crc16`'s table is built from, as the reference.
fn crc16_bitwise(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

#[test]
fn crc16_matches_bitwise_reference_when_given_any_input() {
    assert_eq!(crc16(&[]), crc16_bitwise(&[]));
    for byte in 0..=u8::MAX {
        assert_eq!(crc16(&[byte]), crc16_bitwise(&[byte]), "{byte:#04x}");
    }
    let all: [u8; 256] = core::array::from_fn(|i| i as u8);
    assert_eq!(crc16(&all), crc16_bitwise(&all));
    // A 1 KB xorshift buffer: a full node payload's worth of mixed bytes.
    let mut state: u32 = 0x1234_5678;
    let noise: [u8; 1024] = core::array::from_fn(|_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as u8
    });
    assert_eq!(crc16(&noise), crc16_bitwise(&noise));
}

#[test]
fn link_codec_round_trips_all_host_commands_when_encoded_and_decoded() {
    for cmd in sample_commands() {
        let mut out = [0u8; MAX_FRAME];
        let n = encode_host_frame(&cmd, &mut out).expect("encodes");
        let decoded = decode_host(&mut out[..n - 1]).expect("decodes without the terminator");
        assert_eq!(decoded, cmd);
    }
}

#[test]
fn link_codec_round_trips_all_bridge_events_when_encoded_and_decoded() {
    for event in sample_events() {
        let mut out = [0u8; MAX_FRAME];
        let n = encode_frame(&event, &mut out).expect("encodes");
        let decoded = decode_bridge(&mut out[..n - 1]).expect("decodes");
        assert_eq!(decoded, event);
    }
}

#[test]
fn link_codec_terminates_frame_with_single_null_byte_when_cobs_encoded() {
    // This is what makes the terminator unambiguous and resync possible.
    for cmd in sample_commands() {
        let mut out = [0u8; MAX_FRAME];
        let n = encode_host_frame(&cmd, &mut out).expect("encodes");
        assert_eq!(out[n - 1], 0, "frame must end with the terminator");
        assert!(!out[..n - 1].contains(&0), "COBS body must not contain a zero");
    }
}

#[test]
fn link_decoder_rejects_frame_when_payload_checksum_is_corrupted() {
    let cmd =
        HostToBridge::GpsWrite { bytes: GpsWriteBytes::from_slice(&[1, 2, 3]).expect("fits") };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");

    // Flip a bit in the body, avoiding the COBS length marker and terminator.
    let mut damaged = out;
    damaged[2] ^= 0x01;
    match decode_host(&mut damaged[..n - 1]) {
        Err(LinkError::BadChecksum { .. } | LinkError::Malformed | LinkError::Corrupt) => {}
        other => panic!("corruption slipped through as {other:?}"),
    }
}

#[test]
fn link_decoder_rejects_frame_when_protocol_version_mismatches() {
    let cmd = HostToBridge::GetStatus;
    let mut out = [0u8; MAX_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");

    // Rebuild the frame by hand with a bumped version, so the CRC stays valid
    // and the version check is genuinely what rejects it.
    let mut body = [0u8; 64];
    let mut decoded = out;
    let len = cobs::decode_in_place(&mut decoded[..n - 1]).expect("valid cobs");
    body[..len].copy_from_slice(&decoded[..len]);
    body[0] = FRAME_VERSION.wrapping_add(1);
    let crc = crc16(&body[..len - 2]);
    body[len - 2..len].copy_from_slice(&crc.to_le_bytes());

    let mut reframed = [0u8; MAX_FRAME];
    let encoded = cobs::try_encode(&body[..len], &mut reframed).expect("fits");
    assert_eq!(
        decode_host_frame(&mut reframed[..encoded]),
        Err(LinkError::VersionMismatch {
            ours: FRAME_VERSION,
            theirs: FRAME_VERSION.wrapping_add(1)
        })
    );
}

#[test]
fn frame_accumulator_delivers_sequential_frames_when_processing_continuous_stream() {
    let mut stream = std::vec::Vec::new();
    let cmds = sample_commands();
    for cmd in &cmds {
        let mut out = [0u8; MAX_FRAME];
        let n = encode_host_frame(cmd, &mut out).expect("encodes");
        stream.extend_from_slice(&out[..n]);
    }

    let mut acc = FrameAccumulator::<MAX_FRAME>::new();
    let mut got = std::vec::Vec::new();
    for byte in stream {
        if let Some(frame) = acc.push(byte) {
            got.push(decode_host(frame).expect("decodes"));
        }
    }
    assert_eq!(got, cmds.into_iter().collect::<std::vec::Vec<_>>());
}

#[test]
fn frame_accumulator_resynchronizes_cleanly_when_stream_contains_bootloader_noise() {
    // A bridge reset sprays ROM bootloader chatter down the same pipe before
    // the first real frame. Nothing before the next terminator should survive,
    // and everything after it should.
    let cmd = HostToBridge::GpsWrite {
        bytes: GpsWriteBytes::from_slice(&[0xa, 0xb, 0xc]).expect("fits"),
    };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");

    let mut stream = b"ESP-ROM:esp32c6-20220919\nwaiting for download\r\n".to_vec();
    stream.extend_from_slice(&out[..n]);

    let mut acc = FrameAccumulator::<MAX_FRAME>::new();
    let mut got = std::vec::Vec::new();
    for byte in stream {
        if let Some(frame) = acc.push(byte) {
            // The banner has no terminator, so it is still buffered ahead of
            // our frame and must fail rather than decode as something.
            if let Ok(msg) = decode_host(frame) {
                got.push(msg);
            }
        }
    }
    assert!(got.is_empty(), "the banner ran into the frame, so nothing should decode");

    // The very next frame, after that terminator, decodes cleanly.
    let mut got = std::vec::Vec::new();
    for byte in out[..n].iter().copied() {
        if let Some(frame) = acc.push(byte) {
            got.push(decode_host(frame).expect("decodes"));
        }
    }
    assert_eq!(got, std::vec![cmd]);
}

#[test]
fn frame_accumulator_ignores_leading_zeros_when_accumulating_stream() {
    let mut acc = FrameAccumulator::<MAX_FRAME>::new();
    for _ in 0..16 {
        assert!(acc.push(0).is_none(), "empty frames must not be emitted");
    }
    let cmd = HostToBridge::Reset;
    let mut out = [0u8; MAX_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    let mut got = None;
    for byte in out[..n].iter().copied() {
        if let Some(frame) = acc.push(byte) {
            got = Some(decode_host(frame).expect("decodes"));
        }
    }
    assert_eq!(got, Some(cmd));
}

#[test]
fn frame_accumulator_discards_oversized_frame_when_capacity_is_exceeded() {
    let mut acc = FrameAccumulator::<64>::new();
    for _ in 0..200 {
        assert!(acc.push(0xAB).is_none());
    }
    assert!(acc.push(0).is_none(), "an overrun frame must be dropped, not truncated");

    // And the accumulator is usable immediately afterwards.
    let cmd = HostToBridge::GetStatus;
    let mut out = [0u8; MAX_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    let mut got = None;
    for byte in out[..n].iter().copied() {
        if let Some(frame) = acc.push(byte) {
            got = Some(decode_host(frame).expect("decodes"));
        }
    }
    assert_eq!(got, Some(cmd));
}

#[test]
fn frame_accumulator_decodes_following_frame_when_truncated_frame_is_terminated() {
    // A frame cut short and closed with its own `0x00` fails alone. Without that terminator
    // the fragment would run into the next frame and cost both.
    let first = HostToBridge::GpsWrite { bytes: GpsWriteBytes::from_slice(&[1; 6]).expect("fits") };
    let second = HostToBridge::GetStatus;
    let mut out = [0u8; MAX_FRAME];
    let n = encode_host_frame(&first, &mut out).expect("encodes");
    let mut stream = out[..n / 2].to_vec();
    stream.push(0x00);
    let n = encode_host_frame(&second, &mut out).expect("encodes");
    stream.extend_from_slice(&out[..n]);

    let mut acc = FrameAccumulator::<MAX_FRAME>::new();
    let mut got = std::vec::Vec::new();
    for byte in stream {
        if let Some(frame) = acc.push(byte)
            && let Ok(msg) = decode_host(frame)
        {
            got.push(msg);
        }
    }
    assert_eq!(got, std::vec![second]);
}

#[test]
fn frame_accumulator_yields_frame_when_terminator_arrives() {
    let mut acc = FrameAccumulator::<MAX_FRAME>::new();
    let mut out = [0u8; MAX_FRAME];
    let n = encode_host_frame(&HostToBridge::GetStatus, &mut out).expect("encodes");
    for &byte in &out[..n - 1] {
        assert!(acc.push(byte).is_none());
    }
    assert!(acc.push(0).is_some());
}

#[test]
fn frame_accumulator_yields_nothing_when_overflowing_frame_terminates() {
    // An overlong frame is still arriving until its terminator, whatever the
    // accumulator kept of it.
    let mut acc = FrameAccumulator::<64>::new();
    for _ in 0..200 {
        acc.push(0xAB);
    }
    assert!(acc.push(0).is_none());
}

/// What the host recovers from a reset's banner, an optional lone `0x00`, then one
/// frame. The banner is 1.5 KB with no `0x00`, as measured off a rebooting C6.
fn after_banner(delimited: bool) -> std::vec::Vec<BridgeToHost> {
    let ready = sample_events().into_iter().next().expect("Ready is first");
    assert!(matches!(ready, BridgeToHost::Ready { .. }));
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&ready, &mut out).expect("encodes");

    let mut stream = std::vec![b'E'; 1500];
    if delimited {
        stream.push(0x00);
    }
    stream.extend_from_slice(&out[..n]);

    let mut acc = FrameAccumulator::<MAX_FRAME>::new();
    let mut got = std::vec::Vec::new();
    for byte in stream {
        if let Some(frame) = acc.push(byte)
            && let Ok(msg) = decode_bridge(frame)
        {
            got.push(msg);
        }
    }
    got
}

#[test]
fn frame_accumulator_loses_first_frame_when_overlong_banner_is_undelimited() {
    // The banner overflows the buffer, and the overflow ends at the frame's own
    // terminator, so the frame goes with it.
    assert!(after_banner(false).is_empty());
}

#[test]
fn frame_accumulator_decodes_first_frame_when_overlong_banner_is_delimited() {
    // A lone `0x00` is an empty frame, skipped, and it ends the overflowed run.
    assert!(matches!(after_banner(true)[..], [BridgeToHost::Ready { .. }]));
}

#[test]
fn link_decoder_rejects_payload_when_frame_is_truncated() {
    let mut empty: [u8; 0] = [];
    assert!(decode_host(&mut empty).is_err());
    let mut tiny = [1u8, 2];
    assert!(decode_host(&mut tiny).is_err());
}

#[test]
fn link_round_trips_to_node_when_body_is_full() {
    let body = ToNodeBody::from_slice(&[0xA5; MAX_NODE_DOWN]).expect("fits");
    let cmd = HostToBridge::ToNode {
        slot: Slot::new(0, 5).expect("A6"),
        id: 7,
        kind: DownType::UpdateChunk.as_u8(),
        body,
    };
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    // Through the accumulator the bridge uses, so a frame that outgrew it would be
    // dropped here rather than on the bench.
    let mut acc = FrameAccumulator::<MAX_HOST_FRAME>::new();
    let mut decoded = None;
    for &byte in &out[..n] {
        if let Some(frame) = acc.push(byte) {
            decoded = Some(decode_host(frame).expect("decodes"));
        }
    }
    assert_eq!(decoded, Some(cmd));
}

#[test]
fn link_round_trips_from_node_when_body_is_full_and_has_no_zeros() {
    // COBS grows a frame by one byte per 254 without a zero, so a full node body with
    // none is the longest bridge-to-host frame there is.
    let body = FromNodeBody::from_slice(&[0xFF; MAX_NODE_PAYLOAD]).expect("fits");
    let event = BridgeToHost::FromNode {
        slot: Slot::new(1, 6).expect("B7"),
        rx_us: u32::MAX,
        kind: 0xFF,
        body,
    };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&event, &mut out).expect("encodes");
    // Through the accumulator the host uses, so a frame that outgrew it would be
    // dropped here rather than on the bench.
    let mut acc = FrameAccumulator::<MAX_FRAME>::new();
    let mut decoded = None;
    for &byte in &out[..n] {
        if let Some(frame) = acc.push(byte) {
            decoded = Some(decode_bridge(frame).expect("decodes"));
        }
    }
    assert_eq!(decoded, Some(event));
}

#[test]
fn link_refuses_to_node_body_when_longer_than_max_node_down() {
    assert!(ToNodeBody::from_slice(&[0; MAX_NODE_DOWN + 1]).is_err());
}

#[test]
fn link_refuses_slot_when_byte_names_none() {
    // Postcard: `FromNode`'s index, then the slot byte. A slot past the last fails the decode.
    let event = BridgeToHost::FromNode {
        slot: Slot::new(1, 6).expect("B7"),
        rx_us: 0,
        kind: 1,
        body: FromNodeBody::new(),
    };
    let mut body = [0u8; 64];
    let used = postcard::to_slice(&event, &mut body).expect("fits");
    assert_eq!(&used[..2], &[6, 13]);
    let mut bad = used.to_vec();
    bad[1] = 14;
    assert!(postcard::from_bytes::<BridgeToHost>(&bad).is_err());
}

#[test]
fn link_codec_pins_variant_indices_when_encoded() {
    // Postcard writes a variant as its index, so these are the wire.
    let mut buf = [0u8; MAX_HOST_FRAME];
    let commands = sample_commands();
    assert_eq!(commands.len(), 25, "one of each");
    for (want, cmd) in (0u8..).zip(&commands) {
        assert_eq!(postcard::to_slice(cmd, &mut buf).expect("encodes")[0], want, "{cmd:?}");
    }
    let events = [
        (
            6,
            BridgeToHost::FromNode {
                slot: Slot::new(0, 0).expect("A1"),
                rx_us: 0,
                kind: 1,
                body: FromNodeBody::new(),
            },
        ),
        (7, BridgeToHost::Delivered { id: 1 }),
        (8, BridgeToHost::Undelivered { id: 1, reason: Undelivered::NoNode }),
        (
            9,
            BridgeToHost::PowerCycled {
                slot: Slot::new(0, 0).expect("A1"),
                outcome: PowerOutcome::Done,
            },
        ),
        (10, BridgeToHost::CacheImage(UpdateStatusBytes::new())),
        (11, BridgeToHost::Fleet(full_report())),
        (12, BridgeToHost::SdFormatted { outcome: SdFormatOutcome::Done }),
        (13, BridgeToHost::SdFiles { files: Vec::new(), end: None }),
        (14, BridgeToHost::SdData { file: 1, offset: 0, bytes: SdDataBytes::new() }),
        (15, BridgeToHost::SdRead { file: 1, offset: 0, outcome: SdFileOutcome::Done }),
        (16, BridgeToHost::SdDeleted { file: 1, outcome: SdFileOutcome::Done }),
        (17, BridgeToHost::NodesRestarted { outcome: PowerOutcome::Done }),
        (18, BridgeToHost::BenchRecord { run: 0, seq: 0, end: false, pad: BenchPad::new() }),
    ];
    for (want, event) in &events {
        assert_eq!(postcard::to_slice(event, &mut buf).expect("encodes")[0], *want, "{event:?}");
    }
    let undelivered = BridgeToHost::Undelivered { id: 1, reason: Undelivered::Timeout };
    assert_eq!(postcard::to_slice(&undelivered, &mut buf).expect("encodes"), [8, 1, 2]);
    let no_image = BridgeToHost::Undelivered { id: 1, reason: Undelivered::NoImage };
    assert_eq!(postcard::to_slice(&no_image, &mut buf).expect("encodes"), [8, 1, 3]);
}

#[test]
fn link_encodes_bench_record_at_its_stated_length_whatever_the_sequence_number() {
    for seq in [0, 127, 128, u32::MAX] {
        let pad = BenchPad::from_slice(&[0x55; BENCH_PAD]).expect("fits");
        let event = BridgeToHost::BenchRecord { run: 255, seq, end: false, pad };
        let mut buf = [0u8; MAX_FRAME];
        assert_eq!(postcard::to_slice(&event, &mut buf).expect("encodes").len(), BENCH_RECORD_LEN);
        let mut out = [0u8; MAX_FRAME];
        let n = encode_frame(&event, &mut out).expect("encodes");
        assert_eq!(decode_bridge(&mut out[..n - 1]).expect("decodes"), event);
    }
}

#[test]
fn link_round_trips_gps_when_frame_is_full() {
    let event =
        BridgeToHost::Gps { bytes: GpsBytes::from_slice(&[0xFF; GPS_FRAME]).expect("fits") };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&event, &mut out).expect("encodes");
    let decoded = decode_bridge(&mut out[..n - 1]).expect("decodes");
    assert_eq!(decoded, event);
}

#[test]
fn link_round_trips_gps_write_when_bytes_are_full() {
    let cmd = HostToBridge::GpsWrite {
        bytes: GpsWriteBytes::from_slice(&[0xFF; GPS_WRITE_MAX]).expect("fits"),
    };
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    let decoded = decode_host(&mut out[..n - 1]).expect("decodes");
    assert_eq!(decoded, cmd);
}

#[test]
fn link_round_trips_status_when_rx_oversize_is_set() {
    let status = BridgeToHost::Status {
        rx_count: 10,
        dropped_tx: 0,
        uptime_ms: 5_000,
        rx_oversize: 0xDEAD_BEEF,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool: ChannelPool::Eu,
        planner: EVEN,
        scan: ScanMode::Stopped,
        ble: None,
        present: 0,
        sd: None,
        bluetooth: usb_bluetooth(),
        health: BridgeHealth::default(),
    };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&status, &mut out).expect("encodes");
    let decoded = decode_bridge(&mut out[..n - 1]).expect("decodes");
    assert_eq!(decoded, status);
}

fn round_trip(event: &BridgeToHost) -> BridgeToHost {
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(event, &mut out).expect("encodes");
    decode_bridge(&mut out[..n - 1]).expect("decodes")
}

#[test]
fn queue_id_lists_every_variant_when_all_read() {
    // The match is exhaustive, so a new variant fails to compile here until `ALL` lists it.
    for (index, id) in QueueId::ALL.into_iter().enumerate() {
        let declared = match id {
            QueueId::RadioUp => 0,
            QueueId::RadioDown => 1,
            QueueId::HostPriority => 2,
            QueueId::HostBulk => 3,
            QueueId::NodeDown => 4,
        };
        assert_eq!(index, declared, "{id:?}");
    }
}

#[test]
fn queue_id_places_queue_on_p4_when_it_runs_there() {
    let on_p4: std::vec::Vec<_> = QueueId::ALL.into_iter().filter(|id| id.on_p4()).collect();
    assert_eq!(
        on_p4,
        [QueueId::RadioDown, QueueId::HostPriority, QueueId::HostBulk, QueueId::NodeDown]
    );
}

#[test]
fn queue_id_round_trips_name_when_every_id_named() {
    for id in QueueId::ALL {
        assert_eq!(QueueId::from_name(id.name()), Some(id), "{id:?}");
    }
    assert_eq!(QueueId::from_name("host"), None);
}

#[test]
fn link_round_trips_status_with_queues_and_radio_link() {
    let mut queues = QueueStats::new();
    for (i, queue) in (1u32..).zip(QueueId::ALL.into_iter().cycle().take(8)) {
        queues
            .push(QueueStat {
                queue,
                capacity: 262_144 * i,
                high_water: 0xFFFF_0000 + i,
                dropped: u32::MAX - i,
            })
            .expect("eight fit");
    }
    let status = BridgeToHost::Status {
        rx_count: 10,
        dropped_tx: 0,
        uptime_ms: 5_000,
        rx_oversize: 0,
        queues,
        radio_link: RadioLinkStats {
            packets: u32::MAX,
            crc_fail: 1,
            bad_magic: 2,
            seq_gap: 3,
            uart_errors: 4,
            radio_crc_fail: 5,
            radio_bad_magic: 6,
            radio_seq_gap: 7,
            radio_uart_errors: 8,
        },
        host_uart_errors: 9,
        fan: Some(FanStats { duty: FanDuty::FULL, rpm: None }),
        supply: None,
        pool: ChannelPool::All,
        planner: EVEN,
        scan: ScanMode::Stopped,
        ble: None,
        present: u32::MAX,
        sd: None,
        bluetooth: usb_bluetooth(),
        health: BridgeHealth::default(),
    };
    assert_eq!(round_trip(&status), status);
}

#[test]
fn link_round_trips_status_supply_when_out_back_or_unknown() {
    let out_now = SupplyStats { lost: 1, lost_at_ms: Some(7_000), back_at_ms: None, out: true };
    let back =
        SupplyStats { lost: 3, lost_at_ms: Some(90_000), back_at_ms: Some(92_100), out: false };
    let never = SupplyStats { lost: 0, lost_at_ms: None, back_at_ms: None, out: false };
    for value in [None, Some(out_now), Some(back), Some(never)] {
        let mut status = largest_status();
        if let BridgeToHost::Status { supply, .. } = &mut status {
            *supply = value;
        }
        assert_eq!(round_trip(&status), status, "{value:?}");
    }
}

#[test]
fn link_fits_status_in_one_frame_when_every_field_is_largest() {
    let status = largest_status();
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&status, &mut out).expect("fits one frame");
    assert!(n <= MAX_FRAME);
    assert_eq!(round_trip(&status), status);
}

#[test]
fn link_round_trips_ready_with_radio() {
    let ready = BridgeToHost::Ready(sample_ready(
        ReadyCore {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC3],
            image: [0xA5; 32],
            version: BRIDGE_VERSION,
            trial: Trial::OnTrial,
            uptime_ms: 2,
        },
        ReadyRest {
            fw_version: String::try_from("0.1.0").expect("short"),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::RadioLink,
            node_board: NodeBoard::Carrier10,
            radio: Some(RadioInfo {
                mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC4],
                fw_version: String::try_from("0.1.1").expect("short"),
                reset_cause: ResetCause::Watchdog,
                last_phase: LoopPhase::Command,
                uptime_ms: u32::MAX,
            }),
        },
    ));
    assert_eq!(round_trip(&ready), ready);
}

#[test]
fn link_codec_pins_update_bytes_when_host_sends_an_op() {
    // Postcard's variant index, then the op as a byte string: its length, then the
    // `radio_link::update` layout.
    let cmd = HostToBridge::Update(encoded_op(&Op::Commit { session: 0x42 }));
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [4, 2, 3, 0x42]);
}

#[test]
fn link_codec_pins_update_bytes_when_bridge_sends_a_status() {
    let status =
        UpdateStatus { session: 0x42, state: UpdateState::Verified, next_offset: 0x0001_2000 };
    let event = BridgeToHost::Update(encoded_status(status));
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&event, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [5, 7, 5, 0x42, 2, 0x00, 0x20, 0x01, 0x00]);
}

#[test]
fn link_codec_pins_power_cycle_bytes_when_host_asks() {
    // Postcard's variant index, then the slot's byte: B3 is 9.
    let cmd = HostToBridge::PowerCycle { slot: Slot::new(1, 2).expect("B3") };
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [6, 9]);
}

#[test]
fn link_codec_pins_restart_nodes_bytes_when_host_asks() {
    // Postcard's variant index alone.
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&HostToBridge::RestartNodes, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [23]);
}

#[test]
fn link_codec_pins_nodes_restarted_bytes_when_bridge_answers() {
    let mut out = [0u8; MAX_FRAME];
    for (outcome, code) in
        [(PowerOutcome::Done, 0), (PowerOutcome::NoCarrier, 1), (PowerOutcome::Failed, 3)]
    {
        let event = BridgeToHost::NodesRestarted { outcome };
        let n = encode_frame(&event, &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]), [17, code], "{outcome:?}");
    }
}

#[test]
fn link_codec_pins_set_fan_bytes_when_host_sets_a_duty() {
    // Postcard's variant index, then the duty's byte.
    let cmd = HostToBridge::SetFan { duty: FanDuty::new(40).expect("in range") };
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [9, 40]);
}

#[test]
fn link_refuses_set_fan_when_duty_is_over_100() {
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&HostToBridge::SetFan { duty: FanDuty::FULL }, &mut out)
        .expect("encodes");
    let mut body = frame_body(&out[..n]);
    assert_eq!(body, [9, 100]);
    body[1] = 101;
    assert!(postcard::from_bytes::<HostToBridge>(&body).is_err());
}

#[test]
fn link_codec_pins_fan_supply_pool_planner_scan_ble_and_present_bytes_at_end_of_status_when_bridge_reports_them()
 {
    // `fan`: `None` is one tag byte; `Some` is the tag, the duty, then `rpm`'s tag and varint.
    // `supply`: the same tag, then `lost` as a varint, each time's tag and varint, and `out`.
    // `pool` and `scan`: postcard's variant indices. `planner`: its planner's variant index, then
    // the sparse node byte. `ble`: an option's tag, then the slot's byte. `present`: a varint,
    // last.
    let mut out = [0u8; MAX_FRAME];
    let mut status = BridgeToHost::Status {
        rx_count: 0,
        dropped_tx: 0,
        uptime_ms: 0,
        rx_oversize: 0,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool: ChannelPool::All,
        planner: EVEN,
        scan: ScanMode::Stopped,
        ble: None,
        present: 0,
        sd: None,
        bluetooth: usb_bluetooth(),
        health: BridgeHealth::default(),
    };
    let n = encode_frame(&status, &mut out).expect("encodes");
    // `sd` and `bluetooth` follow `present`, each pinned in its own test.
    let none = without_sd_and_bluetooth(frame_body(&out[..n]));
    assert_eq!(none[none.len() - 8..], [0, 0, 2, 0, 0, 0, 0, 0]);
    if let BridgeToHost::Status { fan, supply, pool, planner, scan, ble, present, .. } = &mut status
    {
        *fan = Some(FanStats { duty: FanDuty::new(40).expect("in range"), rpm: Some(300) });
        *supply = Some(SupplyStats { lost: 2, lost_at_ms: Some(300), back_at_ms: None, out: true });
        *pool = ChannelPool::Us;
        *planner = weighted(3);
        *scan = ScanMode::WifiBluetooth;
        *ble = Slot::new(1, 2);
        // A1, A3 and B3: bits 0, 2 and 9, 0x205.
        *present = 1 << 0 | 1 << 2 | 1 << 9;
    }
    let n = encode_frame(&status, &mut out).expect("encodes");
    let some = without_sd_and_bluetooth(frame_body(&out[..n]));
    assert_eq!(some[..none.len() - 8], none[..none.len() - 8]);
    assert_eq!(
        some[none.len() - 8..],
        [1, 40, 1, 0xAC, 0x02, 1, 2, 1, 0xAC, 0x02, 0, 1, 0, 1, 3, 2, 1, 9, 0x85, 0x04]
    );
    assert_eq!(round_trip(&status), status);
}

#[test]
fn link_codec_pins_bluetooth_bytes_at_end_of_status_when_bridge_reports_a_central() {
    // `owner` and `window`: postcard's variant indices, `Open` then its seconds as a varint.
    // `central`: an option's tag, then its fields. `counters`: their fields in order.
    let mut out = [0u8; MAX_FRAME];
    let mut status = BridgeToHost::Status {
        rx_count: 0,
        dropped_tx: 0,
        uptime_ms: 0,
        rx_oversize: 0,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool: ChannelPool::All,
        planner: EVEN,
        scan: ScanMode::Stopped,
        ble: None,
        present: 0,
        sd: None,
        bluetooth: usb_bluetooth(),
        health: BridgeHealth::default(),
    };
    let n = encode_frame(&status, &mut out).expect("encodes");
    let head = without_bluetooth(frame_body(&out[..n]));
    let bluetooth = BluetoothStatus {
        owner: HostOwner::Bluetooth,
        bonds: 3,
        window: PairWindow::Open { secs: 300 },
        central: Some(Central {
            encrypted: true,
            bonded: false,
            mtu: 247,
            phy: 2,
            interval_us: 7_500,
        }),
        counters: BleCounters {
            pairings: 1,
            failed_pairings: 2,
            unbonded_kicks: 3,
            last_disconnect: 0x13,
            resynced_bytes: 300,
            dropped_writes: 4,
            phy: 2,
            interval_us: 7_500,
        },
        wardrive_esp: true,
    };
    if let BridgeToHost::Status { bluetooth: field, .. } = &mut status {
        *field = bluetooth;
    }
    let n = encode_frame(&status, &mut out).expect("encodes");
    let body = frame_body(&out[..n]);
    assert_eq!(body[..head.len()], head[..]);
    #[rustfmt::skip]
    let expected = [
        2,                      // HostOwner::Bluetooth
        3,                      // bonds
        1, 0xAC, 0x02,          // PairWindow::Open, secs 300
        1, 1, 0,                // central: Some, encrypted, bonded
        0xF7, 0x01,             // mtu 247
        2,                      // phy
        0xCC, 0x3A,             // interval_us 7500
        1, 2, 3, 0x13,          // pairings, failed_pairings, unbonded_kicks, last_disconnect
        0xAC, 0x02,             // resynced_bytes 300
        4, 2,                   // dropped_writes, phy
        0xCC, 0x3A,             // interval_us 7500
        1,                      // wardrive_esp
    ];
    assert_eq!(without_health(body[head.len()..].to_vec()), expected);
    assert_eq!(round_trip(&status), status);

    // The other owners and windows: their variant indices alone.
    if let BridgeToHost::Status { bluetooth, .. } = &mut status {
        *bluetooth = BluetoothStatus {
            owner: HostOwner::None,
            window: PairWindow::UntilBonded,
            central: None,
            ..usb_bluetooth()
        };
    }
    let n = encode_frame(&status, &mut out).expect("encodes");
    let body = frame_body(&out[..n]);
    assert_eq!(body[head.len()..head.len() + 4], [0, 0, 2, 0]);
    assert_eq!(round_trip(&status), status);
}

#[test]
fn link_codec_pins_health_bytes_at_end_of_status_when_bridge_reports_both_chips() {
    // `p4_die_temp`: its code byte. `radio`: an option's tag, then the C6's two code bytes and
    // three varints.
    let mut out = [0u8; MAX_FRAME];
    let mut status = BridgeToHost::Status {
        rx_count: 0,
        dropped_tx: 0,
        uptime_ms: 0,
        rx_oversize: 0,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool: ChannelPool::All,
        planner: EVEN,
        scan: ScanMode::Stopped,
        ble: None,
        present: 0,
        sd: None,
        bluetooth: usb_bluetooth(),
        health: BridgeHealth::default(),
    };
    let n = encode_frame(&status, &mut out).expect("encodes");
    let head = without_health(frame_body(&out[..n]));
    if let BridgeToHost::Status { health, .. } = &mut status {
        *health = BridgeHealth {
            p4_die_temp: DieTemp::from_c(45),
            radio: Some(RadioHealth {
                die_temp: DieTemp::from_c(42),
                vdd: Vdd::from_mv(3_300),
                heap_used: 40_000,
                heap_free: 300,
                heap_high_water: 5,
            }),
        };
    }
    let n = encode_frame(&status, &mut out).expect("encodes");
    let body = frame_body(&out[..n]);
    assert_eq!(body[..head.len()], head[..]);
    #[rustfmt::skip]
    let expected = [
        85,               // p4_die_temp: 45 °C, offset by 40
        1,                // radio: Some
        82,               // die_temp: 42 °C
        67,               // vdd: 3.300 V
        0xC0, 0xB8, 0x02, // heap_used 40000, varint
        0xAC, 0x02,       // heap_free 300, varint
        5,                // heap_high_water
    ];
    assert_eq!(body[head.len()..], expected);
    assert_eq!(round_trip(&status), status);
}

#[test]
fn link_codec_pins_sd_bytes_ahead_of_bluetooth_in_status_when_bridge_reports_a_card() {
    // `sd`: an option's tag, then `state`'s variant index, `card_mb` as a varint, `free_mb`'s tag
    // and varint, then `log`: `on`'s byte, `state`'s variant index, `file`'s tag and varint, and
    // `written`, `dropped`, `errors` and `busy_max_us` as varints.
    let mut out = [0u8; MAX_FRAME];
    let mut status = BridgeToHost::Status {
        rx_count: 0,
        dropped_tx: 0,
        uptime_ms: 0,
        rx_oversize: 0,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool: ChannelPool::All,
        planner: EVEN,
        scan: ScanMode::Stopped,
        ble: None,
        present: 0,
        sd: None,
        bluetooth: usb_bluetooth(),
        health: BridgeHealth::default(),
    };
    let n = encode_frame(&status, &mut out).expect("encodes");
    let head = without_sd_and_bluetooth(frame_body(&out[..n]));
    for (sd, expected) in [
        (SdStatus::card(SdState::NoCard, 0, None), &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][..]),
        (
            SdStatus::card(SdState::NoFat32, 300, None),
            &[1, 1, 0xAC, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ),
        (
            SdStatus::card(SdState::Ready, 300, Some(5)),
            &[1, 2, 0xAC, 0x02, 1, 5, 0, 0, 0, 0, 0, 0, 0, 0],
        ),
        (SdStatus::card(SdState::Formatting, 1, None), &[1, 3, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        (SdStatus::card(SdState::Failed, 1, None), &[1, 4, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        (
            SdStatus {
                log: SdLog { on: true, state: SdLogState::Waiting, ..SdLog::OFF },
                ..SdStatus::card(SdState::NoCard, 0, None)
            },
            &[1, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0],
        ),
        (
            SdStatus { speed: SdSpeed::Mhz20, ..SdStatus::card(SdState::NoCard, 0, None) },
            &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        ),
        (
            SdStatus {
                log: SdLog {
                    on: true,
                    state: SdLogState::Writing,
                    file: Some(7),
                    written: 1_200_000,
                    dropped: 3,
                    errors: 1,
                    busy_max_us: 150,
                },
                ..SdStatus::card(SdState::Ready, 300, Some(5))
            },
            &[1, 2, 0xAC, 0x02, 1, 5, 1, 2, 1, 7, 0x80, 0x9F, 0x49, 3, 1, 0x96, 0x01, 0],
        ),
    ] {
        if let BridgeToHost::Status { sd: field, .. } = &mut status {
            *field = Some(sd);
        }
        let n = encode_frame(&status, &mut out).expect("encodes");
        let body = without_bluetooth(frame_body(&out[..n]));
        assert_eq!(body[..head.len()], head[..], "{sd:?}");
        assert_eq!(body[head.len()..], *expected, "{sd:?}");
        assert_eq!(round_trip(&status), status);
    }
}

#[test]
fn link_codec_pins_format_sd_bytes_when_host_asks() {
    // Postcard's variant index, and nothing else.
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&HostToBridge::FormatSd, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [16]);
}

#[test]
fn link_round_trips_set_sd_log_when_encoded() {
    // Postcard's variant index, then `on`'s byte.
    let mut out = [0u8; MAX_HOST_FRAME];
    for (on, byte) in [(false, 0), (true, 1)] {
        let cmd = HostToBridge::SetSdLog { on };
        let n = encode_host_frame(&cmd, &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]), [17, byte]);
        let decoded = decode_host(&mut out[..n - 1]).expect("decodes");
        assert_eq!(decoded, cmd);
    }
}

#[test]
fn link_round_trips_set_sd_speed_when_encoded() {
    // Postcard's variant index, last of the commands, then the speed's.
    let mut out = [0u8; MAX_HOST_FRAME];
    for (speed, byte) in [(SdSpeed::Mhz8, 0), (SdSpeed::Mhz20, 1)] {
        let cmd = HostToBridge::SetSdSpeed { speed };
        let n = encode_host_frame(&cmd, &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]), [19, byte]);
        let decoded = decode_host(&mut out[..n - 1]).expect("decodes");
        assert_eq!(decoded, cmd);
    }
}

#[test]
fn link_refuses_set_sd_speed_when_speed_is_unknown() {
    assert!(postcard::from_bytes::<HostToBridge>(&[19, 2]).is_err());
}

#[test]
fn link_round_trips_status_when_sd_log_is_full() {
    let mut status = largest_status();
    let BridgeToHost::Status { sd: Some(sd), .. } = &mut status else {
        panic!("the largest status reports a card")
    };
    sd.log = SdLog {
        on: true,
        state: SdLogState::Failed,
        file: Some(u32::MAX),
        written: u64::MAX,
        dropped: u32::MAX,
        errors: u32::MAX,
        busy_max_us: u32::MAX,
    };
    assert_eq!(round_trip(&status), status);
    for state in [
        SdLogState::Off,
        SdLogState::Waiting,
        SdLogState::Writing,
        SdLogState::Full,
        SdLogState::Refused,
        SdLogState::Failed,
    ] {
        sd_log_state(&mut status, state);
        assert_eq!(round_trip(&status), status, "{state:?}");
    }
}

/// `status` with its SD log in `state`.
fn sd_log_state(status: &mut BridgeToHost, state: SdLogState) {
    if let BridgeToHost::Status { sd: Some(sd), .. } = status {
        sd.log.state = state;
    }
}

#[test]
fn link_codec_pins_sd_formatted_bytes_when_bridge_answers() {
    // Postcard's variant index, last of the events, then the outcome's.
    let mut out = [0u8; MAX_FRAME];
    for (outcome, code) in [
        (SdFormatOutcome::Done, 0),
        (SdFormatOutcome::NoCard, 1),
        (SdFormatOutcome::Busy, 2),
        (SdFormatOutcome::Failed, 3),
    ] {
        let event = BridgeToHost::SdFormatted { outcome };
        let n = encode_frame(&event, &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]), [12, code], "{outcome:?}");
    }
}

#[test]
fn link_round_trips_sd_data_within_max_frame_when_bytes_are_full() {
    // Every byte 0xFF and the largest numbers: the longest a data frame gets.
    let event = BridgeToHost::SdData {
        file: u32::MAX,
        offset: u32::MAX,
        bytes: SdDataBytes::from_slice(&[0xFF; SD_DATA_MAX]).expect("fits"),
    };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&event, &mut out).expect("fits one frame");
    assert_eq!(decode_bridge(&mut out[..n - 1]).expect("decodes"), event);
}

#[test]
fn link_round_trips_sd_files_within_max_frame_when_page_is_full() {
    let files: Vec<SdFile, SD_FILES_MAX> =
        (0..SD_FILES_MAX).map(|_| SdFile { number: u32::MAX, size: u32::MAX }).collect();
    let event = BridgeToHost::SdFiles { files, end: Some(SdFileOutcome::Failed) };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&event, &mut out).expect("fits one frame");
    assert_eq!(decode_bridge(&mut out[..n - 1]).expect("decodes"), event);
}

#[test]
fn link_codec_pins_set_pool_bytes_when_host_sets_a_pool() {
    // Postcard's variant index, then the pool's.
    let mut out = [0u8; MAX_HOST_FRAME];
    for (pool, byte) in [(ChannelPool::Us, 0), (ChannelPool::Eu, 1), (ChannelPool::All, 2)] {
        let n = encode_host_frame(&HostToBridge::SetPool { pool }, &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]), [10, byte], "{pool}");
    }
}

#[test]
fn link_codec_pins_set_planner_bytes_when_host_sets_a_planner() {
    // Postcard's variant index, then the planner's, then the sparse node byte.
    let mut out = [0u8; MAX_HOST_FRAME];
    for (planner, bytes) in [(EVEN, [18, 0, 0]), (weighted(2), [18, 1, 2])] {
        let cmd = HostToBridge::SetPlanner { planner };
        let n = encode_host_frame(&cmd, &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]), bytes, "{planner:?}");
        let decoded = decode_host(&mut out[..n - 1]).expect("decodes");
        assert_eq!(decoded, cmd);
    }
}

#[test]
fn link_refuses_set_planner_when_sparse_nodes_is_over_max() {
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&HostToBridge::SetPlanner { planner: weighted(4) }, &mut out)
        .expect("encodes");
    let mut body = frame_body(&out[..n]);
    assert_eq!(body, [18, 1, 4]);
    body[2] = 5;
    assert!(postcard::from_bytes::<HostToBridge>(&body).is_err());
}

#[test]
fn link_refuses_status_when_sparse_nodes_is_over_max() {
    // Two `Status` bodies that differ only in the sparse node count differ only in its byte.
    let mut out = [0u8; MAX_FRAME];
    let mut bodies = [3, 4].map(|n| {
        let mut status = largest_status();
        if let BridgeToHost::Status { planner, .. } = &mut status {
            *planner = weighted(n);
        }
        let len = encode_frame(&status, &mut out).expect("encodes");
        frame_body(&out[..len])
    });
    let [three, four] = &mut bodies;
    let at: std::vec::Vec<usize> = (0..four.len()).filter(|&i| three[i] != four[i]).collect();
    assert_eq!(at.len(), 1, "one byte differs");
    assert_eq!(four[at[0]], 4);
    assert!(postcard::from_bytes::<BridgeToHost>(four).is_ok());
    four[at[0]] = 5;
    assert!(postcard::from_bytes::<BridgeToHost>(four).is_err());
}

#[test]
fn link_codec_pins_scan_bytes_when_host_starts_or_stops() {
    // Postcard's variant index, then `bluetooth`'s byte.
    let mut out = [0u8; MAX_HOST_FRAME];
    for (bluetooth, byte) in [(false, 0), (true, 1)] {
        let cmd = HostToBridge::StartScan { bluetooth };
        let n = encode_host_frame(&cmd, &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]), [11, byte]);
    }
    let n = encode_host_frame(&HostToBridge::StopScan, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [12]);
}

#[test]
fn link_round_trips_set_wardrive_esp_when_encoded() {
    // Postcard's variant index, then `on`'s byte.
    let mut out = [0u8; MAX_HOST_FRAME];
    for (on, byte) in [(false, 0), (true, 1)] {
        let cmd = HostToBridge::SetWardriveEsp { on };
        let n = encode_host_frame(&cmd, &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]), [15, byte]);
        let decoded = decode_host(&mut out[..n - 1]).expect("decodes");
        assert_eq!(decoded, cmd);
    }
}

#[test]
fn link_codec_pins_fleet_bytes_when_bridge_reports_a_share() {
    // Postcard's variant index; `mode`'s and `pool`'s; the share count; each share's slot byte,
    // epoch, flag and channel bits as a varint; then `unreachable`'s bits.
    let mut shares = heapless::Vec::new();
    let channels = wartui_proto::plan::ChannelSet::from_bits(0b101);
    shares
        .push(Share { slot: Slot::new(1, 2).expect("B3"), epoch: 7, ble: false, channels })
        .unwrap();
    let report = Report {
        mode: ScanMode::Wifi,
        pool: ChannelPool::Eu,
        shares,
        unreachable: wartui_proto::plan::ChannelSet::empty(),
    };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&BridgeToHost::Fleet(report.clone()), &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [11, 1, 1, 1, 9, 7, 0, 5, 0]);
    assert_eq!(round_trip(&BridgeToHost::Fleet(report.clone())), BridgeToHost::Fleet(report));
}

#[test]
fn link_round_trips_fleet_within_max_frame_when_every_slot_holds_a_share() {
    let event = BridgeToHost::Fleet(full_report());
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&event, &mut out).expect("a full report fits MAX_FRAME");
    assert!(n <= MAX_FRAME);
    assert_eq!(round_trip(&event), event);
}

#[test]
fn link_codec_pins_power_cycled_bytes_when_bridge_answers() {
    let mut out = [0u8; MAX_FRAME];
    for (outcome, code) in [
        (PowerOutcome::Done, 0),
        (PowerOutcome::NoCarrier, 1),
        (PowerOutcome::NotDriven, 2),
        (PowerOutcome::Failed, 3),
    ] {
        let event = BridgeToHost::PowerCycled { slot: Slot::new(0, 6).expect("A7"), outcome };
        let n = encode_frame(&event, &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]), [9, 6, code], "{outcome:?}");
    }
}

/// The first sample `Ready`, with its rest's `node_board` replaced.
fn ready_on(board: NodeBoard) -> BridgeToHost {
    let mut ready = sample_events().into_iter().next().expect("Ready is first");
    if let BridgeToHost::Ready(Ready { rest: Some(rest), .. }) = &mut ready {
        rest.node_board = board;
    }
    ready
}

#[test]
fn link_codec_pins_node_board_ahead_of_radio_when_ready_is_encoded() {
    // The sample has no radio, so the rest's `node_board` byte is followed only by its `None`
    // tag.
    let mut out = [0u8; MAX_FRAME];
    for (board, code) in [
        (NodeBoard::NoCarrier, 0),
        (NodeBoard::Carrier6, 1),
        (NodeBoard::Carrier10, 2),
        (NodeBoard::Carrier14, 3),
    ] {
        let n = encode_frame(&ready_on(board), &mut out).expect("encodes");
        assert_eq!(frame_body(&out[..n]).last_chunk(), Some(&[code, 0]), "{board:?}");
    }
}

#[test]
fn link_leaves_rest_unread_when_node_board_byte_names_none() {
    let ready = sample_events().into_iter().next().expect("Ready is first");
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&ready, &mut out).expect("encodes");
    let mut message = frame_body(&out[..n]);
    // `node_board`, ahead of the radio's `None` tag.
    let at = message.len() - 2;
    message[at] = 4;
    let BridgeToHost::Ready(expected) = ready else { unreachable!() };
    let read = decode_bridge(&mut framed(FRAME_VERSION, &message)).expect("the core reads");
    assert_eq!(read, BridgeToHost::Ready(Ready { core: expected.core, rest: None }));
}

#[test]
fn link_round_trips_update_when_op_is_a_full_chunk() {
    let data = [0xFF; UPDATE_CHUNK];
    let cmd =
        HostToBridge::Update(encoded_op(&Op::Chunk { session: 3, offset: 8192, data: &data }));
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    // Through the accumulator the P4 uses, so an op that outgrew it would be dropped here
    // rather than on the bench.
    let mut acc = FrameAccumulator::<MAX_HOST_FRAME>::new();
    let mut decoded = None;
    for &byte in &out[..n] {
        if let Some(frame) = acc.push(byte) {
            decoded = Some(decode_host(frame).expect("decodes"));
        }
    }
    assert_eq!(decoded, Some(cmd));
}

#[test]
fn link_round_trips_ready_when_image_is_present_or_absent() {
    for image in [[0; 32], [0x5A; 32]] {
        let ready = Ready {
            core: ReadyCore {
                mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC3],
                image,
                version: BRIDGE_VERSION,
                trial: Trial::Settled,
                uptime_ms: 3,
            },
            rest: Some(ReadyRest {
                fw_version: String::try_from("0.1.0").expect("short"),
                reset_cause: ResetCause::Software,
                last_phase: LoopPhase::Boot,
                node_board: NodeBoard::Carrier6,
                radio: None,
            }),
        };
        // Zeros name no image.
        assert_eq!(ready.core.image(), (image != [0; 32]).then_some(image));
        let ready = BridgeToHost::Ready(ready);
        assert_eq!(round_trip(&ready), ready);
    }
}

#[test]
fn link_tonodechunk_round_trips_through_postcard() {
    let cmd = sample_chunk_command();
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    let decoded = decode_host(&mut out[..n - 1]).expect("decodes");
    assert_eq!(decoded, cmd);
}

#[test]
fn link_codec_pins_tonodechunk_bytes_when_host_asks() {
    // Postcard's variant index, the slot's byte (B3 is 9), then varints: id 0xBEEF, the tag
    // 0x04030201, the session, offset 4096 and length 1024.
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&sample_chunk_command(), &mut out).expect("encodes");
    assert_eq!(
        frame_body(&out[..n]),
        [8, 9, 0xEF, 0xFD, 0x02, 0x81, 0x84, 0x8C, 0x20, 7, 0x80, 0x20, 0x80, 0x08]
    );
}

#[test]
fn link_cacheimage_round_trips() {
    let data = [0xA5; UPDATE_CHUNK];
    let cmd =
        HostToBridge::CacheImage(encoded_op(&Op::Chunk { session: 3, offset: 8192, data: &data }));
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    // Through the accumulator the P4 uses, so a full chunk that outgrew it fails here.
    let mut acc = FrameAccumulator::<MAX_HOST_FRAME>::new();
    let mut decoded = None;
    for &byte in &out[..n] {
        if let Some(frame) = acc.push(byte) {
            decoded = Some(decode_host(frame).expect("decodes"));
        }
    }
    assert_eq!(decoded, Some(cmd));

    let status = UpdateStatus { session: 3, state: UpdateState::Receiving, next_offset: 9216 };
    let event = BridgeToHost::CacheImage(encoded_status(status));
    assert_eq!(round_trip(&event), event);
}

#[test]
fn link_codec_pins_cacheimage_bytes_when_host_sends_an_op() {
    let cmd = HostToBridge::CacheImage(encoded_op(&Op::Commit { session: 0x42 }));
    let mut out = [0u8; MAX_HOST_FRAME];
    let n = encode_host_frame(&cmd, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [7, 2, 3, 0x42]);
}

#[test]
fn link_codec_pins_cacheimage_bytes_when_bridge_sends_a_status() {
    let status =
        UpdateStatus { session: 0x42, state: UpdateState::Verified, next_offset: 0x0001_2000 };
    let event = BridgeToHost::CacheImage(encoded_status(status));
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&event, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [10, 7, 5, 0x42, 2, 0x00, 0x20, 0x01, 0x00]);
}

#[test]
fn image_tag_reads_first_four_digest_bytes_little_endian() {
    let mut sha256 = [0xFF; 32];
    sha256[..4].copy_from_slice(&[1, 2, 3, 4]);
    assert_eq!(image_tag(&sha256), 0x0403_0201);
}

/// An image whose bytes all differ from their neighbors, so an offset off by one shows.
fn counting_image(len: usize) -> std::vec::Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

#[test]
fn cache_chunk_body_matches_update_chunk_encoding() {
    let image = counting_image(3000);
    // A full chunk, and the short one that ends the image.
    for (offset, len) in [(1024u32, 1024u16), (2048, 952)] {
        let mut ours = [0u8; UPDATE_CHUNK_MAX];
        let n = cache_chunk_body(&image, 9, offset, len, &mut ours).expect("in range");
        let start = offset as usize;
        let chunk = UpdateChunk { session: 9, offset, data: &image[start..start + len as usize] };
        let mut want = [0u8; UPDATE_CHUNK_MAX];
        let m = chunk.encode_into(&mut want).expect("encodes");
        assert_eq!(&ours[..n], &want[..m], "offset {offset}");
    }
}

#[test]
fn cache_chunk_body_refuses_range_past_image_end() {
    let image = counting_image(3000);
    let mut out = [0u8; UPDATE_CHUNK_MAX];
    assert_eq!(cache_chunk_body(&image, 1, 2048, 953, &mut out), None);
    assert_eq!(cache_chunk_body(&image, 1, 3000, 1, &mut out), None);
    assert_eq!(cache_chunk_body(&image, 1, u32::MAX, 1024, &mut out), None);
    assert_eq!(out, [0; UPDATE_CHUNK_MAX], "nothing written");
}

#[test]
fn cache_chunk_body_refuses_zero_and_oversize_len() {
    let image = counting_image(4096);
    let mut out = [0u8; UPDATE_CHUNK_MAX];
    assert_eq!(cache_chunk_body(&image, 1, 0, 0, &mut out), None);
    let oversize = u16::try_from(UPDATE_CHUNK + 1).expect("fits");
    assert_eq!(cache_chunk_body(&image, 1, 0, oversize, &mut out), None);
    assert_eq!(out, [0; UPDATE_CHUNK_MAX], "nothing written");
}

#[test]
fn usb_took_bridge_keeps_its_text_when_read_by_host_and_bridge() {
    // The P4 sends it and the host transport matches it, so a change strands whichever end was
    // not rebuilt.
    assert_eq!(wartui_proto::link::USB_TOOK_BRIDGE, "the USB host took the bridge");
}

#[test]
fn usb_took_bridge_fits_the_p4s_notice_buffer_when_encoded() {
    // `firmware/p4-bridge/src/ble.rs` encodes it into 64 bytes, one of them the leading `0x00`.
    let message = wartui_proto::link::LogStr::try_from(wartui_proto::link::USB_TOOK_BRIDGE)
        .expect("fits a LogStr");
    let mut buf = [0u8; 63];
    let len = encode_frame(&BridgeToHost::Error { message }, &mut buf).expect("fits");
    assert!(len <= 63, "{len}");
}

#[test]
fn split_lines_gives_one_line_when_text_fits() {
    let mut lines = std::vec::Vec::new();
    wartui_proto::link::split_lines("panicked: ", "cont.: ", "src/main.rs:9:5: oops", |line| {
        lines.push(line)
    });
    assert_eq!(lines, ["panicked: src/main.rs:9:5: oops"]);
}

#[test]
fn split_lines_continues_with_more_prefix_when_text_overflows() {
    let text = "é".repeat(100);
    let mut lines = std::vec::Vec::new();
    wartui_proto::link::split_lines("first: ", "more: ", &text, |line| lines.push(line));
    // No line passes a `LogStr`'s capacity, and the text comes back whole.
    let cap = wartui_proto::link::LogStr::new().capacity();
    assert!(lines.len() > 1);
    assert!(lines[0].starts_with("first: "));
    assert!(lines[1..].iter().all(|line| line.starts_with("more: ")));
    assert!(lines.iter().all(|line| line.len() <= cap));
    let rejoined: std::string::String = lines
        .iter()
        .enumerate()
        .map(|(i, line)| &line[if i == 0 { "first: ".len() } else { "more: ".len() }..])
        .collect();
    assert_eq!(rejoined, text);
}

#[test]
fn split_lines_gives_prefix_alone_when_text_empty() {
    let mut lines = std::vec::Vec::new();
    wartui_proto::link::split_lines("first: ", "more: ", "", |line| lines.push(line));
    assert_eq!(lines, ["first: "]);
}

/// `message`, the bytes after a frame's version byte, framed under `version` without the
/// terminator, as a decoder takes it.
fn framed(version: u8, message: &[u8]) -> std::vec::Vec<u8> {
    let mut body = std::vec![version];
    body.extend_from_slice(message);
    let crc = crc16(&body);
    body.extend_from_slice(&crc.to_le_bytes());
    let mut out = std::vec![0; body.len() + body.len() / 254 + 2];
    let len = cobs::encode(&body, &mut out);
    out.truncate(len);
    out
}

/// A `Ready`'s core for the pins below, every field distinct.
fn pinned_core() -> ReadyCore {
    ReadyCore {
        mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
        image: core::array::from_fn(|i| 0xA0 + i as u8),
        version: Version::new(3, 4, 5),
        trial: Trial::OnTrial,
        uptime_ms: 0x0403_0201,
    }
}

/// [`pinned_core`]'s message, spelled out field by field.
const PINNED_CORE: [u8; 48] = [
    0,  // code: Ready
    46, // core_len
    0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0, // mac
    0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, // image
    0xA8, 0xA9, 0xAA, 0xAB, 0xAC, 0xAD, 0xAE, 0xAF, //
    0xB0, 0xB1, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, //
    0xB8, 0xB9, 0xBA, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, //
    3, 4, 5, // version: major, minor, patch
    1, // trial: on trial
    0x01, 0x02, 0x03, 0x04, // uptime_ms
];

/// The rest the frozen-core tests carry.
fn pinned_rest() -> ReadyRest {
    ReadyRest {
        fw_version: String::try_from("9.9.9").expect("short"),
        reset_cause: ResetCause::Brownout,
        last_phase: LoopPhase::Pump,
        node_board: NodeBoard::Carrier14,
        radio: None,
    }
}

/// A `Ready` message: `core_len`, then `core` laid out under it with `extra` bytes appended,
/// then `rest`.
fn ready_message(core: &ReadyCore, extra: &[u8], rest: &[u8]) -> std::vec::Vec<u8> {
    let mut out = [0u8; MAX_FRAME];
    let ready = Ready { core: *core, rest: None };
    let n = encode_frame(&BridgeToHost::Ready(ready), &mut out).expect("encodes");
    let mut message = frame_body(&out[..n]);
    message[1] += u8::try_from(extra.len()).expect("a short extra");
    message.extend_from_slice(extra);
    message.extend_from_slice(rest);
    message
}

fn rest_bytes(rest: &ReadyRest) -> std::vec::Vec<u8> {
    let mut buf = [0u8; 128];
    postcard::to_slice(rest, &mut buf).expect("fits").to_vec()
}

/// What this build reads of a `Ready` message.
fn read_ready(message: &[u8]) -> Result<Ready, LinkError> {
    match decode_frame(&mut framed(FRAME_VERSION, message), Reads::All)? {
        Some(BridgeToHost::Ready(ready)) => Ok(ready),
        other => panic!("not a Ready: {other:?}"),
    }
}

#[test]
fn link_codec_pins_ready_core_when_encoded() {
    let ready = Ready { core: pinned_core(), rest: Some(pinned_rest()) };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&BridgeToHost::Ready(ready), &mut out).expect("encodes");
    let message = frame_body(&out[..n]);
    assert_eq!(message[..PINNED_CORE.len()], PINNED_CORE);
    // The rest starts at `1 + core_len`, past the code.
    assert_eq!(message[PINNED_CORE.len()..], rest_bytes(&pinned_rest()));
}

#[test]
fn link_codec_pins_frozen_messages_when_encoded() {
    let host = |cmd: &HostToBridge| {
        let mut out = [0u8; MAX_HOST_FRAME];
        let n = encode_host_frame(cmd, &mut out).expect("encodes");
        frame_body(&out[..n])
    };
    assert_eq!(host(&HostToBridge::Identify), [0]);
    assert_eq!(host(&HostToBridge::Reset), [2]);
    let commit = HostToBridge::Update(encoded_op(&Op::Commit { session: 0x42 }));
    assert_eq!(host(&commit), [4, 2, 3, 0x42]);
    // A full chunk's op runs past 127 bytes, so its length takes two LEB128 bytes.
    let data = [0x11; UPDATE_CHUNK];
    let chunk = HostToBridge::Update(encoded_op(&Op::Chunk { session: 1, offset: 0, data: &data }));
    assert_eq!(host(&chunk)[..4], [4, 0x86, 0x08, 2]);

    let status =
        UpdateStatus { session: 0x42, state: UpdateState::Verified, next_offset: 0x0001_2000 };
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&BridgeToHost::Update(encoded_status(status)), &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), [5, 7, 5, 0x42, 2, 0x00, 0x20, 0x01, 0x00]);
    let ready = BridgeToHost::Ready(Ready { core: pinned_core(), rest: None });
    let n = encode_frame(&ready, &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), PINNED_CORE);
}

#[test]
fn link_decoder_reads_frozen_messages_when_laid_out_by_hand() {
    let host = |message: &[u8]| decode_host_frame(&mut framed(FRAME_VERSION, message));
    assert_eq!(host(&[0]), Ok(Some(HostToBridge::Identify)));
    assert_eq!(host(&[2]), Ok(Some(HostToBridge::Reset)));
    let commit = encoded_op(&Op::Commit { session: 0x42 });
    assert_eq!(host(&[4, 2, 3, 0x42]), Ok(Some(HostToBridge::Update(commit))));
    let status =
        UpdateStatus { session: 0x42, state: UpdateState::Verified, next_offset: 0x0001_2000 };
    let event = decode_frame(
        &mut framed(FRAME_VERSION, &[5, 7, 5, 0x42, 2, 0x00, 0x20, 0x01, 0x00]),
        Reads::Core,
    );
    assert_eq!(event, Ok(Some(BridgeToHost::Update(encoded_status(status)))));
    assert_eq!(read_ready(&PINNED_CORE), Ok(Ready { core: pinned_core(), rest: None }));
}

#[test]
fn link_codec_encodes_no_other_message_to_a_frozen_code_when_samples_are_encoded() {
    for cmd in sample_commands() {
        let mut out = [0u8; MAX_HOST_FRAME];
        let n = encode_host_frame(&cmd, &mut out).expect("encodes");
        let frozen =
            matches!(cmd, HostToBridge::Identify | HostToBridge::Reset | HostToBridge::Update(_));
        assert_eq!(frozen, [0, 2, 4].contains(&frame_body(&out[..n])[0]), "{cmd:?}");
    }
    for event in sample_events() {
        let mut out = [0u8; MAX_FRAME];
        let n = encode_frame(&event, &mut out).expect("encodes");
        let frozen = matches!(event, BridgeToHost::Ready(_) | BridgeToHost::Update(_));
        assert_eq!(frozen, [0, 5].contains(&frame_body(&out[..n])[0]), "{event:?}");
    }
}

#[test]
fn link_codes_count_every_variant_when_compared_with_samples() {
    // The samples hold every variant, so their codes are every code this build knows: 0 up to
    // the count, with none missing.
    let codes = |messages: std::vec::Vec<std::vec::Vec<u8>>| {
        messages.iter().map(|message| message[0]).collect::<std::collections::BTreeSet<u8>>()
    };
    let host = codes(sample_lines().filter(|l| l.direction == "host").map(|l| l.message).collect());
    let bridge =
        codes(sample_lines().filter(|l| l.direction == "bridge").map(|l| l.message).collect());
    assert_eq!(host, (0..HOST_TO_BRIDGE_CODES).collect());
    assert_eq!(bridge, (0..BRIDGE_TO_HOST_CODES).collect());
}

#[test]
fn link_decoder_reads_ready_when_core_len_is_longer() {
    // A later build appends to the core; this one reads the fields it knows and skips the rest
    // of the core to find the rest.
    let mut core = pinned_core();
    core.version = BRIDGE_VERSION;
    let message = ready_message(&core, &[0xEE; 9], &rest_bytes(&pinned_rest()));
    assert_eq!(message[1], 55);
    assert_eq!(read_ready(&message), Ok(Ready { core, rest: Some(pinned_rest()) }));
}

#[test]
fn link_decoder_refuses_ready_when_core_len_is_under_46() {
    let mut message = PINNED_CORE.to_vec();
    message[1] = 45;
    assert_eq!(read_ready(&message), Err(LinkError::Malformed));
}

#[test]
fn link_decoder_refuses_ready_when_core_len_runs_past_body() {
    assert_eq!(read_ready(&PINNED_CORE[..PINNED_CORE.len() - 1]), Err(LinkError::Malformed));
    let mut message = PINNED_CORE.to_vec();
    message[1] = 47;
    assert_eq!(read_ready(&message), Err(LinkError::Malformed));
}

#[test]
fn link_decoder_reads_rest_when_only_minor_differs() {
    let mut core = pinned_core();
    core.version = Version::new(BRIDGE_VERSION.major, BRIDGE_VERSION.minor + 1, 7);
    let read = read_ready(&ready_message(&core, &[], &rest_bytes(&pinned_rest())));
    assert_eq!(read, Ok(Ready { core, rest: Some(pinned_rest()) }));
}

#[test]
fn link_decoder_leaves_rest_unread_when_major_differs() {
    // Never attempted: another major's rest can decode as wrong values.
    let mut core = pinned_core();
    core.version = Version::new(BRIDGE_VERSION.major + 1, BRIDGE_VERSION.minor, 0);
    let read = read_ready(&ready_message(&core, &[], &rest_bytes(&pinned_rest())));
    assert_eq!(read, Ok(Ready { core, rest: None }));
}

#[test]
fn link_decoder_leaves_rest_unread_when_rest_is_garbage() {
    let mut core = pinned_core();
    core.version = BRIDGE_VERSION;
    // A string length that never ends.
    let read = read_ready(&ready_message(&core, &[], &[0xFF; 6]));
    assert_eq!(read, Ok(Ready { core, rest: None }));
}

#[test]
fn link_decoder_keeps_trial_code_when_it_names_none() {
    let mut message = PINNED_CORE.to_vec();
    message[43] = 9;
    let read = read_ready(&message).expect("reads");
    assert_eq!(read.core.trial, Trial::Other(9));
    let mut out = [0u8; MAX_FRAME];
    let n = encode_frame(&BridgeToHost::Ready(read), &mut out).expect("encodes");
    assert_eq!(frame_body(&out[..n]), message, "the code goes back out as it came");
    for (code, trial) in [(0, Trial::Settled), (1, Trial::OnTrial), (2, Trial::ConfirmFailed)] {
        assert_eq!(Trial::from_code(code), trial);
        assert_eq!(trial.code(), code);
    }
}

#[test]
fn link_round_trips_ready_core_alone_when_rest_is_none() {
    let ready = BridgeToHost::Ready(Ready { core: pinned_core(), rest: None });
    assert_eq!(round_trip(&ready), ready);
}

#[test]
fn link_decoder_skips_frame_when_code_is_past_last_known() {
    for code in [BRIDGE_TO_HOST_CODES, 0x7F, 0xFF] {
        let mut frame = framed(FRAME_VERSION, &[code, 1, 2, 3]);
        assert_eq!(decode_frame(&mut frame, Reads::All), Ok(None), "{code}");
    }
    for code in [HOST_TO_BRIDGE_CODES, 0x7F, 0xFF] {
        assert_eq!(decode_host_frame(&mut framed(FRAME_VERSION, &[code, 1])), Ok(None), "{code}");
    }
}

#[test]
fn link_decoder_skips_unfrozen_codes_when_reading_core() {
    for event in sample_events() {
        let mut out = [0u8; MAX_FRAME];
        let n = encode_frame(&event, &mut out).expect("encodes");
        let decoded = decode_frame(&mut out[..n - 1], Reads::Core).expect("a sound frame");
        match event {
            BridgeToHost::Ready(_) | BridgeToHost::Update(_) => {
                assert_eq!(decoded, Some(event));
            }
            _ => assert_eq!(decoded, None, "{event:?}"),
        }
    }
}

#[test]
fn link_decoder_keeps_malformed_when_known_code_fails_its_body() {
    // `Delivered` needs an id.
    assert_eq!(
        decode_frame(&mut framed(FRAME_VERSION, &[7]), Reads::All),
        Err(LinkError::Malformed)
    );
    assert_eq!(decode_frame(&mut framed(FRAME_VERSION, &[7]), Reads::Core), Ok(None));
}

#[test]
fn link_decoder_reads_identify_when_trailing_bytes_follow() {
    let host = |message: &[u8]| decode_host_frame(&mut framed(FRAME_VERSION, message));
    assert_eq!(host(&[0, 1, 2, 3]), Ok(Some(HostToBridge::Identify)));
    assert_eq!(host(&[2, 0xFF]), Ok(Some(HostToBridge::Reset)));
    let commit = encoded_op(&Op::Commit { session: 0x42 });
    assert_eq!(host(&[4, 2, 3, 0x42, 9, 9]), Ok(Some(HostToBridge::Update(commit))));
    let status = [5, 0x42, 2, 0x00, 0x20, 0x01, 0x00];
    let mut message = std::vec![5, 7];
    message.extend_from_slice(&status);
    message.extend_from_slice(&[0xEE; 3]);
    let event = decode_frame(&mut framed(FRAME_VERSION, &message), Reads::All);
    let expected = UpdateStatusBytes::from_slice(&status).expect("fits");
    assert_eq!(event, Ok(Some(BridgeToHost::Update(expected))));
}

#[test]
fn link_decoder_cuts_update_status_when_longer_than_capacity() {
    let status: std::vec::Vec<u8> = (1..=20).collect();
    let mut message = std::vec![5, 20];
    message.extend_from_slice(&status);
    let event = decode_frame(&mut framed(FRAME_VERSION, &message), Reads::Core);
    let cut = UpdateStatusBytes::from_slice(&status[..UPDATE_STATUS_MAX]).expect("fits");
    assert_eq!(event, Ok(Some(BridgeToHost::Update(cut))));
}

#[test]
fn link_decoder_refuses_update_when_length_runs_past_body() {
    let event = decode_frame(&mut framed(FRAME_VERSION, &[5, 7, 5, 0x42]), Reads::All);
    assert_eq!(event, Err(LinkError::Malformed));
    assert_eq!(
        decode_host_frame(&mut framed(FRAME_VERSION, &[4, 3, 3])),
        Err(LinkError::Malformed)
    );
}

#[test]
fn link_decoder_refuses_host_update_when_longer_than_op_max() {
    let len = OP_MAX + 1;
    let mut message = std::vec![4, (len & 0x7F) as u8 | 0x80, (len >> 7) as u8];
    message.extend(std::iter::repeat_n(2, len));
    assert_eq!(decode_host_frame(&mut framed(FRAME_VERSION, &message)), Err(LinkError::Malformed));
}

#[test]
fn link_decoder_refuses_frame_when_version_is_one() {
    // A build from before the frozen core.
    let mismatch = LinkError::VersionMismatch { ours: 2, theirs: 1 };
    assert_eq!(decode_host_frame(&mut framed(1, &[0])), Err(mismatch));
    assert_eq!(decode_frame(&mut framed(1, &PINNED_CORE), Reads::Core), Err(mismatch));
    assert_eq!(FRAME_VERSION, 2);
}

/// The committed baseline of every sample message's bytes (`link_messages.txt`).
const MESSAGES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/link_messages.txt");

/// One message as `link_messages.txt` holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    /// `host` for host to bridge, `bridge` for bridge to host.
    direction: &'static str,
    /// The message: its code, then its body.
    message: std::vec::Vec<u8>,
}

impl Line {
    fn text(&self) -> std::string::String {
        let hex: std::string::String = self.message.iter().map(|b| format!("{b:02x}")).collect();
        format!("{} {} {hex}", self.direction, self.message[0])
    }
}

/// Every sample message, as this build encodes it.
fn sample_lines() -> impl Iterator<Item = Line> {
    let host = sample_commands().into_iter().map(|cmd| {
        let mut out = [0u8; MAX_HOST_FRAME];
        let n = encode_host_frame(&cmd, &mut out).expect("encodes");
        Line { direction: "host", message: frame_body(&out[..n]) }
    });
    let bridge = sample_events().into_iter().map(|event| {
        let mut out = [0u8; MAX_FRAME];
        let n = encode_frame(&event, &mut out).expect("encodes");
        Line { direction: "bridge", message: frame_body(&out[..n]) }
    });
    host.chain(bridge)
}

/// `link_messages.txt`: the major and minor its first line names, and its message lines, as text.
fn baseline() -> ((u8, u8), std::vec::Vec<std::string::String>) {
    let text = std::fs::read_to_string(MESSAGES).expect("tests/link_messages.txt is readable");
    let mut lines = text.lines();
    let first = lines.next().expect("a first line");
    let version = first.strip_prefix("bridge-version ").expect("the first line names a version");
    let (major, minor) = version.split_once('.').expect("major.minor");
    let version = (major.parse().expect("a major"), minor.parse().expect("a minor"));
    (version, lines.filter(|l| !l.trim().is_empty()).map(str::to_owned).collect())
}

/// The direction and code a baseline line names.
fn code_of(line: &str) -> (&str, u8) {
    let mut parts = line.split_whitespace();
    let direction = parts.next().expect("a direction");
    (direction, parts.next().expect("a code").parse().expect("a numeric code"))
}

/// How the samples' lines differ from the baseline's, sorted by the bump each difference needs.
#[derive(Debug, Default, PartialEq, Eq)]
struct Drift<'a> {
    /// A major's: a baseline line the samples no longer produce, and a sample line the baseline
    /// lacks under a code it holds, such as a new enum value in a known message.
    changed: std::vec::Vec<&'a str>,
    /// A minor's: a sample line under a code the baseline does not hold.
    added: std::vec::Vec<&'a str>,
}

/// Compare `today`'s lines, the samples as this build encodes them, with the `baseline`'s.
fn drift<'a>(baseline: &'a [std::string::String], today: &'a [std::string::String]) -> Drift<'a> {
    use std::collections::BTreeSet;
    let old: BTreeSet<&str> = baseline.iter().map(std::string::String::as_str).collect();
    let new: BTreeSet<&str> = today.iter().map(std::string::String::as_str).collect();
    let known: BTreeSet<_> = old.iter().map(|line| code_of(line)).collect();
    let mut drift = Drift::default();
    drift.changed.extend(old.iter().filter(|line| !new.contains(*line)));
    for line in new.iter().filter(|line| !old.contains(*line)) {
        if known.contains(&code_of(line)) {
            drift.changed.push(line);
        } else {
            drift.added.push(line);
        }
    }
    drift
}

/// Synthetic lines, as [`baseline`] and [`sample_lines`] give them.
fn owned(lines: &[&str]) -> std::vec::Vec<std::string::String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

#[test]
fn link_drift_needs_nothing_when_lines_match() {
    let lines = owned(&["host 0 00", "bridge 1 0105"]);
    assert_eq!(drift(&lines, &lines), Drift::default());
}

#[test]
fn link_drift_needs_major_when_a_line_changes() {
    let (old, new) = (owned(&["host 0 00", "host 1 01"]), owned(&["host 0 00", "host 1 02"]));
    assert_eq!(drift(&old, &new), Drift { changed: vec!["host 1 01", "host 1 02"], added: vec![] });
}

#[test]
fn link_drift_needs_major_when_a_known_code_gains_a_line() {
    // A new sample of a message the file holds, as a new enum value in it gives.
    let old = owned(&["host 0 00", "bridge 1 0100"]);
    let new = owned(&["host 0 00", "bridge 1 0100", "bridge 1 0101"]);
    assert_eq!(drift(&old, &new), Drift { changed: vec!["bridge 1 0101"], added: vec![] });
}

#[test]
fn link_drift_needs_minor_when_a_new_code_appears() {
    // A code the file holds in the other direction is another message.
    let old = owned(&["host 0 00", "bridge 1 0100"]);
    let new = owned(&["host 0 00", "bridge 1 0100", "host 1 01", "bridge 2 02"]);
    let added = vec!["bridge 2 02", "host 1 01"];
    assert_eq!(drift(&old, &new), Drift { changed: vec![], added });
}

#[test]
fn link_keeps_message_bytes_when_major_unchanged() {
    // Within a major a message's bytes never change (`crate::link` `//!`). A baseline line this
    // build no longer encodes is such a change, and so is a new line under a code the file
    // holds. Either needs a major bump and a regenerated file.
    let ((major, _), lines) = baseline();
    if major != BRIDGE_VERSION.major {
        // The major moved: `link_names_every_message_when_minor_unchanged` asks for the file.
        return;
    }
    let today: std::vec::Vec<_> = sample_lines().map(|line| line.text()).collect();
    let changed = drift(&lines, &today).changed;
    assert!(changed.is_empty(), "messages changed without a major bump: {changed:#?}");
}

#[test]
fn link_names_every_message_when_minor_unchanged() {
    // A minor adds messages at new codes. A code this build sends that the file lacks is one,
    // and needs a minor bump and a regenerated file.
    let ((major, minor), lines) = baseline();
    assert_eq!(
        (major, minor),
        (BRIDGE_VERSION.major, BRIDGE_VERSION.minor),
        "BRIDGE_VERSION moved: regenerate tests/link_messages.txt"
    );
    let today: std::vec::Vec<_> = sample_lines().map(|line| line.text()).collect();
    let added = drift(&lines, &today).added;
    assert!(added.is_empty(), "messages added without a minor bump: {added:#?}");
}

/// Regenerates `tests/link_messages.txt` from the samples:
/// `cargo test -p wartui-proto --test integration -- --ignored link::link_regenerates_messages`.
///
/// **Regenerating is the version bump.** A changed line, or a new line under a code the file
/// holds, needs a major in `BRIDGE_VERSION` and `firmware/p4-bridge/Cargo.toml`, and an added code
/// a minor; this refuses to write a file whose version does not show the bump its lines need. A
/// sample removed reads as a changed line.
#[test]
#[ignore = "writes tests/link_messages.txt"]
fn link_regenerates_messages_when_asked() {
    let lines: std::vec::Vec<_> = sample_lines().map(|line| line.text()).collect();
    if std::path::Path::new(MESSAGES).exists() {
        let ((major, minor), old) = baseline();
        let drift = drift(&old, &lines);
        let (changed, added) = (!drift.changed.is_empty(), !drift.added.is_empty());
        let ours = (BRIDGE_VERSION.major, BRIDGE_VERSION.minor);
        let major_bumped = ours.0.cmp(&major).is_gt();
        assert!(!changed || major_bumped, "a message changed: bump the major");
        assert!(!added || ours > (major, minor), "a message was added: bump the minor");
    }
    let mut text = format!("bridge-version {}.{}\n", BRIDGE_VERSION.major, BRIDGE_VERSION.minor);
    for line in lines {
        text.push_str(&line);
        text.push('\n');
    }
    std::fs::write(MESSAGES, text).expect("tests/link_messages.txt is writable");
}
