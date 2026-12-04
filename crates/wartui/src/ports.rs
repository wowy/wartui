//! The serial ports the host link reaches, picked once per process.
//!
//! A terminal with serial ports of its own reaches the bridge through them
//! (`wartui_desktop::serial_ports`). One handed a USB descriptor with `--usb-fd`, as `termux-usb`
//! hands one on Android, reaches the bridge's CH343 through that descriptor alone
//! (`wartui_usb::FdPorts`). On Android without `--usb-fd`:
//!
//! - Run by the terminal app, which names its socket in `WARTUI_APP_SOCKET`, wartui asks the app
//!   for the CH343's descriptor over that socket and reaches the bridge through it
//!   (`app_socket::usb::AppPorts`). One set of ports serves the process, so the app is
//!   asked once and the grant is held.
//! - With neither, a terminal has no way to the bridge over USB, and its ports say so on every
//!   call rather than reading as none attached.
//!
//! Every command that opens the host link asks [`attached`]. The GPS search stays on the
//! desktop's ports: it never opens a CH343, and on Android it finds nothing.

use std::sync::{Arc, OnceLock};

use anyhow::Result;
use wartui_bridge::pipe::Ports;

/// What [`init`] set up from a descriptor. Unset means the platform's own ports.
static ATTACHED: OnceLock<Arc<dyn Ports>> = OnceLock::new();

/// Adopt `usb_fd`, when given, as the host link's ports. Called once, before any command runs.
///
/// # Errors
/// When the descriptor cannot be adopted or is not a CDC-ACM device, on an OS that hands no
/// program a USB descriptor, or on 32-bit MIPS.
pub fn init(usb_fd: Option<i32>) -> Result<()> {
    let Some(raw) = usb_fd else { return Ok(()) };
    let ports = over_descriptor(raw)?;
    if ATTACHED.set(ports).is_err() {
        anyhow::bail!("--usb-fd was adopted twice");
    }
    Ok(())
}

/// The host link's ports: the descriptor's, else the platform's.
pub fn attached() -> Arc<dyn Ports> {
    ATTACHED.get().map_or_else(platform, Arc::clone)
}

#[cfg(all(any(target_os = "linux", target_os = "android"), not(target_arch = "mips")))]
fn over_descriptor(raw: i32) -> Result<Arc<dyn Ports>> {
    // One line each, naming the flag: the operator typed a number, or a script passed one.
    let fd = wartui_usb::adopt(raw).map_err(|e| anyhow::anyhow!("--usb-fd {raw}: {e}"))?;
    let ports = wartui_usb::FdPorts::new(fd).map_err(|e| anyhow::anyhow!("--usb-fd {raw}: {e}"))?;
    Ok(Arc::new(ports))
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn over_descriptor(_raw: i32) -> Result<Arc<dyn Ports>> {
    anyhow::bail!("--usb-fd works on Linux and Android only; this OS hands no program a USB device")
}

#[cfg(all(any(target_os = "linux", target_os = "android"), target_arch = "mips"))]
fn over_descriptor(_raw: i32) -> Result<Arc<dyn Ports>> {
    anyhow::bail!("--usb-fd is not built for 32-bit MIPS; use the device's own serial ports")
}

#[cfg(not(target_os = "android"))]
fn platform() -> Arc<dyn Ports> {
    wartui_desktop::serial_ports()
}

#[cfg(target_os = "android")]
fn platform() -> Arc<dyn Ports> {
    // `attached` asks on every call, and the app's grant belongs to one set of ports.
    static APP: OnceLock<Option<Arc<dyn Ports>>> = OnceLock::new();
    APP.get_or_init(|| {
        let socket = crate::app_socket::path()?;
        let ports = crate::app_socket::usb::AppPorts::new(socket, |fd| {
            let ports = wartui_usb::FdPorts::new(fd).map_err(|e| e.to_string())?;
            Ok(Arc::new(ports) as Arc<dyn Ports>)
        });
        Some(Arc::new(ports) as Arc<dyn Ports>)
    })
    .clone()
    .unwrap_or_else(|| Arc::new(NoPorts))
}

/// Why a terminal on Android reaches no bridge without a descriptor or the app's socket, and what
/// to run instead.
#[cfg(target_os = "android")]
const NO_PORTS: &str = "a terminal on Android has no serial ports: run wartui through \
                        termux-usb, as `wartui-usb` does (tools/termux/wartui-usb)";

/// A terminal on Android's ports without a descriptor or the app's socket: every call fails with
/// [`NO_PORTS`].
#[cfg(target_os = "android")]
#[derive(Debug)]
struct NoPorts;

#[cfg(target_os = "android")]
impl Ports for NoPorts {
    fn list(
        &self,
    ) -> Result<Vec<wartui_bridge::ports::PortCandidate>, wartui_bridge::TransportError> {
        Err(wartui_bridge::TransportError::Enumerate(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            NO_PORTS,
        )))
    }

    fn open(
        &self,
        candidate: &wartui_bridge::ports::PortCandidate,
    ) -> Result<Box<dyn wartui_bridge::pipe::SerialPipe>, wartui_bridge::TransportError> {
        Err(wartui_bridge::TransportError::Open {
            port: candidate.path.clone(),
            source: std::io::Error::new(std::io::ErrorKind::Unsupported, NO_PORTS),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::init;

    #[test]
    fn ports_init_does_nothing_when_no_descriptor_is_given() {
        init(None).unwrap();
        // So `attached` stays the platform's ports.
        assert!(super::ATTACHED.get().is_none());
    }
}
