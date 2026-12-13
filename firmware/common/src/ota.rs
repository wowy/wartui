//! Updates on flash: the slot under [`wartui_proto::ota::Receiver`], the switch to a new image,
//! and the trial that image boots on. A node and both halves of the P4 bridge share it. Each
//! feeds its receiver its own way: a node from the air, the C6 from the UART link and the P4
//! from its USB link.
//!
//! The receiver decides what to write; this module only says where. An image goes into the
//! app slot that is not booted, through [`Slot`], at that slot's offset on flash.
//!
//! **The switch writes `otadata` through [`Ota`](esp_bootloader_esp_idf::ota::Ota), never
//! through `OtaUpdater::activate_next_partition`.** With `otadata` erased, as every USB
//! flash leaves it, `otadata` reads as selecting the factory slot this table does not have,
//! and selecting `ota_1` from there numbers it with sequence 0, which names the right slot
//! only through `u32` wraparound. So [`Ota::install`] first pins `otadata` to the running
//! slot, a no-op once it names it, and then selects the other, the slot that is not booted.
//! The entry left behind names the running image, which is the one a rollback returns to.
//!
//! **Every flash access goes through a partition's `FlashRegion`.** Its erase and write are
//! safe because it refuses the partition of the running app, the only flash mapped for
//! execution. Its write programs without erasing, so each step erases what it rewrites. Writes
//! take whole words at word-aligned offsets, and a misaligned one fails.
//!
//! **Rollback is this firmware's, because the bootloader has none.** The prebuilt espflash
//! bootloader selects a slot by `otadata` sequence alone and reads no image state. So the
//! `trial` sector, not `otadata`, decides whether a boot is a trial. It holds an armed record
//! naming the slot on trial, then one cleared bit per boot of it, in the fixed layout
//! [`wartui_proto::ota::trial`] defines and tests. The firmware writes the `otadata` states
//! too (`New`, `PendingVerify`, `Valid`, `Aborted`), for whoever reads them, but never decides
//! from them.
//!
//! **Every step is ordered so a power cut leaves a state the next boot reads correctly.**
//!
//! - Install ([`Ota::install`]): erase `trial`; arm it for the target; pin the booted slot,
//!   then select the target; `New`; the caller reboots.
//! - Trial boot ([`Ota::boot`]): `PendingVerify`; clear one count bit.
//! - Rollback: `Aborted`; select the other slot; erase `trial`; the caller reboots.
//! - Confirm ([`Ota::confirm`]): `Valid`; erase `trial`.
//!
//! A boot armed for the booted slot is a trial. One armed for the other slot, or holding
//! anything but an erased or armed record, is a leftover from an install or rollback a power
//! cut interrupted, and is erased. With `otadata` erased or unreadable, the image was flashed
//! over USB and nothing is on trial. A trial boot whose count cannot be read or written rolls
//! back rather than running uncounted, and a table without a `trial` sector refuses every
//! update.
//!
//! **Trial boots are counted in flash** because these boards lose power routinely, and RTC
//! memory does not survive that. A node and the C6 have no watchdog, so a hung image is caught
//! the same way: each power cycle counts a boot, given by the operator on a node and by the P4
//! on its C6. The P4 arms its own RTC watchdog on a trial boot, and each reset it causes counts
//! a boot too.
//!
//! **On the P4, every flash access parks core 1.** The P4 is dual-core, and the other core
//! must not fetch code from flash while it is read, erased or written. The flash driver's
//! `MultiCoreStrategy::AutoPark` parks it for each operation and resumes it after, and skips
//! the park when core 1 runs no code of this firmware, as on the P4, where it is never
//! started. So it neither stalls nor fails there. The C5 and C6 have one core.
//!
//! **The P4's settings live here too** ([`SettingsSector`]), the lid fan's duty and the channel
//! pool, in the first sector of the `nvs` partition, since this module owns the flash, and the
//! Bluetooth bonds it keeps for its C6 in the second. No ESP-IDF NVS reads that partition, so its
//! layout is `wartui_proto::settings`'s and `wartui_proto::bonds`' own. A USB flash erases only
//! `otadata`, and an update writes only an app slot, `otadata` and `trial`, so both survive.
//!
//! **Nothing here logs.** Each step returns what happened, as [`Note`]s or a [`Fault`], and
//! the caller says it its own way and reboots where a step says to: a node prints to its USB
//! port, and the C6 sends lines up the link.

use core::fmt;

use esp_bootloader_esp_idf::ota::OtaImageState;
use esp_bootloader_esp_idf::ota_updater::OtaUpdater;
use esp_bootloader_esp_idf::partitions::{
    self, AppPartitionSubType, DataPartitionSubType, FlashRegion, FlashStorage,
    PARTITION_TABLE_MAX_LEN, PartitionEntry, PartitionType,
};
#[cfg(feature = "esp32p4")]
use esp_hal::flash::MultiCoreStrategy;
use esp_hal::flash::{Config, ConfigError};
use esp_hal::peripherals::FLASH;
use static_cell::ConstStaticCell;
use wartui_proto::heapless::Vec;
use wartui_proto::ota::image::{DIGEST_LEN, appended_digest};
use wartui_proto::ota::trial::{self, Record};
use wartui_proto::ota::{SECTOR, SectorSink, TRIAL_BOOTS};

const SECTOR_U32: u32 = SECTOR as u32;

#[allow(clippy::cast_possible_truncation)]
const COUNT_OFFSET: u32 = trial::COUNT_OFFSET as u32;

static TABLE: ConstStaticCell<[u8; PARTITION_TABLE_MAX_LEN]> =
    ConstStaticCell::new([0; PARTITION_TABLE_MAX_LEN]);

/// Why a flash step failed.
#[derive(Debug)]
pub enum Fault {
    /// The flash driver could not identify the flash chip.
    Chip(ConfigError),
    /// Reading the partition table or `otadata`.
    Table(partitions::Error),
    /// Erasing or writing flash directly.
    Flash(partitions::Error),
    /// The table has no second app slot or no `trial` sector, or the booted slot is unknown.
    Layout,
    /// Every bit of the `trial` sector's count is clear.
    CountFull,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Chip(err) => write!(f, "flash chip: {err:?}"),
            Self::Table(err) => write!(f, "partition table or otadata: {err:?}"),
            Self::Flash(err) => write!(f, "flash: {err:?}"),
            Self::Layout => f.write_str("no update slot or trial sector in the partition table"),
            Self::CountFull => f.write_str("trial count full"),
        }
    }
}

impl From<partitions::Error> for Fault {
    fn from(err: partitions::Error) -> Self {
        Self::Table(err)
    }
}

/// Something a step did or failed to do, for the caller to say.
#[derive(Debug)]
pub enum Note {
    /// `otadata` holds no update state: the image was flashed over USB.
    NoUpdateState,
    /// This boot is trial boot `count` of [`TRIAL_BOOTS`].
    TrialBoot(u32),
    /// The step named failed.
    Failed(&'static str, Fault),
    /// `otadata` now selects this slot, and `trial` is clear: the caller reboots.
    RolledBack(AppPartitionSubType),
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoUpdateState => f.write_str("image confirmed (no update state)"),
            Self::TrialBoot(count) => write!(f, "trial boot {count} of {TRIAL_BOOTS}"),
            Self::Failed(step, fault) => write!(f, "{step}: {fault}"),
            Self::RolledBack(kind) => write!(f, "rolled back to {kind:?}"),
        }
    }
}

/// What a step had to say, in order.
pub type Notes = Vec<Note, 6>;

/// What [`Ota::boot`] found.
#[derive(Debug)]
pub struct Booted {
    /// This boot is a trial, unconfirmed until [`Ota::confirm`].
    pub trial: bool,
    /// The trial is over and `otadata` selects the other slot: reboot after the notes.
    pub reboot: bool,
    /// What happened, for the caller to say.
    pub notes: Notes,
}

/// An app slot: its subtype, absolute offset and size.
#[derive(Debug, Clone, Copy)]
pub struct AppSlot {
    /// `ota_0` or `ota_1`.
    pub kind: AppPartitionSubType,
    /// Absolute offset on flash.
    pub base: u32,
    /// Bytes.
    pub size: u32,
}

impl AppSlot {
    /// The slot `entry` describes, if it is an app partition.
    fn of(entry: PartitionEntry) -> Option<Self> {
        match entry.partition_type() {
            PartitionType::App(kind) => {
                Some(Self { kind, base: entry.offset(), size: entry.len() })
            }
            _ => None,
        }
    }
}

/// Where the update's pieces are on flash, from the partition table.
#[derive(Clone, Copy, Default)]
struct Layout {
    /// The running slot.
    booted: Option<(AppSlot, PartitionEntry)>,
    /// The other app slot: where an image is written, and where a rollback returns to.
    target: Option<(AppSlot, PartitionEntry)>,
    /// The `trial` sector's partition.
    trial: Option<PartitionEntry>,
    /// The `nvs` partition, when it holds the settings sector, its first.
    settings: Option<PartitionEntry>,
    /// The `nvs` partition, when it holds the bonds sector, its second.
    bonds: Option<PartitionEntry>,
}

/// The slot an image is written into, as the receiver sees it.
pub struct Slot<'a> {
    region: FlashRegion<'a, 'static>,
    size: u32,
}

impl SectorSink for Slot<'_> {
    type Error = partitions::Error;

    fn capacity(&self) -> u32 {
        self.size
    }

    /// The node's only: it takes nothing over its bus while flash is erased, and one block erase
    /// costs it far less of that than sixteen sector erases. The C6 and the P4 serve links while
    /// they update, which a block erase would stall longer than a sector erase does, and their
    /// update speed does not matter.
    #[cfg(feature = "esp32c5")]
    fn erase_unit(&self) -> u32 {
        wartui_proto::ota::BLOCK as u32
    }

    /// One region erase, which erases a block-aligned 64 KB in one ROM call and anything else
    /// sector by sector.
    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Self::Error> {
        self.region.erase(offset, offset + len)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Self::Error> {
        self.region.write(offset, data)
    }
}

/// A sector of the `nvs` partition: the first, where the P4 keeps its settings, or the second,
/// where it keeps its Bluetooth bonds.
pub struct SettingsSector<'a> {
    region: FlashRegion<'a, 'static>,
    /// The sector's offset in the partition.
    base: u32,
}

impl SettingsSector<'_> {
    /// Read the whole sector into `buf`.
    ///
    /// # Errors
    /// The read failed.
    pub fn read(&mut self, buf: &mut [u8; SECTOR]) -> Result<(), Fault> {
        self.region.read(self.base, buf).map_err(Fault::Flash)
    }

    /// Erase the sector.
    ///
    /// # Errors
    /// The erase failed.
    pub fn erase(&mut self) -> Result<(), Fault> {
        self.region.erase(self.base, self.base + SECTOR_U32).map_err(Fault::Flash)
    }

    /// Write `words`, whole words, at `offset`, a word-aligned offset in the sector that is erased
    /// there.
    ///
    /// # Errors
    /// The write failed.
    pub fn write(&mut self, offset: u32, words: &[u8]) -> Result<(), Fault> {
        self.region.write(self.base + offset, words).map_err(Fault::Flash)
    }
}

/// The OTA app number of `kind`: 0 for `ota_0`, 1 for `ota_1`, `None` for any other.
const fn app_number(kind: AppPartitionSubType) -> Option<u8> {
    match kind {
        AppPartitionSubType::Ota0 => Some(0),
        AppPartitionSubType::Ota1 => Some(1),
        _ => None,
    }
}

/// The flash, and where the slots are.
pub struct Ota {
    /// `None` when the driver could not identify the chip, and every update is refused.
    flash: Option<FlashStorage<'static>>,
    table: &'static mut [u8; PARTITION_TABLE_MAX_LEN],
    layout: Layout,
}

impl Ota {
    /// Open the flash and read the partition table, with the fault if the table could not
    /// be read. Without it, every update is refused.
    ///
    /// # Panics
    /// If called twice: the table buffer is a static taken once.
    pub fn new(flash: FLASH<'static>) -> (Self, Option<Fault>) {
        let config = Config::default();
        // The module documentation has why.
        #[cfg(feature = "esp32p4")]
        let config = config.with_multi_core_strategy(MultiCoreStrategy::AutoPark);
        let table = TABLE.take();
        let mut flash = match FlashStorage::new(flash, config) {
            Ok(flash) => flash,
            Err(err) => {
                let layout = Layout::default();
                return (Self { flash: None, table, layout }, Some(Fault::Chip(err)));
            }
        };
        let (layout, fault) = match locate(&mut flash, table) {
            Ok(layout) => (layout, None),
            Err(err) => (Layout::default(), Some(err)),
        };
        (Self { flash: Some(flash), table, layout }, fault)
    }

    /// The running slot, if the table names it.
    #[must_use]
    pub fn booted(&self) -> Option<AppSlot> {
        self.layout.booted.map(|(slot, _)| slot)
    }

    /// The slot an update is written into, if the table has one.
    #[must_use]
    pub fn target(&self) -> Option<AppSlot> {
        self.layout.target.map(|(slot, _)| slot)
    }

    /// Whether the table has a `trial` sector. Without one, every update is refused.
    #[must_use]
    pub fn has_trial(&self) -> bool {
        self.layout.trial.is_some()
    }

    /// What the table lacks that makes every update refused, if it lacks anything.
    #[must_use]
    pub fn lacks(&self) -> Option<&'static str> {
        match (self.layout.target.is_some(), self.has_trial()) {
            (true, true) => None,
            (false, true) => Some("no second app slot"),
            (true, false) => Some("no trial sector"),
            (false, false) => Some("no second app slot or trial sector"),
        }
    }

    /// The slot to hand the receiver, or `None` when the table lacks a second app slot or a
    /// `trial` sector, and every update is refused.
    pub fn slot(&mut self) -> Option<Slot<'_>> {
        let (target, entry) = self.layout.target?;
        self.layout.trial?;
        let region = self.region(entry).ok()?;
        Some(Slot { region, size: target.size })
    }

    /// The `nvs` partition's first sector, or `None` when the table has no `nvs` partition of
    /// one sector or more, or did not read.
    pub fn settings(&mut self) -> Option<SettingsSector<'_>> {
        let entry = self.layout.settings?;
        Some(SettingsSector { region: self.region(entry).ok()?, base: 0 })
    }

    /// The `nvs` partition's second sector, or `None` when the table has no `nvs` partition of
    /// two sectors or more, or did not read.
    pub fn bonds(&mut self) -> Option<SettingsSector<'_>> {
        let entry = self.layout.bonds?;
        Some(SettingsSector { region: self.region(entry).ok()?, base: SECTOR_U32 })
    }

    /// The digest appended to the booted image, which names the build
    /// ([`wartui_proto::ota::image`]). `None` when the booted slot is unknown or its image has
    /// none.
    pub fn booted_digest(&mut self) -> Option<[u8; DIGEST_LEN]> {
        let (booted, entry) = self.layout.booted?;
        let mut region = self.region(entry).ok()?;
        appended_digest(|at, buf| {
            let fits = at.checked_add(buf.len() as u32).is_some_and(|end| end <= booted.size);
            fits && region.read(at, buf).is_ok()
        })
    }

    /// Check whether this boot is a trial, counting it if so.
    ///
    /// The `trial` sector decides, as the module documentation lays out. On the boot that
    /// reaches [`TRIAL_BOOTS`], and on a trial boot that cannot be counted, it rolls back and
    /// says to reboot.
    pub fn boot(&mut self) -> Booted {
        let mut booted = Booted { trial: false, reboot: false, notes: Notes::new() };
        let (Some(slot), true) =
            (self.layout.booted.and_then(|(slot, _)| app_number(slot.kind)), self.has_trial())
        else {
            return booted;
        };
        let otadata = self.updater().and_then(|mut updater| Ok(updater.current_ota_state()?));
        let record = self.read_word(0).map(trial::decode_record);
        match (otadata, record) {
            (Ok(_), Ok(Record::Armed(armed))) if armed == slot => {}
            (Ok(state), Err(err)) => {
                note(&mut booted.notes, Note::Failed("could not read the trial sector", err));
                // Unknown whether this boot is armed. `otadata` is the only other witness.
                if matches!(state, OtaImageState::New | OtaImageState::PendingVerify) {
                    booted.reboot = self.roll_back(&mut booted.notes);
                }
                return booted;
            }
            (otadata, record) => {
                if otadata.is_err() {
                    note(&mut booted.notes, Note::NoUpdateState);
                }
                if !matches!(record, Ok(Record::Erased))
                    && let Err(err) = self.erase_trial()
                {
                    let failed = Note::Failed("could not clear a stale trial sector", err);
                    note(&mut booted.notes, failed);
                }
                return booted;
            }
        }
        booted.trial = true;
        if let Err(err) = self
            .updater()
            .and_then(|mut u| Ok(u.set_current_ota_state(OtaImageState::PendingVerify)?))
        {
            note(&mut booted.notes, Note::Failed("could not mark the image pending", err));
        }
        match self.count_trial_boot() {
            Ok(count) => {
                note(&mut booted.notes, Note::TrialBoot(count));
                if count >= TRIAL_BOOTS {
                    booted.reboot = self.roll_back(&mut booted.notes);
                }
            }
            Err(err) => {
                note(&mut booted.notes, Note::Failed("could not count the trial boot", err));
                booted.reboot = self.roll_back(&mut booted.notes);
            }
        }
        booted
    }

    /// End a trial: mark the image valid, then clear the `trial` sector.
    ///
    /// A failure leaves the image on trial, so the caller tries again on the next sign of
    /// its peer.
    ///
    /// # Errors
    /// The step that failed.
    pub fn confirm(&mut self) -> Result<(), Fault> {
        self.updater()
            .and_then(|mut updater| Ok(updater.set_current_ota_state(OtaImageState::Valid)?))
            .and_then(|()| self.erase_trial())
    }

    /// Switch to the image the receiver verified in the slot. On success the caller says
    /// the notes and reboots into it.
    ///
    /// The order is the module's install row. Once the target is selected, `New` is best
    /// effort: the `trial` sector already makes the next boot a trial.
    ///
    /// # Errors
    /// The step that failed before `otadata` selected the new slot. The running image stays.
    pub fn install(&mut self) -> Result<Notes, Fault> {
        let (Some((booted, _)), Some((target, _)), Some(trial)) =
            (self.layout.booted, self.layout.target, self.layout.trial)
        else {
            return Err(Fault::Layout);
        };
        let armed = app_number(target.kind).and_then(trial::armed_word).ok_or(Fault::Layout)?;
        self.erase_trial()?;
        self.region(trial)?.write(0, &armed).map_err(Fault::Flash)?;
        let mut updater = self.updater()?;
        let mut otadata = updater.ota_data()?;
        otadata.set_current_app_partition(booted.kind)?;
        otadata.set_current_app_partition(target.kind)?;
        let mut notes = Notes::new();
        if let Err(err) = otadata.set_current_ota_state(OtaImageState::New) {
            note(&mut notes, Note::Failed("could not mark the new image new", err.into()));
        }
        Ok(notes)
    }

    /// Return `otadata` to the slot this image replaced and clear the `trial` sector.
    /// Returns whether it did, and the caller should reboot.
    ///
    /// `Aborted` is written first, for whoever reads it. The `trial` sector is cleared only
    /// once the other slot is selected, so a power cut before then leaves the next boot armed
    /// and over the count, and it rolls back again. Returns `false`, leaving this image
    /// running, only if the other slot could not be selected.
    fn roll_back(&mut self, notes: &mut Notes) -> bool {
        let Some((target, _)) = self.layout.target else {
            note(notes, Note::Failed("could not roll back", Fault::Layout));
            return false;
        };
        if let Err(err) =
            self.updater().and_then(|mut u| Ok(u.set_current_ota_state(OtaImageState::Aborted)?))
        {
            note(notes, Note::Failed("could not mark the image aborted", err));
        }
        if let Err(err) = self
            .updater()
            .and_then(|mut u| Ok(u.ota_data()?.set_current_app_partition(target.kind)?))
        {
            note(notes, Note::Failed("could not roll back", err));
            return false;
        }
        // The next boot finds the record armed for the other slot and clears it anyway.
        if let Err(err) = self.erase_trial() {
            note(notes, Note::Failed("could not clear the trial sector", err));
        }
        note(notes, Note::RolledBack(target.kind));
        true
    }

    /// Count this boot in the `trial` sector and return the count including it.
    ///
    /// [`trial::Count`] says which word to write; this only reads and writes it. The write
    /// programs over a word already written, clearing one more bit, with no erase: NOR flash
    /// programming only clears bits, and the region's write checks nothing but the bounds and
    /// the alignment.
    fn count_trial_boot(&mut self) -> Result<u32, Fault> {
        let mut count = trial::Count::new();
        for at in (COUNT_OFFSET..SECTOR_U32).step_by(trial::WORD) {
            if let Some((next, boots)) = count.step(self.read_word(at)?) {
                let trial = self.layout.trial.ok_or(Fault::Layout)?;
                self.region(trial)?.write(at, &next).map_err(Fault::Flash)?;
                return Ok(boots);
            }
        }
        Err(Fault::CountFull)
    }

    /// Read the word at `at` in the `trial` sector.
    fn read_word(&mut self, at: u32) -> Result<[u8; trial::WORD], Fault> {
        let trial = self.layout.trial.ok_or(Fault::Layout)?;
        let mut word = [0u8; trial::WORD];
        self.region(trial)?.read(at, &mut word).map_err(Fault::Flash)?;
        Ok(word)
    }

    /// Erase the `trial` sector: nothing on trial.
    fn erase_trial(&mut self) -> Result<(), Fault> {
        let trial = self.layout.trial.ok_or(Fault::Layout)?;
        self.region(trial)?.erase(0, SECTOR_U32).map_err(Fault::Flash)
    }

    /// The flash region of `entry`, opened for one step and dropped after it.
    fn region(&mut self, entry: PartitionEntry) -> Result<FlashRegion<'_, 'static>, Fault> {
        let flash = self.flash.as_mut().ok_or(Fault::Layout)?;
        entry.as_flash_region(flash).map_err(Fault::Flash)
    }

    /// An `OtaUpdater` over the flash, opened for one step and dropped after it.
    ///
    /// It borrows the flash and the table buffer for as long as it lives, so the firmware
    /// opens one when it needs `otadata` rather than holding one across its main loop.
    fn updater(&mut self) -> Result<OtaUpdater<'_, 'static>, Fault> {
        let flash = self.flash.as_mut().ok_or(Fault::Layout)?;
        Ok(OtaUpdater::new(flash, self.table)?)
    }
}

/// Add `item` to `notes`. The list holds the most one step makes, so nothing is lost.
fn note(notes: &mut Notes, item: Note) {
    let _ = notes.push(item);
}

/// Find the booted slot, the other app slot, the `trial` sector, the settings sector and the
/// bonds sector.
fn locate(
    flash: &mut FlashStorage<'static>,
    table: &mut [u8; PARTITION_TABLE_MAX_LEN],
) -> Result<Layout, Fault> {
    let pt = partitions::read_partition_table(flash, table)?;
    let booted = pt.booted_partition()?;
    let booted_slot = booted.and_then(|entry| Some((AppSlot::of(entry)?, entry)));
    let target = booted.and_then(|booted| {
        pt.iter().find_map(|entry| match entry.partition_type() {
            PartitionType::App(AppPartitionSubType::Factory | AppPartitionSubType::Test) => None,
            PartitionType::App(_) if entry.offset() != booted.offset() => {
                Some((AppSlot::of(entry)?, entry))
            }
            _ => None,
        })
    });
    let trial = pt
        .find_partition(PartitionType::Data(DataPartitionSubType::Undefined))?
        .filter(|entry| entry.len() >= SECTOR_U32);
    // A lookup that fails is no settings sector, so the settings never cost an update.
    let nvs = pt
        .find_partition(PartitionType::Data(DataPartitionSubType::Nvs))
        .ok()
        .flatten()
        .filter(|entry| entry.label_as_str() == "nvs");
    let settings = nvs.filter(|entry| entry.len() >= SECTOR_U32);
    let bonds = nvs.filter(|entry| entry.len() >= 2 * SECTOR_U32);
    Ok(Layout { booted: booted_slot, target, trial, settings, bonds })
}
