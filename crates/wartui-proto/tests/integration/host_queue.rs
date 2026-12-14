//! The P4's host queue: priority before bulk at frame boundaries, and the chunk it writes.
//!
//! Every test that queues runs over each bulk ring backing: an array in a static, and a slice
//! handed over at boot, as the P4 hands it PSRAM.

use wartui_proto::host_queue::{HOST_CHUNK, HostQueueIn};

fn chunk<const P: usize, S: AsRef<[u8]> + AsMut<[u8]>>(queue: &mut HostQueueIn<P, S>) -> Vec<u8> {
    let mut out = [0u8; HOST_CHUNK];
    let n = queue.next_chunk(&mut out);
    out[..n].to_vec()
}

/// Each test once per backing, in a module that gives it `queue::<P, B>()`.
macro_rules! over_each_backing {
    ($($test:item)*) => {
        mod over_array {
            use super::*;
            use wartui_proto::host_queue::HostQueue;

            fn queue<const P: usize, const B: usize>() -> HostQueue<P, B> {
                HostQueue::new()
            }

            $($test)*
        }

        mod over_slice {
            use super::*;

            /// Built empty and given its bytes after, as the P4 builds it.
            fn queue<const P: usize, const B: usize>() -> HostQueueIn<P, &'static mut [u8]> {
                let mut queue = HostQueueIn::with_bulk(&mut [][..]);
                queue.set_bulk(vec![0; B].leak());
                queue
            }

            $($test)*
        }
    };
}

over_each_backing! {
    #[test]
    fn host_queue_sends_priority_frame_first_when_bulk_is_queued() {
        let mut queue = queue::<1024, 16384>();
        let bulk: Vec<u8> = (0..5000).map(|i| (i % 251) as u8 + 1).collect();
        let prio = [0xEEu8; 20];
        assert!(queue.push(&bulk, false));
        let first = chunk(&mut queue);
        assert_eq!(first, &bulk[..HOST_CHUNK]);
        assert!(queue.push(&prio, true));
        let mut second = bulk[HOST_CHUNK..].to_vec();
        second.extend_from_slice(&prio);
        assert_eq!(chunk(&mut queue), second);
        assert!(chunk(&mut queue).is_empty());
    }

    #[test]
    fn host_queue_takes_priority_first_when_both_wait_at_a_boundary() {
        let mut queue = queue::<1024, 4096>();
        assert!(queue.push(&[1u8; 10], false));
        assert!(queue.push(&[2u8; 10], true));
        let mut want = vec![2u8; 10];
        want.extend_from_slice(&[1u8; 10]);
        assert_eq!(chunk(&mut queue), want);
    }

    #[test]
    fn host_queue_sends_nothing_more_when_frame_fills_chunk_exactly() {
        // A UART has no packet boundary for a host to wait on, so a full chunk owes nothing.
        let mut queue = queue::<1024, 16384>();
        assert!(queue.push(&[7u8; HOST_CHUNK], false));
        assert_eq!(chunk(&mut queue).len(), HOST_CHUNK);
        assert!(chunk(&mut queue).is_empty());
    }

    #[test]
    fn host_queue_fills_chunk_from_several_frames_when_they_are_queued() {
        let mut queue = queue::<1024, 16384>();
        assert!(queue.push(&[7u8; 3000], false));
        assert!(queue.push(&[8u8; 3000], false));
        let mut want = vec![7u8; 3000];
        want.extend_from_slice(&[8u8; HOST_CHUNK - 3000]);
        assert_eq!(chunk(&mut queue), want);
        assert_eq!(chunk(&mut queue), [8u8; 6000 - HOST_CHUNK]);
        assert!(chunk(&mut queue).is_empty());
    }

    #[test]
    fn host_queue_reports_bytes_and_drops_per_ring_when_a_frame_overflows_bulk() {
        let mut queue = queue::<16, 32>();
        assert!(queue.push(&[1u8; 5], true));
        assert!(queue.push(&[1u8; 5], false));
        assert!(!queue.push(&[1u8; 40], false));
        let [priority, bulk] = queue.stats();
        assert_eq!((priority.capacity, priority.high_water, priority.dropped), (16, 7, 0));
        assert_eq!((bulk.capacity, bulk.high_water, bulk.dropped), (32, 7, 1));
    }

    #[test]
    fn host_queue_sends_nothing_when_cleared_with_frames_queued() {
        let mut queue = queue::<1024, 4096>();
        assert!(queue.push(&[1u8; 10], false));
        assert!(queue.push(&[2u8; 10], true));
        queue.clear();
        assert!(chunk(&mut queue).is_empty());
        let [priority, bulk] = queue.stats();
        assert_eq!((priority.dropped, bulk.dropped), (0, 0));
    }

    #[test]
    fn host_queue_starts_next_chunk_with_terminator_when_cleared_mid_frame() {
        let mut queue = queue::<1024, 16384>();
        assert!(queue.push(&[7u8; 5000], false));
        assert_eq!(chunk(&mut queue).len(), HOST_CHUNK);
        queue.clear();
        assert!(queue.push(&[8u8; 10], true));
        let mut want = vec![0x00];
        want.extend_from_slice(&[8u8; 10]);
        assert_eq!(chunk(&mut queue), want);
        assert!(chunk(&mut queue).is_empty());
        let [priority, bulk] = queue.stats();
        assert_eq!((priority.dropped, bulk.dropped), (0, 0));
    }

    #[test]
    fn host_queue_sends_lone_terminator_when_cleared_mid_frame_and_nothing_follows() {
        let mut queue = queue::<1024, 16384>();
        assert!(queue.push(&[7u8; 5000], false));
        assert_eq!(chunk(&mut queue).len(), HOST_CHUNK);
        queue.clear();
        assert_eq!(chunk(&mut queue), [0x00]);
        assert!(chunk(&mut queue).is_empty());
    }

    #[test]
    fn host_queue_fills_short_slice_when_bluetooth_takes_less_than_a_chunk() {
        // The Bluetooth sink takes the stream a packet's room at a time, not a chunk at a time.
        let mut queue = queue::<1024, 16384>();
        assert!(queue.push(&[7u8; 300], false));
        let mut out = [0u8; 100];
        assert_eq!(queue.fill(&mut out), 100);
        let mut got = out.to_vec();
        // The priority frame waits for the bulk frame part-way out.
        assert!(queue.push(&[8u8; 30], true));
        loop {
            let n = queue.fill(&mut out);
            if n == 0 {
                break;
            }
            got.extend_from_slice(&out[..n]);
        }
        let mut want = vec![7u8; 300];
        want.extend_from_slice(&[8u8; 30]);
        assert_eq!(got, want);
        assert_eq!(queue.fill(&mut []), 0);
    }

    #[test]
    fn host_queue_starts_next_chunk_with_newline_when_terminator_is_set() {
        // A phone's text lines, one a record: a cut line ends at a `\n`.
        let mut queue = queue::<1024, 16384>();
        queue.set_terminator(b'\n');
        assert!(queue.push(b"WD:AP ts=1 bssid=02:00:5E:10:44:C0\n", false));
        let mut out = [0u8; 10];
        assert_eq!(queue.fill(&mut out), 10);
        queue.clear();
        assert!(queue.push(b"WD:CAPS\n", true));
        assert_eq!(chunk(&mut queue), b"\nWD:CAPS\n");
        assert!(chunk(&mut queue).is_empty());
    }

    #[test]
    fn host_queue_starts_next_chunk_with_zero_when_terminator_is_default() {
        let mut queue = queue::<1024, 16384>();
        assert!(queue.push(&[7u8; 30], false));
        let mut out = [0u8; 10];
        assert_eq!(queue.fill(&mut out), 10);
        queue.clear();
        assert!(queue.push(&[8u8; 3], false));
        assert_eq!(chunk(&mut queue), [0x00, 8, 8, 8]);
    }

    #[test]
    fn host_queue_keeps_bulk_under_limit_when_pushed_within() {
        let mut queue = queue::<1024, 4096>();
        for _ in 0..10 {
            // 102 bytes each with its prefix: two fit under 250.
            assert!(queue.push_bulk_within(&[5u8; 100], 250));
        }
        let [_, bulk] = queue.stats();
        assert_eq!(bulk.high_water, 204);
        assert_eq!(bulk.dropped, 8);
        assert_eq!(chunk(&mut queue), [5u8; 200]);
        assert!(!queue.push_bulk_within(&[5u8; 100], 101));
    }
}

#[test]
fn host_queue_classifies_message_when_deciding_priority() {
    use wartui_proto::{BridgeToHost, host_queue::is_priority};
    let log = BridgeToHost::Log { message: Default::default() };
    assert!(!is_priority(&log));
    let err = BridgeToHost::Error { message: Default::default() };
    assert!(is_priority(&err));
}

#[test]
fn host_queue_classifies_sd_formatted_as_priority_when_bridge_answers() {
    use wartui_proto::link::SdFormatOutcome;
    use wartui_proto::{BridgeToHost, host_queue::is_priority};
    // The answer to a command the operator is waiting on, as `PowerCycled` is.
    for outcome in [
        SdFormatOutcome::Done,
        SdFormatOutcome::NoCard,
        SdFormatOutcome::Busy,
        SdFormatOutcome::Failed,
    ] {
        assert!(is_priority(&BridgeToHost::SdFormatted { outcome }), "{outcome:?}");
    }
}

#[test]
fn host_queue_classifies_sd_file_answers_when_bridge_answers() {
    use wartui_proto::link::{SdDataBytes, SdFileOutcome};
    use wartui_proto::{BridgeToHost, host_queue::is_priority};
    // A listing and a read travel as bulk, in order with their data and out of the priority
    // ring's way; a delete's one answer is waited on, as `SdFormatted` is.
    let bulk = [
        BridgeToHost::SdFiles { files: heapless::Vec::new(), end: Some(SdFileOutcome::Done) },
        BridgeToHost::SdData { file: 1, offset: 0, bytes: SdDataBytes::new() },
        BridgeToHost::SdRead { file: 1, offset: 0, outcome: SdFileOutcome::Gone },
    ];
    for msg in &bulk {
        assert!(!is_priority(msg), "{msg:?}");
    }
    assert!(is_priority(&BridgeToHost::SdDeleted { file: 1, outcome: SdFileOutcome::Done }));
}

#[test]
fn host_queue_classifies_power_answers_as_priority_when_host_waits_on_them() {
    use wartui_proto::{BridgeToHost, host_queue::is_priority, link::PowerOutcome};
    let outcome = PowerOutcome::Done;
    let slot = wartui_proto::bus::Slot::new(0, 0).expect("A1");
    assert!(is_priority(&BridgeToHost::PowerCycled { slot, outcome }));
    assert!(is_priority(&BridgeToHost::NodesRestarted { outcome }));
}

#[test]
fn host_queue_reports_bulk_capacity_when_bulk_is_set() {
    let mut queue = HostQueueIn::<16, &'static mut [u8]>::with_bulk(&mut [][..]);
    assert_eq!(queue.bulk_capacity(), 0);
    assert!(!queue.push(&[1u8; 5], false));
    queue.set_bulk(vec![0; 64].leak());
    assert_eq!(queue.bulk_capacity(), 64);
}

#[test]
fn host_queue_reports_bulk_len_when_frames_are_queued_and_read() {
    let mut queue = wartui_proto::host_queue::HostQueue::<64, 64>::new();
    assert_eq!(queue.bulk_len(), 0);
    assert!(queue.push(&[1, 2, 0], false));
    assert!(queue.push(&[3, 0], true));
    assert_eq!(queue.bulk_len(), 2 + 3, "a frame and its length, and no priority frame");
    chunk(&mut queue);
    assert_eq!(queue.bulk_len(), 0);
}

#[test]
fn host_queue_classifies_bench_record_as_bulk_when_bridge_sends_one() {
    use wartui_proto::host_queue::is_priority;
    use wartui_proto::link::{BenchPad, BridgeToHost};

    let record = BridgeToHost::BenchRecord { run: 0, seq: 0, end: true, pad: BenchPad::new() };
    assert!(!is_priority(&record));
}
