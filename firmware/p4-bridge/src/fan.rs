//! The carrier's lid fan, a Noctua NF-A6x15 5V PWM: its PWM on GPIO51, its tach on GPIO52, and
//! the duty the P4 keeps on flash. `wartui_proto::fan` has the wave and the tach arithmetic.
//!
//! **Only on a carrier.** With no carrier read, [`run`] never configures GPIO51 or GPIO52, the
//! duty is never written, a `SetFan` is ignored and `Status.fan` is `None`. The sector is still
//! read at boot then, for the pool.
//!
//! **The P4 is the duty's system of record.** It boots into the duty stored in its settings
//! sector (`src/settings.rs`), or 100 % when none is stored or the partition does not read, and
//! holds it with no host present. A `SetFan` ([`set`]) applies at once and is stored as every
//! setting is.
//!
//! **GPIO51 is inverted**: high holds the fan's PWM input low. The RMT drives it, since this
//! esp-hal has no LEDC driver for the P4. Its counter runs at [`RMT_HZ`], so one 40 µs period at
//! [`PWM_HZ`] is [`PERIOD_TICKS`]. A wave is one pulse code, high then low, looped forever; 0 % is
//! one code high in both halves. 100 % stops the channel, which leaves the pin at its idle low,
//! as the P4 in reset leaves the fan at full speed. The channel restarts only when the wave
//! changes.
//!
//! **GPIO52 counts falling edges**, which the board pulls up, so it needs no pull of its own.
//! [`TachFilter`] drops ringing, and each [`TACH_WINDOW_MS`] gives one reading. No fan plugged in
//! reads 0 rpm.
//!
//! **No reading spans a duty change.** A change discards the window in progress, and the speed
//! reads `None` until a window that began after it ends, so a reading is one duty's.

use core::cell::Cell;
use core::fmt::Write;
use core::future::pending;

use embassy_futures::join::join;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use esp_hal::Blocking;
use esp_hal::gpio::{Input, InputConfig, Level};
use esp_hal::peripherals::{GPIO51, GPIO52, RMT, RMT_CH0};
use esp_hal::rmt::{LoopMode, PulseCode, Rmt, RmtConfig, TxChannel, TxConfig, TxLoop};
use esp_hal::time::Rate;
use static_cell::StaticCell;
use wartui_proto::fan::{FanDuty, FanStats, PWM_HZ, Pwm, TACH_WINDOW_MS, TachFilter, pwm, rpm};
use wartui_proto::link::LogStr;
use wartui_proto::settings::Setting;

use crate::Shared;

/// The RMT counter's clock: 80 MHz divided by 8.
const RMT_HZ: u32 = 10_000_000;

/// Ticks in one PWM period: 400 for 40 µs.
#[allow(clippy::cast_possible_truncation)]
const PERIOD_TICKS: u16 = (RMT_HZ / PWM_HZ) as u16;

/// Static, to keep it out of `main`'s future.
static FAN: StaticCell<Fan> = StaticCell::new();

/// The pins and the peripheral the fan takes, untouched until [`run`] finds a carrier.
pub struct Pins {
    pub rmt: RMT<'static>,
    pub channel: RMT_CH0<'static>,
    pub pwm: GPIO51<'static>,
    pub tach: GPIO52<'static>,
}

/// The fan as the host reader and [`run`] see it.
pub struct Fan {
    /// The duty in force.
    duty: Cell<FanDuty>,
    /// The last whole window's speed, `None` before the first and since a duty change.
    rpm: Cell<Option<u16>>,
    /// Bumped on each duty change, so [`count`] discards a window that spans one.
    generation: Cell<u32>,
    /// Raised when `duty` changes, so [`run`] applies it.
    changed: Signal<NoopRawMutex, ()>,
}

impl Fan {
    /// The fan at the `stored` duty, or 100 % with none. Called once, on a carrier, before the
    /// futures start.
    ///
    /// # Panics
    /// If called twice: the fan is a static taken once.
    #[inline(never)]
    pub fn boot(stored: Option<FanDuty>) -> &'static Self {
        FAN.init_with(|| Self {
            duty: Cell::new(stored.unwrap_or(FanDuty::FULL)),
            rpm: Cell::new(None),
            generation: Cell::new(0),
            changed: Signal::new(),
        })
    }

    /// What `Status` reports.
    pub fn stats(&self) -> FanStats {
        FanStats { duty: self.duty.get(), rpm: self.rpm.get() }
    }
}

/// A `SetFan`: run at `duty` now, unless it is the duty in force, and store it when it differs
/// from the stored duty, so a repeat retries a save that failed. Ignored with no carrier.
#[inline(never)]
pub fn set(shared: &Shared, duty: FanDuty) {
    let Some(fan) = shared.fan else { return };
    if fan.duty.get() != duty {
        fan.duty.set(duty);
        fan.rpm.set(None);
        fan.generation.set(fan.generation.get().wrapping_add(1));
        fan.changed.signal(());
    }
    if let Err(why) = crate::settings::save(shared, Setting::Fan(duty)) {
        let mut message = LogStr::new();
        let _ = write!(message, "fan duty {duty} not saved, so it holds until reboot: {why}");
        shared.push_error(&message);
    }
}

/// Drive the fan and read its tach forever, on a carrier; with no carrier, wait forever and touch
/// neither pin.
pub async fn run(pins: Pins, shared: &Shared) -> ! {
    let Some(fan) = shared.fan else { pending().await };
    let Pins { rmt, channel, pwm, tach } = pins;
    // The pin stays undriven, so the fan at full speed, if the RMT does not come up.
    let rmt = Rmt::new(rmt, RmtConfig::default().with_frequency(Rate::from_hz(RMT_HZ))).ok();
    let config =
        TxConfig::default().with_tick_rate(Rate::from_hz(RMT_HZ)).with_idle_level(Level::Low);
    let channel = rmt
        .as_ref()
        .and_then(|rmt| rmt.tx_channel(channel, config).ok())
        .map(|channel| channel.with_pin(pwm));
    let tach = Input::new(tach, InputConfig::default());
    join(drive(channel, fan), count(tach, fan)).await.0
}

/// Loop the duty in force's wave, and loop it again whenever the wave changes.
async fn drive(channel: Option<TxChannel<'_, Blocking>>, fan: &Fan) -> ! {
    let Some(mut channel) = channel else { pending().await };
    loop {
        let wave = pwm(fan.duty.get(), PERIOD_TICKS);
        let looping = start(&mut channel, wave);
        while pwm(fan.duty.get(), PERIOD_TICKS) == wave {
            fan.changed.wait().await;
        }
        if let Some(looping) = looping {
            let _ = looping.stop();
        }
    }
}

/// Loop `wave`'s code on the stopped `channel`, if it has one.
fn start<'c>(channel: &'c mut TxChannel<'_, Blocking>, wave: Pwm) -> Option<TxLoop<'c>> {
    let code = match wave {
        Pwm::Full => return None,
        Pwm::GpioHigh => {
            PulseCode::new(Level::High, PERIOD_TICKS / 2, Level::High, PERIOD_TICKS / 2)
        }
        Pwm::Wave { gpio_high, gpio_low } => {
            PulseCode::new(Level::High, gpio_high, Level::Low, gpio_low)
        }
    };
    // A zero length ends the code list; held high, as each period starts. The driver's own end
    // marker, low, follows it and is never reached.
    let end = PulseCode::new(Level::High, 0, Level::High, 0);
    channel.transmit_loop(&[code, end], LoopMode::Infinite).ok()
}

/// Count tach edges over each window, and report the speed once it ends, unless the duty
/// changed during it.
async fn count(mut tach: Input<'static>, fan: &Fan) -> ! {
    let window = Duration::from_millis(u64::from(TACH_WINDOW_MS));
    let mut filter = TachFilter::new();
    loop {
        let generation = fan.generation.get();
        let end = Instant::now() + window;
        let mut edges = 0u32;
        while let Either::First(()) = select(tach.wait_for_falling_edge(), Timer::at(end)).await {
            if filter.accept(Instant::now().as_micros()) {
                edges = edges.saturating_add(1);
            }
        }
        if fan.generation.get() == generation {
            fan.rpm.set(Some(rpm(edges, TACH_WINDOW_MS)));
        }
    }
}
