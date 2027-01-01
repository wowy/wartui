//! The Settings tab: the shared form's rows, the phone's first and the device's below, the API
//! keys, the excluded SSIDs, the SD card's format and the units.
//!
//! **The rules are the shared form's** (`wartui_app::settings::form`), which the TUI and the Pager
//! hold too. This module adds what a phone does that they do not: it types a key or an SSID, keeps
//! its form for the app's life, applies with no device connected, and saves a key and the
//! excluded list at once.
//!
//! **The device's rows stay staged in the app core until Apply or Discard.** [`Tab`] holds the
//! form and the form as last seeded; the tab is dirty while they differ. Comparing with the last
//! seed, not with a fresh one, is what lets an unstaged form follow a value the device reports.
//! Every new view seeds the form again, so the rows follow the device. A staged device row holds
//! the whole form as it is: it stepped from the value it shows.
//!
//! **The phone's rows, wait for gps and remember, save at once when flipped**, as a key and the
//! excluded list do. They sit on another screen than the device's rows, which settle on their own
//! Apply, so an Apply on one must not settle what the other staged; and neither needs a device.
//! The save goes through `Settings::save` with every device row left out and the keys and the list
//! as saved, so it writes nothing else and needs no engine. Remember switches whether or not the
//! write lands. The form and its seed then both take each row as in force, so a phone row never
//! makes the tab dirty, and a failed save shows what holds. A landed flip of wait for gps says it
//! holds from the next scan, since the row shows no such thing; a failed save says so.
//!
//! **An API key is never staged: SET and CLEAR save it at once**, through
//! `Settings::save_api_keys`, a step an operator cannot miss. Nothing running holds the keys, since
//! an upload reads them from the saved settings, so the save needs no engine and is safe mid-capture.
//! On a save the form and its seed, held or not, both take the saved keys, and every later seed
//! comes from the saved settings. So the keys never make the tab dirty, and an Apply's edit carries
//! the saved keys and writes nothing old back. A failed save changes nothing in the tab.
//!
//! **The excluded list is never staged either: ADD and REMOVE put it in force at once**, since the
//! list's page shows no Apply. They go where Apply would: through the live `Controls`'
//! `apply_excluded`, which puts the list in the phone's engine and saves it alone, or with no device through
//! `Settings::save_excluded`. Between the two, nothing takes it, and the edit is refused with
//! Apply's notice. REMOVE names the SSID, not its row, so a repeated removal matches nothing and
//! does nothing. The form and its seed both take the new list, so it never makes the tab dirty,
//! Apply carries it unchanged and Discard keeps it. A busy engine or, with no device, a failed
//! save changes nothing; a list sent is in force whether or not it saved, so the tab takes it.
//! While connecting no engine runs, so an edit is saved as with no device; the watch's engine
//! starts from the saved list once the device announces itself, and its first view seeds the
//! list.
//!
//! **A stored setting that could not be used costs that setting alone, and the tab names it**
//! ([`SettingsModel::faults`]). Its default is in force. A line stays until a save writes its
//! setting, or the app is launched again.
//!
//! **An excluded list that could not be read locks what applies it**, since the empty list in force
//! would record and send the networks the operator excluded. The Scan tab's Start, an upload and a
//! CSV share each say so, and so does an ADD or a REMOVE ([`SettingsModel::excluded_lock`]). A
//! capture's database is shared whole either way, and a delete sends nothing, so both stay open.
//! `StartNewExcluded` asks, and its yes saves an empty list in place of the lost one, which ends
//! the locks once it lands. It needs no engine: none has recorded with the list, and one that runs
//! holds an empty list already. So it works at every stage, and a device arriving or going leaves
//! its confirm open, as Discard does.
//!
//! **A save that lands says nothing**, for a key and for the excluded list alike: the page shows
//! the masked key or the list, which is the confirmation. A failed save and a refusal say so.
//!
//! **The device arriving or going seeds the form again whatever is staged.** A staged device row
//! is dropped, since it stepped from a value the new form no longer holds, and the format confirm
//! closes, since its yes would format whatever card is in then. The notice says what was dropped.
//! The device arrives with its first view, not with the stage, so the rows seed from what it
//! reports.
//!
//! **With no device, the model locks every device row `no device` itself.** `Form::offline` leaves
//! the rate unlocked, and the form would step it. A step on a row the model locks or hides is
//! ignored. A capture with no device reads the same, though it has a view ([`device`]), and its
//! engine takes the excluded list as any capture's does. The gps update rate row shows only while
//! the device's receiver talks, the rule the Device tab's receiver card follows. A rate staged as
//! the row hides steps back to the seeded rate, so an Apply never sends a row the operator cannot
//! see.
//!
//! **While an update runs, the model locks every device row `an update is running`.** The update
//! holds the link, so nothing would take a step or an Apply. The form keeps what it staged, since
//! `device` still reads the frozen view, and a step on a locked row is ignored as with no device.
//!
//! **Apply is one call through the live `Controls`.** `Controls::apply` saves every row of the
//! edit, the excluded list in force included, and sends the engine no list. A busy engine leaves
//! everything staged. With no device, Apply saves through `Settings::save` and seeds the form from
//! the saved settings.
//!
//! **While a device's link is down, Apply sends and saves nothing and leaves everything staged.**
//! `Controls::apply` would take the edit all the same, and the Bluetooth transport drops what was
//! queued before the device's next `Ready`, so the rows would read as applied and never reach the
//! device. The same Apply goes through once the link is back. A list ADD or REMOVE needs no link,
//! since the phone's engine holds the list.
//!
//! **A live Apply holds the form it applied until the device's reports show it.** The device
//! reports a row a status or two after the engine sends it, so a fresh seed would show the old
//! value, clean, and a step would start from it. The applied form is both the form and its seed
//! until a fresh seed shows every row the Apply sent, the device arrives or goes, or [`HOLD_FOR`]
//! passes. A step steps the held form. A list ADD or REMOVE sent holds the list the same way, on
//! a deadline of its own: a list edit never extends an Apply's hold on its rows, so a row the
//! device never confirms shows as applied for no longer than [`HOLD_FOR`].
//!
//! An Apply during the hold sends `Form::edit`, whose seeds are the reported values, so the rows
//! applied go again. That is harmless: the device stores each setting it is sent, and takes a start
//! in the mode it scans in as nothing. A row moved back to its reported value is left out of
//! `Form::edit` though the device holds the Apply's, so the Apply sends every row that differs from
//! the held form too.
//!
//! **No whole key crosses back to the phone, and no key text or excluded SSID reaches a log.** The
//! model shows each key through `mask_key`, as the TUI does, so a screen share does not leak one.
//! [`KeysShown`]'s `Debug` says only whether each is set, and [`SettingsIntent`]'s names a key
//! without its text and prints no SSID: an excluded SSID is often the operator's home or office
//! network.
//!
//! **Units are the phone's choice**, sent at start and on change. Nothing stores them here, and
//! they change only how [`wording`] words a length, a speed or a temperature.
//!
//! **So are the phone's Wi-Fi, Bluetooth and cell towers as sources** (`SetPhoneWifi`,
//! `SetPhoneBluetooth`, `SetPhoneCell`). Nothing stores any of them here, each is off until the
//! phone says, and each holds from the next capture's start (`app`'s `//!`).

use std::fmt;
use std::time::Duration;

use tokio::time::Instant;
use wartui_app::session::Controls;
use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::settings::{ApiKeys, Settings, SettingsEdit, mask_key};
use wartui_app::view::{HostShown, SdShown, View};
use wartui_core::engine::Snapshot;
use wartui_proto::mac::Mac;

use crate::flow::Stage;
use crate::model::{TextLine, Tone};
use crate::wording;
use crate::wording::settings as words;
use crate::wording::update as update_words;

/// What the Settings tab shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsModel {
    /// Each row shown, the phone's first.
    pub rows: Vec<RowCard>,
    /// The device's rows' title: `device 96:C4`. `None` with no device.
    pub bridge_title: Option<TextLine>,
    /// Each API key, masked. Never its whole text.
    pub keys: KeysShown,
    /// The excluded SSIDs in force.
    pub excluded: Vec<String>,
    /// Why the last SSID added was refused, until the next add, remove, apply or discard.
    pub excluded_refusal: Option<TextLine>,
    /// A device row is staged. The phone's rows, a key and the excluded list are saved at once,
    /// never staged.
    pub dirty: bool,
    /// The card's line: `SD 29.7 GB, 29.6 GB free`. `None` with no slot or no device.
    pub sd: Option<TextLine>,
    /// A format can be asked for: a card is in, no format runs, and the link is up.
    pub can_format_sd: bool,
    /// `Some` while a format awaits its yes.
    pub sd_format: Option<Confirm>,
    /// How lengths, speeds and temperatures are worded.
    pub units: Units,
    /// A line per stored setting that could not be read or used, each saying what holds or what to
    /// do. The device remembered is one line, however much of it failed.
    pub faults: Vec<TextLine>,
    /// Why the excluded list takes no change: the stored one could not be read. `Some` until a new
    /// list is started, and `StartNewExcluded` is offered only then.
    pub excluded_lock: Option<TextLine>,
    /// `Some` while starting a new excluded list awaits its yes. Its `line` is what the yes gives
    /// up, not the question: each app asks that in its own title above it.
    pub new_excluded: Option<Confirm>,
}

/// One row of the Settings tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowCard {
    /// Which row: the phone labels it.
    pub row: Row,
    /// The phone's or the device's.
    pub group: Group,
    /// How it is drawn.
    pub kind: RowKind,
    /// Its value: `US`, `40%`, `on`. Empty while the row holds none.
    pub value: TextLine,
    /// Why it holds no value: `no device`, `no fan`, `even plan`, `no slot`.
    pub lock: Option<TextLine>,
    /// A step down changes it.
    pub can_step_down: bool,
    /// A step up changes it.
    pub can_step_up: bool,
    /// What its staged value means: wardrive esp on is `any phone in range can connect`.
    pub note: Option<TextLine>,
}

/// Whose a row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// The phone's: wait for gps and remember.
    Phone,
    /// The device's.
    Bridge,
}

/// How a row is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// It steps through values.
    Stepper,
    /// It flips, on any non-zero step. `on` is false with no value.
    Switch { on: bool },
}

/// An API key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyName {
    /// WDGWars' key.
    Wdgwars,
    /// WiGLE's API Name.
    WigleName,
    /// WiGLE's API Token.
    WigleToken,
}

/// Each saved API key as the page shows it, through `mask_key`: `abc••••••456`. `None` when the
/// key is not set. `Debug` says only whether each is set (the module's `//!`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct KeysShown {
    /// WDGWars' key.
    pub wdgwars: Option<String>,
    /// WiGLE's API Name.
    pub wigle_name: Option<String>,
    /// WiGLE's API Token.
    pub wigle_token: Option<String>,
}

impl KeysShown {
    /// `keys`, each masked.
    fn of(keys: &ApiKeys) -> Self {
        let shown = |key: &str| (!key.is_empty()).then(|| mask_key(key));
        Self {
            wdgwars: shown(&keys.wdgwars),
            wigle_name: shown(&keys.wigle_name),
            wigle_token: shown(&keys.wigle_token),
        }
    }
}

impl fmt::Debug for KeysShown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Even masked, a key shows up to six of its characters.
        let shown = |key: &Option<String>| if key.is_some() { "set" } else { "unset" };
        f.debug_struct("KeysShown")
            .field("wdgwars", &format_args!("{}", shown(&self.wdgwars)))
            .field("wigle_name", &format_args!("{}", shown(&self.wigle_name)))
            .field("wigle_token", &format_args!("{}", shown(&self.wigle_token)))
            .finish()
    }
}

/// A confirm awaiting its yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    /// What the yes takes.
    pub ticket: u64,
    /// What the yes answers: the question itself for a format, `erase everything on the 29.7 GB
    /// card?`, and what is given up for a new excluded list.
    pub line: TextLine,
}

/// How lengths, speeds and temperatures are worded. Meters and Celsius by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Units {
    /// Lengths, and speeds with them.
    pub distance: Distance,
    /// Temperatures.
    pub temperature: Temperature,
}

/// Lengths in meters or feet, and speeds in km/h or mph with them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Distance {
    #[default]
    Meters,
    Feet,
}

/// Temperatures in Celsius or Fahrenheit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Temperature {
    #[default]
    Celsius,
    Fahrenheit,
}

/// What the Settings tab asks for. `Debug` never prints a key's text or an SSID.
#[derive(Clone, PartialEq, Eq)]
pub enum SettingsIntent {
    /// Step `row` by `delta`. A switch flips on any non-zero `delta`. A device row is staged; a
    /// phone row is saved at once.
    Step { row: Row, delta: i8 },
    /// Save `key` as `text`, trimmed, at once; an empty text clears it. Nothing staged moves.
    SetKey { key: KeyName, text: String },
    /// Add an SSID to the excluded list, and put the list in force at once. Nothing staged moves.
    AddExcluded(String),
    /// Remove this SSID, its first exact match, from the excluded list, and put the list in force
    /// at once. With none matching it does nothing. Nothing staged moves.
    RemoveExcluded(String),
    /// Word lengths, speeds and temperatures in these units.
    SetUnits(Units),
    /// Run the phone's Wi-Fi as a source of the captures started from now on.
    SetPhoneWifi(bool),
    /// Run the phone's Bluetooth as the source of Bluetooth in the captures started with it from
    /// now on.
    SetPhoneBluetooth(bool),
    /// Record the cell towers the phone hears in the captures started from now on, with Bluetooth
    /// or without.
    SetPhoneCell(bool),
    /// Put what is staged in force, and save it.
    Apply,
    /// Drop what is staged.
    Discard,
    /// Ask to format the SD card. Nothing is sent until `ConfirmFormatSd`.
    FormatSd,
    /// The operator's yes to the format confirm showing `ticket`.
    ConfirmFormatSd { ticket: u64 },
    /// Drop the format confirm.
    CancelFormatSd,
    /// Ask to start an empty excluded list in place of one that could not be read. Nothing is saved
    /// until `ConfirmNewExcluded`. Ignored while the list is readable.
    StartNewExcluded,
    /// The operator's yes to the new list's confirm showing `ticket`. Any other ticket does
    /// nothing.
    ConfirmNewExcluded { ticket: u64 },
    /// Drop the new list's confirm.
    CancelNewExcluded,
}

impl fmt::Debug for SettingsIntent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Step { row, delta } => {
                f.debug_struct("Step").field("row", row).field("delta", delta).finish()
            }
            // The text is a key: name the key alone (the module's `//!`).
            Self::SetKey { key, text: _ } => {
                f.debug_struct("SetKey").field("key", key).finish_non_exhaustive()
            }
            // The SSID is often the operator's own network (the module's `//!`).
            Self::AddExcluded(_) => f.write_str("AddExcluded(..)"),
            Self::RemoveExcluded(_) => f.write_str("RemoveExcluded(..)"),
            Self::SetUnits(units) => f.debug_tuple("SetUnits").field(units).finish(),
            Self::SetPhoneWifi(on) => f.debug_tuple("SetPhoneWifi").field(on).finish(),
            Self::SetPhoneBluetooth(on) => f.debug_tuple("SetPhoneBluetooth").field(on).finish(),
            Self::SetPhoneCell(on) => f.debug_tuple("SetPhoneCell").field(on).finish(),
            Self::Apply => f.write_str("Apply"),
            Self::Discard => f.write_str("Discard"),
            Self::FormatSd => f.write_str("FormatSd"),
            Self::ConfirmFormatSd { ticket } => {
                f.debug_struct("ConfirmFormatSd").field("ticket", ticket).finish()
            }
            Self::CancelFormatSd => f.write_str("CancelFormatSd"),
            Self::StartNewExcluded => f.write_str("StartNewExcluded"),
            Self::ConfirmNewExcluded { ticket } => {
                f.debug_struct("ConfirmNewExcluded").field("ticket", ticket).finish()
            }
            Self::CancelNewExcluded => f.write_str("CancelNewExcluded"),
        }
    }
}

/// Every row, in the order the tab shows them: the phone's, then the device's.
const ROWS: [Row; 10] = [
    Row::WaitForFix,
    Row::RememberBridge,
    Row::Pool,
    Row::Planner,
    Row::SparseNodes,
    Row::Fan,
    Row::WardriveEsp,
    Row::SdLog,
    Row::SdSpeed,
    Row::GpsRate,
];

/// Whose `row` is.
pub(crate) const fn group(row: Row) -> Group {
    match row {
        Row::WaitForFix | Row::RememberBridge => Group::Phone,
        Row::Pool
        | Row::Planner
        | Row::SparseNodes
        | Row::Fan
        | Row::WardriveEsp
        | Row::SdLog
        | Row::SdSpeed
        | Row::GpsRate => Group::Bridge,
    }
}

/// The view of the device the tab reads, or `None` with no device: before it has announced
/// itself, with no view yet, and in a capture with none, whose view is the phone's own.
pub(crate) fn device(stage: Stage, view: Option<&View>) -> Option<&View> {
    match stage {
        Stage::NoBridge | Stage::Connecting => None,
        Stage::Idle
        | Stage::WaitingForFix
        | Stage::Scanning
        | Stage::Stopping
        | Stage::Summary
        | Stage::Updating => view.filter(|view| view.link.host != HostShown::None),
    }
}

/// Whether the tab hides `row`: the gps update rate, while the device's receiver does not talk.
pub(crate) fn hidden(row: Row, device: Option<&View>) -> bool {
    row == Row::GpsRate && device.and_then(wording::bridge_receiver).is_none()
}

/// Why a row holds no value: the form's lock, or an update running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Locked {
    Form(Lock),
    Updating,
}

/// Why `row` of `form` holds no value. With no device every device row is `NoBridge`, whatever
/// the form says, and while an update runs every device row is `Updating` (the module's `//!`).
fn lock(form: &Form, row: Row, device: Option<&View>, updating: bool) -> Option<Locked> {
    if updating && group(row) == Group::Bridge {
        return Some(Locked::Updating);
    }
    match device {
        Some(view) => form.lock(row, view),
        None => match group(row) {
            Group::Bridge => Some(Lock::NoBridge),
            Group::Phone => None,
        },
    }
    .map(Locked::Form)
}

/// The words for `locked`.
const fn locked_words(locked: Locked) -> &'static str {
    match locked {
        Locked::Form(lock) => words::lock(lock),
        Locked::Updating => update_words::UPDATE_RUNNING,
    }
}

/// Whether a step reaches `row`: it is neither hidden nor locked.
fn steps(form: &Form, row: Row, device: Option<&View>, updating: bool) -> bool {
    !hidden(row, device) && lock(form, row, device, updating).is_none()
}

/// The device's rows, as the form reads them: sparse nodes travel with the planner.
const DEVICE_ROWS: [Row; 7] =
    [Row::Pool, Row::Planner, Row::Fan, Row::WardriveEsp, Row::SdLog, Row::SdSpeed, Row::GpsRate];

/// Whether `a` and `b` hold the same value for `row`.
fn same(a: &Form, b: &Form, row: Row) -> bool {
    match row {
        Row::Pool => a.pool() == b.pool(),
        Row::Planner | Row::SparseNodes => a.planner() == b.planner(),
        Row::Fan => a.fan() == b.fan(),
        Row::WardriveEsp => a.wardrive_esp() == b.wardrive_esp(),
        Row::SdLog => a.sd_log() == b.sd_log(),
        Row::SdSpeed => a.sd_speed() == b.sd_speed(),
        Row::GpsRate => a.gps_rate() == b.gps_rate(),
        Row::RememberBridge => a.remember_bridge() == b.remember_bridge(),
        Row::WaitForFix => a.wait_for_fix() == b.wait_for_fix(),
    }
}

/// The device's rows `edit` sends.
fn rows_sent(edit: &SettingsEdit) -> Vec<Row> {
    [
        (Row::Pool, edit.pool.is_some()),
        (Row::Planner, edit.planner.is_some()),
        (Row::Fan, edit.fan.is_some()),
        (Row::WardriveEsp, edit.wardrive_esp.is_some()),
        (Row::SdLog, edit.sd_log.is_some()),
        (Row::SdSpeed, edit.sd_speed.is_some()),
        (Row::GpsRate, edit.gps_rate.is_some()),
    ]
    .into_iter()
    .filter_map(|(row, sent)| sent.then_some(row))
    .collect()
}

/// How long an Apply's rows, or a list sent, are held at most while the device's reports have yet
/// to show them.
pub(crate) const HOLD_FOR: Duration = Duration::from_secs(10);

/// What a live Apply or list edit put in force that the device's reports have yet to show (the
/// module's `//!`). Each part ends on its own.
#[derive(Debug, Default)]
struct Hold {
    /// An Apply's hold of the whole form: the device's rows it sent, which a report must show,
    /// and when it ends whatever the reports show. `None` while no Apply is held.
    form: Option<(Vec<Row>, Instant)>,
    /// When the hold of the excluded list sent ends, whatever the reports show. `None` while no
    /// list is held.
    list_until: Option<Instant>,
}

impl Hold {
    /// End each part that `seed`, a fresh seed, shows as `held` has it, or whose deadline has
    /// passed at `now`.
    fn end(&mut self, seed: &Form, held: &Form, now: Instant) {
        if let Some((rows, until)) = &self.form
            && (now >= *until || rows.iter().all(|&row| same(seed, held, row)))
        {
            self.form = None;
        }
        if self.list_until.is_some_and(|until| now >= until || seed.excluded() == held.excluded()) {
            self.list_until = None;
        }
    }
}

/// The device arriving or going, which seeds the form again whatever is staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Device {
    /// The device's first view arrived.
    Arrived,
    /// The device went: the link closed.
    Went,
}

/// What an Apply came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Applying {
    /// Done: say this.
    Done(TextLine),
    /// Something stays staged: say this.
    Staged(TextLine),
}

/// An edit to the excluded list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListEdit {
    /// Add this SSID.
    Add(String),
    /// Remove the first exact match of this SSID.
    Remove(String),
}

/// Where an edit to the excluded list goes.
pub(crate) enum Put<'a> {
    /// To the device through a watch's or a capture's controls, which save it too.
    Live(&'a Controls),
    /// Saved, with no device.
    Offline(&'a Settings),
    /// Nowhere, since nothing takes it now: say this.
    Refused(TextLine),
}

/// The Settings tab's state, which the app core holds for the app's life.
#[derive(Debug)]
pub(crate) struct Tab {
    /// The rows as edited.
    form: Form,
    /// The form as last seeded: the tab is dirty while `form` differs.
    seeded: Form,
    /// Why the last SSID added was refused.
    excluded_refusal: Option<TextLine>,
    /// The format confirm awaiting its yes.
    sd_format: Option<Confirm>,
    /// The new excluded list's confirm awaiting its yes.
    new_excluded: Option<Confirm>,
    /// The units the phone chose.
    units: Units,
    /// What a live Apply or list edit put in force that the device's reports have yet to show.
    hold: Hold,
}

impl Tab {
    /// The tab, seeded with `seed`.
    pub(crate) fn new(seed: Form) -> Self {
        Self {
            form: seed.clone(),
            seeded: seed,
            excluded_refusal: None,
            sd_format: None,
            new_excluded: None,
            units: Units::default(),
            hold: Hold::default(),
        }
    }

    /// Whether a device row is staged: the phone's rows, the keys and the list are never staged.
    pub(crate) fn dirty(&self) -> bool {
        self.form != self.seeded
    }

    /// The units the phone chose.
    pub(crate) fn units(&self) -> Units {
        self.units
    }

    /// Whether a device row is staged: it differs from the form as seeded or held.
    fn device_staged(&self) -> bool {
        DEVICE_ROWS.iter().any(|&row| !same(&self.form, &self.seeded, row))
    }

    /// Follow `seed`, a fresh seed of the form, at `now` (the module's `//!`). A staged device
    /// row holds the form as it is; otherwise the form takes `seed`, or the form held. When
    /// `device` arrived or went it takes `seed` whatever is staged, closes the format confirm, and
    /// the notice says what was dropped. While `rate_shown` is false a staged rate steps back.
    pub(crate) fn follow(
        &mut self,
        seed: Form,
        device: Option<Device>,
        rate_shown: bool,
        now: Instant,
    ) -> Option<TextLine> {
        if !rate_shown {
            self.unstage_rate();
        }
        let Some(device) = device else {
            self.hold.end(&seed, &self.seeded, now);
            if !self.device_staged() {
                let seed = self.held(seed);
                self.reseed(seed);
            }
            return None;
        };
        self.hold = Hold::default();
        let rows = self.device_staged();
        let format = self.sd_format.take().is_some();
        self.reseed(seed);
        words::dropped(device, rows, format).map(|text| TextLine::new(text, Tone::Warning))
    }

    /// `seed` as the hold has it: the form held or `seed`, with the list held or `seed`'s.
    fn held(&self, seed: Form) -> Form {
        let list = match self.hold.list_until {
            Some(_) => self.seeded.excluded(),
            None => seed.excluded(),
        }
        .to_vec();
        let mut held = match self.hold.form {
            Some(_) => self.seeded.clone(),
            None => seed,
        };
        if held.excluded() != list {
            set_excluded(&mut held, &list);
        }
        held
    }

    /// Step a staged rate back to the seeded one.
    fn unstage_rate(&mut self) {
        let seeded = self.seeded.gps_rate();
        while self.form.gps_rate() != seeded {
            let was = self.form.gps_rate();
            self.form.step(Row::GpsRate, if was < seeded { 1 } else { -1 });
            if self.form.gps_rate() == was {
                // At the end of the range: the seeded rate is past it.
                break;
            }
        }
    }

    /// Take `seed` as both the form and its seed, dropping what is staged.
    fn reseed(&mut self, seed: Form) {
        self.form = seed.clone();
        self.seeded = seed;
    }

    /// Stage a step of device row `row` by `delta`, unless the model locks or hides it, read
    /// against `device` and whether an update runs. A phone row is not staged: it goes to
    /// [`Self::save_phone_row`].
    pub(crate) fn step(&mut self, row: Row, delta: i8, device: Option<&View>, updating: bool) {
        if group(row) == Group::Bridge && steps(&self.form, row, device, updating) {
            self.form.step(row, delta);
        }
    }

    /// Flip phone row `row` on any non-zero `delta` and save it through `settings` at once, with
    /// `connected` the device a link has announced, remembered when remember turns on (the
    /// module's `//!`). The form and its seed then take the phone's rows as in force. Returns the
    /// notice: wait for gps saved says when it holds, a failed save says so, and anything else
    /// says nothing.
    pub(crate) fn save_phone_row(
        &mut self,
        row: Row,
        delta: i8,
        settings: &Settings,
        connected: Option<Mac>,
    ) -> Option<TextLine> {
        if delta == 0 || group(row) != Group::Phone {
            return None;
        }
        let mut flipped = self.form.clone();
        flipped.step(row, delta);
        let saved = settings.saved();
        let edit = SettingsEdit {
            // Nothing of the device's goes in, staged or not, and the rate stays as saved.
            pool: None,
            planner: None,
            fan: None,
            wardrive_esp: None,
            sd_log: None,
            sd_speed: None,
            gps_rate: None,
            // As saved, so the write changes nothing but the row.
            api_keys: saved.api_keys,
            excluded_ssids: saved.excluded_ssids,
            ..flipped.edit()
        };
        let moved = edit.wait_for_fix != saved.gps.waits_for_fix();
        let result = settings.save(&edit, connected);
        self.follow_phone_rows(settings);
        match result {
            Ok(_) => (row == Row::WaitForFix && moved).then(words::wait_for_fix_saved),
            Err(error) => {
                tracing::warn!(%error, ?row, "setting not saved");
                Some(words::saved(false))
            }
        }
    }

    /// Make the phone's rows in the form and its seed what is in force: remember as the device
    /// memory holds it, wait for gps as saved.
    fn follow_phone_rows(&mut self, settings: &Settings) {
        let remember = settings.memory().is_enabled();
        let wait = settings.saved().gps.waits_for_fix();
        for form in [&mut self.form, &mut self.seeded] {
            if form.remember_bridge() != remember {
                form.step(Row::RememberBridge, 1);
            }
            if form.wait_for_fix() != wait {
                form.step(Row::WaitForFix, 1);
            }
        }
    }

    /// Save `key` as `text`, trimmed, through `settings`, at once; an empty text clears it (the
    /// module's `//!`). On a save the form and its seed take the saved keys; a failed one changes
    /// nothing. Returns the notice when the save failed; a save that lands, or a key saved as
    /// `text` already, says nothing (the module's `//!`).
    pub(crate) fn save_key(
        &mut self,
        settings: &Settings,
        key: KeyName,
        text: &str,
    ) -> Option<TextLine> {
        let saved = settings.saved().api_keys;
        let mut keys = saved.clone();
        let text = text.trim();
        let field = match key {
            KeyName::Wdgwars => &mut keys.wdgwars,
            KeyName::WigleName => &mut keys.wigle_name,
            KeyName::WigleToken => &mut keys.wigle_token,
        };
        text.clone_into(field);
        if keys == saved {
            return None;
        }
        match settings.save_api_keys(&keys) {
            Ok(_) => {
                let keys = settings.saved().api_keys;
                self.form.api_keys_mut().clone_from(&keys);
                *self.seeded.api_keys_mut() = keys;
                None
            }
            Err(error) => {
                tracing::warn!(%error, ?key, "API key not saved");
                Some(words::key_not_saved(key))
            }
        }
    }

    /// Make `edit` to the excluded list and put the new list in force through `put`, at `now`
    /// (the module's `//!`). On success the form and its seed both take it, and a list sent is
    /// held. Returns the notice when nothing takes the list or it is not saved. A list put in
    /// force and saved says nothing (the module's `//!`), and so does an edit refused, which says
    /// why in `excluded_refusal`, or one that matches no SSID to remove.
    pub(crate) fn edit_excluded(
        &mut self,
        edit: ListEdit,
        put: Put<'_>,
        now: Instant,
    ) -> Option<TextLine> {
        self.excluded_refusal = None;
        let mut next = self.form.clone();
        match edit {
            ListEdit::Add(ssid) => {
                if let Err(refusal) = next.add_excluded(ssid) {
                    let line = TextLine::new(words::refusal(refusal), Tone::Warning);
                    self.excluded_refusal = Some(line);
                    return None;
                }
            }
            ListEdit::Remove(ssid) => {
                let index = next.excluded().iter().position(|listed| *listed == ssid)?;
                next.remove_excluded(index);
            }
        }
        let ssids = next.excluded();
        let (sent, saved) = match put {
            Put::Refused(line) => return Some(line),
            Put::Offline(settings) => (false, settings.save_excluded(ssids)),
            Put::Live(controls) => match controls.apply_excluded(ssids) {
                Ok(saved) => (true, saved),
                Err(_) => return Some(TextLine::new(wording::ENGINE_BUSY, Tone::Warning)),
            },
        };
        // A list sent is in force whether or not it saved.
        if sent || saved.is_ok() {
            set_excluded(&mut self.form, ssids);
            set_excluded(&mut self.seeded, ssids);
        }
        if sent {
            // On a deadline of its own, leaving an Apply's as it is (the module's `//!`).
            self.hold.list_until = Some(now + HOLD_FOR);
        }
        let error = saved.err()?;
        tracing::warn!(%error, "excluded ssids not saved");
        Some(words::excluded_not_saved(sent))
    }

    /// Set the units.
    pub(crate) fn set_units(&mut self, units: Units) {
        self.units = units;
    }

    /// Drop what is staged, and the format confirm, seeding the form with `seed`, or the form
    /// held.
    pub(crate) fn discard(&mut self, seed: Form) {
        self.excluded_refusal = None;
        self.sd_format = None;
        let seed = self.held(seed);
        self.reseed(seed);
    }

    /// Clear the SSID refusal, as every Apply does.
    pub(crate) fn clear_refusal(&mut self) {
        self.excluded_refusal = None;
    }

    /// The edit an Apply sends: `Form::edit`, and every device row that differs from the form as
    /// seeded or held (the module's `//!`).
    fn edit(&self) -> SettingsEdit {
        let (form, seeded) = (&self.form, &self.seeded);
        let moved = |row| !same(form, seeded, row);
        let mut edit = form.edit();
        if moved(Row::Pool) {
            edit.pool = form.pool();
        }
        if moved(Row::Planner) {
            edit.planner = form.planner();
        }
        if moved(Row::Fan) {
            edit.fan = form.fan();
        }
        if moved(Row::WardriveEsp) {
            edit.wardrive_esp = form.wardrive_esp();
        }
        if moved(Row::SdLog) {
            edit.sd_log = form.sd_log();
        }
        if moved(Row::SdSpeed) {
            edit.sd_speed = form.sd_speed();
        }
        if moved(Row::GpsRate) {
            edit.gps_rate = Some(form.gps_rate());
        }
        edit
    }

    /// Put what is staged in force through `controls`, against `snapshot`, and hold what went
    /// from `now` (the module's `//!`).
    pub(crate) fn apply_live(
        &mut self,
        controls: &Controls,
        snapshot: &Snapshot,
        now: Instant,
    ) -> Applying {
        self.clear_refusal();
        let until = now + HOLD_FOR;
        let edit = self.edit();
        match controls.apply(&edit, snapshot) {
            Ok(applied) => {
                self.seeded = self.form.clone();
                // A list held keeps its own deadline.
                self.hold.form = Some((rows_sent(&edit), until));
                if let Err(error) = &applied.saved {
                    tracing::warn!(%error, "settings not saved");
                }
                Applying::Done(words::applied(&edit, &applied))
            }
            Err(_) => Applying::Staged(TextLine::new(wording::ENGINE_BUSY, Tone::Warning)),
        }
    }

    /// Save what is staged through `settings`, with no device to tell, and seed the form from
    /// what was saved.
    pub(crate) fn apply_offline(&mut self, settings: &Settings) -> Applying {
        self.clear_refusal();
        let saved = settings.save(&self.form.edit(), None);
        if let Err(error) = &saved {
            tracing::warn!(%error, "settings not saved");
        }
        self.reseed(Form::offline(settings));
        Applying::Done(words::saved(saved.is_ok()))
    }

    /// Open the format confirm for a card of `card_mb`, under `ticket`.
    pub(crate) fn ask_format(&mut self, ticket: u64, card_mb: u32) {
        let line = TextLine::new(words::format_confirm(card_mb), Tone::Warning);
        self.sd_format = Some(Confirm { ticket, line });
    }

    /// Take the format confirm when it shows `ticket`; `false` leaves any other in place.
    pub(crate) fn take_format(&mut self, ticket: u64) -> bool {
        let shown = self.sd_format.as_ref().is_some_and(|confirm| confirm.ticket == ticket);
        if shown {
            self.sd_format = None;
        }
        shown
    }

    /// Drop the format confirm; `true` when one was open.
    pub(crate) fn cancel_format(&mut self) -> bool {
        self.sd_format.take().is_some()
    }

    /// Open the new excluded list's confirm under `ticket`.
    pub(crate) fn ask_new_excluded(&mut self, ticket: u64) {
        let line = TextLine::new(words::NEW_EXCLUDED_CONFIRM, Tone::Warning);
        self.new_excluded = Some(Confirm { ticket, line });
    }

    /// Take the new list's confirm when it shows `ticket`; `false` leaves any other in place.
    pub(crate) fn take_new_excluded(&mut self, ticket: u64) -> bool {
        self.new_excluded.take_if(|confirm| confirm.ticket == ticket).is_some()
    }

    /// Drop the new list's confirm.
    pub(crate) fn cancel_new_excluded(&mut self) {
        self.new_excluded = None;
    }
}

/// Make `form`'s excluded list `ssids`, through the form's own remove and add.
fn set_excluded(form: &mut Form, ssids: &[String]) {
    while form.remove_excluded(0).is_some() {}
    for ssid in ssids {
        // Each passed the check in this order already, so none is refused.
        if form.add_excluded(ssid.clone()).is_err() {
            tracing::debug!("an excluded SSID refused on a reseed");
        }
    }
}

/// The card's size, while a format can be asked for: a card is in, no format runs, the link is
/// up and `controls_live` says a watch or a capture takes commands.
pub(crate) fn can_format(device: Option<&View>, controls_live: bool) -> Option<u32> {
    let view = device?;
    match view.settings.sd {
        SdShown::Card { card_mb, can_format: true, .. } if view.link.up && controls_live => {
            Some(card_mb)
        }
        SdShown::Card { .. } | SdShown::NoBridge | SdShown::Waiting | SdShown::NoSlot => None,
    }
}

/// The card for `row` of `form`, or `None` while it is hidden.
fn card(form: &Form, row: Row, device: Option<&View>, updating: bool) -> Option<RowCard> {
    if hidden(row, device) {
        return None;
    }
    let locked = lock(form, row, device, updating);
    let value = match locked {
        Some(_) => String::new(),
        None => words::row_value(form, row).unwrap_or_default(),
    };
    let moves = |delta: i8| {
        let mut stepped = form.clone();
        stepped.step(row, delta);
        locked.is_none() && stepped != *form
    };
    let on = |value: Option<bool>| RowKind::Switch { on: locked.is_none() && value == Some(true) };
    let kind = match row {
        Row::WardriveEsp => on(form.wardrive_esp()),
        Row::SdLog => on(form.sd_log()),
        Row::RememberBridge => on(Some(form.remember_bridge())),
        Row::WaitForFix => on(Some(form.wait_for_fix())),
        Row::Pool | Row::Planner | Row::SparseNodes | Row::Fan | Row::SdSpeed | Row::GpsRate => {
            RowKind::Stepper
        }
    };
    let note = (row == Row::WardriveEsp && kind == RowKind::Switch { on: true })
        .then(|| TextLine::new(words::WARDRIVE_ESP_OPEN, Tone::Warning));
    Some(RowCard {
        row,
        group: group(row),
        kind,
        value: TextLine::new(value, Tone::Text),
        lock: locked.map(|locked| TextLine::new(locked_words(locked), Tone::Hint)),
        can_step_down: moves(-1),
        can_step_up: moves(1),
        note,
    })
}

/// The Settings tab at `stage`, over `settings`, from `view`, the watch's or the capture's latest.
/// `controls_live` says a watch or a capture takes commands.
#[must_use]
pub(crate) fn model(
    tab: &Tab,
    settings: &Settings,
    stage: Stage,
    view: Option<&View>,
    controls_live: bool,
) -> SettingsModel {
    let device = device(stage, view);
    let updating = stage == Stage::Updating;
    let form = &tab.form;
    SettingsModel {
        rows: ROWS.into_iter().filter_map(|row| card(form, row, device, updating)).collect(),
        bridge_title: device
            .and_then(|view| view.bridge.as_ref())
            .map(|bridge| TextLine::new(wording::device_name(&bridge.mac_tail), Tone::Text)),
        keys: KeysShown::of(form.api_keys()),
        excluded: form.excluded().to_vec(),
        excluded_refusal: tab.excluded_refusal.clone(),
        dirty: tab.dirty(),
        sd: device
            .and_then(|view| wording::sd(&view.settings.sd))
            .map(|sd| TextLine::new(sd, Tone::Text)),
        can_format_sd: can_format(device, controls_live).is_some(),
        sd_format: tab.sd_format.clone(),
        units: tab.units,
        faults: words::faults(&settings.faults()),
        excluded_lock: excluded_lock(settings),
        new_excluded: tab.new_excluded.clone(),
    }
}

/// Why the excluded list of `settings` takes no change, or `None` while it does.
pub(crate) fn excluded_lock(settings: &Settings) -> Option<TextLine> {
    settings
        .excluded_unreadable()
        .then(|| TextLine::new(words::EXCLUDED_NOT_CHANGED, Tone::Warning))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc;
    use wartui_app::settings::{Link, SettingsStore, parse};
    use wartui_bridge::BridgeInfo;
    use wartui_bridge::remember::BridgeMemory;
    use wartui_core::engine::{BridgeStatus, Command, EngineConfig, FleetEngine, Now, StoreStats};
    use wartui_core::gps::{GpsCounters, GpsStatus, GpsView};
    use wartui_core::nmea::Sky;
    use wartui_core::record::HostLink;
    use wartui_proto::bus::NodeBoard;
    use wartui_proto::fan::{FanDuty, FanStats};
    use wartui_proto::fleet::ScanMode;
    use wartui_proto::link::{BRIDGE_VERSION, LoopPhase, SdState, SdStatus, Trial};
    use wartui_proto::plan::{ChannelPool, PlanSettings, Planner, SparseNodes};
    use wartui_proto::reset::ResetCause;
    use wartui_proto::sd::SdSpeed;

    use super::*;

    /// A WDGWars key, never to be printed.
    const KEY: &str = "abc123def456";

    /// An announced device with the link up that has reported every setting, a fan and a ready
    /// card.
    fn reporting() -> Snapshot {
        let now = Now { mono: Instant::now(), unix_ms: 1_777_642_477_000 };
        let engine = FleetEngine::new(EngineConfig::default(), now);
        let mut snapshot = engine.snapshot(now, StoreStats::default());
        snapshot.bridge = Some(BridgeInfo {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
            fw_version: "0.7.0".to_owned(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            uptime_ms: 1_000,
            node_board: NodeBoard::Carrier14,
            radio: None,
            image: None,
            version: BRIDGE_VERSION,
            trial: Trial::Settled,
        });
        snapshot.link_up = true;
        snapshot.bridge_status = Some(BridgeStatus {
            rx_count: 0,
            dropped_tx: 0,
            dropped_since_attach: 0,
            uptime_ms: 60_000,
            fan: Some(FanStats { duty: FanDuty::new(40).expect("in range"), rpm: None }),
            sd: Some(SdStatus::card(SdState::Ready, 60_350, Some(55_000))),
            bluetooth: Default::default(),
            health: Default::default(),
        });
        snapshot.pool = Some(ChannelPool::All);
        snapshot.planner =
            Some(PlanSettings { planner: Planner::Even, sparse_nodes: SparseNodes::AUTO });
        snapshot.scan = Some(ScanMode::Wifi);
        snapshot.wardrive_esp = Some(false);
        snapshot.sd_log = Some(false);
        snapshot.sd_speed = Some(SdSpeed::Mhz8);
        snapshot.gps_rate_hz = 1;
        snapshot
    }

    /// [`reporting`] with the device's receiver talking.
    fn talking() -> Snapshot {
        let mut snapshot = reporting();
        snapshot.gps = Some(GpsView {
            status: GpsStatus::Searching,
            counters: GpsCounters::default(),
            last_fix_ms: None,
            settled: None,
            pinned_baud: false,
            sky: Sky::default(),
            heard_ms: None,
            max_age: Duration::from_secs(5),
            via_bridge: true,
            rate_hz: None,
            written_rate_hz: None,
            rate_below_since_ms: None,
        });
        snapshot
    }

    fn view(snapshot: &Snapshot) -> View {
        View::of(snapshot, Link::Bluetooth)
    }

    /// [`reporting`]'s view with the fan at `pct`.
    fn fan_at(pct: u8) -> View {
        let mut snapshot = reporting();
        let duty = FanDuty::new(pct).expect("in range");
        snapshot.bridge_status.as_mut().expect("a status").fan = Some(FanStats { duty, rpm: None });
        view(&snapshot)
    }

    /// Now, on the clock the hold reads.
    fn clock() -> tokio::time::Instant {
        tokio::time::Instant::now()
    }

    /// A store held in memory, which counts its saves and refuses them while `refusing`.
    #[derive(Debug, Default)]
    struct Memory {
        text: Mutex<String>,
        saves: AtomicUsize,
        refusing: AtomicBool,
    }

    impl SettingsStore for Memory {
        fn load(&self) -> std::io::Result<Option<String>> {
            Ok(Some(self.text()))
        }

        fn save(&self, text: &str, _secret: bool) -> std::io::Result<()> {
            if self.refusing.load(Ordering::Relaxed) {
                return Err(std::io::Error::other("the store is full"));
            }
            text.clone_into(&mut self.text.lock().expect("unpoisoned"));
            self.saves.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn place(&self) -> String {
            "wartui.toml".to_owned()
        }
    }

    impl Memory {
        fn text(&self) -> String {
            self.text.lock().expect("unpoisoned").clone()
        }
    }

    /// Settings loaded from `text`, kept in the store returned.
    fn stored(text: &str) -> (Settings, Arc<Memory>) {
        let store = Arc::new(Memory { text: Mutex::new(text.to_owned()), ..Memory::default() });
        let saved = parse(text).expect("valid settings");
        let dyn_store: Arc<dyn SettingsStore> = store.clone();
        (Settings::new(Some(dyn_store), saved, BridgeMemory::default()), store)
    }

    /// `KEY` saved as the WDGWars key.
    fn with_key() -> String {
        format!("[api-keys]\nwdgwars = \"{KEY}\"\n")
    }

    /// Settings held in memory, loaded from `text`.
    fn kept(text: &str) -> Settings {
        Settings::new(None, parse(text).expect("valid settings"), BridgeMemory::default())
    }

    /// The tab with no device.
    fn offline(settings: &Settings) -> Tab {
        Tab::new(Form::offline(settings))
    }

    /// The tab over `view`, idle.
    fn idle(view: &View) -> Tab {
        Tab::new(Form::open(view, &kept("")))
    }

    /// [`super::model`] over settings with nothing wrong.
    fn model(tab: &Tab, stage: Stage, view: Option<&View>, controls_live: bool) -> SettingsModel {
        super::model(tab, &Settings::default(), stage, view, controls_live)
    }

    fn card_of(model: &SettingsModel, row: Row) -> Option<&RowCard> {
        model.rows.iter().find(|card| card.row == row)
    }

    fn shown(model: &SettingsModel, row: Row) -> &RowCard {
        card_of(model, row).unwrap_or_else(|| panic!("{row:?} is shown"))
    }

    #[test]
    fn settings_model_locks_bridge_rows_as_no_device_when_capture_has_none() {
        let view = View::of(&reporting(), HostLink::None);
        let tab = Tab::new(Form::offline(&Settings::default()));
        for stage in [Stage::WaitingForFix, Stage::Scanning, Stage::Stopping, Stage::Summary] {
            let model = model(&tab, stage, Some(&view), true);
            assert_eq!((model.bridge_title, model.sd, model.can_format_sd), (None, None, false));
            for card in &model.rows {
                let lock = card.lock.as_ref().map(|lock| lock.text.as_str());
                match card.group {
                    Group::Bridge => assert_eq!(lock, Some(words::lock(Lock::NoBridge))),
                    Group::Phone => assert_eq!(lock, None),
                }
            }
        }
    }

    #[test]
    fn settings_model_locks_bridge_rows_when_an_update_runs() {
        let view = view(&reporting());
        let tab = idle(&view);

        let model = model(&tab, Stage::Updating, Some(&view), false);

        assert!(model.bridge_title.is_some(), "the frozen view still names the device");
        for card in &model.rows {
            let lock = card.lock.as_ref().map(|lock| lock.text.as_str());
            match card.group {
                Group::Bridge => {
                    assert_eq!(lock, Some(update_words::UPDATE_RUNNING), "{:?}", card.row);
                    assert!(!card.can_step_down && !card.can_step_up, "{:?}", card.row);
                }
                Group::Phone => assert_eq!(lock, None, "{:?}", card.row),
            }
        }
    }

    #[test]
    fn settings_tab_ignores_step_on_bridge_row_when_an_update_runs() {
        let view = view(&reporting());
        let mut tab = idle(&view);
        let device = device(Stage::Updating, Some(&view));
        assert!(device.is_some(), "the form keeps reading the frozen view");

        tab.step(Row::Pool, 1, device, true);
        assert!(!tab.dirty(), "the locked row did not step");
        let (settings, _store) = stored("");
        assert_eq!(tab.save_phone_row(Row::RememberBridge, 1, &settings, None), None);
        assert!(!tab.form.remember_bridge(), "a phone row still flips, saved at once");
        assert!(!settings.memory().is_enabled());
    }

    #[test]
    fn settings_model_locks_bridge_rows_when_no_bridge_is_connected() {
        let tab = offline(&kept(""));

        let model = model(&tab, Stage::NoBridge, None, false);

        for card in &model.rows {
            let lock = card.lock.as_ref().map(|lock| lock.text.as_str());
            match card.group {
                Group::Bridge => {
                    assert_eq!(lock, Some("no device"), "{:?}", card.row);
                    assert_eq!(card.value.text, "", "{:?}", card.row);
                    assert!(!card.can_step_down && !card.can_step_up, "{:?}", card.row);
                }
                Group::Phone => assert_eq!(lock, None, "{:?}", card.row),
            }
        }
        assert_eq!(model.bridge_title, None);
        assert_eq!(model.sd, None);
    }

    #[test]
    fn settings_model_groups_wait_for_gps_with_the_phone_rows_when_built() {
        let view = view(&talking());
        let model = model(&idle(&view), Stage::Idle, Some(&view), true);

        let rows: Vec<(Row, Group)> =
            model.rows.iter().map(|card| (card.row, card.group)).collect();
        assert_eq!(
            rows[..2],
            [(Row::WaitForFix, Group::Phone), (Row::RememberBridge, Group::Phone)]
        );
        assert!(rows[2..].iter().all(|&(_, group)| group == Group::Bridge), "{rows:?}");
        assert_eq!(rows.len(), ROWS.len());
        let title = model.bridge_title.map(|title| title.text);
        assert_eq!(title.as_deref(), Some("device 9D:24"));
    }

    #[test]
    fn settings_model_hides_receiver_rate_when_bridge_has_no_receiver() {
        let silent = view(&reporting());
        let model_silent = model(&idle(&silent), Stage::Idle, Some(&silent), true);
        assert_eq!(card_of(&model_silent, Row::GpsRate), None);

        let talks = view(&talking());
        let model_talks = model(&idle(&talks), Stage::Idle, Some(&talks), true);
        assert_eq!(shown(&model_talks, Row::GpsRate).value.text, "1 Hz");

        // Hidden, so a step does not reach it.
        let mut tab = idle(&silent);
        tab.step(Row::GpsRate, 1, Some(&silent), false);
        assert!(!tab.dirty());
    }

    #[test]
    fn settings_model_masks_each_key_and_prints_none_when_keys_are_set() {
        let text = format!("[api-keys]\nwdgwars = \"{KEY}\"\nwigle-name = \"AIDexamplename\"\n");
        let tab = offline(&kept(&text));

        let model = model(&tab, Stage::NoBridge, None, false);

        assert_eq!(
            model.keys,
            KeysShown {
                wdgwars: Some("abc••••••456".to_owned()),
                wigle_name: Some("AID••••••ame".to_owned()),
                wigle_token: None,
            }
        );
        let printed = format!("{model:?} {tab:?}");
        for text in [KEY, "abc••••••456", "AIDexamplename", "AID••••••ame"]
        {
            assert!(!printed.contains(text), "{printed}");
        }
    }

    /// Add `ssid` to `tab`'s list, saved through `settings` with no device.
    fn add_offline(tab: &mut Tab, settings: &Settings, ssid: &str) -> Option<TextLine> {
        tab.edit_excluded(ListEdit::Add(ssid.to_owned()), Put::Offline(settings), clock())
    }

    #[test]
    fn settings_model_refuses_ssid_and_saves_nothing_when_listed_twice() {
        let (settings, store) = stored("");
        let mut tab = offline(&settings);
        assert_eq!(add_offline(&mut tab, &settings, "HomeNet"), None, "saved, so quiet");

        assert_eq!(add_offline(&mut tab, &settings, "HomeNet"), None);

        let refused = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(refused.excluded, ["HomeNet"]);
        let refusal = refused.excluded_refusal.map(|line| line.text);
        assert_eq!(refusal.as_deref(), Some("already listed"));
        assert_eq!(store.saves.load(Ordering::Relaxed), 1, "the refusal saved nothing");

        let edit = ListEdit::Remove("HomeNet".to_owned());
        assert_eq!(tab.edit_excluded(edit, Put::Offline(&settings), clock()), None);
        let removed = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(removed.excluded_refusal, None, "a remove clears it");
        assert!(removed.excluded.is_empty());
    }

    #[test]
    fn settings_tab_saves_list_quietly_when_ssid_is_added_with_no_device() {
        let (settings, store) = stored("");
        let mut tab = offline(&settings);

        let said = add_offline(&mut tab, &settings, "HomeNet");

        assert_eq!(said, None, "the list shown is the confirmation");
        assert_eq!(settings.saved().excluded_ssids, ["HomeNet"]);
        assert!(store.text().contains("HomeNet"), "{}", store.text());
        let model = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(model.excluded, ["HomeNet"]);
        assert!(!model.dirty, "the list is never staged");
    }

    #[test]
    fn settings_tab_saves_list_quietly_when_ssid_is_removed() {
        let (settings, _store) = stored("excluded-ssids = [\"HomeNet\", \"Cafe\"]\n");
        let mut tab = offline(&settings);

        let said = tab.edit_excluded(remove("HomeNet"), Put::Offline(&settings), clock());

        assert_eq!(said, None);
        assert_eq!(settings.saved().excluded_ssids, ["Cafe"]);
        assert_eq!(tab.form.excluded(), ["Cafe"]);
        assert!(!tab.dirty());
        // Only an exact match is removed.
        let near = tab.edit_excluded(remove("cafe"), Put::Offline(&settings), clock());
        assert_eq!(near, None);
        assert_eq!(tab.form.excluded(), ["Cafe"]);
    }

    /// Remove `ssid` from the excluded list.
    fn remove(ssid: &str) -> ListEdit {
        ListEdit::Remove(ssid.to_owned())
    }

    #[test]
    fn settings_tab_removes_only_that_ssid_when_removal_is_repeated() {
        let (settings, store) = stored("excluded-ssids = [\"HomeNet\", \"Cafe\"]\n");
        let mut tab = offline(&settings);

        let first = tab.edit_excluded(remove("HomeNet"), Put::Offline(&settings), clock());
        let second = tab.edit_excluded(remove("HomeNet"), Put::Offline(&settings), clock());

        assert_eq!(first, None);
        assert_eq!(second, None, "the second matches nothing and says nothing");
        assert_eq!(tab.form.excluded(), ["Cafe"]);
        assert_eq!(settings.saved().excluded_ssids, ["Cafe"]);
        assert_eq!(store.saves.load(Ordering::Relaxed), 1, "the second saved nothing");
    }

    #[test]
    fn settings_tab_keeps_list_and_says_not_saved_when_save_fails() {
        let (settings, store) = stored("excluded-ssids = [\"HomeNet\"]\n");
        store.refusing.store(true, Ordering::Relaxed);
        let mut tab = offline(&settings);

        let said = add_offline(&mut tab, &settings, "Cafe");

        assert_eq!(said, Some(TextLine::new("excluded ssids not saved", Tone::Warning)));
        assert_eq!(settings.saved().excluded_ssids, ["HomeNet"]);
        assert_eq!(model(&tab, Stage::NoBridge, None, false).excluded, ["HomeNet"]);
        assert!(!tab.dirty());
    }

    #[test]
    fn settings_tab_sends_and_saves_list_quietly_when_ssid_is_added_while_watching() {
        let (settings, _store) = stored("");
        let view = view(&reporting());
        let mut tab = Tab::new(Form::open(&view, &settings));
        let (commands, mut received) = mpsc::channel(8);
        let controls = Controls::new(commands, settings.clone(), Vec::new());

        let edit = ListEdit::Add("HomeNet".to_owned());
        let said = tab.edit_excluded(edit, Put::Live(&controls), clock());

        assert_eq!(said, None, "the list shown is the confirmation");
        let sent = received.try_recv().expect("a command");
        let wanted: Vec<&[u8]> = vec![b"HomeNet"];
        assert!(
            matches!(&sent, Command::SetExcludedSsids { ssids } if ssids.iter().map(Vec::as_slice).eq(wanted.iter().copied())),
            "{sent:?}"
        );
        assert_eq!(settings.saved().excluded_ssids, ["HomeNet"]);
        assert_eq!(tab.seeded.excluded(), ["HomeNet"], "in force");
        assert!(!tab.dirty());
    }

    #[test]
    fn settings_tab_keeps_list_and_says_busy_when_engine_takes_nothing() {
        let (settings, store) = stored("");
        let view = view(&reporting());
        let mut tab = Tab::new(Form::open(&view, &settings));
        let (commands, mut received) = mpsc::channel(1);
        let controls = Controls::new(commands, settings.clone(), Vec::new());
        controls.command(Command::OpenPairing).expect("room for one");
        let busy = TextLine::new(wording::ENGINE_BUSY, Tone::Warning);

        let edit = ListEdit::Add("HomeNet".to_owned());
        let said = tab.edit_excluded(edit.clone(), Put::Live(&controls), clock());
        assert_eq!(said, Some(busy.clone()));
        // Nothing takes it between a watch and a capture either.
        let said = tab.edit_excluded(edit, Put::Refused(busy.clone()), clock());
        assert_eq!(said, Some(busy));

        assert!(matches!(received.try_recv(), Ok(Command::OpenPairing)));
        assert!(received.try_recv().is_err(), "nothing else was sent");
        assert!(tab.form.excluded().is_empty() && tab.seeded.excluded().is_empty());
        assert_eq!(store.saves.load(Ordering::Relaxed), 0, "nothing saved");
        assert!(tab.hold.form.is_none() && tab.hold.list_until.is_none());
    }

    #[test]
    fn settings_tab_keeps_device_row_staged_when_list_is_saved() {
        let (settings, _store) = stored("");
        let view = view(&reporting());
        let mut tab = Tab::new(Form::open(&view, &settings));
        tab.step(Row::Pool, 1, Some(&view), false);
        let (commands, _received) = mpsc::channel(8);
        let controls = Controls::new(commands, settings.clone(), Vec::new());

        let edit = ListEdit::Add("HomeNet".to_owned());
        assert_eq!(tab.edit_excluded(edit, Put::Live(&controls), clock()), None);

        assert!(tab.dirty(), "the pool stays staged");
        assert_eq!(tab.form.edit().pool, Some(ChannelPool::Eu));
        tab.step(Row::Pool, -1, Some(&view), false);
        assert!(!tab.dirty(), "only the row made the tab dirty");
        assert_eq!(tab.form.excluded(), ["HomeNet"]);
    }

    #[test]
    fn settings_apply_sends_no_list_when_list_was_saved_before() {
        let (settings, _store) = stored("");
        let snapshot = reporting();
        let view = view(&snapshot);
        let mut tab = Tab::new(Form::open(&view, &settings));
        let (commands, mut received) = mpsc::channel(8);
        let controls = Controls::new(commands, settings.clone(), Vec::new());
        let edit = ListEdit::Add("HomeNet".to_owned());
        assert_eq!(tab.edit_excluded(edit, Put::Live(&controls), clock()), None);
        assert!(matches!(received.try_recv(), Ok(Command::SetExcludedSsids { .. })));
        tab.step(Row::Pool, 1, Some(&view), false);

        let applying = tab.apply_live(&controls, &snapshot, clock());

        assert!(matches!(applying, Applying::Done(_)), "{applying:?}");
        let sent: Vec<Command> = std::iter::from_fn(|| received.try_recv().ok()).collect();
        assert!(!sent.is_empty(), "the pool went");
        let lists = sent.iter().filter(|c| matches!(c, Command::SetExcludedSsids { .. })).count();
        assert_eq!(lists, 0, "{sent:?}");
        assert_eq!(settings.saved().excluded_ssids, ["HomeNet"]);
    }

    #[test]
    fn settings_model_is_dirty_when_a_row_has_moved() {
        let view = view(&reporting());
        let mut tab = idle(&view);
        assert!(!model(&tab, Stage::Idle, Some(&view), true).dirty);

        tab.step(Row::Pool, 1, Some(&view), false);
        let moved = model(&tab, Stage::Idle, Some(&view), true);
        assert!(moved.dirty);
        assert_eq!(shown(&moved, Row::Pool).value.text, ChannelPool::Eu.to_string());

        tab.step(Row::Pool, -1, Some(&view), false);
        assert!(!model(&tab, Stage::Idle, Some(&view), true).dirty, "moved back");
    }

    #[test]
    fn settings_model_marks_a_flip_row_as_a_switch_when_built() {
        let view = view(&reporting());
        let mut tab = idle(&view);
        let before = model(&tab, Stage::Idle, Some(&view), true);
        assert_eq!(shown(&before, Row::WardriveEsp).kind, RowKind::Switch { on: false });
        assert_eq!(shown(&before, Row::WardriveEsp).note, None);
        assert_eq!(shown(&before, Row::Pool).kind, RowKind::Stepper);
        assert_eq!(shown(&before, Row::Fan).kind, RowKind::Stepper);

        tab.step(Row::WardriveEsp, -1, Some(&view), false);

        let after = model(&tab, Stage::Idle, Some(&view), true);
        let esp = shown(&after, Row::WardriveEsp);
        assert_eq!(esp.kind, RowKind::Switch { on: true });
        let note = esp.note.as_ref().map(|note| note.text.as_str());
        assert_eq!(note, Some(words::WARDRIVE_ESP_OPEN));
        assert!(esp.can_step_down && esp.can_step_up, "a switch flips either way");
    }

    #[test]
    fn settings_model_reseeds_when_bridge_reports_a_new_value_and_nothing_is_staged() {
        let first = view(&reporting());
        let mut tab = idle(&first);
        let settings = kept("");

        let us = view(&Snapshot { pool: Some(ChannelPool::Us), ..reporting() });
        assert_eq!(tab.follow(Form::open(&us, &settings), None, false, clock()), None);
        let followed = model(&tab, Stage::Idle, Some(&us), true);
        assert_eq!(shown(&followed, Row::Pool).value.text, ChannelPool::Us.to_string());

        // Staged, the form stands.
        tab.step(Row::Fan, 1, Some(&us), false);
        let eu = view(&Snapshot { pool: Some(ChannelPool::Eu), ..reporting() });
        tab.follow(Form::open(&eu, &settings), None, false, clock());
        let staged = model(&tab, Stage::Idle, Some(&eu), true);
        assert_eq!(shown(&staged, Row::Pool).value.text, ChannelPool::Us.to_string());
        assert_eq!(shown(&staged, Row::Fan).value.text, "45%");
    }

    #[test]
    fn settings_model_offers_no_format_when_bridge_has_no_card() {
        let mut no_slot = reporting();
        no_slot.bridge_status.as_mut().expect("a status").sd = None;
        let view_no_slot = view(&no_slot);
        let model_no_slot = model(&idle(&view_no_slot), Stage::Idle, Some(&view_no_slot), true);
        assert!(!model_no_slot.can_format_sd);
        assert_eq!(model_no_slot.sd, None);

        let mut no_card = reporting();
        no_card.bridge_status.as_mut().expect("a status").sd =
            Some(SdStatus::card(SdState::NoCard, 0, None));
        let view_no_card = view(&no_card);
        let model_no_card = model(&idle(&view_no_card), Stage::Idle, Some(&view_no_card), true);
        assert!(!model_no_card.can_format_sd);
        assert_eq!(model_no_card.sd.map(|sd| sd.text).as_deref(), Some("SD: no card"));

        // A ready card can be formatted, but only while a watch or a capture takes commands.
        let ready = view(&reporting());
        assert!(model(&idle(&ready), Stage::Idle, Some(&ready), true).can_format_sd);
        assert!(!model(&idle(&ready), Stage::Idle, Some(&ready), false).can_format_sd);
    }

    #[test]
    fn settings_model_ignores_step_when_row_is_locked() {
        // The form itself steps the rate with no device.
        let mut tab = offline(&kept(""));
        for row in [Row::GpsRate, Row::Pool] {
            tab.step(row, 1, None, false);
        }
        assert!(!tab.dirty());

        // The even plan locks sparse nodes.
        let view = view(&reporting());
        let mut tab = idle(&view);
        let sparse = shown(&model(&tab, Stage::Idle, Some(&view), true), Row::SparseNodes).clone();
        assert_eq!(sparse.lock.map(|lock| lock.text).as_deref(), Some("even plan"));
        tab.step(Row::SparseNodes, 1, Some(&view), false);
        assert!(!tab.dirty());
    }

    #[test]
    fn settings_apply_stages_rows_when_engine_is_busy() {
        let snapshot = reporting();
        let view = view(&snapshot);
        let mut tab = idle(&view);
        tab.step(Row::Pool, 1, Some(&view), false);
        let (commands, mut received) = mpsc::channel(1);
        let controls = Controls::new(commands, kept(""), Vec::new());
        controls.command(Command::OpenPairing).expect("room for one");

        let applying = tab.apply_live(&controls, &snapshot, clock());

        let busy = TextLine::new(wording::ENGINE_BUSY, Tone::Warning);
        assert_eq!(applying, Applying::Staged(busy));
        assert!(matches!(received.try_recv(), Ok(Command::OpenPairing)));
        assert!(received.try_recv().is_err(), "nothing else was sent");
        assert!(tab.dirty());
        assert_eq!(tab.form.edit().pool, Some(ChannelPool::Eu));
    }

    /// An idle tab over [`reporting`] with the fan applied at 45%, and what the Apply sent, at
    /// the time returned.
    fn fan_applied() -> (Tab, mpsc::Receiver<Command>, tokio::time::Instant) {
        let snapshot = reporting();
        let view = view(&snapshot);
        let mut tab = idle(&view);
        tab.step(Row::Fan, 1, Some(&view), false);
        let (commands, received) = mpsc::channel(8);
        let controls = Controls::new(commands, kept(""), Vec::new());
        let at = clock();
        let applying = tab.apply_live(&controls, &snapshot, at);
        assert!(matches!(applying, Applying::Done(_)), "{applying:?}");
        (tab, received, at)
    }

    #[test]
    fn settings_model_shows_applied_value_when_report_has_not_caught_up() {
        let (mut tab, _received, at) = fan_applied();
        let old = fan_at(40);

        tab.follow(Form::open(&old, &kept("")), None, false, at + Duration::from_secs(1));

        let held = model(&tab, Stage::Idle, Some(&old), true);
        assert_eq!(shown(&held, Row::Fan).value.text, "45%");
        assert!(!held.dirty);
        // A step starts from the value applied.
        tab.step(Row::Fan, 1, Some(&old), false);
        let stepped = model(&tab, Stage::Idle, Some(&old), true);
        assert_eq!(shown(&stepped, Row::Fan).value.text, "50%");
    }

    #[test]
    fn settings_model_follows_reports_when_report_shows_applied_rows() {
        let (mut tab, _received, at) = fan_applied();
        let settings = kept("");

        tab.follow(Form::open(&fan_at(45), &settings), None, false, at + Duration::from_secs(1));
        // Released: the next report is followed.
        let later = fan_at(50);
        tab.follow(Form::open(&later, &settings), None, false, at + Duration::from_secs(2));

        let followed = model(&tab, Stage::Idle, Some(&later), true);
        assert_eq!(shown(&followed, Row::Fan).value.text, "50%");
        assert!(!followed.dirty);
    }

    #[test]
    fn settings_model_follows_reports_when_hold_deadline_passes() {
        let (mut tab, _received, at) = fan_applied();
        let (old, settings) = (fan_at(40), kept(""));

        let before = at + HOLD_FOR - Duration::from_millis(1);
        tab.follow(Form::open(&old, &settings), None, false, before);
        let held = model(&tab, Stage::Idle, Some(&old), true);
        assert_eq!(shown(&held, Row::Fan).value.text, "45%");

        tab.follow(Form::open(&old, &settings), None, false, at + HOLD_FOR);
        let followed = model(&tab, Stage::Idle, Some(&old), true);
        assert_eq!(shown(&followed, Row::Fan).value.text, "40%");
        assert!(!followed.dirty);
    }

    #[test]
    fn settings_apply_sends_row_moved_back_when_held() {
        let (mut tab, mut received, at) = fan_applied();
        assert!(matches!(received.try_recv(), Ok(Command::SetFanDuty { .. })));
        let old = fan_at(40);
        tab.follow(Form::open(&old, &kept("")), None, false, at);

        // Back at the reported value, which `Form::edit` leaves out.
        tab.step(Row::Fan, -1, Some(&old), false);
        let (commands, mut again) = mpsc::channel(8);
        let applying =
            tab.apply_live(&Controls::new(commands, kept(""), Vec::new()), &reporting(), at);

        assert!(matches!(applying, Applying::Done(_)), "{applying:?}");
        let sent = again.try_recv().expect("a command");
        let back = FanDuty::new(40).expect("in range");
        assert!(matches!(sent, Command::SetFanDuty { duty } if duty == back), "{sent:?}");
    }

    #[test]
    fn settings_model_keeps_sent_list_when_report_has_not_caught_up() {
        let snapshot = reporting();
        let (old, settings) = (view(&snapshot), kept(""));
        let mut tab = idle(&old);
        tab.step(Row::Pool, 1, Some(&old), false);
        let (commands, _received) = mpsc::channel(8);
        let controls = Controls::new(commands, kept(""), Vec::new());
        let at = clock();
        let edit = ListEdit::Add("HomeNet".to_owned());
        // Kept nowhere, so it says not saved; the list is in force all the same.
        tab.edit_excluded(edit, Put::Live(&controls), at).expect("a notice");

        // The pool dropped, the list in force stays.
        tab.discard(Form::open(&old, &settings));
        tab.follow(Form::open(&old, &settings), None, false, at + Duration::from_secs(1));
        let held = model(&tab, Stage::Idle, Some(&old), true);
        assert_eq!(held.excluded, ["HomeNet"]);
        assert!(!held.dirty);

        let mut shows = view(&snapshot);
        shows.settings.excluded_ssids = vec!["HomeNet".to_owned()];
        tab.follow(Form::open(&shows, &settings), None, false, at + Duration::from_secs(2));
        // Released: the next report is followed.
        tab.follow(Form::open(&old, &settings), None, false, at + Duration::from_secs(3));
        assert!(model(&tab, Stage::Idle, Some(&old), true).excluded.is_empty());
    }

    #[test]
    fn settings_model_ends_row_hold_at_its_deadline_when_list_was_sent_since() {
        let (mut tab, _received, at) = fan_applied();
        let (old, settings) = (fan_at(40), kept(""));
        let (commands, _sent) = mpsc::channel(8);
        let controls = Controls::new(commands, kept(""), Vec::new());
        let edit = ListEdit::Add("HomeNet".to_owned());
        let just_before = at + HOLD_FOR - Duration::from_secs(1);
        tab.edit_excluded(edit, Put::Live(&controls), just_before).expect("a notice");

        // Neither the fan nor the list reported yet: the row's hold ends at its own deadline.
        tab.follow(Form::open(&old, &settings), None, false, at + HOLD_FOR);

        let followed = model(&tab, Stage::Idle, Some(&old), true);
        assert_eq!(shown(&followed, Row::Fan).value.text, "40%", "the row's hold ended");
        assert_eq!(followed.excluded, ["HomeNet"], "the list is held still");
        assert!(!followed.dirty);
        tab.follow(Form::open(&old, &settings), None, false, just_before + HOLD_FOR);
        assert!(model(&tab, Stage::Idle, Some(&old), true).excluded.is_empty(), "then the list's");
    }

    #[test]
    fn settings_model_drops_format_confirm_when_device_goes() {
        let view = view(&reporting());
        let settings = kept("");
        let mut tab = idle(&view);
        tab.ask_format(7, 60_350);

        let notice = tab.follow(Form::offline(&settings), Some(Device::Went), false, clock());

        assert_eq!(model(&tab, Stage::NoBridge, None, false).sd_format, None);
        let said = notice.map(|line| line.text);
        assert_eq!(said.as_deref(), Some("SD card not formatted: the device disconnected"));
        assert!(!tab.take_format(7), "the old ticket finds no confirm");

        // With a device row staged too, one notice says both.
        let mut tab = idle(&view);
        tab.step(Row::Pool, 1, Some(&view), false);
        tab.ask_format(8, 60_350);
        let notice = tab.follow(Form::offline(&settings), Some(Device::Went), false, clock());
        assert_eq!(
            notice.map(|line| line.text).as_deref(),
            Some(
                "wartui discarded the unsaved device settings and did not format the SD card: the \
                 device disconnected"
            )
        );
    }

    #[test]
    fn settings_model_drops_staged_rate_when_receiver_goes_quiet() {
        let talks = view(&talking());
        let mut tab = idle(&talks);
        tab.step(Row::GpsRate, 1, Some(&talks), false);
        assert_eq!(tab.form.edit().gps_rate, Some(2));

        let silent = view(&reporting());
        let rate_shown = !hidden(Row::GpsRate, Some(&silent));
        tab.follow(Form::open(&silent, &kept("")), None, rate_shown, clock());

        assert!(!tab.dirty());
        assert_eq!(tab.form.edit().gps_rate, None, "an Apply sends no rate");
    }

    #[test]
    fn settings_tab_saves_key_quietly_when_set() {
        let (settings, store) = stored("");
        let mut tab = offline(&settings);

        let said = tab.save_key(&settings, KeyName::Wdgwars, &format!("  {KEY}\n"));

        assert_eq!(said, None, "the masked key is the confirmation");
        assert_eq!(settings.saved().api_keys.wdgwars, KEY, "trimmed");
        assert!(store.text().contains(KEY), "{}", store.text());
        let model = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(model.keys.wdgwars.as_deref(), Some("abc••••••456"));
        assert!(!model.dirty, "nothing staged");
    }

    #[test]
    fn settings_tab_keeps_device_row_staged_when_key_is_saved() {
        let (settings, _store) = stored("");
        let view = view(&reporting());
        let mut tab = Tab::new(Form::open(&view, &settings));
        tab.step(Row::Pool, 1, Some(&view), false);

        assert_eq!(tab.save_key(&settings, KeyName::WigleToken, "exampletoken789"), None);

        assert!(tab.dirty());
        assert_eq!(tab.form.edit().pool, Some(ChannelPool::Eu), "the row stays staged");
        // Only the row makes the tab dirty.
        tab.step(Row::Pool, -1, Some(&view), false);
        assert!(!tab.dirty());
        assert_eq!(settings.saved().api_keys.wigle_token, "exampletoken789");
    }

    #[test]
    fn settings_tab_saves_key_empty_quietly_when_cleared() {
        let (settings, _store) = stored(&with_key());
        let mut tab = offline(&settings);

        let said = tab.save_key(&settings, KeyName::Wdgwars, "");

        assert_eq!(said, None);
        assert_eq!(settings.saved().api_keys.wdgwars, "");
        let model = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(model.keys.wdgwars, None);
        assert!(!model.dirty);
    }

    #[test]
    fn settings_tab_keeps_saved_key_when_hold_ends_and_after_a_later_apply() {
        let (settings, store) = stored("");
        let snapshot = reporting();
        let view = view(&snapshot);
        let mut tab = Tab::new(Form::open(&view, &settings));
        tab.step(Row::Fan, 1, Some(&view), false);
        let (commands, _received) = mpsc::channel(8);
        let controls = Controls::new(commands, settings.clone(), Vec::new());
        let at = clock();
        let applying = tab.apply_live(&controls, &snapshot, at);
        assert!(matches!(applying, Applying::Done(_)), "{applying:?}");

        assert_eq!(tab.save_key(&settings, KeyName::WigleName, "AIDexamplename"), None);

        let old = fan_at(40);
        let name = Some("AID••••••ame".to_owned());
        tab.follow(Form::open(&old, &settings), None, false, at + Duration::from_secs(1));
        let held = model(&tab, Stage::Idle, Some(&old), true);
        assert_eq!((held.keys.wigle_name.clone(), held.dirty), (name.clone(), false), "held");
        tab.follow(Form::open(&old, &settings), None, false, at + HOLD_FOR);
        let ended = model(&tab, Stage::Idle, Some(&old), true);
        assert_eq!((ended.keys.wigle_name.clone(), ended.dirty), (name.clone(), false), "ended");

        tab.step(Row::Pool, 1, Some(&old), false);
        let applying = tab.apply_live(&controls, &snapshot, at + HOLD_FOR);
        assert!(matches!(applying, Applying::Done(_)), "{applying:?}");
        assert_eq!(settings.saved().api_keys.wigle_name, "AIDexamplename");
        assert!(store.text().contains("AIDexamplename"), "{}", store.text());
        assert_eq!(model(&tab, Stage::Idle, Some(&old), true).keys.wigle_name, name);
    }

    #[test]
    fn settings_tab_changes_nothing_when_key_save_fails() {
        let (settings, store) = stored(&with_key());
        store.refusing.store(true, Ordering::Relaxed);
        let mut tab = offline(&settings);

        let said = tab.save_key(&settings, KeyName::Wdgwars, "newkey000111");

        assert_eq!(said, Some(TextLine::new("WDGWars key not saved", Tone::Warning)));
        assert_eq!(settings.saved().api_keys.wdgwars, KEY);
        let model = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(model.keys.wdgwars.as_deref(), Some("abc••••••456"));
        assert!(!model.dirty);
    }

    #[test]
    fn settings_tab_says_nothing_when_key_is_set_to_its_saved_text() {
        let (settings, store) = stored(&with_key());
        let mut tab = offline(&settings);

        let said = tab.save_key(&settings, KeyName::Wdgwars, &format!(" {KEY} "));

        assert_eq!(said, None);
        assert_eq!(store.saves.load(Ordering::Relaxed), 0, "nothing saved");
    }

    #[test]
    fn settings_tab_names_no_place_when_saved_or_not() {
        let (settings, store) = stored("");
        let snapshot = reporting();
        let view = view(&snapshot);
        let (commands, _received) = mpsc::channel(8);
        let controls = Controls::new(commands, settings.clone(), Vec::new());
        let done = |applying| match applying {
            Applying::Done(line) => line,
            Applying::Staged(line) => panic!("staged: {line:?}"),
        };

        let mut said = Vec::new();
        for (refusing, key) in [(false, "newkey000111"), (true, "newkey000222")] {
            store.refusing.store(refusing, Ordering::Relaxed);
            let mut tab = offline(&settings);
            said.extend(tab.save_phone_row(Row::WaitForFix, 1, &settings, None));
            said.push(done(tab.apply_offline(&settings)));
            said.extend(tab.save_key(&settings, KeyName::Wdgwars, key));
            let mut tab = Tab::new(Form::open(&view, &settings));
            tab.step(Row::Fan, 1, Some(&view), false);
            said.push(done(tab.apply_live(&controls, &snapshot, clock())));
        }

        let place = store.place();
        for line in &said {
            assert!(!line.text.contains(&place), "{line:?}");
        }
        let tones: Vec<Tone> = said.iter().map(|line| line.tone).collect();
        let (hint, ok, warning) = (Tone::Hint, Tone::Ok, Tone::Warning);
        let wanted = [hint, ok, ok, warning, warning, warning, warning];
        assert_eq!(tones, wanted, "a key saved says nothing");
    }

    /// The device address a link announced, for a phone row's save.
    const CONNECTED: Mac = [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24];

    #[test]
    fn settings_tab_saves_wait_for_fix_at_once_when_flipped_with_no_device() {
        let (settings, store) = stored("");
        let mut tab = offline(&settings);
        assert!(tab.form.wait_for_fix(), "absent means wait");

        let said = tab.save_phone_row(Row::WaitForFix, 1, &settings, None);

        assert_eq!(said, Some(TextLine::new("gps wait from the next scan", Tone::Hint)));
        assert!(!settings.saved().gps.waits_for_fix());
        assert!(store.text().contains("wait-for-fix = false"), "{}", store.text());
        let model = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(shown(&model, Row::WaitForFix).value.text, "off");
        assert!(!model.dirty, "a phone row is never staged");
    }

    #[test]
    fn settings_tab_saves_wait_for_fix_at_once_when_flipped_while_watching() {
        let (settings, store) = stored("");
        let view = view(&reporting());
        let mut tab = Tab::new(Form::open(&view, &settings));

        let said = tab.save_phone_row(Row::WaitForFix, -1, &settings, Some(CONNECTED));

        assert_eq!(said, Some(TextLine::new("gps wait from the next scan", Tone::Hint)));
        assert!(!settings.saved().gps.waits_for_fix());
        assert_eq!(store.saves.load(Ordering::Relaxed), 1);
        // Nothing of the device's went into the file, and nothing went live to hold.
        assert!(!store.text().contains("rate-hz"), "{}", store.text());
        assert!(tab.hold.form.is_none());
        assert!(!tab.dirty());
        let model = model(&tab, Stage::Idle, Some(&view), true);
        assert_eq!(shown(&model, Row::WaitForFix).value.text, "off");
    }

    #[test]
    fn settings_tab_switches_memory_when_remember_is_flipped() {
        let (settings, store) = stored("");
        let view = view(&reporting());
        let mut tab = Tab::new(Form::open(&view, &settings));
        assert!(settings.memory().is_enabled(), "absent means on");

        let said = tab.save_phone_row(Row::RememberBridge, 1, &settings, Some(CONNECTED));

        assert_eq!(said, None, "the switch is the confirmation");
        assert!(!settings.memory().is_enabled());
        assert!(store.text().contains("remember = false"), "{}", store.text());
        assert!(!tab.form.remember_bridge() && !tab.dirty());

        let said = tab.save_phone_row(Row::RememberBridge, -1, &settings, Some(CONNECTED));
        assert_eq!(said, None);
        assert!(settings.memory().is_enabled(), "flipped back");
        assert_eq!(settings.memory().recall(), Some(CONNECTED), "the device linked");
        assert!(store.text().contains("remember = true"), "{}", store.text());
        assert!(tab.form.remember_bridge() && !tab.dirty());
    }

    #[test]
    fn settings_tab_keeps_device_row_staged_when_phone_row_is_saved() {
        let (settings, _store) = stored("");
        let view = view(&reporting());
        let mut tab = Tab::new(Form::open(&view, &settings));
        tab.step(Row::Pool, 1, Some(&view), false);

        tab.save_phone_row(Row::WaitForFix, 1, &settings, Some(CONNECTED)).expect("a notice");

        assert!(tab.dirty(), "the pool stays staged");
        assert_eq!(tab.form.edit().pool, Some(ChannelPool::Eu));
        assert!(!settings.saved().gps.waits_for_fix(), "the phone row saved");
        // Only the row makes the tab dirty.
        tab.step(Row::Pool, -1, Some(&view), false);
        assert!(!tab.dirty());
    }

    #[test]
    fn settings_apply_sends_only_device_rows_when_phone_row_was_flipped_before() {
        let (settings, store) = stored("");
        let snapshot = reporting();
        let view = view(&snapshot);
        let mut tab = Tab::new(Form::open(&view, &settings));
        tab.save_phone_row(Row::WaitForFix, 1, &settings, Some(CONNECTED)).expect("a notice");
        tab.step(Row::Fan, 1, Some(&view), false);
        let (commands, mut received) = mpsc::channel(8);
        let controls = Controls::new(commands, settings.clone(), Vec::new());

        let applying = tab.apply_live(&controls, &snapshot, clock());

        let Applying::Done(line) = applying else { panic!("staged: {applying:?}") };
        // The phone row went with its flip, so the Apply's notice says nothing of it.
        assert_eq!(line.text, "settings applied; fan 45% sent to the device; saved");
        let sent: Vec<Command> = std::iter::from_fn(|| received.try_recv().ok()).collect();
        assert!(matches!(sent[..], [Command::SetFanDuty { .. }]), "{sent:?}");
        assert!(!settings.saved().gps.waits_for_fix(), "the flip stands");
        assert_eq!(store.saves.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn settings_tab_says_not_saved_and_shows_in_force_when_phone_row_save_fails() {
        let (settings, store) = stored("");
        // The store's own words, which the notice must not carry.
        let poison = "the store is full";
        store.refusing.store(true, Ordering::Relaxed);
        let mut tab = offline(&settings);

        let wait = tab.save_phone_row(Row::WaitForFix, 1, &settings, None);
        let remember = tab.save_phone_row(Row::RememberBridge, 1, &settings, None);

        let not_saved = Some(TextLine::new("settings not saved", Tone::Warning));
        assert_eq!((&wait, &remember), (&not_saved, &not_saved));
        for line in [wait, remember].into_iter().flatten() {
            assert!(!line.text.contains(poison), "{line:?}");
            assert_eq!(wording::jargon_in(&line.text), None, "{line:?}");
        }
        // Wait for gps lives only in the store, so it stays; remember switched all the same.
        let model = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(shown(&model, Row::WaitForFix).value.text, "on");
        assert_eq!(shown(&model, Row::RememberBridge).value.text, "off");
        assert!(!settings.memory().is_enabled());
        assert!(!model.dirty);
    }

    #[test]
    fn settings_tab_ignores_phone_row_when_staged_as_a_step() {
        let view = view(&reporting());
        let mut tab = idle(&view);

        tab.step(Row::WaitForFix, 1, Some(&view), false);

        assert!(!tab.dirty(), "a phone row goes through its save");
        assert!(tab.form.wait_for_fix());
    }

    #[test]
    fn settings_intent_hides_key_text_when_debug_printed() {
        let intent = SettingsIntent::SetKey { key: KeyName::Wdgwars, text: KEY.to_owned() };

        let printed = format!("{intent:?}");

        assert_eq!(printed, "SetKey { key: Wdgwars, .. }");
        let wrapped = format!("{:?}", crate::Intent::Settings(intent));
        assert!(!wrapped.contains(KEY), "{wrapped}");
    }

    #[test]
    fn settings_intent_names_switch_when_phone_source_is_debug_printed() {
        let printed = format!("{:?}", SettingsIntent::SetPhoneBluetooth(true));
        assert_eq!(printed, "SetPhoneBluetooth(true)");
        let printed = format!("{:?}", SettingsIntent::SetPhoneCell(false));
        assert_eq!(printed, "SetPhoneCell(false)");
    }

    #[test]
    fn settings_intent_hides_ssid_when_debug_printed() {
        let ssid = "HomeNet";
        let added = SettingsIntent::AddExcluded(ssid.to_owned());
        let removed = SettingsIntent::RemoveExcluded(ssid.to_owned());

        assert_eq!(format!("{added:?}"), "AddExcluded(..)");
        assert_eq!(format!("{removed:?}"), "RemoveExcluded(..)");
        let wrapped = format!("{:?}", crate::Intent::Settings(added));
        assert!(!wrapped.contains(ssid), "{wrapped}");
    }
}
