//! The host's health ([`Health`]) as a Raspberry Pi running Linux reports it, which
//! [`wartui_core::runtime::drive`] takes as its health reader. [`Health`] says what each value
//! means.
//!
//! `throttled` is asked the way `vcgencmd get_throttled` asks: a `GET_GENCMD_RESULT`
//! property-mailbox message through the `_IOWR(100, 0, char *)` ioctl on `/dev/vcio_gencmd`. That
//! is the only route the CM5 kernel gives an unprivileged user:
//!
//! - sysfs has no `get_throttled` attribute on it.
//! - `/dev/vcio` answers the same ioctl but is root-only.
//! - `/dev/vcio_gencmd` is the gencmd-only node, and opens for an unprivileged user.
//!
//! Spawning `vcgencmd` would fork and exec every sample and depend on its install. The ioctl is the
//! one `unsafe` call here, kept to `mailbox_call` (AGENTS.md lists the host's others).
//!
//! `soc_temp_mc` is thermal zone 0, which is the SoC on a Pi and some sensor or other
//! on anything else running Linux, so a laptop records it too. On a host with no
//! `thermal_zone0` directory it is the power-supply battery gauge's `temp`, in tenths of a degree:
//! the Pager's bq27546, the reading its About menu shows in whole degrees. A zone that exists but
//! fails a read gives `None`, not the gauge's, so the column never switches sensors mid-capture.
//! The Pager's Wi-Fi chip has a temperature too, in hwmon, but the device does not show it, and a
//! capture records what the device shows its owner.
//!
//! `battery_mv` and `battery_ma` come from the battery's fuel gauge, whichever of two the host has:
//!
//! - hwmon device `battery`, the HackberryPi's MAX17048: `in0_input` in mV and `curr1_input` in mA.
//! - failing that, the first `power_supply` of type `Battery`, the Pager's bq27546: `voltage_now`
//!   in µV and `current_now` in µA, scaled to mV and mA.
//!
//! Both read current positive while charging. Some power-supply drivers, such as a laptop's ACPI
//! `BAT0`, report current unsigned, so a power-supply gauge takes its sign from `status` when that
//! reads `Charging` or `Discharging`.
//!
//! `battery_pct` is the power-supply gauge's `capacity`, kept only when it reads 0 to 100. The
//! hwmon gauge has none.
//!
//! Linux gives type `Battery` to a mouse's, keyboard's or controller's battery too. Those carry a
//! `scope` of `Device`, so the reader skips them; the Pager's gauge has no `scope` at all. It also
//! skips a battery with no `voltage_now`, which has nothing to record.
//!
//! Device numbers and names change between boots and boards, so each sample finds the gauge by its
//! `name` or `type` file.
//!
//! Anything missing or unreadable is `None` rather than an error: off a Pi, or off Linux,
//! there is nothing to say, and the capture carries on either way.

use std::path::{Path, PathBuf};

use wartui_core::health::Health;

/// Read the running host's health.
#[must_use]
pub fn read() -> Health {
    Health { throttled: throttled(), ..read_from(Path::new("/")) }
}

/// The sysfs half of [`read`] against a tree rooted at `root` rather than `/`. The
/// throttle word comes from a device, not a file, so it is `None` here.
#[must_use]
pub fn read_from(root: &Path) -> Health {
    let gauge = Gauge::find(root);
    let zone = root.join("sys/class/thermal/thermal_zone0");
    let soc_temp_mc = if zone.exists() {
        read_int(&zone.join("temp"))
    } else {
        gauge.as_ref().and_then(Gauge::temp_mc)
    };
    Health {
        throttled: None,
        soc_temp_mc,
        battery_mv: gauge.as_ref().and_then(|g| g.read(g.voltage)),
        battery_ma: gauge.as_ref().and_then(Gauge::current),
        battery_pct: gauge.as_ref().and_then(Gauge::pct),
    }
}

/// The battery's fuel gauge: its directory, the files holding voltage and current, what their
/// values are divided by to give mV and mA, the files holding its temperature in tenths of a degree
/// and its charge in percent if it has them, and whether `status` gives the current's sign.
struct Gauge {
    dir: PathBuf,
    voltage: &'static str,
    current: &'static str,
    divisor: i32,
    temp: Option<&'static str>,
    capacity: Option<&'static str>,
    sign_from_status: bool,
}

impl Gauge {
    /// hwmon `battery` if there is one, else the first system `power_supply` of type `Battery`
    /// with a voltage.
    fn find(root: &Path) -> Option<Self> {
        let hwmon = || {
            let dir = class_entry(root, "hwmon", |dir| reads(dir, "name", "battery"))?;
            Some(Gauge {
                dir,
                voltage: "in0_input",
                current: "curr1_input",
                divisor: 1,
                temp: None,
                capacity: None,
                sign_from_status: false,
            })
        };
        let power_supply = || {
            let dir = class_entry(root, "power_supply", |dir| {
                reads(dir, "type", "Battery")
                    && !reads(dir, "scope", "Device")
                    && dir.join("voltage_now").is_file()
            })?;
            Some(Gauge {
                dir,
                voltage: "voltage_now",
                current: "current_now",
                divisor: 1000,
                temp: Some("temp"),
                capacity: Some("capacity"),
                sign_from_status: true,
            })
        };
        hwmon().or_else(power_supply)
    }

    fn read(&self, file: &str) -> Option<i32> {
        read_int(&self.dir.join(file)).map(|value| value / self.divisor)
    }

    /// The temperature in thousandths of a degree Celsius, from tenths.
    fn temp_mc(&self) -> Option<i32> {
        read_int(&self.dir.join(self.temp?))?.checked_mul(100)
    }

    /// The charge in percent, or `None` when the file is missing, not a number (a driver that
    /// cannot tell writes `Unknown`) or past 100.
    fn pct(&self) -> Option<u8> {
        let pct: u8 = read_text(&self.dir.join(self.capacity?))?.parse().ok()?;
        (pct <= 100).then_some(pct)
    }

    /// The current in mA, positive while charging.
    fn current(&self) -> Option<i32> {
        let ma = self.read(self.current)?;
        if !self.sign_from_status {
            return Some(ma);
        }
        Some(match read_text(&self.dir.join("status")).as_deref() {
            Some("Discharging") => -ma.saturating_abs(),
            Some("Charging") => ma.saturating_abs(),
            _ => ma,
        })
    }
}

fn read_text(path: &Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_owned())
}

fn read_int(path: &Path) -> Option<i32> {
    read_text(path)?.parse().ok()
}

/// Whether `dir`'s `file` reads exactly `value`.
fn reads(dir: &Path, file: &str, value: &str) -> bool {
    read_text(&dir.join(file)).is_some_and(|text| text == value)
}

/// The first `<root>/sys/class/<class>/*` directory that `matches`.
fn class_entry(root: &Path, class: &str, matches: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let mut dirs: Vec<_> = std::fs::read_dir(root.join("sys/class").join(class))
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    // Sorted, so which one is found does not depend on directory order.
    dirs.sort();
    dirs.into_iter().find(|dir| matches(dir))
}

// The guarded items from here to `parse_throttled` serve the Linux `throttled`. `test` keeps
// their tests running on every host.
/// The mailbox's value buffer, in bytes: room for the command going out and the reply
/// coming back. `vcgencmd` uses the same size.
#[cfg(any(target_os = "linux", test))]
const MAX_STRING: usize = 1024;

/// Six header words, the value buffer, and the end tag.
#[cfg(any(target_os = "linux", test))]
const WORDS: usize = 6 + MAX_STRING / 4 + 1;

/// The property tag that runs a gencmd command and returns its text.
#[cfg(any(target_os = "linux", test))]
const GET_GENCMD_RESULT: u32 = 0x0003_0080;

/// The value of word 1 in a reply the firmware processed.
#[cfg(any(target_os = "linux", test))]
const RESPONSE_SUCCESS: u32 = 0x8000_0000;

// Left unguarded so the assert below checks this number on every 64-bit host.
/// `_IOWR(100, 0, char *)`: direction read|write (3) in bits 30–31, the argument size
/// (a pointer) in bits 16–29, type 100 (`0x64`) in bits 8–15, number 0 in bits 0–7.
const MAILBOX_PROPERTY: u32 = (3 << 30) | ((size_of::<*mut u8>() as u32) << 16) | (100 << 8);

#[cfg(target_pointer_width = "64")]
const _: () = assert!(MAILBOX_PROPERTY == 0xC008_6400);

/// A property-mailbox message asking the firmware to run `command`, as `vcgencmd` builds
/// it. A command longer than the buffer allows is cut short to keep its terminating NUL.
#[cfg(any(target_os = "linux", test))]
fn gencmd_message(command: &str) -> [u32; WORDS] {
    let mut message = [0u32; WORDS];
    message[0] = (WORDS * 4) as u32;
    message[1] = 0; // process request
    message[2] = GET_GENCMD_RESULT;
    message[3] = MAX_STRING as u32;
    message[4] = 0; // request length
    message[5] = 0; // error response
    let mut text = [0u8; MAX_STRING];
    let len = command.len().min(MAX_STRING - 1);
    text[..len].copy_from_slice(&command.as_bytes()[..len]);
    let (chunks, _) = text.as_chunks::<4>();
    for (word, bytes) in message[6..6 + MAX_STRING / 4].iter_mut().zip(chunks) {
        *word = u32::from_ne_bytes(*bytes);
    }
    // The last word is the end tag, already 0.
    message
}

/// The word in a `get_throttled` reply: `throttled=0x…` as hex, or `None` when the
/// firmware did not process the message, reported an error, or said something else.
#[cfg(any(target_os = "linux", test))]
fn parse_throttled(reply: &[u32]) -> Option<u32> {
    if *reply.get(1)? != RESPONSE_SUCCESS || *reply.get(5)? != 0 {
        return None;
    }
    let bytes: Vec<u8> = reply.get(6..)?.iter().flat_map(|word| word.to_ne_bytes()).collect();
    let text = &bytes[..bytes.iter().position(|&b| b == 0)?];
    let hex = std::str::from_utf8(text).ok()?.trim().strip_prefix("throttled=0x")?;
    u32::from_str_radix(hex, 16).ok()
}

/// The firmware's throttle word via `/dev/vcio_gencmd`, opened afresh each sample: cheap next to
/// five seconds, and a node that appears or gains permissions mid-capture is picked up.
#[cfg(target_os = "linux")]
fn throttled() -> Option<u32> {
    let device = std::fs::File::open("/dev/vcio_gencmd").ok()?;
    let mut message = gencmd_message("get_throttled");
    mailbox_call(&device, &mut message).then(|| parse_throttled(&message))?
}

#[cfg(not(target_os = "linux"))]
fn throttled() -> Option<u32> {
    None
}

/// Hand `message` to the firmware's property mailbox, which overwrites it with the reply.
/// `false` when the ioctl fails.
#[cfg(target_os = "linux")]
#[allow(unsafe_code, reason = "the mailbox is reachable only through an ioctl")]
fn mailbox_call(device: &std::fs::File, message: &mut [u32; WORDS]) -> bool {
    use std::os::fd::AsRawFd;
    // The driver copies as many bytes as word 0 says, in and back out.
    message[0] = size_of_val(message) as u32;
    // SAFETY: `device` is an open file, so its descriptor is valid for the call. The
    // argument is a pointer to `message` itself, which the driver reads and writes for
    // the byte count in its word 0, set just above to exactly the array's size. The
    // exclusive borrow keeps the array alive and unaliased until the ioctl returns.
    let status = unsafe {
        libc::ioctl(device.as_raw_fd(), MAILBOX_PROPERTY as libc::Ioctl, message.as_mut_ptr())
    };
    status >= 0
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        GET_GENCMD_RESULT, Health, MAX_STRING, RESPONSE_SUCCESS, WORDS, gencmd_message,
        parse_throttled, read_from,
    };

    fn put(root: &Path, path: &str, contents: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("creating dirs");
        std::fs::write(path, contents).expect("writing");
    }

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_ne_bytes()).collect()
    }

    /// A reply the firmware processed, carrying `text` in the value buffer.
    fn reply(text: &str) -> [u32; WORDS] {
        let mut reply = gencmd_message(text);
        reply[1] = RESPONSE_SUCCESS;
        reply
    }

    #[test]
    fn gencmd_message_lays_out_header_command_and_end_tag_when_built() {
        let message = gencmd_message("get_throttled");
        assert_eq!(message[0] as usize, size_of_val(&message));
        assert_eq!(message[..6], [message[0], 0, GET_GENCMD_RESULT, MAX_STRING as u32, 0, 0]);
        let raw = bytes(&message);
        assert_eq!(&raw[24..24 + 14], b"get_throttled\0");
        assert!(raw[24 + 14..24 + MAX_STRING].iter().all(|&b| b == 0));
        assert_eq!(message[WORDS - 1], 0);
    }

    #[test]
    fn gencmd_message_keeps_terminating_nul_when_command_overflows() {
        let message = gencmd_message(&"x".repeat(MAX_STRING + 10));
        let raw = bytes(&message);
        assert_eq!(raw[24 + MAX_STRING - 1], 0);
        assert_eq!(message[WORDS - 1], 0);
    }

    #[test]
    fn parse_throttled_reads_word_when_reply_succeeds() {
        assert_eq!(parse_throttled(&reply("throttled=0x50005")), Some(0x50005));
        assert_eq!(parse_throttled(&reply("throttled=0x0")), Some(0));
    }

    #[test]
    fn parse_throttled_returns_none_when_error_word_set() {
        let mut reply = reply("throttled=0x0");
        reply[5] = 1;
        assert_eq!(parse_throttled(&reply), None);
    }

    #[test]
    fn parse_throttled_returns_none_when_response_flag_missing() {
        let mut reply = reply("throttled=0x0");
        reply[1] = 0;
        assert_eq!(parse_throttled(&reply), None);
    }

    #[test]
    fn parse_throttled_returns_none_when_response_code_is_error() {
        // The error code has the success bit set too, so only comparing the whole word rejects it.
        let mut reply = reply("throttled=0x0");
        reply[1] = RESPONSE_SUCCESS | 1;
        assert_eq!(parse_throttled(&reply), None);
    }

    #[test]
    fn parse_throttled_returns_none_when_text_is_garbage() {
        assert_eq!(parse_throttled(&reply("error=1 error_msg=\"no\"")), None);
        assert_eq!(parse_throttled(&reply("throttled=0xzz")), None);
        assert_eq!(parse_throttled(&[RESPONSE_SUCCESS; 3]), None);
    }

    #[test]
    fn read_from_finds_battery_by_name_when_hwmon_number_differs() {
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/hwmon/hwmon0/name", "nvme\n");
        put(dir.path(), "sys/class/hwmon/hwmon0/in0_input", "1\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/name", "battery\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/in0_input", "4185\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/curr1_input", "-21\n");
        put(dir.path(), "sys/class/thermal/thermal_zone0/temp", "61234\n");
        assert_eq!(
            read_from(dir.path()),
            Health {
                throttled: None,
                soc_temp_mc: Some(61234),
                battery_mv: Some(4185),
                battery_ma: Some(-21),
                battery_pct: None,
            }
        );
    }

    #[test]
    fn read_from_reads_no_battery_when_none_named_battery() {
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/hwmon/hwmon5/name", "max17048_mains\n");
        put(dir.path(), "sys/class/hwmon/hwmon5/in0_input", "5000\n");
        put(dir.path(), "sys/class/thermal/thermal_zone0/temp", "48000\n");
        assert_eq!(read_from(dir.path()), Health { soc_temp_mc: Some(48000), ..Health::default() });
    }

    #[test]
    fn read_from_reads_power_supply_battery_when_no_hwmon_battery() {
        // The Pager: a radio's hwmon, no thermal zone, and a power-supply gauge in µV and µA, here
        // with no `temp`, so no temperature either: not the radio's.
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/hwmon/hwmon0/name", "mt7921_phy1\n");
        put(dir.path(), "sys/class/hwmon/hwmon0/temp1_input", "61000\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/status", "Charging\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/voltage_now", "4171000\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/current_now", "989000\n");
        assert_eq!(
            read_from(dir.path()),
            Health { battery_mv: Some(4171), battery_ma: Some(989), ..Health::default() }
        );
    }

    #[test]
    fn read_from_reads_power_supply_temp_when_no_thermal_zone() {
        // The Pager: its gauge reads tenths of a degree, 566 where About shows 56.
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/power_supply/bq27546-0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/voltage_now", "4171000\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/current_now", "-512000\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/temp", "566\n");
        assert_eq!(
            read_from(dir.path()),
            Health {
                soc_temp_mc: Some(56_600),
                battery_mv: Some(4171),
                battery_ma: Some(-512),
                ..Health::default()
            }
        );
    }

    #[test]
    fn read_from_reads_thermal_zone_when_battery_has_temp_too() {
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/power_supply/BAT0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/BAT0/voltage_now", "11800000\n");
        put(dir.path(), "sys/class/power_supply/BAT0/temp", "310\n");
        put(dir.path(), "sys/class/thermal/thermal_zone0/temp", "48000\n");
        assert_eq!(read_from(dir.path()).soc_temp_mc, Some(48000));
    }

    #[test]
    fn read_from_reads_no_temp_when_thermal_zone_unreadable() {
        // The zone is there but its `temp` is not a number: no temperature, not the battery's.
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/power_supply/BAT0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/BAT0/voltage_now", "11800000\n");
        put(dir.path(), "sys/class/power_supply/BAT0/temp", "310\n");
        put(dir.path(), "sys/class/thermal/thermal_zone0/temp", "busy\n");
        assert_eq!(read_from(dir.path()).soc_temp_mc, None);
    }

    #[test]
    fn read_from_reads_no_temp_when_gauge_is_hwmon_battery() {
        // The HackberryPi's MAX17048 has no temperature.
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/hwmon/hwmon4/name", "battery\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/in0_input", "3900\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/temp1_input", "30000\n");
        assert_eq!(read_from(dir.path()).soc_temp_mc, None);
    }

    /// A Pager-style power-supply gauge whose `capacity` reads `capacity`.
    fn pager_with_capacity(capacity: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/power_supply/bq27546-0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/voltage_now", "4171000\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/current_now", "-512000\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/capacity", capacity);
        dir
    }

    #[test]
    fn read_from_reads_power_supply_capacity_when_gauge_reports_one() {
        let dir = pager_with_capacity("87\n");
        assert_eq!(
            read_from(dir.path()),
            Health {
                battery_mv: Some(4171),
                battery_ma: Some(-512),
                battery_pct: Some(87),
                ..Health::default()
            }
        );
    }

    #[test]
    fn read_from_reads_no_capacity_when_gauge_reports_unknown() {
        let dir = pager_with_capacity("Unknown\n");
        assert_eq!(read_from(dir.path()).battery_pct, None);
    }

    #[test]
    fn read_from_reads_no_capacity_when_gauge_reports_past_100() {
        let dir = pager_with_capacity("150\n");
        assert_eq!(read_from(dir.path()).battery_pct, None);
    }

    #[test]
    fn read_from_reads_no_capacity_when_gauge_is_hwmon_battery() {
        // The HackberryPi's MAX17048 reports no charge, so a stray `capacity` is not read.
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/hwmon/hwmon4/name", "battery\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/in0_input", "3900\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/capacity", "87\n");
        assert_eq!(read_from(dir.path()).battery_pct, None);
    }

    #[test]
    fn read_from_skips_device_scoped_battery() {
        // A mouse's battery is type `Battery` too, scoped to the device it powers.
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/power_supply/hidpp_battery_0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/hidpp_battery_0/scope", "Device\n");
        put(dir.path(), "sys/class/power_supply/hidpp_battery_0/voltage_now", "3900000\n");
        put(dir.path(), "sys/class/power_supply/max170xx_battery/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/max170xx_battery/scope", "System\n");
        put(dir.path(), "sys/class/power_supply/max170xx_battery/voltage_now", "3700000\n");
        put(dir.path(), "sys/class/power_supply/max170xx_battery/current_now", "-400000\n");
        assert_eq!(
            read_from(dir.path()),
            Health { battery_mv: Some(3700), battery_ma: Some(-400), ..Health::default() }
        );
    }

    #[test]
    fn read_from_skips_power_supply_battery_without_voltage() {
        // A HID battery may report only a capacity. It sorts before the gauge here.
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/power_supply/hid-aa-battery/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/hid-aa-battery/capacity", "80\n");
        put(dir.path(), "sys/class/power_supply/max170xx_battery/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/max170xx_battery/voltage_now", "3810000\n");
        put(dir.path(), "sys/class/power_supply/max170xx_battery/current_now", "-250000\n");
        assert_eq!(
            read_from(dir.path()),
            Health { battery_mv: Some(3810), battery_ma: Some(-250), ..Health::default() }
        );
    }

    #[test]
    fn read_from_signs_current_from_status_when_driver_reports_unsigned() {
        // A laptop's ACPI battery reports current positive in both directions.
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/power_supply/BAT0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/BAT0/status", "Discharging\n");
        put(dir.path(), "sys/class/power_supply/BAT0/voltage_now", "11800000\n");
        put(dir.path(), "sys/class/power_supply/BAT0/current_now", "1500000\n");
        assert_eq!(
            read_from(dir.path()),
            Health { battery_mv: Some(11800), battery_ma: Some(-1500), ..Health::default() }
        );

        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/power_supply/BAT0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/BAT0/status", "Charging\n");
        put(dir.path(), "sys/class/power_supply/BAT0/voltage_now", "12100000\n");
        put(dir.path(), "sys/class/power_supply/BAT0/current_now", "-989000\n");
        assert_eq!(
            read_from(dir.path()),
            Health { battery_mv: Some(12100), battery_ma: Some(989), ..Health::default() }
        );
    }

    #[test]
    fn read_from_prefers_hwmon_battery_when_both_exist() {
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/hwmon/hwmon4/name", "battery\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/in0_input", "3900\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/curr1_input", "-150\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/voltage_now", "4171000\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/current_now", "989000\n");
        assert_eq!(
            read_from(dir.path()),
            Health { battery_mv: Some(3900), battery_ma: Some(-150), ..Health::default() }
        );
    }

    #[test]
    fn read_from_skips_power_supply_that_is_not_a_battery() {
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/power_supply/ac/type", "Mains\n");
        put(dir.path(), "sys/class/power_supply/ac/voltage_now", "5000000\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/type", "Battery\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/voltage_now", "3780000\n");
        put(dir.path(), "sys/class/power_supply/bq27546-0/current_now", "-512000\n");
        assert_eq!(
            read_from(dir.path()),
            Health { battery_mv: Some(3780), battery_ma: Some(-512), ..Health::default() }
        );
    }

    #[test]
    fn read_from_reads_none_when_files_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(read_from(dir.path()), Health::default());
    }

    #[test]
    fn read_from_reads_none_when_contents_garbage() {
        let dir = tempfile::tempdir().expect("temp dir");
        put(dir.path(), "sys/class/hwmon/hwmon4/name", "battery\n");
        put(dir.path(), "sys/class/hwmon/hwmon4/in0_input", "full\n");
        put(dir.path(), "sys/class/thermal/thermal_zone0/temp", "warm\n");
        assert_eq!(read_from(dir.path()), Health::default());
    }
}
