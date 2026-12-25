//! A Bluetooth central of wartui's own, for a host whose OS cannot carry the link: [`CentralRadio`]
//! is a [`Radio`](wartui_bridge::pipe::Radio) over any HCI transport, with the bonds in a file of
//! this host's, so [`BleTransport`](wartui_bridge::ble::BleTransport) runs on it unchanged. It is
//! also the [`Pairer`](wartui_bridge::pairer::Pairer) of those bonds, which the pairing flow in
//! `wartui_app::ops` runs on.
//!
//! **Why not the OS's.** The WiFi Pineapple Pager's kernel driver sends Bluetooth data to the wrong
//! USB endpoint, so BlueZ there connects and carries nothing (`docs/pager-findings.md`).
//! `wartui-usb`'s `UsbHci` takes the adapter over usbfs, and TrouBLE, the stack the device's C6
//! runs, is the host above it. The two crates name each other nowhere but in an example: this one
//! is tested on every host, against virtual controllers.
//!
//! **A thread of its own.** TrouBLE's futures are not `Send`, and the driver's must be. One thread
//! runs the whole stack as one task on a runtime of its own, and the handle talks to it over
//! channels (`actor.rs`). The caller keeps its `Arc` of the transport:
//! [`stop`](CentralRadio::stop) resolves once the thread has let go of its own, so the adapter can
//! be switched off after the link is closed.
//!
//! # What TrouBLE does that this works around
//!
//! Each was read in its source at the rev the root `Cargo.toml` pins, and a bump reads it again.
//!
//! - **A resumed bond is reported as no bond.** `PairingComplete` and `Encrypted` both carry
//!   `bond: None` on a link encrypted with a stored one. Success is judged by the link's security
//!   level and a bond of ours held for that peer (`link.rs`, `watch`).
//! - **`request_security` pairs afresh by itself** when the peer has lost the bond. A connect must
//!   never pair: the device would hold a new bond nobody asked for, and the operator would not be
//!   told the old one was gone. A connect encrypts through `GattClient::new`, which stops there
//!   (`link.rs`, `secure`), and the stored bond stays until [`pair`](CentralRadio::pair) replaces
//!   it.
//! - **An encryption that fails is `BondLost`, whatever failed it.** The status is dropped, so a
//!   link lost while it encrypted looks like a device without the key. The reason the link ended
//!   tells them apart (`link.rs`, `forgot_bond`): the device's own word names a refusal, as 0x05
//!   does from TrouBLE's peripheral.
//! - **An encryption that finishes while the link is being closed ends the runner**, and with it
//!   the radio. TrouBLE forgets a link as soon as it is asked to disconnect it, and an Encryption
//!   Change for one it has forgotten is an error it does not survive. A connect or a pairing given
//!   up while it encrypts is seen through before the link is closed (`actor.rs`, `see_through`).
//! - **A notification that finds its queue full overwrites the oldest, silently.** The stream is
//!   bytes, so one loss breaks frames. The next section is what prevents it.
//!
//! # Why no notification is lost
//!
//! A notification passes two queues in TrouBLE: the runner puts each packet on the link's receive
//! queue, and the GATT client's task moves it to the notification queue. A full receive queue or an
//! empty packet pool makes the runner drop the packet, count it in `rx_errors` and keep the link. A
//! full notification queue drops its oldest and counts nothing.
//!
//! The runner reads for as long as packets are ready, so a burst alone would fill the first. Here
//! each read gives the task one turn first (`actor.rs`, `Shareable`). The runner, the client's task
//! and the listener are polled in that order in the one task, so both queues are empty again before
//! the next packet is added, whatever arrives. **That turn is the bound.** The sizes are the
//! margin: the notification queue holds all that one turn of the client's task can move, and the
//! pool covers both directions' queues, which the assertions below hold the crate's features to.
//!
//! From the listener to the driver the notifications pass a `pipe::Inbox`, which never waits, so
//! neither does the runner. It holds `pipe::QUEUE` notifications while the driver is not reading,
//! and one more ends the stream with the reason, `reasons::FELL_BEHIND`, behind those held: the
//! driver closes the link and reconnects. A notification is never dropped to make room.
//!
//! # Listening beside the link
//!
//! [`listen`](CentralRadio::listen) hands a capture what the adapter hears while the link is up,
//! which is when the driver needs no scan of its own. It is passive, so it transmits nothing, and
//! it listens for half of the time.
//!
//! **The driver always comes first.** The controller refuses a connect while it scans, so the
//! listener's scan ends with the link and is seen to its end before the next command is read, and a
//! search the driver asks for takes its place. Neither is left halfway when the link ends first
//! (`scan.rs`). A scan that does not start is tried again after a pause.
//!
//! **A listener is called from the stack's receive loop**, so it must not wait: whatever it holds
//! up, the link's own packets wait behind.
//!
//! # The bonds
//!
//! [`BondStore`] is one JSON file, readable by its owner alone. **No key reaches a log**, at any
//! level: TrouBLE's key types print their secrets, so [`Bond`] holds them behind a `Debug` of its
//! own (`bonds.rs`). Neither `trouble-host`'s `log` feature nor `bt-hci`'s is enabled. At this rev
//! TrouBLE logs a peer's identity key as pairing distributes it, and formats an `Identity`, whose
//! `Debug` prints that key, in several other lines. `bt-hci` 0.11.0 logs nothing, but it handles
//! the command that carries the long term key, so one trace line added there would print it.
//! `ConnectionEvent`'s `Debug` prints a bond too, so nothing here formats one.

mod actor;
mod advert;
mod bonds;
mod error;
mod link;
mod radio;
mod scan;

// The same two that `tests/integration` joins the radio with, for the tests that need its clock.
#[cfg(test)]
#[allow(dead_code, reason = "the integration tests use the rest")]
#[path = "../tests/support/device.rs"]
mod device;
#[cfg(test)]
#[allow(dead_code, reason = "the integration tests use the rest")]
#[path = "../tests/support/vctrl.rs"]
mod vctrl;

// Linked for the critical sections its `std` feature provides, which TrouBLE calls by symbol.
use critical_section as _;

pub use actor::{STOP_WITHIN, Transport};
pub use advert::Advert;
pub use bonds::{Bond, BondStore};
pub use radio::{CentralRadio, ListenState, Listening, PairError};

/// The queue sizes the [crate docs](crate) rely on. They are cargo features and environment
/// variables, so a default or a stray variable could shrink one unseen.
const _: () = {
    use trouble_host::config::{
        CONNECTION_EVENT_QUEUE_SIZE, DEFAULT_PACKET_POOL_MTU, DEFAULT_PACKET_POOL_SIZE,
        GATT_CLIENT_NOTIFICATION_MTU, GATT_CLIENT_NOTIFICATION_QUEUE_SIZE, L2CAP_RX_QUEUE_SIZE,
        L2CAP_TX_QUEUE_SIZE,
    };

    assert!(GATT_CLIENT_NOTIFICATION_QUEUE_SIZE >= L2CAP_RX_QUEUE_SIZE);
    // The two receive queues a connection has, what waits to be sent, and a few in hand.
    assert!(DEFAULT_PACKET_POOL_SIZE >= 2 * L2CAP_RX_QUEUE_SIZE + L2CAP_TX_QUEUE_SIZE + 4);
    // A longer value is cut short as silently. The pool's MTU is 4 over the ATT MTU this host
    // offers, and a notification's header takes 3 of that.
    assert!(GATT_CLIENT_NOTIFICATION_MTU >= DEFAULT_PACKET_POOL_MTU - 4 - 3);
    assert!(DEFAULT_PACKET_POOL_MTU - 4 >= wartui_proto::ble::ATT_MTU as usize);
    // TrouBLE unwraps a full event queue in one place.
    assert!(CONNECTION_EVENT_QUEUE_SIZE >= 8);
};
