//! A capture's start and stop, as `wartui run` makes them, for the Pager.
//!
//! **Every capture goes in [`LOOT_DIR`]**, the Pager's loot directory, the simulator's included,
//! named as `wartui run` names one. `Store::create` makes no parents, so [`session_config`]
//! creates the directory first, and the main loop names it only once the device has announced
//! itself: a device that never answers leaves no empty capture behind. The device receiver's saved
//! database goes in the host's state directory instead, as `wartui run`'s does, out of the loot
//! the operator empties.
//!
//! **The capture starts in the scan mode Home picked.** The mode reaches the engine through the
//! session's config ([`session_config`]), which holds it until the scan starts, through the wait
//! for a fix too. Wi-Fi only is passed as well, so a P4 an earlier run left scanning Bluetooth
//! restarts as picked. The pick is not kept: the device keeps no scan mode, and `wartui.toml` has
//! no key for one.
//!
//! **The device's receiver places rows while it holds a fix, and a GPS receiver on the Pager's
//! USB-A port the rest of the time** (`wartui_app::position::Sources::fallback`). The search for it
//! ([`receiver`]) is held to that one port ([`USB_A`]): the Pager has serial ports of its own
//! inside, which pass for receivers and which only their place tells apart. There is no typed-in
//! position on a Pager, which has no keyboard. The simulator's capture reads no receiver.
//!
//! **The reader lets go of its port before `pineapd` can want it back, and nothing waits for
//! that.** [`Receiver`]'s drop is the first step of every stop and only sets a flag, which the
//! reader polls every 200 ms. `pineapd` is restarted last, by the adapter's helper, and takes over
//! a second to come up.
//!
//! **A capture that ends itself is stopped as a button stops one**, so what it borrowed goes back
//! whatever ended it. The Summary says why ([`Summary::reason`]).
//!
//! **Every capture but the simulator's borrows through the adapter's helper** ([`Borrowed`],
//! `crate::adapter`): `pineapd`'s GPS, its bands in 6 GHz only, and over Bluetooth the Pager's
//! adapter too. The helper outlives the app, so a killed capture over either link is given back.
//!
//! **Map on Home reads the same receiver with no capture** ([`HomeGps`]). It borrows `pineapd`'s
//! GPS through the helper, as a USB capture does, and searches the port once that is taken. It lets
//! go in a stop's order: the search first, then `pineapd` back through the helper ([`give_back`]).
//! Both are in one value, so `pineapd` goes back once, as the Map closes or the loop ends, and a
//! killed app's helper gives it back too.
//!
//! **[`stop`] runs the stop's steps in one of two orders.** A button stop stops the session, so
//! the last batch commits; closes the link and every transport `wartui_bridge::close_all` waits
//! for; names the ports still held; and gives back last, waiting for the helper, which takes some
//! seconds. A restarted `pineapd` with its GPS on opens the device's port, so it restarts only after
//! the wait for the app's handles to close. Over Bluetooth the link's close goes before the
//! adapter, since it runs on it, and the adapter's give-back waits for the transports itself.
//!
//! The firmware's stop gives a payload about a second between `SIGINT` and `SIGKILL`
//! (`docs/pager-findings.md` § "Payloads"). A signal stop commits the last batch first, then closes
//! the link, and leaves the give-back to the helper. Over USB the helper's input stays open until
//! the process exits, so the kernel closes it with the device's port. Over Bluetooth the link gets
//! [`SIGNAL_CLOSE_WITHIN`] and the radio a little more, then the helper's input closes. A signal
//! stop names no held port.

use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::civil::DateTime;
use wartui_app::disk::DiskSpace;
use wartui_app::position::Sources;
use wartui_app::session::{HostBuild, Refusal, Refused, Session, SessionConfig};
use wartui_app::settings::{Config, Link, Settings};
use wartui_app::view::CaptureStats;
use wartui_bridge::{BridgeInfo, LinkHandle};
use wartui_core::engine::StopReason;
use wartui_core::gps::Gps;
use wartui_core::record::SourceRadio;
use wartui_core::source::SightingFeed;
use wartui_core::store::StoreConfig;
use wartui_core::ubx;
use wartui_desktop::config::gps_aid_dir;
use wartui_desktop::gps::GpsConfig;

use crate::adapter::{Adapter, Lent};
use crate::wording;

/// Where every capture goes.
pub const LOOT_DIR: &str = "/root/loot/wartui";

/// The Pager's USB-A port, by its location on the USB bus, read from the Pager's sysfs
/// (`docs/pager-findings.md`). The Pager's internal hub is `1-1`: the port is its first, and the
/// serial chip inside the Pager is on its third. A receiver plugged straight in is at this
/// location, and one on a hub plugged in there is below it.
pub const USB_A: &str = "1-1.1";

/// How old a receiver's fix may be before the rows stop taking it: `wartui run`'s `--gps-max-age`
/// default.
pub const GPS_MAX_AGE: Duration = Duration::from_secs(5);

/// The longest a button stop waits for a serial port's handles to close before naming it held.
const PORTS_CLOSE_WITHIN: Duration = Duration::from_secs(2);

/// The longest a signal stop waits for a Bluetooth link to close.
const SIGNAL_CLOSE_WITHIN: Duration = Duration::from_millis(400);

/// What a run borrowed of the Pager, to give back however it ends. The simulator borrows nothing.
#[derive(Debug)]
pub enum Borrowed {
    /// `pineapd`'s settings alone, for a USB capture.
    Pineapd(Box<Lent>),
    /// The Pager's Bluetooth adapter, with `pineapd`'s settings for a capture.
    Adapter(Box<Adapter>),
}

/// The search for a GPS receiver on the Pager's USB-A port, which ends as this is dropped. The drop
/// waits for nothing (the module's `//!`).
#[derive(Debug)]
pub struct Receiver(Gps);

impl Receiver {
    /// What the search finds, for the capture's positions.
    #[must_use]
    pub fn gps(&self) -> Gps {
        self.0.clone()
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Search the Pager's USB-A port, and a hub there, for a GPS receiver, and read it.
#[must_use]
pub fn receiver() -> Receiver {
    let config = GpsConfig { max_age: GPS_MAX_AGE, ..GpsConfig::search().behind(USB_A) };
    Receiver(wartui_desktop::gps::spawn(config))
}

/// Map on Home's receiver: the search on the USB-A port, and `pineapd`'s GPS, lent for it by the
/// helper (the module's `//!`). Dropped, it stops the search, and the helper gives `pineapd` back
/// unwatched.
#[derive(Debug)]
pub struct HomeGps {
    receiver: Receiver,
    lent: Lent,
}

impl HomeGps {
    /// Search the USB-A port, `pineapd`'s GPS `lent` off it.
    #[must_use]
    pub fn start(lent: Lent) -> Self {
        Self { receiver: receiver(), lent }
    }

    /// What the search finds.
    #[must_use]
    pub const fn gps(&self) -> &Gps {
        &self.receiver.0
    }

    /// Stop the search, then give `pineapd` back as a USB capture's stop does: through the helper,
    /// waiting for it, or on a `signal` leaving it to the helper. Returns what may not be back, as
    /// the operator reads it.
    pub async fn stop(self, signal: bool) -> Option<String> {
        let Self { receiver, lent } = self;
        drop(receiver);
        give_back(Some(Borrowed::Pineapd(Box::new(lent))), signal).await
    }
}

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
    pub link: Option<Box<LinkHandle>>,
}

/// What a stopped capture counted and wrote, for the Summary screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// The capture file's name.
    pub file: String,
    /// The capture file, for the Summary's upload.
    pub path: PathBuf,
    /// What the capture counted, or `None` when a session task panicked.
    pub stats: Option<CaptureStats>,
    /// Why the capture ended itself, if it did.
    pub reason: Option<StopReason>,
    /// Rows written.
    pub written: u64,
    /// Rows lost, whether to a full write queue or a failed write.
    pub dropped: u64,
    /// Ports still held after the stop.
    pub held: Vec<String>,
    /// Whether a session task panicked, so the capture may not have saved completely.
    pub failed: bool,
    /// What may not have been given back, as the operator reads it.
    pub left: Option<String>,
}

/// A capture named for `now` in `dir`, created first, from the saved settings `saved`, scanning
/// Bluetooth beside Wi-Fi when `bluetooth`. `fallback` is the receiver that places rows until the
/// device's holds a fix. `sources` are the Pager's own radios the capture takes sightings from
/// beside the nodes (`crate::source`). One whose radio is Bluetooth has the capture's Bluetooth in
/// the nodes' place, for a capture that scans it. `sim` is the simulator's capture: test data, over
/// no link, whose device has no receiver to wait for.
///
/// # Errors
/// When `dir` cannot be created: the operator's line, the error logged.
pub fn session_config(
    dir: &Path,
    now: DateTime,
    saved: &Config,
    sim: bool,
    bluetooth: bool,
    fallback: Option<Gps>,
    sources: Vec<SightingFeed>,
) -> Result<Planned, String> {
    std::fs::create_dir_all(dir).map_err(|error| {
        tracing::warn!(dir = %dir.display(), %error, "creating the captures' directory");
        wording::CAPTURE_NOT_CREATED.to_owned()
    })?;
    let path = dir.join(wartui_app::capture::dated_path(now));
    let bridge = Some(Gps::bridged(GPS_MAX_AGE));
    let positions = Sources { bridge, fallback, ..Sources::default() };
    let hears_bluetooth =
        |source: &&SightingFeed| bluetooth && source.info().radio == SourceRadio::Bluetooth;
    let bluetooth_source = sources.iter().find(hears_bluetooth).map(SightingFeed::id);
    let config = SessionConfig {
        store: StoreConfig::new(&path),
        space: Box::new(DiskSpace::holding(&path)),
        notes: None,
        test_data: sim,
        link: (!sim).then(|| Link::Usb.into()),
        position: positions.chain(GPS_MAX_AGE),
        bluetooth,
        wait_for_fix: positions.waits_for_fix(saved.gps.waits_for_fix(), sim),
        record_raw: false,
        // A deaf node is recalibrated once; only `wartui run` has a flag that keeps it.
        recover_deaf: true,
        excluded_ssids: saved.excluded_ssids.clone(),
        gps_rate_hz: saved.gps.rate_hz.unwrap_or(ubx::DEFAULT_RATE_HZ),
        // Kept outside the loot, which the operator empties. The simulated device has no receiver.
        gps_aid_dir: (!sim).then(gps_aid_dir).flatten(),
        clock_trusted: wartui_desktop::clock::trusted(),
        build: Some(HostBuild {
            host_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            host_commit: option_env!("WARTUI_HOST_COMMIT").map(str::to_owned),
            release_tag: option_env!("WARTUI_RELEASE_TAG").map(str::to_owned),
        }),
        sources,
        bluetooth_source,
    };
    Ok(Planned { config, path })
}

/// Start `planned` over `link`, which announced `announced`, saving through `settings`. The link
/// recorded is the one the settings say the run is over. Call it inside a tokio runtime.
///
/// # Errors
/// [`NotStarted`], with the link, when the store cannot be created, the disk is nearly full or the
/// device is incompatible.
pub fn start(
    link: LinkHandle,
    announced: Option<BridgeInfo>,
    mut planned: Planned,
    settings: Settings,
) -> Result<Session, NotStarted> {
    if let Some(over) = settings.link() {
        planned.config.link = Some(over.into());
    }
    let health = Box::new(wartui_desktop::health::read);
    let bluetooth = planned.config.bluetooth;
    match Session::start(planned.config, link, announced, Some(health), settings) {
        Ok(session) => {
            tracing::info!(db = %planned.path.display(), bluetooth, "capture started");
            Ok(session)
        }
        Err(Refused { reason, link }) => {
            let why = match &reason {
                Refusal::Store(error) => {
                    tracing::warn!(db = %planned.path.display(), %error, "creating the capture");
                    wording::CAPTURE_NOT_CREATED.to_owned()
                }
                Refusal::NoSpace { free } => wording::no_space(*free),
                Refusal::NoSource(missing) => wording::no_source(*missing).to_owned(),
                Refusal::Incompatible(core) => wording::incompatible(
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
/// `//!`), giving back what it `borrowed`. A `signal` stop waits for no restart and names no held
/// port. The give-back runs whether or not the session stopped cleanly.
pub async fn stop(
    session: Session,
    file: &Path,
    borrowed: Option<Borrowed>,
    signal: bool,
) -> Summary {
    let (mut summary, link) = commit(session, file).await;
    release(&mut summary, link, borrowed, signal).await;
    summary
}

/// The first half of [`stop`]: stop `session`, whose capture is `file`, so its last batch commits.
/// Returns what it wrote and its link, still open.
pub async fn commit(session: Session, file: &Path) -> (Summary, Option<LinkHandle>) {
    let mut summary = Summary {
        file: file
            .file_name()
            .map_or_else(|| file.display().to_string(), |name| name.to_string_lossy().into_owned()),
        path: file.to_owned(),
        ..Summary::default()
    };
    match session.stop().await {
        Ok(end) => {
            tracing::info!(
                written = end.report.written,
                lost = end.report.lost(),
                reason = ?end.reason,
                "capture stopped"
            );
            summary.reason = end.reason;
            summary.written = end.report.written;
            summary.dropped = end.report.lost();
            summary.stats = Some(end.stats);
            (summary, end.link)
        }
        Err(error) => {
            tracing::error!(%error, "stopping the capture");
            summary.failed = true;
            (summary, None)
        }
    }
}

/// The second half of [`stop`]: close `link`, name the ports still held, and give back what the
/// capture `borrowed`, noting in `summary` what may not be back.
pub async fn release(
    summary: &mut Summary,
    link: Option<LinkHandle>,
    borrowed: Option<Borrowed>,
    signal: bool,
) {
    let borrowed = close(link, borrowed, signal).await;
    // An adapter's give-back waits for the transports itself, within the time a signal allows.
    if !matches!(borrowed, Some(Borrowed::Adapter(_))) {
        wartui_bridge::close_all(wartui_bridge::CLOSE_WITHIN).await;
        tracing::info!("transports closed");
    }
    if !signal {
        summary.held = wartui_bridge::serial::held_ports(PORTS_CLOSE_WITHIN).await;
        for path in &summary.held {
            tracing::warn!(
                path,
                "the port has not closed; unplug and replug the device's USB cable"
            );
        }
    }
    summary.left = give_back(borrowed, signal).await;
}

/// Let go of what a capture that never ran, or a pairing, holds: close its `link`, and give back
/// what it `borrowed`. Returns what may not be back, as the operator reads it.
pub async fn let_go(
    link: Option<LinkHandle>,
    borrowed: Option<Borrowed>,
    signal: bool,
) -> Option<String> {
    let borrowed = close(link, borrowed, signal).await;
    give_back(borrowed, signal).await
}

/// Close `link`, and return what was `borrowed`, to give back. On a `signal` a Bluetooth link's
/// close is cut short (the module's `//!`).
async fn close(
    link: Option<LinkHandle>,
    borrowed: Option<Borrowed>,
    signal: bool,
) -> Option<Borrowed> {
    let Some(link) = link else { return borrowed };
    if signal && matches!(borrowed, Some(Borrowed::Adapter(_))) {
        let closed = tokio::time::timeout(SIGNAL_CLOSE_WITHIN, link.close()).await;
        tracing::info!(in_time = closed.is_ok(), "link closed");
    } else {
        link.close().await;
        tracing::info!("link closed");
    }
    borrowed
}

/// Give back what was `borrowed`, the one way everything goes back: through the helper, waiting
/// for it, or on a `signal` leaving it to the helper, the adapter's radio stopped first. Returns
/// what may not be back, as the operator reads it.
pub async fn give_back(borrowed: Option<Borrowed>, signal: bool) -> Option<String> {
    match borrowed? {
        Borrowed::Pineapd(lent) if signal => {
            lent.abandon();
            None
        }
        Borrowed::Pineapd(lent) => lent.give_back().await.err(),
        Borrowed::Adapter(adapter) if signal => {
            adapter.abandon().await;
            None
        }
        Borrowed::Adapter(adapter) => adapter.give_back().await.err(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receiver_stops_its_search_when_it_is_dropped() {
        let receiver = Receiver(Gps::detached());
        let gps = receiver.gps();
        assert!(!gps.is_stopped());
        drop(receiver);
        assert!(gps.is_stopped());
    }
}
