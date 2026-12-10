//! The Settings tab's wording: each row's value and lock, an SSID's refusal, an apply's notice, a
//! key's and the excluded list's save, and the SD card's format.
//!
//! The values, locks and apply notice keep the Pager's words (`crates/wartui-pager/src/wording.rs`)
//! and the format keeps the terminal's, so an operator who knows one reads the other. The rows'
//! labels are the phone's own, from its string resources.

use std::fmt::Write as _;

use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::settings::{Applied, SettingsEdit, SsidRefusal};
use wartui_core::engine::sd_formatted_text;
use wartui_proto::link::SdFormatOutcome;
use wartui_proto::plan::{PlanSettings, Planner};

use super::size;
use crate::model::{TextLine, Tone};
use crate::settings::{Device, KeyName};

/// The wardrive esp row's note while it is on.
pub const WARDRIVE_ESP_OPEN: &str = "open to any phone in range";

/// The notice when the format's confirm was replaced or dropped before its yes.
pub const FORMAT_STALE: &str = "SD card not formatted: that confirm has closed";

/// The notice when the link is down at the format's yes.
pub const SD_NOT_CONNECTED: &str = "the device is not connected, so it cannot format its SD card";

/// The notice once the format is sent.
pub const FORMATTING: &str = "formatting the SD card…";

/// The notice when the format's confirm is canceled.
pub const NOT_FORMATTED: &str = "SD card not formatted";

/// A row's value, or `None` while the row holds none.
#[must_use]
pub fn row_value(form: &Form, row: Row) -> Option<String> {
    let on_off = |on: bool| if on { "on" } else { "off" }.to_owned();
    match row {
        Row::Pool => form.pool().map(|pool| pool.to_string()),
        Row::Planner => form.planner().map(|settings| settings.planner.to_string()),
        Row::SparseNodes => form
            .planner()
            .filter(|settings| settings.planner == Planner::Weighted)
            .map(|settings| settings.sparse_nodes.to_string()),
        Row::Fan => form.fan().map(|duty| duty.to_string()),
        Row::Bluetooth => form.bluetooth().map(on_off),
        Row::WardriveEsp => form.wardrive_esp().map(on_off),
        Row::RememberBridge => Some(on_off(form.remember_bridge())),
        Row::WaitForFix => Some(on_off(form.wait_for_fix())),
        Row::GpsRate => Some(format!("{} Hz", form.gps_rate())),
        Row::SdLog => form.sd_log().map(on_off),
        Row::SdSpeed => form.sd_speed().map(|speed| speed.to_string()),
    }
}

/// A lock as a row shows it, in place of the value.
#[must_use]
pub const fn lock(lock: Lock) -> &'static str {
    match lock {
        Lock::NoBridge => "no device",
        Lock::NoFan => "no fan",
        Lock::ScanStopped => "scan stopped",
        Lock::EvenDeal => "even plan",
        Lock::NoSlot => "no slot",
    }
}

/// Why an SSID was not added to the excluded list.
#[must_use]
pub const fn refusal(refusal: SsidRefusal) -> &'static str {
    match refusal {
        SsidRefusal::Empty => "type an ssid first",
        SsidRefusal::TooLong => "over 32 bytes, the most an ssid holds",
        SsidRefusal::Listed => "already listed",
    }
}

/// The notice once `edit` is in force: what went to the device, and whether it was saved.
#[must_use]
pub fn applied(edit: &SettingsEdit, applied: &Applied) -> TextLine {
    let mut text = String::new();
    // Writing into a `String` cannot fail.
    match edit.pool {
        Some(pool) => {
            let _ = write!(text, "channels {pool} sent to the device");
        }
        None => text.push_str("settings applied"),
    }
    if let Some(PlanSettings { planner, sparse_nodes }) = edit.planner {
        let _ =
            write!(text, "; scan plan {planner}, sparse nodes {sparse_nodes} sent to the device");
    }
    if let Some(duty) = edit.fan {
        let _ = write!(text, "; fan {duty} sent to the device");
    }
    if let Some(on) = edit.bluetooth {
        text.push_str(if on { "; scan bt on" } else { "; scan bt off" });
    }
    if let Some(on) = edit.wardrive_esp {
        text.push_str(if on {
            "; wardrive esp on sent to the device, open to any phone in range"
        } else {
            "; wardrive esp off sent to the device"
        });
    }
    if let Some(on) = edit.sd_log {
        text.push_str(if on {
            "; sd debug log on sent to the device"
        } else {
            "; sd debug log off sent to the device"
        });
    }
    if let Some(speed) = edit.sd_speed {
        let _ = write!(text, "; sd speed {speed} sent to the device");
    }
    if let Some(rate) = edit.gps_rate {
        let _ = write!(text, "; gps {rate} Hz");
    }
    match applied.remember {
        Some(true) => text.push_str("; device remembered"),
        Some(false) => text.push_str("; device forgotten"),
        None => {}
    }
    let tone = if applied.saved.is_ok() {
        // The row lives only in the store, so it changes nothing unless the save lands.
        if applied.wait_for_fix_moved {
            text.push_str("; gps wait from the next scan");
        }
        text.push_str("; saved");
        Tone::Ok
    } else {
        text.push_str("; not saved");
        Tone::Warning
    };
    TextLine::new(text, tone)
}

/// The notice once the phone's rows are saved with no device, or were `saved: false`.
#[must_use]
pub fn saved(saved: bool) -> TextLine {
    if saved {
        TextLine::new("settings saved", Tone::Ok)
    } else {
        TextLine::new("settings not saved", Tone::Warning)
    }
}

/// The notice once an edit of the excluded list is made: `live` when a running engine took it,
/// and whether it was `saved`. The list stays on the phone, where the engine drops its sightings;
/// the device never hears of it, so no notice says it was sent.
#[must_use]
pub fn excluded_saved(live: bool, saved: bool) -> TextLine {
    let text = match (live, saved) {
        (_, true) => "excluded ssids saved",
        (true, false) => "excluded ssids in use for now; not saved",
        (false, false) => "excluded ssids not saved",
    };
    TextLine::new(text, if saved { Tone::Ok } else { Tone::Warning })
}

/// An API key as the phone's field labels name it.
#[must_use]
pub const fn key_label(key: KeyName) -> &'static str {
    match key {
        KeyName::Wdgwars => "WDGWars key",
        KeyName::WigleName => "WiGLE name",
        KeyName::WigleToken => "WiGLE token",
    }
}

/// The notice once `key` is saved, `cleared` when it was saved empty, or was `saved: false`.
#[must_use]
pub fn key_saved(key: KeyName, cleared: bool, saved: bool) -> TextLine {
    let label = key_label(key);
    match (saved, cleared) {
        (true, true) => TextLine::new(format!("{label} cleared"), Tone::Ok),
        (true, false) => TextLine::new(format!("{label} saved"), Tone::Ok),
        (false, _) => TextLine::new(format!("{label} not saved"), Tone::Warning),
    }
}

/// The notice when the device arriving or going dropped a staged device row (`rows`) or closed
/// the format confirm (`format`), or `None` when it did neither.
#[must_use]
pub(crate) fn dropped(device: Device, rows: bool, format: bool) -> Option<String> {
    let what = match (rows, format) {
        (true, true) => "staged device settings dropped and SD card not formatted",
        (true, false) => "staged device settings dropped",
        (false, true) => "SD card not formatted",
        (false, false) => return None,
    };
    let why = match device {
        Device::Arrived => "the device connected",
        Device::Went => "the device disconnected",
    };
    Some(format!("{what}: {why}"))
}

/// What the format's yes does: `everything on the 29.7 GB card is erased`.
#[must_use]
pub fn format_confirm(card_mb: u32) -> String {
    format!("everything on the {} card is erased", size(card_mb))
}

/// The device's answer to a format.
#[must_use]
pub fn sd_answered(outcome: SdFormatOutcome) -> TextLine {
    let tone = match outcome {
        SdFormatOutcome::Done => Tone::Ok,
        SdFormatOutcome::NoCard | SdFormatOutcome::Busy => Tone::Warning,
        SdFormatOutcome::Failed => Tone::Fault,
    };
    TextLine::new(sd_formatted_text(outcome), tone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wartui_app::settings::SaveError;

    #[test]
    fn key_saved_names_key_when_saved() {
        for (key, said) in [
            (KeyName::Wdgwars, "WDGWars key saved"),
            (KeyName::WigleName, "WiGLE name saved"),
            (KeyName::WigleToken, "WiGLE token saved"),
        ] {
            assert_eq!(key_saved(key, false, true), TextLine::new(said, Tone::Ok));
        }
    }

    #[test]
    fn key_saved_says_cleared_when_key_is_saved_empty() {
        let line = key_saved(KeyName::Wdgwars, true, true);
        assert_eq!(line, TextLine::new("WDGWars key cleared", Tone::Ok));
    }

    #[test]
    fn key_saved_warns_not_saved_when_save_fails() {
        for cleared in [false, true] {
            let line = key_saved(KeyName::WigleToken, cleared, false);
            assert_eq!(line, TextLine::new("WiGLE token not saved", Tone::Warning));
        }
    }

    #[test]
    fn applied_ends_saved_without_place_when_save_lands() {
        let edit = SettingsEdit::default();
        let applied = Applied {
            remember: None,
            wait_for_fix_moved: true,
            saved: Ok("wartui.toml".to_owned()),
        };
        let said = "settings applied; gps wait from the next scan; saved";
        assert_eq!(super::applied(&edit, &applied), TextLine::new(said, Tone::Ok));
    }

    #[test]
    fn applied_warns_not_saved_when_save_fails() {
        let edit = SettingsEdit::default();
        let applied =
            Applied { remember: None, wait_for_fix_moved: true, saved: Err(SaveError::Nowhere) };
        let said = "settings applied; not saved";
        assert_eq!(super::applied(&edit, &applied), TextLine::new(said, Tone::Warning));
    }

    #[test]
    fn excluded_saved_says_saved_and_never_device_when_list_changes() {
        let ok = |text| TextLine::new(text, Tone::Ok);
        let warning = |text| TextLine::new(text, Tone::Warning);
        assert_eq!(excluded_saved(true, true), ok("excluded ssids saved"));
        assert_eq!(excluded_saved(false, true), ok("excluded ssids saved"));
        assert_eq!(
            excluded_saved(true, false),
            warning("excluded ssids in use for now; not saved")
        );
        assert_eq!(excluded_saved(false, false), warning("excluded ssids not saved"));
    }

    #[test]
    fn saved_says_whether_settings_saved() {
        assert_eq!(saved(true), TextLine::new("settings saved", Tone::Ok));
        assert_eq!(saved(false), TextLine::new("settings not saved", Tone::Warning));
    }
}
