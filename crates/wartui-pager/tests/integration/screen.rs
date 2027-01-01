//! Every screen, drawn from the fixtures as data: the words it shows, that nothing leaves the
//! screen, and that every character is one the atlas has.

use crate::common;

use crate::common::{
    BOARDS, SIZES, all_alive, capture_rows, every_pair_failure, every_pair_step, fleet_of,
    longest_stats, longest_view, on_usb, over_bluetooth, paired, searching, stopped_stats, view,
    with_each_fault, with_sky, with_sources,
};
use pagerctl::Color;
use wartui_app::capture::CaptureRow;
use wartui_app::settings::form::Form;
use wartui_app::settings::{
    PagerKeepRadius, PagerMapRefresh, PagerSavedStreets, PagerScreen, PagerWifiMode, Settings,
};
use wartui_app::view::{
    Augmentation, FixShown, HostShown, HostView, LinkView, NodeStatus, Planning, RateShown,
    ReceiverStatus, ReceiverSummary, ScanShown, Severity, SourceRow, View, WifiBandTotals, approx,
};
use wartui_core::engine::StopReason;
use wartui_core::source::SourceState;
use wartui_core::space::RESERVE;
use wartui_pager::capture::Summary;
use wartui_pager::fonts::Fonts;
use wartui_pager::map::{Camera, Pan, Projected, World, ZOOMS};
use wartui_pager::screen::palette;
use wartui_pager::screen::{self, Frame, HEIGHT, Item, WIDTH};
use wartui_pager::streets::Streets;
use wartui_pager::territory::Overlay;
use wartui_pager::ui::{
    Back, Borrow, CAPTURES_DELETE_BOTH, CAPTURES_DELETE_DBS, CAPTURES_DELETE_EXPORTS,
    CAPTURES_FIRST, Deleting, HomeItem, HomeLink, MENU, MENU_STOP, MapScreen, OWN_ROWS, PAGE_ROWS,
    Page, PageStage, PairEnd, PairPage, ROWS, Screen, SettingsRow, StopConfirm, Tone, UiState,
    home_items,
};
use wartui_pager::wording;
use wartui_proto::bus::{NodeBoard, Slot};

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

/// Every text box whose text is `shown`, as (x, y, width, height, color, size).
fn text_boxes(frame: &Frame, shown: &str) -> Vec<(i32, i32, i32, i32, Color, u8)> {
    frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { x, y, w, h, text, color, size } if text == shown => {
                Some((*x, *y, *w, *h, *color, *size))
            }
            _ => None,
        })
        .collect()
}

/// Every text item's text, one per line.
fn joined(frame: &Frame) -> String {
    texts(frame).join("\n")
}

/// The settings opened over `view`, the cursor on `cursor`.
fn settings(view: &View, cursor: usize) -> Screen {
    settings_with(view, PagerScreen::Normal, cursor)
}

/// The settings opened over `view`, the `screen` row at `screen` and the cursor on `cursor`.
fn settings_with(view: &View, screen: PagerScreen, cursor: usize) -> Screen {
    let form = Some(Box::new(Form::open(view, &Settings::default())));
    let wifi = PagerWifiMode::Off;
    let (keep_radius, saved_streets) = (PagerKeepRadius::Small, PagerSavedStreets::Mb100);
    let (territories, streets) = (true, true);
    let map_refresh = PagerMapRefresh::Four;
    Screen::Settings {
        screen,
        territories,
        streets,
        map_refresh,
        keep_radius,
        saved_streets,
        wifi,
        bluetooth: false,
        form,
        cursor,
    }
}

/// The Pager's own settings, opened from Home, the `Pager Wi-Fi` row at `wifi` and the cursor on
/// `cursor`.
fn own_settings(wifi: PagerWifiMode, cursor: usize) -> Screen {
    own_settings_sized(PagerSavedStreets::Mb100, wifi, cursor)
}

/// The Pager's own settings, opened from Home, the `saved streets` row at `saved_streets`, the
/// `Pager Wi-Fi` row at `wifi` and the cursor on `cursor`.
fn own_settings_sized(
    saved_streets: PagerSavedStreets,
    wifi: PagerWifiMode,
    cursor: usize,
) -> Screen {
    let (screen, keep_radius) = (PagerScreen::AwakeDimmed, PagerKeepRadius::Small);
    let (territories, streets) = (true, true);
    let map_refresh = PagerMapRefresh::Four;
    Screen::Settings {
        screen,
        territories,
        streets,
        map_refresh,
        keep_radius,
        saved_streets,
        wifi,
        bluetooth: false,
        form: None,
        cursor,
    }
}

/// `row`'s label.
fn label(row: SettingsRow) -> &'static str {
    match row {
        SettingsRow::Screen => wording::SCREEN_ROW,
        SettingsRow::Territories => wording::TERRITORIES_ROW,
        SettingsRow::Streets => wording::STREETS_ROW,
        SettingsRow::MapRefresh => wording::MAP_REFRESH_ROW,
        SettingsRow::KeepRadius => wording::KEEP_RADIUS_ROW,
        SettingsRow::SavedStreets => wording::SAVED_STREETS_ROW,
        SettingsRow::Wifi => wording::WIFI_ROW,
        SettingsRow::Bluetooth => wording::BLUETOOTH_ROW,
        SettingsRow::Shared(row) => wording::row(row),
        SettingsRow::Licenses => wording::LICENSES_ROW,
    }
}

/// A clean stop's summary, of a capture started with Bluetooth when `bluetooth`.
fn stopped(bluetooth: bool) -> Summary {
    let file = "wartui-2026-12-05-09-20-00.db";
    Summary {
        file: file.to_owned(),
        path: std::path::Path::new("/root/loot/wartui").join(file),
        stats: Some(stopped_stats(bluetooth)),
        written: 12_345,
        ..Summary::default()
    }
}

/// `summary`'s screen, with no view, as the loop draws it.
fn summarized(summary: Summary) -> Frame {
    screen::draw(&UiState::at(Screen::Summary(summary)), None, &fonts())
}

/// A summary with every line it can show, at their longest.
fn long_summary() -> Summary {
    Summary {
        stats: Some(longest_stats()),
        reason: Some(StopReason::LowSpace { free: RESERVE - 1 }),
        written: u64::MAX,
        dropped: u64::MAX,
        held: vec!["/dev/serial/by-path/platform-1e1c0000.xhci-usb-0:1.1:1.0".to_owned(); 3],
        failed: true,
        left: Some(wording::PINEAPD_BANDS_LEFT.to_owned()),
        ..stopped(true)
    }
}

/// Summaries of every kind: clean, with each source, with every warning a stop can leave, with more
/// than that, and with no stats.
fn summaries() -> Vec<Summary> {
    let with_stats = Summary { stats: Some(longest_stats()), ..stopped(true) };
    let warned = Summary {
        reason: Some(StopReason::LowSpace { free: RESERVE - 1 }),
        dropped: 1_204,
        left: Some(wording::PINEAPD_BANDS_LEFT.to_owned()),
        held: vec!["/dev/ttyACM0".to_owned()],
        ..with_stats.clone()
    };
    let longest = long_summary();
    let bare = |summary: &Summary| Summary { stats: None, ..summary.clone() };
    vec![
        stopped(false),
        stopped(true),
        bare(&stopped(true)),
        with_stats,
        bare(&warned),
        warned,
        bare(&longest),
        longest,
    ]
}

/// A page of every tone, at its longest: a long line, a path with no spaces, and many lines.
fn longest_page(stage: PageStage) -> Page {
    let long = common::LONG_REASON.repeat(3);
    let mut lines: Vec<(String, Tone)> =
        [Tone::Text, Tone::Hint, Tone::Ok, Tone::Warning, Tone::Fault]
            .into_iter()
            .map(|tone| (long.clone(), tone))
            .collect();
    lines.push(("/root/loot/wartui/wartui-2026-12-05-09-20-00.wigle.csv".to_owned(), Tone::Text));
    lines.extend((0..30).map(|i| (format!("line {i}"), Tone::Text)));
    Page { title: "Upload finished".to_owned(), lines, stage }
}

const STAGES: [PageStage; 5] = [
    PageStage::Working,
    PageStage::Confirm,
    PageStage::Sending { left: 0 },
    PageStage::Sending { left: 3 },
    PageStage::Ended,
];

/// A pairing of more steps than fit, the last ones at their longest, ended in a failure.
fn long_pairing(again: bool) -> PairPage {
    let mut steps: Vec<(String, Tone)> =
        (0..20).map(|i| (format!("step {i}"), Tone::Hint)).collect();
    steps.push((common::LONG_REASON.to_owned(), Tone::Warning));
    let text = common::LONG_REASON.repeat(2);
    PairPage {
        steps,
        end: Some(PairEnd { text, tone: Tone::Fault, again: again.then(common::heard) }),
    }
}

/// The Pager's hand-kept licenses file, which the payload's starts with.
fn kept_licenses() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/licenses.txt");
    std::fs::read_to_string(path).expect("the hand-kept licenses file")
}

/// The licenses page of the hand-kept file, from line `scroll`, over Home's Settings.
fn licenses_at(scroll: usize) -> Screen {
    let page = screen::licenses_page(&fonts(), &kept_licenses());
    let back = Box::new(own_settings(PagerWifiMode::Off, OWN_ROWS));
    Screen::Licenses { page, scroll, back }
}

/// Home's longest notice on its own page, from line `scroll`.
fn home_notice(scroll: usize) -> Screen {
    let text = common::LONG_REASON.repeat(8);
    let page = screen::home_notice_page(&fonts(), HomeLink::Bluetooth, &text, Tone::Fault)
        .expect("too long for Home");
    Screen::HomeNotice { page, scroll, cursor: HomeItem::Start }
}

/// Every screen `view` can put up: Home, its notice's page, the Bluetooth adapter's two, Pairing,
/// Connecting, Refused, the fleet, each node, its confirm, the menu, GPS, settings, faults, the
/// stop confirm, Stopping, Stopping the upload, Summary, reading the captures, the captures and
/// what they lead to.
fn screens(view: &View) -> Vec<Screen> {
    let mut screens = vec![
        Screen::Home { cursor: HomeItem::Start },
        home_notice(0),
        home_notice(usize::MAX),
        Screen::Readying(Borrow::Bluetooth),
        Screen::Readying(Borrow::Settings),
        Screen::Returning(Borrow::Bluetooth),
        Screen::Returning(Borrow::Settings),
        Screen::Pairing(PairPage::default()),
        Screen::Pairing(long_pairing(false)),
        Screen::Pairing(long_pairing(true)),
        Screen::Connecting,
        Screen::Refused { why: common::LONG_REASON.repeat(4) },
        Screen::Fleet { selected: 0 },
        Screen::Node { index: 0 },
        Screen::PowerCycle {
            index: 13,
            slot: Slot::from_u8(13).expect("a slot"),
            label: "N14".to_owned(),
        },
        Screen::Menu { cursor: 3 },
        Screen::Gps,
        Screen::Map(Box::new(MapScreen::live(None))),
        Screen::Map(Box::new(MapScreen::live(Some(World::of(common::DRIVE_END))))),
        Screen::Map(Box::new(MapScreen::saved(capture_rows(3), 1))),
        settings(view, 0),
        settings_with(view, PagerScreen::AwakeDimmed, 0),
        settings_with(view, PagerScreen::AwakeFull, 0),
        settings(view, ROWS.len() - 1),
        own_settings(PagerWifiMode::Off, 0),
        own_settings(PagerWifiMode::AllChannels, OWN_ROWS - 1),
        own_settings(PagerWifiMode::PreferSixGhz, OWN_ROWS - 1),
        own_settings(PagerWifiMode::Off, OWN_ROWS),
        licenses_at(0),
        licenses_at(60),
        licenses_at(usize::MAX),
        Screen::Licenses {
            page: screen::licenses_unread_page(),
            scroll: 0,
            back: Box::new(own_settings(PagerWifiMode::Off, OWN_ROWS)),
        },
        Screen::Faults { scroll: 0 },
        Screen::Faults { scroll: usize::MAX },
        Screen::ConfirmStop,
        Screen::ConfirmExit { left: 0 },
        Screen::ConfirmExit { left: usize::MAX },
        Screen::Stopping,
        Screen::StoppingUpload,
        Screen::ReadingCaptures { cursor: 0, ticket: 1, said: Some(common::LONG_REASON.repeat(4)) },
        Screen::Captures { list: Vec::new(), cursor: 0 },
        Screen::Captures { list: capture_rows(20), cursor: 0 },
        Screen::Captures { list: capture_rows(20), cursor: CAPTURES_FIRST + 19 },
        Screen::Captures { list: capture_rows(5), cursor: CAPTURES_FIRST + 4 },
        Screen::Captures { list: Vec::new(), cursor: CAPTURES_DELETE_BOTH },
        Screen::CaptureActions { list: capture_rows(3), at: 2, cursor: 1 },
        Screen::ConfirmDelete { list: capture_rows(3), what: Deleting::One(2), cursor: 0 },
        Screen::ConfirmDelete { list: exported_rows(3), what: Deleting::One(2), cursor: 1 },
        Screen::ConfirmDelete { list: capture_rows(20), what: Deleting::Dbs, cursor: 0 },
        Screen::ConfirmDelete { list: capture_rows(20), what: Deleting::Exports, cursor: 0 },
        Screen::ConfirmDelete { list: capture_rows(20), what: Deleting::DbsAndExports, cursor: 0 },
        Screen::Exported {
            page: longest_page(PageStage::Ended),
            scroll: 0,
            list: capture_rows(3),
            at: 0,
        },
    ];
    screens.extend(summaries().into_iter().map(Screen::Summary));
    for stage in STAGES {
        for scroll in [0, 3, usize::MAX] {
            for stop in [StopConfirm::Closed, StopConfirm::Open, StopConfirm::Overtaken] {
                let back = Back::Captures { list: capture_rows(2), cursor: 1 };
                screens.push(Screen::Upload { page: longest_page(stage), scroll, back, stop });
            }
        }
    }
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
    views.extend([
        longest_view(),
        view(&with_sky(0)),
        view(&with_sky(30)),
        view(&with_sources()),
        View {
            faults: common::every_fault(),
            notes: common::every_note(),
            ..view(&with_sources())
        },
    ]);
    // The fix wait's box, over a full fleet and over the longest.
    let waiting = |snapshot| View { awaiting_fix: true, ..view(&snapshot) };
    views.push(waiting(fleet_of(14, wartui_proto::bus::NodeBoard::Carrier14)));
    views.push(View { awaiting_fix: true, ..longest_view() });
    for snapshot in [with_sky(30), searching(with_sky(30))] {
        for snapshot in [snapshot.clone(), on_usb(snapshot)] {
            let view = over_bluetooth(&snapshot);
            views.extend([View { awaiting_fix: true, ..view.clone() }, view]);
        }
    }
    views
}

/// A severity's place in the problem line: faults first.
fn rank(severity: Severity) -> u8 {
    match severity {
        Severity::Fault => 0,
        Severity::Warning => 1,
        Severity::Notice => 2,
        Severity::Ok => 3,
    }
}

#[test]
fn screen_shows_every_label_and_worst_status_when_fleet_is_up() {
    for board in BOARDS {
        for n in SIZES {
            let view = view(&fleet_of(n, board));
            let frame = drawn(Screen::Fleet { selected: 0 }, &view);
            let shown = texts(&frame);
            for node in &view.nodes {
                assert!(shown.contains(&node.name()), "{board} {n}: {} in {shown:?}", node.name());
            }
            let worst = view
                .nodes
                .iter()
                .filter(|node| node.severity != Severity::Ok)
                .min_by_key(|node| (rank(node.severity), node.slot.index));
            if let Some(node) = worst {
                let line = format!("{} {}", node.name(), wording::status(node.status));
                assert!(shown.contains(&line.as_str()), "{board} {n}: {line} in {shown:?}");
            }
        }
    }
}

#[test]
fn screen_lists_problems_worst_first_when_nodes_are_not_ok() {
    let frame = drawn(Screen::Fleet { selected: 0 }, &view(&fleet_of(14, NodeBoard::Carrier14)));
    let shown = texts(&frame);
    let at = shown.iter().position(|text| *text == "8 ok").expect("the ok count");
    // The two faults by slot, then the warnings.
    assert_eq!(shown[at + 1..at + 4], ["N10 needs update", "N13 newer firmware", "N5 stale"]);
    assert!(shown.last().is_some_and(|text| text.ends_with("...")), "{shown:?}");
}

#[test]
fn screen_shows_unique_wifi_in_largest_size_when_fleet_is_up() {
    for view in every_view() {
        let frame = drawn(Screen::Fleet { selected: 0 }, &view);
        let count = format!("~{}", approx(view.totals.unique_wifi));
        let big = frame.items.iter().any(|item| {
            matches!(item, Item::Text { text, size, .. } if *text == count && *size == Fonts::BIG)
        });
        assert!(big, "{count} in {:?}", texts(&frame));
        for item in &frame.items {
            if let Item::Text { text, size, .. } = item {
                assert!(*size < Fonts::BIG || *text == count, "{item:?}");
            }
        }
    }
}

#[test]
fn screen_lists_wifi_band_estimates_in_band_order_when_counts_are_zero_or_typical() {
    let mut view = view(&fleet_of(14, NodeBoard::Carrier14));
    for (bands, counts) in [
        (WifiBandTotals::default(), ["~0", "~0", "~0"]),
        (WifiBandTotals { ghz2_4: 9_840, ghz5: 5_920, ghz6: 840 }, ["~9840", "~5920", "~840"]),
    ] {
        view.totals.wifi_by_band = bands;
        let frame = drawn(Screen::Fleet { selected: 0 }, &view);
        let labels: Vec<_> =
            texts(&frame).into_iter().filter(|text| ["2.4G", "5G", "6G"].contains(text)).collect();
        assert_eq!(labels, ["2.4G", "5G", "6G"]);
        let mut previous_bottom = 0;
        for (label, count) in [("2.4G", counts[0]), ("5G", counts[1]), ("6G", counts[2])] {
            let label_box = text_boxes(&frame, label).into_iter().next().expect(label);
            let count_box = text_boxes(&frame, count)
                .into_iter()
                .find(|(_, y, ..)| *y == label_box.1)
                .expect(count);
            assert_eq!(label_box.4, palette::WIFI_BAND);
            assert_eq!(label_box.5, Fonts::SMALL);
            assert_eq!(count_box.4, palette::TEXT);
            assert_eq!(count_box.5, Fonts::SMALL);
            assert_eq!(count_box.1, label_box.1);
            assert!(label_box.0 + label_box.2 <= count_box.0, "{label_box:?} {count_box:?}");
            assert!(label_box.1 >= previous_bottom, "{label_box:?} after {previous_bottom}");
            previous_bottom = label_box.1 + label_box.3;
        }
        assert!(texts(&frame).contains(&"N14"), "the node strip remains visible");
    }
}

#[test]
fn screen_keeps_wifi_band_counts_clear_of_other_counters_when_counts_are_maximum() {
    let view = longest_view();
    let frame = drawn(Screen::Fleet { selected: 0 }, &view);
    let maximum = format!("~{}", approx(u64::MAX));
    let wifi_box = frame
        .items
        .iter()
        .find_map(|item| match item {
            Item::Text { x, y, w, h, text, color, size }
                if text == &maximum && *size == Fonts::BIG && *color == palette::TEXT =>
            {
                Some((*x, *y, *w, *h))
            }
            _ => None,
        })
        .expect("the overall count stays large");
    let ble_count = format!("~{} BLE", approx(u64::MAX));
    let ble_box = frame
        .items
        .iter()
        .find_map(|item| match item {
            Item::Text { x, y, w, h, text, .. } if text == &ble_count => Some((*x, *y, *w, *h)),
            _ => None,
        })
        .expect("the Bluetooth count remains visible");
    let aps = text_boxes(&frame, "unique APs").into_iter().next().expect("the AP count's label");
    let aps_box = (aps.0, aps.1, aps.2, aps.3);
    let node_box = text_boxes(&frame, "N14").into_iter().next().expect("the node strip");
    // The header's rule is the topmost line across the whole screen.
    let header_rule = frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Line { x0: 0, y0, x1, y1, .. } if *x1 == WIDTH - 1 && y0 == y1 => Some(*y0),
            _ => None,
        })
        .min()
        .expect("the header's rule");
    let mut band_boxes = Vec::new();
    for (label, count) in ["2.4G", "5G", "6G"].into_iter().zip([maximum.as_str(); 3]) {
        let label_box = text_boxes(&frame, label).into_iter().next().expect(label);
        let count_box = text_boxes(&frame, count)
            .into_iter()
            .find(|(_, y, ..)| *y == label_box.1)
            .expect(count);
        assert!(label_box.0 + label_box.2 <= count_box.0, "{label_box:?} {count_box:?}");
        assert!(label_box.0 >= 0 && count_box.0 + count_box.2 <= WIDTH);
        assert!(label_box.1 + label_box.3 <= node_box.1, "band stack overlaps the node strip");
        assert!(label_box.1 > header_rule, "band stack overlaps the header");
        band_boxes.extend([label_box, count_box]);
    }
    let overlaps = |a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)| {
        a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
    };
    let existing = [wifi_box, aps_box, ble_box, (node_box.0, node_box.1, node_box.2, node_box.3)];
    for (index, band_box) in band_boxes.iter().enumerate() {
        for existing_box in existing {
            assert!(!overlaps((band_box.0, band_box.1, band_box.2, band_box.3), existing_box,));
        }
        for other in band_boxes.iter().skip(index + 1) {
            assert!(
                !overlaps(
                    (band_box.0, band_box.1, band_box.2, band_box.3),
                    (other.0, other.1, other.2, other.3),
                ),
                "{band_box:?} overlaps {other:?}"
            );
        }
    }
}

#[test]
fn screen_shows_fault_when_a_node_faults() {
    let ok = view(&all_alive(7, NodeBoard::Carrier14));
    let mut faulted = ok.clone();
    faulted.nodes[3].severity = Severity::Fault;
    faulted.nodes[3].status = NodeStatus::NeedsUpdate;
    let red = |frame: &Frame| {
        let fill = frame.items.iter().any(
            |item| matches!(item, Item::Fill { color, .. } if *color == screen::palette::FAULT),
        );
        let named = frame.items.iter().any(|item| {
            matches!(item, Item::Text { text, color, .. }
                if *color == screen::palette::FAULT && text.starts_with("N4 "))
        });
        (fill, named)
    };
    assert_eq!(red(&drawn(Screen::Fleet { selected: 0 }, &faulted)), (true, true));
    assert_eq!(red(&drawn(Screen::Fleet { selected: 0 }, &ok)), (false, false));
}

#[test]
fn screen_shows_fault_footer_at_body_size_when_a_fault_is_listed() {
    for view in with_each_fault() {
        let lead = wording::fault(&view.faults[0]);
        let frame = drawn(Screen::Fleet { selected: 0 }, &view);
        let footer = frame.items.iter().find_map(|item| match item {
            Item::Text { text, color, size, y, h, .. }
                if *color == screen::palette::WARNING && *size == Fonts::BODY =>
            {
                Some((text.as_str(), y + h))
            }
            _ => None,
        });
        let (text, bottom) = footer.expect("a footer at body size");
        assert!(lead.starts_with(text.trim_end_matches("...")), "{lead:?} starts {text:?}");
        assert!(bottom <= HEIGHT && bottom > HEIGHT - 4, "{bottom}");
    }
}

/// The text items of `frame`, each with its color.
fn colored(frame: &Frame) -> Vec<(&str, Color)> {
    frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { text, color, .. } => Some((text.as_str(), *color)),
            _ => None,
        })
        .collect()
}

#[test]
fn screen_shows_stopped_scan_when_fleet_is_all_ok() {
    let mut view = view(&all_alive(7, NodeBoard::Carrier14));
    view.fleet.scan = ScanShown::Stopped;
    let frame = drawn(Screen::Fleet { selected: 0 }, &view);
    let shown = colored(&frame);
    let scan = shown.iter().position(|item| *item == ("scan stopped", screen::palette::WARNING));
    let ok = shown.iter().position(|(text, _)| *text == "7 ok");
    assert!(scan.is_some() && scan < ok, "{shown:?}");
}

#[test]
fn screen_shows_planner_when_no_node_holds_a_share() {
    let mut view = view(&all_alive(7, NodeBoard::Carrier14));
    view.fleet.planning = Planning::NoneUsable { alive: 7 };
    let frame = drawn(Screen::Fleet { selected: 0 }, &view);
    let words = wording::planning(view.fleet.planning);
    let shown = colored(&frame);
    assert!(shown.contains(&(words.as_str(), screen::palette::FAULT)), "{shown:?}");
}

#[test]
fn screen_shows_source_rows_under_sightings_when_menu_is_up_and_capture_has_sources() {
    let mut view = view(&with_sources());
    view.sources[0].recorded = 1_204;
    let frame = drawn(Screen::Menu { cursor: 0 }, &view);
    let shown = colored(&frame);
    let wifi = ("Pager Wi-Fi 1,204", screen::palette::OK);
    let bluetooth = ("Pager Bluetooth not allowed", screen::palette::WARNING);
    let ble = format!("ble {} sightings", wording::thousands(view.totals.bluetooth_sightings));
    let at = |text: &str| shown.iter().position(|(shown, _)| *shown == text);
    let (ble, wifi_at, bluetooth_at) = (at(&ble), at(wifi.0), at(bluetooth.0));
    assert!(shown.contains(&wifi) && shown.contains(&bluetooth), "{shown:?}");
    assert!(ble < wifi_at && wifi_at < bluetooth_at, "under the sightings, in order: {shown:?}");
    // What a source calls itself is never shown.
    assert!(!joined(&frame).contains("wlan9"), "{shown:?}");

    // A count too long for the column is cut, never the name.
    let frame = drawn(Screen::Menu { cursor: 0 }, &common::view(&with_sources()));
    let longest = texts(&frame).into_iter().find(|text| text.starts_with("Pager Wi-Fi"));
    assert!(longest.is_some_and(|text| text.ends_with("...")), "{:?}", texts(&frame));
}

#[test]
fn screen_shows_6_ghz_off_whole_beside_a_six_digit_count_when_the_radio_is_off() {
    let line = ("Pager Wi-Fi 123,456, 6 GHz off", palette::WARNING);
    let mut beside = view(&with_sources());
    let mut alone = common::no_device(&common::without_device(SourceState::SixGhzOff, None));
    for view in [&mut beside, &mut alone] {
        (view.sources[0].state, view.sources[0].recorded) = (SourceState::SixGhzOff, 123_456);
        let frame = drawn(Screen::Menu { cursor: 0 }, view);
        assert!(colored(&frame).contains(&line), "{:?}", texts(&frame));
    }
    // In place of the node cells too.
    let frame = drawn(Screen::Fleet { selected: 0 }, &alone);
    assert!(colored(&frame).contains(&line), "{:?}", texts(&frame));
}

#[test]
fn screen_shows_no_source_rows_when_menu_is_up_and_only_nodes_scan() {
    let frame = drawn(Screen::Menu { cursor: 0 }, &view(&fleet_of(14, NodeBoard::Carrier14)));
    let shown = joined(&frame);
    for name in ["Pager", "phone", "simulated", "Wi-Fi", "Bluetooth"] {
        assert!(!shown.contains(name), "{name}: {shown}");
    }
}

#[test]
fn screen_draws_fleet_as_without_sources_when_capture_has_sources() {
    // The fleet screen keeps its glance values: the sources are the menu's.
    let without = view(&fleet_of(14, NodeBoard::Carrier14));
    let with = view(&with_sources());
    assert_eq!(with.totals, without.totals);
    for selected in [0, 5] {
        let screen = Screen::Fleet { selected };
        assert_eq!(drawn(screen.clone(), &with), drawn(screen, &without));
    }
}

#[test]
fn screen_shows_scan_planner_and_sightings_when_menu_is_up() {
    for board in BOARDS {
        for n in SIZES {
            let view = view(&fleet_of(n, board));
            let frame = drawn(Screen::Menu { cursor: 0 }, &view);
            let shown = texts(&frame);
            for expected in [
                wording::link(&view),
                wording::scan(&view.fleet.scan),
                wording::planning(view.fleet.planning),
                format!("wifi {} sightings", wording::thousands(view.totals.wifi_sightings)),
            ] {
                assert!(shown.contains(&expected.as_str()), "{board} {n}: {expected} in {shown:?}");
            }
            let ble =
                format!("ble {} sightings", wording::thousands(view.totals.bluetooth_sightings));
            let shows = shown.contains(&ble.as_str());
            assert_eq!(shows, view.scans_bluetooth, "{board} {n}: {ble} in {shown:?}");
        }
    }
}

/// Every text with a Bluetooth count: `~637 BLE`, `ble 9 sightings` or the live map's `BT: 637`.
fn ble_counts(frame: &Frame) -> Vec<&str> {
    let counts =
        |text: &&str| text.contains("BLE") || text.starts_with("ble ") || text.contains("BT:");
    texts(frame).into_iter().filter(counts).collect()
}

#[test]
fn screen_shows_no_bluetooth_count_when_capture_was_started_on_wifi_alone() {
    let mut view = view(&fleet_of(14, NodeBoard::Carrier14));
    view.scans_bluetooth = false;
    let mut screens = vec![Screen::Fleet { selected: 0 }, Screen::Menu { cursor: 0 }];
    screens.push(Screen::Map(Box::new(MapScreen::live(None))));
    screens.push(Screen::Summary(stopped(false)));
    // The flag alone decides: not the scan mode, and not what was counted.
    for scan in [ScanShown::Wifi, ScanShown::WifiBluetooth { node: None }] {
        view.fleet.scan = scan;
        assert!(view.totals.unique_bluetooth > 0 && view.totals.bluetooth_sightings > 0);
        for screen in &screens {
            let frame = drawn(screen.clone(), &view);
            assert_eq!(ble_counts(&frame), Vec::<&str>::new(), "{screen:?}");
        }
    }
}

#[test]
fn screen_shows_zero_bluetooth_when_capture_scans_it_and_heard_none() {
    let mut view = view(&fleet_of(14, NodeBoard::Carrier14));
    view.totals.unique_bluetooth = 0;
    view.totals.bluetooth_sightings = 0;
    let mut summary = stopped(true);
    summary.stats.as_mut().expect("stats").totals = view.totals;
    let map = Screen::Map(Box::new(MapScreen::live(None)));
    // Whatever the planner scans now, a pause included.
    for scan in [ScanShown::Wifi, ScanShown::Stopped, ScanShown::WifiBluetooth { node: None }] {
        view.fleet.scan = scan;
        let counts = |screen: Screen| {
            let frame = drawn(screen, &view);
            ble_counts(&frame).into_iter().map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(counts(Screen::Fleet { selected: 0 }), ["~0 BLE"]);
        assert_eq!(counts(Screen::Menu { cursor: 0 }), ["ble 0 sightings"]);
        let bar = wording::map_counts(view.totals.unique_wifi, Some(0));
        assert_eq!(counts(map.clone()), [bar]);
        assert_eq!(counts(Screen::Summary(summary.clone())), ["~0 BLE", "ble 0 sightings"]);
    }
}

#[test]
fn screen_shows_host_temperature_and_battery_in_header_when_fleet_is_up() {
    let view = view(&fleet_of(7, NodeBoard::Carrier14));
    let frame = drawn(Screen::Fleet { selected: 0 }, &view);
    let shown = colored(&frame);
    assert!(shown.contains(&("56%", screen::palette::OK)), "{shown:?}");
    assert!(shown.contains(&("56 °C", screen::palette::TEXT)), "{shown:?}");
    let tail = &view.bridge.as_ref().expect("a bridge").mac_tail;
    for (text, _) in &shown {
        assert!(!text.contains(tail.as_str()), "{text} names the device");
        // The session's elapsed time, `HH:MM:SS`, is not in the header.
        let elapsed = text.len() == 8 && text.chars().all(|c| c.is_ascii_digit() || c == ':');
        assert!(!elapsed, "{text} is a timer");
    }
}

#[test]
fn screen_shows_battery_in_fault_color_when_charge_is_below_ten() {
    let mut view = view(&fleet_of(7, NodeBoard::Carrier14));
    view.host.battery_pct = Some(8);
    let frame = drawn(Screen::Fleet { selected: 0 }, &view);
    let shown = colored(&frame);
    assert!(shown.contains(&("8%", screen::palette::FAULT)), "{shown:?}");
}

#[test]
fn screen_leaves_out_temperature_and_battery_when_host_readings_are_unknown() {
    let mut view = view(&fleet_of(7, NodeBoard::Carrier14));
    view.host = HostView::default();
    let frame = drawn(Screen::Fleet { selected: 0 }, &view);
    let shown = texts(&frame);
    assert!(!shown.iter().any(|text| text.ends_with('%') || text.ends_with("°C")), "{shown:?}");
}

#[test]
fn screen_leaves_out_bridge_address_in_header_when_link_is_up_down_or_waiting() {
    let up = view(&fleet_of(1, NodeBoard::Carrier14));
    let down = View { link: LinkView { up: false, ..up.link }, ..up.clone() };
    let waiting = View { bridge: None, ..down.clone() };
    let tail = up.bridge.as_ref().expect("a bridge").mac_tail.clone();
    for (view, expected) in
        [(&up, "usb"), (&down, "usb down"), (&waiting, "usb, waiting for device")]
    {
        let line = wording::header_link(view);
        assert_eq!(line, expected);
        assert!(!line.contains(&tail), "{line}");
    }
}

/// The header's segments whole and clear of the temperature: the link, the receiver and whatever
/// `view` adds.
fn assert_header_whole(view: &View) {
    let frame = drawn(Screen::Fleet { selected: 0 }, view);
    let receiver = view.receiver.as_ref().expect("a receiver");
    let mut segments = vec![wording::header_link(view), wording::receiver_summary(receiver)];
    segments.extend((!view.position.located).then(|| "pos none".to_owned()));
    let header: Vec<(&str, i32, i32)> = frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { text, x, y: 1, w, .. } => Some((text.as_str(), *x, x + w)),
            _ => None,
        })
        .collect();
    let end = |text: &str| header.iter().find(|(t, ..)| *t == text).map(|(.., end)| *end);
    for segment in &segments {
        assert!(end(segment).is_some(), "{segment} in {header:?}");
    }
    let temp = header.iter().find(|(text, ..)| text.ends_with("°C")).expect("a temperature");
    assert!(header.iter().any(|(text, ..)| text.ends_with('%')), "a battery: {header:?}");
    let last = end(segments.last().expect("a segment")).expect("shown");
    assert!(last < temp.1, "{header:?}");
}

#[test]
fn screen_shows_whole_header_when_mtu_is_known_over_bluetooth() {
    for snapshot in [with_sky(30), searching(with_sky(30))] {
        for snapshot in [snapshot.clone(), on_usb(snapshot)] {
            let mut view = over_bluetooth(&snapshot);
            view.link.host = HostShown::Bluetooth { mtu: Some(247) };
            assert!(wording::link(&view).starts_with("bluetooth, MTU 247 "), "the menu's line");
            assert_eq!(wording::header_link(&view), "bluetooth");
            view.host = HostView { temp_mc: Some(56_600), battery_pct: Some(100) };
            if let ReceiverSummary::Positioning { satellites } =
                &mut view.receiver.as_mut().expect("a receiver").summary
            {
                *satellites = Some(24);
            }
            assert_header_whole(&view);
        }
    }
}

#[test]
fn screen_keeps_missing_position_in_header_when_link_and_receiver_are_at_their_longest() {
    let port = || "/dev/ttyUSB0".to_owned();
    let summaries = [
        ReceiverSummary::Searching,
        ReceiverSummary::Scanning { port: port(), baud: 115_200 },
        ReceiverSummary::Failed { reason: common::LONG_REASON.to_owned() },
        ReceiverSummary::StaleFix,
    ];
    let hosts = [
        HostShown::Bluetooth { mtu: Some(247) },
        HostShown::Usb { bluetooth_waits: true },
        HostShown::Usb { bluetooth_waits: false },
    ];
    let base = over_bluetooth(&on_usb(searching(with_sky(30))));
    for summary in &summaries {
        for host in hosts {
            for (up, heard) in [(true, true), (false, true), (false, false)] {
                let mut view = base.clone();
                view.host = HostView { temp_mc: Some(56_600), battery_pct: Some(100) };
                view.link = LinkView { up, host };
                view.bridge = view.bridge.filter(|_| heard);
                view.receiver.as_mut().expect("a receiver").summary = summary.clone();
                let frame = drawn(Screen::Fleet { selected: 0 }, &view);
                let shown = texts(&frame);
                assert!(shown.contains(&"pos none"), "{shown:?}");
                assert!(shown.contains(&wording::header_link(&view).as_str()), "{shown:?}");
            }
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
fn screen_outlines_selected_cell_when_fleet_is_up() {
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
                assert!(shown.contains(&wording::status(node.status)), "{shown}");
                assert!(shown.contains(&wording::share(&node.share)), "{shown}");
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
            for item in MENU.into_iter().chain(["Capture", ">"]) {
                assert!(shown.contains(&item), "{item} in {shown:?}");
            }
        }
    }
}

#[test]
fn screen_keeps_every_menu_item_and_figure_when_one_line_notice_is_up() {
    for view in [view(&fleet_of(14, NodeBoard::Carrier14)), view(&with_sources())] {
        let menu = Screen::Menu { cursor: MENU_STOP };
        let without = drawn(menu.clone(), &view);
        let mut ui = UiState::at(menu);
        ui.upload_ended(&[], &[], Some(view.now_ms));
        let with = screen::draw(&ui, Some(&view), &fonts());
        // Only the hint gives way.
        let mut expected = texts(&without);
        expected.retain(|text| *text != "B back to nodes");
        expected.push(wording::UPLOAD_FINISHED);
        assert_eq!(texts(&with), expected);
    }
}

#[test]
fn screen_shows_every_home_item_when_home_is_up() {
    let ui = UiState::new();
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    for item in ["Start  < WiFi >", "Map", "Captures", "Settings", "Exit"] {
        assert!(shown.contains(item), "{item} in {shown}");
    }
}

#[test]
fn screen_shows_scan_mode_and_how_to_change_it_when_cursor_is_on_start() {
    let wifi = joined(&home(HomeLink::Usb, HomeItem::Start, None));
    assert!(wifi.contains("Start  < WiFi >"), "{wifi}");
    assert!(wifi.contains(wording::HOME_START_HINT), "{wifi}");
    let both = joined(&home_in(HomeLink::Usb, HomeItem::Start, None, true));
    assert!(both.contains("Start  < WiFi + BT >"), "{both}");
    assert!(both.contains(wording::HOME_START_HINT), "{both}");
    let map = joined(&home(HomeLink::Usb, HomeItem::Map, None));
    assert!(map.contains(wording::HOME_HINT), "{map}");
}

/// Home with `link` picked, the cursor on `cursor`, saying `notice`, in WiFi.
fn home(link: HomeLink, cursor: HomeItem, notice: Option<&str>) -> Frame {
    home_in(link, cursor, notice, false)
}

/// Home with `link` picked, the cursor on `cursor`, saying `notice`, Start in the scan mode
/// `bluetooth` gives.
fn home_in(link: HomeLink, cursor: HomeItem, notice: Option<&str>, bluetooth: bool) -> Frame {
    let mut ui = UiState::at(Screen::Home { cursor });
    ui.link = link;
    ui.scan_bluetooth = bluetooth;
    if let Some(notice) = notice {
        ui.say(notice.to_owned(), None);
    }
    screen::draw(&ui, None, &fonts())
}

#[test]
fn screen_keeps_home_items_apart_and_on_screen_when_a_long_notice_is_said() {
    let long = common::LONG_REASON.repeat(3);
    let fonts = fonts();
    let modes = [false, true];
    for (link, bluetooth) in HomeLink::ALL
        .into_iter()
        .flat_map(|link| modes.into_iter().map(move |bluetooth| (link, bluetooth)))
    {
        for notice in [None, Some("the link closed"), Some(long.as_str())] {
            let frame = home_in(link, HomeItem::Link, notice, bluetooth);
            let mut lines: Vec<_> = frame
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Text { x, y, text, size, .. } => Some((*y, *x, text.as_str(), *size)),
                    _ => None,
                })
                // The cursor's mark shares its item's line.
                .filter(|(_, _, text, _)| *text != ">")
                .collect();
            lines.sort_unstable();
            let mut bottom = 0;
            for (y, x, text, size) in lines {
                // The items, and as many lines of notice as leave them room, share their
                // leading, never their letters.
                assert!(y + 4 >= bottom, "{text} starts at {y}, above {bottom}");
                assert!(x + fonts.width(text, size) <= WIDTH, "{text}");
                bottom = y + fonts.line(size);
            }
            assert!(bottom <= HEIGHT, "{bottom}");
            for &item in home_items(link) {
                let label = wording::home_item(item, link, bluetooth);
                assert!(texts(&frame).iter().any(|text| text.ends_with(label)), "{label}");
            }
        }
    }
}

/// Every text item of `frame` drawn in `color`.
fn in_color(frame: &Frame, color: Color) -> Vec<&str> {
    frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { text, color: drawn, .. } if *drawn == color => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn screen_cuts_home_notice_to_fewer_lines_when_more_items_leave_less_room() {
    let long = common::LONG_REASON.repeat(3);
    // Seven items over Bluetooth leave room for two lines, six over USB or with no device for
    // three.
    for (link, lines) in [(HomeLink::Bluetooth, 2), (HomeLink::Usb, 3), (HomeLink::None, 3)] {
        assert_eq!(home_items(link).len(), 9 - lines, "{link:?}");
        let frame = home(link, HomeItem::Start, Some(&long));
        let notice = in_color(&frame, screen::palette::FAULT);
        assert_eq!(notice.len(), lines, "{notice:?}");
        assert!(notice[lines - 1].ends_with("..."), "{notice:?}");
    }
}

#[test]
fn screen_draws_home_notice_in_its_tone_when_one_is_said() {
    let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Settings });
    ui.say_in("settings applied; saved to wartui.toml".to_owned(), None, Tone::Ok);
    let frame = screen::draw(&ui, None, &fonts());
    let saved = in_color(&frame, screen::palette::OK);
    assert!(saved.contains(&"settings applied; saved to wartui.toml"), "{saved:?}");
    let mut ui = UiState::new();
    ui.home(Some("the link closed".to_owned()));
    let frame = screen::draw(&ui, None, &fonts());
    assert_eq!(in_color(&frame, screen::palette::FAULT), ["the link closed"]);
}

/// Home's notice page over Bluetooth for `text`, from line `scroll`.
fn notice_page(text: &str, scroll: usize) -> (Page, Frame) {
    let fonts = fonts();
    let page = screen::home_notice_page(&fonts, HomeLink::Bluetooth, text, Tone::Warning)
        .expect("too long for Home");
    let ui =
        UiState::at(Screen::HomeNotice { page: page.clone(), scroll, cursor: HomeItem::Start });
    (page, screen::draw(&ui, None, &fonts))
}

#[test]
fn screen_keeps_home_notice_on_home_only_when_its_lines_hold_it_whole() {
    let fonts = fonts();
    let long = common::LONG_REASON.repeat(3);
    let notices = ["the link closed", wording::ADAPTER_SLOW, wording::CANNOT_CONNECT, &long];
    for link in HomeLink::ALL {
        for notice in notices {
            let page = screen::home_notice_page(&fonts, link, notice, Tone::Fault);
            let frame = home(link, HomeItem::Start, Some(notice));
            let said = in_color(&frame, palette::FAULT).join(" ");
            // Home cuts exactly the notices that get a page.
            assert_eq!(page.is_some(), said.ends_with("..."), "{link:?}: {said}");
            if page.is_none() {
                assert_eq!(said, wording::ascii(notice), "{link:?}");
            }
        }
    }
    // The longest notice the Pager says alone fits Home's two lines over Bluetooth.
    assert!(
        screen::home_notice_page(&fonts, HomeLink::Bluetooth, wording::ADAPTER_SLOW, Tone::Fault)
            .is_none()
    );
    assert!(screen::home_notice_page(&fonts, HomeLink::Bluetooth, &long, Tone::Fault).is_some());
}

#[test]
fn screen_draws_notice_page_whole_and_wrapped_when_home_notice_is_too_long() {
    let fonts = fonts();
    for text in [&common::LONG_REASON.repeat(2), &common::LONG_REASON.repeat(3)] {
        let (_, frame) = notice_page(text, 0);
        for item in &frame.items {
            assert!(inside(item), "{item:?}");
        }
        let shown = texts(&frame);
        assert_eq!(shown.first(), Some(&wording::HOME_TITLE), "{shown:?}");
        assert_eq!(shown.last(), Some(&"B or A back"), "{shown:?}");
        // Every word, in the notice's tone, and no line cut.
        let said = in_color(&frame, palette::WARNING);
        assert_eq!(said.join(" "), wording::ascii(text));
        assert!(said.len() > 1, "{said:?}");
        for line in said {
            assert!(!line.ends_with("..."), "{line}");
            assert!(fonts.width(line, Fonts::SMALL) <= WIDTH - 2 * 4, "{line}");
        }
    }
}

#[test]
fn screen_shows_notice_page_from_its_scroll_when_text_is_longer_than_page() {
    let long = common::LONG_REASON.repeat(8);
    let (page, top) = notice_page(&long, 0);
    let first = in_color(&top, palette::WARNING);
    // Longer than the page: it says where it stands, and the rest is a scroll away.
    assert!(first.len() < page.lines.len(), "{first:?}");
    assert!(texts(&top).contains(&format!("1 of {}", page.lines.len()).as_str()));
    let last = page.lines.len() - 1;
    let (_, end) = notice_page(&long, last);
    assert_eq!(in_color(&end, palette::WARNING), [page.lines[last].0.as_str()]);
}

#[test]
fn screen_shows_the_link_and_how_to_change_it_when_home_is_up() {
    let usb = joined(&home(HomeLink::Usb, HomeItem::Map, None));
    assert!(usb.contains("Link  < USB >") && !usb.contains("Pair device"), "{usb}");
    assert!(usb.contains(wording::HOME_HINT), "{usb}");
    let bluetooth = joined(&home(HomeLink::Bluetooth, HomeItem::Link, None));
    assert!(bluetooth.contains("Link  < Bluetooth >"), "{bluetooth}");
    assert!(bluetooth.contains("Pair device"), "{bluetooth}");
    assert!(bluetooth.contains(wording::HOME_LINK_HINT), "{bluetooth}");
}

#[test]
fn screen_offers_no_pairing_when_the_link_is_none() {
    let none = joined(&home(HomeLink::None, HomeItem::Link, None));
    assert!(none.contains("Link  < None >") && !none.contains("Pair device"), "{none}");
    assert!(none.contains(wording::HOME_LINK_HINT), "{none}");
}

/// The running capture's screens, over `view`, each with its name.
fn capture_screens(view: &View) -> Vec<(&'static str, Frame)> {
    vec![
        ("fleet", drawn(Screen::Fleet { selected: 0 }, view)),
        ("menu", drawn(Screen::Menu { cursor: 0 }, view)),
        ("gps", drawn(Screen::Gps, view)),
        ("faults", drawn(Screen::Faults { scroll: 0 }, view)),
        ("settings", drawn(settings(view, 0), view)),
        ("settings scrolled", drawn(settings(view, ROWS.len() - 1), view)),
        ("stop", drawn(Screen::ConfirmStop, view)),
        ("map", drawn(Screen::Map(Box::new(MapScreen::live(None))), view)),
    ]
}

#[test]
fn screen_mentions_no_link_fault_node_or_wait_for_a_device_when_capture_has_none() {
    let running = SourceState::Running;
    let both = common::without_device(running, Some(running));
    let views = [
        common::without_device(running, None),
        common::without_device(SourceState::RadioOff, Some(SourceState::Refused)),
        common::awaiting_fix(both.clone()),
        both,
    ];
    for view in views.iter().map(common::no_device) {
        for (name, frame) in capture_screens(&view) {
            assert!(frame.items.iter().all(inside), "{name}");
            // The settings' rows about the nodes stay, each locked for want of a device.
            let rows = name.starts_with("settings");
            for text in texts(&frame) {
                for word in [
                    "link down",
                    "device down",
                    "waiting for device",
                    "waiting for nodes",
                    "scan -",
                ] {
                    assert!(!text.contains(word), "{name}: {text}");
                }
                assert!(rows || !text.contains("node"), "{name}: {text}");
            }
        }
    }
}

#[test]
fn screen_shows_sources_and_scan_in_place_of_nodes_when_capture_has_no_device() {
    let running = SourceState::Running;
    let live = common::no_device(&common::without_device(running, Some(SourceState::Refused)));
    let frame = drawn(Screen::Fleet { selected: 0 }, &live);
    let shown = texts(&frame);
    for line in ["no device", "Pager Wi-Fi 41,204", "Pager Bluetooth not allowed", "scan wifi + bt"]
    {
        assert!(shown.contains(&line), "{line} in {shown:?}");
    }
    let refused = in_color(&frame, screen::source_color(SourceState::Refused));
    assert!(refused.contains(&"Pager Bluetooth not allowed"), "as beside a device: {refused:?}");
    // No cell of a node, empty or not: a slot's is drawn with fills in the outline's color.
    let slots = |frame: &Frame| {
        let dim = |item: &&Item| matches!(item, Item::Fill { color, .. } if *color == palette::DIM);
        frame.items.iter().filter(dim).count()
    };
    assert!(
        slots(&drawn(Screen::Fleet { selected: 0 }, &view(&fleet_of(1, NodeBoard::Carrier14)))) > 0
    );
    assert_eq!(slots(&frame), 0, "no outline of a slot");
    let menu = joined(&drawn(Screen::Menu { cursor: 0 }, &live));
    for line in ["no device", "scan wifi + bt", "wifi 41,204 sightings", "Pager Wi-Fi 41,204"] {
        assert!(menu.contains(line), "{line} in {menu}");
    }
}

#[test]
fn screen_waits_for_a_fix_when_a_capture_with_no_device_starts() {
    let running = SourceState::Running;
    let waiting = common::awaiting_fix(common::without_device(running, None));
    let shown = joined(&drawn(Screen::Fleet { selected: 0 }, &common::no_device(&waiting)));
    assert!(shown.contains("A start without a fix"), "{shown}");
    assert!(shown.contains("scan waits for a GPS fix"), "{shown}");
}

#[test]
fn screen_looks_over_the_picked_link_when_connecting() {
    let mut ui = UiState::at(Screen::Connecting);
    ui.link = HomeLink::Bluetooth;
    let frame = screen::draw(&ui, None, &fonts());
    assert!(texts(&frame).contains(&wording::CONNECTING_BLUETOOTH), "{:?}", texts(&frame));
    assert!(!texts(&frame).contains(&wording::CONNECTING), "{:?}", texts(&frame));
}

#[test]
fn screen_says_what_it_waits_for_when_the_adapter_moves() {
    let shown = |screen| joined(&screen::draw(&UiState::at(screen), None, &fonts()));
    let readying = shown(Screen::Readying(Borrow::Bluetooth));
    assert!(readying.contains(wording::ADAPTER_READYING), "{readying}");
    assert!(readying.contains("B cancel"), "{readying}");
    let returning = shown(Screen::Returning(Borrow::Bluetooth));
    assert!(returning.contains(wording::ADAPTER_RETURNING), "{returning}");
    assert!(!returning.contains("B "), "no button does anything: {returning}");
}

#[test]
fn screen_says_the_captures_are_read_when_they_are_being_read() {
    let ui = UiState::at(Screen::ReadingCaptures { cursor: 0, ticket: 1, said: None });
    let frame = screen::draw(&ui, None, &fonts());
    assert_eq!(texts(&frame), ["Captures", wording::CAPTURES_READING, "B back"]);
}

#[test]
fn screen_names_no_bluetooth_when_a_usb_capture_borrows_the_pagers_settings() {
    let shown = |screen| joined(&screen::draw(&UiState::at(screen), None, &fonts()));
    let readying = shown(Screen::Readying(Borrow::Settings));
    assert!(readying.contains(wording::SETTINGS_READYING), "{readying}");
    assert!(readying.contains("B cancel"), "{readying}");
    let returning = shown(Screen::Returning(Borrow::Settings));
    assert!(returning.contains(wording::SETTINGS_RETURNING), "{returning}");
    assert!(!returning.contains("B "), "no button does anything: {returning}");
    for said in [readying, returning] {
        assert!(!said.contains("Bluetooth"), "{said}");
    }
}

#[test]
fn screen_shows_each_step_when_pairing_runs() {
    let mut ui = UiState::at(Screen::Pairing(PairPage::default()));
    for step in every_pair_step() {
        ui.pair_step(&step);
        let shown = joined(&screen::draw(&ui, None, &fonts()));
        assert!(shown.contains("Pair device") && shown.contains("B cancel"), "{shown}");
        // The latest step, whose end its last line holds.
        let text = wording::pair_step(&step);
        let end = text.split(' ').next_back().expect("a word");
        assert!(shown.contains(end), "{text} in {shown}");
    }
}

#[test]
fn screen_shows_the_whole_result_when_pairing_ends() {
    let ended = every_pair_failure().into_iter().map(Err).chain([Ok(paired(true))]);
    for ended in ended {
        let mut ui = UiState::at(Screen::Pairing(PairPage::default()));
        for step in every_pair_step() {
            ui.pair_step(&step);
        }
        ui.pair_ended(&ended);
        let Screen::Pairing(page) = &ui.screen else { panic!("{:?}", ui.screen) };
        let end = page.end.clone().expect("ended");
        let shown = texts(&screen::draw(&ui, None, &fonts())).join(" ");
        assert!(shown.contains(&end.text), "{} in {shown}", end.text);
        assert_eq!(shown.contains(wording::PAIR_AGAIN), end.again.is_some(), "{shown}");
        let hint =
            if end.again.is_some() { wording::PAIR_AGAIN_HINT } else { wording::PAIR_ENDED_HINT };
        assert!(shown.contains(hint), "{hint} in {shown}");
    }
}

#[test]
fn screen_shows_refusal_when_capture_did_not_start() {
    let mut ui = UiState::new();
    ui.refused("creating wartui.db: the file exists".to_owned());
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains("Capture not started"), "{shown}");
    assert!(shown.contains("the file exists"), "{shown}");
    assert!(shown.contains("B home"), "{shown}");
}

#[test]
fn screen_shows_reason_on_home_when_link_closed() {
    let mut ui = UiState::new();
    ui.home(Some("the link closed".to_owned()));
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains("the link closed"), "{shown}");
}

#[test]
fn screen_shows_latest_reason_when_connecting() {
    let mut ui = UiState::at(Screen::Connecting);
    let frame = screen::draw(&ui, None, &fonts());
    assert!(texts(&frame).contains(&wording::CONNECTING), "{:?}", texts(&frame));
    assert!(texts(&frame).contains(&"B cancel"), "{:?}", texts(&frame));
    ui.say("no device found".to_owned(), None);
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains("no device found"), "{shown}");
}

#[test]
fn screen_shows_each_row_and_lock_when_settings_are_up() {
    // Seven nodes on a carrier with no fan, scanning on the even plan.
    let mut snapshot = fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14);
    let even = wartui_proto::plan::Planner::Even;
    snapshot.planner =
        Some(wartui_proto::plan::PlanSettings { planner: even, ..Default::default() });
    let view = view(&snapshot);
    let mut seen = String::new();
    for cursor in 0..ROWS.len() {
        seen.push_str(&joined(&drawn(settings(&view, cursor), &view)));
        seen.push('\n');
    }
    for &row in &ROWS {
        assert!(seen.contains(label(row)), "{} in {seen}", label(row));
    }
    for expected in [
        "< normal >",
        "< on >",
        "  on",
        "< off >",
        "< All >",
        "even plan",
        "no fan",
        "gps update rate",
        "< 5 Hz >",
        "  4 a second",
        "< 4 a second >",
        "  80 km (50 mi)",
        "< 80 km (50 mi) >",
        "  100 MB",
        "< 100 MB >",
        "1 of 18",
    ] {
        assert!(seen.contains(expected), "{expected} in {seen}");
    }
}

#[test]
fn screen_shows_screen_row_whole_when_it_holds_each_value() {
    let view = view(&fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14));
    for (screen, value) in [
        (PagerScreen::Normal, "normal"),
        (PagerScreen::AwakeDimmed, "awake, dimmed"),
        (PagerScreen::AwakeFull, "awake, full"),
    ] {
        // A value that did not fit its column would be cut with dots.
        let picked = drawn(settings_with(&view, screen, 0), &view);
        assert!(texts(&picked).contains(&format!("< {value} >").as_str()), "{picked:?}");
        let passed = drawn(settings_with(&view, screen, 1), &view);
        assert!(texts(&passed).contains(&format!("  {value}").as_str()), "{passed:?}");
    }
}

#[test]
fn screen_shows_wifi_row_under_saved_streets_row_when_it_holds_each_value() {
    let view = view(&fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14));
    let values = ["off", "all channels", "prefer 6 GHz"];
    for (wifi, value) in PagerWifiMode::ALL.into_iter().zip(values) {
        let form = Some(Box::new(Form::open(&view, &Settings::default())));
        let screen = PagerScreen::Normal;
        let (territories, streets, keep_radius) = (true, true, PagerKeepRadius::Small);
        let saved_streets = PagerSavedStreets::Mb100;
        let screen = Screen::Settings {
            screen,
            territories,
            streets,
            map_refresh: PagerMapRefresh::Four,
            keep_radius,
            saved_streets,
            wifi,
            bluetooth: false,
            form,
            cursor: 6,
        };
        let shown = texts(&drawn(screen, &view)).join("\n");
        // Whole, so the widest value fits beside its label uncut.
        assert!(
            shown.contains(&format!("saved streets\n  100 MB\n>\nPager Wi-Fi\n< {value} >")),
            "{shown}"
        );
    }
}

#[test]
fn screen_shows_bluetooth_row_under_wifi_row_when_it_holds_each_value() {
    let view = view(&fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14));
    // On a capture's Settings and on Home's.
    for screen in [settings(&view, 7), own_settings(PagerWifiMode::Off, 7)] {
        for (on, value) in [(false, "off"), (true, "on")] {
            let mut screen = screen.clone();
            if let Screen::Settings { bluetooth, .. } = &mut screen {
                *bluetooth = on;
            }
            let shown = texts(&drawn(screen, &view)).join("\n");
            // Whole, so the label is not cut.
            let expected = format!("Pager Wi-Fi\n  off\n>\nPager Bluetooth\n< {value} >");
            assert!(shown.contains(&expected), "{shown}");
        }
    }
}

#[test]
fn screen_keeps_cursor_row_on_screen_when_settings_scroll() {
    let view = view(&fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14));
    let last = ROWS[ROWS.len() - 1];
    let frame = drawn(settings(&view, ROWS.len() - 1), &view);
    assert!(texts(&frame).contains(&label(last)), "{:?}", texts(&frame));
    assert!(texts(&frame).contains(&"18 of 18"), "{:?}", texts(&frame));
}

#[test]
fn screen_shows_fix_wait_box_when_scan_awaits_fix() {
    let view =
        View { awaiting_fix: true, ..view(&fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14)) };
    let frame = drawn(Screen::Fleet { selected: 0 }, &view);
    let shown = joined(&frame);
    assert!(shown.contains("waiting for a GPS fix"), "{shown}");
    assert!(shown.contains("gps: off"), "{shown}");
    assert!(shown.contains("B menu  A start without a fix"), "{shown}");
    let band =
        text_boxes(&frame, "2.4G").into_iter().next().expect("band labels under the overlay");
    let band_at = frame
        .items
        .iter()
        .position(|item| matches!(item, Item::Text { text, .. } if text == "2.4G"))
        .expect("the band stack");
    let node_at = frame
        .items
        .iter()
        .position(|item| matches!(item, Item::Text { text, .. } if text == "N7"))
        .expect("the node strip");
    let overlay_at = frame
        .items
        .iter()
        .position(|item| match item {
            Item::Fill { x, y, w, h, color } => {
                *color == Color::BLACK
                    && *x <= band.0
                    && *y <= band.1
                    && band.0 + band.2 <= x + w
                    && band.1 + band.3 <= y + h
            }
            _ => false,
        })
        .expect("the black GPS-wait overlay covers the band stack");
    assert!(band_at < overlay_at && node_at < overlay_at);
}

#[test]
fn screen_names_receiver_in_fix_wait_box_when_one_is_read() {
    let looks = searching(with_sky(9));
    for (snapshot, status) in [
        (looks.clone(), "gps: searching on device"),
        (on_usb(looks), "gps: searching on /dev/ttyUSB0"),
        (on_usb(with_sky(9)), "gps: 3D fix (DGPS) on /dev/ttyUSB0"),
    ] {
        let view = View { awaiting_fix: true, ..over_bluetooth(&snapshot) };
        let frame = drawn(Screen::Fleet { selected: 0 }, &view);
        assert!(texts(&frame).contains(&status), "{status} in {:?}", texts(&frame));
    }
    // The longest status is whole too.
    let mut view = View { awaiting_fix: true, ..over_bluetooth(&on_usb(with_sky(9))) };
    let receiver = view.receiver.as_mut().expect("a receiver");
    let fix = FixShown::ThreeD { augmented: Augmentation::DeadReckoning };
    receiver.status = ReceiverStatus::Reading { fix, silent_secs: Some(3_600) };
    let frame = drawn(Screen::Fleet { selected: 0 }, &view);
    let status = "gps: 3D fix (dead reckoning) on /dev/ttyUSB0, silent 3600 s";
    assert!(texts(&frame).contains(&status), "{:?}", texts(&frame));
}

#[test]
fn screen_shows_question_when_power_cycle_confirm_is_up() {
    let view = view(&fleet_of(7, wartui_proto::bus::NodeBoard::Carrier14));
    let slot = Slot::from_u8(2).expect("a slot");
    let shown =
        joined(&drawn(Screen::PowerCycle { index: 2, slot, label: "N3".to_owned() }, &view));
    assert!(shown.contains("power-cycle N3?") && shown.contains("B no  A yes"), "{shown}");
}

#[test]
fn screen_keeps_confirm_hint_when_notice_is_shown() {
    // A device's answer can set a notice while the confirm is open.
    let view = longest_view();
    let slot = Slot::from_u8(13).expect("a slot");
    let mut ui = UiState::at(Screen::PowerCycle { index: 13, slot, label: "N14".to_owned() });
    ui.say(common::LONG_REASON.repeat(3), Some(view.now_ms));
    let frame = screen::draw(&ui, Some(&view), &fonts());
    let shown = texts(&frame);
    assert!(shown.contains(&"B no  A yes"), "{shown:?}");
    let notice = wording::ascii(&common::LONG_REASON.repeat(3));
    let first = notice.split(' ').find(|word| !word.is_empty()).expect("a word");
    assert!(shown.iter().any(|text| text.starts_with(first)), "{first} in {shown:?}");
    let hint_y = frame.items.iter().find_map(|item| match item {
        Item::Text { y, text, .. } if text == "B no  A yes" => Some(*y),
        _ => None,
    });
    for item in &frame.items {
        if let Item::Text { x, y, w, h, text, .. } = item {
            let inside = *x >= 0 && *y >= 0 && x + w <= WIDTH && y + h <= HEIGHT;
            assert!(inside, "{item:?}");
            // Every other line ends above the hint.
            assert!(text == "B no  A yes" || Some(y + h) <= hint_y, "{item:?}");
        }
    }
}

/// `text` as the Summary wraps it, each line.
fn wrapped(text: &str) -> Vec<String> {
    screen::wrap(&fonts(), &wording::ascii(text), WIDTH - 8, Fonts::SMALL)
}

/// The Summary's warnings, wrapped, in order.
fn warnings(summary: &Summary) -> Vec<String> {
    let mut said: Vec<String> = summary.reason.map(wording::capture_stopped).into_iter().collect();
    if summary.failed {
        said.push("the capture may not have saved completely".to_owned());
    }
    said.extend(summary.left.clone());
    said.extend(summary.held.iter().map(|path| wording::held_port(path)));
    said.iter().flat_map(|text| wrapped(text)).collect()
}

#[test]
fn screen_shows_why_when_summary_is_of_a_capture_that_stopped_itself() {
    // Whole, with everything else the Summary can say at its longest, a notice included.
    let mut ui = UiState::at(Screen::Summary(long_summary()));
    ui.say(common::LONG_REASON.repeat(3), None);
    let why = "stopped: disk nearly full, 255 MB free";
    for frame in [summarized(long_summary()), screen::draw(&ui, None, &fonts())] {
        assert!(texts(&frame).contains(&why), "{:?}", texts(&frame));
    }
    let full = Summary { reason: Some(StopReason::DiskFull), ..Summary::default() };
    let shown = joined(&summarized(full));
    assert!(shown.contains("stopped: disk full"), "{shown}");
}

#[test]
fn screen_shows_stats_as_the_fleet_does_when_summary_is_up() {
    let view = view(&fleet_of(14, NodeBoard::Carrier14));
    let stats = stopped_stats(true);
    assert_eq!(stats.totals, view.totals);
    let fleet = drawn(Screen::Fleet { selected: 0 }, &view);
    let frame = summarized(stopped(true));
    let aps = format!("~{}", approx(stats.totals.unique_wifi));
    let ble = format!("~{} BLE", approx(stats.totals.unique_bluetooth));
    assert_eq!(text_boxes(&frame, &aps)[0].5, Fonts::BIG);
    assert_eq!(text_boxes(&frame, &ble)[0].5, Fonts::TITLE);
    for shown in [aps.as_str(), ble.as_str(), "unique APs", "2.4G", "5G", "6G"] {
        assert_eq!(text_boxes(&frame, shown), text_boxes(&fleet, shown), "{shown}");
    }
    let totals = &stats.totals;
    let wifi = format!("wifi {} sightings", wording::thousands(totals.wifi_sightings));
    let ble = format!("ble {} sightings", wording::thousands(totals.bluetooth_sightings));
    let shown = colored(&frame);
    for expected in [
        "Capture stopped",
        "time 0:42:17",
        &wifi,
        &ble,
        "written 12,345",
        "dropped 0",
        "wartui-2026-12-05-09-20-00.db",
    ] {
        assert!(shown.contains(&(expected, palette::TEXT)), "{expected} in {shown:?}");
        assert_eq!(text_boxes(&frame, expected)[0].5, Fonts::SMALL, "{expected}");
    }
    assert!(shown.contains(&("B home  A upload", palette::HINT)), "{shown:?}");
}

#[test]
fn screen_shows_dropped_rows_as_warning_when_summary_has_some() {
    let frame = summarized(Summary { dropped: 12, ..stopped(true) });
    let shown = colored(&frame);
    assert!(shown.contains(&("dropped 12", palette::WARNING)), "{shown:?}");
}

#[test]
fn screen_shows_source_totals_when_summary_capture_had_sources() {
    for (state, recorded, line, color) in [
        (SourceState::Running, 1_204, "Pager Wi-Fi 1,204 sightings", palette::TEXT),
        (SourceState::Refused, 0, "Pager Wi-Fi 0 sightings, not allowed", palette::WARNING),
        (SourceState::RadioOff, 7, "Pager Wi-Fi 7 sightings, radio off", palette::WARNING),
        (SourceState::Absent, 0, "Pager Wi-Fi 0 sightings, no radio", palette::WARNING),
        (SourceState::SixGhzOff, 1_204, "Pager Wi-Fi 1,204 sightings, 6 GHz off", palette::WARNING),
    ] {
        let mut summary = stopped(false);
        let wifi = view(&with_sources()).sources[0];
        let stats = summary.stats.as_mut().expect("stats");
        stats.sources = vec![SourceRow { state, recorded, ..wifi }];
        let frame = summarized(summary);
        assert!(colored(&frame).contains(&(line, color)), "{line} in {:?}", texts(&frame));
    }
}

#[test]
fn screen_shows_every_warning_under_big_count_when_stop_leaves_the_most() {
    // Everything a stop leaves at once: what it could not give back, and the one port it held.
    let summary = Summary {
        reason: Some(StopReason::LowSpace { free: RESERVE - 1 }),
        dropped: 1_204,
        held: vec!["/dev/ttyACM0".to_owned()],
        left: Some(wording::PINEAPD_BANDS_LEFT.to_owned()),
        ..stopped(true)
    };
    let frame = summarized(summary.clone());
    let shown = texts(&frame);
    for line in warnings(&summary) {
        assert!(shown.contains(&line.as_str()), "{line} in {shown:?}");
    }
    let aps = format!("~{}", approx(stopped_stats(true).totals.unique_wifi));
    assert_eq!(text_boxes(&frame, &aps)[0].5, Fonts::BIG);
    // The figures give up their lines from the last: a loss is the last to go.
    assert!(shown.contains(&"dropped 1,204"), "{shown:?}");
    assert!(!shown.contains(&summary.file.as_str()), "{shown:?}");
}

#[test]
fn screen_moves_counts_into_title_when_summary_warnings_need_their_room() {
    let summary = long_summary();
    let frame = summarized(summary.clone());
    let shown = texts(&frame);
    for line in warnings(&summary) {
        assert!(shown.contains(&line.as_str()), "{line} in {shown:?}");
    }
    let title = text_boxes(&frame, "Capture stopped")[0];
    let most = approx(u64::MAX);
    for count in [format!("~{most} unique APs"), format!("~{most} BLE")] {
        let at = text_boxes(&frame, &count);
        assert_eq!((at.len(), at[0].1, at[0].5), (1, title.1, Fonts::SMALL), "{shown:?}");
    }
    assert!(!shown.contains(&"2.4G"), "the bands go with the big count: {shown:?}");
}

#[test]
fn screen_shows_file_and_rows_when_summary_has_no_stats() {
    let summary = Summary {
        stats: None,
        failed: true,
        held: vec!["/dev/ttyACM0".to_owned()],
        left: Some(wording::ADAPTER_LEFT.to_owned()),
        ..stopped(true)
    };
    let shown = joined(&summarized(summary.clone()));
    for expected in ["Capture stopped", &summary.file, "written 12,345", "dropped 0"] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    for line in warnings(&summary) {
        assert!(shown.contains(&line), "{line} in {shown}");
    }
    for unknown in ["~", "unique APs", "time ", "sightings", "2.4G"] {
        assert!(!shown.contains(unknown), "{unknown} in {shown}");
    }
}

#[test]
fn screen_keeps_summary_lines_apart_when_any_summary_is_up() {
    for summary in summaries() {
        for notice in [None, Some(wording::NOT_UPLOADED), Some(wording::UPLOAD_BUSY)] {
            let mut ui = UiState::at(Screen::Summary(summary.clone()));
            if let Some(notice) = notice {
                ui.say(notice.to_owned(), None);
            }
            let frame = screen::draw(&ui, None, &fonts());
            let shown = texts(&frame);
            assert!(shown.contains(&"B home  A upload"), "{shown:?}");
            assert!(notice.is_none_or(|notice| shown.contains(&notice)), "{shown:?}");
            let boxes: Vec<_> = frame
                .items
                .iter()
                .filter_map(|item| match item {
                    // The big digits fill part of their line, which is blank above and below.
                    Item::Text { x, y, w, h, size, .. } if *size == Fonts::BIG => {
                        Some((*x, *y + 16, *w, *h - 25))
                    }
                    Item::Text { x, y, w, h, .. } => Some((*x, *y, *w, *h)),
                    _ => None,
                })
                .collect();
            for (i, a) in boxes.iter().enumerate() {
                for b in &boxes[i + 1..] {
                    let apart = a.0 + a.2 <= b.0
                        || b.0 + b.2 <= a.0
                        || a.1 + a.3 <= b.1
                        || b.1 + b.3 <= a.1;
                    assert!(apart, "{a:?} over {b:?} in {shown:?}");
                }
            }
            for item in &frame.items {
                assert!(inside(item), "{item:?}");
            }
        }
    }
}

#[test]
fn screen_shows_notice_in_footer_in_place_of_fault_when_one_is_said() {
    let view = with_each_fault().remove(0);
    let mut ui = UiState::at(Screen::Fleet { selected: 0 });
    ui.say("power-cycling N3".to_owned(), Some(view.now_ms));
    let shown = texts(&screen::draw(&ui, Some(&view), &fonts()))
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert!(shown.contains(&"power-cycling N3".to_owned()), "{shown:?}");
    assert!(!shown.contains(&wording::fault(&view.faults[0])), "{shown:?}");
}

#[test]
fn screen_fits_notice_inside_screen_when_notice_is_longest() {
    let view = longest_view();
    for screen in screens(&view) {
        let mut ui = UiState::at(screen.clone());
        ui.say(common::LONG_REASON.repeat(3), Some(view.now_ms));
        for item in screen::draw(&ui, Some(&view), &fonts()).items {
            if let Item::Text { x, y, w, h, .. } = item {
                let inside = x >= 0 && y >= 0 && x + w <= WIDTH && y + h <= HEIGHT;
                assert!(inside, "{screen:?}: {x},{y} {w}x{h}");
            }
        }
    }
}

#[test]
fn screen_says_off_when_gps_screen_has_no_receiver() {
    for board in BOARDS {
        for n in SIZES {
            let shown = joined(&drawn(Screen::Gps, &view(&fleet_of(n, board))));
            assert!(shown.contains("gps off") && shown.contains("none in view"), "{shown}");
            assert!(shown.contains("port -"), "{shown}");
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
fn screen_shows_receiver_port_clear_of_hint_when_gps_screen_is_up() {
    for (snapshot, title, port) in [
        (with_sky(30), "gps ok, 8 sats on device", "port device"),
        (on_usb(with_sky(30)), "gps ok, 8 sats on /dev/ttyUSB0", "port /dev/ttyUSB0 @ 115200"),
    ] {
        let frame = drawn(Screen::Gps, &view(&snapshot));
        let shown = texts(&frame);
        assert!(shown.contains(&title) && shown.contains(&"3D fix (DGPS)"), "{shown:?}");
        let row = |wanted: &str| {
            frame.items.iter().find_map(|item| match item {
                Item::Text { text, x, y, w, h, size, .. } if text == wanted => {
                    Some((*x, *y, x + w, y + h, *size))
                }
                _ => None,
            })
        };
        let (_, top, right, bottom, size) = row(port).expect(port);
        let (_, _, _, above, _) = row("hdop 0.9").expect("the row above");
        let (_, hint, ..) = row("B back to the menu").expect("the hint");
        assert_eq!(size, Fonts::SMALL);
        assert!(above <= top && bottom <= hint && right <= WIDTH / 2, "{top} {bottom} {hint}");
    }
}

#[test]
fn screen_shows_receiver_rate_under_port_when_gps_screen_is_up() {
    let mut ui = UiState::at(Screen::Gps);
    // The longest the row says.
    ui.rate = Some(RateShown { measured: Some(5), asked: Some(5) });
    let frame = screen::draw(&ui, Some(&view(&on_usb(with_sky(30)))), &fonts());
    let row = |wanted: &str| {
        frame.items.iter().find_map(|item| match item {
            Item::Text { text, y, x, w, h, size, .. } if text == wanted => {
                Some((*y, x + w, y + h, *size))
            }
            _ => None,
        })
    };
    let (top, right, bottom, size) = row("rate 5 Hz, asked 5 Hz").expect("the rate row");
    let (_, _, above, _) = row("port /dev/ttyUSB0 @ 115200").expect("the port row");
    let (hint, ..) = row("B back to the menu").expect("the hint");
    assert_eq!(size, Fonts::SMALL);
    assert!(above <= top && bottom <= hint && right <= WIDTH / 2, "{top} {bottom} {hint}");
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
        let lead = wording::fault(&view.faults[0]);
        let frame = drawn(Screen::Fleet { selected: 0 }, &view);
        // The footer is the lowest body line, cut to fit beside its count.
        let footer = frame
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Text { y, text, size, .. } if *size == Fonts::BODY => {
                    Some((*y, text.as_str()))
                }
                _ => None,
            })
            .max_by_key(|(y, _)| *y)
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
    let low = "disk 1023 MB free: the capture stops at 256 MB";
    assert!(shown.contains(&low), "the first note, whole: {shown:?}");
    view.notes.remove(0);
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
    ui.home(Some(common::LONG_REASON.repeat(4)));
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

/// The places of the buttons `part` of a hint leads with, left to right on the Pager: B, A, then the
/// D-pad. `B or A back` leads with two, and text that is no hint's part with none.
fn button_places(part: &str) -> Vec<u8> {
    let mut words = part.split(' ');
    let mut places = Vec::new();
    while let Some(word) = words.next() {
        places.push(match word.trim_end_matches(':') {
            "B" => 0,
            "A" => 1,
            "up/down" | "left/right" | ">" => 2,
            _ => break,
        });
        if words.next() != Some("or") {
            break;
        }
    }
    places
}

/// Whether every part of `text` leads with a button.
fn is_hint(text: &str) -> bool {
    text.split("  ").all(|part| !button_places(part).is_empty())
}

/// Whether the hint `text` names its buttons in the Pager's order.
fn in_button_order(text: &str) -> bool {
    text.split("  ").flat_map(button_places).is_sorted()
}

/// The hint `frame` draws along the bottom edge and, `boxed`, those in a box above it.
fn hints(frame: &Frame, boxed: bool) -> Vec<&str> {
    let bottom = HEIGHT - fonts().line(Fonts::SMALL) - 1;
    frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text { y, text, color, size, .. }
                if *color == palette::HINT
                    && *size == Fonts::SMALL
                    && (*y == bottom || boxed && is_hint(text)) =>
            {
                Some(text.as_str())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn screen_names_b_then_a_then_d_pad_when_any_hint_is_drawn() {
    assert!(in_button_order("B or A back  up/down line") && !in_button_order("A or B back"));

    let running = SourceState::Running;
    let alone = common::without_device(running, Some(running));
    let views = [
        view(&fleet_of(1, NodeBoard::Carrier14)),
        common::no_device(&common::awaiting_fix(alone.clone())),
        common::no_device(&alone),
    ];
    let mut frames: Vec<(Frame, bool)> = Vec::new();
    for view in &views {
        // Only the fleet screen boxes a hint, the fix wait's. Elsewhere such text is a page's body.
        frames.extend(screens(view).into_iter().map(|screen| {
            let boxed = matches!(screen, Screen::Fleet { .. });
            (drawn(screen, view), boxed)
        }));
    }
    for cursor in [HomeItem::Link, HomeItem::Settings] {
        frames.push((home(HomeLink::Bluetooth, cursor, None), false));
    }
    let drawn: Vec<&str> = frames.iter().flat_map(|(frame, boxed)| hints(frame, *boxed)).collect();

    // The pages these are on need a keep's survey, which `keep.rs` draws.
    let kept = [
        wording::KEEP_HINT,
        wording::KEEP_OK_HINT,
        wording::KEEP_CANCEL_HINT,
        wording::KEEP_NOTHING_HINT,
        wording::AREAS_HINT,
        wording::AREAS_BACK_HINT,
        wording::AREA_REMOVE_HINT,
    ];
    for hint in drawn.iter().copied().chain(kept) {
        // An export under way has no button to name.
        assert!(is_hint(hint) || hint == "exporting, please wait" || hint.is_empty(), "{hint}");
        assert!(in_button_order(hint), "{hint}");
    }

    // A hint missing here is one the test does not see, so does not judge.
    for hint in [
        "B menu  A start without a fix",
        "B back to nodes  A power-cycle  up/down node",
        "B back to the menu  up/down scroll",
        "B home  A pick  up/down move",
        "B back  A pick",
        "B no  A yes",
        "B cancel  A stop",
        "B cancel  A upload",
        "B or A back",
        "B cancel  A apply  up/down row  left/right change",
        wording::HOME_HINT,
        wording::HOME_LINK_HINT,
        wording::HOME_START_HINT,
        wording::PAIR_ENDED_HINT,
        wording::PAIR_AGAIN_HINT,
        wording::LICENSES_ROW_HINT,
        wording::LICENSES_HINT,
        wording::SUMMARY_HINT,
        wording::DELETE_HINT,
        wording::DELETE_CHOICE_HINT,
        wording::SENDING_STOP_HINT,
        wording::STOP_HINT,
        wording::EXIT_HINT,
    ] {
        assert!(drawn.contains(&hint), "{hint} is not drawn");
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
fn screen_says_upload_is_stopping_when_stopping_upload_is_up() {
    let ui = UiState::at(Screen::StoppingUpload);
    let frame = screen::draw(&ui, None, &fonts());
    assert_eq!(texts(&frame), [wording::STOPPING_UPLOAD]);
}

#[test]
fn screen_says_capture_is_starting_when_no_view_yet() {
    let ui = UiState::at(Screen::Fleet { selected: 0 });
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains("starting"), "{shown}");
}

/// The captures list drawn with its cursor on `cursor`.
fn captures_at(list: Vec<CaptureRow>, cursor: usize) -> Frame {
    screen::draw(&UiState::at(Screen::Captures { list, cursor }), None, &fonts())
}

/// The label of the Captures row `row` above the first capture.
fn top_row(row: usize) -> &'static str {
    match row {
        CAPTURES_DELETE_DBS => wording::DELETE_DBS,
        CAPTURES_DELETE_EXPORTS => wording::DELETE_EXPORTS,
        CAPTURES_DELETE_BOTH => wording::DELETE_BOTH,
        _ => "Upload all new",
    }
}

#[test]
fn screen_keeps_cursor_row_on_screen_when_captures_list_is_long() {
    let list = capture_rows(20);
    for cursor in 0..list.len() + CAPTURES_FIRST {
        let frame = captures_at(list.clone(), cursor);
        let shown = texts(&frame);
        let place = format!("{} of {}", cursor + 1, list.len() + CAPTURES_FIRST);
        assert!(shown.contains(&place.as_str()), "{place} in {shown:?}");
        let row = match cursor.checked_sub(CAPTURES_FIRST) {
            Some(i) => wording::capture_line(&list[i]),
            None => top_row(cursor).to_owned(),
        };
        assert!(shown.contains(&row.as_str()), "{row} in {shown:?}");
        if let Some(i) = cursor.checked_sub(CAPTURES_FIRST) {
            let (detail, _) = wording::last_uploads(&list[i].uploads);
            assert!(shown.contains(&detail.as_str()), "{detail} in {shown:?}");
        }
    }
}

#[test]
fn screen_shows_delete_rows_and_counts_them_when_captures_are_listed() {
    let shown = texts(&captures_at(capture_rows(2), 0)).join("\n");
    for expected in ["Upload all new", "Delete DBs", "Delete exports", "Delete all DBs + exports"] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    assert!(shown.contains("1 of 6"), "{shown}");
}

#[test]
fn screen_shows_dates_sizes_and_last_uploads_when_captures_are_listed() {
    let shown = joined(&captures_at(capture_rows(5), 0));
    for expected in ["Captures", "Upload all new", "2026-12-01 14:30:07  12.3 MB", "WDGWars"] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    assert!(shown.contains("WDGWars never  WiGLE never"), "{shown}");
}

#[test]
fn screen_marks_unreadable_capture_as_warning_when_it_cannot_be_read() {
    let frame = captures_at(capture_rows(5), CAPTURES_FIRST + 4);
    let warned = frame.items.iter().any(|item| {
        matches!(item, Item::Text { text, color, .. }
            if text == "unreadable" && *color == screen::palette::WARNING)
    });
    assert!(warned, "{:?}", texts(&frame));
}

#[test]
fn screen_says_no_captures_when_loot_is_empty() {
    let frame = captures_at(Vec::new(), 0);
    let shown = joined(&frame);
    assert!(shown.contains("Upload all new") && shown.contains("no captures yet"), "{shown}");
    // Under the last delete row.
    let y_of = |needle: &str| {
        frame.items.iter().find_map(|item| match item {
            Item::Text { y, text, .. } if text == needle => Some(*y),
            _ => None,
        })
    };
    assert!(y_of(wording::NO_CAPTURES) > y_of(wording::DELETE_BOTH), "{shown}");
}

#[test]
fn screen_shows_actions_under_capture_date_when_capture_is_picked() {
    let frame = screen::draw(
        &UiState::at(Screen::CaptureActions { list: capture_rows(3), at: 0, cursor: 1 }),
        None,
        &fonts(),
    );
    let shown = joined(&frame);
    for expected in ["2026-12-01 14:30:07", "Upload", "Export", "Delete", ">"] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
}

/// An upload page at `stage` with one line, drawn.
fn upload_page(stage: PageStage) -> Frame {
    let page = Page {
        title: "Upload?".to_owned(),
        lines: vec![("WDGWars 12 rows".to_owned(), Tone::Ok)],
        stage,
    };
    let ui = UiState::at(Screen::Upload {
        page,
        scroll: 0,
        back: Back::Summary(Box::default()),
        stop: StopConfirm::Closed,
    });
    screen::draw(&ui, None, &fonts())
}

#[test]
fn screen_shows_upload_hint_when_confirm_is_up() {
    for (stage, hint) in [
        (PageStage::Working, "B cancel"),
        (PageStage::Confirm, "B cancel  A upload"),
        (PageStage::Sending { left: 0 }, "B back (upload continues in the background)"),
        (PageStage::Sending { left: 1 }, "B back (upload continues in the background)  A stop"),
        (PageStage::Ended, "B or A back"),
    ] {
        let frame = upload_page(stage);
        assert!(texts(&frame).contains(&hint), "{hint} in {:?}", texts(&frame));
        assert!(texts(&frame).contains(&"WDGWars 12 rows"), "{:?}", texts(&frame));
    }
}

#[test]
fn screen_asks_over_sending_page_when_stop_confirm_is_open() {
    let drawn = |stage, stop| {
        let lines = vec![("WDGWars 12 rows".to_owned(), Tone::Ok)];
        let page = Page { title: "Uploading".to_owned(), lines, stage };
        let up = Screen::Upload { page, scroll: 0, back: Back::Summary(Box::default()), stop };
        screen::draw(&UiState::at(up), None, &fonts())
    };
    for (left, unsent) in [(1, "1 capture won't be sent."), (3, "3 captures won't be sent.")] {
        let frame = drawn(PageStage::Sending { left }, StopConfirm::Open);
        let expected =
            ["Stop uploading?", "The capture being sent will finish.", unsent, "B back  A stop"];
        assert_eq!(texts(&frame), expected);
    }
    // The ended page that took its place is left with B alone.
    let frame = drawn(PageStage::Ended, StopConfirm::Overtaken);
    assert_eq!(texts(&frame), ["Uploading", "WDGWars 12 rows", "B back"]);
}

#[test]
fn screen_counts_captures_left_when_exit_confirm_is_up() {
    for (left, unsent) in [
        (0, None),
        (1, Some("1 more capture won't be sent.")),
        (3, Some("3 more captures won't be sent.")),
    ] {
        let frame = screen::draw(&UiState::at(Screen::ConfirmExit { left }), None, &fonts());
        let mut expected = vec!["Exit now?", "An upload is still sending.", "Exiting cuts it off."];
        expected.extend(unsent);
        expected.push("B back  A exit");
        assert_eq!(texts(&frame), expected);
    }
}

#[test]
fn screen_colors_lines_by_tone_when_page_is_drawn() {
    let frame = upload_page(PageStage::Ended);
    let ok = frame.items.iter().any(|item| {
        matches!(item, Item::Text { text, color, .. }
            if text == "WDGWars 12 rows" && *color == screen::palette::OK)
    });
    assert!(ok, "{:?}", texts(&frame));
}

#[test]
fn screen_wraps_long_page_line_when_it_is_wider_than_screen() {
    let long = "the site said something long enough that it cannot stay on one line of the Pager";
    let page = Page {
        title: "Upload".to_owned(),
        lines: vec![(long.to_owned(), Tone::Fault)],
        stage: PageStage::Ended,
    };
    let ui = UiState::at(Screen::Upload {
        page,
        scroll: 0,
        back: Back::Summary(Box::default()),
        stop: StopConfirm::Closed,
    });
    let shown = texts(&screen::draw(&ui, None, &fonts())).join(" ");
    for word in long.split(' ') {
        assert!(shown.split(' ').any(|w| w == word), "{word} in {shown}");
    }
    assert!(!shown.contains("..."), "{shown}");
}

#[test]
fn screen_shows_lines_from_scroll_when_page_is_scrolled() {
    let lines = ["first", "second", "third"].map(|text| (text.to_owned(), Tone::Text)).to_vec();
    let page = Page { title: "Upload".to_owned(), lines, stage: PageStage::Ended };
    let ui = UiState::at(Screen::Upload {
        page,
        scroll: 1,
        back: Back::Summary(Box::default()),
        stop: StopConfirm::Closed,
    });
    let frame = screen::draw(&ui, None, &fonts());
    assert!(!texts(&frame).contains(&"first"), "{:?}", texts(&frame));
    assert!(texts(&frame).contains(&"second"), "{:?}", texts(&frame));
}

#[test]
fn screen_shows_export_result_when_exported_is_up() {
    let page = Page {
        title: "Exported".to_owned(),
        lines: vec![("40 sightings  12 deduped".to_owned(), Tone::Ok)],
        stage: PageStage::Ended,
    };
    let ui = UiState::at(Screen::Exported { page, scroll: 0, list: capture_rows(1), at: 0 });
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    assert!(shown.contains("Exported") && shown.contains("40 sightings  12 deduped"), "{shown}");
}

#[test]
fn screen_shows_settings_item_when_home_is_up_over_either_link() {
    for link in HomeLink::ALL {
        let frame = home(link, HomeItem::Settings, None);
        let lines = texts(&frame);
        let at = lines.iter().position(|&text| text == "Settings").expect("Settings on Home");
        // The cursor's mark, then the item, then Exit below it.
        assert_eq!(lines.get(at - 1), Some(&">"), "{link:?}: {lines:?}");
        assert_eq!(lines.get(at + 1), Some(&"Exit"), "{link:?}: {lines:?}");
    }
}

#[test]
fn screen_shows_only_own_rows_and_note_when_settings_open_from_home() {
    let ui = UiState::at(own_settings(PagerWifiMode::Off, 0));
    // No view: no capture runs.
    let frame = screen::draw(&ui, None, &fonts());
    let shown = joined(&frame);
    for expected in [
        wording::SCREEN_ROW,
        "< awake, dimmed >",
        wording::TERRITORIES_ROW,
        "  on",
        wording::STREETS_ROW,
        wording::MAP_REFRESH_ROW,
        "  4 a second",
        wording::KEEP_RADIUS_ROW,
        "  80 km (50 mi)",
        wording::SAVED_STREETS_ROW,
        "  100 MB",
        wording::WIFI_ROW,
        "  off",
        "1 of 9",
        wording::DEVICE_SETTINGS_ELSEWHERE,
        "B cancel  A apply  up/down row  left/right change",
    ] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    for &row in &ROWS[OWN_ROWS..] {
        assert!(!shown.contains(label(row)), "{} in {shown}", label(row));
    }
    let note = frame.items.iter().find_map(|item| match item {
        Item::Text { text, color, .. } if text == wording::DEVICE_SETTINGS_ELSEWHERE => {
            Some(*color)
        }
        _ => None,
    });
    assert_eq!(note, Some(screen::palette::HINT));
    // The last own row is one past the seven that fit, so the first scrolls off.
    assert!(!shown.contains(wording::BLUETOOTH_ROW), "{shown}");
    let last = UiState::at(own_settings(PagerWifiMode::PreferSixGhz, OWN_ROWS - 1));
    let last = texts(&screen::draw(&last, None, &fonts())).join("\n");
    let rows = "Pager Wi-Fi\n  prefer 6 GHz\n>\nPager Bluetooth\n< off >";
    assert!(last.contains(rows) && last.contains("8 of 9"), "{last}");
}

#[test]
fn screen_shows_licenses_row_whole_with_its_hint_when_cursor_is_on_it() {
    let ui = UiState::at(own_settings(PagerWifiMode::Off, OWN_ROWS));
    let frame = screen::draw(&ui, None, &fonts());
    let shown = joined(&frame);
    assert!(shown.contains(&format!(">\n{}", wording::LICENSES_ROW)), "{shown}");
    assert!(shown.contains("9 of 9") && shown.contains(wording::LICENSES_ROW_HINT), "{shown}");
    // The rows scroll by two, and the note sits between the last row and the hint. Seven rows
    // shown leave the note's box reaching a few pixels into the hint's leading, clear of its
    // glyphs.
    assert!(!shown.contains(wording::TERRITORIES_ROW), "{shown}");
    assert!(shown.contains(&format!("\n{}\n", wording::STREETS_ROW)), "{shown}");
    let note = text_boxes(&frame, wording::DEVICE_SETTINGS_ELSEWHERE);
    let hint = text_boxes(&frame, wording::LICENSES_ROW_HINT);
    let ([(_, note_y, _, note_h, ..)], [(_, hint_y, ..)]) = (&note[..], &hint[..]) else {
        panic!("{note:?} {hint:?}");
    };
    assert!(note_y + note_h / 2 < *hint_y, "{note:?} {hint:?}");
    let row = text_boxes(&frame, wording::LICENSES_ROW);
    let row_y = row.first().map(|&(_, y, _, h, ..)| y + h).expect("the row");
    assert!(row_y <= *note_y, "{row:?} {note:?}");
    // On another row, the hint is the rows' own.
    let ui = UiState::at(own_settings(PagerWifiMode::Off, 0));
    let shown = joined(&screen::draw(&ui, None, &fonts()));
    assert!(!shown.contains(wording::LICENSES_ROW_HINT), "{shown}");
}

#[test]
fn screen_shows_no_licenses_row_when_settings_have_a_device() {
    let view = view(&fleet_of(14, NodeBoard::Carrier14));
    for cursor in [0, ROWS.len() - 1] {
        let shown = joined(&drawn(settings(&view, cursor), &view));
        assert!(!shown.contains(wording::LICENSES_ROW), "{shown}");
    }
}

#[test]
fn licenses_page_wraps_every_line_within_screen_width_when_given_the_payload_file() {
    let fonts = fonts();
    let text = kept_licenses();
    let page = screen::licenses_page(&fonts, &text);
    assert_eq!(page.title, wording::LICENSES_TITLE);
    assert!(page.lines.len() > text.lines().count(), "the long lines wrap");
    for (line, tone) in &page.lines {
        assert_eq!(*tone, Tone::Text);
        assert!(fonts.width(line, Fonts::SMALL) <= WIDTH - 12, "{line:?}");
        assert!(line.chars().all(|c| matches!(c, ' '..='~' | '°')), "{line:?}");
    }
    let blanks = |lines: &mut dyn Iterator<Item = &str>| lines.filter(|l| l.is_empty()).count();
    let kept = blanks(&mut page.lines.iter().map(|(line, _)| line.as_str()));
    assert_eq!(kept, blanks(&mut text.lines().map(str::trim_end)), "each blank line kept");
    assert!(
        page.lines
            .iter()
            .any(|(line, _)| line
                == "(c) OpenFreeMap (c) OpenMapTiles (c) OpenStreetMap contributors"),
        "{:?}",
        page.lines
    );
}

#[test]
fn licenses_page_fits_rule_lines_when_wider_than_the_page() {
    let fonts = fonts();
    let (equals, dashes) = ("=".repeat(72), "-".repeat(72));
    let text = format!("{equals}\n{dashes}  \n===\n=-=\n");
    let page = screen::licenses_page(&fonts, &text);
    let lines: Vec<&str> = page.lines.iter().map(|(line, _)| line.as_str()).collect();
    let [equals_fit, dashes_fit, short, mixed] = lines[..] else { panic!("{lines:?}") };
    for (rule, mark) in [(equals_fit, '='), (dashes_fit, '-')] {
        // As many as fit, with no ellipsis: one more would not.
        assert!(rule.chars().all(|c| c == mark) && rule.len() < 72, "{rule:?}");
        assert!(fonts.width(rule, Fonts::SMALL) <= WIDTH - 12, "{rule:?}");
        let longer = format!("{rule}{mark}");
        assert!(fonts.width(&longer, Fonts::SMALL) > WIDTH - 12, "{rule:?}");
    }
    assert_eq!(short, "===", "a rule that fits stays whole");
    assert_eq!(mixed, "=-=", "a line of two marks is text");
    // The payload's own rules fit the same way.
    let page = screen::licenses_page(&fonts, &kept_licenses());
    assert!(page.lines.iter().any(|(line, _)| line == equals_fit), "{:?}", page.lines);
    assert!(page.lines.iter().all(|(line, _)| !line.ends_with("...")), "{:?}", page.lines);
}

#[test]
fn licenses_page_keeps_blank_lines_when_text_has_them() {
    let page = screen::licenses_page(&fonts(), "one\n\ntwo\n   \n\nthree\n");
    let lines: Vec<(&str, Tone)> = page.lines.iter().map(|(l, t)| (l.as_str(), *t)).collect();
    let text = Tone::Text;
    assert_eq!(
        lines,
        [("one", text), ("", text), ("two", text), ("", text), ("", text), ("three", text)]
    );
    // A blank line takes a line on screen.
    let back = Box::new(own_settings(PagerWifiMode::Off, OWN_ROWS));
    let frame =
        screen::draw(&UiState::at(Screen::Licenses { page, scroll: 0, back }), None, &fonts());
    let y = |shown: &str| text_boxes(&frame, shown)[0].1;
    assert_eq!(y("two") - y("one"), 2 * (y("three") - y("two")) / 3);
}

#[test]
fn licenses_unread_page_shows_one_fault_line_when_the_file_cannot_be_read() {
    let page = screen::licenses_unread_page();
    assert_eq!(page.title, wording::LICENSES_TITLE);
    assert_eq!(
        page.lines,
        [(
            "The licenses file is missing from the payload. Install the payload again.".to_owned(),
            Tone::Fault
        )]
    );
    let back = Box::new(own_settings(PagerWifiMode::Off, OWN_ROWS));
    let frame =
        screen::draw(&UiState::at(Screen::Licenses { page, scroll: 0, back }), None, &fonts());
    let said = in_color(&frame, palette::FAULT).join(" ");
    assert_eq!(said, wording::LICENSES_UNREAD);
}

#[test]
fn screen_draws_page_rows_lines_when_licenses_are_up() {
    // Left and right move by `PAGE_ROWS`: exactly a screenful of one-line lines.
    let lines = (0..PAGE_ROWS * 3).map(|i| (format!("line {i}"), Tone::Text)).collect();
    let page = Page { title: wording::LICENSES_TITLE.to_owned(), lines, stage: PageStage::Ended };
    let back = Box::new(own_settings(PagerWifiMode::Off, OWN_ROWS));
    for scroll in [0, PAGE_ROWS] {
        let ui = UiState::at(Screen::Licenses { page: page.clone(), scroll, back: back.clone() });
        let frame = screen::draw(&ui, None, &fonts());
        let shown: Vec<&str> =
            texts(&frame).into_iter().filter(|text| text.starts_with("line ")).collect();
        let expected: Vec<String> =
            (scroll..scroll + PAGE_ROWS).map(|i| format!("line {i}")).collect();
        assert_eq!(shown, expected);
        let place = format!("{} of {}", scroll + 1, PAGE_ROWS * 3);
        assert!(texts(&frame).contains(&place.as_str()), "{:?}", texts(&frame));
        assert!(texts(&frame).contains(&wording::LICENSES_HINT), "{:?}", texts(&frame));
    }
}

#[test]
fn licenses_file_holds_font_license_and_map_credit_when_packaged() {
    // The payload's file starts with this one: neither text may drift from its source.
    let kept = kept_licenses();
    let ofl = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts/OFL.txt"))
        .expect("the font's license");
    assert!(kept.contains(&ofl), "fonts/OFL.txt, whole");
    assert!(kept.contains("© OpenFreeMap © OpenMapTiles © OpenStreetMap contributors"));
    assert!(kept.contains("https://opendatacommons.org/licenses/odbl/"));
}

#[test]
fn screen_shows_saved_streets_row_under_keep_radius_row_when_it_holds_each_value() {
    let values = ["50 MB", "100 MB", "200 MB"];
    for (size, value) in PagerSavedStreets::ALL.into_iter().zip(values) {
        let ui = UiState::at(own_settings_sized(size, PagerWifiMode::Off, 5));
        let shown = texts(&screen::draw(&ui, None, &fonts())).join("\n");
        let expected = format!("offline radius\n  80 km (50 mi)\n>\nsaved streets\n< {value} >");
        assert!(shown.contains(&expected) && shown.contains("6 of 9"), "{shown}");
        // The rows down to `Pager Wi-Fi` fit without scrolling, with the note under them.
        assert!(shown.contains(wording::DEVICE_SETTINGS_ELSEWHERE), "{shown}");
        assert!(shown.contains(wording::SCREEN_ROW), "{shown}");
    }
}

#[test]
fn screen_shows_map_refresh_row_under_streets_row_when_it_holds_each_value() {
    let view = view(&fleet_of(7, NodeBoard::Carrier14));
    let values = ["1 a second", "2 a second", "4 a second"];
    for (rate, value) in PagerMapRefresh::ALL.into_iter().zip(values) {
        // On a capture's Settings and on Home's.
        for mut screen in [settings(&view, 3), own_settings(PagerWifiMode::Off, 3)] {
            if let Screen::Settings { map_refresh, .. } = &mut screen {
                *map_refresh = rate;
            }
            let shown = texts(&drawn(screen, &view)).join("\n");
            // Whole, so neither the label nor the value is cut.
            let expected = format!("streets\n  on\n>\nmap refresh\n< {value} >\noffline radius");
            assert!(shown.contains(&expected), "{shown}");
        }
    }
}

#[test]
fn screen_shows_captures_item_when_home_is_up() {
    let shown = joined(&screen::draw(&UiState::new(), None, &fonts()));
    assert!(shown.contains("Captures"), "{shown}");
}

#[test]
fn screen_keeps_captures_hint_when_notice_is_shown() {
    for (cursor, notice) in [(20, wording::NOT_UPLOADED), (0, wording::UPLOAD_BUSY)] {
        let mut ui = UiState::at(Screen::Captures { list: capture_rows(20), cursor });
        ui.say(notice.to_owned(), None);
        let frame = screen::draw(&ui, None, &fonts());
        let shown = texts(&frame);
        // Each a line of its own, whole.
        assert!(
            shown.contains(&notice) && shown.contains(&"B home  A pick  up/down move"),
            "{shown:?}"
        );
    }
}

#[test]
fn screen_indents_upload_count_under_its_site_when_confirm_is_up() {
    let page = Page {
        title: "Upload?".to_owned(),
        lines: vec![
            ("WDGWars  40 sightings  12 deduped".to_owned(), Tone::Text),
            (wording::uploads(3).expect("split"), Tone::Hint),
        ],
        stage: PageStage::Confirm,
    };
    let ui = UiState::at(Screen::Upload {
        page,
        scroll: 0,
        back: Back::Summary(Box::default()),
        stop: StopConfirm::Closed,
    });
    let frame = screen::draw(&ui, None, &fonts());
    let x_of = |needle: &str| {
        frame.items.iter().find_map(|item| match item {
            Item::Text { x, text, .. } if text.starts_with(needle) => Some(*x),
            _ => None,
        })
    };
    let (site, count) = (x_of("WDGWars").unwrap(), x_of("in 3 uploads").unwrap());
    assert!(count > site, "{count} not right of {site}");
}

#[test]
fn screen_shows_place_only_when_page_lines_overflow() {
    let fits = texts(&upload_page(PageStage::Confirm)).join(" ");
    assert!(!fits.contains(" of "), "{fits}");
    let lines = (0..30).map(|i| (format!("line {i}"), Tone::Text)).collect();
    let page = Page { title: "Upload".to_owned(), lines, stage: PageStage::Ended };
    let ui = UiState::at(Screen::Upload {
        page,
        scroll: 0,
        back: Back::Summary(Box::default()),
        stop: StopConfirm::Closed,
    });
    let over = texts(&screen::draw(&ui, None, &fonts())).join(" ");
    assert!(over.contains("1 of 30"), "{over}");
}

/// `capture_rows(n)`, each exported in two files.
fn exported_rows(n: usize) -> Vec<CaptureRow> {
    let mut list = capture_rows(n);
    for row in &mut list {
        row.exports = ["-1.csv.gz", "-2.csv.gz"]
            .map(|tail| {
                let stem = row.path.with_extension("");
                std::path::PathBuf::from(format!("{}{tail}", stem.display()))
            })
            .to_vec();
    }
    list
}

/// A delete's confirm for `what` over `list`, the cursor on `cursor`, drawn.
fn confirm_delete(list: Vec<CaptureRow>, what: Deleting, cursor: usize) -> Frame {
    screen::draw(&UiState::at(Screen::ConfirmDelete { list, what, cursor }), None, &fonts())
}

#[test]
fn screen_asks_plainly_when_capture_has_no_export() {
    // A wrapped body reads back joined by spaces.
    let shown = texts(&confirm_delete(capture_rows(3), Deleting::One(0), 0)).join(" ");
    for expected in [
        "Delete this capture?",
        "2026-12-01 14:30:07, 12.3 MB. This cannot be undone.",
        "B cancel  A delete",
    ] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    assert!(!shown.contains("Delete DB only") && !shown.contains('>'), "{shown}");
}

#[test]
fn screen_asks_which_delete_with_cursor_when_capture_has_an_export() {
    for cursor in [0, 1] {
        let frame = confirm_delete(exported_rows(3), Deleting::One(0), cursor);
        let shown = texts(&frame).join(" ");
        for expected in [
            "Delete this capture?",
            "2026-12-01 14:30:07, 12.3 MB. It has an export (2 files).",
            "B cancel  A delete  up/down move",
        ] {
            assert!(shown.contains(expected), "{expected} in {shown}");
        }
        // `>` sits on the cursor's item, level with it.
        let y_of = |needle: &str| {
            frame.items.iter().find_map(|item| match item {
                Item::Text { y, text, .. } if text == needle => Some(*y),
                _ => None,
            })
        };
        let items = wording::DELETE_ONE_ITEMS;
        assert!(y_of(items[0]).is_some() && y_of(items[1]).is_some(), "{shown}");
        assert_eq!(y_of(">"), y_of(items[cursor]), "{shown}");
    }
}

#[test]
fn screen_counts_captures_when_list_delete_confirm_is_up() {
    let shown = joined(&confirm_delete(capture_rows(7), Deleting::Dbs, 0));
    for expected in
        ["Delete 7 DBs?", "Their exports stay. This cannot be undone.", "B cancel  A delete"]
    {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    let shown = joined(&confirm_delete(capture_rows(1), Deleting::Dbs, 0));
    assert!(shown.contains("Delete 1 DB?"), "{shown}");
}

#[test]
fn screen_draws_whole_warning_in_warning_color_when_every_export_is_deleted() {
    let fonts = fonts();
    for (what, title) in [
        (Deleting::Exports, "Delete ALL exports?"),
        (Deleting::DbsAndExports, "Delete all 7 DBs and ALL exports?"),
    ] {
        let mut ui = UiState::at(Screen::ConfirmDelete { list: capture_rows(7), what, cursor: 0 });
        // A notice takes the line above the hint, and the warning still shows whole.
        ui.say(wording::NOT_DELETED.to_owned(), None);
        let frame = screen::draw(&ui, None, &fonts);
        let warned: Vec<&str> = frame
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Text { text, color, .. } if *color == screen::palette::WARNING => {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(warned.join(" "), wording::ALL_EXPORTS_WARNING, "{what:?}");
        assert!(warned.last().is_some_and(|line| line.ends_with("undone.")), "{warned:?}");
        let shown = texts(&frame);
        assert!(shown.contains(&title) && shown.contains(&"B cancel  A delete"), "{shown:?}");
        assert!(shown.contains(&wording::NOT_DELETED), "{shown:?}");
    }
}

#[test]
fn screen_shows_notice_above_hint_when_actions_are_up() {
    for (cursor, notice) in [(2, wording::NOT_DELETED), (0, wording::UPLOAD_BUSY)] {
        let mut ui = UiState::at(Screen::CaptureActions { list: capture_rows(3), at: 0, cursor });
        ui.say(notice.to_owned(), None);
        let frame = screen::draw(&ui, None, &fonts());
        let shown = texts(&frame);
        // Each a line of its own, whole.
        assert!(shown.contains(&notice) && shown.contains(&"B back  A pick"), "{shown:?}");
    }
}

/// The live map on the drive's end at `zoom`, its camera moved by `pans`.
fn live_map(zoom: u8, pans: &[Pan]) -> MapScreen {
    let mut map = MapScreen::live(Some(World::of(common::DRIVE_END)));
    map.camera.zoom = zoom;
    for &pan in pans {
        map.camera.pan(pan);
    }
    map
}

/// Whether `item` lies wholly inside the screen.
fn inside(item: &Item) -> bool {
    match item {
        Item::Text { x, y, w, h, .. } | Item::Fill { x, y, w, h, .. } => {
            *x >= 0 && *y >= 0 && *w > 0 && *h > 0 && x + w <= WIDTH && y + h <= HEIGHT
        }
        Item::Line { x0, y0, x1, y1, .. } => {
            [*x0, *x1].iter().all(|x| (0..WIDTH).contains(x))
                && [*y0, *y1].iter().all(|y| (0..HEIGHT).contains(y))
        }
    }
}

#[test]
fn screen_keeps_every_map_item_inside_screen_when_trail_runs_off_it() {
    let trail = Projected::of(&common::drive(300), None);
    let pans: [&[Pan]; 4] =
        [&[], &[Pan::Left, Pan::Left], &[Pan::Up, Pan::Right, Pan::Right], &[Pan::Down; 4]];
    for zoom in ZOOMS {
        for pans in pans {
            let frame = screen::draw_map(
                &live_map(zoom, pans),
                None,
                &trail,
                &Overlay::new(),
                &Streets::new(false),
                &fonts(),
            );
            for item in &frame.items {
                assert!(inside(item), "{zoom} {pans:?}: {item:?}");
            }
        }
    }
}

#[test]
fn screen_draws_trail_then_position_and_scale_bar_when_live_map_is_up() {
    let trail = Projected::of(&common::drive(60), None);
    let frame = screen::draw_map(
        &live_map(14, &[]),
        None,
        &trail,
        &Overlay::new(),
        &Streets::new(false),
        &fonts(),
    );
    let last_line = frame.items.iter().rposition(|item| matches!(item, Item::Line { .. }));
    let first_dot = frame
        .items
        .iter()
        .position(|item| matches!(item, Item::Fill { color, .. } if *color == palette::HERE));
    let (last_line, first_dot) = (last_line.expect("the trail"), first_dot.expect("the position"));
    assert!(first_dot > last_line, "the position is drawn after the trail");
    // The dot sits on the screen's center, where the camera follows the position.
    let dot = frame
        .items
        .iter()
        .filter(|item| matches!(item, Item::Fill { color, .. } if *color == palette::HERE));
    for item in dot {
        let Item::Fill { x, y, w, .. } = item else { continue };
        assert!((WIDTH / 2 - 4..=WIDTH / 2 + 4).contains(x), "{item:?}");
        assert!(x + w <= WIDTH / 2 + 4 && (HEIGHT / 2 - 3..=HEIGHT / 2 + 3).contains(y));
    }
    let texts = texts(&frame);
    assert!(texts.iter().any(|text| text.ends_with(" m") || text.ends_with(" km")), "{texts:?}");
    // Following, the top line says nothing.
    assert_eq!(texts.len(), 1, "{texts:?}");
}

#[test]
fn screen_colors_trail_by_heat_when_map_is_drawn() {
    let trail = Projected::of(&common::drive(60), None);
    let frame = screen::draw_map(
        &live_map(11, &[]),
        None,
        &trail,
        &Overlay::new(),
        &Streets::new(false),
        &fonts(),
    );
    let colors: Vec<Color> = frame
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Line { color, .. } => Some(*color),
            _ => None,
        })
        .collect();
    for heat in palette::HEAT {
        assert!(colors.contains(&heat), "{heat:?}");
    }
    // Every line is the trail's, in a heat's color or its black casing.
    assert!(colors.iter().all(|color| palette::HEAT.contains(color) || *color == Color::BLACK));
}

#[test]
fn screen_cases_trail_in_black_under_its_colors_when_map_is_drawn() {
    let trail = Projected::of(&common::drive(60), None);
    let mut map = MapScreen::saved(capture_rows(2), 0);
    map.camera = Camera::fit(trail.extent().expect("a trail"));
    let frame =
        screen::draw_map(&map, None, &trail, &Overlay::new(), &Streets::new(false), &fonts());
    let line = |black: bool| {
        move |item: &Item| {
            matches!(item, Item::Line { color, .. }
                if (*color == Color::BLACK) == black && (black || palette::HEAT.contains(color)))
        }
    };
    let casing: Vec<usize> =
        frame.items.iter().enumerate().filter(|(_, i)| line(true)(i)).map(|(n, _)| n).collect();
    let color: Vec<usize> =
        frame.items.iter().enumerate().filter(|(_, i)| line(false)(i)).map(|(n, _)| n).collect();
    // A casing line each side of each step's two colored lines, the whole casing first.
    assert!(!color.is_empty());
    assert_eq!(casing.len(), color.len());
    assert!(casing.last() < color.first());
    for item in &frame.items {
        assert!(inside(item), "{item:?}");
    }
    // Each colored pair lies between its casing, a pixel either side across its run.
    let level = |item: &Item| match *item {
        Item::Line { x0, y0, x1, y1, .. } => (x0, y0, x1, y1),
        _ => unreachable!(),
    };
    let (c0, c1) = (level(&frame.items[color[0]]), level(&frame.items[color[1]]));
    let (k0, k1) = (level(&frame.items[casing[0]]), level(&frame.items[casing[1]]));
    let across = (c1.0 - c0.0, c1.1 - c0.1);
    assert!(matches!(across, (0, 1) | (1, 0)), "{across:?}");
    assert_eq!((k0.0, k0.1), (c0.0 - across.0, c0.1 - across.1));
    assert_eq!((k1.0, k1.1), (c0.0 + 2 * across.0, c0.1 + 2 * across.1));
}

/// The rows of black fills drawn just before the first fill in `color`, and that fill's index.
fn ring_under(frame: &Frame, color: Color) -> (Vec<(i32, i32, i32)>, usize) {
    let first = frame
        .items
        .iter()
        .position(|item| matches!(item, Item::Fill { color: c, .. } if *c == color))
        .expect("the dot");
    let ring = frame.items[..first]
        .iter()
        .rev()
        .map_while(|item| match *item {
            Item::Fill { x, y, w, h: 1, color } if color == Color::BLACK => Some((x, y, w)),
            _ => None,
        })
        .collect();
    (ring, first)
}

#[test]
fn screen_draws_black_ring_under_each_dot_when_map_is_drawn() {
    let trail = Projected::of(&common::drive(60), None);
    let mut saved = MapScreen::saved(capture_rows(2), 0);
    saved.camera = Camera::fit(trail.extent().expect("a trail"));
    for (map, color) in [(live_map(14, &[]), palette::HERE), (saved, palette::END)] {
        let frame =
            screen::draw_map(&map, None, &trail, &Overlay::new(), &Streets::new(false), &fonts());
        let (ring, first) = ring_under(&frame, color);
        // A disk of radius 4 under the radius-3 dot: 9 rows, 9 px at its widest.
        assert_eq!(ring.len(), 9, "{ring:?}");
        assert_eq!(ring.iter().map(|&(_, _, w)| w).max(), Some(9));
        let dot: Vec<(i32, i32, i32)> = frame.items[first..]
            .iter()
            .filter_map(|item| match *item {
                Item::Fill { x, y, w, color: c, .. } if c == color => Some((x, y, w)),
                _ => None,
            })
            .collect();
        assert_eq!(dot.len(), 7, "{dot:?}");
        // Each of the dot's rows lies inside the ring's, a pixel short of it either side.
        for &(x, y, w) in &dot {
            let &(rx, _, rw) = ring.iter().find(|&&(_, ry, _)| ry == y).expect("a ring row");
            assert!(rx < x && x + w < rx + rw, "{x},{y}");
        }
    }
}

#[test]
fn screen_lights_one_zoom_tick_per_step_when_map_is_drawn() {
    let trail = Projected::default();
    for zoom in ZOOMS {
        let frame = screen::draw_map(
            &live_map(zoom, &[]),
            None,
            &trail,
            &Overlay::new(),
            &Streets::new(false),
            &fonts(),
        );
        // The ticks are the fills of the lit and dim colors at the bottom right, left to right.
        let ticks: Vec<(i32, Color)> = frame
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Fill { x, color, .. }
                    if *x > WIDTH - 60 && (*color == palette::TEXT || *color == palette::DIM) =>
                {
                    Some((*x, *color))
                }
                _ => None,
            })
            .collect();
        assert_eq!(ticks.len(), ZOOMS.len(), "{zoom}: {ticks:?}");
        let lit = ticks.iter().position(|&(_, color)| color == palette::TEXT);
        assert_eq!(lit, Some(usize::from(zoom - ZOOMS.start())), "{zoom}");
    }
}

#[test]
fn screen_says_what_a_does_when_map_is_drawn_in_each_state() {
    let trail = Projected::default();
    let here = World::of(common::DRIVE_END);
    let mut moved = MapScreen::live(Some(here));
    moved.camera.pan(Pan::Left);
    let mut unfitted = MapScreen::saved(capture_rows(2), 0);
    unfitted.camera.following = false;
    let cases = [
        (MapScreen::live(None), Some(wording::MAP_NO_POSITION)),
        (MapScreen::live(Some(here)), None),
        (moved, Some(wording::MAP_RECENTER)),
        (MapScreen::saved(capture_rows(2), 0), None),
        (unfitted, Some(wording::MAP_WHOLE_TRAIL)),
    ];
    for (map, line) in cases {
        let frame =
            screen::draw_map(&map, None, &trail, &Overlay::new(), &Streets::new(false), &fonts());
        let texts = texts(&frame);
        assert_eq!(texts.get(1).copied(), line, "{texts:?}");
        // With nothing to say, no plate covers the map's corner either.
        let plate = frame.items.iter().any(
            |item| matches!(item, Item::Fill { x: 0, y: 0, color, .. } if *color == Color::BLACK),
        );
        assert_eq!(plate, line.is_some(), "{texts:?}");
    }
}

#[test]
fn screen_draws_position_alone_when_home_map_is_up() {
    // The trail the loop keeps is the last map's: Home's draws none of it.
    let trail = Projected::of(&common::drive(40), None);
    let mut map = MapScreen::home();
    let frame =
        screen::draw_map(&map, None, &trail, &Overlay::new(), &Streets::new(false), &fonts());
    let line = texts(&frame)[1];
    assert_eq!(line, "plug a gps receiver into the USB-A port");
    assert!(fonts().width(line, Fonts::SMALL) + 6 <= WIDTH, "one line");
    let heat = |frame: &screen::Frame| {
        frame.items.iter().any(|item| match item {
            Item::Line { color, .. } | Item::Fill { color, .. } => palette::HEAT.contains(color),
            Item::Text { .. } => false,
        })
    };
    assert!(!heat(&frame));
    let here = World::of(common::DRIVE_END);
    map.here = Some(here);
    map.camera.center = here;
    let frame =
        screen::draw_map(&map, None, &trail, &Overlay::new(), &Streets::new(false), &fonts());
    assert!(!heat(&frame));
    let marks: Vec<&Item> = frame
        .items
        .iter()
        .filter(|item| matches!(item, Item::Fill { color, .. } if *color == palette::HERE))
        .collect();
    assert!(!marks.is_empty());
    assert!(
        marks
            .iter()
            .all(|item| matches!(item, Item::Fill { y, .. } if (y - HEIGHT / 2).abs() <= 4))
    );
    assert!(
        !frame
            .items
            .iter()
            .any(|item| matches!(item, Item::Fill { color, .. } if *color == palette::END))
    );
    assert_eq!(texts(&frame).len(), 1, "following, the top line says nothing");
}

#[test]
fn screen_skips_steps_under_a_pixel_but_draws_the_trail_when_zoomed_out() {
    // 600 steps of about 70 m: a third of a pixel each at the farthest zoom.
    let drive = common::drive(300);
    let steps = 2 * drive.len();
    let trail = Projected::of(&drive, None);
    let lines = |zoom| {
        let frame = screen::draw_map(
            &live_map(zoom, &[]),
            None,
            &trail,
            &Overlay::new(),
            &Streets::new(false),
            &fonts(),
        );
        frame.items.iter().filter(|item| matches!(item, Item::Line { .. })).count()
    };
    let farthest = lines(*ZOOMS.start());
    // Steps under a pixel add up across segments, so the line still shows, in fewer pieces.
    assert!(farthest > 50 && farthest < steps, "{farthest} of {steps}");
    assert!(lines(*ZOOMS.end()) <= 2 * steps);
}

#[test]
fn screen_draws_saved_map_fitted_without_position_when_capture_map_is_up() {
    let drive = common::drive(40);
    let trail = Projected::of(&drive, None);
    let mut map = MapScreen::saved(capture_rows(2), 0);
    map.camera = Camera::fit(trail.extent().expect("a drive"));
    let frame =
        screen::draw_map(&map, None, &trail, &Overlay::new(), &Streets::new(false), &fonts());
    assert!(frame.items.iter().any(|item| matches!(item, Item::Line { .. })));
    let dot = frame
        .items
        .iter()
        .any(|item| matches!(item, Item::Fill { color, .. } if *color == palette::HERE));
    assert!(!dot);
}

#[test]
fn screen_draws_trail_near_center_when_its_points_all_fall_within_three_meters() {
    let trail = Projected::of(&common::parked(20), None);
    let mut map = MapScreen::saved(capture_rows(2), 0);
    map.camera = Camera::fit(trail.extent().expect("a parked trail"));
    assert_eq!(map.camera.zoom, *ZOOMS.end());
    let frame =
        screen::draw_map(&map, None, &trail, &Overlay::new(), &Streets::new(false), &fonts());
    let shown: Vec<&Item> = frame
        .items
        .iter()
        .filter(|item| matches!(item, Item::Fill { color, .. } if palette::HEAT.contains(color)))
        .collect();
    // One block for the one run, not one per point.
    assert_eq!(shown.len(), 1, "{shown:?}");
    let Item::Fill { x, y, w, h, .. } = shown[0] else { unreachable!() };
    assert!(inside(shown[0]), "{shown:?}");
    assert_eq!((*w, *h), (2, 2));
    assert!((x - WIDTH / 2).abs() <= 4 && (y - HEIGHT / 2).abs() <= 4, "{x},{y}");
    // Cased as a line is: a black 4×4 block under it, drawn first.
    let casing = frame.items.iter().position(|item| {
        *item == Item::Fill { x: x - 1, y: y - 1, w: 4, h: 4, color: Color::BLACK }
    });
    let block = frame.items.iter().position(|item| item == shown[0]);
    assert!(casing.expect("the casing") < block.expect("the block"));
}

#[test]
fn screen_draws_one_block_per_lineless_run_when_trail_breaks() {
    // Two parked runs a break apart, far enough to be two places on screen.
    let mut second = common::parked(3);
    for segment in &mut second {
        for point in &mut segment.points {
            point.lon += 0.01;
        }
    }
    second[0].joins_previous = false;
    let segments: Vec<_> = common::parked(3).into_iter().chain(second).collect();
    let trail = Projected::of(&segments, None);
    let frame = screen::draw_map(
        &live_map(12, &[]),
        None,
        &trail,
        &Overlay::new(),
        &Streets::new(false),
        &fonts(),
    );
    let blocks = frame
        .items
        .iter()
        .filter(|item| matches!(item, Item::Fill { color, .. } if palette::HEAT.contains(color)))
        .count();
    assert_eq!(blocks, 2);
    assert!(!frame.items.iter().any(|item| matches!(item, Item::Line { .. })));
}

#[test]
fn screen_marks_trail_end_when_finished_map_is_drawn() {
    let end = |map: &MapScreen, trail: &Projected| {
        let frame =
            screen::draw_map(map, None, trail, &Overlay::new(), &Streets::new(false), &fonts());
        frame
            .items
            .into_iter()
            .filter(|item| matches!(item, Item::Fill { color, .. } if *color == palette::END))
            .collect::<Vec<_>>()
    };
    for trail in [Projected::of(&common::drive(40), None), Projected::of(&common::parked(5), None)]
    {
        let mut map = MapScreen::saved(capture_rows(2), 0);
        map.camera = Camera::fit(trail.extent().expect("a trail"));
        let marks = end(&map, &trail);
        assert!(!marks.is_empty());
        // Around the trail's last point.
        let (cx, cy) = map.camera.screen(trail.last().expect("a trail"));
        for mark in &marks {
            let Item::Fill { x, y, w, .. } = mark else { continue };
            assert!(f64::from(*x) >= cx - 4.0 && f64::from(x + w) <= cx + 5.0, "{mark:?}");
            assert!((f64::from(*y) - cy).abs() <= 4.0, "{mark:?}");
        }
        // The live map marks the position instead, in its own color.
        assert!(end(&live_map(map.camera.zoom, &[]), &trail).is_empty());
    }
    assert_ne!(palette::END, palette::HERE);
    assert!(!palette::HEAT.contains(&palette::END));
}

/// A Bluetooth capture's view with a solid fix: 4,812 APs and 637 Bluetooth devices, the battery
/// at 72 % and the host at 41 °C.
fn drive_stats() -> View {
    let mut view = view(&with_sky(30));
    view.fleet.scan = ScanShown::WifiBluetooth { node: Some("N7".to_owned()) };
    view.totals.unique_wifi = 4_812;
    view.totals.unique_bluetooth = 637;
    view.host = HostView { battery_pct: Some(72), temp_mc: Some(41_000) };
    view
}

/// The stats bar's height: a line of body text and a pixel above and below it.
fn bar_height() -> i32 {
    fonts().line(Fonts::BODY) + 2
}

/// The live map `map`, drawn under `view`'s stats bar.
fn live_with_stats(map: &MapScreen, view: &View) -> Frame {
    let trail = Projected::of(&common::drive(60), None);
    screen::draw_map(map, Some(view), &trail, &Overlay::new(), &Streets::new(false), &fonts())
}

#[test]
fn screen_draws_counts_temperature_and_battery_in_bar_when_live_map_has_bluetooth_capture() {
    let frame = live_with_stats(&live_map(12, &[]), &drive_stats());
    let bar = bar_height();
    let counts = format!("APs: {} BT: {}", approx(4_812), approx(637));
    let temp = wording::ascii(&wording::host_temp(41_000));
    for shown in [counts.as_str(), temp.as_str(), "72%", wording::MAP_GPS] {
        let boxes = text_boxes(&frame, shown);
        assert_eq!(boxes.len(), 1, "{shown}: {:?}", texts(&frame));
        let (_, y, _, h, _, size) = boxes[0];
        assert!(y >= 0 && y + h <= bar, "{shown}: {y} + {h} past {bar}");
        assert_eq!(size, Fonts::BODY, "{shown}");
    }
    assert_eq!(text_boxes(&frame, &counts)[0].0, 4);
    // A full-width black strip, drawn after everything else on the map.
    let strip = Item::Fill { x: 0, y: 0, w: WIDTH, h: bar, color: Color::BLACK };
    let at = frame.items.iter().position(|item| *item == strip).expect("the bar");
    let after = &frame.items[at + 1..];
    assert!(after.iter().all(|item| match item {
        Item::Text { y, h, .. } | Item::Fill { y, h, .. } => y + h <= bar,
        Item::Line { .. } => false,
    }));
    for item in &frame.items {
        assert!(inside(item), "{item:?}");
    }
}

#[test]
fn screen_draws_ap_count_without_bluetooth_when_live_map_has_wifi_capture() {
    let mut view = drive_stats();
    view.fleet.scan = ScanShown::Wifi;
    view.scans_bluetooth = false;
    let frame = live_with_stats(&live_map(12, &[]), &view);
    let texts = texts(&frame);
    assert!(texts.contains(&format!("APs: {}", approx(4_812)).as_str()), "{texts:?}");
    assert!(texts.iter().all(|text| !text.contains("BT:")), "{texts:?}");
}

#[test]
fn screen_keeps_bluetooth_count_in_bar_when_bluetooth_capture_is_paused() {
    for scan in [ScanShown::Stopped, ScanShown::Unknown] {
        let mut view = drive_stats();
        view.fleet.scan = scan.clone();
        let frame = live_with_stats(&live_map(12, &[]), &view);
        let counts = format!("APs: {} BT: {}", approx(4_812), approx(637));
        assert!(texts(&frame).contains(&counts.as_str()), "{scan:?}: {:?}", texts(&frame));
    }
}

#[test]
fn screen_draws_no_bar_when_map_is_saved_or_home() {
    let view = drive_stats();
    let trail = Projected::of(&common::drive(60), None);
    let mut saved = MapScreen::saved(capture_rows(2), 0);
    saved.camera = Camera::fit(trail.extent().expect("a trail"));
    for map in [saved, MapScreen::home()] {
        let frame = screen::draw_map(
            &map,
            Some(&view),
            &trail,
            &Overlay::new(),
            &Streets::new(false),
            &fonts(),
        );
        let texts = texts(&frame);
        assert!(texts.iter().all(|text| !text.starts_with("APs:")), "{texts:?}");
        let drawn = drawn(Screen::Map(Box::new(map)), &view);
        assert!(self::texts(&drawn).iter().all(|text| !text.starts_with("APs:")));
    }
}

#[test]
fn screen_draws_counts_and_gps_in_bar_when_battery_and_temperature_are_unknown() {
    let mut view = drive_stats();
    view.host = HostView { battery_pct: None, temp_mc: None };
    let frame = live_with_stats(&live_map(12, &[]), &view);
    let texts = texts(&frame);
    let counts = format!("APs: {} BT: {}", approx(4_812), approx(637));
    assert!(texts.contains(&counts.as_str()), "{texts:?}");
    let gps = text_boxes(&frame, wording::MAP_GPS);
    assert_eq!(gps.len(), 1, "{texts:?}");
    // With nothing to its right, `GPS` ends at the margin.
    assert_eq!(gps[0].0 + gps[0].2, WIDTH - 4);
    assert!(texts.iter().all(|text| !text.contains("°C") && !text.ends_with('%')), "{texts:?}");
}

#[test]
fn screen_draws_gps_left_of_temperature_in_grade_color_when_live_map_is_up() {
    let temp = wording::ascii(&wording::host_temp(41_000));
    let searching_view = {
        let mut view = view(&searching(with_sky(30)));
        view.fleet.scan = ScanShown::WifiBluetooth { node: Some("N7".to_owned()) };
        view.host = HostView { battery_pct: Some(72), temp_mc: Some(41_000) };
        view
    };
    for (view, color) in [(drive_stats(), palette::OK), (searching_view, palette::FAULT)] {
        let frame = live_with_stats(&live_map(12, &[]), &view);
        let gps = text_boxes(&frame, wording::MAP_GPS);
        let temp = text_boxes(&frame, &temp);
        let ((gps_x, _, gps_w, _, gps_color, _), (temp_x, ..)) = (gps[0], temp[0]);
        assert!(gps_x + gps_w < temp_x, "{gps:?} {temp:?}");
        assert_eq!(gps_color, color);
    }
}

#[test]
fn screen_draws_top_line_under_bar_when_live_map_has_moved() {
    let view = drive_stats();
    let map = live_map(12, &[Pan::Left, Pan::Up]);
    let bar = bar_height();
    let from_loop = live_with_stats(&map, &view);
    let bare = drawn(Screen::Map(Box::new(map)), &view);
    for frame in [from_loop, bare] {
        let line = text_boxes(&frame, wording::MAP_RECENTER);
        assert_eq!(line.len(), 1, "{:?}", texts(&frame));
        assert!(line[0].1 >= bar, "{line:?}");
        // Its black plate starts at the bar's bottom too.
        let plate = Item::Fill {
            x: 0,
            y: bar,
            w: line[0].2 + 6,
            h: fonts().line(Fonts::SMALL) + 2,
            color: Color::BLACK,
        };
        assert!(frame.items.contains(&plate), "{:?}", frame.items);
        assert!(texts(&frame).iter().any(|text| text.starts_with("APs:")));
    }
}
