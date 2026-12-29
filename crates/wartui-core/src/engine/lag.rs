use std::time::Instant;

use wartui_proto::bus::Slot;

#[cfg(doc)]
use super::Event;
use super::{FleetEngine, Now};
use crate::record::HostLink;

/// The lag at which a host reading over USB, or a simulated link, is behind: 100 ms. Over USB the
/// lag stays under a millisecond, so a lag near this is a backlog draining, and a heartbeat read
/// past it says what a node held then rather than now.
pub const BEHIND_USB_US: u64 = 100_000;

/// The lag at which a host reading over Bluetooth is behind: 500 ms. A Bluetooth link delivers
/// once per connection interval, so frames arrive in clumps and the estimate reads delivery
/// jitter. One drive at a 48.75 ms interval measured that jitter at up to 203 ms with no backlog.
/// A real backlog grows without bound, so it crosses either line.
pub const BEHIND_BLUETOOTH_US: u64 = 500_000;

/// The lag at which a host reading over `link` is behind the bridge, so that
/// [`FleetEngine::reading_live`] says no. `None` is a simulated link. A run with no device has no
/// bridge to be behind, so its line is never reached.
#[must_use]
pub const fn behind_us(link: Option<HostLink>) -> u64 {
    match link {
        Some(HostLink::Bluetooth) => BEHIND_BLUETOOTH_US,
        Some(HostLink::Usb | HostLink::None) | None => BEHIND_USB_US,
    }
}

/// A change in whether the host is measurably behind the bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LagTransition {
    FellBehind,
    CaughtUp,
}

/// What a lag measured from two arrivals changes, given whether a spell behind the bridge is open.
/// Only a measured lag opens a spell, so a session's first frame logs nothing. `line_us` is the
/// link's threshold ([`behind_us`]).
fn lag_transition(behind: bool, lag_us: u64, line_us: u64) -> Option<LagTransition> {
    match (behind, lag_us >= line_us) {
        (false, true) => Some(LagTransition::FellBehind),
        (true, false) => Some(LagTransition::CaughtUp),
        _ => None,
    }
}

/// The backlog lag after one more arrival. Zero once the host waited at least as long as the bridge
/// took, since the queue has drained. Otherwise the difference adds up.
#[inline]
fn calculate_updated_lag(current_lag_us: u64, bridge_elapsed_us: u64, host_elapsed_us: u64) -> u64 {
    let lag_increase_us = bridge_elapsed_us.saturating_sub(host_elapsed_us);
    if lag_increase_us == 0 {
        // The host out-waited the bridge: nothing is queued.
        0
    } else {
        current_lag_us.saturating_add(lag_increase_us)
    }
}

/// The bridge's elapsed time between two stamps, or `None` when `rx_us` is no later than
/// `last_rx_us`.
///
/// A frame stamped no later than the last says nothing about the queue: the P4 stamps every record
/// of one transfer alike. A stamp more than half the `u32` range (about 35 minutes) ahead is one
/// that went backward, since the P4 stops writing to a host it has not heard from in 15 s. A real
/// wrap, from just under 2^32 to just past 0, is still a small forward step.
#[inline]
fn bridge_step_us(last_rx_us: u32, rx_us: u32) -> Option<u64> {
    let step_us = rx_us.wrapping_sub(last_rx_us);
    (step_us != 0 && step_us <= u32::MAX / 2).then_some(u64::from(step_us))
}

/// How far behind the bridge this host reads, and what it takes to tell. The default is caught up.
#[derive(Debug, Default)]
pub(super) struct Arrivals {
    /// The previous frame's bridge stamp and the host instant it was handled, to tell live reading
    /// from a backlog ([`FleetEngine::note_arrival`]). `None` until the first frame since start or
    /// the last connect or disconnect.
    last: Option<(u32, Instant)>,
    /// How far behind the bridge this host is reading, in microseconds. Zero while the link is
    /// read live, climbing while frames arrive faster than wall-clock time allows. Zero on start
    /// and every connect or disconnect ([`FleetEngine::note_arrival`] has why).
    backlog_lag_us: u64,
    /// The largest [`Self::backlog_lag_us`] measured since the last [`Event::HostSample`], which
    /// takes it. A connect or a disconnect keeps it ([`FleetEngine::reset_arrivals`]).
    pub(super) lag_peak_us: u64,
    /// When the current measured spell behind the bridge began. `None` while live. Bounds the log
    /// lines of [`FleetEngine::note_arrival`].
    behind_since: Option<Instant>,
    /// The largest lag measured during the spell [`Self::behind_since`] opened.
    behind_peak_us: u64,
}

impl FleetEngine {
    /// Track whether this host is reading the link in real time.
    ///
    /// A host that falls behind a busy fleet reads frames queued at the bridge, or in the pipe
    /// between, later than they were heard. Frames carry no age, but the bridge stamps each with
    /// its own clock, which ticks at the host's rate. Read live, the stamps keep pace with the
    /// host. Draining a queue, they run ahead. The gap accumulates into
    /// [`Arrivals::backlog_lag_us`], and resets once the host waits longer for a frame than the
    /// bridge took to produce it, which happens only with nothing queued. A frame stamped no later
    /// than the last is skipped: it says nothing about the queue.
    ///
    /// A connection starts caught up, and its first frame counts as live. Nothing older can reach
    /// it: the bridge queues nothing for an absent host and clears its queue when one connects, and
    /// the transport drops whatever decodes ahead of the connection's first `Ready`
    /// (`wartui_bridge`'s `gate`), which is what was already past that queue.
    ///
    /// This is an estimate, not clock synchronization. Its jobs:
    ///
    /// - The "host fell behind the device" and "caught up" logs, and [`Arrivals::lag_peak_us`]
    ///   for the host status row.
    /// - A heartbeat read behind is history (`on_heartbeat`): its epoch does not set what the node
    ///   holds, so the view does not show it adopting from one, and an epoch of 0 in it does not
    ///   read as a restart. A falling counter in it still reads as a restart.
    /// - `note_batch_seq`'s replay flag: a gap after a replayed batch is the host link's loss,
    ///   not the node's.
    /// - The `live` flag each stored heartbeat carries.
    pub(super) fn note_arrival(&mut self, slot: Slot, rx_us: u32, now: Now) {
        // A first frame has nothing to be timed against, and the connection started caught up.
        if let Some((last_rx_us, last_mono)) = self.arrivals.last {
            // A skipped frame leaves `last` alone, so the next is timed against the latest stamp
            // and the instant it arrived.
            let Some(bridge_elapsed_us) = bridge_step_us(last_rx_us, rx_us) else { return };
            let host_elapsed_us = now.mono.saturating_duration_since(last_mono).as_micros() as u64;

            let line_us = behind_us(self.config.link);
            let arrivals = &mut self.arrivals;
            let lag_us =
                calculate_updated_lag(arrivals.backlog_lag_us, bridge_elapsed_us, host_elapsed_us);
            arrivals.backlog_lag_us = lag_us;
            arrivals.lag_peak_us = arrivals.lag_peak_us.max(lag_us);
            match lag_transition(arrivals.behind_since.is_some(), lag_us, line_us) {
                Some(LagTransition::FellBehind) => {
                    arrivals.behind_since = Some(now.mono);
                    arrivals.behind_peak_us = lag_us;
                    tracing::info!(
                        slot = %self.slot_label(slot),
                        last_rx_us,
                        rx_us,
                        bridge_elapsed_us,
                        host_elapsed_us,
                        lag_us,
                        "host fell behind the device"
                    );
                }
                Some(LagTransition::CaughtUp) => self.close_behind(now),
                None => arrivals.behind_peak_us = arrivals.behind_peak_us.max(lag_us),
            }
        }
        self.arrivals.last = Some((rx_us, now.mono));
    }

    /// End the spell behind the bridge that [`Self::note_arrival`] opened, and say so.
    fn close_behind(&mut self, now: Now) {
        let Some(since) = self.arrivals.behind_since.take() else { return };
        let peak_us = std::mem::take(&mut self.arrivals.behind_peak_us);
        let lasted_ms = now.mono.saturating_duration_since(since).as_millis() as u64;
        tracing::info!(peak_us, lasted_ms, "host caught up with the device");
    }

    /// Forget every arrival and assume the host is caught up, as on start: the link just came up
    /// or went down, and a connection starts with nothing stale in it ([`Self::note_arrival`]). An
    /// open spell ends unlogged, since no frame said the host caught up.
    ///
    /// [`Arrivals::lag_peak_us`] stays: it covers the time since the last host sample, so the next
    /// row still tells of a lag measured before the link changed.
    pub(super) fn reset_arrivals(&mut self) {
        let lag_peak_us = self.arrivals.lag_peak_us;
        self.arrivals = Arrivals { lag_peak_us, ..Arrivals::default() };
    }

    /// Whether the host is reading the link live, so a record handled now says what holds now. A
    /// stale heartbeat still proves the node, but the epoch it reports is history.
    pub(super) fn reading_live(&self) -> bool {
        self.arrivals.backlog_lag_us < behind_us(self.config.link)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BEHIND_BLUETOOTH_US, BEHIND_USB_US, LagTransition, behind_us, bridge_step_us,
        lag_transition,
    };
    use std::time::{Duration, Instant};

    use wartui_proto::bus::Slot;

    use crate::engine::{EngineConfig, FleetEngine, Now};
    use crate::record::HostLink;

    const LINE: u64 = BEHIND_USB_US;

    /// An engine over `link` that has read five frames 50 ms apart on the bridge's clock, a
    /// millisecond apart on the host's: about 200 ms of lag.
    fn clumped(link: Option<HostLink>) -> FleetEngine {
        let base = Instant::now();
        let at = |ms: u64| Now { mono: base + Duration::from_millis(ms), unix_ms: 0 };
        let mut engine = FleetEngine::new(EngineConfig { link, ..EngineConfig::default() }, at(0));
        let slot = Slot::new(0, 0).expect("a slot");
        for n in 0..5u32 {
            engine.note_arrival(slot, n * 50_000, at(u64::from(n)));
        }
        engine
    }

    #[test]
    fn lag_transition_falls_behind_when_measured_lag_reaches_threshold() {
        assert_eq!(lag_transition(false, LINE, LINE), Some(LagTransition::FellBehind));
        assert_eq!(lag_transition(false, LINE - 1, LINE), None);
    }

    #[test]
    fn lag_transition_catches_up_when_lag_drops_below_threshold() {
        assert_eq!(lag_transition(true, 0, LINE), Some(LagTransition::CaughtUp));
        assert_eq!(lag_transition(true, LINE - 1, LINE), Some(LagTransition::CaughtUp));
    }

    #[test]
    fn lag_transition_reports_nothing_when_spell_continues() {
        // One line per transition, never per frame.
        assert_eq!(lag_transition(true, LINE * 30, LINE), None);
        assert_eq!(lag_transition(false, 0, LINE), None);
    }

    #[test]
    fn bridge_step_us_gives_none_when_stamp_precedes_last() {
        assert_eq!(bridge_step_us(1_000_000, 999_990), None);
    }

    #[test]
    fn bridge_step_us_gives_none_when_stamp_repeats_last() {
        assert_eq!(bridge_step_us(1_000_000, 1_000_000), None);
    }

    #[test]
    fn bridge_step_us_counts_forward_when_clock_wraps() {
        assert_eq!(bridge_step_us(u32::MAX - 4, 5), Some(10));
    }

    #[test]
    fn bridge_step_us_counts_difference_when_stamp_follows_last() {
        assert_eq!(bridge_step_us(1_000_000, 1_250_000), Some(250_000));
    }

    #[test]
    fn behind_us_gives_usb_threshold_when_link_is_usb_or_simulated() {
        assert_eq!(behind_us(Some(HostLink::Usb)), BEHIND_USB_US);
        assert_eq!(behind_us(None), BEHIND_USB_US);
    }

    #[test]
    fn behind_us_gives_wider_threshold_when_link_is_bluetooth() {
        assert_eq!(behind_us(Some(HostLink::Bluetooth)), BEHIND_BLUETOOTH_US);
        const { assert!(BEHIND_BLUETOOTH_US > BEHIND_USB_US) };
    }

    #[test]
    fn engine_opens_no_spell_when_bluetooth_clump_lags_under_its_threshold() {
        let engine = clumped(Some(HostLink::Bluetooth));
        assert!(engine.reading_live());
        assert!(engine.arrivals.behind_since.is_none(), "no spell behind the device");
    }

    #[test]
    fn engine_opens_spell_when_usb_clump_lags_over_its_threshold() {
        let engine = clumped(Some(HostLink::Usb));
        assert!(!engine.reading_live());
        assert!(engine.arrivals.behind_since.is_some(), "a spell behind the device");
    }
}
