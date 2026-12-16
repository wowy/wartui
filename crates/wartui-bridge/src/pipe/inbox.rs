//! The queue that holds Up's notifications for the link's driver, which every [`Radio`] adapter
//! hands them through.
//!
//! **The driver stops reading for seconds at a time.** It reads nothing while a write waits for its
//! answer, up to [`WRITE_WITHIN`], or while the engine's queue is full, which has no limit. An
//! adapter holds what arrives meanwhile, in order ([`Radio`]'s contract).
//!
//! **The queue is fixed, and a full one ends the link.** An unbounded one would grow for as long as
//! the engine stalls. Dropping a notification would lose bytes with no sign of it, and Up is a byte
//! stream, so one lost cuts a frame or more. Ending the link gives the operator a reason,
//! [`FELL_BEHIND`], behind everything queued before it, and the driver reconnects. That last item,
//! or the link's own drop, has a slot of its own, reserved as the queue is made, so it always fits.
//!
//! **Nothing here waits.** [`Inbox::notified`] is called where waiting is not allowed: a phone's
//! callback thread, under a lock, and the Pager's receive loop, which loses packets when it stops.
//!
//! **[`QUEUE`] outlasts the longest wait for a write.** The fastest link measured, `PEAK_RATE`, is
//! about 640 notifications of 244 bytes a second, so 4,096 are about 6.4 s, against the 5 s after
//! which the driver ends the link itself. Full, the queue holds about 1.2 MB, allocated as it
//! fills. The Pager, with far less memory than a desktop, takes the same bound: a stall that fills
//! it ends the link either way.
//!
//! **An inbox dropped untold just ends the stream.** An adapter that knows why the link went says
//! so through [`Inbox::dropped`] first; one replaced by a new subscription has nothing to say.
//!
//! [`Radio`]: super::Radio
//! [`FELL_BEHIND`]: crate::reasons::FELL_BEHIND

use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{self, OwnedPermit, Sender};
use wartui_proto::ble::ATT_MTU;

use super::{Incoming, RadioError, RadioErrorKind};
use crate::ble::WRITE_WITHIN;
use crate::reasons::FELL_BEHIND;

/// How many notifications wait for the driver before the link ends.
pub const QUEUE: usize = 4096;

/// The fastest the device has sent to a host over Bluetooth, in bytes a second: 155.8 KB/s
/// (`docs/ble-host-link-findings.md` § "The packet pool at 251").
const PEAK_RATE: usize = 155_800;

const _: () = assert!(
    QUEUE * (ATT_MTU as usize - 3) >= PEAK_RATE * WRITE_WITHIN.as_secs() as usize,
    "the queue fills while a write may still be answered"
);

/// An inbox that holds up to `capacity` notifications, and the stream the driver reads them from.
/// The stream ends after the inbox's last item, or once the inbox is dropped.
pub fn inbox(capacity: usize) -> (Inbox, BoxStream<'static, Incoming>) {
    let (tx, mut rx) = mpsc::channel(capacity + 1);
    let last = tx.clone().try_reserve_owned().expect("a new channel has a slot free");
    let inbox = Inbox { open: Some(Open { tx, last }), capacity, most: 0 };
    (inbox, stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed())
}

/// The adapter's end of one subscription. No call waits.
#[derive(Debug)]
pub struct Inbox {
    /// Gone once the stream has its last item or its reader has gone.
    open: Option<Open>,
    capacity: usize,
    most: usize,
}

#[derive(Debug)]
struct Open {
    tx: Sender<Incoming>,
    /// The reserved slot, for the last item.
    last: OwnedPermit<Incoming>,
}

impl Inbox {
    /// Queue one notification's value. With the queue full, the stream ends with
    /// [`FELL_BEHIND`](crate::reasons::FELL_BEHIND) behind those held, and this value is lost.
    /// After the end, or once the stream's reader has gone, the value is ignored. Returns whether
    /// the inbox still takes notifications.
    pub fn notified(&mut self, bytes: Vec<u8>) -> bool {
        let Some(open) = &self.open else { return false };
        match open.tx.try_send(Incoming::Notified(bytes)) {
            Ok(()) => {
                // `last` holds its slot throughout, so the rest are the notifications'.
                self.most = self.most.max(self.capacity - open.tx.capacity());
                true
            }
            Err(TrySendError::Full(_)) => {
                self.dropped(RadioError::new(RadioErrorKind::Other, FELL_BEHIND));
                false
            }
            Err(TrySendError::Closed(_)) => {
                self.open = None;
                false
            }
        }
    }

    /// End the stream with the link's drop, behind the notifications held. Only the first end
    /// counts: a later one is ignored.
    pub fn dropped(&mut self, error: RadioError) {
        if let Some(Open { last, .. }) = self.open.take() {
            // Its sender goes with it, and `tx` with `open`, which ends the stream after the drop.
            drop(last.send(Incoming::Dropped(error)));
        }
    }

    /// Resolves once the stream's reader has gone, or at once after the stream's last item.
    pub async fn closed(&self) {
        if let Some(open) = &self.open {
            open.tx.closed().await;
        }
    }

    /// The most notifications ever held at once.
    #[must_use]
    pub fn queued_at_most(&self) -> usize {
        self.most
    }
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt as _;
    use futures_util::stream::BoxStream;

    use super::{Incoming, RadioError, RadioErrorKind, inbox};
    use crate::reasons::FELL_BEHIND;

    const CAPACITY: usize = 4;

    fn gone() -> RadioError {
        RadioError::new(RadioErrorKind::Disconnected, "the device disconnected")
    }

    fn behind() -> Incoming {
        Incoming::Dropped(RadioError::new(RadioErrorKind::Other, FELL_BEHIND))
    }

    fn notifications(count: usize) -> Vec<Incoming> {
        (0..count).map(|n| Incoming::Notified(vec![n as u8])).collect()
    }

    /// Everything `incoming` yields until it ends.
    async fn read_out(incoming: BoxStream<'static, Incoming>) -> Vec<Incoming> {
        let all = tokio::time::timeout(std::time::Duration::from_secs(5), incoming.collect());
        all.await.expect("the stream ends")
    }

    #[tokio::test]
    async fn inbox_ends_with_fell_behind_after_held_notifications_when_capacity_is_exceeded() {
        let (mut inbox, incoming) = inbox(CAPACITY);
        for n in 0..CAPACITY {
            assert!(inbox.notified(vec![n as u8]), "notification {n} fits");
        }
        // The one that finds the queue full is lost, and the reason comes behind the rest.
        assert!(!inbox.notified(vec![0xFF]));
        let mut want = notifications(CAPACITY);
        want.push(behind());
        assert_eq!(read_out(incoming).await, want);
    }

    #[tokio::test]
    async fn inbox_yields_drop_after_held_notifications_when_link_drops() {
        let (mut inbox, incoming) = inbox(CAPACITY);
        inbox.notified(vec![0]);
        inbox.notified(vec![1]);
        inbox.dropped(gone());
        let mut want = notifications(2);
        want.push(Incoming::Dropped(gone()));
        // The stream ends though `inbox` lives.
        assert_eq!(read_out(incoming).await, want);
    }

    #[tokio::test]
    async fn inbox_ignores_calls_when_stream_has_ended() {
        let (mut inbox, incoming) = inbox(CAPACITY);
        inbox.dropped(gone());
        assert!(!inbox.notified(vec![0]));
        inbox.dropped(RadioError::new(RadioErrorKind::Other, "a second drop"));
        // A closed inbox resolves at once, so a reader of it never hangs.
        inbox.closed().await;
        assert_eq!(read_out(incoming).await, [Incoming::Dropped(gone())]);
    }

    #[tokio::test]
    async fn inbox_ignores_notification_when_reader_has_gone() {
        let (mut inbox, incoming) = inbox(CAPACITY);
        drop(incoming);
        inbox.closed().await;
        assert!(!inbox.notified(vec![0]));
    }

    #[tokio::test]
    async fn inbox_ends_stream_without_drop_when_dropped_untold() {
        let (mut inbox, incoming) = inbox(CAPACITY);
        inbox.notified(vec![0]);
        drop(inbox);
        assert_eq!(read_out(incoming).await, notifications(1));
    }

    #[tokio::test]
    async fn inbox_counts_most_queued_when_reader_catches_up() {
        let (mut inbox, mut incoming) = inbox(CAPACITY);
        for n in 0..3 {
            inbox.notified(vec![n]);
        }
        for _ in 0..3 {
            incoming.next().await;
        }
        inbox.notified(vec![3]);
        // The peak, not the count now held.
        assert_eq!(inbox.queued_at_most(), 3);
    }
}
