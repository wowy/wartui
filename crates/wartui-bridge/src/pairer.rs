//! Pairing this host with a bridge, over whichever Bluetooth stack holds its bonds.
//!
//! The flow that pairs is `wartui_app::ops`'s: it finds the bridge through a
//! [`Radio`](crate::pipe::Radio), pairs, proves the pairing over the link and removes one the
//! bridge refuses. A [`Pairer`] is the stack under it. `wartui-desktop`'s `BluezPairer` is BlueZ,
//! and `wartui-central`'s `CentralRadio` is wartui's own central. An OS that pairs on its own, on
//! the first connection, has none.
//!
//! **What a [`Pairer`] owes the flow**, which relies on each point:
//!
//! - `peer` is the key a [`Sighting`](crate::pipe::Sighting) of the same stack's radio gave. The
//!   flow asks [`Pairer::pairing`] about it as soon as a scan has heard it, before it pairs or
//!   removes anything.
//! - Every call ends by itself. The flow times none of them, since only the stack knows how long
//!   a pairing may take.
//! - [`Pairer::pair`] returning `Ok` says this host holds the pairing. Whether the bridge kept it
//!   is the flow's to prove. A pairing the stack already holds is an `Ok`.
//! - **[`PairerError::Rejected`] is the bridge's own word**: it ended the pairing, or the link
//!   under it, or kept none. The flow then removes this host's side. A timeout or a lost link is no
//!   such word, and is [`PairerError::Failed`]. BlueZ's `AuthenticationTimeout` is the one
//!   exception: `BluezPairer` takes it as a rejection.
//! - [`PairerError::NotReached`] is a stack that never reached the bridge, so nothing happened
//!   and the flow tries once more. A link reported up that the bridge never answered on is one. An
//!   attempt that reached it and then failed is another kind.
//! - [`Pairer::remove`] of a peer this host holds no pairing with is an `Ok`. After an `Ok`,
//!   [`Pairer::pairing`] does not say the pairing is held: the flow stops on one that is.
//! - A dropped future may leave its call to finish, as a blocking one must. It leaves no link up
//!   once that is done.

use futures_util::future::BoxFuture;
use thiserror::Error;

/// Whether this host holds a pairing with a peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pairing {
    /// It does.
    Held,
    /// It does not.
    NotHeld,
    /// The stack does not list the peer, so it cannot pair with it.
    Unlisted,
}

/// Why a [`Pairer`] call failed, each in the stack's words.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PairerError {
    /// The bridge ended the pairing, or did not keep it.
    #[error("{0}")]
    Rejected(String),
    /// The stack never reached the bridge.
    #[error("{0}")]
    NotReached(String),
    /// Anything else.
    #[error("{0}")]
    Failed(String),
    /// The stack itself did not answer. The words say what to check.
    #[error("{0}")]
    Unavailable(String),
}

/// A Bluetooth stack that pairs on request and holds the pairings.
pub trait Pairer: std::fmt::Debug + Send + Sync {
    /// Whether this host holds a pairing with `peer`.
    fn pairing<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<Pairing, PairerError>>;

    /// Pair with `peer`.
    fn pair<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<(), PairerError>>;

    /// Remove this host's pairing with `peer`.
    fn remove<'a>(&'a self, peer: &'a str) -> BoxFuture<'a, Result<(), PairerError>>;
}
