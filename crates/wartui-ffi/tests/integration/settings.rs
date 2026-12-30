//! `Settings` over a phone's `SettingsStore` and `SecretStore`, held in memory here, and read and
//! saved through an `App`.

use std::path::Path;
use std::sync::Arc;

use wartui_app::settings::form::Row;
use wartui_app::settings::testing::PhoneStore;
use wartui_app::settings::{SecretStore as _, Setting, SettingChange, StoredValue};
use wartui_ffi::{App, SecretStore, Settings, SettingsStore, StoreFailure};
use wartui_mobile::{Intent, KeyName, SettingsIntent, SettingsModel};

use crate::common::{config, opened, until_model};

fn app(dir: &Path, settings: Arc<Settings>) -> Arc<App> {
    App::start(config(dir), None, settings, None, None, None, None, None, None).expect("starts")
}

fn send(app: &App, intent: SettingsIntent) {
    app.send(Intent::Settings(intent)).expect("the app takes it");
}

fn faults(model: &SettingsModel) -> Vec<&str> {
    model.faults.iter().map(|line| line.text.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_keep_api_key_in_secret_store_when_key_is_set_through_app() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = self::app(dir.path(), opened(&phone));
    // Obviously fake, and typed with the spaces a paste brings.
    let text = " AAAAAAAAAA ".to_owned();

    send(&app, SettingsIntent::SetKey { key: KeyName::Wdgwars, text });
    until_model(&app, |model| model.settings.keys.wdgwars.is_some()).await;
    app.shutdown().await;

    assert_eq!(phone.secret(Setting::WdgwarsKey).as_deref(), Some("AAAAAAAAAA"));
    assert_eq!(phone.writes(), [["api-keys.wdgwars"]], "nothing went to the settings store");

    let app = self::app(dir.path(), opened(&phone));
    assert!(app.model().value.settings.keys.wdgwars.is_some(), "the key is read back");
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_cross_as_values_when_saved_through_app() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = self::app(dir.path(), opened(&phone));
    send(&app, SettingsIntent::AddExcluded("HomeNet".to_owned()));
    send(&app, SettingsIntent::Step { row: Row::WaitForFix, delta: 1 });
    until_model(&app, |model| model.notice.is_some()).await;
    app.shutdown().await;

    let listed = StoredValue::Texts(vec!["HomeNet".to_owned()]);
    assert!(phone.value(Setting::ExcludedSsids) == Some(listed));
    assert_eq!(phone.value(Setting::GpsWaitForFix), Some(StoredValue::Flag(false)));

    let app = self::app(dir.path(), opened(&phone));
    let model = app.model().value.settings;
    assert_eq!(model.excluded, ["HomeNet"]);
    assert_eq!((model.faults, model.excluded_lock, model.new_excluded), (vec![], None, None));
    app.shutdown().await;
}

/// A phone whose settings and keychain both throw, in a stack's words.
struct Throwing;

fn thrown() -> StoreFailure {
    StoreFailure::Failed { detail: "GATT status 257 CCCD D-Bus os error 16".to_owned() }
}

impl SettingsStore for Throwing {
    fn get(&self, _key: String) -> Result<Option<StoredValue>, StoreFailure> {
        Err(thrown())
    }

    fn save(&self, _changes: Vec<SettingChange>) -> Result<(), StoreFailure> {
        Err(thrown())
    }
}

impl SecretStore for Throwing {
    fn get(&self, _key: String) -> Result<Option<String>, StoreFailure> {
        Err(thrown())
    }

    fn save(&self, _key: String, _value: Option<String>) -> Result<(), StoreFailure> {
        Err(thrown())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_open_naming_every_fault_when_stores_throw() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = app(dir.path(), Settings::open(Arc::new(Throwing), Arc::new(Throwing)));

    let model = app.model().value;

    assert_eq!(faults(&model.settings).len(), 8, "{:?}", model.settings.faults);
    assert!(model.settings.excluded_lock.is_some());
    assert!(model.scan.start_lock.wifi.is_some());
    // None in the store's own words, a failed save's included.
    send(&app, SettingsIntent::Step { row: Row::WaitForFix, delta: 1 });
    let failed = until_model(&app, |model| model.notice.is_some()).await.value;
    let notice = failed.notice.expect("a notice").line.text;
    assert_eq!(notice, "settings not saved");
    for line in faults(&failed.settings) {
        assert!(!line.contains("GATT") && !line.contains("257"), "{line}");
    }
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_start_new_excluded_list_when_app_confirms_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    // What a phone may leave in place of a list it lost.
    phone.set(Setting::ExcludedSsids, StoredValue::Text("lost".to_owned()));
    phone.set_secret(Setting::WigleName, "AIDexamplename");
    let app = app(dir.path(), opened(&phone));
    assert!(app.model().value.settings.excluded_lock.is_some());

    send(&app, SettingsIntent::StartNewExcluded);
    let asked = until_model(&app, |model| model.settings.new_excluded.is_some()).await.value;
    let ticket = asked.settings.new_excluded.expect("a confirm").ticket;
    send(&app, SettingsIntent::ConfirmNewExcluded { ticket });
    let new = until_model(&app, |model| model.settings.excluded_lock.is_none()).await.value;

    assert!(new.settings.faults.is_empty());
    assert_eq!(phone.value(Setting::ExcludedSsids), Some(StoredValue::Texts(Vec::new())));
    assert!(phone.get(Setting::WigleName.key()).is_ok_and(|key| key.is_some()), "left alone");
    app.shutdown().await;
}
