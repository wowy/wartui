//! What the integration tests share: the simulated fleet, an app over it, and the waits on its
//! models.

use std::path::Path;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::timeout;
use wartui_app::session::HostBuild;
use wartui_app::settings::Settings;
use wartui_app::upload::Endpoints;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_bridge::{DisconnectCause, LinkEvent, LinkHandle, link_pair};
use wartui_core::feed::FixFeed;
use wartui_mobile::{App, AppModel, Deps, Dirs, Numbered};

/// The longest any wait below may take, on the paused clock, before the test fails rather than
/// hangs.
pub const WAIT: Duration = Duration::from_secs(120);

/// A simulated fleet of `nodes`, fast-forwarded so a few seconds cover whole sweeps.
pub fn fleet(nodes: u8) -> LinkHandle {
    SimTransport::new(SimConfig { node_count: nodes, speed: 60.0, ..Default::default() })
        .start()
        .expect("starting the simulator")
}

/// What an app is given: captures in `dir`, no Bluetooth, the phone's location feed `location`,
/// and upload sites no test reaches.
pub fn deps(dir: &Path, location: Option<FixFeed>) -> Deps {
    Deps {
        radio: None,
        settings: Settings::default(),
        location,
        health: None,
        dirs: Dirs { captures: dir.join("captures"), temp: dir.join("temp") },
        build: HostBuild::default(),
        endpoints: Endpoints {
            wdgwars: "http://127.0.0.1:9".to_owned(),
            wigle: "http://127.0.0.1:9".to_owned(),
        },
    }
}

/// Wait for a model of `app` that `seen` holds for, and return it.
pub async fn until(app: &App, seen: impl Fn(&AppModel) -> bool) -> Numbered<AppModel> {
    timeout(WAIT, async {
        let mut model = app.model();
        while !seen(&model.value) {
            model = app.next_model(model.seq).await.expect("the app is running");
        }
        model
    })
    .await
    .expect("a model in time")
}

/// Whether `dir` holds any capture file.
pub fn captures(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".db"))
        .collect();
    names.sort();
    names
}

/// A simulated fleet of `nodes` behind a link a test drops and restores: while `down` holds
/// `true` the link reads as down and nothing crosses it, and when it turns `false` the bridge
/// announces itself again, as a transport that reconnects reports it.
pub fn relayed(nodes: u8, mut down: watch::Receiver<bool>) -> LinkHandle {
    let mut sim = fleet(nodes);
    let (handle, mut plumbing) = link_pair();
    tokio::spawn(async move {
        let mut announced = None;
        let mut dropped = false;
        loop {
            tokio::select! {
                event = sim.recv() => {
                    let Some(event) = event else { break };
                    if let LinkEvent::Connected(info) = &event {
                        announced = Some(info.clone());
                    }
                    if !dropped && plumbing.events.send(event).await.is_err() {
                        break;
                    }
                }
                command = plumbing.commands.recv() => {
                    let Some(command) = command else { break };
                    plumbing.commands.done(1);
                    if !dropped {
                        let _ = sim.send_bulk(command);
                    }
                }
                changed = down.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    dropped = *down.borrow_and_update();
                    let event = if dropped {
                        let reason = "the device disconnected".to_owned();
                        LinkEvent::Disconnected { reason, cause: DisconnectCause::Other }
                    } else {
                        match &announced {
                            Some(info) => LinkEvent::Connected(info.clone()),
                            None => continue,
                        }
                    };
                    if plumbing.events.send(event).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    handle
}
