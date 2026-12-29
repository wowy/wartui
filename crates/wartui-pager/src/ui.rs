//! Which screen is up, and what a button does there: a pure state machine, so every move is tested
//! without a Pager. What reaches the capture goes out as an [`Effect`], which the loop and
//! `crate::steer` carry out.
//!
//! The d-pad moves, A picks and B backs out. POWER does nothing: the firmware owns it. A node is
//! named by its slot's byte (`SlotShown::index`) rather than its place in `View::nodes`, so the
//! selection stays on the node it was on whatever the snapshot's order.
//!
//! | Screen | A | B |
//! |---|---|---|
//! | Home | the item under the cursor | nothing: Exit is an item |
//! | Home "Link" | the next of USB, Bluetooth and None, as right does; left goes back; saved as the cursor moves off | nothing |
//! | Home "Pair device" | get the adapter ready, then pair | nothing |
//! | Home "Start" | start, in the scan mode it shows; left and right change the mode; with Link on None and a source it needs off, Home says which | nothing |
//! | Home "Map" | get the Pager ready, then the map of the position, from a GPS receiver on the USB-A port | nothing |
//! | Home "Captures" | open the captures, the cursor on the first row | nothing |
//! | Home "Settings" | open the Pager's own settings, with no capture | nothing |
//! | Home "Exit" | exit; with an upload sending, ask first | nothing |
//! | Exit confirm | exit, cutting the upload off | Home, on Exit, the upload going on |
//! | Home's notice, on a page of its own | Home, on the same item, the notice read | as A |
//! | Readying the Bluetooth adapter, or the Pager for a USB capture, one with no device or the Map | nothing | Home, with what was taken given back |
//! | Pairing | nothing | Home, the pairing given up and the adapter given back |
//! | Pairing, ended | Home, the adapter given back | Home, the adapter given back |
//! | Pairing, ended with the pairing perhaps forgotten by the device | forget it here too and pair again | Home, the adapter given back |
//! | Returning the Bluetooth adapter, or the Pager's settings | nothing | nothing |
//! | Connecting | nothing | Home, with the link closed |
//! | Refused | nothing | Home |
//! | Fleet | the selected node | the capture menu |
//! | Fleet, waiting for a fix | start without a fix | the capture menu |
//! | Node | ask to power-cycle it | the fleet |
//! | Power-cycle confirm | power-cycle | the node, not power-cycled |
//! | Capture menu | the item under the cursor | the fleet |
//! | GPS | nothing | the capture menu |
//! | Map, live | tapped: follow the position again; held: keep for offline | the capture menu, on Map |
//! | Map, a finished capture | tapped: fit its whole trail; held: keep for offline | the capture's actions, on Map |
//! | Map, from Home | tapped: follow the position again; held: keep for offline | Home, on Map, once the receiver is let go and the Pager's settings given back |
//! | Save for offline | once its read is in, keep around the map's center; while a keep runs, cancel it; once one for its area ended kept, or all is up to date, ok: the Map; right: Saved areas | the Map, its camera as it was, with any trail report since |
//! | Saved areas | ask to remove the area picked; up and down pick; nothing while a keep runs | Save for offline, read again |
//! | Saved areas, remove confirm | remove it, then the list read again | the list, nothing removed |
//! | Settings | apply, then the menu | the menu, nothing applied |
//! | Settings, from Home | save, then Home | Home, nothing applied |
//! | Settings, from Home, on "Open-source licenses" | open the licenses page, once the loop has read it | Home, nothing applied |
//! | Licenses | Settings, as edited, on the same row | as A |
//! | Faults and notes | nothing | the capture menu |
//! | Stop confirm | stop | the capture menu |
//! | Stopping | nothing | nothing |
//! | Stopping the upload | nothing | nothing |
//! | Summary | upload this capture; with an upload in progress, say so, then show it | Home |
//! | Reading the captures | nothing | Home, the read dropped |
//! | Captures | row 0: upload every capture not yet uploaded, or with an upload in progress, say so, then show it; rows 1 to 3: a delete; else the capture's actions | Home |
//! | Captures "Delete DBs" | ask to delete every capture; with none, say so | Home |
//! | Captures "Delete exports", "Delete all DBs + exports" | ask to delete | Home |
//! | Capture actions | Upload, Export, Map, or ask to Delete; Upload with an upload in progress, say so, then show it | the captures, on the same row |
//! | Delete confirm | delete, then the captures reread | where it was asked from, saying `not deleted` |
//! | Delete confirm, a capture with an export | as the item says: the DB only, or the DB and its export | the capture's actions, saying `not deleted` |
//! | Upload, working | nothing | cancel it, and back |
//! | Upload, confirm | send | cancel it, back, saying `not uploaded` |
//! | Upload, sending | ask to stop it, while a capture remains after the one being sent | back; the upload goes on |
//! | Upload, sending, stop confirm | stop it after the capture it is on, and the sending page | the sending page, nothing stopped |
//! | Upload, ended | back, the captures reread when it was asked from them; nothing when it took a stop confirm's place | back, likewise |
//! | Exporting | nothing | nothing |
//! | Exported | the captures, on the same row | the captures, on the same row |
//!
//! "Back" is where the upload was asked from: the captures list or the Summary, as it
//! was ([`Back`]). A press that asks the loop for work ([`Effect::Upload`],
//! [`Effect::Export`], [`Effect::OpenCaptures`], [`Effect::Delete`]) leaves the screen for the loop
//! to fill: [`UiState::read_captures`], [`UiState::upload_page`] and [`UiState::exported`]. An
//! upload's screen is up from the press, so the loop only replaces its page.
//!
//! **An upload can run with its page closed**: B on the sending page only leaves it, and a
//! capture can start meanwhile. No other upload does
//! ([`UiState::upload_busy`]). A on an upload item brings its screen back, saying another is in
//! progress, since its page put up at once would read as the one picked being sent. A while that
//! notice is up ([`NoticeKind::UploadBusy`]) answers it and shows the page.
//!
//! **Only the stop confirm stops an upload** ([`StopConfirm`]). It is a state of the upload's
//! screen, so each new page reaches it: its count follows, and once no capture remains the page
//! takes its place. An A meant for it then does nothing, on the ended page too, which it would
//! leave unread.
//!
//! **Exit asks while an upload sends** ([`UiState::exits`]), since the app's end cuts the send off
//! and its page may be closed. The loop knows what the upload does, so the state asks it by
//! [`Effect::Quit`] and is told the upload's stage. The confirm follows the upload's pages as the
//! stop confirm does, and once the upload ends Home takes its place, saying how it ended. A stop
//! signal never asks.
//!
//! **The captures are read off the loop** (`crate::captures::spawn_read`). Opening them, and a
//! delete once done, puts the reading screen up at once ([`Screen::ReadingCaptures`]), and the list
//! replaces it when [`UiState::captures_read`] gets the read. Each read takes the next ticket and
//! the state keeps the latest, so a read overtaken by another, or for a screen the operator has
//! left with B, changes nothing. An upload's end makes every list read before it
//! stale, for each site's new last upload. The loop asks after each event whether to read again
//! ([`UiState::refresh_captures`]), which is once Captures is up: at once, or on the way back from a
//! screen that holds the list, such as a capture's actions, a delete's confirm or its map. It shows
//! no reading screen: the list, its cursor and the notice stay until the read is in, and stay as
//! they are if it fails. An end on the reading screen asks for another read, since the one under way
//! may have missed it. A delete's line and an upload's end said while reading are both kept, joined,
//! and reach Home if B leaves the reading screen first.
//!
//! **Home's rows depend on the link**: "Pair device" is there only over Bluetooth ([`home_items`]).
//! The cursor is the item itself, so a row that appears above it moves nothing. It starts on Start,
//! below the link, so one A starts a capture.
//!
//! **A capture with no device is Home's pick, [`HomeLink::None`]**, a type of the Pager's own:
//! `wartui_app::settings::Link` is `[device] link`, which `wartui run` reads too, and it needs a
//! device. Nothing connects for one, and a start can be refused before anything is borrowed. So A
//! on Start leaves Home up for the loop, which says what is missing or goes on to Readying, and
//! Connecting never shows.
//!
//! **A link is saved as the cursor leaves its row** ([`Effect::SaveLink`]), never on a step. The way
//! to None can pass Bluetooth, and None leaves `[device] link` as it was, so a save on each step
//! would leave `wartui run` a link nobody picked. Down is the one way off the row: a notice's page
//! comes back to it.
//!
//! **Start's scan mode is the app's alone** ([`UiState::scan_bluetooth`]). Left and right change
//! it; A starts and never changes it, so one A from a fresh Home starts a WiFi capture. The device
//! keeps no scan mode and `wartui.toml` holds none, so the mode holds while the app runs and each
//! launch opens on WiFi.
//!
//! On Settings, up and down move between rows and left and right step the row, as
//! `wartui_app::settings::form::Form::step` does. The first [`OWN_ROWS`] rows, `screen`,
//! `territories`, `streets`, `map refresh`, `offline radius`, `saved streets`, `Pager Wi-Fi` and
//! `Pager Bluetooth`, are the Pager's alone and so are no rows of the shared form: the screen holds
//! their edited values. [`UiState::pager_screen`], [`UiState::pager_territories`],
//! [`UiState::pager_streets`], [`UiState::pager_map_refresh`], [`UiState::pager_keep_radius`] and
//! [`UiState::pager_saved_streets`] hold the ones in force, which `crate::steer` moves once an
//! apply goes through; a Map reads `territories` as it opens, the loop follows `streets` and
//! `saved streets` at once and paces a Map's redraws by `map refresh` (`crate::pace`), and the
//! next keep for offline reads `offline radius`. `Pager Wi-Fi` and `Pager Bluetooth` are in force
//! from the next capture's start, which reads them from the saved settings.
//!
//! **A notice too long for Home's lines opens as a page of its own** ([`Screen::HomeNotice`]), so
//! its remedy is read rather than cut with `...`. Home holds 7 items over Bluetooth, which leave a
//! notice two lines, and 6 over USB or with no device, which leave it three. Whether it fits
//! depends on the font's widths, which this module has none of, so the loop asks before every frame
//! it draws: [`UiState::page_notice`] takes the page `crate::screen::home_notice_page` lays out, or
//! none when Home's lines hold the notice. The page takes the notice, so A or B returns to a Home
//! with none, on the item it was on. Up and down scroll it a line at a time, as an upload's page
//! does.
//!
//! **Home's Settings opens only the Pager's own rows** ([`settings_rows`]), since every other row
//! needs a connected device, then a last row, "Open-source licenses", which a capture's Settings
//! lacks. Both screens step a row with the same code. A from Home asks the loop to save the Pager's
//! own rows ([`Effect::SaveOwnSettings`]): with no device to tell, `crate::steer::save_own` saves
//! them and puts all but `Pager Wi-Fi` and `Pager Bluetooth` in force, by the rules an apply
//! follows.
//!
//! **A on the licenses row asks the loop to read the payload's licenses file**
//! ([`Effect::OpenLicenses`]) and leaves Settings up. The loop reads it at once and hands the page
//! to [`UiState::licenses`], which puts [`Screen::Licenses`] up only while that Settings is, on
//! that row: a page that arrives for a screen since left changes nothing, and no placeholder page
//! is ever drawn. The page holds the Settings screen as edited, so A or B returns to it with no
//! edit lost. Up and down scroll a line, as an upload's page does; left and right a screenful,
//! [`PAGE_ROWS`] lines, since the file runs to thousands.
//!
//! The GPS screen asks the session for the receiver's sky as it opens and stops asking as it closes
//! ([`Effect::ShowSky`]), as the terminal's GPS modal does.
//!
//! **The Map acts on releases and on time as well as presses** ([`UiState::on_input`],
//! [`UiState::on_tick`]); every other screen acts on a press alone. Left and right pan on the
//! press. Up and down start a hold: released before [`HOLD_MS`] it pans, and reaching it zooms one
//! step, up closer and down farther, then again every [`ZOOM_REPEAT_MS`] while held, kept inside
//! `crate::map::ZOOMS`. A release after a zoom does nothing. Times are the input's own, in
//! milliseconds, so a test drives a hold with no clock, and the loop asks [`UiState::hold_due`]
//! when to call `on_tick`. A hold ends at its release, at any other press, which means its release
//! was lost, and whenever the Map is not up: `on_tick` and `hold_due` see no hold off the Map, so a
//! screen the loop puts up in its place leaves none running.
//!
//! **A acts on its release on the Map**, so a tap and a hold can differ. Released before
//! [`KEEP_HOLD_MS`] it re-centers; held that long it opens Save for offline ([`Screen::Keep`])
//! around the map's center, wherever it is panned, and its release does nothing. A map with no
//! center yet, such as Home's before a fix, says on its bottom line that there is no position, so
//! nothing to save.
//!
//! **The Keep page acts only on what it knows.** The loop reads what a keep takes, the key
//! included, on a blocking thread, and tags the read with the page's generation, one more on each
//! opening ([`UiState::surveyed`]): a read for a page since closed is dropped. Until its read is
//! in, A starts nothing, since a keep started then would leave the territories out. A keep's end
//! belongs to its center and radius ([`UiState::page_end`]): a page for another area shows a
//! running keep's progress, then offers its own keep. The page returns to its Map, the camera as it
//! was and with any trail report that came meanwhile, on B, and on A once it shows a keep that
//! ended kept or at the byte cap, or a kept area already up to date ([`UiState::keep_done`]): a
//! keep would fetch nothing new. A page opened afresh offers a keep again. With the free space
//! known and short of a keep's (`crate::keep::ROOM_NEEDED`), A starts no keep of the streets.
//!
//! **Saved areas lists the areas, newest first**, from right on the d-pad ([`Screen::KeptAreas`]).
//! It reads them as it opens, whatever the Keep page read, since that page's read may not be in
//! yet: until the loop hands them over ([`UiState::kept_areas`]) it says it is reading, and A does
//! nothing. The loop awaits that read before the next button, so no generation tags it. A removal
//! asks first, as a capture's delete does, and is refused while a keep runs: the keep may be
//! filling or replacing the area. The loop removes it and reads the areas again, and B returns to a
//! Keep page that reads afresh, so what it says a keep does counts the areas left.
//!
//! A keep runs whatever the screen (`crate::keep`): the loop hands its start, its progress and its
//! end to the state ([`UiState::keep_started`], [`UiState::keep_progress`],
//! [`UiState::keep_ended`]), and the Map's bottom line shows the progress, then how it ended for
//! [`NOTICE_MS`] or until the next pan or zoom. [`UiState::hold_due`] covers that line's end too, so
//! the loop draws the Map again as it goes.
//!
//! The Map's camera follows what A asks for (`crate::map`). The loop hands the Map the position and
//! the trail's extent as they change ([`UiState::locate`], [`UiState::bound`]), so the camera stays
//! pure. It hands the Map the trail it shows, by the follower's number, and what each read came to
//! ([`UiState::reading`], [`UiState::followed`]), so a capture that cannot be read or holds no
//! position says so. Map on Home has no capture and no trail: the loop hands it what the receiver
//! on the USB-A port reports instead ([`UiState::heard`]).
//!
//! **A zoom keeps following.** Only a pan leaves the position. A finished capture follows by
//! fitting its whole trail, which the next read would put back over a zoom, so there a zoom stops
//! following too.
//!
//! **A notice is said once and fades.** It takes a capture screen's bottom line for
//! [`NOTICE_MS`] by the view's clock, or until another replaces it. One said with no view, on Home
//! or Connecting, stays until replaced. A capture's stop drops what the capture screens said
//! ([`UiState::stopped`]), so a notice on the Summary is an upload's, `not uploaded`, one
//! in progress or how one ended, and A or B clears it. On Captures and a capture's actions, A or
//! B clears it, since either leaves the screen; moving the cursor does not, so `upload: WiGLE
//! failed` stays to be read. How an upload ended also goes along on the way back to Captures, from
//! a capture's actions, a delete's confirm or an export's page, which shows no notice of its own.
//!
//! **A delete asks first, and its cursor starts on the lesser delete.** A capture with an export
//! asks whether the export goes too, on "Delete DB only", so a quick A never takes it. The two
//! deletes of every export take each one in the loot, an earlier scan's whose capture is gone
//! included, since the list knows only the exports of the captures it shows.

use std::path::PathBuf;

use pagerctl::{Buttons, EventKind};
use wartui_app::capture::{CaptureRow, Exports};
use wartui_app::follow::{Outcome, Report};
use wartui_app::ops::{PairFailure, PairStep, Paired};
use wartui_app::settings::form::{Form, Row};
use wartui_app::settings::{
    Config, Link, PagerKeepRadius, PagerMapRefresh, PagerSavedStreets, PagerScreen, PagerWifiMode,
};
use wartui_app::view::{PowerCycle, RateShown, View, receiver_rate};
use wartui_bridge::ble::Advertiser;
use wartui_core::engine::{NO_CARRIER, Snapshot, power_cycled_text};
use wartui_core::gps::{Gps, GpsStatus};
use wartui_core::record::HostLink;
use wartui_core::store::UploadSite;
use wartui_core::trail::TrailPoint;
use wartui_proto::bus::Slot;

use crate::capture::Summary;
use crate::keep::{AreaNow, End, Progress, Survey};
use crate::map::{Camera, Extent, LIVE_ZOOM, Pan, World};
use crate::wording;

/// What the screens that take and give back name: what the Pager lends wartui.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Borrow {
    /// Its Bluetooth adapter, for a pairing or a Bluetooth capture.
    Bluetooth,
    /// Its settings alone, `pineapd`'s, for a USB capture or one with no device, or whatever an
    /// earlier run left.
    Settings,
}

/// What Home's Link shows: how the next capture reaches a device, or that it has none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HomeLink {
    /// A device on the USB-A port.
    #[default]
    Usb,
    /// A device over the Pager's Bluetooth.
    Bluetooth,
    /// No device: the Pager's own radios alone (`docs/sources.md` § "A capture with no device").
    None,
}

impl HomeLink {
    /// Every value, in the order Home steps through them.
    pub const ALL: [Self; 3] = [Self::Usb, Self::Bluetooth, Self::None];

    /// The one `saved` holds: none with `[pager] device` off, else `[device] link`.
    #[must_use]
    pub fn saved(saved: &Config) -> Self {
        if saved.pager.device() { saved.bridge.link.unwrap_or_default().into() } else { Self::None }
    }

    /// The link to a device, or `None` with no device.
    #[must_use]
    pub const fn link(self) -> Option<Link> {
        match self {
            Self::Usb => Some(Link::Usb),
            Self::Bluetooth => Some(Link::Bluetooth),
            Self::None => None,
        }
    }

    /// The value before or, with `next`, after this one, wrapping past either end.
    fn step(self, next: bool) -> Self {
        let len = Self::ALL.len();
        let index = Self::ALL.iter().position(|&link| link == self).unwrap_or(0);
        Self::ALL[if next { index + 1 } else { index + len - 1 } % len]
    }
}

impl From<Link> for HomeLink {
    fn from(link: Link) -> Self {
        match link {
            Link::Usb => Self::Usb,
            Link::Bluetooth => Self::Bluetooth,
        }
    }
}

impl From<HomeLink> for HostLink {
    fn from(link: HomeLink) -> Self {
        match link {
            HomeLink::Usb => Self::Usb,
            HomeLink::Bluetooth => Self::Bluetooth,
            HomeLink::None => Self::None,
        }
    }
}

/// The screen that is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// At launch: pick the link, pair, start a capture, Wi-Fi only or with Bluetooth, open the
    /// captures, open the Pager's own settings, or exit.
    Home {
        /// The item under the cursor, one of [`home_items`].
        cursor: HomeItem,
    },
    /// Home's notice, too long for Home's lines, on a page of its own.
    HomeNotice {
        /// The notice, its text wrapped to the page's lines.
        page: Page,
        /// The first line shown, an index into the page's lines.
        scroll: usize,
        /// Home's cursor, which A or B returns to.
        cursor: HomeItem,
    },
    /// What a capture or a pairing borrows is being taken.
    Readying(Borrow),
    /// Pairing with the device over Bluetooth.
    Pairing(PairPage),
    /// What a capture or a pairing borrowed is being given back. The loop reads no buttons
    /// meanwhile.
    Returning(Borrow),
    /// Waiting for the device to announce itself.
    Connecting,
    /// The capture did not start.
    Refused {
        /// Why.
        why: String,
    },
    /// The capture's home: a cell per node.
    Fleet {
        /// The selected node's slot byte. A slot with no node selects the first present.
        selected: u8,
    },
    /// One node.
    Node {
        /// Its slot byte.
        index: u8,
    },
    /// Asking whether to power-cycle a node.
    PowerCycle {
        /// Its slot byte, for the Node screen it returns to.
        index: u8,
        /// Its slot.
        slot: Slot,
        /// Its label on the board.
        label: String,
    },
    /// The capture menu.
    Menu {
        /// The item under the cursor, an index into [`MENU`].
        cursor: usize,
    },
    /// The receiver and its sky.
    Gps,
    /// A capture's trail on a map: the running one's, or a finished one's.
    Map(Box<MapScreen>),
    /// Save for offline, around the center of the map it was opened from.
    Keep(Box<KeepPage>),
    /// The areas kept for offline use, opened from Save for offline.
    KeptAreas(Box<KeptAreasPage>),
    /// The settings, as edited since they opened. Boxed, since a form is large.
    Settings {
        /// The `screen` row: what the Pager's screen does once applied.
        screen: PagerScreen,
        /// The `territories` row: whether the map shows WDGWars territories once applied.
        territories: bool,
        /// The `streets` row: whether the map draws streets once applied.
        streets: bool,
        /// The `map refresh` row: how often the map redraws, at most, as the position moves, once
        /// applied.
        map_refresh: PagerMapRefresh,
        /// The `saved streets` row: how much of the streets the map has shown stays saved once
        /// applied.
        saved_streets: PagerSavedStreets,
        /// The `offline radius` row: how far the next keep for offline reaches once applied.
        keep_radius: PagerKeepRadius,
        /// The `Pager Wi-Fi` row: what the next capture takes from the Pager's own Wi-Fi radio.
        wifi: PagerWifiMode,
        /// The `Pager Bluetooth` row: whether the Pager's own Bluetooth takes the next WiFi + BT
        /// capture's Bluetooth.
        bluetooth: bool,
        /// The rows every front end has, or `None` when opened from Home: then only the Pager's own
        /// rows show, since the rest need a connected device.
        form: Option<Box<Form>>,
        /// The row under the cursor, an index into [`settings_rows`].
        cursor: usize,
    },
    /// The open-source licenses, from Home's Settings.
    Licenses {
        /// The payload's licenses file, wrapped to the page's lines, or why it could not be read.
        page: Page,
        /// The first line shown, an index into the page's lines.
        scroll: usize,
        /// The Settings screen it was opened from, as edited, which A or B returns to.
        back: Box<Screen>,
    },
    /// Every fault, then every note.
    Faults {
        /// The first line shown, an index into the faults and then the notes.
        scroll: usize,
    },
    /// Asking whether to exit with an upload sending.
    ConfirmExit {
        /// How many captures after the one being sent the exit leaves unsent, as
        /// [`PageStage::Sending`] counts them.
        left: usize,
    },
    /// Asking whether to stop the capture.
    ConfirmStop,
    /// The capture is stopping: the loop no longer reads the buttons.
    Stopping,
    /// Exit waits for a canceled prepare to delete what it built: the loop no longer reads the
    /// buttons.
    StoppingUpload,
    /// What the stopped capture counted and wrote.
    Summary(Summary),
    /// The captures are being read, to show them ([`UiState::read_captures`]).
    ReadingCaptures {
        /// The row the list opens on, as [`Screen::Captures`] numbers them.
        cursor: usize,
        /// The read it waits for.
        ticket: u64,
        /// What a delete said, for the notice once the list is read.
        said: Option<String>,
    },
    /// The captures in the loot.
    Captures {
        /// Newest first.
        list: Vec<CaptureRow>,
        /// The row under the cursor: 0 is "Upload all new", 1 to 3 the deletes
        /// ([`CAPTURES_DELETE_DBS`] and on), `i + CAPTURES_FIRST` is `list[i]`.
        cursor: usize,
    },
    /// What to do with one capture.
    CaptureActions {
        /// The captures, kept to return to.
        list: Vec<CaptureRow>,
        /// The capture, an index into `list`.
        at: usize,
        /// The item under the cursor, an index into [`ACTIONS`].
        cursor: usize,
    },
    /// Asking whether to delete.
    ConfirmDelete {
        /// The captures, kept to return to.
        list: Vec<CaptureRow>,
        /// What it deletes.
        what: Deleting,
        /// On a [`Deleting::One`] whose capture has an export, "Delete DB only" (0) or "Delete DB
        /// and its export" (1); unused otherwise.
        cursor: usize,
    },
    /// An upload: preparing, asking, sending or done.
    Upload {
        /// What it shows now.
        page: Page,
        /// The first line shown, an index into the page's lines.
        scroll: usize,
        /// Where B or A returns to.
        back: Back,
        /// Whether it asks to stop the send.
        stop: StopConfirm,
    },
    /// An export running, then what it wrote or why it did not.
    Exported {
        /// What it shows.
        page: Page,
        /// The first line shown, an index into the page's lines.
        scroll: usize,
        /// The captures, kept to return to.
        list: Vec<CaptureRow>,
        /// The capture exported, an index into `list`.
        at: usize,
    },
}

/// What the Map shows, and where B returns to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapScreen {
    /// Where it looks.
    pub camera: Camera,
    /// Whose trail it shows.
    pub of: MapOf,
    /// The position on the live map, once one is known.
    pub here: Option<World>,
    /// The box the trail fills, once it is read.
    pub extent: Option<Extent>,
    /// The trail it shows, as the follower numbers it, once the loop has asked for one.
    pub epoch: Option<u32>,
    /// What the follower's last read of that trail came to.
    pub read: Option<Outcome>,
}

impl MapScreen {
    /// The running capture's map, following `here`, at [`LIVE_ZOOM`].
    #[must_use]
    pub fn live(here: Option<World>) -> Self {
        let camera = Camera { center: here.unwrap_or_default(), zoom: LIVE_ZOOM, following: true };
        Self { camera, of: MapOf::Live, here, extent: None, epoch: None, read: None }
    }

    /// `list[at]`'s map, fitting the whole trail once it is read.
    #[must_use]
    pub fn saved(list: Vec<CaptureRow>, at: usize) -> Self {
        let camera = Camera { center: World::default(), zoom: LIVE_ZOOM, following: true };
        let of = MapOf::Saved { list, at };
        Self { camera, of, here: None, extent: None, epoch: None, read: None }
    }

    /// Home's map, with no capture, following the position at [`LIVE_ZOOM`] once the receiver
    /// has one.
    #[must_use]
    pub fn home() -> Self {
        let camera = Camera { center: World::default(), zoom: LIVE_ZOOM, following: true };
        let of = MapOf::Home(Seen::Absent);
        Self { camera, of, here: None, extent: None, epoch: None, read: None }
    }

    /// The finished capture's file, or `None` on the live map and Home's.
    #[must_use]
    pub fn saved_path(&self) -> Option<&std::path::Path> {
        match &self.of {
            MapOf::Live | MapOf::Home(_) => None,
            MapOf::Saved { list, at } => list.get(*at).map(|row| row.path.as_path()),
        }
    }

    /// The position is `here`: kept, and a following camera moves onto it.
    fn place(&mut self, here: Option<World>) {
        if self.here == here {
            return;
        }
        self.here = here;
        if self.camera.following {
            self.follow();
        }
    }

    /// Put the camera where following asks: on `here` live and on Home, around the whole trail
    /// saved.
    fn follow(&mut self) {
        match self.of {
            MapOf::Live | MapOf::Home(_) => {
                if let Some(here) = self.here {
                    self.camera.center = here;
                }
            }
            MapOf::Saved { .. } => {
                if let Some(extent) = self.extent {
                    self.camera = Camera::fit(extent);
                }
            }
        }
    }
}

/// The Save for offline page: the map it returns to, the center it keeps around, and what the loop
/// read for it. Its `Debug` prints the survey alone: the center says where the operator is.
#[derive(Clone, PartialEq, Eq)]
pub struct KeepPage {
    /// The Map B returns to, its camera as it was.
    pub map: MapScreen,
    /// The center a keep reaches around: the map's, as it was opened.
    pub center: World,
    /// What the loop read for the page, once it has.
    pub survey: Option<Survey>,
}

impl std::fmt::Debug for KeepPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeepPage").field("survey", &self.survey).finish_non_exhaustive()
    }
}

/// The Saved areas page: the Keep page it returns to, the areas, the one picked, and whether it
/// asks to remove that one. Its `Debug` prints no center.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptAreasPage {
    /// The Keep page B returns to.
    pub keep: KeepPage,
    /// The areas, newest first, once the loop has read them.
    pub list: Option<Vec<AreaNow>>,
    /// The area picked, an index into `list`.
    pub cursor: usize,
    /// A asked to remove it: the next A removes it.
    pub confirming: bool,
}

/// What the Map's bottom line says for a while, until [`NOTICE_MS`] pass or the next pan or zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    /// A held A found no center to keep around.
    NoPosition,
    /// A keep ended so.
    Ended(End),
}

/// Whose trail the Map shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapOf {
    /// The running capture's.
    Live,
    /// A finished capture's, opened from its actions.
    Saved {
        /// The captures, kept to return to.
        list: Vec<CaptureRow>,
        /// The capture, an index into `list`.
        at: usize,
    },
    /// None: Home's map of the position alone, and what the receiver on the USB-A port reports.
    Home(Seen),
}

/// What Map on Home's receiver reports, for its top line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// No receiver is found on the USB-A port yet.
    Absent,
    /// A port was found and cannot be read.
    Unreadable,
    /// A receiver is read.
    Found,
}

impl Seen {
    /// What a receiver in `status` counts as.
    #[must_use]
    pub const fn of(status: &GpsStatus) -> Self {
        match status {
            GpsStatus::Connecting | GpsStatus::Scanning { .. } | GpsStatus::NoReceiver => {
                Self::Absent
            }
            GpsStatus::Failed(_) => Self::Unreadable,
            GpsStatus::Searching | GpsStatus::Fixed { .. } => Self::Found,
        }
    }
}

/// Up, down or A held on the Map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hold {
    /// [`Buttons::UP`], [`Buttons::DOWN`] or [`Buttons::A`].
    button: Buttons,
    /// When it next zooms, or opens Save for offline, in the input's milliseconds.
    due_ms: u64,
    /// It has zoomed, so its release does nothing.
    zoomed: bool,
}

/// How long up or down is held on the Map before it zooms rather than pans, in milliseconds.
pub const HOLD_MS: u64 = 500;

/// How long A is held on the Map before it opens Save for offline rather than re-centers, in
/// milliseconds.
pub const KEEP_HOLD_MS: u64 = 1_000;

/// How often a held up or down zooms again after the first step, in milliseconds.
pub const ZOOM_REPEAT_MS: u64 = 700;

/// What the pairing screen shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PairPage {
    /// What the pairing did, in order.
    pub steps: Vec<(String, Tone)>,
    /// How it ended, once it has.
    pub end: Option<PairEnd>,
}

/// How a pairing ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairEnd {
    /// The result, and what to do about a failure.
    pub text: String,
    /// How it reads.
    pub tone: Tone,
    /// The device whose pairing A forgets, to pair with it again: it may have forgotten this
    /// Pager, which the pairing itself cannot tell. `None` when there is nothing to forget.
    pub again: Option<Advertiser>,
}

/// Where an upload's page returns to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Back {
    /// The captures, on the row it was asked from.
    Captures {
        /// The captures.
        list: Vec<CaptureRow>,
        /// The row.
        cursor: usize,
    },
    /// The stopped capture's Summary, whose capture it uploads.
    Summary(Box<Summary>),
}

impl Back {
    /// The screen this returns to.
    fn screen(self) -> Screen {
        match self {
            Self::Captures { list, cursor } => Screen::Captures { list, cursor },
            Self::Summary(summary) => Screen::Summary(*summary),
        }
    }
}

/// The confirm that stops a send, over its page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopConfirm {
    /// Not up.
    Closed,
    /// Up.
    Open,
    /// It was up when no capture remained to stop before, so the page took its place. A does
    /// nothing until the page is left.
    Overtaken,
}

/// What a delete takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleting {
    /// One capture, an index into the list.
    One(usize),
    /// Every capture's DB.
    Dbs,
    /// Every export in the loot.
    Exports,
    /// Both.
    DbsAndExports,
}

/// What an upload sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// One capture.
    Capture(PathBuf),
    /// Every capture not yet uploaded.
    AllNew(Vec<PathBuf>),
}

/// What the loop does after a button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Nothing changed.
    None,
    /// The screen changed: draw it.
    Redraw,
    /// Save the link, which is the one shown already: the cursor left its row after a step.
    SaveLink(HomeLink),
    /// Pair with the device that is near.
    Pair,
    /// Forget this Pager's pairing with this device, then pair with it and no other.
    PairAgain(Advertiser),
    /// Start a capture: wait for the device, or run on the Pager's radios, or start the simulator.
    StartCapture {
        /// Scan Bluetooth beside Wi-Fi.
        bluetooth: bool,
    },
    /// Stop waiting for the adapter, the device or the pairing, and let go of what it held.
    CancelConnect,
    /// Home is up: let go of what a refused start or an ended pairing held.
    Home,
    /// Show or stop showing the receiver's sky, then draw.
    ShowSky(bool),
    /// Start the scan without waiting for a GPS fix.
    StartWithoutFix,
    /// Open the settings, seeded from what is in force.
    OpenSettings,
    /// Put the settings screen's rows in force and save them.
    Apply,
    /// Open the Pager's own settings from Home, seeded from what is saved and in force.
    OpenOwnSettings,
    /// Save the Pager's own settings, opened from Home, and put `screen` in force.
    SaveOwnSettings,
    /// Read the payload's licenses file and show it ([`UiState::licenses`]).
    OpenLicenses,
    /// Power-cycle the node in `slot`, labeled `label`.
    PowerCycle {
        /// The node's slot.
        slot: Slot,
        /// Its label, for the notice.
        label: String,
    },
    /// Read the captures and show them, the cursor on `cursor`.
    OpenCaptures {
        /// The row, as [`Screen::Captures`] numbers them.
        cursor: usize,
    },
    /// Start the upload of `Target`, whose screen is up. One already under way is shown instead.
    Upload(Target),
    /// Send what the upload's confirm asked.
    SendUpload,
    /// Drop the upload that is preparing or asking.
    CancelUpload,
    /// Stop the upload that is sending after the capture it is on, and show its page.
    StopUpload,
    /// Export the capture at the path.
    Export(PathBuf),
    /// Delete these captures' files and `exports`, then read the captures again, the cursor on
    /// `cursor`.
    Delete {
        /// Each capture's `.db`.
        captures: Vec<PathBuf>,
        /// The exports.
        exports: Exports,
        /// The row, as [`Screen::Captures`] numbers them.
        cursor: usize,
    },
    /// Stop the capture and show its summary.
    StopCapture,
    /// Map on Home is picked: take `pineapd`'s GPS off the USB-A port, then put the Map up and
    /// search the port for a receiver.
    OpenHomeMap,
    /// Map on Home is down: let go of its receiver, and give `pineapd` back.
    CloseHomeMap,
    /// Save for offline is up: read what its page shows.
    OpenKeep,
    /// Start a keep for offline around the Keep page's center.
    StartKeep,
    /// Cancel the keep for offline that runs.
    CancelKeep,
    /// Saved areas is up: read the areas it lists.
    OpenKeptAreas,
    /// Remove the area kept for offline with this id, then read the areas again.
    RemoveArea(u64),
    /// Exit, unless [`UiState::exits`] asks first.
    Quit,
}

/// An item on Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeItem {
    /// The link to the device, or none, changed in place.
    Link,
    /// Pair with the device.
    Pair,
    /// Start a capture in the scan mode Home shows ([`UiState::scan_bluetooth`]).
    Start,
    /// The map of the position, with no capture.
    Map,
    /// Open the captures.
    Captures,
    /// Open the Pager's own settings.
    Settings,
    /// Exit.
    Exit,
}

/// Home's items over `link`, in order. Only a Bluetooth link is paired.
#[must_use]
pub const fn home_items(link: HomeLink) -> &'static [HomeItem] {
    use HomeItem::{Captures, Exit, Link as LinkRow, Map, Pair, Settings, Start};
    match link {
        HomeLink::Usb | HomeLink::None => &[LinkRow, Start, Map, Captures, Settings, Exit],
        HomeLink::Bluetooth => &[LinkRow, Pair, Start, Map, Captures, Settings, Exit],
    }
}

/// The item Home opens on.
const HOME_START: Screen = Screen::Home { cursor: HomeItem::Start };

/// Home as its exit confirm leaves it.
const HOME_EXIT: Screen = Screen::Home { cursor: HomeItem::Exit };

/// The capture menu's items, in order.
pub const MENU: [&str; 5] = ["GPS", "Map", "Settings", "Faults and notes", "Stop capture"];

/// A capture's actions, in order: Delete last.
pub const ACTIONS: [&str; 4] = ["Upload", "Export", "Map", "Delete"];

/// [`ACTIONS`]' export item.
const ACTION_EXPORT: usize = 1;
/// [`ACTIONS`]' map item.
pub const ACTION_MAP: usize = 2;
/// [`ACTIONS`]' delete item.
pub const ACTION_DELETE: usize = 3;

/// The Captures row "Delete DBs".
pub const CAPTURES_DELETE_DBS: usize = 1;
/// The Captures row "Delete exports".
pub const CAPTURES_DELETE_EXPORTS: usize = 2;
/// The Captures row "Delete all DBs + exports".
pub const CAPTURES_DELETE_BOTH: usize = 3;
/// The Captures row of the first capture.
pub const CAPTURES_FIRST: usize = 4;

/// [`MENU`]'s GPS item.
pub const MENU_GPS: usize = 0;
/// [`MENU`]'s map item.
pub const MENU_MAP: usize = 1;
/// [`MENU`]'s settings item.
pub const MENU_SETTINGS: usize = 2;
/// [`MENU`]'s faults item.
pub const MENU_FAULTS: usize = 3;
/// [`MENU`]'s stop item.
pub const MENU_STOP: usize = 4;

/// A row of the settings screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsRow {
    /// What the Pager's screen does while wartui runs, which no other front end has.
    Screen,
    /// Whether the Pager's map shows WDGWars territories, which no other front end has.
    Territories,
    /// Whether the Pager's map draws streets, which no other front end has.
    Streets,
    /// How often the Pager's map redraws, at most, as the position moves, which no other front end
    /// has.
    MapRefresh,
    /// How far the Pager's keep for offline reaches, which no other front end has.
    KeepRadius,
    /// How much of the streets the Pager's map has shown stays saved, which no other front end
    /// has.
    SavedStreets,
    /// What the next capture takes from the Pager's own Wi-Fi radio, which no other front end has.
    Wifi,
    /// Whether the Pager's own Bluetooth takes a WiFi + BT capture's Bluetooth: `Pager Bluetooth`.
    Bluetooth,
    /// A row of the form every front end shares.
    Shared(Row),
    /// Opens the open-source licenses: on Home's Settings alone, and it holds no value.
    Licenses,
}

/// The settings screen's rows, in order: the Pager's own first. The API keys and the excluded
/// SSIDs are not shown: the form carries them through from its seed.
pub const ROWS: [SettingsRow; 18] = [
    SettingsRow::Screen,
    SettingsRow::Territories,
    SettingsRow::Streets,
    SettingsRow::MapRefresh,
    SettingsRow::KeepRadius,
    SettingsRow::SavedStreets,
    SettingsRow::Wifi,
    SettingsRow::Bluetooth,
    SettingsRow::Shared(Row::Pool),
    SettingsRow::Shared(Row::Planner),
    SettingsRow::Shared(Row::SparseNodes),
    SettingsRow::Shared(Row::Fan),
    SettingsRow::Shared(Row::WardriveEsp),
    SettingsRow::Shared(Row::RememberBridge),
    SettingsRow::Shared(Row::WaitForFix),
    SettingsRow::Shared(Row::GpsRate),
    SettingsRow::Shared(Row::SdLog),
    SettingsRow::Shared(Row::SdSpeed),
];

/// How many of [`ROWS`] are the Pager's own, the first ones: the rows Home's Settings changes.
pub const OWN_ROWS: usize = 8;

/// Home's Settings' rows: the Pager's own, then the licenses.
pub const HOME_ROWS: [SettingsRow; OWN_ROWS + 1] = [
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

/// The settings screen's rows: every one of [`ROWS`] with a `device` connected, else
/// [`HOME_ROWS`].
#[must_use]
pub const fn settings_rows(device: bool) -> &'static [SettingsRow] {
    if device { &ROWS } else { &HOME_ROWS }
}

/// How many lines a page screen shows when each takes one line, as a licenses page's do: what
/// left and right move it by. `crate::screen`'s tests hold it to what the font draws.
pub const PAGE_ROWS: usize = 8;

/// How long a notice said on a capture screen stays up, by the view's clock.
pub const NOTICE_MS: i64 = 10_000;

/// The cells in a row of the fleet's strip: one bus's slots, since a slot's byte is
/// `bus * PER_BUS + index`.
pub const GRID_COLUMNS: u8 = wartui_proto::bus::PER_BUS;

/// A line for the operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// What it says.
    pub text: String,
    /// The view's clock when it was said, or `None` with no view.
    pub at_ms: Option<i64>,
    /// How Home draws it. A capture screen draws every notice alike.
    pub tone: Tone,
    /// Which it is.
    pub kind: NoticeKind,
}

/// The notices a button treats apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// Any other.
    Plain,
    /// An upload was asked with one in progress: A on an upload item shows that one.
    UploadBusy,
    /// How an upload ended: it goes along on the way back to Captures.
    UploadEnded,
}

/// A page of lines under a title: what an upload or an export shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Its title.
    pub title: String,
    /// Its lines, each in its tone.
    pub lines: Vec<(String, Tone)>,
    /// Where it stands, which sets what A and B do.
    pub stage: PageStage,
}

/// Where a page's work stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageStage {
    /// Under way, nothing asked yet.
    Working,
    /// Asking the operator.
    Confirm,
    /// Being sent.
    Sending {
        /// How many captures a stop would leave unsent: those after the one being sent, or none
        /// once a stop is asked.
        left: usize,
    },
    /// Over.
    Ended,
}

/// How a page's line reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Ordinary text.
    Text,
    /// Secondary detail.
    Hint,
    /// Done as asked.
    Ok,
    /// Not done, and nothing broke.
    Warning,
    /// Something failed.
    Fault,
}

/// The screen, the link, the fleet's last selection, and the notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiState {
    /// The screen that is up.
    pub screen: Screen,
    /// The link Home shows, which the next capture runs over, or none.
    pub link: HomeLink,
    /// The link was stepped since the cursor came to its row, so leaving the row saves it.
    link_stepped: bool,
    /// The scan mode Home's Start shows: `true` scans Bluetooth beside Wi-Fi. Held while the app
    /// runs and never saved.
    pub scan_bluetooth: bool,
    /// The fleet's selection, kept while another screen is up.
    selected: u8,
    /// The last notice said.
    pub notice: Option<Notice>,
    /// The last power-cycle answer shown, so each is shown once.
    power_shown: Option<u64>,
    /// What the Pager's screen does now.
    pub pager_screen: PagerScreen,
    /// Whether the map shows WDGWars territories now, while a WDGWars key is set.
    pub pager_territories: bool,
    /// Whether the map draws streets now.
    pub pager_streets: bool,
    /// How often the map redraws now, at most, as the position moves: the loop's pace
    /// (`crate::pace`) and how often it reads the receiver of Map on Home.
    pub pager_map_refresh: PagerMapRefresh,
    /// How much of the streets the map has shown stays saved now.
    pub pager_saved_streets: PagerSavedStreets,
    /// How far the next keep for offline reaches.
    pub pager_keep_radius: PagerKeepRadius,
    /// The keep for offline that runs, and how far it has come.
    pub keeping: Option<Progress>,
    /// How the last keep for offline ended, until the next starts: the Keep page for its area says
    /// it ([`Self::page_end`]).
    pub keep_end: Option<End>,
    /// The running or last keep's center and radius: its end belongs to a page for that area alone.
    keep_area: Option<(World, PagerKeepRadius)>,
    /// The Keep page's generation, one more on each opening: a survey read for an earlier page is
    /// dropped ([`Self::surveyed`]).
    keep_opened: u32,
    /// What the Map's bottom line says for a while, and until when, by the input's clock.
    told: Option<(Told, u64)>,
    /// The receiver's fix rate as of the last snapshot, for the GPS screen: read beside the view,
    /// which a phone's binding mirrors.
    pub rate: Option<RateShown>,
    /// Up or down held on the Map.
    hold: Option<Hold>,
    /// The trail follower's last report, kept for a Map that opens on its trail later.
    followed: Option<Report>,
    /// The latest read of the captures asked for: an earlier one's result is dropped
    /// ([`Self::captures_read`]).
    read_ticket: u64,
    /// An upload has ended since the captures were last read, so a list held by any screen shows
    /// old last uploads ([`Self::refresh_captures`]).
    captures_stale: bool,
    /// The last button was A with [`NoticeKind::UploadBusy`] up: the upload in progress is asked
    /// for. Kept here since A clears the notice before the loop answers.
    sees_upload: bool,
}

impl Default for UiState {
    fn default() -> Self {
        Self::new()
    }
}

impl UiState {
    /// Home over USB, with the cursor on Start, in WiFi.
    #[must_use]
    pub const fn new() -> Self {
        Self::at(HOME_START)
    }

    /// `screen` up, as though the buttons had led there.
    #[must_use]
    pub const fn at(screen: Screen) -> Self {
        let selected = match screen {
            Screen::Fleet { selected } => selected,
            Screen::Node { index } | Screen::PowerCycle { index, .. } => index,
            _ => 0,
        };
        Self {
            screen,
            link: HomeLink::Usb,
            link_stepped: false,
            scan_bluetooth: false,
            selected,
            notice: None,
            power_shown: None,
            pager_screen: PagerScreen::Normal,
            pager_territories: true,
            pager_streets: true,
            pager_map_refresh: PagerMapRefresh::Four,
            pager_saved_streets: PagerSavedStreets::Mb100,
            pager_keep_radius: PagerKeepRadius::Small,
            keeping: None,
            keep_end: None,
            keep_area: None,
            keep_opened: 0,
            told: None,
            rate: None,
            hold: None,
            followed: None,
            read_ticket: 0,
            captures_stale: false,
            sees_upload: false,
        }
    }

    /// An upload ended with these `failed` sites and `unsent` captures, at `now_ms`: when its
    /// page is not up, say how. The captures read before are stale.
    pub fn upload_ended(&mut self, failed: &[UploadSite], unsent: &[PathBuf], now_ms: Option<i64>) {
        self.captures_stale = true;
        if !matches!(self.screen, Screen::Upload { .. }) {
            // An upload left while sending may still end clean, which is no fault.
            let tone = match (failed.is_empty(), unsent.is_empty()) {
                (true, true) => Tone::Ok,
                (true, false) => Tone::Warning,
                (false, _) => Tone::Fault,
            };
            let text = wording::upload_ended(failed, unsent);
            self.say_as(text, now_ms, tone, NoticeKind::UploadEnded);
        }
    }

    /// Say `text`, at `now_ms` by the view's clock, or with no view, as [`Tone::Fault`]: on Home a
    /// notice is why the last capture ended or did not start.
    pub fn say(&mut self, text: String, now_ms: Option<i64>) {
        self.say_in(text, now_ms, Tone::Fault);
    }

    /// Say `text`, at `now_ms` by the view's clock, or with no view, in `tone`.
    pub fn say_in(&mut self, text: String, now_ms: Option<i64>, tone: Tone) {
        self.say_as(text, now_ms, tone, NoticeKind::Plain);
    }

    /// [`Self::say_in`], as `kind`.
    fn say_as(&mut self, text: String, now_ms: Option<i64>, tone: Tone, kind: NoticeKind) {
        self.notice = Some(Notice { text, at_ms: now_ms, tone, kind });
    }

    /// Whether the notice up at `now_ms` is a `kind`.
    fn says(&self, kind: NoticeKind, now_ms: Option<i64>) -> bool {
        self.notice(now_ms).is_some() && self.notice.as_ref().is_some_and(|said| said.kind == kind)
    }

    /// The notice while it is up at `now_ms`, the view's clock, or `None` with no view.
    #[must_use]
    pub fn notice(&self, now_ms: Option<i64>) -> Option<&str> {
        self.notice_in(now_ms).map(|(text, _)| text)
    }

    /// The notice while it is up at `now_ms`, as [`Self::notice`], with its tone.
    #[must_use]
    pub fn notice_in(&self, now_ms: Option<i64>) -> Option<(&str, Tone)> {
        let notice = self.notice.as_ref()?;
        let up = match (notice.at_ms, now_ms) {
            (Some(at), Some(now)) => now - at < NOTICE_MS,
            _ => true,
        };
        up.then_some((notice.text.as_str(), notice.tone))
    }

    /// The capture started: the fleet, with nothing said and no answer shown yet.
    pub fn started(&mut self) {
        self.selected = 0;
        self.notice = None;
        self.power_shown = None;
        self.screen = Screen::Fleet { selected: 0 };
    }

    /// The capture stopped: its Summary, with nothing said, since a notice said on a capture
    /// screen is over with the capture.
    pub fn stopped(&mut self, summary: Summary) {
        self.notice = None;
        self.screen = Screen::Summary(summary);
    }

    /// The capture did not start, and why.
    pub fn refused(&mut self, why: String) {
        self.screen = Screen::Refused { why };
    }

    /// Back to Home, saying `why`.
    pub fn home(&mut self, why: Option<String>) {
        self.screen = HOME_START;
        self.notice = None;
        if let Some(why) = why {
            self.say(why, None);
        }
    }

    /// Home is up saying a notice at `now_ms`, the view's clock, or with no view: when `page` lays
    /// it out as a page of its own, given the link and the notice's text and tone, the page takes
    /// it. `page` gives `None` when Home's lines hold the notice. Nothing on any other screen.
    pub fn page_notice(
        &mut self,
        now_ms: Option<i64>,
        page: impl FnOnce(HomeLink, &str, Tone) -> Option<Page>,
    ) {
        let Screen::Home { cursor } = self.screen else { return };
        let Some((text, tone)) = self.notice_in(now_ms) else { return };
        let Some(page) = page(self.link, text, tone) else { return };
        self.notice = None;
        self.screen = Screen::HomeNotice { page, scroll: 0, cursor };
    }

    /// The pairing began this step. Nothing when no pairing is up.
    pub fn pair_step(&mut self, step: &PairStep) {
        if let Screen::Pairing(page) = &mut self.screen {
            let tone = if matches!(step, PairStep::Fault(_)) { Tone::Warning } else { Tone::Hint };
            page.steps.push((wording::pair_step(step), tone));
        }
    }

    /// The pairing ended. Nothing when no pairing is up.
    pub fn pair_ended(&mut self, ended: &Result<Paired, PairFailure>) {
        if let Screen::Pairing(page) = &mut self.screen {
            page.end = Some(match ended {
                Ok(paired) => {
                    PairEnd { text: wording::paired(paired), tone: Tone::Ok, again: None }
                }
                Err(failure) => PairEnd {
                    text: wording::pair_failure(failure),
                    tone: Tone::Fault,
                    again: match failure {
                        PairFailure::Unserved { found, .. } => Some(found.clone()),
                        _ => None,
                    },
                },
            });
        }
    }

    /// The captures read: show them, the cursor on `cursor` or the last row.
    pub fn captures(&mut self, list: Vec<CaptureRow>, cursor: usize) {
        let cursor = cursor.min(list.len() + CAPTURES_FIRST - 1);
        self.screen = Screen::Captures { list, cursor };
    }

    /// Put the reading screen up while the captures are read, then the list on `cursor`, saying
    /// `said`, a delete's line. Returns the read's ticket, which the loop sends its result under.
    pub fn read_captures(&mut self, cursor: usize, said: Option<String>) -> u64 {
        let ticket = self.next_read();
        // A notice from before belongs to the screen left, but for an upload's end said on a
        // delete's confirm or an export's page, which shows none. That one, and one said while
        // reading, is kept with `said` ([`Self::reading_notice`]).
        let kept = matches!(self.screen, Screen::ConfirmDelete { .. } | Screen::Exported { .. })
            && self.says(NoticeKind::UploadEnded, None);
        if !kept {
            self.notice = None;
        }
        self.screen = Screen::ReadingCaptures { cursor, ticket, said };
        ticket
    }

    /// What the reading screen leaves to say: a delete's `said` and any notice said while it was
    /// up, such as an upload's end, joined so neither hides the other. The tone is the notice's
    /// alone, else a fault, as [`Self::say`] gives a delete's line.
    fn reading_notice(&mut self, said: Option<String>) -> Option<(String, Tone)> {
        match (said, self.notice.take()) {
            (Some(said), Some(notice)) => Some((format!("{said}; {}", notice.text), Tone::Fault)),
            (Some(said), None) => Some((said, Tone::Fault)),
            (None, Some(notice)) => Some((notice.text, notice.tone)),
            (None, None) => None,
        }
    }

    /// The ticket of a read to show the captures again, once Captures is up or being read with an
    /// upload ended since the last read began. `None` otherwise: a list held by another screen is
    /// read again on the way back.
    pub fn refresh_captures(&mut self) -> Option<u64> {
        let up = matches!(self.screen, Screen::Captures { .. } | Screen::ReadingCaptures { .. });
        if !(up && self.captures_stale) {
            return None;
        }
        let next = self.next_read();
        // A read under way may have missed the change: the reading screen waits for this one.
        if let Screen::ReadingCaptures { ticket, .. } = &mut self.screen {
            *ticket = next;
        }
        Some(next)
    }

    /// The read of `ticket` came to `read`, a list or why it could not be read. On the reading
    /// screen waiting for it: the list, saying a delete's line, or Home saying why. On Captures:
    /// the list, the cursor and the notice kept, and nothing on an error. A read since overtaken
    /// changes nothing. One for a screen since left changes nothing either, and Captures reads
    /// again once it is up. Returns whether the screen changed.
    pub fn captures_read(&mut self, ticket: u64, read: Result<Vec<CaptureRow>, String>) -> bool {
        if ticket != self.read_ticket {
            return false;
        }
        match &mut self.screen {
            Screen::ReadingCaptures { ticket: waited, cursor, said } if *waited == ticket => {
                let (cursor, said) = (*cursor, said.take());
                let line = self.reading_notice(said);
                match read {
                    Ok(list) => {
                        self.captures(list, cursor);
                        if let Some((text, tone)) = line {
                            self.say_in(text, None, tone);
                        }
                    }
                    // Home says what a delete did, and an upload's end, and why the captures could
                    // not be read.
                    Err(why) => self.home(Some(match line {
                        Some((text, _)) => format!("{text}; {why}"),
                        None => why,
                    })),
                }
                true
            }
            // A list that cannot be read again stays up, beside any notice.
            Screen::Captures { cursor, .. } => {
                let Ok(list) = read else { return false };
                let cursor = *cursor;
                self.captures(list, cursor);
                true
            }
            // The list a capture's actions hold is still the one from before this read.
            _ => {
                self.captures_stale = true;
                false
            }
        }
    }

    /// The next read's ticket, now the latest. It begins now, so it misses no upload ended so far.
    fn next_read(&mut self) -> u64 {
        self.captures_stale = false;
        self.read_ticket = self.read_ticket.wrapping_add(1);
        self.read_ticket
    }

    /// Replace the page of the upload that is up, keeping the scroll. A stop confirm stays up over
    /// it only while a stop would leave something. The exit's confirm follows it too, and gives way
    /// to Home once nothing is sending. Nothing when neither is up. Returns whether what is shown
    /// changed: a send reports its bytes as it goes, and most reports read as the page does.
    pub fn upload_page(&mut self, page: Page) -> bool {
        if let Screen::ConfirmExit { left: shown } = &mut self.screen {
            match page.stage {
                PageStage::Sending { left } => return std::mem::replace(shown, left) != left,
                _ => self.screen = HOME_EXIT,
            }
            return true;
        }
        if let Screen::Upload { page: shown, stop, .. } = &mut self.screen {
            let stops = matches!(page.stage, PageStage::Sending { left: 1.. });
            if *stop == StopConfirm::Open && !stops {
                *stop = StopConfirm::Overtaken;
            }
            let changed = *shown != page;
            *shown = page;
            return changed;
        }
        false
    }

    /// An upload was asked while one is under way, whose page is `page`. Show that page when A
    /// answered the notice that says one is in progress. Else return to the screen it was asked
    /// from with that notice (the module's `//!`).
    pub fn upload_busy(&mut self, page: Page) {
        if std::mem::take(&mut self.sees_upload) {
            self.notice = None;
            self.upload_page(page);
            return;
        }
        let Screen::Upload { back, .. } = &mut self.screen else { return };
        match back {
            // A capture's Upload is on its actions, where A tries again.
            Back::Captures { list, cursor } if *cursor >= CAPTURES_FIRST => {
                let (list, at) = (std::mem::take(list), *cursor - CAPTURES_FIRST);
                self.screen = Screen::CaptureActions { list, at, cursor: 0 };
            }
            Back::Captures { .. } | Back::Summary(_) => {
                self.leave_upload(Effect::Redraw);
            }
        }
        let text = wording::UPLOAD_BUSY.to_owned();
        self.say_as(text, None, Tone::Warning, NoticeKind::UploadBusy);
    }

    /// Whether to exit now, [`Effect::Quit`] asked with the upload at `stage`. An upload that is
    /// sending puts the confirm up instead, unless that is what was answered.
    pub fn exits(&mut self, stage: PageStage) -> bool {
        match (&self.screen, stage) {
            (Screen::ConfirmExit { .. }, _) => true,
            (_, PageStage::Sending { left }) => {
                self.notice = None;
                self.screen = Screen::ConfirmExit { left };
                false
            }
            _ => true,
        }
    }

    /// The export of the capture on the Exported screen has ended: show `page`, from its top.
    /// Nothing when that screen is not up.
    pub fn exported(&mut self, page: Page) {
        if let Screen::Exported { page: shown, scroll, .. } = &mut self.screen {
            *shown = page;
            *scroll = 0;
        }
    }

    /// The licenses page the loop read for [`Effect::OpenLicenses`]: put it up, from its top,
    /// holding the Settings screen to return to. Nothing unless Home's Settings is up on its
    /// licenses row, the screen A was pressed on.
    pub fn licenses(&mut self, page: Page) {
        let Screen::Settings { form: None, cursor, .. } = &self.screen else { return };
        if HOME_ROWS.get(*cursor) != Some(&SettingsRow::Licenses) {
            return;
        }
        let back = Box::new(std::mem::replace(&mut self.screen, HOME_START));
        self.screen = Screen::Licenses { page, scroll: 0, back };
    }

    /// Take the receiver's fix rate from `snapshot`, as each is shown.
    pub fn rate_of(&mut self, snapshot: &Snapshot) {
        self.rate = receiver_rate(snapshot);
    }

    /// Show the device's answer to a power-cycle in `snapshot`, once.
    pub fn power_answer(&mut self, snapshot: &Snapshot) {
        let Some(answer) = snapshot.power_answer else { return };
        if self.power_shown == Some(answer.id) {
            return;
        }
        self.power_shown = Some(answer.id);
        let text = power_cycled_text(answer.board, answer.slot, answer.outcome);
        self.say(text, Some(snapshot.now_ms));
    }

    /// What `button` does on the screen that is up, reading the nodes and faults from `view`.
    pub fn on_button(&mut self, button: Buttons, view: Option<&View>) -> Effect {
        let now = view.map(|view| view.now_ms);
        self.sees_upload = button == Buttons::A && self.says(NoticeKind::UploadBusy, now);
        // A notice on the captures, such as `not uploaded`, goes with the screen, but an upload's
        // end goes along from a capture's actions to Captures.
        let goes = match self.screen {
            Screen::Captures { .. } => matches!(button, Buttons::A | Buttons::B),
            Screen::CaptureActions { .. } => {
                button == Buttons::A
                    || (button == Buttons::B && !self.says(NoticeKind::UploadEnded, now))
            }
            _ => false,
        };
        if goes {
            self.notice = None;
        }
        let next = match (&mut self.screen, button) {
            (_, Buttons::POWER) => return Effect::None,
            (Screen::Home { cursor }, _) => {
                let cursor = *cursor;
                return self.on_home(cursor, button);
            }
            (Screen::ConfirmExit { .. }, Buttons::A) => return Effect::Quit,
            (Screen::ConfirmExit { .. }, Buttons::B) => HOME_EXIT,
            (Screen::HomeNotice { cursor, .. }, Buttons::A | Buttons::B) => {
                Screen::Home { cursor: *cursor }
            }
            (Screen::HomeNotice { page, scroll, .. }, Buttons::UP | Buttons::DOWN) => {
                return scroll_page(page, scroll, button == Buttons::UP);
            }
            (Screen::Connecting | Screen::Readying(_), Buttons::B)
            | (Screen::Pairing(PairPage { end: None, .. }), Buttons::B) => {
                self.home(None);
                return Effect::CancelConnect;
            }
            (
                Screen::Pairing(PairPage { end: Some(PairEnd { again: Some(found), .. }), .. }),
                Buttons::A,
            ) => {
                let found = found.clone();
                self.screen = Screen::Pairing(PairPage::default());
                return Effect::PairAgain(found);
            }
            (Screen::Pairing(PairPage { end: Some(_), .. }), Buttons::A | Buttons::B) => {
                self.home(None);
                return Effect::Home;
            }
            (Screen::Refused { .. }, Buttons::B) => {
                self.home(None);
                return Effect::Home;
            }
            (Screen::Summary(summary), Buttons::A) => {
                let path = summary.path.clone();
                let back = Back::Summary(Box::new(std::mem::take(summary)));
                self.notice = None;
                self.screen = upload_screen(back);
                return Effect::Upload(Target::Capture(path));
            }
            // What a delete did, or an upload's end, still reaches Home.
            (Screen::ReadingCaptures { said, .. }, Buttons::B) => {
                let said = said.take();
                let line = self.reading_notice(said);
                self.home(None);
                if let Some((text, tone)) = line {
                    self.say_in(text, None, tone);
                }
                return Effect::Home;
            }
            (Screen::Summary(_) | Screen::Captures { .. }, Buttons::B) => {
                self.home(None);
                return Effect::Home;
            }
            (Screen::Captures { list, cursor }, Buttons::A) => {
                let (list, cursor) = (std::mem::take(list), *cursor);
                return self.pick_capture(list, cursor, now);
            }
            (Screen::Captures { list, cursor }, Buttons::UP | Buttons::DOWN) => {
                let moved = if button == Buttons::UP {
                    cursor.saturating_sub(1)
                } else {
                    (*cursor + 1).min(list.len() + CAPTURES_FIRST - 1)
                };
                let changed = moved != *cursor;
                *cursor = moved;
                return redraw_if(changed);
            }
            (Screen::CaptureActions { list, at, cursor }, Buttons::A) => {
                let Some(row) = list.get(*at) else { return Effect::None };
                let path = row.path.clone();
                let (list, at) = (std::mem::take(list), *at);
                match *cursor {
                    0 => {
                        let back = Back::Captures { list, cursor: at + CAPTURES_FIRST };
                        self.screen = upload_screen(back);
                        return Effect::Upload(Target::Capture(path));
                    }
                    ACTION_EXPORT => {
                        self.screen = exporting_screen(list, at);
                        return Effect::Export(path);
                    }
                    ACTION_MAP => {
                        self.screen = Screen::Map(Box::new(MapScreen::saved(list, at)));
                        return Effect::Redraw;
                    }
                    _ => {
                        self.screen =
                            Screen::ConfirmDelete { list, what: Deleting::One(at), cursor: 0 };
                        return Effect::Redraw;
                    }
                }
            }
            (Screen::CaptureActions { list, at, .. }, Buttons::B) => {
                Screen::Captures { list: std::mem::take(list), cursor: *at + CAPTURES_FIRST }
            }
            (Screen::CaptureActions { cursor, .. }, Buttons::UP | Buttons::DOWN) => {
                let moved = if button == Buttons::UP {
                    cursor.saturating_sub(1)
                } else {
                    (*cursor + 1).min(ACTIONS.len() - 1)
                };
                let changed = moved != *cursor;
                *cursor = moved;
                return redraw_if(changed);
            }
            (Screen::ConfirmDelete { list, what, cursor }, Buttons::A) => {
                return confirm_delete(list, *what, *cursor);
            }
            (Screen::ConfirmDelete { list, what, .. }, Buttons::B) => {
                let (list, what) = (std::mem::take(list), *what);
                self.say_not_deleted(now);
                match what {
                    Deleting::One(at) => Screen::CaptureActions { list, at, cursor: ACTION_DELETE },
                    Deleting::Dbs => Screen::Captures { list, cursor: CAPTURES_DELETE_DBS },
                    Deleting::Exports => Screen::Captures { list, cursor: CAPTURES_DELETE_EXPORTS },
                    Deleting::DbsAndExports => {
                        Screen::Captures { list, cursor: CAPTURES_DELETE_BOTH }
                    }
                }
            }
            (Screen::ConfirmDelete { list, what: Deleting::One(at), cursor }, dpad)
                if matches!(dpad, Buttons::UP | Buttons::DOWN) =>
            {
                // Only a capture with an export has a second item.
                if list.get(*at).is_none_or(|row| row.exports.is_empty()) {
                    return Effect::None;
                }
                let moved = usize::from(dpad == Buttons::DOWN);
                let changed = moved != *cursor;
                *cursor = moved;
                return redraw_if(changed);
            }
            (Screen::Upload { stop: stop @ StopConfirm::Open, scroll, .. }, _) => {
                return match button {
                    Buttons::A => {
                        *stop = StopConfirm::Closed;
                        // The page says first that it is stopping.
                        *scroll = 0;
                        Effect::StopUpload
                    }
                    Buttons::B => {
                        *stop = StopConfirm::Closed;
                        Effect::Redraw
                    }
                    _ => Effect::None,
                };
            }
            (Screen::Upload { page, stop, .. }, Buttons::A) => match page.stage {
                PageStage::Sending { left: 1.. } => {
                    *stop = StopConfirm::Open;
                    return Effect::Redraw;
                }
                PageStage::Ended if *stop == StopConfirm::Overtaken => return Effect::None,
                stage => return self.on_upload(stage, true, now),
            },
            (Screen::Upload { page, .. }, Buttons::B) => {
                let stage = page.stage;
                return self.on_upload(stage, false, now);
            }
            (Screen::Upload { page, scroll, .. }, Buttons::UP | Buttons::DOWN) => {
                return scroll_page(page, scroll, button == Buttons::UP);
            }
            (Screen::Exported { page, at, .. }, Buttons::A | Buttons::B) => {
                if page.stage == PageStage::Working {
                    return Effect::None;
                }
                return Effect::OpenCaptures { cursor: *at + CAPTURES_FIRST };
            }
            (Screen::Exported { page, scroll, .. }, Buttons::UP | Buttons::DOWN) => {
                return scroll_page(page, scroll, button == Buttons::UP);
            }
            (Screen::Fleet { .. }, Buttons::A) if view.is_some_and(|view| view.awaiting_fix) => {
                return Effect::StartWithoutFix;
            }
            (Screen::Fleet { selected }, Buttons::B) => {
                self.selected = *selected;
                Screen::Menu { cursor: MENU_GPS }
            }
            // The fix wait's box covers the strip.
            (Screen::Fleet { .. }, _) if view.is_some_and(|view| view.awaiting_fix) => {
                return Effect::None;
            }
            (Screen::Fleet { selected }, Buttons::A) => {
                let Some(index) = view.and_then(|view| present(*selected, view)) else {
                    return Effect::None;
                };
                self.selected = index;
                Screen::Node { index }
            }
            (Screen::Fleet { selected }, dpad) => {
                let Some(view) = view else { return Effect::None };
                let Some(moved) = step(*selected, dpad, view) else { return Effect::None };
                self.selected = moved;
                Screen::Fleet { selected: moved }
            }
            (Screen::Node { index }, Buttons::A) => {
                let index = *index;
                return self.ask_power_cycle(index, view);
            }
            (Screen::Node { index }, Buttons::B) => Screen::Fleet { selected: *index },
            (Screen::Node { index }, Buttons::UP | Buttons::DOWN) => {
                let Some(view) = view else { return Effect::None };
                let Some(index) = neighbor(*index, button == Buttons::DOWN, view) else {
                    return Effect::None;
                };
                self.selected = index;
                Screen::Node { index }
            }
            (Screen::PowerCycle { index, slot, label }, Buttons::A) => {
                let effect = Effect::PowerCycle { slot: *slot, label: std::mem::take(label) };
                self.screen = Screen::Node { index: *index };
                return effect;
            }
            (Screen::PowerCycle { index, label, .. }, Buttons::B) => {
                let text = format!("{label} not power-cycled");
                let index = *index;
                self.say(text, now);
                Screen::Node { index }
            }
            (Screen::Menu { .. }, Buttons::B) => Screen::Fleet { selected: self.selected },
            (Screen::Menu { cursor }, Buttons::A) => match *cursor {
                MENU_GPS => {
                    self.screen = Screen::Gps;
                    return Effect::ShowSky(true);
                }
                MENU_MAP => {
                    let here = view.and_then(|view| located(&view.position));
                    Screen::Map(Box::new(MapScreen::live(here)))
                }
                MENU_SETTINGS => return Effect::OpenSettings,
                MENU_FAULTS => Screen::Faults { scroll: 0 },
                _ => Screen::ConfirmStop,
            },
            (Screen::Menu { cursor }, Buttons::UP) => {
                Screen::Menu { cursor: cursor.saturating_sub(1) }
            }
            (Screen::Menu { cursor }, Buttons::DOWN) => {
                Screen::Menu { cursor: (*cursor + 1).min(MENU_STOP) }
            }
            (Screen::Gps, Buttons::B) => {
                self.screen = Screen::Menu { cursor: MENU_GPS };
                return Effect::ShowSky(false);
            }
            (Screen::Settings { form: None, cursor, .. }, Buttons::A)
                if HOME_ROWS.get(*cursor) == Some(&SettingsRow::Licenses) =>
            {
                return Effect::OpenLicenses;
            }
            (Screen::Settings { form, .. }, Buttons::A) => {
                return if form.is_some() { Effect::Apply } else { Effect::SaveOwnSettings };
            }
            (Screen::Settings { form: Some(_), .. }, Buttons::B) => {
                Screen::Menu { cursor: MENU_SETTINGS }
            }
            (Screen::Settings { form: None, .. }, Buttons::B) => {
                Screen::Home { cursor: HomeItem::Settings }
            }
            (Screen::Settings { form, cursor, .. }, Buttons::UP | Buttons::DOWN) => {
                let last = settings_rows(form.is_some()).len() - 1;
                let moved = if button == Buttons::UP {
                    cursor.saturating_sub(1)
                } else {
                    (*cursor + 1).min(last)
                };
                let changed = moved != *cursor;
                *cursor = moved;
                return redraw_if(changed);
            }
            (
                Screen::Settings {
                    screen,
                    territories,
                    streets,
                    map_refresh,
                    saved_streets,
                    keep_radius,
                    wifi,
                    bluetooth,
                    form,
                    cursor,
                },
                Buttons::LEFT | Buttons::RIGHT,
            ) => {
                let next = button == Buttons::RIGHT;
                match settings_rows(form.is_some()).get(*cursor) {
                    Some(SettingsRow::Screen) => {
                        *screen = step_pager_screen(*screen, next);
                        return Effect::Redraw;
                    }
                    Some(SettingsRow::Territories) => {
                        *territories = !*territories;
                        return Effect::Redraw;
                    }
                    Some(SettingsRow::Streets) => {
                        *streets = !*streets;
                        return Effect::Redraw;
                    }
                    Some(SettingsRow::MapRefresh) => {
                        *map_refresh = map_refresh.step(next);
                        return Effect::Redraw;
                    }
                    Some(SettingsRow::SavedStreets) => {
                        *saved_streets = saved_streets.step(next);
                        return Effect::Redraw;
                    }
                    Some(SettingsRow::KeepRadius) => {
                        *keep_radius = keep_radius.step(next);
                        return Effect::Redraw;
                    }
                    Some(SettingsRow::Wifi) => {
                        *wifi = wifi.step(next);
                        return Effect::Redraw;
                    }
                    Some(SettingsRow::Bluetooth) => {
                        *bluetooth = !*bluetooth;
                        return Effect::Redraw;
                    }
                    Some(SettingsRow::Licenses) | None => return Effect::None,
                    Some(&SettingsRow::Shared(row)) => {
                        // Only a screen with a form lists a shared row.
                        let Some(form) = form else { return Effect::None };
                        // A locked row steps nothing, so it draws nothing new.
                        let before = form.clone();
                        form.step(row, if next { 1 } else { -1 });
                        return redraw_if(before != *form);
                    }
                }
            }
            (Screen::Licenses { back, .. }, Buttons::A | Buttons::B) => {
                self.screen = *std::mem::replace(back, Box::new(HOME_START));
                return Effect::Redraw;
            }
            (Screen::Licenses { page, scroll, .. }, Buttons::UP | Buttons::DOWN) => {
                return scroll_page(page, scroll, button == Buttons::UP);
            }
            (Screen::Licenses { page, scroll, .. }, Buttons::LEFT | Buttons::RIGHT) => {
                return page_by(page, scroll, PAGE_ROWS, button == Buttons::LEFT);
            }
            (Screen::Keep(page), Buttons::B) => back_from_keep(self.followed, page),
            (Screen::Keep(page), Buttons::RIGHT) => {
                // Read afresh: the Keep page's own read may not be in yet.
                let keep = (**page).clone();
                self.screen = Screen::KeptAreas(Box::new(KeptAreasPage {
                    keep,
                    list: None,
                    cursor: 0,
                    confirming: false,
                }));
                return Effect::OpenKeptAreas;
            }
            (Screen::Keep(_), Buttons::A) => {
                if self.keeping.is_some() {
                    return Effect::CancelKeep;
                }
                let Screen::Keep(page) = &self.screen else { return Effect::None };
                let Some(survey) = &page.survey else {
                    // Until the page knows what a keep takes, A starts nothing: a keep started now
                    // would leave the territories out for want of the key's answer.
                    return Effect::None;
                };
                if self.keep_done(page) {
                    // Kept, or nothing due: A is `ok`, as B. A keep would fetch nothing new.
                    back_from_keep(self.followed, page)
                } else if self.keeps_streets(page) && !survey.room() {
                    // A keep would leave a capture no room to start: the page says so.
                    return Effect::None;
                } else {
                    return if self.keeps_any(page) { Effect::StartKeep } else { Effect::None };
                }
            }
            (Screen::KeptAreas(page), Buttons::UP | Buttons::DOWN) => {
                if page.confirming {
                    return Effect::None;
                }
                let len = page.list.as_ref().map_or(0, Vec::len);
                let moved = if button == Buttons::UP {
                    page.cursor.saturating_sub(1)
                } else {
                    (page.cursor + 1).min(len.saturating_sub(1))
                };
                let changed = moved != page.cursor;
                page.cursor = moved;
                return redraw_if(changed);
            }
            (Screen::KeptAreas(page), Buttons::A) => {
                self.notice = None;
                // A keep may be filling or replacing an area: nothing goes while it runs. Nothing
                // goes before the areas are read either.
                let picked = page.list.as_ref().and_then(|list| list.get(page.cursor));
                let Some(area) = picked.filter(|_| self.keeping.is_none()) else {
                    return Effect::None;
                };
                if !page.confirming {
                    page.confirming = true;
                    return Effect::Redraw;
                }
                let id = area.id;
                page.confirming = false;
                return Effect::RemoveArea(id);
            }
            (Screen::KeptAreas(page), Buttons::B) => {
                self.notice = None;
                if page.confirming {
                    page.confirming = false;
                    return Effect::Redraw;
                }
                // Read afresh: the page says what a keep does among the areas left.
                let mut keep = page.keep.clone();
                keep.survey = None;
                self.keep_opened = self.keep_opened.wrapping_add(1);
                self.screen = Screen::Keep(Box::new(keep));
                return Effect::OpenKeep;
            }
            (Screen::Faults { .. }, Buttons::B) => Screen::Menu { cursor: MENU_FAULTS },
            (Screen::Faults { scroll }, Buttons::UP) => {
                // The list may have shrunk since the last press: step back from its last entry.
                let entries = view.map_or(0, |view| view.faults.len() + view.notes.len());
                Screen::Faults {
                    scroll: (*scroll).min(entries.saturating_sub(1)).saturating_sub(1),
                }
            }
            (Screen::Faults { scroll }, Buttons::DOWN) => {
                let entries = view.map_or(0, |view| view.faults.len() + view.notes.len());
                Screen::Faults { scroll: (*scroll + 1).min(entries.saturating_sub(1)) }
            }
            (Screen::ConfirmStop, Buttons::A) => {
                self.screen = Screen::Stopping;
                return Effect::StopCapture;
            }
            (Screen::ConfirmStop, Buttons::B) => Screen::Menu { cursor: MENU_STOP },
            // The Map reads releases and time too: `on_input`.
            _ => return Effect::None,
        };
        self.go(next)
    }

    /// What `button`'s press or release, at `at_ms` by the input's clock, does on the screen that
    /// is up. Off the Map, a press is [`on_button`](Self::on_button) and a release nothing.
    pub fn on_input(
        &mut self,
        button: Buttons,
        kind: EventKind,
        at_ms: u64,
        view: Option<&View>,
    ) -> Effect {
        let Screen::Map(map) = &mut self.screen else {
            self.hold = None;
            return match kind {
                EventKind::Press => self.on_button(button, view),
                EventKind::Release => Effect::None,
            };
        };
        if kind == EventKind::Release {
            let Some(hold) = self.hold.filter(|hold| hold.button == button) else {
                return Effect::None;
            };
            self.hold = None;
            return match (hold.zoomed, at_ms >= hold.due_ms, button) {
                (true, _, _) => Effect::None,
                // Held long enough, though no tick came before the release.
                (false, true, Buttons::A) => self.open_keep(at_ms),
                (false, false, Buttons::A) => {
                    map.camera.following = true;
                    map.follow();
                    Effect::Redraw
                }
                (false, true, _) => {
                    self.told = None;
                    redraw_if(zoom(map, button == Buttons::UP))
                }
                (false, false, _) => {
                    self.told = None;
                    map.camera.pan(if button == Buttons::UP { Pan::Up } else { Pan::Down });
                    Effect::Redraw
                }
            };
        }
        // A press while a hold runs means its release was lost.
        self.hold = None;
        match button {
            Buttons::UP | Buttons::DOWN => {
                self.hold = Some(Hold { button, due_ms: at_ms + HOLD_MS, zoomed: false });
                Effect::None
            }
            Buttons::LEFT | Buttons::RIGHT => {
                self.told = None;
                map.camera.pan(if button == Buttons::LEFT { Pan::Left } else { Pan::Right });
                Effect::Redraw
            }
            Buttons::A => {
                self.hold = Some(Hold { button, due_ms: at_ms + KEEP_HOLD_MS, zoomed: false });
                Effect::None
            }
            Buttons::B => {
                let (back, effect) = match std::mem::replace(&mut map.of, MapOf::Live) {
                    MapOf::Live => (Screen::Menu { cursor: MENU_MAP }, Effect::Redraw),
                    MapOf::Saved { list, at } => {
                        (Screen::CaptureActions { list, at, cursor: ACTION_MAP }, Effect::Redraw)
                    }
                    MapOf::Home(_) => {
                        (Screen::Home { cursor: HomeItem::Map }, Effect::CloseHomeMap)
                    }
                };
                self.screen = back;
                effect
            }
            _ => Effect::None,
        }
    }

    /// The time `now_ms`, by the input's clock, has come: a held up or down that is due zooms, a
    /// held A that is due opens Save for offline, and the bottom line's word whose time is up goes.
    pub fn on_tick(&mut self, now_ms: u64) -> Effect {
        let Screen::Map(map) = &mut self.screen else {
            self.hold = None;
            return Effect::None;
        };
        let lapsed = self.told.is_some_and(|(_, until)| now_ms >= until);
        if lapsed {
            self.told = None;
        }
        let Some(hold) = self.hold.as_mut().filter(|hold| now_ms >= hold.due_ms) else {
            return redraw_if(lapsed);
        };
        hold.zoomed = true;
        if hold.button == Buttons::A {
            // Once: its release does nothing, and it is never due again.
            hold.due_ms = u64::MAX;
            return self.open_keep(now_ms);
        }
        hold.due_ms = now_ms + ZOOM_REPEAT_MS;
        let closer = hold.button == Buttons::UP;
        self.told = None;
        if zoom(map, closer) || lapsed { Effect::Redraw } else { Effect::None }
    }

    /// When [`on_tick`](Self::on_tick) is next due, by the input's clock: a hold's next step or the
    /// end of the bottom line's word on the Map, whichever is sooner. `None` with neither, or off
    /// the Map.
    #[must_use]
    pub fn hold_due(&self) -> Option<u64> {
        if !matches!(self.screen, Screen::Map(_)) {
            return None;
        }
        let hold = self.hold.map(|hold| hold.due_ms);
        let told = self.told.map(|(_, until)| until);
        match (hold, told) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// A held A on the Map, at `now_ms` by the input's clock: Save for offline around its center,
    /// or, with none yet, the bottom line saying so.
    fn open_keep(&mut self, now_ms: u64) -> Effect {
        let Screen::Map(map) = &self.screen else { return Effect::None };
        if map.camera.center == World::default() {
            self.told = Some((Told::NoPosition, now_ms + NOTICE_MS.unsigned_abs()));
            return Effect::Redraw;
        }
        let page = KeepPage { map: (**map).clone(), center: map.camera.center, survey: None };
        self.hold = None;
        self.keep_opened = self.keep_opened.wrapping_add(1);
        // A page opened afresh offers a keep, whatever the last one did.
        if self.keeping.is_none() {
            self.keep_end = None;
        }
        self.screen = Screen::Keep(Box::new(page));
        Effect::OpenKeep
    }

    /// Whether the Keep page `page` has nothing for A to start: it shows a keep that ended kept or
    /// at the byte cap, or what a keep takes is up to date. A then says `ok` and goes back, as B
    /// does, since a keep would fetch nothing new, or stop at the same cap.
    #[must_use]
    pub fn keep_done(&self, page: &KeepPage) -> bool {
        let ended = matches!(self.page_end(page), Some(End::Kept { .. } | End::Capped { .. }));
        self.keeping.is_none() && (ended || self.keep_up_to_date(page))
    }

    /// Whether everything a keep from `page` takes is up to date, as the loop read it: the area near
    /// its center holds every street tile fresh, and no territory request is due.
    #[must_use]
    pub fn keep_up_to_date(&self, page: &KeepPage) -> bool {
        let Some(survey) = &page.survey else { return false };
        // The kept area itself: a saved tile is not kept until a keep links it in.
        let streets = !self.keeps_streets(page) || survey.unkept == Some(0);
        let territories = !self.keeps_territories(page) || survey.requests == Some(0);
        self.keeps_any(page) && streets && territories
    }

    /// How the last keep ended, for the Keep page `page`: only when the keep was for its center and
    /// radius. A page for another area offers its own keep.
    #[must_use]
    pub fn page_end(&self, page: &KeepPage) -> Option<End> {
        let ours = self.keep_area == Some((page.center, self.pager_keep_radius));
        self.keep_end.filter(|_| ours)
    }

    /// The Keep page's generation, which the loop reads as it starts a survey and hands back with
    /// it ([`Self::surveyed`]).
    #[must_use]
    pub const fn keep_generation(&self) -> u32 {
        self.keep_opened
    }

    /// The loop read `survey` for the Keep page of `generation`. Nothing on any other screen, or
    /// on a page opened since, which reads its own.
    pub fn surveyed(&mut self, generation: u32, survey: Survey) {
        if let Screen::Keep(page) = &mut self.screen
            && generation == self.keep_opened
        {
            page.survey = Some(survey);
        }
    }

    /// Whether a keep from `page` keeps anything: the streets with the row on, or the territories
    /// with the row on and a key.
    #[must_use]
    pub fn keeps_any(&self, page: &KeepPage) -> bool {
        self.keeps_streets(page) || self.keeps_territories(page)
    }

    /// Whether a keep from `page` keeps the streets: the row on, and an area to plan.
    #[must_use]
    pub fn keeps_streets(&self, page: &KeepPage) -> bool {
        let meters = self.pager_keep_radius.meters();
        self.pager_streets && crate::keep::streets_size(page.center, meters).is_some()
    }

    /// Whether a keep from `page` keeps the territories: the row on and a WDGWars key.
    #[must_use]
    pub fn keeps_territories(&self, page: &KeepPage) -> bool {
        self.pager_territories && page.survey.as_ref().is_some_and(|survey| survey.keyed)
    }

    /// The loop read the areas kept, as Saved areas opened, after a removal or at a keep's end:
    /// Saved areas lists `list`, the pick kept in it, and asks nothing. Nothing on any other
    /// screen.
    pub fn kept_areas(&mut self, list: Vec<AreaNow>) {
        if let Screen::KeptAreas(page) = &mut self.screen {
            page.cursor = page.cursor.min(list.len().saturating_sub(1));
            page.list = Some(list);
            page.confirming = false;
        }
    }

    /// A keep for offline started around `center`, at the radius set, as `progress`: its end is
    /// for a Keep page of that area.
    pub fn keep_started(&mut self, center: World, progress: Progress) {
        self.keep_progress(progress);
        self.keep_area = Some((center, self.pager_keep_radius));
    }

    /// A keep for offline moved on to `progress`, or started ([`Self::keep_started`] says where).
    pub fn keep_progress(&mut self, progress: Progress) {
        if self.keeping.is_none() {
            self.keep_end = None;
            self.told = None;
        }
        self.keeping = Some(progress);
    }

    /// The keep for offline ended as `end`, at `now_ms` by the input's clock: the Keep page says
    /// how, and the Map's bottom line for [`NOTICE_MS`].
    pub fn keep_ended(&mut self, end: End, now_ms: u64) {
        self.keeping = None;
        self.keep_end = Some(end);
        self.told = Some((Told::Ended(end), now_ms + NOTICE_MS.unsigned_abs()));
    }

    /// What the Map's bottom line says of saving for offline: a keep's progress while it runs,
    /// else, until [`Self::on_tick`] finds its time up, how it ended or that a held A found no
    /// center.
    #[must_use]
    pub fn keep_line(&self) -> Option<String> {
        if let Some(progress) = self.keeping {
            return Some(wording::keep_progress(progress));
        }
        let (told, _) = self.told?;
        Some(match told {
            Told::NoPosition => wording::KEEP_NO_POSITION.to_owned(),
            Told::Ended(end) => wording::keep_ended(end),
        })
    }

    /// The live position is `here` as of now: the live Map keeps it, and a following camera moves
    /// onto it. Nothing on any other screen.
    pub fn locate(&mut self, here: Option<World>) {
        let Screen::Map(map) = &mut self.screen else { return };
        if map.of == MapOf::Live {
            map.place(here);
        }
    }

    /// The Map shows the trail the follower numbers `epoch`: a new one takes what the follower last
    /// reported of it. Nothing on Home's map, which has no trail, or on any other screen.
    pub fn reading(&mut self, epoch: u32) {
        let Screen::Map(map) = &mut self.screen else { return };
        if matches!(map.of, MapOf::Home(_)) || map.epoch == Some(epoch) {
            return;
        }
        map.epoch = Some(epoch);
        map.read =
            self.followed.filter(|report| report.epoch == epoch).map(|report| report.outcome);
    }

    /// The trail follower reports `report`: the Map showing its trail keeps the outcome, and a
    /// report on another trail is kept only for later. Returns whether the Map changed.
    pub fn followed(&mut self, report: Report) -> bool {
        self.followed = Some(report);
        let Screen::Map(map) = &mut self.screen else { return false };
        if map.epoch != Some(report.epoch) || map.read == Some(report.outcome) {
            return false;
        }
        map.read = Some(report.outcome);
        true
    }

    /// Map on Home's receiver is `gps`, as of `now_ms` by the wall clock: the Map keeps what it
    /// reports and the position of its current fix, and a following camera moves onto it. Returns
    /// whether the Map changed; nothing on any other screen.
    pub fn heard(&mut self, gps: &Gps, now_ms: i64) -> bool {
        let Screen::Map(map) = &mut self.screen else { return false };
        if !matches!(map.of, MapOf::Home(_)) {
            return false;
        }
        let seen = MapOf::Home(Seen::of(&gps.view().status));
        // The current fix only: one the receiver has lost is no position.
        let fix = gps.fix_run(now_ms).and(gps.latest()).map(|(fix, _)| fix);
        let here = fix.and_then(|fix| Some(World::of(TrailPoint { lat: fix.lat?, lon: fix.lon? })));
        let before = (std::mem::replace(&mut map.of, seen), map.here, map.camera.center);
        map.place(here);
        (map.of.clone(), map.here, map.camera.center) != before
    }

    /// The trail fills `extent` as of now: the Map keeps it, and a finished capture's following
    /// camera fits it. Nothing on any other screen.
    pub fn bound(&mut self, extent: Option<Extent>) {
        let Screen::Map(map) = &mut self.screen else { return };
        if map.extent == extent {
            return;
        }
        map.extent = extent;
        if map.camera.following && matches!(map.of, MapOf::Saved { .. }) {
            map.follow();
        }
    }

    /// Home: the cursor moves, left and right change the link or the scan mode on its row, and A
    /// picks.
    fn on_home(&mut self, cursor: HomeItem, button: Buttons) -> Effect {
        let items = home_items(self.link);
        let at = items.iter().position(|&item| item == cursor).unwrap_or(0);
        let moved = match button {
            Buttons::UP => at.saturating_sub(1),
            Buttons::DOWN => at + 1,
            Buttons::LEFT | Buttons::RIGHT if cursor == HomeItem::Link => {
                return self.change_link(button == Buttons::RIGHT);
            }
            Buttons::LEFT | Buttons::RIGHT if cursor == HomeItem::Start => {
                // The screen stays as it is, so `go` would see no change.
                self.scan_bluetooth = !self.scan_bluetooth;
                return Effect::Redraw;
            }
            Buttons::A => return self.pick_home(cursor),
            _ => return Effect::None,
        };
        let effect = self.go(Screen::Home { cursor: items.get(moved).copied().unwrap_or(cursor) });
        // Only the link's row steps it, so a move with one stepped leaves that row.
        if effect == Effect::Redraw && std::mem::take(&mut self.link_stepped) {
            return Effect::SaveLink(self.link);
        }
        effect
    }

    /// A on Home's `item`.
    fn pick_home(&mut self, item: HomeItem) -> Effect {
        let (screen, effect) = match item {
            HomeItem::Link => return self.change_link(true),
            HomeItem::Pair => (Screen::Readying(Borrow::Bluetooth), Effect::Pair),
            HomeItem::Start => {
                // With no device nothing connects, and the loop may refuse the start on Home (the
                // module's `//!`).
                let screen = match self.link {
                    HomeLink::None => HOME_START,
                    HomeLink::Usb | HomeLink::Bluetooth => Screen::Connecting,
                };
                (screen, Effect::StartCapture { bluetooth: self.scan_bluetooth })
            }
            HomeItem::Map => (Screen::Readying(Borrow::Settings), Effect::OpenHomeMap),
            HomeItem::Captures => {
                // Home's notice is Home's: the loop says what Captures needs once it is read.
                self.notice = None;
                return Effect::OpenCaptures { cursor: 0 };
            }
            HomeItem::Settings => return Effect::OpenOwnSettings,
            HomeItem::Exit => return Effect::Quit,
        };
        self.notice = None;
        self.screen = screen;
        effect
    }

    /// Say `not deleted`, then how an upload ended when the confirm showed that.
    fn say_not_deleted(&mut self, now: Option<i64>) {
        let ended = self.says(NoticeKind::UploadEnded, now).then(|| self.notice.take()).flatten();
        match ended {
            Some(ended) => {
                let text = format!("{}; {}", wording::NOT_DELETED, ended.text);
                self.say_as(text, now, Tone::Fault, NoticeKind::UploadEnded);
            }
            None => self.say(wording::NOT_DELETED.to_owned(), now),
        }
    }

    /// Show the link before or, with `next`, after the one shown. Leaving the row saves it.
    fn change_link(&mut self, next: bool) -> Effect {
        self.link = self.link.step(next);
        self.link_stepped = true;
        self.notice = None;
        Effect::Redraw
    }

    /// A on the captures' row `cursor`: "Upload all new", a delete's confirm, or the capture's
    /// actions.
    fn pick_capture(&mut self, list: Vec<CaptureRow>, cursor: usize, now: Option<i64>) -> Effect {
        let what = match cursor {
            0 => {
                let paths = list.iter().map(|row| row.path.clone()).collect();
                self.screen = upload_screen(Back::Captures { list, cursor: 0 });
                return Effect::Upload(Target::AllNew(paths));
            }
            CAPTURES_DELETE_DBS if list.is_empty() => {
                self.screen = Screen::Captures { list, cursor };
                self.say(wording::NO_CAPTURES_TO_DELETE.to_owned(), now);
                return Effect::Redraw;
            }
            CAPTURES_DELETE_DBS => Deleting::Dbs,
            // Asked with no captures too: an export outlives its capture, and the list cannot
            // see it.
            CAPTURES_DELETE_EXPORTS => Deleting::Exports,
            CAPTURES_DELETE_BOTH => Deleting::DbsAndExports,
            _ => {
                let at = cursor - CAPTURES_FIRST;
                self.screen = Screen::CaptureActions { list, at, cursor: 0 };
                return Effect::Redraw;
            }
        };
        self.screen = Screen::ConfirmDelete { list, what, cursor: 0 };
        Effect::Redraw
    }

    /// A or B on the upload's page at `stage`, with no stop confirm's say in it.
    fn on_upload(&mut self, stage: PageStage, a: bool, now: Option<i64>) -> Effect {
        match (stage, a) {
            (PageStage::Working, false) => self.leave_upload(Effect::CancelUpload),
            (PageStage::Confirm, true) => Effect::SendUpload,
            (PageStage::Confirm, false) => {
                self.say(wording::NOT_UPLOADED.to_owned(), now);
                self.leave_upload(Effect::CancelUpload)
            }
            (PageStage::Sending { .. }, false) => self.leave_upload(Effect::Redraw),
            (PageStage::Ended, _) => {
                let Screen::Upload { back, .. } = &mut self.screen else { return Effect::None };
                // The captures are read again, for each site's new last upload.
                if let Back::Captures { cursor, .. } = back {
                    return Effect::OpenCaptures { cursor: *cursor };
                }
                self.leave_upload(Effect::Redraw)
            }
            _ => Effect::None,
        }
    }

    /// Return from the upload's page to where it was asked from, and answer `effect`.
    fn leave_upload(&mut self, effect: Effect) -> Effect {
        if let Screen::Upload { back, .. } = &mut self.screen {
            let nowhere = Back::Captures { list: Vec::new(), cursor: 0 };
            self.screen = std::mem::replace(back, nowhere).screen();
        }
        effect
    }

    /// A on the node in slot `index`: the confirm when it can be power-cycled, or a notice saying
    /// why not. A node needs only its slot: one that has stopped heartbeating, or never has, is
    /// what a power-cycle is for.
    fn ask_power_cycle(&mut self, index: u8, view: Option<&View>) -> Effect {
        let Some(view) = view else { return Effect::None };
        let Some(row) = view.nodes.iter().find(|node| node.slot.index == index) else {
            return Effect::None;
        };
        // A device with no carrier is refused here, so it is never sent a request it can only
        // refuse.
        let why = match row.power_cycle {
            PowerCycle::NotConnected => wording::NOT_CONNECTED,
            PowerCycle::NoCarrier => NO_CARRIER,
            PowerCycle::Allowed => {
                // The view gives only an index that names a slot.
                let Some(slot) = Slot::from_u8(row.slot.index) else { return Effect::None };
                self.notice = None;
                self.screen = Screen::PowerCycle { index, slot, label: row.slot.label.clone() };
                return Effect::Redraw;
            }
        };
        self.say(why.to_owned(), Some(view.now_ms));
        Effect::Redraw
    }

    /// Put `next` up: a redraw when it differs.
    fn go(&mut self, next: Screen) -> Effect {
        if next == self.screen {
            return Effect::None;
        }
        self.screen = next;
        Effect::Redraw
    }
}

/// A on a delete's confirm for `what` over `list`, `cursor` on its item: the delete to run. The
/// screen stays until the loop reads the captures again.
fn confirm_delete(list: &[CaptureRow], what: Deleting, cursor: usize) -> Effect {
    let every = || list.iter().map(|row| row.path.clone()).collect();
    let (captures, exports, cursor) = match what {
        Deleting::One(at) => {
            let Some(row) = list.get(at) else { return Effect::None };
            let exports = if cursor == 1 && !row.exports.is_empty() {
                Exports::These(row.exports.clone())
            } else {
                Exports::None
            };
            (vec![row.path.clone()], exports, at + CAPTURES_FIRST)
        }
        Deleting::Dbs => (every(), Exports::None, CAPTURES_DELETE_DBS),
        Deleting::Exports => (Vec::new(), Exports::All, CAPTURES_DELETE_EXPORTS),
        Deleting::DbsAndExports => (every(), Exports::All, CAPTURES_DELETE_BOTH),
    };
    Effect::Delete { captures, exports, cursor }
}

/// An upload's screen, up from the press while the loop starts it.
fn upload_screen(back: Back) -> Screen {
    let page = Page {
        title: wording::PREPARING_TITLE.to_owned(),
        lines: vec![(wording::PREPARING.to_owned(), Tone::Text)],
        stage: PageStage::Working,
    };
    Screen::Upload { page, scroll: 0, back, stop: StopConfirm::Closed }
}

/// The Exported screen while the export of `list[at]` runs.
fn exporting_screen(list: Vec<CaptureRow>, at: usize) -> Screen {
    let page = Page {
        title: wording::EXPORTING_TITLE.to_owned(),
        lines: vec![(wording::EXPORTING.to_owned(), Tone::Text)],
        stage: PageStage::Working,
    };
    Screen::Exported { page, scroll: 0, list, at }
}

/// The value before or, with `next`, after `screen` in [`PagerScreen::ALL`], wrapping past either
/// end.
fn step_pager_screen(screen: PagerScreen, next: bool) -> PagerScreen {
    let len = PagerScreen::ALL.len();
    let index = PagerScreen::ALL.iter().position(|&s| s == screen).unwrap_or(0);
    PagerScreen::ALL[if next { index + 1 } else { index + len - 1 } % len]
}

/// Move `scroll` one line up or down `page`'s lines: a redraw when it moved.
fn scroll_page(page: &Page, scroll: &mut usize, up: bool) -> Effect {
    let last = page.lines.len().saturating_sub(1);
    let moved = if up { (*scroll).min(last).saturating_sub(1) } else { (*scroll + 1).min(last) };
    let changed = moved != *scroll;
    *scroll = moved;
    redraw_if(changed)
}

/// Move `scroll` `rows` lines, a screenful, up or down `page`'s lines, kept within them as
/// [`scroll_page`] keeps it: a redraw when it moved.
fn page_by(page: &Page, scroll: &mut usize, rows: usize, up: bool) -> Effect {
    let last = page.lines.len().saturating_sub(1);
    let from = (*scroll).min(last);
    let moved = if up { from.saturating_sub(rows) } else { (from + rows).min(last) };
    let changed = moved != *scroll;
    *scroll = moved;
    redraw_if(changed)
}

/// One zoom step on `map`, closer with `closer`. A zoom keeps following the position; on a
/// finished capture following is the fit, which the next read would put back, so the zoom stops
/// it. Returns whether the zoom moved.
fn zoom(map: &mut MapScreen, closer: bool) -> bool {
    let moved = map.camera.step_zoom(closer);
    if moved && matches!(map.of, MapOf::Saved { .. }) {
        map.camera.following = false;
    }
    moved
}

/// The position `position` gives, when it is located.
fn located(position: &wartui_app::view::PositionView) -> Option<World> {
    Some(World::of(TrailPoint { lat: position.lat?, lon: position.lon? }))
}

/// A redraw when `changed`.
const fn redraw_if(changed: bool) -> Effect {
    if changed { Effect::Redraw } else { Effect::None }
}

/// The slot the fleet shows selected: `selected` when a node sits there, else the lowest slot that
/// has one, or `None` with no node.
#[must_use]
pub fn present(selected: u8, view: &View) -> Option<u8> {
    let slots = || view.nodes.iter().map(|node| node.slot.index);
    slots().find(|&slot| slot == selected).or_else(|| slots().min())
}

/// The present cell the d-pad reaches from `selected`: the nearest one along its row for LEFT and
/// RIGHT, and the one nearest its column in the other row for UP and DOWN.
fn step(selected: u8, dpad: Buttons, view: &View) -> Option<u8> {
    let from = present(selected, view)?;
    let (row, col) = (from / GRID_COLUMNS, from % GRID_COLUMNS);
    let slots = view.nodes.iter().map(|node| node.slot.index);
    let at = |slot: u8| (slot / GRID_COLUMNS, slot % GRID_COLUMNS);
    let picked = match dpad {
        Buttons::LEFT => slots.filter(|&s| at(s).0 == row && at(s).1 < col).max(),
        Buttons::RIGHT => slots.filter(|&s| at(s).0 == row && at(s).1 > col).min(),
        Buttons::UP => slots.filter(|&s| at(s).0 < row).min_by_key(|&s| (at(s).1.abs_diff(col), s)),
        Buttons::DOWN => {
            slots.filter(|&s| at(s).0 > row).min_by_key(|&s| (at(s).1.abs_diff(col), s))
        }
        _ => None,
    };
    // Off the edge, the selection stays, and settles on a present cell.
    Some(picked.unwrap_or(from))
}

/// The node before or, with `next`, after the one in slot `index`, by slot.
fn neighbor(index: u8, next: bool, view: &View) -> Option<u8> {
    let slots = view.nodes.iter().map(|node| node.slot.index);
    if next { slots.filter(|&s| s > index).min() } else { slots.filter(|&s| s < index).max() }
}

/// The Map the Keep page `page` came from, as it was, with `followed`, the trail follower's last
/// report, when it is on its trail: one that came while the page was up shows.
fn back_from_keep(followed: Option<Report>, page: &KeepPage) -> Screen {
    let mut map = page.map.clone();
    if let Some(report) = followed
        && map.epoch == Some(report.epoch)
    {
        map.read = Some(report.outcome);
    }
    Screen::Map(Box::new(map))
}
