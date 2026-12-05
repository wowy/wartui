//! What each button does on each screen.

mod common;

use common::{fleet_of, view};
use pagerctl::Buttons;
use wartui_app::view::View;
use wartui_pager::fonts::Fonts;
use wartui_pager::screen::{self, Item};
use wartui_pager::ui::{Effect, Screen, UiState};
use wartui_proto::bus::NodeBoard;

/// Seven nodes, in slots A1 to A7: `N1` to `N7` on the carrier.
fn seven() -> View {
    view(&fleet_of(7, NodeBoard::Carrier14))
}

/// Fourteen nodes, both rows full.
fn fourteen() -> View {
    view(&fleet_of(14, NodeBoard::Carrier14))
}

/// `ui` after `buttons`, and the last effect.
fn press(ui: &mut UiState, buttons: &[Buttons], view: Option<&View>) -> Effect {
    buttons.iter().fold(Effect::None, |_, &button| ui.on_button(button, view))
}

#[test]
fn ui_state_starts_capture_when_a_is_pressed_on_start() {
    let mut ui = UiState::new();
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture);
    assert_eq!(ui.screen, Screen::Fleet { selected: 0 });
}

#[test]
fn ui_state_quits_when_a_is_pressed_on_exit() {
    let mut ui = UiState::new();
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Quit);
}

#[test]
fn ui_state_keeps_home_cursor_in_menu_when_moved_past_either_end() {
    let mut ui = UiState::new();
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::None);
    press(&mut ui, &[Buttons::DOWN, Buttons::DOWN], None);
    assert_eq!(ui.screen, Screen::Home { cursor: 1 });
}

#[test]
fn ui_state_ignores_b_when_home_is_up() {
    let mut ui = UiState::new();
    assert_eq!(ui.on_button(Buttons::B, None), Effect::None);
    assert_eq!(ui.screen, Screen::Home { cursor: 0 });
}

#[test]
fn ui_state_returns_home_with_notice_when_capture_is_refused() {
    let mut ui = UiState::new();
    ui.on_button(Buttons::A, None);
    ui.refused("the file exists".to_owned());
    assert_eq!(ui.screen, Screen::Home { cursor: 0 });
    assert_eq!(ui.notice.as_deref(), Some("the file exists"));
    // Starting again clears it.
    ui.on_button(Buttons::A, None);
    assert_eq!(ui.notice, None);
}

#[test]
fn ui_state_ignores_power_when_any_screen_is_up() {
    let view = seven();
    for screen in [
        Screen::Home { cursor: 0 },
        Screen::Fleet { selected: 0 },
        Screen::Node { index: 0 },
        Screen::Menu { cursor: 0 },
        Screen::Gps,
        Screen::Faults { scroll: 0 },
        Screen::Stopping,
    ] {
        let mut ui = UiState::at(screen.clone());
        assert_eq!(ui.on_button(Buttons::POWER, Some(&view)), Effect::None, "{screen:?}");
        assert_eq!(ui.screen, screen);
    }
}

#[test]
fn ui_state_opens_node_when_a_is_pressed_on_fleet() {
    let view = seven();
    let mut ui = UiState::at(Screen::Fleet { selected: 3 });
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Node { index: 3 });
}

#[test]
fn ui_state_does_nothing_when_a_is_pressed_on_empty_fleet() {
    let empty = view(&fleet_of(0, NodeBoard::Carrier14));
    let mut ui = UiState::at(Screen::Fleet { selected: 0 });
    assert_eq!(ui.on_button(Buttons::A, Some(&empty)), Effect::None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::RIGHT, Some(&empty)), Effect::None);
    assert_eq!(ui.screen, Screen::Fleet { selected: 0 });
}

#[test]
fn ui_state_opens_first_node_when_selected_slot_is_empty() {
    // Seven nodes fill bus A only, so B1 holds none.
    let view = seven();
    let mut ui = UiState::at(Screen::Fleet { selected: 7 });
    ui.on_button(Buttons::A, Some(&view));
    assert_eq!(ui.screen, Screen::Node { index: 0 });
}

#[test]
fn ui_state_moves_selection_along_row_when_left_or_right_is_pressed() {
    let view = seven();
    let mut ui = UiState::at(Screen::Fleet { selected: 0 });
    press(&mut ui, &[Buttons::RIGHT, Buttons::RIGHT], Some(&view));
    assert_eq!(ui.screen, Screen::Fleet { selected: 2 });
    press(&mut ui, &[Buttons::LEFT], Some(&view));
    assert_eq!(ui.screen, Screen::Fleet { selected: 1 });
    // The row's end holds it.
    press(&mut ui, &[Buttons::RIGHT; 10], Some(&view));
    assert_eq!(ui.screen, Screen::Fleet { selected: 6 });
}

#[test]
fn ui_state_moves_selection_between_rows_when_up_or_down_is_pressed() {
    let view = fourteen();
    let mut ui = UiState::at(Screen::Fleet { selected: 3 });
    assert_eq!(ui.on_button(Buttons::DOWN, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Fleet { selected: 10 });
    ui.on_button(Buttons::UP, Some(&view));
    assert_eq!(ui.screen, Screen::Fleet { selected: 3 });
}

#[test]
fn ui_state_keeps_selection_when_other_row_is_empty() {
    let view = seven();
    let mut ui = UiState::at(Screen::Fleet { selected: 3 });
    assert_eq!(ui.on_button(Buttons::DOWN, Some(&view)), Effect::None);
    assert_eq!(ui.screen, Screen::Fleet { selected: 3 });
}

#[test]
fn ui_state_moves_to_neighbor_node_when_up_or_down_is_pressed_on_node() {
    let view = seven();
    let mut ui = UiState::at(Screen::Node { index: 3 });
    ui.on_button(Buttons::DOWN, Some(&view));
    assert_eq!(ui.screen, Screen::Node { index: 4 });
    press(&mut ui, &[Buttons::UP, Buttons::UP], Some(&view));
    assert_eq!(ui.screen, Screen::Node { index: 2 });
    // The first node holds it.
    press(&mut ui, &[Buttons::UP; 5], Some(&view));
    assert_eq!(ui.screen, Screen::Node { index: 0 });
}

#[test]
fn ui_state_returns_to_node_tile_when_b_is_pressed_on_node() {
    let view = seven();
    let mut ui = UiState::at(Screen::Fleet { selected: 0 });
    press(&mut ui, &[Buttons::A, Buttons::DOWN, Buttons::DOWN], Some(&view));
    assert_eq!(ui.on_button(Buttons::B, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Fleet { selected: 2 });
}

#[test]
fn ui_state_opens_menu_when_b_is_pressed_on_fleet() {
    let view = seven();
    let mut ui = UiState::at(Screen::Fleet { selected: 4 });
    assert_eq!(ui.on_button(Buttons::B, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Menu { cursor: 0 });
}

#[test]
fn ui_state_keeps_fleet_selection_when_b_is_pressed_on_menu() {
    let view = seven();
    let mut ui = UiState::at(Screen::Fleet { selected: 4 });
    press(&mut ui, &[Buttons::B, Buttons::DOWN], Some(&view));
    assert_eq!(ui.on_button(Buttons::B, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Fleet { selected: 4 });
}

#[test]
fn ui_state_shows_sky_when_gps_is_picked_and_hides_it_when_b_is_pressed() {
    let view = seven();
    let mut ui = UiState::at(Screen::Menu { cursor: 0 });
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::ShowSky(true));
    assert_eq!(ui.screen, Screen::Gps);
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, Some(&view)), Effect::ShowSky(false));
    assert_eq!(ui.screen, Screen::Menu { cursor: 0 });
}

#[test]
fn ui_state_opens_faults_when_picked_and_returns_to_menu_when_b_is_pressed() {
    let view = seven();
    let mut ui = UiState::at(Screen::Menu { cursor: 0 });
    press(&mut ui, &[Buttons::DOWN], Some(&view));
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Faults { scroll: 0 });
    assert_eq!(ui.on_button(Buttons::B, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Menu { cursor: 1 });
}

#[test]
fn ui_state_scrolls_faults_only_as_far_as_last_entry_when_down_is_pressed() {
    let view = common::longest_view();
    let entries = view.faults.len() + view.notes.len();
    let mut ui = UiState::at(Screen::Faults { scroll: 0 });
    press(&mut ui, &vec![Buttons::DOWN; entries + 5], Some(&view));
    assert_eq!(ui.screen, Screen::Faults { scroll: entries - 1 });
    assert_eq!(ui.on_button(Buttons::DOWN, Some(&view)), Effect::None);
    ui.on_button(Buttons::UP, Some(&view));
    assert_eq!(ui.screen, Screen::Faults { scroll: entries - 2 });
}

#[test]
fn ui_state_scrolls_faults_back_one_shown_entry_when_list_shrank() {
    let longest = common::longest_view();
    let twelve = View { faults: longest.faults[..12].to_vec(), notes: Vec::new(), ..longest };
    let three = View { faults: twelve.faults[..3].to_vec(), ..twelve.clone() };
    let mut ui = UiState::at(Screen::Faults { scroll: 0 });
    press(&mut ui, &[Buttons::DOWN; 9], Some(&twelve));
    let place = |ui: &UiState, view: &View| {
        let fonts = Fonts::load().expect("the atlas");
        let frame = screen::draw(ui, Some(view), &fonts);
        frame.items.into_iter().find_map(|item| match item {
            Item::Text { text, .. } if text.contains(" of ") => Some(text),
            _ => None,
        })
    };
    assert_eq!(place(&ui, &twelve).as_deref(), Some("10 of 12"));
    // The screen clamps a stale scroll to the last entry, so one UP leaves it.
    assert_eq!(place(&ui, &three).as_deref(), Some("3 of 3"));
    assert_eq!(ui.on_button(Buttons::UP, Some(&three)), Effect::Redraw);
    assert_eq!(place(&ui, &three).as_deref(), Some("2 of 3"));
}

#[test]
fn ui_state_stops_capture_when_stop_is_picked() {
    let view = seven();
    let mut ui = UiState::at(Screen::Menu { cursor: 0 });
    press(&mut ui, &[Buttons::DOWN; 4], Some(&view));
    assert_eq!(ui.screen, Screen::Menu { cursor: 2 });
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::StopCapture);
}
