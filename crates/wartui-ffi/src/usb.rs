//! The phone's USB port, as the app core's serial ports: [`UsbPorts`].
//!
//! **The phone hands over a descriptor, and what it must close depends on how the hand-over
//! ends.** Android's `UsbManager` opens the device, and the phone detaches a descriptor from its
//! owner and gives [`UsbPorts::attach`] the number:
//!
//! | `attach` ends in | Who closes the descriptor |
//! |---|---|
//! | success | The library, at [`UsbPorts::detach`] or a later `attach` |
//! | [`UsbError::Unsupported`], [`UsbError::NotUsb`], [`UsbError::NotFound`] | The phone: the library never took it |
//! | [`UsbError::Device`] | Nobody: the library took it and has closed it |
//! | a cancellation | Not known: the library may hold it. So the phone lets every `attach` finish |
//!
//! A descriptor closed twice closes whatever the process has since opened under its number, so the
//! phone closes one only in the second row's cases.
//!
//! **The port stays offered when a link over it ends**, so a link that reconnects finds it. A
//! replug is a new descriptor: `detach`, then `attach`, and the link that lost the first finds the
//! second when it lists the ports again. A detached descriptor closes once any link over it has
//! ended, which a pulled cable ends at once.
//!
//! **An open never waits behind the lock, nor holds it.** It can take a few seconds, the wait for
//! the last link's handles to close among them (`wartui_usb`'s `fd.rs`), and [`UsbPorts::detach`]
//! comes from the phone's main thread, so what is attached is cloned out first.
//!
//! **[`UsbError::Device`]'s detail is a line for the phone to show**, worded by what failed
//! (`wartui_mobile::wording`). The words of `nusb`, the OS and the runtime go to the log.
//!
//! **The object exists on every platform**, so Kotlin and Swift share one generated binding. Only
//! Linux and Android can open a device by its descriptor (`wartui_usb`'s `//!`). Elsewhere
//! `attach` says so and no port is ever offered.

use std::io;
use std::sync::Arc;

use wartui_bridge::TransportError;
use wartui_bridge::pipe::{Ports, SerialPipe};
use wartui_bridge::ports::PortCandidate;

use platform::Attached;

/// Why [`UsbPorts::attach`] offers no device.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum UsbError {
    /// This platform has no USB link. The descriptor is still the phone's to close.
    #[error("this platform has no USB link")]
    Unsupported,
    /// The number names no USB device, or what it names could not be read. The descriptor is still
    /// the phone's to close.
    #[error("the descriptor is not a USB device's")]
    NotUsb,
    /// No descriptor of this process has the number, so there is none to close.
    #[error("no such descriptor is open")]
    NotFound,
    /// The device is not one a link runs over, or it did not give its serial number, which a link
    /// finds it again by. The library took the descriptor and has closed it, so the phone must not.
    /// `detail` is the phone's line for why, with no stack's words.
    #[error("the USB device cannot be used: {detail}")]
    Device { detail: String },
}

/// The phone's USB port: the one device the phone has handed over, or none. Give it to
/// `WartuiApp.start`, whose `ConnectUsb` opens it.
///
/// The phone makes its `attach` and `detach` calls one at a time, in the order the cable went in
/// and out.
#[derive(Debug, Default, uniffi::Object)]
pub struct UsbPorts {
    attached: Attached,
}

#[uniffi::export]
impl UsbPorts {
    /// A port with nothing on it.
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Offer the device behind `fd`, a descriptor Android's `UsbManager` opened and the phone has
    /// detached from its owner, in place of any offered before. It reads the device, which can
    /// take over a second. Let it finish: a canceled one may already own the descriptor.
    ///
    /// On success the library owns the descriptor, and closes it at [`Self::detach`] or the next
    /// `attach`, once any link over it has ended. A failure leaves the device offered before as
    /// it was.
    ///
    /// # Errors
    /// [`UsbError::Unsupported`], [`UsbError::NotUsb`] and [`UsbError::NotFound`] leave `fd` the
    /// phone's to close. [`UsbError::Device`] has closed it.
    pub async fn attach(&self, fd: i32) -> Result<(), UsbError> {
        self.attached.attach(fd).await
    }

    /// Offer nothing, as when the cable comes out. The descriptor closes once any link over it has
    /// ended. With nothing attached it does nothing.
    pub fn detach(&self) {
        self.attached.detach();
    }
}

impl Ports for UsbPorts {
    fn list(&self) -> Result<Vec<PortCandidate>, TransportError> {
        self.attached.now().map_or_else(|| Ok(Vec::new()), |ports| ports.list())
    }

    fn open(&self, candidate: &PortCandidate) -> Result<Box<dyn SerialPipe>, TransportError> {
        let Some(ports) = self.attached.now() else {
            let unplugged = io::Error::new(io::ErrorKind::NotFound, "the device was unplugged");
            return Err(TransportError::open(candidate.path.clone(), &unplugged));
        };
        ports.open(candidate)
    }
}

/// What is attached, where a descriptor opens a device.
#[cfg(any(target_os = "linux", target_os = "android"))]
mod platform {
    use std::io::ErrorKind;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use wartui_bridge::pipe::Ports;
    use wartui_mobile::wording;
    use wartui_usb::{FdError, FdPorts, adopt};

    use super::UsbError;
    use crate::runtime::runtime;

    type Slot = Mutex<Option<Arc<FdPorts>>>;

    #[derive(Debug, Default)]
    pub(super) struct Attached(Arc<Slot>);

    impl Attached {
        /// The descriptor is adopted before the first await, and the work that then owns it runs
        /// to its end on the runtime whether or not the caller still waits.
        pub(super) async fn attach(&self, fd: i32) -> Result<(), UsbError> {
            let owned = adopt(fd).map_err(|error| match error.kind() {
                ErrorKind::NotFound => UsbError::NotFound,
                // `InvalidInput`, or an error reading what it is: not taken either way.
                _ => {
                    tracing::warn!(descriptor = fd, %error, "USB descriptor refused");
                    UsbError::NotUsb
                }
            })?;
            let slot = Arc::clone(&self.0);
            let reading = runtime().spawn_blocking(move || {
                let ports = FdPorts::new(owned)?;
                let before = held(&slot).replace(Arc::new(ports));
                // Closes the last device's descriptor, past the lock.
                drop(before);
                Ok::<(), wartui_usb::FdError>(())
            });
            match reading.await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => {
                    tracing::warn!(descriptor = fd, %error, "USB device not offered");
                    Err(UsbError::Device { detail: detail(&error) })
                }
                // A panic, whose unwinding closed the descriptor.
                Err(error) => {
                    tracing::warn!(descriptor = fd, %error, "reading the USB device panicked");
                    Err(UsbError::Device { detail: wording::USB_DEVICE_NOT_OPENED.to_owned() })
                }
            }
        }

        pub(super) fn detach(&self) {
            let before = held(&self.0).take();
            // Closes the descriptor, past the lock.
            drop(before);
        }

        pub(super) fn now(&self) -> Option<Arc<dyn Ports>> {
            held(&self.0).clone().map(|ports| ports as Arc<dyn Ports>)
        }
    }

    fn held(slot: &Slot) -> MutexGuard<'_, Option<Arc<FdPorts>>> {
        slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the phone shows for `error`: what failed, never `nusb`'s or the OS's words, which
    /// [`Attached::attach`] logs. Only the serial number's line is `wartui_usb`'s own, worded for
    /// the phone.
    pub(super) fn detail(error: &FdError) -> String {
        match error {
            FdError::Layout(_) => wording::NOT_DATA_PORT.to_owned(),
            FdError::Device(_) | FdError::Configuration(_) => {
                wording::USB_DEVICE_NOT_OPENED.to_owned()
            }
            // Its text leaves its source out.
            FdError::SerialNumber(_) => error.to_string(),
        }
    }

    #[cfg(test)]
    mod tests {
        use wartui_mobile::wording;
        use wartui_usb::{FdError, LayoutError};

        use super::detail;

        #[test]
        fn usb_detail_names_no_stack_words_when_device_is_not_cdc_acm() {
            let layouts = [
                LayoutError::NoCommunications,
                LayoutError::NoData,
                LayoutError::NoBulk { data: 1, direction: "IN" },
                LayoutError::NoBulk { data: 1, direction: "OUT" },
            ];
            for layout in layouts {
                let error = FdError::Layout(layout);
                // The library's own text names CDC-ACM.
                assert!(error.to_string().contains("CDC-ACM"), "{error}");
                let shown = detail(&error);
                assert_eq!(shown, wording::NOT_DATA_PORT, "{error}");
                assert_eq!(wartui_bridge::reasons::stack_words_in(&shown), None, "{shown}");
            }
        }

        #[test]
        fn usb_detail_says_replug_when_device_does_not_open() {
            // `nusb`'s errors cannot be built outside it, so the line itself is checked: the
            // mapping gives it for both, and for a panicked read.
            let shown = wording::USB_DEVICE_NOT_OPENED;
            assert_eq!(wartui_bridge::reasons::stack_words_in(shown), None, "{shown}");
            assert!(shown.ends_with("unplug it and plug it back in"), "{shown}");
        }
    }
}

/// Nothing, ever, where no descriptor opens a device.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
mod platform {
    use std::sync::Arc;

    use wartui_bridge::pipe::Ports;

    use super::UsbError;

    #[derive(Debug, Default)]
    pub(super) struct Attached;

    impl Attached {
        pub(super) async fn attach(&self, _fd: i32) -> Result<(), UsbError> {
            Err(UsbError::Unsupported)
        }

        pub(super) fn detach(&self) {}

        pub(super) fn now(&self) -> Option<Arc<dyn Ports>> {
            None
        }
    }
}
