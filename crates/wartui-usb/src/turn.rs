//! One holder at a time, and a bounded wait for the last one to let go: what [`crate::FdPorts`]
//! counts its opens with. It names nothing of USB, so its tests need no device.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// What one holder at a time may have. Clones share it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Turn(Arc<Shared>);

#[derive(Debug, Default)]
struct Shared {
    taken: Mutex<bool>,
    /// Notified as a holder lets go.
    freed: Condvar,
}

impl Turn {
    /// Take the turn, waiting up to `within` for the last holder to drop its [`Taken`]. `None` when
    /// it has not by then. It blocks the calling thread.
    pub(crate) fn take(&self, within: Duration) -> Option<Taken> {
        let taken = self.0.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut taken, _) = self
            .0
            .freed
            .wait_timeout_while(taken, within, |taken| *taken)
            .unwrap_or_else(PoisonError::into_inner);
        if *taken {
            return None;
        }
        *taken = true;
        Some(Taken(Arc::clone(&self.0)))
    }
}

/// The turn, held until this drops.
#[derive(Debug)]
pub(crate) struct Taken(Arc<Shared>);

impl Drop for Taken {
    fn drop(&mut self) {
        *self.0.taken.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.0.freed.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// Longer than any test here should wait.
    const LONG: Duration = Duration::from_secs(30);

    #[test]
    fn turn_waits_for_last_holder_when_it_lets_go_on_another_thread() {
        let turn = Turn::default();
        let first = turn.take(Duration::ZERO).expect("nobody has it");
        let held_for = Duration::from_millis(50);
        let started = Instant::now();
        let holder = std::thread::spawn(move || {
            std::thread::sleep(held_for);
            drop(first);
        });

        let second = turn.take(LONG);
        let waited = started.elapsed();
        holder.join().expect("the holder ends");
        assert!(second.is_some());
        assert!(waited >= held_for, "not taken while held: {waited:?}");
        assert!(waited < LONG, "woken as it was let go: {waited:?}");
    }

    #[test]
    fn turn_refuses_when_last_holder_keeps_it_past_the_bound() {
        let turn = Turn::default();
        let _first = turn.take(Duration::ZERO).expect("nobody has it");
        let within = Duration::from_millis(50);
        let started = Instant::now();
        assert!(turn.take(within).is_none());
        assert!(started.elapsed() >= within, "it waited first");
    }

    #[test]
    fn turn_is_free_again_when_an_open_that_took_it_fails() {
        let turn = Turn::default();
        drop(turn.take(Duration::ZERO).expect("nobody has it"));
        assert!(turn.take(Duration::ZERO).is_some());
    }
}
