//! `wartui export` — turn a capture into something WiGLE will take.
//!
//! Separate from the capture because the store is the system of record: an
//! export can be re-run after a decoder fix, run against a capture that ended
//! last week, or run against one that is still going. WAL is what makes that
//! last case safe.
//!
//! Both ends default, so exporting the evening that just ended is `wartui export` and
//! nothing else: the newest capture in the working directory, written out under its own
//! name with `.csv.gz` where the `.db` was. A name chosen that way is never written over —
//! the reader did not pick it, and the file it would replace may be the one already
//! uploaded — so `--out` is how to say another name, or the same one again and mean it.
//!
//! Every export is a file, gzipped and split past 35 MB of CSV, because those are the files
//! WDGWars and WiGLE take by hand.
//!
//! A capture of test data — made with `--sim` or `--lat`/`--lon` — still exports, since
//! testing is what it is for, but with a warning not to submit the export anywhere.
//!
//! Writing the files is `wartui_app::export`'s, and so are the names, the rule a chosen name
//! follows and the refusal of a name that is the capture; the flags and every word are here.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Args as ClapArgs;
use jiff::Timestamp;
use jiff::tz::Offset;
use wartui_app::capture::{self, PREFIX, SUFFIX};
use wartui_app::export::{ExportError, Exported, NodeNames, OutName};
use wartui_core::export::{DEFAULT_RECAPTURE_SECS, ExportFilter, ExportSummary, SourceStats};
use wartui_core::record::{SourceId, SourceKind};
use wartui_core::store::{Connection, is_simulated, open_readonly};

use crate::config::{self, Config};
use crate::text::{source_name, thousands};

/// Which capture to read and which of its rows to send, shared by `export`, `analyze` and
/// `upload` so all three read a capture the same way.
#[derive(ClapArgs, Debug)]
pub struct Selection {
    /// The capture to read. The newest `wartui-<date>.db` in the working
    /// directory by default, which is the one a finished `run` left there.
    #[arg(long, value_name = "PATH")]
    db: Option<PathBuf>,

    /// How long a network's sightings fold into one row, in seconds. One
    /// hour by default, WDGWars' scan cooldown; an upload to WiGLE has no
    /// dedup unless this is given. `0` writes one row per network.
    #[arg(long, value_name = "SECONDS")]
    recapture: Option<u64>,

    /// Read settings from this file instead of the default `wartui.toml`. Never
    /// written; see `crates/wartui/README.md` § "Config file".
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

impl Selection {
    /// The capture to read: `--db`, or the newest in the working directory, named on
    /// standard error after `verb` when it was found rather than given.
    pub(crate) fn capture(&self, verb: &str) -> Result<PathBuf> {
        match &self.db {
            Some(path) => Ok(path.clone()),
            None => {
                let found = newest_capture(Path::new("."))?;
                // Named on the way past, because which capture was picked is otherwise
                // invisible, and the case where that matters is the quiet one: a run that
                // opened its store and then died leaves a file newer than the evening
                // being read, and the result says nothing but `0 rows`.
                // Standard error, because standard output is `analyze`'s report.
                eprintln!("{verb} {}", found.display());
                Ok(found)
            }
        }
    }

    /// The settings file `--config` names, or the default one, and where it is.
    pub(crate) fn config(&self) -> Result<(Config, Option<PathBuf>)> {
        Ok((config::load(self.config.as_deref())?, config::path(self.config.as_deref())))
    }

    /// The window `--recapture` gives, if it was given.
    pub(crate) fn recapture(&self) -> Option<u64> {
        self.recapture
    }

    /// The rows `--recapture` asks for, an hour's windows when it was not given, leaving out
    /// `config`'s excluded SSIDs.
    pub(crate) fn filter(&self, config: &Config) -> ExportFilter {
        ExportFilter {
            recapture_secs: Some(self.recapture.unwrap_or(DEFAULT_RECAPTURE_SECS)),
            after: None,
            through: None,
            excluded_ssids: config::excluded_ssid_bytes(&config.excluded_ssids).collect(),
        }
    }
}

/// The newest capture in `dir`, or an error that names `--db` when it holds none.
fn newest_capture(dir: &Path) -> Result<PathBuf> {
    match capture::newest(dir).with_context(|| format!("reading {}", dir.display()))? {
        Some(found) => Ok(found),
        None => {
            bail!("no {PREFIX}<date>{SUFFIX} in the working directory; name the capture with --db")
        }
    }
}

#[derive(ClapArgs, Debug)]
pub struct Args {
    #[command(flatten)]
    selection: Selection,

    /// Where to write the WiGLE CSV, gzipped. The capture's own name with
    /// `.csv.gz` by default, beside the capture itself. `.gz` is added to a
    /// name that lacks it, and an export past 35 MB of CSV splits into `-1`,
    /// `-2` files. A name chosen by default is not written over, so say it
    /// here to mean it.
    #[arg(long, short = 'o', value_name = "PATH")]
    out: Option<PathBuf>,
}

pub fn run(args: Args) -> Result<()> {
    let (config, _) = args.selection.config()?;
    let db = args.selection.capture("exporting")?;
    let (out, derived) = match args.out {
        Some(path) => (path, false),
        None => (capture::export_path(&db), true),
    };
    let conn = open_readonly(&db).with_context(|| format!("opening {}", db.display()))?;
    let warning = test_data_note(&conn, &db)?;
    let filter = args.selection.filter(&config);
    let version = env!("CARGO_PKG_VERSION");

    let name = if derived { OutName::Chosen } else { OutName::Named };
    let Exported { summary, names, files } = into_csv(&db, &out, name, &filter, version)?;
    eprint!("{}", report(&summary, &files, &names));

    note_unpositioned(&summary);
    note_unknown_kind(&summary);
    note_excluded(&summary);
    note_quality(&summary);
    if let Some(warning) = warning {
        eprintln!("{warning}");
    }
    Ok(())
}

/// [`test_data_warning`] when the capture holds test data.
fn test_data_note(conn: &Connection, db: &Path) -> Result<Option<String>> {
    let marked = is_simulated(conn).with_context(|| format!("reading {}", db.display()))?;
    Ok(marked.then(|| test_data_warning(db)))
}

/// What `export` says about a capture of test data, whose export must go nowhere.
pub(crate) fn test_data_warning(db: &Path) -> String {
    format!(
        "warning: {} holds test data (made with --sim or --lat/--lon). Do not submit its \
         export to WiGLE, WDGWars or any other service.",
        db.display()
    )
}

/// Say how many rows had no position and were left out, when any were.
pub(crate) fn note_unpositioned(summary: &ExportSummary) {
    if summary.unpositioned > 0 {
        eprintln!(
            "{} rows were left out because they had no position. Capture with a GPS receiver \
             attached to include them.",
            thousands(summary.unpositioned)
        );
    }
}

/// Say how many sightings were left out for a kind that is neither Wi-Fi nor BLE, and how many
/// cells for an identity this build cannot read, if any.
pub(crate) fn note_unknown_kind(summary: &ExportSummary) {
    eprint!("{}", unknown_warnings(summary));
}

/// What [`note_unknown_kind`] says: a line for each reason that left some out.
fn unknown_warnings(summary: &ExportSummary) -> String {
    let cells = summary.unknown_cells;
    let mut text = String::new();
    for (left_out, what, why) in [
        (summary.unknown_kind.saturating_sub(cells), "sightings", "kind is neither Wi-Fi nor BLE"),
        (cells, "cell sightings", "network, area or cell ID could not be read"),
    ] {
        if left_out > 0 {
            text.push_str(&format!(
                "warning: {} {what} were left out because their {why}. \
                 The capture holds a record this build cannot export.\n",
                thousands(left_out)
            ));
        }
    }
    text
}

/// Say how many Wi-Fi sightings were left out for an excluded SSID, if any.
pub(crate) fn note_excluded(summary: &ExportSummary) {
    if summary.excluded_ssid > 0 {
        eprintln!(
            "{} sightings of excluded SSIDs were left out.",
            thousands(summary.excluded_ssid)
        );
    }
}

/// Report sighting quality separately from accepted-sighting totals, even when no rows export.
pub(crate) fn note_quality(summary: &ExportSummary) {
    eprint!("{}", quality_warnings(summary));
}

fn quality_warnings(summary: &ExportSummary) -> String {
    use std::fmt::Write as _;

    let mut text = String::new();
    if summary.invalid_address > 0 {
        let _ = writeln!(
            text,
            "warning: {} Wi-Fi sightings were left out for zero, broadcast or multicast addresses. \
             They remain in the capture but are excluded from network, sighting, position, node \
             and span totals.",
            thousands(summary.invalid_address)
        );
    }
    if summary.wifi_channel_zero > 0 {
        let _ = writeln!(
            text,
            "warning: {} Wi-Fi sightings have channel zero (unknown), including any with invalid \
             addresses. Otherwise valid sightings remain exportable; BLE channel zero is not counted.",
            thousands(summary.wifi_channel_zero)
        );
    }
    text
}

/// What the export wrote and what the capture held: the sightings and the rows they fold into, then
/// how many of the rows are cells when any is, the file, or the count of files and each on a line
/// of its own, then [`details`].
fn report(summary: &ExportSummary, files: &[PathBuf], names: &NodeNames) -> String {
    let dest = match files {
        [file] => format!("{}\n", file.display()),
        files => {
            let listed: String =
                files.iter().map(|file| format!("  {}\n", file.display())).collect();
            format!("{} files:\n{listed}", files.len())
        }
    };
    format!(
        "{} sightings, {} rows (deduped){} written to {dest}{}",
        thousands(summary.sightings()),
        thousands(summary.rows),
        from_cells(summary),
        details(summary, names)
    )
}

/// How many of `summary`'s rows are cells, after the count of them: `, 120 from cells`, or nothing
/// when none is.
pub(crate) fn from_cells(summary: &ExportSummary) -> String {
    match summary.cells.rows {
        0 => String::new(),
        rows => format!(", {} from cells", thousands(rows)),
    }
}

/// Everything [`report`] says after its first line: what the capture held, by kind,
/// position source, node, source and span. Nodes go by `names`, in slot order. The sources show
/// only when the capture holds one beside the fleet, and the cells only when it holds some, so a
/// report without either reads the same.
pub(crate) fn details(summary: &ExportSummary, names: &NodeNames) -> String {
    use std::fmt::Write as _;

    let mut text = String::new();

    let (wifi, bands) = (&summary.wifi, &summary.wifi_bands);
    if wifi.sightings > 0 {
        // 6 GHz shows only when a capture holds some, as `other` does: the nodes hear no 6 GHz, so
        // a report of theirs alone reads as it always has.
        let ghz6 = if bands.ghz6 > 0 {
            format!(", 6 GHz {}", thousands(bands.ghz6))
        } else {
            String::new()
        };
        let other = if bands.other > 0 {
            format!(", other {}", thousands(bands.other))
        } else {
            String::new()
        };
        let _ = writeln!(
            text,
            "  {:<9}{:>8} networks (2.4 GHz {}, 5 GHz {}{ghz6}{other})  {} sightings  {} rows",
            "Wi-Fi",
            thousands(wifi.networks),
            thousands(bands.ghz2_4),
            thousands(bands.ghz5),
            thousands(wifi.sightings),
            thousands(wifi.rows),
        );
    }
    let ble = &summary.ble;
    if ble.sightings > 0 {
        let _ = writeln!(
            text,
            "  {:<9}{:>8} devices  {} sightings  {} rows",
            "BLE",
            thousands(ble.networks),
            thousands(ble.sightings),
            thousands(ble.rows),
        );
    }

    let cells = &summary.cells;
    if cells.sightings > 0 {
        let _ = writeln!(
            text,
            "  {:<9}{:>8} cells  {} sightings  {} rows",
            "Cell",
            thousands(cells.networks),
            thousands(cells.sightings),
            thousands(cells.rows),
        );
    }

    let sightings = summary.sightings();
    if sightings == 0 {
        return text;
    }
    let pos = &summary.positions;
    let share = |n: u64| n as f64 * 100.0 / sightings as f64;
    let _ = writeln!(
        text,
        "  {:<11}gps {:.1}%  static {:.1}%  none {:.1}%",
        "positions",
        share(pos.gps),
        share(pos.fixed),
        share(pos.none),
    );
    // No `wartui` command feeds a phone's location services, so the share shows only when a
    // capture holds some, on a line of its own so the line above reads the same for every capture.
    if pos.platform > 0 {
        let _ = writeln!(text, "  {:<11}platform {:.1}%", "", share(pos.platform));
    }

    let heard_wifi = summary.nodes.iter().filter(|n| n.wifi > 0).count();
    let heard_ble = summary.nodes.iter().filter(|n| n.ble > 0).count();
    let mut heard = Vec::new();
    if heard_wifi > 0 {
        heard.push(format!("{heard_wifi} heard Wi-Fi"));
    }
    if heard_ble > 0 {
        heard.push(format!("{heard_ble} heard Bluetooth"));
    }
    // A capture from the host's own sources alone has no node to name.
    if !heard.is_empty() {
        let _ = writeln!(text, "  {:<11}{}", "nodes", heard.join(", "));
    }
    let labels: Vec<String> = summary.nodes.iter().map(|node| names.name(node.slot)).collect();
    let width = labels.iter().map(String::len).max().unwrap_or(0);
    for (node, label) in summary.nodes.iter().zip(labels) {
        let mut line = format!("    {label:<width$}");
        if node.wifi > 0 {
            let _ = write!(line, "  wifi {}", thousands(node.wifi));
        }
        if node.ble > 0 {
            let _ = write!(line, "  ble {}", thousands(node.ble));
        }
        let _ = writeln!(text, "{line}");
    }

    if summary.sources.iter().any(|source| !is_fleet(source)) {
        let labels: Vec<&str> = summary.sources.iter().map(source_label).collect();
        let width = labels.iter().map(|label| label.len()).max().unwrap_or(0);
        for (n, (source, label)) in summary.sources.iter().zip(labels).enumerate() {
            let heading = if n == 0 { "sources" } else { "" };
            let mut line = format!("  {heading:<11}{label:<width$}");
            if source.wifi > 0 {
                let _ = write!(line, "  wifi {}", thousands(source.wifi));
            }
            if source.ble > 0 {
                let _ = write!(line, "  ble {}", thousands(source.ble));
            }
            if source.cells > 0 {
                let _ = write!(line, "  cell {}", thousands(source.cells));
            }
            let _ = writeln!(text, "{line}");
        }
    }

    if let (Some(first), Some(last)) = (summary.first_rx, summary.last_rx) {
        let _ = writeln!(text, "  {:<11}{}", "span", span(first, last));
    }
    text
}

/// Whether `source` is the fleet: its row says so, or it has the fleet's id, which every capture
/// gives its nodes whether or not the row was written.
fn is_fleet(source: &SourceStats) -> bool {
    source.id == SourceId::FLEET || source.kind == Some(SourceKind::Fleet)
}

/// What the report calls `source`, as the operator knows it.
fn source_label(source: &SourceStats) -> &'static str {
    if is_fleet(source) {
        source_name(Some(SourceKind::Fleet), None)
    } else {
        source_name(source.kind, source.radio)
    }
}

/// The capture's first and last sighting in UTC, and how long lay between them. The
/// end carries its date only when it is not the start's. The length is measured between
/// the minutes shown, so it agrees with them.
fn span(first_ms: i64, last_ms: i64) -> String {
    let at = |ms| Offset::UTC.to_datetime(Timestamp::from_millisecond(ms).unwrap_or_default());
    let (first, last) = (at(first_ms), at(last_ms));
    let end = if first.date() == last.date() {
        last.strftime("%H:%M").to_string()
    } else {
        last.strftime("%Y-%m-%d %H:%M").to_string()
    };
    let minutes = (last_ms.div_euclid(60_000) - first_ms.div_euclid(60_000)).max(0);
    let length = if minutes < 60 {
        format!("{minutes}m")
    } else {
        format!("{}h {}m", minutes / 60, minutes % 60)
    };
    format!("{} – {end} UTC ({length})", first.strftime("%Y-%m-%d %H:%M"))
}

/// Write the capture at `db` to the files `path` names (`wartui_app::export::wigle_csv`), each
/// failure in this command's words.
///
/// A name this command chose is never written over. A path the reader typed is replaced, as any
/// other tool would. Either way a failure leaves no file of the export, so the retry is never
/// refused by what the failure left.
fn into_csv(
    db: &Path,
    path: &Path,
    name: OutName,
    filter: &ExportFilter,
    version: &str,
) -> Result<Exported> {
    wartui_app::export::wigle_csv(db, path, name, filter, version).map_err(|error| match error {
        ExportError::Open(source) => {
            anyhow::Error::new(source).context(format!("opening {}", db.display()))
        }
        ExportError::IsCapture(capture) => anyhow::anyhow!(
            "{} is the capture itself, and writing the export there would replace it; \
             name the export with --out PATH",
            capture.display()
        ),
        ExportError::Exists(taken) => anyhow::anyhow!(
            "{} already exists, and export will not write over a name it chose itself; \
             name another with --out PATH, or --out {} to replace that export",
            taken.display(),
            path.display()
        ),
        ExportError::Create(source) => {
            anyhow::Error::new(source).context(format!("creating {}", path.display()))
        }
        ExportError::Export(source) => anyhow::Error::new(source),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io::Read;
    use std::path::{Path, PathBuf};

    use wartui_app::export::{NodeNames, OutName};
    use wartui_core::export::{Bands, ExportSummary, KindStats, NodeStats, Positions, SourceStats};
    use wartui_core::record::{SourceId, SourceKind, SourceRadio};
    use wartui_proto::bus::{NodeBoard, Slot};

    use super::{
        Args, Selection, into_csv, newest_capture, quality_warnings, report, test_data_note,
        test_data_warning,
    };
    use wartui_app::upload::testing::{EPOCH_MS, capture, capture_simulated, sighting};

    #[test]
    fn export_reports_error_referencing_db_flag_when_directory_has_no_captures() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::File::create(dir.path().join("out.csv")).unwrap();
        let error = newest_capture(dir.path()).unwrap_err().to_string();
        assert!(error.contains("--db"), "{error}");
    }

    /// The one file an unsplit export wrote.
    fn one() -> Vec<PathBuf> {
        vec![PathBuf::from("out.csv.gz")]
    }

    /// Names for a capture with no carrier, so every slot goes by its bus name.
    fn bus_names() -> NodeNames {
        NodeNames::by_bus_name()
    }

    /// The slot on bus `bus` at `index`.
    fn slot(bus: u8, index: u8) -> Slot {
        Slot::new(bus, index).expect("a slot")
    }

    /// A capture of two nodes, one on each kind, with sightings over an evening.
    fn evening() -> ExportSummary {
        ExportSummary {
            rows: 47_952,
            unpositioned: 0,
            wifi: KindStats { networks: 38_211, sightings: 3_900_112, rows: 41_002 },
            ble: KindStats { networks: 6_402, sightings: 112_233, rows: 6_950 },
            cells: KindStats::default(),
            wifi_bands: Bands { ghz2_4: 30_100, ghz5: 9_804, ghz6: 0, other: 0 },
            positions: Positions { gps: 3_896_000, platform: 0, fixed: 0, none: 116_345 },
            nodes: vec![
                NodeStats { slot: slot(0, 0), wifi: 0, ble: 112_233 },
                NodeStats { slot: slot(0, 1), wifi: 3_900_112, ble: 0 },
            ],
            sources: vec![fleet(3_900_112, 112_233)],
            // 2026-09-30 19:02 to 23:48 UTC.
            first_rx: Some(1_790_794_920_000),
            last_rx: Some(1_790_812_080_000),
            last_id: Some(4_012_345),
            unknown_kind: 0,
            unknown_cells: 0,
            invalid_address: 0,
            excluded_ssid: 0,
            wifi_channel_zero: 0,
        }
    }

    /// The fleet's totals, its row written.
    fn fleet(wifi: u64, ble: u64) -> SourceStats {
        let kind = Some(SourceKind::Fleet);
        SourceStats { id: SourceId::FLEET, kind, radio: None, wifi, ble, cells: 0 }
    }

    #[test]
    fn export_report_lists_sources_when_capture_has_host_source() {
        let mut summary = evening();
        summary.sources.push(SourceStats {
            id: SourceId(2),
            kind: Some(SourceKind::Phone),
            radio: Some(SourceRadio::Wifi),
            wifi: 1_204,
            ble: 0,
            cells: 0,
        });
        let text = report(&summary, &one(), &bus_names());
        assert!(
            text.contains(concat!(
                "\n    A2  wifi 3,900,112\n",
                "  sources    nodes        wifi 3,900,112  ble 112,233\n",
                "             phone Wi-Fi  wifi 1,204\n",
                "  span ",
            )),
            "{text}"
        );
    }

    /// 1,430 sightings of 87 cells by a phone, in 120 rows.
    fn phone_cells() -> (KindStats, SourceStats) {
        let source = SourceStats {
            id: SourceId(4),
            kind: Some(SourceKind::Phone),
            radio: Some(SourceRadio::Cellular),
            wifi: 0,
            ble: 0,
            cells: 1_430,
        };
        (KindStats { networks: 87, sightings: 1_430, rows: 120 }, source)
    }

    #[test]
    fn export_report_lists_cells_when_capture_holds_some() {
        let mut summary = evening();
        let (cells, source) = phone_cells();
        summary.cells = cells;
        summary.rows += cells.rows;
        summary.positions.platform = cells.sightings;
        summary.sources.push(source);
        let text = report(&summary, &one(), &bus_names());
        assert!(
            text.starts_with(
                "4,013,775 sightings, 48,072 rows (deduped), 120 from cells written to "
            ),
            "{text}"
        );
        assert!(
            text.contains("\n  Cell           87 cells  1,430 sightings  120 rows\n"),
            "{text}"
        );
        assert!(text.contains("  sources    nodes       wifi 3,900,112  ble 112,233\n"), "{text}");
        assert!(text.contains("\n             phone cell  cell 1,430\n"), "{text}");
    }

    #[test]
    fn export_report_names_no_nodes_when_capture_holds_cells_alone() {
        let (cells, source) = phone_cells();
        let summary = ExportSummary {
            rows: 120,
            cells,
            positions: Positions { platform: 1_430, ..Positions::default() },
            sources: vec![source],
            first_rx: Some(1_790_794_920_000),
            last_rx: Some(1_790_812_080_000),
            ..ExportSummary::default()
        };
        let text = super::details(&summary, &bus_names());
        assert_eq!(
            text,
            "  Cell           87 cells  1,430 sightings  120 rows\n  \
             positions  gps 0.0%  static 0.0%  none 0.0%\n             platform 100.0%\n  \
             sources    phone cell  cell 1,430\n  \
             span       2026-09-30 19:02 – 23:48 UTC (4h 46m)\n"
        );
    }

    #[test]
    fn export_report_names_no_nodes_when_capture_has_no_device() {
        let wifi = SourceStats {
            id: SourceId(2),
            kind: Some(SourceKind::Phone),
            radio: Some(SourceRadio::Wifi),
            wifi: 1_204,
            ble: 0,
            cells: 0,
        };
        let heard = KindStats { networks: 87, sightings: 1_204, rows: 120 };
        let summary = ExportSummary {
            rows: 120,
            wifi: heard,
            sources: vec![wifi],
            ..ExportSummary::default()
        };
        let text = super::details(&summary, &bus_names());
        assert!(!text.contains("nodes"), "{text}");
        assert!(text.contains("  sources    phone Wi-Fi  wifi 1,204\n"), "{text}");
    }

    #[test]
    fn export_report_names_fleet_as_nodes_when_its_row_is_missing() {
        let mut summary = evening();
        summary.sources = vec![
            SourceStats { kind: None, ..fleet(3_900_112, 112_233) },
            SourceStats { id: SourceId(2), kind: None, radio: None, wifi: 5, ble: 0, cells: 0 },
        ];
        let text = report(&summary, &one(), &bus_names());
        assert!(text.contains("  sources    nodes           wifi 3,900,112"), "{text}");
        assert!(text.contains("             another source  wifi 5\n"), "{text}");
    }

    #[test]
    fn export_report_omits_sources_when_only_fleet_heard() {
        let mut summary = evening();
        // A fleet whose row was lost is still the fleet.
        summary.sources = vec![SourceStats { kind: None, ..fleet(3_900_112, 112_233) }];
        let text = report(&summary, &one(), &bus_names());
        assert!(!text.contains("sources"), "{text}");
        assert_eq!(text, report(&evening(), &one(), &bus_names()));
    }

    #[test]
    fn export_report_shows_6_ghz_when_networks_heard_there() {
        let mut summary = evening();
        summary.wifi_bands.ghz6 = 1_500;
        let text = report(&summary, &one(), &bus_names());
        assert!(
            text.contains(
                "  Wi-Fi      38,211 networks (2.4 GHz 30,100, 5 GHz 9,804, 6 GHz 1,500)  \
                 3,900,112 sightings  41,002 rows\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn export_warns_about_quality_when_sightings_have_invalid_addresses_or_channel_zero() {
        let summary = ExportSummary {
            invalid_address: 1_234,
            wifi_channel_zero: 5_678,
            ..ExportSummary::default()
        };
        let text = quality_warnings(&summary);
        assert!(text.contains("1,234 Wi-Fi sightings were left out"), "{text}");
        assert!(
            text.contains("excluded from network, sighting, position, node and span totals"),
            "{text}"
        );
        assert!(text.contains("5,678 Wi-Fi sightings have channel zero"), "{text}");
        assert!(text.contains("including any with invalid addresses"), "{text}");
        assert!(text.contains("BLE channel zero is not counted"), "{text}");
        assert!(text.contains("Otherwise valid sightings remain exportable"), "{text}");
    }

    #[test]
    fn export_warns_of_each_reason_when_records_do_not_parse() {
        assert_eq!(super::unknown_warnings(&ExportSummary::default()), "");
        let kinds = ExportSummary { unknown_kind: 1_200, ..ExportSummary::default() };
        let kind_line = "warning: 1,200 sightings were left out because their kind is neither \
                         Wi-Fi nor BLE. The capture holds a record this build cannot export.\n";
        assert_eq!(super::unknown_warnings(&kinds), kind_line);
        let both = ExportSummary { unknown_kind: 1_203, unknown_cells: 3, ..kinds };
        let cell_line = "warning: 3 cell sightings were left out because their network, area or \
                         cell ID could not be read. The capture holds a record this build cannot \
                         export.\n";
        assert_eq!(super::unknown_warnings(&both), format!("{kind_line}{cell_line}"));
    }

    #[test]
    fn export_omits_quality_warnings_when_no_quality_issues() {
        assert!(quality_warnings(&ExportSummary::default()).is_empty());
    }

    #[test]
    fn export_report_lists_nodes_by_bus_name_when_bridge_has_no_carrier() {
        let text = report(&evening(), &one(), &bus_names());
        assert!(text.contains("\n    A1  ble 112,233\n"), "{text}");
        assert!(text.contains("\n    A2  wifi 3,900,112\n"), "{text}");
        assert!(text.contains("1 heard Wi-Fi, 1 heard Bluetooth"), "{text}");
        assert!(text.contains("2026-09-30 19:02 – 23:48 UTC (4h 46m)"), "{text}");
    }

    #[test]
    fn export_report_lists_nodes_by_slot_label_when_on_a_carrier() {
        let mut summary = evening();
        summary.nodes = vec![
            NodeStats { slot: slot(0, 0), wifi: 10, ble: 0 },
            NodeStats { slot: slot(0, 1), wifi: 20, ble: 0 },
            NodeStats { slot: slot(1, 6), wifi: 0, ble: 30 },
        ];
        // The board in a slot does not change its name.
        let boards = BTreeMap::from([(slot(0, 0), [0x02, 0, 0x5E, 0x10, 0x57, 0x84])]);
        let names = NodeNames::new(NodeBoard::Carrier14, &boards);
        let text = report(&summary, &one(), &names);
        assert!(text.contains("\n    N1   wifi 10\n    N2   wifi 20\n    N14  ble 30\n"), "{text}");
    }

    #[test]
    fn export_report_shows_platform_share_when_sightings_were_placed_by_a_phone() {
        let mut summary = evening();
        summary.positions =
            Positions { gps: 3_000_000, platform: 896_000, fixed: 0, none: 116_345 };
        let text = report(&summary, &one(), &bus_names());
        assert!(
            text.contains(
                "  positions  gps 74.8%  static 0.0%  none 2.9%\n             platform 22.3%\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn export_report_omits_platform_share_when_no_sighting_was_placed_by_a_phone() {
        let text = report(&evening(), &one(), &bus_names());
        assert!(text.contains("  positions  gps 97.1%  static 0.0%  none 2.9%\n"), "{text}");
        assert!(!text.contains("platform"), "{text}");
    }

    #[test]
    fn export_report_omits_ble_line_when_no_ble_sightings() {
        let mut summary = evening();
        summary.ble = KindStats::default();
        summary.nodes.retain(|n| n.wifi > 0);
        let text = report(&summary, &one(), &bus_names());
        assert!(text.starts_with("3,900,112 sightings, 47,952 rows (deduped) "), "{text}");
        assert!(!text.contains("BLE"), "{text}");
        assert!(!text.contains("Bluetooth"), "{text}");
    }

    #[test]
    fn export_report_omits_wifi_line_when_no_wifi_sightings() {
        let mut summary = evening();
        summary.wifi = KindStats::default();
        summary.wifi_bands = Bands::default();
        summary.nodes.retain(|n| n.ble > 0);
        let text = report(&summary, &one(), &bus_names());
        assert!(!text.contains("Wi-Fi"), "{text}");
        assert!(text.contains("  BLE "), "{text}");
    }

    #[test]
    fn export_report_measures_span_between_shown_minutes_when_times_have_seconds() {
        let mut summary = evening();
        // 2026-09-30 19:02:59 to 20:02:01 UTC: 59 minutes apart, but an hour between
        // the minutes shown.
        summary.first_rx = Some(1_790_794_979_000);
        summary.last_rx = Some(1_790_798_521_000);
        let text = report(&summary, &one(), &bus_names());
        assert!(text.contains("2026-09-30 19:02 – 20:02 UTC (1h 0m)"), "{text}");
    }

    #[test]
    fn export_report_names_file_when_export_is_unsplit() {
        let text = report(&evening(), &one(), &bus_names());
        assert!(
            text.starts_with(
                "4,012,345 sightings, 47,952 rows (deduped) written to out.csv.gz\n  Wi-Fi "
            ),
            "{text}"
        );
    }

    #[test]
    fn export_report_lists_each_file_when_export_is_split() {
        let files: Vec<PathBuf> =
            (1..=3).map(|n| PathBuf::from(format!("tonight-{n}.csv.gz"))).collect();
        let text = report(&evening(), &files, &bus_names());
        assert!(
            text.starts_with(
                "4,012,345 sightings, 47,952 rows (deduped) written to 3 files:\n  \
                 tonight-1.csv.gz\n  tonight-2.csv.gz\n  tonight-3.csv.gz\n  Wi-Fi "
            ),
            "{text}"
        );
    }

    #[test]
    fn export_report_formats_thousands_when_counts_are_large() {
        let text = report(&evening(), &one(), &bus_names());
        assert!(
            text.contains(
                "  Wi-Fi      38,211 networks (2.4 GHz 30,100, 5 GHz 9,804)  \
                 3,900,112 sightings  41,002 rows\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("  BLE         6,402 devices  112,233 sightings  6,950 rows"),
            "{text}"
        );
    }

    #[test]
    fn export_mgr_refuses_overwrite_when_auto_generated_file_already_exists() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), Vec::new());
        let path = dir.path().join("wartui-2026-09-18-14-30-07.csv.gz");
        std::fs::write(&path, "the export that was uploaded").unwrap();
        let filter = Selection { db: None, recapture: Some(0), config: None }
            .filter(&crate::config::Config::default());
        let error = into_csv(&db, &path, OutName::Chosen, &filter, "0.1.0").unwrap_err();
        let error = error.to_string();
        assert!(error.contains("--out"), "{error}");
        assert!(error.starts_with(&format!("{} already exists", path.display())), "{error}");
        // And the file it refused to open is the one still there.
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "the export that was uploaded");
    }

    #[test]
    fn export_mgr_refuses_name_when_it_is_the_capture() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), Vec::new());
        let named = dir.path().join("tonight.csv.gz");
        std::fs::rename(&db, &named).unwrap();
        let filter = Selection { db: None, recapture: Some(0), config: None }
            .filter(&crate::config::Config::default());
        let out = dir.path().join(".").join("tonight.csv.gz");
        let error = into_csv(&named, &out, OutName::Named, &filter, "0.1.0").unwrap_err();
        let error = error.to_string();
        assert!(error.contains("tonight.csv.gz is the capture itself"), "{error}");
        assert!(error.ends_with("name the export with --out PATH"), "{error}");
    }

    #[test]
    fn export_writes_rows_when_capture_holds_test_data() {
        let dir = tempfile::tempdir().unwrap();
        let records = vec![sighting([0x02, 0, 0, 0, 0, 1], EPOCH_MS, Some(37.0))];
        let db = capture_simulated(dir.path(), records, true);
        let out = dir.path().join("tonight.csv");
        // An empty file of its own, so the operator's `wartui.toml` plays no part.
        let config = dir.path().join("wartui.toml");
        std::fs::write(&config, "").unwrap();
        let selection = Selection { db: Some(db), recapture: Some(0), config: Some(config) };
        let args = Args { selection, out: Some(out.clone()) };
        super::run(args).unwrap();
        let file = std::fs::File::open(dir.path().join("tonight.csv.gz")).unwrap();
        let mut csv = String::new();
        flate2::read::GzDecoder::new(file).read_to_string(&mut csv).unwrap();
        assert!(csv.contains("02:00:00:00:00:01"), "{csv}");
    }

    #[test]
    fn export_warns_when_capture_holds_test_data() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture_simulated(dir.path(), Vec::new(), true);
        let conn = wartui_core::store::open_readonly(&db).unwrap();
        assert_eq!(test_data_note(&conn, &db).unwrap(), Some(test_data_warning(&db)));
    }

    #[test]
    fn export_stays_quiet_when_capture_holds_no_test_data() {
        let dir = tempfile::tempdir().unwrap();
        let db = capture(dir.path(), Vec::new());
        let conn = wartui_core::store::open_readonly(&db).unwrap();
        assert_eq!(test_data_note(&conn, &db).unwrap(), None);
    }

    #[test]
    fn export_names_capture_and_services_when_warning_of_test_data() {
        assert_eq!(
            test_data_warning(Path::new("tonight.db")),
            "warning: tonight.db holds test data (made with --sim or --lat/--lon). Do not \
             submit its export to WiGLE, WDGWars or any other service."
        );
    }
}
