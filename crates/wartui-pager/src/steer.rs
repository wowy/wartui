//! What an [`Effect`] asks of a running capture, done through its `Controls`, with the notice
//! saying what happened. Tests build `Controls::new(tx, settings, Vec::new())` and read what
//! arrives on the other end, so every interaction is checked without a session.
//!
//! **What reaches the device is checked again as it goes.** A power-cycle confirmed after the link
//! dropped is refused, since the transport holds commands while it reconnects and would cut the
//! node whenever the device came back. A settings screen whose apply finds the engine busy stays
//! open with its edits, as the terminal's does.
//!
//! **The `screen` row goes in force with an apply, saved or not**, as the terminal's rows do. Every
//! apply carries it, so one that failed to save is saved by the next. What is in force is
//! `UiState::pager_screen`, which the loop hands to `crate::awake`.
//!
//! **The `6 GHz Wi-Fi` row is saved by an apply, and changes nothing in the running capture.** The
//! next capture's start reads it from the saved settings, so the row opens on the saved value.
//!
//! **Home's Settings saves the Pager's two rows with no capture** ([`open_own`], [`save_own`]), by
//! the same rules. A save there has no device to tell, so it never finds the engine busy.
//!
//! **Either Settings' notice says only whether the settings were applied and saved**
//! ([`wording::settings_notice`]). The operator has just set each row, so naming them again says
//! nothing new, and a line that lists them runs past the Pager's width. The one exception is an
//! apply that turns wardrive esp on: the service lets any nearby phone take the device's Bluetooth
//! connection, so the line says what it costs, as the terminal's settings do. The save's error is
//! neither shown nor logged, since a toml error can quote a key.

use wartui_app::session::Controls;
use wartui_app::settings::form::Form;
use wartui_app::settings::{Busy, Config, Settings, SettingsEdit};
use wartui_app::view::View;
use wartui_core::engine::{Command, Snapshot};

use crate::ui::{Effect, HomeItem, MENU_SETTINGS, Screen, Tone, UiState};
use crate::wording;

/// Do what `effect` asks of the capture `controls` steer, whose latest snapshot is `snapshot`.
/// An effect that asks nothing of the capture is the loop's, and does nothing here.
pub fn steer(ui: &mut UiState, effect: Effect, controls: &Controls, snapshot: &Snapshot) {
    let now = Some(snapshot.now_ms);
    match effect {
        Effect::ShowSky(visible) => controls.show_sky(visible),
        Effect::StartWithoutFix => {
            if controls.command(Command::StartWithoutFix).is_err() {
                ui.say(wording::ENGINE_BUSY.to_owned(), now);
            }
        }
        Effect::OpenSettings => {
            ui.notice = None;
            let view = View::of(snapshot, controls.settings().link().unwrap_or_default());
            let form = Form::open(&view, controls.settings());
            ui.screen = Screen::Settings {
                screen: ui.pager_screen,
                wifi_6ghz: controls.settings().saved().pager.wifi_6ghz(),
                form: Some(Box::new(form)),
                cursor: 0,
            };
        }
        Effect::Apply => {
            let Screen::Settings { screen, wifi_6ghz, form: Some(form), .. } = &ui.screen else {
                return;
            };
            let (screen, wifi_6ghz) = (*screen, *wifi_6ghz);
            let edit = SettingsEdit {
                pager_screen: Some(screen),
                pager_wifi_6ghz: Some(wifi_6ghz),
                ..form.edit()
            };
            match controls.apply(&edit, snapshot) {
                Ok(applied) => {
                    ui.pager_screen = screen;
                    ui.screen = Screen::Menu { cursor: MENU_SETTINGS };
                    // The error is not shown or logged (the module's `//!`).
                    let esp_opened = edit.wardrive_esp == Some(true);
                    say_saved(ui, applied.saved.is_ok(), esp_opened, now);
                }
                // The screen stays open with its edits, for another A.
                Err(Busy) => ui.say(wording::ENGINE_BUSY.to_owned(), now),
            }
        }
        Effect::PowerCycle { slot, label } => {
            // The link may have dropped while the confirm was open.
            if !snapshot.link_up {
                ui.say(wording::NOT_CONNECTED.to_owned(), now);
                return;
            }
            let said = match controls.command(Command::PowerCycle { slot }) {
                Ok(()) => format!("power-cycling {label}"),
                Err(Busy) => wording::ENGINE_BUSY.to_owned(),
            };
            ui.say(said, now);
        }
        Effect::None
        | Effect::Redraw
        | Effect::SaveLink(_)
        | Effect::Pair
        | Effect::PairAgain(_)
        | Effect::StartCapture { .. }
        | Effect::CancelConnect
        | Effect::Home
        | Effect::OpenCaptures { .. }
        | Effect::Upload(_)
        | Effect::SendUpload
        | Effect::CancelUpload
        | Effect::StopUpload
        | Effect::Export(_)
        | Effect::Delete { .. }
        | Effect::OpenOwnSettings
        | Effect::SaveOwnSettings
        | Effect::StopCapture
        | Effect::Quit => {}
    }
}

/// Open the Pager's own settings from Home, with no capture: `screen` as in force, `6 GHz Wi-Fi`
/// as `saved` has it.
pub fn open_own(ui: &mut UiState, saved: &Config) {
    ui.notice = None;
    ui.screen = Screen::Settings {
        screen: ui.pager_screen,
        wifi_6ghz: saved.pager.wifi_6ghz(),
        form: None,
        cursor: 0,
    };
}

/// Save the Pager's own settings opened from Home through `settings`, put `screen` in force, saved
/// or not, and go back to Home on Settings, saying whether they were saved: as done when the save
/// lands, and as a warning when it does not. Nothing when that screen is not up.
pub fn save_own(ui: &mut UiState, settings: &Settings) {
    let Screen::Settings { screen, wifi_6ghz, form: None, .. } = &ui.screen else { return };
    let (screen, wifi_6ghz) = (*screen, *wifi_6ghz);
    // The error is not shown or logged (the module's `//!`).
    let saved = settings.save_pager(screen, wifi_6ghz).is_ok();
    ui.pager_screen = screen;
    ui.screen = Screen::Home { cursor: HomeItem::Settings };
    say_saved(ui, saved, false, None);
}

/// Say either Settings' notice at `now`: as done when the save landed, else as a warning.
fn say_saved(ui: &mut UiState, saved: bool, esp_opened: bool, now: Option<i64>) {
    let tone = if saved { Tone::Ok } else { Tone::Warning };
    ui.say_in(wording::settings_notice(saved, esp_opened), now, tone);
}
