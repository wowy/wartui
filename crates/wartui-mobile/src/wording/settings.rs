//! The Settings tab's wording: each row's value and lock, an SSID's refusal, an apply's notice, a
//! key's save and the SD card's format.
//!
//! The values, locks and apply notice keep the Pager's words (`crates/wartui-pager/src/wording.rs`)
//! and the format keeps the terminal's, so an operator who knows one reads the other. The rows'
//! labels are the phone's own, from its string resources.

use std::fmt::Write as _;

use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::settings::{Applied, SaveError, SettingsEdit, SsidRefusal};
use wartui_core::engine::sd_formatted_text;
use wartui_proto::link::SdFormatOutcome;
use wartui_proto::plan::{PlanSettings, Planner};

use super::size;
use crate::model::{TextLine, Tone};
use crate::settings::{Device, KeyName};

/// The wardrive esp row's note while it is on.
pub const WARDRIVE_ESP_OPEN: &str = "open to any phone in range";

/// The notice when the excluded list went in force and the engine took nothing after it.
pub const LIST_ONLY: &str =
    "excluded ssids applied; the rest stays staged until the device takes commands";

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

/// The notice once `edit` is in force: the excluded list's length when it went first
/// (`excluded`), what went to the device, and where it was saved or why it was not.
#[must_use]
pub fn applied(edit: &SettingsEdit, applied: &Applied, excluded: Option<usize>) -> TextLine {
    let mut text = String::new();
    // Writing into a `String` cannot fail.
    if let Some(n) = excluded {
        let _ = write!(text, "excluded ssids: {n}; ");
    }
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
    let tone = match &applied.saved {
        Ok(place) => {
            // The row lives only in the store, so it changes nothing unless the save lands.
            if applied.wait_for_fix_moved {
                text.push_str("; gps wait from the next scan");
            }
            let _ = write!(text, "; saved to {place}");
            Tone::Ok
        }
        Err(error) => {
            text.push_str(&unsaved(error));
            Tone::Warning
        }
    };
    TextLine::new(text, tone)
}

/// The notice once the phone's rows are saved with no device: where, or why not.
#[must_use]
pub fn saved(saved: &Result<String, SaveError>) -> TextLine {
    match saved {
        Ok(place) => TextLine::new(format!("settings saved to {place}"), Tone::Ok),
        Err(error) => TextLine::new(format!("settings not saved{}", unsaved(error)), Tone::Warning),
    }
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

/// The notice once `key` is saved, `cleared` when it was saved empty: where, or why not.
#[must_use]
pub fn key_saved(key: KeyName, cleared: bool, saved: &Result<String, SaveError>) -> TextLine {
    let label = key_label(key);
    match saved {
        Ok(place) if cleared => {
            TextLine::new(format!("{label} cleared, saved to {place}"), Tone::Ok)
        }
        Ok(place) => TextLine::new(format!("{label} saved to {place}"), Tone::Ok),
        Err(error) => TextLine::new(format!("{label} not saved{}", unsaved(error)), Tone::Warning),
    }
}

/// The notice suffix saying why nothing was saved.
#[must_use]
pub fn unsaved(error: &SaveError) -> String {
    match error {
        SaveError::Nowhere => "; nowhere to save them".to_owned(),
        SaveError::Invalid(_) | SaveError::Store(_) => format!("; could not save: {error}"),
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

    #[test]
    fn key_saved_names_key_and_place_when_saved() {
        let saved = Ok("wartui.toml".to_owned());
        for (key, said) in [
            (KeyName::Wdgwars, "WDGWars key saved to wartui.toml"),
            (KeyName::WigleName, "WiGLE name saved to wartui.toml"),
            (KeyName::WigleToken, "WiGLE token saved to wartui.toml"),
        ] {
            assert_eq!(key_saved(key, false, &saved), TextLine::new(said, Tone::Ok));
        }
    }

    #[test]
    fn key_saved_says_cleared_when_key_is_saved_empty() {
        let saved = Ok("wartui.toml".to_owned());
        let line = key_saved(KeyName::Wdgwars, true, &saved);
        assert_eq!(line, TextLine::new("WDGWars key cleared, saved to wartui.toml", Tone::Ok));
    }

    #[test]
    fn key_saved_warns_why_when_save_fails() {
        let nowhere = key_saved(KeyName::WigleToken, false, &Err(SaveError::Nowhere));
        let said = "WiGLE token not saved; nowhere to save them";
        assert_eq!(nowhere, TextLine::new(said, Tone::Warning));

        let full = Err(SaveError::Store(std::io::Error::other("the keychain is locked")));
        let refused = key_saved(KeyName::Wdgwars, true, &full);
        let said = "WDGWars key not saved; could not save: the keychain is locked";
        assert_eq!(refused, TextLine::new(said, Tone::Warning));
    }
}
