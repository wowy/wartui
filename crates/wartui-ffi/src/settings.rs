//! The operator's settings, kept where the phone keeps them.
//!
//! `wartui_app::settings` holds the schema, its rules and the one path that saves the settings;
//! its `SettingsStore` is the seam. The phone implements [`SettingsStore`] over app storage, and
//! optionally [`SecretStore`] over the Keychain or the Keystore for the API keys, which
//! `wartui_app::settings::Split` keeps apart. The text is the same TOML a desktop keeps in
//! `wartui.toml`, so the rules are one.
//!
//! **An app opens [`Settings`] over its stores and hands it to `App`**, which saves through the
//! app core's `SettingsIntent`. The app core holds the settings screen, so the edit is checked
//! and saved where its rows live, and the binding carries no second path to the store.
//!
//! **The phone's store fails as a value.** A [`StoreFailure`] reaches the app layer as an
//! `io::Error` carrying its detail, as a file's failure does on a desktop. A store whose `place`
//! throws is called [`UNNAMED_PLACE`] in what the app reports, since a place is only a name.

use std::fmt;
use std::sync::Arc;

use wartui_app::settings::{self as app, Invalid, Malformed, SettingsError as AppError, Split};

/// What a store whose `place` throws is called.
pub const UNNAMED_PLACE: &str = "settings";

/// The phone's store could not do what was asked.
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

/// Where the settings text is kept: app storage on a phone. Called on any thread, and free to
/// read [`Settings`] from inside a call. A `save` must not cause another save.
#[uniffi::export(with_foreign)]
pub trait SettingsStore: Send + Sync {
    /// The stored text, or `None` when nothing is stored yet.
    fn load(&self) -> Result<Option<String>, StoreFailure>;
    /// Replace the stored text. `secret` says it holds an API key, so keep it from other apps
    /// and backups. With a [`SecretStore`] it never does.
    fn save(&self, text: String, secret: bool) -> Result<(), StoreFailure>;
    /// What a notice calls this store.
    fn place(&self) -> Result<String, StoreFailure>;
}

/// Where the API keys are kept apart from the other settings: the Keychain or the Keystore. Its
/// text is the `[api-keys]` table alone. Called on any thread, as [`SettingsStore`] is: its
/// `save` inside a save, under the save's lock and no other, so it is free to read [`Settings`]
/// from inside a call, and a `save` must not cause another save.
#[uniffi::export(with_foreign)]
pub trait SecretStore: Send + Sync {
    /// The stored keys' text, or `None` when none is stored.
    fn load(&self) -> Result<Option<String>, StoreFailure>;
    /// Replace the stored keys' text.
    fn save(&self, text: String) -> Result<(), StoreFailure>;
}

/// A rule the settings break.
#[uniffi::remote(Enum)]
pub enum Invalid {
    /// `[gps] rate-hz` is outside the receiver's rates.
    GpsRate(u8),
    /// A device address is remembered beside `remember = false`.
    ForgottenMac,
    /// A USB serial number is remembered beside `remember = false`.
    ForgottenSerial,
    /// A Bluetooth address is remembered beside `remember = false`.
    ForgottenBluetoothAddress,
    /// An excluded SSID is empty.
    EmptySsid,
    /// An excluded SSID is longer than an SSID holds.
    LongSsid(String),
    /// An excluded SSID is listed twice.
    ListedSsid(String),
}

/// Why the stored settings were refused. `place` is the store's.
///
/// What a variant carries is what the phone's refusal screen may show, so it holds no store's or
/// parser's words. The phone's store raised the read's failure, and keeps its words. The parser's
/// message can quote the offending value, an API key or an excluded SSID, so only where it points
/// crosses, and nothing here logs it (`wartui_app::settings`, `TomlError`).
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SettingsError {
    /// The store could not give its text.
    #[error("reading {place}")]
    Read { place: String },
    /// The text is not TOML, or not this schema. `detail` is where, `line 4, column 9`, when the
    /// parser names a place.
    #[error("parsing {place}")]
    Malformed { place: String, detail: Option<String> },
    /// The settings break a rule.
    #[error("in {place}: {reason}")]
    Invalid { place: String, reason: Invalid },
}

impl From<AppError> for SettingsError {
    fn from(error: AppError) -> Self {
        match error {
            AppError::Read { place, source: _ } => Self::Read { place },
            AppError::Parse { place, source } => Self::Malformed { place, detail: at(&source) },
            AppError::Invalid { place, source } => Self::Invalid { place, reason: source },
        }
    }
}

/// Where `malformed` text fails, `line 4, column 9`, when the parser names a place.
fn at(malformed: &Malformed) -> Option<String> {
    let (Malformed::Toml(error) | Malformed::BridgeSetting { source: error, .. }) = malformed;
    error.at.map(|(line, column)| format!("line {line}, column {column}"))
}

/// The operator's settings, over the phone's stores.
#[derive(Debug, uniffi::Object)]
pub struct Settings {
    inner: app::Settings,
}

#[uniffi::export]
impl Settings {
    /// Load and validate what `store` holds, with the API keys in `secrets` when one is given,
    /// and save back the same way.
    ///
    /// # Errors
    /// A store that cannot be read, or text the rules refuse.
    #[uniffi::constructor]
    pub fn open(
        store: Arc<dyn SettingsStore>,
        secrets: Option<Arc<dyn SecretStore>>,
    ) -> Result<Arc<Self>, SettingsError> {
        let store: Arc<dyn app::SettingsStore> = Arc::new(Store(store));
        let store: Arc<dyn app::SettingsStore> = match secrets {
            Some(secrets) => Arc::new(Split::new(store, Arc::new(Secrets(secrets)))),
            None => store,
        };
        let config = app::load(store.as_ref())?;
        let memory = config.bridge.memory();
        Ok(Arc::new(Self::holding(app::Settings::new(Some(store), config, memory))))
    }

    /// Defaults, saved nowhere: for a simulated capture.
    #[uniffi::constructor]
    #[must_use]
    pub fn unsaved() -> Arc<Self> {
        Arc::new(Self::holding(app::Settings::default()))
    }

    /// Where they are saved, when they are.
    #[must_use]
    pub fn place(&self) -> Option<String> {
        self.inner.place()
    }
}

impl Settings {
    fn holding(inner: app::Settings) -> Self {
        Self { inner }
    }

    /// The app's settings, shared with every capture that saves through them.
    pub(crate) fn app(&self) -> app::Settings {
        self.inner.clone()
    }
}

/// The phone's store as the app layer's.
struct Store(Arc<dyn SettingsStore>);

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Store").finish_non_exhaustive()
    }
}

/// A store's failure as the app layer reads one.
fn io(failure: StoreFailure) -> std::io::Error {
    let StoreFailure::Failed { detail } = failure;
    std::io::Error::other(detail)
}

impl app::SettingsStore for Store {
    fn load(&self) -> std::io::Result<Option<String>> {
        self.0.load().map_err(io)
    }

    fn save(&self, text: &str, secret: bool) -> std::io::Result<()> {
        self.0.save(text.to_owned(), secret).map_err(io)
    }

    fn place(&self) -> String {
        self.0.place().unwrap_or_else(|_| UNNAMED_PLACE.to_owned())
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
    fn load(&self) -> std::io::Result<Option<String>> {
        self.0.load().map_err(io)
    }

    fn save(&self, text: &str) -> std::io::Result<()> {
        self.0.save(text.to_owned()).map_err(io)
    }
}
