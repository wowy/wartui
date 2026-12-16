//! Opening a link, and waiting for the bridge on it.
//!
//! **Bluetooth goes through the radio the phone handed over**, to the bridge named, else the one
//! the settings remember, else the only one nearby, as the binding's `Link::bluetooth` opens it.
//! The settings remember the bridge it connects to. Only a link the operator asked for may let the
//! phone pair (`crate::flow`, § "Only the operator's Connect may pair"). The radio is the one `crate::app` holds to the
//! scan budget (`crate::scan_budget`), so the transport's scan starts count against it, and the
//! transport awaits `Radio::scan_slot` before it times each one.
//!
//! **An update needs a link held to one device** (`crate::update`). A Bluetooth link opened to a
//! device named or remembered is; one opened to the only device advertising is not, and the update
//! opens it again, named by the address the device announced. [`open`] says which it opened. USB
//! and the simulator count as held: the simulator has one device, and a USB transport that has
//! heard a device's `Ready` looks after a drop only for its board's serial number, so the device's
//! reboot cannot hand the update to another board on the same port
//! (`wartui_bridge::serial`, `Settled`). [`reopen`] opens the link an incompatible device's update
//! runs on, which no watch held: by the address its `Ready` named over Bluetooth, and as the
//! problem's link was opened otherwise.
//!
//! **USB goes through the ports the phone handed over**, as the terminal's does through the
//! desktop's: `SerialTransport` lists them, asks the device to identify itself, and lists them
//! again after a drop, so a device replugged under a capture is found. The settings remember it as
//! they do over Bluetooth. A device silent on USB loses only the port it is remembered on, since
//! Bluetooth is the phone's usual way back to it. The terminal forgets it whole, because
//! `update-device` reads a remembered address as a device that still answers. The phone's UPDATE
//! updates the device on the link it holds and reads no remembered address to pick one, so keeping
//! the address costs it nothing (`SerialTransport::keep_address_when_silent`).
//!
//! **The simulator** is a `SimTransport`, which stands in for USB in the view, as it does for the
//! terminal and the Pager.
//!
//! **The wait runs in rounds of at most [`READY_ROUND`]**, so the app's loop hears an intent
//! between them; a round dropped for one is safe, since the handle keeps what it reads. Each round
//! is `ops::ready_until_news`, whose rules say which failures end it and which the transport
//! retries. It ends at the first retried failure or notice, so the screen shows each as it comes,
//! not when a round runs out. A round dropped or ended early loses only its own wait's state, as
//! one that runs out does: each round starts fresh.

use std::sync::Arc;
use std::time::Duration;

use wartui_app::ops::{self, ReadyNotice, ReadyWaited};
use wartui_app::settings::{Link, Settings};
use wartui_bridge::ble::BleTransport;
use wartui_bridge::pipe::{Ports, Radio};
use wartui_bridge::serial::SerialTransport;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::spec::BridgeSpec;
use wartui_bridge::{BridgeCore, LinkHandle, TransportError};
use wartui_core::record::HostLink;
use wartui_proto::mac::Mac;

use crate::flow::Opening;
use crate::model::LinkOver;
use crate::wording;

/// How long one round of the wait for the bridge runs.
pub(crate) const READY_ROUND: Duration = Duration::from_secs(5);

/// What `Simulate { nodes }` opens.
pub(crate) type Simulator = Arc<dyn Fn(u8) -> Result<LinkHandle, TransportError> + Send + Sync>;

/// The simulator a shipped app opens: `nodes` nodes, in real time.
pub(crate) fn simulator() -> Simulator {
    Arc::new(|nodes| {
        SimTransport::new(SimConfig { node_count: nodes, ..SimConfig::default() }).start()
    })
}

/// What `opening` reaches the bridge over.
pub(crate) const fn over(opening: &Opening) -> LinkOver {
    match opening {
        Opening::Bluetooth { .. } => LinkOver::Bluetooth,
        Opening::Usb => LinkOver::Usb,
        Opening::Simulated { .. } => LinkOver::Simulated,
    }
}

/// The link the view and the wait read `over` as. The simulator stands in for USB.
pub(crate) const fn link(over: LinkOver) -> Link {
    match over {
        LinkOver::Bluetooth => Link::Bluetooth,
        LinkOver::Usb | LinkOver::Simulated => Link::Usb,
    }
}

/// The link a capture records `over` as: none under the simulator.
pub(crate) const fn host_link(over: LinkOver) -> Option<HostLink> {
    match over {
        LinkOver::Bluetooth => Some(HostLink::Bluetooth),
        LinkOver::Usb => Some(HostLink::Usb),
        LinkOver::Simulated => None,
    }
}

/// A link [`open`] opened, and whether it is held to one device (the module's `//!`).
pub(crate) struct Opened {
    pub(crate) link: LinkHandle,
    pub(crate) pinned: bool,
}

/// The device a Bluetooth link goes to: `bridge` as named, else the address `recalled`, else
/// `None`, the only one advertising.
///
/// # Errors
/// `bridge` names a USB port, in the operator's words.
pub(crate) fn spec(
    bridge: Option<&str>,
    recalled: Option<Mac>,
) -> Result<Option<BridgeSpec>, String> {
    match bridge.map(|given| (given, given.parse::<BridgeSpec>())) {
        Some((given, Ok(BridgeSpec::Path(_)))) => Err(wording::not_a_bridge(given)),
        Some((_, Ok(spec))) => Ok(Some(spec)),
        Some((_, Err(never))) => match never {},
        None => Ok(recalled.map(BridgeSpec::Mac)),
    }
}

/// Open `opening`, over `radio` for Bluetooth and `ports` for USB, remembering the bridge in
/// `settings`. Call it inside a tokio runtime.
///
/// # Errors
/// Why it did not open, in the operator's words.
pub(crate) fn open(
    opening: &Opening,
    radio: Option<&Arc<dyn Radio>>,
    ports: Option<&Arc<dyn Ports>>,
    simulator: &Simulator,
    settings: &Settings,
) -> Result<Opened, String> {
    match opening {
        Opening::Bluetooth { bridge, may_pair } => {
            let radio = radio.ok_or_else(|| wording::NO_RADIO.to_owned())?;
            let spec = spec(bridge.as_deref(), settings.memory().recall())?;
            let pinned = spec.is_some();
            let transport = match spec {
                Some(spec) => BleTransport::with_spec(Arc::clone(radio), spec),
                None => BleTransport::new(Arc::clone(radio)),
            };
            let link = transport
                .remember_in(settings.memory())
                .may_pair(*may_pair)
                .start()
                .map_err(|error| not_opened(&error))?;
            Ok(Opened { link, pinned })
        }
        Opening::Usb => {
            let ports = ports.ok_or_else(|| wording::NO_USB_PORT.to_owned())?;
            let link = SerialTransport::new(Arc::clone(ports))
                .remember_in(settings.memory())
                .keep_address_when_silent()
                .start()
                .map_err(|error| not_opened(&error))?;
            Ok(Opened { link, pinned: true })
        }
        Opening::Simulated { nodes } => {
            let link = simulator(*nodes).map_err(|error| {
                tracing::warn!(%error, said = error.said(), "the simulator did not start");
                wording::NOT_SIMULATED.to_owned()
            })?;
            Ok(Opened { link, pinned: true })
        }
    }
}

/// The link an update of the incompatible device `core` runs on, whose problem came from a link
/// opened by `opening` (the module's `//!`). It may not pair: the operator asked for an update.
///
/// # Errors
/// Why it did not open, in the operator's words.
pub(crate) fn reopen(
    core: &BridgeCore,
    opening: &Opening,
    radio: Option<&Arc<dyn Radio>>,
    ports: Option<&Arc<dyn Ports>>,
    simulator: &Simulator,
    settings: &Settings,
) -> Result<LinkHandle, String> {
    match opening {
        Opening::Bluetooth { .. } => {
            let radio = radio.ok_or_else(|| wording::NO_RADIO.to_owned())?;
            BleTransport::with_spec(Arc::clone(radio), BridgeSpec::Mac(core.mac))
                .remember_in(settings.memory())
                .may_pair(false)
                .start()
                .map_err(|error| not_opened(&error))
        }
        Opening::Usb | Opening::Simulated { .. } => {
            open(opening, radio, ports, simulator, settings).map(|opened| opened.link)
        }
    }
}

/// [`wording::NOT_CONNECTED`] for a transport that did not start, its `error` logged with the
/// stack's words beside it.
fn not_opened(error: &TransportError) -> String {
    tracing::warn!(%error, said = error.said(), "the link did not start");
    wording::NOT_CONNECTED.to_owned()
}

/// One round of the wait for the bridge over `link`, ended at the first news, keeping a notice in
/// `notices`.
pub(crate) async fn ready_round(
    link: &mut LinkHandle,
    over: LinkOver,
    notices: &mut Vec<ReadyNotice>,
) -> ReadyWaited {
    let said = &mut |notice| notices.push(notice);
    ops::ready_until_news(link, self::link(over), READY_ROUND, ops::REPLY_TIMEOUT, said).await
}

#[cfg(test)]
mod tests {
    use wartui_bridge::pipe::RadioErrorKind;

    use super::*;

    /// A locally administered address.
    const MAC: Mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];

    #[test]
    fn link_pins_when_a_device_is_named_or_remembered() {
        let named = spec(Some("44:C0"), None).expect("an address");
        assert!(named.is_some(), "named");
        let remembered = spec(None, Some(MAC)).expect("an address");
        assert_eq!(remembered, Some(BridgeSpec::Mac(MAC)));
        // The name wins over the address remembered.
        assert_ne!(spec(Some("44:C0"), Some(MAC)).expect("an address"), Some(BridgeSpec::Mac(MAC)));
    }

    #[test]
    fn link_pins_nothing_when_no_device_is_named_or_remembered() {
        assert_eq!(spec(None, None), Ok(None));
    }

    #[test]
    fn link_refuses_a_port_when_named_as_the_device() {
        assert!(spec(Some("/dev/ttyACM0"), None).is_err());
    }

    /// A stack's words, which no line the phone shows may hold.
    const POISON: &str = "GATT status 257 CCCD D-Bus os error 16";

    #[test]
    fn link_open_says_simulator_did_not_start_when_simulator_fails() {
        let simulator: Simulator = Arc::new(|_| {
            Err(TransportError::Radio { kind: RadioErrorKind::Other, said: POISON.to_owned() })
        });
        let opened =
            open(&Opening::Simulated { nodes: 3 }, None, None, &simulator, &Settings::default());
        assert_eq!(opened.err().as_deref(), Some(wording::NOT_SIMULATED));
    }

    #[test]
    fn link_not_opened_says_could_not_connect_when_transport_fails_in_stack_words() {
        let failures = [
            TransportError::open("usb:1a86:55d3", &std::io::Error::other(POISON)),
            TransportError::Radio { kind: RadioErrorKind::Other, said: POISON.to_owned() },
            TransportError::Bluetooth(POISON.to_owned()),
        ];
        for error in failures {
            assert_eq!(not_opened(&error), wording::NOT_CONNECTED, "{error}");
        }
    }
}
