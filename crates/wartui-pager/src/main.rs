//! `wartui-pager`: a capture driven from the Pager's buttons, over USB or Bluetooth, with no
//! device, or against the simulator.
//!
//! **The flags are parsed by hand**, since clap's weight buys nothing on a Pager, which has no
//! keyboard: `--sim N` (0 to 14 simulated nodes; without it a capture is over the link Home shows,
//! or none), `--config PATH` for `wartui.toml`, and `--log-file PATH`, without which the
//! transport's logs are lost on the Pager. `--hold-adapter` is for the app itself: that process is
//! the helper that borrows the Pager's settings and Bluetooth adapter ([`wartui_pager::adapter`]),
//! and touches neither the screen nor a runtime of the app's.
//!
//! **The Pager is opened before the runtime**, since opening it and spawning its threads block,
//! and is stopped after the loop returns, so the screen is given back before the process exits.
//!
//! **Every capture but the simulator's borrows through the adapter's helper first**
//! ([`wartui_pager::adapter`]): `pineapd`'s GPS, its bands in prefer 6 GHz, and over Bluetooth the
//! Pager's adapter. Taking and giving back each last some seconds, so each has a screen that says
//! so, naming Bluetooth only when the adapter is part of it. Both are waited for beside the stop
//! signal: on one the app exits at once, and the helper, which outlives it, gives everything back.
//! What a dead helper left is given back at launch, after the first frame. A new helper waits for
//! an earlier one and gives back what it left before it takes, so no capture starts with `pineapd`
//! still to be given back over its port.
//!
//! **A USB capture starts at the device's `Ready`.** Once `pineapd` is off the device's port, it
//! opens the link and waits on Connecting for the device to announce itself, so a device that never
//! answers leaves no capture file. Each reason the transport gives is shown, and the wait goes on,
//! since the transport retries. Once a device has been heard as incompatible, the wait reads the
//! link for a readable `Ready` instead: `ops::ready` answers at once for such a link. B on
//! Connecting closes the link and gives `pineapd` back.
//!
//! **A capture with no device connects to nothing** (`capture::Over`). Home's Link set to None is
//! the one thing that starts one: a device that does not answer is waited for, never done without.
//! The settings are read, and a source they leave off is refused, before anything is borrowed
//! ([`asked`]). Then the helper takes `pineapd` as for a USB capture, and the capture runs at once,
//! with no Connecting between: no transport is opened ([`open`]).
//!
//! **Every capture but the simulator's reads a GPS receiver on the Pager's USB-A port**
//! (`capture::receiver`), USB ones too, since a hub there can carry the device and a receiver. The
//! search starts with the capture, once `pineapd` is off the port, and [`Running`] holds it.
//!
//! **Over Bluetooth the Pager's adapter comes first.** Start takes it from Hak5's `blue5` and the
//! kernel through the helper, then opens the link on it, and Connecting shows each failure as the
//! transport reports it. Pair device takes it the same way and runs `wartui_app::ops::pair` on it,
//! polled in the loop. The adapter stays taken while the pairing's result is up, so pairing again
//! from there needs no second take.
//!
//! **The link is the config's**, read at launch and whenever Home comes back, since a run saves the
//! link it connected over. None is `[pager] device` off, which leaves `[device] link` for `wartui
//! run` as it was. A change on Home is saved as the cursor leaves Link, in one write. One that
//! cannot be saved holds for this run, over what the file says.
//!
//! **Every way out is the orderly one.** Stop capture, a stop signal (`wartui_desktop::Terminate`:
//! the Pager's firmware sends `SIGINT` to the payload's process group, then `SIGKILL` about a
//! second later) and an engine that stopped all drop the GPS search, which waits for nothing, and
//! then run `capture::stop`, which commits the last batch, closes the link and gives back what it
//! borrowed, in the order its `//!` gives. A button stop shows the Summary; a signal stop exits.
//! The Pager's threads ([`Device`]) are joined and the runtime shut down only at exit. A signal
//! stop sends no `LED FINISH`: the payload hands the LED back itself, since the `LED` command takes
//! about 0.4 s of that second.
//!
//! **The Pager's Wi-Fi source runs with a capture when `[pager] wifi` is not off as it starts**
//! (`wartui_pager::source`), and not in the simulator's. A save on Home's Settings, or an apply on
//! a capture's, saves the row and leaves any running capture as it is. The source only reads, and
//! prefer 6 GHz's narrowing is the helper's, asked for with the rest at the start, so a stop drops
//! the source only once `capture::release` or `capture::commit` has returned, and its end waits a
//! quarter second at most.
//!
//! **The Pager's Bluetooth source runs with a WiFi + BT capture when `[pager] bluetooth` is on as it
//! starts** (`wartui_pager::source::bluetooth`), and not in the simulator's. It has the capture's
//! Bluetooth, and the nodes scan Wi-Fi alone. Over USB and with no device it reads Hak5's `blue5`,
//! and over Bluetooth it listens on the borrowed adapter, so a stop drops it between the commit and
//! the give-back.
//!
//! **The screen is kept as `[pager] screen` says from launch** ([`Awake`]), on Home and Captures
//! too, and a save on Home's Settings or an apply on a capture's changes it. A config file that
//! does not load leaves the Pager's own behavior, and the capture's start says why. As the loop
//! ends it goes back to normal, ahead of the capture's stop and without waiting, so on a stop
//! signal the level is back before the commit, which the `SIGKILL` can cut off. The thread is
//! joined once the loop has returned, and the handle's drop does the same on any other way out.
//!
//! **SQLite's temp files go in the loot directory.** An export or an upload's prepare sorts through
//! temp files of about 95 bytes per sighting: 54 MiB for 571k sightings. SQLite puts them in
//! `SQLITE_TMPDIR`, else `TMPDIR`, else `/var/tmp`, and on the Pager `/var` links to `/tmp`, a
//! tmpfs in 251 MiB of RAM with no swap. The payload's environment has no `TMPDIR`. The process
//! cannot set its own environment (`std::env::set_var` is `unsafe`, and `unsafe_code` is denied),
//! and `PRAGMA temp_store_directory` is deprecated and unsafe beside a running capture. So `main`
//! re-executes the binary with `SQLITE_TMPDIR` set to [`LOOT_DIR`], on the eMMC. `exec` keeps the
//! PID and process group, so the stop signal and the screen are unaffected. A `SQLITE_TMPDIR`
//! already set is kept. If the directory or the `exec` fails, the error goes to stderr and the
//! process runs on, with exports in RAM.
//!
//! **An upload outlives its screen.** The loop owns one `Upload`, whose threads report on a channel
//! the loop reads beside the buttons. B on a sending page leaves it running and a later Upload
//! shows it again rather than starting another. Exit and a stop signal cut an unfinished send off
//! (`upload`'s `//!`), and Exit asks first (`UiState::exits`). Exit during a prepare cancels it and
//! waits up to `upload::CANCEL_WAIT` for it to delete what it built; a stop signal exits at once,
//! within the second before `SIGKILL`, and leaves it. The keys are read from the config file as
//! each upload starts, and an export reads the excluded SSIDs the same way. An export's screen is
//! up from the press, and the export runs on a thread that sends its page on a channel the loop
//! reads beside the buttons, so a stop signal during an export exits at once. An upload that ends
//! while its page is not up says how in a notice.
//!
//! **The Map's trail is read only while the Map is up**, by `wartui_app::follow` on a task of its
//! own: the running capture's on the live map, a finished capture's on its own. Its reports reach
//! the loop on a channel, and the Map keeps the one for the trail it shows, so a capture that
//! cannot be read, or holds no position, says so. Each publish is
//! projected once ([`Projected`]), and after every event the loop hands the Map the position, the
//! capture's fix or else the trail's last point, and the box the trail fills. A held up or down
//! zooms on a timer the loop runs beside the buttons, due when `UiState::hold_due` says on the
//! input's clock (`Device::instant_at`).
//!
//! **WDGWars territories show on every Map** while `wartui.toml` holds a WDGWars key and
//! `[pager] territories` is not `false` (`wartui_pager::territory`). The key is read as a Map
//! opens, as an upload reads it, and the cache is `territories.db` in the state directory. The
//! overlay's reads and its one fetch run on blocking threads that report to the loop on a channel,
//! and a timer the loop runs beside the buttons starts a fetch planned for later. The loop logs a
//! fetch's failure as it is reported, without the query, which `wartui_app::territory` cuts from
//! the error.
//!
//! **A keep for offline runs whatever the screen** (`wartui_pager::keep`), until it ends or the
//! loop does. The loop holds its `Run`, runs its territories' and its streets' jobs on blocking
//! threads that report on a channel of their own, and hands their progress and end to the screen.
//! The WDGWars key is read as the keep starts, as a Map reads it; the streets go through the Map's
//! own client. Turning the streets off cancels a keep that keeps them, and the loop's end leaves a
//! keep's jobs to the exit: their tiles stay apart from the kept areas, which the next keep
//! removes. The streets' job reads the free space on their disk as it starts, and refuses to
//! keep without room for a capture beside it.
//!
//! **A kept area is removed from Saved areas** (`wartui_pager::ui`), only while no keep runs. The
//! removal runs on a blocking thread through the streets' guard, as a keep's writes do, then the
//! areas are read again for the page, and the Map's streets read their missing tiles again.
//!
//! **Map on Home runs with no capture**, on a GPS receiver on the USB-A port alone, and draws no
//! trail. Opening it borrows `pineapd`'s GPS through the helper, as a USB start does, then puts
//! the Map up and starts the search (`capture::HomeGps`). B gives it back in a stop's order, as
//! does the loop's end. The take and the give-back each have the screen a USB capture's has. While
//! the Map is up the loop reads the receiver as often as `[pager] map-refresh` says and hands the
//! Map what it reports.
//!
//! **A Map redraws as `[pager] map-refresh` says while the position moves** (`wartui_pager::pace`,
//! whose `//!` says why here). A snapshot, a running capture's trail and Map on Home's receiver
//! do all their other work at once, the LED, the camera, and the territories' and streets' reads
//! included; only laying out and sending the frame waits, for a timer the loop runs beside the
//! buttons. Every other event draws at once, a keep's end that such an event brings included.
//!
//! **At launch the loop removes any `.upload` directory a killed upload left in the loot**
//! (`upload::remove_leftovers`), after the first frame and before the first button is read, when
//! no upload of this process has started. A directory whose pid is a live process other than this
//! one stays: a second instance, started over SSH, may be mid-upload. The cleanup is awaited, not spawned beside the loop, since a concurrent one
//! could delete a directory an upload this process had just started created. It takes
//! milliseconds, and a stop signal meanwhile is handled once the loop starts, because `Terminate`
//! was built first. The log says what went; the screen says nothing.
//!
//! **A delete is refused while an upload is under way, or a canceled prepare's thread lives**,
//! since both read captures and an upload's page can be closed. No capture runs while Captures is
//! up, so a delete never meets one. The delete runs on a blocking thread, then the captures are
//! read again and the notice says what went; on Captures a notice stays until A or B, so it is
//! read. If the captures cannot be read again, Home's notice says what went and why.
//!
//! **The captures are read on a thread of their own** (`captures::spawn_read`, whose `//!` says
//! why), which sends the list on a channel the loop reads beside the buttons. Opening Captures and
//! a delete put a reading screen up until the list arrives; an upload's end reads them again behind
//! the list. `UiState::captures_read` drops a read it no longer waits for.

use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use pagerctl::{Event, Pager};
use tokio::sync::{mpsc, watch};
use wartui_app::disk::DiskSpace;
use wartui_app::follow::{FIRST_EPOCH, Follow, Trail, follow};
use wartui_app::ops::{self, NotReady};
use wartui_app::session::Session;
use wartui_app::settings::{
    self, Config, Link, PagerKeepRadius, PagerMapRefresh, PagerSavedStreets, PagerScreen,
    PagerWifiMode, Settings, SettingsStore,
};
use wartui_app::territory::Client;
use wartui_app::territory::step::{KeepAsk, KeepOutcome, KeepReport};
use wartui_app::upload::{CANCEL_WAIT, Endpoints, remove_leftovers};
use wartui_app::view::View;
use wartui_app::zone;
use wartui_bridge::ble::BleTransport;
use wartui_bridge::remember::BridgeMemory;
use wartui_bridge::serial::SerialTransport;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::spec::BridgeSpec;
use wartui_bridge::{BridgeInfo, LinkEvent, LinkHandle, TransportError};
use wartui_central::CentralRadio;
use wartui_core::engine::Snapshot;
use wartui_core::space::FreeSpace;
use wartui_desktop::Terminate;
use wartui_desktop::config::ConfigFile;
use wartui_pager::adapter::{self, Adapter, Keeper, Purpose, Ready, Taking};
use wartui_pager::awake::Awake;
use wartui_pager::capture::{
    self, Borrowed, HomeGps, LOOT_DIR, NotStarted, Over, Receiver, Summary,
};
use wartui_pager::captures;
use wartui_pager::device::{Device, Request};
use wartui_pager::fonts::Fonts;
use wartui_pager::keep;
use wartui_pager::lights::Lights;
use wartui_pager::map::{Projected, World};
use wartui_pager::pace::Pace;
use wartui_pager::pairing::{News, Pairing, Wanted};
use wartui_pager::screen;
use wartui_pager::source::{PagerBluetooth, PagerWifi};
use wartui_pager::steer::{self, steer};
use wartui_pager::streets::{self, Streets};
use wartui_pager::territory::{self, Fetch, Overlay};
use wartui_pager::ui::{
    Borrow, Effect, HomeItem, HomeLink, MapScreen, Page, PageStage, PairPage, Screen, Target, Tone,
    UiState,
};
use wartui_pager::upload::{Reported, Request as UploadRequest, Upload};
use wartui_pager::wording;
use wartui_proto::plan::MAX_NODES;

/// How long one wait for the device's `Ready` runs before it is begun again.
const READY_WITHIN: Duration = Duration::from_secs(5);

/// How long one wait for a Bluetooth device's `Ready` runs with nothing to say before it is begun
/// again. The driver scans on underneath, so it restarts nothing.
const BLUETOOTH_READY_WITHIN: Duration = Duration::from_secs(60);

/// The longest the app goes on giving back through the helper once a stop signal interrupts it.
const SIGNAL_REST_WITHIN: Duration = Duration::from_millis(500);

/// Presses and releases queued for the loop.
const BUTTON_QUEUE: usize = 16;

/// What the command line asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    /// `--sim N`: the simulator, with this many nodes. `None` runs over what Home's Link shows.
    sim: Option<u8>,
    /// `--config PATH`: `wartui.toml`.
    config: Option<PathBuf>,
    /// `--log-file PATH`: where the logs go.
    log_file: Option<PathBuf>,
    /// `--hold-adapter`: this process is the helper that borrows the Pager's settings and adapter.
    hold_adapter: bool,
}

/// The flags in `args`, the program's name left out.
fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let flag = flag.to_string_lossy().into_owned();
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--sim" => {
                let n = value()?;
                let nodes = n
                    .to_str()
                    .and_then(|n| n.parse::<u8>().ok())
                    .filter(|&n| usize::from(n) <= MAX_NODES)
                    .ok_or_else(|| format!("--sim takes 0 to {MAX_NODES} nodes, not {n:?}"))?;
                parsed.sim = Some(nodes);
            }
            "--config" => parsed.config = Some(PathBuf::from(value()?)),
            "--log-file" => parsed.log_file = Some(PathBuf::from(value()?)),
            "--hold-adapter" => parsed.hold_adapter = true,
            _ => {
                return Err(format!(
                    "unknown argument {flag:?}: wartui-pager takes --sim N, --config PATH and --log-file PATH"
                ));
            }
        }
    }
    if parsed.hold_adapter && (parsed.sim.is_some() || parsed.config.is_some()) {
        return Err("--hold-adapter takes --log-file PATH and nothing else".to_owned());
    }
    Ok(parsed)
}

/// `--hold-adapter`: hold what the app asks for until standard input ends, then give it back.
fn hold_adapter(args: &Args) -> ExitCode {
    // A log that cannot be opened stops nothing: the adapter matters more.
    let path = args.log_file.as_deref();
    let version = env!("WARTUI_VERSION");
    let log = wartui_desktop::log::to_file(path, "wartui-pager's adapter helper", version);
    let given_back = adapter::helper();
    tracing::info!(given_back, "exiting");
    drop(log);
    if given_back { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// The payload's licenses file, beside this binary: `tools/pager/package.sh` writes it.
const LICENSES_FILE: &str = "licenses.txt";

/// The licenses page, from the payload's licenses file beside this binary, which `payload.sh` runs
/// from the payload's directory. Read and wrapped on the loop, once per opening: the file is a few
/// hundred KB, and the buttons and the other channels queue meanwhile. A file that cannot be read
/// gives a page that says so, and why goes to the log alone.
fn read_licenses(fonts: &Fonts) -> Page {
    let path = std::env::current_exe().map(|exe| exe.with_file_name(LICENSES_FILE));
    match path.and_then(std::fs::read) {
        // Lossy, so a stray byte costs one character rather than the page.
        Ok(bytes) => screen::licenses_page(fonts, &String::from_utf8_lossy(&bytes)),
        Err(error) => {
            tracing::warn!(%error, file = LICENSES_FILE, "the licenses file could not be read");
            screen::licenses_unread_page()
        }
    }
}

/// Whether `SQLITE_TMPDIR` needs setting: it is unset or empty in the environment `lookup` reads.
fn temp_dir_needed(lookup: impl Fn(&str) -> Option<OsString>) -> bool {
    lookup("SQLITE_TMPDIR").is_none_or(|value| value.is_empty())
}

/// Replaces the process with itself under `SQLITE_TMPDIR=LOOT_DIR`. Returns only on failure.
fn reexec_with_temp_dir() {
    use std::os::unix::process::CommandExt;
    if let Err(error) = std::fs::create_dir_all(LOOT_DIR) {
        eprintln!("Error: cannot create {LOOT_DIR}: {error}");
        return;
    }
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            eprintln!("Error: cannot find this program to restart it: {error}");
            return;
        }
    };
    let error = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env("SQLITE_TMPDIR", LOOT_DIR)
        .exec();
    eprintln!("Error: cannot restart with SQLITE_TMPDIR: {error}");
}

fn main() -> ExitCode {
    let args = match parse(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("Error: {error}");
            return ExitCode::from(2);
        }
    };
    if args.hold_adapter {
        return hold_adapter(&args);
    }
    if temp_dir_needed(|name| std::env::var_os(name)) {
        reexec_with_temp_dir();
    }
    // Held for the whole process: dropping the guard stops the writer thread.
    let log = match wartui_desktop::log::to_file(
        args.log_file.as_deref(),
        "wartui-pager",
        env!("WARTUI_VERSION"),
    ) {
        Ok(log) => log,
        Err(error) => {
            let path = args.log_file.as_deref().unwrap_or_else(|| Path::new(""));
            eprintln!("Error: opening the log file {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let code = with_pager(&args);
    tracing::info!(?code, "exiting");
    drop(log);
    code
}

/// Open the Pager and its threads, run the loop on a runtime, then give the screen back.
fn with_pager(args: &Args) -> ExitCode {
    let fonts = match Fonts::load() {
        Ok(fonts) => fonts,
        Err(error) => {
            tracing::error!(%error, "loading the font");
            eprintln!("Error: loading the font: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pager = match Pager::open() {
        Ok(pager) => pager,
        Err(error) => {
            tracing::error!(%error, "opening the Pager's screen");
            eprintln!("Error: opening the Pager's screen: {error}");
            return ExitCode::FAILURE;
        }
    };
    let (buttons_tx, buttons) = mpsc::channel(BUTTON_QUEUE);
    let device = Device::spawn(pager, fonts.clone(), buttons_tx);
    let runtime =
        match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
            Ok(runtime) => runtime,
            Err(error) => {
                device.stop();
                tracing::error!(%error, "starting the async runtime");
                eprintln!("Error: starting the async runtime: {error}");
                return ExitCode::FAILURE;
            }
        };
    let pager: Own = match load_saved(args) {
        Ok((saved, _)) => {
            let pager = &saved.pager;
            (
                pager.screen(),
                pager.territories(),
                pager.streets(),
                pager.map_refresh(),
                pager.saved_streets(),
                pager.keep_radius(),
            )
        }
        Err(error) => {
            tracing::warn!(error, "the screen stays the Pager's own");
            let map_refresh = PagerMapRefresh::default();
            let (saved_streets, keep_radius) =
                (PagerSavedStreets::default(), PagerKeepRadius::default());
            (PagerScreen::Normal, true, true, map_refresh, saved_streets, keep_radius)
        }
    };
    // Held after the runtime, so a panic's unwind gives the level back before it waits on anything.
    let awake = Awake::start(pager.0);
    let clean = runtime.block_on(run(args, &fonts, &device, &awake, pager, buttons));
    awake.stop();
    device.stop();
    tracing::info!("the Pager's screen and buttons stopped");
    // Not waited on: what is left is a blocking call nobody awaits.
    runtime.shutdown_background();
    tracing::info!("runtime shut down");
    if clean { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// The Pager's own rows in force at launch: `screen`, `territories`, `streets`, `map refresh`,
/// `saved streets` and `offline radius`.
type Own = (PagerScreen, bool, bool, PagerMapRefresh, PagerSavedStreets, PagerKeepRadius);

/// A running capture, its snapshots, and what it borrowed to run.
struct Running {
    session: Session,
    snapshots: watch::Receiver<Arc<Snapshot>>,
    /// The capture file.
    path: PathBuf,
    /// For the stop to give back.
    borrowed: Option<Borrowed>,
    /// What it runs over.
    over: Over,
    /// The search for a receiver on the USB-A port, which a stop drops first. The simulator's
    /// capture has none.
    receiver: Option<Receiver>,
    /// The Pager's Wi-Fi source, when `[pager] wifi` was not off at the start. A stop drops it
    /// after the capture's stop, so it never delays the commit.
    wifi: Option<PagerWifi>,
    /// The Pager's Bluetooth source, when `[pager] bluetooth` was on at the start of a WiFi + BT
    /// capture. A stop drops it once the capture has committed, ahead of the adapter's give-back.
    bluetooth: Option<PagerBluetooth>,
}

/// The capture Home's Start asked for, until it runs.
struct Asked {
    /// What it runs over.
    over: Over,
    settings: Settings,
    /// The settings as loaded at the start.
    saved: Config,
    /// Scan Bluetooth beside Wi-Fi, as Home picked.
    bluetooth: bool,
}

/// A capture waiting for the device to announce itself.
struct Connecting {
    link: LinkHandle,
    /// How the device is reached.
    via: Link,
    asked: Asked,
    borrowed: Option<Borrowed>,
}

/// What the helper takes for.
enum Then {
    /// A capture over a link, or with no device.
    Capture(Asked),
    /// A pairing with the device near, or with `preferred` when several are.
    Pair { preferred: Option<BridgeSpec> },
    /// Map on Home, on a GPS receiver on the USB-A port.
    Map,
}

/// A pairing, or its result, and the adapter it ran on.
struct Paired {
    pairing: Pairing,
    adapter: Box<Adapter>,
}

/// Where the loop is.
enum Phase {
    /// No capture.
    Idle,
    /// What a capture, a pairing or Map on Home borrows is being taken.
    Taking(Box<(Taking, Then)>),
    /// Pairing, or showing how it ended.
    Pairing(Box<Paired>),
    /// Waiting for the device to announce itself.
    Connecting(Box<Connecting>),
    /// A capture runs.
    Running(Box<Running>),
    /// The capture did not start: what it held, let go when Home comes back.
    Refused { link: Option<Box<LinkHandle>>, borrowed: Option<Borrowed> },
    /// Map on Home is up, with no capture, on its receiver.
    Mapping(Box<HomeGps>),
}

impl Phase {
    /// What it borrows through the helper, which takes seconds to give back.
    fn borrows(&self) -> Option<Borrow> {
        let borrowed = match self {
            Self::Idle => return None,
            Self::Taking(taking) => return Some(taking.1.borrows()),
            Self::Pairing(_) => return Some(Borrow::Bluetooth),
            Self::Mapping(_) => return Some(Borrow::Settings),
            Self::Connecting(connecting) => &connecting.borrowed,
            Self::Running(running) => &running.borrowed,
            Self::Refused { borrowed, .. } => borrowed,
        };
        borrowed.as_ref().map(borrows)
    }

    /// Let go of what it holds, with no capture running. Returns what may not be back, as the
    /// operator reads it.
    async fn let_go(self, signal: bool) -> Option<String> {
        match self {
            Self::Idle | Self::Running(_) => None,
            // Dropped, it closes the helper's input, which is all that can wait for.
            Self::Taking(_) if signal => None,
            Self::Taking(taking) => taking.0.cancel().await.err(),
            Self::Pairing(paired) => {
                let Paired { pairing, adapter } = *paired;
                drop(pairing);
                capture::give_back(Some(Borrowed::Adapter(adapter)), signal).await
            }
            Self::Connecting(connecting) => {
                capture::let_go(Some(connecting.link), connecting.borrowed, signal).await
            }
            Self::Refused { link, borrowed } => {
                capture::let_go(link.map(|link| *link), borrowed, signal).await
            }
            Self::Mapping(gps) => gps.stop(signal).await,
        }
    }
}

/// The loop: draw, then wait for a press, a new snapshot, the device or a stop signal. `screen` is
/// what `awake` keeps the Pager's screen at as it starts, `territories` whether a Map shows
/// WDGWars territories, `streets` whether it draws streets, `map_refresh` how often it redraws as
/// the position moves, `saved_streets` how much of the streets stays saved, and `keep_radius` how
/// far a keep for offline reaches. Returns whether every capture stopped cleanly.
async fn run(
    args: &Args,
    fonts: &Fonts,
    device: &Device,
    awake: &Awake,
    (screen, territories, streets, map_refresh, saved_streets, keep_radius): Own,
    mut buttons: mpsc::Receiver<Event>,
) -> bool {
    // Built once, before the loop, so no signal falls between two streams (`Terminate`'s `//!`).
    let mut terminate = Terminate::new();
    let (reports_tx, mut reports) = mpsc::unbounded_channel();
    let mut upload = Upload::new(Endpoints::live(), reports_tx);
    let (exports_tx, mut exports) = mpsc::unbounded_channel();
    // The captures' reads (`captures`' `//!`). One under way at exit is not waited for: it only
    // reads, and its send fails once this is dropped.
    let (reads_tx, mut reads) = mpsc::unbounded_channel();
    let mut ui = UiState::new();
    ui.pager_screen = screen;
    ui.pager_territories = territories;
    ui.pager_streets = streets;
    ui.pager_map_refresh = map_refresh;
    ui.pager_saved_streets = saved_streets;
    ui.pager_keep_radius = keep_radius;
    let mut phase = Phase::Idle;
    let mut view: Option<View> = None;
    let mut lights = Lights::new();
    let mut clean = true;
    // A Pager with no input to read ends its input thread at once; a stop signal still ends the
    // capture.
    let mut reading = true;
    let mut signal = false;
    // Each frame first puts a notice too long for Home's lines on a page of its own (`ui`'s `//!`).
    let draw = |ui: &mut UiState, view: Option<&View>| {
        let now = view.map(|view| view.now_ms);
        ui.page_notice(now, |link, text, tone| screen::home_notice_page(fonts, link, text, tone));
        device.send(Request::Frame(screen::draw(ui, view, fonts)));
    };
    let keeper = Keeper::new(args.log_file.as_deref());
    // The Map's trail, read by its own task only while the Map is up (the module's `//!`).
    let (asked_tx, asked) = watch::channel(Follow::first());
    let (trail_tx, mut trails) = watch::channel(Trail::empty(FIRST_EPOCH, 0));
    let (followed_tx, mut followed) = mpsc::unbounded_channel();
    let follower = tokio::spawn(follow(asked, trail_tx, move |report| {
        // Closed only as the loop ends, when no Map is left to tell.
        let _ = followed_tx.send(report);
    }));
    let mut projected = Projected::default();
    // The Map's WDGWars territories (the module's `//!`).
    let (news_tx, mut news) = mpsc::unbounded_channel();
    let mut overlay = Overlay::new();
    let mut territory = Territory {
        path: wartui_desktop::config::state_dir().map(|dir| dir.join(territory::FILE)),
        client: None,
        news: news_tx,
    };
    // The Map's streets (`streets`' `//!`).
    let (street_news_tx, mut street_news) = mpsc::unbounded_channel();
    // Built on, so a launch with streets off deletes any saved ones too.
    let mut street_overlay = Streets::new(true);
    // The streets' trim, kept from one Map frame to the next (`screen::StreetTrim`).
    let mut street_trim = screen::StreetTrim::default();
    let mut street = Street {
        dir: wartui_desktop::config::state_dir().map(|dir| dir.join(streets::DIR)),
        client: Arc::new(streets::Client::new(streets::fetch::OPENFREEMAP)),
        news: street_news_tx,
    };
    // A keep for offline (`keep`'s `//!`). An area a promote cut short set aside goes back first.
    if let Some(root) = &street.dir
        && let Err(error) = streets::kept::recover(root)
    {
        tracing::warn!(kind = %error.kind(), "putting back the streets kept for offline use");
    }
    let (keep_news_tx, mut keep_news) = mpsc::unbounded_channel();
    let mut keeping = Keeping {
        run: None,
        area: None,
        client: None,
        streets: street.dir.clone(),
        territories: territory.path.clone(),
        news: keep_news_tx,
    };
    // When Map on Home's receiver is read, and when a Map redraws as the position moves (the
    // module's `//!`).
    let mut home_gps = home_gps_timer(ui.pager_map_refresh);
    let mut pace = Pace::default();
    // A link picked on Home that could not be saved.
    let mut unsaved = None;
    ui.link = shown_link(args, unsaved, ui.link);
    let mut at_home = true;
    draw(&mut ui, None);
    remove_leftover_uploads().await;
    if keeper.abandoned() {
        tracing::warn!("an earlier run left something taken");
        ui.screen = Screen::Returning(Borrow::Settings);
        draw(&mut ui, None);
        match returned(keeper.recover(), (&mut terminate, &mut buttons)).await {
            Some(recovered) => ui.home(recovered.err()),
            None => signal = true,
        }
        draw(&mut ui, None);
    }
    while !signal {
        let hold_due =
            ui.hold_due().map(|ms| tokio::time::Instant::from_std(device.instant_at(ms)));
        let map_up = matches!(ui.screen, Screen::Map(_));
        let mapping = map_up && matches!(phase, Phase::Mapping(_));
        // Off once drawn: the arm falls through to the draw below, which pays what is owed.
        let map_due = if map_up { pace.due(ui.pager_map_refresh.interval()) } else { None };
        let map_due = map_due.map(|ms| tokio::time::Instant::from_std(device.instant_at(ms)));
        // Whether what is heard moves the Map only as the position does: its redraw is paced.
        let mut paced = false;
        let territory_due = overlay.wake_at().map(tokio::time::Instant::from_std);
        let street_due = street_overlay.wake_at().map(tokio::time::Instant::from_std);
        tokio::select! {
            event = buttons.recv(), if reading => {
                let Some(event) = event else {
                    tracing::warn!("the Pager's buttons are not being read");
                    reading = false;
                    continue;
                };
                let before = (ui.pager_screen, ui.pager_map_refresh);
                match ui.on_input(event.button, event.kind, event.ms, view.as_ref()) {
                    Effect::None => continue,
                    Effect::Redraw => {}
                    Effect::Quit => {
                        if ui.exits(upload.page().stage) {
                            break;
                        }
                    }
                    Effect::SaveLink(link) => {
                        let saved = save_link(args, link);
                        unsaved = (!saved).then_some(link);
                        if !saved {
                            ui.say(wording::LINK_UNSAVED.to_owned(), None);
                        }
                    }
                    Effect::Pair => phase = begin_pairing(args, &keeper, &mut ui),
                    // From the result of the last one, on the same adapter.
                    Effect::PairAgain(found) => {
                        if let Phase::Pairing(paired) = &mut phase {
                            let radio = paired.adapter.radio();
                            paired.pairing = Pairing::start(radio, Wanted::Again(found));
                        }
                    }
                    Effect::StartCapture { bluetooth } => {
                        draw(&mut ui, None);
                        phase = begin(args, &keeper, &mut ui, bluetooth);
                        if let Phase::Running(running) = &phase {
                            view = Some(first_view(running, &mut ui, &mut lights, device));
                        }
                    }
                    Effect::CancelConnect | Effect::Home => {
                        view = None;
                        let held = std::mem::replace(&mut phase, Phase::Idle);
                        let waits = (&mut terminate, &mut buttons);
                        signal = go_home(held, None, &mut ui, &draw, waits).await;
                    }
                    Effect::StopCapture => {
                        if let Phase::Running(running) = std::mem::replace(&mut phase, Phase::Idle)
                        {
                            draw(&mut ui, None);
                            let waits = (&mut terminate, &mut buttons);
                            let (summary, signalled) = stop(*running, &mut ui, &draw, waits).await;
                            signal = signalled;
                            clean &= !summary.failed;
                            ui.stopped(summary);
                            // A signal leaves the LED to whoever sent it (the module's `//!`).
                            if !signal {
                                device.send(lights.finish());
                            }
                        }
                        view = None;
                    }
                    Effect::OpenHomeMap => {
                        if matches!(phase, Phase::Idle) {
                            phase = take(&keeper, Then::Map, &mut ui);
                        } else {
                            // Home is up only with nothing held: never left on Readying.
                            ui.screen = Screen::Home { cursor: HomeItem::Map };
                        }
                    }
                    Effect::CloseHomeMap => {
                        if matches!(phase, Phase::Mapping(_)) {
                            let held = std::mem::replace(&mut phase, Phase::Idle);
                            let waits = (&mut terminate, &mut buttons);
                            signal = go_home(held, None, &mut ui, &draw, waits).await;
                            on_map_item(&mut ui);
                        }
                    }
                    Effect::OpenCaptures { cursor } => {
                        let ticket = ui.read_captures(cursor, None);
                        captures::spawn_read(PathBuf::from(LOOT_DIR), ticket, reads_tx.clone());
                    }
                    Effect::Delete { captures, exports, cursor } => {
                        // An upload reads its captures, and can outlive its screen. A canceled
                        // prepare is idle, but its thread reads on until its report arrives.
                        let said = if upload.under_way() || upload.prepare_lives() {
                            wording::DELETE_UPLOADING.to_owned()
                        } else {
                            let deleted = tokio::task::spawn_blocking(move || {
                                wartui_app::capture::delete(Path::new(LOOT_DIR), &captures, &exports)
                            })
                            .await;
                            match deleted {
                                Ok(deleted) => {
                                    for (path, error) in &deleted.failures {
                                        tracing::warn!(
                                            path = %path.display(),
                                            %error,
                                            "not deleted"
                                        );
                                    }
                                    wording::deleted(&deleted)
                                }
                                Err(error) => {
                                    tracing::error!(%error, "the delete's thread ended");
                                    wording::DELETE_STOPPED.to_owned()
                                }
                            }
                        };
                        let ticket = ui.read_captures(cursor, Some(said));
                        captures::spawn_read(PathBuf::from(LOOT_DIR), ticket, reads_tx.clone());
                    }
                    Effect::Upload(target) => {
                        begin_upload(target, args, &mut upload, &mut ui);
                    }
                    Effect::SendUpload => {
                        upload.send();
                        ui.upload_page(upload.page());
                    }
                    Effect::CancelUpload => {
                        upload.cancel();
                        ui.upload_page(upload.page());
                    }
                    Effect::StopUpload => {
                        upload.stop();
                        ui.upload_page(upload.page());
                    }
                    Effect::Export(path) => match load_saved(args) {
                        Ok((config, _)) => {
                            captures::spawn_export(path, config.excluded_ssids, exports_tx.clone());
                        }
                        Err(error) => ui.exported(captures::not_exported(error)),
                    },
                    Effect::OpenOwnSettings => match load_saved(args) {
                        Ok((saved, _)) => steer::open_own(&mut ui, &saved),
                        Err(error) => {
                            ui.home(Some(error));
                            ui.screen = Screen::Home { cursor: HomeItem::Settings };
                        }
                    },
                    Effect::SaveOwnSettings => match load_settings(args) {
                        Ok((_, settings)) => steer::save_own(&mut ui, &settings),
                        // The screen stays open with its edits, for another A.
                        Err(error) => ui.say(error, None),
                    },
                    Effect::OpenLicenses => ui.licenses(read_licenses(fonts)),
                    Effect::OpenKeep => keeping.survey(args, &ui),
                    Effect::StartKeep => keeping.start(args, &mut ui, &mut overlay),
                    Effect::CancelKeep => keeping.cancel(),
                    Effect::OpenKeptAreas => {
                        // The page says it reads them until they are in.
                        draw(&mut ui, None);
                        read_areas(street.dir.clone(), &mut ui).await;
                    }
                    Effect::RemoveArea(id) => {
                        // Refused while a keep runs, here as on the page.
                        if keeping.run.is_none() {
                            remove_area(street.dir.clone(), id, &mut ui, &mut street_overlay).await;
                        }
                    }
                    effect => {
                        if let Phase::Running(running) = &phase {
                            let snapshot = running.snapshots.borrow().clone();
                            let controls = running.session.controls();
                            steer(&mut ui, effect, &controls, &snapshot, running.over.shown());
                        }
                    }
                }
                if ui.pager_screen != before.0 {
                    awake.set(ui.pager_screen);
                }
                if ui.pager_map_refresh != before.1 {
                    home_gps = home_gps_timer(ui.pager_map_refresh);
                }
            }
            heard = heard(&mut phase) => match heard {
                Heard::Snapshot(Ok(())) => {
                    let Phase::Running(running) = &mut phase else { continue };
                    let snapshot = running.snapshots.borrow_and_update().clone();
                    ui.power_answer(&snapshot);
                    ui.rate_of(&snapshot);
                    let shown = View::of(&snapshot, running.over.shown());
                    view = Some(lit(shown, &mut lights, device));
                    paced = true;
                }
                // The engine stopped on its own: the same stop as the button's.
                Heard::Snapshot(Err(_)) => {
                    let Phase::Running(running) = std::mem::replace(&mut phase, Phase::Idle)
                    else {
                        continue;
                    };
                    ui.screen = Screen::Stopping;
                    draw(&mut ui, None);
                    let waits = (&mut terminate, &mut buttons);
                    let (summary, signalled) = stop(*running, &mut ui, &draw, waits).await;
                    signal = signalled;
                    clean &= !summary.failed;
                    ui.stopped(summary);
                    if !signal {
                        device.send(lights.finish());
                    }
                    view = None;
                }
                // No device yet, and nothing new to say.
                Heard::Ready(Ok(None)) => continue,
                Heard::Ready(Ok(Some(info))) => {
                    let Phase::Connecting(connecting) = std::mem::replace(&mut phase, Phase::Idle)
                    else {
                        continue;
                    };
                    let Connecting { link, asked, borrowed, .. } = *connecting;
                    phase = start(Some(link), Some(info), asked, borrowed, &mut ui);
                    if let Phase::Running(running) = &phase {
                        view = Some(first_view(running, &mut ui, &mut lights, device));
                    }
                }
                Heard::Ready(Err(NotReady::Closed)) => {
                    let held = std::mem::replace(&mut phase, Phase::Idle);
                    let why = Some(wording::not_ready(&NotReady::Closed));
                    let waits = (&mut terminate, &mut buttons);
                    signal = go_home(held, why, &mut ui, &draw, waits).await;
                }
                // The transport retries: say why, and wait again.
                Heard::Ready(Err(why)) => ui.say(wording::not_ready(&why), None),
                Heard::Taken(Ok(ready)) => {
                    let Phase::Taking(taking) = std::mem::replace(&mut phase, Phase::Idle) else {
                        continue;
                    };
                    let (_, then) = *taking;
                    phase = match proceed(*ready, then, &mut ui) {
                        Ok(phase) => phase,
                        Err((held, why)) => {
                            let why = Some(why);
                            let waits = (&mut terminate, &mut buttons);
                            signal = go_home(held, why, &mut ui, &draw, waits).await;
                            Phase::Idle
                        }
                    };
                    // A capture with no device runs already.
                    if let Phase::Running(running) = &phase {
                        view = Some(first_view(running, &mut ui, &mut lights, device));
                    }
                }
                Heard::Taken(Err(why)) => {
                    let map =
                        matches!(&phase, Phase::Taking(taking) if matches!(taking.1, Then::Map));
                    let held = std::mem::replace(&mut phase, Phase::Idle);
                    let waits = (&mut terminate, &mut buttons);
                    signal = go_home(held, Some(why), &mut ui, &draw, waits).await;
                    if map {
                        on_map_item(&mut ui);
                    }
                }
                Heard::Pairing(News::Step(step)) => ui.pair_step(&step),
                Heard::Pairing(News::Ended(ended)) => ui.pair_ended(&ended),
            },
            Some(report) = reports.recv() => {
                match upload.on_report(report) {
                    Reported::Ignored => {}
                    Reported::Changed => {
                        if !ui.upload_page(upload.page()) {
                            continue;
                        }
                    }
                    Reported::Finished { failed, unsent } => {
                        ui.upload_page(upload.page());
                        let now_ms = view.as_ref().map(|view| view.now_ms);
                        ui.upload_ended(&failed, &unsent, now_ms);
                    }
                }
            }
            Some(page) = exports.recv() => ui.exported(page),
            Some((ticket, read)) = reads.recv() => {
                if !ui.captures_read(ticket, read) {
                    continue;
                }
            }
            () = sleep_until(hold_due), if hold_due.is_some() => {
                match ui.on_tick(device.input_ms()) {
                    Effect::None => continue,
                    Effect::OpenKeep => keeping.survey(args, &ui),
                    _ => {}
                }
            }
            () = sleep_until(map_due), if map_due.is_some() => {}
            Some(said) = keep_news.recv() => {
                let ended = keeping.heard(said, &mut ui, &mut overlay, &mut street_overlay);
                if let Some(end) = ended {
                    ui.keep_ended(end, device.input_ms());
                    if matches!(ui.screen, Screen::Keep(_)) {
                        keeping.survey(args, &ui);
                    }
                    if matches!(ui.screen, Screen::KeptAreas(_)) {
                        read_areas(street.dir.clone(), &mut ui).await;
                    }
                }
            }
            _ = home_gps.tick(), if mapping => {
                let Phase::Mapping(gps) = &phase else { continue };
                if !ui.heard(gps.gps(), jiff::Timestamp::now().as_millisecond()) {
                    continue;
                }
                paced = true;
            }
            Some(said) = news.recv() => match said {
                territory::News::Fetching => overlay.fetching(),
                territory::News::Fetched(fetch) => {
                    if let Some(error) = overlay.fetched(fetch, std::time::Instant::now()) {
                        // The error names the URL without its query (`wartui_app::territory`).
                        tracing::warn!(%error, "fetching WDGWars territories");
                    }
                }
                territory::News::Read(layer) => overlay.read(layer),
                territory::News::Unread => overlay.unread(),
            },
            () = sleep_until(territory_due), if territory_due.is_some() => {}
            Some(said) = street_news.recv() => match said {
                streets::News::Read(read) => street_overlay.read(read),
                streets::News::Unread => street_overlay.unread(),
                streets::News::Fetched(fetch) => {
                    let now = std::time::Instant::now();
                    if let Some(failure) = street_overlay.fetched(fetch, now) {
                        // Its kind, host and why: never the tile (`streets::fetch`).
                        tracing::warn!(%failure, "map request failed");
                    }
                }
            },
            () = sleep_until(street_due), if street_due.is_some() => {}
            Some(report) = followed.recv() => {
                if !ui.followed(report) {
                    continue;
                }
            }
            changed = trails.changed(), if map_up => {
                if changed.is_err() {
                    continue;
                }
                let trail = trails.borrow_and_update();
                projected.update(trail.epoch(), trail.closed(), trail.open());
                // A finished capture's trail is read once: it shows as it arrives.
                paced = matches!(phase, Phase::Running(_));
            }
            () = terminate.recv() => {
                tracing::info!("stop signal received");
                signal = true;
                break;
            }
        }
        // An upload ended: Captures, up now or again, reads each site's new last upload.
        if let Some(ticket) = ui.refresh_captures() {
            captures::spawn_read(PathBuf::from(LOOT_DIR), ticket, reads_tx.clone());
        }
        if follow_map(&ui, &phase, &asked_tx) {
            // Another capture's trail: none until the follower publishes it.
            projected = Projected::default();
        }
        if matches!(ui.screen, Screen::Map(_)) {
            let asked = asked_tx.borrow().clone();
            if asked.visible {
                ui.reading(asked.epoch);
            }
            ui.locate(here(view.as_ref(), &projected));
            ui.bound(projected.extent());
            if let Phase::Mapping(gps) = &phase {
                ui.heard(gps.gps(), jiff::Timestamp::now().as_millisecond());
            }
        }
        if let Some(end) = keeping.steer(&ui, overlay.busy(), (&street_overlay, &street.client)) {
            keeping.end(end, &mut overlay);
            ui.keep_ended(end, device.input_ms());
            paced = false;
        }
        territory.steer(args, &ui, &mut overlay);
        street.steer(&ui, &mut street_overlay);
        // A run may have saved its link, and the file is the operator's to edit meanwhile.
        let home = matches!(ui.screen, Screen::Home { .. } | Screen::HomeNotice { .. });
        if home && !at_home {
            ui.link = shown_link(args, unsaved, ui.link);
        }
        at_home = home;
        match &ui.screen {
            Screen::Map(map) => {
                // Read before the layout, so the interval does not grow by what a frame takes.
                let now = device.input_ms();
                // A Map that was not up before is drawn at once, whatever put it up.
                if map_up && paced && !pace.moved(now, ui.pager_map_refresh.interval()) {
                    continue;
                }
                pace.drew(now);
                let line = ui.keep_line();
                let frame = screen::draw_map_with(
                    map,
                    view.as_ref(),
                    &projected,
                    (&overlay, &street_overlay),
                    (&mut street_trim, line.as_deref()),
                    fonts,
                );
                device.send(Request::Frame(frame));
            }
            _ => {
                pace.reset();
                draw(&mut ui, view.as_ref());
            }
        }
    }
    // Dropped, its request channel ends the follower, which drops any read under way.
    drop(asked_tx);
    // A fetch under way commits nothing once canceled; a keep's jobs stop at their next check.
    keeping.cancel();
    overlay.close();
    street_overlay.close();
    // First, and not waited for: the capture's commit can outlast a stop signal's second.
    awake.set(PagerScreen::Normal);
    match phase {
        Phase::Running(running) => {
            ui.screen = Screen::Stopping;
            draw(&mut ui, None);
            let Running { session, path, over, borrowed, receiver, wifi, bluetooth, .. } = *running;
            drop(receiver);
            let (mut summary, link) = capture::commit(session, &path).await;
            // It may listen on the adapter that goes back next.
            drop(bluetooth);
            capture::release(&mut summary, link, over, borrowed, signal).await;
            // Last: its thread may be mid-request, and a signal leaves a second for all of it.
            drop(wifi);
            clean &= !summary.failed;
        }
        other => {
            other.let_go(signal).await;
        }
    }
    // Exit lets a prepare delete what it built; a signal has no time to (the module's `//!`).
    if !signal && upload.cancel_prepare() {
        ui.screen = Screen::StoppingUpload;
        draw(&mut ui, None);
        let ended = async {
            while upload.prepare_lives() {
                let Some(report) = reports.recv().await else { break };
                upload.on_report(report);
            }
        };
        tokio::select! {
            waited = tokio::time::timeout(CANCEL_WAIT, ended) => {
                if waited.is_err() {
                    tracing::warn!("the upload's prepare did not stop; its files stay in the loot");
                }
            }
            () = terminate.recv() => {
                tracing::info!("stop signal received");
                signal = true;
            }
        }
    }
    // A signal stop leaves the LED to whoever sent the signal (the module's `//!`).
    if !signal {
        device.send(lights.finish());
    }
    if let Err(error) = follower.await {
        tracing::error!(%error, "the map's trail follower ended");
    }
    clean
}

/// What the loop holds for the Map's WDGWars territories beside the overlay.
struct Territory {
    /// `territories.db`, or `None` with no state directory, which shows none.
    path: Option<PathBuf>,
    /// The site's client, with the key, while a Map that shows territories is up.
    client: Option<Arc<Client>>,
    /// Where the jobs report.
    news: mpsc::UnboundedSender<territory::News>,
}

impl Territory {
    /// Open the overlay as a Map comes up and close it as the Map goes, and run the read and the
    /// fetch it asks for.
    fn steer(&mut self, args: &Args, ui: &UiState, overlay: &mut Overlay) {
        let Screen::Map(map) = &ui.screen else {
            if overlay.is_up() {
                overlay.close();
                self.client = None;
            }
            return;
        };
        if !overlay.is_up() {
            self.client = self.client(args, ui.pager_territories);
            overlay.open(self.client.is_some());
        }
        let (Some(path), Some(client)) = (&self.path, &self.client) else { return };
        let now = std::time::Instant::now();
        if let Some(ask) = overlay.camera(&map.camera, now) {
            let (path, news) = (path.clone(), self.news.clone());
            let read = tokio::task::spawn_blocking(move || territory::read(&path, &ask));
            tokio::spawn(async move {
                let said = match read.await {
                    Ok(layer) => territory::News::Read(layer),
                    Err(error) => {
                        tracing::error!(%error, "the territory read's thread ended");
                        territory::News::Unread
                    }
                };
                // Closed only as the loop ends, when no Map is left to tell.
                let _ = news.send(said);
            });
        }
        if let Some(ask) = overlay.due(now) {
            let (path, client, news) = (path.clone(), Arc::clone(client), self.news.clone());
            let fetching = self.news.clone();
            let job = tokio::task::spawn_blocking(move || {
                let now = jiff::Timestamp::now().as_second();
                territory::fetch(&path, &client, &ask, now, move || {
                    let _ = fetching.send(territory::News::Fetching);
                })
            });
            tokio::spawn(async move {
                let fetch = job.await.unwrap_or_else(|error| {
                    tracing::error!(%error, "the territory fetch's thread ended");
                    Fetch::Stopped
                });
                let _ = news.send(territory::News::Fetched(fetch));
            });
        }
    }

    /// The site's client, when the map shows territories: `on`, a state directory, and a WDGWars
    /// key in the config file, read now as an upload reads it.
    fn client(&self, args: &Args, on: bool) -> Option<Arc<Client>> {
        if !on || self.path.is_none() {
            return None;
        }
        // A config that does not load shows no territories; a start says why. Its error is not
        // logged: a toml error quotes the line, which can hold a key.
        let (saved, _) = load_saved(args).ok()?;
        let key = territory::key(&saved.api_keys, on)?;
        Some(Arc::new(Client::new(&Endpoints::live().wdgwars, key)))
    }
}

/// What the loop holds for the Map's streets beside the overlay.
struct Street {
    /// The saved tiles' directory, or `None` with no state directory, which draws none.
    dir: Option<PathBuf>,
    /// The tiles' host.
    client: Arc<streets::Client>,
    /// Where the jobs report.
    news: mpsc::UnboundedSender<streets::News>,
}

impl Street {
    /// Follow `[pager] streets`, deleting the saved tiles as it turns off, and `[pager]
    /// saved-streets`, trimming them as it shrinks; open the overlay as a Map comes up and close it
    /// as the Map goes; and run the read and the fetch it asks for.
    fn steer(&mut self, ui: &UiState, overlay: &mut Streets) {
        if let Some(clear) = overlay.turn(ui.pager_streets)
            && let Some(dir) = self.dir.clone()
        {
            tokio::task::spawn_blocking(move || streets::clear(&dir, &clear));
        }
        if let Some(trim) = overlay.size(ui.pager_saved_streets)
            && let Some(dir) = self.dir.clone()
        {
            tokio::task::spawn_blocking(move || streets::trim(&dir, &trim));
        }
        let Screen::Map(map) = &ui.screen else {
            if overlay.is_up() {
                overlay.close();
            }
            return;
        };
        if !overlay.is_up() {
            overlay.open();
        }
        let Some(dir) = &self.dir else { return };
        if let Some(tile) = overlay.camera(&map.camera) {
            let (dir, news) = (dir.clone(), self.news.clone());
            let read = tokio::task::spawn_blocking(move || {
                streets::read(&dir, tile, std::time::SystemTime::now())
            });
            tokio::spawn(async move {
                let said = match read.await {
                    Ok(read) => streets::News::Read(read),
                    Err(error) => {
                        tracing::error!(%error, "the street read's thread ended");
                        streets::News::Unread
                    }
                };
                // Closed only as the loop ends, when no Map is left to tell.
                let _ = news.send(said);
            });
        }
        if let Some(ask) = overlay.due(std::time::Instant::now()) {
            let (dir, client, news) = (dir.clone(), Arc::clone(&self.client), self.news.clone());
            let job = tokio::task::spawn_blocking(move || {
                streets::fetch(&dir, &client, &ask, std::time::SystemTime::now())
            });
            tokio::spawn(async move {
                let fetch = job.await.unwrap_or_else(|error| {
                    tracing::error!(%error, "the street fetch's thread ended");
                    streets::Fetch::Stopped
                });
                let _ = news.send(streets::News::Fetched(fetch));
            });
        }
    }
}

/// What a keep's jobs tell the loop.
enum KeepNews {
    /// What the Keep page of this generation shows, read.
    Surveyed(u32, keep::Survey),
    /// The territories planned this many requests.
    Planned(u32),
    /// The territories committed a request.
    Committed,
    /// The territories' job ended so.
    Territories(KeepReport),
    /// The streets' job has fetched this many of the tiles it fetches.
    Tiles(u32, u32),
    /// The streets' job ended so.
    Streets(keep::StreetsReport),
}

/// What the loop holds for a keep for offline (the module's `//!`).
struct Keeping {
    /// The keep under way.
    run: Option<keep::Run>,
    /// The area the keep under way keeps its streets into, and its record, until its streets' job
    /// starts.
    area: Option<(streets::kept::Target, streets::kept::Record)>,
    /// WDGWars' client, with the key read as the keep under way started, when it keeps territories.
    client: Option<Arc<Client>>,
    /// The streets' directory, or `None` with no state directory, which keeps none.
    streets: Option<PathBuf>,
    /// `territories.db`, or `None` with no state directory, which keeps none.
    territories: Option<PathBuf>,
    /// Where the jobs report.
    news: mpsc::UnboundedSender<KeepNews>,
}

impl Keeping {
    /// Read what the Keep page that is up shows, on a blocking thread. The WDGWars key is read now,
    /// as a Map reads it; a config that does not load reads as no key, and its error is not logged
    /// (`Territory::client`).
    fn survey(&self, args: &Args, ui: &UiState) {
        let Screen::Keep(page) = &ui.screen else { return };
        let keyed = load_saved(args)
            .ok()
            .and_then(|(saved, _)| territory::key(&saved.api_keys, true))
            .is_some();
        let circle = (page.center, ui.pager_keep_radius.meters());
        let generation = ui.keep_generation();
        let (streets, territories) = (self.streets.clone(), self.territories.clone());
        let news = self.news.clone();
        let read = tokio::task::spawn_blocking(move || {
            let now = std::time::SystemTime::now();
            keep::survey(streets.as_deref(), territories.as_deref(), circle, keyed, now)
        });
        tokio::spawn(async move {
            match read.await {
                // Closed only as the loop ends, when no page is left to tell.
                Ok(survey) => drop(news.send(KeepNews::Surveyed(generation, survey))),
                Err(error) => tracing::error!(%error, "the keep survey's thread ended"),
            }
        });
    }

    /// Start a keep around the Keep page's center, with nothing else running: the territories with
    /// their row on and a key, read now, and the streets with theirs on. The map's own territory
    /// fetch waits while the territories do.
    fn start(&mut self, args: &Args, ui: &mut UiState, overlay: &mut Overlay) {
        let Screen::Keep(page) = &ui.screen else { return };
        if self.run.is_some() {
            return;
        }
        let center = page.center;
        let meters = ui.pager_keep_radius.meters();
        let key = (ui.keeps_territories(page) && self.territories.is_some())
            .then(|| load_saved(args).ok())
            .flatten()
            .and_then(|(saved, _)| territory::key(&saved.api_keys, ui.pager_territories));
        let keyed = key.is_some();
        self.client = key.map(|key| Arc::new(Client::new(&Endpoints::live().wdgwars, key)));
        let order = keyed.then_some(keep::TerritoryOrder { center: page.center, meters });
        let plan = (ui.keeps_streets(page) && self.streets.is_some())
            .then(|| keep::StreetsPlan::new(page.center, meters))
            .flatten();
        let requests = keyed.then(|| page.survey.as_ref().and_then(|survey| survey.requests));
        if plan.is_some() && page.survey.as_ref().is_some_and(|survey| !survey.room()) {
            // The page offers no keep then; a press that came first starts none either.
            return;
        }
        let Some(run) = keep::Run::start(order, plan.clone()) else { return };
        let areas = page.survey.as_ref().map_or(&[][..], |survey| &survey.areas[..]);
        let placed = keep::placement(areas, center);
        let now = std::time::SystemTime::now();
        self.area = plan
            .as_ref()
            .map(|plan| (keep::target(placed), keep::record(plan, (center, meters), now)));
        let fetch = page.survey.as_ref().and_then(|survey| survey.fetch);
        let line = keep::started_line(plan.as_ref(), (fetch, (placed, areas.len())), requests);
        tracing::info!("{line}");
        if run.has_territories() {
            overlay.pause();
        }
        ui.keep_started(center, run.progress());
        self.run = Some(run);
    }

    /// Cancel the keep under way, if any: each job stops at its next check.
    fn cancel(&self) {
        if let Some(run) = &self.run {
            run.cancel();
        }
    }

    /// Start the keep's next job, the map's own territory fetch `busy` or not, through the streets'
    /// guard and `client`. Returns how the keep ended when it ends here: canceled before a job
    /// started. Turning the streets off cancels a keep that keeps them.
    fn steer(
        &mut self,
        ui: &UiState,
        busy: bool,
        (streets, client): (&Streets, &Arc<streets::Client>),
    ) -> Option<keep::End> {
        let run = self.run.as_mut()?;
        if run.has_streets() && !ui.pager_streets {
            run.cancel();
        }
        match run.next(busy) {
            keep::Next::Wait => None,
            keep::Next::Ended(end) => Some(end),
            keep::Next::Territories(ask) => {
                let Some(path) = self.territories.clone() else {
                    return Some(keep::End::Canceled);
                };
                let Some(client) = self.client.clone() else { return Some(keep::End::Canceled) };
                let (planned, committed, news) =
                    (self.news.clone(), self.news.clone(), self.news.clone());
                let job = tokio::task::spawn_blocking(move || {
                    territory_keep(&path, &client, &ask, &planned, &committed)
                });
                tokio::spawn(async move {
                    let report = job.await.unwrap_or_else(|error| {
                        tracing::error!(%error, "the territory keep's thread ended");
                        KeepReport { outcome: KeepOutcome::Stopped, stored: None }
                    });
                    let _ = news.send(KeepNews::Territories(report));
                });
                None
            }
            keep::Next::Streets(plan, cancel) => {
                let Some(root) = self.streets.clone() else { return Some(keep::End::Canceled) };
                let Some(area) = self.area.take() else { return Some(keep::End::Canceled) };
                let ask = keep::StreetsAsk::new(plan, streets.guard(), cancel, area);
                let (client, progress, news) =
                    (Arc::clone(client), self.news.clone(), self.news.clone());
                let job = tokio::task::spawn_blocking(move || {
                    // The first, which says how many it fetches, then at most once a period.
                    let mut told: Option<std::time::Instant> = None;
                    let now = std::time::SystemTime::now();
                    // The streets' parent, the state directory, is on the same disk.
                    let free = DiskSpace::holding(&root).free_bytes();
                    let limits = (keep::BYTE_CAP, free, now);
                    keep::keep_streets(&root, &client, &ask, limits, |done, of| {
                        if told.is_none_or(|at| at.elapsed() >= keep::PROGRESS_EVERY) {
                            told = Some(std::time::Instant::now());
                            let _ = progress.send(KeepNews::Tiles(done, of));
                        }
                    })
                });
                tokio::spawn(async move {
                    let report = job.await.unwrap_or_else(|error| {
                        tracing::error!(%error, "the street keep's thread ended");
                        let end = keep::End::Stopped;
                        keep::StreetsReport { end, kept: 0, reused: 0, skipped: 0, bytes: 0 }
                    });
                    let _ = news.send(KeepNews::Streets(report));
                });
                None
            }
        }
    }

    /// A job told `said`: the screen follows the keep's progress. Returns how the keep ended when it
    /// ends with this, logged; a survey goes to the Keep page.
    fn heard(
        &mut self,
        said: KeepNews,
        ui: &mut UiState,
        overlay: &mut Overlay,
        streets: &mut Streets,
    ) -> Option<keep::End> {
        if let KeepNews::Surveyed(generation, survey) = said {
            ui.surveyed(generation, survey);
            return None;
        }
        let run = self.run.as_mut()?;
        let end = match said {
            KeepNews::Surveyed(..) => None,
            KeepNews::Planned(of) => {
                run.planned(of);
                None
            }
            KeepNews::Committed => {
                run.committed();
                None
            }
            KeepNews::Tiles(on, of) => {
                run.tiles(on, of);
                None
            }
            KeepNews::Territories(report) => {
                if let KeepOutcome::Failed(error) = &report.outcome {
                    // The error names the URL without its query (`wartui_app::territory`).
                    tracing::warn!(%error, "keeping WDGWars territories for offline use");
                }
                overlay.resume(std::time::Instant::now());
                run.territories_done(&report)
            }
            KeepNews::Streets(report) => {
                let end = run.streets_done(report);
                if end.kept_streets() {
                    streets.forget_missing();
                }
                Some(end)
            }
        };
        match end {
            Some(end) => {
                self.end(end, overlay);
                Some(end)
            }
            None => {
                ui.keep_progress(run.progress());
                None
            }
        }
    }

    /// The keep under way ended as `end`: log it, and let the map's own territory fetch go on.
    fn end(&mut self, end: keep::End, overlay: &mut Overlay) {
        self.client = None;
        self.area = None;
        let Some(run) = self.run.take() else { return };
        tracing::info!("{}", keep::ended_line(end, run.counts()));
        overlay.resume(std::time::Instant::now());
    }
}

/// Keep the territories `ask` asks for in the file at `path` through `client`, telling the loop on
/// `planned` and `committed` as it goes. Blocking.
fn territory_keep(
    path: &Path,
    client: &Client,
    ask: &KeepAsk,
    planned: &mpsc::UnboundedSender<KeepNews>,
    committed: &mpsc::UnboundedSender<KeepNews>,
) -> KeepReport {
    let clock = || jiff::Timestamp::now().as_second();
    wartui_app::territory::keep(
        path,
        client,
        ask,
        clock,
        |of| drop(planned.send(KeepNews::Planned(of))),
        || drop(committed.send(KeepNews::Committed)),
    )
}

/// Remove the area kept for offline `id` under the streets' directory `dir`, through the streets'
/// guard, on a blocking thread; then Saved areas lists what is left, and the Map's streets read
/// their missing tiles again. A failure is logged by its kind, and the page says so.
async fn remove_area(dir: Option<PathBuf>, id: u64, ui: &mut UiState, streets: &mut Streets) {
    let Some(root) = dir else { return };
    let guard = streets.guard();
    let removed = tokio::task::spawn_blocking(move || {
        let mut done = Ok(());
        // Streets turned off since: their clear took every area.
        guard.write(&root, || done = streets::kept::remove(&root, id));
        (done, keep::areas_now(&root, std::time::SystemTime::now()))
    })
    .await;
    match removed {
        Ok((done, list)) => {
            match done {
                Ok(()) => tracing::info!(id, "removed an area of streets kept for offline use"),
                Err(error) => {
                    tracing::warn!(kind = %error.kind(), "removing an area of streets kept");
                    ui.say(wording::AREA_NOT_REMOVED.to_owned(), None);
                }
            }
            ui.kept_areas(list);
            streets.forget_missing();
        }
        Err(error) => {
            tracing::error!(%error, "the area removal's thread ended");
            ui.say(wording::AREA_REMOVE_STOPPED.to_owned(), None);
        }
    }
}

/// Read the areas kept for offline under the streets' directory `dir` on a blocking thread, for
/// Saved areas. With no streets' directory, none is kept.
async fn read_areas(dir: Option<PathBuf>, ui: &mut UiState) {
    let Some(root) = dir else {
        ui.kept_areas(Vec::new());
        return;
    };
    let read =
        tokio::task::spawn_blocking(move || keep::areas_now(&root, std::time::SystemTime::now()));
    match read.await {
        Ok(list) => ui.kept_areas(list),
        Err(error) => tracing::error!(%error, "the kept areas' read's thread ended"),
    }
}

/// The timer Map on Home reads its receiver by, as often as `rate` redraws the Map. Reads missed
/// while no such Map is up are skipped.
fn home_gps_timer(rate: PagerMapRefresh) -> tokio::time::Interval {
    let mut timer = tokio::time::interval(rate.interval());
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    timer
}

/// Sleep until `due`, or forever with none: the select's branch is off then.
async fn sleep_until(due: Option<tokio::time::Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending().await,
    }
}

/// Ask the follower for the trail the Map shows, or for nothing while it is not up: the running
/// capture's on the live map, a finished capture's on its own. Another capture is another epoch,
/// so its trail starts empty; the same one resumes from its last row. Returns whether the epoch
/// moved.
fn follow_map(ui: &UiState, phase: &Phase, asked: &watch::Sender<Follow>) -> bool {
    let wanted = match &ui.screen {
        Screen::Map(map) => match (map.saved_path(), phase) {
            (Some(path), _) => Some((path.to_path_buf(), false)),
            (None, Phase::Running(running)) => Some((running.path.clone(), true)),
            (None, _) => None,
        },
        _ => None,
    };
    let mut moved = false;
    asked.send_if_modified(|follow| {
        let before = follow.clone();
        match wanted {
            Some((path, live)) => {
                if follow.capture.as_ref() != Some(&path) {
                    follow.epoch = follow.epoch.wrapping_add(1).max(FIRST_EPOCH);
                    follow.capture = Some(path);
                    moved = true;
                }
                follow.live = live;
                if !follow.visible {
                    follow.visible = true;
                    follow.shows = follow.shows.wrapping_add(1);
                }
            }
            None => follow.visible = false,
        }
        *follow != before
    });
    moved
}

/// Where the live map puts the position: the receiver's fix when the capture has one, else the
/// trail's last point.
fn here(view: Option<&View>, trail: &Projected) -> Option<World> {
    let position = view.map(|view| &view.position);
    let fix = position.and_then(|position| Some((position.lat?, position.lon?)));
    match fix {
        Some((lat, lon)) => Some(World::of(wartui_core::trail::TrailPoint { lat, lon })),
        None => trail.last(),
    }
}

/// Remove the upload directories a killed upload left in [`LOOT_DIR`], and log what went.
async fn remove_leftover_uploads() {
    match tokio::task::spawn_blocking(|| remove_leftovers(Path::new(LOOT_DIR))).await {
        Ok(leftovers) => {
            if leftovers.removed > 0 {
                tracing::info!(removed = leftovers.removed, "removed leftover uploads");
            }
            if leftovers.skipped > 0 {
                tracing::info!(skipped = leftovers.skipped, "left uploads of a live process");
            }
            for (path, error) in leftovers.failures {
                tracing::warn!(path = %path.display(), %error, "removing a leftover upload");
            }
        }
        Err(error) => tracing::warn!(%error, "removing leftover uploads"),
    }
}

/// Put the upload of `target` up: a new one from the config file's keys. With one under way, start
/// nothing: [`UiState::upload_busy`] says so, or shows it.
fn begin_upload(target: Target, args: &Args, upload: &mut Upload, ui: &mut UiState) {
    if upload.under_way() {
        ui.upload_busy(upload.page());
        return;
    }
    let (config, file) = match load_saved(args) {
        Ok(loaded) => loaded,
        Err(error) => {
            ui.upload_page(Page {
                title: wording::CANNOT_UPLOAD_TITLE.to_owned(),
                lines: vec![(error, Tone::Fault)],
                stage: PageStage::Ended,
            });
            return;
        }
    };
    let (captures, all_new) = match target {
        Target::Capture(path) => (vec![path], false),
        Target::AllNew(paths) => (paths, true),
    };
    upload.start(UploadRequest {
        captures,
        keys: config.api_keys,
        excluded_ssids: config.excluded_ssids,
        config: file,
        all_new,
        parts_dir: PathBuf::from(LOOT_DIR),
    });
    ui.upload_page(upload.page());
}

/// The config file's settings (the defaults with no file), and the path of the file read: the
/// operator's `--config`, else the default.
fn load_saved(args: &Args) -> Result<(Config, Option<PathBuf>), String> {
    let file = ConfigFile::new(args.config.as_deref());
    let saved = match &file {
        Some(file) => settings::load(file).map_err(|error| error.to_string())?,
        None => Config::default(),
    };
    Ok((saved, file.map(|file| file.path().to_path_buf())))
}

/// The saved settings with the way to save them, as the config file has them now.
fn load_settings(args: &Args) -> Result<(Config, Settings), String> {
    let (saved, _) = load_saved(args)?;
    let store = ConfigFile::new(args.config.as_deref());
    let store = store.map(|file| Arc::new(file) as Arc<dyn SettingsStore>);
    let settings = Settings::new(store, saved.clone(), saved.bridge.memory());
    Ok((saved, settings))
}

/// The link Home shows: one that could not be saved, else the config's, else `shown` while the
/// config cannot be read, which a start then says.
fn shown_link(args: &Args, unsaved: Option<HomeLink>, shown: HomeLink) -> HomeLink {
    unsaved.unwrap_or_else(|| load_saved(args).map_or(shown, |(saved, _)| HomeLink::saved(&saved)))
}

/// Save `link` as the config's, over the file as it is now. Whether it was saved.
fn save_link(args: &Args, link: HomeLink) -> bool {
    load_settings(args).is_ok_and(|(_, settings)| settings.save_pager_link(link.link()).is_ok())
}

/// `shown`, with the LED and the motor brought up to it.
fn lit(shown: View, lights: &mut Lights, device: &Device) -> View {
    for request in lights.on_view(&shown) {
        device.send(request);
    }
    shown
}

/// The view a capture opens on, with the LED and the motor brought up to it.
fn first_view(running: &Running, ui: &mut UiState, lights: &mut Lights, device: &Device) -> View {
    let snapshot = running.snapshots.borrow().clone();
    ui.rate_of(&snapshot);
    lit(View::of(&snapshot, running.over.shown()), lights, device)
}

/// What the phase heard.
enum Heard {
    /// A running capture's next snapshot.
    Snapshot(Result<(), watch::error::RecvError>),
    /// The end of a wait for the device.
    Ready(Result<Option<BridgeInfo>, NotReady>),
    /// What was asked of the helper is taken, or why it is not.
    Taken(Result<Box<Ready>, String>),
    /// What the pairing says.
    Pairing(News),
}

/// The next thing `phase` hears, or never while it waits on nothing.
async fn heard(phase: &mut Phase) -> Heard {
    match phase {
        Phase::Running(running) => Heard::Snapshot(running.snapshots.changed().await),
        Phase::Connecting(connecting) => {
            Heard::Ready(connect(&mut connecting.link, connecting.via).await)
        }
        Phase::Taking(taking) => Heard::Taken(taking.0.ready().await.map(Box::new)),
        Phase::Pairing(paired) => Heard::Pairing(paired.pairing.news().await),
        Phase::Idle | Phase::Refused { .. } | Phase::Mapping(_) => std::future::pending().await,
    }
}

/// The device's announcement over `link`, which runs `over` USB or Bluetooth. Safe to drop
/// mid-wait: the handle keeps what it reads. Over USB the first failure ends the wait. Over
/// Bluetooth a try takes longer than [`READY_WITHIN`], a scan alone up to 12 s, so the wait ends at
/// each failure rather than holding it back.
async fn connect(link: &mut LinkHandle, over: Link) -> Result<Option<BridgeInfo>, NotReady> {
    if link.heard_incompatible().is_none() {
        let notice = &mut |_| {};
        let usual = ops::REPLY_TIMEOUT;
        let waited = match over {
            Link::Usb => ops::ready(link, over, READY_WITHIN, usual, notice).await,
            Link::Bluetooth => {
                ops::ready_until_news(link, over, BLUETOOTH_READY_WITHIN, usual, notice).await
            }
        };
        return waited.ready;
    }
    // `ops::ready` answers at once while the last `Ready` read was incompatible, so read on for a
    // readable one.
    loop {
        match link.recv().await {
            Some(LinkEvent::Connected(info)) => return Ok(Some(info)),
            None => return Err(NotReady::Closed),
            Some(_) => {}
        }
    }
}

/// What a give-back through the helper is waited for beside: a stop signal, and the presses and
/// releases made meanwhile.
type Waits<'a> = (&'a mut Terminate, &'a mut mpsc::Receiver<Event>);

/// The end of `work`, a give-back through the helper, or `None` when a stop signal came first.
/// The work then gets [`SIGNAL_REST_WITHIN`] more and is dropped. Presses made meanwhile do
/// nothing, rather than act on the screen that follows.
async fn returned<T>(work: impl Future<Output = T>, (terminate, buttons): Waits<'_>) -> Option<T> {
    let mut work = pin!(work);
    let done = tokio::select! {
        biased;
        done = &mut work => done,
        () = terminate.recv() => {
            tracing::info!("stop signal received");
            let _ = tokio::time::timeout(SIGNAL_REST_WITHIN, work).await;
            return None;
        }
    };
    while buttons.try_recv().is_ok() {}
    Some(done)
}

/// Let go of what `phase` holds and put Home up, saying `why` and what may not be back. A give-back
/// through the helper has a screen of its own. Returns whether a stop signal cut it short.
async fn go_home(
    phase: Phase,
    why: Option<String>,
    ui: &mut UiState,
    draw: &impl Fn(&mut UiState, Option<&View>),
    waits: Waits<'_>,
) -> bool {
    let left = if let Some(borrow) = phase.borrows() {
        ui.screen = Screen::Returning(borrow);
        draw(ui, None);
        match returned(phase.let_go(false), waits).await {
            Some(left) => left,
            None => return true,
        }
    } else {
        phase.let_go(false).await
    };
    let said: Vec<String> = why.into_iter().chain(left).collect();
    ui.home((!said.is_empty()).then(|| said.join("; ")));
    false
}

/// Stop the capture `running`, saying what it waits for once its last batch is in. Returns what it
/// wrote, and whether a stop signal cut the give-back short. The simulator's stop runs to its end.
async fn stop(
    running: Running,
    ui: &mut UiState,
    draw: &impl Fn(&mut UiState, Option<&View>),
    waits: Waits<'_>,
) -> (Summary, bool) {
    let Running { session, path, over, borrowed, receiver, wifi, bluetooth, .. } = running;
    drop(receiver);
    let Some(borrow) = borrowed.as_ref().map(borrows) else {
        let summary = capture::stop(session, &path, over, borrowed, false).await;
        drop((wifi, bluetooth));
        return (summary, false);
    };
    let (mut summary, link) = capture::commit(session, &path).await;
    drop((wifi, bluetooth));
    ui.screen = Screen::Returning(borrow);
    draw(ui, None);
    let rest = capture::release(&mut summary, link, over, borrowed, false);
    let signalled = returned(rest, waits).await.is_none();
    (summary, signalled)
}

/// The capture Home's Start asks for, with `picked` as its Link and scanning Bluetooth beside Wi-Fi
/// when `bluetooth`. `--sim` is the simulator's, whatever the Link.
///
/// # Errors
/// Why it cannot start, for Home: the config file does not load, or a capture with no device has no
/// source for its scan.
fn asked(args: &Args, picked: HomeLink, bluetooth: bool) -> Result<Asked, String> {
    let (saved, settings) = load_settings(args)?;
    let over = if args.sim.is_some() { Over::Simulated } else { picked.into() };
    let settings = match over {
        Over::Simulated => settings.simulated(),
        Over::Device(link) => settings.over(link),
        Over::NoDevice => {
            if let Some(why) = capture::no_source(&saved.pager, bluetooth) {
                return Err(why);
            }
            // Over no link, so the run saves none.
            settings
        }
    };
    Ok(Asked { over, settings, saved, bluetooth })
}

/// A Start item, scanning Bluetooth beside Wi-Fi when `bluetooth`: the simulator's capture at once,
/// or the wait for the helper to take what the capture borrows. A failure goes back Home, or to
/// Refused.
fn begin(args: &Args, keeper: &Keeper, ui: &mut UiState, bluetooth: bool) -> Phase {
    let asked = match asked(args, ui.link, bluetooth) {
        Ok(asked) => asked,
        Err(error) => {
            ui.home(Some(error));
            return Phase::Idle;
        }
    };
    if let Some(nodes) = args.sim {
        let link = match SimTransport::new(SimConfig { node_count: nodes, ..SimConfig::default() })
            .start()
        {
            Ok(link) => link,
            Err(error) => {
                tracing::warn!(%error, "the simulator did not start");
                ui.home(Some(wording::NOT_SIMULATED.to_owned()));
                return Phase::Idle;
            }
        };
        return start(Some(link), None, asked, None, ui);
    }
    take(keeper, Then::Capture(asked), ui)
}

/// The link to the device a capture runs `over`, opened on the borrowed adapter's `radio`, or over
/// USB with none. `None` with no device: no transport is built.
fn open(
    over: Over,
    radio: Option<Arc<CentralRadio>>,
    memory: BridgeMemory,
) -> Option<(Link, Result<LinkHandle, TransportError>)> {
    let link = over.link()?;
    let started = match radio {
        Some(radio) => BleTransport::new(radio).remember_in(memory).start(),
        None => SerialTransport::new(wartui_desktop::serial_ports()).remember_in(memory).start(),
    };
    Some((link, started))
}

/// The link could not be opened: logged, and worded for Home.
fn cannot_open(error: &TransportError) -> String {
    tracing::warn!(%error, said = error.said(), "the link did not open");
    wording::CANNOT_CONNECT.to_owned()
}

/// Home's Pair device: the wait for the Bluetooth adapter, or Home saying why not.
fn begin_pairing(args: &Args, keeper: &Keeper, ui: &mut UiState) -> Phase {
    match load_saved(args) {
        Ok((saved, _)) => {
            let preferred = saved.bridge.memory().recall().map(BridgeSpec::Mac);
            take(keeper, Then::Pair { preferred }, ui)
        }
        Err(error) => {
            ui.home(Some(error));
            Phase::Idle
        }
    }
}

impl Then {
    /// What the helper is asked to take for it.
    fn purpose(&self) -> Purpose {
        match self {
            Self::Capture(asked) => {
                let six_ghz = asked.saved.pager.wifi() == PagerWifiMode::PreferSixGhz;
                Purpose::capture(asked.over.shown(), six_ghz)
            }
            Self::Pair { .. } => Purpose::PAIRING,
            Self::Map => Purpose::HOME_MAP,
        }
    }

    /// What the screens that take and give back name for it.
    fn borrows(&self) -> Borrow {
        if self.purpose().adapter { Borrow::Bluetooth } else { Borrow::Settings }
    }
}

/// What the screens that take and give back name for `borrowed`.
const fn borrows(borrowed: &Borrowed) -> Borrow {
    match borrowed {
        Borrowed::Adapter(_) => Borrow::Bluetooth,
        Borrowed::Pineapd(_) => Borrow::Settings,
    }
}

/// Start taking what `then` borrows.
fn take(keeper: &Keeper, then: Then, ui: &mut UiState) -> Phase {
    ui.screen = Screen::Readying(then.borrows());
    Phase::Taking(Box::new((keeper.take(then.purpose()), then)))
}

/// What was asked is taken: go on to what it was taken for, opening the link over the adapter or
/// over USB, or starting a capture with no device.
///
/// # Errors
/// What to let go of, and why it did not start, for Home.
fn proceed(ready: Ready, then: Then, ui: &mut UiState) -> Result<Phase, (Phase, String)> {
    match (then, ready) {
        (Then::Capture(asked), ready) => {
            let (radio, borrowed) = match ready {
                Ready::Adapter(adapter) => {
                    (Some(adapter.radio()), Borrowed::Adapter(Box::new(adapter)))
                }
                Ready::Lent(lent) => (None, Borrowed::Pineapd(Box::new(lent))),
            };
            let borrowed = Some(borrowed);
            match open(asked.over, radio, asked.settings.memory()) {
                None => Ok(start(None, None, asked, borrowed, ui)),
                Some((via, Ok(link))) => {
                    ui.screen = Screen::Connecting;
                    let connecting = Connecting { link, via, asked, borrowed };
                    Ok(Phase::Connecting(Box::new(connecting)))
                }
                Some((_, Err(error))) => {
                    Err((Phase::Refused { link: None, borrowed }, cannot_open(&error)))
                }
            }
        }
        (Then::Pair { preferred }, Ready::Adapter(adapter)) => {
            ui.screen = Screen::Pairing(PairPage::default());
            let adapter = Box::new(adapter);
            let pairing = Pairing::start(adapter.radio(), Wanted::Near { preferred });
            Ok(Phase::Pairing(Box::new(Paired { pairing, adapter })))
        }
        // A pairing always asks for the adapter, and the helper answers with one.
        (Then::Pair { .. }, Ready::Lent(lent)) => {
            let borrowed = Some(Borrowed::Pineapd(Box::new(lent)));
            Err((Phase::Refused { link: None, borrowed }, wording::ADAPTER_NOT_TAKEN.to_owned()))
        }
        (Then::Map, Ready::Lent(lent)) => {
            ui.screen = Screen::Map(Box::new(MapScreen::home()));
            Ok(Phase::Mapping(Box::new(HomeGps::start(lent))))
        }
        // Map on Home never asks for the adapter, and the helper answers with none.
        (Then::Map, Ready::Adapter(adapter)) => {
            let borrowed = Some(Borrowed::Adapter(Box::new(adapter)));
            Err((Phase::Refused { link: None, borrowed }, wording::SETTINGS_NOT_READY.to_owned()))
        }
    }
}

/// Home, on its Map item, with what it says kept.
fn on_map_item(ui: &mut UiState) {
    if matches!(ui.screen, Screen::Home { .. }) {
        ui.screen = Screen::Home { cursor: HomeItem::Map };
    }
}

/// Start the capture `asked` for over `link`, which announced `announced`, or over none with no
/// device, into a new file in [`LOOT_DIR`]: Running, or Refused saying why.
fn start(
    link: Option<LinkHandle>,
    announced: Option<BridgeInfo>,
    asked: Asked,
    borrowed: Option<Borrowed>,
    ui: &mut UiState,
) -> Phase {
    let Asked { over, settings, saved, bluetooth } = asked;
    let sim = over == Over::Simulated;
    // Dropped on the way out when the capture does not start.
    let receiver = (!sim).then(capture::receiver);
    let wifi = if sim { None } else { PagerWifi::start(saved.pager.wifi()) };
    let bluetooth_source =
        (!sim && bluetooth && saved.pager.bluetooth()).then(|| match &borrowed {
            Some(Borrowed::Adapter(adapter)) => PagerBluetooth::over_bluetooth(adapter.radio()),
            _ => PagerBluetooth::over_usb(),
        });
    let sources = wifi.iter().map(PagerWifi::feed);
    let sources = sources.chain(bluetooth_source.iter().map(PagerBluetooth::feed)).collect();
    let planned = match capture::session_config(
        Path::new(LOOT_DIR),
        zone::now(),
        &saved,
        over,
        bluetooth,
        receiver.as_ref().map(Receiver::gps),
        sources,
    ) {
        Ok(planned) => planned,
        Err(why) => {
            tracing::warn!(why, "the capture did not start");
            ui.refused(why);
            return Phase::Refused { link: link.map(Box::new), borrowed };
        }
    };
    let path = planned.path.clone();
    match capture::start(link, announced, planned, settings) {
        Ok(session) => {
            ui.started();
            let snapshots = session.snapshots();
            let bluetooth = bluetooth_source;
            let running =
                Running { session, snapshots, path, borrowed, over, receiver, wifi, bluetooth };
            Phase::Running(Box::new(running))
        }
        Err(NotStarted { why, link }) => {
            tracing::warn!(why, "the capture did not start");
            ui.refused(why);
            Phase::Refused { link, borrowed }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use pagerctl::Buttons;
    use tokio::time::timeout;
    use wartui_app::ops::NotReady;
    use wartui_app::settings::Link;
    use wartui_bridge::pipe::RadioErrorKind;
    use wartui_bridge::remember::BridgeMemory;
    use wartui_bridge::{TransportError, link_pair};
    use wartui_core::record::HostLink;
    use wartui_pager::adapter::{Keeper, Purpose};
    use wartui_pager::capture::Over;
    use wartui_pager::ui::{Effect, HomeItem, HomeLink, Screen, UiState};
    use wartui_pager::wording;

    use super::{
        Args, Connecting, Heard, Phase, Then, asked, begin, cannot_open, heard, load_saved, open,
        parse, save_link, shown_link, temp_dir_needed,
    };

    /// The flags of an app on the config file `text` in `dir`.
    fn configured(dir: &Path, text: &str) -> Args {
        let path = dir.join("wartui.toml");
        std::fs::write(&path, text).unwrap();
        Args { config: Some(path), ..Args::default() }
    }

    /// Both of the Pager's own radios on.
    const BOTH: &str = "[pager]\nwifi = \"all-channels\"\nbluetooth = true\n";

    #[test]
    fn begin_names_the_setting_on_home_and_borrows_nothing_when_a_source_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let wifi_only = "[pager]\nwifi = \"all-channels\"\n";
        for (text, bluetooth, rows) in [
            ("", false, vec![wording::WIFI_ROW]),
            ("", true, vec![wording::WIFI_ROW, wording::BLUETOOTH_ROW]),
            (wifi_only, true, vec![wording::BLUETOOTH_ROW]),
        ] {
            let args = configured(dir.path(), text);
            let mut ui = UiState::new();
            ui.link = HomeLink::None;
            let phase = begin(&args, &Keeper::new(None), &mut ui, bluetooth);
            // Idle: the helper was asked for nothing.
            assert!(matches!(phase, Phase::Idle), "{text:?} {bluetooth}");
            assert_eq!(ui.screen, Screen::Home { cursor: HomeItem::Start });
            let said = ui.notice(None).expect("why");
            assert!(rows.iter().all(|row| said.contains(row)), "{said}");
        }
    }

    #[test]
    fn asked_runs_over_what_home_shows_when_the_sources_are_off() {
        let dir = tempfile::tempdir().unwrap();
        let args = configured(dir.path(), "");
        // A device's nodes scan, so neither link needs a source of the Pager's.
        for link in [Link::Usb, Link::Bluetooth] {
            let asked = asked(&args, link.into(), true).unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(asked.over, Over::Device(link));
            assert_eq!(asked.settings.link(), Some(link));
        }
        let sim = Args { sim: Some(3), ..args };
        for link in HomeLink::ALL {
            let asked = asked(&sim, link, true).unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(asked.over, Over::Simulated, "{link:?}");
        }
    }

    #[test]
    fn capture_takes_no_adapter_and_opens_no_transport_when_there_is_no_device() {
        let dir = tempfile::tempdir().unwrap();
        let six_ghz = BOTH.replace("all-channels", "prefer-6ghz");
        for (text, narrowed) in [(BOTH, false), (six_ghz.as_str(), true)] {
            let args = configured(dir.path(), text);
            let asked = asked(&args, HomeLink::None, true).unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(asked.over, Over::NoDevice);
            assert_eq!(asked.settings.link(), None, "no link for the run to save");
            let then = Then::Capture(asked);
            assert_eq!(then.purpose(), Purpose::capture(HostLink::None, narrowed));
            assert!(!then.purpose().adapter);
        }
        assert!(open(Over::NoDevice, None, BridgeMemory::default()).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn capture_stays_connecting_when_the_device_does_not_answer() {
        let dir = tempfile::tempdir().unwrap();
        // Sources that could scan without a device change nothing.
        let args = configured(dir.path(), BOTH);
        for via in [Link::Usb, Link::Bluetooth] {
            let asked = asked(&args, via.into(), true).unwrap_or_else(|why| panic!("{why}"));
            let (link, _silent) = link_pair();
            let connecting = Connecting { link, via, asked, borrowed: None };
            let mut phase = Phase::Connecting(Box::new(connecting));
            for _ in 0..20 {
                let heard = timeout(Duration::from_secs(600), heard(&mut phase)).await;
                let Ok(Heard::Ready(waited)) = heard else { panic!("a wait's end") };
                assert!(!matches!(waited, Ok(Some(_)) | Err(NotReady::Closed)), "{via:?}");
            }
            let Phase::Connecting(connecting) = &phase else { panic!("not connecting") };
            assert_eq!(connecting.asked.over, Over::Device(via));
        }
    }

    #[test]
    fn save_link_leaves_the_device_link_for_the_way_back_when_none_is_picked() {
        let dir = tempfile::tempdir().unwrap();
        let args = configured(dir.path(), "[device]\nlink = \"bluetooth\"\n");
        let read = || std::fs::read_to_string(dir.path().join("wartui.toml")).unwrap();
        assert!(save_link(&args, HomeLink::None));
        assert_eq!(shown_link(&args, None, HomeLink::Usb), HomeLink::None);
        assert!(read().contains("link = \"bluetooth\""), "{}", read());
        assert!(save_link(&args, HomeLink::Usb));
        assert_eq!(shown_link(&args, None, HomeLink::None), HomeLink::Usb);
        assert!(!read().contains("device = false"), "{}", read());
    }

    #[test]
    fn save_link_leaves_the_device_link_when_bluetooth_is_passed_on_the_way_to_none() {
        let dir = tempfile::tempdir().unwrap();
        for (text, link) in [("", None), ("[device]\nlink = \"usb\"\n", Some(Link::Usb))] {
            let args = configured(dir.path(), text);
            let mut ui = UiState::at(Screen::Home { cursor: HomeItem::Link });
            ui.link = shown_link(&args, None, ui.link);
            assert_eq!(ui.link, HomeLink::Usb, "{text:?}");
            for button in [Buttons::RIGHT, Buttons::A, Buttons::DOWN] {
                if let Effect::SaveLink(picked) = ui.on_button(button, None) {
                    assert!(save_link(&args, picked), "{text:?}");
                }
            }
            assert_eq!(ui.link, HomeLink::None, "{text:?}");
            let (saved, _) = load_saved(&args).unwrap();
            assert_eq!(saved.pager.device, Some(false), "{text:?}");
            assert_eq!(saved.bridge.link, link, "{text:?}");
        }
    }

    #[test]
    fn cannot_open_says_could_not_connect_when_the_link_fails_in_stack_words() {
        let said = "GATT status 257 CCCD D-Bus os error 16".to_owned();
        let radio = TransportError::Radio { kind: RadioErrorKind::Other, said };
        let path = TransportError::Bluetooth("/dev/ttyACM0 is a USB port: --device XX:YY".into());
        for error in [radio, path] {
            assert_eq!(cannot_open(&error), wording::CANNOT_CONNECT);
        }
    }

    fn args(text: &str) -> Result<Args, String> {
        parse(text.split_whitespace().map(Into::into))
    }

    #[test]
    fn temp_dir_needed_is_true_when_unset() {
        assert!(temp_dir_needed(|_| None));
    }

    #[test]
    fn temp_dir_needed_is_true_when_empty() {
        assert!(temp_dir_needed(|_| Some("".into())));
    }

    #[test]
    fn temp_dir_needed_is_false_when_set() {
        assert!(!temp_dir_needed(|_| Some("/data/tmp".into())));
    }

    #[test]
    fn args_read_every_flag_when_all_are_given() {
        let parsed = args("--sim 14 --config a.toml --log-file b.log").unwrap();
        assert_eq!(parsed.sim, Some(14));
        assert_eq!(parsed.config.as_deref(), Some(std::path::Path::new("a.toml")));
        assert_eq!(parsed.log_file.as_deref(), Some(std::path::Path::new("b.log")));
    }

    #[test]
    fn args_reach_the_device_when_sim_is_absent() {
        assert_eq!(args("").unwrap(), Args::default());
        assert_eq!(args("--config a.toml").unwrap().sim, None);
    }

    #[test]
    fn args_refuse_sim_when_nodes_exceed_slots() {
        assert!(args("--sim 15").is_err());
        assert!(args("--sim x").is_err());
        assert_eq!(args("--sim 0").unwrap().sim, Some(0));
    }

    #[test]
    fn args_refuse_flag_when_value_is_missing() {
        assert!(args("--config").is_err());
    }

    #[test]
    fn args_hold_the_adapter_when_asked_alone_or_with_a_log() {
        assert!(args("--hold-adapter").unwrap().hold_adapter);
        let logged = args("--hold-adapter --log-file a.log.adapter").unwrap();
        assert!(logged.hold_adapter);
        assert_eq!(logged.log_file.as_deref(), Some(std::path::Path::new("a.log.adapter")));
    }

    #[test]
    fn args_refuse_holding_the_adapter_when_a_capture_flag_is_given() {
        assert!(args("--hold-adapter --sim 3").is_err());
        assert!(args("--config a.toml --hold-adapter").is_err());
    }

    #[test]
    fn args_refuse_flag_when_unknown() {
        assert!(args("--device 96:C4").is_err());
    }
}
