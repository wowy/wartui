//! The bonds this host holds, in a JSON file of its own: one entry per device address.
//!
//! The file holds each device's long term key, so it is the link's secret. It is written whole to a
//! scratch file created with mode 0600 and renamed over the old one, so a power cut leaves one or
//! the other, never a part. A file found with a looser mode is tightened when it is opened.
//!
//! **No key reaches a log.** TrouBLE's `BondInformation`, `LongTermKey` and `IdentityResolvingKey`
//! print their secrets in both `Debug` and `Display`. They are held here in [`Bond`], whose `Debug`
//! names the type alone, and nothing formats theirs. A file that does not read as bonds is warned
//! of without its contents: serde's own words can quote a value.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use trouble_host::BondInformation;

/// One device's bond. Its `Debug` shows no key.
#[derive(Clone, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Bond(pub(crate) BondInformation);

impl fmt::Debug for Bond {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bond").finish_non_exhaustive()
    }
}

type Bonds = BTreeMap<String, Bond>;

/// The bonds this host holds, each under its device's address as `AA:BB:CC:DD:EE:FF`. Clones share
/// one store.
#[derive(Debug, Clone)]
pub struct BondStore {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    /// `None` keeps the bonds in memory alone.
    path: Option<PathBuf>,
    bonds: Mutex<Bonds>,
}

impl BondStore {
    /// The bonds in the file at `path`. A missing file holds none, and neither does one that
    /// cannot be read: pairing again replaces it.
    #[must_use]
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let bonds = read(&path);
        Self::new(Some(path), bonds)
    }

    /// A store that keeps its bonds in memory alone, for a test.
    #[must_use]
    pub fn in_memory() -> Self {
        Self::new(None, Bonds::new())
    }

    fn new(path: Option<PathBuf>, bonds: Bonds) -> Self {
        Self { inner: Arc::new(Inner { path, bonds: Mutex::new(bonds) }) }
    }

    /// The bond held for `peer`.
    #[must_use]
    pub fn get(&self, peer: &str) -> Option<Bond> {
        self.lock().get(peer).cloned()
    }

    /// The address of every device bonded, in order.
    #[must_use]
    pub fn peers(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }

    /// Keep `bond` for `peer`, over any held.
    ///
    /// # Errors
    /// The file could not be written. The store is then as it was.
    pub fn insert(&self, peer: &str, bond: Bond) -> io::Result<()> {
        self.change(|bonds| {
            bonds.insert(peer.to_owned(), bond);
        })
    }

    /// Forget `peer`'s bond.
    ///
    /// # Errors
    /// The file could not be written. The store is then as it was.
    pub fn remove(&self, peer: &str) -> io::Result<()> {
        self.change(|bonds| {
            bonds.remove(peer);
        })
    }

    fn change(&self, change: impl FnOnce(&mut Bonds)) -> io::Result<()> {
        let mut held = self.lock();
        let mut bonds = held.clone();
        change(&mut bonds);
        if bonds != *held {
            if let Some(path) = &self.inner.path {
                write(path, &bonds)?;
            }
            *held = bonds;
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Bonds> {
        // Each change is one assignment, so a panic elsewhere leaves nothing torn.
        self.inner.bonds.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn read(path: &Path) -> Bonds {
    if let Err(error) = tighten(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(path = %path.display(), %error, "other users may read the Bluetooth bonds");
    }
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Bonds::new(),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "the Bluetooth bonds could not be read");
            return Bonds::new();
        }
    };
    serde_json::from_slice(&text).unwrap_or_else(|error| {
        // Where, and not what: serde's message can quote the value it refused.
        let (line, column) = (error.line(), error.column());
        let path = path.display();
        tracing::warn!(%path, line, column, "the Bluetooth bonds file is not valid");
        Bonds::new()
    })
}

fn write(path: &Path, bonds: &Bonds) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut scratch = path.as_os_str().to_owned();
    scratch.push(".tmp");
    let scratch = PathBuf::from(scratch);
    // One a killed process left would keep its own mode.
    match fs::remove_file(&scratch) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = create_private(&scratch)?;
    let written = serde_json::to_vec_pretty(bonds)
        .map_err(io::Error::from)
        .and_then(|text| file.write_all(&text))
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&scratch, path));
    if written.is_err() {
        let _ = fs::remove_file(&scratch);
    }
    written
}

/// Take `path` from every user but its owner.
#[cfg(unix)]
fn tighten(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    if fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn tighten(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// A new file only its owner can read, from before it holds anything.
fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
mod tests {
    use std::sync::{OnceLock, PoisonError};
    use std::thread;

    use tracing::Dispatch;
    use tracing::subscriber::NoSubscriber;
    use trouble_host::connection::SecurityLevel;
    use trouble_host::{Identity, IdentityResolvingKey, LongTermKey};

    use super::*;
    use crate::advert;

    const PEER: &str = "C2:00:5E:10:57:84";
    const OTHER: &str = "C2:00:5E:10:57:85";
    /// Past what a JSON number holds as a float, so a round trip through one shows.
    const KEY: u128 = 0x0123_4567_89AB_CDEF_0123_4567_89AB_CDEF;
    const IRK: u128 = 0xFEDC_BA98_7654_3210_FEDC_BA98_7654_3210;

    /// A dispatcher that wants no line, registered once and never dropped, so a thread with no
    /// subscriber cannot have tracing cache a line as unwanted. `wartui-bridge`'s `log_capture`
    /// says why.
    static ANCHOR: OnceLock<Dispatch> = OnceLock::new();

    fn bond(peer: &str, key: u128) -> Bond {
        let addr = advert::address(&advert::peer(peer).unwrap());
        let identity = Identity { addr, irk: IdentityResolvingKey::new(IRK) };
        Bond(BondInformation::new(identity, LongTermKey::new(key), SecurityLevel::Encrypted, true))
    }

    /// Every way a log could write one of the two keys.
    fn assert_shows_no_key(text: &str) {
        for key in [KEY, IRK] {
            let hex = format!("{key:032x}");
            for form in [key.to_string(), hex.clone(), hex.to_uppercase()] {
                assert!(!text.contains(&form), "a key in {text}");
            }
        }
    }

    #[test]
    fn bonds_come_back_when_the_file_is_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("bonds.json");
        let store = BondStore::open(&path);
        assert_eq!(store.peers(), Vec::<String>::new());
        store.insert(PEER, bond(PEER, KEY)).unwrap();
        store.insert(OTHER, bond(OTHER, 7)).unwrap();

        let again = BondStore::open(&path);
        assert_eq!(again.peers(), [PEER, OTHER]);
        assert!(again.get(PEER) == Some(bond(PEER, KEY)));

        again.insert(PEER, bond(PEER, 8)).unwrap();
        again.remove(OTHER).unwrap();
        let last = BondStore::open(&path);
        assert_eq!(last.peers(), [PEER]);
        assert!(last.get(PEER) == Some(bond(PEER, 8)));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "a file left behind");
    }

    #[cfg(unix)]
    #[test]
    fn bonds_file_is_the_owners_alone_when_it_was_looser() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bonds.json");
        let scratch = dir.path().join("bonds.json.tmp");
        for file in [&path, &scratch] {
            fs::write(file, "{}").unwrap();
            fs::set_permissions(file, fs::Permissions::from_mode(0o644)).unwrap();
        }
        let mode = || fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let store = BondStore::open(&path);
        assert_eq!(mode(), 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        store.insert(PEER, bond(PEER, KEY)).unwrap();
        assert_eq!(mode(), 0o600);
    }

    #[test]
    fn bonds_are_unchanged_when_the_file_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("file");
        fs::write(&blocked, "").unwrap();
        let store = BondStore::open(blocked.join("bonds.json"));
        assert!(store.insert(PEER, bond(PEER, KEY)).is_err());
        assert_eq!(store.peers(), Vec::<String>::new());
    }

    #[test]
    fn bonds_read_as_none_and_warn_without_a_key_when_the_file_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bonds.json");
        BondStore::open(&path).insert(PEER, bond(PEER, KEY)).unwrap();
        // The keys where a string belongs, which serde's own words would quote.
        let text = fs::read_to_string(&path).unwrap();
        let text = text.replace("\"Encrypted\"", &format!("\"{KEY:032x}\""));
        fs::write(&path, &text).unwrap();
        let quoted = serde_json::from_str::<Bonds>(&text).unwrap_err().to_string();
        assert!(quoted.contains(&format!("{KEY:032x}")), "the case proves nothing: {quoted}");

        ANCHOR.get_or_init(|| Dispatch::new(NoSubscriber::default()));
        let log = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt().with_writer({
            let log = Arc::clone(&log);
            move || Log(Arc::clone(&log))
        });
        let store = tracing::subscriber::with_default(subscriber.finish(), || {
            // A thread with no subscriber reaches the warning first. Without the anchor, tracing
            // caches it as unwanted for this thread too.
            let uncaptured = path.clone();
            thread::spawn(move || BondStore::open(uncaptured)).join().unwrap();
            BondStore::open(&path)
        });
        assert_eq!(store.peers(), Vec::<String>::new());
        let log = log.lock().unwrap_or_else(PoisonError::into_inner);
        let log = String::from_utf8_lossy(&log);
        assert!(log.contains("not valid"), "no warning in {log}");
        assert_shows_no_key(&log);

        store.insert(PEER, bond(PEER, KEY)).unwrap();
        assert_eq!(BondStore::open(&path).peers(), [PEER]);
    }

    #[test]
    fn bond_shows_no_key_when_formatted() {
        let store = BondStore::in_memory();
        store.insert(PEER, bond(PEER, KEY)).unwrap();
        assert_shows_no_key(&format!("{:?} {:#?} {:?}", store, store, store.get(PEER)));
    }

    struct Log(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}
