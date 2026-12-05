//! `wartui-pager`: a capture driven from the Pager's buttons, against the simulator.
//!
//! **The flags are parsed by hand**, since clap's weight buys nothing on a device with no keyboard:
//! `--sim N` (0 to 14 nodes, required until the USB link arrives), `--config PATH` for
//! `wartui.toml`, and `--log-file PATH`, without which the transport's logs are lost on the device.
//!
//! **The Pager is opened before the runtime**, since opening it and spawning its threads block,
//! and is stopped after the loop returns, so the screen is given back before the process exits.
//!
//! **Every way out is the orderly one.** B through the capture menu's Stop, a stop signal
//! (`wartui_desktop::Terminate`: the Pager's firmware sends `SIGINT` to the payload's process
//! group, then `SIGKILL` about a second later) and an engine that stopped all stop the session,
//! which commits the last batch and writes the capture's end, close the link, and name any serial
//! port still held, as `wartui` does at exit.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use chrono::Local;
use pagerctl::{Buttons, Pager};
use tokio::sync::{mpsc, watch};
use wartui_app::capture;
use wartui_app::position::Sources;
use wartui_app::session::{HostBuild, Refusal, Refused, Session, SessionConfig};
use wartui_app::settings::{self, Config, Link, Settings, SettingsStore};
use wartui_app::view::View;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_core::engine::Snapshot;
use wartui_core::gps::Gps;
use wartui_core::store::StoreConfig;
use wartui_core::ubx;
use wartui_desktop::Terminate;
use wartui_desktop::config::ConfigFile;
use wartui_pager::device::{Device, Request};
use wartui_pager::fonts::Fonts;
use wartui_pager::screen;
use wartui_pager::ui::{Effect, Screen, UiState};
use wartui_pager::words;
use wartui_proto::plan::MAX_NODES;

/// The longest the exit waits for a serial port's handles to close before naming it held.
const PORTS_CLOSE_WITHIN: Duration = Duration::from_secs(2);

/// How old a bridge receiver's fix may be before the rows stop taking it.
const GPS_MAX_AGE: Duration = Duration::from_secs(5);

/// Presses queued for the loop.
const BUTTON_QUEUE: usize = 16;

/// What the command line asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    /// `--sim N`: the simulator, with this many nodes.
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

fn main() -> ExitCode {
    let args = match parse(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("Error: {error}");
            return ExitCode::from(2);
        }
    };
    let Some(nodes) = args.sim else {
        eprintln!("Error: --sim N is required");
        return ExitCode::from(2);
    };
    // Held for the whole process: dropping the guard stops the writer thread.
    let log = match wartui_desktop::log::to_file(
        args.log_file.as_deref(),
        "wartui-pager",
        env!("WARTUI_VERSION"),
    ) {
        Ok(log) => log,
        Err(error) => {
            let path = args.log_file.as_deref().unwrap_or_else(|| std::path::Path::new(""));
            eprintln!("Error: opening the log file {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let code = with_pager(args, nodes);
    drop(log);
    code
}

/// Open the Pager and its threads, run the loop on a runtime, then give the screen back.
fn with_pager(args: Args, nodes: u8) -> ExitCode {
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
    let clean = runtime.block_on(run(&args, nodes, &fonts, &device, buttons));
    device.stop();
    // Not waited on: what is left is a blocking call nobody awaits.
    runtime.shutdown_background();
    if clean { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// A running capture and its snapshots.
struct Running {
    session: Session,
    snapshots: watch::Receiver<Arc<Snapshot>>,
}

/// The loop: draw, then wait for a press, a new snapshot or a stop signal. Returns whether the
/// capture, if any, stopped cleanly.
async fn run(
    args: &Args,
    nodes: u8,
    fonts: &Fonts,
    device: &Device,
    mut buttons: mpsc::Receiver<Buttons>,
) -> bool {
    // Built once, before the loop, so no signal falls between two streams (`Terminate`'s `//!`).
    let mut terminate = Terminate::new();
    let mut ui = UiState::new();
    let mut running: Option<Running> = None;
    let mut view: Option<View> = None;
    // A Pager with no input to read ends its input thread at once; a stop signal still ends the
    // capture.
    let mut reading = true;
    let draw = |ui: &UiState, view: Option<&View>| {
        device.send(Request::Frame(screen::draw(ui, view, fonts)));
    };
    draw(&ui, None);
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
                    Effect::StartCapture => match start(args, nodes).await {
                        Ok(started) => {
                            view = Some(View::of(&started.snapshots.borrow(), Link::Usb));
                            running = Some(started);
                        }
                        Err(why) => {
                            tracing::warn!(why, "the capture did not start");
                            ui.refused(why);
                        }
                    },
                    Effect::ShowSky(visible) => {
                        if let Some(running) = &running {
                            running.session.controls().show_sky(visible);
                        }
                    }
                    Effect::StopCapture | Effect::Quit => break,
                }
            }
            changed = changed(running.as_mut()) => {
                // The engine stopped.
                if changed.is_err() {
                    break;
                }
                if let Some(running) = &mut running {
                    view = Some(View::of(&running.snapshots.borrow_and_update(), Link::Usb));
                }
            }
            () = terminate.recv() => break,
        }
        draw(&ui, view.as_ref());
    }
    // Stopping commits the last batch and closes the link, which takes a moment.
    if running.is_some() {
        ui.screen = Screen::Stopping;
        draw(&ui, view.as_ref());
    }
    finish(running).await
}

/// The next snapshot of `running`, or never without a capture.
async fn changed(running: Option<&mut Running>) -> Result<(), watch::error::RecvError> {
    match running {
        Some(running) => running.snapshots.changed().await,
        None => std::future::pending().await,
    }
}

/// Start a capture of a simulated fleet of `nodes`, into a new dated file in the working
/// directory, as `wartui --sim` starts one, or say why not.
async fn start(args: &Args, nodes: u8) -> Result<Running, String> {
    let file = ConfigFile::new(args.config.as_deref());
    let config = match &file {
        Some(file) => settings::load(file).map_err(|error| error.to_string())?,
        None => Config::default(),
    };
    let memory = config.bridge.memory();
    let link = SimTransport::new(SimConfig { node_count: nodes, ..SimConfig::default() })
        .start()
        .map_err(|error| format!("starting the simulator: {error}"))?;
    // The simulated bridge has no receiver, so the scan never waits for one.
    let sources = Sources { bridge: Some(Gps::bridged(GPS_MAX_AGE)), ..Sources::default() };
    let db = capture::dated_path(Local::now().naive_local());
    let session = SessionConfig {
        store: StoreConfig::new(&db),
        notes: None,
        test_data: true,
        link: None,
        position: sources.chain(GPS_MAX_AGE),
        wait_for_fix: sources.waits_for_fix(config.gps.waits_for_fix(), true),
        record_raw: false,
        excluded_ssids: config.excluded_ssids.clone(),
        gps_rate_hz: config.gps.bridge_rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ),
        build: Some(HostBuild {
            host_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            host_commit: option_env!("WARTUI_HOST_COMMIT").map(str::to_owned),
            release_tag: option_env!("WARTUI_RELEASE_TAG").map(str::to_owned),
        }),
    };
    let store = file.map(|file| Arc::new(file) as Arc<dyn SettingsStore>);
    // The simulator's link is no link to save.
    let settings = Settings::new(store, config, memory).simulated();
    let health = Box::new(wartui_desktop::health::read);
    match Session::start(session, link, None, Some(health), settings) {
        Ok(session) => {
            tracing::info!(db = %db.display(), nodes, "capture started");
            let snapshots = session.snapshots();
            Ok(Running { session, snapshots })
        }
        Err(Refused { reason, link }) => {
            let why = match &reason {
                Refusal::Store(error) => format!("creating {}: {error}", db.display()),
                Refusal::Incompatible(core) => words::incompatible(
                    core.version,
                    wartui_proto::link::BRIDGE_VERSION,
                    core.standing,
                ),
            };
            link.close().await;
            Err(why)
        }
    }
}

/// Stop the capture, close its link, let any Bluetooth link go, and name a port still held.
/// Returns whether the capture, if any, stopped cleanly.
async fn finish(running: Option<Running>) -> bool {
    let mut clean = true;
    if let Some(running) = running {
        match running.session.stop().await {
            Ok(end) => {
                tracing::info!(
                    written = end.report.written,
                    dropped = end.report.dropped,
                    "capture stopped"
                );
                end.link.close().await;
            }
            Err(error) => {
                tracing::error!(%error, "stopping the capture");
                clean = false;
            }
        }
    }
    wartui_bridge::close_all(wartui_bridge::CLOSE_WITHIN).await;
    for path in wartui_bridge::serial::held_ports(PORTS_CLOSE_WITHIN).await {
        tracing::warn!(path, "the port has not closed; unplug and replug the bridge's USB cable");
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::{Args, parse};

    fn args(text: &str) -> Result<Args, String> {
        parse(text.split_whitespace().map(Into::into))
    }

    #[test]
    fn args_read_every_flag_when_all_are_given() {
        let parsed = args("--sim 14 --config a.toml --log-file b.log").unwrap();
        assert_eq!(parsed.sim, Some(14));
        assert_eq!(parsed.config.as_deref(), Some(std::path::Path::new("a.toml")));
        assert_eq!(parsed.log_file.as_deref(), Some(std::path::Path::new("b.log")));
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
        assert!(args("--bridge 96:C4").is_err());
    }
}
