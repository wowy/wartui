//! What a USB Bluetooth adapter's descriptors and byte streams mean, as plain functions and a
//! state machine tested on every host. `adapter.rs` does the I/O.
//!
//! **MediaTek's ACL goes to the second bulk-out endpoint.** Its first, `0x01`, is a command pipe:
//! ACL sent there is answered as an unknown command or not at all. The kernel's btusb sends ACL to
//! the first, which is why BlueZ carries no data on the WiFi Pineapple Pager
//! (`docs/pager-findings.md` § "Bluetooth from the Pager — the ACL endpoint, 2026-12-10").
//!
//! **A packet ends where its HCI header says**, not at a short transfer. A packet whose length is
//! a multiple of the endpoint's packet size ends in a full one, so nothing short follows it.
//!
//! **Nothing reaches the host before its own reset is answered** ([`Intake`]). A controller left
//! by a killed process keeps that process's connection and sends its data at once. A host stack
//! knows no such connection, and TrouBLE 0.8 aborts on it, because its receive loop runs before
//! its own reset completes. `HCI_Reset` ends every connection, and it is the first command a host
//! sends, so its Command Complete is where the new host's stream begins.
//!
//! **A read that fails ends the stream until the next reset.** Part of a packet is lost with it, so
//! what follows cannot be told from a header. The gate closes, as for a new host.
//!
//! **A connection's data comes before its end.** The two streams are separate endpoints, and events
//! are read first, so a Disconnection Complete would pass data that arrived before it, which a host
//! stack then discards. [`Intake::takes_acl_first`] says when the waiting ACL goes in first.

use std::collections::VecDeque;

use crate::{DIRECTION_IN, EndpointInfo, EndpointKind, InterfaceInfo};

/// MediaTek's USB vendor ID.
pub const VENDOR_MEDIATEK: u16 = 0x0e8d;

/// The interface class, subclass and protocol of a Bluetooth HCI interface.
pub const CLASS_BLUETOOTH: (u8, u8, u8) = (0xe0, 0x01, 0x01);

/// The opcode of `HCI_Reset`.
pub const OPCODE_RESET: u16 = 0x0c03;

/// `HCI_Reset` as a whole command packet.
pub const RESET: [u8; 3] = [0x03, 0x0c, 0x00];

/// The event code of Disconnection Complete.
const EVENT_DISCONNECTION_COMPLETE: u8 = 0x05;

/// The event code of Command Complete.
const EVENT_COMMAND_COMPLETE: u8 = 0x0e;

/// The most data one ACL packet may carry, as the kernel's `HCI_MAX_ACL_SIZE`. The largest a
/// BR/EDR link carries is 1021 bytes, so a longer claim is a stream read out of step.
pub const ACL_DATA_MAX: usize = 1024;

/// Where a Bluetooth adapter's HCI is: the interface to claim and its endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The interface.
    pub interface: u8,
    /// The interrupt IN endpoint that carries events.
    pub events: u8,
    /// The bulk IN endpoint that carries ACL from the controller.
    pub acl_in: u8,
    /// The bulk OUT endpoint that carries ACL to the controller.
    pub acl_out: u8,
}

/// Why a device is not one [`choose`] can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    /// No interface of [`CLASS_BLUETOOTH`].
    #[error("not a Bluetooth adapter: no HCI interface")]
    NoInterface,
    /// The interface lacks an endpoint.
    #[error("the Bluetooth adapter's interface {interface} has no {endpoint} endpoint")]
    NoEndpoint {
        /// The interface's number.
        interface: u8,
        /// The endpoint's type and direction.
        endpoint: &'static str,
    },
}

/// The [`Layout`] of the adapter with USB vendor ID `vendor` and `interfaces`: the first Bluetooth
/// interface's first interrupt IN, first bulk IN, and for ACL out the second bulk OUT when the
/// vendor is MediaTek and there are two, else the first (`//!`).
///
/// # Errors
/// [`LayoutError`] naming what the device lacks.
pub fn choose(vendor: u16, interfaces: &[InterfaceInfo]) -> Result<Layout, LayoutError> {
    let hci = interfaces
        .iter()
        .find(|i| i.alternate == 0 && (i.class, i.subclass, i.protocol) == CLASS_BLUETOOTH)
        .ok_or(LayoutError::NoInterface)?;
    let of = |kind: EndpointKind, inward: bool| {
        hci.endpoints
            .iter()
            .filter(move |e: &&EndpointInfo| {
                e.kind == kind && (e.address & DIRECTION_IN != 0) == inward
            })
            .map(|e| e.address)
    };
    let missing = |endpoint| LayoutError::NoEndpoint { interface: hci.number, endpoint };
    let mut bulk_out = of(EndpointKind::Bulk, false);
    let first_out = bulk_out.next().ok_or_else(|| missing("bulk OUT"))?;
    let acl_out = match bulk_out.next() {
        Some(second) if vendor == VENDOR_MEDIATEK => second,
        _ => first_out,
    };
    Ok(Layout {
        interface: hci.number,
        events: of(EndpointKind::Interrupt, true).next().ok_or_else(|| missing("interrupt IN"))?,
        acl_in: of(EndpointKind::Bulk, true).next().ok_or_else(|| missing("bulk IN"))?,
        acl_out,
    })
}

/// Which of the controller's two streams a transfer or a packet belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pipe {
    /// Events, on the interrupt endpoint.
    Event,
    /// ACL data, on the bulk endpoint.
    Acl,
}

impl Pipe {
    /// The length of a packet's header, its length field included.
    const fn header_len(self) -> usize {
        match self {
            Self::Event => 2,
            Self::Acl => 4,
        }
    }
}

/// One whole HCI packet from the controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// Its stream.
    pub pipe: Pipe,
    /// Its bytes, header included, with no packet indicator.
    pub bytes: Vec<u8>,
}

/// An ACL header that claims more than [`ACL_DATA_MAX`] bytes: the stream is read out of step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the controller's ACL stream is out of step: a packet claims {claimed} bytes of data")]
pub struct Desynchronized {
    /// The length the header claims.
    pub claimed: usize,
}

/// Reassembles the controller's transfers into HCI packets, behind the reset gate.
///
/// **The gate.** It starts closed, and yields nothing until the Command Complete for `HCI_Reset`
/// with status 0. It then yields that event and everything that begins after it. So the host must
/// send `HCI_Reset` first, or it reads nothing. [`Intake::dropped`] counts what the gate held back.
///
/// **A killed process may have read half an event**, whose other half is then the first thing the
/// endpoint sends. Read as a header, that tail would claim bytes that never come and swallow the
/// answer. So while the gate is closed, a transfer that starts with the answer is taken as the
/// answer, whatever was pending: the event fits the smallest USB packet. An ACL packet in hand is
/// forgotten as the gate opens, since the rest of it may never come, and the new connection's data
/// would fill it.
#[derive(Debug, Default)]
pub struct Intake {
    /// The event being read, in full or in part.
    event: Vec<u8>,
    /// The ACL packet being read, in full or in part.
    acl: Vec<u8>,
    /// The whole packets, in the order they ended.
    ready: VecDeque<Packet>,
    open: bool,
    dropped: u64,
}

impl Intake {
    /// Nothing read yet, and the gate closed.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the gate is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The packets dropped at the closed gate, or as it closed, parts of packets among them.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Close the gate until the next reset is answered, and drop what is in hand and what is queued.
    pub fn close(&mut self) {
        self.open = false;
        self.dropped += self.ready.len() as u64;
        self.ready.clear();
        self.forget(Pipe::Event);
        self.forget(Pipe::Acl);
    }

    /// Whether the ACL transfers that have completed must be fed before `event`, the next event
    /// transfer. With the gate closed they must, since `event` may open it and they came before. With
    /// it open, they must when `event` starts a Disconnection Complete.
    #[must_use]
    pub fn takes_acl_first(&self, event: &[u8]) -> bool {
        !self.open
            || (self.event.is_empty() && event.first() == Some(&EVENT_DISCONNECTION_COMPLETE))
    }

    /// Take one completed transfer's bytes from `pipe`.
    ///
    /// # Errors
    /// [`Desynchronized`], which closes the gate. With the gate closed already it is only counted,
    /// since what arrives there belongs to no one.
    pub fn feed(&mut self, pipe: Pipe, mut transfer: &[u8]) -> Result<(), Desynchronized> {
        if pipe == Pipe::Event && !self.open && is_reset_complete(transfer) {
            self.forget(pipe);
        }
        while !transfer.is_empty() {
            let header_len = pipe.header_len();
            let hand = self.hand(pipe);
            let Some(end) = packet_len(pipe, hand) else {
                take(hand, &mut transfer, header_len);
                // A header that claims no data is already a whole packet.
                if packet_len(pipe, hand) == Some(header_len) {
                    self.finish(pipe);
                }
                continue;
            };
            let claimed = end - header_len;
            if pipe == Pipe::Acl && claimed > ACL_DATA_MAX {
                let open = self.open;
                self.close();
                return if open { Err(Desynchronized { claimed }) } else { Ok(()) };
            }
            take(hand, &mut transfer, end);
            if hand.len() == end {
                self.finish(pipe);
            }
        }
        Ok(())
    }

    /// The next whole packet.
    pub fn next_packet(&mut self) -> Option<Packet> {
        self.ready.pop_front()
    }

    /// The packet in hand on `pipe`.
    fn hand(&mut self, pipe: Pipe) -> &mut Vec<u8> {
        match pipe {
            Pipe::Event => &mut self.event,
            Pipe::Acl => &mut self.acl,
        }
    }

    /// Drop the packet in hand on `pipe`, if there is one.
    fn forget(&mut self, pipe: Pipe) {
        if !std::mem::take(self.hand(pipe)).is_empty() {
            self.dropped += 1;
        }
    }

    /// Queue the packet in hand on `pipe`, or drop it at the gate.
    fn finish(&mut self, pipe: Pipe) {
        if !self.open && pipe == Pipe::Event && is_reset_complete(&self.event) {
            self.open = true;
            self.forget(Pipe::Acl);
        }
        if self.open {
            let bytes = std::mem::take(self.hand(pipe));
            self.ready.push_back(Packet { pipe, bytes });
        } else {
            self.forget(pipe);
        }
    }
}

/// Move bytes from the front of `transfer` until `partial` holds `len`.
fn take(partial: &mut Vec<u8>, transfer: &mut &[u8], len: usize) {
    let (now, rest) = transfer.split_at(transfer.len().min(len.saturating_sub(partial.len())));
    partial.extend_from_slice(now);
    *transfer = rest;
}

/// The whole length of the packet that starts with `bytes`, once its header is there.
fn packet_len(pipe: Pipe, bytes: &[u8]) -> Option<usize> {
    let data = match (pipe, bytes) {
        (Pipe::Event, &[_, len, ..]) => usize::from(len),
        (Pipe::Acl, &[_, _, low, high, ..]) => usize::from(u16::from_le_bytes([low, high])),
        _ => return None,
    };
    Some(pipe.header_len() + data)
}

/// Whether `bytes` start with a Command Complete for `HCI_Reset` with status 0.
fn is_reset_complete(bytes: &[u8]) -> bool {
    let [low, high] = OPCODE_RESET.to_le_bytes();
    // Code, length, the commands the host may send, the opcode, the status.
    matches!(bytes, &[EVENT_COMMAND_COMPLETE, 4, _, l, h, 0, ..] if l == low && h == high)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESET_COMPLETE: [u8; 6] = [0x0e, 0x04, 0x01, 0x03, 0x0c, 0x00];

    fn endpoint(address: u8, kind: EndpointKind) -> EndpointInfo {
        EndpointInfo { address, kind }
    }

    fn bluetooth(endpoints: Vec<EndpointInfo>) -> InterfaceInfo {
        let (class, subclass, protocol) = CLASS_BLUETOOTH;
        InterfaceInfo { number: 0, alternate: 0, class, subclass, protocol, endpoints }
    }

    /// The Pager's MT7921U, in the order its descriptors list.
    fn pager() -> Vec<InterfaceInfo> {
        use EndpointKind::{Bulk, Interrupt, Other};
        let mut isochronous = bluetooth(vec![endpoint(0x83, Other), endpoint(0x03, Other)]);
        isochronous.number = 1;
        vec![
            bluetooth(vec![
                endpoint(0x81, Interrupt),
                endpoint(0x01, Bulk),
                endpoint(0x82, Bulk),
                endpoint(0x02, Bulk),
                endpoint(0x8f, Interrupt),
            ]),
            isochronous,
        ]
    }

    /// An adapter with one endpoint of each kind.
    fn plain() -> Vec<InterfaceInfo> {
        vec![bluetooth(vec![
            endpoint(0x81, EndpointKind::Interrupt),
            endpoint(0x02, EndpointKind::Bulk),
            endpoint(0x82, EndpointKind::Bulk),
        ])]
    }

    #[test]
    fn hci_layout_takes_second_bulk_out_when_vendor_is_mediatek() {
        assert_eq!(
            choose(VENDOR_MEDIATEK, &pager()),
            Ok(Layout { interface: 0, events: 0x81, acl_in: 0x82, acl_out: 0x02 })
        );
    }

    #[test]
    fn hci_layout_takes_first_bulk_out_when_vendor_is_not_mediatek() {
        assert_eq!(choose(0x0a12, &pager()).unwrap().acl_out, 0x01);
    }

    #[test]
    fn hci_layout_takes_only_bulk_out_when_there_is_one() {
        for vendor in [VENDOR_MEDIATEK, 0x0a12] {
            assert_eq!(
                choose(vendor, &plain()),
                Ok(Layout { interface: 0, events: 0x81, acl_in: 0x82, acl_out: 0x02 })
            );
        }
    }

    #[test]
    fn hci_layout_refuses_device_when_no_interface_is_bluetooth() {
        let mut interfaces = plain();
        interfaces[0].protocol = 0x04;
        assert_eq!(choose(0x0a12, &interfaces), Err(LayoutError::NoInterface));
        let mut interfaces = plain();
        interfaces[0].alternate = 1;
        assert_eq!(choose(0x0a12, &interfaces), Err(LayoutError::NoInterface));
    }

    #[test]
    fn hci_layout_names_endpoint_when_it_is_missing() {
        for (gone, name) in [(0x81, "interrupt IN"), (0x82, "bulk IN"), (0x02, "bulk OUT")] {
            let mut interfaces = plain();
            interfaces[0].endpoints.retain(|e| e.address != gone);
            assert_eq!(
                choose(0x0a12, &interfaces),
                Err(LayoutError::NoEndpoint { interface: 0, endpoint: name })
            );
        }
    }

    /// An intake whose gate is open, with the reset's answer already read.
    fn open() -> Intake {
        let mut intake = Intake::new();
        intake.feed(Pipe::Event, &RESET_COMPLETE).unwrap();
        assert_eq!(intake.next_packet().unwrap().bytes, RESET_COMPLETE);
        intake
    }

    fn event(code: u8, data_len: u8) -> Vec<u8> {
        let mut bytes = vec![code, data_len];
        bytes.extend((0..data_len).map(|i| i ^ 0x5a));
        bytes
    }

    fn acl(handle: u16, data_len: u16) -> Vec<u8> {
        let mut bytes = handle.to_le_bytes().to_vec();
        bytes.extend(data_len.to_le_bytes());
        bytes.extend((0..data_len).map(|i| i as u8));
        bytes
    }

    /// The reset's answer opens the gate, and what follows on both pipes comes out whole.
    fn assert_reads_after_reset(intake: &mut Intake) {
        let (data, later) = (acl(0x0040, 8), event(0x13, 5));
        intake.feed(Pipe::Event, &RESET_COMPLETE).unwrap();
        intake.feed(Pipe::Acl, &data).unwrap();
        intake.feed(Pipe::Event, &later).unwrap();
        for bytes in [RESET_COMPLETE.to_vec(), data, later] {
            assert_eq!(intake.next_packet().unwrap().bytes, bytes);
        }
        assert_eq!(intake.next_packet(), None);
    }

    fn feed_in(intake: &mut Intake, pipe: Pipe, bytes: &[u8], transfer: usize) {
        for part in bytes.chunks(transfer) {
            intake.feed(pipe, part).unwrap();
        }
    }

    #[test]
    fn intake_joins_packet_when_it_spans_transfers() {
        let mut intake = open();
        let (long, data) = (event(0x3e, 43), acl(0x0040, 1021));
        feed_in(&mut intake, Pipe::Event, &long, 16);
        feed_in(&mut intake, Pipe::Acl, &data, 512);
        assert_eq!(intake.next_packet(), Some(Packet { pipe: Pipe::Event, bytes: long }));
        assert_eq!(intake.next_packet(), Some(Packet { pipe: Pipe::Acl, bytes: data }));
    }

    #[test]
    fn intake_joins_packet_when_its_header_is_split() {
        let mut intake = open();
        let data = acl(0x0040, 5);
        feed_in(&mut intake, Pipe::Acl, &data, 3);
        assert_eq!(intake.next_packet().unwrap().bytes, data);
    }

    #[test]
    fn intake_ends_packet_when_length_is_a_multiple_of_the_transfer() {
        let mut intake = open();
        let (long, data) = (event(0x3e, 30), acl(0x0040, 1020));
        // No short transfer follows either.
        feed_in(&mut intake, Pipe::Event, &long, 16);
        feed_in(&mut intake, Pipe::Acl, &data, 512);
        assert_eq!(intake.next_packet().unwrap().bytes, long);
        assert_eq!(intake.next_packet().unwrap().bytes, data);
    }

    #[test]
    fn intake_splits_packets_when_one_transfer_holds_several() {
        let mut intake = open();
        // The middle one has no data, so its header is all of it.
        let packets = [event(0x13, 5), event(0x77, 0), event(0x0f, 4)];
        intake.feed(Pipe::Event, &packets.concat()).unwrap();
        for packet in packets {
            assert_eq!(intake.next_packet().unwrap().bytes, packet);
        }
        assert_eq!(intake.next_packet(), None);
    }

    #[test]
    fn intake_yields_packet_when_header_claims_no_data_and_ends_transfer() {
        let mut intake = open();
        intake.feed(Pipe::Acl, &acl(0x0040, 0)).unwrap();
        assert_eq!(intake.next_packet().unwrap().bytes, acl(0x0040, 0));
    }

    #[test]
    fn intake_keeps_partial_packet_when_transfer_is_empty() {
        let mut intake = open();
        let data = acl(0x0040, 20);
        intake.feed(Pipe::Acl, &data[..10]).unwrap();
        intake.feed(Pipe::Acl, &[]).unwrap();
        intake.feed(Pipe::Acl, &data[10..]).unwrap();
        assert_eq!(intake.next_packet().unwrap().bytes, data);
    }

    #[test]
    fn intake_fails_and_closes_gate_when_acl_length_is_out_of_bounds() {
        let mut intake = open();
        let largest = acl(0x0040, ACL_DATA_MAX as u16);
        feed_in(&mut intake, Pipe::Acl, &largest, 512);
        assert_eq!(intake.next_packet().unwrap().bytes, largest);
        assert_eq!(
            intake.feed(Pipe::Acl, &[0x40, 0x00, 0x01, 0x04, 0xaa]),
            Err(Desynchronized { claimed: 1025 })
        );
        assert!(!intake.is_open());
        intake.feed(Pipe::Acl, &acl(0x0040, 8)).unwrap();
        assert_eq!(intake.next_packet(), None);
        assert_reads_after_reset(&mut intake);
    }

    #[test]
    fn intake_keeps_feed_order_when_both_pipes_have_packets() {
        let mut intake = open();
        intake.feed(Pipe::Acl, &acl(0x0040, 8)).unwrap();
        intake.feed(Pipe::Event, &event(0x05, 4)).unwrap();
        intake.feed(Pipe::Acl, &acl(0x0041, 8)).unwrap();
        for bytes in [acl(0x0040, 8), event(0x05, 4), acl(0x0041, 8)] {
            assert_eq!(intake.next_packet().unwrap().bytes, bytes);
        }
    }

    #[test]
    fn intake_takes_acl_first_when_event_is_a_disconnection() {
        let mut intake = open();
        assert!(intake.takes_acl_first(&event(0x05, 4)));
        assert!(!intake.takes_acl_first(&event(0x13, 5)));
        assert!(!intake.takes_acl_first(&[]));
        // The same byte inside an event is data.
        intake.feed(Pipe::Event, &event(0x3e, 43)[..16]).unwrap();
        assert!(!intake.takes_acl_first(&event(0x05, 4)));
    }

    #[test]
    fn intake_takes_acl_first_when_gate_is_closed() {
        assert!(Intake::new().takes_acl_first(&RESET_COMPLETE));
    }

    #[test]
    fn gate_drops_packets_when_reset_is_unanswered() {
        let mut intake = Intake::new();
        intake.feed(Pipe::Acl, &acl(0x0200, 27)).unwrap();
        feed_in(&mut intake, Pipe::Event, &event(0x3e, 43), 16);
        assert!(!intake.is_open());
        assert_eq!(intake.next_packet(), None);
        assert_eq!(intake.next_packet(), None);
        assert_eq!(intake.dropped(), 2);
    }

    #[test]
    fn gate_opens_when_reset_completes() {
        let mut intake = Intake::new();
        intake.feed(Pipe::Acl, &acl(0x0200, 27)).unwrap();
        intake.feed(Pipe::Event, &RESET_COMPLETE).unwrap();
        intake.feed(Pipe::Acl, &acl(0x0040, 8)).unwrap();
        assert!(intake.is_open());
        assert_eq!(intake.next_packet().unwrap().bytes, RESET_COMPLETE);
        assert_eq!(intake.next_packet().unwrap().bytes, acl(0x0040, 8));
        assert_eq!(intake.next_packet(), None);
        assert_eq!(intake.dropped(), 1);
    }

    #[test]
    fn gate_opens_when_reset_completes_behind_another_event_in_one_transfer() {
        let mut intake = Intake::new();
        intake.feed(Pipe::Event, &[&event(0x13, 5)[..], &RESET_COMPLETE].concat()).unwrap();
        assert_eq!(intake.next_packet().unwrap().bytes, RESET_COMPLETE);
        assert_eq!(intake.dropped(), 1);
    }

    #[test]
    fn gate_stays_closed_when_another_command_completes_or_reset_fails() {
        let mut intake = Intake::new();
        let read_address = [0x0e, 0x04, 0x01, 0x09, 0x10, 0x00];
        let failed_reset = [0x0e, 0x04, 0x01, 0x03, 0x0c, 0x0c];
        for answer in [read_address, failed_reset] {
            intake.feed(Pipe::Event, &answer).unwrap();
            assert!(!intake.is_open());
            assert_eq!(intake.next_packet(), None);
        }
    }

    #[test]
    fn gate_opens_when_first_transfer_is_the_tail_of_an_event() {
        let mut intake = Intake::new();
        // Read as a header, this claims 0xf0 bytes.
        intake.feed(Pipe::Event, &[0x3e, 0xf0, 0x01, 0x02]).unwrap();
        intake.feed(Pipe::Event, &RESET_COMPLETE).unwrap();
        assert_eq!(intake.next_packet().unwrap().bytes, RESET_COMPLETE);
    }

    #[test]
    fn gate_counts_oversized_acl_when_closed() {
        let mut intake = Intake::new();
        assert_eq!(intake.feed(Pipe::Acl, &[0xff; 16]), Ok(()));
        assert_eq!(intake.dropped(), 1);
    }

    #[test]
    fn gate_forgets_partial_acl_when_its_claimed_length_never_comes() {
        let mut intake = Intake::new();
        // Claims 600 bytes and gives 60.
        intake.feed(Pipe::Acl, &acl(0x0200, 600)[..64]).unwrap();
        assert_reads_after_reset(&mut intake);
        assert_eq!(intake.dropped(), 1);
    }

    #[test]
    fn gate_drops_queued_and_partial_packets_when_closed_again() {
        let mut intake = open();
        let (split, data) = (event(0x3e, 43), acl(0x0040, 600));
        intake.feed(Pipe::Acl, &acl(0x0040, 8)).unwrap();
        intake.feed(Pipe::Event, &split[..16]).unwrap();
        intake.feed(Pipe::Acl, &data[..512]).unwrap();
        // As after a failed transfer, with the rest of both packets still to come.
        intake.close();
        assert_eq!(intake.dropped(), 3);
        feed_in(&mut intake, Pipe::Event, &split[16..], 16);
        intake.feed(Pipe::Acl, &data[512..]).unwrap();
        intake.feed(Pipe::Event, &event(0x13, 5)).unwrap();
        assert!(!intake.is_open());
        assert_eq!(intake.next_packet(), None);
        assert_reads_after_reset(&mut intake);
    }
}
