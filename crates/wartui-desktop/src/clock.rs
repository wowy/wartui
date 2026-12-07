//! Whether this host's clock is right, so a replay may give the bridge's GPS receiver the time
//! (`wartui_core`'s `engine/aid.rs`).
//!
//! A receiver told a wrong time searches the wrong sky, which is slower than being told nothing. A
//! Raspberry Pi has no real-time clock and can boot hours or days behind, until NTP corrects it,
//! so only a clock known to be synchronized is trusted.
//!
//! On Linux that is the kernel's own word, read through `adjtimex` ([`disciplined`]). Its state is
//! anything but `TIME_ERROR` once chrony, ntpd or systemd-timesyncd has set the clock, which is
//! what `timedatectl` shows as `System clock synchronized`. Busybox's ntpd, OpenWrt's and so the
//! Pager's, never refreshes the kernel's error estimate, so the kernel reports `TIME_ERROR` on a
//! clock that ntpd keeps within milliseconds (`docs/gps-aiding-findings.md`); there the status's
//! `STA_PLL`, which an NTP daemon sets once it disciplines the clock, is the word instead. A clock
//! no daemon has touched since boot, a Raspberry Pi's on a stale fake-hwclock, has neither.
//!
//! It is read once, when a run starts, so a clock synchronized later in the run sends no time
//! until the next one. macOS and Android set their clocks from the network, and are trusted.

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

/// Whether the kernel's clock is held by an NTP daemon, from `adjtimex`'s return `state` and its
/// `status` bits: synchronized by the kernel's reckoning, or disciplined by a daemon (`STA_PLL`)
/// whose error estimate the kernel has let lapse.
#[cfg(target_os = "linux")]
fn disciplined(state: i32, status: i32) -> bool {
    state >= 0 && (state != libc::TIME_ERROR || status & libc::STA_PLL != 0)
}

#[cfg(target_os = "linux")]
fn synchronized() -> bool {
    kernel_clock().is_some_and(|(state, status)| disciplined(state, status))
}

/// The kernel clock's `adjtimex` state and status bits, `None` when the call fails. No modes are
/// set, so it only reads.
#[cfg(target_os = "linux")]
#[allow(unsafe_code, reason = "the kernel's clock state is reachable only through adjtimex")]
fn kernel_clock() -> Option<(i32, i32)> {
    // SAFETY: `timex` is a C struct of plain integers, so all zeroes is a valid value; zero
    // `modes` asks the kernel to change nothing and only fill the struct in. The pointer is to a
    // local the call has exclusive use of until it returns.
    let (state, timex) = unsafe {
        let mut timex: libc::timex = std::mem::zeroed();
        (libc::adjtimex(&raw mut timex), timex)
    };
    (state >= 0).then_some((state, timex.status))
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use super::disciplined;

    #[test]
    #[cfg(target_os = "linux")]
    fn clock_is_disciplined_when_kernel_says_synchronized() {
        assert!(disciplined(libc::TIME_OK, 0));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn clock_is_disciplined_when_busybox_ntpd_holds_it_and_error_estimate_lapsed() {
        // What the Pager read: STA_PLL | STA_UNSYNC, the estimate at its 16 s ceiling.
        assert!(disciplined(libc::TIME_ERROR, libc::STA_PLL | libc::STA_UNSYNC));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn clock_is_not_disciplined_when_no_daemon_has_touched_it() {
        // A kernel's status at boot: STA_UNSYNC alone.
        assert!(!disciplined(libc::TIME_ERROR, libc::STA_UNSYNC));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn clock_is_not_disciplined_when_adjtimex_fails() {
        assert!(!disciplined(-1, libc::STA_PLL));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn clock_reads_kernel_state_when_on_linux() {
        // The answer depends on the machine; the call must only succeed and not panic.
        let _ = super::trusted();
    }
}
