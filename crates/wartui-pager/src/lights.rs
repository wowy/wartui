//! The status LED and the vibration motor, from the view: a pure state, so tests read the requests
//! rather than a Pager.
//!
//! **The LED is the fleet at a glance.** It blinks red while the link is down, and else shows the
//! worst node's severity: green for nothing to do or a notice, yellow for a warning and red for a
//! fault. An empty fleet is a warning, since nothing is being captured. It is sent only when it
//! changes, since each `LED` is a firmware command.
//!
//! **With no device it is the sources at a glance.** There is no link to be down and no node, so it
//! never shows red: green while every source of the capture's runs, and yellow while one does not,
//! as during the wait for a fix, or runs with its 6 GHz off.
//!
//! **The Pager vibrates once when the link drops**, never on a capture's first view, so a driver
//! who is not looking at the screen still learns of a dead capture.
//!
//! **[`Lights::finish`] hands the LED back** with the firmware's `FINISH`, at each capture's end
//! and at exit. A signal stop sends none: the `LED` command takes about 0.4 s of the second the
//! firmware allows before `SIGKILL`, so the payload hands the LED back itself.

use wartui_app::view::{HostShown, Severity, View};
use wartui_core::source::SourceState;

use crate::device::Request;

/// How long the Pager vibrates when the link drops, in milliseconds.
pub const VIBRATE_MS: u32 = 400;

/// What the LED and the motor were last told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lights {
    /// The LED's last state and pattern.
    led: Option<(&'static str, &'static str)>,
    /// Whether the link was up in the last view, or `None` before a capture's first.
    link_up: Option<bool>,
}

impl Lights {
    /// Nothing sent yet.
    #[must_use]
    pub const fn new() -> Self {
        Self { led: None, link_up: None }
    }

    /// The requests that bring the LED and the motor up to `view`.
    pub fn on_view(&mut self, view: &View) -> Vec<Request> {
        let mut requests = Vec::new();
        let led = if view.link.host == HostShown::None {
            if all_scan(view) { ("G", "SOLID") } else { ("Y", "SOLID") }
        } else if view.link.up {
            match worst(view) {
                Severity::Ok | Severity::Notice => ("G", "SOLID"),
                Severity::Warning => ("Y", "SOLID"),
                Severity::Fault => ("R", "SOLID"),
            }
        } else {
            ("R", "SLOW")
        };
        if self.led != Some(led) {
            self.led = Some(led);
            requests
                .push(Request::Led { state: led.0.to_owned(), pattern: Some(led.1.to_owned()) });
        }
        if self.link_up.replace(view.link.up) == Some(true) && !view.link.up {
            requests.push(Request::Vibrate(VIBRATE_MS));
        }
        requests
    }

    /// Hand the LED back to the firmware, and forget the capture, so the next starts afresh.
    pub fn finish(&mut self) -> Request {
        *self = Self::new();
        Request::Led { state: "FINISH".to_owned(), pattern: None }
    }
}

/// Whether the capture has sources and each of them runs.
fn all_scan(view: &View) -> bool {
    !view.sources.is_empty()
        && view.sources.iter().all(|source| source.state == SourceState::Running)
}

/// The worst node's severity, or a warning with no node.
fn worst(view: &View) -> Severity {
    let rank = |severity: Severity| match severity {
        Severity::Ok => 0,
        Severity::Notice => 1,
        Severity::Warning => 2,
        Severity::Fault => 3,
    };
    view.nodes
        .iter()
        .map(|node| node.severity)
        .max_by_key(|&s| rank(s))
        .unwrap_or(Severity::Warning)
}
