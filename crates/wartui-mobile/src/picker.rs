//! The platform's own device picker, which a front end hands the core to use in place of the survey.
//!
//! **Where the OS finds a new device for the app, a survey cannot.** iOS sets a device up in its
//! accessory picker: an app's own scan hears only the devices set up there, and pairing happens
//! inside the picker, so no connect pairs. The picker in turn leaves out the devices already set
//! up. So `crate::app` runs a pick where it would survey, and lists what the OS holds itself, as a
//! pick closes and whenever none is connected.
//!
//! **A device whose pairing is gone is picked again.** The phone keeps an entry for each device set
//! up, and the picker leaves such a device out for as long as its entry stands, though the device
//! itself forgot the phone. So a pick is told which device to offer again, and drops the entry first.
//!
//! **The devices set up change outside a pick too.** The operator can forget one in the phone's
//! settings while the app lists it. Only the OS hears of it, so the picker passes that on
//! ([`DevicePicker::changed`]), and `crate::app` asks for the list again.
//!
//! **A pick has no time limit here and no scan start of ours**: the operator is in it, and the OS
//! runs its own search. An adapter may limit how long the OS takes to open the picker, and answer a
//! failure.

use std::fmt;

use futures_util::future::BoxFuture;
use wartui_bridge::pipe::{RadioError, Sighting};

/// The platform's device picker (the module's `//!`).
pub trait DevicePicker: fmt::Debug + Send + Sync {
    /// Show the picker, and give the device picked, set up and paired by then. `again` names a
    /// device by its last two octets whose pairing is gone: the picker first drops the phone's
    /// entry for it, if there is one, so that it is offered again.
    ///
    /// `Ok(None)` when it closed with nothing picked: canceled, nothing found, or the operator
    /// declined to have the entry dropped.
    fn pick(&self, again: Option<[u8; 2]>) -> BoxFuture<'_, Result<Option<Sighting>, RadioError>>;

    /// Wait until the OS adds or removes a device set up with the app, outside a pick. Resolves once
    /// for every change since the last wait, and keeps one that came with nothing waiting.
    fn changed(&self) -> BoxFuture<'_, ()>;
}
