//! A capture written out as a WiGLE CSV, and what a report calls its nodes.
//!
//! **The capture is opened read-only**, so an export runs against a finished capture or one still
//! being written.
//!
//! **A name the front end chose is never written over** ([`OutName::Chosen`]): the operator did
//! not pick it, and the file it would replace may be the one already uploaded. A failure part way
//! through removes the partial file under that name, so the retry is not refused by what the fault
//! left behind. A name the operator gave ([`OutName::Named`]) is replaced, and a partial file is
//! left there for them to look at.
//!
//! [`NodeNames`] are data: each slot's label, and the board it held last.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::Path;

use wartui_core::analyze::slot_boards;
use wartui_core::export::{ExportFilter, ExportSummary};
use wartui_core::store::{Connection, StoreError, open_readonly};
use wartui_proto::bus::{NodeBoard, Slot};
use wartui_proto::mac::{self, Mac};

/// Whose name the CSV is written under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutName {
    /// The operator's: a file there is replaced, and a partial export is left in place.
    Named,
    /// The front end's own: a file there is refused, and a partial export is removed.
    Chosen,
}

/// What an export wrote, and what its report calls the capture's nodes.
#[derive(Debug, Clone)]
pub struct Exported {
    /// What the export wrote and what the capture held.
    pub summary: ExportSummary,
    /// The capture's nodes, named.
    pub names: NodeNames,
}

/// Why an export wrote nothing, or not all of it.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The capture could not be opened.
    #[error("opening the capture")]
    Open(#[source] StoreError),
    /// A file is already at a name the front end chose.
    #[error("the export's file exists")]
    Exists,
    /// The CSV could not be created.
    #[error("creating the export's file")]
    Create(#[source] io::Error),
    /// The export's own failure: reading the capture or writing a row.
    #[error(transparent)]
    Export(wartui_core::export::ExportError),
    /// The last rows could not be written out.
    #[error("flushing the export")]
    Flush(#[source] io::Error),
}

/// Write the capture at `db` to `out` as a WiGLE CSV of the rows `filter` asks for, stamped with
/// `app_version`, under the rules [`OutName`] gives `name`.
///
/// # Errors
/// The step that failed.
pub fn wigle_csv(
    db: &Path,
    out: &Path,
    name: OutName,
    filter: &ExportFilter,
    app_version: &str,
) -> Result<Exported, ExportError> {
    let conn = open_readonly(db).map_err(ExportError::Open)?;
    let names = NodeNames::of(&conn);
    let file = create(out, name)?;
    let mut writer = BufWriter::new(file);
    let written = wartui_core::export::wigle_csv(&conn, filter, &mut writer, app_version)
        .map_err(ExportError::Export)
        .and_then(|summary| writer.flush().map(|()| summary).map_err(ExportError::Flush));
    if written.is_err() && name == OutName::Chosen {
        let _ = std::fs::remove_file(out);
    }
    Ok(Exported { summary: written?, names })
}

/// Open the CSV at `path`. `create_new` for a name the front end chose, rather than asking whether
/// the path is there and then creating it, so nothing can appear in the gap between the two.
fn create(path: &Path, name: OutName) -> Result<File, ExportError> {
    match name {
        OutName::Named => File::create(path).map_err(ExportError::Create),
        OutName::Chosen => match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => Ok(file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(ExportError::Exists),
            Err(error) => Err(ExportError::Create(error)),
        },
    }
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
    use std::path::{Path, PathBuf};

    use wartui_core::export::ExportFilter;
    use wartui_core::record::{BridgeSeen, Heartbeat, NodeSeen, Record};
    use wartui_proto::bus::{NodeBoard, NodeBus, Slot};
    use wartui_proto::mac::Mac;
    use wartui_proto::reset::ResetCause;

    use super::{ExportError, NodeNames, OutName, node_name, wigle_csv};
    use crate::upload::testing::{EPOCH_MS, capture, sighting};

    /// The board in the slot `upload::testing`'s sightings come from.
    const MAC: Mac = [0x02, 0x00, 0x5E, 0x10, 0x57, 0x84];

    /// The slot `upload::testing`'s sightings come from, `N1` on a 14-node carrier.
    fn a1() -> Slot {
        Slot::new(0, 0).expect("A1")
    }

    /// Every sighting, one row per network.
    fn every_row() -> ExportFilter {
        ExportFilter { recapture_secs: 0, ..ExportFilter::default() }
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

    /// A file whose export fails once the CSV is created: an empty database, which opens and
    /// holds no capture's tables.
    fn hollow(dir: &Path) -> PathBuf {
        let db = dir.join("hollow.db");
        std::fs::write(&db, "").unwrap();
        db
    }

    #[test]
    fn export_writes_the_csv_and_names_nodes_when_capture_has_slots() {
        let dir = tempfile::tempdir().unwrap();
        let db = slotted(dir.path());
        let out = dir.path().join("tonight.csv");

        let exported = wigle_csv(&db, &out, OutName::Chosen, &every_row(), "0.1.0").unwrap();

        assert_eq!(exported.summary.rows, 1);
        let node = &exported.summary.nodes[0];
        assert_eq!((node.slot, node.wifi), (a1(), 1));
        assert_eq!(exported.names.name(a1()), "N1");
        assert_eq!(exported.names.mac(a1()), Some(MAC));
        let csv = std::fs::read_to_string(&out).unwrap();
        assert!(csv.starts_with("WigleWifi-1.6,appRelease=0.1.0,"), "{csv}");
        assert!(csv.contains("02:00:00:00:00:01"), "{csv}");
    }

    #[test]
    fn export_refuses_file_and_leaves_it_when_chosen_name_exists() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), Vec::new());
        let out = dir.path().join("wartui-2026-09-18-14-30-07.csv");
        std::fs::write(&out, "the export that was uploaded").unwrap();

        let error = wigle_csv(&db, &out, OutName::Chosen, &every_row(), "0.1.0").unwrap_err();

        assert!(matches!(error, ExportError::Exists), "{error:?}");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "the export that was uploaded");
    }

    #[test]
    fn export_replaces_file_when_name_is_the_operators() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), Vec::new());
        let out = dir.path().join("tonight.csv");
        std::fs::write(&out, "an export of the capture before").unwrap();

        wigle_csv(&db, &out, OutName::Named, &every_row(), "0.1.0").unwrap();

        assert!(std::fs::read_to_string(&out).unwrap().starts_with("WigleWifi-1.6,"));
    }

    #[test]
    fn export_removes_partial_file_when_export_under_chosen_name_fails() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("wartui-2026-09-18-14-30-07.csv");

        let error = wigle_csv(&hollow(dir.path()), &out, OutName::Chosen, &every_row(), "0.1.0")
            .unwrap_err();

        assert!(matches!(error, ExportError::Export(_)), "{error:?}");
        // Nothing left under the name, so the retry that fixes the fault is not refused by what
        // the fault left behind.
        assert!(!out.exists(), "an empty export was left at {}", out.display());
    }

    #[test]
    fn export_keeps_partial_file_when_export_under_operators_name_fails() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("tonight.csv");

        let error = wigle_csv(&hollow(dir.path()), &out, OutName::Named, &every_row(), "0.1.0")
            .unwrap_err();

        assert!(matches!(error, ExportError::Export(_)), "{error:?}");
        // They named the file, so what happened to it is theirs to look at.
        assert!(out.exists());
    }

    #[test]
    fn export_refuses_capture_when_it_cannot_be_opened() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("tonight.csv");
        let missing = dir.path().join("missing.db");

        let error = wigle_csv(&missing, &out, OutName::Chosen, &every_row(), "0.1.0").unwrap_err();

        assert!(matches!(error, ExportError::Open(_)), "{error:?}");
        assert!(!out.exists(), "nothing created before the capture opened");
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
