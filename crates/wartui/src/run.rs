//! `wartui run` — capture a fleet into the store and watch it happen.
//!
//! It listens, it writes rows, and it draws what it heard — each row stamped
//! with wherever the host believed it was at that moment: a GPS pinned with
//! `--gps`, else the device's GPS receiver, else a GPS found on its own, else
//! `--lat`/`--lon`, else nothing.
//!
//! It also transmits, and without being asked: the planner partitions the pool
//! across the fleet and re-cuts it as the fleet or the pool changes. That is the only thing
//! that decides what a node scans, and nothing on the command line or at the
//! keyboard overrides it. The pool is the bridge's, which reports it in each `Status`;
//! the settings modal only asks the bridge to change it.
//!
//! The scan waits for a GPS fix by default, so a capture's first rows carry a position
//! (`[gps] wait-for-fix`). The wait applies only when a real receiver could fix: not with
//! `--no-gps`, not with `--lat`/`--lon`, whose capture is test data, and not under `--sim`
//! unless `--gps PATH` names a host port, since the simulated bridge has no receiver and
//! `--sim` searches no ports.
//!
//! The scan type holds for the run, so it is picked before anything starts: with `--scan`, or
//! else in the view's scan pop-up, ahead of the link and the capture file (`tui/pick.rs`). Quitting
//! there leaves no capture and sends the device nothing.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::{config, tui};
use anyhow::{Result, bail};
use clap::{Args as ClapArgs, ValueEnum};
use wartui_app::capture;
use wartui_app::disk::DiskSpace;
use wartui_app::position::{Fixed, Sources};
use wartui_app::session::{HostBuild, Refusal, Session, SessionConfig};
use wartui_app::settings::{Settings, SettingsStore};
use wartui_app::zone;
use wartui_core::engine::{EngineConfig, StopReason, WriteFailure};
use wartui_core::gps::Gps;
use wartui_core::record::SourceId;
use wartui_core::source::sim::SimSources;
use wartui_core::store::{StoreConfig, StoreError, StoreReport};
use wartui_core::ubx;
use wartui_desktop::config::ConfigFile;
use wartui_desktop::gps::GpsConfig;

#[derive(ClapArgs, Debug)]
// `run` adds a sentence to the shared `--link` help, which clap holds without its final period.
#[command(mut_arg("link", |arg| {
    let help = arg.get_help().map(ToString::to_string).unwrap_or_default();
    arg.help(format!("{help}. The link a run connects over is saved there"))
}))]
pub struct Args {
    /// The device, as a serial port's path, its address, or the end of it (`00:08`). Detected
    /// if omitted. A board named here that answers is remembered as the device.
    #[arg(long = "device", value_name = "PATH|MAC")]
    pub(crate) bridge: Option<String>,

    #[command(flatten)]
    pub(crate) link_flag: crate::config::LinkFlag,

    /// Read settings from this file instead of the default location
    /// (`~/.config/wartui/wartui.toml`, or `~/Library/Application Support/wartui/wartui.toml`
    /// on macOS). See `crates/wartui/README.md` § "Config file".
    #[arg(long, value_name = "PATH")]
    pub(crate) config: Option<PathBuf>,

    /// Use the built-in simulator with this many fake nodes instead of hardware.
    #[arg(
        long,
        value_name = "NODES",
        num_args = 0..=1,
        default_missing_value = "3",
        value_parser = crate::sim_nodes(),
        conflicts_with = "link"
    )]
    sim: Option<u8>,

    /// Where to keep the capture. A new `wartui-YYYY-MM-DD-HH-MM-SS.db` in the
    /// working directory, named for the second this run started, by default.
    #[arg(long, value_name = "PATH")]
    db: Option<PathBuf>,

    /// Serial port of an NMEA GPS, or `device` to read only the device's receiver and
    /// open no host port. One is searched for when this is omitted, and whichever is
    /// read is preferred over a `--lat`/`--lon` test position while its fix is recent.
    #[arg(long, value_name = "PATH|device", conflicts_with = "no_gps")]
    gps: Option<String>,

    /// Read no receiver at all: neither a host GPS nor the device's.
    #[arg(long)]
    no_gps: bool,

    /// Neither replay the saved database of the device's receiver at its power-up nor save a
    /// new one: the unaided arm of a time-to-first-fix comparison.
    #[arg(long, hide = true)]
    no_gps_aid: bool,

    /// Line rate of the GPS. Detected when omitted, by trying each of 115200, 38400,
    /// 9600 and 4800 until one produces valid sentences.
    #[arg(long, value_name = "BAUD")]
    gps_baud: Option<u32>,

    /// How old a GPS fix may be before the position falls back to a `--lat`/`--lon`
    /// test position, or to none.
    #[arg(long, value_name = "SECONDS", default_value_t = 5)]
    gps_max_age: u64,

    /// Latitude to record against every observation. For testing only: a capture
    /// given a fixed position is marked as test data and never uploaded.
    #[arg(long, requires = "lon", allow_hyphen_values = true)]
    lat: Option<f64>,

    /// Longitude to record against every observation. For testing only, as `--lat`.
    #[arg(long, requires = "lat", allow_hyphen_values = true)]
    lon: Option<f64>,

    /// Altitude in meters, recorded alongside a fixed test position.
    #[arg(long, allow_hyphen_values = true)]
    alt: Option<f64>,

    /// Also keep the undecoded bytes of every frame.
    #[arg(long)]
    record_raw: bool,

    /// Never recalibrate a node deaf on a channel. For a bench that measures deaf nodes.
    #[arg(long)]
    pub(crate) keep_deaf: bool,

    /// A note about this run, stored with the capture.
    #[arg(long)]
    notes: Option<String>,

    /// The scan type for this capture, which holds until it ends: `wifi`, or `wifi-bt`, where one
    /// node scans Bluetooth. Asked for in a pop-up when omitted.
    #[arg(long, value_enum, value_name = "TYPE")]
    pub(crate) scan: Option<ScanType>,
}

/// A capture's scan type, as `--scan` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ScanType {
    /// Wi-Fi alone.
    Wifi,
    /// Wi-Fi, and one node scans Bluetooth.
    #[value(name = "wifi-bt")]
    WifiBt,
}

impl ScanType {
    /// Whether the scan takes Bluetooth too.
    fn bluetooth(self) -> bool {
        self == Self::WifiBt
    }
}

/// Which receivers a run reads, from `--no-gps`, `--gps` and `--gps-baud`.
#[derive(Debug, PartialEq, Eq)]
enum GpsChoice {
    /// `--no-gps`: neither the host's nor the bridge's.
    Off,
    /// The bridge's, and a search of the host's ports.
    Search,
    /// The bridge's, and this host port.
    Port(String),
    /// `--gps device`: the device's only; no host port is opened.
    Bridge,
}

fn gps_choice(no_gps: bool, gps: Option<&str>, baud: Option<u32>) -> Result<GpsChoice> {
    Ok(match gps {
        _ if no_gps => GpsChoice::Off,
        Some("device") if baud.is_some() => {
            bail!("--gps-baud sets a host port's line rate; --gps device opens none")
        }
        Some("device") => GpsChoice::Bridge,
        Some(port) => GpsChoice::Port(port.to_owned()),
        None => GpsChoice::Search,
    })
}

/// Whether the capture holds test data: invented networks or a fixed position.
fn test_data(sim: Option<u8>, lat: Option<f64>) -> bool {
    sim.is_some() || lat.is_some()
}

pub async fn run(args: Args) -> Result<()> {
    // A broken `wartui.toml` stops the run, naming the file and the problem.
    let config = config::load(args.config.as_deref())?;
    let over = crate::link_for(args.link_flag.link, args.bridge.as_deref(), config.bridge.link)?;
    // Where the settings modal saves to: the same file `load` just read.
    let file = ConfigFile::new(args.config.as_deref());
    // A first run gets a file holding the empty API key, so there is a place to paste
    // one. Not under `--sim`, which leaves no files behind, and a directory that cannot
    // be written is no reason to stop a capture.
    if let Some(path) = file.as_ref().map(ConfigFile::path)
        && args.sim.is_none()
        && config::create_if_missing(path).is_err()
    {
        // The OS's words name no fix, and a settings file's error is not logged.
        eprintln!("warning: could not create {}", path.display());
    }

    // Whether the capture was named by hand decides what the parting line can tell them
    // to type: a dated name is the newest in this directory, which is what `export`
    // finds on its own, and one chosen by hand has to be given back.
    let named_db = args.db.is_some();
    let choice = gps_choice(args.no_gps, args.gps.as_deref(), args.gps_baud)?;
    let db = args.db.unwrap_or_else(|| capture::dated_path(zone::now()));
    // So a run doomed to be refused never transmits; `Store::create` is the atomic guard.
    if db.exists() {
        return Err(StoreError::Exists(db).into());
    }

    let fixed = match (args.lat, args.lon) {
        (Some(lat), Some(lon)) => Some(Fixed { lat, lon, alt: args.alt }),
        (None, None) => None,
        // `requires` should have caught this, but a position half-given is
        // worse than none: it would silently record a wrong place.
        _ => bail!("--lat and --lon must be given together"),
    };

    // The receiver is started before the link so that it is reading by the time the
    // bridge answers; it takes a few seconds to answer, and the scan waits for its fix
    // unless the operator has turned the wait off.
    // Not under `--sim` unless a receiver was named. A simulated fleet is the way to
    // work on wartui with nothing plugged in, and a search that opens every serial
    // port on a developer's machine four times over — resetting whatever is wired for
    // auto-reset on DTR — is not what that command is for. Naming one with `--gps` is
    // still honored: driving the simulator against a real receiver is how the
    // position tier gets exercised without a fleet.
    let looking = match &choice {
        GpsChoice::Search => args.sim.is_none(),
        GpsChoice::Port(_) => true,
        GpsChoice::Off | GpsChoice::Bridge => false,
    };
    let max_age = Duration::from_secs(args.gps_max_age);
    let gps = looking.then(|| {
        let config = match &choice {
            GpsChoice::Port(port) => GpsConfig::pinned(port),
            // A `--device` given as a path is opened as given, whatever it is, so
            // the search is told to leave it alone. The fleet's boards are already
            // outside the search: `ports::could_be_a_receiver` leaves out
            // `ports::is_wartui_board`, so neither a node nor the bridge is ever read as
            // a receiver.
            _ => GpsConfig::search().reserving(args.bridge.iter().cloned().collect()),
        };
        let config = match args.gps_baud {
            Some(baud) => config.at_baud(baud),
            None => config,
        };
        wartui_desktop::gps::spawn(GpsConfig { max_age, ..config })
    });
    // Built whatever the bridge turns out to be, simulated included: a bridge without a
    // receiver sends no bytes, and this one then says nothing.
    let bridge_gps = (choice != GpsChoice::Off).then(|| Gps::bridged(max_age));
    // `--gps PATH` is the operator's instruction, so it goes above the bridge's receiver, and a
    // searched one below it (`wartui_app::position`).
    let sources = Sources {
        named: gps.clone().filter(Gps::is_pinned),
        bridge: bridge_gps.clone(),
        platform: None,
        searched: gps.clone().filter(|gps| !gps.is_pinned()),
        fallback: None,
        fixed,
    };
    let position = sources.chain(max_age);

    // Seeded from the file, and saved back by the view when the transport changes it. The
    // simulator never changes it, so a simulated run leaves `[device]` as it found it.
    let memory = config.bridge.memory();

    let gps_rate_hz = config.gps.rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ);
    let wait_for_fix = sources.waits_for_fix(config.gps.waits_for_fix(), args.sim.is_some());
    let holds_test_data = test_data(args.sim, args.lat);
    // The simulated bridge has no receiver, and `--no-gps` reads none.
    let gps_aid_dir = (args.sim.is_none() && choice != GpsChoice::Off && !args.no_gps_aid)
        .then(wartui_desktop::config::gps_aid_dir)
        .flatten();
    // Under `--sim`, a simulated 6 GHz source, a Bluetooth one, which has a Wi-Fi + BT run's
    // Bluetooth, and a cell one beside the fleet. They stop when this is dropped, at the run's end.
    let sim_sources =
        args.sim.map(|_| SimSources::spawn(SourceId(2), SourceId(3), SourceId(4), 0x5EED));
    let mut session = SessionConfig {
        store: StoreConfig::new(&db),
        space: Box::new(DiskSpace::holding(&db)),
        notes: args.notes.clone(),
        test_data: holds_test_data,
        link: args.sim.is_none().then_some(over.into()),
        position,
        // The pick's, once it is made.
        bluetooth: false,
        wait_for_fix,
        record_raw: args.record_raw,
        recover_deaf: !args.keep_deaf,
        excluded_ssids: config.excluded_ssids.clone(),
        gps_rate_hz,
        gps_aid_dir,
        clock_trusted: wartui_desktop::clock::trusted(),
        build: Some(HostBuild {
            host_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            host_commit: option_env!("WARTUI_HOST_COMMIT").map(str::to_owned),
            release_tag: option_env!("WARTUI_RELEASE_TAG").map(str::to_owned),
        }),
        sources: sim_sources.as_ref().map(SimSources::feeds).unwrap_or_default(),
        bluetooth_source: sim_sources.as_ref().map(|sim| sim.bluetooth.id()),
    };
    let store = file.map(|file| Arc::new(file) as Arc<dyn SettingsStore>);
    let settings = Settings::new(store, config, memory.clone());
    let settings = match args.sim {
        // The simulator's link is no link to save.
        Some(_) => settings.simulated(),
        None => settings.over(over),
    };

    // The view behind the scan pop-up reads the run's position as the capture will.
    let behind = EngineConfig {
        position: session.position.clone(),
        link: session.link,
        ..EngineConfig::default()
    };
    // Opens the link and starts the capture in the scan type picked, once it is picked.
    let shown = settings.clone();
    let start = |bluetooth: bool| -> Result<Session> {
        let link = crate::open(args.bridge.as_deref(), args.sim, over, memory)?;
        session.bluetooth = bluetooth;
        let health = Box::new(wartui_desktop::health::read);
        Session::start(session, link, None, Some(health), settings).map_err(|refused| {
            match refused.reason {
                // Already names the path and says what to do.
                Refusal::Store(e @ StoreError::Exists(_)) => anyhow::Error::new(e),
                Refusal::Store(e) => {
                    anyhow::Error::new(e).context(format!("creating {}", db.display()))
                }
                Refusal::NoSpace { free } => {
                    anyhow::anyhow!("{}", crate::text::no_space_text(free))
                }
                // `run` always has a link, so it is never asked for a source.
                Refusal::NoSource(missing) => {
                    anyhow::anyhow!("{}", crate::text::no_source_text(missing))
                }
                // A link not yet read has heard no `Ready`; the engine shows this one's fault.
                Refusal::Incompatible(core) => anyhow::anyhow!(
                    "{}",
                    crate::text::incompatible_text(
                        core.version,
                        wartui_proto::link::BRIDGE_VERSION,
                        core.standing
                    )
                ),
            }
        })
    };
    let ran = tui::run(args.scan.map(ScanType::bluetooth), behind, &shown, db.clone(), start).await;
    // Worth having even though the reader's timeout is short: a thread left reading a port the
    // next run wants to open is a confusing failure.
    let stop_gps = || {
        if let Some(gps) = &gps {
            gps.stop();
        }
    };
    let (outcome, end) = match ran {
        Ok(tui::Ran::Captured(outcome, end)) => (outcome, end),
        Ok(tui::Ran::NotStarted) => {
            stop_gps();
            println!("No capture was started.");
            return Ok(());
        }
        Err(error) => {
            stop_gps();
            return Err(error);
        }
    };
    let tui::End { report, reason } = end?;
    stop_gps();

    outcome?;
    if let Some(reason) = reason {
        println!("{}", stop_line(reason));
    }
    println!("Capture written to {}", db.display());
    if let Some(line) = loss_line(&report) {
        println!("{line}");
    }
    if holds_test_data {
        println!(
            "It holds test data (made with --sim or --lat/--lon), so it is never uploaded. \n\
             Do not submit its export to WiGLE, WDGWars or any other service."
        );
    }
    // Without a GPS fix the capture holds nothing to upload.
    let counters = |gps: &Option<Gps>| gps.as_ref().map(|gps| gps.view().counters);
    let bridge_counters = counters(&bridge_gps).unwrap_or_default();
    let fixes = counters(&gps).unwrap_or_default().fixes + bridge_counters.fixes;
    if args.lat.is_none() && fixes == 0 {
        // The view says so throughout as well; this is for a terminal that never
        // came up, and so the last thing on screen says why the export is empty.
        let found = gps.as_ref().and_then(|gps| gps.view().settled);
        let bridge_heard = bridge_counters.sentences > 0;
        match (&choice, bridge_heard, found) {
            (GpsChoice::Off, ..) => println!(
                "No position was given, so nothing in it can be uploaded. Drop --no-gps to \n\
                 look for a receiver."
            ),
            // Both receivers talked; neither fixed.
            (_, true, Some((port, baud))) => println!(
                "Neither the device's GPS receiver nor the one on {port} at {baud} reported a \n\
                 fix, so nothing in this capture can be uploaded. Check that they can see the sky."
            ),
            // The bridge's receiver talked; no fix.
            (_, true, None) => println!(
                "The device's GPS receiver never reported a fix, so nothing in this capture \n\
                 can be uploaded. Check that it can see the sky."
            ),
            (GpsChoice::Bridge, false, _) => println!(
                "Nothing came from a GPS receiver on the device, so nothing in this capture \n\
                 can be uploaded. Check that the device has one, or leave --gps off and let \n\
                 wartui look on this host."
            ),
            // Receiver found; no fix.
            (_, _, Some((port, baud))) => println!(
                "The receiver on {port} at {baud} never reported a fix, so nothing in this \n\
                 capture can be uploaded. Check that it can see the sky."
            ),
            // No receiver found at specified port
            (GpsChoice::Port(port), _, None) => println!(
                "Nothing on {port} answered as an NMEA receiver, so nothing in this capture \n\
                 can be uploaded. Check the path, or leave --gps off and let wartui look."
            ),
            (GpsChoice::Search, _, None) => println!(
                "No receiver was found and no position was given, so nothing in this capture \n\
                 can be uploaded. Attach a receiver and run again."
            ),
        }
    }
    let uploadable = !holds_test_data && fixes > 0;
    for line in next_steps(named_db.then_some(&db), args.config.as_deref(), uploadable) {
        println!("{line}");
    }
    Ok(())
}

/// What to type next: the export, and the upload when the capture is `uploadable`. `named` is the
/// capture when the operator named it; the commands find a dated one on their own. `config` is the
/// run's `--config`, given back because both commands leave out the SSIDs that file excludes: the
/// default file would let them through, and an upload would publish them.
fn next_steps(named: Option<&Path>, config: Option<&Path>, uploadable: bool) -> Vec<String> {
    let db = named.map(|db| format!(" --db {}", shell_path(db))).unwrap_or_default();
    let config = config.map(|path| format!(" --config {}", shell_path(path))).unwrap_or_default();
    let mut lines = vec![format!("Export it with: wartui export{db}{config}")];
    if uploadable {
        lines.push(format!("Upload it with: wartui upload{db}{config}"));
    }
    lines
}

/// `path` as typed in a shell: in single quotes when it holds whitespace or an apostrophe, so the
/// command pastes whole, and bare otherwise.
fn shell_path(path: &Path) -> String {
    let text = path.display().to_string();
    if text.contains(|c: char| c.is_whitespace() || c == '\'') {
        format!("'{}'", text.replace('\'', r"'\''"))
    } else {
        text
    }
}

/// Why the capture ended itself, as a line of its own: `Stopped: disk nearly full, 254 MB free`.
fn stop_line(reason: StopReason) -> String {
    let text = crate::text::stop_text(reason);
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// What the capture did not keep, and why when the disk filled up, or `None` when it kept every
/// row.
fn loss_line(report: &StoreReport) -> Option<String> {
    let lost = report.lost();
    let why = match report.failure {
        Some(WriteFailure::Full) => ": the disk filled up",
        Some(WriteFailure::Other) | None => "",
    };
    (lost > 0).then(|| format!("{}{why}", crate::text::rows_not_saved(lost)))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        GpsChoice, StopReason, StoreReport, WriteFailure, gps_choice, loss_line, next_steps,
        shell_path, stop_line, test_data,
    };

    #[test]
    fn run_cmd_names_upload_when_capture_can_be_uploaded() {
        assert_eq!(
            next_steps(None, None, true),
            ["Export it with: wartui export", "Upload it with: wartui upload"]
        );
        assert_eq!(
            next_steps(Some(Path::new("tonight.db")), None, true),
            [
                "Export it with: wartui export --db tonight.db",
                "Upload it with: wartui upload --db tonight.db"
            ]
        );
    }

    #[test]
    fn run_cmd_names_config_when_run_was_given_one() {
        let config = Some(Path::new("home.toml"));
        assert_eq!(
            next_steps(None, config, true),
            [
                "Export it with: wartui export --config home.toml",
                "Upload it with: wartui upload --config home.toml"
            ]
        );
        assert_eq!(
            next_steps(Some(Path::new("tonight.db")), config, true),
            [
                "Export it with: wartui export --db tonight.db --config home.toml",
                "Upload it with: wartui upload --db tonight.db --config home.toml"
            ]
        );
    }

    #[test]
    fn run_cmd_quotes_paths_when_they_hold_spaces() {
        let db = Path::new("night drives/tonight.db");
        let config = Path::new("/Users/op/Library/Application Support/wartui/home.toml");
        assert_eq!(
            next_steps(Some(db), Some(config), true),
            [
                "Export it with: wartui export --db 'night drives/tonight.db' \
                 --config '/Users/op/Library/Application Support/wartui/home.toml'",
                "Upload it with: wartui upload --db 'night drives/tonight.db' \
                 --config '/Users/op/Library/Application Support/wartui/home.toml'"
            ]
        );
    }

    #[test]
    fn shell_path_escapes_apostrophe_when_path_holds_one() {
        assert_eq!(shell_path(Path::new("Sam's/w.toml")), r"'Sam'\''s/w.toml'");
        assert_eq!(shell_path(Path::new("Sam's rig/w.toml")), r"'Sam'\''s rig/w.toml'");
    }

    #[test]
    fn shell_path_stays_bare_when_path_holds_no_space_or_apostrophe() {
        assert_eq!(shell_path(Path::new("rigs/w.toml")), "rigs/w.toml");
    }

    #[test]
    fn run_cmd_names_export_alone_when_capture_cannot_be_uploaded() {
        assert_eq!(next_steps(None, None, false), ["Export it with: wartui export"]);
    }

    #[test]
    fn run_cmd_says_why_within_58_columns_when_capture_stopped_itself() {
        let low = |free| stop_line(StopReason::LowSpace { free });
        assert_eq!(low(254 << 20), "Stopped: disk nearly full, 254 MB free");
        assert_eq!(low((256 << 20) - 1), "Stopped: disk nearly full, 255 MB free");
        assert_eq!(stop_line(StopReason::DiskFull), "Stopped: disk full");
        assert!(low(254 << 20).chars().count() <= 58);
    }

    #[test]
    fn run_cmd_says_nothing_lost_when_every_row_is_saved() {
        let report = StoreReport { written: 48_211, ..StoreReport::default() };
        assert_eq!(loss_line(&report), None);
    }

    #[test]
    fn run_cmd_counts_both_losses_when_rows_are_not_saved() {
        let mut report = StoreReport { dropped: 204, ..StoreReport::default() };
        assert_eq!(loss_line(&report).as_deref(), Some("204 rows not saved"));
        (report.failed, report.failure) = (1_000, Some(WriteFailure::Other));
        assert_eq!(loss_line(&report).as_deref(), Some("1,204 rows not saved"));
        report = StoreReport { dropped: 1, ..StoreReport::default() };
        assert_eq!(loss_line(&report).as_deref(), Some("1 row not saved"));
    }

    #[test]
    fn run_cmd_names_full_disk_within_58_columns_when_writes_failed_on_one() {
        let failure = Some(WriteFailure::Full);
        let full = |failed| StoreReport { failed, failure, ..StoreReport::default() };
        let line = loss_line(&full(1_204));
        assert_eq!(line.as_deref(), Some("1,204 rows not saved: the disk filled up"));
        let longest = loss_line(&full(999_999_999_999)).expect("a loss");
        assert!(longest.chars().count() <= 58, "{longest}");
    }

    #[test]
    fn run_cmd_reads_only_device_receiver_when_gps_is_device() {
        assert_eq!(gps_choice(false, Some("device"), None).unwrap(), GpsChoice::Bridge);
    }

    #[test]
    fn run_cmd_refuses_gps_baud_when_gps_is_device() {
        assert!(gps_choice(false, Some("device"), Some(9600)).is_err());
    }

    #[test]
    fn run_cmd_pins_host_port_when_gps_names_one() {
        assert_eq!(
            gps_choice(false, Some("/dev/ttyACM0"), Some(9600)).unwrap(),
            GpsChoice::Port("/dev/ttyACM0".to_owned())
        );
    }

    #[test]
    fn run_cmd_searches_when_gps_is_omitted() {
        assert_eq!(gps_choice(false, None, None).unwrap(), GpsChoice::Search);
    }

    #[test]
    fn run_cmd_reads_no_receiver_when_no_gps() {
        assert_eq!(gps_choice(true, None, None).unwrap(), GpsChoice::Off);
    }

    #[test]
    fn run_cmd_marks_test_data_when_simulated() {
        assert!(test_data(Some(3), None));
    }

    #[test]
    fn run_cmd_marks_test_data_when_position_fixed() {
        assert!(test_data(None, Some(37.0)));
    }

    #[test]
    fn run_cmd_marks_test_data_when_simulated_with_position_fixed() {
        assert!(test_data(Some(3), Some(37.0)));
    }

    #[test]
    fn run_cmd_leaves_capture_unmarked_when_neither_given() {
        assert!(!test_data(None, None));
    }
}
