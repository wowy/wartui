//! The host's own health: firmware throttling, temperature, and the battery and its charge.
//!
//! The capture host is a HackberryPi CM5 (a Raspberry Pi CM5) in a car, on its own battery and
//! usually plugged in too. A battery or charger sagging under load and a SoC cooking in a parked
//! car are what can go wrong with the host, and nothing else in a capture shows them. The
//! temperature is the SoC's on a host with a thermal zone; the Pager, which has none, records its
//! battery gauge's, the temperature its own About menu shows.
//!
//! `throttled` is the Raspberry Pi firmware's `get_throttled` word, as `vcgencmd get_throttled`
//! prints it. `analyze` reads these bits:
//!
//! | bit   | meaning                               |
//! |-------|---------------------------------------|
//! | 0     | under-voltage now                     |
//! | 1     | ARM frequency capped now              |
//! | 2     | throttled now                         |
//! | 3     | soft temperature limit now            |
//! | 16–19 | the same four, at any time since boot |
//!
//! **Core reads none of these.** Each is the OS's, and this crate compiles for a phone, so a front
//! end injects a [`HealthReader`] into [`crate::runtime::drive`]. `wartui-desktop`'s `health` is
//! the Raspberry Pi one. With no reader, every row records [`Health::default`].

/// One reading of the host's health. Every field is `None` where it cannot be read.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Health {
    /// The Raspberry Pi firmware's `get_throttled` word (bits in the module docs). `None` off a Pi.
    pub throttled: Option<u32>,
    /// The host's temperature in thousandths of a degree Celsius: thermal zone 0, or the battery
    /// gauge's on a host with none (the Pager).
    pub soc_temp_mc: Option<i32>,
    /// Battery voltage in millivolts, from the battery's fuel gauge.
    pub battery_mv: Option<i32>,
    /// Battery current in milliamps, from the same gauge, positive while charging.
    pub battery_ma: Option<i32>,
    /// The battery's charge in percent, 0–100, from the fuel gauge or whatever source the front
    /// end has. A capture records anything past 100 as unknown.
    pub battery_pct: Option<u8>,
}

/// What reads the host's health, once per host sample ([`crate::runtime::HOST_SAMPLE`]). A front
/// end supplies it, since every value is the OS's.
pub type HealthReader = Box<dyn FnMut() -> Health + Send>;
