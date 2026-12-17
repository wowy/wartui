//! What each button does on each screen, and what reaches the capture through `steer`: each test
//! that steers builds `Controls::new(tx, settings, Vec::new())` and reads what arrives on `rx`.

use crate::common;

use std::path::PathBuf;
use std::sync::Arc;

use crate::common::{every_pair_failure, every_pair_step, fleet_of, paired, view};
use pagerctl::Buttons;
use tokio::sync::mpsc;
use wartui_app::capture::{CaptureRow, Exports, Uploads, started};
use wartui_app::ops::PairFailure;
use wartui_app::session::Controls;
use wartui_app::settings::form::{Form, Row};
use wartui_app::settings::{
    Config, Link, PagerScreen, PagerWifiMode, Settings, SettingsEdit, SettingsStore,
};
use wartui_app::view::View;
use wartui_bridge::remember::BridgeMemory;
use wartui_core::engine::{Command, NO_CARRIER, PowerAnswer, Snapshot};
use wartui_core::store::UploadSite;
use wartui_desktop::config::ConfigFile;
use wartui_pager::capture::Summary;
use wartui_pager::fonts::Fonts;
use wartui_pager::screen::{self, Item};
use wartui_pager::steer::{self, steer};
use wartui_pager::ui::{
    ACTION_DELETE, Back, Borrow, CAPTURES_DELETE_BOTH, CAPTURES_DELETE_DBS,
    CAPTURES_DELETE_EXPORTS, CAPTURES_FIRST, Deleting, Effect, HomeItem, MENU_SETTINGS,
    MENU_UPLOAD, NOTICE_MS, OWN_ROWS, Page, PageStage, PairPage, ROWS, Screen, SettingsRow, Target,
    Tone, UiState, home_items, settings_rows,
};
use wartui_pager::wording;
use wartui_proto::bus::{NodeBoard, Slot};
use wartui_proto::fan::{FanDuty, FanStats};
use wartui_proto::link::PowerOutcome;
use wartui_proto::plan::{PlanSettings, Planner, SparseNodes};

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
fn ui_state_starts_wifi_capture_when_a_is_pressed_on_first_item() {
    let mut ui = UiState::new();
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture { bluetooth: false });
    assert_eq!(ui.screen, Screen::Connecting);
    ui.started();
    assert_eq!(ui.screen, Screen::Fleet { selected: 0 });
}

#[test]
fn ui_state_starts_wifi_bt_capture_when_a_is_pressed_on_second_item() {
    let mut ui = UiState::new();
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture { bluetooth: true });
    assert_eq!(ui.screen, Screen::Connecting);
}

#[test]
fn ui_state_goes_home_and_cancels_when_b_is_pressed_on_connecting() {
    let mut ui = UiState::at(Screen::Connecting);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::CancelConnect);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

#[test]
fn ui_state_quits_when_a_is_pressed_on_exit() {
    let mut ui = UiState::new();
    press(&mut ui, &[Buttons::DOWN; 4], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Exit });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Quit);
}

#[test]
fn ui_state_keeps_home_cursor_in_menu_when_moved_past_either_end() {
    let mut ui = UiState::new();
    press(&mut ui, &[Buttons::UP; 2], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Link });
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::None);
    press(&mut ui, &[Buttons::DOWN; 6], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Exit });
}

/// Home over Bluetooth.
fn over_bluetooth() -> UiState {
    let mut ui = UiState::new();
    ui.link = Link::Bluetooth;
    ui
}

/// The pairing screen of `ui`.
fn pair_page(ui: &UiState) -> &PairPage {
    let Screen::Pairing(page) = &ui.screen else { panic!("{:?}", ui.screen) };
    page
}

#[test]
fn home_offers_pairing_only_when_the_link_is_bluetooth() {
    use HomeItem::{Captures, Exit, Link as LinkRow, Pair, Settings, Wifi, WifiBluetooth};
    assert_eq!(home_items(Link::Usb), [LinkRow, Wifi, WifiBluetooth, Captures, Settings, Exit]);
    let bluetooth = [LinkRow, Pair, Wifi, WifiBluetooth, Captures, Settings, Exit];
    assert_eq!(home_items(Link::Bluetooth), bluetooth);
}

#[test]
fn ui_state_changes_and_saves_link_when_left_right_or_a_is_pressed_on_it() {
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Link });
    let presses = [
        (Buttons::RIGHT, Link::Bluetooth),
        (Buttons::LEFT, Link::Usb),
        (Buttons::A, Link::Bluetooth),
        (Buttons::A, Link::Usb),
    ];
    for (button, link) in presses {
        assert_eq!(ui.on_button(button, None), Effect::SaveLink(link), "{button:?}");
        assert_eq!(ui.link, link);
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Link }, "the cursor stays");
    }
}

#[test]
fn ui_state_keeps_link_when_left_or_right_is_pressed_on_another_item() {
    for &cursor in home_items(Link::Bluetooth).iter().filter(|item| **item != HomeItem::Link) {
        let mut ui = over_bluetooth();
        ui.screen = Screen::Home { cursor };
        assert_eq!(ui.on_button(Buttons::LEFT, None), Effect::None);
        assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::None);
        assert_eq!(ui.link, Link::Bluetooth);
    }
}

#[test]
fn ui_state_starts_capture_from_one_press_when_home_is_up_over_bluetooth() {
    let mut ui = over_bluetooth();
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture { bluetooth: false });
}

#[test]
fn ui_state_readies_the_adapter_when_pair_device_is_picked() {
    let mut ui = over_bluetooth();
    press(&mut ui, &[Buttons::UP], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Pair });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Pair);
    assert_eq!(ui.screen, Screen::Readying(Borrow::Bluetooth));
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::CancelConnect);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

#[test]
fn ui_state_cancels_pairing_when_b_is_pressed_while_it_runs() {
    let mut ui = UiState::at(Screen::Pairing(PairPage::default()));
    for step in every_pair_step() {
        ui.pair_step(&step);
    }
    assert_eq!(pair_page(&ui).steps.len(), every_pair_step().len());
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::CancelConnect);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

#[test]
fn ui_state_goes_home_when_a_or_b_is_pressed_on_a_pairing_made() {
    for button in [Buttons::A, Buttons::B] {
        let mut ui = UiState::at(Screen::Pairing(PairPage::default()));
        ui.pair_ended(&Ok(paired(false)));
        let end = pair_page(&ui).end.as_ref().expect("ended");
        assert_eq!((end.text.as_str(), end.tone), ("paired with 9D:6C", Tone::Ok));
        assert_eq!(ui.on_button(button, None), Effect::Home);
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
    }
}

#[test]
fn ui_state_offers_to_forget_the_pairing_only_when_the_device_did_not_serve_it() {
    for failure in every_pair_failure() {
        let unserved = match &failure {
            PairFailure::Unserved { found, .. } => Some(found.clone()),
            _ => None,
        };
        let mut ui = UiState::at(Screen::Pairing(PairPage::default()));
        ui.pair_ended(&Err(failure));
        if let Some(found) = unserved {
            assert_eq!(ui.on_button(Buttons::A, None), Effect::PairAgain(found));
            assert_eq!(ui.screen, Screen::Pairing(PairPage::default()));
        } else {
            assert_eq!(ui.on_button(Buttons::A, None), Effect::Home);
            assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
        }
    }
}

#[test]
fn ui_state_goes_home_when_b_is_pressed_on_a_pairing_that_failed() {
    for failure in every_pair_failure() {
        let mut ui = UiState::at(Screen::Pairing(PairPage::default()));
        ui.pair_ended(&Err(failure));
        assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
    }
}

#[test]
fn ui_state_ignores_pairing_news_when_its_screen_is_not_up() {
    let mut ui = over_bluetooth();
    ui.pair_step(&every_pair_step()[0]);
    ui.pair_ended(&Ok(paired(false)));
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

#[test]
fn ui_state_ignores_every_button_when_the_adapter_is_being_returned() {
    let buttons =
        [Buttons::A, Buttons::B, Buttons::UP, Buttons::DOWN, Buttons::LEFT, Buttons::RIGHT];
    for (button, borrow) in
        buttons.into_iter().flat_map(|b| [(b, Borrow::Bluetooth), (b, Borrow::Settings)])
    {
        let mut ui = UiState::at(Screen::Returning(borrow));
        assert_eq!(ui.on_button(button, None), Effect::None);
        assert_eq!(ui.screen, Screen::Returning(borrow));
    }
}

#[test]
fn ui_state_ignores_b_when_home_is_up() {
    let mut ui = UiState::new();
    assert_eq!(ui.on_button(Buttons::B, None), Effect::None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

#[test]
fn ui_state_shows_refusal_and_goes_home_when_b_is_pressed() {
    let mut ui = UiState::new();
    ui.on_button(Buttons::A, None);
    ui.refused("the file exists".to_owned());
    assert_eq!(ui.screen, Screen::Refused { why: "the file exists".to_owned() });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

#[test]
fn ui_state_clears_home_notice_when_capture_starts_again() {
    let mut ui = UiState::new();
    ui.home(Some("the link closed".to_owned()));
    assert_eq!(ui.notice(None), Some("the link closed"));
    ui.on_button(Buttons::A, None);
    assert_eq!(ui.notice(None), None);
}

#[test]
fn ui_state_drops_notice_when_ten_seconds_pass_on_capture() {
    let mut ui = UiState::at(Screen::Fleet { selected: 0 });
    ui.say("power-cycling N3".to_owned(), Some(1_000));
    assert_eq!(ui.notice(Some(1_000 + NOTICE_MS - 1)), Some("power-cycling N3"));
    assert_eq!(ui.notice(Some(1_000 + NOTICE_MS)), None);
}

#[test]
fn ui_state_ignores_power_when_any_screen_is_up() {
    let view = seven();
    for screen in [
        Screen::Home { cursor: HomeItem::Wifi },
        Screen::Fleet { selected: 0 },
        Screen::Node { index: 0 },
        Screen::Menu { cursor: 0 },
        Screen::Gps,
        Screen::Faults { scroll: 0 },
        Screen::Stopping,
        Screen::StoppingUpload,
        Screen::Connecting,
        Screen::Readying(Borrow::Bluetooth),
        Screen::Readying(Borrow::Settings),
        Screen::Pairing(PairPage::default()),
        Screen::Returning(Borrow::Bluetooth),
        Screen::Returning(Borrow::Settings),
        Screen::ConfirmStop,
        Screen::Summary(Summary::default()),
        Screen::Refused { why: "no".to_owned() },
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
fn ui_state_returns_to_node_cell_when_b_is_pressed_on_node() {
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
    press(&mut ui, &[Buttons::DOWN; 3], Some(&view));
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Faults { scroll: 0 });
    assert_eq!(ui.on_button(Buttons::B, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Menu { cursor: 3 });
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
fn ui_state_stops_capture_when_stop_is_picked_and_confirmed() {
    let view = seven();
    let mut ui = UiState::at(Screen::Menu { cursor: 0 });
    press(&mut ui, &[Buttons::DOWN; 6], Some(&view));
    assert_eq!(ui.screen, Screen::Menu { cursor: 4 });
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::ConfirmStop);
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::StopCapture);
    assert_eq!(ui.screen, Screen::Stopping);
}

#[test]
fn ui_state_keeps_capture_when_stop_confirm_is_cancelled() {
    let view = seven();
    let mut ui = UiState::at(Screen::ConfirmStop);
    assert_eq!(ui.on_button(Buttons::B, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Menu { cursor: 4 });
}

#[test]
fn ui_state_goes_home_when_b_is_pressed_on_summary() {
    let mut ui = UiState::at(Screen::Summary(Summary::default()));
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

#[test]
fn ui_state_opens_captures_when_a_is_pressed_on_summary() {
    let mut ui = UiState::at(Screen::Summary(Summary::default()));
    assert_eq!(ui.on_button(Buttons::A, None), Effect::OpenCaptures { cursor: 0 });
}

#[test]
fn ui_state_opens_captures_when_picked_on_home() {
    let mut ui = UiState::new();
    press(&mut ui, &[Buttons::DOWN; 2], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Captures });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::OpenCaptures { cursor: 0 });
    assert_eq!(ui.on_button(Buttons::B, None), Effect::None);
}

/// Two captures, named for their evenings.
fn rows() -> Vec<CaptureRow> {
    ["wartui-2026-12-05-14-30-07.db", "wartui-2026-12-04-09-00-00.db"]
        .map(|name| {
            let path = PathBuf::from("/root/loot/wartui").join(name);
            CaptureRow {
                started: started(&path).expect("a dated name"),
                path,
                bytes: 12_300_000,
                uploads: Uploads::Read { wdgwars: None, wigle: None, test_data: false },
                exports: Vec::new(),
            }
        })
        .to_vec()
}

fn paths(list: &[CaptureRow]) -> Vec<PathBuf> {
    list.iter().map(|row| row.path.clone()).collect()
}

/// The Captures row of `rows()[i]`.
const fn row_of(i: usize) -> usize {
    CAPTURES_FIRST + i
}

#[test]
fn ui_state_clamps_cursor_when_captures_are_shown() {
    let mut ui = UiState::new();
    ui.captures(rows(), 9);
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
    // With no captures, the last row is the last delete.
    ui.captures(Vec::new(), 9);
    assert_eq!(ui.screen, Screen::Captures { list: Vec::new(), cursor: CAPTURES_DELETE_BOTH });
}

#[test]
fn ui_state_moves_cursor_within_captures_when_up_or_down_is_pressed() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: 0 });
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::None);
    for cursor in 1..=row_of(1) {
        assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
        assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor });
    }
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None);
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
}

#[test]
fn ui_state_goes_home_when_b_is_pressed_on_captures() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: 1 });
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

#[test]
fn ui_state_asks_upload_of_all_new_when_a_is_pressed_on_first_row() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: 0 });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Upload(Target::AllNew(paths(&rows()))));
    let Screen::Upload { page, back, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
    assert_eq!(page.stage, PageStage::Working);
    assert_eq!(*back, Back::Captures { list: rows(), cursor: 0 });
}

#[test]
fn ui_state_opens_actions_when_a_is_pressed_on_capture_row() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: row_of(1) });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
    assert_eq!(ui.screen, Screen::CaptureActions { list: rows(), at: 1, cursor: 0 });
}

#[test]
fn ui_state_returns_to_same_row_when_b_is_pressed_on_actions() {
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 1, cursor: 1 });
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
}

#[test]
fn ui_state_asks_upload_of_capture_when_upload_is_picked() {
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 1, cursor: 0 });
    let path = rows()[1].path.clone();
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Upload(Target::Capture(path)));
    let Screen::Upload { back, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
    assert_eq!(*back, Back::Captures { list: rows(), cursor: row_of(1) });
}

#[test]
fn ui_state_asks_export_when_export_is_picked() {
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 0, cursor: 0 });
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Export(rows()[0].path.clone()));
}

#[test]
fn ui_state_puts_up_exporting_page_when_export_is_picked() {
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 1, cursor: 1 });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Export(rows()[1].path.clone()));
    let Screen::Exported { page, at, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
    assert_eq!((page.title.as_str(), page.stage, *at), ("Exporting", PageStage::Working, 1));
    // Nothing leaves the page until the result replaces it.
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::None);
}

#[test]
fn ui_state_opens_captures_on_same_row_when_exported_page_is_left() {
    for button in [Buttons::A, Buttons::B] {
        let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 0, cursor: 1 });
        ui.on_button(Buttons::A, None);
        let page =
            Page { title: "Exported".to_owned(), lines: Vec::new(), stage: PageStage::Ended };
        ui.exported(page);
        assert!(matches!(ui.screen, Screen::Exported { at: 0, .. }), "{:?}", ui.screen);
        assert_eq!(ui.on_button(button, None), Effect::OpenCaptures { cursor: row_of(0) });
    }
}

#[test]
fn ui_state_scrolls_exported_page_when_up_and_down_are_pressed() {
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 0, cursor: 1 });
    ui.on_button(Buttons::A, None);
    let lines = (0..3).map(|n| (format!("line {n}"), Tone::Text)).collect();
    ui.exported(Page { title: "Exported".to_owned(), lines, stage: PageStage::Ended });
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None);
    assert!(matches!(ui.screen, Screen::Exported { scroll: 2, .. }), "{:?}", ui.screen);
}

#[test]
fn ui_state_ignores_exported_result_when_the_screen_is_not_up() {
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Wifi });
    let page = Page { title: "Exported".to_owned(), lines: Vec::new(), stage: PageStage::Ended };
    ui.exported(page);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

#[test]
fn ui_state_says_how_upload_ended_when_its_page_is_not_up() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: 1 });
    ui.upload_ended(&[UploadSite::Wigle], &[], Some(5_000));
    assert_eq!(ui.notice(Some(6_000)), Some("upload: WiGLE failed"));
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Wifi });
    ui.upload_ended(&[], &[], None);
    assert_eq!(ui.notice(None), Some("upload finished"));
    let unsent = [PathBuf::from("/root/loot/wartui/wartui-2026-12-05-14-30-07.db")];
    ui.upload_ended(&[], &unsent, None);
    assert_eq!(ui.notice(None), Some("upload stopped: 2026-12-05 14:30:07 not sent"));
}

#[test]
fn ui_state_keeps_quiet_when_upload_ends_with_its_page_up() {
    let back = Back::Captures { list: rows(), cursor: 1 };
    let page = Page { title: String::new(), lines: Vec::new(), stage: PageStage::Sending };
    let mut ui = UiState::at(Screen::Upload { page, scroll: 0, back });
    ui.upload_ended(&[], &[], Some(0));
    assert_eq!(ui.notice(Some(0)), None);
}

#[test]
fn ui_state_asks_upload_of_running_capture_when_picked_on_menu() {
    let view = seven();
    let mut ui = UiState::at(Screen::Menu { cursor: MENU_UPLOAD });
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::Upload(Target::Running));
    assert!(matches!(ui.screen, Screen::Upload { back: Back::Menu, .. }), "{:?}", ui.screen);
}

/// The upload page up at `stage`, asked from `back`.
fn upload_at(stage: PageStage, back: Back) -> UiState {
    let page =
        Page { title: "Upload".to_owned(), lines: vec![("a".to_owned(), Tone::Text)], stage };
    UiState::at(Screen::Upload { page, scroll: 0, back })
}

fn from_captures() -> Back {
    Back::Captures { list: rows(), cursor: row_of(1) }
}

#[test]
fn ui_state_cancels_and_goes_back_when_b_is_pressed_on_working() {
    let mut ui = upload_at(PageStage::Working, from_captures());
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::CancelUpload);
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
}

#[test]
fn ui_state_sends_when_a_is_pressed_on_confirm() {
    let mut ui = upload_at(PageStage::Confirm, from_captures());
    assert_eq!(ui.on_button(Buttons::A, None), Effect::SendUpload);
    assert!(matches!(ui.screen, Screen::Upload { .. }), "{:?}", ui.screen);
}

#[test]
fn ui_state_cancels_and_says_not_uploaded_when_b_is_pressed_on_confirm() {
    let mut ui = upload_at(PageStage::Confirm, Back::Menu);
    assert_eq!(ui.on_button(Buttons::B, Some(&seven())), Effect::CancelUpload);
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_UPLOAD });
    assert_eq!(ui.notice(None), Some("not uploaded"));
}

#[test]
fn ui_state_stops_upload_after_its_capture_when_b_is_pressed_while_sending() {
    let mut ui = upload_at(PageStage::Sending, from_captures());
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::StopUpload);
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
}

#[test]
fn ui_state_rereads_captures_when_upload_has_ended() {
    for button in [Buttons::A, Buttons::B] {
        let mut ui = upload_at(PageStage::Ended, from_captures());
        assert_eq!(ui.on_button(button, None), Effect::OpenCaptures { cursor: row_of(1) });
    }
}

#[test]
fn ui_state_goes_back_to_menu_when_upload_has_ended_from_menu() {
    for button in [Buttons::A, Buttons::B] {
        let mut ui = upload_at(PageStage::Ended, Back::Menu);
        assert_eq!(ui.on_button(button, None), Effect::Redraw);
        assert_eq!(ui.screen, Screen::Menu { cursor: MENU_UPLOAD });
    }
}

#[test]
fn ui_state_scrolls_page_only_as_far_as_last_line_when_down_is_pressed() {
    let lines = ["a", "b", "c"].map(|text| (text.to_owned(), Tone::Text)).to_vec();
    let page = Page { title: "Upload".to_owned(), lines, stage: PageStage::Ended };
    let mut ui = UiState::at(Screen::Upload { page, scroll: 0, back: Back::Menu });
    press(&mut ui, &[Buttons::DOWN; 5], None);
    assert!(matches!(ui.screen, Screen::Upload { scroll: 2, .. }), "{:?}", ui.screen);
    press(&mut ui, &[Buttons::UP; 5], None);
    assert!(matches!(ui.screen, Screen::Upload { scroll: 0, .. }), "{:?}", ui.screen);
}

#[test]
fn ui_state_keeps_scroll_when_upload_page_is_replaced() {
    let lines = ["a", "b", "c"].map(|text| (text.to_owned(), Tone::Text)).to_vec();
    let page = Page { title: "Upload".to_owned(), lines, stage: PageStage::Confirm };
    let mut ui = UiState::at(Screen::Upload { page, scroll: 2, back: Back::Menu });
    let next = Page { title: "Uploading".to_owned(), lines: Vec::new(), stage: PageStage::Sending };
    ui.upload_page(next.clone());
    assert_eq!(ui.screen, Screen::Upload { page: next, scroll: 2, back: Back::Menu });
}

#[test]
fn ui_state_ignores_upload_page_when_no_upload_is_up() {
    let mut ui = UiState::new();
    let page = Page { title: "Uploading".to_owned(), lines: Vec::new(), stage: PageStage::Sending };
    ui.upload_page(page);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Wifi });
}

/// Controls whose engine is `rx`, saving through `settings`.
fn controls(settings: Settings) -> (Controls, mpsc::Receiver<Command>) {
    let (tx, rx) = mpsc::channel(16);
    (Controls::new(tx, settings, Vec::new()), rx)
}

/// Every command waiting on `rx`.
fn sent(rx: &mut mpsc::Receiver<Command>) -> Vec<Command> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

/// Seven nodes on a carrier, the weighted planner and a fan, so no settings row is locked.
fn unlocked() -> Snapshot {
    let mut snapshot = fleet_of(7, NodeBoard::Carrier14);
    snapshot.planner = Some(PlanSettings { planner: Planner::Weighted, ..PlanSettings::DEFAULT });
    if let Some(status) = snapshot.bridge_status.as_mut() {
        status.fan = Some(FanStats { duty: FanDuty::new(40).expect("a duty"), rpm: None });
    }
    snapshot
}

/// The settings `steer` opens over `snapshot`.
fn settings_open(snapshot: &Snapshot, controls: &Controls) -> UiState {
    let mut ui = UiState::at(Screen::Menu { cursor: MENU_SETTINGS });
    let effect = ui.on_button(Buttons::A, Some(&view(snapshot)));
    assert_eq!(effect, Effect::OpenSettings);
    steer(&mut ui, effect, controls, snapshot);
    assert!(matches!(ui.screen, Screen::Settings { cursor: 0, .. }), "{:?}", ui.screen);
    ui
}

/// The command an edit sends for `row`, or `None` for a row the host keeps.
fn command_for(row: Row, edit: &SettingsEdit) -> Option<Command> {
    match row {
        Row::Pool => edit.pool.map(|pool| Command::SetPool { pool }),
        Row::Planner | Row::SparseNodes => edit.planner.map(Command::SetPlanner),
        Row::Fan => edit.fan.map(|duty| Command::SetFanDuty { duty }),
        Row::WardriveEsp => edit.wardrive_esp.map(Command::SetWardriveEsp),
        Row::SdLog => edit.sd_log.map(Command::SetSdLog),
        Row::SdSpeed => edit.sd_speed.map(Command::SetSdSpeed),
        Row::GpsRate => edit.gps_rate.map(Command::SetGpsRate),
        Row::RememberBridge | Row::WaitForFix => None,
    }
}

#[test]
fn ui_state_sends_start_without_fix_when_a_is_pressed_while_awaiting_fix() {
    let snapshot = Snapshot { awaiting_fix: true, ..fleet_of(7, NodeBoard::Carrier14) };
    let (controls, mut rx) = controls(Settings::default());
    let mut ui = UiState::at(Screen::Fleet { selected: 0 });
    let effect = ui.on_button(Buttons::A, Some(&view(&snapshot)));
    assert_eq!(effect, Effect::StartWithoutFix);
    assert_eq!(ui.screen, Screen::Fleet { selected: 0 }, "the node stays closed");
    steer(&mut ui, effect, &controls, &snapshot);
    assert_eq!(sent(&mut rx), [Command::StartWithoutFix]);
    // B still opens the menu.
    assert_eq!(ui.on_button(Buttons::B, Some(&view(&snapshot))), Effect::Redraw);
    assert!(matches!(ui.screen, Screen::Menu { .. }));
}

/// Either Settings' notice once the save lands.
const SAVED: Option<(&str, Tone)> = Some((wording::SETTINGS_SAVED, Tone::Ok));

/// Either Settings' notice once the save fails.
const NOT_SAVED: Option<(&str, Tone)> = Some((wording::SETTINGS_NOT_SAVED, Tone::Warning));

#[test]
fn ui_state_sends_each_row_when_it_is_stepped_and_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    for (place, &row) in ROWS.iter().enumerate() {
        // The Pager's own row sends nothing: the tests after this one have it.
        let SettingsRow::Shared(row) = row else { continue };
        let file =
            ConfigFile::new(Some(&dir.path().join(format!("{place}.toml")))).expect("a file");
        let store = Some(Arc::new(file) as Arc<dyn SettingsStore>);
        let settings = Settings::new(store, Config::default(), BridgeMemory::default());
        let (controls, mut rx) = controls(settings);
        let mut ui = settings_open(&snapshot, &controls);
        press(&mut ui, &vec![Buttons::DOWN; place], Some(&view(&snapshot)));
        // The rate starts at its top, so it steps down.
        let button = if row == Row::GpsRate { Buttons::LEFT } else { Buttons::RIGHT };
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw, "{row:?}");
        let Screen::Settings { form: Some(form), .. } = &ui.screen else { panic!("settings open") };
        let edit = form.edit();
        assert_eq!(ui.on_button(Buttons::A, Some(&view(&snapshot))), Effect::Apply);
        steer(&mut ui, Effect::Apply, &controls, &snapshot);

        assert_eq!(ui.screen, Screen::Menu { cursor: MENU_SETTINGS }, "{row:?}");
        let commands = sent(&mut rx);
        assert_eq!(commands, command_for(row, &edit).into_iter().collect::<Vec<_>>(), "{row:?}");
        // Wardrive esp turned on has its own line, which the tests after this one cover.
        if row != Row::WardriveEsp {
            assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED, "{row:?}");
        }
        match row {
            Row::RememberBridge => {
                let now = !BridgeMemory::default().is_enabled();
                assert_eq!(edit.remember_bridge, now);
                assert_eq!(controls.settings().memory().is_enabled(), now);
            }
            Row::WaitForFix => {
                assert!(!edit.wait_for_fix);
                assert!(!controls.settings().saved().gps.waits_for_fix());
            }
            _ => assert!(!commands.is_empty(), "{row:?}"),
        }
    }
}

#[test]
fn ui_state_steps_nothing_and_shows_lock_when_row_is_locked() {
    // The even plan reads no sparse node count, and no fan has reported.
    let mut snapshot = fleet_of(7, NodeBoard::Carrier14);
    snapshot.planner = Some(PlanSettings { planner: Planner::Even, ..PlanSettings::DEFAULT });
    let (controls, _rx) = controls(Settings::default());
    let mut ui = settings_open(&snapshot, &controls);
    let shown = view(&snapshot);
    for row in [Row::SparseNodes, Row::Fan] {
        let place = ROWS.iter().position(|&r| r == SettingsRow::Shared(row)).expect("a row");
        let mut ui = ui.clone();
        if let Screen::Settings { cursor, .. } = &mut ui.screen {
            *cursor = place;
        }
        let before = ui.screen.clone();
        assert_eq!(ui.on_button(Buttons::RIGHT, Some(&shown)), Effect::None, "{row:?}");
        assert_eq!(ui.on_button(Buttons::LEFT, Some(&shown)), Effect::None, "{row:?}");
        assert_eq!(ui.screen, before);
        let fonts = Fonts::load().expect("the atlas");
        let drawn = screen::draw(&ui, Some(&shown), &fonts);
        let lock = if row == Row::Fan { "no fan" } else { "even plan" };
        assert!(
            drawn
                .items
                .iter()
                .any(|item| matches!(item, Item::Text { text, .. } if text.contains(lock))),
            "{lock}"
        );
    }
    // Applying with nothing moved sends nothing.
    steer(&mut ui, Effect::Apply, &controls, &snapshot);
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_SETTINGS });
}

#[test]
fn ui_state_keeps_settings_open_with_edits_when_engine_is_busy() {
    let snapshot = unlocked();
    let (controls, rx) = controls(Settings::default());
    // An engine that has stopped takes no command.
    drop(rx);
    let mut ui = settings_open(&snapshot, &controls);
    // The screen, which is the Pager's own, then the channels, which go to the engine.
    let keys = [Buttons::RIGHT, Buttons::DOWN, Buttons::DOWN, Buttons::RIGHT];
    press(&mut ui, &keys, Some(&view(&snapshot)));
    let edited = ui.screen.clone();
    steer(&mut ui, Effect::Apply, &controls, &snapshot);
    assert_eq!(ui.screen, edited, "the edits stay for another A");
    assert_eq!(ui.notice(Some(snapshot.now_ms)), Some(wording::ENGINE_BUSY));
    assert_eq!(ui.pager_screen, PagerScreen::Normal, "not in force either");
}

#[test]
fn ui_state_cancels_settings_when_b_is_pressed() {
    let snapshot = unlocked();
    let (controls, mut rx) = controls(Settings::default());
    let mut ui = settings_open(&snapshot, &controls);
    let keys = [Buttons::RIGHT, Buttons::DOWN, Buttons::RIGHT, Buttons::DOWN, Buttons::RIGHT];
    press(&mut ui, &keys, Some(&view(&snapshot)));
    assert_eq!(ui.on_button(Buttons::B, Some(&view(&snapshot))), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_SETTINGS });
    assert!(sent(&mut rx).is_empty());
    assert_eq!(ui.pager_screen, PagerScreen::Normal);
    let reopened = settings_open(&snapshot, &controls);
    assert_eq!(screen_row(&reopened), PagerScreen::Normal, "dropped");
    assert_eq!(wifi_row(&reopened), PagerWifiMode::Off, "dropped");
}

/// The `Pager Wi-Fi` row's value on the settings `ui` has up.
fn wifi_row(ui: &UiState) -> PagerWifiMode {
    let Screen::Settings { wifi, .. } = &ui.screen else { panic!("settings open") };
    *wifi
}

#[test]
fn ui_state_steps_wifi_row_through_each_value_when_left_or_right_is_pressed() {
    let snapshot = unlocked();
    let (controls, _rx) = controls(Settings::default());
    let mut ui = settings_open(&snapshot, &controls);
    assert_eq!(wifi_row(&ui), PagerWifiMode::Off, "absent is off");
    assert_eq!(ui.on_button(Buttons::DOWN, Some(&view(&snapshot))), Effect::Redraw);
    let mut seen = Vec::new();
    for button in [Buttons::RIGHT, Buttons::RIGHT, Buttons::RIGHT, Buttons::LEFT] {
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw);
        seen.push(wifi_row(&ui));
    }
    use PagerWifiMode::{AllChannels, Off, SixGhzOnly};
    assert_eq!(seen, [AllChannels, SixGhzOnly, Off, SixGhzOnly]);
    assert_eq!(screen_row(&ui), PagerScreen::Normal, "the screen row stays");
}

#[test]
fn ui_state_saves_wifi_for_the_next_capture_when_settings_are_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    let (controls, mut rx) = controls(kept_in(&dir, "wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    press(&mut ui, &[Buttons::DOWN, Buttons::RIGHT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot);

    assert_eq!(controls.settings().saved().pager.wifi, Some(PagerWifiMode::AllChannels));
    assert!(sent(&mut rx).is_empty(), "nothing goes to the engine");
    assert_eq!(ui.pager_screen, PagerScreen::Normal, "the screen is unmoved");
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);

    // Opened again, the row holds what was saved.
    let mut ui = reopened(ui, &snapshot, &controls);
    assert_eq!(wifi_row(&ui), PagerWifiMode::AllChannels);
    steer(&mut ui, Effect::Apply, &controls, &snapshot);
    assert_eq!(controls.settings().saved().pager.wifi, Some(PagerWifiMode::AllChannels));

    // And off again: the key drops out.
    let mut ui = reopened(ui, &snapshot, &controls);
    press(&mut ui, &[Buttons::DOWN, Buttons::LEFT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot);
    assert_eq!(controls.settings().saved().pager.wifi, None);
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);
}

/// The `screen` row's value on the settings `ui` has up.
fn screen_row(ui: &UiState) -> PagerScreen {
    let Screen::Settings { screen, .. } = &ui.screen else { panic!("settings open") };
    *screen
}

/// Settings kept in `file` in `dir`.
fn kept_in(dir: &tempfile::TempDir, file: &str) -> Settings {
    let file = ConfigFile::new(Some(&dir.path().join(file))).expect("a file");
    let store = Some(Arc::new(file) as Arc<dyn SettingsStore>);
    Settings::new(store, Config::default(), BridgeMemory::default())
}

#[test]
fn ui_state_steps_screen_row_around_when_left_or_right_is_pressed() {
    let snapshot = unlocked();
    let (controls, _rx) = controls(Settings::default());
    let mut ui = settings_open(&snapshot, &controls);
    let mut seen = Vec::new();
    for button in [Buttons::RIGHT; 3].into_iter().chain([Buttons::LEFT; 3]) {
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw);
        seen.push(screen_row(&ui));
    }
    let [normal, dimmed, full] = PagerScreen::ALL;
    assert_eq!(seen, [dimmed, full, normal, full, dimmed, normal]);
    assert_eq!(ui.pager_screen, normal, "nothing in force until A");
}

#[test]
fn ui_state_puts_screen_in_force_and_saves_it_when_settings_are_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    let (controls, mut rx) = controls(kept_in(&dir, "wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    ui.on_button(Buttons::RIGHT, Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot);

    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed);
    assert_eq!(controls.settings().saved().pager.screen, Some(PagerScreen::AwakeDimmed));
    assert!(sent(&mut rx).is_empty(), "nothing goes to the engine");
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);

    // Applied again, unmoved: the row opens where it stands.
    let mut ui = reopened(ui, &snapshot, &controls);
    assert_eq!(screen_row(&ui), PagerScreen::AwakeDimmed);
    steer(&mut ui, Effect::Apply, &controls, &snapshot);
    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed);

    // And back to the Pager's own.
    let mut ui = reopened(ui, &snapshot, &controls);
    ui.on_button(Buttons::LEFT, Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot);
    assert_eq!(ui.pager_screen, PagerScreen::Normal);
    assert_eq!(controls.settings().saved().pager.screen, None);
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);
}

/// The settings opened again from the menu `ui` is on.
fn reopened(mut ui: UiState, snapshot: &Snapshot, controls: &Controls) -> UiState {
    let effect = ui.on_button(Buttons::A, Some(&view(snapshot)));
    assert_eq!(effect, Effect::OpenSettings);
    steer(&mut ui, effect, controls, snapshot);
    ui
}

#[test]
fn ui_state_saves_screen_with_the_next_apply_when_an_earlier_save_failed() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    // A file where the directory should be, so the save fails until it goes.
    let blocker = dir.path().join("config");
    std::fs::write(&blocker, "").expect("a file");
    let (controls, _rx) = controls(kept_in(&dir, "config/wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    ui.on_button(Buttons::LEFT, Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot);
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), NOT_SAVED);
    assert_eq!(ui.pager_screen, PagerScreen::AwakeFull, "in force all the same");

    std::fs::remove_file(&blocker).expect("removed");
    let mut ui = reopened(ui, &snapshot, &controls);
    steer(&mut ui, Effect::Apply, &controls, &snapshot);
    assert_eq!(controls.settings().saved().pager.screen, Some(PagerScreen::AwakeFull));
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);
}

/// The settings open over `snapshot`, the wardrive esp row stepped, then applied.
fn wardrive_esp_stepped(snapshot: &Snapshot, controls: &Controls) -> UiState {
    let mut ui = settings_open(snapshot, controls);
    let row = SettingsRow::Shared(Row::WardriveEsp);
    let place = ROWS.iter().position(|&r| r == row).expect("a row");
    press(&mut ui, &vec![Buttons::DOWN; place], Some(&view(snapshot)));
    assert_eq!(ui.on_button(Buttons::RIGHT, Some(&view(snapshot))), Effect::Redraw);
    steer(&mut ui, Effect::Apply, controls, snapshot);
    ui
}

#[test]
fn ui_state_says_what_wardrive_esp_costs_when_an_apply_turns_it_on() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    assert_eq!(snapshot.wardrive_esp, Some(false));
    let (saving, mut rx) = controls(kept_in(&dir, "wartui.toml"));
    let ui = wardrive_esp_stepped(&snapshot, &saving);
    assert_eq!(sent(&mut rx), [Command::SetWardriveEsp(true)]);
    let said = "settings applied and saved; open to any phone in range";
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), Some((said, Tone::Ok)));

    // Unsaved, the line still says what it costs.
    let (unsaving, _rx) = controls(Settings::default());
    let ui = wardrive_esp_stepped(&snapshot, &unsaving);
    let said = "settings applied, not saved; open to any phone in range";
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), Some((said, Tone::Warning)));
}

#[test]
fn ui_state_says_the_short_line_when_an_apply_turns_wardrive_esp_off() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = Snapshot { wardrive_esp: Some(true), ..unlocked() };
    let (controls, mut rx) = controls(kept_in(&dir, "wartui.toml"));
    let ui = wardrive_esp_stepped(&snapshot, &controls);
    assert_eq!(sent(&mut rx), [Command::SetWardriveEsp(false)]);
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);
}

#[test]
fn ui_state_clears_home_notice_when_captures_is_picked() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let settings = kept_in(&dir, "wartui.toml");
    let mut ui = own_open(&settings.saved(), PagerScreen::Normal);
    ui.on_button(Buttons::A, None);
    steer::save_own(&mut ui, &settings);
    assert_eq!(ui.notice_in(None), SAVED, "said on Home");

    assert_eq!(ui.on_button(Buttons::UP, None), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Captures });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::OpenCaptures { cursor: 0 });
    assert_eq!(ui.notice, None, "Home's notice stays on Home");
}

#[test]
fn ui_state_says_not_saved_alone_when_capture_settings_store_fails_in_stack_words() {
    let snapshot = unlocked();
    let store = Some(Arc::new(Poisoned) as Arc<dyn SettingsStore>);
    let settings = Settings::new(store, Config::default(), BridgeMemory::default());
    let (controls, mut rx) = controls(settings);
    let mut ui = settings_open(&snapshot, &controls);
    // The screen, then the channels, which go to the engine all the same.
    let keys = [Buttons::RIGHT, Buttons::DOWN, Buttons::DOWN, Buttons::RIGHT];
    press(&mut ui, &keys, Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot);

    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_SETTINGS });
    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed, "in force all the same");
    assert!(matches!(sent(&mut rx)[..], [Command::SetPool { .. }]), "sent all the same");
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), NOT_SAVED);
    let notice = ui.notice(Some(snapshot.now_ms)).expect("a notice");
    assert!(!notice.contains(common::POISON), "{notice}");
}

#[test]
fn settings_rows_lists_only_pager_rows_when_no_device_is_connected() {
    assert_eq!(settings_rows(false), [SettingsRow::Screen, SettingsRow::Wifi]);
    assert_eq!(settings_rows(false), &ROWS[..OWN_ROWS], "the Pager's own come first");
    assert_eq!(settings_rows(true), ROWS);
}

#[test]
fn ui_state_asks_for_own_settings_when_a_is_pressed_on_home_settings() {
    for link in [Link::Usb, Link::Bluetooth] {
        let mut ui = UiState::new();
        ui.link = link;
        ui.say("the link closed".to_owned(), None);
        // From Start WiFi capture, down past Captures.
        let downs = home_items(link).iter().position(|&item| item == HomeItem::Settings).unwrap()
            - home_items(link).iter().position(|&item| item == HomeItem::Wifi).unwrap();
        press(&mut ui, &vec![Buttons::DOWN; downs], None);
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Settings }, "{link:?}");
        assert_eq!(ui.on_button(Buttons::A, None), Effect::OpenOwnSettings, "{link:?}");
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Settings }, "the loop opens it");
    }
}

/// The Pager's own settings opened from Home over `saved`, with `in_force` the screen in force.
fn own_open(saved: &Config, in_force: PagerScreen) -> UiState {
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Settings });
    ui.pager_screen = in_force;
    ui.say("the link closed".to_owned(), None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::OpenOwnSettings);
    steer::open_own(&mut ui, saved);
    ui
}

#[test]
fn steer_opens_own_rows_from_saved_and_in_force_when_home_settings_is_picked() {
    let mut saved = Config::default();
    saved.pager.wifi = Some(PagerWifiMode::SixGhzOnly);
    let ui = own_open(&saved, PagerScreen::AwakeFull);
    let wifi = PagerWifiMode::SixGhzOnly;
    let expected = Screen::Settings { screen: PagerScreen::AwakeFull, wifi, form: None, cursor: 0 };
    assert_eq!(ui.screen, expected);
    assert_eq!(ui.notice(None), None, "Home's notice goes");
}

#[test]
fn ui_state_stops_cursor_at_second_row_when_settings_are_open_from_home() {
    let mut ui = own_open(&Config::default(), PagerScreen::Normal);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None);
    assert!(matches!(ui.screen, Screen::Settings { cursor: 1, .. }), "{:?}", ui.screen);
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::Redraw);
    assert!(matches!(ui.screen, Screen::Settings { cursor: 0, .. }), "{:?}", ui.screen);
}

#[test]
fn ui_state_steps_own_rows_when_left_or_right_is_pressed_from_home() {
    let mut ui = own_open(&Config::default(), PagerScreen::Normal);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert_eq!(screen_row(&ui), PagerScreen::AwakeDimmed);
    assert_eq!(ui.on_button(Buttons::LEFT, None), Effect::Redraw);
    assert_eq!(screen_row(&ui), PagerScreen::Normal);
    ui.on_button(Buttons::DOWN, None);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert_eq!(wifi_row(&ui), PagerWifiMode::AllChannels);
    assert_eq!(ui.on_button(Buttons::LEFT, None), Effect::Redraw);
    assert_eq!(wifi_row(&ui), PagerWifiMode::Off);
    assert_eq!(ui.pager_screen, PagerScreen::Normal, "nothing in force until A");
}

#[test]
fn steer_saves_own_rows_and_goes_home_when_a_is_pressed_from_home() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let settings = kept_in(&dir, "wartui.toml");
    let mut ui = own_open(&settings.saved(), PagerScreen::Normal);
    press(&mut ui, &[Buttons::RIGHT, Buttons::DOWN, Buttons::RIGHT], None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::SaveOwnSettings);
    steer::save_own(&mut ui, &settings);

    let text = std::fs::read_to_string(dir.path().join("wartui.toml")).expect("the file");
    assert!(text.contains("[pager]\nscreen = \"awake-dimmed\"\nwifi = \"all-channels\""), "{text}");
    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Settings });
    assert_eq!(ui.notice_in(None), SAVED, "said as done");

    // Opened again, both rows hold what was saved, and an unmoved save says the same.
    let mut ui = own_open(&settings.saved(), ui.pager_screen);
    let rows = (screen_row(&ui), wifi_row(&ui));
    assert_eq!(rows, (PagerScreen::AwakeDimmed, PagerWifiMode::AllChannels));
    ui.on_button(Buttons::A, None);
    steer::save_own(&mut ui, &settings);
    assert_eq!(ui.notice_in(None), SAVED);
}

#[test]
fn steer_puts_screen_in_force_and_says_not_saved_when_home_settings_have_no_store() {
    let settings = Settings::default();
    let mut ui = own_open(&settings.saved(), PagerScreen::Normal);
    press(&mut ui, &[Buttons::RIGHT, Buttons::DOWN, Buttons::RIGHT, Buttons::A], None);
    steer::save_own(&mut ui, &settings);

    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed, "in force all the same");
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Settings });
    assert_eq!(ui.notice_in(None), NOT_SAVED, "said as a warning");
}

/// A store whose every save fails in a stack's words.
#[derive(Debug)]
struct Poisoned;

impl SettingsStore for Poisoned {
    fn load(&self) -> std::io::Result<Option<String>> {
        Ok(None)
    }

    fn save(&self, _text: &str, _secret: bool) -> std::io::Result<()> {
        Err(std::io::Error::other(common::POISON))
    }

    fn place(&self) -> String {
        "/root/.config/wartui/wartui.toml".to_owned()
    }
}

#[test]
fn steer_says_not_saved_alone_when_home_settings_store_fails_in_stack_words() {
    let store = Some(Arc::new(Poisoned) as Arc<dyn SettingsStore>);
    let settings = Settings::new(store, Config::default(), BridgeMemory::default());
    let mut ui = own_open(&settings.saved(), PagerScreen::Normal);
    press(&mut ui, &[Buttons::RIGHT, Buttons::A], None);
    steer::save_own(&mut ui, &settings);

    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed, "in force all the same");
    assert_eq!(ui.notice_in(None), NOT_SAVED);
    let notice = ui.notice(None).expect("a notice");
    assert!(!notice.contains(common::POISON), "{notice}");
}

#[test]
fn ui_state_goes_home_with_nothing_saved_when_b_is_pressed_from_home() {
    let mut ui = own_open(&Config::default(), PagerScreen::Normal);
    press(&mut ui, &[Buttons::RIGHT, Buttons::DOWN, Buttons::RIGHT], None);
    // A redraw only: no save reaches the loop.
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Settings });
    assert_eq!(ui.pager_screen, PagerScreen::Normal);
}

#[test]
fn ui_state_power_cycles_node_when_confirmed() {
    let snapshot = fleet_of(7, NodeBoard::Carrier14);
    let (controls, mut rx) = controls(Settings::default());
    let mut ui = UiState::at(Screen::Node { index: 2 });
    assert_eq!(ui.on_button(Buttons::A, Some(&view(&snapshot))), Effect::Redraw);
    let slot = Slot::from_u8(2).expect("a slot");
    assert_eq!(ui.screen, Screen::PowerCycle { index: 2, slot, label: "N3".to_owned() });
    let effect = ui.on_button(Buttons::A, Some(&view(&snapshot)));
    assert_eq!(effect, Effect::PowerCycle { slot, label: "N3".to_owned() });
    assert_eq!(ui.screen, Screen::Node { index: 2 });
    steer(&mut ui, effect, &controls, &snapshot);
    assert_eq!(sent(&mut rx), [Command::PowerCycle { slot }]);
    assert_eq!(ui.notice(Some(snapshot.now_ms)), Some("power-cycling N3"));
}

#[test]
fn ui_state_sends_nothing_when_power_cycle_is_refused() {
    let snapshot = fleet_of(7, NodeBoard::Carrier14);
    let mut ui = UiState::at(Screen::Node { index: 2 });
    ui.on_button(Buttons::A, Some(&view(&snapshot)));
    assert_eq!(ui.on_button(Buttons::B, Some(&view(&snapshot))), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Node { index: 2 });
    assert_eq!(ui.notice(Some(snapshot.now_ms)), Some("N3 not power-cycled"));
}

#[test]
fn ui_state_sends_nothing_when_link_drops_before_power_cycle_is_confirmed() {
    let snapshot = fleet_of(7, NodeBoard::Carrier14);
    let (controls, mut rx) = controls(Settings::default());
    let mut ui = UiState::at(Screen::Node { index: 2 });
    ui.on_button(Buttons::A, Some(&view(&snapshot)));
    let effect = ui.on_button(Buttons::A, Some(&view(&snapshot)));
    let down = Snapshot { link_up: false, ..snapshot };
    steer(&mut ui, effect, &controls, &down);
    assert!(sent(&mut rx).is_empty());
    assert_eq!(ui.notice(Some(down.now_ms)), Some(wording::NOT_CONNECTED));
}

#[test]
fn ui_state_says_why_and_asks_nothing_when_node_cannot_be_power_cycled() {
    let cases = [
        (Snapshot { link_up: false, ..fleet_of(7, NodeBoard::Carrier14) }, wording::NOT_CONNECTED),
        (fleet_of(7, NodeBoard::NoCarrier), NO_CARRIER),
    ];
    for (snapshot, why) in cases {
        let mut ui = UiState::at(Screen::Node { index: 2 });
        assert_eq!(ui.on_button(Buttons::A, Some(&view(&snapshot))), Effect::Redraw);
        assert_eq!(ui.screen, Screen::Node { index: 2 });
        assert_eq!(ui.notice(Some(snapshot.now_ms)), Some(why));
    }
}

#[test]
fn ui_state_shows_power_answer_once_when_snapshot_carries_one() {
    let answer = PowerAnswer {
        id: 1,
        slot: Slot::from_u8(2).expect("a slot"),
        board: NodeBoard::Carrier14,
        outcome: PowerOutcome::Done,
    };
    let snapshot = Snapshot { power_answer: Some(answer), ..fleet_of(7, NodeBoard::Carrier14) };
    let mut ui = UiState::at(Screen::Fleet { selected: 0 });
    ui.power_answer(&snapshot);
    assert_eq!(ui.notice(Some(snapshot.now_ms)), Some("N3 power-cycled"));
    ui.notice = None;
    ui.power_answer(&snapshot);
    assert_eq!(ui.notice, None, "shown once");
}

#[test]
fn ui_state_seeds_settings_from_view_when_opened() {
    let snapshot = unlocked();
    let (controls, _rx) = controls(Settings::default());
    let ui = settings_open(&snapshot, &controls);
    let Screen::Settings { form: Some(form), .. } = &ui.screen else { panic!("settings open") };
    assert_eq!(**form, Form::open(&view(&snapshot), controls.settings()));
    assert_eq!(form.planner().map(|p| p.sparse_nodes), Some(SparseNodes::AUTO));
}

#[test]
fn ui_state_keeps_notice_when_cursor_moves_on_captures() {
    let mut ui = upload_at(PageStage::Confirm, from_captures());
    assert_eq!(ui.on_button(Buttons::B, None), Effect::CancelUpload);
    assert_eq!(ui.notice(None), Some("not uploaded"));
    press(&mut ui, &[Buttons::DOWN, Buttons::UP, Buttons::LEFT, Buttons::RIGHT], None);
    assert_eq!(ui.notice(None), Some("not uploaded"));
}

#[test]
fn ui_state_clears_notice_when_a_or_b_is_pressed_on_captures() {
    for button in [Buttons::A, Buttons::B] {
        let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: row_of(0) });
        ui.upload_ended(&[UploadSite::Wigle], &[], None);
        ui.on_button(Buttons::DOWN, None);
        assert_eq!(ui.notice(None), Some("upload: WiGLE failed"));
        ui.on_button(button, None);
        assert_eq!(ui.notice(None), None, "{button:?}");
    }
}

#[test]
fn ui_state_keeps_home_cursor_on_exit_and_opens_captures_when_picked() {
    let mut ui = UiState::new();
    press(&mut ui, &[Buttons::DOWN; 5], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Exit });
    press(&mut ui, &[Buttons::UP; 2], None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::OpenCaptures { cursor: 0 });
}

/// `rows()`, the second exported in two files.
fn exported_rows() -> Vec<CaptureRow> {
    let mut list = rows();
    list[1].exports = ["-1.csv.gz", "-2.csv.gz"]
        .map(|tail| PathBuf::from(format!("/root/loot/wartui/wartui-2026-12-04-09-00-00{tail}")))
        .to_vec();
    list
}

#[test]
fn ui_state_moves_through_delete_rows_to_last_capture_when_down_is_pressed() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: 0 });
    let mut seen = Vec::new();
    while ui.on_button(Buttons::DOWN, None) == Effect::Redraw {
        let Screen::Captures { cursor, .. } = ui.screen else { panic!("{:?}", ui.screen) };
        seen.push(cursor);
    }
    assert_eq!(
        seen,
        [CAPTURES_DELETE_DBS, CAPTURES_DELETE_EXPORTS, CAPTURES_DELETE_BOTH, row_of(0), row_of(1)]
    );
}

#[test]
fn ui_state_asks_each_delete_when_a_is_pressed_on_its_row() {
    for (cursor, what) in [
        (CAPTURES_DELETE_DBS, Deleting::Dbs),
        (CAPTURES_DELETE_EXPORTS, Deleting::Exports),
        (CAPTURES_DELETE_BOTH, Deleting::DbsAndExports),
    ] {
        let mut ui = UiState::at(Screen::Captures { list: rows(), cursor });
        assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
        assert_eq!(ui.screen, Screen::ConfirmDelete { list: rows(), what, cursor: 0 });
    }
}

#[test]
fn ui_state_says_no_captures_and_asks_nothing_when_delete_dbs_finds_none() {
    let mut ui = UiState::at(Screen::Captures { list: Vec::new(), cursor: CAPTURES_DELETE_DBS });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Captures { list: Vec::new(), cursor: CAPTURES_DELETE_DBS });
    assert_eq!(ui.notice(None), Some(wording::NO_CAPTURES_TO_DELETE));
}

#[test]
fn ui_state_asks_export_deletes_when_list_is_empty() {
    // An export can outlive its capture, so the list being empty proves nothing.
    for (cursor, what) in [
        (CAPTURES_DELETE_EXPORTS, Deleting::Exports),
        (CAPTURES_DELETE_BOTH, Deleting::DbsAndExports),
    ] {
        let mut ui = UiState::at(Screen::Captures { list: Vec::new(), cursor });
        assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
        assert_eq!(ui.screen, Screen::ConfirmDelete { list: Vec::new(), what, cursor: 0 });
    }
}

#[test]
fn ui_state_asks_delete_of_capture_when_delete_is_picked_on_actions() {
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 1, cursor: 0 });
    press(&mut ui, &[Buttons::DOWN; 3], None);
    assert_eq!(ui.screen, Screen::CaptureActions { list: rows(), at: 1, cursor: ACTION_DELETE });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
    assert_eq!(
        ui.screen,
        Screen::ConfirmDelete { list: rows(), what: Deleting::One(1), cursor: 0 }
    );
}

#[test]
fn ui_state_deletes_only_db_when_capture_has_no_export() {
    let mut ui =
        UiState::at(Screen::ConfirmDelete { list: rows(), what: Deleting::One(1), cursor: 0 });
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::None);
    let effect = ui.on_button(Buttons::A, None);
    let captures = vec![rows()[1].path.clone()];
    assert_eq!(effect, Effect::Delete { captures, exports: Exports::None, cursor: row_of(1) });
}

#[test]
fn ui_state_deletes_only_db_when_a_is_pressed_at_once_on_exported_capture() {
    let list = exported_rows();
    let mut ui = UiState::at(Screen::ConfirmDelete { list, what: Deleting::One(1), cursor: 0 });
    let captures = vec![rows()[1].path.clone()];
    let effect = ui.on_button(Buttons::A, None);
    assert_eq!(effect, Effect::Delete { captures, exports: Exports::None, cursor: row_of(1) });
}

#[test]
fn ui_state_deletes_db_and_export_when_second_item_is_picked() {
    let list = exported_rows();
    let exports = list[1].exports.clone();
    let mut ui = UiState::at(Screen::ConfirmDelete {
        list: list.clone(),
        what: Deleting::One(1),
        cursor: 0,
    });
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None);
    assert_eq!(ui.screen, Screen::ConfirmDelete { list, what: Deleting::One(1), cursor: 1 });
    let effect = ui.on_button(Buttons::A, None);
    let captures = vec![rows()[1].path.clone()];
    let exports = Exports::These(exports);
    assert_eq!(effect, Effect::Delete { captures, exports, cursor: row_of(1) });
}

#[test]
fn ui_state_deletes_as_asked_when_a_is_pressed_on_each_list_confirm() {
    let every = paths(&rows());
    for (what, captures, exports, cursor) in [
        (Deleting::Dbs, every.clone(), Exports::None, CAPTURES_DELETE_DBS),
        (Deleting::Exports, Vec::new(), Exports::All, CAPTURES_DELETE_EXPORTS),
        (Deleting::DbsAndExports, every.clone(), Exports::All, CAPTURES_DELETE_BOTH),
    ] {
        let mut ui = UiState::at(Screen::ConfirmDelete { list: rows(), what, cursor: 0 });
        assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None, "{what:?}");
        let effect = ui.on_button(Buttons::A, None);
        assert_eq!(effect, Effect::Delete { captures, exports, cursor }, "{what:?}");
    }
}

#[test]
fn ui_state_says_not_deleted_and_goes_back_when_b_is_pressed_on_confirm() {
    for (what, back) in [
        (Deleting::One(1), Screen::CaptureActions { list: rows(), at: 1, cursor: ACTION_DELETE }),
        (Deleting::Dbs, Screen::Captures { list: rows(), cursor: CAPTURES_DELETE_DBS }),
        (Deleting::Exports, Screen::Captures { list: rows(), cursor: CAPTURES_DELETE_EXPORTS }),
        (Deleting::DbsAndExports, Screen::Captures { list: rows(), cursor: CAPTURES_DELETE_BOTH }),
    ] {
        let mut ui = UiState::at(Screen::ConfirmDelete { list: rows(), what, cursor: 0 });
        assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw, "{what:?}");
        assert_eq!(ui.screen, back, "{what:?}");
        assert_eq!(ui.notice(None), Some(wording::NOT_DELETED), "{what:?}");
    }
}

#[test]
fn ui_state_clears_notice_when_a_or_b_is_pressed_on_actions() {
    for button in [Buttons::A, Buttons::B] {
        let mut ui =
            UiState::at(Screen::ConfirmDelete { list: rows(), what: Deleting::One(0), cursor: 0 });
        ui.on_button(Buttons::B, None);
        assert_eq!(ui.notice(None), Some(wording::NOT_DELETED));
        ui.on_button(Buttons::UP, None);
        assert_eq!(ui.notice(None), Some(wording::NOT_DELETED), "moving keeps it");
        ui.on_button(button, None);
        assert_eq!(ui.notice(None), None, "{button:?}");
    }
}
