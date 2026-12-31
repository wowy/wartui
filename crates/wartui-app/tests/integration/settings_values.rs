//! A phone's settings, each a value of its own: what opening them makes of a bad one, and what a
//! save writes.

use std::io;
use std::sync::{Arc, Mutex, OnceLock};

use tokio::sync::mpsc;
use tracing::Dispatch;
use tracing::subscriber::NoSubscriber;
use wartui_app::session::Controls;
use wartui_app::settings::testing::PhoneStore;
use wartui_app::settings::{
    ApiKeys, Bridge, Config, Fault, Gps, Link, Pager, PagerScreen, SaveError, SecretStore, Setting,
    SettingChange, Settings, SettingsEdit, StoredValue, ValueStore,
};
use wartui_core::engine::Snapshot;

use crate::common::{BRIDGE, OTHER_BRIDGE, snapshot};

/// The kinds a phone's store gives.
use StoredValue::{Flag, Number, Text, Texts};

/// A value for every setting a phone keeps, none its default.
fn full() -> Config {
    Config {
        excluded_ssids: vec!["HomeNet".to_owned(), "Pixel 9".to_owned()],
        bridge: Bridge {
            remember: None,
            mac: Some(BRIDGE),
            serial: Some("AAAAAAAAAA".to_owned()),
            bluetooth_address: Some("02:00:5E:10:44:C1".to_owned()),
            link: Some(Link::Bluetooth),
        },
        gps: Gps { rate_hz: Some(2), wait_for_fix: Some(false) },
        pager: Pager::default(),
        api_keys: ApiKeys {
            wdgwars: "abc123def456".to_owned(),
            wigle_name: "AIDexamplename".to_owned(),
            wigle_token: "exampletoken789".to_owned(),
        },
    }
}

fn text(text: &str) -> StoredValue {
    Text(text.to_owned())
}

fn texts(texts: &[&str]) -> StoredValue {
    Texts(texts.iter().map(|&text| text.to_owned()).collect())
}

/// Every row a settings screen saves, unmoved over `settings`.
fn unmoved(settings: &Settings) -> SettingsEdit {
    let saved = settings.saved();
    SettingsEdit {
        remember_bridge: settings.memory().is_enabled(),
        wait_for_fix: saved.gps.waits_for_fix(),
        api_keys: saved.api_keys,
        excluded_ssids: saved.excluded_ssids,
        ..SettingsEdit::default()
    }
}

/// [`Controls::follow`] over `settings`, as a session's follow task calls it.
fn follow(settings: &Settings, snapshot: &Snapshot) {
    let (tx, _rx) = mpsc::channel(4);
    Controls::new(tx, settings.clone(), Vec::new()).follow(snapshot);
}

#[test]
fn settings_over_values_open_defaults_when_stores_hold_nothing() {
    let store = PhoneStore::empty();
    let settings = store.settings();
    assert_eq!(settings.saved(), Config::default());
    assert_eq!(settings.faults(), []);
    assert!(!settings.excluded_unreadable());
    assert_eq!(settings.place().as_deref(), Some("the phone's settings"));
    assert!(store.writes().is_empty(), "opening writes nothing");
}

#[test]
fn settings_over_values_read_back_every_setting_when_saved() {
    let store = PhoneStore::empty();
    let settings = store.settings();
    let memory = settings.memory();
    memory.remember_on(BRIDGE, Some("AAAAAAAAAA".to_owned()));
    memory.remember_bluetooth(BRIDGE, "02:00:5E:10:44:C1".to_owned());
    let edit = SettingsEdit {
        gps_rate: Some(2),
        wait_for_fix: false,
        api_keys: full().api_keys,
        excluded_ssids: full().excluded_ssids,
        ..unmoved(&settings)
    };
    settings.save(&edit, None).unwrap();
    follow(&settings.clone().over(Link::Bluetooth), &snapshot(Some(BRIDGE)));

    assert_eq!(store.config(), full());
    assert_eq!(store.settings().memory().recall(), Some(BRIDGE), "and the device is remembered");
    // The TOML's keys and spellings.
    for (setting, key, value) in [
        (Setting::ExcludedSsids, "excluded-ssids", texts(&["HomeNet", "Pixel 9"])),
        (Setting::DeviceMac, "device.mac", text("02:00:5E:10:9D:24")),
        (Setting::DeviceSerial, "device.serial", text("AAAAAAAAAA")),
        (Setting::DeviceBluetoothAddress, "device.bluetooth-address", text("02:00:5E:10:44:C1")),
        (Setting::DeviceLink, "device.link", text("bluetooth")),
        (Setting::GpsRate, "gps.rate-hz", Number(2)),
        (Setting::GpsWaitForFix, "gps.wait-for-fix", Flag(false)),
    ] {
        assert_eq!(setting.key(), key);
        assert!(store.value(setting) == Some(value), "{key}");
    }
    for (setting, key, value) in [
        (Setting::WdgwarsKey, "api-keys.wdgwars", "abc123def456"),
        (Setting::WigleName, "api-keys.wigle-name", "AIDexamplename"),
        (Setting::WigleToken, "api-keys.wigle-token", "exampletoken789"),
    ] {
        assert_eq!(setting.key(), key);
        assert_eq!(store.secret(setting).as_deref(), Some(value));
    }
}

#[test]
fn settings_over_values_keep_remember_off_when_it_is_switched_off() {
    let store = PhoneStore::holding(&full());
    let settings = store.settings();
    settings.save(&SettingsEdit { remember_bridge: false, ..unmoved(&settings) }, None).unwrap();

    assert_eq!(store.value(Setting::DeviceRemember), Some(Flag(false)));
    assert_eq!(store.value(Setting::DeviceMac), None, "the device is forgotten");
    let reopened = store.settings();
    assert_eq!(reopened.faults(), []);
    assert!(!reopened.memory().is_enabled());
    reopened.save(&SettingsEdit { remember_bridge: true, ..unmoved(&reopened) }, None).unwrap();
    assert!(store.settings().memory().is_enabled());
}

#[test]
fn settings_over_values_reset_one_setting_when_its_value_is_unusable() {
    type Reset = fn(&mut Config);
    let cases: [(Setting, &[StoredValue], Reset); 7] = [
        (Setting::DeviceRemember, &[text("off"), Number(0)], |config| {
            config.bridge.remember = None;
        }),
        (Setting::DeviceMac, &[text("02:00:5E"), Number(2)], |config| config.bridge.mac = None),
        (Setting::DeviceSerial, &[Number(7), texts(&["A"])], |config| {
            config.bridge.serial = None;
        }),
        (Setting::DeviceBluetoothAddress, &[Flag(true)], |config| {
            config.bridge.bluetooth_address = None;
        }),
        (Setting::DeviceLink, &[text("wifi"), text("Bluetooth"), Flag(true)], |config| {
            config.bridge.link = None;
        }),
        // Another kind, past what a rate is held in, and past the rates a receiver takes.
        (
            Setting::GpsRate,
            &[text("2"), Number(-1), Number(256), Number(0), Number(200)],
            |config| {
                config.gps.rate_hz = None;
            },
        ),
        (Setting::GpsWaitForFix, &[text("false"), Number(0)], |config| {
            config.gps.wait_for_fix = None;
        }),
    ];
    for (setting, values, reset) in cases {
        for value in values {
            let store = PhoneStore::holding(&full());
            store.set(setting, value.clone());
            let mut wanted = full();
            reset(&mut wanted);

            let settings = store.settings();
            assert_eq!(settings.saved(), wanted, "{setting:?} as {value:?}");
            assert_eq!(settings.faults(), [Fault::Reset(setting)], "{setting:?} as {value:?}");
            assert!(!settings.excluded_unreadable());
            // Named in this run alone.
            assert_eq!(store.writes(), [[setting.key()]]);
            assert_eq!(store.value(setting), None);
            assert_eq!(store.settings().faults(), []);
        }
    }
}

#[test]
fn settings_over_values_reset_one_setting_when_store_fails_to_give_it() {
    for setting in [
        Setting::DeviceRemember,
        Setting::DeviceMac,
        Setting::DeviceSerial,
        Setting::DeviceBluetoothAddress,
        Setting::DeviceLink,
        Setting::GpsRate,
        Setting::GpsWaitForFix,
    ] {
        let store = PhoneStore::holding(&full());
        store.refuse(setting);
        let settings = store.settings();
        assert_eq!(settings.faults(), [Fault::Reset(setting)]);
        assert_eq!(settings.saved().excluded_ssids, full().excluded_ssids);
        assert_eq!(settings.saved().api_keys, full().api_keys);
        assert!(store.writes().is_empty(), "there is nothing known to remove");
        store.refuse_none();
        assert_eq!(store.config(), full(), "{setting:?} is as it was");
    }
}

#[test]
fn settings_over_values_drop_device_when_remember_is_off() {
    let store = PhoneStore::holding(&full());
    store.set(Setting::DeviceRemember, Flag(false));

    let settings = store.settings();

    let wanted = Bridge { remember: Some(false), link: Some(Link::Bluetooth), ..Bridge::default() };
    assert_eq!(settings.saved().bridge, wanted);
    assert_eq!(settings.memory().recall(), None);
    let device = [Setting::DeviceMac, Setting::DeviceSerial, Setting::DeviceBluetoothAddress];
    assert_eq!(settings.faults(), device.map(Fault::Reset));
    assert_eq!(store.writes().len(), 1, "removed in one save");
    assert!(device.iter().all(|&setting| store.value(setting).is_none()));
}

#[test]
fn settings_over_values_hold_list_unreadable_when_store_cannot_give_a_list() {
    // The text is what a phone's own store may leave in place of a list it lost.
    let wrong = [Some(text("lost")), Some(Flag(true)), Some(Number(0)), None];
    for value in wrong {
        let store = PhoneStore::holding(&full());
        match &value {
            Some(value) => store.set(Setting::ExcludedSsids, value.clone()),
            None => store.refuse(Setting::ExcludedSsids),
        }
        let left = store.value(Setting::ExcludedSsids);

        let settings = store.settings();

        assert!(settings.excluded_unreadable(), "{value:?}");
        assert_eq!(settings.faults(), [Fault::Unreadable(Setting::ExcludedSsids)]);
        assert_eq!(settings.saved(), Config { excluded_ssids: Vec::new(), ..full() });
        assert!(store.writes().is_empty());
        assert!(store.value(Setting::ExcludedSsids) == left, "left as it is");
        assert!(store.settings().excluded_unreadable(), "and so at the next launch");
    }
}

#[test]
fn settings_over_values_drop_bad_entries_alone_when_list_holds_them() {
    let long = "x".repeat(33);
    let store = PhoneStore::holding(&full());
    let held = ["", "HomeNet", &long, "Cafe", "HomeNet", "", "HomeNet", &long];
    store.set(Setting::ExcludedSsids, texts(&held));

    let settings = store.settings();

    assert_eq!(settings.saved().excluded_ssids, ["HomeNet", "Cafe"]);
    assert_eq!(settings.faults(), [Fault::EntriesDropped(6)]);
    assert!(!settings.excluded_unreadable());
    assert_eq!(store.value(Setting::ExcludedSsids), Some(texts(&["HomeNet", "Cafe"])));
    assert_eq!(store.settings().faults(), [], "named in this run alone");
    settings.save_excluded(&["HomeNet".to_owned()]).unwrap();
    assert_eq!(settings.faults(), [], "a list the operator has changed is one they have checked");
}

#[test]
fn settings_over_values_leave_key_stored_when_store_cannot_give_it() {
    type Key = fn(&mut ApiKeys) -> &mut String;
    let cases: [(Setting, Key); 3] = [
        (Setting::WdgwarsKey, |keys| &mut keys.wdgwars),
        (Setting::WigleName, |keys| &mut keys.wigle_name),
        (Setting::WigleToken, |keys| &mut keys.wigle_token),
    ];
    for (setting, key) in cases {
        let store = PhoneStore::holding(&full());
        let stored = store.secret(setting);
        store.refuse(setting);
        let mut wanted = full();
        key(&mut wanted.api_keys).clear();

        let settings = store.settings();
        assert_eq!(settings.faults(), [Fault::Unreadable(setting)]);
        assert_eq!(settings.saved(), wanted, "the other two are as they were");
        assert!(!settings.excluded_unreadable(), "it locks nothing");
        settings.save_api_keys(&wanted.api_keys).unwrap();
        assert_eq!(store.secret(setting), stored, "a save that changes no key leaves it");

        *key(&mut wanted.api_keys) = "typedagain".to_owned();
        settings.save_api_keys(&wanted.api_keys).unwrap();
        assert_eq!(store.secret(setting).as_deref(), Some("typedagain"));
        assert_eq!(settings.faults(), [], "a new key ends it");
        assert_eq!(store.writes(), [[setting.key()]], "and is all that was written");
    }
}

#[test]
fn settings_over_values_open_when_cleanup_fails() {
    let store = PhoneStore::holding(&full());
    store.set(Setting::GpsRate, Number(200));
    store.fail_values(true);
    let settings = store.settings();
    assert_eq!(settings.faults(), [Fault::Reset(Setting::GpsRate)]);
    assert_eq!(settings.saved().gps.rate_hz, None);
    assert_eq!(settings.saved().excluded_ssids, full().excluded_ssids);
    assert_eq!(
        store.settings().faults(),
        [Fault::Reset(Setting::GpsRate)],
        "named again at the next launch"
    );
}

/// Stores whose excluded list and WDGWars key are there and cannot be read.
fn unreadable() -> Arc<PhoneStore> {
    let store = PhoneStore::holding(&full());
    store.refuse(Setting::ExcludedSsids);
    store.refuse(Setting::WdgwarsKey);
    store
}

#[test]
fn settings_save_leaves_unreadable_list_and_key_when_something_else_changes() {
    let store = unreadable();
    let settings = store.settings();
    let faults =
        [Fault::Unreadable(Setting::ExcludedSsids), Fault::Unreadable(Setting::WdgwarsKey)];
    assert_eq!(settings.faults(), faults);

    settings.save_wait_for_fix(true).unwrap();
    // Whatever the edit carries: the list in force is not the operator's.
    let listed = vec!["Cafe".to_owned()];
    let edit =
        SettingsEdit { gps_rate: Some(3), excluded_ssids: listed.clone(), ..unmoved(&settings) };
    settings.save(&edit, None).unwrap();
    settings.save_excluded(&listed).unwrap();
    settings.memory().remember_on(OTHER_BRIDGE, None);
    follow(&settings.clone().over(Link::Usb), &snapshot(Some(OTHER_BRIDGE)));

    assert_eq!(settings.faults(), faults, "neither is written, so neither ends");
    assert_eq!(settings.saved().excluded_ssids, Vec::<String>::new());
    store.refuse_none();
    let kept = store.config();
    assert_eq!(kept.excluded_ssids, full().excluded_ssids);
    assert_eq!(kept.api_keys, full().api_keys);
    assert_eq!(kept.gps, Gps { rate_hz: Some(3), wait_for_fix: None }, "the rest landed");
    assert_eq!((kept.bridge.mac, kept.bridge.link), (Some(OTHER_BRIDGE), Some(Link::Usb)));
}

#[test]
fn settings_save_writes_only_what_changed_when_over_values() {
    let store = PhoneStore::holding(&full());
    let settings = store.settings();
    settings.save(&unmoved(&settings), None).unwrap();
    assert!(store.writes().is_empty(), "nothing moved, so no store is called");

    let edit = SettingsEdit {
        gps_rate: Some(3),
        excluded_ssids: Vec::new(),
        api_keys: ApiKeys { wigle_name: String::new(), wdgwars: "new".into(), ..full().api_keys },
        ..unmoved(&settings)
    };
    assert_eq!(settings.save(&edit, None).unwrap(), "the phone's settings");

    // The keys first, each its own item, and then the rest at once.
    let written: [&[&str]; 3] =
        [&["api-keys.wdgwars"], &["api-keys.wigle-name"], &["excluded-ssids", "gps.rate-hz"]];
    assert_eq!(store.writes(), written);
    assert_eq!(store.secret(Setting::WigleName), None, "an empty key is removed");
    assert_eq!(store.value(Setting::ExcludedSsids), Some(texts(&[])), "an empty list is a list");
}

#[test]
fn settings_save_fails_and_writes_again_when_a_store_fails() {
    let store = PhoneStore::empty();
    let settings = store.settings();
    let edit = SettingsEdit { gps_rate: Some(3), api_keys: full().api_keys, ..unmoved(&settings) };

    store.fail_secrets(true);
    assert!(matches!(settings.save(&edit, None), Err(SaveError::Store(_))));
    assert!(store.writes().is_empty(), "the keys go first, so nothing landed");
    store.fail_secrets(false);
    store.fail_values(true);
    assert!(matches!(settings.save(&edit, None), Err(SaveError::Store(_))));
    assert_eq!(settings.saved(), Config::default(), "a save is all or nothing");

    store.fail_values(false);
    settings.save(&edit, None).unwrap();
    assert_eq!(store.config().api_keys, full().api_keys);
    assert_eq!(store.config().gps.rate_hz, Some(3));
}

#[test]
fn settings_save_refuses_settings_that_break_a_rule_when_over_values() {
    let store = PhoneStore::empty();
    let refused = store.settings().save_excluded(&["x".repeat(33)]);
    assert!(matches!(refused, Err(SaveError::Invalid(_))), "{refused:?}");
    assert!(store.writes().is_empty());
}

#[test]
fn settings_save_ends_device_faults_when_device_is_remembered_again() {
    // An operator knows them as one thing, and one connection says it all again.
    let store = PhoneStore::holding(&full());
    for setting in [Setting::DeviceMac, Setting::DeviceSerial, Setting::DeviceLink] {
        store.set(setting, Number(0));
    }
    store.set(Setting::GpsRate, Number(0));
    let settings = store.settings();
    assert_eq!(settings.faults().len(), 4);

    settings.memory().remember_on(OTHER_BRIDGE, None);
    follow(&settings, &snapshot(None));

    assert_eq!(settings.faults(), [Fault::Reset(Setting::GpsRate)]);
}

#[test]
fn settings_start_new_excluded_writes_empty_list_when_stored_one_is_unreadable() {
    let store = unreadable();
    let settings = store.settings();

    settings.start_new_excluded().unwrap();

    assert!(!settings.excluded_unreadable());
    assert_eq!(settings.faults(), [Fault::Unreadable(Setting::WdgwarsKey)], "and nothing else");
    assert_eq!(store.writes(), [["excluded-ssids"]]);
    assert_eq!(store.value(Setting::ExcludedSsids), Some(texts(&[])));
    settings.save_excluded(&["Cafe".to_owned()]).unwrap();
    assert_eq!(store.value(Setting::ExcludedSsids), Some(texts(&["Cafe"])));
}

#[test]
fn settings_start_new_excluded_stays_unreadable_when_save_fails() {
    let store = unreadable();
    let settings = store.settings();
    store.fail_values(true);

    assert!(matches!(settings.start_new_excluded(), Err(SaveError::Store(_))));

    assert!(settings.excluded_unreadable());
    assert_eq!(store.value(Setting::ExcludedSsids), Some(texts(&["HomeNet", "Pixel 9"])));
}

/// A store that keeps every key it is asked for or handed.
#[derive(Debug, Default)]
struct Asked(Mutex<Vec<String>>);

impl ValueStore for Asked {
    fn get(&self, key: &str) -> io::Result<Option<StoredValue>> {
        self.0.lock().unwrap().push(key.to_owned());
        Ok(None)
    }

    fn save(&self, changes: Vec<SettingChange>) -> io::Result<()> {
        self.0.lock().unwrap().extend(changes.into_iter().map(|change| change.key));
        Ok(())
    }
}

#[test]
fn settings_over_values_never_touch_pager_settings_when_opened_or_saved() {
    // No phone has them.
    let asked = Arc::new(Asked::default());
    let settings = Settings::over_values(asked.clone(), PhoneStore::empty());
    let edit = SettingsEdit { pager_screen: Some(PagerScreen::AwakeDimmed), ..unmoved(&settings) };
    settings.save(&edit, None).unwrap();
    let asked = asked.0.lock().unwrap();
    assert_eq!(asked.len(), 8, "each plain setting once: {asked:?}");
    assert!(!asked.iter().any(|key| key.contains("pager")), "{asked:?}");
}

/// Stores that read the settings they keep from inside each call, as a phone's code may.
#[derive(Debug, Default)]
struct CallsBack {
    settings: OnceLock<Settings>,
    calls: Mutex<usize>,
}

impl CallsBack {
    fn read(&self) {
        // Nothing to read while the settings are still being opened.
        if let Some(settings) = self.settings.get() {
            let _ = (settings.saved(), settings.faults(), settings.place());
            let _ = settings.excluded_unreadable();
            *self.calls.lock().unwrap() += 1;
        }
    }
}

impl ValueStore for CallsBack {
    fn get(&self, _: &str) -> io::Result<Option<StoredValue>> {
        self.read();
        Ok(None)
    }

    fn save(&self, _: Vec<SettingChange>) -> io::Result<()> {
        self.read();
        Ok(())
    }
}

impl SecretStore for CallsBack {
    fn get(&self, _: &str) -> io::Result<Option<String>> {
        self.read();
        Ok(None)
    }

    fn save(&self, _: &str, _: Option<&str>) -> io::Result<()> {
        self.read();
        Ok(())
    }
}

#[test]
fn settings_save_lets_phone_stores_read_settings_when_they_call_back() {
    let store = Arc::new(CallsBack::default());
    let settings = Settings::over_values(store.clone(), store.clone());
    store.settings.set(settings.clone()).expect("set once");
    let edit = SettingsEdit { gps_rate: Some(3), api_keys: full().api_keys, ..unmoved(&settings) };
    // On a thread of its own, so a deadlock fails the test rather than hanging it.
    let (done, saved) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(settings.save(&edit, None).is_ok());
    });
    assert_eq!(saved.recv_timeout(std::time::Duration::from_secs(5)), Ok(true));
    assert_eq!(*store.calls.lock().unwrap(), 4, "three keys and one batch");
}

/// A dispatcher that wants no line, registered once and never dropped, so a thread with no
/// subscriber cannot have tracing cache a line as unwanted. `wartui-bridge`'s `log_capture` says
/// why.
static ANCHOR: OnceLock<Dispatch> = OnceLock::new();

/// Every line logged on this thread while it is the default subscriber, at any level: each field
/// with its value.
struct Lines(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for Lines {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        struct Fields(String);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push_str(&format!(" {}={value:?}", field.name()));
            }
        }
        let mut fields = Fields(event.metadata().level().to_string());
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

/// What `run` logs on this thread.
fn logged(run: impl FnOnce()) -> Vec<String> {
    ANCHOR.get_or_init(|| Dispatch::new(NoSubscriber::default()));
    let lines = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(Lines(Arc::clone(&lines)), run);
    std::mem::take(&mut *lines.lock().unwrap())
}

#[test]
fn settings_over_values_log_no_value_when_settings_are_faulty() {
    let store = PhoneStore::holding(&full());
    let long = "LongNet".repeat(5);
    store.set(Setting::ExcludedSsids, texts(&["HomeNet", "HomeNet", &long]));
    store.set(Setting::DeviceRemember, Flag(false));
    store.set(Setting::DeviceLink, text("LinkText"));
    store.set(Setting::GpsRate, Number(9977));
    store.refuse(Setting::WdgwarsKey);
    store.refuse(Setting::GpsWaitForFix);
    // The cleanup fails too, and says so.
    store.fail_values(true);
    let mut lines = logged(|| drop(store.settings()));
    store.set(Setting::ExcludedSsids, text("HomeNet"));
    lines.extend(logged(|| drop(store.settings())));
    store.refuse(Setting::ExcludedSsids);
    lines.extend(logged(|| drop(store.settings())));

    let lines = lines.join("\n");
    for setting in [
        Setting::ExcludedSsids,
        Setting::DeviceMac,
        Setting::DeviceLink,
        Setting::GpsRate,
        Setting::GpsWaitForFix,
        Setting::WdgwarsKey,
    ] {
        assert!(lines.contains(setting.key()), "{setting:?} is named: {lines}");
    }
    assert!(lines.contains("PermissionDenied"), "{lines}");
    for value in [
        "HomeNet",
        "LongNet",
        "LinkText",
        "9977",
        "abc123",
        "AIDexample",
        "exampletoken",
        "AAAAAAAAAA",
        "02:00:5E",
        "44:C1",
        "9D:24",
        "poisoned",
    ] {
        assert!(!lines.contains(value), "{value} is in {lines}");
    }
}

#[test]
fn stored_value_debug_names_kind_alone_when_printed() {
    let values = [Flag(true), Number(42), text("HomeNet"), texts(&["HomeNet"])];
    let printed = format!("{values:?}");
    assert_eq!(printed, "[Flag(..), Number(..), Text(..), Texts(..)]");
    let change = SettingChange { key: "excluded-ssids".to_owned(), value: Some(texts(&["Cafe"])) };
    assert!(!format!("{change:?}").contains("Cafe"));
}
