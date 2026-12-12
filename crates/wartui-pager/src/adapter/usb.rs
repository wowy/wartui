//! The Pager's adapter over `wartui-usb`: the helper's half finds it and switches it off, and the
//! app's opens it and starts the radio on it.

use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use wartui_central::BondStore;
use wartui_usb::hci::VENDOR_MEDIATEK;
use wartui_usb::{Adapter, UsbHci, adapters};

use super::{Host, OPEN_WITHIN, Opened, POWER_OFF_WITHIN, RETRY};
use crate::shell::System;

// The wait for a give-back counts this long for the controller.
const _: () = assert!(POWER_OFF_WITHIN.as_millis() >= wartui_usb::POWER_OFF_WITHIN.as_millis());

impl Host for System {
    fn adapter(&mut self) -> Result<Option<String>, String> {
        run(async {
            let found = adapters().await.map_err(|error| error.to_string())?;
            let own = found.iter().find(|adapter| adapter.vendor_id() == VENDOR_MEDIATEK);
            Ok(own.map(Adapter::sysfs_name))
        })
    }

    fn power_off(&mut self, device: &str) -> Result<(), String> {
        run(async {
            let until = Instant::now() + OPEN_WITHIN;
            let hci = loop {
                match open(device).await {
                    Ok(hci) => break hci,
                    Err(error) if Instant::now() >= until => return Err(error),
                    Err(_) => tokio::time::sleep(RETRY).await,
                }
            };
            hci.power_off().await.map_err(|error| error.to_string())
        })
    }
}

/// Run `work` on a runtime of its own: the helper has none.
fn run<T>(work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    runtime.map_err(|error| error.to_string())?.block_on(work)
}

/// Claim the adapter named `device` in sysfs.
async fn open(device: &str) -> Result<UsbHci, String> {
    let found = adapters().await.map_err(|error| error.to_string())?;
    let adapter = found.iter().find(|adapter| adapter.sysfs_name() == device);
    let adapter = adapter.ok_or_else(|| format!("no Bluetooth adapter at {device}"))?;
    adapter.open().await.map_err(|error| error.to_string())
}

/// Claim the adapter named `device`, switch its controller on and start the radio, with the
/// pairings in `bonds`.
pub(super) async fn radio(device: &str, bonds: BondStore) -> Result<Opened, String> {
    let mut hci = open(device).await?;
    hci.power_on().await.map_err(|error| error.to_string())?;
    Opened::start(Arc::new(hci), bonds).map_err(|error| error.to_string())
}
