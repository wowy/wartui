//! The task between btleplug's streams and the link's driver.
//!
//! **btleplug drops what is read late, and tells its reader nothing.** On macOS it hands
//! notifications over through a broadcast channel of 256 slots. A reader that falls behind loses the
//! oldest, and the stream logs a warning with the count and carries on. Up is a byte stream, so one
//! lost notification cuts a frame or more, and wartui's rule is that a full queue ends the link
//! rather than leave a gap. The driver reads nothing while a write waits for its answer, up to
//! [`WRITE_WITHIN`], or while the engine's queue is full, and 256 notifications are about 0.4 s of a
//! full link. So a task of its own reads both streams, from before the subscription is asked for,
//! into an [`Inbox`], and the driver reads from that. On Linux both streams wait in unbounded queues
//! under btleplug, and come through this one too. The inbox's bound, its reserved last slot and
//! [`QUEUE`]'s size are `wartui_bridge::pipe`'s (`inbox.rs`).
//!
//! **A notification ready beside the drop goes first**, as the adapter contract asks, so the task
//! polls the notifications before the adapter's events.
//!
//! **The adapter's events are read here too**, since they sit in 1,024 slots of their own, where
//! later events push a disconnect out. That loss would cost only time: the driver asks every 2 s
//! whether the link is up.
//!
//! **What this cannot reach:** btleplug's own task forwards every notification waiting for it
//! without yielding. If it forwards more than 256 before this task runs, the oldest are lost. They
//! show as btleplug's warning in the log, and as garbled frames or gaps in the batches.
//!
//! [`WRITE_WITHIN`]: wartui_bridge::ble::WRITE_WITHIN
//! [`QUEUE`]: wartui_bridge::pipe::QUEUE

use std::pin::pin;

use futures_util::stream::BoxStream;
use futures_util::{Stream, StreamExt as _};
use wartui_bridge::pipe::{self, Inbox, Incoming, RadioError};

/// What a subscription carries: `values`, Up's notifications, then the first of `drops`, the link's
/// drop. A task reads both from now on into an inbox of `capacity` notifications. The stream ends
/// when `values` does, and dropping it ends the task.
pub(super) fn queued(
    values: impl Stream<Item = Vec<u8>> + Send + 'static,
    drops: impl Stream<Item = RadioError> + Send + 'static,
    capacity: usize,
) -> BoxStream<'static, Incoming> {
    let (inbox, incoming) = pipe::inbox(capacity);
    tokio::spawn(async move {
        let queued_at_most = drain(values, drops, inbox).await;
        tracing::debug!(queued_at_most, "stopped reading Bluetooth notifications");
    });
    incoming
}

/// Move `values` into `inbox` until they end, the link drops, the inbox fills or its reader goes.
/// Returns the most notifications ever queued.
async fn drain(
    values: impl Stream<Item = Vec<u8>>,
    drops: impl Stream<Item = RadioError>,
    mut inbox: Inbox,
) -> usize {
    let (mut values, mut drops) = (pin!(values), pin!(drops));
    loop {
        tokio::select! {
            // A notification ready beside the drop goes first.
            biased;
            () = inbox.closed() => break,
            value = values.next() => {
                let Some(value) = value else { break };
                if !inbox.notified(value) {
                    break;
                }
            }
            error = drops.next() => {
                // With nothing left to report a drop, the stream ends as the notifications' end
                // ends it.
                if let Some(error) = error {
                    inbox.dropped(error);
                }
                break;
            }
        }
    }
    inbox.queued_at_most()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use futures_util::future::BoxFuture;
    use futures_util::stream::{self, BoxStream};
    use futures_util::{FutureExt as _, Stream, StreamExt as _};
    use tokio::sync::{broadcast, watch};
    use tokio::time::Instant;
    use tokio_stream::wrappers::BroadcastStream;
    use wartui_bridge::ble::{BleTransport, WRITE_WITHIN};
    use wartui_bridge::pipe::{
        Connected, Connection, Incoming, QUEUE, Radio, RadioError, RadioErrorKind, RadioTraits,
        Recalled, Sighting, WriteKind,
    };
    use wartui_bridge::reasons::FELL_BEHIND;
    use wartui_bridge::{DisconnectCause, LinkEvent, LinkHandle};
    use wartui_proto::ble::ATT_MTU;
    use wartui_proto::bus::NodeBoard;
    use wartui_proto::link::{
        BRIDGE_VERSION, BridgeToHost, FrameAccumulator, HostToBridge, LogStr, LoopPhase, MAX_FRAME,
        Ready, ReadyCore, ReadyRest, ShortStr, Trial, decode_host_frame, encode_frame,
    };
    use wartui_proto::mac::Mac;
    use wartui_proto::reset::ResetCause;

    use super::queued;

    /// The slots in btleplug's broadcast channel of notifications.
    const BTLEPLUG_SLOTS: usize = 256;
    /// The slots in its channel of adapter events.
    const BTLEPLUG_EVENT_SLOTS: usize = 1024;

    const PEER: &str = "peer";
    const MAC: Mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];

    /// A broadcast channel read as btleplug reads its own: lag is filtered out, and only logged.
    fn lossy<T: Clone + Send + 'static>(
        sender: &broadcast::Sender<T>,
    ) -> impl Stream<Item = T> + Send + 'static + use<T> {
        BroadcastStream::new(sender.subscribe()).filter_map(|x| async move { x.ok() })
    }

    /// A bridge in range and the radio that reaches it, with btleplug's channel between them. It
    /// answers each `Identify` with a `Ready`.
    #[derive(Debug)]
    struct Fake {
        notifications: broadcast::Sender<Vec<u8>>,
        /// The capacity each subscription's queue is given.
        capacity: usize,
        /// Whether a write of anything but an `Identify` waits for its answer.
        held: watch::Sender<bool>,
        /// The host frames it decoded, `Identify` aside.
        commands: Mutex<Vec<HostToBridge>>,
        booted: Instant,
    }

    #[derive(Debug, Clone)]
    struct FakeRadio(Arc<Fake>);

    impl FakeRadio {
        fn new(capacity: usize) -> Self {
            Self(Arc::new(Fake {
                notifications: broadcast::channel(BTLEPLUG_SLOTS).0,
                capacity,
                held: watch::channel(false).0,
                commands: Mutex::new(Vec::new()),
                booted: Instant::now(),
            }))
        }

        fn commands(&self) -> Vec<HostToBridge> {
            self.0.commands.lock().unwrap_or_else(PoisonError::into_inner).clone()
        }

        /// Send one notification, then let every task run until it waits. CoreBluetooth's reach
        /// btleplug one at a time, about 1.6 ms apart at the link's fullest.
        async fn notify(&self, value: &[u8]) {
            self.0.notifications.send(value.to_vec()).expect("subscribed");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    impl Radio for FakeRadio {
        fn traits(&self) -> RadioTraits {
            RadioTraits { pairs_on_connect: true, macos: true }
        }

        fn recall<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Option<Recalled>, RadioError>> {
            async { Ok(None) }.boxed()
        }

        fn scan(&self) -> BoxFuture<'_, Result<BoxStream<'static, Sighting>, RadioError>> {
            let heard = Sighting {
                peer: PEER.to_owned(),
                octets: [MAC[4], MAC[5]],
                name: None,
                live: true,
            };
            async { Ok(stream::iter([heard]).chain(stream::pending()).boxed()) }.boxed()
        }

        fn stop_scan(&self) -> BoxFuture<'_, ()> {
            async {}.boxed()
        }

        fn known(&self) -> BoxFuture<'_, Result<Vec<Sighting>, RadioError>> {
            async { Ok(Vec::new()) }.boxed()
        }

        fn connect<'a>(
            &'a self,
            _: &'a str,
            _: bool,
        ) -> BoxFuture<'a, Result<Connected, RadioError>> {
            async { Ok(Connected { connection: Box::new(self.clone()), made: true }) }.boxed()
        }

        fn abandon<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
            async {}.boxed()
        }
    }

    impl Connection for FakeRadio {
        fn discover(&mut self) -> BoxFuture<'_, Result<(), RadioError>> {
            async { Ok(()) }.boxed()
        }

        fn subscribe(&mut self) -> BoxFuture<'_, Result<BoxStream<'static, Incoming>, RadioError>> {
            let values = lossy(&self.0.notifications);
            let incoming = queued(values, stream::pending(), self.0.capacity);
            async { Ok(incoming) }.boxed()
        }

        fn mtu(&self) -> u16 {
            ATT_MTU
        }

        fn write<'a>(
            &'a mut self,
            bytes: &'a [u8],
            _: WriteKind,
        ) -> BoxFuture<'a, Result<(), RadioError>> {
            async move {
                // Each test's command fits one write, so no frame spans two.
                let mut acc = FrameAccumulator::<MAX_FRAME>::new();
                for &byte in bytes {
                    match acc.push(byte).and_then(|frame| decode_host_frame(frame).ok().flatten()) {
                        None => {}
                        Some(HostToBridge::Identify) => {
                            let _ = self.0.notifications.send(ready(self.0.booted));
                        }
                        Some(cmd) => {
                            let mut held = self.0.held.subscribe();
                            let commands = &self.0.commands;
                            commands.lock().unwrap_or_else(PoisonError::into_inner).push(cmd);
                            let _ = held.wait_for(|held| !held).await;
                        }
                    }
                }
                Ok(())
            }
            .boxed()
        }

        fn is_connected(&self) -> BoxFuture<'_, bool> {
            async { true }.boxed()
        }

        fn close(self: Box<Self>, _: bool) -> BoxFuture<'static, ()> {
            async {}.boxed()
        }
    }

    fn frame(msg: &BridgeToHost) -> Vec<u8> {
        let mut buf = [0; MAX_FRAME];
        let len = encode_frame(msg, &mut buf).expect("the message fits a frame");
        buf[..len].to_vec()
    }

    /// A `Ready` from the bridge that booted at `booted`. Its uptime follows the clock, so two
    /// answers read as one life.
    fn ready(booted: Instant) -> Vec<u8> {
        frame(&BridgeToHost::Ready(Ready {
            core: ReadyCore {
                mac: MAC,
                image: [0; 32],
                version: BRIDGE_VERSION,
                trial: Trial::Settled,
                uptime_ms: u32::try_from(booted.elapsed().as_millis()).unwrap_or(u32::MAX),
            },
            rest: Some(ReadyRest {
                fw_version: ShortStr::new(),
                reset_cause: ResetCause::PowerOn,
                last_phase: LoopPhase::Unknown,
                node_board: NodeBoard::NoCarrier,
                radio: None,
            }),
        }))
    }

    /// `count` messages, each with its number.
    fn numbered(count: usize) -> Vec<BridgeToHost> {
        (0..count)
            .map(|n| {
                let message = LogStr::try_from(format!("record {n}").as_str()).expect("fits");
                BridgeToHost::Error { message }
            })
            .collect()
    }

    async fn next(handle: &mut LinkHandle) -> LinkEvent {
        let event = tokio::time::timeout(Duration::from_secs(60), handle.recv()).await;
        event.expect("an event in time").expect("the link is up")
    }

    /// A link over `fake`, connected, whose driver waits on the answer to a write.
    async fn stalled(fake: &FakeRadio) -> LinkHandle {
        let mut handle = BleTransport::new(Arc::new(fake.clone())).start().expect("started");
        let first = next(&mut handle).await;
        assert!(matches!(first, LinkEvent::Connected(_)), "{first:?}");
        fake.0.held.send_replace(true);
        handle.send_bulk(HostToBridge::GetStatus).expect("queued");
        while fake.commands().is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        handle
    }

    #[tokio::test(start_paused = true)]
    async fn ble_incoming_delivers_every_byte_when_driver_stalls_past_what_btleplug_holds() {
        let fake = FakeRadio::new(QUEUE);
        let mut handle = stalled(&fake).await;

        // Frames span notifications, as the C6 cuts them, so one lost breaks two frames or more.
        let sent = numbered(9000);
        let bytes: Vec<u8> = sent.iter().flat_map(frame).collect();
        let notifications = bytes.chunks(179);
        assert!(notifications.len() > 2 * BTLEPLUG_SLOTS, "{}", notifications.len());
        assert!(notifications.len() <= QUEUE, "{}", notifications.len());
        let stalled_at = Instant::now();
        for value in notifications {
            fake.notify(value).await;
        }
        assert!(stalled_at.elapsed() < WRITE_WITHIN, "the driver has not given the write up");
        fake.0.held.send_replace(false);

        let mut heard = Vec::new();
        while let Ok(event) = tokio::time::timeout(Duration::from_secs(1), handle.recv()).await {
            heard.push(event.expect("the link is up"));
        }
        let messages = heard.iter().filter(|event| matches!(event, LinkEvent::Message(_))).count();
        assert_eq!(messages, sent.len(), "messages that arrived, of those sent");
        let sent: Vec<LinkEvent> = sent.into_iter().map(LinkEvent::Message).collect();
        assert!(heard == sent, "every message in order, with no garbled frame and no disconnect");
    }

    #[tokio::test(start_paused = true)]
    async fn ble_link_reports_reason_and_reconnects_when_queue_fills() {
        const CAPACITY: usize = 8;
        let fake = FakeRadio::new(CAPACITY);
        let mut handle = stalled(&fake).await;

        let mut sent = numbered(CAPACITY + 1);
        for msg in &sent {
            fake.notify(&frame(msg)).await;
        }
        fake.0.held.send_replace(false);

        // The one that found the queue full is lost, and the reason comes behind the rest.
        sent.pop();
        for msg in sent {
            assert_eq!(next(&mut handle).await, LinkEvent::Message(msg));
        }
        let (reason, cause) = (FELL_BEHIND.to_owned(), DisconnectCause::Other);
        assert_eq!(next(&mut handle).await, LinkEvent::Disconnected { reason, cause });
        let again = next(&mut handle).await;
        assert!(matches!(again, LinkEvent::Connected(_)), "{again:?}");
    }

    /// The link's drop, as the adapter reports it.
    fn gone() -> RadioError {
        RadioError::new(RadioErrorKind::Disconnected, "the device disconnected")
    }

    /// Everything `incoming` yields until it ends.
    async fn read_out(incoming: BoxStream<'static, Incoming>) -> Vec<Incoming> {
        let all = tokio::time::timeout(Duration::from_secs(60), incoming.collect()).await;
        all.expect("the stream ends")
    }

    #[tokio::test(start_paused = true)]
    async fn ble_incoming_yields_queued_notifications_before_drop_when_link_drops() {
        // All ready on the task's first poll, so only the order it reads them in decides.
        let values = stream::iter([vec![1], vec![2], vec![3]]).chain(stream::pending());
        let incoming = queued(values, stream::iter([gone()]), QUEUE);

        let want = [
            Incoming::Notified(vec![1]),
            Incoming::Notified(vec![2]),
            Incoming::Notified(vec![3]),
            Incoming::Dropped(gone()),
        ];
        assert_eq!(read_out(incoming).await, want);
    }

    #[tokio::test(start_paused = true)]
    async fn ble_incoming_reports_drop_when_more_events_follow_it_than_btleplug_holds() {
        // The adapter's events: the drop, or any other, `None`, such as a neighbor's advertisement.
        let (events, _) = broadcast::channel(BTLEPLUG_EVENT_SLOTS);
        let drops = lossy(&events).filter_map(|event| async move { event });
        let incoming = queued(stream::pending(), drops, QUEUE);

        // The driver reads nothing meanwhile, so enough events follow to push the drop out.
        let others = std::iter::repeat_n(None, 2 * BTLEPLUG_EVENT_SLOTS);
        for event in std::iter::once(Some(gone())).chain(others) {
            // The task stops listening once it has the drop.
            let _ = events.send(event);
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(read_out(incoming).await, [Incoming::Dropped(gone())]);
    }

    #[tokio::test(start_paused = true)]
    async fn ble_incoming_stops_reading_when_stream_is_dropped() {
        // A task that outlived its connection would hold btleplug's channel for the whole run.
        let (notifications, _) = broadcast::channel::<Vec<u8>>(BTLEPLUG_SLOTS);
        let incoming = queued(lossy(&notifications), stream::pending(), QUEUE);
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(notifications.receiver_count(), 1);

        drop(incoming);
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(notifications.receiver_count(), 0);
    }
}
