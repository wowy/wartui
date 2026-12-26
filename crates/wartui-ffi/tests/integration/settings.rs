//! `Settings` over a phone's `SettingsStore` and `SecretStore`, held in memory here, opened alone
//! and saved through an `App`.

use std::sync::Arc;

use wartui_app::settings::Invalid;
use wartui_ffi::{App, Settings, SettingsError, SettingsStore, StoreFailure};
use wartui_mobile::{Intent, KeyName, SettingsIntent};

use crate::common::{Memory, Secrets, config, until_model};

#[test]
fn settings_open_fails_when_stored_text_is_malformed() {
    let opened = Settings::open(Memory::holding("excluded-ssids = [unclosed"), None);
    let Err(SettingsError::Malformed { place, detail }) = opened else {
        panic!("{opened:?}");
    };
    assert_eq!(place, "memory");
    let detail = detail.expect("the parser names a place");
    assert!(detail.starts_with("line 1, column "), "{detail}");
}

#[test]
fn settings_open_quotes_no_value_when_api_key_unquoted() {
    // The app may show or log the detail, so it names the line and not what is on it.
    let opened = Settings::open(Memory::holding("[api-keys]\nwdgwars = abc123\n"), None);
    let Err(SettingsError::Malformed { detail, .. }) = opened else {
        panic!("{opened:?}");
    };
    let detail = detail.expect("the parser names a place");
    assert!(!detail.contains("abc123"), "{detail}");
    assert!(detail.starts_with("line 2, column "), "{detail}");
}

#[test]
fn settings_open_gives_only_line_and_column_when_parser_quotes_the_value() {
    // toml quotes a value of the wrong type in its message.
    let poison = "GATT status 257 CCCD D-Bus os error 16";
    let opened = Settings::open(Memory::holding(&format!("excluded-ssids = \"{poison}\"\n")), None);
    let Err(SettingsError::Malformed { detail, .. }) = opened else {
        panic!("{opened:?}");
    };
    let detail = detail.expect("the parser names a place");
    let (line, column) = detail.split_once(", ").expect("a line and a column");
    assert_eq!(line, "line 1", "{detail}");
    let column = column.strip_prefix("column ").expect("a column");
    assert!(column.parse::<usize>().is_ok(), "{detail}");
}

#[test]
fn settings_open_carries_no_store_words_when_store_cannot_read() {
    let opened = Settings::open(Arc::new(Unreadable), None);
    let Err(error @ SettingsError::Read { .. }) = opened else { panic!("{opened:?}") };
    let SettingsError::Read { place } = &error else { unreachable!() };
    assert_eq!(place, "unreadable");
    assert!(!error.to_string().contains("GATT"), "{error}");
}

/// A store whose text cannot be read, failing in a stack's words.
struct Unreadable;

impl SettingsStore for Unreadable {
    fn load(&self) -> Result<Option<String>, StoreFailure> {
        Err(StoreFailure::Failed { detail: "GATT status 257 CCCD D-Bus os error 16".to_owned() })
    }

    fn save(&self, _text: String, _secret: bool) -> Result<(), StoreFailure> {
        Ok(())
    }

    fn place(&self) -> Result<String, StoreFailure> {
        Ok("unreadable".to_owned())
    }
}

#[test]
fn settings_open_names_the_rule_when_stored_text_is_invalid() {
    let opened =
        Settings::open(Memory::holding("excluded-ssids = [\"HomeNet\", \"HomeNet\"]"), None);
    let Err(SettingsError::Invalid { place, reason }) = opened else { panic!("{opened:?}") };
    assert_eq!(place, "memory");
    assert_eq!(reason, Invalid::ListedSsid("HomeNet".to_owned()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_keep_api_key_in_secret_store_when_key_is_set_through_app() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (store, secrets) = (Arc::new(Memory::default()), Arc::new(Secrets::default()));
    let settings = Settings::open(store.clone(), Some(secrets.clone())).expect("opens empty");
    let app = App::start(config(dir.path()), None, settings, None, None, None, None, None, None)
        .expect("starts");
    // Obviously fake, and typed with the spaces a paste brings.
    let text = " AAAAAAAAAA ".to_owned();

    app.send(Intent::Settings(SettingsIntent::SetKey { key: KeyName::Wdgwars, text }))
        .expect("the app takes it");
    until_model(&app, |model| model.settings.keys.wdgwars.is_some()).await;
    app.shutdown().await;

    let secret = secrets.text().expect("the keys saved");
    assert!(secret.contains("\"AAAAAAAAAA\""), "{secret}");
    let text = store.text().expect("saved");
    assert!(!text.contains("AAAAAAAAAA"), "{text}");

    let reopened = Settings::open(store, Some(secrets)).expect("reopens");
    let app = App::start(config(dir.path()), None, reopened, None, None, None, None, None, None)
        .expect("starts");
    assert!(app.model().value.settings.keys.wdgwars.is_some(), "the key is read back");
    app.shutdown().await;
}
