//! A capture's start and stop, as `wartui run` makes them, for the Pager.
//!
//! **Every capture goes in [`LOOT_DIR`]**, the Pager's loot directory, the simulator's included,
//! named as `wartui run` names one. `Store::create` makes no parents, so [`session_config`]
//! creates the directory first, and the main loop names it only once the bridge has announced
//! itself: a bridge that never answers leaves no empty capture behind. The bridge receiver's saved
//! database goes in the host's state directory instead, as `wartui run`'s does, out of the loot
//! the operator empties.
//!
//! **The capture starts in the scan mode Home picked.** [`start`] sends it as `SetBluetooth`
//! before the bridge's first `Status`, and the engine holds it until it starts the scan, through
//! the wait for a fix too. It is sent for Wi-Fi only as well, so a P4 an earlier run left scanning
//! Bluetooth restarts as picked. The pick is not kept: the bridge keeps no scan mode, and
//! `wartui.toml` has no key for one.
//!
//! **The bridge's receiver is the only position tier.** A host GPS search would probe the Pager's
//! own serial ports, and there is no typed-in position on a device with no keyboard.
//!
//! **[`stop`] runs the stop's steps in one of two orders.** A button stop stops the session, so
//! the last batch commits; closes the link and every transport `wartui_bridge::close_all` waits
//! for; names the ports still held; and gives `pineapd`'s GPS back last. A restarted `pineapd`
//! with its GPS on opens the bridge's port, so it restarts only after the wait for the app's
//! handles to close.
//!
//! The firmware's stop gives a payload about a second between `SIGINT` and `SIGKILL`
//! (`docs/pager-findings.md` § "Payloads"). A signal stop commits the last batch first, with the
//! core to itself: `pineapd`'s restart competes with the commit for the Pager's one core. It then
//! gives `pineapd` back, ahead of the link's close and `close_all`, the steps that could outlast
//! the `SIGKILL`. The `uci set` is quick and the restart is not waited for; `pineapd` takes over
//! a second to come up, by which time the binary has exited. A signal stop names no held port.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::NaiveDateTime;
use wartui_app::position::Sources;
use wartui_app::session::{HostBuild, Refusal, Refused, Session, SessionConfig};
use wartui_app::settings::{Config, Link, Settings};
use wartui_bridge::{BridgeInfo, LinkHandle};
use wartui_core::engine::Command;
use wartui_core::gps::Gps;
use wartui_core::store::StoreConfig;
use wartui_core::ubx;
use wartui_desktop::config::gps_aid_dir;

use crate::pineapd::{self, Taken};
use crate::words;

/// Where every capture goes.
pub const LOOT_DIR: &str = "/root/loot/wartui";

/// How old a bridge receiver's fix may be before the rows stop taking it: `wartui run`'s
/// `--gps-max-age` default.
pub const GPS_MAX_AGE: Duration = Duration::from_secs(5);

/// The longest a button stop waits for a serial port's handles to close before naming it held.
const PORTS_CLOSE_WITHIN: Duration = Duration::from_secs(2);

/// A capture ready to start, and where it goes.
#[derive(Debug)]
pub struct Planned {
    /// What the session is started with.
    pub config: SessionConfig,
    /// The capture file.
    pub path: PathBuf,
}

/// A capture that did not start: why, and the link it would have run over, still open.
#[derive(Debug)]
pub struct NotStarted {
    /// Why, in the operator's words.
    pub why: String,
    /// The link, to close.
    pub link: Box<LinkHandle>,
}

/// What a stopped capture wrote, for the Summary screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// The capture file's name.
    pub file: String,
    /// Rows written.
    pub written: u64,
    /// Rows dropped.
    pub dropped: u64,
    /// Ports still held after the stop.
    pub held: Vec<String>,
    /// Whether a session task panicked, so the capture may not have closed out.
    pub failed: bool,
}

/// A capture named for `now` in `dir`, created first, from the saved settings `saved`. `sim` is the
/// simulator's capture: test data, over no link, whose bridge has no receiver to wait for.
///
/// # Errors
/// When `dir` cannot be created, naming it.
pub fn session_config(
    dir: &Path,
    now: NaiveDateTime,
    saved: &Config,
    sim: bool,
) -> Result<Planned, String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("creating {}: {error}", dir.display()))?;
    let path = dir.join(wartui_app::capture::dated_path(now));
    let sources = Sources { bridge: Some(Gps::bridged(GPS_MAX_AGE)), ..Sources::default() };
    let config = SessionConfig {
        store: StoreConfig::new(&path),
        notes: None,
        test_data: sim,
        link: (!sim).then(|| Link::Usb.into()),
        position: sources.chain(GPS_MAX_AGE),
        wait_for_fix: sources.waits_for_fix(saved.gps.waits_for_fix(), sim),
        record_raw: false,
        excluded_ssids: saved.excluded_ssids.clone(),
        gps_rate_hz: saved.gps.bridge_rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ),
        // Kept outside the loot, which the operator empties. The simulated bridge has no receiver.
        gps_aid_dir: (!sim).then(gps_aid_dir).flatten(),
        clock_trusted: wartui_desktop::clock::trusted(),
        build: Some(HostBuild {
            host_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            host_commit: option_env!("WARTUI_HOST_COMMIT").map(str::to_owned),
            release_tag: option_env!("WARTUI_RELEASE_TAG").map(str::to_owned),
        }),
    };
    Ok(Planned { config, path })
}

/// Start `planned` over `link`, which announced `announced`, saving through `settings`, scanning
/// Bluetooth beside Wi-Fi when `bluetooth`. Call it inside a tokio runtime.
///
/// # Errors
/// [`NotStarted`], with the link, when the store cannot be created or the bridge is incompatible.
pub fn start(
    link: LinkHandle,
    announced: Option<BridgeInfo>,
    planned: Planned,
    settings: Settings,
    bluetooth: bool,
) -> Result<Session, NotStarted> {
    let health = Box::new(wartui_desktop::health::read);
    match Session::start(planned.config, link, announced, Some(health), settings) {
        Ok(session) => {
            tracing::info!(db = %planned.path.display(), bluetooth, "capture started");
            // A fresh session's queue is empty, so this fails only if the engine has already
            // stopped, which ends the capture anyway.
            if session.controls().command(Command::SetBluetooth(bluetooth)).is_err() {
                tracing::warn!(
                    bluetooth,
                    "the engine is busy or has stopped; the picked scan mode was not sent"
                );
            }
            Ok(session)
        }
        Err(Refused { reason, link }) => {
            let why = match &reason {
                Refusal::Store(error) => format!("creating {}: {error}", planned.path.display()),
                Refusal::Incompatible(core) => words::incompatible(
                    core.version,
                    wartui_proto::link::BRIDGE_VERSION,
                    core.standing,
                ),
            };
            Err(NotStarted { why, link })
        }
    }
}

/// Stop `session`, whose capture is `file`, and run the rest of the stop in order (the module's
/// `//!`), giving back what `taken` changed. On a `signal` it gives `pineapd` back right after the
/// commit, ahead of the link's close, waits for no restart and names no held port. The give-back
/// runs whether or not the session stopped cleanly.
pub async fn stop(session: Session, file: &Path, taken: Option<Taken>, signal: bool) -> Summary {
    let mut summary = Summary {
        file: file
            .file_name()
            .map_or_else(|| file.display().to_string(), |name| name.to_string_lossy().into_owned()),
        ..Summary::default()
    };
    let link = match session.stop().await {
        Ok(end) => {
            tracing::info!(
                written = end.report.written,
                dropped = end.report.dropped,
                "capture stopped"
            );
            summary.written = end.report.written;
            summary.dropped = end.report.dropped;
            Some(end.link)
        }
        Err(error) => {
            tracing::error!(%error, "stopping the capture");
            summary.failed = true;
            None
        }
    };
    let mut taken = taken;
    if signal {
        give_back(taken.take(), false).await;
    }
    if let Some(link) = link {
        link.close().await;
        tracing::info!("link closed");
    }
    wartui_bridge::close_all(wartui_bridge::CLOSE_WITHIN).await;
    tracing::info!("transports closed");
    if !signal {
        summary.held = wartui_bridge::serial::held_ports(PORTS_CLOSE_WITHIN).await;
        for path in &summary.held {
            tracing::warn!(
                path,
                "the port has not closed; unplug and replug the bridge's USB cable"
            );
        }
        give_back(taken, true).await;
    }
    summary
}

/// Give back what `taken` changed, off the runtime's workers, waiting for `pineapd`'s restart when
/// `wait`.
pub async fn give_back(taken: Option<Taken>, wait: bool) {
    let Some(taken) = taken.filter(Taken::changed) else { return };
    let restored =
        tokio::task::spawn_blocking(move || pineapd::give_back(&mut pineapd::System, taken, wait));
    if restored.await.is_err() {
        tracing::error!("giving pineapd back panicked");
    }
}

/// Take `pineapd`'s GPS off the bridge's port, off the runtime's workers.
pub async fn take() -> Option<Taken> {
    tokio::task::spawn_blocking(|| pineapd::take(&mut pineapd::System)).await.ok()
}
