//! The node's console: one line of text at a time, out of the USB serial port.
//!
//! **Interrupts stay on while a line prints.** The bus re-arms its SPI transfer from an interrupt
//! on CS ([`crate::bus`]), between transfers the P4 clocks at most 25 ms apart, and the Wi-Fi task
//! has to run. A slow host can hold a line for longer than that. So [`line`] holds [`TX`]'s lock,
//! which masks interrupts, only to take the transmitter out and to put it back, and writes with
//! the lock released. A logging crate such as `esp-log` writes and flushes a whole line inside a
//! critical section, and puts its level ahead of the text.
//!
//! **Losing a line is right, and losing a sweep is not.** Each wait for the host ends after
//! [`HOST_WAIT`], and the first to run out drops the rest of the line. esp-hal's driver remembers
//! it: every later write fails at once until the host takes what the FIFO holds. So a node nobody
//! watches pays for one wait, not one a line.
//!
//! **A line finds no transmitter before [`start`], or while another line has it, and prints
//! nothing.** That is what a panic inside a line meets. Its text is not printed, but
//! `last_panic::record` has already kept it, and the next boot prints it and sends it to the P4. A
//! panic before [`start`] goes the same way. Nothing here waits for the transmitter to come back,
//! so a panic cannot deadlock on it.

use core::fmt::{self, Write};

use esp_hal::Blocking;
use esp_hal::peripherals::{GPIO13, GPIO14, USB_DEVICE};
use esp_hal::time::Duration;
use esp_hal::usb::usb_serial_jtag::{Config, TxConfig, UsbSerialJtag, UsbSerialJtagTx};
use esp_sync::NonReentrantMutex;

/// How long one wait for the host to take a packet lasts.
///
/// Every wait comes out of a dwell, so this is well under the driver's default of 50 ms.
const HOST_WAIT: Duration = Duration::from_millis(10);

type Tx = UsbSerialJtagTx<'static, Blocking>;

/// The transmitter, when no line is being written.
static TX: NonReentrantMutex<Option<Tx>> = NonReentrantMutex::new(None);

/// Open the console. Where the driver refuses, every [`line`] prints nothing.
///
/// The pins are the port's own D+ and D-.
pub fn start(usb: USB_DEVICE<'static>, dp: GPIO14<'static>, dm: GPIO13<'static>) {
    let tx = TxConfig::default().with_timeout(HOST_WAIT);
    if let Ok(port) = UsbSerialJtag::new(usb, dp, dm, Config::default().with_tx(tx)) {
        let (_, tx) = port.split();
        put_back(tx);
    }
}

/// Print `args` and a `\n`, or as much as the host takes in time.
pub fn line(args: fmt::Arguments) {
    let Some(tx) = TX.with(Option::take) else {
        return;
    };
    let mut out = Line(tx);
    if out.write_fmt(args).and_then(|()| out.write_str("\n")).is_ok() {
        // A timeout here leaves the end of the line in the FIFO, for a host that reads it later.
        let _ = out.0.flush();
    }
    put_back(out.0);
}

fn put_back(tx: Tx) {
    TX.with(|slot| *slot = Some(tx));
}

/// Writes fragments to the FIFO and flushes none of them.
///
/// The driver's own `fmt::Write` flushes after every fragment, which waits for the host once for
/// each `{}` in a line.
struct Line(Tx);

impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut rest = s.as_bytes();
        while !rest.is_empty() {
            let written = self.0.write(rest).map_err(|_| fmt::Error)?;
            rest = &rest[written..];
        }
        Ok(())
    }
}
