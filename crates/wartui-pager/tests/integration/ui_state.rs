//! What each button does on each screen, and what reaches the capture through `steer`: each test
//! that steers builds `Controls::new(tx, settings, Vec::new())` and reads what arrives on `rx`.

use crate::common;

use std::path::PathBuf;
use std::sync::Arc;

use crate::common::{every_pair_failure, every_pair_step, fleet_of, paired, stopped_stats, view};
use pagerctl::{Buttons, EventKind};
use tokio::sync::mpsc;
use wartui_app::capture::{CaptureRow, Exports, Uploads, started};
use wartui_app::follow::{Outcome, Report};
use wartui_app::ops::PairFailure;
use wartui_app::session::Controls;
use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::settings::{
    Config, Link, PagerKeepRadius, PagerMapRefresh, PagerSavedStreets, PagerScreen, PagerWifiMode,
    Settings, SettingsEdit, SettingsStore,
};
use wartui_app::view::View;
use wartui_bridge::remember::BridgeMemory;
use wartui_core::engine::{Command, NO_CARRIER, PowerAnswer, Snapshot};
use wartui_core::gps::{Gps, GpsStatus};
use wartui_core::record::HostLink;
use wartui_core::source::SourceState;
use wartui_core::store::{UploadRecord, UploadSite};
use wartui_desktop::config::ConfigFile;
use wartui_pager::capture::Summary;
use wartui_pager::fonts::Fonts;
use wartui_pager::map::{Camera, LIVE_ZOOM, Projected, World, ZOOMS};
use wartui_pager::screen::{self, Item};
use wartui_pager::steer::{self, steer};
use wartui_pager::ui::{
    ACTION_DELETE, ACTION_MAP, Back, Borrow, CAPTURES_DELETE_BOTH, CAPTURES_DELETE_DBS,
    CAPTURES_DELETE_EXPORTS, CAPTURES_FIRST, Deleting, Effect, HOLD_MS, HOME_ROWS, HomeItem,
    HomeLink, MENU, MENU_FAULTS, MENU_MAP, MENU_SETTINGS, MENU_STOP, MapOf, MapScreen, NOTICE_MS,
    OWN_ROWS, PAGE_ROWS, Page, PageStage, PairPage, ROWS, Screen, Seen, SettingsRow, StopConfirm,
    Target, Tone, UiState, ZOOM_REPEAT_MS, home_items, settings_rows,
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
fn ui_state_starts_wifi_bt_capture_when_left_or_right_then_a_is_pressed_on_start() {
    for button in [Buttons::LEFT, Buttons::RIGHT] {
        let mut ui = UiState::new();
        ui.say("the link closed".to_owned(), None);
        assert_eq!(ui.on_button(button, None), Effect::Redraw, "{button:?}");
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start }, "{button:?}");
        assert!(ui.scan_bluetooth, "{button:?}");
        // The mode changes and nothing else does.
        assert!(ui.notice.is_some(), "{button:?}");
        assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture { bluetooth: true });
        assert_eq!(ui.screen, Screen::Connecting);
        assert_eq!(ui.notice, None);
    }
}

#[test]
fn ui_state_returns_to_wifi_when_mode_is_changed_twice_on_start() {
    let mut ui = UiState::new();
    press(&mut ui, &[Buttons::RIGHT, Buttons::RIGHT], None);
    assert!(!ui.scan_bluetooth);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture { bluetooth: false });
}

#[test]
fn ui_state_keeps_scan_mode_when_home_returns_after_a_capture() {
    let mut ui = UiState::new();
    press(&mut ui, &[Buttons::RIGHT], None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture { bluetooth: true });
    ui.started();
    ui.home(Some("the link closed".to_owned()));
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
    assert!(ui.scan_bluetooth);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture { bluetooth: true });
}

#[test]
fn ui_state_goes_home_and_cancels_when_b_is_pressed_on_connecting() {
    let mut ui = UiState::at(Screen::Connecting);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::CancelConnect);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
}

#[test]
fn ui_state_quits_when_a_is_pressed_on_exit() {
    let mut ui = UiState::new();
    press(&mut ui, &[Buttons::DOWN; 4], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Exit });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Quit);
}

#[test]
fn ui_state_exits_unasked_when_no_upload_is_sending() {
    // An upload over or never started, preparing, or asking.
    for stage in [PageStage::Ended, PageStage::Working, PageStage::Confirm] {
        let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Exit });
        assert_eq!(ui.on_button(Buttons::A, None), Effect::Quit);
        assert!(ui.exits(stage), "{stage:?}");
    }
}

#[test]
fn ui_state_asks_before_exit_when_upload_is_sending() {
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Exit });
    let page = |stage| Page { title: String::new(), lines: Vec::new(), stage };
    // The last capture asks too: it is cut off as any is.
    for left in [2, 0] {
        assert_eq!(ui.on_button(Buttons::A, None), Effect::Quit);
        assert!(!ui.exits(PageStage::Sending { left }));
        assert_eq!(ui.screen, Screen::ConfirmExit { left });
        for button in [Buttons::UP, Buttons::DOWN, Buttons::LEFT, Buttons::RIGHT] {
            assert_eq!(ui.on_button(button, None), Effect::None);
        }
        assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Exit });
    }

    assert_eq!(ui.on_button(Buttons::A, None), Effect::Quit);
    assert!(!ui.exits(PageStage::Sending { left: 2 }));
    ui.upload_page(page(PageStage::Sending { left: 1 }));
    assert_eq!(ui.screen, Screen::ConfirmExit { left: 1 });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Quit);
    assert!(ui.exits(PageStage::Sending { left: 1 }), "answered");
}

#[test]
fn ui_state_returns_home_saying_how_when_upload_ends_with_exit_confirm_up() {
    let mut ui = UiState::at(Screen::ConfirmExit { left: 0 });
    ui.upload_page(Page { title: String::new(), lines: Vec::new(), stage: PageStage::Ended });
    ui.upload_ended(&[UploadSite::Wigle], &[], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Exit });
    assert_eq!(ui.notice_in(None), Some(("upload: WiGLE failed", Tone::Fault)));
}

#[test]
fn ui_state_keeps_home_cursor_in_menu_when_moved_past_either_end() {
    let mut ui = UiState::new();
    press(&mut ui, &[Buttons::UP; 2], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Link });
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::None);
    press(&mut ui, &[Buttons::DOWN; 5], None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Exit });
}

/// Home over Bluetooth.
fn over_bluetooth() -> UiState {
    let mut ui = UiState::new();
    ui.link = HomeLink::Bluetooth;
    ui
}

/// The pairing screen of `ui`.
fn pair_page(ui: &UiState) -> &PairPage {
    let Screen::Pairing(page) = &ui.screen else { panic!("{:?}", ui.screen) };
    page
}

#[test]
fn home_offers_pairing_only_when_the_link_is_bluetooth() {
    use HomeItem::{Captures, Exit, Link as LinkRow, Map, Pair, Settings, Start};
    let usb = [LinkRow, Start, Map, Captures, Settings, Exit];
    assert_eq!(home_items(HomeLink::Usb), usb);
    assert_eq!(home_items(HomeLink::None), usb);
    let bluetooth = [LinkRow, Pair, Start, Map, Captures, Settings, Exit];
    assert_eq!(home_items(HomeLink::Bluetooth), bluetooth);
}

#[test]
fn ui_state_cycles_link_and_saves_nothing_when_left_right_or_a_is_pressed_on_it() {
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Link });
    let presses = [
        (Buttons::RIGHT, HomeLink::Bluetooth),
        (Buttons::RIGHT, HomeLink::None),
        (Buttons::RIGHT, HomeLink::Usb),
        (Buttons::LEFT, HomeLink::None),
        (Buttons::LEFT, HomeLink::Bluetooth),
        (Buttons::LEFT, HomeLink::Usb),
        (Buttons::A, HomeLink::Bluetooth),
        (Buttons::A, HomeLink::None),
        (Buttons::A, HomeLink::Usb),
    ];
    for (button, link) in presses {
        assert_eq!(ui.on_button(button, None), Effect::Redraw, "{button:?}");
        assert_eq!(ui.link, link);
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Link }, "the cursor stays");
    }
}

#[test]
fn ui_state_saves_the_shown_link_once_when_the_cursor_leaves_it_after_steps() {
    let ways = [
        (vec![Buttons::RIGHT], HomeLink::Bluetooth, HomeItem::Pair),
        (vec![Buttons::A, Buttons::A], HomeLink::None, HomeItem::Start),
        (vec![Buttons::LEFT], HomeLink::None, HomeItem::Start),
        (vec![Buttons::RIGHT; 3], HomeLink::Usb, HomeItem::Start),
    ];
    for (steps, link, below) in ways {
        let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Link });
        press(&mut ui, &steps, None);
        // Neither moves the cursor.
        assert_eq!(ui.on_button(Buttons::UP, None), Effect::None, "{steps:?}");
        assert_eq!(ui.on_button(Buttons::B, None), Effect::None, "{steps:?}");
        assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::SaveLink(link), "{steps:?}");
        assert_eq!(ui.screen, Screen::Home { cursor: below }, "{steps:?}");
        assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw, "{steps:?}");
    }
}

#[test]
fn ui_state_saves_no_link_when_the_cursor_leaves_it_unstepped() {
    for link in HomeLink::ALL {
        let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Link });
        ui.link = link;
        assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw, "{link:?}");
    }
}

#[test]
fn ui_state_saves_no_link_again_when_the_cursor_comes_back_and_leaves_unstepped() {
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Link });
    let left = press(&mut ui, &[Buttons::RIGHT, Buttons::DOWN], None);
    assert_eq!(left, Effect::SaveLink(HomeLink::Bluetooth));
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Link });
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
}

#[test]
fn ui_state_still_saves_the_link_when_a_notice_page_opens_before_the_cursor_leaves_it() {
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Link });
    press(&mut ui, &[Buttons::LEFT], None);
    ui.upload_ended(&[UploadSite::Wigle], &[], None);
    let page = Page { title: String::new(), lines: Vec::new(), stage: PageStage::Ended };
    ui.page_notice(None, |_, _, _| Some(page));
    assert!(matches!(ui.screen, Screen::HomeNotice { .. }), "{:?}", ui.screen);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::SaveLink(HomeLink::None));
}

#[test]
fn home_link_is_none_when_the_pager_captures_with_no_device() {
    let mut saved = Config::default();
    assert_eq!(HomeLink::saved(&saved), HomeLink::Usb);
    saved.bridge.link = Some(Link::Bluetooth);
    assert_eq!(HomeLink::saved(&saved), HomeLink::Bluetooth);
    saved.pager.device = Some(true);
    assert_eq!(HomeLink::saved(&saved), HomeLink::Bluetooth);
    // The link stays saved under it, for `wartui run` and for the way back.
    saved.pager.device = Some(false);
    assert_eq!(HomeLink::saved(&saved), HomeLink::None);
}

#[test]
fn ui_state_stays_on_home_when_a_capture_with_no_device_is_started() {
    let mut ui = UiState::new();
    ui.link = HomeLink::None;
    ui.scan_bluetooth = true;
    ui.say("the link closed".to_owned(), None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture { bluetooth: true });
    // Nothing connects, and the loop may say here what is missing.
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
    assert_eq!(ui.notice(None), None);
    for link in [HomeLink::Usb, HomeLink::Bluetooth] {
        let mut ui = UiState::new();
        ui.link = link;
        assert_eq!(ui.on_button(Buttons::A, None), Effect::StartCapture { bluetooth: false });
        assert_eq!(ui.screen, Screen::Connecting, "{link:?}");
    }
}

#[test]
fn ui_state_locks_every_device_row_when_capture_has_no_device() {
    let snapshot = common::without_device(SourceState::Running, None);
    let (controls, mut rx) = controls(Settings::default());
    let mut ui = UiState::at(Screen::Menu { cursor: MENU_SETTINGS });
    let live = common::no_device(&snapshot);
    let effect = ui.on_button(Buttons::A, Some(&live));
    steer(&mut ui, effect, &controls, &snapshot, HostLink::None);
    let Screen::Settings { form: Some(form), .. } = &ui.screen else { panic!("{:?}", ui.screen) };
    for row in [Row::Pool, Row::Planner, Row::Fan, Row::WardriveEsp, Row::SdLog, Row::SdSpeed] {
        assert_eq!(form.lock(row, &live), Some(Lock::NoBridge), "{row:?}");
    }
    // An apply saves the Pager's own rows, and asks nothing of a device.
    assert_eq!(ui.on_button(Buttons::A, Some(&live)), Effect::Apply);
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::None);
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_SETTINGS });
    assert_eq!(sent(&mut rx), []);
}

#[test]
fn ui_state_keeps_link_when_left_or_right_is_pressed_on_another_item() {
    for &cursor in home_items(HomeLink::Bluetooth).iter().filter(|item| **item != HomeItem::Link) {
        let mut ui = over_bluetooth();
        ui.screen = Screen::Home { cursor };
        // Start's scan mode changes, and nothing else does.
        let changes = if cursor == HomeItem::Start { Effect::Redraw } else { Effect::None };
        assert_eq!(ui.on_button(Buttons::LEFT, None), changes, "{cursor:?}");
        assert_eq!(ui.on_button(Buttons::RIGHT, None), changes, "{cursor:?}");
        assert_eq!(ui.link, HomeLink::Bluetooth);
        assert_eq!(ui.screen, Screen::Home { cursor });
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
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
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
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
}

#[test]
fn ui_state_goes_home_when_a_or_b_is_pressed_on_a_pairing_made() {
    for button in [Buttons::A, Buttons::B] {
        let mut ui = UiState::at(Screen::Pairing(PairPage::default()));
        ui.pair_ended(&Ok(paired(false)));
        let end = pair_page(&ui).end.as_ref().expect("ended");
        assert_eq!((end.text.as_str(), end.tone), ("paired with 9D:6C", Tone::Ok));
        assert_eq!(ui.on_button(button, None), Effect::Home);
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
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
            assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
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
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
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
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
}

#[test]
fn ui_state_shows_refusal_and_goes_home_when_b_is_pressed() {
    let mut ui = UiState::new();
    ui.on_button(Buttons::A, None);
    ui.refused("the file exists".to_owned());
    assert_eq!(ui.screen, Screen::Refused { why: "the file exists".to_owned() });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
}

#[test]
fn ui_state_clears_home_notice_when_capture_starts_again() {
    let mut ui = UiState::new();
    ui.home(Some("the link closed".to_owned()));
    assert_eq!(ui.notice(None), Some("the link closed"));
    ui.on_button(Buttons::A, None);
    assert_eq!(ui.notice(None), None);
}

/// Home over `link`, the cursor on `cursor`, saying `notice`, as the loop puts it up before a
/// frame: on a page of its own when Home's lines do not hold it.
fn home_saying(link: HomeLink, cursor: HomeItem, notice: &str) -> UiState {
    let fonts = Fonts::load().expect("the atlas");
    let mut ui = UiState::at(Screen::Home { cursor });
    ui.link = link;
    ui.say(notice.to_owned(), None);
    ui.page_notice(None, |link, text, tone| screen::home_notice_page(&fonts, link, text, tone));
    ui
}

#[test]
fn ui_state_keeps_notice_on_home_when_home_holds_it() {
    for link in HomeLink::ALL {
        let ui = home_saying(link, HomeItem::Map, "the link closed");
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Map }, "{link:?}");
        assert_eq!(ui.notice(None), Some("the link closed"), "{link:?}");
    }
}

#[test]
fn ui_state_opens_notice_page_when_notice_is_too_long_for_home_over_bluetooth() {
    let long = common::LONG_REASON.repeat(2);
    let ui = home_saying(HomeLink::Bluetooth, HomeItem::Map, &long);
    let Screen::HomeNotice { page, scroll, cursor } = &ui.screen else {
        panic!("{:?}", ui.screen);
    };
    assert_eq!((*scroll, *cursor), (0, HomeItem::Map));
    assert_eq!(page.title, wording::HOME_TITLE);
    assert_eq!(page.stage, PageStage::Ended);
    // Every word, in the notice's tone: wrapped, never cut.
    let lines: Vec<&str> = page.lines.iter().map(|(line, _)| line.as_str()).collect();
    assert!(lines.len() > 1, "{lines:?}");
    assert_eq!(lines.join(" "), wording::ascii(&long));
    assert!(page.lines.iter().all(|(_, tone)| *tone == Tone::Fault), "{:?}", page.lines);
    // The page took the notice.
    assert_eq!(ui.notice(None), None);
}

#[test]
fn ui_state_returns_home_with_notice_cleared_when_a_or_b_is_pressed_on_notice_page() {
    for button in [Buttons::A, Buttons::B] {
        let long = common::LONG_REASON.repeat(2);
        let mut ui = home_saying(HomeLink::Bluetooth, HomeItem::Captures, &long);
        assert!(matches!(ui.screen, Screen::HomeNotice { .. }), "{:?}", ui.screen);
        assert_eq!(ui.on_button(button, None), Effect::Redraw);
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Captures });
        assert_eq!(ui.notice(None), None);
        // Nothing is said, so the next frame keeps Home.
        let fonts = Fonts::load().expect("the atlas");
        ui.page_notice(None, |link, text, tone| screen::home_notice_page(&fonts, link, text, tone));
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Captures });
    }
}

#[test]
fn ui_state_scrolls_notice_page_by_a_line_when_up_or_down_is_pressed() {
    let mut ui = home_saying(HomeLink::Bluetooth, HomeItem::Start, &common::LONG_REASON.repeat(6));
    let last = match &ui.screen {
        Screen::HomeNotice { page, .. } => page.lines.len() - 1,
        other => panic!("{other:?}"),
    };
    let scroll = |ui: &UiState| match ui.screen {
        Screen::HomeNotice { scroll, .. } => scroll,
        ref other => panic!("{other:?}"),
    };
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(scroll(&ui), 1);
    press(&mut ui, &vec![Buttons::DOWN; last + 3], None);
    assert_eq!(scroll(&ui), last);
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::Redraw);
    assert_eq!(scroll(&ui), last - 1);
    // Left and right do nothing on the page.
    assert_eq!(press(&mut ui, &[Buttons::LEFT, Buttons::RIGHT], None), Effect::None);
}

#[test]
fn ui_state_keeps_notice_where_it_is_when_a_screen_other_than_home_is_up() {
    let fonts = Fonts::load().expect("the atlas");
    let long = common::LONG_REASON.repeat(3);
    for up in [Screen::Connecting, Screen::Captures { list: Vec::new(), cursor: 0 }] {
        let mut ui = UiState::at(up.clone());
        ui.link = HomeLink::Bluetooth;
        ui.say(long.clone(), None);
        ui.page_notice(None, |link, text, tone| screen::home_notice_page(&fonts, link, text, tone));
        assert_eq!(ui.screen, up);
        assert_eq!(ui.notice(None), Some(long.as_str()));
    }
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
        Screen::Home { cursor: HomeItem::Start },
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
        Screen::ConfirmExit { left: 2 },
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
fn ui_state_walks_menu_without_an_upload_when_down_is_pressed() {
    // A capture is uploaded once it has ended, from its Summary or Captures.
    assert_eq!(MENU, ["GPS", "Map", "Settings", "Faults and notes", "Stop capture"]);
    let view = seven();
    let mut ui = UiState::at(Screen::Menu { cursor: 0 });
    for (cursor, item) in MENU.iter().enumerate().skip(1) {
        assert_eq!(ui.on_button(Buttons::DOWN, Some(&view)), Effect::Redraw);
        assert_eq!(ui.screen, Screen::Menu { cursor });
        let effect = UiState::at(ui.screen.clone()).on_button(Buttons::A, Some(&view));
        assert!(!matches!(effect, Effect::Upload(_)), "{item}: {effect:?}");
    }
}

#[test]
fn ui_state_opens_faults_when_picked_and_returns_to_menu_when_b_is_pressed() {
    let view = seven();
    let mut ui = UiState::at(Screen::Menu { cursor: 0 });
    press(&mut ui, &[Buttons::DOWN; MENU_FAULTS], Some(&view));
    assert_eq!(ui.on_button(Buttons::A, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Faults { scroll: 0 });
    assert_eq!(ui.on_button(Buttons::B, Some(&view)), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_FAULTS });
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
    press(&mut ui, &[Buttons::DOWN; MENU_STOP + 2], Some(&view));
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_STOP });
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
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_STOP });
}

#[test]
fn ui_state_goes_home_when_b_is_pressed_on_summary() {
    let mut ui = UiState::at(Screen::Summary(Summary::default()));
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
}

/// A stopped capture's summary.
fn stopped() -> Summary {
    let file = "wartui-2026-12-05-14-30-07.db";
    Summary {
        file: file.to_owned(),
        path: PathBuf::from("/root/loot/wartui").join(file),
        stats: Some(stopped_stats(true)),
        written: 1_234,
        ..Summary::default()
    }
}

#[test]
fn ui_state_asks_upload_of_its_capture_when_a_is_pressed_on_summary() {
    let mut ui = UiState::at(Screen::Summary(stopped()));
    ui.say(wording::NOT_UPLOADED.to_owned(), None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Upload(Target::Capture(stopped().path)));
    let Screen::Upload { page, back, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
    assert_eq!(page.stage, PageStage::Working);
    assert_eq!(*back, Back::Summary(Box::new(stopped())));
    assert_eq!(ui.notice(None), None, "the last upload's word goes");
}

#[test]
fn ui_state_returns_to_summary_from_every_stage_when_upload_was_asked_there() {
    for (stage, button, effect, said) in [
        (PageStage::Working, Buttons::B, Effect::CancelUpload, None),
        (PageStage::Confirm, Buttons::B, Effect::CancelUpload, Some("not uploaded")),
        (PageStage::Sending { left: 0 }, Buttons::B, Effect::Redraw, None),
        (PageStage::Sending { left: 2 }, Buttons::B, Effect::Redraw, None),
        (PageStage::Ended, Buttons::A, Effect::Redraw, None),
        (PageStage::Ended, Buttons::B, Effect::Redraw, None),
    ] {
        let mut ui = UiState::at(Screen::Summary(stopped()));
        ui.on_button(Buttons::A, None);
        ui.upload_page(Page { title: "Upload".to_owned(), lines: Vec::new(), stage });
        assert_eq!(ui.on_button(button, None), effect, "{stage:?}");
        assert_eq!(ui.screen, Screen::Summary(stopped()), "{stage:?}");
        assert_eq!(ui.notice(None), said, "{stage:?}");
        // The notice is the Summary's: B goes Home without it.
        assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
        assert_eq!(
            (&ui.screen, ui.notice(None)),
            (&Screen::Home { cursor: HomeItem::Start }, None)
        );
    }
}

/// The page of an upload that is sending.
fn sending_page() -> Page {
    let lines = vec![("WiGLE sending".to_owned(), Tone::Text)];
    Page { title: "Uploading".to_owned(), lines, stage: PageStage::Sending { left: 0 } }
}

/// Each screen with an upload item, the cursor on it, what A there asks for, and where B on the
/// upload's page returns to.
fn upload_items() -> Vec<(Screen, Target, Screen)> {
    let captures = |cursor| Screen::Captures { list: rows(), cursor };
    let summary = Screen::Summary(stopped());
    let mut items = vec![
        (summary.clone(), Target::Capture(stopped().path), summary),
        (captures(0), Target::AllNew(paths(&rows())), captures(0)),
    ];
    items.extend(rows().into_iter().enumerate().map(|(at, row)| {
        let actions = Screen::CaptureActions { list: rows(), at, cursor: 0 };
        (actions, Target::Capture(row.path), captures(row_of(at)))
    }));
    items
}

/// Press A on `asked`, which asks for `target`, and answer as the loop does with an upload in
/// progress.
fn ask_with_upload_in_progress(ui: &mut UiState, target: &Target) {
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Upload(target.clone()));
    ui.upload_busy(sending_page());
}

#[test]
fn ui_state_shows_upload_in_progress_when_a_answers_its_notice() {
    for (asked, target, back) in upload_items() {
        let mut ui = UiState::at(asked.clone());
        ask_with_upload_in_progress(&mut ui, &target);
        assert_eq!(ui.screen, asked, "the same list, row and stats");
        assert_eq!(ui.notice_in(None), Some((wording::UPLOAD_BUSY, Tone::Warning)));

        ask_with_upload_in_progress(&mut ui, &target);
        let Screen::Upload { page, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
        assert_eq!(*page, sending_page());
        assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw, "it goes on");
        assert_eq!((&ui.screen, ui.notice(None)), (&back, None));
    }
}

#[test]
fn ui_state_asks_for_its_own_upload_when_the_one_in_progress_has_ended() {
    for (asked, target, _) in upload_items() {
        let mut ui = UiState::at(asked.clone());
        ask_with_upload_in_progress(&mut ui, &target);
        ui.upload_ended(&[], &[], None);
        assert_eq!(ui.screen, asked);
        assert_eq!(ui.notice_in(None), Some(("upload finished", Tone::Ok)));
        assert_eq!(ui.on_button(Buttons::A, None), Effect::Upload(target.clone()));
        let Screen::Upload { page, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
        assert_eq!(page.stage, PageStage::Working, "its own prepare, not the old page");
        // One in progress again is said again: the end took the first notice's place.
        ui.upload_busy(sending_page());
        assert_eq!(ui.screen, asked);
    }
}

#[test]
fn ui_state_says_upload_in_progress_again_when_another_notice_took_its_place() {
    let actions = Screen::CaptureActions { list: rows(), at: 0, cursor: 0 };
    let target = Target::Capture(rows()[0].path.clone());
    let mut ui = UiState::at(actions.clone());
    ask_with_upload_in_progress(&mut ui, &target);
    ui.say(wording::NOT_DELETED.to_owned(), None);
    ask_with_upload_in_progress(&mut ui, &target);
    assert_eq!((&ui.screen, ui.notice(None)), (&actions, Some(wording::UPLOAD_BUSY)));
}

#[test]
fn ui_state_does_other_items_action_when_upload_in_progress_was_said() {
    let first = rows()[0].path.clone();
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 0, cursor: 0 });
    ask_with_upload_in_progress(&mut ui, &Target::Capture(first.clone()));
    ui.on_button(Buttons::DOWN, None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Export(first));

    // A capture's row opens its actions, where the upload is said again.
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: 0 });
    ask_with_upload_in_progress(&mut ui, &Target::AllNew(paths(&rows())));
    press(&mut ui, &[Buttons::DOWN; CAPTURES_FIRST], None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
    let actions = Screen::CaptureActions { list: rows(), at: 0, cursor: 0 };
    assert_eq!((&ui.screen, ui.notice(None)), (&actions, None));
    ask_with_upload_in_progress(&mut ui, &Target::Capture(rows()[0].path.clone()));
    assert_eq!((&ui.screen, ui.notice(None)), (&actions, Some(wording::UPLOAD_BUSY)));
}

/// Captures up on the first capture's row, reading again once and no more: its ticket.
fn rereads_once_on_first_row(ui: &mut UiState) -> u64 {
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(0) });
    let ticket = ui.refresh_captures().expect("a fresh read");
    assert_eq!(ui.refresh_captures(), None, "one read an end");
    ticket
}

/// The list read after an upload: its first capture's last upload is new.
fn fresh_rows() -> Vec<CaptureRow> {
    let mut list = rows();
    let last = UploadRecord { jobs: "42".to_owned(), uploaded_at_ms: 1, rows: 2 };
    list[0].uploads = Uploads::Read { wdgwars: Some(last), wigle: None, test_data: false };
    list
}

#[test]
fn ui_state_rereads_captures_on_the_way_back_when_upload_ended_on_a_screen_holding_them() {
    let actions = |cursor| Screen::CaptureActions { list: rows(), at: 0, cursor };
    let one = Screen::ConfirmDelete { list: rows(), what: Deleting::One(0), cursor: 0 };
    let map = Screen::Map(Box::new(MapScreen::saved(rows(), 0)));
    for (screen, backs, said) in [
        (actions(0), 1, "upload: WiGLE failed"),
        (one, 2, "not deleted; upload: WiGLE failed"),
        (map, 2, "upload: WiGLE failed"),
    ] {
        for ended in [true, false] {
            let mut ui = UiState::at(screen.clone());
            if ended {
                ui.upload_ended(&[UploadSite::Wigle], &[], None);
                assert_eq!(ui.screen, screen, "the operator stays where they are");
            }
            for _ in 0..backs {
                assert_eq!(ui.refresh_captures(), None, "not until Captures is up");
                assert_eq!(ui.on_input(Buttons::B, EventKind::Press, 0, None), Effect::Redraw);
            }
            if !ended {
                assert_eq!(ui.refresh_captures(), None, "nothing new: {screen:?}");
                continue;
            }
            assert_eq!(ui.notice(None), Some(said));
            let ticket = rereads_once_on_first_row(&mut ui);
            assert!(ui.captures_read(ticket, Ok(fresh_rows())));
            assert_eq!(ui.screen, Screen::Captures { list: fresh_rows(), cursor: row_of(0) });
            assert_eq!(ui.notice(None), Some(said));
            // Captures is where it ends: A or B clears it.
            ui.on_button(Buttons::A, None);
            assert_eq!(ui.notice(None), None);
        }
    }
}

#[test]
fn ui_state_rereads_captures_when_upload_ended_on_confirm_of_a_delete_of_every_db() {
    let confirm = Screen::ConfirmDelete { list: rows(), what: Deleting::Dbs, cursor: 0 };
    let mut ui = UiState::at(confirm);
    ui.upload_ended(&[], &[], None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: CAPTURES_DELETE_DBS });
    assert_eq!(ui.notice(None), Some("not deleted; upload finished"));
    let ticket = ui.refresh_captures().expect("a fresh read");
    assert!(ui.captures_read(ticket, Ok(fresh_rows())));
    let shown = Screen::Captures { list: fresh_rows(), cursor: CAPTURES_DELETE_DBS };
    assert_eq!((&ui.screen, ui.notice(None)), (&shown, Some("not deleted; upload finished")));
}

#[test]
fn ui_state_rereads_captures_when_upload_ended_and_another_is_not_confirmed() {
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 0, cursor: 0 });
    ui.upload_ended(&[], &[], None);
    ui.on_button(Buttons::A, None);
    let page = Page { title: "Upload?".to_owned(), lines: Vec::new(), stage: PageStage::Confirm };
    ui.upload_page(page);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::CancelUpload);
    rereads_once_on_first_row(&mut ui);
    assert_eq!(ui.notice(None), Some("not uploaded"));
}

#[test]
fn ui_state_rereads_captures_when_upload_left_with_b_ends_on_captures() {
    let mut ui = upload_at(
        PageStage::Sending { left: 0 },
        Back::Captures { list: rows(), cursor: row_of(0) },
    );
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    assert_eq!(ui.refresh_captures(), None, "still sending");
    ui.upload_ended(&[], &[], None);
    rereads_once_on_first_row(&mut ui);
    assert_eq!(ui.notice(None), Some("upload finished"));
}

#[test]
fn ui_state_keeps_upload_end_when_it_ended_on_a_screen_captures_are_opened_from() {
    // Neither needs another read: the one that opens Captures begins after the end.
    let page = Page { title: "Exported".to_owned(), lines: Vec::new(), stage: PageStage::Ended };
    let exported = Screen::Exported { page, scroll: 0, list: rows(), at: 0 };
    let delete = Screen::ConfirmDelete { list: rows(), what: Deleting::One(0), cursor: 0 };
    for (screen, deleted, said) in [
        (exported, None, "upload: WiGLE failed"),
        (delete, Some("deleted 1 capture"), "deleted 1 capture; upload: WiGLE failed"),
    ] {
        let mut ui = UiState::at(screen);
        ui.upload_ended(&[UploadSite::Wigle], &[], None);
        ui.on_button(Buttons::A, None);
        let ticket = ui.read_captures(row_of(0), deleted.map(str::to_owned));
        assert_eq!(ui.refresh_captures(), None);
        assert!(ui.captures_read(ticket, Ok(fresh_rows())));
        assert_eq!(ui.screen, Screen::Captures { list: fresh_rows(), cursor: row_of(0) });
        assert_eq!(ui.notice(None), Some(said));
        assert_eq!(ui.refresh_captures(), None);
    }
}

#[test]
fn ui_state_never_sends_when_summary_upload_is_not_confirmed() {
    // A sends on the confirm alone, however often it is pressed elsewhere.
    for stage in [PageStage::Working, PageStage::Sending { left: 0 }, PageStage::Ended] {
        let mut ui = UiState::at(Screen::Summary(stopped()));
        assert_ne!(ui.on_button(Buttons::A, None), Effect::SendUpload);
        assert_eq!(ui.on_button(Buttons::A, None), Effect::None, "still preparing");
        ui.upload_page(Page { title: "Upload".to_owned(), lines: Vec::new(), stage });
        assert_ne!(ui.on_button(Buttons::A, None), Effect::SendUpload, "{stage:?}");
    }
    let mut ui = UiState::at(Screen::Summary(stopped()));
    ui.on_button(Buttons::A, None);
    let page = Page { title: "Upload".to_owned(), lines: Vec::new(), stage: PageStage::Confirm };
    ui.upload_page(page);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::SendUpload);
}

#[test]
fn ui_state_drops_capture_notice_when_capture_has_stopped() {
    let view = seven();
    let mut ui = UiState::at(Screen::Stopping);
    ui.say("power-cycling N3".to_owned(), Some(view.now_ms));
    ui.stopped(stopped());
    assert_eq!((&ui.screen, ui.notice(None)), (&Screen::Summary(stopped()), None));
    // An upload left sending, which ends on the Summary, says so there.
    ui.upload_ended(&[UploadSite::Wigle], &[], None);
    assert_eq!(ui.notice(None), Some("upload: WiGLE failed"));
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
fn ui_state_shows_reading_screen_when_captures_are_opened() {
    let mut ui = UiState::new();
    let ticket = ui.read_captures(row_of(1), None);
    assert_eq!(ui.screen, Screen::ReadingCaptures { cursor: row_of(1), ticket, said: None });
    // Nothing but B does anything until the list is in.
    for button in [Buttons::A, Buttons::UP, Buttons::DOWN, Buttons::LEFT, Buttons::RIGHT] {
        assert_eq!(ui.on_button(button, None), Effect::None);
    }
}

#[test]
fn ui_state_shows_captures_at_cursor_when_their_read_arrives() {
    let mut ui = UiState::new();
    let ticket = ui.read_captures(row_of(1), None);
    assert!(ui.captures_read(ticket, Ok(rows())));
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
    assert_eq!(ui.notice(None), None);
}

#[test]
fn ui_state_ignores_captures_read_when_b_left_the_reading_screen() {
    let mut ui = UiState::new();
    let ticket = ui.read_captures(0, None);
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
    assert!(!ui.captures_read(ticket, Ok(rows())));
    assert!(!ui.captures_read(ticket, Err(wording::CAPTURES_UNREAD.to_owned())));
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
    assert_eq!(ui.notice(None), None);
}

#[test]
fn ui_state_ignores_captures_read_when_its_ticket_is_stale() {
    let mut ui = UiState::new();
    let first = ui.read_captures(0, None);
    let latest = ui.read_captures(row_of(1), Some("deleted 1 capture".to_owned()));
    assert!(!ui.captures_read(first, Ok(Vec::new())));
    assert!(!ui.captures_read(first, Err(wording::CAPTURES_UNREAD.to_owned())));
    let said = Some("deleted 1 capture".to_owned());
    let waiting = Screen::ReadingCaptures { cursor: row_of(1), ticket: latest, said };
    assert_eq!(ui.screen, waiting);
    assert!(ui.captures_read(latest, Ok(rows())));
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
}

#[test]
fn ui_state_goes_home_with_reason_when_captures_cannot_be_read() {
    let mut ui = UiState::new();
    let ticket = ui.read_captures(0, None);
    assert!(ui.captures_read(ticket, Err(wording::CAPTURES_UNREAD.to_owned())));
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
    assert_eq!(ui.notice_in(None), Some((wording::CAPTURES_UNREAD, Tone::Fault)));
}

#[test]
fn ui_state_goes_home_with_delete_said_first_when_captures_cannot_be_read_after_it() {
    let mut ui =
        UiState::at(Screen::ConfirmDelete { list: rows(), what: Deleting::Dbs, cursor: 0 });
    let ticket = ui.read_captures(CAPTURES_DELETE_DBS, Some("deleted 2 captures".to_owned()));
    assert!(ui.captures_read(ticket, Err(wording::CAPTURES_UNREAD.to_owned())));
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
    assert_eq!(ui.notice(None), Some("deleted 2 captures; could not read the captures"));
}

#[test]
fn ui_state_says_what_delete_did_on_home_when_b_leaves_the_reading_screen() {
    let mut ui =
        UiState::at(Screen::ConfirmDelete { list: rows(), what: Deleting::Dbs, cursor: 0 });
    let ticket = ui.read_captures(CAPTURES_DELETE_DBS, Some("deleted 2 captures".to_owned()));
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Home);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
    assert_eq!(ui.notice(None), Some("deleted 2 captures"));
    // The read lands after B, and changes nothing.
    assert!(!ui.captures_read(ticket, Ok(rows())));
    assert_eq!(ui.notice(None), Some("deleted 2 captures"));
}

#[test]
fn ui_state_keeps_upload_end_beside_delete_said_when_upload_ends_while_reading() {
    let mut ui =
        UiState::at(Screen::ConfirmDelete { list: rows(), what: Deleting::Dbs, cursor: 0 });
    ui.read_captures(CAPTURES_DELETE_DBS, Some("deleted 2 captures".to_owned()));
    ui.upload_ended(&[UploadSite::Wigle], &[], None);
    let ticket = ui.refresh_captures().expect("a fresh read");
    assert!(ui.captures_read(ticket, Ok(rows())));
    assert!(matches!(ui.screen, Screen::Captures { .. }), "{:?}", ui.screen);
    assert_eq!(ui.notice_in(None), Some(("deleted 2 captures; upload: WiGLE failed", Tone::Fault)));
}

#[test]
fn ui_state_keeps_upload_end_when_it_ends_while_captures_are_read() {
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Start });
    ui.read_captures(0, None);
    ui.upload_ended(&[], &[], None);
    let ticket = ui.refresh_captures().expect("a fresh read");
    assert!(ui.captures_read(ticket, Ok(rows())));
    assert_eq!(ui.notice_in(None), Some(("upload finished", Tone::Ok)));
}

#[test]
fn ui_state_says_what_delete_did_when_captures_are_read_after_it() {
    let mut ui =
        UiState::at(Screen::ConfirmDelete { list: rows(), what: Deleting::Dbs, cursor: 0 });
    let ticket = ui.read_captures(CAPTURES_DELETE_DBS, Some("deleted 2 captures".to_owned()));
    assert!(ui.captures_read(ticket, Ok(Vec::new())));
    assert_eq!(ui.screen, Screen::Captures { list: Vec::new(), cursor: CAPTURES_DELETE_DBS });
    assert_eq!(ui.notice(None), Some("deleted 2 captures"));
}

#[test]
fn ui_state_refreshes_captures_keeping_cursor_and_notice_when_upload_ends_on_captures() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: row_of(1) });
    ui.upload_ended(&[UploadSite::Wigle], &[], None);
    let ticket = ui.refresh_captures().expect("Captures is up");
    // The operator moves on while the read runs: the list keeps where they are.
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::Redraw);
    let mut read = rows();
    read[0].bytes = 1;
    assert!(ui.captures_read(ticket, Ok(read.clone())));
    assert_eq!(ui.screen, Screen::Captures { list: read, cursor: row_of(0) });
    assert_eq!(ui.notice(None), Some("upload: WiGLE failed"));
}

#[test]
fn ui_state_clamps_refreshed_cursor_when_captures_are_fewer() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: row_of(1) });
    ui.upload_ended(&[], &[], None);
    let ticket = ui.refresh_captures().expect("Captures is up");
    let one = rows()[..1].to_vec();
    assert!(ui.captures_read(ticket, Ok(one.clone())));
    assert_eq!(ui.screen, Screen::Captures { list: one, cursor: row_of(0) });
}

#[test]
fn ui_state_keeps_list_and_notice_when_refresh_cannot_read_captures() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: row_of(1) });
    ui.upload_ended(&[], &[], None);
    let ticket = ui.refresh_captures().expect("Captures is up");
    assert!(!ui.captures_read(ticket, Err(wording::CAPTURES_UNREAD.to_owned())));
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
    assert_eq!(ui.notice(None), Some("upload finished"));
}

#[test]
fn ui_state_asks_no_refresh_when_captures_are_not_up() {
    let mut ui = UiState::new();
    assert_eq!(ui.refresh_captures(), None);
    ui.upload_ended(&[], &[], None);
    assert_eq!(ui.refresh_captures(), None);
    // Opening them reads them after the end.
    let ticket = ui.read_captures(0, None);
    assert_eq!(ui.refresh_captures(), None);
    assert!(ui.captures_read(ticket, Ok(rows())));
    assert_eq!(ui.refresh_captures(), None);
}

#[test]
fn ui_state_ignores_refresh_when_captures_were_left_before_it_arrived() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: row_of(1) });
    ui.upload_ended(&[], &[], None);
    let ticket = ui.refresh_captures().expect("Captures is up");
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
    let actions = Screen::CaptureActions { list: rows(), at: 1, cursor: 0 };
    assert_eq!(ui.screen, actions);
    assert!(!ui.captures_read(ticket, Ok(Vec::new())));
    assert_eq!(ui.screen, actions);
    // The list they hold is still the old one, so Captures reads again.
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    assert!(ui.refresh_captures().is_some());
}

#[test]
fn ui_state_reads_again_when_upload_ends_on_the_reading_screen() {
    let mut ui = UiState::new();
    let said = Some("deleted 1 capture".to_owned());
    let first = ui.read_captures(row_of(1), said.clone());
    // The read under way may have missed the upload's end.
    ui.upload_ended(&[], &[], None);
    let again = ui.refresh_captures().expect("Captures is being read");
    assert_ne!(again, first);
    let waiting = Screen::ReadingCaptures { cursor: row_of(1), ticket: again, said };
    assert_eq!(ui.screen, waiting);
    assert!(!ui.captures_read(first, Ok(Vec::new())));
    assert!(ui.captures_read(again, Ok(rows())));
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
    assert_eq!(ui.notice(None), Some("deleted 1 capture; upload finished"));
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
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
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
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Start });
    let page = Page { title: "Exported".to_owned(), lines: Vec::new(), stage: PageStage::Ended };
    ui.exported(page);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
}

#[test]
fn ui_state_says_how_upload_ended_when_its_page_is_not_up() {
    let mut ui = UiState::at(Screen::Captures { list: rows(), cursor: 1 });
    ui.upload_ended(&[UploadSite::Wigle], &[], Some(5_000));
    assert_eq!(ui.notice(Some(6_000)), Some("upload: WiGLE failed"));
    assert_eq!(ui.notice_in(Some(6_000)).map(|(_, tone)| tone), Some(Tone::Fault));
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Start });
    ui.upload_ended(&[], &[], None);
    assert_eq!(ui.notice_in(None), Some(("upload finished", Tone::Ok)));
    let unsent = [PathBuf::from("/root/loot/wartui/wartui-2026-12-05-14-30-07.db")];
    ui.upload_ended(&[], &unsent, None);
    let stopped = "upload stopped: 2026-12-05 14:30:07 not sent";
    assert_eq!(ui.notice_in(None), Some((stopped, Tone::Warning)));
}

#[test]
fn ui_state_keeps_quiet_when_upload_ends_with_its_page_up() {
    let back = Back::Captures { list: rows(), cursor: 1 };
    let page =
        Page { title: String::new(), lines: Vec::new(), stage: PageStage::Sending { left: 0 } };
    let mut ui = UiState::at(Screen::Upload { page, scroll: 0, back, stop: StopConfirm::Closed });
    ui.upload_ended(&[], &[], Some(0));
    assert_eq!(ui.notice(Some(0)), None);
}

/// The upload page up at `stage`, asked from `back`.
fn upload_at(stage: PageStage, back: Back) -> UiState {
    let page =
        Page { title: "Upload".to_owned(), lines: vec![("a".to_owned(), Tone::Text)], stage };
    UiState::at(Screen::Upload { page, scroll: 0, back, stop: StopConfirm::Closed })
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
    let mut ui = upload_at(PageStage::Confirm, from_captures());
    assert_eq!(ui.on_button(Buttons::B, None), Effect::CancelUpload);
    assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
    assert_eq!(ui.notice(None), Some("not uploaded"));
}

#[test]
fn ui_state_goes_back_and_stops_nothing_when_b_is_pressed_while_sending() {
    for left in [0, 2] {
        let mut ui = upload_at(PageStage::Sending { left }, from_captures());
        assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
        assert_eq!(ui.screen, Screen::Captures { list: rows(), cursor: row_of(1) });
    }
}

/// The page of an upload that is sending, with `left` captures after the one being sent.
fn sending_with(left: usize) -> Page {
    Page { stage: PageStage::Sending { left }, ..sending_page() }
}

/// The stop confirm up over the page of an upload with `left` captures to go, by A.
fn asking_to_stop(left: usize) -> UiState {
    let mut ui = upload_at(PageStage::Sending { left }, from_captures());
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
    assert_eq!(stop_of(&ui), StopConfirm::Open);
    ui
}

fn stop_of(ui: &UiState) -> StopConfirm {
    let Screen::Upload { stop, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
    *stop
}

#[test]
fn ui_state_stops_upload_only_when_its_confirm_is_answered() {
    let mut ui = asking_to_stop(2);
    // Held, A is one press and one release, and neither the release nor the other buttons answer.
    for button in [Buttons::A, Buttons::B] {
        assert_eq!(ui.on_input(button, EventKind::Release, 0, None), Effect::None);
    }
    for button in [Buttons::UP, Buttons::DOWN, Buttons::LEFT, Buttons::RIGHT] {
        assert_eq!(ui.on_button(button, None), Effect::None);
    }
    assert_eq!(ui.on_button(Buttons::B, None), Effect::Redraw);
    assert_eq!(ui.screen, upload_at(PageStage::Sending { left: 2 }, from_captures()).screen);

    let mut ui = asking_to_stop(2);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::StopUpload);
    ui.upload_page(sending_with(0));
    assert_eq!(stop_of(&ui), StopConfirm::Closed);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None, "asked once");
    // Stopped by A, it ends as any upload does.
    ui.upload_page(Page { stage: PageStage::Ended, ..sending_page() });
    assert_eq!(ui.on_button(Buttons::A, None), Effect::OpenCaptures { cursor: row_of(1) });
}

#[test]
fn ui_state_asks_nothing_when_no_capture_remains_to_stop_before() {
    let mut ui = upload_at(PageStage::Sending { left: 0 }, from_captures());
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(stop_of(&ui), StopConfirm::Closed);
}

#[test]
fn ui_state_only_asks_to_stop_when_a_is_pressed_twice_on_upload_confirm() {
    let mut ui = upload_at(PageStage::Confirm, from_captures());
    assert_eq!(ui.on_button(Buttons::A, None), Effect::SendUpload);
    ui.upload_page(sending_with(2));
    assert_eq!(ui.on_button(Buttons::A, None), Effect::Redraw);
    assert_eq!(stop_of(&ui), StopConfirm::Open);
}

#[test]
fn ui_state_gives_stop_confirm_up_when_upload_moves_past_it() {
    let mut ui = asking_to_stop(2);
    ui.upload_page(sending_with(1));
    assert_eq!(stop_of(&ui), StopConfirm::Open, "its count follows");
    // The last capture starts, then the upload ends: an A meant for the confirm does nothing.
    let ended = Page { stage: PageStage::Ended, ..sending_page() };
    for page in [sending_with(0), ended.clone()] {
        ui.upload_page(page.clone());
        assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
        let Screen::Upload { page: shown, .. } = &ui.screen else { panic!("{:?}", ui.screen) };
        assert_eq!(*shown, page);
    }
    assert_eq!(ui.on_button(Buttons::B, None), Effect::OpenCaptures { cursor: row_of(1) });

    // It can end with no last capture seen, as a send that died does.
    let mut ui = asking_to_stop(2);
    ui.upload_page(ended);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::None);
    assert_eq!(stop_of(&ui), StopConfirm::Overtaken);
}

#[test]
fn ui_state_rereads_captures_when_upload_has_ended() {
    for button in [Buttons::A, Buttons::B] {
        let mut ui = upload_at(PageStage::Ended, from_captures());
        assert_eq!(ui.on_button(button, None), Effect::OpenCaptures { cursor: row_of(1) });
    }
}

#[test]
fn ui_state_scrolls_page_only_as_far_as_last_line_when_down_is_pressed() {
    let lines = ["a", "b", "c"].map(|text| (text.to_owned(), Tone::Text)).to_vec();
    let page = Page { title: "Upload".to_owned(), lines, stage: PageStage::Ended };
    let mut ui = UiState::at(Screen::Upload {
        page,
        scroll: 0,
        back: Back::Summary(Box::default()),
        stop: StopConfirm::Closed,
    });
    press(&mut ui, &[Buttons::DOWN; 5], None);
    assert!(matches!(ui.screen, Screen::Upload { scroll: 2, .. }), "{:?}", ui.screen);
    press(&mut ui, &[Buttons::UP; 5], None);
    assert!(matches!(ui.screen, Screen::Upload { scroll: 0, .. }), "{:?}", ui.screen);
}

#[test]
fn ui_state_keeps_scroll_when_upload_page_is_replaced() {
    let lines = ["a", "b", "c"].map(|text| (text.to_owned(), Tone::Text)).to_vec();
    let page = Page { title: "Upload".to_owned(), lines, stage: PageStage::Confirm };
    let mut ui = UiState::at(Screen::Upload {
        page,
        scroll: 2,
        back: Back::Summary(Box::default()),
        stop: StopConfirm::Closed,
    });
    let next = Page {
        title: "Uploading".to_owned(),
        lines: Vec::new(),
        stage: PageStage::Sending { left: 0 },
    };
    ui.upload_page(next.clone());
    assert_eq!(
        ui.screen,
        Screen::Upload {
            page: next,
            scroll: 2,
            back: Back::Summary(Box::default()),
            stop: StopConfirm::Closed
        }
    );
}

#[test]
fn ui_state_says_whether_anything_changed_when_upload_page_is_replaced() {
    let mut ui = upload_at(PageStage::Sending { left: 2 }, from_captures());
    assert!(ui.upload_page(sending_with(2)));
    assert!(!ui.upload_page(sending_with(2)), "it reads the same");
    assert!(ui.upload_page(sending_with(1)));

    let mut ui = UiState::at(Screen::ConfirmExit { left: 1 });
    assert!(!ui.upload_page(sending_with(1)));
    assert!(ui.upload_page(sending_with(0)));
    let ended = Page { stage: PageStage::Ended, ..sending_page() };
    assert!(ui.upload_page(ended.clone()));
    assert!(!ui.upload_page(ended), "no upload is up");
}

#[test]
fn ui_state_ignores_upload_page_when_no_upload_is_up() {
    let mut ui = UiState::new();
    let page = Page {
        title: "Uploading".to_owned(),
        lines: Vec::new(),
        stage: PageStage::Sending { left: 0 },
    };
    ui.upload_page(page);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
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
    steer(&mut ui, effect, controls, snapshot, HostLink::Usb);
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
    steer(&mut ui, effect, &controls, &snapshot, HostLink::Usb);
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
        steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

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
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_SETTINGS });
}

#[test]
fn ui_state_keeps_settings_open_with_edits_when_engine_is_busy() {
    let snapshot = unlocked();
    let (controls, rx) = controls(Settings::default());
    // An engine that has stopped takes no command.
    drop(rx);
    let mut ui = settings_open(&snapshot, &controls);
    // The screen, the territories, the streets and the map refresh, which are the Pager's own, then
    // past `Pager Bluetooth` to the channels, which go to the engine.
    let keys = [
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::RIGHT,
    ];
    press(&mut ui, &keys, Some(&view(&snapshot)));
    let edited = ui.screen.clone();
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert_eq!(ui.screen, edited, "the edits stay for another A");
    assert_eq!(ui.notice(Some(snapshot.now_ms)), Some(wording::ENGINE_BUSY));
    assert_eq!(ui.pager_screen, PagerScreen::Normal, "not in force either");
    assert!(ui.pager_territories, "not in force either");
    assert!(ui.pager_streets, "not in force either");
    assert_eq!(ui.pager_map_refresh, PagerMapRefresh::Four, "not in force either");
}

#[test]
fn ui_state_cancels_settings_when_b_is_pressed() {
    let snapshot = unlocked();
    let (controls, mut rx) = controls(Settings::default());
    let mut ui = settings_open(&snapshot, &controls);
    let keys = [
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
    ];
    press(&mut ui, &keys, Some(&view(&snapshot)));
    assert_eq!(ui.on_button(Buttons::B, Some(&view(&snapshot))), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_SETTINGS });
    assert!(sent(&mut rx).is_empty());
    assert_eq!(ui.pager_screen, PagerScreen::Normal);
    let reopened = settings_open(&snapshot, &controls);
    assert_eq!(screen_row(&reopened), PagerScreen::Normal, "dropped");
    assert!(streets_row(&reopened), "dropped");
    assert_eq!(map_refresh_row(&reopened), PagerMapRefresh::Four, "dropped");
    assert_eq!(wifi_row(&reopened), PagerWifiMode::Off, "dropped");
}

/// The `map refresh` row's value on the settings `ui` has up.
fn map_refresh_row(ui: &UiState) -> PagerMapRefresh {
    let Screen::Settings { map_refresh, .. } = &ui.screen else { panic!("settings open") };
    *map_refresh
}

#[test]
fn ui_state_steps_map_refresh_row_and_puts_it_in_force_when_settings_are_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    let (controls, _rx) = controls(kept_in(&dir, "wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    assert_eq!(map_refresh_row(&ui), PagerMapRefresh::Four, "absent is four a second");
    press(&mut ui, &[Buttons::DOWN; 3], Some(&view(&snapshot)));
    let mut seen = Vec::new();
    for button in [Buttons::RIGHT, Buttons::RIGHT, Buttons::RIGHT, Buttons::LEFT, Buttons::LEFT] {
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw);
        seen.push(map_refresh_row(&ui));
    }
    use PagerMapRefresh::{Four, One, Two};
    assert_eq!(seen, [One, Two, Four, Two, One]);
    assert_eq!(ui.on_button(Buttons::LEFT, Some(&view(&snapshot))), Effect::Redraw);
    assert_eq!(map_refresh_row(&ui), Four, "wrapping past either end");
    press(&mut ui, &[Buttons::LEFT], Some(&view(&snapshot)));
    assert_eq!(ui.pager_map_refresh, Four, "nothing in force until A");
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

    assert_eq!(ui.pager_map_refresh, Two);
    assert_eq!(controls.settings().saved().pager.map_refresh, Some(Two));
    let text = std::fs::read_to_string(dir.path().join("wartui.toml")).expect("the file");
    assert!(text.contains("map-refresh = \"2hz\""), "{text}");
    // Opened again, the row holds the value in force.
    assert_eq!(map_refresh_row(&reopened(ui, &snapshot, &controls)), Two);
}

#[test]
fn ui_state_puts_map_refresh_in_force_when_either_settings_cannot_save_it() {
    let snapshot = unlocked();
    let (controls, _rx) = controls(Settings::default());
    let mut ui = settings_open(&snapshot, &controls);
    press(&mut ui, &[Buttons::DOWN; 3], Some(&view(&snapshot)));
    press(&mut ui, &[Buttons::RIGHT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert_eq!(ui.pager_map_refresh, PagerMapRefresh::One);
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), NOT_SAVED);

    let mut ui = own_open(&Config::default(), PagerScreen::Normal);
    press(&mut ui, &[Buttons::DOWN, Buttons::DOWN, Buttons::DOWN, Buttons::LEFT], None);
    steer::save_own(&mut ui, &Settings::default());
    assert_eq!(ui.pager_map_refresh, PagerMapRefresh::Two);
    assert_eq!(ui.notice_in(None), NOT_SAVED);
}

/// The `offline radius` row's value on the settings `ui` has up.
fn keep_radius_row(ui: &UiState) -> PagerKeepRadius {
    let Screen::Settings { keep_radius, .. } = &ui.screen else { panic!("settings open") };
    *keep_radius
}

#[test]
fn ui_state_steps_keep_radius_row_and_puts_it_in_force_when_settings_are_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    let (controls, _rx) = controls(kept_in(&dir, "wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    assert_eq!(keep_radius_row(&ui), PagerKeepRadius::Small, "absent is the smallest");
    press(&mut ui, &[Buttons::DOWN; 4], Some(&view(&snapshot)));
    let mut seen = Vec::new();
    for button in [Buttons::RIGHT, Buttons::RIGHT, Buttons::RIGHT, Buttons::LEFT] {
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw);
        seen.push(keep_radius_row(&ui));
    }
    use PagerKeepRadius::{Large, Medium, Small};
    assert_eq!(seen, [Medium, Large, Small, Large]);
    assert_eq!(ui.pager_keep_radius, Small, "nothing in force until A");
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

    assert_eq!(ui.pager_keep_radius, Large);
    assert_eq!(controls.settings().saved().pager.keep_radius, Some(Large));
}

/// The `saved streets` row's value on the settings `ui` has up.
fn saved_streets_row(ui: &UiState) -> PagerSavedStreets {
    let Screen::Settings { saved_streets, .. } = &ui.screen else { panic!("settings open") };
    *saved_streets
}

#[test]
fn ui_state_steps_saved_streets_row_and_puts_it_in_force_when_settings_are_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    let (controls, _rx) = controls(kept_in(&dir, "wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    assert_eq!(saved_streets_row(&ui), PagerSavedStreets::Mb100, "absent is 100 MB");
    press(&mut ui, &[Buttons::DOWN; 5], Some(&view(&snapshot)));
    let mut seen = Vec::new();
    for button in [Buttons::RIGHT, Buttons::RIGHT, Buttons::RIGHT, Buttons::LEFT, Buttons::LEFT] {
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw);
        seen.push(saved_streets_row(&ui));
    }
    use PagerSavedStreets::{Mb50, Mb100, Mb200};
    assert_eq!(seen, [Mb200, Mb50, Mb100, Mb50, Mb200], "wrapping past either end");
    press(&mut ui, &[Buttons::LEFT; 2], Some(&view(&snapshot)));
    assert_eq!(saved_streets_row(&ui), Mb50);
    assert_eq!(ui.pager_saved_streets, Mb100, "nothing in force until A");
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

    assert_eq!(ui.pager_saved_streets, Mb50);
    assert_eq!(controls.settings().saved().pager.saved_streets, Some(Mb50));
    let text = std::fs::read_to_string(dir.path().join("wartui.toml")).expect("the file");
    assert!(text.contains("saved-streets = \"50MB\""), "{text}");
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
    press(&mut ui, &[Buttons::DOWN; 6], Some(&view(&snapshot)));
    let mut seen = Vec::new();
    for button in [Buttons::RIGHT, Buttons::RIGHT, Buttons::RIGHT, Buttons::LEFT] {
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw);
        seen.push(wifi_row(&ui));
    }
    use PagerWifiMode::{AllChannels, Off, PreferSixGhz};
    assert_eq!(seen, [AllChannels, PreferSixGhz, Off, PreferSixGhz]);
    assert_eq!(screen_row(&ui), PagerScreen::Normal, "the screen row stays");
    assert!(territories_row(&ui), "the territories row stays");
    assert!(streets_row(&ui), "the streets row stays");
}

#[test]
fn ui_state_saves_wifi_for_the_next_capture_when_settings_are_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    let (controls, mut rx) = controls(kept_in(&dir, "wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    press(&mut ui, &[Buttons::DOWN; 6], Some(&view(&snapshot)));
    press(&mut ui, &[Buttons::RIGHT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

    assert_eq!(controls.settings().saved().pager.wifi, Some(PagerWifiMode::AllChannels));
    assert!(sent(&mut rx).is_empty(), "nothing goes to the engine");
    assert_eq!(ui.pager_screen, PagerScreen::Normal, "the screen is unmoved");
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);

    // Opened again, the row holds what was saved.
    let mut ui = reopened(ui, &snapshot, &controls);
    assert_eq!(wifi_row(&ui), PagerWifiMode::AllChannels);
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert_eq!(controls.settings().saved().pager.wifi, Some(PagerWifiMode::AllChannels));

    // And off again: the key drops out.
    let mut ui = reopened(ui, &snapshot, &controls);
    press(&mut ui, &[Buttons::DOWN; 6], Some(&view(&snapshot)));
    press(&mut ui, &[Buttons::LEFT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert_eq!(controls.settings().saved().pager.wifi, None);
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);
}

/// The `Pager Bluetooth` row's value on the settings `ui` has up.
fn bluetooth_row(ui: &UiState) -> bool {
    let Screen::Settings { bluetooth, .. } = &ui.screen else { panic!("settings open") };
    *bluetooth
}

#[test]
fn ui_state_switches_bluetooth_row_when_left_or_right_is_pressed() {
    let snapshot = unlocked();
    let (controls, _rx) = controls(Settings::default());
    let mut ui = settings_open(&snapshot, &controls);
    assert!(!bluetooth_row(&ui), "absent is off");
    press(&mut ui, &[Buttons::DOWN; 7], Some(&view(&snapshot)));
    for (button, on) in [(Buttons::RIGHT, true), (Buttons::LEFT, false), (Buttons::LEFT, true)] {
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw);
        assert_eq!(bluetooth_row(&ui), on);
    }
    assert_eq!(wifi_row(&ui), PagerWifiMode::Off, "the Wi-Fi row stays");
}

#[test]
fn ui_state_saves_bluetooth_for_the_next_capture_when_settings_are_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    let (controls, mut rx) = controls(kept_in(&dir, "wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    press(&mut ui, &[Buttons::DOWN; 7], Some(&view(&snapshot)));
    press(&mut ui, &[Buttons::RIGHT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

    assert_eq!(controls.settings().saved().pager.bluetooth, Some(true));
    assert!(sent(&mut rx).is_empty(), "nothing goes to the engine");
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);

    // Opened again, the row holds what was saved, and off again the key drops out.
    let mut ui = reopened(ui, &snapshot, &controls);
    assert!(bluetooth_row(&ui));
    press(&mut ui, &[Buttons::DOWN; 7], Some(&view(&snapshot)));
    press(&mut ui, &[Buttons::LEFT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert_eq!(controls.settings().saved().pager.bluetooth, None);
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
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed);
    assert_eq!(controls.settings().saved().pager.screen, Some(PagerScreen::AwakeDimmed));
    assert!(sent(&mut rx).is_empty(), "nothing goes to the engine");
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);

    // Applied again, unmoved: the row opens where it stands.
    let mut ui = reopened(ui, &snapshot, &controls);
    assert_eq!(screen_row(&ui), PagerScreen::AwakeDimmed);
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed);

    // And back to the Pager's own.
    let mut ui = reopened(ui, &snapshot, &controls);
    ui.on_button(Buttons::LEFT, Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert_eq!(ui.pager_screen, PagerScreen::Normal);
    assert_eq!(controls.settings().saved().pager.screen, None);
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);
}

/// The `territories` row's value on the settings `ui` has up.
fn territories_row(ui: &UiState) -> bool {
    let Screen::Settings { territories, .. } = &ui.screen else { panic!("settings open") };
    *territories
}

#[test]
fn ui_state_toggles_territories_row_when_left_or_right_is_pressed() {
    let snapshot = unlocked();
    let (controls, _rx) = controls(Settings::default());
    let mut ui = settings_open(&snapshot, &controls);
    assert!(territories_row(&ui), "on by default");
    ui.on_button(Buttons::DOWN, Some(&view(&snapshot)));
    let mut seen = Vec::new();
    for button in [Buttons::RIGHT, Buttons::RIGHT, Buttons::LEFT] {
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw);
        seen.push(territories_row(&ui));
    }
    assert_eq!(seen, [false, true, false]);
    assert!(ui.pager_territories, "nothing in force until A");
}

#[test]
fn ui_state_puts_territories_in_force_and_saves_them_when_settings_are_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    let (controls, mut rx) = controls(kept_in(&dir, "wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    press(&mut ui, &[Buttons::DOWN, Buttons::RIGHT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

    assert!(!ui.pager_territories);
    assert_eq!(controls.settings().saved().pager.territories, Some(false));
    let text = std::fs::read_to_string(dir.path().join("wartui.toml")).expect("the file");
    assert!(text.contains("territories = false"), "{text}");
    assert!(sent(&mut rx).is_empty(), "nothing goes to the engine");
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);

    // Back on: the key drops out of the file.
    let mut ui = reopened(ui, &snapshot, &controls);
    assert!(!territories_row(&ui));
    press(&mut ui, &[Buttons::DOWN, Buttons::LEFT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert!(ui.pager_territories);
    assert_eq!(controls.settings().saved().pager.territories, None);
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);
}

/// The `streets` row's value on the settings `ui` has up.
fn streets_row(ui: &UiState) -> bool {
    let Screen::Settings { streets, .. } = &ui.screen else { panic!("settings open") };
    *streets
}

#[test]
fn ui_state_toggles_streets_row_when_left_or_right_is_pressed() {
    let snapshot = unlocked();
    let (controls, _rx) = controls(Settings::default());
    let mut ui = settings_open(&snapshot, &controls);
    assert!(streets_row(&ui), "on by default");
    press(&mut ui, &[Buttons::DOWN, Buttons::DOWN], Some(&view(&snapshot)));
    let mut seen = Vec::new();
    for button in [Buttons::RIGHT, Buttons::RIGHT, Buttons::LEFT] {
        assert_eq!(ui.on_button(button, Some(&view(&snapshot))), Effect::Redraw);
        seen.push(streets_row(&ui));
    }
    assert_eq!(seen, [false, true, false]);
    assert!(ui.pager_streets, "nothing in force until A");
    assert_eq!(ui.pager_map_refresh, PagerMapRefresh::Four, "nothing in force until A");
}

#[test]
fn ui_state_puts_streets_in_force_and_saves_them_when_settings_are_applied() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let snapshot = unlocked();
    let (controls, mut rx) = controls(kept_in(&dir, "wartui.toml"));
    let mut ui = settings_open(&snapshot, &controls);
    press(&mut ui, &[Buttons::DOWN, Buttons::DOWN, Buttons::RIGHT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

    assert!(!ui.pager_streets);
    assert!(ui.pager_territories, "the territories row did not move");
    assert_eq!(controls.settings().saved().pager.streets, Some(false));
    let text = std::fs::read_to_string(dir.path().join("wartui.toml")).expect("the file");
    assert!(text.contains("streets = false"), "{text}");
    assert!(sent(&mut rx).is_empty(), "nothing goes to the engine");
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), SAVED);

    // Back on: the key drops out of the file.
    let mut ui = reopened(ui, &snapshot, &controls);
    assert!(!streets_row(&ui));
    press(&mut ui, &[Buttons::DOWN, Buttons::DOWN, Buttons::LEFT], Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert!(ui.pager_streets);
    assert_eq!(controls.settings().saved().pager.streets, None);
}

/// The settings opened again from the menu `ui` is on.
fn reopened(mut ui: UiState, snapshot: &Snapshot, controls: &Controls) -> UiState {
    let effect = ui.on_button(Buttons::A, Some(&view(snapshot)));
    assert_eq!(effect, Effect::OpenSettings);
    steer(&mut ui, effect, controls, snapshot, HostLink::Usb);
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
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), NOT_SAVED);
    assert_eq!(ui.pager_screen, PagerScreen::AwakeFull, "in force all the same");

    std::fs::remove_file(&blocker).expect("removed");
    let mut ui = reopened(ui, &snapshot, &controls);
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);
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
    steer(&mut ui, Effect::Apply, controls, snapshot, HostLink::Usb);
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
    // The screen, then past the Pager's other rows to the channels, which go to the engine all
    // the same.
    let keys = [
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::DOWN,
        Buttons::RIGHT,
    ];
    press(&mut ui, &keys, Some(&view(&snapshot)));
    steer(&mut ui, Effect::Apply, &controls, &snapshot, HostLink::Usb);

    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_SETTINGS });
    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed, "in force all the same");
    assert!(matches!(sent(&mut rx)[..], [Command::SetPool { .. }]), "sent all the same");
    assert_eq!(ui.notice_in(Some(snapshot.now_ms)), NOT_SAVED);
    let notice = ui.notice(Some(snapshot.now_ms)).expect("a notice");
    assert!(!notice.contains(common::POISON), "{notice}");
}

#[test]
fn settings_rows_lists_only_pager_rows_and_licenses_when_no_device_is_connected() {
    let home = [
        SettingsRow::Screen,
        SettingsRow::Territories,
        SettingsRow::Streets,
        SettingsRow::MapRefresh,
        SettingsRow::KeepRadius,
        SettingsRow::SavedStreets,
        SettingsRow::Wifi,
        SettingsRow::Bluetooth,
        SettingsRow::Licenses,
    ];
    assert_eq!(settings_rows(false), home);
    assert_eq!(settings_rows(false)[..OWN_ROWS], ROWS[..OWN_ROWS], "the Pager's own come first");
    assert_eq!(settings_rows(true), ROWS);
}

#[test]
fn settings_rows_lists_no_licenses_row_when_a_device_is_connected() {
    assert!(!settings_rows(true).contains(&SettingsRow::Licenses));
    // A capture's Settings applies on A on its last row, and stops there.
    let snapshot = unlocked();
    let (controls, _rx) = controls(Settings::new(None, Config::default(), BridgeMemory::default()));
    let mut ui = settings_open(&snapshot, &controls);
    let live = view(&snapshot);
    press(&mut ui, &vec![Buttons::DOWN; ROWS.len() + 2], Some(&live));
    assert!(matches!(ui.screen, Screen::Settings { cursor, .. } if cursor == ROWS.len() - 1));
    assert_eq!(ui.on_button(Buttons::A, Some(&live)), Effect::Apply);
    // A page read for it is not put up.
    let before = ui.screen.clone();
    ui.licenses(licenses(3));
    assert_eq!(ui.screen, before);
}

#[test]
fn ui_state_asks_for_own_settings_when_a_is_pressed_on_home_settings() {
    for link in HomeLink::ALL {
        let mut ui = UiState::new();
        ui.link = link;
        ui.say("the link closed".to_owned(), None);
        // From Start, down past Captures.
        let downs = home_items(link).iter().position(|&item| item == HomeItem::Settings).unwrap()
            - home_items(link).iter().position(|&item| item == HomeItem::Start).unwrap();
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
    saved.pager.wifi = Some(PagerWifiMode::PreferSixGhz);
    saved.pager.bluetooth = Some(true);
    let ui = own_open(&saved, PagerScreen::AwakeFull);
    let wifi = PagerWifiMode::PreferSixGhz;
    let screen = PagerScreen::AwakeFull;
    let (territories, streets, keep_radius) = (true, true, PagerKeepRadius::Small);
    let saved_streets = PagerSavedStreets::Mb100;
    let expected = Screen::Settings {
        screen,
        territories,
        streets,
        map_refresh: PagerMapRefresh::Four,
        keep_radius,
        saved_streets,
        wifi,
        bluetooth: true,
        form: None,
        cursor: 0,
    };
    assert_eq!(ui.screen, expected);
    assert_eq!(ui.notice(None), None, "Home's notice goes");
}

#[test]
fn ui_state_stops_cursor_at_licenses_row_when_settings_are_open_from_home() {
    let mut ui = own_open(&Config::default(), PagerScreen::Normal);
    for _ in 0..OWN_ROWS {
        assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    }
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None);
    assert!(matches!(ui.screen, Screen::Settings { cursor: OWN_ROWS, .. }), "{:?}", ui.screen);
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::Redraw);
    let last = OWN_ROWS - 1;
    assert!(
        matches!(ui.screen, Screen::Settings { cursor, .. } if cursor == last),
        "{:?}",
        ui.screen
    );
}

/// A licenses page of `n` one-line lines.
fn licenses(n: usize) -> Page {
    let lines = (0..n).map(|i| (format!("line {i}"), Tone::Text)).collect();
    Page { title: wording::LICENSES_TITLE.to_owned(), lines, stage: PageStage::Ended }
}

/// Home's Settings with its `screen` row stepped, the cursor on its licenses row.
fn on_licenses_row() -> UiState {
    let mut ui = own_open(&Config::default(), PagerScreen::Normal);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    press(&mut ui, &[Buttons::DOWN; OWN_ROWS], None);
    assert_eq!(HOME_ROWS[OWN_ROWS], SettingsRow::Licenses);
    assert!(matches!(ui.screen, Screen::Settings { cursor: OWN_ROWS, .. }), "{:?}", ui.screen);
    ui
}

/// `ui`'s licenses page's first line shown.
fn licenses_scroll(ui: &UiState) -> usize {
    match ui.screen {
        Screen::Licenses { scroll, .. } => scroll,
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn ui_state_opens_licenses_when_a_is_pressed_on_licenses_row_from_home() {
    let mut ui = on_licenses_row();
    let settings = ui.screen.clone();
    assert_eq!(ui.on_button(Buttons::A, None), Effect::OpenLicenses);
    assert_eq!(ui.screen, settings, "the loop puts the page up once it has read it");
    ui.licenses(licenses(3));
    let Screen::Licenses { page, scroll, back } = &ui.screen else { panic!("{:?}", ui.screen) };
    assert_eq!((page, *scroll), (&licenses(3), 0));
    assert_eq!(**back, settings, "the Settings as edited");
}

#[test]
fn ui_state_changes_nothing_when_left_or_right_is_pressed_on_licenses_row() {
    let mut ui = on_licenses_row();
    let before = ui.screen.clone();
    for button in [Buttons::LEFT, Buttons::RIGHT] {
        assert_eq!(ui.on_button(button, None), Effect::None);
        assert_eq!(ui.screen, before);
    }
}

#[test]
fn ui_state_returns_to_settings_with_edits_when_a_or_b_is_pressed_on_licenses() {
    for button in [Buttons::A, Buttons::B] {
        let mut ui = on_licenses_row();
        let settings = ui.screen.clone();
        ui.on_button(Buttons::A, None);
        ui.licenses(licenses(40));
        ui.on_button(Buttons::DOWN, None);
        assert_eq!(ui.on_button(button, None), Effect::Redraw, "{button:?}");
        assert_eq!(ui.screen, settings, "{button:?}");
        assert_eq!(screen_row(&ui), PagerScreen::AwakeDimmed, "the edit is kept");
        assert_eq!(ui.pager_screen, PagerScreen::Normal, "nothing in force");
    }
}

#[test]
fn ui_state_saves_own_settings_when_a_is_pressed_on_any_other_row_from_home() {
    for row in 0..OWN_ROWS {
        let mut ui = own_open(&Config::default(), PagerScreen::Normal);
        press(&mut ui, &vec![Buttons::DOWN; row], None);
        assert_eq!(ui.on_button(Buttons::A, None), Effect::SaveOwnSettings, "row {row}");
        // A page read for another row is not put up.
        let before = ui.screen.clone();
        ui.licenses(licenses(3));
        assert_eq!(ui.screen, before, "row {row}");
    }
}

#[test]
fn ui_state_scrolls_licenses_by_a_line_within_the_page_when_up_or_down_is_pressed() {
    let mut ui = on_licenses_row();
    ui.on_button(Buttons::A, None);
    ui.licenses(licenses(5));
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::Redraw);
    assert_eq!(licenses_scroll(&ui), 1);
    press(&mut ui, &[Buttons::DOWN; 10], None);
    assert_eq!(licenses_scroll(&ui), 4, "the last line, at the top");
    assert_eq!(ui.on_button(Buttons::DOWN, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::UP, None), Effect::Redraw);
    assert_eq!(licenses_scroll(&ui), 3);
}

#[test]
fn ui_state_pages_licenses_by_a_screenful_within_the_page_when_left_or_right_is_pressed() {
    let mut ui = on_licenses_row();
    ui.on_button(Buttons::A, None);
    let lines = PAGE_ROWS * 2 + 3;
    ui.licenses(licenses(lines));
    assert_eq!(ui.on_button(Buttons::LEFT, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert_eq!(licenses_scroll(&ui), PAGE_ROWS);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert_eq!(licenses_scroll(&ui), PAGE_ROWS * 2);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert_eq!(licenses_scroll(&ui), lines - 1, "the last line, at the top");
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::None);
    assert_eq!(ui.on_button(Buttons::LEFT, None), Effect::Redraw);
    assert_eq!(licenses_scroll(&ui), lines - 1 - PAGE_ROWS);
    press(&mut ui, &[Buttons::LEFT; 4], None);
    assert_eq!(licenses_scroll(&ui), 0);
}

#[test]
fn ui_state_ignores_licenses_page_when_screen_has_moved_on() {
    let mut ui = on_licenses_row();
    ui.on_button(Buttons::A, None);
    ui.on_button(Buttons::B, None);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Settings });
    ui.licenses(licenses(3));
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Settings });
    // A second page for the page already up replaces nothing either.
    let mut ui = on_licenses_row();
    ui.on_button(Buttons::A, None);
    ui.licenses(licenses(3));
    let shown = ui.screen.clone();
    ui.licenses(licenses(9));
    assert_eq!(ui.screen, shown);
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
    assert!(!territories_row(&ui));
    ui.on_button(Buttons::DOWN, None);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert!(!streets_row(&ui));
    ui.on_button(Buttons::DOWN, None);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert_eq!(map_refresh_row(&ui), PagerMapRefresh::One);
    assert_eq!(ui.on_button(Buttons::LEFT, None), Effect::Redraw);
    assert_eq!(map_refresh_row(&ui), PagerMapRefresh::Four);
    assert_eq!(ui.on_button(Buttons::LEFT, None), Effect::Redraw);
    assert_eq!(map_refresh_row(&ui), PagerMapRefresh::Two);
    ui.on_button(Buttons::DOWN, None);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert_eq!(keep_radius_row(&ui), PagerKeepRadius::Medium);
    ui.on_button(Buttons::DOWN, None);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert_eq!(saved_streets_row(&ui), PagerSavedStreets::Mb200);
    ui.on_button(Buttons::DOWN, None);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert_eq!(wifi_row(&ui), PagerWifiMode::AllChannels);
    assert_eq!(ui.on_button(Buttons::LEFT, None), Effect::Redraw);
    assert_eq!(wifi_row(&ui), PagerWifiMode::Off);
    ui.on_button(Buttons::DOWN, None);
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert!(bluetooth_row(&ui));
    assert_eq!(ui.on_button(Buttons::RIGHT, None), Effect::Redraw);
    assert!(!bluetooth_row(&ui));
    assert_eq!(ui.pager_screen, PagerScreen::Normal, "nothing in force until A");
    assert!(ui.pager_territories, "nothing in force until A");
    assert!(ui.pager_streets, "nothing in force until A");
    assert_eq!(ui.pager_map_refresh, PagerMapRefresh::Four, "nothing in force until A");
    assert_eq!(ui.pager_keep_radius, PagerKeepRadius::Small, "nothing in force until A");
    assert_eq!(ui.pager_saved_streets, PagerSavedStreets::Mb100, "nothing in force until A");
}

#[test]
fn steer_saves_own_rows_and_goes_home_when_a_is_pressed_from_home() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let settings = kept_in(&dir, "wartui.toml");
    let mut ui = own_open(&settings.saved(), PagerScreen::Normal);
    let keys = [
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::RIGHT,
        Buttons::DOWN,
        Buttons::LEFT,
        Buttons::DOWN,
        Buttons::RIGHT,
    ];
    press(&mut ui, &keys, None);
    assert_eq!(ui.on_button(Buttons::A, None), Effect::SaveOwnSettings);
    steer::save_own(&mut ui, &settings);

    let text = std::fs::read_to_string(dir.path().join("wartui.toml")).expect("the file");
    let pager = "[pager]\nscreen = \"awake-dimmed\"\nterritories = false\nstreets = false\n\
                 map-refresh = \"1hz\"\nkeep-radius = \"160km\"\nsaved-streets = \"200MB\"\n\
                 wifi = \"prefer-6ghz\"\nbluetooth = true\n";
    assert!(text.contains(pager), "{text}");
    assert_eq!(ui.pager_screen, PagerScreen::AwakeDimmed);
    assert!(!ui.pager_territories);
    assert!(!ui.pager_streets);
    assert_eq!(ui.pager_map_refresh, PagerMapRefresh::One);
    assert_eq!(ui.pager_keep_radius, PagerKeepRadius::Medium);
    assert_eq!(ui.pager_saved_streets, PagerSavedStreets::Mb200);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Settings });
    assert_eq!(ui.notice_in(None), SAVED, "said as done");

    // Opened again, each row holds what was saved, and an unmoved save says the same.
    let mut opened = own_open(&settings.saved(), ui.pager_screen);
    opened.pager_territories = ui.pager_territories;
    opened.pager_streets = ui.pager_streets;
    opened.pager_map_refresh = ui.pager_map_refresh;
    opened.pager_saved_streets = ui.pager_saved_streets;
    steer::open_own(&mut opened, &settings.saved());
    let mut ui = opened;
    let rows = (screen_row(&ui), territories_row(&ui), streets_row(&ui), wifi_row(&ui));
    assert_eq!(rows, (PagerScreen::AwakeDimmed, false, false, PagerWifiMode::PreferSixGhz));
    assert_eq!(map_refresh_row(&ui), PagerMapRefresh::One);
    assert_eq!(saved_streets_row(&ui), PagerSavedStreets::Mb200);
    assert!(bluetooth_row(&ui));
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
    steer(&mut ui, effect, &controls, &snapshot, HostLink::Usb);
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
    steer(&mut ui, effect, &controls, &down, HostLink::Usb);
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

/// The Map up on the running capture, following `here`.
fn live_map(here: Option<World>) -> UiState {
    UiState::at(Screen::Map(Box::new(MapScreen::live(here))))
}

/// The Map's state, or a panic on any other screen.
fn map_of(ui: &UiState) -> &MapScreen {
    let Screen::Map(map) = &ui.screen else { panic!("{:?}", ui.screen) };
    map
}

/// A place on the drive's fixture.
fn somewhere() -> World {
    World::of(common::DRIVE_END)
}

/// `button` pressed at `at_ms` on `ui`.
fn press_at(ui: &mut UiState, button: Buttons, at_ms: u64) -> Effect {
    ui.on_input(button, EventKind::Press, at_ms, None)
}

/// `button` released at `at_ms` on `ui`.
fn release_at(ui: &mut UiState, button: Buttons, at_ms: u64) -> Effect {
    ui.on_input(button, EventKind::Release, at_ms, None)
}

/// `button` pressed at `at_ms` on `ui` and released a moment later: what the release does.
fn tap_at(ui: &mut UiState, button: Buttons, at_ms: u64) -> Effect {
    assert_eq!(press_at(ui, button, at_ms), Effect::None, "a press alone does nothing");
    release_at(ui, button, at_ms + 50)
}

#[test]
fn ui_state_opens_live_map_on_position_when_map_is_picked_and_b_returns_to_menu_on_map() {
    let view = seven();
    let mut ui = UiState::at(Screen::Menu { cursor: MENU_MAP });
    assert_eq!(ui.on_input(Buttons::A, EventKind::Press, 0, Some(&view)), Effect::Redraw);
    let map = map_of(&ui);
    let here = World::of(wartui_core::trail::TrailPoint { lat: 37.7749, lon: -122.4194 });
    assert_eq!((map.of.clone(), map.here, map.camera.center), (MapOf::Live, Some(here), here));
    assert_eq!((map.camera.zoom, map.camera.following), (LIVE_ZOOM, true));
    assert_eq!(press_at(&mut ui, Buttons::B, 10), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Menu { cursor: MENU_MAP });
}

#[test]
fn ui_state_opens_capture_map_when_map_is_picked_and_b_returns_to_actions_on_map() {
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 1, cursor: ACTION_MAP });
    assert_eq!(press_at(&mut ui, Buttons::A, 0), Effect::Redraw);
    let map = map_of(&ui);
    assert_eq!(map.of, MapOf::Saved { list: rows(), at: 1 });
    assert_eq!(map.saved_path(), Some(rows()[1].path.as_path()));
    assert_eq!(press_at(&mut ui, Buttons::B, 10), Effect::Redraw);
    assert_eq!(ui.screen, Screen::CaptureActions { list: rows(), at: 1, cursor: ACTION_MAP });
}

#[test]
fn ui_state_keeps_delete_last_when_actions_list_map() {
    let mut ui = UiState::at(Screen::CaptureActions { list: rows(), at: 0, cursor: 0 });
    press(&mut ui, &[Buttons::DOWN; 5], None);
    assert_eq!(ui.screen, Screen::CaptureActions { list: rows(), at: 0, cursor: ACTION_DELETE });
    assert_eq!(ACTION_DELETE, wartui_pager::ui::ACTIONS.len() - 1);
}

#[test]
fn ui_state_pans_on_press_when_left_or_right_is_pressed_on_map() {
    for (button, toward) in [(Buttons::LEFT, -1), (Buttons::RIGHT, 1)] {
        let mut ui = live_map(Some(somewhere()));
        assert_eq!(press_at(&mut ui, button, 0), Effect::Redraw);
        let camera = map_of(&ui).camera;
        assert_eq!((camera.center.x - somewhere().x).signum(), toward);
        assert!(!camera.following);
        assert_eq!(release_at(&mut ui, button, 50), Effect::None);
        assert_eq!(map_of(&ui).camera, camera);
    }
}

#[test]
fn ui_state_pans_when_up_or_down_is_released_before_hold_time() {
    for (button, toward) in [(Buttons::UP, -1), (Buttons::DOWN, 1)] {
        let mut ui = live_map(Some(somewhere()));
        assert_eq!(press_at(&mut ui, button, 1_000), Effect::None);
        assert_eq!(ui.hold_due(), Some(1_000 + HOLD_MS));
        assert_eq!(ui.on_tick(1_000 + HOLD_MS - 1), Effect::None);
        assert_eq!(release_at(&mut ui, button, 1_000 + HOLD_MS - 1), Effect::Redraw);
        let camera = map_of(&ui).camera;
        assert_eq!((camera.center.y - somewhere().y).signum(), toward);
        assert_eq!((camera.zoom, camera.following), (LIVE_ZOOM, false));
        assert_eq!(ui.hold_due(), None);
    }
}

#[test]
fn ui_state_zooms_once_and_ignores_release_when_up_or_down_is_held_past_hold_time() {
    for (button, zoom) in [(Buttons::UP, LIVE_ZOOM + 1), (Buttons::DOWN, LIVE_ZOOM - 1)] {
        let mut ui = live_map(Some(somewhere()));
        press_at(&mut ui, button, 0);
        assert_eq!(ui.on_tick(HOLD_MS), Effect::Redraw);
        let camera = map_of(&ui).camera;
        // A zoom keeps the center, and the live map keeps following.
        assert_eq!((camera.zoom, camera.center, camera.following), (zoom, somewhere(), true));
        assert_eq!(release_at(&mut ui, button, HOLD_MS + 100), Effect::None);
        assert_eq!(map_of(&ui).camera, camera);
        assert_eq!(ui.hold_due(), None);
    }
}

#[test]
fn ui_state_zooms_again_every_repeat_when_up_stays_held() {
    let mut ui = live_map(Some(somewhere()));
    press_at(&mut ui, Buttons::UP, 0);
    ui.on_tick(HOLD_MS);
    assert_eq!(ui.hold_due(), Some(HOLD_MS + ZOOM_REPEAT_MS));
    assert_eq!(ui.on_tick(HOLD_MS + ZOOM_REPEAT_MS - 1), Effect::None);
    assert_eq!(map_of(&ui).camera.zoom, LIVE_ZOOM + 1);
    assert_eq!(ui.on_tick(HOLD_MS + ZOOM_REPEAT_MS), Effect::Redraw);
    assert_eq!(map_of(&ui).camera.zoom, LIVE_ZOOM + 2);
}

#[test]
fn ui_state_stops_zoom_at_range_ends_when_held_past_them() {
    for (button, end) in [(Buttons::UP, *ZOOMS.end()), (Buttons::DOWN, *ZOOMS.start())] {
        let mut ui = live_map(Some(somewhere()));
        press_at(&mut ui, button, 0);
        let mut now = HOLD_MS;
        for _ in 0..ZOOMS.len() + 2 {
            ui.on_tick(now);
            now += ZOOM_REPEAT_MS;
        }
        assert_eq!(map_of(&ui).camera.zoom, end);
        // At the end a tick changes nothing.
        assert_eq!(ui.on_tick(now), Effect::None);
        assert_eq!(release_at(&mut ui, button, now), Effect::None);
    }
}

#[test]
fn ui_state_zooms_on_release_when_held_past_hold_time_and_no_tick_came() {
    let mut ui = live_map(Some(somewhere()));
    press_at(&mut ui, Buttons::DOWN, 0);
    assert_eq!(release_at(&mut ui, Buttons::DOWN, HOLD_MS + 20), Effect::Redraw);
    assert_eq!(map_of(&ui).camera.zoom, LIVE_ZOOM - 1);
    assert_eq!(map_of(&ui).camera.center, somewhere());
}

#[test]
fn ui_state_drops_hold_when_another_press_comes_before_its_release() {
    // UP's release was lost: the next press ends its hold, and its late release does nothing.
    let mut ui = live_map(Some(somewhere()));
    press_at(&mut ui, Buttons::UP, 0);
    assert_eq!(press_at(&mut ui, Buttons::RIGHT, 100), Effect::Redraw);
    assert_eq!(ui.hold_due(), None);
    assert_eq!(ui.on_tick(HOLD_MS), Effect::None);
    let camera = map_of(&ui).camera;
    assert_eq!(release_at(&mut ui, Buttons::UP, 2_000), Effect::None);
    assert_eq!(map_of(&ui).camera, camera);
    // The same button pressed again starts a hold of its own.
    press_at(&mut ui, Buttons::DOWN, 3_000);
    press_at(&mut ui, Buttons::DOWN, 3_100);
    assert_eq!(ui.hold_due(), Some(3_100 + HOLD_MS));
}

#[test]
fn ui_state_drops_hold_when_map_is_left() {
    // By B.
    let mut ui = live_map(Some(somewhere()));
    press_at(&mut ui, Buttons::DOWN, 0);
    press_at(&mut ui, Buttons::B, 100);
    assert_eq!(ui.hold_due(), None);
    assert_eq!(ui.on_tick(HOLD_MS), Effect::None);
    // By the loop putting another screen up, as a capture's stop does.
    let mut ui = live_map(Some(somewhere()));
    press_at(&mut ui, Buttons::UP, 0);
    ui.screen = Screen::Stopping;
    assert_eq!(ui.hold_due(), None);
    assert_eq!(ui.on_tick(HOLD_MS), Effect::None);
    ui.screen = Screen::Map(Box::new(MapScreen::live(None)));
    assert_eq!(ui.hold_due(), None);
    assert_eq!(release_at(&mut ui, Buttons::UP, HOLD_MS + 10), Effect::None);
    assert_eq!(map_of(&ui).camera.zoom, LIVE_ZOOM);
}

#[test]
fn ui_state_ignores_releases_and_ticks_when_map_is_not_up() {
    let mut ui = UiState::at(Screen::Menu { cursor: 0 });
    assert_eq!(ui.on_input(Buttons::DOWN, EventKind::Release, 0, None), Effect::None);
    assert_eq!(ui.on_tick(10_000), Effect::None);
    assert_eq!(ui.screen, Screen::Menu { cursor: 0 });
    assert_eq!(ui.on_input(Buttons::DOWN, EventKind::Press, 0, Some(&seven())), Effect::Redraw);
    assert_eq!(ui.screen, Screen::Menu { cursor: 1 });
}

#[test]
fn ui_state_follows_position_again_when_a_is_pressed_on_live_map() {
    let mut ui = live_map(Some(somewhere()));
    press_at(&mut ui, Buttons::LEFT, 0);
    let moved = World { x: somewhere().x + 5_000_000, y: somewhere().y };
    // Not following, the camera stays where the pan left it.
    ui.locate(Some(moved));
    assert_ne!(map_of(&ui).camera.center, moved);
    assert_eq!(tap_at(&mut ui, Buttons::A, 10), Effect::Redraw);
    assert_eq!(map_of(&ui).camera.center, moved);
    assert!(map_of(&ui).camera.following);
    // Following, it moves with the position.
    let later = World { x: moved.x, y: moved.y + 7_000_000 };
    ui.locate(Some(later));
    assert_eq!(map_of(&ui).camera.center, later);
}

#[test]
fn ui_state_follows_with_no_position_until_one_arrives_when_live_map_opens_without_one() {
    let mut ui = live_map(None);
    assert_eq!(tap_at(&mut ui, Buttons::A, 0), Effect::Redraw);
    assert!(map_of(&ui).camera.following);
    ui.locate(Some(somewhere()));
    assert_eq!(map_of(&ui).camera.center, somewhere());
}

#[test]
fn ui_state_fits_whole_trail_when_capture_map_reads_it_and_when_a_is_pressed() {
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::saved(rows(), 0))));
    let extent = Projected::of(&common::drive(40), None).extent();
    let fitted = Camera::fit(extent.expect("a drive"));
    ui.bound(extent);
    assert_eq!(map_of(&ui).camera, fitted);
    // A zoom leaves the fit, and so does a pan; A fits again.
    press_at(&mut ui, Buttons::UP, 0);
    ui.on_tick(HOLD_MS);
    release_at(&mut ui, Buttons::UP, HOLD_MS + 1);
    press_at(&mut ui, Buttons::LEFT, 2_000);
    assert!(!map_of(&ui).camera.following);
    assert_eq!(tap_at(&mut ui, Buttons::A, 3_000), Effect::Redraw);
    assert_eq!(map_of(&ui).camera, fitted);
}

#[test]
fn ui_state_keeps_no_position_when_capture_map_is_located() {
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::saved(rows(), 0))));
    ui.locate(Some(somewhere()));
    assert_eq!(map_of(&ui).here, None);
}

/// A receiver whose last fix, at `common::DRIVE_END`'s neighborhood, arrived at `at_ms`.
fn fixed_at(at_ms: i64) -> Gps {
    const GGA: &[u8] = b"$GPGGA,123519.00,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*69";
    let gps = Gps::detached();
    gps.set_status(GpsStatus::Fixed { satellites: Some(8) });
    gps.feed(GGA, at_ms);
    gps
}

/// Where [`fixed_at`]'s fix is.
fn fixed_here() -> World {
    World::of(wartui_core::trail::TrailPoint { lat: 48.1173, lon: 11.516_666_666_666_667 })
}

#[test]
fn ui_state_readies_pager_when_home_map_is_picked() {
    for link in HomeLink::ALL {
        let mut ui = UiState::new();
        ui.link = link;
        // From Start, the row below.
        press(&mut ui, &[Buttons::DOWN], None);
        assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Map }, "{link:?}");
        // The Map is up only once `pineapd`'s GPS is taken: the loop puts it up.
        assert_eq!(press_at(&mut ui, Buttons::A, 0), Effect::OpenHomeMap);
        assert_eq!(ui.screen, Screen::Readying(Borrow::Settings));
        assert_eq!(press_at(&mut ui, Buttons::B, 10), Effect::CancelConnect);
    }
}

#[test]
fn ui_state_returns_home_on_map_when_b_closes_home_map() {
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::home())));
    let map = map_of(&ui);
    assert_eq!((map.of.clone(), map.here), (MapOf::Home(Seen::Absent), None));
    assert_eq!((map.camera.zoom, map.camera.following), (LIVE_ZOOM, true));
    assert_eq!(map.saved_path(), None);
    assert_eq!(press_at(&mut ui, Buttons::B, 10), Effect::CloseHomeMap);
    assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Map });
}

#[test]
fn ui_state_follows_receiver_fix_when_home_map_hears_one() {
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::home())));
    let gps = fixed_at(10_000);
    assert!(ui.heard(&gps, 10_500));
    let map = map_of(&ui);
    assert_eq!(map.of, MapOf::Home(Seen::Found));
    assert_eq!((map.here, map.camera.center), (Some(fixed_here()), fixed_here()));
    assert!(!ui.heard(&gps, 10_600), "nothing changed");
    // A pan leaves the position, and A follows it again.
    assert_eq!(press_at(&mut ui, Buttons::LEFT, 0), Effect::Redraw);
    assert_ne!(map_of(&ui).camera.center, fixed_here());
    assert_eq!(tap_at(&mut ui, Buttons::A, 10), Effect::Redraw);
    assert_eq!(map_of(&ui).camera.center, fixed_here());
    assert!(map_of(&ui).camera.following);
    // Up released quickly pans, as on the live map.
    press_at(&mut ui, Buttons::UP, 20);
    assert_eq!(release_at(&mut ui, Buttons::UP, 30), Effect::Redraw);
    assert!(map_of(&ui).camera.center.y < fixed_here().y);
}

#[test]
fn ui_state_drops_position_when_home_map_receiver_loses_its_fix() {
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::home())));
    let gps = fixed_at(10_000);
    ui.heard(&gps, 10_500);
    assert!(ui.heard(&gps, 60_000));
    let map = map_of(&ui);
    assert_eq!(map.here, None);
    assert_eq!(map.camera.center, fixed_here(), "the camera stays where it was");
}

#[test]
fn ui_state_tells_found_from_absent_when_home_map_hears_receiver_status() {
    let statuses = [
        (GpsStatus::Connecting, Seen::Absent),
        (GpsStatus::Scanning { port: "/dev/ttyACM0".to_owned(), baud: 9_600 }, Seen::Absent),
        (GpsStatus::NoReceiver, Seen::Absent),
        (GpsStatus::Failed("/dev/ttyACM0 is no longer attached".to_owned()), Seen::Unreadable),
        (GpsStatus::Searching, Seen::Found),
        (GpsStatus::Fixed { satellites: None }, Seen::Found),
    ];
    for (status, seen) in statuses {
        let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::home())));
        let gps = Gps::detached();
        gps.set_status(status.clone());
        ui.heard(&gps, 0);
        assert_eq!(map_of(&ui).of, MapOf::Home(seen), "{status:?}");
        assert_eq!(map_of(&ui).here, None);
    }
}

#[test]
fn ui_state_ignores_receiver_when_map_is_not_home() {
    let gps = fixed_at(10_000);
    let mut ui = live_map(None);
    assert!(!ui.heard(&gps, 10_500));
    assert_eq!(map_of(&ui).here, None);
    let mut ui = UiState::new();
    assert!(!ui.heard(&gps, 10_500));
    // And Home's map takes no position from the capture's.
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::home())));
    ui.locate(Some(somewhere()));
    assert_eq!(map_of(&ui).here, None);
}

#[test]
fn ui_state_keeps_following_when_home_map_zooms_but_not_when_capture_map_does() {
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::home())));
    ui.heard(&fixed_at(10_000), 10_500);
    press_at(&mut ui, Buttons::UP, 0);
    assert_eq!(ui.on_tick(HOLD_MS), Effect::Redraw);
    let camera = map_of(&ui).camera;
    assert_eq!((camera.zoom, camera.center, camera.following), (LIVE_ZOOM + 1, fixed_here(), true));
    // A finished capture's following is its fit, which a zoom leaves.
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::saved(rows(), 0))));
    ui.bound(Projected::of(&common::drive(40), None).extent());
    press_at(&mut ui, Buttons::DOWN, 0);
    assert_eq!(ui.on_tick(HOLD_MS), Effect::Redraw);
    assert!(!map_of(&ui).camera.following);
}

#[test]
fn ui_state_keeps_outcome_of_shown_trail_when_follower_reports() {
    let unreadable = Report { epoch: 3, outcome: Outcome::Unreadable };
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::saved(rows(), 0))));
    ui.reading(3);
    assert!(ui.followed(unreadable));
    assert_eq!(map_of(&ui).read, Some(Outcome::Unreadable));
    assert!(!ui.followed(unreadable), "nothing changed");
    // Another trail's report is not this map's.
    let other = Report { epoch: 4, outcome: Outcome::Read { total_aps: 9, positioned: true } };
    assert!(!ui.followed(other));
    assert_eq!(map_of(&ui).read, Some(Outcome::Unreadable));
}

#[test]
fn ui_state_takes_last_report_when_map_opens_on_its_trail_later() {
    let unplaced = Report { epoch: 3, outcome: Outcome::Read { total_aps: 9, positioned: false } };
    // Reported while another screen was up: the follower does not report it again.
    let mut ui = UiState::new();
    assert!(!ui.followed(unplaced));
    ui.screen = Screen::Map(Box::new(MapScreen::saved(rows(), 0)));
    ui.reading(3);
    assert_eq!(map_of(&ui).read, Some(unplaced.outcome));
    // Another trail starts with nothing read.
    ui.screen = Screen::Map(Box::new(MapScreen::saved(rows(), 1)));
    ui.reading(4);
    assert_eq!((map_of(&ui).epoch, map_of(&ui).read), (Some(4), None));
}

#[test]
fn ui_state_ignores_follower_when_home_map_is_up() {
    let mut ui = UiState::at(Screen::Map(Box::new(MapScreen::home())));
    ui.reading(3);
    assert!(!ui.followed(Report { epoch: 3, outcome: Outcome::Unreadable }));
    assert_eq!((map_of(&ui).epoch, map_of(&ui).read), (None, None));
}
