//! What both halves of the crate ask of `nusb`: a device's interfaces as plain data, and an
//! endpoint's transfers back before it is dropped.

use std::time::{Duration, Instant};

use nusb::Endpoint;
use nusb::descriptors::{ConfigurationDescriptor, TransferType};
use nusb::transfer::{BulkOrInterrupt, EndpointDirection};

use crate::{EndpointInfo, EndpointKind, InterfaceInfo};

/// The longest a closing handle waits for the OS to return the transfers it cancelled.
pub(crate) const CANCEL_WITHIN: Duration = Duration::from_millis(500);

/// The interfaces of `configuration`, every alternate setting included, in descriptor order.
pub(crate) fn interfaces(configuration: &ConfigurationDescriptor<'_>) -> Vec<InterfaceInfo> {
    configuration
        .interface_alt_settings()
        .map(|interface| InterfaceInfo {
            number: interface.interface_number(),
            alternate: interface.alternate_setting(),
            class: interface.class(),
            subclass: interface.subclass(),
            protocol: interface.protocol(),
            endpoints: interface
                .endpoints()
                .map(|endpoint| EndpointInfo {
                    address: endpoint.address(),
                    kind: match endpoint.transfer_type() {
                        TransferType::Bulk => EndpointKind::Bulk,
                        TransferType::Interrupt => EndpointKind::Interrupt,
                        _ => EndpointKind::Other,
                    },
                })
                .collect(),
        })
        .collect()
}

/// Wait up to `drain` for `endpoint`'s transfers to complete, then cancel the rest and wait up to
/// [`CANCEL_WITHIN`] for the OS to return them, so that dropping it releases its interface.
pub(crate) fn settle<T: BulkOrInterrupt, D: EndpointDirection>(
    endpoint: &mut Endpoint<T, D>,
    drain: Duration,
) {
    wait_out(endpoint, drain);
    if endpoint.pending() > 0 {
        endpoint.cancel_all();
        wait_out(endpoint, CANCEL_WITHIN);
    }
    if endpoint.pending() > 0 {
        tracing::debug!(
            pending = endpoint.pending(),
            "USB transfers not returned; the interface is released when they are"
        );
    }
}

/// Reap `endpoint`'s completed transfers for up to `within`, or until none is pending.
fn wait_out<T: BulkOrInterrupt, D: EndpointDirection>(
    endpoint: &mut Endpoint<T, D>,
    within: Duration,
) {
    let until = Instant::now() + within;
    while endpoint.pending() > 0 {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || endpoint.wait_next_complete(left).is_none() {
            return;
        }
    }
}
