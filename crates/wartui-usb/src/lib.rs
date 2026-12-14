//! The USB devices wartui drives itself, over usbfs on `nusb`. There are two: a bridge's CH343, for
//! an Android app, which has no serial ports of its own, and a Bluetooth adapter, for a host whose
//! kernel driver cannot carry its data.
//!
//! # The CH343
//!
//! Android hands an app a USB descriptor and nothing else. `FdPorts` is the
//! [`Ports`](wartui_bridge::pipe::Ports) adapter over it, beside `wartui-desktop`'s `SerialPorts`,
//! so the link driver above it is the same code. The phone's binding calls it and `adopt`, from
//! `wartui-ffi`'s `UsbPorts::attach`.
//!
//! **A descriptor, because that is all Android gives.** No `/dev/ttyACM*` is reachable from an
//! app's sandbox. The OS asks the operator for permission per device and per plug, opens the
//! device's usbfs node, and hands the open descriptor over. The CH343 is a standard CDC-ACM
//! device (on a Linux desktop it binds `cdc_acm`), so a small userspace CDC-ACM driver over that
//! descriptor, on `nusb`, is the whole of what the kernel's driver did for the desktop.
//!
//! **It sends no `SET_CONTROL_LINE_STATE`, ever.** That request is how DTR and RTS move, and
//! moving one without the other is the P4 board's reset sequence
//! ([`wartui_bridge::ports`] has why). A fresh CH343 holds both deasserted, which is inert on the
//! board, and nothing here changes them. `FdPorts`' `open` sends `SET_LINE_CODING` alone.
//!
//! **A flag is enough for [`Abort`](wartui_bridge::pipe::Abort).** A write submits its bytes at
//! once and waits only for a free transfer slot, never past the write timeout, so no write blocks
//! for long. `clear_output` sets a flag the writer checks before each write and fails on, which
//! ends the driver's writer loop within one timeout. As with a tty's flush, what is already
//! submitted goes on to the wire.
//!
//! # The Bluetooth adapter
//!
//! `UsbHci` is a `bt_hci_transport::Transport` over an adapter's HCI interface, so a host stack in
//! this process can drive it. It exists for the WiFi Pineapple Pager, whose btusb sends ACL data to
//! MediaTek's command endpoint, so BlueZ connects and carries nothing. `adapter.rs` has the rules
//! of taking an adapter and giving it back, [`hci`] what its descriptors and streams mean, and
//! [`mtk`] MediaTek's power commands.
//!
//! # Both
//!
//! **One `unsafe`**, in `fd.rs`'s private `adopt_vetted`: taking ownership of a descriptor by its
//! number, once `adopt` has checked that it is a usbfs node. Everything else here is safe Rust
//! over `nusb`.
//!
//! What names `nusb` is left out elsewhere than Linux and Android: `FdPorts` needs
//! `Device::from_fd`, which exists on those two, and `UsbHci` needs the device list, which of the
//! two exists on Linux alone. The choices made from a device's descriptors, and everything read
//! from a controller's bytes, are plain code, tested on every host.

use std::io;

use wartui_bridge::TransportError;
use wartui_bridge::ports::PortCandidate;

#[cfg(target_os = "linux")]
mod adapter;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod device;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod fd;
pub mod hci;
pub mod mtk;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod turn;

#[cfg(target_os = "linux")]
pub use adapter::{Adapter, HciError, POWER_OFF_WITHIN, UsbHci, adapters};
#[cfg(any(target_os = "linux", target_os = "android"))]
pub use fd::{FdError, FdPorts, adopt};

/// The interface class of a CDC communications interface.
pub const CLASS_COMMUNICATIONS: u8 = 0x02;

/// The interface class of a CDC data interface.
pub const CLASS_DATA: u8 = 0x0A;

/// CDC's `SET_LINE_CODING` request.
pub const SET_LINE_CODING: u8 = 0x20;

/// The direction bit of an endpoint address: set for IN, device to host.
const DIRECTION_IN: u8 = 0x80;

/// Linux's `USB_DEVICE_MAJOR`, the major number of a usbfs node, `/dev/bus/usb/BBB/DDD`. Android
/// shares it.
pub const USB_DEVICE_MAJOR: u64 = 189;

/// The major number in `dev`, a device number as `stat`'s `st_rdev` gives it on Linux and Android:
/// `((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)`.
#[must_use]
pub fn device_major(dev: u64) -> u64 {
    ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)
}

/// CDC's `SET_LINE_CODING` payload for `baud`: one stop bit, no parity, eight data bits.
#[must_use]
pub fn line_coding(baud: u32) -> [u8; 7] {
    let rate = baud.to_le_bytes();
    // dwDTERate, bCharFormat (0: one stop bit), bParityType (0: none), bDataBits.
    [rate[0], rate[1], rate[2], rate[3], 0, 0, 8]
}

/// One interface of a device's active configuration, as [`choose`] and [`hci::choose`] read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceInfo {
    /// `bInterfaceNumber`.
    pub number: u8,
    /// `bAlternateSetting`. Only the default, 0, is read: a claimed interface starts in it.
    pub alternate: u8,
    /// `bInterfaceClass`.
    pub class: u8,
    /// `bInterfaceSubClass`.
    pub subclass: u8,
    /// `bInterfaceProtocol`.
    pub protocol: u8,
    /// Its endpoints.
    pub endpoints: Vec<EndpointInfo>,
}

/// One endpoint of an [`InterfaceInfo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndpointInfo {
    /// `bEndpointAddress`, the direction in its top bit.
    pub address: u8,
    /// Its transfer type.
    pub kind: EndpointKind,
}

/// An endpoint's transfer type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointKind {
    /// Bulk.
    Bulk,
    /// Interrupt.
    Interrupt,
    /// Control or isochronous, which nothing here uses.
    Other,
}

/// Where a CDC-ACM device's serial stream is: the interfaces to claim and the data endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The communications interface, which takes `SET_LINE_CODING`.
    pub communications: u8,
    /// The data interface, which carries the stream.
    pub data: u8,
    /// The data interface's bulk IN endpoint.
    pub bulk_in: u8,
    /// The data interface's bulk OUT endpoint.
    pub bulk_out: u8,
}

/// Why a device is not one [`choose`] can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    /// No interface of class 0x02.
    #[error("not a CDC-ACM device: no communications interface")]
    NoCommunications,
    /// No interface of class 0x0A.
    #[error("not a CDC-ACM device: no data interface")]
    NoData,
    /// The data interface lacks a bulk endpoint in one direction.
    #[error("not a CDC-ACM device: data interface {data} has no bulk {direction} endpoint")]
    NoBulk {
        /// The data interface's number.
        data: u8,
        /// `IN` or `OUT`.
        direction: &'static str,
    },
}

/// The [`Layout`] of a CDC-ACM device with `interfaces`: the first communications interface, the
/// first data interface, and that data interface's bulk endpoints.
///
/// # Errors
/// [`LayoutError`] naming what the device lacks.
pub fn choose(interfaces: &[InterfaceInfo]) -> Result<Layout, LayoutError> {
    let default = || interfaces.iter().filter(|interface| interface.alternate == 0);
    let communications = default()
        .find(|interface| interface.class == CLASS_COMMUNICATIONS)
        .ok_or(LayoutError::NoCommunications)?;
    let data =
        default().find(|interface| interface.class == CLASS_DATA).ok_or(LayoutError::NoData)?;
    let bulk = |inward: bool| {
        data.endpoints
            .iter()
            .find(|endpoint| {
                endpoint.kind == EndpointKind::Bulk
                    && (endpoint.address & DIRECTION_IN != 0) == inward
            })
            .map(|endpoint| endpoint.address)
    };
    let missing = |direction| LayoutError::NoBulk { data: data.number, direction };
    Ok(Layout {
        communications: communications.number,
        data: data.number,
        bulk_in: bulk(true).ok_or_else(|| missing("IN"))?,
        bulk_out: bulk(false).ok_or_else(|| missing("OUT"))?,
    })
}

/// The name a device reached through a descriptor goes by, in place of a path: `usb:` and its
/// vendor and product IDs.
#[must_use]
pub fn port_name(vid: u16, pid: u16) -> String {
    format!("usb:{vid:04x}:{pid:04x}")
}

/// The one [`PortCandidate`] a descriptor reaches, from what its device descriptor says.
#[must_use]
pub fn candidate(
    vid: u16,
    pid: u16,
    product: Option<String>,
    manufacturer: Option<String>,
    serial: Option<String>,
) -> PortCandidate {
    let name = port_name(vid, pid);
    PortCandidate {
        path: name.clone(),
        device: name,
        vid: Some(vid),
        pid: Some(pid),
        product,
        manufacturer,
        serial,
    }
}

/// Linux's `EPERM`, the same number on Android.
const EPERM: u32 = 1;
/// Linux's `EACCES`, the same number on Android.
const EACCES: u32 = 13;

/// The seam's error for an open of `port` that failed with `source`, whose OS error number is
/// `os_error`: a refusal for permission is [`TransportError::Forbidden`], as the seam asks.
///
/// `nusb` words a refused claim as a plain failure, so the number is read too.
#[must_use]
pub fn open_failure(port: &str, os_error: Option<u32>, source: io::Error) -> TransportError {
    if source.kind() == io::ErrorKind::PermissionDenied || matches!(os_error, Some(EPERM | EACCES))
    {
        return TransportError::Forbidden { port: port.to_owned() };
    }
    TransportError::Open { port: port.to_owned(), source }
}

#[cfg(test)]
mod tests {
    use wartui_bridge::ports::{CH343_PID, CH343_VID, could_be_a_bridge, is_ch343};
    use wartui_proto::link::HOST_BAUD;

    use super::*;

    /// A CH343 as it describes itself: a communications interface with an interrupt endpoint,
    /// then a data interface with its two bulk endpoints.
    fn ch343() -> Vec<InterfaceInfo> {
        vec![
            InterfaceInfo {
                number: 0,
                alternate: 0,
                class: CLASS_COMMUNICATIONS,
                subclass: 0x02,
                protocol: 0x01,
                endpoints: vec![EndpointInfo { address: 0x83, kind: EndpointKind::Interrupt }],
            },
            InterfaceInfo {
                number: 1,
                alternate: 0,
                class: CLASS_DATA,
                subclass: 0,
                protocol: 0,
                endpoints: vec![
                    EndpointInfo { address: 0x02, kind: EndpointKind::Bulk },
                    EndpointInfo { address: 0x82, kind: EndpointKind::Bulk },
                ],
            },
        ]
    }

    #[test]
    fn usb_line_coding_encodes_host_baud_when_asked() {
        // 4,000,000 is 0x003D0900, little-endian first.
        assert_eq!(line_coding(HOST_BAUD), [0x00, 0x09, 0x3D, 0x00, 0, 0, 8]);
    }

    #[test]
    fn usb_interfaces_choose_cdc_data_endpoints_when_device_is_cdc_acm() {
        let layout = choose(&ch343()).unwrap();
        assert_eq!(layout, Layout { communications: 0, data: 1, bulk_in: 0x82, bulk_out: 0x02 });
    }

    #[test]
    fn usb_interfaces_skip_alternate_settings_when_choosing() {
        let mut interfaces = ch343();
        let mut alternate = interfaces[1].clone();
        alternate.number = 2;
        alternate.alternate = 1;
        interfaces.insert(0, alternate);
        assert_eq!(choose(&interfaces).unwrap().data, 1);
    }

    #[test]
    fn usb_interfaces_refuse_device_when_no_data_interface() {
        let mut interfaces = ch343();
        interfaces.pop();
        assert_eq!(choose(&interfaces), Err(LayoutError::NoData));
        assert_eq!(LayoutError::NoData.to_string(), "not a CDC-ACM device: no data interface");
    }

    #[test]
    fn usb_interfaces_refuse_device_when_no_communications_interface() {
        let mut interfaces = ch343();
        interfaces.remove(0);
        assert_eq!(choose(&interfaces), Err(LayoutError::NoCommunications));
    }

    #[test]
    fn usb_interfaces_refuse_device_when_data_interface_lacks_bulk_out() {
        let mut interfaces = ch343();
        interfaces[1].endpoints.retain(|endpoint| endpoint.address & DIRECTION_IN != 0);
        assert_eq!(choose(&interfaces), Err(LayoutError::NoBulk { data: 1, direction: "OUT" }));
    }

    /// The kernel's encoding of a device number, the inverse of [`device_major`].
    fn dev(major: u64, minor: u64) -> u64 {
        ((major & 0xfff) << 8) | (minor & 0xff) | ((minor & !0xff) << 12) | ((major & !0xfff) << 32)
    }

    #[test]
    fn usb_device_major_reads_usb_major_when_minor_is_small() {
        assert_eq!(device_major((189 << 8) | 4), USB_DEVICE_MAJOR);
    }

    #[test]
    fn usb_device_major_reads_major_when_minor_is_above_255() {
        assert_eq!(device_major(dev(189, 300)), USB_DEVICE_MAJOR);
    }

    #[test]
    fn usb_device_major_reads_major_when_it_is_above_4095() {
        assert_eq!(device_major(dev(5000, 7)), 5000);
    }

    #[test]
    fn usb_candidate_names_ch343_when_built_from_its_ids() {
        let candidate = candidate(CH343_VID, CH343_PID, None, None, Some("AAAAAAAAAA".to_owned()));
        assert_eq!(candidate.path, "usb:1a86:55d3");
        assert_eq!(candidate.device, candidate.path);
        // The sweep opens only what could be a bridge, so the name must pass that test.
        assert!(is_ch343(&candidate) && could_be_a_bridge(&candidate));
    }

    #[test]
    fn usb_open_words_refusal_as_forbidden_when_claim_is_denied() {
        let refused = open_failure("usb:1a86:55d3", Some(EACCES), io::Error::other("claim"));
        assert!(matches!(&refused, TransportError::Forbidden { port } if port == "usb:1a86:55d3"));
        let busy = open_failure("usb:1a86:55d3", Some(16), io::Error::other("busy"));
        assert!(matches!(busy, TransportError::Open { .. }));
    }
}
