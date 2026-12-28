//! The settings' schema, their rules, and the one path that saves them, against a store held in
//! memory.

use std::error::Error;
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;
use wartui_app::session::Controls;
use wartui_app::settings::form::Form;
use wartui_app::settings::{
    ApiKeys, Bridge, Config, Gps, Link, Pager, PagerKeepRadius, PagerMapRefresh, PagerRows,
    PagerSavedStreets, PagerScreen, PagerWifiMode, SaveError, SecretStore, Settings, SettingsEdit,
    SettingsError, SettingsStore, Split, excluded_ssid_bytes, load, parse, serialize,
};
use wartui_app::view::View;
use wartui_bridge::remember::BridgeMemory;
use wartui_core::engine::{Command, Snapshot};
use wartui_proto::fan::FanDuty;
use wartui_proto::plan::{ChannelPool, PlanSettings};
use wartui_proto::sd::SdSpeed;

use crate::common::{BRIDGE, Fake, OTHER_BRIDGE, snapshot};

/// Settings kept in `store`, last loaded as `saved`, with the bridge `memory` holds.
fn kept(store: &Arc<Fake>, saved: Config, memory: &BridgeMemory) -> Settings {
    Settings::new(Some(store.clone() as Arc<dyn SettingsStore>), saved, memory.clone())
}

/// What a store holding `text` refuses, as anyhow's `{:#}` prints it: each error in the chain,
/// joined by `: `.
fn load_error(text: &str) -> String {
    let error = load(Fake::holding(text).as_ref()).unwrap_err();
    let mut chain = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        chain.push_str(&format!(": {next}"));
        source = next.source();
    }
    chain
}

/// Controls sending on `tx` and saving through `settings`.
fn controls(tx: &mpsc::Sender<Command>, settings: &Settings) -> Controls {
    Controls::new(tx.clone(), settings.clone(), Vec::new())
}

/// [`Controls::follow`] over `settings`, as a session's follow task calls it.
fn follow(settings: &Settings, snapshot: &Snapshot) {
    let (tx, _rx) = mpsc::channel(4);
    controls(&tx, settings).follow(snapshot);
}

/// The settings modal's rows, unmoved, over `saved` with remembering `on`.
fn unmoved(saved: &Config, on: bool) -> SettingsEdit {
    SettingsEdit {
        remember_bridge: on,
        wait_for_fix: saved.gps.waits_for_fix(),
        api_keys: saved.api_keys.clone(),
        excluded_ssids: saved.excluded_ssids.clone(),
        ..SettingsEdit::default()
    }
}

/// A `Config` holding every key the settings modal saves.
fn full() -> Config {
    Config {
        excluded_ssids: vec!["HomeNet".to_owned(), "Pixel 9".to_owned()],
        bridge: Bridge {
            remember: Some(true),
            mac: Some([0xAA, 0xBB, 0xCC, 1, 2, 3]),
            serial: Some("AAAAAAAAAA".to_owned()),
            bluetooth_address: Some("02:00:5E:10:44:C1".to_owned()),
            link: Some(Link::Bluetooth),
        },
        gps: Gps { rate_hz: Some(2), wait_for_fix: Some(false) },
        pager: Pager {
            screen: Some(PagerScreen::AwakeDimmed),
            territories: Some(false),
            streets: Some(false),
            map_refresh: Some(PagerMapRefresh::Two),
            keep_radius: Some(PagerKeepRadius::Large),
            saved_streets: Some(PagerSavedStreets::Mb200),
            wifi: Some(PagerWifiMode::PreferSixGhz),
            bluetooth: Some(true),
            device: Some(false),
        },
        api_keys: ApiKeys {
            wdgwars: "abc123def456".to_owned(),
            wigle_name: "AIDexamplename".to_owned(),
            wigle_token: "exampletoken789".to_owned(),
        },
    }
}

/// A `Config` with only the bridge's GPS rate set.
fn rate_only(rate: u8) -> Config {
    Config { gps: Gps { rate_hz: Some(rate), wait_for_fix: None }, ..Config::default() }
}

/// `config` written and read back.
fn round_trip(config: &Config) -> Config {
    parse(&serialize(config).expect("valid settings")).expect("text that parses")
}

#[test]
fn settings_load_returns_default_when_store_holds_nothing() {
    assert_eq!(load(Fake::empty().as_ref()).unwrap(), Config::default());
}

#[test]
fn settings_load_points_at_channels_command_when_text_has_pool_key() {
    // The device holds the pool, so the settings have no key for it.
    let chain = load_error("pool = \"us\"\n");
    assert!(chain.starts_with("parsing wartui.toml: "), "{chain}");
    assert!(chain.contains("set them with `wartui channels`"), "{chain}");
    assert!(chain.contains("line 1"), "the parse error still names the line: {chain}");
}

#[test]
fn settings_load_points_at_scan_command_when_text_has_bluetooth_table() {
    // The device picks the node that scans Bluetooth, so the table is as unknown as any other.
    let chain = load_error("[bluetooth]\nremember = true\n");
    assert!(chain.contains("wartui.toml"), "{chain}");
    assert!(chain.contains("`wartui run --scan wifi-bt`"), "{chain}");
    assert!(chain.contains("`wartui scan start --bluetooth`"), "{chain}");
    assert!(!chain.contains("row"), "the settings have no row for it: {chain}");
}

#[test]
fn settings_load_adds_no_device_hint_when_unknown_table_is_another() {
    let chain = load_error("[not-a-real-table]\nx = 1\n");
    assert!(!chain.contains("the device"), "{chain}");
}

#[test]
fn settings_load_names_store_when_settings_are_refused() {
    let error = load(Fake::holding("[gps]\nrate-hz = 9\n").as_ref()).unwrap_err();
    assert_eq!(error.to_string(), "in wartui.toml");
}

#[test]
fn settings_parse_accepts_empty_text() {
    assert!(parse("").unwrap().excluded_ssids.is_empty());
}

#[test]
fn settings_parse_rejects_unknown_key() {
    assert!(parse("[device]\nremember = true\ntypo = 1\n").is_err());
}

#[test]
fn settings_parse_rejects_unknown_table() {
    assert!(parse("[not-a-real-table]\nx = 1\n").is_err());
}

#[test]
fn settings_parse_reads_rate_when_gps_table_present() {
    assert_eq!(parse("[gps]\nrate-hz = 2\n").unwrap().gps.rate_hz, Some(2));
}

#[test]
fn settings_parse_reads_device_table_when_every_key_is_set() {
    let text = "[device]\nremember = true\nmac = \"02:00:5E:10:44:C0\"\nserial = \"AAAAAAAAAA\"\n\
                bluetooth-address = \"02:00:5E:10:44:C1\"\nlink = \"bluetooth\"\n";
    let device = parse(text).unwrap().bridge;
    assert_eq!(device.remember, Some(true));
    assert_eq!(device.mac, Some([0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0]));
    assert_eq!(device.serial.as_deref(), Some("AAAAAAAAAA"));
    assert_eq!(device.bluetooth_address.as_deref(), Some("02:00:5E:10:44:C1"));
    assert_eq!(device.link, Some(Link::Bluetooth));
}

#[test]
fn settings_load_points_at_bridge_table_when_text_has_one() {
    // Every table denies unknown fields, so `[bridge]` is refused like any other: the error names
    // its line and column and the tables the settings have, never the unknown name itself.
    let chain = load_error("excluded-ssids = []\n[bridge]\nremember = true\n");
    assert!(chain.starts_with("parsing wartui.toml: "), "{chain}");
    assert!(chain.contains("line 2, column "), "{chain}");
    assert!(chain.contains("unknown field"), "{chain}");
    assert!(chain.contains("`device`"), "{chain}");
}

#[test]
fn settings_load_points_at_rate_when_gps_table_has_device_rate() {
    // An unknown key's error names the keys the table has, so it shows the one to write.
    let chain = load_error("[gps]\nwait-for-fix = true\ndevice-rate-hz = 2\n");
    assert!(chain.starts_with("parsing wartui.toml: "), "{chain}");
    assert!(chain.contains("line 3, column 1"), "{chain}");
    assert!(chain.contains("unknown field"), "{chain}");
    assert!(chain.contains("expected `rate-hz` or `wait-for-fix`"), "{chain}");
    assert!(!chain.contains("device-rate-hz"), "{chain}");
}

#[test]
fn settings_load_rejects_rate_when_out_of_range() {
    for rate in [0, 6] {
        let chain = load_error(&format!("[gps]\nrate-hz = {rate}\n"));
        assert!(chain.contains("gps.rate-hz = "), "{chain}");
        assert!(chain.contains(" is outside 1 to 5 Hz"), "{chain}");
    }
}

#[test]
fn settings_parse_rejects_unknown_key_when_under_gps_table() {
    assert!(parse("[gps]\nrate = 2\n").is_err());
}

#[test]
fn settings_parse_reads_wait_for_fix_when_gps_table_present() {
    assert_eq!(parse("[gps]\nwait-for-fix = false\n").unwrap().gps.wait_for_fix, Some(false));
}

#[test]
fn settings_serialize_writes_wait_for_fix_that_reloads_when_set() {
    let skip =
        Config { gps: Gps { rate_hz: None, wait_for_fix: Some(false) }, ..Config::default() };
    let text = serialize(&skip).unwrap();
    assert!(text.contains("[gps]\nwait-for-fix = false"), "{text}");
    assert_eq!(parse(&text).unwrap().gps.wait_for_fix, Some(false));
}

#[test]
fn settings_parse_reads_pager_screen_when_key_names_a_value() {
    for (name, screen) in [
        ("normal", PagerScreen::Normal),
        ("awake-dimmed", PagerScreen::AwakeDimmed),
        ("awake-full", PagerScreen::AwakeFull),
    ] {
        let pager = parse(&format!("[pager]\nscreen = \"{name}\"\n")).unwrap().pager;
        assert_eq!(pager.screen, Some(screen));
        assert_eq!(pager.screen(), screen);
    }
    assert_eq!(parse("").unwrap().pager.screen(), PagerScreen::Normal, "absent");
}

#[test]
fn settings_parse_refuses_pager_table_when_key_or_value_is_unknown() {
    assert!(parse("[pager]\nscreen = \"awake\"\n").is_err());
    assert!(parse("[pager]\nbrightness = 5\n").is_err());
}

#[test]
fn settings_serialize_writes_pager_screen_that_reloads_when_set() {
    for screen in PagerScreen::ALL {
        let pager = Pager { screen: Some(screen), ..Pager::default() };
        let config = Config { pager, ..Config::default() };
        assert_eq!(round_trip(&config), config);
    }
    let text = serialize(&full()).unwrap();
    assert!(text.contains("[pager]\nscreen = \"awake-dimmed\""), "{text}");
    assert!(text.contains("[api-keys]"), "{text}");
}

#[test]
fn settings_serialize_omits_pager_table_when_screen_is_unset() {
    let text = serialize(&Config::default()).unwrap();
    assert!(!text.contains("[pager]"), "{text}");
    assert!(text.contains("[api-keys]"), "{text}");
}

#[test]
fn settings_round_trips_pager_wifi_when_set() {
    let spellings = ["off", "all-channels", "prefer-6ghz"];
    for (mode, spelling) in PagerWifiMode::ALL.into_iter().zip(spellings) {
        let pager = Pager { wifi: Some(mode), ..Pager::default() };
        let config = Config { pager, ..Config::default() };
        let text = serialize(&config).unwrap();
        assert!(text.contains(&format!("[pager]\nwifi = \"{spelling}\"")), "{text}");
        assert_eq!(parse(&text).unwrap(), config);
        assert_eq!(parse(&text).unwrap().pager.wifi(), mode);
    }
    assert_eq!(parse("").unwrap().pager.wifi(), PagerWifiMode::Off, "absent is off");
}

#[test]
fn settings_parse_refuses_pager_wifi_when_value_is_unknown() {
    for text in [
        "wifi = \"on\"",
        "wifi = true",
        "wifi = \"6ghz\"",
        "wifi = \"6ghz-only\"",
        "wifi-6ghz = true",
    ] {
        assert!(parse(&format!("[pager]\n{text}\n")).is_err(), "{text}");
    }
}

#[test]
fn settings_steps_pager_wifi_through_every_value_when_stepped_either_way() {
    let mut mode = PagerWifiMode::Off;
    let mut seen = Vec::new();
    for _ in 0..3 {
        mode = mode.step(true);
        seen.push(mode);
    }
    use PagerWifiMode::{AllChannels, Off, PreferSixGhz};
    assert_eq!(seen, [AllChannels, PreferSixGhz, Off]);
    assert_eq!(Off.step(false), PreferSixGhz, "back from the first wraps to the last");
}

#[test]
fn settings_writes_no_pager_table_when_only_wifi_absent() {
    let text = serialize(&Config::default()).unwrap();
    assert!(!text.contains("[pager]"), "{text}");
    assert!(!text.contains("wifi"), "{text}");
}

#[test]
fn settings_save_writes_pager_wifi_when_edit_moves_it() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let edit = |mode| SettingsEdit { pager_wifi: Some(mode), ..unmoved(&Config::default(), true) };

    for mode in [PagerWifiMode::AllChannels, PagerWifiMode::PreferSixGhz] {
        settings.save(&edit(mode), None).unwrap();
        assert_eq!(store.config().pager.wifi, Some(mode));
    }

    settings.save(&edit(PagerWifiMode::Off), None).unwrap();
    assert_eq!(store.config().pager.wifi, None, "off again, the key drops out");
}

#[test]
fn settings_save_keeps_pager_wifi_when_edit_carries_none() {
    let store = Fake::holding("[pager]\nwifi = \"all-channels\"\n");
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved.clone(), &BridgeMemory::default());

    // Another row moves, so the whole copy is rewritten.
    let edit = SettingsEdit { wait_for_fix: false, ..unmoved(&saved, true) };
    settings.save(&edit, None).unwrap();

    assert_eq!(store.config().pager.wifi, Some(PagerWifiMode::AllChannels));
}

#[test]
fn settings_round_trips_pager_bluetooth_when_set() {
    for on in [true, false] {
        let pager = Pager { bluetooth: Some(on), ..Pager::default() };
        let config = Config { pager, ..Config::default() };
        let text = serialize(&config).unwrap();
        assert!(text.contains(&format!("[pager]\nbluetooth = {on}\n")), "{text}");
        assert_eq!(parse(&text).unwrap(), config);
        assert_eq!(parse(&text).unwrap().pager.bluetooth(), on);
    }
    assert!(!parse("").unwrap().pager.bluetooth(), "absent is off");
}

#[test]
fn settings_parse_refuses_pager_bluetooth_when_value_is_no_switch() {
    for text in ["bluetooth = \"on\"", "bluetooth = 1", "blue-tooth = true"] {
        assert!(parse(&format!("[pager]\n{text}\n")).is_err(), "{text}");
    }
}

#[test]
fn settings_save_writes_pager_bluetooth_when_edit_moves_it() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let edit = |on| SettingsEdit { pager_bluetooth: Some(on), ..unmoved(&Config::default(), true) };

    settings.save(&edit(true), None).unwrap();
    assert_eq!(store.config().pager.bluetooth, Some(true));

    settings.save(&edit(false), None).unwrap();
    assert_eq!(store.config().pager.bluetooth, None, "off again, the key drops out");
}

#[test]
fn settings_save_keeps_pager_bluetooth_when_edit_carries_none() {
    let store = Fake::holding("[pager]\nbluetooth = true\n");
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved.clone(), &BridgeMemory::default());

    // Another row moves, so the whole copy is rewritten.
    let edit = SettingsEdit { wait_for_fix: false, ..unmoved(&saved, true) };
    settings.save(&edit, None).unwrap();

    assert_eq!(store.config().pager.bluetooth, Some(true));
}

#[test]
fn settings_save_keeps_pager_screen_when_edit_carries_none() {
    for screen in ["normal", "awake-dimmed", "awake-full"] {
        let store = Fake::holding(&format!("[pager]\nscreen = \"{screen}\"\n"));
        let saved = load(store.as_ref()).unwrap();
        let settings = kept(&store, saved.clone(), &BridgeMemory::default());

        // Another row moves, so the whole copy is rewritten.
        let edit = SettingsEdit { wait_for_fix: false, ..unmoved(&saved, true) };
        settings.save(&edit, None).unwrap();

        assert_eq!(store.config().pager, saved.pager, "{screen}");
        assert_eq!(store.config().gps.wait_for_fix, Some(false));
    }
}

#[test]
fn settings_save_writes_pager_screen_when_edit_moves_it() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let edit =
        |screen| SettingsEdit { pager_screen: Some(screen), ..unmoved(&Config::default(), true) };

    settings.save(&edit(PagerScreen::AwakeFull), None).unwrap();
    assert_eq!(store.config().pager.screen, Some(PagerScreen::AwakeFull));

    settings.save(&edit(PagerScreen::Normal), None).unwrap();
    assert_eq!(store.config().pager.screen, None, "back to the Pager's own, the key drops out");
}

#[test]
fn settings_save_keeps_pager_screen_spelling_when_value_is_unmoved() {
    let edit = |saved: &Config| SettingsEdit {
        pager_screen: Some(PagerScreen::Normal),
        ..unmoved(saved, true)
    };
    let store = Fake::holding("[pager]\nscreen = \"normal\"\n");
    let saved = load(store.as_ref()).unwrap();
    kept(&store, saved.clone(), &BridgeMemory::default()).save(&edit(&saved), None).unwrap();
    assert_eq!(store.config().pager.screen, Some(PagerScreen::Normal), "as written by hand");

    let store = Fake::empty();
    let saved = Config::default();
    kept(&store, saved.clone(), &BridgeMemory::default()).save(&edit(&saved), None).unwrap();
    assert_eq!(store.config().pager.screen, None, "absent stays absent");
}

#[test]
fn settings_save_writes_pager_screen_when_an_earlier_save_of_it_failed() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let edit = SettingsEdit {
        pager_screen: Some(PagerScreen::AwakeDimmed),
        ..unmoved(&Config::default(), true)
    };
    store.fail(true);
    assert!(settings.save(&edit, None).is_err());

    store.fail(false);
    settings.save(&edit, None).unwrap();
    assert_eq!(store.config().pager.screen, Some(PagerScreen::AwakeDimmed));
}

#[test]
fn settings_serialize_writes_pager_territories_that_reloads_when_off() {
    let config = Config {
        pager: Pager { territories: Some(false), ..Pager::default() },
        ..Config::default()
    };
    assert_eq!(round_trip(&config), config);
    assert!(!round_trip(&config).pager.territories());
    let text = serialize(&config).unwrap();
    assert!(text.contains("[pager]\nterritories = false"), "{text}");
}

#[test]
fn settings_parse_reads_pager_territories_on_when_absent() {
    assert!(parse("").unwrap().pager.territories());
    assert!(parse("[pager]\nterritories = true\n").unwrap().pager.territories());
    assert!(!parse("[pager]\nterritories = false\n").unwrap().pager.territories());
}

#[test]
fn settings_save_writes_pager_territories_when_edit_moves_it() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let edit =
        |on| SettingsEdit { pager_territories: Some(on), ..unmoved(&Config::default(), true) };

    settings.save(&edit(false), None).unwrap();
    assert_eq!(store.config().pager.territories, Some(false));
    let text = serialize(&store.config()).unwrap();
    assert!(text.contains("territories = false"), "{text}");

    settings.save(&edit(true), None).unwrap();
    assert_eq!(store.config().pager.territories, None, "back on, the key drops out");
}

#[test]
fn settings_save_keeps_pager_territories_when_edit_carries_none() {
    let store = Fake::holding("[pager]\nterritories = false\n");
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved.clone(), &BridgeMemory::default());

    // Another row moves, so the whole copy is rewritten.
    let edit = SettingsEdit { wait_for_fix: false, ..unmoved(&saved, true) };
    settings.save(&edit, None).unwrap();

    assert_eq!(store.config().pager.territories, Some(false));
}

#[test]
fn settings_serialize_writes_pager_streets_that_reloads_when_off() {
    let config =
        Config { pager: Pager { streets: Some(false), ..Pager::default() }, ..Config::default() };
    assert_eq!(round_trip(&config), config);
    assert!(!round_trip(&config).pager.streets());
    let text = serialize(&config).unwrap();
    assert!(text.contains("[pager]\nstreets = false"), "{text}");
}

#[test]
fn settings_parse_reads_pager_streets_on_when_absent() {
    assert!(parse("").unwrap().pager.streets());
    assert!(parse("[pager]\nstreets = true\n").unwrap().pager.streets());
    assert!(!parse("[pager]\nstreets = false\n").unwrap().pager.streets());
}

#[test]
fn settings_save_writes_pager_streets_when_edit_moves_it() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let edit = |on| SettingsEdit { pager_streets: Some(on), ..unmoved(&Config::default(), true) };

    settings.save(&edit(false), None).unwrap();
    assert_eq!(store.config().pager.streets, Some(false));
    let text = serialize(&store.config()).unwrap();
    assert!(text.contains("streets = false"), "{text}");

    settings.save(&edit(true), None).unwrap();
    assert_eq!(store.config().pager.streets, None, "back on, the key drops out");
}

#[test]
fn settings_save_keeps_pager_streets_when_edit_carries_none() {
    let store = Fake::holding("[pager]\nstreets = false\n");
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved.clone(), &BridgeMemory::default());

    // Another row moves, so the whole copy is rewritten.
    let edit = SettingsEdit { wait_for_fix: false, ..unmoved(&saved, true) };
    settings.save(&edit, None).unwrap();

    assert_eq!(store.config().pager.streets, Some(false));
}

/// The Pager's own rows at their defaults.
const fn defaults() -> PagerRows {
    PagerRows {
        screen: PagerScreen::Normal,
        territories: true,
        streets: true,
        map_refresh: PagerMapRefresh::Four,
        keep_radius: PagerKeepRadius::Small,
        saved_streets: PagerSavedStreets::Mb100,
        wifi: PagerWifiMode::Off,
        bluetooth: false,
    }
}

#[test]
fn settings_serialize_writes_pager_map_refresh_that_reloads_when_set() {
    for (rate, written) in [
        (PagerMapRefresh::One, "1hz"),
        (PagerMapRefresh::Two, "2hz"),
        (PagerMapRefresh::Four, "4hz"),
    ] {
        let pager = Pager { map_refresh: Some(rate), ..Pager::default() };
        let config = Config { pager, ..Config::default() };
        assert_eq!(round_trip(&config), config);
        assert_eq!(round_trip(&config).pager.map_refresh(), rate);
        let text = serialize(&config).unwrap();
        assert!(text.contains(&format!("[pager]\nmap-refresh = \"{written}\"")), "{text}");
    }
}

#[test]
fn settings_parse_reads_pager_map_refresh_four_a_second_when_absent() {
    assert_eq!(parse("").unwrap().pager.map_refresh(), PagerMapRefresh::Four);
    let slow = parse("[pager]\nmap-refresh = \"1hz\"\n").unwrap();
    assert_eq!(slow.pager.map_refresh(), PagerMapRefresh::One);
    assert!(parse("[pager]\nmap-refresh = \"5hz\"\n").is_err(), "not a rate it offers");
    assert!(parse("[pager]\nmap-refresh = 4\n").is_err(), "not its spelling");
}

#[test]
fn settings_save_writes_pager_map_refresh_when_edit_moves_it() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let edit =
        |rate| SettingsEdit { pager_map_refresh: Some(rate), ..unmoved(&Config::default(), true) };

    settings.save(&edit(PagerMapRefresh::Four), None).unwrap();
    assert_eq!(store.config().pager.map_refresh, None, "the default, unmoved: absent");

    settings.save(&edit(PagerMapRefresh::Two), None).unwrap();
    assert_eq!(store.config().pager.map_refresh, Some(PagerMapRefresh::Two));

    settings.save(&edit(PagerMapRefresh::Four), None).unwrap();
    assert_eq!(store.config().pager.map_refresh, None, "back to the default, the key drops out");
}

#[test]
fn settings_apply_writes_pager_map_refresh_when_edit_moves_it() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let (tx, _rx) = mpsc::channel(4);
    let edit = SettingsEdit {
        pager_map_refresh: Some(PagerMapRefresh::One),
        ..unmoved(&Config::default(), true)
    };

    let applied = controls(&tx, &settings).apply(&edit, &snapshot(Some(BRIDGE))).unwrap();

    assert!(applied.saved.is_ok(), "{:?}", applied.saved);
    assert_eq!(store.config().pager.map_refresh, Some(PagerMapRefresh::One));
}

#[test]
fn settings_save_keeps_pager_map_refresh_when_edit_holds_none() {
    // A save from the terminal or a phone, which have no row for it.
    let pager = Pager { map_refresh: Some(PagerMapRefresh::Two), ..Pager::default() };
    let held = Config { pager, ..Config::default() };
    let store = Fake::holding(&serialize(&held).unwrap());
    let settings = kept(&store, held.clone(), &held.bridge.memory());

    settings.save(&SettingsEdit { wait_for_fix: false, ..unmoved(&held, true) }, None).unwrap();

    assert_eq!(store.config().pager.map_refresh, Some(PagerMapRefresh::Two));
}

#[test]
fn settings_save_pager_writes_map_refresh_that_loads_when_moved() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    settings.save_pager(defaults()).unwrap();
    assert_eq!(store.config().pager.map_refresh, None, "unmoved: absent");

    for rate in [PagerMapRefresh::One, PagerMapRefresh::Two] {
        settings.save_pager(PagerRows { map_refresh: rate, ..defaults() }).unwrap();
        assert_eq!(load(store.as_ref()).unwrap().pager.map_refresh(), rate);
        assert_eq!(settings.saved().pager.map_refresh(), rate);
    }

    settings.save_pager(defaults()).unwrap();
    assert_eq!(store.config().pager.map_refresh, None, "back to the default, the key drops out");
}

#[test]
fn settings_map_refresh_steps_through_every_rate_when_wrapping() {
    let mut rate = PagerMapRefresh::One;
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push(rate);
        rate = rate.step(true);
    }
    assert_eq!(seen, PagerMapRefresh::ALL);
    assert_eq!(rate, PagerMapRefresh::One, "past the last, the first");
    assert_eq!(PagerMapRefresh::One.step(false), PagerMapRefresh::Four);
    let ms: Vec<u128> =
        PagerMapRefresh::ALL.iter().map(|rate| rate.interval().as_millis()).collect();
    assert_eq!(ms, [1_000, 500, 250]);
}

#[test]
fn settings_serialize_writes_pager_keep_radius_that_reloads_when_moved() {
    for radius in [PagerKeepRadius::Medium, PagerKeepRadius::Large] {
        let pager = Pager { keep_radius: Some(radius), ..Pager::default() };
        let config = Config { pager, ..Config::default() };
        assert_eq!(round_trip(&config), config);
        assert_eq!(round_trip(&config).pager.keep_radius(), radius);
    }
    let pager = Pager { keep_radius: Some(PagerKeepRadius::Large), ..Pager::default() };
    let text = serialize(&Config { pager, ..Config::default() }).unwrap();
    assert!(text.contains("[pager]\nkeep-radius = \"400km\""), "{text}");
}

#[test]
fn settings_parse_reads_pager_keep_radius_smallest_when_absent() {
    assert_eq!(parse("").unwrap().pager.keep_radius(), PagerKeepRadius::Small);
    let medium = parse("[pager]\nkeep-radius = \"160km\"\n").unwrap();
    assert_eq!(medium.pager.keep_radius(), PagerKeepRadius::Medium);
    assert!(parse("[pager]\nkeep-radius = \"50mi\"\n").is_err(), "not a radius it offers");
}

#[test]
fn settings_save_writes_pager_keep_radius_when_edit_moves_it() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let edit = |radius| SettingsEdit {
        pager_keep_radius: Some(radius),
        ..unmoved(&Config::default(), true)
    };

    settings.save(&edit(PagerKeepRadius::Large), None).unwrap();
    assert_eq!(store.config().pager.keep_radius, Some(PagerKeepRadius::Large));

    settings.save(&edit(PagerKeepRadius::Small), None).unwrap();
    assert_eq!(store.config().pager.keep_radius, None, "back to the smallest, the key drops out");
}

#[test]
fn settings_save_pager_writes_keep_radius_that_loads_when_moved() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let rows = PagerRows { keep_radius: PagerKeepRadius::Medium, ..defaults() };

    settings.save_pager(rows).unwrap();

    let loaded = load(store.as_ref()).unwrap();
    assert_eq!(loaded.pager.keep_radius(), PagerKeepRadius::Medium);
    assert_eq!(settings.saved().pager.keep_radius(), PagerKeepRadius::Medium);
}

#[test]
fn settings_keep_radius_steps_through_every_radius_when_wrapping() {
    let mut radius = PagerKeepRadius::Small;
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push(radius);
        radius = radius.step(true);
    }
    assert_eq!(seen, PagerKeepRadius::ALL);
    assert_eq!(radius, PagerKeepRadius::Small, "past the last, the first");
    assert_eq!(PagerKeepRadius::Small.step(false), PagerKeepRadius::Large);
    let km: Vec<u32> = PagerKeepRadius::ALL.iter().map(|radius| radius.km()).collect();
    assert_eq!(km, [80, 160, 400]);
}

#[test]
fn settings_serialize_writes_pager_saved_streets_that_reloads_when_set() {
    for (size, written) in [
        (PagerSavedStreets::Mb50, "50MB"),
        (PagerSavedStreets::Mb100, "100MB"),
        (PagerSavedStreets::Mb200, "200MB"),
    ] {
        let pager = Pager { saved_streets: Some(size), ..Pager::default() };
        let config = Config { pager, ..Config::default() };
        assert_eq!(round_trip(&config), config);
        assert_eq!(round_trip(&config).pager.saved_streets(), size);
        let text = serialize(&config).unwrap();
        assert!(text.contains(&format!("[pager]\nsaved-streets = \"{written}\"")), "{text}");
    }
}

#[test]
fn settings_parse_reads_pager_saved_streets_100_mb_when_absent() {
    assert_eq!(parse("").unwrap().pager.saved_streets(), PagerSavedStreets::Mb100);
    let small = parse("[pager]\nsaved-streets = \"50MB\"\n").unwrap();
    assert_eq!(small.pager.saved_streets(), PagerSavedStreets::Mb50);
    assert!(parse("[pager]\nsaved-streets = \"500MB\"\n").is_err(), "not a size it offers");
    assert!(parse("[pager]\nsaved-streets = \"50 MB\"\n").is_err(), "not its spelling");
}

#[test]
fn settings_save_writes_pager_saved_streets_when_edit_moves_it() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let edit = |size| SettingsEdit {
        pager_saved_streets: Some(size),
        ..unmoved(&Config::default(), true)
    };

    settings.save(&edit(PagerSavedStreets::Mb100), None).unwrap();
    assert_eq!(store.config().pager.saved_streets, None, "the default, unmoved: absent");

    settings.save(&edit(PagerSavedStreets::Mb50), None).unwrap();
    assert_eq!(store.config().pager.saved_streets, Some(PagerSavedStreets::Mb50));

    settings.save(&edit(PagerSavedStreets::Mb100), None).unwrap();
    assert_eq!(store.config().pager.saved_streets, None, "back to 100 MB, the key drops out");
}

#[test]
fn settings_save_pager_writes_saved_streets_that_loads_when_moved() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    settings.save_pager(defaults()).unwrap();
    assert_eq!(store.config().pager.saved_streets, None, "unmoved: absent");

    let rows = PagerRows { saved_streets: PagerSavedStreets::Mb200, ..defaults() };
    settings.save_pager(rows).unwrap();

    let loaded = load(store.as_ref()).unwrap();
    assert_eq!(loaded.pager.saved_streets(), PagerSavedStreets::Mb200);
    assert_eq!(settings.saved().pager.saved_streets(), PagerSavedStreets::Mb200);
}

#[test]
fn settings_saved_streets_steps_through_every_size_when_wrapping() {
    let mut size = PagerSavedStreets::Mb50;
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.push(size);
        size = size.step(true);
    }
    assert_eq!(seen, PagerSavedStreets::ALL);
    assert_eq!(size, PagerSavedStreets::Mb50, "past the last, the first");
    assert_eq!(PagerSavedStreets::Mb50.step(false), PagerSavedStreets::Mb200);
    let bytes: Vec<u64> = PagerSavedStreets::ALL.iter().map(|size| size.bytes()).collect();
    assert_eq!(bytes, [50_000_000, 100_000_000, 200_000_000], "decimal megabytes");
}

#[test]
fn settings_serialize_omits_gps_table_when_rate_is_unset() {
    let text = serialize(&Config::default()).unwrap();
    assert!(!text.contains("[gps]"), "{text}");
}

#[test]
fn settings_serialize_writes_gps_table_that_reloads_when_rate_is_set() {
    assert_eq!(round_trip(&full()).gps.rate_hz, Some(2));
}

#[test]
fn settings_serialize_writes_every_key_that_reloads_when_all_are_set() {
    let saved = round_trip(&full());
    assert_eq!(saved.gps.rate_hz, Some(2));
    assert_eq!(saved.excluded_ssids, ["HomeNet", "Pixel 9"]);
    assert_eq!(saved.api_keys.wdgwars, "abc123def456");
    assert_eq!(saved.api_keys.wigle_name, "AIDexamplename");
    assert_eq!(saved.api_keys.wigle_token, "exampletoken789");
    assert_eq!(saved.bridge.link, Some(Link::Bluetooth));
    assert_eq!(saved.bridge.bluetooth_address.as_deref(), Some("02:00:5E:10:44:C1"));
}

#[test]
fn settings_parse_reads_link_when_device_table_names_one() {
    assert_eq!(
        parse("[device]\nlink = \"bluetooth\"\n").unwrap().bridge.link,
        Some(Link::Bluetooth)
    );
    assert_eq!(parse("[device]\nlink = \"usb\"\n").unwrap().bridge.link, Some(Link::Usb));
}

#[test]
fn settings_parse_rejects_link_when_it_names_no_link() {
    assert!(parse("[device]\nlink = \"wifi\"\n").is_err());
}

#[test]
fn settings_load_rejects_bluetooth_address_when_remember_is_off() {
    let chain =
        load_error("[device]\nremember = false\nbluetooth-address = \"02:00:5E:10:44:C1\"\n");
    assert!(chain.contains("bluetooth-address"), "{chain}");
}

#[test]
fn settings_serialize_writes_excluded_ssids_that_reload() {
    let text = serialize(&full()).unwrap();
    assert_eq!(parse(&text).unwrap().excluded_ssids, ["HomeNet", "Pixel 9"]);
    assert!(text.contains("excluded-ssids = [\"HomeNet\", \"Pixel 9\"]"), "{text}");
}

#[test]
fn settings_excluded_ssid_bytes_yields_each_entry_as_bytes_when_list_is_set() {
    let config = full();
    let bytes: Vec<Vec<u8>> = excluded_ssid_bytes(&config.excluded_ssids).collect();
    assert_eq!(bytes, [b"HomeNet".to_vec(), b"Pixel 9".to_vec()]);
}

#[test]
fn settings_serialize_omits_excluded_ssids_when_list_is_empty() {
    let text = serialize(&rate_only(3)).unwrap();
    assert!(!text.contains("excluded-ssids"), "{text}");
}

#[test]
fn settings_load_rejects_excluded_ssid_when_entry_is_empty() {
    let chain = load_error("excluded-ssids = [\"HomeNet\", \"\"]\n");
    assert!(chain.contains("excluded-ssids: an entry is empty"), "{chain}");
}

#[test]
fn settings_load_rejects_excluded_ssid_when_entry_is_over_32_bytes() {
    let chain = load_error(&format!("excluded-ssids = [\"{}\"]\n", "x".repeat(33)));
    assert!(chain.contains("longer than 32 bytes"), "{chain}");
}

#[test]
fn settings_load_rejects_excluded_ssid_when_entry_is_listed_twice() {
    let chain = load_error("excluded-ssids = [\"HomeNet\", \"Pixel 9\", \"HomeNet\"]\n");
    assert!(chain.contains("\"HomeNet\" is listed twice"), "{chain}");
}

#[test]
fn settings_serialize_omits_device_table_when_remember_is_unset() {
    let text = serialize(&rate_only(3)).unwrap();
    assert!(!text.contains("[device]"), "{text}");
}

#[test]
fn settings_serialize_writes_device_table_that_reloads_when_remember_is_off() {
    let config = Config {
        bridge: Bridge { remember: Some(false), ..Bridge::default() },
        ..Config::default()
    };
    let text = serialize(&config).unwrap();
    assert!(text.contains("[device]\nremember = false"), "{text}");
    assert_eq!(parse(&text).unwrap().bridge.remember, Some(false));
}

#[test]
fn settings_parse_rejects_unknown_key_when_under_device_table() {
    assert!(parse("[device]\nremember = true\nport = \"/dev/ttyACM0\"\n").is_err());
}

#[test]
fn settings_parse_reads_device_table_when_mac_is_set() {
    let config = parse("[device]\nmac = \"aa:BB:cc:01:02:03\"\n").unwrap();
    assert_eq!(config.bridge.remember, None);
    assert_eq!(config.bridge.mac, Some([0xAA, 0xBB, 0xCC, 1, 2, 3]));
}

#[test]
fn settings_serialize_writes_device_table_that_reloads_when_mac_is_set() {
    let text = serialize(&full()).unwrap();
    let saved = parse(&text).unwrap();
    assert_eq!(saved.bridge.remember, Some(true));
    assert_eq!(saved.bridge.mac, Some([0xAA, 0xBB, 0xCC, 1, 2, 3]));
    assert!(
        text.contains("[device]\nremember = true\nmac = \"AA:BB:CC:01:02:03\""),
        "as `wartui ports` prints it: {text}"
    );
    assert_eq!(saved.bridge.serial.as_deref(), Some("AAAAAAAAAA"));
}

#[test]
fn settings_load_rejects_bridge_mac_when_malformed() {
    let chain = load_error("[device]\nmac = \"AA:BB:CC\"\n");
    assert!(chain.contains("device.mac"), "{chain}");
}

#[test]
fn settings_refuses_bridge_mac_when_remember_is_off() {
    let chain = load_error("[device]\nremember = false\nmac = \"AA:BB:CC:01:02:03\"\n");
    assert!(chain.contains("device.mac"), "{chain}");
    let forgetting = Config {
        bridge: Bridge { remember: Some(false), mac: Some(BRIDGE), ..Bridge::default() },
        ..Config::default()
    };
    assert!(serialize(&forgetting).is_err(), "a save is refused the same way");
}

#[test]
fn settings_bridge_memory_holds_saved_bridge_when_remember_is_unset() {
    let saved = Bridge {
        mac: Some(BRIDGE),
        serial: Some("AAAAAAAAAA".to_owned()),
        bluetooth_address: Some("02:00:5E:10:9D:25".to_owned()),
        ..Bridge::default()
    };
    let memory = saved.memory();
    assert!(memory.is_enabled());
    assert_eq!(memory.recall(), Some(BRIDGE));
    assert_eq!(memory.recall_serial().as_deref(), Some("AAAAAAAAAA"));
    assert_eq!(memory.recall_bluetooth().as_deref(), Some("02:00:5E:10:9D:25"));
}

#[test]
fn settings_bridge_memory_remembers_nothing_when_remember_is_off() {
    let memory = Bridge { remember: Some(false), ..Bridge::default() }.memory();
    assert!(!memory.is_enabled());
    memory.remember_on(BRIDGE, None);
    assert_eq!(memory.recall(), None, "nothing is remembered while off");
}

#[test]
fn settings_load_rejects_bridge_serial_when_remember_is_off() {
    let chain = load_error("[device]\nremember = false\nserial = \"AAAAAAAAAA\"\n");
    assert!(chain.contains("device.serial"), "{chain}");
}

#[test]
fn settings_serialize_writes_empty_api_keys_when_config_is_default() {
    let text = serialize(&Config::default()).unwrap();
    assert_eq!(text, "[api-keys]\nwdgwars = \"\"\nwigle-name = \"\"\nwigle-token = \"\"\n");
}

#[test]
fn settings_parse_reads_api_keys_table() {
    assert_eq!(parse("[api-keys]\nwdgwars = \"abc\"\n").unwrap().api_keys.wdgwars, "abc");
}

#[test]
fn settings_parse_reads_wigle_keys_when_api_keys_table_holds_them() {
    let text = "[api-keys]\nwigle-name = \"AIDexamplename\"\nwigle-token = \"tok\"\n";
    let keys = parse(text).unwrap().api_keys;
    assert_eq!(keys.wigle_name, "AIDexamplename");
    assert_eq!(keys.wigle_token, "tok");
    assert_eq!(keys.wdgwars, "", "an absent key reads as not set");
}

#[test]
fn settings_parse_returns_empty_api_key_when_table_absent() {
    assert_eq!(parse("[gps]\nrate-hz = 2\n").unwrap().api_keys.wdgwars, "");
}

#[test]
fn settings_parse_rejects_unknown_key_when_under_api_keys_table() {
    assert!(parse("[api-keys]\nbeacondb = \"abc\"\n").is_err());
}

/// `error` and every source under it, joined by `: `.
fn chain_of(error: &dyn Error) -> String {
    let mut chain = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        chain.push_str(&format!(": {next}"));
        source = next.source();
    }
    chain
}

#[test]
fn api_keys_debug_prints_no_key_when_keys_set() {
    // A `?` field on any type holding the keys would put them in a log.
    let keys = full().api_keys;
    let secrets = [&keys.wdgwars, &keys.wigle_name, &keys.wigle_token];
    let settings = kept(&Fake::empty(), full(), &BridgeMemory::default());
    let form = Form::open(&View::of(&snapshot(None), Link::Usb), &settings);
    let edit = SettingsEdit { api_keys: keys.clone(), ..SettingsEdit::default() };
    let printed = [
        format!("{keys:?}"),
        format!("{:?}", full()),
        format!("{edit:?}"),
        format!("{form:?}"),
        format!("{settings:?}"),
    ];
    for text in printed {
        assert!(text.contains("wdgwars: set"), "{text}");
        for secret in secrets {
            assert!(!text.contains(secret.as_str()), "{text}");
        }
    }
}

/// What [`parse`] says of `text`, which it refuses, with every source under it.
fn parse_error(text: &str) -> String {
    chain_of(&parse(text).unwrap_err())
}

#[test]
fn settings_parse_quotes_no_value_when_api_key_unquoted() {
    let chain = parse_error("[api-keys]\nwdgwars = abc123\n");
    assert!(!chain.contains("abc123"), "{chain}");
    assert!(chain.contains("line 2, column "), "{chain}");
}

#[test]
fn settings_parse_quotes_no_value_when_api_key_name_misspelled() {
    let chain = parse_error("[api-keys]\nwigle = \"abc123\"\n");
    assert!(!chain.contains("abc123"), "{chain}");
    assert!(chain.contains("line 2, column "), "{chain}");
}

#[test]
fn settings_parse_quotes_no_value_when_api_key_is_a_number() {
    // serde's own refusal of a number quotes it, and a key can be all digits.
    let chain = parse_error("[api-keys]\nwdgwars = 123456\n");
    assert!(!chain.contains("123456"), "{chain}");
    assert!(chain.contains("line 2, column "), "{chain}");
}

#[test]
fn settings_parse_names_no_field_when_api_keys_field_unknown() {
    // A key pasted in the name's place would reach a log in serde's refusal.
    let chain = parse_error("[api-keys]\nAIDc0ffee1234 = \"abc123\"\n");
    assert!(!chain.contains("AIDc0ffee1234"), "{chain}");
    assert!(chain.contains("unknown field"), "{chain}");
    assert!(chain.contains("line 2, column "), "{chain}");
}

#[test]
fn settings_parse_names_no_field_when_top_level_field_unknown() {
    let chain = parse_error("AIDc0ffee1234 = \"abc123\"\n[api-keys]\n");
    assert!(!chain.contains("AIDc0ffee1234"), "{chain}");
    assert!(chain.contains("unknown field"), "{chain}");
    assert!(chain.contains("line 1, column "), "{chain}");
}

#[test]
fn settings_parse_quotes_no_value_when_api_keys_not_a_table() {
    // serde's own refusal of a string as the table quotes it.
    let chain = parse_error("api-keys = \"abc123\"\n");
    assert!(!chain.contains("abc123"), "{chain}");
    assert!(chain.contains("line 1, column "), "{chain}");
}

#[test]
fn settings_serialize_writes_api_key_that_reloads_when_set() {
    assert_eq!(round_trip(&full()).api_keys.wdgwars, "abc123def456");
}

#[test]
fn settings_serialize_writes_wigle_keys_that_reload_when_set() {
    let config = Config {
        api_keys: ApiKeys {
            wigle_name: "AIDexamplename".to_owned(),
            wigle_token: "exampletoken789".to_owned(),
            ..ApiKeys::default()
        },
        ..Config::default()
    };
    let keys = round_trip(&config).api_keys;
    assert_eq!(keys.wigle_name, "AIDexamplename");
    assert_eq!(keys.wigle_token, "exampletoken789");
    assert_eq!(keys.wdgwars, "");
}

#[test]
fn settings_save_reports_nowhere_when_there_is_no_store() {
    let settings = Settings::new(None, Config::default(), BridgeMemory::default());
    assert!(settings.place().is_none());

    assert!(matches!(settings.save_wait_for_fix(false), Err(SaveError::Nowhere)));
    let (tx, mut rx) = mpsc::channel(4);
    let applied = controls(&tx, &settings)
        .apply(&unmoved(&Config::default(), true), &snapshot(None))
        .unwrap();
    assert!(matches!(applied.saved, Err(SaveError::Nowhere)), "{applied:?}");
    let excluded = controls(&tx, &settings).apply_excluded(&[]);
    assert!(matches!(excluded, Ok(Err(SaveError::Nowhere))));
    let saved = settings.save(&unmoved(&Config::default(), true), None);
    assert!(matches!(saved, Err(SaveError::Nowhere)));
    assert!(matches!(rx.try_recv(), Ok(Command::SetExcludedSsids { .. })), "applied anyway");
    assert_eq!(settings.saved(), Config::default(), "nothing saved, nothing changed");
}

/// A store that reads the settings it saves for from inside its `save`, as a phone's code may.
#[derive(Debug, Default)]
struct CallsBack {
    settings: std::sync::OnceLock<Settings>,
    /// What each `save` read back: the saved copy's wait for a fix, and the place.
    read: std::sync::Mutex<Vec<(bool, Option<String>)>>,
}

impl SettingsStore for CallsBack {
    fn load(&self) -> std::io::Result<Option<String>> {
        Ok(None)
    }

    fn save(&self, _text: &str, _secret: bool) -> std::io::Result<()> {
        let settings = self.settings.get().expect("given before the save");
        let read = (settings.saved().gps.waits_for_fix(), settings.place());
        self.read.lock().unwrap().push(read);
        Ok(())
    }

    fn place(&self) -> String {
        "calls back".to_owned()
    }
}

#[test]
fn settings_save_lets_the_store_read_settings_when_it_calls_back() {
    let store = Arc::new(CallsBack::default());
    let settings = Settings::new(
        Some(store.clone() as Arc<dyn SettingsStore>),
        Config::default(),
        BridgeMemory::default(),
    );
    store.settings.set(settings.clone()).expect("set once");
    // On a thread of its own, so a deadlock fails the test rather than hanging it.
    let (done, saved) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(settings.save_wait_for_fix(false).map_err(|error| error.to_string()));
    });
    let saved = saved.recv_timeout(std::time::Duration::from_secs(5)).expect("the save completes");
    assert_eq!(saved.as_deref(), Ok("calls back"));
    // Read before the save landed, so the copy is the one before it.
    let read = store.read.lock().unwrap().clone();
    assert_eq!(read, [(true, Some("calls back".to_owned()))]);
}

#[test]
fn settings_save_keeps_link_as_store_had_it_when_bridge_has_not_announced_itself() {
    let store = Fake::holding("[device]\nlink = \"usb\"\n");
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved, &BridgeMemory::default()).over(Link::Bluetooth);

    settings.save_wait_for_fix(false).unwrap();
    assert_eq!(store.config().bridge.link, Some(Link::Usb));

    let store = Fake::holding("");
    let settings = kept(&store, Config::default(), &BridgeMemory::default()).over(Link::Bluetooth);
    settings.save_wait_for_fix(true).unwrap();
    assert_eq!(store.config().bridge.link, None, "an absent key stays absent");
}

#[test]
fn settings_save_pager_link_changes_nothing_else_when_store_holds_other_settings() {
    let store = Fake::holding(
        "excluded-ssids = [\"home\"]\n\n[device]\nremember = false\n\n[gps]\nwait-for-fix = false\n",
    );
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved.clone(), &saved.bridge.memory());

    settings.save_pager_link(Some(Link::Bluetooth)).unwrap();

    let mut expected = saved;
    expected.bridge.link = Some(Link::Bluetooth);
    assert_eq!(store.config(), expected);
    assert_eq!(settings.saved(), expected, "the saved copy follows");
}

#[test]
fn settings_save_pager_link_leaves_the_key_out_when_usb_is_picked_over_an_absent_one() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    settings.save_pager_link(Some(Link::Usb)).unwrap();
    assert_eq!(store.config().bridge.link, None, "absent means USB");

    settings.save_pager_link(Some(Link::Bluetooth)).unwrap();
    settings.save_pager_link(Some(Link::Usb)).unwrap();
    assert_eq!(store.config().bridge.link, Some(Link::Usb), "a written key is rewritten");
}

#[test]
fn settings_round_trips_pager_device_when_set() {
    for on in [false, true] {
        let pager = Pager { device: Some(on), ..Pager::default() };
        let config = Config { pager, ..Config::default() };
        assert_eq!(round_trip(&config), config);
        assert_eq!(round_trip(&config).pager.device(), on);
        let text = serialize(&config).unwrap();
        assert!(text.contains(&format!("[pager]\ndevice = {on}\n")), "{text}");
    }
    assert!(parse("").unwrap().pager.device(), "absent is a device");
    assert!(parse("[pager]\ndevice = \"none\"\n").is_err());
}

#[test]
fn settings_save_pager_link_leaves_the_device_link_when_none_is_picked() {
    let store =
        Fake::holding("[device]\nlink = \"bluetooth\"\n\n[pager]\nwifi = \"all-channels\"\n");
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved.clone(), &BridgeMemory::default());

    settings.save_pager_link(None).unwrap();

    let mut expected = saved;
    expected.pager.device = Some(false);
    assert_eq!(store.config(), expected, "`wartui run` reads the same link");
    assert_eq!(settings.saved(), expected, "the saved copy follows");
}

#[test]
fn settings_save_pager_link_clears_no_device_in_one_write_when_a_link_is_picked() {
    for (link, written) in [(Link::Usb, None), (Link::Bluetooth, Some(Link::Bluetooth))] {
        let store = Fake::holding("[pager]\ndevice = false\n");
        let saved = load(store.as_ref()).unwrap();
        let settings = kept(&store, saved, &BridgeMemory::default());

        settings.save_pager_link(Some(link)).unwrap();

        assert_eq!(store.saves(), 1, "never half of a pick");
        assert_eq!(store.config().bridge.link, written);
        assert_eq!(store.config().pager, Pager::default(), "the key drops out");
    }
}

#[test]
fn settings_save_pager_link_keeps_hand_written_device_when_a_link_is_picked() {
    let store = Fake::holding("[pager]\ndevice = true\n");
    let saved = load(store.as_ref()).unwrap();
    kept(&store, saved, &BridgeMemory::default()).save_pager_link(Some(Link::Usb)).unwrap();
    assert_eq!(store.config().pager.device, Some(true), "as written by hand");
}

#[test]
fn settings_save_keeps_pager_device_when_a_front_end_saves() {
    let store = Fake::holding("[pager]\ndevice = false\n");
    let saved = load(store.as_ref()).unwrap();
    // As `wartui run` reads the file, and saves its settings and the link it connects over.
    let settings = kept(&store, saved.clone(), &BridgeMemory::default()).over(Link::Bluetooth);

    settings.save(&SettingsEdit { wait_for_fix: false, ..unmoved(&saved, true) }, None).unwrap();
    assert_eq!(store.config().pager.device, Some(false));
    settings.save_pager(defaults()).unwrap();
    assert_eq!(store.config().pager.device, Some(false), "Home's Settings has no row for it");
    follow(&settings, &snapshot(Some(BRIDGE)));
    assert_eq!(store.config().bridge.link, Some(Link::Bluetooth));
    assert_eq!(store.config().pager.device, Some(false));
}

#[test]
fn settings_saves_only_pager_table_when_save_pager_is_called() {
    let held = Config {
        excluded_ssids: vec!["HomeNet".to_owned()],
        bridge: Bridge { remember: Some(false), ..Bridge::default() },
        gps: Gps { rate_hz: Some(2), wait_for_fix: Some(false) },
        api_keys: ApiKeys { wdgwars: "abc123def456".to_owned(), ..ApiKeys::default() },
        ..Config::default()
    };
    let store = Fake::holding(&serialize(&held).unwrap());
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved.clone(), &saved.bridge.memory());

    // Territories off, streets on: each lands in its own key.
    settings
        .save_pager(PagerRows {
            screen: PagerScreen::AwakeDimmed,
            territories: false,
            streets: true,
            map_refresh: PagerMapRefresh::One,
            keep_radius: PagerKeepRadius::Medium,
            saved_streets: PagerSavedStreets::Mb50,
            wifi: PagerWifiMode::PreferSixGhz,
            bluetooth: true,
        })
        .unwrap();

    let mut expected = saved;
    expected.pager = Pager {
        screen: Some(PagerScreen::AwakeDimmed),
        territories: Some(false),
        streets: None,
        map_refresh: Some(PagerMapRefresh::One),
        keep_radius: Some(PagerKeepRadius::Medium),
        saved_streets: Some(PagerSavedStreets::Mb50),
        wifi: Some(PagerWifiMode::PreferSixGhz),
        bluetooth: Some(true),
        device: None,
    };
    assert_eq!(store.config(), expected, "every other key, the API key included, as written");
    assert_eq!(settings.saved(), expected, "the saved copy follows");
}

#[test]
fn settings_keeps_hand_written_pager_spelling_when_save_pager_moves_nothing() {
    let hand = "[pager]\nscreen = \"normal\"\nterritories = true\nstreets = true\n\
                map-refresh = \"4hz\"\nkeep-radius = \"80km\"\nsaved-streets = \"100MB\"\nwifi = \"off\"\n\
                bluetooth = false\ndevice = true\n";
    let store = Fake::holding(hand);
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved, &BridgeMemory::default());

    settings.save_pager(defaults()).unwrap();
    let hand = Pager {
        screen: Some(PagerScreen::Normal),
        territories: Some(true),
        streets: Some(true),
        map_refresh: Some(PagerMapRefresh::Four),
        keep_radius: Some(PagerKeepRadius::Small),
        saved_streets: Some(PagerSavedStreets::Mb100),
        wifi: Some(PagerWifiMode::Off),
        bluetooth: Some(false),
        device: Some(true),
    };
    assert_eq!(store.config().pager, hand, "as written by hand");

    // A moved key is rewritten; the unmoved ones keep their spelling.
    let rows = PagerRows { streets: false, wifi: PagerWifiMode::AllChannels, ..defaults() };
    settings.save_pager(rows).unwrap();
    let moved = Pager { streets: Some(false), wifi: Some(PagerWifiMode::AllChannels), ..hand };
    assert_eq!(store.config().pager, moved);

    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    settings.save_pager(defaults()).unwrap();
    assert_eq!(store.config().pager, Pager::default(), "absent stays absent");
}

#[test]
fn settings_saves_nothing_when_save_pager_has_no_store() {
    let settings = Settings::new(None, Config::default(), BridgeMemory::default());
    let saved = settings.save_pager(PagerRows {
        screen: PagerScreen::AwakeFull,
        territories: false,
        streets: false,
        map_refresh: PagerMapRefresh::Two,
        keep_radius: PagerKeepRadius::Large,
        saved_streets: PagerSavedStreets::Mb200,
        wifi: PagerWifiMode::PreferSixGhz,
        bluetooth: true,
    });
    assert!(matches!(saved, Err(SaveError::Nowhere)), "{saved:?}");
    assert_eq!(settings.saved(), Config::default(), "nothing saved, nothing changed");
}

#[test]
fn settings_follow_writes_no_link_when_the_run_is_over_the_one_saved() {
    let store = Fake::empty();
    kept(&store, Config::default(), &BridgeMemory::default())
        .save_pager_link(Some(Link::Bluetooth))
        .unwrap();
    assert_eq!(store.saves(), 1);

    // The capture that follows reads the store again.
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved, &BridgeMemory::default()).over(Link::Bluetooth);
    follow(&settings, &snapshot(Some(BRIDGE)));
    assert_eq!(store.saves(), 1, "the link is saved already");
    assert_eq!(store.config().bridge.link, Some(Link::Bluetooth));
}

#[test]
fn settings_save_pager_link_reports_nowhere_when_there_is_no_store() {
    let settings = Settings::new(None, Config::default(), BridgeMemory::default());
    assert!(matches!(settings.save_pager_link(Some(Link::Bluetooth)), Err(SaveError::Nowhere)));
    assert_eq!(settings.saved(), Config::default());
}

#[test]
fn settings_follow_saves_link_when_bridge_announces_itself() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default()).over(Link::Bluetooth);
    follow(&settings, &snapshot(None));
    assert_eq!(store.saves(), 0, "not before it connects");

    follow(&settings, &snapshot(Some(BRIDGE)));

    assert_eq!(store.config().bridge.link, Some(Link::Bluetooth));
    assert_eq!(settings.saved().bridge.link, Some(Link::Bluetooth));
}

#[test]
fn settings_follow_writes_nothing_when_run_is_over_usb_and_store_names_no_link() {
    // Absent means USB, so there is nothing to change.
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default()).over(Link::Usb);
    follow(&settings, &snapshot(Some(BRIDGE)));
    assert_eq!(store.saves(), 0);
}

#[test]
fn settings_follow_saves_usb_when_store_names_bluetooth_and_run_is_over_usb() {
    let store = Fake::holding("[device]\nlink = \"bluetooth\"\n");
    let saved = load(store.as_ref()).unwrap();
    let settings = kept(&store, saved, &BridgeMemory::default()).over(Link::Usb);

    follow(&settings, &snapshot(Some(BRIDGE)));

    assert_eq!(store.config().bridge.link, Some(Link::Usb));
}

#[test]
fn settings_follow_saves_no_link_when_link_is_the_simulator() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default()).simulated();
    follow(&settings, &snapshot(Some(BRIDGE)));
    assert_eq!(store.saves(), 0);
}

#[test]
fn settings_follow_saves_bluetooth_address_when_transport_remembers_one() {
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    let settings = kept(&store, Config::default(), &memory);
    memory.remember_bluetooth(OTHER_BRIDGE, "02:00:5E:10:44:C1".to_owned());

    follow(&settings, &snapshot(None));

    let saved = store.config().bridge;
    assert_eq!(saved.mac, Some(OTHER_BRIDGE));
    assert_eq!(saved.bluetooth_address.as_deref(), Some("02:00:5E:10:44:C1"));
}

#[test]
fn settings_follow_saves_bridge_once_when_transport_remembers_it() {
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    let settings = kept(&store, Config::default(), &memory);
    follow(&settings, &snapshot(None));
    assert_eq!(store.saves(), 0, "nothing changed, nothing written");

    memory.remember_on(OTHER_BRIDGE, None); // As the transport does on connecting.
    follow(&settings, &snapshot(None));
    follow(&settings, &snapshot(None));

    assert_eq!(store.saves(), 1, "saved once, not every frame");
    assert_eq!(store.config().bridge.mac, Some(OTHER_BRIDGE));
    assert_eq!(settings.saved().bridge.mac, Some(OTHER_BRIDGE), "the saved copy knows it too");
}

#[test]
fn settings_follow_saves_removal_when_transport_forgets_bridge() {
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    let settings = kept(&store, Config::default(), &memory);
    memory.remember_on(OTHER_BRIDGE, None);
    follow(&settings, &snapshot(None));

    memory.forget(); // As the transport does when the remembered board goes quiet.
    follow(&settings, &snapshot(None));

    assert_eq!(store.config().bridge.mac, None);
}

#[test]
fn settings_follow_saves_remember_on_with_bridge_when_saved_copy_still_says_off() {
    // As after turning remember on in the modal with a save that failed.
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    let saved = Config {
        bridge: Bridge { remember: Some(false), ..Bridge::default() },
        ..Config::default()
    };
    let settings = kept(&store, saved, &memory);
    memory.remember_on(OTHER_BRIDGE, None);

    follow(&settings, &snapshot(None));

    let bridge = store.config().bridge;
    assert_eq!(bridge.remember, Some(true));
    assert_eq!(bridge.mac, Some(OTHER_BRIDGE));
}

#[test]
fn settings_follow_saves_remember_off_without_bridge_when_saved_copy_still_says_on() {
    // As after turning remember off in the modal with a save that failed.
    let store = Fake::empty();
    let memory = BridgeMemory::holding(Some(OTHER_BRIDGE));
    let saved = Config {
        bridge: Bridge { remember: Some(true), mac: Some(OTHER_BRIDGE), ..Bridge::default() },
        ..Config::default()
    };
    let settings = kept(&store, saved, &memory);
    memory.set_enabled(false);

    follow(&settings, &snapshot(None));

    let bridge = store.config().bridge;
    assert_eq!(bridge.remember, Some(false));
    assert_eq!(bridge.mac, None);
}

#[test]
fn settings_follow_leaves_store_alone_when_remembered_bridge_unchanged() {
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    let settings = kept(&store, Config::default(), &memory);
    memory.remember_on(OTHER_BRIDGE, None);
    follow(&settings, &snapshot(None));
    // A hand edit after the save. Only a change to the bridge rewrites the store.
    *store.text.lock().unwrap() = Some("# mine\n".to_owned());

    follow(&settings, &snapshot(None));
    memory.remember_on(OTHER_BRIDGE, None);
    follow(&settings, &snapshot(None));

    assert_eq!(store.text().as_deref(), Some("# mine\n"));
}

#[test]
fn settings_follow_tries_failed_bridge_save_again_when_bridge_changes() {
    let store = Fake::empty();
    store.fail(true);
    let memory = BridgeMemory::none();
    let settings = kept(&store, Config::default(), &memory);
    memory.remember_on(OTHER_BRIDGE, None);
    follow(&settings, &snapshot(None));
    assert_eq!(settings.saved().bridge.mac, None, "the save failed");

    // Now the save would succeed, but the bridge has not changed since it failed.
    store.fail(false);
    follow(&settings, &snapshot(None));
    assert_eq!(store.saves(), 0, "not retried every frame");

    memory.remember_on(BRIDGE, None);
    follow(&settings, &snapshot(None));
    assert_eq!(store.config().bridge.mac, Some(BRIDGE), "a new device is tried again");
}

#[test]
fn settings_follow_saves_bridge_when_it_returns_after_a_failed_save() {
    let store = Fake::empty();
    store.fail(true);
    let memory = BridgeMemory::none();
    let settings = kept(&store, Config::default(), &memory);
    memory.remember_on(OTHER_BRIDGE, None);
    follow(&settings, &snapshot(None));
    assert_eq!(settings.saved().bridge.mac, None, "the save failed");

    // Back to what the store holds, which clears the failed attempt.
    memory.forget();
    follow(&settings, &snapshot(None));
    store.fail(false);
    memory.remember_on(OTHER_BRIDGE, None);
    follow(&settings, &snapshot(None));

    assert_eq!(store.config().bridge.mac, Some(OTHER_BRIDGE));
}

#[test]
fn settings_apply_saves_remember_on_without_bridge_when_link_is_simulated() {
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    memory.set_enabled(false);
    let settings = kept(&store, Config::default(), &memory).simulated();
    let (tx, _rx) = mpsc::channel(4);

    let applied = controls(&tx, &settings)
        .apply(&unmoved(&Config::default(), true), &snapshot(Some(BRIDGE)))
        .unwrap();

    assert_eq!(applied.remember, Some(true));
    assert!(memory.is_enabled());
    assert_eq!(memory.recall(), None, "the simulator's device is not a board");
    let bridge = store.config().bridge;
    assert_eq!(bridge.remember, Some(true));
    assert_eq!(bridge.mac, None);
}

#[test]
fn settings_apply_sends_sd_speed_when_its_row_moved() {
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    let settings = kept(&store, Config::default(), &memory);
    let (tx, mut rx) = mpsc::channel(4);
    let edit = SettingsEdit {
        sd_speed: Some(SdSpeed::Mhz20),
        ..unmoved(&Config::default(), memory.is_enabled())
    };

    controls(&tx, &settings).apply(&edit, &snapshot(Some(BRIDGE))).unwrap();

    assert_eq!(rx.try_recv().unwrap(), Command::SetSdSpeed(SdSpeed::Mhz20));
    assert!(rx.try_recv().is_err(), "nothing else was sent");
}

#[test]
fn settings_apply_sends_nothing_when_command_queue_is_full() {
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    let settings = kept(&store, Config::default(), &memory);
    // Room for one of the edit's two commands.
    let (tx, mut rx) = mpsc::channel(2);
    tx.try_send(Command::StopScan).unwrap();
    let edit = SettingsEdit {
        pool: Some(ChannelPool::Eu),
        gps_rate: Some(3),
        ..unmoved(&Config::default(), false)
    };

    assert!(controls(&tx, &settings).apply(&edit, &snapshot(Some(BRIDGE))).is_err());

    assert_eq!(rx.try_recv().unwrap(), Command::StopScan);
    assert!(rx.try_recv().is_err(), "nothing else was sent");
    assert!(memory.is_enabled(), "the remember switch did not move");
    assert_eq!(store.saves(), 0, "nothing was saved");
}

#[test]
fn settings_take_the_latest_run_when_one_handle_serves_a_simulated_run_then_a_real_one() {
    let settings = kept(&Fake::empty(), Config::default(), &BridgeMemory::none());

    let simulated = settings.clone().over(Link::Bluetooth).simulated();
    assert_eq!(simulated.link(), None, "the simulator has no link to save");

    let real = settings.clone().simulated().over(Link::Bluetooth);
    assert_eq!(real.link(), Some(Link::Bluetooth));
    assert_eq!(settings.link(), Some(Link::Bluetooth), "clones share the state");
}

#[test]
fn settings_save_writes_each_host_row_when_no_capture_runs() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::none());
    let edit = SettingsEdit {
        gps_rate: Some(2),
        remember_bridge: true,
        wait_for_fix: false,
        api_keys: ApiKeys {
            wdgwars: " abc123def456 ".to_owned(),
            wigle_name: "AIDexamplename".to_owned(),
            wigle_token: "exampletoken789\n".to_owned(),
        },
        excluded_ssids: vec!["HomeNet".to_owned()],
        ..SettingsEdit::default()
    };

    assert_eq!(settings.save(&edit, None).unwrap(), "wartui.toml");

    let saved = store.config();
    assert_eq!(saved.gps, Gps { rate_hz: Some(2), wait_for_fix: Some(false) });
    assert_eq!(saved.bridge.remember, Some(true));
    assert_eq!(saved.excluded_ssids, ["HomeNet"]);
    let keys = ApiKeys {
        wdgwars: "abc123def456".to_owned(),
        wigle_name: "AIDexamplename".to_owned(),
        wigle_token: "exampletoken789".to_owned(),
    };
    assert_eq!(saved.api_keys, keys, "trimmed");
    assert_eq!(settings.saved(), saved);
}

#[test]
fn settings_save_changes_nothing_when_only_bridge_rows_move() {
    let store = Fake::empty();
    let memory = full().bridge.memory();
    let settings = kept(&store, full(), &memory);
    let edit = SettingsEdit {
        pool: Some(ChannelPool::Eu),
        planner: Some(PlanSettings::DEFAULT),
        fan: FanDuty::new(40),
        wardrive_esp: Some(true),
        sd_log: Some(false),
        sd_speed: Some(SdSpeed::Mhz20),
        ..unmoved(&full(), true)
    };

    settings.save(&edit, None).unwrap();

    assert_eq!(store.config(), full(), "the rate unmoved keeps the saved one too");
}

#[test]
fn settings_save_forgets_remembered_bridge_when_remember_bridge_is_off() {
    let store = Fake::empty();
    let memory = full().bridge.memory();
    let settings = kept(&store, full(), &memory);

    settings.save(&unmoved(&full(), false), None).unwrap();

    assert!(!memory.is_enabled());
    let bridge = store.config().bridge;
    assert_eq!(bridge.remember, Some(false));
    assert_eq!((bridge.mac, bridge.serial, bridge.bluetooth_address), (None, None, None));
    assert_eq!(bridge.link, Some(Link::Bluetooth), "not a row, so kept");
}

#[test]
fn settings_save_remembers_connected_bridge_when_remember_turns_on() {
    let store = Fake::empty();
    let memory = BridgeMemory::none();
    memory.set_enabled(false);
    let settings = kept(&store, Config::default(), &memory).over(Link::Bluetooth);

    settings.save(&unmoved(&Config::default(), true), Some(BRIDGE)).unwrap();

    assert_eq!(memory.recall(), Some(BRIDGE));
    let bridge = store.config().bridge;
    assert_eq!(bridge.remember, Some(true));
    assert_eq!(bridge.mac, Some(BRIDGE));
}

#[test]
fn settings_save_keeps_held_bridge_when_remember_is_already_on() {
    let store = Fake::empty();
    let memory = BridgeMemory::holding(Some(OTHER_BRIDGE));
    let settings = kept(&store, Config::default(), &memory).over(Link::Bluetooth);

    settings.save(&unmoved(&Config::default(), true), Some(BRIDGE)).unwrap();

    assert_eq!(memory.recall(), Some(OTHER_BRIDGE));
    assert_eq!(store.config().bridge.mac, Some(OTHER_BRIDGE));
}

/// A secret store held in memory, which fails its saves while `failing`.
#[derive(Debug, Default)]
struct Secrets {
    text: Mutex<Option<String>>,
    failing: Mutex<bool>,
}

impl Secrets {
    fn holding(text: &str) -> Arc<Self> {
        Arc::new(Self { text: Mutex::new(Some(text.to_owned())), ..Self::default() })
    }

    fn text(&self) -> Option<String> {
        self.text.lock().unwrap().clone()
    }
}

impl SecretStore for Secrets {
    fn load(&self) -> std::io::Result<Option<String>> {
        Ok(self.text())
    }

    fn save(&self, text: &str) -> std::io::Result<()> {
        if *self.failing.lock().unwrap() {
            return Err(std::io::Error::other("the keychain is locked"));
        }
        *self.text.lock().unwrap() = Some(text.to_owned());
        Ok(())
    }
}

/// `settings` and `secrets` split, as a phone keeps them.
fn split(settings: &Arc<Fake>, secrets: &Arc<Secrets>) -> Split {
    Split::new(settings.clone(), secrets.clone())
}

/// [`full`]'s keys alone, as the secret store keeps them.
fn full_keys() -> Config {
    Config { api_keys: full().api_keys, ..Config::default() }
}

#[test]
fn settings_split_keeps_keys_only_in_secret_store_when_saving() {
    let (settings, secrets) = (Fake::empty(), Arc::new(Secrets::default()));

    split(&settings, &secrets).save(&serialize(&full()).unwrap(), true).unwrap();

    let secret = secrets.text().expect("the keys saved");
    assert_eq!(parse(&secret).unwrap(), full_keys(), "the keys and nothing else: {secret}");
}

#[test]
fn settings_split_leaves_no_key_in_settings_text_when_saving() {
    let (settings, secrets) = (Fake::empty(), Arc::new(Secrets::default()));

    split(&settings, &secrets).save(&serialize(&full()).unwrap(), true).unwrap();

    let text = settings.text().expect("the rest saved");
    assert!(!text.contains("api-keys"), "{text}");
    assert_eq!(parse(&text).unwrap(), Config { api_keys: ApiKeys::default(), ..full() });
}

#[test]
fn settings_split_merges_secret_keys_when_loading() {
    let (settings, secrets) = (Fake::empty(), Arc::new(Secrets::default()));
    let store = split(&settings, &secrets);
    store.save(&serialize(&full()).unwrap(), true).unwrap();

    assert_eq!(load(&store).unwrap(), full());
    let secrets_only = split(&Fake::empty(), &secrets);
    assert_eq!(load(&secrets_only).unwrap(), full_keys(), "with no other settings stored");
}

#[test]
fn settings_split_moves_keys_to_secret_store_when_settings_text_holds_them() {
    // Written before the split, or by hand.
    let settings = Fake::holding(&serialize(&full()).unwrap());
    let secrets = Secrets::holding("[api-keys]\nwdgwars = \"fromkeychain\"\n");
    let store: Arc<dyn SettingsStore> = Arc::new(split(&settings, &secrets));

    let loaded = load(store.as_ref()).unwrap();
    assert_eq!(loaded.api_keys.wdgwars, "fromkeychain", "the secret store's wins");
    assert_eq!(loaded.api_keys.wigle_name, full().api_keys.wigle_name, "the text's survives");
    let saved = Settings::new(Some(store), loaded.clone(), full().bridge.memory());
    saved.save_wait_for_fix(false).unwrap();

    assert!(!settings.text().unwrap().contains("wigle"), "moved out of the settings");
    let secret = parse(&secrets.text().unwrap()).unwrap();
    assert_eq!(secret.api_keys, loaded.api_keys);
}

#[test]
fn settings_split_clears_key_in_secret_store_when_key_is_cleared() {
    let (settings, secrets) = (Fake::empty(), Arc::new(Secrets::default()));
    let store = split(&settings, &secrets);
    store.save(&serialize(&full()).unwrap(), true).unwrap();
    let cleared =
        Config { api_keys: ApiKeys { wdgwars: String::new(), ..full().api_keys }, ..full() };

    store.save(&serialize(&cleared).unwrap(), true).unwrap();

    assert_eq!(parse(&secrets.text().unwrap()).unwrap().api_keys.wdgwars, "");
    assert_eq!(load(&store).unwrap(), cleared);
}

#[test]
fn settings_split_fails_save_and_keeps_settings_text_when_secret_store_fails() {
    let settings = Fake::holding("excluded-ssids = [\"HomeNet\"]\n");
    let secrets = Arc::new(Secrets::default());
    *secrets.failing.lock().unwrap() = true;

    let error = split(&settings, &secrets).save(&serialize(&full()).unwrap(), true).unwrap_err();

    assert_eq!(error.to_string(), "the keychain is locked");
    assert_eq!(settings.saves(), 0);
    assert_eq!(settings.text().as_deref(), Some("excluded-ssids = [\"HomeNet\"]\n"));
}

#[test]
fn settings_split_fails_load_when_secret_text_is_malformed() {
    for text in ["wdgwars = ", "[api-keys]\nwdgwars = \"a\"\n[gps]\nwait-for-fix = false\n"] {
        let store = split(&Fake::empty(), &Secrets::holding(text));
        let error = store.load().unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{text:?}");
    }
}

/// What a split store refuses to load when its secret store holds `text`, with every source
/// under it.
fn secret_load_error(text: &str) -> String {
    let error = load(&split(&Fake::empty(), &Secrets::holding(text))).unwrap_err();
    assert!(matches!(error, SettingsError::Read { .. }), "{error:?}");
    chain_of(&error)
}

#[test]
fn settings_split_load_quotes_no_value_when_secret_key_unquoted() {
    let chain = secret_load_error("[api-keys]\nwdgwars = abc123\n");
    assert!(!chain.contains("abc123"), "{chain}");
    assert!(chain.contains("line 2, column "), "{chain}");
}

#[test]
fn settings_split_load_quotes_no_value_when_secret_key_name_misspelled() {
    let chain = secret_load_error("[api-keys]\nwigle = \"abc123\"\n");
    assert!(!chain.contains("abc123"), "{chain}");
    assert!(chain.contains("line 2, column "), "{chain}");
}

#[test]
fn settings_split_load_names_no_field_when_secret_api_keys_field_unknown() {
    let chain = secret_load_error("[api-keys]\nAIDc0ffee1234 = \"abc123\"\n");
    assert!(!chain.contains("AIDc0ffee1234"), "{chain}");
    assert!(chain.contains("unknown field"), "{chain}");
    assert!(chain.contains("line 2, column "), "{chain}");
}

#[test]
fn settings_split_load_names_no_field_when_secret_top_level_field_unknown() {
    let chain = secret_load_error("AIDc0ffee1234 = \"abc123\"\n");
    assert!(!chain.contains("AIDc0ffee1234"), "{chain}");
    assert!(chain.contains("unknown field"), "{chain}");
    assert!(chain.contains("line 1, column "), "{chain}");
}

#[test]
fn settings_split_load_quotes_no_value_when_secret_api_keys_not_a_table() {
    let chain = secret_load_error("api-keys = \"abc123\"\n");
    assert!(!chain.contains("abc123"), "{chain}");
    assert!(chain.contains("line 1, column "), "{chain}");
}

#[test]
fn settings_split_load_quotes_no_value_when_settings_api_keys_not_a_table() {
    // The merge gives text whose keys do not read back, so `load` refuses it with the place.
    let settings = Fake::holding("api-keys = \"abc123\"\n");
    let store = split(&settings, &Secrets::holding(&serialize(&full_keys()).unwrap()));
    let chain = load_error_of(&store);
    assert!(chain.starts_with("parsing wartui.toml: "), "{chain}");
    assert!(!chain.contains("abc123"), "{chain}");
}

#[test]
fn settings_split_hands_back_settings_text_when_it_does_not_parse() {
    // So `load` refuses it with the place, as it does for a file.
    let settings = Fake::holding("pool = \"eu\"\n");
    let store = split(&settings, &Secrets::holding(&serialize(&full_keys()).unwrap()));
    assert!(load_error_of(&store).contains("wartui channels"), "{}", load_error_of(&store));
    let unparsable =
        split(&Fake::holding("[gps"), &Secrets::holding(&serialize(&full_keys()).unwrap()));
    assert_eq!(unparsable.load().unwrap().as_deref(), Some("[gps"));
}

/// What `store` refuses to load, each error in the chain joined by `: `.
fn load_error_of(store: &dyn SettingsStore) -> String {
    let error = load(store).unwrap_err();
    let mut chain = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        chain.push_str(&format!(": {next}"));
        source = next.source();
    }
    chain
}

/// Settings last loaded as [`full`], kept in `file` and `secrets` split, as a phone keeps them.
fn split_full(file: &Arc<Fake>, secrets: &Arc<Secrets>) -> Settings {
    let store: Arc<dyn SettingsStore> = Arc::new(split(file, secrets));
    Settings::new(Some(store), full(), full().bridge.memory())
}

#[test]
fn settings_save_api_keys_saves_keys_and_changes_nothing_else_when_a_key_changes() {
    let (file, secrets) = (Fake::empty(), Arc::new(Secrets::default()));
    let settings = split_full(&file, &secrets);
    let keys = ApiKeys { wdgwars: "newkey000111".to_owned(), ..full().api_keys };

    assert_eq!(settings.save_api_keys(&keys).unwrap(), "wartui.toml");

    assert_eq!(settings.saved(), Config { api_keys: keys.clone(), ..full() });
    let secret = parse(&secrets.text().expect("the keys saved")).unwrap();
    assert_eq!(secret.api_keys, keys, "the keychain holds them");
    assert_eq!(file.config(), Config { api_keys: ApiKeys::default(), ..full() }, "the rest");
}

#[test]
fn settings_save_api_keys_saves_key_empty_when_it_is_cleared() {
    let (file, secrets) = (Fake::empty(), Arc::new(Secrets::default()));
    let settings = split_full(&file, &secrets);
    let keys = ApiKeys { wigle_token: String::new(), ..full().api_keys };

    settings.save_api_keys(&keys).unwrap();

    assert_eq!(settings.saved().api_keys.wigle_token, "");
    let secret = parse(&secrets.text().expect("the keys saved")).unwrap();
    assert_eq!(secret.api_keys.wigle_token, "");
    assert_eq!(secret.api_keys.wdgwars, full().api_keys.wdgwars, "the others stay");
}

#[test]
fn settings_save_api_keys_trims_each_key_when_saving() {
    let store = Fake::empty();
    let settings = kept(&store, Config::default(), &BridgeMemory::default());
    let keys = ApiKeys {
        wdgwars: "  abc123def456\n".to_owned(),
        wigle_name: "\tAIDexamplename ".to_owned(),
        wigle_token: " exampletoken789".to_owned(),
    };

    settings.save_api_keys(&keys).unwrap();

    assert_eq!(store.config().api_keys, full().api_keys);
    assert_eq!(settings.saved().api_keys, full().api_keys);
}

#[test]
fn settings_save_excluded_saves_list_and_changes_nothing_else_when_it_changes() {
    let store = Fake::empty();
    let settings = kept(&store, full(), &full().bridge.memory());
    let ssids = vec!["Cafe".to_owned()];

    assert_eq!(settings.save_excluded(&ssids).unwrap(), "wartui.toml");

    let wanted = Config { excluded_ssids: ssids, ..full() };
    assert_eq!(settings.saved(), wanted);
    assert_eq!(store.config(), wanted);
}

#[test]
fn settings_save_api_keys_reports_nowhere_when_there_is_no_store() {
    let settings = Settings::new(None, full(), full().bridge.memory());

    let saved = settings.save_api_keys(&ApiKeys::default());

    assert!(matches!(saved, Err(SaveError::Nowhere)), "{saved:?}");
    assert_eq!(settings.saved(), full(), "nothing saved, nothing changed");
}
