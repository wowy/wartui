//! The cell towers' half of the WiGLE CSV: their fold, and how a cell's row reads.
//!
//! WiGLE takes cells in the same v1.6 file as networks. Its own Android app names one by
//! `{mcc}{mnc}_{area}_{cell_id}` in the `MAC` column and gives its technology and network as the
//! `AuthMode` (`GsmOperator.java` and `CellReceiver.java`, wiglenet/wigle-wifi-wardriving at
//! `c8fb064`), so these rows do too. `Frequency`, `RCOIs` and `MfgrId` are blank, and so is a
//! channel number or an operator's name nobody reported.
//!
//! The walk is the networks' again over `cell_observation`: the same id range, the same windows,
//! the same choice of sighting ([`Standing`]), one window held at a time. It runs after theirs and
//! submits to the same temporary table, whose sort puts every row in one order.
//!
//! **An identity is rebuilt through [`CellId::new`]**, which every stored one passed. That holds
//! one in fixed memory, and keeps text an edited file might hold in `mcc` out of the CSV.

use std::io::Write;

use rusqlite::{Connection, Row, Statement};

use super::{
    ExportError, ExportFilter, ExportSummary, Standing, Tally, closes, degrees, meters, quote,
    timestamp,
};
use crate::cell::{CellId, CellTech, OperatorName};
use crate::record::{SourceId, ssid_text};

/// Every cell sighting in the filter, in fold order: identity, then time, with `id` breaking ties
/// so the submitted sighting is deterministic. The position source is coded as
/// [`SELECT_SIGHTINGS`](super::SELECT_SIGHTINGS) codes it, and the parameters are its.
const SELECT_CELLS: &str = r"
SELECT tech, mcc, mnc, area, cell_id, arfcn, operator, dbm, lat, lon, alt, accuracy, rx_at,
       CASE pos_source WHEN 'gps' THEN 0 WHEN 'static' THEN 1 WHEN 'platform' THEN 3 ELSE 2 END,
       source, id
FROM cell_observation
WHERE id > COALESCE(?1, 0)
  AND (?2 IS NULL OR id <= ?2)
ORDER BY tech, mcc, mnc, area, cell_id, rx_at, id
";

/// Fold every cell sighting in `filter` into windows, submit each to `insert` and count them in
/// `tally`.
pub(super) fn fold(
    conn: &Connection,
    filter: &ExportFilter,
    recapture_ms: Option<i64>,
    insert: &mut Statement<'_>,
    tally: &mut Tally,
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(SELECT_CELLS)?;
    let mut rows = stmt.query(rusqlite::params![filter.after, filter.through])?;
    let mut window: Option<Window> = None;
    while let Some(row) = rows.next()? {
        let (pos_source, id): (i64, i64) = (row.get(13)?, row.get(15)?);
        let Some(mut sighting) = CellSighting::of(row)? else {
            tally.skip_cell(id);
            continue;
        };
        let source = row.get_ref(14)?.as_i64().ok().and_then(|id| u32::try_from(id).ok());
        let new_cell = window.as_ref().is_none_or(|w| w.best.cell != sighting.cell);
        tally.see_cell(new_cell, source.map(SourceId), pos_source, sighting.rx_at, id);
        match window.as_mut() {
            Some(w) if !new_cell && !closes(recapture_ms, w.first_seen, sighting.rx_at) => {
                // A cell's name comes in only some reports, so a loser still lends it.
                if sighting.standing().over(w.best.standing()) {
                    sighting.operator = sighting.operator.or(w.best.operator.take());
                    w.best = sighting;
                } else if w.best.operator.is_none() {
                    w.best.operator = sighting.operator;
                }
            }
            _ => {
                close(&mut window, insert, &mut tally.summary)?;
                window = Some(Window { first_seen: sighting.rx_at, best: sighting });
            }
        }
    }
    close(&mut window, insert, &mut tally.summary)
}

/// Retire the window in flight: submit its best sighting when that is positioned, or count it.
fn close(
    window: &mut Option<Window>,
    insert: &mut Statement<'_>,
    summary: &mut ExportSummary,
) -> rusqlite::Result<()> {
    let Some(Window { first_seen, best }) = window.take() else { return Ok(()) };
    if !best.standing().positioned {
        summary.unpositioned += 1;
        return Ok(());
    }
    let cell = best.cell;
    let network = format!("{}{}", cell.mcc(), cell.mnc());
    insert.execute(rusqlite::params![
        format!("{network}_{}_{}", cell.area(), cell.cell()),
        best.operator.as_ref().map(OperatorName::as_str),
        format!("{};{network}", type_column(cell.tech())),
        best.arfcn,
        None::<i64>,
        best.dbm,
        best.lat,
        best.lon,
        best.alt,
        best.accuracy,
        cell.tech().as_str(),
        None::<Vec<u8>>,
        None::<u16>,
        best.rx_at,
        first_seen,
    ])?;
    summary.rows += 1;
    summary.cells.rows += 1;
    Ok(())
}

/// Write the CSV line of a cell's row, read back from the sort in the order [`close`] submitted it.
pub(super) fn write_row<W: Write>(row: &Row<'_>, out: &mut W) -> Result<(), ExportError> {
    let (key, auth): (String, String) = (row.get(0)?, row.get(2)?);
    let operator: Option<String> = row.get(1)?;
    let arfcn: Option<i64> = row.get(3)?;
    let dbm: i64 = row.get(5)?;
    let (lat, lon): (f64, f64) = (row.get(6)?, row.get(7)?);
    let (alt, accuracy): (Option<f64>, Option<f64>) = (row.get(8)?, row.get(9)?);
    let tech = row.get_ref(10)?.as_str().ok().and_then(CellTech::parse);
    writeln!(
        out,
        "{key},{},{auth},{},{},,{dbm},{},{},{},{},,,{}",
        quote(&ssid_text(operator.unwrap_or_default().as_bytes())),
        timestamp(row.get(14)?),
        arfcn.map_or_else(String::new, |arfcn| arfcn.to_string()),
        degrees(lat),
        degrees(lon),
        meters(alt.unwrap_or(0.0)),
        meters(accuracy.unwrap_or(0.0)),
        tech.map_or("", type_column),
    )?;
    Ok(())
}

/// WiGLE's word for `tech`, in the `Type` column and at the head of `AuthMode`.
const fn type_column(tech: CellTech) -> &'static str {
    match tech {
        CellTech::Gsm => "GSM",
        CellTech::Wcdma => "WCDMA",
        CellTech::Lte => "LTE",
        CellTech::Nr => "NR",
    }
}

/// One cell sighting in flight through the fold, carrying all a submitted row needs.
struct CellSighting {
    cell: CellId,
    arfcn: Option<i64>,
    operator: Option<OperatorName>,
    dbm: i64,
    lat: Option<f64>,
    lon: Option<f64>,
    alt: Option<f64>,
    accuracy: Option<f64>,
    rx_at: i64,
}

impl CellSighting {
    /// Read one off a [`SELECT_CELLS`] row, or `None` when its technology does not parse or its
    /// identity is not whole.
    fn of(row: &Row<'_>) -> rusqlite::Result<Option<Self>> {
        let Some(tech) = row.get_ref(0)?.as_str().ok().and_then(CellTech::parse) else {
            return Ok(None);
        };
        let (mcc, mnc) = (row.get_ref(1)?.as_str()?, row.get_ref(2)?.as_str()?);
        let Some(cell) = CellId::new(tech, mcc, mnc, row.get(3)?, row.get(4)?) else {
            return Ok(None);
        };
        Ok(Some(Self {
            cell,
            arfcn: row.get(5)?,
            operator: row.get::<_, Option<String>>(6)?.and_then(OperatorName::new),
            dbm: row.get(7)?,
            lat: row.get(8)?,
            lon: row.get(9)?,
            alt: row.get(10)?,
            accuracy: row.get(11)?,
            rx_at: row.get(12)?,
        }))
    }

    const fn standing(&self) -> Standing {
        Standing {
            positioned: self.lat.is_some() && self.lon.is_some(),
            signal: self.dbm,
            rx_at: self.rx_at,
        }
    }
}

/// The fold's state for one cell's window: when it opened, and the sighting it would submit now.
struct Window {
    first_seen: i64,
    best: CellSighting,
}
