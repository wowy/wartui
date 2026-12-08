//! The stop signals a front end exits cleanly on: `SIGTERM`, `SIGHUP` and `SIGINT`.
//!
//! They are the stops that do not arrive as a key. A window closing, a `kill` or a logout are
//! ordinary ways to end a capture. `SIGINT` covers a front end with no terminal key, such as the
//! Pager, whose firmware sends it to the payload's process group and then `SIGKILL` about 1 s
//! later. A view in raw mode reads ctrl-c as a key, so `SIGINT` reaches it only from outside.
//!
//! Each has to reach the orderly exit. Leaving by a route that skips the transport's `Shutdown`
//! guard leaves whatever was queued for the bridge in the tty's output queue, and closing a tty
//! waits for that queue to drain against a device that may not be reading. The wait is inside
//! the driver, so the process survives `SIGKILL` still holding the port and the only way out is
//! unplugging the board. None of these stops should cost a replug. This is the rule `wartui`'s
//! view, `sniff` and `update-nodes` point at.
//!
//! Built **once**, before the loop that selects on it, which is why it is a value
//! rather than an `async fn` called in the arm: asking tokio for a signal stream
//! installs a process-wide handler that replaces the default disposition, and a
//! stream subscribes only from the moment it is created. One delivered between a
//! stream being dropped at the end of a select and the next being built is seen by
//! nobody, with the default action already gone — so the capture carries on deaf and
//! the operator is left with `kill -9`. Ctrl-c is no exception, so it too gets a stream
//! built once here, on every target.
//!
//! Never fires if the handlers cannot be installed. A future that fired
//! spuriously here would quit a capture for no reason at all.

/// Listens for the process being asked to stop by a signal rather than a key.
#[cfg(unix)]
pub struct Terminate {
    // `Option` because a failure to install is not a failure to run: a process
    // that cannot watch for `SIGTERM` still has a `q` key.
    term: Option<tokio::signal::unix::Signal>,
    hup: Option<tokio::signal::unix::Signal>,
    int: Option<tokio::signal::unix::Signal>,
}

#[cfg(unix)]
impl Terminate {
    pub fn new() -> Self {
        use tokio::signal::unix::{SignalKind, signal};
        Self {
            term: signal(SignalKind::terminate()).ok(),
            hup: signal(SignalKind::hangup()).ok(),
            int: signal(SignalKind::interrupt()).ok(),
        }
    }

    /// Resolves when one of them arrives. Cancel-safe, as `Signal::recv` is,
    /// so losing the race in a `select!` drops nothing.
    pub async fn recv(&mut self) {
        tokio::select! {
            () = on(&mut self.term) => {}
            () = on(&mut self.hup) => {}
            () = on(&mut self.int) => {}
        }
    }
}

/// Resolves when `signal` arrives, and never when it was not installed.
#[cfg(unix)]
async fn on(signal: &mut Option<tokio::signal::unix::Signal>) {
    match signal {
        Some(signal) => {
            signal.recv().await;
        }
        None => std::future::pending().await,
    }
}

/// Only ctrl-c to catch.
#[cfg(not(unix))]
pub struct Terminate {
    ctrl_c: Option<tokio::signal::windows::CtrlC>,
}

#[cfg(not(unix))]
impl Terminate {
    pub fn new() -> Self {
        Self { ctrl_c: tokio::signal::windows::ctrl_c().ok() }
    }

    /// Resolves at a ctrl-c, and never when the handler was not installed. Cancel-safe, as
    /// `CtrlC::recv` is.
    pub async fn recv(&mut self) {
        match &mut self.ctrl_c {
            Some(ctrl_c) => {
                ctrl_c.recv().await;
            }
            None => std::future::pending().await,
        }
    }
}

impl Default for Terminate {
    fn default() -> Self {
        Self::new()
    }
}
