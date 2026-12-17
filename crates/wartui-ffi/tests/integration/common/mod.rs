//! What the binding's tests share: a loopback radio over a `WireSim`, one whose fleet is behind or
//! one that also hears other bridges, settings and secret stores held in
//! memory, an edit of only the host's rows, a release served on a local listener, and a wait with
//! a deadline on an app's models.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::time::timeout;
use wartui_app::settings::ApiKeys;
use wartui_ffi::{
    App, AppModelNumbered, Completion, DriverError, Heard, Radio, RadioDriver, SecretStore,
    SettingsEdit, SettingsStore, StoreFailure, WireSim,
};
use wartui_mobile::AppModel;
use wartui_proto::mac;

/// The longest any wait takes before the test fails rather than hangs. The simulator announces
/// within a second, and its nodes heartbeat within a few.
pub const WAIT: Duration = Duration::from_secs(15);

/// The key the loopback radio knows its one bridge by.
pub const PEER: &str = "loopback";

/// A phone's radio over a [`WireSim`]: it hears the one bridge on a scan, and answers every
/// request from a task of the test's runtime, never inside the call, as a phone's stack does.
pub struct Loopback {
    sim: Arc<WireSim>,
    radio: Mutex<Weak<Radio>>,
    tasks: Handle,
    pumping: AtomicBool,
    /// The two octets of each other bridge a scan hears, which never connects.
    others: Vec<[u8; 2]>,
    /// Scans started.
    scans: AtomicUsize,
}

impl Loopback {
    /// A radio over a fresh simulated bridge with three nodes. Call it inside a tokio runtime.
    pub fn radio() -> Arc<Radio> {
        Self::steered().0
    }

    /// [`Self::radio`], and the driver, to steer. Call it inside a tokio runtime.
    pub fn steered() -> (Arc<Radio>, Arc<Self>) {
        Self::built(WireSim::start(3, 185), &[])
    }

    /// [`Self::radio`], over a bridge whose three nodes run a minor version behind this build's,
    /// so UPDATE offers to update them. Call it inside a tokio runtime.
    pub fn behind() -> Arc<Radio> {
        Self::built(WireSim::start_behind(3, 185), &[]).0
    }

    /// [`Self::steered`], whose scans also hear a bridge advertising each of `others`, none of
    /// which connects. Call it inside a tokio runtime.
    pub fn several(others: &[[u8; 2]]) -> (Arc<Radio>, Arc<Self>) {
        Self::built(WireSim::start(3, 185), others)
    }

    fn built(sim: Arc<WireSim>, others: &[[u8; 2]]) -> (Arc<Radio>, Arc<Self>) {
        let driver = Arc::new(Self {
            sim,
            radio: Mutex::new(Weak::new()),
            tasks: Handle::current(),
            pumping: AtomicBool::new(false),
            others: others.to_vec(),
            scans: AtomicUsize::new(0),
        });
        let radio = Radio::new(driver.clone());
        *driver.radio.lock().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(&radio);
        (radio, driver)
    }

    /// How many scans have started.
    pub fn scans(&self) -> usize {
        self.scans.load(Ordering::Relaxed)
    }

    /// The last two octets the bridge advertises, as `44:C0`.
    pub fn tail(&self) -> String {
        mac::octets(&self.sim.id()).to_string()
    }

    fn radio_later(&self) -> Weak<Radio> {
        self.radio.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Answer `request` with `outcome`, from another task.
    fn answer(&self, request: u64, outcome: Completion) {
        let radio = self.radio_later();
        self.tasks.spawn(async move {
            if let Some(radio) = radio.upgrade() {
                radio.completed(request, outcome);
            }
        });
    }
}

impl RadioDriver for Loopback {
    fn pairs_on_connect(&self) -> Result<bool, DriverError> {
        Ok(true)
    }

    fn recall(&self, request: u64, _key: String) -> Result<(), DriverError> {
        self.answer(request, Completion::Recalled { known: false });
        Ok(())
    }

    fn known(&self, request: u64) -> Result<(), DriverError> {
        self.answer(request, Completion::Known { bridges: Vec::new() });
        Ok(())
    }

    fn start_scan(&self, request: u64) -> Result<(), DriverError> {
        self.scans.fetch_add(1, Ordering::Relaxed);
        self.answer(request, Completion::Done);
        let (radio, id, others) = (self.radio_later(), self.sim.id(), self.others.clone());
        self.tasks.spawn(async move {
            let Some(radio) = radio.upgrade() else { return };
            radio.heard(Heard { peer: PEER.to_owned(), id: Some(id), name: None, live: true });
            for (n, other) in others.into_iter().enumerate() {
                let peer = format!("other {n}");
                radio.heard(Heard { peer, id: Some(other.to_vec()), name: None, live: true });
            }
        });
        Ok(())
    }

    fn stop_scan(&self) -> Result<(), DriverError> {
        Ok(())
    }

    fn connect(&self, request: u64, _peer: String, _may_pair: bool) -> Result<(), DriverError> {
        self.answer(request, Completion::Connected { made: true });
        Ok(())
    }

    fn abandon(&self, _peer: String) -> Result<(), DriverError> {
        Ok(())
    }

    fn discover(&self, request: u64, _peer: String) -> Result<(), DriverError> {
        self.answer(request, Completion::Done);
        Ok(())
    }

    fn subscribe(&self, request: u64, peer: String) -> Result<(), DriverError> {
        self.answer(request, Completion::Done);
        if !self.pumping.swap(true, Ordering::Relaxed) {
            let (radio, sim) = (self.radio_later(), Arc::clone(&self.sim));
            self.tasks.spawn(async move {
                while let Some(bytes) = sim.notified().await {
                    let Some(radio) = radio.upgrade() else { return };
                    radio.notified(peer.clone(), bytes);
                }
            });
        }
        Ok(())
    }

    fn mtu(&self, _peer: String) -> Result<u16, DriverError> {
        Ok(185)
    }

    fn write(
        &self,
        request: u64,
        _peer: String,
        bytes: Vec<u8>,
        _with_response: bool,
    ) -> Result<(), DriverError> {
        self.sim.write(bytes);
        self.answer(request, Completion::Done);
        Ok(())
    }

    fn is_connected(&self, _peer: String) -> Result<bool, DriverError> {
        Ok(true)
    }

    fn close(&self, _peer: String, _unsubscribe: bool) -> Result<(), DriverError> {
        Ok(())
    }
}

/// A settings store held in memory.
#[derive(Default)]
pub struct Memory {
    text: Mutex<Option<String>>,
}

impl Memory {
    /// A store holding `text`.
    pub fn holding(text: &str) -> Arc<Self> {
        Arc::new(Self { text: Mutex::new(Some(text.to_owned())) })
    }

    /// What it holds now.
    pub fn text(&self) -> Option<String> {
        self.text.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl SettingsStore for Memory {
    fn load(&self) -> Result<Option<String>, StoreFailure> {
        Ok(self.text())
    }

    fn save(&self, text: String, _secret: bool) -> Result<(), StoreFailure> {
        *self.text.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
        Ok(())
    }

    fn place(&self) -> Result<String, StoreFailure> {
        Ok("memory".to_owned())
    }
}

/// API keys held in memory, where a phone would use its Keychain or Keystore.
#[derive(Default)]
pub struct Secrets {
    text: Mutex<Option<String>>,
}

impl Secrets {
    /// What it holds now.
    pub fn text(&self) -> Option<String> {
        self.text.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl SecretStore for Secrets {
    fn load(&self) -> Result<Option<String>, StoreFailure> {
        Ok(self.text())
    }

    fn save(&self, text: String) -> Result<(), StoreFailure> {
        *self.text.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
        Ok(())
    }
}

/// An edit of the rows the host holds, the bridge's left unmoved and the list empty.
pub fn host_rows(remember_bridge: bool, wait_for_fix: bool) -> SettingsEdit {
    SettingsEdit {
        pool: None,
        planner: None,
        fan_duty_pct: None,
        bluetooth: None,
        wardrive_esp: None,
        sd_log: None,
        sd_speed: None,
        gps_rate_hz: None,
        remember_bridge,
        wait_for_fix,
        api_keys: ApiKeys::default(),
        excluded_ssids: Vec::new(),
    }
}

/// The first model of `app` that `done` holds for, within [`WAIT`].
pub async fn until_model(app: &App, mut done: impl FnMut(&AppModel) -> bool) -> AppModelNumbered {
    let following = async {
        let mut model = app.model();
        while !done(&model.value) {
            model = app.next_model(model.seq).await.expect("the app is running");
        }
        model
    };
    timeout(WAIT, following).await.expect("a model in time")
}

/// A local listener serving each `(path, body)` it is asked for, for `requests` requests, and
/// a 404 for any other path. Returns the base URL and the thread, which ends once it has answered
/// them all.
pub fn serve(
    files: Vec<(String, Vec<u8>)>,
    requests: usize,
) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    let base = format!("http://{}", listener.local_addr().expect("its address"));
    let serving = std::thread::spawn(move || {
        for _ in 0..requests {
            let (mut stream, _) = listener.accept().expect("a request");
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).expect("the request");
                assert!(n > 0, "the client hung up mid-request");
                request.extend_from_slice(&buf[..n]);
            }
            let line = String::from_utf8_lossy(&request).lines().next().unwrap_or("").to_owned();
            let path = line.split(' ').nth(1).unwrap_or("").to_owned();
            let found = files.iter().find(|(served, _)| *served == path);
            let (status, body) = match found {
                Some((_, body)) => ("200 OK", body.clone()),
                None => ("404 Not Found", Vec::new()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).expect("the answer");
            stream.write_all(&body).expect("the answer's body");
        }
    });
    (base, serving)
}
