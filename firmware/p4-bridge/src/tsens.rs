//! The P4's die temperature, from its on-die temperature sensor, for `Status`.
//!
//! [`init`] runs once at boot, after `esp_hal::init` and the PSRAM's mapping. esp-hal's driver
//! (`esp_hal::tsens`) clocks and resets the sensor, powers it up, sets its range over the analog
//! I2C and waits for it to settle. [`Tsens::read`] is one register read then, so `Status` reads
//! it each time it is built.
//!
//! [`init`] powers `PERIF_I2C` before it builds the driver. The driver's range write goes through
//! that block to the SAR block, and the driver neither powers it nor releases its reset. On the
//! bench the block is already on when `init` runs, after a power-on too, but the register's own
//! reset value holds it in reset and esp-hal promises nothing about it. A range write that does not
//! land gives a plausible wrong temperature, so `init` makes sure. esp-hal's
//! `soc/esp32p4/trng.rs` makes the same three writes.
//!
//! The code comes from the register rather than from the driver's `Temperature`, which gives only
//! floats. `wartui_proto::tsens::p4_die_temp` needs the code itself, to read code 0 as no reading,
//! and the boot log line says it.
//!
//! The eFuse calibration and the conversion are `wartui_proto::tsens`'s, tested on the host, not
//! the driver's `to_celsius`. ESP-IDF 5.5.4 (`efuse/esp32p4/esp_efuse_rtc_calib.c`) reads nine
//! bits of the field with the sign at bit 8, as wartui does. esp-hal reads ten with the sign at
//! bit 9. The two agree only while bits 8 and 9 are clear.
//!
//! The range is index 2 of ESP-IDF's table: DAC code 15, offset 0, rated −10 to 80 °C, the
//! smallest error (1 °C) and the range ESP-IDF starts in. It is never moved, unlike ESP-IDF's
//! driver, which re-ranges as the die heats. The 8-bit code tops out at about 91 °C at this
//! range, so a reading there means that or hotter. The bench checks the reading: it moves with
//! the lid fan on and off, and sits near the C6's own reading beside it.

use core::fmt::Write as _;

use esp_hal::peripherals::{PMU, TSENS};
use esp_hal::tsens::{Config, MeasurementRange, TemperatureSensor};
use wartui_proto::bus::DieTemp;
use wartui_proto::link::LogStr;
use wartui_proto::tsens::p4_die_temp;

/// The powered sensor and the chip's calibration.
pub struct Tsens {
    /// Held because dropping the driver powers the sensor down.
    _driver: TemperatureSensor<'static>,
    /// The eFuse `TEMPERATURE_SENSOR` field as read, which `p4_die_temp` takes nine bits of.
    calibration: u16,
}

impl Tsens {
    /// The die temperature now, or no reading while the sensor gives code 0.
    pub fn read(&self) -> DieTemp {
        p4_die_temp(self.code(), self.calibration)
    }

    /// Say the eFuse calibration and one reading's raw code beside what it converts to, once
    /// at boot, so a bench can check the correction by hand: `tsens: calibration 0x019, code 150,
    /// 45 °C`. The SD log keeps it, and a host attached by then sees it.
    #[inline(never)]
    pub fn say_calibration(&self, shared: &crate::Shared) {
        let out = self.code();
        let mut line = LogStr::new();
        let _ = write!(
            line,
            "tsens: calibration {:#05x}, code {out}, {}",
            self.calibration,
            p4_die_temp(out, self.calibration)
        );
        shared.push_log(&line);
    }

    /// The sensor's latest raw code. `&self` because only a sensor [`init`] powered has one.
    fn code(&self) -> u8 {
        TSENS::regs().ctrl().read().out().bits()
    }
}

/// Power the sensor, set its range and wait for it to settle. Once, at boot, after
/// `esp_hal::init` and the PSRAM's mapping, the last of esp-hal's other analog I2C writes.
pub fn init(tsens: TSENS<'static>) -> Tsens {
    // The analog I2C toward the SAR block: held in reset, powered, then released, as ESP-IDF's
    // `regi2c_ctrl_ll_i2c_sar_periph_enable` does.
    let pmu = PMU::regs();
    pmu.rf_pwc().modify(|_, w| w.perif_i2c_rstb().clear_bit());
    pmu.rf_pwc().modify(|_, w| w.xpd_perif_i2c().set_bit());
    pmu.rf_pwc().modify(|_, w| w.perif_i2c_rstb().set_bit());

    let config = Config::default().with_range(MeasurementRange::Minus10To80C);
    let mut driver = TemperatureSensor::new(tsens, config).expect("TSENS");
    // The first reading waits out the settling time, so every later register read is settled.
    let _ = driver.get_temperature();

    let calibration = esp_hal::efuse::read_field_le::<u16>(esp_hal::efuse::TEMPERATURE_SENSOR);
    Tsens { _driver: driver, calibration }
}
