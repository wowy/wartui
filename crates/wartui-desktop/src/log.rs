//! The log file a front end writes with `--log-file`, shared so every desktop front end keeps the
//! same rule: **no API key reaches a log, at any level.**
//!
//! An operator attaches a log to a bug report. ureq-proto logs every byte of each request head it
//! writes at `trace`, and a head carries the API keys: WDGWars' `X-API-Key`, and WiGLE's name and
//! token in its `Authorization`. So its target is capped at `debug` whatever `RUST_LOG` asks for
//! ([`UREQ_PROTO`]).
//!
//! **No territory request's box reaches a log either.** Its query names where the map looks, and
//! so where the operator is. `ureq` writes a request's path and query in `debug` lines once `trace`
//! is on for any target, so its target is capped at `info` ([`UREQ`]), whatever `RUST_LOG` asks
//! for. A front end that fetches territories, as the Pager does, writes its log through here.
//!
//! Non-blocking, because the engine is on the other end of some of these events and a log write
//! must never be what delays an assignment.

use std::io;
use std::path::Path;

use tracing_subscriber::filter::{EnvFilter, FilterExt as _, LevelFilter, Targets};
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{Layer, registry::LookupSpan};

pub use tracing_appender::non_blocking::WorkerGuard;

/// The filter a log file gets when `RUST_LOG` is unset.
const DEFAULT_FILTER: &str = "info";

/// The target ureq-proto logs under, capped at `debug` in the log file whatever `RUST_LOG` says.
/// Its `debug` lines carry no header value.
const UREQ_PROTO: &str = "ureq_proto";

/// The target ureq logs under, capped at `info` in the log file whatever `RUST_LOG` says. Its
/// `debug` lines carry a request's query. It is a prefix of [`UREQ_PROTO`], whose own, longer
/// directive outranks it there.
const UREQ: &str = "ureq";

/// Send `tracing` output to `path`, appending, if one was given, and log that `name` at `version`
/// is starting. `RUST_LOG` sets the filter.
///
/// Returns the worker guard, which flushes what is queued when it is dropped: hold it for the
/// whole process, since the last thing logged before an exit is usually the interesting one.
///
/// # Errors
/// When the file cannot be opened.
pub fn to_file(path: Option<&Path>, name: &str, version: &str) -> io::Result<Option<WorkerGuard>> {
    let Some(path) = path else { return Ok(None) };
    let file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    let (writer, guard) = tracing_appender::non_blocking(file);
    let rust_log = std::env::var("RUST_LOG").ok();
    // `init` also bridges `log` into `tracing`, which is how ureq-proto's lines arrive.
    tracing_subscriber::registry().with(layer(rust_log.as_deref(), writer)).init();
    tracing::info!(version, "{name} starting");
    Ok(Some(guard))
}

/// The log file's layer: `rust_log`'s filter, or [`DEFAULT_FILTER`] when it is unset or does not
/// parse, then the [`UREQ_PROTO`] and [`UREQ`] caps.
///
/// The cap is a second filter joined with `and`, not a directive added to `RUST_LOG`'s: a more
/// specific directive, such as `ureq_proto::util=trace`, would outrank it.
pub fn layer<S, W>(rust_log: Option<&str>, writer: W) -> impl Layer<S>
where
    S: tracing::Subscriber + for<'span> LookupSpan<'span>,
    W: for<'writer> tracing_subscriber::fmt::MakeWriter<'writer> + Send + Sync + 'static,
{
    let filter = rust_log
        .and_then(|text| EnvFilter::try_new(text).ok())
        .unwrap_or_else(|| EnvFilter::new(DEFAULT_FILTER));
    let cap = Targets::new()
        .with_default(LevelFilter::TRACE)
        .with_target(UREQ_PROTO, LevelFilter::DEBUG)
        .with_target(UREQ, LevelFilter::INFO);
    tracing_subscriber::fmt::layer()
        // A log file is read with `tail`, and escape codes in one are noise.
        .with_ansi(false)
        .with_writer(writer)
        .with_filter(filter.and(cap))
}

#[cfg(test)]
mod tests {
    use tracing_subscriber::layer::SubscriberExt as _;

    use super::{DEFAULT_FILTER, layer};

    #[test]
    fn log_parses_default_filter_when_rust_log_unset() {
        assert!(tracing_subscriber::EnvFilter::try_new(DEFAULT_FILTER).is_ok());
    }

    /// A log file held in memory.
    #[derive(Clone, Default)]
    struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl tracing_subscriber::fmt::MakeWriter<'_> for Captured {
        type Writer = Self;

        fn make_writer(&self) -> Self {
            self.clone()
        }
    }

    /// What the log file holds when `RUST_LOG` is `rust_log` and `emit` logs.
    ///
    /// It needs no anchor dispatcher, which `wartui-bridge`'s `log_capture` explains. Only threads
    /// inside a capture reach [`traced`]'s lines. A record bridged from `log` skips tracing's
    /// callsite cache: `tracing-log` asks the thread's current dispatcher directly.
    fn logged_under(rust_log: &str, emit: fn()) -> String {
        let file = Captured::default();
        let subscriber = tracing_subscriber::registry().with(layer(Some(rust_log), file.clone()));
        tracing::subscriber::with_default(subscriber, emit);
        String::from_utf8(file.0.lock().unwrap().clone()).unwrap()
    }

    /// ureq-proto and wartui each log, as `tracing` events.
    fn traced() {
        tracing::trace!(target: "ureq_proto::util", "request head row");
        tracing::debug!(target: "ureq_proto::util", "request sent");
        tracing::trace!(target: "wartui", "wartui trace");
    }

    /// Install the `log` bridge `init` installs, once for every test.
    fn bridge() {
        static BRIDGE: std::sync::Once = std::sync::Once::new();
        // `LogTracer` hands each record to the thread's default subscriber, the test's own.
        BRIDGE.call_once(|| tracing_log::LogTracer::init().unwrap());
    }

    /// ureq-proto and wartui each log, as `log` records, which reach `tracing` through the bridge
    /// `init` installs. ureq-proto logs this way.
    fn bridged() {
        bridge();
        log::trace!(target: "ureq_proto::util", "request head row");
        log::debug!(target: "ureq_proto::util", "request sent");
        log::trace!(target: "wartui", "wartui trace");
    }

    /// `logged` holds ureq-proto's `debug` line and wartui's `trace` line, and not ureq-proto's
    /// `trace` row: each request head's bytes, API keys included.
    fn assert_capped(logged: &str) {
        assert!(!logged.contains("request head row"), "{logged}");
        assert!(logged.contains("request sent"), "{logged}");
        assert!(logged.contains("wartui trace"), "{logged}");
    }

    /// ureq logs a territory request's query, as a `log` record through the bridge, beside a
    /// line of its own at `info`.
    fn queried() {
        bridge();
        log::debug!(
            target: "ureq::unversioned::transport",
            "GET /api/member-territories?compact=1&bbox=-123,37,-122,38"
        );
        log::trace!(target: "ureq::pool", "pooled connection");
        log::info!(target: "ureq::run", "ureq info line");
        log::debug!(target: "ureq_proto::util", "request sent");
    }

    #[test]
    fn log_drops_ureq_debug_when_rust_log_is_trace() {
        for rust_log in ["trace", "trace,ureq=trace", "trace,ureq::unversioned=trace"] {
            let logged = logged_under(rust_log, queried);
            assert!(!logged.contains("bbox"), "{rust_log}: {logged}");
            assert!(!logged.contains("member-territories"), "{rust_log}: {logged}");
            assert!(!logged.contains("pooled connection"), "{rust_log}: {logged}");
            assert!(logged.contains("ureq info line"), "{rust_log}: {logged}");
            // ureq-proto keeps its own, longer cap.
            assert!(logged.contains("request sent"), "{rust_log}: {logged}");
        }
    }

    #[test]
    fn log_drops_ureq_proto_trace_when_rust_log_is_trace() {
        assert_capped(&logged_under("trace", traced));
    }

    #[test]
    fn log_drops_ureq_proto_trace_when_rust_log_names_its_module() {
        // A directive this specific outranks any added to `RUST_LOG`'s filter.
        assert_capped(&logged_under("trace,ureq_proto::util=trace", traced));
    }

    #[test]
    fn log_drops_ureq_proto_trace_when_bridged_from_log() {
        assert_capped(&logged_under("trace", bridged));
    }

    #[test]
    fn log_drops_ureq_proto_trace_when_bridged_from_log_and_rust_log_names_its_module() {
        assert_capped(&logged_under("trace,ureq_proto::util=trace", bridged));
    }
}
