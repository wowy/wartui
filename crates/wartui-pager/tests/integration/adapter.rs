//! The Bluetooth adapter borrowed and given back with real processes: a helper that outlives the
//! app, and an app killed with `SIGKILL`.
//!
//! **The processes are this test binary**, run again for one ignored test that plays the helper or
//! the app and does nothing without its environment variable. The helper runs the real
//! `adapter::hold` over a Pager made of files in a scratch directory, with its journal there too.
//! So the seam is a library argument, and nothing in `wartui-pager` can reach a fake Pager. The
//! test harness prints on standard output, so a shell points that away first, and the helper says
//! its lines on descriptor 3.

use std::convert::Infallible;
use std::fs::{self, OpenOptions};
use std::io::{self, BufReader, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bt_hci_transport::{PacketToController, PacketToHost, ReadHciError, Transport};
use wartui_bridge::ble::BleTransport;
use wartui_central::BondStore;
use wartui_pager::adapter::{self, Host, KEY, Keeper, Opened, Opening, Purpose, Taking, Waits};
use wartui_pager::capture::{self, Borrowed};
use wartui_pager::pineapd;
use wartui_pager::shell::Shell;
use wartui_pager::wording;

/// The scratch directory a process of these tests plays its part in.
const SCRATCH: &str = "WARTUI_PAGER_TEST_ADAPTER";

/// The longest a step takes before the test fails.
const WITHIN: Duration = Duration::from_secs(20);

/// A Pager made of files: `did` lists what was done, `bound` exists while btusb has the adapter,
/// `pending` holds `blue5`'s uncommitted setting, `gps` holds `pineapd`'s once it is changed,
/// `stuck` refuses every bind, `gps-stuck` refuses `pineapd`'s setting, and `slow` holds the
/// give-back up.
struct Scratch(PathBuf);

impl Scratch {
    fn note(&self, line: &str) -> io::Result<()> {
        let file = OpenOptions::new().create(true).append(true).open(self.0.join("did"));
        writeln!(file?, "{line}")
    }
}

impl Shell for Scratch {
    fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>> {
        self.note(&argv.join(" "))?;
        if let Some(key) = argv.iter().find_map(|word| word.strip_prefix(pineapd::KEY)) {
            let gps = self.0.join("gps");
            return Ok(match key.strip_prefix('=') {
                None => Some(fs::read_to_string(&gps).unwrap_or_else(|_| "1".to_owned())),
                Some(_) if self.0.join("gps-stuck").exists() => None,
                Some(value) => fs::write(gps, value).map(|()| Some(String::new()))?,
            });
        }
        let pending = self.0.join("pending");
        let hci = fs::read_to_string(&pending);
        Ok(Some(match argv {
            [.., "get", _] => hci.unwrap_or_else(|_| "0".to_owned()),
            [_, "changes", _] => hci.map(|hci| format!("{KEY}='{hci}'\n")).unwrap_or_default(),
            [_, "set", change] => {
                fs::write(pending, change.rsplit('=').next().unwrap_or_default())?;
                String::new()
            }
            [_, "revert", _] => {
                fs::remove_file(pending)?;
                String::new()
            }
            _ => return Err(io::ErrorKind::Unsupported.into()),
        }))
    }

    fn restart(&mut self, argv: &[&str], _wait: bool) -> io::Result<()> {
        self.note(&argv.join(" "))
    }

    fn exists(&mut self, _path: &str) -> bool {
        self.0.join("bound").exists()
    }

    fn write(&mut self, path: &str, text: &str) -> io::Result<()> {
        let file = path.rsplit('/').next().unwrap_or_default();
        self.note(&format!("{file} < {text}"))?;
        if file == "unbind" {
            return fs::remove_file(self.0.join("bound"));
        }
        if self.0.join("stuck").exists() {
            return Err(io::ErrorKind::ResourceBusy.into());
        }
        fs::write(self.0.join("bound"), "")
    }
}

impl Host for Scratch {
    fn adapter(&mut self) -> Result<Option<String>, String> {
        Ok(Some("1-1.2".to_owned()))
    }

    fn power_off(&mut self, device: &str) -> Result<(), String> {
        while self.0.join("slow").exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.note(&format!("off {device}")).map_err(|error| error.to_string())
    }
}

/// A capture's take.
const TAKEN: [&str; 8] = [
    "uci -q get blue5.main.hci",
    "uci changes blue5",
    "uci -q get pineapd.@pineapd[0].pineapgps",
    "uci set blue5.main.hci=1",
    "/etc/init.d/blue5 restart",
    "unbind < 1-1.2:1.0",
    "uci set pineapd.@pineapd[0].pineapgps=0",
    "/etc/init.d/pineapd restart",
];
const GIVEN_BACK: [&str; 8] = [
    "off 1-1.2",
    "bind < 1-1.2:1.0",
    "uci changes blue5",
    "uci revert blue5.main.hci",
    "uci -q get blue5.main.hci",
    "/etc/init.d/blue5 restart",
    "uci set pineapd.@pineapd[0].pineapgps=1",
    "/etc/init.d/pineapd restart",
];

/// A fresh scratch Pager, its adapter with btusb.
fn scratch() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temp dir");
    fs::write(dir.path().join("bound"), "").expect("a file");
    dir
}

/// What was done in `dir`, in order.
fn did(dir: &Path) -> Vec<String> {
    let text = fs::read_to_string(dir.join("did")).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

fn taken_and_given_back() -> Vec<String> {
    TAKEN.iter().chain(&GIVEN_BACK).map(|line| (*line).to_owned()).collect()
}

/// This binary, to run the ignored test `part` in `dir`.
fn this_binary(part: &str, dir: &Path) -> io::Result<Command> {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "exec \"$0\" \"$@\" 3>&1 >/dev/null"]).arg(std::env::current_exe()?);
    command.args(["--exact", part, "--ignored", "--nocapture"]).env(SCRATCH, dir);
    Ok(command)
}

/// A keeper whose helpers run in `dir`, and whose adapter opens by `open`.
fn keeper(dir: &Path, open: impl Fn(String) -> Opening + Send + Sync + 'static) -> Keeper {
    let at = dir.to_path_buf();
    let helper = move || this_binary("adapter::plays_the_helper", &at);
    Keeper::with(helper, dir.join("journal"), open)
}

/// An adapter that fails at its first transfer, as one that was unplugged does.
struct Gone;

/// What [`Gone`] answers.
#[derive(Debug)]
struct Unplugged;

impl std::fmt::Display for Unplugged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the adapter is gone")
    }
}

impl std::error::Error for Unplugged {}

impl embedded_io::Error for Unplugged {
    fn kind(&self) -> embedded_io::ErrorKind {
        embedded_io::ErrorKind::NotConnected
    }
}

impl From<ReadHciError<Infallible>> for Unplugged {
    fn from(_: ReadHciError<Infallible>) -> Self {
        Self
    }
}

impl embedded_io::ErrorType for Gone {
    type Error = Unplugged;
}

impl Transport for Gone {
    async fn read<'a, P: PacketToHost<'a>>(&self, _rx: &'a mut [u8]) -> Result<P, Unplugged> {
        Err(Unplugged)
    }

    async fn write<P: PacketToController>(&self, _tx: &P) -> Result<(), Unplugged> {
        Err(Unplugged)
    }
}

fn gone(device: String) -> Opening {
    Box::pin(async move {
        assert_eq!(device, "1-1.2");
        Opened::start(Arc::new(Gone), BondStore::in_memory()).map_err(|error| error.to_string())
    })
}

/// Wait until `done` holds.
fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + WITHIN;
    while !done() {
        assert!(Instant::now() < deadline, "{what} did not happen in time");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Not a test of its own: the helper process of the tests below.
#[test]
#[ignore = "the helper process the other tests start"]
fn plays_the_helper() {
    let Some(dir) = std::env::var_os(SCRATCH).map(PathBuf::from) else { return };
    let mut says = OpenOptions::new().write(true).open("/dev/fd/3").expect("descriptor 3");
    let waits = Waits { lock: Duration::from_secs(5), bind: Duration::from_millis(300) };
    let journal = dir.join("journal");
    let mut input = BufReader::new(io::stdin());
    adapter::hold(&mut Scratch(dir), &journal, waits, &mut input, &mut says);
}

/// Not a test of its own: the app process of the test that kills it.
#[test]
#[ignore = "the app process another test starts and kills"]
fn plays_the_app() {
    let Some(dir) = std::env::var_os(SCRATCH).map(PathBuf::from) else { return };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    runtime.expect("a runtime").block_on(async {
        let mut taking = keeper(&dir, gone).take(Purpose::Capture);
        let _adapter = taking.ready().await.expect("ready");
        fs::write(dir.join("holding"), "").expect("a file");
        std::future::pending::<()>().await;
    });
}

#[tokio::test]
async fn adapter_helper_gives_back_when_the_capture_is_done() {
    let dir = scratch();
    let keeper = keeper(dir.path(), gone);
    let mut taking = keeper.take(Purpose::Capture);
    let adapter = taking.ready().await.expect("ready");
    assert_eq!(did(dir.path()), TAKEN);
    assert!(!keeper.abandoned(), "its helper lives");

    // Over a radio that has died, as one does mid-capture.
    let link = BleTransport::new(adapter.radio()).start().expect("a link");
    let borrowed = Some(Borrowed::Adapter(Box::new(adapter)));
    assert_eq!(capture::let_go(Some(link), borrowed, false).await, None);

    assert_eq!(did(dir.path()), taken_and_given_back());
    assert_eq!(fs::read_to_string(dir.path().join("journal")).expect("the journal"), "");
}

/// A keeper and its first take, whose adapter is freed and never opens. A second take's opens.
async fn opening_forever(dir: &Path) -> (Keeper, Taking) {
    let opening = Arc::new(AtomicBool::new(false));
    let first_never = {
        let opening = Arc::clone(&opening);
        move |device| -> Opening {
            if opening.swap(true, Ordering::Relaxed) {
                return gone(device);
            }
            Box::pin(std::future::pending())
        }
    };
    let keeper = keeper(dir, first_never);
    let mut taking = keeper.take(Purpose::Capture);
    let deadline = Instant::now() + WITHIN;
    while !opening.load(Ordering::Relaxed) {
        assert!(Instant::now() < deadline, "the helper did not free the adapter in time");
        let waited = tokio::time::timeout(Duration::from_millis(20), taking.ready()).await;
        assert!(waited.is_err(), "it is never ready");
    }
    (keeper, taking)
}

#[tokio::test]
async fn adapter_is_waited_for_when_this_run_still_gives_it_back() {
    let dir = scratch();
    let (keeper, taking) = opening_forever(dir.path()).await;
    fs::write(dir.path().join("slow"), "").expect("a file");
    // A paused clock runs to the end of the wait, which the helper outlasts.
    tokio::time::pause();
    assert_eq!(taking.cancel().await, Err(wording::ADAPTER_SLOW.to_owned()));
    tokio::time::resume();

    let mut taking = keeper.take(Purpose::Capture);
    let waited = tokio::time::timeout(Duration::from_millis(300), taking.ready()).await;
    assert!(waited.is_err(), "it waits for its own helper");
    assert_eq!(did(dir.path()), TAKEN, "and takes nothing meanwhile");
    // Given up and started again, it still waits.
    assert_eq!(taking.cancel().await, Err(wording::ADAPTER_SLOW.to_owned()));
    let mut taking = keeper.take(Purpose::Capture);

    fs::remove_file(dir.path().join("slow")).expect("removed");
    let adapter = taking.ready().await.expect("ready, and nobody else blamed");
    let twice = [taken_and_given_back(), TAKEN.map(str::to_owned).to_vec()].concat();
    assert_eq!(did(dir.path()), twice);
    assert_eq!(adapter.give_back().await, Ok(()));
}

#[tokio::test]
async fn adapter_is_never_taken_when_the_take_is_given_up_while_another_wartui_has_it() {
    let dir = scratch();
    let other = keeper(dir.path(), gone);
    let adapter = other.take(Purpose::Capture).ready().await.expect("ready");
    let mut taking = keeper(dir.path(), gone).take(Purpose::Capture);
    let waited = tokio::time::timeout(Duration::from_millis(300), taking.ready()).await;
    assert!(waited.is_err(), "it waits for the lock");
    let began = Instant::now();
    assert_eq!(taking.cancel().await, Ok(()));
    assert!(began.elapsed() < Duration::from_secs(1), "there is nothing to wait for");

    assert_eq!(adapter.give_back().await, Ok(()));
    let adapter = other.take(Purpose::Capture).ready().await.expect("ready");
    let twice = [taken_and_given_back(), TAKEN.map(str::to_owned).to_vec()].concat();
    assert_eq!(did(dir.path()), twice, "the one given up took nothing");
    assert_eq!(adapter.give_back().await, Ok(()));
}

#[tokio::test]
async fn adapter_helper_gives_back_when_the_take_is_canceled() {
    let dir = scratch();
    let (_keeper, taking) = opening_forever(dir.path()).await;
    assert_eq!(taking.cancel().await, Ok(()));
    assert_eq!(did(dir.path()), taken_and_given_back());
}

#[tokio::test]
async fn adapter_helper_gives_back_when_the_adapter_does_not_open() {
    let dir = scratch();
    let fails = |_| -> Opening { Box::pin(async { Err("no firmware".to_owned()) }) };
    let mut taking = keeper(dir.path(), fails).take(Purpose::Capture);
    let why = taking.ready().await.err();
    assert_eq!(why.as_deref(), Some(wording::ADAPTER_NOT_TAKEN));
    assert_eq!(taking.cancel().await, Ok(()));
    assert_eq!(did(dir.path()), taken_and_given_back());
}

#[test]
fn adapter_helper_gives_back_when_the_app_is_killed() {
    let dir = scratch();
    // A process group of its own, all of it killed, as the firmware kills a payload's.
    let mut app = this_binary("adapter::plays_the_app", dir.path())
        .and_then(|mut app| app.stdout(Stdio::null()).process_group(0).spawn())
        .expect("the app");
    until("the take", || dir.path().join("holding").exists());
    assert_eq!(did(dir.path()), TAKEN);

    let group = format!("-{}", app.id());
    let killed = Command::new("kill").args(["-KILL", "--", &group]).status();
    assert!(killed.expect("kill runs").success());
    app.wait().expect("reaped");

    until("the give-back", || {
        fs::read_to_string(dir.path().join("journal")).is_ok_and(|text| text.is_empty())
    });
    assert_eq!(did(dir.path()), taken_and_given_back());
}

#[tokio::test]
async fn adapter_is_left_to_the_helper_when_a_stop_signal_ends_the_run() {
    let dir = scratch();
    let mut taking = keeper(dir.path(), gone).take(Purpose::Capture);
    let adapter = taking.ready().await.expect("ready");
    let borrowed = Some(Borrowed::Adapter(Box::new(adapter)));

    let began = Instant::now();
    assert_eq!(capture::let_go(None, borrowed, true).await, None);
    assert!(began.elapsed() < Duration::from_secs(1), "it waits for no helper");

    until("the give-back", || did(dir.path()).len() == TAKEN.len() + GIVEN_BACK.len());
    assert_eq!(did(dir.path()), taken_and_given_back());
}

#[tokio::test]
async fn adapter_is_held_until_its_helper_is_done_when_a_stop_signal_ended_the_run() {
    let dir = scratch();
    let ended = keeper(dir.path(), gone);
    assert!(!ended.held(), "nothing was ever taken");
    let adapter = ended.take(Purpose::Capture).ready().await.expect("ready");
    assert!(ended.held());
    fs::write(dir.path().join("slow"), "").expect("a file");
    let borrowed = Some(Borrowed::Adapter(Box::new(adapter)));
    assert_eq!(capture::let_go(None, borrowed, true).await, None);

    // As the app launched next sees it.
    let next = keeper(dir.path(), gone);
    assert!(next.held() && !next.abandoned(), "its helper still gives back");
    fs::remove_file(dir.path().join("slow")).expect("removed");
    until("the give-back", || !next.held());
    assert_eq!(did(dir.path()), taken_and_given_back(), "pineapd is back by then");
}

#[tokio::test]
async fn adapter_is_tried_again_and_reported_when_it_does_not_go_back() {
    let dir = scratch();
    let keeper = keeper(dir.path(), gone);
    let mut taking = keeper.take(Purpose::Capture);
    let adapter = taking.ready().await.expect("ready");
    fs::write(dir.path().join("stuck"), "").expect("a file");
    let left = adapter.give_back().await;
    assert_eq!(left, Err(wording::ADAPTER_LEFT.to_owned()));
    assert!(keeper.abandoned(), "the record stays for the next run");
    let switched_off = did(dir.path()).iter().filter(|line| *line == GIVEN_BACK[0]).count();
    assert_eq!(switched_off, 2, "a second helper tried");

    // At the next launch, with what was in the way gone.
    fs::remove_file(dir.path().join("stuck")).expect("removed");
    assert_eq!(keeper.recover().await, Ok(()));
    assert!(!keeper.abandoned());
    assert!(dir.path().join("bound").exists());
}

#[tokio::test]
async fn adapter_leaves_pineapd_alone_when_taken_for_a_pairing() {
    let dir = scratch();
    let mut taking = keeper(dir.path(), gone).take(Purpose::Pairing);
    let adapter = taking.ready().await.expect("ready");
    assert_eq!(adapter.give_back().await, Ok(()));
    let mut want = taken_and_given_back();
    want.retain(|line| !line.contains("pineapd"));
    assert_eq!(did(dir.path()), want);
}

#[tokio::test]
async fn adapter_reports_pineapd_when_only_its_gps_does_not_go_back() {
    let dir = scratch();
    let keeper = keeper(dir.path(), gone);
    let adapter = keeper.take(Purpose::Capture).ready().await.expect("ready");
    fs::write(dir.path().join("gps-stuck"), "").expect("a file");
    assert_eq!(adapter.give_back().await, Err(wording::PINEAPD_LEFT.to_owned()));
    assert!(keeper.abandoned(), "the record stays for the next run");
    assert!(dir.path().join("bound").exists(), "the adapter is back");

    // At the next launch, with what was in the way gone.
    fs::remove_file(dir.path().join("gps-stuck")).expect("removed");
    assert_eq!(keeper.recover().await, Ok(()));
    assert!(!keeper.abandoned());
    assert_eq!(fs::read_to_string(dir.path().join("gps")).expect("its setting"), "1");
}

#[tokio::test]
async fn adapter_names_the_failure_when_no_helper_starts() {
    let dir = scratch();
    let missing = || Ok(Command::new("/nonexistent/wartui-pager"));
    let keeper = Keeper::with(missing, dir.path().join("journal"), gone);
    let mut taking = keeper.take(Purpose::Capture);
    assert_eq!(taking.ready().await.err().as_deref(), Some(wording::ADAPTER_NOT_TAKEN));
    assert_eq!(taking.cancel().await, Ok(()));
    assert!(did(dir.path()).is_empty());
}
