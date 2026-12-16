//! A settings screen's rules: what each row is seeded from, how it steps, when it is locked, and
//! the [`SettingsEdit`] its rows make. Every settings screen drawn in Rust holds a [`Form`], so no
//! two can drift apart. The TUI and the Pager open one per screen; a phone's app core holds one for
//! the app's life. A `Form` holds plain data, and the words for each row and lock are the front
//! end's.
//!
//! **A row shows what is in force, and is sent only when it moved.** The pool, planner, sparse
//! nodes, fan, bluetooth, wardrive esp, and SD log and speed rows are the bridge's, seeded from the
//! view. The bridge stores every pool, planner, duty, wardrive esp, log and speed setting it is
//! sent, and an unmoved bluetooth row would restate the scan, so [`Form::edit`] carries each only
//! when it differs from its seed. The GPS rate is the host's, sent and saved likewise, and is every
//! receiver's: the device's and each one on a host port (`Controls::apply`). The planner
//! and sparse nodes rows travel together, as one `SetPlanner`, so either moving sends both.
//!
//! **[`Form::edit`] always carries the API keys, the excluded SSIDs, remember and wait for fix.**
//! `Controls::apply` saves all four, whatever the store held. An edit that left them out would wipe
//! the keys and turn both switches off, since `SettingsEdit::default` makes them empty and `false`.
//! So the form seeds them from what is in force: remember from the bridge memory's switch, wait for
//! fix and the keys from the saved settings, and the SSIDs from the list the view says is in force.
//!
//! **[`Form::offline`] seeds a form with no bridge and no view**, for a phone with no device
//! connected. Every bridge row holds no value, the rate is the saved one or the default, and the
//! SSIDs are the saved list, so an apply with no bridge cannot wipe it.
//!
//! **The excluded list grows only through [`Form::add_excluded`].** It applies
//! [`check_excluded_ssid`], the rule a load applies, so a list a form makes never fails a save.
//!
//! **A row with no value is locked, and [`Form::lock`] says why.** A locked row steps nothing.
//!
//! | Lock | Rows | When |
//! |---|---|---|
//! | [`Lock::NoBridge`] | the bridge's | no bridge reported the row: the link was down as the form opened, or no `Status` had come |
//! | [`Lock::NoFan`] | fan | the link was up as the form opened, but no fan had reported |
//! | [`Lock::ScanStopped`] | bluetooth | the bridge reported the scan stopped: nothing to toggle |
//! | [`Lock::EvenDeal`] | sparse nodes | the planner is not weighted, the one deal that reads the count |
//! | [`Lock::NoSlot`] | SD log and speed | the link was up as the form opened, and the bridge reports no card slot |
//!
//! `NoSlot` reads the live view on every call, since the card state is live: once the link drops,
//! the view's card turns `NoBridge` and the rows read `NoBridge` with it, as a card's own row does.
//! Whether the link was up stays as seeded, as the rows' values do: a form opened with the link
//! down holds nothing to step, whatever the bridge reports later.
//!
//! An offline form locks every bridge row `NoBridge` but two: bluetooth reads `ScanStopped`, and
//! the rate is never locked. A front end with no device locks those itself.

use wartui_core::ubx;
use wartui_proto::fan::FanDuty;
use wartui_proto::plan::{ChannelPool, PlanSettings, Planner, SparseNodes};
use wartui_proto::sd::SdSpeed;

use super::{ApiKeys, Settings, SettingsEdit, SsidRefusal, check_excluded_ssid};
use crate::view::{SdShown, View};

/// A row of a settings screen that steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Pool,
    Planner,
    SparseNodes,
    Fan,
    Bluetooth,
    WardriveEsp,
    SdLog,
    SdSpeed,
    RememberBridge,
    WaitForFix,
    GpsRate,
}

/// Why a row has no value to step (the module's `//!`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lock {
    NoBridge,
    NoFan,
    ScanStopped,
    EvenDeal,
    NoSlot,
}

/// A settings screen's rows while it is open. Seeded from what is in force at opening, then edited
/// independently of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    /// The pool row's current value, or `None` while no bridge has reported a pool.
    pool: Option<ChannelPool>,
    /// The pool the bridge reported when the form opened, so the edit sends only a change.
    pool_seed: Option<ChannelPool>,
    /// The planner and sparse nodes rows' values, or `None` while no bridge has reported a
    /// planner.
    planner: Option<PlanSettings>,
    /// The planner the bridge reported when the form opened, so the edit sends only a change.
    planner_seed: Option<PlanSettings>,
    /// The fan row's duty, or `None` while no bridge has reported a fan.
    fan: Option<FanDuty>,
    /// The duty the bridge reported when the form opened, so the edit sends only a change.
    fan_seed: Option<FanDuty>,
    /// Whether the bluetooth row asks for the Bluetooth scan, or `None` while the bridge reports
    /// the scan stopped.
    bluetooth: Option<bool>,
    /// The bluetooth row as the form opened, so the edit sends only a change.
    bluetooth_seed: Option<bool>,
    /// Whether the bridge lets a phone link as a WardriveESP board, or `None` while no bridge has
    /// reported it.
    wardrive_esp: Option<bool>,
    /// The wardrive esp row as the bridge reported it when the form opened, so the edit sends
    /// only a change.
    wardrive_esp_seed: Option<bool>,
    /// Whether the bridge logs to its microSD card, or `None` while no bridge with a card slot has
    /// reported it.
    sd_log: Option<bool>,
    /// The log row as the bridge reported it when the form opened, so the edit sends only a
    /// change.
    sd_log_seed: Option<bool>,
    /// The microSD card's bus clock, or `None` while no bridge with a card slot has reported it.
    sd_speed: Option<SdSpeed>,
    /// The speed row as the bridge reported it when the form opened, so the edit sends only a
    /// change.
    sd_speed_seed: Option<SdSpeed>,
    /// Whether the link was up when the form opened. While it is down, the pool, planner, fan,
    /// wardrive esp, log and speed rows are `None`: a value sent then would be dropped, not
    /// stored.
    bridge_up: bool,
    /// Whether `run` remembers the bridge it connected to.
    remember_bridge: bool,
    /// Whether `run` holds the scan for a GPS fix, from the next launch.
    wait_for_fix: bool,
    /// The bridge GPS receiver's rate, in hertz within [`ubx::RATE_HZ`].
    gps_rate: u8,
    /// The rate in force when the form opened, so the edit sends only a change.
    gps_rate_seed: u8,
    /// The API keys, as typed. An empty key means not set.
    api_keys: ApiKeys,
    /// The SSIDs never captured.
    excluded: Vec<String>,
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

impl Form {
    /// Open the form, seeded from what is in force: the bridge's rows and the rate from `view`'s
    /// settings, the rest from `settings`.
    #[must_use]
    pub fn open(view: &View, settings: &Settings) -> Self {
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
            wait_for_fix: saved.gps.waits_for_fix(),
            // The engine's, which holds it for the receiver.
            gps_rate: shown.gps_rate_hz,
            gps_rate_seed: shown.gps_rate_hz,
            // Nor these. They are what the file holds, hand edits included.
            api_keys: saved.api_keys,
            excluded: shown.excluded_ssids.clone(),
        }
    }

    /// Seed the form with no bridge (the module's `//!`): every bridge row empty, the rate, keys,
    /// SSIDs, remember and wait for fix from `settings`.
    #[must_use]
    pub fn offline(settings: &Settings) -> Self {
        let saved = settings.saved();
        let gps_rate = saved.gps.rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ);
        Self {
            pool: None,
            pool_seed: None,
            planner: None,
            planner_seed: None,
            fan: None,
            fan_seed: None,
            bluetooth: None,
            bluetooth_seed: None,
            wardrive_esp: None,
            wardrive_esp_seed: None,
            sd_log: None,
            sd_log_seed: None,
            sd_speed: None,
            sd_speed_seed: None,
            bridge_up: false,
            remember_bridge: settings.memory().is_enabled(),
            wait_for_fix: saved.gps.waits_for_fix(),
            gps_rate,
            gps_rate_seed: gps_rate,
            api_keys: saved.api_keys,
            excluded: saved.excluded_ssids,
        }
    }

    /// Step `row` by one in `delta`'s direction; 0 steps nothing. The pool, planner and speed rows
    /// wrap past their ends, and the fan, sparse nodes and update rate rows stop at them. A locked
    /// row steps nothing.
    ///
    /// | Row | Step |
    /// |---|---|
    /// | pool | one place in `POOL_STEPS` |
    /// | planner | one place in [`Planner::ALL`] |
    /// | sparse nodes | one place in [`SparseNodes::ALL`], stopping at `auto` and 4 |
    /// | fan | `FAN_STEP`, 5, stopping at 0 and 100 |
    /// | bluetooth | flips |
    /// | wardrive esp | flips |
    /// | log | flips |
    /// | speed | one place in [`SdSpeed::ALL`] |
    /// | remember | flips |
    /// | wait for fix | flips |
    /// | update rate | 1 Hz, stopping at either end of [`ubx::RATE_HZ`] |
    pub fn step(&mut self, row: Row, delta: i8) {
        match row {
            Row::Pool => self.pool = self.pool.map(|pool| step_pool(pool, delta)),
            Row::Planner => {
                if let Some(settings) = self.planner.as_mut() {
                    settings.planner = step_planner(settings.planner, delta);
                }
            }
            // The even deal reads no sparse node count, so there is nothing to step.
            Row::SparseNodes => {
                if let Some(settings) =
                    self.planner.as_mut().filter(|settings| settings.planner == Planner::Weighted)
                {
                    settings.sparse_nodes = step_sparse_nodes(settings.sparse_nodes, delta);
                }
            }
            Row::Fan => self.fan = self.fan.map(|duty| step_fan(duty, delta)),
            Row::Bluetooth => {
                if delta != 0 {
                    self.bluetooth = self.bluetooth.map(|on| !on);
                }
            }
            Row::WardriveEsp => {
                if delta != 0 {
                    self.wardrive_esp = self.wardrive_esp.map(|on| !on);
                }
            }
            Row::SdLog => {
                if delta != 0 {
                    self.sd_log = self.sd_log.map(|on| !on);
                }
            }
            Row::SdSpeed => self.sd_speed = self.sd_speed.map(|speed| step_sd_speed(speed, delta)),
            Row::RememberBridge => {
                if delta != 0 {
                    self.remember_bridge = !self.remember_bridge;
                }
            }
            Row::WaitForFix => {
                if delta != 0 {
                    self.wait_for_fix = !self.wait_for_fix;
                }
            }
            Row::GpsRate => self.gps_rate = step_rate(self.gps_rate, delta),
        }
    }

    /// Why `row` has no value to step, or `None` when it has one. `live` is the view now, which
    /// the SD rows read on every call (the module's `//!`).
    #[must_use]
    pub fn lock(&self, row: Row, live: &View) -> Option<Lock> {
        // A row the bridge holds, with nothing reported.
        let no_bridge = |reported: bool| (!reported).then_some(Lock::NoBridge);
        match row {
            Row::Pool => no_bridge(self.pool.is_some()),
            Row::Planner => no_bridge(self.planner.is_some()),
            Row::SparseNodes => match self.planner {
                Some(PlanSettings { planner: Planner::Weighted, .. }) => None,
                Some(_) => Some(Lock::EvenDeal),
                None => Some(Lock::NoBridge),
            },
            Row::Fan => match self.fan {
                Some(_) => None,
                None if self.bridge_up => Some(Lock::NoFan),
                None => Some(Lock::NoBridge),
            },
            Row::Bluetooth => self.bluetooth.is_none().then_some(Lock::ScanStopped),
            Row::WardriveEsp => no_bridge(self.wardrive_esp.is_some()),
            Row::SdLog => self.sd_log.is_none().then(|| self.sd_lock(live)),
            Row::SdSpeed => self.sd_speed.is_none().then(|| self.sd_lock(live)),
            Row::RememberBridge | Row::WaitForFix | Row::GpsRate => None,
        }
    }

    /// Why an SD row has no value: no slot while the link was up as the form opened and `live`
    /// reports none, else no bridge.
    fn sd_lock(&self, live: &View) -> Lock {
        if self.bridge_up && live.settings.sd == SdShown::NoSlot {
            Lock::NoSlot
        } else {
            Lock::NoBridge
        }
    }

    /// The rows as a [`SettingsEdit`], each of the bridge's rows and the rate only when it moved,
    /// and the keys, SSIDs, remember and wait for fix always (the module's `//!`).
    #[must_use]
    pub fn edit(&self) -> SettingsEdit {
        SettingsEdit {
            pool: self.pool.filter(|_| self.pool != self.pool_seed),
            // Either row moving sends both, since one command carries the pair.
            planner: self.planner.filter(|_| self.planner != self.planner_seed),
            fan: self.fan.filter(|_| self.fan != self.fan_seed),
            bluetooth: self.bluetooth.filter(|_| self.bluetooth != self.bluetooth_seed),
            wardrive_esp: self.wardrive_esp.filter(|_| self.wardrive_esp != self.wardrive_esp_seed),
            sd_log: self.sd_log.filter(|_| self.sd_log != self.sd_log_seed),
            sd_speed: self.sd_speed.filter(|_| self.sd_speed != self.sd_speed_seed),
            gps_rate: (self.gps_rate != self.gps_rate_seed).then_some(self.gps_rate),
            remember_bridge: self.remember_bridge,
            wait_for_fix: self.wait_for_fix,
            // Not a row here: the Pager app adds its own.
            pager_screen: None,
            api_keys: self.api_keys.clone(),
            excluded_ssids: self.excluded.clone(),
        }
    }

    /// The pool row, or `None` while locked.
    #[must_use]
    pub fn pool(&self) -> Option<ChannelPool> {
        self.pool
    }

    /// The planner and sparse nodes rows, or `None` while no bridge has reported a planner.
    #[must_use]
    pub fn planner(&self) -> Option<PlanSettings> {
        self.planner
    }

    /// The fan row, or `None` while locked.
    #[must_use]
    pub fn fan(&self) -> Option<FanDuty> {
        self.fan
    }

    /// The bluetooth row, or `None` while locked.
    #[must_use]
    pub fn bluetooth(&self) -> Option<bool> {
        self.bluetooth
    }

    /// The wardrive esp row, or `None` while locked.
    #[must_use]
    pub fn wardrive_esp(&self) -> Option<bool> {
        self.wardrive_esp
    }

    /// The SD log row, or `None` while locked.
    #[must_use]
    pub fn sd_log(&self) -> Option<bool> {
        self.sd_log
    }

    /// The SD speed row, or `None` while locked.
    #[must_use]
    pub fn sd_speed(&self) -> Option<SdSpeed> {
        self.sd_speed
    }

    /// The remember device row.
    #[must_use]
    pub fn remember_bridge(&self) -> bool {
        self.remember_bridge
    }

    /// The wait for fix row.
    #[must_use]
    pub fn wait_for_fix(&self) -> bool {
        self.wait_for_fix
    }

    /// The update rate row, in hertz.
    #[must_use]
    pub fn gps_rate(&self) -> u8 {
        self.gps_rate
    }

    /// The API keys, as typed.
    #[must_use]
    pub fn api_keys(&self) -> &ApiKeys {
        &self.api_keys
    }

    /// The API keys, for a screen to type into. They carry no rule.
    pub fn api_keys_mut(&mut self) -> &mut ApiKeys {
        &mut self.api_keys
    }

    /// The excluded SSIDs.
    #[must_use]
    pub fn excluded(&self) -> &[String] {
        &self.excluded
    }

    /// Add `ssid` at the end of the excluded SSIDs, as [`check_excluded_ssid`] allows.
    ///
    /// # Errors
    /// Why `ssid` cannot join the list, which is left unchanged.
    pub fn add_excluded(&mut self, ssid: String) -> Result<(), SsidRefusal> {
        check_excluded_ssid(&ssid, &self.excluded)?;
        self.excluded.push(ssid);
        Ok(())
    }

    /// Remove and return the excluded SSID at `index`, or `None` when there is none.
    pub fn remove_excluded(&mut self, index: usize) -> Option<String> {
        (index < self.excluded.len()).then(|| self.excluded.remove(index))
    }
}
