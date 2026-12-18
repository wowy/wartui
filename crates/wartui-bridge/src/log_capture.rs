//! A log a test reads back: what the code under test logs on this thread while the capture is
//! held. A `#[tokio::test]` runs its spawned supervisor on the test's own thread, so a thread's
//! default subscriber sees the supervisor's lines without a global one that every test would share.
//!
//! **A second dispatcher stays registered for the whole run** ([`ANCHOR`]). While tracing knows
//! of one dispatcher alone, a log line first reached on any thread asks that thread's default
//! whether it is wanted. A test thread with no capture says never, tracing caches it for every
//! thread, and a capture on another thread loses the line. With two registered, tracing asks every
//! live dispatcher, the captures included.

use std::io;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use tracing::Dispatch;
use tracing::subscriber::{DefaultGuard, NoSubscriber};

/// A dispatcher that wants no line, registered once and never dropped.
static ANCHOR: OnceLock<Dispatch> = OnceLock::new();

/// The lines logged on this thread since [`Captured::start`], until it drops.
pub(crate) struct Captured {
    log: Arc<Mutex<Vec<u8>>>,
    _guard: DefaultGuard,
}

impl Captured {
    /// Capture this thread's log, at `info` and above, with no color.
    pub(crate) fn start() -> Self {
        ANCHOR.get_or_init(|| Dispatch::new(NoSubscriber::default()));
        let log = Arc::new(Mutex::new(Vec::new()));
        // A workspace build unifies the `ansi` feature in from another crate.
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer({
                let log = Arc::clone(&log);
                move || Writer(Arc::clone(&log))
            })
            .finish();
        let guard = tracing::subscriber::set_default(subscriber);
        Self { log, _guard: guard }
    }

    /// Each line logged so far that holds `text`.
    pub(crate) fn lines_with(&self, text: &str) -> Vec<String> {
        let log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&log)
            .lines()
            .filter(|line| line.contains(text))
            .map(str::to_owned)
            .collect()
    }
}

struct Writer(Arc<Mutex<Vec<u8>>>);

impl io::Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
