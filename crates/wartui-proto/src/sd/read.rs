//! The SD log's reader: it lists `LOG/`'s files and reads one, as a state machine that touches no
//! card and writes nothing. The bridge asks [`Reader::next`] for a [`Step`], carries it out, and
//! hands every block a [`Step::Read`] brought back through [`Reader::fed`], as it does for
//! [`super::append::Appender`].
//!
//! **It reads between the writer's tasks, and trusts nothing it read in an earlier request.** The
//! bridge serves a request only once every writer task has committed its FAT sectors, so the FAT
//! and the directory on the card are whole. A file only grows while it exists, and the writer grows
//! an entry's size only after the chain covers it, so reading up to the size the entry records
//! never reaches a block the writer has not finished. The FAT sector held is dropped at each
//! request. What is kept between requests, `LOG/`'s cluster and a cursor on the file read last, is
//! checked against the card before it is used: the cursor's entry is read again and must still
//! name the file from the same first cluster, or the reader walks `LOG/` afresh.
//!
//! **A read checks the entry again after its data, and sends nothing if the file went.** A delete
//! marks the entry `0xE5` before it frees the chain, so an entry that still names the file from the
//! same first cluster after the data was read means the clusters read were the file's. A changed
//! entry answers [`Missing::Gone`]. A link that is free, out of range or loops sends the reader to
//! the same check: the file went ([`Missing::Gone`]), or the volume is damaged
//! ([`Missing::Corrupt`]). It repairs nothing.
//!
//! **Each call does at most one sector's scanning** ([`SCAN_MAX`], reported by
//! [`Reader::scanned`]), as the writer's does: a walk down a 64 MiB file's chain is a run of short
//! steps. A loop is found by Brent's method, so a chain that loops within one FAT sector ends in a
//! fault too.
//!
//! **A read fills at most the bridge's staging buffer**, [`CHUNK_BLOCKS`] blocks from the block
//! holding its offset, in runs that are contiguous on the card ([`Step::Data`]), and the bridge
//! sends the bytes [`Step::Send`] names from it. A listing hands over a page whenever the next
//! directory sector might not fit in [`SD_FILES_MAX`] ([`Step::Page`]).

use heapless::Vec;

use super::BLOCK;
use super::append::{CHUNK_BLOCKS, SCAN_MAX};
use super::fat::{self, DirEntry, attr};
use super::inspect::Volume;
use crate::link::{SD_FILES_MAX, SD_READ_MAX, SdFile};

/// The bytes the staging buffer holds.
const CHUNK_BYTES: u32 = (CHUNK_BLOCKS * BLOCK) as u32;

const _: () = assert!(SD_READ_MAX as u32 == CHUNK_BYTES, "a read fills the staging buffer");

/// A directory entry's share of [`SCAN_MAX`], as the writer counts it.
const DIR_ENTRY_COST: u16 = SCAN_MAX / fat::DIR_ENTRIES_PER_SECTOR as u16;

/// The most a FAT32 directory holds: a chain longer than this is a loop.
const DIR_MAX_BYTES: u32 = 65_536 * 32;

/// One thing for the bridge to do. Every step but [`Step::Done`] completes before the next
/// [`Reader::next`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Read the block at this LBA, then pass it to [`Reader::fed`].
    Read(u32),
    /// Read `count` blocks from `lba` into staged blocks `first..first + count`. Nothing is fed.
    Data {
        /// The first block.
        lba: u32,
        /// The first staged block it fills.
        first: u16,
        /// How many, at most [`CHUNK_BLOCKS`].
        count: u16,
    },
    /// Send [`Reader::files`] as a page of the listing, with more to follow.
    Page,
    /// Send `len` staged bytes from byte `skip` of staged block 0, file bytes from `offset` on.
    Send {
        /// Where in the file the bytes start.
        offset: u32,
        /// The bytes of staged block 0 before them.
        skip: u16,
        /// How many.
        len: u16,
    },
    /// The task is over. A listing's last page is [`Reader::files`].
    Done(Result<(), Missing>),
}

/// Why a task sent nothing more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// No log file has that number, or the card has no `LOG/`.
    NoFile,
    /// The file was deleted, or replaced, while it was read.
    Gone,
    /// The offset is at or past the file's size.
    PastEnd,
    /// A link out of range, a loop, a free cluster in a chain, or a chain shorter than its size.
    Corrupt,
    /// The driver broke the contract: a task before [`Reader::mount`], a task begun before the
    /// last one was done, or a read of no bytes or past the staging buffer.
    Misuse,
}

/// The task in progress, and where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Walk,
    PageSent,
    CheckRead,
    CheckFed,
    Located,
    Data,
    RecheckRead,
    RecheckFed,
    Sent,
}

/// What the request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Task {
    List,
    Read,
}

/// Which directory a walk reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Root,
    Log,
}

/// A walk through a directory's chain, a sector at a time.
#[derive(Debug, Clone, Copy)]
struct Walk {
    kind: Kind,
    cluster: u32,
    sector: u8,
    /// The links followed, bounded by the clusters [`DIR_MAX_BYTES`] fills.
    steps: u32,
    /// Whether the current sector was scanned.
    scanned: bool,
    done: bool,
}

/// What the root's walk found under `LOG`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootLog {
    Absent,
    File,
    Dir(u32),
}

/// A directory entry's place: its sector and its index there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    lba: u32,
    index: u8,
}

/// The file a read found: its entry's place, first cluster and size.
#[derive(Debug, Clone, Copy)]
struct Target {
    slot: Slot,
    first: u32,
    size: u32,
}

/// Where the last read of a file left off: its entry, and a cluster of its chain by index.
#[derive(Debug, Clone, Copy)]
struct Cursor {
    number: u32,
    slot: Slot,
    first: u32,
    n: u32,
    cluster: u32,
}

/// A run of blocks contiguous on the card.
#[derive(Debug, Clone, Copy)]
struct Run {
    lba: u32,
    first: u16,
    count: u16,
}

/// What [`Reader::fed`] takes the next block for.
#[derive(Debug, Clone, Copy)]
enum Expect {
    Nothing,
    Fat(u32),
    Dir(u32),
    Entry(u8),
}

/// The SD log's reader. See the module docs.
#[derive(Debug, Clone)]
pub struct Reader {
    vol: Volume,
    mounted: bool,
    /// The one FAT sector held, counted from the first FAT's start, and its bytes.
    fat: Option<u32>,
    fat_data: [u8; BLOCK],
    phase: Phase,
    task: Task,
    last: Result<(), Missing>,
    expect: Expect,
    work: u16,
    /// `LOG/`'s first cluster, once found.
    log: Option<u32>,
    root: RootLog,
    walk: Walk,
    files: Vec<SdFile, SD_FILES_MAX>,
    // A read.
    want: u32,
    offset: u32,
    len: u16,
    target: Option<Target>,
    /// What the last entry read for a check holds: its first cluster and size.
    seen: Option<(u32, u32)>,
    cursor: Option<Cursor>,
    /// The cluster of the chain reached, by index.
    at_n: u32,
    at: u32,
    /// Brent's loop check: a cluster passed, and the steps until the next is kept.
    saved: u32,
    power: u32,
    lam: u32,
    blk: u32,
    blk_start: u32,
    blk_end: u32,
    end: u32,
    run: Option<Run>,
    broken: bool,
}

impl Default for Reader {
    fn default() -> Self {
        Self::new()
    }
}

/// `Err` carries the step a phase stops at.
type Flow = Result<(), Step>;

/// The volume before [`Reader::mount`].
const NO_VOLUME: Volume = Volume {
    start: 0,
    fsinfo_lba: None,
    clusters: 0,
    sectors_per_cluster: 1,
    total_blocks: 0,
    fat_start: 0,
    fat_blocks: 0,
    fats: 0,
    root_cluster: 0,
    ext_flags: 0,
    version: 0,
};

impl Reader {
    /// A reader with no volume. `const`, so the bridge can hold it in a static.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            vol: NO_VOLUME,
            mounted: false,
            fat: None,
            fat_data: [0; BLOCK],
            phase: Phase::Idle,
            task: Task::List,
            last: Ok(()),
            expect: Expect::Nothing,
            work: 0,
            log: None,
            root: RootLog::Absent,
            walk: Walk {
                kind: Kind::Root,
                cluster: 0,
                sector: 0,
                steps: 0,
                scanned: false,
                done: false,
            },
            files: Vec::new(),
            want: 0,
            offset: 0,
            len: 0,
            target: None,
            seen: None,
            cursor: None,
            at_n: 0,
            at: 0,
            saved: 0,
            power: 1,
            lam: 0,
            blk: 0,
            blk_start: 0,
            blk_end: 0,
            end: 0,
            run: None,
            broken: false,
        }
    }

    /// Take `volume` to read, forgetting any other.
    pub fn mount(&mut self, volume: &Volume) {
        self.reset();
        self.vol = *volume;
        self.mounted = true;
    }

    /// Forget everything read from the card, keeping the volume, and end any task. The driver
    /// calls it after a failed transfer, and after the writer deletes a file.
    pub fn reset(&mut self) {
        self.fat = None;
        self.phase = Phase::Idle;
        self.last = Ok(());
        self.expect = Expect::Nothing;
        self.work = 0;
        self.log = None;
        self.cursor = None;
        self.target = None;
        self.files.clear();
    }

    /// Begin listing `LOG/`'s log files, in the order it holds them.
    pub fn list(&mut self) {
        if !self.begin() {
            return;
        }
        self.task = Task::List;
        self.find();
    }

    /// Begin reading `len` bytes of log file `file` from `offset`, at most to its size. `len` is
    /// 1 to [`SD_READ_MAX`] less `offset % 512`.
    pub fn read(&mut self, file: u32, offset: u32, len: u16) {
        if !self.begin() {
            return;
        }
        if len == 0 || u32::from(len) + offset % BLOCK as u32 > CHUNK_BYTES {
            return self.misuse();
        }
        self.task = Task::Read;
        self.want = file;
        self.offset = offset;
        self.len = len;
        self.target = None;
        match self.cursor {
            Some(cursor) if cursor.number == file => self.phase = Phase::CheckRead,
            _ => self.find(),
        }
    }

    /// The files of the listing's page: at [`Step::Page`], or the last at its [`Step::Done`].
    #[must_use]
    pub fn files(&self) -> &[SdFile] {
        &self.files
    }

    /// The next thing to do. See [`Step`].
    // Not an iterator, as `Appender::next` is not.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Step {
        self.work = 0;
        loop {
            if let Err(step) = self.advance() {
                return step;
            }
        }
    }

    /// The block a [`Step::Read`] brought back.
    pub fn fed(&mut self, block: &[u8; BLOCK]) {
        self.work = 0;
        match core::mem::replace(&mut self.expect, Expect::Nothing) {
            Expect::Nothing => {}
            Expect::Fat(sector) => {
                self.fat_data = *block;
                self.fat = Some(sector);
            }
            Expect::Dir(lba) => self.scan(block, lba),
            Expect::Entry(index) => {
                let want = self.want;
                self.seen = fat::dir_entry(block, usize::from(index))
                    .filter(|entry| names(entry, want))
                    .map(|entry| (entry.cluster, entry.size));
            }
        }
    }

    /// The scanning the last [`Self::next`] or [`Self::fed`] did: FAT entries, a directory entry
    /// counting as 8. At most [`SCAN_MAX`].
    #[must_use]
    pub fn scanned(&self) -> u16 {
        self.work
    }

    /// Whether a task may begin: mounted and idle. Drops the FAT sector held.
    fn begin(&mut self) -> bool {
        if !self.mounted || self.phase != Phase::Idle {
            self.misuse();
            return false;
        }
        self.fat = None;
        self.expect = Expect::Nothing;
        self.files.clear();
        true
    }

    fn misuse(&mut self) {
        self.phase = Phase::Idle;
        self.last = Err(Missing::Misuse);
    }

    /// End the task with `result`.
    fn finish(&mut self, result: Result<(), Missing>) -> Flow {
        self.phase = Phase::Idle;
        self.last = result;
        Err(Step::Done(result))
    }

    fn advance(&mut self) -> Flow {
        match self.phase {
            Phase::Idle => Err(Step::Done(self.last)),
            Phase::Walk => self.walk(),
            Phase::PageSent => {
                self.files.clear();
                self.phase = Phase::Walk;
                Ok(())
            }
            Phase::CheckRead => {
                let Some(cursor) = self.cursor else {
                    self.find();
                    return Ok(());
                };
                self.phase = Phase::CheckFed;
                self.expect = Expect::Entry(cursor.slot.index);
                Err(Step::Read(cursor.slot.lba))
            }
            Phase::CheckFed => {
                match (self.cursor, self.seen) {
                    (Some(cursor), Some((first, size))) if first == cursor.first => {
                        self.target = Some(Target { slot: cursor.slot, first, size });
                        self.phase = Phase::Located;
                    }
                    _ => {
                        self.cursor = None;
                        self.find();
                    }
                }
                Ok(())
            }
            Phase::Located => self.located(),
            Phase::Data => self.data(),
            Phase::RecheckRead => {
                let Some(target) = self.target else { return self.finish(Err(Missing::Misuse)) };
                self.phase = Phase::RecheckFed;
                self.expect = Expect::Entry(target.slot.index);
                Err(Step::Read(target.slot.lba))
            }
            Phase::RecheckFed => self.recheck(),
            Phase::Sent => self.finish(Ok(())),
        }
    }

    // The FAT.

    /// `cluster`'s FAT entry. A call that has scanned its share reads the sector again, so a
    /// chain that loops inside one sector still yields between steps.
    fn fat_get(&mut self, cluster: u32) -> Result<u32, Step> {
        let sector = fat::sector_of(cluster);
        if self.fat == Some(sector) && self.work < SCAN_MAX {
            self.work += 1;
            return Ok(fat::entry(&self.fat_data, cluster));
        }
        self.fat = None;
        self.expect = Expect::Fat(sector);
        Err(Step::Read(self.vol.fat_start.saturating_add(sector)))
    }

    // Directories.

    /// Find `LOG/`, then walk it for the task.
    fn find(&mut self) {
        match self.log {
            Some(log) => self.start_walk(Kind::Log, log),
            None => {
                self.root = RootLog::Absent;
                self.start_walk(Kind::Root, self.vol.root_cluster);
            }
        }
    }

    fn start_walk(&mut self, kind: Kind, cluster: u32) {
        self.walk = Walk { kind, cluster, sector: 0, steps: 0, scanned: false, done: false };
        self.phase = Phase::Walk;
    }

    /// Read the walk's next sector, following the chain at a cluster's end.
    fn walk(&mut self) -> Flow {
        if !self.walk.done && self.walk.scanned {
            if u32::from(self.walk.sector) + 1 < u32::from(self.vol.sectors_per_cluster) {
                self.walk.sector += 1;
            } else {
                let cluster_bytes = u32::from(self.vol.sectors_per_cluster.max(1)) * BLOCK as u32;
                let most = (DIR_MAX_BYTES / cluster_bytes).max(1);
                let next = self.fat_get(self.walk.cluster)?;
                if fat::is_end(next) {
                    self.walk.done = true;
                } else if !fat::is_link(next, self.vol.clusters)
                    || next == self.walk.cluster
                    || self.walk.steps + 2 > most
                {
                    return self.finish(Err(Missing::Corrupt));
                } else {
                    self.walk.steps += 1;
                    self.walk.cluster = next;
                    self.walk.sector = 0;
                }
            }
            self.walk.scanned = false;
        }
        if self.walk.done {
            return self.walked();
        }
        let room = self.files.len() + fat::DIR_ENTRIES_PER_SECTOR;
        if self.task == Task::List && self.walk.kind == Kind::Log && room > SD_FILES_MAX {
            self.phase = Phase::PageSent;
            return Err(Step::Page);
        }
        let lba = self
            .vol
            .cluster_lba(self.walk.cluster)
            .and_then(|lba| lba.checked_add(u32::from(self.walk.sector)));
        let Some(lba) = lba else { return self.finish(Err(Missing::Corrupt)) };
        self.expect = Expect::Dir(lba);
        Err(Step::Read(lba))
    }

    /// After a walk: `LOG/` found, or the task's answer.
    fn walked(&mut self) -> Flow {
        match self.walk.kind {
            Kind::Root => match self.root {
                RootLog::Dir(log) if fat::is_link(log, self.vol.clusters) => {
                    self.log = Some(log);
                    self.start_walk(Kind::Log, log);
                    Ok(())
                }
                RootLog::Dir(_) => self.finish(Err(Missing::Corrupt)),
                RootLog::Absent | RootLog::File => match self.task {
                    Task::List => self.finish(Ok(())),
                    Task::Read => self.finish(Err(Missing::NoFile)),
                },
            },
            Kind::Log => match self.task {
                Task::List => self.finish(Ok(())),
                Task::Read if self.target.is_some() => {
                    self.phase = Phase::Located;
                    Ok(())
                }
                Task::Read => self.finish(Err(Missing::NoFile)),
            },
        }
    }

    /// Scan the directory sector at `lba` for the walk.
    fn scan(&mut self, block: &[u8; BLOCK], lba: u32) {
        for index in 0..fat::DIR_ENTRIES_PER_SECTOR {
            self.work += DIR_ENTRY_COST;
            let Some(entry) = fat::dir_entry(block, index) else { break };
            if entry.is_end() {
                self.walk.done = true;
                break;
            }
            if entry.is_deleted() || entry.is_long_name() || entry.attr & attr::VOLUME != 0 {
                continue;
            }
            match self.walk.kind {
                Kind::Root => {
                    if entry.name == fat::LOG_DIR {
                        self.root = if entry.attr & attr::DIR != 0 {
                            RootLog::Dir(entry.cluster)
                        } else {
                            RootLog::File
                        };
                        self.walk.done = true;
                        break;
                    }
                }
                Kind::Log => {
                    if entry.attr & attr::DIR != 0 {
                        continue;
                    }
                    let Some(number) = fat::parse_log_name(&entry.name) else { continue };
                    match self.task {
                        // The walk pages before a sector that might not fit.
                        Task::List => {
                            let _ = self.files.push(SdFile { number, size: entry.size });
                        }
                        Task::Read if number == self.want => {
                            // Fewer than 256 entries in a sector.
                            let slot = Slot { lba, index: index as u8 };
                            let (first, size) = (entry.cluster, entry.size);
                            self.target = Some(Target { slot, first, size });
                            self.walk.done = true;
                            break;
                        }
                        Task::Read => {}
                    }
                }
            }
        }
        self.walk.scanned = true;
    }

    // Reading.

    /// The file is found: plan the blocks, from the cursor when it is ahead of none of them.
    fn located(&mut self) -> Flow {
        let Some(target) = self.target else { return self.finish(Err(Missing::Misuse)) };
        if self.offset >= target.size {
            return self.finish(Err(Missing::PastEnd));
        }
        let end = u64::from(self.offset) + u64::from(self.len);
        // At most the size, a `u32`.
        self.end = end.min(u64::from(target.size)) as u32;
        let block = BLOCK as u32;
        self.blk_start = self.offset / block;
        self.blk = self.blk_start;
        self.blk_end = self.end.div_ceil(block);
        let per = u32::from(self.vol.sectors_per_cluster.max(1));
        let start = match self.cursor {
            Some(c) if c.number == self.want && c.first == target.first => {
                (c.n <= self.blk_start / per).then_some((c.n, c.cluster))
            }
            _ => None,
        };
        (self.at_n, self.at) = start.unwrap_or((0, target.first));
        self.saved = self.at;
        self.power = 1;
        self.lam = 0;
        self.run = None;
        self.broken = false;
        self.phase = Phase::Data;
        Ok(())
    }

    /// The LBA of file block `blk`, walking the chain to its cluster. `Ok(None)` when the chain
    /// breaks first: a link free, out of range or looping, or an end before the size.
    fn block_lba(&mut self, blk: u32) -> Result<Option<u32>, Step> {
        let per = u32::from(self.vol.sectors_per_cluster.max(1));
        let nth = blk / per;
        while self.at_n < nth {
            if !fat::is_link(self.at, self.vol.clusters) {
                return Ok(None);
            }
            let next = self.fat_get(self.at)?;
            if !fat::is_link(next, self.vol.clusters) || next == self.saved {
                return Ok(None);
            }
            self.at_n += 1;
            self.at = next;
            self.lam += 1;
            if self.lam == self.power {
                self.saved = next;
                self.power = self.power.saturating_mul(2);
                self.lam = 0;
            }
        }
        Ok(self.vol.cluster_lba(self.at).and_then(|lba| lba.checked_add(blk % per)))
    }

    /// The blocks, in runs contiguous on the card.
    fn data(&mut self) -> Flow {
        loop {
            if self.blk >= self.blk_end {
                self.phase = Phase::RecheckRead;
                return match self.run.take() {
                    Some(run) => {
                        Err(Step::Data { lba: run.lba, first: run.first, count: run.count })
                    }
                    None => Ok(()),
                };
            }
            let Some(lba) = self.block_lba(self.blk)? else {
                self.broken = true;
                self.run = None;
                self.phase = Phase::RecheckRead;
                return Ok(());
            };
            // At most `CHUNK_BLOCKS`.
            let first = (self.blk - self.blk_start) as u16;
            self.blk += 1;
            match &mut self.run {
                Some(run) if run.lba.checked_add(u32::from(run.count)) == Some(lba) => {
                    run.count += 1;
                }
                _ => {
                    if let Some(run) = self.run.replace(Run { lba, first, count: 1 }) {
                        return Err(Step::Data {
                            lba: run.lba,
                            first: run.first,
                            count: run.count,
                        });
                    }
                }
            }
        }
    }

    /// After the data: the entry still names the file from its first cluster, or it went.
    fn recheck(&mut self) -> Flow {
        let Some(target) = self.target else { return self.finish(Err(Missing::Misuse)) };
        if self.seen.is_none_or(|(first, _)| first != target.first) {
            self.cursor = None;
            return self.finish(Err(Missing::Gone));
        }
        if self.broken {
            self.cursor = None;
            return self.finish(Err(Missing::Corrupt));
        }
        self.cursor = Some(Cursor {
            number: self.want,
            slot: target.slot,
            first: target.first,
            n: self.at_n,
            cluster: self.at,
        });
        self.phase = Phase::Sent;
        let block = BLOCK as u32;
        // Under a block, and at most `CHUNK_BYTES`.
        let (skip, len) = ((self.offset % block) as u16, (self.end - self.offset) as u16);
        Err(Step::Send { offset: self.offset, skip, len })
    }
}

/// Whether `entry` is log file `number`.
fn names(entry: &DirEntry, number: u32) -> bool {
    !entry.is_end()
        && !entry.is_deleted()
        && !entry.is_long_name()
        && entry.attr & (attr::DIR | attr::VOLUME) == 0
        && fat::parse_log_name(&entry.name) == Some(number)
}
