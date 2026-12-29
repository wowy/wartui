//! The engine's deduplication of a host source's sightings, one table per source.
//!
//! A platform's scanner reports an access point at each scan and an advertiser at each
//! advertisement, where a node reports only what its ring lets through. The host applies the
//! node's rule (`wartui_proto::dedup` `//!`), so every source's rows mean the same thing:
//! [`HOST_DEDUP_ADDRESSES`] addresses, an entry that expires [`HOST_DEDUP_REFRESH`] after its
//! address was last recorded, a sighting its kind's margin stronger than any recorded kept at once,
//! and the oldest-inserted entry evicted. Wi-Fi and Bluetooth take the node's margins, and a cell,
//! which no node hears, has its own ([`HOST_DEDUP_GAIN_CELL_DB`]).
//!
//! The host also keeps two sightings the node's rule would suppress (`docs/sources.md` §
//! "Deduplication"): a placed one when none recorded in the window was, since the export writes a
//! network only from a placed sighting, and one carrying a name none recorded had, since the export
//! fills a winner's blank column from the window's other rows.
//!
//! **This is a table of its own, not the node's `MacRing`.** The ring holds an address, a time and
//! a signal per entry, and none of the placement or names the host's two extra rules read. It is
//! also compiled into every node image, so widening it would move what a node builds from. The
//! Wi-Fi and Bluetooth margins are read from `wartui_proto::dedup`, so the two rules cannot drift
//! apart there.
//!
//! **A key is an address or a cell's whole identity** ([`Key`]). A cell has no address, and one
//! cell ID can be used by another network, area or technology.
//!
//! The table runs in `std` with a hash index, on the engine's monotonic `Now`, so it tests against
//! an invented clock.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use wartui_proto::mac::Mac;

use crate::cell::CellId;

/// How many addresses or cells a host source's table holds, as the node's design gives
/// (`docs/sources.md` § "Deduplication").
pub const HOST_DEDUP_ADDRESSES: usize = 1024;

/// How long after an address was last recorded its next sighting is recorded whatever it carries.
pub const HOST_DEDUP_REFRESH: Duration = Duration::from_secs(60);

/// How much stronger a cell's sighting is than any recorded in its window to be recorded at once,
/// in dB. No node hears a cell, so the node's rule has none for one.
///
/// A signal is stored in whole dBm, so 1 dB records every sighting stronger than the window's best,
/// and a cell whose sightings are all placed is exported from where it was heard strongest. A
/// margin of M dB can export it from a sighting up to M - 1 dB weaker, and 0 dB adds only repeats at
/// the same strength. On a bench of two parked phones 1 dB cost about one extra row a minute. No
/// drive measured it (`docs/sources.md` § "Deduplication").
pub const HOST_DEDUP_GAIN_CELL_DB: i8 = 1;

/// How many names an entry keeps. One a full entry lacks is no reason to record: an advertiser
/// cycling names would otherwise be recorded at every advertisement.
pub const HOST_DEDUP_NAMES: usize = 8;

/// What a table suppresses repeats of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Key {
    /// An access point's or an advertiser's address.
    Address(Mac),
    /// A cell, by its whole identity.
    Cell(CellId),
}

/// Something a sighting names its network or advertiser by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Name {
    /// A non-empty SSID, or a Bluetooth advertiser's non-empty name.
    Ssid(Vec<u8>),
    /// A roaming consortium element's body.
    Rcoi(Vec<u8>),
    /// A Bluetooth SIG company identifier.
    Mfgr(u16),
}

#[derive(Debug)]
struct Entry {
    key: Key,
    /// When this key was last recorded.
    at: Instant,
    /// The strongest signal recorded since the window opened.
    best_rssi: i16,
    /// Whether a sighting recorded in the window was placed.
    placed: bool,
    /// The names the window's recorded sightings carried, up to [`HOST_DEDUP_NAMES`].
    names: Vec<Name>,
}

impl Entry {
    fn new(key: Key, rssi: i16, placed: bool, names: &[Name], at: Instant) -> Self {
        let mut entry = Self { key, at, best_rssi: rssi, placed, names: Vec::new() };
        entry.add_names(names);
        entry
    }

    fn add_names(&mut self, names: &[Name]) {
        for name in names {
            if self.names.len() < HOST_DEDUP_NAMES && !self.names.contains(name) {
                self.names.push(name.clone());
            }
        }
    }

    /// Whether `names` holds one this entry lacks and has room for.
    fn lacks_any(&self, names: &[Name]) -> bool {
        self.names.len() < HOST_DEDUP_NAMES && names.iter().any(|name| !self.names.contains(name))
    }
}

/// One host source's table of recorded addresses or cells.
#[derive(Debug, Default)]
pub(super) struct HostDedup {
    entries: Vec<Entry>,
    /// The oldest-inserted entry, which the next insert overwrites once the table is full.
    cursor: usize,
    /// Where each held key sits in `entries`.
    index: HashMap<Key, usize>,
}

impl HostDedup {
    /// Whether a sighting of `key` at `rssi`, carrying `names` and `placed` or not, is recorded at
    /// `now`, noting it if so. `gain_db` is the margin for its kind.
    pub(super) fn offer(
        &mut self,
        key: Key,
        rssi: i16,
        gain_db: i16,
        names: &[Name],
        placed: bool,
        now: Instant,
    ) -> bool {
        let Some(&i) = self.index.get(&key) else {
            self.insert(Entry::new(key, rssi, placed, names, now));
            return true;
        };
        let entry = &mut self.entries[i];
        if now.saturating_duration_since(entry.at) >= HOST_DEDUP_REFRESH {
            // A new window: the host may have moved since. The entry keeps its place in the
            // eviction order.
            *entry = Entry::new(key, rssi, placed, names, now);
            return true;
        }
        let stronger = rssi >= entry.best_rssi.saturating_add(gain_db);
        let newly_placed = placed && !entry.placed;
        if !(stronger || newly_placed || entry.lacks_any(names)) {
            return false;
        }
        entry.at = now;
        entry.best_rssi = entry.best_rssi.max(rssi);
        entry.placed |= placed;
        entry.add_names(names);
        true
    }

    /// Forget every key, so each is recorded at its next sighting.
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
        self.cursor = 0;
    }

    /// How many keys are held.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    fn insert(&mut self, entry: Entry) {
        let key = entry.key;
        if self.entries.len() < HOST_DEDUP_ADDRESSES {
            self.entries.push(entry);
        } else {
            // Unindex the evicted key first, or its slot would go on naming the newcomer.
            self.index.remove(&self.entries[self.cursor].key);
            self.entries[self.cursor] = entry;
        }
        self.index.insert(key, self.cursor);
        self.cursor = (self.cursor + 1) % HOST_DEDUP_ADDRESSES;
    }
}
