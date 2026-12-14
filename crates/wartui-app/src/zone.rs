//! Local time, for a capture's name and for the times a front end shows.
//!
//! **This is the only code that reads the system's time zone**, so every front end agrees on it,
//! and one place decides whose rules it goes by. Everything kept or exported is UTC.
//!
//! **On Android the rules come from the time zone module, not the system image.** Governments
//! change their zones' rules, and Android ships the change in the module at
//! `/apex/com.android.tzdata`, which Play system updates refresh. The image's own copy is as old as
//! the phone's last full update. jiff opens only the image's, so its answer names the zone and the
//! module's copy supplies that zone's rules. The image's rules stand when the module has none.
//!
//! The image's copy still has to know the zone's name, since jiff finds the system's zone through
//! it. A zone the image lacks reads as UTC, whatever the module holds.

use std::env;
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
    newest(TimeZone::system(), module())
}

/// `system`, by `module`'s rules for its name when it has them.
fn newest(system: TimeZone, module: Option<&TimeZoneDatabase>) -> TimeZone {
    let updated = module.zip(system.iana_name()).and_then(|(module, name)| module.get(name).ok());
    updated.unwrap_or(system)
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
    use tempfile::TempDir;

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
        let zone = newest(named(NAME, 1), Some(&module));
        assert_eq!((zone.iana_name(), hour(&zone)), (Some(NAME), 2));
    }

    #[test]
    fn zone_keeps_the_systems_rules_when_there_is_no_module() {
        let zone = newest(named(NAME, 1), None);
        assert_eq!((zone.iana_name(), hour(&zone)), (Some(NAME), 1));
    }

    #[test]
    fn zone_keeps_the_systems_rules_when_the_module_lacks_the_name() {
        let (_root, module) = module_with("Test/Other", 2);
        assert!(module.get("Test/Other").is_ok(), "the database reads");
        let zone = newest(named(NAME, 1), Some(&module));
        assert_eq!((zone.iana_name(), hour(&zone)), (Some(NAME), 1));
    }

    #[test]
    fn zone_keeps_the_systems_rules_when_the_system_zone_has_no_name() {
        // A `TZ` set to a rule rather than a name, as the Pager's is.
        let system = TimeZone::posix("<+01>-1").expect("a zone");
        let (_root, module) = module_with(NAME, 2);
        let zone = newest(system, Some(&module));
        assert_eq!((zone.iana_name(), hour(&zone)), (None, 1));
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
