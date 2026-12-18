//! The Settings tab's wording: each row's value and lock, an SSID's refusal, an apply's notice, a
//! key's and the excluded list's failed save, and the SD card's format.
//!
//! The values, locks and apply notice keep the Pager's words (`crates/wartui-pager/src/wording.rs`)
//! and the format's outcome keeps the terminal's, so an operator who knows one reads the other. The
//! format's confirm asks a question, which the phone's confirm sheet answers with its buttons. The
//! rows' labels are the phone's own, from its string resources.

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
    fn saved_says_whether_settings_saved() {
        assert_eq!(saved(true), TextLine::new("settings saved", Tone::Ok));
        assert_eq!(saved(false), TextLine::new("settings not saved", Tone::Warning));
    }
}
