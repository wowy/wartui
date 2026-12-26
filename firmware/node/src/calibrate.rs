//! Calibrates the receiver again: once per boot, and when the host asks.
//!
//! **Why.** The PHY library calibrates the receiver as the radio starts, and a neighbor that starts
//! at the same time can spoil it. The receiver's DC-offset table is then wrong for the whole boot,
//! and the node misses weak frames on most channels while it still hears strong ones. Nothing the
//! node can read says so. Calibrating again cures almost every such node and harms no healthy one
//! (`docs/deaf-calibration-findings.md`), so every node does it.
//!
//! **Once per boot is usually enough**, because a good table usually lasts: a node that starts
//! healthy stays so as it warms. One node has been seen to go deaf on one channel mid-run, with no
//! restart and the cause unknown: on 2026-12-26, N10 heard weak frames on 48 for 2.4 minutes, then
//! none for the rest of the run (#888). So the boot's calibration is one try, and the host judges
//! each channel from what the node hears.
//!
//! **The host asks for one more** of a node it finds deaf, with a
//! [`Recalibrate`](wartui_proto::bus::Recalibrate). `main.rs` runs it where the boot's runs, answers
//! with the result, and leaves the boot's try alone. A request that arrives before the boot's waits
//! for it and takes its result. One that arrives with the radio off, or during an update, is refused
//! at once. Keeping requests to different nodes apart is the host's job (`engine/deaf.rs`).
//!
//! **Why [`DELAY`] after boot, and not all together.** A neighbor calibrating at the same moment
//! spoils this calibration as it does the first. The P4 powers the nodes 500 ms apart, so the same
//! delay after each one's own boot keeps them 500 ms apart, with nothing on the bus to arrange it.
//! `main.rs` runs it between dwells or Bluetooth scans, with promiscuous mode off, and cuts an idle
//! node's wait short so that it is on time. A scan is as long as the gap between nodes, so the
//! Bluetooth node starts none that might not be over by then. A sweeping node is late by up to a
//! dwell. Nodes that lose power together also calibrate together, so the P4 still restarts those in
//! turn (`docs/node-bus.md`).
//!
//! **An update running at that time uses up the try.** A cancelled or silent update ends every
//! node's session at once, so nodes that waited for the end would calibrate together. The host can
//! still ask one that is deaf. A session that ends sooner changes nothing, and a finished update
//! restarts the node, which calibrates after that boot.
//!
//! **How the library is made to do it.** `esp-phy` offers no way to ask, and the library ignores a
//! second full calibration. But ESP-IDF calls `phy_param_track_tot` once a second to follow the
//! chip's temperature, and that calibrates the receiver again once the temperature is
//! [`GATE`] units from the one stored at the last calibration. [`recalibrate`] moves the stored
//! temperature past that gate and makes the call once. It takes about 36 ms, with Wi-Fi left
//! running. The library turns the receiver off meanwhile, then tunes back to the channel it found.
//!
//! **What proves it ran.** The library's last step stores the current temperature as the
//! calibration's. So the moved value is gone if it calibrated, and still there if it did not.
//!
//! **The I/Q step is left out.** One step, `phy_set_rx_gain_cal_iq`, starts a transmit tone and
//! listens to it, and a node never transmits ([`crate::silence`]). The linker sends the library's
//! calls to that step to the wrapper here (`--wrap`, `build.rs`), which skips it while
//! [`recalibrate`] runs. The I/Q correction from boot then stays in place, and the cure does not
//! need a new one. The calibration at boot runs whole.
//!
//! **All of this is read by disassembly and holds for `esp-wifi-sys-esp32c5` 0.4.0 alone**: the
//! offsets in `phy_param`, the gate and the step's arguments. `build.rs` fails the build on any
//! other version. Check each of them in the new `libphy.a` before changing the version there.

use core::sync::atomic::{AtomicBool, Ordering};

use esp_hal::time::Duration;

/// How long after boot the receiver is calibrated again.
///
/// The P4 powers one node, waits for it to answer, then powers the rest 500 ms apart, so the last
/// of 14 has booted by about 8.5 s after the first. Any sooner, and the first nodes would calibrate
/// while the last ones start.
pub const DELAY: Duration = Duration::from_secs(10);

/// How far the temperature must be from the last calibration's before the library calibrates again,
/// in its own units, roughly °C.
const GATE: i16 = 30;

/// How far [`recalibrate`] puts the stored temperature from the current one.
const MOVE: i16 = 2 * GATE;

/// Set while [`recalibrate`] runs, when the library's calls to its I/Q step return at once.
static SKIP_IQ: AtomicBool = AtomicBool::new(false);

/// The PHY library's `phy_param`, as far as this module needs it.
#[repr(C, align(4))]
struct PhyParam {
    /// The temperature the library last read.
    now: i16,
    _before: [u8; 0x3FE],
    /// The temperature at the last receive calibration.
    calibrated: i16,
    _after: [u8; 0x36],
}

const _: () = assert!(
    size_of::<PhyParam>() == 0x438 && core::mem::offset_of!(PhyParam, calibrated) == 0x400,
    "phy_param's layout in esp-wifi-sys-esp32c5 0.4.0"
);

/// Calibrate the receiver again, and return whether the library did.
///
/// Call it only while Wi-Fi is started, so never after [`crate::silence::radio_off`], and only from
/// the main loop between dwells and Bluetooth scans, with promiscuous mode off: the receiver is off
/// while it runs.
#[allow(unsafe_code, reason = "neither esp-phy nor esp-radio can calibrate the receiver again")]
#[must_use]
pub fn recalibrate() -> bool {
    unsafe extern "C" {
        static mut phy_param: PhyParam;
        fn phy_param_track_tot(wifi: bool, bluetooth: bool);
    }

    // SAFETY: `phy_param` is the library's own global, of this size and alignment, and both fields
    // are halfwords it reads and writes whole. Only a raw pointer is made, never a reference. The
    // library writes `calibrated` only in a receive calibration, and none runs here: the boot's is
    // over, and this function makes the only other call that starts one. It reads the field only to
    // compare it with `now`, so any value is valid.
    let moved = unsafe {
        let now = (&raw const phy_param.now).read_volatile();
        // Toward zero and past it, which has room in an `i16` from any temperature.
        let moved = if now < 0 { now.saturating_add(MOVE) } else { now.saturating_sub(MOVE) };
        (&raw mut phy_param.calibrated).write_volatile(moved);
        moved
    };

    SKIP_IQ.store(true, Ordering::Relaxed);
    // SAFETY: the signature is ESP-IDF's, and the disassembly agrees: it tests two argument
    // registers against zero, takes no pointer and returns nothing. It needs the PHY up, which the
    // caller guarantees by calling only while Wi-Fi is started. The Wi-Fi task may preempt it, as
    // it may ESP-IDF's timer task, which makes the same call with interrupts on.
    unsafe { phy_param_track_tot(true, false) };
    SKIP_IQ.store(false, Ordering::Relaxed);

    // SAFETY: as for the first read.
    let calibrated = unsafe { (&raw const phy_param.calibrated).read_volatile() };
    calibrated != moved
}

/// Stands in for the PHY library's `phy_set_rx_gain_cal_iq`, which starts a transmit tone: skipped
/// while [`recalibrate`] runs, and passed on otherwise, so the calibration at boot is whole.
#[allow(unsafe_code, reason = "the linker's --wrap finds it by this name")]
#[unsafe(no_mangle)]
extern "C" fn __wrap_phy_set_rx_gain_cal_iq(a: u32, b: u32, c: u32, d: u32, e: u32, f: u32) {
    unsafe extern "C" {
        fn __real_phy_set_rx_gain_cal_iq(a: u32, b: u32, c: u32, d: u32, e: u32, f: u32);
    }
    // It fails the link when the library has no such function (`silence`'s docs).
    #[used]
    static REAL: unsafe extern "C" fn(u32, u32, u32, u32, u32, u32) = __real_phy_set_rx_gain_cal_iq;

    if SKIP_IQ.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: the library's own call, with its own arguments unchanged. Disassembled, it takes six
    // words, one of them a pointer into `phy_param` that the library made, and neither caller reads
    // a result.
    unsafe { __real_phy_set_rx_gain_cal_iq(a, b, c, d, e, f) }
}
