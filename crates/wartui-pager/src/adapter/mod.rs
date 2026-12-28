//! What a capture, a pairing or Map on Home borrows of the Pager, always given back: its Bluetooth
//! adapter, for a pairing or a Bluetooth capture, for every capture and Map on Home the GPS of
//! Hak5's `pineapd`, and in prefer 6 GHz the bands of its 6 GHz radio.
//!
//! Hak5's `blue5` scans on the adapter, and the kernel's btusb holds it and carries no data to a
//! device (`docs/pager-findings.md` § "Bluetooth from the Pager"). So wartui moves `blue5` off it,
//! unbinds btusb and drives it over USB itself. Left that way, the Pager has no Bluetooth of its
//! own.
//!
//! **A process of its own takes them and gives them back.** The MIPS build aborts on a panic and
//! the firmware ends a payload with `SIGKILL`, so nothing inside the app can promise to run. The
//! app starts itself again with `--hold-adapter` ([`helper`]), in a process group of its own, which
//! the firmware's signals do not reach. That helper changes the system, then blocks reading its
//! standard input. The app holds the other end, and the kernel closes it however the app ends. End
//! of file gives everything back, so a finished capture and a killed app run the same code. Nothing
//! polls, and no pid is kept that could be reused.
//!
//! **Every capture but the simulator's goes through it, over USB too.** A capture turns `pineapd`'s
//! GPS off, and one that did so itself would leave it off after a `SIGKILL`, until a reboot. A USB
//! capture takes no adapter: it asks for `pineapd` alone. So does a capture with no device, whose
//! Bluetooth is what `blue5` hears on the adapter, and Map on Home, which reads a receiver on the
//! USB-A port with no capture.
//!
//! **A journal covers the helper's own death.** [`hold`] locks [`JOURNAL`] for as long as it
//! lives, and writes down what it is about to change before it changes it. The journal is emptied
//! only once btusb has the adapter and every setting is as it was. A record under no lock was left
//! by a helper that died: the app gives back by it at launch, and a new helper does before it
//! takes. `/tmp` is in RAM, so a reboot empties the journal too. It undoes the change as well,
//! unless someone else committed it (below).
//!
//! **A new helper waits for the journal's lock, and gives back what is left before it takes.** So a
//! capture never finds `pineapd`'s GPS off or its bands narrowed by another, takes nothing, and has
//! them given back over its own port later.
//!
//! # What is changed
//!
//! - **`blue5` is pointed at an adapter that is not there**, `uci set blue5.main.hci=1`, and
//!   restarted. Stopping it does not hold: Hak5's daemon starts it again within a second. The take
//!   never commits the change. It is undone with `uci revert`, since setting the old value back
//!   leaves a pending change, unless someone's own change was pending before: then the value read
//!   is set back.
//! - **btusb is unbound from interface 0 alone.** That releases interface 1 too. Unbinding
//!   interface 1 by itself hangs the kernel until the Pager reboots. [`Interface`] is the one
//!   type written to btusb, and it names interface 0 and no other.
//! - **For a capture or Map on Home, `pineapd`'s GPS is turned off** (`crate::pineapd`), so a GPS
//!   receiver on the USB-A port is the app's to read. A pairing reads no GPS and leaves `pineapd`
//!   alone.
//! - **In prefer 6 GHz, the bands of `pineapd`'s 6 GHz radio are narrowed to `6`**
//!   (`crate::pineapd`), so its 6 GHz channels come round in 12 s rather than 20. The interface on
//!   the 2.4 GHz radio keeps its bands, and every band of the 6 GHz radio comes back with the rest.
//!
//! The adapter goes first, and a failure there is undone and refuses the take. `pineapd` goes last:
//! the GPS and the bands are set, then `pineapd` restarts once for both. A failure there is logged
//! and refuses no capture, since the device may have a receiver of its own and the source still
//! hears 6 GHz. A failed adapter change leaves `pineapd` untouched.
//!
//! **The controller is switched off before btusb takes it back.** That step empties the answers
//! left queued, one of which makes btusb's own setup fail and leaves the adapter down. Every step
//! of the give-back runs, whatever an earlier one came to. `pineapd` is given back last, the GPS,
//! then the bands, then one restart: it opens the receiver's port once its GPS is on again, and by
//! then the app has let go of it.
//!
//! # Someone else's commit
//!
//! Hak5's web interface or an SSH session can run `uci commit` while the adapter is borrowed. That
//! writes wartui's `hci=1` to flash, where no revert and no reboot undoes it. So the give-back reads
//! the setting after undoing it ([`restore`]), and the journal is emptied only once it reads as it
//! should, or no later helper could do more. When it still reads `1`, the value that was there is set and committed, for `blue5`
//! alone: it corrects what was committed of wartui's own. With anything else pending in `blue5`,
//! which is not wartui's to commit, the value is set back but stays pending, for their commit to
//! save, and is reported as left. No later helper could commit it either, and every capture goes
//! through one, so it drops out of the journal and the next capture starts as usual. Any other
//! value is someone's choice, and stays. `pineapd`'s narrowed bands are read and corrected the same
//! way (`crate::pineapd::restore`), with `uci commit pineapd`. **Those are the two configs wartui
//! ever commits**, each only with nothing but its own keys pending, and bands blocked that way drop
//! out of the journal too.
//!
//! A commit followed by a reboot, before the helper gives back, cannot be told from the operator's
//! own setting: the journal is gone, and the manual has the fix by hand.
//!
//! # What the helper and the app say
//!
//! The helper says `free` once it holds the lock and nothing is left to give back. Only then does
//! the app write `take` and what it borrows ([`Purpose`]): `adapter` for the Bluetooth adapter,
//! `gps` for `pineapd`'s GPS, and `6ghz` for its bands. A pairing writes `take adapter`, a
//! Bluetooth capture `take adapter gps`, and a USB capture, one with no device and Map on Home
//! `take gps`, each capture with `6ghz` in prefer 6 GHz. So an app that gives up or dies before
//! that never has anything taken. Later it closes the pipe. The helper says one line for each step:
//!
//! | Line | Meaning |
//! |---|---|
//! | `free` | nothing is borrowed: say `take` and what to borrow |
//! | `taken 1-1.2` | the adapter is free to open, under this name, and the rest is taken |
//! | `taken` | what was asked is taken, with no adapter |
//! | `refused WHY` | it is not, and what had been changed is undone |
//! | `back` | everything is given back |
//! | `left WHY` | some of it may not be |
//!
//! A helper whose input ends before `take` only gives back what a dead one left, which is how the
//! app recovers ([`Keeper::recover`]).
//!
//! # How long each waits
//!
//! Every step of the helper's has a limit, `pineapd`'s included, and [`GIVE_BACK_LONGEST`] and
//! [`TAKE_LONGEST`] add them up. The lock and the app wait for the sums, so neither gives up on a
//! helper that is still at work. These are limits: the whole usually takes a few seconds.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, BufRead, Read as _, Seek as _, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use wartui_core::record::HostLink;

use crate::pineapd::{self, Bands, NotBack, Taken};
use crate::shell::{Limits, Shell, System};
use crate::wording;

mod keeper;
#[cfg(target_os = "linux")]
mod usb;

pub use keeper::{Adapter, Keeper, Lent, Opened, Opening, Ready, Taking};

/// Where the helper writes down what it changes.
pub const JOURNAL: &str = "/tmp/wartui-pager.adapter";

/// Which Bluetooth adapter `blue5` scans on.
pub const KEY: &str = "blue5.main.hci";

/// `blue5`'s init script.
pub const INIT: &str = "/etc/init.d/blue5";

/// An adapter number the Pager does not have.
const ABSENT: &str = "1";

/// The kernel's Bluetooth driver, in sysfs.
const DRIVER: &str = "/sys/bus/usb/drivers/btusb";

/// What the app says once the helper says `free`, followed by what it borrows ([`Purpose`]).
const TAKE: &str = "take";

/// The pause between two tries at the lock, at a bind or at opening the adapter.
const RETRY: Duration = Duration::from_millis(100);

/// The longest one `uci` command takes before it counts as failed.
const UCI_WITHIN: Duration = Duration::from_secs(3);

/// The longest `blue5`'s restart is waited for, and `pineapd`'s.
const RESTART_WITHIN: Duration = Duration::from_secs(10);

/// What one write to btusb's `bind` or `unbind` is allowed for. The kernel answers once the driver
/// has let go or looked at the adapter, and offers no limit of its own.
const BTUSB_WITHIN: Duration = Duration::from_secs(5);

/// How long btusb is asked to take the adapter, which the kernel refuses while a claim on it drops.
const BIND_WITHIN: Duration = Duration::from_secs(3);

/// How long the helper tries to open the adapter: the app's claim on it drops as the app exits,
/// which can be just after the helper reads the end of its input.
const OPEN_WITHIN: Duration = Duration::from_secs(3);

/// What switching the controller off is allowed. `usb.rs` holds it to `wartui-usb`'s own limit.
const POWER_OFF_WITHIN: Duration = Duration::from_secs(18);

/// The most `uci` commands one give-back runs, as when someone committed wartui's changes: 8 for
/// `blue5`, one for `pineapd`'s GPS and [`pineapd::RESTORE_UCI`] for its bands.
const GIVE_BACK_UCI: u32 = 9 + pineapd::RESTORE_UCI;

/// The most `uci` and `iw` commands one take runs, each held to the same limit: 3 for `blue5`, 2
/// for `pineapd`'s GPS, and for its bands `uci show` and `uci changes`, 2 `iw` commands for each of
/// [`pineapd::IW_LOOKS`] interfaces, and the set.
const TAKE_UCI: u32 = 3 + 2 + 3 + 2 * pineapd::IW_LOOKS;

/// The restarts one take runs, and one give-back: `blue5`'s and `pineapd`'s.
const RESTARTS: u32 = 2;

/// What starting a process, the journal and the log are allowed on top of a sum.
const SLACK: Duration = Duration::from_secs(3);

/// The longest [`give_back`] takes.
const GIVE_BACK_LONGEST: Duration = OPEN_WITHIN
    .saturating_add(POWER_OFF_WITHIN)
    .saturating_add(BIND_WITHIN)
    .saturating_add(BTUSB_WITHIN)
    .saturating_add(UCI_WITHIN.saturating_mul(GIVE_BACK_UCI))
    .saturating_add(RESTART_WITHIN.saturating_mul(RESTARTS));

/// The longest [`take`] takes up to the line that answers it, what it undoes included.
const TAKE_LONGEST: Duration = UCI_WITHIN
    .saturating_mul(TAKE_UCI)
    .saturating_add(RESTART_WITHIN.saturating_mul(RESTARTS))
    .saturating_add(BTUSB_WITHIN)
    .saturating_add(GIVE_BACK_LONGEST);

/// How long the journal's lock is waited for: an earlier helper keeps it until its whole give-back
/// is done.
const LOCK_WITHIN: Duration = GIVE_BACK_LONGEST.saturating_add(SLACK);

/// The Pager's shell as the helper runs it, so the sums above hold.
const SHELL: System = System::within(Limits { output: UCI_WITHIN, restart: RESTART_WITHIN });

/// How long the helper keeps trying.
#[derive(Debug, Clone, Copy)]
pub struct Waits {
    /// For the journal's lock.
    pub lock: Duration,
    /// For btusb to take the adapter.
    pub bind: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Self { lock: LOCK_WITHIN, bind: BIND_WITHIN }
    }
}

/// What the helper reaches: the Pager's commands and files, and its Bluetooth controller.
pub trait Host: Shell {
    /// The Pager's own Bluetooth adapter, by its name in sysfs, or `None` with none.
    ///
    /// # Errors
    /// When the USB devices cannot be listed.
    fn adapter(&mut self) -> Result<Option<String>, String>;

    /// Switch the controller of the adapter `device` off, with none of its answers left queued,
    /// and let go of it.
    ///
    /// # Errors
    /// When it cannot be opened or does not answer.
    fn power_off(&mut self, device: &str) -> Result<(), String>;
}

#[cfg(not(target_os = "linux"))]
impl Host for System {
    fn adapter(&mut self) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn power_off(&mut self, _device: &str) -> Result<(), String> {
        Err("this host is no Pager".to_owned())
    }
}

/// Interface 0 of a USB device, the only one ever named to btusb (the module's `//!`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    /// The device's name in sysfs, such as `1-1.2`.
    device: String,
}

impl Interface {
    /// Interface 0 of `device`, or `None` when `device` is not a USB device's name: a bus, then
    /// the ports down to it, `1-1.2`. An interface's own name is not one.
    #[must_use]
    pub fn of(device: &str) -> Option<Self> {
        let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        let (bus, ports) = device.split_once('-')?;
        (number(bus) && ports.split('.').all(number)).then(|| Self { device: device.to_owned() })
    }

    /// The device's name.
    #[must_use]
    pub fn device(&self) -> &str {
        &self.device
    }

    /// The interface's name, as sysfs spells it.
    #[must_use]
    pub fn name(&self) -> String {
        format!("{}:1.0", self.device)
    }

    /// Whether btusb has it.
    fn is_bound(&self, host: &mut dyn Host) -> bool {
        host.exists(&format!("{DRIVER}/{}", self.name()))
    }
}

/// What a take borrows, which the app says after `take`: a word each (the module's `//!`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Purpose {
    /// The Bluetooth adapter, `adapter`.
    pub adapter: bool,
    /// `pineapd`'s GPS, `gps`.
    pub gps: bool,
    /// The bands of `pineapd`'s 6 GHz radio, narrowed to 6 GHz, `6ghz`.
    pub six_ghz: bool,
}

impl Purpose {
    /// A pairing's: the adapter alone.
    pub const PAIRING: Self = Self { adapter: true, gps: false, six_ghz: false };

    /// Map on Home's: `pineapd`'s GPS alone, as a USB capture in all channels borrows.
    pub const HOME_MAP: Self = Self { adapter: false, gps: true, six_ghz: false };

    /// A capture's `over` a link, or with no device: the adapter over Bluetooth alone, `pineapd`'s
    /// GPS, and its bands when `six_ghz`.
    #[must_use]
    pub const fn capture(over: HostLink, six_ghz: bool) -> Self {
        Self { adapter: matches!(over, HostLink::Bluetooth), gps: true, six_ghz }
    }

    /// The line the app says.
    fn line(self) -> String {
        let mut line = TAKE.to_owned();
        for (asked, word) in [(self.adapter, "adapter"), (self.gps, "gps"), (self.six_ghz, "6ghz")]
        {
            if asked {
                line = format!("{line} {word}");
            }
        }
        line
    }

    /// What `line` asks for. A word it does not know borrows nothing.
    fn of(line: &str) -> Self {
        let mut asked = Self::default();
        for word in line.split_whitespace().skip(1) {
            match word {
                "adapter" => asked.adapter = true,
                "gps" => asked.gps = true,
                "6ghz" => asked.six_ghz = true,
                _ => tracing::warn!(word, "the app asked for something unknown"),
            }
        }
        asked
    }
}

/// What was there before the take, which the journal holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    /// The adapter btusb had, or `None` with no adapter taken.
    interface: Option<Interface>,
    /// `blue5`'s adapter, or `None` with no `blue5` to move.
    blue5: Option<Blue5>,
    /// `pineapd`'s GPS setting, with nothing in it when it is not turned off.
    pineapd: Taken,
    /// The bands of `pineapd`'s 6 GHz radio, or `None` when they are not narrowed.
    bands: Option<Bands>,
}

/// `blue5`'s [`KEY`] before the take.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Blue5 {
    /// Its value.
    hci: String,
    /// Whether the value was itself an uncommitted change.
    pending: bool,
}

impl Record {
    /// Whether it changes nothing, so no journal is written for it.
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The record as the journal holds it, a line for each setting it changes. `end` closes it, so
    /// one cut short is told from a whole one.
    fn text(&self) -> String {
        let mut text = String::new();
        if let Some(interface) = &self.interface {
            text += &format!("device {}\n", interface.device);
        }
        if let Some(Blue5 { hci, pending }) = &self.blue5 {
            text += &format!("hci {hci}\npending {pending}\n");
        }
        if let Some(value) = self.pineapd.original() {
            text += &format!("gps {value}\n");
        }
        if let Some(bands) = &self.bands {
            let (section, value, pending) = (bands.section(), bands.value(), bands.pending());
            text += &format!("bands {section} {value} {pending}\n");
        }
        text + "end\n"
    }

    /// The record `text` holds, or `None` when it holds no whole one. A record cut short was never
    /// followed by a change.
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.strip_suffix("end\n")?.lines().peekable();
        let interface = match lines.next_if(|line| line.starts_with("device ")) {
            None => None,
            Some(device) => Some(Interface::of(device.strip_prefix("device ")?)?),
        };
        let blue5 = match lines.next_if(|line| line.starts_with("hci ")) {
            None => None,
            Some(hci) => Some(Blue5 {
                hci: hci.strip_prefix("hci ")?.to_owned(),
                pending: lines.next()?.strip_prefix("pending ")?.parse().ok()?,
            }),
        };
        let pineapd = match lines.next_if(|line| line.starts_with("gps ")) {
            None => Taken::default(),
            Some(gps) => Taken::of(gps.strip_prefix("gps ")?.to_owned()),
        };
        let bands = match lines.next() {
            None => None,
            Some(line) => {
                let words: Vec<&str> = line.strip_prefix("bands ")?.split(' ').collect();
                let [section, value, pending] = words[..] else { return None };
                Some(Bands::of(section, value, pending.parse().ok()?)?)
            }
        };
        lines.next().is_none().then_some(Self { interface, blue5, pineapd, bands })
    }
}

/// The journal, locked.
#[derive(Debug)]
struct Journal(File);

impl Journal {
    /// The journal at `path`, locked within `within`, or `None` when its owner still holds it.
    fn lock(path: &Path, within: Duration) -> io::Result<Option<Self>> {
        // Left whole until it is read: it may hold a dead owner's record.
        let mut options = OpenOptions::new();
        let file = options.read(true).write(true).create(true).truncate(false).open(path)?;
        let until = Instant::now() + within;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Some(Self(file))),
                Err(TryLockError::WouldBlock) if Instant::now() < until => {
                    std::thread::sleep(RETRY);
                }
                Err(TryLockError::WouldBlock) => return Ok(None),
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
    }

    /// The record it holds.
    fn record(&mut self) -> Option<Record> {
        let mut text = String::new();
        let read = self.0.rewind().and_then(|()| self.0.read_to_string(&mut text));
        if let Err(error) = read {
            tracing::warn!(%error, "reading the adapter's journal");
        }
        Record::parse(&text)
    }

    fn write(&mut self, record: &Record) -> io::Result<()> {
        self.clear()?;
        self.0.write_all(record.text().as_bytes())?;
        self.0.sync_all()
    }

    fn clear(&mut self) -> io::Result<()> {
        self.0.set_len(0)?;
        self.0.rewind()
    }
}

/// The longest a journal nobody has reads as locked: a process this one starts holds a copy of every
/// open file until its `exec`.
const FORK_WITHIN: Duration = Duration::from_millis(200);

/// What became of the helper that wrote a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// It has the journal locked: it holds the adapter, or is giving it back.
    Lives,
    /// Nothing has the journal locked.
    Died,
}

/// The owner of the record in the journal at `path`, or `None` with no record there.
fn owner(path: &Path) -> Option<Owner> {
    // Looked at first, so a Pager that never borrowed its adapter gets no journal.
    if !std::fs::metadata(path).is_ok_and(|file| file.len() > 0) {
        return None;
    }
    match Journal::lock(path, FORK_WITHIN) {
        Ok(Some(mut journal)) => journal.record().map(|_| Owner::Died),
        Ok(None) => Some(Owner::Lives),
        Err(error) => {
            tracing::warn!(%error, "opening the adapter's journal");
            None
        }
    }
}

/// Whether the journal at `path` holds a record whose owner died: nothing has it locked.
#[must_use]
pub fn abandoned(path: &Path) -> bool {
    owner(path) == Some(Owner::Died)
}

/// Why the adapter was not taken, or is not back, as the operator reads it. The log has the rest.
type Refused = &'static str;

/// Take what `asked` borrows: write down what is there, then free the adapter, moving `blue5` off
/// it and unbinding btusb, a failure there undone first. Then turn `pineapd`'s GPS off and narrow
/// its bands, with one restart, which refuses nothing.
fn take(
    host: &mut dyn Host,
    journal: &mut Journal,
    waits: Waits,
    asked: Purpose,
) -> Result<Record, Refused> {
    let record = survey(host, asked)?;
    let written = if record.is_empty() { Ok(()) } else { journal.write(&record) };
    if let Err(error) = written {
        tracing::error!(%error, "writing the adapter's journal: nothing changed");
        let _ = journal.clear();
        return Err(wording::ADAPTER_NOT_TAKEN);
    }
    if let Some(interface) = &record.interface {
        if let Err(why) = change(host, interface, record.blue5.is_some()) {
            tracing::error!(why, "the Bluetooth adapter was not taken");
            // What may be left is in the journal, and the app has it given back again. `pineapd` is
            // untouched.
            let changed = Record { pineapd: Taken::default(), bands: None, ..record };
            let _ = give_back(host, journal, &changed, waits);
            return Err(wording::ADAPTER_NOT_TAKEN);
        }
        tracing::info!(device = interface.device, "Bluetooth adapter taken");
    }
    // A set that ran out of time may have been made, so the record keeps each value.
    let gps = record.pineapd.changed() && pineapd::gps_off(host);
    let narrowed = record.bands.as_ref().is_some_and(|bands| pineapd::narrow(host, bands));
    if (gps || narrowed)
        && let Err(error) = pineapd::restart(host)
    {
        tracing::warn!(error, "restarting pineapd");
    }
    Ok(record)
}

/// What is there now of what `asked` borrows. Changes nothing.
fn survey(host: &mut dyn Host, asked: Purpose) -> Result<Record, Refused> {
    let (interface, blue5) = if asked.adapter { survey_adapter(host)? } else { (None, None) };
    let pineapd = if asked.gps { pineapd::read(host) } else { Taken::default() };
    let bands = if asked.six_ghz { pineapd::survey(host) } else { None };
    Ok(Record { interface, blue5, pineapd, bands })
}

/// The adapter, and `blue5`'s setting. Changes nothing.
fn survey_adapter(host: &mut dyn Host) -> Result<(Option<Interface>, Option<Blue5>), Refused> {
    let found = host.adapter().map_err(|error| {
        tracing::error!(error, "looking for the Bluetooth adapter");
        wording::ADAPTER_NOT_TAKEN
    })?;
    let Some(interface) = found.as_deref().and_then(Interface::of) else {
        tracing::error!(?found, "no Bluetooth adapter to take");
        return Err(wording::ADAPTER_ABSENT);
    };
    let blue5 = match host.output(&["uci", "-q", "get", KEY]) {
        Ok(Some(hci)) => {
            let hci = hci.lines().next().unwrap_or_default().trim().to_owned();
            // A list that cannot be read is taken as holding a change: setting the value back
            // then leaves a pending change at worst, and a revert could drop someone's own.
            let pending =
                changes(host).map_or(true, |changes| changes.iter().any(|line| changes_key(line)));
            Some(Blue5 { hci, pending })
        }
        // No such option.
        Ok(None) => None,
        Err(error) => {
            tracing::error!(%error, "no uci: this host is no Pager");
            return Err(wording::ADAPTER_ABSENT);
        }
    };
    Ok((Some(interface), blue5))
}

/// Whether `line` of `uci changes` is a change to [`KEY`]: `blue5.main.hci='1'`, or with a `-` in
/// front when it is deleted.
fn changes_key(line: &str) -> bool {
    line.trim().trim_start_matches(['-', '+']).split('=').next() == Some(KEY)
}

/// The uncommitted changes to `blue5`, a line each.
fn changes(host: &mut dyn Host) -> Result<Vec<String>, String> {
    let listed = match host.output(&["uci", "changes", "blue5"]) {
        Ok(Some(listed)) => listed,
        Ok(None) => return Err("uci changes blue5 failed".to_owned()),
        Err(error) => return Err(format!("uci changes blue5: {error}")),
    };
    Ok(listed.lines().filter(|line| !line.trim().is_empty()).map(str::to_owned).collect())
}

/// [`KEY`]'s value now.
fn value(host: &mut dyn Host) -> Result<String, String> {
    match host.output(&["uci", "-q", "get", KEY]) {
        Ok(Some(hci)) => Ok(hci.trim().to_owned()),
        Ok(None) => Err(format!("{KEY} cannot be read")),
        Err(error) => Err(format!("reading {KEY}: {error}")),
    }
}

/// Free the adapter `interface`, moving `blue5` off it when `blue5`, up to the first step that
/// fails.
fn change(host: &mut dyn Host, interface: &Interface, blue5: bool) -> Result<(), String> {
    if blue5 {
        uci(host, &["uci", "set", &format!("{KEY}={ABSENT}")])?;
        host.restart(&[INIT, "restart"], true).map_err(|error| format!("{INIT}: {error}"))?;
    }
    if interface.is_bound(host) {
        host.write(&format!("{DRIVER}/unbind"), &interface.name())
            .map_err(|error| format!("unbinding btusb: {error}"))?;
    }
    Ok(())
}

/// Run a `uci` command that prints nothing.
fn uci(host: &mut dyn Host, argv: &[&str]) -> Result<(), String> {
    match host.output(argv) {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(format!("{} failed", argv.join(" "))),
        Err(error) => Err(format!("{}: {error}", argv.join(" "))),
    }
}

/// Put `blue5`'s setting back to what `was` there, and read that it is (the module's `//!`,
/// "Someone else's commit").
///
/// # Errors
/// Why it may not be back.
fn restore(host: &mut dyn Host, was: &Blue5) -> Result<(), NotBack> {
    let set = format!("{KEY}={}", was.hci);
    // A list that cannot be read is an error in the end, and the change is undone all the same.
    let listed = changes(host);
    let ours_pends =
        listed.as_ref().map_or(true, |changes| changes.iter().any(|line| changes_key(line)));
    if ours_pends {
        if was.pending {
            uci(host, &["uci", "set", &set])?;
        } else {
            uci(host, &["uci", "revert", KEY])?;
        }
    }
    let now = value(host)?;
    if now == ABSENT && was.hci != ABSENT {
        tracing::warn!("someone committed blue5 while its adapter was borrowed: correcting it");
        uci(host, &["uci", "set", &set])?;
        if !changes(host)?.iter().all(|line| changes_key(line)) {
            tracing::warn!("blue5 has changes that are not wartui's: its value left pending");
            return Err(NotBack::Blocked);
        }
        uci(host, &["uci", "commit", "blue5"])?;
        let (now, pending) = (value(host)?, changes(host)?);
        // Only whether this key pends, as for `pineapd`'s.
        let ours = pending.iter().any(|line| changes_key(line));
        if now != was.hci || ours {
            return Err(format!("{KEY} reads {now} after its commit, pending: {ours}").into());
        }
    } else if now != was.hci {
        tracing::info!(now, was = was.hci, "someone chose another adapter for blue5: left alone");
    }
    Ok(listed.map(drop)?)
}

/// Give back what `record` says was there, every step whatever an earlier one came to, and empty
/// the journal once btusb has the adapter and every setting is as it should be.
///
/// # Errors
/// What may not be back, as the operator reads it.
fn give_back(
    host: &mut dyn Host,
    journal: &mut Journal,
    record: &Record,
    waits: Waits,
) -> Result<(), Refused> {
    let mut back = Ok(());
    let mut check = |step: &str, done: Result<(), String>| {
        if let Err(error) = &done {
            tracing::error!(step, error, "giving the Bluetooth adapter back");
            back = Err(wording::ADAPTER_LEFT);
        }
        done.is_ok()
    };
    let mut bound = true;
    if let Some(interface) = &record.interface {
        bound = interface.is_bound(host);
        if !bound {
            check("switching the controller off", host.power_off(&interface.device));
            bound = check("binding btusb", bind(host, interface, waits.bind));
        }
    }
    let mut restored = Ok(());
    if let Some(blue5) = &record.blue5 {
        restored = restore(host, blue5);
        let restarted = host.restart(&[INIT, "restart"], true);
        check("restarting blue5", restarted.map_err(|error| error.to_string()));
    }
    // The GPS first, so a commit that corrects the bands saves its original too.
    let gps = pineapd::gps_back(host, &record.pineapd);
    let ours = match (record.pineapd.changed(), gps.is_ok()) {
        (false, _) => pineapd::Gps::Untouched,
        (true, true) => pineapd::Gps::Back,
        (true, false) => pineapd::Gps::NotBack,
    };
    let bands = record.bands.as_ref().map_or(Ok(()), |bands| pineapd::restore(host, bands, ours));
    let restarted = if record.pineapd.changed() || record.bands.is_some() {
        pineapd::restart(host)
    } else {
        Ok(())
    };
    for (step, done) in [("pineapd's gps", &gps), ("pineapd", &restarted)] {
        if let Err(error) = done {
            tracing::error!(step, error, "giving pineapd back");
        }
    }
    // A blocked setting is set back and waits on someone else's commit, which no later helper can
    // make for it: the record goes, so the next capture is not refused for it.
    let kept = |step: &str, done: &Result<(), NotBack>| match done {
        Err(NotBack::Failed(error)) => {
            tracing::error!(step, error, "giving a setting back");
            true
        }
        Err(NotBack::Blocked) | Ok(()) => false,
    };
    let blue5_kept = kept("restoring blue5", &restored);
    let bands_kept = kept("restoring pineapd's bands", &bands);
    if bound && !blue5_kept && gps.is_ok() && !bands_kept {
        check("emptying the journal", journal.clear().map_err(|error| error.to_string()));
    }
    if restored.is_err() {
        // The setting may be in flash, which a reboot keeps.
        back = Err(wording::ADAPTER_SETTING_LEFT);
    }
    // The adapter's own trouble is the one to say first, then what a reboot may keep.
    if bands.is_err() {
        back = back.and(Err(wording::PINEAPD_BANDS_LEFT));
    }
    if gps.is_err() || restarted.is_err() {
        back = back.and(Err(wording::PINEAPD_LEFT));
    }
    tracing::info!(clean = back.is_ok(), "given back");
    back
}

/// Bind btusb to `interface`, trying for `within`.
fn bind(host: &mut dyn Host, interface: &Interface, within: Duration) -> Result<(), String> {
    let until = Instant::now() + within;
    loop {
        match host.write(&format!("{DRIVER}/bind"), &interface.name()) {
            Ok(()) => return Ok(()),
            Err(error) if Instant::now() >= until => return Err(error.to_string()),
            Err(_) => std::thread::sleep(RETRY),
        }
    }
}

/// Give back what a dead owner of the journal at `path` left, in this process. Returns whether
/// nothing is left to give back.
pub fn recover(host: &mut dyn Host, path: &Path, waits: Waits) -> bool {
    match Journal::lock(path, waits.lock) {
        Ok(Some(mut journal)) => match journal.record() {
            Some(record) => give_back(host, &mut journal, &record, waits).is_ok(),
            None => true,
        },
        Ok(None) => false,
        Err(error) => {
            tracing::warn!(%error, "opening the adapter's journal");
            false
        }
    }
}

/// The helper: give back what a dead owner of `journal` left, and on a `take` from `input` take
/// what it asks, hold it until `input` ends, and give it back, saying each on `output` (the
/// module's `//!`). Returns whether nothing is left to give back.
pub fn hold(
    host: &mut dyn Host,
    journal: &Path,
    waits: Waits,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> bool {
    // An app that died reads nothing, and that stops nothing here.
    let mut say = |line: &str| {
        let _ = writeln!(output, "{line}").and_then(|()| output.flush());
    };
    let mut journal = match Journal::lock(journal, waits.lock) {
        Ok(Some(journal)) => journal,
        Ok(None) => {
            tracing::warn!("another wartui holds the journal");
            say(&format!("refused {}", wording::ADAPTER_BUSY));
            return false;
        }
        Err(error) => {
            tracing::error!(%error, "opening the adapter's journal: nothing changed");
            say(&format!("refused {}", wording::ADAPTER_NOT_TAKEN));
            return false;
        }
    };
    let mut back = Ok(());
    if let Some(record) = journal.record() {
        tracing::warn!("an earlier wartui left something taken");
        back = give_back(host, &mut journal, &record, waits);
        // Taking now would write down what that one changed as what was there.
        if journal.record().is_some() {
            return ended(&mut say, back);
        }
    }
    say("free");
    let Some(asked) = read_line(input) else { return ended(&mut say, back) };
    let record = match take(host, &mut journal, waits, Purpose::of(&asked)) {
        Ok(record) => record,
        Err(why) => {
            say(&format!("refused {why}"));
            return false;
        }
    };
    match &record.interface {
        Some(interface) => say(&format!("taken {}", interface.device)),
        None => say("taken"),
    }
    while read_line(input).is_some() {}
    let back = give_back(host, &mut journal, &record, waits);
    ended(&mut say, back)
}

/// Say how the give-back ended, and return whether everything is back.
fn ended(say: &mut dyn FnMut(&str), back: Result<(), Refused>) -> bool {
    match back {
        Ok(()) => say("back"),
        Err(why) => say(&format!("left {why}")),
    }
    back.is_ok()
}

/// One line of `input`: `None` at its end, and on an error, which ends it too.
fn read_line(input: &mut dyn BufRead) -> Option<String> {
    let mut line = Vec::new();
    match input.read_until(b'\n', &mut line) {
        Ok(read) if read > 0 => Some(String::from_utf8_lossy(&line).trim_end().to_owned()),
        _ => None,
    }
}

/// [`hold`] on this host's adapter, over the process's own standard input and output: what
/// `wartui-pager --hold-adapter` runs.
pub fn helper() -> bool {
    let mut shell = SHELL;
    hold(
        &mut shell,
        Path::new(JOURNAL),
        Waits::default(),
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
    )
}

#[cfg(test)]
mod tests;
