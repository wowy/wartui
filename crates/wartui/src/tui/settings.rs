//! The settings modal shows what is in force, not what `wartui.toml` holds. The two
//! differ after a hand edit or a failed save, and the operator is changing the running
//! capture. `Enter` puts every row in force, then writes every row to the file.
//!
//! `Enter` on the excluded-SSIDs page applies and saves only the list, then returns to
//! the rows. The operator opened the page to change the list, not the rows above it, so
//! their pending edits stay pending for the main `Enter` or `Esc`. `Esc` on the page drops
//! only the page's edits, so backing out of a list never costs the rows above it either.
//!
//! The pool, planner, sparse nodes, fan, bluetooth, wardrive esp, and sd card log and speed rows
//! are the bridge's, and are never written to `wartui.toml`. Each shows what the bridge last
//! reported, and `Enter` sends it only when the row moved. The bridge stores the pool, planner,
//! sparse nodes, fan, wardrive esp, log and speed and boots into them. The planner and sparse nodes rows travel
//! together, as one `SetPlanner`, and sparse nodes steps only under the weighted planner, the one
//! deal that reads it.
//! It keeps no scan mode, so the bluetooth row is held by the run, which starts the scan in that
//! mode again after the bridge reboots. The bridge picks which node scans Bluetooth.
//!
//! The sd card's format row is an action, not a setting: nothing in it is applied or saved. Its
//! value is drawn from the live view on every frame, so a format's progress shows while the
//! modal is open. `Enter` on it asks [`super::ui::Ui`] to confirm a format, which erases the card,
//! and the modal stays open behind the confirm with its edits.
//!
//! The gps section holds two rows. Wait for gps is the file's `[gps] wait-for-fix`, which `run`
//! reads at launch. A run decides at launch whether it waits, so the row applies from the next
//! launch. The waiting-for-GPS pop-up's box writes the same key, through
//! [`Settings::save_wait_for_fix`]. Update rate is the bridge receiver's rate, which the host holds
//! rather than the bridge: it shows the rate in force, `Enter` sends it to the engine when it
//! moved, which writes it to the receiver at once, and saves it as `[gps] bridge-rate-hz` for the
//! next launch.
//!
//! On `Enter` the modal hands its rows to [`Controls::apply`] as a [`SettingsEdit`],
//! and words what it did. Every write to `wartui.toml` goes through [`Settings`]
//! (`crates/wartui-app/src/settings/saved.rs` `//!` gives the save rules). `flash-bridge` is the
//! one other writer, and runs as its own command.

use std::fmt::Display;

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState};
use wartui_app::session::Controls;
use wartui_app::settings::{ApiKeys, Busy, SaveError, Settings, SettingsEdit};
use wartui_app::view::{SdShown, View};
use wartui_core::engine::Snapshot;
use wartui_core::ubx;
use wartui_proto::fan::FanDuty;
use wartui_proto::link::SdState;
use wartui_proto::plan::{ChannelPool, PlanSettings, Planner, SparseNodes};
use wartui_proto::sd::SdSpeed;

use super::centered_rect;
use super::ui::ENGINE_BUSY;
use crate::config;
use crate::text::{SdForm, sd_card_text, sd_text};

/// One row of the settings modal. A new setting adds a variant here and a row in
/// [`draw_settings_modal`]. The API key rows take typed text, through
/// [`ConfigModal::text_row`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Pool,
    Planner,
    SparseNodes,
    Fan,
    Bluetooth,
    WardriveEsp,
    RememberBridge,
    ExcludedSsids,
    WaitForGps,
    GpsRate,
    WdgwarsKey,
    WigleName,
    WigleToken,
    SdLog,
    SdSpeed,
    SdCard,
}

/// Every row of the settings modal, top to bottom, in the order `next` and `prev` walk.
const FIELDS: [Field; 16] = [
    Field::Pool,
    Field::Planner,
    Field::SparseNodes,
    Field::Fan,
    Field::Bluetooth,
    Field::WardriveEsp,
    Field::RememberBridge,
    Field::ExcludedSsids,
    Field::WaitForGps,
    Field::GpsRate,
    Field::WdgwarsKey,
    Field::WigleName,
    Field::WigleToken,
    Field::SdLog,
    Field::SdSpeed,
    Field::SdCard,
];

impl Field {
    /// The row below. The last row stays put rather than wrapping.
    fn next(self) -> Self {
        let index = FIELDS.iter().position(|&field| field == self).unwrap_or(0);
        FIELDS[(index + 1).min(FIELDS.len() - 1)]
    }

    /// The row above. The first row stays put rather than wrapping.
    fn prev(self) -> Self {
        let index = FIELDS.iter().position(|&field| field == self).unwrap_or(0);
        FIELDS[index.saturating_sub(1)]
    }
}

/// The settings modal's state while open. Seeded from the view at opening, then
/// edited independently of it. The format row holds nothing: it reads the live view.
#[derive(Debug, Clone)]
pub(super) struct ConfigModal {
    selected: Field,
    /// The first line the main page showed last frame. A draw moves it only as far as keeps the
    /// selected row in view, so `j` and `k` inside the window move the cursor, not the lines.
    scroll: usize,
    /// The pool row's current value, edited by `step`, or `None` while no bridge has reported a
    /// pool.
    pool: Option<ChannelPool>,
    /// The pool the bridge reported when the modal opened, so `Enter` sends only a change.
    pool_seed: Option<ChannelPool>,
    /// The planner and sparse nodes rows' values, or `None` while no bridge has reported a
    /// planner.
    planner: Option<PlanSettings>,
    /// The planner the bridge reported when the modal opened, so `Enter` sends only a change.
    planner_seed: Option<PlanSettings>,
    /// The fan row's duty, or `None` while no bridge has reported a fan.
    fan: Option<FanDuty>,
    /// The duty the bridge reported when the modal opened, so `Enter` sends only a change.
    fan_seed: Option<FanDuty>,
    /// Whether the bluetooth row asks for the Bluetooth scan, or `None` while the bridge reports
    /// the scan stopped.
    bluetooth: Option<bool>,
    /// The bluetooth row as the modal opened, so `Enter` sends only a change.
    bluetooth_seed: Option<bool>,
    /// Whether the bridge lets a phone link as a WardriveESP board, or `None` while no bridge has
    /// reported it.
    wardrive_esp: Option<bool>,
    /// The wardrive esp row as the bridge reported it when the modal opened, so `Enter` sends
    /// only a change.
    wardrive_esp_seed: Option<bool>,
    /// Whether the bridge logs to its microSD card, or `None` while no bridge with a card slot has
    /// reported it.
    sd_log: Option<bool>,
    /// The log row as the bridge reported it when the modal opened, so `Enter` sends only a
    /// change.
    sd_log_seed: Option<bool>,
    /// The microSD card's bus clock, or `None` while no bridge with a card slot has reported it.
    sd_speed: Option<SdSpeed>,
    /// The speed row as the bridge reported it when the modal opened, so `Enter` sends only a
    /// change.
    sd_speed_seed: Option<SdSpeed>,
    /// Whether the link was up when the modal opened. While it is down, the pool, planner, fan,
    /// wardrive esp, log and speed rows are `None`: a value sent then would be dropped, not
    /// stored.
    bridge_up: bool,
    /// Whether `run` remembers the bridge it connected to.
    remember_bridge: bool,
    /// Whether `run` holds the scan for a GPS fix, from the next launch.
    wait_for_gps: bool,
    /// The bridge GPS receiver's rate, in hertz within [`ubx::RATE_HZ`].
    gps_rate: u8,
    /// The rate in force when the modal opened, so `Enter` sends only a change.
    gps_rate_seed: u8,
    /// The WDGWars API key, typed or pasted. Empty means not set.
    wdgwars_key: String,
    /// WiGLE's API Name, typed or pasted. Empty means not set.
    wigle_name: String,
    /// WiGLE's API Token, typed or pasted. Empty means not set.
    wigle_token: String,
    /// The SSIDs never captured, edited on [`Page::Excluded`].
    excluded: Vec<String>,
    /// Which page of the modal is showing.
    page: Page,
}

/// The modal's pages. The main rows, or the list one row opens.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Page {
    Main,
    Excluded {
        /// The selected entry of [`ConfigModal::excluded`].
        cursor: usize,
        /// The SSID being typed after `a`, or `None` while moving through the list.
        input: Option<String>,
        /// Why the last `Enter` in the input refused it.
        error: Option<&'static str>,
        /// The list as the page opened, restored when `Esc` backs out.
        before: Vec<String>,
    },
}

/// How far one step moves the fan row, in percent.
const FAN_STEP: u8 = 5;

/// Step `current` by [`FAN_STEP`] in `delta`'s direction, stopping at 0 and 100.
fn step_fan(current: FanDuty, delta: i8) -> FanDuty {
    let pct = match delta.signum() {
        1 => current.get().saturating_add(FAN_STEP).min(100),
        -1 => current.get().saturating_sub(FAN_STEP),
        _ => current.get(),
    };
    FanDuty::new(pct).unwrap_or(current)
}

/// Step `current` by 1 Hz in `delta`'s direction, stopping at either end of [`ubx::RATE_HZ`].
fn step_rate(current: u8, delta: i8) -> u8 {
    let rate = match delta.signum() {
        1 => current.saturating_add(1),
        -1 => current.saturating_sub(1),
        _ => current,
    };
    rate.clamp(*ubx::RATE_HZ.start(), *ubx::RATE_HZ.end())
}

/// `All → Eu → Us`, the order the pool row steps through.
const POOL_STEPS: [ChannelPool; 3] = [ChannelPool::All, ChannelPool::Eu, ChannelPool::Us];

/// Step `current` one place through [`POOL_STEPS`], wrapping past either end.
fn step_pool(current: ChannelPool, delta: i8) -> ChannelPool {
    let len = POOL_STEPS.len();
    let index = POOL_STEPS.iter().position(|&pool| pool == current).unwrap_or(0);
    let index = match delta.signum() {
        1 => (index + 1) % len,
        -1 => (index + len - 1) % len,
        _ => index,
    };
    POOL_STEPS[index]
}

/// Step `current` one place through [`Planner::ALL`], wrapping past either end.
fn step_planner(current: Planner, delta: i8) -> Planner {
    let len = Planner::ALL.len();
    let index = Planner::ALL.iter().position(|&planner| planner == current).unwrap_or(0);
    let index = match delta.signum() {
        1 => (index + 1) % len,
        -1 => (index + len - 1) % len,
        _ => index,
    };
    Planner::ALL[index]
}

/// Step `current` one place through [`SdSpeed::ALL`], wrapping past either end.
fn step_sd_speed(current: SdSpeed, delta: i8) -> SdSpeed {
    let len = SdSpeed::ALL.len();
    let index = SdSpeed::ALL.iter().position(|&speed| speed == current).unwrap_or(0);
    let index = match delta.signum() {
        1 => (index + 1) % len,
        -1 => (index + len - 1) % len,
        _ => index,
    };
    SdSpeed::ALL[index]
}

/// Step `current` one place through [`SparseNodes::ALL`], stopping at `auto` and at 4.
fn step_sparse_nodes(current: SparseNodes, delta: i8) -> SparseNodes {
    let last = SparseNodes::ALL.len() - 1;
    let index = SparseNodes::ALL.iter().position(|&sparse| sparse == current).unwrap_or(0);
    let index = match delta.signum() {
        1 => (index + 1).min(last),
        -1 => index.saturating_sub(1),
        _ => index,
    };
    SparseNodes::ALL[index]
}

impl ConfigModal {
    /// Step the selected row by one. The pool, planner and speed rows wrap past their ends, and
    /// the fan, sparse nodes and update rate rows stop at them.
    ///
    /// | Row | Step |
    /// |---|---|
    /// | pool | one place in [`POOL_STEPS`]; none at `no bridge` |
    /// | planner | one place in [`Planner::ALL`]; none at `no bridge` |
    /// | sparse nodes | one place in [`SparseNodes::ALL`], stopping at `auto` and 4; none at `even deal` or `no bridge` |
    /// | fan | [`FAN_STEP`], stopping at 0 and 100; none at `no fan` |
    /// | bluetooth | flips; none at `scan stopped` |
    /// | wardrive esp | flips; none at `no bridge` |
    /// | log | flips; none at `no bridge` or `no slot` |
    /// | speed | one place in [`SdSpeed::ALL`]; none at `no bridge` or `no slot` |
    /// | remember | flips |
    /// | wait for gps | flips |
    /// | update rate | 1 Hz, stopping at 1 and 5 |
    /// | excluded ssids | none; [`Self::on_key`] opens its page |
    /// | wdgwars, wigle name, wigle token | none; [`Self::on_key`] types into it |
    /// | format | none; `Enter` asks to format the card ([`sd_row`]) |
    fn step(&mut self, delta: i8) {
        match self.selected {
            Field::Pool => self.pool = self.pool.map(|pool| step_pool(pool, delta)),
            Field::Planner => {
                if let Some(settings) = self.planner.as_mut() {
                    settings.planner = step_planner(settings.planner, delta);
                }
            }
            // The even deal reads no sparse node count, so there is nothing to step.
            Field::SparseNodes => {
                if let Some(settings) =
                    self.planner.as_mut().filter(|settings| settings.planner == Planner::Weighted)
                {
                    settings.sparse_nodes = step_sparse_nodes(settings.sparse_nodes, delta);
                }
            }
            Field::Fan => self.fan = self.fan.map(|duty| step_fan(duty, delta)),
            Field::Bluetooth => {
                if delta != 0 {
                    self.bluetooth = self.bluetooth.map(|on| !on);
                }
            }
            Field::WardriveEsp => {
                if delta != 0 {
                    self.wardrive_esp = self.wardrive_esp.map(|on| !on);
                }
            }
            Field::SdLog => {
                if delta != 0 {
                    self.sd_log = self.sd_log.map(|on| !on);
                }
            }
            Field::SdSpeed => {
                self.sd_speed = self.sd_speed.map(|speed| step_sd_speed(speed, delta))
            }
            Field::RememberBridge => {
                if delta != 0 {
                    self.remember_bridge = !self.remember_bridge;
                }
            }
            Field::WaitForGps => {
                if delta != 0 {
                    self.wait_for_gps = !self.wait_for_gps;
                }
            }
            Field::GpsRate => self.gps_rate = step_rate(self.gps_rate, delta),
            // Text rows, a row that opens a page, and an action. `on_key` handles all three.
            Field::WdgwarsKey
            | Field::WigleName
            | Field::WigleToken
            | Field::ExcludedSsids
            | Field::SdCard => {}
        }
    }
}

/// What a key did to the open modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ModalAction {
    /// Still open: a row moved, stepped or was typed into, or the key was unbound.
    Stay,
    /// `Esc` or `q`: close without applying.
    Close,
    /// `Enter`: apply every row, save, and close.
    Apply,
    /// `Enter` on the excluded-SSIDs page: apply and save only the list, then return to
    /// the rows.
    SaveExcluded,
    /// `Enter` on the sd card row with a card to format: ask to confirm, and stay open.
    FormatSd,
}

impl ConfigModal {
    /// Open the modal, seeded from what is in force (`wartui_app::view::SettingsShown`).
    pub(super) fn open(view: &View, settings: &Settings) -> Self {
        let shown = &view.settings;
        let bridge_up = view.link.up;
        let pool = shown.pool;
        let planner = shown.planner.map(PlanSettings::from);
        let wardrive_esp = shown.wardrive_esp;
        let sd_log = shown.sd_log;
        let sd_speed = shown.sd_speed;
        let fan = shown.fan_duty_pct.and_then(FanDuty::new);
        let bluetooth = shown.bluetooth;
        let saved = settings.saved();
        Self {
            selected: Field::Pool,
            scroll: 0,
            pool,
            pool_seed: pool,
            planner,
            planner_seed: planner,
            fan,
            fan_seed: fan,
            bluetooth,
            bluetooth_seed: bluetooth,
            wardrive_esp,
            wardrive_esp_seed: wardrive_esp,
            sd_log,
            sd_log_seed: sd_log,
            sd_speed,
            sd_speed_seed: sd_speed,
            bridge_up,
            // The engine does not hold this one, so it comes from the handle.
            remember_bridge: settings.memory().is_enabled(),
            // The file's, since a run reads it only at launch.
            wait_for_gps: saved.gps.waits_for_fix(),
            // The engine's, which holds it for the receiver.
            gps_rate: shown.gps_rate_hz,
            gps_rate_seed: shown.gps_rate_hz,
            // Nor these. They are what the file holds, hand edits included.
            wdgwars_key: saved.api_keys.wdgwars,
            wigle_name: saved.api_keys.wigle_name,
            wigle_token: saved.api_keys.wigle_token,
            excluded: shown.excluded_ssids.clone(),
            page: Page::Main,
        }
    }

    /// The selected row's text, when it is one of the API key rows.
    fn text_row(&mut self) -> Option<&mut String> {
        match self.selected {
            Field::WdgwarsKey => Some(&mut self.wdgwars_key),
            Field::WigleName => Some(&mut self.wigle_name),
            Field::WigleToken => Some(&mut self.wigle_token),
            Field::Pool
            | Field::Planner
            | Field::SparseNodes
            | Field::Fan
            | Field::Bluetooth
            | Field::WardriveEsp
            | Field::SdLog
            | Field::SdSpeed
            | Field::RememberBridge
            | Field::WaitForGps
            | Field::GpsRate
            | Field::ExcludedSsids
            | Field::SdCard => None,
        }
    }

    /// A key while the modal is open. `sd` is what the sd card row reads.
    pub(super) fn on_key(&mut self, key: KeyEvent, sd: &SdShown) -> ModalAction {
        if matches!(self.page, Page::Excluded { .. }) {
            return self.on_page_key(key);
        }
        if self.selected == Field::ExcludedSsids
            && matches!(key.code, KeyCode::Enter | KeyCode::Right | KeyCode::Char('l'))
        {
            self.page = Page::Excluded {
                cursor: 0,
                input: None,
                error: None,
                before: self.excluded.clone(),
            };
            return ModalAction::Stay;
        }
        // The key rows are text fields. Letters type there rather than move or close.
        if let Some(text) = self.text_row() {
            let control = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Char('u') if control => {
                    text.clear();
                    return ModalAction::Stay;
                }
                KeyCode::Char(c) if !control => {
                    text.push(c);
                    return ModalAction::Stay;
                }
                KeyCode::Backspace => {
                    text.pop();
                    return ModalAction::Stay;
                }
                KeyCode::Char(_) => return ModalAction::Stay,
                _ => {}
            }
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.selected = self.selected.next(),
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.prev(),
            KeyCode::Left | KeyCode::Char('h') => self.step(-1),
            KeyCode::Right | KeyCode::Char('l') => self.step(1),
            KeyCode::Esc | KeyCode::Char('q') => return ModalAction::Close,
            // An action, not a setting: `Enter` asks, or does nothing where the tip says why.
            KeyCode::Enter if self.selected == Field::SdCard => {
                return match sd_row(sd).1 {
                    Ok(()) => ModalAction::FormatSd,
                    Err(_) => ModalAction::Stay,
                };
            }
            KeyCode::Enter => return ModalAction::Apply,
            _ => {}
        }
        ModalAction::Stay
    }

    /// A key on the excluded-SSIDs page.
    fn on_page_key(&mut self, key: KeyEvent) -> ModalAction {
        let Page::Excluded { cursor, input, error, before } = &mut self.page else {
            return ModalAction::Stay;
        };
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(text) = input {
            match key.code {
                KeyCode::Char('u') if control => {
                    text.clear();
                    *error = None;
                }
                KeyCode::Char(c) if !control => {
                    text.push(c);
                    *error = None;
                }
                KeyCode::Backspace => {
                    text.pop();
                    *error = None;
                }
                KeyCode::Enter => match config::check_excluded_ssid(text, &self.excluded) {
                    Err(why) => *error = Some(refusal_text(why)),
                    Ok(()) => {
                        self.excluded.push(std::mem::take(text));
                        *cursor = self.excluded.len() - 1;
                        *input = None;
                        *error = None;
                    }
                },
                KeyCode::Esc => {
                    *input = None;
                    *error = None;
                }
                _ => {}
            }
            return ModalAction::Stay;
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                *cursor = (*cursor + 1).min(self.excluded.len().saturating_sub(1));
            }
            KeyCode::Up | KeyCode::Char('k') => *cursor = cursor.saturating_sub(1),
            KeyCode::Char('a') => *input = Some(String::new()),
            KeyCode::Char('d') | KeyCode::Delete if *cursor < self.excluded.len() => {
                self.excluded.remove(*cursor);
                *cursor = (*cursor).min(self.excluded.len().saturating_sub(1));
            }
            KeyCode::Esc | KeyCode::Char('q') => {
                self.excluded = std::mem::take(before);
                self.page = Page::Main;
            }
            KeyCode::Enter => return ModalAction::SaveExcluded,
            _ => {}
        }
        ModalAction::Stay
    }

    /// Return from the excluded-SSIDs page to the rows, keeping the list as edited.
    pub(super) fn leave_page(&mut self) {
        self.page = Page::Main;
    }

    /// A bracketed paste. Appended to the selected API key row, or to the SSID being
    /// typed on the excluded-SSIDs page, and ignored anywhere else. Control characters
    /// are dropped from both, so a trailing newline never reaches the file. The key rows
    /// drop whitespace too, which an SSID may hold.
    pub(super) fn paste(&mut self, text: &str) {
        if let Page::Excluded { input: Some(input), error, .. } = &mut self.page {
            input.extend(text.chars().filter(|c| !c.is_control()));
            *error = None;
            return;
        }
        if self.page != Page::Main {
            return;
        }
        let Some(row) = self.text_row() else { return };
        row.extend(text.chars().filter(|c| !c.is_whitespace() && !c.is_control()));
    }
}

/// A refusal as the page's one-line error shows it. Short, to fit the modal's width;
/// the file's messages quote the entry, which a 32-byte SSID would overflow.
fn refusal_text(refusal: config::SsidRefusal) -> &'static str {
    match refusal {
        config::SsidRefusal::Empty => "type an ssid first",
        config::SsidRefusal::TooLong => "over 32 bytes, the most an ssid holds",
        config::SsidRefusal::Listed => "already listed",
    }
}

/// The modal's rows as a [`SettingsEdit`], each of the bridge's rows and the rate only when it
/// moved: the bridge stores every pool, planner, duty, wardrive esp, log and speed setting it is
/// sent, and an unmoved bluetooth row would restate the scan.
fn edit(modal: &ConfigModal) -> SettingsEdit {
    SettingsEdit {
        pool: modal.pool.filter(|_| modal.pool != modal.pool_seed),
        // Either row moving sends both, since one command carries the pair.
        planner: modal.planner.filter(|_| modal.planner != modal.planner_seed),
        fan: modal.fan.filter(|_| modal.fan != modal.fan_seed),
        bluetooth: modal.bluetooth.filter(|_| modal.bluetooth != modal.bluetooth_seed),
        wardrive_esp: modal.wardrive_esp.filter(|_| modal.wardrive_esp != modal.wardrive_esp_seed),
        sd_log: modal.sd_log.filter(|_| modal.sd_log != modal.sd_log_seed),
        sd_speed: modal.sd_speed.filter(|_| modal.sd_speed != modal.sd_speed_seed),
        gps_rate: (modal.gps_rate != modal.gps_rate_seed).then_some(modal.gps_rate),
        remember_bridge: modal.remember_bridge,
        wait_for_fix: modal.wait_for_gps,
        api_keys: ApiKeys {
            wdgwars: modal.wdgwars_key.clone(),
            wigle_name: modal.wigle_name.clone(),
            wigle_token: modal.wigle_token.clone(),
        },
        // Its page sends it on its own `Enter` and restores it on `Esc`, so on the rows it is
        // always what is in force.
        excluded_ssids: modal.excluded.clone(),
    }
}

/// Send the modal's values to the engine and save them to `wartui.toml`. Returns the
/// notice saying what happened.
///
/// Fails with [`ENGINE_BUSY`] when the engine takes no command, and then saves
/// nothing: the file would claim settings the engine is not running.
pub(super) fn apply(
    modal: &ConfigModal,
    snapshot: &Snapshot,
    controls: &Controls,
) -> Result<String, &'static str> {
    let edit = edit(modal);
    let applied = controls.apply(&edit, snapshot).map_err(|Busy| ENGINE_BUSY)?;
    let mut text = match edit.pool {
        Some(pool) => format!("pool {pool} sent to the bridge"),
        None => "settings applied".to_owned(),
    };
    if let Some(PlanSettings { planner, sparse_nodes }) = edit.planner {
        text.push_str(&format!(
            "; planner {planner}, sparse nodes {sparse_nodes} sent to the bridge"
        ));
    }
    if let Some(duty) = edit.fan {
        text.push_str(&format!("; fan {duty} sent to the bridge"));
    }
    if let Some(on) = edit.bluetooth {
        text.push_str(if on { "; bluetooth on" } else { "; bluetooth off" });
    }
    if let Some(on) = edit.wardrive_esp {
        text.push_str(if on {
            "; wardrive esp on sent to the bridge, open to any phone in range"
        } else {
            "; wardrive esp off sent to the bridge"
        });
    }
    if let Some(on) = edit.sd_log {
        text.push_str(if on {
            "; sd log on sent to the bridge"
        } else {
            "; sd log off sent to the bridge"
        });
    }
    if let Some(speed) = edit.sd_speed {
        text.push_str(&format!("; sd speed {speed} sent to the bridge"));
    }
    if let Some(rate) = edit.gps_rate {
        text.push_str(&format!("; gps {rate} Hz"));
    }
    match applied.remember {
        Some(true) => text.push_str("; bridge remembered"),
        Some(false) => text.push_str("; bridge forgotten — each start scans for it"),
        None => {}
    }
    match applied.saved {
        Ok(place) => {
            // The row lives only in the file, so it changes nothing unless the save lands.
            if applied.wait_for_fix_moved {
                text.push_str("; gps wait from the next launch");
            }
            text.push_str(&format!("; saved to {place}"));
        }
        Err(error) => text.push_str(&unsaved(&error)),
    }
    Ok(text)
}

/// The notice suffix saying why nothing was saved.
pub(super) fn unsaved(error: &SaveError) -> String {
    match error {
        SaveError::Nowhere => "; nowhere to save it — use --config".to_owned(),
        SaveError::Invalid(_) | SaveError::Store(_) => format!("; could not save: {error}"),
    }
}

/// Send the modal's excluded SSIDs to the engine and save them to `wartui.toml`.
/// Returns the notice saying what happened. Nothing outside `excluded-ssids` changes in
/// the file, and no other row goes to the engine.
///
/// Fails with [`ENGINE_BUSY`] when the engine takes no command, and then saves
/// nothing, as [`apply`] does.
pub(super) fn apply_excluded(
    modal: &ConfigModal,
    controls: &Controls,
) -> Result<String, &'static str> {
    let saved = controls.apply_excluded(&modal.excluded).map_err(|Busy| ENGINE_BUSY)?;
    let saved = match saved {
        Ok(place) => format!("; saved to {place}"),
        Err(error) => unsaved(&error),
    };
    Ok(format!("excluded ssids: {}{saved}", excluded_count(&modal.excluded)))
}

/// The tip on the sd card row when `Enter` asks to format the card.
const FORMAT_TIP: &str = "enter formats the card and erases it";

/// The sd card row as `sd` has it: its value, and `Ok` when `Enter` asks to format the card, or
/// the tip saying why it does nothing.
///
/// | Card | Value | `Enter` |
/// |---|---|---|
/// | link down | `no bridge` | nothing |
/// | no `Status` yet | `waiting` | nothing |
/// | none | `no slot` | nothing |
/// | no card | `no card` | nothing |
/// | not FAT32, ready, or failed | its size and state | asks |
/// | formatting | `formatting…` | nothing |
fn sd_row(sd: &SdShown) -> (String, Result<(), &'static str>) {
    match *sd {
        SdShown::NoBridge => {
            ("no bridge".to_owned(), Err("no bridge to format a card on · esc cancel"))
        }
        SdShown::Waiting => {
            ("waiting".to_owned(), Err("waiting for the bridge's status · esc cancel"))
        }
        SdShown::NoSlot => {
            (sd_text(None, SdForm::Row), Err("this bridge has no card slot · esc cancel"))
        }
        SdShown::Card { state, card_mb, free_mb, can_format, .. } => {
            let action = match state {
                _ if can_format => Ok(()),
                SdState::Formatting => Err("a format is running · esc cancel"),
                _ => Err("no card in the slot · esc cancel"),
            };
            (sd_card_text(state, card_mb, free_mb, SdForm::Row), action)
        }
    }
}

/// The settings modal, centered over the live view behind it. `view` is the live one, which the
/// sd card row reads on every frame. The box is as tall as its lines. On a terminal too short
/// for them the rows scroll, with a scrollbar on the right border, and the tip line and the blank
/// above it stay pinned at the bottom, so the tip stays on screen.
pub(super) fn draw_settings_modal(frame: &mut Frame<'_>, modal: &mut ConfigModal, view: &View) {
    const WIDTH: u16 = 48;

    if let Page::Excluded { cursor, input, error, .. } = &modal.page {
        let area = centered_rect(WIDTH, 25, frame.area());
        frame.render_widget(Clear, area);
        let block = Block::bordered().title(" settings › excluded ssids ");
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let lines = excluded_page_lines(
            &modal.excluded,
            *cursor,
            input.as_deref(),
            *error,
            usize::from(inner.height),
        );
        frame.render_widget(Paragraph::new(lines), inner);
        return;
    }

    let styled = |field: Field| {
        if modal.selected == field {
            Style::new().add_modifier(Modifier::REVERSED)
        } else {
            Style::new()
        }
    };
    let row = |label: &str, value: &dyn Display, field: Field| {
        Line::from(Span::styled(format!("{label:<18}◂ {value} ▸"), styled(field)))
    };
    let on_off = |on: bool| if on { "on" } else { "off" };
    let text_row = |label: &str, value: &str, field: Field| {
        Line::from(Span::styled(format!("{label:<18}  {value}"), styled(field)))
    };
    // What fits right of the border, the 18-wide label column and its two spaces.
    let value_width = usize::from(WIDTH.min(frame.area().width)).saturating_sub(22);
    const CLEAR_TIP: &str = "ctrl-u clear · enter save · esc cancel";
    let (sd_value, sd_action) = sd_row(&view.settings.sd);
    // A bridge that reported no card slot has no log or speed to set. The card state is live, so
    // once the link drops the rows read `no bridge`, as the card's row below them does.
    let no_slot = modal.bridge_up && view.settings.sd == SdShown::NoSlot;
    // Each line with the row it draws, `None` for a heading or a blank.
    let lines = vec![
        (
            Some(Field::Pool),
            match modal.pool {
                Some(pool) => row("pool", &pool, Field::Pool),
                // Nothing to step, so no arrows.
                None => Line::from(Span::styled(
                    format!("{:<18}  no bridge", "pool"),
                    styled(Field::Pool),
                )),
            },
        ),
        (
            Some(Field::Planner),
            match modal.planner {
                Some(settings) => row("planner", &settings.planner, Field::Planner),
                // Nothing to step, so no arrows.
                None => text_row("planner", "no bridge", Field::Planner),
            },
        ),
        (
            Some(Field::SparseNodes),
            match modal.planner {
                Some(PlanSettings { planner: Planner::Weighted, sparse_nodes }) => {
                    row("sparse nodes", &sparse_nodes, Field::SparseNodes)
                }
                // The even deal reads no count, so nothing to step and no arrows.
                Some(_) => text_row("sparse nodes", "even deal", Field::SparseNodes),
                None => text_row("sparse nodes", "no bridge", Field::SparseNodes),
            },
        ),
        (
            Some(Field::Fan),
            match modal.fan {
                Some(duty) => row("fan", &duty, Field::Fan),
                // Nothing to step, so no arrows.
                None => {
                    let why = if modal.bridge_up { "no fan" } else { "no bridge" };
                    Line::from(Span::styled(format!("{:<18}  {why}", "fan"), styled(Field::Fan)))
                }
            },
        ),
        (
            Some(Field::Bluetooth),
            match modal.bluetooth {
                Some(on) => row("bluetooth", &on_off(on), Field::Bluetooth),
                // Nothing to step, so no arrows.
                None => Line::from(Span::styled(
                    format!("{:<18}  scan stopped", "bluetooth"),
                    styled(Field::Bluetooth),
                )),
            },
        ),
        (
            Some(Field::WardriveEsp),
            match modal.wardrive_esp {
                Some(on) => row("wardrive esp", &on_off(on), Field::WardriveEsp),
                // Nothing to step, so no arrows.
                None => Line::from(Span::styled(
                    format!("{:<18}  no bridge", "wardrive esp"),
                    styled(Field::WardriveEsp),
                )),
            },
        ),
        (
            Some(Field::RememberBridge),
            row("remember bridge", &on_off(modal.remember_bridge), Field::RememberBridge),
        ),
        (
            Some(Field::ExcludedSsids),
            Line::from(Span::styled(
                format!("{:<18}  {} ›", "excluded ssids", excluded_count(&modal.excluded)),
                styled(Field::ExcludedSsids),
            )),
        ),
        (None, Line::default()),
        (None, Line::from("gps")),
        (
            Some(Field::WaitForGps),
            row("wait for gps", &on_off(modal.wait_for_gps), Field::WaitForGps),
        ),
        (
            Some(Field::GpsRate),
            row("update rate", &format!("{} Hz", modal.gps_rate), Field::GpsRate),
        ),
        (None, Line::default()),
        (None, Line::from("api keys")),
        (
            Some(Field::WdgwarsKey),
            text_row("wdgwars", &mask_key(&modal.wdgwars_key), Field::WdgwarsKey),
        ),
        (
            Some(Field::WigleName),
            text_row("wigle name", &fit_name(&modal.wigle_name, value_width), Field::WigleName),
        ),
        (
            Some(Field::WigleToken),
            text_row("wigle token", &mask_key(&modal.wigle_token), Field::WigleToken),
        ),
        (None, Line::default()),
        (None, Line::from("sd card")),
        (
            Some(Field::SdLog),
            match modal.sd_log {
                Some(on) => row("log", &on_off(on), Field::SdLog),
                // Nothing to step, so no arrows.
                None => {
                    text_row("log", if no_slot { "no slot" } else { "no bridge" }, Field::SdLog)
                }
            },
        ),
        (
            Some(Field::SdSpeed),
            match modal.sd_speed {
                Some(speed) => row("speed", &speed, Field::SdSpeed),
                // Nothing to step, so no arrows.
                None => {
                    text_row("speed", if no_slot { "no slot" } else { "no bridge" }, Field::SdSpeed)
                }
            },
        ),
        // Nothing to step, so no arrows.
        (Some(Field::SdCard), text_row("format", &sd_value, Field::SdCard)),
    ];
    // The one key a text row needs that nothing else on screen says.
    let tip = Line::from(match modal.selected {
        Field::WdgwarsKey if !modal.wdgwars_key.is_empty() => CLEAR_TIP,
        Field::WigleName if !modal.wigle_name.is_empty() => CLEAR_TIP,
        Field::WigleToken if !modal.wigle_token.is_empty() => CLEAR_TIP,
        Field::ExcludedSsids => "enter open · esc cancel",
        Field::SdCard => sd_action.err().unwrap_or(FORMAT_TIP),
        _ => "enter save · esc cancel",
    });

    // The rows, then the pinned blank and tip, inside the border.
    let height = u16::try_from(lines.len() + 4).unwrap_or(u16::MAX);
    let area = centered_rect(WIDTH, height, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::bordered().title(" settings ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let pinned = inner.height.min(2);
    let rows = Rect { height: inner.height - pinned, ..inner };
    let tip_area =
        Rect { y: inner.bottom() - inner.height.min(1), height: inner.height.min(1), ..inner };
    frame.render_widget(Paragraph::new(tip), tip_area);

    let room = usize::from(rows.height);
    let top = scroll_to(modal.scroll, room, &lines, modal.selected);
    modal.scroll = top;
    let len = lines.len();
    let shown: Vec<Line<'_>> =
        lines.into_iter().skip(top).take(room).map(|(_, line)| line).collect();
    frame.render_widget(Paragraph::new(shown), rows);

    // On the right border, beside the rows only. The scrollbar panics in an empty area.
    if len > room && rows.height > 0 && area.width > 0 {
        let bar = Rect { x: area.right() - 1, width: 1, ..rows };
        // One position per offset, and a viewport of `room`, so the thumb ends on the track's
        // last cell at the largest offset.
        let mut state =
            ScrollbarState::new(len - room + 1).position(top).viewport_content_length(room);
        frame.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│")),
            bar,
            &mut state,
        );
    }
}

/// The first line to show of `lines` in `room` rows. It moves from `scroll`, the last frame's,
/// only as far as keeps `selected` in view, so a move inside the window moves the cursor, not
/// the lines. A row first in its section brings its heading into view with it, room allowing.
/// The result is clamped so no space shows below the last line.
fn scroll_to(
    scroll: usize,
    room: usize,
    lines: &[(Option<Field>, Line<'_>)],
    selected: Field,
) -> usize {
    let mut top = scroll;
    if let Some(at) = lines.iter().position(|(field, _)| *field == Some(selected)) {
        if at < top {
            top = at;
        }
        if at >= top + room {
            top = (at + 1).saturating_sub(room);
        }
        let heading = at
            .checked_sub(1)
            .filter(|&above| lines[above].0.is_none() && !lines[above].1.spans.is_empty());
        if let Some(heading) = heading
            && heading < top
            && at < heading + room
        {
            top = heading;
        }
    }
    top.min(lines.len().saturating_sub(room))
}

/// The excluded-SSIDs row's value: how many, or `none`.
fn excluded_count(excluded: &[String]) -> String {
    if excluded.is_empty() { "none".to_owned() } else { excluded.len().to_string() }
}

/// The excluded-SSIDs page in `height` lines: the list, scrolled to keep `cursor` in
/// view, then a line for a refusal, a line for the SSID being typed, and the keys.
fn excluded_page_lines(
    excluded: &[String],
    cursor: usize,
    input: Option<&str>,
    error: Option<&'static str>,
    height: usize,
) -> Vec<Line<'static>> {
    let rows = height.saturating_sub(3).max(1);
    let mut lines: Vec<Line<'static>> = if excluded.is_empty() {
        vec![Line::from("(none)")]
    } else {
        let top = cursor.saturating_sub(rows - 1);
        excluded
            .iter()
            .enumerate()
            .skip(top)
            .take(rows)
            .map(|(index, ssid)| {
                let style = if index == cursor && input.is_none() {
                    Style::new().add_modifier(Modifier::REVERSED)
                } else {
                    Style::new()
                };
                Line::from(Span::styled(ssid.clone(), style))
            })
            .collect()
    };
    lines.resize(rows, Line::default());
    lines.push(error.map(Line::from).unwrap_or_default());
    lines.push(input.map(|text| Line::from(format!("add: {text}▏"))).unwrap_or_default());
    lines.push(Line::from(if input.is_some() {
        "enter add · ctrl-u clear · esc cancel"
    } else {
        "a add · d remove · enter save · esc cancel"
    }));
    lines
}

/// What an empty API key row shows.
const NOT_SET: &str = "(not set, type or paste)";

/// The wigle name row's value: the whole name, or as much as fits in `width` and `…`.
/// WiGLE's account page shows the name openly, so the row does too.
fn fit_name(name: &str, width: usize) -> String {
    if name.is_empty() {
        return NOT_SET.to_owned();
    }
    if name.chars().count() <= width {
        return name.to_owned();
    }
    let mut shown: String = name.chars().take(width.saturating_sub(1)).collect();
    shown.push('…');
    shown
}

/// A secret as the wdgwars and wigle token rows show it, so a screen share or a photo
/// does not leak it.
///
/// | Length | Shown |
/// |---|---|
/// | 0 | [`NOT_SET`] |
/// | 1–3 | the whole key |
/// | 4–9 | `•` × (length − 3), then the last 3 |
/// | 10+ | the first 1–3, `•` × 6, then the last 3 |
///
/// The last three show so the operator sees what they typed. On a long key the first
/// few show too, so it reads as which key it is, while its middle and length stay
/// hidden.
fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    let n = chars.len();
    if n == 0 {
        return NOT_SET.to_owned();
    }
    let tail = n.min(3);
    let head = n.saturating_sub(9).min(3);
    let dots = (n - head - tail).min(6);
    let mut shown: String = chars[..head].iter().collect();
    shown.push_str(&"•".repeat(dots));
    shown.extend(&chars[n - tail..]);
    shown
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use tokio::sync::mpsc;
    use wartui_app::settings::Gps;
    use wartui_bridge::remember::BridgeMemory;
    use wartui_core::engine::Command;
    use wartui_proto::fleet::ScanMode;
    use wartui_proto::link::SdStatus;

    use super::*;
    use crate::tui::draw;
    use crate::tui::fixtures::*;
    use crate::tui::ui::Ui;

    #[test]
    fn ui_opens_modal_with_snapshot_values_when_c_key_is_pressed() {
        let mut snapshot = busy();
        snapshot.pool = Some(ChannelPool::Us);
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());

        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);

        let modal = ui.modal().expect("the modal opened");
        assert_eq!(modal.selected, Field::Pool);
        assert_eq!(modal.pool, Some(ChannelPool::Us));
        assert!(rx.try_recv().is_err(), "opening the modal sends nothing");
    }

    #[test]
    fn ui_seeds_pool_row_from_snapshot_pool_when_modal_opened() {
        let mut snapshot = busy();
        snapshot.pool = Some(ChannelPool::Eu);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());

        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);

        let modal = ui.modal().expect("the modal opened");
        assert_eq!(modal.pool, Some(ChannelPool::Eu));
    }

    #[test]
    fn ui_shows_no_bridge_and_steps_nothing_when_snapshot_pool_is_none() {
        let mut snapshot = busy();
        snapshot.pool = None;
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);
        assert_eq!(ui.modal().expect("open").pool, None);

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("pool                no bridge"), "{rendered}");

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);
        assert!(rx.try_recv().is_err(), "no pool to send");
    }

    #[test]
    fn ui_reaches_remember_bridge_row_from_pool_when_j_pressed() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &snapshot);
        assert_eq!(ui.modal().expect("still open").selected, Field::Planner);

        ui.on_modal_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &snapshot);
        assert_eq!(ui.modal().expect("still open").selected, Field::SparseNodes);

        ui.on_modal_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &snapshot);
        assert_eq!(ui.modal().expect("still open").selected, Field::Fan);

        ui.on_modal_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &snapshot);
        assert_eq!(ui.modal().expect("still open").selected, Field::Bluetooth);

        ui.on_modal_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &snapshot);
        assert_eq!(ui.modal().expect("still open").selected, Field::WardriveEsp);

        ui.on_modal_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE), &snapshot);

        assert_eq!(ui.modal().expect("still open").selected, Field::RememberBridge);
    }

    #[test]
    fn ui_steps_pool_and_wraps_at_ends_when_h_or_l_pressed() {
        let mut snapshot = busy();
        snapshot.pool = Some(ChannelPool::All);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        assert_eq!(ui.modal().expect("still open").selected, Field::Pool, "opens on the pool row");

        ui.on_modal_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), &snapshot);
        assert_eq!(
            ui.modal().expect("still open").pool,
            Some(ChannelPool::Us),
            "wraps from the start to the end"
        );

        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);
        assert_eq!(
            ui.modal().expect("still open").pool,
            Some(ChannelPool::All),
            "wraps from the end to the start"
        );

        for expected in [ChannelPool::Eu, ChannelPool::Us, ChannelPool::All].map(Some) {
            ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);
            assert_eq!(
                ui.modal().expect("still open").pool,
                expected,
                "steps forward one at a time"
            );
        }
    }

    /// The weighted planner with `sparse_nodes`.
    fn weighted(sparse_nodes: SparseNodes) -> PlanSettings {
        PlanSettings { planner: Planner::Weighted, sparse_nodes }
    }

    /// [`busy`] with the bridge dealing with `planner`.
    fn planner_snapshot(planner: PlanSettings) -> Snapshot {
        Snapshot { planner: Some(planner), ..busy() }
    }

    #[test]
    fn ui_seeds_planner_rows_from_snapshot_planner_when_modal_opened() {
        let planner = weighted(SparseNodes::fixed(3).expect("three"));
        let snapshot = planner_snapshot(planner);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());

        ui.on_key(key(KeyCode::Char('c')), &snapshot);

        let modal = ui.modal().expect("the modal opened");
        assert_eq!((modal.planner, modal.planner_seed), (Some(planner), Some(planner)));
        let rendered = modal_screen(&snapshot, &mut ui);
        assert!(rendered.contains("planner           ◂ weighted ▸"), "{rendered}");
        assert!(rendered.contains("sparse nodes      ◂ 3 ▸"), "{rendered}");
    }

    #[test]
    fn ui_shows_no_bridge_and_steps_nothing_when_snapshot_planner_is_none() {
        let snapshot = Snapshot { planner: None, ..busy() };
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        for field in [Field::Planner, Field::SparseNodes] {
            select(field, &mut ui, &snapshot);
            ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
            ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
            assert_eq!(ui.modal().expect("open").planner, None, "{field:?}");

            let rendered = modal_screen(&snapshot, &mut ui);
            assert!(rendered.contains("planner             no bridge"), "{rendered}");
            assert!(rendered.contains("sparse nodes        no bridge"), "{rendered}");

            ui.on_modal_key(key(KeyCode::Enter), &snapshot);
            assert!(rx.try_recv().is_err(), "no planner to send");
        }
    }

    #[test]
    fn ui_shows_no_bridge_on_planner_rows_when_link_is_down() {
        let snapshot = Snapshot { link_up: false, ..planner_snapshot(weighted(SparseNodes::AUTO)) };
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Planner, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        // A value sent while the link is down would be dropped, not stored.
        assert_eq!(ui.modal().expect("open").planner, None);
        let rendered = modal_screen(&snapshot, &mut ui);
        assert!(rendered.contains("planner             no bridge"), "{rendered}");
        assert!(rendered.contains("sparse nodes        no bridge"), "{rendered}");
    }

    #[test]
    fn ui_steps_planner_and_wraps_at_ends_when_h_or_l_pressed() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Planner, &mut ui, &snapshot);
        let planner = |ui: &Ui| ui.modal().expect("open").planner.map(|p| p.planner);
        assert_eq!(planner(&ui), Some(Planner::Even));

        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
        assert_eq!(planner(&ui), Some(Planner::Weighted), "wraps from the start to the end");
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(planner(&ui), Some(Planner::Even), "wraps from the end to the start");
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(planner(&ui), Some(Planner::Weighted));
        assert_eq!(
            ui.modal().expect("open").planner.map(|p| p.sparse_nodes),
            Some(SparseNodes::AUTO),
            "the planner row leaves the sparse node count alone"
        );
    }

    #[test]
    fn ui_steps_sparse_nodes_and_stops_at_ends_when_h_or_l_pressed() {
        let snapshot = planner_snapshot(weighted(SparseNodes::AUTO));
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SparseNodes, &mut ui, &snapshot);
        let sparse = |ui: &Ui| ui.modal().expect("open").planner.map(|p| p.sparse_nodes);
        let fixed = |n| SparseNodes::fixed(n).expect("in range");

        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
        assert_eq!(sparse(&ui), Some(SparseNodes::AUTO), "stops at auto rather than wrapping");
        for expected in [fixed(1), fixed(2), fixed(3), fixed(4), fixed(4)] {
            ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
            assert_eq!(sparse(&ui), Some(expected), "stops at 4 rather than wrapping");
        }
        let rendered = modal_screen(&snapshot, &mut ui);
        assert!(rendered.contains("sparse nodes      ◂ 4 ▸"), "{rendered}");
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
        assert_eq!(sparse(&ui), Some(fixed(3)));
    }

    #[test]
    fn ui_shows_even_deal_and_steps_nothing_on_sparse_nodes_when_planner_is_even() {
        let planner = PlanSettings {
            sparse_nodes: SparseNodes::fixed(2).expect("two"),
            ..PlanSettings::DEFAULT
        };
        let snapshot = planner_snapshot(planner);
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SparseNodes, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(
            ui.modal().expect("open").planner,
            Some(planner),
            "the even deal reads no count"
        );

        let rendered = modal_screen(&snapshot, &mut ui);
        assert!(rendered.contains("planner           ◂ even ▸"), "{rendered}");
        assert!(rendered.contains("sparse nodes        even deal"), "{rendered}");

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);
        assert!(rx.try_recv().is_err(), "nothing moved, so nothing goes out");
    }

    #[test]
    fn ui_sends_planner_command_when_enter_pressed_with_planner_changed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        select(Field::Planner, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetPlanner(weighted(SparseNodes::AUTO)));
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(
            notice.starts_with(
                "settings applied; planner weighted, sparse nodes auto sent to the bridge;"
            ),
            "{notice}"
        );
        let file = std::fs::read_to_string(&target).expect("the other rows were saved");
        assert!(!file.contains("planner") && !file.contains("sparse"), "{file}");
    }

    #[test]
    fn ui_sends_planner_command_when_enter_pressed_with_only_sparse_nodes_changed() {
        let snapshot = planner_snapshot(weighted(SparseNodes::AUTO));
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SparseNodes, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        let two = weighted(SparseNodes::fixed(2).expect("two"));
        assert_eq!(rx.try_recv().unwrap(), Command::SetPlanner(two));
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(
            notice.contains("; planner weighted, sparse nodes 2 sent to the bridge"),
            "{notice}"
        );
    }

    #[test]
    fn ui_sends_no_planner_when_enter_pressed_with_planner_rows_moved_back() {
        let snapshot = planner_snapshot(weighted(SparseNodes::AUTO));
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        // Out and back on both rows: what the bridge already holds.
        select(Field::Planner, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
        ui.on_modal_key(key(KeyCode::Down), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert!(rx.try_recv().is_err(), "no SetPlanner");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(!notice.contains("planner"), "{notice}");
    }

    #[test]
    fn ui_names_pool_then_planner_in_notice_when_enter_pressed_with_both_moved() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(key(KeyCode::Char('c')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Down), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetPool { pool: ChannelPool::Eu });
        assert_eq!(rx.try_recv().unwrap(), Command::SetPlanner(weighted(SparseNodes::AUTO)));
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(
            notice.starts_with(
                "pool EU sent to the bridge; planner weighted, sparse nodes auto sent to the bridge;"
            ),
            "{notice}"
        );
    }

    #[test]
    fn ui_closes_modal_without_sending_a_command_when_esc_or_q_pressed() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        for closer in [KeyCode::Esc, KeyCode::Char('q')] {
            let mut ui = steering(&tx, Settings::default());
            ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
            assert!(ui.modal().is_some(), "the modal is open");

            ui.on_modal_key(KeyEvent::new(closer, KeyModifiers::NONE), &snapshot);

            assert!(ui.modal().is_none(), "{closer:?} closes it");
            assert!(rx.try_recv().is_err(), "{closer:?} cancels rather than applies");
        }
    }

    #[test]
    fn ui_sends_pool_command_when_enter_pressed_with_pool_changed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let mut snapshot = busy();
        snapshot.pool = Some(ChannelPool::All);
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetPool { pool: ChannelPool::Eu });
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.starts_with("pool EU sent to the bridge;"), "{notice}");
        let file = std::fs::read_to_string(&target).expect("the other rows were saved");
        assert!(!file.contains("pool"), "the bridge keeps it, not the file: {file}");
    }

    #[test]
    fn ui_sends_no_pool_when_enter_pressed_with_pool_row_unmoved() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        // Out and back: the pool the bridge already holds.
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        assert!(rx.try_recv().is_err(), "no SetPool");
    }

    #[test]
    fn ui_saves_all_rows_and_names_file_in_notice_when_enter_pressed_with_nothing_moved() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let mut snapshot = busy();
        // The bridge's to keep, so nothing about it reaches the file.
        snapshot.scan = Some(wartui_proto::fleet::ScanMode::WifiBluetooth);
        snapshot.ble_slot = Some(snapshot.nodes[0].state.slot);
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        assert!(rx.try_recv().is_err(), "nothing moved, so nothing goes out");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains(&target.display().to_string()), "{notice}");
        let text = std::fs::read_to_string(&target).expect("saved");
        assert!(!text.contains("bluetooth"), "{text}");
    }

    #[test]
    fn ui_keeps_gps_rate_as_file_had_it_when_enter_pressed_with_rate_unmoved() {
        // The file's value, the rate in force, and what the file holds after the save. An absent
        // key stays absent, and a hand-written default stays written.
        for (file, in_force) in [(Some(2), 2), (None, 5), (Some(5), 5)] {
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("wartui.toml");
            let saved = config::Config {
                gps: Gps { bridge_rate_hz: file, wait_for_fix: Some(false) },
                ..config::Config::default()
            };
            let mut snapshot = busy();
            snapshot.gps_rate_hz = in_force;
            let (tx, mut rx) = mpsc::channel(4);
            let mut ui = steering(&tx, saving(&target, saved));
            ui.on_key(key(KeyCode::Char('c')), &snapshot);
            assert_eq!(ui.modal().expect("open").gps_rate, in_force, "the rate in force");

            ui.on_modal_key(key(KeyCode::Enter), &snapshot);

            assert!(rx.try_recv().is_err(), "nothing moved, so nothing goes out");
            let saved = config::load(Some(&target)).expect("a valid file");
            assert_eq!(saved.gps.bridge_rate_hz, file);
            assert_eq!(saved.gps.wait_for_fix, Some(false), "the row seeds from the file");
            let notice = ui.notice(snapshot.now_ms).expect("a notice");
            assert!(!notice.contains("gps"), "{notice}");
        }
    }

    #[test]
    fn ui_steps_gps_rate_by_one_and_stops_at_ends_when_h_or_l_pressed() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::GpsRate, &mut ui, &snapshot);
        let rate = |ui: &Ui| ui.modal().expect("open").gps_rate;
        assert_eq!(rate(&ui), ubx::DEFAULT_RATE_HZ);

        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(rate(&ui), 5, "stops at 5 rather than wrapping");
        for expected in [4, 3, 2, 1, 1] {
            ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
            assert_eq!(rate(&ui), expected);
        }
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(rate(&ui), 2);
    }

    #[test]
    fn ui_sends_gps_rate_and_saves_it_when_enter_pressed_with_rate_moved() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        select(Field::GpsRate, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv(), Ok(Command::SetGpsRate(3)));
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("; gps 3 Hz;"), "{notice}");
        let saved = config::load(Some(&target)).expect("a valid file");
        assert_eq!(saved.gps.bridge_rate_hz, Some(3));
    }

    #[test]
    fn ui_sends_nothing_and_saves_nothing_when_enter_pressed_with_queue_one_slot_short_of_gps_rate()
    {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(2);
        tx.try_send(Command::StopScan).unwrap();
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(key(KeyCode::Char('c')), &snapshot);
        // The pool and the rate moved: two commands, and room for one.
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        while ui.modal().expect("open").selected != Field::GpsRate {
            ui.on_modal_key(key(KeyCode::Down), &snapshot);
        }
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::StopScan);
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        assert!(!target.exists(), "nothing was written");
        assert_eq!(ui.notice(snapshot.now_ms), Some(ENGINE_BUSY));
        assert_eq!(ui.modal().expect("still open").gps_rate, 4, "the edit survives");
    }

    #[test]
    fn draw_shows_gps_section_with_wait_and_rate_rows_when_modal_open() {
        let mut snapshot = busy();
        snapshot.gps_rate_hz = 2;
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(key(KeyCode::Char('c')), &snapshot);

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();

        let lines: Vec<&str> = rendered.lines().collect();
        let at = |text: &str| lines.iter().position(|line| line.contains(text));
        let header = at("│gps ").unwrap_or_else(|| panic!("no gps section: {rendered}"));
        assert_eq!(at("wait for gps      ◂ on ▸"), Some(header + 1), "{rendered}");
        assert_eq!(at("update rate       ◂ 2 Hz ▸"), Some(header + 2), "{rendered}");
        assert!(at("excluded ssids").is_some_and(|row| row + 2 == header), "{rendered}");
        assert!(at("api keys").is_some_and(|row| row == header + 4), "{rendered}");
    }

    #[test]
    fn ui_keeps_hand_written_wait_for_fix_when_modal_saves_without_moving_row() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        std::fs::write(&target, "[gps]\nwait-for-fix = true\n").unwrap();
        let saved = config::load(Some(&target)).expect("a valid file");
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving(&target, saved));
        ui.on_key(key(KeyCode::Char('c')), &snapshot);
        // An unrelated row moves.
        while ui.modal().expect("open").selected != Field::RememberBridge {
            ui.on_modal_key(key(KeyCode::Down), &snapshot);
        }
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        let text = std::fs::read_to_string(&target).expect("saved");
        assert!(text.contains("wait-for-fix = true"), "{text}");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(!notice.contains("gps wait"), "the row did not move: {notice}");
    }

    #[test]
    fn ui_says_only_why_not_saved_when_wait_for_gps_moves_with_nowhere_to_save() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(key(KeyCode::Char('c')), &snapshot);
        while ui.modal().expect("open").selected != Field::WaitForGps {
            ui.on_modal_key(key(KeyCode::Down), &snapshot);
        }
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("nowhere to save"), "{notice}");
        assert!(!notice.contains("gps wait from the next launch"), "{notice}");
    }

    #[test]
    fn ui_toggles_and_saves_wait_for_gps_when_row_stepped() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(key(KeyCode::Char('c')), &snapshot);
        while ui.modal().expect("open").selected != Field::WaitForGps {
            ui.on_modal_key(key(KeyCode::Down), &snapshot);
        }
        assert!(ui.modal().expect("open").wait_for_gps, "absent means wait");
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("wait for gps      ◂ on ▸"), "{rendered}");

        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert!(rx.try_recv().is_err(), "nothing goes to the engine");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("gps wait from the next launch"), "{notice}");
        let saved = config::load(Some(&target)).expect("a valid file");
        assert_eq!(saved.gps.wait_for_fix, Some(false));

        // And back on: the key drops out of the file.
        ui.on_key(key(KeyCode::Char('c')), &snapshot);
        while ui.modal().expect("open").selected != Field::WaitForGps {
            ui.on_modal_key(key(KeyCode::Down), &snapshot);
        }
        assert!(!ui.modal().expect("open").wait_for_gps);
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
        ui.on_modal_key(key(KeyCode::Enter), &snapshot);
        let text = std::fs::read_to_string(&target).expect("saved");
        assert!(!text.contains("wait-for-fix"), "{text}");
    }

    #[test]
    fn ui_sends_nothing_and_saves_nothing_when_enter_pressed_with_queue_one_slot_short() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = fan_snapshot(40);
        let (tx, mut rx) = mpsc::channel(4);
        tx.try_send(Command::StopScan).unwrap();
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        // The pool, planner, fan and bluetooth rows moved, so the modal sends four commands.
        for row in [Field::Pool, Field::Planner, Field::Fan, Field::Bluetooth] {
            while ui.modal().expect("open").selected != row {
                ui.on_modal_key(key(KeyCode::Char('j')), &snapshot);
            }
            ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);
        }

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        // Room for three of the modal's four commands, so none goes out.
        assert_eq!(rx.try_recv().unwrap(), Command::StopScan);
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        assert!(!target.exists(), "nothing was written");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("not accepting commands"), "{notice}");
    }

    #[test]
    fn ui_keeps_modal_open_with_edits_when_enter_pressed_with_engine_busy() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(1);
        tx.try_send(Command::StopScan).unwrap();
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        // Open with the edit, so the operator can press Enter again once the engine
        // takes commands.
        let modal = ui.modal().expect("still open");
        assert_eq!(modal.pool, Some(ChannelPool::Eu), "the edit survives");
        assert!(!target.exists(), "nothing was written");
        assert_eq!(ui.notice(snapshot.now_ms), Some(ENGINE_BUSY));
    }

    #[test]
    fn ui_sends_nothing_and_saves_nothing_when_enter_pressed_with_no_queue_slot_free() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(1);
        tx.try_send(Command::StopScan).unwrap();
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::StopScan);
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        assert!(!target.exists(), "nothing was written");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("not accepting commands"), "{notice}");
    }

    #[test]
    fn ui_overwrites_hand_edit_made_mid_run_when_enter_pressed() {
        // Enter saves what the modal shows, not what the file holds. A hand edit made
        // while the modal is open is overwritten like anything else.
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        std::fs::write(&target, "[bridge]\nremember = false\n").unwrap();
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);

        // Hand-edited while the modal is open: a different list and remember switch.
        let edit = "excluded-ssids = [\"Hand\"]\n[bridge]\nremember = false\n";
        std::fs::write(&target, edit).unwrap();
        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        let saved = config::load(Some(&target)).expect("a valid file");
        assert_eq!(saved.excluded_ssids, snapshot.excluded_ssids, "the modal's list wins");
        assert_eq!(saved.bridge.remember, Some(true), "the modal's switch wins");
    }

    #[test]
    fn ui_leaves_file_byte_identical_when_enter_pressed_again_with_the_same_values() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);
        let after_first = std::fs::read_to_string(&target).expect("written by the first save");

        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        let after_second = std::fs::read_to_string(&target).expect("still there");
        assert_eq!(after_first, after_second, "the second save touched nothing");
    }

    #[test]
    fn ui_omits_pool_from_notice_when_enter_pressed_with_pool_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        // Only the remember row moves. The pool row is left alone.
        while ui.modal().expect("open").selected != Field::RememberBridge {
            ui.on_modal_key(key(KeyCode::Down), &snapshot);
        }
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.starts_with("settings applied;"), "{notice}");
        assert!(!notice.contains("pool"), "{notice}");
    }

    #[test]
    fn ui_reports_nowhere_to_save_when_no_config_path_is_set() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("use --config"), "{notice}");
        assert!(notice.contains("pool EU"), "the moved pool row is applied anyway: {notice}");
    }

    #[test]
    fn ui_applies_pool_when_save_fails_with_pool_moved() {
        // A regular file where the config's directory should be, so the save
        // cannot create it.
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("not-a-dir");
        std::fs::write(&blocker, "").unwrap();
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&blocker.join("wartui.toml")));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("could not save"), "{notice}");
        // The bridge is sent the pool whether or not the file saves.
        assert_eq!(rx.try_recv().unwrap(), Command::SetPool { pool: ChannelPool::Eu });
    }

    /// A view saving to `dir/wartui.toml`, holding the bridge in `memory`.
    fn ui_with_bridge_memory(
        tx: &mpsc::Sender<Command>,
        dir: &std::path::Path,
        memory: &BridgeMemory,
    ) -> Ui {
        let store = file_store(&dir.join("wartui.toml"));
        steering(tx, Settings::new(store, config::Config::default(), memory.clone()))
    }

    /// Open the modal and walk down to `field`. `↓` rather than `j`, which the key row
    /// would type.
    fn select(field: Field, ui: &mut Ui, snapshot: &Snapshot) {
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), snapshot);
        while ui.modal().expect("open").selected != field {
            ui.on_modal_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), snapshot);
        }
    }

    /// Open the modal and walk down to the `remember bridge` row.
    fn select_remember_bridge(ui: &mut Ui, snapshot: &Snapshot) {
        select(Field::RememberBridge, ui, snapshot);
    }

    #[test]
    fn ui_toggles_remember_bridge_row_when_h_or_l_pressed() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select_remember_bridge(&mut ui, &snapshot);
        let modal = ui.modal().expect("still open");
        assert_eq!(modal.selected, Field::RememberBridge, "the row under the fan");
        assert!(modal.remember_bridge, "seeded from the handle, on by default");

        for (key, expected) in [('h', false), ('h', true), ('l', false), ('l', true)] {
            ui.on_modal_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE), &snapshot);
            assert_eq!(ui.modal().expect("still open").remember_bridge, expected, "{key} flips it");
        }
    }

    /// The bridge saved in `dir/wartui.toml`, which must load.
    fn saved_bridge(dir: &std::path::Path) -> config::Bridge {
        config::load(Some(&dir.join("wartui.toml"))).expect("a valid file").bridge
    }

    const OTHER_BRIDGE: wartui_proto::mac::Mac = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];

    #[test]
    fn ui_forgets_bridge_and_saves_off_when_remember_bridge_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let memory = BridgeMemory::holding(Some(OTHER_BRIDGE));
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = ui_with_bridge_memory(&tx, dir.path(), &memory);
        select_remember_bridge(&mut ui, &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        assert!(!memory.is_enabled(), "the transport's clone sees it too");
        assert_eq!(memory.recall(), None);
        let saved = saved_bridge(dir.path());
        assert_eq!(saved.remember, Some(false));
        assert_eq!(saved.mac, None, "off saves no bridge");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("bridge forgotten"), "{notice}");
    }

    #[test]
    fn ui_saves_connected_bridge_when_remember_bridge_turned_on() {
        let dir = tempfile::tempdir().unwrap();
        let memory = BridgeMemory::none();
        memory.set_enabled(false);
        let snapshot = busy();
        let bridge = snapshot.bridge.as_ref().expect("a bridge").mac;
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = ui_with_bridge_memory(&tx, dir.path(), &memory);
        select_remember_bridge(&mut ui, &snapshot);
        assert!(!ui.modal().expect("still open").remember_bridge, "seeded off");
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        assert!(memory.is_enabled());
        assert_eq!(memory.recall(), Some(bridge), "the bridge connected now");
        let saved = saved_bridge(dir.path());
        assert_eq!(saved.remember, Some(true));
        assert_eq!(saved.mac, Some(bridge));
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("bridge remembered"), "{notice}");
    }

    #[test]
    fn ui_keeps_remembered_bridge_when_remember_bridge_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        // A board other than the one connected. An unchanged row must not replace it.
        let memory = BridgeMemory::holding(Some(OTHER_BRIDGE));
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = ui_with_bridge_memory(&tx, dir.path(), &memory);
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        assert!(memory.is_enabled());
        assert_eq!(memory.recall(), Some(OTHER_BRIDGE));
        assert_eq!(saved_bridge(dir.path()).mac, Some(OTHER_BRIDGE));
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(!notice.contains("bridge forgotten"), "{notice}");
        assert!(!notice.contains("bridge remembered"), "{notice}");
    }

    #[test]
    fn draw_renders_settings_modal_over_the_live_view_when_open() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();

        assert!(rendered.contains("settings"), "{rendered}");
        assert!(rendered.contains("pool"), "{rendered}");
        assert!(!rendered.contains("remember bt node"), "the bridge keeps that: {rendered}");
        assert!(!rendered.contains("tx power"), "{rendered}");
        assert!(rendered.contains("remember bridge"), "{rendered}");
        // The view behind it is still live, not blanked out.
        assert!(rendered.contains(" N7 "), "{rendered}");
    }

    /// Open the modal and walk down to the `wdgwars` row.
    fn select_wdgwars(ui: &mut Ui, snapshot: &Snapshot) {
        select(Field::WdgwarsKey, ui, snapshot);
    }

    fn press(ui: &mut Ui, code: KeyCode, modifiers: KeyModifiers, snapshot: &Snapshot) {
        ui.on_modal_key(KeyEvent::new(code, modifiers), snapshot);
    }

    /// The rows that take typed text.
    const TEXT_ROWS: [Field; 3] = [Field::WdgwarsKey, Field::WigleName, Field::WigleToken];

    /// What the modal holds for the text row `field`.
    fn text_of(modal: &ConfigModal, field: Field) -> &str {
        match field {
            Field::WdgwarsKey => &modal.wdgwars_key,
            Field::WigleName => &modal.wigle_name,
            Field::WigleToken => &modal.wigle_token,
            other => panic!("{other:?} is not a text row"),
        }
    }

    #[test]
    fn ui_types_letters_into_row_when_text_row_selected() {
        let snapshot = busy();
        for field in TEXT_ROWS {
            let (tx, mut rx) = mpsc::channel(4);
            let mut ui = steering(&tx, Settings::default());
            select(field, &mut ui, &snapshot);

            for c in "hjklq".chars() {
                press(&mut ui, KeyCode::Char(c), KeyModifiers::NONE, &snapshot);
            }

            let modal = ui.modal().expect("q types rather than closes");
            assert_eq!(modal.selected, field, "j and k type rather than move");
            assert_eq!(text_of(modal, field), "hjklq", "{field:?}");
            for other in TEXT_ROWS.into_iter().filter(|&other| other != field) {
                assert_eq!(text_of(modal, other), "", "{field:?} typed into {other:?}");
            }
            assert!(rx.try_recv().is_err(), "nothing was sent");
        }
    }

    #[test]
    fn ui_edits_row_when_backspace_or_ctrl_u_pressed_on_text_row() {
        let snapshot = busy();
        for field in TEXT_ROWS {
            let (tx, _rx) = mpsc::channel(4);
            let mut ui = steering(&tx, Settings::default());
            select(field, &mut ui, &snapshot);
            for c in "abc".chars() {
                press(&mut ui, KeyCode::Char(c), KeyModifiers::NONE, &snapshot);
            }

            press(&mut ui, KeyCode::Backspace, KeyModifiers::NONE, &snapshot);
            assert_eq!(text_of(ui.modal().expect("open"), field), "ab", "{field:?}");

            press(&mut ui, KeyCode::Char('x'), KeyModifiers::CONTROL, &snapshot);
            assert_eq!(text_of(ui.modal().expect("open"), field), "ab", "ctrl-x types nothing");

            press(&mut ui, KeyCode::Char('u'), KeyModifiers::CONTROL, &snapshot);
            assert_eq!(text_of(ui.modal().expect("open"), field), "", "{field:?}");
        }
    }

    #[test]
    fn ui_reaches_wigle_and_sd_rows_and_stops_when_down_pressed_from_wdgwars_row() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select_wdgwars(&mut ui, &snapshot);
        assert_eq!(FIELDS.last(), Some(&Field::SdCard), "the last row");

        let walk = [
            Field::WigleName,
            Field::WigleToken,
            Field::SdLog,
            Field::SdSpeed,
            Field::SdCard,
            Field::SdCard,
        ];
        for expected in walk {
            press(&mut ui, KeyCode::Down, KeyModifiers::NONE, &snapshot);
            assert_eq!(ui.modal().expect("open").selected, expected);
        }
        press(&mut ui, KeyCode::Up, KeyModifiers::NONE, &snapshot);
        assert_eq!(ui.modal().expect("open").selected, Field::SdSpeed);
    }

    #[test]
    fn ui_leaves_key_row_when_up_pressed() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select_wdgwars(&mut ui, &snapshot);

        press(&mut ui, KeyCode::Up, KeyModifiers::NONE, &snapshot);

        assert_eq!(ui.modal().expect("open").selected, Field::GpsRate);
    }

    #[test]
    fn ui_appends_paste_without_whitespace_when_text_row_selected() {
        let snapshot = busy();
        for field in TEXT_ROWS {
            let (tx, _rx) = mpsc::channel(4);
            let mut ui = steering(&tx, Settings::default());
            select(field, &mut ui, &snapshot);
            press(&mut ui, KeyCode::Char('x'), KeyModifiers::NONE, &snapshot);

            ui.on_modal_paste(" abc\tdef\u{7}\r\n");

            let modal = ui.modal().expect("a pasted newline does not save");
            assert_eq!(text_of(modal, field), "xabcdef", "{field:?}");
        }
    }

    #[test]
    fn ui_ignores_paste_when_another_row_is_selected_or_modal_closed() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());

        ui.on_modal_paste("abc");
        assert!(ui.modal().is_none(), "a paste opens nothing");

        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_paste("abc");

        let modal = ui.modal().expect("open");
        assert_eq!(modal.selected, Field::Pool);
        for field in TEXT_ROWS {
            assert_eq!(text_of(modal, field), "", "{field:?}");
        }
    }

    #[test]
    fn ui_saves_key_that_reloads_when_enter_pressed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        select_wdgwars(&mut ui, &snapshot);
        ui.on_modal_paste("abc123def456");

        press(&mut ui, KeyCode::Enter, KeyModifiers::NONE, &snapshot);

        assert!(ui.modal().is_none(), "Enter saves and closes on the key row too");
        let saved = config::load(Some(&target)).expect("a valid file");
        assert_eq!(saved.api_keys.wdgwars, "abc123def456");
        assert_eq!(ui.saved().api_keys.wdgwars, "abc123def456", "the view knows it too");
    }

    #[test]
    fn ui_saves_wigle_name_and_token_that_reload_when_enter_pressed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        select(Field::WigleName, &mut ui, &snapshot);
        for c in "AIDname ".chars() {
            press(&mut ui, KeyCode::Char(c), KeyModifiers::NONE, &snapshot);
        }
        press(&mut ui, KeyCode::Down, KeyModifiers::NONE, &snapshot);
        ui.on_modal_paste("exampletoken789");

        press(&mut ui, KeyCode::Enter, KeyModifiers::NONE, &snapshot);

        assert!(ui.modal().is_none(), "Enter saves and closes on the token row too");
        let saved = config::load(Some(&target)).expect("a valid file");
        assert_eq!(saved.api_keys.wigle_name, "AIDname", "trimmed");
        assert_eq!(saved.api_keys.wigle_token, "exampletoken789");
        assert_eq!(saved.api_keys.wdgwars, "");
        assert_eq!(ui.saved().api_keys.wigle_token, "exampletoken789", "the view knows it too");

        // And the next opening shows what the file holds.
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        let modal = ui.modal().expect("open");
        assert_eq!(modal.wigle_name, "AIDname");
        assert_eq!(modal.wigle_token, "exampletoken789");
    }

    #[test]
    fn ui_keeps_hand_written_keys_when_enter_pressed_without_touching_them() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let text = "[api-keys]\nwdgwars = \"by-hand-key\"\nwigle-name = \"hand-name\"\n\
                    wigle-token = \"hand-token\"\n";
        std::fs::write(&target, text).unwrap();
        let saved = config::load(Some(&target)).unwrap();
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving(&target, saved));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);
        assert_eq!(ui.modal().expect("open").wdgwars_key, "by-hand-key", "seeded");

        press(&mut ui, KeyCode::Enter, KeyModifiers::NONE, &snapshot);

        let file = config::load(Some(&target)).expect("a valid file");
        assert_eq!(file.api_keys.wdgwars, "by-hand-key");
        assert_eq!(file.api_keys.wigle_name, "hand-name");
        assert_eq!(file.api_keys.wigle_token, "hand-token");
    }

    #[test]
    fn mask_key_says_not_set_when_key_is_empty() {
        assert_eq!(mask_key(""), "(not set, type or paste)");
    }

    #[test]
    fn mask_key_shows_tail_and_grows_head_when_key_lengthens() {
        for (key, shown) in [
            ("a", "a"),
            ("abc", "abc"),
            ("abcde", "••cde"),
            ("abcdefghi", "••••••ghi"),
            ("abcdefghij", "a••••••hij"),
            ("abcdefghijk", "ab••••••ijk"),
            ("abcdefghijkl", "abc••••••jkl"),
            ("abcdefghijklmnopqrst", "abc••••••rst"),
        ] {
            assert_eq!(mask_key(key), shown, "{} characters", key.len());
        }
    }

    #[test]
    fn draw_shows_masked_key_and_never_the_whole_key_when_modal_open() {
        let snapshot = busy();
        let saved = config::Config {
            api_keys: ApiKeys { wdgwars: "abcSECRETxyz".to_owned(), ..ApiKeys::default() },
            ..config::Config::default()
        };
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::new(None, saved, BridgeMemory::default()));
        ui.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), &snapshot);

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();

        assert!(rendered.contains("api keys"), "{rendered}");
        assert!(rendered.contains("wdgwars"), "{rendered}");
        assert!(rendered.contains("abc••••••xyz"), "{rendered}");
        assert!(!rendered.contains("SECRET"), "{rendered}");
        assert!(rendered.contains("enter save"), "the modal is tall enough: {rendered}");
    }

    /// The modal drawn at 120×30, opened with `key` saved and the cursor on `field`.
    fn modal_rendered(key: &str, field: Field) -> String {
        let keys = ApiKeys { wdgwars: key.to_owned(), ..ApiKeys::default() };
        modal_terminal(keys, field).backend().to_string()
    }

    /// The terminal at 120×30 with the modal open, `keys` saved and the cursor on `field`.
    fn modal_terminal(keys: ApiKeys, field: Field) -> Terminal<TestBackend> {
        let snapshot = busy();
        let saved = config::Config { api_keys: keys, ..config::Config::default() };
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::new(None, saved, BridgeMemory::default()));
        select(field, &mut ui, &snapshot);
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        terminal
    }

    /// `keys` holding only WiGLE's name and token.
    fn wigle_keys(name: &str, token: &str) -> ApiKeys {
        ApiKeys { wigle_name: name.to_owned(), wigle_token: token.to_owned(), ..ApiKeys::default() }
    }

    #[test]
    fn draw_shows_wigle_name_in_full_and_token_masked_when_modal_open() {
        let keys = wigle_keys("AIDexamplename", "tokSECRETend");
        let rendered = modal_terminal(keys, Field::Pool).backend().to_string();

        assert!(rendered.contains("wigle name          AIDexamplename"), "{rendered}");
        assert!(rendered.contains("wigle token         tok••••••end"), "{rendered}");
        assert!(!rendered.contains("SECRET"), "{rendered}");
    }

    #[test]
    fn draw_says_not_set_on_wigle_rows_when_both_are_empty() {
        let rendered = modal_rendered("", Field::Pool);
        assert!(rendered.contains("wigle name          (not set, type or paste)"), "{rendered}");
        assert!(rendered.contains("wigle token         (not set, type or paste)"), "{rendered}");
    }

    #[test]
    fn draw_truncates_wigle_name_and_keeps_border_when_name_is_wider_than_its_column() {
        // Shaped like a WiGLE API name: `AID` and 32 hex digits, made up.
        let name = format!("AID{}", "0123456789abcdef".repeat(2));
        let terminal = modal_terminal(wigle_keys(&name, ""), Field::WigleName);
        let rendered = terminal.backend().to_string();

        assert!(!rendered.contains(&name), "{rendered}");
        // 46 columns inside the border, less the 20 of the label column.
        assert!(rendered.contains(&format!("{}…", &name[..25])), "{rendered}");
        let buffer = terminal.backend().buffer();
        let row = (0..buffer.area.height)
            .find(|&y| {
                let line: String =
                    (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect();
                line.contains("wigle name")
            })
            .expect("the name row");
        // The modal is 48 wide, centered in 120: columns 36 to 83.
        assert_eq!(buffer[(36, row)].symbol(), "│", "{rendered}");
        assert_eq!(buffer[(83, row)].symbol(), "│", "{rendered}");
    }

    #[test]
    fn draw_shows_enter_save_when_wigle_token_row_selected() {
        let rendered = modal_terminal(wigle_keys("", ""), Field::WigleToken).backend().to_string();
        assert!(rendered.contains("wigle token"), "{rendered}");
        assert!(
            rendered.contains("enter save · esc cancel"),
            "the modal is tall enough: {rendered}"
        );
    }

    #[test]
    fn draw_shows_ctrl_u_tip_when_wigle_row_selected_with_text_entered() {
        for field in [Field::WigleName, Field::WigleToken] {
            let rendered =
                modal_terminal(wigle_keys("AIDname", "tok"), field).backend().to_string();
            assert!(rendered.contains("ctrl-u clear · enter save · esc cancel"), "{rendered}");
        }
    }

    #[test]
    fn draw_omits_ctrl_u_tip_when_wigle_row_selected_with_text_empty() {
        for field in [Field::WigleName, Field::WigleToken] {
            let rendered = modal_terminal(wigle_keys("", ""), field).backend().to_string();
            assert!(!rendered.contains("ctrl-u"), "{field:?}: {rendered}");
        }
    }

    #[test]
    fn draw_shows_ctrl_u_tip_when_key_row_selected_with_key_entered() {
        let rendered = modal_rendered("abc123def456", Field::WdgwarsKey);
        assert!(rendered.contains("ctrl-u clear · enter save · esc cancel"), "{rendered}");
    }

    #[test]
    fn draw_omits_ctrl_u_tip_when_key_row_selected_with_key_empty() {
        let rendered = modal_rendered("", Field::WdgwarsKey);
        assert!(rendered.contains("(not set, type or paste)"), "fits unclipped: {rendered}");
        assert!(!rendered.contains("ctrl-u"), "{rendered}");
        assert!(rendered.contains("enter save · esc cancel"), "{rendered}");
    }

    #[test]
    fn draw_omits_ctrl_u_tip_when_another_row_selected_with_key_entered() {
        let rendered = modal_rendered("abc123def456", Field::RememberBridge);
        assert!(!rendered.contains("ctrl-u"), "{rendered}");
        assert!(rendered.contains("enter save · esc cancel"), "{rendered}");
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// Type `text` and press `Enter` in the page's input, starting it with `a`.
    fn add_ssid(ui: &mut Ui, text: &str, snapshot: &Snapshot) {
        press(ui, KeyCode::Char('a'), KeyModifiers::NONE, snapshot);
        for c in text.chars() {
            press(ui, KeyCode::Char(c), KeyModifiers::NONE, snapshot);
        }
        press(ui, KeyCode::Enter, KeyModifiers::NONE, snapshot);
    }

    /// The modal opened on `snapshot` with its excluded-SSIDs page open.
    fn open_excluded_page(
        tx: &mpsc::Sender<Command>,
        snapshot: &Snapshot,
        settings: Settings,
    ) -> Ui {
        let mut ui = steering(tx, settings);
        select(Field::ExcludedSsids, &mut ui, snapshot);
        press(&mut ui, KeyCode::Enter, KeyModifiers::NONE, snapshot);
        ui
    }

    fn excluded_snapshot(ssids: &[&str]) -> Snapshot {
        let mut snapshot = busy();
        snapshot.excluded_ssids = ssids.iter().map(|&ssid| ssid.to_owned()).collect();
        snapshot
    }

    #[test]
    fn ui_opens_excluded_page_when_enter_right_or_l_pressed_on_its_row() {
        let snapshot = excluded_snapshot(&["HomeNet"]);
        for opener in [KeyCode::Enter, KeyCode::Right, KeyCode::Char('l')] {
            let (tx, mut rx) = mpsc::channel(4);
            let mut ui = steering(&tx, Settings::default());
            select(Field::ExcludedSsids, &mut ui, &snapshot);

            ui.on_modal_key(key(opener), &snapshot);

            let modal = ui.modal().expect("still open");
            assert!(matches!(modal.page, Page::Excluded { .. }), "{opener:?} opens the page");
            assert_eq!(modal.excluded, ["HomeNet"], "seeded from the snapshot");
            assert!(rx.try_recv().is_err(), "{opener:?} sends nothing");
        }
    }

    #[test]
    fn ui_adds_ssid_with_spaces_when_typed_and_enter_pressed_on_excluded_page() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = open_excluded_page(&tx, &snapshot, Settings::default());

        add_ssid(&mut ui, "Pixel 9", &snapshot);

        let modal = ui.modal().expect("still open");
        assert_eq!(modal.excluded, ["Pixel 9"]);
        assert!(matches!(modal.page, Page::Excluded { input: None, error: None, .. }));
    }

    #[test]
    fn ui_refuses_ssid_with_error_when_duplicate_empty_or_over_32_bytes() {
        let snapshot = excluded_snapshot(&["HomeNet"]);
        for (typed, why) in [
            ("HomeNet", "already listed"),
            ("", "type an ssid first"),
            (&"x".repeat(33), "over 32 bytes, the most an ssid holds"),
        ] {
            let (tx, _rx) = mpsc::channel(4);
            let mut ui = open_excluded_page(&tx, &snapshot, Settings::default());

            add_ssid(&mut ui, typed, &snapshot);

            let modal = ui.modal().expect("still open");
            assert_eq!(modal.excluded, ["HomeNet"], "{typed:?} is not added");
            assert!(
                matches!(&modal.page, Page::Excluded { input: Some(_), error: Some(e), .. } if *e == why),
                "{typed:?}: {:?}",
                modal.page
            );
        }
    }

    #[test]
    fn ui_cancels_only_the_input_when_esc_pressed_while_typing_on_excluded_page() {
        let snapshot = excluded_snapshot(&["HomeNet"]);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = open_excluded_page(&tx, &snapshot, Settings::default());
        add_ssid(&mut ui, "Pixel 9", &snapshot);
        press(&mut ui, KeyCode::Char('a'), KeyModifiers::NONE, &snapshot);
        press(&mut ui, KeyCode::Char('x'), KeyModifiers::NONE, &snapshot);

        press(&mut ui, KeyCode::Esc, KeyModifiers::NONE, &snapshot);

        let modal = ui.modal().expect("still open");
        assert!(matches!(modal.page, Page::Excluded { input: None, .. }), "still on the page");
        assert_eq!(modal.excluded, ["HomeNet", "Pixel 9"], "the earlier add survives");
    }

    #[test]
    fn ui_removes_selected_ssid_when_d_or_delete_pressed_on_excluded_page() {
        let snapshot = excluded_snapshot(&["HomeNet", "Pixel 9", "Work"]);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = open_excluded_page(&tx, &snapshot, Settings::default());
        press(&mut ui, KeyCode::Down, KeyModifiers::NONE, &snapshot);

        press(&mut ui, KeyCode::Char('d'), KeyModifiers::NONE, &snapshot);
        assert_eq!(ui.modal().expect("open").excluded, ["HomeNet", "Work"]);

        press(&mut ui, KeyCode::Delete, KeyModifiers::NONE, &snapshot);
        assert_eq!(ui.modal().expect("open").excluded, ["HomeNet"], "the cursor stays in range");
    }

    #[test]
    fn ui_discards_page_edits_and_returns_to_rows_when_esc_or_q_pressed_on_excluded_page() {
        let snapshot = excluded_snapshot(&["HomeNet"]);
        for closer in [KeyCode::Esc, KeyCode::Char('q')] {
            let (tx, _rx) = mpsc::channel(4);
            let mut ui = open_excluded_page(&tx, &snapshot, Settings::default());
            add_ssid(&mut ui, "Pixel 9", &snapshot);
            press(&mut ui, KeyCode::Up, KeyModifiers::NONE, &snapshot);
            press(&mut ui, KeyCode::Char('d'), KeyModifiers::NONE, &snapshot);

            press(&mut ui, closer, KeyModifiers::NONE, &snapshot);

            let modal = ui.modal().expect("the modal stays open");
            assert_eq!(modal.page, Page::Main, "{closer:?} backs out");
            assert_eq!(modal.selected, Field::ExcludedSsids);
            assert_eq!(modal.excluded, ["HomeNet"], "{closer:?} drops the page's edits");
        }
    }

    #[test]
    fn ui_appends_paste_without_control_characters_when_typing_on_excluded_page() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = open_excluded_page(&tx, &snapshot, Settings::default());
        press(&mut ui, KeyCode::Char('a'), KeyModifiers::NONE, &snapshot);

        ui.on_modal_paste("My Net\r\n");

        let modal = ui.modal().expect("open");
        assert!(
            matches!(&modal.page, Page::Excluded { input: Some(text), .. } if text == "My Net")
        );
    }

    #[test]
    fn ui_sends_and_saves_only_excluded_ssids_and_returns_to_rows_when_enter_pressed_on_excluded_page()
     {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = excluded_snapshot(&["HomeNet"]);
        let saved = config::Config {
            gps: Gps { bridge_rate_hz: Some(2), wait_for_fix: None },
            ..config::Config::default()
        };
        let settings = saving(&target, saved);
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, settings);
        ui.on_key(key(KeyCode::Char('c')), &snapshot);
        // A pool edit left pending on the rows.
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        while ui.modal().expect("open").selected != Field::ExcludedSsids {
            ui.on_modal_key(key(KeyCode::Down), &snapshot);
        }
        ui.on_modal_key(key(KeyCode::Enter), &snapshot);
        add_ssid(&mut ui, "Pixel 9", &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(
            rx.try_recv().unwrap(),
            Command::SetExcludedSsids {
                ssids: [b"HomeNet".to_vec(), b"Pixel 9".to_vec()].into_iter().collect()
            }
        );
        assert!(rx.try_recv().is_err(), "the pending pool edit is not sent");
        let file = config::load(Some(&target)).expect("a valid file");
        assert_eq!(file.excluded_ssids, ["HomeNet", "Pixel 9"]);
        assert_eq!(file.gps.bridge_rate_hz, Some(2), "the rest of the file is as `saved` held it");
        let modal = ui.modal().expect("the modal stays open");
        assert_eq!(modal.page, Page::Main);
        assert_eq!(modal.selected, Field::ExcludedSsids);
        assert_eq!(modal.pool, Some(ChannelPool::Eu), "the pool edit stays pending");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.starts_with("excluded ssids: 2; saved to "), "{notice}");
    }

    #[test]
    fn ui_says_none_when_enter_pressed_on_excluded_page_with_list_emptied() {
        let snapshot = excluded_snapshot(&["HomeNet"]);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = open_excluded_page(&tx, &snapshot, Settings::default());
        press(&mut ui, KeyCode::Char('d'), KeyModifiers::NONE, &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert_eq!(notice, "excluded ssids: none; nowhere to save it — use --config");
    }

    #[test]
    fn ui_keeps_excluded_list_in_force_when_esc_pressed_after_enter_on_excluded_page() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let settings = saving_to(&target);
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = open_excluded_page(&tx, &snapshot, settings);
        add_ssid(&mut ui, "HomeNet", &snapshot);
        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        ui.on_modal_key(key(KeyCode::Esc), &snapshot);

        assert!(ui.modal().is_none(), "Esc on the rows closes");
        assert_eq!(
            rx.try_recv().unwrap(),
            Command::SetExcludedSsids { ssids: [b"HomeNet".to_vec()].into_iter().collect() }
        );
        assert!(rx.try_recv().is_err(), "Esc sends nothing to undo it");
        let file = config::load(Some(&target)).expect("a valid file");
        assert_eq!(file.excluded_ssids, ["HomeNet"]);
    }

    #[test]
    fn ui_clears_refusal_when_ctrl_u_pressed_while_typing_ssid() {
        let snapshot = excluded_snapshot(&["HomeNet"]);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = open_excluded_page(&tx, &snapshot, Settings::default());
        press(&mut ui, KeyCode::Char('a'), KeyModifiers::NONE, &snapshot);
        for c in "HomeNet".chars() {
            press(&mut ui, KeyCode::Char(c), KeyModifiers::NONE, &snapshot);
        }
        press(&mut ui, KeyCode::Enter, KeyModifiers::NONE, &snapshot);
        let Page::Excluded { error, .. } = &ui.modal().expect("open").page else {
            panic!("still on the page");
        };
        assert_eq!(*error, Some("already listed"));

        press(&mut ui, KeyCode::Char('u'), KeyModifiers::CONTROL, &snapshot);

        let Page::Excluded { input, error, .. } = &ui.modal().expect("open").page else {
            panic!("still on the page");
        };
        assert_eq!(input.as_deref(), Some(""));
        assert_eq!(*error, None, "the refusal was about the text just cleared");
    }

    #[test]
    fn ui_keeps_excluded_page_open_with_edits_when_enter_pressed_with_engine_busy() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let settings = saving_to(&target);
        let (tx, mut rx) = mpsc::channel(1);
        tx.try_send(Command::StopScan).unwrap();
        let mut ui = open_excluded_page(&tx, &snapshot, settings);
        add_ssid(&mut ui, "HomeNet", &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::StopScan);
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        assert!(!target.exists(), "nothing was written");
        let modal = ui.modal().expect("still open");
        assert!(matches!(modal.page, Page::Excluded { .. }), "still on the page");
        assert_eq!(modal.excluded, ["HomeNet"]);
        assert_eq!(ui.notice(snapshot.now_ms), Some(ENGINE_BUSY));
    }

    #[test]
    fn draw_shows_excluded_ssids_count_when_modal_open() {
        let snapshot = excluded_snapshot(&["HomeNet", "Pixel 9", "Work"]);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::ExcludedSsids, &mut ui, &snapshot);

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();

        assert!(rendered.contains("excluded ssids      3 ›"), "{rendered}");
        assert!(rendered.contains("enter open · esc cancel"), "{rendered}");
    }

    #[test]
    fn draw_shows_none_on_excluded_ssids_row_when_list_empty() {
        let rendered = modal_rendered("", Field::Pool);
        assert!(rendered.contains("excluded ssids      none ›"), "{rendered}");
        assert!(
            rendered.contains("enter save · esc cancel"),
            "the modal is tall enough: {rendered}"
        );
    }

    #[test]
    fn draw_shows_excluded_page_with_list_and_keys_when_page_open() {
        let snapshot = excluded_snapshot(&["HomeNet", "Pixel 9"]);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = open_excluded_page(&tx, &snapshot, Settings::default());

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();

        assert!(rendered.contains("settings › excluded ssids"), "{rendered}");
        assert!(rendered.contains("HomeNet"), "{rendered}");
        assert!(rendered.contains("Pixel 9"), "{rendered}");
        assert!(rendered.contains("a add · d remove · enter save · esc cancel"), "{rendered}");
    }

    #[test]
    fn excluded_page_lines_keeps_cursor_in_view_when_list_is_longer_than_page() {
        let names: Vec<String> = (0..20).map(|n| format!("net-{n:02}")).collect();
        let lines = excluded_page_lines(&names, 19, None, None, 12);

        let text: Vec<String> = lines.iter().map(ToString::to_string).collect();
        assert_eq!(text.len(), 12, "fills the page exactly");
        assert_eq!(text[8], "net-19", "the cursor's row is the last one listed");
        assert_eq!(text[0], "net-11");
    }

    /// `busy()` with the bridge reporting the fan at `pct`.
    fn fan_snapshot(pct: u8) -> Snapshot {
        let mut snapshot = busy();
        let duty = FanDuty::new(pct).expect("in range");
        if let Some(status) = &mut snapshot.bridge_status {
            status.fan = Some(wartui_proto::fan::FanStats { duty, rpm: Some(1830) });
        }
        snapshot
    }

    fn duty(pct: u8) -> FanDuty {
        FanDuty::new(pct).expect("in range")
    }

    #[test]
    fn ui_seeds_fan_row_from_bridge_status_when_modal_opened() {
        let snapshot = fan_snapshot(40);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Fan, &mut ui, &snapshot);
        assert_eq!(ui.modal().expect("open").fan, Some(duty(40)));

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("fan               ◂ 40% ▸"), "{rendered}");
    }

    #[test]
    fn ui_steps_fan_by_five_and_stops_at_ends_when_h_or_l_pressed() {
        let snapshot = fan_snapshot(95);
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Fan, &mut ui, &snapshot);
        let fan = |ui: &Ui| ui.modal().expect("open").fan;

        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);
        assert_eq!(fan(&ui), Some(FanDuty::FULL));
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);
        assert_eq!(fan(&ui), Some(FanDuty::FULL), "stops at 100 rather than wrapping");
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), &snapshot);
        assert_eq!(fan(&ui), Some(duty(95)));

        assert_eq!(step_fan(duty(3), -1), duty(0), "stops at 0");
        assert_eq!(step_fan(duty(0), -1), duty(0));
        assert_eq!(step_fan(duty(42), 1), duty(47));
    }

    #[test]
    fn ui_shows_no_fan_and_steps_nothing_when_bridge_reports_none() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Fan, &mut ui, &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);
        assert_eq!(ui.modal().expect("open").fan, None);

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("fan                 no fan"), "{rendered}");
    }

    #[test]
    fn ui_shows_no_bridge_on_both_bridge_rows_and_sends_neither_when_link_is_down() {
        let mut snapshot = fan_snapshot(40);
        snapshot.pool = Some(ChannelPool::Eu);
        snapshot.link_up = false;
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        let right = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE);
        select(Field::Pool, &mut ui, &snapshot);
        ui.on_modal_key(right, &snapshot);
        while ui.modal().expect("open").selected != Field::Fan {
            ui.on_modal_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), &snapshot);
        }
        ui.on_modal_key(right, &snapshot);
        let modal = ui.modal().expect("open");
        assert_eq!((modal.pool, modal.fan), (None, None));

        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
        let rendered = terminal.backend().to_string();
        assert!(rendered.contains("pool                no bridge"), "{rendered}");
        assert!(rendered.contains("fan                 no bridge"), "{rendered}");

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);
        let sent: Vec<Command> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            !sent.iter().any(|c| matches!(c, Command::SetPool { .. } | Command::SetFanDuty { .. })),
            "{sent:?}"
        );
    }

    #[test]
    fn ui_sends_fan_duty_and_saves_none_of_it_when_enter_pressed_with_fan_moved() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = fan_snapshot(40);
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        select(Field::Fan, &mut ui, &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetFanDuty { duty: duty(35) });
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("fan 35% sent to the bridge"), "{notice}");
        let file = std::fs::read_to_string(&target).expect("the other rows were saved");
        assert!(!file.contains("fan"), "the bridge keeps it, not the file: {file}");
    }

    #[test]
    fn ui_sends_no_fan_duty_when_enter_pressed_with_fan_row_unchanged() {
        let snapshot = fan_snapshot(40);
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Fan, &mut ui, &snapshot);
        // Out and back: the duty the bridge already runs.
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &snapshot);

        let sent: Vec<Command> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(!sent.iter().any(|cmd| matches!(cmd, Command::SetFanDuty { .. })), "{sent:?}");
    }

    #[test]
    fn ui_sends_no_fan_duty_when_esc_pressed_with_fan_moved() {
        let snapshot = fan_snapshot(40);
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Fan, &mut ui, &snapshot);
        ui.on_modal_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE), &snapshot);

        ui.on_modal_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &snapshot);

        assert!(rx.try_recv().is_err(), "Esc leaves the bridge's duty alone");
    }

    #[test]
    fn ui_sends_wardrive_esp_when_row_moved() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        select(Field::WardriveEsp, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Right), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetWardriveEsp(true));
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(
            notice.contains("wardrive esp on sent to the bridge, open to any phone in range"),
            "{notice}"
        );
        let file = std::fs::read_to_string(&target).expect("the other rows were saved");
        assert!(!file.contains("wardrive"), "the bridge keeps it, not the file: {file}");
    }

    #[test]
    fn ui_sends_nothing_when_wardrive_esp_row_unmoved() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::WardriveEsp, &mut ui, &snapshot);
        // Out and back: the setting the bridge already holds.
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert!(rx.try_recv().is_err(), "no SetWardriveEsp");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(!notice.contains("wardrive esp"), "{notice}");
    }

    #[test]
    fn ui_keeps_wardrive_esp_row_still_when_bridge_has_not_reported() {
        let snapshot = Snapshot { wardrive_esp: None, ..busy() };
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::WardriveEsp, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(ui.modal().expect("open").wardrive_esp, None);
        let screen = modal_screen(&snapshot, &mut ui);
        assert!(screen.contains("wardrive esp        no bridge"), "{screen}");

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert!(rx.try_recv().is_err(), "no SetWardriveEsp");
    }

    #[test]
    fn ui_draws_wardrive_esp_row_when_opened() {
        let snapshot = Snapshot { wardrive_esp: Some(true), ..busy() };
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(key(KeyCode::Char('c')), &snapshot);

        let screen = modal_screen(&snapshot, &mut ui);

        assert!(screen.contains("wardrive esp      ◂ on ▸"), "{screen}");
        // The modal grew a row, and the last still fits.
        assert!(screen.contains("enter save · esc cancel"), "{screen}");
    }

    #[test]
    fn ui_draws_sd_log_row_between_sd_card_heading_and_format_when_opened() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(key(KeyCode::Char('c')), &snapshot);

        let screen = modal_screen(&snapshot, &mut ui);

        let lines: Vec<&str> = screen.lines().collect();
        let at = |text: &str| lines.iter().position(|line| line.contains(text)).expect(text);
        let log = at("log               ◂ on ▸");
        assert_eq!(at("sd card"), log - 1, "{screen}");
        assert_eq!(at("speed             ◂ 8 MHz ▸"), log + 1, "{screen}");
        assert_eq!(at("format              "), log + 2, "{screen}");
        // The modal grew a row, and the last still fits.
        assert!(screen.contains("enter save · esc cancel"), "{screen}");
    }

    #[test]
    fn ui_toggles_sd_log_row_when_h_or_l_pressed() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdLog, &mut ui, &snapshot);
        assert_eq!(ui.modal().expect("open").sd_log, Some(true));

        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(ui.modal().expect("open").sd_log, Some(false));
        let screen = modal_screen(&snapshot, &mut ui);
        assert!(screen.contains("log               ◂ off ▸"), "{screen}");

        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
        assert_eq!(ui.modal().expect("open").sd_log, Some(true));
    }

    #[test]
    fn ui_sends_sd_log_when_row_moved() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        select(Field::SdLog, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Right), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetSdLog(false));
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("sd log off sent to the bridge"), "{notice}");
        let file = std::fs::read_to_string(&target).expect("the other rows were saved");
        assert!(!file.contains("log"), "the bridge keeps it, not the file: {file}");
    }

    #[test]
    fn ui_sends_nothing_when_sd_log_row_unmoved() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdLog, &mut ui, &snapshot);
        // Out and back: the setting the bridge already holds.
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert!(rx.try_recv().is_err(), "no SetSdLog");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(!notice.contains("sd log"), "{notice}");
    }

    #[test]
    fn ui_keeps_sd_log_row_still_when_bridge_is_down_or_has_no_slot() {
        let down = Snapshot { link_up: false, ..busy() };
        let no_slot = Snapshot { sd_log: None, ..sd_snapshot(None) };
        for (snapshot, value) in [(down, "no bridge"), (no_slot, "no slot")] {
            let (tx, mut rx) = mpsc::channel(4);
            let mut ui = steering(&tx, Settings::default());
            select(Field::SdLog, &mut ui, &snapshot);
            ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
            assert_eq!(ui.modal().expect("open").sd_log, None, "{value}");
            let screen = modal_screen(&snapshot, &mut ui);
            let row = line_with(&screen, "log    ");
            assert!(row.contains(&format!("log                 {value}")), "{value}: {screen}");
            // Nothing steps it, so it never shows arrows.
            assert!(!row.contains('◂') && !row.contains('▸'), "{value}: {screen}");

            ui.on_modal_key(key(KeyCode::Enter), &snapshot);

            assert!(rx.try_recv().is_err(), "{value}: no SetSdLog");
        }
    }

    #[test]
    fn ui_asks_no_format_when_enter_pressed_on_sd_log_row() {
        // The row sits beside the format row, and a card that can be formatted is in the slot.
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdLog, &mut ui, &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert!(ui.modal().is_none(), "Enter applies the modal, as on any setting row");
        assert!(rx.try_recv().is_err(), "the row did not move, so nothing is sent");
        let rendered = modal_screen(&snapshot, &mut ui);
        assert!(!rendered.contains(" format sd card "), "no format confirm: {rendered}");
    }

    #[test]
    fn ui_steps_sd_speed_row_and_wraps_at_ends_when_h_or_l_pressed() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdSpeed, &mut ui, &snapshot);
        let speed = |ui: &Ui| ui.modal().expect("open").sd_speed;
        assert_eq!(speed(&ui), Some(SdSpeed::Mhz8));

        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(speed(&ui), Some(SdSpeed::Mhz20));
        let screen = modal_screen(&snapshot, &mut ui);
        assert!(screen.contains("speed             ◂ 20 MHz ▸"), "{screen}");
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(speed(&ui), Some(SdSpeed::Mhz8), "wraps from the end to the start");
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);
        assert_eq!(speed(&ui), Some(SdSpeed::Mhz20), "wraps from the start to the end");
    }

    #[test]
    fn ui_sends_sd_speed_when_row_moved() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        select(Field::SdSpeed, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Right), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetSdSpeed(SdSpeed::Mhz20));
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("; sd speed 20 MHz sent to the bridge"), "{notice}");
        let file = std::fs::read_to_string(&target).expect("the other rows were saved");
        assert!(!file.contains("speed"), "the bridge keeps it, not the file: {file}");
    }

    #[test]
    fn ui_sends_nothing_when_sd_speed_row_unmoved() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdSpeed, &mut ui, &snapshot);
        // Out and back: the setting the bridge already holds.
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert!(rx.try_recv().is_err(), "no SetSdSpeed");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(!notice.contains("sd speed"), "{notice}");
    }

    #[test]
    fn ui_keeps_sd_speed_row_still_when_bridge_is_down_or_has_no_slot() {
        let down = Snapshot { link_up: false, ..busy() };
        let no_slot = Snapshot { sd_speed: None, ..sd_snapshot(None) };
        for (snapshot, value) in [(down, "no bridge"), (no_slot, "no slot")] {
            let (tx, mut rx) = mpsc::channel(4);
            let mut ui = steering(&tx, Settings::default());
            select(Field::SdSpeed, &mut ui, &snapshot);
            ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
            assert_eq!(ui.modal().expect("open").sd_speed, None, "{value}");
            let screen = modal_screen(&snapshot, &mut ui);
            let row = line_with(&screen, "speed    ");
            assert!(row.contains(&format!("speed               {value}")), "{value}: {screen}");
            // Nothing steps it, so it never shows arrows.
            assert!(!row.contains('◂') && !row.contains('▸'), "{value}: {screen}");

            ui.on_modal_key(key(KeyCode::Enter), &snapshot);

            assert!(rx.try_recv().is_err(), "{value}: no SetSdSpeed");
        }
    }

    /// The settings modal drawn over the view, as text.
    fn modal_screen(snapshot: &Snapshot, ui: &mut Ui) -> String {
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).expect("test backend");
        terminal.draw(|frame| draw(frame, snapshot, ui)).expect("drawing");
        terminal.backend().to_string()
    }

    #[test]
    fn ui_sends_bluetooth_on_and_saves_none_of_it_when_row_turned_on() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("wartui.toml");
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, saving_to(&target));
        select(Field::Bluetooth, &mut ui, &snapshot);
        assert!(modal_screen(&snapshot, &mut ui).contains("bluetooth         ◂ off ▸"));
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetBluetooth(true));
        assert!(rx.try_recv().is_err(), "nothing else was sent");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("bluetooth on"), "{notice}");
        let file = std::fs::read_to_string(&target).expect("the other rows were saved");
        assert!(!file.contains("bluetooth"), "the bridge's scan, not the file's: {file}");
    }

    #[test]
    fn ui_sends_bluetooth_off_when_row_turned_off_with_bluetooth_scanning() {
        let snapshot = Snapshot { scan: Some(ScanMode::WifiBluetooth), ..busy() };
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Bluetooth, &mut ui, &snapshot);
        let screen = modal_screen(&snapshot, &mut ui);
        assert!(screen.contains("bluetooth         ◂ on ▸"), "{screen}");
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetBluetooth(false));
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(notice.contains("bluetooth off"), "{notice}");
    }

    #[test]
    fn ui_sends_no_bluetooth_when_enter_pressed_with_row_unmoved() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Bluetooth, &mut ui, &snapshot);
        // Out and back: the scan the bridge already runs.
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        ui.on_modal_key(key(KeyCode::Char('h')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert!(rx.try_recv().is_err(), "no SetBluetooth");
        let notice = ui.notice(snapshot.now_ms).expect("a notice");
        assert!(!notice.contains("bluetooth"), "{notice}");
    }

    #[test]
    fn ui_shows_scan_stopped_and_steps_nothing_when_scan_is_stopped() {
        // The run starts the scan once the bridge reports it stopped, so there is nothing to
        // toggle until then.
        let snapshot = Snapshot { scan: Some(ScanMode::Stopped), ..busy() };
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Bluetooth, &mut ui, &snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);
        assert_eq!(ui.modal().expect("open").bluetooth, None);
        let screen = modal_screen(&snapshot, &mut ui);
        assert!(screen.contains("bluetooth           scan stopped"), "{screen}");

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert!(rx.try_recv().is_err(), "no SetBluetooth");
    }

    #[test]
    fn ui_sends_bluetooth_when_row_turned_on_before_bridge_reports_a_scan() {
        // The engine starts the scan on the bridge's first report, in the mode asked for
        // meanwhile.
        let snapshot = Snapshot { scan: None, ..busy() };
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::Bluetooth, &mut ui, &snapshot);
        assert_eq!(ui.modal().expect("open").bluetooth, Some(false));
        ui.on_modal_key(key(KeyCode::Char('l')), &snapshot);

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);

        assert_eq!(rx.try_recv().unwrap(), Command::SetBluetooth(true));
    }

    /// [`busy`] with the bridge reporting `sd`.
    fn sd_snapshot(sd: Option<SdStatus>) -> Snapshot {
        let mut snapshot = busy();
        if let Some(status) = snapshot.bridge_status.as_mut() {
            status.sd = sd;
        }
        snapshot
    }

    /// A "64 GB" card in `state`: 60,350 MiB, 58.9 GB.
    fn card(state: SdState, free_mb: Option<u32>) -> Option<SdStatus> {
        Some(SdStatus::card(state, 60_350, free_mb))
    }

    /// The first line of `screen` holding `text`.
    fn line_with<'a>(screen: &'a str, text: &str) -> &'a str {
        screen.lines().find(|line| line.contains(text)).unwrap_or_else(|| panic!("{screen}"))
    }

    #[test]
    fn ui_shows_sd_row_and_asks_only_where_card_can_be_formatted_when_enter_pressed() {
        let down = Snapshot { link_up: false, ..busy() };
        let no_card = Some(SdStatus::card(SdState::NoCard, 0, None));
        let cases = [
            (down, "no bridge", "no bridge to format a card on · esc cancel", false),
            (sd_snapshot(None), "no slot", "this bridge has no card slot · esc cancel", false),
            (sd_snapshot(no_card), "no card", "no card in the slot · esc cancel", false),
            (sd_snapshot(card(SdState::NoFat32, None)), "58.9 GB, not FAT32", FORMAT_TIP, true),
            (
                sd_snapshot(card(SdState::Ready, Some(55_000))),
                "53.7 of 58.9 GB free",
                FORMAT_TIP,
                true,
            ),
            (
                sd_snapshot(card(SdState::Formatting, None)),
                "formatting…",
                "a format is running · esc cancel",
                false,
            ),
            (sd_snapshot(card(SdState::Failed, None)), "card error", FORMAT_TIP, true),
        ];
        for (snapshot, value, tip, asks) in cases {
            let (tx, mut rx) = mpsc::channel(4);
            let mut ui = steering(&tx, Settings::default());
            select(Field::SdCard, &mut ui, &snapshot);

            let screen = modal_screen(&snapshot, &mut ui);
            let row = line_with(&screen, "format   ");
            assert!(row.contains(&format!("format              {value}")), "{value}: {screen}");
            // Nothing steps it, so it never shows arrows.
            assert!(!row.contains('◂') && !row.contains('▸'), "{value}: {screen}");
            assert!(screen.contains(tip), "{value}: {screen}");

            ui.on_modal_key(key(KeyCode::Enter), &snapshot);
            assert_eq!(ui.sd_confirming(), asks, "{value}");
            assert!(ui.modal().is_some(), "{value}: Enter on the row never closes the modal");
            assert!(rx.try_recv().is_err(), "{value}: nothing before the answer");
        }
    }

    #[test]
    fn ui_shows_sd_row_waiting_and_asks_nothing_when_bridge_has_sent_no_status() {
        // A link just up has no `Status` yet, so the slot is unknown rather than absent.
        let snapshot = Snapshot { bridge_status: None, ..busy() };
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdCard, &mut ui, &snapshot);

        let screen = modal_screen(&snapshot, &mut ui);
        let row = line_with(&screen, "format   ");
        assert!(row.contains("format              waiting"), "{screen}");
        assert!(screen.contains("waiting for the bridge's status · esc cancel"), "{screen}");

        ui.on_modal_key(key(KeyCode::Enter), &snapshot);
        assert!(!ui.sd_confirming());
        assert!(ui.modal().is_some(), "Enter on the row never closes the modal");
        assert!(rx.try_recv().is_err(), "nothing sent");
    }

    #[test]
    fn ui_leaves_sd_row_unchanged_when_h_or_l_pressed() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdCard, &mut ui, &snapshot);
        let before = modal_screen(&snapshot, &mut ui);
        for code in [KeyCode::Char('h'), KeyCode::Char('l'), KeyCode::Left, KeyCode::Right] {
            ui.on_modal_key(key(code), &snapshot);
        }
        assert_eq!(modal_screen(&snapshot, &mut ui), before);
        assert!(rx.try_recv().is_err());
    }

    /// The modal open on the sd card row of `snapshot`, its pool row moved to `eu`, and the
    /// format confirm open over it.
    fn sd_confirm_over_edits(snapshot: &Snapshot, tx: &mpsc::Sender<Command>) -> Ui {
        let mut ui = steering(tx, Settings::default());
        select(Field::Pool, &mut ui, snapshot);
        ui.on_modal_key(key(KeyCode::Char('l')), snapshot);
        while ui.modal().expect("open").selected != Field::SdCard {
            ui.on_modal_key(key(KeyCode::Down), snapshot);
        }
        ui.on_modal_key(key(KeyCode::Enter), snapshot);
        assert!(ui.sd_confirming());
        ui
    }

    #[test]
    fn ui_sends_format_sd_and_keeps_modal_edits_when_y_pressed_on_sd_confirm() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = sd_confirm_over_edits(&snapshot, &tx);
        let lines = ui.sd_confirm_lines().expect("the confirm");
        assert_eq!(
            lines,
            [
                "format the SD card as FAT32?",
                "everything on the 58.9 GB card is erased.",
                "",
                "y format · any other key cancels",
            ]
        );

        ui.on_sd_key(key(KeyCode::Char('y')), &snapshot);

        assert_eq!(rx.try_recv().expect("a command"), Command::FormatSd);
        assert!(rx.try_recv().is_err(), "the pool edit is not sent");
        assert!(!ui.sd_confirming());
        assert_eq!(ui.notice(snapshot.now_ms), Some("formatting the SD card…"));
        let modal = ui.modal().expect("still open");
        assert_eq!((modal.pool, modal.selected), (Some(ChannelPool::Eu), Field::SdCard));
    }

    #[test]
    fn ui_sends_nothing_and_keeps_modal_edits_when_other_key_pressed_on_sd_confirm() {
        let snapshot = busy();
        for code in [KeyCode::Char('n'), KeyCode::Char('Y'), KeyCode::Esc, KeyCode::Enter] {
            let (tx, mut rx) = mpsc::channel(4);
            let mut ui = sd_confirm_over_edits(&snapshot, &tx);

            ui.on_sd_key(key(code), &snapshot);

            assert!(rx.try_recv().is_err(), "{code:?}");
            assert!(!ui.sd_confirming(), "{code:?}");
            assert_eq!(ui.notice(snapshot.now_ms), Some("SD card not formatted"), "{code:?}");
            let modal = ui.modal().expect("still open");
            assert_eq!(modal.pool, Some(ChannelPool::Eu), "{code:?}");
        }
    }

    #[test]
    fn ui_sends_nothing_when_link_drops_before_sd_format_is_confirmed() {
        let snapshot = busy();
        let (tx, mut rx) = mpsc::channel(4);
        let mut ui = sd_confirm_over_edits(&snapshot, &tx);
        let down = Snapshot { link_up: false, ..snapshot };

        ui.on_sd_key(key(KeyCode::Char('y')), &down);

        assert!(rx.try_recv().is_err());
        assert!(!ui.sd_confirming());
        let notice = ui.notice(down.now_ms).expect("a reason");
        assert!(notice.contains("not connected"), "{notice}");
        assert_eq!(ui.modal().expect("still open").pool, Some(ChannelPool::Eu));
    }

    #[test]
    fn ui_says_engine_busy_when_sd_format_is_confirmed_with_queue_full() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(1);
        let mut ui = sd_confirm_over_edits(&snapshot, &tx);
        tx.try_send(Command::StopScan).expect("the one slot");

        ui.on_sd_key(key(KeyCode::Char('y')), &snapshot);

        assert_eq!(ui.notice(snapshot.now_ms), Some(ENGINE_BUSY));
        assert!(ui.modal().is_some());
    }

    #[test]
    fn ui_updates_sd_row_when_snapshot_changes_while_modal_open() {
        let blank = sd_snapshot(card(SdState::NoFat32, None));
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdCard, &mut ui, &blank);
        let screen = modal_screen(&blank, &mut ui);
        assert!(screen.contains("58.9 GB, not FAT32"), "{screen}");

        let formatting = sd_snapshot(card(SdState::Formatting, None));
        let screen = modal_screen(&formatting, &mut ui);
        assert!(screen.contains("format              formatting…"), "{screen}");
        assert!(screen.contains("a format is running · esc cancel"), "{screen}");

        let ready = sd_snapshot(card(SdState::Ready, Some(55_000)));
        let screen = modal_screen(&ready, &mut ui);
        assert!(screen.contains("format              53.7 of 58.9 GB free"), "{screen}");
        assert!(screen.contains(FORMAT_TIP), "{screen}");
    }

    /// The view at 58×26, the size of the Linux handheld, with the modal open on `field`.
    fn handheld(snapshot: &Snapshot, ui: &mut Ui) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(58, 26)).expect("test backend");
        terminal.draw(|frame| draw(frame, snapshot, ui)).expect("drawing");
        terminal
    }

    #[test]
    fn draw_fits_modal_with_sd_row_selected_when_terminal_is_58_by_26() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdCard, &mut ui, &snapshot);
        let terminal = handheld(&snapshot, &mut ui);
        let rendered = terminal.backend().to_string();

        // 48×26, centered in 58×26: columns 5 to 52, every row, so the modal fills the screen's
        // height with every blank kept.
        let buffer = terminal.backend().buffer();
        let row = |y: u16| -> String { (5..53).map(|x| buffer[(x, y)].symbol()).collect() };
        assert!(row(0).starts_with("┌ settings "), "{rendered}");
        assert!(row(1).starts_with("│pool              ◂ All ▸"), "{rendered}");
        assert!(row(2).starts_with("│planner           ◂ even ▸"), "{rendered}");
        assert!(row(3).starts_with("│sparse nodes        even deal"), "{rendered}");
        assert!(row(4).starts_with("│fan "), "{rendered}");
        assert_eq!(row(25), format!("└{}┘", "─".repeat(46)), "{rendered}");
        assert_eq!(row(24), format!("│{FORMAT_TIP:<46}│"), "{rendered}");
        assert!(row(23).trim_matches('│').trim().is_empty(), "{rendered}");
        assert!(row(22).starts_with("│format              53.7 of 58.9 GB free"), "{rendered}");
        assert!(row(21).starts_with("│speed             ◂ 8 MHz ▸"), "{rendered}");
        assert!(row(20).starts_with("│log               ◂ on ▸"), "{rendered}");
        assert!(row(19).starts_with("│sd card "), "{rendered}");
        assert!(row(12).starts_with("│update rate       ◂ 5 Hz ▸"), "{rendered}");
        assert!(row(11).starts_with("│wait for gps      ◂ on ▸"), "{rendered}");
        assert!(row(10).starts_with("│gps "), "{rendered}");
        // Every row fits, so the right border carries no scrollbar.
        assert!((1..25).all(|y| buffer[(52, y)].symbol() == "│"), "{rendered}");
    }

    /// The settings modal drawn at 80 columns and `rows` rows.
    struct Drawn {
        /// Each row inside the border, its trailing spaces trimmed.
        inside: Vec<String>,
        /// The right border's column beside those rows, top to bottom, where the scrollbar draws.
        bar: Vec<String>,
        rendered: String,
    }

    /// Draw the view at 80 columns and `rows` rows with the modal open, asserting the modal's
    /// border.
    fn draw_at(snapshot: &Snapshot, ui: &mut Ui, rows: u16) -> Drawn {
        let mut terminal = Terminal::new(TestBackend::new(80, rows)).expect("test backend");
        terminal.draw(|frame| draw(frame, snapshot, ui)).expect("drawing");
        let rendered = terminal.backend().to_string();

        // 48 wide, centered in 80: columns 16 to 63. At most 26 tall, centered too.
        let height = rows.min(26);
        let top = (rows - height) / 2;
        let buffer = terminal.backend().buffer();
        let row = |y: u16, xs: std::ops::Range<u16>| -> String {
            xs.map(|x| buffer[(x, y)].symbol()).collect()
        };
        assert!(row(top, 16..64).starts_with("┌ settings "), "{rendered}");
        assert_eq!(row(top + height - 1, 16..64), format!("└{}┘", "─".repeat(46)), "{rendered}");
        let inner = top + 1..top + height - 1;
        assert!(inner.clone().all(|y| buffer[(16, y)].symbol() == "│"), "{rendered}");
        let inside = inner.clone().map(|y| row(y, 17..63).trim_end().to_owned()).collect();
        let bar = inner.map(|y| buffer[(63, y)].symbol().to_owned()).collect();
        Drawn { inside, bar, rendered }
    }

    /// Asserts each of `rows` starts with the label `expected` holds for it, `""` for a blank.
    fn assert_rows(rows: &[String], expected: &[&str], rendered: &str) {
        assert_eq!(rows.len(), expected.len(), "{rendered}");
        for (row, label) in rows.iter().zip(expected) {
            if label.is_empty() {
                assert!(row.is_empty(), "{row:?} should be blank\n{rendered}");
            } else {
                assert!(row.starts_with(label), "{row:?} should start {label:?}\n{rendered}");
            }
        }
    }

    const TOP_ROWS: [&str; 8] = [
        "pool",
        "planner",
        "sparse nodes",
        "fan",
        "bluetooth",
        "wardrive esp",
        "remember bridge",
        "excluded ssids",
    ];

    /// The rows from `wait for gps` to `format`, which show at 80×16 with `format` selected.
    const BOTTOM_ROWS: [&str; 12] = [
        "wait for gps",
        "update rate",
        "",
        "api keys",
        "wdgwars",
        "wigle name",
        "wigle token",
        "",
        "sd card",
        "log",
        "speed",
        "format",
    ];

    /// A modal open on the format row, drawn once at 80×16 so its rows scroll to it.
    fn scrolled_to_format(snapshot: &Snapshot, tx: &mpsc::Sender<Command>) -> Ui {
        let mut ui = steering(tx, Settings::default());
        select(Field::SdCard, &mut ui, snapshot);
        draw_at(snapshot, &mut ui, 16);
        ui
    }

    #[test]
    fn draw_scrolls_off_format_and_keeps_every_blank_when_terminal_is_80_by_25() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        ui.on_key(key(KeyCode::Char('c')), &snapshot);
        let drawn = draw_at(&snapshot, &mut ui, 25);

        let mut expected = TOP_ROWS.to_vec();
        expected.extend([
            "",
            "gps",
            "wait for gps",
            "update rate",
            "",
            "api keys",
            "wdgwars",
            "wigle name",
            "wigle token",
            "",
            "sd card",
            "log",
            "speed",
            "",
            "enter save · esc cancel",
        ]);
        assert_rows(&drawn.inside, &expected, &drawn.rendered);
        // The thumb starts at the top of the rows, and the pinned blank and tip are plain border.
        let rendered = &drawn.rendered;
        let [first, .., last_row, blank, tip] = drawn.bar.as_slice() else { panic!("{rendered}") };
        assert_eq!((first.as_str(), last_row.as_str()), ("█", "│"), "{rendered}");
        assert_eq!((blank.as_str(), tip.as_str()), ("│", "│"), "{rendered}");
    }

    #[test]
    fn draw_scrolls_to_format_when_selected_at_80_by_16() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = steering(&tx, Settings::default());
        select(Field::SdCard, &mut ui, &snapshot);
        let drawn = draw_at(&snapshot, &mut ui, 16);

        let mut expected = BOTTOM_ROWS.to_vec();
        expected.extend(["", FORMAT_TIP]);
        assert_rows(&drawn.inside, &expected, &drawn.rendered);
        assert!(!drawn.inside.iter().any(|row| row.starts_with("pool")), "{}", drawn.rendered);
        // At the largest offset the thumb ends on the last row that scrolls.
        let rendered = &drawn.rendered;
        let [first, .., last_row, blank, tip] = drawn.bar.as_slice() else { panic!("{rendered}") };
        assert_eq!((first.as_str(), last_row.as_str()), ("│", "█"), "{rendered}");
        assert_eq!((blank.as_str(), tip.as_str()), ("│", "│"), "{rendered}");
    }

    #[test]
    fn draw_keeps_scroll_when_k_moves_cursor_inside_window() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = scrolled_to_format(&snapshot, &tx);

        ui.on_modal_key(key(KeyCode::Char('k')), &snapshot);
        let drawn = draw_at(&snapshot, &mut ui, 16);

        assert_eq!(ui.modal().expect("open").selected, Field::SdSpeed);
        // Scrolled afresh from the top, `speed` would show `gps` first.
        assert!(drawn.inside[0].starts_with("wait for gps"), "{}", drawn.rendered);
    }

    #[test]
    fn draw_shows_section_heading_when_first_row_of_section_scrolls_into_view() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = scrolled_to_format(&snapshot, &tx);

        // `↑` rather than `k`, which the key rows would type.
        let mut drawn = draw_at(&snapshot, &mut ui, 16);
        while ui.modal().expect("open").selected != Field::WaitForGps {
            ui.on_modal_key(key(KeyCode::Up), &snapshot);
            drawn = draw_at(&snapshot, &mut ui, 16);
        }

        // `wait for gps` alone would sit first, under no heading.
        assert!(drawn.inside[0].starts_with("gps"), "{}", drawn.rendered);
        assert!(drawn.inside[1].starts_with("wait for gps"), "{}", drawn.rendered);
    }

    #[test]
    fn draw_shows_whole_modal_without_scrollbar_when_terminal_grows_after_scrolling() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = scrolled_to_format(&snapshot, &tx);

        let drawn = draw_at(&snapshot, &mut ui, 30);

        let mut expected = TOP_ROWS.to_vec();
        expected.extend(["", "gps"]);
        expected.extend(BOTTOM_ROWS);
        expected.extend(["", FORMAT_TIP]);
        assert_rows(&drawn.inside, &expected, &drawn.rendered);
        assert!(drawn.bar.iter().all(|cell| cell == "│"), "{}", drawn.rendered);
    }

    #[test]
    fn draw_pins_tip_without_panicking_when_terminal_is_0_to_5_rows() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        for rows in 0..=5 {
            let mut ui = steering(&tx, Settings::default());
            select(Field::SdCard, &mut ui, &snapshot);
            let mut terminal = Terminal::new(TestBackend::new(80, rows)).expect("test backend");
            terminal.draw(|frame| draw(frame, &snapshot, &mut ui)).expect("drawing");
            let rendered = terminal.backend().to_string();

            // The border takes two rows, and the tip the next.
            assert_eq!(rendered.contains(FORMAT_TIP), rows >= 3, "{rows} rows:\n{rendered}");
        }
    }

    #[test]
    fn draw_renders_sd_confirm_over_settings_modal_when_enter_pressed_on_sd_row() {
        let snapshot = busy();
        let (tx, _rx) = mpsc::channel(4);
        let mut ui = sd_confirm_over_edits(&snapshot, &tx);
        let rendered = handheld(&snapshot, &mut ui).backend().to_string();

        assert!(rendered.contains(" format sd card "), "{rendered}");
        assert!(rendered.contains("everything on the 58.9 GB card is erased."), "{rendered}");
        assert!(rendered.contains("y format · any other key cancels"), "{rendered}");
        assert!(rendered.contains(" settings "), "the modal behind it: {rendered}");
    }
}
