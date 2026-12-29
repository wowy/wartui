//! What an [`Effect`] asks of a running capture, done through its `Controls`, with the notice
//! saying what happened. Tests build `Controls::new(tx, settings, Vec::new())` and read what
//! arrives on the other end, so every interaction is checked without a session.
//!
//! **What reaches the device is checked again as it goes.** A power-cycle confirmed after the link
//! dropped is refused, since the transport holds commands while it reconnects and would cut the
//! node whenever the device came back. A settings screen whose apply finds the engine busy stays
//! open with its edits, as the terminal's does. A capture with no device has no link up, so it is
//! refused there too.
//!
//! **The `screen`, `territories`, `streets`, `map refresh`, `offline radius` and `saved streets`
//! rows go in force with an apply, saved or not**, as the terminal's rows do. Every apply carries
//! them all, so one that failed to save is saved by the next. What is in force is
//! `UiState::pager_screen`, which the loop hands to `crate::awake`, `UiState::pager_territories`,
//! which the next Map reads, `UiState::pager_streets`, which the loop's streets follow at once,
//! deleting the saved ones as it turns off, `UiState::pager_map_refresh`, which paces a Map's
//! redraws (`crate::pace`) and the reads of Map on Home's receiver, `UiState::pager_keep_radius`,
//! which the next keep for offline reads, and `UiState::pager_saved_streets`, which the loop's
//! streets follow at once, trimming the saved ones as it shrinks.
//!
//! **The `Pager Wi-Fi` and `Pager Bluetooth` rows are saved by an apply, and change nothing in the
//! running capture.** The next capture's start reads them from the saved settings, so each row
//! opens on the saved value.
//!
//! **Home's Settings saves the Pager's own rows with no capture** ([`open_own`], [`save_own`]), by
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
use wartui_app::settings::{Busy, Config, PagerRows, Settings, SettingsEdit};
use wartui_app::view::View;
use wartui_core::engine::{Command, Snapshot};
use wartui_core::record::HostLink;

use crate::ui::{Effect, HomeItem, MENU_SETTINGS, Screen, Tone, UiState};
use crate::wording;

/// Do what `effect` asks of the capture `controls` steer, whose latest snapshot is `snapshot` and
/// which runs `over` this. An effect that asks nothing of the capture is the loop's, and does
/// nothing here.
pub fn steer(
    ui: &mut UiState,
    effect: Effect,
    controls: &Controls,
    snapshot: &Snapshot,
    over: HostLink,
) {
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
            let view = View::of(snapshot, over);
            let form = Form::open(&view, controls.settings());
            let saved = controls.settings().saved().pager;
            ui.screen = Screen::Settings {
                screen: ui.pager_screen,
                territories: ui.pager_territories,
                streets: ui.pager_streets,
                map_refresh: ui.pager_map_refresh,
                saved_streets: ui.pager_saved_streets,
                keep_radius: ui.pager_keep_radius,
                wifi: saved.wifi(),
                bluetooth: saved.bluetooth(),
                form: Some(Box::new(form)),
                cursor: 0,
            };
        }
        Effect::Apply => {
            let Screen::Settings {
                screen,
                territories,
                streets,
                map_refresh,
                saved_streets,
                keep_radius,
                wifi,
                bluetooth,
                form: Some(form),
                ..
            } = &ui.screen
            else {
                return;
            };
            let (screen, territories, streets, map_refresh, saved_streets, keep_radius) =
                (*screen, *territories, *streets, *map_refresh, *saved_streets, *keep_radius);
            let edit = SettingsEdit {
                pager_screen: Some(screen),
                pager_territories: Some(territories),
                pager_streets: Some(streets),
                pager_map_refresh: Some(map_refresh),
                pager_saved_streets: Some(saved_streets),
                pager_keep_radius: Some(keep_radius),
                pager_wifi: Some(*wifi),
                pager_bluetooth: Some(*bluetooth),
                ..form.edit()
            };
            match controls.apply(&edit, snapshot) {
                Ok(applied) => {
                    ui.pager_screen = screen;
                    ui.pager_territories = territories;
                    ui.pager_streets = streets;
                    ui.pager_map_refresh = map_refresh;
                    ui.pager_saved_streets = saved_streets;
                    ui.pager_keep_radius = keep_radius;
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
        | Effect::OpenLicenses
        | Effect::StopCapture
        | Effect::OpenHomeMap
        | Effect::CloseHomeMap
        | Effect::OpenKeep
        | Effect::StartKeep
        | Effect::CancelKeep
        | Effect::OpenKeptAreas
        | Effect::RemoveArea(_)
        | Effect::Quit => {}
    }
}

/// Open the Pager's own settings from Home, with no capture: `screen`, `territories`, `streets`,
/// `map refresh`, `offline radius` and `saved streets` as in force, `Pager Wi-Fi` and
/// `Pager Bluetooth` as `saved` has them.
pub fn open_own(ui: &mut UiState, saved: &Config) {
    ui.notice = None;
    ui.screen = Screen::Settings {
        screen: ui.pager_screen,
        territories: ui.pager_territories,
        streets: ui.pager_streets,
        map_refresh: ui.pager_map_refresh,
        saved_streets: ui.pager_saved_streets,
        keep_radius: ui.pager_keep_radius,
        wifi: saved.pager.wifi(),
        bluetooth: saved.pager.bluetooth(),
        form: None,
        cursor: 0,
    };
}

/// Save the Pager's own settings opened from Home through `settings`, put `screen`, `territories`,
/// `streets`, `map refresh`, `offline radius` and `saved streets` in force, saved or not, and go
/// back to Home on Settings, saying whether they were saved: as done when the save lands, and as a
/// warning when it does not. Nothing when that screen is not up.
pub fn save_own(ui: &mut UiState, settings: &Settings) {
    let Screen::Settings {
        screen,
        territories,
        streets,
        map_refresh,
        saved_streets,
        keep_radius,
        wifi,
        bluetooth,
        form: None,
        ..
    } = &ui.screen
    else {
        return;
    };
    let rows = PagerRows {
        screen: *screen,
        territories: *territories,
        streets: *streets,
        map_refresh: *map_refresh,
        saved_streets: *saved_streets,
        keep_radius: *keep_radius,
        wifi: *wifi,
        bluetooth: *bluetooth,
    };
    // The error is not shown or logged (the module's `//!`).
    let saved = settings.save_pager(rows).is_ok();
    ui.pager_screen = rows.screen;
    ui.pager_territories = rows.territories;
    ui.pager_streets = rows.streets;
    ui.pager_map_refresh = rows.map_refresh;
    ui.pager_saved_streets = rows.saved_streets;
    ui.pager_keep_radius = rows.keep_radius;
    ui.screen = Screen::Home { cursor: HomeItem::Settings };
    say_saved(ui, saved, false, None);
}

/// Say either Settings' notice at `now`: as done when the save landed, else as a warning.
fn say_saved(ui: &mut UiState, saved: bool, esp_opened: bool, now: Option<i64>) {
    let tone = if saved { Tone::Ok } else { Tone::Warning };
    ui.say_in(wording::settings_notice(saved, esp_opened), now, tone);
}
