//! The operator's settings, kept where the phone keeps them, a value for each.
//!
//! `wartui_app::settings` holds the schema, its rules and the one path that saves the settings;
//! its `ValueStore` and `SecretStore` are the seams. The phone implements [`SettingsStore`] over
//! its own preferences, and [`SecretStore`] over the Keychain or the Keystore for the API keys.
//!
//! **Opening [`Settings`] cannot fail.** A value the phone cannot give, or that breaks a rule,
//! gives way to its default, and the app core's `SettingsModel::faults` names it. So a store throws
//! for what it holds and cannot give, and never answers that nothing is stored: an excluded list
//! read as empty would record the networks the operator excluded. One that could not be read locks
//! what applies it instead (`wartui_app::settings`, `values.rs`).
//!
//! **An app opens [`Settings`] over its stores and hands it to `App`**, which saves through the
//! app core's `SettingsIntent`. The app core holds the settings screen, so the edit is checked
//! and saved where its rows live, and the binding carries no second path to the store.
//!
//! **The phone's store fails as a value.** A [`StoreFailure`] reaches the app layer as an
//! `io::Error` carrying its detail, as a file's failure does on a desktop.

use std::fmt;
use std::sync::Arc;

use wartui_app::settings::{self as app, SettingChange, StoredValue};

/// The phone's store could not do what was asked. `detail` is for the log: the step that failed and
/// the exception's class, never a value or a message that may quote one.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum StoreFailure {
    #[error("the settings store failed: {detail}")]
    Failed { detail: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for StoreFailure {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed { detail: error.reason }
    }
}

/// A value as a phone's store holds it.
///
/// The generated description prints its contents, an excluded SSID or a device's address among
/// them, so an app never logs one.
#[uniffi::remote(Enum)]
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

/// One setting to write. The generated description prints the value, so an app never logs one.
#[uniffi::remote(Record)]
pub struct SettingChange {
    /// The key to store it under.
    pub key: String,
    /// Its new value, or `None` to remove it.
    pub value: Option<StoredValue>,
}

/// Where the phone keeps the settings but the API keys, each a value under its key.
///
/// | Key | Kind |
/// |---|---|
/// | `excluded-ssids` | `Texts` |
/// | `device.remember` | `Flag` |
/// | `device.mac` | `Text` |
/// | `device.serial` | `Text` |
/// | `device.bluetooth-address` | `Text` |
/// | `device.link` | `Text` |
/// | `gps.rate-hz` | `Number` |
/// | `gps.wait-for-fix` | `Flag` |
///
/// Called on any thread, and free to read [`Settings`], or an app's model, from inside a call. A
/// `save` must not cause another save.
#[uniffi::export(with_foreign)]
pub trait SettingsStore: Send + Sync {
    /// The value under `key`, or `None` when nothing is stored there.
    ///
    /// Throw when something is stored and cannot be given: a read that failed, or a value of no
    /// kind [`StoredValue`] has, such as an array holding something other than text. Never report
    /// that as nothing stored, above all for `excluded-ssids`. A value of another kind than the
    /// key's is given as it is: the library sees that it is wrong.
    fn get(&self, key: String) -> Result<Option<StoredValue>, StoreFailure>;
    /// Make every one of `changes`, or throw having made none: one call is one batch, atomic where
    /// the platform has a transaction.
    fn save(&self, changes: Vec<SettingChange>) -> Result<(), StoreFailure>;
}

/// Where the phone keeps the API keys, each an item of its own: the Keychain or the Keystore. Its
/// keys are `api-keys.wdgwars`, `api-keys.wigle-name` and `api-keys.wigle-token`.
///
/// Called on any thread, as [`SettingsStore`] is, with the same freedom to read [`Settings`] and
/// the same rule that a `save` must not cause another save.
#[uniffi::export(with_foreign)]
pub trait SecretStore: Send + Sync {
    /// The text under `key`, or `None` when none is stored. Throw when one is stored and cannot be
    /// given, a locked keychain included.
    fn get(&self, key: String) -> Result<Option<String>, StoreFailure>;
    /// Store `value` under `key`, or remove it when `None`.
    fn save(&self, key: String, value: Option<String>) -> Result<(), StoreFailure>;
}

/// The operator's settings, over the phone's stores.
#[derive(Debug, uniffi::Object)]
pub struct Settings {
    inner: app::Settings,
}

#[uniffi::export]
impl Settings {
    /// The settings `store` holds, with the API keys in `secrets`, saved back the same way. What
    /// cannot be used gives way to its default (the module's `//!`), and is removed from `store`,
    /// so this may save.
    #[uniffi::constructor]
    #[must_use]
    pub fn open(store: Arc<dyn SettingsStore>, secrets: Arc<dyn SecretStore>) -> Arc<Self> {
        let (store, secrets) = (Arc::new(Store(store)), Arc::new(Secrets(secrets)));
        Arc::new(Self { inner: app::Settings::over_values(store, secrets) })
    }

    /// Defaults, saved nowhere: for a simulated capture.
    #[uniffi::constructor]
    #[must_use]
    pub fn unsaved() -> Arc<Self> {
        Arc::new(Self { inner: app::Settings::default() })
    }
}

impl Settings {
    /// The app's settings, shared with every capture that saves through them.
    pub(crate) fn app(&self) -> app::Settings {
        self.inner.clone()
    }
}

/// A store's failure as the app layer reads one.
fn io(failure: StoreFailure) -> std::io::Error {
    let StoreFailure::Failed { detail } = failure;
    std::io::Error::other(detail)
}

/// The phone's store as the app layer's.
struct Store(Arc<dyn SettingsStore>);

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Store").finish_non_exhaustive()
    }
}

impl app::ValueStore for Store {
    fn get(&self, key: &str) -> std::io::Result<Option<StoredValue>> {
        self.0.get(key.to_owned()).map_err(io)
    }

    fn save(&self, changes: Vec<SettingChange>) -> std::io::Result<()> {
        self.0.save(changes).map_err(io)
    }
}

/// The phone's secret store as the app layer's.
struct Secrets(Arc<dyn SecretStore>);

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Secrets").finish_non_exhaustive()
    }
}

impl app::SecretStore for Secrets {
    fn get(&self, key: &str) -> std::io::Result<Option<String>> {
        self.0.get(key.to_owned()).map_err(io)
    }

    fn save(&self, key: &str, value: Option<&str>) -> std::io::Result<()> {
        self.0.save(key.to_owned(), value.map(str::to_owned)).map_err(io)
    }
}
