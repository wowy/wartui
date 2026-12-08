//! The Settings tab: the shared form's rows, the phone's first and the device's below, the API
//! keys, the excluded SSIDs, the SD card's format and the units.
//!
//! **The rules are the shared form's** (`wartui_app::settings::form`), which the TUI and the Pager
//! hold too. This module adds what a phone does that they do not: it types a key or an SSID, keeps
//! its form for the app's life, and applies with no device connected.
//!
//! **Edits stay staged in the app core until Apply or Discard.** [`Tab`] holds the form and the
//! form as last seeded; the tab is dirty while they differ. Comparing with the last seed, not with
//! a fresh one, is what lets an unstaged form follow a value the device reports. Every new view and
//! every save seeds the form again, so the rows follow the device. What is staged on the phone's
//! side, the keys, the excluded list, wait for gps and remember, carries over to the new seed. A
//! staged device row holds the whole form as it is: it stepped from the value it shows.
//!
//! **The device arriving or going seeds the form again whatever is staged.** The phone's side
//! carries over as ever. A staged device row does not, since it stepped from a value the new form
//! no longer holds, and the notice says so. The device arrives with its first view, not with the
//! stage, so the rows seed from what it reports.
//!
//! **With no device, the model locks every device row `no device` itself.** `Form::offline` leaves
//! bluetooth reading `scan stopped` and the rate unlocked, and the form would step both. A step on
//! a row the model locks or hides is ignored. The update rate row shows only while the device's
//! receiver talks, the rule the Device tab's receiver card follows.
//!
//! **Apply is up to two calls through the live `Controls`.** `Controls::apply` saves every row of
//! the edit, the excluded list included, but sends the engine no list. So a changed list goes
//! first, through `Controls::apply_excluded`, or the save would claim a list the engine never
//! took. A busy engine at the list leaves everything staged; busy after it leaves the rows and keys
//! staged with the list in force. With no device, Apply saves through `Settings::save`.
//!
//! **No key text crosses back to the phone or reaches a log.** The model says only each key's
//! state, and [`SettingsIntent`]'s `Debug` names a key without its text.
//!
//! **Units are the phone's choice**, sent at start and on change. Nothing stores them here, and
//! they change only how [`wording`] words a length, a speed or a temperature.

use std::fmt;

use wartui_app::session::Controls;
use wartui_app::settings::Settings;
use wartui_app::settings::form::{Form, Lock, Row};
use wartui_app::view::{SdShown, View};
use wartui_core::engine::Snapshot;

use crate::flow::Stage;
use crate::model::{TextLine, Tone};
use crate::wording;
use crate::wording::settings as words;

/// What the Settings tab shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsModel {
    /// Each row shown, the phone's first.
    pub rows: Vec<RowCard>,
    /// The device's rows' title: `device 96:C4`. `None` with no device.
    pub bridge_title: Option<TextLine>,
    /// Each API key's state. Never its text.
    pub keys: KeysShown,
    /// The excluded SSIDs, as edited.
    pub excluded: Vec<String>,
    /// Why the last SSID added was refused, until the next add, remove, apply or discard.
    pub excluded_refusal: Option<TextLine>,
    /// Something is staged: a moved row, a key or a list edit.
    pub dirty: bool,
    /// The card's line: `SD 29.7 GB, 29.6 GB free`. `None` with no slot or no device.
    pub sd: Option<TextLine>,
    /// A format can be asked for: a card is in, no format runs, and the link is up.
    pub can_format_sd: bool,
    /// `Some` while a format awaits its yes.
    pub sd_format: Option<Confirm>,
    /// How lengths, speeds and temperatures are worded.
    pub units: Units,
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
    /// Why it holds no value: `no device`, `no fan`, `scan stopped`, `even plan`, `no slot`.
    pub lock: Option<TextLine>,
    /// A step down changes it.
    pub can_step_down: bool,
    /// A step up changes it.
    pub can_step_up: bool,
    /// What its staged value means: wardrive esp on is `open to any phone in range`.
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

/// An API key's state. `Changed` and `Cleared` are staged, not yet applied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KeyState {
    /// No key is saved, and none is staged.
    #[default]
    NotSet,
    /// A key is saved, and nothing is staged.
    Set,
    /// A new key is staged.
    Changed,
    /// The key's removal is staged.
    Cleared,
}

/// Each API key's state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeysShown {
    /// WDGWars' key.
    pub wdgwars: KeyState,
    /// WiGLE's API Name.
    pub wigle_name: KeyState,
    /// WiGLE's API Token.
    pub wigle_token: KeyState,
}

/// A confirm awaiting its yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    /// What the yes takes.
    pub ticket: u64,
    /// What the yes does: `everything on the 29.7 GB card is erased`.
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

/// What the Settings tab asks for. `Debug` never prints a key's text.
#[derive(Clone, PartialEq, Eq)]
pub enum SettingsIntent {
    /// Step `row` by `delta`. A switch flips on any non-zero `delta`.
    Step { row: Row, delta: i8 },
    /// Stage `key` as `text`, trimmed. An empty text clears the key.
    SetKey { key: KeyName, text: String },
    /// Add an SSID to the excluded list.
    AddExcluded(String),
    /// Remove the excluded SSID at that index.
    RemoveExcluded(u32),
    /// Word lengths, speeds and temperatures in these units.
    SetUnits(Units),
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
            Self::AddExcluded(ssid) => f.debug_tuple("AddExcluded").field(ssid).finish(),
            Self::RemoveExcluded(index) => f.debug_tuple("RemoveExcluded").field(index).finish(),
            Self::SetUnits(units) => f.debug_tuple("SetUnits").field(units).finish(),
            Self::Apply => f.write_str("Apply"),
            Self::Discard => f.write_str("Discard"),
            Self::FormatSd => f.write_str("FormatSd"),
            Self::ConfirmFormatSd { ticket } => {
                f.debug_struct("ConfirmFormatSd").field("ticket", ticket).finish()
            }
            Self::CancelFormatSd => f.write_str("CancelFormatSd"),
        }
    }
}

/// Every row, in the order the tab shows them: the phone's, then the device's.
const ROWS: [Row; 11] = [
    Row::WaitForFix,
    Row::RememberBridge,
    Row::Pool,
    Row::Planner,
    Row::SparseNodes,
    Row::Fan,
    Row::Bluetooth,
    Row::WardriveEsp,
    Row::SdLog,
    Row::SdSpeed,
    Row::GpsRate,
];

/// Whose `row` is.
const fn group(row: Row) -> Group {
    match row {
        Row::WaitForFix | Row::RememberBridge => Group::Phone,
        Row::Pool
        | Row::Planner
        | Row::SparseNodes
        | Row::Fan
        | Row::Bluetooth
        | Row::WardriveEsp
        | Row::SdLog
        | Row::SdSpeed
        | Row::GpsRate => Group::Bridge,
    }
}

/// The view of the device the tab reads, or `None` with no device: before it has announced
/// itself, and with no view yet.
pub(crate) fn device(stage: Stage, view: Option<&View>) -> Option<&View> {
    match stage {
        Stage::NoBridge | Stage::Connecting => None,
        Stage::Idle | Stage::WaitingForFix | Stage::Scanning | Stage::Stopping | Stage::Summary => {
            view
        }
    }
}

/// Whether the tab hides `row`: the update rate, while the device's receiver does not talk.
fn hidden(row: Row, device: Option<&View>) -> bool {
    row == Row::GpsRate && device.and_then(wording::bridge_receiver).is_none()
}

/// Why `row` of `form` holds no value. With no device every device row is `NoBridge`, whatever
/// the form says (the module's `//!`).
fn lock(form: &Form, row: Row, device: Option<&View>) -> Option<Lock> {
    match device {
        Some(view) => form.lock(row, view),
        None => match group(row) {
            Group::Bridge => Some(Lock::NoBridge),
            Group::Phone => None,
        },
    }
}

/// Whether a step reaches `row`: it is neither hidden nor locked.
fn steps(form: &Form, row: Row, device: Option<&View>) -> bool {
    !hidden(row, device) && lock(form, row, device).is_none()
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
    /// Done: seed the form again, and say this.
    Done(TextLine),
    /// Something stays staged: say this.
    Staged(TextLine),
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
    /// The units the phone chose.
    units: Units,
}

impl Tab {
    /// The tab, seeded with `seed`.
    pub(crate) fn new(seed: Form) -> Self {
        Self {
            form: seed.clone(),
            seeded: seed,
            excluded_refusal: None,
            sd_format: None,
            units: Units::default(),
        }
    }

    /// Whether something is staged.
    pub(crate) fn dirty(&self) -> bool {
        self.form != self.seeded
    }

    /// The units the phone chose.
    pub(crate) fn units(&self) -> Units {
        self.units
    }

    /// Whether a device row is staged.
    fn device_staged(&self) -> bool {
        let edit = self.form.edit();
        edit.pool.is_some()
            || edit.planner.is_some()
            || edit.fan.is_some()
            || edit.bluetooth.is_some()
            || edit.wardrive_esp.is_some()
            || edit.sd_log.is_some()
            || edit.sd_speed.is_some()
            || edit.gps_rate.is_some()
    }

    /// Follow `seed`, a fresh seed of the form (the module's `//!`). A staged device row holds
    /// the form as it is; otherwise the form takes `seed`, carrying the phone's side over. When
    /// `device` arrived or went it takes `seed` whatever is staged, and the notice says when a
    /// staged device row is dropped.
    pub(crate) fn follow(&mut self, seed: Form, device: Option<Device>) -> Option<TextLine> {
        let dropped = self.device_staged();
        match device {
            None if !self.dirty() => self.reseed(seed),
            None if dropped => {}
            None => self.carry(seed),
            Some(device) => {
                self.carry(seed);
                return dropped.then(|| TextLine::new(words::dropped(device), Tone::Warning));
            }
        }
        None
    }

    /// Take `seed`, with what is staged on the phone's side carried over: the keys, the excluded
    /// list, wait for gps and remember.
    fn carry(&mut self, seed: Form) {
        let mut next = seed.clone();
        if self.form.api_keys() != self.seeded.api_keys() {
            *next.api_keys_mut() = self.form.api_keys().clone();
        }
        if self.form.excluded() != self.seeded.excluded() {
            set_excluded(&mut next, self.form.excluded());
        }
        for (row, staged, was, now) in [
            (
                Row::WaitForFix,
                self.form.wait_for_fix(),
                self.seeded.wait_for_fix(),
                next.wait_for_fix(),
            ),
            (
                Row::RememberBridge,
                self.form.remember_bridge(),
                self.seeded.remember_bridge(),
                next.remember_bridge(),
            ),
        ] {
            if staged != was && staged != now {
                next.step(row, 1);
            }
        }
        self.form = next;
        self.seeded = seed;
    }

    /// Take `seed` as both the form and its seed, dropping what is staged.
    pub(crate) fn reseed(&mut self, seed: Form) {
        self.form = seed.clone();
        self.seeded = seed;
    }

    /// Step `row` by `delta`, unless the model locks or hides it, read against `device`.
    pub(crate) fn step(&mut self, row: Row, delta: i8, device: Option<&View>) {
        if steps(&self.form, row, device) {
            self.form.step(row, delta);
        }
    }

    /// Stage `key` as `text`, trimmed; an empty text clears it.
    pub(crate) fn set_key(&mut self, key: KeyName, text: &str) {
        let keys = self.form.api_keys_mut();
        let field = match key {
            KeyName::Wdgwars => &mut keys.wdgwars,
            KeyName::WigleName => &mut keys.wigle_name,
            KeyName::WigleToken => &mut keys.wigle_token,
        };
        text.trim().clone_into(field);
    }

    /// Add `ssid` to the excluded list, or say why it is refused.
    pub(crate) fn add_excluded(&mut self, ssid: String) {
        self.excluded_refusal = self
            .form
            .add_excluded(ssid)
            .err()
            .map(|refusal| TextLine::new(words::refusal(refusal), Tone::Warning));
    }

    /// Remove the excluded SSID at `index`, if there is one.
    pub(crate) fn remove_excluded(&mut self, index: u32) {
        self.excluded_refusal = None;
        if let Ok(index) = usize::try_from(index) {
            self.form.remove_excluded(index);
        }
    }

    /// Set the units.
    pub(crate) fn set_units(&mut self, units: Units) {
        self.units = units;
    }

    /// Drop what is staged, and the format confirm, seeding the form with `seed`.
    pub(crate) fn discard(&mut self, seed: Form) {
        self.excluded_refusal = None;
        self.sd_format = None;
        self.reseed(seed);
    }

    /// Clear the SSID refusal, as every Apply does.
    pub(crate) fn clear_refusal(&mut self) {
        self.excluded_refusal = None;
    }

    /// Put what is staged in force through `controls`, against `snapshot`, the list first (the
    /// module's `//!`).
    pub(crate) fn apply_live(&mut self, controls: &Controls, snapshot: &Snapshot) -> Applying {
        self.clear_refusal();
        let list = (self.form.excluded() != self.seeded.excluded()).then(|| self.form.excluded());
        if let Some(ssids) = list {
            if controls.apply_excluded(ssids).is_err() {
                return Applying::Staged(TextLine::new(wording::ENGINE_BUSY, Tone::Warning));
            }
            // In force: a retry of the rest does not send it again.
            set_excluded(&mut self.seeded, ssids);
        }
        let edit = self.form.edit();
        match controls.apply(&edit, snapshot) {
            Ok(applied) => {
                let excluded = list.is_some().then_some(edit.excluded_ssids.len());
                Applying::Done(words::applied(&edit, &applied, excluded))
            }
            Err(_) if list.is_some() => {
                Applying::Staged(TextLine::new(words::LIST_ONLY, Tone::Warning))
            }
            Err(_) => Applying::Staged(TextLine::new(wording::ENGINE_BUSY, Tone::Warning)),
        }
    }

    /// Save what is staged through `settings`, with no device to tell.
    pub(crate) fn apply_offline(&mut self, settings: &Settings) -> Applying {
        self.clear_refusal();
        Applying::Done(words::saved(&settings.save(&self.form.edit(), None)))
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

/// The state of a key `now`, against `seeded`.
fn key_state(now: &str, seeded: &str) -> KeyState {
    match (now == seeded, now.is_empty()) {
        (true, true) => KeyState::NotSet,
        (true, false) => KeyState::Set,
        (false, true) => KeyState::Cleared,
        (false, false) => KeyState::Changed,
    }
}

/// The card for `row` of `form`, or `None` while it is hidden.
fn card(form: &Form, row: Row, device: Option<&View>) -> Option<RowCard> {
    if hidden(row, device) {
        return None;
    }
    let locked = lock(form, row, device);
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
        Row::Bluetooth => on(form.bluetooth()),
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
        lock: locked.map(|locked| TextLine::new(words::lock(locked), Tone::Hint)),
        can_step_down: moves(-1),
        can_step_up: moves(1),
        note,
    })
}

/// The Settings tab at `stage`, from `view`, the watch's or the capture's latest. `controls_live`
/// says a watch or a capture takes commands.
#[must_use]
pub(crate) fn model(
    tab: &Tab,
    stage: Stage,
    view: Option<&View>,
    controls_live: bool,
) -> SettingsModel {
    let device = device(stage, view);
    let (form, seeded) = (&tab.form, &tab.seeded);
    let (keys, was) = (form.api_keys(), seeded.api_keys());
    SettingsModel {
        rows: ROWS.into_iter().filter_map(|row| card(form, row, device)).collect(),
        bridge_title: device
            .and_then(|view| view.bridge.as_ref())
            .map(|bridge| TextLine::new(wording::device_name(&bridge.mac_tail), Tone::Text)),
        keys: KeysShown {
            wdgwars: key_state(&keys.wdgwars, &was.wdgwars),
            wigle_name: key_state(&keys.wigle_name, &was.wigle_name),
            wigle_token: key_state(&keys.wigle_token, &was.wigle_token),
        },
        excluded: form.excluded().to_vec(),
        excluded_refusal: tab.excluded_refusal.clone(),
        dirty: tab.dirty(),
        sd: device
            .and_then(|view| wording::sd(&view.settings.sd))
            .map(|sd| TextLine::new(sd, Tone::Text)),
        can_format_sd: can_format(device, controls_live).is_some(),
        sd_format: tab.sd_format.clone(),
        units: tab.units,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc;
    use wartui_app::settings::{Link, parse};
    use wartui_bridge::BridgeInfo;
    use wartui_bridge::remember::BridgeMemory;
    use wartui_core::engine::{BridgeStatus, Command, EngineConfig, FleetEngine, Now, StoreStats};
    use wartui_core::gps::{GpsCounters, GpsStatus, GpsView};
    use wartui_core::nmea::Sky;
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
        });
        snapshot
    }

    fn view(snapshot: &Snapshot) -> View {
        View::of(snapshot, Link::Bluetooth)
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

    fn card_of(model: &SettingsModel, row: Row) -> Option<&RowCard> {
        model.rows.iter().find(|card| card.row == row)
    }

    fn shown(model: &SettingsModel, row: Row) -> &RowCard {
        card_of(model, row).unwrap_or_else(|| panic!("{row:?} is shown"))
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
        tab.step(Row::GpsRate, 1, Some(&silent));
        assert!(!tab.dirty());
    }

    #[test]
    fn settings_model_never_carries_key_text_when_keys_are_set() {
        let settings = kept(&format!("[api-keys]\nwdgwars = \"{KEY}\"\n"));
        let mut tab = offline(&settings);
        tab.set_key(KeyName::WigleToken, "staged789token");

        let model = model(&tab, Stage::NoBridge, None, false);

        let printed = format!("{model:?} {tab:?}");
        assert!(!printed.contains(KEY), "{printed}");
        assert!(!printed.contains("staged789token"), "{printed}");
        assert_eq!(
            model.keys,
            KeysShown {
                wdgwars: KeyState::Set,
                wigle_name: KeyState::NotSet,
                wigle_token: KeyState::Changed,
            }
        );
    }

    #[test]
    fn settings_model_refuses_ssid_when_listed_twice() {
        let mut tab = offline(&kept(""));
        tab.add_excluded("HomeNet".to_owned());
        tab.add_excluded("HomeNet".to_owned());

        let refused = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(refused.excluded, ["HomeNet"]);
        let refusal = refused.excluded_refusal.map(|line| line.text);
        assert_eq!(refusal.as_deref(), Some("already listed"));

        tab.remove_excluded(0);
        let removed = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(removed.excluded_refusal, None, "a remove clears it");
        assert!(removed.excluded.is_empty());
    }

    #[test]
    fn settings_model_is_dirty_when_a_row_has_moved() {
        let view = view(&reporting());
        let mut tab = idle(&view);
        assert!(!model(&tab, Stage::Idle, Some(&view), true).dirty);

        tab.step(Row::Pool, 1, Some(&view));
        let moved = model(&tab, Stage::Idle, Some(&view), true);
        assert!(moved.dirty);
        assert_eq!(shown(&moved, Row::Pool).value.text, ChannelPool::Eu.to_string());

        tab.step(Row::Pool, -1, Some(&view));
        assert!(!model(&tab, Stage::Idle, Some(&view), true).dirty, "moved back");
    }

    #[test]
    fn settings_model_locks_scan_bt_with_no_bridge_when_none_is_connected() {
        let tab = offline(&kept(""));
        // A view from before the device answered is not the device's.
        let early = view(&reporting());
        for (stage, view) in [(Stage::NoBridge, None), (Stage::Connecting, Some(&early))] {
            let model = model(&tab, stage, view, false);
            let bluetooth = shown(&model, Row::Bluetooth);
            let lock = bluetooth.lock.as_ref().map(|lock| lock.text.as_str());
            assert_eq!(lock, Some("no device"), "{stage:?}");
            assert_eq!(bluetooth.kind, RowKind::Switch { on: false });
        }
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

        tab.step(Row::WardriveEsp, -1, Some(&view));

        let after = model(&tab, Stage::Idle, Some(&view), true);
        let esp = shown(&after, Row::WardriveEsp);
        assert_eq!(esp.kind, RowKind::Switch { on: true });
        let note = esp.note.as_ref().map(|note| note.text.as_str());
        assert_eq!(note, Some(words::WARDRIVE_ESP_OPEN));
        assert!(esp.can_step_down && esp.can_step_up, "a switch flips either way");
    }

    #[test]
    fn settings_model_shows_key_as_changed_when_staged() {
        let mut tab = offline(&kept(&format!("[api-keys]\nwdgwars = \"{KEY}\"\n")));

        tab.set_key(KeyName::WigleName, "  AIDexamplename  ");
        tab.set_key(KeyName::Wdgwars, "");

        let model = model(&tab, Stage::NoBridge, None, false);
        assert_eq!(model.keys.wigle_name, KeyState::Changed);
        assert_eq!(model.keys.wdgwars, KeyState::Cleared);
        assert!(model.dirty);
        assert_eq!(tab.form.api_keys().wigle_name, "AIDexamplename", "trimmed");
    }

    #[test]
    fn settings_model_reseeds_when_bridge_reports_a_new_value_and_nothing_is_staged() {
        let first = view(&reporting());
        let mut tab = idle(&first);
        let settings = kept("");

        let us = view(&Snapshot { pool: Some(ChannelPool::Us), ..reporting() });
        assert_eq!(tab.follow(Form::open(&us, &settings), None), None);
        let followed = model(&tab, Stage::Idle, Some(&us), true);
        assert_eq!(shown(&followed, Row::Pool).value.text, ChannelPool::Us.to_string());

        // Staged, the form stands.
        tab.step(Row::Fan, 1, Some(&us));
        let eu = view(&Snapshot { pool: Some(ChannelPool::Eu), ..reporting() });
        tab.follow(Form::open(&eu, &settings), None);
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
        // The form itself steps both with no device.
        let mut tab = offline(&kept(""));
        for row in [Row::Bluetooth, Row::GpsRate, Row::Pool] {
            tab.step(row, 1, None);
        }
        assert!(!tab.dirty());

        // The even plan locks sparse nodes.
        let view = view(&reporting());
        let mut tab = idle(&view);
        let sparse = shown(&model(&tab, Stage::Idle, Some(&view), true), Row::SparseNodes).clone();
        assert_eq!(sparse.lock.map(|lock| lock.text).as_deref(), Some("even plan"));
        tab.step(Row::SparseNodes, 1, Some(&view));
        assert!(!tab.dirty());
    }

    /// An idle tab with a list edit and the pool moved, and controls over a channel of one.
    fn staged_twice() -> (Tab, Snapshot, Controls, mpsc::Receiver<Command>) {
        let snapshot = reporting();
        let view = view(&snapshot);
        let mut tab = idle(&view);
        tab.add_excluded("HomeNet".to_owned());
        tab.step(Row::Pool, 1, Some(&view));
        let (commands, received) = mpsc::channel(1);
        (tab, snapshot, Controls::new(commands, kept("")), received)
    }

    #[test]
    fn settings_apply_stages_everything_when_engine_is_busy_at_the_list() {
        let (mut tab, snapshot, controls, mut received) = staged_twice();
        controls.command(Command::OpenPairing).expect("room for one");

        let applying = tab.apply_live(&controls, &snapshot);

        let busy = TextLine::new(wording::ENGINE_BUSY, Tone::Warning);
        assert_eq!(applying, Applying::Staged(busy));
        assert!(matches!(received.try_recv(), Ok(Command::OpenPairing)));
        assert!(received.try_recv().is_err(), "nothing else was sent");
        assert!(tab.dirty());
        assert_eq!(tab.form.excluded(), ["HomeNet"]);
        assert!(tab.seeded.excluded().is_empty(), "the list is not in force");
        assert_eq!(tab.form.edit().pool, Some(ChannelPool::Eu));
    }

    #[test]
    fn settings_apply_keeps_rows_staged_when_engine_is_busy_after_the_list() {
        let (mut tab, snapshot, controls, mut received) = staged_twice();

        let applying = tab.apply_live(&controls, &snapshot);

        assert_eq!(applying, Applying::Staged(TextLine::new(words::LIST_ONLY, Tone::Warning)));
        assert!(matches!(received.try_recv(), Ok(Command::SetExcludedSsids { .. })));
        assert!(received.try_recv().is_err(), "the pool found no room");
        assert!(tab.dirty(), "the pool stays staged");
        assert_eq!(tab.form.edit().pool, Some(ChannelPool::Eu));
        assert_eq!(tab.seeded.excluded(), ["HomeNet"], "the list is in force");
    }

    #[test]
    fn settings_intent_hides_key_text_when_debug_printed() {
        let intent = SettingsIntent::SetKey { key: KeyName::Wdgwars, text: KEY.to_owned() };

        let printed = format!("{intent:?}");

        assert_eq!(printed, "SetKey { key: Wdgwars, .. }");
        let wrapped = format!("{:?}", crate::Intent::Settings(intent));
        assert!(!wrapped.contains(KEY), "{wrapped}");
    }
}
