//! `wartui-pager`: a capture driven from the Pager's buttons, over USB or against the simulator.
//!
//! **The flags are parsed by hand**, since clap's weight buys nothing on a Pager, which has no
//! keyboard: `--sim N` (0 to 14 simulated nodes; without it the device is reached over USB),
//! `--config PATH` for `wartui.toml`, and `--log-file PATH`, without which the transport's logs
//! are lost on the Pager.
//!
//! **The Pager is opened before the runtime**, since opening it and spawning its threads block,
//! and is stopped after the loop returns, so the screen is given back before the process exits.
//!
//! **A USB capture starts at the device's `Ready`.** Either Start item takes `pineapd` off the
//! device's port, opens the link and waits on Connecting for the device to announce itself, so a
//! device that never answers leaves no capture file. Each reason the transport gives is shown,
//! and the wait goes on, since the transport retries. Once a device has been heard as
//! incompatible, the wait reads the link for a readable `Ready` instead: `ops::ready` answers at
//! once for such a link. B on Connecting closes the link and gives `pineapd` back.
//!
//! **Every way out is the orderly one.** Stop capture, a stop signal (`wartui_desktop::Terminate`:
//! the Pager's firmware sends `SIGINT` to the payload's process group, then `SIGKILL` about a
//! second later) and an engine that stopped all run `capture::stop`, which commits the last batch,
//! closes the link and gives `pineapd` back, in the order its `//!` gives. A button stop shows the
//! Summary; a signal stop exits. The Pager's threads ([`Device`]) are joined and the runtime shut
//! down only at exit. A signal stop sends no `LED FINISH`: the payload hands the LED back itself,
//! since the `LED` command takes about 0.4 s of that second.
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
//! shows it again rather than starting another. Exit and a stop signal abandon an unfinished send,
//! as the terminal's do; a send that finished is already recorded in its capture. Exit during a
//! prepare cancels it and waits up to `upload::CANCEL_WAIT` for it to delete what it built; a stop
//! signal exits at once, within the second before `SIGKILL`, and leaves it. The keys are
//! read from the config file as each upload starts, and an export reads the excluded SSIDs the
//! same way. An export's screen is up from the press, and the export runs on a thread that sends its
//! page on a channel the loop reads beside the buttons, so a stop signal during an export exits at
//! once. An upload that ends while its page is not up says how in a notice. A stopped capture drops
//! an upload still preparing or asking, so a later one never shows its confirm.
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

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use chrono::Local;
use pagerctl::{Buttons, Pager};
use tokio::sync::{mpsc, watch};
use wartui_app::ops::{self, NotReady};
use wartui_app::session::Session;
use wartui_app::settings::{self, Config, Link, Settings, SettingsStore};
use wartui_app::upload::{CANCEL_WAIT, Endpoints, remove_leftovers};
use wartui_app::view::View;
use wartui_bridge::serial::SerialTransport;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::{BridgeInfo, LinkEvent, LinkHandle};
use wartui_core::engine::Snapshot;
use wartui_desktop::Terminate;
use wartui_desktop::config::ConfigFile;
use wartui_pager::capture::{self, LOOT_DIR, NotStarted};
use wartui_pager::captures;
use wartui_pager::device::{Device, Request};
use wartui_pager::fonts::Fonts;
use wartui_pager::lights::Lights;
use wartui_pager::pineapd::Taken;
use wartui_pager::screen;
use wartui_pager::steer::steer;
use wartui_pager::ui::{Effect, Page, PageStage, Screen, Target, Tone, UiState};
use wartui_pager::upload::{Reported, Request as UploadRequest, Upload};
use wartui_pager::wording;
use wartui_proto::plan::MAX_NODES;

/// How long one wait for the device's `Ready` runs before it is begun again.
const READY_WITHIN: Duration = Duration::from_secs(5);

/// Presses queued for the loop.
const BUTTON_QUEUE: usize = 16;

/// What the command line asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    /// `--sim N`: the simulator, with this many nodes. `None` reaches the device over USB.
    sim: Option<u8>,
    /// `--config PATH`: `wartui.toml`.
    config: Option<PathBuf>,
    /// `--log-file PATH`: where the logs go.
    log_file: Option<PathBuf>,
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
            _ => {
                return Err(format!(
                    "unknown argument {flag:?}: wartui-pager takes --sim N, --config PATH and --log-file PATH"
                ));
            }
        }
    }
    Ok(parsed)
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
    if temp_dir_needed(|name| std::env::var_os(name)) {
        reexec_with_temp_dir();
    }
    let args = match parse(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("Error: {error}");
            return ExitCode::from(2);
        }
    };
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
    let clean = runtime.block_on(run(args, &fonts, &device, buttons));
    device.stop();
    tracing::info!("the Pager's screen and buttons stopped");
    // Not waited on: what is left is a blocking call nobody awaits.
    runtime.shutdown_background();
    tracing::info!("runtime shut down");
    if clean { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// A running capture, its snapshots, and what it changed to run.
struct Running {
    session: Session,
    snapshots: watch::Receiver<Arc<Snapshot>>,
    /// The capture file.
    path: PathBuf,
    /// What taking `pineapd` off the port changed, for the stop to give back.
    taken: Option<Taken>,
    /// The link it runs over, as the view words it. The simulator stands in for USB.
    link: Link,
}

/// A capture waiting for the device to announce itself.
struct Connecting {
    link: LinkHandle,
    settings: Settings,
    /// The settings as loaded at the start.
    saved: Config,
    taken: Option<Taken>,
    /// Scan Bluetooth beside Wi-Fi, as Home picked.
    bluetooth: bool,
}

/// Where the loop is.
enum Phase {
    /// No capture.
    Idle,
    /// Waiting for the device to announce itself.
    Connecting(Box<Connecting>),
    /// A capture runs.
    Running(Box<Running>),
    /// The capture did not start: what it held, let go when Home comes back.
    Refused { link: Option<Box<LinkHandle>>, taken: Option<Taken> },
}

/// The loop: draw, then wait for a press, a new snapshot, the device or a stop signal. Returns
/// whether every capture stopped cleanly.
async fn run(
    args: &Args,
    fonts: &Fonts,
    device: &Device,
    mut buttons: mpsc::Receiver<Buttons>,
) -> bool {
    // Built once, before the loop, so no signal falls between two streams (`Terminate`'s `//!`).
    let mut terminate = Terminate::new();
    let (reports_tx, mut reports) = mpsc::unbounded_channel();
    let mut upload = Upload::new(Endpoints::live(), reports_tx);
    let (exports_tx, mut exports) = mpsc::unbounded_channel();
    let mut ui = UiState::new();
    let mut phase = Phase::Idle;
    let mut view: Option<View> = None;
    let mut lights = Lights::new();
    let mut clean = true;
    // A Pager with no input to read ends its input thread at once; a stop signal still ends the
    // capture.
    let mut reading = true;
    let mut signal = false;
    let draw = |ui: &UiState, view: Option<&View>| {
        device.send(Request::Frame(screen::draw(ui, view, fonts)));
    };
    draw(&ui, None);
    remove_leftover_uploads().await;
    loop {
        tokio::select! {
            button = buttons.recv(), if reading => {
                let Some(button) = button else {
                    tracing::warn!("the Pager's buttons are not being read");
                    reading = false;
                    continue;
                };
                match ui.on_button(button, view.as_ref()) {
                    Effect::None => continue,
                    Effect::Redraw => {}
                    Effect::Quit => break,
                    Effect::StartCapture { bluetooth } => {
                        draw(&ui, None);
                        phase = begin(args, &mut ui, bluetooth).await;
                        if let Phase::Running(running) = &phase {
                            let shown = View::of(&running.snapshots.borrow(), running.link);
                            view = Some(lit(shown, &mut lights, device));
                        }
                    }
                    Effect::CancelConnect | Effect::Home => {
                        view = None;
                        let_go(std::mem::replace(&mut phase, Phase::Idle), true).await;
                    }
                    Effect::StopCapture => {
                        if let Phase::Running(running) = std::mem::replace(&mut phase, Phase::Idle)
                        {
                            draw(&ui, None);
                            upload.cancel();
                            let summary = capture::stop(
                                running.session,
                                &running.path,
                                running.taken,
                                false,
                            )
                            .await;
                            clean &= !summary.failed;
                            ui.screen = Screen::Summary(summary);
                            device.send(lights.finish());
                        }
                        view = None;
                    }
                    Effect::OpenCaptures { cursor } => {
                        if let Err(why) = reread(&mut ui, cursor).await {
                            ui.home(Some(why));
                        }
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
                                Ok(deleted) => wording::deleted(&deleted),
                                Err(error) => format!("deleting: {error}"),
                            }
                        };
                        match reread(&mut ui, cursor).await {
                            Ok(()) => ui.say(said, None),
                            // Home says what went and why the captures could not be read.
                            Err(why) => ui.home(Some(format!("{said}; {why}"))),
                        }
                    }
                    Effect::Upload(target) => {
                        begin_upload(target, args, &phase, &mut upload, &mut ui);
                    }
                    Effect::SendUpload => {
                        upload.send();
                        ui.upload_page(upload.page());
                    }
                    Effect::CancelUpload => {
                        upload.cancel();
                        ui.upload_page(upload.page());
                    }
                    Effect::StopUpload => upload.stop(),
                    Effect::Export(path) => match load_saved(args) {
                        Ok((config, _)) => {
                            captures::spawn_export(path, config.excluded_ssids, exports_tx.clone());
                        }
                        Err(error) => ui.exported(captures::not_exported(error)),
                    },
                    effect => {
                        if let Phase::Running(running) = &phase {
                            let snapshot = running.snapshots.borrow().clone();
                            steer(&mut ui, effect, &running.session.controls(), &snapshot);
                        }
                    }
                }
            }
            heard = heard(&mut phase) => match heard {
                Heard::Snapshot(Ok(())) => {
                    let Phase::Running(running) = &mut phase else { continue };
                    let snapshot = running.snapshots.borrow_and_update().clone();
                    ui.power_answer(&snapshot);
                    view = Some(lit(View::of(&snapshot, running.link), &mut lights, device));
                }
                // The engine stopped on its own: the same stop as the button's.
                Heard::Snapshot(Err(_)) => {
                    let Phase::Running(running) = std::mem::replace(&mut phase, Phase::Idle)
                    else {
                        continue;
                    };
                    upload.cancel();
                    ui.screen = Screen::Stopping;
                    draw(&ui, None);
                    let summary =
                        capture::stop(running.session, &running.path, running.taken, false).await;
                    clean &= !summary.failed;
                    ui.screen = Screen::Summary(summary);
                    device.send(lights.finish());
                    view = None;
                }
                // No device yet, and nothing new to say.
                Heard::Ready(Ok(None)) => continue,
                Heard::Ready(Ok(Some(info))) => {
                    let Phase::Connecting(connecting) = std::mem::replace(&mut phase, Phase::Idle)
                    else {
                        continue;
                    };
                    let Connecting { link, settings, saved, taken, bluetooth } = *connecting;
                    phase = start(link, Some(info), &saved, settings, taken, bluetooth, &mut ui);
                    if let Phase::Running(running) = &phase {
                        let shown = View::of(&running.snapshots.borrow(), running.link);
                        view = Some(lit(shown, &mut lights, device));
                    }
                }
                Heard::Ready(Err(NotReady::Closed)) => {
                    let_go(std::mem::replace(&mut phase, Phase::Idle), true).await;
                    ui.home(Some(wording::not_ready(&NotReady::Closed)));
                }
                // The transport retries: say why, and wait again.
                Heard::Ready(Err(why)) => ui.say(wording::not_ready(&why), None),
            },
            Some(report) = reports.recv() => {
                match upload.on_report(report) {
                    Reported::Ignored => {}
                    Reported::Changed => ui.upload_page(upload.page()),
                    Reported::Finished { failed, unsent } => {
                        ui.upload_page(upload.page());
                        let now_ms = view.as_ref().map(|view| view.now_ms);
                        ui.upload_ended(&failed, &unsent, now_ms);
                    }
                }
            }
            Some(page) = exports.recv() => ui.exported(page),
            () = terminate.recv() => {
                tracing::info!("stop signal received");
                signal = true;
                break;
            }
        }
        draw(&ui, view.as_ref());
    }
    match phase {
        Phase::Running(running) => {
            ui.screen = Screen::Stopping;
            draw(&ui, None);
            let summary =
                capture::stop(running.session, &running.path, running.taken, signal).await;
            clean &= !summary.failed;
        }
        other => let_go(other, !signal).await,
    }
    // Exit lets a prepare delete what it built; a signal has no time to (the module's `//!`).
    if !signal && upload.cancel_prepare() {
        ui.screen = Screen::StoppingUpload;
        draw(&ui, None);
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
    clean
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

/// Read the captures and show them, the cursor on `cursor`.
///
/// # Errors
/// Why they could not be read, for the caller to say; the screen is left as it was.
async fn reread(ui: &mut UiState, cursor: usize) -> Result<(), String> {
    match tokio::task::spawn_blocking(|| wartui_app::capture::rows(Path::new(LOOT_DIR))).await {
        Ok(Ok(list)) => {
            ui.captures(list, cursor);
            Ok(())
        }
        Ok(Err(error)) => Err(format!("reading {LOOT_DIR}: {error}")),
        Err(error) => Err(format!("reading {LOOT_DIR}: {error}")),
    }
}

/// Put the upload of `target` up: the one under way, or a new one from the config file's keys.
fn begin_upload(target: Target, args: &Args, phase: &Phase, upload: &mut Upload, ui: &mut UiState) {
    if upload.under_way() {
        ui.upload_page(upload.page());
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
        Target::Running => match phase {
            Phase::Running(running) => (vec![running.path.clone()], false),
            _ => {
                ui.upload_page(Page {
                    title: wording::CANNOT_UPLOAD_TITLE.to_owned(),
                    lines: vec![(wording::NO_CAPTURE_RUNNING.to_owned(), Tone::Warning)],
                    stage: PageStage::Ended,
                });
                return;
            }
        },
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

/// `shown`, with the LED and the motor brought up to it.
fn lit(shown: View, lights: &mut Lights, device: &Device) -> View {
    for request in lights.on_view(&shown) {
        device.send(request);
    }
    shown
}

/// What the phase heard: a running capture's next snapshot, or the end of a wait for the device.
enum Heard {
    Snapshot(Result<(), watch::error::RecvError>),
    Ready(Result<Option<BridgeInfo>, NotReady>),
}

/// The next thing `phase` hears, or never while it waits on nothing.
async fn heard(phase: &mut Phase) -> Heard {
    match phase {
        Phase::Running(running) => Heard::Snapshot(running.snapshots.changed().await),
        Phase::Connecting(connecting) => Heard::Ready(connect(&mut connecting.link).await),
        Phase::Idle | Phase::Refused { .. } => std::future::pending().await,
    }
}

/// The device's announcement over `link`. Safe to drop mid-wait: the handle keeps what it reads.
async fn connect(link: &mut LinkHandle) -> Result<Option<BridgeInfo>, NotReady> {
    if link.heard_incompatible().is_none() {
        let waited =
            ops::ready(link, Link::Usb, READY_WITHIN, ops::REPLY_TIMEOUT, &mut |_| {}).await;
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

/// A Start item, scanning Bluetooth beside Wi-Fi when `bluetooth`: the simulator's capture at once,
/// or the wait for the device over USB, with `pineapd` off its port. A failure goes back Home, or
/// to Refused.
async fn begin(args: &Args, ui: &mut UiState, bluetooth: bool) -> Phase {
    let saved = match load_saved(args) {
        Ok((saved, _)) => saved,
        Err(error) => {
            ui.home(Some(error));
            return Phase::Idle;
        }
    };
    let file = ConfigFile::new(args.config.as_deref());
    let memory = saved.bridge.memory();
    let store = file.map(|file| Arc::new(file) as Arc<dyn SettingsStore>);
    let settings = Settings::new(store, saved.clone(), memory.clone());
    if let Some(nodes) = args.sim {
        let link = match SimTransport::new(SimConfig { node_count: nodes, ..SimConfig::default() })
            .start()
        {
            Ok(link) => link,
            Err(error) => {
                ui.home(Some(format!("starting the simulator: {error}")));
                return Phase::Idle;
            }
        };
        // The simulator's link is no link to save, and stands in for USB in the view.
        return start(link, None, &saved, settings.simulated(), None, bluetooth, ui);
    }
    let taken = capture::take().await;
    match SerialTransport::new(wartui_desktop::serial_ports()).remember_in(memory).start() {
        Ok(link) => Phase::Connecting(Box::new(Connecting {
            link,
            settings: settings.over(Link::Usb),
            saved,
            taken,
            bluetooth,
        })),
        Err(error) => {
            capture::give_back(taken, true).await;
            ui.home(Some(format!("opening the link: {error}")));
            Phase::Idle
        }
    }
}

/// Start the capture over `link`, which announced `announced`, into a new file in
/// [`LOOT_DIR`], scanning Bluetooth beside Wi-Fi when `bluetooth`: Running, or Refused saying why.
fn start(
    link: LinkHandle,
    announced: Option<BridgeInfo>,
    saved: &Config,
    settings: Settings,
    taken: Option<Taken>,
    bluetooth: bool,
    ui: &mut UiState,
) -> Phase {
    let sim = settings.link().is_none();
    let planned = match capture::session_config(
        Path::new(LOOT_DIR),
        Local::now().naive_local(),
        saved,
        sim,
        bluetooth,
    ) {
        Ok(planned) => planned,
        Err(why) => {
            tracing::warn!(why, "the capture did not start");
            ui.refused(why);
            return Phase::Refused { link: Some(Box::new(link)), taken };
        }
    };
    let path = planned.path.clone();
    match capture::start(link, announced, planned, settings) {
        Ok(session) => {
            ui.started();
            let snapshots = session.snapshots();
            Phase::Running(Box::new(Running { session, snapshots, path, taken, link: Link::Usb }))
        }
        Err(NotStarted { why, link }) => {
            tracing::warn!(why, "the capture did not start");
            ui.refused(why);
            Phase::Refused { link: Some(link), taken }
        }
    }
}

/// Let go of what a capture that never ran holds: close its link, and give `pineapd` back,
/// waiting for its restart when `wait`. Without `wait` (a stop signal) `pineapd` goes back ahead
/// of the link's close, as `capture::stop` gives it back on a signal; there is no commit to run
/// first.
async fn let_go(phase: Phase, wait: bool) {
    let (link, mut taken) = match phase {
        Phase::Connecting(connecting) => (Some(Box::new(connecting.link)), connecting.taken),
        Phase::Refused { link, taken } => (link, taken),
        Phase::Idle | Phase::Running(_) => return,
    };
    if !wait {
        capture::give_back(taken.take(), false).await;
    }
    if let Some(link) = link {
        link.close().await;
    }
    capture::give_back(taken, wait).await;
}

#[cfg(test)]
mod tests {
    use super::{Args, parse, temp_dir_needed};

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
    fn args_reach_bridge_over_usb_when_sim_is_absent() {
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
    fn args_refuse_flag_when_unknown() {
        assert!(args("--device 96:C4").is_err());
    }
}
