//! Local time, for a capture's name and for the times a front end shows.
//!
//! **This is the only code that reads the system's time zone**, so every front end agrees on it,
//! and one place decides whose rules it goes by. Everything kept or exported is UTC.
//!
//! **On Android the rules come from the time zone module, not the system image.** Governments
//! change their zones' rules, and Android ships the change in the module at
//! `/apex/com.android.tzdata`. OS updates refresh it, and so do Play system updates on a phone that
//! takes them. The image's own copy is as old as the phone's last OS update, and may lack a newer
//! zone altogether. jiff opens only the image's, and gives no name for a zone it cannot find there.
//! So the zone's name is read from Android's own setting and looked up in the module first. jiff's
//! answer stands when the module has no such zone.
//!
//! **`TZ` decides when it is set**, as a terminal's user expects. jiff follows it, so Android's
//! setting is passed over, and the module still supplies the rules of a zone `TZ` names.
//!
//! **On OpenWrt the zone is the rule in `/etc/TZ`**, such as `<-06>6`. The WiFi Pineapple Pager is
//! one: it sets no `TZ`, and it has no zoneinfo, so its `/etc/localtime` points at nothing and jiff
//! finds no zone. The file is read only then, so a zone jiff does find stands.
//!
//! Local times read in UTC when none of these gives a zone: on Android when neither copy can be
//! read or neither has the zone, and elsewhere when `/etc/localtime` gives none and `/etc/TZ` holds
//! no rule. They do too when `TZ` is set to a zone jiff cannot find, which on Android is one the
//! image's copy lacks, since `TZ` decides even then.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::{TimeZone, TimeZoneDatabase};

/// The local time now.
#[must_use]
pub fn now() -> DateTime {
    zone().to_datetime(Timestamp::now())
}

/// Unix milliseconds in local time. A time past the range of dates is the epoch.
#[must_use]
pub fn local(ms: i64) -> DateTime {
    zone().to_datetime(Timestamp::from_millisecond(ms).unwrap_or_default())
}

/// The system's time zone, by the newest rules it has.
fn zone() -> TimeZone {
    let tz_set = env::var_os("TZ").is_some();
    let zone = newest(tz_set, android_setting().as_deref(), TimeZone::system(), module());
    or_rule_in(Path::new("/etc/TZ"), tz_set, zone)
}

/// The zone to go by: `module`'s for the name in Android's `setting`, then its zone for `system`'s
/// name, then `system` itself. `system` is jiff's answer, which follows `TZ`, so the setting is
/// passed over when `tz_set`.
fn newest(
    tz_set: bool,
    setting: Option<&str>,
    system: TimeZone,
    module: Option<&TimeZoneDatabase>,
) -> TimeZone {
    let in_module = |name: &str| module?.get(name).ok();
    let setting = setting.filter(|_| !tz_set);
    setting.and_then(in_module).or_else(|| system.iana_name().and_then(in_module)).unwrap_or(system)
}

/// `zone`, or when it is unknown, the zone of the POSIX rule in the file at `path`. An unknown
/// `zone` stands when `tz_set`, since `TZ` decides, and when the file holds no rule.
fn or_rule_in(path: &Path, tz_set: bool, zone: TimeZone) -> TimeZone {
    if tz_set || !zone.is_unknown() {
        return zone;
    }
    let rule = fs::read_to_string(path).ok();
    rule.and_then(|rule| TimeZone::posix(rule.trim_ascii()).ok()).unwrap_or(zone)
}

/// The name of the zone Android is set to.
#[cfg(target_os = "android")]
fn android_setting() -> Option<String> {
    iana_time_zone::get_timezone().ok()
}

/// No other system has the setting.
#[cfg(not(target_os = "android"))]
fn android_setting() -> Option<String> {
    None
}

/// The database of Android's time zone module, or `None` anywhere else.
///
/// Opened once: an update to the module takes effect when the phone restarts.
fn module() -> Option<&'static TimeZoneDatabase> {
    static MODULE: OnceLock<Option<TimeZoneDatabase>> = OnceLock::new();
    // Not `#[cfg]`, so every target compiles it.
    let opened = MODULE.get_or_init(|| {
        if !cfg!(target_os = "android") {
            return None;
        }
        let root = env::var_os("ANDROID_TZDATA_ROOT")
            .map_or_else(|| PathBuf::from("/apex/com.android.tzdata"), PathBuf::from);
        open(&root)
    });
    opened.as_ref()
}

/// The database in the time zone module at `root`.
fn open(root: &Path) -> Option<TimeZoneDatabase> {
    let path = root.join("etc/tz/tzdata");
    TimeZoneDatabase::from_concatenated_path(&path)
        .inspect_err(|error| {
            tracing::warn!("local times go by the system image's zone rules: {error}");
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use tempfile::{NamedTempFile, TempDir};

    use super::*;

    const NAME: &str = "Test/Zone";

    /// A TZif file for a zone always `hours` ahead of UTC: a header and one local time type, for
    /// 32-bit times and again for 64-bit ones, then the rule for every time.
    fn tzif(hours: i8) -> Vec<u8> {
        let mut block = b"TZif2".to_vec();
        block.extend([0; 15]);
        // UT indicators, standard indicators, leap seconds, transitions, types, name bytes.
        for count in [0_u32, 0, 0, 0, 1, 4] {
            block.extend(count.to_be_bytes());
        }
        block.extend((i32::from(hours) * 3_600).to_be_bytes());
        // Not daylight saving, and named by the first name.
        block.extend([0, 0]);
        block.extend(b"TST\0");
        // A POSIX rule counts hours behind UTC.
        [block.as_slice(), block.as_slice(), format!("\nTST{}\n", -hours).as_bytes()].concat()
    }

    /// A zone named `name`, always `hours` ahead of UTC.
    fn named(name: &str, hours: i8) -> TimeZone {
        TimeZone::tzif(name, &tzif(hours)).expect("a zone")
    }

    /// A time zone module whose database holds `name` alone, always `hours` ahead of UTC, and the
    /// directory it is in, which has to stand: each zone is read when it is first looked up.
    fn module_with(name: &str, hours: i8) -> (TempDir, TimeZoneDatabase) {
        const HEADER: u32 = 24;
        const ENTRY: u32 = 52;
        let zone = tzif(hours);
        let mut file = b"tzdata2026a\0".to_vec();
        // Where the index, the zones and the zone table start. The table is empty.
        let end = HEADER + ENTRY + u32::try_from(zone.len()).expect("a short file");
        for offset in [HEADER, HEADER + ENTRY, end] {
            file.extend(offset.to_be_bytes());
        }
        let mut entry = name.as_bytes().to_vec();
        entry.resize(40, 0);
        file.extend(entry);
        // Where the zone starts among the zones, its length, and an offset nothing reads.
        for field in [0, end - HEADER - ENTRY, 0] {
            file.extend(field.to_be_bytes());
        }
        file.extend(zone);

        let root = tempfile::tempdir().expect("a directory");
        let dir = root.path().join("etc/tz");
        std::fs::create_dir_all(&dir).expect("a directory");
        std::fs::write(dir.join("tzdata"), file).expect("a file");
        let module = open(root.path()).expect("a database");
        (root, module)
    }

    /// The hour the epoch falls on in `zone`.
    fn hour(zone: &TimeZone) -> i8 {
        zone.to_datetime(Timestamp::UNIX_EPOCH).hour()
    }

    #[test]
    fn zone_takes_the_modules_rules_when_both_know_the_name() {
        let (_root, module) = module_with(NAME, 2);
        let zone = newest(false, Some(NAME), named(NAME, 1), Some(&module));
        assert_eq!((zone.iana_name(), hour(&zone)), (Some(NAME), 2));
    }

    #[test]
    fn zone_comes_from_the_module_when_the_system_lacks_androids_zone() {
        let (_root, module) = module_with(NAME, 2);
        let zone = newest(false, Some(NAME), TimeZone::unknown(), Some(&module));
        assert_eq!((zone.iana_name(), hour(&zone)), (Some(NAME), 2));
    }

    #[test]
    fn zone_follows_tz_when_android_is_set_to_another_zone() {
        let (_root, module) = module_with(NAME, 2);
        // The module has the setting's zone and not `TZ`'s.
        let zone = newest(true, Some(NAME), named("Test/Tz", 1), Some(&module));
        assert_eq!((zone.iana_name(), hour(&zone)), (Some("Test/Tz"), 1));
    }

    #[test]
    fn zone_takes_the_modules_rules_when_tz_names_the_zone() {
        let (_root, module) = module_with(NAME, 2);
        let zone = newest(true, Some("Test/Other"), named(NAME, 1), Some(&module));
        assert_eq!((zone.iana_name(), hour(&zone)), (Some(NAME), 2));
    }

    #[test]
    fn zone_is_unknown_when_neither_copy_has_it() {
        let (_root, module) = module_with("Test/Other", 2);
        let zone = newest(false, Some(NAME), TimeZone::unknown(), Some(&module));
        assert_eq!((zone.is_unknown(), hour(&zone)), (true, 0));
    }

    #[test]
    fn zone_keeps_the_systems_rules_when_there_is_no_module() {
        let zone = newest(false, Some(NAME), named(NAME, 1), None);
        assert_eq!((zone.iana_name(), hour(&zone)), (Some(NAME), 1));
    }

    #[test]
    fn zone_keeps_the_systems_rules_when_the_module_lacks_the_name() {
        let (_root, module) = module_with("Test/Other", 2);
        assert!(module.get("Test/Other").is_ok(), "the database reads");
        let zone = newest(false, Some(NAME), named(NAME, 1), Some(&module));
        assert_eq!((zone.iana_name(), hour(&zone)), (Some(NAME), 1));
    }

    #[test]
    fn zone_keeps_the_systems_rules_when_the_system_zone_has_no_name() {
        // An `/etc/localtime` that is a file of rules rather than a link to a named one.
        let system = TimeZone::posix("<+01>-1").expect("a zone");
        let (_root, module) = module_with(NAME, 2);
        let zone = newest(false, None, system, Some(&module));
        assert_eq!((zone.iana_name(), hour(&zone)), (None, 1));
    }

    /// A file holding `text`, as OpenWrt's `/etc/TZ` holds its zone's rule.
    fn rule_file(text: &str) -> NamedTempFile {
        let file = NamedTempFile::new().expect("a file");
        fs::write(file.path(), text).expect("the rule is written");
        file
    }

    #[test]
    fn zone_follows_the_rule_file_when_the_system_zone_is_unknown() {
        // The Pager's, as it holds it.
        let file = rule_file("<-06>6\n");
        let zone = or_rule_in(file.path(), false, TimeZone::unknown());
        assert_eq!(zone.to_datetime(Timestamp::UNIX_EPOCH), date(1969, 12, 31).at(18, 0, 0, 0));
    }

    #[test]
    fn zone_passes_over_the_rule_file_when_the_system_zone_is_known() {
        let file = rule_file("<-06>6\n");
        let zone = or_rule_in(file.path(), false, named(NAME, 1));
        assert_eq!((zone.iana_name(), hour(&zone)), (Some(NAME), 1));
        // UTC is a zone like any other, not a missing one.
        assert_eq!(or_rule_in(file.path(), false, TimeZone::UTC), TimeZone::UTC);
    }

    #[test]
    fn zone_passes_over_the_rule_file_when_tz_is_set() {
        let file = rule_file("<-06>6\n");
        let zone = or_rule_in(file.path(), true, TimeZone::unknown());
        assert!(zone.is_unknown(), "{zone:?}");
    }

    #[test]
    fn zone_stays_unknown_when_the_rule_file_holds_no_rule() {
        for text in ["", "\n", "America/Denver\n", "<-06>\n"] {
            let file = rule_file(text);
            let zone = or_rule_in(file.path(), false, TimeZone::unknown());
            assert!(zone.is_unknown(), "{text:?} gave {zone:?}");
        }
    }

    #[test]
    fn zone_stays_unknown_when_the_rule_file_is_missing() {
        let dir = tempfile::tempdir().expect("a directory");
        let zone = or_rule_in(&dir.path().join("TZ"), false, TimeZone::unknown());
        assert!(zone.is_unknown(), "{zone:?}");
    }

    #[test]
    fn zone_opens_no_module_when_its_database_is_missing() {
        let root = tempfile::tempdir().expect("a directory");
        assert!(open(root.path()).is_none());
    }

    #[test]
    fn zone_local_reads_the_epoch_when_the_time_is_out_of_range() {
        assert_eq!(local(i64::MAX), local(0));
    }
}
