//! `pineapd`'s `encryption` bitmask read as the node's `AuthMode` tokens.
//!
//! **The bits are read, never `encryption_str`.** The API's string names only the protocol
//! (`WPA2`), and a store keeps the node's tokens, never a platform's own string
//! (`docs/sources.md` § "Kinds of sighting"). Hak5 documents only the protocol bits, so the AKM
//! bits are the ones observed against `pineapd`'s query client on eight values
//! (`docs/pager-findings.md` § "What a result carries"). An AKM whose bit has not been observed
//! is `[UNDEFINED]`. That covers OWE, which the node gives `[UNDEFINED]` too, and FT,
//! SAE-EXT-KEY, the SHA-384 AKMs and Suite B, which the node reads onto rungs. So a network that
//! names only one of those reads `[UNDEFINED]` here until #807 observes their bits.
//!
//! The ladder runs in the node's order (`wartui_proto::beacon`'s `classify`): SAE first, then
//! 802.1X, then PSK, then WEP.

use wartui_proto::bus::Security;

/// WEP. From the query client's help.
pub const WEP: u64 = 1 << 1;

/// WPA, the legacy element. From the query client's help.
pub const WPA: u64 = 1 << 2;

/// WPA2, the RSN element. From the query client's help.
pub const WPA2: u64 = 1 << 3;

/// WPA3. From the query client's help.
pub const WPA3: u64 = 1 << 4;

/// The 802.1X AKM. Observed on `[WPA2-802.1X-CCMP128]`.
pub const AKM_8021X: u64 = 1 << 33;

/// The PSK AKM. Observed on `[WPA2-PSK-CCMP128]`.
pub const AKM_PSK: u64 = 1 << 34;

/// The 802.1X-SHA256 AKM. Observed on `[WPA2-802.1X_SHA256-CCMP128]`.
pub const AKM_8021X_SHA256: u64 = 1 << 37;

/// The SAE AKM. Observed on `[WPA3-SAE-CCMP128]`.
pub const AKM_SAE: u64 = 1 << 41;

/// The node's token for `bits`, heard on 6 GHz when `six_ghz`.
///
/// No bits is open, except on 6 GHz, which admits no open network: there it is a BSSID whose
/// security `pineapd` did not read, so it is `[UNDEFINED]`.
#[must_use]
pub fn security(bits: u64, six_ghz: bool) -> Security {
    let has = |bit: u64| bits & bit != 0;
    if bits == 0 {
        return if six_ghz { Security::Undefined } else { Security::Open };
    }
    if has(AKM_SAE) {
        return if has(AKM_PSK) { Security::Wpa2Wpa3Psk } else { Security::Wpa3Psk };
    }
    if has(AKM_8021X) || has(AKM_8021X_SHA256) {
        return Security::Wpa2Enterprise;
    }
    if has(AKM_PSK) {
        return match (has(WPA), has(WPA2) || has(WPA3)) {
            (true, true) => Security::WpaWpa2Psk,
            (false, true) => Security::Wpa2Psk,
            (true, false) => Security::WpaPsk,
            (false, false) => Security::Undefined,
        };
    }
    if has(WEP) && !has(WPA) && !has(WPA2) && !has(WPA3) {
        return Security::Wep;
    }
    Security::Undefined
}
