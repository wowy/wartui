//! A bridge's operations outside a capture, over the simulated bridge and a scripted link.

use std::time::Duration;

use tokio::time::{Instant, timeout};
use wartui_app::ops::{self, Cleared, LinkError, NotReady, ReadyWaited, Status};
use wartui_app::settings::Link;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::{BridgeCore, DisconnectCause, LinkEvent, LinkHandle, LinkPlumbing, link_pair};
use wartui_proto::bus::{Slot, Version};
use wartui_proto::fan::FanDuty;
use wartui_proto::fleet::{Report, ScanMode};
use wartui_proto::link::{
    BRIDGE_VERSION, BridgeToHost, HostToBridge, PowerOutcome, QueueStats, RadioLinkStats,
    SD_DATA_MAX, SD_READ_MAX, SdFile, SdFileOutcome, SdFormatOutcome, Standing, Trial,
};
use wartui_proto::plan::{ChannelPool, ChannelSet, PlanSettings};
use wartui_proto::sd::SdSpeed;

/// The longest any operation below may take before the test fails rather than hangs.
const WAIT: Duration = Duration::from_secs(300);

/// A simulated bridge of `nodes` nodes, announced.
async fn sim(nodes: u8) -> LinkHandle {
    let config = SimConfig { node_count: nodes, speed: 20.0, ..SimConfig::default() };
    let mut link = SimTransport::new(config).start().expect("starting the simulator");
    let ReadyWaited { ready, .. } =
        ops::ready(&mut link, Link::Usb, ops::REPLY_TIMEOUT, ops::REPLY_TIMEOUT, &mut |_| {}).await;
    ready.expect("the simulator connects").expect("in time");
    link
}

/// A fault sink that ignores every fault.
fn ignore(_: &str) {}

/// A `Status` message holding `pool`.
fn status_message(pool: ChannelPool) -> BridgeToHost {
    BridgeToHost::Status {
        rx_count: 2,
        dropped_tx: 0,
        uptime_ms: 3,
        rx_oversize: 0,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool,
        planner: PlanSettings::DEFAULT,
        scan: ScanMode::Stopped,
        ble: None,
        present: 0,
        sd: None,
        bluetooth: Default::default(),
        health: Default::default(),
    }
}

#[tokio::test(start_paused = true)]
async fn ops_status_returns_bridge_status_when_asked() {
    let mut link = sim(3).await;
    let status = timeout(WAIT, ops::status(&mut link, ops::REPLY_TIMEOUT, &mut ignore))
        .await
        .expect("in time")
        .expect("a status");
    // The simulator boots stopped, as a bridge does, holding every channel.
    assert_eq!(status.scan, ScanMode::Stopped);
    assert_eq!(status.pool, ChannelPool::All);
    assert!(status.sd.is_some(), "the simulated device has a card slot");
}

#[tokio::test(start_paused = true)]
async fn ops_hand_fault_to_caller_when_bridge_reports_error() {
    let (mut link, plumbing) = link_pair();
    let fault = "updating the radio to the bundled image (40%)";
    let message = fault.try_into().expect("short");
    plumbing.events.send(LinkEvent::Message(BridgeToHost::Error { message })).await.unwrap();
    plumbing.events.send(LinkEvent::Message(status_message(ChannelPool::Us))).await.unwrap();

    let mut faults = Vec::new();
    let status = ops::status(&mut link, ops::REPLY_TIMEOUT, &mut |m| faults.push(m.to_owned()))
        .await
        .expect("the status after the fault");

    assert_eq!(faults, [fault], "handed over, not an end to the wait");
    assert_eq!(status, Status::from_message(status_message(ChannelPool::Us)).expect("a status"));
}

#[tokio::test(start_paused = true)]
async fn ops_report_link_closed_when_transport_ends() {
    let (mut link, plumbing) = link_pair();
    // The commands still queue; only the events end.
    drop(plumbing.events);

    let ended = ops::status(&mut link, ops::REPLY_TIMEOUT, &mut ignore).await;

    assert!(matches!(ended, Err(LinkError::Closed)), "{ended:?}");
    assert_eq!(ended.unwrap_err().to_string(), "the link closed");
}

#[tokio::test(start_paused = true)]
async fn ops_report_link_down_with_transports_reason_when_it_disconnects() {
    let (mut link, plumbing) = link_pair();
    let reason = "the device went away".to_owned();
    let down = LinkEvent::Disconnected { reason: reason.clone(), cause: DisconnectCause::Other };
    plumbing.events.send(down).await.unwrap();

    let ended = ops::settle(&mut link, Duration::from_secs(1), &mut ignore).await;

    assert_eq!(ended.expect_err("down").to_string(), reason);
}

#[tokio::test(start_paused = true)]
async fn ops_report_no_answer_when_wait_runs_out() {
    let (mut link, _plumbing) = link_pair();

    let ended = ops::status(&mut link, Duration::from_secs(1), &mut ignore).await;

    assert!(matches!(ended, Err(LinkError::NoAnswer(_))), "{ended:?}");
}

#[tokio::test(start_paused = true)]
async fn ops_report_queue_failure_with_its_request_when_command_cannot_be_queued() {
    let (mut link, plumbing) = link_pair();
    drop(plumbing);

    let ended = ops::status(&mut link, ops::REPLY_TIMEOUT, &mut ignore).await;

    assert!(
        matches!(ended, Err(LinkError::Queue { request: ops::Request::Status, .. })),
        "{ended:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn ops_ready_reports_closed_when_transport_ends_before_announcing() {
    let (mut link, plumbing) = link_pair();
    drop(plumbing);

    let waited =
        ops::ready(&mut link, Link::Usb, ops::REPLY_TIMEOUT, ops::REPLY_TIMEOUT, &mut |_| {}).await;

    assert!(matches!(waited.ready, Err(NotReady::Closed)), "{waited:?}");
}

#[tokio::test(start_paused = true)]
async fn ops_status_and_plan_returns_plan_when_bridge_reports_one() {
    let mut link = sim(3).await;
    timeout(WAIT, ops::start_scan(&mut link, false, &mut ignore))
        .await
        .expect("in time")
        .expect("the start")
        .expect("reported started");

    let (status, plan) =
        timeout(WAIT, ops::status_and_plan(&mut link, ops::REPLY_TIMEOUT, &mut ignore))
            .await
            .expect("in time")
            .expect("a status");

    assert_eq!(status.scan, ScanMode::Wifi);
    assert_eq!(plan.expect("the plan behind the status").mode, ScanMode::Wifi);
}

#[tokio::test(start_paused = true)]
async fn ops_start_scan_reports_mode_pick_and_plan_when_started_with_bluetooth() {
    let mut link = sim(3).await;

    let seen = timeout(WAIT, ops::start_scan(&mut link, true, &mut ignore))
        .await
        .expect("in time")
        .expect("the start")
        .expect("reported started");

    assert_eq!(seen.mode, Some(ScanMode::WifiBluetooth));
    assert!(seen.pick.is_some(), "three nodes, so one scans Bluetooth: {seen:?}");
    assert_eq!(seen.planner, Some(PlanSettings::DEFAULT));
    assert!(seen.plan.is_some_and(|plan| plan.shares.len() == 3));
}

/// How long a scan start on `link` takes.
async fn start_took(link: &mut LinkHandle) -> Duration {
    let started = Instant::now();
    let seen = ops::start_scan(link, false, &mut ignore).await.expect("the start");
    assert_eq!(seen.expect("reported started").mode, Some(ScanMode::Wifi));
    started.elapsed()
}

#[tokio::test(start_paused = true)]
async fn ops_start_scan_reads_until_fleet_has_booted_when_bridge_has_just_booted() {
    let booted = Instant::now();
    let mut link = sim(1).await;
    ops::settle(&mut link, Duration::from_secs(1), &mut ignore).await.expect("settled");
    let up = booted.elapsed();
    let took = start_took(&mut link).await;
    let read_until = up + took;
    assert!(read_until >= ops::FLEET_BOOT, "{read_until:?}");
    assert!(read_until < ops::FLEET_BOOT + Duration::from_millis(200), "{read_until:?}");
}

#[tokio::test(start_paused = true)]
async fn ops_start_scan_reads_for_settle_time_when_bridge_has_been_up_for_minutes() {
    let mut link = sim(1).await;
    ops::settle(&mut link, Duration::from_secs(180), &mut ignore).await.expect("settled");
    let took = start_took(&mut link).await;
    assert!(took >= ops::PLAN_SETTLE, "{took:?}");
    assert!(took < ops::PLAN_SETTLE + Duration::from_millis(200), "{took:?}");
}

#[tokio::test(start_paused = true)]
async fn ops_start_scan_reads_for_settle_time_when_no_status_comes() {
    let (mut link, plumbing) = link_pair();
    let report = Report {
        pool: ChannelPool::All,
        mode: ScanMode::Wifi,
        shares: Default::default(),
        unreachable: ChannelSet::empty(),
    };
    let fleet = LinkEvent::Message(BridgeToHost::Fleet(report));
    plumbing.events.send(fleet).await.expect("queued");
    assert_eq!(start_took(&mut link).await, ops::PLAN_SETTLE);
}

#[tokio::test(start_paused = true)]
async fn ops_set_pool_reads_pool_back_when_bridge_takes_it() {
    let mut link = sim(2).await;
    let set = timeout(WAIT, ops::set_pool(&mut link, ChannelPool::Eu, &mut ignore))
        .await
        .expect("in time")
        .expect("the setting");
    assert!(set.taken);
    assert_eq!(set.status.pool, ChannelPool::Eu);
}

#[tokio::test(start_paused = true)]
async fn ops_set_fan_reads_duty_back_when_bridge_takes_it() {
    let mut link = sim(2).await;
    let duty = FanDuty::new(40).expect("in range");
    let set = timeout(WAIT, ops::set_fan(&mut link, duty, &mut ignore))
        .await
        .expect("in time")
        .expect("the setting");
    assert!(set.taken, "{:?}", set.status.fan);
}

#[tokio::test(start_paused = true)]
async fn ops_set_sd_log_and_wardrive_esp_read_back_what_was_sent_when_each_is_switched() {
    let mut link = sim(1).await;
    for on in [false, true] {
        let log = ops::set_sd_log(&mut link, on, &mut ignore).await.expect("the log");
        assert!(log.taken, "sd log {on}");
        let phones = ops::set_wardrive_esp(&mut link, on, &mut ignore).await.expect("phones");
        assert!(phones.taken, "wardrive esp {on}");
        assert_eq!(phones.status.bluetooth.wardrive_esp, on);
    }
}

#[tokio::test(start_paused = true)]
async fn ops_set_sd_speed_reads_back_what_was_sent_when_each_is_set() {
    let mut link = sim(1).await;
    for speed in [SdSpeed::Mhz20, SdSpeed::Mhz8] {
        let set = ops::set_sd_speed(&mut link, speed, &mut ignore).await.expect("the speed");
        assert!(set.taken, "sd speed {speed}");
        assert_eq!(set.status.sd.map(|sd| sd.speed), Some(speed));
    }
}

#[tokio::test(start_paused = true)]
async fn ops_format_sd_returns_done_when_card_formats() {
    let mut link = sim(1).await;
    let outcome = timeout(WAIT, ops::format_sd(&mut link, &mut ignore))
        .await
        .expect("in time")
        .expect("an answer");
    assert_eq!(outcome, SdFormatOutcome::Done);
}

#[tokio::test(start_paused = true)]
async fn ops_power_cycle_returns_done_when_bridge_switches_the_slot() {
    let mut link = sim(2).await;
    let slot = Slot::new(0, 0).expect("a slot");
    let outcome = timeout(WAIT, ops::power_cycle(&mut link, slot, &mut ignore))
        .await
        .expect("in time")
        .expect("an answer");
    assert_eq!(outcome, PowerOutcome::Done);
}

#[tokio::test(start_paused = true)]
async fn ops_restart_nodes_returns_done_when_bridge_restarts_them() {
    let mut link = sim(2).await;
    let outcome = timeout(WAIT, ops::restart_nodes(&mut link, &mut ignore))
        .await
        .expect("in time")
        .expect("an answer");
    assert_eq!(outcome, PowerOutcome::Done);
}

#[tokio::test(start_paused = true)]
async fn ops_restart_nodes_gives_up_after_its_timeout_when_bridge_does_not_answer() {
    let (mut link, mut plumbing) = link_pair();
    let started = Instant::now();
    let ended = ops::restart_nodes(&mut link, &mut ignore).await;
    assert!(matches!(ended, Err(LinkError::NoAnswer(_))), "{ended:?}");
    assert_eq!(started.elapsed(), ops::RESTART_NODES_TIMEOUT);
    assert_eq!(plumbing.commands.try_recv(), Some(HostToBridge::RestartNodes));
    assert_eq!(plumbing.commands.try_recv(), None, "asked once");
}

#[tokio::test(start_paused = true)]
async fn ops_clear_bonds_reads_status_back_when_over_usb() {
    let mut link = sim(1).await;
    let cleared = timeout(WAIT, ops::clear_bonds(&mut link, Link::Usb, &mut ignore))
        .await
        .expect("in time")
        .expect("cleared");
    let Cleared::Status(status) = cleared else { panic!("over USB, a status: {cleared:?}") };
    assert_eq!(status.bluetooth.bonds, 0);
}

#[tokio::test(start_paused = true)]
async fn ops_clear_bonds_ends_on_disconnect_when_over_bluetooth() {
    let (mut link, plumbing) = link_pair();
    let down = LinkEvent::Disconnected {
        reason: "the device dropped this host".to_owned(),
        cause: DisconnectCause::Other,
    };
    plumbing.events.send(down).await.unwrap();

    let cleared = ops::clear_bonds(&mut link, Link::Bluetooth, &mut ignore).await;

    assert!(matches!(cleared, Ok(Cleared::Disconnected)), "{cleared:?}");
}

#[tokio::test(start_paused = true)]
async fn ops_status_and_plan_keeps_status_when_it_arrives_late() {
    let (mut link, plumbing) = link_pair();
    // The answer comes half a second before the wait would run out, and no plan follows it.
    let answer = tokio::spawn(async move {
        tokio::time::sleep(ops::REPLY_TIMEOUT - Duration::from_millis(500)).await;
        plumbing.events.send(LinkEvent::Message(status_message(ChannelPool::Us))).await.unwrap();
        plumbing
    });

    let (status, plan) = ops::status_and_plan(&mut link, ops::REPLY_TIMEOUT, &mut ignore)
        .await
        .expect("the late status is kept");

    assert_eq!(status.pool, ChannelPool::Us);
    assert!(plan.is_none(), "no plan came behind it");
    drop(answer.await.expect("the scripted device"));
}

/// The core of a bridge one major past this host's.
fn other_major() -> BridgeCore {
    let version = Version::new(BRIDGE_VERSION.major + 1, 0, 0);
    BridgeCore {
        mac: [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0],
        image: None,
        version,
        trial: Trial::Settled,
        uptime_ms: 400,
        standing: Standing::of(version, BRIDGE_VERSION, false),
    }
}

/// What the transport does with a `Ready` whose rest goes unread: the send rule, then the event.
async fn answer_unread(plumbing: &LinkPlumbing) {
    plumbing.compatibility.heard(&other_major());
    let unread = LinkEvent::Incompatible { core: other_major(), fresh: true };
    plumbing.events.send(unread).await.expect("the link reads");
}

#[tokio::test(start_paused = true)]
async fn ops_report_incompatible_when_answer_to_command_queued_before_any_ready_is_unread() {
    // Nothing was refused up front: no `Ready` had arrived when the status was asked for.
    let (mut link, plumbing) = link_pair();
    let mut sink = ignore;
    let started = tokio::time::Instant::now();
    let asked = ops::status(&mut link, ops::REPLY_TIMEOUT, &mut sink);
    let answered = async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        answer_unread(&plumbing).await;
    };
    let (ended, ()) = tokio::join!(asked, answered);
    assert!(
        matches!(ended, Err(LinkError::Incompatible(core)) if core == other_major()),
        "{ended:?}"
    );
    assert_eq!(started.elapsed(), Duration::from_millis(10), "at the answer, not the timeout");
}

#[tokio::test(start_paused = true)]
async fn ops_report_incompatible_when_bridge_turns_incompatible_during_a_wait() {
    // A bridge that reboots into another major while a setting settles, and while the bonds clear
    // over Bluetooth.
    let (mut link, plumbing) = link_pair();
    plumbing.events.send(LinkEvent::Message(status_message(ChannelPool::Us))).await.unwrap();
    answer_unread(&plumbing).await;
    let ended = ops::settle(&mut link, Duration::from_secs(1), &mut ignore).await;
    assert!(matches!(ended, Err(LinkError::Incompatible(_))), "{ended:?}");

    let (mut link, plumbing) = link_pair();
    let mut sink = ignore;
    let cleared = ops::clear_bonds(&mut link, Link::Bluetooth, &mut sink);
    let answered = async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        answer_unread(&plumbing).await;
    };
    let (ended, ()) = tokio::join!(cleared, answered);
    assert!(matches!(ended, Err(LinkError::Incompatible(_))), "{ended:?}");
}

/// A file's bytes, each its offset's low byte, so a byte out of place shows.
fn file_bytes(len: u32) -> Vec<u8> {
    (0..len).map(|at| at as u8).collect()
}

/// The `SdData` frames that answer a read of `bytes[offset..offset + len]` of `file`.
fn data_frames(file: u32, bytes: &[u8], offset: u32, len: u32) -> Vec<BridgeToHost> {
    let end = (offset + len).min(bytes.len() as u32);
    (offset..end)
        .step_by(SD_DATA_MAX)
        .map(|at| {
            let to = (at + SD_DATA_MAX as u32).min(end);
            let bytes = bytes[at as usize..to as usize].try_into().expect("a frame's worth");
            BridgeToHost::SdData { file, offset: at, bytes }
        })
        .collect()
}

/// The next command queued, as a read request's file, offset and length.
async fn next_read(plumbing: &mut LinkPlumbing) -> (u32, u32, u16) {
    match plumbing.commands.recv().await {
        Some(HostToBridge::ReadSdFile { file, offset, len }) => (file, offset, len),
        other => panic!("expected a read request, got {other:?}"),
    }
}

/// Send each of `messages` as the bridge would.
async fn say(plumbing: &LinkPlumbing, messages: Vec<BridgeToHost>) {
    for message in messages {
        plumbing.events.send(LinkEvent::Message(message)).await.expect("the link reads");
    }
}

#[tokio::test(start_paused = true)]
async fn ops_pull_keeps_four_reads_outstanding_when_pulling() {
    let (mut link, mut plumbing) = link_pair();
    let size = 5 * u32::from(SD_READ_MAX) + 100;
    let bytes = file_bytes(size);
    let mut sink = Vec::new();
    let mut seen = 0;
    let (mut progress, mut quiet) = (|at| seen = at, ignore);
    let pulled = ops::read_sd_range(&mut link, 7, 0..size, &mut sink, &mut progress, &mut quiet);
    let bridge = async {
        let mut asked = Vec::new();
        for _ in 0..ops::SD_READ_WINDOW {
            asked.push(next_read(&mut plumbing).await);
        }
        let window: Vec<_> = (0..4).map(|i| (7, i * u32::from(SD_READ_MAX), SD_READ_MAX)).collect();
        assert_eq!(asked, window, "four transfers asked for at once");
        assert!(plumbing.commands.try_recv().is_none(), "no fifth before an answer");

        // The first request answered in full makes room for one more.
        say(&plumbing, data_frames(7, &bytes, 0, u32::from(SD_READ_MAX))).await;
        assert_eq!(next_read(&mut plumbing).await, (7, 4 * u32::from(SD_READ_MAX), SD_READ_MAX));
        // The last request is the rest of the range alone.
        for (_, offset, len) in &asked[1..] {
            say(&plumbing, data_frames(7, &bytes, *offset, u32::from(*len))).await;
        }
        assert_eq!(next_read(&mut plumbing).await, (7, 5 * u32::from(SD_READ_MAX), 100));
        say(&plumbing, data_frames(7, &bytes, 4 * u32::from(SD_READ_MAX), size)).await;
    };
    let (pulled, ()) = tokio::join!(pulled, bridge);

    assert_eq!(pulled.expect("the pull"), SdFileOutcome::Done);
    assert_eq!(seen, size);
    assert!(sink == bytes, "the file's bytes, in order");
}

#[tokio::test(start_paused = true)]
async fn ops_pull_rerequests_from_gap_when_a_data_frame_is_lost() {
    let (mut link, mut plumbing) = link_pair();
    let size = 2 * u32::from(SD_READ_MAX);
    let bytes = file_bytes(size);
    let mut sink = Vec::new();
    let (mut progress, mut quiet) = (|_| {}, ignore);
    let pulled = ops::read_sd_range(&mut link, 7, 0..size, &mut sink, &mut progress, &mut quiet);
    let bridge = async {
        assert_eq!(next_read(&mut plumbing).await, (7, 0, SD_READ_MAX));
        assert_eq!(next_read(&mut plumbing).await, (7, u32::from(SD_READ_MAX), SD_READ_MAX));
        let mut frames = data_frames(7, &bytes, 0, size);
        // The second frame dropped from the bridge's bulk ring; every frame after it still comes.
        frames.remove(1);
        say(&plumbing, frames).await;
        let gap = SD_DATA_MAX as u32;
        assert_eq!(next_read(&mut plumbing).await, (7, gap, SD_READ_MAX));
        let rest = (7, gap + u32::from(SD_READ_MAX), SD_READ_MAX - SD_DATA_MAX as u16);
        assert_eq!(next_read(&mut plumbing).await, rest);
        assert!(plumbing.commands.try_recv().is_none(), "asked again once for the one gap");
        say(&plumbing, data_frames(7, &bytes, gap, size - gap)).await;
    };
    let (pulled, ()) = tokio::join!(pulled, bridge);

    assert_eq!(pulled.expect("the pull"), SdFileOutcome::Done);
    assert!(sink == bytes, "the file's bytes, in order");
}

#[tokio::test(start_paused = true)]
async fn ops_pull_ends_with_gone_when_bridge_answers_gone() {
    let (mut link, mut plumbing) = link_pair();
    let mut sink = Vec::new();
    let (mut progress, mut quiet) = (|_| {}, ignore);
    let pulled = ops::read_sd_range(&mut link, 7, 0..4096, &mut sink, &mut progress, &mut quiet);
    let bridge = async {
        let (file, offset, _) = next_read(&mut plumbing).await;
        let gone = BridgeToHost::SdRead { file, offset, outcome: SdFileOutcome::Gone };
        say(&plumbing, vec![gone]).await;
    };
    let (pulled, ()) = tokio::join!(pulled, bridge);

    assert_eq!(pulled.expect("an answer"), SdFileOutcome::Gone);
    assert!(sink.is_empty());
}

#[tokio::test(start_paused = true)]
async fn ops_pull_asks_at_most_the_bridges_queue_when_it_asks_again_twice() {
    let (mut link, mut plumbing) = link_pair();
    let size = 8 * u32::from(SD_READ_MAX);
    let bytes = file_bytes(size);
    let mut sink = Vec::new();
    let (mut progress, mut quiet) = (|_| {}, ignore);
    let pulled = ops::read_sd_range(&mut link, 7, 0..size, &mut sink, &mut progress, &mut quiet);
    let bridge = async {
        for _ in 0..ops::SD_READ_WINDOW {
            next_read(&mut plumbing).await;
        }
        let frames = data_frames(7, &bytes, 0, u32::from(SD_READ_MAX));
        let frame = SD_DATA_MAX as u32;
        // The first frame, then the third: the second was dropped, so the window is asked again.
        say(&plumbing, vec![frames[0].clone(), frames[2].clone()]).await;
        for _ in 0..ops::SD_READ_WINDOW {
            let (_, offset, _) = next_read(&mut plumbing).await;
            assert!(offset >= frame, "asked again from the gap");
        }
        // A silent window: the bridge may hold the first window and the second, a full queue, so
        // nothing more is asked.
        tokio::time::sleep(ops::SD_FILE_TIMEOUT + Duration::from_millis(1)).await;
        assert!(plumbing.commands.try_recv().is_none(), "no more than the device's queue");
        // A frame at the written point is the bridge serving the newest requests, so it holds
        // none older: asking resumes from past it.
        say(&plumbing, vec![frames[1].clone()]).await;
        let (file, offset, _) = next_read(&mut plumbing).await;
        assert_eq!(offset, 2 * frame);
        say(&plumbing, vec![BridgeToHost::SdRead { file, offset, outcome: SdFileOutcome::Gone }])
            .await;
    };
    let (pulled, ()) = tokio::join!(pulled, bridge);

    assert_eq!(pulled.expect("an answer"), SdFileOutcome::Gone);
    assert!(sink == bytes[..2 * SD_DATA_MAX], "the bytes up to the end of the second frame");
}

#[tokio::test(start_paused = true)]
async fn ops_pull_retries_when_bridge_answers_busy() {
    let (mut link, mut plumbing) = link_pair();
    let size = 2 * u32::from(SD_READ_MAX);
    let bytes = file_bytes(size);
    let mut sink = Vec::new();
    let started = tokio::time::Instant::now();
    let (mut progress, mut quiet) = (|_| {}, ignore);
    let pulled = ops::read_sd_range(&mut link, 7, 0..size, &mut sink, &mut progress, &mut quiet);
    let bridge = async {
        // The bridge's queue is full: both requests are refused.
        for _ in 0..2 {
            let (file, offset, _) = next_read(&mut plumbing).await;
            let busy = BridgeToHost::SdRead { file, offset, outcome: SdFileOutcome::Busy };
            say(&plumbing, vec![busy]).await;
        }
        // Asked again, from the start, once the wait has passed.
        assert_eq!(next_read(&mut plumbing).await, (7, 0, SD_READ_MAX));
        assert_eq!(started.elapsed(), ops::SD_BUSY_WAIT);
        assert_eq!(next_read(&mut plumbing).await, (7, u32::from(SD_READ_MAX), SD_READ_MAX));
        say(&plumbing, data_frames(7, &bytes, 0, size)).await;
    };
    let (pulled, ()) = tokio::join!(pulled, bridge);

    assert_eq!(pulled.expect("the pull"), SdFileOutcome::Done);
    assert!(sink == bytes, "the file's bytes, in order");
}

#[tokio::test(start_paused = true)]
async fn ops_pull_ends_busy_when_bridge_stays_busy() {
    let (mut link, mut plumbing) = link_pair();
    let mut sink = Vec::new();
    let started = tokio::time::Instant::now();
    let (mut progress, mut quiet) = (|_| {}, ignore);
    let pulled = ops::read_sd_range(&mut link, 7, 0..4096, &mut sink, &mut progress, &mut quiet);
    let mut asked = 0;
    let bridge = async {
        loop {
            let (file, offset, _) = next_read(&mut plumbing).await;
            asked += 1;
            let busy = BridgeToHost::SdRead { file, offset, outcome: SdFileOutcome::Busy };
            say(&plumbing, vec![busy]).await;
        }
    };
    let pulled = tokio::select! {
        pulled = pulled => pulled,
        () = bridge => unreachable!("the device answers forever"),
    };

    assert_eq!(pulled.expect("an answer"), SdFileOutcome::Busy);
    assert_eq!(started.elapsed(), ops::SD_BUSY_WAIT * ops::SD_BUSY_RETRIES);
    assert_eq!(asked, 1 + ops::SD_BUSY_RETRIES, "the request, then once after each wait");
    assert!(sink.is_empty());
}

#[tokio::test(start_paused = true)]
async fn ops_pull_fails_no_answer_when_three_windows_are_silent() {
    let (mut link, mut plumbing) = link_pair();
    let size = 8 * u32::from(SD_READ_MAX);
    let mut sink = Vec::new();
    let started = tokio::time::Instant::now();

    let (mut progress, mut quiet) = (|_| {}, ignore);
    let pulled = ops::read_sd_range(&mut link, 7, 0..size, &mut sink, &mut progress, &mut quiet);

    let ended = pulled.await;
    assert!(matches!(ended, Err(ops::PullError::Link(LinkError::NoAnswer(_)))), "{ended:?}");
    assert_eq!(started.elapsed(), ops::SD_FILE_TIMEOUT * ops::SILENT_WINDOWS);
    // The window, then asked again from the start after the first silence. The second asks
    // nothing: the bridge may still hold both windows, a full queue.
    let mut asked = Vec::new();
    while let Some(command) = plumbing.commands.try_recv() {
        asked.push(command);
    }
    assert_eq!(asked.len(), ops::SD_FILE_REQUESTS, "{asked:?}");
    assert!(matches!(asked[4], HostToBridge::ReadSdFile { offset: 0, .. }), "{asked:?}");
}

#[tokio::test(start_paused = true)]
async fn ops_list_collects_pages_when_listing_spans_several() {
    let (mut link, mut plumbing) = link_pair();
    let page = |numbers: &[u32], end| BridgeToHost::SdFiles {
        files: numbers.iter().map(|&number| SdFile { number, size: number * 10 }).collect(),
        end,
    };
    say(&plumbing, vec![page(&[4, 2, 9], None), page(&[1, 3], Some(SdFileOutcome::Done))]).await;

    let listing = ops::list_sd_files(&mut link, &mut ignore).await.expect("the listing");

    assert!(matches!(plumbing.commands.try_recv(), Some(HostToBridge::ListSdFiles)));
    let numbers: Vec<_> = listing.files.iter().map(|file| file.number).collect();
    assert_eq!(numbers, [1, 2, 3, 4, 9], "every page, in number order");
    assert_eq!(listing.outcome, SdFileOutcome::Done);
}

#[tokio::test(start_paused = true)]
async fn ops_list_ignores_repeated_file_when_pages_repeat_it() {
    let (mut link, mut plumbing) = link_pair();
    let page = |numbers: &[u32], end| BridgeToHost::SdFiles {
        files: numbers.iter().map(|&number| SdFile { number, size: number * 10 }).collect(),
        end,
    };
    // A page left from a listing an earlier run did not finish, then this listing's own.
    let pages =
        vec![page(&[1, 2], None), page(&[1, 2], None), page(&[3], Some(SdFileOutcome::Done))];
    say(&plumbing, pages).await;

    let listing = ops::list_sd_files(&mut link, &mut ignore).await.expect("the listing");

    assert!(matches!(plumbing.commands.try_recv(), Some(HostToBridge::ListSdFiles)));
    let numbers: Vec<_> = listing.files.iter().map(|file| file.number).collect();
    assert_eq!(numbers, [1, 2, 3], "each file once");
}
