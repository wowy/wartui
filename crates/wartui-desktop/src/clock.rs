//! Whether this host's clock is right, so a replay may give the bridge's GPS receiver the time
//! (`wartui_core`'s `engine/aid.rs`).
//!
//! A receiver told a wrong time searches the wrong sky, which is slower than being told nothing. A
//! Raspberry Pi has no real-time clock and can boot hours or days behind, until NTP corrects it,
//! so only a clock known to be synchronized is trusted.
//!
//! On Linux that is the kernel's own word: `adjtimex` reports `TIME_ERROR` until an NTP client
//! (chrony, ntpd, systemd-timesyncd, OpenWrt's sysntpd) has disciplined the clock, which is what
//! `timedatectl` shows as `System clock synchronized`. It is read once, when a run starts, so a
//! clock synchronized later in the run sends no time until the next one. macOS and Android set
//! their clocks from the network, and are trusted.

/// Whether this host's clock can be given to the GPS receiver as the time.
#[must_use]
pub fn trusted() -> bool {
    #[cfg(target_os = "linux")]
    {
        synchronized()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Whether the kernel says its clock is synchronized: `adjtimex` with no modes set only reads the
/// clock's state, and that state is anything but `TIME_ERROR` once an NTP client has set it.
#[cfg(target_os = "linux")]
#[allow(unsafe_code, reason = "the kernel's clock state is reachable only through adjtimex")]
fn synchronized() -> bool {
    // SAFETY: `timex` is a C struct of plain integers, so all zeroes is a valid value; zero
    // `modes` asks the kernel to change nothing and only fill the struct in. The pointer is to a
    // local the call has exclusive use of until it returns.
    let state = unsafe {
        let mut timex: libc::timex = std::mem::zeroed();
        libc::adjtimex(&raw mut timex)
    };
    state >= 0 && state != libc::TIME_ERROR
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(target_os = "linux")]
    fn clock_reads_kernel_state_when_on_linux() {
        // The answer depends on the machine; the call must only succeed and not panic.
        let _ = super::trusted();
    }
}
