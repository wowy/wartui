//! Finding an NMEA receiver among the host's serial ports.
//!
//! **A receiver is recognized by what it says, not what it is called.** Common pucks sit behind a
//! general-purpose USB-to-UART bridge (a Globalsat BU-353 is a Prolific, a bare module usually a
//! CP210x or CH340), and those vendor IDs are shared with every other adapter. So a vendor table
//! can order the search but never decide it. Reading NMEA off the port decides it.
//!
//! **The probe writes nothing**, unlike the bridge's, which must ask before anything answers.
//! Opening still has consequences: the kernel raises DTR and RTS on any tty it opens, so a board
//! wired for auto-reset on DTR reboots when listened to. An ESP32's USB Serial/JTAG does not
//! (`wartui_bridge::ports` says why). A port another program holds fails to open and is passed
//! over. That cost is why the search is kept to plausible receivers, not every device node.
//!
//! **It never opens an Espressif port.** [`wartui_bridge::ports::could_be_a_receiver`] leaves out
//! [`wartui_bridge::ports::is_wartui_board`], so the fleet's boards are never listed. The bridge
//! sweep writes into whatever it opens, and the two must not meet on one port.
//!
//! **The vendor ID says which of a u-blox's ports is read** ([`link_of`]). Only a u-blox's own USB
//! shows u-blox's vendor ID, since a puck behind a USB-to-UART chip shows the chip's. A receiver
//! read there gets its sentences on USB, and its rate has no line to fit
//! ([`wartui_core::receiver::ReceiverLink`]).
//!
//! **A search can be held to one USB port of the host** ([`is_behind`]), for a host whose own
//! hardware has serial ports that pass for receivers. Where a port is plugged in is then what keeps
//! them out, since a vendor ID does not.

use std::path::Path;
use std::time::Duration;

use wartui_bridge::ports::{self, PortCandidate};

use wartui_core::gps::Lines;
use wartui_core::nmea::Nmea;
use wartui_core::receiver::ReceiverLink;

/// Line rates to try, in the order they are worth trying.
///
/// Highest first. A USB-CDC receiver ignores the rate and settles on the first rung, and unless it
/// is a u-blox, whose own USB is never capped whatever the rung, the rate written to it is capped
/// by that rung's bytes a second ([`wartui_core::receiver::rate_for`]). So the first rung must
/// carry the highest rate with the sky on. A receiver behind a USB-to-UART chip is found once the
/// rung matches, each wrong rung costing one [`PROBE_WINDOW`], so a 9600 puck is found in the third
/// window. 9600 is what most receivers ship at, u-blox modules are often set to 38400, and 4800 is
/// the NMEA 0183 standard on older pucks.
pub const BAUD_LADDER: [u32; 4] = [115_200, 38_400, 9_600, 4_800];

/// How many sentences must pass their checksum before an *unknown* port is believed to be a
/// receiver.
///
/// Two, not one. The checksum is an eight-bit XOR, so text spew passes about once in 256 lines,
/// often enough with four rates tried on every port. Two in one window is not chance. A port the
/// operator named needs only its rate found, and one valid sentence answers that. Two would rule
/// out a receiver set to one sentence a second, a real configuration.
pub const SENTENCES_TO_BELIEVE: usize = 2;

/// How many are enough on a port the operator named. See [`SENTENCES_TO_BELIEVE`].
pub const SENTENCES_ON_A_NAMED_PORT: usize = 1;

/// How long one port at one rate is listened to: well over one cycle of a 1 Hz receiver, so a whole
/// sentence lands even if the window opens mid-sentence.
pub const PROBE_WINDOW: Duration = Duration::from_millis(1_200);

/// Words a device puts in its own USB strings when it wants to be found.
const HINTS: [&str; 6] = ["gps", "gnss", "glonass", "u-blox", "ublox", "navi"];

/// u-blox's USB vendor ID, which only a u-blox's own USB shows.
pub const UBLOX_VID: u16 = 0x1546;

/// Vendors whose devices are only ever receivers.
const RECEIVER_VIDS: [u16; 3] = [
    UBLOX_VID, // u-blox
    0x091E,    // Garmin
    0x1BD2,    // STMicroelectronics-based SiRF pucks
];

/// How many sentences in this sample passed their checksum.
/// Lines are reassembled as the reader does, so a sample starting or ending mid-sentence is treated
/// as the live stream would treat it: the leading fragment fails.
#[must_use]
pub fn sentences_in(sample: &[u8]) -> usize {
    let mut lines = Lines::default();
    let mut nmea = Nmea::new();
    let mut believed = 0;
    lines.push(sample, |line| {
        if nmea.parse(line).is_ok() {
            believed += 1;
        }
    });
    believed
}

/// Whether this sample is an unknown port turning out to be a receiver.
#[must_use]
pub fn looks_like_nmea(sample: &[u8]) -> bool {
    sentences_in(sample) >= SENTENCES_TO_BELIEVE
}

/// The ports worth listening to, best first.
/// `reserved` is whatever the operator named as the bridge. Espressif boards are already absent
/// (`could_be_a_receiver`), but a `--device` given as a bare path is opened as given, so it is
/// named here too.
#[must_use]
pub fn candidates(attached: Vec<PortCandidate>, reserved: &[String]) -> Vec<PortCandidate> {
    let mut found: Vec<PortCandidate> = attached
        .into_iter()
        .filter(ports::could_be_a_receiver)
        .filter(|candidate| {
            !reserved.iter().any(|held| {
                same_device(held, &candidate.path) || same_device(held, &candidate.device)
            })
        })
        .collect();
    // Sorted, not filtered: the hint only decides order. A bare module behind a CP2102 says nothing
    // about itself and is still usually the receiver.
    found.sort_by_key(|candidate| (rank(candidate), candidate.path.clone()));
    found
}

/// Which of its receiver's ports the port at `path` reads, by its entry in `attached`, compared by
/// path or device: a u-blox's own USB when it shows [`UBLOX_VID`], else a serial line. A port not
/// in `attached` is a serial line, which caps its rate by the baud.
#[must_use]
pub fn link_of(attached: &[PortCandidate], path: &str) -> ReceiverLink {
    let listed = attached.iter().find(|candidate| {
        same_device(path, &candidate.path) || same_device(path, &candidate.device)
    });
    if listed.is_some_and(|candidate| candidate.vid == Some(UBLOX_VID)) {
        ReceiverLink::OwnUsb
    } else {
        ReceiverLink::Serial
    }
}

/// Whether the serial port `device` is on the USB port at `location`, such as `1-1.1`, or on a hub
/// plugged in there. `sysfs` is where the kernel's `/sys` is.
///
/// The kernel nests each USB device's directory in its hub's, so the location is a component of the
/// port's own path, and a whole one: `1-1.10` is another port than `1-1.1`. A port that cannot be
/// looked up is not behind it, so a host with no sysfs has none.
pub(crate) fn is_behind(sysfs: &Path, device: &str, location: &str) -> bool {
    let Some(name) = Path::new(device).file_name() else { return false };
    std::fs::canonicalize(sysfs.join("class/tty").join(name))
        .is_ok_and(|at| at.components().any(|part| part.as_os_str() == location))
}

/// Whether two names reach one device. A port answers to its device node, a `by-id` link and a
/// `by-path` one. The operator names whichever is handy and the enumeration the most stable, so
/// comparing strings misses half the time, and that half opens the bridge's port under the
/// transport.
fn same_device(one: &str, other: &str) -> bool {
    if one == other {
        return true;
    }
    match (std::fs::canonicalize(one), std::fs::canonicalize(other)) {
        (Ok(one), Ok(other)) => one == other,
        // A name that resolves to nothing is not the same device as anything, and
        // two that both resolve to nothing are not each other.
        _ => false,
    }
}

/// How promising a port looks before anything has been read from it.
fn rank(candidate: &PortCandidate) -> u8 {
    let says_so = |text: &Option<String>| {
        text.as_deref().is_some_and(|text| {
            let text = text.to_ascii_lowercase();
            HINTS.iter().any(|hint| text.contains(hint))
        })
    };
    if says_so(&candidate.product) || says_so(&candidate.manufacturer) {
        return 0;
    }
    if candidate.vid.is_some_and(|vid| RECEIVER_VIDS.contains(&vid)) {
        return 1;
    }
    2
}

/// Try each port at each rate until one is a receiver. `sample` does the reading, kept out so the
/// choosing is tested against recorded streams, not whatever is plugged in.
pub fn settle<'a>(
    ports: &'a [PortCandidate],
    ladder: &[u32],
    needed: usize,
    mut sample: impl FnMut(&str, u32) -> Vec<u8>,
) -> Option<(&'a str, u32)> {
    for candidate in ports {
        for &baud in ladder {
            if sentences_in(&sample(&candidate.path, baud)) >= needed {
                return Some((&candidate.path, baud));
            }
        }
    }
    None
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use std::path::Path;

    use super::is_behind;

    /// Put the port `name` in the scratch sysfs at `sysfs`, on the USB device at `at`, a path of
    /// locations such as `1-1/1-1.1`. A port already there moves.
    pub(crate) fn plug(sysfs: &Path, name: &str, at: &str) {
        let last = at.rsplit('/').next().expect("a location");
        let port = sysfs.join(format!("devices/usb1/{at}/{last}:1.0/{name}/tty/{name}"));
        std::fs::create_dir_all(&port).expect("a directory");
        let class = sysfs.join("class/tty");
        std::fs::create_dir_all(&class).expect("a directory");
        let link = class.join(name);
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&port, &link).expect("a link");
    }

    #[test]
    fn discover_finds_port_behind_location_when_it_is_there_or_on_a_hub_there() {
        let sysfs = tempfile::tempdir().expect("a temp dir");
        plug(sysfs.path(), "ttyUSB0", "1-1/1-1.1");
        plug(sysfs.path(), "ttyUSB1", "1-1/1-1.1/1-1.1.2");
        for device in ["/dev/ttyUSB0", "/dev/ttyUSB1"] {
            assert!(is_behind(sysfs.path(), device, "1-1.1"), "{device}");
        }
    }

    #[test]
    fn discover_finds_no_port_behind_location_when_it_is_elsewhere_or_unknown() {
        let sysfs = tempfile::tempdir().expect("a temp dir");
        plug(sysfs.path(), "ttyACM0", "1-1/1-1.3");
        plug(sysfs.path(), "ttyUSB0", "1-1/1-1.10");
        let links = "/dev/serial/by-id/usb-a_receiver-if00";
        for device in ["/dev/ttyACM0", "/dev/ttyUSB0", "/dev/ttyUSB7", links, "", "/dev/.."] {
            assert!(!is_behind(sysfs.path(), device, "1-1.1"), "{device}");
        }
        assert!(!is_behind(&sysfs.path().join("none"), "/dev/ttyACM0", "1-1.3"), "no sysfs");
    }
}
