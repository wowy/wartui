//! A phone's settings, each kept as a value of its own in the phone's native stores.
//!
//! **One bad value costs that value alone.** A phone has no file an operator could open and mend,
//! so nothing here refuses the whole: opening never fails. A value that cannot be used gives way to
//! its default and is named as a [`Fault`], and every other value stands. A desktop's
//! `wartui.toml` keeps the other rule, since its operator can mend the line it names
//! ([`load`](super::load)).
//!
//! **The excluded list is the exception, since its default records what the operator excluded.** A
//! list the store cannot give, or gives as another kind of value, is *unreadable*: it stays stored
//! as it is, and [`Settings::excluded_unreadable`](super::Settings::excluded_unreadable) holds
//! until the operator starts a new one, so a front end can keep from running what applies it. A
//! real list with bad entries loses those alone. No such entry could match a network the others do
//! not.
//!
//! **An API key that cannot be read stays stored too.** A keychain can be locked now and open at
//! the next launch, so only a new key typed over it replaces it.
//!
//! **The rules are [`Config::validate`]'s.** [`open`] reads each value for its kind, then drops
//! what `validate` names until it passes, so no rule is written twice. What was dropped is removed
//! from the store too, in one save, so it is named in one run alone. A failed removal is logged,
//! and the next launch names it again.
//!
//! **A save writes only what changed** ([`Difference`]): the keys first, then the rest in one
//! batch, and nothing to a store with nothing to change. So a value left stored because it could
//! not be read is written over only by a new value for that setting.
//!
//! **The keys are the TOML's dotted names**, and a MAC and a link are spelled as the TOML spells
//! them. An absent key means the default, as an absent TOML key does. No phone has the `[pager]`
//! settings, so they are neither read nor written. [`plain`] takes [`Config`] apart with no `..`,
//! so a new field fails to compile until it is placed.
//!
//! **Nothing here logs a value**, since one can be an API key, an excluded SSID or a device's
//! address. A line names the setting's key and the kind of value or of error. A store's own error
//! text is left out, since this layer cannot know what a store puts in it.

use std::fmt;
use std::io;
use std::sync::Arc;

use wartui_proto::mac;

use super::{ApiKeys, Bridge, Config, Gps, Invalid, Link, Pager};

/// A value as a phone's store holds it. `Debug` names its kind alone (the module's `//!`).
///
/// No variant is named for a type of Kotlin's, such as `Int` or `List`: inside the class Kotlin
/// generates for this, the variant would hide the type.
#[derive(Clone, PartialEq, Eq)]
pub enum StoredValue {
    /// A switch.
    Flag(bool),
    /// A whole number.
    Number(i64),
    /// Text.
    Text(String),
    /// A list of texts.
    Texts(Vec<String>),
}

impl StoredValue {
    /// Its kind, for a log.
    const fn kind(&self) -> &'static str {
        match self {
            Self::Flag(_) => "Flag",
            Self::Number(_) => "Number",
            Self::Text(_) => "Text",
            Self::Texts(_) => "Texts",
        }
    }
}

impl fmt::Debug for StoredValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(..)", self.kind())
    }
}

/// One setting to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingChange {
    /// The setting's key: [`Setting::key`].
    pub key: String,
    /// Its new value, or `None` to remove it.
    pub value: Option<StoredValue>,
}

/// Where a phone keeps its settings but the API keys, each a value under its key.
pub trait ValueStore: fmt::Debug + Send + Sync {
    /// The value stored under `key`, or `None` when none is.
    ///
    /// # Errors
    /// The store's own, when it holds something it cannot give.
    fn get(&self, key: &str) -> io::Result<Option<StoredValue>>;
    /// Make every one of `changes`, or none.
    ///
    /// # Errors
    /// The store's own failure, with nothing changed.
    fn save(&self, changes: Vec<SettingChange>) -> io::Result<()>;
}

/// Where a phone keeps the API keys, each an item of its own: its Keychain or Keystore.
pub trait SecretStore: fmt::Debug + Send + Sync {
    /// The text stored under `key`, or `None` when none is.
    ///
    /// # Errors
    /// The store's own, when it holds something it cannot give.
    fn get(&self, key: &str) -> io::Result<Option<String>>;
    /// Store `value` under `key`, or remove it when `None`.
    ///
    /// # Errors
    /// The store's own failure.
    fn save(&self, key: &str, value: Option<&str>) -> io::Result<()>;
}

/// A setting a phone keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    ExcludedSsids,
    DeviceRemember,
    DeviceMac,
    DeviceSerial,
    DeviceBluetoothAddress,
    DeviceLink,
    GpsRate,
    GpsWaitForFix,
    WdgwarsKey,
    WigleName,
    WigleToken,
}

impl Setting {
    /// The key it is stored under, the TOML's dotted name.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::ExcludedSsids => "excluded-ssids",
            Self::DeviceRemember => "device.remember",
            Self::DeviceMac => "device.mac",
            Self::DeviceSerial => "device.serial",
            Self::DeviceBluetoothAddress => "device.bluetooth-address",
            Self::DeviceLink => "device.link",
            Self::GpsRate => "gps.rate-hz",
            Self::GpsWaitForFix => "gps.wait-for-fix",
            Self::WdgwarsKey => "api-keys.wdgwars",
            Self::WigleName => "api-keys.wigle-name",
            Self::WigleToken => "api-keys.wigle-token",
        }
    }

    /// Whether it is part of the device remembered: how it is known, and the link that reaches it.
    /// An operator knows these as one thing, and connecting again writes them.
    #[must_use]
    pub const fn names_device(self) -> bool {
        match self {
            Self::DeviceMac
            | Self::DeviceSerial
            | Self::DeviceBluetoothAddress
            | Self::DeviceLink => true,
            Self::ExcludedSsids
            | Self::DeviceRemember
            | Self::GpsRate
            | Self::GpsWaitForFix
            | Self::WdgwarsKey
            | Self::WigleName
            | Self::WigleToken => false,
        }
    }
}

/// What was wrong with a stored setting as the settings were opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// It could not be read or used, so its default is in force.
    Reset(Setting),
    /// It could not be read, and is left stored: the excluded list, or an API key. An empty one is
    /// in force.
    Unreadable(Setting),
    /// This many entries of the excluded list broke its rules and were dropped.
    EntriesDropped(usize),
}

impl Fault {
    /// The setting it is a fault of.
    #[must_use]
    pub const fn setting(self) -> Setting {
        match self {
            Self::Reset(setting) | Self::Unreadable(setting) => setting,
            Self::EntriesDropped(_) => Setting::ExcludedSsids,
        }
    }

    /// Whether writing `written` ends it: its own setting, or, for the device remembered, any part
    /// of it, since a device connected again is remembered whole.
    pub(super) fn ended_by(self, written: Setting) -> bool {
        let own = self.setting();
        own == written || (own.names_device() && written.names_device())
    }
}

/// A phone's two stores.
#[derive(Debug, Clone)]
pub(super) struct Values {
    pub(super) store: Arc<dyn ValueStore>,
    pub(super) secrets: Arc<dyn SecretStore>,
}

/// Read every setting in `stores` into a config that passes [`Config::validate`], with what was
/// wrong, and remove from them what cannot be used (the module's `//!`).
pub(super) fn open(stores: &Values) -> (Config, Vec<Fault>) {
    let mut reading = Reading { stores, faults: Vec::new(), cleanup: Vec::new() };
    let mut config = reading.config();
    reading.settle(&mut config);
    let Reading { faults, cleanup, .. } = reading;
    if !cleanup.is_empty()
        && let Err(error) = stores.store.save(cleanup)
    {
        tracing::warn!(kind = ?error.kind(), "could not remove the settings that cannot be used");
    }
    (config, faults)
}

/// The settings as they are read, and what is wrong with them.
struct Reading<'a> {
    stores: &'a Values,
    faults: Vec<Fault>,
    /// What to change in the store, so what cannot be used is gone from it.
    cleanup: Vec<SettingChange>,
}

impl Reading<'_> {
    /// Each setting the stores hold, read for its kind alone.
    fn config(&mut self) -> Config {
        let switch = |value| match value {
            StoredValue::Flag(on) => Some(on),
            _ => None,
        };
        Config {
            excluded_ssids: self.excluded(),
            bridge: Bridge {
                remember: self.value(Setting::DeviceRemember, switch),
                mac: self.value(Setting::DeviceMac, |value| mac::parse(&text(value)?)),
                serial: self.value(Setting::DeviceSerial, text),
                bluetooth_address: self.value(Setting::DeviceBluetoothAddress, text),
                link: self.value(Setting::DeviceLink, |value| link_named(&text(value)?)),
            },
            gps: Gps {
                rate_hz: self.value(Setting::GpsRate, |value| match value {
                    StoredValue::Number(rate) => u8::try_from(rate).ok(),
                    _ => None,
                }),
                wait_for_fix: self.value(Setting::GpsWaitForFix, switch),
            },
            pager: Pager::default(),
            api_keys: ApiKeys {
                wdgwars: self.secret(Setting::WdgwarsKey),
                wigle_name: self.secret(Setting::WigleName),
                wigle_token: self.secret(Setting::WigleToken),
            },
        }
    }

    /// `setting` as `read` makes it of what is stored, or `None`, its default, when nothing is or
    /// it cannot be used.
    fn value<T>(
        &mut self,
        setting: Setting,
        read: impl FnOnce(StoredValue) -> Option<T>,
    ) -> Option<T> {
        match self.stores.store.get(setting.key()) {
            Ok(None) => None,
            Ok(Some(value)) => {
                let kind = value.kind();
                let read = read(value);
                if read.is_none() {
                    tracing::warn!(setting = setting.key(), kind, "a stored setting is unusable");
                    self.reset(setting);
                }
                read
            }
            Err(error) => {
                let kind = error.kind();
                tracing::warn!(setting = setting.key(), ?kind, "a stored setting did not read");
                self.faults.push(Fault::Reset(setting));
                None
            }
        }
    }

    /// The excluded list, or an empty one when it cannot be read, which leaves it stored.
    fn excluded(&mut self) -> Vec<String> {
        let setting = Setting::ExcludedSsids;
        match self.stores.store.get(setting.key()) {
            Ok(None) => return Vec::new(),
            Ok(Some(StoredValue::Texts(ssids))) => return ssids,
            Ok(Some(other)) => {
                let kind = other.kind();
                tracing::warn!(setting = setting.key(), kind, "the stored list is not a list");
            }
            Err(error) => {
                let kind = error.kind();
                tracing::warn!(setting = setting.key(), ?kind, "the stored list did not read");
            }
        }
        self.faults.push(Fault::Unreadable(setting));
        Vec::new()
    }

    /// The API key `setting`, or an empty one when it cannot be read, which leaves it stored.
    fn secret(&mut self, setting: Setting) -> String {
        match self.stores.secrets.get(setting.key()) {
            Ok(key) => key.unwrap_or_default(),
            Err(error) => {
                let kind = error.kind();
                tracing::warn!(setting = setting.key(), ?kind, "a stored API key did not read");
                self.faults.push(Fault::Unreadable(setting));
                String::new()
            }
        }
    }

    /// Say `setting`'s default is in force, and remove what is stored.
    fn reset(&mut self, setting: Setting) {
        self.faults.push(Fault::Reset(setting));
        self.cleanup.push(change(setting, None));
    }

    /// Drop from `config` what breaks a rule, until none does. It ends: each arm takes out what
    /// `validate` found, and none puts anything in.
    fn settle(&mut self, config: &mut Config) {
        let listed = config.excluded_ssids.len();
        while let Err(invalid) = config.validate() {
            let ssids = &mut config.excluded_ssids;
            let setting = match invalid {
                Invalid::EmptySsid => {
                    ssids.retain(|ssid| !ssid.is_empty());
                    continue;
                }
                Invalid::LongSsid(long) => {
                    ssids.retain(|ssid| *ssid != long);
                    continue;
                }
                Invalid::ListedSsid(repeated) => {
                    let mut kept = false;
                    ssids.retain(|ssid| *ssid != repeated || !std::mem::replace(&mut kept, true));
                    continue;
                }
                Invalid::GpsRate(_) => {
                    config.gps.rate_hz = None;
                    Setting::GpsRate
                }
                Invalid::ForgottenMac => {
                    config.bridge.mac = None;
                    Setting::DeviceMac
                }
                Invalid::ForgottenSerial => {
                    config.bridge.serial = None;
                    Setting::DeviceSerial
                }
                Invalid::ForgottenBluetoothAddress => {
                    config.bridge.bluetooth_address = None;
                    Setting::DeviceBluetoothAddress
                }
            };
            tracing::warn!(setting = setting.key(), "a stored setting breaks a rule");
            self.reset(setting);
        }
        let dropped = listed - config.excluded_ssids.len();
        if dropped > 0 {
            let setting = Setting::ExcludedSsids;
            tracing::warn!(setting = setting.key(), dropped, "dropped entries of the stored list");
            self.faults.push(Fault::EntriesDropped(dropped));
            let kept = StoredValue::Texts(config.excluded_ssids.clone());
            self.cleanup.push(change(setting, Some(kept)));
        }
    }
}

/// What a save writes to a phone's stores.
pub(super) struct Difference {
    keys: Vec<(Setting, Option<String>)>,
    values: Vec<(Setting, Option<StoredValue>)>,
}

impl Difference {
    /// What takes the stores from `saved` to `written`.
    pub(super) fn between(saved: &Config, written: &Config) -> Self {
        let keys = secrets(&saved.api_keys).into_iter().zip(secrets(&written.api_keys));
        let values = plain(saved).into_iter().zip(plain(written));
        Self {
            keys: keys.filter(|(was, is)| was != is).map(|(_, is)| is).collect(),
            values: values.filter(|(was, is)| was != is).map(|(_, is)| is).collect(),
        }
    }

    /// Write an empty excluded list too, though the one in force is already empty: what is stored
    /// is another.
    pub(super) fn with_new_list(mut self) -> Self {
        self.values.retain(|(setting, _)| *setting != Setting::ExcludedSsids);
        self.values.push((Setting::ExcludedSsids, Some(StoredValue::Texts(Vec::new()))));
        self
    }

    /// Each setting it writes.
    pub(super) fn settings(&self) -> Vec<Setting> {
        let keys = self.keys.iter().map(|(setting, _)| *setting);
        keys.chain(self.values.iter().map(|(setting, _)| *setting)).collect()
    }

    /// Write it to `stores`: the keys, then the rest at once.
    ///
    /// # Errors
    /// The first store's to fail. What landed before it is written again by the next save, since
    /// the saved copy has not moved.
    pub(super) fn write(self, stores: &Values) -> io::Result<()> {
        for (setting, key) in &self.keys {
            stores.secrets.save(setting.key(), key.as_deref())?;
        }
        if self.values.is_empty() {
            return Ok(());
        }
        stores.store.save(self.values.into_iter().map(|(at, value)| change(at, value)).collect())
    }
}

/// Each setting of `config` a phone's settings store keeps, as it is stored.
fn plain(config: &Config) -> [(Setting, Option<StoredValue>); 8] {
    // The API keys are `secrets`', and no phone has the Pager's settings.
    let Config { excluded_ssids, bridge, gps, pager: _, api_keys: _ } = config;
    let Bridge { remember, mac, serial, bluetooth_address, link } = bridge;
    let Gps { rate_hz, wait_for_fix } = gps;
    let text = |text: &String| StoredValue::Text(text.clone());
    // On is what an absent key means, so only off is stored. A save of every row spells an unmoved
    // `remember` out, and must not write over one that could not be read.
    let off = |on: &Option<bool>| (*on == Some(false)).then_some(StoredValue::Flag(false));
    [
        (Setting::ExcludedSsids, Some(StoredValue::Texts(excluded_ssids.clone()))),
        (Setting::DeviceRemember, off(remember)),
        (Setting::DeviceMac, mac.as_ref().map(|mac| StoredValue::Text(mac::full(mac).to_string()))),
        (Setting::DeviceSerial, serial.as_ref().map(text)),
        (Setting::DeviceBluetoothAddress, bluetooth_address.as_ref().map(text)),
        (Setting::DeviceLink, link.map(|link| StoredValue::Text(link_name(link).to_owned()))),
        (Setting::GpsRate, rate_hz.map(|rate| StoredValue::Number(rate.into()))),
        (Setting::GpsWaitForFix, off(wait_for_fix)),
    ]
}

/// Each API key as it is stored: an empty one is not.
fn secrets(keys: &ApiKeys) -> [(Setting, Option<String>); 3] {
    let ApiKeys { wdgwars, wigle_name, wigle_token } = keys;
    let stored = |key: &String| (!key.is_empty()).then(|| key.clone());
    [
        (Setting::WdgwarsKey, stored(wdgwars)),
        (Setting::WigleName, stored(wigle_name)),
        (Setting::WigleToken, stored(wigle_token)),
    ]
}

/// `setting` made `value`, as a store is handed it.
fn change(setting: Setting, value: Option<StoredValue>) -> SettingChange {
    SettingChange { key: setting.key().to_owned(), value }
}

/// The text `value` is, when it is text.
fn text(value: StoredValue) -> Option<String> {
    match value {
        StoredValue::Text(text) => Some(text),
        _ => None,
    }
}

/// `link` as the TOML spells it.
const fn link_name(link: Link) -> &'static str {
    match link {
        Link::Usb => "usb",
        Link::Bluetooth => "bluetooth",
    }
}

/// The link `name` spells.
fn link_named(name: &str) -> Option<Link> {
    [Link::Usb, Link::Bluetooth].into_iter().find(|&link| link_name(link) == name)
}
