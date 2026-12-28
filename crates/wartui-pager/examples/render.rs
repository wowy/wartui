//! Every screen drawn from the test fixtures and written as a PNG, so a reviewer or an agent sees
//! the Pager's screens without one:
//!
//!   cargo run -p wartui-pager --example render -- OUT_DIR
//!
//! Each goes through `screen::draw` and the device's own painter onto a kept `FakeBackend`, and is
//! read back as the logical 480×222 frame (`Pager::frame`). It never opens the device.

#[path = "../tests/integration/common/mod.rs"]
mod common;

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::streets::{real_middle, real_read, real_tiles, streets_read};
use common::{
    DRIVE_END, POISON, TERRITORIES_FETCHED, all_alive, capture_rows, dense_cells, drive, fleet_of,
    longest_stats, longest_view, on_usb, over_bluetooth, overlay_read, parked, searching,
    stopped_stats, territory_cells, view, with_each_fault, with_sky, with_sources,
    write_territories,
};
use pagerctl::{Config, FakeBackend, Pager};
use wartui_app::capture::Deleted;
use wartui_app::export::ExportError;
use wartui_app::follow::Outcome;
use wartui_app::ops::{self, NotReady, PairFailure, PairStep, Paired};
use wartui_app::session::MissingSource;
use wartui_app::settings::form::Form;
use wartui_app::settings::{
    PagerKeepRadius, PagerMapRefresh, PagerSavedStreets, PagerScreen, PagerWifiMode, Settings,
};
use wartui_app::territory::FetchError;
use wartui_app::upload::{Prepare, Refusal, SendError, SiteError};
use wartui_app::view::{CaptureStats, RateShown, ReceiverStatus, ReceiverSummary, SourceRow, View};
use wartui_bridge::{DisconnectCause, TransportError, reasons};
use wartui_core::engine::StopReason;
use wartui_core::export::{ExportSummary, KindStats};
use wartui_core::source::SourceState;
use wartui_core::store::{UploadRecord, UploadSite};
use wartui_core::trail::TrailPoint;
use wartui_pager::capture::Summary;
use wartui_pager::captures::not_exported;
use wartui_pager::device::paint;
use wartui_pager::fonts::Fonts;
use wartui_pager::keep;
use wartui_pager::map::{Camera, Pan, Projected, World, ZOOMS};
use wartui_pager::screen::{self, HEIGHT, Item, StreetTrim, WIDTH, palette};
use wartui_pager::streets::Streets;
use wartui_pager::territory::{Fetch, Overlay};
use wartui_pager::ui::{
    ACTION_DELETE, ACTION_MAP, Back, Borrow, CAPTURES_DELETE_BOTH, CAPTURES_FIRST, Deleting,
    HomeItem, HomeLink, KeepPage, KeptAreasPage, MENU_MAP, MENU_SETTINGS, MENU_STOP, MapOf,
    MapScreen, OWN_ROWS, Page, PageStage, PairPage, ROWS, Screen, Seen, StopConfirm, Tone, UiState,
};
use wartui_pager::wording;
use wartui_proto::bus::{NodeBoard, Slot};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(out) = std::env::args_os().nth(1).map(PathBuf::from) else {
        return Err("usage: render OUT_DIR".into());
    };
    std::fs::create_dir_all(&out)?;
    let fonts = Fonts::load()?;
    // Fake, and the takeover is someone else's: nothing reaches a device.
    let mut pager =
        Pager::with_backend(FakeBackend::new(), Config { external_takeover: true, fake: true })?;

    let fleet = view(&fleet_of(14, NodeBoard::Carrier14));
    let all_ok = view(&all_alive(14, NodeBoard::Carrier14));
    let mut stopped = all_ok.clone();
    stopped.fleet.scan = wartui_app::view::ScanShown::Stopped;
    // The fleet's counts on a capture started without Bluetooth, and with it before any is heard.
    let mut wifi_fleet = fleet_of(14, NodeBoard::Carrier14);
    wifi_fleet.scans_bluetooth = false;
    wifi_fleet.scan = Some(wartui_proto::fleet::ScanMode::Wifi);
    let wifi_fleet = view(&wifi_fleet);
    let mut none_heard = fleet.clone();
    none_heard.totals.unique_bluetooth = 0;
    none_heard.totals.bluetooth_sightings = 0;
    let bare = view(&fleet_of(7, NodeBoard::NoCarrier));
    let one = view(&fleet_of(1, NodeBoard::Carrier14));
    let empty = view(&fleet_of(0, NodeBoard::Carrier14));
    let longest = longest_view();
    // The Pager's radios beside the nodes, at an everyday count and at the longest.
    let sources_longest = view(&with_sources());
    let mut sources = sources_longest.clone();
    sources.sources[0].recorded = 12_345;
    // The radio that hears 6 GHz off, at a six-digit count.
    let mut six_ghz_off = sources.clone();
    (six_ghz_off.sources[0].state, six_ghz_off.sources[0].recorded) =
        (SourceState::SixGhzOff, 123_456);
    let sky = view(&with_sky(30));
    // Over Bluetooth, with the device's receiver and with one on the USB-A port.
    let device_gps = over_bluetooth(&with_sky(30));
    let usb_gps = over_bluetooth(&on_usb(with_sky(30)));
    let device_looks = searching(with_sky(30));
    let usb_looks = over_bluetooth(&on_usb(device_looks.clone()));
    let device_looks = over_bluetooth(&device_looks);
    let device_waits = View { awaiting_fix: true, ..device_looks.clone() };
    let usb_waits = View { awaiting_fix: true, ..usb_looks.clone() };
    let faulted = with_each_fault().into_iter().nth(3).expect("a link fault");
    let mut home_notice = UiState::new();
    home_notice.home(Some("the link closed".to_owned()));
    let mut refused = UiState::new();
    refused.refused(wording::CAPTURE_NOT_CREATED.to_owned());
    // As the wait for the device says a transport's line.
    let usb_line = |reason: String| {
        let mut ui = UiState::at(Screen::Connecting);
        ui.say(
            wording::not_ready(&NotReady::Retried { reason, cause: DisconnectCause::Other }),
            None,
        );
        ui
    };
    let connecting = usb_line(reasons::silent("/dev/ttyACM0", 6));
    let connecting_unlisted = usb_line(reasons::LIST_FAILED.to_owned());
    let connecting_dropped = usb_line(reasons::USB_DROPPED.to_owned());
    let home_said = |text: &str| {
        let mut ui = UiState::new();
        ui.home(Some(text.to_owned()));
        ui
    };
    // The receiver failed, in the OS's words.
    let mut gps_failed = over_bluetooth(&on_usb(with_sky(30)));
    if let Some(receiver) = gps_failed.receiver.as_mut() {
        receiver.summary = ReceiverSummary::Failed { reason: POISON.to_owned() };
        receiver.status = ReceiverStatus::Failed { reason: POISON.to_owned() };
    }
    let waiting = View { awaiting_fix: true, ..fleet.clone() };
    let settings_with = |screen, wifi, cursor| {
        UiState::at(Screen::Settings {
            screen,
            territories: true,
            streets: true,
            map_refresh: PagerMapRefresh::Four,
            keep_radius: PagerKeepRadius::Small,
            saved_streets: PagerSavedStreets::Mb100,
            wifi,
            bluetooth: false,
            form: Some(Box::new(Form::open(&fleet, &Settings::default()))),
            cursor,
        })
    };
    let settings = |screen, cursor| settings_with(screen, PagerWifiMode::Off, cursor);
    // The Pager's own settings, opened from Home with no capture.
    let own_settings = |wifi, cursor| {
        UiState::at(Screen::Settings {
            screen: PagerScreen::AwakeDimmed,
            territories: true,
            streets: true,
            map_refresh: PagerMapRefresh::Four,
            keep_radius: PagerKeepRadius::Small,
            saved_streets: PagerSavedStreets::Mb100,
            wifi,
            bluetooth: false,
            form: None,
            cursor,
        })
    };
    // Either Settings with its `Pager Bluetooth` row on.
    let with_bluetooth = |mut ui: UiState| {
        if let Screen::Settings { bluetooth, .. } = &mut ui.screen {
            *bluetooth = true;
        }
        ui
    };
    // The licenses page over the Settings it came from, as `UiState::licenses` puts it up: the
    // hand-kept list, as the payload's file starts, from its top, scrolled, and unread.
    let licenses = |page: Page, scroll: usize| {
        let mut ui = own_settings(PagerWifiMode::Off, OWN_ROWS);
        ui.licenses(page);
        if let Screen::Licenses { scroll: shown, .. } = &mut ui.screen {
            *shown = scroll;
        }
        ui
    };
    let kept = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/licenses.txt"))?;
    let licenses_page = screen::licenses_page(&fonts, &kept);
    // Home after a save from its Settings, as `steer::save_own` says it.
    let own_saved = |saved: bool| {
        let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Settings });
        let (said, tone) = if saved {
            (wording::SETTINGS_SAVED, Tone::Ok)
        } else {
            (wording::SETTINGS_NOT_SAVED, Tone::Warning)
        };
        ui.say_in(said.to_owned(), None, tone);
        ui
    };
    let slot = Slot::from_u8(2).ok_or("a slot")?;
    let confirm = UiState::at(Screen::PowerCycle { index: 2, slot, label: "N3".to_owned() });
    let mut noticed = UiState::at(Screen::Fleet { selected: 2 });
    noticed.say("power-cycling N3".to_owned(), Some(fleet.now_ms));
    let mut applied = UiState::at(Screen::Menu { cursor: MENU_SETTINGS });
    applied.say_in(wording::SETTINGS_SAVED.to_owned(), Some(fleet.now_ms), Tone::Ok);
    let mut esp_applied = UiState::at(Screen::Menu { cursor: MENU_SETTINGS });
    esp_applied.say_in(wording::settings_notice(true, true), Some(fleet.now_ms), Tone::Ok);
    let mut unsaved_applied = UiState::at(Screen::Menu { cursor: MENU_SETTINGS });
    let unsaved_said = wording::SETTINGS_NOT_SAVED.to_owned();
    unsaved_applied.say_in(unsaved_said, Some(fleet.now_ms), Tone::Warning);
    let mut busy = settings(PagerScreen::Normal, 0);
    busy.say(wording::ENGINE_BUSY.to_owned(), Some(fleet.now_ms));
    let file = "wartui-2026-12-05-09-20-00.db";
    let summed = |bluetooth| Summary {
        file: file.to_owned(),
        path: PathBuf::from("/root/loot/wartui").join(file),
        stats: Some(stopped_stats(bluetooth)),
        written: 123_456,
        ..Summary::default()
    };
    let at_summary = |summary| UiState::at(Screen::Summary(summary));
    // With the Pager's Wi-Fi beside the nodes, recording, then not allowed, then with its 6 GHz
    // off.
    let mut with_wifi = summed(true);
    let mut refused_wifi = summed(false);
    let mut six_ghz_off_wifi = summed(true);
    for (summary, state, recorded) in [
        (&mut with_wifi, SourceState::Running, 1_204),
        (&mut refused_wifi, SourceState::Refused, 0),
        (&mut six_ghz_off_wifi, SourceState::SixGhzOff, 1_204),
    ] {
        let wifi = SourceRow { state, recorded, ..sources.sources[0] };
        summary.stats = summary.stats.take().map(|s| CaptureStats { sources: vec![wifi], ..s });
    }
    let mut none_summed = summed(true);
    if let Some(stats) = &mut none_summed.stats {
        stats.totals.unique_bluetooth = 0;
        stats.totals.bluetooth_sightings = 0;
    }
    // Every line a stop can leave beside the figures, at its longest.
    let summary_space = Summary {
        reason: Some(StopReason::LowSpace { free: 254 << 20 }),
        dropped: 1_204,
        left: Some(wording::PINEAPD_BANDS_LEFT.to_owned()),
        held: vec!["/dev/ttyACM0".to_owned()],
        ..with_wifi.clone()
    };
    // More than a stop leaves: the counts give the warnings their room.
    let summary_longest = Summary {
        failed: true,
        written: u64::MAX,
        dropped: u64::MAX,
        stats: Some(longest_stats()),
        held: vec!["/dev/serial/by-path/platform-1e1c0000.xhci-usb-0:1.1:1.0".to_owned(); 3],
        ..summary_space.clone()
    };
    let summary_left =
        Summary { left: Some(wording::ADAPTER_LEFT.to_owned()), dropped: 12, ..summed(true) };
    let summary_panicked = Summary {
        failed: true,
        stats: None,
        written: 0,
        held: vec!["/dev/ttyACM0".to_owned()],
        ..summed(true)
    };
    let mut summary_not_uploaded = at_summary(with_wifi.clone());
    summary_not_uploaded.say(wording::NOT_UPLOADED.to_owned(), None);
    let mut summary_upload_busy = at_summary(with_wifi.clone());
    summary_upload_busy.say_in(wording::UPLOAD_BUSY.to_owned(), None, Tone::Warning);
    let bluetooth = |screen, notice: Option<&str>| {
        let mut ui = UiState::at(screen);
        ui.link = HomeLink::Bluetooth;
        if let Some(notice) = notice {
            ui.say(notice.to_owned(), None);
        }
        ui
    };
    let home = |cursor| Screen::Home { cursor };
    // Home with no device picked, and what a start says when a source it needs is off.
    let without_device = |screen, notice: Option<&str>| {
        let mut ui = UiState::at(screen);
        ui.link = HomeLink::None;
        if let Some(notice) = notice {
            ui.say(notice.to_owned(), None);
        }
        ui
    };
    let none_wifi_bt = |notice: &str| {
        let mut ui = without_device(home(HomeItem::Start), Some(notice));
        ui.scan_bluetooth = true;
        ui
    };
    let wifi_off = wording::no_source(MissingSource::WifiOrCell);
    let bluetooth_off = wording::no_source(MissingSource::Bluetooth);
    let mut bands_left = UiState::at(home(HomeItem::Start));
    bands_left.say(wording::PINEAPD_BANDS_LEFT.to_owned(), None);
    let mut settings_slow = UiState::at(home(HomeItem::Start));
    settings_slow.say(wording::SETTINGS_SLOW.to_owned(), None);
    let mut start_wifi_bt = UiState::new();
    start_wifi_bt.scan_bluetooth = true;
    let unsaved = wording::LINK_UNSAVED;
    let none_near = TransportError::NotFound { bridge: None, secs: 12 };
    let none_near = wording::not_ready(&NotReady::Retried {
        reason: none_near.to_string(),
        cause: DisconnectCause::NotAdvertising,
    });
    // A pairing that ran `steps`, then `ended`.
    let pairing = |steps: &[PairStep], ended: Option<Result<Paired, PairFailure>>| {
        let mut ui = bluetooth(Screen::Pairing(PairPage::default()), None);
        steps.iter().for_each(|step| ui.pair_step(step));
        if let Some(ended) = &ended {
            ui.pair_ended(ended);
        }
        ui
    };
    let first = [PairStep::Pairing(common::heard()), PairStep::Waiting];
    let again = [
        PairStep::Checking(common::heard()),
        PairStep::Waiting,
        PairStep::Forgotten,
        first[0].clone(),
    ];
    let not_kept = PairFailure::NotKept { found: common::heard(), refusal: ops::Refusal::Unbonded };
    let unserved = PairFailure::Unserved { found: common::heard(), dropped: true };
    let not_heard = TransportError::NotFound { bridge: Some("9D:6C".to_owned()), secs: 12 };
    let not_heard = PairFailure::NotFound(not_heard);
    let radio_failed = PairFailure::Stack(POISON.to_owned());
    let not_paired = PairFailure::CouldNotPair { found: common::heard(), why: POISON.to_owned() };

    let page = |title: &str, stage, lines: &[(&str, Tone)]| Page {
        title: title.to_owned(),
        lines: lines.iter().map(|(text, tone)| ((*text).to_owned(), *tone)).collect(),
        stage,
    };
    let upload = |page| {
        UiState::at(Screen::Upload {
            page,
            scroll: 0,
            back: Back::Summary(Box::default()),
            stop: StopConfirm::Closed,
        })
    };
    // As `upload.rs` builds it: each ready site, one of them split, and a capture already there.
    let sent = UploadRecord { jobs: "41".to_owned(), uploaded_at_ms: common::EPOCH_MS, rows: 9 };
    let already_sent = wording::not_sent(UploadSite::Wdgwars, &Prepare::AlreadySent(sent));
    let cells = KindStats { networks: 87, sightings: 1_430, rows: 1_204 };
    let cells = ExportSummary { cells, ..ExportSummary::default() };
    let confirm_page = Page {
        title: "Upload?".to_owned(),
        lines: vec![
            ("WDGWars  812,345 sightings  81,234 deduped".to_owned(), Tone::Text),
            (wording::cell_rows(&cells).expect("cells"), Tone::Hint),
            (wording::uploads(3).expect("split"), Tone::Hint),
            ("WiGLE  798,120 sightings  no dedup".to_owned(), Tone::Text),
        ],
        stage: PageStage::Confirm,
    };
    let confirm_one_page = Page {
        title: "Upload?".to_owned(),
        lines: vec![
            (already_sent.expect("not ready"), Tone::Warning),
            ("WiGLE  798,120 sightings  no dedup".to_owned(), Tone::Text),
        ],
        stage: PageStage::Confirm,
    };
    let running_page = Page {
        title: wording::CANNOT_UPLOAD_TITLE.to_owned(),
        lines: vec![
            ("wartui-2026-12-05-14-30-07.db".to_owned(), Tone::Text),
            (wording::refusal(&Refusal::Running), Tone::Fault),
        ],
        stage: PageStage::Ended,
    };
    let ended_page = page(
        "Upload finished",
        PageStage::Ended,
        &[
            ("2026-12-05 14:30:07", Tone::Text),
            ("WDGWars job 42 queued: import shows on wdgwars.pl", Tone::Ok),
            ("WiGLE  uploaded: transaction 20261205-00001", Tone::Ok),
            (
                "WiGLE  the site refused the file and said something long enough to wrap",
                Tone::Fault,
            ),
        ],
    );
    let sending_page = Page {
        title: wording::SENDING_TITLE.to_owned(),
        lines: vec![
            ("2026-12-05 14:30:07".to_owned(), Tone::Text),
            (wording::sending(UploadSite::Wdgwars, (2, 3), 9_200_000, 18_400_000), Tone::Text),
            (wording::sending(UploadSite::Wigle, (1, 1), 4_700_000, 9_200_000), Tone::Text),
        ],
        stage: PageStage::Sending { left: 0 },
    };
    // One capture partway to one site, and one whose sites have yet to answer.
    let one_page = |lines: &[(UploadSite, (usize, usize), u64, u64)]| {
        let mut page = sending_page.clone();
        page.lines.truncate(1);
        for &(site, part, sent, bytes) in lines {
            page.lines.push((wording::sending(site, part, sent, bytes), Tone::Text));
        }
        page
    };
    let single_page = one_page(&[(UploadSite::Wdgwars, (1, 1), 9_200_000, 18_400_000)]);
    let answer_page = one_page(&[
        (UploadSite::Wdgwars, (2, 3), 18_400_000, 18_400_000),
        (UploadSite::Wigle, (1, 1), 9_200_000, 9_200_000),
    ]);
    // An "Upload all new" with three captures after that one, then with a stop asked.
    let mut remaining_page = sending_page.clone();
    remaining_page.stage = PageStage::Sending { left: 3 };
    for date in ["2026-12-04 09:00:00", "2026-12-03 18:12:40", "2026-12-02 07:45:11"] {
        remaining_page.lines.push((date.to_owned(), Tone::Text));
        for site in [UploadSite::Wdgwars, UploadSite::Wigle] {
            remaining_page.lines.push((wording::waiting(site, 9_200_000), Tone::Text));
        }
    }
    let mut stopping_page = remaining_page.clone();
    stopping_page.stage = PageStage::Sending { left: 0 };
    stopping_page.lines.insert(0, (wording::STOPPING.to_owned(), Tone::Warning));
    let stop_confirm = |left| {
        let page = Page { stage: PageStage::Sending { left }, ..remaining_page.clone() };
        let stop = StopConfirm::Open;
        UiState::at(Screen::Upload { page, scroll: 0, back: Back::Summary(Box::default()), stop })
    };
    let (stop_confirm, stop_confirm_one) = (stop_confirm(3), stop_confirm(1));
    let poison = || std::io::Error::other(POISON);
    let unreached = SiteError::Unreached { url: String::new(), error: POISON.to_owned() };
    let failed_page = Page {
        title: wording::SENT_TITLE.to_owned(),
        lines: vec![
            (wording::site_error(UploadSite::Wdgwars, &unreached), Tone::Fault),
            (
                wording::site_error(UploadSite::Wigle, &SiteError::Unread { error: POISON.into() }),
                Tone::Fault,
            ),
            (
                wording::send_error(
                    UploadSite::Wigle,
                    &SendError::Capture(wartui_core::store::StoreError::NotACapture),
                ),
                Tone::Fault,
            ),
            (wording::refusal(&Refusal::Write(poison())), Tone::Fault),
        ],
        stage: PageStage::Ended,
    };
    let export_failed = not_exported(wording::export_failed(&ExportError::Create(poison())));
    let exported = page(
        "Exported",
        PageStage::Ended,
        &[
            ("812,345 sightings  81,234 deduped", Tone::Ok),
            ("12 rows left out: no position", Tone::Warning),
            ("/root/loot/wartui/wartui-2026-12-05-14-30-07-1.csv.gz", Tone::Text),
            ("/root/loot/wartui/wartui-2026-12-05-14-30-07-2.csv.gz", Tone::Text),
        ],
    );
    // The second capture exported in two files, the others never.
    let mut exported_rows = capture_rows(3);
    exported_rows[1].exports = ["-1.csv.gz", "-2.csv.gz"]
        .map(|tail| PathBuf::from(format!("/root/loot/wartui/wartui-2026-12-02-14-30-07{tail}")))
        .to_vec();
    let confirm_delete =
        |list, what, cursor| UiState::at(Screen::ConfirmDelete { list, what, cursor });
    let reading = Screen::ReadingCaptures { cursor: 0, ticket: 1, said: None };
    let mut not_deleted =
        UiState::at(Screen::CaptureActions { list: capture_rows(3), at: 1, cursor: ACTION_DELETE });
    not_deleted.say(wording::NOT_DELETED.to_owned(), None);
    let upload_busy = |screen| {
        let mut ui = UiState::at(screen);
        ui.say_in(wording::UPLOAD_BUSY.to_owned(), None, Tone::Warning);
        ui
    };
    let mut menu_upload_ended = UiState::at(Screen::Menu { cursor: MENU_STOP });
    menu_upload_ended.upload_ended(&[], &[], Some(fleet.now_ms));
    let captures_busy = upload_busy(Screen::Captures { list: capture_rows(20), cursor: 0 });
    let actions_busy =
        upload_busy(Screen::CaptureActions { list: capture_rows(3), at: 1, cursor: 0 });
    let mut deleted =
        UiState::at(Screen::Captures { list: capture_rows(20), cursor: CAPTURES_DELETE_BOTH });
    deleted.say("deleted 7 captures, 4 exports".to_owned(), None);
    let mut delete_failed =
        UiState::at(Screen::Captures { list: capture_rows(20), cursor: CAPTURES_DELETE_BOTH });
    let stayed = PathBuf::from("/root/loot/wartui/wartui-2026-12-05-14-30-07.db");
    let stayed = Deleted { captures: 6, exports: 4, failures: vec![(stayed, poison())] };
    delete_failed.say(wording::deleted(&stayed), None);
    // A capture with no device: on both of the Pager's radios, on its Wi-Fi alone, with neither
    // allowed to scan, with its 6 GHz off, and waiting for a fix.
    let running = common::without_device(SourceState::Running, Some(SourceState::Running));
    let alone = common::no_device(&running);
    let alone_wifi = common::no_device(&common::without_device(SourceState::Running, None));
    let alone_off = common::no_device(&common::without_device(
        SourceState::RadioOff,
        Some(SourceState::Refused),
    ));
    let alone_six_ghz_off = common::no_device(&common::without_device(
        SourceState::SixGhzOff,
        Some(SourceState::Running),
    ));
    let alone_waits = common::no_device(&common::awaiting_fix(running.clone()));
    let alone_settings = |cursor| {
        UiState::at(Screen::Settings {
            screen: PagerScreen::Normal,
            territories: true,
            streets: true,
            map_refresh: PagerMapRefresh::default(),
            saved_streets: PagerSavedStreets::default(),
            keep_radius: PagerKeepRadius::default(),
            wifi: PagerWifiMode::AllChannels,
            bluetooth: true,
            form: Some(Box::new(Form::open(&alone, &Settings::default()))),
            cursor,
        })
    };
    let alone_summed =
        Summary { stats: Some(CaptureStats::of(&running)), written: 50_514, ..summed(true) };
    let shots: Vec<(&str, UiState, Option<&View>)> = vec![
        ("home", UiState::new(), None),
        ("home-notice", home_notice, None),
        ("home-start-wifi-bt", start_wifi_bt, None),
        ("home-link", UiState::at(home(HomeItem::Link)), None),
        ("home-map", UiState::at(home(HomeItem::Map)), None),
        ("home-none", without_device(home(HomeItem::Start), None), None),
        ("home-none-link", without_device(home(HomeItem::Link), None), None),
        ("home-none-wifi-off", without_device(home(HomeItem::Start), Some(wifi_off)), None),
        ("home-none-bluetooth-off", none_wifi_bt(bluetooth_off), None),
        ("home-none-both-off", none_wifi_bt(wording::NO_SOURCES), None),
        ("home-bluetooth", bluetooth(home(HomeItem::Start), None), None),
        ("home-bluetooth-link", bluetooth(home(HomeItem::Link), None), None),
        ("home-bluetooth-notice", bluetooth(home(HomeItem::Start), Some(unsaved)), None),
        ("home-settings", UiState::at(home(HomeItem::Settings)), None),
        ("home-bluetooth-settings", bluetooth(home(HomeItem::Settings), None), None),
        (
            "home-bluetooth-long-notice",
            bluetooth(home(HomeItem::Start), Some(&common::LONG_REASON.repeat(3))),
            None,
        ),
        ("home-long-notice", home_said(&common::LONG_REASON.repeat(3)), None),
        ("home-settings-saved", own_saved(true), None),
        ("home-settings-unsaved", own_saved(false), None),
        ("own-settings", own_settings(PagerWifiMode::Off, 0), None),
        ("own-settings-map-refresh", own_settings(PagerWifiMode::Off, 3), None),
        ("own-settings-keep-radius", own_settings(PagerWifiMode::Off, 4), None),
        ("own-settings-saved-streets", own_settings(PagerWifiMode::Off, 5), None),
        ("own-settings-wifi-all-channels", own_settings(PagerWifiMode::AllChannels, 6), None),
        ("own-settings-wifi-prefer-6ghz", own_settings(PagerWifiMode::PreferSixGhz, 6), None),
        ("own-settings-bluetooth-off", own_settings(PagerWifiMode::Off, 7), None),
        ("own-settings-bluetooth-on", with_bluetooth(own_settings(PagerWifiMode::Off, 7)), None),
        ("own-settings-licenses", own_settings(PagerWifiMode::Off, OWN_ROWS), None),
        ("licenses", licenses(licenses_page.clone(), 0), None),
        (
            "licenses-map-data",
            licenses(licenses_page.clone(), licenses_page.lines.len() - 14),
            None,
        ),
        ("licenses-unread", licenses(screen::licenses_unread_page(), 0), None),
        (
            "home-adapter-setting-left",
            bluetooth(home(HomeItem::Start), Some(wording::ADAPTER_SETTING_LEFT)),
            None,
        ),
        ("home-adapter-slow", bluetooth(home(HomeItem::Start), Some(wording::ADAPTER_SLOW)), None),
        ("home-pineapd-bands-left", bands_left, None),
        ("home-settings-slow", settings_slow, None),
        ("home-cannot-connect", home_said(wording::CANNOT_CONNECT), None),
        ("home-not-simulated", home_said(wording::NOT_SIMULATED), None),
        ("home-captures-unread", home_said(wording::CAPTURES_UNREAD), None),
        ("home-delete-stopped", home_said(wording::DELETE_STOPPED), None),
        ("readying", bluetooth(Screen::Readying(Borrow::Bluetooth), None), None),
        ("returning", bluetooth(Screen::Returning(Borrow::Bluetooth), None), None),
        ("readying-usb", UiState::at(Screen::Readying(Borrow::Settings)), None),
        ("returning-usb", UiState::at(Screen::Returning(Borrow::Settings)), None),
        ("pairing", pairing(&first, None), None),
        ("pairing-every-step", pairing(&common::every_pair_step(), None), None),
        ("pairing-paired", pairing(&first, Some(Ok(common::paired(false)))), None),
        ("pairing-not-kept", pairing(&again, Some(Err(not_kept))), None),
        ("pairing-unserved", pairing(&again[..2], Some(Err(unserved))), None),
        ("pairing-not-heard", pairing(&[], Some(Err(not_heard))), None),
        ("pairing-radio-failed", pairing(&first, Some(Err(radio_failed))), None),
        ("pairing-not-paired", pairing(&first, Some(Err(not_paired))), None),
        ("connecting", connecting, None),
        ("connecting-unlisted", connecting_unlisted, None),
        ("connecting-dropped", connecting_dropped, None),
        ("connecting-bluetooth", bluetooth(Screen::Connecting, Some(&none_near)), None),
        ("refused", refused, None),
        ("fleet-14", UiState::at(Screen::Fleet { selected: 2 }), Some(&fleet)),
        ("fleet-all-ok", UiState::at(Screen::Fleet { selected: 0 }), Some(&all_ok)),
        ("fleet-scan-stopped", UiState::at(Screen::Fleet { selected: 0 }), Some(&stopped)),
        ("fleet-7-no-carrier", UiState::at(Screen::Fleet { selected: 0 }), Some(&bare)),
        ("fleet-1", UiState::at(Screen::Fleet { selected: 0 }), Some(&one)),
        ("fleet-0", UiState::at(Screen::Fleet { selected: 0 }), Some(&empty)),
        ("fleet-link-down", UiState::at(Screen::Fleet { selected: 0 }), Some(&faulted)),
        ("fleet-longest", UiState::at(Screen::Fleet { selected: 5 }), Some(&longest)),
        ("fleet-waiting-for-fix", UiState::at(Screen::Fleet { selected: 0 }), Some(&waiting)),
        ("fleet-waiting-device", UiState::at(Screen::Fleet { selected: 0 }), Some(&device_waits)),
        ("fleet-waiting-usb", UiState::at(Screen::Fleet { selected: 0 }), Some(&usb_waits)),
        ("fleet-gps-device", UiState::at(Screen::Fleet { selected: 0 }), Some(&device_gps)),
        ("fleet-gps-usb", UiState::at(Screen::Fleet { selected: 0 }), Some(&usb_gps)),
        ("fleet-gps-usb-searching", UiState::at(Screen::Fleet { selected: 0 }), Some(&usb_looks)),
        ("fleet-gps-failed", UiState::at(Screen::Fleet { selected: 0 }), Some(&gps_failed)),
        ("fleet-notice", noticed, Some(&fleet)),
        ("fleet-wifi-only", UiState::at(Screen::Fleet { selected: 0 }), Some(&wifi_fleet)),
        ("fleet-no-ble-heard", UiState::at(Screen::Fleet { selected: 0 }), Some(&none_heard)),
        ("no-device-fleet", UiState::at(Screen::Fleet { selected: 0 }), Some(&alone)),
        (
            "no-device-fleet-wifi-only",
            UiState::at(Screen::Fleet { selected: 0 }),
            Some(&alone_wifi),
        ),
        ("no-device-fleet-refused", UiState::at(Screen::Fleet { selected: 0 }), Some(&alone_off)),
        (
            "no-device-fleet-6ghz-off",
            UiState::at(Screen::Fleet { selected: 0 }),
            Some(&alone_six_ghz_off),
        ),
        ("no-device-fleet-waiting", UiState::at(Screen::Fleet { selected: 0 }), Some(&alone_waits)),
        ("no-device-menu", UiState::at(Screen::Menu { cursor: 0 }), Some(&alone)),
        ("no-device-menu-waiting", UiState::at(Screen::Menu { cursor: 0 }), Some(&alone_waits)),
        ("no-device-gps", rated(RateShown { measured: Some(1), asked: None }), Some(&alone)),
        ("no-device-faults", UiState::at(Screen::Faults { scroll: 0 }), Some(&alone)),
        ("no-device-settings", alone_settings(0), Some(&alone)),
        ("no-device-settings-scrolled", alone_settings(ROWS.len() - 1), Some(&alone)),
        ("node-rebooted", UiState::at(Screen::Node { index: 2 }), Some(&fleet)),
        ("node-pending", UiState::at(Screen::Node { index: 1 }), Some(&fleet)),
        ("node-needs-update", UiState::at(Screen::Node { index: 9 }), Some(&fleet)),
        ("node-longest", UiState::at(Screen::Node { index: 0 }), Some(&longest)),
        ("power-cycle-confirm", confirm, Some(&fleet)),
        ("menu", UiState::at(Screen::Menu { cursor: 0 }), Some(&fleet)),
        ("menu-map", UiState::at(Screen::Menu { cursor: MENU_MAP }), Some(&fleet)),
        ("menu-applied", applied, Some(&fleet)),
        ("menu-applied-wardrive-esp", esp_applied, Some(&fleet)),
        ("menu-unsaved", unsaved_applied, Some(&fleet)),
        ("menu-wifi-only", UiState::at(Screen::Menu { cursor: 0 }), Some(&wifi_fleet)),
        ("menu-sources", UiState::at(Screen::Menu { cursor: 0 }), Some(&sources)),
        ("menu-sources-6ghz-off", UiState::at(Screen::Menu { cursor: 0 }), Some(&six_ghz_off)),
        ("menu-sources-longest", UiState::at(Screen::Menu { cursor: 0 }), Some(&sources_longest)),
        ("settings", settings(PagerScreen::Normal, 0), Some(&fleet)),
        ("settings-awake-dimmed", settings(PagerScreen::AwakeDimmed, 0), Some(&fleet)),
        ("settings-awake-full", settings(PagerScreen::AwakeFull, 0), Some(&fleet)),
        ("settings-next-row", settings(PagerScreen::AwakeDimmed, 1), Some(&fleet)),
        (
            "settings-wifi-all-channels",
            settings_with(PagerScreen::Normal, PagerWifiMode::AllChannels, 3),
            Some(&fleet),
        ),
        (
            "settings-wifi-prefer-6ghz",
            settings_with(PagerScreen::Normal, PagerWifiMode::PreferSixGhz, 3),
            Some(&fleet),
        ),
        ("settings-bluetooth-on", with_bluetooth(settings(PagerScreen::Normal, 7)), Some(&fleet)),
        ("settings-scrolled", settings(PagerScreen::Normal, ROWS.len() - 1), Some(&fleet)),
        ("settings-busy", busy, Some(&fleet)),
        ("gps", UiState::at(Screen::Gps), Some(&sky)),
        ("gps-device", rated(RateShown { measured: Some(5), asked: None }), Some(&device_gps)),
        ("gps-usb", rated(RateShown { measured: Some(1), asked: Some(5) }), Some(&usb_gps)),
        ("gps-off", UiState::at(Screen::Gps), Some(&fleet)),
        ("gps-failed", UiState::at(Screen::Gps), Some(&gps_failed)),
        ("faults", UiState::at(Screen::Faults { scroll: 0 }), Some(&longest)),
        ("faults-scrolled", UiState::at(Screen::Faults { scroll: 17 }), Some(&longest)),
        ("stop-confirm", UiState::at(Screen::ConfirmStop), Some(&fleet)),
        ("exit-confirm", UiState::at(Screen::ConfirmExit { left: 3 }), None),
        ("exit-confirm-one", UiState::at(Screen::ConfirmExit { left: 1 }), None),
        ("exit-confirm-none", UiState::at(Screen::ConfirmExit { left: 0 }), None),
        ("stopping", UiState::at(Screen::Stopping), Some(&fleet)),
        ("stopping-upload", UiState::at(Screen::StoppingUpload), None),
        ("summary", at_summary(summed(true)), None),
        ("summary-wifi-only", at_summary(summed(false)), None),
        ("summary-no-ble-heard", at_summary(none_summed), None),
        ("summary-source", at_summary(with_wifi), None),
        ("summary-no-device", at_summary(alone_summed), None),
        ("summary-source-refused", at_summary(refused_wifi), None),
        ("summary-source-6ghz-off", at_summary(six_ghz_off_wifi), None),
        ("summary-space", at_summary(summary_space), None),
        ("summary-left", at_summary(summary_left), None),
        ("summary-longest", at_summary(summary_longest), None),
        ("summary-panicked", at_summary(summary_panicked), None),
        ("summary-not-uploaded", summary_not_uploaded, None),
        ("summary-upload-busy", summary_upload_busy, None),
        ("captures-reading", UiState::at(reading), None),
        ("captures-empty", UiState::at(Screen::Captures { list: Vec::new(), cursor: 0 }), None),
        (
            "captures",
            UiState::at(Screen::Captures { list: capture_rows(20), cursor: CAPTURES_FIRST + 2 }),
            None,
        ),
        (
            "captures-delete-rows",
            UiState::at(Screen::Captures { list: capture_rows(20), cursor: CAPTURES_DELETE_BOTH }),
            None,
        ),
        ("captures-deleted", deleted, None),
        ("captures-delete-failed", delete_failed, None),
        (
            "captures-scrolled",
            UiState::at(Screen::Captures { list: capture_rows(20), cursor: CAPTURES_FIRST + 18 }),
            None,
        ),
        (
            "capture-actions",
            UiState::at(Screen::CaptureActions { list: capture_rows(3), at: 1, cursor: 0 }),
            None,
        ),
        (
            "capture-actions-map",
            UiState::at(Screen::CaptureActions {
                list: capture_rows(3),
                at: 1,
                cursor: ACTION_MAP,
            }),
            None,
        ),
        ("captures-upload-busy", captures_busy, None),
        ("menu-upload-ended", menu_upload_ended, Some(&fleet)),
        ("capture-actions-upload-busy", actions_busy, None),
        ("capture-actions-not-deleted", not_deleted, None),
        ("delete-one", confirm_delete(capture_rows(3), Deleting::One(1), 0), None),
        ("delete-one-exported", confirm_delete(exported_rows.clone(), Deleting::One(1), 0), None),
        ("delete-one-exported-both", confirm_delete(exported_rows, Deleting::One(1), 1), None),
        ("delete-dbs", confirm_delete(capture_rows(20), Deleting::Dbs, 0), None),
        ("delete-exports", confirm_delete(capture_rows(20), Deleting::Exports, 0), None),
        ("delete-both", confirm_delete(capture_rows(20), Deleting::DbsAndExports, 0), None),
        (
            "upload-working",
            upload(page(
                "Preparing",
                PageStage::Working,
                &[("preparing the upload...", Tone::Text)],
            )),
            None,
        ),
        ("upload-confirm", upload(confirm_page), None),
        ("upload-confirm-one-sent", upload(confirm_one_page), None),
        ("upload-running", upload(running_page), None),
        ("upload-sending", upload(sending_page), None),
        ("upload-sending-single", upload(single_page), None),
        ("upload-sending-answer", upload(answer_page), None),
        ("upload-sending-remaining", upload(remaining_page), None),
        ("upload-stop-confirm", stop_confirm, None),
        ("upload-stop-confirm-one", stop_confirm_one, None),
        ("upload-stopping", upload(stopping_page), None),
        ("upload-ended", upload(ended_page), None),
        ("upload-failed", upload(failed_page), None),
        (
            "exporting",
            UiState::at(Screen::Exported {
                page: page("Exporting", PageStage::Working, &[("exporting...", Tone::Text)]),
                scroll: 0,
                list: capture_rows(3),
                at: 1,
            }),
            None,
        ),
        (
            "exported",
            UiState::at(Screen::Exported {
                page: exported,
                scroll: 0,
                list: capture_rows(3),
                at: 1,
            }),
            None,
        ),
        (
            "export-failed",
            UiState::at(Screen::Exported {
                page: export_failed,
                scroll: 0,
                list: capture_rows(3),
                at: 1,
            }),
            None,
        ),
    ];
    for (name, mut ui, view) in shots {
        // As the loop does before every frame: a notice too long for Home's lines gets a page.
        let now = view.map(|view| view.now_ms);
        ui.page_notice(now, |link, text, tone| screen::home_notice_page(&fonts, link, text, tone));
        let frame = screen::draw(&ui, view, &fonts);
        paint(&mut pager, &frame, &fonts);
        let path = out.join(format!("{name}.png"));
        write_png(&path, &pager.frame())?;
        println!("{}", path.display());
    }
    // The Map, drawn with a trail of its own: live, following and moved off, and a finished
    // capture fitted.
    let trail = Projected::of(&drive(400), None);
    let here = World::of(DRIVE_END);
    let live = |zoom: u8, pans: &[Pan]| {
        let mut map = MapScreen::live(Some(here));
        map.camera.zoom = zoom;
        for &pan in pans {
            map.camera.pan(pan);
        }
        map
    };
    let shorter = Projected::of(&drive(150), None);
    let mut saved = MapScreen::saved(capture_rows(3), 1);
    saved.camera = Camera::fit(shorter.extent().ok_or("a drive")?);
    let at_rest = Projected::of(&parked(20), None);
    let mut saved_parked = MapScreen::saved(capture_rows(3), 1);
    saved_parked.camera = Camera::fit(at_rest.extent().ok_or("a parked trail")?);
    let none = Projected::default();
    let mut unreadable = MapScreen::saved(capture_rows(3), 2);
    unreadable.read = Some(Outcome::Unreadable);
    let mut home_map = MapScreen::home();
    home_map.of = MapOf::Home(Seen::Found);
    home_map.here = Some(World::of(DRIVE_END));
    home_map.camera.center = World::of(DRIVE_END);
    let maps = [
        ("map-live", live(12, &[]), &trail),
        ("map-live-z9", live(9, &[]), &trail),
        ("map-live-z14", live(14, &[]), &trail),
        ("map-live-moved", live(12, &[Pan::Left, Pan::Up]), &trail),
        ("map-no-position", MapScreen::live(None), &none),
        ("map-capture", saved, &shorter),
        ("map-capture-parked", saved_parked, &at_rest),
        ("map-capture-unreadable", unreadable, &none),
        // Home's map draws no trail, whatever the last map left.
        ("map-home-no-receiver", MapScreen::home(), &trail),
        ("map-home", home_map, &trail),
    ];
    for (name, map, trail) in maps {
        let frame =
            screen::draw_map(&map, None, trail, &Overlay::new(), &Streets::new(false), &fonts);
        paint(&mut pager, &frame, &fonts);
        let path = out.join(format!("{name}.png"));
        write_png(&path, &pager.frame())?;
        println!("{}", path.display());
    }
    // Save for offline: its page idle, running, ended, and with nothing to keep, then the Map's
    // line while a keep runs and once it ends.
    let keep_page = |survey| {
        let map = live(12, &[]);
        let center = map.camera.center;
        UiState::at(Screen::Keep(Box::new(KeepPage { map, center, survey })))
    };
    // Areas kept around synthetic places: one here, the others hundreds of kilometers off.
    let at = live(12, &[]).camera.center;
    let somewhere = |lat: f64, lon: f64| World::of(TrailPoint { lat, lon });
    let area = |id: u64, center: World, days: u64, (tiles, bytes): (u32, u64)| {
        let age = Duration::from_secs(days * 86_400);
        let kept_unix = 1_800_000_000 - i64::try_from(age.as_secs()).unwrap_or(0);
        keep::AreaNow { id, tiles, bytes, age, kept_unix, meters: 80_000, center }
    };
    let elsewhere = vec![area(1, somewhere(10.0, 20.0), 3, (2_480, 31_200_000))];
    let survey = keep::Survey {
        keyed: true,
        requests: Some(12),
        areas: elsewhere,
        free: None,
        fetch: Some(412),
        unkept: Some(412),
    };
    let three = vec![
        area(2, at, 3, (2_475, 31_200_000)),
        area(1, somewhere(10.0, 20.0), 10, (900, 12_000_000)),
        area(3, somewhere(-20.0, 40.0), 20, (3_000, 50_000_000)),
    ];
    let five: Vec<keep::AreaNow> = (1..=5_u64)
        .map(|id| {
            let lat = 10.0 * f64::from(u8::try_from(id).unwrap_or(0));
            area(id, somewhere(lat, 20.0), 10 + id, (2_000 + 100 * id as u32, 25_000_000))
        })
        .collect();
    let surveyed = Some(survey.clone());
    let running = keep::Progress { part: keep::Part::Streets, on: 340, of: 2_480 };
    let mut keep_running = keep_page(surveyed.clone());
    keep_running.keep_progress(running);
    let mut keep_ended = keep_page(surveyed.clone());
    keep_ended.keep_started(keep_ended_center(&keep_ended), running);
    keep_ended.keep_ended(keep::End::Kept { tiles: Some(816), territories: true }, 0);
    let mut keep_nothing = keep_page(Some(keep::Survey {
        keyed: false,
        requests: None,
        areas: Vec::new(),
        free: None,
        fetch: None,
        unkept: None,
    }));
    keep_nothing.pager_streets = false;
    // Every line at its widest: 5 full areas kept 999 days ago, the widest radius and a refusal.
    let worst_areas: Vec<keep::AreaNow> = (1..=5_u64)
        .map(|id| keep::AreaNow {
            meters: 400_000,
            ..area(id, somewhere(-40.0, 140.0), 999, (keep::TILE_CAP, keep::BYTE_CAP))
        })
        .collect();
    let worst_survey = keep::Survey {
        keyed: false,
        requests: None,
        areas: worst_areas.clone(),
        free: None,
        fetch: Some(1_458),
        unkept: Some(1_458),
    };
    let mut keep_worst = keep_page(Some(worst_survey));
    keep_worst.pager_keep_radius = PagerKeepRadius::Large;
    keep_worst.keep_started(keep_ended_center(&keep_worst), running);
    keep_worst.keep_ended(keep::End::Refused(keep::Site::Streets), 0);
    let up_to_date = keep::Survey {
        requests: Some(0),
        areas: three.clone(),
        fetch: Some(0),
        unkept: Some(0),
        ..survey.clone()
    };
    let near =
        keep::Survey { areas: three.clone(), fetch: Some(12), unkept: Some(412), ..survey.clone() };
    let oldest = keep::Survey { areas: five.clone(), ..survey.clone() };
    let no_room = keep::Survey { free: Some(280_400_000), ..survey.clone() };
    // Saved areas: reading, none, three, five scrolled to the last, a removal's confirm, and a keep
    // running.
    let areas_page = |list: Option<Vec<keep::AreaNow>>, cursor: usize, confirming: bool| {
        let areas = list.clone().unwrap_or_default();
        let page = keep_page(Some(keep::Survey { areas, ..survey.clone() }));
        let Screen::Keep(keep) = page.screen else { unreachable!("a Keep page") };
        UiState::at(Screen::KeptAreas(Box::new(KeptAreasPage {
            keep: *keep,
            list,
            cursor,
            confirming,
        })))
    };
    let mut areas_keeping = areas_page(Some(three.clone()), 0, false);
    areas_keeping.keep_progress(running);
    let keeps = [
        ("keep-worst", keep_worst),
        ("keep-up-to-date", keep_page(Some(up_to_date))),
        ("keep-idle", keep_page(surveyed)),
        ("keep-replaces-near", keep_page(Some(near))),
        ("keep-replaces-oldest", keep_page(Some(oldest))),
        ("keep-no-room", keep_page(Some(no_room))),
        ("keep-running", keep_running),
        ("keep-ended", keep_ended),
        ("keep-nothing", keep_nothing),
        ("kept-areas-reading", areas_page(None, 0, false)),
        ("kept-areas-none", areas_page(Some(Vec::new()), 0, false)),
        ("kept-areas-three", areas_page(Some(three.clone()), 1, false)),
        ("kept-areas-five", areas_page(Some(five), 4, false)),
        ("kept-areas-worst", areas_page(Some(worst_areas), 0, false)),
        ("kept-areas-confirm", areas_page(Some(three), 1, true)),
        ("kept-areas-keeping", areas_keeping),
    ];
    for (name, ui) in keeps {
        paint(&mut pager, &screen::draw(&ui, None, &fonts), &fonts);
        let path = out.join(format!("{name}.png"));
        write_png(&path, &pager.frame())?;
        println!("{}", path.display());
    }
    let lines = [
        ("map-keeping", wording::keep_progress(running)),
        (
            "map-kept",
            wording::keep_ended(keep::End::Kept { tiles: Some(2_480), territories: true }),
        ),
    ];
    for (name, line) in lines {
        let layers = (&Overlay::new(), &Streets::new(false));
        let trim = (&mut StreetTrim::default(), Some(line.as_str()));
        let frame = screen::draw_map_with(&live(12, &[]), None, &trail, layers, trim, &fonts);
        paint(&mut pager, &frame, &fonts);
        let path = out.join(format!("{name}.png"));
        write_png(&path, &pager.frame())?;
        println!("{}", path.display());
    }
    // The Map over a synthetic territory cache: each look by zoom, then the over-cap and offline
    // lines.
    let caches = tempfile::tempdir()?;
    let held = caches.path().join("held.db");
    write_territories(&held, &territory_cells(), TERRITORIES_FETCHED);
    let dense = caches.path().join("dense.db");
    write_territories(&dense, &dense_cells(), TERRITORIES_FETCHED);
    let offline = |zoom: u8| {
        let map = live(zoom, &[]);
        let mut overlay = overlay_read(&held, &map.camera);
        let now = std::time::Instant::now();
        if overlay.due(now).is_some() {
            let error = SiteError::Unreached {
                url: "https://example.invalid/api/member-territories".to_owned(),
                error: POISON.to_owned(),
            };
            overlay.fetched(Fetch::Failed(FetchError::Site(error)), now);
        }
        (map, overlay)
    };
    let shown = |zoom: u8, cache: &Path| {
        let map = live(zoom, &[]);
        let overlay = overlay_read(cache, &map.camera);
        (map, overlay)
    };
    let territory_maps = [
        ("map-territories-z9", shown(9, &held)),
        ("map-territories-z11", shown(11, &held)),
        ("map-territories-z13", shown(13, &held)),
        ("map-territories-over-cap", shown(9, &dense)),
        ("map-territories-offline", offline(11)),
    ];
    for (name, (map, overlay)) in territory_maps {
        let frame = screen::draw_map(&map, None, &trail, &overlay, &Streets::new(false), &fonts);
        paint(&mut pager, &frame, &fonts);
        let path = out.join(format!("{name}.png"));
        write_png(&path, &pager.frame())?;
        println!("{}", path.display());
    }
    // The Map over synthetic street tiles, with the territories and without, and a dense city's
    // tiles, at each zoom. Each prints its frame's item count.
    let tiles = tempfile::tempdir()?;
    let street_maps = ZOOMS.flat_map(|zoom| {
        [("streets", true, false), ("streets-only", false, false), ("streets-dense", true, true)]
            .map(|(name, territories, dense)| (zoom, name, territories, dense))
    });
    for (zoom, name, territories, dense) in street_maps {
        let map = live(zoom, &[]);
        let dir = tiles.path().join(format!("{name}-{zoom}"));
        let streets = streets_read(&dir, &map.camera, dense);
        let overlay = if territories { overlay_read(&held, &map.camera) } else { Overlay::new() };
        let frame = screen::draw_map(&map, None, &trail, &overlay, &streets, &fonts);
        paint(&mut pager, &frame, &fonts);
        let path = out.join(format!("map-{name}-z{zoom}.png"));
        write_png(&path, &pager.frame())?;
        let counts = street_counts(&frame);
        let streets: usize = counts.iter().map(|&(_, n)| n).sum();
        println!("{} ({} items, {streets} of the streets)", path.display(), frame.items.len());
    }
    // The live map's stats bar: a Bluetooth capture with a solid fix over the streets and the
    // territories, then a Wi-Fi capture with the camera moved, so the top line sits under it.
    let mut stats = view(&with_sky(30));
    stats.fleet.scan = wartui_app::view::ScanShown::WifiBluetooth { node: Some("N7".to_owned()) };
    stats.totals.unique_wifi = 4_812;
    stats.totals.unique_bluetooth = 637;
    stats.host = wartui_app::view::HostView { battery_pct: Some(72), temp_mc: Some(41_000) };
    let mut wifi_only = stats.clone();
    wifi_only.fleet.scan = wartui_app::view::ScanShown::Wifi;
    wifi_only.scans_bluetooth = false;
    let stats_maps = [
        ("map-live-stats", live(12, &[]), &stats, true),
        ("map-live-stats-wifi-only", live(12, &[]), &wifi_only, true),
        ("map-live-stats-wifi-only-moved", live(12, &[Pan::Left, Pan::Up]), &wifi_only, false),
    ];
    for (name, map, shown, layers) in stats_maps {
        let dir = tiles.path().join(name);
        let streets =
            if layers { streets_read(&dir, &map.camera, false) } else { Streets::new(false) };
        let overlay = if layers { overlay_read(&held, &map.camera) } else { Overlay::new() };
        let frame = screen::draw_map(&map, Some(shown), &trail, &overlay, &streets, &fonts);
        paint(&mut pager, &frame, &fonts);
        let path = out.join(format!("{name}.png"));
        write_png(&path, &pager.frame())?;
        println!("{}", path.display());
    }
    // The Map over real tiles a bench saved, when `WARTUI_REAL_TILES` or `WARTUI_CITY_TILES` names
    // their directory: at each zoom whose tiles it holds, on the middle of its zoom-12 tiles. They
    // stay outside the repository; see `common::streets::real_tiles`.
    for (var, name) in [("WARTUI_REAL_TILES", "real"), ("WARTUI_CITY_TILES", "real-city")] {
        let Some((source, held)) = real_tiles(var) else { continue };
        for zoom in ZOOMS {
            let z = wartui_pager::map::street_zoom(zoom);
            let Some(center) = real_middle(&held, 12).or_else(|| real_middle(&held, z)) else {
                continue;
            };
            let mut map = MapScreen::live(Some(center));
            map.camera.zoom = zoom;
            let copy = tiles.path().join(format!("{name}-{zoom}"));
            let streets = real_read(&source, &copy, &map.camera);
            let frame = screen::draw_map(
                &map,
                None,
                &Projected::default(),
                &Overlay::new(),
                &streets,
                &fonts,
            );
            paint(&mut pager, &frame, &fonts);
            let path = out.join(format!("{name}-z{zoom}.png"));
            write_png(&path, &pager.frame())?;
            let counts = street_counts(&frame);
            let streets: usize = counts.iter().map(|&(_, n)| n).sum();
            let each: Vec<String> = counts.iter().map(|(kind, n)| format!("{kind} {n}")).collect();
            println!(
                "{} ({} items, {streets} of the streets: {})",
                path.display(),
                frame.items.len(),
                each.join(", ")
            );
        }
    }
    Ok(())
}

/// The streets' items in `frame` by what they draw: the water's spans, then each line color's.
/// White is the scale bar's too, which is fills alone.
fn street_counts(frame: &screen::Frame) -> [(&'static str, usize); 6] {
    let lines = [
        ("waterway", palette::WATERWAY),
        ("rail", palette::RAIL),
        ("minor", palette::MINOR_ROAD),
        ("major", palette::MAJOR_ROAD),
        ("motorway", palette::MOTORWAY),
    ];
    let water = frame
        .items
        .iter()
        .filter(|item| matches!(item, Item::Fill { color, .. } if *color == palette::WATER))
        .count();
    let mut counts = [("water", water); 6];
    for (i, (kind, color)) in lines.into_iter().enumerate() {
        let n = frame
            .items
            .iter()
            .filter(|item| matches!(item, Item::Line { color: c, .. } if *c == color))
            .count();
        counts[i + 1] = (kind, n);
    }
    counts
}

/// `frame`, logical RGB565 row-major, as an 8-bit RGB PNG at `path`.
fn write_png(path: &Path, frame: &[u16]) -> Result<(), Box<dyn std::error::Error>> {
    let rgb: Vec<u8> = frame
        .iter()
        .flat_map(|&px| {
            let (r, g, b) = ((px >> 11) & 0x1F, (px >> 5) & 0x3F, px & 0x1F);
            // Each channel widened to eight bits, its top bits repeated into the bottom.
            [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)].map(|c| c as u8)
        })
        .collect();
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        u32::try_from(WIDTH)?,
        u32::try_from(HEIGHT)?,
    );
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

/// The GPS screen with the receiver's rate at `rate`.
fn rated(rate: RateShown) -> UiState {
    let mut ui = UiState::at(Screen::Gps);
    ui.rate = Some(rate);
    ui
}

/// The center of the Keep page `ui` shows.
fn keep_ended_center(ui: &UiState) -> wartui_pager::map::World {
    let Screen::Keep(page) = &ui.screen else { panic!("a Keep page") };
    page.center
}
