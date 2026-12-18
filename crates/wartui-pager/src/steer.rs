//! What an [`Effect`] asks of a running capture, done through its `Controls`, with the notice
//! saying what happened. Tests build `Controls::new(tx, settings, Vec::new())` and read what
//! arrives on the other end, so every interaction is checked without a session.
//!
//! **What reaches the device is checked again as it goes.** A power-cycle confirmed after the link
//! dropped is refused, since the transport holds commands while it reconnects and would cut the
//! node whenever the device came back. A settings screen whose apply finds the engine busy stays
//! open with its edits, as the terminal's does.
//!
//! **The `screen`, `territories` and `streets` rows go in force with an apply, saved or not**, as
//! the terminal's rows do. Every apply carries all three, so one that failed to save is saved by
//! the next. The notice names each only when it moved. What is in force is `UiState::pager_screen`,
//! which the loop hands to `crate::awake`, `UiState::pager_territories`, which the next Map reads,
//! and `UiState::pager_streets`, which the loop's streets follow at once, deleting the saved ones
//! as it turns off.

use wartui_app::session::Controls;
use wartui_app::settings::form::Form;
use wartui_app::settings::{Busy, SettingsEdit};
use wartui_app::view::View;
use wartui_core::engine::{Command, Snapshot};

use crate::ui::{Effect, MENU_SETTINGS, Screen, UiState};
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
                territories: ui.pager_territories,
                streets: ui.pager_streets,
                form: Box::new(form),
                cursor: 0,
            };
        }
        Effect::Apply => {
            let Screen::Settings { screen, territories, streets, form, .. } = &ui.screen else {
                return;
            };
            let (screen, territories, streets) = (*screen, *territories, *streets);
            let edit = SettingsEdit {
                pager_screen: Some(screen),
                pager_territories: Some(territories),
                pager_streets: Some(streets),
                ..form.edit()
            };
            match controls.apply(&edit, snapshot) {
                Ok(applied) => {
                    let moved = (screen != ui.pager_screen).then_some(screen);
                    let shown = (territories != ui.pager_territories).then_some(territories);
                    let drawn = (streets != ui.pager_streets).then_some(streets);
                    ui.pager_screen = screen;
                    ui.pager_territories = territories;
                    ui.pager_streets = streets;
                    ui.screen = Screen::Menu { cursor: MENU_SETTINGS };
                    ui.say(wording::applied(&edit, moved, shown, drawn, &applied), now);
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
        | Effect::StopCapture
        | Effect::OpenHomeMap
        | Effect::CloseHomeMap
        | Effect::Quit => {}
    }
}
