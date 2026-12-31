//! The saved settings, and the one path that writes them.
//!
//! **Every write goes through one path** (`State::prepare`, then `Settings::write`). It overlays
//! the bridge the transport holds in the shared [`BridgeMemory`], so a save never writes back a
//! bridge the transport has since replaced or forgotten. It writes `[device] link` only once a
//! bridge has announced itself over the run's link, since a link that never connected is no link
//! to remember. It makes `remember` follow the live switch, whatever an earlier failed save left
//! in the copy, so `remember` never contradicts `mac`. On success the written copy becomes the
//! saved one. [`Settings`] is the store's only writer within a run, so the transport's thread
//! never races it on a whole-store save.
//!
//! **The path ends at one of two backings.** A desktop's or the Pager's is one text, replaced
//! whole. A phone's is a value for each setting, so a save writes only those that differ from the
//! saved copy ([`super::values`]). Both check the same rules first.
//!
//! **What could not be read stays named until it is written.** [`Settings::over_values`] opens
//! whatever a phone's stores hold, and [`Settings::faults`] says what was wrong. A save that lands
//! ends the faults of the settings it wrote, and no others. While the excluded list is unreadable
//! no save writes it, whatever the edit carries, since the empty list in force is not the
//! operator's. [`Settings::start_new_excluded`] alone writes over it.
//!
//! **The store is called with no lock on the settings held.** On a phone the store is the app's
//! code, which may call back into [`Settings`]: one that read them under a held lock would
//! deadlock. So a save works out what to write under the state's lock, releases it, calls the
//! store, and locks again to record what landed. Saves still never interleave, or two racing could
//! leave the saved copy describing what the store does not hold: a second lock guards only "a
//! save is in progress", taken before the state's. A store's `save` deadlocks on it only by saving
//! from inside a save.
//!
//! **[`apply`], behind `Controls::apply`, puts a front end's rows in force, then saves them.** It
//! reserves a command slot for every row that moved before it sends any, so a full queue sends
//! nothing and saves nothing: the saved copy would claim settings the engine is not running. The
//! bridge's rows go only when they moved, and never reach the store: the bridge stores every pool,
//! planner, duty, wardrive esp and log setting it is sent. A row left where the store put it keeps
//! the store's spelling, a hand-written `true` included; only a moved row is rewritten. The `[pager]` table is the Pager app's alone, so an edit from any
//! other front end carries `None` for its rows and the save keeps what is stored.
//! [`apply_excluded`] applies and saves only the excluded list, [`Settings::save_excluded`] saves
//! it with no engine to tell, [`Settings::save_wait_for_fix`] saves only `[gps] wait-for-fix`, and
//! [`Settings::save_pager_link`] only the Pager's pick of how a capture reaches the device:
//! `[device] link`, or `[pager] device = false` for none. Both keys go in one write, so the file
//! never holds half of a pick, and a pick of no device leaves the link `wartui run` reads as it
//! was. The run that follows has no link to save. [`Settings::save_pager`] saves only `[pager]`,
//! for the Pager's Settings on Home, with no capture running. It keeps an unmoved key's spelling by
//! the same rule as an apply. [`Settings::save_api_keys`] saves only the `[api-keys]`. Nothing
//! running holds the keys: an upload reads them from the saved copy, so they save alone, a capture
//! running or none.
//!
//! **[`Settings::save`] saves the rows the host holds with no capture running**, by the code
//! `apply` saves them with: a phone's settings screen is open between captures too, to forget the
//! bridge or stop waiting for a fix.
//!
//! **[`Settings::follow`], behind `Controls::follow`, saves what changed without the operator.** The transport remembers a
//! bridge it connects to and forgets one that goes quiet, or its port alone, so a snapshot whose
//! bridge no longer matches the saved copy is saved, silently. A failed save is tried again only once the bridge
//! changes, rather than every frame. The run's link is saved once, when the first bridge announces
//! itself over it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::mpsc;
use wartui_bridge::remember::BridgeMemory;
use wartui_core::engine::{Command, Snapshot};
use wartui_core::gps::Gps as Receiver;
use wartui_core::ubx;
use wartui_proto::fan::FanDuty;
use wartui_proto::mac::Mac;
use wartui_proto::plan::{ChannelPool, PlanSettings};
use wartui_proto::sd::SdSpeed;

use super::values::{self, Difference, Fault, SecretStore, Setting, ValueStore, Values};
use super::{
    ApiKeys, Bridge, Config, Gps, Link, Pager, PagerKeepRadius, PagerMapRefresh, PagerSavedStreets,
    PagerScreen, PagerWifiMode, SerializeError, SettingsStore, excluded_ssid_bytes, serialize,
};

/// What a phone's stores are called where a save names its store's place. No phone screen shows it.
const VALUES_PLACE: &str = "the phone's settings";

/// Why a save wrote nothing.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    /// There is no store: a desktop with no default location and no file named.
    #[error("no settings store")]
    Nowhere,
    /// The settings break a rule, so writing them would leave what a load refuses.
    #[error(transparent)]
    Invalid(SerializeError),
    /// The store's own failure.
    #[error(transparent)]
    Store(std::io::Error),
}

/// The engine takes no command: its queue is full, or it has stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

/// The settings modal's rows as plain data. An engine-bound row is `Some` only when it moved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsEdit {
    pub pool: Option<ChannelPool>,
    /// The planner and its sparse node count, which one command carries, so either moving sends
    /// both.
    pub planner: Option<PlanSettings>,
    pub fan: Option<FanDuty>,
    pub wardrive_esp: Option<bool>,
    pub sd_log: Option<bool>,
    pub sd_speed: Option<SdSpeed>,
    /// The GPS receiver's rate, the device's or one on a host port. Unmoved means the rate in
    /// force, `snapshot.gps_rate_hz`, which the store keeps as it had it.
    pub gps_rate: Option<u8>,
    /// Whether `run` remembers the bridge it connects to.
    pub remember_bridge: bool,
    /// Whether `run` holds the scan for a GPS fix, from the next launch.
    pub wait_for_fix: bool,
    /// What the Pager's screen does, from the Pager app, or `None` to keep what is stored: no other
    /// front end has a row for it.
    pub pager_screen: Option<PagerScreen>,
    /// Whether the Pager's map shows WDGWars territories, from the Pager app, or `None` to keep
    /// what is stored, as [`Self::pager_screen`].
    pub pager_territories: Option<bool>,
    /// Whether the Pager's map draws streets, from the Pager app, or `None` to keep what is
    /// stored, as [`Self::pager_screen`].
    pub pager_streets: Option<bool>,
    /// How often the Pager's map redraws as the position moves, from the Pager app, or `None` to
    /// keep what is stored, as [`Self::pager_screen`].
    pub pager_map_refresh: Option<PagerMapRefresh>,
    /// How far the Pager's keep for offline reaches, from the Pager app, or `None` to keep what is
    /// stored, as [`Self::pager_screen`].
    pub pager_keep_radius: Option<PagerKeepRadius>,
    /// How much the Pager keeps of the streets its map has shown, from the Pager app, or `None` to
    /// keep what is stored, as [`Self::pager_screen`].
    pub pager_saved_streets: Option<PagerSavedStreets>,
    /// What a capture takes from the Pager's own Wi-Fi radio, from the Pager app, or `None` to keep
    /// what is stored: no other front end has a row for it.
    pub pager_wifi: Option<PagerWifiMode>,
    /// Whether the Pager's own Bluetooth takes a WiFi + BT capture's Bluetooth, from the Pager app,
    /// or `None` to keep what is stored, as [`Self::pager_wifi`].
    pub pager_bluetooth: Option<bool>,
    /// The keys as typed, which are trimmed before they are saved.
    pub api_keys: ApiKeys,
    /// The list in force, which is saved and not sent.
    pub excluded_ssids: Vec<String>,
}

/// The Pager's own rows, as [`Settings::save_pager`] saves them from Home's Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PagerRows {
    /// What the Pager's screen does.
    pub screen: PagerScreen,
    /// Whether the Pager's map shows WDGWars territories.
    pub territories: bool,
    /// Whether the Pager's map draws streets.
    pub streets: bool,
    /// How often the Pager's map redraws, at most, as the position moves.
    pub map_refresh: PagerMapRefresh,
    /// How far the Pager's keep for offline reaches.
    pub keep_radius: PagerKeepRadius,
    /// How much the Pager keeps of the streets its map has shown.
    pub saved_streets: PagerSavedStreets,
    /// What a capture takes from the Pager's own Wi-Fi radio.
    pub wifi: PagerWifiMode,
    /// Whether the Pager's own Bluetooth takes a WiFi + BT capture's Bluetooth.
    pub bluetooth: bool,
}

/// What [`Controls::apply`](crate::session::Controls::apply) did beyond sending the edit's moved
/// rows.
#[derive(Debug)]
pub struct Applied {
    /// The remember switch, `Some` when it changed.
    pub remember: Option<bool>,
    /// Whether the wait-for-fix row moved. It lives only in the store, so it changes nothing
    /// unless the save lands.
    pub wait_for_fix_moved: bool,
    /// The store's place, or why nothing was saved. The rows are in force either way.
    pub saved: Result<String, SaveError>,
}

/// The saved settings and the one path that writes them. Cheap to clone; clones share one state.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    state: Arc<Mutex<State>>,
    /// Held for the whole of a save, and taken before [`Self::state`] (the module's `//!`).
    saving: Arc<Mutex<()>>,
}

#[derive(Debug, Default)]
struct State {
    /// Where the settings are kept, or `None` with nowhere to keep them.
    backing: Option<Backing>,
    /// The settings as last loaded or saved. A remembered bridge rewrites only the bridge from
    /// this copy.
    saved: Config,
    /// What was wrong with a phone's stored settings, until a save writes each. Always empty over a
    /// text store, which is refused whole.
    faults: Vec<Fault>,
    /// The bridge `run` remembers, and whether it remembers one. Shared with the transport, so the
    /// remember switch takes effect on the next reconnect and the bridge the transport connects to
    /// reaches the store.
    memory: BridgeMemory,
    /// Whether the link is the simulator, whose bridge is not a board to remember.
    simulated: bool,
    /// The link this run reaches its bridge over, saved as `[device] link` once it connects;
    /// `None` under the simulator, which saves no link.
    link: Option<Link>,
    /// Whether a bridge has announced itself over [`Self::link`]. Until then a save keeps
    /// `[device] link` as the store had it.
    link_proved: bool,
    /// The bridge [`Settings::follow`] last tried to save, so a failed save waits for the next
    /// change rather than repeating every frame.
    bridge_tried: Option<(Option<Mac>, Option<String>, Option<String>)>,
    /// Whether [`Settings::follow`] has tried to save the link, which it does once.
    link_tried: bool,
}

/// Where the settings are kept.
#[derive(Debug, Clone)]
enum Backing {
    /// One text, on a desktop or the Pager.
    Text(Arc<dyn SettingsStore>),
    /// A value for each setting, on a phone.
    Values(Values),
}

impl Backing {
    fn place(&self) -> String {
        match self {
            Self::Text(store) => store.place(),
            Self::Values(_) => VALUES_PLACE.to_owned(),
        }
    }
}

impl Settings {
    /// Settings kept in `store`, last loaded as `saved`, with the bridge `memory` holds.
    #[must_use]
    pub fn new(store: Option<Arc<dyn SettingsStore>>, saved: Config, memory: BridgeMemory) -> Self {
        let backing = store.map(Backing::Text);
        Self::holding(State { backing, saved, memory, ..State::default() })
    }

    /// A phone's settings, each a value of its own in `store` and each API key one in `secrets`,
    /// with the bridge they remember. This never fails: a value that cannot be used gives way to
    /// its default, and [`Self::faults`] names it.
    #[must_use]
    pub fn over_values(store: Arc<dyn ValueStore>, secrets: Arc<dyn SecretStore>) -> Self {
        let stores = Values { store, secrets };
        let (saved, faults) = values::open(&stores);
        let memory = saved.bridge.memory();
        let backing = Some(Backing::Values(stores));
        Self::holding(State { backing, saved, faults, memory, ..State::default() })
    }

    fn holding(state: State) -> Self {
        Self { state: Arc::new(Mutex::new(state)), saving: Arc::default() }
    }

    /// The link this run reaches its bridge over, a real one. Clones share the state, so a front
    /// end that runs a simulated capture and then a real one says so each time.
    #[must_use]
    pub fn over(self, link: Link) -> Self {
        {
            let mut state = self.lock();
            state.link = Some(link);
            state.simulated = false;
        }
        self
    }

    /// The simulator's bridge, which is not a board to remember, over no link to save.
    #[must_use]
    pub fn simulated(self) -> Self {
        {
            let mut state = self.lock();
            state.simulated = true;
            state.link = None;
        }
        self
    }

    /// The settings as last loaded or saved.
    #[must_use]
    pub fn saved(&self) -> Config {
        self.lock().saved.clone()
    }

    /// Whether `run` waits for a GPS fix at launch, as the settings were last loaded or saved.
    #[must_use]
    pub fn waits_for_fix(&self) -> bool {
        self.lock().saved.gps.waits_for_fix()
    }

    /// The link this run reaches its bridge over, or `None` under the simulator.
    #[must_use]
    pub fn link(&self) -> Option<Link> {
        self.lock().link
    }

    /// The bridge the transport remembers, and whether it remembers one.
    #[must_use]
    pub fn memory(&self) -> BridgeMemory {
        self.lock().memory.clone()
    }

    /// The store's place, or `None` with no store.
    #[must_use]
    pub fn place(&self) -> Option<String> {
        let backing = self.lock().backing.clone();
        backing.map(|backing| backing.place())
    }

    /// What was wrong with a phone's stored settings as they were opened, less what a save has
    /// written since. Empty over a text store.
    #[must_use]
    pub fn faults(&self) -> Vec<Fault> {
        self.lock().faults.clone()
    }

    /// Whether a phone's stored excluded list could not be read. The list in force is then empty,
    /// which is not what the operator chose, so a front end runs nothing that applies it until
    /// [`Self::start_new_excluded`] lands.
    #[must_use]
    pub fn excluded_unreadable(&self) -> bool {
        self.lock().excluded_unreadable()
    }

    /// Save whether `run` waits for a GPS fix at launch, over the settings as last saved. Nothing
    /// else changes.
    ///
    /// # Errors
    /// Why nothing was saved.
    pub fn save_wait_for_fix(&self, wait: bool) -> Result<String, SaveError> {
        let _saving = self.saving();
        let pending = {
            let state = self.lock();
            let mut written = state.saved.clone();
            written.gps.wait_for_fix = wait_for_fix_key(wait);
            state.prepare(written)
        };
        self.write(pending?)
    }

    /// Save how the Pager's captures reach the device, over the settings as last saved, in one
    /// write: `link` as `[device] link`, with `[pager] device` no longer off, or with `None`
    /// `[pager] device = false`, the link left as it was. Nothing else changes. For a pick made
    /// with no run over a link: a run whose bridge has announced itself saves its own in every
    /// write.
    ///
    /// # Errors
    /// Why nothing was saved.
    pub fn save_pager_link(&self, link: Option<Link>) -> Result<String, SaveError> {
        let _saving = self.saving();
        let pending = {
            let state = self.lock();
            let mut written = state.saved.clone();
            if let Some(link) = link {
                written.bridge.link = link_written(link, written.bridge.link);
            }
            if link.is_some() != written.pager.device() {
                written.pager.device = pager_on_key(link.is_some());
            }
            state.prepare(written)
        };
        self.write(pending?)
    }

    /// Save the Pager's `screen`, `territories`, `streets`, `map-refresh`, `keep-radius`,
    /// `saved-streets`, `wifi` and `bluetooth` rows as `[pager]`, over the settings as last saved.
    /// Nothing else changes. An unmoved key keeps its stored spelling, as an apply's does.
    ///
    /// # Errors
    /// Why nothing was saved.
    pub fn save_pager(&self, pager: PagerRows) -> Result<String, SaveError> {
        let _saving = self.saving();
        let pending = {
            let state = self.lock();
            let mut written = state.saved.clone();
            let PagerRows {
                screen,
                territories,
                streets,
                map_refresh,
                keep_radius,
                saved_streets,
                wifi,
                bluetooth,
            } = pager;
            let edit = SettingsEdit {
                pager_screen: Some(screen),
                pager_territories: Some(territories),
                pager_streets: Some(streets),
                pager_map_refresh: Some(map_refresh),
                pager_keep_radius: Some(keep_radius),
                pager_saved_streets: Some(saved_streets),
                pager_wifi: Some(wifi),
                pager_bluetooth: Some(bluetooth),
                ..SettingsEdit::default()
            };
            written.pager = pager_written(&state.saved.pager, &edit);
            state.prepare(written)
        };
        self.write(pending?)
    }

    /// Save `keys`, each trimmed, over the settings as last saved. Nothing else changes.
    ///
    /// # Errors
    /// Why nothing was saved.
    pub fn save_api_keys(&self, keys: &ApiKeys) -> Result<String, SaveError> {
        let _saving = self.saving();
        let pending = {
            let state = self.lock();
            let mut written = state.saved.clone();
            written.api_keys = keys.trimmed();
            state.prepare(written)
        };
        self.write(pending?)
    }

    /// Save `ssids` as the excluded list, over the settings as last saved. Nothing else changes.
    ///
    /// # Errors
    /// Why nothing was saved.
    pub fn save_excluded(&self, ssids: &[String]) -> Result<String, SaveError> {
        let _saving = self.saving();
        let pending = {
            let state = self.lock();
            let mut written = state.saved.clone();
            written.excluded_ssids = ssids.to_vec();
            state.prepare(written)
        };
        self.write(pending?)
    }

    /// Save an empty excluded list over the settings as last saved, in place of one that cannot be
    /// read. [`Self::excluded_unreadable`] ends once it lands. Nothing else changes.
    ///
    /// # Errors
    /// Why nothing was saved. The list stays unreadable.
    pub fn start_new_excluded(&self) -> Result<String, SaveError> {
        let _saving = self.saving();
        let pending = {
            let state = self.lock();
            let mut written = state.saved.clone();
            written.excluded_ssids.clear();
            state.prepare(written).map(Pending::with_new_list)
        };
        self.write(pending?)
    }

    /// Save the rows the host holds (`remember`, the fix wait, the receiver's rate, the API keys,
    /// the excluded list), with no engine to tell. The rows a bridge holds are not saved anywhere
    /// on the host and are ignored. `remember` switches the bridge memory as a running capture's
    /// [`Controls::apply`](crate::session::Controls::apply) does, whether or not the save lands:
    /// a failed save loses only the stored copy. `connected` is the bridge an open link has
    /// announced, remembered when the switch turns on, since a reconnect may never come; a front
    /// end with no link open passes `None`. `edit.gps_rate` is the rate saved when given, else
    /// the one already saved.
    ///
    /// # Errors
    /// Why nothing was saved. The remember switch has moved all the same.
    pub fn save(&self, edit: &SettingsEdit, connected: Option<Mac>) -> Result<String, SaveError> {
        self.keep(edit, connected, None).saved
    }

    /// Remember `mac`, the bridge a capture's link announced before it, when remembering is on
    /// and holds no bridge: the switch turned on after the link connected, which a connection
    /// made with it on has remembered already. This covers a save made while the link was in
    /// use, which [`Self::save`] is handed no bridge for. Nothing under the simulator.
    /// [`Self::follow`] saves it.
    pub(crate) fn remember_announced(&self, mac: Mac) {
        let state = self.lock();
        if !state.simulated && state.memory.is_enabled() && state.memory.recall().is_none() {
            state.memory.remember_on(mac, None);
        }
    }

    /// Put the host's rows of `edit` in force and save them all ([`State::keep`]), the write made
    /// with no lock on the state held.
    fn keep(&self, edit: &SettingsEdit, connected: Option<Mac>, shown: Option<u8>) -> Applied {
        let _saving = self.saving();
        let (remember, wait_for_fix_moved, pending) = self.lock().keep(edit, connected, shown);
        let saved = pending.and_then(|pending| self.write(pending));
        Applied { remember, wait_for_fix_moved, saved }
    }

    /// Save the bridge the transport remembered or forgot, and the link once a bridge has
    /// announced itself over it. Silent, since nothing the operator did changed either: a failure
    /// is logged at `debug`.
    pub(crate) fn follow(&self, snapshot: &Snapshot) {
        let _saving = self.saving();
        let bridge = self.lock().follow_bridge();
        if let Some(Err(error)) = bridge.map(|pending| self.write(pending?)) {
            tracing::debug!(%error, "could not save the device");
        }
        let link = self.lock().follow_link(snapshot);
        if let Some(Err(error)) = link.map(|pending| self.write(pending?)) {
            tracing::debug!(%error, "could not save the link");
        }
    }

    /// Make `pending`'s write, with no lock on the state held, and record it as saved once it
    /// lands. Returns the store's place. The caller holds [`Self::saving`].
    fn write(&self, pending: Pending) -> Result<String, SaveError> {
        let Pending { written, write } = pending;
        let (landed, place) = match write {
            Write::Text { store, text, secret } => {
                store.save(&text, secret).map_err(SaveError::Store)?;
                (Vec::new(), store.place())
            }
            Write::Values { stores, difference } => {
                let settings = difference.settings();
                difference.write(&stores).map_err(SaveError::Store)?;
                (settings, VALUES_PLACE.to_owned())
            }
        };
        let mut state = self.lock();
        state.saved = written;
        state.faults.retain(|fault| !landed.iter().any(|&setting| fault.ended_by(setting)));
        Ok(place)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Every write leaves the state whole, so a panic elsewhere leaves nothing half-done.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The right to save, held until the save is recorded.
    fn saving(&self) -> MutexGuard<'_, ()> {
        // It guards no data.
        self.saving.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A save worked out under the state's lock, to make once it is released.
struct Pending {
    /// What becomes the saved copy once the store takes it.
    written: Config,
    write: Write,
}

/// What a save hands its backing.
enum Write {
    /// The whole text, and whether it holds an API key.
    Text { store: Arc<dyn SettingsStore>, text: String, secret: bool },
    /// The settings that changed.
    Values { stores: Values, difference: Difference },
}

impl Pending {
    /// Write an empty excluded list whatever the saved copy holds: a phone's stored list may be one
    /// that could not be read, which the saved copy already has as empty.
    fn with_new_list(mut self) -> Self {
        if let Write::Values { stores, difference } = self.write {
            self.write = Write::Values { stores, difference: difference.with_new_list() };
        }
        self
    }
}

impl State {
    fn excluded_unreadable(&self) -> bool {
        self.faults.contains(&Fault::Unreadable(Setting::ExcludedSsids))
    }

    /// What writing `written` to the store takes, with the bridge [`Self::memory`] holds.
    /// [`Settings::write`] makes it [`Self::saved`] once the store has it.
    fn prepare(&self, mut written: Config) -> Result<Pending, SaveError> {
        let Some(backing) = self.backing.clone() else { return Err(SaveError::Nowhere) };
        // Nothing while remembering is off, so the keys drop out beside `remember = false`.
        written.bridge.mac = self.memory.recall();
        written.bridge.serial = self.memory.recall_serial();
        written.bridge.bluetooth_address = self.memory.recall_bluetooth();
        if let Some(link) = self.link.filter(|_| self.link_proved) {
            written.bridge.link = link_written(link, written.bridge.link);
        }
        // The live switch, whatever an earlier failed save left in `saved`, so `remember` never
        // contradicts `mac`. An absent key stays absent while on, since absent means on.
        written.bridge.remember = match (self.memory.is_enabled(), written.bridge.remember) {
            (true, None) => None,
            (on, _) => Some(on),
        };
        if self.excluded_unreadable() {
            written.excluded_ssids.clone_from(&self.saved.excluded_ssids);
        }
        let write = match backing {
            Backing::Text(store) => {
                let text = serialize(&written).map_err(SaveError::Invalid)?;
                Write::Text { store, text, secret: written.api_keys.any_set() }
            }
            Backing::Values(stores) => {
                let valid = written.validate().map_err(SerializeError::Invalid);
                valid.map_err(SaveError::Invalid)?;
                Write::Values { stores, difference: Difference::between(&self.saved, &written) }
            }
        };
        Ok(Pending { written, write })
    }

    /// Set the remember switch as `edit` says, remembering `connected`, the bridge connected now,
    /// when it turns on, then work out the save of every row of `edit`. `shown` is the rate a
    /// running receiver shows, which the row holds when `edit` names none; with no capture it is
    /// the rate already saved. Returns the switch if it moved, whether the fix wait moved, and
    /// the save to make.
    fn keep(
        &self,
        edit: &SettingsEdit,
        connected: Option<Mac>,
        shown: Option<u8>,
    ) -> (Option<bool>, bool, Result<Pending, SaveError>) {
        let remember = (edit.remember_bridge != self.memory.is_enabled()).then(|| {
            self.memory.set_enabled(edit.remember_bridge);
            // Remember the bridge connected now. A reconnect may never come.
            if edit.remember_bridge
                && let Some(mac) = connected
                && !self.simulated
            {
                self.memory.remember_on(mac, None);
            }
            edit.remember_bridge
        });
        let wait_for_fix_moved = edit.wait_for_fix != self.saved.gps.waits_for_fix();
        let rate = edit
            .gps_rate
            .or(shown)
            .unwrap_or_else(|| self.saved.gps.rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ));
        (remember, wait_for_fix_moved, self.prepare_edit(edit, rate))
    }

    /// What writing every row of `edit` to the store takes, `rate` being the receiver's rate the
    /// row shows.
    ///
    /// Replaces the whole copy, hand edits included. The rows are already applied, so a failed
    /// save loses only the stored copy.
    fn prepare_edit(&self, edit: &SettingsEdit, rate: u8) -> Result<Pending, SaveError> {
        // A row left where the store put it keeps the store's spelling, a hand-written `true`
        // included; only a moved row is rewritten.
        let wait_for_fix = if edit.wait_for_fix == self.saved.gps.waits_for_fix() {
            self.saved.gps.wait_for_fix
        } else {
            wait_for_fix_key(edit.wait_for_fix)
        };
        let saved_rate = self.saved.gps.rate_hz;
        let rate_hz = if rate == saved_rate.unwrap_or(ubx::DEFAULT_RATE_HZ) {
            saved_rate
        } else {
            Some(rate)
        };
        let written = Config {
            excluded_ssids: edit.excluded_ssids.clone(),
            bridge: Bridge {
                // Not a row, so kept as the store last had it, unless the run saves its own.
                link: self.saved.bridge.link,
                remember: Some(edit.remember_bridge),
                ..Bridge::default()
            },
            gps: Gps { rate_hz, wait_for_fix },
            pager: pager_written(&self.saved.pager, edit),
            api_keys: edit.api_keys.trimmed(),
        };
        self.prepare(written)
    }

    /// The save of the bridge the transport remembered or forgot since the last save, if one is
    /// due. A failure is tried again only once the bridge changes.
    fn follow_bridge(&mut self) -> Option<Result<Pending, SaveError>> {
        // Compared in place, since this runs every frame; cloned only once it has changed.
        let memory = &self.memory;
        let saved = &self.saved.bridge;
        if memory.matches(saved.mac, saved.serial.as_deref(), saved.bluetooth_address.as_deref()) {
            // In step with the store, so a bridge whose save failed is tried again when it comes
            // back.
            self.bridge_tried = None;
            return None;
        }
        if let Some((mac, serial, bluetooth)) = &self.bridge_tried
            && memory.matches(*mac, serial.as_deref(), bluetooth.as_deref())
        {
            return None;
        }
        self.bridge_tried =
            Some((memory.recall(), memory.recall_serial(), memory.recall_bluetooth()));
        Some(self.prepare(self.saved.clone()))
    }

    /// The save of the link this run reaches its bridge over, once the bridge has announced
    /// itself over it, so the next run takes the same link. Tried once.
    fn follow_link(&mut self, snapshot: &Snapshot) -> Option<Result<Pending, SaveError>> {
        let link = self.link?;
        if self.link_tried || snapshot.bridge.is_none() {
            return None;
        }
        self.link_proved = true;
        let saved = self.saved.bridge.link;
        if link_written(link, saved) == saved {
            return None;
        }
        self.link_tried = true;
        Some(self.prepare(self.saved.clone()))
    }
}

/// `[gps] wait-for-fix` as written for `wait`: absent to wait, `false` to skip.
const fn wait_for_fix_key(wait: bool) -> Option<bool> {
    if wait { None } else { Some(false) }
}

/// `[pager]` as written for the Pager's own rows in `edit` over `saved`: `None`, or a value equal
/// to the saved one, keeps the saved key's spelling, and only a moved key is rewritten.
fn pager_written(saved: &Pager, edit: &SettingsEdit) -> Pager {
    let screen = match edit.pager_screen {
        Some(screen) if screen != saved.screen() => pager_screen_key(screen),
        _ => saved.screen,
    };
    let territories = match edit.pager_territories {
        Some(on) if on != saved.territories() => pager_on_key(on),
        _ => saved.territories,
    };
    let streets = match edit.pager_streets {
        Some(on) if on != saved.streets() => pager_on_key(on),
        _ => saved.streets,
    };
    let map_refresh = match edit.pager_map_refresh {
        Some(rate) if rate != saved.map_refresh() => pager_map_refresh_key(rate),
        _ => saved.map_refresh,
    };
    let keep_radius = match edit.pager_keep_radius {
        Some(radius) if radius != saved.keep_radius() => pager_keep_radius_key(radius),
        _ => saved.keep_radius,
    };
    let saved_streets = match edit.pager_saved_streets {
        Some(size) if size != saved.saved_streets() => pager_saved_streets_key(size),
        _ => saved.saved_streets,
    };
    let wifi = match edit.pager_wifi {
        Some(mode) if mode != saved.wifi() => pager_wifi_key(mode),
        _ => saved.wifi,
    };
    let bluetooth = match edit.pager_bluetooth {
        Some(on) if on != saved.bluetooth() => pager_bluetooth_key(on),
        _ => saved.bluetooth,
    };
    // Home's Link saves it, never an edit ([`Settings::save_pager_link`]).
    let device = saved.device;
    Pager {
        screen,
        territories,
        streets,
        map_refresh,
        keep_radius,
        saved_streets,
        wifi,
        bluetooth,
        device,
    }
}

/// `[pager] map-refresh` as written for `rate`: absent for four a second, the default.
const fn pager_map_refresh_key(rate: PagerMapRefresh) -> Option<PagerMapRefresh> {
    match rate {
        PagerMapRefresh::Four => None,
        PagerMapRefresh::One | PagerMapRefresh::Two => Some(rate),
    }
}

/// `[pager] keep-radius` as written for `radius`: absent for the smallest, the default.
const fn pager_keep_radius_key(radius: PagerKeepRadius) -> Option<PagerKeepRadius> {
    match radius {
        PagerKeepRadius::Small => None,
        PagerKeepRadius::Medium | PagerKeepRadius::Large => Some(radius),
    }
}

/// `[pager] saved-streets` as written for `size`: absent for 100 MB, the default.
const fn pager_saved_streets_key(size: PagerSavedStreets) -> Option<PagerSavedStreets> {
    match size {
        PagerSavedStreets::Mb100 => None,
        PagerSavedStreets::Mb50 | PagerSavedStreets::Mb200 => Some(size),
    }
}

/// `[pager] screen` as written for `screen`: absent for the Pager's own behavior.
const fn pager_screen_key(screen: PagerScreen) -> Option<PagerScreen> {
    match screen {
        PagerScreen::Normal => None,
        PagerScreen::AwakeDimmed | PagerScreen::AwakeFull => Some(screen),
    }
}

/// `[pager] territories`, `[pager] streets` or `[pager] device` as written for `on`: absent for on,
/// the default.
const fn pager_on_key(on: bool) -> Option<bool> {
    if on { None } else { Some(false) }
}

/// `[pager] wifi` as written for `mode`: absent for off.
const fn pager_wifi_key(mode: PagerWifiMode) -> Option<PagerWifiMode> {
    match mode {
        PagerWifiMode::Off => None,
        PagerWifiMode::AllChannels | PagerWifiMode::PreferSixGhz => Some(mode),
    }
}

/// `[pager] bluetooth` as written for `on`: absent for off.
const fn pager_bluetooth_key(on: bool) -> Option<bool> {
    if on { Some(true) } else { None }
}

/// What `[device] link` says once `link` is saved over `saved`: absent stays absent for USB,
/// since absent means USB.
fn link_written(link: Link, saved: Option<Link>) -> Option<Link> {
    match (link, saved) {
        (Link::Usb, None) => None,
        (link, _) => Some(link),
    }
}

/// Send `edit`'s moved rows to the engine, and a moved rate to each of `receivers` on a host
/// port, set the remember switch, and save every row.
///
/// # Errors
/// [`Busy`] when the engine takes no command, and then nothing is sent, switched or saved.
pub(crate) fn apply(
    edit: &SettingsEdit,
    snapshot: &Snapshot,
    commands: &mpsc::Sender<Command>,
    settings: &Settings,
    receivers: &[Receiver],
) -> Result<Applied, Busy> {
    // Reserve every slot first, so a full queue applies none of the edit rather than part of it.
    // The excluded list is not among them: a front end sends it on its own, through
    // `apply_excluded`, so in an edit it is always what is in force.
    let sends: Vec<Command> = edit
        .pool
        .map(|pool| Command::SetPool { pool })
        .into_iter()
        .chain(edit.planner.map(Command::SetPlanner))
        .chain(edit.fan.map(|duty| Command::SetFanDuty { duty }))
        .chain(edit.wardrive_esp.map(Command::SetWardriveEsp))
        .chain(edit.sd_log.map(Command::SetSdLog))
        .chain(edit.sd_speed.map(Command::SetSdSpeed))
        .chain(edit.gps_rate.map(Command::SetGpsRate))
        .collect();
    let Ok(permits) = commands.try_reserve_many(sends.len()) else { return Err(Busy) };
    for (permit, command) in permits.zip(sends) {
        permit.send(command);
    }
    if let Some(rate) = edit.gps_rate {
        for gps in receivers {
            gps.want_rate(rate);
        }
    }

    let connected = snapshot.bridge.as_ref().map(|bridge| bridge.mac);
    Ok(settings.keep(edit, connected, Some(snapshot.gps_rate_hz)))
}

/// Send `ssids` to the engine as the excluded list, and save them. Nothing else in the store
/// changes, and nothing else goes to the engine.
///
/// # Errors
/// [`Busy`] when the engine takes no command, and then nothing is saved.
pub(crate) fn apply_excluded(
    ssids: &[String],
    commands: &mpsc::Sender<Command>,
    settings: &Settings,
) -> Result<Result<String, SaveError>, Busy> {
    let bytes = excluded_ssid_bytes(ssids).collect();
    if commands.try_send(Command::SetExcludedSsids { ssids: bytes }).is_err() {
        return Err(Busy);
    }
    Ok(settings.save_excluded(ssids))
}
