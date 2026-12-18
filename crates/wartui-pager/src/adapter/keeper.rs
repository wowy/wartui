//! The app's side of what a capture or a pairing borrows: it starts the helper, opens the adapter
//! the helper freed, if one was asked for, and gives everything back.
//!
//! **A capture with no adapter is lent `pineapd` alone** ([`Lent`]). A signal stop leaves its
//! give-back to the helper, and keeps the helper's input open until the process exits, so the
//! kernel closes it with the device's port: `pineapd` with its GPS on again opens that port.

use std::any::Any;
use std::fmt;
use std::future::Future;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::{Instant, timeout, timeout_at};
use wartui_central::{BondStore, CentralRadio, STOP_WITHIN, Transport};

use super::{
    GIVE_BACK_LONGEST, JOURNAL, LOCK_WITHIN, Purpose, SHELL, SLACK, TAKE_LONGEST, Waits, abandoned,
};
use crate::wording;

/// The longest a helper takes to say `free`: the lock's wait, and giving back what a dead owner
/// left.
const FREE_WITHIN: Duration = LOCK_WITHIN.saturating_add(GIVE_BACK_LONGEST).saturating_add(SLACK);

/// The longest a helper takes to answer `take`.
const TAKEN_WITHIN: Duration = TAKE_LONGEST.saturating_add(SLACK);

/// The longest a helper that has the adapter takes to give it back and exit.
const GIVE_BACK_WITHIN: Duration = GIVE_BACK_LONGEST.saturating_add(SLACK);

/// The longest the radio takes to close its link and let go of the adapter, past its own limit:
/// given up on sooner, it would still hold the adapter the helper has to open.
const RADIO_WITHIN: Duration = STOP_WITHIN.saturating_add(Duration::from_secs(2));

/// The longest a signal stop waits for the radio, once the link has had its own time
/// (`crate::capture`). The helper switches the controller off all the same.
const SIGNAL_RADIO_WITHIN: Duration = Duration::from_millis(200);

/// The helper's command line.
type Helper = dyn Fn() -> io::Result<Command> + Send + Sync;

/// The adapter freed under this name, opened.
pub type Opening = Pin<Box<dyn Future<Output = Result<Opened, String>> + Send>>;

/// `why`, as a take that asks for an `adapter` says it: one with none names no Bluetooth for the
/// helper's own failures.
fn worded(why: &str, adapter: bool) -> String {
    let said = match why {
        _ if adapter => why,
        wording::ADAPTER_BUSY => wording::SETTINGS_BUSY,
        wording::ADAPTER_NOT_TAKEN => wording::SETTINGS_NOT_READY,
        wording::ADAPTER_SLOW => wording::SETTINGS_SLOW,
        _ => why,
    };
    said.to_owned()
}

/// Starts helpers for this process, and opens what they free. Cheap to clone.
#[derive(Clone)]
pub struct Keeper {
    helper: Arc<Helper>,
    journal: PathBuf,
    open: Arc<dyn Fn(String) -> Opening + Send + Sync>,
    /// What this process is still giving back, past the time that takes. The next take waits for
    /// it, so wartui is never told that another wartui has the adapter when it is this one.
    unfinished: Arc<Mutex<Option<Returning<Opened>>>>,
}

impl fmt::Debug for Keeper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keeper").field("journal", &self.journal).finish_non_exhaustive()
    }
}

impl Keeper {
    /// The Pager's: this program again with `--hold-adapter`, logging to `log` with `.adapter`
    /// appended, and the Pager's adapter with the pairings in the host's state directory.
    #[must_use]
    pub fn new(log: Option<&Path>) -> Self {
        let log = log.map(|log| {
            let mut log = log.as_os_str().to_owned();
            log.push(".adapter");
            log
        });
        let helper = move || {
            let mut command = Command::new(std::env::current_exe()?);
            command.arg("--hold-adapter");
            if let Some(log) = &log {
                command.arg("--log-file").arg(log);
            }
            Ok(command)
        };
        Self::with(helper, JOURNAL.into(), |device| Box::pin(open(device)))
    }

    /// Helpers started by `helper`, which keep their journal at `journal`, and adapters opened by
    /// `open`.
    pub fn with(
        helper: impl Fn() -> io::Result<Command> + Send + Sync + 'static,
        journal: PathBuf,
        open: impl Fn(String) -> Opening + Send + Sync + 'static,
    ) -> Self {
        let (helper, open) = (Arc::new(helper), Arc::new(open));
        Self { helper, journal, open, unfinished: Arc::default() }
    }

    /// Start taking what `purpose` borrows, once what this process still gives back is back.
    #[must_use]
    pub fn take(&self, purpose: Purpose) -> Taking {
        Taking {
            keeper: self.clone(),
            purpose,
            earlier: self.unfinished().take(),
            held: None,
            opening: None,
        }
    }

    /// Whether a helper that died left the adapter taken.
    #[must_use]
    pub fn abandoned(&self) -> bool {
        abandoned(&self.journal)
    }

    /// Give back what a dead helper left, by a helper of its own, so it is finished whatever
    /// becomes of this process. Where none can be started, this process does it.
    ///
    /// # Errors
    /// What the operator should know: it may not all be back.
    pub async fn recover(&self) -> Result<(), String> {
        match Held::spawn(self, false) {
            Ok(held) => self.ended(Returning::new(None, held)).await?,
            Err(error) => {
                tracing::error!(%error, "starting the adapter's helper");
                let journal = self.journal.clone();
                let recover = move || super::recover(&mut { SHELL }, &journal, Waits::default());
                let recovered = tokio::task::spawn_blocking(recover).await.unwrap_or(false);
                if !recovered {
                    return Err(wording::ADAPTER_LEFT.to_owned());
                }
            }
        }
        if self.abandoned() { Err(wording::ADAPTER_LEFT.to_owned()) } else { Ok(()) }
    }

    /// See `returning` to its end, and give back what its helper left if that died.
    async fn give_back(&self, returning: Returning<Opened>) -> Result<(), String> {
        let ended = self.ended(returning).await;
        if self.abandoned() { self.recover().await } else { ended }
    }

    /// See `returning` to its end, or keep it for the next take when that takes too long.
    async fn ended(&self, mut returning: Returning<Opened>) -> Result<(), String> {
        if let Some(ended) = returning.finish().await {
            return ended;
        }
        let adapter = returning.held.adapter;
        *self.unfinished() = Some(returning);
        Err(worded(wording::ADAPTER_SLOW, adapter))
    }

    fn unfinished(&self) -> std::sync::MutexGuard<'_, Option<Returning<Opened>>> {
        self.unfinished.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How far a helper has come, which bounds how long its end takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Nothing is asked of it: it waits for the lock, gives back what a dead one left, or has said
    /// `free`.
    Free,
    /// `take` was sent.
    Taking,
    /// It has the adapter, or has refused.
    Answered,
}

/// A helper that runs, holding the adapter for as long as its input is open. Dropping it closes
/// that, so the helper gives everything back unwatched.
struct Held {
    child: Option<Child>,
    /// The write end of the helper's input. `Command`'s pipes close on exec, so no other child of
    /// this process holds it open.
    input: Option<Box<dyn io::Write + Send>>,
    /// Each line it says, until it exits.
    said: mpsc::UnboundedReceiver<String>,
    /// The last of them.
    last: Option<String>,
    /// Whether it was asked for the adapter, which its failures are worded by.
    adapter: bool,
    stage: Stage,
    /// When it is given up on at this stage.
    until: Instant,
}

impl Held {
    /// Start a helper, which takes nothing until it is asked to, and asks it for the adapter when
    /// `adapter`.
    fn spawn(keeper: &Keeper, adapter: bool) -> io::Result<Self> {
        let mut command = (keeper.helper)()?;
        // Its own process group, for the firmware's `SIGKILL` goes to this one. No standard error:
        // it outlives this process, and whoever reads the payload's output waits for its end.
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = command.process_group(0).spawn()?;
        let input = child.stdin.take().map(|input| Box::new(input) as Box<dyn io::Write + Send>);
        let (lines, said) = mpsc::unbounded_channel();
        if let Some(output) = child.stdout.take() {
            std::thread::Builder::new().name("adapter".to_owned()).spawn(move || {
                for line in BufReader::new(output).lines().map_while(Result::ok) {
                    if lines.send(line).is_err() {
                        break;
                    }
                }
            })?;
        }
        let (stage, until) = (Stage::Free, Instant::now() + FREE_WITHIN);
        Ok(Self { child: Some(child), input, said, last: None, adapter, stage, until })
    }

    /// Ask for what `purpose` borrows once it is free, and return the adapter's name, or `None`
    /// when none was asked for. Safe to drop mid-wait.
    async fn taken(&mut self, purpose: Purpose) -> Result<Option<String>, String> {
        if self.stage == Stage::Free {
            let free = self.answer().await?;
            if free != "free" {
                return Err(self.unexpected(&free));
            }
            let line = format!("{}\n", purpose.line());
            let asked = self.input.as_mut().map(|input| input.write_all(line.as_bytes()));
            if !matches!(asked, Some(Ok(()))) {
                return Err(self.unexpected("a closed pipe"));
            }
            (self.stage, self.until) = (Stage::Taking, Instant::now() + TAKEN_WITHIN);
        }
        let answer = self.answer().await?;
        let device = match (answer.as_str(), answer.strip_prefix("taken ")) {
            ("taken", None) if !purpose.adapter => None,
            (_, Some(device)) if purpose.adapter => Some(device.to_owned()),
            _ => return Err(self.unexpected(&answer)),
        };
        self.stage = Stage::Answered;
        Ok(device)
    }

    /// Its next line by [`Self::until`], or why there is no adapter to have.
    async fn answer(&mut self) -> Result<String, String> {
        let said = timeout_at(self.until, self.said.recv()).await;
        let Ok(Some(line)) = said else {
            return Err(self.unexpected(if said.is_ok() { "its end" } else { "nothing in time" }));
        };
        self.last = Some(line.clone());
        match line.split_once(' ') {
            Some(("refused" | "left", why)) => Err(worded(why, self.adapter)),
            _ => Ok(line),
        }
    }

    fn unexpected(&self, said: &str) -> String {
        tracing::error!(said, stage = ?self.stage, "the adapter's helper did not take what it was asked");
        worded(wording::ADAPTER_NOT_TAKEN, self.adapter)
    }

    /// The longest it takes to end once its input is closed.
    const fn ends_within(&self) -> Duration {
        match self.stage {
            Stage::Free => FREE_WITHIN,
            Stage::Taking => TAKEN_WITHIN.saturating_add(GIVE_BACK_WITHIN),
            Stage::Answered => GIVE_BACK_WITHIN,
        }
    }

    /// Wait for it to exit, its input closed, and return what may not be back by its last line.
    /// Safe to drop mid-wait.
    async fn exited(&mut self) -> Result<(), String> {
        while let Some(line) = self.said.recv().await {
            self.last = Some(line);
        }
        if let Some(mut child) = self.child.take() {
            let _ = tokio::task::spawn_blocking(move || child.wait()).await;
        }
        match self.last.as_deref().and_then(|line| line.strip_prefix("left ")) {
            Some(why) => Err(why.to_owned()),
            None => Ok(()),
        }
    }
}

/// This process's claim on the adapter, with the radio that runs on it.
trait Claim {
    /// Stop the radio, and wait until it has let go of the adapter.
    fn stop(&self) -> impl Future<Output = ()> + Send;
}

impl Claim for Opened {
    fn stop(&self) -> impl Future<Output = ()> + Send {
        self.radio.stop()
    }
}

/// An adapter on its way back: the radio stops, this process's claim drops, and then the helper's
/// input closes, since the helper cannot open an adapter this process still has.
struct Returning<C> {
    claim: Option<C>,
    held: Held,
    /// When the step it is at is given up on.
    until: Option<Instant>,
}

impl<C: Claim> Returning<C> {
    const fn new(claim: Option<C>, held: Held) -> Self {
        Self { claim, held, until: None }
    }

    /// See it to its end: what may not be back, or `None` when a step takes longer than it may. It
    /// can then be waited for again. Safe to drop mid-wait.
    async fn finish(&mut self) -> Option<Result<(), String>> {
        if let Some(claim) = &self.claim {
            let until = *self.until.get_or_insert_with(|| Instant::now() + RADIO_WITHIN);
            let stopped = timeout_at(until, claim.stop()).await;
            self.until = None;
            if stopped.is_err() {
                // The helper's input stays open until this process has let go or exited.
                tracing::error!("the Bluetooth radio did not stop: the adapter stays taken");
                return None;
            }
            self.claim = None;
        }
        self.held.input = None;
        let within = self.held.ends_within();
        let until = *self.until.get_or_insert_with(|| Instant::now() + within);
        let ended = timeout_at(until, self.held.exited()).await;
        self.until = None;
        if ended.is_err() {
            // It keeps the journal's lock, and gives back in its own time.
            tracing::error!("the adapter's helper did not finish in time");
        }
        ended.ok()
    }
}

/// The adapter opened, with the radio that runs on it.
pub struct Opened {
    radio: Arc<CentralRadio>,
    /// The claim on the adapter, dropped only once the radio has let go of its own share.
    _claim: Arc<dyn Any + Send + Sync>,
}

impl Opened {
    /// Start the radio over `adapter`, switched on already, with the pairings in `bonds`.
    ///
    /// # Errors
    /// The radio's thread could not be started.
    pub fn start<T: Transport>(adapter: Arc<T>, bonds: BondStore) -> io::Result<Self> {
        let radio = Arc::new(CentralRadio::start(Arc::clone(&adapter), bonds)?);
        Ok(Self { radio, _claim: adapter })
    }
}

/// Open the Pager's adapter `device`, with the pairings in the host's state directory.
async fn open(device: String) -> Result<Opened, String> {
    let dir = wartui_desktop::config::state_dir()
        .ok_or_else(|| "nowhere to keep the pairings: HOME is not set".to_owned())?;
    open_with(&device, BondStore::open(dir.join(BONDS))).await
}

/// The pairings' file, in the host's state directory.
const BONDS: &str = "bluetooth-bonds.json";

#[cfg(target_os = "linux")]
async fn open_with(device: &str, bonds: BondStore) -> Result<Opened, String> {
    super::usb::radio(device, bonds).await
}

#[cfg(not(target_os = "linux"))]
async fn open_with(_device: &str, _bonds: BondStore) -> Result<Opened, String> {
    Err("this host is no Pager".to_owned())
}

/// The adapter being taken.
pub struct Taking {
    keeper: Keeper,
    purpose: Purpose,
    /// What this process was still giving back when the take began.
    earlier: Option<Returning<Opened>>,
    /// Opening what the helper freed. Its claim drops ahead of the helper's input.
    opening: Option<Opening>,
    /// The helper, once what was still given back is back.
    held: Option<Held>,
}

impl Taking {
    /// Wait until what was asked for is taken, and the adapter opened if it was one, and give it.
    /// Safe to drop mid-wait and call again, until it has given it.
    ///
    /// # Errors
    /// Why it is not, as the operator reads it. [`Self::cancel`] gives back what was taken.
    pub async fn ready(&mut self) -> Result<Ready, String> {
        let adapter = self.purpose.adapter;
        if let Some(earlier) = &mut self.earlier {
            if earlier.finish().await.is_none() {
                return Err(worded(wording::ADAPTER_SLOW, adapter));
            }
            // What it left, if anything, is in the journal, for the helper that comes now.
            self.earlier = None;
        }
        let held = match &mut self.held {
            Some(held) => held,
            None => {
                let held = Held::spawn(&self.keeper, adapter).map_err(|error| {
                    tracing::error!(%error, "starting the adapter's helper");
                    worded(wording::ADAPTER_NOT_TAKEN, adapter)
                })?;
                self.held.insert(held)
            }
        };
        let opening = match &mut self.opening {
            Some(opening) => opening,
            None => match held.taken(self.purpose).await? {
                Some(device) => self.opening.insert((self.keeper.open)(device)),
                None => {
                    let held = self
                        .held
                        .take()
                        .ok_or_else(|| worded(wording::ADAPTER_NOT_TAKEN, adapter))?;
                    return Ok(Ready::Lent(Lent { held, keeper: self.keeper.clone() }));
                }
            },
        };
        let opened = opening.await;
        self.opening = None;
        match (opened, self.held.take()) {
            (Ok(opened), Some(held)) => {
                Ok(Ready::Adapter(Adapter { opened, held, keeper: self.keeper.clone() }))
            }
            (opened, held) => {
                self.held = held;
                tracing::error!(error = ?opened.err(), "opening the Bluetooth adapter");
                Err(wording::ADAPTER_NOT_TAKEN.to_owned())
            }
        }
    }

    /// Give up, and give back what was taken. A helper not yet asked for the adapter has taken
    /// nothing, and is left to end by itself.
    ///
    /// # Errors
    /// What the operator should know: it may not all be back.
    pub async fn cancel(self) -> Result<(), String> {
        let Self { keeper, purpose, earlier, held, opening } = self;
        if let Some(earlier) = earlier {
            *keeper.unfinished() = Some(earlier);
            return Err(worded(wording::ADAPTER_SLOW, purpose.adapter));
        }
        // Its claim on the adapter goes first.
        drop(opening);
        match held {
            Some(held) if held.stage != Stage::Free => {
                keeper.give_back(Returning::new(None, held)).await
            }
            _ => Ok(()),
        }
    }
}

/// What a take gave.
#[derive(Debug)]
pub enum Ready {
    /// The Bluetooth adapter, with the rest of what was asked for.
    Adapter(Adapter),
    /// What was asked for, with no adapter.
    Lent(Lent),
}

/// What a capture with no adapter borrows, `pineapd`'s settings, held by the helper.
pub struct Lent {
    held: Held,
    keeper: Keeper,
}

impl fmt::Debug for Lent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lent").field("stage", &self.held.stage).finish_non_exhaustive()
    }
}

impl Lent {
    /// Wait for the helper to give it back.
    ///
    /// # Errors
    /// What the operator should know: it may not all be back.
    pub async fn give_back(self) -> Result<(), String> {
        let Self { held, keeper } = self;
        keeper.give_back(Returning::new(None, held)).await
    }

    /// Leave the give-back to the helper, for once this process has exited: the kernel closes its
    /// input then, with every port this process has open (the module's `//!`).
    pub fn abandon(self) {
        tracing::info!("pineapd left to the helper, for the exit");
        // Its input's descriptor stays open until the process exits.
        std::mem::forget(self);
    }
}

/// The Pager's Bluetooth adapter, borrowed, with wartui's own radio on it.
pub struct Adapter {
    // The claim goes ahead of the helper's input.
    opened: Opened,
    held: Held,
    keeper: Keeper,
}

impl fmt::Debug for Adapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Adapter").field("radio", &self.opened.radio).finish_non_exhaustive()
    }
}

impl Adapter {
    /// The radio on it.
    #[must_use]
    pub fn radio(&self) -> Arc<CentralRadio> {
        Arc::clone(&self.opened.radio)
    }

    /// Stop the radio, let go of the adapter and wait for the helper to give it back. The link has
    /// been closed, or is waited for here.
    ///
    /// # Errors
    /// What the operator should know: it may not all be back.
    pub async fn give_back(self) -> Result<(), String> {
        wartui_bridge::close_all(wartui_bridge::CLOSE_WITHIN).await;
        let Self { opened, held, keeper } = self;
        keeper.give_back(Returning::new(Some(opened), held)).await
    }

    /// Stop the radio as far as a stop signal's second allows. The helper gives the adapter back
    /// once this process has exited.
    pub async fn abandon(self) {
        let stopped = timeout(SIGNAL_RADIO_WITHIN, self.opened.radio.stop()).await;
        tracing::info!(stopped = stopped.is_ok(), "Bluetooth radio");
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::oneshot;
    use tokio::time::sleep_until;

    use super::*;

    /// What went, in order.
    type Went = Arc<Mutex<Vec<&'static str>>>;

    fn went(went: &Went) -> Vec<&'static str> {
        went.lock().expect("no test panicked holding it").clone()
    }

    /// A radio that stops at `at`.
    struct Radio {
        at: Instant,
        went: Went,
    }

    impl Claim for Radio {
        fn stop(&self) -> impl Future<Output = ()> + Send {
            sleep_until(self.at)
        }
    }

    impl Drop for Radio {
        fn drop(&mut self) {
            self.went.lock().expect("no test panicked holding it").push("claim");
        }
    }

    /// The helper's input, which tells the helper when it closes.
    struct Input {
        closed: Option<oneshot::Sender<()>>,
        went: Went,
    }

    impl io::Write for Input {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Drop for Input {
        fn drop(&mut self) {
            self.went.lock().expect("no test panicked holding it").push("input");
            let _ = self.closed.take().map(|closed| closed.send(()));
        }
    }

    /// An adapter on its way back, whose radio stops `radio` from now, and whose helper says `back`
    /// `helper` after its input closes.
    fn returning(radio: Duration, helper: Duration, went: &Went) -> Returning<Radio> {
        let (closed, closes) = oneshot::channel();
        let (says, said) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let _ = closes.await;
            tokio::time::sleep(helper).await;
            let _ = says.send("back".to_owned());
        });
        let input = Input { closed: Some(closed), went: Arc::clone(went) };
        let held = Held {
            child: None,
            input: Some(Box::new(input)),
            said,
            last: None,
            adapter: true,
            stage: Stage::Answered,
            until: Instant::now(),
        };
        let at = Instant::now() + radio;
        Returning::new(Some(Radio { at, went: Arc::clone(went) }), held)
    }

    #[tokio::test(start_paused = true)]
    async fn adapter_goes_back_when_the_radio_and_the_helper_take_their_whole_time() {
        let order = Went::default();
        let mut returning = returning(STOP_WITHIN, GIVE_BACK_LONGEST, &order);
        assert_eq!(returning.finish().await, Some(Ok(())));
        assert_eq!(went(&order), ["claim", "input"], "the helper opens what this process let go");
    }

    #[tokio::test(start_paused = true)]
    async fn adapter_is_waited_for_again_when_a_step_took_longer_than_it_may() {
        let order = Went::default();
        let mut returning = returning(RADIO_WITHIN * 3 / 2, GIVE_BACK_WITHIN * 3 / 2, &order);
        assert_eq!(returning.finish().await, None, "the radio");
        assert!(went(&order).is_empty(), "the helper keeps the adapter as long as the radio");
        assert_eq!(returning.finish().await, None, "the helper");
        assert_eq!(went(&order), ["claim", "input"]);
        assert_eq!(returning.finish().await, Some(Ok(())));
    }

    #[test]
    fn adapter_is_waited_for_longer_than_its_helper_takes_at_every_stage() {
        // An earlier helper's whole give-back, then a dead owner's, as a helper runs them.
        assert!(Waits::default().lock > GIVE_BACK_LONGEST);
        assert!(FREE_WITHIN > Waits::default().lock + GIVE_BACK_LONGEST);
        assert!(TAKEN_WITHIN > TAKE_LONGEST);
        assert!(GIVE_BACK_WITHIN > GIVE_BACK_LONGEST);
        assert!(RADIO_WITHIN > STOP_WITHIN);
    }
}
