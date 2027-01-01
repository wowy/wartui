//! The Settings tab's wording: each row's value and lock, an SSID's refusal, an apply's notice, a
//! key's and the excluded list's failed save, a stored setting that could not be used, and the SD
//! card's format.
//!
//! The values, locks and apply notice keep the Pager's words (`crates/wartui-pager/src/wording.rs`)
//! and the format's confirm and outcome keep the terminal's, so an operator who knows one reads the
//! other. The rows' labels are the phone's own, from its string resources.

use std::fmt::Write as _;

use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::settings::{Applied, Fault, Setting, SettingsEdit, SsidRefusal};
use wartui_core::engine::sd_formatted_text;
use wartui_core::ubx;
use wartui_proto::link::SdFormatOutcome;
use wartui_proto::plan::{PlanSettings, Planner};

use super::size;
use crate::model::{TextLine, Tone};
use crate::settings::{Device, KeyName};

/// The wardrive esp row's note while it is on.
pub const WARDRIVE_ESP_OPEN: &str = "any phone in range can connect";

/// The notice when the format's confirm was replaced or dropped before its yes.
pub const FORMAT_STALE: &str = "SD card not formatted: that confirm has closed";

/// The notice when the link is down at the format's yes.
pub const SD_NOT_CONNECTED: &str = "the device is not connected, so it cannot format its SD card";

/// The notice when the link is down at an Apply, which leaves everything staged.
pub const NOT_APPLIED: &str = "the device is not connected, so nothing was applied";

/// The notice once the format is sent.
pub const FORMATTING: &str = "formatting the SD card…";

/// The notice when the format's confirm is canceled.
pub const NOT_FORMATTED: &str = "SD card not formatted";

/// Why the excluded list takes no change: the stored one could not be read.
pub const EXCLUDED_NOT_CHANGED: &str =
    "the excluded ssids could not be read: start a new list to change them";

/// Why a tab other than Settings runs nothing that applies the excluded list: the stored one could
/// not be read.
pub const EXCLUDED_UNREADABLE: &str =
    "the excluded ssids could not be read: start a new list in Settings";

/// What starting a new excluded list gives up. Each app asks the question in its title.
pub const NEW_EXCLUDED_CONFIRM: &str =
    "the networks you excluded before will be recorded until you add them again";

/// The notice when a new excluded list was not saved, so the locks stay.
pub const NEW_EXCLUDED_NOT_SAVED: &str = "new excluded list not saved";

/// When a saved change of wait for gps holds.
const WAIT_FOR_FIX_FROM: &str = "gps wait from the next scan";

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
    if let Some(on) = edit.wardrive_esp {
        text.push_str(if on {
            "; wardrive esp on sent to the device, so any phone in range can connect"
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
            let _ = write!(text, "; {WAIT_FOR_FIX_FROM}");
        }
        text.push_str("; saved");
        Tone::Ok
    } else {
        text.push_str("; not saved");
        Tone::Warning
    };
    TextLine::new(text, tone)
}

/// The notice once the phone's rows are saved with no device, or were `saved: false`: an Apply's,
/// and a phone row's failed save.
#[must_use]
pub fn saved(saved: bool) -> TextLine {
    if saved {
        TextLine::new("settings saved", Tone::Ok)
    } else {
        TextLine::new("settings not saved", Tone::Warning)
    }
}

/// The notice once a flip of wait for gps is saved, which the row cannot show: it holds from the
/// next scan.
#[must_use]
pub fn wait_for_fix_saved() -> TextLine {
    TextLine::new(WAIT_FOR_FIX_FROM, Tone::Hint)
}

/// The notice when an edit of the excluded list was not saved: `live` when a running engine took
/// it all the same. The list stays on the phone, where the engine drops its sightings; the device
/// never hears of it, so no notice says it was sent. A save that lands says nothing.
#[must_use]
pub fn excluded_not_saved(live: bool) -> TextLine {
    let text =
        if live { "excluded ssids in use for now; not saved" } else { "excluded ssids not saved" };
    TextLine::new(text, Tone::Warning)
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

/// The notice when `key` was not saved. A save that lands says nothing: the page shows the key.
#[must_use]
pub fn key_not_saved(key: KeyName) -> TextLine {
    TextLine::new(format!("{} not saved", key_label(key)), Tone::Warning)
}

/// A line for each of `faults`, in their order, saying what holds now or what to do. The device
/// remembered is one thing to an operator, so its first fault speaks for every part of it.
#[must_use]
pub fn faults(faults: &[Fault]) -> Vec<TextLine> {
    let mut device_said = false;
    let mut lines = Vec::with_capacity(faults.len());
    for &fault in faults {
        if fault.setting().names_device() && std::mem::replace(&mut device_said, true) {
            continue;
        }
        lines.push(TextLine::new(fault_text(fault), Tone::Warning));
    }
    lines
}

/// `fault` in words. Names no key as it is stored, and no value.
fn fault_text(fault: Fault) -> String {
    let setting = match fault {
        Fault::EntriesDropped(1) => {
            return "1 excluded ssid could not be used and was removed: check the list".to_owned();
        }
        Fault::EntriesDropped(dropped) => {
            return format!(
                "{dropped} excluded ssids could not be used and were removed: check the list"
            );
        }
        Fault::Reset(setting) | Fault::Unreadable(setting) => setting,
    };
    let key = |key| format!("{} could not be read: set it again", key_label(key));
    match setting {
        Setting::ExcludedSsids => {
            "excluded ssids could not be read: start a new list to scan again".to_owned()
        }
        Setting::DeviceRemember => "remember device could not be read: back to on".to_owned(),
        Setting::DeviceMac
        | Setting::DeviceSerial
        | Setting::DeviceBluetoothAddress
        | Setting::DeviceLink => {
            "the remembered device could not be read: connect to it again".to_owned()
        }
        Setting::GpsRate => {
            format!("gps update rate could not be read: back to {} Hz", ubx::DEFAULT_RATE_HZ)
        }
        Setting::GpsWaitForFix => "wait for gps could not be read: back to on".to_owned(),
        Setting::WdgwarsKey => key(KeyName::Wdgwars),
        Setting::WigleName => key(KeyName::WigleName),
        Setting::WigleToken => key(KeyName::WigleToken),
    }
}

/// The notice when the device arriving or going dropped a staged device row (`rows`) or closed
/// the format confirm (`format`), or `None` when it did neither.
#[must_use]
pub(crate) fn dropped(device: Device, rows: bool, format: bool) -> Option<String> {
    let what = match (rows, format) {
        (true, true) => {
            "wartui discarded the unsaved device settings and did not format the SD card"
        }
        (true, false) => "wartui discarded the unsaved device settings",
        (false, true) => "SD card not formatted",
        (false, false) => return None,
    };
    let why = match device {
        Device::Arrived => "the device connected",
        Device::Went => "the device disconnected",
    };
    Some(format!("{what}: {why}"))
}

/// The format confirm's question: `erase everything on the 29.7 GB card?`.
#[must_use]
pub fn format_confirm(card_mb: u32) -> String {
    format!("erase everything on the {} card?", size(card_mb))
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
    fn key_not_saved_names_key_when_save_fails() {
        for (key, said) in [
            (KeyName::Wdgwars, "WDGWars key not saved"),
            (KeyName::WigleName, "WiGLE name not saved"),
            (KeyName::WigleToken, "WiGLE token not saved"),
        ] {
            assert_eq!(key_not_saved(key), TextLine::new(said, Tone::Warning));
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
    fn applied_says_any_phone_can_connect_when_wardrive_esp_turns_on() {
        let edit = SettingsEdit { wardrive_esp: Some(true), ..SettingsEdit::default() };
        let applied =
            Applied { remember: None, wait_for_fix_moved: false, saved: Ok("x".to_owned()) };
        let said = "settings applied; wardrive esp on sent to the device, so any phone in range \
                    can connect; saved";
        assert_eq!(super::applied(&edit, &applied), TextLine::new(said, Tone::Ok));
    }

    #[test]
    fn excluded_not_saved_never_names_device_when_save_fails() {
        let warning = |text| TextLine::new(text, Tone::Warning);
        assert_eq!(excluded_not_saved(true), warning("excluded ssids in use for now; not saved"));
        assert_eq!(excluded_not_saved(false), warning("excluded ssids not saved"));
    }

    #[test]
    fn format_confirm_asks_to_erase_card_when_card_has_a_size() {
        for (card_mb, said) in [
            (30_413, "erase everything on the 29.7 GB card?"),
            (512, "erase everything on the 512 MB card?"),
        ] {
            let line = format_confirm(card_mb);
            assert_eq!(line, said);
            assert_eq!(crate::wording::jargon_in(&line), None, "{line}");
        }
    }

    #[test]
    fn faults_name_setting_and_what_to_do_when_it_could_not_be_used() {
        let device = "the remembered device could not be read: connect to it again";
        for (fault, said) in [
            (
                Fault::Unreadable(Setting::ExcludedSsids),
                "excluded ssids could not be read: start a new list to scan again",
            ),
            (
                Fault::EntriesDropped(1),
                "1 excluded ssid could not be used and was removed: check the list",
            ),
            (
                Fault::EntriesDropped(2),
                "2 excluded ssids could not be used and were removed: check the list",
            ),
            (Fault::Unreadable(Setting::WdgwarsKey), "WDGWars key could not be read: set it again"),
            (Fault::Unreadable(Setting::WigleName), "WiGLE name could not be read: set it again"),
            (Fault::Unreadable(Setting::WigleToken), "WiGLE token could not be read: set it again"),
            (
                Fault::Reset(Setting::DeviceRemember),
                "remember device could not be read: back to on",
            ),
            (Fault::Reset(Setting::GpsWaitForFix), "wait for gps could not be read: back to on"),
            (Fault::Reset(Setting::GpsRate), "gps update rate could not be read: back to 5 Hz"),
            (Fault::Reset(Setting::DeviceMac), device),
            (Fault::Reset(Setting::DeviceSerial), device),
            (Fault::Reset(Setting::DeviceBluetoothAddress), device),
            (Fault::Reset(Setting::DeviceLink), device),
        ] {
            assert_eq!(faults(&[fault]), [TextLine::new(said, Tone::Warning)], "{fault:?}");
            assert_eq!(crate::wording::jargon_in(said), None, "{said}");
            let stored = fault.setting().key();
            assert!(!said.contains(stored), "{said} spells {stored} as it is stored");
        }
        // What the lines say holds is what does.
        assert!(wartui_app::settings::Gps::default().waits_for_fix());
        assert!(wartui_app::settings::Bridge::default().memory().is_enabled());
    }

    #[test]
    fn faults_say_device_once_when_several_parts_of_it_failed() {
        let lines = faults(&[
            Fault::Reset(Setting::DeviceMac),
            Fault::Reset(Setting::DeviceSerial),
            Fault::Reset(Setting::DeviceLink),
            Fault::Reset(Setting::GpsWaitForFix),
        ]);
        let lines: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(
            lines,
            [
                "the remembered device could not be read: connect to it again",
                "wait for gps could not be read: back to on"
            ]
        );
    }

    #[test]
    fn wording_never_says_jargon_when_device_is_not_connected() {
        for text in [NOT_APPLIED, SD_NOT_CONNECTED] {
            assert_eq!(crate::wording::jargon_in(text), None, "{text}");
        }
    }

    #[test]
    fn wording_never_says_jargon_when_excluded_list_is_unreadable() {
        for text in [
            EXCLUDED_NOT_CHANGED,
            EXCLUDED_UNREADABLE,
            NEW_EXCLUDED_CONFIRM,
            NEW_EXCLUDED_NOT_SAVED,
        ] {
            assert_eq!(crate::wording::jargon_in(text), None, "{text}");
        }
    }

    #[test]
    fn saved_says_whether_settings_saved() {
        assert_eq!(saved(true), TextLine::new("settings saved", Tone::Ok));
        assert_eq!(saved(false), TextLine::new("settings not saved", Tone::Warning));
    }
}
