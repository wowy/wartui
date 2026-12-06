//! The settings the P4 keeps on its flash: the lid fan's duty, the channel pool, whether it
//! offers the WardriveESP service, whether it logs to its microSD card, the planner and its sparse
//! node count, and its microSD card's bus clock, in the first sector of its `nvs` partition.
//!
//! **No ESP-IDF NVS reads that partition**, and neither a USB flash nor an update over the host
//! link writes it, so the layout is this module's own.
//!
//! **One 4-byte record a change, written at the first erased word** ([`sector_log`]): a tag
//! naming the setting, its value, the value inverted, then 0 ([`record`]). Reading ([`read`])
//! walks the words up to the first erased one, and each tag's last valid record wins. A word a
//! power cut tore fails its check and is skipped, and so is a tag or a value this build does not
//! know, such as a `B` record another build wrote.
//!
//! **A full sector erases and rewrites what it holds** ([`sector_log::Write::Erase`]): every
//! setting [`read`] gives, with the new one in its place, so one setting never costs another. A
//! power cut between the erase and the rewrite loses them all, and the next boot runs the fan at
//! [`FanDuty::FULL`], the pool at [`ChannelPool::All`] and the weighted planner with automatic
//! sparse nodes ([`crate::plan::PlanSettings::DEFAULT`]), with the WardriveESP, SD log and SD speed
//! settings unset. The rewrite order is fan, pool, WardriveESP, SD log, planner, sparse nodes,
//! then SD speed.

use crate::fan::FanDuty;
use crate::ota::SECTOR;
use crate::plan::{ChannelPool, Planner, SparseNodes};
use crate::sd::SdSpeed;
use crate::sector_log;

/// The tag of a fan duty's record.
pub const FAN: u8 = b'F';

/// The tag of a channel pool's record.
pub const POOL: u8 = b'P';

/// The tag of the WardriveESP service's record: 1 offered, 0 not.
pub const WARDRIVE_ESP: u8 = b'W';

/// The tag of the SD log's record: 1 logging, 0 not.
pub const SD_LOG: u8 = b'L';

/// The tag of the planner's record: 0 even, 1 weighted.
pub const PLANNER: u8 = b'D';

/// The tag of the sparse node count's record: 0 automatic, else the count.
pub const SPARSE_NODES: u8 = b'S';

/// The tag of the microSD card's bus clock's record: 0 8 MHz, 1 20 MHz.
pub const SD_SPEED: u8 = b'C';

/// Bytes in a record: one flash word.
pub const WORD: usize = 4;

/// Records a sector holds.
pub const RECORDS: usize = SECTOR / WORD;

/// Settings a sector holds, one record each after an erase.
pub const KINDS: usize = 7;

/// One setting, as a record stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// The lid fan's duty.
    Fan(FanDuty),
    /// The channel pool.
    Pool(ChannelPool),
    /// Whether the bridge offers the WardriveESP service.
    WardriveEsp(bool),
    /// Whether the bridge logs to its microSD card.
    SdLog(bool),
    /// The planner the fleet deals with.
    Planner(Planner),
    /// The sparse nodes the weighted planner asks for.
    SparseNodes(SparseNodes),
    /// The microSD card's bus clock.
    SdSpeed(SdSpeed),
}

/// What a sector holds: each setting's last valid record, or `None` for one with none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stored {
    /// The lid fan's duty.
    pub fan: Option<FanDuty>,
    /// The channel pool.
    pub pool: Option<ChannelPool>,
    /// Whether the bridge offers the WardriveESP service.
    pub wardrive_esp: Option<bool>,
    /// Whether the bridge logs to its microSD card.
    pub sd_log: Option<bool>,
    /// The planner the fleet deals with.
    pub planner: Option<Planner>,
    /// The sparse nodes the weighted planner asks for.
    pub sparse_nodes: Option<SparseNodes>,
    /// The microSD card's bus clock.
    pub sd_speed: Option<SdSpeed>,
}

impl Stored {
    /// These settings with `setting` in its tag's place.
    #[must_use]
    pub const fn with(self, setting: Setting) -> Self {
        match setting {
            Setting::Fan(duty) => Self { fan: Some(duty), ..self },
            Setting::Pool(pool) => Self { pool: Some(pool), ..self },
            Setting::WardriveEsp(on) => Self { wardrive_esp: Some(on), ..self },
            Setting::SdLog(on) => Self { sd_log: Some(on), ..self },
            Setting::Planner(planner) => Self { planner: Some(planner), ..self },
            Setting::SparseNodes(sparse) => Self { sparse_nodes: Some(sparse), ..self },
            Setting::SdSpeed(speed) => Self { sd_speed: Some(speed), ..self },
        }
    }
}

/// The flash write a setting takes: one word, or an erase and every setting the sector holds,
/// fan, pool, WardriveESP, SD log, planner, sparse nodes, then SD speed, the new one in its place.
pub type Write = sector_log::Write<WORD, { KINDS * WORD }>;

/// The byte a pool's record stores.
const fn pool_byte(pool: ChannelPool) -> u8 {
    match pool {
        ChannelPool::Us => 0,
        ChannelPool::Eu => 1,
        ChannelPool::All => 2,
    }
}

/// The pool `byte` stores, or `None` for a byte no pool stores.
const fn pool_from(byte: u8) -> Option<ChannelPool> {
    match byte {
        0 => Some(ChannelPool::Us),
        1 => Some(ChannelPool::Eu),
        2 => Some(ChannelPool::All),
        _ => None,
    }
}

/// The byte a planner's record stores.
const fn planner_byte(planner: Planner) -> u8 {
    match planner {
        Planner::Even => 0,
        Planner::Weighted => 1,
    }
}

/// The planner `byte` stores, or `None` for a byte no planner stores.
const fn planner_from(byte: u8) -> Option<Planner> {
    match byte {
        0 => Some(Planner::Even),
        1 => Some(Planner::Weighted),
        _ => None,
    }
}

/// The byte an SD speed's record stores.
const fn sd_speed_byte(speed: SdSpeed) -> u8 {
    match speed {
        SdSpeed::Mhz8 => 0,
        SdSpeed::Mhz20 => 1,
    }
}

/// The SD speed `byte` stores, or `None` for a byte no speed stores.
const fn sd_speed_from(byte: u8) -> Option<SdSpeed> {
    match byte {
        0 => Some(SdSpeed::Mhz8),
        1 => Some(SdSpeed::Mhz20),
        _ => None,
    }
}

/// The record for `setting`.
#[must_use]
pub const fn record(setting: Setting) -> [u8; WORD] {
    let (tag, value) = match setting {
        Setting::Fan(duty) => (FAN, duty.get()),
        Setting::Pool(pool) => (POOL, pool_byte(pool)),
        Setting::WardriveEsp(on) => (WARDRIVE_ESP, on as u8),
        Setting::SdLog(on) => (SD_LOG, on as u8),
        Setting::Planner(planner) => (PLANNER, planner_byte(planner)),
        Setting::SparseNodes(sparse) => (SPARSE_NODES, sparse.byte()),
        Setting::SdSpeed(speed) => (SD_SPEED, sd_speed_byte(speed)),
    };
    [tag, value, !value, 0]
}

/// The setting `word` records, or `None` for an erased, torn or unknown word.
fn decode(word: &[u8; WORD]) -> Option<Setting> {
    let [tag, value, check, 0] = *word else { return None };
    if check != !value {
        return None;
    }
    match tag {
        FAN => FanDuty::new(value).map(Setting::Fan),
        POOL => pool_from(value).map(Setting::Pool),
        WARDRIVE_ESP => flag(value).map(Setting::WardriveEsp),
        SD_LOG => flag(value).map(Setting::SdLog),
        PLANNER => planner_from(value).map(Setting::Planner),
        SPARSE_NODES => SparseNodes::from_byte(value).map(Setting::SparseNodes),
        SD_SPEED => sd_speed_from(value).map(Setting::SdSpeed),
        _ => None,
    }
}

/// The flag `value` stores, or `None` for a byte no flag stores.
const fn flag(value: u8) -> Option<bool> {
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// The words up to the first erased one.
fn written(sector: &[u8; SECTOR]) -> impl Iterator<Item = &[u8; WORD]> {
    sector_log::written(sector)
}

/// What `sector` holds: each tag's last valid record.
#[must_use]
pub fn read(sector: &[u8; SECTOR]) -> Stored {
    written(sector).filter_map(decode).fold(Stored::default(), Stored::with)
}

/// The write that stores `setting` in `sector`, or `None` when the sector already holds it.
///
/// At the first erased word while one is left; once the sector is full, an erase and every
/// setting it holds rewritten, fan, pool, WardriveESP, SD log, planner, sparse nodes, then SD
/// speed, with `setting` in its place.
#[must_use]
pub fn write_for(sector: &[u8; SECTOR], setting: Setting) -> Option<Write> {
    let stored = read(sector);
    let kept = stored.with(setting);
    if kept == stored {
        return None;
    }
    Some(sector_log::write_for(sector, record(setting), |records| {
        let mut len = 0;
        let fan = kept.fan.map(Setting::Fan);
        let pool = kept.pool.map(Setting::Pool);
        let wardrive_esp = kept.wardrive_esp.map(Setting::WardriveEsp);
        let sd_log = kept.sd_log.map(Setting::SdLog);
        let planner = kept.planner.map(Setting::Planner);
        let sparse_nodes = kept.sparse_nodes.map(Setting::SparseNodes);
        let sd_speed = kept.sd_speed.map(Setting::SdSpeed);
        let all = [fan, pool, wardrive_esp, sd_log, planner, sparse_nodes, sd_speed];
        for setting in all.into_iter().flatten() {
            records[len..len + WORD].copy_from_slice(&record(setting));
            len += WORD;
        }
        len
    }))
}
