//! The Pager's screen kept on: the rules against a fake of Hak5's daemon, with its real timers on a
//! clock the test invents, the request against a local socket, and the thread's ways out.

use std::cell::RefCell;
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixListener;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use wartui_app::settings::PagerScreen;
use wartui_pager::awake::{
    Awake, Backlight, DARK, DIM_KEY, Keeper, LOOK_WHILE_DARK, Panel, WAKE_EVERY, WAKE_REQUEST,
    dim_level,
};
use wartui_pager::shell::Shell;

use crate::common::anchor_log;

/// The Pager's own brightness, dim level and timers, at their factory values.
const FULL: u32 = 16;
const DIM: u32 = 5;
const DIM_AFTER: Duration = Duration::from_secs(15);
const OFF_AFTER: Duration = Duration::from_secs(60);

/// How the daemon takes its screen to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lit {
    On,
    Dimmed,
    Off,
}

/// Hak5's daemon and its backlight. It writes the level only as the screen changes between on,
/// dimmed and off, and reads nothing back, so it does not know what wartui wrote.
#[derive(Debug)]
struct Daemon {
    now: Duration,
    /// When a button or a wake last restarted the timers.
    touched: Duration,
    lit: Lit,
    /// The brightness it lights the screen to, which heat lowers.
    brightness: u32,
    level: u32,
    /// The level at each change, from the start.
    levels: Vec<u32>,
    reads: usize,
    /// What wartui wrote.
    written: Vec<u32>,
    wakes: usize,
    /// The level cannot be read, for this reason.
    unreadable: Option<io::ErrorKind>,
    /// The wake is not answered.
    deaf: bool,
}

impl Daemon {
    fn new() -> Self {
        Self {
            now: Duration::ZERO,
            touched: Duration::ZERO,
            lit: Lit::On,
            brightness: FULL,
            level: FULL,
            levels: vec![FULL],
            reads: 0,
            written: Vec::new(),
            wakes: 0,
            unreadable: None,
            deaf: false,
        }
    }

    fn show(&mut self, level: u32) {
        if level != self.level {
            self.level = level;
            self.levels.push(level);
        }
    }

    /// Run its timers up to `now`.
    fn run_to(&mut self, now: Duration) {
        if self.lit == Lit::On && now >= self.touched + DIM_AFTER {
            self.lit = Lit::Dimmed;
            self.show(DIM);
        }
        if self.lit == Lit::Dimmed && now >= self.touched + OFF_AFTER {
            self.lit = Lit::Off;
            self.show(DARK);
        }
        self.now = now;
    }

    /// An ordinary button, or a wake.
    fn touch(&mut self) {
        self.touched = self.now;
        if self.lit != Lit::On {
            self.lit = Lit::On;
            self.show(self.brightness);
        }
    }

    /// POWER, on a lit screen.
    fn power(&mut self) {
        self.lit = Lit::Off;
        self.show(DARK);
    }

    /// The daemon lowers its brightness to `level` against the heat.
    fn heat(&mut self, level: u32) {
        self.brightness = level;
        if self.lit == Lit::On {
            self.show(level);
        }
    }
}

/// The daemon as the keeper reaches it.
#[derive(Debug, Clone)]
struct Fake(Rc<RefCell<Daemon>>);

impl Panel for Fake {
    fn level(&mut self) -> io::Result<u32> {
        let mut daemon = self.0.borrow_mut();
        daemon.reads += 1;
        match daemon.unreadable {
            Some(kind) => Err(kind.into()),
            None => Ok(daemon.level),
        }
    }

    fn set_level(&mut self, level: u32) -> io::Result<()> {
        let mut daemon = self.0.borrow_mut();
        daemon.written.push(level);
        daemon.show(level);
        Ok(())
    }

    fn wake(&mut self) -> io::Result<()> {
        let mut daemon = self.0.borrow_mut();
        daemon.wakes += 1;
        if daemon.deaf {
            return Err(io::ErrorKind::ConnectionRefused.into());
        }
        daemon.touch();
        Ok(())
    }
}

/// A shell that answers `uci get` once with `answer`, counting what it ran.
struct Uci {
    answer: Option<io::Result<Option<String>>>,
    ran: Vec<String>,
}

impl Uci {
    fn saying(answer: io::Result<Option<String>>) -> Self {
        Self { answer: Some(answer), ran: Vec::new() }
    }

    fn dim(level: u32) -> Self {
        Self::saying(Ok(Some(format!("{level}\n"))))
    }
}

impl Shell for Uci {
    fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>> {
        self.ran.push(argv.join(" "));
        self.answer.take().expect("uci is run once")
    }

    fn restart(&mut self, _: &[&str], _: bool) -> io::Result<()> {
        panic!("nothing is restarted");
    }

    fn exists(&mut self, _: &str) -> bool {
        panic!("no path is looked for");
    }

    fn write(&mut self, _: &str, _: &str) -> io::Result<()> {
        panic!("nothing is written through the shell");
    }
}

/// A keeper over a fake daemon, and when it looks next.
struct Bench {
    daemon: Rc<RefCell<Daemon>>,
    keeper: Keeper<Fake>,
    uci: Uci,
    next: Option<Duration>,
}

impl Bench {
    /// The app launched at `screen`, over a screen just touched.
    fn launched(screen: PagerScreen) -> Self {
        let daemon = Rc::new(RefCell::new(Daemon::new()));
        let keeper = Keeper::new(Fake(daemon.clone()));
        let mut bench = Self { daemon, keeper, uci: Uci::dim(DIM), next: None };
        bench.set(screen);
        bench
    }

    /// The operator applies `screen`.
    fn set(&mut self, screen: PagerScreen) {
        self.keeper.set(screen, &mut self.uci);
        self.look();
    }

    fn look(&mut self) {
        let now = self.daemon.borrow().now;
        self.next = self.keeper.look().map(|wait| now + wait);
    }

    /// Let `wait` pass, with each look when it is due.
    fn pass(&mut self, wait: Duration) {
        let until = self.daemon.borrow().now + wait;
        while let Some(at) = self.next.filter(|&at| at <= until) {
            self.daemon.borrow_mut().run_to(at);
            self.look();
        }
        self.daemon.borrow_mut().run_to(until);
    }

    fn secs(&mut self, secs: u64) {
        self.pass(Duration::from_secs(secs));
    }

    fn level(&self) -> u32 {
        self.daemon.borrow().level
    }

    /// Every level shown since the last call, the one now first.
    fn take_levels(&self) -> Vec<u32> {
        let mut daemon = self.daemon.borrow_mut();
        let now = daemon.level;
        std::mem::replace(&mut daemon.levels, vec![now])
    }
}

#[test]
fn keeper_holds_full_level_when_idle_for_five_minutes() {
    let mut bench = Bench::launched(PagerScreen::AwakeFull);
    bench.secs(300);
    assert_eq!(bench.take_levels(), [FULL], "never dimmed");
    assert!(bench.daemon.borrow().written.is_empty(), "the level is the daemon's");
    assert!(bench.uci.ran.is_empty(), "the dim level is not needed");
}

#[test]
fn keeper_holds_dim_level_when_idle_for_five_minutes() {
    let mut bench = Bench::launched(PagerScreen::AwakeDimmed);
    bench.secs(300);
    assert_eq!(bench.take_levels(), [FULL, DIM]);
    assert_eq!(bench.daemon.borrow().written, [DIM], "written once");
}

#[test]
fn keeper_holds_dim_level_when_ordinary_button_is_pressed() {
    let mut bench = Bench::launched(PagerScreen::AwakeDimmed);
    bench.secs(30);
    bench.take_levels();
    bench.daemon.borrow_mut().touch();
    bench.secs(30);
    assert_eq!(bench.take_levels(), [DIM]);
}

#[test]
fn keeper_lights_screen_when_set_after_daemon_has_dimmed_it() {
    for (screen, level) in [(PagerScreen::AwakeFull, FULL), (PagerScreen::AwakeDimmed, DIM)] {
        let mut bench = Bench::launched(PagerScreen::Normal);
        bench.secs(20);
        assert_eq!(bench.level(), DIM);
        bench.set(screen);
        bench.secs(120);
        assert_eq!(bench.level(), level, "{screen:?}");
    }
}

#[test]
fn keeper_touches_nothing_when_screen_is_normal() {
    let mut bench = Bench::launched(PagerScreen::Normal);
    assert_eq!(bench.next, None, "nothing to look for");
    bench.secs(300);
    bench.keeper.release();
    let daemon = bench.daemon.borrow();
    assert_eq!((daemon.reads, daemon.written.len(), daemon.wakes), (0, 0, 0));
    assert_eq!(daemon.levels, [FULL, DIM, DARK], "the Pager's own dim, then off");
    assert!(bench.uci.ran.is_empty());
}

#[test]
fn keeper_leaves_screen_dark_when_power_turns_it_off() {
    for (screen, level) in [(PagerScreen::AwakeFull, FULL), (PagerScreen::AwakeDimmed, DIM)] {
        let mut bench = Bench::launched(screen);
        bench.secs(30);
        bench.daemon.borrow_mut().power();
        // Past the look that was due.
        bench.pass(WAKE_EVERY);
        let wakes = bench.daemon.borrow().wakes;
        bench.take_levels();
        bench.secs(300);
        assert_eq!(bench.take_levels(), [DARK], "{screen:?}");
        assert_eq!(bench.daemon.borrow().wakes, wakes, "{screen:?}: not woken");

        bench.daemon.borrow_mut().touch();
        bench.pass(LOOK_WHILE_DARK);
        assert_eq!(bench.level(), level, "{screen:?}: back with the next button");
        bench.secs(300);
        assert_eq!(bench.level(), level, "{screen:?}: and kept");
    }
}

#[test]
fn keeper_never_raises_level_when_daemon_lowers_it_for_heat() {
    // Above the dim level, the dim level still holds; below it, the daemon's does.
    for (screen, hot, held) in [
        (PagerScreen::AwakeFull, 8, 8),
        (PagerScreen::AwakeFull, 3, 3),
        (PagerScreen::AwakeDimmed, 8, DIM),
        (PagerScreen::AwakeDimmed, 3, 3),
    ] {
        let mut bench = Bench::launched(screen);
        bench.secs(30);
        bench.daemon.borrow_mut().heat(hot);
        bench.secs(300);
        assert_eq!(bench.level(), held, "{screen:?} at {hot}");
        assert!(bench.daemon.borrow().written.iter().all(|&level| level == DIM));

        bench.keeper.release();
        assert_eq!(bench.level(), hot, "{screen:?}: the daemon's level as it was");
    }
}

#[test]
fn keeper_writes_level_back_when_dimmed_ends() {
    for ended in [Some(PagerScreen::Normal), Some(PagerScreen::AwakeFull), None] {
        let mut bench = Bench::launched(PagerScreen::AwakeDimmed);
        bench.secs(30);
        assert_eq!(bench.level(), DIM);
        match ended {
            Some(screen) => bench.set(screen),
            None => bench.keeper.release(),
        }
        assert_eq!(bench.level(), FULL, "{ended:?}");
        assert_eq!(bench.daemon.borrow().written, [DIM, FULL], "{ended:?}");
        // Written back once, and forgotten.
        bench.keeper.release();
        assert_eq!(bench.daemon.borrow().written, [DIM, FULL], "{ended:?}");
    }
}

#[test]
fn keeper_writes_nothing_back_when_screen_is_not_at_its_dim_level() {
    let dark = |daemon: &mut Daemon| daemon.power();
    let changed = |daemon: &mut Daemon| daemon.heat(8);
    for (what, change, level) in
        [("dark", dark as fn(&mut Daemon), DARK), ("changed by the daemon", changed, 8)]
    {
        let mut bench = Bench::launched(PagerScreen::AwakeDimmed);
        bench.secs(1);
        change(&mut bench.daemon.borrow_mut());
        bench.keeper.release();
        assert_eq!(bench.level(), level, "{what}");
        assert_eq!(bench.daemon.borrow().written, [DIM], "{what}");
    }
}

#[test]
fn keeper_leaves_daemon_its_timers_when_the_wakes_just_stop() {
    // As after a `kill -9`: nothing is written back, and no more looks come.
    for (screen, levels) in [
        (PagerScreen::AwakeFull, vec![FULL, DIM, DARK]),
        // Already at the dim level, so the daemon's dim shows nothing.
        (PagerScreen::AwakeDimmed, vec![DIM, DARK]),
    ] {
        let mut bench = Bench::launched(screen);
        bench.secs(60);
        bench.take_levels();
        bench.next = None;
        bench.pass(OFF_AFTER);
        assert_eq!(bench.take_levels(), levels, "{screen:?}");
        bench.daemon.borrow_mut().touch();
        assert_eq!(bench.level(), FULL, "{screen:?}: and a button lights it as ever");
    }
}

#[test]
fn keeper_wakes_and_writes_nothing_when_level_cannot_be_read() {
    let mut bench = Bench::launched(PagerScreen::Normal);
    bench.daemon.borrow_mut().unreadable = Some(io::ErrorKind::InvalidData);
    bench.set(PagerScreen::AwakeDimmed);
    bench.secs(300);
    bench.keeper.release();
    let daemon = bench.daemon.borrow();
    assert_eq!(daemon.levels, [FULL], "kept on");
    assert!(daemon.written.is_empty());
}

#[test]
fn keeper_goes_idle_when_there_is_no_backlight() {
    let mut bench = Bench::launched(PagerScreen::Normal);
    bench.daemon.borrow_mut().unreadable = Some(io::ErrorKind::NotFound);
    anchor_log();
    let count = Count::default();
    tracing::subscriber::with_default(count.clone(), || {
        for screen in PagerScreen::ALL {
            bench.set(screen);
            assert_eq!(bench.next, None, "{screen:?}");
        }
    });
    assert_eq!(bench.daemon.borrow().wakes, 0);
    assert_eq!(bench.daemon.borrow().reads, 1, "asked once");
    assert_eq!(count.warnings(), 0, "a desktop has none, which is no fault");
}

/// Counts the warnings logged under it.
#[derive(Clone, Default)]
struct Count(Arc<AtomicUsize>);

impl Count {
    fn warnings(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

impl tracing::Subscriber for Count {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() == tracing::Level::WARN {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn keeper_keeps_trying_and_warns_once_when_wake_fails() {
    let mut bench = Bench::launched(PagerScreen::AwakeFull);
    anchor_log();
    let count = Count::default();
    tracing::subscriber::with_default(count.clone(), || {
        bench.daemon.borrow_mut().deaf = true;
        bench.secs(12);
        assert_eq!(bench.daemon.borrow().wakes, 4, "every 4 s all the same");
        assert_eq!(count.warnings(), 1);

        bench.daemon.borrow_mut().deaf = false;
        bench.secs(8);
        assert_eq!(count.warnings(), 1);
        bench.daemon.borrow_mut().deaf = true;
        bench.secs(8);
        assert_eq!(count.warnings(), 2, "again once it had recovered");
    });
}

#[test]
fn dim_level_is_the_pagers_own_when_uci_has_it() {
    let mut uci = Uci::dim(7);
    assert_eq!(dim_level(&mut uci), 7);
    assert_eq!(uci.ran, [format!("uci -q get {DIM_KEY}")]);
}

#[test]
fn dim_level_falls_back_when_uci_cannot_give_it() {
    for answer in [Err(io::ErrorKind::NotFound.into()), Ok(None), Ok(Some("bright\n".to_owned()))] {
        assert_eq!(dim_level(&mut Uci::saying(answer)), DIM);
    }
}

#[test]
fn dim_level_stays_above_dark_when_uci_gives_less() {
    for low in [0, DARK] {
        assert_eq!(dim_level(&mut Uci::dim(low)), DARK + 1);
    }
}

#[test]
fn keeper_reads_dim_level_once_when_dimmed_is_set_again() {
    let mut bench = Bench::launched(PagerScreen::AwakeDimmed);
    bench.set(PagerScreen::AwakeFull);
    bench.set(PagerScreen::AwakeDimmed);
    assert_eq!(bench.uci.ran.len(), 1);
    assert_eq!(bench.level(), DIM);
}

/// A panel another thread uses, at [`FULL`] until written, which reports each write.
#[derive(Debug, Clone)]
struct Shared {
    level: Arc<Mutex<u32>>,
    written: mpsc::Sender<u32>,
}

impl Panel for Shared {
    fn level(&mut self) -> io::Result<u32> {
        Ok(*self.level.lock().unwrap())
    }

    fn set_level(&mut self, level: u32) -> io::Result<()> {
        *self.level.lock().unwrap() = level;
        let _ = self.written.send(level);
        Ok(())
    }

    fn wake(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// [`Awake`] at dimmed with the dim level written, the level, and the writes after that one.
fn awake_dimmed() -> (Awake, Arc<Mutex<u32>>, mpsc::Receiver<u32>) {
    let level = Arc::new(Mutex::new(FULL));
    let (written, writes) = mpsc::channel();
    let panel = Shared { level: level.clone(), written };
    let awake = Awake::spawn(panel, Uci::dim(DIM), PagerScreen::AwakeDimmed);
    assert_eq!(writes.recv_timeout(Duration::from_secs(10)), Ok(DIM));
    (awake, level, writes)
}

#[test]
fn awake_writes_level_back_when_stopped() {
    let (awake, level, _writes) = awake_dimmed();
    awake.stop();
    // No wait: the stop joined the thread.
    assert_eq!(*level.lock().unwrap(), FULL);
}

#[test]
fn awake_writes_level_back_when_set_to_normal() {
    let (awake, _, writes) = awake_dimmed();
    awake.set(PagerScreen::Normal);
    assert_eq!(writes.recv_timeout(Duration::from_secs(10)), Ok(FULL), "with no stop");
    awake.stop();
    assert!(writes.try_recv().is_err(), "once");
}

#[test]
fn awake_writes_level_back_when_its_owner_panics() {
    let (awake, level, _writes) = awake_dimmed();
    let unwound = catch_unwind(AssertUnwindSafe(move || {
        let _awake = awake;
        // A panic, less the hook's message in the test's output.
        resume_unwind(Box::new(()));
    }));
    assert!(unwound.is_err());
    assert_eq!(*level.lock().unwrap(), FULL);
}

/// A daemon's socket in `dir`, and the backlight that calls it.
fn listening(dir: &tempfile::TempDir) -> (UnixListener, Backlight) {
    let socket = dir.path().join("api.sock");
    let listener = UnixListener::bind(&socket).expect("bound");
    (listener, Backlight::at(dir.path().join("brightness"), socket))
}

/// What a wake came to against a daemon that answers `answer`, and the request it was sent.
fn answered(answer: &str) -> (io::Result<()>, String) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (listener, mut backlight) = listening(&dir);
    let answer = answer.to_owned();
    let daemon = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a connection");
        let mut request = vec![0; WAKE_REQUEST.len()];
        stream.read_exact(&mut request).expect("a request");
        stream.write_all(answer.as_bytes()).expect("answered");
        String::from_utf8(request).expect("text")
    });
    let woken = backlight.wake();
    (woken, daemon.join().expect("the daemon"))
}

#[test]
fn backlight_posts_wake_when_daemon_takes_it() {
    let (woken, request) = answered("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
    woken.expect("woken");
    assert_eq!(
        request,
        "POST /api/pager/display/wake HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\
         Connection: close\r\n\r\n"
    );
    answered("HTTP/1.1 204 No Content\r\n\r\n").0.expect("any 2xx");
}

#[test]
fn backlight_wake_fails_when_daemon_refuses_it() {
    for answer in ["HTTP/1.1 404 Not Found\r\n\r\n", "HTTP/1.1 500 \r\n\r\n", "nonsense\r\n", ""] {
        let error = answered(answer).0.expect_err("refused");
        assert!(error.to_string().contains(answer.trim_end()), "{error}");
    }
}

#[test]
fn backlight_wake_fails_within_its_timeout_when_daemon_is_silent() {
    let dir = tempfile::tempdir().expect("a temp dir");
    // Bound and never accepted: the connection opens, and no answer comes.
    let (_listener, mut backlight) = listening(&dir);
    let began = Instant::now();
    assert!(backlight.wake().is_err());
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}

#[test]
fn backlight_wake_fails_when_no_daemon_listens() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let socket = dir.path().join("api.sock");
    assert!(Backlight::at(PathBuf::new(), socket).wake().is_err());
}

#[test]
fn backlight_reads_and_writes_level_when_file_is_there() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("brightness");
    std::fs::write(&path, "7\n").expect("a file");
    let mut backlight = Backlight::at(&path, dir.path().join("api.sock"));
    assert_eq!(backlight.level().expect("read"), 7);
    backlight.set_level(5).expect("written");
    // A sysfs attribute takes the write whole; a file keeps the bytes past it.
    assert!(std::fs::read_to_string(&path).expect("read").starts_with('5'));
}

#[test]
fn backlight_writes_no_file_when_there_is_none() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("brightness");
    let mut backlight = Backlight::at(&path, dir.path().join("api.sock"));
    let error = backlight.level().expect_err("absent");
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(backlight.set_level(5).is_err());
    assert!(!path.exists());
}
