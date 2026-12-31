//! A phone's two stores in memory, for tests here and in a front end.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{Config, SecretStore, Setting, SettingChange, Settings, StoredValue, ValueStore};

/// Settings and API keys held in memory, each under its key. It keeps what every save wrote, and
/// fails what it is told to.
#[derive(Debug, Default)]
pub struct PhoneStore(Mutex<Held>);

#[derive(Default)]
struct Held {
    values: BTreeMap<String, StoredValue>,
    secrets: BTreeMap<String, String>,
    /// The keys whose `get` fails.
    refused: BTreeSet<&'static str>,
    failing_values: bool,
    failing_secrets: bool,
    writes: Vec<Vec<String>>,
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A key's text stays out of a failed test's log too.
        f.debug_struct("Held").field("values", &self.values).finish_non_exhaustive()
    }
}

/// What a failing store says: nothing a line may repeat.
fn refusal() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "poisoned store text")
}

impl PhoneStore {
    /// Stores holding nothing.
    #[must_use]
    pub fn empty() -> Arc<Self> {
        Arc::default()
    }

    /// Stores holding what saving `config` leaves in them.
    ///
    /// # Panics
    /// When `config` breaks a rule.
    #[must_use]
    pub fn holding(config: &Config) -> Arc<Self> {
        let store = Self::empty();
        let changes = super::values::Difference::between(&Config::default(), config);
        config.validate().expect("valid settings");
        changes
            .write(&super::values::Values { store: store.clone(), secrets: store.clone() })
            .expect("a store in memory");
        store.held().writes.clear();
        store
    }

    /// Store `value` as `setting`, however wrong it is for it.
    pub fn set(&self, setting: Setting, value: StoredValue) {
        self.held().values.insert(setting.key().to_owned(), value);
    }

    /// Store `text` as the API key `setting`.
    pub fn set_secret(&self, setting: Setting, text: &str) {
        self.held().secrets.insert(setting.key().to_owned(), text.to_owned());
    }

    /// Fail every `get` of `setting` from now on.
    pub fn refuse(&self, setting: Setting) {
        self.held().refused.insert(setting.key());
    }

    /// Give every setting again.
    pub fn refuse_none(&self) {
        self.held().refused.clear();
    }

    /// Fail every save of the settings but the API keys from now on, or stop failing them.
    pub fn fail_values(&self, failing: bool) {
        self.held().failing_values = failing;
    }

    /// Fail every save of an API key from now on, or stop failing them.
    pub fn fail_secrets(&self, failing: bool) {
        self.held().failing_secrets = failing;
    }

    /// What is stored as `setting`.
    #[must_use]
    pub fn value(&self, setting: Setting) -> Option<StoredValue> {
        self.held().values.get(setting.key()).cloned()
    }

    /// The text stored as the API key `setting`.
    #[must_use]
    pub fn secret(&self, setting: Setting) -> Option<String> {
        self.held().secrets.get(setting.key()).cloned()
    }

    /// The keys each save has written, oldest first: one for an API key, and a batch for the rest.
    #[must_use]
    pub fn writes(&self) -> Vec<Vec<String>> {
        self.held().writes.clone()
    }

    /// The settings these stores hold, as an app opens them.
    #[must_use]
    pub fn settings(self: &Arc<Self>) -> Settings {
        Settings::over_values(self.clone(), self.clone())
    }

    /// What a launch would read back.
    #[must_use]
    pub fn config(self: &Arc<Self>) -> Config {
        self.settings().saved()
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ValueStore for PhoneStore {
    fn get(&self, key: &str) -> io::Result<Option<StoredValue>> {
        let held = self.held();
        if held.refused.contains(key) { Err(refusal()) } else { Ok(held.values.get(key).cloned()) }
    }

    fn save(&self, changes: Vec<SettingChange>) -> io::Result<()> {
        let mut held = self.held();
        if held.failing_values {
            return Err(refusal());
        }
        held.writes.push(changes.iter().map(|change| change.key.clone()).collect());
        for SettingChange { key, value } in changes {
            match value {
                Some(value) => held.values.insert(key, value),
                None => held.values.remove(&key),
            };
        }
        Ok(())
    }
}

impl SecretStore for PhoneStore {
    fn get(&self, key: &str) -> io::Result<Option<String>> {
        let held = self.held();
        if held.refused.contains(key) { Err(refusal()) } else { Ok(held.secrets.get(key).cloned()) }
    }

    fn save(&self, key: &str, value: Option<&str>) -> io::Result<()> {
        let mut held = self.held();
        if held.failing_secrets {
            return Err(refusal());
        }
        held.writes.push(vec![key.to_owned()]);
        match value {
            Some(value) => held.secrets.insert(key.to_owned(), value.to_owned()),
            None => held.secrets.remove(key),
        };
        Ok(())
    }
}
