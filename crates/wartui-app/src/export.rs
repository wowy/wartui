//! A capture written out as gzipped WiGLE CSV files, and what a report calls its nodes.
//!
//! **The capture is opened read-only**, so an export runs against a finished capture or one still
//! being written.
//!
//! **An export is the files a site takes by hand.** It is built by [`build_parts`], as an upload's
//! bodies are: gzip, and split past [`PART_CSV`] of CSV at sighting ids, so every file fits both
//! WDGWars' and WiGLE's limits and part `n` holds what a separate export of its id range would.
//!
//! **Names follow [`out_paths`].** `.gz` is added to a name that lacks it, and a split puts `-{n}`
//! before `.csv.gz`, else before `.gz`: `tonight.csv` is written as `tonight.csv.gz`, or as
//! `tonight-1.csv.gz`, `tonight-2.csv.gz`.
//!
//! **Every file is published, or none.** Each part is built beside the file it becomes, as
//! `{file}.{pid}-{n}.part`, where `n` counts the process's exports, so no two exports, in one
//! process or two, share a name. The attempt being written is the single file's
//! `{file}.{pid}-{n}.build.part`. Only once every part is built does any take its name, a link or a
//! rename within one directory. A failure removes every name this export already gave, and the
//! parts are removed when they drop, so neither a failure nor a refusal leaves a partial export. A
//! killed export leaves only its `.part` files, in view for the operator to see and remove; no
//! list or export reads them.
//!
//! **A name the front end chose is never written over** ([`OutName::Chosen`]): the operator did not
//! pick it, and the file it would replace may be the one already uploaded. A file at the single
//! name or the first split name is refused before the capture is read, so a long drive is not
//! exported for nothing, and a name taken by the time the parts are published is refused too. The
//! first check runs before anyone knows whether the export splits, so a file at either name
//! refuses an export that would not have used it. A name the operator gave ([`OutName::Named`]) is
//! replaced. A replaced export that split differently leaves the earlier export's other files in
//! place.
//!
//! **No name is ever the capture's** ([`ExportError::IsCapture`]), under either rule. A name the
//! operator gave is renamed over, so `--db drive.csv.gz --out drive.csv.gz` would replace the
//! store with its own export, and `--db drive-2.csv.gz --out drive.csv.gz` with a split's second
//! part. The capture is the one thing here that cannot be taken again. The single name is checked
//! before the capture is read, and every name before any part takes one. Paths are compared
//! canonicalized, so a link to the capture counts as the capture.
//!
//! [`NodeNames`] are data: each slot's label, and the board it held last.

pub mod parts;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use wartui_core::analyze::slot_boards;
use wartui_core::export::{ExportFilter, ExportSummary};
use wartui_core::store::{Connection, StoreError, open_readonly};
use wartui_proto::bus::{NodeBoard, Slot};
use wartui_proto::mac::{self, Mac};

pub use parts::{Built, Counted, PART_CSV, PartsError, build_parts};

/// Whose name the export is written under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutName {
    /// The operator's: a file there is replaced.
    Named,
    /// The front end's own: a file there is refused.
    Chosen,
}

/// What an export wrote, and what its report calls the capture's nodes.
#[derive(Debug, Clone)]
pub struct Exported {
    /// What the export wrote and what the capture held, every file's.
    pub summary: ExportSummary,
    /// The capture's nodes, named.
    pub names: NodeNames,
    /// The files written, in id order. Empty for a summary that is not an export's, such as an
    /// upload's.
    pub files: Vec<PathBuf>,
}

/// Why an export wrote nothing.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The capture could not be opened.
    #[error("opening the capture")]
    Open(#[source] StoreError),
    /// A file is already at a name the front end chose: this one.
    #[error("{} exists", .0.display())]
    Exists(PathBuf),
    /// One of the export's names is the capture itself: this one.
    #[error("{} is the capture itself", .0.display())]
    IsCapture(PathBuf),
    /// A file could not be created, written, finished or given its name.
    #[error("creating the export's file")]
    Create(#[source] io::Error),
    /// The export's own failure: reading the capture or writing a row.
    #[error(transparent)]
    Export(wartui_core::export::ExportError),
}

impl From<PartsError> for ExportError {
    fn from(error: PartsError) -> Self {
        match error {
            PartsError::Export(error) => Self::Export(error),
            PartsError::Write(error) => Self::Create(error),
        }
    }
}

/// Write the capture at `db` to `out` as gzipped WiGLE CSV files of the rows `filter` asks for,
/// stamped with `app_version`, under the names [`out_paths`] gives and the rules [`OutName`]
/// gives `name`.
///
/// # Errors
/// The step that failed. No file of this export is left at any of its names.
pub fn wigle_csv(
    db: &Path,
    out: &Path,
    name: OutName,
    filter: &ExportFilter,
    app_version: &str,
) -> Result<Exported, ExportError> {
    wigle_csv_capped(db, out, name, filter, app_version, PART_CSV)
}

/// [`wigle_csv`], each file at most `cap` bytes of CSV.
fn wigle_csv_capped(
    db: &Path,
    out: &Path,
    name: OutName,
    filter: &ExportFilter,
    app_version: &str,
    cap: u64,
) -> Result<Exported, ExportError> {
    let single = out_file(out, None).map_err(ExportError::Create)?;
    if is_the_capture(&single, db) {
        return Err(ExportError::IsCapture(single));
    }
    if name == OutName::Chosen {
        let first = out_file(out, Some(1)).map_err(ExportError::Create)?;
        if let Some(taken) = [single.clone(), first].into_iter().find(|path| exists(path)) {
            return Err(ExportError::Exists(taken));
        }
    }
    let conn = open_readonly(db).map_err(ExportError::Open)?;
    let names = NodeNames::of(&conn);
    let (scratch, temp) = temporary(&single);
    let parts = build_parts(&conn, filter, cap, &scratch, temp, app_version)?;
    let files = out_paths(out, parts.len()).map_err(ExportError::Create)?;
    publish_all(&parts, &files, name, db)?;
    let mut summary = ExportSummary::default();
    for part in &parts {
        summary.absorb(part.summary());
    }
    // Dropping the parts removes what a link left behind.
    Ok(Exported { summary, names, files })
}

/// The files an export to `out` of `parts` files is written to: `out` with `.gz` added when its
/// name does not end in `.gz`, or, split, each with `-{n}` put before `.csv.gz`, else before `.gz`.
///
/// # Errors
/// When `out` names no file.
pub fn out_paths(out: &Path, parts: usize) -> io::Result<Vec<PathBuf>> {
    if parts == 1 {
        return out_file(out, None).map(|single| vec![single]);
    }
    (1..=parts).map(|n| out_file(out, Some(n))).collect()
}

/// [`out_paths`]' file for an export that fits one, or for part `n` of a split.
fn out_file(out: &Path, n: Option<usize>) -> io::Result<PathBuf> {
    let name = out.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "the export's path names no file")
    })?;
    let mut single = name.to_owned();
    if !Path::new(name).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gz")) {
        single.push(".gz");
    }
    let Some(n) = n else { return Ok(out.with_file_name(single)) };
    let single = Path::new(&single);
    let gz = single.extension().unwrap_or_default();
    let inner = Path::new(single.file_stem().unwrap_or_default());
    let (base, csv) = match inner.extension() {
        Some(csv) if csv.eq_ignore_ascii_case("csv") => {
            (inner.file_stem().unwrap_or_default(), Some(csv))
        }
        _ => (inner.as_os_str(), None),
    };
    let mut file = base.to_owned();
    file.push(format!("-{n}"));
    for ext in csv.into_iter().chain([gz]) {
        file.push(".");
        file.push(ext);
    }
    Ok(out.with_file_name(file))
}

/// The names an export whose single file is `single` builds under, beside it: the attempt being
/// written, and each built part's, `{file}.{pid}-{n}.part` for the file `file` it becomes.
fn temporary(single: &Path) -> (PathBuf, impl Fn(Option<usize>) -> PathBuf) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let tag = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let beside = move |file: &Path, suffix: &str| {
        let mut name = OsString::from(file.file_name().unwrap_or_default());
        name.push(format!(".{tag}{suffix}"));
        file.with_file_name(name)
    };
    let scratch = beside(single, ".build.part");
    let single = single.to_owned();
    // `single` names a file, so `out_file` cannot fail on it.
    let temp = move |n| beside(&out_file(&single, n).unwrap_or_else(|_| single.clone()), ".part");
    (scratch, temp)
}

/// Give each of `parts` its name in `files`, in order, as `name` says: a link that refuses a name
/// taken, or a rename over it. Refused before any part takes a name when one of `files` is the
/// capture at `db`. A failure removes the names already given.
fn publish_all(
    parts: &[Built],
    files: &[PathBuf],
    name: OutName,
    db: &Path,
) -> Result<(), ExportError> {
    if let Some(capture) = files.iter().find(|file| is_the_capture(file, db)) {
        return Err(ExportError::IsCapture(capture.clone()));
    }
    for (at, (part, file)) in parts.iter().zip(files).enumerate() {
        let published = match name {
            OutName::Chosen => publish(part.path(), file),
            OutName::Named => std::fs::rename(part.path(), file).map_err(ExportError::Create),
        };
        if let Err(error) = published {
            for file in &files[..at] {
                let _ = std::fs::remove_file(file);
            }
            return Err(error);
        }
    }
    Ok(())
}

/// Give the finished `part` the name `out`, unless a file is there.
///
/// A hard link refuses a name that exists, so nothing between the first check and here is written
/// over. Some filesystems and sandboxes refuse hard links, Android's app storage among them; there
/// the name is checked again and the part renamed, and only the gap between that check and the
/// rename is unguarded.
fn publish(part: &Path, out: &Path) -> Result<(), ExportError> {
    match std::fs::hard_link(part, out) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(ExportError::Exists(out.to_owned()))
        }
        Err(_) if exists(out) => Err(ExportError::Exists(out.to_owned())),
        Err(_) => std::fs::rename(part, out).map_err(ExportError::Create),
    }
}

/// Whether `path` names the capture at `db`. A path that does not exist cannot be it, which is
/// the ordinary case and is what a failed canonicalize means.
fn is_the_capture(path: &Path, db: &Path) -> bool {
    match (path.canonicalize(), db.canonicalize()) {
        (Ok(path), Ok(db)) => path == db,
        _ => false,
    }
}

/// Whether anything is at `path`, a dangling link included.
fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// What the operator calls a node: its slot's label, which is on the carrier for them to see, or
/// the tail of its address for a node with no slot, which has nothing else to go by.
#[must_use]
pub fn node_name(board: NodeBoard, slot: Option<Slot>, mac: &Mac) -> String {
    slot.map_or_else(|| mac::short(mac).to_string(), |slot| board.label(slot).to_string())
}

/// What a capture's reports call its nodes: each slot's label on the capture's board, the name
/// [`node_name`] gives a node with a slot, so every section of a report names a node alike. A
/// report lists one row per slot, in slot order.
#[derive(Debug, Clone)]
pub struct NodeNames {
    board: NodeBoard,
    /// The board each slot held last (`wartui_core::analyze::slot_boards`).
    boards: BTreeMap<Slot, Mac>,
}

impl NodeNames {
    /// Names for the slots on `board`, with the board `boards` says each held last. A slot
    /// missing from it has no board, and still its label.
    #[must_use]
    pub fn new(board: NodeBoard, boards: &BTreeMap<Slot, Mac>) -> Self {
        Self { board, boards: boards.clone() }
    }

    /// Names for a capture whose board is unknown: every slot goes by its bus name.
    #[must_use]
    pub fn by_bus_name() -> Self {
        Self::new(NodeBoard::NoCarrier, &BTreeMap::new())
    }

    /// Names for the slots of the capture `conn` holds. A capture whose board cannot be read
    /// names every slot by its bus name: the names only label a summary, so they never fail the
    /// export or upload it describes.
    #[must_use]
    pub fn of(conn: &Connection) -> Self {
        match slot_boards(conn) {
            Ok((board, boards)) => Self::new(board, &boards),
            Err(error) => {
                tracing::warn!(%error, "cannot read the capture's node boards; naming slots by bus name");
                Self::by_bus_name()
            }
        }
    }

    /// What the reports call the node in `slot`: its label, `N2` on a carrier.
    #[must_use]
    pub fn name(&self, slot: Slot) -> String {
        self.board.label(slot).to_string()
    }

    /// The board `slot` held last, or `None` when none heartbeated from it.
    #[must_use]
    pub fn mac(&self, slot: Slot) -> Option<Mac> {
        self.boards.get(&slot).copied()
    }
}
#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::path::{Path, PathBuf};

    use flate2::read::GzDecoder;
    use wartui_core::export::ExportFilter;
    use wartui_core::record::{BridgeSeen, Heartbeat, NodeSeen, Record};
    use wartui_core::store::open_readonly;
    use wartui_proto::bus::{NodeBoard, NodeBus, Slot};
    use wartui_proto::mac::Mac;
    use wartui_proto::reset::ResetCause;

    use super::{
        ExportError, NodeNames, OutName, node_name, out_paths, wigle_csv, wigle_csv_capped,
    };
    use crate::upload::testing::{EPOCH_MS, capture, sighting};

    /// The board in the slot `upload::testing`'s sightings come from.
    const MAC: Mac = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x84];

    /// A cap that splits twenty rows into several files: the header and a few rows.
    const SMALL_CAP: u64 = 900;

    /// The slot `upload::testing`'s sightings come from, `N1` on a 14-node carrier.
    fn a1() -> Slot {
        Slot::new(0, 0).expect("A1")
    }

    /// Every sighting, one row per network.
    fn every_row() -> ExportFilter {
        ExportFilter { recapture_secs: Some(0), ..ExportFilter::default() }
    }

    /// A capture on a 14-node carrier whose node heartbeats from N1 and saw one network.
    fn slotted(dir: &Path) -> PathBuf {
        let bridge = BridgeSeen {
            mac: [0x02, 0x00, 0x5E, 0x10, 0x9D, 0x24],
            fw_version: "0.1.0".to_owned(),
            node_board: NodeBoard::Carrier14,
        };
        let beat = Heartbeat {
            node_mac: MAC,
            rx_at_ms: EPOCH_MS,
            counter: 1,
            epoch: 1,
            slot: a1(),
            wifi_refused: 0,
            ble_refused: 0,
            reset_cause: ResetCause::PowerOn,
            vdd_mv: None,
            die_temp_c: None,
            heap_free: 40_000,
            heap_used: 0,
            heap_high_water: 0,
            bus: NodeBus::default(),
            live: true,
        };
        let seen = NodeSeen {
            slot: a1(),
            mac: MAC,
            first_seen_ms: EPOCH_MS,
            last_seen_ms: EPOCH_MS,
            capabilities: "0.1.0;5g".to_owned(),
        };
        let records = vec![
            Record::Bridge(bridge),
            Record::Node(seen),
            Record::Heartbeat(beat),
            sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0)),
        ];
        capture(dir, records)
    }

    /// A capture of `count` positioned sightings, each of its own network, the `n`th
    /// `02:00:00:00:00:{n}` with sighting id `n`.
    fn many(dir: &Path, count: u8) -> PathBuf {
        let records = (1..=count)
            .map(|n| sighting([0x02, 0, 0, 0, 0, n], EPOCH_MS + i64::from(n) * 1_000, Some(37.0)))
            .collect();
        capture(dir, records)
    }

    /// A file whose export fails once the capture is opened: an empty database, which opens and
    /// holds no capture's tables.
    fn hollow(dir: &Path) -> PathBuf {
        let db = dir.join("hollow.db");
        std::fs::write(&db, "").unwrap();
        db
    }

    /// The names in `dir`, sorted.
    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// The names `dir` holds beyond `before`, SQLite's own `-wal` and `-shm` beside the capture
    /// aside.
    fn added(dir: &Path, before: &[String]) -> Vec<String> {
        entries(dir)
            .into_iter()
            .filter(|name| !before.contains(name) && !name.starts_with("wartui.db-"))
            .collect()
    }

    /// The CSV in a gzip file.
    fn gunzip(path: &Path) -> String {
        let mut csv = String::new();
        GzDecoder::new(std::fs::File::open(path).unwrap()).read_to_string(&mut csv).unwrap();
        csv
    }

    /// The CSV `filter` exports from `db`.
    fn csv_of(db: &Path, filter: &ExportFilter) -> String {
        let mut csv = Vec::new();
        wartui_core::export::wigle_csv(&open_readonly(db).unwrap(), filter, &mut csv, "0.1.0")
            .unwrap();
        String::from_utf8(csv).unwrap()
    }

    /// The rows of a CSV, past the pre-header and the column names.
    fn rows(csv: &str) -> Vec<String> {
        csv.lines().skip(2).map(str::to_owned).collect()
    }

    /// The highest sighting id in a CSV of [`many`]'s: its rows' last address octet.
    fn last_id(csv: &str) -> i64 {
        rows(csv)
            .iter()
            .map(|row| {
                let mac = row.split(',').next().unwrap();
                i64::from_str_radix(mac.rsplit(':').next().unwrap(), 16).unwrap()
            })
            .max()
            .unwrap()
    }

    #[test]
    fn export_writes_gzipped_csv_and_names_nodes_when_capture_has_slots() {
        let dir = tempfile::tempdir().unwrap();
        let db = slotted(dir.path());
        let out = dir.path().join("tonight.csv");

        let exported = wigle_csv(&db, &out, OutName::Chosen, &every_row(), "0.1.0").unwrap();

        assert_eq!(exported.summary.rows, 1);
        let node = &exported.summary.nodes[0];
        assert_eq!((node.slot, node.wifi), (a1(), 1));
        assert_eq!(exported.names.name(a1()), "N1");
        assert_eq!(exported.names.mac(a1()), Some(MAC));
        let csv = gunzip(&dir.path().join("tonight.csv.gz"));
        assert!(csv.starts_with("WigleWifi-1.6,appRelease=0.1.0,"), "{csv}");
        assert!(csv.contains("02:00:00:00:00:01"), "{csv}");
    }

    #[test]
    fn export_writes_gzipped_csv_when_capture_fits_one_part() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 3);
        let out = dir.path().join("tonight.csv");
        let before = entries(dir.path());

        let exported = wigle_csv(&db, &out, OutName::Chosen, &every_row(), "0.1.0").unwrap();

        let file = dir.path().join("tonight.csv.gz");
        assert_eq!(exported.files, std::slice::from_ref(&file));
        assert_eq!(added(dir.path(), &before), ["tonight.csv.gz"]);
        assert_eq!(gunzip(&file), csv_of(&db, &every_row()));
        assert_eq!(exported.summary.rows, 3);
    }

    #[test]
    fn export_splits_into_numbered_files_when_csv_passes_part_cap() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let out = dir.path().join("tonight.csv");
        let before = entries(dir.path());

        let exported =
            wigle_csv_capped(&db, &out, OutName::Chosen, &every_row(), "0.1.0", SMALL_CAP).unwrap();

        let n = exported.files.len();
        assert!(n > 1, "{:?}", exported.files);
        let names: Vec<String> = (1..=n).map(|n| format!("tonight-{n}.csv.gz")).collect();
        assert_eq!(added(dir.path(), &before), names);
        let files: Vec<PathBuf> = names.iter().map(|name| dir.path().join(name)).collect();
        assert_eq!(exported.files, files);
        // The summary totals the files.
        assert_eq!(exported.summary.rows, 20);
        assert_eq!(exported.summary.last_id, Some(20));
    }

    #[test]
    fn export_parts_together_hold_every_row_once_when_split() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let out = dir.path().join("tonight.csv");

        let exported =
            wigle_csv_capped(&db, &out, OutName::Named, &every_row(), "0.1.0", SMALL_CAP).unwrap();

        assert!(exported.files.len() > 1, "{:?}", exported.files);
        let mut after = 0;
        let mut held = Vec::new();
        for file in &exported.files {
            let csv = gunzip(file);
            let through = last_id(&csv);
            // What a separate export of this file's id range would write.
            let range = ExportFilter { after: Some(after), through: Some(through), ..every_row() };
            assert_eq!(csv, csv_of(&db, &range));
            held.extend(rows(&csv));
            after = through;
        }
        let mut every = rows(&csv_of(&db, &every_row()));
        held.sort();
        every.sort();
        assert_eq!(held, every);
    }

    #[test]
    fn export_refuses_file_and_leaves_it_when_chosen_name_exists() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), Vec::new());
        let out = dir.path().join("wartui-2026-09-18-14-30-07.csv.gz");
        std::fs::write(&out, "the export that was uploaded").unwrap();

        let error = wigle_csv(&db, &out, OutName::Chosen, &every_row(), "0.1.0").unwrap_err();

        assert!(matches!(&error, ExportError::Exists(path) if *path == out), "{error:?}");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "the export that was uploaded");
        assert!(!entries(dir.path()).iter().any(|name| name.ends_with(".part")));
    }

    #[test]
    fn export_refuses_when_first_split_file_exists_under_chosen_name() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 3);
        let out = dir.path().join("tonight.csv");
        let first = dir.path().join("tonight-1.csv.gz");
        std::fs::write(&first, "part of the export that was uploaded").unwrap();
        let before = entries(dir.path());

        let error = wigle_csv(&db, &out, OutName::Chosen, &every_row(), "0.1.0").unwrap_err();

        assert!(matches!(&error, ExportError::Exists(path) if *path == first), "{error:?}");
        assert!(added(dir.path(), &before).is_empty());
    }

    #[test]
    fn export_removes_published_parts_when_a_later_name_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        let out = dir.path().join("tonight.csv");
        // Past the check before the capture is read, which looks at the first two names only.
        let second = dir.path().join("tonight-2.csv.gz");
        std::fs::write(&second, "part of another export").unwrap();
        let before = entries(dir.path());

        let error = wigle_csv_capped(&db, &out, OutName::Chosen, &every_row(), "0.1.0", SMALL_CAP)
            .unwrap_err();

        assert!(matches!(&error, ExportError::Exists(path) if *path == second), "{error:?}");
        // `tonight-1.csv.gz` was published, then taken back; no part is left.
        assert!(added(dir.path(), &before).is_empty(), "{:?}", entries(dir.path()));
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "part of another export");
    }

    #[test]
    fn export_refuses_when_single_name_is_the_capture() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 3);
        let capture = dir.path().join("drive.csv.gz");
        std::fs::rename(&db, &capture).unwrap();
        let before = entries(dir.path());
        // `.` in the path, so only a canonical comparison sees the capture.
        let out = dir.path().join(".").join("drive.csv.gz");

        let error = wigle_csv(&capture, &out, OutName::Named, &every_row(), "0.1.0").unwrap_err();

        assert!(matches!(&error, ExportError::IsCapture(path) if *path == out), "{error:?}");
        assert_eq!(entries(dir.path()), before);
        assert!(csv_of(&capture, &every_row()).contains("02:00:00:00:00:03"));
    }

    #[test]
    fn export_refuses_when_a_split_name_is_the_capture() {
        let dir = tempfile::tempdir().unwrap();
        let db = many(dir.path(), 20);
        // The capture is at the name a split's second part takes.
        let capture = dir.path().join("drive-2.csv.gz");
        std::fs::rename(&db, &capture).unwrap();
        let before = entries(dir.path());
        let out = dir.path().join("drive.csv.gz");

        let error =
            wigle_csv_capped(&capture, &out, OutName::Named, &every_row(), "0.1.0", SMALL_CAP)
                .unwrap_err();

        assert!(matches!(&error, ExportError::IsCapture(path) if *path == capture), "{error:?}");
        // No part took a name or was left, and the capture still reads. Reading it left SQLite's
        // own files beside it.
        let left: Vec<String> =
            entries(dir.path()).into_iter().filter(|name| !before.contains(name)).collect();
        assert!(
            left.iter().all(|name| name.ends_with("-wal") || name.ends_with("-shm")),
            "{left:?}"
        );
        assert!(csv_of(&capture, &every_row()).contains("02:00:00:00:00:14"));
    }

    #[test]
    fn export_replaces_file_when_name_is_the_operators() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), Vec::new());
        let out = dir.path().join("tonight.csv.gz");
        std::fs::write(&out, "an export of the capture before").unwrap();

        wigle_csv(&db, &out, OutName::Named, &every_row(), "0.1.0").unwrap();

        assert!(gunzip(&out).starts_with("WigleWifi-1.6,"));
    }

    #[test]
    fn export_leaves_no_file_when_export_under_chosen_name_fails() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("wartui-2026-09-18-14-30-07.csv");

        let error = wigle_csv(&hollow(dir.path()), &out, OutName::Chosen, &every_row(), "0.1.0")
            .unwrap_err();

        assert!(matches!(error, ExportError::Export(_)), "{error:?}");
        // Nothing left under the name or beside it, so the retry that fixes the fault is not
        // refused by what the fault left behind.
        assert_eq!(entries(dir.path()), ["hollow.db"]);
    }

    #[test]
    fn export_leaves_no_file_when_export_under_operators_name_fails() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("tonight.csv");

        let error = wigle_csv(&hollow(dir.path()), &out, OutName::Named, &every_row(), "0.1.0")
            .unwrap_err();

        assert!(matches!(error, ExportError::Export(_)), "{error:?}");
        assert_eq!(entries(dir.path()), ["hollow.db"]);
    }

    #[test]
    fn export_leaves_part_file_alone_when_another_process_left_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), Vec::new());
        let out = dir.path().join("wartui-2026-09-18-14-30-07.csv");
        // What a process killed mid-export leaves behind.
        let leftover = dir.path().join("wartui-2026-09-18-14-30-07.csv.gz.99999-0.part");
        std::fs::write(&leftover, "half an export").unwrap();

        wigle_csv(&db, &out, OutName::Chosen, &every_row(), "0.1.0").unwrap();

        assert!(
            gunzip(&dir.path().join("wartui-2026-09-18-14-30-07.csv.gz"))
                .starts_with("WigleWifi-1.6,")
        );
        assert_eq!(std::fs::read_to_string(&leftover).unwrap(), "half an export");
    }

    #[test]
    fn export_refuses_capture_when_it_cannot_be_opened() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("tonight.csv");
        let missing = dir.path().join("missing.db");

        let error = wigle_csv(&missing, &out, OutName::Chosen, &every_row(), "0.1.0").unwrap_err();

        assert!(matches!(error, ExportError::Open(_)), "{error:?}");
        assert!(entries(dir.path()).is_empty(), "nothing created before the capture opened");
    }

    #[test]
    fn out_paths_adds_gz_when_name_lacks_it() {
        let one = |out: &str| out_paths(Path::new(out), 1).unwrap();
        assert_eq!(one("/cards/tonight.csv"), [Path::new("/cards/tonight.csv.gz")]);
        assert_eq!(one("tonight"), [Path::new("tonight.gz")]);
        assert_eq!(one("tonight.csv.gz"), [Path::new("tonight.csv.gz")]);
        assert_eq!(one("tonight.CSV.GZ"), [Path::new("tonight.CSV.GZ")]);
    }

    #[test]
    fn out_paths_inserts_part_number_before_csv_gz_when_split() {
        let two = |out: &str| out_paths(Path::new(out), 2).unwrap();
        let paths = |names: [&str; 2]| names.map(PathBuf::from).to_vec();
        assert_eq!(
            two("/cards/tonight.csv"),
            paths(["/cards/tonight-1.csv.gz", "/cards/tonight-2.csv.gz"])
        );
        assert_eq!(two("tonight.csv.gz"), paths(["tonight-1.csv.gz", "tonight-2.csv.gz"]));
        // No `.csv` before the `.gz`: the number goes before the `.gz`.
        assert_eq!(two("tonight.txt"), paths(["tonight.txt-1.gz", "tonight.txt-2.gz"]));
        assert_eq!(two("tonight"), paths(["tonight-1.gz", "tonight-2.gz"]));
    }

    #[test]
    fn out_paths_refuses_path_when_it_names_no_file() {
        assert!(out_paths(Path::new("/"), 1).is_err());
    }

    #[test]
    fn node_names_of_names_slots_by_bus_name_when_boards_cannot_be_read() {
        // No tables at all, so reading the boards fails.
        let conn = wartui_core::store::Connection::open_in_memory().unwrap();
        let names = NodeNames::of(&conn);
        assert_eq!(names.name(a1()), "A1");
        assert_eq!(names.mac(a1()), None);
    }

    #[test]
    fn node_names_name_slot_by_label_when_no_board_heartbeated() {
        let boards = [(a1(), MAC)].into_iter().collect();
        let names = NodeNames::new(NodeBoard::Carrier14, &boards);
        let b1 = Slot::new(1, 0).expect("B1");
        assert_eq!(names.name(b1), "N8");
        assert_eq!(names.mac(b1), None);
        assert_eq!(names.mac(a1()), Some(MAC));
    }

    #[test]
    fn node_name_gives_slot_label_when_node_has_slot() {
        let slot = Slot::new(1, 0).expect("B1");
        assert_eq!(node_name(NodeBoard::Carrier14, Some(slot), &MAC), "N8");
    }

    #[test]
    fn node_name_gives_address_tail_when_node_has_no_slot() {
        assert_eq!(node_name(NodeBoard::Carrier14, None, &MAC), "57:84");
    }
}
