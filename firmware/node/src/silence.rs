//! What keeps the node from transmitting Wi-Fi, and how it proves that before it listens.
//!
//! The node sends no frame of its own, but a Wi-Fi MAC answers some frames by itself: a unicast
//! frame whose receiver address matches one of its interfaces gets an acknowledgment, in
//! hardware, before any software sees it. On the bench a node in station mode acknowledges every
//! frame sent to its MAC. In `WIFI_MODE_NULL`, which has no interface, it acknowledges none,
//! hears as much on both bands, and its Bluetooth scan works (`docs/node-silence-findings.md`).
//! `esp-radio` offers no such mode, so this module asks the driver for it.
//!
//! **What decides an answer** is a match-enable bit per interface: bit 16 of the second word of
//! its address filter ([`FILTER_ENABLES`]). In the ESP32-C5's driver
//! (`esp-wifi-sys-esp32c5` 0.4.0, read by disassembly):
//!
//! - `hal_mac_set_addr(ifx, mac)` writes the filter and sets the bit;
//! - `hal_mac_rx_set_policy(ifx, a, b, match)` sets or clears it from `match`.
//!
//! Starting a station leaves the bit set. Starting in `WIFI_MODE_NULL` leaves it clear.
//!
//! **Three layers, and a check:**
//!
//! - [`receive_only`] restarts Wi-Fi with no interface, straight after `esp-radio` starts it.
//! - `WifiController::new` always starts a station, so a node would answer for a moment at each
//!   boot. The linker sends the driver's calls to both functions above to the wrappers here
//!   (`--wrap`, `build.rs`): one writes no address, and the other always asks for no match.
//! - The transmit power cap, set in `main.rs`, also bounds the hardware's own responses.
//! - [`holds`] reads the bits back. `main.rs` asks before every dwell and every Bluetooth scan.
//!
//! A node that cannot get there, or finds a bit set, turns its radio off until it restarts
//! ([`radio_off`]) and says so in every heartbeat. It neither panics nor resets: it stays on the
//! bus, where the host can see it and update it.
//!
//! **A driver that renames a wrapped function fails the link.** `--wrap` of a symbol nothing
//! defines is silent, so each wrapper keeps a reference to the function it stands in for in a
//! `#[used]` static. A call alone is not enough: with nothing calling the wrapper, the linker
//! drops it, and the missing symbol with it.

/// The second word of each interface's address filter, four of them, 8 bytes apart.
const FILTER_ENABLES: [usize; 4] = [0x600A_4060, 0x600A_4068, 0x600A_4070, 0x600A_4078];

/// The filter's match enable: the MAC answers frames sent to the address while it is set.
const MATCH_ENABLE: u32 = 1 << 16;

/// Restart Wi-Fi with no interface, saying whether the driver took every step.
///
/// The restart resets the band mode and the transmit power, so both are set after it. A step that
/// fails ends the try, so Wi-Fi is never started again on a mode that was refused.
#[allow(unsafe_code, reason = "esp-radio cannot start Wi-Fi without an interface")]
#[must_use]
pub fn receive_only() -> bool {
    unsafe extern "C" {
        fn esp_wifi_stop() -> i32;
        fn esp_wifi_set_mode(mode: u32) -> i32;
        fn esp_wifi_start() -> i32;
    }
    const WIFI_MODE_NULL: u32 = 0;

    // SAFETY: ESP-IDF's public Wi-Fi API, with the signatures its headers give (`esp_err_t` is
    // `int`, and `wifi_mode_t` an enum of the same size). The calls take no pointers. They need
    // Wi-Fi initialized, which `WifiController::new` has done before `main` calls this, and
    // return an error rather than misbehave without it. `esp-radio` calls the same three from
    // the same task, and only from methods this firmware does not use after `new`.
    unsafe {
        esp_wifi_stop() == 0 && esp_wifi_set_mode(WIFI_MODE_NULL) == 0 && esp_wifi_start() == 0
    }
}

/// Whether the MAC matches no address, and so answers no frame.
///
/// Valid only while Wi-Fi is started: the registers are the MAC's, and say nothing while it is
/// stopped. Never call it after [`radio_off`].
#[allow(unsafe_code, reason = "no driver call reads the MAC's address filters back")]
#[must_use]
pub fn holds() -> bool {
    FILTER_ENABLES.iter().all(|&register| {
        // SAFETY: each address is an aligned 32-bit register of the ESP32-C5's Wi-Fi MAC, which
        // `hal_mac_set_addr` reads and writes. The caller guarantees that Wi-Fi is started,
        // so the MAC is running, and a read changes nothing.
        let word = unsafe { (register as *const u32).read_volatile() };
        word & MATCH_ENABLE == 0
    })
}

/// Stop Wi-Fi, for the rest of this boot. A refusal is only noted: nothing stronger is left to
/// try, and the node must stay on the bus.
#[allow(unsafe_code, reason = "esp-radio stops Wi-Fi only when its controller is dropped")]
pub fn radio_off() {
    unsafe extern "C" {
        fn esp_wifi_stop() -> i32;
    }

    // SAFETY: as in `receive_only`.
    let err = unsafe { esp_wifi_stop() };
    if err != 0 {
        note!("could not stop Wi-Fi: error {:#X}", err);
    }
}

/// Stands in for the driver's `hal_mac_set_addr`, which gives an interface an address to answer
/// for: the node answers for none.
#[allow(unsafe_code, reason = "the linker's --wrap finds it by this name")]
#[unsafe(no_mangle)]
extern "C" fn __wrap_hal_mac_set_addr(_interface: u32, _mac: *const u8) {
    unsafe extern "C" {
        fn __real_hal_mac_set_addr(interface: u32, mac: *const u8);
    }
    // Never called: it fails the link when the driver has no such function (the module's docs).
    #[used]
    static REAL: unsafe extern "C" fn(u32, *const u8) = __real_hal_mac_set_addr;
}

/// Stands in for the driver's `hal_mac_rx_set_policy`, passing its call on with the address match
/// off.
#[allow(unsafe_code, reason = "the linker's --wrap finds it by this name")]
#[unsafe(no_mangle)]
extern "C" fn __wrap_hal_mac_rx_set_policy(interface: u32, a: u32, b: u32, _match: u32) -> i32 {
    unsafe extern "C" {
        fn __real_hal_mac_rx_set_policy(interface: u32, a: u32, b: u32, matches: u32) -> i32;
    }
    // It fails the link when the driver has no such function (the module's docs).
    #[used]
    static REAL: unsafe extern "C" fn(u32, u32, u32, u32) -> i32 = __real_hal_mac_rx_set_policy;

    // SAFETY: the driver's own call, with its own arguments but the last, where 0 is a value the
    // driver passes itself. Disassembled, it takes four words and returns one, and holds no
    // pointer.
    unsafe { __real_hal_mac_rx_set_policy(interface, a, b, 0) }
}
