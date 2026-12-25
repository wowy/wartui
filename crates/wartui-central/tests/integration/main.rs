//! The radio against a device, over two virtual controllers and TrouBLE at both ends.

mod link;
mod listen;
mod pair;

#[allow(dead_code, reason = "the crate's own tests use the rest")]
#[path = "../support/device.rs"]
mod device;
#[allow(dead_code, reason = "the crate's own tests use the rest")]
#[path = "../support/vctrl.rs"]
mod vctrl;
