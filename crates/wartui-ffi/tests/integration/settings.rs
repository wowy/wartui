//! `Settings` over a phone's `SettingsStore` and `SecretStore`, held in memory here.

use std::sync::Arc;

use wartui_app::settings::{ApiKeys, Invalid, SsidRefusal};
use wartui_ffi::{
    Saved, Settings, SettingsEdit, SettingsError, SettingsStore, SteerError, StoreFailure,
    check_excluded_ssid, settings_limits,
};

use crate::common::{Memory, Secrets, host_rows};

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

#[test]
fn settings_keep_api_keys_in_the_secret_store_when_one_is_given() {
    let (store, secrets) = (Arc::new(Memory::default()), Arc::new(Secrets::default()));
    let settings = Settings::open(store.clone(), Some(secrets.clone())).expect("opens empty");
    // Obviously fake, and typed with the spaces a paste brings.
    let api_keys = ApiKeys { wdgwars: " AAAAAAAAAA ".to_owned(), ..ApiKeys::default() };
    let edit = SettingsEdit { api_keys, ..host_rows(true, true) };

    assert_eq!(settings.save(edit).expect("converted"), Saved::At { place: "memory".to_owned() });
    let secret = secrets.text().expect("the keys saved");
    assert!(secret.contains("\"AAAAAAAAAA\""), "{secret}");
    let text = store.text().expect("saved");
    assert!(!text.contains("AAAAAAAAAA"), "{text}");

    let reopened = Settings::open(store, Some(secrets)).expect("reopens");
    assert_eq!(reopened.saved().api_keys.wdgwars, "AAAAAAAAAA");
}

#[test]
fn settings_save_host_rows_when_no_capture_runs() {
    let store = Arc::new(Memory::default());
    let settings = Settings::open(store.clone(), None).expect("opens empty");
    let edit = SettingsEdit {
        gps_rate_hz: Some(2),
        excluded_ssids: vec!["HomeNet".to_owned()],
        ..host_rows(false, false)
    };

    assert_eq!(settings.save(edit).expect("converted"), Saved::At { place: "memory".to_owned() });
    let saved = settings.saved();
    assert!(!saved.remember_bridge);
    assert!(!saved.wait_for_fix);
    assert_eq!(saved.gps_rate_hz, Some(2));
    assert_eq!(saved.excluded_ssids, ["HomeNet"]);
    let reopened = Settings::open(store, None).expect("reopens");
    assert_eq!(reopened.saved(), saved);
}

#[test]
fn settings_save_keeps_pager_table_when_a_phone_saves() {
    let store = Memory::holding("[pager]\nscreen = \"awake-full\"\n");
    let settings = Settings::open(store.clone(), None).expect("the store opens");

    settings.save(host_rows(true, false)).expect("converted");

    let text = store.text().expect("saved");
    assert!(text.contains("wait-for-fix = false"), "the save landed: {text}");
    assert!(text.contains("[pager]\nscreen = \"awake-full\""), "{text}");
}

#[test]
fn settings_save_refuses_edit_when_rate_is_out_of_range() {
    let store = Arc::new(Memory::default());
    let settings = Settings::open(store.clone(), None).expect("opens empty");
    let hz = settings_limits().gps_rate_hz_max + 1;
    let edit = SettingsEdit { gps_rate_hz: Some(hz), ..host_rows(true, true) };

    let refused = settings.save(edit);
    assert!(matches!(refused, Err(SteerError::GpsRate { hz: got }) if got == hz), "{refused:?}");
    assert_eq!(store.text(), None, "nothing saved");
}

#[test]
fn settings_save_refuses_edit_when_an_ssid_is_too_long() {
    let store = Arc::new(Memory::default());
    let settings = Settings::open(store.clone(), None).expect("opens empty");
    let long = "x".repeat(usize::try_from(settings_limits().ssid_max_bytes).unwrap() + 1);
    let edit = SettingsEdit { excluded_ssids: vec![long.clone()], ..host_rows(true, true) };

    let refused = settings.save(edit);
    let Err(SteerError::ExcludedSsid { ssid, refusal }) = refused else { panic!("{refused:?}") };
    assert_eq!((ssid, refusal), (long, SsidRefusal::TooLong));
    assert_eq!(store.text(), None, "nothing saved");
}

#[test]
fn settings_save_nowhere_when_settings_are_unsaved() {
    let saved = Settings::unsaved().save(host_rows(true, false)).expect("converted");
    assert_eq!(saved, Saved::Nowhere);
}

#[test]
fn settings_check_refuses_ssid_when_listed_twice() {
    let listed = vec!["HomeNet".to_owned()];
    assert_eq!(
        check_excluded_ssid("HomeNet".to_owned(), listed.clone()),
        Some(SsidRefusal::Listed)
    );
    assert_eq!(check_excluded_ssid("CafeNet".to_owned(), listed), None);
    let long = "x".repeat(usize::try_from(settings_limits().ssid_max_bytes).unwrap() + 1);
    assert_eq!(check_excluded_ssid(long, Vec::new()), Some(SsidRefusal::TooLong));
}
