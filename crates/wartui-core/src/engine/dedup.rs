//! The engine's deduplication of a host source's sightings, one table per source.
//!
//! A platform's scanner reports an access point at each scan and an advertiser at each
//! advertisement, where a node reports only what its ring lets through. The host applies the
//! node's rule (`wartui_proto::dedup` `//!`), so every source's rows mean the same thing:
//! [`HOST_DEDUP_ADDRESSES`] addresses, an entry that expires [`HOST_DEDUP_REFRESH`] after its
//! address was last recorded, a sighting the node's margin stronger than any recorded kept at once,
//! and the oldest-inserted entry evicted.
//!
//! The host also keeps two sightings the node's rule would suppress (`docs/sources.md` §
//! "Deduplication"): a placed one when none recorded in the window was, since the export writes a
//! network only from a placed sighting, and one carrying a name none recorded had, since the export
//! fills a winner's blank column from the window's other rows.
//!
//! **This is a table of its own, not the node's `MacRing`.** The ring holds an address, a time and
//! a signal per entry, and none of the placement or names the host's two extra rules read. It is
//! also compiled into every node image, so widening it would move what a node builds from. The
//! node's margins are read from `wartui_proto::dedup`, so the two rules cannot drift apart there.
//!
//! The table runs in `std` with a hash index, on the engine's monotonic `Now`, so it tests against
//! an invented clock.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use wartui_proto::mac::Mac;

/// How many addresses a host source's table holds, as the node's design gives
/// (`docs/sources.md` § "Deduplication").
pub const HOST_DEDUP_ADDRESSES: usize = 1024;

/// How long after an address was last recorded its next sighting is recorded whatever it carries.
pub const HOST_DEDUP_REFRESH: Duration = Duration::from_secs(60);

/// How many names an entry keeps. One a full entry lacks is no reason to record: an advertiser
/// cycling names would otherwise be recorded at every advertisement.
pub const HOST_DEDUP_NAMES: usize = 8;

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
    mac: Mac,
    /// When this address was last recorded.
    at: Instant,
    /// The strongest signal recorded since the window opened.
    best_rssi: i16,
    /// Whether a sighting recorded in the window was placed.
    placed: bool,
    /// The names the window's recorded sightings carried, up to [`HOST_DEDUP_NAMES`].
    names: Vec<Name>,
}

impl Entry {
    fn new(mac: Mac, rssi: i16, placed: bool, names: &[Name], at: Instant) -> Self {
        let mut entry = Self { mac, at, best_rssi: rssi, placed, names: Vec::new() };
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

/// One host source's table of recorded addresses.
#[derive(Debug, Default)]
pub(super) struct HostDedup {
    entries: Vec<Entry>,
    /// The oldest-inserted entry, which the next insert overwrites once the table is full.
    cursor: usize,
    /// Where each held address sits in `entries`.
    index: HashMap<Mac, usize>,
}

impl HostDedup {
    /// Whether a sighting of `mac` at `rssi`, carrying `names` and `placed` or not, is recorded at
    /// `now`, noting it if so. `gain_db` is the node's margin for its kind.
    pub(super) fn offer(
        &mut self,
        mac: Mac,
        rssi: i16,
        gain_db: i16,
        names: &[Name],
        placed: bool,
        now: Instant,
    ) -> bool {
        let Some(&i) = self.index.get(&mac) else {
            self.insert(Entry::new(mac, rssi, placed, names, now));
            return true;
        };
        let entry = &mut self.entries[i];
        if now.saturating_duration_since(entry.at) >= HOST_DEDUP_REFRESH {
            // A new window: the host may have moved since. The entry keeps its place in the
            // eviction order.
            *entry = Entry::new(mac, rssi, placed, names, now);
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

    /// Forget every address, so each is recorded at its next sighting.
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
        self.cursor = 0;
    }

    /// How many addresses are held.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    fn insert(&mut self, entry: Entry) {
        let mac = entry.mac;
        if self.entries.len() < HOST_DEDUP_ADDRESSES {
            self.entries.push(entry);
        } else {
            // Unindex the evicted address first, or its slot would go on naming the newcomer.
            self.index.remove(&self.entries[self.cursor].mac);
            self.entries[self.cursor] = entry;
        }
        self.index.insert(mac, self.cursor);
        self.cursor = (self.cursor + 1) % HOST_DEDUP_ADDRESSES;
    }
}
