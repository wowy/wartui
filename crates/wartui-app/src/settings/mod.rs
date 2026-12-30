//! The settings an operator wants to stop typing every run, and the rules any stored copy follows.
//!
//! [`Config`] is everything the settings hold: the excluded SSIDs, the `[device]` remembered and
//! the link that reaches it, the `[gps]` rate and wait, the `[pager]` app's screen and
//! sources, and the `[api-keys]`. Every table denies unknown fields, so a typo is caught rather than
//! silently ignored.
//!
//! **The operator's own decision**, so a mistake is refused rather than absorbed: [`parse`]
//! refuses an unknown key or an out-of-range value and says which, and [`load`] names the store
//! too. [`serialize`] checks the same rules, so a save never leaves text a load would refuse.
//!
//! The device holds the pool, the planner, the fan duty, the scan mode and the SD log setting, and
//! boots into them, so the settings have no key for any of them. Text that names the pool or a
//! `[bluetooth]` table is refused with a hint saying where that setting is set.
//!
//! There are two seams. [`SettingsStore`] keeps the settings as one text: `wartui.toml` on a
//! desktop and on the Pager (`wartui_desktop::config`). [`ValueStore`] and [`SecretStore`] keep
//! each as a value of its own, in a phone's native stores, where a value that cannot be used costs
//! that value alone (`values`). [`Settings`] holds the copy last loaded or saved, and is the one
//! path that writes either.
//!
//! [`form`] holds a settings screen's rules: seeds, steps, locks and the edit, shared by every
//! screen drawn in Rust.
//!
//! This lives in `wartui-app` rather than `wartui-core`: the core crate parses no operator input,
//! and the settings are operator input just like a flag is.

pub mod form;
mod saved;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod values;

use std::fmt;
use std::ops::RangeInclusive;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use wartui_bridge::remember::BridgeMemory;
use wartui_proto::mac::{self, Mac};

pub use saved::{Applied, Busy, PagerRows, SaveError, Settings, SettingsEdit};
pub(crate) use saved::{apply, apply_excluded};
pub use values::{Fault, SecretStore, Setting, SettingChange, StoredValue, ValueStore};

/// Everything the settings hold. Add a field and a table to grow it; every struct denies unknown
/// fields, so a typo is caught rather than silently ignored. [`serialize`] omits a table with
/// nothing set, except `[api-keys]`, which is always written so a hand edit only has to fill in
/// the quotes.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Config {
    /// The root `excluded-ssids` key: Wi-Fi networks never captured, matched
    /// byte-for-byte. Declared before the tables, since TOML root keys must come first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_ssids: Vec<String>,
    #[serde(default, rename = "device", skip_serializing_if = "Bridge::is_empty")]
    pub bridge: Bridge,
    #[serde(default, skip_serializing_if = "Gps::is_empty")]
    pub gps: Gps,
    #[serde(default, skip_serializing_if = "Pager::is_empty")]
    pub pager: Pager,
    #[serde(default, deserialize_with = "read_api_keys")]
    pub api_keys: ApiKeys,
}

/// The `[device]` table: which link reaches the device, whether `run` and `update-device`
/// remember the device, and the device remembered, so the next start opens that board rather
/// than sweeping. `link` absent means USB. `remember` absent means on. `mac` is written the way
/// `wartui ports` prints a MAC, `serial` is the USB serial number of the CH343 it answered on,
/// which the OS reports before anything is opened, and `bluetooth-address` is the address the OS
/// reports for its C6, or on macOS the identifier CoreBluetooth gives it. Those three are refused
/// beside `remember = false`, which forgets them.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Bridge {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remember: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "write_mac",
        deserialize_with = "read_bridge_mac"
    )]
    pub mac: Option<Mac>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bluetooth_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
}

impl Bridge {
    /// A handle holding the device this table remembers, remembering as `remember` says: on
    /// unless it is `false`. A transport remembers into it, and [`Settings`] saves from it.
    #[must_use]
    pub fn memory(&self) -> BridgeMemory {
        let memory = BridgeMemory::holding(self.mac)
            .on_port(self.serial.clone())
            .on_bluetooth(self.bluetooth_address.clone());
        memory.set_enabled(self.remember.unwrap_or(true));
        memory
    }

    /// Whether no key is set, so [`serialize`] writes no `[device]` table at all.
    fn is_empty(&self) -> bool {
        self.link.is_none()
            && self.remember.is_none()
            && self.mac.is_none()
            && self.serial.is_none()
            && self.bluetooth_address.is_none()
    }
}

/// Which link reaches the device: `[device] link`, and a front end's choice of link.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Link {
    /// The board's CH343, over USB.
    #[default]
    Usb,
    /// The board's C6, over Bluetooth, to a PC paired with it.
    Bluetooth,
}

impl From<Link> for wartui_core::record::HostLink {
    fn from(link: Link) -> Self {
        match link {
            Link::Usb => Self::Usb,
            Link::Bluetooth => Self::Bluetooth,
        }
    }
}

/// The `[gps]` table: how often the GPS receiver read reports a fix, the device's or one on a
/// host port, in whole hertz within [`GPS_RATE_HZ`], and whether `run` holds the scan until a
/// receiver holds a fix. `rate-hz` absent means [`wartui_core::ubx::DEFAULT_RATE_HZ`], and
/// `wait-for-fix` absent means wait. [`crate::session::Controls::apply`] writes both, and leaves
/// each as the stored copy had it while its row is unmoved.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Gps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_hz: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_for_fix: Option<bool>,
}

impl Gps {
    /// Whether `run` waits for a GPS fix before it starts the scan: absent means wait.
    #[must_use]
    pub fn waits_for_fix(&self) -> bool {
        self.wait_for_fix.unwrap_or(true)
    }

    /// Whether no key is set, so [`serialize`] writes no `[gps]` table at all.
    fn is_empty(&self) -> bool {
        self.rate_hz.is_none() && self.wait_for_fix.is_none()
    }
}

/// The `[pager]` table: what `wartui-pager` does on the WiFi Pineapple Pager, and nothing any other
/// front end reads. `screen` absent means [`PagerScreen::Normal`], `territories` and `streets`
/// absent mean on, `map-refresh` absent means [`PagerMapRefresh::Four`], `keep-radius` absent means
/// [`PagerKeepRadius::Small`], `saved-streets` absent means [`PagerSavedStreets::Mb100`], `wifi`
/// absent means [`PagerWifiMode::Off`], `bluetooth` absent means off, and `device` absent means a
/// capture has a device. It sits in the one schema so the terminal reads a file the Pager wrote,
/// and a save from any front end keeps it.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Pager {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<PagerScreen>,
    /// Whether the Pager's map shows WDGWars territories while a WDGWars key is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub territories: Option<bool>,
    /// Whether the Pager's map draws streets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streets: Option<bool>,
    /// How often the Pager's map redraws, at most, as the position moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_refresh: Option<PagerMapRefresh>,
    /// How far around the map's center the Pager's keep for offline reaches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_radius: Option<PagerKeepRadius>,
    /// How much the Pager keeps of the streets its map has shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_streets: Option<PagerSavedStreets>,
    /// What a capture takes from the Pager's own Wi-Fi radio, from its next start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wifi: Option<PagerWifiMode>,
    /// Whether the Pager's own Bluetooth takes a WiFi + BT capture's Bluetooth from the nodes, from
    /// its next start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bluetooth: Option<bool>,
    /// Whether the Pager's captures have a wartui device: `false` captures from the Pager's own
    /// radios alone. Beside `[device] link` rather than a value of it, since `wartui run` reads
    /// that one and needs a device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<bool>,
}

impl Pager {
    /// What the Pager's screen does: absent means what the Pager does on its own.
    #[must_use]
    pub fn screen(&self) -> PagerScreen {
        self.screen.unwrap_or_default()
    }

    /// Whether the Pager's map shows WDGWars territories: absent means it does.
    #[must_use]
    pub fn territories(&self) -> bool {
        self.territories.unwrap_or(true)
    }

    /// Whether the Pager's map draws streets: absent means it does.
    #[must_use]
    pub fn streets(&self) -> bool {
        self.streets.unwrap_or(true)
    }

    /// How often the Pager's map redraws as the position moves: absent means four a second.
    #[must_use]
    pub fn map_refresh(&self) -> PagerMapRefresh {
        self.map_refresh.unwrap_or_default()
    }

    /// How far the Pager's keep for offline reaches: absent means the smallest radius.
    #[must_use]
    pub fn keep_radius(&self) -> PagerKeepRadius {
        self.keep_radius.unwrap_or_default()
    }

    /// How much the Pager keeps of the streets its map has shown: absent means 100 MB.
    #[must_use]
    pub fn saved_streets(&self) -> PagerSavedStreets {
        self.saved_streets.unwrap_or_default()
    }

    /// What a capture takes from the Pager's own Wi-Fi radio: absent means nothing.
    #[must_use]
    pub fn wifi(&self) -> PagerWifiMode {
        self.wifi.unwrap_or_default()
    }

    /// Whether the Pager's own Bluetooth takes a WiFi + BT capture's Bluetooth: absent means the
    /// nodes keep it.
    #[must_use]
    pub fn bluetooth(&self) -> bool {
        self.bluetooth.unwrap_or(false)
    }

    /// Whether the Pager's captures have a wartui device: absent means they do.
    #[must_use]
    pub fn device(&self) -> bool {
        self.device.unwrap_or(true)
    }

    /// Whether no key is set, so [`serialize`] writes no `[pager]` table at all.
    fn is_empty(&self) -> bool {
        self.screen.is_none()
            && self.territories.is_none()
            && self.streets.is_none()
            && self.map_refresh.is_none()
            && self.keep_radius.is_none()
            && self.saved_streets.is_none()
            && self.wifi.is_none()
            && self.bluetooth.is_none()
            && self.device.is_none()
    }
}

/// What the Pager's screen does while wartui runs: `[pager] screen`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PagerScreen {
    /// What the Pager does on its own: dim, then off.
    #[default]
    Normal,
    /// On, at the Pager's own dim level.
    AwakeDimmed,
    /// On, at the Pager's own brightness.
    AwakeFull,
}

impl PagerScreen {
    /// Every value, in the order a settings row steps through.
    pub const ALL: [Self; 3] = [Self::Normal, Self::AwakeDimmed, Self::AwakeFull];
}

/// How often the Pager's map redraws, at most, as the position moves: `[pager] map-refresh`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum PagerMapRefresh {
    /// Once a second.
    #[serde(rename = "1hz")]
    One,
    /// Twice a second.
    #[serde(rename = "2hz")]
    Two,
    /// Four times a second, as often as a capture publishes a snapshot.
    #[default]
    #[serde(rename = "4hz")]
    Four,
}

impl PagerMapRefresh {
    /// Every value, in the order a settings row steps through.
    pub const ALL: [Self; 3] = [Self::One, Self::Two, Self::Four];

    /// The least time between two redraws.
    #[must_use]
    pub const fn interval(self) -> Duration {
        Duration::from_millis(match self {
            Self::One => 1_000,
            Self::Two => 500,
            Self::Four => 250,
        })
    }

    /// The value before or, with `next`, after this one in [`Self::ALL`], wrapping past either end.
    #[must_use]
    pub fn step(self, next: bool) -> Self {
        let len = Self::ALL.len();
        let index = Self::ALL.iter().position(|&rate| rate == self).unwrap_or(0);
        Self::ALL[if next { index + 1 } else { index + len - 1 } % len]
    }
}

/// How far around the map's center the Pager's keep for offline reaches: `[pager] keep-radius`.
/// The phone's three radii, in kilometers, since the Pager has no units setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum PagerKeepRadius {
    /// 80 km.
    #[default]
    #[serde(rename = "80km")]
    Small,
    /// 160 km.
    #[serde(rename = "160km")]
    Medium,
    /// 400 km.
    #[serde(rename = "400km")]
    Large,
}

impl PagerKeepRadius {
    /// Every value, in the order a settings row steps through.
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    /// The radius in whole kilometers.
    #[must_use]
    pub const fn km(self) -> u32 {
        match self {
            Self::Small => 80,
            Self::Medium => 160,
            Self::Large => 400,
        }
    }

    /// The radius in meters.
    #[must_use]
    pub fn meters(self) -> f64 {
        f64::from(self.km()) * 1_000.0
    }

    /// The value before or, with `next`, after this one in [`Self::ALL`], wrapping past either end.
    #[must_use]
    pub fn step(self, next: bool) -> Self {
        let len = Self::ALL.len();
        let index = Self::ALL.iter().position(|&radius| radius == self).unwrap_or(0);
        Self::ALL[if next { index + 1 } else { index + len - 1 } % len]
    }
}

/// How much the Pager keeps of the streets its map has shown: `[pager] saved-streets`. The
/// phone's three sizes, in decimal megabytes. The streets kept for offline are outside it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum PagerSavedStreets {
    /// 50 MB.
    #[serde(rename = "50MB")]
    Mb50,
    /// 100 MB.
    #[default]
    #[serde(rename = "100MB")]
    Mb100,
    /// 200 MB.
    #[serde(rename = "200MB")]
    Mb200,
}

impl PagerSavedStreets {
    /// Every value, in the order a settings row steps through.
    pub const ALL: [Self; 3] = [Self::Mb50, Self::Mb100, Self::Mb200];

    /// The size in whole megabytes.
    #[must_use]
    pub const fn megabytes(self) -> u32 {
        match self {
            Self::Mb50 => 50,
            Self::Mb100 => 100,
            Self::Mb200 => 200,
        }
    }

    /// The size in bytes, a megabyte being 1,000,000.
    #[must_use]
    pub fn bytes(self) -> u64 {
        u64::from(self.megabytes()) * 1_000_000
    }

    /// The value before or, with `next`, after this one in [`Self::ALL`], wrapping past either end.
    #[must_use]
    pub fn step(self, next: bool) -> Self {
        let len = Self::ALL.len();
        let index = Self::ALL.iter().position(|&size| size == self).unwrap_or(0);
        Self::ALL[if next { index + 1 } else { index + len - 1 } % len]
    }
}

/// What a capture takes from the Pager's own Wi-Fi radio, through Hak5's `pineapd`:
/// `[pager] wifi`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum PagerWifiMode {
    /// Nothing.
    #[default]
    #[serde(rename = "off")]
    Off,
    /// Every access point `pineapd` hears, on every band it hops, changing nothing on the Pager.
    #[serde(rename = "all-channels")]
    AllChannels,
    /// Every access point `pineapd` hears, with its 6 GHz radio held to 6 GHz for the capture.
    #[serde(rename = "prefer-6ghz")]
    PreferSixGhz,
}

impl PagerWifiMode {
    /// Every value, in the order a settings row steps through.
    pub const ALL: [Self; 3] = [Self::Off, Self::AllChannels, Self::PreferSixGhz];

    /// The value before or, with `next`, after this one in [`Self::ALL`], wrapping past either end.
    #[must_use]
    pub fn step(self, next: bool) -> Self {
        let len = Self::ALL.len();
        let index = Self::ALL.iter().position(|&mode| mode == self).unwrap_or(0);
        Self::ALL[if next { index + 1 } else { index + len - 1 } % len]
    }
}

/// The `[api-keys]` table. An empty string means not set, and is written anyway.
///
/// **No key reaches a log.** `Debug` says only whether each key is set, so every type holding
/// one, and any `?` field on it, prints no key. Each field is read through `read_key`, whose
/// refusal names no value.
#[derive(Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ApiKeys {
    #[serde(default, deserialize_with = "read_key")]
    pub wdgwars: String,
    /// WiGLE's API Name, as its account page gives it.
    #[serde(default, deserialize_with = "read_key")]
    pub wigle_name: String,
    /// WiGLE's API Token, as its account page gives it.
    #[serde(default, deserialize_with = "read_key")]
    pub wigle_token: String,
}

impl fmt::Debug for ApiKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = |key: &str| if key.is_empty() { "unset" } else { "set" };
        f.debug_struct("ApiKeys")
            .field("wdgwars", &format_args!("{}", shown(&self.wdgwars)))
            .field("wigle_name", &format_args!("{}", shown(&self.wigle_name)))
            .field("wigle_token", &format_args!("{}", shown(&self.wigle_token)))
            .finish()
    }
}

impl ApiKeys {
    /// Whether any key is set, so the store holding them keeps them from other users.
    #[must_use]
    pub fn any_set(&self) -> bool {
        !self.wdgwars.is_empty() || !self.wigle_name.is_empty() || !self.wigle_token.is_empty()
    }

    /// The keys with each one trimmed, as they are saved.
    #[must_use]
    pub fn trimmed(&self) -> Self {
        Self {
            wdgwars: self.wdgwars.trim().to_owned(),
            wigle_name: self.wigle_name.trim().to_owned(),
            wigle_token: self.wigle_token.trim().to_owned(),
        }
    }
}

/// An API key as a settings screen shows it, so a screen share or a photo does not leak it. Every
/// front end masks all three keys with it, the WiGLE name included.
///
/// | Length | Shown |
/// |---|---|
/// | 0 | empty: each front end words a key not set its own way |
/// | 1–3 | the whole key |
/// | 4–9 | `•` × (length − 3), then the last 3 |
/// | 10+ | the first 1–3, `•` × 6, then the last 3 |
///
/// The last three show so the operator sees what they typed. On a long key the first few show
/// too, so it reads as which key it is, while its middle and length stay hidden.
#[must_use]
pub fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    let n = chars.len();
    let tail = n.min(3);
    let head = n.saturating_sub(9).min(3);
    let dots = (n - head - tail).min(6);
    let mut shown: String = chars[..head].iter().collect();
    shown.push_str(&"•".repeat(dots));
    shown.extend(&chars[n - tail..]);
    shown
}

/// An API key, which TOML writes as a string.
///
/// serde's own refusal of another type quotes the value (`invalid type: integer 123456`, in
/// backticks), so an all-digit key written without quotes would reach a log in it. This refusal
/// names no value.
fn read_key<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    struct Key;

    impl Key {
        fn refuse<E: de::Error>() -> Result<String, E> {
            Err(E::custom("an API key is written in quotes, as a string"))
        }
    }

    impl de::Visitor<'_> for Key {
        type Value = String;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a quoted string")
        }

        fn visit_str<E: de::Error>(self, value: &str) -> Result<String, E> {
            Ok(value.to_owned())
        }

        fn visit_string<E: de::Error>(self, value: String) -> Result<String, E> {
            Ok(value)
        }

        fn visit_bool<E: de::Error>(self, _: bool) -> Result<String, E> {
            Self::refuse()
        }

        fn visit_i64<E: de::Error>(self, _: i64) -> Result<String, E> {
            Self::refuse()
        }

        fn visit_i128<E: de::Error>(self, _: i128) -> Result<String, E> {
            Self::refuse()
        }

        fn visit_u64<E: de::Error>(self, _: u64) -> Result<String, E> {
            Self::refuse()
        }

        fn visit_u128<E: de::Error>(self, _: u128) -> Result<String, E> {
            Self::refuse()
        }

        fn visit_f64<E: de::Error>(self, _: f64) -> Result<String, E> {
            Self::refuse()
        }

        fn visit_char<E: de::Error>(self, _: char) -> Result<String, E> {
            Self::refuse()
        }

        fn visit_bytes<E: de::Error>(self, _: &[u8]) -> Result<String, E> {
            Self::refuse()
        }
    }

    deserializer.deserialize_string(Key)
}

/// The `[api-keys]` table, which TOML writes as a table.
///
/// serde's own refusal of another type quotes the value, so `api-keys = "…"` would put a key in a
/// log. This refusal names no value.
fn read_api_keys<'de, D: Deserializer<'de>>(deserializer: D) -> Result<ApiKeys, D::Error> {
    struct Table;

    impl Table {
        fn refuse<E: de::Error>() -> Result<ApiKeys, E> {
            Err(E::custom("api-keys is a table"))
        }
    }

    impl<'de> de::Visitor<'de> for Table {
        type Value = ApiKeys;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a table")
        }

        fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<ApiKeys, A::Error> {
            ApiKeys::deserialize(de::value::MapAccessDeserializer::new(map))
        }

        fn visit_str<E: de::Error>(self, _: &str) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_borrowed_str<E: de::Error>(self, _: &'de str) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_string<E: de::Error>(self, _: String) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_bool<E: de::Error>(self, _: bool) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_i64<E: de::Error>(self, _: i64) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_i128<E: de::Error>(self, _: i128) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_u64<E: de::Error>(self, _: u64) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_u128<E: de::Error>(self, _: u128) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_f64<E: de::Error>(self, _: f64) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_char<E: de::Error>(self, _: char) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_bytes<E: de::Error>(self, _: &[u8]) -> Result<ApiKeys, E> {
            Self::refuse()
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, _: A) -> Result<ApiKeys, A::Error> {
            Self::refuse()
        }
    }

    deserializer.deserialize_map(Table)
}

fn write_mac<S: Serializer>(mac: &Option<Mac>, serializer: S) -> Result<S::Ok, S::Error> {
    match mac {
        Some(mac) => serializer.collect_str(&mac::full(mac)),
        None => serializer.serialize_none(),
    }
}

fn read_bridge_mac<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Mac>, D::Error> {
    read_mac("device.mac", deserializer)
}

/// A MAC at `key`, named in the error when the text is not one.
fn read_mac<'de, D: Deserializer<'de>>(
    key: &str,
    deserializer: D,
) -> Result<Option<Mac>, D::Error> {
    let text = String::deserialize(deserializer)?;
    mac::parse(&text).map(Some).ok_or_else(|| {
        serde::de::Error::custom(format!(
            "{key} = \"{text}\" is not a MAC written like AA:BB:CC:DD:EE:FF"
        ))
    })
}

/// Valid `[gps] rate-hz` values: the rates every receiver configuration takes.
pub const GPS_RATE_HZ: RangeInclusive<u8> = wartui_core::ubx::RATE_HZ;

/// Each excluded SSID as the bytes a sighting's SSID is matched against.
pub fn excluded_ssid_bytes(ssids: &[String]) -> impl Iterator<Item = Vec<u8>> + '_ {
    ssids.iter().map(|ssid| ssid.as_bytes().to_vec())
}

/// Why a [`Config`] is refused: a value its key does not take, or keys that contradict each
/// other.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Invalid {
    #[error(
        "gps.rate-hz = {0} is outside {low} to {high} Hz",
        low = GPS_RATE_HZ.start(),
        high = GPS_RATE_HZ.end()
    )]
    GpsRate(u8),
    #[error("device.mac is set while device.remember = false, which forgets it")]
    ForgottenMac,
    #[error("device.serial is set while device.remember = false, which forgets it")]
    ForgottenSerial,
    #[error("device.bluetooth-address is set while device.remember = false, which forgets it")]
    ForgottenBluetoothAddress,
    #[error("excluded-ssids: an entry is empty")]
    EmptySsid,
    #[error(
        "excluded-ssids: \"{0}\" is longer than {max} bytes, the most an SSID holds",
        max = SSID_MAX_BYTES
    )]
    LongSsid(String),
    #[error("excluded-ssids: \"{0}\" is listed twice")]
    ListedSsid(String),
}

impl Config {
    /// Check the rules no table's type can: the rate's range, no remembered device beside
    /// `remember = false`, and the excluded list's entries.
    ///
    /// # Errors
    /// The first rule broken.
    pub fn validate(&self) -> Result<(), Invalid> {
        if let Some(rate) = self.gps.rate_hz
            && !GPS_RATE_HZ.contains(&rate)
        {
            return Err(Invalid::GpsRate(rate));
        }
        if self.bridge.remember == Some(false) {
            if self.bridge.mac.is_some() {
                return Err(Invalid::ForgottenMac);
            }
            if self.bridge.serial.is_some() {
                return Err(Invalid::ForgottenSerial);
            }
            if self.bridge.bluetooth_address.is_some() {
                return Err(Invalid::ForgottenBluetoothAddress);
            }
        }
        for (index, ssid) in self.excluded_ssids.iter().enumerate() {
            match check_excluded_ssid(ssid, &self.excluded_ssids[..index]) {
                Ok(()) => {}
                Err(SsidRefusal::Empty) => return Err(Invalid::EmptySsid),
                Err(SsidRefusal::TooLong) => return Err(Invalid::LongSsid(ssid.clone())),
                Err(SsidRefusal::Listed) => return Err(Invalid::ListedSsid(ssid.clone())),
            }
        }
        Ok(())
    }
}

/// The most bytes an SSID holds, per 802.11.
pub const SSID_MAX_BYTES: usize = 32;

/// Why an SSID cannot join the excluded list. A load and a front end's list refuse the same
/// entries, so a front end never saves a list a load would refuse; each words the refusal its own
/// way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SsidRefusal {
    /// Nothing typed. A hidden network's empty SSID is not excludable.
    Empty,
    /// Over [`SSID_MAX_BYTES`], so no sighting could match it.
    TooLong,
    /// Already in the list.
    Listed,
}

/// Whether `ssid` can join `listed`, the entries before it.
///
/// # Errors
/// Why it cannot.
pub fn check_excluded_ssid(ssid: &str, listed: &[String]) -> Result<(), SsidRefusal> {
    if ssid.is_empty() {
        Err(SsidRefusal::Empty)
    } else if ssid.len() > SSID_MAX_BYTES {
        Err(SsidRefusal::TooLong)
    } else if listed.iter().any(|entry| entry == ssid) {
        Err(SsidRefusal::Listed)
    } else {
        Ok(())
    }
}

/// Why text is not settings at all: not TOML, or not this schema.
#[derive(Debug, thiserror::Error)]
pub enum Malformed {
    /// The text is not TOML, or not this schema, at the line [`TomlError`] names.
    #[error(transparent)]
    Toml(TomlError),
    /// The text holds a setting the device keeps instead. The [`TomlError`] after the hint names
    /// the line.
    #[error("{hint}")]
    BridgeSetting {
        hint: &'static str,
        #[source]
        source: TomlError,
    },
}

/// A TOML error as its line, its column and toml's message.
///
/// toml's own `Display` quotes the offending line, and that line can hold an API key, which would
/// then reach a log. This drops the quote and the name of an unknown field, and keeps where to
/// look; the text is the operator's own to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlError {
    /// The 1-based line and column the error starts at, in chars, or `None` when toml names no
    /// place.
    pub at: Option<(usize, usize)>,
    /// toml's message, which quotes no line and names no unknown field.
    pub message: String,
}

impl TomlError {
    /// `error`, which toml raised reading `text`.
    #[must_use]
    pub fn new(error: &toml::de::Error, text: &str) -> Self {
        let at = error.span().map(|span| {
            let mut start = span.start.min(text.len());
            while !text.is_char_boundary(start) {
                start -= 1;
            }
            let before = &text[..start];
            let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
            (before.matches('\n').count() + 1, before[line_start..].chars().count() + 1)
        });
        Self { at, message: unnamed_field(error.message()) }
    }
}

/// `message`, with the field named in serde's ``unknown field `NAME`, …`` dropped.
///
/// The name can be a key the operator pasted in the wrong place. The rest, what the table
/// expects, is our own field names, and the line and column already point at the name.
fn unnamed_field(message: &str) -> String {
    const UNKNOWN: &str = "unknown field `";
    const NO_FIELDS: &str = "`, there are no fields";
    let Some(rest) = message.strip_prefix(UNKNOWN) else { return message.to_owned() };
    // The name may hold a backtick, so the tail is found from the end, past it.
    if rest.ends_with(NO_FIELDS) {
        return "unknown field, there are no fields".to_owned();
    }
    match rest.rfind("`, expected ") {
        Some(end) => format!("unknown field{}", &rest[end + 1..]),
        None => "unknown field".to_owned(),
    }
}

impl fmt::Display for TomlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.at {
            Some((line, column)) => write!(f, "line {line}, column {column}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for TomlError {}

/// Why [`parse`] refused text.
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error(transparent)]
    Malformed(#[from] Malformed),
    #[error(transparent)]
    Invalid(#[from] Invalid),
}

/// Why [`serialize`] wrote nothing.
#[derive(Debug, thiserror::Error)]
pub enum SerializeError {
    #[error("the settings to save are invalid")]
    Invalid(#[source] Invalid),
    #[error("serializing the settings")]
    Toml(#[source] toml::ser::Error),
}

/// Why [`load`] refused the stored settings. Each names the store's place, and the chain of
/// sources after it says why.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("reading {place}")]
    Read {
        place: String,
        #[source]
        source: std::io::Error,
    },
    #[error("parsing {place}")]
    Parse {
        place: String,
        #[source]
        source: Malformed,
    },
    #[error("in {place}")]
    Invalid {
        place: String,
        #[source]
        source: Invalid,
    },
}

/// The settings `text` holds: parsed, then checked with [`Config::validate`].
///
/// # Errors
/// Text that is not TOML or not this schema, with a hint when it holds a setting the device
/// keeps, or settings that break a rule.
pub fn parse(text: &str) -> Result<Config, ParseError> {
    let config: Config = toml::from_str(text).map_err(|error| {
        let source = TomlError::new(&error, text);
        match bridge_setting(text) {
            Some(hint) => Malformed::BridgeSetting { hint, source },
            None => Malformed::Toml(source),
        }
    })?;
    config.validate()?;
    Ok(config)
}

/// The text `config` is stored as, once [`Config::validate`] passes it.
///
/// # Errors
/// Settings that break a rule, or that TOML cannot hold.
pub fn serialize(config: &Config) -> Result<String, SerializeError> {
    config.validate().map_err(SerializeError::Invalid)?;
    toml::to_string(config).map_err(SerializeError::Toml)
}

/// Why text is refused, when it holds a setting the device keeps instead: the pool, and the
/// Bluetooth scan, whose node the device picks. The parse error that follows names the line.
fn bridge_setting(text: &str) -> Option<&'static str> {
    let table: toml::Table = text.parse().ok()?;
    if table.contains_key("pool") {
        Some(
            "the device holds the channels it scans, so wartui.toml has no `pool`: set them with \
             `wartui channels`",
        )
    } else if table.contains_key("bluetooth") {
        Some(
            "the device picks the node that scans Bluetooth, so wartui.toml has no `[bluetooth]`: \
             pick it as a capture starts, or with `wartui run --scan wifi-bt` or \
             `wartui scan start --bluetooth`",
        )
    } else {
        None
    }
}

/// Where the settings text is kept: a file on a desktop and on the Pager.
pub trait SettingsStore: std::fmt::Debug + Send + Sync {
    /// The stored text, or `None` when nothing is stored yet. [`load`] names the place in an
    /// error.
    ///
    /// # Errors
    /// The store's own, when it holds text it cannot give.
    fn load(&self) -> std::io::Result<Option<String>>;
    /// Replace the stored text. `secret` says it holds an API key, so the store keeps it from other
    /// users.
    ///
    /// # Errors
    /// The step that failed and why, since a save can take several.
    fn save(&self, text: &str, secret: bool) -> std::io::Result<()>;
    /// What a notice calls this store: a path on a desktop.
    fn place(&self) -> String;
}

/// The settings `store` holds, or [`Config::default`] when it holds nothing yet.
///
/// # Errors
/// A store that cannot be read, or text [`parse`] refuses, each naming the store's place.
pub fn load(store: &dyn SettingsStore) -> Result<Config, SettingsError> {
    let text = match store.load() {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(Config::default()),
        Err(source) => return Err(SettingsError::Read { place: store.place(), source }),
    };
    parse(&text).map_err(|error| match error {
        ParseError::Malformed(source) => SettingsError::Parse { place: store.place(), source },
        ParseError::Invalid(source) => SettingsError::Invalid { place: store.place(), source },
    })
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::{Config, TomlError, mask_key};

    #[test]
    fn mask_key_returns_empty_when_key_is_empty() {
        assert_eq!(mask_key(""), "");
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

    /// What [`TomlError`] says of `T` refusing `text`.
    fn refusal<T: for<'de> Deserialize<'de>>(text: &str) -> String {
        let Err(error) = toml::from_str::<T>(text) else { panic!("{text} parsed") };
        TomlError::new(&error, text).to_string()
    }

    #[test]
    fn toml_error_names_no_field_when_name_holds_its_tail() {
        // A name that holds serde's own tail must not leave its start behind.
        let said = refusal::<Config>("\"AIDc0ffee`, expected `x\" = 1\n");
        assert!(!said.contains("AIDc0ffee"), "{said}");
        assert!(
            said.starts_with("line 1, column 1: unknown field, expected one of `excluded-ssids`"),
            "{said}"
        );
    }

    #[test]
    fn toml_error_names_no_field_when_table_has_no_fields() {
        #[derive(Debug, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Empty {}

        let said = refusal::<Empty>("AIDc0ffee = 1\n");
        assert_eq!(said, "line 1, column 1: unknown field, there are no fields");
    }
}
