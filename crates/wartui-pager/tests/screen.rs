//! Every screen, drawn from the fixtures as data: the words it shows, that nothing leaves the
//! screen, and that every character is one the atlas has.

mod common;

use common::{BOARDS, SIZES, fleet_of, longest_view, view, with_each_fault, with_sky};
use pagerctl::Color;
use wartui_app::view::View;
use wartui_pager::fonts::Fonts;
use wartui_pager::screen::{self, Frame, HEIGHT, Item, WIDTH};
use wartui_pager::ui::{Screen, UiState};
use wartui_pager::words;

fn fonts() -> Fonts {
    Fonts::load().expect("the atlas")
}

/// `screen` up, drawn from `view`.
fn drawn(screen: Screen, view: &View) -> Frame {
    screen::draw(&UiState::at(screen), Some(view), &fonts())
}

/// Every text item's text, in order.
fn texts(frame: &Frame) -> Vec<&str> {
    frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Every text item's text, one per line.
fn joined(frame: &Frame) -> String {
    texts(frame).join("\n")
}

/// Every screen `view` can put up: Home, the fleet, each node, the menu, GPS, faults and
/// stopping.
fn screens(view: &View) -> Vec<Screen> {
    let mut screens = vec![
        Screen::Home { cursor: 1 },
        Screen::Fleet { selected: 0 },
        Screen::Node { index: 0 },
        Screen::Menu { cursor: 2 },
        Screen::Gps,
        Screen::Faults { scroll: 0 },
        Screen::Faults { scroll: usize::MAX },
        Screen::Stopping,
    ];
    screens.extend(view.nodes.iter().map(|node| Screen::Node { index: node.slot.index }));
    screens.extend(view.nodes.iter().map(|node| Screen::Fleet { selected: node.slot.index }));
    screens
}

/// Every fixture's view.
fn every_view() -> Vec<View> {
    let mut views: Vec<View> = BOARDS
        .iter()
        .flat_map(|&board| SIZES.iter().map(move |&n| view(&fleet_of(n, board))))
        .collect();
    views.extend(with_each_fault());
    views.extend([longest_view(), view(&with_sky(0)), view(&with_sky(30))]);
    views
}

#[test]
fn screen_shows_every_label_and_status_when_fleet_is_up() {
    for board in BOARDS {
        for n in SIZES {
            let view = view(&fleet_of(n, board));
            let frame = drawn(Screen::Fleet { selected: 0 }, &view);
            let shown = texts(&frame);
            for node in &view.nodes {
                assert!(shown.contains(&node.name()), "{board} {n}: {} in {shown:?}", node.name());
                // Wrapped at spaces, so each word is whole on some line.
                for word in words::status(node.status).split(' ') {
                    let whole = |text: &&str| text.split(' ').any(|w| w == word);
                    assert!(shown.iter().any(whole), "{board} {n}: {word} in {shown:?}");
                }
                assert!(shown.contains(&words::compact(node.sightings).as_str()), "{shown:?}");
            }
            assert!(joined(&frame).contains("wifi "), "{shown:?}");
            assert!(joined(&frame).contains("scan wifi"), "{shown:?}");
        }
    }
}

#[test]
fn screen_says_waiting_for_nodes_when_fleet_is_empty() {
    for board in BOARDS {
        let frame = drawn(Screen::Fleet { selected: 0 }, &view(&fleet_of(0, board)));
        assert!(texts(&frame).contains(&"waiting for nodes"), "{:?}", texts(&frame));
    }
}

#[test]
fn screen_outlines_selected_tile_when_fleet_is_up() {
    let view = view(&fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14));
    let white = |frame: &Frame| {
        frame.items.iter().any(|item| matches!(item, Item::Fill { color: Color::WHITE, .. }))
    };
    assert!(white(&drawn(Screen::Fleet { selected: 3 }, &view)));
    let empty = View { nodes: Vec::new(), ..view };
    assert!(!white(&drawn(Screen::Fleet { selected: 3 }, &empty)));
}

#[test]
fn screen_shows_node_state_when_node_screen_is_up() {
    for board in BOARDS {
        for n in SIZES {
            let view = view(&fleet_of(n, board));
            for node in &view.nodes {
                let frame = drawn(Screen::Node { index: node.slot.index }, &view);
                let shown = joined(&frame);
                assert!(texts(&frame).contains(&node.name()), "{shown}");
                assert!(shown.contains(&words::status(node.status)), "{shown}");
                assert!(shown.contains(&words::share(&node.share)), "{shown}");
                assert!(shown.contains("sightings "), "{shown}");
                assert!(shown.contains("die "), "{shown}");
                assert!(shown.contains("firmware "), "{shown}");
            }
        }
    }
}

#[test]
fn screen_shows_hot_and_supply_drop_when_node_has_both() {
    let view = view(&fleet_of(3, wartui_proto::bus::NodeBoard::Carrier14));
    // Slot 2 is the rebooted node, hot and with its supply dropped.
    let shown = joined(&drawn(Screen::Node { index: 2 }, &view));
    assert!(shown.contains("die 74 °C hot  supply dropped"), "{shown}");
    assert!(shown.contains("rebooted x2"), "{shown}");
    assert!(shown.contains("batches lost 3"), "{shown}");
}

#[test]
fn screen_shows_update_arrow_when_node_needs_update() {
    let view = view(&fleet_of(10, wartui_proto::bus::NodeBoard::Carrier14));
    // Slot 9 runs a minor behind.
    let shown = joined(&drawn(Screen::Node { index: 9 }, &view));
    assert!(shown.contains("needs update"), "{shown}");
    assert!(shown.contains(" -> v"), "{shown}");
}

#[test]
fn screen_shows_items_and_cursor_when_menu_is_up() {
    for board in BOARDS {
        for n in SIZES {
            let frame = drawn(Screen::Menu { cursor: 1 }, &view(&fleet_of(n, board)));
            let shown = texts(&frame);
            for item in ["Capture", "GPS", "Faults and notes", "Stop capture", ">"] {
                assert!(shown.contains(&item), "{item} in {shown:?}");
            }
        }
    }
}

#[test]
fn screen_shows_start_and_exit_when_home_is_up() {
    let ui = UiState::new();
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains("Start capture") && shown.contains("Exit"), "{shown}");
}

#[test]
fn screen_shows_refusal_when_capture_did_not_start() {
    let mut ui = UiState::new();
    ui.refused("creating wartui.db: the file exists".to_owned());
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains("the file exists"), "{shown}");
}

#[test]
fn screen_says_off_when_gps_screen_has_no_receiver() {
    for board in BOARDS {
        for n in SIZES {
            let shown = joined(&drawn(Screen::Gps, &view(&fleet_of(n, board))));
            assert!(shown.contains("gps off") && shown.contains("none in view"), "{shown}");
        }
    }
}

#[test]
fn screen_shows_fix_and_satellites_when_receiver_is_fixed() {
    let shown = joined(&drawn(Screen::Gps, &view(&with_sky(5))));
    for expected in [
        "gps ok, 8 sats",
        "3D fix (DGPS)",
        "8 used, 5 in view",
        "lat 48.117300",
        "lon 11.516700",
        "alt 545.4 m",
        "hdop 0.9",
        "GPS     1   45  yes",
    ] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    assert!(!shown.contains("more"), "{shown}");
}

#[test]
fn screen_counts_rest_of_sky_when_satellites_overflow() {
    let shown = joined(&drawn(Screen::Gps, &view(&with_sky(30))));
    assert!(shown.lines().any(|line| line.starts_with('+') && line.ends_with(" more")), "{shown}");
}

#[test]
fn screen_leads_footer_with_fault_when_each_fault_kind_is_first() {
    let fonts = fonts();
    for view in with_each_fault() {
        let lead = words::fault(&view.faults[0]);
        let frame = drawn(Screen::Fleet { selected: 0 }, &view);
        // The footer is the lowest line, cut to fit beside its count.
        let footer = frame
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Text { y, text, .. } => Some((*y, text.as_str())),
                _ => None,
            })
            .max_by_key(|(y, text)| (*y, text.len()))
            .map(|(_, text)| text)
            .expect("a footer");
        let kept = footer.trim_end_matches("...");
        assert!(lead.starts_with(kept), "{lead:?} starts {footer:?}");
        assert!(texts(&frame).contains(&"+2"), "{:?}", texts(&frame));

        let listed = joined(&drawn(Screen::Faults { scroll: 0 }, &view));
        let first = screen::wrap(&fonts, &lead, WIDTH, Fonts::SMALL);
        assert!(listed.contains(&first[0][..first[0].len().min(20)]), "{lead} in {listed}");
        assert!(listed.contains("1 of 3"), "{listed}");
    }
}

#[test]
fn screen_shows_note_in_footer_when_no_fault() {
    let mut view = view(&fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14));
    view.notes = common::every_note();
    let frame = drawn(Screen::Fleet { selected: 0 }, &view);
    let shown = texts(&frame);
    assert!(shown.iter().any(|text| text.starts_with("buffer full wifi 1,234,567")), "{shown:?}");
}

#[test]
fn screen_says_nothing_to_list_when_faults_and_notes_are_empty() {
    let view = view(&fleet_of(1, wartui_proto::bus::NodeBoard::Carrier14));
    let shown = joined(&drawn(Screen::Faults { scroll: 0 }, &view));
    assert!(shown.contains("no faults or notes"), "{shown}");
}

#[test]
fn screen_fits_every_item_inside_screen_when_fixtures_are_longest() {
    let mut views = every_view();
    views.push(longest_view());
    for view in &views {
        for screen in screens(view) {
            let frame = drawn(screen.clone(), view);
            for item in &frame.items {
                let inside = match item {
                    Item::Text { x, y, w, h, .. } | Item::Fill { x, y, w, h, .. } => {
                        *x >= 0 && *y >= 0 && *w > 0 && *h > 0 && x + w <= WIDTH && y + h <= HEIGHT
                    }
                    Item::Line { x0, y0, x1, y1, .. } => {
                        [*x0, *x1].iter().all(|x| (0..WIDTH).contains(x))
                            && [*y0, *y1].iter().all(|y| (0..HEIGHT).contains(y))
                    }
                };
                assert!(inside, "{screen:?}: {item:?}");
            }
        }
    }
    let mut ui = UiState::new();
    ui.refused(common::LONG_REASON.repeat(4));
    for item in screen::draw(&ui, None, &fonts()).items {
        if let Item::Text { x, y, w, h, .. } = item {
            assert!(x >= 0 && y >= 0 && x + w <= WIDTH && y + h <= HEIGHT, "Home: {x},{y} {w}x{h}");
        }
    }
}

#[test]
fn screen_cuts_with_dots_when_text_is_longest() {
    let frame = drawn(Screen::Fleet { selected: 0 }, &longest_view());
    assert!(texts(&frame).iter().any(|text| text.ends_with("...")), "{:?}", texts(&frame));
}

#[test]
fn screen_writes_only_atlas_characters_when_any_fixture_is_drawn() {
    let atlas = |c: char| matches!(c, ' '..='~' | '°');
    for view in &every_view() {
        for screen in screens(view) {
            for text in texts(&drawn(screen.clone(), view)) {
                assert!(text.chars().all(atlas), "{screen:?}: {text:?}");
            }
        }
    }
}

#[test]
fn screen_says_capture_is_stopping_when_stopping_is_up() {
    let ui = UiState::at(Screen::Stopping);
    // Drawn the same with the last view or none.
    let view = view(&fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14));
    for view in [None, Some(&view)] {
        let frame = screen::draw(&ui, view, &fonts());
        assert_eq!(texts(&frame), ["stopping the capture..."]);
    }
}

#[test]
fn screen_says_capture_is_starting_when_no_view_yet() {
    let ui = UiState::at(Screen::Fleet { selected: 0 });
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains("starting"), "{shown}");
}
