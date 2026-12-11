//! What an upload logs when a site does not queue it, against local listeners only.

use std::cell::RefCell;
use std::fmt::Write;
use std::path::Path;

use wartui_app::settings::ApiKeys;
use wartui_app::upload::testing::{EPOCH_MS, capture, serve_once, sighting};
use wartui_app::upload::{Consent, Endpoints, Options, Prepare, Prepared, prepare, upload};
use wartui_core::store::UploadSite;

/// A local server for a site the test should never reach.
const NOWHERE: &str = "http://127.0.0.1:9";

/// What WiGLE answers for a path it does not route.
const NOT_FOUND: &str = r#"{"code":404,"message":"HTTP 404 Not Found"}"#;

const WIGLE_TOKEN: &str = "exampletoken789";
const WDGWARS_KEY: &str = "examplekey123";

thread_local! {
    /// This thread's captured events, while [`Logs::during`] runs.
    static CAPTURED: RefCell<Option<Vec<Event>>> = const { RefCell::new(None) };
}

/// One event's fields, in the order logged.
struct Event(Vec<(String, String)>);

impl Event {
    /// The value of the field `name`.
    fn field(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(field, _)| field == name).map(|(_, value)| value.as_str())
    }

    /// Every field as `field=value` text.
    fn text(&self) -> String {
        self.0.iter().fold(String::new(), |mut text, (field, value)| {
            write!(&mut text, "{field}={value} ").unwrap();
            text
        })
    }
}

/// The upload module's WARN events, each as its fields.
///
/// One global subscriber with a per-thread capture, not `with_default` per test: a scoped
/// subscriber coming and going while other tests run lets tracing cache a callsite as disabled.
struct Logs;

impl tracing::Subscriber for Logs {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        struct Fields(Vec<(String, String)>);
        impl tracing::field::Visit for Fields {
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                self.0.push((field.name().to_owned(), value.to_owned()));
            }

            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push((field.name().to_owned(), format!("{value:?}")));
            }
        }
        let metadata = event.metadata();
        if *metadata.level() != tracing::Level::WARN || metadata.target() != "wartui_app::upload" {
            return;
        }
        let mut fields = Fields(Vec::new());
        event.record(&mut fields);
        CAPTURED
            .with_borrow_mut(|events| events.as_mut().map(|events| events.push(Event(fields.0))));
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

impl Logs {
    /// Runs `f`, then returns the events it logged on this thread.
    fn during(f: impl FnOnce()) -> Vec<Event> {
        static INSTALL: std::sync::Once = std::sync::Once::new();
        INSTALL.call_once(|| tracing::subscriber::set_global_default(Logs).expect("no other"));
        // A callsite another thread registered while the sink was being installed can have
        // cached it as disabled; recompute every callsite's interest.
        tracing::callsite::rebuild_interest_cache();
        CAPTURED.set(Some(Vec::new()));
        f();
        CAPTURED.take().unwrap_or_default()
    }
}

/// The upload of a capture with one row to the site `keys` signs in to.
fn prepared(dir: &Path, keys: &ApiKeys, site: UploadSite) -> (Prepared, std::path::PathBuf) {
    let db = capture(dir, vec![sighting([2, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0))]);
    let options = Options::new("0.0.0", dir);
    let outcomes = prepare(keys, &db, &options).unwrap();
    let prepared = outcomes
        .into_iter()
        .find_map(|(of, prepare)| (of == site).then_some(prepare))
        .map(Prepare::ready)
        .expect("the site was prepared");
    (prepared, db)
}

/// The one "upload not queued" event an upload to `site`, answered 404, logs.
fn logged_404(keys: &ApiKeys, site: UploadSite) -> Event {
    let dir = tempfile::tempdir().unwrap();
    let (prepared, db) = prepared(dir.path(), keys, site);
    let consent = Consent::to(&prepared);
    let (base, server) = serve_once("404 Not Found", NOT_FOUND);
    let endpoints = match site {
        UploadSite::Wdgwars => Endpoints { wdgwars: base, wigle: NOWHERE.to_owned() },
        UploadSite::Wigle => Endpoints { wdgwars: NOWHERE.to_owned(), wigle: base },
    };

    let mut events = Logs::during(|| {
        let outcome = upload(prepared, consent, &db, &endpoints, |_| {});
        assert!(outcome.failed(), "{outcome:?}");
    });
    server.join().unwrap();

    events.retain(|event| event.field("message") == Some("upload not queued"));
    assert_eq!(events.len(), 1, "{:?}", events.iter().map(Event::text).collect::<Vec<_>>());
    events.remove(0)
}

#[test]
fn upload_logs_site_status_and_url_when_wigle_does_not_queue() {
    let keys = ApiKeys {
        wigle_name: "AIDexamplename".to_owned(),
        wigle_token: WIGLE_TOKEN.to_owned(),
        ..ApiKeys::default()
    };
    let event = logged_404(&keys, UploadSite::Wigle);
    let text = event.text();

    assert_eq!(event.field("site"), Some("wigle"), "{text}");
    assert!(event.field("status").is_some_and(|status| status.contains("404")), "{text}");
    assert!(event.field("url").is_some_and(|url| url.ends_with("/api/v2/file/upload")), "{text}");
    // The credentials stay out of the log.
    assert!(!text.contains(WIGLE_TOKEN), "{text}");
    assert!(!text.contains("Basic "), "{text}");
}

#[test]
fn upload_logs_site_status_and_url_when_wdgwars_does_not_queue() {
    let keys = ApiKeys { wdgwars: WDGWARS_KEY.to_owned(), ..ApiKeys::default() };
    let event = logged_404(&keys, UploadSite::Wdgwars);
    let text = event.text();

    assert_eq!(event.field("site"), Some("wdgwars"), "{text}");
    assert!(event.field("status").is_some_and(|status| status.contains("404")), "{text}");
    assert!(event.field("url").is_some_and(|url| url.ends_with("/api/v2/upload-csv")), "{text}");
    // The key stays out of the log.
    assert!(!text.contains(WDGWARS_KEY), "{text}");
    assert!(!text.contains("Basic "), "{text}");
}
